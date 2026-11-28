//! # `search_files` Tier1（rg/fd）+ Tier2（rust-fallback）
//!
//! 单工具双实现，遵守同一 schema：
//! - **Tier1**：spawn 系统 `rg` / `fd`，最快路径；
//! - **Tier2**：缺二进制时自动回落到 `ignore::WalkBuilder` + `globset` + `regex`，
//!   默认遵守 `.gitignore`；带墙钟、单文件 5 MiB 上限、二进制嗅探与 deny 剪枝。
//!
//! 详见 `docs/architecture/tools/search_files.md` 与 plan §5–§7。

use super::helpers::{grant_trigger_str, grant_type_str, permission_scope_str};
use super::DefaultPrimitiveExecutor;
use crate::core::permission::{CompiledPathRule, PathRuleMode};
use crate::core::tools::primitive::{
    PrimitiveExecutor, PrimitiveOperation, SearchFileCount, SearchFileMatch, SearchFilesArgs,
    SearchFilesOutput, SearchFilesOutputMode, SearchFilesQuery, SearchFilesResultMode,
    SearchFilesStats, SearchFilesTarget,
};
use crate::infra::audit::{AuditPrimitiveOp, PrimitiveAuditEntry};
use crate::infra::error::AppError;
use crate::infra::platform::find_executable;
use globset::{Glob, GlobSet, GlobSetBuilder};
use ignore::{DirEntry as IgnoreEntry, WalkBuilder};
use regex::RegexBuilder;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::Command;

// 在满核 nextest 门禁下，spawn `rg` 的调度抖动会放大；10s 仍是硬上界，
// 但能避免把极轻量本地搜索误判成超时。
const SEARCH_CONTENT_TIMEOUT_SECS: u64 = 10;
const SEARCH_FILES_TIMEOUT_SECS: u64 = 60;
/// Tier2 单查询墙钟（plan §7.3 冻结值：10s）。
const SEARCH_FALLBACK_TIMEOUT_SECS: u64 = 10;
const SEARCH_CONTENT_DEFAULT_LIMIT: usize = 64;
const SEARCH_FILES_DEFAULT_LIMIT: usize = 128;
const SEARCH_LIMIT_HARD_CAP: usize = 1024;
/// Tier2 单文件大小阈值（plan §7.3 冻结值：5 MiB），超过则跳过并 warning。
const SEARCH_FALLBACK_MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
/// Tier2 二进制嗅探读取的字节数；命中 NUL 即判定为二进制文件并跳过（T9）。
const SEARCH_FALLBACK_BINARY_SNIFF_BYTES: usize = 8 * 1024;
/// 环境变量：覆盖 Tier2 单查询墙钟（毫秒），便于 CI/性能调优（plan §5.6）。
const SEARCH_FALLBACK_DEADLINE_ENV: &str = "PI_SEARCH_TIER2_DEADLINE_MS";

fn resolve_search_limit(args: &SearchFilesArgs) -> Result<Option<usize>, AppError> {
    let limit = match args.head_limit {
        None => Some(match args.target {
            SearchFilesTarget::Content => SEARCH_CONTENT_DEFAULT_LIMIT,
            SearchFilesTarget::Files => SEARCH_FILES_DEFAULT_LIMIT,
        }),
        Some(None) => None,
        Some(Some(0)) => {
            return Err(AppError::Primitive(
                "search_files.head_limit must be 1..=1024 or null; 0 is not accepted".to_string(),
            ));
        }
        Some(Some(n)) if n > SEARCH_LIMIT_HARD_CAP => {
            return Err(AppError::Primitive(format!(
                "search_files.head_limit must be <= {}",
                SEARCH_LIMIT_HARD_CAP
            )));
        }
        Some(Some(n)) => Some(n),
    };
    Ok(limit)
}

fn search_root_and_arg(path: &Path) -> (PathBuf, String) {
    if path.is_dir() {
        return (path.to_path_buf(), ".".to_string());
    }
    let root = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let arg = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    (root, arg)
}

/// rg 默认用 `:` 分隔命中行字段、`-` 分隔上下文行字段，而这两个字符在路径里都合法，
/// 分不清 `a:b.txt:12:...` 是「路径含冒号」还是「第 12 行」。改成 ASCII 单元/记录分隔符
/// 后解析没有歧义，也才谈得上把上下文行归到对应的命中行上。
const RG_FIELD_MATCH_SEP: &str = "\u{1f}";
const RG_FIELD_CONTEXT_SEP: &str = "\u{1e}";

