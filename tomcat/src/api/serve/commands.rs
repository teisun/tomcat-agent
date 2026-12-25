//! `serve` 命令分发层。
//!
//! 负责把 `ServeCommand` 翻译为：
//! - 会话路由
//! - turn 启动 / 排队
//! - 响应帧与错误帧
//! - `ChatMessage` 多模态装配

use std::collections::HashSet;
use std::sync::{atomic::Ordering, Arc};

use base64::Engine as _;
use chrono::{DateTime, Utc};
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tracing::warn;

use crate::api::chat::commands::{
    checkpoint_kind_label, compact_session, restore_core, RestoreCoreReport,
};
use crate::api::chat::TurnInput;
use crate::core::connector::mcp::config::{
    add_global_server, add_project_server, connector_config_key, global_mcp_path, project_mcp_path,
    McpConfigSource, McpOAuthConfig, McpServerConfig, ToolFilter,
};
use crate::core::connector::mcp::manager::ServerState;
use crate::core::connector::ConnectorRegistry;
use crate::core::llm::{
    list_model_views_with_prefs, list_provider_keys, remove_user_model_with_config_path,
    set_provider_key, upsert_user_model, with_current_model_catalog, ChatMessage,
    ChatMessageContent, ChatMessageContentPart, ContextRefKind, ContextReference, LlmScene,
    MessageKind, ProviderKeyInput, ThinkingLevel,
};
use crate::core::plan_runtime::PlanRuntimeError;
use crate::core::security::project_trust::ProjectTrustStore;
use crate::core::session::attachments::{
    safe_filename, validate_file_bytes, validate_image_bytes, AttachmentBlobStore,
    REBUILDABLE_MAX_BYTES,
};
use crate::core::session::tool_display_sidecar::read_tool_displays_for_calls;
use crate::core::session::transcript::{
    entry_id, find_entry_line_offset, read_entries_tail_before, read_entry_at_offset, MessageEntry,
    TranscriptEntry, TranscriptPage,
};
use crate::infra::config::AppConfig;
use crate::infra::events::{AgentEvent, WireEvent};
use crate::AppError;
use crate::{CheckpointId, ListOptions, SessionManager, SessionMode};

use super::control;
use super::types::{
    AttachmentMode, CacheThumbnailInput, ConnectorScope, IngestAttachmentInput,
    IngestAttachmentResponse, ListModelsPayload, ListProviderKeysPayload, ListRemoteModelsPayload,
    ListSessionsScope, OutFrame, RemoveModelResponse, RemoveProviderResponse, ResponseFrame,
    ServeAttachment, ServeAttachmentKind, ServeCommand, ServeContentSegment, ServeContextRefKind,
    ServeContextReference, ServeMessageParams, ServePlanEvent, ServeSessionMode,
    SetConnectorToolEnabledResponse, SetPlanModeAction, SetProviderKeyResponse,
    UpsertModelResponse, UpsertModelsResponse,
};
use super::{cleanup_session_slot, register_slot_hooks, run_slot_turn, ServeState};

pub(crate) enum TurnAck {
    Accepted,
    Payload(serde_json::Value),
    Silent,
    /// No acknowledgement and no change to the controller's displayed session.
    ChildReports,
}

fn set_connector_tool_enabled_payload(
    config_key: &str,
    raw_name: &str,
    enabled: bool,
    config_saved: bool,
    runtime_applied: bool,
) -> Value {
    serde_json::to_value(SetConnectorToolEnabledResponse {
        config_key: config_key.to_owned(),
        raw_name: raw_name.to_owned(),
        enabled,
        config_saved,
        runtime_applied,
    })
    .expect("connector tool-enable response must serialize")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GetMessagesCursor {
    offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    boundary_id: Option<String>,
}

fn decode_get_messages_cursor(cursor: &str) -> Result<GetMessagesCursor, AppError> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cursor.as_bytes())
        .map_err(|error| {
            AppError::Config(crate::infra::i18n::tr(
                "serve.cursorInvalid",
                &[("detail", &error.to_string())],
            ))
        })?;
    serde_json::from_slice::<GetMessagesCursor>(&bytes).map_err(|error| {
        AppError::Config(crate::infra::i18n::tr(
            "serve.cursorPayload",
            &[("detail", &error.to_string())],
        ))
    })
}

fn encode_get_messages_cursor(offset: u64, boundary_id: Option<&str>) -> Result<String, AppError> {
    let cursor = GetMessagesCursor {
        offset,
        boundary_id: boundary_id.map(ToString::to_string),
    };
    let bytes = serde_json::to_vec(&cursor).map_err(|error| {
        AppError::Config(crate::infra::i18n::tr(
            "serve.cursorSerialize",
            &[("detail", &error.to_string())],
        ))
    })?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn resolve_cursor_offset(
    transcript_path: &std::path::Path,
    cursor: &GetMessagesCursor,
) -> Result<u64, AppError> {
    let Some(boundary_id) = cursor.boundary_id.as_deref() else {
        return Ok(cursor.offset);
    };
    if let Some(entry) = read_entry_at_offset(transcript_path, cursor.offset)? {
        if entry_id(&entry) == Some(boundary_id) {
            return Ok(cursor.offset);
        }
    }
    if let Some(relocated_offset) = find_entry_line_offset(transcript_path, boundary_id)? {
        return Ok(relocated_offset);
    }
    Ok(cursor.offset)
}

fn encode_next_cursor(page: &TranscriptPage) -> Result<Option<String>, AppError> {
    if !page.has_more {
        return Ok(None);
    }
    let Some(offset) = page.next_cursor_offset else {
        return Ok(None);
    };
    encode_get_messages_cursor(offset, page.entries.first().and_then(entry_id)).map(Some)
}

fn message_role(entry: &TranscriptEntry) -> Option<&str> {
    let TranscriptEntry::Message(message) = entry else {
        return None;
    };
    message
        .message
        .get("role")
        .and_then(serde_json::Value::as_str)
}

fn tool_call_id(entry: &TranscriptEntry) -> Option<&str> {
    let TranscriptEntry::Message(message) = entry else {
        return None;
    };
    message
        .message
        .get("tool_call_id")
        .and_then(serde_json::Value::as_str)
}

fn assistant_declares_tool_call(entry: &TranscriptEntry, expected_id: &str) -> bool {
    let TranscriptEntry::Message(message) = entry else {
        return false;
    };
    message_role(entry) == Some("assistant")
        && message
            .message
            .get("tool_calls")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|calls| {
                calls.iter().any(|call| {
                    call.get("id").and_then(serde_json::Value::as_str) == Some(expected_id)
                })
            })
}

/// Keep an assistant tool-call declaration and its leading tool-result companions in one page.
/// A tiny page may otherwise start with a tool result, which leaves clients unable to recover the
/// tool name/arguments until a later pagination request. The durable `tool_call_id` is the join key;
/// the response may exceed the requested limit by the size of this one tool-call group.
fn complete_leading_tool_companions(
    transcript_path: &std::path::Path,
    mut page: TranscriptPage,
) -> Result<TranscriptPage, AppError> {
    let Some(first) = page.entries.first() else {
        return Ok(page);
    };
    if message_role(first) != Some("tool") {
        return Ok(page);
    }
    let Some(first_id) = entry_id(first) else {
        return Ok(page);
    };
    let Some(expected_tool_call_id) = tool_call_id(first) else {
        return Ok(page);
    };

    let Some(first_offset) = find_entry_line_offset(transcript_path, first_id)? else {
        return Ok(page);
    };
    // Tool calls from one assistant message are bounded by the runtime catalog, so a bounded reverse
    // read recovers the declaration and any earlier sibling results without loading the transcript.
    let preceding = read_entries_tail_before(transcript_path, 256, Some(first_offset))?;
    let Some(owner_index) = preceding
        .entries
        .iter()
        .rposition(|entry| assistant_declares_tool_call(entry, expected_tool_call_id))
    else {
        return Ok(page);
    };
    let owner_id = entry_id(&preceding.entries[owner_index]).map(ToOwned::to_owned);
    let existing_ids = page
        .entries
        .iter()
        .filter_map(entry_id)
        .map(ToOwned::to_owned)
        .collect::<std::collections::HashSet<String>>();
    let mut companions = preceding
        .entries
        .into_iter()
        .skip(owner_index)
        .filter(|entry| entry_id(entry).is_none_or(|id| !existing_ids.contains(id)))
        .collect::<Vec<_>>();
    if companions.is_empty() {
        return Ok(page);
    }
    companions.append(&mut page.entries);
    page.entries = companions;

    if let Some(owner_id) = owner_id {
        if let Some(owner_offset) = find_entry_line_offset(transcript_path, &owner_id)? {
            let preceding = read_entries_tail_before(transcript_path, 1, Some(owner_offset))?;
            page.has_more = !preceding.entries.is_empty();
            page.next_cursor_offset = page.has_more.then_some(owner_offset);
        }
    }
    Ok(page)
}

fn parse_serve_thinking_level(level: &str) -> Option<ThinkingLevel> {
    ThinkingLevel::parse(level)
}

/// Preserve private serve's find-current-or-create bootstrap without allocating a
/// placeholder session. A live current session still uses the ordinary open path,
/// including its project check, controller policy and message replay.
fn resume_current_command(
    state: &ServeState,
    command: ServeCommand,
) -> Result<ServeCommand, AppError> {
    let ServeCommand::NewSession { id, params } = command else {
        return Ok(command);
    };
    if !params.resume_current {
        return Ok(ServeCommand::NewSession { id, params });
    }
    if params.detached {
        return Err(AppError::Config(
            "resume_current cannot create a detached session".into(),
        ));
    }
    let mode = super::normalize_session_mode(&state.cfg, params.mode)?;
    let cwd = super::resolve_session_cwd(&params, state.shared)?;
    let session = super::SessionScope::resolve(&state.cfg.agent.id, mode, &cwd);
    let manager =
        SessionManager::new_scoped(crate::resolve_sessions_dir(&state.cfg)?, session.clone());
    let current = manager.current_session_entry()?;
    state.set_session_scope(super::registry::ConnectionScope {
        session,
        mode,
        cwd: Some(cwd.to_string_lossy().into_owned()),
    });
    Ok(match current {
        Some(entry) => ServeCommand::SwitchSession {
            id,
            session_id: entry.session_id,
        },
        None => ServeCommand::NewSession { id, params },
    })
}

