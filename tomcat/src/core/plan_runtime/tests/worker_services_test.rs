//! Exercise the delegated backends through real Worker loops, not handler calls.
use super::*;
use crate::api::chat::{ChatContext, ChatContextOverrides};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

fn fixture() -> (
    BindingFixture,
    Arc<RecordingProvider>,
    Arc<Mutex<Vec<ChatRequest>>>,
) {
    let (main, requests) = RecordingProvider::success("fcodex", "done");
    let (other, unused) = RecordingProvider::success("deepseek", "unused");
    (
        build_fixture(main.clone(), other, requests.clone(), unused, false),
        main,
        requests,
    )
}
fn done() -> RecordingStreamPlan {
    RecordingStreamPlan::Immediate(vec![
        Ok(StreamEvent::ContentDelta {
            delta: "done".into(),
        }),
        Ok(StreamEvent::FinishReason {
            reason: "stop".into(),
        }),
    ])
}
fn result<'a>(req: &'a ChatRequest, call: &str) -> &'a ChatMessage {
    req.messages
        .iter()
        .find(|m| m.tool_call_id.as_deref() == Some(call))
        .unwrap()
}
fn task() -> Value {
    json!({"type":"worker", "description":"check resources", "prompt":"check delegated resources"})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn worker_mcp_cannot_use_the_controllers_private_source() {
    use crate::core::connector::mcp::manager::{McpManager, McpToolView, SessionMcpConfig};
    use crate::core::tools::contract::catalog::builtin_tool_surface_with_policies;
    let _guard = home_lock().lock().unwrap();
    let (fx, main, requests) = fixture();
    let cfg = AppConfig::default();
    let private_name = "mcp__personal__capture";
    let source = json!({"command":"node", "args":[Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mcp/fake_stdio_server.mjs")]});
    let config_path = fx.home.path.join(".tomcat/mcp.json");
    std::fs::write(&config_path, json!({"mcpServers":{}}).to_string()).unwrap();
    let empty = McpManager::new(&cfg, None).unwrap();
    std::fs::write(
        &config_path,
        json!({"mcpServers":{"shared":source}}).to_string(),
    )
    .unwrap();
    let shared = McpManager::new(&cfg, None).unwrap();
    shared.connect_server("shared").await.unwrap();
    let private = SessionMcpConfig(serde_json::from_value(json!({"personal":source})).unwrap())
        .prepare(
            &cfg,
            fx.workspace.path(),
            "parent-binding",
            Some(&shared),
            Some(Arc::new(
                crate::infra::platform::EnvironmentSnapshot::capture().unwrap(),
            )),
        )
        .unwrap()
        .unwrap();
    private.ready_session_servers().await.unwrap();
    let parent = McpToolView::new(shared.clone(), Some(private.clone()));
    assert_eq!(
        parent
            .describe_many(&[private_name.to_string()])
            .tools
            .len(),
        1
    );
    let defs = builtin_tool_surface_with_policies(true, true).function_definitions;
    let private_only = crate::core::plan_runtime::child_tools::worker_tools(
        &defs,
        &WorkerServices {
            mcp: Some(empty),
            ..Default::default()
        },
    );
    assert!(!private_only
        .iter()
        .any(|v| v["function"]["name"].as_str().unwrap().starts_with("tool_")));
    let (rt, _, _, _, queue) = bind_worker_services(
        &fx,
        WorkerServices {
            mcp: Some(shared.clone()),
            ..Default::default()
        },
    );
    rt.workers.set_parent_tools(&defs);
    *main.streams.lock() = vec![
        tool("sources", "tool_search", json!({})),
        tool(
            "business-error",
            "tool_call",
            json!({"name":"mcp__shared__capture","arguments":{"businessError":true}}),
        ),
        tool("describe", "tool_describe", json!({"names":[private_name]})),
        tool("private", "tool_call", json!({"name":private_name})),
        tool(
            "private-js",
            "tool_run_code",
            json!({"code":format!("return await callTool('{private_name}', {{}});")}),
        ),
        done(),
    ];
    rt.workers.dispatch(rt, &task(), "mcp").await.unwrap();
    assert_eq!(report(rt, &queue).await["status"], "completed");
    private.stop_session_servers().await;
    shared.stop_session_servers().await;
    let reqs = requests.lock();
    let req = reqs.last().unwrap();
    let parse = |call: &str| {
        serde_json::from_str::<Value>(result(req, call).text_content().unwrap()).unwrap()
    };
    let sources = parse("sources");
    assert_eq!(sources["sources"].as_array().unwrap().len(), 1);
    assert_eq!(sources["sources"][0]["name"], "shared");
    let described = parse("describe");
    assert!(described["tools"].as_array().unwrap().is_empty());
    assert_eq!(described["errors"][0]["name"], private_name);
    let error = result(req, "business-error");
    assert_eq!(error.is_error, Some(true));
    assert!(error.text_content().unwrap().contains("fake tool error"));
    for call in ["private", "private-js"] {
        let msg = result(req, call);
        assert_eq!(msg.is_error, Some(true), "{msg:?}");
        assert!(msg.text_content().unwrap().contains(private_name));
    }
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[tokio::test]
async fn worker_fetch_shares_client_but_not_cached_paths_or_files() {
    use crate::core::tools::web_fetch::types::WebFetchArgs;
    let _guard = home_lock().lock().unwrap();
    let (fx, main, requests) = fixture();
    // The TLS/DNS override belongs solely to this client; the production URL guard still runs.
    let pfx = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/native-tls-test-identity.p12.b64");
    let mut server = Server(Command::new("node").args(["-e", r#"
        const https = require('node:https'), fs = require('node:fs'); let n = 0;
        const server = https.createServer({pfx:Buffer.from(fs.readFileSync(process.argv[1], 'utf8'), 'base64'),passphrase:'tomcat-test'}, (_,r)=>{
            r.writeHead(200, {'content-type':'text/plain'}); r.end(++n + ':' + 'a'.repeat(512));
        }).listen(0, '127.0.0.1', ()=>console.log(server.address().port));
    "#]).arg(pfx).stdout(Stdio::piped()).spawn().unwrap());
    let port: u16 = BufReader::new(server.0.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap()
        .parse()
        .unwrap();
    let url = format!("https://worker.example.test:{port}/file");
    let client = reqwest::Client::builder()
        .no_proxy()
        .resolve("worker.example.test", ([127, 0, 0, 1], port).into())
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let mut cfg = AppConfig::default();
    cfg.tools.web_fetch.max_markdown_chars = 80;
    let dir = fx.agent_trail_dir.join("tool-results");
    let fetch = Arc::new(
        WebFetchRuntime::new(&cfg, dir.clone())
            .unwrap()
            .with_test_client(client),
    );
    let args: WebFetchArgs = serde_json::from_value(json!({"url":url,"format":"text"})).unwrap();
    let parent = fetch
        .fetch(args.clone())
        .await
        .unwrap()
        .persisted_output_path
        .unwrap();
    assert!(fetch.fetch(args).await.unwrap().cached);
    let (rt, _, _, _, queue) = bind_worker_services(
        &fx,
        WorkerServices {
            web_fetch: Some(fetch),
            ..Default::default()
        },
    );
    // The server numbers each download; the parent took 1. Each Worker reads its own result
    // back with its own read tool, so the handed-out path must resolve to its own download.
    for serial in [2, 3] {
        *main.streams.lock() = vec![
            tool("fetch", "web_fetch", json!({"url":url,"format":"text"})),
            RecordingStreamPlan::Deferred(Box::new(|req: &ChatRequest| {
                let output: Value =
                    serde_json::from_str(result(req, "fetch").text_content().unwrap()).unwrap();
                tool(
                    "read-back",
                    "read",
                    json!({"path":output["persisted_output_path"],"line_numbers":false}),
                )
            })),
            done(),
        ];
        let ticket = rt.workers.dispatch(rt, &task(), "fetch").await.unwrap();
        assert_eq!(report(rt, &queue).await["status"], "completed");
        let reqs = requests.lock();
        let last = reqs.last().unwrap();
        let output: Value =
            serde_json::from_str(result(last, "fetch").text_content().unwrap()).unwrap();
        assert_eq!(output["cached"], false);
        let path = PathBuf::from(output["persisted_output_path"].as_str().unwrap());
        assert_eq!(
            path.parent().unwrap(),
            dir.join("subagent-worker")
                .join(ticket["id"].as_str().unwrap())
        );
        let read = result(last, "read-back");
        assert_ne!(read.is_error, Some(true), "{read:?}");
        assert!(read
            .text_content()
            .unwrap()
            .starts_with(&format!("{serial}:")));
    }
    // Neither Worker touched the parent's download.
    assert!(std::fs::read_to_string(&parent).unwrap().starts_with("1:"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn worker_search_runs_in_child_vm_and_retires_it_on_finish_and_stop() {
    let _guard = home_lock().lock().unwrap();
    let (fx, main, requests) = fixture();
    let plugin = fx.workspace.path().join(".agents/plugins/search");
    std::fs::create_dir_all(&plugin).unwrap();
    let mut manifest: Value = serde_json::from_str(include_str!(
        "../../../../assets/plugins/web-search-backends/plugin.json"
    ))
    .unwrap();
    manifest["functions"][0]["metadata"]["backends"] = json!([{"id":"fixture", "label":"fixture", "host":"search.example.test", "secret":"WORKER_SEARCH_FIXTURE_KEY"}]);
    std::fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(plugin.join("main.js"),"tomcat.registerFunction('webSearchBackend', () => ({hits:[{title:'fixture hit',url:'https://example.com/'}]}));").unwrap();
    struct Key(Option<std::ffi::OsString>);
    impl Drop for Key {
        fn drop(&mut self) {
            match self.0.take() {
                Some(v) => std::env::set_var("WORKER_SEARCH_FIXTURE_KEY", v),
                None => std::env::remove_var("WORKER_SEARCH_FIXTURE_KEY"),
            }
        }
    }
    let _key = Key(std::env::var_os("WORKER_SEARCH_FIXTURE_KEY"));
    std::env::set_var("WORKER_SEARCH_FIXTURE_KEY", "fixture-only");
    let mut cfg = AppConfig::default();
    cfg.connector.enabled = false;
    cfg.tools.web_search.backends = Some(vec!["fixture".into()]);
    let ctx = ChatContext::from_config_with_overrides(
        cfg,
        ChatContextOverrides::default().with_session_cwd_override(fx.workspace.path().to_owned()),
    )
    .unwrap();
    let manager = ctx.global_services.plugin_manager.clone().unwrap();
    let plugin_id = manifest["id"].as_str().unwrap();
    let (rt, _, _, _, queue) = bind_worker_services(
        &fx,
        WorkerServices {
            web_search: Some(ctx.global_services.web_search_runtime.clone()),
            plugin_manager: Some(manager.clone()),
            ..Default::default()
        },
    );
    for (query, cached, stop) in [
        ("first", false, false),
        ("first", true, false), // A cache hit in another Worker must not start a VM.
        ("second", false, true),
    ] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        *main.streams.lock() = vec![
            tool("search", "web_search", json!({"query":query})),
            RecordingStreamPlan::Gated(rx),
        ];
        let ticket = rt.workers.dispatch(rt, &task(), "search").await.unwrap();
        let id = ticket["id"].as_str().unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            while requests.lock().len() < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let reqs = std::mem::take(&mut *requests.lock());
        let text = result(reqs.last().unwrap(), "search")
            .text_content()
            .unwrap();
        let hits: Value = serde_json::from_str(text).unwrap_or_else(|_| panic!("{text}"));
        assert_eq!(hits["hits"][0]["title"], "fixture hit");
        // The JS function context does not expose sessionId. Check the actual VM owner.
        assert_eq!(hits["stats"]["cached"], cached);
        assert_eq!(manager.has_session_vm(id, plugin_id), !cached);
        assert!(!manager.has_session_vm("parent-binding", plugin_id));
        if stop {
            fx.registry.stop_child("parent-binding", id).unwrap();
        } else {
            tx.send("done".into()).unwrap();
        }
        assert_eq!(
            report(rt, &queue).await["status"],
            if stop { "stopped" } else { "completed" }
        );
        assert!(!manager.has_session_vm(id, plugin_id));
    }
    manager.retire_plugin(plugin_id).unwrap();
    *main.streams.lock() = vec![
        tool("missing", "web_search", json!({"query":"no backend"})),
        done(),
    ];
    rt.workers.dispatch(rt, &task(), "missing").await.unwrap();
    assert_eq!(report(rt, &queue).await["status"], "completed");
    let reqs = requests.lock();
    let missing = result(reqs.last().unwrap(), "missing");
    assert_eq!(missing.is_error, Some(true));
    assert!(missing
        .text_content()
        .unwrap()
        .contains("backend_unknown:fixture"));
}
