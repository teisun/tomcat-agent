//! Multica's Kiro ACP dialect. One process probes the catalog or runs one task.
//! No model switches, persisted sessions or MCP bootstraps during discovery.
use super::{acp, decode, failed, invalid, Adapter, ServeCommand, UntypedMessage};
use crate::core::llm::{list_model_views_with_prefs, ModelView, ThinkingLevel};
use serde::Deserialize;
use serde_json::{json, Value};

const OPTIONS: &str = "_kiro.dev/commands/options";
const EXECUTE: &str = "_kiro.dev/commands/execute";
const MODEL_UNAVAILABLE: &str = "model_unavailable_check_service_catalog_and_credentials";

/// Multica's four accounting buckets are disjoint. Reasoning is already in output.
pub(super) fn prompt_usage(event: &Value) -> Option<acp::Usage> {
    let turn = crate::core::llm::TurnUsage::deserialize(&event["usage"]["lastTurn"]).ok()?;
    let input = turn
        .input
        .checked_sub(turn.cache_read.unwrap_or_default())?
        .checked_sub(turn.cache_write.unwrap_or_default())?;
    let total = turn.input.checked_add(turn.output)?;
    i64::try_from(total).ok()?;
    Some(
        acp::Usage::new(total, input, turn.output)
            .cached_read_tokens(turn.cache_read)
            .cached_write_tokens(turn.cache_write),
    )
}

pub(in crate::api::acp) enum Connection {
    Discovery { id: String, options: Option<Value> },
    Task { failed: bool },
}

impl Connection {
    pub(super) fn new(client: Option<&str>) -> Self {
        if client == Some("multica-model-discovery") {
            Self::Discovery {
                id: uuid::Uuid::new_v4().to_string(),
                options: None,
            }
        } else {
            Self::Task { failed: false }
        }
    }

    pub(super) fn allow_prompt(&self, adapter: &Adapter, session: &str) -> acp::Result<()> {
        match self {
            Self::Discovery { .. } => Err(invalid("read_only_discovery")),
            Self::Task { failed: true } => Err(failed("session_config_failed")),
            Self::Task { .. } => adapter.check_controller(session),
        }
    }

    pub(super) async fn request(
        &mut self,
        adapter: &Adapter,
        request: UntypedMessage,
    ) -> acp::Result<Value> {
        adapter.ready()?;
        let method = request.method.as_str();
        let params = &request.params;
        match self {
            Self::Discovery { id, options } => match method {
                "session/new" if options.is_none() => {
                    let new: acp::NewSessionRequest = decode(request.params)?;
                    if !new.mcp_servers.is_empty() || !new.additional_directories.is_empty() {
                        return Err(invalid("read_only_discovery"));
                    }
                    let default = adapter.kiro_default_model().await?;
                    let entries = adapter.usable_models();
                    if entries.is_empty() {
                        return Err(failed(MODEL_UNAVAILABLE));
                    }
                    let mut models = Vec::with_capacity(entries.len());
                    let mut choices = Vec::with_capacity(entries.len());
                    for entry in entries {
                        models.push(json!({"modelId":entry.id,"name":entry.id}));
                        let mut levels = entry.supported_reasoning_levels;
                        levels.retain(|v| ThinkingLevel::parse(v).is_some_and(|l| l.as_str() == v));
                        let mut reasoning = json!({"effortLevels":levels});
                        if let Some(selected) = entry
                            .selected_reasoning_level
                            .filter(|v| levels.contains(v))
                        {
                            reasoning["defaultEffort"] = json!(selected);
                        }
                        choices.push(json!({"value":entry.id, "reasoning":reasoning}));
                    }
                    let current = models
                        .iter()
                        .any(|m| m["modelId"] == default)
                        .then_some(default);
                    *options = Some(json!({"options":choices}));
                    Ok(
                        json!({"sessionId":id, "models":{"currentModelId":current.unwrap_or_default(),"availableModels":models}}),
                    )
                }
                OPTIONS if params["sessionId"] == id.as_str() && params["command"] == "model" => {
                    options
                        .clone()
                        .ok_or_else(|| invalid("discovery_not_started"))
                }
                _ => Err(invalid("read_only_discovery")),
            },
            Self::Task { failed: true } => Err(failed("session_config_failed")),
            Self::Task { failed: rejected } => match method {
                "session/new" | "session/load" if adapter.state.active_session_id().is_none() => {
                    let result = adapter.request(request).await;
                    // Bootstrap may have taken control before mode setup or replay failed.
                    *rejected = result.is_err();
                    result
                }
                "session/set_model" | EXECUTE => {
                    // Kiro sends prompt even on effort errors. Fail closed on every
                    // exit (including malformed parameters) until the write succeeds.
                    *rejected = true;
                    let id = params["sessionId"]
                        .as_str()
                        .ok_or_else(|| invalid("sessionId"))?;
                    adapter.check_controller(id)?;
                    let response = if method == "session/set_model" {
                        let model = params["modelId"]
                            .as_str()
                            .ok_or_else(|| invalid("modelId"))?;
                        if !adapter.usable_models().iter().any(|m| m.id == model) {
                            return Err(failed(MODEL_UNAVAILABLE));
                        }
                        adapter.set_model(id, model.to_owned()).await?;
                        json!({})
                    } else {
                        let command = &params["command"];
                        if command["command"] != "effort" {
                            return Err(invalid("unsupported_command"));
                        }
                        let level = command["args"]["level"]
                            .as_str()
                            .filter(|v| *v != "default")
                            .ok_or_else(|| invalid("invalid_thinking_level"))?;
                        adapter.set_effort(id, level).await?;
                        json!({"success":true})
                    };
                    *rejected = false;
                    Ok(response)
                }
                _ => Err(acp::Error::method_not_found()),
            },
        }
    }
}

impl Adapter {
    fn check_controller(&self, id: &str) -> acp::Result<()> {
        if self.state.active_session_id().as_deref() != Some(id)
            || !self
                .state
                .registry
                .get(id)
                .is_some_and(|s| self.state.controls(&s))
        {
            return Err(failed("not_session_controller"));
        }
        Ok(())
    }

    // A native GetState also orders the load response after the last replay frame.
    pub(super) async fn kiro_session(&self, session: &str) -> acp::Result<Value> {
        self.check_controller(session)?;
        let state = self
            .call(|id| ServeCommand::GetState {
                id: Some(id),
                session_id: Some(session.into()),
            })
            .await?
            .payload
            .unwrap_or_default();
        let current = state["model"]
            .as_str()
            .ok_or_else(|| failed("missing_session_model"))?;
        Ok(json!({"sessionId":session,"models":{"currentModelId":current}}))
    }

    fn usable_models(&self) -> Vec<ModelView> {
        let mut views = list_model_views_with_prefs(
            &self.state.shared_model_catalog.snapshot(),
            &self.state.shared_model_prefs,
        );
        views.retain(|view| view.key_present);
        views
    }

    async fn kiro_default_model(&self) -> acp::Result<String> {
        let state = self.state.clone();
        tokio::task::spawn_blocking(move || {
            crate::infra::config::load_model_selection_config(&state.config_path, &state.cfg)
                .map(|cfg| cfg.llm.default_model.trim().to_owned())
                .map_err(|_| failed("model_catalog_unavailable"))
        })
        .await
        .map_err(|_| failed("model_catalog_unavailable"))?
    }
}
