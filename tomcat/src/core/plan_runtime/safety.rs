//! `plan_id` 安全校验（plan §P0.5 / §8 D-? 路径穿越防御）+ 写工具路径策略守卫（B12 / 2026-05）。
//!
//! 主会话在 Plan 中可创建、编辑获权的 *.plan.md；删除仍限默认目录的 Markdown。
//! 评审只能编辑指定计划，执行中的绑定文件只许通过 update_plan 推进。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::PlanRuntimeError;
use crate::core::session::AgentMode;

/// 校验 `plan_id` 仅含 `a-z 0-9 _ -` 字符，且不为空。
///
/// 失败：
/// - 空串 → `UnsafePlanId("empty")`
/// - 含 `/`、`\\`、`..`、控制字符或空白 → `UnsafePlanId("forbidden char(s)")`
/// - 含其它非 ASCII 字符 → `UnsafePlanId("non-ascii")`
///
/// 目的：`~/.tomcat/plans/<plan_id>.plan.md` 必须落在 `plans/` 子树内，**不**允许 `../etc/passwd` /
/// `subdir/secret` / 控制字符 / 大写盘符等导致路径穿越或 Windows 大小写歧义。
pub fn assert_plan_id_safe(plan_id: &str) -> Result<(), PlanRuntimeError> {
    if plan_id.is_empty() {
        return Err(PlanRuntimeError::UnsafePlanId("empty".into()));
    }
    // 显式拒：路径分隔 / 父引用 / 控制字符 / 空白
    for ch in plan_id.chars() {
        if ch == '/' || ch == '\\' || ch.is_control() || ch.is_whitespace() {
            return Err(PlanRuntimeError::UnsafePlanId(format!(
                "forbidden char {ch:?}"
            )));
        }
    }
    if plan_id.contains("..") {
        return Err(PlanRuntimeError::UnsafePlanId("contains ..".into()));
    }
    if !plan_id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        return Err(PlanRuntimeError::UnsafePlanId(format!(
            "non-[a-z0-9_-] chars in {plan_id:?}"
        )));
    }
    Ok(())
}

/// 在 plan_id 落盘前调用的「最后一道防线」：与 `assert_plan_id_safe` 等价，但语义化命名以便
/// 在 `file_store::write_plan` 等位置形成自文档化的 grep 锚点。
pub fn assert_plan_id_safe_for_disk(plan_id: &str) -> Result<(), PlanRuntimeError> {
    assert_plan_id_safe(plan_id)
}

pub(crate) fn has_plan_filename(path: &Path) -> bool {
    path.file_name()
        .and_then(OsStr::to_str)
        .and_then(|name| name.strip_suffix(".plan.md"))
        .is_some_and(|stem| !stem.is_empty())
}

// ─── B12：写路径策略守卫 ────────────────────────────────────────────────────────

/// 写工具路径策略拒绝原因（[`enforce_write_path_policy`] 返回 Err 时携带）。
#[derive(Debug, thiserror::Error)]
pub enum WritePathDenied {
    #[error("In PLAN mode, create/edit only *.plan.md or project .agents/scripts/ and .agents/other/ files; deletion is limited to Markdown in ~/.tomcat/plans/. Target {target:?} is not allowed")]
    PlanModeOnlyPlanFiles { target: PathBuf },
    #[error("While a plan is executing, its file is read-only; use update_plan to advance tasks. Target {target:?}")]
    ExecutingPlanFilesReadOnly { target: PathBuf },
    #[error("A plan reviewer may only edit its assigned plan; use update_plan for todos")]
    ReviewerOnlyPlanFiles,
    #[error("The code reviewer is a strictly read-only sub-Agent; write/edit/delete tools are forbidden")]
    CodeReviewerReadOnly,
    #[error("Could not resolve ~/.tomcat/plans/ directory: {0}")]
    PlansDirUnavailable(String),
}

/// 当前调用方是否为 reviewer 子 Agent；用于 [`enforce_write_path_policy`] 的额外段守卫。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentKind {
    User,
    Other,
    /// plan reviewer subagent（`SubagentType::PlanReviewer`）
    PlanReviewer,
    /// code reviewer subagent（`SubagentType::CodeReviewer`）
    CodeReviewer,
}

