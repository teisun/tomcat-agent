//! Real stdio gateway: two Workers use one MCP process. Stop one request, not the service.
use super::*;
const CAPTURE: &str = "mcp__shared__capture";

fn events(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}
fn wait_for(mut ready: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !ready() {
        assert!(start.elapsed() < WAIT, "timed out waiting for MCP fixture");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn shared_mcp_and_web_search_return_in_worker_report_and_stop_is_scoped() {
    let scratch = tempfile::tempdir().unwrap();
    let event_log = scratch.path().join("mcp-events");
    let calls_log = scratch.path().join("mcp-calls");
    let gate = scratch.path().join("release");
    let model_gate = gate.clone();
    let model = spawn_routed_openai_stream_server(move |r| {
        let messages = r["messages"].as_array().unwrap();
        let output = |id: &str| {
            messages
                .iter()
                .find(|m| m["tool_call_id"] == id)
                .and_then(|m| m["content"].as_str())
        };
        let worker = ["A", "B"].into_iter().find(|k| {
            messages
                .iter()
                .any(|m| m["role"] == "user" && m["content"] == format!("WORKER_BRIEF_{k}"))
        });
        let Some(worker) = worker else {
            if output("dispatch-A-B").is_none() {
                return dispatch(&["A", "B"]);
            }
            return answer("received");
        };
        if output("list").is_none() {
            return tool("list", "tool_search", json!({"source":"shared"}));
        }
        if output("describe").is_none() {
            return tool("describe", "tool_describe", json!({"names":[CAPTURE]}));
        }
        if output("capture").is_none() {
            return tool(
                "capture",
                "tool_call",
                json!({"name":CAPTURE,"arguments":{"label":worker,"gateFile":model_gate}}),
            );
        }
        if output("js").is_none() {
            return tool(
                "js",
                "tool_run_code",
                json!({"code":format!("return (await callTool('{CAPTURE}', {{label:'javascript'}})).content[0].text;")}),
            );
        }
        // Successful offline downloads use the test TLS client in worker_services_test.
        // Through stdio the production URL guard must still run on the delegated runtime.
        if output("fetch").is_none() {
            return tool("fetch", "web_fetch", json!({"url":"https://127.0.0.1/"}));
        }
        if output("search").is_none() {
            return tool("search", "web_search", json!({"query":"offline evidence"}));
        }
        let hits = serde_json::from_str::<Value>(output("search").unwrap()).unwrap_or_default();
        answer(&format!(
            "{}; {}; {}",
            hits["hits"][0]["title"],
            output("capture").unwrap(),
            output("js").unwrap()
        ))
    });
    let fx = setup_serve_fixture(&model.base_url);
    git(&fx.workspace, &["init", "-q"]);
    git(
        &fx.workspace,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-qm",
            "base",
        ],
    );
    let home = fx.home_path.join(".tomcat");
    let cfg_path = home.join("tomcat.config.toml");
    let mut cfg = tomcat::load_config_toml_file(&cfg_path).unwrap();
    cfg.workspace.workspace_roots = vec![fx.workspace.display().to_string()];
    cfg.primitive.auto_confirm = true;
    cfg.tools.web_search.backends = Some(vec!["fixture".into()]);
    fs::write(cfg_path, toml::to_string_pretty(&cfg).unwrap()).unwrap();
    let plugin = fx.workspace.join(".agents/plugins/search");
    fs::create_dir_all(&plugin).unwrap();
    let mut manifest: Value = serde_json::from_str(include_str!(
        "../../assets/plugins/web-search-backends/plugin.json"
    ))
    .unwrap();
    manifest["functions"][0]["metadata"]["backends"] =
        json!([{"id":"fixture","label":"Fixture","model":"gpt-5.4"}]);
    fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
    fs::write(plugin.join("main.js"),"tomcat.registerFunction('webSearchBackend', () => ({hits:[{title:'web-marker',url:'https://example.test/'}]}));").unwrap();
    fs::write(home.join("mcp.json"),json!({"mcpServers":{"shared":{"command":"node","args":[fixture_path(&["tests","fixtures","mcp","fake_stdio_server.mjs"]),"--events",event_log,"--record",calls_log]}}}).to_string()).unwrap();
    let mut child = spawn_serve_child(&fx);
    child.send_value(
        &json!({"type":"control_request","requestId":"init","subtype":"initialize","payload":{}}),
    );
    let frames = child.recv_until(WAIT, |v| v["requestId"] == "init");
    let sid = &frames.last().unwrap()["payload"]["sessionId"];
    wait_for(|| {
        fs::read_to_string(&calls_log)
            .unwrap_or_default()
            .lines()
            .any(|s| s == "tools/list")
    });
    child.send_value(&json!({"type":"prompt","sessionId":sid,"text":"Start two Workers: A and B. Use the shared tools.","params":{}}));
    child.recv_until(WAIT, |v| {
        v["type"] == "agent_idle" && &v["sessionId"] == sid
    });
    wait_for(|| {
        events(&event_log)
            .iter()
            .filter(|e| e["kind"] == "started")
            .count()
            == 2
    });
    let captured = captured_non_title_requests(&model);
    let id = captured
        .iter()
        .map(|s| extract_json_body(s))
        .find_map(|req| {
            req["messages"].as_array()?.iter().find_map(|m| {
                if m["tool_call_id"] != "dispatch-A-B" {
                    return None;
                }
                let tickets: Vec<Value> = serde_json::from_str(m["content"].as_str()?).ok()?;
                tickets.iter().find(|t| t["description"] == "deliver A")?["id"]
                    .as_str()
                    .map(str::to_owned)
            })
        })
        .expect("dispatch ticket for A");
    child.send_value(&json!({"type":"stop_background","id":"stop-A","sessionId":sid,"kind":"subagent","taskId":id}));
    wait_for(|| events(&event_log).iter().any(|e| e["kind"] == "cancelled"));
    fs::write(&gate, "release B").unwrap();
    child.recv_until(WAIT, |v| {
        v["type"] == "session_settled" && &v["sessionId"] == sid
    });
    let calls = fs::read_to_string(calls_log).unwrap();
    assert_eq!(calls.lines().filter(|s| *s == "initialize").count(), 1);
    let log = events(&event_log);
    let started = log
        .iter()
        .find(|e| e["kind"] == "started" && e["label"] == "A")
        .unwrap();
    assert!(log
        .iter()
        .any(|e| e["kind"] == "cancelled" && e["id"] == started["id"]));
    assert!(!log
        .iter()
        .any(|e| e["kind"] == "completed" && e["label"] == "A"));
    let requests = captured_non_title_requests(&model);
    let msgs: Vec<Value> = requests
        .iter()
        .map(|s| extract_json_body(s))
        .flat_map(|req| req["messages"].as_array().unwrap().clone())
        .collect();
    let reports: Vec<Value> = msgs
        .iter()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| serde_json::from_str::<Value>(m["content"].as_str()?).ok())
        .filter(|r| r["source"] == "subagent_report")
        .collect();
    assert!(reports
        .iter()
        .any(|r| r["childSessionId"] == id && r["status"] == "stopped"));
    let b = reports
        .iter()
        .find(|r| r["status"] == "completed" && r["report"]["description"] == "deliver B")
        .expect("completed B report");
    for mark in [
        "web-marker",
        "fixture result: B",
        "fixture result: javascript",
    ] {
        assert!(
            b["report"]["report"].as_str().unwrap().contains(mark),
            "{b}"
        );
    }
    for (call, marker) in [
        ("list", CAPTURE),
        ("describe", "inputSchema"),
        ("capture", "[Image attached]"),
        ("fetch", "private or loopback IP rejected"),
    ] {
        assert!(msgs.iter().any(|m| m["tool_call_id"] == call
            && m["content"].as_str().is_some_and(|s| s.contains(marker))));
    }
}
