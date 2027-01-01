//! Exercise persisted history through real ACP processes, never the developer's service.
use super::*;
use std::io::{BufWriter, Write};
use std::time::Instant;

const SUMMARY: &str = "history-fixture-compacted-summary";

fn seed(fx: &ServiceFixture, entries: impl IntoIterator<Item = Value>) -> String {
    let mut client = spawn(fx);
    initialize(&mut client);
    let id = new_session(&mut client, &fx.0.workspace);
    close(client);
    fx.action("stop");
    let path =
        fx.0.home_path
            .join(".tomcat/agents/main/sessions")
            .join(format!("{id}.jsonl"));
    let file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    let mut out = BufWriter::new(file);
    for (i, mut row) in entries.into_iter().enumerate() {
        row["id"] = json!(format!("fixture-{i}"));
        row["timestamp"] = json!("2026-01-01T00:00:00.000Z");
        writeln!(out, "{row}").unwrap();
    }
    out.flush().unwrap();
    println!("fixture bytes={}", out.get_ref().metadata().unwrap().len());
    id
}

fn turn() -> [Value; 2] {
    [
        json!({"type":"message","message":{"role":"user","content":"fixture question"}}),
        json!({"type":"message","message":{"role":"assistant","content":"fixture answer"}}),
    ]
}

fn boundary(count: usize) -> Value {
    json!({"type":"branch_summary","isBoundary":true,"coveredCount":count,"summary":SUMMARY})
}

#[test]
fn replay_preserves_order_across_batches_without_inline_attachments() {
    let server = spawn_scripted_openai_stream_server_with_auto_title(vec![]);
    let fx = ServiceFixture::new(&server.base_url);
    let image = "aW1hZ2UtZml4dHVyZQ==";
    let pdf = "JVBERi1maXh0dXJl";
    // A large legacy attachment forces a batch boundary after the declaration.
    let id = seed(
        &fx,
        [
            json!({"type":"message","message":{"role":"user","content":[
            {"type":"input_text","text":"read both"},
            {"type":"input_image_ref","label":"photo","blob_sha":"a".repeat(64)}]}}),
            json!({"type":"message","message":{"role":"assistant","thinking_text":"thinking",
            "content":"checking","tool_calls":[
                {"id":"one","function":{"name":"read","arguments":"{}"}},
                {"id":"two","function":{"name":"read","arguments":"{}"}}]}}),
            json!({"type":"message","message":{"role":"tool","tool_call_id":"one","is_error":false,
            "content":[{"type":"input_image","image_b64":image.repeat(60000)},
                       {"type":"input_file","filename":"../report.pdf","file_b64":pdf}]}}),
            json!({"type":"message","message":{"role":"tool","tool_call_id":"two","is_error":true,"content":"not found"}}),
            boundary(4),
            json!({"type":"message","message":{"role":"assistant","content":"finished"}}),
        ],
    );
    let mut previous = None;
    for start in [spawn, kiro::start] {
        let mut host = start(&fx);
        initialize(&mut host);
        let frames = request(
            &mut host,
            json!("load"),
            "session/load",
            json!({"sessionId":id,"cwd":fx.0.workspace,"mcpServers":[]}),
        );
        ok(&frames);
        let wire = serde_json::to_string(&frames).unwrap();
        for forbidden in [
            image,
            pdf,
            "image_b64",
            "file_b64",
            "blobSha",
            "hasThumb",
            "../report.pdf",
        ] {
            assert!(!wire.contains(forbidden), "unexpected {forbidden}");
        }
        let updates: Vec<_> = frames[..frames.len() - 1]
            .iter()
            .map(|v| {
                assert_eq!(v["method"], "session/update");
                assert_eq!(v["params"]["sessionId"], id);
                v["params"]["update"].clone()
            })
            .collect();
        let kinds: Vec<_> = updates
            .iter()
            .map(|u| u["sessionUpdate"].as_str().unwrap())
            .collect();
        assert_eq!(
            kinds,
            [
                "user_message_chunk",
                "agent_thought_chunk",
                "agent_message_chunk",
                "tool_call",
                "tool_call",
                "tool_call_update",
                "tool_call_update",
                "agent_message_chunk"
            ]
        );
        assert_eq!(
            updates[0]["content"]["text"],
            "read both\n[Saved attachment: photo]"
        );
        assert_eq!(updates[1]["content"]["text"], "thinking");
        assert_eq!(updates[2]["content"]["text"], "checking");
        for (i, call) in ["one", "two", "one", "two"].iter().enumerate() {
            assert_eq!(updates[3 + i]["toolCallId"], *call);
        }
        assert_eq!(updates[5]["status"], "completed");
        assert_eq!(updates[5]["rawOutput"][1]["filename"], "report.pdf");
        assert!(wire.contains("[Saved attachment: report.pdf]"));
        assert_eq!(updates[6]["status"], "failed");
        assert_eq!(updates[6]["rawOutput"], "not found");
        assert_eq!(updates[7]["content"]["text"], "finished");
        if let Some(expected) = previous.replace(updates.clone()) {
            assert_eq!(expected, updates);
        }
        close(host);
    }
}

