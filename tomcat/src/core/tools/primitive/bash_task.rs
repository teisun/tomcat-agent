//! T2-P0-016 PR-I（bash T2 后台）：起后台任务 + task_output / task_stop / task_list。
//!
//! ## 与 PR-E `bash` 同步路径的差异
//!
//! - **同步 bash**：`spawn → 等 wait → 收齐输出 → 一次返回 BashResult`，单轮 tool 阻塞。
//! - **后台 bash**（本模块）：`bash` 工具带 `run_in_background=true` → **立即**返回
//!   `BashTaskTicket{ task_id, log_path }`；后台 `tokio::spawn` 守护把 stdout/stderr
//!   持续写到 `<persist_dir>/bash-<task_id>.log`；模型用三件套自驱：
//!     - `task_output`：按字节偏移拉日志增量；
//!     - `task_stop`：由 `platform::ProcessTree` 结束整棵进程树（与 PR-E.2 同口径）；
//!     - `task_list`：枚举所有 task 现状（含 `Finished{ exit_code }` / `Stopped`）。
//!
//! ## 锁分层（避免「stop 等 wait」死锁）
//!
//! - `BashTaskRegistry.tasks: RwLock<HashMap<...>>`：注册表本身，操作短促。
//! - `BashTask.info: RwLock<BashTaskInfo>`：每任务的元信息 + 状态机，操作短促。
//! - 子进程 `Child` 句柄**不**入锁——直接 move 进 wait 任务（独占 `await`）。
//!   stop 走的是 `platform::ProcessTree::kill`，不依赖 Child 句柄，杀完
//!   wait 任务自然 `wait()` 返回 → 状态翻成 `Finished{ exit_code }`。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::SystemTime;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::broadcast;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::Notify;

use crate::core::permission::{
    is_url_like, BashAstChecker, GrantTrace, GrantTrigger, GrantType, PermissionDecision,
    PermissionGate, PermissionScope,
};
use crate::core::tools::contract::confirmation::{ConfirmDecision, UserConfirmationProvider};
use crate::core::tools::primitive::PrimitiveOperation;
use crate::infra::audit::{AuditPrimitiveOp, AuditRecorder, PrimitiveAuditEntry};
use crate::infra::error::AppError;
use crate::infra::platform::{exit_code, normalize_path, ProcessTree};

fn permission_scope_str(scope: PermissionScope) -> String {
    match scope {
        PermissionScope::Read => "read",
        PermissionScope::Write => "write",
        PermissionScope::Bash => "bash",
        PermissionScope::BashApproval => "bash_approval",
        PermissionScope::Forbidden => "forbidden",
    }
    .to_string()
}

fn grant_type_str(s: GrantType) -> String {
    match s {
        GrantType::AgentDefinitionDir => "agent_definition_dir",
        GrantType::AgentPlansDir => "agent_plans_dir",
        GrantType::AgentWorkspaceRoot => "agent_workspace_root",
        GrantType::SessionScope => "session_scope",
        GrantType::PathRuleReadOnly => "path_rule_read_only",
        GrantType::AgentTrailDir => "agent_trail_dir",
        GrantType::BashPolicy => "bash_policy",
    }
    .to_string()
}

fn grant_trigger_str(s: GrantTrigger) -> String {
    match s {
        GrantTrigger::BuiltinDefault => "builtin_default",
        GrantTrigger::WorkspaceRootsConfig => "workspace_roots_config",
        GrantTrigger::PathRulesConfig => "path_rules_config",
        GrantTrigger::BashRegexConfig => "bash_regex_config",
        GrantTrigger::UserConfirm => "user_confirm",
        GrantTrigger::CwdLazyPrompt => "cwd_lazy_prompt",
        GrantTrigger::DraggedPathMenu => "dragged_path_menu",
        GrantTrigger::AutoConfirmFlag => "auto_confirm_flag",
    }
    .to_string()
}

fn op_summary(op: PrimitiveOperation) -> String {
    let key = match op {
        PrimitiveOperation::Read => "permission.op.read",
        PrimitiveOperation::Write => "permission.op.write",
        PrimitiveOperation::Edit => "permission.op.edit",
        PrimitiveOperation::Bash => "permission.op.bash",
    };
    crate::infra::i18n::tr(key, &[])
}

