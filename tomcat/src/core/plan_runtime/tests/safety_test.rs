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
fn plan_mode_rejects_writes_outside_plans_dir() {
    let _g = home_lock().lock().unwrap();
    let _home = setup_home();
    let outside = std::path::PathBuf::from("/tmp/foo.txt");
    let err =
        enforce_write_path_policy(AgentMode::Plan, false, SubagentKind::Other, &outside, None)
            .expect_err("PLAN 期写 plans/ 外路径应拒");
    assert!(matches!(err, WritePathDenied::PlanModeOnlyPlanFiles { .. }));
}

#[test]
fn plan_mode_allows_writes_inside_plans_dir() {
    let _g = home_lock().lock().unwrap();
    let home = setup_home();
    let target = home.path.join(".tomcat/plans/foo.plan.md");
    enforce_write_path_policy(AgentMode::Plan, false, SubagentKind::Other, &target, None)
        .expect("PLAN 期写 plans/ 内 .md 应放行");
}

#[test]
fn exec_mode_rejects_writes_to_any_plans_dir_file() {
    let _g = home_lock().lock().unwrap();
    let home = setup_home();
    let target = home.path.join(".tomcat/plans/foo.plan.md");
    let err = enforce_write_path_policy(AgentMode::Chat, true, SubagentKind::Other, &target, None)
        .expect_err("EXEC 期写任何 plans/ 路径都应拒");
    assert!(matches!(
        err,
        WritePathDenied::ExecutingPlanFilesReadOnly { .. }
    ));
}

#[test]
fn executing_plan_write_denial_describes_lifecycle_and_keeps_update_plan_hint() {
    let _g = home_lock().lock().unwrap();
    let home = setup_home();
    let target = home.path.join(".tomcat/plans/foo.plan.md");
    let err = enforce_write_path_policy(AgentMode::Chat, true, SubagentKind::Other, &target, None)
        .expect_err("an executing plan must reject raw writes");
    let message = err.to_string();
    assert!(!message.contains("EXEC"));
    assert!(message.contains("While a plan is executing"));
    assert!(message.contains("update_plan"));
}

#[test]
fn exec_mode_allows_writes_outside_plans_dir() {
    let _g = home_lock().lock().unwrap();
    let _home = setup_home();
    let outside = std::path::PathBuf::from("/tmp/foo.txt");
    enforce_write_path_policy(AgentMode::Chat, true, SubagentKind::Other, &outside, None)
        .expect("EXEC 期写 plans/ 外路径应放行");
}

#[test]
fn chat_mode_does_not_restrict() {
    let _g = home_lock().lock().unwrap();
    let _home = setup_home();
    let outside = std::path::PathBuf::from("/tmp/foo.txt");
    enforce_write_path_policy(AgentMode::Chat, false, SubagentKind::Other, &outside, None)
        .expect("CHAT 期不做路径限制");
}

#[test]
fn old_plan_state_equivalents_preserve_the_raw_write_guard_matrix() {
    let _g = home_lock().lock().unwrap();
    let home = setup_home();
    let plan_path = home.path.join(".tomcat/plans/plan.plan.md");
    let outside_path = home.path.join("workspace/source.rs");
    let cases = [
        ("chat", AgentMode::Chat, false, &plan_path, true),
        ("planning-plan", AgentMode::Plan, false, &plan_path, true),
        (
            "planning-workspace",
            AgentMode::Plan,
            false,
            &outside_path,
            false,
        ),
        ("executing-plan", AgentMode::Chat, true, &plan_path, false),
        (
            "executing-workspace",
            AgentMode::Chat,
            true,
            &outside_path,
            true,
        ),
        ("pending", AgentMode::Chat, false, &plan_path, true),
        ("completed", AgentMode::Chat, false, &plan_path, true),
    ];

    for (old_state, mode, executing, path, allowed) in cases {
        assert_eq!(
            enforce_write_path_policy(mode, executing, SubagentKind::Other, path, None).is_ok(),
            allowed,
            "{old_state} equivalent must preserve its raw-write decision for {}",
            path.display()
        );
    }
}

#[test]
fn reviewer_subagent_must_target_plan_files() {
    let _g = home_lock().lock().unwrap();
    let _home = setup_home();
    let outside = std::path::PathBuf::from("/tmp/foo.txt");
    let err = enforce_write_path_policy(
        AgentMode::Chat,
        false,
        SubagentKind::PlanReviewer,
        &outside,
        None,
    )
    .expect_err("reviewer 不能写 plans/ 外路径");
    assert!(matches!(err, WritePathDenied::ReviewerOnlyPlanFiles));
}

#[test]
fn reviewer_subagent_allows_tilde_expanded_plan_file() {
    let _g = home_lock().lock().unwrap();
    let _home = setup_home();
    let target = std::path::PathBuf::from("~/.tomcat/plans/foo.plan.md");
    enforce_write_path_policy(
        AgentMode::Chat,
        false,
        SubagentKind::PlanReviewer,
        &target,
        None,
    )
    .expect("reviewer 应接受 ~ 展开的 plans 路径");
}

#[test]
fn code_reviewer_is_always_read_only() {
    let _g = home_lock().lock().unwrap();
    let _home = setup_home();
    let target = std::path::PathBuf::from("/tmp/foo.txt");
    let err = enforce_write_path_policy(
        AgentMode::Chat,
        false,
        SubagentKind::CodeReviewer,
        &target,
        None,
    )
    .expect_err("code reviewer 任意写路径都应拒绝");
    assert!(matches!(err, WritePathDenied::CodeReviewerReadOnly));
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
    enforce_write_path_policy(AgentMode::Plan, false, SubagentKind::Other, target, root).is_ok()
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
        assert!(
            enforce_write_path_policy(AgentMode::Plan, false, subagent, &target, Some(root))
                .is_err()
        );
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
