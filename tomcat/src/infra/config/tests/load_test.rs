//! # `load_config` 路径
//!
//! 三个等价类：
//!
//! - 不传 path → 走默认 / 环境变量回退路径，断言不报错。
//! - 传入临时 `[log] level = "debug"` toml 文件 → 解析后通过 `validate_config`。
//! - 传入仓库根的 `tomcat.config.toml.example`（若存在）→ 反序列化 + 校验都成功，
//!   防止 example 与代码失去同步。

use super::super::*;
use crate::infra::config::load::removed_ask_question_timeout_sources;
use serial_test::serial;
use std::io::Write;

#[test]
fn role_effort_reload_keeps_startup_concurrency() {
    use crate::core::llm::ThinkingLevel;
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("roles.toml");
    let base = AppConfig::default();
    assert_eq!(base.llm.max_concurrent_requests, 16);
    let old: AppConfig = toml::from_str("[llm]\nretry_count=7").unwrap();
    assert_eq!(old.llm.max_concurrent_requests, 16);
    assert_eq!(old.llm.title_thinking_level, None);
    assert_eq!(old.context.compaction_thinking_level, None);
    std::fs::write(&file,"[llm]\nmax_concurrent_requests=4\ntitle_thinking_level='low'\n[context]\ncompaction_thinking_level='high'").unwrap();
    let selected = load_model_selection_config(&file, &base).unwrap();
    assert_eq!(selected.llm.max_concurrent_requests, 16);
    assert_eq!(selected.llm.title_thinking_level, Some(ThinkingLevel::Low));
    assert_eq!(
        selected.context.compaction_thinking_level,
        Some(ThinkingLevel::High)
    );
}

#[test]
fn current_model_selection_reads_latest_values_without_mutating_environment_or_runtime_policy() {
    // Startup config reads in other tests sanitize process-wide sensitive variables.
    // A separate process tests the no-mutation contract without racing those readers.
    const CHILD: &str = "TOMCAT_TEST_MODEL_SELECTION_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let home = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "infra::config::tests::load_test::current_model_selection_reads_latest_values_without_mutating_environment_or_runtime_policy"])
            .env_clear()
            .env("HOME", home.path())
            .env(CHILD, "1");
        // Without TMP, Windows resolves the temporary directory to the unwritable C:\Windows.
        #[cfg(windows)]
        child.env("TMP", std::env::temp_dir());
        let output = child.output().unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[llm]\ndefault_model='disk-model'\nvision_model='vision'\n[context]\ncompaction_model='summary'\n[storage]\nwork_dir='/do-not-adopt'\n").unwrap();
    let base = AppConfig::default();
    let old_model = std::env::var_os("TOMCAT__LLM__DEFAULT_MODEL");
    let old_sensitive = std::env::var_os("TOMCAT__SECURITY__ENABLE_AUDIT_LOG");
    std::env::set_var("TOMCAT__LLM__DEFAULT_MODEL", "env-model");
    std::env::set_var("TOMCAT__SECURITY__ENABLE_AUDIT_LOG", "false");
    let result = load_model_selection_config(&path, &base);
    let retained = std::env::var("TOMCAT__SECURITY__ENABLE_AUDIT_LOG");
    for (name, previous) in [
        ("TOMCAT__LLM__DEFAULT_MODEL", old_model),
        ("TOMCAT__SECURITY__ENABLE_AUDIT_LOG", old_sensitive),
    ] {
        match previous {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }
    let current = result.unwrap();
    assert_eq!(current.llm.default_model, "env-model");
    assert_eq!(current.llm.vision_model.as_deref(), Some("vision"));
    assert_eq!(current.context.compaction_model, "summary");
    assert_eq!(current.storage.work_dir, base.storage.work_dir);
    assert_eq!(
        current.security.enable_audit_log,
        base.security.enable_audit_log
    );
    assert_eq!(retained.unwrap(), "false");
}

#[test]
#[serial(env_lock)]
fn mcp_example_defaults_and_explicit_sixty_second_start_are_loadable() {
    let example = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tomcat.config.toml.example"),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tomcat.config.toml");
    std::fs::write(&path, &example).unwrap();
    let defaults = load_config(Some(&path)).unwrap();
    assert_eq!(defaults.llm.max_concurrent_requests, 16);
    assert_eq!(defaults.connector.mcp.startup_timeout_ms, 30_000);
    assert_eq!(defaults.connector.mcp.call_timeout_ms, 120_000);
    assert_eq!(defaults.connector.mcp.max_concurrent_calls, 16);

    let slower = example.replace("startup_timeout_ms = 30000", "startup_timeout_ms = 60000");
    assert_ne!(slower, example);
    std::fs::write(&path, slower).unwrap();
    let overridden = load_config(Some(&path)).unwrap();
    assert_eq!(overridden.connector.mcp.startup_timeout_ms, 60_000);
}

