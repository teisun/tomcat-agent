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
        local_grants: Default::default(),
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

#[cfg(unix)]
#[tokio::test]
async fn mapped_search_selects_helper_only_for_disjoint_scopes() {
    use crate::core::{
        permission::{PathRule, PathRuleMode},
        plan_runtime::worker_scope::WorkerGate,
    };
    use crate::infra::platform::EnvironmentSnapshot;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let base = crate::infra::platform::canonicalize(dir.path()).unwrap();
    let parent_dir = base.join("checkouts");
    let tree = parent_dir.join("tree");
    let source = base.join("source");
    let bin = base.join("bin");
    for path in [&tree, &source, &bin] {
        std::fs::create_dir_all(path).unwrap();
    }
    std::fs::write(tree.join("allowed.txt"), "needle").unwrap();
    std::fs::write(tree.join("restricted.txt"), "needle").unwrap();
    let rg = bin.join("rg");
    std::fs::write(&rg, "#!/bin/sh\nprintf 'allowed.txt\\n'\n").unwrap();
    std::fs::set_permissions(&rg, std::fs::Permissions::from_mode(0o755)).unwrap();
    let parent = permission_gate(&base);
    let gate = Arc::new(WorkerGate {
        parent: parent.clone(),
        root: tree.clone(),
        source: source.clone(),
        local_grants: Default::default(),
    });
    let env = EnvironmentSnapshot::from_values(
        [("PATH".to_owned(), bin.to_string_lossy().into_owned())]
            .into_iter()
            .collect(),
    )
    .unwrap();
    let ex = DefaultPrimitiveExecutor::new(
        AppConfig::default().primitive,
        Arc::new(AllowAllConfirmation),
        Arc::new(TracingAuditRecorder),
        gate,
    )
    .with_session_cwd(tree.clone());
    let shell = Arc::new(crate::core::tools::primitive::BashTaskRegistry::new(
        base.join("logs"),
    ));
    shell.set_environment(Some(Arc::new(env)));
    let ex = ex.with_bash_task_registry(shell);
    let search = |path: &Path| {
        ex.search_files(
            serde_json::from_value(json!({"pattern":"needle", "path":path})).unwrap(),
            "worker",
        )
    };
    assert!(search(&tree)
        .await
        .unwrap()
        .warnings
        .iter()
        .any(|w| w.contains("implementation=tier1")));
    parent.grant_path_rule(PathRule::new(
        source.join("restricted.txt").to_string_lossy(),
        PathRuleMode::Deny,
    ));
    for path in [&tree, &parent_dir] {
        let result = search(path).await.unwrap();
        assert!(result
            .warnings
            .iter()
            .any(|w| w.contains("implementation=tier2")));
        let files = result.files.unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("allowed.txt"));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn worker_bash_inherits_external_decisions_without_promoting_read_consent() {
    use crate::core::permission::{PathRule, PathRuleMode, PermissionDecision, PermissionGate};
    use crate::core::plan_runtime::worker_scope::WorkerGate;
    use crate::core::tools::contract::confirmation::UserConfirmationProvider;
    use crate::core::tools::primitive::build_bash_task_registry;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Once(AtomicUsize);
    #[async_trait::async_trait]
    impl UserConfirmationProvider for Once {
        async fn confirm(
            &self,
            op: PrimitiveOperation,
            _: &str,
            _: &str,
        ) -> Result<bool, AppError> {
            assert_eq!(op, PrimitiveOperation::Bash);
            Ok(self.0.fetch_add(1, Ordering::SeqCst) == 0)
        }
    }
    let _guard = home_lock().lock().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let base = crate::infra::platform::canonicalize(temp.path()).unwrap();
    let source = base.join("repo");
    let root = base.join("worktree");
    for dir in [&source, &root] {
        std::fs::create_dir(dir).unwrap();
    }
    let parent = permission_gate(&source);
    let gate = Arc::new(WorkerGate {
        parent: parent.clone(),
        source: source.clone(),
        root: root.clone(),
        local_grants: Default::default(),
    });
    let confirm = Arc::new(Once(AtomicUsize::new(0)));
    let config = AppConfig::default();
    let shell = build_bash_task_registry(
        &config.tools.bash,
        base.join("logs"),
        gate.clone(),
        confirm.clone(),
        Arc::new(TracingAuditRecorder),
        BashAstChecker::default(),
        Some(root.clone()),
    );
    let ex = DefaultPrimitiveExecutor::new(
        config.primitive,
        confirm.clone(),
        Arc::new(TracingAuditRecorder),
        parent.clone(),
    )
    .scoped_worker(root, gate.clone(), confirm.clone(), shell)
    .unwrap();
    for path in ["/", base.to_str().unwrap()] {
        assert!(matches!(
            gate.check(PrimitiveOperation::Bash, path).unwrap(),
            PermissionDecision::NeedConfirm { .. }
        ));
    }
    let test_dir = |p: &Path| format!("test -d '{}'", p.display());
    assert_eq!(
        ex.execute_bash(&test_dir(&source), None, "worker", None)
            .await
            .unwrap()
            .exit_code,
        0
    );
    assert_eq!(confirm.0.load(Ordering::SeqCst), 0);
    gate.grant_confirmed_path(PrimitiveOperation::Read, base.clone());
    for _ in 0..2 {
        assert_eq!(
            ex.execute_bash(&test_dir(&base), None, "worker", None)
                .await
                .unwrap()
                .exit_code,
            0
        );
    }
    assert_eq!(confirm.0.load(Ordering::SeqCst), 1);
    assert!(matches!(
        parent
            .check(PrimitiveOperation::Bash, base.to_str().unwrap())
            .unwrap(),
        PermissionDecision::NeedConfirm { .. }
    ));
    parent.grant_path_rule(PathRule::new(base.to_str().unwrap(), PathRuleMode::Deny));
    assert!(ex
        .execute_bash(&test_dir(&base), None, "worker", None)
        .await
        .is_err());
    assert_eq!(confirm.0.load(Ordering::SeqCst), 1);
}

fn assert_worker_system_ticket(req: &ChatRequest, ticket: &Value) {
    let (prefix, context) = req
        .messages
        .iter()
        .filter(|m| m.role == crate::core::llm::ChatMessageRole::System)
        .filter_map(|m| m.text_content())
        .find_map(|s| s.split_once("Runtime task context: "))
        .expect("Worker context must be in the system message");
    assert!(prefix.starts_with("You are a background coding Worker."));
    for expected in [
        "Available tools:",
        "## Parallel tool calls",
        "## Background bash tasks",
        "<background-task-finished",
        "WORKTREE-RULE",
        "<available_skills>",
        "project-check",
    ] {
        assert!(prefix.contains(expected), "missing {expected}");
    }
    for forbidden in [
        "You are an expert coding assistant",
        "load_skill(verify)",
        "## Output conventions",
        "PARENT-ONLY-RULE",
        "- dispatch_agent:",
        "- config_get:",
    ] {
        assert!(!prefix.contains(forbidden), "leaked {forbidden}");
    }
    for tool in req.tools.as_ref().unwrap() {
        assert!(prefix.contains(&format!(
            "- {}:",
            tool["function"]["name"].as_str().unwrap()
        )));
    }
    let saved = serde_json::Deserializer::from_str(context)
        .into_iter::<Value>()
        .next()
        .unwrap()
        .unwrap();
    assert!(!prefix.contains("{start}"));
    assert_eq!(
        prefix.contains("read-only plan at `planPath`"),
        ticket["planPath"].is_string()
    );
    assert_eq!(
        prefix.contains("criteria from the brief"),
        !ticket["planPath"].is_string()
    );
    assert!(prefix.contains("`evidence`"));
    assert!(saved.get("planTodos").is_none());
    assert_eq!(saved.get("planPath"), ticket.get("planPath"));
    for key in ["repo", "branch", "todosPath"] {
        assert!(!ticket[key].is_null());
        assert_eq!(saved[key], ticket[key], "{key}");
    }
}

#[tokio::test]
async fn worker_continues_on_its_branch_and_keeps_its_ledger_and_history() {
    let _g = home_lock().lock().unwrap();
    let (main, requests) = RecordingProvider::success("fcodex", "first report");
    let (last, barrier) = tokio::sync::oneshot::channel();
    let (other, unused) = RecordingProvider::success("deepseek", "unused");
    let fx = build_fixture(main.clone(), other, requests.clone(), unused, false);
    let (rt, repo, base, path, followups) = bind_worker_fixture(&fx);
    *main.streams.lock() = vec![
        tool("read-plan", "read", json!({"path":path})),
        tool(
            "record-scope",
            "todos",
            json!({"draft":format!("Plan: {}. Create result.txt and verify it.", path.display()),"ops":[{"kind":"upsert","id":"own","content":"Create result"}]}),
        ),
        tool(
            "write-once",
            "write",
            json!({"path":"result.txt","content":"first"}),
        ),
        tool(
            "commit-first",
            "bash",
            json!({"command":"git add result.txt && git commit -m first"}),
        ),
        tool(
            "ledger-one",
            "todos",
            json!({"ops":[{"kind":"set_status","id":"own","status":"completed","evidence":["created result.txt"]}]}),
        ),
        RecordingStreamPlan::Gated(barrier),
    ];
    let mut task = json!({"type":"worker","description":"implement","prompt":"first brief"});
    exercise_worker_history(
        rt, repo, base, path, followups, main, requests, last, &fx, &mut task,
    )
    .await;
}

#[path = "worker_services_test.rs"]
mod services;

use crate::core::plan_runtime::worker::WorkerServices;
type ReportQueue = Arc<Mutex<Vec<ChatMessage>>>;
fn bind_worker_fixture(
    fx: &BindingFixture,
) -> (&Arc<PlanRuntime>, &Path, String, PathBuf, ReportQueue) {
    bind_worker_services(fx, WorkerServices::default())
}

fn bind_worker_services(
    fx: &BindingFixture,
    services: WorkerServices,
) -> (&Arc<PlanRuntime>, &Path, String, PathBuf, ReportQueue) {
    let rt = &fx.plan_runtime;
    let repo = fx.workspace.path();
    git(repo, &["init", "-q"]);
    git(repo, &["config", "user.name", "Test"]);
    git(repo, &["config", "user.email", "test@example.invalid"]);
    std::fs::write(repo.join("AGENTS.md"), "WORKTREE-RULE").unwrap();
    let skill = repo.join(".agents/skills/project-check");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: project-check\ndescription: Check this project\n---\nlocal skill body\n",
    )
    .unwrap();
    git(repo, &["add", "AGENTS.md", ".agents/skills/project-check"]);
    git(repo, &["commit", "--allow-empty", "-qm", "base"]);
    let base = git(repo, &["rev-parse", "HEAD"]);
    std::fs::write(repo.join("AGENTS.md"), "PARENT-ONLY-RULE").unwrap();
    let path = rt.active_plan_path().unwrap();
    rt.build_plan("binding_plan", None, false).unwrap();
    let mut deps = reviewer_deps(fx, None);
    deps.primitive = Arc::new(
        DefaultPrimitiveExecutor::new(
            AppConfig::default().primitive,
            deps.confirmation.clone(),
            deps.audit.clone(),
            deps.gate.clone(),
        )
        .with_session_cwd(repo.to_owned()),
    );
    *deps.skill_set.write() = crate::core::skill::discovery::discover(&AppConfig::default(), repo);
    rt.workers.bind(deps, services);
    rt.workers
        .set_parent_tools(&builtin_tool_surface_with_policy(true).function_definitions);
    let followups = Arc::new(Mutex::new(vec![]));
    rt.child_reports.bind(followups.clone());
    rt.bind_child_queries(
        fx.registry.clone(),
        fx.agent_trail_dir.clone(),
        "parent-binding".into(),
    );
    (rt, repo, base, path, followups)
}

