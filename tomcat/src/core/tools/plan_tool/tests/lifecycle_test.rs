use fs2::FileExt;

use super::common::*;
use crate::core::plan_runtime::{ActivePlan, ControlSnapshot, ProgressSource};

#[tokio::test]
async fn custom_file_survives_stop_resume_and_same_id_default_file() {
    use crate::core::plan_runtime::{Answer, AskQuestionResult, MockAskQuestionPanel};
    use crate::core::tools::plan_tool::{mode_switch, start_plan};
    let _guard = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new_with_session_id("project", "sid");
    let consent = || {
        AskQuestionResult::answered(vec![Answer {
            question_id: "mode-switch".into(),
            option_ids: vec!["switch".into()],
            custom_text: None,
            skipped: false,
            picked_recommended: false,
        }])
    };
    rt.attach_ask_question_panel(std::sync::Arc::new(MockAskQuestionPanel::new(vec![
        consent(),
        consent(),
    ])));
    let switch = |mode: &'static str| {
        let rt = rt.clone();
        async move {
            mode_switch::execute(
                &rt,
                &serde_json::json!({"mode":mode}),
                Default::default(),
                None,
            )
            .await
            .unwrap()
        }
    };
    assert_eq!(switch("plan").await["changed"], true);
    let mut args = good_args_with_todo();
    args.path = Some(
        home.join("docs/custom.plan.md")
            .to_string_lossy()
            .into_owned(),
    );
    let out = create_plan::execute(&rt, args).unwrap();
    let id = out["plan_id"].as_str().unwrap();
    let external = rt.active_plan_path().unwrap();
    let default = write_disk_plan(id, PlanFileState::Planning);
    let before = std::fs::read(&default).unwrap();
    assert_eq!(switch("chat").await["changed"], true);
    assert!(rt.executing_plan_id().is_none());
    let start = |rt: std::sync::Arc<PlanRuntime>| async move {
        let path = start_plan::resolve_target_plan_path(
            &rt,
            &start_plan::StartPlanArgs {
                plan_id: None,
                path: None,
            },
        )
        .unwrap();
        start_plan::execute_at_path(&rt, path, Default::default(), None, false)
            .await
            .unwrap();
    };
    start(rt.clone()).await;
    assert_eq!(rt.park_executing_plan().unwrap().as_deref(), Some(id));
    let resume = || {
        let restored = PlanRuntime::new_with_session_id("project", "sid");
        restored.set_max_code_review_rounds(0);
        restored
            .attach_from_resume_state(ResumeControlState {
                seen_plan_current: true,
                mode: Some(AgentMode::Chat),
                active_plan: rt.active_plan(),
            })
            .unwrap();
        restored
    };
    let restored = resume();
    start(restored.clone()).await;
    let update = update_plan::UpdatePlanArgs::from_json(&serde_json::json!({
        "plan_id":id, "path":default, "ops":[{"kind":"set_status","id":"t1","status":"completed"}]
    }))
    .unwrap();
    update_plan::execute(&restored, update).await.unwrap();
    assert_eq!(
        read_plan(&external).unwrap().frontmatter.state,
        PlanFileState::Completed
    );
    std::fs::rename(&external, home.join("moved.plan.md")).unwrap();
    assert!(resume().active_plan().is_none());
    assert_eq!(std::fs::read(default).unwrap(), before);
    cleanup_home(&home);
}

