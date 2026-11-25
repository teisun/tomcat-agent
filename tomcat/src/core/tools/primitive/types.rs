//! # 4 原语执行引擎 Trait 与类型（与 design CODE_BLOCK_P1_006 一致）

use std::path::PathBuf;

use crate::infra::error::AppError;
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use tokio_util::sync::CancellationToken;

/// Join relative filesystem inputs to a session directory, without granting access or
/// changing home/URL semantics. Canonicalization remains at the existing permission gate.
pub(crate) fn path_in_session(path: &str, cwd: Option<&std::path::Path>) -> PathBuf {
    match cwd {
        Some(cwd)
            if !path.is_empty()
                && !path.starts_with('~')
                && !crate::core::permission::is_url_like(path)
                && !std::path::Path::new(path).is_absolute() =>
        {
            cwd.join(path)
        }
        _ => PathBuf::from(path),
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiffTag {
    Add,
    Del,
    Ctx,
    /// 连续未改动区域的省略标记。`text` 说明省略了多少行；
    /// 这不是文件内容，故没有行号。
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffLine {
    pub tag: DiffTag,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_line: Option<u32>,
    /// Number of unchanged source lines omitted by a `gap` row.
    ///
    /// `text` remains a human-readable fallback for historical transcripts, but consumers
    /// must use this structured field when it is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_lines: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteFileResult {
    pub path: String,
    pub written: bool,
    /// T2-P0-016 PR-G：实际写入磁盘的字节数（已含 LF 规范化）。
    /// 为兼容历史调用方默认 `0`；编排层可据此渲染回执。
    #[serde(default)]
    pub bytes_written: u64,
    /// T2-P0-016 PR-G：覆盖写时的 unified-style diff 摘要（相对写前快照），
    /// 新建文件场景为 `None`；同样为兼容默认 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_hint: Option<String>,
    /// transcript UI 用的逐行 diff 统计，缺省时表示未发生写入或调用方不关心。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    /// transcript UI 用的逐行 diff 统计，缺省时表示未发生写入或调用方不关心。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// transcript / IDE diff 展示复用的结构化逐行 diff。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Vec<FileDiffLine>>,
    /// diff 因渲染预算被截断；`diff` 仍是可安全显示的前缀。
    #[serde(default, skip_serializing_if = "is_false")]
    pub diff_truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditFileResult {
    pub path: String,
    pub applied: bool,
    /// transcript UI 用的逐行 diff 统计，缺省时表示未发生写入或调用方不关心。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    /// transcript UI 用的逐行 diff 统计，缺省时表示未发生写入或调用方不关心。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// transcript / IDE diff 展示复用的结构化逐行 diff。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Vec<FileDiffLine>>,
    /// diff 因渲染预算被截断；`diff` 仍是可安全显示的前缀。
    #[serde(default, skip_serializing_if = "is_false")]
    pub diff_truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BashExecutionState {
    #[default]
    Finished,
    RunningInBackground,
    Stopped,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BashNextAction {
    pub when: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BashResult {
    pub stdout: String,
    pub stderr: String,
    #[serde(rename = "code")]
    pub exit_code: i32,
    #[serde(default)]
    pub state: BashExecutionState,
    #[serde(default)]
    pub foreground_wait_expired: bool,
    #[serde(default)]
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_path: Option<String>,
    #[serde(default)]
    pub recent_output: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_actions: Vec<BashNextAction>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persisted_output_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchFilesTarget {
    #[default]
    Content,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchFilesOutputMode {
    Content,
    #[default]
    FilesWithMatches,
    Count,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchFilesResultMode {
    ContentFiles,
    ContentLines,
    ContentCount,
    Files,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilesArgs {
    pub pattern: String,
    #[serde(default)]
    pub target: SearchFilesTarget,
    pub path: Option<String>,
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub glob: Option<String>,
    #[serde(default, rename = "type", deserialize_with = "empty_string_as_none")]
    pub file_type: Option<String>,
    // 工具 schema 给模型的是 snake_case，这个结构体序列化用 camelCase：多词字段必须两种
    // 拼法都收，否则模型传的 `output_mode` 会被静默丢弃、悄悄退回默认值。
    #[serde(default, alias = "output_mode")]
    pub output_mode: SearchFilesOutputMode,
    pub context: Option<usize>,
    /// `None` = schema field omitted (use target default);
    /// `Some(None)` = explicit JSON null (unlimited);
    /// `Some(Some(n))` = explicit limit.
    #[serde(default, alias = "head_limit")]
    pub head_limit: Option<Option<usize>>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default, alias = "case_insensitive")]
    pub case_insensitive: bool,
    #[serde(default, alias = "include_hidden")]
    pub include_hidden: bool,
}

fn empty_string_as_none<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value.filter(|s| !s.trim().is_empty()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilesQuery {
    pub pattern: String,
    pub target: SearchFilesTarget,
    pub path: String,
    pub glob: Option<String>,
    #[serde(rename = "type")]
    pub file_type: Option<String>,
    pub output_mode: Option<SearchFilesOutputMode>,
    pub head_limit: Option<usize>,
    pub offset: usize,
    pub case_insensitive: bool,
    pub include_hidden: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFileMatch {
    pub path: String,
    pub line: u64,
    pub text: String,
    pub before: Vec<String>,
    pub after: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFileCount {
    pub path: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilesStats {
    pub scanned_files: usize,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilesOutput {
    pub mode: SearchFilesResultMode,
    pub query: SearchFilesQuery,
    pub files: Option<Vec<String>>,
    pub matches: Option<Vec<SearchFileMatch>>,
    pub counts: Option<Vec<SearchFileCount>>,
    pub stats: SearchFilesStats,
    pub truncated: bool,
    pub next_offset: Option<usize>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditOperation {
    pub operation_type: EditOperationType,
    pub start_line: Option<u64>,
    pub end_line: Option<u64>,
    pub old_content: Option<String>,
    pub new_content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum EditOperationType {
    Replace,
    Insert,
    Delete,
}

/// 解析后的 hashline_edit 段（T2-P0-017 Phase3 / PR-M）。
///
/// `tool_exec` 在调用 `PrimitiveExecutor::hashline_edit` 之前把 JSON
/// `{ op, pos, end?, lines }` 解析成本结构。算法见 [`crate::core::tools::primitive::executor::hashline_edit`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashlineSegment {
    pub op: HashlineOp,
    pub start_line: u64,
    pub start_hash: String,
    pub end_line: u64,
    pub end_hash: String,
    pub lines: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashlineOp {
    Replace,
    Insert,
    Delete,
}

impl HashlineSegment {
    /// 解析 `<line_no>#<2char>` 锚点；非法格式 → 结构化错误。
    pub fn parse_anchor(s: &str, ctx_idx: usize, field: &str) -> Result<(u64, String), AppError> {
        let (line_str, hash_str) = s.split_once('#').ok_or_else(|| {
            AppError::Primitive(format!("hashline_edit: edits[{ctx_idx}].{field} anchor must be `<line>#<2char>`; received `{s}`"))
        })?;
        let line_no: u64 = line_str.trim().parse().map_err(|_| {
            AppError::Primitive(format!("hashline_edit: edits[{ctx_idx}].{field} line number `{line_str}` is not a valid positive integer"))
        })?;
        if line_no == 0 {
            return Err(AppError::Primitive(format!(
                "hashline_edit: edits[{ctx_idx}].{field} line number must be >= 1"
            )));
        }
        let hash = hash_str.trim().to_string();
        if hash.chars().count() != 2 {
            return Err(AppError::Primitive(format!("hashline_edit: edits[{ctx_idx}].{field} hash must contain 2 characters; received `{hash}`")));
        }
        Ok((line_no, hash))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum PrimitiveOperation {
    Read,
    Write,
    Edit,
    Bash,
}

// ─── PR-RJ（T3-a）`read` 工具输出 schema：discriminated union ───────────────

/// PR-RJ（T3-a）`read` 工具的结构化返回值，承载 4 种语义：
///
/// - `Text`：常规文本路径（含 `cat -n` 行号、截断尾注）；
/// - `Image`：路由到图片 MIME（PNG/JPEG/GIF/WebP）→ inline base64，wire 翻译时
///   注入下一条 `user` 消息的 `Parts`（详见 `read.md` §4.2 的 OpenAI tool→user 注入边界）；
/// - `Pdf`：与 `Image` 同形态，仅 MIME = `application/pdf`；
/// - `FileUnchanged`：来自 `tool_exec` 的 dedup 短路（§3.2，节省整段 base64 / 内容 token）。
///
/// 注意：`primitive::read` 实现**只**会构造 `Text` / `Image` / `Pdf`；`FileUnchanged`
/// 由 [`crate::core::agent_loop::tool_exec`] 在调 primitive 之前的 dedup 路径上构造，
/// 之所以挂在同一 enum 里是为了让 wire 翻译层（T3-c）单口处理「这次工具结果该怎么进消息」。
#[derive(Debug, Clone, PartialEq)]
pub enum ReadResult {
    Text(ReadTextResult),
    Image(ReadBinaryResult),
    Pdf(ReadBinaryResult),
    FileUnchanged { path: PathBuf },
}

/// 文本路径返回载荷。
#[derive(Debug, Clone, PartialEq)]
pub struct ReadTextResult {
    /// 已经按 `line_numbers` 渲染好、且追加过截断尾注的最终字符串；
    /// `tool_exec` 直接当作 tool message 的 string content。
    pub content: String,
    /// 本次返回窗口的 1-based 起始行号。
    pub start_line: u64,
    /// 实际返回的行数（≤ `limit`）。
    pub num_lines: u64,
    /// 是否做了截断（达到 `limit`，或命中后读预算护栏）。
    pub truncated: bool,
    /// 截断时的剩余行数（`!truncated` 时为 0）。
    /// 命中后读预算护栏时，执行器会提前停止，不再扫完整个请求窗口，因此这里为 0。
    pub remaining_lines: u64,
}

/// 图片 / PDF / 其他二进制 inline 载荷（共结构）。
///
/// **不**在 primitive 阶段读字节 + 编 base64：T3 设计把读盘 + base64 全部委托给
/// [`crate::core::llm::types::ChatMessageContentPart::image_b64`] /
/// [`crate::core::llm::types::ChatMessageContentPart::file_b64`]（PR-RJ-0 后签名是
/// `(mime, &Path)`）。primitive 只负责「认出是图 / PDF + 大小预检 + 把元信息
/// 传出去」，让 IO 与 base64 这条路径在仓里只出现一次。
#[derive(Debug, Clone, PartialEq)]
pub struct ReadBinaryResult {
    /// e.g. `image/png` / `application/pdf`。
    pub mime: String,
    /// 文件原始字节大小（来自 `std::fs::metadata().len()`，不含 base64 膨胀）。
    pub original_size: u64,
    /// 解析后的绝对路径——T3-c 在构造 `InputImage` / `InputFile` 时直接传给
    /// 上述 helper 让其 `std::fs::read + base64`。
    pub path: PathBuf,
    /// 原文件名（不含目录），用于 `InputFile.filename` 透传 / 占位句显示。
    pub filename: String,
}

impl ReadResult {
    /// 把 enum 摊平成一段适合 tool message 的字符串：
    ///
    /// - `Text` → `content`（已含行号 / 尾注）
    /// - `Image` / `Pdf` → 占位句（真正的媒体 part 随对应 tool 消息返回）
    /// - `FileUnchanged` → 短句 stub（与 `read_state::FILE_UNCHANGED_STUB` 同源）
    ///
    /// 本方法是 T3-a 阶段的「兼容垫片」：T3-c 完成后 `tool_exec` 会按 variant
    /// 走不同分支，不再统一调本 helper；保留它给 `Text` 路径与回退路径使用。
    pub fn to_tool_text(&self) -> String {
        match self {
            ReadResult::Text(t) => t.content.clone(),
            ReadResult::Image(b) => format!(
                "[Image attached]. See vision content for details (mime={}, path={}, bytes={}).",
                b.mime,
                b.path.display(),
                b.original_size
            ),
            ReadResult::Pdf(b) => format!(
                "[PDF attached]. See file content for details (filename={}, path={}, bytes={}).",
                b.filename,
                b.path.display(),
                b.original_size
            ),
            ReadResult::FileUnchanged { .. } => {
                crate::core::tools::pipeline::read_state::FILE_UNCHANGED_STUB.to_string()
            }
        }
    }
}

/// 4 原语执行引擎 Trait（与 design CODE_BLOCK_P1_006 一致）。
#[async_trait]
pub trait PrimitiveExecutor: Send + Sync + 'static {
    /// Never fall back to the parent's writable executor for a coding child.
    fn scoped_worker(
        &self,
        _cwd: PathBuf,
        _gate: std::sync::Arc<dyn crate::core::permission::PermissionGate>,
        _confirmation: std::sync::Arc<
            dyn crate::core::tools::contract::confirmation::UserConfirmationProvider,
        >,
        _shell: std::sync::Arc<super::BashTaskRegistry>,
    ) -> Result<std::sync::Arc<dyn PrimitiveExecutor>, AppError> {
        Err(AppError::Permission(
            "executor does not support an isolated Worker".into(),
        ))
    }
    /// Bash-capable child agents inherit the session's controlling environment.
    /// Standalone executors retain their historical process-environment behavior.
    fn child_environment(
        &self,
    ) -> Option<std::sync::Arc<crate::infra::platform::EnvironmentSnapshot>> {
        None
    }

    /// Resolve a file target against the executor's session, before stamps/policy/I/O.
    fn resolve_path(&self, path: &str) -> PathBuf {
        PathBuf::from(path)
    }

    /// Authorize a native read-modify-write without reading or replacing the file.
    /// The caller must use the returned path and retain its own atomic transaction.
    /// Executors without a permission implementation fail closed.
    async fn authorize_write_path(
        &self,
        _path: &str,
        _plugin_id: &str,
    ) -> Result<std::path::PathBuf, AppError> {
        Err(AppError::Permission(
            "write-path authorization is not supported by this executor".into(),
        ))
    }

    async fn read_file(&self, path: &str, plugin_id: &str) -> Result<String, AppError>;

    /// PR-RB（T1）read 工具入口：分页读 + metadata 阶段大小预检 + 二进制结构化提示。
    ///
    /// 与 [`Self::read_file`] 的关系：
    /// - `read_file` 保持「读全文 → `String`」的单一语义，外部调用方（dispatcher /
    ///   hostcall / 测试 mock）不受影响；
    /// - **`read`** 是 LLM 工具 `read` 在 [`crate::core::agent_loop::tool_exec`]
    ///   里调用的入口；本 trait 默认实现回退到 `read_file`（即「无 offset/limit
    ///   的完整读」），让现有 mock / 旧 PrimitiveExecutor 实现 **零改动** 升级；
    /// - [`super::executor::DefaultPrimitiveExecutor`] 重写本方法为分块流式
    ///   单循环抽窗 + 25 MiB metadata 上限 + 二进制 hint（详见
    ///   `docs/architecture/tools/read.md` §2.1–§2.5）。
    ///
    /// 入参语义：
    /// - `offset`：1-based 起始行号；`None` 等价于 `Some(1)`；
    /// - `limit`：返回行数上限；`None` 等价于「不分窗，整文件读」（受 metadata 上限保护）。
    ///
    /// 返回 [`ReadResult`]（PR-RJ T3-a 升级为 discriminated union）。
    /// 默认实现退回到 `read_file` 整文件读 → 包成 `ReadResult::Text`，确保旧 mock /
    /// 第三方 `PrimitiveExecutor` 实现**零改动**升级；只有 [`super::executor::DefaultPrimitiveExecutor`]
    /// 真正会按 mime 走 `Image` / `Pdf` 分支（T3-b 接入）+ `hashline` 渲染（PR-RM）。
    ///
    /// `line_numbers` 与 `hashline` **互斥**（spec §3.1：`hashline` 优先），
    /// 调用方（`tool_exec`）已在入口处对参数做归一化，本 trait 默认实现忽略两者。
    async fn read(
        &self,
        path: &str,
        offset: Option<u64>,
        limit: Option<u64>,
        line_numbers: bool,
        hashline: bool,
        plugin_id: &str,
    ) -> Result<ReadResult, AppError> {
        let _ = (offset, limit, line_numbers, hashline);
        let content = self.read_file(path, plugin_id).await?;
        let line_count = content.lines().count() as u64;
        Ok(ReadResult::Text(ReadTextResult {
            content,
            start_line: 1,
            num_lines: line_count,
            truncated: false,
            remaining_lines: 0,
        }))
    }
    async fn list_dir(&self, path: &str, plugin_id: &str) -> Result<Vec<DirEntry>, AppError>;
    async fn search_files(
        &self,
        _args: SearchFilesArgs,
        _plugin_id: &str,
    ) -> Result<SearchFilesOutput, AppError> {
        Err(AppError::Primitive(
            "search_files is not implemented by this PrimitiveExecutor".to_string(),
        ))
    }
    async fn write_file(
        &self,
        path: &str,
        content: &str,
        overwrite: bool,
        plugin_id: &str,
    ) -> Result<WriteFileResult, AppError>;
    async fn write_file_with_cancel(
        &self,
        path: &str,
        content: &str,
        overwrite: bool,
        cancel: &CancellationToken,
        plugin_id: &str,
    ) -> Result<WriteFileResult, AppError> {
        let _ = cancel;
        self.write_file(path, content, overwrite, plugin_id).await
    }
    async fn edit_file(
        &self,
        path: &str,
        edits: Vec<EditOperation>,
        plugin_id: &str,
    ) -> Result<EditFileResult, AppError>;
    async fn edit_file_with_cancel(
        &self,
        path: &str,
        edits: Vec<EditOperation>,
        cancel: &CancellationToken,
        plugin_id: &str,
    ) -> Result<EditFileResult, AppError> {
        let _ = cancel;
        self.edit_file(path, edits, plugin_id).await
    }
    /// T2-P0-017 Phase3 / PR-M：行级强一致编辑。**默认实现** 返回 `Unsupported` 错误，
    /// 让 mock / 简化 executor 不必实现；生产路径由 `DefaultPrimitiveExecutor` 覆盖。
    ///
    /// 入参为已解析的 [`crate::core::tools::primitive::executor::hashline_edit::HashlineSegment`]
    /// 列表（`tool_exec` 入口处解析 JSON）。
    async fn hashline_edit(
        &self,
        _path: &str,
        _segments: Vec<HashlineSegment>,
        _plugin_id: &str,
    ) -> Result<EditFileResult, AppError> {
        Err(AppError::Primitive(
            "hashline_edit is not implemented by this PrimitiveExecutor".to_string(),
        ))
    }
    async fn hashline_edit_with_cancel(
        &self,
        path: &str,
        segments: Vec<HashlineSegment>,
        cancel: &CancellationToken,
        plugin_id: &str,
    ) -> Result<EditFileResult, AppError> {
        let _ = cancel;
        self.hashline_edit(path, segments, plugin_id).await
    }
    /// 执行完整 shell 命令行（经 Unix `sh -c` / Windows Git Bash `bash -c`）。
    /// - `foreground_wait_ms` controls only how long this call observes the tracked command.
    ///   Expiry returns the same task as `RunningInBackground`; it never terminates the process.
    ///   Explicit cancellation or `task_stop` are the only process-tree stop paths.
    async fn execute_bash(
        &self,
        command: &str,
        cwd: Option<&str>,
        plugin_id: &str,
        foreground_wait_ms: Option<u64>,
    ) -> Result<BashResult, AppError>;
    async fn require_user_confirmation(
        &self,
        operation: PrimitiveOperation,
        preview: &str,
        plugin_id: &str,
    ) -> Result<bool, AppError>;
}
