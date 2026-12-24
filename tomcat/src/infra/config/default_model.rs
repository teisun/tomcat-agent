use crate::infra::i18n::tr;
use std::path::Path;

use crate::infra::config::with_config_lock;
use crate::infra::platform::write_file_atomic;
use crate::{validate_config, AppConfig, AppError};

use super::ModelRole;
use crate::core::llm::ThinkingLevel;
use std::num::NonZeroU32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Selection {
    Main,
    Utility,
    Compaction,
    Child(ModelRole),
}

impl Selection {
    pub(crate) const TASKS: [Self; 5] = [
        Self::Utility,
        Self::Compaction,
        Self::Child(ModelRole::PlanReviewer),
        Self::Child(ModelRole::Explorer),
        Self::Child(ModelRole::Worker),
    ];

    pub(crate) fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Main => ("llm.default_model", ""),
            Self::Utility => ("llm.title_model", "llm.title_thinking_level"),
            Self::Compaction => (
                "context.compaction_model",
                "context.compaction_thinking_level",
            ),
            Self::Child(ModelRole::Explorer) => (
                "subagents.explorer.model",
                "subagents.explorer.thinking_level",
            ),
            Self::Child(ModelRole::PlanReviewer) => (
                "subagents.plan_reviewer.model",
                "subagents.plan_reviewer.thinking_level",
            ),
            Self::Child(ModelRole::Worker) => {
                ("subagents.worker.model", "subagents.worker.thinking_level")
            }
        }
    }

    pub(crate) fn selected(self, cfg: &AppConfig) -> Option<String> {
        match self {
            Self::Main => Some(cfg.llm.default_model.clone()),
            Self::Utility => cfg.llm.title_model.clone(),
            Self::Compaction => Some(cfg.context.compaction_model.clone()),
            Self::Child(role) => role.selected(cfg),
        }
        .filter(|id| !id.trim().is_empty())
    }
}

pub(crate) fn environment_locked(key: &str) -> bool {
    if super::saved_configuration_only() {
        return false;
    }
    if key == "subagents.plan_reviewer.model" && ModelRole::PlanReviewer.env_override().is_some() {
        return true;
    }
    let name = format!("TOMCAT__{}", key.replace('.', "__"));
    std::env::vars_os().any(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(&name))
}

/// An absent patch leaves a field untouched; a present None clears it.
#[derive(Default, Clone, Copy)]
pub(crate) struct SelectionPatch<'a> {
    pub model: Option<Option<&'a str>>,
    pub effort: Option<Option<ThinkingLevel>>,
    pub max_per_session: Option<NonZeroU32>,
    pub max_total: Option<NonZeroU32>,
    pub only_if_unset: bool,
}

