//! Install only into a private sibling directory. A published package is never
//! a working directory for npm; the hot path needs just two metadata lookups.
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::Arc;
use std::time::Duration;

use fs2::FileExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::time::{sleep, sleep_until, Instant};
use tokio_util::sync::CancellationToken;

use super::builtin::Builtin;
use super::failure::{FailureKind, McpFailure};
use super::transport::{child_command, spawn_failure};
use crate::infra::error::AppError;
use crate::infra::platform::{EnvironmentSnapshot, ProcessTree};

pub(super) const INSTALL_TIMEOUT: Duration = Duration::from_secs(120);
const READY: &str = ".ready";

type Result<T> = std::result::Result<T, McpFailure>;
fn failed() -> McpFailure {
    McpFailure::new(FailureKind::Configuration, "prepare_failed")
}
fn timeout() -> McpFailure {
    McpFailure::new(FailureKind::Timeout, "prepare_timeout")
}
fn cancelled() -> McpFailure {
    McpFailure::new(FailureKind::Cancelled, "prepare")
}

pub(super) struct Package {
    spec: &'static Builtin,
    target: PathBuf,
    environment: Option<Arc<EnvironmentSnapshot>>,
}

impl Package {
    pub fn new(
        spec: &'static Builtin,
        cache: &Path,
        environment: Option<Arc<EnvironmentSnapshot>>,
    ) -> Self {
        let digest = Sha256::new()
            .chain_update(spec.manifest)
            .chain_update(spec.lock)
            .finalize();
        let target = cache
            .join("mcp")
            .join(spec.name)
            .join(&format!("{digest:x}")[..16]);
        Self {
            spec,
            target,
            environment,
        }
    }

    pub fn entry(&self) -> PathBuf {
        self.target.join(self.spec.entry)
    }

    pub fn launch_args(&self) -> Vec<String> {
        std::iter::once(self.entry().to_string_lossy().into_owned())
            .chain(self.spec.server_args.iter().copied().map(String::from))
            .collect()
    }

    fn matches_version(&self, probe: &Output) -> bool {
        probe.status.success()
            && String::from_utf8_lossy(&probe.stdout)
                .split_whitespace()
                .last()
                == Some(self.spec.version)
    }

    fn ready(&self) -> bool {
        self.target.join(READY).is_file() && self.entry().is_file()
    }

    fn installation_id(&self) -> Option<String> {
        fs::read_to_string(self.target.join(READY)).ok()
    }

    /// Probe only after an early exit. A missing/old Node is not package damage.
    pub async fn prepare(
        &self,
        diagnose: bool,
        cancel: &CancellationToken,
        deadline: Instant,
        reserve: impl FnOnce() -> Result<Instant>,
    ) -> Result<()> {
        let mut broken = None;
        if self.ready() {
            if !diagnose {
                return Ok(());
            }
            let check = Preparation {
                package: self,
                cancel,
                deadline,
            };
            broken = Some(self.installation_id().ok_or_else(failed)?);
            check.check_node(&self.target).await?;
            let probe = check.probe(&self.target).await?;
            if self.matches_version(&probe) {
                return Ok(());
            }
        }
        Preparation {
            package: self,
            cancel,
            deadline: reserve()?,
        }
        .install(broken)
        .await
    }
}

struct Preparation<'a> {
    package: &'a Package,
    cancel: &'a CancellationToken,
    deadline: Instant,
}

