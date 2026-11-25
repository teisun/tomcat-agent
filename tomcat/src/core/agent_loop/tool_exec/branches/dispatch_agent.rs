//! Explorer batches retain synchronous delivery by default; Workers always return tickets.
use super::super::ToolExecCtx;
use crate::core::plan_runtime::explorer::{render_reports, ExplorerDelivery, ExplorerTask};

pub(in super::super) async fn handle_dispatch_agent(
    ctx: &ToolExecCtx<'_>,
    args: &serde_json::Value,
) -> Result<String, String> {
    let runtime = ctx
        .plan_runtime
        .ok_or("dispatch_agent unavailable without a parent runtime")?;
    if args["tasks"]
        .as_array()
        .is_some_and(|tasks| tasks.iter().any(|t| t.get("id").is_some()))
    {
        return Err("dispatch_agent only starts new children. Omit id; use resume_agent to continue an existing Worker.".into());
    }
    if args["tasks"]
        .as_array()
        .is_some_and(|items| items.iter().any(|v| v["type"] == "worker"))
    {
        if ctx.subagent_type != crate::core::agent_loop::SubagentType::User {
            return Err("only the main Agent dispatches Workers".into());
        }
        if runtime.mode() == crate::core::session::AgentMode::Plan {
            return Err("PLAN mode is read-only: use Explorer rather than Worker".into());
        }
        let items = args["tasks"].as_array().expect("validated array");
        if args
            .get("run_in_background")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err("run_in_background must be boolean".into());
        }
        // Don't start half of a malformed mixed-role request, then ask the caller to retry it.
        if items.iter().any(|item| item["type"] != "worker") {
            return Err("use separate batches for Explorer investigations and Worker jobs".into());
        }
        if items.len() > crate::core::agent_registry::MAX_CHILDREN_PER_AGENT as usize {
            return Err("too many dispatch tasks".into());
        }
        let mut results = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let result = runtime
                .workers
                .dispatch(runtime, item, ctx.tool_call_id)
                .await;
            results.push(
                result.unwrap_or_else(|error| serde_json::json!({"index":index,"error":error})),
            );
        }
        return Ok(serde_json::Value::Array(results).to_string());
    }
    let (tasks, background) = parse_tasks(args)?;
    match runtime
        .dispatch_tool_batch(&tasks, background, Some(ctx.tool_call_id))
        .await?
    {
        ExplorerDelivery::Reports(reports) => Ok(render_reports(&reports)),
        ExplorerDelivery::Tickets(tickets) => {
            serde_json::to_string(&tickets).map_err(|e| e.to_string())
        }
    }
}

fn parse_tasks(args: &serde_json::Value) -> Result<(Vec<ExplorerTask>, bool), String> {
    let raw = args["tasks"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or("tasks must be a non-empty array")?;
    let background = args
        .get("run_in_background")
        .map(|v| v.as_bool().ok_or("run_in_background must be boolean"))
        .transpose()?
        .unwrap_or(false);
    let mut tasks = Vec::with_capacity(raw.len());
    for (i, item) in raw.iter().enumerate() {
        if item["type"] != "explorer" {
            return Err(format!("tasks[{i}].type must be explorer"));
        }
        if !item["repo"].is_null() || !item["name"].is_null() {
            return Err(format!("tasks[{i}]: repo and name are Worker-only fields"));
        }
        if item.get("id").is_some() {
            return Err(format!(
                "tasks[{i}]: only Workers can resume; omit id for an Explorer investigation"
            ));
        }
        let field = |key: &str| {
            item[key]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("tasks[{i}] needs a non-empty {key}"))
        };
        let description = field("description")?;
        if description.chars().any(char::is_control) || description.chars().count() > 120 {
            return Err(format!(
                "tasks[{i}].description must be a single line of at most 120 characters"
            ));
        }
        tasks.push(ExplorerTask {
            description: description.into(),
            prompt: field("prompt")?.into(),
        });
    }
    Ok((tasks, background))
}

#[cfg(test)]
#[path = "tests/dispatch_agent_test.rs"]
mod tests;
