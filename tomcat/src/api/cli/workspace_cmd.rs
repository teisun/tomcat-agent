//! `tomcat workspace` 子命令实现：add / list / remove。

use crate::infra::i18n::tr;
use std::path::PathBuf;

use crate::{load_config, normalize_path, AppConfig, AppError};

use super::{config_file_path, WorkspaceSub};

pub(crate) fn run_workspace(sub: WorkspaceSub, _cfg: &AppConfig) -> Result<(), AppError> {
    let config_path = config_file_path()?;

    match sub {
        WorkspaceSub::List => {
            if !config_path.exists() {
                println!(
                    "{}",
                    tr(
                        "cli.config.fileMissing",
                        &[("path", &config_path.display().to_string())]
                    )
                );
                return Ok(());
            }
            let list_cfg = load_config(Some(&config_path))?;
            let mut any = false;
            for s in &list_cfg.workspace.workspace_roots {
                let t = s.trim();
                if t.is_empty() {
                    continue;
                }
                any = true;
                match normalize_path(t)
                    .ok()
                    .and_then(|p| crate::infra::platform::canonicalize(p).ok())
                {
                    Some(c) => println!("{}", c.display()),
                    None => println!("{}", t),
                }
            }
            if !any {
                println!("{}", tr("cli.workspace.empty", &[]));
            }
        }
        WorkspaceSub::Add {
            path: add_path,
            cwd,
        } => {
            if !config_path.exists() {
                println!(
                    "{}",
                    tr(
                        "cli.config.fileMissing",
                        &[("path", &config_path.display().to_string())]
                    )
                );
                return Ok(());
            }
            let target = if cwd {
                std::env::current_dir().map_err(|e| {
                    AppError::Config(tr("cli.workspace.cwdFailed", &[("detail", &e.to_string())]))
                })?
            } else if let Some(p) = add_path {
                PathBuf::from(p)
            } else {
                return Err(AppError::Config(tr("cli.workspace.required", &[])));
            };
            let abs = crate::infra::platform::canonicalize(&target).map_err(|_| {
                AppError::Config(tr(
                    "cli.workspace.inaccessible",
                    &[("path", &target.display().to_string())],
                ))
            })?;
            if !abs.is_dir() {
                return Err(AppError::Config(tr(
                    "cli.workspace.notDir",
                    &[("path", &abs.display().to_string())],
                )));
            }
            let added = crate::infra::config::append::add_workspace_root(
                &config_path,
                &abs.to_string_lossy(),
            )?;
            let message = if added {
                "cli.workspace.added"
            } else {
                "cli.workspace.exists"
            };
            println!("{}", tr(message, &[("path", &abs.display().to_string())]));
        }
        WorkspaceSub::Remove { path: path_arg } => {
            if !config_path.exists() {
                println!(
                    "{}",
                    tr(
                        "cli.config.fileMissing",
                        &[("path", &config_path.display().to_string())]
                    )
                );
                return Ok(());
            }
            let target = normalize_path(&path_arg)?;
            let removed =
                crate::infra::config::append::remove_workspace_root(&config_path, &target)?;
            let message = if removed {
                "cli.workspace.removed"
            } else {
                "cli.workspace.notFound"
            };
            println!(
                "{}",
                tr(message, &[("path", &target.display().to_string())])
            );
        }
    }
    Ok(())
}
