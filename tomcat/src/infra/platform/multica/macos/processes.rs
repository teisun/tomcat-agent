//! Read only candidate executables for this uid. Never return or log raw arguments/environment.
use super::super::Processes;
use std::{io, os::unix::ffi::OsStrExt, path::Path};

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

// Darwin's KERN_PROCARGS2: native argc, executable path + NUL padding, argv, envp.
fn startup(kind: Kind, raw: &[u8]) -> Option<Option<&[u8]>> {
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
    let mut path = None;
    for item in fields.take_while(|s| !s.is_empty()) {
        desktop_launch |= item == b"MULTICA_LAUNCHED_BY=desktop";
        if let Some(value) = item.strip_prefix(b"MULTICA_KIRO_PATH=") {
            path = Some(value);
        }
    }
    (kind == Kind::Desktop || daemon && desktop_launch).then_some(path)
}

pub(super) fn classify<'a>(
    expected: Option<&[u8]>,
    seen: impl IntoIterator<Item = (Kind, Option<&'a [u8]>)>,
) -> Processes {
    let mut state = Processes::default();
    for (kind, value) in seen {
        match kind {
            Kind::Desktop => state.desktop += 1,
            Kind::Daemon => state.daemon += 1,
        }
        state.stale |= value != expected;
    }
    state
}

pub(super) fn inspect(expected: Option<&Path>) -> io::Result<Processes> {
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
    let mut seen = Vec::new();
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
            continue;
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
            return Err(io::Error::last_os_error());
        }
        if let Some(value) = startup(kind, &buf[..used]) {
            seen.push((kind, value.map(<[u8]>::to_vec)));
        }
    }
    Ok(classify(
        expected.map(|p| p.as_os_str().as_bytes()),
        seen.iter().map(|(k, v)| (*k, v.as_deref())),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separates_environment_from_arguments_and_ignores_non_daemon_children() {
        let raw = b"\x03\0\0\0/bin/multica\0\0multica\0daemon\0MULTICA_KIRO_PATH=wrong\0MULTICA_LAUNCHED_BY=desktop\0MULTICA_KIRO_PATH=/A B/kiro-acp\0\0";
        assert_eq!(
            startup(Kind::Daemon, raw),
            Some(Some(&b"/A B/kiro-acp"[..]))
        );
        assert_eq!(
            startup(
                Kind::Daemon,
                b"\x01\0\0\0/bin/multica\0multica\0MULTICA_LAUNCHED_BY=desktop\0"
            ),
            None
        );
        assert_eq!(
            candidate(b"/Applications/Multica.app/Contents/Frameworks/Multica Helper"),
            None
        );
    }
}
