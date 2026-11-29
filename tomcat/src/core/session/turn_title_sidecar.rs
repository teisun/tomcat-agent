//! Async titles are presentation data; appending one must never rewrite model history.
use super::{
    tool_display_sidecar::visit_sidecar_reverse,
    transcript::{append_sidecar_line_with_sync, SyncLevel, TranscriptEntry},
};
use crate::AppError;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TitleRow {
    message_id: String,
    ts: chrono::DateTime<chrono::Utc>,
    summary_title: String,
}

pub(crate) fn path(transcript: &Path) -> PathBuf {
    transcript.with_extension("turn_titles.jsonl")
}

pub(crate) fn append(transcript: &Path, id: &str, title: &str) -> Result<(), AppError> {
    let sidecar = path(transcript);
    let _guard = crate::infra::config::lock::acquire_config_lock(&sidecar)?;
    std::fs::metadata(transcript)?;
    let row = TitleRow {
        message_id: id.into(),
        ts: chrono::Utc::now(),
        summary_title: title.into(),
    };
    append_sidecar_line_with_sync(&sidecar, &serde_json::to_string(&row)?, SyncLevel::SyncData)
}

pub(crate) fn apply_page(
    transcript: &Path,
    entries: &mut [TranscriptEntry],
    oldest_page_message_at: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<(), AppError> {
    let mut wanted: HashMap<_, _> = entries
        .iter_mut()
        .filter_map(|e| match e {
            TranscriptEntry::Message(m)
                if m.message["role"] == "assistant" && m.message["summary_title"].is_string() =>
            {
                Some((m.id.as_deref()?, &mut m.message))
            }
            _ => None,
        })
        .collect();
    if wanted.is_empty() {
        return Ok(());
    }
    visit_sidecar_reverse(&path(transcript), |line| {
        if let Ok(row) = serde_json::from_slice::<TitleRow>(line) {
            // Match the tool-display page boundary. After a clock rollback we may
            // miss a display update; the transcript's original title remains valid.
            if oldest_page_message_at.is_some_and(|oldest| row.ts < oldest) {
                return false;
            }
            if let Some(msg) = wanted.remove(row.message_id.as_str()) {
                msg["summary_title"] = row.summary_title.into();
            }
        }
        !wanted.is_empty()
    })
}

#[cfg(test)]
#[path = "tests/turn_title_sidecar_test.rs"]
mod tests;