#[tokio::test]
async fn stalled_replay_does_not_block_another_session_or_reconnection() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let server = spawn_scripted_openai_stream_server_with_auto_title(
        (0..2)
            .map(|_| {
                response(vec![
                    sse_delta("independent"),
                    sse_finish("stop"),
                    sse_done(),
                ])
            })
            .collect(),
    );
    let fx = ServiceFixture::new(&server.base_url);
    let chunks: Vec<_> = (0..128)
        .map(|i| format!("{i:03}{}", "x".repeat(32768)))
        .collect();
    let id = seed(
        &fx,
        chunks
            .iter()
            .map(|s| json!({"type":"message","message":{"role":"user","content":s}}))
            .chain([boundary(chunks.len())]),
    );
    let params = json!({"sessionId":id,"cwd":fx.0.workspace,"mcpServers":[]});
    for disconnect in [false, true] {
        let mut child = tokio::process::Command::from(fx.command())
            .arg("acp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let init = json!({"jsonrpc":"2.0","id":"init","method":"initialize",
            "params":{"protocolVersion":1,"clientCapabilities":{}}});
        stdin
            .write_all(format!("{init}\n").as_bytes())
            .await
            .unwrap();
        ok(&receive_raw(&mut stdout, "init").await);
        let load = json!({"jsonrpc":"2.0","id":"load","method":"session/load","params":params});
        stdin
            .write_all(format!("{load}\n").as_bytes())
            .await
            .unwrap();
        // Wait for actual output, then stop draining the pipe, not just assertions.
        assert!(!tokio::time::timeout(WAIT, stdout.fill_buf())
            .await
            .unwrap()
            .unwrap()
            .is_empty());
        let resume = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut other = spawn(&fx);
        initialize(&mut other);
        let independent = new_session(&mut other, &fx.0.workspace);
        prompt(&mut other, "other", &independent, "unrelated");
        let reply = other.recv_until(WAIT, |v| v["id"] == "other");
        assert_eq!(text(&reply, "agent_message_chunk"), "independent");
        close(other);
        tokio::time::sleep_until(resume).await;
        let frames = if disconnect {
            child.kill().await.unwrap();
            let mut next = spawn(&fx);
            initialize(&mut next);
            let frames = request(&mut next, json!("reload"), "session/load", params.clone());
            close(next);
            frames
        } else {
            let frames = receive_raw(&mut stdout, "load").await;
            drop(stdin);
            let mut extra = Vec::new();
            tokio::time::timeout(WAIT, stdout.read_to_end(&mut extra))
                .await
                .unwrap()
                .unwrap();
            assert!(extra.is_empty());
            assert!(tokio::time::timeout(WAIT, child.wait())
                .await
                .unwrap()
                .unwrap()
                .success());
            frames
        };
        ok(&frames);
        assert_eq!(frames.len(), chunks.len() + 1);
        for (frame, expected) in frames.iter().zip(&chunks) {
            assert_eq!(frame["params"]["update"]["content"]["text"], *expected);
        }
    }
}

