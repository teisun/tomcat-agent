//! plan reviewer / code reviewer 的生产 dispatcher。
//!
//! 两者都通过 `spawn_subagent_internal` 同步派发，但子 Agent 类型、prompt、tool 白名单、
//! 结构化摘要类型都彼此独立；这里只保留共享的依赖注入和 spawn 机械流程。

use std::sync::{Arc, Weak};

use async_trait::async_trait;
use tracing::warn;

use crate::core::agent_loop::{AgentLoop, AgentLoopConfig, AgentRunOutcome, SubagentType};
use crate::core::agent_registry::{AgentRegistry, SubagentOutcome, SubagentOutcomeLabel};
use crate::core::llm::openai_files::OpenAiFilesRuntime;
use crate::core::llm::system_prompt::render_available_skills_prompt;
use crate::core::llm::{
    ChatMessage, LlmProvider, LlmResolver, LlmScene, ResolvedCall, SharedModelCatalog,
};
use crate::core::plan_runtime::code_reviewer::{
    build_code_review_prompt, code_review_system_prompt_text,
    code_reviewer_allowed_tools_with_policy, collect_git_changed_files, CodeReviewPromptInput,
    CodeReviewSummary,
};
use crate::core::plan_runtime::explorer::{build_explorer_prompt, ExplorerReport, ExplorerTask};
use crate::core::plan_runtime::plan_reviewer::{build_review_prompt, PlanReviewSummary};
use crate::core::plan_runtime::review::{
    count_assistant_turns, extract_review_text, parse_review_block, resolve_internal_tools,
};
use crate::core::plan_runtime::{
    CodeReviewDispatchInfo, CodeReviewerDispatcher, ExplorerDispatcher, PlanReviewerDispatcher,
    PlanRuntime,
};
use crate::core::session::manager::SessionManager;
use crate::core::tools::pipeline::read_state::ReadFileState;
use crate::core::tools::primitive::PrimitiveExecutor;
use crate::core::{CheckpointStore, ModelPrefsStore};
use crate::infra::config::{ContextConfig, LlmFilesConfig};
use crate::infra::event_bus::EventBus;

/// 生产 plan reviewer dispatcher。装配点：`ChatContext::from_config`。
pub struct ProdPlanReviewerDispatcher {
    origin: &'static str,
    deps: Option<ProdReviewerDeps>,
}

/// 生产 code reviewer dispatcher。装配点：`ChatContext::from_config`。
pub struct ProdCodeReviewerDispatcher {
    origin: &'static str,
    deps: Option<ProdReviewerDeps>,
}

/// 完整依赖集合；构造时一次性注入。dispatch 仅 clone Arc 拷贝到 spawn 闭包。
#[derive(Clone)]
pub struct ProdReviewerDeps {
    pub agent_registry: Arc<AgentRegistry>,
    pub parent_session_id: String,
    pub llm_resolver: Arc<dyn LlmResolver>,
    /// Shared catalog and per-model preferences resolve the same clamped
    /// effort used by the main agent loop.
    pub model_catalog: SharedModelCatalog,
    pub model_prefs: Arc<ModelPrefsStore>,
    pub primitive: Arc<dyn PrimitiveExecutor>,
    pub event_bus: Arc<dyn EventBus>,
    pub agent_trail_dir: String,
    pub checkpoint_store: Arc<dyn CheckpointStore>,
    pub context_config: ContextConfig,
    pub agent_max_attempts: u32,
    pub agent_retry_base_delay_ms: u64,
    /// 每个子 Agent 的 read 去重表必须独立；这里只传同一份配置，而非共享状态。
    pub refresh_mutation_stamp: bool,
    pub llm_files_config: LlmFilesConfig,
    pub sessions_dir: std::path::PathBuf,
    pub agent_workspace_dir: std::path::PathBuf,
    pub agent_definition_dir: std::path::PathBuf,
    pub project_resource_dir: String,
    pub skill_set: Arc<parking_lot::RwLock<crate::core::skill::SkillSet>>,
    pub skills_config: crate::infra::config::SkillsConfig,
    pub bash_config: crate::infra::config::ToolsBashConfig,
    pub gate: Arc<dyn crate::core::permission::PermissionGate>,
    pub confirmation: Arc<dyn crate::core::tools::contract::confirmation::UserConfirmationProvider>,
    pub audit: Arc<dyn crate::infra::AuditRecorder>,
    pub bash_ast: crate::core::permission::BashAstChecker,
    /// Weak 引用避免与 `PlanRuntime` 内部 dispatcher 字段形成 cycle。
    pub plan_runtime: Weak<PlanRuntime>,
    /// `[reviewer].model_override`。为空时在**每次派发**时取当前会话模型，
    /// 而不是启动时定死 `config.llm.default_model`——否则你在 UI 上换了模型，
    /// reviewer 还在用旧的那个。
    pub model_override: Option<String>,
    /// 会话模型也拿不到时（例如第一回合之前就派发）的最后兜底。
    pub fallback_model: String,
    /// 子 AgentLoop `max_tool_rounds`（`TOMCAT_REVIEWER_MAX_TURNS` 默认 64）。
    pub max_turns: u32,
}