#[test]
#[serial(env_lock)]
fn mcp_runtime_env_overrides_toml() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "[connector.mcp]\nstartup_timeout_ms = 41000\ncall_timeout_ms = 91000\n",
    )
    .unwrap();
    let configured = load_config(Some(&path)).unwrap();
    assert_eq!(configured.connector.mcp.startup_timeout_ms, 41_000);
    assert_eq!(configured.connector.mcp.call_timeout_ms, 91_000);
    assert_eq!(configured.connector.mcp.max_concurrent_calls, 16);
    unsafe { std::env::set_var("TOMCAT__CONNECTOR__MCP__MAX_CONCURRENT_CALLS", "3") };
    let overridden = load_config(Some(&path));
    unsafe { std::env::remove_var("TOMCAT__CONNECTOR__MCP__MAX_CONCURRENT_CALLS") };
    assert_eq!(overridden.unwrap().connector.mcp.max_concurrent_calls, 3);
}

#[test]
#[serial(env_lock)]
fn removed_ask_question_timeout_sources_are_reported_but_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "[ask_question]\ntimeout_ms = 1\n[log]\nlevel = \"info\"\n",
    )
    .unwrap();
    unsafe {
        std::env::set_var("TOMCAT_ASK_QUESTION_TIMEOUT_MS", "1");
        std::env::set_var("TOMCAT__ASK_QUESTION__TIMEOUT_MS", "1");
    }
    let sources = removed_ask_question_timeout_sources(Some(&path));
    let cfg = load_config(Some(&path)).expect("removed timeout keys must not reject config");
    unsafe {
        std::env::remove_var("TOMCAT_ASK_QUESTION_TIMEOUT_MS");
        std::env::remove_var("TOMCAT__ASK_QUESTION__TIMEOUT_MS");
    }
    assert_eq!(
        sources,
        vec![
            "ask_question.timeout_ms",
            "TOMCAT_ASK_QUESTION_TIMEOUT_MS",
            "TOMCAT__ASK_QUESTION__TIMEOUT_MS",
        ]
    );
    assert_eq!(cfg.log.level, "info");
}

#[test]
fn load_config_none_path_returns_default_or_env() {
    let r = load_config(None);
    assert!(r.is_ok());
}

#[test]
fn load_config_from_existing_file() {
    let dir = std::env::temp_dir().join("tomcat_config_test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    let mut f = std::fs::File::create(&path).unwrap();
    f.write_all(b"[log]\nlevel = \"debug\"\n").unwrap();
    drop(f);
    let r = load_config(Some(path.as_path()));
    assert!(r.is_ok());
    let cfg = r.unwrap();
    assert!(validate_config(&cfg).is_ok());
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn load_config_accepts_preflight_section() {
    let dir = std::env::temp_dir().join("tomcat_preflight_config_test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        "[preflight]\nauto_install_search_tools = false\nauto_install_git = false\nshow_search_tools_ui = true\nshow_git_ui = true\n[log]\nlevel = \"info\"\n",
    )
    .unwrap();
    let cfg = load_config(Some(path.as_path())).unwrap();
    assert!(!cfg.preflight.auto_install_search_tools);
    assert!(!cfg.preflight.auto_install_git);
    assert!(cfg.preflight.show_search_tools_ui);
    assert!(cfg.preflight.show_git_ui);
    assert!(validate_config(&cfg).is_ok());
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
#[serial(env_lock)]
fn load_config_defaults_and_env_overrides_project_resource_dir() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "[workspace]\nproject_resource_dir = \".team-agents\"\n",
    )
    .unwrap();

    let configured = load_config(Some(&path)).unwrap();
    assert_eq!(configured.workspace.project_resource_dir, ".team-agents");

    unsafe { std::env::set_var("TOMCAT__WORKSPACE__PROJECT_RESOURCE_DIR", "tools/agents") };
    let overridden = load_config(Some(&path)).unwrap();
    unsafe { std::env::remove_var("TOMCAT__WORKSPACE__PROJECT_RESOURCE_DIR") };
    assert_eq!(overridden.workspace.project_resource_dir, "tools/agents");

    assert_eq!(
        AppConfig::default().workspace.project_resource_dir,
        ".agents"
    );
}

#[test]
#[serial(env_lock)]
fn load_config_ignores_unsupported_keys_and_reports_paths() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let text = r#"
[llm]
default_model = "gpt-5.4"
provider = "old-provider"
api_base = "https://example.test"
api_key_env = "OLD_API_KEY"
[primitive]
path_whitelist = []
bash_whitelist = []
auto_confirm_whitelist = []
path_rules = [{ path = "/fixture-private", mode = "deny" }]
[tools.bash]
foreground_wait_ms = 9000
timeout_ms = 1
future_option = true
[future]
setting = { nested = true }
"#;
    std::fs::write(&path, text).unwrap();
    let cfg = load_config(Some(&path)).unwrap();
    assert_eq!(cfg.llm.default_model, "gpt-5.4");
    assert_eq!(cfg.tools.bash.foreground_wait_ms, 9000);
    assert_eq!(cfg.primitive.path_rules.len(), 1);
    assert_eq!(cfg.primitive.path_rules[0].path, "/fixture-private");
    assert_eq!(
        cfg.primitive.path_rules[0].mode,
        crate::core::permission::PathRuleMode::Deny
    );
    let (_, ignored) = super::super::load::merge_config_sources(Some(&path)).unwrap();
    assert_eq!(
        ignored,
        [
            "future",
            "llm.api_base",
            "llm.api_key_env",
            "llm.provider",
            "primitive.auto_confirm_whitelist",
            "primitive.bash_whitelist",
            "primitive.path_whitelist",
            "tools.bash.future_option",
            "tools.bash.timeout_ms"
        ]
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        text,
        "loading never rewrites old configuration"
    );
}