#[cfg(unix)]
#[tokio::test]
async fn plan_tools_keep_one_binding_through_a_directory_symlink() {
    use crate::core::tools::plan_tool::start_plan::{self, StartPlanArgs};
    use std::os::unix::fs::symlink;

    let _guard = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new("aliases");
    rt.enter_plan().unwrap();
    std::fs::create_dir(home.join("docs")).unwrap();
    symlink(home.join("docs"), home.join("alias")).unwrap();
    let alias = "~/alias/nested/shared.plan.md";
    let mut args = good_args_with_todo();
    args.path = Some(alias.into());
    let created = create_plan::execute(&rt, args).unwrap();
    let target =
        crate::infra::platform::canonicalize(&home.join("docs/nested/shared.plan.md")).unwrap();
    assert_eq!(rt.active_plan_path().as_ref(), Some(&target));

    let update = update_plan::UpdatePlanArgs::from_json(&serde_json::json!({
        "path":alias, "ops":[{"kind":"upsert","id":"t1","content":"revised"}]
    }))
    .unwrap();
    let updated = update_plan::execute(&rt, update).await.unwrap();
    assert_eq!(updated["path"], created["path"]);
    assert_eq!(rt.active_plan_path().as_ref(), Some(&target));
    let start = StartPlanArgs {
        plan_id: None,
        path: Some(alias.into()),
    };
    assert_eq!(
        start_plan::resolve_target_plan_path(&rt, &start).unwrap(),
        target
    );
    assert_eq!(
        read_plan(&target).unwrap().frontmatter.todos[0].content,
        "revised"
    );
    cleanup_home(&home);
}

#[tokio::test]
async fn same_project_plan_handoff_keeps_one_file_and_excludes_the_old_planner() {
    use crate::core::tools::plan_tool::start_plan::{self, StartPlanArgs};
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let planner = PlanRuntime::new_with_session_id("shared-project", "planner");
    let plan_id = fresh_planning_plan(&planner);
    let path = plan_path_for_id(&plan_id).unwrap();
    // Handoff may start from the path; identity still comes from that same file.
    let approved = read_plan(&path).unwrap();
    let coder = PlanRuntime::new_with_session_id("shared-project", "coder");
    coder.set_max_code_review_rounds(0);
    let target = start_plan::resolve_target_plan_path(
        &coder,
        &StartPlanArgs {
            path: None,
            plan_id: Some(approved.frontmatter.plan_id.clone()),
        },
    )
    .unwrap();
    assert_eq!(target, path);
    let started = start_plan::execute_at_path(&coder, target, Default::default(), None, false)
        .await
        .unwrap();
    assert_eq!(started["started"], true);
    let progress = |status| update_plan::UpdatePlanArgs {
        plan_id: Some(plan_id.clone()),
        path: None,
        replace: false,
        ops: vec![update_plan::UpdateOp::SetStatus {
            id: "t1".into(),
            content: None,
            status,
        }],
    };
    update_plan::execute(&coder, progress(TodoStatus::InProgress))
        .await
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        update_plan::execute(&planner, progress(TodoStatus::Completed)).await,
        Err(ToolError::CrossSessionDenied(_))
    ));
    let resumed_planner = PlanRuntime::new_with_session_id("shared-project", "planner");
    let resume_events = capture_plan_current(&resumed_planner);
    resumed_planner
        .attach_from_resume_state(ResumeControlState {
            seen_plan_current: true,
            mode: Some(AgentMode::Plan),
            active_plan: Some(ActivePlan::from_file(path.clone(), &approved)),
        })
        .unwrap();
    assert_eq!(resumed_planner.mode(), AgentMode::Plan);
    assert!(resumed_planner.active_plan().is_none());
    assert!(resumed_planner.park_executing_plan().unwrap().is_none());
    assert_eq!(
        resume_events.lock().as_slice(),
        &[serde_json::json!({
            "event": "plan.current", "path": null, "reason": "resume_plan_owned_elsewhere"
        })]
    );
    // /restore on the still-live planner is another cache entry point.
    let restore_events = capture_plan_current(&planner);
    assert!(planner.sync_active_plan_from_disk().unwrap().is_none());
    assert_eq!(
        restore_events.lock().as_slice(),
        &[serde_json::json!({
            "event": "plan.current", "path": null, "reason": "restore_plan_owned_elsewhere"
        })]
    );
    assert!(planner.park_executing_plan().unwrap().is_none());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // After the clear, a successful save binds B and records the replacement.
    let replacement = write_disk_plan("replacement-b", PlanFileState::Planning);
    update_plan::execute(
        &resumed_planner,
        serde_json::from_value(serde_json::json!({
            "plan_id": "replacement-b",
            "ops": [{"kind":"upsert", "id":"step1", "content":"edited B"}]
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        resumed_planner.active_plan_path().as_ref(),
        Some(&replacement)
    );
    {
        let events = resume_events.lock();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1]["plan_id"], "replacement-b");
        assert_eq!(events[1]["state"], "planning");
    }
    let mut legacy = read_plan(&path).unwrap();
    let unidentified = PlanRuntime::new("shared-project");
    assert!(
        !unidentified.owns_executing_plan(&legacy),
        "an absent current session ID cannot fall back past an explicit owner"
    );
    legacy.frontmatter.session_id = None;
    assert!(unidentified.owns_executing_plan(&legacy));
    assert!(resumed_planner.owns_executing_plan(&legacy));
    assert!(
        !PlanRuntime::new_with_session_id("other-project", "planner").owns_executing_plan(&legacy)
    );
    assert_eq!(
        coder.park_executing_plan().unwrap().as_deref(),
        Some(plan_id.as_str())
    );
    let next = PlanRuntime::new_with_session_id("shared-project", "next-coder");
    next.set_max_code_review_rounds(0);
    start_plan::execute_at_path(&next, path.clone(), Default::default(), None, false)
        .await
        .unwrap();
    assert_eq!(
        read_plan(&path).unwrap().frontmatter.todos[0].status,
        TodoStatus::InProgress
    );
    update_plan::execute(
        &next,
        update_plan::UpdatePlanArgs {
            plan_id: Some(plan_id.clone()),
            path: None,
            replace: false,
            ops: ["t1", "t2"]
                .into_iter()
                .map(|id| update_plan::UpdateOp::SetStatus {
                    id: id.into(),
                    content: None,
                    status: TodoStatus::Completed,
                })
                .collect(),
        },
    )
    .await
    .unwrap();
    let finished = read_plan(&path).unwrap();
    assert_eq!(finished.frontmatter.plan_id, plan_id);
    assert_eq!(finished.frontmatter.state, PlanFileState::Completed);
    assert_eq!(
        finished.frontmatter.session_id.as_deref(),
        Some("next-coder")
    );
    assert_eq!(finished.frontmatter.goal, approved.frontmatter.goal);
    cleanup_home(&home);
}