pub(crate) async fn handle_command(
    state: Arc<ServeState>,
    command: impl Into<super::stdin::QueuedCommand>,
) -> Result<(), AppError> {
    let super::stdin::QueuedCommand {
        command,
        turn_token,
        session_mcp,
    } = command.into();
    let runtime = state.runtime.clone();
    let _admission = if super::ownership::needs_admission(&command) {
        Some(runtime.admission.lock().await)
    } else {
        None
    };
    if !control::ensure_initialized_or_error(&state, &command)? {
        return Ok(());
    }
    let command = resume_current_command(&state, command)?;
    let admission = super::ownership::authorize(&state, &command)?;
    if matches!(admission, super::ownership::Admission::Denied) {
        return Ok(());
    }
    if super::ownership::requires_cwd(&command) {
        let target = command
            .session_id()
            .map(str::to_owned)
            .or_else(|| state.active_session_id());
        if target
            .as_deref()
            .and_then(|id| state.registry.get(id))
            .is_some_and(|slot| slot.cwd_missing())
        {
            send_error(
                &state,
                command.command_id().map(str::to_owned),
                target,
                "session_cwd_missing",
            )?;
            return Ok(());
        }
    }
    if let super::ownership::Admission::Acquire(slot) = admission {
        if let Err(error) = super::ownership::acquire(&state, &slot, None).await {
            let message = match error {
                AppError::Config(message) => message,
                other => other.to_string(),
            };
            send_error(
                &state,
                command.command_id().map(str::to_owned),
                Some(slot.session_id.clone()),
                message,
            )?;
            return Ok(());
        }
    }
    if control::handle_control_or_interrupt(Arc::clone(&state), command.clone()).await? {
        return Ok(());
    }
    let load_cwd = if let ServeCommand::LoadExternalSession { cwd, .. } = &command {
        Some(super::resolve_session_cwd(
            &super::types::NewSessionParams {
                cwd: Some(cwd.clone()),
                ..Default::default()
            },
            true,
        )?)
    } else {
        None
    };

    match command {
        ServeCommand::DeleteSession { id, session_id } => {
            super::session_delete::handle(state, id, session_id).await?;
        }
        ServeCommand::SetUiLanguage { id, language } => {
            super::ui_preferences::set_language(&state, id, language).await?;
        }
        ServeCommand::RewindAndResend {
            id,
            session_id,
            message_id,
            files,
            message,
        } => {
            super::rewind_and_resend::run(state, id, session_id, message_id, files, message)
                .await?;
        }
        ServeCommand::PreviewRewind {
            id,
            session_id,
            message_id,
        } => {
            super::rewind_and_resend::preview(state, id, session_id, message_id).await?;
        }
        ServeCommand::Prompt {
            id,
            session_id,
            text,
            params,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            if slot.is_busy() {
                send_error(&state, id, session_id, "busy")?;
                return Ok(());
            }
            let (archival_message, mut input_message) =
                match build_turn_messages(&slot, text, &params) {
                    Ok(pair) => pair,
                    Err(error) => {
                        send_error(&state, id, Some(slot.session_id.clone()), error)?;
                        return Ok(());
                    }
                };
            let persisted = persist_turn_input_message(&slot, &archival_message, &params)?;
            input_message.msg_id = Some(persisted.row_id.clone());
            if persisted.settled_pending_question && !slot.is_busy() {
                rehydrate_slot_context_state(&slot)?;
            }
            release_attachment_leases(&slot, &params);

            // Publish the saved original before acceptance/output. Reuse the reference
            // history projection, without reading the transcript or inventing a second cache.
            let mut entry = MessageEntry {
                id: Some(persisted.row_id.clone()),
                parent_id: None,
                timestamp: String::new(), // Only `message` is sent, not the entry envelope.
                message: serde_json::to_value(&archival_message)?,
            };
            entry.message["rewindEligible"] = json!(SessionManager::is_rewind_candidate(&entry));
            let mut entries = [TranscriptEntry::Message(entry)];
            dereference_page_attachments(&slot, &mut entries);
            let TranscriptEntry::Message(entry) = &entries[0] else {
                unreachable!()
            };
            state.emit_event(
                &slot.session_id,
                serde_json::to_value(ServePlanEvent::SessionUserMessage {
                    session_id: slot.session_id.clone(),
                    user_message_id: persisted.row_id,
                    message: entry.message.clone(),
                })?,
            );

            start_turn_with_token(
                state,
                slot,
                id,
                TurnInput::new(input_message),
                TurnAck::Accepted,
                turn_token,
            )
            .await?;
        }
        ServeCommand::Steer {
            id,
            session_id,
            text,
            params,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            if slot.is_command_job_running() {
                send_error(&state, id, Some(slot.session_id.clone()), "busy")?;
                return Ok(());
            }
            if !slot.is_busy() && params.only_if_running == Some(true) {
                send_error(&state, id, Some(slot.session_id.clone()), "not_running")?;
                return Ok(());
            }
            let (mut archival, mut input_message) = match build_turn_messages(&slot, text, &params)
            {
                Ok(pair) => pair,
                Err(error) => {
                    send_error(&state, id, Some(slot.session_id.clone()), error)?;
                    return Ok(());
                }
            };
            archival.kind = MessageKind::Steering;
            input_message.kind = MessageKind::Steering;
            // Use the current session selection; Host does not SetModel during a run.
            let entry = slot
                .ctx
                .session_runtime
                .session
                .get_session(slot.ctx.session_runtime.session.current_session_key())?;
            let model_id = slot.ctx.effective_model(entry.as_ref());
            let capability_check = slot
                .ctx
                .global_services
                .model_catalog
                .with_catalog(|catalog| {
                    let model = catalog.lookup_explicit(&model_id)?;
                    crate::core::llm::resolver::validate_capabilities(
                        catalog,
                        &slot.ctx.config.llm.default_model,
                        crate::core::llm::LlmScene::Main,
                        &model_id,
                        &model.capabilities,
                        std::slice::from_ref(&input_message),
                    )
                });
            if let Err(error) = capability_check {
                send_error(&state, id, Some(slot.session_id.clone()), error.to_string())?;
                return Ok(());
            }
            if slot.is_busy() || params.only_if_running == Some(true) {
                let user_message_id = normalized_user_message_id(&params)
                    .map(str::to_string)
                    .unwrap_or_else(crate::core::session::manager::generate_entry_id);
                let accepted = slot.ctx.session_runtime.steering_queue.lock().push_if_open(
                    crate::core::agent_loop::SteeringInput {
                        archival: Some(archival),
                        provider: input_message,
                        user_message_id: Some(user_message_id),
                        attachment_shas: params
                            .attachments
                            .iter()
                            .flat_map(|a| [a.blob_sha.clone(), a.provider_sha.clone()])
                            .flatten()
                            .collect(),
                    },
                );
                if !accepted {
                    send_error(&state, id, Some(slot.session_id.clone()), "not_running")?;
                    return Ok(());
                }
                state.writer.send(OutFrame::Response(ResponseFrame::ok(
                    id,
                    Some(slot.session_id.clone()),
                    Some(serde_json::json!({ "queued": true })),
                )))?;
                return Ok(());
            }
            let persisted = persist_turn_input_message(&slot, &archival, &params)?;
            input_message.msg_id = Some(persisted.row_id);
            if persisted.settled_pending_question {
                rehydrate_slot_context_state(&slot)?;
            }
            release_attachment_leases(&slot, &params);
            start_turn(
                state,
                slot,
                id,
                TurnInput::new(input_message),
                TurnAck::Accepted,
            )
            .await?;
        }
        ServeCommand::FollowUp {
            id,
            session_id,
            text,
            params,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            if slot.is_command_job_running() {
                send_error(&state, id, Some(slot.session_id.clone()), "busy")?;
                return Ok(());
            }
            let (archival_message, mut input_message) =
                match build_turn_messages(&slot, text, &params) {
                    Ok(pair) => pair,
                    Err(error) => {
                        send_error(&state, id, Some(slot.session_id.clone()), error)?;
                        return Ok(());
                    }
                };
            let persisted = persist_turn_input_message(&slot, &archival_message, &params)?;
            input_message.msg_id = Some(persisted.row_id);
            if persisted.settled_pending_question && !slot.is_busy() {
                rehydrate_slot_context_state(&slot)?;
            }
            release_attachment_leases(&slot, &params);
            if slot.is_busy() {
                slot.ctx
                    .session_runtime
                    .follow_up_queue
                    .lock()
                    .push(input_message);
                state.writer.send(OutFrame::Response(ResponseFrame::ok(
                    id,
                    Some(slot.session_id.clone()),
                    Some(serde_json::json!({ "queued": true })),
                )))?;
                return Ok(());
            }
            start_turn(
                state,
                slot,
                id,
                TurnInput::new(input_message),
                TurnAck::Accepted,
            )
            .await?;
        }
        ServeCommand::Retry {
            id,
            session_id,
            message_id,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            if slot.is_busy() {
                send_error(&state, id, Some(slot.session_id.clone()), "busy")?;
                return Ok(());
            }
            match slot
                .ctx
                .session_runtime
                .session
                .copy_user_message_forward(&message_id)
            {
                Ok(_) => {}
                Err(error) if is_config_error(&error, "retry_target_stale") => {
                    send_error(
                        &state,
                        id,
                        Some(slot.session_id.clone()),
                        "retry_target_stale",
                    )?;
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
            // copy-forward changed the durable source of truth. Hydrate instead of building a
            // parallel in-memory copy so the next request is exactly the transcript we wrote.
            if let Err(error) = rehydrate_slot_context_state(&slot) {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    format!("retry persisted but failed to refresh runtime context: {error}"),
                )?;
                return Ok(());
            }
            start_turn(state, slot, id, TurnInput::RESEND, TurnAck::Accepted).await?;
        }
        ServeCommand::Resume { id, session_id } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id).await? else {
                return Ok(());
            };
            if slot.is_busy() {
                send_error(&state, id, Some(slot.session_id.clone()), "busy")?;
                return Ok(());
            }
            let entries = slot.ctx.session_runtime.session.get_entries(256)?;
            if !crate::core::session::has_complete_tail_tool_results(&entries) {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    "nothing_to_resume",
                )?;
                return Ok(());
            }
            start_turn(state, slot, id, TurnInput::RESUME, TurnAck::Accepted).await?;
        }
        ServeCommand::NewSession { id, params } => {
            if params.detached {
                let entry = super::create_detached_session(&state, params)?;
                let session_id = entry.session_id;
                state.writer.send(OutFrame::Response(ResponseFrame::ok(
                    id,
                    Some(session_id.clone()),
                    Some(serde_json::json!({
                        "detached": true,
                        "sessionId": session_id,
                    })),
                )))?;
                return Ok(());
            }
            super::resolve_session_cwd(&params, state.shared)?;
            if let Err(error) = state.ensure_capacity().await {
                if is_config_error(&error, "too_many_sessions") {
                    send_error(&state, id, None, "too_many_sessions")?;
                    return Ok(());
                }
                return Err(error);
            }
            match super::create_or_load_session_slot(
                Arc::clone(&state),
                params,
                true,
                None,
                session_mcp.as_ref(),
            )
            .await
            {
                Ok(slot) => {
                    let session_id = slot.session_id.clone();
                    match state.registry.insert(Arc::clone(&slot)) {
                        Ok(()) => {}
                        Err(error) if is_config_error(&error, "too_many_sessions") => {
                            rollback_created_session(&slot)?;
                            send_error(&state, id, None, "too_many_sessions")?;
                            return Ok(());
                        }
                        Err(error) => {
                            rollback_created_session(&slot)?;
                            return Err(error);
                        }
                    }
                    *slot.controller.lock() = Some(state.connection_id);
                    register_slot_hooks(&state, &slot);
                    state.set_active_session(&session_id)?;
                    slot.ctx.start_session_mcp();
                    state.writer.send(OutFrame::Response(ResponseFrame::ok(
                        id,
                        Some(session_id.clone()),
                        Some(serde_json::json!({ "sessionId": session_id })),
                    )))?;
                }
                Err(error) if is_config_error(&error, "too_many_sessions") => {
                    send_error(&state, id, None, "too_many_sessions")?;
                }
                Err(error) => return Err(error),
            }
        }
        ServeCommand::SwitchSession { id, session_id }
        | ServeCommand::LoadExternalSession { id, session_id, .. } => {
            let access;
            if let Some(slot) = state.registry.get(&session_id) {
                if let Some(cwd) = load_cwd.as_deref() {
                    // Use the same execution boundary as cold ACP loads. A host can
                    // recover from unknown_session by starting in its new worktree.
                    let target = slot.ctx.session_runtime.session.scope();
                    if target.repository.is_some()
                        && target.key
                            != crate::session_key_for_agent(
                                &state.cfg.agent.id,
                                SessionMode::Code,
                                cwd,
                            )
                    {
                        send_error(&state, id, Some(session_id), "unknown_session")?;
                        return Ok(());
                    }
                    require_matching_cwd(slot.cwd.as_deref(), cwd)?;
                    if slot.mode != SessionMode::Code {
                        return Err(AppError::Config("unknown_session".into()));
                    }
                }
                access =
                    super::ownership::open_session(&state, &slot, session_mcp.as_ref()).await?;
                if access == "control" {
                    // Observing must not change the other connection's durable selection.
                    SessionManager::new_scoped(
                        crate::resolve_sessions_dir(&state.cfg)?,
                        slot.ctx.session_runtime.session.current_session_key(),
                    )
                    .switch_current_to_session_id(&session_id)?;
                }
                state.set_active_session(&session_id)?;
            } else {
                match open_existing_session_slot(
                    Arc::clone(&state),
                    &session_id,
                    load_cwd.as_deref(),
                )
                .await
                {
                    Ok(slot) => {
                        let inserted_session_id = slot.session_id.clone();
                        access =
                            super::ownership::open_session(&state, &slot, session_mcp.as_ref())
                                .await?;
                        match state.registry.insert(Arc::clone(&slot)) {
                            Ok(()) => register_slot_hooks(&state, &slot),
                            Err(error) if is_config_error(&error, "too_many_sessions") => {
                                send_error(&state, id, Some(session_id), "too_many_sessions")?;
                                return Ok(());
                            }
                            Err(error) => return Err(error),
                        }
                        state.set_active_session(&inserted_session_id)?;
                        if access == "control" {
                            SessionManager::new_scoped(
                                crate::resolve_sessions_dir(&state.cfg)?,
                                slot.ctx.session_runtime.session.current_session_key(),
                            )
                            .switch_current_to_session_id(&session_id)?;
                        }
                    }
                    Err(error) if is_config_error(&error, "missing_session_record") => {
                        let reason = if load_cwd.is_some() {
                            "missing_session_record"
                        } else {
                            "unknown_session"
                        };
                        send_error(&state, id, Some(session_id), reason)?;
                        return Ok(());
                    }
                    Err(error) if is_config_error(&error, "unknown_session") => {
                        send_error(&state, id, Some(session_id), "unknown_session")?;
                        return Ok(());
                    }
                    Err(error) if is_config_error(&error, "too_many_sessions") => {
                        send_error(&state, id, Some(session_id), "too_many_sessions")?;
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                }
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(session_id.clone()),
                Some(serde_json::json!({
                    "activeSessionId": session_id,
                    "access": access,
                    "origin": state.registry.get(&session_id).and_then(|slot| slot.origin.clone()),
                    "controllerName": state.registry.get(&session_id)
                        .and_then(|slot| super::ownership::controller_name(&state, &slot)),
                })),
            )))?;
        }
        ServeCommand::ViewChild {
            id,
            session_id,
            child_id,
            cursor,
        } => {
            let Some(slot) = state
                .registry
                .get(&session_id)
                .filter(|_| state.active_session_id().as_deref() == Some(&session_id))
            else {
                send_error(&state, id, Some(session_id), "unknown_session")?;
                return Ok(());
            };
            let result = (|| -> Result<Value, AppError> {
                let root = crate::resolve_agent_trail_dir(&state.cfg)?;
                let (path, worker) = crate::core::session::subagent_transcript::owned_child(
                    &root,
                    &session_id,
                    &child_id,
                )
                .map_err(AppError::Config)?;
                if cursor.is_none() {
                    state.watch_child(&slot, &child_id, worker.then_some(root.as_path()))?;
                }
                let before = cursor
                    .as_deref()
                    .map(decode_get_messages_cursor)
                    .transpose()?
                    .map(|c| resolve_cursor_offset(&path, &c))
                    .transpose()?;
                let mut page = complete_leading_tool_companions(
                    &path,
                    read_entries_tail_before(&path, 128, before)?,
                )?;
                let next = encode_next_cursor(&page)?;
                page.entries.retain_mut(super::child_view::public_entry);
                decorate_page(&path, &mut page.entries)?;
                dereference_page_attachments(&slot, &mut page.entries);
                Ok(
                    json!({"sessionId":child_id,"messages":page.entries,"hasMore":page.has_more,"nextCursor":next}),
                )
            })();
            match result {
                Ok(payload) => state.writer.send(OutFrame::Response(ResponseFrame::ok(
                    id,
                    Some(session_id),
                    Some(payload),
                )))?,
                Err(error) => send_error(&state, id, Some(session_id), error.to_string())?,
            }
        }
        ServeCommand::CloseChildView { id, session_id } => {
            state.close_child_view();
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(session_id),
                None,
            )))?;
        }
        ServeCommand::GetMessages {
            id,
            session_id,
            params,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            let cap = params
                .limit
                .or_else(|| params.last_n_turns.map(|turns| turns.saturating_mul(32)))
                .unwrap_or(128);
            let header = slot
                .ctx
                .session_runtime
                .session
                .read_session_header_for_session(&slot.session_id)
                .map_err(|error| {
                    AppError::Config(crate::infra::i18n::tr(
                        "serve.headerRead",
                        &[("detail", &error.to_string())],
                    ))
                })?;
            let cursor = params
                .cursor
                .as_deref()
                .map(decode_get_messages_cursor)
                .transpose()?;
            let before = cursor
                .as_ref()
                .map(|cursor| {
                    resolve_cursor_offset(
                        &slot
                            .ctx
                            .session_runtime
                            .session
                            .transcript_path(&slot.session_id),
                        cursor,
                    )
                })
                .transpose()?;
            let page = slot
                .ctx
                .session_runtime
                .session
                .get_entries_before_for_session(&slot.session_id, cap, before)
                .map_err(|error| {
                    AppError::Config(crate::infra::i18n::tr(
                        "serve.entriesRead",
                        &[("detail", &error.to_string())],
                    ))
                })?;
            let path = slot
                .ctx
                .session_runtime
                .session
                .transcript_path(&slot.session_id);
            let page = complete_leading_tool_companions(&path, page)?;
            let next_cursor = encode_next_cursor(&page).map_err(|error| {
                AppError::Config(crate::infra::i18n::tr(
                    "serve.cursorEncode",
                    &[("detail", &error.to_string())],
                ))
            })?;
            let mut page = page;
            let queued = queued_input_ids(&slot);
            for entry in &mut page.entries {
                if let TranscriptEntry::Message(entry) = entry {
                    let eligible = entry.id.as_ref().is_some_and(|id| !queued.contains(id))
                        && crate::SessionManager::is_rewind_candidate(entry);
                    entry.message["rewindEligible"] = json!(eligible);
                }
            }
            decorate_page(&path, &mut page.entries)?;
            match params.attachment_mode {
                AttachmentMode::Inline => {
                    materialize_page_image_refs(&slot, &mut page.entries);
                }
                AttachmentMode::Reference => {
                    dereference_page_attachments(&slot, &mut page.entries);
                }
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                Some(serde_json::json!({
                    "sessionId": slot.session_id,
                    "header": header,
                    "backgroundTasks": super::child_view::page_rows(&crate::resolve_agent_trail_dir(&state.cfg)?, &slot.session_id, &page.entries,&slot.ctx.agent_registry),
                    "messages": page.entries,
                    "nextCursor": next_cursor,
                    "hasMore": page.has_more,
                    // TODO(next): wire up real seq/upToSeq when Phase-2 visibility resync lands.
                    "upToSeq": serde_json::Value::Null
                })),
            )))?;
        }
        ServeCommand::GetSessionFiles { id, session_id } => {
            super::session_files::read(state, id, session_id, None).await?;
        }
        ServeCommand::GetSessionFileBaseline {
            id,
            session_id,
            source_turn_id,
            path,
        } => {
            super::session_files::read(state, id, session_id, Some((source_turn_id, path))).await?;
        }
        ServeCommand::RestoreSessionFiles {
            id,
            session_id,
            source_turn_id,
            paths,
        } => {
            super::session_files::restore(state, id, session_id, source_turn_id, paths).await?;
        }
        ServeCommand::KeepSessionFiles {
            id,
            session_id,
            source_turn_id,
        } => {
            super::session_files::keep(state, id, session_id, source_turn_id).await?;
        }
        ServeCommand::ListCheckpoints { id, session_id } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            let checkpoints = match slot
                .ctx
                .scope_services
                .checkpoint_store
                .list(&slot.session_id, ListOptions::default())
            {
                Ok(checkpoints) => checkpoints,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        Some(slot.session_id.clone()),
                        format!("list_checkpoints failed: {error}"),
                    )?;
                    return Ok(());
                }
            };
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                Some(json!({
                    "sessionId": slot.session_id,
                    "checkpoints": checkpoints
                        .into_iter()
                        .map(checkpoint_meta_payload)
                        .collect::<Vec<_>>(),
                })),
            )))?;
        }
        ServeCommand::RestoreCheckpoint {
            id,
            session_id,
            checkpoint_id,
            revert_files,
            dry_run,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            if slot.is_busy() {
                send_error(&state, id, Some(slot.session_id.clone()), "busy")?;
                return Ok(());
            }
            let report = match restore_core(
                &slot.ctx,
                CheckpointId::new(checkpoint_id),
                revert_files,
                dry_run.unwrap_or(false),
            ) {
                Ok(report) => report,
                Err(message) => {
                    send_error(&state, id, Some(slot.session_id.clone()), message)?;
                    return Ok(());
                }
            };
            if let Err(error) = rehydrate_slot_context_state(&slot) {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    format!("restore persisted but failed to refresh runtime context: {error}"),
                )?;
                return Ok(());
            }
            rearm_pending_question_after_transcript_change(Arc::clone(&state), Arc::clone(&slot))
                .await?;
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                Some(restore_core_payload(report)),
            )))?;
        }
        ServeCommand::GetInstructionCatalog { id, session_id } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id).await? else {
                return Ok(());
            };
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                Some(serde_json::json!({"items":slot.ctx.instruction_catalog()})),
            )))?;
        }
        ServeCommand::RunSlashCommand {
            id,
            session_id,
            text,
        } => super::slash::run(state, id, session_id, text).await?,
        ServeCommand::Compact { id, session_id } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id).await? else {
                return Ok(());
            };
            let job_slot = Arc::clone(&slot);
            super::session_job::spawn_session_job(state, slot, id, async move {
                let report = compact_session(&job_slot.ctx)
                    .await
                    .map_err(|error| format!("compact failed: {error}"))?;
                rehydrate_slot_context_state(&job_slot).map_err(|error| {
                    format!("compact persisted but failed to refresh runtime context: {error}")
                })?;
                Ok(json!({
                    "beforeUsageRatio": report.before_ratio,
                    "afterUsageRatio": report.after_ratio,
                    "coveredMessageCount": report.covered_count,
                }))
            })?;
        }
        ServeCommand::ListSessions { id, scope } => {
            match scope.unwrap_or(ListSessionsScope::Live) {
                ListSessionsScope::Live => {
                    let window = state.current_scope();
                    state.writer.send(OutFrame::Response(ResponseFrame::ok(
                        id,
                        state.active_session_id(),
                        Some(serde_json::json!({
                            "activeSessionId": state.active_session_id(),
                            "sessions": state.registry.list().into_iter().filter_map(|session| {
                                let slot = state.registry.get(&session.session_id)?;
                                if state.shared && !window.as_ref().is_some_and(|scope| scope.sees(&slot)) {
                                    return None;
                                }
                                Some(serde_json::json!({
                                    "cwd": slot.cwd,
                                    "worktree": slot.ctx.session_runtime.session.scope().repository.as_ref().is_some_and(|r| r.worktree),
                                    "sessionId": session.session_id,
                                    "busy": session.busy,
                                    "interrupted": session.interrupted,
                                }))
                            }).collect::<Vec<_>>()
                        })),
                    )))?;
                }
                ListSessionsScope::Disk => {
                    let session_manager = super::scoped_session_manager(&state)
                        .ok_or_else(|| AppError::Config("scope_requires_cwd".into()))?;
                    let current_session_id = session_manager.current_session_id()?;
                    let sessions = session_manager
                    .list_sessions()?
                    .into_iter()
                    .map(|(session_id, entry)| {
                        let live_slot = state.registry.get(&session_id);
                        let busy = live_slot.as_ref().is_some_and(|slot| slot.is_turn_running());
                        let interrupted = live_slot.as_ref().is_some_and(|slot| slot.is_interrupted());
                        // Same admission as ordinary disk writes; this is only a list
                        // projection, never an acquisition of control. Open still decides access.
                        let (origin, writable) = if let Some(slot) = live_slot {
                            (slot.origin.clone(), state.controls(&slot))
                        } else {
                            // list_sessions already validated this row. Avoid reloading
                            // the entire session index once per unloaded transcript.
                            let path = session_manager.transcript_path(&session_id);
                            match crate::core::session::transcript::read_header(&path) {
                                Ok(header) => (header.origin, true),
                                Err(error) => {
                                    tracing::warn!(%session_id, %error, "session list could not read origin");
                                    (None, false)
                                }
                            }
                        };
                        let access = if !state.shared || writable { "control" } else { "observe" };
                        let title = entry.title.clone().or_else(|| {
                            // 惰性回填：无持久化 title 时从 transcript 首条 user message 派生，不落盘。
                            let path = session_manager.transcript_path(&session_id);
                            crate::core::session::transcript::read_first_user_message_text(&path, 200)
                                .map(|text| crate::core::session::manager::derive_title_from_user_message(&text))
                        }).or_else(|| Some("New session".to_string()));
                        serde_json::json!({
                            "sessionId": session_id,
                            "origin": origin,
                            "access": access,
                            "updatedAt": entry.updated_at,
                            "cwd": entry.cwd,
                            "worktree": entry.repository.as_ref().is_some_and(|repo| repo.worktree),
                            "isCurrent": current_session_id.as_deref() == Some(entry.session_id.as_str()),
                            "busy": busy,
                            "interrupted": interrupted,
                            "title": title,
                        })
                    })
                    .collect::<Vec<_>>();
                    state.writer.send(OutFrame::Response(ResponseFrame::ok(
                        id,
                        current_session_id.clone(),
                        Some(serde_json::json!({
                            "activeSessionId": current_session_id,
                            "sessionKey": session_manager.current_session_key(),
                            "sessions": sessions,
                        })),
                    )))?;
                }
            }
        }
        ServeCommand::StopBackground {
            id,
            session_id,
            kind,
            task_id,
        } => {
            let Some(slot) = state.registry.get(&session_id) else {
                send_error(&state, id, Some(session_id), "unknown_session")?;
                return Ok(());
            };
            let result = match kind {
                super::types::BackgroundKind::Subagent => slot
                    .ctx
                    .agent_registry
                    .stop_child(&session_id, &task_id)
                    .map(|r| r.wire()),
                super::types::BackgroundKind::Shell => slot
                    .ctx
                    .session_runtime
                    .bash_task_registry
                    .stop_background(&task_id)
                    .await
                    .map_err(|e| e.to_string()),
            }
            .map(|row| json!({"stopping":row["state"] == "stopping", "row":row}));
            match result {
                Ok(result) => state.writer.send(OutFrame::Response(ResponseFrame::ok(
                    id,
                    Some(session_id),
                    Some(result),
                )))?,
                Err(error) => send_error(&state, id, Some(session_id), error)?,
            }
        }
        ServeCommand::GetState { id, session_id } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            let entry = slot.ctx.session_runtime.session.current_session_entry()?;
            let model = slot.ctx.effective_model(entry.as_ref());
            let thinking_level = slot.ctx.resolve_thinking_level(&model, entry.as_ref());
            let agent_mode = slot.ctx.session_runtime.plan_runtime.mode();
            let policy = slot.ctx.session_runtime.plan_runtime.interaction_policy();
            let active_plan = slot.ctx.session_runtime.plan_runtime.active_plan();
            let active_plan_path_raw = active_plan.as_ref().map(|plan| plan.path.clone());
            let context_utilization_ratio = *slot.last_context_ratio.lock();
            let session_todos = crate::core::tools::plan_tool::shared_todo_ops::items_json(
                &slot.ctx.session_runtime.todos_runtime.snapshot_items(),
            );
            let plan_todos = active_plan_path_raw
                .as_ref()
                .and_then(|path| crate::core::plan_runtime::file_store::read_plan(path).ok())
                .map(|plan| {
                    crate::core::tools::plan_tool::shared_todo_ops::items_json(
                        &plan.frontmatter.todos,
                    )
                })
                .unwrap_or_default();
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                Some(serde_json::json!({
                    "sessionId": slot.session_id,
                    "busy": slot.is_turn_running(),
                    "interrupted": slot.is_interrupted(),
                    "workspaceMode": match slot.mode { crate::SessionMode::Code => "code", crate::SessionMode::Claw => "claw" },
                    "cwd": slot.cwd,
                    "cwdMissing": slot.cwd_missing(),
                    "model": model,
                    "thinkingLevel": thinking_level.as_str(),
                    "modelReady": slot.ctx.global_services.llm_resolver.model_ready(
                        entry.as_ref().and_then(|entry| entry.model_override.as_deref()),
                    ),
                    "agentMode": agent_mode.as_str(),
                    "planReview": policy.review,
                    "questionPolicy": policy.questions,
                    "planStart": policy.start,
                    "modeSwitch": policy.mode_switch,
                    "activePlan": active_plan.map(|plan| serde_json::json!({
                        "id": plan.id,
                        "path": crate::infra::platform::format_home_path(&plan.path),
                        "state": plan.state.as_str(),
                    })),
                    "planTodos": plan_todos,
                    "sessionTodos": session_todos,
                    "backgroundTasks":slot.ctx.agent_registry.child_rows(&slot.session_id).into_iter().map(|r|r.wire()).chain(slot.ctx.session_runtime.bash_task_registry.background_rows()).collect::<Vec<_>>(),
                    "contextUtilizationRatio": context_utilization_ratio,
                    "usage": entry.as_ref().and_then(|entry| entry.usage()),
                    "sessionKey": slot.ctx.session_runtime.session.current_session_key(),
                })),
            )))?;
        }
        ServeCommand::IngestAttachment {
            id,
            session_id,
            attachment,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            match ingest_attachment(&slot, &attachment) {
                Ok(response) => {
                    state.writer.send(OutFrame::Response(ResponseFrame::ok(
                        id,
                        Some(slot.session_id.clone()),
                        Some(serde_json::to_value(response)?),
                    )))?;
                }
                Err(error) => {
                    send_error(&state, id, Some(slot.session_id.clone()), error)?;
                }
            }
        }
        ServeCommand::RetainAttachmentLeases {
            id,
            session_id,
            params,
        } => {
            if params.attachments.len() > 512 {
                send_error(&state, id, Some(session_id), "too_many_attachment_leases")?;
                return Ok(());
            }
            let shas = params
                .attachments
                .into_iter()
                .flat_map(|attachment| {
                    std::iter::once(attachment.blob_sha).chain(attachment.provider_sha)
                })
                .collect::<std::collections::BTreeSet<_>>();
            if shas.len() > 512 {
                send_error(&state, id, Some(session_id), "too_many_attachment_leases")?;
                return Ok(());
            }
            let Some(manager) = super::scoped_session_manager(&state) else {
                send_error(&state, id, Some(session_id), "session_manager_unavailable")?;
                return Ok(());
            };
            if manager.get_session_by_id(&session_id)?.is_none() {
                send_error(&state, id, Some(session_id), "unknown_session")?;
                return Ok(());
            }
            match manager
                .attachment_store()
                .retain_pending_batch(&session_id, shas)
            {
                Ok(retained) => {
                    state.writer.send(OutFrame::Response(ResponseFrame::ok(
                        id,
                        Some(session_id),
                        Some(serde_json::to_value(
                            super::types::RetainAttachmentLeasesResponse {
                                retained_shas: retained,
                            },
                        )?),
                    )))?;
                }
                Err(error) => {
                    send_error(&state, id, Some(session_id), error.to_string())?;
                }
            }
        }
        ServeCommand::CacheAttachmentThumbnail {
            id,
            session_id,
            thumbnail,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            match cache_attachment_thumbnail(&slot, &thumbnail) {
                Ok(()) => {
                    state.writer.send(OutFrame::Response(ResponseFrame::ok(
                        id,
                        Some(slot.session_id.clone()),
                        Some(json!({ "cached": true })),
                    )))?;
                }
                Err(error) => {
                    send_error(&state, id, Some(slot.session_id.clone()), error)?;
                }
            }
        }
        ServeCommand::SetInteractionPolicy {
            id,
            session_id,
            setting,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            if slot.is_busy() {
                send_error(&state, id, Some(slot.session_id.clone()), "busy")?;
                return Ok(());
            }
            use crate::core::plan_runtime::interaction::InteractionPolicySetting;
            let runtime = &slot.ctx.session_runtime.plan_runtime;
            let mut policy = runtime.interaction_policy();
            match setting {
                InteractionPolicySetting::Review(value) => policy.review = value,
                InteractionPolicySetting::Questions(value) => policy.questions = value,
                InteractionPolicySetting::Start(value) => policy.start = value,
                InteractionPolicySetting::ModeSwitch(value) => policy.mode_switch = value,
            }
            runtime.set_interaction_policy(policy);
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                None,
            )))?;
        }
        ServeCommand::SetPlanMode {
            id,
            session_id,
            action,
            plan_id,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            if slot.is_busy() {
                send_error(&state, id, Some(slot.session_id.clone()), "busy")?;
                return Ok(());
            }
            match action {
                SetPlanModeAction::Enter => {
                    match slot.ctx.session_runtime.plan_runtime.enter_plan() {
                        Ok(()) => {
                            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                                id,
                                Some(slot.session_id.clone()),
                                Some(plan_state_payload(&slot, None)),
                            )))?;
                        }
                        Err(error) => {
                            send_error(
                                &state,
                                id,
                                Some(slot.session_id.clone()),
                                normalize_plan_runtime_error_code(&error),
                            )?;
                        }
                    }
                }
                SetPlanModeAction::Exit => {
                    match slot.ctx.session_runtime.plan_runtime.exit_plan() {
                        Ok(()) => {
                            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                                id,
                                Some(slot.session_id.clone()),
                                Some(plan_state_payload(&slot, None)),
                            )))?;
                        }
                        Err(error) => {
                            let error_code = match error {
                                PlanRuntimeError::AlreadyInMode(_) => "plan_state_conflict",
                                _ => normalize_plan_runtime_error_code(&error),
                            };
                            send_error(&state, id, Some(slot.session_id.clone()), error_code)?;
                        }
                    }
                }
                SetPlanModeAction::Build => {
                    let build_target = match plan_id {
                        Some(target) => target,
                        None => {
                            match slot.ctx.session_runtime.plan_runtime.default_build_target() {
                                Ok(target) => target,
                                Err(error) => {
                                    send_error(
                                        &state,
                                        id,
                                        Some(slot.session_id.clone()),
                                        normalize_plan_runtime_error_code(&error),
                                    )?;
                                    return Ok(());
                                }
                            }
                        }
                    };
                    match slot.ctx.session_runtime.plan_runtime.build_plan(
                        &build_target,
                        Some(slot.session_id.clone()),
                        slot.ctx.session_runtime.todos_runtime.has_unfinished(),
                    ) {
                        Ok(outcome) => {
                            let response_payload = plan_state_payload(
                                &slot,
                                Some(outcome.plan_path.to_string_lossy().to_string()),
                            );
                            let mut input_message = ChatMessage::user(outcome.entry_line());
                            input_message.kind = crate::core::llm::MessageKind::PlanBuild;
                            let persisted = persist_turn_input_message(
                                &slot,
                                &input_message,
                                &ServeMessageParams::default(),
                            )?;
                            input_message.msg_id = Some(persisted.row_id);
                            start_turn(
                                Arc::clone(&state),
                                slot,
                                id,
                                TurnInput::new(input_message),
                                TurnAck::Payload(response_payload),
                            )
                            .await?;
                        }
                        Err(error) => {
                            send_error(
                                &state,
                                id,
                                Some(slot.session_id.clone()),
                                normalize_plan_runtime_error_code(&error),
                            )?;
                        }
                    }
                }
            }
        }
        ServeCommand::SetModel {
            id,
            session_id,
            model,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            let previous_entry = slot.ctx.session_runtime.session.current_session_entry()?;
            let model_changed = slot.ctx.effective_model(previous_entry.as_ref()) != model;
            if let Err(error) = with_current_model_catalog(&state.cfg, |catalog| {
                catalog.lookup_explicit(&model)?;
                slot.ctx.session_runtime.session.switch_current_model(
                    None,
                    Some(model.as_str()),
                    Some(&slot.ctx.effective_model(None)),
                )
            }) {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    render_error_message(&error),
                )?;
                return Ok(());
            }
            if model_changed {
                let entry = slot.ctx.session_runtime.session.current_session_entry()?;
                let main_call = slot.ctx.resolve_metadata(LlmScene::Main, entry.as_ref())?;
                let updated_runtime_context = {
                    let mut turn_state = slot.turn_state.lock();
                    if let Some(state) = turn_state.as_mut() {
                        state.context_state.apply_limits(&main_call.limits);
                        state.context_budget_chars = state.context_state.context_budget_chars;
                        true
                    } else {
                        false
                    }
                };
                if updated_runtime_context {
                    emit_estimated_context_metrics_snapshot(&slot);
                }
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                Some(serde_json::json!({
                    "sessionId": slot.session_id,
                    "model": model,
                })),
            )))?;
        }
        ServeCommand::SetSessionThinkingLevel {
            id,
            session_id,
            level,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id).await? else {
                return Ok(());
            };
            let entry = slot.ctx.session_runtime.session.current_session_entry()?;
            let model = slot.ctx.effective_model(entry.as_ref());
            if let Some(level) = level {
                let catalog_entry = slot
                    .ctx
                    .global_services
                    .model_catalog
                    .lookup_explicit(&model)?;
                if !catalog_entry
                    .supported_reasoning_levels
                    .iter()
                    .any(|value| value == level.as_str())
                {
                    send_error(
                        &state,
                        id,
                        Some(slot.session_id.clone()),
                        "invalid_thinking_level",
                    )?;
                    return Ok(());
                }
            }
            if let Err(error) = slot.ctx.session_runtime.session.update_session(
                slot.ctx.session_runtime.session.current_session_key(),
                |entry| entry.thinking_level = level.map(|level| level.as_str().to_owned()),
            ) {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    render_error_message(&error),
                )?;
                return Ok(());
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                None,
            )))?;
        }
        ServeCommand::SetThinkingLevel {
            id,
            session_id,
            model,
            level,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            if let Err(error) = slot
                .ctx
                .global_services
                .model_catalog
                .lookup_explicit(&model)
            {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    render_error_message(&error),
                )?;
                return Ok(());
            }
            let Some(parsed_level) = parse_serve_thinking_level(&level) else {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    "invalid_thinking_level",
                )?;
                return Ok(());
            };
            if let Err(error) = slot.ctx.set_model_reasoning_level(&model, parsed_level) {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    render_error_message(&error),
                )?;
                return Ok(());
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                Some(serde_json::json!({
                    "sessionId": slot.session_id,
                    "model": model,
                    "level": parsed_level.as_str(),
                })),
            )))?;
        }
        ServeCommand::SetSpeed {
            id,
            session_id,
            model,
            speed,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            let model = model.trim().to_string();
            let entry = match slot
                .ctx
                .global_services
                .model_catalog
                .lookup_explicit(&model)
            {
                Ok(entry) => entry,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        Some(slot.session_id.clone()),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            if speed != crate::core::llm::Speed::Standard
                && !entry.supported_speeds.contains(&speed)
            {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    "invalid_speed: model does not support this speed",
                )?;
                return Ok(());
            }
            if let Err(error) = slot
                .ctx
                .global_services
                .model_prefs
                .set_speed(&model, speed)
            {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    render_error_message(&error),
                )?;
                return Ok(());
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id, Some(slot.session_id.clone()),
                Some(serde_json::json!({ "sessionId": slot.session_id, "model": model, "speed": speed })),
            )))?;
        }
        ServeCommand::SetContextWindow {
            id,
            session_id,
            model,
            context_window,
        } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            let model = model.trim().to_string();
            let entry = match slot
                .ctx
                .global_services
                .model_catalog
                .lookup_explicit(&model)
            {
                Ok(entry) => entry,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        Some(slot.session_id.clone()),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            if entry.context_window_options.is_empty()
                || !entry.context_window_options.contains(&context_window)
            {
                send_error(
                    &state,
                    id,
                    Some(slot.session_id.clone()),
                    crate::infra::i18n::tr(
                        "serve.contextUnsupported",
                        &[
                            ("model", &model),
                            ("tiers", &format!("{:?}", entry.context_window_options)),
                        ],
                    ),
                )?;
                return Ok(());
            }
            slot.ctx
                .global_services
                .model_prefs
                .set_context_window(&model, Some(context_window))?;
            let current_entry = slot.ctx.session_runtime.session.current_session_entry()?;
            let context_choice_applies = slot.ctx.effective_model(current_entry.as_ref()) == model;
            if context_choice_applies {
                let main_call = slot
                    .ctx
                    .resolve_metadata(LlmScene::Main, current_entry.as_ref())?;
                let updated_runtime_context = {
                    let mut turn_state = slot.turn_state.lock();
                    if let Some(state) = turn_state.as_mut() {
                        state.context_state.apply_limits(&main_call.limits);
                        state.context_budget_chars = state.context_state.context_budget_chars;
                        true
                    } else {
                        false
                    }
                };
                if updated_runtime_context {
                    emit_estimated_context_metrics_snapshot(&slot);
                }
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                Some(serde_json::json!({
                    "sessionId": slot.session_id,
                    "model": model,
                    "contextWindow": context_window,
                })),
            )))?;
        }
        ServeCommand::ListModels { id } => {
            let config = match refresh_all_model_catalogs(&state) {
                Ok(config) => config,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let catalog = state.shared_model_catalog.snapshot();
            let payload = list_models_payload(&config, &catalog, Some(&state.shared_model_prefs));
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(serde_json::to_value(payload).map_err(|error| {
                    AppError::Config(crate::infra::i18n::tr(
                        "serve.serializeFailed",
                        &[("name", "list_models"), ("detail", &error.to_string())],
                    ))
                })?),
            )))?;
        }
        ServeCommand::UpsertModel { id, model } => {
            let result = match upsert_user_model(&state.cfg, model) {
                Ok(model) => model,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            refresh_all_model_catalogs(&state)?;
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(
                    serde_json::to_value(UpsertModelResponse {
                        model: result.model,
                        warnings: result.warnings,
                    })
                    .map_err(|error| {
                        AppError::Config(crate::infra::i18n::tr(
                            "serve.serializeFailed",
                            &[("name", "upsert_model"), ("detail", &error.to_string())],
                        ))
                    })?,
                ),
            )))?;
        }
        ServeCommand::UpsertModels { id, models } => {
            let result = match crate::core::llm::upsert_user_models(&state.cfg, models) {
                Ok(result) => result,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let mut warnings = result.warnings;
            if let Err(error) = refresh_all_model_catalogs(&state) {
                warnings.push(render_error_message(&error));
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(
                    serde_json::to_value(UpsertModelsResponse {
                        models: result.models,
                        warnings,
                    })
                    .map_err(|error| {
                        AppError::Config(crate::infra::i18n::tr(
                            "serve.serializeFailed",
                            &[("name", "upsert_models"), ("detail", &error.to_string())],
                        ))
                    })?,
                ),
            )))?;
        }
        ServeCommand::ListRemoteModels {
            id,
            base_url,
            api,
            api_key,
            api_key_env,
        } => {
            // Runs off the FIFO worker: an upstream that takes the full timeout must not
            // hold back prompts and other commands queued behind it.
            let runtime = state.cfg.llm.runtime();
            let session_id = state.active_session_id();
            tokio::spawn(async move {
                let request = crate::core::llm::remote_models::RemoteModelsRequest {
                    base_url,
                    api,
                    api_key,
                    api_key_env,
                };
                let frame =
                    match crate::core::llm::remote_models::list_remote_models(&runtime, request)
                        .await
                    {
                        Ok(models) => ResponseFrame::ok(
                            id,
                            session_id,
                            serde_json::to_value(ListRemoteModelsPayload { models }).ok(),
                        ),
                        Err(failure) => ResponseFrame::error_with_payload(
                            id,
                            session_id,
                            failure.message(),
                            serde_json::to_value(&failure).unwrap_or_default(),
                        ),
                    };
                if let Err(error) = state.writer.send(OutFrame::Response(frame)) {
                    tracing::warn!(error = %error, "list_remote_models response could not be sent");
                }
            });
        }
        ServeCommand::RemoveProvider { id, key_env } => {
            let result =
                match crate::core::llm::remove_provider(&state.cfg, &state.config_path, &key_env) {
                    Ok(result) => result,
                    Err(error) => {
                        send_error(
                            &state,
                            id,
                            state.active_session_id(),
                            render_error_message(&error),
                        )?;
                        return Ok(());
                    }
                };
            let warnings: Vec<String> = refresh_all_model_catalogs(&state)
                .err()
                .map(|error| render_error_message(&error))
                .into_iter()
                .collect();
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(
                    serde_json::to_value(RemoveProviderResponse {
                        key_env: key_env.trim().to_string(),
                        removed_model_ids: result.removed_model_ids,
                        key_removed: result.key_removed,
                        key_source: result.key_source,
                        warnings,
                    })
                    .map_err(|error| {
                        AppError::Config(crate::infra::i18n::tr(
                            "serve.serializeFailed",
                            &[("name", "remove_provider"), ("detail", &error.to_string())],
                        ))
                    })?,
                ),
            )))?;
        }
        ServeCommand::RemoveModel { id, model_id } => {
            let config_path = &state.config_path;
            if let Err(error) =
                remove_user_model_with_config_path(&state.cfg, Some(config_path), &model_id)
            {
                send_error(
                    &state,
                    id,
                    state.active_session_id(),
                    render_error_message(&error),
                )?;
                return Ok(());
            }
            let warnings = match refresh_all_model_catalogs(&state) {
                Ok(_) => Vec::new(),
                Err(error) => vec![crate::infra::i18n::tr(
                    "serve.modelRemovedRefreshFailed",
                    &[("id", &model_id), ("detail", &render_error_message(&error))],
                )],
            };
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(
                    serde_json::to_value(RemoveModelResponse { model_id, warnings }).map_err(
                        |error| {
                            AppError::Config(crate::infra::i18n::tr(
                                "serve.serializeFailed",
                                &[("name", "remove_model"), ("detail", &error.to_string())],
                            ))
                        },
                    )?,
                ),
            )))?;
        }
        ServeCommand::SetDefaultModel {
            id,
            model_id,
            only_if_unset,
        } => {
            let config_path = &state.config_path;
            let written = crate::core::llm::set_default_model(
                &state.cfg,
                config_path,
                &model_id,
                only_if_unset,
            )?;
            // A failed runtime refresh must not disguise a successful disk write.
            let warnings: Vec<String> = refresh_all_model_catalogs(&state)
                .err()
                .map(|error| render_error_message(&error))
                .into_iter()
                .collect();
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(serde_json::json!({
                    "modelId": model_id,
                    "written": written,
                    "envOverride": std::env::var_os("TOMCAT__LLM__DEFAULT_MODEL").is_some(),
                    "warnings": warnings,
                })),
            )))?;
        }
        ServeCommand::UpdateSubagentSettings {
            id,
            role,
            model,
            thinking_level,
            max_per_session,
            max_total,
        } => {
            save_task_selection(
                &state,
                id,
                crate::infra::config::Selection::Child(role),
                model,
                thinking_level,
                max_per_session,
                max_total,
            )?;
        }
        ServeCommand::UpdateAuxiliarySettings {
            id,
            role,
            model,
            thinking_level,
        } => {
            use super::types::AuxiliaryRole;
            use crate::infra::config::Selection;
            let target = match role {
                AuxiliaryRole::Utility => Selection::Utility,
                AuxiliaryRole::Compaction => Selection::Compaction,
            };
            if model.is_none() && thinking_level.is_none() {
                send_error(
                    &state,
                    id,
                    state.active_session_id(),
                    "Empty auxiliary settings patch",
                )?;
            } else {
                save_task_selection(&state, id, target, model, thinking_level, None, None)?;
            }
        }
        ServeCommand::SetUtilityModel { id, model_id } => {
            crate::core::llm::admin::save_role_settings(
                &state.cfg,
                &state.config_path,
                crate::infra::config::Selection::Utility,
                crate::infra::config::SelectionPatch {
                    model: Some(Some(&model_id)),
                    ..Default::default()
                },
            )?;
            let warnings: Vec<String> = refresh_all_model_catalogs(&state)
                .err()
                .map(|error| render_error_message(&error))
                .into_iter()
                .collect();
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(serde_json::json!({
                    "modelId": model_id,
                    "envOverride": crate::infra::config::environment_locked("llm.title_model"),
                    "warnings": warnings,
                })),
            )))?;
        }
        ServeCommand::SetProviderKey {
            id,
            env_name,
            value,
        } => {
            let status = match set_provider_key(&state.cfg, ProviderKeyInput { env_name, value }) {
                Ok(status) => status,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            refresh_all_model_catalogs(&state)?;
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(
                    serde_json::to_value(SetProviderKeyResponse::from(status)).map_err(
                        |error| {
                            AppError::Config(format!(
                                "serialize set_provider_key payload failed: {error}"
                            ))
                        },
                    )?,
                ),
            )))?;
        }
        ServeCommand::ListProviderKeys { id } => {
            let keys = match list_provider_keys(&state.cfg) {
                Ok(keys) => keys,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(
                    serde_json::to_value(ListProviderKeysPayload { keys }).map_err(|error| {
                        AppError::Config(format!(
                            "serialize list_provider_keys payload failed: {error}"
                        ))
                    })?,
                ),
            )))?;
        }
        ServeCommand::WebSearchSettings { id, context } => {
            let workspace = connector_context_workspace_root(&context)?;
            let settings = super::web_search_settings::read(&state, workspace.as_deref())?;
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                None,
                Some(serde_json::to_value(settings)?),
            )))?;
        }
        ServeCommand::SetWebSearchRouting {
            id,
            context,
            backends,
        } => {
            let workspace = connector_context_workspace_root(&context)?;
            super::web_search_settings::save_order(&state, workspace.as_deref(), backends)?;
            state
                .writer
                .send(OutFrame::Response(ResponseFrame::ok(id, None, None)))?;
        }
        ServeCommand::ClearProviderKey { id, env_name } => {
            let removed = crate::core::llm::admin::clear_provider_key(&state.cfg, &env_name)?;
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                None,
                Some(serde_json::json!({"removed": removed})),
            )))?;
        }
        ServeCommand::GetProjectTrust { id, path } => {
            let root = match ProjectTrustStore::root_for(std::path::Path::new(&path)) {
                Ok(root) => root,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let decision =
                ProjectTrustStore::open(&state.cfg).and_then(|store| store.is_trusted(&root));
            let payload = super::types::ProjectTrustPayload {
                project_root: root.to_string_lossy().into_owned(),
                trusted: decision.as_ref().copied().unwrap_or(false),
                error: decision.err().map(|error| render_error_message(&error)),
            };
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(serde_json::to_value(payload)?),
            )))?;
        }
        ServeCommand::TrustProject { id, project_root } => {
            let result = ProjectTrustStore::open(&state.cfg).and_then(|store| {
                let root = ProjectTrustStore::validate_root(std::path::Path::new(&project_root))?;
                store.trust(&root)?;
                ConnectorRegistry::project_trusted(&state.cfg, &root)?;
                Ok(root)
            });
            let root = match result {
                Ok(root) => root,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(serde_json::to_value(super::types::ProjectTrustPayload {
                    project_root: root.to_string_lossy().into_owned(),
                    trusted: true,
                    error: None,
                })?),
            )))?;
        }
        ServeCommand::ListConnectors { id, context } => {
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let global_config_path = match global_mcp_path(&state.cfg) {
                Ok(path) => path,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let project_config_path = connector
                .mcp_manager()
                .workspace_root()
                .map(|root| project_mcp_path(&state.cfg, root))
                .transpose()?;
            let servers = connector
                .mcp_manager()
                .statuses()
                .into_iter()
                .map(|status| -> Result<serde_json::Value, AppError> {
                    let configured = connector
                        .mcp_manager()
                        .configured_server(&status.config_key);
                    let config_path = match status.source {
                        McpConfigSource::Global => Some(global_config_path.clone()),
                        McpConfigSource::Project => project_config_path.clone(),
                        McpConfigSource::Session => return Err(AppError::Config(
                            "session connectors are not managed by project settings".into(),
                        )),
                    };
                    let config_path = config_path.ok_or_else(|| {
                        AppError::Config(format!(
                            "workspace connector '{}' has no selected workspace path",
                            status.name
                        ))
                    })?;
                    let config_key = status.config_key;
                    let config_path_display = crate::infra::platform::format_home_path(&config_path);
                    Ok(json!({
                        "configKey": config_key,
                        "name": status.name,
                        "source": status.source.wire_scope(),
                        "overridden": status.overridden,
                        "state": status.state.code(),
                        "generation": status.generation,
                        "attempt": status.attempt,
                        "recovery": status.recovery,
                        "toolCount": status.tool_count,
                        "resourceCount": status.resource_count,
                        "transport": if configured.as_ref().is_some_and(|server| server.config.url.is_some()) { "http" } else { "stdio" },
                        "url": configured.as_ref().and_then(|server| server.config.url.clone()),
                        "command": configured.as_ref().map(|server| server.config.command.clone()),
                        "configPath": config_path_display,
                        "configPathRaw": config_path.to_string_lossy().to_string(),
                        "oauthConfigured": configured.as_ref().is_some_and(|server| {
                            server.config.oauth.is_some()
                                || server.config.auth.as_deref() == Some("oauth")
                                || status.state.code() == "needs_authorization"
                        }),
                        "auth": configured.as_ref().and_then(|server| server.config.auth.clone()),
                        "error": match &status.state {
                            ServerState::Failed(error) => Some(error.clone()),
                            _ => None,
                        },
                        "toolFilter": configured.as_ref().map(|server| {
                            json!({
                                "include": server.config.tool_filter.include,
                                "exclude": server.config.tool_filter.exclude,
                            })
                        }),
                    }))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let config_paths = json!({
                "global": {
                    "display": crate::infra::platform::format_home_path(&global_config_path),
                    "raw": global_config_path.to_string_lossy().to_string(),
                },
                "workspace": project_config_path.as_ref().map(|path| json!({
                    "display": crate::infra::platform::format_home_path(path),
                    "raw": path.to_string_lossy().to_string(),
                })),
            });
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(json!({
                    "connectors": servers,
                    "configPaths": config_paths,
                    "project": connector.mcp_manager().project_root().map(|root| json!({
                        "root": root.to_string_lossy().to_string(),
                        "trusted": connector.mcp_manager().project_trusted(),
                    })),
                })),
            )))?;
        }
        ServeCommand::ListConnectorTools {
            id,
            config_key,
            context,
        } => {
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let catalog = match connector.mcp_manager().tool_catalog_snapshot(&config_key) {
                Ok(catalog) => catalog,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let payload = super::types::ListConnectorToolsPayload {
                config_key: catalog.config_key,
                generation: catalog.generation,
                attempt: catalog.attempt,
                tools: catalog
                    .tools
                    .into_iter()
                    .map(|tool| super::types::ConnectorToolPayload {
                        model_name: tool.name,
                        label: tool.raw_name.clone(),
                        raw_name: tool.raw_name,
                        description: tool.description,
                        enabled: tool.enabled,
                    })
                    .collect(),
            };
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(serde_json::to_value(payload)?),
            )))?;
        }
        ServeCommand::AddConnector {
            id,
            name,
            command,
            args,
            url,
            mut headers,
            oauth,
            env,
            auth,
            scope,
            context,
            trust_project,
        } => {
            if trust_project && scope != ConnectorScope::Workspace {
                send_error(
                    &state,
                    id,
                    state.active_session_id(),
                    "trustProject is only valid for Workspace connectors",
                )?;
                return Ok(());
            }
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let static_bearer = headers.iter().find_map(|(key, value)| {
                key.eq_ignore_ascii_case("authorization")
                    .then(|| {
                        value
                            .strip_prefix("Bearer ")
                            .or_else(|| value.strip_prefix("bearer "))
                    })
                    .flatten()
                    .map(ToOwned::to_owned)
            });
            let has_authorization_header = headers
                .keys()
                .any(|key| key.eq_ignore_ascii_case("authorization"));
            if has_authorization_header && static_bearer.is_none() {
                return Err(AppError::Config(
                    "Authorization headers must use the Bearer scheme".to_string(),
                ));
            }
            if has_authorization_header && auth.as_deref() == Some("oauth") {
                return Err(AppError::Config(
                    "OAuth connectors cannot include a static Authorization header".to_string(),
                ));
            }
            if auth.as_deref() == Some("bearer") && static_bearer.is_none() {
                return Err(AppError::Config(
                    "Bearer connectors require an Authorization header".to_string(),
                ));
            }
            if auth.as_deref() == Some("none") && static_bearer.is_some() {
                return Err(AppError::Config(
                    "auth=none cannot be combined with an Authorization header".to_string(),
                ));
            }
            headers.retain(|key, _| !key.eq_ignore_ascii_case("authorization"));
            let auth = auth
                .or_else(|| static_bearer.as_ref().map(|_| "bearer".to_string()))
                .unwrap_or_else(|| "none".to_string());
            let oauth = oauth
                .map(serde_json::from_value::<McpOAuthConfig>)
                .transpose()
                .map_err(|error| {
                    AppError::Config(crate::infra::i18n::tr(
                        "serve.oauthConfig",
                        &[("detail", &error.to_string())],
                    ))
                })?;
            let token_resource = url.clone();
            let config = McpServerConfig {
                command,
                args,
                url,
                auth: Some(auth),
                headers,
                oauth,
                env,
                ..Default::default()
            };
            let use_workspace = matches!(scope, ConnectorScope::Workspace);
            let workspace_root = connector_context_workspace_root(&context)?;
            let project_root = if use_workspace {
                Some(ProjectTrustStore::root_for(
                    workspace_root.as_deref().ok_or_else(|| {
                        AppError::Config(crate::infra::i18n::tr("serve.projectRequired", &[]))
                    })?,
                )?)
            } else {
                None
            };
            let config_path = if use_workspace {
                let workspace_root = workspace_root.as_deref().ok_or_else(|| {
                    AppError::Config(crate::infra::i18n::tr("serve.projectRequired", &[]))
                })?;
                project_mcp_path(&state.cfg, workspace_root)?
            } else {
                global_mcp_path(&state.cfg)?
            };
            let config_key = connector_config_key(&config_path, &name)?;
            let result = if use_workspace {
                add_project_server(
                    &state.cfg,
                    workspace_root.as_deref().expect("validated workspace root"),
                    name.clone(),
                    config,
                )
            } else {
                add_global_server(&state.cfg, name.clone(), config)
            };
            if let Err(error) = result {
                send_error(
                    &state,
                    id,
                    state.active_session_id(),
                    render_error_message(&error),
                )?;
                return Ok(());
            }
            let manager = connector.mcp_manager();
            let post_save_error = (|| -> Result<(), AppError> {
                ConnectorRegistry::synchronize_cached_config_change(
                    &state.cfg,
                    if use_workspace {
                        McpConfigSource::Project
                    } else {
                        McpConfigSource::Global
                    },
                    workspace_root.as_deref(),
                )?;
                if trust_project {
                    let root = project_root.as_deref().expect("validated workspace root");
                    ProjectTrustStore::open(&state.cfg)?.trust(root)?;
                    ConnectorRegistry::project_trusted(&state.cfg, root)?;
                }
                if let Some(token) = static_bearer {
                    manager.save_static_bearer(&config_key, token, token_resource)?;
                }
                Ok(())
            })()
            .err()
            .map(|error| render_error_message(&error));
            if let Some(error) = post_save_error {
                state.writer.send(OutFrame::Response(ResponseFrame::ok(
                    id,
                    state.active_session_id(),
                    Some(json!({
                        "name": name,
                        "configKey": config_key,
                        "configSaved": true,
                        "connectionStarted": false,
                        "postSaveError": error,
                    })),
                )))?;
                return Ok(());
            }
            let connection_started = !use_workspace || manager.project_trusted();
            if connection_started {
                let connect_key = config_key.clone();
                tokio::spawn(async move {
                    if let Err(error) = manager.connect_server(&connect_key).await {
                        warn!(config_key = %connect_key, error = %error, "connector configuration saved but server is not ready yet");
                    }
                });
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(json!({
                    "name": name,
                    "configKey": config_key,
                    "configSaved": true,
                    "connectionStarted": connection_started,
                })),
            )))?;
        }
        ServeCommand::RemoveConnector {
            id,
            config_key,
            context,
        } => {
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let manager = connector.mcp_manager();
            let source = match manager.configured_server_source(&config_key) {
                Ok(source) => source,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let removal = manager.remove_configured_server(&config_key, &state.cfg);
            // Removal may have saved the file before credential cleanup failed.
            // Reconcile every affected cache even on that partial failure.
            let synchronized = ConnectorRegistry::synchronize_cached_config_change(
                &state.cfg,
                source,
                manager.workspace_root(),
            );
            if let Err(error) = &synchronized {
                warn!(error = %error, "MCP cache reconciliation failed after removal");
            }
            let removed = match removal {
                Ok(removed) => removed,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            synchronized?;
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(json!({ "configKey": config_key, "removed": removed })),
            )))?;
        }
        ServeCommand::TestConnector {
            id,
            config_key,
            context,
        } => {
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let session_id = state.active_session_id();
            tokio::spawn(async move {
                let response = match connector.mcp_manager().test_server(&config_key).await {
                    Ok(()) => ResponseFrame::ok(
                        id,
                        session_id,
                        Some(json!({ "configKey": config_key, "connected": true })),
                    ),
                    Err(error) => {
                        ResponseFrame::error(id, session_id, render_error_message(&error))
                    }
                };
                if let Err(error) = state.writer.send(OutFrame::Response(response)) {
                    warn!(%error, "connector test response failed");
                }
            });
        }
        ServeCommand::LoginConnector {
            id,
            config_key,
            context,
        } => {
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let login_key = config_key.clone();
            tokio::spawn(async move {
                // Keep this login visible to cancellation and logout across workspace changes.
                if let Err(error) = connector.mcp_manager().login_server(&login_key).await {
                    warn!(config_key = %login_key, error = %error, "connector OAuth login failed");
                }
            });
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(json!({ "configKey": config_key, "authorizing": true })),
            )))?;
        }
        ServeCommand::CancelLoginConnector {
            id,
            config_key,
            context,
        } => {
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let cancelled = connector.mcp_manager().cancel_login(&config_key);
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(json!({ "configKey": config_key, "cancelled": cancelled })),
            )))?;
        }
        ServeCommand::LogoutConnector {
            id,
            config_key,
            context,
        } => {
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let removed = connector.logout_server(&config_key)?;
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(json!({ "configKey": config_key, "loggedOut": removed })),
            )))?;
        }
        ServeCommand::ReloadConnector {
            id,
            config_key,
            context,
        } => {
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let receipt = match connector.request_reload(&config_key) {
                Ok(receipt) => receipt,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(serde_json::to_value(receipt)?),
            )))?;
        }
        ServeCommand::SetConnectorToolFilter {
            id,
            config_key,
            include,
            exclude,
            context,
        } => {
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let manager = connector.mcp_manager();
            let source = match manager.configured_server_source(&config_key) {
                Ok(source) => source,
                Err(error) => {
                    send_error(
                        &state,
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                    )?;
                    return Ok(());
                }
            };
            let filter = ToolFilter { include, exclude };
            if let Err(error) = manager.set_configured_tool_filter(&config_key, filter, &state.cfg)
            {
                send_error(
                    &state,
                    id,
                    state.active_session_id(),
                    render_error_message(&error),
                )?;
                return Ok(());
            }
            if let Err(error) = ConnectorRegistry::synchronize_cached_config_change(
                &state.cfg,
                source,
                manager.workspace_root(),
            ) {
                send_error(
                    &state,
                    id,
                    state.active_session_id(),
                    render_error_message(&error),
                )?;
                return Ok(());
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(json!({ "configKey": config_key, "updated": true })),
            )))?;
        }
        ServeCommand::SetConnectorToolEnabled {
            id,
            config_key,
            raw_name,
            enabled,
            context,
        } => {
            let connector = match resolve_connector_registry_for_context(&state, &context) {
                Ok(connector) => connector,
                Err(error) => {
                    state
                        .writer
                        .send(OutFrame::Response(ResponseFrame::error_with_payload(
                            id,
                            state.active_session_id(),
                            render_error_message(&error),
                            set_connector_tool_enabled_payload(
                                &config_key,
                                &raw_name,
                                enabled,
                                false,
                                false,
                            ),
                        )))?;
                    return Ok(());
                }
            };
            let manager = connector.mcp_manager();
            let source = match manager.configured_server_source(&config_key) {
                Ok(source) => source,
                Err(error) => {
                    state
                        .writer
                        .send(OutFrame::Response(ResponseFrame::error_with_payload(
                            id,
                            state.active_session_id(),
                            render_error_message(&error),
                            set_connector_tool_enabled_payload(
                                &config_key,
                                &raw_name,
                                enabled,
                                false,
                                false,
                            ),
                        )))?;
                    return Ok(());
                }
            };
            if let Err(error) =
                manager.set_configured_tool_enabled(&config_key, &raw_name, enabled, &state.cfg)
            {
                let message = render_error_message(&error.error);
                state
                    .writer
                    .send(OutFrame::Response(ResponseFrame::error_with_payload(
                        id,
                        state.active_session_id(),
                        message,
                        set_connector_tool_enabled_payload(
                            &config_key,
                            &raw_name,
                            enabled,
                            error.config_saved,
                            false,
                        ),
                    )))?;
                return Ok(());
            }
            if let Err(error) = ConnectorRegistry::synchronize_cached_config_change(
                &state.cfg,
                source,
                manager.workspace_root(),
            ) {
                state
                    .writer
                    .send(OutFrame::Response(ResponseFrame::error_with_payload(
                        id,
                        state.active_session_id(),
                        render_error_message(&error),
                        set_connector_tool_enabled_payload(
                            &config_key,
                            &raw_name,
                            enabled,
                            true,
                            false,
                        ),
                    )))?;
                return Ok(());
            }
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                state.active_session_id(),
                Some(set_connector_tool_enabled_payload(
                    &config_key,
                    &raw_name,
                    enabled,
                    true,
                    true,
                )),
            )))?;
        }
        ServeCommand::DiscardDetachedSession { id, session_id } => {
            if state.registry.get(&session_id).is_some() {
                send_error(&state, id, Some(session_id), "session_is_live")?;
                return Ok(());
            }
            let sessions_dir = crate::resolve_sessions_dir(&state.cfg)?;
            let lookup = SessionManager::new(sessions_dir.clone());
            let Some(entry) = lookup.get_session_by_id(&session_id)? else {
                state.writer.send(OutFrame::Response(ResponseFrame::ok(
                    id,
                    Some(session_id.clone()),
                    Some(serde_json::json!({ "discarded": false, "sessionId": session_id })),
                )))?;
                return Ok(());
            };
            let manager = SessionManager::new_scoped(sessions_dir, entry.session_key);
            let trail = crate::resolve_agent_trail_dir(&state.cfg)?;
            let outcome = manager
                .begin_delete_session(&session_id)?
                .commit(Some(&trail))?;
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(session_id.clone()),
                Some(serde_json::json!({ "discarded": true, "warnings": outcome.warnings, "sessionId": session_id })),
            )))?;
        }
        ServeCommand::CloseSession { id, session_id } => {
            let Some(slot) = resolve_slot_or_error(&state, id.clone(), session_id.clone()).await?
            else {
                return Ok(());
            };
            if state.shared && !state.controls(&slot) {
                state.clear_displayed_session(&slot.session_id);
                state.writer.send(OutFrame::Response(ResponseFrame::ok(
                    id,
                    Some(slot.session_id.clone()),
                    Some(serde_json::json!({"closed":true,"sessionId":slot.session_id})),
                )))?;
                return Ok(());
            }
            state
                .ask_question
                .cancel_live_session(&slot.session_id, "close_session");
            state.stop_slot_work(&slot).await?;
            cleanup_session_slot(&state, &slot, super::SlotCleanup::Close).await?;
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                Some(serde_json::json!({ "closed": true, "sessionId": slot.session_id })),
            )))?;
        }
        other => {
            send_error(
                &state,
                other.command_id().map(ToOwned::to_owned),
                other.session_id().map(ToOwned::to_owned),
                format!("unknown_command: {}", other.wire_type()),
            )?;
        }
    }

    Ok(())
}

