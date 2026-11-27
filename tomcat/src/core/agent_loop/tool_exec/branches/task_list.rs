use std::sync::Arc;

use crate::core::agent_loop::types::SubagentType;
use crate::core::tools::primitive::{BashTaskInfo, BashTaskRegistry, BashTaskStatus};

pub(in super::super) async fn handle_task_list(
    registry: &Option<Arc<BashTaskRegistry>>,
    subagent_type: SubagentType,
) -> Result<String, String> {
    let Some(registry) = registry.as_ref() else {
        return Err(super::background_unavailable::bash_background_unavailable(
            "task_list",
            subagent_type,
        ));
    };
    Ok(compact_list(registry.list()).to_string())
}

fn compact_list(infos: Vec<BashTaskInfo>) -> serde_json::Value {
    let (mut tasks, mut finished): (Vec<_>, Vec<_>) = infos.into_iter().partition(|i| {
        matches!(
            i.status,
            BashTaskStatus::Running | BashTaskStatus::DrainingOutput
        )
    });
    finished.sort_by_key(|i| std::cmp::Reverse(i.finished_at));
    let omitted = finished.len().saturating_sub(10);
    for mut info in finished.into_iter().take(10) {
        if let Some((at, _)) = info.command.char_indices().nth(200) {
            info.command.truncate(at);
        }
        tasks.push(info);
    }
    serde_json::json!({"tasks":tasks,"omittedFinished":omitted})
}

#[tokio::test]
async fn task_list_keeps_active_and_last_ten_by_finish_not_start() {
    let dir = tempfile::tempdir().unwrap();
    let reg = BashTaskRegistry::new(dir.path().to_owned());
    let t = reg.spawn("echo done".into(), None).await.unwrap();
    reg.wait_for_finish(&t.task_id).await.unwrap();
    let sample = reg.get_info(&t.task_id).unwrap();
    let now = std::time::Instant::now();
    let mut rows: Vec<_> = (0..180)
        .map(|i| {
            let mut row = sample.clone();
            row.task_id = i.to_string();
            row.started_at_unix_ms = i.into();
            row.finished_at = Some(now + std::time::Duration::from_millis(180 - i));
            row.command = "数".repeat(215);
            row
        })
        .collect();
    let mut active = sample;
    active.status = BashTaskStatus::DrainingOutput;
    active.finished_at = None;
    rows.push(active);
    let result = compact_list(rows);
    assert_eq!(result["omittedFinished"], 170);
    let tasks = result["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 11);
    assert_eq!(tasks[0]["taskId"], t.task_id);
    assert_eq!(tasks[1]["taskId"], "0");
    assert_eq!(tasks[10]["taskId"], "9");
    assert_eq!(tasks[1]["command"].as_str().unwrap().chars().count(), 200);
}
