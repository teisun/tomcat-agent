//! Mutations run under the caller's transcript lock. Preserve non-target rows byte for byte.
use super::{MessageEntry, MessageTextRewrite, TranscriptEntry};
use crate::core::session::resume_index::{
    rebuild_resume_index, refresh_resume_index_after_nonstructural_rewrite, remove_resume_index,
};
use crate::infra::{error::AppError, platform::write_file_atomic_with};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
};

/// The common no-match path writes nothing. Once a row changes, copy the unchanged prefix
/// directly into the temp file, then stream the rest through `edit`. No body list survives a row.
fn rewrite_transcript_lines(
    path: &Path,
    append: Option<&TranscriptEntry>,
    mut edit: impl FnMut(usize, &str) -> Result<Option<String>, AppError>,
) -> Result<usize, AppError> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut line = String::new();
    let mut prefix = reader.read_line(&mut line)? as u64;
    if prefix == 0 {
        return Err(AppError::Config(crate::infra::i18n::tr(
            "session.transcriptEmpty",
            &[],
        )));
    }
    let mut index = 0;
    let mut count = 0;
    let mut terminated = line.ends_with('\n');
    let first = loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break None;
        }
        index += 1;
        terminated = line.ends_with('\n');
        if let Some(replacement) = edit(index, &line)? {
            break Some(replacement);
        }
        prefix += line.len() as u64;
    };
    if first.is_none() && append.is_none() {
        return Ok(0);
    }
    write_file_atomic_with(path, |out| {
        std::io::copy(&mut File::open(path)?.take(prefix), out)?;
        if let Some(first) = first {
            writeln!(out, "{first}")?;
            count += 1;
            terminated = true;
            loop {
                line.clear();
                if reader.read_line(&mut line)? == 0 {
                    break;
                }
                index += 1;
                if let Some(replacement) = edit(index, &line)? {
                    writeln!(out, "{replacement}")?;
                    count += 1;
                    terminated = true;
                } else {
                    out.write_all(line.as_bytes())?;
                    terminated = line.ends_with('\n');
                }
            }
        }
        if let Some(entry) = append {
            if !terminated {
                writeln!(out)?;
            }
            serde_json::to_writer(&mut *out, entry)?;
            writeln!(out)?;
        }
        Ok(())
    })?;
    Ok(count)
}

pub fn insert_entry_after_message_id(
    path: &Path,
    anchor_message_id: &str,
    entry: &TranscriptEntry,
) -> Result<(), AppError> {
    let mut inserted = false;
    rewrite_transcript_lines(path, None, |_, line| {
        if !inserted
            && matches!(serde_json::from_str(line), Ok(TranscriptEntry::Message(m)) if m.id.as_deref() == Some(anchor_message_id))
        {
            inserted = true;
            Ok(Some(format!(
                "{}\n{}",
                line.trim_end_matches('\n'),
                serde_json::to_string(entry)?
            )))
        } else {
            Ok(None)
        }
    })?;
    if !inserted {
        tracing::warn!(anchor_message_id, "anchor not found; appending entry");
        return super::append_entry(path, entry);
    }
    remove_resume_index(path)?;
    rebuild_resume_index(path)?;
    Ok(())
}

fn entries(path: &Path) -> Result<impl Iterator<Item = Result<String, std::io::Error>>, AppError> {
    let mut lines = BufReader::new(File::open(path)?).lines();
    lines
        .next()
        .transpose()?
        .ok_or_else(|| AppError::Config(crate::infra::i18n::tr("session.transcriptEmpty", &[])))?;
    Ok(lines)
}

pub fn mark_message_entries_after_anchor_superseded(
    path: &Path,
    id: &str,
) -> Result<usize, AppError> {
    for (i, line) in entries(path)?.enumerate() {
        if matches!(serde_json::from_str(&line?), Ok(TranscriptEntry::Message(m)) if m.id.as_deref() == Some(id))
        {
            return supersede_suffix(path, i + 2, None);
        }
    }
    Err(AppError::Config("rewind_target_stale".into()))
}

pub(crate) fn replace_user_message_suffix(
    path: &Path,
    start: usize,
    replacement: &TranscriptEntry,
) -> Result<(), AppError> {
    supersede_suffix(path, start, Some(replacement)).map(|_| ())
}

fn supersede_suffix(
    path: &Path,
    start: usize,
    append: Option<&TranscriptEntry>,
) -> Result<usize, AppError> {
    let mut markers = HashSet::new();
    for line in entries(path)?.skip(start - 1) {
        if let Ok(TranscriptEntry::BranchSummary(marker)) = serde_json::from_str(&line?) {
            markers.extend(marker.id);
        }
    }
    let mut messages = 0;
    rewrite_transcript_lines(path, append, |index, line| {
        let Ok(mut entry) = serde_json::from_str(line) else {
            return Ok(None);
        };
        match &mut entry {
            TranscriptEntry::Message(m) if index >= start => {
                if let Some(obj) = m.message.as_object_mut() {
                    obj.insert("superseded".into(), true.into());
                    obj.remove("turn_failed");
                }
                messages += 1;
            }
            TranscriptEntry::BranchSummary(m) if index >= start => m.superseded = true,
            TranscriptEntry::BranchSummaryText(body) if markers.contains(&body.for_id) => {
                body.superseded = true
            }
            _ => return Ok(None),
        }
        Ok(Some(serde_json::to_string(&entry)?))
    })?;
    remove_resume_index(path)?;
    Ok(messages)
}

