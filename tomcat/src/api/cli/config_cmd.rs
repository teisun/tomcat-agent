//! `tomcat config` 子命令实现：get / set / edit。

use std::path::PathBuf;

use crate::infra::config::with_config_lock;
use crate::infra::i18n::tr;
use crate::{load_config, normalize_path, validate_config, write_file_atomic, AppConfig, AppError};

use super::{ConfigSub, DEFAULT_CONFIG_PATH};

pub(crate) fn config_file_path() -> Result<PathBuf, AppError> {
    normalize_path(DEFAULT_CONFIG_PATH)
}

pub(crate) fn resolve_toml_key<'a>(val: &'a toml::Value, key: &str) -> Option<&'a toml::Value> {
    let mut current = val;
    for seg in key.split('.') {
        current = current.get(seg)?;
    }
    Some(current)
}

pub(crate) fn set_toml_key(
    val: &mut toml::Value,
    defaults: &toml::Value,
    key: &str,
    raw_value: &str,
) -> Result<(), AppError> {
    let segments: Vec<&str> = key.split('.').collect();
    if segments.iter().any(|s| s.is_empty()) {
        return Err(AppError::Config(tr("cli.config.emptyPath", &[])));
    }

    let mut current = val;
    let mut schema = Some(defaults);
    for (i, &seg) in segments.iter().enumerate() {
        let table = current
            .as_table_mut()
            .ok_or_else(|| AppError::Config(tr("cli.config.notTable", &[("name", seg)])))?;
        let fallback = schema.and_then(|v| v.get(seg));
        if i == segments.len() - 1 {
            let entry = table.get(seg).or(fallback).ok_or_else(|| {
                let available: std::collections::BTreeSet<_> = table
                    .keys()
                    .chain(
                        schema
                            .and_then(toml::Value::as_table)
                            .into_iter()
                            .flat_map(|t| t.keys()),
                    )
                    .collect();
                AppError::Config(tr(
                    "cli.config.keyMissing",
                    &[("name", seg), ("siblings", &format!("{available:?}"))],
                ))
            })?;
            let new_val =
                match entry {
                    toml::Value::Integer(_) => raw_value
                        .parse::<i64>()
                        .map(toml::Value::Integer)
                        .map_err(|_| {
                        AppError::Config(tr("cli.config.intInvalid", &[("value", raw_value)]))
                    })?,
                    toml::Value::Boolean(_) => raw_value
                        .parse::<bool>()
                        .map(toml::Value::Boolean)
                        .map_err(|_| {
                            AppError::Config(tr("cli.config.boolInvalid", &[("value", raw_value)]))
                        })?,
                    toml::Value::Float(_) => raw_value
                        .parse::<f64>()
                        .map(toml::Value::Float)
                        .map_err(|_| {
                            AppError::Config(tr("cli.config.floatInvalid", &[("value", raw_value)]))
                        })?,
                    _ => toml::Value::String(raw_value.to_string()),
                };
            table.insert(seg.to_string(), new_val);
            return Ok(());
        }
        if !table.contains_key(seg) && !fallback.is_some_and(toml::Value::is_table) {
            return Err(AppError::Config(tr(
                "cli.config.intermediateMissing",
                &[("name", seg)],
            )));
        }
        current = table
            .entry(seg)
            .or_insert_with(|| toml::Value::Table(Default::default()));
        schema = fallback;
    }
    Ok(())
}