/// Validate an explicit bash cwd: it must exist and be a directory. Emitting this before the
/// process is spawned turns an otherwise cryptic `ENOENT` from `Command::spawn` into an
/// actionable message (and hints about un-expanded `$VAR`).
fn validate_bash_cwd(path: &Path, raw_cwd: &str, base: Option<&Path>) -> Result<(), AppError> {
    if !path.try_exists().map_err(AppError::Io)? {
        let mut msg = format!(
            "bash.cwd does not exist: {} (input: {raw_cwd:?})",
            path.display()
        );
        if let Some(project_root) = base
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
        {
            msg.push_str(&format!(
                "; project root is {} — use \".\" or a relative path under it",
                project_root.display()
            ));
        }
        if raw_cwd.contains('$') {
            msg.push_str(
                "; environment variables are not expanded here; use ~/... or an absolute path instead",
            );
        }
        return Err(AppError::Primitive(msg));
    }
    if !path.is_dir() {
        return Err(AppError::Primitive(format!(
            "bash.cwd is not a directory: {} (input: {raw_cwd:?})",
            path.display()
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCwd {
    path: PathBuf,
    raw_input: Option<String>,
}

impl ResolvedCwd {
    pub fn inherited() -> Self {
        Self {
            path: PathBuf::from("."),
            raw_input: None,
        }
    }

    pub fn from_raw(cwd: Option<&str>) -> Result<Self, AppError> {
        Self::from_raw_in(cwd, None)
    }

    pub fn from_path_buf(cwd: Option<PathBuf>) -> Result<Self, AppError> {
        Self::from_raw(cwd.as_ref().map(|path| path.to_string_lossy()).as_deref())
    }

    pub fn from_raw_in(cwd: Option<&str>, base: Option<&Path>) -> Result<Self, AppError> {
        Self::from_raw_in_environment(cwd, base, None)
    }

    pub(crate) fn from_raw_in_environment(
        cwd: Option<&str>,
        base: Option<&Path>,
        environment: Option<&crate::infra::platform::EnvironmentSnapshot>,
    ) -> Result<Self, AppError> {
        let raw_input = cwd.and_then(|value| {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        });
        if raw_input.is_none() && base.is_none() {
            return Ok(Self::inherited());
        }
        let input = raw_input.as_deref().unwrap_or(".");
        let expanded = environment.map(|env| env.expand_home(input)).transpose()?;
        let input_path = expanded.as_ref().map(|path| path.to_string_lossy());
        let path = normalize_path(
            &super::types::path_in_session(input_path.as_deref().unwrap_or(input), base)
                .to_string_lossy(),
        )?;
        validate_bash_cwd(&path, input, base)?;
        Ok(Self { path, raw_input })
    }

    pub fn resolved_path(&self) -> &Path {
        &self.path
    }

    pub fn raw_input(&self) -> Option<&str> {
        self.raw_input.as_deref()
    }

    pub fn display_input(&self) -> &str {
        self.raw_input.as_deref().unwrap_or("<inherited>")
    }

    fn command_cwd(&self) -> Option<&Path> {
        (self.path != Path::new(".") || self.raw_input.is_some()).then_some(self.path.as_path())
    }
}

pub(super) fn resolve_preflight_path(
    raw: &str,
    cwd: &Path,
    environment: Option<&crate::infra::platform::EnvironmentSnapshot>,
) -> Result<PathBuf, AppError> {
    let expanded = environment.map(|env| env.expand_home(raw)).transpose()?;
    let input = expanded.as_ref().map(|path| path.to_string_lossy());
    normalize_path(
        &super::types::path_in_session(input.as_deref().unwrap_or(raw), Some(cwd))
            .to_string_lossy(),
    )
}

#[derive(Clone)]
pub struct BackgroundBashGuard {
    plugin_id: String,
    gate: Arc<dyn PermissionGate>,
    confirmation: Arc<dyn UserConfirmationProvider>,
    audit: Arc<dyn AuditRecorder>,
    bash_ast: BashAstChecker,
}

impl BackgroundBashGuard {
    pub fn new(
        plugin_id: impl Into<String>,
        gate: Arc<dyn PermissionGate>,
        confirmation: Arc<dyn UserConfirmationProvider>,
        audit: Arc<dyn AuditRecorder>,
        bash_ast: BashAstChecker,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            gate,
            confirmation,
            audit,
            bash_ast,
        }
    }

    fn record_failure(&self, audit_cmd: &str, err: &AppError) {
        self.audit.record_primitive(PrimitiveAuditEntry {
            operation: AuditPrimitiveOp::Bash,
            path_or_cmd: audit_cmd.to_string(),
            plugin_id: self.plugin_id.clone(),
            user_approved: false,
            success: false,
            detail: Some(err.to_string()),
            ..Default::default()
        });
    }

    fn record_spawn_result(
        &self,
        audit_cmd: &str,
        scope: PermissionScope,
        grant: GrantTrace,
        success: bool,
        detail: String,
    ) {
        self.audit.record_primitive(PrimitiveAuditEntry {
            operation: AuditPrimitiveOp::Bash,
            path_or_cmd: audit_cmd.to_string(),
            plugin_id: self.plugin_id.clone(),
            user_approved: true,
            success,
            detail: Some(detail),
            permission_scope: Some(permission_scope_str(scope)),
            grant_type: Some(grant_type_str(grant.grant_type)),
            grant_trigger: Some(grant_trigger_str(grant.trigger)),
        });
    }

    async fn gate_check_path(
        &self,
        op: PrimitiveOperation,
        path: &str,
    ) -> Result<(PathBuf, PermissionScope, GrantTrace), AppError> {
        if is_url_like(path) && op != PrimitiveOperation::Bash {
            let scope = match op {
                PrimitiveOperation::Read => PermissionScope::Read,
                PrimitiveOperation::Write | PrimitiveOperation::Edit => PermissionScope::Write,
                PrimitiveOperation::Bash => unreachable!("bash URL-like path should never bypass"),
            };
            return Ok((
                PathBuf::from(path),
                scope,
                GrantTrace::new(GrantType::SessionScope, GrantTrigger::BuiltinDefault),
            ));
        }

        let normalized = normalize_path(path)?;
        loop {
            match self.gate.check(op, &normalized.to_string_lossy())? {
                PermissionDecision::Allow { grant, scope } => {
                    return Ok((normalized, scope, grant))
                }
                PermissionDecision::Deny { reason } => {
                    return Err(AppError::Permission(reason));
                }
                PermissionDecision::NeedConfirm {
                    reason,
                    suggested_root,
                } => {
                    let preview = crate::infra::i18n::tr(
                        "permission.pathPreview",
                        &[
                            ("op", &format!("{op:?}")),
                            ("summary", &op_summary(op)),
                            ("path", &normalized.display().to_string()),
                            ("reason", &reason),
                        ],
                    );
                    match self
                        .confirmation
                        .confirm_decision(
                            op,
                            &preview,
                            &self.plugin_id,
                            Some(normalized.clone()),
                            suggested_root.clone(),
                        )
                        .await?
                    {
                        ConfirmDecision::Deny => {
                            return Err(AppError::Permission(crate::infra::i18n::tr(
                                "permission.pathDenied",
                                &[("path", &normalized.display().to_string())],
                            )));
                        }
                        ConfirmDecision::AllowOnce => {
                            self.gate.grant_confirmed_path(op, normalized.clone());
                        }
                        ConfirmDecision::AllowAndPersistRoot { root } => {
                            self.gate.grant_session(root, GrantTrigger::UserConfirm);
                        }
                    }
                }
            }
        }
    }

    async fn gate_check_bash(
        &self,
        command: &str,
    ) -> Result<(PermissionScope, GrantTrace), AppError> {
        match self.gate.check_bash(command)? {
            PermissionDecision::Allow { grant, scope } => Ok((scope, grant)),
            PermissionDecision::Deny { reason } => Err(AppError::Permission(reason)),
            PermissionDecision::NeedConfirm { reason, .. } => {
                let preview = crate::infra::i18n::tr(
                    "permission.bashPreview",
                    &[("command", command), ("reason", &reason)],
                );
                match self
                    .confirmation
                    .confirm_decision(
                        PrimitiveOperation::Bash,
                        &preview,
                        &self.plugin_id,
                        None,
                        None,
                    )
                    .await?
                {
                    ConfirmDecision::AllowOnce | ConfirmDecision::AllowAndPersistRoot { .. } => {
                        Ok((
                            PermissionScope::BashApproval,
                            GrantTrace::new(GrantType::BashPolicy, GrantTrigger::UserConfirm),
                        ))
                    }
                    ConfirmDecision::Deny => Err(AppError::Permission(crate::infra::i18n::tr(
                        "permission.bashDenied",
                        &[],
                    ))),
                }
            }
        }
    }

    async fn bash_preflight_and_gate(
        &self,
        audit_cmd: &str,
        cwd: &ResolvedCwd,
        environment: Option<&crate::infra::platform::EnvironmentSnapshot>,
    ) -> Result<(PermissionScope, GrantTrace), AppError> {
        let cwd_path = cwd.resolved_path();
        self.gate.validate_bash_cwd(cwd_path)?;
        if cwd.raw_input().is_some() {
            self.gate_check_path(PrimitiveOperation::Read, &cwd_path.to_string_lossy())
                .await?;
        }

        if let Err(reject) = self.bash_ast.check(audit_cmd) {
            return Err(AppError::Primitive(reject.to_string()));
        }

        // TODO: 与 `executor/bash.rs::preflight_command_paths` 同口径——勿扩展重定向 parser；
        // 重定向写盘等见 bash_parser 模块顶 TODO / T-151。
        for raw in crate::core::permission::bash_parser::extract_paths(audit_cmd) {
            let candidate = resolve_preflight_path(&raw, cwd_path, environment)?;
            let candidate_owned = candidate.to_string_lossy().into_owned();
            let _ = self
                .gate_check_path(PrimitiveOperation::Bash, &candidate_owned)
                .await?;
        }

        self.gate_check_bash(audit_cmd).await
    }
}

/// 任务唯一 ID（`<unix_ms>-<rand6>`，避免 `uuid` 依赖）。
pub type BashTaskId = String;

/// `bash` 后台任务的状态机：`Running` → (`Stopped` | `Finished { exit_code }`).
///
/// `Stopped` 由 `task_stop` 主动触发；其后 wait 任务感知到 `child.wait()`
/// 返回也**不**回退覆盖（避免「人为 stop」被覆盖成「自然 Finished」误判）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum BashTaskStatus {
    Running,
    DrainingOutput,
    Stopped,
    Finished { exit_code: i32 },
}

/// `task_list` 返回的单条快照；同时也是 `BashTaskRegistry::spawn` 内部的元信息。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BashTaskInfo {
    pub task_id: BashTaskId,
    pub command: String,
    pub started_at_unix_ms: u128,
    pub log_path: String,
    pub status: BashTaskStatus,
    #[serde(skip)]
    pub(crate) finished_at: Option<std::time::Instant>,
    #[serde(skip)]
    tool_call_id: Option<String>,
}

impl BashTaskInfo {
    fn row(&self, stop_requested: bool) -> serde_json::Value {
        let (state, revision) = match self.status {
            BashTaskStatus::Running | BashTaskStatus::DrainingOutput if stop_requested => {
                ("stopping", 2)
            }
            BashTaskStatus::Running | BashTaskStatus::DrainingOutput => ("running", 1),
            BashTaskStatus::Stopped => ("stopped", 3),
            BashTaskStatus::Finished { exit_code: 0 } => ("completed", 2),
            BashTaskStatus::Finished { .. } => ("failed", 2),
        };
        serde_json::json!({"kind":"shell","id":self.task_id,"toolCallId":self.tool_call_id,"command":self.command,"startedAt":self.started_at_unix_ms,"state":state,"revision":revision})
    }
}

/// `bash run_in_background=true` 的回执：模型只拿到 `task_id` + `log_path`，
/// 不阻塞当前 tool 轮次。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BashTaskTicket {
    pub task_id: BashTaskId,
    pub log_path: String,
    pub started_at_unix_ms: u128,
}

/// `task_output` 返回的增量：`content` 是 `[start_offset, next_offset)`
/// 字节窗口的 UTF-8 lossy 解码；模型下次传 `since=next_offset` 拉续读。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BashTaskOutputChunk {
    pub task_id: BashTaskId,
    pub content: String,
    pub start_offset: u64,
    pub next_offset: u64,
    pub finished: bool,
    pub exit_code: Option<i32>,
}