#[test]
fn cancel_token_demotes_executing_to_pending() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new("session-a");
    write_disk_plan("cancellable", PlanFileState::Planning);
    rt.build_plan("cancellable", None, false).unwrap();
    assert_eq!(rt.mode(), AgentMode::Chat);

    let demoted = rt.park_executing_plan().unwrap();
    assert_eq!(demoted.as_deref(), Some("cancellable"));
    assert_eq!(rt.mode(), AgentMode::Chat);
    assert_eq!(rt.executing_plan_id(), None);
    assert_eq!(rt.active_plan().unwrap().id, "cancellable");

    let plan = read_plan(&plan_path_for_id("cancellable").unwrap()).unwrap();
    assert!(matches!(plan.frontmatter.state, PlanFileState::Pending));
    cleanup_home(&home);
}

#[test]
fn restore_preserves_in_progress_unknown_legacy_todos() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let path = plan_path_for_id("legacy_review").unwrap();
    std::fs::write(
        &path,
        "---\nplan_id: legacy_review\ngoal: g\nstate: executing\nsession_key: session-a\nsession_id: sid-session-a\ncreated_at: t\nschema_version: 1\ntodos:\n  - id: gate-review\n    content: \"[gate] review\"\n    status: in_progress\n    kind: gate_code_review\n  - id: gate-acceptance\n    content: \"[gate] Acceptance\"\n    status: in_progress\n    kind: gate_acceptance\n---\n",
    )
    .unwrap();
    let rt = PlanRuntime::new("session-a");
    rt.attach_from_resume_state(ResumeControlState {
        seen_plan_current: true,
        mode: Some(AgentMode::Chat),
        active_plan: Some(ActivePlan::from_file(
            path.clone(),
            &read_plan(&path).unwrap(),
        )),
    })
    .unwrap();

    let persisted = read_plan(&path).unwrap();
    assert!(persisted
        .frontmatter
        .todos
        .iter()
        .all(|todo| todo.status == TodoStatus::InProgress));
    assert!(persisted
        .frontmatter
        .todos
        .iter()
        .all(|todo| todo.kind == TodoKind::Unknown));
    cleanup_home(&home);
}

