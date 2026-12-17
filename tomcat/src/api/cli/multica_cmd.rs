use super::MulticaSub;
use crate::infra::{
    i18n::tr,
    platform::multica::{self, Action, Error},
};
use crate::AppError;

pub(super) fn run(sub: Option<&MulticaSub>) -> Result<(), AppError> {
    let action = match sub {
        None => Action::Enable,
        Some(MulticaSub::Status) => Action::Status,
        Some(MulticaSub::Disable) => Action::Disable,
    };
    let report = multica::run(action).map_err(|error| {
        AppError::Config(match error {
            Error::Session => tr("cli.multica.session", &[]),
            Error::Conflict => tr("cli.multica.conflict", &[]),
            Error::MissingCli => tr("cli.multica.missingCli", &[]),
            Error::Incomplete => tr("cli.multica.incomplete", &[]),
            Error::Io(e) => tr("cli.multica.failed", &[("detail", &e.to_string())]),
        })
    })?;
    let (enabled, processes) = match report {
        multica::Report::Mac { enabled, processes } => (enabled, processes),
        multica::Report::Windows { enabled } => {
            let setting = if enabled {
                "cli.multica.windowsEnabled"
            } else {
                "cli.multica.windowsDisabled"
            };
            println!("{}", tr(setting, &[]));
            if action != Action::Status {
                println!("{}", tr("cli.multica.windowsSteps", &[]));
            }
            if enabled {
                println!("{}", tr("cli.multica.windowsCheck", &[]));
            }
            return Ok(());
        }
    };
    let setting = tr(
        if enabled {
            "cli.multica.enabled"
        } else {
            "cli.multica.disabled"
        },
        &[],
    );
    let Ok(p) = processes else {
        println!("{} {}", setting, tr("cli.multica.unknown", &[]));
        return Ok(());
    };
    let next = match (p.stale, p.desktop, p.daemon) {
        (true, ..) => "cli.multica.reopen",
        (false, 0, 0) => "cli.multica.open",
        (false, _, 0) => "cli.multica.start",
        _ => "cli.multica.ready",
    };
    println!("{} {}", setting, tr(next, &[]));
    if action == Action::Status {
        println!(
            "{}",
            tr(
                "cli.multica.counts",
                &[
                    ("desktop", &p.desktop.to_string()),
                    ("daemon", &p.daemon.to_string())
                ]
            )
        );
    }
    if p.stale {
        println!("{}", tr("cli.multica.steps", &[]));
    }
    Ok(())
}
