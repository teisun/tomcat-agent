use crate::core::llm::catalog::{builtin_seed_entries, builtin_seed_toml_text, UserModelsFile};
use crate::core::llm::ModelCatalog;
use crate::infra::config::AppConfig;

#[test]
fn speed_declarations_inherit_clear_normalize_and_read_legacy_ultrafast_as_standard() {
    use crate::core::llm::{SharedModelCatalog, Speed, ThinkingLevel};
    use crate::core::session::ModelPrefsStore;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    let prefs = ModelPrefsStore::load(dir.path().join("prefs.json"), ThinkingLevel::High).unwrap();
    prefs.set_speed("gpt-5.6", Speed::Fast).unwrap();
    for (declaration, expected) in [
        ("", vec![Speed::Fast]),
        ("supported_speeds = []", vec![]),
        (
            "supported_speeds = [\"standard\", \"fast\", \"fast\", \"ultrafast\"]",
            vec![Speed::Fast],
        ),
        ("supported_speeds = [\"standard\"]", vec![]),
        ("supported_speeds = [\"ultrafast\"]", vec![]),
    ] {
        std::fs::write(&path, format!("[[models]]\nid = \"gpt-5.6\"\nsupported_reasoning_levels = [\"high\", \"xhigh\"]\n{declaration}\n")).unwrap();
        let catalog = ModelCatalog::load_from_path(&AppConfig::default(), path.clone()).unwrap();
        let entry = catalog.lookup("gpt-5.6").unwrap();
        assert_eq!(entry.supported_speeds, expected, "{declaration}");
        assert_eq!(entry.supported_reasoning_levels, vec!["high", "xhigh"]);
        let selected = (!expected.is_empty()).then_some(Speed::Fast);
        assert_eq!(
            SharedModelCatalog::from(catalog).resolve_speed(&prefs, "gpt-5.6"),
            selected
        );
    }
    std::fs::write(
        &path,
        "[[models]]\nid = \"gpt-5.6\"\nsupported_speeds = [\"warp\"]\n",
    )
    .unwrap();
    assert!(ModelCatalog::load_from_path(&AppConfig::default(), path.clone()).is_err());

    std::fs::write(
        &path,
        "[[models]]\nid = \"claude\"\napi = \"anthropic-messages\"\nprovider = \"anthropic\"\nsupported_speeds = [\"fast\"]\n",
    )
    .unwrap();
    let catalog = ModelCatalog::load_from_path(&AppConfig::default(), path).unwrap();
    let claude = catalog.lookup("claude").unwrap();
    assert_eq!(claude.supported_speeds, vec![Speed::Fast]);
    assert_eq!(claude.resolve_speed(Speed::Fast), Some(Speed::Fast));
}

#[test]
fn inherited_speeds_survive_when_user_changes_builtin_protocol() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        "[[models]]\nid = \"gpt-5.6\"\napi = \"anthropic-messages\"\nprovider = \"anthropic\"\n",
    )
    .unwrap();
    let catalog = ModelCatalog::load_from_path(&AppConfig::default(), path).unwrap();
    let entry = catalog.lookup("gpt-5.6").unwrap();
    assert_eq!(entry.api, "anthropic-messages");
    assert_eq!(entry.supported_speeds, vec![crate::core::llm::Speed::Fast]);
}

#[test]
fn input_ceiling_is_managed_only_and_invalid_values_are_isolated() {
    use serde_json::json;
    use std::fs;
    let work = tempfile::tempdir().unwrap();
    let path = work.path().join("models.toml");
    fs::write(&path, "[[models]]\nid='user'\napi='openai'\nprovider='p'\ncontext_window=300000\nmax_input_tokens=1\n").unwrap();
    let dir = work.path().join("models.d");
    fs::create_dir(&dir).unwrap();
    let invalid = [
        json!(0),
        json!(-1),
        json!(1.5),
        json!("secret-value"),
        json!(null),
        json!(1u64 << 32),
        json!(101),
    ];
    let mut rows: Vec<_> = invalid
        .iter()
        .enumerate()
        .map(|(i, v)| json!({"id":format!("bad{i}"), "context_window":100, "max_input_tokens":v}))
        .collect();
    rows.push(json!({"id":"missing-window", "max_input_tokens":1}));
    rows.push(json!({"id":"valid", "context_window":100, "max_input_tokens":90}));
    fs::write(dir.join("p.json"), json!({"provider":"p", "api":"openai", "base_url":"http://localhost:1", "api_key":"secret-key", "models":rows}).to_string()).unwrap();
    let catalog = ModelCatalog::load_from_path(&AppConfig::default(), path).unwrap();
    assert_eq!(catalog.lookup("user").unwrap().max_input_tokens, None);
    assert_eq!(catalog.lookup("valid").unwrap().max_input_tokens, Some(90));
    for i in 0..invalid.len() {
        assert!(catalog.lookup(&format!("bad{i}")).is_none());
    }
    assert!(catalog.lookup("missing-window").is_none());
    let diagnostics = catalog.diagnostics();
    assert_eq!(diagnostics.len(), invalid.len() + 1);
    assert!(diagnostics
        .iter()
        .all(|d| d.contains("max_input_tokens") && !d.contains("secret")));
}

