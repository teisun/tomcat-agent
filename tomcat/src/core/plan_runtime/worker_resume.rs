//! A continuation refers to an owned Worker, not to a caller-supplied repository or path.
use super::worker_workspace::WorkerWorkspace;
use crate::core::{
    llm::ChatMessage,
    session::{
        manager::worker_history,
        subagent_transcript::owned_child_path,
        transcript::{
            read_entries_range_by_ordinal, read_entries_tail, read_entries_tail_before,
            TranscriptEntry,
        },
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
    pub description: String,
    #[serde(default)]
    pub plan_path: Option<PathBuf>,
    #[serde(skip)]
    pub last_head: Option<String>,
    #[serde(skip)]
    pub revision: u64,
    #[serde(skip)]
    pub dispatch_call: Option<String>,
    #[serde(skip)]
    path: PathBuf,
}
impl SavedWorker {
    pub fn open(root: &Path, parent: &str, id: &str) -> Result<Self, String> {
        let path = owned_child_path(root, parent, id)?;
        let first = read_entries_range_by_ordinal(&path, 0, 4).map_err(|e| e.to_string())?;
        if !matches!(first.first(), Some(TranscriptEntry::Custom(c)) if c.extra["subagent_type"] == "worker")
        {
            return Err(
                "Only Workers can resume; dispatch an Explorer again with dispatch_agent".into(),
            );
        }
        // Each restart writes a fresh context. A merged-and-deleted branch can
        // acquire a new baseline; the first ticket is not necessarily current.
        let mut before = None;
        let mut revision = 0;
        let mut last_head = None;
        let mut dispatch_call = None;
        let mut saved: Self = 'pages: loop {
            let page = read_entries_tail_before(&path, 64, before).map_err(|e| e.to_string())?;
            for entry in page.entries.into_iter().rev() {
                let TranscriptEntry::Custom(c) = entry else {
                    continue;
                };
                if c.extra["event"] == "subagent.finished"
                    && c.extra["row"]["id"] == id
                    && revision == 0
                {
                    revision = c.extra["row"]["revision"].as_u64().unwrap_or(0);
                    dispatch_call = c.extra["row"]["toolCallId"].as_str().map(str::to_owned);
                    last_head = c.extra["headCommit"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| {
                            c.extra["report"]
                                .as_str()
                                .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                                .and_then(|r| r["headCommit"].as_str().map(str::to_owned))
                        });
                }
                if c.extra["event"] == "worker.context" && c.extra["context"]["id"] == id {
                    break 'pages serde_json::from_value(c.extra["context"].clone()).map_err(
                        |_| "Invalid Worker context; start new work with dispatch_agent",
                    )?;
                }
            }
            before = page.next_cursor_offset;
            if before.is_none() {
                return Err(
                    "Worker setup did not finish; start new work with dispatch_agent".into(),
                );
            }
        };
        saved.revision = revision;
        saved.dispatch_call = dispatch_call;
        saved.last_head = last_head;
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