#[test]
fn stopping_does_not_rewrite_a_completed_plan() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new("session-a");
    write_disk_plan("stop-late", PlanFileState::Planning);
    rt.build_plan("stop-late", None, false).unwrap();
    let path = plan_path_for_id("stop-late").unwrap();
    let mut completed = read_plan(&path).unwrap();
    completed.frontmatter.state = PlanFileState::Completed;
    write_plan(&path, &completed, 2000).unwrap();
    let events = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let copy = events.clone();
    rt.attach_transcript_appender(std::sync::Arc::new(move |event| {
        copy.lock().push(event);
        Ok(())
    }));
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    assert_eq!(rt.park_executing_plan().unwrap(), None);
    assert_eq!(rt.active_plan().unwrap().state, PlanFileState::Completed);
    assert_eq!(
        read_plan(&path).unwrap().frontmatter.state,
        PlanFileState::Completed
    );
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        before
    );
    assert!(events.lock().is_empty());
    cleanup_home(&home);
}

#[test]
fn stopping_after_handoff_clears_the_old_executing_binding() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new_with_session_id("project", "old-owner");
    let path = write_disk_plan("handed-off", PlanFileState::Planning);
    rt.build_plan("handed-off", Some("old-owner".into()), false)
        .unwrap();
    let mut transferred = read_plan(&path).unwrap();
    transferred.frontmatter.session_id = Some("new-owner".into());
    write_plan(&path, &transferred, 2_000).unwrap();
    let before = std::fs::read(&path).unwrap();
    let events = capture_plan_current(&rt);
    assert_eq!(rt.park_executing_plan().unwrap(), None);
    assert!(rt.active_plan().is_none());
    assert_eq!(events.lock()[0]["path"], serde_json::Value::Null);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    cleanup_home(&home);
}

#[test]
fn cancel_outside_exec_is_noop() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new("session-a");
    assert!(rt.park_executing_plan().unwrap().is_none());

    rt.enter_plan().unwrap();
    assert!(rt.park_executing_plan().unwrap().is_none());
    assert_eq!(rt.mode(), AgentMode::Plan);
    cleanup_home(&home);
}

#[test]
fn attach_cancel_hook_rebinds_replaces_old_token() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new("session-a");
    let first = tokio_util::sync::CancellationToken::new();
    rt.attach_cancel_hook(first.clone());
    let cur = rt.current_cancel_token().expect("有 token");
    assert!(!cur.is_cancelled());

    let second = tokio_util::sync::CancellationToken::new();
    rt.attach_cancel_hook(second.clone());
    let cur2 = rt.current_cancel_token().expect("有 token");
    first.cancel();
    assert!(!cur2.is_cancelled(), "上一轮 cancel 不应影响新 token");
    second.cancel();
    let cur3 = rt.current_cancel_token().expect("有 token");
    assert!(cur3.is_cancelled());
    cleanup_home(&home);
}

#[test]
fn concurrent_write_plan_serialized_by_lock() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let path = plan_path_for_id("hot_plan").unwrap();
    let base = PlanFile {
        frontmatter: PlanFileFrontmatter {
            plan_id: "hot_plan".into(),
            goal: "concurrent".into(),
            state: PlanFileState::Planning,
            session_key: None,
            session_id: None,
            created_at: "2026-05-19T00:00:00Z".into(),
            schema_version: 1,
            todos: vec![],
            code_review_pass: false,
            code_review_rounds: 0,
            code_review_open_findings: Vec::new(),
            code_review_disputed_findings: Vec::new(),
            code_review_handoff: false,
            code_review_handoff_acknowledged: false,
            code_review_residual_findings: Vec::new(),
            unknown: Default::default(),
        },
        body: "## seed\n".into(),
    };
    write_plan(&path, &base, 2000).unwrap();

    let p1 = path.clone();
    let p2 = path.clone();
    let h1 = std::thread::spawn(move || {
        for i in 0..5 {
            let mut plan = read_plan(&p1).unwrap();
            plan.frontmatter.todos = vec![TodoItem {
                id: format!("t{i}-a"),
                content: format!("a-{i}"),
                status: TodoStatus::Pending,
                evidence: Vec::new(),
                kind: Default::default(),
            }];
            write_plan(&p1, &plan, 2000).unwrap();
        }
    });
    let h2 = std::thread::spawn(move || {
        for i in 0..5 {
            let mut plan = read_plan(&p2).unwrap();
            plan.frontmatter.todos = vec![TodoItem {
                id: format!("t{i}-b"),
                content: format!("b-{i}"),
                status: TodoStatus::Pending,
                evidence: Vec::new(),
                kind: Default::default(),
            }];
            write_plan(&p2, &plan, 2000).unwrap();
        }
    });
    h1.join().unwrap();
    h2.join().unwrap();
    let final_plan = read_plan(&path).expect("最终态可解析");
    validate_frontmatter_invariants(&final_plan.frontmatter).expect("最终态合法");
    cleanup_home(&home);
}

