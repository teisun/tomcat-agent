//! One-shot child session assembly. Role-specific dispatchers own the task and
//! result contracts; this module owns the loop, its private state and seeds.
use std::sync::Arc;

use super::explorer::explorer_system_prompt_text;
use super::plan_reviewer::reviewer_system_prompt_text;
use super::prod_reviewer::{ProdReviewerDeps, ResolvedSubagentRuntime};
use super::{todo_runtime::TodosRuntime, PlanRuntime};
use crate::core::agent_loop::{AgentLoop, AgentLoopConfig, AgentRunOutcome};
use crate::core::agent_registry::SubagentSpawnContext;
use crate::core::llm::system_prompt::render_available_skills_prompt;
use crate::core::llm::{ChatMessage, ThinkingLevel};
use crate::core::session::subagent_transcript as transcript;
use crate::core::tools::pipeline::read_state::ReadFileState;
use crate::core::ContextState;

/// Use the same resolved binding as the request, even if the catalog reloads mid-dispatch.
pub(super) fn record_child_model(
    registry: &crate::core::agent_registry::AgentRegistry,
    parent: &str,
    id: &str,
    binding: &crate::core::llm::ResolvedCall,
    level: ThinkingLevel,
) -> Option<ThinkingLevel> {
    let effective = crate::core::llm::thinking_policy::effective_request_level(
        &binding.thinking_config,
        level,
        &binding.supported_reasoning_levels,
    );
    registry.record_model(
        parent,
        id,
        binding.catalog_id(),
        effective.map(|level| level.as_str().into()),
    );
    effective
}

pub(super) struct ChildSession {
    agent: AgentLoop,
    messages: Vec<ChatMessage>,
    shell: Option<Arc<crate::core::tools::primitive::BashTaskRegistry>>,
    pub(super) transcript_hint: Option<String>,
    pub(super) sink: Option<Arc<dyn crate::core::session::MessageAppendSink>>,
}

impl ChildSession {
    pub(super) fn new(
        deps: &ProdReviewerDeps,
        runtime: ResolvedSubagentRuntime,
        spawn: SubagentSpawnContext,
        level: ThinkingLevel,
        review_plan: Option<(Arc<PlanRuntime>, std::path::PathBuf)>,
        brief: String,
    ) -> Self {
        Self::assemble(deps, runtime, spawn, level, review_plan, brief, None)
    }

