use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as StdCommand, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use tomcat::load_config_toml_file;

#[allow(deprecated)]
pub fn cargo_bin_path() -> PathBuf {
    assert_cmd::cargo::cargo_bin("tomcat")
}

#[derive(Debug)]
pub struct ServeFixture {
    _home: tempfile::TempDir,
    pub home_path: PathBuf,
    pub workspace: PathBuf,
    with_test_keys: bool,
}

impl ServeFixture {
    pub fn retain_home(&mut self) {
        self._home.disable_cleanup(true);
    }
}

// A standalone test instance owns a disposable HOME and workspace. Do not let
// parent-agent markers, configuration overrides, proxies or real keys escape
// into it; this never mutates the parent process environment or real config.
pub fn isolated_serve_command(home: &Path) -> StdCommand {
    isolated_serve_command_with_binary(home, &cargo_bin_path())
}

/// Historical-binary fixture generation shares the same isolation as current Serve tests.
pub fn isolated_serve_command_with_binary(home: &Path, binary: &Path) -> StdCommand {
    let mut command = StdCommand::new(binary);
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if name == "TOMCAT_AGENT_ACTIVE"
            || name == "TOMCAT_SESSION_MODE"
            || name == "TOMCAT_QUICKJS_MODULES_PATH"
            || name.starts_with("TOMCAT__")
            || name.ends_with("_API_KEY")
            || matches!(
                name.to_ascii_lowercase().as_str(),
                "http_proxy" | "https_proxy" | "all_proxy"
            )
        {
            command.env_remove(key);
        }
    }
    command
        .env("HOME", home)
        .env("TOMCAT__UI__LANGUAGE", "en")
        .env("SHELL", "/bin/zsh")
        .env("NO_PROXY", "127.0.0.1,localhost,::1")
        .env("no_proxy", "127.0.0.1,localhost,::1");
    command
}

/// Start like a new installation, or like an interactive init whose key was skipped.
/// Neither mode installs test credentials or model/configuration overrides.
pub fn setup_cold_serve_fixture(initialized: bool) -> ServeFixture {
    setup_cold_serve_fixture_with_home(initialized, tempfile::tempdir().expect("temp home"))
}