#[test]
fn cancel_token_releases_plan_lock() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::with_lock_timeout("session-a", 200);
    write_disk_plan("lockable", PlanFileState::Planning);
    rt.build_plan("lockable", None, false).unwrap();
    rt.park_executing_plan().unwrap();

    let rt2 = PlanRuntime::with_lock_timeout("session-b", 200);
    let outcome = rt2
        .build_plan("lockable", None, false)
        .expect("demote 后 lock 应已释放，再 build 应成功");
    assert!(matches!(outcome.prev_disk_state, PlanFileState::Pending));
    cleanup_home(&home);
}

#[test]
fn completed_plan_keeps_chat_session_mode_and_active_path() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new("session-a");
    write_disk_plan("done_path", PlanFileState::Planning);
    rt.build_plan("done_path", None, false).unwrap();
    let path = plan_path_for_id("done_path").unwrap();
    let mut plan = read_plan(&path).unwrap();
    plan.frontmatter.state = PlanFileState::Completed;
    write_plan(&path, &plan, 2000).unwrap();
    rt.refresh_active_plan_after_write(path, &plan);
    assert_eq!(rt.mode(), AgentMode::Chat);
    assert_eq!(
        rt.active_plan_path(),
        Some(plan_path_for_id("done_path").unwrap())
    );
    cleanup_home(&home);
}

#[test]
fn raw_edit_protects_the_execution_target_only() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new("session-a");
    write_disk_plan("guarded", PlanFileState::Planning);
    let plan_path = plan_path_for_id("guarded").unwrap();
    let can_edit = |target: &std::path::Path| {
        use crate::core::plan_runtime::safety::{enforce_write_path_policy, SubagentKind};
        let executing = rt.active_plan().filter(ActivePlan::is_executing);
        enforce_write_path_policy(
            rt.mode(),
            executing.as_ref().map(|plan| plan.path.as_path()),
            SubagentKind::User,
            target,
            rt.project_root().as_deref(),
            None,
            true,
        )
        .is_ok()
    };

    assert_eq!(rt.mode(), AgentMode::Chat);
    assert!(can_edit(&plan_path));

    rt.enter_plan().unwrap();
    assert!(can_edit(&plan_path));

    rt.exit_plan().unwrap();
    rt.build_plan("guarded", None, false).unwrap();
    assert!(!can_edit(&plan_path));

    let other = home.join(".tomcat").join("notes.md");
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    std::fs::write(&other, "ok").unwrap();
    assert!(can_edit(&other));
    rt.enter_plan().unwrap();
    assert!(!can_edit(&plan_path));
    assert!(can_edit(&home.join("docs/other.plan.md")));
    assert_eq!(rt.active_plan_path(), Some(plan_path));
    cleanup_home(&home);
}

#[test]
fn plan_build_atomic_rollback_on_write_failure() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let _rt = PlanRuntime::new("session-a");
    write_disk_plan("rollback", PlanFileState::Planning);

    let plan_path = plan_path_for_id("rollback").unwrap();
    let lock_path = crate::core::plan_runtime::file_store::lock_path_for(&plan_path).unwrap();
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    f.try_lock_exclusive().unwrap();

    let rt = PlanRuntime::with_lock_timeout("session-a", 50);
    let err = rt.build_plan("rollback", None, false).unwrap_err();
    assert_eq!(rt.mode(), AgentMode::Chat);
    match err {
        PlanRuntimeError::Io(s) => {
            assert!(s.contains("lock") || s.contains("LockBusy"));
        }
        other => panic!("expected Io (LockBusy), got {other:?}"),
    }

    FileExt::unlock(&f).unwrap();
    drop(f);
    let rt = PlanRuntime::with_lock_timeout("session-a", 1000);
    let _ok = rt
        .build_plan("rollback", None, false)
        .expect("放锁后 build 应成功");
    assert_eq!(rt.mode(), AgentMode::Chat);
    cleanup_home(&home);
}

