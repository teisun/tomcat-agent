//! # `write_file` / `edit_file` 实现
//!
//! 写路径共享 backup → atomic write → 失败回滚 → 审计落库 流程。
//!
//! ## `edit_file`：T2-P0-017 PR-D 重写（2026-05-05）
//!
//! 替换早期「逐段 `replacen` 链式应用」实现，对齐
//! [docs/architecture/tools/edit.md](../../../../../docs/architecture/tools/edit.md) §2.4.1：
//!
//! 1. **原文快照**：读入磁盘 `original: String` 后，**所有**段的匹配 / 重叠 / 计数都在
//!    `original` 上完成（**字节索引** `match_indices`），禁止链式增量。
//! 2. **`replace_all` 信号**：由 `tool_exec::EDIT_REPLACE_ALL_MARKER` 编码到段的
//!    `old_content` 前缀；本模块在分段解析时识别并剥离（保留 trait 方法签名不动）。
//! 3. **错误集合（本期必落）**：`NotFound` / `Ambiguous` / `Overlap` / `BinaryFile` /
//!    `Io`；`Stale` 由 `tool_exec::check_edit_staleness` 在调 primitive 之前拦截。
//! 4. **`.bak` 写序**：校验阶段**不**触碰磁盘；全部校验通过后 → `copy(path → path.bak)`
//!    → `write_file_atomic`；写失败回滚 `path.bak → path`。`write_file(overwrite=true)` 成功后保留
//!    `.bak` 供后续排查；`edit_file` 成功后清理 `.bak` 保持工作区整洁；校验失败/取消前退出时
//!    磁盘原样。
//! 5. **行号 API 保留**：`EditOperation` 的 `start_line` / `Insert` / `Delete` 路径
//!    仍供 dispatcher / extension 内部调用，本期 LLM 主路径只走「字符串 + 无行号」分支。
//!
//! diff 文本由 [`super::super::diff::build_simple_diff`] 生成：`write_file` 回包 `diff_hint` 使用；
//! `edit_file` 仅落库，不保留 diff 文本。

use super::helpers::{grant_trigger_str, grant_type_str, permission_scope_str, url_like_fs_miss};
use super::DefaultPrimitiveExecutor;
use crate::core::tools::pipeline::edit_normalize::{
    detect_line_ending, fold_curly_quotes, normalize_to_lf, restore_line_endings, strip_bom,
};
use crate::core::tools::primitive::diff::{build_line_diff, build_simple_diff, line_diff_stat};
use crate::core::tools::primitive::{
    EditFileResult, EditOperation, EditOperationType, PrimitiveExecutor, PrimitiveOperation,
    WriteFileResult, EDIT_INSERT_AFTER_MARKER, EDIT_INSERT_BEFORE_MARKER, EDIT_REPLACE_ALL_MARKER,
};
use crate::infra::audit::{AuditPrimitiveOp, PrimitiveAuditEntry};
use crate::infra::error::AppError;
use crate::infra::platform::{read_file_utf8, write_file_atomic};
use std::sync::OnceLock;
use tokio_util::sync::CancellationToken;

fn rollback_failure_error(
    operation: &str,
    path: &std::path::Path,
    backup_path: &std::path::Path,
    write_error: AppError,
    rollback_error: std::io::Error,
) -> AppError {
    AppError::Primitive(format!("{operation} commit failed for {} and rollback from {} also failed: write_error={write_error}; rollback_error={rollback_error}", path.display(), backup_path.display()))
}

/// Publish the backup by rename. Copying directly onto an existing .bak can
/// modify an unrelated file if the old backup is a symlink or a hard link.
fn backup_file(path: &std::path::Path) -> Result<std::path::PathBuf, AppError> {
    let mut backup = path.with_extension("bak");
    if backup == path {
        let mut name = path.as_os_str().to_owned();
        name.push(".bak");
        backup = name.into();
    }
    let mut source = std::fs::File::open(path)?;
    let mut temp = tempfile::NamedTempFile::new_in(
        path.parent()
            .ok_or_else(|| AppError::Primitive("missing backup parent".into()))?,
    )?;
    std::io::copy(&mut source, temp.as_file_mut())?;
    temp.as_file()
        .set_permissions(source.metadata()?.permissions())?;
    temp.persist(&backup).map_err(|e| AppError::Io(e.error))?;
    Ok(backup)
}

