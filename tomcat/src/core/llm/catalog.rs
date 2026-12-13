use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use parking_lot::RwLock;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::thinking_policy::{
    clamp_reasoning_level, normalize_supported_reasoning_levels,
    safe_supported_reasoning_levels_for, ThinkingLevel,
};
use super::Speed;
use crate::core::session::ModelPrefsStore;
use crate::infra::config::{get_work_dir, AppConfig, ContextConfig};
use crate::infra::error::AppError;

mod managed;

const BUILTIN_MODELS_TOML: &str = include_str!("builtin_models.toml");

fn default_tools_enabled() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Capabilities {
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub files: bool,
    #[serde(default = "default_tools_enabled")]
    pub tools: bool,
    #[serde(default)]
    pub reasoning: bool,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            vision: false,
            files: false,
            tools: true,
            reasoning: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelEntry {
    pub id: String,
    #[serde(default)]
    pub model_name: Option<String>,
    pub api: String,
    pub provider: String,
    #[serde(default)]
    pub api_key_env: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default)]
    pub context_window: Option<u32>,
    #[serde(default)]
    pub context_window_options: Vec<u32>,
    /// Explicit prompt capacity from a managed catalog, before local headroom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_global_output_reserve: Option<bool>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub thinking_format: Option<String>,
    #[serde(default)]
    pub supported_reasoning_levels: Vec<String>,
    /// Accelerated speeds only; Standard is implicit.
    #[serde(default)]
    pub supported_speeds: Vec<Speed>,
}

impl ModelEntry {
    pub fn request_model_name(&self) -> &str {
        self.model_name.as_deref().unwrap_or(self.id.as_str())
    }

    pub fn resolve_speed(&self, requested: Speed) -> Option<Speed> {
        if self.supported_speeds.is_empty() {
            None
        } else if requested == Speed::Standard || self.supported_speeds.contains(&requested) {
            Some(requested)
        } else {
            Some(Speed::Standard)
        }
    }
}

use crate::infra::i18n::tr;

/// Validate the hard relationship between a model's total context capacity and
/// its maximum output capacity. Both catalog loading and runtime fallback
/// resolution call this one helper so configuration errors fail early without
/// creating a second rule.
pub(crate) fn validate_model_limit_values(
    model_id: &str,
    context_window: usize,
    max_output_tokens: Option<usize>,
) -> Result<(), AppError> {
    if context_window == 0 {
        return Err(AppError::Config(tr(
            "model.contextPositive",
            &[("id", model_id)],
        )));
    }
    if let Some(output) = max_output_tokens {
        if output == 0 || output > context_window {
            return Err(AppError::Config(tr(
                "model.outputRange",
                &[("id", model_id)],
            )));
        }
    }
    Ok(())
}

/// Normalize and validate the selectable context tiers for one model.
///
/// The catalog and the model upsert path both call this helper so a model
/// cannot be accepted with one set of tier rules and later rejected with
/// another. An empty list deliberately means "there is no selectable tier".
pub(crate) fn validate_context_window_options(
    model_id: &str,
    context_window: Option<u32>,
    options: &[u32],
    max_output_tokens: Option<u32>,
) -> Result<Vec<u32>, AppError> {
    let mut normalized = options.to_vec();
    normalized.sort_unstable();
    normalized.dedup();

    for option in &normalized {
        validate_model_limit_values(
            model_id,
            *option as usize,
            max_output_tokens.map(|value| value as usize),
        )?;
    }

    if !normalized.is_empty() {
        let Some(default_window) = context_window else {
            return Err(AppError::Config(tr(
                "model.contextDefaultMissing",
                &[("id", model_id)],
            )));
        };
        if !normalized.contains(&default_window) {
            return Err(AppError::Config(tr(
                "model.contextDefaultInvalid",
                &[("id", model_id), ("value", &default_window.to_string())],
            )));
        }
    }

    Ok(normalized)
}

