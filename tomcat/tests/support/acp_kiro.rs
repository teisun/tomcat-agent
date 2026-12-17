//! Replay the two distinct Multica Kiro clients against a disposable real service.
use super::*;
use common::serve::captured_non_title_requests;

pub(super) fn start(fx: &ServiceFixture) -> ServeChild {
    let mut command = fx.command();
    command.args(["compat", "kiro", "acp", "--trust-all-tools"]);
    spawn_serve_command(command)
}

fn fixture(url: &str) -> ServiceFixture {
    let fx = ServiceFixture::new(url);
    // Use a private key slot so the fixture cannot enable other built-in OpenAI models.
    let home = fx.0.home_path.join(".tomcat");
    std::fs::write(home.join("assets/.env"), "KIRO_FIXTURE_API_KEY=dummy-key\n").unwrap();
    let path = home.join("models.toml");
    let mut models = std::fs::read_to_string(&path)
        .unwrap()
        .replace(
            "provider = \"openai\"",
            "provider = \"openai\"\napi_key_env = \"KIRO_FIXTURE_API_KEY\"",
        )
        .replace(
            "id = \"utility-flash\"",
            "id = \"utility-flash\"\nsupported_reasoning_levels = []",
        );
    models.push_str(&format!(
        r#"
[[models]]
id = "keyless-model"
api = "openai"
provider = "keyless"
api_key_env = "KIRO_MISSING_API_KEY"
base_url = "{url}"
capabilities = {{ vision = false, files = false, tools = true, reasoning = true, web_search = false }}
"#
    ));
    std::fs::write(path, models).unwrap();
    fx
}

fn task(fx: &ServiceFixture) -> ServeChild {
    let mut client = start(fx);
    initialize(&mut client);
    client
}

fn probe(client: &mut ServeChild) {
    ok(&request(
        client,
        json!(1),
        "initialize",
        json!({"protocolVersion":1,"clientCapabilities":{},
        "clientInfo":{"name":"multica-model-discovery","version":"0.1.0"}}),
    ));
}

fn error(frames: &[Value]) -> &str {
    frames.last().unwrap()["error"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("expected error: {frames:?}"))
}

fn select(client: &mut ServeChild, id: &str, model: &str) -> Vec<Value> {
    request(
        client,
        json!(3),
        "session/set_model",
        json!({"sessionId":id,"modelId":model}),
    )
}

fn effort(client: &mut ServeChild, id: &str, level: &str) -> Vec<Value> {
    request(
        client,
        json!(4),
        "_kiro.dev/commands/execute",
        json!({"sessionId":id,"command":{"command":"effort","args":{"level":level}}}),
    )
}

fn turn(client: &mut ServeChild, id: &str) -> Vec<Value> {
    let blocks = json!([{"type":"text","text":"unique-fixture-input"}]);
    request(
        client,
        json!(5),
        "session/prompt",
        json!({"sessionId":id,"prompt":blocks,"content":blocks}),
    )
}

fn load(client: &mut ServeChild, id: &str, cwd: &std::path::Path) -> Vec<Value> {
    request(
        client,
        json!(2),
        "session/load",
        json!({"sessionId":id,"cwd":cwd,"mcpServers":[]}),
    )
}