fn commit_with_backup<F>(
    path: &std::path::Path,
    cancel: &CancellationToken,
    keep_backup_on_success: bool,
    operation: &str,
    commit: F,
) -> Result<bool, AppError>
where
    F: FnOnce(&std::path::Path) -> Result<(), AppError>,
{
    if cancel.is_cancelled() {
        return Ok(false);
    }
    let backup_path = backup_file(path)?;
    if cancel.is_cancelled() {
        let _ = std::fs::remove_file(&backup_path); // 取消发生在提交前；残留 .bak 只会制造噪音。
        return Ok(false);
    }
    if let Err(write_error) = commit(path) {
        return match std::fs::copy(&backup_path, path) {
            Ok(_) => Err(write_error),
            Err(rollback_error) => Err(rollback_failure_error(
                operation,
                path,
                &backup_path,
                write_error,
                rollback_error,
            )),
        };
    }
    if !keep_backup_on_success {
        let _ = std::fs::remove_file(&backup_path); // edit 成功后 .bak 仅是调试残留，清理失败不影响语义。
    }
    Ok(true)
}

pub(super) fn commit_bytes_with_backup(
    path: &std::path::Path,
    bytes: &[u8],
    cancel: &CancellationToken,
    keep_backup_on_success: bool,
    operation: &str,
) -> Result<bool, AppError> {
    commit_with_backup(path, cancel, keep_backup_on_success, operation, |path| {
        write_file_atomic(path, bytes)
    })
}

#[cfg(all(test, unix))]
pub(crate) fn simulate_failed_commit_with_backup_for_test(
    path: &std::path::Path,
    cancel: &CancellationToken,
    keep_backup_on_success: bool,
    operation: &str,
) -> Result<bool, AppError> {
    commit_with_backup(path, cancel, keep_backup_on_success, operation, |_path| {
        Err(AppError::Io(std::io::Error::other(
            "simulated write failure",
        )))
    })
}