/// Accept Standard in input, but store only the accelerated capabilities.
pub(crate) fn normalize_supported_speeds(speeds: &[Speed]) -> Vec<Speed> {
    let mut normalized: Vec<_> = speeds
        .iter()
        .copied()
        .filter(|speed| *speed != Speed::Standard)
        .collect();
    normalized.sort_unstable();
    normalized.dedup();
    normalized
}

#[derive(Debug, Clone)]
pub struct ModelCatalog {
    by_id: HashMap<String, ModelEntry>,
    user_path: PathBuf,
    ordered_ids: Vec<String>,
    user_ids: HashSet<String>,
    pub(super) builtin: HashMap<String, ModelEntry>,
    pub(super) overrides: HashMap<String, UserModelEntry>,
    managed_keys: HashMap<String, managed::FragmentKey>,
    /// User entries skipped because they lack `api`/`provider` and no builtin supplies them
    /// (e.g. a partial override of a retired builtin). One stale entry must not stop the catalog.
    diagnostics: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SharedModelCatalog {
    inner: Arc<RwLock<Arc<ModelCatalog>>>,
    generation: Arc<AtomicU64>,
}

impl ModelCatalog {
    pub fn load(config: &AppConfig) -> Result<Self, AppError> {
        let user_path = Self::default_user_path(config)?;
        Self::load_from_path(config, user_path)
    }

    pub fn load_from_path(config: &AppConfig, user_path: PathBuf) -> Result<Self, AppError> {
        let mut by_id = HashMap::new();
        let mut ordered_ids = Vec::new();
        let mut user_ids = HashSet::new();
        let mut overrides = HashMap::new();
        let mut diagnostics = Vec::new();
        for entry in builtin_seed_entries_result(&config.context)? {
            ordered_ids.push(entry.id.clone());
            by_id.insert(entry.id.clone(), entry);
        }
        let builtin = by_id.clone();
        if user_path.exists() {
            let file = load_user_models_file(&user_path)?;
            for raw in file.models {
                let model_id = raw.id.clone();
                let existing = by_id.remove(&model_id);
                if existing.is_none() {
                    if let Some(field) = missing_definition_field(&raw) {
                        diagnostics.push(tr(
                            "model.orphanEntry",
                            &[
                                ("id", raw.id.trim()),
                                ("field", field),
                                ("path", &user_path.display().to_string()),
                            ],
                        ));
                        continue;
                    }
                }
                user_ids.insert(model_id.clone());
                overrides.insert(model_id.clone(), raw.clone());
                let merged = merge_user_model(raw, existing, &config.context, true)?;
                if !ordered_ids.iter().any(|existing| existing == &merged.id) {
                    ordered_ids.push(merged.id.clone());
                }
                by_id.insert(merged.id.clone(), merged);
            }
        }
        let mut catalog = Self {
            by_id,
            user_path,
            ordered_ids,
            user_ids,
            builtin,
            overrides,
            diagnostics,
            managed_keys: HashMap::new(),
        };
        catalog.import_fragments(&config.context);
        Ok(catalog)
    }

    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    pub fn default_user_path(config: &AppConfig) -> Result<PathBuf, AppError> {
        Ok(get_work_dir(config)?.join("models.toml"))
    }

    pub fn user_path(&self) -> &Path {
        &self.user_path
    }

    pub fn lookup(&self, model_id: &str) -> Option<&ModelEntry> {
        self.by_id.get(model_id.trim())
    }

    pub fn lookup_explicit(&self, model_id: &str) -> Result<ModelEntry, AppError> {
        self.lookup(model_id)
            .cloned()
            .ok_or_else(|| missing_model_error(model_id, &self.user_path))
    }

    pub fn entries(&self) -> Vec<ModelEntry> {
        let mut entries: Vec<_> = self.by_id.values().cloned().collect();
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        entries
    }

    pub fn entries_in_merge_order(&self) -> Vec<ModelEntry> {
        self.iter_in_merge_order().cloned().collect()
    }

    pub(crate) fn iter_in_merge_order(&self) -> impl Iterator<Item = &ModelEntry> {
        self.ordered_ids.iter().filter_map(|id| self.by_id.get(id))
    }

    pub fn is_user_model(&self, model_id: &str) -> bool {
        self.user_ids.contains(model_id.trim())
    }