#[tokio::test]
async fn worker_uses_only_committed_project_skills_and_rejects_unavailable_tools() {
    let _guard = home_lock().lock().unwrap();
    let (main, requests) = RecordingProvider::success("fcodex", "done");
    let (other, unused) = RecordingProvider::success("deepseek", "unused");
    let fx = build_fixture(main.clone(), other, requests.clone(), unused, false);
    let repo = fx.workspace.path();
    let skill = repo.join(".agents/skills/task-guide");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: task-guide\ndescription: Temporary task guide\n---\nWORKER-SKILL-MARKER\n",
    )
    .unwrap();
    assert!(
        crate::core::skill::discovery::discover(&AppConfig::default(), repo)
            .resolve("task-guide")
            .is_some()
    );
    let (rt, _, _, _, queue) = bind_worker_fixture(&fx);
    let mut parent =
        crate::core::tools::contract::catalog::builtin_tool_surface_with_policies(true, true)
            .function_definitions;
    parent.push(json!({"type":"function","function":{"name":"example_plugin_tool","parameters":{"type":"object"}}}));
    rt.workers.set_parent_tools(&parent);
    let denied = [
        "example_plugin_tool",
        "web_search",
        "web_fetch",
        "tool_search",
        "tool_describe",
        "tool_call",
        "tool_run_code",
        "package_install",
        "config_set",
        "ask_question",
        "dispatch_agent",
    ];
    let job =
        json!({"type":"worker", "description":"check tools", "prompt":"check delegated resources"});
    for committed in [false, true] {
        if committed {
            git(repo, &["add", ".agents/skills/task-guide"]);
            git(repo, &["commit", "-qm", "share task guide"]);
        }
        let mut script = vec![tool("guide", "load_skill", json!({"name":"task-guide"}))];
        if !committed {
            script.extend(denied.iter().map(|n| tool(n, n, json!({}))));
        }
        script.push(RecordingStreamPlan::Immediate(vec![
            Ok(StreamEvent::ContentDelta {
                delta: "checked".into(),
            }),
            Ok(StreamEvent::FinishReason {
                reason: "stop".into(),
            }),
        ]));
        *main.streams.lock() = script;
        rt.workers.dispatch(rt, &job, "resources").await.unwrap();
        assert_eq!(report(rt, &queue).await["status"], "completed");
        let reqs = std::mem::take(&mut *requests.lock());
        assert_eq!(
            reqs[0]
                .messages
                .iter()
                .filter_map(|m| m.text_content())
                .any(|s| s.contains("task-guide")),
            committed
        );
        let req = reqs.last().unwrap();
        let result = |id: &str| {
            req.messages
                .iter()
                .find(|m| m.tool_call_id.as_deref() == Some(id))
                .unwrap()
                .text_content()
                .unwrap()
        };
        assert!(result("guide").contains(if committed {
            "WORKER-SKILL-MARKER"
        } else {
            "Unknown Skill"
        }));
        if !committed {
            for name in denied {
                assert!(!req
                    .tools
                    .as_ref()
                    .unwrap()
                    .iter()
                    .any(|t| t["function"]["name"] == name));
                assert!(
                    result(name).contains("Worker may not call"),
                    "{name}: {}",
                    result(name)
                );
            }
        }
    }
}