#[test]
fn managed_fragments_sort_and_isolate_failures() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    fs::write(
        &path,
        "[[models]]\nid='mine'\nprovider='mine'\napi='openai'\n",
    )
    .unwrap();
    let fragments = dir.path().join("models.d");
    fs::create_dir(&fragments).unwrap();
    let fragment = |provider, models| {
        serde_json::json!({"provider":provider, "api":"openai", "base_url":"http://127.0.0.1:42", "api_key":"fragment-secret", "models":models}).to_string()
    };
    fs::write(
        fragments.join("b.json"),
        fragment("later", serde_json::json!([{"id":"shared"}])),
    )
    .unwrap();
    fs::write(fragments.join("a.json"), fragment("earlier", serde_json::json!([
        {"id":"mine"}, {"id":"gpt-5.6"}, {"id":"bad","context_window":0}, {"id":"bad2","context_window":1,"max_output_tokens":2},
        {"id":"bad3","max_output_tokens":-1}, {"id":"bad4","api_key_env":"NO"}, {"id":"shared","model_name":"group/team/a"}
    ]))).unwrap();
    for (file, data) in [
        ("x.json", "{"),
        ("empty.json", "{}"),
        (
            "no-key.json",
            r#"{"api":"openai","provider":"p","base_url":"u","models":[]}"#,
        ),
        ("ignored.txt", "{"),
    ] {
        fs::write(fragments.join(file), data).unwrap();
    }
    let cat = ModelCatalog::load_from_path(&AppConfig::default(), path).unwrap();
    assert_eq!(cat.diagnostics().len(), 9, "{:?}", cat.diagnostics());
    assert!(!cat.diagnostics().iter().any(|d| d.contains("empty.json")));
    assert_eq!(cat.lookup("mine").unwrap().provider, "mine");
    assert_eq!(cat.lookup("shared").unwrap().provider, "earlier");
    assert_eq!(
        cat.lookup("shared").unwrap().request_model_name(),
        "group/team/a"
    );
    assert!(!cat.is_user_model("shared"));
    assert!(!format!("{cat:?}").contains("fragment-secret"));
    assert!(!serde_json::to_string(&cat.entries())
        .unwrap()
        .contains("fragment-secret"));
    let other = tempfile::tempdir().unwrap();
    assert!(
        ModelCatalog::load_from_path(&AppConfig::default(), other.path().join("models.toml"))
            .unwrap()
            .lookup("shared")
            .is_none()
    );
}

#[test]
fn resolve_known_model() {
    let cfg = AppConfig::default();
    let catalog = ModelCatalog::load_from_path(
        &cfg,
        tempfile::tempdir().unwrap().path().join("models.toml"),
    )
    .expect("load default catalog");

    let gpt = catalog.lookup("gpt-5.6").expect("builtin gpt-5.6");
    assert_eq!(gpt.api, "openai-responses");
    assert_eq!(gpt.provider, "openai");
    assert!(catalog.is_builtin_seed("gpt-5.6"));
    assert!(!catalog.is_user_model("gpt-5.6"));
    for retired in [
        "gpt-5.2",
        "gpt-5.4",
        "gpt-5.5",
        "utility-flash",
        "mimo-v2.5-pro",
        "claude-opus-4-8",
        "claude-opus-4-7",
        "claude-opus-4-6",
        "claude-sonnet-4-6",
    ] {
        assert!(catalog.lookup(retired).is_none(), "{retired}");
    }

    let deepseek = catalog
        .lookup("deepseek-v4-pro")
        .expect("builtin deepseek-v4-pro");
    assert_eq!(deepseek.api, "openai");
    assert_eq!(deepseek.provider, "deepseek");
    assert!(catalog.lookup("deepseek-v4-flash").is_some());
    let claude = catalog
        .lookup("anthropic/claude-opus-5-5")
        .expect("builtin anthropic/claude-opus-5-5");
    assert_eq!(claude.api, "anthropic-messages");
    assert_eq!(claude.provider, "anthropic");
    assert_eq!(claude.request_model_name(), "claude-opus-5-5");
    let kimi = catalog
        .lookup("kimi-k2.7-code")
        .expect("builtin kimi-k2.7-code");
    assert_eq!(kimi.api, "openai");
    assert_eq!(kimi.provider, "moonshot");
    assert_eq!(kimi.base_url.as_deref(), Some("https://api.moonshot.cn"));
    let kimi_k3 = catalog.lookup("kimi-k3").expect("builtin kimi-k3");
    assert_eq!(kimi_k3.api, "openai");
    assert_eq!(kimi_k3.provider, "moonshot");
    assert_eq!(kimi_k3.base_url.as_deref(), Some("https://api.moonshot.cn"));
}