type CapturedStreams = std::io::Result<(tokio::fs::File, tokio::fs::File)>;
pub(super) type ForegroundOutput = tokio::sync::oneshot::Receiver<CapturedStreams>;
type StreamCapture = (
    tokio::fs::File,
    Arc<tokio::sync::oneshot::Sender<CapturedStreams>>,
);

struct BashTask {
    info: RwLock<BashTaskInfo>,
    /// 子进程及全部后代所在的进程树；stop 路径一次结束整棵树。Child 句柄已 move 进
    /// wait 任务独占 await。
    process_tree: ProcessTree,
    /// P1：每 task 一份 `Notify`。pump 任务每 flush 一次后 `notify_waiters()`；
    /// wait 任务把 status 翻成 `Finished` / `Stopped` 时也 `notify_waiters()`。
    /// 配合 [`BashTaskRegistry::wait_for_finish`] 实现"按文件长度 vs since"判定，
    /// 不依赖事件计数，避免 lost wakeup 与 read 与 wait 之间的字节丢失竞态。
    notify: Arc<Notify>,
    /// P1：lifecycle event 已经发出过的去重 guard（pump close + wait task return
    /// 都可能命中"翻终态"，但只允许 broadcast 一次）。
    lifecycle_emitted: parking_lot::Mutex<bool>,
    delivery: parking_lot::Mutex<TaskDelivery>,
    preview: parking_lot::Mutex<RuntimePreview>,
    stop_requested: AtomicBool,
    preview_flush_required: bool,
    preview_flushed: AtomicBool,
    preview_flush_notify: Arc<Notify>,
}

/// wait 任务没跑完就被丢弃（只发生在运行时关闭）时，交给 [`ProcessTree::kill_if_abandoned`]。
struct KillTreeIfAbandoned(Option<Arc<BashTask>>);

impl Drop for KillTreeIfAbandoned {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.process_tree.kill_if_abandoned();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskDelivery {
    Foreground,
    Background,
}

/// P1：registry 级 broadcast 事件。lifecycle subscriber（host/chat_loop 侧）
/// 用它驱动 completion auto-feed → synthetic notification。
///
/// 一次 task 终态翻转**只发一次**（由 [`BashTask::lifecycle_emitted`] 兜底）。
#[derive(Debug, Clone)]
pub struct BackgroundTaskLifecycleEvent {
    pub task_id: BashTaskId,
    pub final_status: BashTaskStatus,
    pub log_path: String,
    pub command: String,
}

const RUNTIME_PREVIEW_MAX_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BashOutputStream {
    Stdout,
    Stderr,
}

/// A best-effort live-preview event. Full output is already flushed to `log_path`
/// before this event is broadcast, so lagging consumers may safely skip deltas.
#[derive(Debug, Clone)]
pub struct BashTaskOutputEvent {
    pub task_id: BashTaskId,
    pub stream: BashOutputStream,
    pub output: String,
    pub start_offset: u64,
    pub next_offset: u64,
    pub sequence: u64,
    pub truncated: bool,
    pub log_path: String,
    pub completed: bool,
}

#[derive(Debug, Default)]
struct RuntimePreview {
    bytes: VecDeque<u8>,
    start_offset: u64,
    next_offset: u64,
    sequence: u64,
    truncated: bool,
}

impl RuntimePreview {
    fn append(&mut self, bytes: &[u8]) -> (u64, u64, u64, bool) {
        let start = self.next_offset;
        self.next_offset = self.next_offset.saturating_add(bytes.len() as u64);
        self.sequence = self.sequence.saturating_add(1);
        self.bytes.extend(bytes.iter().copied());
        self.trim();
        (start, self.next_offset, self.sequence, self.truncated)
    }