impl ProdReviewerDeps {
    pub(super) fn resolve_model_settings(
        &self,
        plan_runtime: &PlanRuntime,
        role: Option<crate::infra::config::ModelRole>,
    ) -> (String, crate::core::llm::ThinkingLevel) {
        let parent = read_parent_session_settings(&self.sessions_dir, &self.parent_session_id);
        let session_model = match parent.as_ref() {
            // A readable entry with no override must not revive the runtime's stale choice.
            Some((model, _)) => model.clone(),
            None => plan_runtime.session_model(),
        };
        // A refreshed default can differ from the child's original fallback model.
        let parent_model = self
            .llm_resolver
            .selected_model_id(session_model.as_deref());
        let model = if let Some(role) = role {
            let inherited = resolve_dispatch_model(
                self.model_override.as_deref(),
                Some(&parent_model),
                &self.fallback_model,
            );
            self.llm_resolver.subagent_model(role, &inherited)
        } else {
            resolve_dispatch_model(
                self.model_override.as_deref(),
                session_model.as_deref(),
                &self.fallback_model,
            )
        };
        let parent_level = parent.and_then(|(_, level)| level);
        let session_level = role
            .and_then(|r| self.llm_resolver.subagent_thinking_level(r))
            .or_else(|| {
                if role == Some(crate::infra::config::ModelRole::Worker) {
                    Some(self.model_catalog.resolve_reasoning_level(
                        &self.model_prefs,
                        &parent_model,
                        parent_level,
                    ))
                } else {
                    parent_level.filter(|_| model == parent_model)
                }
            });
        let level = self.model_catalog.resolve_reasoning_level(
            self.model_prefs.as_ref(),
            &model,
            session_level,
        );
        (model, level)
    }

    fn resolve_speed(&self, model_id: &str) -> Option<crate::core::llm::Speed> {
        self.model_catalog
            .resolve_speed(self.model_prefs.as_ref(), model_id)
    }
}

pub(crate) struct ResolvedSubagentRuntime {
    pub main_call: ResolvedCall,
    pub context_config: ContextConfig,
    pub compaction_provider: Option<Arc<dyn LlmProvider>>,
    pub compaction_catalog_id: Option<String>,
    pub compaction_output_limit: Option<u32>,
    pub fallback_compaction_level: Option<crate::ThinkingLevel>,
    pub compaction_input_budget: Option<usize>,
    pub openai_files_runtime: Option<Arc<OpenAiFilesRuntime>>,
}

struct SubagentCompactionRuntime {
    context_config: ContextConfig,
    catalog_id: Option<String>,
    provider: Option<Arc<dyn LlmProvider>>,
    output_limit: Option<u32>,
    input_budget: Option<usize>,
}

fn resolve_subagent_compaction_runtime(
    llm_resolver: &dyn LlmResolver,
    base_context_config: &ContextConfig,
    main_catalog_id: &str,
) -> SubagentCompactionRuntime {
    let mut context_config = base_context_config.clone();
    match llm_resolver.resolve(LlmScene::Compaction, Some(main_catalog_id)) {
        Ok(call) => {
            let output_limit = call.output_limit_for_request(None).0;
            context_config.compaction_thinking_level = call.thinking_level;
            context_config.compaction_model = call.model;
            SubagentCompactionRuntime {
                context_config,
                provider: Some(call.provider_impl),
                catalog_id: Some(call.catalog_id),
                output_limit,
                input_budget: Some(call.limits.input_budget_tokens),
            }
        }
        Err(err) => {
            warn!(
                error = %err,
                "failed to resolve child-agent compaction runtime; falling back to main provider"
            );
            SubagentCompactionRuntime {
                context_config,
                provider: None,
                catalog_id: None,
                output_limit: None,
                input_budget: None,
            }
        }
    }
}

pub(crate) fn resolve_subagent_runtime(
    llm_resolver: &dyn LlmResolver,
    base_context_config: &ContextConfig,
    llm_files_config: &LlmFilesConfig,
    sessions_dir: &std::path::Path,
    session_id: &str,
    model_id: &str,
) -> Result<ResolvedSubagentRuntime, crate::infra::error::AppError> {
    let main_call = llm_resolver.resolve(LlmScene::Main, Some(model_id))?;
    let fallback_compaction_level = llm_resolver.task_effort_for(LlmScene::Compaction, &main_call);
    let SubagentCompactionRuntime {
        mut context_config,
        provider: compaction_provider,
        catalog_id: compaction_catalog_id,
        output_limit: compaction_output_limit,
        input_budget: compaction_input_budget,
    } = resolve_subagent_compaction_runtime(
        llm_resolver,
        base_context_config,
        main_call.catalog_id(),
    );
    let openai_files_runtime = crate::core::llm::openai_files::build_runtime_for_provider(
        main_call.provider_impl.as_ref(),
        llm_files_config,
        sessions_dir,
        session_id,
    )
    .map(Arc::new);
    if compaction_provider.is_none() {
        context_config.compaction_thinking_level = fallback_compaction_level;
        context_config.compaction_model = main_call.model.clone();
    }
    Ok(ResolvedSubagentRuntime {
        fallback_compaction_level,
        main_call,
        context_config,
        compaction_provider,
        compaction_catalog_id,
        compaction_output_limit,
        compaction_input_budget,
        openai_files_runtime,
    })
}

