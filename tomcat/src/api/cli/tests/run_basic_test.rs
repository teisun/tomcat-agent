//! # 简单子命令运行路径
//!
//! 覆盖 `init` / `doctor` / `config get|set|edit` / `audit list/show/export` /
//! `plugin list`（启用审计与默认配置场景）等 happy-path：用例核心断言只是
//! 「不返回错误」，因为这些子命令多为本地副作用（创建目录、读写
//! sessions.json、写日志），用集成测试覆盖更细的字段。

use super::super::*;
use super::mocks::{test_config, with_temp_home, with_tomcat_config_in_home};
use crate::infra::i18n::{tr_in, Locale};
use serial_test::serial;
use std::collections::BTreeMap;

struct EnvVarGuard {
    saved: Vec<(String, Option<String>)>,
}

impl EnvVarGuard {
    fn set_many(entries: &[(&str, Option<&str>)]) -> Self {
        let mut saved = Vec::new();
        for (key, value) in entries {
            saved.push(((*key).to_string(), std::env::var(key).ok()));
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
        Self { saved }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        for (key, value) in self.saved.drain(..) {
            match value {
                Some(value) => std::env::set_var(&key, value),
                None => std::env::remove_var(&key),
            }
        }
    }
}

#[test]
#[serial(env_lock)]
fn run_init_returns_ok() {
    with_temp_home(|| {
        let r = run_init();
        assert!(r.is_ok());
    });
}

#[test]
#[serial(env_lock)]
fn run_init_writes_default_model_without_legacy_llm_connection_fields() {
    with_temp_home(|| {
        let _env = EnvVarGuard::set_many(&[("TOMCAT__LOG__LEVEL", Some("debug"))]);
        run_init().expect("init should succeed");

        let config_path = normalize_path(DEFAULT_CONFIG_PATH).expect("config path");
        let config_text = std::fs::read_to_string(&config_path).expect("config text");
        assert!(
            !config_text.contains("provider = "),
            "generated config should not persist legacy llm.provider, got:\n{config_text}"
        );
        let saved = config_text.parse::<toml::Table>().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved["llm"].as_table().unwrap().len(), 1);
        let written: AppConfig = toml::from_str(&config_text).expect("parse generated config");
        assert_eq!(written.serve.max_sessions, 64);
        assert_eq!(written.llm.max_concurrent_requests, 16);
        assert!(!config_text.contains("title_thinking_level"));
        assert!(!config_text.contains("compaction_thinking_level"));
        assert!(
            !written.llm.default_model.is_empty(),
            "init records the chosen default model"
        );
        assert_eq!(
            written.context.compaction_model, "",
            "init must not pin compaction to the chosen default, got:\n{config_text}"
        );
    });
}

#[test]
#[serial(env_lock)]
fn run_init_keeps_saved_choices_and_ignores_temporary_overrides() {
    with_temp_home(|| {
        let path = normalize_path(DEFAULT_CONFIG_PATH).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = "# local settings\n[serve]\nmax_sessions=16\n[log]\nlevel='info'\n[llm]\ndefault_model='deepseek-v4-pro'\n";
        std::fs::write(&path, original).unwrap();
        let _env = EnvVarGuard::set_many(&[
            ("TOMCAT__LOG__LEVEL", Some("debug")),
            ("TOMCAT__LLM__DEFAULT_MODEL", Some("gpt-5.6")),
        ]);
        run_init().unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
    });
}

#[test]
#[serial(env_lock)]
fn config_set_on_minimal_file_creates_only_known_keys_and_rejects_bad_input() {
    with_temp_home(|| {
        let path = normalize_path(DEFAULT_CONFIG_PATH).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "[llm]\ndefault_model='gpt-5.4'\n").unwrap();
        let set = |key: &str, value: &str| {
            run_config(
                ConfigSub::Set {
                    key: key.into(),
                    value: value.into(),
                },
                &AppConfig::default(),
            )
        };
        set("log.level", "debug").unwrap();
        set("serve.max_sessions", "32").unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let saved = before.parse::<toml::Table>().unwrap();
        assert_eq!(saved.len(), 3);
        assert_eq!(saved["serve"].as_table().unwrap().len(), 1);
        let cfg: AppConfig = toml::from_str(&before).unwrap();
        assert_eq!(cfg.log.level, "debug");
        assert_eq!(cfg.serve.max_sessions, 32);
        for (key, value) in [
            ("serve.max_sesions", "32"),
            ("serve.max_sessions", "bad"),
            ("llm.proxy", "unset"),
        ] {
            assert!(set(key, value).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        }
    });
}

