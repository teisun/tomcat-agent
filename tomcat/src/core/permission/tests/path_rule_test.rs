//! `PathRule::matches` 行为：含/不含 glob、路径前缀、`~` 展开。

use crate::core::permission::path_rule::PathRule;
use crate::core::permission::types::PathRuleMode;
use std::path::PathBuf;

#[test]
fn prefix_rule_matches_subpath() {
    let r = PathRule::new("/etc", PathRuleMode::Deny);
    assert!(r.matches(&PathBuf::from("/etc/passwd")));
    assert!(r.matches(&PathBuf::from("/etc")));
    assert!(!r.matches(&PathBuf::from("/etcd/data")));
}

#[test]
fn glob_rule_matches_globset() {
    let r = PathRule::new("/tmp/agents/*/sessions/**", PathRuleMode::Readonly);
    assert!(r.has_glob());
    assert!(r.matches(&PathBuf::from("/tmp/agents/main/sessions/abc.jsonl")));
    assert!(!r.matches(&PathBuf::from("/tmp/agents/main/audit/abc.jsonl")));
}

#[test]
fn tilde_expansion_no_glob() {
    let _home_lock = crate::test_support::home_env_lock().lock().unwrap();
    let r = PathRule::new("~/some/dir", PathRuleMode::Deny);
    let expanded = r.expanded_path().expect("expand");
    let home = crate::infra::platform::home_dir().expect("home");
    assert!(expanded.starts_with(&home.to_string_lossy().to_string()));
}

#[test]
fn backslash_tilde_glob_expands_only_where_backslash_is_a_separator() {
    let home = tempfile::tempdir().unwrap();
    let _home = crate::test_support::HomeOverride::new(home.path());
    let r = PathRule::new(r"~\.ssh\*", PathRuleMode::Deny);
    let key = home.path().join(".ssh").join("id_rsa");
    assert_eq!(r.matches(&key), cfg!(windows));
}

#[cfg(unix)]
#[test]
fn compiled_rules_refresh_aliases_without_recompiling_globs() {
    use crate::core::permission::{CompiledPathRule, SessionPathRules};
    use std::{fs, os::unix::fs::symlink};
    let home = tempfile::tempdir().unwrap();
    let _home = crate::test_support::HomeOverride::new(home.path());
    let root = crate::infra::platform::canonicalize(home.path()).unwrap();
    for name in ["old", "new"] {
        fs::create_dir(root.join(name)).unwrap();
    }
    let link = root.join("alias");
    symlink(root.join("old"), &link).unwrap();
    let session = SessionPathRules::new();
    for pattern in ["~/alias/missing", "~/alias/[ab]/file*.txt"] {
        session.add(PathRule::new(pattern, PathRuleMode::Readonly));
    }
    let check = |expected: &str, other: &str| {
        for (rule, suffix) in session
            .compiled()
            .into_iter()
            .map(CompiledPathRule::refreshed)
            .zip(["missing/child", "b/file42.txt"])
        {
            assert!(rule.matches_canonical(&root.join(expected).join(suffix)));
            assert!(!rule.matches_canonical(&root.join(other).join(suffix)));
        }
    };
    check("old", "new");
    fs::remove_file(&link).unwrap();
    symlink(root.join("new"), link).unwrap();
    check("new", "old");
}

#[cfg(windows)]
#[test]
fn windows_builtin_globs_match_backslash_targets_ignoring_case() {
    let home = tempfile::tempdir().unwrap();
    let _home = crate::test_support::HomeOverride::new(home.path());
    let rules = crate::core::permission::builtin_default_rules();
    let hits = |target: PathBuf, mode: PathRuleMode| {
        rules
            .iter()
            .any(|rule| rule.mode == mode && rule.matches(&target))
    };

    let agent = home.path().join(r".tomcat\agents\main");
    assert!(hits(
        agent.join(r"sessions\a.jsonl"),
        PathRuleMode::Readonly
    ));
    assert!(hits(
        agent.join(r"agent\AUTH-PROFILES-x.JSON"),
        PathRuleMode::Deny
    ));
    assert!(!hits(agent.join(r"notes\a.md"), PathRuleMode::Readonly));
}