/// Reads the parent's model and effort together at child-dispatch time. A readable record
/// without a model override must not fall through to a stale in-memory selection.
pub(crate) fn read_parent_session_settings(
    sessions_dir: &std::path::Path,
    parent_session_id: &str,
) -> Option<(Option<String>, Option<crate::core::llm::ThinkingLevel>)> {
    let manager = SessionManager::new(sessions_dir.to_path_buf());
    match manager.get_session_by_id(parent_session_id) {
        Ok(Some(entry)) => Some((
            entry
                .model_override
                .filter(|model| !model.trim().is_empty()),
            entry
                .thinking_level
                .as_deref()
                .and_then(crate::core::llm::ThinkingLevel::parse),
        )),
        Ok(None) | Err(_) => None,
    }
}

/// 子 Agent 派发模型的解析顺序：显式 override > 当前会话模型 > 启动兜底。
///
/// 会话模型放在配置兜底之前，是因为你在 UI 上换模型是当下的、明确的意图；
/// 启动时读到的 `llm.default_model` 只是缺省值。空字符串一律当作"没配"。
pub(crate) fn resolve_dispatch_model(
    model_override: Option<&str>,
    session_model: Option<&str>,
    fallback: &str,
) -> String {
    model_override
        .filter(|m| !m.is_empty())
        .or(session_model.filter(|m| !m.is_empty()))
        .unwrap_or(fallback)
        .to_string()
}

impl ProdPlanReviewerDispatcher {
    pub fn stub(origin: &'static str) -> Self {
        Self { origin, deps: None }
    }

    pub fn new(origin: &'static str, deps: ProdReviewerDeps) -> Self {
        Self {
            origin,
            deps: Some(deps),
        }
    }
}

#[async_trait]
impl PlanReviewerDispatcher for ProdPlanReviewerDispatcher {
    async fn dispatch(
        &self,
        plan_id: &str,
        plan_path: &std::path::Path,
        plan_text: &str,
        _allow_review_edit: bool,
    ) -> PlanReviewSummary {
        let Some(deps) = self.deps.as_ref() else {
            return PlanReviewSummary::aborted_with(format!("[{}] Production plan reviewer sub-Agent dependencies were not supplied (stub mode)", self.origin));
        };
        let Some(plan_runtime) = deps.plan_runtime.upgrade() else {
            return PlanReviewSummary::aborted_with(format!(
                "[{}] PlanRuntime was dropped; plan reviewer dispatch cancelled",
                self.origin
            ));
        };

        let plan_path =
            crate::core::permission::gate::canonicalize_with_existing_ancestor(plan_path);
        let workspace_root = Some(deps.agent_workspace_dir.as_path());
        let initial_user_message =
            build_review_prompt(plan_id, plan_text, &plan_path, workspace_root);
        let turns_limit = deps.max_turns.max(1);

        let (model_id, level) = deps.resolve_model_settings(
            &plan_runtime,
            Some(crate::infra::config::ModelRole::PlanReviewer),
        );
        let parent_session_id = deps.parent_session_id.clone();
        let origin = self.origin;
        let runtime = match resolve_subagent_runtime(
            deps.llm_resolver.as_ref(),
            &deps.context_config,
            &deps.llm_files_config,
            &deps.sessions_dir,
            &parent_session_id,
            &model_id,
        ) {
            Ok(runtime) => runtime,
            Err(err) => {
                let mut s = PlanReviewSummary::aborted_with(format!(
                    "[{}] Could not resolve plan reviewer model `{model_id}`: {err}",
                    self.origin
                ));
                s.reviewer_turns_limit = turns_limit;
                s.reviewer_stop_reason = "model_unresolved".into();
                return s;
            }
        };
        let child_deps = deps.clone();
        let plan_id_for_closure = plan_id.to_owned();

        let (tx, rx) = tokio::sync::oneshot::channel::<PlanReviewSummary>();

        let spawn_result = deps
            .agent_registry
            .spawn_subagent_internal(
                &parent_session_id,
                SubagentType::PlanReviewer,
                move |spawn_ctx| async move {
                    let child_session_id = spawn_ctx.child_session_id.clone();
                    let transcript_root = &child_deps.agent_trail_dir;
                    let child = super::child_session::ChildSession::new(
                        &child_deps,
                        runtime,
                        spawn_ctx,
                        level,
                        Some((plan_runtime.clone(), plan_path)),
                        initial_user_message,
                    );
                    plan_runtime.write_plan_review_started_transcript(
                        &plan_id_for_closure,
                        Some(&child_session_id),
                        child.transcript_hint.as_deref(),
                    );
                    let sink = child.sink.clone();
                    let run_outcome = child.run().await;

                    let (summary, label) = build_plan_summary_from_outcome(
                        origin,
                        &child_session_id,
                        turns_limit,
                        run_outcome,
                    );
                    let mut summary = summary;
                    crate::core::session::subagent_transcript::append_subagent_transcript_hint(
                        &mut summary.summary,
                        transcript_root,
                        &child_session_id,
                    );
                    let outcome = SubagentOutcome {
                        child_session_id,
                        subagent_type: SubagentType::PlanReviewer,
                        outcome_label: label,
                        error_message: summary.aborted.then(|| summary.summary.clone()),
                    };
                    let exit = crate::core::agent_registry::ChildExit::recorded(
                        outcome,
                        summary.summary.clone(),
                        sink,
                    );
                    let _ = tx.send(summary);
                    exit
                },
            )
            .await;

        match spawn_result {
            Ok(_) => match rx.await {
                Ok(summary) => summary,
                Err(_) => PlanReviewSummary::aborted_with(format!(
                    "[{}] plan reviewer sub-Agent exited but its summary channel closed early",
                    self.origin
                )),
            },
            Err(e) => {
                let mut s = PlanReviewSummary::aborted_with(format!(
                    "[{}] Could not spawn reviewer: {e}",
                    self.origin
                ));
                s.reviewer_turns_limit = turns_limit;
                s.reviewer_stop_reason = "spawn_error".into();
                s
            }
        }
    }
}