#[test]
#[serial(env_lock)]
fn run_init_migrates_only_old_concurrency_default() {
    with_temp_home(|| {
        let path = normalize_path(DEFAULT_CONFIG_PATH).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for (value, expected) in [(4, 16), (8, 8), (0, 0)] {
            let data = format!("[llm]\nmax_concurrent_requests={value}\n");
            std::fs::write(&path, &data).unwrap();
            assert_eq!(
                crate::load_config(Some(&path))
                    .unwrap()
                    .llm
                    .max_concurrent_requests,
                value
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), data);
            run_init().unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(text.contains("max_concurrent_requests"), value != 4);
            let cfg: AppConfig = toml::from_str(&text).unwrap();
            assert_eq!(cfg.llm.max_concurrent_requests, expected);
        }
    });
}

#[test]
#[serial(env_lock)]
fn run_init_migrates_legacy_llm_connection_fields_in_existing_config() {
    with_temp_home(|| {
        let config_path = normalize_path(DEFAULT_CONFIG_PATH).expect("config path");
        if let Some(parent) = config_path.parent() {
            std::fs::create_dir_all(parent).expect("create config parent");
        }
        std::fs::write(
            &config_path,
            "[llm]\nprovider = 'openai-responses'\napi_base='legacy'\napi_key_env='OLD_KEY'\ndefault_model = 'gpt-5.4'\n",
        )
        .expect("write legacy config");

        run_init().expect("init should migrate legacy llm connection fields");
        let config_text = std::fs::read_to_string(&config_path).expect("config text");
        assert!(
            !["provider", "api_base", "api_key_env"]
                .iter()
                .any(|key| config_text.contains(key)),
            "init should drop legacy connection fields, got:\n{config_text}"
        );
        let models_path = crate::core::llm::ModelCatalog::default_user_path(&AppConfig::default())
            .expect("models path");
        let models_text = std::fs::read_to_string(models_path).expect("models.toml text");
        assert!(models_text.contains("id = \"gpt-5.6\""));
    });
}

#[test]
#[serial(env_lock)]
fn run_init_installs_builtin_web_search_backends_plugin() {
    with_temp_home(|| {
        run_init().expect("init should succeed");

        let plugins_dir = crate::resolve_plugins_dir(&AppConfig::default()).expect("plugins dir");
        let plugin_dir = plugins_dir.join("web-search-backends");
        assert!(plugin_dir.join("plugin.json").exists());
        assert!(plugin_dir.join("main.js").exists());
        assert!(plugin_dir.join("README.md").exists());
    });
}

#[test]
#[serial(env_lock)]
fn run_init_resets_sessions_store_to_new_shape() {
    with_temp_home(|| {
        let sessions_dir =
            crate::resolve_sessions_dir(&AppConfig::default()).expect("sessions dir");
        std::fs::create_dir_all(&sessions_dir).expect("create sessions dir");
        std::fs::write(
            sessions_dir.join("sessions.json"),
            r#"{
  "agent:main:main": {
    "sessionId": "legacy_1",
    "updatedAt": 42
  }
}"#,
        )
        .expect("seed legacy store");

        run_init().expect("init should succeed");

        let store_text =
            std::fs::read_to_string(sessions_dir.join("sessions.json")).expect("store text");
        let store: crate::SessionStore =
            serde_json::from_str(&store_text).expect("new session store shape");
        assert!(
            store.is_empty(),
            "init should overwrite sessions.json with new shape"
        );
    });
}