pub fn setup_cold_serve_fixture_with_home(
    initialized: bool,
    home: tempfile::TempDir,
) -> ServeFixture {
    let home_path = home.path().to_path_buf();
    let workspace = home_path.join("workspace");
    fs::create_dir_all(&workspace).expect("create workspace");
    if initialized {
        let output = isolated_serve_command(&home_path)
            .arg("init")
            .current_dir(&workspace)
            .stdin(Stdio::null())
            .output()
            .expect("init without credentials");
        assert!(output.status.success(), "init: {output:?}");
    }
    // Cold here describes model setup, not the optional online MCP integration.
    // Only the release-bundle new-user acceptance leaves this file missing.
    fs::create_dir_all(home_path.join(".tomcat")).unwrap();
    fs::write(home_path.join(".tomcat/mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
    ServeFixture {
        _home: home,
        home_path,
        workspace,
        with_test_keys: false,
    }
}

pub fn setup_serve_fixture(base_url: &str) -> ServeFixture {
    setup_serve_fixture_with_home(base_url, tempfile::tempdir().expect("temp home"))
}

pub fn setup_serve_fixture_with_home(base_url: &str, home: tempfile::TempDir) -> ServeFixture {
    let home_path = home.path().to_path_buf();
    let workspace = home_path.join("workspace");
    fs::create_dir_all(&workspace).expect("create workspace");

    let init_output = isolated_serve_command(&home_path)
        .args(["init"])
        .current_dir(&workspace)
        .output()
        .expect("run tomcat init");
    assert!(
        init_output.status.success(),
        "tomcat init should succeed: stdout={} stderr={}",
        String::from_utf8_lossy(&init_output.stdout),
        String::from_utf8_lossy(&init_output.stderr)
    );

    let config_path = home_path.join(".tomcat").join("tomcat.config.toml");
    let mut cfg = load_config_toml_file(&config_path).expect("load config");
    cfg.storage.work_dir = Some(home_path.join(".tomcat").to_string_lossy().to_string());
    cfg.llm.default_model = "gpt-5.4".to_string();
    cfg.context.compaction_model = "gpt-5.4".to_string();
    cfg.llm.title_model = Some("utility-flash".to_string());
    cfg.skills.enabled = false;
    fs::write(
        &config_path,
        toml::to_string_pretty(&cfg).expect("serialize serve config"),
    )
    .expect("persist serve config");
    fs::write(
        home_path.join(".tomcat").join("mcp.json"),
        r#"{"mcpServers":{}}"#,
    )
    .expect("isolate offline serve fixture from managed MCP processes");

    fs::write(
        home_path.join(".tomcat").join("models.toml"),
        format!(
            r#"[[models]]
id = "gpt-5.4"
api = "openai"
provider = "openai"
base_url = "{base_url}"
capabilities = {{ vision = false, files = false, tools = true, reasoning = true, web_search = false }}

[[models]]
id = "utility-flash"
api = "openai"
provider = "openai"
base_url = "http://127.0.0.1:1"
capabilities = {{ vision = false, files = false, tools = false, reasoning = false, web_search = false }}
"#
        ),
    )
    .expect("write models override");

    ServeFixture {
        _home: home,
        home_path,
        workspace,
        with_test_keys: true,
    }
}

pub struct ServeChild {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout_rx: mpsc::Receiver<String>,
    stderr_buf: Arc<Mutex<String>>,
}

impl ServeChild {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn send_value(&mut self, value: &Value) {
        self.send_raw(&value.to_string());
    }

    pub fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("serve stdin still available");
        stdin
            .write_all(format!("{line}\n").as_bytes())
            .expect("write serve stdin");
        stdin.flush().expect("flush serve stdin");
    }

    pub fn recv_value(&self, timeout: Duration) -> Value {
        let line = self.stdout_rx.recv_timeout(timeout).unwrap_or_else(|err| {
            panic!(
                "timed out waiting for serve stdout: {err}; stderr={}",
                self.stderr()
            )
        });
        serde_json::from_str(&line).unwrap_or_else(|err| {
            panic!("stdout line should be json: {err}; line={line}");
        })
    }

    pub fn recv_available(&self, wait: Duration) -> Vec<Value> {
        let deadline = Instant::now() + wait;
        let mut out = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return out;
            }
            match self.stdout_rx.recv_timeout(remaining) {
                Ok(line) => out.push(serde_json::from_str(&line).unwrap_or_else(|err| {
                    panic!("stdout line should be json: {err}; line={line}");
                })),
                Err(mpsc::RecvTimeoutError::Timeout) => return out,
                Err(mpsc::RecvTimeoutError::Disconnected) => return out,
            }
        }
    }

    pub fn recv_until<F>(&self, timeout: Duration, predicate: F) -> Vec<Value>
    where
        F: Fn(&Value) -> bool,
    {
        let deadline = Instant::now() + timeout;
        let mut out = Vec::new();
        loop {
            let now = Instant::now();
            assert!(
                now < deadline,
                "timed out waiting for matching serve stdout"
            );
            let line = self
                .stdout_rx
                .recv_timeout(deadline.saturating_duration_since(now))
                .unwrap_or_else(|err| {
                    panic!(
                        "timed out waiting for matching serve stdout: {err}; seen={out:?}; stderr={}",
                        self.stderr()
                    )
                });
            let value = serde_json::from_str(&line).unwrap_or_else(|err| {
                panic!("stdout line should be json: {err}; line={line}");
            });
            let matched = predicate(&value);
            out.push(value);
            if matched {
                return out;
            }
        }
    }

    pub fn kill_process(&mut self) {
        self.child.kill().expect("kill the owned fixture process");
    }

    pub fn close_stdin(&mut self) {
        self.stdin.take();
    }

    pub fn wait_for_exit(mut self, timeout: Duration) -> std::process::Output {
        self.close_stdin();
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().expect("try_wait serve child") {
                let mut stdout = Vec::new();
                while let Ok(line) = self.stdout_rx.try_recv() {
                    stdout.extend_from_slice(line.as_bytes());
                    stdout.push(b'\n');
                }
                let stderr = self
                    .stderr_buf
                    .lock()
                    .expect("stderr lock")
                    .clone()
                    .into_bytes();
                return std::process::Output {
                    status,
                    stdout,
                    stderr,
                };
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for serve exit"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn stderr(&self) -> String {
        self.stderr_buf.lock().expect("stderr lock").clone()
    }
}

