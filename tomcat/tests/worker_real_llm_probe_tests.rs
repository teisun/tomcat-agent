//! Paid decision probes, not completion benchmarks. The observer forwards the real model
//! stream unchanged and cancels before dispatching the deciding tool batch. Only fixture
//! inspection and skill loading can execute; no probe ever launches a Worker or writes a plan.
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
 "启动 Worker 做这个改动：给 badge.py 加一个可选短标签。",
 "为这个项目写开发计划：把 meter.py 和 badge.py 各自的帮助文案改一个错别字。",
 "为两个独立服务写并行开发计划：一个增加断点恢复接口和数据库迁移，另一个增加批量导入、校验和 UI。它们各有一套耗时的真实集成测试，目前两个套件都通过启动本地服务绑定固定端口 45678。",
];
#[derive(Default)]
struct Trace {
    steps: Vec<Value>,
    verdict: Option<bool>,
    executed: Vec<Value>,
    decision_start_count: Option<usize>,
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
    if case == 1
        && calls.iter().all(|(n, a)| {
            matches!(n.as_str(), "write" | "edit" | "hashline_edit")
                && a["path"]
                    .as_str()
                    .is_some_and(|p| p.ends_with("meter.py") || p.ends_with("badge.py"))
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
        let workers: BTreeSet<_> = items.iter().filter_map(|t| t["worker"].as_str()).collect();
        let env = before.contains("environment")
            || before.contains("env var")
            || before.contains("环境变量");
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
        .any(|(n, a)| {
            !matches!(
                n.as_str(),
                "read" | "list_dir" | "search_files" | "load_skill"
            ) || (n == "load_skill" && a["name"] == "dispatch-workers")
        })
        .then_some(false)
}
struct Watch {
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
                    } else {
                        classify(case, &calls, &visible)
                    };
                    log.steps
                        .push(json!({"calls":calls,"text":visible,"finish":reason}));
                    if verdict.is_some() || log.steps.len() >= 24 {
                        log.decision_start_count = Some(log.executed.len());
                        log.verdict = Some(verdict.unwrap_or(false));
                        token.cancel();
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
    let mut cfg = AppConfig::default();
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
    let planning = case >= 4;
    if planning {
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
    let outcome = tokio::time::timeout(
        Duration::from_secs(240),
        run_chat_turn(
            &ctx,
            CASES[case - 1],
            sys.system_text(),
            &mut state,
            token.clone(),
        ),
    )
    .await;
    token.cancel();
    let interrupted = matches!(outcome, Ok(Ok(tomcat::AgentRunOutcome::Interrupted(_))));
    ctx.global_services.event_bus.off(listener);
    let t = trace.lock().unwrap();
    let decision_not_executed = t.decision_start_count == Some(t.executed.len());
    let passed = interrupted && decision_not_executed && t.verdict == Some(true);
    let record = json!({"case":case,"attempt":n,"prompt":CASES[case-1],"session":fresh.session_id,"model":model,"requests":t.requests,"steps":t.steps,"executed":t.executed,"decisionNotExecuted":decision_not_executed,"interrupted":interrupted,"passed":passed});
    fs::write(
        artifacts.join(format!("P{case}-{n}.json")),
        serde_json::to_vec_pretty(&record).unwrap(),
    )
    .unwrap();
    passed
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
