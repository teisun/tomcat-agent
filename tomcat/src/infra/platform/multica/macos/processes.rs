//! Inspect only Multica for this uid. Keep just the search directories and override,
//! never print or persist process arguments or environment values.
use super::super::{Error, Processes, Resolution};
use super::{executable, Artifact};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::{env, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Desktop,
    Daemon,
}

fn candidate(exe: &[u8]) -> Option<Kind> {
    if exe.ends_with(b"/Multica.app/Contents/MacOS/Multica") {
        Some(Kind::Desktop)
    } else if exe
        .ends_with(b"/Multica.app/Contents/Resources/app.asar.unpacked/resources/bin/multica")
    {
        Some(Kind::Daemon)
    } else {
        None
    }
}

pub(super) struct Process {
    pub kind: Kind,
    pub pinned: Option<PathBuf>,
    pub dirs: Vec<PathBuf>,
}

#[derive(Default)]
pub(super) struct Discovery {
    pub dirs: Vec<PathBuf>,
    pub running: Vec<Process>,
}

fn search_dirs(path: &OsStr) -> Vec<PathBuf> {
    env::split_paths(path)
        .filter(|p| !p.as_os_str().is_empty())
        .collect()
}

impl Discovery {
    // Check the union, not just the first hit: installing ahead of a real CLI
    // would change what the user's terminal runs, even if Desktop found ours.
    pub(super) fn preflight(&self, entries: &[Artifact; 2]) -> Result<(), Error> {
        let mut checked = HashSet::new();
        for process in &self.running {
            if process
                .pinned
                .as_ref()
                .is_some_and(|p| !entries.iter().any(|e| e.path == *p))
            {
                return Err(Error::Conflict);
            }
        }
        for dir in self
            .dirs
            .iter()
            .chain(self.running.iter().flat_map(|p| &p.dirs))
        {
            if !checked.insert(dir) {
                continue;
            }
            if !dir.is_absolute() {
                return Err(Error::Inspection);
            }
            let path = dir.join("kiro-cli");
            if path != entries[0].path && executable(&path).map_err(|_| Error::Inspection)? {
                return Err(Error::KiroConflict);
            }
        }
        Ok(())
    }