fn capture_plan_current(
    rt: &PlanRuntime,
) -> std::sync::Arc<parking_lot::Mutex<Vec<serde_json::Value>>> {
    let events = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let captured = events.clone();
    rt.attach_transcript_appender(std::sync::Arc::new(move |event| {
        if event["event"] == crate::infra::wire::WIRE_PLAN_CURRENT {
            captured.lock().push(event);
        }
        Ok(())
    }));
    events
}

#[test]
fn attach_exec_with_missing_plan_file_falls_back_to_chat() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new_with_session_id("session-a", "run-new");
    let events = capture_plan_current(&rt);
    rt.attach_from_resume_state(ResumeControlState {
        seen_plan_current: true,
        mode: Some(AgentMode::Chat),
        active_plan: Some(ActivePlan {
            id: "orphan-plan".into(),
            path: plan_path_for_id("orphan-plan").unwrap(),
            state: PlanFileState::Executing,
        }),
    })
    .unwrap();

    assert_eq!(rt.mode(), AgentMode::Chat);
    assert!(rt.active_plan().is_none());
    rt.attach_from_resume_state(ResumeControlState::default())
        .unwrap();
    assert_eq!(
        events.lock().as_slice(),
        &[serde_json::json!({
            "event": "plan.current", "path": null, "reason": "resume_plan_file_unreadable"
        })]
    );
    cleanup_home(&home);
}

#[test]
fn attach_plan_mode_survives_without_plan_file() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new("session-a");
    // 进 PLAN 时计划文件往往还不存在，这正是旧实现会静默掉回 CHAT 的场景。
    rt.attach_from_resume_state(ResumeControlState {
        seen_plan_current: true,
        mode: Some(AgentMode::Plan),
        active_plan: None,
    })
    .unwrap();

    assert_eq!(rt.mode(), AgentMode::Plan);
    cleanup_home(&home);
}

#[test]
fn attach_plan_mode_without_path_does_not_invent_an_active_plan() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new("session-a");
    rt.attach_from_resume_state(ResumeControlState {
        seen_plan_current: true,
        mode: Some(AgentMode::Plan),
        active_plan: None,
    })
    .unwrap();

    assert_eq!(rt.mode(), AgentMode::Plan);
    assert!(rt.active_plan().is_none());
    cleanup_home(&home);
}

#[test]
fn restart_after_plan_build_restores_chat_mode_and_executing_plan() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let plan_id = "owned-plan";
    write_disk_plan(plan_id, PlanFileState::Executing);
    let path = plan_path_for_id(plan_id).unwrap();
    let mut p = read_plan(&path).unwrap();
    p.frontmatter.session_key = Some("session-a".into());
    p.frontmatter.session_id = Some("run-a".into());
    write_plan(&path, &p, 2000).unwrap();

    let rt = PlanRuntime::new_with_session_id("session-a", "run-a");
    let events = capture_plan_current(&rt);
    rt.attach_from_resume_state(ResumeControlState {
        seen_plan_current: false,
        mode: Some(AgentMode::Chat),
        active_plan: Some(ActivePlan::from_file(
            path.clone(),
            &read_plan(&path).unwrap(),
        )),
    })
    .unwrap();

    assert_eq!(rt.mode(), AgentMode::Chat);
    assert_eq!(rt.executing_plan_id().as_deref(), Some(plan_id));
    assert_eq!(rt.active_plan_path(), Some(path));
    assert_eq!(events.lock()[0]["plan_id"], plan_id);
    cleanup_home(&home);
}

