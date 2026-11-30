//! Parent-facing projection. A running row lives on its own handle; only the
//! final row moves to the parent. Reports are never retained by this registry.
use super::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    Running,
    Stopping,
    Completed,
    Failed,
    Stopped,
    Interrupted,
}
impl TaskState {
    pub fn active(self) -> bool {
        matches!(self, Self::Running | Self::Stopping)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChildRow {
    pub id: String,
    #[serde(rename = "type")]
    pub role: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<String>,
    // Private runtime facts. Never serialize repo paths to the task dock.
    #[serde(skip)]
    pub(crate) workspace: Option<(
        crate::core::plan_runtime::worker_workspace::WorkerWorkspace,
        String,
    )>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    pub state: TaskState,
    pub activity: String,
    pub started_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    pub revision: u64,
}
impl ChildRow {
    pub(super) fn new(
        id: &str,
        role: SubagentType,
        description: &str,
        tool_call_id: Option<&str>,
    ) -> Self {
        Self {
            id: id.into(),
            role: role.as_str().into(),
            description: description.into(),
            name: None,
            workspace: None,
            model: None,
            thinking_level: None,
            tool_call_id: tool_call_id.map(str::to_owned),
            state: TaskState::Running,
            activity: String::new(),
            started_at: chrono::Utc::now().timestamp_millis(),
            ended_at: None,
            revision: 1,
        }
    }
    pub fn wire(&self) -> serde_json::Value {
        let mut row = serde_json::to_value(self).expect("serializable child row");
        row["kind"] = "subagent".into();
        row
    }
}
impl AgentRegistry {
    pub fn child_rows(&self, parent: &str) -> Vec<ChildRow> {
        let handles = self.handles.read();
        let Some(root) = handles.get(parent) else {
            return vec![];
        };
        let mut rows = root.finished.lock().clone();
        rows.extend(
            root.children
                .lock()
                .iter()
                .filter_map(|id| handles.get(id)?.row.lock().clone()),
        );
        rows.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));
        rows
    }
    pub fn stop_child(&self, parent: &str, id: &str) -> Result<ChildRow, String> {
        let handles = self.handles.read();
        let root = handles.get(parent).ok_or("unknown_child")?;
        let Some(child) = handles
            .get(id)
            .filter(|c| c.parent_session_id.as_deref() == Some(parent))
        else {
            return root
                .finished
                .lock()
                .iter()
                .find(|r| r.id == id)
                .cloned()
                .ok_or_else(|| "unknown_child".into());
        };
        let mut slot = child.row.lock();
        let r = slot.as_mut().ok_or("unknown_child")?;
        let changed = r.state == TaskState::Running;
        if changed {
            r.state = TaskState::Stopping;
            r.activity.clear();
            r.revision += 1;
            child.cancel();
        }
        let row = r.clone();
        drop(slot);
        drop(handles);
        if changed {
            self.emit_row(parent, &row);
        }
        Ok(row)
    }
    pub(crate) fn record_worker_workspace(
        &self,
        parent: &str,
        id: &str,
        name: &str,
        workspace: crate::core::plan_runtime::worker_workspace::WorkerWorkspace,
        number: String,
    ) {
        let row = {
            let handles = self.handles.read();
            let Some(child) = handles.get(id).filter(|c| {
                c.subagent_type == SubagentType::Worker
                    && c.parent_session_id.as_deref() == Some(parent)
            }) else {
                return;
            };
            let mut slot = child.row.lock();
            let Some(r) = slot.as_mut() else {
                return;
            };
            r.name = Some(name.into());
            r.workspace = Some((workspace, number));
            r.revision += 1;
            r.clone()
        };
        self.emit_row(parent, &row);
    }
    pub(crate) fn record_model(&self, parent: &str, id: &str, model: &str, level: Option<String>) {
        self.update_running_row(parent, id, |r| {
            r.model = Some(model.into());
            r.thinking_level = level;
            true
        });
    }
    pub(crate) fn record_activity(&self, parent: &str, id: &str, activity: &str) {
        self.update_running_row(parent, id, |r| {
            if r.activity == activity {
                return false;
            }
            r.activity = activity.into();
            true
        });
    }
    fn update_running_row(
        &self,
        parent: &str,
        id: &str,
        update: impl FnOnce(&mut ChildRow) -> bool,
    ) {
        let handles = self.handles.read();
        let Some(child) = handles
            .get(id)
            .filter(|c| c.parent_session_id.as_deref() == Some(parent))
        else {
            return;
        };
        let mut slot = child.row.lock();
        let Some(r) = slot.as_mut() else { return };
        if r.state != TaskState::Running || !update(r) {
            return;
        }
        r.revision += 1;
        let row = r.clone();
        drop(slot);
        drop(handles);
        self.emit_row(parent, &row);
    }
    pub(super) fn emit_row(&self, parent: &str, r: &ChildRow) {
        if let Some(bus) = &self.event_bus {
            let _ = ScopedEventEmitter::new(bus.clone(), parent).emit_payload(
                "background.updated",
                serde_json::json!({"type":"background.updated","row":r.wire()}),
            );
        }
    }
    pub(super) fn finish_row(
        &self,
        child: &AgentHandle,
        label: SubagentOutcomeLabel,
        exit: Option<&ChildExit>,
    ) -> Option<ChildRow> {
        let mut slot = child.row.lock();
        let r = slot.as_mut()?;
        r.state = if r.state == TaskState::Stopping || child.is_aborted() {
            TaskState::Stopped
        } else {
            match label {
                SubagentOutcomeLabel::Completed => TaskState::Completed,
                SubagentOutcomeLabel::Failed => TaskState::Failed,
                SubagentOutcomeLabel::Interrupted => TaskState::Stopped,
            }
        };
        r.activity.clear();
        r.ended_at = Some(chrono::Utc::now().timestamp_millis());
        r.revision += 1;
        if let Some(sink) = exit.and_then(|e| e.sink.as_deref()) {
            let report = exit
                .and_then(|e| e.report.as_deref())
                .filter(|_| matches!(r.state, TaskState::Completed | TaskState::Failed));
            let mut terminal =
                serde_json::json!({"event":"subagent.finished","row":r,"report":report});
            // A stop is not a completed report. Preserve only the Git fact from
            // WorkerWorkspace::finish, before turn-end cleanup can delete its ref.
            if r.state == TaskState::Stopped && child.subagent_type == SubagentType::Worker {
                if let Some(head) = exit
                    .and_then(|e| e.report.as_deref())
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                    .and_then(|facts| facts["headCommit"].as_str().map(str::to_owned))
                {
                    terminal["headCommit"] = head.into();
                }
            }
            if let Err(e) = sink.append_custom_entry(terminal) {
                tracing::warn!(error=%e,"could not persist child result");
            }
        }
        Some(r.clone())
    }
}
