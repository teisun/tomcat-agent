//! # Agent Loop 工具执行子模块
//!
//! 职责单一：把 `ToolCallInfo` 解析为具体 primitive 调用，返回 `(content, is_error)`。
//! 7 分支（read / write / edit / bash / list_dir /
//! 未知工具 / 参数解析失败）逐字搬自 `run.rs`，**不依赖 `AgentLoop`**——
//! 旧名 `execute_bash` **不**做运行时 fallback（与 read / write / edit 同口径）：
//! transcript 旧名由 `session::manager::context::warn_if_legacy_tool_name` 加载时
//! 一次性 `tracing::warn!`，新一轮 LLM 调用旧名走 `unknown` 分支。
//!
//! ## 命名切换（PR-RA / T2-P0-016 / T2-P0-017 PR-命名）
//!
//! 工具名 `read_file` / `write_file` / `edit_file` 已弃用，改为短名
//! `read` / `write` / `edit`（与 pi-mono / cc-fork 短名生态对齐）。
//! 运行时**无别名 / 无重定向**：调用旧名走 `unknown` 分支，等同拼错工具名。
//! transcript 中的旧名调用由 `session::manager::context` 在加载时统一
//! `tracing::warn!`，但**不**重写，老对话只是历史记录。
//! 只接 `&Arc<dyn PrimitiveExecutor>` + `&ToolCallInfo`，便于独立单测。
//!
//! ## 语义约定
//!
//! - **`edit`** 的"应用层拒绝"（`applied=false`）**不是错误**：`is_error` 保持
//!   `false`，返回文案以"编辑被拒绝"开头，与原语义严格一致。
//! - **`write`**（T2-P0-016 PR-C）的 **策略拒绝**（`Exists` / `NoPriorRead` /
//!   `Stale`）**是错误**：`is_error: true`，与 `Stale` 在 `edit` 中的处理一致，
//!   避免模型把策略拒绝当成功 tool 结果。primitive 内 `written=false` 已作为
//!   `AppError::Tool` 早退；本编排层不再产生 `written=false` 文本。
//! - 未知工具名、参数 JSON 解析失败 → `is_error = true`。
//! - `bash` 的失败通过 `PrimitiveExecutor::execute_bash` 的 `Result::Err` 传出
//!   （**trait 方法名**保留 `execute_bash`，与 `write_file` / `edit_file` 同形；
//!   仅 LLM 可见的工具名为短名 `bash`）；`exit_code != 0` 本身**不**置
//!   `is_error`（与原行为一致，保留给下游 LLM 自行判断）。
//!
//! ## `AGENT_PLUGIN_ID`
//!
//! Primitive 层需要一个 `plugin_id` 标签做 hostcall 审计；Agent Loop 直接执行
//! 的工具调用（与"插件上下文中触发的工具调用"相对）统一使用 `"__agent__"`
//! 字面值。本模块顶部常量化后，未来若需重命名只改一处，避免散落。

mod args;
mod branches;
mod edit_sim;
mod guard;
pub(super) mod media;

use std::sync::Arc;

use crate::core::connector::mcp::manager::McpToolView;
use crate::core::tools::primitive::{BashTaskRegistry, PrimitiveExecutor};
#[cfg(test)]
use crate::infra::error::AppError;
use crate::infra::event_bus::ScopedEventEmitter;
use crate::infra::events::ToolDisplay;
use tracing::warn;

use super::config_backend::{SharedConfigBackend, SharedPackageInstallBackend};
use super::types::{BackgroundCompletionRoutes, ToolCallInfo};
use guard::{
    is_code_reviewer_whitelisted_tool, is_verifier_whitelisted_tool,
    reviewer_allowed_tools_description, verifier_allowed_tools_description,
};

/// Agent Loop 直接触发的工具调用使用的固定 `plugin_id` 标签。
/// 与"插件上下文中触发的工具调用"区分，便于 hostcall 审计层分桶。
pub(super) const AGENT_PLUGIN_ID: &str = "__agent__";
pub(super) const NORMALIZED_TOOL_CALL_ARGUMENTS: &str = "{}";
const RAW_ARGUMENTS_PREVIEW_CHARS: usize = 120;

