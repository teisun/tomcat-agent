use std::sync::Arc;
use std::sync::Mutex as StdMutex;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::core::agent_loop::{AgentLoop, AgentLoopConfig};
use crate::core::llm::{
    ChatMessage, ChatMessageRole, ChatRequest, ChatResponse, LlmProvider, StreamEvent,
};
use crate::core::tools::primitive::BashTaskRegistry;
use crate::infra::error::AppError;
use crate::infra::DefaultEventBus;

use super::mocks::{test_binding, MockPrimitiveExecutor};

#[tokio::test]
async fn background_settlement_follows_queue_and_respects_tool_claims() {
    use crate::core::agent_loop::background_signal::{spawn_completion_subscriber, SettledTasks};
    use crate::core::agent_loop::{BackgroundCompletionRoutes, CompletionRoute};
    use parking_lot::Mutex;

    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(BashTaskRegistry::new(dir.path().to_owned()));
    let routes = BackgroundCompletionRoutes::default();
    let queue: Arc<Mutex<Vec<ChatMessage>>> = Default::default();
    let settled = SettledTasks::default();
    let handle = spawn_completion_subscriber(
        registry.clone(),
        routes.clone(),
        queue.clone(),
        settled.clone(),
        {
            let queue = queue.clone();
            let settled = settled.clone();
            move |id, _| {
                assert_eq!(queue.lock().len(), 1);
                assert!(!settled.lock().contains(id));
            }
        },
    );
    let claimed = registry
        .spawn(
            "while [ ! -f release ]; do sleep 0.05; done".into(),
            Some(dir.path().into()),
        )
        .await
        .unwrap()
        .task_id;
    routes
        .lock()
        .insert(claimed.clone(), CompletionRoute::ToolWillDeliver);
    std::fs::write(dir.path().join("release"), "").unwrap();
    let unclaimed = registry
        .spawn("echo done".into(), None)
        .await
        .unwrap()
        .task_id;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if settled.lock().len() == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(queue.lock().len(), 1);
    assert!(queue.lock()[0].text_content().unwrap().contains(&unclaimed));
    handle.abort();
    assert!(handle.await.unwrap_err().is_cancelled());
}

