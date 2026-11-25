//! Git owns the work; the child transcript owns its identity. Never force-remove a checkout.
use crate::infra::platform::{canonicalize, EnvironmentSnapshot};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

/// File locks also cover two standalone CLI processes using the same machine/ports.
/// The file is intentionally not unlinked: close releases the lease even on process exit.
pub(crate) struct WorkerSlot {
    pub number: u8,
    _lock: fs::File,
}
impl WorkerSlot {
    pub fn reserve(root: &Path) -> Result<Self, String> {
        let dir = root.join("slots");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for number in 1..=crate::core::agent_registry::MAX_CONCURRENT_AGENTS as u8 {
            let lock = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(dir.join(format!("{number:02}.lock")))
                .map_err(|e| e.to_string())?;
            match FileExt::try_lock_exclusive(&lock) {
                Ok(()) => {
                    return Ok(Self {
                        number,
                        _lock: lock,
                    })
                }
                Err(e) if crate::infra::platform::is_lock_contended(&e) => continue,
                Err(e) => return Err(format!("cannot reserve Worker slot: {e}")),
            }
        }
        Err("all Worker slots are in use".into())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkerWorkspace {
    pub repo: PathBuf,
    pub worktree_path: PathBuf,
    pub branch: String,
    pub base_commit: String,
}

fn git<I, S>(cwd: &Path, args: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let out = git_output(cwd, args)?;
    if !out.status.success() {
        return Err(format!(
            "git in {}: {}",
            cwd.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout)
        .map(|s| s.trim_end_matches(['\r', '\n']).to_owned())
        .map_err(|_| "git returned a non-UTF-8 path or result".into())
}

fn git_output<I, S>(cwd: &Path, args: I) -> Result<std::process::Output, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    Command::new("git")
        .current_dir(cwd)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("-c")
        .arg(format!(
            "core.hooksPath={}",
            crate::infra::platform::NULL_DEVICE
        ))
        .args(args)
        .output()
        .map_err(|e| format!("git in {}: {e}", cwd.display()))
}
impl WorkerWorkspace {
    /// Resolve HEAD once: the recorded baseline is exactly what worktree add uses,
    /// even if the source checkout changes branch before the command completes.
    pub fn prepare(root: &Path, target: &Path, id: &str) -> Result<Self, String> {
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err("invalid Worker id".into());
        }
        let cwd = if target.is_file() {
            target.parent().ok_or("invalid repository path")?
        } else {
            target
        };
        let repo =
            canonicalize(git(cwd, ["rev-parse", "--show-toplevel"])?).map_err(|e| e.to_string())?;
        let base_commit = git(&repo, ["rev-parse", "--verify", "HEAD^{commit}"])?;
        let hash = format!("{:x}", Sha256::digest(repo.as_os_str().as_encoded_bytes()));
        // The storage root may not exist on first dispatch. Canonicalize the existing
        // ancestor so its identity stays stable after creation (e.g. /var vs /private/var).
        let root = crate::core::permission::gate::canonicalize_with_existing_ancestor(root);
        let dir = root.join(format!(
            "{}-{}",
            repo.file_name().unwrap_or_default().to_string_lossy(),
            &hash[..12]
        ));
        let suffix = id.rsplit('-').next().unwrap_or(id);
        if suffix.is_empty() {
            return Err("invalid Worker branch suffix".into());
        }
        Ok(Self {
            repo,
            worktree_path: dir.join(id),
            branch: format!("tomcat/worker-{suffix}"),
            base_commit,
        })
    }
    pub fn create(&self) -> Result<(), String> {
        fs::create_dir_all(
            self.worktree_path
                .parent()
                .ok_or("missing worktree parent")?,
        )
        .map_err(|e| e.to_string())?;
        git(
            &self.repo,
            [
                OsStr::new("worktree"),
                "add".as_ref(),
                "-b".as_ref(),
                self.branch.as_ref(),
                self.worktree_path.as_os_str(),
                self.base_commit.as_ref(),
            ],
        )
        .map(|_| ())
    }
    /// Never attach a replacement directory, switched branch, or different repository.
    pub(crate) fn reopen(&mut self, last_head: Option<&str>) -> Result<(), String> {
        let reference = format!("refs/heads/{}", self.branch);
        let missing = self.merge_state()? == "gone";
        if missing {
            if !matches!(fs::symlink_metadata(&self.worktree_path), Err(e) if e.kind() == io::ErrorKind::NotFound)
            {
                return Err(
                    "Worker checkout remains but its branch is missing; inspect it before resuming"
                        .into(),
                );
            }
            let head = last_head
                .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or(
                    "Worker branch is missing without a recorded head; restore it before resuming",
                )?;
            let base = git(&self.repo, ["rev-parse", "--verify", "HEAD^{commit}"])?;
            if !git_output(&self.repo, ["merge-base", "--is-ancestor", head, &base])?
                .status
                .success()
            {
                return Err("Worker branch is missing and its last head is not in the current checkout; restore the branch or switch back before resuming".into());
            }
            self.base_commit = base;
            return self.create();
        }
        match fs::symlink_metadata(&self.worktree_path) {
            Ok(meta) if meta.is_dir() => {
                let git_dir = |p: &Path| {
                    git(
                        p,
                        ["rev-parse", "--path-format=absolute", "--git-common-dir"],
                    )
                    .and_then(|s| canonicalize(s).map_err(|e| e.to_string()))
                };
                let root = git(&self.worktree_path, ["rev-parse", "--show-toplevel"])?;
                if canonicalize(root).map_err(|e| e.to_string())?
                    != canonicalize(&self.worktree_path).map_err(|e| e.to_string())?
                    || git_dir(&self.worktree_path)? != git_dir(&self.repo)?
                    || git(&self.worktree_path, ["symbolic-ref", "HEAD"])? != reference
                {
                    return Err("Worker checkout changed; inspect it before resuming".into());
                }
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => git(
                &self.repo,
                [
                    OsStr::new("worktree"),
                    "add".as_ref(),
                    "--".as_ref(),
                    self.worktree_path.as_os_str(),
                    self.branch.as_ref(),
                ],
            )
            .map(|_| ()),
            _ => Err("Worker checkout is not a directory; inspect it before resuming".into()),
        }
    }
    pub(crate) fn merge_state(&self) -> Result<&'static str, String> {
        let reference = format!("refs/heads/{}", self.branch);
        let probe = |args: &[&str]| -> Result<bool, String> {
            let out = git_output(&self.repo, args)?;
            match out.status.code() {
                Some(0) => Ok(true),
                Some(1) => Ok(false),
                _ => Err(format!(
                    "cannot inspect Worker branch in {}: {}",
                    self.repo.display(),
                    String::from_utf8_lossy(&out.stderr).trim()
                )),
            }
        };
        if !probe(&["show-ref", "--verify", "--quiet", &reference])? {
            return Ok("gone");
        }
        Ok(
            if probe(&["merge-base", "--is-ancestor", &reference, "HEAD"])? {
                "merged"
            } else {
                "unmerged"
            },
        )
    }
    /// A retained checkout or a branch not merged into this checkout is never forced away.
    pub(super) fn cleanup_merged_branch(&self) {
        if matches!(self.merge_state(), Ok("merged")) {
            let _ = git(&self.repo, ["branch", "-d", "--", &self.branch]);
        }
    }
    pub fn finish(&self) -> serde_json::Value {
        let head = git(
            &self.repo,
            [
                "rev-parse",
                "--verify",
                &format!("refs/heads/{}", self.branch),
            ],
        );
        let mut facts = serde_json::json!({"repo":self.repo,"branch":self.branch,"baseCommit":self.base_commit});
        if let Ok(head) = head {
            let range = format!("{}..{head}", self.base_commit);
            facts["headCommit"] = head.into();
            facts["commitCount"] = git(&self.repo, ["rev-list", "--count", &range])
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .into();
            facts["diffstat"] = git(
                &self.repo,
                ["diff", "--no-ext-diff", "--shortstat", &range, "--"],
            )
            .ok()
            .into();
        }
        match git(
            &self.repo,
            [
                OsStr::new("worktree"),
                "remove".as_ref(),
                "--".as_ref(),
                self.worktree_path.as_os_str(),
            ],
        ) {
            Ok(_) => facts["worktreePath"] = serde_json::Value::Null,
            Err(e) => {
                facts["worktreePath"] = serde_json::json!(self.worktree_path);
                facts["cleanupError"] = e.into();
                facts["uncommitted"] = git(
                    &self.worktree_path,
                    ["status", "--short", "--untracked-files=all"],
                )
                .ok()
                .into();
            }
        }
        facts
    }
    pub fn environment(
        &self,
        slot: &WorkerSlot,
        parent: &EnvironmentSnapshot,
    ) -> Result<EnvironmentSnapshot, String> {
        let path = self.repo.join(".agents/worker.env");
        let src = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let mut values = BTreeMap::from([
            ("TOMCAT_WORKER_SLOT".into(), format!("{:02}", slot.number)),
            (
                "TOMCAT_WORKTREE".into(),
                self.worktree_path
                    .to_str()
                    .ok_or("worktree path is not UTF-8")?
                    .to_owned(),
            ),
        ]);
        for (i, line) in src.lines().enumerate() {
            // dotenvy consults the *service process* for $ expansion. Protect the
            // placeholders while decoding dotenv quotes, then expand only against
            // this controller and this checkout. Never include the line in errors.
            let error = || {
                format!(
                    "{}:{}: invalid Worker environment assignment",
                    path.display(),
                    i + 1
                )
            };
            const MARK: &str = "\u{e000}";
            if line.contains(MARK) {
                return Err(error());
            }
            let escaped = line.replace('$', MARK);
            let Some(pair) = dotenvy::from_read_iter(escaped.as_bytes()).next() else {
                continue;
            };
            let (key, raw) = pair.map_err(|_| error())?;
            if [
                "TOMCAT_WORKER_SLOT",
                "TOMCAT_WORKTREE",
                "TOMCAT_AGENT_ACTIVE",
            ]
            .iter()
            .any(|reserved| key.eq_ignore_ascii_case(reserved))
            {
                return Err(error());
            }
            let mut value = String::new();
            let mut rest = raw.as_str();
            while let Some((prefix, after)) = rest.split_once(MARK) {
                value.push_str(prefix);
                if let Some(var) = after.strip_prefix('{') {
                    let (name, tail) = var.split_once('}').ok_or_else(error)?;
                    value.push_str(
                        values
                            .get(name)
                            .map(String::as_str)
                            .or_else(|| parent.get(name))
                            .ok_or_else(error)?,
                    );
                    rest = tail;
                } else {
                    value.push('$');
                    rest = after;
                }
            }
            value.push_str(rest);
            values.insert(key, value);
        }
        parent.overlay(values).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
#[path = "tests/worker_workspace_test.rs"]
mod tests;