    pub fn is_builtin_seed(&self, model_id: &str) -> bool {
        self.builtin.contains_key(model_id.trim())
    }
}

impl SharedModelCatalog {
    pub fn load(config: &AppConfig) -> Result<Self, AppError> {
        Ok(Self::from(ModelCatalog::load(config)?))
    }

    pub fn snapshot(&self) -> Arc<ModelCatalog> {
        self.inner.read().clone()
    }

    pub(crate) fn versioned_snapshot(&self) -> (Arc<ModelCatalog>, u64) {
        let current = self.inner.read();
        (Arc::clone(&current), self.generation())
    }

    pub fn replace(&self, catalog: ModelCatalog) -> Arc<ModelCatalog> {
        let next = Arc::new(catalog);
        let mut snapshot = self.inner.write();
        *snapshot = next.clone();
        self.generation.fetch_add(1, Ordering::Relaxed);
        next
    }

    pub fn reload(&self, config: &AppConfig) -> Result<Arc<ModelCatalog>, AppError> {
        let user_path = self.snapshot().user_path().to_path_buf();
        let next = ModelCatalog::load_from_path(config, user_path)?;
        Ok(self.replace(next))
    }

    pub fn lookup(&self, model_id: &str) -> Option<ModelEntry> {
        self.snapshot().lookup(model_id).cloned()
    }

    pub fn lookup_explicit(&self, model_id: &str) -> Result<ModelEntry, AppError> {
        self.snapshot().lookup_explicit(model_id)
    }

    pub fn entries(&self) -> Vec<ModelEntry> {
        self.snapshot().entries()
    }

    pub fn entries_in_merge_order(&self) -> Vec<ModelEntry> {
        self.snapshot().entries_in_merge_order()
    }

    pub fn is_user_model(&self, model_id: &str) -> bool {
        self.snapshot().is_user_model(model_id)
    }

    pub fn is_builtin_seed(&self, model_id: &str) -> bool {
        self.snapshot().is_builtin_seed(model_id)
    }

    pub fn user_path(&self) -> PathBuf {
        self.snapshot().user_path().to_path_buf()
    }

    pub fn with_catalog<R>(&self, f: impl FnOnce(&ModelCatalog) -> R) -> R {
        let snapshot = self.snapshot();
        f(snapshot.as_ref())
    }

    /// Resolves the user's requested effort for a model, clamping it to the
    /// model's advertised capability when that model is known to the catalog.
    ///
    /// Keep this in the shared catalog boundary: every agent path must apply
    /// the same preference lookup and capability clamp, rather than each
    /// caller reimplementing (or forgetting) one half of the policy.
    pub fn resolve_reasoning_level(
        &self,
        prefs: &ModelPrefsStore,
        model_id: &str,
        session_level: Option<ThinkingLevel>,
    ) -> ThinkingLevel {
        self.with_catalog(|catalog| {
            let requested = session_level.unwrap_or_else(|| prefs.reasoning_for(model_id));
            catalog
                .lookup_explicit(model_id)
                .map(|entry| clamp_reasoning_level(requested, &entry.supported_reasoning_levels))
                .unwrap_or(requested)
        })
    }

    pub fn resolve_speed(&self, prefs: &ModelPrefsStore, model_id: &str) -> Option<Speed> {
        self.lookup(model_id)?
            .resolve_speed(prefs.speed_for(model_id))
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }
}

impl From<ModelCatalog> for SharedModelCatalog {
    fn from(value: ModelCatalog) -> Self {
        Self {
            inner: Arc::new(RwLock::new(Arc::new(value))),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl From<Arc<ModelCatalog>> for SharedModelCatalog {
    fn from(value: Arc<ModelCatalog>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(value)),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct UserModelsFile {
    #[serde(default)]
    pub(crate) models: Vec<UserModelEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct UserModelEntry {
    pub(crate) id: String,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) model_name: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) api: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) provider: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) api_key_env: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) base_url: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) capabilities: Option<PartialCapabilities>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) context_window: Option<u32>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) context_window_options: Option<Vec<u32>>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) max_output_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) use_global_output_reserve: Option<bool>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) description: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) thinking_format: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) supported_reasoning_levels: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) supported_speeds: Option<Vec<Speed>>,
    /// Preserve unknown top-level model fields across admin writes.
    #[serde(flatten)]
    pub(crate) extra: toml::Table,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct PartialCapabilities {
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) vision: Option<bool>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) files: Option<bool>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tools: Option<bool>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reasoning: Option<bool>,
}

