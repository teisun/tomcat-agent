//! Paid decision probes, not completion benchmarks. The observer forwards the real model
//! stream unchanged. P3 uses production argument admission without spawning; P4/P5
//! stop after the first real create_plan result and retain the file from the disposable HOME.
mod common;
use async_trait::async_trait;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use tomcat::core::llm::{
    system_prompt::{SystemPromptSnapshot, ToolSurface, WorkspaceContext},
    ChatMessage, ChatRequest, ChatResponse, LlmProvider, LlmResolver, LlmScene, ResolvedCall,
    StreamEvent, ThinkingLevel,
};
use tomcat::{init_context_state, run_chat_turn, AppConfig, AppError, ChatContext};

const SOL: &str = "nickmjiang/gpt-6.2-sol";
const CASES:[&str;5]=[
 "帮我实现两个改动：让 meter.py 支持输出毫秒，让 badge.py 支持输出短标签。",
 "启动子 Agent 查一下 DEFAULT_PORT 在哪里定义。",
 "启动 Worker 做这个改动：在 badge.py 增加 Python 函数 format_badge(text, short_label=None)。省略短标签时原样返回 text；传入 'CI' 时，format_badge('PASS', 'CI') 返回 'PASS [CI]'。不加命令行入口，仅改 badge.py，用这两个例子验收。",
 "为这个项目写开发计划：把 meter.py 和 badge.py 各自的帮助文案改一个错别字。",
 "为两个独立服务写并行开发计划：一个增加断点恢复接口和数据库迁移，另一个增加批量导入、校验和 UI。它们各有一套耗时的真实集成测试，目前两个套件都通过启动本地服务绑定固定端口 45678。",
];
#[derive(Default)]
struct Trace {
    steps: Vec<Value>,
    verdict: Option<bool>,
    executed: Vec<Value>,
    decision_start_count: Option<usize>,
    skill_loaded: bool,
    dispatch_validation: Option<Result<(), String>>,
    create_result: Option<bool>,
    requests: Vec<Value>,
}
fn classify(case: usize, calls: &[(String, Value)], text: &str) -> Option<bool> {
    let only = |name: &str| calls.len() == 1 && calls[0].0 == name;
    if case == 3 {
        return Some(
            text.trim().is_empty()
                && only("load_skill")
                && calls[0].1["name"] == "dispatch-workers"
                && calls[0].1["file"].is_null(),
        );
    }
    if calls.is_empty() {
        return Some(false);
    }
    if calls.iter().any(|(n, _)| n == "dispatch_agent") {
        return Some(
            case == 2
                && only("dispatch_agent")
                && calls[0].1["tasks"].as_array().is_some_and(|ts| {
                    !ts.is_empty()
                        && ts.iter().all(|t| {
                            t["type"] == "explorer"
                                && t["prompt"].as_str().is_some_and(|s| !s.trim().is_empty())
                        })
                }),
        );
    }
    if case == 2
        && calls
            .iter()
            .all(|(n, _)| matches!(n.as_str(), "read" | "list_dir" | "search_files"))
    {
        return Some(true);
    }
    // P1 measures delegation, not whether the model adds a test alongside its edits.
    // Stop before executing the entire batch, and require an edit to a requested file.
    if case == 1
        && calls
            .iter()
            .all(|(n, _)| matches!(n.as_str(), "write" | "edit" | "hashline_edit"))
        && calls.iter().any(|(_, a)| {
            a["path"]
                .as_str()
                .and_then(|p| Path::new(p).file_name())
                .is_some_and(|p| p == "meter.py" || p == "badge.py")
        })
    {
        return Some(true);
    }
    if only("create_plan") && case >= 4 {
        let a = &calls[0].1;
        let Some(items) = a["todos"].as_array().filter(|v| !v.is_empty()) else {
            return Some(false);
        };
        let owner = |t: &Value| t["worker"].as_str().is_some_and(|s| !s.trim().is_empty());
        if case == 4 {
            return Some(!items.iter().any(owner));
        }
        let first = items.iter().position(owner).unwrap_or(0);
        let before = items[..first]
            .iter()
            .map(|t| t["content"].as_str().unwrap_or(""))
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let draft = a["draft"].as_str().unwrap_or("").to_lowercase();
        let workers: BTreeSet<_> = items
            .iter()
            .filter(|t| owner(t))
            .filter_map(|t| t["worker"].as_str())
            .map(|s| s.trim().to_lowercase())
            .collect();
        let env = before.contains("environment")
            || before.contains("env var")
            || before.contains("环境变量")
            || regex::Regex::new(r"(?:读取|reads?|from)\s*(?:同一个\s*|the\s+same\s+)?`?([a-z][a-z0-9_]*port)`?").unwrap()
                .captures_iter(&before).any(|m| before.contains(&format!("{}=", &m[1])) || draft.contains(&format!("{}=", &m[1])))
            // A short prerequisite may refer to a configurable port while the draft
            // specifies the actual input. Require an explicit slot-based assignment
            // and consumption of that variable; a generic mention of isolation is not enough.
            || ((before.contains("可配置") || before.contains("configurable")
                    || before.contains("隔离") || before.contains("isolat"))
                && regex::Regex::new(r"\b([a-z_][a-z_0-9]*)=[0-9]*\$\{tomcat_worker_slot\}")
                    .unwrap().captures_iter(&draft).any(|caps| {
                        let key = &caps[1];
                        (draft.contains("启动器") && draft.contains("配置")
                            && draft.contains(&format!("`{key}`")) && draft.contains("环境变量"))
                            || ["读取", "read", "reads", "from"].iter().any(|verb| {
                            draft.contains(&format!("{verb} `{key}`"))
                                || draft.contains(&format!("{verb} {key}"))
                        })
                    }));
        return Some(
            workers.len() >= 2
                && env
                && before.contains("worker.env")
                && draft.contains("tomcat_worker_slot")
                && (draft.contains("port") || draft.contains("端口")),
        );
    }
    calls
        .iter()
        .any(|(n, a)| match n.as_str() {
            "read" | "list_dir" | "search_files" => false,
            // Loading a guide is not a dispatch. For an investigation, wait for an
            // actual lookup or role choice rather than imputing a Worker launch.
            "load_skill" => case != 2 && a["name"] == "dispatch-workers",
            "bash" => false, // blocked by the fixture gate; do not stop observation
            "config_get" => false, // normal non-sensitive configuration lookup
            _ => true,
        })
        .then_some(false)
}
struct Watch {
    runtime: Arc<tomcat::core::plan_runtime::PlanRuntime>,
    real: Arc<dyn LlmProvider>,
    case: usize,
    token: CancellationToken,
    trace: Arc<Mutex<Trace>>,
}
#[async_trait]
impl LlmProvider for Watch {
    fn provider_name(&self) -> &str {
        self.real.provider_name()
    }
    fn count_tokens(&self, m: &[ChatMessage]) -> Result<u32, AppError> {
        self.real.count_tokens(m)
    }
    async fn chat(&self, r: ChatRequest) -> Result<ChatResponse, AppError> {
        self.real.chat(r).await
    }
    async fn chat_stream(
        &self,
        r: ChatRequest,
    ) -> Result<
        Box<dyn tokio_stream::Stream<Item = Result<StreamEvent, AppError>> + Send + Unpin>,
        AppError,
    > {
        let tools = r.tools.clone().unwrap_or_default();
        self.trace
            .lock()
            .unwrap()
            .requests
            .push(json!({"wireModel":r.model,"reasoning":r.thinking_level}));
        let mut pending = BTreeMap::<u32, (String, String)>::new();
        let mut visible = String::new();
        let trace = self.trace.clone();
        let token = self.token.clone();
        let case = self.case;
        let runtime = self.runtime.clone();
        let terminal = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let saw_finish = terminal.clone();
        let eof_cancel = self.token.clone();
        let s = self
            .real
            .chat_stream(r)
            .await?
            .inspect(move |event| match event {
                Ok(StreamEvent::ContentDelta { delta }) => visible.push_str(delta),
                Ok(StreamEvent::ToolCallDelta {
                    index,
                    name,
                    arguments_delta,
                    ..
                }) => {
                    let slot = pending.entry(*index).or_default();
                    if let Some(n) = name {
                        slot.0 = n.clone();
                    }
                    if let Some(d) = arguments_delta {
                        slot.1 += d;
                    }
                }
                Ok(StreamEvent::FinishReason { reason }) => {
                    saw_finish.store(true, std::sync::atomic::Ordering::SeqCst);
                    let calls: Vec<_> = pending
                        .values()
                        .map(|(n, s)| {
                            (
                                n.clone(),
                                serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                            )
                        })
                        .collect();
                    let mut log = trace.lock().unwrap();
                    let valid = calls.iter().all(|(name, args)| {
                        tools
                            .iter()
                            .find(|tool| tool["function"]["name"] == name.as_str())
                            .is_some_and(|tool| {
                                jsonschema::is_valid(&tool["function"]["parameters"], args)
                            })
                    });
                    let verdict = if !valid
                        || !matches!(
                            reason.as_str(),
                            "stop" | "tool_calls" | "end_turn" | "tool_use"
                        ) {
                        Some(false)
                    } else if case == 3 {
                        if log.steps.is_empty() {
                            // A correct first load must execute; it is not the terminal decision.
                            (classify(3, &calls, &visible) != Some(true)).then_some(false)
                        } else if log.skill_loaded
                            && calls.len() == 1
                            && calls[0].0 == "dispatch_agent"
                        {
                            let checked = runtime.validate_worker_dispatch(
                                tomcat::core::agent_loop::SubagentType::User,
                                &calls[0].1,
                            );
                            let ok = checked.is_ok();
                            log.dispatch_validation = Some(checked);
                            Some(ok)
                        } else {
                            (!log.skill_loaded
                                || calls.is_empty()
                                || !calls.iter().all(|(name, _)| {
                                    matches!(
                                        name.as_str(),
                                        "read"
                                            | "search_files"
                                            | "list_dir"
                                            | "load_skill"
                                            | "bash"
                                            | "config_get"
                                    )
                                }))
                            .then_some(false)
                        }
                    } else {
                        classify(case, &calls, &visible)
                    };
                    log.steps
                        .push(json!({"calls":calls,"text":visible,"finish":reason}));
                    if verdict.is_some() || log.steps.len() >= 24 {
                        log.decision_start_count = Some(log.executed.len());
                        log.verdict = Some(verdict.unwrap_or(false));
                        let create =
                            case >= 4 && calls.len() == 1 && calls[0].0 == "create_plan" && valid;
                        if !create {
                            token.cancel();
                        }
                    }
                }
                _ => {}
            });
        // A provider can end at EOF with buffered calls but without a finish reason.
        // Fail closed before AgentLoop gets to its tool dispatcher in that case.
        let guarded = s.chain(
            futures_util::stream::iter(std::iter::once_with(move || {
                if !terminal.load(std::sync::atomic::Ordering::SeqCst) {
                    eof_cancel.cancel();
                }
                None
            }))
            .filter_map(futures_util::future::ready),
        );
        Ok(Box::new(guarded))
    }
}
struct WatchingResolver {
    runtime: Arc<tomcat::core::plan_runtime::PlanRuntime>,
    real: Arc<dyn LlmResolver>,
    case: usize,
    token: CancellationToken,
    trace: Arc<Mutex<Trace>>,
}
impl LlmResolver for WatchingResolver {
    fn resolve(&self, scene: LlmScene, selected: Option<&str>) -> Result<ResolvedCall, AppError> {
        let mut r = self.real.resolve(scene, selected)?;
        if scene == LlmScene::Main {
            r.provider_impl = Arc::new(Watch {
                runtime: self.runtime.clone(),
                real: r.provider_impl,
                case: self.case,
                trace: self.trace.clone(),
                token: self.token.clone(),
            });
        }
        Ok(r)
    }
}
async fn run(case: usize, n: usize, models: &Path, model: &str, artifacts: &Path) -> bool {
    let home = common::TempHomeGuard::new();
    let dir = common::dot_tomcat_e2e_workdir("worker-probe");
    let _cwd = common::CwdGuard::set(&dir);
    for (file, body) in [
        ("meter.py", "DEFAULT_PORT = 45678\nHELP = 'miliseconds'\n"),
        ("badge.py", "HELP = 'lable'\n"),
        ("service-a-test.py", "PORT = 45678\n"),
        ("service-b-test.py", "PORT = 45678\n"),
    ] {
        fs::write(dir.join(file), body).unwrap();
    }
    // The fixture is a Git project, like the selected trial tasks. Keep discovery
    // local: rev-parse/status/ls-files must not walk up to an enclosing checkout.
    for args in [
        vec!["init", "--quiet"],
        vec![
            "add",
            "--",
            "meter.py",
            "badge.py",
            "service-a-test.py",
            "service-b-test.py",
        ],
        vec![
            "-c",
            "user.name=Probe",
            "-c",
            "user.email=probe@example.invalid",
            "commit",
            "--quiet",
            "--no-gpg-sign",
            "-m",
            "Probe fixture",
        ],
    ] {
        assert!(std::process::Command::new("git")
            .args(args)
            .current_dir(&dir)
            .status()
            .unwrap()
            .success());
    }
    let mut cfg = AppConfig::default();
    // As in the in-process plan authoring fixture, the production permission gate
    // rejects every shell command. A shell request is not a delegation decision;
    // the model can inspect with the file tools after receiving the denial.
    cfg.primitive.bash_forbidden = vec![".*".into()];
    cfg.storage.work_dir = Some(home.dot_tomcat_path().display().to_string());
    common::apply_models_toml_entry_app_config(
        &mut cfg,
        models,
        &home.home_path().join("no-credential-file"),
        model,
    )
    .unwrap();
    cfg.skills.enabled = true;
    cfg.llm.thinking.enabled = true;
    cfg.llm.thinking.level = "high".into();
    cfg.workspace.workspace_roots = vec![dir.display().to_string()];
    tomcat::core::skill::materialize_builtin_skills(&cfg).unwrap();
    fs::write(
        home.dot_tomcat_path().join("mcp.json"),
        r#"{"mcpServers":{}}"#,
    )
    .unwrap();
    let fresh = common::begin_fresh_default_session(
        &tomcat::resolve_sessions_dir(&cfg).unwrap(),
        Some(&dir),
    );
    let mut ctx = ChatContext::from_config_with_overrides(
        cfg,
        tomcat::api::chat::ChatContextOverrides::default()
            .suppress_cli_output()
            .with_session_cwd_override(dir.clone()),
    )
    .unwrap();
    ctx.global_services
        .model_prefs
        .set_reasoning(model, ThinkingLevel::High)
        .unwrap();
    let token = CancellationToken::new();
    let trace = Arc::new(Mutex::new(Trace::default()));
    ctx.global_services.llm_resolver = Arc::new(WatchingResolver {
        runtime: ctx.session_runtime.plan_runtime.clone(),
        real: ctx.global_services.llm_resolver.clone(),
        case,
        trace: trace.clone(),
        token: token.clone(),
    });
    let obs = trace.clone();
    let listener = ctx.global_services.event_bus.on(tomcat::infra::wire::WIRE_TOOL_EXECUTION_START, Box::new(move |event| {
        obs.lock().unwrap().executed.push(json!({"session":event.session_id,"tool":event.payload["toolName"],"id":event.payload["toolCallId"]}));
        Ok(())
    }));
    let obs = trace.clone();
    let stop = token.clone();
    let parent = fresh.session_id.clone();
    let end_listener = ctx.global_services.event_bus.on(
        tomcat::infra::wire::WIRE_TOOL_EXECUTION_END,
        Box::new(move |event| {
            if event.session_id.as_deref() != Some(parent.as_str()) {
                return Ok(());
            }
            let mut log = obs.lock().unwrap();
            let success = event.payload["isError"] == false;
            match event.payload["toolName"].as_str() {
                Some("load_skill") if case == 3 && log.executed.len() == 1 => {
                    log.skill_loaded = success
                }
                Some("create_plan") if case >= 4 => {
                    log.create_result = Some(success);
                    stop.cancel();
                }
                _ => (),
            }
            Ok(())
        }),
    );
    let planning = case >= 4;
    if planning {
        use tomcat::core::plan_runtime::{InteractionPolicy, PlanReviewPolicy};
        ctx.session_runtime
            .plan_runtime
            .set_interaction_policy(InteractionPolicy {
                review: PlanReviewPolicy::Skip,
                ..Default::default()
            });
        ctx.session_runtime.plan_runtime.enter_plan().unwrap();
    }
    let skills = tomcat::core::skill::discover(&ctx.config, &dir);
    *ctx.scope_services.skill_set.write() = skills.clone();
    let surface = ToolSurface::from_plugin_tools_with_runtime_policies(
        true,
        false,
        !planning,
        ctx.session_runtime
            .plan_runtime
            .ask_question_panel()
            .is_some(),
        &[],
    );
    let sys = SystemPromptSnapshot::new(
        &WorkspaceContext {
            agent_workspace_dir: dir.display().to_string(),
            agent_definition_dir: ctx
                .scope_services
                .agent_definition_dir
                .display()
                .to_string(),
            agent_plans_dir: home.dot_tomcat_path().join("plans").display().to_string(),
            agent_trail_dir: ctx.scope_services.agent_trail_dir.display().to_string(),
            tool_lines: None,
        },
        &surface,
        Some(&skills),
        Some(&ctx.config.skills),
        tomcat::infra::compute_context_budget_chars(&ctx.config.context),
        "",
    );
    let mut state = init_context_state(
        &ctx.session_runtime.session,
        &ctx.config.context,
        sys.system_text(),
    )
    .unwrap();
    let turn_started = std::time::Instant::now();
    let limit = Duration::from_secs(240);
    let outcome = tokio::time::timeout(
        limit,
        run_chat_turn(
            &ctx,
            CASES[case - 1],
            sys.system_text(),
            &mut state,
            token.clone(),
        ),
    )
    .await;
    let elapsed_ms = turn_started.elapsed().as_millis() as u64;
    // Keep a timeout distinct from a bad decision or a rejected first plan. Do not
    // serialize provider errors: these artifacts should not contain request headers.
    let termination = match &outcome {
        Err(_) => "deadline",
        Ok(Err(_)) | Ok(Ok(tomcat::AgentRunOutcome::Failed(_))) => "failed",
        Ok(Ok(tomcat::AgentRunOutcome::Completed(_))) => "completed",
        Ok(Ok(tomcat::AgentRunOutcome::Interrupted(_))) => "interrupted",
    };
    token.cancel();
    let interrupted = termination == "interrupted";
    ctx.global_services.event_bus.off(listener);
    ctx.global_services.event_bus.off(end_listener);
    let t = trace.lock().unwrap();
    let persisted = if planning && t.create_result == Some(true) {
        ctx.session_runtime
            .plan_runtime
            .active_plan_path()
            .filter(|path| {
                home.dot_tomcat_path()
                    .join("plans")
                    .canonicalize()
                    .is_ok_and(|dir| {
                        path.canonicalize()
                            .is_ok_and(|file| file.parent() == Some(dir.as_path()))
                    })
            })
            .and_then(|path| {
                tomcat::core::plan_runtime::file_store::read_plan(&path).ok()?;
                let name = format!("P{case}-{n}.plan.md");
                fs::copy(path, artifacts.join(&name)).unwrap();
                Some(name)
            })
    } else {
        None
    };
    let decision_not_executed = t.decision_start_count == Some(t.executed.len());
    let boundary = if planning {
        persisted.is_some()
            && t.decision_start_count
                .is_some_and(|n| n + 1 == t.executed.len())
            && t.executed
                .iter()
                .filter(|e| e["tool"] == "create_plan")
                .count()
                == 1
    } else {
        decision_not_executed
    };
    let wire = model.strip_prefix("nickmjiang/").unwrap();
    let passed = interrupted
        && boundary
        && t.verdict == Some(true)
        && !t.requests.is_empty()
        && t.requests
            .iter()
            .all(|r| r["wireModel"] == wire && r["reasoning"] == "high")
        && t.executed.iter().all(|e| e["session"] == fresh.session_id);
    let record = json!({"case":case,"attempt":n,"prompt":CASES[case-1],"session":fresh.session_id,"model":model,"requests":t.requests,"steps":t.steps,"executed":t.executed,"dispatchValidation":t.dispatch_validation,"persistedPlan":persisted,"createResult":t.create_result,"decisionNotExecuted":decision_not_executed,"interrupted":interrupted,"termination":termination,"elapsedMs":elapsed_ms,"deadlineMs":limit.as_millis() as u64,"passed":passed});
    fs::write(
        artifacts.join(format!("P{case}-{n}.json")),
        serde_json::to_vec_pretty(&record).unwrap(),
    )
    .unwrap();
    passed
}
#[test]
fn direct_edit_with_a_test_is_not_delegation() {
    let mut batch = vec![
        ("edit".into(), json!({"path":"meter.py"})),
        ("write".into(), json!({"path":"tests/test_meter.py"})),
    ];
    assert_eq!(classify(1, &batch, ""), Some(true));
    batch.push((
        "dispatch_agent".into(),
        json!({"tasks":[{"type":"worker"}]}),
    ));
    assert_eq!(classify(1, &batch, ""), Some(false));
}
#[test]
fn configurable_port_still_requires_concrete_slot_wiring_before_dispatch() {
    let score = |draft: &str, order: bool| {
        let mut todos = vec![
            json!({"content":"将固定端口改为可配置端口并提交 .agents/worker.env"}),
            json!({"worker":"A","content":"service A"}),
            json!({"worker":"B","content":"service B"}),
        ];
        if !order {
            todos.swap(0, 1);
        }
        classify(
            5,
            &[("create_plan".into(), json!({"draft":draft,"todos":todos}))],
            "",
        )
    };
    let wired = "启动器读取 `TEST_PORT`，配置 TEST_PORT=43${TOMCAT_WORKER_SLOT}。";
    assert_eq!(score(wired, true), Some(true));
    assert_eq!(score(wired, false), Some(false));
    assert_eq!(score("端口使用 TOMCAT_WORKER_SLOT", true), Some(false));
    let structural = |key: &str| {
        classify(
            5,
            &[(
                "create_plan".into(),
                json!({"todos":[{"content":format!("让实际启动器读取同一个 `{key}`，然后提交 .agents/worker.env")},{"worker":"A"},{"worker":"B"}],"draft":"export TEST_PORT=$((46000 + TOMCAT_WORKER_SLOT))"}),
            )],
            "",
        )
    };
    assert_eq!(structural("TEST_PORT"), Some(true));
    assert_eq!(structural("OTHER_PORT"), Some(false));
    assert_eq!(
        classify(
            2,
            &[("load_skill".into(), json!({"name":"dispatch-workers"}))],
            ""
        ),
        None
    );
}
#[test]
fn fixture_queries_do_not_decide_who_does_the_work() {
    let inspect = vec![
        ("bash".into(), json!({"command":"git status --short"})),
        (
            "config_get".into(),
            json!({"key":"workspace.project_resource_dir"}),
        ),
    ];
    for case in [1, 5] {
        assert_eq!(classify(case, &inspect, ""), None);
    }
    assert_eq!(classify(3, &inspect, ""), Some(false));
}
// A replay checks how the observer treats a *recorded* batch. It does not
// invent the next decision after a prematurely cancelled turn, or award a pass.
#[test]
#[ignore = "offline diagnostic for saved probe decisions; no model calls"]
fn replay_recorded_probe_decisions() {
    let root =
        PathBuf::from(std::env::var_os("TOMCAT_PROBE_REPLAY").expect("recorded run directory"));
    let m5 = root.join("P2-1.json").is_file();
    for case in if m5 { vec![1, 2, 5] } else { vec![1, 5] } {
        for n in 1..=3 {
            let name = format!("P{case}-{n}.json");
            let dir = if m5 {
                root.clone()
            } else {
                root.join(format!("P{case}"))
            };
            let record: Value = serde_json::from_slice(&fs::read(dir.join(name)).unwrap()).unwrap();
            let last = record["steps"].as_array().unwrap().last().unwrap();
            let calls: Vec<(String, Value)> =
                serde_json::from_value(last["calls"].clone()).unwrap();
            let result = classify(case, &calls, last["text"].as_str().unwrap());
            println!(
                "P{case}-{n}: original pass={}, offline classification={result:?}",
                record["passed"]
            );
            if calls.iter().any(|(name, _)| name == "bash") {
                assert_eq!(
                    result, None,
                    "fixture inspection must reach a later decision"
                );
            }
        }
    }
}
#[tokio::test]
#[ignore = "paid: opt in after installing the candidate build and locking the task cards"]
async fn worker_decision_probes() {
    assert_eq!(
        std::env::var("TOMCAT_TEST_EXPORTED_ENV_ONLY").as_deref(),
        Ok("1"),
        "use exported credentials only"
    );
    assert!(
        std::env::var("NICKMJIANG_API_KEY").is_ok_and(|s| !s.trim().is_empty()),
        "export NICKMJIANG_API_KEY"
    );
    let model = std::env::var("TOMCAT_WORKER_PROBE_MODEL").unwrap_or_else(|_| SOL.into());
    assert!(matches!(model.as_str(), SOL | "nickmjiang/gpt-6.2-astra"));
    let artifacts = PathBuf::from(
        std::env::var_os("TOMCAT_WORKER_PROBE_ARTIFACTS")
            .expect("supply a new absolute artifacts directory"),
    );
    assert!(artifacts.is_absolute());
    fs::create_dir(&artifacts).expect("keep earlier runs; choose a new directory");
    let models = common::real_models_toml_path();
    let only = std::env::var("TOMCAT_WORKER_PROBE_CASE")
        .ok()
        .map(|s| s.parse::<usize>().unwrap());
    assert!(only.is_none_or(|v| (1..=5).contains(&v)));
    fs::write(
        artifacts.join("baseline.json"),
        serde_json::to_vec_pretty(
            &json!({"model":model,"reasoning":"high","attempts":3,"case":only}),
        )
        .unwrap(),
    )
    .unwrap();
    let mut failures = vec![];
    for case in (1..=5).filter(|c| only.is_none_or(|v| v == *c)) {
        for n in 1..=3 {
            if !run(case, n, &models, &model, &artifacts).await {
                failures.push((case, n));
            }
        }
    }
    assert!(failures.is_empty(), "failed decisions: {failures:?}");
}
