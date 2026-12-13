//! Role settings are read at dispatch time. Presence of the reviewer table, even
//! when empty, records the transition away from the legacy shared reviewer key.
use super::AppConfig;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    Explorer,
    Worker,
    PlanReviewer,
}
impl ModelRole {
    pub fn key(self) -> &'static str {
        match self {
            Self::Explorer => "explorer",
            Self::Worker => "worker",
            Self::PlanReviewer => "plan_reviewer",
        }
    }
    pub fn env_override(self) -> Option<String> {
        if self != Self::PlanReviewer || super::saved_configuration_only() {
            return None;
        }
        std::env::var("TOMCAT_REVIEWER_MODEL")
            .ok()
            .filter(|v| !v.trim().is_empty())
    }
    pub fn thinking_level(self, cfg: &AppConfig) -> Option<crate::core::llm::ThinkingLevel> {
        match self {
            Self::Explorer => cfg.subagents.explorer.as_ref()?.thinking_level,
            Self::PlanReviewer => cfg.subagents.plan_reviewer.as_ref()?.thinking_level,
            Self::Worker => cfg.subagents.worker.thinking_level,
        }
    }
    pub fn selected(self, cfg: &AppConfig) -> Option<String> {
        self.env_override()
            .or_else(|| match self {
                Self::Explorer => cfg
                    .subagents
                    .explorer
                    .as_ref()
                    .and_then(|r| r.model.clone()),
                Self::Worker => cfg.subagents.worker.model.clone(),
                Self::PlanReviewer => match &cfg.subagents.plan_reviewer {
                    Some(r) => r.model.clone(),
                    None => cfg.reviewer.model_override.clone(),
                },
            })
            .filter(|v| !v.trim().is_empty())
    }
}
#[derive(Default, Debug, Clone, Deserialize, Serialize)]
pub struct SubagentConfig {
    pub explorer: Option<RoleConfig>,
    #[serde(default)]
    pub worker: WorkerConfig,
    pub plan_reviewer: Option<RoleConfig>,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct WorkerConfig {
    pub model: Option<String>,
    pub thinking_level: Option<crate::core::llm::ThinkingLevel>,
    pub max_per_session: NonZeroU32,
    pub max_total: NonZeroU32,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            model: None,
            thinking_level: None,
            max_per_session: NonZeroU32::new(16).unwrap(),
            max_total: NonZeroU32::new(80).unwrap(),
        }
    }
}

#[derive(Default, Debug, Clone, Deserialize, Serialize)]
pub struct RoleConfig {
    pub model: Option<String>,
    pub thinking_level: Option<crate::core::llm::ThinkingLevel>,
}
