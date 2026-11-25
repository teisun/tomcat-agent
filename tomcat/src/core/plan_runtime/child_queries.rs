use super::PlanRuntime;
use crate::core::{
    agent_registry::{rows::TaskState, AgentRegistry},
    session::{
        subagent_transcript::owned_child_path,
        transcript::{read_entries_tail, TranscriptEntry},
    },
};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};
pub(super) struct ChildQueries {
    registry: Arc<AgentRegistry>,
    root: PathBuf,
    parent: String,
}
impl PlanRuntime {
    pub(crate) fn bind_child_queries(
        &self,
        registry: Arc<AgentRegistry>,
        root: PathBuf,
        parent: String,
    ) {
        let _ = self.child_queries.set(ChildQueries {
            registry,
            root,
            parent,
        });
    }
    pub(crate) fn cleanup_finished_worker_branches(&self) {
        let Some(q) = self.child_queries.get() else {
            return;
        };
        for row in q.registry.child_rows(&q.parent) {
            if !row.state.active() {
                if let Some((w, _)) = row.workspace {
                    w.cleanup_merged_branch();
                }
            }
        }
    }

    pub(super) fn finished_worker_hint(&self, owner: &str) -> Option<String> {
        let q = self.child_queries.get()?;
        let row = q
            .registry
            .child_rows(&q.parent)
            .into_iter()
            .rev()
            .find(|row| {
                !row.state.active()
                    && row.role == "worker"
                    && row
                        .name
                        .as_ref()
                        .is_some_and(|n| n.to_lowercase() == owner.to_lowercase())
            })?;
        let (workspace, _) = row.workspace?;
        let merge = workspace.merge_state().unwrap_or("unknown");
        Some(format!(
            "{owner} ({}, {:?}), branch {}: {merge}. Retrieve its report with subagent_output.",
            row.id, row.state, workspace.branch
        ))
    }
    pub(crate) fn has_unsettled_children(&self) -> bool {
        self.child_queries
            .get()
            .is_some_and(|q| q.registry.has_children(&q.parent))
            || self.child_reports.has_open_batch()
            || self.child_reports.ready()
    }
    pub(crate) fn query_child(&self, tool: &str, args: &Value) -> Result<String, String> {
        let q = self
            .child_queries
            .get()
            .ok_or("subagent tracking is unavailable")?;
        let rows = q.registry.child_rows(&q.parent);
        if tool == "subagent_list" {
            let agents = rows
                .iter()
                .map(|r| {
                    let mut row = json!(r);
                    if let Some((w, slot)) = &r.workspace {
                        row["repo"] = json!(w.repo);
                        row["branch"] = json!(w.branch);
                        row["baseCommit"] = json!(w.base_commit);
                        row["worktreePath"] =
                            json!(w.worktree_path.is_dir().then_some(&w.worktree_path));
                        row["slot"] = json!(r.state.active().then_some(slot));
                        match w.merge_state() {
                            Ok(state) => row["merge"] = state.into(),
                            Err(err) => row["mergeError"] = err.into(),
                        }
                    }
                    row
                })
                .collect::<Vec<_>>();
            return Ok(json!({"agents":agents}).to_string());
        }
        let id = args["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("id is required")?;
        if tool == "subagent_stop" {
            let r = q.registry.stop_child(&q.parent, id)?;
            return Ok(
                json!({"stopping":r.state==TaskState::Stopping,"state":r.state}).to_string(),
            );
        }
        let row = rows.iter().find(|r| r.id == id);
        if let Some(r) = row {
            if r.state.active() || matches!(r.state, TaskState::Stopped | TaskState::Interrupted) {
                return Ok(json!({"id":id,"state":r.state,"activity":r.activity}).to_string());
            }
        }
        let path = owned_child_path(&q.root, &q.parent, id).map_err(|err| {
            if row.is_some() {
                "child transcript unavailable; the report cannot be retrieved".to_owned()
            } else {
                err
            }
        })?;
        let tail = read_entries_tail(&path, 1).map_err(|e| e.to_string())?;
        if let Some(TranscriptEntry::Custom(entry)) = tail.last() {
            if entry.extra["event"] == "subagent.finished" && entry.extra["row"]["id"] == id {
                let state = &entry.extra["row"]["state"];
                let mut result = json!({"id":id,"state":state});
                if matches!(state.as_str(), Some("completed" | "failed")) {
                    result["report"] = entry.extra["report"].clone();
                }
                return Ok(result.to_string());
            }
        }
        if row.is_some() {
            Err("child transcript unavailable; the report cannot be retrieved".into())
        } else {
            Ok(json!({"id":id,"state":"interrupted"}).to_string())
        }
    }
}