/// Overlay UI-only tool displays and titles on this page, never on model history.
fn decorate_page(
    transcript_path: &std::path::Path,
    entries: &mut [TranscriptEntry],
) -> Result<(), AppError> {
    let oldest_page_message_at = entries
        .iter()
        .filter_map(|entry| match entry {
            TranscriptEntry::Message(message) => DateTime::parse_from_rfc3339(&message.timestamp)
                .ok()
                .map(|timestamp| timestamp.with_timezone(&Utc)),
            _ => None,
        })
        .min();
    let wanted = entries
        .iter()
        .filter_map(|entry| match entry {
            TranscriptEntry::Message(message) => message
                .message
                .get("tool_call_id")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let displays = read_tool_displays_for_calls(transcript_path, &wanted, oldest_page_message_at)?;
    for entry in entries.iter_mut() {
        let TranscriptEntry::Message(message) = entry else {
            continue;
        };
        let Some(tool_call_id) = message
            .message
            .get("tool_call_id")
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        let Some(display) = displays.get(tool_call_id) else {
            continue;
        };
        let object = message.message.as_object_mut().ok_or_else(|| {
            AppError::Config(crate::infra::i18n::tr("serve.toolMessageObject", &[]))
        })?;
        object.insert("tool_display".to_string(), serde_json::to_value(display)?);
    }
    crate::core::session::turn_title_sidecar::apply_page(
        transcript_path,
        entries,
        oldest_page_message_at,
    )
}

pub(super) async fn resolve_slot_or_error(
    state: &ServeState,
    id: Option<String>,
    session_id: Option<String>,
) -> Result<Option<Arc<super::registry::SessionSlot>>, AppError> {
    let resolved = match state.resolve_session_id(session_id.as_deref()) {
        Ok(resolved) => resolved,
        Err(error) if is_config_error(&error, "unknown_session") => {
            send_error(state, id, session_id, "unknown_session")?;
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let Some(slot) = state.registry.get(&resolved) else {
        send_error(state, id, Some(resolved), "unknown_session")?;
        return Ok(None);
    };
    Ok(Some(slot))
}

fn connector_context_workspace_root(
    context: &super::types::ConnectorContext,
) -> Result<Option<std::path::PathBuf>, AppError> {
    let Some(workspace_root) = context.workspace_root.as_deref() else {
        return Ok(None);
    };
    if workspace_root.trim().is_empty() {
        return Err(AppError::Config(
            "connector context workspaceRoot cannot be empty".to_string(),
        ));
    }
    let root = crate::normalize_path(workspace_root)?;
    if !root.is_dir() {
        return Err(AppError::Config(format!(
            "connector context workspaceRoot must be an existing directory: {}",
            root.display()
        )));
    }
    Ok(Some(root))
}

fn resolve_connector_registry_for_context(
    state: &ServeState,
    context: &super::types::ConnectorContext,
) -> Result<Arc<crate::core::connector::ConnectorRegistry>, AppError> {
    if !state.cfg.connector.enabled {
        return Err(AppError::Config(
            "connector support is disabled".to_string(),
        ));
    }
    let workspace_root = connector_context_workspace_root(context)?;
    // ConnectorRegistry owns the process-wide identity cache. Settings and chat
    // both resolve through it, keyed by the explicit workspace context.
    let registry = ConnectorRegistry::create_and_start_with_environment(
        &state.cfg,
        workspace_root.as_deref(),
        state.child_environment(),
    )?;
    let mut current = state.settings_connector.lock();
    // A command racing EOF must not reattach a registry after disconnect.
    if !state.is_closed() {
        *current = Some(registry.clone());
    }
    Ok(registry)
}

fn save_task_selection(
    state: &ServeState,
    id: Option<String>,
    role: crate::infra::config::Selection,
    model: Option<Option<String>>,
    level: Option<Option<String>>,
    max_per_session: Option<std::num::NonZeroU32>,
    max_total: Option<std::num::NonZeroU32>,
) -> Result<(), AppError> {
    // An empty legacy child patch is a no-op. A present null still resets the field.
    if model.is_none() && level.is_none() && max_per_session.is_none() && max_total.is_none() {
        state.writer.send(OutFrame::Response(ResponseFrame::ok(
            id,
            state.active_session_id(),
            Some(json!({"warnings": []})),
        )))?;
        return Ok(());
    }
    let effort = level
        .map(|v| {
            v.map(|s| {
                crate::ThinkingLevel::parse(&s)
                    .ok_or_else(|| AppError::Config("Unknown thinkingLevel".into()))
            })
            .transpose()
        })
        .transpose()?;
    let patch = crate::infra::config::SelectionPatch {
        model: model.as_ref().map(|v| v.as_deref()),
        effort,
        max_per_session,
        max_total,
        ..Default::default()
    };
    crate::core::llm::admin::save_role_settings(&state.cfg, &state.config_path, role, patch)?;
    let warnings: Vec<_> = refresh_all_model_catalogs(state)
        .err()
        .map(|_| crate::infra::i18n::tr("configTool.roleDeferred", &[]))
        .into_iter()
        .collect();
    state.writer.send(OutFrame::Response(ResponseFrame::ok(
        id,
        state.active_session_id(),
        Some(json!({"warnings":warnings})),
    )))?;
    Ok(())
}

/// One catalog projection for the Native/ACP command and offline `serve models`.
/// Offline discovery does not load the preference store (loading can create/repair files).
pub(crate) fn list_models_payload(
    config: &AppConfig,
    catalog: &crate::core::llm::ModelCatalog,
    prefs: Option<&crate::ModelPrefsStore>,
) -> ListModelsPayload {
    use crate::infra::config::{environment_locked, ContextConfig, ModelRole, Selection};
    let roles = [
        ModelRole::Explorer,
        ModelRole::PlanReviewer,
        ModelRole::Worker,
    ];
    let effort = |v: Option<crate::ThinkingLevel>| v.map(|l| l.as_str().to_owned());
    ListModelsPayload {
        limit_defaults: Some(super::types::LimitDefaults {
            context_window_fallback: config.context.context_window_fallback,
            output_reserve_tokens: config.context.output_reserve_tokens,
            anthropic_max_output_tokens:
                crate::core::llm::thinking_policy::UNKNOWN_ANTHROPIC_MAX_OUTPUT_TOKENS,
            estimate_divisor: ContextConfig::ESTIMATE_DIVISOR,
            estimate_cap: ContextConfig::ESTIMATE_CAP,
        }),
        compaction_model_id: config.context.compaction_model.trim().into(),
        utility_thinking_level: effort(config.llm.title_thinking_level),
        compaction_thinking_level: effort(config.context.compaction_thinking_level),
        subagent_thinking_levels: roles
            .into_iter()
            .map(|r| (r.key().into(), effort(r.thinking_level(config))))
            .collect(),
        locked_model_keys: Selection::TASKS
            .into_iter()
            .flat_map(|r| {
                let (m, e) = r.keys();
                [m, e]
            })
            .filter(|k| environment_locked(k))
            .map(str::to_owned)
            .collect(),
        models: match prefs {
            Some(prefs) => list_model_views_with_prefs(catalog, prefs),
            None => crate::core::llm::list_model_views(catalog),
        },
        default_model_id: config.llm.default_model.trim().to_owned(),
        worker_limits: Some(super::types::WorkerLimits {
            max_per_session: config.subagents.worker.max_per_session,
            max_total: config.subagents.worker.max_total,
        }),
        worker_thinking_level: effort(ModelRole::Worker.thinking_level(config)),
        subagent_models: roles
            .into_iter()
            .map(|r| (r.key().to_owned(), r.selected(config).unwrap_or_default()))
            .collect(),
        plan_reviewer_model_locked: environment_locked("subagents.plan_reviewer.model"),
        utility_model_id: config
            .llm
            .title_model
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_owned(),
        warnings: catalog.diagnostics().to_vec(),
    }
}

/// Returns the applied selection config so callers report the same default the resolvers use.
pub(super) fn refresh_all_model_catalogs(state: &ServeState) -> Result<AppConfig, AppError> {
    let config = crate::infra::config::load_model_selection_config(&state.config_path, &state.cfg)?;
    refresh_model_runtime(state, &config)?;
    Ok(config)
}

/// Apply a disk-backed config snapshot to every active resolver before the next model decision.
/// The catalog reload keeps add/edit/key workflows working; resolver refresh specifically avoids
/// a deleted default/reference surviving in an already-open session.
fn refresh_model_runtime(state: &ServeState, config: &AppConfig) -> Result<(), AppError> {
    state.shared_model_catalog.reload(config)?;
    for summary in state.registry.list() {
        if let Some(slot) = state.registry.get(&summary.session_id) {
            slot.ctx
                .global_services
                .llm_resolver
                .reload_config(config.clone());
        }
    }
    Ok(())
}

fn require_matching_cwd(actual: Option<&str>, requested: &std::path::Path) -> Result<(), AppError> {
    let actual = actual.map(crate::normalize_path).transpose()?;
    if actual.as_deref() != Some(requested) {
        return Err(AppError::Config("session_cwd_mismatch".into()));
    }
    Ok(())
}

async fn open_existing_session_slot(
    state: Arc<ServeState>,
    session_id: &str,
    requested_cwd: Option<&std::path::Path>,
) -> Result<Arc<super::registry::SessionSlot>, AppError> {
    if !state.shared && state.registry.len() >= state.registry.max_sessions() {
        return Err(AppError::Config("too_many_sessions".to_string()));
    }
    let scope = if let Some(cwd) = requested_cwd {
        super::registry::ConnectionScope {
            // ACP load always requires the original execution key, even across linked worktrees.
            session: crate::session_key_for_agent(&state.cfg.agent.id, SessionMode::Code, cwd)
                .into(),
            mode: SessionMode::Code,
            cwd: Some(cwd.to_string_lossy().into_owned()),
        }
    } else {
        state
            .current_scope()
            .ok_or_else(|| AppError::Config("unknown_session".to_string()))?
    };
    let window =
        SessionManager::new_scoped(crate::resolve_sessions_dir(&state.cfg)?, scope.session);
    let entry = window
        .visible_entry(session_id)
        .map_err(|error| {
            if is_config_error(&error, "session_scope_mismatch") {
                AppError::Config("unknown_session".into())
            } else {
                error
            }
        })?
        .ok_or_else(|| {
            // Keep absence distinct until the transport has chosen its recovery semantics.
            AppError::Config("missing_session_record".into())
        })?;
    if let Some(cwd) = requested_cwd {
        require_matching_cwd(entry.cwd.as_deref(), cwd)?;
    }
    if state.shared {
        state.ensure_capacity().await?;
    }
    let cwd = entry.cwd.clone().or_else(|| {
        (entry.session_key == window.current_session_key())
            .then_some(scope.cwd)
            .flatten()
    });
    super::create_or_load_session_slot(
        state,
        super::types::NewSessionParams {
            cwd,
            detached: false,
            resume_current: false,
            mode: Some(match scope.mode {
                SessionMode::Code => ServeSessionMode::Code,
                SessionMode::Claw => ServeSessionMode::Claw,
            }),
        },
        false,
        Some(entry),
        None,
    )
    .await
}

fn plan_state_payload(
    slot: &super::registry::SessionSlot,
    plan_path_override: Option<String>,
) -> serde_json::Value {
    let plan_runtime = &slot.ctx.session_runtime.plan_runtime;
    let active_plan = plan_runtime.active_plan().map(|plan| {
        let path = plan_path_override
            .clone()
            .unwrap_or_else(|| crate::infra::platform::format_home_path(&plan.path));
        serde_json::json!({
            "id": plan.id,
            "path": path,
            "state": plan.state.as_str(),
        })
    });
    serde_json::json!({
        "sessionId": slot.session_id,
        "agentMode": plan_runtime.mode().as_str(),
        "activePlan": active_plan,
        "sessionKey": slot.ctx.session_runtime.session.current_session_key(),
    })
}

fn checkpoint_label(kind: &crate::core::CheckpointKind) -> Option<&str> {
    match kind {
        crate::core::CheckpointKind::Manual { label } => Some(label.as_str()),
        _ => None,
    }
}

fn checkpoint_changed_files(meta: &crate::core::CheckpointMeta) -> Vec<String> {
    meta.notes
        .as_ref()
        .and_then(|notes| notes.get("changedPaths"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .filter(|path| !path.trim().is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn checkpoint_meta_payload(meta: crate::core::CheckpointMeta) -> serde_json::Value {
    let kind = checkpoint_kind_label(&meta.kind).to_string();
    let label = checkpoint_label(&meta.kind).map(ToOwned::to_owned);
    let changed_files = checkpoint_changed_files(&meta);
    let crate::core::CheckpointMeta {
        id,
        session_id,
        turn_id,
        git_commit,
        message_anchor,
        created_at,
        ..
    } = meta;
    json!({
        "id": id.to_string(),
        "sessionId": session_id,
        "turnId": turn_id,
        "kind": kind,
        "label": label,
        "gitCommit": git_commit,
        "messageAnchor": message_anchor,
        "createdAt": created_at,
        "changedFiles": changed_files,
    })
}

fn restore_core_payload(report: RestoreCoreReport) -> serde_json::Value {
    let kind = checkpoint_kind_label(&report.meta.kind).to_string();
    let label = checkpoint_label(&report.meta.kind).map(ToOwned::to_owned);
    let RestoreCoreReport {
        changed_paths,
        dry_run,
        meta,
        restored_paths,
        revert_files,
        reloaded_plan_id,
        summary,
        transcript_truncated,
        warnings,
    } = report;
    let crate::core::CheckpointMeta {
        id,
        session_id,
        turn_id,
        message_anchor,
        created_at,
        ..
    } = meta;
    json!({
        "checkpointId": id.to_string(),
        "sessionId": session_id,
        "turnId": turn_id,
        "kind": kind,
        "label": label,
        "messageAnchor": message_anchor,
        "createdAt": created_at,
        "changedPaths": changed_paths,
        "restoredPaths": restored_paths,
        "dryRun": dry_run,
        "revertFiles": revert_files,
        "transcriptTruncated": transcript_truncated,
        "reloadedPlanId": reloaded_plan_id,
        "summary": summary,
        "warnings": warnings,
    })
}

fn normalize_plan_runtime_error_code(error: &PlanRuntimeError) -> &'static str {
    match error {
        PlanRuntimeError::AlreadyInMode(_) => "plan_already_in_mode",
        PlanRuntimeError::UnsafePlanId(_) | PlanRuntimeError::Io(_) => "plan_io_error",
        PlanRuntimeError::BuildBlocked(_) => "plan_build_blocked",
        PlanRuntimeError::BuildPlanNotFound { .. }
        | PlanRuntimeError::BuildPlanPathNotFound { .. } => "plan_not_found",
    }
}

pub(crate) async fn start_turn(
    state: Arc<ServeState>,
    slot: Arc<super::registry::SessionSlot>,
    id: Option<String>,
    input_message: TurnInput,
    ack: TurnAck,
) -> Result<(), AppError> {
    start_turn_with_token(state, slot, id, input_message, ack, None).await
}

async fn start_turn_with_token(
    state: Arc<ServeState>,
    slot: Arc<super::registry::SessionSlot>,
    id: Option<String>,
    input_message: TurnInput,
    ack: TurnAck,
    requested_token: Option<tokio_util::sync::CancellationToken>,
) -> Result<(), AppError> {
    if state.shared && !state.controls(&slot) {
        return Err(AppError::Config("read_only_session".into()));
    }
    if slot.cwd_missing() {
        return Err(AppError::Config("session_cwd_missing".into()));
    }
    if !slot.mark_busy() {
        if id.is_some() {
            send_error(&state, id, Some(slot.session_id.clone()), "busy")?;
        }
        return Ok(());
    }
    let report_turn = matches!(ack, TurnAck::ChildReports);
    if report_turn && slot.auto_turns.load(Ordering::SeqCst) >= crate::api::chat::AUTO_TURN_BUDGET {
        slot.busy.store(false, Ordering::SeqCst);
        return Ok(());
    }
    slot.reset_terminal_emitted();
    slot.ctx.session_runtime.steering_queue.lock().open();

    let turn_token = {
        let mut current = slot.ctx.session_runtime.cancel_token.lock();
        let token = if report_turn {
            // Interrupt racing admission either cancelled our predecessor, or will cancel us.
            if current.is_cancelled() || state.is_closed() {
                slot.busy.store(false, Ordering::SeqCst);
                slot.ctx
                    .session_runtime
                    .steering_queue
                    .lock()
                    .close_and_clear();
                return Ok(());
            }
            slot.auto_turns.fetch_add(1, Ordering::SeqCst);
            current.child_token()
        } else {
            if input_message.message.is_some() {
                slot.auto_turns.store(0, Ordering::SeqCst);
            }
            requested_token.unwrap_or_else(|| state.lifetime.child_token())
        };
        *current = token.clone();
        token
    };
    let prepared = (|| {
        slot.ctx
            .agent_registry
            .rearm_root(&slot.session_id, turn_token.child_token())
            .map_err(|error| {
                AppError::Config(crate::infra::i18n::tr(
                    "terminal.rearmFailed",
                    &[("detail", &error.to_string())],
                ))
            })?;
        if !report_turn {
            state.set_active_session(&slot.session_id)?;
        }
        let payload = match ack {
            TurnAck::Accepted => Some(serde_json::json!({ "accepted": true })),
            TurnAck::Payload(payload) => Some(payload),
            TurnAck::Silent | TurnAck::ChildReports => None,
        };
        if let Some(payload) = payload {
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(slot.session_id.clone()),
                Some(payload),
            )))?;
        }
        Ok::<(), AppError>(())
    })();
    if let Err(error) = prepared {
        // No task owns the admission yet; every failed setup path must release it.
        turn_token.cancel();
        slot.ctx
            .session_runtime
            .steering_queue
            .lock()
            .close_and_clear();
        slot.mark_idle();
        return Err(error);
    }

    // Install the handle before an immediately completed turn can clear it.
    let mut running = slot.run_task.lock();
    let slot_for_task = Arc::clone(&slot);
    let state_for_task = Arc::clone(&state);
    let handle = tokio::spawn(async move {
        let result = std::panic::AssertUnwindSafe(run_slot_turn(
            Arc::clone(&slot_for_task),
            input_message,
            turn_token,
        ))
        .catch_unwind()
        .await;
        let outcome = match &result {
            Ok(Ok(crate::AgentRunOutcome::Completed(_))) => {
                crate::infra::events::AgentIdleOutcome::Completed
            }
            Ok(Ok(crate::AgentRunOutcome::Interrupted(_))) => {
                crate::infra::events::AgentIdleOutcome::Interrupted
            }
            _ => crate::infra::events::AgentIdleOutcome::Failed,
        };
        let failure = match &result {
            Ok(Ok(crate::AgentRunOutcome::Failed(error))) | Ok(Err(error)) => {
                Some(crate::infra::events::TurnFailure {
                    kind: crate::infra::error::classify_llm_failure(error).kind,
                    phase: crate::infra::error::llm_stage(error),
                })
            }
            _ => None,
        };
        match result {
            Ok(Ok(crate::AgentRunOutcome::Completed(_))) => {}
            Ok(Ok(crate::AgentRunOutcome::Interrupted(_))) => {
                if let Err(error) = slot_for_task
                    .ctx
                    .session_runtime
                    .plan_runtime
                    .park_executing_plan()
                {
                    tracing::warn!(
                        session_id = %slot_for_task.session_id,
                        error = %error,
                        "failed to park executing plan after serve interruption"
                    );
                }
            }
            Ok(Ok(crate::AgentRunOutcome::Failed(error))) => {
                emit_agent_end_once(
                    &state_for_task,
                    &slot_for_task,
                    render_error_message(&error),
                );
            }
            Ok(Err(error)) => {
                tracing::error!(session_id = %slot_for_task.session_id, error = %error, "serve session turn failed");
                emit_agent_end_once(
                    &state_for_task,
                    &slot_for_task,
                    render_error_message(&error),
                );
            }
            Err(_) => {
                emit_agent_end_once(
                    &state_for_task,
                    &slot_for_task,
                    "serve session task panicked",
                );
            }
        }
        slot_for_task
            .ctx
            .session_runtime
            .steering_queue
            .lock()
            .close_and_clear();
        {
            let mut running = slot_for_task.run_task.lock();
            let mut terminal = slot_for_task.pending_settled.lock();
            *terminal = Some((state_for_task.connection_id, outcome, failure.clone()));
            slot_for_task.mark_idle();
            *running = None;
            emit_agent_idle(&state_for_task, &slot_for_task, outcome, failure);
        }
    });
    *running = Some(handle);
    Ok(())
}

/// 从当前 slot 上下文生成一条估算 metrics。
///
/// 冷启动 slot 还没有 provider usage 时，事件泵会保持水位未知；已有实测水位时，
/// 这条事件会用压缩、回滚或模型预算变化后的最佳估算刷新 UI。
fn emit_estimated_context_metrics_snapshot(slot: &Arc<super::registry::SessionSlot>) {
    let event = {
        let mut turn_state = slot.turn_state.lock();
        let Some(state) = turn_state.as_mut() else {
            return;
        };
        let context_state = &mut state.context_state;
        let input_tokens_used = context_state.estimated_token_count();
        let context_utilization_ratio = context_state.usage_ratio();
        let preheat_in_progress = context_state.preheat.is_warmup_task_active();
        let preheat_result_pending =
            context_state.preheat.preheat_result_pending() && !preheat_in_progress;
        context_state.live.input_tokens_used = input_tokens_used;
        context_state.live.context_utilization_ratio = context_utilization_ratio;
        context_state.live.preheat_in_progress = preheat_in_progress;
        context_state.live.preheat_result_pending = preheat_result_pending;

        AgentEvent::ContextMetricsUpdate {
            input_tokens_used,
            context_utilization_ratio,
            provider_usage_measured: false,
            compaction_count: context_state.session_obs.compaction_count,
            compaction_tokens_freed: context_state.session_obs.compaction_tokens_freed,
            total_tool_result_bytes_persisted: context_state
                .session_obs
                .tool_result_chars_persisted,
            prompt_tokens_total: context_state.session_obs.prompt_tokens_total,
            cache_read_tokens_total: context_state.session_obs.cache_read_tokens_total,
            cache_hit_ratio: context_state.session_obs.cache_hit_ratio(),
            consecutive_miss_max: context_state.session_obs.consecutive_cache_miss_max,
            tail_changed_count: context_state.session_obs.tail_changed_count,
            tail_change_miss_tokens: context_state.session_obs.tail_change_miss_tokens,
            preheat_in_progress,
            preheat_result_pending,
        }
    };

    let emitter = crate::infra::event_bus::ScopedEventEmitter::new(
        Arc::clone(&slot.ctx.global_services.event_bus),
        slot.session_id.clone(),
    );
    let _ = emitter.emit(event);
}

/// 任何直接改写 transcript 历史的 serve 命令都经此处同步内存 context。
///
/// `/compact`、`/restore` 与 pending-question 结算都会改变逻辑消息链；只改 JSONL 会让
/// 下一轮仍发送旧内存副本。调用方保证期间没有模型轮次在运行；后台命令会持有忙标记，
/// 空闲同步入口也可调用，故可安全读取并替换 turn state。
pub(super) fn rehydrate_slot_context_state(
    slot: &Arc<super::registry::SessionSlot>,
) -> Result<(), AppError> {
    // The durable history has changed; never resurrect a removed assistant in a
    // newly attached window, including when subsequent rehydration fails.
    *slot.message_replay.lock() = Default::default();
    let system_text = slot
        .turn_state
        .lock()
        .as_ref()
        .map(|state| state.prompt_snapshot.system_text().to_string())
        .ok_or_else(|| AppError::Config(crate::infra::i18n::tr("serve.runtimeUnavailable", &[])))?;
    let context_state = crate::api::chat::reload_context_state(&slot.ctx, &system_text)?;
    let context_budget_chars = context_state.context_budget_chars;
    let mut turn_state = slot.turn_state.lock();
    let state = turn_state
        .as_mut()
        .ok_or_else(|| AppError::Config(crate::infra::i18n::tr("serve.runtimeUnavailable", &[])))?;
    state.context_state = context_state;
    state.context_budget_chars = context_budget_chars;
    drop(turn_state);
    emit_estimated_context_metrics_snapshot(slot);
    Ok(())
}

/// `/restore` 可能把一个未回答的问题重新带回 transcript 尾部。它与 session attach
/// 共享同一条 no-input resume 入口，避免「磁盘里已是 pending、界面却没有卡片」。
async fn rearm_pending_question_after_transcript_change(
    state: Arc<ServeState>,
    slot: Arc<super::registry::SessionSlot>,
) -> Result<(), AppError> {
    if !crate::api::chat::has_resumable_tail_ask_question(&slot.ctx.session_runtime.session)? {
        return Ok(());
    }
    start_turn(state, slot, None, TurnInput::RESUME, TurnAck::Silent).await
}

fn rollback_created_session(slot: &super::registry::SessionSlot) -> Result<(), AppError> {
    slot.ctx.session_runtime.session.release_session_usage();
    let outcome = slot
        .ctx
        .session_runtime
        .session
        .delete_session(&slot.session_id)?;
    for warning in outcome.warnings {
        tracing::warn!(%warning, "created session cleanup incomplete");
    }
    Ok(())
}

fn emit_agent_end_once(
    state: &ServeState,
    slot: &super::registry::SessionSlot,
    error: impl Into<String>,
) {
    if !slot.mark_terminal_emitted_if_absent() {
        return;
    }
    let frame = OutFrame::Event(serde_json::json!({
        "type": "agent_end",
        "sessionId": slot.session_id,
        "messages": [],
        "error": error.into(),
    }));
    if let OutFrame::Event(payload) = frame {
        state.emit_event(&slot.session_id, payload);
    }
}

fn emit_agent_idle(
    state: &ServeState,
    slot: &super::registry::SessionSlot,
    outcome: crate::infra::events::AgentIdleOutcome,
    failure: Option<crate::infra::events::TurnFailure>,
) {
    let frame = OutFrame::Event(
        serde_json::to_value(WireEvent {
            session_id: Some(slot.session_id.clone()),
            event: AgentEvent::AgentIdle { outcome, failure },
        })
        .expect("agent_idle wire event should serialize"),
    );
    if let OutFrame::Event(payload) = frame {
        state.emit_event(&slot.session_id, payload);
    }
}

fn render_error_message(error: &AppError) -> String {
    crate::api::chat::render_error_message(error)
}

fn to_context_ref_kind(kind: ServeContextRefKind) -> ContextRefKind {
    match kind {
        ServeContextRefKind::Selection => ContextRefKind::Selection,
        ServeContextRefKind::File => ContextRefKind::File,
    }
}

fn to_context_reference(reference: &ServeContextReference) -> ContextReference {
    ContextReference {
        ref_kind: to_context_ref_kind(reference.kind),
        resource_id: None,
        path: reference.path.clone(),
        label: reference.label.clone(),
        line_start: reference.line_start,
        line_end: reference.line_end,
        text: reference.text.clone(),
    }
}

/// 构造一个回合的两条消息：落 transcript 的那条与发给模型的那条。
///
/// 为什么必须是两条：transcript 是不可变档案，要留住用户**实际附上**的东西（比如原始 SVG）；
/// 而模型的视觉接口只认位图，SVG 得换成 webview 在 ingest 时转好的 PNG。
///
/// 旧实现的做法是「先建一条，再无条件 `.clone()` 一份去做 SVG 替换」——
/// 11 张图就是把几十 MB base64 白拷一次，哪怕一张 SVG 都没有。这里改成只在
/// 真的存在 provider 覆盖（即某个附件带 `provider_sha`）时才构造第二条，否则直接复用同一条。
pub(crate) fn build_turn_messages(
    slot: &Arc<super::registry::SessionSlot>,
    text: String,
    params: &ServeMessageParams,
) -> Result<(ChatMessage, ChatMessage), String> {
    let resolved = params
        .segments
        .iter()
        .filter_map(|segment| match segment {
            ServeContentSegment::Instruction {
                resource_id, kind, ..
            } => Some(slot.ctx.resolve_instruction(resource_id, *kind)),
            _ => None,
        })
        .collect::<Result<Vec<_>, _>>()?;
    let store = slot.ctx.session_runtime.session.attachment_store();
    let archival = build_user_message_with_instructions(
        &store,
        text,
        params,
        AttachmentBytes::Archival,
        &resolved,
    )?;
    // Sent image history uses a content reference, while the provider needs base64 for
    // this request. Only image blobs therefore need distinct archival/input messages.
    let needs_provider_message = params.attachments.iter().any(|attachment| {
        attachment.kind == ServeAttachmentKind::Image && attachment.blob_sha.is_some()
    });
    if !needs_provider_message {
        let input = archival.clone();
        return Ok((archival, input));
    }
    let text_for_provider = single_text_of(&archival);
    let input = build_user_message_with_instructions(
        &store,
        text_for_provider,
        params,
        AttachmentBytes::Provider,
        &resolved,
    )?;
    Ok((archival, input))
}

/// `build_user_message_with_instructions` 取哪一份字节。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttachmentBytes {
    /// 用户实际附上的那份，落 transcript。
    Archival,
    /// 发给模型的那份；SVG 会取 webview 转好的 PNG。
    Provider,
}

/// 当 params 没有 segments 时，`build_user_message_with_instructions` 只用到 `text`；
/// 构造第二条消息时把它取回来，避免要求调用方复制一份 String。
fn single_text_of(message: &ChatMessage) -> String {
    match message.content.as_ref() {
        Some(ChatMessageContent::Text(text)) => text.clone(),
        Some(ChatMessageContent::Parts(parts)) => parts
            .iter()
            .find_map(|part| match part {
                ChatMessageContentPart::InputText { text } => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default(),
        None => String::new(),
    }
}

pub(super) fn build_user_message_with_instructions(
    store: &AttachmentBlobStore,
    text: String,
    params: &ServeMessageParams,
    which: AttachmentBytes,
    resolved: &[ContextReference],
) -> Result<ChatMessage, String> {
    let mut instructions = resolved.iter();
    if params.segments.is_empty() && params.attachments.is_empty() {
        return Ok(ChatMessage::user(text));
    }

    let mut parts = Vec::with_capacity(params.segments.len().max(1) + params.attachments.len());
    if params.segments.is_empty() {
        parts.push(ChatMessageContentPart::text(text));
    } else {
        for segment in &params.segments {
            match segment {
                ServeContentSegment::Text { text } => {
                    parts.push(ChatMessageContentPart::text(text.clone()));
                }
                ServeContentSegment::Instruction { .. } => {
                    let reference = instructions.next().ok_or_else(|| {
                        crate::infra::i18n::tr("serve.instructionUnresolved", &[])
                    })?;
                    parts.push(ChatMessageContentPart::reference(reference.clone()));
                }
                ServeContentSegment::Reference { reference } => {
                    parts.push(ChatMessageContentPart::reference(to_context_reference(
                        reference,
                    )));
                }
            }
        }
    }
    for attachment in &params.attachments {
        parts.push(resolve_attachment_part(store, attachment, which)?);
    }
    Ok(ChatMessage::user_with_parts(parts))
}

fn normalized_user_message_id(params: &ServeMessageParams) -> Option<&str> {
    params
        .user_message_id
        .as_deref()
        .map(str::trim)
        .filter(|candidate| !candidate.is_empty())
}

/// 把输入消息落进 transcript，返回它的 row id。
///
/// Persist 结果只暴露调用方必须知道的两件事：稳定 row id，以及 session 门闩是否刚
/// 结算了 pending question。后者让 serve 刷新内存 context，却不在上层重复改写 transcript。
struct PersistedTurnInput {
    row_id: String,
    settled_pending_question: bool,
}

fn persist_turn_input_message(
    slot: &Arc<super::registry::SessionSlot>,
    message: &ChatMessage,
    params: &ServeMessageParams,
) -> Result<PersistedTurnInput, AppError> {
    // Reloading heals an interrupted tool round, which the chain validator requires before a
    // user row. While busy, the context belongs to the running turn and must not be replaced.
    let needs_rehydrate = !slot.is_busy()
        && slot
            .turn_state
            .lock()
            .as_ref()
            .is_some_and(|state| !state.context_state.hydrated);
    if needs_rehydrate {
        rehydrate_slot_context_state(slot)?;
    }
    let payload = serde_json::to_value(message)?;
    if let Some(forced_id) = normalized_user_message_id(params) {
        if slot
            .ctx
            .session_runtime
            .session
            .get_entry_for_session(&slot.session_id, forced_id)?
            .is_none()
        {
            return slot
                .ctx
                .session_runtime
                .session
                .append_message_with_id_and_pending_resolution(payload, forced_id)
                .map(|(row_id, settled_pending_question)| PersistedTurnInput {
                    row_id,
                    settled_pending_question,
                });
        }
    }
    slot.ctx
        .session_runtime
        .session
        .append_message_with_pending_resolution(payload)
        .map(|(row_id, settled_pending_question)| PersistedTurnInput {
            row_id,
            settled_pending_question,
        })
}

/// 发送成功后释放这一回合用到的全部附件租约。
///
/// 释放租约就是「零拷贝提升」的全部动作 —— 字节原地不动，只是不再被当作待清理的草稿字节。
/// 失败只记日志：租约没释放的后果是 GC 晚一轮回收，不影响用户，不值得让发送失败。
pub(super) fn release_attachment_leases(
    slot: &Arc<super::registry::SessionSlot>,
    params: &ServeMessageParams,
) {
    let store = slot.ctx.session_runtime.session.attachment_store();
    for attachment in &params.attachments {
        for sha in [
            attachment.blob_sha.as_deref(),
            attachment.provider_sha.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if let Err(error) = store.promote(&slot.session_id, sha) {
                tracing::warn!(
                    "serve: failed to release attachment lease {sha} for {}: {error}",
                    slot.session_id
                );
            }
        }
    }
}

/// 收录一份附件字节，换回内容哈希。
///
/// 这是全协议唯一接收图片字节的地方，因此也是**唯一的权威校验点**：
/// 扩展层的检查只用于即时 UI 反馈，永远不被信任。发送时 prompt 只带哈希，
/// 后端按哈希取自己已校验过的字节，客户端无法绕过校验。
fn ingest_attachment(
    slot: &Arc<super::registry::SessionSlot>,
    input: &IngestAttachmentInput,
) -> Result<IngestAttachmentResponse, String> {
    let bytes = decode_base64(&input.data_base64, "dataBase64")?;
    match input.kind {
        ServeAttachmentKind::Image => validate_image_bytes(&bytes, &input.mime_type)?,
        ServeAttachmentKind::File => validate_file_bytes(&bytes, &input.mime_type)?,
    }

    let store = slot.ctx.session_runtime.session.attachment_store();
    let lease = |sha: &str| -> Result<(), String> {
        store
            .mark_pending(&slot.session_id, sha)
            .map_err(|error| format!("unable to record attachment lease: {error}"))
    };
    let persist = |bytes: &[u8]| -> Result<String, String> {
        let sha = store
            .put(bytes)
            .map_err(|error| format!("unable to store attachment bytes: {error}"))?;
        lease(&sha)?;
        Ok(sha)
    };

    let blob_sha = persist(&bytes)?;

    // 缩略图是可选的：webview 生成失败时降级为直接引用原图，功能不受影响。
    //
    // 存进 `thumbs/<blob_sha>` 而不是当成一份普通 blob：缩略图是纯派生数据，
    // 不该占租约、不该参与 blob GC，被淘汰了下次重新生成即可。这也让「新粘贴的图」
    // 与「历史图补交的缩略图」落在同一个位置，宿主只需要一条查找规则。
    let has_thumb = match input.thumb_base64.as_deref() {
        Some(encoded) => {
            let thumb = decode_base64(encoded, "thumbBase64")?;
            validate_image_bytes(&thumb, "image/png")
                .map_err(|error| format!("invalid thumbnail: {error}"))?;
            store
                .put_thumbnail(&blob_sha, &thumb)
                .map_err(|error| format!("unable to store thumbnail: {error}"))?;
            true
        }
        None => false,
    };

    // provider 覆盖同样可选，只有 SVG 才有。
    let provider_sha = match input.provider_base64.as_deref() {
        Some(encoded) => {
            let provider_mime = input.provider_mime_type.as_deref().unwrap_or("image/png");
            let provider = decode_base64(encoded, "providerBase64")?;
            validate_image_bytes(&provider, provider_mime)
                .map_err(|error| format!("invalid provider rendition: {error}"))?;
            Some(persist(&provider)?)
        }
        None => None,
    };

    Ok(IngestAttachmentResponse {
        blob_sha,
        has_thumb,
        provider_sha,
        bytes: bytes.len() as u64,
        mime_type: input.mime_type.clone(),
        filename: safe_filename(input.filename.as_deref(), &input.mime_type),
    })
}

/// 收下一张历史图的缩略图。
fn cache_attachment_thumbnail(
    slot: &Arc<super::registry::SessionSlot>,
    input: &CacheThumbnailInput,
) -> Result<(), String> {
    let thumb = decode_base64(&input.thumb_base64, "thumbBase64")?;
    validate_image_bytes(&thumb, "image/png")
        .map_err(|error| format!("invalid thumbnail: {error}"))?;
    let store = slot.ctx.session_runtime.session.attachment_store();
    if !store.exists(&input.source_sha) {
        return Err(format!(
            "unknown attachment blob {}; nothing to attach a thumbnail to",
            input.source_sha
        ));
    }
    store
        .put_thumbnail(&input.source_sha, &thumb)
        .map_err(|error| format!("unable to store thumbnail: {error}"))?;
    evict_rebuildable(&store);
    Ok(())
}

/// Restore byte-free transcript image references for the legacy CLI history contract.
///
/// Webviews use [`AttachmentMode::Reference`] and must never receive the encoded bytes.
/// The default `inline` mode remains available for terminal callers that historically
/// received `input_image.image_b64` in `get_messages`.
fn materialize_page_image_refs(
    slot: &Arc<super::registry::SessionSlot>,
    entries: &mut [TranscriptEntry],
) {
    let store = slot.ctx.session_runtime.session.attachment_store();
    for entry in entries.iter_mut() {
        let TranscriptEntry::Message(message) = entry else {
            continue;
        };
        let Some(parts) = message
            .message
            .get_mut("content")
            .and_then(|content| content.as_array_mut())
        else {
            continue;
        };
        for part in parts {
            let Some(object) = part.as_object_mut() else {
                continue;
            };
            if object.get("type").and_then(|value| value.as_str()) != Some("input_image_ref") {
                continue;
            }
            let Some(sha) = object
                .get("blob_sha")
                .and_then(|value| value.as_str())
                .map(ToOwned::to_owned)
            else {
                continue;
            };
            match store.get(&sha) {
                Ok(Some(bytes)) => {
                    object.insert("type".to_string(), json!("input_image"));
                    object.remove("blob_sha");
                    object.remove("provider_sha");
                    object.remove("filename");
                    object.insert(
                        "image_b64".to_string(),
                        json!(base64::engine::general_purpose::STANDARD.encode(bytes)),
                    );
                }
                Ok(None) => {
                    tracing::warn!("serve: transcript image reference points at missing blob {sha}")
                }
                Err(error) => tracing::warn!(
                    "serve: failed to materialize transcript image reference {sha}: {error}"
                ),
            }
        }
    }
}

/// Add webview-only metadata to durable image references without reading image bytes.
/// The transcript itself remains byte-free; Chromium resolves `blobSha` from the attachment
/// root supplied during the initialize handshake.
fn dereference_page_attachments(
    slot: &Arc<super::registry::SessionSlot>,
    entries: &mut [TranscriptEntry],
) {
    let store = slot.ctx.session_runtime.session.attachment_store();
    for entry in entries.iter_mut() {
        let TranscriptEntry::Message(message) = entry else {
            continue;
        };
        let Some(parts) = message
            .message
            .get_mut("content")
            .and_then(|content| content.as_array_mut())
        else {
            continue;
        };
        for part in parts {
            let Some(object) = part.as_object_mut() else {
                continue;
            };
            if object.get("type").and_then(|t| t.as_str()) == Some("input_image_ref") {
                let Some(sha) = object
                    .get("blob_sha")
                    .and_then(|value| value.as_str())
                    .map(ToOwned::to_owned)
                else {
                    continue;
                };
                if store.exists(&sha) {
                    object.insert("blobSha".to_string(), json!(sha));
                    object.insert("hasThumb".to_string(), json!(store.has_thumbnail(&sha)));
                    if let Some(provider_sha) = object.remove("provider_sha") {
                        object.insert("providerSha".to_string(), provider_sha);
                    }
                } else {
                    tracing::warn!(
                        "serve: transcript image reference points at missing blob {sha}"
                    );
                }
                continue;
            }

            let (encoded_field, encoded, mime_type, has_thumb) =
                match object.get("type").and_then(|t| t.as_str()) {
                    Some("input_file") => {
                        let Some(encoded) = object
                            .get("file_b64")
                            .and_then(|d| d.as_str())
                            .map(ToString::to_string)
                        else {
                            continue;
                        };
                        let mime_type = object
                            .get("mime_type")
                            .and_then(|value| value.as_str())
                            .or_else(|| object.get("mimeType").and_then(|value| value.as_str()))
                            .unwrap_or("application/pdf")
                            .to_string();
                        let filename = crate::core::session::attachments::safe_filename(
                            object.get("filename").and_then(|value| value.as_str()),
                            &mime_type,
                        );
                        object.insert("filename".to_string(), json!(filename));
                        ("file_b64", encoded, Some(mime_type), false)
                    }
                    _ => continue,
                };
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&encoded) else {
                continue;
            };
            match store.put(&bytes) {
                Ok(sha) => {
                    object.remove(encoded_field);
                    object.insert("blobSha".to_string(), json!(sha));
                    object.insert("bytes".to_string(), json!(bytes.len()));
                    if has_thumb {
                        object.insert("hasThumb".to_string(), json!(store.has_thumbnail(&sha)));
                    }
                    if let Some(mime_type) = mime_type {
                        object.insert("mimeType".to_string(), json!(mime_type));
                    }
                }
                Err(error) => {
                    tracing::warn!("serve: unable to materialize history attachment: {error}");
                }
            }
        }
    }
}

/// 顺手把可重建的缩略图压回预算内。
fn evict_rebuildable(store: &crate::core::session::attachments::AttachmentBlobStore) {
    let _ = store.evict_rebuildable_over_budget(REBUILDABLE_MAX_BYTES);
}

fn decode_base64(encoded: &str, field: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| format!("invalid base64 in {field}: {error}"))
}

/// 把一个附件引用还原成消息里的一个 content part。
///
/// 校验顺序是刻意的：**先看声明是否自洽，再去取字节**。
/// 声明层面的错（缺 mimeType、文件类型不是 PDF、缺 filename）与字节无关，
/// 早报早止，也不必为了报这个错先读一遍磁盘。
fn resolve_attachment_part(
    store: &AttachmentBlobStore,
    attachment: &ServeAttachment,
    which: AttachmentBytes,
) -> Result<ChatMessageContentPart, String> {
    match (&attachment.blob_sha, &attachment.file_id) {
        (Some(_), Some(_)) => {
            return Err(
                "invalid_attachment: blobSha and fileId are mutually exclusive".to_string(),
            );
        }
        (None, None) => {
            return Err(
                "invalid_attachment: exactly one of blobSha or fileId is required".to_string(),
            );
        }
        _ => {}
    }

    if let Some(file_id) = attachment.file_id.clone() {
        return match attachment.kind {
            ServeAttachmentKind::Image => ChatMessageContentPart::image_file_id(file_id)
                .map_err(|error| format!("invalid_attachment: {error}")),
            ServeAttachmentKind::File => {
                ChatMessageContentPart::file_file_id(file_id, attachment.filename.clone())
                    .map_err(|error| format!("invalid_attachment: {error}"))
            }
        };
    }

    // ── 声明自洽性 ──
    let declared_mime = attachment
        .mime_type
        .clone()
        .ok_or_else(|| match attachment.kind {
            ServeAttachmentKind::Image => {
                "invalid_attachment: image attachment requires mimeType".to_string()
            }
            ServeAttachmentKind::File => {
                "invalid_attachment: file attachment requires mimeType".to_string()
            }
        })?;
    let file_name = match attachment.kind {
        ServeAttachmentKind::File => {
            if !declared_mime.eq_ignore_ascii_case("application/pdf") {
                return Err(format!(
                    "invalid_attachment: file attachments only support application/pdf; use kind=image for images (got {declared_mime})"
                ));
            }
            Some(attachment.filename.clone().ok_or_else(|| {
                "invalid_attachment: file attachment requires filename".to_string()
            })?)
        }
        ServeAttachmentKind::Image => None,
    };

    let blob_sha = attachment
        .blob_sha
        .as_deref()
        .expect("blobSha presence checked above");
    crate::core::session::attachments::validate_blob_sha(blob_sha)
        .map_err(|error| format!("invalid_attachment: {error}"))?;
    if attachment.kind == ServeAttachmentKind::Image && which == AttachmentBytes::Archival {
        if !store.exists(blob_sha) {
            return Err(format!(
                "invalid_attachment: unknown attachment blob {blob_sha}; call ingest_attachment first"
            ));
        }
        let mut part = ChatMessageContentPart::image_blob_ref(blob_sha, declared_mime, None)
            .map_err(|error| format!("invalid_attachment: {error}"))?;
        if let ChatMessageContentPart::InputImageRef {
            provider_sha,
            filename,
            ..
        } = &mut part
        {
            *provider_sha = attachment.provider_sha.clone();
            *filename = attachment.filename.clone();
        }
        return Ok(part);
    }

    // ── 取字节 ──
    // Provider 方向优先取 provider_sha（SVG 转出的 PNG），其余情况两者相同。
    let sha = match which {
        AttachmentBytes::Provider => attachment.provider_sha.as_deref().unwrap_or(blob_sha),
        AttachmentBytes::Archival => blob_sha,
    };
    let bytes = store
        .get(sha)
        .map_err(|error| format!("invalid_attachment: {error}"))?
        .ok_or_else(|| {
            format!(
                "invalid_attachment: unknown attachment blob {sha}; call ingest_attachment first"
            )
        })?;
    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);

    match attachment.kind {
        ServeAttachmentKind::Image => {
            let mime_type = resolved_image_mime(attachment, which, declared_mime);
            if mime_type == "image/svg+xml" {
                ChatMessageContentPart::validated_svg_base64_for_transcript(data)
                    .map_err(|error| format!("invalid_attachment: {error}"))
            } else {
                ChatMessageContentPart::image_base64_data(mime_type, data)
                    .map_err(|error| format!("invalid_attachment: {error}"))
            }
        }
        ServeAttachmentKind::File => ChatMessageContentPart::file_base64_data(
            file_name.expect("filename validated above for file attachments"),
            declared_mime,
            data,
        )
        .map_err(|error| format!("invalid_attachment: {error}")),
    }
}

/// 取这一份字节对应的 MIME。
///
/// SVG 在 provider 方向已经被 webview 换成了 PNG，所以声明的 MIME 也要跟着换，
/// 否则会把 PNG 字节标成 `image/svg+xml` 发出去。
fn resolved_image_mime(
    attachment: &ServeAttachment,
    which: AttachmentBytes,
    declared: String,
) -> String {
    let overridden = which == AttachmentBytes::Provider
        && attachment
            .provider_sha
            .as_deref()
            .is_some_and(|provider| Some(provider) != attachment.blob_sha.as_deref());
    if overridden {
        crate::core::llm::IMAGE_PROVIDER_RENDITION_MIME.to_string()
    } else {
        declared
    }
}

fn send_error(
    state: &ServeState,
    id: Option<String>,
    session_id: Option<String>,
    error: impl Into<String>,
) -> Result<(), AppError> {
    state.writer.send(OutFrame::Response(ResponseFrame::error(
        id, session_id, error,
    )))
}

pub(super) fn queued_input_ids(slot: &super::registry::SessionSlot) -> HashSet<String> {
    slot.ctx
        .session_runtime
        .follow_up_queue
        .lock()
        .iter()
        .filter_map(|message| message.msg_id.clone())
        .collect()
}

fn is_config_error(error: &AppError, expected: &str) -> bool {
    matches!(error, AppError::Config(message) if message == expected)
}