pub(crate) fn load_user_models_file(path: &Path) -> Result<UserModelsFile, AppError> {
    if !path.exists() {
        return Ok(UserModelsFile::default());
    }
    let content = std::fs::read_to_string(path).map_err(AppError::Io)?;
    toml::from_str(&content).map_err(|e| {
        AppError::Config(tr(
            "model.parseFile",
            &[
                ("path", &path.display().to_string()),
                ("detail", &e.to_string()),
            ],
        ))
    })
}

pub(crate) fn render_user_models_file(file: &UserModelsFile) -> Result<String, AppError> {
    toml::to_string_pretty(file)
        .map(|text| format!("{text}\n"))
        .map_err(|e| AppError::Config(tr("model.serializeFile", &[("detail", &e.to_string())])))
}

pub(crate) fn builtin_seed_toml_text() -> &'static str {
    BUILTIN_MODELS_TOML
}

#[cfg(test)]
pub(crate) fn builtin_seed_entries(context: &ContextConfig) -> Vec<ModelEntry> {
    builtin_seed_entries_result(context)
        .unwrap_or_else(|err| panic!("解析内嵌 builtin_models.toml 失败: {err}"))
}

pub(crate) fn builtin_seed_entries_result(
    context: &ContextConfig,
) -> Result<Vec<ModelEntry>, AppError> {
    let file = toml::from_str::<UserModelsFile>(BUILTIN_MODELS_TOML)
        .map_err(|e| AppError::Config(tr("model.parseBuiltin", &[("detail", &e.to_string())])))?;
    file.models
        .into_iter()
        .map(|raw| merge_user_model(raw, None, context, false))
        .collect()
}

fn missing_definition_field(raw: &UserModelEntry) -> Option<&'static str> {
    let blank =
        |value: &Option<String>| value.as_deref().is_none_or(|value| value.trim().is_empty());
    if blank(&raw.api) {
        Some("api")
    } else if blank(&raw.provider) {
        Some("provider")
    } else {
        None
    }
}