#[test]
fn builtin_models_toml_parses() {
    let parsed =
        toml::from_str::<UserModelsFile>(builtin_seed_toml_text()).expect("parse embedded seed");
    assert_eq!(parsed.models.len(), 15);
}

#[test]
fn builtin_seed_entries_match_expected_presets_and_embedded_toml() {
    use crate::core::llm::Speed;
    let cfg = AppConfig::default();
    let entries = builtin_seed_entries(&cfg.context);
    let ids = entries
        .iter()
        .map(|entry| entry.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        vec![
            "gpt-5.6",
            "openai/gpt-6-astra",
            "openai/gpt-6.1-sol",
            "deepseek-v4-pro",
            "deepseek-v4-flash",
            "mimo/mimo-v2.6-pro",
            "glm-5.2",
            "kimi-k2.7-code",
            "kimi-k3",
            "claude-fable-5",
            "claude-opus-5",
            "claude-sonnet-5",
            "anthropic/claude-opus-5-5",
            "google/gemini-4-carbon",
            "google/gemini-4-neon",
        ]
    );
    let find = |id: &str| {
        entries
            .iter()
            .find(|entry| entry.id == id)
            .unwrap_or_else(|| panic!("{id} preset"))
    };
    let all_levels = ["low", "medium", "high", "xhigh", "max"]
        .map(String::from)
        .to_vec();

    for id in ["openai/gpt-6-astra", "openai/gpt-6.1-sol"] {
        let gpt = find(id);
        assert_eq!(gpt.request_model_name(), id.trim_start_matches("openai/"));
        assert_eq!(gpt.api, "openai-responses", "{id}");
        assert_eq!(gpt.base_url.as_deref(), Some("https://api.openai.com"));
        assert_eq!(gpt.context_window, Some(400_000), "{id}");
        assert_eq!(gpt.context_window_options, vec![400_000, 1_050_000], "{id}");
        assert_eq!(gpt.max_output_tokens, Some(128_000), "{id}");
        assert_eq!(gpt.supported_reasoning_levels, all_levels, "{id}");
        assert_eq!(gpt.supported_speeds, vec![Speed::Fast], "{id}");
        assert!(gpt.capabilities.vision && gpt.capabilities.files, "{id}");
    }

    for (id, levels) in [
        ("google/gemini-4-carbon", &all_levels[..3]),
        ("google/gemini-4-neon", &all_levels[..4]),
    ] {
        let model = find(id);
        assert_eq!(model.request_model_name(), id.trim_start_matches("google/"));
        assert_eq!(model.api, "google-gemini");
        assert_eq!(model.supported_reasoning_levels, levels);
        assert_eq!(model.api_key_env.as_deref(), Some("GEMINI_API_KEY"));
        assert_eq!(model.context_window, Some(1_048_576));
        assert_eq!(model.context_window_options, [400_000, 1_048_576]);
        assert_eq!(model.max_output_tokens, Some(65_536));
    }

    let gpt = find("gpt-5.6");
    assert_eq!(gpt.supported_reasoning_levels, all_levels);
    assert_eq!(gpt.supported_speeds, vec![Speed::Fast]);
    assert_eq!(gpt.context_window_options, vec![400_000, 1_000_000]);
    assert_eq!(gpt.max_output_tokens, Some(128_000));

    for (id, vision) in [("deepseek-v4-pro", false), ("deepseek-v4-flash", true)] {
        let deepseek = find(id);
        assert_eq!(deepseek.context_window, Some(1_000_000), "{id}");
        assert_eq!(deepseek.max_output_tokens, Some(384_000), "{id}");
        assert_eq!(
            deepseek.supported_reasoning_levels,
            ["low", "high", "max"].map(String::from).to_vec(),
            "{id}"
        );
        assert_eq!(deepseek.capabilities.vision, vision, "{id}");
        assert!(!deepseek.capabilities.files, "{id}");
        assert!(deepseek.supported_speeds.is_empty(), "{id}");
    }

    let mimo = find("mimo/mimo-v2.6-pro");
    assert_eq!(mimo.request_model_name(), "mimo-v2.6-pro");
    assert_eq!(mimo.provider, "mimo");
    assert_eq!(mimo.context_window, Some(1_000_000));
    assert_eq!(mimo.context_window_options, vec![400_000, 1_000_000]);
    assert_eq!(mimo.max_output_tokens, Some(128_000));
    assert_eq!(mimo.supported_reasoning_levels, vec!["high".to_string()]);
    assert!(mimo.capabilities.vision);
    assert!(!mimo.capabilities.files);

    let kimi = find("kimi-k2.7-code");
    assert_eq!(kimi.base_url.as_deref(), Some("https://api.moonshot.cn"));
    assert_eq!(kimi.provider, "moonshot");
    assert_eq!(kimi.context_window, Some(256_000));
    assert_eq!(kimi.supported_reasoning_levels, vec!["high".to_string()]);
    // Moonshot defines the ceiling as remaining context after the prompt, not
    // as a fixed model-wide number suitable for reserving input budget.
    assert_eq!(kimi.max_output_tokens, None);
    assert!(kimi.capabilities.vision);
    assert!(kimi.capabilities.files);

    let kimi_k3 = find("kimi-k3");
    assert_eq!(kimi_k3.context_window, Some(1_000_000));
    assert_eq!(kimi_k3.max_output_tokens, Some(131_072));
    assert_eq!(kimi_k3.thinking_format.as_deref(), Some("openai"));

    let glm = find("glm-5.2");
    assert_eq!(glm.context_window, Some(1_000_000));
    assert_eq!(glm.max_output_tokens, Some(128_000));

    for id in [
        "claude-fable-5",
        "claude-opus-5",
        "claude-sonnet-5",
        "anthropic/claude-opus-5-5",
    ] {
        let claude = find(id);
        assert_eq!(claude.api, "anthropic-messages", "{id}");
        assert_eq!(
            claude.thinking_format.as_deref(),
            Some("anthropic-adaptive"),
            "{id}"
        );
        assert_eq!(claude.supported_reasoning_levels, all_levels, "{id}");
        assert_eq!(claude.context_window, Some(1_000_000), "{id}");
        assert_eq!(
            claude.context_window_options,
            vec![400_000, 1_000_000],
            "{id}"
        );
        assert_eq!(claude.max_output_tokens, Some(128_000), "{id}");
        assert!(claude.capabilities.files, "{id}");
    }
    assert_eq!(
        find("anthropic/claude-opus-5-5").supported_speeds,
        vec![Speed::Fast]
    );
    assert!(find("claude-opus-5").supported_speeds.is_empty());
}

