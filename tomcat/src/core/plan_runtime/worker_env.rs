//! Source the repository's approved environment hook in a disposable child shell.
//! Neither complete environment dump is a tool result or a file on disk.
use super::prod_reviewer::ProdReviewerDeps;
use crate::core::{permission::PermissionDecision, tools::primitive::PrimitiveOperation};
use crate::infra::platform::{posix_shell_for, EnvironmentSnapshot, ProcessTree};
use std::{collections::BTreeMap, io::Write, path::Path, process::Stdio, time::Duration};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;

pub(super) async fn load(
    deps: &ProdReviewerDeps,
    repo: &Path,
    cwd: &Path,
    source: &str,
    base: EnvironmentSnapshot,
    cancel: &CancellationToken,
) -> Result<EnvironmentSnapshot, String> {
    let path = repo.join(".agents/worker.env");
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(base),
        Ok(m)
            if m.is_file()
                && crate::infra::platform::canonicalize(&path).is_ok_and(|p| p == path) => {}
        Ok(_) => return Err("worker.env must be a regular file inside the source checkout".into()),
        Err(e) => return Err(e.to_string()),
    }
    let raw = path.to_str().ok_or("non-UTF-8 worker.env path")?;
    let script = deps
        .primitive
        .read_file(raw, "worker")
        .await
        .map_err(|e| e.to_string())?;
    // This is executable repository code, not merely permission to read the checkout.
    let invocation = ". .agents/worker.env";
    deps.bash_ast.check(invocation).map_err(|e| e.to_string())?;
    for decision in [
        deps.gate.check(PrimitiveOperation::Bash, raw),
        deps.gate.check_bash(invocation),
    ] {
        if let PermissionDecision::Deny { reason } = decision.map_err(|e| e.to_string())? {
            return Err(reason);
        }
    }
    let preview = format!(
        "Run {raw} as a shell script to initialize this Worker's environment (cwd: {}).",
        cwd.display()
    );
    tokio::select! {
        _ = cancel.cancelled() => return Err("Worker stopped during setup".into()),
        decision = deps.confirmation.confirm_from_worker(source,PrimitiveOperation::Bash,&preview,"worker") => {
            if decision.map_err(|e| e.to_string())? != crate::core::tools::contract::confirmation::ConfirmDecision::AllowOnce { return Err("worker.env execution denied".into()); }
        }
    }
    evaluate(&script, cwd, base, cancel).await
}

pub(super) async fn evaluate(
    script: &str,
    cwd: &Path,
    base: EnvironmentSnapshot,
    cancel: &CancellationToken,
) -> Result<EnvironmentSnapshot, String> {
    // Use exactly the bytes read before approval. The source checkout may change while waiting.
    let mut copy = tempfile::Builder::new()
        .suffix("-worker.env")
        .tempfile()
        .map_err(|e| e.to_string())?;
    copy.write_all(script.as_bytes())
        .map_err(|e| e.to_string())?;
    let shell = posix_shell_for(Some(&base), cwd).map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(shell);
    base.apply(cmd.as_std_mut());
    const SCRIPT: &str = "set -e; readonly TOMCAT_WORKER_SLOT TOMCAT_WORKTREE TOMCAT_AGENT_ACTIVE; command -p env -0; printf '\\0'; set -a; . \"$1\" >/dev/null; set +a; command -p env -0; printf '\\0'";
    cmd.current_dir(cwd)
        .args(["-c", SCRIPT, "worker.env"])
        .arg(copy.path())
        .env("TOMCAT_AGENT_ACTIVE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let (mut child, tree) = ProcessTree::spawn(&mut cmd).map_err(|e| e.to_string())?;
    let output = child.stdout.take().unwrap();
    let errors = child.stderr.take().unwrap();
    let read = async {
        let mut bytes = vec![];
        let mut err = vec![];
        let (n, m) = tokio::try_join!(
            bounded(output, &mut bytes, 8 << 20),
            bounded(errors, &mut err, 64 << 10)
        )
        .map_err(|e| e.to_string())?;
        if n > 8 << 20 || m > 64 << 10 {
            return Err("worker.env output too large".into());
        }
        let status = child.wait().await.map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!(
                "worker.env: {}",
                String::from_utf8_lossy(&err).trim()
            ));
        }
        decode(&bytes, &base)
    };
    let result = tokio::select! { r=read=>r, _=tokio::time::sleep(Duration::from_secs(15))=>Err("worker.env timed out".into()), _=cancel.cancelled()=>Err("Worker stopped during setup".into()) };
    if result.is_err() {
        let _ = tree.kill();
        let _ = child.wait().await;
    }
    result
}
async fn bounded(
    reader: impl tokio::io::AsyncRead + Unpin,
    buf: &mut Vec<u8>,
    limit: u64,
) -> std::io::Result<usize> {
    reader.take(limit + 1).read_to_end(buf).await
}
fn decode(bytes: &[u8], base: &EnvironmentSnapshot) -> Result<EnvironmentSnapshot, String> {
    let invalid = || "worker.env did not produce two complete environment snapshots".to_owned();
    let s = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let (before, after) = s
        .strip_suffix("\0\0")
        .and_then(|s| s.split_once("\0\0"))
        .ok_or_else(invalid)?;
    fn vars(s: &str) -> Result<BTreeMap<&str, &str>, String> {
        s.split('\0')
            .map(|v| {
                v.split_once('=')
                    .ok_or_else(|| "invalid worker.env entry".to_owned())
            })
            .collect()
    }
    let before = vars(before)?;
    let after = vars(after)?;
    let mut changes = BTreeMap::new();
    for (k, v) in after {
        if before.get(k) != Some(&v) {
            if [
                "TOMCAT_WORKER_SLOT",
                "TOMCAT_WORKTREE",
                "TOMCAT_AGENT_ACTIVE",
            ]
            .iter()
            .any(|key| key.eq_ignore_ascii_case(k))
            {
                return Err("worker.env changed a reserved variable".into());
            }
            changes.insert(k.to_owned(), v.to_owned());
        }
    }
    base.overlay(changes).map_err(|e| e.to_string())
}