/// Use the waiting event as a barrier instead of guessing how long a model turn takes.
#[tokio::test]
async fn child_background_hold_resumes_settles_or_interrupts_without_spending_model_turns() {
    use super::mocks::RecordingStreamLlmProvider;
    use crate::core::agent_loop::{AgentRunOutcome, SubagentType};
    use crate::infra::EventBus;
    for action in ["finish", "stop-shell", "interrupt"] {
        let dir = tempfile::tempdir().unwrap();
        let registry = Arc::new(BashTaskRegistry::new(dir.path().join("logs")));
        let task = registry
            .spawn(
                "while [ ! -f release ]; do sleep 0.05; done; echo SHELL_RESULT".into(),
                Some(dir.path().to_owned()),
            )
            .await
            .unwrap();
        let text = || {
            vec![
                Ok(StreamEvent::ContentDelta {
                    delta: "report".into(),
                }),
                Ok(StreamEvent::FinishReason {
                    reason: "stop".into(),
                }),
            ]
        };
        let (llm, requests) = RecordingStreamLlmProvider::new(vec![text(), text()]);
        let bus = Arc::new(DefaultEventBus::new());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        bus.on(
            "background.waiting",
            Box::new(move |_| {
                tx.send(()).unwrap();
                Ok(())
            }),
        );
        let cancel = CancellationToken::new();
        let mut agent = AgentLoop::new(
            test_binding(Arc::new(llm), "gpt-4"),
            Arc::new(MockPrimitiveExecutor),
            bus,
            AgentLoopConfig {
                subagent_type: SubagentType::Explorer,
                ..Default::default()
            },
            cancel.clone(),
        )
        .with_bash_task_registry(registry.clone());
        let run = tokio::spawn(async move { agent.run(vec![ChatMessage::user("report")]).await });
        let timeout = std::time::Duration::from_secs(10);
        tokio::time::timeout(timeout, rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(requests.0.lock().unwrap().len(), 1);
        match action {
            "finish" => std::fs::write(dir.path().join("release"), "").unwrap(),
            "stop-shell" => registry.stop(&task.task_id).await.unwrap(),
            _ => cancel.cancel(),
        }
        let outcome = tokio::time::timeout(timeout, run).await.unwrap().unwrap();
        registry.stop_all_running().await.unwrap();
        assert!(rx.try_recv().is_err(), "only announce once");
        let reqs = requests.0.lock().unwrap();
        if action == "interrupt" {
            assert!(
                matches!(outcome, AgentRunOutcome::Interrupted(ref r) if r.final_text == "report")
            );
        } else {
            assert!(matches!(outcome, AgentRunOutcome::Completed(_)));
        }
        if action == "finish" {
            assert_eq!(reqs.len(), 2);
            assert_eq!(
                reqs[1]
                    .messages
                    .iter()
                    .filter(|m| m
                        .text_content()
                        .is_some_and(|s| s.contains("<background-task-finished task_id=")
                            && s.contains("SHELL_RESULT")))
                    .count(),
                1
            );
        } else {
            assert_eq!(reqs.len(), 1);
        }
    }
}

struct HungTaskBoundedProvider {
    requests: StdMutex<Vec<ChatRequest>>,
    task_id: StdMutex<Option<String>>,
}

impl HungTaskBoundedProvider {
    fn new() -> Self {
        Self {
            requests: StdMutex::new(Vec::new()),
            task_id: StdMutex::new(None),
        }
    }

    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    fn task_id(&self) -> Option<String> {
        self.task_id.lock().unwrap().clone()
    }
}

#[async_trait]
impl LlmProvider for HungTaskBoundedProvider {
    fn provider_name(&self) -> &str {
        "hung_task_bounded_mock"
    }

    async fn chat(&self, _req: ChatRequest) -> Result<ChatResponse, AppError> {
        Err(AppError::Llm("mock chat not used".to_string()))
    }

    async fn chat_stream(
        &self,
        req: ChatRequest,
    ) -> Result<
        Box<dyn tokio_stream::Stream<Item = Result<StreamEvent, AppError>> + Send + Unpin>,
        AppError,
    > {
        let step = {
            let mut requests = self.requests.lock().unwrap();
            requests.push(req.clone());
            requests.len() - 1
        };
        let events = match step {
            0 => single_tool_call_stream(
                "call-bash",
                "bash",
                r#"{"command":"printf HUNG_TIMEOUT_SNAPSHOT; sleep 30","run_in_background":true}"#,
            ),
            1 => {
                let task_id = extract_background_task_id(&req)?;
                *self.task_id.lock().unwrap() = Some(task_id.clone());
                single_tool_call_stream(
                    "call-task-output-1",
                    "task_output",
                    &format!(
                        r#"{{"task_id":"{}","since":0,"block":true,"wait_ms":150}}"#,
                        task_id
                    ),
                )
            }
            2 => {
                assert_wait_window_snapshot_present(&req)?;
                vec![
                    Ok(StreamEvent::ContentDelta {
                        delta: "HUNG_WAIT_STOPPED_OK".to_string(),
                    }),
                    Ok(StreamEvent::FinishReason {
                        reason: "stop".to_string(),
                    }),
                ]
            }
            _ => {
                return Err(AppError::Llm(format!(
                    "hung task mock should stop after 3 requests, got step={step}"
                )));
            }
        };

        Ok(Box::new(tokio_stream::iter(events)))
    }

    fn count_tokens(&self, _messages: &[ChatMessage]) -> Result<u32, AppError> {
        Ok(0)
    }
}

fn single_tool_call_stream(
    call_id: &str,
    name: &str,
    arguments: &str,
) -> Vec<Result<StreamEvent, AppError>> {
    vec![
        Ok(StreamEvent::ToolCallDelta {
            index: 0,
            id: Some(call_id.to_string()),
            name: Some(name.to_string()),
            arguments_delta: Some(arguments.to_string()),
        }),
        Ok(StreamEvent::FinishReason {
            reason: "tool_calls".to_string(),
        }),
    ]
}

fn extract_background_task_id(req: &ChatRequest) -> Result<String, AppError> {
    for message in req.messages.iter().rev() {
        if message.role != ChatMessageRole::Tool {
            continue;
        }
        let Some(content) = message.text_content() else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(content) else {
            continue;
        };
        if let Some(task_id) = value.get("taskId").and_then(|v| v.as_str()) {
            return Ok(task_id.to_string());
        }
    }
    Err(AppError::Llm(
        "expected prior bash tool result containing taskId".to_string(),
    ))
}

fn assert_wait_window_snapshot_present(req: &ChatRequest) -> Result<(), AppError> {
    for message in req.messages.iter().rev() {
        if message.role != ChatMessageRole::Tool {
            continue;
        }
        let Some(content) = message.text_content() else {
            continue;
        };
        if content.contains("\"wakeReason\":\"wait_window_elapsed\"")
            && content.contains("HUNG_TIMEOUT_SNAPSHOT")
            && content.contains("\"finished\":false")
        {
            return Ok(());
        }
    }
    Err(AppError::Llm(
        "expected wait-window tool result containing recent output snapshot".to_string(),
    ))
}

#[tokio::test]
async fn run_hung_background_task_wait_window_snapshot_keeps_turn_bounded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let registry = Arc::new(BashTaskRegistry::new(dir.path().join("tool-results")));
    let llm = Arc::new(HungTaskBoundedProvider::new());
    let event_bus = Arc::new(DefaultEventBus::new());
    let abort = CancellationToken::new();
    let mut loop_ = AgentLoop::new(
        test_binding(llm.clone(), "gpt-4"),
        Arc::new(MockPrimitiveExecutor),
        event_bus,
        AgentLoopConfig {
            session_id: "s-hung-timeout-bounded".to_string(),
            ..Default::default()
        },
        abort,
    )
    .with_bash_task_registry(registry.clone());

    let result = loop_
        .run(vec![ChatMessage::user(
            "start one hung background task and stop polling after the first wait-window snapshot",
        )])
        .await
        .unwrap();

    assert!(
        result.final_text.contains("HUNG_WAIT_STOPPED_OK"),
        "wait-window snapshot 后应立即停止轮询，实际 final_text={:?}",
        result.final_text
    );
    assert_eq!(llm.request_count(), 3, "应严格限制为 3 次 LLM 请求");

    if let Some(task_id) = llm.task_id() {
        let _ = registry.stop(&task_id).await;
    }
}