pub(crate) fn write_selection(
    path: &Path,
    role: Selection,
    patch: SelectionPatch<'_>,
    validate: impl FnOnce(&AppConfig) -> Result<(), AppError>,
) -> Result<bool, AppError> {
    let (model_key, effort_key) = role.keys();
    let limits = patch.max_per_session.is_some() || patch.max_total.is_some();
    if limits && role != Selection::Child(ModelRole::Worker) {
        return Err(AppError::Config(
            "Concurrency limits are Worker-only settings".into(),
        ));
    }
    if role != Selection::Main {
        for (key, changed) in [
            (model_key, patch.model.is_some()),
            (effort_key, patch.effort.is_some()),
        ] {
            if changed && environment_locked(key) {
                return Err(AppError::Config(format!(
                    "{key} is controlled by the environment"
                )));
            }
        }
    }
    if patch.model.flatten().is_some_and(|m| m.trim().is_empty()) {
        return Err(AppError::Config(tr("model.defaultRequired", &[])));
    }
    with_config_lock(path, || {
        let text = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        let mut doc: toml::Table =
            toml::from_str(&text).map_err(|_| AppError::Config("Invalid configuration".into()))?;
        let (table, model) = model_key.rsplit_once('.').unwrap();
        let effort = effort_key.rsplit('.').next().unwrap();
        let legacy = if role == Selection::Child(ModelRole::PlanReviewer)
            && patch.model.is_none()
            && patch.effort.flatten().is_some()
            && doc
                .get("subagents")
                .and_then(|s| s.get("plan_reviewer"))
                .is_none()
        {
            if environment_locked("reviewer.model_override") && !environment_locked(model_key) {
                return Err(AppError::Config(
                    "Cannot migrate environment-only reviewer selection".into(),
                ));
            }
            doc.get("reviewer")
                .and_then(|v| v.get("model_override"))
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
        } else {
            None
        };
        let mut section = &mut doc;
        for key in table.split('.') {
            section = section
                .entry(key)
                .or_insert_with(|| toml::Value::Table(Default::default()))
                .as_table_mut()
                .ok_or_else(|| {
                    AppError::Config(tr("config.sectionTable", &[("section", table)]))
                })?;
        }
        if patch.only_if_unset
            && section
                .get(model)
                .and_then(toml::Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
        {
            return Ok(false);
        }
        if !limits
            && patch.model.is_none()
            && patch.effort.flatten().is_none()
            && (patch.effort.is_none() || !section.contains_key(effort))
        {
            return Ok(false);
        }
        if let Some(id) = legacy {
            section.insert(model.into(), id.into());
        }
        for (key, value) in [
            ("max_per_session", patch.max_per_session),
            ("max_total", patch.max_total),
        ] {
            if let Some(value) = value {
                section.insert(key.into(), i64::from(value.get()).into());
            }
        }
        for (key, change) in [
            (model, patch.model.map(|v| v.map(str::trim))),
            (effort, patch.effort.map(|v| v.map(|t| t.as_str()))),
        ] {
            match change {
                Some(Some(value)) => {
                    section.insert(key.into(), value.into());
                }
                Some(None) => {
                    section.remove(key);
                }
                None => {}
            }
        }
        let rendered = toml::to_string_pretty(&doc).map_err(|e| AppError::Config(e.to_string()))?;
        let cfg: AppConfig = toml::from_str(&rendered)
            .map_err(|_| AppError::Config("Invalid role configuration".into()))?;
        validate_config(&cfg)?;
        validate(&cfg)?;
        write_file_atomic(path, rendered.as_bytes())?;
        Ok(true)
    })
}

/// Apply the wizard choice to the latest disk document. Only init migrates the
/// old concurrency default. Return whether that migration was performed.
pub(crate) fn write_init_model(path: &Path, model: &str) -> Result<bool, AppError> {
    use toml_edit::{value, DocumentMut, Item, Table};

    with_config_lock(path, || {
        let mut doc = match std::fs::read_to_string(path) {
            Ok(text) => text
                .parse::<DocumentMut>()
                .map_err(|e| AppError::Config(e.to_string()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => DocumentMut::new(),
            Err(e) => return Err(e.into()),
        };
        let llm = doc
            .as_table_mut()
            .entry("llm")
            .or_insert(Item::Table(Table::new()))
            .as_table_like_mut()
            .ok_or_else(|| AppError::Config(tr("config.sectionTable", &[("section", "llm")])))?;
        if llm.get("default_model").and_then(Item::as_str) != Some(model) {
            llm.insert("default_model", value(model));
        }
        for key in ["provider", "api_base", "api_key_env"] {
            llm.remove(key);
        }
        let migrated = llm
            .get("max_concurrent_requests")
            .and_then(Item::as_integer)
            == Some(4);
        if migrated {
            llm.remove("max_concurrent_requests");
        }
        let rendered = doc.to_string();
        let saved = toml::from_str(&rendered).map_err(|e| AppError::Config(e.to_string()))?;
        validate_config(&saved)?;
        write_file_atomic(path, rendered.as_bytes())?;
        Ok(migrated)
    })
}

pub fn write_llm_model_key(
    path: &Path,
    key: &str,
    model_id: &str,
    only_if_unset: bool,
) -> Result<bool, AppError> {
    let role = match key {
        "default_model" => Selection::Main,
        "title_model" => Selection::Utility,
        _ => return Err(AppError::Config("Unknown selection".into())),
    };
    write_selection(
        path,
        role,
        SelectionPatch {
            model: Some(Some(model_id)),
            only_if_unset,
            ..Default::default()
        },
        |_| Ok(()),
    )
}

pub(crate) fn write_subagent_settings(
    path: &Path,
    role: ModelRole,
    model: Option<Option<&str>>,
    effort: Option<Option<ThinkingLevel>>,
    max_per_session: Option<NonZeroU32>,
    max_total: Option<NonZeroU32>,
) -> Result<(), AppError> {
    write_selection(
        path,
        Selection::Child(role),
        SelectionPatch {
            model,
            effort,
            max_per_session,
            max_total,
            ..Default::default()
        },
        |_| Ok(()),
    )
    .map(|_| ())
}

/// 清掉磁盘配置中恰好等于被删除模型的选择，并返回被清理的配置键。
///
/// 删除用户模型时必须修改真实 TOML，而不是把启动时的 AppConfig 整体写回：后者会把
/// 环境变量覆盖和值不属于本次操作的字段一起带回磁盘。
pub fn clear_model_references(
    config_path: &Path,
    model_id: &str,
) -> Result<Vec<&'static str>, AppError> {
    match std::fs::metadata(config_path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(AppError::Io(error)),
    }
    with_config_lock(config_path, || {
        let content = std::fs::read_to_string(config_path).map_err(AppError::Io)?;
        let mut value: toml::Value = content
            .parse()
            .map_err(|error: toml::de::Error| AppError::Config(error.to_string()))?;
        let root = value
            .as_table_mut()
            .ok_or_else(|| AppError::Config(tr("config.rootTable", &[])))?;
        let mut cleared = Vec::new();
        if clear_model_value(root, "llm", "default_model", model_id)? {
            cleared.push("llm.default_model");
        }
        if clear_model_value(root, "llm", "vision_model", model_id)? {
            cleared.push("llm.vision_model");
        }
        if clear_model_value(root, "llm", "title_model", model_id)? {
            cleared.push("llm.title_model");
        }
        if clear_model_value(root, "context", "compaction_model", model_id)? {
            cleared.push("context.compaction_model");
        }
        if clear_model_value(root, "reviewer", "model_override", model_id)? {
            cleared.push("reviewer.model_override");
        }
        if let Some(subagents) = root
            .get_mut("subagents")
            .and_then(toml::Value::as_table_mut)
        {
            for (role, key) in [
                ("explorer", "subagents.explorer.model"),
                ("worker", "subagents.worker.model"),
                ("plan_reviewer", "subagents.plan_reviewer.model"),
            ] {
                if clear_model_value(subagents, role, "model", model_id)? {
                    cleared.push(key);
                }
            }
        }
        if cleared.is_empty() {
            return Ok(cleared);
        }
        let rendered =
            toml::to_string_pretty(&value).map_err(|error| AppError::Config(error.to_string()))?;
        let check: AppConfig =
            toml::from_str(&rendered).map_err(|error| AppError::Config(error.to_string()))?;
        validate_config(&check)?;
        write_file_atomic(config_path, rendered.as_bytes())?;
        Ok(cleared)
    })
}

fn clear_model_value(
    root: &mut toml::map::Map<String, toml::Value>,
    section: &str,
    key: &str,
    model_id: &str,
) -> Result<bool, AppError> {
    let Some(table) = root.get_mut(section) else {
        return Ok(false);
    };
    let table = table
        .as_table_mut()
        .ok_or_else(|| AppError::Config(tr("config.sectionTable", &[("section", section)])))?;
    let Some(current) = table.get(key) else {
        return Ok(false);
    };
    let current = current.as_str().ok_or_else(|| {
        AppError::Config(tr(
            "config.fieldString",
            &[("field", &format!("{section}.{key}"))],
        ))
    })?;
    if current.trim() != model_id {
        return Ok(false);
    }
    // 删键而不是写空串：缺省时回到字段默认（title_model 回到默认辅助模型），其余键缺省即“未选择”。
    table.remove(key);
    Ok(true)
}