pub(super) async fn write_file_impl(
    executor: &DefaultPrimitiveExecutor,
    path: &str,
    content: &str,
    overwrite: bool,
    cancel: &CancellationToken,
    plugin_id: &str,
) -> Result<WriteFileResult, AppError> {
    if let Some(err) = url_like_fs_miss(path) {
        return Err(err);
    }
    let Some(checked_path) = super::helpers::until_cancelled(
        cancel,
        executor.gate_check_path(PrimitiveOperation::Write, path, plugin_id),
    )
    .await
    else {
        return Ok(WriteFileResult {
            path: path.to_string(),
            written: false,
            bytes_written: 0,
            diff_hint: None,
            added: None,
            removed: None,
            diff: None,
            diff_truncated: false,
        });
    };
    let (path_buf, scope, grant) = checked_path?;
    let path_str = path_buf.to_string_lossy().to_string();

    // T2-P0-016 PR-C 二道防线：tool_exec 已先做 `exists && !overwrite` 早退，
    // 但 dispatcher / extension 可能直接调 trait（绕过编排），这里再挡一次。
    // 与 edit 的 `.ipynb` 在 tool_exec + primitive 双层一致。
    let pre_existed = path_buf.exists();
    if !overwrite && pre_existed {
        return Err(AppError::Primitive(format!(
            "Exists: Path `{path}` already exists; explicitly set `overwrite=true` to replace it"
        )));
    }

    // T2-P0-016 PR-G：覆盖写时先读旧内容用于 diff hint（顺序：先 metadata 由编排层
    // 校验 stamp → 这里读全文算 diff → 落 .bak → 写盘）。读盘失败不阻断写流程，
    // 只是回执里不带 diff 摘要。
    let original: Option<String> = if overwrite && pre_existed {
        let path_for_read = path_buf.clone();
        tokio::task::spawn_blocking(move || {
            crate::infra::platform::read_file_utf8(&path_for_read).ok()
        })
        .await
        .map_err(|e| AppError::Primitive(format!("write pre-read join error: {e}")))?
    } else {
        None
    };

    // T2-P0-016 PR-G：可配置 LF 规范化（默认开）。关闭时按字节透传模型给的 `content`。
    let final_bytes: Vec<u8> = if executor.write_normalize_crlf {
        content.replace("\r\n", "\n").into_bytes()
    } else {
        content.as_bytes().to_vec()
    };

    // T2-P0-016 T3-K：secrets 扫描在 .bak / 落盘之前。命中走 require_user_confirmation；
    // 用户拒 → 返回 SecretsRejected，磁盘字节级未变（与 edit `edit_file_impl` L118–L142 对称，
    // 两条路径**仅 op_label 不同**：Edit / Write）。
    let final_text = std::str::from_utf8(&final_bytes).unwrap_or("");
    let original_for_secrets = original.as_deref().unwrap_or("");
    if let Some(hits) = scan_new_content_for_secrets(original_for_secrets, final_text) {
        let preview = crate::core::security::secrets::format_preview(&hits);
        let Some(confirmation) = super::helpers::until_cancelled(
            cancel,
            executor.require_user_confirmation(PrimitiveOperation::Write, &preview, plugin_id),
        )
        .await
        else {
            return Ok(WriteFileResult {
                path: path_str,
                written: false,
                bytes_written: 0,
                diff_hint: None,
                added: None,
                removed: None,
                diff: None,
                diff_truncated: false,
            });
        };
        let approved = confirmation?;
        if !approved {
            executor.audit.record_primitive(PrimitiveAuditEntry {
                operation: AuditPrimitiveOp::Write,
                path_or_cmd: path_str.clone(),
                plugin_id: plugin_id.to_string(),
                user_approved: false,
                success: false,
                detail: Some(format!("SecretsRejected: {} hits", hits.len())),
                permission_scope: Some(permission_scope_str(scope)),
                grant_type: Some(grant_type_str(grant.grant_type)),
                grant_trigger: Some(grant_trigger_str(grant.trigger)),
            });
            return Err(AppError::Primitive(format!("SecretsRejected: write content matched potential secrets ({}); the user refused the write, and disk contents were not modified", hits.len())));
        }
    }

    let path_for_write = path_buf.clone();
    let bytes_for_write = final_bytes.clone();
    let cancel_for_write = cancel.clone();
    let wrote = tokio::task::spawn_blocking(move || -> Result<bool, AppError> {
        if overwrite && pre_existed {
            return commit_bytes_with_backup(
                &path_for_write,
                &bytes_for_write,
                &cancel_for_write,
                true,
                "write_file",
            );
        }
        if cancel_for_write.is_cancelled() {
            return Ok(false);
        }
        write_file_atomic(&path_for_write, &bytes_for_write)?;
        Ok(true)
    })
    .await
    .map_err(|e| AppError::Primitive(format!("write commit join error: {e}")))??;
    if !wrote {
        executor.audit.record_primitive(PrimitiveAuditEntry {
            operation: AuditPrimitiveOp::Write,
            path_or_cmd: path_str.clone(),
            plugin_id: plugin_id.to_string(),
            user_approved: true,
            success: false,
            detail: Some("cancelled_before_write".to_string()),
            permission_scope: Some(permission_scope_str(scope)),
            grant_type: Some(grant_type_str(grant.grant_type)),
            grant_trigger: Some(grant_trigger_str(grant.trigger)),
        });
        return Ok(WriteFileResult {
            path: crate::infra::platform::format_home_path(&path_buf),
            written: false,
            bytes_written: 0,
            diff_hint: None,
            added: None,
            removed: None,
            diff: None,
            diff_truncated: false,
        });
    }
    executor.audit.record_primitive(PrimitiveAuditEntry {
        operation: AuditPrimitiveOp::Write,
        path_or_cmd: path_str,
        plugin_id: plugin_id.to_string(),
        user_approved: true,
        success: true,
        detail: None,
        permission_scope: Some(permission_scope_str(scope)),
        grant_type: Some(grant_type_str(grant.grant_type)),
        grant_trigger: Some(grant_trigger_str(grant.trigger)),
    });

    let after = std::str::from_utf8(&final_bytes).unwrap_or("");
    let diff_hint = original.as_deref().map(|orig| {
        // 写盘后的字节再以 UTF-8 解码用于 diff；非 UTF-8（理论上 LF 规范化前 content 就已是 &str）回退为空。
        build_simple_diff(orig, after)
    });
    let (added, removed) = line_diff_stat(original.as_deref().unwrap_or(""), after);
    let diff = build_line_diff(original.as_deref().unwrap_or(""), after);

    Ok(WriteFileResult {
        path: crate::infra::platform::format_home_path(&path_buf),
        written: true,
        bytes_written: final_bytes.len() as u64,
        diff_hint,
        added: Some(added),
        removed: Some(removed),
        diff: diff.lines,
        diff_truncated: diff.truncated,
    })
}