#[test]
fn kiro_usage_reports_only_this_prompt_and_keeps_cache_buckets_disjoint() {
    use common::serve::ScriptedPart;
    let samples: Vec<Vec<Value>> =
        serde_json::from_str(include_str!("../fixtures/serve/kiro-usage.json")).unwrap();
    let server = spawn_scripted_openai_stream_server_with_auto_title(
        samples
            .into_iter()
            .map(|events| {
                response(
                    events
                        .into_iter()
                        .map(|event| ScriptedPart {
                            delay_ms: 0,
                            body: format!(
                                "event: {}\ndata: {event}\n\n",
                                event["type"].as_str().unwrap()
                            ),
                        })
                        .collect(),
                )
            })
            .collect(),
    );
    let fx = fixture(&server.base_url);
    let models = fx.0.home_path.join(".tomcat/models.toml");
    let mut config = std::fs::read_to_string(&models).unwrap();
    config.push_str(&format!(r#"
[[models]]
id = "usage-fixture"
api = "anthropic-messages"
provider = "anthropic"
api_key_env = "KIRO_FIXTURE_API_KEY"
base_url = "{}"
capabilities = {{ vision = false, files = false, tools = true, reasoning = false, web_search = false }}
"#,server.base_url));
    std::fs::write(models, config).unwrap();
    let mut client = task(&fx);
    let id = new_session(&mut client, &fx.0.workspace);
    ok(&select(&mut client, &id, "usage-fixture"));
    for (input, output, read, write, total) in [(165, 40, 30, 5, 240), (28, 7, 10, 2, 47)] {
        let frames = turn(&mut client, &id);
        assert_eq!(
            ok(&frames)["usage"],
            json!({"inputTokens":input,"outputTokens":output,
            "cachedReadTokens":read,"cachedWriteTokens":write,"totalTokens":total})
        );
        assert_eq!(
            frames
                .iter()
                .filter(|f| f["result"].get("usage").is_some())
                .count(),
            1
        );
    }
    close(client);
    assert_eq!(captured_non_title_requests(&server).len(), 3);
}

#[test]
fn discovery_is_a_single_read_only_snapshot_and_cannot_change_standard_acp() {
    let server = spawn_scripted_openai_stream_server_with_auto_title(vec![]);
    let fx = fixture(&server.base_url);
    fx.configure(|cfg| cfg.llm.thinking.level = "medium".into());
    let mut standard = spawn(&fx);
    probe(&mut standard); // A name alone is not a compatibility opt-in.
    let active = new_session(&mut standard, &fx.0.workspace);
    error(&select(&mut standard, &active, "gpt-5.4"));
    assert_eq!(
        error(&load(&mut standard, "missing-fixture", &fx.0.workspace)),
        "unknown_session"
    );
    let store =
        fx.0.home_path
            .join(".tomcat/agents/main/sessions/sessions.json");
    let before = std::fs::read(&store).unwrap();
    let mut cmd = fx.command();
    cmd.args(["compat", "kiro", "acp"]);
    let mut p = spawn_serve_command(cmd);
    let early = request(
        &mut p,
        json!(0),
        "session/new",
        json!({"cwd":fx.0.workspace,"mcpServers":[]}),
    );
    assert_eq!(error(&early), "not_initialized");
    probe(&mut p);
    error(&load(&mut p, &active, &fx.0.workspace));
    error(&request(
        &mut p,
        json!(2),
        "session/new",
        json!({"cwd":fx.0.workspace,"mcpServers":[{"command":"not-a-server","name":"private","args":[],"env":[]}]}),
    ));
    let created = request(
        &mut p,
        json!(2),
        "session/new",
        json!({"cwd":fx.0.workspace,"mcpServers":[]}),
    );
    let reply = ok(&created);
    let id = reply["sessionId"].as_str().unwrap();
    assert_eq!(reply["models"]["currentModelId"], "gpt-5.4");
    let models = reply["models"]["availableModels"].as_array().unwrap();
    assert_eq!(models.len(), 2, "{models:?}");
    for model in ["gpt-5.4", "utility-flash"] {
        assert!(models.contains(&json!({"modelId":model,"name":model})));
    }
    assert!(reply.get("configOptions").is_none());
    let opts = |p: &mut ServeChild, session: &str| {
        request(
            p,
            json!(3),
            "_kiro.dev/commands/options",
            json!({"command":"model","sessionId":session}),
        )
    };
    error(&opts(&mut p, &active));
    let options = opts(&mut p, id);
    let choices = ok(&options)["options"].as_array().unwrap();
    assert_eq!(choices.len(), models.len());
    let reasoning =
        |model: &str| &choices.iter().find(|v| v["value"] == model).unwrap()["reasoning"];
    let main = reasoning("gpt-5.4");
    assert_eq!(main["defaultEffort"], "medium");
    let levels = main["effortLevels"].as_array().unwrap();
    assert!(levels.contains(&main["defaultEffort"]));
    assert!(levels.contains(&json!("high")));
    assert_eq!(reasoning("utility-flash"), &json!({"effortLevels":[]}));
    for msg in [&created, &options] {
        let payload = serde_json::to_string(msg).unwrap();
        for private in ["dummy-key", "API_KEY", "127.0.0.1", "baseUrl"] {
            assert!(!payload.contains(private));
        }
    }
    error(&turn(&mut p, id));
    error(&select(&mut p, id, "gpt-5.4"));
    close(p);
    assert_eq!(std::fs::read(store).unwrap(), before);
    close(standard);
    assert!(server.captured_requests().is_empty());
}

#[test]
fn keyless_model_locks_out_prompt_without_changing_selection() {
    let server = spawn_scripted_openai_stream_server_with_auto_title(vec![]);
    let fx = fixture(&server.base_url);
    let mut client = task(&fx);
    let id = new_session(&mut client, &fx.0.workspace);
    ok(&select(&mut client, &id, "utility-flash"));
    assert_eq!(
        error(&select(&mut client, &id, "keyless-model")),
        "model_unavailable_check_service_catalog_and_credentials"
    );
    assert_eq!(error(&turn(&mut client, &id)), "session_config_failed");
    close(client);
    let mut resumed = task(&fx);
    let loaded = load(&mut resumed, &id, &fx.0.workspace);
    assert_eq!(ok(&loaded)["models"]["currentModelId"], "utility-flash");
    close(resumed);
    assert!(server.captured_requests().is_empty());
}

#[test]
fn effort_is_durable_across_processes_and_failed_setup_never_prompts() {
    let server = spawn_scripted_openai_stream_server_with_auto_title(
        (0..3)
            .map(|_| response(vec![sse_delta("ok"), sse_finish("stop"), sse_done()]))
            .collect(),
    );
    let fx = fixture(&server.base_url);
    fx.configure(|cfg| cfg.llm.thinking.level = "medium".into());
    let mut client = task(&fx);
    let id = new_session(&mut client, &fx.0.workspace);
    ok(&select(&mut client, &id, "gpt-5.4"));
    assert_eq!(ok(&effort(&mut client, &id, "high"))["success"], true);
    ok(&turn(&mut client, &id));
    close(client);
    let other = fx.0.home_path.join("other");
    std::fs::create_dir(&other).unwrap();
    // A live slot checks the cwd directly. A cold load rejects a foreign project
    // before checking its cwd. Neither case means the session record is gone.
    for (cold, expected) in [(false, "session_cwd_mismatch"), (true, "unknown_session")] {
        if cold {
            fx.action("stop");
        }
        let mut wrong = task(&fx);
        let denied = load(&mut wrong, &id, &other);
        assert_eq!(error(&denied), expected);
        close(wrong);
        let mut resumed = task(&fx);
        let loaded = load(&mut resumed, &id, &fx.0.workspace);
        assert_eq!(ok(&loaded)["models"]["currentModelId"], "gpt-5.4");
        ok(&select(&mut resumed, &id, "gpt-5.4"));
        let frames = turn(&mut resumed, &id);
        assert_eq!(text(&frames, "agent_message_chunk"), "ok");
        close(resumed);
    }
    let mut missing = task(&fx);
    assert_eq!(
        error(&load(&mut missing, "missing-fixture", &fx.0.workspace)),
        "session not found"
    );
    close(missing);
    let mut broken = task(&fx);
    ok(&load(&mut broken, &id, &fx.0.workspace));
    ok(&select(&mut broken, &id, "utility-flash"));
    error(&effort(&mut broken, &id, "high"));
    assert_eq!(error(&turn(&mut broken, &id)), "session_config_failed");
    close(broken);
    let calls = captured_non_title_requests(&server);
    assert_eq!(calls.len(), 3);
    for call in calls {
        let body: Value = serde_json::from_str(call.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["reasoning_effort"], "high");
        let last = body["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(
            last["content"]
                .to_string()
                .matches("unique-fixture-input")
                .count(),
            1
        );
    }
}

#[test]
fn automatic_host_approval_is_never_requested_or_accepted() {
    let server = spawn_scripted_openai_stream_server_with_auto_title(vec![
        response(vec![
            sse_tool_call(
                "gated",
                "write",
                &json!({"path":"gated.txt","content":"unapproved"}).to_string(),
            ),
            sse_finish("tool_calls"),
            sse_done(),
        ]),
        response(vec![sse_delta("denied"), sse_finish("stop"), sse_done()]),
    ]);
    let fx = ServiceFixture::new(&server.base_url);
    fx.configure(|cfg| {
        cfg.primitive.auto_confirm = false;
        cfg.workspace.workspace_roots.clear();
    });
    let mut host = task(&fx);
    let id = new_session(&mut host, &fx.0.workspace);
    let done = turn(&mut host, &id);
    ok(&done);
    assert!(done
        .iter()
        .all(|v| v["method"] != "session/request_permission"));
    assert!(!fx.0.workspace.join("gated.txt").exists());
    assert_eq!(text(&done, "agent_message_chunk"), "denied");
    close(host);
}

#[cfg(unix)]
#[test]
fn private_mcp_is_reaped_on_eof_even_during_startup() {
    let fx = ServiceFixture::new("http://127.0.0.1:1");
    let mut host = task(&fx);
    ok(&request(
        &mut host,
        json!(2),
        "session/new",
        json!({"cwd":fx.0.workspace,"mcpServers":[private_mcp(&fx,"kiro", &["--hang-startup"])]}),
    ));
    let pid = wait_mcp_record(&fx.0.workspace.join("kiro.env.json"))["pid"]
        .as_u64()
        .unwrap() as u32;
    assert!(fixture_process_alive(pid));
    close(host);
    assert!(!fixture_process_alive(pid));
}

#[tokio::test]
async fn manual_questions_allow_a_native_answer_but_not_a_second_controller() {
    use common::shared_serve::NativeClient;
    let question = json!({"questions":[{"id":"choice","prompt":"Which option?","options":[
        {"id":"a","label":"A","recommended":true},{"id":"b","label":"B"}]}]});
    let ask = |name| {
        response(vec![
            sse_tool_call(name, "ask_question", &question.to_string()),
            sse_finish("tool_calls"),
            sse_done(),
        ])
    };
    let server = spawn_scripted_openai_stream_server_with_auto_title(vec![
        ask("first"),
        response(vec![sse_delta("answered"), sse_finish("stop"), sse_done()]),
        ask("again"),
    ]);
    let fx = ServiceFixture::new(&server.base_url);
    let mut host = task(&fx);
    let id = new_session(&mut host, &fx.0.workspace);
    let mut observer = NativeClient::connect(&fx.action("status")).await;
    observer.new_session(&fx.0.workspace).await;
    let watched = observer
        .request(json!({"type":"switch_session","id":"observe","sessionId":id}))
        .await;
    assert_eq!(watched["payload"]["access"], "observe");
    prompt(&mut host, "ask", &id, "ask me");
    let pending = observer.until(|v| v["subtype"] == "ask_question").await;
    let q = pending.last().unwrap();
    let mut other = task(&fx);
    let refused = load(&mut other, &id, &fx.0.workspace);
    assert!(matches!(error(&refused), "session_in_use" | "busy"));
    close(other);
    observer.send(json!({"type":"control_response","sessionId":id,"requestId":q["requestId"],"payload":{"outcome":"answered","answers":[{"questionId":"choice","optionIds":["b"],"pickedRecommended":false}]}})).await;
    let done = host.recv_until(WAIT, |v| v["id"] == "ask");
    assert_eq!(ok(&done)["stopReason"], "end_turn");
    assert_eq!(text(&done, "agent_message_chunk"), "answered");
    drop(observer);
    prompt(&mut host, "again", &id, "ask me again");
    host.recv_until(WAIT, |v| v["params"]["update"]["toolCallId"] == "again");
    host.send_value(&json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":id}}));
    assert_eq!(
        ok(&host.recv_until(WAIT, |v| v["id"] == "again"))["stopReason"],
        "cancelled"
    );
    close(host);
}

#[cfg(unix)]
#[test]
fn implicit_skills_cannot_follow_a_project_link_outside_the_workspace() {
    let fx = ServiceFixture::new("http://127.0.0.1:1");
    std::fs::create_dir(fx.0.workspace.join(".kiro")).unwrap();
    std::os::unix::fs::symlink(&fx.0.home_path, fx.0.workspace.join(".kiro/skills")).unwrap();
    let out = fx
        .command()
        .args(["compat", "kiro", "acp"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr)
        .contains("implicit skills path outside task directory"));
}

#[test]
fn cancellation_eof_and_killed_forwarder_stop_owned_processes() {
    for action in ["cancel", "eof", "kill"] {
        background_turn_shutdown(action, start);
    }
}
