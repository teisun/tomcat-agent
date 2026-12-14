use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

use crate::infra::error::AppError;

pub const DEFAULT_MCP_STARTUP_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_MCP_CALL_TIMEOUT_MS: u64 = 120_000;
pub const DEFAULT_MCP_MAX_CONCURRENT_CALLS: usize = 16;

/// Process defaults. Each source can override its two timeouts independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct McpRuntimeConfig {
    pub startup_timeout_ms: u64,
    pub call_timeout_ms: u64,
    pub max_concurrent_calls: usize,
}

impl Default for McpRuntimeConfig {
    fn default() -> Self {
        Self {
            startup_timeout_ms: DEFAULT_MCP_STARTUP_TIMEOUT_MS,
            call_timeout_ms: DEFAULT_MCP_CALL_TIMEOUT_MS,
            max_concurrent_calls: DEFAULT_MCP_MAX_CONCURRENT_CALLS,
        }
    }
}

impl McpRuntimeConfig {
    pub(crate) fn validate_timeout(field: &str, millis: u64) -> Result<(), AppError> {
        let duration = Duration::from_millis(millis);
        // Keep nanoseconds representable even on platforms with larger Instants.
        if millis == 0
            || duration.as_nanos() > i64::MAX as u128
            || Instant::now().checked_add(duration).is_none()
        {
            return Err(AppError::Config(crate::infra::i18n::tr(
                "config.mcpTimeout",
                &[("field", field), ("value", &millis.to_string())],
            )));
        }
        Ok(())
    }

    /// Used both for layered TOML/env loading and directly constructed configs.
    pub fn validate(&self) -> Result<(), AppError> {
        Self::validate_timeout("connector.mcp.startup_timeout_ms", self.startup_timeout_ms)?;
        Self::validate_timeout("connector.mcp.call_timeout_ms", self.call_timeout_ms)?;
        if !(1..=64).contains(&self.max_concurrent_calls) {
            return Err(AppError::Config(crate::infra::i18n::tr(
                "config.mcpConcurrency",
                &[("value", &self.max_concurrent_calls.to_string())],
            )));
        }
        Ok(())
    }
}

/// External connector subsystem. It starts no process until an MCP server is
/// configured; the switch remains available for one-step global disablement.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorConfig {
    pub enabled: bool,
    pub disabled: Vec<String>,
    pub mcp: McpRuntimeConfig,
}

impl Default for ConnectorConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled: Vec::new(),
            mcp: McpRuntimeConfig::default(),
        }
    }
}
