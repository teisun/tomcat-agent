//! Exercise the real dispatcher, tool loop, transcript and Git checkout with a scripted provider.
use super::*;
use crate::core::plan_runtime::file_store::read_plan;
use crate::core::tools::{
    contract::catalog::builtin_tool_surface_with_policy, primitive::DefaultPrimitiveExecutor,
};
use serde_json::{json, Value};

fn git(repo: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}
fn tool(id: &str, name: &str, args: Value) -> RecordingStreamPlan {
    RecordingStreamPlan::Immediate(vec![
        Ok(StreamEvent::ToolCallDelta {
            index: 0,
            id: Some(id.into()),
            name: Some(name.into()),
            arguments_delta: Some(args.to_string()),
        }),
        Ok(StreamEvent::FinishReason {
            reason: "tool_calls".into(),
        }),
    ])
}
async fn report(rt: &PlanRuntime, queue: &Mutex<Vec<crate::core::llm::ChatMessage>>) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Some(msg) = queue.lock().pop() {
                return serde_json::from_str(msg.text_content().unwrap()).unwrap();
            }
            rt.child_reports.changed.notified().await;
        }
    })
    .await
    .expect("missing Worker report")
}

#[tokio::test]
async fn worker_primitive_scope_does_not_grant_parent_writes_or_external_shell_cwd() {
    use crate::core::permission::PermissionDecision;
    use crate::core::plan_runtime::worker_scope::WorkerGate;
    use crate::core::tools::primitive::build_bash_task_registry;
    let _g = home_lock().lock().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let base = crate::infra::platform::canonicalize(temp.path()).unwrap();
    let root = base.join("checkout");
    let source = base.join("source");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&source).unwrap();
    let reference = base.join("manual.txt");
    std::fs::write(&reference, "reference").unwrap();
    let parent = permission_gate(&source);
    let gate = Arc::new(WorkerGate {
        parent: parent.clone(),
        root: root.clone(),
        source: source.clone(),
        read_grants: Default::default(),
    });
    let config = AppConfig::default();
    let shell = build_bash_task_registry(
        &config.tools.bash,
        base.join("logs"),
        gate.clone(),
        Arc::new(AllowAllConfirmation),
        Arc::new(TracingAuditRecorder),
        BashAstChecker::default(),
        Some(root.clone()),
    );
    let ex = DefaultPrimitiveExecutor::new(
        config.primitive,
        Arc::new(AllowAllConfirmation),
        Arc::new(TracingAuditRecorder),
        parent.clone(),
    )
    .scoped_worker(
        root.clone(),
        gate,
        Arc::new(AllowAllConfirmation),
        shell.clone(),
    )
    .unwrap();
    let external = reference.to_str().unwrap();
    assert_eq!(ex.read_file(external, "worker").await.unwrap(), "reference");
    assert!(matches!(
        parent.check(PrimitiveOperation::Write, external).unwrap(),
        PermissionDecision::NeedConfirm { .. }
    ));
    assert!(ex
        .write_file(external, "changed", true, "worker")
        .await
        .is_err());
    assert!(ex.edit_file(external, vec![], "worker").await.is_err());
    assert!(ex.hashline_edit(external, vec![], "worker").await.is_err());
    assert!(ex.write_file(".git", "bad", true, "worker").await.is_err());
    ex.write_file("note.txt", "first", false, "worker")
        .await
        .unwrap();
    std::fs::hard_link(&reference, root.join("note.bak")).unwrap();
    ex.write_file("note.txt", "second", true, "worker")
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&reference).unwrap(), "reference");
    assert_eq!(
        std::fs::read_to_string(root.join("note.bak")).unwrap(),
        "first"
    );
    assert!(ex
        .execute_bash("pwd", source.to_str(), "worker", None)
        .await
        .is_err());
    for background in [false, true] {
        assert!(shell
            .spawn_for_tool("pwd".into(), source.to_str(), background, "cwd")
            .await
            .is_err());
    }
    assert!(shell.list().is_empty());
    assert_eq!(
        ex.execute_bash("pwd", None, "worker", None)
            .await
            .unwrap()
            .exit_code,
        0
    );
}

