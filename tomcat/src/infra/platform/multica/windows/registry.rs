use super::{configure, Action, Error};
use crate::infra::platform::{
    canonicalize, home_dir,
    multica::Report,
    user_install::{
        broadcast_environment_change, is_system_user_home, ERROR_FILE_NOT_FOUND_HRESULT,
        USER_ENVIRONMENT_KEY,
    },
};
use std::{io, path::Path};
use windows_registry::{Key, Type, CURRENT_USER, LOCAL_MACHINE};

const KEY: &str = "MULTICA_KIRO_PATH";
const SYSTEM_ENVIRONMENT_KEY: &str =
    r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
const LAUNCHER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/kiro-acp.exe"));

fn registry_error(error: impl std::fmt::Display) -> Error {
    Error::Io(io::Error::other(error.to_string()))
}

fn read(base: &Key, subkey: &str) -> Result<Option<String>, Error> {
    match base.open(subkey).and_then(|key| key.get_value(KEY)) {
        Ok(value) if value.ty() == Type::String => {
            Ok(Some(String::try_from(value).map_err(registry_error)?))
        }
        Ok(_) => Err(Error::Conflict), // Includes expandable strings owned by other installers.
        Err(e) if e.code().0 == ERROR_FILE_NOT_FOUND_HRESULT => Ok(None),
        Err(e) => Err(registry_error(e)),
    }
}

fn apply(
    home: &Path,
    action: Action,
    user_key: &str,
    system: &Key,
    system_key: &str,
    notify: impl FnOnce(),
) -> Result<bool, Error> {
    // Reading the parent shell's environment would report stale settings after a change.
    let current = read(CURRENT_USER, user_key)?;
    if action != Action::Disable && read(system, system_key)?.is_some() {
        return Err(Error::Conflict);
    }
    configure(home, LAUNCHER, action, current.as_deref(), |value| {
        if read(CURRENT_USER, user_key)? != current {
            return Err(Error::Conflict);
        }
        match value {
            Some(path) => CURRENT_USER
                .create(user_key)
                .and_then(|key| key.set_string(KEY, path)),
            None => CURRENT_USER
                .options()
                .write()
                .open(user_key)
                .and_then(|key| key.remove_value(KEY)),
        }
        .map_err(registry_error)?;
        notify();
        Ok(())
    })
}

pub(crate) fn run(action: Action) -> Result<Report, Error> {
    // HOME alone does not isolate HKCU. Reject a synthetic HOME and SSH before opening any key.
    let home = home_dir()
        .filter(|p| p.is_absolute() && is_system_user_home(p))
        .ok_or(Error::Session)?;
    if std::env::var_os("SSH_CONNECTION").is_some() {
        return Err(Error::Session);
    }
    let enabled = apply(
        &canonicalize(home)?,
        action,
        USER_ENVIRONMENT_KEY,
        LOCAL_MACHINE,
        SYSTEM_ENVIRONMENT_KEY,
        broadcast_environment_change,
    )?;
    Ok(Report::Windows { enabled })
}

#[cfg(test)]
#[path = "../../tests/multica_registry_test.rs"]
mod tests;
