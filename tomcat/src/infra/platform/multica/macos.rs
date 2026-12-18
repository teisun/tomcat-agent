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
    fn clear(&self) -> io::Result<()>;
    fn loaded_domain(&self, plist: &Path) -> io::Result<Option<String>>;
    fn unload(&self, domain: &str, plist: &Path) -> io::Result<()>;
}

struct Login;
impl Session for Login {
    fn current(&self) -> io::Result<String> {
        launchctl(&["getenv", KEY])
    }

    fn clear(&self) -> io::Result<()> {
        launchctl(&["unsetenv", KEY]).map(|_| ())
    }

    fn loaded_domain(&self, plist: &Path) -> io::Result<Option<String>> {
        // The first login hasn't loaded this file yet. Never boot out by label alone.
        let domain = format!("gui/{}", launchctl(&["manageruid"])?);
        let job = format!("{domain}/{LABEL}");
        let check = Command::new(LAUNCHCTL).args(["print", &job]).output()?;
        if check.status.code() == Some(113) {
            return Ok(None);
        } // service not found
        let expected = format!("path = {}", plist.display());
        if !check.status.success()
            || !String::from_utf8_lossy(&check.stdout)
                .lines()
                .any(|s| s.trim() == expected)
        {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        Ok(Some(domain))
    }

    fn unload(&self, domain: &str, plist: &Path) -> io::Result<()> {
        launchctl(&[
            "bootout",
            domain,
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

    fn install(&self) -> Result<fs::File, Error> {
        let dir = self.path.parent().ok_or(Error::Session)?;
        fs::create_dir_all(dir)?;
        if !handle_at_path(&open_no_follow(dir)?, dir)? {
            return Err(Error::Conflict);
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(self.data.as_bytes())?;
        tmp.as_file()
            .set_permissions(Permissions::from_mode(self.mode))?;
        tmp.persist_noclobber(&self.path)
            .map_err(|e| e.error.into())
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

fn artifacts(home: &Path) -> Result<[Artifact; 2], Error> {
    let bin = user_bin_dir(home);
    let quoted = text(&bin.join("tomcat"))?.replace('\'', "'\\''");
    Ok([
        bin.join("kiro-cli"),
        home.join(".tomcat/integrations/multica/kiro-acp"),
    ]
    .map(|path| Artifact {
        path,
        data: format!("#!/bin/sh\nexec '{quoted}' compat kiro \"$@\"\n"),
        mode: 0o755,
    }))
}

// Match the old release byte-for-byte for removal only. Never install this job.
fn legacy_plist(home: &Path, old: &Path) -> Result<Artifact, Error> {
    let xml = text(old)?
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
    Ok(plist)
}

fn executable(path: &Path) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(m) => Ok(m.is_file() && m.permissions().mode() & 0o111 != 0),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn publish(entries: &[Artifact; 2], installed: [bool; 2]) -> Result<(), Error> {
    let mut created = Vec::new();
    let result = (|| {
        // Publish the public name last. Never roll back an older working entry.
        for (entry, exists) in entries.iter().zip(installed).rev() {
            if !exists {
                created.push((entry, entry.install()?));
            }
        }
        for entry in entries {
            if !entry.present()? || !executable(&entry.path)? {
                return Err(Error::RepairEntries);
            }
        }
        Ok(())
    })();
    if result.is_err() {
        for (entry, file) in created.into_iter().rev() {
            // A concurrent enable can recreate identical bytes at a different inode.
            if handle_at_path(&file, &entry.path).unwrap_or(false) {
                entry.remove()?;
            }
        }
    }
    result
}

fn retire(
    session: &impl Session,
    saved: Option<(&Artifact, Option<String>)>,
    old: &str,
) -> Result<(), Error> {
    if let Some((plist, domain)) = saved {
        if let Some(domain) = domain {
            if plist.present()? {
                session.unload(&domain, &plist.path)?;
            }
        }
        plist.remove()?;
    }
    if session.current()? == old {
        session.clear()?;
    }
    Ok(())
}

fn configure(
    home: &Path,
    session: &impl Session,
    action: Action,
    discovery: io::Result<processes::Discovery>,
) -> Result<Report, Error> {
    let entries = artifacts(home)?;
    let old = text(&entries[1].path)?;
    let plist = legacy_plist(home, &entries[1].path)?;
    let current = session.current().map_err(|_| Error::Inspection)?;
    // Check the loaded job as well as the on-disk template before publishing.
    let saved = match plist.present() {
        Ok(true) => Some((
            &plist,
            session.loaded_domain(&plist.path).map_err(|e| {
                if e.kind() == io::ErrorKind::AlreadyExists {
                    Error::Conflict
                } else {
                    Error::Inspection
                }
            })?,
        )),
        Ok(false) => None,
        Err(Error::Conflict) if action == Action::Disable => None,
        Err(e) => return Err(e),
    };
    let report = |enabled| Report::Mac {
        enabled,
        processes: match &discovery {
            Ok(snapshot) => snapshot.report(&entries),
            Err(e) => Err(e.kind().into()),
        },
    };
    if action == Action::Disable {
        // Removing our private files must also work when another CLI is installed.
        retire(session, saved, old)?;
        for entry in &entries {
            match entry.remove() {
                Ok(()) | Err(Error::Conflict) => (),
                Err(e) => return Err(e),
            }
        }
        return Ok(report(false));
    }
    if !current.is_empty() && current != old {
        return Err(Error::Conflict);
    }
    let public = entries[0].present().map_err(|e| match e {
        Error::Conflict => Error::KiroConflict,
        Error::Io(_) => Error::Inspection,
        other => other,
    })?;
    let installed = [public, entries[1].present()?];
    if action == Action::Status {
        if installed == [false; 2] && saved.is_none() && current.is_empty() {
            return Ok(report(false));
        }
        if installed != [true; 2] || saved.is_some() || !current.is_empty() {
            return Err(Error::RepairEntries);
        }
    }
    if !executable(&user_bin_dir(home).join("tomcat"))? {
        return Err(Error::MissingCli);
    }
    for (entry, exists) in entries.iter().zip(installed) {
        if exists && !executable(&entry.path)? {
            return Err(Error::RepairEntries);
        }
    }
    if action == Action::Enable {
        discovery
            .as_ref()
            .map_err(|_| Error::Inspection)?
            .preflight(&entries)?;
        publish(&entries, installed)?;
        // Old Desktop processes can still pass the old absolute path. Both
        // entry points must stay usable even if retirement needs another try.
        if saved.is_some() || !current.is_empty() {
            retire(session, saved, old).map_err(|_| Error::Migration)?;
        }
    }
    Ok(report(true))
}

pub(crate) fn run(action: Action) -> Result<Report, Error> {
    let home = login_home()?;
    if action == Action::Enable {
        if let Some(value) = std::env::var_os(KEY).filter(|v| !v.is_empty()) {
            if !artifacts(&home)?
                .iter()
                .any(|entry| entry.path == Path::new(&value))
            {
                return Err(Error::Conflict);
            }
        }
    }
    configure(&home, &Login, action, processes::inspect(&home))
}

#[cfg(test)]
#[path = "../tests/multica_test.rs"]
mod tests;