impl ProdCodeReviewerDispatcher {
    pub fn stub(origin: &'static str) -> Self {
        Self { origin, deps: None }
    }

    pub fn new(origin: &'static str, deps: ProdReviewerDeps) -> Self {
        Self {
            origin,
            deps: Some(deps),
        }
    }
}

#[async_trait]
impl CodeReviewerDispatcher for ProdCodeReviewerDispatcher {
    async fn dispatch(
        &self,
        plan_id: &str,
        plan_text: &str,
        review_state: &crate::core::plan_runtime::file_store::PlanFileFrontmatter,
        dispatch: &CodeReviewDispatchInfo,
    ) -> CodeReviewSummary {
        let Some(deps) = self.deps.as_ref() else {
            return CodeReviewSummary::aborted_with(format!("[{}] Production code reviewer sub-Agent dependencies were not supplied (stub mode)", self.origin));
        };
        let Some(plan_runtime) = deps.plan_runtime.upgrade() else {
            return CodeReviewSummary::aborted_with(format!(
                "[{}] PlanRuntime was dropped; code reviewer dispatch cancelled",
                self.origin
            ));
        };

        let plan_path = match plan_runtime.resolved_plan_path(plan_id) {
            Ok(path) => path,
            Err(err) => return CodeReviewSummary::aborted_with(err),
        };
        let workspace_root = Some(deps.agent_workspace_dir.as_path());
        let changed_files = collect_git_changed_files(deps.agent_workspace_dir.as_path()).await;
        let is_incremental = dispatch.is_incremental;
        // The previous review timestamp is not a content boundary. Incremental
        // review keeps its round context, but receives the current full diff.
        let review_files = if is_incremental {
            changed_files.clone()
        } else {
            Vec::new()
        };
        let initial_user_message = build_code_review_prompt(CodeReviewPromptInput {
            plan_id,
            plan_text,
            plan_path: &plan_path,
            workspace_root,
            changed_files: &changed_files,
            review_files: &review_files,
            round: dispatch.round,
            is_incremental,
            open_findings: &review_state.code_review_open_findings,
            disputed_findings: &review_state.code_review_disputed_findings,
        });
        let turns_limit = deps.max_turns.max(1);

        let primitive = Arc::clone(&deps.primitive);
        let event_bus = Arc::clone(&deps.event_bus);
        let agent_trail_dir = deps.agent_trail_dir.clone();
        let checkpoint_store = Arc::clone(&deps.checkpoint_store);
        let refresh_mutation_stamp = deps.refresh_mutation_stamp;
        let shared_skill_set = Arc::clone(&deps.skill_set);
        let skill_set = deps.skill_set.read().clone();
        let bash_config = deps.bash_config.clone();
        let gate = Arc::clone(&deps.gate);
        let confirmation = Arc::clone(&deps.confirmation);
        let audit = Arc::clone(&deps.audit);
        let bash_ast = deps.bash_ast.clone();
        let bash_cwd = deps.agent_workspace_dir.clone();
        let expose_skills =
            plan_runtime.expose_skills_to_reviewer() && !skill_set.visible_skills().is_empty();
        let tool_defs =
            resolve_internal_tools(&code_reviewer_allowed_tools_with_policy(expose_skills));
        let (model_id, level) = deps.resolve_model_settings(&plan_runtime, None);
        let registry = deps.agent_registry.clone();
        let speed = deps.resolve_speed(&model_id);
        let parent_session_id = deps.parent_session_id.clone();
        let parent_session_id_for_closure = parent_session_id.clone();
        let origin = self.origin;
        let runtime = match resolve_subagent_runtime(
            deps.llm_resolver.as_ref(),
            &deps.context_config,
            &deps.llm_files_config,
            &deps.sessions_dir,
            &parent_session_id,
            &model_id,
        ) {
            Ok(runtime) => runtime,
            Err(err) => {
                let mut s = CodeReviewSummary::aborted_with(format!(
                    "[{}] Could not resolve code reviewer model `{model_id}`: {err}",
                    self.origin
                ));
                s.reviewer_turns_limit = turns_limit;
                s.reviewer_stop_reason = "model_unresolved".into();
                return s;
            }
        };
        let context_budget_chars = crate::infra::config::compute_context_budget_chars_from_tokens(
            runtime.main_call.limits.input_budget_tokens,
        );
        let skill_prompt = if expose_skills {
            render_available_skills_prompt(&skill_set, context_budget_chars, &deps.skills_config)
        } else {
            None
        };
        let plan_id_for_closure = plan_id.to_string();
        let plan_text_for_validation = plan_text.to_owned();
        let dispatch = dispatch.clone();
        let compaction_provider = runtime.compaction_provider.clone();
        let compaction_output_limit = runtime
            .compaction_output_limit
            .or_else(|| runtime.main_call.output_limit_for_request(None).0);
        let compaction_input_budget = runtime.compaction_input_budget;
        let context_config = runtime.context_config.clone();
        let openai_files_runtime = runtime.openai_files_runtime.clone();
        let max_attempts = deps.agent_max_attempts;
        let retry_base_delay_ms = deps.agent_retry_base_delay_ms;
        let binding = runtime.main_call;
        let transcript_model = binding.catalog_id().to_string();

        let (tx, rx) = tokio::sync::oneshot::channel::<CodeReviewSummary>();

        let spawn_result = deps
            .agent_registry
            .spawn_subagent_internal(
                &parent_session_id,
                SubagentType::CodeReviewer,
                move |spawn_ctx| async move {
                    let read_file_state = Arc::new(ReadFileState::with_mutation_stamp_refresh(
                        refresh_mutation_stamp,
                    ));
                    let child_session_id = spawn_ctx.child_session_id.clone();
                    let cancel_token = spawn_ctx.cancel_token.clone();
                    let transcript_root = agent_trail_dir.clone();
                    let bash_task_registry =
                        crate::core::tools::primitive::build_bash_task_registry(
                            &bash_config,
                            std::path::PathBuf::from(&transcript_root)
                                .join("tool-results")
                                .join(format!("subagent-{}", spawn_ctx.subagent_type.as_str()))
                                .join(&child_session_id),
                            gate.clone(),
                            confirmation.clone(),
                            audit.clone(),
                            bash_ast.clone(),
                            Some(bash_cwd.clone()),
                        );
                    bash_task_registry.set_environment(primitive.child_environment());
                    let transcript_sink =
                        crate::core::session::subagent_transcript::open_subagent_transcript(
                            &transcript_root,
                            &child_session_id,
                            SubagentType::CodeReviewer,
                            &transcript_model,
                            &parent_session_id_for_closure,
                        );
                    let initial_message_sink = transcript_sink.clone();
                    let transcript_path =
                        crate::core::session::subagent_transcript::format_subagent_transcript_path(
                            &transcript_root,
                            &child_session_id,
                        );
                    plan_runtime.write_code_review_started_transcript(
                        &plan_id_for_closure,
                        dispatch.round,
                        &dispatch.review_attempt_id,
                        &dispatch.tool_call_id,
                        Some(&child_session_id),
                        transcript_path.as_deref(),
                    );

                    let mut system_text = format!(
                        "{}\n(max_turns budget: {} reasoning turns)\n",
                        code_review_system_prompt_text(),
                        turns_limit
                    );
                    if let Some(skill_prompt) = skill_prompt.as_ref() {
                        system_text.push('\n');
                        system_text.push_str(skill_prompt);
                    }
                    let thinking_level = super::child_session::record_child_model(
                        &registry,
                        &parent_session_id_for_closure,
                        &child_session_id,
                        &binding,
                        level,
                    );
                    let cfg = AgentLoopConfig {
                        max_attempts,
                        system_prompt: Some(system_text.clone()),
                        max_tool_rounds: turns_limit as usize,
                        retry_base_delay_ms,
                        thinking_level,
                        speed,
                        session_id: child_session_id.clone(),
                        tool_definitions: tool_defs,
                        context_config,
                        compaction_provider,
                        compaction_catalog_id: runtime.compaction_catalog_id,
                        compaction_output_limit,
                        compaction_input_budget,
                        title_provider: None,
                        title_model: String::new(),
                        title_output_limit: None,
                        title_thinking_level: None,
                        fallback_compaction_level: runtime.fallback_compaction_level,
                        agent_trail_dir,
                        read_file_state,
                        openai_files_runtime,
                        checkpoint_store,
                        message_append_sink: transcript_sink,
                        parent_session_id: Some(parent_session_id_for_closure.clone()),
                        spawn_depth: spawn_ctx.spawn_depth,
                        subagent_type: SubagentType::CodeReviewer,
                        review_target: None,
                        plan_runtime: None,
                        skill_set: if expose_skills {
                            Some(Arc::clone(&shared_skill_set))
                        } else {
                            None
                        },
                        ephemeral_tail_provider: None,
                    };
                    let mut agent_loop =
                        AgentLoop::new(binding, primitive, event_bus, cfg, cancel_token.clone())
                            .with_bash_task_registry(bash_task_registry.clone());
                    let mut initial_messages = [
                        ChatMessage::system(&system_text),
                        ChatMessage::user(&initial_user_message),
                    ];
                    crate::core::session::subagent_transcript::persist_initial_messages(
                        initial_message_sink.as_ref(),
                        &mut initial_messages,
                    );
                    let run_outcome = agent_loop.run(vec![initial_messages[1].clone()]).await;
                    let run_outcome = bash_task_registry
                        .stop_all_running()
                        .await
                        .map_or_else(AgentRunOutcome::Failed, |_| run_outcome);

                    let (summary, label) = build_code_summary_from_outcome(
                        origin,
                        &child_session_id,
                        turns_limit,
                        &plan_text_for_validation,
                        run_outcome,
                    );
                    let mut summary = summary;
                    crate::core::session::subagent_transcript::append_subagent_transcript_hint(
                        &mut summary.summary,
                        &transcript_root,
                        &child_session_id,
                    );
                    let _ = tx.send(summary.clone());

                    SubagentOutcome {
                        child_session_id: child_session_id.clone(),
                        subagent_type: SubagentType::CodeReviewer,
                        outcome_label: label,
                        error_message: if summary.aborted {
                            Some(summary.summary.clone())
                        } else {
                            None
                        },
                    }
                },
            )
            .await;

        match spawn_result {
            Ok(_) => match rx.await {
                Ok(summary) => summary,
                Err(_) => CodeReviewSummary::aborted_with(format!(
                    "[{}] code reviewer sub-Agent exited but its summary channel closed early",
                    self.origin
                )),
            },
            Err(e) => {
                let mut s = CodeReviewSummary::aborted_with(format!(
                    "[{}] Could not spawn code reviewer: {e}",
                    self.origin
                ));
                s.reviewer_turns_limit = turns_limit;
                s.reviewer_stop_reason = "spawn_error".into();
                s
            }
        }
    }
}

