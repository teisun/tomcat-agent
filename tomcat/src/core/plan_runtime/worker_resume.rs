//! A continuation refers to an owned Worker, not to a caller-supplied repository or path.
use super::worker_workspace::WorkerWorkspace;
use crate::core::{
    llm::ChatMessage,
    session::{
        manager::worker_history,
        subagent_transcript::owned_child_path,
        transcript::{read_entries_range_by_ordinal, read_entries_tail, TranscriptEntry},
    },
};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SavedWorker {
    #[serde(flatten)]
    pub workspace: WorkerWorkspace,
    pub name: String,
    pub plan_path: Option<PathBuf>,
    #[serde(default)]
    pub plan_todos: Vec<String>,
    #[serde(skip)]
    pub revision: u64,
    #[serde(skip)]
    path: PathBuf,
}
impl SavedWorker {
    pub fn open(root: &Path, parent: &str, id: &str) -> Result<Self, String> {
        let path = owned_child_path(root, parent, id)
            .map_err(|_| "No owned child record; dispatch a new Worker without id".to_owned())?;
        let first = read_entries_range_by_ordinal(&path, 0, 4).map_err(|e| e.to_string())?;
        if !matches!(first.first(), Some(TranscriptEntry::Custom(c)) if c.extra["subagent_type"] == "worker")
        {
            return Err("Only a Worker can be resumed; dispatch a new Worker without id".into());
        }
        let context = first
            .iter()
            .find_map(|entry| match entry {
                TranscriptEntry::Custom(c)
                    if c.extra["event"] == "worker.context" && c.extra["context"]["id"] == id =>
                {
                    Some(c.extra["context"].clone())
                }
                _ => None,
            })
            .ok_or("Worker setup did not finish; dispatch a new Worker without id")?;
        let mut saved: Self = serde_json::from_value(context)
            .map_err(|_| "invalid Worker context; dispatch a new Worker without id")?;
        saved.revision = read_entries_tail(&path, 1)
            .map_err(|e| e.to_string())?
            .first()
            .and_then(|e| match e {
                TranscriptEntry::Custom(c) if c.extra["event"] == "subagent.finished" => {
                    c.extra["row"]["revision"].as_u64()
                }
                _ => None,
            })
            .unwrap_or(0);
        saved.path = path;
        Ok(saved)
    }
    pub fn history(&self) -> Result<(Vec<ChatMessage>, Vec<ChatMessage>), String> {
        // Never silently truncate a conversation in the middle of a tool call. An oversized
        // history without a recoverable compaction boundary is a visible failure, not a reset.
        let entries = read_entries_tail(&self.path, 5001).map_err(|e| e.to_string())?;
        let (history, repairs) = worker_history(&entries);
        if entries.len() == 5001
            && !history
                .first()
                .is_some_and(|m| m.kind == crate::core::llm::MessageKind::CompactionSummary)
        {
            return Err("Worker transcript exceeds the recovery window without a compaction boundary; dispatch a new Worker with a summary".into());
        }
        Ok((history, repairs))
    }
}
