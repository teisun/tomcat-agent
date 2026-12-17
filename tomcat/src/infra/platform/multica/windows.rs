//! Multica accepts a single path, not a command line. The launcher is version-independent:
//! it always delegates to the current user CLI, even after an in-place VSIX upgrade.
use super::{Action, Error};
use crate::infra::platform::{handle_at_path, open_no_follow, user_bin_dir};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod registry;
#[cfg(windows)]
pub(crate) use registry::run;

fn entry_path(home: &Path, hash: impl std::fmt::LowerHex) -> PathBuf {
    home.join(".tomcat")
        .join("integrations")
        .join("multica")
        .join(format!("kiro-acp-{hash:x}.exe"))
}

// A stored path can refer to a previous build. Accept only this exact private directory,
// the launcher's filename format and a matching content hash. Never run a file to identify it.
fn present(path: &Path, home: &Path) -> Result<bool, Error> {
    let mut file = match open_no_follow(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    if !file.metadata()?.is_file() || !handle_at_path(&file, path)? {
        return Err(Error::Conflict);
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    let expected = entry_path(home, hash.finalize());
    if path != expected {
        return Err(Error::Conflict);
    }
    Ok(true)
}

fn install(path: &Path, launcher: &[u8]) -> Result<(), Error> {
    let dir = path.parent().ok_or(Error::Session)?;
    fs::create_dir_all(dir)?;
    if !handle_at_path(&open_no_follow(dir)?, dir)? {
        return Err(Error::Conflict);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(launcher)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path).map_err(|err| err.error)?;
    Ok(())
}

// Keep filesystem policy testable without touching the login account or broadcasting.
fn configure(
    home: &Path,
    launcher: &[u8],
    action: Action,
    saved: Option<&str>,
    publish: impl FnOnce(Option<&str>) -> Result<(), Error>,
) -> Result<bool, Error> {
    if saved.is_none() && action != Action::Enable {
        return Ok(false);
    }
    let desired = entry_path(home, Sha256::digest(launcher));
    let path = saved.map(Path::new).unwrap_or(&desired);
    if path.parent() != desired.parent()
        || !path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("kiro-acp-")?.strip_suffix(".exe"))
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(Error::Conflict);
    }
    let installed = present(path, home)?;
    if !installed && path != desired {
        return Err(Error::Conflict);
    }
    if action == Action::Disable {
        publish(None)?;
        if installed && present(path, home)? {
            fs::remove_file(path)?;
        }
        return Ok(false);
    }
    if !user_bin_dir(home).join("tomcat.exe").is_file() {
        return Err(Error::MissingCli);
    }
    if action == Action::Status {
        return if installed {
            Ok(true)
        } else {
            Err(Error::Incomplete)
        };
    }
    if installed && saved.is_some() {
        return Ok(true);
    }
    let desired_text = desired.to_str().ok_or(Error::Session)?;
    let created = !installed;
    if created {
        install(&desired, launcher)?;
    }
    if let Err(err) = publish(Some(desired_text)) {
        if created && present(&desired, home)? {
            fs::remove_file(&desired)?;
        }
        return Err(err);
    }
    Ok(true)
}

#[cfg(test)]
#[path = "../tests/multica_windows_test.rs"]
mod tests;
