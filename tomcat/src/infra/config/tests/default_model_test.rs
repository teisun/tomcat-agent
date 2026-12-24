use crate::infra::config::{write_llm_model_key, AppConfig};

#[test]
fn role_patch_preserves_legacy_selection_without_reviving_cleared_model() {
    use crate::core::llm::ThinkingLevel;
    use crate::infra::config::{write_selection, ModelRole, Selection, SelectionPatch};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let legacy = "[reviewer]\nmodel_override='legacy'\n";
    std::fs::write(&path, legacy).unwrap();
    let role = Selection::Child(ModelRole::PlanReviewer);
    let patch = |model, effort| {
        write_selection(
            &path,
            role,
            SelectionPatch {
                model,
                effort,
                ..Default::default()
            },
            |_| Ok(()),
        )
        .unwrap()
    };
    assert!(!patch(None, Some(None)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), legacy);
    patch(None, Some(Some(ThinkingLevel::Low)));
    let read = || crate::infra::config::load_config_toml_file(&path).unwrap();
    assert_eq!(
        read().subagents.plan_reviewer.unwrap().model.as_deref(),
        Some("legacy")
    );
    patch(Some(None), None);
    patch(None, Some(Some(ThinkingLevel::High)));
    assert!(read().subagents.plan_reviewer.unwrap().model.is_none());
    assert_eq!(read().reviewer.model_override.as_deref(), Some("legacy"));
    for role in [Selection::Compaction, Selection::Utility] {
        write_selection(
            &path,
            role,
            SelectionPatch {
                model: Some(Some("123")),
                effort: Some(Some(ThinkingLevel::Low)),
                ..Default::default()
            },
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(role.selected(&read()).as_deref(), Some("123"));
        let before = std::fs::read(&path).unwrap();
        assert!(write_selection(
            &path,
            role,
            SelectionPatch {
                model: Some(Some("invalid")),
                ..Default::default()
            },
            |_| Err(crate::AppError::Config("invalid".into()))
        )
        .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn worker_limits_default_independently_and_write_only_the_requested_field() {
    use crate::infra::config::{write_subagent_settings, ModelRole};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let old = "[subagents.worker]\nmodel='mine'\nthinking_level='high'\n";
    for text in ["", old] {
        let worker = toml::from_str::<AppConfig>(text).unwrap().subagents.worker;
        assert_eq!(
            (worker.max_per_session.get(), worker.max_total.get()),
            (16, 80)
        );
    }
    for raw in ["0", "-1", "4294967296"] {
        assert!(toml::from_str::<AppConfig>(&format!("{old}max_total={raw}")).is_err());
    }
    std::fs::write(&path, old).unwrap();
    let limit = std::num::NonZeroU32::new(u32::MAX);
    assert!(write_subagent_settings(&path, ModelRole::Explorer, None, None, None, limit).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
    write_subagent_settings(&path, ModelRole::Worker, None, None, None, limit).unwrap();
    let worker = toml::from_str::<AppConfig>(&std::fs::read_to_string(path).unwrap())
        .unwrap()
        .subagents
        .worker;
    assert_eq!(
        (worker.max_per_session.get(), worker.max_total.get()),
        (16, u32::MAX)
    );
    assert_eq!(worker.model.as_deref(), Some("mine"));
    assert_eq!(worker.thinking_level.unwrap().as_str(), "high");
}

#[test]
fn session_limit_defaults_and_overrides_do_not_touch_subagent_limits() {
    use crate::core::agent_registry::AgentRegistryConfig;
    let parse = |text: &str| toml::from_str::<AppConfig>(text).unwrap();
    for (config, sessions) in [
        (AppConfig::default(), 64),
        (parse("[serve]\ndelta_coalesce_ms = 25\n"), 64),
        // `tomcat init` used to write the old default out; it stays an explicit choice.
        (parse("[serve]\nmax_sessions = 16\n"), 16),
    ] {
        assert_eq!(config.serve.max_sessions, sessions);
        let limits = AgentRegistryConfig::from(&config.subagents.worker);
        assert_eq!(
            (limits.max_concurrent_agents, limits.max_children_per_agent),
            (128, 8)
        );
        assert_eq!(
            (limits.worker_total.get(), limits.worker_per_session.get()),
            (80, 16)
        );
    }
}

#[test]
fn default_model_write_creates_only_the_requested_key_and_preserves_other_tables() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("nested/config.toml");
    assert!(write_llm_model_key(&path, "default_model", "deepseek-v4-pro", false).unwrap());
    let text = std::fs::read_to_string(&path).unwrap();
    let value: toml::Value = text.parse().unwrap();
    assert_eq!(value.as_table().unwrap().len(), 1);
    assert_eq!(value["llm"].as_table().unwrap().len(), 1);
    assert_eq!(
        toml::from_str::<AppConfig>(&text)
            .unwrap()
            .llm
            .default_model,
        "deepseek-v4-pro"
    );
    std::fs::write(&path, "[ui]\nlanguage='en'\n[custom]\nuntouched=true\n").unwrap();
    write_llm_model_key(&path, "default_model", "gpt-5.6", false).unwrap();
    let value: toml::Value = std::fs::read_to_string(&path).unwrap().parse().unwrap();
    assert_eq!(value["ui"]["language"].as_str(), Some("en"));
    assert_eq!(value["custom"]["untouched"].as_bool(), Some(true));
}

#[test]
fn default_model_write_does_not_replace_corrupt_or_wrong_type_config() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    for bad in ["not toml!", "llm = 'invalid'"] {
        std::fs::write(&path, bad).unwrap();
        assert!(write_llm_model_key(&path, "default_model", "gpt-5.6", false).is_err());
        assert!(write_llm_model_key(&path, "default_model", "gpt-5.6", true).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
    }
}

#[test]
fn only_if_unset_writes_missing_or_blank_default_and_never_replaces_an_explicit_one() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    assert!(write_llm_model_key(&path, "default_model", "first", true).unwrap());
    assert!(!write_llm_model_key(&path, "default_model", "second", true).unwrap());
    let read_default = || {
        toml::from_str::<AppConfig>(&std::fs::read_to_string(&path).unwrap())
            .unwrap()
            .llm
            .default_model
    };
    assert_eq!(read_default(), "first");

    std::fs::write(&path, "[llm]\ndefault_model = \"  \"\n").unwrap();
    assert!(write_llm_model_key(&path, "default_model", "third", true).unwrap());
    assert_eq!(read_default(), "third");

    let before = std::fs::read(&path).unwrap();
    assert!(!write_llm_model_key(&path, "default_model", "fourth", true).unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn concurrent_only_if_unset_writes_keep_exactly_one_winner() {
    let temp = tempfile::tempdir().unwrap();
    let path = std::sync::Arc::new(temp.path().join("config.toml"));
    let handles = (0..8)
        .map(|index| {
            let path = path.clone();
            std::thread::spawn(move || {
                write_llm_model_key(&path, "default_model", &format!("model-{index}"), true)
                    .unwrap()
            })
        })
        .collect::<Vec<_>>();
    let written = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .filter(|written| *written)
        .count();
    assert_eq!(written, 1);
}

#[test]
fn title_model_write_keeps_default_model_and_other_keys() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(
        &path,
        "[llm]\ndefault_model = \"gpt-5.6\"\nretry_count = 7\n[ui]\nlanguage = \"en\"\n",
    )
    .unwrap();
    assert!(write_llm_model_key(&path, "title_model", "fcodex/claude-opus-5-5", false).unwrap());
    let config = toml::from_str::<AppConfig>(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(config.llm.default_model, "gpt-5.6");
    assert_eq!(
        config.llm.title_model.as_deref(),
        Some("fcodex/claude-opus-5-5")
    );
    let value: toml::Value = std::fs::read_to_string(&path).unwrap().parse().unwrap();
    assert_eq!(value["llm"]["retry_count"].as_integer(), Some(7));
    assert_eq!(value["ui"]["language"].as_str(), Some("en"));
}