    pub(super) fn report(&self, entries: &[Artifact; 2]) -> io::Result<Processes> {
        let mut result = Processes::default();
        for process in &self.running {
            let resolution = if let Some(path) = &process.pinned {
                result.legacy_path |= path == &entries[1].path;
                resolve(path, entries)?
            } else {
                let mut found = Resolution::Missing;
                for dir in &process.dirs {
                    if !dir.is_absolute() {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    found = resolve(&dir.join("kiro-cli"), entries)?;
                    if found != Resolution::Missing {
                        break;
                    }
                }
                found
            };
            match process.kind {
                Kind::Desktop => result.desktop.push(resolution),
                Kind::Daemon => result.daemon.push(resolution),
            }
        }
        Ok(result)
    }
}

fn resolve(path: &Path, entries: &[Artifact; 2]) -> io::Result<Resolution> {
    if !path.is_absolute() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if !executable(path)? {
        return Ok(Resolution::Missing);
    }
    if let Some(entry) = entries.iter().find(|a| a.path == path) {
        match entry.present() {
            Ok(true) => return Ok(Resolution::Ours),
            Ok(false) => return Ok(Resolution::Missing),
            Err(Error::Io(e)) => return Err(e),
            Err(_) => (),
        }
    }
    Ok(Resolution::Other)
}

// Darwin's KERN_PROCARGS2: native argc, executable path + NUL padding, argv, envp.
fn startup(kind: Kind, raw: &[u8]) -> Option<Option<Process>> {
    let argc = i32::from_ne_bytes(raw.get(..4)?.try_into().ok()?);
    if argc <= 0 {
        return None;
    }
    let rest = &raw[4..];
    let end = rest.iter().position(|&b| b == 0)?;
    let start = end + rest[end..].iter().position(|&b| b != 0)?;
    let mut fields = rest[start..].split(|&b| b == 0);
    let mut daemon = false;
    for _ in 0..argc {
        daemon |= fields.next()? == b"daemon";
    }
    let mut desktop_launch = false;
    let mut pinned = None;
    let mut dirs = Vec::new();
    for item in fields.take_while(|s| !s.is_empty()) {
        desktop_launch |= item == b"MULTICA_LAUNCHED_BY=desktop";
        if let Some(value) = item
            .strip_prefix(b"MULTICA_KIRO_PATH=")
            .map(<[u8]>::trim_ascii)
            .filter(|v| !v.is_empty())
        {
            pinned = Some(PathBuf::from(OsStr::from_bytes(value)));
        } else if let Some(value) = item.strip_prefix(b"PATH=") {
            dirs = search_dirs(OsStr::from_bytes(value));
        }
    }
    Some(
        (kind == Kind::Desktop || daemon && desktop_launch).then_some(Process {
            kind,
            pinned,
            dirs,
        }),
    )
}

pub(super) fn inspect(home: &Path) -> io::Result<Discovery> {
    const PROC_UID_ONLY: u32 = 4; // <sys/proc_info.h>

    // SAFETY: proc_listpids accepts a null buffer for sizing; both calls return byte counts.
    let uid = unsafe { libc::geteuid() };
    let size = unsafe { libc::proc_listpids(PROC_UID_ONLY, uid, std::ptr::null_mut(), 0) };
    if size <= 0 {
        return Err(io::Error::last_os_error());
    }
    let mut pids = vec![0i32; size as usize / 4 + 32];
    let capacity = std::mem::size_of_val(pids.as_slice()) as i32;
    // SAFETY: the output buffer contains capacity writable bytes aligned for pid_t.
    let n = unsafe { libc::proc_listpids(PROC_UID_ONLY, uid, pids.as_mut_ptr().cast(), capacity) };
    if n <= 0 || n >= capacity {
        return Err(io::Error::other("proc_listpids"));
    }
    let defaults = [
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        super::user_bin_dir(home),
    ];
    let mut dirs = search_dirs(&env::var_os("PATH").unwrap_or_default());
    dirs.extend_from_slice(&defaults);
    let mut running = Vec::new();
    let mut exe = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: sysconf has no pointer arguments.
    let limit = unsafe { libc::sysconf(libc::_SC_ARG_MAX) };
    if limit < 1 {
        return Err(io::Error::last_os_error());
    }
    let mut buf = vec![0u8; limit as usize];
    for &pid in &pids[..n as usize / 4] {
        // SAFETY: exe has the exact size passed to proc_pidpath.
        let len = unsafe { libc::proc_pidpath(pid, exe.as_mut_ptr().cast(), exe.len() as u32) };
        if len <= 0 {
            let err = io::Error::last_os_error();
            if matches!(err.raw_os_error(), Some(libc::ESRCH | libc::ENOENT)) {
                continue;
            }
            // A protected, unrelated process must not disable integration. If it
            // could be Multica, do not silently treat the failed lookup as absent.
            let mut name = [0u8; 64];
            // SAFETY: name is writable for the supplied byte count.
            let n = unsafe { libc::proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) };
            if n > 0 && !name[..n as usize].eq_ignore_ascii_case(b"multica") {
                continue;
            }
            return Err(err);
        }
        let Some(kind) = candidate(&exe[..len as usize]) else {
            continue;
        };
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut used = buf.len();
        // SAFETY: three initialized MIB integers, valid result buffer, no new value.
        if unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buf.as_mut_ptr().cast(),
                &mut used,
                std::ptr::null_mut(),
                0,
            )
        } != 0
        {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ESRCH) {
                continue;
            }
            return Err(err);
        }
        if let Some(mut process) = startup(kind, &buf[..used]).ok_or(io::ErrorKind::InvalidData)? {
            // Desktop appends these after exec; the daemon already has its final PATH.
            if kind == Kind::Desktop {
                process.dirs.extend_from_slice(&defaults);
            }
            running.push(process);
        }
    }
    Ok(Discovery { dirs, running })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separates_environment_from_arguments_and_ignores_non_daemon_children() {
        let raw = b"\x03\0\0\0/bin/multica\0\0multica\0daemon\0MULTICA_KIRO_PATH=wrong\0MULTICA_LAUNCHED_BY=desktop\0MULTICA_KIRO_PATH=/A B/kiro-acp\0PATH=/bin::/A B\0\0";
        let process = startup(Kind::Daemon, raw).unwrap().unwrap();
        assert_eq!(process.pinned.as_deref(), Some(Path::new("/A B/kiro-acp")));
        assert_eq!(process.dirs, [PathBuf::from("/bin"), PathBuf::from("/A B")]);
        assert!(search_dirs(OsStr::new("")).is_empty());
        assert!(matches!(
            startup(
                Kind::Daemon,
                b"\x01\0\0\0/bin/multica\0multica\0MULTICA_LAUNCHED_BY=desktop\0"
            ),
            Some(None)
        ));
        assert!(startup(Kind::Desktop, b"truncated").is_none());
        assert_eq!(
            candidate(b"/Applications/Multica.app/Contents/Frameworks/Multica Helper"),
            None
        );
    }
}
