use std::io::{self, IsTerminal, Write as IoWrite};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::core::agent_loop::AgentRunOutcome;
use crate::core::compaction::apply::{check_before_request, BoundaryEnv};
use crate::core::llm::resolver::validate_capabilities;
use crate::core::llm::{
    degrade_unsupported_multimodal, ChatMessage, LlmScene, PromptCacheKeyFamily,
    SystemPromptSnapshot, ToolSurface,
};
use crate::core::session::manager::{
    estimate_msg_chars, init_context_state, init_context_state_with_limits, turn_count,
};
use crate::infra::error::AppError;
use crate::infra::events::AgentEvent;
use crate::infra::ScopedEventEmitter;
use crate::{AgentLoop, AgentLoopConfig, CheckpointKind};

use crate::core::plan_runtime;

use super::super::render::MarkdownRenderer;
use super::commands::{dispatch_chat_command, parse_chat_command, ChatCommandOutcome};
use super::context::ChatContext;
use super::prompt::{agent_prompt_for_mode, user_prompt_for_mode_with_model};
use super::{cli_turn_renderer, events, preflight};

mod background;
mod cleanup;
mod input;
mod persist;
mod rehydrate;
mod session_title;
mod thinking_persist;
mod workspace_state;

#[cfg(test)]
mod tests;

pub(crate) use self::background::spawn_completion_subscriber;
use self::cleanup::ensure_session;
pub(crate) use self::persist::drain_checkpoint_record_tasks;
use self::persist::push_turn_message;
pub(crate) use self::rehydrate::has_resumable_tail_ask_question;
pub(crate) use self::rehydrate::reload_context_state;
use self::rehydrate::{make_fallback_context_state, nonfatal_error_hint};
pub(crate) use self::rehydrate::{recover_context_state_after_failed_turn, render_error_message};
use self::session_title::{maybe_emit_rule_session_title, maybe_spawn_semantic_session_title};
pub(crate) use self::workspace_state::runtime_tail_provider;

pub(crate) const CHECKPOINT_SHUTDOWN_FLUSH_TIMEOUT: Duration = Duration::from_secs(30);

/// A resumed process may send a zero-input request only after it has repaired a
/// persisted `ask_question` tail into a completed tool result. An assistant-ended
/// transcript, including one healed after a crashed non-replay-safe tool call,
/// has no new causal input: it waits for user input rather than replaying or
/// continuing the model request.
pub(crate) fn should_auto_drain_resume(resume_requested: bool, has_pending_question: bool) -> bool {
    resume_requested && has_pending_question
}

pub(crate) fn should_resume_after_command(outcome: &ChatCommandOutcome) -> bool {
    matches!(outcome, ChatCommandOutcome::ResumePendingQuestion)
}

#[cfg(test)]
pub(crate) use self::cleanup::cleanup_plugin_sessions_on_session_end;
#[cfg(test)]
pub(crate) use self::workspace_state::render_plan_runtime_reminder;

#[cfg(test)]
pub(crate) use self::cleanup::cleanup_openai_files_on_session_end;
#[cfg(test)]
pub(crate) use self::persist::{
    build_turn_checkpoint_request, checkpoint_warn_line, persist_turn_result,
    schedule_checkpoint_prune,
};
#[cfg(test)]
pub(crate) use self::rehydrate::{
    is_append_message_chain_invariant, is_fatal_error,
    try_rehydrate_context_state_after_append_invariant,
};
#[cfg(test)]
pub(crate) use self::thinking_persist::{
    register_thinking_persist_listeners, unregister_thinking_persist_listeners,
};

pub(crate) async fn build_tool_definitions(ctx: &ChatContext) -> Vec<serde_json::Value> {
    observe_tool_surface(ctx)
        .await
        .function_definitions()
        .to_vec()
}

async fn observe_tool_surface(ctx: &ChatContext) -> ToolSurface {
    let skill_set = ctx.skill_set_snapshot();
    let allow_load_skill = ctx.config.skills.enabled && !skill_set.visible_skills().is_empty();
    let plugin_tools = match ctx.global_services.tool_registry.list_tools(None).await {
        Ok(plugin_tools) => plugin_tools,
        Err(err) => {
            warn!(error = %err, "list plugin tools for prompt surface failed; continuing with builtins only");
            Vec::new()
        }
    };
    let plugin_signature = plugin_tools
        .iter()
        .map(|tool| format!("{}:{}", tool.plugin_id, tool.name))
        .collect::<Vec<_>>()
        .join(",");
    let skill_signature = skill_set
        .visible_skills()
        .into_iter()
        .map(|skill| skill.name.as_str())
        .collect::<Vec<_>>()
        .join(",");
    info!(
        target: "tomcat_chat_diag",
        phase = "prompt_runtime_snapshot",
        plugin_tools = %plugin_signature,
        visible_skills = %skill_signature,
    );
    let allow_connector_tools = ctx
        .connector_tools()
        .is_some_and(|connectors| connectors.has_configured_servers());
    let allow_package_install =
        ctx.session_runtime.plan_runtime.mode() != crate::core::session::manager::AgentMode::Plan;
    let allow_ask_question = ctx
        .session_runtime
        .plan_runtime
        .ask_question_panel()
        .is_some();
    ToolSurface::from_plugin_tools_with_runtime_policies(
        allow_load_skill,
        allow_connector_tools,
        allow_package_install,
        allow_ask_question,
        &plugin_tools,
    )
}

