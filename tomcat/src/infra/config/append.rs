//! Shared list edits for config_set, CLI and interactive grants. Keep the disk
//! document as the source of truth; AppConfig is only a typed view for checks.
use std::path::Path;

use toml_edit::{Array, DocumentMut, Item, Table};

use super::{
    resolve_workspace_roots_paths, validate_config, with_config_lock, AppConfig, WorkspaceEntry,
};
use crate::core::permission::PathRule;
use crate::infra::error::AppError;
use crate::infra::i18n::tr;
use crate::infra::platform::{canonicalize, normalize_path, write_file_atomic};

fn edit_list(
    path: &Path,
    section: &str,
    name: &str,
    edit: impl FnOnce(&AppConfig, &mut Item) -> Result<bool, AppError>,
) -> Result<bool, AppError> {
    with_config_lock(path, || {
        let text = std::fs::read_to_string(path)?;
        let invalid = || {
            AppError::Config(tr(
                "configTool.invalidList",
                &[("section", section), ("name", name)],
            ))
        };
        let cfg: AppConfig = toml::from_str(&text).map_err(|_| invalid())?;
        let mut doc: DocumentMut = text.parse().map_err(|_| invalid())?;
        let section = doc
            .as_table_mut()
            .entry(section)
            .or_insert(Item::Table(Table::new()));
        let list = section
            .as_table_like_mut()
            .ok_or_else(invalid)?
            .entry(name)
            .or_insert(toml_edit::value(Array::new()));
        if !edit(&cfg, list)? {
            return Ok(false);
        }
        let rendered = doc.to_string();
        let candidate: AppConfig = toml::from_str(&rendered).map_err(|_| invalid())?;
        validate_config(&candidate)?;
        write_file_atomic(path, rendered.as_bytes())?;
        Ok(true)
    })
}

fn array(item: &mut Item) -> Result<&mut Array, AppError> {
    item.as_array_mut()
        .ok_or_else(|| AppError::Config(tr("configTool.expectedArray", &[])))
}

// An empty [] or an array of inline tables must stay an array. Preserve existing
// [[section.name]] entries (including any fields from newer clients) as tables.
fn push_record(item: &mut Item, record: &impl serde::Serialize) -> Result<bool, AppError> {
    let table = toml_edit::ser::to_document(record)
        .map_err(|e| {
            AppError::Config(tr(
                "configTool.serializeFailed",
                &[("detail", &e.to_string())],
            ))
        })?
        .into_table();
    if let Some(tables) = item.as_array_of_tables_mut() {
        tables.push(table);
    } else {
        array(item)?.push(table.into_inline_table());
    }
    Ok(true)
}

pub fn append_workspace_root_to_disk(path: &Path, root: String) -> Result<(), AppError> {
    add_workspace_root(path, &root).map(|_| ())
}

pub(crate) fn add_workspace_root(path: &Path, root: &str) -> Result<bool, AppError> {
    edit_list(path, "workspace", "workspace_roots", |cfg, list| {
        let target = canonicalize(&normalize_path(root)?)?;
        if resolve_workspace_roots_paths(cfg)?.contains(&target) {
            return Ok(false);
        }
        array(list)?.push(root);
        Ok(true)
    })
}

pub(crate) fn remove_workspace_root(path: &Path, target: &Path) -> Result<bool, AppError> {
    edit_list(path, "workspace", "workspace_roots", |_, list| {
        let canonical = canonicalize(target).ok();
        let roots = array(list)?;
        let before = roots.len();
        roots.retain(|value| {
            let Some(raw) = value.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                return true;
            };
            let Ok(entry) = normalize_path(raw) else {
                return true;
            };
            match &canonical {
                Some(dir) => canonicalize(&entry).ok().as_ref() != Some(dir),
                None => entry != target,
            }
        });
        Ok(roots.len() != before)
    })
}

pub fn append_path_rule_to_disk(path: &Path, rule: PathRule) -> Result<(), AppError> {
    edit_list(path, "primitive", "path_rules", |cfg, list| {
        if cfg
            .primitive
            .path_rules
            .iter()
            .any(|r| r.path == rule.path && r.mode == rule.mode)
        {
            return Ok(false);
        }
        push_record(list, &rule)
    })
    .map(|_| ())
}

pub fn append_workspace_entry_to_disk(path: &Path, entry: WorkspaceEntry) -> Result<(), AppError> {
    edit_list(path, "workspace", "entries", |cfg, list| {
        if cfg.workspace.entries.iter().any(|e| e.path == entry.path) {
            return Ok(false);
        }
        push_record(list, &entry)
    })
    .map(|_| ())
}

pub(crate) fn append_bash_regex_to_disk(
    path: &Path,
    key: &str,
    regex: &regex::Regex,
) -> Result<(), AppError> {
    let name = match key {
        "primitive.bash_approval_required" => "bash_approval_required",
        "primitive.bash_forbidden" => "bash_forbidden",
        _ => {
            return Err(AppError::Config(tr(
                "configTool.regexKeyUnsupported",
                &[("key", key)],
            )))
        }
    };
    edit_list(path, "primitive", name, |_, list| {
        let rules = array(list)?;
        if rules.iter().any(|v| v.as_str() == Some(regex.as_str())) {
            return Err(AppError::Config(tr(
                "configTool.duplicateRule",
                &[("key", key)],
            )));
        }
        rules.push(regex.as_str());
        Ok(true)
    })
    .map(|_| ())
}