fn build_plan_summary_from_outcome(
    origin: &'static str,
    child_session_id: &str,
    turns_limit: u32,
    outcome: AgentRunOutcome,
) -> (PlanReviewSummary, SubagentOutcomeLabel) {
    match outcome {
        AgentRunOutcome::Completed(result) => {
            let turns_used = count_assistant_turns(&result.new_messages);
            let text = extract_review_text(&result);
            match parse_review_block(&text) {
                Some(parsed) => {
                    let mut s = PlanReviewSummary::from_parsed(parsed);
                    s.reviewer_turns_used = turns_used;
                    s.reviewer_turns_limit = turns_limit;
                    s.reviewer_stop_reason = if turns_used >= turns_limit {
                        "max_turns".into()
                    } else {
                        "completed".into()
                    };
                    s.child_session_id = child_session_id.to_string();
                    (s, SubagentOutcomeLabel::Completed)
                }
                None => {
                    let mut s = PlanReviewSummary::aborted_with(format!("[{origin}] Reviewer output does not match the <review> contract (child={child_session_id})"));
                    s.reviewer_turns_used = turns_used;
                    s.reviewer_turns_limit = turns_limit;
                    s.reviewer_stop_reason = "parse_error".into();
                    s.child_session_id = child_session_id.to_string();
                    (s, SubagentOutcomeLabel::Failed)
                }
            }
        }
        AgentRunOutcome::Interrupted(result) => {
            let turns_used = count_assistant_turns(&result.new_messages);
            let mut s = PlanReviewSummary::aborted_with(format!(
                "[{origin}] reviewer aborted/cancelled by parent (child={child_session_id})"
            ));
            s.reviewer_turns_used = turns_used;
            s.reviewer_turns_limit = turns_limit;
            s.reviewer_stop_reason = "parent_abort".into();
            s.child_session_id = child_session_id.to_string();
            (s, SubagentOutcomeLabel::Interrupted)
        }
        AgentRunOutcome::Failed(e) => {
            let mut s = PlanReviewSummary::aborted_with(format!(
                "[{origin}] reviewer sub-Agent failed: {e}"
            ));
            s.reviewer_turns_limit = turns_limit;
            s.reviewer_stop_reason = "llm_error".into();
            s.child_session_id = child_session_id.to_string();
            (s, SubagentOutcomeLabel::Failed)
        }
    }
}