    pub(super) fn for_worker(
        deps: &ProdReviewerDeps,
        runtime: ResolvedSubagentRuntime,
        spawn: SubagentSpawnContext,
        level: ThinkingLevel,
        brief: String,
        setup: super::worker::WorkerSession<'_>,
    ) -> Self {
        Self::assemble(deps, runtime, spawn, level, None, brief, Some(setup))
    }
    fn assemble(
        deps: &ProdReviewerDeps,
        runtime: ResolvedSubagentRuntime,
        spawn: SubagentSpawnContext,
        level: ThinkingLevel,
        review_plan: Option<(Arc<PlanRuntime>, std::path::PathBuf)>,
        brief: String,
        mut worker: Option<super::worker::WorkerSession<'_>>,
    ) -> Self {
        let root = &deps.agent_trail_dir;
        let id = &spawn.child_session_id;
        let binding = runtime.main_call;
        let effective_level = record_child_model(
            &deps.agent_registry,
            &spawn.parent_session_id,
            id,
            &binding,
            level,
        );
        let tokens = binding.limits.input_budget_tokens;
        let turns = deps.max_turns.max(1);
        let sink = transcript::open_subagent_transcript(
            root,
            id,
            spawn.subagent_type,
            binding.catalog_id(),
            &spawn.parent_session_id,
        );
        let path = sink
            .as_ref()
            .and_then(|_| transcript::subagent_transcript_path(root, id));
        let transcript_hint = path
            .as_ref()
            .and_then(|_| transcript::format_subagent_transcript_path(root, id));
        let todos = worker
            .as_ref()
            .map(|w| w.todos.clone())
            .unwrap_or_else(|| Arc::new(TodosRuntime::open(root.into(), id.clone(), None)));
        let (system, skill_set, skill_prompt) = if let Some((plan, _)) = &review_plan {
            let skills = deps.skill_set.read();
            let expose = plan.expose_skills_to_reviewer() && !skills.visible_skills().is_empty();
            let prompt = expose
                .then(|| {
                    render_available_skills_prompt(
                        &skills,
                        crate::infra::config::compute_context_budget_chars_from_tokens(tokens),
                        &deps.skills_config,
                    )
                })
                .flatten();
            (
                reviewer_system_prompt_text().to_owned(),
                expose.then(|| deps.skill_set.clone()),
                prompt,
            )
        } else if let Some(w) = &worker {
            (w.system.clone(), Some(deps.skill_set.clone()), None)
        } else {
            (explorer_system_prompt_text().to_owned(), None, None)
        };
        let tools = worker.as_ref().map(|w| w.tools.clone()).unwrap_or_else(|| {
            super::child_tools::for_role(spawn.subagent_type, skill_set.is_some())
                .expect("supported child role")
        });
        let uses_bash = tools.iter().any(|t| t["function"]["name"] == "bash");
        let mut system = if worker.is_some() {
            system
        } else {
            format!("{system}\n(max_turns budget: {turns} reasoning turns)\n")
        };
        if let Some(prompt) = skill_prompt {
            system.push('\n');
            system.push_str(&prompt);
        }
        let mut messages = if let Some((mut history, mut repairs)) =
            worker.as_mut().and_then(|w| w.history.take())
        {
            transcript::persist_initial_messages(sink.as_ref(), &mut repairs);
            history.extend(repairs);
            history
        } else {
            transcript::persist_initial_messages(
                sink.as_ref(),
                &mut [ChatMessage::system(&system)],
            );
            Vec::new()
        };
        let mut latest = ChatMessage::user(brief);
        transcript::persist_initial_messages(sink.as_ref(), std::slice::from_mut(&mut latest));
        messages.push(latest);
        let chars = messages
            .iter()
            .map(crate::core::session::manager::estimate_msg_chars)
            .sum::<usize>();
        let state = ContextState::fresh(tokens, system.len() + chars, path.unwrap_or_default());
        let bus = Arc::new(super::child_activity::ChildActivity {
            bus: deps.event_bus.clone(),
            registry: deps.agent_registry.clone(),
            parent: spawn.parent_session_id.clone(),
            child: id.clone(),
        });
        let (plan_runtime, review_target) = review_plan.unzip();
        let cfg = AgentLoopConfig {
            max_attempts: deps.agent_max_attempts,
            system_prompt: Some(system),
            max_tool_rounds: if worker.is_some() {
                usize::MAX
            } else {
                turns as usize
            },
            retry_base_delay_ms: deps.agent_retry_base_delay_ms,
            thinking_level: effective_level,
            speed: deps
                .model_catalog
                .resolve_speed(deps.model_prefs.as_ref(), binding.catalog_id()),
            session_id: id.clone(),
            tool_definitions: tools,
            context_config: runtime.context_config,
            compaction_provider: runtime.compaction_provider,
            compaction_catalog_id: runtime.compaction_catalog_id,
            compaction_output_limit: runtime
                .compaction_output_limit
                .or_else(|| binding.output_limit_for_request(None).0),
            compaction_input_budget: runtime.compaction_input_budget,
            title_provider: None,
            title_model: String::new(),
            title_output_limit: None,
            title_thinking_level: None,
            fallback_compaction_level: runtime.fallback_compaction_level,
            agent_trail_dir: root.clone(),
            read_file_state: Arc::new(ReadFileState::with_mutation_stamp_refresh(
                deps.refresh_mutation_stamp,
            )),
            openai_files_runtime: runtime.openai_files_runtime,
            checkpoint_store: if worker.is_some() {
                Arc::new(crate::core::checkpoint::NoopStore)
            } else {
                deps.checkpoint_store.clone()
            },
            message_append_sink: sink.clone(),
            parent_session_id: Some(spawn.parent_session_id),
            spawn_depth: spawn.spawn_depth,
            subagent_type: spawn.subagent_type,
            plan_runtime,
            review_target,
            skill_set,
            ephemeral_tail_provider: None,
        };
        let mut agent = AgentLoop::new(
            binding,
            deps.primitive.clone(),
            bus,
            cfg,
            spawn.cancel_token,
        )
        .with_todos_runtime(todos);
        let shell = if let Some(w) = worker {
            let has = |name: &str| w.tools.iter().any(|t| t["function"]["name"] == name);
            if let Some(fetch) = w.services.web_fetch.as_ref().filter(|_| has("web_fetch")) {
                agent = agent.with_web_fetch_runtime(Arc::new(fetch.for_child(w.results_dir)));
            }
            if let Some(search) = w.services.web_search.as_ref().filter(|_| has("web_search")) {
                agent = agent.with_web_search_runtime(search.clone());
            }
            if let Some(shared) = w
                .services
                .mcp
                .as_ref()
                .filter(|_| super::child_tools::CONNECTOR_TOOLS.into_iter().any(has))
            {
                agent = agent
                    .with_connector_tools(crate::core::connector::mcp::manager::McpToolView::new(
                        shared.clone(),
                        None,
                    ))
                    .with_plugin_engine_config(w.services.plugin_engine.clone());
            }
            agent = agent
                .with_bash_task_registry(w.shell.clone())
                .with_shared_steering_queue(w.inbox);
            Some(w.shell)
        } else if uses_bash {
            let registry = crate::core::tools::primitive::build_bash_task_registry(
                &deps.bash_config,
                std::path::Path::new(root)
                    .join("tool-results")
                    .join(format!("subagent-{}", spawn.subagent_type.as_str()))
                    .join(id),
                deps.gate.clone(),
                deps.confirmation.clone(),
                deps.audit.clone(),
                deps.bash_ast.clone(),
                Some(deps.agent_workspace_dir.clone()),
            );
            registry.set_environment(deps.primitive.child_environment());
            agent = agent.with_bash_task_registry(registry.clone());
            Some(registry)
        } else {
            None
        };
        agent.set_context_state(Some(state));
        Self {
            agent,
            messages,
            shell,
            sink,
            transcript_hint,
        }
    }

    pub(super) async fn run(mut self) -> AgentRunOutcome {
        use futures_util::FutureExt;
        // Keep the loop's resources accessible while unwinding a provider/tool panic.
        let outcome = std::panic::AssertUnwindSafe(self.agent.run(self.messages))
            .catch_unwind()
            .await;
        let cleanup_error = match self.shell {
            Some(shell) => shell.stop_all_running().await.err(),
            None => None,
        };
        if let Some(mut state) = self.agent.take_context_state() {
            state.preheat.abort_and_join().await;
        }
        match outcome {
            Ok(outcome) => cleanup_error.map_or(outcome, AgentRunOutcome::Failed),
            Err(payload) => {
                let message = payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("unknown cause");
                let cleanup = cleanup_error
                    .map(|e| format!("; cleanup: {e}"))
                    .unwrap_or_default();
                AgentRunOutcome::Failed(crate::AppError::Internal(format!(
                    "child panicked: {message}{cleanup}"
                )))
            }
        }
    }
}