pub(super) async fn edit_file_impl(
    executor: &DefaultPrimitiveExecutor,
    path: &str,
    edits: Vec<EditOperation>,
    cancel: &CancellationToken,
    plugin_id: &str,
) -> Result<EditFileResult, AppError> {
    if let Some(err) = url_like_fs_miss(path) {
        return Err(err);
    }
    let Some(checked_path) = super::helpers::until_cancelled(
        cancel,
        executor.gate_check_path(PrimitiveOperation::Edit, path, plugin_id),
    )
    .await
    else {
        return Ok(EditFileResult {
            path: path.to_string(),
            applied: false,
            added: None,
            removed: None,
            diff: None,
            diff_truncated: false,
        });
    };
    let (path_buf, scope, grant) = checked_path?;
    let path_str = path_buf.to_string_lossy().to_string();

    // T2-P0-017 PR-D：行号路径（dispatcher / extension）保留，LLM 主路径走 `apply_string_edits`。
    // 区分依据与历史保持一致：`Replace` 且 `start_line.is_none()` ⇒ 字符串模式；其余 ⇒ 行号模式。
    let is_line_oriented = edits.iter().any(|e| match e.operation_type {
        EditOperationType::Replace => e.start_line.is_some(),
        EditOperationType::Insert | EditOperationType::Delete => true,
    });

    let path_for_apply = path_buf.clone();
    let edits_for_apply = edits.clone();
    let user_path = path.to_string();
    let result = tokio::task::spawn_blocking(move || {
        if is_line_oriented {
            apply_line_oriented_edits(&path_for_apply, &edits_for_apply)
        } else {
            apply_string_edits(&path_for_apply, &edits_for_apply, &user_path)
        }
    })
    .await
    .map_err(|e| AppError::Primitive(format!("Edit application task failed: {e}")))?;

    let (original, new_content) = match result {
        Ok(v) => v,
        Err(e) => {
            // 校验阶段失败：磁盘未变、无 .bak 残留（apply_* 函数不创建 .bak）。
            executor.audit.record_primitive(PrimitiveAuditEntry {
                operation: AuditPrimitiveOp::Edit,
                path_or_cmd: path_str,
                plugin_id: plugin_id.to_string(),
                user_approved: true,
                success: false,
                detail: Some(render_edit_audit_detail(&e)),
                permission_scope: Some(permission_scope_str(scope)),
                grant_type: Some(grant_type_str(grant.grant_type)),
                grant_trigger: Some(grant_trigger_str(grant.trigger)),
            });
            return Err(e);
        }
    };

    // T2-P0-017 PR-M T3-K：secrets 扫描在 .bak 之前。命中走 require_user_confirmation；
    // 用户拒 → 返回 SecretsRejected，磁盘字节级未变；用户允 → 继续写盘。
    if let Some(hits) = scan_new_content_for_secrets(&original, &new_content) {
        let preview = crate::core::security::secrets::format_preview(&hits);
        let Some(confirmation) = super::helpers::until_cancelled(
            cancel,
            executor.require_user_confirmation(PrimitiveOperation::Edit, &preview, plugin_id),
        )
        .await
        else {
            return Ok(EditFileResult {
                path: path_str,
                applied: false,
                added: None,
                removed: None,
                diff: None,
                diff_truncated: false,
            });
        };
        let approved = confirmation?;
        if !approved {
            executor.audit.record_primitive(PrimitiveAuditEntry {
                operation: AuditPrimitiveOp::Edit,
                path_or_cmd: path_str,
                plugin_id: plugin_id.to_string(),
                user_approved: false,
                success: false,
                detail: Some(format!("SecretsRejected: {} hits", hits.len())),
                permission_scope: Some(permission_scope_str(scope)),
                grant_type: Some(grant_type_str(grant.grant_type)),
                grant_trigger: Some(grant_trigger_str(grant.trigger)),
            });
            return Err(AppError::Primitive(format!("SecretsRejected: edit content matched potential secrets ({}); the user refused the write, and disk contents were not modified", hits.len())));
        }
    }

    let path_for_write = path_buf.clone();
    let content_for_write = new_content.clone();
    let cancel_for_write = cancel.clone();
    let applied = tokio::task::spawn_blocking(move || {
        commit_bytes_with_backup(
            &path_for_write,
            content_for_write.as_bytes(),
            &cancel_for_write,
            false,
            "edit_file",
        )
    })
    .await
    .map_err(|e| AppError::Primitive(format!("Edit commit task failed: {e}")))??;
    if !applied {
        executor.audit.record_primitive(PrimitiveAuditEntry {
            operation: AuditPrimitiveOp::Edit,
            path_or_cmd: path_str.clone(),
            plugin_id: plugin_id.to_string(),
            user_approved: true,
            success: false,
            detail: Some("cancelled_before_write".to_string()),
            permission_scope: Some(permission_scope_str(scope)),
            grant_type: Some(grant_type_str(grant.grant_type)),
            grant_trigger: Some(grant_trigger_str(grant.trigger)),
        });
        return Ok(EditFileResult {
            path: crate::infra::platform::format_home_path(&path_buf),
            applied: false,
            added: None,
            removed: None,
            diff: None,
            diff_truncated: false,
        });
    }
    executor.audit.record_primitive(PrimitiveAuditEntry {
        operation: AuditPrimitiveOp::Edit,
        path_or_cmd: path_str,
        plugin_id: plugin_id.to_string(),
        user_approved: true,
        success: true,
        detail: None,
        permission_scope: Some(permission_scope_str(scope)),
        grant_type: Some(grant_type_str(grant.grant_type)),
        grant_trigger: Some(grant_trigger_str(grant.trigger)),
    });
    let (added, removed) = line_diff_stat(&original, &new_content);
    let diff = build_line_diff(&original, &new_content);
    Ok(EditFileResult {
        path: crate::infra::platform::format_home_path(&path_buf),
        applied: true,
        added: Some(added),
        removed: Some(removed),
        diff: diff.lines,
        diff_truncated: diff.truncated,
    })
}