fn build_code_summary_from_outcome(
    origin: &'static str,
    child_session_id: &str,
    turns_limit: u32,
    plan_text: &str,
    outcome: AgentRunOutcome,
) -> (CodeReviewSummary, SubagentOutcomeLabel) {
    match outcome {
        AgentRunOutcome::Completed(result) => {
            let turns_used = count_assistant_turns(&result.new_messages);
            let text = extract_review_text(&result);
            match parse_review_block(&text) {
                Some(parsed) => {
                    let mut s = CodeReviewSummary::from_parsed(parsed, plan_text);
                    s.reviewer_turns_used = turns_used;
                    s.reviewer_turns_limit = turns_limit;
                    s.reviewer_stop_reason = if turns_used >= turns_limit {
                        "max_turns".into()
                    } else {
                        "completed".into()
                    };
                    s.child_session_id = child_session_id.to_string();
                    (s, SubagentOutcomeLabel::Completed)
                }
                None => {
                    let mut s = CodeReviewSummary::aborted_with(format!("[{origin}] Reviewer output does not match the <review> contract (child={child_session_id})"));
                    s.reviewer_turns_used = turns_used;
                    s.reviewer_turns_limit = turns_limit;
                    s.reviewer_stop_reason = "parse_error".into();
                    s.child_session_id = child_session_id.to_string();
                    (s, SubagentOutcomeLabel::Failed)
                }
            }
        }
        AgentRunOutcome::Interrupted(result) => {
            let turns_used = count_assistant_turns(&result.new_messages);
            let mut s = CodeReviewSummary::aborted_with(format!(
                "[{origin}] reviewer aborted/cancelled by parent (child={child_session_id})"
            ));
            s.reviewer_turns_used = turns_used;
            s.reviewer_turns_limit = turns_limit;
            s.reviewer_stop_reason = "parent_abort".into();
            s.child_session_id = child_session_id.to_string();
            (s, SubagentOutcomeLabel::Interrupted)
        }
        AgentRunOutcome::Failed(e) => {
            let mut s = CodeReviewSummary::aborted_with(format!(
                "[{origin}] reviewer sub-Agent failed: {e}"
            ));
            s.reviewer_turns_limit = turns_limit;
            s.reviewer_stop_reason = "llm_error".into();
            s.child_session_id = child_session_id.to_string();
            (s, SubagentOutcomeLabel::Failed)
        }
    }
}

