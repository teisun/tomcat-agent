//! Two real stdio runtimes contend for slots under one disposable HOME.
mod common;
use common::serve::*;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    process::Command,
    sync::{mpsc, Arc, Condvar, Mutex},
    time::Duration,
};

const WAIT: Duration = Duration::from_secs(60);
type Gate = Arc<(Mutex<HashSet<String>>, Condvar)>;
struct ReleaseAll(Gate);
impl Drop for ReleaseAll {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().insert("*".into());
        self.0 .1.notify_all();
    }
}
fn text(s: &str) -> ScriptedResponse {
    response(vec![sse_delta(s), sse_finish("stop"), sse_done()])
}
fn call(id: &str, name: &str, args: Value) -> ScriptedResponse {
    response(vec![
        sse_tool_call(id, name, &args.to_string()),
        sse_finish("tool_calls"),
        sse_done(),
    ])
}
fn start(fx: &ServeFixture) -> ServeChild {
    let mut c = spawn_serve_child(fx);
    c.send_value(
        &json!({"type":"control_request","requestId":"init","subtype":"initialize","payload":{}}),
    );
    c.recv_until(WAIT, |v| v["requestId"] == "init");
    c
}
fn rpc(c: &mut ServeChild, cmd: Value) -> Value {
    c.send_value(&cmd);
    let out = c
        .recv_until(WAIT, |v| v["type"] == "response" && v["id"] == cmd["id"])
        .pop()
        .unwrap();
    assert_eq!(out["success"], true, "{out}");
    out
}
fn dispatch(
    c: &mut ServeChild,
    sid: &str,
    batch: &str,
    results: &mpsc::Receiver<(String, Value)>,
) -> Value {
    c.send_value(&json!({"type":"prompt","sessionId":sid,"text":format!("Start Workers: {batch}"),"params":{}}));
    c.recv_until(WAIT, |v| v["type"] == "agent_idle" && v["sessionId"] == sid);
    let (id, v) = results.recv_timeout(WAIT).unwrap();
    assert_eq!(id, batch);
    v
}
#[test]
fn cli_writes_limits_into_a_legacy_file() {
    let fx = setup_serve_fixture("http://127.0.0.1:1");
    let path = fx.home_path.join(".tomcat/tomcat.config.toml");
    fs::write(&path, "[ui]\nlanguage='en'\n").unwrap();
    let config = |args: &[&str]| {
        isolated_serve_command(&fx.home_path)
            .arg("config")
            .args(args)
            .output()
            .unwrap()
    };
    let key = "subagents.worker.max_per_session";
    assert_eq!(
        String::from_utf8(config(&["get", key]).stdout)
            .unwrap()
            .trim(),
        "16"
    );
    assert!(config(&["set", key, "2"]).status.success());
    assert_eq!(
        String::from_utf8(config(&["get", key]).stdout)
            .unwrap()
            .trim(),
        "2"
    );
    let before = fs::read(&path).unwrap();
    for invalid in ["0", "1.5", "4294967296", "abc"] {
        assert!(!config(&["set", key, invalid]).status.success());
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[test]
fn worker_limits_survive_restart_and_recycle_across_processes() {
    let gate: Gate = Default::default();
    let g = gate.clone();
    let (tx, rx) = mpsc::channel();
    let model = spawn_routed_openai_stream_server(move |req| {
        let messages = req["messages"].as_array().unwrap();
        let users = || {
            messages
                .iter()
                .filter(|m| m["role"] == "user")
                .filter_map(|m| m["content"].as_str())
        };
        if let Some(key) = users().find_map(|s| s.strip_prefix("hold:")) {
            let _held =
                g.1.wait_timeout_while(g.0.lock().unwrap(), WAIT, |open| {
                    !open.contains(key) && !open.contains("*")
                })
                .unwrap();
            return text("finished");
        }
        let Some(batch) = users()
            .rev()
            .find_map(|s| s.strip_prefix("Start Workers: "))
        else {
            return text("ready");
        };
        let called = |id: &str| messages.iter().any(|m| m["tool_call_id"] == id);
        if !called("workflow") {
            return call("workflow", "load_skill", json!({"name":"dispatch-workers"}));
        }
        if !called(batch) {
            let tasks = batch
                .split('-')
                .map(
                    |key| json!({"type":"worker","description":key,"prompt":format!("hold:{key}")}),
                )
                .collect::<Vec<_>>();
            return call(batch, "dispatch_agent", json!({"tasks":tasks}));
        }
        // Only capture on the turn that received the tool response, not a later child wake.
        if let Some(m) = messages
            .iter()
            .rev()
            .find(|m| m["role"] != "system" && m["role"] != "user")
        {
            if m["tool_call_id"] == batch
                && !users()
                    .next_back()
                    .is_some_and(|s| s.contains("subagent_report"))
            {
                let content = m["content"].as_str().unwrap();
                tx.send((
                    batch.into(),
                    serde_json::from_str(content).unwrap_or_else(|_| json!(content)),
                ))
                .unwrap();
            }
        }
        text("dispatched")
    });
    let _release = ReleaseAll(gate.clone());
    let fx = setup_serve_fixture(&model.base_url);
    for args in [
        vec!["init", "-q"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-qm",
            "base",
        ],
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(&fx.workspace)
            .status()
            .unwrap()
            .success());
    }
    let path = fx.home_path.join(".tomcat/tomcat.config.toml");
    let mut cfg = tomcat::load_config_toml_file(&path).unwrap();
    cfg.skills.enabled = true;
    cfg.primitive.auto_confirm = true;
    cfg.workspace.workspace_roots = vec![fx.workspace.display().to_string()];
    fs::write(&path, toml::to_string_pretty(&cfg).unwrap()).unwrap();
    let mut old = start(&fx);
    let list = json!({"type":"list_models","id":"models"});
    assert_eq!(
        rpc(&mut old, list.clone())["payload"]["workerLimits"],
        json!({"maxPerSession":16,"maxTotal":80})
    );
    rpc(
        &mut old,
        json!({"type":"update_subagent_settings","id":"save","role":"worker","maxPerSession":2,"maxTotal":3}),
    );
    assert_eq!(
        rpc(&mut old, list)["payload"]["workerLimits"],
        json!({"maxPerSession":2,"maxTotal":3})
    );
    drop(old);
    for (key, n) in [("max_per_session", "2"), ("max_total", "3")] {
        let get = isolated_serve_command(&fx.home_path)
            .args(["config", "get", &format!("subagents.worker.{key}")])
            .output()
            .unwrap();
        assert!(get.status.success());
        assert_eq!(String::from_utf8(get.stdout).unwrap().trim(), n);
    }
    let mut a = start(&fx);
    let mut b = start(&fx);
    let new = json!({"type":"new_session","id":"new","params":{"cwd":fx.workspace}});
    let sa = rpc(&mut a, new.clone())["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let sb = rpc(&mut b, new)["sessionId"].as_str().unwrap().to_owned();
    let r = dispatch(&mut a, &sa, "A-B-C", &rx);
    assert_eq!(r[0]["slot"], "1", "{r}");
    assert_eq!(r[1]["slot"], "2");
    assert!(r[2]["error"].as_str().unwrap().contains('2'));
    assert_eq!(dispatch(&mut b, &sb, "D", &rx)[0]["slot"], "3");
    for (c, s, key) in [(&mut b, &sb, "E"), (&mut a, &sa, "F")] {
        assert!(dispatch(c, s, key, &rx)[0]["error"]
            .as_str()
            .unwrap()
            .contains("all 3 slots"));
    }
    gate.0.lock().unwrap().insert("A".into());
    gate.1.notify_all();
    a.recv_until(WAIT, |v| v["type"] == "agent_idle" && v["sessionId"] == sa);
    assert_eq!(dispatch(&mut b, &sb, "G", &rx)[0]["slot"], "1");
}
