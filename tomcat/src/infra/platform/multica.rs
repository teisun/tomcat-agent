//! Per-login routing for Multica Desktop. No changes to PATH, Kiro or running services.
#![cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]

use std::io;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Enable,
    Status,
    Disable,
}

#[derive(Debug)]
pub(crate) enum Error {
    Session,
    Conflict,
    MissingCli,
    Incomplete,
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Processes {
    pub desktop: usize,
    pub daemon: usize,
    pub stale: bool,
}

#[allow(dead_code)] // Each platform produces only its own report.
pub(crate) enum Report {
    Mac {
        enabled: bool,
        processes: io::Result<Processes>,
    },
    // Persisted settings do not tell us what an already running daemon inherited.
    Windows {
        enabled: bool,
    },
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn run(_: Action) -> Result<Report, Error> {
    Err(Error::Session)
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::run;

#[cfg(any(windows, all(test, target_os = "macos")))]
mod windows;
#[cfg(windows)]
pub(crate) use windows::run;