#[test]
fn restart_after_plan_completion_restores_chat_mode() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let plan_id = "completed-plan";
    write_disk_plan(plan_id, PlanFileState::Completed);
    let path = plan_path_for_id(plan_id).unwrap();

    // A binding record can still say executing when the same file has since completed.
    let rt = PlanRuntime::new("session-a");
    let events = capture_plan_current(&rt);
    rt.attach_from_resume_state(ResumeControlState {
        seen_plan_current: true,
        mode: None,
        active_plan: Some(ActivePlan {
            id: plan_id.into(),
            path: path.clone(),
            state: PlanFileState::Executing,
        }),
    })
    .unwrap();

    assert_eq!(rt.mode(), AgentMode::Chat);
    assert_eq!(rt.active_plan().unwrap().state, PlanFileState::Completed);
    assert!(
        events.lock().is_empty(),
        "state change on the same path is not a switch"
    );
    assert_eq!(rt.active_plan().unwrap().id, plan_id);
    assert_eq!(rt.active_plan_path(), Some(path));
    cleanup_home(&home);
}

#[test]
fn attach_without_any_information_falls_back_to_chat() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let rt = PlanRuntime::new("session-a");
    rt.attach_from_resume_state(ResumeControlState::default())
        .unwrap();

    assert_eq!(rt.mode(), AgentMode::Chat);
    assert!(rt.active_plan_path().is_none());
    cleanup_home(&home);
}

#[test]
fn control_snapshot_reports_three_valued_mode_and_file_state() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let plan_id = "snapshot-plan";
    write_disk_plan(plan_id, PlanFileState::Executing);
    let path = plan_path_for_id(plan_id).unwrap();
    // Recovery now requires an executing plan actually owned by this session.
    let mut plan = read_plan(&path).unwrap();
    plan.frontmatter.session_key = Some("session-a".into());
    plan.frontmatter.session_id = Some("snapshot-session".into());
    write_plan(&path, &plan, 2000).unwrap();

    let rt = PlanRuntime::new_with_session_id("session-a", "snapshot-session");
    rt.attach_from_resume_state(ResumeControlState {
        seen_plan_current: true,
        mode: Some(AgentMode::Chat),
        active_plan: Some(ActivePlan::from_file(
            path.clone(),
            &read_plan(&path).unwrap(),
        )),
    })
    .unwrap();

    let snap = ControlSnapshot::capture(Some(&rt), None, Some("gpt-5.6-sol")).unwrap();
    assert_eq!(snap.mode, AgentMode::Chat);
    assert_eq!(snap.plan_file_state.as_deref(), Some("executing"));
    assert_eq!(snap.plan_id.as_deref(), Some(plan_id));
    assert_eq!(snap.model.as_deref(), Some("gpt-5.6-sol"));
    assert!(matches!(
        snap.progress,
        Some(ProgressSource::PlanFile { ref todos, path: ref selected_path, .. })
            if selected_path == &path && todos.len() == 1
                && todos[0].id == "step1"
    ));
    cleanup_home(&home);
}