impl Drop for ServeChild {
    fn drop(&mut self) {
        let _ = self.stdin.take();
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

pub fn spawn_serve_child(fx: &ServeFixture) -> ServeChild {
    spawn_serve_child_with_env(fx, &[])
}

/// Explicit opt-in credentials/config for a disposable integration-test child.
/// The default helper still strips every inherited real API key.
pub fn spawn_serve_child_with_env(fx: &ServeFixture, extra_env: &[(&str, &str)]) -> ServeChild {
    let mut command = isolated_serve_command(&fx.home_path);
    if fx.with_test_keys {
        command
            .env("OPENAI_API_KEY", "dummy-key")
            .env("MOONSHOT_API_KEY", "dummy-key")
            .env("ANTHROPIC_API_KEY", "dummy-key");
    }
    command
        .envs(extra_env.iter().copied())
        .env("RUST_LOG", "tomcat=debug,info")
        .current_dir(&fx.workspace)
        .args(["serve", "--stdio"]);
    spawn_serve_command(command)
}

/// Run an already isolated/configured command through the existing NDJSON harness.
pub fn spawn_serve_command(mut command: StdCommand) -> ServeChild {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tomcat serve");

    let stdin = child.stdin.take();
    let stdout = child.stdout.take().expect("serve stdout");
    let stderr = child.stderr.take().expect("serve stderr");
    let (tx, rx) = mpsc::channel();
    let stderr_buf = Arc::new(Mutex::new(String::new()));
    let stderr_buf_thread = Arc::clone(&stderr_buf);

    thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            match line {
                Ok(line) if !line.trim().is_empty() => {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    });

    thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut chunk = [0u8; 4096];
        while let Ok(count) = reader.read(&mut chunk) {
            if count == 0 {
                break;
            }
            stderr_buf_thread
                .lock()
                .expect("stderr lock")
                .push_str(&String::from_utf8_lossy(&chunk[..count]));
        }
    });

    ServeChild {
        child,
        stdin,
        stdout_rx: rx,
        stderr_buf,
    }
}