#[test]
#[serial(env_lock)]
fn run_init_keeps_existing_sessions_store() {
    with_temp_home(|| {
        let sessions_dir =
            crate::resolve_sessions_dir(&AppConfig::default()).expect("sessions dir");
        std::fs::create_dir_all(&sessions_dir).expect("create sessions dir");
        std::fs::write(
            sessions_dir.join("sessions.json"),
            r#"{
  "sessions": {
    "1781192456203_deadbeefcafebabe": {
      "sessionKey": "agent:main:proj:10c22afba719d09d",
      "sessionId": "1781192456203_deadbeefcafebabe",
      "updatedAt": 1781192660216,
      "sessionFile": "/tmp/1781192456203_deadbeefcafebabe.jsonl",
      "cwd": "/Users/demo/.tomcat/temp/project7"
    }
  },
  "current": {
    "agent:main:proj:10c22afba719d09d": "1781192456203_deadbeefcafebabe"
  }
}"#,
        )
        .expect("seed valid store");

        run_init().expect("init should succeed");

        let store_text =
            std::fs::read_to_string(sessions_dir.join("sessions.json")).expect("store text");
        let store: crate::SessionStore =
            serde_json::from_str(&store_text).expect("existing store should remain valid");
        assert_eq!(store.len(), 1, "init should preserve existing sessions");
        assert_eq!(
            store
                .current
                .get("agent:main:proj:10c22afba719d09d")
                .map(String::as_str),
            Some("1781192456203_deadbeefcafebabe")
        );
        assert_eq!(
            store
                .sessions
                .get("1781192456203_deadbeefcafebabe")
                .and_then(|entry| entry.cwd.as_deref()),
            Some("/Users/demo/.tomcat/temp/project7")
        );
    });
}

#[test]
#[serial(env_lock)]
fn install_tomcat_command_skips_when_exe_is_already_in_local_bin() {
    let dir = tempfile::tempdir().unwrap();
    let local_bin = dir.path().join(".local").join("bin");
    let exe = local_bin.join(if cfg!(windows) {
        "tomcat.exe"
    } else {
        "tomcat"
    });
    std::fs::create_dir_all(&local_bin).unwrap();
    std::fs::write(&exe, b"release-binary").unwrap();

    let installed = install_tomcat_command(&exe, &local_bin).expect("skip self-referential");
    assert!(
        installed.is_none(),
        "already canonical install should be skipped"
    );
    assert_eq!(std::fs::read(&exe).unwrap(), b"release-binary");
}

#[test]
#[serial(env_lock)]
fn install_tomcat_command_skips_target_deps_artifact() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir
        .path()
        .join("target")
        .join("debug")
        .join("deps")
        .join("tomcat-hash");
    let local_bin = dir.path().join(".local").join("bin");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, b"deps-binary").unwrap();

    let installed = install_tomcat_command(&exe, &local_bin).expect("skip deps binary");
    assert!(installed.is_none(), "deps artifacts must not be linked");
    assert!(
        !local_bin.exists() || std::fs::read_dir(&local_bin).unwrap().next().is_none(),
        "deps skip should not create a populated local bin directory"
    );
}

#[test]
fn manual_path_lines_render_a_shell_command_after_the_reason() {
    let step = crate::infra::platform::ManualPathStep::RunInShell(
        "export PATH=\"$HOME/.local/bin:$PATH\"".to_string(),
    );
    assert_eq!(
        manual_path_lines(&step, false),
        vec![
            tr_in(Locale::En, "cli.init.pathManual", &[]),
            "    export PATH=\"$HOME/.local/bin:$PATH\"".to_string(),
        ]
    );
    assert_eq!(
        manual_path_lines(&step, true)[0],
        tr_in(Locale::En, "cli.init.homeMissing", &[])
    );
}

#[test]
fn manual_path_lines_render_the_windows_settings_step_with_the_dir() {
    let dir = std::path::PathBuf::from(r"C:\Users\Tom\.local\bin");
    let step = crate::infra::platform::ManualPathStep::AddUserPathEntry(dir.clone());
    let expected = vec![tr_in(
        Locale::En,
        "cli.init.pathManualWindows",
        &[("dir", &dir.display().to_string())],
    )];
    assert_eq!(manual_path_lines(&step, false), expected);
    assert_eq!(manual_path_lines(&step, true), expected);
}

#[test]
fn run_doctor_returns_ok() {
    let r = run_doctor();
    assert!(r.is_ok());
}

#[test]
fn run_plugin_list_returns_ok() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = test_config(dir.path());
    crate::ensure_work_dir_structure(&cfg).unwrap();
    let r = run_plugin(PluginSub::List, &cfg);
    assert!(r.is_ok());
}

#[test]
fn run_audit_list_returns_ok() {
    let cfg = AppConfig::default();
    let r = run_audit(AuditSub::List { limit: None }, &cfg);
    assert!(r.is_ok());
}

