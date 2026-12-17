use super::{Action, Error, Report};
use crate::infra::platform::{handle_at_path, home_dir, open_no_follow, user_bin_dir};
use std::ffi::CStr;
use std::fs::{self, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

mod processes;

const KEY: &str = "MULTICA_KIRO_PATH";
const LABEL: &str = "com.tomcat.multica";
const LAUNCHCTL: &str = "/bin/launchctl";

// launchctl addresses the GUI domain, not $HOME. Reject sudo, SSH and synthetic homes.
fn login_home() -> Result<PathBuf, Error> {
    let home = home_dir()
        .filter(|p| p.is_absolute())
        .ok_or(Error::Session)?;
    let mut buf = vec![0; 16384];
    let mut entry = std::mem::MaybeUninit::uninit();
    let mut found = std::ptr::null_mut();
    // SAFETY: getpwuid_r writes into the supplied record and caller-owned byte buffer.
    let matches = unsafe {
        let uid = libc::getuid();
        uid != 0
            && uid == libc::geteuid()
            && libc::getpwuid_r(
                uid,
                entry.as_mut_ptr(),
                buf.as_mut_ptr(),
                buf.len(),
                &mut found,
            ) == 0
            && !found.is_null()
            && !(*found).pw_dir.is_null()
            && CStr::from_ptr((*found).pw_dir).to_bytes() == home.as_os_str().as_bytes()
    };
    if !matches
        || std::env::var_os("SSH_CONNECTION").is_some()
        || launchctl(&["managername"])? != "Aqua"
    {
        return Err(Error::Session);
    }
    Ok(home)
}

fn launchctl(args: &[&str]) -> io::Result<String> {
    let out = Command::new(LAUNCHCTL).args(args).output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "launchctl {}: {}",
            args[0], out.status
        )));
    }
    let value =
        String::from_utf8(out.stdout).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    Ok(value.strip_suffix('\n').unwrap_or(&value).to_owned())
}

trait Session {
    fn current(&self) -> io::Result<String>;
    fn set(&self, value: Option<&str>) -> io::Result<()>;
    fn unload(&self, plist: &Path) -> io::Result<()>;
}

struct Login;
impl Session for Login {
    fn current(&self) -> io::Result<String> {
        launchctl(&["getenv", KEY])
    }

    fn set(&self, value: Option<&str>) -> io::Result<()> {
        match value {
            Some(path) => launchctl(&["setenv", KEY, path])?,
            None => launchctl(&["unsetenv", KEY])?,
        };
        Ok(())
    }

    fn unload(&self, plist: &Path) -> io::Result<()> {
        // The first login hasn't loaded this file yet. Never boot out by label alone.
        let domain = format!("gui/{}", launchctl(&["manageruid"])?);
        let job = format!("{domain}/{LABEL}");
        let check = Command::new(LAUNCHCTL).args(["print", &job]).output()?;
        if check.status.code() == Some(113) {
            return Ok(());
        } // service not found
        let expected = format!("path = {}", plist.display());
        if !check.status.success()
            || !String::from_utf8_lossy(&check.stdout)
                .lines()
                .any(|s| s.trim() == expected)
        {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        launchctl(&[
            "bootout",
            &domain,
            plist.to_str().ok_or(io::ErrorKind::InvalidInput)?,
        ])?;
        Ok(())
    }
}

struct Artifact {
    path: PathBuf,
    data: String,
    mode: u32,
}

impl Artifact {
    // A filename or plist label alone is not proof of ownership.
    fn present(&self) -> Result<bool, Error> {
        let mut file = match open_no_follow(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(Error::Conflict),
            result => result?,
        };
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.len() != self.data.len() as u64
            || !handle_at_path(&file, &self.path)?
        {
            return Err(Error::Conflict);
        }
        let mut bytes = vec![0; self.data.len()];
        file.read_exact(&mut bytes)?;
        if bytes != self.data.as_bytes() {
            return Err(Error::Conflict);
        }
        Ok(true)
    }

    fn install(&self) -> Result<(), Error> {
        let dir = self.path.parent().ok_or(Error::Session)?;
        fs::create_dir_all(dir)?;
        if !handle_at_path(&open_no_follow(dir)?, dir)? {
            return Err(Error::Conflict);
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(self.data.as_bytes())?;
        tmp.as_file()
            .set_permissions(Permissions::from_mode(self.mode))?;
        tmp.persist_noclobber(&self.path).map_err(|e| e.error)?;
        Ok(())
    }

    fn remove(&self) -> Result<(), Error> {
        if self.present()? {
            fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

fn text(path: &Path) -> Result<&str, Error> {
    path.to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(Error::Session)
}

fn artifacts(home: &Path) -> Result<(Artifact, Artifact), Error> {
    let cli = user_bin_dir(home).join("tomcat");
    let quoted = text(&cli)?.replace('\'', "'\\''");
    let entry = Artifact {
        path: home.join(".tomcat/integrations/multica/kiro-acp"),
        data: format!("#!/bin/sh\nexec '{quoted}' compat kiro \"$@\"\n"),
        mode: 0o755,
    };
    let xml = text(&entry.path)?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let plist = Artifact {
        path: home
            .join("Library/LaunchAgents")
            .join(format!("{LABEL}.plist")),
        data: format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{LABEL}</string>
<key>ProgramArguments</key><array>
<string>{LAUNCHCTL}</string><string>setenv</string><string>{KEY}</string><string>{xml}</string>
</array>
<key>RunAtLoad</key><true/>
</dict></plist>
"#
        ),
        mode: 0o644,
    };
    Ok((entry, plist))
}

fn executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn configure(
    home: &Path,
    session: &impl Session,
    action: Action,
) -> Result<Option<PathBuf>, Error> {
    let (entry, plist) = artifacts(home)?;
    let path = text(&entry.path)?;
    let current = session.current()?;
    if !current.is_empty() && current != path {
        return Err(Error::Conflict);
    }
    let installed = entry.present()?;
    let saved = plist.present()?;
    let active = current == path;
    if action == Action::Disable {
        if saved {
            session.unload(&plist.path)?;
            plist.remove()?;
        }
        if active && session.current()? == path {
            session.set(None)?;
        }
        if installed {
            entry.remove()?;
        }
        return Ok(None);
    }
    if action == Action::Status {
        if !active && !installed && !saved {
            return Ok(None);
        }
        if !(active && installed && saved) {
            return Err(Error::Incomplete);
        }
    }
    if !executable(&user_bin_dir(home).join("tomcat")) {
        return Err(Error::MissingCli);
    }
    if installed && !executable(&entry.path) {
        return Err(Error::Incomplete);
    }
    // Publish the session value last. A failed enable never removes pre-existing files.
    if !installed {
        entry.install()?;
    }
    let mut created_plist = false;
    let result = (|| {
        if !saved {
            plist.install()?;
            created_plist = true;
        }
        if !active {
            if !session.current()?.is_empty() {
                return Err(Error::Conflict);
            }
            session.set(Some(path))?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        if created_plist {
            plist.remove()?;
        }
        if !installed {
            entry.remove()?;
        }
        return Err(error);
    }
    Ok(Some(entry.path))
}

pub(crate) fn run(action: Action) -> Result<Report, Error> {
    let home = login_home()?;
    let expected = configure(&home, &Login, action)?;
    Ok(Report::Mac {
        enabled: expected.is_some(),
        processes: processes::inspect(expected.as_deref()),
    })
}

#[cfg(test)]
#[path = "../tests/multica_test.rs"]
mod tests;
