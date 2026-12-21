use super::super::safety::{
    enforce_write_path_policy, reviewer_body_diff_guard, ReviewDiffDenied, SubagentKind,
    WritePathDenied,
};
use crate::core::session::AgentMode;

fn home_lock() -> &'static crate::test_support::TestLock {
    crate::test_support::home_env_lock()
}

fn orig_home() -> &'static Option<String> {
    static O: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    O.get_or_init(|| std::env::var("HOME").ok())
}

struct HomeGuard {
    path: std::path::PathBuf,
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
        match orig_home() {
            Some(h) => std::env::set_var("HOME", h),
            None => std::env::remove_var("HOME"),
        }
    }
}

fn setup_home() -> HomeGuard {
    let p = std::env::temp_dir().join(format!(
        "tomcat_safety_test_home_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(p.join(".tomcat/plans")).unwrap();
    let _ = orig_home();
    std::env::set_var("HOME", &p);
    HomeGuard { path: p }
}

#[test]
fn only_named_plans_are_editable_and_deletion_stays_local() {
    let _guard = home_lock().lock().unwrap();
    let home = setup_home();
    let local = home.path.join(".tomcat/plans/a.plan.md");
    let outside = home.path.join("docs/a.plan.md");
    for path in [&local, &outside] {
        assert!(plan_write(path, None));
        assert_eq!(
            enforce_write_path_policy(
                AgentMode::Plan,
                None,
                SubagentKind::User,
                path,
                None,
                None,
                false
            )
            .is_ok(),
            path == &local
        );
    }
    for invalid in [
        "a.md",
        "a.plan.md.bak",
        ".plan.md",
        "a.PLAN.MD",
        "dir/../a.plan.md",
        ".tomcat/plans/a.md",
    ] {
        assert!(!plan_write(&home.path.join(invalid), None), "{invalid}");
    }
    assert!(enforce_write_path_policy(
        AgentMode::Plan,
        None,
        SubagentKind::Other,
        &outside,
        None,
        None,
        true
    )
    .is_err());
}

#[test]
fn only_the_executing_file_is_protected_in_both_modes() {
    let _guard = home_lock().lock().unwrap();
    let home = setup_home();
    for dir in ["docs", ".tomcat/plans"] {
        let a = home.path.join(dir).join("a.plan.md");
        let b = a.with_file_name("b.plan.md");
        for mode in [AgentMode::Chat, AgentMode::Plan] {
            for edit in [true, false] {
                let error = enforce_write_path_policy(
                    mode,
                    Some(&a),
                    SubagentKind::User,
                    &a,
                    None,
                    None,
                    edit,
                )
                .unwrap_err();
                assert!(matches!(
                    error,
                    WritePathDenied::ExecutingPlanFilesReadOnly { .. }
                ));
                assert!(error.to_string().contains("update_plan"));
            }
            enforce_write_path_policy(mode, Some(&a), SubagentKind::User, &b, None, None, true)
                .unwrap();
        }
    }
}

#[test]
fn reviewers_are_scoped_to_the_assigned_plan_even_without_a_parent() {
    let _guard = home_lock().lock().unwrap();
    let home = setup_home();
    let assigned = crate::core::permission::gate::canonicalize_with_existing_ancestor(
        &home.path.join("review.plan.md"),
    );
    let review = |target: &str, scope| {
        enforce_write_path_policy(
            AgentMode::Chat,
            None,
            SubagentKind::PlanReviewer,
            target.as_ref(),
            None,
            scope,
            true,
        )
    };
    review("~/review.plan.md", Some(&assigned)).unwrap();
    assert!(review("~/review.plan.md", None).is_err());
    assert!(review("~/.tomcat/plans/other.plan.md", Some(&assigned)).is_err());
    assert!(matches!(
        enforce_write_path_policy(
            AgentMode::Chat,
            None,
            SubagentKind::CodeReviewer,
            &assigned,
            None,
            Some(&assigned),
            true
        ),
        Err(WritePathDenied::CodeReviewerReadOnly)
    ));
}

#[cfg(unix)]
#[test]
fn plan_aliases_cannot_redirect_writes_or_evade_execution_guard() {
    let root = project_fixture();
    let alias = root.path().join("alias.plan.md");
    let target = root.path().join("a.plan.md");
    std::os::unix::fs::symlink(&target, &alias).unwrap();
    assert!(!plan_write(&alias, None));
    std::fs::write(&target, "plan").unwrap();
    for mode in [AgentMode::Chat, AgentMode::Plan] {
        assert!(enforce_write_path_policy(
            mode,
            Some(&target),
            SubagentKind::User,
            &alias,
            None,
            None,
            true
        )
        .is_err());
    }
    std::fs::write(root.path().join("src/main.rs"), "unchanged").unwrap();
    let source_alias = root.path().join("source.plan.md");
    std::os::unix::fs::symlink(root.path().join("src/main.rs"), &source_alias).unwrap();
    assert!(!plan_write(&source_alias, None));
}

/// A project with real `.agents/{scripts,skills}` dirs, a business file, and a sibling
/// directory whose name shares the `scripts` prefix.
fn project_fixture() -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    for dir in [
        ".agents/scripts",
        ".agents/skills",
        ".agents/scripts-old",
        "src",
    ] {
        std::fs::create_dir_all(project.path().join(dir)).unwrap();
    }
    project
}

fn plan_write(target: &std::path::Path, root: Option<&std::path::Path>) -> bool {
    enforce_write_path_policy(
        AgentMode::Plan,
        None,
        SubagentKind::User,
        target,
        root,
        None,
        true,
    )
    .is_ok()
}

#[test]
fn plan_mode_allows_project_work_files_including_new_nested_dirs() {
    let _g = home_lock().lock().unwrap();
    let _home = setup_home();
    let project = project_fixture();
    let root = project.path();
    for target in [
        root.join(".agents/scripts/probe.py"),
        root.join(".agents/scripts/not/yet/created/probe.sh"),
        root.join(".agents/other/notes.md"),
        root.join(".agents/other/not/yet/created/mockup.html"),
    ] {
        assert!(
            plan_write(&target, Some(root)),
            "{} should be allowed",
            target.display()
        );
    }
}

#[test]
fn plan_mode_project_exceptions_do_not_widen_anything_else() {
    let _g = home_lock().lock().unwrap();
    let _home = setup_home();
    let project = project_fixture();
    let other = project_fixture();
    let root = project.path();
    let denied = [
        root.join("src/main.rs"),
        root.join(".agents/skills/x/SKILL.md"),
        root.join(".agents/scripts-old/probe.py"),
        root.join(".agents/scripts"),
        root.join(".agents/scripts/../../src/main.rs"),
        root.join(".agents/mcp.json"),
        other.path().join(".agents/scripts/probe.py"),
        root.join(".agents/other-old/notes.md"),
        root.join(".agents/other"),
        root.join(".agents/other/../../src/main.rs"),
        other.path().join(".agents/other/notes.md"),
    ];
    for target in &denied {
        assert!(
            !plan_write(target, Some(root)),
            "{} must stay denied",
            target.display()
        );
    }
    // Without a session project root the exception does not exist.
    assert!(!plan_write(&root.join(".agents/scripts/probe.py"), None));
    assert!(!plan_write(&root.join(".agents/other/notes.md"), None));
    // Reviewers never get it, even when a root is passed.
    let target = root.join(".agents/other/notes.md");
    for subagent in [SubagentKind::PlanReviewer, SubagentKind::CodeReviewer] {
        assert!(enforce_write_path_policy(
            AgentMode::Plan,
            None,
            subagent,
            &target,
            Some(root),
            None,
            true
        )
        .is_err());
    }
}

#[cfg(unix)]
#[test]
fn plan_mode_rejects_work_dirs_or_entries_linking_out_of_project() {
    let _g = home_lock().lock().unwrap();
    let _home = setup_home();
    let outside = tempfile::tempdir().unwrap();

    // `.agents/scripts` itself is a link to somewhere else.
    let linked_root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(linked_root.path().join(".agents")).unwrap();
    std::os::unix::fs::symlink(outside.path(), linked_root.path().join(".agents/scripts")).unwrap();
    assert!(!plan_write(
        &linked_root.path().join(".agents/scripts/probe.py"),
        Some(linked_root.path())
    ));

    std::os::unix::fs::symlink(outside.path(), linked_root.path().join(".agents/other")).unwrap();
    assert!(!plan_write(
        &linked_root.path().join(".agents/other/nested/notes.md"),
        Some(linked_root.path())
    ));

    // A link inside a work dir must not grant writes elsewhere.
    let project = project_fixture();
    let root = project.path();
    std::os::unix::fs::symlink(root.join("src"), root.join(".agents/scripts/src-link")).unwrap();
    assert!(!plan_write(
        &root.join(".agents/scripts/src-link/main.rs"),
        Some(root)
    ));
    let other = root.join(".agents/other");
    std::fs::create_dir(&other).unwrap();
    std::os::unix::fs::symlink(root.join("src"), other.join("src-link")).unwrap();
    assert!(!plan_write(
        &other.join("src-link/nested/notes.md"),
        Some(root)
    ));
    std::os::unix::fs::symlink(outside.path().join("missing"), other.join("dangling")).unwrap();
    assert!(!plan_write(&other.join("dangling"), Some(root)));
}

const SAMPLE_PLAN: &str =
    "---\nplan_id: x\ngoal: sample\n---\n## Goal\n\ngoal\n\n## Draft\n\ndraft\n\n## Notes\n\nnote\n\n## Todos Board\n\nboard\n";

#[test]
fn reviewer_body_diff_guard_allows_goal_change() {
    let new = SAMPLE_PLAN.replace("## Goal\n\ngoal", "## Goal\n\nupdated goal");
    reviewer_body_diff_guard(SAMPLE_PLAN, &new).expect("改正文应放行");
}

#[test]
fn reviewer_body_diff_guard_allows_todos_board_change() {
    let new = SAMPLE_PLAN.replace("board", "rewritten board");
    reviewer_body_diff_guard(SAMPLE_PLAN, &new).expect("改正文应放行");
}

#[test]
fn reviewer_body_diff_guard_rejects_frontmatter_change() {
    let new = SAMPLE_PLAN.replace("plan_id: x", "plan_id: y");
    let err = reviewer_body_diff_guard(SAMPLE_PLAN, &new).expect_err("改 frontmatter 应被拒");
    assert!(matches!(err, ReviewDiffDenied::FrontmatterTouched));
}

#[test]
fn reviewer_body_diff_guard_still_protects_crlf_plans() {
    let crlf = SAMPLE_PLAN.replace('\n', "\r\n");
    let body_edit = crlf.replace("board", "rewritten board");
    reviewer_body_diff_guard(&crlf, &body_edit).expect("改 CRLF plan 正文应放行");
    reviewer_body_diff_guard(&crlf, SAMPLE_PLAN).expect("只换行风格变化不算改 frontmatter");

    let fm_edit = crlf.replace("plan_id: x", "plan_id: y");
    let err =
        reviewer_body_diff_guard(&crlf, &fm_edit).expect_err("改 CRLF plan 的 frontmatter 应被拒");
    assert!(matches!(err, ReviewDiffDenied::FrontmatterTouched));
}