#[tokio::test]
async fn worker_system_context_survives_real_compaction() {
    let _g = home_lock().lock().unwrap();
    let (main, requests) = RecordingProvider::success("fcodex", "completed after compact");
    let (summary, summaries) = RecordingProvider::success("summary", "unused");
    let mut fx = build_fixture(main, summary, requests.clone(), summaries.clone(), false);
    Arc::get_mut(&mut fx.resolver).unwrap().main_input_budget = Some(8000);
    let (rt, _, _, _, followups) = bind_worker_fixture(&fx);
    let ticket = rt.workers.dispatch(rt, &json!({"type":"worker","description":"compact","prompt":"Review the module. ".repeat(24_000)}), "compact").await.unwrap();
    let result = report(rt, &followups).await;
    assert_eq!(result["status"], "completed", "{result}");
    assert!(!summaries.lock().is_empty());
    let reqs = requests.lock();
    let compacted = reqs
        .iter()
        .find(|r| {
            r.messages
                .iter()
                .any(|m| m.kind == crate::core::llm::MessageKind::CompactionSummary)
        })
        .expect("Worker must receive a compaction summary");
    assert_eq!(ticket["planPath"], json!(rt.active_plan_path().unwrap()));
    assert_worker_system_ticket(compacted, &ticket);
}

