use std::path::PathBuf;

use tempfile::TempDir;

use super::super::append::{
    append_path_rule_to_disk, append_workspace_entry_to_disk, append_workspace_root_to_disk,
};
use super::super::load::load_config_toml_file;
use super::super::types::WorkspaceEntry;
use crate::core::permission::{PathRule, PathRuleMode};
use serial_test::serial;

fn empty_config_file(dir: &TempDir) -> PathBuf {
    let p = dir.path().join("tomcat.config.toml");
    std::fs::write(
        &p,
        "[agent]\nid='main'\nworkspace='/tmp'\n\n[storage]\nwork_dir='/tmp'\n\n[llm]\ndefault_model='gpt-5.4'\n\n[workspace]\nworkspace_roots=[]\nentries=[]\n\n[primitive]\npath_rules=[]\nbash_approval_required=[]\nbash_forbidden=[]\nauto_confirm=true",
    )
    .unwrap();
    p
}

#[test]
fn append_workspace_preserves_known_and_unknown_fields() {
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("tomcat.config.toml");
    std::fs::write(&p, "[llm]\ndefault_model='gpt-5.4'\nprovider='old'\napi_base='https://example.test'\napi_key_env='OLD_API_KEY'\n[primitive]\npath_whitelist=[]\n[tools.bash]\nforeground_wait_ms=9000\ntimeout_ms=1\n").unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    append_workspace_root_to_disk(&p, root.clone()).unwrap();
    let cfg = load_config_toml_file(&p).unwrap();
    assert_eq!(cfg.llm.default_model, "gpt-5.4");
    assert_eq!(cfg.tools.bash.foreground_wait_ms, 9000);
    assert_eq!(cfg.workspace.workspace_roots, [root]);
    let saved: toml::Value = std::fs::read_to_string(&p).unwrap().parse().unwrap();
    assert_eq!(saved["llm"]["provider"].as_str(), Some("old"));
    assert_eq!(
        saved["llm"]["api_base"].as_str(),
        Some("https://example.test")
    );
    assert_eq!(saved["llm"]["api_key_env"].as_str(), Some("OLD_API_KEY"));
    assert!(saved["primitive"]["path_whitelist"].is_array());
    assert_eq!(saved["tools"]["bash"]["timeout_ms"].as_integer(), Some(1));
    assert!(saved.get("agent").is_none());
}

#[test]
fn append_records_preserves_both_toml_forms_and_concurrent_changes() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("config.toml");
    let original = "# keep me\n[primitive]\npath_rules=[{path='old',mode='deny'}]\n[[workspace.entries]]\npath='old'\nextra='keep' # future\n";
    std::fs::write(&path, original).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            append_workspace_entry_to_disk(
                &path,
                WorkspaceEntry {
                    path: "/tmp/new".into(),
                    alias: Some("new".into()),
                    description: None,
                },
            )
            .unwrap()
        });
        scope.spawn(|| {
            append_path_rule_to_disk(&path, PathRule::new("other", PathRuleMode::Deny)).unwrap()
        });
    });
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("extra='keep' # future") && text.starts_with("# keep me"));
    let cfg = load_config_toml_file(&path).unwrap();
    assert_eq!(cfg.workspace.entries[1].alias.as_deref(), Some("new"));
    assert_eq!(cfg.primitive.path_rules[1].path, "other");
    for original in ["[broken", "[primitive]\npath_rules='wrong type'"] {
        std::fs::write(&path, original).unwrap();
        assert!(
            append_path_rule_to_disk(&path, PathRule::new("other", PathRuleMode::Deny)).is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }
}

#[test]
fn append_extra_root_appends_once() {
    let dir = TempDir::new().unwrap();
    let p = empty_config_file(&dir);
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let s = extra.to_string_lossy().into_owned();
    append_workspace_root_to_disk(&p, s.clone()).unwrap();
    let once = std::fs::read(&p).unwrap();
    append_workspace_root_to_disk(&p, s.clone()).unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), once);
    let cfg = load_config_toml_file(&p).unwrap();
    assert_eq!(cfg.workspace.workspace_roots, vec![s]);
}

#[test]
fn malformed_glob_rejected_without_rewriting_configuration() {
    let dir = TempDir::new().unwrap();
    let path = empty_config_file(&dir);
    let before = std::fs::read(&path).unwrap();
    let rule = PathRule::new("broken/*[", PathRuleMode::Deny);
    let mut cfg = load_config_toml_file(&path).unwrap();
    cfg.primitive.path_rules.push(rule.clone());
    assert!(super::super::validate_config(&cfg)
        .unwrap_err()
        .to_string()
        .contains(&rule.path));
    assert!(append_path_rule_to_disk(&path, rule).is_err());
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn literal_brace_prefix_agrees_with_runtime() {
    let dir = TempDir::new().unwrap();
    let base = dir.path().join("literal}");
    std::fs::create_dir(&base).unwrap();
    let rule = PathRule::new(base.join("*.rs").to_string_lossy(), PathRuleMode::Deny);
    rule.validate().unwrap();
    assert!(rule.matches(&base.join("main.rs")));
    assert!(!rule.matches(&base.join("main.c")));
}

#[test]
fn append_path_rule_dedupes() {
    let dir = TempDir::new().unwrap();
    let p = empty_config_file(&dir);
    let rule = PathRule {
        path: "~/.foo".to_string(),
        mode: PathRuleMode::Deny,
    };
    append_path_rule_to_disk(&p, rule.clone()).unwrap();
    append_path_rule_to_disk(&p, rule).unwrap();
    let cfg = load_config_toml_file(&p).unwrap();
    assert_eq!(cfg.primitive.path_rules.len(), 1);
}

#[test]
fn append_workspace_entry_dedupes_by_path() {
    let dir = TempDir::new().unwrap();
    let p = empty_config_file(&dir);
    let entry = WorkspaceEntry {
        path: "/tmp/proj".into(),
        alias: Some("proj".into()),
        description: None,
    };
    append_workspace_entry_to_disk(&p, entry.clone()).unwrap();
    append_workspace_entry_to_disk(&p, entry).unwrap();
    let cfg = load_config_toml_file(&p).unwrap();
    assert_eq!(cfg.workspace.entries.len(), 1);
}

#[test]
#[serial(env_lock)]
fn append_workspace_root_does_not_persist_env_merged_values() {
    struct EnvGuard(Option<String>);
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.0 {
                Some(v) => std::env::set_var("TOMCAT__LOG__LEVEL", v),
                None => std::env::remove_var("TOMCAT__LOG__LEVEL"),
            }
        }
    }

    let dir = TempDir::new().unwrap();
    let p = empty_config_file(&dir);
    let extra = dir.path().join("extra_env_guard");
    std::fs::create_dir_all(&extra).unwrap();
    let _guard = EnvGuard(std::env::var("TOMCAT__LOG__LEVEL").ok());
    std::env::set_var("TOMCAT__LOG__LEVEL", "trace");

    append_workspace_root_to_disk(&p, extra.to_string_lossy().into_owned()).unwrap();

    assert!(!std::fs::read_to_string(&p).unwrap().contains("[log]"));
    let cfg = load_config_toml_file(&p).unwrap();
    assert_eq!(
        cfg.log.level, "warn",
        "append helper should write back disk config instead of env-merged log.level"
    );
}