#[test]
fn load_config_from_example_file() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let example_path = manifest_dir.join("tomcat.config.toml.example");
    if !example_path.exists() {
        return;
    }
    let content = std::fs::read_to_string(&example_path).unwrap();
    let dir = std::env::temp_dir().join("tomcat_example_config_test");
    std::fs::create_dir_all(&dir).unwrap();
    let temp_toml = dir.join("config.toml");
    std::fs::write(&temp_toml, &content).unwrap();
    let r = load_config(Some(temp_toml.as_path()));
    let _ = std::fs::remove_file(&temp_toml);
    let _ = std::fs::remove_dir(&dir);
    let cfg = r.unwrap_or_else(|e| {
        panic!(
            "tomcat.config.toml.example 内容应可被 load_config 反序列化: {}",
            e
        )
    });
    assert!(validate_config(&cfg).is_ok());
}

#[test]
#[serial(env_lock)]
fn load_config_env_overrides_llm_files_expires_after_seconds() {
    let dir = std::env::temp_dir().join("tomcat_files_env_override_test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(&path, "[llm]\ndefault_model = \"gpt-5.4\"\n").unwrap();
    // SAFETY: 用例串行执行；仅在本测试作用域内临时覆盖环境变量。
    unsafe { std::env::set_var("TOMCAT__LLM__FILES__EXPIRES_AFTER_SECONDS", "7200") };
    let cfg = load_config(Some(path.as_path())).unwrap();
    assert_eq!(cfg.llm.files.expires_after_seconds, 7200);
    // SAFETY: 清理测试环境变量，避免污染后续用例。
    unsafe { std::env::remove_var("TOMCAT__LLM__FILES__EXPIRES_AFTER_SECONDS") };
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
#[serial(env_lock)]
fn unsupported_environment_keys_are_ignored_and_reported() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[tools.bash]\nforeground_wait_ms=10000\n").unwrap();
    let names = ["TOMCAT__LLM__PROVIDER", "TOMCAT__TOOLS__BASH__TIMEOUT_MS"];
    let previous = names.map(std::env::var_os);
    std::env::set_var(names[0], "old-provider");
    std::env::set_var(names[1], "1");
    let merged = super::super::load::merge_config_sources(Some(&path));
    for (name, value) in names.into_iter().zip(previous) {
        match value {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }
    let (config, ignored) = merged.unwrap();
    assert_eq!(config.tools.bash.foreground_wait_ms, 10000);
    assert_eq!(ignored, ["llm.provider", "tools.bash.timeout_ms"]);
}

#[test]
#[serial(env_lock)]
fn known_config_values_still_require_valid_types_and_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    for value in ["'not-a-number'", "7", "17000"] {
        std::fs::write(&path, format!("[tools.bash]\nforeground_wait_ms={value}\n")).unwrap();
        assert!(
            load_config(Some(&path)).is_err(),
            "invalid known value: {value}"
        );
    }
}

#[test]
fn load_config_toml_overrides_scene_models() {
    let dir = std::env::temp_dir().join("tomcat_scene_model_override_test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        "[llm]\nvision_model = \"gpt-5.4\"\ntitle_model = \"gpt-5.2\"\n",
    )
    .unwrap();

    let cfg = load_config(Some(path.as_path())).unwrap();
    assert_eq!(cfg.llm.vision_model.as_deref(), Some("gpt-5.4"));
    assert_eq!(cfg.llm.title_model.as_deref(), Some("gpt-5.2"));

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn llm_table_without_title_model_keeps_the_default_utility_model() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[llm]\ndefault_model = \"deepseek-v4-pro\"\n").unwrap();

    let cfg = load_config(Some(path.as_path())).unwrap();
    assert_eq!(cfg.llm.default_model, "deepseek-v4-pro");
    assert_eq!(cfg.llm.title_model.as_deref(), Some(DEFAULT_TITLE_MODEL));
    assert_eq!(cfg.context.compaction_model, "");
}

#[test]
fn resolve_model_thinking_path_uses_work_dir_root() {
    let temp = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig::default();
    cfg.storage.work_dir = Some(temp.path().to_string_lossy().to_string());

    let path = resolve_model_thinking_path(&cfg).unwrap();

    assert_eq!(
        crate::infra::platform::canonicalize(path.parent().expect("parent path")).unwrap(),
        crate::infra::platform::canonicalize(temp.path()).unwrap()
    );
    assert_eq!(
        path.file_name().and_then(|name| name.to_str()),
        Some("model-thinking.json")
    );
    assert!(
        !path.starts_with(
            temp.path()
                .join("agents")
                .join(&cfg.agent.id)
                .join("sessions")
        ),
        "model thinking store must not live under sessions/: {}",
        path.display()
    );
}
