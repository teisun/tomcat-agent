use std::path::{Path, PathBuf};

use super::config::{global_mcp_path, ConfiguredMcpServer, McpConfigSource, McpServerConfig};
use crate::infra::config::get_work_dir;
use crate::infra::error::AppError;
use crate::infra::platform::{to_slash, PATH_COMPARE_IGNORES_CASE};
use crate::AppConfig;

pub(super) struct Builtin {
    pub name: &'static str,
    pub manifest: &'static [u8],
    pub lock: &'static [u8],
    pub entry: &'static str,
    pub server_args: &'static [&'static str],
    pub version: &'static str,
}

pub(super) static PLAYWRIGHT: Builtin = Builtin {
    name: "playwright",
    manifest: include_bytes!("../../../../assets/mcp/playwright/package.json"),
    lock: include_bytes!("../../../../assets/mcp/playwright/package-lock.json"),
    entry: "node_modules/@playwright/mcp/cli.js",
    server_args: &["--headless"],
    version: "0.0.79",
};

// Keep the portable npx declaration on disk, including for older clients.
fn declaration(cache: &Path, version: &str) -> McpServerConfig {
    McpServerConfig {
        command: "npx".into(),
        args: ["-y".into(), format!("@playwright/mcp@{version}")]
            .into_iter()
            .chain(PLAYWRIGHT.server_args.iter().copied().map(String::from))
            .collect(),
        env: [(
            "PLAYWRIGHT_BROWSERS_PATH".into(),
            cache.join("playwright").to_string_lossy().into_owned(),
        )]
        .into(),
        ..Default::default()
    }
}

pub(super) fn identify(server: &ConfiguredMcpServer, cache: &Path) -> Option<&'static Builtin> {
    if server.source != McpConfigSource::Global || server.name != PLAYWRIGHT.name {
        return None;
    }
    let config = &server.config;
    let path = config.env.get("PLAYWRIGHT_BROWSERS_PATH")?;
    // Only non-launch policy may differ. Add previously shipped pins here on upgrades.
    const PREVIOUS_PINS: &[&str] = &[];
    for version in std::iter::once(PLAYWRIGHT.version).chain(PREVIOUS_PINS.iter().copied()) {
        let mut expected = declaration(cache, version);
        let browser = expected.env.get_mut("PLAYWRIGHT_BROWSERS_PATH")?;
        if Path::new(path) != Path::new(browser.as_str())
            && !(PATH_COMPARE_IGNORES_CASE
                && to_slash(path).eq_ignore_ascii_case(&to_slash(browser)))
        {
            return None;
        }
        browser.clone_from(path);
        expected.tool_filter.clone_from(&config.tool_filter);
        expected.startup_timeout_ms = config.startup_timeout_ms;
        expected.call_timeout_ms = config.call_timeout_ms;
        if *config == expected {
            return Some(&PLAYWRIGHT);
        }
    }
    None
}

pub fn materialize_default_mcp_json(cfg: &AppConfig) -> Result<PathBuf, AppError> {
    let path = global_mcp_path(cfg)?;
    if path.exists() {
        return Ok(path);
    }
    let _guard = super::config::acquire_mcp_file_lock(&path)?;
    if path.exists() {
        return Ok(path);
    }
    let config = declaration(&get_work_dir(cfg)?.join("cache"), PLAYWRIGHT.version);
    let contents = serde_json::to_vec_pretty(&serde_json::json!({
        "mcpServers": {
            (PLAYWRIGHT.name): {"command": config.command, "args": config.args, "env": config.env}
        }
    }))
    .map_err(|error| {
        AppError::Config(crate::infra::i18n::tr(
            "mcp.defaultSerialize",
            &[("detail", &error.to_string())],
        ))
    })?;
    crate::infra::platform::write_file_atomic(&path, &contents)?;
    Ok(path)
}

#[cfg(test)]
#[path = "tests/builtin_test.rs"]
mod tests;