pub(crate) fn run_config(sub: ConfigSub, cfg: &AppConfig) -> Result<(), AppError> {
    match sub {
        ConfigSub::Get { key } => {
            if let Some(k) = key {
                let val =
                    toml::Value::try_from(cfg).map_err(|e| AppError::Config(e.to_string()))?;
                match resolve_toml_key(&val, &k) {
                    Some(v) => println!("{}", v),
                    None => {
                        let parent_key = k.rsplit_once('.').map(|(p, _)| p).unwrap_or("");
                        let parent = if parent_key.is_empty() {
                            Some(&val)
                        } else {
                            resolve_toml_key(&val, parent_key)
                        };
                        let hint = parent
                            .and_then(|p| p.as_table())
                            .map(|t| {
                                let keys: Vec<&String> = t.keys().collect();
                                tr("cli.config.siblings", &[("siblings", &format!("{keys:?}"))])
                            })
                            .unwrap_or_default();
                        println!("{}", tr("cli.config.notFound", &[("name", &k)]));
                        if !hint.is_empty() {
                            println!("  {}", hint);
                        }
                    }
                }
            } else {
                let toml_str =
                    toml::to_string_pretty(&cfg).map_err(|e| AppError::Config(e.to_string()))?;
                println!("{}", toml_str);
            }
        }
        ConfigSub::Set { ref key, ref value } if key == "ui.language" => {
            let language = crate::infra::config::ui::parse_language(value)?;
            crate::infra::config::ui::write_language(&config_file_path()?, language)?;
            println!(
                "{}",
                crate::infra::i18n::tr("ui.saved", &[("language", language.as_str())])
            );
        }
        ConfigSub::Set { key, value }
            if matches!(
                key.as_str(),
                "subagents.worker.max_per_session" | "subagents.worker.max_total"
            ) =>
        {
            let limit = value.parse::<std::num::NonZeroU32>().map_err(|_| {
                AppError::Config(format!("{key}: expected an integer in 1..={}", u32::MAX))
            })?;
            let per_session = key == "subagents.worker.max_per_session";
            crate::infra::config::write_subagent_settings(
                &config_file_path()?,
                crate::infra::config::ModelRole::Worker,
                None,
                None,
                per_session.then_some(limit),
                (!per_session).then_some(limit),
            )?;
            println!("{key} = {limit}");
        }
        ConfigSub::Set { key, value } => {
            let path = config_file_path()?;
            if !path.exists() {
                println!(
                    "{}",
                    tr(
                        "cli.config.fileMissing",
                        &[("path", &path.display().to_string())]
                    )
                );
                return Ok(());
            }
            with_config_lock(&path, || {
                let content = std::fs::read_to_string(&path).map_err(AppError::Io)?;
                let mut val: toml::Value = content
                    .parse()
                    .map_err(|e: toml::de::Error| AppError::Config(e.to_string()))?;
                let defaults = toml::Value::try_from(AppConfig::default())
                    .map_err(|e| AppError::Config(e.to_string()))?;
                set_toml_key(&mut val, &defaults, &key, &value)?;
                let new_toml =
                    toml::to_string_pretty(&val).map_err(|e| AppError::Config(e.to_string()))?;
                let check: Result<AppConfig, _> = toml::from_str(&new_toml);
                match check {
                    Ok(ref c) => {
                        if let Err(e) = validate_config(c) {
                            println!(
                                "{}",
                                tr("cli.config.valueInvalid", &[("detail", &e.to_string())])
                            );
                            return Ok(());
                        }
                    }
                    Err(e) => {
                        println!(
                            "{}",
                            tr("cli.config.valueInvalid", &[("detail", &e.to_string())])
                        );
                        return Ok(());
                    }
                }
                write_file_atomic(&path, new_toml.as_bytes())?;
                println!(
                    "{}",
                    tr("cli.config.set", &[("key", &key), ("value", &value)])
                );
                Ok(())
            })?;
        }
        ConfigSub::Edit => {
            let path = config_file_path()?;
            if !path.exists() {
                println!(
                    "{}",
                    tr(
                        "cli.config.fileMissing",
                        &[("path", &path.display().to_string())]
                    )
                );
                return Ok(());
            }
            let editor = std::env::var("EDITOR")
                .unwrap_or_else(|_| crate::infra::platform::DEFAULT_EDITOR.to_string());
            match std::process::Command::new(&editor).arg(&path).status() {
                Ok(status) if status.success() => match load_config(Some(path.as_path())) {
                    Ok(ref c) => {
                        if let Err(e) = validate_config(c) {
                            println!(
                                "{}",
                                tr("cli.config.editInvalid", &[("detail", &e.to_string())])
                            );
                        } else {
                            println!("{}", tr("cli.config.updated", &[]));
                        }
                    }
                    Err(e) => {
                        println!(
                            "{}",
                            tr("cli.config.editParse", &[("detail", &e.to_string())])
                        );
                    }
                },
                Ok(status) => {
                    println!(
                        "{}",
                        tr("cli.config.exit", &[("status", &status.to_string())])
                    );
                }
                Err(e) => {
                    println!(
                        "{}",
                        tr(
                            "cli.config.editorFailed",
                            &[
                                ("editor", &editor),
                                ("detail", &e.to_string()),
                                ("path", &path.display().to_string())
                            ]
                        )
                    );
                }
            }
        }
    }
    Ok(())
}