fn workspace_context(ctx: &ChatContext) -> crate::core::llm::system_prompt::WorkspaceContext {
    crate::core::llm::system_prompt::WorkspaceContext {
        agent_workspace_dir: ctx
            .scope_services
            .agent_workspace_dir
            .to_string_lossy()
            .to_string(),
        agent_definition_dir: ctx
            .scope_services
            .agent_definition_dir
            .to_string_lossy()
            .to_string(),
        agent_plans_dir: plan_runtime::file_store::plans_dir()
            .map(|path| crate::infra::platform::format_home_path(path.as_path()))
            .unwrap_or_else(|_| "~/.tomcat/plans".to_string()),
        agent_trail_dir: ctx
            .scope_services
            .agent_trail_dir
            .to_string_lossy()
            .to_string(),
        tool_lines: None,
    }
}

pub(crate) async fn build_prompt_snapshot(
    ctx: &ChatContext,
    context_budget_chars: usize,
) -> SystemPromptSnapshot {
    let skill_set = ctx.skill_set_snapshot();
    let tool_surface = observe_tool_surface(ctx).await;
    SystemPromptSnapshot::new(
        &workspace_context(ctx),
        &tool_surface,
        Some(&skill_set),
        Some(&ctx.config.skills),
        context_budget_chars,
        &ctx.project_rules(context_budget_chars).0,
    )
}

pub(crate) async fn refresh_prompt_snapshot(
    ctx: &ChatContext,
    context_budget_chars: usize,
    snapshot: &mut SystemPromptSnapshot,
) -> bool {
    let skill_set = ctx.skill_set_snapshot();
    let tool_surface = observe_tool_surface(ctx).await;
    snapshot.refresh(
        &workspace_context(ctx),
        &tool_surface,
        Some(&skill_set),
        Some(&ctx.config.skills),
        context_budget_chars,
        &ctx.project_rules(context_budget_chars).0,
    )
}

pub(crate) const AUTO_TURN_BUDGET: u32 = 8;

fn current_user_prompt(ctx: &ChatContext) -> String {
    let entry = ctx
        .session_runtime
        .session
        .get_session(ctx.session_runtime.session.current_session_key())
        .ok()
        .flatten();
    let active_plan = ctx.session_runtime.plan_runtime.active_plan();
    user_prompt_for_mode_with_model(
        ctx.session_runtime.plan_runtime.mode(),
        active_plan.as_ref(),
        &ctx.effective_model(entry.as_ref()),
    )
}

fn drain_follow_up_messages(ctx: &ChatContext) -> Vec<ChatMessage> {
    {
        let mut queue = ctx.session_runtime.follow_up_queue.lock();
        if queue.is_empty() {
            Vec::new()
        } else {
            queue.drain(..).collect::<Vec<_>>()
        }
    }
}

fn compose_planned_turn_messages_from_message(
    input_message: Option<ChatMessage>,
    drained_follow_ups: Vec<ChatMessage>,
) -> Vec<ChatMessage> {
    // Keep the durable prefix in append order. Messages without an ID are appended by
    // this turn; the current prompt (CLI) precedes any still-unpersisted notifications.
    let (mut durable, pending): (Vec<_>, Vec<_>) = input_message
        .into_iter()
        .chain(drained_follow_ups)
        .partition(|message| message.msg_id.is_some());
    durable.extend(pending);
    durable
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn compose_planned_turn_messages(
    input: &str,
    drained_follow_ups: Vec<ChatMessage>,
) -> Vec<ChatMessage> {
    compose_planned_turn_messages_from_message(
        if input.is_empty() {
            None
        } else {
            Some(ChatMessage::user(input))
        },
        drained_follow_ups,
    )
}

fn drain_planned_turn_messages(
    ctx: &ChatContext,
    input_message: Option<ChatMessage>,
) -> Vec<ChatMessage> {
    compose_planned_turn_messages_from_message(input_message, drain_follow_up_messages(ctx))
}

pub(crate) fn append_planned_messages_with_rehydrate_retry(
    ctx: &ChatContext,
    system_text: &str,
    context_config: &crate::infra::ContextConfig,
    planned_messages: &[ChatMessage],
    message_append_sink: &Arc<dyn crate::core::session::manager::MessageAppendSink>,
    context_state: &mut crate::core::ContextState,
    messages: &mut Vec<ChatMessage>,
) -> Result<Option<String>, AppError> {
    let mut next_pending_idx = 0usize;
    let mut retried_after_rehydrate = false;
    let mut first_appended_id = None;
    loop {
        let messages_before_append = messages.len();
        let mut append_error = None;
        for message in planned_messages.iter().skip(next_pending_idx) {
            if let Err(err) = push_turn_message(messages, message_append_sink, message.clone()) {
                append_error = Some(err);
                break;
            }
            context_state.on_message_appended(estimate_msg_chars(message));
            if first_appended_id.is_none() {
                first_appended_id = messages.last().and_then(|message| message.msg_id.clone());
            }
        }

        if let Some(err) = append_error {
            if !retried_after_rehydrate
                && rehydrate::try_rehydrate_context_state_after_append_invariant(
                    ctx,
                    context_config,
                    system_text,
                    &err,
                    context_state,
                )
            {
                next_pending_idx += messages.len().saturating_sub(messages_before_append);
                *messages = std::mem::take(&mut context_state.messages);
                retried_after_rehydrate = true;
                continue;
            }
            // `messages` was taken from the inter-turn parking slot. An ordinary
            // append failure cannot be repaired by rehydration, so park the list
            // before returning rather than relying on an outer recovery caller.
            context_state.messages = std::mem::take(messages);
            return Err(err);
        }

        return Ok(first_appended_id);
    }
}

use crate::infra::i18n::tr;

/// Only interactive terminals may consume an answer; piped first input belongs to chat.
fn prompt_project_trust(ctx: &ChatContext) {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return;
    }
    let Some(project_dir) = ctx.scope_services.session_project_root.as_deref() else {
        return;
    };
    let result = crate::core::security::project_trust::ProjectTrustStore::root_for(project_dir)
        .and_then(|root| {
            Ok((
                root,
                crate::core::security::project_trust::ProjectTrustStore::open(&ctx.config)?,
            ))
        });
    let (root, store) = match result {
        Ok(pair) => pair,
        Err(error) => {
            eprintln!("[project trust] {error}");
            return;
        }
    };
    match store.is_trusted(&root) {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
            eprintln!("[project trust] {error}");
            return;
        }
    }
    print!(
        "{}",
        tr(
            "terminal.trustProject",
            &[("path", &root.display().to_string())]
        )
    );
    if io::stdout().flush().is_err() {
        return;
    }
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer).is_ok()
        && matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    {
        if let Err(error) = store.trust(&root).and_then(|_| {
            crate::core::connector::ConnectorRegistry::project_trusted(&ctx.config, &root)
        }) {
            eprintln!("[project trust] {error}");
        }
    }
}