#[test]
fn builtin_seed_entries_keep_embedded_context_window_when_runtime_default_changes() {
    let mut cfg = AppConfig::default();
    cfg.context.context_window_fallback = 200_000;
    let entries = builtin_seed_entries(&cfg.context);
    for (id, window) in [
        ("gpt-5.6", 400_000),
        ("openai/gpt-6-astra", 400_000),
        ("kimi-k2.7-code", 256_000),
        ("kimi-k3", 1_000_000),
        ("mimo/mimo-v2.6-pro", 1_000_000),
        ("anthropic/claude-opus-5-5", 1_000_000),
    ] {
        let entry = entries.iter().find(|entry| entry.id == id).unwrap();
        assert_eq!(entry.context_window, Some(window), "{id}");
    }
}

#[test]
fn custom_model_without_context_window_stays_unspecified() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        r#"
[[models]]
id = "custom-hosted"
api = "openai-responses"
provider = "relay"
"#,
    )
    .unwrap();
    let catalog = ModelCatalog::load_from_path(&AppConfig::default(), path).expect("load catalog");
    let entry = catalog.lookup("custom-hosted").expect("custom entry");
    assert_eq!(entry.context_window, None);
    assert_eq!(entry.max_output_tokens, None);
}

#[test]
fn catalog_load_rejects_output_capacity_larger_than_context_window() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        r#"
[[models]]
id = "invalid-capacity"
api = "openai-responses"
provider = "relay"
context_window = 4096
max_output_tokens = 8192
"#,
    )
    .unwrap();

    let error = ModelCatalog::load_from_path(&AppConfig::default(), path)
        .expect_err("catalog loading must reject an impossible capability declaration");
    assert!(error.to_string().contains("invalid-capacity"));
    assert!(error.to_string().contains("max_output_tokens"));
}