fn raw_arguments_preview(raw: &str) -> String {
    let raw_chars = raw.chars().count();
    let mut preview: String = raw.chars().take(RAW_ARGUMENTS_PREVIEW_CHARS).collect();
    if raw_chars > RAW_ARGUMENTS_PREVIEW_CHARS {
        preview.push_str("...");
    }
    serde_json::to_string(&preview).unwrap_or_else(|_| "\"<preview unavailable>\"".to_string())
}

pub(super) fn persisted_tool_call_arguments(tc: &ToolCallInfo) -> String {
    match serde_json::from_str::<serde_json::Value>(&tc.arguments) {
        Ok(_) => tc.arguments.clone(),
        Err(err) => {
            warn!(
                tool_call_id = %tc.id,
                tool_name = %tc.name,
                raw_arguments_len = tc.arguments.chars().count(),
                raw_arguments_preview = %raw_arguments_preview(&tc.arguments),
                error = %err,
                "invalid tool_call arguments detected; persisting normalized assistant tool_call arguments"
            );
            NORMALIZED_TOOL_CALL_ARGUMENTS.to_string()
        }
    }
}

fn argument_parse_failure_message(raw: &str, err: &serde_json::Error) -> String {
    format!(
        "Argument parse failed (persisted tool_call arguments were normalized to {}): {}\nRaw arguments preview (truncated): {}",
        NORMALIZED_TOOL_CALL_ARGUMENTS,
        err,
        raw_arguments_preview(raw),
    )
}

/// `tool_exec` 提供给 dispatcher 的完整结果：
/// - `model_text` 保持给 transcript / LLM
/// - `display` 只给观察层 UI 使用
pub(super) struct ToolExecOutcome {
    pub(super) model_text: String,
    pub(super) is_error: bool,
    pub(super) follow_up_parts: Vec<crate::core::llm::ChatMessageContentPart>,
    pub(super) display: Option<ToolDisplay>,
}

impl ToolExecOutcome {
    fn ok(model_text: impl Into<String>) -> Self {
        Self {
            model_text: model_text.into(),
            is_error: false,
            follow_up_parts: Vec::new(),
            display: None,
        }
    }

    pub(super) fn err(model_text: impl Into<String>) -> Self {
        Self {
            model_text: model_text.into(),
            is_error: true,
            follow_up_parts: Vec::new(),
            display: None,
        }
    }

    fn into_legacy_tuple(self) -> (String, bool, Vec<crate::core::llm::ChatMessageContentPart>) {
        (self.model_text, self.is_error, self.follow_up_parts)
    }
}

pub(super) const TASK_OUTPUT_TICK_MS: u64 = 500;

#[derive(Clone, Copy)]
pub(super) struct MessageQueues<'a> {
    pub follow_up: &'a parking_lot::Mutex<Vec<crate::core::llm::ChatMessage>>,
    pub steering: &'a parking_lot::Mutex<super::SteeringInbox>,
}
impl MessageQueues<'_> {
    pub(super) fn has_message(self) -> bool {
        !self.follow_up.lock().is_empty() || !self.steering.lock().is_empty()
    }
}

struct ToolExecCtx<'a> {
    messages: Option<MessageQueues<'a>>,
    primitive: &'a Arc<dyn PrimitiveExecutor>,
    session_id: &'a str,
    tool_call_id: &'a str,
    config_backend: &'a Option<SharedConfigBackend>,
    package_install_backend: &'a Option<SharedPackageInstallBackend>,
    bash_task_registry: &'a Option<Arc<BashTaskRegistry>>,
    read_file_state: Option<&'a Arc<crate::core::tools::pipeline::read_state::ReadFileState>>,
    openai_files_runtime: Option<&'a Arc<crate::core::llm::openai_files::OpenAiFilesRuntime>>,
    web_fetch_runtime: Option<&'a Arc<crate::core::tools::web_fetch::WebFetchRuntime>>,
    web_search_runtime: Option<&'a Arc<crate::core::tools::web_search::WebSearchRuntime>>,
    todos_runtime: Option<&'a Arc<crate::core::plan_runtime::todo_runtime::TodosRuntime>>,
    plan_runtime: Option<&'a Arc<crate::core::plan_runtime::PlanRuntime>>,
    skill_set: Option<&'a Arc<parking_lot::RwLock<crate::core::skill::SkillSet>>>,
    connector_tools: Option<&'a Arc<McpToolView>>,
    plugin_engine_config: Option<&'a crate::ext::PluginEngineConfig>,
    subagent_type: crate::core::agent_loop::types::SubagentType,
    review_target: Option<&'a std::path::Path>,
    expose_skills_to_reviewer: bool,
    cancel: &'a tokio_util::sync::CancellationToken,
    event_emitter: Option<&'a ScopedEventEmitter>,
    completion_routes: Option<&'a BackgroundCompletionRoutes>,
    file_baselines: Option<&'a Arc<crate::core::checkpoint::file_baselines::TurnFileBaselines>>,
}