pub async fn chat_loop(ctx: &ChatContext, resume: bool) -> Result<(), AppError> {
    ensure_session(ctx)?;
    if ctx.config.skills.enabled {
        ctx.spawn_skill_discovery_if_needed().await;
    }

    // 启动像素风吉祥物 Splash（仅 TTY 时绘制；文本 banner 仍由下方 println 负责）。
    crate::api::cli::splash::render_mascot(&ctx.config.splash);

    let entry = ctx
        .session_runtime
        .session
        .get_session(ctx.session_runtime.session.current_session_key())?;
    let model = ctx.effective_model(entry.as_ref());

    if resume {
        println!(
            "{}",
            tr(
                "terminal.resumed",
                &[("key", ctx.session_runtime.session.current_session_key())]
            )
        );
    }
    println!("{}", tr("terminal.welcome", &[("model", &model)]));
    println!("{}", tr("terminal.inputHint", &[]));
    println!("{}", tr("terminal.helpHint", &[]));
    if let Some(error) = ctx
        .scope_services
        .scope_container
        .connector_load_error
        .as_deref()
    {
        println!("{}", tr("terminal.mcpUnavailable", &[("detail", error)]));
    }
    prompt_project_trust(ctx);

    let mut rl = input::make_readline_editor()?;

    let search_tools_printer: Option<
        Arc<std::sync::Mutex<Box<dyn rustyline::ExternalPrinter + Send>>>,
    > = if crate::infra::platform::ASYNC_PRINT_DURING_INPUT {
        rl.create_external_printer().ok().map(|printer| {
            Arc::new(std::sync::Mutex::new(
                Box::new(printer) as Box<dyn rustyline::ExternalPrinter + Send>
            ))
        })
    } else {
        None
    };

    let context_config = &ctx.config.context;
    if ctx.config.skills.enabled {
        let _ = ctx.await_skill_discovery().await;
    }
    let initial_main_call = ctx.resolve_call(LlmScene::Main, entry.as_ref())?;
    let context_budget_chars = crate::infra::config::compute_context_budget_chars_from_tokens(
        initial_main_call.limits.input_budget_tokens,
    );
    let mut prompt_snapshot = build_prompt_snapshot(ctx, context_budget_chars).await;
    persist::schedule_checkpoint_prune(ctx);
    // ResumePlan 目前恒为 Continue；保留 hook，未来若恢复逻辑需要 tail，可在这里恢复
    // `read_entries_tail(..., 64)` 预读。
    let _ = crate::core::compute_resume_plan(entry.as_ref(), &[]);
    let mut context_state = init_context_state_with_limits(
        &ctx.session_runtime.session,
        context_config,
        prompt_snapshot.system_text(),
        &initial_main_call.limits,
    )?;
    if let Err(err) = ctx
        .session_runtime
        .plan_runtime
        .attach_from_resume_state(context_state.resume_control.clone())
    {
        tracing::warn!(error = %err, "plan_runtime attach_from_resume_state failed; continuing with Chat mode");
    }
    let session_id = ctx
        .session_runtime
        .session
        .current_session_id()?
        .ok_or_else(|| AppError::Config(tr("terminal.noSession", &[])))?;
    let root_event_emitter = Arc::new(ScopedEventEmitter::new(
        ctx.global_services.event_bus.clone(),
        session_id.clone(),
    ));
    let session_stderr_ids = events::stderr::register_chat_session_stderr_listeners(
        &*ctx.global_services.event_bus,
        search_tools_printer,
        Some(session_id.as_str()),
        ctx.config.preflight.show_search_tools_ui,
        ctx.config.preflight.show_git_ui,
    );
    preflight::start_search_tools_preflight(&ctx.config, Arc::clone(&root_event_emitter));
    preflight::start_git_preflight(
        &ctx.config,
        Arc::clone(&root_event_emitter),
        ctx.scope_services.checkpoint_switcher.clone(),
    );

    if ctx
        .session_runtime
        .completion_subscriber_handle
        .lock()
        .is_none()
    {
        let handle = spawn_completion_subscriber(ctx);
        *ctx.session_runtime.completion_subscriber_handle.lock() = Some(handle);
    }

    let mut auto_turn_count: u32 = 0;
    // `--resume` must not replay an assistant-ended transcript. Its only zero-input
    // responsibility is resolving a persisted ask_question tail into a tool result,
    // which then becomes the causal input of the resumed request.
    let has_pending_resume_question = if resume {
        match has_resumable_tail_ask_question(&ctx.session_runtime.session) {
            Ok(pending) => pending,
            Err(error) => {
                warn!(error = %error, "failed to inspect pending ask_question state for --resume");
                false
            }
        }
    } else {
        false
    };
    let mut resume_without_input = should_auto_drain_resume(resume, has_pending_resume_question);
    let mut fatal_error: Option<AppError> = None;

    let exit_reason = loop {
        if ctx
            .session_runtime
            .hard_exit_requested
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            context_state.preheat.abort();
            break "hard_interrupt_exit";
        }

        let reports = &ctx.session_runtime.plan_runtime.child_reports;
        // Preserve the existing queued-input behavior; a partial batch alone must
        // not open a turn. After the first key, readline has exclusive ownership.
        let other_input = ctx
            .session_runtime
            .follow_up_queue
            .lock()
            .iter()
            .any(|m| plan_runtime::child_reports::batch_id(m).is_none());
        let queued_follow_ups = other_input || reports.ready();
        let mut auto_drain =
            resume_without_input || (queued_follow_ups && auto_turn_count < AUTO_TURN_BUDGET);
        if !resume_without_input
            && !other_input
            && auto_turn_count < AUTO_TURN_BUDGET
            && (reports.has_open_batch() || reports.ready())
            && io::stdin().is_terminal()
            && io::stdout().is_terminal()
        {
            let prompt = current_user_prompt(ctx);
            let wake = crate::infra::platform::stdin::first_key_or_report(
                || {
                    print!("\x1b[?2004h{prompt}");
                    io::stdout().flush()
                },
                || {
                    reports.ready()
                        || ctx
                            .session_runtime
                            .hard_exit_requested
                            .load(std::sync::atomic::Ordering::SeqCst)
                },
            );
            print!("\r\x1b[2K\x1b[?2004l");
            io::stdout().flush()?;
            auto_drain = wake.unwrap_or(false) && reports.ready();
            if ctx
                .session_runtime
                .hard_exit_requested
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                break "hard_interrupt_exit";
            }
        }
        if auto_drain && reports.ready() {
            eprintln!("{}", tr("terminal.childReportsReady", &[]));
        }
        if !auto_drain && auto_turn_count >= AUTO_TURN_BUDGET && queued_follow_ups {
            eprintln!(
                "{}",
                tr(
                    "terminal.autoBudget",
                    &[("count", &AUTO_TURN_BUDGET.to_string())]
                )
            );
        }

        let mut instruction_message = None;
        let input = if auto_drain {
            String::new()
        } else {
            let raw = match rl.readline(&current_user_prompt(ctx)) {
                Ok(line) => line,
                Err(rustyline::error::ReadlineError::Eof) => {
                    println!("{}", tr("terminal.goodbye", &[]));
                    context_state.preheat.abort();
                    break "chat_eof_exit";
                }
                Err(rustyline::error::ReadlineError::Interrupted) => {
                    ctx.agent_registry.cascade_abort(&session_id);
                    reports.discard();
                    if ctx
                        .session_runtime
                        .hard_exit_requested
                        .load(std::sync::atomic::Ordering::SeqCst)
                    {
                        context_state.preheat.abort();
                        break "hard_interrupt_exit";
                    }
                    continue;
                }
                Err(rustyline::error::ReadlineError::Signal(rustyline::error::Signal::Resize)) => {
                    continue;
                }
                Err(error) => {
                    eprintln!(
                        "{}",
                        tr("terminal.inputError", &[("detail", &error.to_string())])
                    );
                    context_state.preheat.abort();
                    break "chat_input_error_exit";
                }
            };
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() {
                continue;
            } else {
                let (parsed, history_line) = match dispatch_chat_command(
                    ctx,
                    parse_chat_command(&trimmed),
                    &mut rl,
                    &mut context_state,
                    prompt_snapshot.system_text(),
                )
                .await
                {
                    ChatCommandOutcome::Continue {
                        line,
                        echo_user,
                        history_line,
                    } => {
                        if echo_user {
                            print!("{}{}", current_user_prompt(ctx), line);
                            println!();
                            io::stdout().flush().map_err(AppError::Io)?;
                        }
                        (line, history_line)
                    }
                    ChatCommandOutcome::UserMessage {
                        message,
                        history_line,
                    } => {
                        instruction_message = Some(*message);
                        (history_line.clone(), Some(history_line))
                    }
                    command_outcome @ (ChatCommandOutcome::Handled
                    | ChatCommandOutcome::ResumePendingQuestion) => {
                        resume_without_input = should_resume_after_command(&command_outcome);
                        continue;
                    }
                };
                let history_line = history_line.unwrap_or_else(|| parsed.clone());
                let _ = rl.add_history_entry(&history_line);
                parsed
            }
        };

        if input.is_empty() {
            auto_turn_count += 1;
            resume_without_input = false;
        } else {
            auto_turn_count = 0;
        }

        // The prior turn's snapshot may still be running while the user types.
        // Before this input can execute tools and mutate the worktree, finish it
        // so checkpoint order matches turn order without delaying agent_idle.
        drain_checkpoint_record_tasks(ctx, CHECKPOINT_SHUTDOWN_FLUSH_TIMEOUT).await;

        let turn_token = {
            let mut guard = ctx.session_runtime.cancel_token.lock();
            *guard = CancellationToken::new();
            guard.clone()
        };
        ctx.agent_registry
            .rearm_root(
                &ctx.session_runtime
                    .session
                    .current_session_id()?
                    .ok_or_else(|| AppError::Config(tr("terminal.noSession", &[])))?,
                turn_token.child_token(),
            )
            .map_err(|error| {
                AppError::Config(tr(
                    "terminal.rearmFailed",
                    &[("detail", &error.to_string())],
                ))
            })?;

        let input_message = if auto_drain {
            TurnInput::RESUME
        } else {
            TurnInput::new(instruction_message.unwrap_or_else(|| ChatMessage::user(&input)))
        };
        let outcome = run_chat_turn_with_message_and_snapshot(
            ctx,
            input_message,
            &mut prompt_snapshot,
            &mut context_state,
            turn_token,
        )
        .await?;

        match outcome {
            AgentRunOutcome::Completed(_) => {}
            AgentRunOutcome::Interrupted(_) => {
                if let Err(error) = ctx.session_runtime.plan_runtime.park_executing_plan() {
                    tracing::warn!(
                        error = %error,
                        "failed to park executing plan after user interruption"
                    );
                }
                if ctx
                    .session_runtime
                    .hard_exit_requested
                    .load(std::sync::atomic::Ordering::SeqCst)
                {
                    eprintln!("{}", tr("terminal.interruptedExit", &[]));
                    context_state.preheat.abort();
                    break "hard_interrupt_exit";
                }
                eprintln!("{}", tr("terminal.interrupted", &[]));
            }
            AgentRunOutcome::Failed(error) => {
                let fatal = rehydrate::is_fatal_error(&error);
                eprintln!(
                    "{}",
                    tr("terminal.error", &[("detail", &error.to_string())])
                );
                if fatal {
                    eprintln!("{}", tr("terminal.fatal", &[]));
                    context_state.preheat.abort();
                    fatal_error = Some(error);
                    break "chat_fatal_exit";
                }
                eprintln!("{}", nonfatal_error_hint(&error));
                continue;
            }
        }

        println!();
    };

    ctx.agent_registry.cascade_abort(&session_id);
    ctx.agent_registry.wait_for_children(&session_id).await;
    ctx.session_runtime.plan_runtime.child_reports.discard();
    drain_checkpoint_record_tasks(ctx, CHECKPOINT_SHUTDOWN_FLUSH_TIMEOUT).await;
    cleanup::cleanup_chat_session_resources(ctx, exit_reason).await;
    events::stderr::unregister_chat_session_stderr_listeners(
        &*ctx.global_services.event_bus,
        &session_stderr_ids,
    );
    if let Some(error) = fatal_error {
        return Err(error);
    }
    Ok(())
}