// Vary the tool pair alignment relative to 64-entry pages; an even stride alone
// would miss the expensive split at page boundaries on the original reader.
fn large_history() -> impl Iterator<Item = Value> {
    let body = "x".repeat(8200);
    (0..3252)
        .flat_map(move |i| {
            let mut rows = Vec::with_capacity(4);
            if i % 4 == 0 {
                rows.push(json!({"type":"message","message":{"role":"user","content":"inspect"}}));
            }
            let id = format!("call-{i}");
            rows.push(
                json!({"type":"message","message":{"role":"assistant","tool_calls":[{
                    "id":id,"type":"function","function":{"name":"read","arguments":"{}"}
                }]}}),
            );
            rows.push(
                json!({"type":"message","message":{"role":"tool","tool_call_id":id,
                    "is_error":false,"content":body}}),
            );
            if i % 3 == 0 {
                rows.push(json!({"type":"custom","event":"fixture"}));
            }
            rows
        })
        .chain([boundary(8401)])
        .chain(turn())
}

fn timed_load(
    client: &mut ServeChild,
    fx: &ServiceFixture,
    id: &str,
    expected_results: usize,
) -> (Instant, Duration) {
    let start = Instant::now();
    client.send_value(&json!({"jsonrpc":"2.0","id":"load","method":"session/load",
        "params":{"sessionId":id,"cwd":fx.0.workspace,"mcpServers":[]}}));
    let deadline = start + Duration::from_secs(180);
    let mut first = None;
    let mut last = Duration::ZERO;
    let mut results = 0;
    loop {
        let frame = client.recv_value(deadline.saturating_duration_since(Instant::now()));
        let elapsed = start.elapsed();
        if frame["id"] == "load" {
            ok(&[frame]);
            print!(
                "first={:?} last={last:?} load={elapsed:?} tool_results={results} ",
                first.unwrap()
            );
            assert_eq!(results, expected_results);
            return (start, elapsed);
        }
        if frame["method"] == "session/update" {
            assert_eq!(frame["params"]["sessionId"], id);
            first.get_or_insert(elapsed);
            last = elapsed;
            if frame["params"]["update"]["sessionUpdate"] == "tool_call_update" {
                results += 1;
            }
        }
    }
}

#[test]
#[ignore = "manual release comparison: 2 transports x 3 cases x 5 samples"]
fn acp_large_history_perf() {
    let (tx, rx) = std::sync::mpsc::channel();
    let server = common::serve::spawn_routed_openai_stream_server(move |req| {
        if req["tools"].is_array() {
            tx.send((Instant::now(), req["messages"].to_string()))
                .unwrap();
        }
        response(vec![sse_delta("ok"), sse_finish("stop"), sse_done()])
    });
    for transport in ["acp", "kiro"] {
        let mut samples = [Vec::new(), Vec::new(), Vec::new()];
        for run in 1..=5 {
            // Each sample starts at the same compaction boundary. Never append
            // test prompts from earlier measurements to a later sample.
            let fx = ServiceFixture::new(&server.base_url);
            let large = seed(&fx, large_history());
            // Direct fixture writes invalidate the index. Rebuild outside the samples.
            let mut client = spawn(&fx);
            initialize(&mut client);
            print!("warmup ");
            timed_load(&mut client, &fx, &large, 3252);
            println!();
            close(client);
            let short = seed(&fx, turn());
            for (i, (case, session)) in [("short", &short), ("cold", &large), ("resident", &large)]
                .into_iter()
                .enumerate()
            {
                if case == "cold" {
                    fx.action("stop");
                }
                let mut host = if transport == "kiro" {
                    kiro::start(&fx)
                } else {
                    spawn(&fx)
                };
                initialize(&mut host);
                let input = format!("resume-{transport}-{case}-{run}!");
                print!("{input} ");
                let (start, elapsed) = timed_load(
                    &mut host,
                    &fx,
                    session,
                    if case == "short" { 0 } else { 3252 },
                );
                prompt(&mut host, "continue", session, &input);
                let frames = host.recv_until(WAIT, |v| v["id"] == "continue");
                assert_eq!(ok(&frames)["stopReason"], "end_turn");
                let (received, messages) = rx.recv_timeout(WAIT).unwrap();
                println!("to_model={:?}", received.duration_since(start));
                assert_eq!(messages.contains(SUMMARY), case != "short");
                assert!(messages.contains("fixture answer"));
                assert_eq!(messages.matches(&input).count(), 1);
                samples[i].push(elapsed);
                close(host);
            }
        }
        for (case, mut times) in ["short", "cold", "resident"].into_iter().zip(samples) {
            times.sort();
            println!("{transport} {case} median={:?}", times[2]);
        }
    }
}