#[tokio::test]
async fn standalone_worker_does_not_adopt_the_executing_plan() {
    let _g = home_lock().lock().unwrap();
    let (main, requests) = RecordingProvider::success("fcodex", "done");
    let (target, target_requests) = RecordingProvider::success("deepseek", "inherited");
    let fx = build_fixture(
        main,
        target,
        requests.clone(),
        target_requests.clone(),
        false,
    );
    let (rt, _, _, _, followups) = bind_worker_fixture(&fx);
    // Parent's saved Off beats the target's High preference and clamps to its lowest level (Low).
    let mut cfg = AppConfig::default();
    cfg.subagents
        .worker
        .get_or_insert_with(Default::default)
        .model = Some("deepseek-v4-flash".into());
    fx.model_prefs
        .set_reasoning("fcodex/gpt-5.6-sol", ThinkingLevel::Off)
        .unwrap();
    fx.resolver.reload_config(cfg);
    let job = json!({"type":"worker","description":"unrelated","prompt":"standalone brief","standalone":true});
    let ticket = rt.workers.dispatch(rt, &job, "standalone").await.unwrap();
    assert!(ticket.get("planPath").is_none());
    assert_eq!(
        report(rt, &followups).await["report"]["todosPath"],
        ticket["todosPath"]
    );
    assert_eq!(
        target_requests.lock()[0].thinking_level,
        Some(ThinkingLevel::Low)
    );
    assert_worker_system_ticket(&target_requests.lock()[0], &ticket);
    // A finished Worker rebinds effort but keeps its original (standalone) assignment.
    let mut cfg = AppConfig::default();
    cfg.subagents
        .worker
        .get_or_insert_with(Default::default)
        .thinking_level = Some(ThinkingLevel::Off);
    fx.resolver.reload_config(cfg);
    let resumed = rt
        .workers
        .resume(rt, &json!({"id":ticket["id"],"prompt":"finish"}), "resume")
        .await
        .unwrap();
    assert!(resumed.get("planPath").is_none());
    let done = report(rt, &followups).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(
        requests.lock().last().unwrap().thinking_level,
        Some(ThinkingLevel::Off)
    );
    let row = fx
        .registry
        .child_rows("parent-binding")
        .into_iter()
        .find(|r| ticket["id"] == r.id)
        .unwrap();
    assert_eq!(row.model.as_deref(), Some("fcodex/gpt-5.6-sol"));
    assert_eq!(row.thinking_level.as_deref(), Some("off"));
}