#[test]
fn run_config_get_with_key_returns_ok() {
    let cfg = AppConfig::default();
    let r = run_config(
        ConfigSub::Get {
            key: Some("log.level".to_string()),
        },
        &cfg,
    );
    assert!(r.is_ok());
}

#[test]
fn run_config_get_without_key_returns_ok() {
    let cfg = AppConfig::default();
    let r = run_config(ConfigSub::Get { key: None }, &cfg);
    assert!(r.is_ok());
}

#[test]
fn run_config_set_returns_ok() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = test_config(dir.path());
    with_tomcat_config_in_home(dir.path(), || {
        let r = run_config(
            ConfigSub::Set {
                key: "log.level".to_string(),
                value: "debug".to_string(),
            },
            &cfg,
        );
        assert!(r.is_ok());

        let config_path = normalize_path(DEFAULT_CONFIG_PATH).expect("config path");
        let config_text = std::fs::read_to_string(&config_path).expect("config text");
        assert!(
            config_text.contains("level = \"debug\""),
            "config set should update temp HOME config only, got:\n{config_text}"
        );
    });
}

#[test]
#[serial(env_lock)]
fn run_config_edit_returns_ok() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = test_config(dir.path());
    with_tomcat_config_in_home(dir.path(), || {
        let old_editor = std::env::var("EDITOR").ok();
        if cfg!(unix) {
            std::env::set_var("EDITOR", "true");
        } else {
            std::env::set_var("EDITOR", "cmd /c exit 0");
        }

        let r = run_config(ConfigSub::Edit, &cfg);

        match old_editor {
            Some(v) => std::env::set_var("EDITOR", v),
            None => std::env::remove_var("EDITOR"),
        }
        assert!(r.is_ok());
    });
}

#[test]
fn run_doctor_is_always_ok() {
    let r = run_doctor();
    assert!(r.is_ok());
}

#[test]
fn doctor_plugin_runtime_lines_report_success_exactly() {
    let lines = crate::api::cli::init::doctor_plugin_runtime_lines(Ok(()));
    assert_eq!(
        lines,
        vec![tr_in(Locale::En, "cli.doctor.quickJsReady", &[])]
    );
}

#[test]
fn doctor_plugin_runtime_lines_report_failure_and_hint() {
    let lines = crate::api::cli::init::doctor_plugin_runtime_lines(Err(AppError::Plugin(
        "boom".to_string(),
    )));
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        tr_in(
            Locale::En,
            "cli.doctor.quickJsFailed",
            &[(
                "detail",
                &format!("{}: boom", tr_in(Locale::En, "error.prefix.plugin", &[]))
            )]
        )
    );
    assert!(
        lines[1].contains(&tr_in(Locale::En, "cli.doctor.quickJsHint", &[])),
        "failure hint should guide the user toward recovery: {}",
        lines[1]
    );
}

#[test]
#[serial(env_lock)]
fn doctor_proxy_lines_reports_env_proxy_without_llm_override() {
    let _env = EnvVarGuard::set_many(&[
        ("HTTPS_PROXY", Some("http://127.0.0.1:7890")),
        ("HTTP_PROXY", None),
        ("ALL_PROXY", None),
    ]);
    let mut cfg = AppConfig::default();
    cfg.llm.proxy = None;

    let lines = crate::api::cli::init::doctor_proxy_lines(&cfg);
    assert!(lines.iter().any(|line| line.contains(&tr_in(
        Locale::En,
        "cli.doctor.envProxy",
        &[("keys", "HTTPS_PROXY")]
    ))));
}

#[test]
#[serial(env_lock)]
fn doctor_proxy_lines_warn_on_whitespace_and_socks() {
    let _env = EnvVarGuard::set_many(&[
        ("HTTPS_PROXY", Some("http://127.0.0.1:7890 ")),
        ("HTTP_PROXY", None),
        ("ALL_PROXY", Some("socks5://127.0.0.1:7890")),
    ]);
    let mut cfg = AppConfig::default();
    cfg.llm.proxy = Some("http://127.0.0.1:8888 ".to_string());

    let lines = crate::api::cli::init::doctor_proxy_lines(&cfg);
    assert!(lines.iter().any(|line| line.contains(&tr_in(
        Locale::En,
        "cli.doctor.proxyConfigured",
        &[]
    ))));
    assert!(lines.iter().any(|line| line.contains(&tr_in(
        Locale::En,
        "cli.doctor.proxyWhitespace",
        &[]
    ))));
    assert!(lines.iter().any(|line| line.contains(&tr_in(
        Locale::En,
        "cli.doctor.proxyEnvWhitespace",
        &[("name", "HTTPS_PROXY")]
    ))));
    assert!(lines
        .iter()
        .any(|line| line.contains("reqwest socks feature")));
}