/// 生产 explorer dispatcher（`dispatch_agent` 的后端）。装配点：`ChatContext::from_config`。
pub struct ProdExplorerDispatcher {
    origin: &'static str,
    deps: Option<ProdReviewerDeps>,
}

impl ProdExplorerDispatcher {
    pub fn stub(origin: &'static str) -> Self {
        Self { origin, deps: None }
    }

    pub fn new(origin: &'static str, deps: ProdReviewerDeps) -> Self {
        Self {
            origin,
            deps: Some(deps),
        }
    }
}

#[async_trait]
impl ExplorerDispatcher for ProdExplorerDispatcher {
    async fn dispatch_batch(
        &self,
        tasks: &[ExplorerTask],
        delivery: Option<Arc<super::child_reports::ReportBatch>>,
        tool_call_id: Option<&str>,
    ) -> Result<super::explorer::ExplorerDelivery, String> {
        use super::explorer::{ExplorerDelivery, ExplorerTicket};
        use crate::core::agent_registry::SubagentSpawnContext;
        let deps = self
            .deps
            .as_ref()
            .ok_or("explorer dependencies were not supplied")?;
        let plan_runtime = deps
            .plan_runtime
            .upgrade()
            .ok_or("PlanRuntime was dropped")?;
        let (model_id, level) = deps.resolve_model_settings(
            &plan_runtime,
            Some(crate::infra::config::ModelRole::Explorer),
        );
        let turns_limit = deps.max_turns.max(1);
        let mut jobs = Vec::new();
        let mut receivers = Vec::new();
        for task in tasks {
            let runtime = resolve_subagent_runtime(
                deps.llm_resolver.as_ref(),
                &deps.context_config,
                &deps.llm_files_config,
                &deps.sessions_dir,
                &deps.parent_session_id,
                &model_id,
            )
            .map_err(|e| format!("Could not resolve explorer model `{model_id}`: {e}"))?;
            let origin = self.origin;
            let child_deps = deps.clone();
            let plan_runtime = plan_runtime.clone();
            let initial_user_message = build_explorer_prompt(task, Some(&deps.agent_workspace_dir));
            let description = task.description.clone();
            let origin_call = tool_call_id.map(str::to_owned);
            let (tx, rx) = tokio::sync::oneshot::channel();
            receivers.push(rx);
            let delivery = delivery.clone();
            jobs.push(move |spawn_ctx: SubagentSpawnContext| async move {
                let token = spawn_ctx.cancel_token.clone();
                let child_session_id = spawn_ctx.child_session_id.clone();
                let child = super::child_session::ChildSession::new(
                    &child_deps,
                    runtime,
                    spawn_ctx,
                    level,
                    None,
                    initial_user_message,
                );
                plan_runtime.write_explorer_started_transcript(
                    &description,
                    origin_call.as_deref(),
                    Some(&child_session_id),
                    child.transcript_hint.as_deref(),
                );
                let sink = child.sink.clone();
                let (mut report, label) = build_explorer_report_from_outcome(
                    origin,
                    &child_session_id,
                    turns_limit,
                    child.run().await,
                );
                let outcome = SubagentOutcome {
                    child_session_id,
                    subagent_type: SubagentType::Explorer,
                    outcome_label: label,
                    error_message: report.aborted.then(|| report.report.clone()),
                };
                crate::core::agent_registry::ChildExit::recorded(
                    outcome,
                    report.report.clone(),
                    sink,
                )
                .with_delivery(move || {
                    if let Some(batch) = delivery {
                        batch.publish(&report, &token);
                    } else {
                        if token.is_cancelled() {
                            report.aborted = true;
                            report.report = "Stopped".into();
                            report.stop_reason = "stopped".into();
                        }
                        let _ = tx.send(report);
                    }
                })
            });
        }
        let handles = deps
            .agent_registry
            .start_described_batch(
                &deps.parent_session_id,
                SubagentType::Explorer,
                tool_call_id,
                &tasks
                    .iter()
                    .map(|t| t.description.as_str())
                    .collect::<Vec<_>>(),
                jobs,
            )
            .map_err(|e| format!("Could not spawn explorer batch: {e}"))?;
        if delivery.is_some() {
            return Ok(ExplorerDelivery::Tickets(
                handles
                    .into_iter()
                    .zip(tasks)
                    .map(|(h, t)| ExplorerTicket {
                        id: h.id,
                        role: "explorer",
                        description: t.description.clone(),
                    })
                    .collect(),
            ));
        }
        let pending = handles
            .into_iter()
            .zip(receivers)
            .map(|(h, rx)| async move {
                let id = h.id.clone();
                let _cancel = h.cancel_on_drop();
                match h.wait().await {
                    Ok(_) => rx.await.unwrap_or_else(|_| {
                        ExplorerReport::aborted_with(&id, "report channel closed")
                    }),
                    Err(err) => ExplorerReport::aborted_with(&id, err.to_string()),
                }
            });
        Ok(ExplorerDelivery::Reports(
            futures_util::future::join_all(pending).await,
        ))
    }
}