impl ToolExecCtx<'_> {
    /// Check the resolved write target, including reviewer calls without a parent runtime.
    /// `creates_or_edits` is false for delete, which never gets the PLAN project-directory exceptions.
    fn enforce_write_path_policy(&self, path: &str, creates_or_edits: bool) -> Result<(), String> {
        use crate::core::agent_loop::types::SubagentType;
        use crate::core::plan_runtime::safety::{enforce_write_path_policy, SubagentKind};
        use crate::core::session::manager::AgentMode;

        let subagent = match self.subagent_type {
            SubagentType::User => SubagentKind::User,
            SubagentType::PlanReviewer => SubagentKind::PlanReviewer,
            SubagentType::CodeReviewer => SubagentKind::CodeReviewer,
            _ => SubagentKind::Other,
        };
        if self.plan_runtime.is_none()
            && matches!(subagent, SubagentKind::Other | SubagentKind::User)
        {
            return Ok(());
        }
        let project_root = self
            .plan_runtime
            .filter(|_| creates_or_edits && self.subagent_type == SubagentType::User)
            .and_then(|rt| rt.project_root());
        let executing = self
            .plan_runtime
            .and_then(|rt| rt.active_plan())
            .filter(|p| p.is_executing());
        enforce_write_path_policy(
            self.plan_runtime.map_or(AgentMode::Chat, |rt| rt.mode()),
            executing.as_ref().map(|p| p.path.as_path()),
            subagent,
            std::path::Path::new(path),
            project_root.as_deref(),
            self.review_target,
            creates_or_edits,
        )
        .map_err(|denied| denied.to_string())
    }
}

/// 执行单次 tool call 并返回兼容旧测试的 `(输出文本, is_error)`。
///
/// 自由函数设计（**不**接收 `&AgentLoop`）：调用方持有 `Arc<dyn PrimitiveExecutor>`
/// 即可直接调用；test 只需 mock `PrimitiveExecutor`，不必 mock 整个 AgentLoop。
///
/// `config_backend` 为可选注入：未注入时 `config_get` / `config_set` 命中后返回
/// 错误文案（参考 [`super::config_backend::ConfigBackend`] 的契约）。
#[cfg(test)]
pub(super) async fn execute_tool(
    primitive: &Arc<dyn PrimitiveExecutor>,
    config_backend: &Option<SharedConfigBackend>,
    bash_task_registry: &Option<Arc<BashTaskRegistry>>,
    read_file_state: Option<&Arc<crate::core::tools::pipeline::read_state::ReadFileState>>,
    tc: &ToolCallInfo,
) -> (String, bool, Vec<crate::core::llm::ChatMessageContentPart>) {
    execute_tool_with_openai_files(
        primitive,
        config_backend,
        bash_task_registry,
        read_file_state,
        None,
        None,
        None,
        tc,
    )
    .await
}

