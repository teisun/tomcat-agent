use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use fs2::FileExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

use crate::core::llm::auth::{
    env_name_for_provider, key_present_for_env, key_source_for_env, refresh_managed_credentials,
    KeySource,
};
use crate::core::session::{
    clear_model_overrides_in_store, precheck_model_override_store, ModelPrefsStore,
};
use crate::infra::config::{
    clear_model_references, get_work_dir, read_env_entries, write_env_entries, write_llm_model_key,
    ThinkingConfig,
};
use crate::infra::platform::write_file_atomic;
use crate::{AppConfig, AppError};

use super::catalog::{
    load_user_models_file, normalize_supported_speeds, render_user_models_file,
    validate_context_window_options, Capabilities, ModelCatalog, ModelEntry, PartialCapabilities,
    UserModelEntry, UserModelsFile,
};
use super::thinking_policy::{
    clamp_reasoning_level, default_thinking_format_for_api, normalize_supported_reasoning_levels,
    resolve_request_fields, safe_supported_reasoning_levels_for, ThinkingFormat,
};
use super::Speed;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelSource {
    Builtin,
    User,
    Managed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelView {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    pub api: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub capabilities: Capabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default)]
    pub context_window_options: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_context_window: Option<u32>,
    /// Only a still-valid choice made in chat takes precedence over a new default.
    #[serde(default)]
    pub context_window_explicit: bool,
    #[serde(default)]
    pub default_context_window: Option<u32>,
    #[serde(default)]
    pub default_context_window_options: Vec<u32>,
    #[serde(default)]
    pub default_max_output_tokens: Option<u32>,
    #[serde(default)]
    pub context_window_overridden: bool,
    #[serde(default)]
    pub output_overridden: bool,
    #[serde(default)]
    pub options_overridden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_reasoning_level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_global_output_reserve: Option<bool>,
    #[serde(default)]
    pub supported_reasoning_levels: Vec<String>,
    #[serde(default)]
    pub supported_speeds: Vec<Speed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_speed: Option<Speed>,
    pub source: ModelSource,
    pub api_key_env: String,
    pub key_present: bool,
    /// `null` when no key is available.
    pub key_source: Option<KeySource>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntryInput {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    pub api: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window_options: Option<Vec<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_global_output_reserve: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_reasoning_levels: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_speeds: Option<Vec<Speed>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpsertModelResult {
    pub model: ModelView,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpsertModelsResult {
    pub models: Vec<ModelView>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveProviderResult {
    pub removed_model_ids: Vec<String>,
    pub key_removed: bool,
    /// Source of the key that still applies after removal, e.g. an environment variable.
    pub key_source: Option<KeySource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderKeyInput {
    pub env_name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelKeyStatus {
    pub env_name: String,
    pub key_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderKeyView {
    pub provider: String,
    pub env_name: String,
    pub key_present: bool,
    pub model_ids: Vec<String>,
}

impl ModelView {
    fn from_entry(catalog: &ModelCatalog, entry: ModelEntry) -> Self {
        let (api_key_env, key_source) = match key_slot(catalog, &entry) {
            Some(slot) => {
                let source = key_source_for_env(&slot);
                (slot, source)
            }
            None => (String::new(), Some(KeySource::Managed)),
        };
        Self {
            id: entry.id.clone(),
            model_name: entry.model_name.clone(),
            api: entry.api.clone(),
            provider: entry.provider.clone(),
            base_url: entry.base_url.clone(),
            capabilities: entry.capabilities.clone(),
            thinking_format: entry.thinking_format.clone(),
            context_window: entry.context_window,
            context_window_options: entry.context_window_options.clone(),
            selected_context_window: None,
            context_window_explicit: false,
            use_global_output_reserve: Some(entry.use_global_output_reserve.unwrap_or(true)),
            default_context_window: catalog
                .builtin
                .get(&entry.id)
                .and_then(|e| e.context_window),
            default_context_window_options: catalog
                .builtin
                .get(&entry.id)
                .map(|e| e.context_window_options.clone())
                .unwrap_or_default(),
            default_max_output_tokens: catalog
                .builtin
                .get(&entry.id)
                .and_then(|e| e.max_output_tokens),
            context_window_overridden: catalog
                .overrides
                .get(&entry.id)
                .is_some_and(|e| e.context_window.is_some()),
            output_overridden: catalog
                .overrides
                .get(&entry.id)
                .is_some_and(|e| e.max_output_tokens.is_some()),
            options_overridden: catalog
                .overrides
                .get(&entry.id)
                .is_some_and(|e| e.context_window_options.is_some()),
            selected_reasoning_level: None,
            description: entry.description.clone().or_else(|| {
                catalog
                    .is_builtin_seed(&entry.id)
                    .then(|| tr(&format!("model.description.{}", entry.id), &[]))
            }),
            max_output_tokens: entry.max_output_tokens,
            supported_reasoning_levels: entry.supported_reasoning_levels.clone(),
            supported_speeds: entry.supported_speeds.clone(),
            selected_speed: entry.resolve_speed(Speed::Standard),
            source: if catalog.is_managed(&entry.id) {
                ModelSource::Managed
            } else if catalog.is_builtin_seed(&entry.id) {
                ModelSource::Builtin
            } else {
                ModelSource::User
            },
            key_present: key_source.is_some(),
            key_source,
            api_key_env,
        }
    }
}

use crate::infra::i18n::tr;

impl ModelEntryInput {
    pub fn into_model_entry(self) -> Result<ModelEntry, AppError> {
        let id = self.id.trim().to_string();
        if id.is_empty() {
            return Err(AppError::Config(tr("model.idRequired", &[])));
        }
        let api = self.api.trim().to_string();
        if api.is_empty() {
            return Err(AppError::Config(tr(
                "model.fieldRequired",
                &[("id", &id), ("field", "api")],
            )));
        }
        let provider = self.provider.trim().to_string();
        if provider.is_empty() {
            return Err(AppError::Config(tr(
                "model.fieldRequired",
                &[("id", &id), ("field", "provider")],
            )));
        }
        let model_name = normalize_optional(self.model_name);
        let api_key_env = normalize_optional(self.api_key_env);
        if let Some(env_name) = api_key_env.as_deref() {
            validate_api_key_env_name(env_name)?;
        }
        let base_url = normalize_optional(self.base_url);
        let thinking_format = normalize_optional(self.thinking_format)
            .or_else(|| Some(default_thinking_format_for_api(api.as_str()).to_string()));
        let context_window_options = validate_context_window_options(
            &id,
            self.context_window,
            self.context_window_options.as_deref().unwrap_or_default(),
            self.max_output_tokens,
        )?;
        let description = normalize_optional(self.description);
        let supported_reasoning_levels = match self.supported_reasoning_levels {
            Some(levels) => {
                let normalized = normalize_supported_reasoning_levels(&levels);
                if normalized.is_empty() && !levels.is_empty() {
                    safe_supported_reasoning_levels_for(api.as_str(), thinking_format.as_deref())
                } else {
                    normalized
                }
            }
            None => safe_supported_reasoning_levels_for(api.as_str(), thinking_format.as_deref()),
        };
        let supported_speeds =
            normalize_supported_speeds(self.supported_speeds.as_deref().unwrap_or_default());
        Ok(ModelEntry {
            id,
            model_name,
            api,
            provider,
            api_key_env,
            base_url,
            capabilities: self.capabilities,
            context_window: self.context_window,
            context_window_options,
            max_input_tokens: None,
            use_global_output_reserve: self.use_global_output_reserve,
            max_output_tokens: self.max_output_tokens,
            description,
            thinking_format,
            supported_reasoning_levels,
            supported_speeds,
        })
    }
}

pub fn list_model_views(catalog: &ModelCatalog) -> Vec<ModelView> {
    catalog
        .entries_in_merge_order()
        .into_iter()
        .map(|entry| ModelView::from_entry(catalog, entry))
        .collect()
}

pub fn list_model_views_with_prefs(
    catalog: &ModelCatalog,
    prefs: &ModelPrefsStore,
) -> Vec<ModelView> {
    catalog
        .entries_in_merge_order()
        .into_iter()
        .map(|entry| {
            let mut view = ModelView::from_entry(catalog, entry.clone());
            let explicit_prefs = prefs.explicit_prefs_for(&entry.id);
            view.selected_reasoning_level =
                (!entry.supported_reasoning_levels.is_empty()).then(|| {
                    let requested = explicit_prefs
                        .as_ref()
                        .map(|prefs| prefs.reasoning)
                        .unwrap_or_else(|| prefs.default_reasoning());
                    clamp_reasoning_level(requested, &entry.supported_reasoning_levels)
                        .as_str()
                        .to_string()
                });
            view.selected_speed = entry.resolve_speed(prefs.speed_for(&entry.id));
            let chosen = explicit_prefs
                .and_then(|prefs| prefs.context_window)
                .filter(|value| entry.context_window_options.contains(value));
            view.context_window_explicit = chosen.is_some();
            view.selected_context_window = chosen.or_else(|| {
                entry.context_window.filter(|value| {
                    entry.context_window_options.is_empty()
                        || entry.context_window_options.contains(value)
                })
            });
            view
        })
        .collect()
}

pub fn list_provider_keys(cfg: &AppConfig) -> Result<Vec<ProviderKeyView>, AppError> {
    let env_path = runtime_env_path(cfg)?;
    refresh_managed_credentials(&env_path)?;
    let vars = read_env_entries(&env_path)?;
    Ok(vars
        .into_iter()
        .filter(|(env_name, value)| {
            is_valid_api_key_env_name(env_name)
                && env_name.ends_with("_API_KEY")
                && !value.trim().is_empty()
        })
        .map(|(env_name, _)| ProviderKeyView {
            provider: String::new(),
            env_name,
            key_present: true,
            model_ids: Vec::new(),
        })
        .collect())
}

pub fn resolve_provider_key_env_name(catalog: &ModelCatalog, raw: &str) -> String {
    let candidate = raw.trim();
    if candidate.is_empty() {
        return String::new();
    }
    if is_valid_api_key_env_name(candidate) {
        return candidate.to_string();
    }
    catalog
        .iter_in_merge_order()
        .filter(|entry| entry.provider == candidate)
        .find_map(|entry| key_slot(catalog, entry))
        .unwrap_or_else(|| env_name_for_provider(candidate))
}

pub fn upsert_user_model(
    cfg: &AppConfig,
    input: ModelEntryInput,
) -> Result<UpsertModelResult, AppError> {
    let entry = input.into_model_entry()?;
    let warnings = collect_model_warnings(&entry);
    validate_mutable_model_entry(&entry)?;
    let path = ModelCatalog::default_user_path(cfg)?;
    with_file_lock(&models_lock_path(&path), || {
        let mut file = load_user_models_file(&path)?;
        let catalog = ModelCatalog::load_from_path(cfg, path.clone())?;
        stage_model(cfg, &catalog, &mut file, &entry)?;
        let rendered = render_user_models_file(&file)?;
        validate_and_write_models(cfg, &path, rendered.as_bytes())?;
        let reloaded = ModelCatalog::load_from_path(cfg, path.clone())?;
        let view = reloaded
            .lookup(&entry.id)
            .cloned()
            .map(|resolved| ModelView::from_entry(&reloaded, resolved))
            .ok_or_else(|| AppError::Config(tr("model.reloadFailed", &[("id", &entry.id)])))?;
        Ok(UpsertModelResult {
            model: view,
            warnings: warnings.clone(),
        })
    })
}

/// Writes a batch with one validation and one file write: either every entry is
/// saved or the file stays unchanged, so the dialog never leaves a partial selection.
pub fn upsert_user_models(
    cfg: &AppConfig,
    inputs: Vec<ModelEntryInput>,
) -> Result<UpsertModelsResult, AppError> {
    let mut entries = Vec::with_capacity(inputs.len());
    let mut warnings = Vec::new();
    for input in inputs {
        if input.use_global_output_reserve.is_some() {
            return Err(AppError::Config(tr("model.reserveSingleOnly", &[])));
        }
        let entry = input.into_model_entry()?;
        validate_mutable_model_entry(&entry)?;
        warnings.extend(collect_model_warnings(&entry));
        entries.push(entry);
    }
    if entries.is_empty() {
        return Ok(UpsertModelsResult {
            models: Vec::new(),
            warnings,
        });
    }
    let path = ModelCatalog::default_user_path(cfg)?;
    with_file_lock(&models_lock_path(&path), || {
        let mut file = load_user_models_file(&path)?;
        let catalog = ModelCatalog::load_from_path(cfg, path.clone())?;
        for entry in &entries {
            stage_model(cfg, &catalog, &mut file, entry)?;
        }
        let rendered = render_user_models_file(&file)?;
        validate_and_write_models(cfg, &path, rendered.as_bytes())?;
        let reloaded = ModelCatalog::load_from_path(cfg, path.clone())?;
        let models = entries
            .iter()
            .map(|entry| {
                reloaded
                    .lookup(&entry.id)
                    .cloned()
                    .map(|resolved| ModelView::from_entry(&reloaded, resolved))
                    .ok_or_else(|| AppError::Config(tr("model.reloadFailed", &[("id", &entry.id)])))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(UpsertModelsResult {
            models,
            warnings: warnings.clone(),
        })
    })
}

/// 在 models.toml 锁内从磁盘加载当前目录，并在同一临界区完成依赖该目录的写入。
///
/// 删除和选择模型都通过此入口，以免一个请求已基于旧缓存验证模型、另一个请求
/// 随后删除该模型后，前者又把已删除的 ID 写回会话或默认配置。
pub fn with_current_model_catalog<T>(
    cfg: &AppConfig,
    work: impl FnOnce(&ModelCatalog) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let path = ModelCatalog::default_user_path(cfg)?;
    with_file_lock(&models_lock_path(&path), || {
        let catalog = ModelCatalog::load_from_path(cfg, path.clone())?;
        work(&catalog)
    })
}

pub fn remove_user_model(cfg: &AppConfig, model_id: &str) -> Result<(), AppError> {
    remove_user_model_with_config_path(cfg, None, model_id)
}

/// 删除用户模型，并在提供真实配置路径时一并忘掉所有持久化的同名选择。
///
/// CLI / serve 必须传配置路径；保留无路径 wrapper 仅供旧的内存隔离测试使用，不能用于
/// 用户实际删除操作。
pub fn remove_user_model_with_config_path(
    cfg: &AppConfig,
    config_path: Option<&Path>,
    model_id: &str,
) -> Result<(), AppError> {
    let trimmed = model_id.trim();
    if trimmed.is_empty() {
        return Err(AppError::Config(tr("model.idRequired", &[])));
    }
    let path = ModelCatalog::default_user_path(cfg)?;
    with_file_lock(&models_lock_path(&path), || {
        let current = ModelCatalog::load_from_path(cfg, path.clone())?;
        reject_managed(&current, trimmed)?;
        if !current.is_user_model(trimmed) {
            if current.lookup(trimmed).is_some() {
                return Err(AppError::Config(tr(
                    "model.builtinDelete",
                    &[("id", trimmed)],
                )));
            }
            return Err(AppError::Config(tr("model.notFound", &[("id", trimmed)])));
        }
        remove_user_models_locked(cfg, config_path, &path, &current, &[trimmed.to_string()])
    })
}

/// Removes the user entries of one key slot, clears the selections that point at
/// them like `remove_model`, then deletes the key Tomcat saved for that slot. A key
/// supplied by the environment cannot be deleted and is reported instead.
pub fn remove_provider(
    cfg: &AppConfig,
    config_path: &Path,
    key_env: &str,
) -> Result<RemoveProviderResult, AppError> {
    let key_env = key_env.trim().to_string();
    validate_api_key_env_name(&key_env)?;
    let path = ModelCatalog::default_user_path(cfg)?;
    let (removed_model_ids, slot_in_use) = with_file_lock(&models_lock_path(&path), || {
        let current = ModelCatalog::load_from_path(cfg, path.clone())?;
        let slot_entries = current
            .entries_in_merge_order()
            .into_iter()
            .filter(|entry| key_slot(&current, entry).as_deref() == Some(key_env.as_str()))
            .collect::<Vec<_>>();
        let ids = slot_entries
            .iter()
            .filter(|entry| current.is_user_model(&entry.id))
            .map(|entry| entry.id.clone())
            .collect::<Vec<_>>();
        if !ids.is_empty() {
            remove_user_models_locked(cfg, Some(config_path), &path, &current, &ids)?;
        }
        Ok((ids, !slot_entries.is_empty()))
    })?;
    let env_path = runtime_env_path(cfg)?;
    let key_removed = with_file_lock(&env_lock_path(&env_path), || {
        let mut vars = read_env_entries(&env_path)?;
        let removed = vars.remove(&key_env).is_some();
        if removed {
            write_env_entries(&env_path, &vars)?;
        }
        refresh_managed_credentials(&env_path)?;
        Ok(removed)
    })?;
    if !slot_in_use && !key_removed {
        return Err(AppError::Config(tr(
            "model.providerNotFound",
            &[("name", &key_env)],
        )));
    }
    Ok(RemoveProviderResult {
        removed_model_ids,
        key_removed,
        key_source: key_source_for_env(&key_env),
    })
}

/// Caller holds the models.toml lock and has checked that every id is a user entry.
fn remove_user_models_locked(
    cfg: &AppConfig,
    config_path: Option<&Path>,
    path: &Path,
    current: &ModelCatalog,
    ids: &[String],
) -> Result<(), AppError> {
    let session_stores = session_store_paths(cfg)?;
    let releases = ids
        .iter()
        .filter(|id| !current.is_builtin_seed(id))
        .collect::<Vec<_>>();
    if !releases.is_empty() {
        for store_path in &session_stores {
            precheck_model_override_store(store_path)?;
        }
    }

    for id in &releases {
        let mut cleared = Vec::new();
        if let Some(config_path) = config_path {
            let references = clear_model_references(config_path, id)?;
            cleared.extend(references.into_iter().map(str::to_string));
        }
        for store_path in &session_stores {
            match clear_model_overrides_in_store(store_path, id) {
                Ok(0) => {}
                Ok(count) => cleared.push(tr(
                    "model.selectionsCleared",
                    &[
                        ("count", &count.to_string()),
                        ("path", &store_path.display().to_string()),
                    ],
                )),
                Err(error) => return Err(removal_partial_error(id, &cleared, error)),
            }
        }
    }

    let mut file = load_user_models_file(path)?;
    for id in ids {
        let before = file.models.len();
        file.models.retain(|entry| entry.id.trim() != id);
        if file.models.len() == before {
            return Err(AppError::Config(tr("model.notInFile", &[("id", id)])));
        }
    }
    let rendered = render_user_models_file(&file)?;
    validate_and_write_models(cfg, path, rendered.as_bytes())
}

fn session_store_paths(cfg: &AppConfig) -> Result<Vec<PathBuf>, AppError> {
    let agents_dir = get_work_dir(cfg)?.join("agents");
    let entries = match std::fs::read_dir(&agents_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(AppError::Io(error)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(AppError::Io)?;
        if !entry.file_type().map_err(AppError::Io)?.is_dir() {
            continue;
        }
        let store_path = entry.path().join("sessions").join("sessions.json");
        match std::fs::metadata(&store_path) {
            Ok(_) => paths.push(store_path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(AppError::Io(error)),
        }
    }
    paths.sort();
    Ok(paths)
}

fn removal_partial_error(model_id: &str, cleared: &[String], error: AppError) -> AppError {
    if cleared.is_empty() {
        return error;
    }
    AppError::Config(tr(
        "model.removePartial",
        &[
            ("id", model_id),
            ("cleared", &cleared.join("、")),
            ("detail", &error.to_string()),
        ],
    ))
}

/// Returns whether the file was written; `only_if_unset` skips an existing default.
pub fn set_default_model(
    cfg: &AppConfig,
    config_path: &Path,
    model_id: &str,
    only_if_unset: bool,
) -> Result<bool, AppError> {
    write_model_selection(cfg, config_path, "default_model", model_id, only_if_unset)
}

/// Points the utility role (`llm.title_model`) at a catalog model.
pub fn set_utility_model(
    cfg: &AppConfig,
    config_path: &Path,
    model_id: &str,
) -> Result<(), AppError> {
    write_model_selection(cfg, config_path, "title_model", model_id, false).map(|_| ())
}

fn write_model_selection(
    cfg: &AppConfig,
    config_path: &Path,
    key: &str,
    model_id: &str,
    only_if_unset: bool,
) -> Result<bool, AppError> {
    let trimmed = model_id.trim();
    if trimmed.is_empty() {
        return Err(AppError::Config(tr("model.defaultRequired", &[])));
    }
    with_current_model_catalog(cfg, |catalog| {
        catalog.lookup_explicit(trimmed)?;
        write_llm_model_key(config_path, key, trimmed, only_if_unset)
    })
}

/// Keep the catalog locked until the latest on-disk selection has been validated and saved.
pub(crate) fn save_role_settings(
    cfg: &AppConfig,
    path: &Path,
    role: crate::infra::config::Selection,
    patch: crate::infra::config::SelectionPatch<'_>,
) -> Result<(), AppError> {
    use crate::infra::config::{environment_locked, write_selection};
    with_current_model_catalog(cfg, |catalog| {
        if let Some(Some(id)) = patch.model {
            if id.trim().is_empty() || id.contains("://") {
                return Err(AppError::Config(tr("model.defaultRequired", &[])));
            }
            catalog.lookup_explicit(id.trim())?;
        }
        write_selection(path, role, patch, |latest| {
            if let Some(Some(level)) = patch.effort {
                let fixed = if environment_locked(role.keys().0) {
                    role.selected(cfg)
                } else {
                    role.selected(latest)
                };
                if let Some(id) = fixed {
                    let entry = catalog.lookup_explicit(id.trim())?;
                    if !entry
                        .supported_reasoning_levels
                        .iter()
                        .any(|v| crate::core::llm::ThinkingLevel::parse(v) == Some(level))
                    {
                        return Err(AppError::Config(format!(
                            "Unsupported thinking level: {}",
                            level.as_str()
                        )));
                    }
                }
            }
            Ok(())
        })
        .map(|_| ())
    })
}

pub fn set_provider_key(
    cfg: &AppConfig,
    input: ProviderKeyInput,
) -> Result<ModelKeyStatus, AppError> {
    let env_name = input.env_name.trim().to_string();
    let value = input.value.trim().to_string();
    if !is_valid_api_key_env_name(&env_name) {
        return Err(AppError::Config(tr(
            "model.envInvalid",
            &[("field", "envName"), ("name", &env_name)],
        )));
    }
    if value.is_empty() {
        return Err(AppError::Config(tr(
            "model.keyRequired",
            &[("name", &env_name)],
        )));
    }
    let env_path = runtime_env_path(cfg)?;
    with_file_lock(&env_lock_path(&env_path), || {
        let mut vars = read_env_entries(&env_path)?;
        vars.insert(env_name.clone(), value);
        write_env_entries(&env_path, &vars)?;
        refresh_managed_credentials(&env_path)?;
        Ok(ModelKeyStatus {
            key_present: key_present_for_env(&env_name),
            env_name,
        })
    })
}

pub(crate) fn clear_provider_key(cfg: &AppConfig, env_name: &str) -> Result<bool, AppError> {
    validate_api_key_env_name(env_name)?;
    with_current_model_catalog(cfg, |catalog| {
        if catalog
            .entries_in_merge_order()
            .iter()
            .any(|entry| key_slot(catalog, entry).as_deref() == Some(env_name))
        {
            return Err(AppError::Config(format!(
                "{env_name} is used by a model; manage it in Settings → Models"
            )));
        }
        let env_path = runtime_env_path(cfg)?;
        with_file_lock(&env_lock_path(&env_path), || {
            let mut vars = read_env_entries(&env_path)?;
            let removed = vars.remove(env_name).is_some();
            if removed {
                write_env_entries(&env_path, &vars)?;
            }
            super::auth::refresh_managed_credentials_from_entries(&vars);
            Ok(removed)
        })
    })
}

fn reject_managed(catalog: &ModelCatalog, id: &str) -> Result<(), AppError> {
    if catalog.is_managed(id) {
        Err(AppError::Config(tr("model.managedReadOnly", &[("id", id)])))
    } else {
        Ok(())
    }
}

fn normalize_optional(value: Option<String>) -> Option<String> {
    value
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty())
}

fn validate_mutable_model_entry(entry: &ModelEntry) -> Result<(), AppError> {
    let registered = super::registered_provider_ids();
    if !registered.iter().any(|api| *api == entry.api) {
        return Err(AppError::Config(tr(
            "model.apiUnregistered",
            &[
                ("id", &entry.id),
                ("api", &entry.api),
                ("available", &registered.join(", ")),
            ],
        )));
    }
    Ok(())
}

/// The local key slot, or `None` when an external program supplies the model's key.
pub(crate) fn key_slot(catalog: &ModelCatalog, entry: &ModelEntry) -> Option<String> {
    (!catalog.is_managed(&entry.id)).then(|| {
        entry
            .api_key_env
            .as_deref()
            .map(str::trim)
            .filter(|slot| !slot.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| env_name_for_provider(&entry.provider))
    })
}

fn model_entry_to_user_model(entry: &ModelEntry) -> UserModelEntry {
    UserModelEntry {
        id: entry.id.clone(),
        model_name: entry.model_name.clone(),
        api: Some(entry.api.clone()),
        provider: Some(entry.provider.clone()),
        api_key_env: entry.api_key_env.clone(),
        base_url: entry.base_url.clone(),
        capabilities: Some(PartialCapabilities {
            vision: Some(entry.capabilities.vision),
            files: Some(entry.capabilities.files),
            tools: Some(entry.capabilities.tools),
            reasoning: Some(entry.capabilities.reasoning),
        }),
        context_window: entry.context_window,
        context_window_options: (!entry.context_window_options.is_empty())
            .then(|| entry.context_window_options.clone()),
        max_output_tokens: entry.max_output_tokens,
        use_global_output_reserve: None,
        description: entry.description.clone(),
        thinking_format: entry.thinking_format.clone(),
        supported_reasoning_levels: Some(entry.supported_reasoning_levels.clone()),
        supported_speeds: Some(entry.supported_speeds.clone()),
        extra: toml::Table::new(),
    }
}

fn collect_model_warnings(entry: &ModelEntry) -> Vec<String> {
    if !entry.capabilities.reasoning {
        return Vec::new();
    }
    let mut warnings = Vec::new();
    if matches!(entry.api.as_str(), "openai" | "openai-responses") {
        let fmt = ThinkingFormat::parse_or_auto(entry.thinking_format.as_deref())
            .resolve_for_api(entry.api.as_str());
        let probe = resolve_request_fields(&ThinkingConfig::default(), fmt);
        if probe.reasoning_effort.is_none() {
            warnings.push(tr(
                "model.reasoningWarning",
                &[("api", &entry.api), ("format", fmt.as_str())],
            ));
        }
    }
    warnings
}

/// Validate the effective model before loading the file with the tolerant startup reader.
fn stage_model(
    cfg: &AppConfig,
    catalog: &ModelCatalog,
    file: &mut UserModelsFile,
    entry: &ModelEntry,
) -> Result<(), AppError> {
    reject_managed(catalog, &entry.id)?;
    let old = catalog.overrides.get(&entry.id);
    let mut next = model_entry_to_user_model(entry);
    next.use_global_output_reserve =
        match (entry.use_global_output_reserve, entry.max_output_tokens) {
            (Some(false), Some(_)) => Some(false),
            (Some(true), None) | (None, None) => None,
            (None, Some(n)) => old
                .filter(|v| v.max_output_tokens == Some(n))
                .and_then(|v| v.use_global_output_reserve),
            _ => return Err(AppError::Config(tr("model.reserveSelectionInvalid", &[]))),
        };
    let merged = super::catalog::merge_user_model(
        next.clone(),
        catalog.builtin.get(&entry.id).cloned(),
        &cfg.context,
        false,
    )?;
    let changed = catalog.lookup(&entry.id).is_none_or(|prev| {
        prev.api != merged.api
            || prev.context_window != merged.context_window
            || prev.max_output_tokens != merged.max_output_tokens
            || prev.context_window_options != merged.context_window_options
            || prev.use_global_output_reserve != merged.use_global_output_reserve
    });
    if changed || entry.use_global_output_reserve.is_some() {
        super::EffectiveModelLimits::resolve(&merged, &cfg.context)?;
        if let Some(min) = merged.context_window_options.iter().min() {
            super::EffectiveModelLimits::resolve_with_context_window(
                &merged,
                &cfg.context,
                Some(*min),
            )?;
        }
    }
    upsert_user_model_entry(file, next);
    Ok(())
}

fn upsert_user_model_entry(file: &mut UserModelsFile, mut next: UserModelEntry) {
    if let Some(existing) = file.models.iter_mut().find(|entry| entry.id == next.id) {
        next.extra = std::mem::take(&mut existing.extra);
        *existing = next;
    } else {
        file.models.push(next);
    }
}

fn validate_and_write_models(cfg: &AppConfig, path: &Path, content: &[u8]) -> Result<(), AppError> {
    let staged = staged_models_path(path);
    write_file_atomic(&staged, content)?;
    let validated = ModelCatalog::load_from_path(cfg, staged.clone());
    if let Err(error) = std::fs::remove_file(&staged) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(AppError::Io(error));
        }
    }
    validated?;
    write_file_atomic(path, content)
}

fn staged_models_path(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(".models.toml.validate")
}

fn runtime_env_path(cfg: &AppConfig) -> Result<PathBuf, AppError> {
    Ok(get_work_dir(cfg)?.join("assets").join(".env"))
}

fn models_lock_path(path: &Path) -> PathBuf {
    sibling_lock_path(path, "models.toml.lock")
}

fn env_lock_path(path: &Path) -> PathBuf {
    sibling_lock_path(path, ".env.lock")
}

fn sibling_lock_path(path: &Path, file_name: &str) -> PathBuf {
    path.parent()
        .unwrap_or_else(|| Path::new("."))
        .join(file_name)
}

fn with_file_lock<T>(
    lock_path: &Path,
    work: impl FnOnce() -> Result<T, AppError>,
) -> Result<T, AppError> {
    const LOCK_TIMEOUT: Duration = Duration::from_secs(10);
    const LOCK_RETRY: Duration = Duration::from_millis(50);

    if let Some(parent) = lock_path.parent() {
        std::fs::create_dir_all(parent).map_err(AppError::Io)?;
    }
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(lock_path)
        .map_err(AppError::Io)?;
    let deadline = Instant::now() + LOCK_TIMEOUT;
    loop {
        match file.try_lock_exclusive() {
            Ok(()) => break,
            Err(error) if Instant::now() < deadline => {
                if !crate::infra::platform::is_lock_contended(&error) {
                    return Err(AppError::Io(error));
                }
                std::thread::sleep(LOCK_RETRY);
            }
            Err(error) if crate::infra::platform::is_lock_contended(&error) => {
                return Err(AppError::Config(tr(
                    "model.lockTimeout",
                    &[
                        ("milliseconds", &LOCK_TIMEOUT.as_millis().to_string()),
                        ("path", &lock_path.display().to_string()),
                    ],
                )));
            }
            Err(error) => return Err(AppError::Io(error)),
        }
    }
    let result = work();
    if let Err(error) = file.unlock() {
        tracing::warn!(path = %lock_path.display(), error = %error, "model file lock release failed");
    }
    result
}

fn validate_api_key_env_name(env_name: &str) -> Result<(), AppError> {
    if !is_valid_api_key_env_name(env_name) {
        return Err(AppError::Config(tr(
            "model.envInvalid",
            &[("field", "api_key_env"), ("name", env_name)],
        )));
    }
    Ok(())
}

pub(crate) fn is_valid_api_key_env_name(candidate: &str) -> bool {
    let mut chars = candidate.chars();
    matches!(chars.next(), Some(ch) if ch.is_ascii_uppercase() || ch == '_')
        && chars.all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}