fn parse_rg_match_line(line: &str) -> Option<SearchFileMatch> {
    // The first configured separator identifies the row kind. Context text may
    // itself contain colons or match separators; neither makes it another hit.
    if line.find(RG_FIELD_CONTEXT_SEP).is_some_and(|context_at| {
        line.find(RG_FIELD_MATCH_SEP)
            .is_none_or(|match_at| context_at < match_at)
    }) {
        return None;
    }
    // 分隔符是我们要求 rg 用的，但只要它没照做（旧版本、被 shim 顶替），
    // 按分隔符切就会一条都切不出来 —— 那会以「没有匹配」的样子返回，
    // 比解析失败更糟。切不动就退回 rg 的默认 `:` 格式。
    let sep = if line.contains(RG_FIELD_MATCH_SEP) {
        RG_FIELD_MATCH_SEP
    } else {
        ":"
    };
    let mut parts = line.splitn(4, sep);
    let path = parts.next()?.to_string();
    let line_no = parts.next()?.parse::<u64>().ok()?;
    let _column = parts.next()?;
    let text = parts.next().unwrap_or("").to_string();
    Some(SearchFileMatch {
        path,
        line: line_no,
        text,
        before: Vec::new(),
        after: Vec::new(),
    })
}

/// `path␞line␞text` 的上下文行。
///
/// 没有分隔符时不做退化解析：rg 默认的上下文格式是 `path-line-text`，而 `-` 在路径和
/// 正文里都合法，猜错会把正文当成行号。宁可丢掉上下文，也不要编造。
fn parse_rg_context_line(line: &str) -> Option<String> {
    let mut parts = line.splitn(3, RG_FIELD_CONTEXT_SEP);
    let _path = parts.next()?;
    parts.next()?.parse::<u64>().ok()?;
    Some(parts.next().unwrap_or("").to_string())
}

/// 把 rg 的 `-C` 输出还原成「命中行 + 它前后的上下文」。
///
/// 一条上下文行夹在两个命中行中间时只挂到**前一条**的 `after` 上，不再复制一份到后一条的
/// `before`：命中行按行号有序排列，读的人顺着往下看就能看到那一行，复制只会让输出翻倍。
fn parse_rg_content_output(stdout: &str) -> Vec<SearchFileMatch> {
    let mut matches: Vec<SearchFileMatch> = Vec::new();
    let mut pending_before: Vec<String> = Vec::new();
    let mut open_match: Option<usize> = None;
    for line in stdout.lines() {
        if line == "--" {
            pending_before.clear();
            open_match = None;
            continue;
        }
        if let Some(mut hit) = parse_rg_match_line(line) {
            hit.before = std::mem::take(&mut pending_before);
            matches.push(hit);
            open_match = Some(matches.len() - 1);
            continue;
        }
        if let Some(text) = parse_rg_context_line(line) {
            match open_match {
                Some(idx) => matches[idx].after.push(text),
                None => pending_before.push(text),
            }
        }
    }
    matches
}

fn parse_rg_count_line(line: &str) -> Option<SearchFileCount> {
    let (path, count) = line.rsplit_once(':')?;
    Some(SearchFileCount {
        path: path.to_string(),
        count: count.parse::<u64>().ok()?,
    })
}

fn paginate<T>(
    items: Vec<T>,
    offset: usize,
    limit: Option<usize>,
) -> (Vec<T>, bool, Option<usize>) {
    let total = items.len();
    let start = offset.min(total);
    let end = match limit {
        Some(limit) => (start + limit).min(total),
        None => total,
    };
    let truncated = end < total;
    let page = items.into_iter().skip(start).take(end - start).collect();
    (page, truncated, truncated.then_some(end))
}

fn absolute_result_path(root: &Path, path: &str) -> PathBuf {
    let p = PathBuf::from(path);
    if p.is_absolute() {
        p
    } else {
        root.join(p)
    }
}

#[derive(Clone)]
struct SearchPolicy {
    rules: Vec<CompiledPathRule>,
    mapping: Option<(PathBuf, PathBuf)>,
}

impl SearchPolicy {
    fn denied_canonical(&self, path: &Path) -> bool {
        let denied = |p: &Path| self.rules.iter().any(|r| r.matches_canonical(p));
        denied(path)
            || self.mapping.as_ref().is_some_and(|(tree, source)| {
                path.strip_prefix(tree).is_ok_and(|rel| {
                    denied(
                        &crate::core::permission::gate::canonicalize_with_existing_ancestor(
                            &source.join(rel),
                        ),
                    )
                })
            })
    }