#[allow(dead_code, clippy::too_many_arguments)]
pub(super) async fn execute_tool_with_openai_files(
    primitive: &Arc<dyn PrimitiveExecutor>,
    config_backend: &Option<SharedConfigBackend>,
    bash_task_registry: &Option<Arc<BashTaskRegistry>>,
    read_file_state: Option<&Arc<crate::core::tools::pipeline::read_state::ReadFileState>>,
    openai_files_runtime: Option<&Arc<crate::core::llm::openai_files::OpenAiFilesRuntime>>,
    web_fetch_runtime: Option<&Arc<crate::core::tools::web_fetch::WebFetchRuntime>>,
    web_search_runtime: Option<&Arc<crate::core::tools::web_search::WebSearchRuntime>>,
    tc: &ToolCallInfo,
) -> (String, bool, Vec<crate::core::llm::ChatMessageContentPart>) {
    execute_tool_full(
        primitive,
        config_backend,
        bash_task_registry,
        read_file_state,
        openai_files_runtime,
        web_fetch_runtime,
        web_search_runtime,
        None,
        None,
        crate::core::agent_loop::types::SubagentType::User,
        &tokio_util::sync::CancellationToken::new(),
        tc,
        None,
        None,
    )
    .await
    .into_legacy_tuple()
}

