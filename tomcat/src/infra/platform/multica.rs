//! Local routing for Multica Desktop. Never change PATH or restart running services.
#![cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]

use std::io;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Enable,
    Status,
    Disable,
}

#[derive(Debug)]
#[allow(dead_code)] // Each platform produces only its own subset of setup errors.
pub(crate) enum Error {
    Session,
    Conflict,
    MissingCli,
    Incomplete,
    KiroConflict,
    Inspection,
    RepairEntries,
    Migration,
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) enum Resolution {
    Ours,
    Other,
    Missing,
}

#[derive(Debug, Default)]
pub(crate) struct Processes {
    pub desktop: Vec<Resolution>,
    pub daemon: Vec<Resolution>,
    pub legacy_path: bool,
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
