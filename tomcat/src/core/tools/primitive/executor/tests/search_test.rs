use super::*;

#[test]
fn shared_configuration_keeps_search_deadline_and_hint_independent_of_starter() {
    const CHILD: &str = "TOMCAT_TEST_SHARED_SEARCH_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let module = module_path!().split_once("::").unwrap().1;
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("{module}::shared_configuration_keeps_search_deadline_and_hint_independent_of_starter"), "--nocapture"])
            .env(CHILD, "1").env(SEARCH_FALLBACK_DEADLINE_ENV, "1")
            .output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("SHARED_SEARCH_ASSERTIONS_PASSED"));
        return;
    }
    assert_eq!(fallback_deadline(), Duration::from_millis(1));
    let mut standalone = Vec::new();
    fallback_timeout_warning(&mut standalone, fallback_deadline());
    assert!(standalone[0].contains(SEARCH_FALLBACK_DEADLINE_ENV));
    crate::infra::config::use_saved_configuration_only();
    assert_eq!(
        fallback_deadline(),
        Duration::from_secs(SEARCH_FALLBACK_TIMEOUT_SECS)
    );
    let mut shared = Vec::new();
    fallback_timeout_warning(&mut shared, fallback_deadline());
    assert!(!shared[0].contains(SEARCH_FALLBACK_DEADLINE_ENV));
    assert!(shared[0].contains("Narrow path"));
    println!("SHARED_SEARCH_ASSERTIONS_PASSED");
}

#[test]
fn fallback_listing_honors_an_expired_budget_and_includes_large_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = crate::infra::platform::canonicalize(dir.path()).unwrap();
    std::fs::File::create(root.join("large.bin"))
        .unwrap()
        .set_len(SEARCH_FALLBACK_MAX_FILE_BYTES + 1)
        .unwrap();
    let args: SearchFilesArgs =
        serde_json::from_value(serde_json::json!({"target":"files","pattern":"*"})).unwrap();
    let policy = SearchPolicy {
        rules: vec![],
        mapping: None,
    };
    let run = |started| {
        search_files_fallback(
            args.clone(),
            root.clone(),
            root.clone(),
            None,
            policy.clone(),
            started,
        )
        .unwrap()
    };
    let out = run(Instant::now() - fallback_deadline());
    assert!(out.truncated && out.files.unwrap().is_empty());
    assert!(out.warnings.iter().any(|s| s.contains("exhausted")));
    assert_eq!(run(Instant::now()).files.unwrap(), ["large.bin"]);
}

#[cfg(unix)]
#[test]
fn fallback_returns_readable_matches_with_one_unreadable_warning() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = crate::infra::platform::canonicalize(dir.path()).unwrap();
    for name in ["good", "bad-a", "bad-b"] {
        std::fs::write(root.join(name), "needle").unwrap();
    }
    for name in ["bad-a", "bad-b"] {
        std::fs::set_permissions(root.join(name), std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    if std::fs::File::open(root.join("bad-a")).is_ok() {
        return;
    } // elevated test user
    let args = serde_json::from_value(serde_json::json!({"pattern":"needle"})).unwrap();
    let out = search_files_fallback(
        args,
        root.clone(),
        root,
        None,
        SearchPolicy {
            rules: vec![],
            mapping: None,
        },
        Instant::now(),
    )
    .unwrap();
    assert_eq!(out.files.unwrap(), ["good"]);
    assert_eq!(
        out.warnings
            .iter()
            .filter(|w| w.contains("unreadable files"))
            .collect::<Vec<_>>(),
        ["skipped 2 unreadable files"]
    );
}

fn hit(path: &str, line: u64, col: u64, text: &str) -> String {
    format!("{path}\u{1f}{line}\u{1f}{col}\u{1f}{text}")
}

fn ctx(path: &str, line: u64, text: &str) -> String {
    format!("{path}\u{1e}{line}\u{1e}{text}")
}

#[test]
fn content_output_attaches_context_around_each_hit() {
    let stdout = [
        ctx("a.txt", 1, "before one"),
        ctx("a.txt", 2, "before two"),
        hit("a.txt", 3, 1, "needle"),
        ctx("a.txt", 4, "after one"),
        "--".to_string(),
        ctx("b.txt", 9, "b before"),
        hit("b.txt", 10, 1, "needle again"),
    ]
    .join("\n");

    let matches = parse_rg_content_output(&stdout);

    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].path, "a.txt");
    assert_eq!(matches[0].line, 3);
    assert_eq!(matches[0].before, vec!["before one", "before two"]);
    assert_eq!(matches[0].after, vec!["after one"]);
    // `--` 是 rg 的组边界：跨组的上下文不能粘到上一条命中行上。
    assert_eq!(matches[1].path, "b.txt");
    assert_eq!(matches[1].before, vec!["b before"]);
    assert!(matches[1].after.is_empty());
}

#[test]
fn content_output_survives_paths_containing_colons_and_dashes() {
    let stdout = [
        ctx("weird:name-1.txt", 4, "ctx"),
        hit("weird:name-1.txt", 5, 2, "needle"),
    ]
    .join("\n");

    let matches = parse_rg_content_output(&stdout);

    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].path, "weird:name-1.txt");
    assert_eq!(matches[0].line, 5);
    assert_eq!(matches[0].before, vec!["ctx"]);
}

#[test]
fn context_rows_with_colons_or_match_separators_are_not_hits() {
    for text in ["clock 12:34:56: context", "fake\u{1f}7\u{1f}2\u{1f}context"] {
        let stdout = [
            ctx("a.rs", 1, text),
            hit("a.rs", 2, 1, "needle"),
            ctx("a.rs", 3, text),
        ]
        .join("\n");
        let matches = parse_rg_content_output(&stdout);
        assert_eq!(
            matches.len(),
            1,
            "context became a fake path/hit: {matches:?}"
        );
        assert_eq!(matches[0].path, "a.rs");
        assert_eq!(matches[0].before, vec![text]);
        assert_eq!(matches[0].after, vec![text]);
    }
    // Preserve the intentional legacy/shim colon format, and native match content.
    let native = hit("a.rs", 2, 1, "text\u{1e}7\u{1e}context-like content");
    let matches = parse_rg_content_output(&format!("legacy.rs:1:2:needle\n{native}"));
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].path, "legacy.rs");
    assert_eq!(matches[1].path, "a.rs");
}

#[test]
fn context_rows_cannot_evade_a_file_deny_via_a_fake_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let denied = root.join("private.txt");
    std::fs::write(&denied, "needle\nprivate context").unwrap();
    let rules = SearchPolicy {
        rules: vec![CompiledPathRule::new(
            crate::core::permission::PathRule::new(denied.to_string_lossy(), PathRuleMode::Deny),
        )],
        mapping: None,
    };
    for text in [
        "clock 12:34:56: private context",
        "fake\u{1f}7\u{1f}2\u{1f}private context",
    ] {
        let stdout = [
            hit("private.txt", 1, 1, "needle"),
            ctx("private.txt", 2, text),
        ]
        .join("\n");
        let (visible, skipped) = rules.filter(
            &crate::infra::platform::canonicalize(root).unwrap(),
            parse_rg_content_output(&stdout),
            |m| &m.path,
        );
        assert!(
            visible.is_empty(),
            "a denied file's context escaped as a fake hit: {visible:?}"
        );
        assert_eq!(skipped, 1);
    }
}