fn rewrite_messages(
    path: &Path,
    mut update: impl FnMut(usize, &mut MessageEntry) -> bool,
) -> Result<usize, AppError> {
    let count = rewrite_transcript_lines(path, None, |index, line| {
        let Ok(TranscriptEntry::Message(mut m)) = serde_json::from_str(line) else {
            return Ok(None);
        };
        if !update(index, &mut m) {
            return Ok(None);
        }
        Ok(Some(serde_json::to_string(&TranscriptEntry::Message(m))?))
    })?;
    if count > 0 && refresh_resume_index_after_nonstructural_rewrite(path).is_err() {
        remove_resume_index(path)?;
    }
    Ok(count)
}

pub fn mark_tool_result_entries_by_tool_call_id_superseded(
    path: &Path,
    id: &str,
) -> Result<usize, AppError> {
    rewrite_messages(path, |_, m| {
        if m.message["role"] != "tool"
            || m.message["tool_call_id"] != id
            || m.message["superseded"] == true
        {
            return false;
        }
        m.message["superseded"] = true.into();
        true
    })
}

fn mark_failed(m: &mut MessageEntry) -> bool {
    if m.message["superseded"] == true && m.message["turn_failed"] == true {
        return false;
    }
    m.message["superseded"] = true.into();
    m.message["turn_failed"] = true.into();
    true
}

pub fn mark_user_message_entry_superseded_by_id(path: &Path, id: &str) -> Result<usize, AppError> {
    rewrite_messages(path, |_, m| {
        m.id.as_deref() == Some(id) && m.message["role"] == "user" && mark_failed(m)
    })
}

pub fn mark_trailing_user_messages_superseded(path: &Path) -> Result<usize, AppError> {
    // Ignore trailing audit rows; an audit/blank row between two user rows splits the run.
    let mut run: Option<(usize, usize)> = None;
    let mut malformed = None;
    for (i, line) in entries(path)?.enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str(&line) {
            Ok(TranscriptEntry::Message(m)) => {
                if m.message["role"] == "user" && m.message["superseded"] != true {
                    let start = run
                        .filter(|(_, end)| *end == i)
                        .map_or(i + 1, |(start, _)| start);
                    run = Some((start, i + 1));
                } else {
                    run = None;
                }
                malformed = None;
            }
            Err(error) => malformed = Some(error),
            _ => (),
        }
    }
    if let Some(e) = malformed {
        return Err(e.into());
    }
    let Some((start, end)) = run else {
        return Ok(0);
    };
    rewrite_messages(path, |i, m| (start..=end).contains(&i) && mark_failed(m))
}

pub fn rewrite_message_text_entries_by_id(
    path: &Path,
    rewrites: &[MessageTextRewrite],
) -> Result<usize, AppError> {
    if rewrites.is_empty() {
        return Ok(0);
    }
    let map: HashMap<_, _> = rewrites
        .iter()
        .map(|r| (r.message_id.as_str(), &r.new_content))
        .collect();
    let changed = rewrite_messages(path, |_, m| {
        let Some(content) = m.id.as_deref().and_then(|id| map.get(id)) else {
            return false;
        };
        let Some(obj) = m.message.as_object_mut() else {
            return false;
        };
        if let Some(parts) = obj.get_mut("content").and_then(|v| v.as_array_mut()) {
            parts.retain(|p| p["type"] != "input_text");
            parts.insert(0, serde_json::json!({"type":"input_text","text":content}));
        } else {
            obj.insert("content".into(), serde_json::json!(content));
        }
        true
    })?;
    if changed == 0 {
        return Err(AppError::Config(
            "transcript: no message entry matched rewrite ids".into(),
        ));
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_stream_rewrite_keeps_old_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.jsonl");
        let old = b"header\r\none\r\ntwo\r\nthree";
        std::fs::write(&path, old).unwrap();
        let result = rewrite_transcript_lines(&path, None, |i, _| match i {
            1 => Ok(Some("replacement".into())),
            _ => Err(AppError::Config("injected failure".into())),
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), old);
        rewrite_transcript_lines(&path, None, |i, _| {
            Ok((i == 2).then(|| "replacement".into()))
        })
        .unwrap();
        assert_eq!(
            std::fs::read(path).unwrap(),
            b"header\r\none\r\nreplacement\nthree"
        );
    }

    #[test]
    #[ignore = "manual long-session memory measurement"]
    fn stream_rewrite_fixture() {
        let mib: usize = std::env::var("TOMCAT_BENCH_MIB").unwrap().parse().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.jsonl");
        let mut file = std::io::BufWriter::new(File::create(&path).unwrap());
        writeln!(file, "header").unwrap();
        let row = format!("{}\n", "x".repeat(8191));
        let rows = mib * 128;
        for _ in 0..rows {
            file.write_all(row.as_bytes()).unwrap();
        }
        file.flush().unwrap();
        drop(file);
        let mut largest = 0;
        let n = rewrite_transcript_lines(&path, None, |i, line| {
            largest = largest.max(line.len());
            Ok((i == rows / 2).then(|| "replacement".into()))
        })
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(largest, 8192);
        println!("input_mib={mib} max_input_line={largest}");
    }
}
