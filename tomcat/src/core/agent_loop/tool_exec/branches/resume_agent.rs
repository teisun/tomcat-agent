//! Resume is a parent-only capability, never inferred from a dispatch argument.
use super::super::ToolExecCtx;
use crate::core::{agent_loop::SubagentType, session::AgentMode};
use serde_json::Value;

pub(in super::super) async fn handle_resume_agent(
    ctx: &ToolExecCtx<'_>,
    args: &Value,
) -> Result<String, String> {
    let runtime = ctx
        .plan_runtime
        .ok_or("resume_agent needs a parent runtime")?;
    validate(ctx.subagent_type, runtime.mode(), args)?;
    runtime
        .workers
        .resume(runtime, args, ctx.tool_call_id)
        .await
        .map(|v| v.to_string())
}

fn validate(role: SubagentType, mode: AgentMode, args: &Value) -> Result<(), String> {
    if role != SubagentType::User {
        return Err("Only the main Agent can resume a Worker".into());
    }
    if mode == AgentMode::Plan {
        return Err("PLAN mode is read-only: cannot resume Workers".into());
    }
    if !args.as_object().is_some_and(|o| {
        o.len() == 2
            && ["id", "prompt"].iter().all(|k| {
                o.get(*k)
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
            })
    }) {
        return Err(
            "resume_agent takes exactly id (existing Worker) and prompt (non-empty instructions)"
                .into(),
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/resume_agent_test.rs"]
mod tests;
