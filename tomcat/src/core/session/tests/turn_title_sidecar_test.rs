use super::*;
use serde_json::json;

#[test]
fn page_cutoff_stops_scan_and_preserves_fallback_titles() {
    let temp = tempfile::tempdir().unwrap();
    let transcript = temp.path().join("session.jsonl");
    let oldest = "2026-01-02T00:00:00Z";
    let before = "2026-01-01T00:00:00Z";
    let row = |id, ts, title| json!({"messageId": id, "ts": ts, "summaryTitle": title}).to_string();
    // The first row would qualify by time, but must not be read past the boundary.
    std::fs::write(
        path(&transcript),
        [
            row("beyond", oldest, "beyond boundary"),
            row("cutoff", before, "too old"),
            row("equal", oldest, "at boundary"),
            row("repeat", oldest, "first"),
            row("repeat", oldest, "last"),
            "malformed".into(),
        ]
        .join("\n"),
    )
    .unwrap();
    let mut page: Vec<TranscriptEntry> = ["beyond", "cutoff", "equal", "repeat", "missing"].iter().map(|id| {
        serde_json::from_value(json!({"type":"message", "id":id, "timestamp":oldest, "message":{"role":"assistant", "summary_title":"fallback"}})).unwrap()
    }).collect();
    apply_page(&transcript, &mut page, Some(oldest.parse().unwrap())).unwrap();
    let titles: Vec<_> = page
        .iter()
        .map(|e| match e {
            TranscriptEntry::Message(m) => m.message["summary_title"].as_str().unwrap(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(
        titles,
        ["fallback", "fallback", "at boundary", "last", "fallback"]
    );
}