#[test]
#[serial(env_lock)]
fn run_doctor_after_init_returns_ok() {
    with_temp_home(|| {
        run_init().unwrap();
        let r = run_doctor();
        assert!(r.is_ok());
    });
}

#[test]
fn run_audit_show_and_export_returns_ok() {
    let cfg = AppConfig::default();
    let r = run_audit(
        AuditSub::Show {
            id: "id1".to_string(),
        },
        &cfg,
    );
    assert!(r.is_ok());
    let dir = tempfile::tempdir().unwrap();
    let r2 = run_audit(
        AuditSub::Export {
            path: dir.path().join("audit.json"),
        },
        &cfg,
    );
    assert!(r2.is_ok());
}

#[test]
fn apply_model_choice_updates_provider_and_key_env() {
    let mut cfg = AppConfig::default();
    let entry = crate::core::llm::ModelEntry {
        id: "deepseek-v4-pro".to_string(),
        model_name: None,
        api: "openai".to_string(),
        provider: "deepseek".to_string(),
        api_key_env: None,
        base_url: Some("https://api.deepseek.com".to_string()),
        capabilities: crate::core::llm::Capabilities::default(),
        context_window: None,
        context_window_options: Vec::new(),
        max_input_tokens: None,
        use_global_output_reserve: None,
        max_output_tokens: None,
        description: None,
        supported_speeds: Vec::new(),
        supported_reasoning_levels: Vec::new(),
        thinking_format: Some("deepseek".to_string()),
    };

    let dir = tempfile::tempdir().unwrap();
    let catalog =
        crate::core::llm::ModelCatalog::load_from_path(&cfg, dir.path().join("models.toml"))
            .expect("load catalog");
    let choice = apply_model_choice(&mut cfg, &catalog, &entry);
    assert_eq!(cfg.llm.default_model, "deepseek-v4-pro");
    assert_eq!(
        cfg.context.compaction_model, "",
        "compaction follows the session model instead of pinning the init choice"
    );
    assert_eq!(choice.env_name.as_deref(), Some("DEEPSEEK_API_KEY"));
}

#[test]
fn write_env_entries_writes_provider_keys() {
    let dir = tempfile::tempdir().unwrap();
    let env_path = dir.path().join(".env");
    let mut vars = BTreeMap::new();
    vars.insert(
        "DEEPSEEK_API_KEY".to_string(),
        "deepseek-secret".to_string(),
    );
    vars.insert("OPENAI_API_KEY".to_string(), "openai-secret".to_string());

    write_env_entries(&env_path, &vars).expect("write env entries");
    let content = std::fs::read_to_string(&env_path).expect("read env");
    assert!(content.contains("DEEPSEEK_API_KEY=deepseek-secret"));
    assert!(content.contains("OPENAI_API_KEY=openai-secret"));
    assert!(content.contains("HTTPS_PROXY"));
}

#[test]
fn preload_runtime_env_rejects_invalid_env_file() {
    let work_dir = tempfile::tempdir().expect("tempdir");
    let cfg = test_config(work_dir.path());
    let env_path = work_dir.path().join("assets").join(".env");
    std::fs::create_dir_all(env_path.parent().expect("env parent")).expect("mkdir assets");
    let content = "BROKEN_ENV=\"PRIVATE_CREDENTIAL_SENTINEL\n";
    std::fs::write(&env_path, content).expect("write broken env");

    let error = preload_runtime_env(&cfg).expect_err("broken runtime env must fail");
    assert!(matches!(error, AppError::Config(_)));
    let message = error.to_string();
    let shown = crate::infra::platform::canonicalize(&env_path).unwrap();
    assert!(
        message.contains(shown.to_string_lossy().as_ref()),
        "{message}"
    );
    assert!(
        !message.contains("PRIVATE_CREDENTIAL_SENTINEL"),
        "{message}"
    );
    assert_eq!(std::fs::read_to_string(&env_path).unwrap(), content);
}