/// 在 `tool_exec` 的 `write` / `edit` / `hashline_edit` / `delete` 分支首行调用。
///
/// 失败返回 `WritePathDenied`；调用方应转成 `ToolError`，给 LLM 明确提示。
///
/// 这里只做**路径维度**的拒绝；reviewer 的 frontmatter raw-edit 守卫由 edit 分支再做
/// diff 检查（因为它需要新旧两份内容，无法在路径层判断）。
///
/// `project_root`: the explicit project root for PLAN-mode project file exceptions
/// (main session, create/edit only); `None` disables them.
pub fn enforce_write_path_policy(
    mode: AgentMode,
    executing_path: Option<&Path>,
    subagent: SubagentKind,
    target_path: &Path,
    project_root: Option<&Path>,
    review_target: Option<&Path>,
    creates_or_edits: bool,
) -> Result<(), WritePathDenied> {
    use crate::core::permission::gate::canonicalize_with_existing_ancestor as resolve;
    if subagent == SubagentKind::CodeReviewer {
        return Err(WritePathDenied::CodeReviewerReadOnly);
    }
    if mode == AgentMode::Chat && executing_path.is_none() && subagent != SubagentKind::PlanReviewer
    {
        return Ok(());
    }
    let normalized = target_path
        .to_str()
        .and_then(|s| crate::infra::platform::normalize_path(s).ok())
        .unwrap_or_else(|| target_path.to_path_buf());
    let target = resolve(&normalized);
    if executing_path.is_some_and(|path| path == target || resolve(path) == target) {
        return Err(WritePathDenied::ExecutingPlanFilesReadOnly { target });
    }
    if mode == AgentMode::Chat && subagent != SubagentKind::PlanReviewer {
        return Ok(());
    }
    let safe = !target_path
        .components()
        .any(|c| c == std::path::Component::ParentDir)
        && !normalized
            .ancestors()
            .any(|p| p.is_symlink() && !p.exists());
    let plan_file = safe && has_plan_filename(target_path) && has_plan_filename(&target);
    if subagent == SubagentKind::PlanReviewer {
        return if creates_or_edits && plan_file && review_target == Some(target.as_path()) {
            Ok(())
        } else {
            Err(WritePathDenied::ReviewerOnlyPlanFiles)
        };
    }
    let allowed = if creates_or_edits {
        plan_file || (safe && project_root.is_some_and(|root| is_in_plan_work_dir(root, &target)))
    } else {
        let plans = super::file_store::plans_dir()
            .map_err(|e| WritePathDenied::PlansDirUnavailable(e.to_string()))?;
        safe && target.starts_with(resolve(&plans)) && target.extension() == Some(OsStr::new("md"))
    };
    if subagent == SubagentKind::User && allowed {
        Ok(())
    } else {
        Err(WritePathDenied::PlanModeOnlyPlanFiles { target })
    }
}

/// Match descendants of the project's two PLAN work directories by resolved path.
/// An unresolved tail is allowed for new files, but must not contain `..` or dangling links.
fn is_in_plan_work_dir(project_root: &Path, target: &Path) -> bool {
    use crate::core::permission::gate::canonicalize_with_existing_ancestor;
    if !target.is_absolute() {
        return false;
    }
    let Ok(root) = crate::infra::platform::canonicalize(project_root) else {
        return false;
    };
    let agents = root.join(".agents");
    ["scripts", "other"].iter().any(|name| {
        let dir = agents.join(name);
        target != dir
            && target.starts_with(&dir)
            && canonicalize_with_existing_ancestor(&dir) == dir
    })
}

/// reviewer 在 plan 文件上做 `edit` 时的「frontmatter 不可 raw 改」守卫。
///
/// 在 `tool_exec` 的 `edit` 分支被调用：传入原文 + 模拟应用 edits 后的新文，
/// 返回 `Err` 表示 frontmatter 有变化。正文其余部分全部允许。
pub fn reviewer_body_diff_guard(old: &str, new: &str) -> Result<(), ReviewDiffDenied> {
    let (old, new) = (old.replace("\r\n", "\n"), new.replace("\r\n", "\n"));
    if extract_frontmatter(&old) != extract_frontmatter(&new) {
        return Err(ReviewDiffDenied::FrontmatterTouched);
    }
    Ok(())
}

/// reviewer 段守卫拒绝原因。
#[derive(Debug, thiserror::Error)]
pub enum ReviewDiffDenied {
    #[error("A reviewer cannot raw-edit plan frontmatter; use update_plan for structured fields")]
    FrontmatterTouched,
}

fn extract_frontmatter(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---\n") else {
        return "";
    };
    let Some(end) = rest.find("\n---\n") else {
        return "";
    };
    &text[..end + 5]
}
