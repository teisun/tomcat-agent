use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

use crate::infra::error::AppError;

use super::DEFAULT_SESSION_KEY;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMode {
    Code,
    Claw,
}

impl SessionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Claw => "claw",
        }
    }
}

impl FromStr for SessionMode {
    type Err = AppError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "code" => Ok(Self::Code),
            "claw" => Ok(Self::Claw),
            other => Err(AppError::Config(crate::infra::i18n::tr(
                "session.invalidMode",
                &[("value", other)],
            ))),
        }
    }
}

pub fn resolve_session_mode(
    default_mode: &str,
    env_override: Option<&str>,
) -> Result<SessionMode, AppError> {
    SessionMode::from_str(env_override.unwrap_or(default_mode))
}

pub fn session_key_for(mode: SessionMode, cwd: &Path) -> String {
    session_key_for_agent("main", mode, cwd)
}

pub fn session_key_for_agent(agent_id: &str, mode: SessionMode, cwd: &Path) -> String {
    SessionScope::resolve(agent_id, mode, cwd).key
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repository {
    pub common_dir: PathBuf,
    pub worktree: bool,
}

/// The key owns execution and current. Repository membership only broadens visibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionScope {
    pub key: String,
    pub repository: Option<Repository>,
}

impl<T: Into<String>> From<T> for SessionScope {
    fn from(key: T) -> Self {
        Self {
            key: key.into(),
            repository: None,
        }
    }
}

impl SessionScope {
    pub fn resolve(agent_id: &str, mode: SessionMode, cwd: &Path) -> Self {
        if mode == SessionMode::Claw {
            return if agent_id == "main" {
                DEFAULT_SESSION_KEY.into()
            } else {
                format!("agent:{agent_id}:main").into()
            };
        }
        Self::resolve_code(agent_id, cwd).0
    }

    /// Derive the execution key and the persisted project root from the same Git snapshot.
    pub(crate) fn resolve_code(agent_id: &str, cwd: &Path) -> (Self, PathBuf) {
        let (root, repository) = git_layout(cwd).unwrap_or_else(|| (stable_path(cwd), None));
        let id = fnv1a_hex(stable_path_string(&root).as_bytes());
        let scope = Self {
            key: format!("agent:{agent_id}:proj:{id}"),
            repository,
        };
        (scope, root)
    }

    pub fn sees(&self, other: &Self) -> bool {
        self.key == other.key
            || matches!(
                (&self.repository, &other.repository),
                (Some(a), Some(b)) if a.common_dir == b.common_dir
            )
    }
}

pub fn project_root(cwd: &Path) -> PathBuf {
    git_layout(cwd)
        .map(|(root, _)| root)
        .unwrap_or_else(|| stable_path(cwd))
}

pub fn fnv1a_hex(bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x00000100000001B3);
    }
    format!("{hash:016x}")
}

fn git_layout(cwd: &Path) -> Option<(PathBuf, Option<Repository>)> {
    let output = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .arg("rev-parse")
        .args(["--show-toplevel", "--git-dir", "--git-common-dir"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let mut paths = text.lines();
    // An ambiguous multi-line path must never identify a different project.
    let root = paths.next()?.trim();
    let git = paths.next()?;
    let common = paths.next()?;
    if root.is_empty() || git.is_empty() || common.is_empty() || paths.next().is_some() {
        return None;
    }
    let root = stable_path(Path::new(root));
    let resolve = |path: &str| crate::infra::platform::canonicalize(cwd.join(path)).ok();
    let repository = resolve(git)
        .zip(resolve(common))
        .map(|(git_dir, common_dir)| Repository {
            worktree: git_dir != common_dir,
            common_dir,
        });
    Some((root, repository))
}

fn stable_path(path: &Path) -> PathBuf {
    crate::infra::platform::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn stable_path_string(path: &Path) -> String {
    stable_path(path).to_string_lossy().replace('\\', "/")
}