#[derive(Debug, Clone)]
pub struct ScriptedPart {
    pub delay_ms: u64,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct ScriptedResponse {
    pub parts: Vec<ScriptedPart>,
}

pub struct ScriptedOpenAiServer {
    pub base_url: String,
    requests: Arc<Mutex<Vec<String>>>,
    join: Option<thread::JoinHandle<()>>,
    shutdown: Arc<AtomicBool>,
}

impl ScriptedOpenAiServer {
    pub fn captured_requests(&self) -> Vec<String> {
        self.requests.lock().expect("requests lock").clone()
    }
}

impl Drop for ScriptedOpenAiServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub fn spawn_scripted_openai_stream_server(
    responses: Vec<ScriptedResponse>,
) -> ScriptedOpenAiServer {
    spawn_scripted_openai_stream_server_internal(responses, false, false, None)
}

pub fn spawn_scripted_openai_stream_server_with_auto_title(
    responses: Vec<ScriptedResponse>,
) -> ScriptedOpenAiServer {
    spawn_scripted_openai_stream_server_internal(responses, true, false, None)
}

/// Pause before a body part until the test releases it. Unlike fixed sleeps,
/// this proves the observer really attaches mid-stream; Drop also releases it.
pub fn spawn_paused_openai_stream_server(
    responses: Vec<ScriptedResponse>,
    before_part: usize,
    release: Arc<AtomicBool>,
) -> ScriptedOpenAiServer {
    spawn_scripted_openai_stream_server_internal(
        responses,
        true,
        false,
        Some((before_part, release)),
    )
}

pub fn spawn_unauthorized_openai_server() -> ScriptedOpenAiServer {
    spawn_scripted_openai_stream_server_internal(
        vec![response(vec![ScriptedPart {
            delay_ms: 0,
            body: r#"{"error":{"message":"Invalid API key","type":"authentication_error"}}"#.into(),
        }])],
        true,
        true,
        None,
    )
}

/// Concurrent content-routed LLM for multi-session tests. Delays belong in the
/// MCP fixture, not this router; existing FIFO helpers keep their old behavior.
pub fn spawn_routed_openai_stream_server<F>(route: F) -> ScriptedOpenAiServer
where
    F: Fn(&Value) -> ScriptedResponse + Send + Sync + 'static,
{
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let captured = requests.clone();
    let shutdown = Arc::new(AtomicBool::new(false));
    let stop = shutdown.clone();
    let route = Arc::new(route);
    let join = thread::spawn(move || {
        let mut workers = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            let (mut stream, _) = match listener.accept() {
                Ok(pair) => pair,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(error) => panic!("accept routed LLM request: {error}"),
            };
            let stop = stop.clone();
            let route = route.clone();
            let captured = captured.clone();
            workers.push(thread::spawn(move || {
                stream.set_nonblocking(false).expect("blocking routed response socket");
                stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
                stream.set_write_timeout(Some(Duration::from_secs(1))).unwrap();
                let request = read_http_request_with_shutdown(&mut stream, Some(&stop));
                if stop.load(Ordering::Relaxed) || request.trim().is_empty() { return; }
                captured.lock().unwrap().push(request.clone());
                let (headers, parts) = if request_is_session_title_request(&request) {
                    session_title_response(&request, "MCP session")
                } else {
                    let body = extract_json_body(&request);
                    let headers = if body.get("stream").and_then(Value::as_bool) == Some(false) {
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n"
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
                    };
                    (headers, route(&body).parts)
                };
                if stream.write_all(headers.as_bytes()).is_err() { return; }
                for part in parts {
                    assert_eq!(part.delay_ms, 0, "use MCP barriers, not LLM timing, to prove concurrency");
                    if stop.load(Ordering::Relaxed) || stream.write_all(part.body.as_bytes()).is_err() || stream.flush().is_err() { return; }
                }
            }));
        }
        for worker in workers {
            worker.join().expect("routed LLM worker");
        }
    });
    ScriptedOpenAiServer {
        base_url: format!("http://{addr}"),
        requests,
        join: Some(join),
        shutdown,
    }
}