fn build_explorer_report_from_outcome(
    origin: &'static str,
    child_session_id: &str,
    turns_limit: u32,
    outcome: AgentRunOutcome,
) -> (ExplorerReport, SubagentOutcomeLabel) {
    match outcome {
        AgentRunOutcome::Completed(result) => {
            let turns_used = count_assistant_turns(&result.new_messages);
            let text = extract_review_text(&result);
            let report = ExplorerReport {
                id: child_session_id.to_string(),
                aborted: text.trim().is_empty(),
                report: if text.trim().is_empty() {
                    format!("[{origin}] Explorer produced no findings (child={child_session_id})")
                } else {
                    text
                },
                turns_used,
                turns_limit,
                stop_reason: if turns_used >= turns_limit {
                    "max_turns".into()
                } else {
                    "completed".into()
                },
                child_session_id: child_session_id.to_string(),
            };
            let label = if report.aborted {
                SubagentOutcomeLabel::Failed
            } else {
                SubagentOutcomeLabel::Completed
            };
            (report, label)
        }
        AgentRunOutcome::Interrupted(result) => {
            let mut r = ExplorerReport::aborted_with(
                child_session_id,
                format!(
                    "[{origin}] explorer aborted/cancelled by parent (child={child_session_id})"
                ),
            );
            r.turns_used = count_assistant_turns(&result.new_messages);
            r.turns_limit = turns_limit;
            r.stop_reason = "parent_abort".into();
            r.child_session_id = child_session_id.to_string();
            (r, SubagentOutcomeLabel::Interrupted)
        }
        AgentRunOutcome::Failed(e) => {
            let mut r = ExplorerReport::aborted_with(
                child_session_id,
                format!("[{origin}] explorer sub-Agent failed: {e}"),
            );
            r.turns_limit = turns_limit;
            r.stop_reason = "llm_error".into();
            r.child_session_id = child_session_id.to_string();
            (r, SubagentOutcomeLabel::Failed)
        }
    }
}