/// 单段意图的内部表示（解析 `EditOperation` + 剥离 `EDIT_REPLACE_ALL_MARKER`）。
struct EditSegment<'a> {
    old: &'a str,
    new: &'a str,
    replace_all: bool,
    mode: EditSegmentMode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EditSegmentMode {
    Replace,
    InsertBefore,
    InsertAfter,
}

#[derive(Clone, Debug)]
struct PlannedEditSpan {
    edit_idx: usize,
    start: usize,
    end: usize,
    replacement: String,
}

fn parse_segment(op: &EditOperation) -> Result<EditSegment<'_>, AppError> {
    let raw_old = op
        .old_content
        .as_deref()
        .ok_or_else(|| AppError::Primitive("edit: old_content is missing".to_string()))?;
    let (replace_all, old) = match raw_old.strip_prefix(EDIT_REPLACE_ALL_MARKER) {
        Some(rest) => (true, rest),
        None => (false, raw_old),
    };
    let (mode, old) = match old.strip_prefix(EDIT_INSERT_BEFORE_MARKER) {
        Some(anchor) => (EditSegmentMode::InsertBefore, anchor),
        None => match old.strip_prefix(EDIT_INSERT_AFTER_MARKER) {
            Some(anchor) => (EditSegmentMode::InsertAfter, anchor),
            None => (EditSegmentMode::Replace, old),
        },
    };
    if replace_all && mode != EditSegmentMode::Replace {
        return Err(AppError::Primitive(
            "edit: replace_all can only be used with mode=replace".to_string(),
        ));
    }
    if old.is_empty() {
        return Err(AppError::Primitive(
            "edit: old_content cannot be empty".to_string(),
        ));
    }
    Ok(EditSegment {
        old,
        new: op.new_content.as_str(),
        replace_all,
        mode,
    })
}

