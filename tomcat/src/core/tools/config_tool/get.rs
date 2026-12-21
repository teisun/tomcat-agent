//! `config_get` 工具实现。

use crate::infra::config::AppConfig;
use crate::infra::error::AppError;
use crate::infra::i18n::tr;

use super::allowlist;

/// 处理 `config_get` 工具调用。
///
/// 返回 JSON 形式的当前值；若 key 不存在但白名单允许，返回 `"not_set"` 字符串。
pub fn config_get_impl(key: &str, cfg: &AppConfig) -> Result<serde_json::Value, AppError> {
    if !allowlist::is_readable(key) {
        if let Some(suggestion) = allowlist::suggest(key) {
            return Err(AppError::Config(tr(
                "configTool.unknownKeySuggest",
                &[("key", key), ("suggestion", suggestion)],
            )));
        }
        return Err(AppError::Permission(tr(
            "configTool.readDenied",
            &[("key", key)],
        )));
    }
    let toml_val = toml::Value::try_from(cfg).map_err(|e| {
        AppError::Config(tr(
            "configTool.serializeFailed",
            &[("detail", &e.to_string())],
        ))
    })?;
    match resolve_toml_path(&toml_val, key) {
        Some(v) if allowlist::redact(key) => {
            let origin = v
                .as_str()
                .and_then(|s| reqwest::Url::parse(s).ok())
                .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
                .map(|u| u.origin().ascii_serialization())
                .unwrap_or_else(|| "configured".into());
            Ok(serde_json::Value::String(origin))
        }
        Some(v) => toml_to_json(v).map_err(|e| {
            AppError::Config(tr("configTool.jsonFailed", &[("detail", &e.to_string())]))
        }),
        None => Ok(serde_json::Value::String("not_set".to_string())),
    }
}

pub(crate) fn resolve_toml_path<'a>(val: &'a toml::Value, key: &str) -> Option<&'a toml::Value> {
    let mut cur = val;
    for seg in key.split('.') {
        cur = cur.get(seg)?;
    }
    Some(cur)
}

fn toml_to_json(v: &toml::Value) -> Result<serde_json::Value, String> {
    let s = serde_json::to_value(v).map_err(|e| e.to_string())?;
    Ok(s)
}
