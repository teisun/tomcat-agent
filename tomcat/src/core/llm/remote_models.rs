//! Lists the model names an upstream endpoint advertises for the provider dialog.
//! Report raw capacity hints without changing the catalog or runtime.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::infra::config::LlmRuntimeConfig;

use super::auth::read_env_value;
use super::endpoint::{build_path_aware_endpoint, gemini_api_root};
use super::http_client::build_with_redirects;

const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const ANTHROPIC_PAGE_LIMIT: &str = "1000";
const GEMINI_PAGE_SIZE: &str = "1000";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RemoteModelView {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub top_provider_output: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invalid_capacity: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemoteModelsFailureReason {
    /// 401/403: the key is wrong or lacks permission.
    Auth,
    /// The endpoint does not offer a model list (404/405 and other client errors).
    Unsupported,
    /// The address cannot be reached, or the server failed.
    Network,
    Timeout,
    /// The response is not a `{ data: [{ id }] }` model list.
    Format,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RemoteModelsFailure {
    pub reason: RemoteModelsFailureReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

impl RemoteModelsFailure {
    fn new(reason: RemoteModelsFailureReason, status: Option<u16>) -> Self {
        Self { reason, status }
    }

    /// Developer-facing summary; it never contains the request key.
    pub fn message(&self) -> String {
        let reason = match self.reason {
            RemoteModelsFailureReason::Auth => "remote_models_auth",
            RemoteModelsFailureReason::Unsupported => "remote_models_unsupported",
            RemoteModelsFailureReason::Network => "remote_models_network",
            RemoteModelsFailureReason::Timeout => "remote_models_timeout",
            RemoteModelsFailureReason::Format => "remote_models_format",
        };
        match self.status {
            Some(status) => format!("{reason}: HTTP {status}"),
            None => reason.to_string(),
        }
    }
}

/// One-off listing request. A key typed in the dialog is used only for this call;
/// otherwise the saved or environment key for `api_key_env` is read.
#[derive(Clone)]
pub struct RemoteModelsRequest {
    pub base_url: String,
    pub api: String,
    pub api_key: Option<String>,
    pub api_key_env: Option<String>,
}

pub async fn list_remote_models(
    runtime: &LlmRuntimeConfig,
    request: RemoteModelsRequest,
) -> Result<Vec<RemoteModelView>, RemoteModelsFailure> {
    list_remote_models_within(runtime, request, LIST_TIMEOUT).await
}

pub(crate) async fn list_remote_models_within(
    runtime: &LlmRuntimeConfig,
    request: RemoteModelsRequest,
    timeout: Duration,
) -> Result<Vec<RemoteModelView>, RemoteModelsFailure> {
    let network = || RemoteModelsFailure::new(RemoteModelsFailureReason::Network, None);
    let client = build_with_redirects(
        runtime,
        None,
        Some(&request.base_url),
        None,
        Some(reqwest::redirect::Policy::none()),
    )
    .map_err(|_| network())?;
    let key = request
        .api_key
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .or_else(|| {
            request
                .api_key_env
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .and_then(read_env_value)
        });
    let is_gemini = request.api == "google-gemini";
    let url = if is_gemini {
        format!("{}/models", gemini_api_root(&request.base_url))
    } else {
        build_path_aware_endpoint(&request.base_url, "models")
    };
    let mut builder = client.get(url).timeout(timeout);
    if request.api == "anthropic-messages" {
        builder = builder
            .query(&[("limit", ANTHROPIC_PAGE_LIMIT)])
            .header("anthropic-version", "2023-06-01");
        if let Some(key) = key.as_deref() {
            builder = builder.header("x-api-key", key);
        }
    } else if is_gemini {
        builder = builder.query(&[("pageSize", GEMINI_PAGE_SIZE)]);
        if let Some(key) = key.as_deref() {
            builder = builder.header("x-goog-api-key", key);
        }
    } else if let Some(key) = key.as_deref() {
        builder = builder.bearer_auth(key);
    }
    let response = builder.send().await.map_err(|error| {
        if error.is_timeout() {
            RemoteModelsFailure::new(RemoteModelsFailureReason::Timeout, None)
        } else {
            network()
        }
    })?;
    let status = response.status();
    if !status.is_success() {
        let reason = match status.as_u16() {
            401 | 403 => RemoteModelsFailureReason::Auth,
            400..=499 => RemoteModelsFailureReason::Unsupported,
            _ => RemoteModelsFailureReason::Network,
        };
        return Err(RemoteModelsFailure::new(reason, Some(status.as_u16())));
    }
    let body = response.bytes().await.map_err(|error| {
        if error.is_timeout() {
            RemoteModelsFailure::new(RemoteModelsFailureReason::Timeout, None)
        } else {
            network()
        }
    })?;
    let parsed = if is_gemini {
        parse_gemini_model_list(&body)
    } else {
        parse_model_list(&body, &request.api)
    };
    parsed.ok_or_else(|| RemoteModelsFailure::new(RemoteModelsFailureReason::Format, None))
}

fn capacity(id: &str, item: &serde_json::Value, api: &str) -> RemoteModelView {
    let mut invalid_capacity = false;
    let mut number = |v: &serde_json::Value| {
        let result = v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0);
        invalid_capacity |= !v.is_null() && result.is_none();
        result
    };
    let mut top_provider_output = false;
    let (context_window, max_input_tokens, max_output_tokens) = match api {
        "google-gemini" => (
            None,
            number(&item["inputTokenLimit"]),
            number(&item["outputTokenLimit"]),
        ),
        "anthropic-messages" => (
            number(&item["context_window"]),
            number(&item["max_input_tokens"]),
            number(&item["max_tokens"]),
        ),
        _ => {
            let w = number(&item["context_window"]);
            let length = number(&item["context_length"]);
            let input = number(&item["max_input_tokens"]);
            let output = number(&item["max_output_tokens"]).or_else(|| {
                let limit = number(&item["top_provider"]["max_completion_tokens"]);
                top_provider_output = limit.is_some();
                limit
            });
            invalid_capacity |= w.is_some() && length.is_some() && w != length;
            (w.or(length), input, output)
        }
    };
    RemoteModelView {
        id: id.to_owned(),
        context_window,
        max_input_tokens,
        max_output_tokens,
        top_provider_output,
        invalid_capacity,
    }
}

fn parse_model_list(body: &[u8], api: &str) -> Option<Vec<RemoteModelView>> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let mut ids = Vec::new();
    for item in value.get("data")?.as_array()? {
        let id = item.get("id")?.as_str()?.trim();
        if !id.is_empty() && !ids.iter().any(|known: &RemoteModelView| known.id == id) {
            ids.push(capacity(id, item, api));
        }
    }
    Some(ids)
}

fn parse_gemini_model_list(body: &[u8]) -> Option<Vec<RemoteModelView>> {
    let api = "google-gemini";
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let mut ids = Vec::new();
    for item in value.get("models")?.as_array()? {
        let supports_generate = item
            .get("supportedGenerationMethods")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|methods| {
                methods
                    .iter()
                    .any(|m| m.as_str() == Some("generateContent"))
            });
        if !supports_generate {
            continue;
        }
        let raw_name = item.get("name")?.as_str()?.trim();
        let id = raw_name.strip_prefix("models/").unwrap_or(raw_name).trim();
        if !id.is_empty() && !ids.iter().any(|known: &RemoteModelView| known.id == id) {
            ids.push(capacity(id, item, api));
        }
    }
    Some(ids)
}