    /// Only bytes are capped: the webview keeps its own tighter line window and lag recovery
    /// sends just the last 8 KiB, so a line cap here would cost rescans and change nothing seen.
    fn trim(&mut self) {
        let cut = self.bytes.len().saturating_sub(RUNTIME_PREVIEW_MAX_BYTES);
        if cut > 0 {
            self.bytes.drain(..cut);
            self.start_offset = self.start_offset.saturating_add(cut as u64);
            self.truncated = true;
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes.iter().copied().collect::<Vec<_>>()).into_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BashRuntimePreview {
    pub output: String,
    pub start_offset: u64,
    pub next_offset: u64,
    pub sequence: u64,
    pub truncated: bool,
}

/// `bash` 后台任务三件套的注册表。生产路径：`api/chat` 装配时 `Arc::new` 一份，
/// 通过 `AgentLoop::with_bash_task_registry` 注入；测试路径可注入 `tempfile::tempdir()`。
pub struct BashTaskRegistry {
    environment: RwLock<Option<Arc<crate::infra::platform::EnvironmentSnapshot>>>,
    session_cwd: Option<PathBuf>,
    tasks: RwLock<HashMap<BashTaskId, Arc<BashTask>>>,
    persist_dir: PathBuf,
    background_guard: Option<BackgroundBashGuard>,
    /// P1：所有 task 共用的 lifecycle broadcast。`subscribe_lifecycle()` 取
    /// `Receiver`；`spawn` 创建 task 时把 sender clone 给 wait 任务，task
    /// 终态翻转一次性 send。channel 容量按"启动后短期未消费的最大堆积量"
    /// 估算 256 足够大；满时旧事件丢失但不会阻塞翻转路径。
    lifecycle_tx: broadcast::Sender<BackgroundTaskLifecycleEvent>,
    row_emitter: RwLock<Option<crate::infra::event_bus::ScopedEventEmitter>>,
    output_tx: broadcast::Sender<BashTaskOutputEvent>,
    foreground_wait_ms: u64,
}

impl BashTaskRegistry {
    pub fn new(persist_dir: PathBuf) -> Self {
        let (lifecycle_tx, _) = broadcast::channel(256);
        let (output_tx, _) = broadcast::channel(256);
        Self {
            tasks: RwLock::new(HashMap::new()),
            persist_dir,
            background_guard: None,
            session_cwd: None,
            environment: RwLock::new(None),
            lifecycle_tx,
            row_emitter: Default::default(),
            output_tx,
            foreground_wait_ms: crate::infra::DEFAULT_TOOLS_BASH_FOREGROUND_WAIT_MS,
        }
    }

    pub fn with_foreground_wait_ms(mut self, ms: u64) -> Self {
        self.foreground_wait_ms = ms.clamp(
            crate::infra::MIN_TOOLS_BASH_FOREGROUND_WAIT_MS,
            crate::infra::MAX_TOOLS_BASH_FOREGROUND_WAIT_MS,
        );
        self
    }

    pub fn with_session_cwd(mut self, cwd: Option<PathBuf>) -> Self {
        self.session_cwd = cwd;
        self
    }

    /// Rebound only during session admission, after the previous owner's work
    /// has stopped. Already spawned processes retain their original environment.
    pub(crate) fn set_environment(
        &self,
        environment: Option<Arc<crate::infra::platform::EnvironmentSnapshot>>,
    ) {
        *self.environment.write() = environment;
    }

    pub(crate) fn environment_snapshot(
        &self,
    ) -> Option<Arc<crate::infra::platform::EnvironmentSnapshot>> {
        self.environment.read().clone()
    }

    pub fn foreground_wait_ms(&self) -> u64 {
        self.foreground_wait_ms
    }

    pub fn with_background_guard(mut self, guard: BackgroundBashGuard) -> Self {
        self.background_guard = Some(guard);
        self
    }

    /// P1：host/chat_loop 订阅 lifecycle 事件用。同一个 `task_id` 的终态翻转
    /// 一次会话内**只会被 broadcast 一次**（由 [`BashTask::lifecycle_emitted`]
    /// 兜底，pump close + wait task return 双触发收敛）。
    ///
    /// 返回的 `Receiver` 在 lag 时会跳过中间事件——P1 完成事件本来就极稀疏
    /// （task 数量级 = 个），channel 容量 256 已经足够；满到 lag 即视为
    /// 设计被滥用的信号，host 侧打 warn 即可。
    pub(crate) fn bind_row_emitter(&self, emitter: crate::infra::event_bus::ScopedEventEmitter) {
        *self.row_emitter.write() = Some(emitter);
    }
    pub(crate) fn background_tasks(&self) -> Vec<BashTaskInfo> {
        self.tasks
            .read()
            .values()
            .filter(|t| *t.delivery.lock() == TaskDelivery::Background)
            .map(|t| t.info.read().clone())
            .collect()
    }
    pub(crate) fn background_rows(&self) -> Vec<serde_json::Value> {
        self.tasks
            .read()
            .values()
            .filter(|task| *task.delivery.lock() == TaskDelivery::Background)
            .map(|task| {
                task.info
                    .read()
                    .row(task.stop_requested.load(Ordering::Acquire))
            })
            .collect()
    }
    /// Signal every live process tree before waiting for output drains.
    pub(crate) async fn stop_all_running(&self) -> Result<(), AppError> {
        let tasks: Vec<_> = self
            .list()
            .into_iter()
            .filter(|t| {
                matches!(
                    t.status,
                    BashTaskStatus::Running | BashTaskStatus::DrainingOutput
                )
            })
            .collect();
        let mut result = Ok(());
        for task in &tasks {
            result = self.stop(&task.task_id).await.and(result);
        }
        for task in tasks {
            result = self.wait_for_finish(&task.task_id).await.and(result);
        }
        result
    }

    pub(crate) async fn stop_background(&self, id: &str) -> Result<serde_json::Value, AppError> {
        if !self
            .tasks
            .read()
            .get(id)
            .is_some_and(|t| *t.delivery.lock() == TaskDelivery::Background)
        {
            return Err(AppError::Primitive("unknown_background_task".into()));
        }
        self.stop(id).await?;
        let task = self
            .tasks
            .read()
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::Primitive("unknown_background_task".into()))?;
        let row = task
            .info
            .read()
            .row(task.stop_requested.load(Ordering::Acquire));
        Ok(row)
    }
    fn emit_row(
        emitter: Option<&crate::infra::event_bus::ScopedEventEmitter>,
        row: serde_json::Value,
    ) {
        if let Some(emitter) = emitter {
            let _ = emitter.emit_payload(
                "background.updated",
                serde_json::json!({"type":"background.updated","row":row}),
            );
        }
    }
    pub fn subscribe_lifecycle(&self) -> broadcast::Receiver<BackgroundTaskLifecycleEvent> {
        self.lifecycle_tx.subscribe()
    }

    /// Subscribe before spawning a task, then filter by `task_id`. The channel is
    /// intentionally bounded: preview deltas may be dropped, while the log never is.
    pub fn subscribe_output(&self) -> broadcast::Receiver<BashTaskOutputEvent> {
        self.output_tx.subscribe()
    }

    /// 起一个后台 bash：spawn + 起 stdout/stderr pump + 起 wait 任务回写状态。
    /// 立即返回 ticket，**不**等子进程结束。
    pub async fn spawn(
        &self,
        command: String,
        cwd: Option<PathBuf>,
    ) -> Result<BashTaskTicket, AppError> {
        self.spawn_tracked(command, cwd, true).await
    }

    pub async fn spawn_tracked_unchecked(
        &self,
        command: String,
        cwd: ResolvedCwd,
        deliver_completion_on_finish: bool,
    ) -> Result<BashTaskTicket, AppError> {
        self.spawn_tracked_inner(
            command,
            cwd,
            deliver_completion_on_finish,
            false,
            None,
            None,
        )
        .await
    }

    /// The primitive adapter owns the capture receiver. Dropping it on cancellation or
    /// background handoff closes the anonymous files; tasks never own a second output store.
    pub(super) async fn spawn_foreground_unchecked(
        &self,
        command: String,
        cwd: ResolvedCwd,
    ) -> Result<(BashTaskTicket, ForegroundOutput), AppError> {
        let (sender, output) = tokio::sync::oneshot::channel();
        let ticket = self
            .spawn_tracked_inner(command, cwd, false, false, Some(sender), None)
            .await?;
        Ok((ticket, output))
    }

    /// The single spawn primitive used by foreground and explicit background Bash.
    /// Registration and log creation complete before the process is started.
    pub async fn spawn_tracked(
        &self,
        command: String,
        cwd: Option<PathBuf>,
        deliver_completion_on_finish: bool,
    ) -> Result<BashTaskTicket, AppError> {
        let cwd = ResolvedCwd::from_raw_in_environment(
            cwd.as_ref().map(|path| path.to_string_lossy()).as_deref(),
            self.session_cwd.as_deref(),
            self.environment_snapshot().as_deref(),
        )?;
        self.spawn_tracked_inner(command, cwd, deliver_completion_on_finish, true, None, None)
            .await
    }

    pub(crate) async fn spawn_for_tool(
        &self,
        command: String,
        cwd: Option<&str>,
        background: bool,
        tool_call_id: &str,
    ) -> Result<BashTaskTicket, AppError> {
        let cwd = ResolvedCwd::from_raw_in_environment(
            cwd,
            self.session_cwd.as_deref(),
            self.environment_snapshot().as_deref(),
        )?;
        self.spawn_tracked_inner(command, cwd, background, true, None, Some(tool_call_id))
            .await
    }

    async fn spawn_tracked_inner(
        &self,
        command: String,
        cwd: ResolvedCwd,
        deliver_completion_on_finish: bool,
        apply_guard: bool,
        captured: Option<tokio::sync::oneshot::Sender<CapturedStreams>>,
        tool_call_id: Option<&str>,
    ) -> Result<BashTaskTicket, AppError> {
        // Only Bash calls made through the tool path have a preview publisher to flush.
        let preview_flush_required = tool_call_id.is_some();
        let environment = self.environment_snapshot();
        std::fs::create_dir_all(&self.persist_dir).map_err(AppError::Io)?;
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let task_id = format!("{}-{}", now, simple_rand6());
        let log_path = self.persist_dir.join(format!("bash-{task_id}.log"));
        let audit_cmd = command.clone();
        let bash_scope_grant = if apply_guard {
            if let Some(guard) = self.background_guard.as_ref() {
                match guard
                    .bash_preflight_and_gate(&audit_cmd, &cwd, environment.as_deref())
                    .await
                {
                    Ok(scope_grant) => Some(scope_grant),
                    Err(err) => {
                        guard.record_failure(&audit_cmd, &err);
                        return Err(err);
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        let shell =
            crate::infra::platform::posix_shell_for(environment.as_deref(), cwd.resolved_path())
                .inspect_err(|error| {
                    if let (Some(guard), Some((scope, grant))) =
                        (self.background_guard.as_ref(), bash_scope_grant)
                    {
                        guard.record_spawn_result(
                            &audit_cmd,
                            scope,
                            grant,
                            false,
                            error.to_string(),
                        );
                    }
                })?;

        let log_file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .await
            .map_err(AppError::Io)?;
        let log_writer = Arc::new(AsyncMutex::new(log_file));
        let captured = captured.map(Arc::new);
        let (stdout_capture, stderr_capture) = if let Some(sender) = &captured {
            (
                Some((
                    tokio::fs::File::from_std(tempfile::tempfile().map_err(AppError::Io)?),
                    sender.clone(),
                )),
                Some((
                    tokio::fs::File::from_std(tempfile::tempfile().map_err(AppError::Io)?),
                    sender.clone(),
                )),
            )
        } else {
            (None, None)
        };

        let mut cmd = Command::new(shell);
        if let Some(environment) = environment {
            environment.apply(cmd.as_std_mut());
        }
        cmd.arg("-c").arg(&command);
        if let Some(c) = cwd.command_cwd() {
            cmd.current_dir(c);
        }
        cmd.env("TOMCAT_AGENT_ACTIVE", "1")
            .kill_on_drop(true)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .stdin(std::process::Stdio::null());
        // 与 PR-E.2 同口径：stop 时结束整棵进程树，避免 sh 派生的孙子进程被遗弃。
        let (mut child, process_tree) = ProcessTree::spawn(&mut cmd).map_err(|e| {
            let err = AppError::Primitive(format!(
                "bash spawn failed (cwd={}, input={:?}): {e}",
                cwd.resolved_path().display(),
                cwd.display_input()
            ));
            if let (Some(guard), Some((scope, grant))) =
                (self.background_guard.as_ref(), bash_scope_grant)
            {
                guard.record_spawn_result(&audit_cmd, scope, grant, false, err.to_string());
            }
            err
        })?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let task = Arc::new(BashTask {
            info: RwLock::new(BashTaskInfo {
                task_id: task_id.clone(),
                command: command.clone(),
                tool_call_id: tool_call_id.map(str::to_owned),
                started_at_unix_ms: now,
                log_path: log_path.display().to_string(),
                status: BashTaskStatus::Running,
                finished_at: None,
            }),
            process_tree,
            notify: Arc::new(Notify::new()),
            lifecycle_emitted: parking_lot::Mutex::new(false),
            delivery: parking_lot::Mutex::new(if deliver_completion_on_finish {
                TaskDelivery::Background
            } else {
                TaskDelivery::Foreground
            }),
            preview: parking_lot::Mutex::new(RuntimePreview::default()),
            stop_requested: AtomicBool::new(false),
            preview_flush_required,
            preview_flushed: AtomicBool::new(!preview_flush_required),
            preview_flush_notify: Arc::new(Notify::new()),
        });
        self.tasks.write().insert(task_id.clone(), task.clone());
        let emitter = self.row_emitter.read().clone();
        if deliver_completion_on_finish {
            Self::emit_row(
                emitter.as_ref(),
                task.info
                    .read()
                    .row(task.stop_requested.load(Ordering::Acquire)),
            );
        }
        if let (Some(guard), Some((scope, grant))) =
            (self.background_guard.as_ref(), bash_scope_grant)
        {
            guard.record_spawn_result(
                &audit_cmd,
                scope,
                grant,
                true,
                format!(
                    "background task started: task_id={} log_path={}",
                    task_id,
                    log_path.display()
                ),
            );
        }

        // 两条 pump 任务：stdout / stderr 边读边追加日志。
        // stderr 行前缀 "STDERR: " 让 task_output 拉到的内容仍可肉眼区分两路。
        // P1：每条 pump flush 后 `notify_waiters()`，唤醒所有挂在
        // `wait_for_finish` 上的等待者；按"文件长度 vs since"判定，避免 lost wakeup。
        let stdout_pump = spawn_pump(
            stdout,
            log_writer.clone(),
            stdout_capture,
            BashOutputStream::Stdout,
            task.clone(),
            self.output_tx.clone(),
        );
        let stderr_pump = spawn_pump(
            stderr,
            log_writer.clone(),
            stderr_capture,
            BashOutputStream::Stderr,
            task.clone(),
            self.output_tx.clone(),
        );

        // wait 任务：独占 Child handle 等结束 → 翻 status。
        // 注意：stop 已把 status 置为 Stopped 时，**不**回退覆盖成 Finished。
        let task_for_wait = task.clone();
        let lifecycle_tx = self.lifecycle_tx.clone();
        let task_id_for_wait = task_id.clone();
        let log_path_for_wait = log_path.display().to_string();
        let command_for_wait = command.clone();
        let output_tx_for_wait = self.output_tx.clone();
        tokio::spawn(async move {
            let mut abandoned = KillTreeIfAbandoned(Some(task_for_wait.clone()));
            let exit_code = match child.wait().await {
                Ok(status) => exit_code(&status),
                Err(_) => -1,
            };
            {
                let mut info = task_for_wait.info.write();
                if !matches!(info.status, BashTaskStatus::Stopped) {
                    info.status = BashTaskStatus::DrainingOutput;
                }
            }
            task_for_wait.notify.notify_waiters();
            let (stdout, stderr) = tokio::join!(stdout_pump, stderr_pump);
            if let Some(captured) = captured {
                if let Ok(sender) = Arc::try_unwrap(captured) {
                    let streams = match (stdout, stderr) {
                        (Ok(Ok(Some(stdout))), Ok(Ok(Some(stderr)))) => Ok((stdout, stderr)),
                        (Ok(Err(error)), _) | (_, Ok(Err(error))) => Err(error),
                        (Err(error), _) | (_, Err(error)) => Err(std::io::Error::other(error)),
                        _ => Err(std::io::Error::other(
                            "foreground output capture was closed",
                        )),
                    };
                    let _ = sender.send(streams);
                }
            }
            let completion_preview = {
                let preview = task_for_wait.preview.lock();
                BashTaskOutputEvent {
                    task_id: task_id_for_wait.clone(),
                    stream: BashOutputStream::Stdout,
                    output: String::new(),
                    start_offset: preview.next_offset,
                    next_offset: preview.next_offset,
                    sequence: preview.sequence,
                    truncated: preview.truncated,
                    log_path: log_path_for_wait.clone(),
                    completed: true,
                }
            };
            let _ = output_tx_for_wait.send(completion_preview);
            if task_for_wait.preview_flush_required {
                loop {
                    let notified = task_for_wait.preview_flush_notify.notified();
                    tokio::pin!(notified);
                    if task_for_wait.preview_flushed.load(Ordering::Acquire) {
                        break;
                    }
                    notified.await;
                }
            }
            let final_status = {
                let mut info = task_for_wait.info.write();
                info.status = if task_for_wait.stop_requested.load(Ordering::Acquire) {
                    BashTaskStatus::Stopped
                } else {
                    BashTaskStatus::Finished { exit_code }
                };
                info.finished_at = Some(std::time::Instant::now());
                info.status.clone()
            };
            // Completion is announced only after output drain and only after foreground promotion.
            let should_emit = *task_for_wait.delivery.lock() == TaskDelivery::Background;
            // P1：先 emit lifecycle（受 lifecycle_emitted guard 保护），再
            // notify_waiters；这样阻塞在 wait_for_finish 的 dispatcher 醒来后能
            // 立刻看到终态，host lifecycle subscriber 也能拿到 broadcast。
            let already_emitted = if should_emit {
                let mut g = task_for_wait.lifecycle_emitted.lock();
                let previous = *g;
                *g = true;
                previous
            } else {
                false
            };
            if should_emit && !already_emitted {
                Self::emit_row(
                    emitter.as_ref(),
                    task_for_wait
                        .info
                        .read()
                        .row(task_for_wait.stop_requested.load(Ordering::Acquire)),
                );
                let _ = lifecycle_tx.send(BackgroundTaskLifecycleEvent {
                    task_id: task_id_for_wait,
                    final_status,
                    log_path: log_path_for_wait,
                    command: command_for_wait,
                });
            }
            task_for_wait.notify.notify_waiters();
            abandoned.0 = None;
        });

        Ok(BashTaskTicket {
            task_id,
            log_path: log_path.display().to_string(),
            started_at_unix_ms: now,
        })
    }

    /// Atomically promote a foreground observer to background delivery. Returns false when
    /// the task already reached a drained terminal state, so the caller must return foreground.
    pub fn promote_to_background(&self, task_id: &str) -> Result<bool, AppError> {
        let task = self
            .tasks
            .read()
            .get(task_id)
            .cloned()
            .ok_or_else(|| AppError::Primitive(format!("bash task not found: {task_id}")))?;
        let mut delivery = task.delivery.lock();
        let terminal = matches!(
            task.info.read().status,
            BashTaskStatus::Finished { .. } | BashTaskStatus::Stopped
        );
        if terminal {
            return Ok(false);
        }
        let changed = *delivery != TaskDelivery::Background;
        *delivery = TaskDelivery::Background;
        let row = task
            .info
            .read()
            .row(task.stop_requested.load(Ordering::Acquire));
        drop(delivery);
        if changed {
            Self::emit_row(self.row_emitter.read().clone().as_ref(), row);
        }
        Ok(true)
    }

    /// Remove a foreground-completed task after its final output has been collected.
    pub fn remove_foreground(&self, task_id: &str) {
        self.tasks.write().remove(task_id);
    }

    /// 拉日志增量：`since=None` 从头读；返回 `[start_offset, next_offset)` 的字节窗口
    /// （UTF-8 lossy 解码）。`finished=true` 时 `exit_code` 一定有值。
    pub async fn read_output(
        &self,
        task_id: &str,
        since: Option<u64>,
    ) -> Result<BashTaskOutputChunk, AppError> {
        let task = self
            .tasks
            .read()
            .get(task_id)
            .cloned()
            .ok_or_else(|| AppError::Primitive(format!("bash task not found: {task_id}")))?;
        let info_snap = task.info.read().clone();
        let log_path = Path::new(&info_snap.log_path);
        let mut file = tokio::fs::OpenOptions::new()
            .read(true)
            .open(log_path)
            .await
            .map_err(AppError::Io)?;
        let start = since.unwrap_or(0);
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(AppError::Io)?;
        let mut buf = Vec::with_capacity(64 * 1024);
        file.read_to_end(&mut buf).await.map_err(AppError::Io)?;
        let next_offset = start + buf.len() as u64;
        let (finished, exit_code) = match info_snap.status {
            BashTaskStatus::Finished { exit_code } => (true, Some(exit_code)),
            BashTaskStatus::Stopped => (true, Some(-1)),
            BashTaskStatus::Running | BashTaskStatus::DrainingOutput => (false, None),
        };
        Ok(BashTaskOutputChunk {
            task_id: task_id.to_string(),
            content: String::from_utf8_lossy(&buf).into_owned(),
            start_offset: start,
            next_offset,
            finished,
            exit_code,
        })
    }

    /// 取自 `since` 之后新增输出的有界尾巴。若自 `since` 起没有新字节，则
    /// `content` 为空；若新增内容超过 `max_bytes`，只保留尾部并把
    /// `start_offset` 前移到实际返回片段的起点。
    pub async fn read_output_tail(
        &self,
        task_id: &str,
        since: Option<u64>,
        max_bytes: u64,
    ) -> Result<BashTaskOutputChunk, AppError> {
        let task = self
            .tasks
            .read()
            .get(task_id)
            .cloned()
            .ok_or_else(|| AppError::Primitive(format!("bash task not found: {task_id}")))?;
        let info_snap = task.info.read().clone();
        let mut file = tokio::fs::OpenOptions::new()
            .read(true)
            .open(&info_snap.log_path)
            .await
            .map_err(AppError::Io)?;
        let since = since.unwrap_or(0);
        let len_before = file.metadata().await.map_err(AppError::Io)?.len();
        let start = if len_before > since {
            std::cmp::max(since, len_before.saturating_sub(max_bytes))
        } else {
            since
        };
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(AppError::Io)?;
        let mut buf = Vec::with_capacity(max_bytes as usize);
        let mut limited = file.take(max_bytes);
        limited.read_to_end(&mut buf).await.map_err(AppError::Io)?;
        let next_offset = tokio::fs::metadata(&info_snap.log_path)
            .await
            .map_err(AppError::Io)?
            .len()
            .max(start + buf.len() as u64);
        let (finished, exit_code) = match info_snap.status {
            BashTaskStatus::Finished { exit_code } => (true, Some(exit_code)),
            BashTaskStatus::Stopped => (true, Some(-1)),
            BashTaskStatus::Running | BashTaskStatus::DrainingOutput => (false, None),
        };
        Ok(BashTaskOutputChunk {
            task_id: task_id.to_string(),
            content: String::from_utf8_lossy(&buf).into_owned(),
            start_offset: start,
            next_offset,
            finished,
            exit_code,
        })
    }

    pub fn runtime_preview(&self, task_id: &str) -> Result<BashRuntimePreview, AppError> {
        let task = self
            .tasks
            .read()
            .get(task_id)
            .cloned()
            .ok_or_else(|| AppError::Primitive(format!("bash task not found: {task_id}")))?;
        let preview = task.preview.lock();
        Ok(BashRuntimePreview {
            output: preview.text(),
            start_offset: preview.start_offset,
            next_offset: preview.next_offset,
            sequence: preview.sequence,
            truncated: preview.truncated,
        })
    }

    /// Request process-group termination. The child waiter remains the sole owner of the
    /// terminal transition: it drains both output pumps and waits for the preview barrier before
    /// publishing `Stopped` and waking finish waiters.
    pub async fn stop(&self, task_id: &str) -> Result<(), AppError> {
        self.request_stop(task_id)
    }

    /// Synchronous cancellation entry for foreground Drop; the existing waiter still
    /// owns reaping, output drain and the terminal transition.
    pub(super) fn request_stop(&self, task_id: &str) -> Result<(), AppError> {
        let task = self
            .tasks
            .read()
            .get(task_id)
            .cloned()
            .ok_or_else(|| AppError::Primitive(format!("bash task not found: {task_id}")))?;
        // The waiter cannot publish a terminal state before the platform result is known.
        // A failed stop must not turn a later natural exit into a successful Stopped receipt.
        let info = task.info.write();
        if matches!(
            info.status,
            BashTaskStatus::Finished { .. } | BashTaskStatus::Stopped
        ) {
            return Ok(());
        }
        if task.stop_requested.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Err(error) = task.process_tree.kill() {
            return Err(AppError::Primitive(format!(
                "failed to stop bash process tree {task_id}: {error}"
            )));
        }
        task.stop_requested.store(true, Ordering::Release);
        let row = info.row(true);
        drop(info);
        if *task.delivery.lock() == TaskDelivery::Background {
            Self::emit_row(self.row_emitter.read().as_ref(), row);
        }
        Ok(())
    }

    /// Release the per-task final-preview barrier after the bridge has synchronously called
    /// `ScopedEventEmitter::emit`. This guarantees EventBus enqueue order, not UI rendering.
    pub fn acknowledge_preview_flushed(&self, task_id: &str) -> Result<(), AppError> {
        let task = self
            .tasks
            .read()
            .get(task_id)
            .cloned()
            .ok_or_else(|| AppError::Primitive(format!("bash task not found: {task_id}")))?;
        task.preview_flushed.store(true, Ordering::Release);
        task.preview_flush_notify.notify_waiters();
        Ok(())
    }

    /// P1：阻塞等待任务终态翻转。
    ///
    /// 实现按"先 `notified()` 拿 future → 再读当前 status 判定"的标准
    /// race-free 顺序，避免 wait 任务 / stop 路径的 `notify_waiters()` 与等待者
    /// 注册之间出现 lost wakeup。调用方负责自己处理"超时"（在外层
    /// `tokio::select!` 套 `sleep_until`），这里只承诺"终态到了就返回"。
    ///
    /// `task_id` 不存在时返回 `AppError::Primitive`，与 `read_output` / `stop`
    /// 一致。
    pub async fn wait_for_finish(&self, task_id: &str) -> Result<(), AppError> {
        let task = self
            .tasks
            .read()
            .get(task_id)
            .cloned()
            .ok_or_else(|| AppError::Primitive(format!("bash task not found: {task_id}")))?;
        loop {
            // 关键顺序：先注册 notified()（等待者句柄），再做条件判定。
            // 反过来会与 wait/stop 的 `notify_waiters()` 之间存在标准
            // lost-wakeup 窗口。
            let notified = task.notify.notified();
            tokio::pin!(notified);

            let status_snap = task.info.read().status.clone();
            if !matches!(
                status_snap,
                BashTaskStatus::Running | BashTaskStatus::DrainingOutput
            ) {
                return Ok(());
            }

            notified.await;
        }
    }

    /// P1：取最近 `max_bytes` 字节（≤ 4 KiB 推荐）的尾部，UTF-8 lossy 解码。
    /// 给 host 构造 synthetic notification 的正文用。task 不存在或日志为空时
    /// 返回空串而**不**报错（tag 仍由 host 包裹）。
    pub async fn tail_log(&self, task_id: &str, max_bytes: u64) -> String {
        let log_path = match self.tasks.read().get(task_id).cloned() {
            Some(t) => t.info.read().log_path.clone(),
            None => return String::new(),
        };
        let mut file = match tokio::fs::OpenOptions::new()
            .read(true)
            .open(&log_path)
            .await
        {
            Ok(f) => f,
            Err(_) => return String::new(),
        };
        let len = match file.metadata().await {
            Ok(m) => m.len(),
            Err(_) => return String::new(),
        };
        let start = len.saturating_sub(max_bytes);
        if file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
            return String::new();
        }
        let mut buf = Vec::with_capacity(max_bytes as usize);
        if file.read_to_end(&mut buf).await.is_err() {
            return String::new();
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    /// 取最近 `max_bytes` 字节的结构化 chunk，便于 `task_output(block=true)` 在 timeout
    /// 时回一份最近输出快照，而不是空切片。`start_offset/next_offset` 始终与返回内容一致，
    /// 可直接把 `next_offset` 作为后续续传游标。
    pub async fn tail_output_chunk(
        &self,
        task_id: &str,
        max_bytes: u64,
    ) -> Result<BashTaskOutputChunk, AppError> {
        let task = self
            .tasks
            .read()
            .get(task_id)
            .cloned()
            .ok_or_else(|| AppError::Primitive(format!("bash task not found: {task_id}")))?;
        let info_snap = task.info.read().clone();
        let mut file = tokio::fs::OpenOptions::new()
            .read(true)
            .open(&info_snap.log_path)
            .await
            .map_err(AppError::Io)?;
        let len = file.metadata().await.map_err(AppError::Io)?.len();
        let start = len.saturating_sub(max_bytes);
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(AppError::Io)?;
        let mut buf = Vec::with_capacity(max_bytes as usize);
        file.read_to_end(&mut buf).await.map_err(AppError::Io)?;
        let (finished, exit_code) = match info_snap.status {
            BashTaskStatus::Finished { exit_code } => (true, Some(exit_code)),
            BashTaskStatus::Stopped => (true, Some(-1)),
            BashTaskStatus::Running | BashTaskStatus::DrainingOutput => (false, None),
        };
        Ok(BashTaskOutputChunk {
            task_id: task_id.to_string(),
            content: String::from_utf8_lossy(&buf).into_owned(),
            start_offset: start,
            next_offset: start + buf.len() as u64,
            finished,
            exit_code,
        })
    }

    /// P1：枚举单个 task 的元信息快照。给 host lifecycle subscriber 取
    /// command / log_path 用，避免重复 broadcast 大字段。
    pub fn get_info(&self, task_id: &str) -> Option<BashTaskInfo> {
        self.tasks
            .read()
            .get(task_id)
            .map(|t| t.info.read().clone())
    }

    /// 全量枚举：按 started_at 升序，便于模型一眼看出"谁先起、谁还在跑"。
    pub fn list(&self) -> Vec<BashTaskInfo> {
        let mut v: Vec<BashTaskInfo> = self
            .tasks
            .read()
            .values()
            .map(|t| t.info.read().clone())
            .collect();
        v.sort_by_key(|i| i.started_at_unix_ms);
        v
    }
}

fn spawn_pump<R>(
    reader: Option<R>,
    writer: Arc<AsyncMutex<tokio::fs::File>>,
    mut capture: Option<StreamCapture>,
    stream: BashOutputStream,
    task: Arc<BashTask>,
    output_tx: broadcast::Sender<BashTaskOutputEvent>,
) -> tokio::task::JoinHandle<std::io::Result<Option<tokio::fs::File>>>
where
    R: tokio::io::AsyncRead + Send + Unpin + 'static,
{
    let prefix = match stream {
        BashOutputStream::Stdout => "",
        BashOutputStream::Stderr => "STDERR: ",
    };
    tokio::spawn(async move {
        let mut capture_error = None;
        let mut buf = vec![0u8; 4096];
        let mut buffered = reader.map(BufReader::new);
        while let Some(reader) = &mut buffered {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    // Serialize log writes so the preview event order matches the durable log order.
                    if capture
                        .as_ref()
                        .is_some_and(|(_, sender)| sender.is_closed())
                    {
                        capture = None;
                    }
                    if let Some((file, _)) = &mut capture {
                        let written = async {
                            file.write_all(&buf[..n]).await?;
                            file.flush().await
                        }
                        .await;
                        if let Err(error) = written {
                            capture_error = Some(error);
                            capture = None;
                        }
                    }
                    let mut f = writer.lock().await;
                    if !prefix.is_empty() {
                        let _ = f.write_all(prefix.as_bytes()).await;
                    }
                    let _ = f.write_all(&buf[..n]).await;
                    let _ = f.flush().await;
                    let event = {
                        let mut preview = task.preview.lock();
                        let mut durable = Vec::with_capacity(prefix.len() + n);
                        durable.extend_from_slice(prefix.as_bytes());
                        durable.extend_from_slice(&buf[..n]);
                        let (start_offset, next_offset, sequence, truncated) =
                            preview.append(&durable);
                        let info = task.info.read();
                        BashTaskOutputEvent {
                            task_id: info.task_id.clone(),
                            stream,
                            output: String::from_utf8_lossy(&durable).into_owned(),
                            start_offset,
                            next_offset,
                            sequence,
                            truncated,
                            log_path: info.log_path.clone(),
                            completed: false,
                        }
                    };
                    drop(f);
                    let _ = output_tx.send(event);
                    task.notify.notify_waiters();
                }
                Err(error) => {
                    capture_error = Some(error);
                    break;
                }
            }
        }
        if let Some(error) = capture_error {
            Err(error)
        } else {
            Ok(capture.map(|(file, _)| file))
        }
    })
}

fn simple_rand6() -> String {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    let chars = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut s = String::with_capacity(6);
    let mut x = nanos;
    for _ in 0..6 {
        s.push(chars[(x as usize) % chars.len()] as char);
        x = x.wrapping_mul(2_654_435_761).rotate_left(7) ^ (x >> 16);
    }
    s
}

#[cfg(test)]
#[path = "tests/bash_task_capture_test.rs"]
mod tests;