pub async fn run_chat_turn(
    ctx: &ChatContext,
    input: &str,
    system_text: &str,
    context_state: &mut crate::core::ContextState,
    turn_token: CancellationToken,
) -> Result<AgentRunOutcome, AppError> {
    let input_message = if input.is_empty() {
        None
    } else {
        Some(ChatMessage::user(input))
    };
    run_chat_turn_with_message(ctx, input_message, system_text, context_state, turn_token).await
}

/// Retry and rewind have already loaded the new user row from the transcript.
/// They start fresh accounting without appending that row a second time.
pub(crate) struct TurnInput {
    pub(crate) message: Option<ChatMessage>,
    starts_turn: bool,
}

impl TurnInput {
    pub const RESUME: Self = Self {
        message: None,
        starts_turn: false,
    };
    pub const RESEND: Self = Self {
        message: None,
        starts_turn: true,
    };

    pub fn new(message: ChatMessage) -> Self {
        Self {
            message: Some(message),
            starts_turn: true,
        }
    }
}

pub(crate) async fn run_chat_turn_with_message_and_snapshot(
    ctx: &ChatContext,
    input_message: TurnInput,
    prompt_snapshot: &mut SystemPromptSnapshot,
    context_state: &mut crate::core::ContextState,
    turn_token: CancellationToken,
) -> Result<AgentRunOutcome, AppError> {
    ctx.sync_resource_inventory_before_turn().await?;
    let entry = ctx
        .session_runtime
        .session
        .get_session(ctx.session_runtime.session.current_session_key())?;
    context_state.apply_limits(&ctx.resolve_call(LlmScene::Main, entry.as_ref())?.limits);
    let previous_system_len = prompt_snapshot.system_text().len();
    if refresh_prompt_snapshot(ctx, context_state.context_budget_chars, prompt_snapshot).await {
        context_state
            .replace_system_prompt_chars(previous_system_len, prompt_snapshot.system_text().len());
    }
    let system_text = prompt_snapshot.system_text().to_string();
    run_chat_turn_with_message_and_tool_definitions(
        ctx,
        input_message,
        &system_text,
        prompt_snapshot.tool_definitions().to_vec(),
        context_state,
        turn_token,
    )
    .await
}