pub(super) fn merge_user_model(
    raw: UserModelEntry,
    existing: Option<ModelEntry>,
    context: &ContextConfig,
    degrade_invalid_user_options: bool,
) -> Result<ModelEntry, AppError> {
    let mut merged = existing.unwrap_or_else(|| ModelEntry {
        id: raw.id.clone(),
        model_name: None,
        api: String::new(),
        provider: String::new(),
        api_key_env: None,
        base_url: None,
        capabilities: Capabilities::default(),
        context_window: None,
        context_window_options: Vec::new(),
        max_input_tokens: None,
        use_global_output_reserve: None,
        max_output_tokens: None,
        description: None,
        thinking_format: None,
        supported_reasoning_levels: Vec::new(),
        supported_speeds: Vec::new(),
    });
    merged.id = raw.id.clone();
    if let Some(model_name) = raw.model_name {
        merged.model_name = Some(model_name);
    }
    if let Some(api) = raw.api {
        merged.api = api;
    } else if merged.api.trim().is_empty() {
        return Err(AppError::Config(tr(
            "model.explicitField",
            &[("id", raw.id.trim()), ("field", "api")],
        )));
    }
    if let Some(provider) = raw.provider {
        merged.provider = provider;
    } else if merged.provider.trim().is_empty() {
        return Err(AppError::Config(tr(
            "model.explicitField",
            &[("id", raw.id.trim()), ("field", "provider")],
        )));
    }
    if let Some(api_key_env) = raw.api_key_env {
        merged.api_key_env = Some(api_key_env);
    }
    if let Some(base_url) = raw.base_url {
        merged.base_url = Some(base_url);
    } else if merged.base_url.is_none() {
        merged.base_url = infer_default_base_url(Some(merged.provider.as_str()));
    }
    if let Some(capabilities) = raw.capabilities {
        apply_partial_capabilities(&mut merged.capabilities, capabilities);
    }
    let context_window_overridden = raw.context_window.is_some();
    let context_window_options = raw.context_window_options;
    if let Some(context_window) = raw.context_window {
        merged.context_window = Some(context_window);
    }
    if let Some(options) = context_window_options {
        merged.context_window_options = options;
    } else if context_window_overridden {
        // An explicit single-value override means this user model has one
        // supported tier; never inherit builtin options into a contradictory state.
        merged.context_window_options.clear();
    }
    if let Some(max_output_tokens) = raw.max_output_tokens {
        merged.max_output_tokens = Some(max_output_tokens);
        merged.use_global_output_reserve = raw.use_global_output_reserve;
    }
    if let Some(description) = raw.description {
        merged.description = Some(description);
    }
    if let Some(thinking_format) = raw.thinking_format {
        merged.thinking_format = Some(thinking_format);
    }
    if let Some(levels) = raw.supported_reasoning_levels {
        let normalized = normalize_supported_reasoning_levels(&levels);
        merged.supported_reasoning_levels = if normalized.is_empty() && !levels.is_empty() {
            safe_supported_reasoning_levels_for(
                merged.api.as_str(),
                merged.thinking_format.as_deref(),
            )
        } else {
            normalized
        };
    } else if merged.supported_reasoning_levels.is_empty() {
        merged.supported_reasoning_levels = safe_supported_reasoning_levels_for(
            merged.api.as_str(),
            merged.thinking_format.as_deref(),
        );
    }
    if let Some(speeds) = raw.supported_speeds {
        merged.supported_speeds = speeds;
    }
    merged.supported_speeds = normalize_supported_speeds(&merged.supported_speeds);
    match validate_context_window_options(
        &merged.id,
        merged.context_window,
        &merged.context_window_options,
        merged.max_output_tokens,
    ) {
        Ok(options) => merged.context_window_options = options,
        Err(error) if degrade_invalid_user_options => {
            tracing::warn!(
                model_id = %merged.id,
                error = %error,
                "discarding invalid user context_window_options; model remains a single-tier model"
            );
            merged.context_window_options.clear();
        }
        Err(error) => return Err(error),
    }

    validate_model_limit_values(
        &merged.id,
        merged
            .context_window
            .map(|value| value as usize)
            .unwrap_or(context.context_window_fallback),
        merged.max_output_tokens.map(|value| value as usize),
    )?;
    Ok(merged)
}

fn apply_partial_capabilities(target: &mut Capabilities, partial: PartialCapabilities) {
    if let Some(vision) = partial.vision {
        target.vision = vision;
    }
    if let Some(files) = partial.files {
        target.files = files;
    }
    if let Some(tools) = partial.tools {
        target.tools = tools;
    }
    if let Some(reasoning) = partial.reasoning {
        target.reasoning = reasoning;
    }
}

fn missing_model_error(model_id: &str, user_path: &Path) -> AppError {
    AppError::Config(tr(
        "model.notCataloged",
        &[
            ("id", model_id.trim()),
            ("path", &user_path.display().to_string()),
        ],
    ))
}

pub(crate) fn infer_default_base_url(provider: Option<&str>) -> Option<String> {
    match provider.unwrap_or_default() {
        "openai" | "openai-responses" => Some("https://api.openai.com".to_string()),
        "deepseek" => Some("https://api.deepseek.com".to_string()),
        "mimo" => Some("https://token-plan-cn.xiaomimimo.com".to_string()),
        "zhipu" => Some("https://open.bigmodel.cn/api/paas/v4".to_string()),
        "moonshot" => Some("https://api.moonshot.cn".to_string()),
        "anthropic" | "anthropic-messages" => Some("https://api.anthropic.com".to_string()),
        "google" | "google-gemini" => Some("https://generativelanguage.googleapis.com".to_string()),
        _ => None,
    }
}
