use super::MulticaSub;
use crate::infra::{
    i18n::tr,
    platform::multica::{self, Action, Error, Resolution},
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
            Error::KiroConflict => tr("cli.multica.kiroConflict", &[]),
            Error::Inspection => tr("cli.multica.inspection", &[]),
            Error::Migration => tr("cli.multica.migration", &[]),
            Error::Conflict => tr("cli.multica.conflict", &[]),
            Error::MissingCli => tr("cli.multica.missingCli", &[]),
            Error::RepairEntries => tr("cli.multica.macIncomplete", &[]),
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
    let routes = p.desktop.iter().chain(&p.daemon);
    let next = match (enabled, p.desktop.is_empty(), p.daemon.is_empty()) {
        (false, ..) if p.legacy_path => "cli.multica.reopen",
        (false, ..) => "cli.multica.default",
        _ if routes.clone().any(|r| *r == Resolution::Other) => "cli.multica.other",
        _ if routes.clone().any(|r| *r == Resolution::Missing) => "cli.multica.missing",
        (true, true, true) => "cli.multica.open",
        (true, _, true) => "cli.multica.start",
        _ => "cli.multica.ready",
    };
    println!("{} {}", setting, tr(next, &[]));
    if action == Action::Status {
        println!(
            "{}",
            tr(
                "cli.multica.counts",
                &[
                    ("desktop", &p.desktop.len().to_string()),
                    ("daemon", &p.daemon.len().to_string())
                ]
            )
        );
    }
    if !enabled && p.legacy_path {
        println!("{}", tr("cli.multica.steps", &[]));
    }
    Ok(())
}