    fn filter<T>(
        &self,
        root: &Path,
        mut items: Vec<T>,
        name: impl Fn(&T) -> &str,
    ) -> (Vec<T>, usize) {
        let before = items.len();
        items.retain(|item| {
            let abs = crate::core::permission::gate::canonicalize_with_existing_ancestor(
                &absolute_result_path(root, name(item)),
            );
            abs.starts_with(root) && !self.denied_canonical(&abs)
        });
        let skipped = before - items.len();
        (items, skipped)
    }
}

// A source checkout may have changed since Git created the worker checkout. Its
// lexical subtree alone is not proof of disjointness if an entry is an alias.
// Inspect directory entries only (never follow links); uncertainty retains mapping.
fn source_range_is_literal(range: &Path, started: Instant) -> bool {
    match range.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
        Err(_) => return false,
        Ok(meta) if meta.is_file() => return true,
        Ok(meta) if !meta.is_dir() => return false,
        _ => (),
    }
    WalkBuilder::new(range)
        .standard_filters(false)
        .follow_links(false)
        .build()
        .all(|entry| {
            started.elapsed() < Duration::from_millis(100)
                && entry.is_ok_and(|e| e.file_type().is_some_and(|t| t.is_dir() || t.is_file()))
        })
}

fn search_files_query(
    args: &SearchFilesArgs,
    path: &Path,
    limit: Option<usize>,
    output_mode: Option<SearchFilesOutputMode>,
) -> SearchFilesQuery {
    let query_glob = non_empty_optional_string(args.glob.as_deref());
    let query_file_type = non_empty_optional_string(args.file_type.as_deref());
    SearchFilesQuery {
        pattern: args.pattern.clone(),
        target: args.target,
        path: path.to_string_lossy().into_owned(),
        glob: if args.target == SearchFilesTarget::Files {
            None
        } else {
            query_glob
        },
        file_type: if args.target == SearchFilesTarget::Files {
            None
        } else {
            query_file_type
        },
        output_mode,
        head_limit: limit,
        offset: args.offset,
        case_insensitive: if args.target == SearchFilesTarget::Files {
            false
        } else {
            args.case_insensitive
        },
        include_hidden: args.include_hidden,
    }
}

fn fallback_warning(warnings: &mut Vec<String>) {
    warnings.push(
        "implementation=tier2 rust-fallback; regex dialect is Rust regex and may differ from ripgrep; .gitignore/.ignore are respected by default"
            .to_string(),
    );
}

fn tier1_warning(warnings: &mut Vec<String>) {
    warnings.push("implementation=tier1 rg/fd".to_owned());
}

fn non_empty_optional_str(value: Option<&str>) -> Option<&str> {
    value.filter(|s| !s.trim().is_empty())
}

fn non_empty_optional_string(value: Option<&str>) -> Option<String> {
    non_empty_optional_str(value).map(str::to_string)
}

fn normalize_rel_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

fn build_globset(pattern: &str) -> Result<GlobSet, AppError> {
    let mut builder = GlobSetBuilder::new();
    builder.add(Glob::new(pattern).map_err(|e| AppError::Primitive(e.to_string()))?);
    if !pattern.contains('/') && !pattern.contains('\\') {
        let recursive = format!("**/{}", pattern);
        builder.add(Glob::new(&recursive).map_err(|e| AppError::Primitive(e.to_string()))?);
    }
    builder
        .build()
        .map_err(|e| AppError::Primitive(e.to_string()))
}

fn file_type_extension(file_type: &str) -> Option<&'static str> {
    match file_type.to_ascii_lowercase().as_str() {
        "rust" | "rs" => Some("rs"),
        "javascript" | "js" => Some("js"),
        "typescript" | "ts" => Some("ts"),
        "python" | "py" => Some("py"),
        "markdown" | "md" => Some("md"),
        "toml" => Some("toml"),
        "json" => Some("json"),
        "yaml" | "yml" => Some("yml"),
        _ => None,
    }
}