impl Preparation<'_> {
    fn check(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Err(cancelled());
        }
        if Instant::now() >= self.deadline {
            return Err(timeout());
        }
        Ok(())
    }

    async fn lock(&self) -> Result<File> {
        let path = self.package.target.with_extension("lock");
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|_| failed())?;
        loop {
            self.check()?;
            match FileExt::try_lock_exclusive(&lock) {
                Ok(()) => return Ok(lock),
                Err(e) if crate::infra::platform::is_lock_contended(&e) => {
                    tokio::select! {
                        _ = self.cancel.cancelled() => return Err(cancelled()),
                        _ = sleep_until(self.deadline) => return Err(timeout()),
                        _ = sleep(Duration::from_millis(100)) => (),
                    }
                }
                Err(_) => return Err(failed()),
            }
        }
    }

    async fn install(&self, broken: Option<String>) -> Result<()> {
        self.check()?;
        let pkg = self.package;
        let target = &pkg.target;
        let parent = target.parent().ok_or_else(failed)?;
        fs::create_dir_all(parent).map_err(|_| failed())?;
        let _lock = self.lock().await?;
        if pkg.ready() && (broken.is_none() || pkg.installation_id() != broken) {
            return Ok(());
        }
        let prefix = format!("{}.tmp-", target.file_name().unwrap().to_string_lossy());
        for item in fs::read_dir(parent).map_err(|_| failed())?.flatten() {
            if item.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = tokio::fs::remove_dir_all(item.path()).await;
            }
        }
        let staging = tempfile::Builder::new()
            .prefix(&prefix)
            .tempdir_in(parent)
            .map_err(|_| failed())?;
        let dir = staging.path();
        fs::write(dir.join("package.json"), pkg.spec.manifest).map_err(|_| failed())?;
        fs::write(dir.join("package-lock.json"), pkg.spec.lock).map_err(|_| failed())?;
        self.check_node(dir).await?;
        let installed = self
            .run(
                dir,
                "npm",
                &["ci", "--ignore-scripts", "--no-audit", "--no-fund"],
            )
            .await?;
        if !installed.status.success() {
            return Err(process_failure(&installed.stderr));
        }
        let probe = self.probe(dir).await?;
        if !pkg.matches_version(&probe) {
            return Err(process_failure(&probe.stderr));
        }
        fs::write(dir.join(READY), uuid::Uuid::new_v4().to_string()).map_err(|_| failed())?;
        self.check()?;
        if target.exists() {
            tokio::fs::remove_dir_all(target)
                .await
                .map_err(|_| failed())?;
        }
        for retry in 0..=4 {
            self.check()?;
            match fs::rename(dir, target) {
                Ok(()) => return Ok(()),
                Err(error)
                    if retry < 4 && crate::infra::platform::is_transient_rename_error(&error) =>
                {
                    sleep(Duration::from_millis(50)).await;
                }
                Err(_) => return Err(failed()),
            }
        }
        Err(failed())
    }

    async fn check_node(&self, dir: &Path) -> Result<()> {
        let output = self.run(dir, "node", &["--version"]).await?;
        let major = String::from_utf8_lossy(&output.stdout)
            .trim()
            .trim_start_matches('v')
            .split('.')
            .next()
            .and_then(|v| v.parse::<u32>().ok());
        if output.status.success() && major.is_some_and(|n| n >= 20) {
            Ok(())
        } else {
            Err(process_failure(&output.stderr))
        }
    }

    // Only a completed, negative probe warrants replacing a published package.
    // Spawn, cancellation and deadline errors must propagate without reinstalling.
    async fn probe(&self, dir: &Path) -> Result<Output> {
        self.run(dir, "node", &[self.package.spec.entry, "--version"])
            .await
    }

    async fn run(&self, dir: &Path, program: &str, args: &[&str]) -> Result<Output> {
        self.check()?;
        let environment = self.package.environment.as_deref();
        let mut cmd =
            child_command(program, dir, &Default::default(), environment).map_err(|error| {
                match error {
                    AppError::Io(e) => spawn_failure(&e),
                    _ => failed(),
                }
            })?;
        let install = program == "npm";
        cmd.current_dir(dir)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::piped());
        if install {
            cmd.stdout(Stdio::null());
            if let Some(env) = environment {
                cmd.envs(env.iter().filter(|(name, _)| npm_variable(name)));
            } else {
                cmd.envs(
                    std::env::vars_os().filter(|(name, _)| name.to_str().is_some_and(npm_variable)),
                );
            }
        } else {
            cmd.stdout(Stdio::piped());
        }
        let (mut child, tree) =
            ProcessTree::spawn(&mut cmd).map_err(|error| spawn_failure(&error))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let result = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(cancelled()),
            _ = sleep_until(self.deadline) => Err(timeout()),
            result = async {
                let (status, stdout, stderr) = tokio::try_join!(
                    child.wait(), drain_tail(stdout), drain_tail(stderr),
                ).map_err(|_| failed())?;
                Ok(Output { status, stdout, stderr })
            } => result,
        };
        if result.is_err() {
            // Do not release the publication lock until the installer has exited.
            let _ = tree.kill();
            let _ = child.wait().await;
        }
        result
    }
}

// Drain through EOF even for an unterminated line bigger than the OS pipe.
// Both readers live inside the same cancellation/deadline scope as child.wait().
async fn drain_tail(stream: Option<impl tokio::io::AsyncRead + Unpin>) -> std::io::Result<Vec<u8>> {
    let Some(mut stream) = stream else {
        return Ok(Vec::new());
    };
    const LIMIT: usize = 4096;
    let mut tail = std::collections::VecDeque::<u8>::with_capacity(LIMIT);
    let mut buf = vec![0; LIMIT];
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            return Ok(tail.into());
        }
        tail.drain(..(tail.len() + n).saturating_sub(LIMIT));
        tail.extend(&buf[..n]);
    }
}

fn process_failure(stderr: &[u8]) -> McpFailure {
    let mut failure = failed();
    let text = String::from_utf8_lossy(stderr);
    let mut lines: Vec<_> = text
        .lines()
        .rev()
        .map(str::trim)
        .filter_map(diagnostic)
        .take(3)
        .collect();
    if !lines.is_empty() {
        lines.reverse();
        let detail: String = lines.join("; ").chars().take(500).collect();
        failure.preparation_detail = Some(detail.into_boxed_str());
    }
    failure
}

// This travels through Display/Debug to logs as well as the UI. Never forward
// arbitrary npm prose, URLs, paths, environment assignments or HTTP bodies.
fn diagnostic(line: &str) -> Option<&str> {
    let body = line
        .strip_prefix("npm error ")
        .or_else(|| line.strip_prefix("npm ERR! "))
        .unwrap_or(line);
    let code = body
        .strip_prefix("code ")
        .or_else(|| body.strip_prefix("code: '"))
        .unwrap_or(body)
        .split_ascii_whitespace()
        .next()?
        .trim_end_matches(['\'', ',']);
    if code.len() > 64
        || !code
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
        || !(code.starts_with('E') || code == "MODULE_NOT_FOUND" || code.starts_with("UNABLE_"))
    {
        return None;
    }
    // Short, plain cause phrases are useful; drop all other context.
    match body.strip_prefix(code).map(str::trim) {
        Some(
            "registry down"
            | "connection refused"
            | "permission denied"
            | "no space left on device"
            | "network timeout",
        ) => Some(body),
        _ => Some(code),
    }
}

fn npm_variable(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "http_proxy" | "https_proxy" | "no_proxy")
        || name.starts_with("npm_config_")
}

#[cfg(test)]
#[path = "tests/builtin_package_test.rs"]
mod tests;