#[test]
fn invalid_user_context_options_degrade_without_preventing_catalog_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        r#"
[[models]]
id = "custom-invalid-tier"
api = "openai-responses"
provider = "relay"
context_window = 400000
context_window_options = [200000, 1000000]
"#,
    )
    .unwrap();

    let catalog = ModelCatalog::load_from_path(&AppConfig::default(), path)
        .expect("an invalid user tier list must not prevent the catalog from loading");
    let entry = catalog
        .lookup("custom-invalid-tier")
        .expect("user model remains available");
    assert_eq!(entry.context_window, Some(400_000));
    assert!(entry.context_window_options.is_empty());
}

#[test]
fn merge_user_override() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        r#"
[[models]]
id = "gpt-5.6"
base_url = "https://example.override"

[models.capabilities]
vision = false
"#,
    )
    .unwrap();

    let cfg = AppConfig::default();
    let catalog = ModelCatalog::load_from_path(&cfg, path).expect("load merged catalog");
    let entry = catalog.lookup("gpt-5.6").expect("overridden model");
    assert_eq!(entry.base_url.as_deref(), Some("https://example.override"));
    assert!(!entry.capabilities.vision);
    assert_eq!(entry.provider, "openai");
    assert!(catalog.is_builtin_seed("gpt-5.6"));
    assert!(catalog.is_user_model("gpt-5.6"));
}

#[test]
fn builtin_seed_and_user_model_flags_are_tracked_independently() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        r#"
[[models]]
id = "gpt-5.6"
base_url = "https://seeded.override"

[[models]]
id = "custom-hosted"
api = "openai"
provider = "relay"
"#,
    )
    .unwrap();

    let cfg = AppConfig::default();
    let catalog = ModelCatalog::load_from_path(&cfg, path).expect("load merged catalog");

    assert!(catalog.is_builtin_seed("gpt-5.6"));
    assert!(catalog.is_user_model("gpt-5.6"));
    assert!(!catalog.is_builtin_seed("custom-hosted"));
    assert!(catalog.is_user_model("custom-hosted"));
}

#[test]
fn orphan_user_entry_is_skipped_with_a_diagnostic_instead_of_failing_the_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        r#"
[[models]]
id = "gpt-5.4"
base_url = "https://gateway.example.test/v1"

[[models]]
id = "my-new-mimo-preset"
api = "openai"

[[models]]
id = "my-relay"
api = "openai"
provider = "relay"
"#,
    )
    .unwrap();

    let catalog = ModelCatalog::load_from_path(&AppConfig::default(), path)
        .expect("orphan entries must not block the catalog");
    assert!(catalog.lookup("gpt-5.4").is_none());
    assert!(catalog.lookup("my-new-mimo-preset").is_none());
    assert!(catalog.lookup("my-relay").is_some());
    assert!(catalog.lookup("gpt-5.6").is_some());
    let diagnostics = catalog.diagnostics();
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(diagnostics[0].contains("gpt-5.4") && diagnostics[0].contains("`api`"));
    assert!(diagnostics[1].contains("my-new-mimo-preset") && diagnostics[1].contains("`provider`"));
}

#[test]
fn corrupt_models_toml_still_fails_the_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(&path, "[[models]]\nid = \"broken\n").unwrap();
    ModelCatalog::load_from_path(&AppConfig::default(), path)
        .expect_err("unparseable models.toml must still be reported as an error");
}

#[test]
fn missing_explicit_model_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    let cfg = AppConfig::default();
    let catalog = ModelCatalog::load_from_path(&cfg, path.clone()).expect("load catalog");

    let err = catalog.lookup_explicit("unknown-model").unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("unknown-model"));
    assert!(msg.contains(&path.display().to_string()));
}