#[test]
fn control_snapshot_chooses_plan_todos_then_scratchpad_then_none() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();

    let with_plan = PlanRuntime::new("session-a");
    write_disk_plan("progress-plan", PlanFileState::Planning);
    let plan_path = plan_path_for_id("progress-plan").unwrap();
    let mut empty_plan = read_plan(&plan_path).unwrap();
    empty_plan.frontmatter.todos.clear();
    write_plan(&plan_path, &empty_plan, 2000).unwrap();
    with_plan.bind_plan_file_for_test(plan_path.clone());
    let todos_runtime = TodosRuntime::open(home.join(".tomcat/agents/main"), "session-a", None);
    todos_runtime
        .commit(false, |file| {
            file.items.push(TodoItem {
                id: "scratch".into(),
                content: "keep investigating".into(),
                status: TodoStatus::InProgress,
                evidence: Vec::new(),
                kind: Default::default(),
            });
            Ok::<_, crate::infra::error::AppError>(())
        })
        .unwrap();
    assert!(matches!(
        ControlSnapshot::capture(Some(&with_plan), Some(&todos_runtime), None).unwrap().progress,
        Some(ProgressSource::PlanFile { ref path, ref todos, .. }) if path == &plan_path && todos.is_empty()
    ));

    empty_plan.frontmatter.state = PlanFileState::Completed;
    write_plan(&plan_path, &empty_plan, 2000).unwrap();
    let completed = ControlSnapshot::capture(Some(&with_plan), Some(&todos_runtime), None).unwrap();
    assert_eq!(completed.plan_file_state.as_deref(), Some("completed"));
    assert!(matches!(
        completed.progress,
        Some(ProgressSource::CompletedPlan {
            scratchpad: Some(_),
            ..
        })
    ));

    std::fs::remove_file(&plan_path).unwrap();
    assert!(matches!(
        ControlSnapshot::capture(Some(&with_plan), Some(&todos_runtime), None).unwrap().progress,
        Some(ProgressSource::SessionScratchpad(ref progress))
            if progress.path == todos_runtime.path() && progress.todos.len() == 1 && progress.todos[0].id == "scratch"
    ));
    assert!(matches!(
        ControlSnapshot::capture(None, Some(&todos_runtime), None)
            .unwrap()
            .progress,
        Some(ProgressSource::SessionScratchpad(_))
    ));
    assert!(ControlSnapshot::capture(Some(&with_plan), None, None)
        .unwrap()
        .progress
        .is_none());
    let child = TodosRuntime::open(
        home.join(".tomcat/agents/main"),
        "session-a-child-plan_reviewer-unique",
        None,
    );
    child
        .commit(false, |file| {
            file.draft = "private Markdown".repeat(10_000);
            Ok::<_, crate::infra::error::AppError>(())
        })
        .unwrap();
    let worker = ControlSnapshot::capture(None, Some(&child), Some("model")).unwrap();
    assert_eq!(worker.mode, AgentMode::Chat);
    assert_eq!(worker.model.as_deref(), Some("model"));
    assert!(
        matches!(&worker.progress, Some(ProgressSource::SessionScratchpad(progress)) if progress.path == child.path() && progress.todos.is_empty())
    );
    let rendered = crate::core::compaction::machine_block::render(Some(&worker), &[]);
    assert!(rendered.contains(child.path().to_str().unwrap()));
    assert!(!rendered.contains(todos_runtime.path().to_str().unwrap()));
    assert!(!rendered.contains("private Markdown"));
    let reviewer = ControlSnapshot::capture(Some(&with_plan), Some(&child), None).unwrap();
    assert!(
        matches!(reviewer.progress, Some(ProgressSource::SessionScratchpad(ref progress)) if progress.path == child.path())
    );
    std::fs::write(child.path(), "corrupt").unwrap();
    let broken = TodosRuntime::open(
        home.join(".tomcat/agents/main"),
        "session-a-child-plan_reviewer-unique",
        None,
    );
    assert!(
        ControlSnapshot::capture(Some(&with_plan), Some(&broken), None)
            .unwrap()
            .progress
            .is_none()
    );
    assert!(ControlSnapshot::capture(None, None, None).is_none());
    cleanup_home(&home);
}

#[test]
fn e7_reload_active_plan_from_disk_picks_up_session_owned_executing() {
    let _g = home_lock().lock().unwrap();
    let home = setup_isolated_home();
    let plan_id = "reload-plan";
    write_disk_plan(plan_id, PlanFileState::Executing);
    let path = plan_path_for_id(plan_id).unwrap();
    let mut p = read_plan(&path).unwrap();
    p.frontmatter.session_key = Some("session-a".into());
    p.frontmatter.session_id = Some("run-a".into());
    write_plan(&path, &p, 2000).unwrap();

    let rt = PlanRuntime::new_with_session_id("session-a", "run-a");
    let events = capture_plan_current(&rt);
    assert_eq!(rt.mode(), AgentMode::Chat);

    let restored = rt.sync_active_plan_from_disk().unwrap();
    assert_eq!(restored.as_deref(), Some(plan_id));
    assert_eq!(rt.mode(), AgentMode::Chat);
    assert_eq!(rt.executing_plan_id().as_deref(), Some(plan_id));
    rt.sync_active_plan_from_disk().unwrap();
    let events = events.lock();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["plan_id"], plan_id);
    assert_eq!(events[0]["state"], "executing");
    cleanup_home(&home);
}