/// 完整版工具执行器：在 `execute_tool_with_openai_files` 基础上额外接受
/// `plan_runtime` 与 `subagent_type`，用于：
/// - 分发依赖 PlanRuntime 的计划、模式切换及问答工具（B1）
/// - 在 `write` / `edit` / `hashline_edit` / `delete` 分支触发
///   [`crate::core::plan_runtime::safety::enforce_write_path_policy`]（B12）
///
/// `plan_runtime = None` 时这些工具不可用；reviewer 写入限制仍生效。
#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_tool_full(
    primitive: &Arc<dyn PrimitiveExecutor>,
    config_backend: &Option<SharedConfigBackend>,
    bash_task_registry: &Option<Arc<BashTaskRegistry>>,
    read_file_state: Option<&Arc<crate::core::tools::pipeline::read_state::ReadFileState>>,
    openai_files_runtime: Option<&Arc<crate::core::llm::openai_files::OpenAiFilesRuntime>>,
    web_fetch_runtime: Option<&Arc<crate::core::tools::web_fetch::WebFetchRuntime>>,
    web_search_runtime: Option<&Arc<crate::core::tools::web_search::WebSearchRuntime>>,
    plan_runtime: Option<&Arc<crate::core::plan_runtime::PlanRuntime>>,
    skill_set: Option<&Arc<parking_lot::RwLock<crate::core::skill::SkillSet>>>,
    subagent_type: crate::core::agent_loop::types::SubagentType,
    cancel: &tokio_util::sync::CancellationToken,
    tc: &ToolCallInfo,
    // P1（bash background monitor）：传 event_bus 给 task_output(block=true) 发倒计时
    // ToolExecutionUpdate；传 completion_routes 让 dispatcher 走 claim-on-entry 去重。
    // 二者均可为 None（向后兼容独立单测/未注入路径）。
    event_emitter: Option<&ScopedEventEmitter>,
    completion_routes: Option<&BackgroundCompletionRoutes>,
) -> ToolExecOutcome {
    execute_tool_full_with_policy(
        primitive,
        "__tool_exec_test_session__",
        config_backend,
        bash_task_registry,
        read_file_state,
        openai_files_runtime,
        web_fetch_runtime,
        web_search_runtime,
        None,
        plan_runtime,
        skill_set,
        subagent_type,
        false,
        cancel,
        tc,
        event_emitter,
        completion_routes,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_tool_full_with_policy(
    primitive: &Arc<dyn PrimitiveExecutor>,
    session_id: &str,
    config_backend: &Option<SharedConfigBackend>,
    bash_task_registry: &Option<Arc<BashTaskRegistry>>,
    read_file_state: Option<&Arc<crate::core::tools::pipeline::read_state::ReadFileState>>,
    openai_files_runtime: Option<&Arc<crate::core::llm::openai_files::OpenAiFilesRuntime>>,
    web_fetch_runtime: Option<&Arc<crate::core::tools::web_fetch::WebFetchRuntime>>,
    web_search_runtime: Option<&Arc<crate::core::tools::web_search::WebSearchRuntime>>,
    todos_runtime: Option<&Arc<crate::core::plan_runtime::todo_runtime::TodosRuntime>>,
    plan_runtime: Option<&Arc<crate::core::plan_runtime::PlanRuntime>>,
    skill_set: Option<&Arc<parking_lot::RwLock<crate::core::skill::SkillSet>>>,
    subagent_type: crate::core::agent_loop::types::SubagentType,
    expose_skills_to_reviewer: bool,
    cancel: &tokio_util::sync::CancellationToken,
    tc: &ToolCallInfo,
    event_emitter: Option<&ScopedEventEmitter>,
    completion_routes: Option<&BackgroundCompletionRoutes>,
) -> ToolExecOutcome {
    // Standalone callers do not have an AgentLoop's already-resolved definitions.
    if let Some(definitions) =
        crate::core::plan_runtime::child_tools::for_role(subagent_type, expose_skills_to_reviewer)
    {
        if let Some(reason) =
            crate::core::plan_runtime::child_tools::denial(subagent_type, &definitions, &tc.name)
        {
            return ToolExecOutcome::err(reason);
        }
    }
    execute_tool_full_with_policy_and_connectors(
        primitive,
        session_id,
        config_backend,
        &None,
        bash_task_registry,
        read_file_state,
        openai_files_runtime,
        web_fetch_runtime,
        web_search_runtime,
        todos_runtime,
        plan_runtime,
        skill_set,
        None,
        None,
        subagent_type,
        expose_skills_to_reviewer,
        cancel,
        tc,
        event_emitter,
        completion_routes,
        None,
        None,
        None,
    )
    .await
}

/// 与普通内置工具执行路径相同，但由聊天装配层额外注入连接器目录。保持这个
/// 显式入口可让旧的纯内置工具测试不必构造 MCP 运行时。
#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_tool_full_with_policy_and_connectors(
    primitive: &Arc<dyn PrimitiveExecutor>,
    session_id: &str,
    config_backend: &Option<SharedConfigBackend>,
    package_install_backend: &Option<SharedPackageInstallBackend>,
    bash_task_registry: &Option<Arc<BashTaskRegistry>>,
    read_file_state: Option<&Arc<crate::core::tools::pipeline::read_state::ReadFileState>>,
    openai_files_runtime: Option<&Arc<crate::core::llm::openai_files::OpenAiFilesRuntime>>,
    web_fetch_runtime: Option<&Arc<crate::core::tools::web_fetch::WebFetchRuntime>>,
    web_search_runtime: Option<&Arc<crate::core::tools::web_search::WebSearchRuntime>>,
    todos_runtime: Option<&Arc<crate::core::plan_runtime::todo_runtime::TodosRuntime>>,
    plan_runtime: Option<&Arc<crate::core::plan_runtime::PlanRuntime>>,
    skill_set: Option<&Arc<parking_lot::RwLock<crate::core::skill::SkillSet>>>,
    connector_tools: Option<&Arc<McpToolView>>,
    plugin_engine_config: Option<&crate::ext::PluginEngineConfig>,
    subagent_type: crate::core::agent_loop::types::SubagentType,
    expose_skills_to_reviewer: bool,
    cancel: &tokio_util::sync::CancellationToken,
    tc: &ToolCallInfo,
    event_emitter: Option<&ScopedEventEmitter>,
    completion_routes: Option<&BackgroundCompletionRoutes>,
    file_baselines: Option<&Arc<crate::core::checkpoint::file_baselines::TurnFileBaselines>>,
    messages: Option<MessageQueues<'_>>,
    review_target: Option<&std::path::Path>,
) -> ToolExecOutcome {
    let mut display = None;
    let ctx = ToolExecCtx {
        messages,
        review_target,
        primitive,
        session_id,
        tool_call_id: &tc.id,
        config_backend,
        package_install_backend,
        bash_task_registry,
        read_file_state,
        openai_files_runtime,
        web_fetch_runtime,
        web_search_runtime,
        todos_runtime,
        plan_runtime,
        skill_set,
        connector_tools,
        plugin_engine_config,
        subagent_type,
        expose_skills_to_reviewer,
        cancel,
        event_emitter,
        completion_routes,
        file_baselines,
    };
    let (model_text, is_error, follow_up_parts) =
        execute_tool_tuple_full(&ctx, tc, &mut display).await;

    ToolExecOutcome {
        display,
        model_text,
        is_error,
        follow_up_parts,
    }
}

/// Resolve once before file stamps, plan guards and baseline capture see the input.
/// Only filesystem tool fields are rewritten; command text and MCP arguments stay intact.
fn resolve_file_arguments(
    primitive: &dyn PrimitiveExecutor,
    name: &str,
    args: &mut serde_json::Value,
) {
    if !matches!(
        name,
        "read"
            | "write"
            | "edit"
            | "hashline_edit"
            | "delete"
            | "list_dir"
            | "search_files"
            | "create_plan"
            | "update_plan"
            | "start_plan"
    ) {
        return;
    }
    let resolve = |object: &mut serde_json::Value| {
        if let Some(path) = object
            .get("path")
            .and_then(|p| p.as_str())
            .filter(|p| !p.trim().is_empty())
        {
            object["path"] = primitive
                .resolve_path(path)
                .to_string_lossy()
                .into_owned()
                .into();
        }
    };
    resolve(args);
    if name == "read" || name == "edit" {
        let key = if name == "read" { "paths" } else { "files" };
        if let Some(files) = args.get_mut(key).and_then(|v| v.as_array_mut()) {
            for file in files {
                resolve(file);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_tool_tuple_full(
    ctx: &ToolExecCtx<'_>,
    tc: &ToolCallInfo,
    display_out: &mut Option<ToolDisplay>,
) -> (String, bool, Vec<crate::core::llm::ChatMessageContentPart>) {
    let mut args: serde_json::Value = match serde_json::from_str(&tc.arguments) {
        Ok(v) => v,
        Err(e) => {
            return (
                argument_parse_failure_message(&tc.arguments, &e),
                true,
                Vec::new(),
            )
        }
    };

    resolve_file_arguments(ctx.primitive.as_ref(), &tc.name, &mut args);

    // B3-guard：reviewer 子 Agent 不允许调 catalog 白名单外的任何工具（双保险——
    // catalog 已被 `resolve_internal_tools` 过滤过，这里再拦一道，防 dispatcher 直调或
    // catalog 漂移；与 reviewer.md §5.2 / §5.5 一致）。
    if ctx.subagent_type == crate::core::agent_loop::types::SubagentType::CodeReviewer
        && !is_code_reviewer_whitelisted_tool(tc.name.as_str(), ctx.expose_skills_to_reviewer)
    {
        return (
            format!("reviewer sub-Agent may not call `{}` (allowed: {}; create_plan nesting and write/dispatch_agent/checkpoint are forbidden)", tc.name, reviewer_allowed_tools_description(ctx.subagent_type, ctx.expose_skills_to_reviewer)),
            true,
            Vec::new(),
        );
    }
    if ctx.subagent_type == crate::core::agent_loop::types::SubagentType::Verifier
        && !is_verifier_whitelisted_tool(tc.name.as_str(), ctx.expose_skills_to_reviewer)
    {
        return (
            format!("verifier sub-Agent may not call `{}` (allowed: {}; create_plan/update_plan/todos/ask_question/edit/write/dispatch_agent/checkpoint are forbidden)", tc.name, verifier_allowed_tools_description(ctx.expose_skills_to_reviewer)),
            true,
            Vec::new(),
        );
    }

    if tc.name == "package_install" {
        if ctx.subagent_type != crate::core::agent_loop::types::SubagentType::User {
            return (
                "package_install is available only in the main session; read-only explorer/reviewer/verifier sub-Agents cannot install".to_string(),
                true,
                Vec::new(),
            );
        }
        if ctx
            .plan_runtime
            .is_some_and(|runtime| runtime.mode() == crate::core::session::manager::AgentMode::Plan)
        {
            return (
                "package_install is unavailable in Plan mode; exit Plan mode before installing resources".to_string(),
                true,
                Vec::new(),
            );
        }
    }

    // Todos belongs to this Agent, not to a possibly borrowed PlanRuntime.
    if tc.name == "todos" {
        let result = match ctx.todos_runtime {
            Some(runtime) => crate::core::tools::plan_tool::todos::TodosArgs::from_json(&args)
                .and_then(|args| crate::core::tools::plan_tool::todos::execute(runtime, args)),
            None => {
                return (
                    "todos is unavailable: this AgentLoop has no TodosRuntime".into(),
                    true,
                    Vec::new(),
                )
            }
        };
        return match result {
            Ok(value) => (value.to_string(), false, Vec::new()),
            Err(error) => (format!("todos failed: {error}"), true, Vec::new()),
        };
    }

    // B1：plan 工具分发（优先于 primitive，因为这些工具不走 primitive）。
    if matches!(
        tc.name.as_str(),
        "create_plan" | "start_plan" | "update_plan" | "mode_switch" | "ask_question"
    ) {
        return branches::dispatch_plan_tool(ctx, &tc.name, &args, display_out)
            .await
            .into_legacy_tuple();
    }

    // edit checks its parsed targets in the shared single/batch precheck, preserving
    // per-file failures. The remaining write tools each have one top-level target.
    if matches!(tc.name.as_str(), "write" | "hashline_edit" | "delete") {
        if let Some(path) = args
            .get("path")
            .and_then(|v| v.as_str())
            .filter(|p| !p.is_empty())
        {
            if let Err(denied) = ctx.enforce_write_path_policy(path, tc.name != "delete") {
                return (denied, true, Vec::new());
            }
        }
    }

    // read/MCP return media alongside text. The dispatcher owns each tool's Parts;
    // provider adapters choose native tool-result media or a request-only split carrier.
    let mut follow_up_parts: Vec<crate::core::llm::ChatMessageContentPart> = Vec::new();

    // v2 deferred connector tools may produce an MCP image block. They therefore return the
    // full outcome directly so media is extracted before the ordinary text-result path.
    match tc.name.as_str() {
        "tool_search" => {
            return branches::handle_tool_search(ctx, &args)
                .await
                .into_legacy_tuple()
        }
        "tool_describe" => {
            return branches::handle_tool_describe(ctx, &args)
                .await
                .into_legacy_tuple()
        }
        "tool_call" => {
            return branches::handle_tool_call(ctx, &args)
                .await
                .into_legacy_tuple()
        }
        "tool_run_code" => {
            return branches::handle_tool_run_code(ctx, &args)
                .await
                .into_legacy_tuple()
        }
        _ => {}
    }

    let out = match tc.name.as_str() {
        "read" => match branches::handle_read(ctx, &args, display_out).await {
            Ok((text, parts)) => {
                follow_up_parts = parts;
                Ok(text)
            }
            Err(err) => Err(err),
        },
        "write" => branches::handle_write(ctx, &args, display_out).await,
        "edit" => branches::handle_edit(ctx, &args, display_out).await,
        "bash" => branches::handle_bash(ctx, &args).await,
        "task_output" => branches::handle_task_output(ctx, tc, &args).await,
        "task_stop" => {
            branches::handle_task_stop(ctx.bash_task_registry, ctx.subagent_type, &args).await
        }
        "task_list" => branches::handle_task_list(ctx.bash_task_registry, ctx.subagent_type).await,
        "list_dir" => branches::handle_list_dir(ctx, &args).await,
        "load_skill" => branches::handle_load_skill(ctx, &args).await,
        "hashline_edit" => branches::handle_hashline_edit(ctx, &args, display_out).await,
        "search_files" => branches::handle_search_files(ctx, &args).await,
        "web_fetch" => branches::handle_web_fetch(ctx, &args).await,
        "web_search" => branches::handle_web_search(ctx, &args).await,
        "config_get" => branches::handle_config_get(ctx, &args).await,
        "config_set" => branches::handle_config_set(ctx, &args, display_out).await,
        "package_install" => branches::handle_package_install(ctx, &args).await,
        "dispatch_agent" => branches::handle_dispatch_agent(ctx, &args).await,
        "resume_agent" => branches::handle_resume_agent(ctx, &args).await,
        name @ ("subagent_list" | "subagent_stop" | "subagent_output")
            if ctx.subagent_type.is_root() =>
        {
            ctx.plan_runtime
                .ok_or_else(|| "subagent tracking unavailable".to_owned())
                .and_then(|rt| rt.query_child(name, &args))
        }
        other => Err(format!("Unknown tool: {other}")),
    };

    match out {
        Ok(s) => (s, false, follow_up_parts),
        Err(s) => (s, true, Vec::new()),
    }
}

#[cfg(test)]
mod tests;