fn matches_file_type(path: &Path, file_type: Option<&str>, warnings: &mut Vec<String>) -> bool {
    let Some(file_type) = file_type else {
        return true;
    };
    let Some(expected) = file_type_extension(file_type) else {
        warnings.push(format!(
            "tier2 ignored unsupported file_type={}; filtering by type was not applied",
            file_type
        ));
        return true;
    };
    let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    if expected == "yml" {
        ext.eq_ignore_ascii_case("yml") || ext.eq_ignore_ascii_case("yaml")
    } else {
        ext.eq_ignore_ascii_case(expected)
    }
}

/// 计算 Tier2 单查询墙钟；独立 CLI 可用 `PI_SEARCH_TIER2_DEADLINE_MS` 覆盖默认 10s。
fn fallback_deadline() -> Duration {
    if crate::infra::config::saved_configuration_only() {
        return Duration::from_secs(SEARCH_FALLBACK_TIMEOUT_SECS);
    }
    if let Some(ms) = std::env::var(SEARCH_FALLBACK_DEADLINE_ENV)
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
    {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(SEARCH_FALLBACK_TIMEOUT_SECS)
}

/// 是否触达 Tier2 墙钟；命中后调用方应 `truncated=true` 并写 warning，不返回错误。
fn fallback_deadline_hit(started: Instant, deadline: Duration) -> bool {
    started.elapsed() >= deadline
}

fn fallback_timeout_warning(warnings: &mut Vec<String>, deadline: Duration) {
    if crate::infra::config::saved_configuration_only() {
        warnings.push(format!(
            "tier2 wall-clock budget {}ms exhausted; result truncated. Narrow path/glob/file_type before retrying.",
            deadline.as_millis()
        ));
        return;
    }
    warnings.push(format!(
        "tier2 wall-clock budget {}ms exhausted; result truncated. Override with {}=<ms>, or narrow path/glob/file_type before retrying.",
        deadline.as_millis(),
        SEARCH_FALLBACK_DEADLINE_ENV
    ));
}

/// 用 `ignore::WalkBuilder` 列举授权根下的候选文件。
///
/// - 默认遵守 `.gitignore`/`.ignore`/`.git/info/exclude`。
/// - `filter_entry` 阶段对 deny 路径剪枝：拒绝目录直接不递归，避免越权 IO。
/// - Filter names before touching file contents. Listing does not depend on file size.
fn collect_fallback_files(
    root: &Path,
    path: &Path,
    args: &SearchFilesArgs,
    policy: &SearchPolicy,
    started: Instant,
    deadline: Duration,
    warnings: &mut Vec<String>,
) -> Result<Vec<(String, PathBuf)>, AppError> {
    let globset = match args.target {
        SearchFilesTarget::Files => Some(build_globset(&args.pattern)?),
        SearchFilesTarget::Content => non_empty_optional_str(args.glob.as_deref())
            .map(build_globset)
            .transpose()?,
    };
    if fallback_deadline_hit(started, deadline) {
        return Ok(Vec::new());
    }
    let mut builder = WalkBuilder::new(path);
    builder
        .standard_filters(true)
        .hidden(!args.include_hidden)
        .follow_links(false);
    let policy = policy.clone();
    let pruned = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let pruned_for_filter = Arc::clone(&pruned);
    builder.filter_entry(move |entry: &IgnoreEntry| {
        if fallback_deadline_hit(started, deadline) {
            // Yield the entry so the outer loop breaks instead of silently rejecting
            // all remaining siblings inside the iterator.
            return true;
        }
        if policy.denied_canonical(entry.path()) {
            pruned_for_filter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return false;
        }
        true
    });

    let mut files = Vec::new();
    for result in builder.build() {
        if fallback_deadline_hit(started, deadline) {
            break;
        }
        let entry = match result {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let Some(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let abs = entry.path().to_path_buf();
        let extension_filter = (args.target == SearchFilesTarget::Content)
            .then_some(non_empty_optional_str(args.file_type.as_deref()))
            .flatten();
        if !matches_file_type(&abs, extension_filter, warnings) {
            continue;
        }
        let rel = abs.strip_prefix(root).unwrap_or(&abs).to_path_buf();
        let rel_str = normalize_rel_path(&rel);
        if globset
            .as_ref()
            .is_some_and(|globset| !globset.is_match(&rel_str))
        {
            continue;
        }
        files.push((rel_str, abs));
    }
    let pruned_count = pruned.load(std::sync::atomic::Ordering::Relaxed);
    if pruned_count > 0 {
        warnings.push(format!(
            "skipped {} paths due to read deny (tier2 pruned at filter_entry)",
            pruned_count
        ));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

/// Tier2 主入口：在阻塞线程上执行（由调用方包裹 `spawn_blocking`）。
///
/// 关键约束：
/// - 墙钟超时：截断 + warning，**不返回 Err**（plan §5.6）。
/// - regex 编译失败：返回空命中集 + warning，**不 panic / 不 Err**（T8 lookaround / back-ref）。
/// - deny 已在 `collect_fallback_files` 的 `filter_entry` 阶段剪枝；此处是叶子复检，避免越权 IO。
fn search_files_fallback(
    args: SearchFilesArgs,
    root: PathBuf,
    path: PathBuf,
    limit: Option<usize>,
    policy: SearchPolicy,
    started: Instant,
) -> Result<SearchFilesOutput, AppError> {
    let mut warnings = Vec::new();
    fallback_warning(&mut warnings);
    let deadline = fallback_deadline();
    let candidates = collect_fallback_files(
        &root,
        &path,
        &args,
        &policy,
        started,
        deadline,
        &mut warnings,
    )?;

    match args.target {
        SearchFilesTarget::Files => {
            let files = candidates
                .into_iter()
                .map(|(rel, _)| rel)
                .collect::<Vec<_>>();
            let scanned = files.len();
            let (files, mut truncated, next_offset) = paginate(files, args.offset, limit);
            if fallback_deadline_hit(started, deadline) {
                truncated = true;
                fallback_timeout_warning(&mut warnings, deadline);
            }
            Ok(SearchFilesOutput {
                mode: SearchFilesResultMode::Files,
                query: search_files_query(&args, &path, limit, None),
                files: Some(files),
                matches: None,
                counts: None,
                stats: SearchFilesStats {
                    scanned_files: scanned,
                    elapsed_ms: started.elapsed().as_millis(),
                },
                truncated,
                next_offset,
                warnings,
            })
        }
        SearchFilesTarget::Content => {
            let regex = match RegexBuilder::new(&args.pattern)
                .case_insensitive(args.case_insensitive)
                .build()
            {
                Ok(re) => Some(re),
                Err(e) => {
                    warnings.push(format!(
                        "tier2 unsupported regex (likely lookaround/back-reference): {}; returning empty match set",
                        e
                    ));
                    None
                }
            };
            if args.context.is_some_and(|context| context > 0)
                && args.output_mode == SearchFilesOutputMode::Content
            {
                warnings.push(
                    "tier2 does not currently include before/after context lines".to_string(),
                );
            }
            let mut files = Vec::new();
            let mut counts = Vec::new();
            let mut matches = Vec::new();
            let mut scanned = 0;
            let mut unreadable = 0;
            if let Some(regex) = regex {
                for (rel, abs) in candidates {
                    if fallback_deadline_hit(started, deadline) {
                        break;
                    }
                    if policy.denied_canonical(&abs) {
                        continue;
                    }
                    let mut count = 0;
                    let previous_matches = matches.len();
                    let visited = visit_text_lines(
                        &abs,
                        started,
                        deadline,
                        &mut warnings,
                        |line_no, line| {
                            if !regex.is_match(line) {
                                return true;
                            }
                            count += 1;
                            if args.output_mode == SearchFilesOutputMode::Content {
                                matches.push(SearchFileMatch {
                                    path: rel.clone(),
                                    line: line_no,
                                    text: line.trim_end_matches(['\r', '\n']).to_owned(),
                                    before: Vec::new(),
                                    after: Vec::new(),
                                });
                            }
                            args.output_mode != SearchFilesOutputMode::FilesWithMatches
                        },
                    );
                    if visited.is_err() {
                        matches.truncate(previous_matches);
                        unreadable += 1;
                        continue;
                    }
                    scanned += 1;
                    if count > 0 {
                        match args.output_mode {
                            SearchFilesOutputMode::FilesWithMatches => files.push(rel),
                            SearchFilesOutputMode::Count => {
                                counts.push(SearchFileCount { path: rel, count })
                            }
                            SearchFilesOutputMode::Content => (),
                        }
                    }
                }
            }
            if unreadable > 0 {
                warnings.push(format!("skipped {unreadable} unreadable files"));
            }
            let (mode, files, counts, matches, truncated, next_offset) = match args.output_mode {
                SearchFilesOutputMode::FilesWithMatches => {
                    let (page, t, n) = paginate(files, args.offset, limit);
                    (
                        SearchFilesResultMode::ContentFiles,
                        Some(page),
                        None,
                        None,
                        t,
                        n,
                    )
                }
                SearchFilesOutputMode::Count => {
                    let (page, t, n) = paginate(counts, args.offset, limit);
                    (
                        SearchFilesResultMode::ContentCount,
                        None,
                        Some(page),
                        None,
                        t,
                        n,
                    )
                }
                SearchFilesOutputMode::Content => {
                    let (page, t, n) = paginate(matches, args.offset, limit);
                    (
                        SearchFilesResultMode::ContentLines,
                        None,
                        None,
                        Some(page),
                        t,
                        n,
                    )
                }
            };
            let timed_out = fallback_deadline_hit(started, deadline);
            if timed_out {
                fallback_timeout_warning(&mut warnings, deadline);
            }
            Ok(SearchFilesOutput {
                mode,
                query: search_files_query(&args, &path, limit, Some(args.output_mode)),
                files,
                counts,
                matches,
                truncated: truncated || timed_out,
                next_offset,
                warnings,
                stats: SearchFilesStats {
                    scanned_files: scanned,
                    elapsed_ms: started.elapsed().as_millis(),
                },
            })
        }
    }
}

fn visit_text_lines(
    path: &Path,
    started: Instant,
    deadline: Duration,
    warnings: &mut Vec<String>,
    mut visitor: impl FnMut(u64, &str) -> bool,
) -> Result<(), AppError> {
    let file = crate::infra::platform::open_no_follow(path)?;
    if !crate::infra::platform::handle_at_path(&file, path)? {
        return Err(std::io::Error::other("search candidate changed before open").into());
    }
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Ok(());
    }
    if meta.len() > SEARCH_FALLBACK_MAX_FILE_BYTES {
        if !warnings.iter().any(|w| w.contains("files larger than")) {
            warnings.push(format!(
                "tier2 skipped files larger than {} bytes",
                SEARCH_FALLBACK_MAX_FILE_BYTES
            ));
        }
        return Ok(());
    }
    let mut reader = std::io::BufReader::with_capacity(
        SEARCH_FALLBACK_BINARY_SNIFF_BYTES,
        file.take(SEARCH_FALLBACK_MAX_FILE_BYTES),
    );
    if reader.fill_buf()?.contains(&0) {
        if !warnings.iter().any(|w| w.contains("binary files")) {
            warnings.push("tier2 skipped binary files (NUL byte detected)".into());
        }
        return Ok(());
    }
    let mut buf = Vec::new();
    let mut line_no = 1;
    while !fallback_deadline_hit(started, deadline) {
        buf.clear();
        if reader.read_until(b'\n', &mut buf)? == 0
            || !visitor(line_no, &String::from_utf8_lossy(&buf))
        {
            break;
        }
        line_no += 1;
    }
    Ok(())
}

pub(super) async fn search_files_impl(
    executor: &DefaultPrimitiveExecutor,
    args: SearchFilesArgs,
    plugin_id: &str,
) -> Result<SearchFilesOutput, AppError> {
    if args.pattern.trim().is_empty() {
        return Err(AppError::Primitive(
            "search_files.pattern is required".to_string(),
        ));
    }

    let started = Instant::now();
    let requested_path = args.path.clone().unwrap_or_else(|| ".".to_string());
    if let Some(err) = super::helpers::url_like_fs_miss(&requested_path) {
        return Err(err);
    }
    let (path_buf, scope, grant) = executor
        .gate_check_path(PrimitiveOperation::Read, &requested_path, plugin_id)
        .await?;
    std::fs::metadata(&path_buf).map_err(|e| {
        AppError::Primitive(format!("search_files path {}: {e}", path_buf.display()))
    })?;
    let (root, search_arg) = search_root_and_arg(&path_buf);
    let limit = resolve_search_limit(&args)?;
    let rules: Vec<_> = executor
        .gate
        .compiled_path_rules()
        .into_iter()
        .filter(|r| r.mode() == PathRuleMode::Deny)
        .collect();
    let mapping = executor
        .gate
        .search_source_mapping()
        .filter(|(tree, source)| {
            if rules.is_empty() {
                return false;
            }
            let range = if let Ok(relative) = path_buf.strip_prefix(tree) {
                source.join(relative)
            } else if tree.starts_with(&path_buf) {
                source.clone()
            } else {
                return false;
            };
            let canonical =
                crate::core::permission::gate::canonicalize_with_existing_ancestor(&range);
            rules
                .iter()
                .any(|rule| rule.may_intersect(&range) || rule.may_intersect(&canonical))
                || !source_range_is_literal(&range, started)
        });
    let deny_rules = SearchPolicy { rules, mapping };
    let mut warnings = Vec::new();

    let environment = executor.child_environment();
    let search_command = |names: &[&str]| {
        // Do not give an external search process a tree that may contain denied files.
        // A Worker also needs per-entry source-checkout mapping.
        if deny_rules.mapping.is_some()
            || deny_rules.rules.iter().any(|r| r.may_intersect(&path_buf))
            || (args.target == SearchFilesTarget::Files && !path_buf.is_dir())
        {
            return None;
        }
        let program = match &environment {
            Some(snapshot) => snapshot.find_executable(names, &root),
            None => find_executable(names),
        }?;
        let mut command = Command::new(program);
        if let Some(snapshot) = &environment {
            snapshot.apply(command.as_std_mut());
        }
        Some(command)
    };
    let output = match args.target {
        SearchFilesTarget::Files => {
            if let Some(mut cmd) = search_command(&["fd", "fdfind"]) {
                tier1_warning(&mut warnings);
                cmd.arg("--color=never")
                    .arg("--type")
                    .arg("f")
                    .arg("--glob");
                if args.include_hidden {
                    cmd.arg("--hidden");
                }
                cmd.arg("--")
                    .arg(&args.pattern)
                    .arg(&search_arg)
                    .current_dir(&root)
                    .kill_on_drop(true);
                let output = executor
                    .run_search_command(cmd, SEARCH_FILES_TIMEOUT_SECS)
                    .await?;
                if !output.status.success() {
                    return Err(AppError::Primitive(
                        String::from_utf8_lossy(&output.stderr).trim().to_string(),
                    ));
                }
                let files = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let (files, skipped) = deny_rules.filter(&root, files, String::as_str);
                if skipped > 0 {
                    warnings.push(format!("skipped {} paths due to read deny", skipped));
                }
                let scanned = files.len();
                let (files, truncated, next_offset) = paginate(files, args.offset, limit);
                SearchFilesOutput {
                    mode: SearchFilesResultMode::Files,
                    query: search_files_query(&args, &path_buf, limit, None),
                    files: Some(files),
                    matches: None,
                    counts: None,
                    stats: SearchFilesStats {
                        scanned_files: scanned,
                        elapsed_ms: started.elapsed().as_millis(),
                    },
                    truncated,
                    next_offset,
                    warnings,
                }
            } else {
                let args = args.clone();
                let root = root.clone();
                let path_buf = path_buf.clone();
                let deny_rules = deny_rules.clone();
                tokio::task::spawn_blocking(move || {
                    search_files_fallback(args, root, path_buf, limit, deny_rules, started)
                })
                .await
                .map_err(|e| AppError::Primitive(e.to_string()))??
            }
        }
        SearchFilesTarget::Content => {
            if let Some(mut cmd) = search_command(&["rg", "ripgrep"]) {
                tier1_warning(&mut warnings);
                cmd.arg("--no-config").arg("--color=never");
                match args.output_mode {
                    SearchFilesOutputMode::FilesWithMatches => {
                        cmd.arg("--files-with-matches");
                    }
                    SearchFilesOutputMode::Count => {
                        cmd.arg("--count");
                    }
                    SearchFilesOutputMode::Content => {
                        cmd.arg("--line-number")
                            .arg("--column")
                            .arg("--with-filename")
                            .arg("--no-heading")
                            .arg("--max-columns")
                            .arg("500")
                            .arg("--field-match-separator")
                            .arg(RG_FIELD_MATCH_SEP)
                            .arg("--field-context-separator")
                            .arg(RG_FIELD_CONTEXT_SEP);
                        if let Some(context) = args.context.filter(|context| *context > 0) {
                            cmd.arg("-C").arg(context.to_string());
                        }
                    }
                }
                if args.case_insensitive {
                    cmd.arg("-i");
                }
                if args.include_hidden {
                    cmd.arg("--hidden");
                }
                if let Some(glob) = non_empty_optional_str(args.glob.as_deref()) {
                    cmd.arg("--glob").arg(glob);
                }
                if let Some(file_type) = non_empty_optional_str(args.file_type.as_deref()) {
                    cmd.arg("--type").arg(file_type);
                }
                cmd.arg("--")
                    .arg(&args.pattern)
                    .arg(&search_arg)
                    .current_dir(&root)
                    .kill_on_drop(true);
                let output = executor
                    .run_search_command(cmd, SEARCH_CONTENT_TIMEOUT_SECS)
                    .await?;
                let exit = output.status.code().unwrap_or(-1);
                if exit > 1 {
                    return Err(AppError::Primitive(
                        String::from_utf8_lossy(&output.stderr).trim().to_string(),
                    ));
                }
                let stdout = String::from_utf8_lossy(&output.stdout);
                match args.output_mode {
                    SearchFilesOutputMode::FilesWithMatches => {
                        let files = stdout
                            .lines()
                            .filter(|line| !line.trim().is_empty())
                            .map(str::to_string)
                            .collect::<Vec<_>>();
                        let (files, skipped) = deny_rules.filter(&root, files, String::as_str);
                        if skipped > 0 {
                            warnings.push(format!("skipped {} paths due to read deny", skipped));
                        }
                        let scanned = files.len();
                        let (files, truncated, next_offset) = paginate(files, args.offset, limit);
                        SearchFilesOutput {
                            mode: SearchFilesResultMode::ContentFiles,
                            query: search_files_query(
                                &args,
                                &path_buf,
                                limit,
                                Some(args.output_mode),
                            ),
                            files: Some(files),
                            matches: None,
                            counts: None,
                            stats: SearchFilesStats {
                                scanned_files: scanned,
                                elapsed_ms: started.elapsed().as_millis(),
                            },
                            truncated,
                            next_offset,
                            warnings,
                        }
                    }
                    SearchFilesOutputMode::Count => {
                        let counts = stdout
                            .lines()
                            .filter_map(parse_rg_count_line)
                            .collect::<Vec<_>>();
                        let (counts, skipped) = deny_rules.filter(&root, counts, |item| &item.path);
                        if skipped > 0 {
                            warnings.push(format!("skipped {} paths due to read deny", skipped));
                        }
                        let scanned = counts.len();
                        let (counts, truncated, next_offset) = paginate(counts, args.offset, limit);
                        SearchFilesOutput {
                            mode: SearchFilesResultMode::ContentCount,
                            query: search_files_query(
                                &args,
                                &path_buf,
                                limit,
                                Some(args.output_mode),
                            ),
                            files: None,
                            matches: None,
                            counts: Some(counts),
                            stats: SearchFilesStats {
                                scanned_files: scanned,
                                elapsed_ms: started.elapsed().as_millis(),
                            },
                            truncated,
                            next_offset,
                            warnings,
                        }
                    }
                    SearchFilesOutputMode::Content => {
                        let matches = parse_rg_content_output(&stdout);
                        let (matches, skipped) =
                            deny_rules.filter(&root, matches, |item| &item.path);
                        if skipped > 0 {
                            warnings.push(format!("skipped {} paths due to read deny", skipped));
                        }
                        let scanned = matches.len();
                        let (matches, truncated, next_offset) =
                            paginate(matches, args.offset, limit);
                        SearchFilesOutput {
                            mode: SearchFilesResultMode::ContentLines,
                            query: search_files_query(
                                &args,
                                &path_buf,
                                limit,
                                Some(args.output_mode),
                            ),
                            files: None,
                            matches: Some(matches),
                            counts: None,
                            stats: SearchFilesStats {
                                scanned_files: scanned,
                                elapsed_ms: started.elapsed().as_millis(),
                            },
                            truncated,
                            next_offset,
                            warnings,
                        }
                    }
                }
            } else {
                let args = args.clone();
                let root = root.clone();
                let path_buf = path_buf.clone();
                let deny_rules = deny_rules.clone();
                tokio::task::spawn_blocking(move || {
                    search_files_fallback(args, root, path_buf, limit, deny_rules, started)
                })
                .await
                .map_err(|e| AppError::Primitive(e.to_string()))??
            }
        }
    };

    executor.audit.record_primitive(PrimitiveAuditEntry {
        operation: AuditPrimitiveOp::Read,
        path_or_cmd: format!("search_files {}", requested_path),
        plugin_id: plugin_id.to_string(),
        user_approved: true,
        success: true,
        detail: Some(format!(
            "mode={:?} truncated={}",
            output.mode, output.truncated
        )),
        permission_scope: Some(permission_scope_str(scope)),
        grant_type: Some(grant_type_str(grant.grant_type)),
        grant_trigger: Some(grant_trigger_str(grant.trigger)),
    });

    Ok(output)
}

#[cfg(test)]
#[path = "tests/search_test.rs"]
mod tests;