pub async fn run_chat_turn_with_message(
    ctx: &ChatContext,
    input_message: Option<ChatMessage>,
    system_text: &str,
    context_state: &mut crate::core::ContextState,
    turn_token: CancellationToken,
) -> Result<AgentRunOutcome, AppError> {
    ctx.sync_resource_inventory_before_turn().await?;
    let tool_definitions = build_tool_definitions(ctx).await;
    run_chat_turn_with_message_and_tool_definitions(
        ctx,
        input_message.map_or(TurnInput::RESUME, TurnInput::new),
        system_text,
        tool_definitions,
        context_state,
        turn_token,
    )
    .await
}

async fn run_chat_turn_with_message_and_tool_definitions(
    ctx: &ChatContext,
    TurnInput {
        message: input_message,
        starts_turn,
    }: TurnInput,
    system_text: &str,
    tool_definitions: Vec<serde_json::Value>,
    context_state: &mut crate::core::ContextState,
    turn_token: CancellationToken,
) -> Result<AgentRunOutcome, AppError> {
    // A root user reply is the explicit boundary that may reopen an execution
    // paused on an unresolved P0. Never infer acknowledgement from model text.
    if input_message.is_some() {
        if let Err(error) = ctx
            .session_runtime
            .plan_runtime
            .refresh_code_review_budget_after_user_message()
        {
            tracing::warn!(error = %error, "failed to refresh code-review budget after user input");
        }
    }
    ctx.session_runtime
        .plan_runtime
        .attach_cancel_hook(turn_token.clone());
    let recovered_pending_question = if input_message.is_none() {
        rehydrate::resume_tail_ask_questions(ctx, &turn_token).await?
    } else {
        rehydrate::skip_tail_ask_questions_for_new_input(ctx)?
    };
    if recovered_pending_question {
        // The recovered or skipped tool result is already durable. Reload instead of manually
        // splicing it into the live context, so supersede+append and the normal append path
        // share one source of truth.
        *context_state = init_context_state(
            &ctx.session_runtime.session,
            &ctx.config.context,
            system_text,
        )?;
    }
    let session_id = ctx
        .session_runtime
        .session
        .current_session_id()?
        .ok_or_else(|| AppError::Config(tr("terminal.noSession", &[])))?;
    let root_event_emitter = Arc::new(ScopedEventEmitter::new(
        ctx.global_services.event_bus.clone(),
        session_id.clone(),
    ));
    // Must run before draining queued input: on failure the queued input stays queued.
    if !context_state.hydrated {
        match rehydrate::reload_context_state(ctx, system_text) {
            Ok(fresh) => *context_state = fresh,
            Err(error) => {
                let _ = root_event_emitter.emit(AgentEvent::AgentStart);
                let _ = root_event_emitter.emit(AgentEvent::AgentEnd {
                    messages: Vec::new(),
                    error: Some(error.to_string()),
                });
                return Ok(AgentRunOutcome::Failed(error));
            }
        }
    }

    let entry = ctx
        .session_runtime
        .session
        .get_session(ctx.session_runtime.session.current_session_key())?;
    let main_call = ctx.resolve_call(LlmScene::Main, entry.as_ref())?;
    let compaction_call = ctx.resolve_call(LlmScene::Compaction, entry.as_ref())?;
    // A session can switch models between turns. Recompute the input budget
    // before appending/sending this turn so compaction observes the selected
    // model's actual limits rather than the global fallback.
    context_state.apply_limits(&main_call.limits);
    // 会话标题优先走 title_model；若其未配置/未解析，则降级到主模型。
    // turn 折叠标题仍维持 title_call 语义，不在此处一起降级。
    let title_call = ctx.resolve_call(LlmScene::Title, entry.as_ref()).ok();
    let compaction_provider = compaction_call.provider_impl.clone();
    let compaction_output_limit = compaction_call.output_limit_for_request(None).0;
    let compaction_input_budget = Some(compaction_call.limits.input_budget_tokens);
    let title_provider = title_call.as_ref().map(|c| c.provider_impl.clone());
    let session_title_call = title_call.as_ref().unwrap_or(&main_call);
    let title_thinking_level = match &title_call {
        Some(call) => call.thinking_level,
        None => ctx
            .global_services
            .llm_resolver
            .task_effort_for(LlmScene::Title, &main_call),
    };
    let title_model = title_call
        .as_ref()
        .map(|c| c.model.clone())
        .unwrap_or_default();
    let title_output_limit = title_call
        .as_ref()
        .and_then(|c| c.output_limit_for_request(None).0)
        .or_else(|| main_call.output_limit_for_request(None).0);
    let thinking_model_id = main_call.catalog_id.clone();
    // 让 reviewer / verifier 在下一次派发时跟上会话当前的模型。
    //
    // 这里记的必须是 catalog id（`fcodex/claude-opus-4-8`），不是 `main_call.model`
    // 那个发给 provider 的线上模型名（`claude-opus-4-8`）。真实解析点在
    // `plan_runtime/prod_reviewer.rs::resolve_subagent_runtime()` 与
    // `plan_runtime/verify.rs::dispatch()`：子 Agent 会拿这个 catalog id 回 catalog 重新
    // resolve 出成对的 `{provider_impl, wire_model}`。上一轮 404 事故就是因为只带了线上名，
    // 命中了另一个 provider 的同名条目；这条注释现在对应的是已落地的不变量，而不再只是意图。
    ctx.session_runtime
        .plan_runtime
        .set_session_model(&thinking_model_id);
    let thinking_level = Some(ctx.resolve_thinking_level(&thinking_model_id, entry.as_ref()));
    let speed = ctx.resolve_speed(&thinking_model_id);
    let mut context_config = ctx.config.context.clone();
    context_config.compaction_model = compaction_call.model.clone();
    context_config.compaction_thinking_level = compaction_call.thinking_level;

    let planned_messages = drain_planned_turn_messages(ctx, input_message);
    if let Err(error) = ctx.global_services.model_catalog.with_catalog(|catalog| {
        validate_capabilities(
            catalog,
            &ctx.config.llm.default_model,
            LlmScene::Main,
            &main_call.model,
            &main_call.capabilities,
            &planned_messages,
        )
    }) {
        if starts_turn {
            if let Some(usage) = &mut context_state.session_obs.usage {
                usage.last_turn = None;
            }
        }
        let _ = ctx
            .session_runtime
            .session
            .persist_context_observability(context_state);
        let error_message = error.to_string();
        let _ = root_event_emitter.emit(AgentEvent::AgentStart);
        let _ = root_event_emitter.emit(AgentEvent::AgentEnd {
            messages: Vec::new(),
            error: Some(error_message),
        });
        return Ok(AgentRunOutcome::Failed(error));
    }
    let mut messages = std::mem::take(&mut context_state.messages);
    let first_appended_id = append_planned_messages_with_rehydrate_retry(
        ctx,
        system_text,
        &context_config,
        &planned_messages,
        &ctx.session_runtime.message_append_sink,
        context_state,
        &mut messages,
    )?;
    if let Some(receipt) = plan_runtime::child_reports::receipt(&planned_messages) {
        let _ = root_event_emitter.emit(receipt);
    }
    maybe_emit_rule_session_title(
        &ctx.session_runtime.session,
        &planned_messages,
        &root_event_emitter,
    );
    maybe_spawn_semantic_session_title(
        &ctx.session_runtime.session,
        &planned_messages,
        session_title_call,
        title_thinking_level,
        root_event_emitter.clone(),
        session_id.clone(),
    );
    info!(
        target: "tomcat_chat_diag",
        phase = "chat_after_user_append",
        ratio = context_state.usage_ratio(),
        compaction_count = context_state.session_obs.compaction_count,
        turns = turn_count(&messages)
    );

    context_state.preheat.settle();
    if context_state.preheat.is_exhausted_pending() {
        context_state.preheat.try_restart_if_pending(
            context_state.usage_ratio(),
            &messages,
            &context_state.transcript_path,
            PromptCacheKeyFamily::Compaction.key_for(&session_id),
            compaction_provider.clone(),
            compaction_output_limit,
            compaction_input_budget,
            &context_config,
            Arc::clone(&root_event_emitter),
            crate::core::plan_runtime::ControlSnapshot::capture(
                Some(&ctx.session_runtime.plan_runtime),
                Some(&ctx.session_runtime.todos_runtime),
                Some(main_call.wire_model()),
            ),
        );
    }
    let boundary_env = BoundaryEnv {
        config: &context_config,
        work_dir: ctx.scope_services.agent_trail_dir.as_path(),
        session_id: &session_id,
        read_file_state: ctx.session_runtime.read_file_state.as_ref(),
    };
    let mut turn_start = first_appended_id
        .as_deref()
        .and_then(|id| {
            messages
                .iter()
                .position(|message| message.msg_id.as_deref() == Some(id))
        })
        .unwrap_or(messages.len());
    let _boundary_applied = check_before_request(
        context_state,
        &mut messages,
        &root_event_emitter,
        &boundary_env,
        &mut turn_start,
    );
    info!(
        target: "tomcat_chat_diag",
        phase = "chat_after_timing2_check",
        session_stderr_listeners_active = true,
        message_stream_listener_registered = false,
        ratio = context_state.usage_ratio(),
        compaction_count = context_state.session_obs.compaction_count
    );
    if let std::borrow::Cow::Owned(degraded) =
        degrade_unsupported_multimodal(&messages, &main_call.capabilities)
    {
        messages = degraded;
    }

    let render_cli_output = !ctx.session_runtime.suppress_cli_output;
    let renderer = Arc::new(Mutex::new(MarkdownRenderer::new()));
    ctx.session_runtime
        .plan_runtime
        .workers
        .set_parent_tools(&tool_definitions);
    let config = AgentLoopConfig {
        max_attempts: ctx.config.llm.agent_max_attempts,
        system_prompt: Some(system_text.to_string()),
        max_tool_rounds: usize::MAX,
        retry_base_delay_ms: ctx.config.llm.agent_retry_base_delay_ms,
        thinking_level,
        speed,
        session_id: session_id.clone(),
        tool_definitions,
        context_config: context_config.clone(),
        compaction_provider: Some(compaction_provider.clone()),
        compaction_catalog_id: Some(compaction_call.catalog_id.clone()),
        compaction_output_limit,
        compaction_input_budget,
        title_provider: title_provider.clone(),
        title_model,
        title_output_limit,
        title_thinking_level,
        fallback_compaction_level: ctx
            .global_services
            .llm_resolver
            .task_effort_for(LlmScene::Compaction, &main_call),
        agent_trail_dir: ctx
            .scope_services
            .agent_trail_dir
            .to_string_lossy()
            .to_string(),
        read_file_state: ctx.session_runtime.read_file_state.clone(),
        openai_files_runtime: ctx.openai_files_runtime_for(&main_call),
        checkpoint_store: ctx.scope_services.checkpoint_store.clone(),
        message_append_sink: Some(ctx.session_runtime.message_append_sink.clone()),
        parent_session_id: None,
        spawn_depth: 0,
        subagent_type: crate::core::agent_loop::SubagentType::User,
        plan_runtime: Some(ctx.session_runtime.plan_runtime.clone()),
        review_target: None,
        skill_set: Some(ctx.scope_services.skill_set.clone()),
        ephemeral_tail_provider: Some(runtime_tail_provider(ctx)),
    };
    let main_provider = main_call.provider_impl.clone();
    let mut agent_loop = AgentLoop::new(
        main_call,
        ctx.global_services.primitive.clone(),
        ctx.global_services.event_bus.clone(),
        config,
        turn_token,
    );
    agent_loop = agent_loop.with_tool_registry(ctx.global_services.tool_registry.clone());
    if let Some(connectors) = ctx.connector_tools() {
        agent_loop = agent_loop.with_connector_tools(connectors);
    }
    agent_loop = agent_loop
        .with_plugin_engine_config(crate::ext::PluginEngineConfig::from_config(&ctx.config));
    if let Some(backend) = ctx.global_services.config_backend.clone() {
        agent_loop = agent_loop.with_config_backend(backend);
    }
    if let Some(backend) = ctx.global_services.package_install_backend.clone() {
        agent_loop = agent_loop.with_package_install_backend(backend);
    }
    agent_loop = agent_loop.with_bash_task_registry(ctx.session_runtime.bash_task_registry.clone());
    agent_loop = agent_loop.with_web_fetch_runtime(ctx.global_services.web_fetch_runtime.clone());
    agent_loop = agent_loop.with_web_search_runtime(ctx.global_services.web_search_runtime.clone());
    agent_loop = agent_loop.with_todos_runtime(ctx.session_runtime.todos_runtime.clone());
    agent_loop = agent_loop.with_session_manager(ctx.session_runtime.session.as_ref().clone());
    agent_loop =
        agent_loop.with_shared_follow_up_queue(ctx.session_runtime.follow_up_queue.clone());
    agent_loop = agent_loop.with_shared_steering_queue(ctx.session_runtime.steering_queue.clone());
    agent_loop = agent_loop.with_completion_routes(ctx.session_runtime.completion_routes.clone());

    let previous_state = std::mem::replace(
        context_state,
        make_fallback_context_state(ctx, system_text, &context_config),
    );
    agent_loop.set_context_state(Some(previous_state));

    let listener_ids = if render_cli_output {
        let cli_turn_renderer = cli_turn_renderer::CliTurnRenderer::new(
            Arc::clone(&renderer),
            Arc::clone(&ctx.session_runtime.thinking_display),
            Some(session_id.clone()),
            ctx.config.llm.thinking.print_to_stderr,
            ctx.config.llm.tool_cli_verbosity,
        );
        Some(cli_turn_renderer.register(&*ctx.global_services.event_bus))
    } else {
        None
    };
    let thinking_persist_listener_ids = if render_cli_output && ctx.config.llm.thinking.persist {
        let transcript_path = ctx
            .session_runtime
            .session
            .current_transcript_path()?
            .ok_or_else(|| AppError::Config(tr("terminal.noSession", &[])))?;
        Some(thinking_persist::register_thinking_persist_listeners(
            &*ctx.global_services.event_bus,
            transcript_path,
        ))
    } else {
        None
    };

    if render_cli_output {
        let active_plan = ctx.session_runtime.plan_runtime.active_plan();
        print!(
            "\n{}",
            agent_prompt_for_mode(
                &ctx.config.agent.id,
                ctx.session_runtime.plan_runtime.mode(),
                active_plan.as_ref(),
            )
        );
        io::stdout().flush().map_err(AppError::Io)?;
    }

    info!(
        target: "tomcat_chat_diag",
        phase = "chat_before_agent_run",
        session_stderr_listeners_active = true,
        message_stream_listener_registered = true
    );
    let outcome = agent_loop.run_turn(messages, turn_start).await;
    if let Some(ids) = &thinking_persist_listener_ids {
        thinking_persist::unregister_thinking_persist_listeners(
            &*ctx.global_services.event_bus,
            ids,
        );
    }
    if let Some(listener_ids) = &listener_ids {
        cli_turn_renderer::CliTurnRenderer::unregister(
            &*ctx.global_services.event_bus,
            listener_ids,
        );
    }

    if render_cli_output {
        if let Some(remaining) = renderer.lock().flush() {
            print!("{}", remaining);
            let _ = io::stdout().flush();
        }
    }

    let mut next_state = agent_loop.take_context_state().unwrap_or_else(|| {
        init_context_state(&ctx.session_runtime.session, &context_config, system_text)
            .unwrap_or_else(|_| make_fallback_context_state(ctx, system_text, &context_config))
    });
    if let AgentRunOutcome::Failed(error) = &outcome {
        if agent_loop.main_request_failed
            && crate::infra::error::llm_stage(error)
                == Some(crate::infra::error::LlmErrorStage::Connect)
            && crate::infra::error::llm_http_status(error).is_none()
        {
            ctx.global_services
                .llm_resolver
                .report_connect_failure(&main_provider);
        }
        let _ = rehydrate::recover_context_state_after_failed_turn(
            ctx,
            &context_config,
            system_text,
            error,
            &mut next_state,
        );
    }
    // Failure recovery may reload the previous snapshot. Apply only the run delta afterwards.
    crate::core::llm::UsageSnapshot::settle(
        &mut next_state.session_obs.usage,
        agent_loop.main_usage,
        starts_turn,
    );
    *context_state = next_state;

    match &outcome {
        AgentRunOutcome::Completed(result) => {
            persist::persist_turn_result(
                ctx,
                context_state,
                result.new_messages.clone(),
                CheckpointKind::TurnEnd,
            )?;
        }
        AgentRunOutcome::Interrupted(result) => {
            persist::persist_turn_result(
                ctx,
                context_state,
                result.new_messages.clone(),
                CheckpointKind::Interrupt,
            )?;
        }
        AgentRunOutcome::Failed(_) => {
            let _ = ctx
                .session_runtime
                .session
                .persist_context_observability(context_state);
        }
    }

    Ok(outcome)
}