fn spawn_scripted_openai_stream_server_internal(
    responses: Vec<ScriptedResponse>,
    auto_title_response: bool,
    unauthorized: bool,
    pause: Option<(usize, Arc<AtomicBool>)>,
) -> ScriptedOpenAiServer {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock llm server");
    listener
        .set_nonblocking(true)
        .expect("mock llm listener nonblocking");
    let addr = listener.local_addr().expect("local addr");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let requests_thread = Arc::clone(&requests);
    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_thread = Arc::clone(&shutdown);
    let join = thread::spawn(move || {
        let mut scripted = std::collections::VecDeque::from(responses);
        loop {
            if shutdown_thread.load(Ordering::Relaxed) {
                break;
            }
            let (mut stream, _) = match listener.accept() {
                Ok(pair) => pair,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(err) => panic!("accept mock request: {err}"),
            };
            // accept() can inherit O_NONBLOCK on macOS/Windows. This fixture uses
            // blocking read/write_all, including deliberate slow-reader backpressure.
            stream
                .set_nonblocking(false)
                .expect("blocking response socket");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("stream read timeout");
            let request = read_http_request(&mut stream);
            if request.trim().is_empty() {
                continue;
            }
            requests_thread
                .lock()
                .expect("requests lock")
                .push(request.clone());
            let handled_title = auto_title_response && request_is_session_title_request(&request);
            let (headers, parts) = if handled_title {
                session_title_response(&request, "Generated title")
            } else {
                let scripted = scripted
                    .pop_front()
                    .expect("missing scripted response for streamed request");
                (
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
                    scripted.parts,
                )
            };
            let headers = if unauthorized && !handled_title {
                "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n"
            } else {
                headers
            };
            for (index, part) in std::iter::once(ScriptedPart {
                delay_ms: 0,
                body: headers.into(),
            })
            .chain(parts)
            .enumerate()
            {
                if !handled_title {
                    if let Some((before_part, release)) = &pause {
                        // Index zero is the HTTP header, not a body part.
                        if index == before_part + 1 {
                            while !release.load(Ordering::Acquire)
                                && !shutdown_thread.load(Ordering::Relaxed)
                            {
                                thread::sleep(Duration::from_millis(5));
                            }
                            if shutdown_thread.load(Ordering::Relaxed) {
                                break;
                            }
                        }
                    }
                }
                if part.delay_ms > 0 {
                    thread::sleep(Duration::from_millis(part.delay_ms));
                }
                if let Err(error) = stream
                    .write_all(part.body.as_bytes())
                    .and_then(|_| stream.flush())
                {
                    // Cancellation legitimately closes this HTTP response. Keep the
                    // fixture alive for the next turn instead of panicking its listener.
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::BrokenPipe
                            | std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::ConnectionAborted
                    ) {
                        break;
                    }
                    panic!("write mock response: {error}");
                }
            }
            if scripted.is_empty() && handled_title {
                break;
            }
            if !handled_title && scripted.is_empty() {
                break;
            }
        }
    });
    ScriptedOpenAiServer {
        base_url: format!("http://{addr}"),
        requests,
        join: Some(join),
        shutdown,
    }
}

pub fn captured_non_title_requests(server: &ScriptedOpenAiServer) -> Vec<String> {
    server
        .captured_requests()
        .into_iter()
        .filter(|request| !request_is_session_title_request(request))
        .collect()
}

pub fn captured_title_requests(server: &ScriptedOpenAiServer) -> Vec<String> {
    server
        .captured_requests()
        .into_iter()
        .filter(|request| request_is_session_title_request(request))
        .collect()
}

fn request_is_session_title_request(request: &str) -> bool {
    let Some((_, body)) = request.split_once("\r\n\r\n") else {
        return false;
    };
    body.contains("Generate a short chat title from the user's first message.\\n")
}

fn session_title_response(request: &str, title: &str) -> (&'static str, Vec<ScriptedPart>) {
    if request_is_streaming(request) {
        return (
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
            session_title_sse_parts(request, title),
        );
    }
    (
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
        vec![ScriptedPart {
            delay_ms: 0,
            body: session_title_response_json(request, title),
        }],
    )
}

fn request_is_streaming(request: &str) -> bool {
    request
        .split_once("\r\n\r\n")
        .and_then(|(_, body)| serde_json::from_str::<Value>(body).ok())
        .and_then(|body| body.get("stream").and_then(Value::as_bool))
        == Some(true)
}

fn session_title_sse_parts(request: &str, title: &str) -> Vec<ScriptedPart> {
    if request.starts_with("POST /v1/responses ") {
        return vec![
            ScriptedPart {
                delay_ms: 0,
                body: format!(
                    "data: {{\"type\":\"response.output_text.delta\",\"item_id\":\"title-mock\",\"content_index\":0,\"delta\":\"{title}\"}}\n\n"
                ),
            },
            ScriptedPart {
                delay_ms: 0,
                body: "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":1,\"output_tokens\":1,\"total_tokens\":2}}}\n\n".to_string(),
            },
        ];
    }
    vec![
        ScriptedPart {
            delay_ms: 0,
            body: format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{title}\"}}}}]}}\n\n"),
        },
        ScriptedPart {
            delay_ms: 0,
            body: "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\n".to_string(),
        },
        ScriptedPart {
            delay_ms: 0,
            body: "data: [DONE]\n\n".to_string(),
        },
    ]
}

