//! Plan 模式 LLM 工具实现（plan-runtime.md §5.3 / P2 PR-PLB）。
//!
//! 工具表（与 [`crate::core::tools::contract::catalog::BUILTIN_TOOL_CATALOG`] 中
//! `plan_only` 条目一一对应）：
//!
//! | 工具 | 可见模式 | 写入对象 | 说人话 |
//! |------|----------|----------|--------|
//! | [`create_plan`] | Planning | 在指定位置或默认目录创建 `*.plan.md` | 第一稿计划 |
//! | `mode_switch` | 主会话 | Chat / Plan | 应用户明确要求切换模式，不开工 |
//! | [`start_plan`] | 任何模式（PLAN 先确认） | 复用 build_plan 开工并绑定会话 | 开始/恢复执行 |
//! | [`update_plan`] | 任何模式 | 增量改 PlanFile.frontmatter.todos[] | 推进/编辑 |
//! | [`todos`] | 任何模式 | **仅** session TodoFile（与 PlanFile 无关；推进 plan 用 `update_plan`） | 我的待办 |
//! | `ask_question` | 任何模式（含 EXEC） | 透传 UI | 结构化提问 |
//!
//! 每个函数都接 `&PlanRuntime + serde_json::Value (args) -> Result<serde_json::Value, ToolError>`，
//! 调用方（`tool_exec.rs` 在 P6 接入）负责把 OpenAI tool_call 参数透传。

pub mod ask_question;
pub mod create_plan;
pub(crate) mod mode_switch;
pub(crate) mod shared_todo_ops;
pub mod start_plan;
pub mod todos;
pub mod update_plan;

#[cfg(test)]
mod tests;

pub use create_plan::CreatePlanArgs;
pub use todos::TodosArgs;
pub use update_plan::UpdatePlanArgs;

/// Validate explicit file arguments before authorization or lock creation. Native dispatch
/// already resolved relative paths against the session, but not symlinks or missing parents.
fn parse_plan_file(input: &str) -> Result<std::path::PathBuf, ToolError> {
    use crate::core::plan_runtime::safety::has_plan_filename;
    use std::path::{Component, Path};

    let path = Path::new(input.trim_start_matches('~'));
    if input.contains("://") || !input.ends_with(".plan.md") || !has_plan_filename(path) {
        return Err(ToolError::BadArgs(
            "Expected a local <name>.plan.md file".into(),
        ));
    }
    // normalize_path can erase `..` when the file already exists.
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(ToolError::BadArgs("Parent traversal in plan path".into()));
    }
    let expanded = crate::infra::platform::normalize_path(input)
        .map_err(|e| ToolError::BadArgs(e.to_string()))?;
    let target = crate::core::permission::gate::canonicalize_with_existing_ancestor(&expanded);
    if !has_plan_filename(&target) {
        return Err(ToolError::BadArgs(
            "Resolved target must be a .plan.md file".into(),
        ));
    }
    Ok(target)
}

pub(crate) fn resolve_plan_target(
    runtime: &crate::core::plan_runtime::PlanRuntime,
    id: Option<&str>,
    path: Option<&str>,
) -> Result<std::path::PathBuf, ToolError> {
    if let Some(id) = id {
        return runtime.resolved_plan_path(id).map_err(ToolError::BadArgs);
    }
    if let Some(path) = path {
        return parse_plan_file(path);
    }
    runtime
        .active_plan_path()
        .ok_or_else(|| ToolError::BadArgs("No active plan. Specify plan_id or path.".into()))
}

/// 所有 plan 工具的统一错误。可序列化到 ToolResult.content。
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("{message}", message = crate::infra::i18n::tr("planTool.rejected", &[("mode", .mode), ("tool", .tool), ("guidance", .guidance)]))]
    RejectedInMode {
        tool: &'static str,
        mode: String,
        guidance: String,
    },
    #[error("Invalid arguments: {0}")]
    BadArgs(String),
    #[error("Plan file error: {0}")]
    PlanFile(#[from] crate::core::plan_runtime::file_store::PlanError),
    #[error("Operation error: {0}")]
    Op(#[from] crate::core::plan_runtime::ops::OpError),
    #[error("Cross-session edit denied: {0}")]
    CrossSessionDenied(String),
    #[error("{0}")]
    NotAuthorized(String),
    #[error("Internal error: {0}")]
    Internal(String),
}

impl From<crate::infra::error::AppError> for ToolError {
    fn from(error: crate::infra::error::AppError) -> Self {
        Self::Internal(error.to_string())
    }
}

impl ToolError {
    /// 序列化为 ToolResult.content；带 `is_error: true` 标识由 tool_exec 决定。
    pub fn to_tool_content(&self) -> String {
        serde_json::json!({
            "error": self.to_string(),
            "kind": match self {
                ToolError::RejectedInMode { .. } => "rejected_in_mode",
                ToolError::BadArgs(_) => "bad_args",
                ToolError::PlanFile(_) => "plan_file",
                ToolError::Op(_) => "op",
                ToolError::CrossSessionDenied(_) => "cross_session_denied",
                ToolError::NotAuthorized(_) => "not_authorized",
                ToolError::Internal(_) => "internal",
            }
        })
        .to_string()
    }
}
