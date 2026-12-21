use crate::core::plan_runtime::{AskQuestionTermination, PlanRuntime};
use crate::core::tools::plan_tool::{self as plan_tools, ToolError};
use crate::infra::events::ToolDisplay;
use std::path::PathBuf;

use super::super::{ToolExecCtx, ToolExecOutcome, AGENT_PLUGIN_ID};

pub(in super::super) async fn dispatch_plan_tool(
    ctx: &ToolExecCtx<'_>,
    name: &str,
    args: &serde_json::Value,
    display_out: &mut Option<ToolDisplay>,
) -> ToolExecOutcome {
    let Some(rt) = ctx.plan_runtime else {
        return ToolExecOutcome::err(format!("Plan tool `{name}` is unavailable: this AgentLoop has no PlanRuntime (reviewer sub-Agent or isolated test path)"));
    };
    if name == "create_plan" && ctx.subagent_type.is_reviewer() {
        return ToolExecOutcome::err(
            "reviewer sub-Agent may not call `create_plan` (no nesting; reviewer.md §5.2 / §5.5)"
                .to_string(),
        );
    }

    let result = run_plan_tool(ctx, rt, name, args).await;

    match result {
        Ok(v) => {
            *display_out = match name {
                "create_plan" | "start_plan" | "update_plan" => v
                    .get("path")
                    .and_then(|value| value.as_str())
                    .map(|plan| ToolDisplay::Plan {
                        plan: plan.to_string(),
                    }),
                _ => None,
            };
            ToolExecOutcome::ok(v.to_string())
        }
        Err(e) => ToolExecOutcome::err(format!("{name} failed: {e}")),
    }
}

async fn authorize(ctx: &ToolExecCtx<'_>, target: PathBuf) -> Result<PathBuf, ToolError> {
    let path = target.to_string_lossy();
    tokio::select! {
        biased;
        _ = ctx.cancel.cancelled() => Err(ToolError::NotAuthorized("cancelled before writing".into())),
        result = ctx.primitive.authorize_write_path(&path, AGENT_PLUGIN_ID) => {
            result.map_err(|error| match error {
                crate::infra::error::AppError::Permission(_) => ToolError::NotAuthorized(error.to_string()),
                _ => error.into(),
            })
        }
    }
}

async fn run_plan_tool(
    ctx: &ToolExecCtx<'_>,
    rt: &PlanRuntime,
    name: &str,
    args: &serde_json::Value,
) -> Result<serde_json::Value, ToolError> {
    let call = Some(ctx.tool_call_id);
    match name {
        "mode_switch" => {
            if ctx.subagent_type != crate::core::agent_loop::SubagentType::User {
                return Err(ToolError::BadArgs(
                    "mode_switch is only available in the main session".into(),
                ));
            }
            with_cancel(ctx, |stop| {
                plan_tools::mode_switch::execute(rt, args, stop, call)
            })
            .await
        }
        "create_plan" => {
            let (plan, target) =
                plan_tools::create_plan::prepare(rt, plan_tools::CreatePlanArgs::from_json(args)?)?;
            ctx.enforce_write_path_policy(&target.to_string_lossy(), true)
                .map_err(ToolError::BadArgs)?;
            let path = authorize(ctx, target).await?;
            with_cancel(ctx, |stop| {
                plan_tools::create_plan::execute_at_path(rt, plan, path, true, stop, call)
            })
            .await
        }
        "start_plan" => {
            let args = serde_json::from_value(args.clone())
                .map_err(|e| ToolError::BadArgs(e.to_string()))?;
            let target = plan_tools::start_plan::resolve_target_plan_path(rt, &args)?;
            let path = authorize(ctx, target).await?;
            let unfinished = ctx
                .todos_runtime
                .is_some_and(|runtime| runtime.has_unfinished());
            with_cancel(ctx, |stop| {
                plan_tools::start_plan::execute_at_path(rt, path, stop, call, unfinished)
            })
            .await
        }
        "update_plan" => {
            let args = plan_tools::UpdatePlanArgs::from_json(args)?;
            let target =
                plan_tools::resolve_plan_target(rt, args.plan_id.as_deref(), args.path.as_deref())?;
            if ctx.subagent_type == crate::core::agent_loop::SubagentType::PlanReviewer {
                ctx.enforce_write_path_policy(&target.to_string_lossy(), true)
                    .map_err(ToolError::BadArgs)?;
            }
            let path = authorize(ctx, target).await?;
            plan_tools::update_plan::execute_at_path(rt, args, path).await
        }
        "ask_question" => {
            let panel = rt.ask_question_panel().ok_or_else(|| ToolError::Internal(
                "ask_question is not available in this session; write your question in the reply and end the turn.".into(),
            ))?;
            with_cancel(ctx, |stop| {
                plan_tools::ask_question::execute_for_tool(rt, panel.as_ref(), args, stop, call)
            })
            .await
        }
        _ => unreachable!("dispatch_plan_tool called with unknown name {name}"),
    }
}

/// Keep polling after interruption: creation may already have committed its file.
async fn with_cancel<F: std::future::Future>(
    ctx: &ToolExecCtx<'_>,
    run: impl FnOnce(AskQuestionTermination) -> F,
) -> F::Output {
    let stop = AskQuestionTermination::default();
    let task = run(stop.clone());
    tokio::pin!(task);
    tokio::select! {
        biased;
        _ = ctx.cancel.cancelled() => {
            stop.interrupt();
            task.await
        }
        result = &mut task => result,
    }
}