#[tokio::test]
async fn worker_continues_on_its_branch_and_keeps_its_ledger_and_history() {
    let _g = home_lock().lock().unwrap();
    let (main, requests) = RecordingProvider::success("fcodex", "first report");
    let (last, barrier) = tokio::sync::oneshot::channel();
    *main.streams.lock() = vec![
        tool(
            "write-once",
            "write",
            json!({"path":"result.txt","content":"first"}),
        ),
        tool(
            "commit-first",
            "bash",
            json!({"command":"test \"$TEST_PORT\" = 3010 && git add result.txt && git commit -m first"}),
        ),
        tool(
            "ledger-one",
            "todos",
            json!({"ops":[{"kind":"set_status","id":"t1","status":"completed","evidence":["created result.txt"]}]}),
        ),
        RecordingStreamPlan::Gated(barrier),
    ];
    let (other, unused) = RecordingProvider::success("deepseek", "unused");
    let fx = build_fixture(main.clone(), other, requests.clone(), unused, false);
    let rt = &fx.plan_runtime;
    let repo = fx.workspace.path();
    git(repo, &["init", "-q"]);
    git(repo, &["config", "user.name", "Test"]);
    git(repo, &["config", "user.email", "test@example.invalid"]);
    git(repo, &["commit", "--allow-empty", "-qm", "base"]);
    let base = git(repo, &["rev-parse", "HEAD"]);
    let path = rt.active_plan_path().unwrap();
    let mut plan = read_plan(&path).unwrap();
    plan.frontmatter.todos[0].worker = Some("Jerry".into());
    write_plan(&path, &plan, 1000).unwrap();
    rt.build_plan("binding_plan", None, false).unwrap();
    let mut deps = reviewer_deps(&fx, None);
    deps.primitive = Arc::new(
        DefaultPrimitiveExecutor::new(
            AppConfig::default().primitive,
            deps.confirmation.clone(),
            deps.audit.clone(),
            deps.gate.clone(),
        )
        .with_session_cwd(repo.to_owned()),
    );
    rt.workers.bind(deps);
    rt.workers
        .set_parent_tools(&builtin_tool_surface_with_policy(true).function_definitions);
    let followups = Arc::new(Mutex::new(vec![]));
    rt.child_reports.bind(followups.clone());
    rt.bind_child_queries(
        fx.registry.clone(),
        fx.agent_trail_dir.clone(),
        "parent-binding".into(),
    );
    let mut task =
        json!({"type":"worker","name":"invalid","description":"implement","prompt":"first brief"});
    assert!(rt
        .workers
        .dispatch(rt, &task, "wrong")
        .await
        .unwrap_err()
        .contains("Jerry"));
    task["name"] = json!("jerry");
    task["repo"] = Value::Null;
    task["id"] = json!("turn-history");
    assert!(rt
        .workers
        .dispatch(rt, &task, "conflicting-id")
        .await
        .unwrap_err()
        .contains("resume_agent"));
    task.as_object_mut().unwrap().remove("id");
    let admission = |items: Vec<Value>| {
        rt.validate_worker_dispatch(
            crate::core::agent_loop::SubagentType::User,
            &json!({"tasks":items}),
        )
    };
    assert!(admission(vec![task.clone()]).is_ok());
    let mut stale = task.clone();
    stale["id"] = Value::Null;
    assert!(admission(vec![task.clone(), stale])
        .unwrap_err()
        .contains("resume_agent"));
    assert!(admission(vec![task.clone(), task.clone()])
        .unwrap_err()
        .contains("duplicate"));
    assert!(git(repo, &["branch", "--list", "tomcat/worker-*"]).is_empty());
    let env_dir = repo.join(".agents");
    std::fs::create_dir_all(&env_dir).unwrap();
    let env_file = env_dir.join("worker.env");
    std::fs::write(&env_file, "PORT=${TOMCAT_FIXTURE_UNSET:?missing-port}\n").unwrap();
    let err = rt.workers.dispatch(rt, &task, "bad-env").await.unwrap_err();
    assert!(err.contains("missing-port"), "{err}");
    assert!(git(repo, &["branch", "--list", "tomcat/worker-*"]).is_empty());
    std::fs::write(&env_file, "TEST_PORT=$((3000 + TOMCAT_WORKER_SLOT * 10))\n").unwrap();
    let first = rt.workers.dispatch(rt, &task, "first-job").await.unwrap();
    assert_eq!(first["baseCommit"], base);
    assert_eq!(first["name"], "Jerry");
    assert_eq!(first["planTodos"], json!(["t1"]));
    let id = &first["id"];
    let unknown = rt
        .workers
        .resume(rt, &json!({"id":"missing", "prompt":"retry"}), "bad-id")
        .await
        .unwrap_err();
    assert!(
        unknown.contains("Jerry")
            && unknown.contains(id.as_str().unwrap())
            && unknown.contains("dispatch_agent")
    );
    let worktree = Path::new(first["worktreePath"].as_str().unwrap());
    assert!(worktree.is_dir());
    tokio::time::timeout(Duration::from_secs(15), async {
        while requests.lock().len() < 4 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let second_brief = json!({"id":id,"prompt":"additional instruction"});
    main.streams
        .lock()
        .push(RecordingStreamPlan::Immediate(vec![
            Ok(StreamEvent::ContentDelta {
                delta: "first report with extra instruction".into(),
            }),
            Ok(StreamEvent::FinishReason {
                reason: "stop".into(),
            }),
        ]));
    assert_eq!(
        rt.workers
            .resume(rt, &second_brief, "append")
            .await
            .unwrap()["appended"],
        true
    );
    last.send("read queued instruction".into()).unwrap();
    let done = report(rt, &followups).await;
    assert_eq!(done["status"], "completed", "{done}");
    let facts = &done["report"];
    assert_eq!(facts["commitCount"], 1, "{facts}");
    assert_eq!(
        facts["planTodos"][0]["evidence"],
        json!(["created result.txt"])
    );
    assert!(followups.lock().is_empty());
    assert!(!worktree.exists());
    assert!(!repo.join("result.txt").exists());
    assert_eq!(
        read_plan(&path).unwrap().frontmatter.todos[0].status,
        TodoStatus::Pending
    );
    main.streams.lock().extend([
        tool(
            "commit-second",
            "bash",
            json!({"command":"git commit --allow-empty -m second"}),
        ),
        RecordingStreamPlan::Immediate(vec![
            Ok(StreamEvent::ContentDelta {
                delta: "second report".into(),
            }),
            Ok(StreamEvent::FinishReason {
                reason: "stop".into(),
            }),
        ]),
    ]);
    let mut resume = second_brief.clone();
    resume["prompt"] = json!("resume after cleanup");
    let second = rt.workers.resume(rt, &resume, "resume").await.unwrap();
    for k in [
        "id",
        "branch",
        "baseCommit",
        "repo",
        "todosPath",
        "worktreePath",
    ] {
        assert_eq!(first[k], second[k], "{k}");
    }
    let done = report(rt, &followups).await;
    assert_eq!(done["report"]["commitCount"], 2, "{done}");
    assert_eq!(done["report"]["planTodos"], facts["planTodos"]);
    assert_eq!(
        git(
            repo,
            &[
                "log",
                "--format=%s",
                "-3",
                first["branch"].as_str().unwrap()
            ]
        ),
        "second\nfirst\nbase"
    );
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), base);
    let branch = first["branch"].as_str().unwrap();
    git(repo, &["merge", "--no-ff", "-m", "integrate", branch]);
    let integrated = git(repo, &["rev-parse", "HEAD"]);
    let next = rt.next_action(&read_plan(&path).unwrap().frontmatter).await;
    let crate::core::plan_runtime::NextAction::ContinueWork { remaining_work } = next else {
        panic!("missing unfinished todo")
    };
    let hint = remaining_work.join(" ");
    assert!(
        hint.contains(id.as_str().unwrap())
            && hint.contains("subagent_output")
            && hint.contains("merged"),
        "{hint}"
    );
    rt.cleanup_finished_worker_branches();
    assert!(git(repo, &["branch", "--list", branch]).is_empty());
    let (_hold, gate) = tokio::sync::oneshot::channel();
    main.streams.lock().push(RecordingStreamPlan::Gated(gate));
    let third = rt.workers.resume(rt, &resume, "after-merge").await.unwrap();
    assert_eq!(third["id"], first["id"]);
    assert_eq!(third["description"], first["description"]);
    assert_eq!(third["baseCommit"], integrated);
    fx.registry
        .stop_child("parent-binding", id.as_str().unwrap())
        .unwrap();
    assert_eq!(report(rt, &followups).await["status"], "stopped");
    let status: Value = serde_json::from_str(
        &rt.query_child("subagent_output", &json!({"id":id}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status["state"], "stopped");
    assert!(status.get("report").is_none());
    rt.cleanup_finished_worker_branches();
    assert!(git(repo, &["branch", "--list", branch]).is_empty());
    let fourth = rt
        .workers
        .resume(rt, &resume, "after-stop-and-cleanup")
        .await
        .unwrap();
    assert_eq!(fourth["id"], first["id"]);
    assert_eq!(fourth["baseCommit"], integrated);
    let _ = report(rt, &followups).await;
    let reqs = requests.lock();
    let resumed = reqs
        .iter()
        .find(|req| {
            req.messages.last().and_then(|m| m.text_content()) == Some("resume after cleanup")
        })
        .unwrap();
    let history: Vec<_> = resumed
        .messages
        .iter()
        .filter_map(|m| m.text_content())
        .collect();
    for s in [
        "first brief",
        "additional instruction",
        "first report with extra instruction",
        "resume after cleanup",
    ] {
        assert_eq!(history.iter().filter(|m| **m == s).count(), 1, "{s}");
    }
    assert!(history
        .iter()
        .any(|m| m.contains(first["todosPath"].as_str().unwrap())));
}
