//! A local scripted model is the only substituted service. Dispatch, child tools, report
//! delivery, parent merges, verify skill and plan transitions go through `serve --stdio`.
mod common;
use common::serve::*;
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};
const WAIT: Duration = Duration::from_secs(60);

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}
fn tool(id: &str, name: &str, args: Value) -> ScriptedResponse {
    response(vec![
        sse_tool_call(id, name, &args.to_string()),
        sse_finish("tool_calls"),
        sse_done(),
    ])
}
fn answer(s: &str) -> ScriptedResponse {
    response(vec![sse_delta(s), sse_finish("stop"), sse_done()])
}
fn bash(id: &str, cmd: &str) -> ScriptedResponse {
    tool(id, "bash", json!({"command":cmd}))
}
fn mark(id: &str, todo: &str, status: &str, proof: &str) -> ScriptedResponse {
    let mut op = json!({"kind":"set_status","id":todo,"status":status});
    if status == "completed" {
        op["evidence"] = json!([proof]);
    }
    tool(id, "update_plan", json!({"ops":[op]}))
}
#[derive(Default)]
struct Steps {
    busy: [bool; 2],
    allow: [bool; 2],
}
#[derive(Default)]
struct Gates(Mutex<Steps>, Condvar);
impl Gates {
    fn wait(&self, f: impl Fn(&Steps) -> bool) {
        let (s, _) = self
            .1
            .wait_timeout_while(self.0.lock().unwrap(), WAIT, |s| !f(s))
            .unwrap();
        assert!(f(&s), "timed out at Worker overlap barrier");
    }
    fn enter(&self, i: usize) {
        self.0.lock().unwrap().busy[i] = true;
        self.1.notify_all();
        self.wait(|s| s.allow[i]);
    }
    fn release(&self, i: usize) {
        self.0.lock().unwrap().allow[i] = true;
        self.1.notify_all();
    }
}
fn dispatch(keys: &[&str], planned: bool) -> ScriptedResponse {
    let items:Vec<_>=keys.iter().map(|k|{let mut v=json!({"type":"worker","description":format!("deliver {k}"),"prompt":format!("WORKER_BRIEF_{k}")});if planned {v["name"]=json!(format!("Helper{k}"));}v}).collect();
    tool(
        &format!("dispatch-{}", keys.join("-")),
        "dispatch_agent",
        json!({"tasks":items}),
    )
}
fn route(req: &Value, gates: &Gates, planned: bool) -> ScriptedResponse {
    let messages = req["messages"].as_array().unwrap();
    let called = |id: &str| messages.iter().any(|m| m["tool_call_id"] == id);
    let result = |id: &str| {
        messages
            .iter()
            .find(|m| m["tool_call_id"] == id)
            .and_then(|m| m["content"].as_str())
            .unwrap_or("")
    };
    for (i, k) in ["A", "B"].iter().enumerate() {
        if !messages
            .iter()
            .any(|m| m["role"] == "user" && m["content"] == format!("WORKER_BRIEF_{k}"))
        {
            continue;
        }
        if !called("commit") {
            gates.enter(i);
            let file = if planned { "shared.txt" } else { k };
            return bash(
                "commit",
                &format!(
                    "printf '%s\\n' {k} > {file} && git add {file} && git commit -m worker-{k}"
                ),
            );
        }
        if planned && !called("own-todo") {
            return tool(
                "own-todo",
                "todos",
                json!({"ops":[{"kind":"upsert","id":k,"content":format!("deliver {k}")},{"kind":"set_status","id":k,"status":"completed","evidence":[format!("commit worker-{k}")]}]}),
            );
        }
        return answer(&format!("delivered {k}"));
    }
    // The dynamic reminder is also a user role. Only identify reports by their JSON envelope.
    let reports: Vec<Value> = messages
        .iter()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| serde_json::from_str::<Value>(m["content"].as_str()?).ok())
        .filter(|v| v["source"] == "subagent_report" && v["type"] == "worker")
        .collect();
    for (i, r) in reports.iter().enumerate() {
        let n = i + 1;
        let facts = &r["report"];
        let Some(branch) = facts["branch"].as_str() else {
            return answer("invalid report");
        };
        let merge = format!("merge-{n}");
        if !called(&merge) {
            return bash(&merge, &format!("git merge --no-ff --no-edit {branch}"));
        }
        if planned && n == 2 && !called("resolve") {
            return bash("resolve","printf 'A+B\\n' > shared.txt && grep -Fx A+B shared.txt && git add shared.txt && git commit -m integrated");
        }
        let reconciled = format!("reconcile-{n}");
        if planned && !called(&reconciled) {
            return mark(
                &reconciled,
                if n == 1 { "A" } else { "B" },
                "completed",
                facts["headCommit"].as_str().unwrap(),
            );
        }
    }
    if reports.len() == 1 {
        return answer("first merge finished");
    }
    if reports.len() >= 2 {
        if planned && !called("accepting") {
            return mark("accepting", "verify-all", "in_progress", "");
        }
        if !called("verify-skill") {
            return tool("verify-skill", "load_skill", json!({"name":"verify"}));
        }
        if !called("combined-check") {
            return bash(
                "combined-check",
                if planned {
                    "grep -Fx A+B shared.txt"
                } else {
                    "grep -Fx A A && grep -Fx B B"
                },
            );
        }
        if planned && !called("accepted") {
            return mark(
                "accepted",
                "verify-all",
                "completed",
                result("combined-check"),
            );
        }
        return answer("combined result verified");
    }
    if !called("workflow") {
        return tool("workflow", "load_skill", json!({"name":"dispatch-workers"}));
    }
    if planned && !called("dispatch-A-B") {
        return dispatch(&["A", "B"], true);
    }
    if !planned && !called("dispatch-A") {
        return dispatch(&["A"], false);
    }
    if !planned
        && messages
            .iter()
            .any(|m| m["content"] == "Start a second Worker to deliver B.")
        && !called("dispatch-B")
    {
        return dispatch(&["B"], false);
    }
    answer("dispatched")
}
fn drive(planned: bool) {
    let gates = Arc::new(Gates::default());
    let g = gates.clone();
    let model = spawn_routed_openai_stream_server(move |r| route(r, &g, planned));
    let fx = setup_serve_fixture(&model.base_url);
    let root = &fx.workspace;
    git(root, &["init", "-q"]);
    git(root, &["config", "user.name", "Trial"]);
    git(root, &["config", "user.email", "trial@example.invalid"]);
    fs::write(root.join("shared.txt"), "initial\n").unwrap();
    git(root, &["add", "shared.txt"]);
    git(root, &["commit", "-qm", "baseline"]);
    let base = git(root, &["rev-parse", "HEAD"]);
    let cfg_path = fx.home_path.join(".tomcat/tomcat.config.toml");
    let mut cfg = tomcat::load_config_toml_file(&cfg_path).unwrap();
    cfg.skills.enabled = true;
    cfg.workspace.workspace_roots = vec![root.display().to_string()];
    cfg.primitive.auto_confirm = true;
    fs::write(cfg_path, toml::to_string_pretty(&cfg).unwrap()).unwrap();
    let plan = fx.home_path.join(".tomcat/plans/parallel-trial.plan.md");
    if planned {
        fs::create_dir_all(plan.parent().unwrap()).unwrap();
        fs::write(&plan,"---\nplan_id: parallel-trial\ngoal: Deliver A and B\nstate: planning\ncreated_at: '2026-11-01T00:00:00Z'\nschema_version: 1\ntodos:\n- {id: A, content: Deliver A, status: pending, worker: A}\n- {id: B, content: Deliver B, status: pending, worker: B}\n- {id: verify-all, content: Check both, status: pending, kind: acceptance}\n---\n## Plan\nUser explicitly requests two background Workers to deliver A and B. Integrate and verify their reports.\n").unwrap();
    }
    let mut child = spawn_serve_child(&fx);
    child.send_value(
        &json!({"type":"control_request","requestId":"init","subtype":"initialize","payload":{}}),
    );
    let init = child.recv_until(WAIT, |v| v["requestId"] == "init");
    let sid = init.last().unwrap()["payload"]["sessionId"]
        .as_str()
        .unwrap();
    let prompt = |s: &str| json!({"type":"prompt","sessionId":sid,"text":s,"params":{}});
    child.send_value(&if planned {
        json!({"type":"set_plan_mode","sessionId":sid,"action":"build","planId":"parallel-trial"})
    } else {
        prompt("Start a Worker to deliver A.")
    });
    let parent_idle = |v: &Value| v["type"] == "agent_idle" && v["sessionId"] == sid;
    let mut frames = child.recv_until(WAIT, parent_idle);
    if !planned {
        child.send_value(&prompt("Start a second Worker to deliver B."));
        frames.extend(child.recv_until(WAIT, parent_idle));
    }
    gates.wait(|s| s.busy == [true, true]);
    assert_eq!(git(root, &["rev-parse", "HEAD"]), base);
    gates.release(0);
    frames.extend(child.recv_until(WAIT, parent_idle));
    assert_eq!(
        git(
            root,
            &[
                "rev-list",
                "--count",
                "--first-parent",
                "--merges",
                &format!("{base}..HEAD")
            ]
        ),
        "1"
    );
    gates.release(1);
    frames.extend(child.recv_until(WAIT, |v| {
        v["type"] == "session_settled" && v["sessionId"] == sid
    }));
    assert_eq!(
        git(
            root,
            &[
                "rev-list",
                "--count",
                "--first-parent",
                "--merges",
                &format!("{base}..HEAD")
            ]
        ),
        "2"
    );
    assert!(git(root, &["branch", "--list", "tomcat/worker-*"]).is_empty());
    assert_eq!(
        git(root, &["worktree", "list", "--porcelain"])
            .lines()
            .filter(|s| s.starts_with("worktree "))
            .count(),
        1
    );
    let parent_end = |id: &str| {
        frames
            .iter()
            .find(|v| {
                v["type"] == "tool_execution_end" && v["sessionId"] == sid && v["toolCallId"] == id
            })
            .unwrap_or_else(|| panic!("missing parent tool {id}"))
    };
    for id in ["workflow", "merge-1", "verify-skill", "combined-check"] {
        assert_ne!(parent_end(id)["isError"], true, "{id}");
    }
    assert_eq!(
        frames
            .iter()
            .filter(|v| v["type"] == "tool_execution_start"
                && v["sessionId"] == sid
                && v["toolCallId"] == "verify-skill")
            .count(),
        1
    );
    if planned {
        assert_eq!(
            fs::read_to_string(root.join("shared.txt")).unwrap(),
            "A+B\n"
        );
        assert!(parent_end("merge-2").to_string().contains("CONFLICT"));
        assert_ne!(parent_end("resolve")["isError"], true);
        let final_plan = tomcat::core::plan_runtime::file_store::read_plan(&plan).unwrap();
        assert_eq!(final_plan.frontmatter.state.as_str(), "completed");
        for t in final_plan.frontmatter.todos {
            assert_eq!(t.status.as_str(), "completed");
            assert!(!t.evidence.is_empty());
        }
    } else {
        assert_ne!(parent_end("merge-2")["isError"], true);
        assert_eq!(fs::read_to_string(root.join("A")).unwrap(), "A\n");
        assert_eq!(fs::read_to_string(root.join("B")).unwrap(), "B\n");
        assert!(!plan.exists());
    }
}
#[test]
fn explicitly_requested_workers_with_unbound_names_merge_before_acceptance() {
    drive(true)
}
#[test]
fn chat_workers_return_independently_then_verify_once() {
    drive(false)
}