#[allow(clippy::too_many_arguments)]
async fn exercise_worker_history(
    rt: &Arc<PlanRuntime>,
    repo: &Path,
    base: String,
    path: PathBuf,
    followups: ReportQueue,
    main: Arc<RecordingProvider>,
    requests: Arc<Mutex<Vec<ChatRequest>>>,
    last: tokio::sync::oneshot::Sender<String>,
    fx: &BindingFixture,
    task: &mut Value,
) {
    task["repo"] = Value::Null;
    task["id"] = json!("turn-history");
    assert!(rt
        .workers
        .dispatch(rt, task, "conflicting-id")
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
    assert!(admission(vec![task.clone(), task.clone()]).is_ok());
    assert!(git(repo, &["branch", "--list", "tomcat/worker-*"]).is_empty());
    // A repository-provided script is not part of Worker startup.
    let legacy = repo.join(".agents/worker.env");
    std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    std::fs::write(legacy, "exit 17\n").unwrap();
    let first = rt.workers.dispatch(rt, task, "first-job").await.unwrap();
    assert_eq!(first["baseCommit"], base);
    assert_eq!(first["planPath"], json!(path));
    let assigned = first["name"].as_str().filter(|s| !s.is_empty()).unwrap();
    assert!(first.get("planTodos").is_none());
    let id = &first["id"];
    let unknown = rt
        .workers
        .resume(rt, &json!({"id":"missing", "prompt":"retry"}), "bad-id")
        .await
        .unwrap_err();
    assert!(
        unknown.contains(assigned)
            && unknown.contains(id.as_str().unwrap())
            && unknown.contains("dispatch_agent")
    );
    let worktree = Path::new(first["worktreePath"].as_str().unwrap());
    assert!(worktree.is_dir());
    tokio::time::timeout(Duration::from_secs(15), async {
        while requests.lock().len() < 6 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut cfg = AppConfig::default();
    cfg.subagents
        .worker
        .get_or_insert_with(Default::default)
        .thinking_level = Some(ThinkingLevel::Off);
    fx.resolver.reload_config(cfg);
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
    assert!(requests
        .lock()
        .iter()
        .all(|r| r.thinking_level == Some(ThinkingLevel::High)));
    let facts = &done["report"];
    assert_eq!(facts["commitCount"], 1, "{facts}");
    assert_eq!(facts["todosPath"], first["todosPath"]);
    assert!(facts.get("planTodos").is_none());
    assert!(
        std::fs::read_to_string(facts["todosPath"].as_str().unwrap())
            .unwrap()
            .contains(path.to_str().unwrap())
    );
    assert!(
        std::fs::read_to_string(first["todosPath"].as_str().unwrap())
            .unwrap()
            .contains("created result.txt")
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
    let other_path = write_planning_plan("different-plan", "## Goal\nDifferent work\n");
    rt.bind_plan_file_for_test(other_path);
    let second = rt.workers.resume(rt, &resume, "resume").await.unwrap();
    for k in [
        "id",
        "branch",
        "name",
        "planPath",
        "baseCommit",
        "repo",
        "todosPath",
        "worktreePath",
    ] {
        assert_eq!(first[k], second[k], "{k}");
    }
    let done = report(rt, &followups).await;
    assert_eq!(done["report"]["commitCount"], 2, "{done}");
    assert!(done["report"].get("planTodos").is_none());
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
    assert_eq!(remaining_work, ["- t1 (pending)"]);
    rt.cleanup_finished_worker_branches();
    assert!(git(repo, &["branch", "--list", branch]).is_empty());
    let (_hold, gate) = tokio::sync::oneshot::channel();
    main.streams.lock().push(RecordingStreamPlan::Gated(gate));
    let third = rt.workers.resume(rt, &resume, "after-merge").await.unwrap();
    assert_eq!(third["id"], first["id"]);
    assert_eq!(third["description"], first["description"]);
    assert_eq!(third["baseCommit"], integrated);
    fx.registry.record_activity(
        "parent-binding",
        id.as_str().unwrap(),
        "Waiting for background shell…",
    );
    let stopping = fx
        .registry
        .stop_child("parent-binding", id.as_str().unwrap())
        .unwrap();
    assert!(stopping.activity.is_empty());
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
    let row = fx
        .registry
        .child_rows("parent-binding")
        .into_iter()
        .find(|r| id == &r.id)
        .unwrap();
    assert_eq!(row.tool_call_id.as_deref(), Some("first-job"));
    assert_eq!(fourth["baseCommit"], integrated);
    let _ = report(rt, &followups).await;
    let reqs = requests.lock();
    let resumed = reqs
        .iter()
        .find(|req| {
            req.messages.last().and_then(|m| m.text_content()) == Some("resume after cleanup")
        })
        .unwrap();
    assert_worker_system_ticket(resumed, &first);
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
        .filter_map(|m| serde_json::from_str::<Value>(m).ok())
        .any(|result| result["todos_path"] == first["todosPath"]));
}