#[test]
fn additional_provider_env_names_skip_selected_provider_and_dedupe() {
    let cfg = AppConfig::default();
    let catalog = crate::core::llm::ModelCatalog::load_from_path(
        &cfg,
        tempfile::tempdir().unwrap().path().join("models.toml"),
    )
    .expect("load catalog");

    let extra_for_openai = super::super::init_model_wizard::additional_provider_env_names(
        &catalog,
        Some("OPENAI_API_KEY"),
    );
    let extra_for_deepseek = super::super::init_model_wizard::additional_provider_env_names(
        &catalog,
        Some("DEEPSEEK_API_KEY"),
    );

    assert_eq!(
        extra_for_openai,
        vec![
            "ANTHROPIC_API_KEY".to_string(),
            "DEEPSEEK_API_KEY".to_string(),
            "GEMINI_API_KEY".to_string(),
            "MIMO_API_KEY".to_string(),
            "MOONSHOT_API_KEY".to_string(),
            "ZHIPU_API_KEY".to_string(),
        ]
    );
    assert_eq!(
        extra_for_deepseek,
        vec![
            "ANTHROPIC_API_KEY".to_string(),
            "GEMINI_API_KEY".to_string(),
            "MIMO_API_KEY".to_string(),
            "MOONSHOT_API_KEY".to_string(),
            "OPENAI_API_KEY".to_string(),
            "ZHIPU_API_KEY".to_string(),
        ]
    );
}

#[test]
fn init_keeps_a_managed_default_without_requesting_its_key() {
    use super::super::init_model_wizard::{additional_provider_env_names, run_model_wizard};
    let dir = tempfile::tempdir().unwrap();
    let fragments = dir.path().join("models.d");
    std::fs::create_dir(&fragments).unwrap();
    std::fs::write(
        fragments.join("magpie.json"),
        r#"{"provider":"magpie","api":"openai","base_url":"http://127.0.0.1:42","api_key":"fixture","models":[{"id":"magpie/demo"}]}"#,
    )
    .unwrap();
    let mut cfg = AppConfig::default();
    cfg.llm.default_model = "magpie/demo".into();
    let catalog =
        crate::core::llm::ModelCatalog::load_from_path(&cfg, dir.path().join("models.toml"))
            .expect("load catalog");

    // Without a terminal, the wizard accepts the same highlighted entry as Enter.
    let choice = run_model_wizard(&mut cfg, &catalog).unwrap();
    assert_eq!(cfg.llm.default_model, "magpie/demo");
    assert_eq!(choice.env_name, None);
    let additional = additional_provider_env_names(&catalog, choice.env_name.as_deref());
    assert!(!additional.iter().any(|slot| slot == "MAGPIE_API_KEY"));
    assert!(additional.iter().any(|slot| slot == "OPENAI_API_KEY"));
}

#[test]
fn apply_model_choice_skips_default_openai_base_url() {
    let mut cfg = AppConfig::default();
    let entry = crate::core::llm::ModelEntry {
        id: "gpt-5.4".to_string(),
        model_name: None,
        api: "openai-responses".to_string(),
        provider: "openai".to_string(),
        api_key_env: None,
        base_url: Some("https://api.openai.com".to_string()),
        capabilities: crate::core::llm::Capabilities::default(),
        context_window: None,
        context_window_options: Vec::new(),
        max_input_tokens: None,
        use_global_output_reserve: None,
        max_output_tokens: None,
        description: None,
        supported_speeds: Vec::new(),
        supported_reasoning_levels: Vec::new(),
        thinking_format: None,
    };

    let dir = tempfile::tempdir().unwrap();
    let catalog =
        crate::core::llm::ModelCatalog::load_from_path(&cfg, dir.path().join("models.toml"))
            .expect("load catalog");
    apply_model_choice(&mut cfg, &catalog, &entry);
    assert_eq!(cfg.context.compaction_model, "");
    assert_eq!(cfg.llm.default_model, "gpt-5.4");
}

#[test]
fn run_audit_list_file_disabled_returns_ok() {
    let mut cfg = AppConfig::default();
    cfg.security.enable_audit_log = false;
    let r = run_audit(AuditSub::List { limit: None }, &cfg);
    assert!(r.is_ok());
}