#[test]
fn missing_model_requires_explicit_catalog_entry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    let mut cfg = AppConfig::default();
    cfg.llm.default_model = "custom-deepseek".to_string();

    let catalog = ModelCatalog::load_from_path(&cfg, path).expect("load catalog");
    assert!(catalog.lookup("custom-deepseek").is_none());
    let err = catalog.lookup_explicit("custom-deepseek").unwrap_err();
    assert!(err.to_string().contains("custom-deepseek"));
}

#[test]
fn merged_catalog_preserves_override_slot_and_ignores_legacy_web_search_capability() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        r#"
[[models]]
id = "custom-hosted"
api = "openai-responses"
provider = "openai"

[models.capabilities]
web_search = true

[[models]]
id = "gpt-5.6"

[models.capabilities]
web_search = true
"#,
    )
    .unwrap();

    let cfg = AppConfig::default();
    let catalog = ModelCatalog::load_from_path(&cfg, path).expect("load catalog");
    let ordered = catalog.entries_in_merge_order();
    let builtin_override_index = ordered
        .iter()
        .position(|entry| entry.id == "gpt-5.6")
        .expect("builtin override should stay in ordered slots");
    let custom_index = ordered
        .iter()
        .position(|entry| entry.id == "custom-hosted")
        .expect("custom hosted entry should exist");
    assert!(
        builtin_override_index < custom_index,
        "builtin override should remain ahead of appended custom entries"
    );
    let serialized = serde_json::to_value(&ordered[builtin_override_index].capabilities).unwrap();
    assert!(serialized.get("web_search").is_none());
}

#[test]
fn user_entry_can_define_model_name_and_api_key_env_alongside_builtin_gpt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        r#"
[[models]]
id = "gpt-5.6_litellm-sunmi"
model_name = "gpt-5.6"
api = "openai-responses"
provider = "litellm-sunmi"
api_key_env = "LITELLM_SUNMI_API_KEY"
base_url = "https://aigateway.sunmi.com"

[models.capabilities]
vision = true
files = true
tools = true
reasoning = true
"#,
    )
    .unwrap();

    let cfg = AppConfig::default();
    let catalog = ModelCatalog::load_from_path(&cfg, path).expect("load catalog");
    let builtin = catalog.lookup("gpt-5.6").expect("builtin gpt entry");
    let gateway = catalog
        .lookup("gpt-5.6_litellm-sunmi")
        .expect("gateway entry");
    assert_eq!(builtin.request_model_name(), "gpt-5.6");
    assert_eq!(gateway.request_model_name(), "gpt-5.6");
    assert_eq!(
        gateway.api_key_env.as_deref(),
        Some("LITELLM_SUNMI_API_KEY")
    );
    assert_eq!(gateway.provider, "litellm-sunmi");
    assert_eq!(
        gateway.base_url.as_deref(),
        Some("https://aigateway.sunmi.com")
    );
}

#[test]
fn context_tiers_normalize_and_description_round_trip_through_catalog() {
    let description = "用于档位归一化测试的中转模型。";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        format!(
            r#"
[[models]]
id = "custom-tiered"
api = "openai-responses"
provider = "relay"
context_window = 400000
context_window_options = [1000000, 400000, 400000]
description = "{description}"
"#
        ),
    )
    .unwrap();

    let catalog = ModelCatalog::load_from_path(&AppConfig::default(), path).expect("load catalog");
    let entry = catalog
        .lookup("custom-tiered")
        .expect("tiered custom model");
    assert_eq!(entry.context_window_options, vec![400_000, 1_000_000]);
    assert_eq!(entry.description.as_deref(), Some(description));
}

#[test]
fn single_context_window_without_options_is_a_single_tier_model() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.toml");
    std::fs::write(
        &path,
        r#"
[[models]]
id = "custom-single-tier"
api = "openai-responses"
provider = "relay"
context_window = 200000
"#,
    )
    .unwrap();

    let catalog = ModelCatalog::load_from_path(&AppConfig::default(), path).expect("load catalog");
    assert!(catalog
        .lookup("custom-single-tier")
        .expect("single-tier custom model")
        .context_window_options
        .is_empty());
}

#[test]
fn tier_validation_rejects_a_default_that_is_not_selectable() {
    let error = crate::core::llm::catalog::validate_context_window_options(
        "invalid-builtin-tier",
        Some(400_000),
        &[1_000_000],
        None,
    )
    .expect_err("the default tier must be selectable");
    assert!(error.to_string().contains("invalid-builtin-tier"));
    assert!(error.to_string().contains("context_window_options"));
}