/// T2-P0-017 PR-D + PR-H 主路径：BOM/换行/curly/desanitize 归一化匹配后，对 working_lf splice。
///
/// **PR-H normalize 接入**（[edit.md §2.4.4](../../../../../docs/architecture/tools/edit.md)）：
/// 1. 读盘 → `disk_text`；
/// 2. `strip_bom` + `detect_line_ending` → `(no_bom, kind, had_bom)`；
/// 3. `normalize_to_lf(no_bom)` → `working_lf`（仅 splice 用，CRLF 折叠为 LF）；
/// 4. `build_normalized_byte_map(working_lf)` → `(n_text, n_to_w_map)`；
/// 5. 段 `old` 走 `normalize_for_match` → `n_old`；在 `n_text` 上 `match_indices` 命中后通过 map 反查回 `working_lf` 字节区间；
/// 6. 在 `working_lf` 上按降序 splice，再 `restore_line_endings(kind, ...)` + 可选 prepend BOM。
///
/// 这条管线让模型可用 `“foo”` 命中磁盘 `"foo"`；同时 splice 区间外的字节在
/// `working_lf` → `restored` → `write_back` 链路上**仅**做了 LE 还原与 BOM prepend，
/// 因此 CRLF/BOM 文件被改后仍是 CRLF/BOM。
///
/// 返回 `(disk_text, write_back)` 供调用方做 diff / 写盘；磁盘**不**被本函数触碰。
fn apply_string_edits(
    path_buf: &std::path::Path,
    edits: &[EditOperation],
    user_path: &str,
) -> Result<(String, String), AppError> {
    let disk_text = read_file_utf8(path_buf).map_err(|e| match e {
        AppError::Io(io) if io.kind() == std::io::ErrorKind::InvalidData => AppError::Primitive(
            format!("BinaryFile: `{user_path}` is not valid UTF-8 text; edit only supports text files. Use read for a binary hint or an appropriate tool"),
        ),
        AppError::Primitive(msg) if msg.contains("UTF-8") || msg.contains("invalid utf-8") => {
            AppError::Primitive(format!("BinaryFile: `{user_path}` is not UTF-8 text; edit refused ({msg})"))
        }
        other => other,
    })?;

    let (no_bom, had_bom) = strip_bom(&disk_text);
    let kind = detect_line_ending(no_bom);
    let working_lf: String = normalize_to_lf(no_bom).into_owned();
    let (n_text, n_to_w_map) =
        crate::core::tools::pipeline::edit_normalize::build_normalized_byte_map(&working_lf);

    // 收集 (working_lf 起, working_lf 止, replacement) 区间与来源 edits[i]。
    let mut spans: Vec<PlannedEditSpan> = Vec::new();
    for (idx, op) in edits.iter().enumerate() {
        let seg = parse_segment(op)?;
        let n_old = crate::core::tools::pipeline::edit_normalize::normalize_for_match(seg.old);
        if n_old.is_empty() {
            return Err(AppError::Primitive(format!("edit: edits[{idx}] old_content is empty after normalization (only BOM/zero-width characters); cannot match")));
        }
        let lf_new: String = normalize_to_lf(seg.new).into_owned();

        let mut n_hits: Vec<usize> = n_text
            .match_indices(n_old.as_str())
            .map(|(b, _)| b)
            .collect();
        if n_hits.is_empty() {
            let old_summary = summarize_escape_debug(&n_old);
            if let Some(diag) =
                diagnose_line_prefix_notfound(&n_old, &n_text, &n_to_w_map, &working_lf)
            {
                return Err(AppError::Primitive(format!("NotFound (line_prefix_suspected): edits[{idx}] old_content was not found in `{user_path}`; it appears to include read's {}, which is display-only, not file content. Remove those prefixes and retry; the stripped text matches near line {}. If you just reread the file, use one continuous excerpt from the current read window. old_content summary (escape_debug)={old_summary}", diag.style.label(), diag.hit_line)));
            }
            return Err(AppError::Primitive(format!("NotFound: edits[{idx}] old_content was not found in `{user_path}` after BOM/newline/quote/invisible-character normalization. Expand context if needed. If you just reread the file, use one continuous excerpt from the current read window; otherwise this is usually Stale or text stitched from separate ranges. old_content summary (escape_debug)={old_summary}")));
        }
        if !seg.replace_all && n_hits.len() > 1 {
            let hit_lines = n_hits
                .iter()
                .map(|start| {
                    // `n_text` only normalizes matching-relevant characters and preserves
                    // newlines, so its byte offset gives the user the same line number they
                    // see in a fresh `read`.
                    n_text.as_bytes()[..*start]
                        .iter()
                        .filter(|&&byte| byte == b'\n')
                        .count()
                        + 1
                })
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(AppError::Primitive(format!("Ambiguous: edits[{idx}] old_content occurs {} times in `{user_path}` (matching lines: {hit_lines}); expand context to make it unique. To replace every match, explicitly set replace_all: true", n_hits.len())));
        }
        if !seg.replace_all {
            n_hits.truncate(1);
        }
        for n_start in n_hits {
            let n_end = n_start + n_old.len();
            let w_start = *n_to_w_map.get(n_start).ok_or_else(|| {
                AppError::Primitive(
                    "edit: normalization map start index is out of range".to_string(),
                )
            })?;
            let w_end = *n_to_w_map.get(n_end).ok_or_else(|| {
                AppError::Primitive("edit: normalization map end index is out of range".to_string())
            })?;
            let (start, end) = match seg.mode {
                EditSegmentMode::Replace => (w_start, w_end),
                EditSegmentMode::InsertBefore => (w_start, w_start),
                EditSegmentMode::InsertAfter => (w_end, w_end),
            };
            spans.push(PlannedEditSpan {
                edit_idx: idx,
                start,
                end,
                replacement: lf_new.clone(),
            });
        }
    }

    // 重叠检测：按起点排序；s2 < e1 即拒，s2 == e1（边界相邻）允许。
    spans.sort_by_key(|span| (span.start, span.end, span.edit_idx));
    for w in spans.windows(2) {
        let left = &w[0];
        let right = &w[1];
        let s1 = left.start;
        let e1 = left.end;
        let s2 = right.start;
        let e2 = right.end;
        if s2 < e1 || (s1 == e1 && s1 == s2 && s2 == e2) {
            let left_lines = format_line_range(&working_lf, s1, e1);
            let right_lines = format_line_range(&working_lf, s2, e2);
            let nested_pair = if e2 <= e1 {
                Some((left.edit_idx, right.edit_idx))
            } else if s1 == s2 {
                Some((right.edit_idx, left.edit_idx))
            } else {
                None
            };
            let overlap_hint = if let Some((outer_idx, inner_idx)) = nested_pair {
                format!("Nested spans: edits[{outer_idx}] completely covers edits[{inner_idx}]. This usually means both a larger replacement and its inner replacement were submitted; remove one or merge them first.")
            } else {
                "Both edits cover the same source text. Merge them or use two separate edit calls."
                    .to_string()
            };
            return Err(AppError::Primitive(format!("Overlap: In `{user_path}`, edits[{}] ({left_lines}) overlaps edits[{}] ({right_lines}). {overlap_hint}", left.edit_idx, right.edit_idx)));
        }
    }

    // 在 working_lf 上按降序 splice。
    let mut new_working_lf = working_lf.clone();
    for span in spans.iter().rev() {
        new_working_lf.replace_range(span.start..span.end, &span.replacement);
    }
    let restored = restore_line_endings(kind, &new_working_lf);
    let write_back = if had_bom {
        let mut s = String::with_capacity(restored.len() + 3);
        s.push('\u{FEFF}');
        s.push_str(&restored);
        s
    } else {
        restored.into_owned()
    };
    // fold_curly_quotes 暴露给上层做诊断，本函数链路通过 build_normalized_byte_map 间接消费。
    let _ = fold_curly_quotes;
    Ok((disk_text, write_back))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReadDisplayPrefixStyle {
    CatN,
    Hashline,
}

impl ReadDisplayPrefixStyle {
    fn label(self) -> &'static str {
        match self {
            Self::CatN => " cat -n line prefixes (`  N\\t...`)",
            Self::Hashline => " hashline prefixes (`N#XX:...`)",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LinePrefixDiagnosis {
    style: ReadDisplayPrefixStyle,
    hit_line: usize,
}

fn diagnose_line_prefix_notfound(
    n_old: &str,
    n_text: &str,
    n_to_w_map: &[usize],
    working_lf: &str,
) -> Option<LinePrefixDiagnosis> {
    let mut detected_style: Option<ReadDisplayPrefixStyle> = None;
    let mut stripped = String::with_capacity(n_old.len());
    let mut non_empty_lines = 0usize;

    for line in n_old.split_inclusive('\n') {
        let (body, had_newline) = match line.strip_suffix('\n') {
            Some(body) => (body, true),
            None => (line, false),
        };
        if body.trim().is_empty() {
            stripped.push_str(body);
            if had_newline {
                stripped.push('\n');
            }
            continue;
        }

        let style = detect_read_display_prefix_style(body)?;
        match detected_style {
            None => detected_style = Some(style),
            Some(existing) if existing != style => return None,
            Some(_) => {}
        }

        let content = strip_read_display_prefix(body, style)?;
        stripped.push_str(content);
        if had_newline {
            stripped.push('\n');
        }
        non_empty_lines += 1;
    }

    if non_empty_lines == 0 || stripped.trim().is_empty() {
        return None;
    }

    let n_hit = n_text.match_indices(stripped.as_str()).next()?.0;
    let w_start = *n_to_w_map.get(n_hit)?;
    let hit_line = line_number_for_byte_offset(working_lf, w_start);

    Some(LinePrefixDiagnosis {
        style: detected_style?,
        hit_line,
    })
}

fn detect_read_display_prefix_style(line: &str) -> Option<ReadDisplayPrefixStyle> {
    if cat_n_prefix_re().find(line).is_some_and(|m| m.start() == 0) {
        return Some(ReadDisplayPrefixStyle::CatN);
    }
    if hashline_prefix_re()
        .find(line)
        .is_some_and(|m| m.start() == 0)
    {
        return Some(ReadDisplayPrefixStyle::Hashline);
    }
    None
}

fn strip_read_display_prefix(line: &str, style: ReadDisplayPrefixStyle) -> Option<&str> {
    let regex = match style {
        ReadDisplayPrefixStyle::CatN => cat_n_prefix_re(),
        ReadDisplayPrefixStyle::Hashline => hashline_prefix_re(),
    };
    let m = regex.find(line)?;
    (m.start() == 0).then_some(&line[m.end()..])
}

fn cat_n_prefix_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^[ ]*\d+\t").expect("valid cat -n prefix regex"))
}

fn hashline_prefix_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"^[ ]*\d+#[ZPMQVRWSNKTXJBYH]{2}:").expect("valid hashline prefix regex")
    })
}

