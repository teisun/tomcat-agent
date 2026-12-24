pub fn fixture_process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: signal zero only queries the PID written by the owned fixture.
        if unsafe { libc::kill(pid as libc::pid_t, 0) } == 0 {
            return true;
        }
        let error = std::io::Error::last_os_error();
        assert_eq!(error.raw_os_error(), Some(libc::ESRCH), "{error}");
        false
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::Foundation::{
            ERROR_INVALID_PARAMETER, WAIT_OBJECT_0, WAIT_TIMEOUT,
        };
        use windows_sys::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };
        // SAFETY: request only synchronization rights for our known native Windows PID.
        let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if raw.is_null() {
            let error = std::io::Error::last_os_error();
            assert_eq!(
                error.raw_os_error(),
                Some(ERROR_INVALID_PARAMETER as i32),
                "{error}"
            );
            return false; // Gone, not permission-denied or another hidden failure.
        }
        // SAFETY: the fresh handle has one owner and stays live through the query.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        match unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => false,
            WAIT_TIMEOUT => true,
            other => panic!(
                "unexpected process wait result {other}: {}",
                std::io::Error::last_os_error()
            ),
        }
    }
}
