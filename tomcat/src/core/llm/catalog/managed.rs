//! Read-only model fragments supplied by external programs. Never include the
//! JSON or serde's input values in diagnostics: the document contains a key.
use super::{merge_user_model, ContextConfig, ModelCatalog, UserModelEntry};
use serde::Deserialize;
use serde_json::Value;
use std::{fs, io::ErrorKind, path::Path, sync::Arc};

#[derive(Clone)]
pub(super) struct FragmentKey(Arc<str>);

impl std::fmt::Debug for FragmentKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

#[derive(Deserialize)]
struct Fragment {
    provider: String,
    api: String,
    base_url: String,
    api_key: String,
    models: Vec<Value>,
}

impl ModelCatalog {
    pub(crate) fn is_managed(&self, id: &str) -> bool {
        self.managed_keys.contains_key(id.trim())
    }

    pub(in crate::core::llm) fn managed_key(&self, id: &str) -> Option<&str> {
        self.managed_keys.get(id.trim()).map(|key| key.0.as_ref())
    }

    pub(super) fn import_fragments(&mut self, context: &ContextConfig) {
        let dir = self.user_path.with_file_name("models.d");
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return,
            Err(e) => {
                self.diagnostics.push(format!("{}: {e}", dir.display()));
                return;
            }
        };
        let mut paths = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) if entry.path().extension().is_some_and(|ext| ext == "json") => {
                    paths.push(entry.path());
                }
                Ok(_) => (),
                Err(e) => self.diagnostics.push(format!("{}: {e}", dir.display())),
            }
        }
        paths.sort();
        for path in paths {
            if let Err(reason) = self.import_fragment(&path, context) {
                self.diagnostics
                    .push(format!("{}: {reason}", path.display()));
            }
        }
    }

    fn import_fragment(
        &mut self,
        path: &Path,
        context: &ContextConfig,
    ) -> Result<(), &'static str> {
        if !path.is_file() {
            return Err("not a regular file");
        }
        let data = fs::read(path).map_err(|_| "cannot read model fragment")?;
        let raw: Value = serde_json::from_slice(&data).map_err(|_| "invalid JSON")?;
        // Disconnecting a producer can leave an empty object instead of removing the file.
        if raw.as_object().is_some_and(|fields| fields.is_empty()) {
            return Ok(());
        }
        let fragment: Fragment = serde_json::from_value(raw)
            .map_err(|_| "expected provider, api, base_url, api_key and models[]")?;
        if [
            &fragment.provider,
            &fragment.api,
            &fragment.base_url,
            &fragment.api_key,
        ]
        .iter()
        .any(|s| s.trim().is_empty())
        {
            return Err("empty connection field in model fragment");
        }
        let key = FragmentKey(Arc::from(fragment.api_key));
        for (index, row) in fragment.models.into_iter().enumerate() {
            let merged = (|| {
                if ["api_key_env", "api_key", "api", "provider", "base_url"]
                    .iter()
                    .any(|k| row.get(*k).is_some())
                {
                    return Err("connection fields belong to the fragment".to_owned());
                }
                // Only managed fragments declare prompt capacity. In models.toml this
                // remains an unknown field, preserved by the admin editor.
                let input_limit = row
                    .get("max_input_tokens")
                    .map(|value| {
                        value
                            .as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .filter(|&n| n > 0)
                            .ok_or("invalid max_input_tokens")
                    })
                    .transpose()?;
                let mut model: UserModelEntry =
                    serde_json::from_value(row).map_err(|_| "invalid model fields")?;
                let id = model.id.trim();
                if id.is_empty() || id != model.id {
                    return Err("invalid model id".into());
                }
                if self.by_id.contains_key(id) {
                    return Err(format!("duplicate model id `{id}`"));
                }
                model.api = Some(fragment.api.clone());
                model.provider = Some(fragment.provider.clone());
                model.base_url = Some(fragment.base_url.clone());
                let mut entry =
                    merge_user_model(model, None, context, false).map_err(|e| e.to_string())?;
                if let Some(limit) = input_limit {
                    if entry.context_window.is_none_or(|window| limit > window) {
                        return Err(
                            "max_input_tokens requires a context_window at least as large".into(),
                        );
                    }
                    entry.max_input_tokens = Some(limit);
                }
                Ok(entry)
            })();
            match merged {
                Ok(model) => {
                    self.managed_keys.insert(model.id.clone(), key.clone());
                    self.ordered_ids.push(model.id.clone());
                    self.by_id.insert(model.id.clone(), model);
                }
                Err(e) => self
                    .diagnostics
                    .push(format!("{}: models[{index}]: {e}", path.display())),
            }
        }
        Ok(())
    }
}