fn line_number_for_byte_offset(text: &str, byte_offset: usize) -> usize {
    text.as_bytes()[..byte_offset]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

fn format_line_range(text: &str, start: usize, end: usize) -> String {
    let start_line = line_number_for_byte_offset(text, start);
    let end_probe = end.saturating_sub(1).min(text.len().saturating_sub(1));
    let end_line = line_number_for_byte_offset(text, end_probe);
    if start_line == end_line {
        format!("line {start_line}")
    } else {
        format!("lines {start_line}-{end_line}")
    }
}

fn summarize_escape_debug(text: &str) -> String {
    const EDGE: usize = 80;
    let escaped: String = text.escape_debug().collect();
    let total = escaped.chars().count();
    if total <= EDGE * 2 {
        return format!("\"{}\"", escaped);
    }
    let head: String = escaped.chars().take(EDGE).collect();
    let tail: String = escaped
        .chars()
        .rev()
        .take(EDGE)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("\"{} ... {}\"", head, tail)
}

fn render_edit_audit_detail(err: &AppError) -> String {
    if let AppError::Primitive(inner) = err {
        if inner.starts_with("NotFound (line_prefix_suspected):") {
            if let Some(edit_idx) = extract_edits_index(inner) {
                return format!(
                    "NotFound[line_prefix_suspected] edits[{}]: {}",
                    edit_idx, inner
                );
            }
            return format!("NotFound[line_prefix_suspected]: {}", inner);
        }
    }
    err.to_string()
}

fn extract_edits_index(msg: &str) -> Option<usize> {
    let start = msg.find("edits[")? + "edits[".len();
    let end = start + msg[start..].find(']')?;
    msg[start..end].parse().ok()
}

/// 仅当 `new_content` **新增**了之前不在 `original` 的命中时才触发 confirm。
///
/// 这样「读出含密钥的文件 → 改一行不相关的代码 → 写回」不会反复打扰用户；
/// 只有「edit **引入**了新的敏感片段」才走 confirm。
fn scan_new_content_for_secrets(
    original: &str,
    new_content: &str,
) -> Option<Vec<crate::core::security::secrets::SecretHit>> {
    let new_hits = crate::core::security::secrets::scan(new_content);
    if new_hits.is_empty() {
        return None;
    }
    let original_hits = crate::core::security::secrets::scan(original);
    let original_set: std::collections::HashSet<&str> =
        original_hits.iter().map(|h| h.matched.as_str()).collect();
    let novel: Vec<_> = new_hits
        .into_iter()
        .filter(|h| !original_set.contains(h.matched.as_str()))
        .collect();
    if novel.is_empty() {
        None
    } else {
        Some(novel)
    }
}

/// 行号路径（dispatcher / extension 内部 API 兼容）。沿用旧实现中的逐行修改语义；
/// LLM 主路径**不**走此分支（catalog schema 不暴露 `start_line` / `end_line`）。
fn apply_line_oriented_edits(
    path_buf: &std::path::Path,
    edits: &[EditOperation],
) -> Result<(String, String), AppError> {
    let original = read_file_utf8(path_buf)?;
    let mut lines: Vec<String> = original.lines().map(String::from).collect();
    for edit in edits {
        match edit.operation_type {
            EditOperationType::Replace => {
                if let Some(start_line_val) = edit.start_line {
                    let start = start_line_val as usize;
                    let end = edit.end_line.unwrap_or(start_line_val) as usize;
                    if start < 1 || end > lines.len() || start > end {
                        return Err(AppError::Primitive(format!(
                            "Replace line range is invalid: {start}..{end}"
                        )));
                    }
                    let idx = start - 1;
                    let new_lines: Vec<String> =
                        edit.new_content.lines().map(String::from).collect();
                    for (i, nl) in new_lines.iter().enumerate() {
                        if idx + i < lines.len() {
                            lines[idx + i] = nl.clone();
                        } else {
                            lines.push(nl.clone());
                        }
                    }
                    for i in (idx + new_lines.len())..end {
                        if i < lines.len() {
                            lines[i] = String::new();
                        }
                    }
                }
            }
            EditOperationType::Insert => {
                let at = edit.start_line.unwrap_or(0) as usize;
                if at > lines.len() {
                    return Err(AppError::Primitive(format!(
                        "Insert line is out of range: {at}"
                    )));
                }
                lines.insert(at, edit.new_content.clone());
            }
            EditOperationType::Delete => {
                let start = edit.start_line.unwrap_or(1) as usize;
                let end = edit.end_line.unwrap_or(start as u64) as usize;
                if start < 1 || end > lines.len() || start > end {
                    return Err(AppError::Primitive(format!(
                        "Delete line range is invalid: {start}..{end}"
                    )));
                }
                for _ in 0..=(end - start) {
                    if start <= lines.len() {
                        lines.remove(start - 1);
                    }
                }
            }
        }
    }
    let new_content = lines.join("\n");
    Ok((original, new_content))
}
