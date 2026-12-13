//! `serve` 控制通道处理。
//!
//! 当前覆盖：
//! - `initialize` 握手
//! - `interrupt` 软中断
//! - `control_response` / `control_cancel` 回注 `ask_question` 回环

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use crate::AppError;

use super::cleanup_session_slot;
use super::types::{ControlFrame, OutFrame, ResponseFrame, ServeCommand};
use super::ServeState;

/// Keep first paint and the initial session/history fetch ahead of disk-heavy,
/// best-effort cleanup. This runs only after the initialize response is queued.
const STARTUP_HOUSEKEEPING_DELAY: Duration = Duration::from_secs(2);

pub(crate) async fn handle_control_or_interrupt(
    state: Arc<ServeState>,
    command: ServeCommand,
) -> Result<bool, AppError> {
    match command {
        ServeCommand::ControlRequest {
            request_id,
            subtype,
            session_id,
            payload: _,
        } => {
            if subtype == "initialize" {
                state.initialized.store(true, Ordering::SeqCst);
                let preferences = super::ui_preferences::snapshot(&state).ok();
                if state.shared {
                    if let Some(preferences) = &preferences {
                        crate::infra::i18n::set_locale(preferences.effective);
                    }
                }
                let response = ControlFrame::response(
                    request_id,
                    session_id.or_else(|| state.active_session_id()),
                    serde_json::json!({
                        "protocolVersion": 2,
                        "uiPreferences": preferences,
                        "serverVersion": env!("CARGO_PKG_VERSION"),
                        "capabilities": [
                            "prompt",
                            "steer",
                            "message_queue",
                            "shared_session_input",
                            "follow_up",
                            "resume",
                            "retry",
                            "rewind_and_resend",
                            "session_files",
                            "get_state",
                            "stop_background",
                            "view_child",
                            "compact",
                            "run_slash_command",
                            "get_instruction_catalog",
                            "set_plan_mode",
                            "set_model",
                            "set_ui_language",
                            "set_thinking_level",
                            "set_speed",
                            "set_context_window",
                            "list_models",
                            "upsert_model",
                            "remove_model",
                            "set_provider_key",
                            "set_default_model",
                            "set_default_model_if_unset",
                            "set_utility_model",
                            "update_subagent_settings",
                            "update_auxiliary_settings",
                            "list_remote_models_capacity",
                            "list_remote_models",
                            "upsert_models",
                            "remove_provider",
                            "list_provider_keys",
                            "web_search_settings",
                            "set_web_search_routing",
                            "clear_provider_key",
                            "list_connectors",
                            "list_connector_tools",
                            "add_connector",
                            "remove_connector",
                            "get_project_trust",
                            "trust_project",
                            "test_connector",
                            "reload_connector",                            "login_connector",
                            "cancel_login_connector",
                            "logout_connector",

                            "set_connector_tool_filter",
                            "set_connector_tool_enabled",
                            "new_session",
                            "switch_session",
                            "get_messages",
                            "list_checkpoints",
                            "ingest_attachment",
                            "retain_attachment_leases",
                            "cache_attachment_thumbnail",
                            "discard_detached_session",
                            "close_session",
                            "delete_session",
                            "list_sessions",
                            "interrupt",
                            "ask_question",
                            "confirmation"
                        ],
                        "slashCommands": crate::api::chat::commands::shared_slash_commands(),
                        "sessionId": state.active_session_id(),
                        // 见 `serve::attachment_root`：宿主必须在渲染 webview 之前拿到它。
                        "attachmentRoot": super::attachment_root(&state)
                            .map(|path| path.to_string_lossy().into_owned()),
                    }),
                );
                state.writer.send(OutFrame::Control(response))?;
                let housekeeping_state = Arc::clone(&state);
                tokio::spawn(async move {
                    tokio::time::sleep(STARTUP_HOUSEKEEPING_DELAY).await;
                    let _ = tokio::task::spawn_blocking(move || {
                        super::run_attachment_housekeeping(&housekeeping_state);
                    })
                    .await;
                });
                if let Some(session_id) = state.active_session_id() {
                    if let Some(slot) = state.registry.get(&session_id) {
                        super::resume_pending_ask_question(&state, &slot);
                    }
                }
                return Ok(true);
            }
            state.writer.send(OutFrame::Response(ResponseFrame::error(
                None,
                None,
                format!("unknown_command: control_request/{subtype}"),
            )))?;
            Ok(true)
        }
        ServeCommand::ControlResponse {
            request_id,
            session_id,
            payload,
        } => {
            let frame = ControlFrame::response(request_id, session_id, payload);
            if !state
                .confirmation
                .handle_control_response_from(&frame, state.connection_id)?
            {
                state
                    .ask_question
                    .handle_control_response_from(&frame, state.connection_id)?;
            }
            Ok(true)
        }
        ServeCommand::ControlCancel {
            request_id,
            session_id,
            payload,
        } => {
            let frame = ControlFrame::cancel(request_id, session_id, payload);
            if !state
                .confirmation
                .handle_control_cancel_from(&frame, state.connection_id)?
            {
                state
                    .ask_question
                    .handle_control_cancel_from(&frame, state.connection_id)?;
            }
            Ok(true)
        }
        ServeCommand::Interrupt { id, session_id } => {
            if !state.initialized.load(Ordering::SeqCst) {
                state.writer.send(OutFrame::Response(ResponseFrame::error(
                    id,
                    session_id,
                    "not_initialized",
                )))?;
                return Ok(true);
            }
            let resolved = match state.resolve_session_id(session_id.as_deref()) {
                Ok(resolved) => resolved,
                Err(error) if is_config_error(&error, "unknown_session") => {
                    state.writer.send(OutFrame::Response(ResponseFrame::error(
                        id,
                        session_id,
                        "unknown_session",
                    )))?;
                    return Ok(true);
                }
                Err(error) => return Err(error),
            };
            let slot = state
                .registry
                .get(&resolved)
                .ok_or_else(|| AppError::Config("unknown_session".to_string()))?;
            state
                .ask_question
                .cancel_live_session(&resolved, "interrupt");
            state
                .confirmation
                .cancel_live_session(&resolved, "interrupt");
            slot.ctx.session_runtime.cancel_token.lock().cancel();
            slot.ctx.agent_registry.cascade_abort(&resolved);
            slot.ctx
                .session_runtime
                .plan_runtime
                .child_reports
                .discard();
            state.writer.send(OutFrame::Response(ResponseFrame::ok(
                id,
                Some(resolved),
                Some(serde_json::json!({ "interrupted": true })),
            )))?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

pub(crate) async fn shutdown_all_sessions(state: Arc<ServeState>) -> Result<(), AppError> {
    let slots = state
        .registry
        .list()
        .into_iter()
        .filter_map(|summary| state.registry.get(&summary.session_id))
        .collect::<Vec<_>>();
    for slot in slots {
        cleanup_session_slot(&state, &slot, super::SlotCleanup::Shutdown).await?;
    }
    Ok(())
}

pub(crate) fn ensure_initialized(state: &ServeState, command: &ServeCommand) -> bool {
    state.initialized.load(Ordering::SeqCst) || !command.requires_initialized()
}

pub(crate) fn ensure_initialized_or_error(
    state: &ServeState,
    command: &ServeCommand,
) -> Result<bool, AppError> {
    if ensure_initialized(state, command) {
        return Ok(true);
    }
    state.writer.send(OutFrame::Response(ResponseFrame::error(
        command.command_id().map(ToOwned::to_owned),
        command.session_id().map(ToOwned::to_owned),
        "not_initialized",
    )))?;
    Ok(false)
}

fn is_config_error(error: &AppError, expected: &str) -> bool {
    matches!(error, AppError::Config(message) if message == expected)
}