fn session_title_response_json(request: &str, title: &str) -> String {
    if request.starts_with("POST /v1/responses ") {
        return serde_json::json!({
            "id": "title-mock",
            "status": "completed",
            "output": [{
                "type": "message",
                "content": [{
                    "type": "output_text",
                    "text": title,
                }],
            }],
            "usage": {
                "input_tokens": 1,
                "output_tokens": 1,
                "total_tokens": 2,
            },
        })
        .to_string();
    }

    serde_json::json!({
        "id": "title-mock",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": title,
            },
            "finish_reason": "stop",
        }],
        "usage": {
            "prompt_tokens": 1,
            "completion_tokens": 1,
            "total_tokens": 2,
        },
    })
    .to_string()
}

pub fn sse_delta(content: &str) -> ScriptedPart {
    ScriptedPart {
        delay_ms: 0,
        body: format!(
            "data: {}\n\n",
            serde_json::json!({"choices":[{"delta":{"content":content}}]})
        ),
    }
}

pub fn sse_finish(reason: &str) -> ScriptedPart {
    ScriptedPart {
        delay_ms: 0,
        body: format!("data: {{\"choices\":[{{\"finish_reason\":\"{reason}\"}}]}}\n\n"),
    }
}

pub fn sse_done() -> ScriptedPart {
    ScriptedPart {
        delay_ms: 0,
        body: "data: [DONE]\n\n".to_string(),
    }
}

pub fn sse_tool_call(id: &str, name: &str, args_json: &str) -> ScriptedPart {
    let arguments = serde_json::to_string(args_json).expect("serialize tool call args");
    ScriptedPart {
        delay_ms: 0,
        body: format!(
            "data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":[{{\"index\":0,\"id\":\"{id}\",\"function\":{{\"name\":\"{name}\",\"arguments\":{arguments}}}}}]}}}}]}}\n\n"
        ),
    }
}

pub fn delayed(part: ScriptedPart, delay_ms: u64) -> ScriptedResponse {
    ScriptedResponse {
        parts: vec![ScriptedPart {
            delay_ms,
            body: part.body,
        }],
    }
}

pub fn response(parts: Vec<ScriptedPart>) -> ScriptedResponse {
    ScriptedResponse { parts }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    read_http_request_with_shutdown(stream, None)
}

fn read_http_request_with_shutdown(
    stream: &mut std::net::TcpStream,
    shutdown: Option<&AtomicBool>,
) -> String {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut body_start = None;
    let mut content_len = None;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if shutdown.is_some_and(|shutdown| shutdown.load(Ordering::Relaxed)) {
            break;
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                raw.extend_from_slice(&chunk[..read]);
                if body_start.is_none() {
                    if let Some(end) = find_header_end(&raw) {
                        body_start = Some(end + 4);
                        let headers = String::from_utf8_lossy(&raw[..end]);
                        content_len = headers.lines().find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())
                                .flatten()
                        });
                    }
                }
                if let (Some(start), Some(len)) = (body_start, content_len) {
                    if raw.len() >= start + len {
                        break;
                    }
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if let (Some(start), Some(len)) = (body_start, content_len) {
                    let body_len = raw.len().saturating_sub(start);
                    if body_len < len {
                        assert!(
                            Instant::now() < deadline,
                            "timed out reading mock request body: got {body_len} of {len} bytes"
                        );
                        continue;
                    }
                }
                if raw.is_empty() && Instant::now() < deadline {
                    continue;
                }
                break;
            }
            Err(err) => panic!("read mock request: {err}"),
        }
    }
    String::from_utf8_lossy(&raw).to_string()
}

pub fn try_extract_json_body(request: &str) -> Option<Value> {
    let body = request
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or("");
    serde_json::from_str(body).ok()
}

pub fn extract_json_body(request: &str) -> Value {
    try_extract_json_body(request)
        .unwrap_or_else(|| panic!("request body should be json: {request}"))
}

pub fn assert_ndjson_line(value: &Value) {
    assert!(
        value.get("type").is_some(),
        "expected typed NDJSON frame: {value}"
    );
}

pub fn fixture_path(parts: &[&str]) -> PathBuf {
    let mut path = Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf();
    for part in parts {
        path.push(part);
    }
    path
}
