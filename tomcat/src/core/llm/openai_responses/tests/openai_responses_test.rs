//! # `OpenAiResponsesProvider` wire 翻译 + 流式解析焦小测
//!
//! 覆盖（plan §5 Phase E.2 / E.3）：
//!
//! - `build_responses_input`：system→instructions、user/assistant 顺序、tool_call 配对
//!   翻译；多 system 退化进 input；空 assistant 跳过。
//! - `convert_tools_to_responses`：function shape 翻译；空 description 不写出。
//! - `count_tokens`：复用 chars/3 启发式，与 Completions 同口径。
//! - `responses_payload_to_chat_response`：text + usage 抽取；function_call 翻成 tool_calls。
//! - `responses_chunk_to_events`：text delta、function_call.added、arguments.delta、completed
//!   + usage 等映射到 `StreamEvent`。
//! - `ResponsesStream`：SSE 帧切分、NDJSON fallback；上层与 `OpenAiProvider` 同 Stream 契约。

use super::*;
use crate::core::agent_loop::{AgentLoop, AgentLoopConfig, AgentRunOutcome};
use crate::core::llm::multimodal::{
    UNSUPPORTED_FILE_INPUT_PLACEHOLDER, UNSUPPORTED_IMAGE_INPUT_PLACEHOLDER,
};
use crate::core::llm::provider::LlmProvider;
use crate::core::llm::tests::mocks::{MockHttpServer, ScriptedHttpResponse};
use crate::core::llm::types::{
    ChatMessage, ChatMessageContentPart, ChatRequest, ContextReference, MessageKind, StreamEvent,
    ThinkingSource,
};
use crate::core::llm::{Capabilities, Credential, ModelEntry, ResolvedCall};
use crate::core::session::manager::MessageAppendSink;
use crate::core::tools::primitive::{
    BashResult, DirEntry, EditFileResult, EditOperation, PrimitiveExecutor, PrimitiveOperation,
    WriteFileResult,
};
use crate::infra::error::{
    classify_llm_failure, llm_http_status, llm_http_status_error, llm_retry_after_ms, llm_stage,
    llm_summary, AppError, LlmErrorStage, LlmFailureKind,
};
use crate::infra::events::ToolDisplay;
use crate::infra::{wire, DefaultEventBus, EventBus, EventContext, LlmConfig};

use bytes::Bytes;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const TEST_KEY_ENV: &str = "__OPENAI_RESPONSES_TEST_KEY__";

fn responses_entry() -> ModelEntry {
    ModelEntry {
        id: "gpt-5.4".to_string(),
        model_name: None,
        api: "openai-responses".to_string(),
        provider: "openai".to_string(),
        api_key_env: Some(TEST_KEY_ENV.to_string()),
        base_url: Some("https://api.openai.com".to_string()),
        capabilities: Capabilities {
            vision: true,
            files: true,
            tools: true,
            reasoning: true,
        },
        context_window: None,
        context_window_options: Vec::new(),
        max_input_tokens: None,
        use_global_output_reserve: None,
        max_output_tokens: None,
        description: None,
        supported_speeds: Vec::new(),
        supported_reasoning_levels: vec![
            "low".to_string(),
            "medium".to_string(),
            "high".to_string(),
            "xhigh".to_string(),
        ],
        thinking_format: Some("openai".to_string()),
    }
}

fn provider_from_cfg(cfg: LlmConfig) -> OpenAiResponsesProvider {
    provider_from_entry(responses_entry(), cfg)
}

fn provider_from_entry(entry: ModelEntry, cfg: LlmConfig) -> OpenAiResponsesProvider {
    let runtime = cfg.runtime();
    let credential = Credential {
        provider: "openai".to_string(),
        env_name: TEST_KEY_ENV.to_string(),
        value: "stub-key".to_string(),
    };
    OpenAiResponsesProvider::new(&entry, &runtime, &credential).expect("provider new ok")
}

fn provider_with_stub_key() -> OpenAiResponsesProvider {
    provider_from_cfg(LlmConfig::default())
}

#[test]
fn tool_owned_media_responses_native_split_preserves_anchor_and_file_id() {
    use super::payload::build_responses_input_with_media_mode;
    use crate::core::llm::{tool_result_media::ToolResultMediaMode, ChatMessageContent};
    let mut first = ChatMessage::tool("one", "");
    first.content = Some(ChatMessageContent::Parts(vec![
        ChatMessageContentPart::text("first"),
        ChatMessageContentPart::image_base64_data("image/png", "aGVsbG8=").unwrap(),
        ChatMessageContentPart::image_file_id("file-image").unwrap(),
    ]));
    let mut second = ChatMessage::tool("two", "");
    second.content = Some(ChatMessageContent::Parts(vec![
        ChatMessageContentPart::text("second"),
        ChatMessageContentPart::file_file_id("file-pdf", Some("notes.pdf".into())).unwrap(),
    ]));
    let messages = vec![
        ChatMessage::user("old request"),
        ChatMessage::assistant_with_tool_calls(
            None,
            vec![
                json!({"id":"one","function":{"name":"read","arguments":"{}"}}),
                json!({"id":"two","function":{"name":"read","arguments":"{}"}}),
            ],
        ),
        first,
        second,
        {
            let mut tail = ChatMessage::user("current runtime");
            tail.kind = MessageKind::EphemeralTail;
            tail
        },
    ];
    let before = serde_json::to_value(&messages).unwrap();
    for mode in [ToolResultMediaMode::Native, ToolResultMediaMode::Split] {
        let (instructions, input) =
            build_responses_input_with_media_mode(&messages, &test_profile(), true, false, 2, mode);
        assert!(instructions.unwrap().contains("current runtime"));
        assert_eq!(input[0]["call_id"], "one");
        assert_eq!(input[1]["call_id"], "two");
        if mode == ToolResultMediaMode::Native {
            assert_eq!(input.len(), 2);
            assert_eq!(input[0]["output"][0]["text"], "first");
            assert_eq!(
                input[0]["output"][1]["image_url"],
                "data:image/png;base64,aGVsbG8="
            );
            assert_eq!(input[0]["output"][2]["file_id"], "file-image");
            assert_eq!(input[1]["output"][1]["file_id"], "file-pdf");
        } else {
            assert_eq!(input.len(), 3);
            assert_eq!(input[0]["output"], "first");
            assert_eq!(input[1]["output"], "second");
            assert_eq!(input[2]["role"], "user");
            assert_eq!(input[2]["content"][2]["file_id"], "file-image");
            assert_eq!(input[2]["content"][3]["file_id"], "file-pdf");
        }
    }
    assert_eq!(serde_json::to_value(messages).unwrap(), before);
}

#[test]
fn tool_media_responses_wire_equals_user_media() {
    let parts = vec![ChatMessageContentPart::image_base64_data("image/png", "aGVsbG8=").unwrap()];
    let request = |message| ChatRequest {
        model: "gpt-5.4".into(),
        messages: vec![message],
        ..Default::default()
    };
    assert_eq!(
        provider_with_stub_key()
            .build_request_body(&request(ChatMessage::tool_media(parts.clone())), true),
        provider_with_stub_key()
            .build_request_body(&request(ChatMessage::user_with_parts(parts)), true)
    );
}

#[test]
fn responses_wire_omits_local_message_metadata() {
    let mut message = ChatMessage::assistant("wire-visible text");
    message.summary_title = Some("local summary".to_string());
    message.is_error = Some(true);
    message.tool_display = Some(ToolDisplay::Text {
        text: "local tool display".to_string(),
    });
    message.usage = Some(Default::default());
    let request = ChatRequest {
        model: "gpt-5.4".to_string(),
        messages: vec![message],
        ..Default::default()
    };

    let body = provider_with_stub_key().build_request_body(&request, true);
    let serialized = serde_json::to_string(&body).expect("serialize wire body");
    for local_field in ["tool_display", "summary_title", "usage", "is_error"] {
        assert!(
            !serialized.contains(local_field),
            "Responses wire leaked local field `{local_field}`: {serialized}"
        );
    }
}

#[test]
fn responses_wire_fingerprint_tracks_each_input_prefix() {
    let input = vec![
        json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "one"}]}),
        json!({"type": "function_call", "call_id": "call-1", "name": "read", "arguments": "{}"}),
        json!({"type": "function_call_output", "call_id": "call-1", "output": "two"}),
    ];

    let expected = (1..=input.len())
        .map(|end| fingerprint(&serde_json::Value::Array(input[..end].to_vec())))
        .collect::<Vec<_>>();

    assert_eq!(rolling_array_fingerprints(&input), expected);
}

fn test_profile() -> crate::core::llm::ProviderCompatProfile {
    crate::core::llm::ProviderCompatProfile::openai_responses("gpt-5")
}

fn build_responses_input_test(
    messages: &[ChatMessage],
) -> (Option<String>, Vec<serde_json::Value>) {
    let profile = test_profile();
    build_responses_input(messages, &profile, true, true, 0)
}

fn new_responses_stream<S>(stream: S, prefer_ndjson: bool) -> ResponsesStream<S> {
    ResponsesStream::new(stream, prefer_ndjson, test_profile(), true)
}

/// Guard against executing tools from failed stream attempts. Any call reaching
/// this executor is a test failure, including the complete-but-discarded fixture.
struct UnusedPrimitive;

#[async_trait::async_trait]
impl PrimitiveExecutor for UnusedPrimitive {
    async fn read_file(&self, _path: &str, _plugin_id: &str) -> Result<String, AppError> {
        unreachable!("cross-layer stream fixture must not call tools")
    }

    async fn list_dir(&self, _path: &str, _plugin_id: &str) -> Result<Vec<DirEntry>, AppError> {
        unreachable!("cross-layer stream fixture must not call tools")
    }

    async fn write_file(
        &self,
        _path: &str,
        _content: &str,
        _overwrite: bool,
        _plugin_id: &str,
    ) -> Result<WriteFileResult, AppError> {
        unreachable!("cross-layer stream fixture must not call tools")
    }

    async fn edit_file(
        &self,
        _path: &str,
        _edits: Vec<EditOperation>,
        _plugin_id: &str,
    ) -> Result<EditFileResult, AppError> {
        unreachable!("cross-layer stream fixture must not call tools")
    }

    async fn execute_bash(
        &self,
        _command: &str,
        _cwd: Option<&str>,
        _plugin_id: &str,
        _foreground_wait_ms: Option<u64>,
    ) -> Result<BashResult, AppError> {
        unreachable!("cross-layer stream fixture must not call tools")
    }

    async fn require_user_confirmation(
        &self,
        _operation: PrimitiveOperation,
        _preview: &str,
        _plugin_id: &str,
    ) -> Result<bool, AppError> {
        unreachable!("cross-layer stream fixture must not call tools")
    }
}

#[derive(Default)]
struct CrossLayerAppendSink {
    messages: Mutex<Vec<serde_json::Value>>,
    custom_entries: Mutex<Vec<serde_json::Value>>,
}

impl MessageAppendSink for CrossLayerAppendSink {
    fn append_message(&self, value: serde_json::Value) -> Result<String, AppError> {
        self.messages.lock().unwrap().push(value);
        Ok("cross-layer-message".to_string())
    }

    fn append_custom_entry(&self, extra: serde_json::Value) -> Result<(), AppError> {
        self.custom_entries.lock().unwrap().push(extra);
        Ok(())
    }

    fn append_message_with_id(
        &self,
        value: serde_json::Value,
        forced_id: &str,
    ) -> Result<String, AppError> {
        self.messages.lock().unwrap().push(value);
        Ok(forced_id.to_string())
    }
}

fn cross_layer_agent(
    provider: OpenAiResponsesProvider,
    sink: Option<Arc<dyn MessageAppendSink>>,
) -> (AgentLoop, Arc<DefaultEventBus>) {
    let event_bus = Arc::new(DefaultEventBus::new());
    let agent = AgentLoop::new(
        ResolvedCall::from_parts_unchecked(Arc::new(provider), "gpt-5", "gpt-5"),
        Arc::new(UnusedPrimitive),
        event_bus.clone(),
        AgentLoopConfig {
            max_attempts: 2,
            message_append_sink: sink,
            retry_base_delay_ms: 0,
            session_id: "responses-cross-layer".to_string(),
            ..Default::default()
        },
        CancellationToken::new(),
    );
    (agent, event_bus)
}

#[test]
fn files_adapter_is_lazy_once_per_provider() {
    let cfg = LlmConfig::default();
    let p = provider_from_cfg(cfg.clone());

    let a1 = p
        .files_adapter(&cfg.files)
        .expect("openai-responses should support files");
    let a2 = p
        .files_adapter(&cfg.files)
        .expect("openai-responses should support files");
    assert!(
        std::sync::Arc::ptr_eq(&a1, &a2),
        "same provider should lazily init files adapter once"
    );
}

#[test]
fn build_responses_input_extracts_first_system_to_instructions() {
    let msgs = vec![ChatMessage::system("be helpful"), ChatMessage::user("hi")];
    let (ins, input) = build_responses_input_test(&msgs);
    assert_eq!(ins.as_deref(), Some("be helpful"));
    assert_eq!(input.len(), 1);
    assert_eq!(input[0]["role"], "user");
    assert_eq!(input[0]["content"][0]["type"], "input_text");
    assert_eq!(input[0]["content"][0]["text"], "hi");
}

#[test]
fn build_responses_input_promotes_ephemeral_tail_to_instructions() {
    let mut tail = ChatMessage::user("runtime-only workspace state");
    tail.kind = MessageKind::EphemeralTail;
    let msgs = vec![
        ChatMessage::system("stable instructions"),
        ChatMessage::user("hi"),
        tail,
    ];

    let (ins, input) = build_responses_input_test(&msgs);

    assert_eq!(
        ins.as_deref(),
        Some("stable instructions\n\nruntime-only workspace state")
    );
    assert_eq!(
        input.len(),
        1,
        "runtime tail must not create a moving input item"
    );
    assert_eq!(input[0]["role"], "user");
    assert_eq!(input[0]["content"][0]["text"], "hi");
    assert!(
        !serde_json::to_string(&input)
            .expect("serialize Responses input")
            .contains("runtime-only workspace state"),
        "EphemeralTail must never be serialized as a Responses dialogue item"
    );
}

#[test]
fn build_responses_input_second_system_falls_back_to_input_message() {
    let msgs = vec![
        ChatMessage::system("primary"),
        ChatMessage::system("secondary"),
        ChatMessage::user("ping"),
    ];
    let (ins, input) = build_responses_input_test(&msgs);
    assert_eq!(ins.as_deref(), Some("primary"));
    assert_eq!(input.len(), 2);
    assert_eq!(input[0]["role"], "system");
    assert_eq!(input[0]["content"][0]["type"], "input_text");
    assert_eq!(input[0]["content"][0]["text"], "secondary");
    assert_eq!(input[1]["role"], "user");
}

#[test]
fn build_responses_input_keeps_user_assistant_order() {
    let msgs = vec![
        ChatMessage::user("q1"),
        ChatMessage::assistant("a1"),
        ChatMessage::user("q2"),
    ];
    let (_ins, input) = build_responses_input_test(&msgs);
    assert_eq!(input.len(), 3);
    assert_eq!(input[0]["role"], "user");
    assert_eq!(input[1]["role"], "assistant");
    assert_eq!(input[1]["content"][0]["type"], "output_text");
    assert_eq!(input[1]["content"][0]["text"], "a1");
    assert_eq!(input[2]["role"], "user");
}

#[test]
fn build_responses_input_translates_tool_call_pair() {
    let assistant = ChatMessage::assistant_with_tool_calls(
        Some("calling tool"),
        vec![json!({
            "id": "call_1",
            "type": "function",
            "function": {"name": "search", "arguments": "{\"q\":\"x\"}"}
        })],
    );
    let tool_msg = ChatMessage::tool("call_1", "found 3 items");
    let msgs = vec![ChatMessage::user("please search"), assistant, tool_msg];
    let (_ins, input) = build_responses_input_test(&msgs);
    assert_eq!(input.len(), 4);
    assert_eq!(input[1]["role"], "assistant");
    assert_eq!(input[1]["content"][0]["text"], "calling tool");
    assert_eq!(input[2]["type"], "function_call");
    assert_eq!(input[2]["call_id"], "call_1");
    assert_eq!(input[2]["name"], "search");
    assert_eq!(input[2]["arguments"], "{\"q\":\"x\"}");
    assert_eq!(input[3]["type"], "function_call_output");
    assert_eq!(input[3]["call_id"], "call_1");
    assert_eq!(input[3]["output"], "found 3 items");
}

#[test]
fn build_responses_input_translates_hydrate_recovered_interrupted_tool_result() {
    let assistant = ChatMessage::assistant_with_tool_calls(
        Some("calling tool"),
        vec![json!({
            "id": "call_1",
            "type": "function",
            "function": {"name": "read", "arguments": "{}"}
        })],
    );
    let msgs = vec![
        ChatMessage::user("resume"),
        assistant,
        ChatMessage::tool("call_1", "[interrupted]"),
    ];
    let (_ins, input) = build_responses_input_test(&msgs);
    assert_eq!(input[2]["type"], "function_call");
    assert_eq!(input[2]["call_id"], "call_1");
    assert_eq!(input[3]["type"], "function_call_output");
    assert_eq!(input[3]["call_id"], "call_1");
    assert_eq!(input[3]["output"], "[interrupted]");
}

#[test]
fn convert_tools_to_responses_translates_function_shape() {
    let tools = vec![json!({
        "type": "function",
        "function": {
            "name": "echo",
            "description": "Echo back",
            "parameters": {"type": "object", "properties": {"text": {"type": "string"}}}
        }
    })];
    let out = convert_tools_to_responses(&tools);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0]["type"], "function");
    assert_eq!(out[0]["name"], "echo");
    assert_eq!(out[0]["description"], "Echo back");
    assert_eq!(out[0]["strict"], false);
    let mut strict = tools.clone();
    strict[0]["function"]["strict"] = json!(true);
    assert_eq!(convert_tools_to_responses(&strict)[0]["strict"], true);
    assert_eq!(out[0]["parameters"]["type"], "object");
}

#[test]
fn convert_tools_to_responses_drops_blank_description() {
    let tools = vec![json!({
        "type": "function",
        "function": {
            "name": "blank",
            "description": "   ",
            "parameters": {"type": "object"}
        }
    })];
    let out = convert_tools_to_responses(&tools);
    assert!(out[0].get("description").is_none());
}

#[test]
fn count_tokens_uses_chars_div_3_heuristic() {
    let p = provider_with_stub_key();
    let msgs = vec![ChatMessage::user("abcdef")]; // 6 chars / 3 = 2
    let n = p.count_tokens(&msgs).expect("count tokens");
    assert_eq!(n, 2);
}

#[test]
fn responses_payload_to_chat_response_extracts_text_and_usage() {
    let raw = json!({
        "id": "resp_1",
        "status": "completed",
        "output": [{
            "type": "message",
            "content": [{"type": "output_text", "text": "hello"}]
        }],
        "usage": {
            "input_tokens": 5,
            "output_tokens": 3,
            "total_tokens": 8,
            "input_tokens_details": {"cached_tokens": 4}
        }
    });
    let r = responses_payload_to_chat_response(&raw);
    assert_eq!(r.id.as_deref(), Some("resp_1"));
    assert_eq!(r.choices.len(), 1);
    assert_eq!(r.choices[0].message.text_content(), Some("hello"));
    assert_eq!(r.choices[0].finish_reason.as_deref(), Some("stop"));
    let u = r.usage.as_ref().expect("usage present");
    assert_eq!(u.prompt_tokens, 5);
    assert_eq!(u.completion_tokens, 3);
    assert_eq!(u.total_tokens, Some(8));
    assert_eq!(u.cache_read_tokens, Some(4));
    assert_eq!(u.cache_write_tokens, None);
}

#[test]
fn responses_payload_without_cache_details_leaves_cache_usage_empty() {
    let raw = json!({
        "id": "resp_1",
        "status": "completed",
        "output": [{
            "type": "message",
            "content": [{"type": "output_text", "text": "hello"}]
        }],
        "usage": {"input_tokens": 5, "output_tokens": 3, "total_tokens": 8}
    });

    let usage = responses_payload_to_chat_response(&raw)
        .usage
        .expect("usage present");
    assert_eq!(usage.cache_read_tokens, None);
    assert_eq!(usage.cache_write_tokens, None);
}

#[test]
fn responses_payload_translates_function_call_to_tool_calls() {
    let raw = json!({
        "id": "resp_2",
        "status": "completed",
        "output": [{
            "type": "function_call",
            "call_id": "call_x",
            "name": "lookup",
            "arguments": "{\"id\":42}"
        }]
    });
    let r = responses_payload_to_chat_response(&raw);
    let calls = r.choices[0]
        .message
        .tool_calls
        .as_ref()
        .expect("tool_calls present");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["id"], "call_x");
    assert_eq!(calls[0]["function"]["name"], "lookup");
    assert_eq!(calls[0]["function"]["arguments"], "{\"id\":42}");
}

#[test]
fn responses_payload_completed_function_call_prefers_tool_calls_finish_reason() {
    let raw = json!({
        "id": "resp_2b",
        "status": "completed",
        "output": [{
            "type": "function_call",
            "call_id": "call_x",
            "name": "lookup",
            "arguments": "{\"id\":42}"
        }]
    });
    let r = responses_payload_to_chat_response(&raw);
    assert_eq!(r.choices[0].finish_reason.as_deref(), Some("tool_calls"));
    assert_eq!(
        r.choices[0].message.finish_reason.as_deref(),
        Some("tool_calls")
    );
}

#[test]
fn responses_payload_completed_reasoning_only_stays_stop() {
    let raw = json!({
        "id": "resp_reasoning_exhausted",
        "status": "completed",
        "output": [{"type": "reasoning", "summary": []}],
        "usage": {
            "input_tokens": 100,
            "output_tokens": 8192,
            "output_tokens_details": {"reasoning_tokens": 8000}
        }
    });

    let response = responses_payload_to_chat_response(&raw);

    assert_eq!(
        response.choices[0].finish_reason.as_deref(),
        Some("stop"),
        "a completed response remains stop regardless of its reasoning-token ratio"
    );
    assert_eq!(
        response.choices[0].message.finish_reason.as_deref(),
        Some("stop")
    );
}

#[test]
fn responses_payload_completed_empty_structured_response_stays_stop_without_reasoning_exhaustion() {
    let raw = json!({
        "id": "resp_legitimate_empty",
        "status": "completed",
        "output": [],
        "usage": {
            "input_tokens": 100,
            "output_tokens": 8,
            "output_tokens_details": {"reasoning_tokens": 0}
        }
    });

    let response = responses_payload_to_chat_response(&raw);

    assert_eq!(
        response.choices[0].finish_reason.as_deref(),
        Some("stop"),
        "the heuristic must not turn an ordinary structured empty completion into a truncation"
    );
}

#[test]
fn responses_payload_incomplete_content_filter_maps_to_error_metadata() {
    let raw = json!({
        "id": "resp_2c",
        "status": "incomplete",
        "incomplete_details": {"reason": "content_filter"},
        "output": []
    });
    let r = responses_payload_to_chat_response(&raw);
    assert_eq!(r.choices[0].finish_reason.as_deref(), Some("error"));
    assert_eq!(
        r.choices[0].message.error_message.as_deref(),
        Some("content_filter")
    );
    assert_eq!(r.choices[0].message.finish_reason.as_deref(), Some("error"));
}

#[test]
fn responses_chunk_text_delta_emits_content_delta() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let value = json!({
        "type": "response.output_text.delta",
        "item_id": "msg_1",
        "content_index": 0,
        "delta": "Hello"
    });
    let events = responses_chunk_to_events(&value, &mut tracks);
    assert_eq!(events.len(), 1);
    assert!(
        matches!(&events[0], StreamEvent::ContentDelta { delta } if delta == "Hello"),
        "unexpected {:?}",
        events[0]
    );
}

#[test]
fn responses_chunk_function_call_added_emits_initial_tool_call() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let value = json!({
        "type": "response.output_item.added",
        "item": {
            "type": "function_call",
            "id": "fc_1",
            "call_id": "call_1",
            "name": "echo",
            "arguments": ""
        }
    });
    let events = responses_chunk_to_events(&value, &mut tracks);
    assert_eq!(events.len(), 1);
    if let StreamEvent::ToolCallDelta {
        index,
        id,
        name,
        arguments_delta,
    } = &events[0]
    {
        assert_eq!(*index, 0);
        assert_eq!(id.as_deref(), Some("call_1"));
        assert_eq!(name.as_deref(), Some("echo"));
        assert!(arguments_delta.is_none());
    } else {
        panic!("expected ToolCallDelta, got {:?}", events[0]);
    }
}

#[test]
fn responses_chunk_function_call_arguments_delta_appends_to_track() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let init = json!({
        "type": "response.output_item.added",
        "item": {
            "type": "function_call",
            "id": "fc_1",
            "call_id": "call_1",
            "name": "echo",
            "arguments": ""
        }
    });
    responses_chunk_to_events(&init, &mut tracks);
    let value = json!({
        "type": "response.function_call_arguments.delta",
        "item_id": "fc_1",
        "delta": "{\"q\":\"x\"}"
    });
    let events = responses_chunk_to_events(&value, &mut tracks);
    assert_eq!(events.len(), 1);
    if let StreamEvent::ToolCallDelta {
        index,
        id,
        name,
        arguments_delta,
    } = &events[0]
    {
        assert_eq!(*index, 0);
        // 之前 added 帧已 emit 过 name，所以这里不再重复。
        assert!(id.is_none());
        assert!(name.is_none());
        assert_eq!(arguments_delta.as_deref(), Some("{\"q\":\"x\"}"));
    } else {
        panic!("expected ToolCallDelta, got {:?}", events[0]);
    }
}

#[test]
fn responses_chunk_completed_emits_finish_and_usage() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let value = json!({
        "type": "response.completed",
        "response": {
            "usage": {
                "input_tokens": 7,
                "output_tokens": 4,
                "total_tokens": 11,
                "input_tokens_details": {"cached_tokens": 5},
                "output_tokens_details": {"reasoning_tokens": 3}
            }
        }
    });
    let events = responses_chunk_to_events(&value, &mut tracks);
    assert_eq!(events.len(), 2);
    assert!(
        matches!(&events[0], StreamEvent::FinishReason { reason } if reason == "stop"),
        "unexpected {:?}",
        events[0]
    );
    if let StreamEvent::Usage {
        prompt_tokens,
        completion_tokens,
        cache_read_tokens,
        cache_write_tokens,
        total_tokens,
        reasoning_tokens,
        text_tokens,
        ..
    } = &events[1]
    {
        assert_eq!(*prompt_tokens, 7);
        assert_eq!(*completion_tokens, 4);
        assert_eq!(*cache_read_tokens, Some(5));
        assert_eq!(*cache_write_tokens, None);
        assert_eq!(*total_tokens, Some(11));
        assert_eq!(*reasoning_tokens, Some(3));
        assert_eq!(*text_tokens, Some(1));
    } else {
        panic!("expected Usage, got {:?}", events[1]);
    }
}

#[test]
fn responses_chunk_completed_emits_reasoning_snapshot_with_response_id() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let mut reasoning = ReasoningState::default();
    let item_done = json!({
        "type": "response.output_item.done",
        "item": {
            "id": "rs_1",
            "type": "reasoning",
            "encrypted_content": "enc_123",
            "summary": [{"type": "summary_text", "text": "safe summary"}]
        }
    });
    let completed = json!({
        "type": "response.completed",
        "response": {
            "id": "resp_123",
            "status": "completed"
        }
    });
    let events = [item_done, completed]
        .into_iter()
        .flat_map(|value| {
            let profile = test_profile();
            responses_chunk_to_events_with_state(
                &value,
                &mut tracks,
                &mut reasoning,
                &profile,
                true,
            )
        })
        .collect::<Vec<_>>();
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ReasoningSnapshot {
            thinking_text: Some(text),
            reasoning_continuation: Some(continuation),
            continuity: Some(continuity)
        } if text == "safe summary"
            && continuity.replay_requirement == crate::core::llm::ReplayRequirement::SameProfileOptional
            && continuation.provider_refs.as_ref().and_then(|refs| refs.openai_response_id.as_deref()) == Some("resp_123")
            && continuation.opaque_payload[0]["encrypted_content"] == json!("enc_123")
    )));
}

#[test]
fn responses_chunk_completed_skips_snapshot_when_profile_capture_mode_is_none() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let mut reasoning = ReasoningState::default();
    let profile = crate::core::llm::ProviderCompatProfile::chat_completions("gpt-5");
    let item_done = json!({
        "type": "response.output_item.done",
        "item": {
            "id": "rs_1",
            "type": "reasoning",
            "encrypted_content": "enc_123",
            "summary": [{"type": "summary_text", "text": "safe summary"}]
        }
    });
    let completed = json!({
        "type": "response.completed",
        "response": {
            "id": "resp_123",
            "status": "completed"
        }
    });
    let events = [item_done, completed]
        .into_iter()
        .flat_map(|value| {
            responses_chunk_to_events_with_state(
                &value,
                &mut tracks,
                &mut reasoning,
                &profile,
                true,
            )
        })
        .collect::<Vec<_>>();
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, StreamEvent::ReasoningSnapshot { .. })),
        "capture_mode=None 时不应产生 continuity snapshot: {events:?}"
    );
}

#[test]
fn responses_chunk_completed_with_function_call_emits_tool_calls_finish_reason() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let init = json!({
        "type": "response.output_item.added",
        "item": {
            "type": "function_call",
            "id": "fc_1",
            "call_id": "call_1",
            "name": "echo",
            "arguments": ""
        }
    });
    responses_chunk_to_events(&init, &mut tracks);
    let done = json!({
        "type": "response.completed",
        "response": {
            "status": "completed"
        }
    });
    let events = responses_chunk_to_events(&done, &mut tracks);
    assert!(
        matches!(&events[0], StreamEvent::FinishReason { reason } if reason == "tool_calls"),
        "unexpected {:?}",
        events
    );
}

#[test]
fn responses_chunk_incomplete_max_output_tokens_emits_notice_finish_and_usage() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let value = json!({
        "type": "response.incomplete",
        "response": {
            "status": "incomplete",
            "incomplete_details": {"reason": "max_output_tokens"},
            "usage": {"input_tokens": 7, "output_tokens": 4, "total_tokens": 11}
        }
    });
    let events = responses_chunk_to_events(&value, &mut tracks);
    assert_eq!(events.len(), 3);
    assert!(matches!(
        &events[0],
        StreamEvent::LlmNotice {
            finish_reason,
            message
        } if finish_reason == "max_output_tokens" && message.contains(&crate::infra::i18n::tr_in(crate::infra::i18n::Locale::En, "llm.maxOutputNotice", &[]))
    ));
    assert!(matches!(
        &events[1],
        StreamEvent::FinishReason { reason } if reason == "max_output_tokens"
    ));
    assert!(matches!(&events[2], StreamEvent::Usage { .. }));
}

#[tokio::test]
async fn speed_responses_http_stream_and_non_stream_keep_max_independent() {
    use crate::core::llm::{Speed, ThinkingLevel};
    use tokio_stream::StreamExt;
    let speeds = [
        (None, None),
        (Some(Speed::Standard), Some("default")),
        (Some(Speed::Fast), Some("priority")),
    ];
    for stream in [false, true] {
        let payload = if stream {
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"OK\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n"
        } else {
            r#"{"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"OK"}]}]}"#
        };
        let server =
            MockHttpServer::start(vec![ScriptedHttpResponse::json(200, payload); speeds.len()])
                .await;
        let mut entry = responses_entry();
        entry.base_url = Some(server.base_url.clone());
        let mut provider = provider_from_entry(entry, LlmConfig::default());
        provider.client = reqwest::Client::builder().no_proxy().build().unwrap();
        for (speed, _) in speeds {
            let request = ChatRequest {
                messages: vec![ChatMessage::user("OK")],
                model: "gpt-5.6-sol".into(),
                speed,
                thinking_level: Some(ThinkingLevel::Max),
                ..Default::default()
            };
            if stream {
                let mut events = provider.chat_stream(request).await.unwrap();
                while let Some(event) = events.next().await {
                    event.unwrap();
                }
            } else {
                provider.chat(request).await.unwrap();
            }
        }
        for (raw, (_, expected)) in server.request_texts().iter().zip(speeds) {
            let body: serde_json::Value =
                serde_json::from_str(raw.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(body.get("service_tier").and_then(|v| v.as_str()), expected);
            assert_eq!(body["reasoning"]["effort"], "max");
            assert_eq!(body["stream"], stream);
            assert_eq!(body["model"], "gpt-5.6-sol");
        }
        assert_eq!(server.request_count(), speeds.len());
        server.shutdown().await;
    }
}

#[test]
fn responses_build_request_body_uses_model_name_when_present() {
    let mut entry = responses_entry();
    entry.id = "gpt-5.4_litellm-sunmi".to_string();
    entry.model_name = Some("gpt-5.4".to_string());
    let runtime = LlmConfig::default().runtime();
    let credential = Credential {
        provider: "litellm-sunmi".to_string(),
        env_name: "LITELLM_SUNMI_API_KEY".to_string(),
        value: "stub-key".to_string(),
    };
    let provider =
        OpenAiResponsesProvider::new(&entry, &runtime, &credential).expect("provider new ok");
    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: String::new(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: Some("session-1:main".to_string()),
        tools: None,
    };
    let body = provider.build_request_body(&req, true);
    assert_eq!(body["model"], "gpt-5.4");
    assert_eq!(body["prompt_cache_key"], "session-1:main");
}

#[test]
fn responses_build_request_body_maps_catalog_id_to_model_name() {
    let mut entry = responses_entry();
    entry.id = "gpt-5.4_litellm-sunmi".to_string();
    entry.model_name = Some("gpt-5.4".to_string());
    let runtime = LlmConfig::default().runtime();
    let credential = Credential {
        provider: "litellm-sunmi".to_string(),
        env_name: "LITELLM_SUNMI_API_KEY".to_string(),
        value: "stub-key".to_string(),
    };
    let provider =
        OpenAiResponsesProvider::new(&entry, &runtime, &credential).expect("provider new ok");
    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: "gpt-5.4_litellm-sunmi".to_string(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = provider.build_request_body(&req, true);
    assert_eq!(body["model"], "gpt-5.4");
}

#[test]
fn responses_build_request_body_without_model_name_uses_id() {
    let mut entry = responses_entry();
    entry.id = "custom-responses-id".to_string();
    entry.model_name = None;
    let runtime = LlmConfig::default().runtime();
    let credential = Credential {
        provider: "openai".to_string(),
        env_name: TEST_KEY_ENV.to_string(),
        value: "stub-key".to_string(),
    };
    let provider =
        OpenAiResponsesProvider::new(&entry, &runtime, &credential).expect("provider new ok");
    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: String::new(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = provider.build_request_body(&req, true);
    assert_eq!(body["model"], "custom-responses-id");
}

#[test]
fn responses_build_request_body_disabled_thinking_sends_lowest_declared_effort() {
    let cfg = LlmConfig {
        thinking: crate::infra::config::ThinkingConfig {
            enabled: false,
            ..crate::infra::config::ThinkingConfig::default()
        },
        ..LlmConfig::default()
    };
    let p = provider_from_cfg(cfg.clone());

    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = p.build_request_body(&req, true);
    assert_eq!(
        body["reasoning"]["effort"], "low",
        "thinking.enabled=false 发该型号声明的最低档: {body}"
    );
    assert!(body.get("thinking").is_none());
    assert!(
        body.get("max_output_tokens").is_none(),
        "OpenAI Responses must omit an unspecified output limit so the provider may adapt it: {body}"
    );
}

#[test]
fn responses_build_request_body_uses_resolved_cap_not_callers_raw_request() {
    let provider = provider_from_cfg(LlmConfig::default());
    let request = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: "gpt-5".into(),
        // The resolver accepts this as the caller's product request, then
        // clamps it to the model capacity below before it reaches the wire.
        max_tokens: Some(256_000),
        resolved_output_limit: Some(128_000),
        stream: Some(true),
        ..Default::default()
    };

    let body = provider.build_request_body(&request, true);
    assert_eq!(body["max_output_tokens"], 128_000);
}

#[test]
fn responses_build_request_body_high_writes_reasoning_effort() {
    let cfg = LlmConfig {
        thinking: crate::infra::config::ThinkingConfig {
            enabled: true,
            level: "high".into(),
            show: crate::infra::config::ThinkingDisplay::Summary,
            persist: false,
            ..crate::infra::config::ThinkingConfig::default()
        },
        ..LlmConfig::default()
    };
    let p = provider_from_cfg(cfg.clone());

    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = p.build_request_body(&req, true);
    assert_eq!(
        body["reasoning"]["effort"], "high",
        "thinking 启用后应写 reasoning.effort: {}",
        body
    );
    assert_eq!(
        body["reasoning"]["summary"], "auto",
        "show=summary && persist=false 时也应请求 reasoning.summary: {}",
        body
    );
    assert!(
        body.get("thinking").is_none(),
        "OpenAI 系不应同时写 thinking 对象"
    );
}

#[test]
fn responses_auto_thinking_format_ignores_claude_model_name_on_responses_wire() {
    let mut entry = responses_entry();
    entry.id = "claude-relay".to_string();
    entry.model_name = Some("claude-opus-4-6".to_string());
    entry.provider = "relay".to_string();
    entry.base_url = Some("https://gateway.example.test/v1".to_string());
    entry.thinking_format = None;
    let provider = provider_from_entry(entry, LlmConfig::default());
    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: String::new(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = provider.build_request_body(&req, true);
    assert_eq!(
        body["reasoning"]["effort"], "high",
        "responses wire 不应被 claude 名字误导成 anthropic thinking"
    );
    assert!(body.get("thinking").is_none());
}

#[test]
fn responses_build_request_body_show_true_writes_reasoning_summary_auto() {
    let cfg = LlmConfig {
        thinking: crate::infra::config::ThinkingConfig {
            enabled: true,
            show: crate::infra::config::ThinkingDisplay::Full,
            persist: false,
            ..crate::infra::config::ThinkingConfig::default()
        },
        ..LlmConfig::default()
    };
    let p = provider_from_cfg(cfg.clone());

    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = p.build_request_body(&req, true);
    assert_eq!(
        body["reasoning"]["summary"], "auto",
        "show=full 时应请求 summary"
    );
}

#[test]
fn responses_build_request_body_persist_true_writes_reasoning_summary_auto() {
    let cfg = LlmConfig {
        thinking: crate::infra::config::ThinkingConfig {
            enabled: true,
            show: crate::infra::config::ThinkingDisplay::Summary,
            persist: true,
            ..crate::infra::config::ThinkingConfig::default()
        },
        ..LlmConfig::default()
    };
    let p = provider_from_cfg(cfg.clone());

    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = p.build_request_body(&req, true);
    assert_eq!(
        body["reasoning"]["summary"], "auto",
        "persist=true 时应请求 summary，即使 show=summary"
    );
}

#[test]
fn responses_build_request_body_show_and_persist_false_still_writes_reasoning_summary_auto() {
    let cfg = LlmConfig {
        thinking: crate::infra::config::ThinkingConfig {
            enabled: true,
            show: crate::infra::config::ThinkingDisplay::Summary,
            persist: false,
            ..crate::infra::config::ThinkingConfig::default()
        },
        ..LlmConfig::default()
    };
    let p = provider_from_cfg(cfg.clone());

    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = p.build_request_body(&req, true);
    assert_eq!(
        body["reasoning"]["summary"], "auto",
        "show/persist 都为 false 时仍应请求 summary: {}",
        body
    );
}

#[test]
fn responses_build_request_body_continuity_enabled_requests_encrypted_content() {
    let cfg = LlmConfig {
        reasoning_continuity: crate::infra::config::ReasoningContinuityConfig { enabled: true },
        ..LlmConfig::default()
    };
    let p = provider_from_cfg(cfg.clone());

    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = p.build_request_body(&req, true);
    assert_eq!(body["store"], false);
    assert_eq!(body["include"][0], "reasoning.encrypted_content");
}

#[test]
fn openai_responses_roundtrip_replays_reasoning_items_and_promotes_ephemeral_tail() {
    let cfg = LlmConfig {
        reasoning_continuity: crate::infra::config::ReasoningContinuityConfig { enabled: true },
        ..LlmConfig::default()
    };
    let p = provider_from_cfg(cfg.clone());
    let route_profile = p.replay_profile_for_model("gpt-5");

    let assistant = ChatMessage::assistant("prior answer").with_reasoning_state(
        Some("safe summary".to_string()),
        Some(crate::core::llm::ReasoningContinuation {
            source_provider: route_profile.provider.clone(),
            source_api: "responses".to_string(),
            source_model: "gpt-5".to_string(),
            format: crate::core::llm::ReasoningFormat::OpenaiResponsesReasoningItems,
            opaque_payload: json!([{
                "type": "reasoning",
                "encrypted_content": "enc_123"
            }]),
            fallback_text: Some("safe summary".to_string()),
            provider_refs: Some(crate::core::llm::ProviderRefs {
                openai_response_id: None,
                replay_profile_id: Some(route_profile.profile_id.clone()),
            }),
        }),
        Some(crate::core::llm::ContinuityMetadata {
            had_tool_call: false,
            replay_requirement: crate::core::llm::ReplayRequirement::SameProfileOptional,
        }),
    );
    let mut tail = ChatMessage::user("runtime-only workspace state");
    tail.kind = MessageKind::EphemeralTail;
    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi"), assistant, tail],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = p.build_request_body(&req, true);
    assert_eq!(body["input"][1]["type"], "reasoning");
    assert_eq!(body["input"][1]["encrypted_content"], "enc_123");
    assert!(
        body["input"]
            .as_array()
            .expect("Responses input must be an array")
            .iter()
            .all(|item| !item.to_string().contains("runtime-only workspace state")),
        "the runtime tail must not become a disappearing input item: {}",
        body["input"]
    );
    assert_eq!(body["instructions"], "runtime-only workspace state");
}

#[test]
fn responses_build_request_body_previous_response_id_switches_to_store_true() {
    let cfg = LlmConfig {
        reasoning_continuity: crate::infra::config::ReasoningContinuityConfig { enabled: true },
        openai_responses: crate::infra::config::OpenAiResponsesConfig {
            use_previous_response_id: true,
        },
        ..LlmConfig::default()
    };
    let p = provider_from_cfg(cfg.clone());
    let route_profile = p.replay_profile_for_model("gpt-5");

    let assistant = ChatMessage::assistant("prior answer").with_reasoning_state(
        Some("safe summary".to_string()),
        Some(crate::core::llm::ReasoningContinuation {
            source_provider: route_profile.provider.clone(),
            source_api: "responses".to_string(),
            source_model: "gpt-5".to_string(),
            format: crate::core::llm::ReasoningFormat::OpenaiResponsesReasoningItems,
            opaque_payload: json!([{
                "type": "reasoning",
                "encrypted_content": "enc_123"
            }]),
            fallback_text: Some("safe summary".to_string()),
            provider_refs: Some(crate::core::llm::ProviderRefs {
                openai_response_id: Some("resp_123".to_string()),
                replay_profile_id: Some(route_profile.profile_id.clone()),
            }),
        }),
        Some(crate::core::llm::ContinuityMetadata {
            had_tool_call: false,
            replay_requirement: crate::core::llm::ReplayRequirement::SameProfileOptional,
        }),
    );
    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi"), assistant],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = p.build_request_body(&req, true);
    assert_eq!(body["store"], true);
    assert_eq!(body["previous_response_id"], "resp_123");
    assert!(
        body.get("include").is_none(),
        "previous_response_id 分支不应再请求 encrypted_content"
    );
    let input = body["input"].as_array().expect("input array");
    assert!(
        input
            .iter()
            .all(|item| item.get("type") != Some(&json!("reasoning"))),
        "previous_response_id 分支不应显式 replay reasoning items"
    );
}

#[test]
fn responses_build_request_body_previous_response_id_sends_only_new_items_after_anchor() {
    let cfg = LlmConfig {
        reasoning_continuity: crate::infra::config::ReasoningContinuityConfig { enabled: true },
        openai_responses: crate::infra::config::OpenAiResponsesConfig {
            use_previous_response_id: true,
        },
        ..LlmConfig::default()
    };
    let provider = provider_from_cfg(cfg);
    let route_profile = provider.replay_profile_for_model("gpt-5");
    let previous_assistant = ChatMessage::assistant_with_tool_calls(
        Some("calling read"),
        vec![json!({
            "id": "call_1",
            "type": "function",
            "function": {"name": "read", "arguments": "{\"path\":\"old.txt\"}"}
        })],
    )
    .with_reasoning_state(
        Some("safe summary".to_string()),
        Some(crate::core::llm::ReasoningContinuation {
            source_provider: route_profile.provider.clone(),
            source_api: "responses".to_string(),
            source_model: "gpt-5".to_string(),
            format: crate::core::llm::ReasoningFormat::OpenaiResponsesReasoningItems,
            opaque_payload: json!([{
                "type": "reasoning",
                "encrypted_content": "enc_123"
            }]),
            fallback_text: Some("safe summary".to_string()),
            provider_refs: Some(crate::core::llm::ProviderRefs {
                openai_response_id: Some("resp_123".to_string()),
                replay_profile_id: Some(route_profile.profile_id),
            }),
        }),
        Some(crate::core::llm::ContinuityMetadata {
            had_tool_call: true,
            replay_requirement: crate::core::llm::ReplayRequirement::SameProfileOptional,
        }),
    );
    let mut tail = ChatMessage::user("runtime-only tail");
    tail.kind = MessageKind::EphemeralTail;
    let req = ChatRequest {
        messages: vec![
            ChatMessage::system("stable instructions"),
            ChatMessage::user("old user input"),
            previous_assistant,
            ChatMessage::tool("call_1", "new tool output"),
            ChatMessage::user("new user input"),
            tail,
        ],
        model: "gpt-5".into(),
        stream: Some(true),
        ..Default::default()
    };

    let body = provider.build_request_body(&req, true);

    assert_eq!(body["store"], true);
    assert_eq!(body["previous_response_id"], "resp_123");
    assert_eq!(
        body["instructions"],
        "stable instructions\n\nruntime-only tail"
    );
    let input = body["input"].as_array().expect("input array");
    assert_eq!(input.len(), 2, "only anchor-successor items are new input");
    assert_eq!(input[0]["type"], "function_call_output");
    assert_eq!(input[0]["call_id"], "call_1");
    assert_eq!(input[0]["output"], "new tool output");
    assert_eq!(input[1]["role"], "user");
    assert_eq!(input[1]["content"][0]["text"], "new user input");
    assert!(
        input
            .iter()
            .all(|item| !item.to_string().contains("runtime-only tail")),
        "the runtime tail belongs in instructions, not a moving input suffix: {input:?}"
    );
    assert!(
        !body.to_string().contains("old user input"),
        "previous_response_id must restore the old history instead of resending it: {body}"
    );
    assert!(
        !body.to_string().contains("calling read"),
        "the anchored assistant response must not be duplicated in input: {body}"
    );
}

#[test]
fn responses_build_request_body_without_hint_falls_back_to_explicit_replay() {
    let cfg = LlmConfig {
        reasoning_continuity: crate::infra::config::ReasoningContinuityConfig { enabled: true },
        openai_responses: crate::infra::config::OpenAiResponsesConfig {
            use_previous_response_id: true,
        },
        ..LlmConfig::default()
    };
    let p = provider_from_cfg(cfg.clone());
    let route_profile = p.replay_profile_for_model("gpt-5");

    let assistant = ChatMessage::assistant("prior answer").with_reasoning_state(
        Some("safe summary".to_string()),
        Some(crate::core::llm::ReasoningContinuation {
            source_provider: route_profile.provider.clone(),
            source_api: "responses".to_string(),
            source_model: "gpt-5".to_string(),
            format: crate::core::llm::ReasoningFormat::OpenaiResponsesReasoningItems,
            opaque_payload: json!([{
                "type": "reasoning",
                "encrypted_content": "enc_123"
            }]),
            fallback_text: Some("safe summary".to_string()),
            provider_refs: Some(crate::core::llm::ProviderRefs {
                openai_response_id: Some("resp_123".to_string()),
                replay_profile_id: Some(route_profile.profile_id.clone()),
            }),
        }),
        Some(crate::core::llm::ContinuityMetadata {
            had_tool_call: false,
            replay_requirement: crate::core::llm::ReplayRequirement::SameProfileOptional,
        }),
    );
    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi"), assistant],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = p.build_request_body_with_hint(&req, true, false);
    assert_eq!(body["store"], false);
    assert_eq!(body["include"][0], "reasoning.encrypted_content");
    assert!(body.get("previous_response_id").is_none());
    assert_eq!(body["input"][1]["type"], "reasoning");
}

#[test]
fn responses_build_request_body_deepseek_history_with_dangling_user_tail_never_uses_previous_response_id(
) {
    let cfg = LlmConfig {
        reasoning_continuity: crate::infra::config::ReasoningContinuityConfig { enabled: true },
        openai_responses: crate::infra::config::OpenAiResponsesConfig {
            use_previous_response_id: true,
        },
        ..LlmConfig::default()
    };
    let p = provider_from_cfg(cfg.clone());
    let deepseek_tool_turn = ChatMessage::assistant_with_tool_calls(
        Some("calling tool"),
        vec![json!({
            "id": "call_1",
            "type": "function",
            "function": {"name": "read", "arguments": "{\"path\":\"a.txt\"}"}
        })],
    )
    .with_reasoning_state(
        Some("tool summary".to_string()),
        Some(crate::core::llm::ReasoningContinuation {
            source_provider: "deepseek".to_string(),
            source_api: "chat_completions".to_string(),
            source_model: "deepseek-v4-pro".to_string(),
            format: crate::core::llm::ReasoningFormat::DeepseekReasoningContent,
            opaque_payload: json!({"reasoning_content":"internal"}),
            fallback_text: Some("tool summary".to_string()),
            provider_refs: None,
        }),
        Some(crate::core::llm::ContinuityMetadata {
            had_tool_call: true,
            replay_requirement: crate::core::llm::ReplayRequirement::SameProfileRequired,
        }),
    );
    let deepseek_final = ChatMessage::assistant("here are the links").with_reasoning_state(
        Some("safe summary".to_string()),
        Some(crate::core::llm::ReasoningContinuation {
            source_provider: "deepseek".to_string(),
            source_api: "chat_completions".to_string(),
            source_model: "deepseek-v4-flash".to_string(),
            format: crate::core::llm::ReasoningFormat::DeepseekReasoningContent,
            opaque_payload: json!({"reasoning_content":"internal"}),
            fallback_text: Some("safe summary".to_string()),
            provider_refs: None,
        }),
        Some(crate::core::llm::ContinuityMetadata {
            had_tool_call: false,
            replay_requirement: crate::core::llm::ReplayRequirement::SameProfileOptional,
        }),
    );
    let req = ChatRequest {
        messages: vec![
            ChatMessage::user("first prompt"),
            deepseek_tool_turn,
            ChatMessage::tool("call_1", "file content"),
            deepseek_final,
            ChatMessage::user("retry 1"),
            ChatMessage::user("retry 2"),
            ChatMessage::user("retry 3"),
            ChatMessage::user("retry 4"),
        ],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = p.build_request_body(&req, true);
    assert!(
        body.get("previous_response_id").is_none(),
        "chat-completions history + dangling user tail must not invent a responses continuation hint"
    );
    let input = body["input"].as_array().expect("input array");
    assert!(
        input.iter().any(|item| item["type"] == "function_call"),
        "tool-call history should still translate into responses input items"
    );
    assert!(
        input
            .iter()
            .any(|item| item["type"] == "function_call_output"),
        "tool-result history should still translate into responses input items"
    );
    let trailing_user_count = input
        .iter()
        .rev()
        .take_while(|item| item.get("role").and_then(serde_json::Value::as_str) == Some("user"))
        .count();
    assert_eq!(trailing_user_count, 4);
}

#[test]
fn responses_build_request_body_skips_previous_response_id_across_routed_relays() {
    let cfg = LlmConfig {
        reasoning_continuity: crate::infra::config::ReasoningContinuityConfig { enabled: true },
        openai_responses: crate::infra::config::OpenAiResponsesConfig {
            use_previous_response_id: true,
        },
        ..LlmConfig::default()
    };
    let mut source_entry = responses_entry();
    source_entry.provider = "relay-a".to_string();
    source_entry.base_url = Some("https://relay-a.example/v1".to_string());
    let source_provider = provider_from_entry(source_entry, cfg.clone());
    let source_profile = source_provider.replay_profile_for_model("gpt-5");

    let mut target_entry = responses_entry();
    target_entry.provider = "relay-b".to_string();
    target_entry.base_url = Some("https://relay-b.example/v1".to_string());
    let target_provider = provider_from_entry(target_entry, cfg.clone());

    let assistant = ChatMessage::assistant("prior answer").with_reasoning_state(
        Some("safe summary".to_string()),
        Some(crate::core::llm::ReasoningContinuation {
            source_provider: "relay-a".to_string(),
            source_api: "responses".to_string(),
            source_model: "gpt-5".to_string(),
            format: crate::core::llm::ReasoningFormat::OpenaiResponsesReasoningItems,
            opaque_payload: json!([{
                "type": "reasoning",
                "encrypted_content": "enc_123"
            }]),
            fallback_text: Some("safe summary".to_string()),
            provider_refs: Some(crate::core::llm::ProviderRefs {
                openai_response_id: Some("resp_123".to_string()),
                replay_profile_id: Some(source_profile.profile_id.clone()),
            }),
        }),
        Some(crate::core::llm::ContinuityMetadata {
            had_tool_call: false,
            replay_requirement: crate::core::llm::ReplayRequirement::SameProfileOptional,
        }),
    );
    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi"), assistant],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = target_provider.build_request_body(&req, true);
    assert!(body.get("previous_response_id").is_none());
    assert_eq!(body["input"][1]["content"][0]["text"], "prior answer");
    assert!(
        !body.to_string().contains("[reasoning continuity]"),
        "cross-relay replay must drop opaque continuity rather than turn it into dialogue text"
    );
}

#[test]
fn responses_build_request_body_does_not_fall_back_to_older_same_route_response_id() {
    let cfg = LlmConfig {
        reasoning_continuity: crate::infra::config::ReasoningContinuityConfig { enabled: true },
        openai_responses: crate::infra::config::OpenAiResponsesConfig {
            use_previous_response_id: true,
        },
        ..LlmConfig::default()
    };
    let provider = provider_from_cfg(cfg.clone());
    let target_profile = provider.replay_profile_for_model("gpt-5");
    let latest_cross_route = crate::core::llm::ProviderCompatProfile::openai_responses_routed(
        "gpt-5",
        "relay-b",
        "https://relay-b.example/v1",
        "cred-b",
    );
    let older_same_route = ChatMessage::assistant("older same route").with_reasoning_state(
        Some("older summary".to_string()),
        Some(crate::core::llm::ReasoningContinuation {
            source_provider: target_profile.provider.clone(),
            source_api: "responses".to_string(),
            source_model: "gpt-5".to_string(),
            format: crate::core::llm::ReasoningFormat::OpenaiResponsesReasoningItems,
            opaque_payload: json!([{
                "type": "reasoning",
                "encrypted_content": "enc_old"
            }]),
            fallback_text: Some("older summary".to_string()),
            provider_refs: Some(crate::core::llm::ProviderRefs {
                openai_response_id: Some("resp_old".to_string()),
                replay_profile_id: Some(target_profile.profile_id.clone()),
            }),
        }),
        Some(crate::core::llm::ContinuityMetadata {
            had_tool_call: false,
            replay_requirement: crate::core::llm::ReplayRequirement::SameProfileOptional,
        }),
    );
    let latest_cross_route = ChatMessage::assistant("latest cross route").with_reasoning_state(
        Some("latest summary".to_string()),
        Some(crate::core::llm::ReasoningContinuation {
            source_provider: "relay-b".to_string(),
            source_api: "responses".to_string(),
            source_model: "gpt-5".to_string(),
            format: crate::core::llm::ReasoningFormat::OpenaiResponsesReasoningItems,
            opaque_payload: json!([{
                "type": "reasoning",
                "encrypted_content": "enc_new"
            }]),
            fallback_text: Some("latest summary".to_string()),
            provider_refs: Some(crate::core::llm::ProviderRefs {
                openai_response_id: Some("resp_new".to_string()),
                replay_profile_id: Some(latest_cross_route.profile_id.clone()),
            }),
        }),
        Some(crate::core::llm::ContinuityMetadata {
            had_tool_call: false,
            replay_requirement: crate::core::llm::ReplayRequirement::SameProfileOptional,
        }),
    );
    let req = ChatRequest {
        messages: vec![
            ChatMessage::user("old user"),
            older_same_route,
            ChatMessage::user("switch route"),
            latest_cross_route,
        ],
        model: "gpt-5".into(),
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };
    let body = provider.build_request_body(&req, true);
    assert!(
        body.get("previous_response_id").is_none(),
        "latest assistant is cross-route, so the provider must not revive an older same-route response_id"
    );
}

#[test]
fn previous_response_id_error_detection_matches_api_error_body() {
    let err = llm_http_status_error(
        "openai-responses",
        400,
        r#"{"error":{"message":"invalid previous_response_id"}}"#,
    );
    assert!(is_previous_response_id_error(&err));
    assert!(request_uses_previous_response_id(&json!({
        "previous_response_id": "resp_123"
    })));
}

#[test]
fn responses_chunk_reasoning_delta_emits_thinking() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    // 旧命名：response.reasoning.delta
    let v1 = json!({"type": "response.reasoning.delta", "delta": "step a"});
    let e1 = responses_chunk_to_events(&v1, &mut tracks);
    assert_eq!(e1.len(), 1);
    assert!(
        matches!(
            &e1[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Raw,
                signature: None
            } if delta == "step a"
        ),
        "got {:?}",
        e1[0]
    );

    // 主流命名：response.reasoning_text.delta
    let v2 = json!({"type": "response.reasoning_text.delta", "delta": "step b"});
    let e2 = responses_chunk_to_events(&v2, &mut tracks);
    assert!(
        matches!(
            &e2[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Raw,
                ..
            } if delta == "step b"
        ),
        "got {:?}",
        e2[0]
    );

    // Summary 流：response.reasoning_summary_text.delta
    let v3 = json!({"type": "response.reasoning_summary_text.delta", "delta": "outline"});
    let e3 = responses_chunk_to_events(&v3, &mut tracks);
    assert!(
        matches!(
            &e3[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Summary,
                ..
            } if delta == "outline"
        ),
        "got {:?}",
        e3[0]
    );

    // 兼容形态：response.reasoning_summary.delta（summary 数组）
    let v4 = json!({
        "type": "response.reasoning_summary.delta",
        "summary": [{"type": "summary_text", "text": "plan first"}]
    });
    let e4 = responses_chunk_to_events(&v4, &mut tracks);
    assert!(
        matches!(
            &e4[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Summary,
                ..
            } if delta == "plan first"
        ),
        "got {:?}",
        e4[0]
    );

    // 空格敏感：前导空格必须保留，避免词边界丢失。
    let v5 = json!({"type": "response.reasoning_text.delta", "delta": " step c"});
    let e5 = responses_chunk_to_events(&v5, &mut tracks);
    assert!(
        matches!(
            &e5[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Raw,
                ..
            } if delta == " step c"
        ),
        "got {:?}",
        e5[0]
    );

    // 仅空格分片也应透传（用于跨帧拼词）。
    let v6 = json!({"type": "response.reasoning_text.delta", "delta": " "});
    let e6 = responses_chunk_to_events(&v6, &mut tracks);
    assert!(
        matches!(
            &e6[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Raw,
                ..
            } if delta == " "
        ),
        "got {:?}",
        e6[0]
    );

    // 部分网关仅在 summary_part.done 给出文本。
    let v7 = json!({
        "type": "response.reasoning_summary_part.done",
        "part": {"type": "summary_text", "text": "final summary"}
    });
    let e7 = responses_chunk_to_events(&v7, &mut tracks);
    assert!(
        matches!(
            &e7[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Summary,
                ..
            } if delta == "final summary"
        ),
        "got {:?}",
        e7[0]
    );

    // 兼容 output_item.done 中的 reasoning item（无 delta 事件时兜底）。
    let v8 = json!({
        "type": "response.output_item.done",
        "item": {
            "type": "reasoning",
            "summary": [{"type": "summary_text", "text": "from output item"}]
        }
    });
    let e8 = responses_chunk_to_events(&v8, &mut tracks);
    assert!(
        matches!(
            &e8[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Summary,
                ..
            } if delta == "from output item"
        ),
        "got {:?}",
        e8[0]
    );
}

#[test]
fn responses_chunk_reasoning_delta_preserves_word_boundaries_between_frames() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let v1 = json!({"type": "response.reasoning_text.delta", "delta": "hello "});
    let v2 = json!({"type": "response.reasoning_text.delta", "delta": "world"});
    let e1 = responses_chunk_to_events(&v1, &mut tracks);
    let e2 = responses_chunk_to_events(&v2, &mut tracks);
    let joined = [e1, e2]
        .into_iter()
        .flatten()
        .filter_map(|ev| match ev {
            StreamEvent::Thinking { delta, .. } => Some(delta),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("");
    assert_eq!(joined, "hello world");
}

#[test]
fn responses_chunk_reasoning_done_emits_only_missing_suffix() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let mut reasoning = ReasoningState::default();
    let v1 = json!({
        "type": "response.reasoning_summary_text.delta",
        "item_id": "rs1",
        "summary_index": 0,
        "delta": "hello"
    });
    let v2 = json!({
        "type": "response.reasoning_summary_text.done",
        "item_id": "rs1",
        "summary_index": 0,
        "text": "hello world"
    });
    let joined = [v1, v2]
        .into_iter()
        .flat_map(|v| {
            let profile = test_profile();
            responses_chunk_to_events_with_state(&v, &mut tracks, &mut reasoning, &profile, true)
        })
        .filter_map(|ev| match ev {
            StreamEvent::Thinking { delta, .. } => Some(delta),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(joined, vec!["hello".to_string(), " world".to_string()]);
}

#[test]
fn responses_chunk_reasoning_mixed_events_are_deduped() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let mut reasoning = ReasoningState::default();
    let events = [
        json!({
            "type": "response.reasoning_summary_text.delta",
            "item_id": "sum-1",
            "summary_index": 0,
            "delta": "plan first"
        }),
        json!({
            "type": "response.reasoning_summary_text.done",
            "item_id": "sum-1",
            "summary_index": 0,
            "text": "plan first"
        }),
        json!({
            "type": "response.reasoning_summary_part.done",
            "item_id": "sum-1",
            "summary_index": 0,
            "part": {"type": "summary_text", "text": "plan first"}
        }),
        json!({
            "type": "response.output_item.done",
            "item": {
                "id": "sum-1",
                "type": "reasoning",
                "summary": [{"type": "summary_text", "text": "plan first"}]
            }
        }),
        json!({
            "type": "response.reasoning_text.delta",
            "item_id": "raw-1",
            "content_index": 0,
            "delta": "raw step"
        }),
        json!({
            "type": "response.reasoning_text.done",
            "item_id": "raw-1",
            "content_index": 0,
            "text": "raw step"
        }),
        json!({
            "type": "response.output_item.done",
            "item": {
                "id": "raw-1",
                "type": "reasoning",
                "content": [{"type": "reasoning_text", "text": "raw step"}]
            }
        }),
    ];
    let observed = events
        .into_iter()
        .flat_map(|v| {
            let profile = test_profile();
            responses_chunk_to_events_with_state(&v, &mut tracks, &mut reasoning, &profile, true)
        })
        .filter_map(|ev| match ev {
            StreamEvent::Thinking { delta, source, .. } => Some((source, delta)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        observed,
        vec![
            (ThinkingSource::Summary, "plan first".to_string()),
            (ThinkingSource::Raw, "raw step".to_string()),
        ]
    );
}

#[test]
fn responses_chunk_reasoning_done_is_silent() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let v = json!({"type": "response.reasoning_text.done"});
    let e = responses_chunk_to_events(&v, &mut tracks);
    assert!(e.is_empty(), "reasoning *.done 不应额外发事件: {:?}", e);

    let v2 = json!({"type": "response.reasoning_summary.done"});
    let e2 = responses_chunk_to_events(&v2, &mut tracks);
    assert!(
        e2.is_empty(),
        "reasoning summary *.done 不应额外发事件: {:?}",
        e2
    );
}

#[test]
fn responses_chunk_reasoning_empty_delta_is_skipped() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let v = json!({"type": "response.reasoning_text.delta", "delta": ""});
    let e = responses_chunk_to_events(&v, &mut tracks);
    assert!(
        e.is_empty(),
        "空 reasoning delta 不应触发 Thinking: {:?}",
        e
    );
}

#[test]
fn responses_chunk_unknown_event_is_silent_not_panic() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let v = json!({"type": "response.something.never.heard.of"});
    let e = responses_chunk_to_events(&v, &mut tracks);
    assert!(e.is_empty(), "未知事件应静默忽略: {:?}", e);
}

#[test]
fn responses_chunk_output_item_done_non_reasoning_is_silent() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let v = json!({
        "type": "response.output_item.done",
        "item": {
            "type": "message",
            "content": [{"type": "output_text", "text": "final text"}]
        }
    });
    let e = responses_chunk_to_events(&v, &mut tracks);
    assert!(
        e.is_empty(),
        "非 reasoning output_item.done 不应映射 Thinking: {:?}",
        e
    );
}

#[test]
fn responses_chunk_output_item_done_function_call_appends_missing_suffix() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let init = json!({
        "type": "response.output_item.added",
        "item": {
            "type": "function_call",
            "id": "fc_1",
            "call_id": "call_1",
            "name": "echo",
            "arguments": "{\"q\":"
        }
    });
    responses_chunk_to_events(&init, &mut tracks);
    let done = json!({
        "type": "response.output_item.done",
        "item": {
            "type": "function_call",
            "id": "fc_1",
            "call_id": "call_1",
            "name": "echo",
            "arguments": "{\"q\":\"x\"}"
        }
    });
    let events = responses_chunk_to_events(&done, &mut tracks);
    assert_eq!(events.len(), 1);
    assert!(matches!(
        &events[0],
        StreamEvent::ToolCallDelta {
            index,
            id: None,
            name: None,
            arguments_delta: Some(delta)
        } if *index == 0 && delta == "\"x\"}"
    ));
}

#[test]
fn responses_chunk_failed_event_emits_structured_error_and_finish_reason() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let value = json!({
        "type": "response.failed",
        "response": {"status": "failed", "error": {"code": "server_error", "message": "boom"}}
    });
    let events = responses_chunk_to_events(&value, &mut tracks);
    assert_eq!(events.len(), 2);
    assert!(matches!(
        &events[0],
        StreamEvent::LlmError {
            reason,
            message,
            code: Some(code)
        } if reason == "error:server_error" && message == "boom" && code == "server_error"
    ));
    assert!(
        matches!(&events[1], StreamEvent::FinishReason { reason } if reason == "error:server_error"),
        "unexpected {:?}",
        events
    );
}

#[test]
fn responses_chunk_incomplete_content_filter_emits_structured_error_and_finish_reason() {
    let mut tracks: Vec<ToolCallTrack> = Vec::new();
    let value = json!({
        "type": "response.incomplete",
        "response": {
            "status": "incomplete",
            "incomplete_details": {"reason": "content_filter"}
        }
    });
    let events = responses_chunk_to_events(&value, &mut tracks);
    assert_eq!(events.len(), 2);
    assert!(matches!(
        &events[0],
        StreamEvent::LlmError {
            reason,
            message,
            code: None
        } if reason == "error" && message == "content_filter"
    ));
    assert!(matches!(
        &events[1],
        StreamEvent::FinishReason { reason } if reason == "error"
    ));
}

#[tokio::test]
async fn responses_stream_parses_sse_chunks() {
    use tokio_stream::StreamExt;

    let chunks: Vec<Result<Bytes, AppError>> = vec![
        Ok(Bytes::from(
            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"item_id\":\"m1\",\"content_index\":0,\"delta\":\"Hello\"}\n\n",
        )),
        Ok(Bytes::from(
            "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"m1\",\"content_index\":0,\"delta\":\" world\"}\n\n",
        )),
        Ok(Bytes::from(
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":1,\"output_tokens\":2,\"total_tokens\":3}}}\n\n",
        )),
    ];
    let stream = tokio_stream::iter(chunks);
    let mut s = new_responses_stream(stream, false);
    let mut events = Vec::new();
    while let Some(item) = s.next().await {
        events.push(item.expect("ok"));
    }
    assert_eq!(events.len(), 4);
    assert!(
        matches!(&events[0], StreamEvent::ContentDelta { delta } if delta == "Hello"),
        "{:?}",
        events[0]
    );
    assert!(
        matches!(&events[1], StreamEvent::ContentDelta { delta } if delta == " world"),
        "{:?}",
        events[1]
    );
    assert!(
        matches!(&events[2], StreamEvent::FinishReason { reason } if reason == "stop"),
        "{:?}",
        events[2]
    );
    assert!(
        matches!(&events[3], StreamEvent::Usage { .. }),
        "{:?}",
        events[3]
    );
}

#[tokio::test]
async fn responses_stream_completed_with_text_and_reasoning_dominance_stays_stop_without_notice() {
    let response_text = "继续执行。";
    use tokio_stream::StreamExt;

    // Proxies may omit response.output[] from the terminal event even after emitting
    // text deltas. Terminal metadata must still faithfully preserve `completed`.
    let chunks: Vec<Result<Bytes, AppError>> = vec![
        Ok(Bytes::from(format!("data: {}\n\n", serde_json::json!({
            "type": "response.output_text.delta", "item_id": "m1", "content_index": 0, "delta": response_text,
        })))),
        Ok(Bytes::from(
            "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":182514,\"output_tokens\":245,\"total_tokens\":182759,\"output_tokens_details\":{\"reasoning_tokens\":236}}}}\n\n",
        )),
    ];
    let mut stream = new_responses_stream(tokio_stream::iter(chunks), false);
    let mut events = Vec::new();
    while let Some(item) = stream.next().await {
        events.push(item.expect("stream event"));
    }

    assert!(events.iter().any(
        |event| matches!(event, StreamEvent::ContentDelta { delta } if delta == response_text)
    ));
    assert!(events
        .iter()
        .any(|event| matches!(event, StreamEvent::FinishReason { reason } if reason == "stop")));
    assert!(events
        .iter()
        .all(|event| !matches!(event, StreamEvent::LlmNotice { .. })));
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::Usage {
            reasoning_tokens: Some(236),
            text_tokens: Some(9),
            ..
        }
    )));
}

#[tokio::test]
async fn responses_stream_parses_ndjson_fallback() {
    use tokio_stream::StreamExt;

    let chunks: Vec<Result<Bytes, AppError>> = vec![
        Ok(Bytes::from(
            "{\"type\":\"response.output_text.delta\",\"item_id\":\"m1\",\"content_index\":0,\"delta\":\"a\"}\n",
        )),
        Ok(Bytes::from(
            "{\"type\":\"response.output_text.delta\",\"item_id\":\"m1\",\"content_index\":0,\"delta\":\"b\"}\n",
        )),
        Ok(Bytes::from(
            "{\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":1,\"output_tokens\":2}}}\n",
        )),
    ];
    let stream = tokio_stream::iter(chunks);
    let mut s = new_responses_stream(stream, true);
    let mut events = Vec::new();
    while let Some(item) = s.next().await {
        events.push(item.expect("ok"));
    }
    assert!(events.len() >= 3);
    assert!(
        matches!(&events[0], StreamEvent::ContentDelta { delta } if delta == "a"),
        "{:?}",
        events[0]
    );
    assert!(
        matches!(&events[1], StreamEvent::ContentDelta { delta } if delta == "b"),
        "{:?}",
        events[1]
    );
    assert!(
        matches!(&events[2], StreamEvent::FinishReason { .. }),
        "{:?}",
        events[2]
    );
}

#[tokio::test]
async fn responses_stream_eof_mid_frame_is_interrupted() {
    use tokio_stream::StreamExt;

    let delta = r#"{"type":"response.output_text.delta","delta":"partial"}"#;
    let half_json = r#"{"type":"response.completed","response":{"id":"r"#;
    for (ndjson, utf8_cut) in [(false, false), (true, false), (false, true), (true, true)] {
        let first = if ndjson {
            format!("{delta}\n")
        } else {
            responses_sse_body(&[delta])
        };
        let mut tail = if ndjson {
            half_json.as_bytes().to_vec()
        } else {
            format!("data: {half_json}").into_bytes()
        };
        if utf8_cut {
            tail.extend_from_slice(&"中".as_bytes()[..2]);
        }
        let discarded_bytes = tail.len();
        let source = tokio_stream::iter(vec![Ok(Bytes::from(first)), Ok(Bytes::from(tail))]);
        let mut stream = new_responses_stream(source, ndjson);
        assert!(matches!(
            stream.next().await.expect("delta").expect("valid delta"),
            StreamEvent::ContentDelta { delta } if delta == "partial"
        ));
        let error = stream
            .next()
            .await
            .expect("interruption")
            .expect_err("truncated frame");
        assert_eq!(
            classify_llm_failure(&error).kind,
            LlmFailureKind::StreamInterrupted
        );
        assert_eq!(llm_stage(&error), Some(LlmErrorStage::BodyRead));
        let summary = llm_summary(&error).expect("interruption summary");
        assert!(
            summary.contains(&crate::infra::i18n::tr_in(
                crate::infra::i18n::Locale::En,
                "llm.responsesClosed",
                &[("bytes", &discarded_bytes.to_string())]
            )),
            "{summary}"
        );
        assert!(!summary.contains("raw="), "{summary}");
        assert!(stream.next().await.is_none());
        assert!(stream.next().await.is_none());
    }
}

#[tokio::test]
async fn responses_stream_eof_between_frames_is_interrupted() {
    use tokio_stream::StreamExt;

    let delta = r#"{"type":"response.output_text.delta","delta":"partial"}"#;
    let tool = r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"read","arguments":"{\"path\":\"fixture.txt\"}"}}"#;
    let cases = [
        (responses_sse_body(&[delta, tool]), true),
        (
            format!("event: response.output_text.delta\ndata: {delta}"),
            false,
        ),
        (
            format!("{}data: [DONE]\n\n", responses_sse_body(&[delta])),
            false,
        ),
    ];
    for (body, has_tool) in cases {
        let mut stream =
            new_responses_stream(tokio_stream::iter(vec![Ok(Bytes::from(body))]), false);
        assert!(matches!(
            stream.next().await.expect("delta").expect("valid delta"),
            StreamEvent::ContentDelta { delta } if delta == "partial"
        ));
        if has_tool {
            assert!(matches!(
                stream.next().await.expect("tool delta").expect("valid tool"),
                StreamEvent::ToolCallDelta { name: Some(name), arguments_delta: Some(_), .. }
                    if name == "read"
            ));
        }
        let error = stream
            .next()
            .await
            .expect("interruption")
            .expect_err("missing terminal");
        assert_eq!(
            classify_llm_failure(&error).kind,
            LlmFailureKind::StreamInterrupted
        );
        assert_eq!(llm_stage(&error), Some(LlmErrorStage::BodyRead));
        let summary = llm_summary(&error).expect("summary");
        assert!(
            summary.contains("stream closed before response.completed"),
            "{summary}"
        );
        assert!(
            summary.contains(&crate::infra::i18n::tr_in(
                crate::infra::i18n::Locale::En,
                "llm.responsesClosed",
                &[("bytes", "0")]
            )),
            "{summary}"
        );
        assert!(stream.next().await.is_none());
        assert!(stream.next().await.is_none());
    }
}

#[tokio::test]
async fn responses_stream_terminal_then_eof_ends_cleanly() {
    use tokio_stream::StreamExt;

    for kind in [
        "response.completed",
        "response.done",
        "response.incomplete",
        "response.failed",
        "error",
    ] {
        let mut terminal = if kind == "error" {
            json!({"type":kind, "error":{"code":"server_error","message":"boom"}})
        } else {
            json!({
                "type": kind,
                "response": {
                    "usage":{"input_tokens":1,"output_tokens":2,"total_tokens":3}
                }
            })
        };
        if kind == "response.incomplete" {
            terminal["response"]["incomplete_details"] = json!({"reason":"max_output_tokens"});
        } else if kind == "response.failed" {
            terminal["response"]["error"] = json!({"code":"server_error","message":"boom"});
        }
        let raw = terminal.to_string();
        let expected = responses_chunk_to_events(&terminal, &mut Vec::new());
        for (ndjson, tail_variant) in [(false, 0), (true, 0), (false, 1), (true, 1), (false, 2)] {
            // 0: 完整终止帧；1: 合法 JSON 缺分隔符；2: 终止后垃圾半帧。
            let body = if ndjson {
                format!("{raw}{}", if tail_variant == 1 { "" } else { "\n" })
            } else if tail_variant == 1 {
                format!("event: {kind}\ndata: {raw}")
            } else {
                format!(
                    "{}{}",
                    responses_sse_body(&[&raw]),
                    if tail_variant == 2 {
                        "data: {garbage"
                    } else {
                        ""
                    }
                )
            };
            let mut stream =
                new_responses_stream(tokio_stream::iter(vec![Ok(Bytes::from(body))]), ndjson);
            // 固定读预期数量，再检查 None，避免错误实现无限 collect。
            for event in &expected {
                let actual = stream
                    .next()
                    .await
                    .expect("terminal event")
                    .expect("no EOF error");
                assert_eq!(
                    serde_json::to_value(&actual).expect("serialize actual event"),
                    serde_json::to_value(event).expect("serialize expected event"),
                    "{kind}"
                );
            }
            assert!(
                stream.next().await.is_none(),
                "{kind}: no extra events or errors"
            );
            assert!(stream.next().await.is_none(), "{kind}: stable EOF");
        }
        assert_eq!(
            expected
                .iter()
                .filter(|e| matches!(e, StreamEvent::FinishReason { .. }))
                .count(),
            1
        );
        if kind == "response.failed" || kind == "error" {
            assert!(expected.iter().any(|e| matches!(e,
                StreamEvent::LlmError { code: Some(code), message, .. }
                    if code == "server_error" && message == "boom"
            )));
        }
        if kind == "response.incomplete" {
            assert!(expected
                .iter()
                .any(|e| matches!(e, StreamEvent::LlmNotice { .. })));
        }
        assert_eq!(
            expected
                .iter()
                .filter(|e| matches!(e, StreamEvent::Usage { .. }))
                .count(),
            usize::from(kind != "error")
        );
    }
}

#[tokio::test]
async fn responses_stream_early_close_does_not_fabricate_finish_reason() {
    use tokio_stream::StreamExt;

    let chunks: Vec<Result<Bytes, AppError>> = vec![Ok(Bytes::from(
        "{\"type\":\"response.output_text.delta\",\"item_id\":\"m1\",\"content_index\":0,\"delta\":\"partial\"}\n",
    ))];
    let stream = tokio_stream::iter(chunks);
    let mut s = new_responses_stream(stream, true);
    assert!(matches!(
        s.next().await.expect("delta").expect("valid delta"),
        StreamEvent::ContentDelta { delta } if delta == "partial"
    ));
    let error = s
        .next()
        .await
        .expect("interruption, not FinishReason")
        .expect_err("early close");
    assert_eq!(
        classify_llm_failure(&error).kind,
        LlmFailureKind::StreamInterrupted
    );
    assert!(s.next().await.is_none());
    assert!(s.next().await.is_none());
}

#[tokio::test]
async fn responses_stream_auto_detects_ndjson_when_no_data_prefix() {
    use tokio_stream::StreamExt;

    // 不传 prefer_ndjson；首帧无 SSE `data: ` 前缀但有换行 → 应自动切 NDJSON。
    let chunks: Vec<Result<Bytes, AppError>> = vec![Ok(Bytes::from(
        "{\"type\":\"response.output_text.delta\",\"item_id\":\"m1\",\"content_index\":0,\"delta\":\"x\"}\n",
    ))];
    let stream = tokio_stream::iter(chunks);
    let mut s = new_responses_stream(stream, false);
    let evt = s.next().await.expect("event").expect("ok");
    assert!(
        matches!(&evt, StreamEvent::ContentDelta { delta } if delta == "x"),
        "{:?}",
        evt
    );
}

#[tokio::test]
async fn responses_stream_keeps_sse_mode_after_comment_keepalives() {
    use tokio_stream::StreamExt;

    for keepalive in [":\n", ": ping\n", ":\n\n", "\n"] {
        let chunks: Vec<Result<Bytes, AppError>> = vec![
            Ok(Bytes::from(keepalive.to_string())),
            Ok(Bytes::from(
                "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"m1\",\"content_index\":0,\"delta\":\"x\"}\n\n",
            )),
        ];
        let mut stream = new_responses_stream(tokio_stream::iter(chunks), false);
        let item = stream
            .next()
            .await
            .expect("comment followed by SSE data must yield an event")
            .expect("SSE payload must parse");
        assert!(
            matches!(item, StreamEvent::ContentDelta { ref delta } if delta == "x"),
            "keepalive {keepalive:?} must not lock the stream into NDJSON"
        );
    }
}

#[tokio::test]
async fn responses_stream_parse_before_any_event_is_transport_interruption() {
    use tokio_stream::StreamExt;

    let chunks: Vec<Result<Bytes, AppError>> = vec![Ok(Bytes::from("not-json\n"))];
    let mut stream = new_responses_stream(tokio_stream::iter(chunks), false);
    let error = stream
        .next()
        .await
        .expect("invalid first frame must surface an error")
        .expect_err("first-frame parse failure is not a valid event");
    assert_eq!(
        classify_llm_failure(&error).kind,
        LlmFailureKind::StreamInterrupted
    );
}

#[tokio::test]
async fn responses_stream_parse_after_valid_event_stays_protocol_failure() {
    use tokio_stream::StreamExt;

    let chunks: Vec<Result<Bytes, AppError>> = vec![
        Ok(Bytes::from(
            "{\"type\":\"response.output_text.delta\",\"item_id\":\"m1\",\"content_index\":0,\"delta\":\"x\"}\n",
        )),
        Ok(Bytes::from("not-json\n")),
    ];
    let mut stream = new_responses_stream(tokio_stream::iter(chunks), false);
    assert!(matches!(
        stream
            .next()
            .await
            .expect("event")
            .expect("valid first event"),
        StreamEvent::ContentDelta { .. }
    ));
    let error = stream
        .next()
        .await
        .expect("invalid later frame must surface an error")
        .expect_err("later protocol break must remain fatal");
    assert_eq!(llm_stage(&error), Some(LlmErrorStage::Parse));
}

#[tokio::test]
async fn responses_stream_eof_does_not_swallow_residual_invalid_frame() {
    use tokio_stream::StreamExt;

    // 没有换行时 `drain_buffer` 不会取走这段残留；它仍必须显式报错。
    let chunks: Vec<Result<Bytes, AppError>> = vec![Ok(Bytes::from("not-json"))];
    let mut stream = new_responses_stream(tokio_stream::iter(chunks), true);
    let error = stream
        .next()
        .await
        .expect("residual invalid frame must not be swallowed")
        .expect_err("residual invalid frame must fail");
    assert_eq!(
        classify_llm_failure(&error).kind,
        LlmFailureKind::StreamInterrupted
    );
}

#[tokio::test(start_paused = true)]
async fn responses_idle_timeout_errors_when_no_bytes_arrive() {
    use tokio_stream::StreamExt;

    let source = tokio_stream::pending::<Result<Bytes, AppError>>();
    let mut stream = apply_stream_idle_timeout(source, 3);
    let next_task = tokio::spawn(async move { stream.next().await });

    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(4)).await;

    let item = next_task
        .await
        .expect("join ok")
        .expect("should produce timeout error");
    match item {
        Err(err) => {
            let msg = llm_summary(&err).unwrap_or_else(|| err.to_string());
            assert_eq!(llm_stage(&err), Some(LlmErrorStage::IdleTimeout));
            assert!(
                msg.contains(&crate::infra::i18n::tr_in(
                    crate::infra::i18n::Locale::En,
                    "llm.idleTimeout",
                    &[("seconds", "3")]
                )),
                "unexpected msg: {}",
                msg
            );
            assert!(
                msg.contains("stream_timeout_sec=3s"),
                "unexpected msg: {}",
                msg
            );
        }
        other => panic!("expected timeout AppError, got {:?}", other),
    }
}

#[tokio::test(start_paused = true)]
async fn responses_keepalive_bytes_still_trigger_idle_timeout_when_no_events_arrive() {
    use tokio_stream::wrappers::IntervalStream;
    use tokio_stream::StreamExt;

    let interval = tokio::time::interval(Duration::from_millis(200));
    let source = IntervalStream::new(interval).map(|_| {
        Ok(Bytes::from_static(
            b"event: ping\ndata: {\"type\":\"ping\"}\n\n",
        ))
    });
    let event_stream = new_responses_stream(source, false);
    let mut stream = apply_stream_idle_timeout(event_stream, 1);
    let next_task = tokio::spawn(async move { stream.next().await });

    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(2)).await;

    let item = next_task
        .await
        .expect("join ok")
        .expect("should produce timeout error");
    match item {
        Err(err) => {
            let msg = llm_summary(&err).unwrap_or_else(|| err.to_string());
            assert_eq!(llm_stage(&err), Some(LlmErrorStage::IdleTimeout));
            assert!(
                msg.contains("stream_timeout_sec=1s"),
                "unexpected msg: {}",
                msg
            );
        }
        other => panic!("expected timeout AppError, got {:?}", other),
    }
}

#[test]
fn is_retriable_detects_429_and_5xx() {
    assert!(OpenAiResponsesProvider::is_retriable(
        &llm_http_status_error("openai-responses", 429, "rate limit",)
    ));
    assert!(OpenAiResponsesProvider::is_retriable(
        &llm_http_status_error("openai-responses", 503, "bad gateway",)
    ));
    assert!(!OpenAiResponsesProvider::is_retriable(
        &llm_http_status_error("openai-responses", 400, "bad request",)
    ));
}

#[test]
fn retry_after_header_overrides_exponential_backoff() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(reqwest::header::RETRY_AFTER, "7".parse().unwrap());

    let err = map_http_status_error(
        reqwest::StatusCode::TOO_MANY_REQUESTS,
        br#"{"error":"rate limited"}"#,
        parse_retry_after_ms(&headers),
    );

    assert_eq!(llm_retry_after_ms(&err), Some(7_000));
}

fn responses_stream_test_provider(
    base_url: String,
    api_base_fallback: Option<String>,
    retry_count: u32,
) -> OpenAiResponsesProvider {
    let mut provider = provider_with_stub_key();
    provider.base_url = base_url;
    provider.api_base_fallback = api_base_fallback;
    provider.retry_count = retry_count;
    provider.stream_timeout_sec = 0;
    provider.client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("build no-proxy reqwest client");
    provider
}

fn responses_stream_test_request() -> ChatRequest {
    ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: "gpt-5".to_string(),
        temperature: Some(0.0),
        max_tokens: Some(16),
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    }
}

fn responses_sse_body(events: &[&str]) -> String {
    let mut body = String::new();
    for event in events {
        body.push_str("data: ");
        body.push_str(event);
        body.push_str("\n\n");
    }
    body
}

#[tokio::test]
async fn chat_inner_gateway_503_sets_connect_stage() {
    let server = MockHttpServer::start(vec![ScriptedHttpResponse::json(
        503,
        r#"{"error":"upstream connect error or disconnect/reset before headers. reset reason: connection timeout"}"#,
    )])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 0);
    let body = provider.build_request_body(&responses_stream_test_request(), false);
    let err = provider
        .chat_inner_with_body(&body, &server.base_url)
        .await
        .expect_err("503 网关错误应直接返回");
    assert_eq!(llm_http_status(&err), Some(503));
    assert_eq!(llm_stage(&err), Some(LlmErrorStage::Connect));
    server.shutdown().await;
}

#[tokio::test]
async fn responses_stream_post_once_header_read_timeout_maps_to_retryable_read_timeout() {
    let mut delayed = ScriptedHttpResponse::json(
        200,
        r#"{"id":"resp_timeout","status":"completed","output":[]}"#,
    );
    delayed.delay_ms = 1_100;
    let server = MockHttpServer::start(vec![delayed]).await;
    let mut provider = responses_stream_test_provider(server.base_url.clone(), None, 0);
    provider.http_read_timeout_sec = 1;
    provider.client = reqwest::Client::builder()
        .no_proxy()
        .read_timeout(Duration::from_secs(1))
        .build()
        .expect("build read-timeout reqwest client");
    let body = provider.build_request_body(&responses_stream_test_request(), true);
    let err = provider
        .stream_post_once(&server.base_url, &body)
        .await
        .expect_err("响应头迟迟不来时应命中读超时");
    assert_eq!(llm_stage(&err), Some(LlmErrorStage::ReadTimeout));
    assert!(OpenAiResponsesProvider::is_retriable(&err));
    let msg = llm_summary(&err).unwrap_or_else(|| err.to_string());
    assert!(
        msg.contains(&crate::infra::i18n::tr_in(
            crate::infra::i18n::Locale::En,
            "llm.headersTimeout",
            &[
                (
                    "action",
                    &crate::infra::i18n::tr_in(
                        crate::infra::i18n::Locale::En,
                        "llm.action.streamRequest",
                        &[]
                    )
                ),
                ("seconds", "1"),
            ]
        )),
        "错误文案应说明卡在响应头阶段，实际: {}",
        msg
    );
    assert!(
        msg.contains("http_read_timeout_sec=1s"),
        "错误文案应带 read timeout 配置，实际: {}",
        msg
    );
    assert!(
        !msg.contains("1800"),
        "短超时不应再冒名为 1800s 总超时，实际: {}",
        msg
    );
    server.shutdown().await;
}

#[tokio::test]
async fn responses_chat_stream_retries_503_before_first_delta_and_succeeds() {
    use tokio_stream::StreamExt;

    let server = MockHttpServer::start(vec![
        ScriptedHttpResponse::json(
            503,
            r#"{"error":"upstream connect error or disconnect/reset before headers. reset reason: connection timeout"}"#,
        ),
        ScriptedHttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
            body: responses_sse_body(&[
                r#"{"type":"response.output_text.delta","item_id":"m1","content_index":0,"delta":"Hello"}"#,
                r#"{"type":"response.completed","response":{"usage":{"input_tokens":1,"output_tokens":2,"total_tokens":3}}}"#,
            ]),
            delay_ms: 0,
            declared_content_length: None,
        },
    ])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 1);
    let mut stream = provider
        .chat_stream(responses_stream_test_request())
        .await
        .expect("503 后应自动重试成功");
    let mut text = String::new();
    while let Some(item) = stream.next().await {
        if let StreamEvent::ContentDelta { delta } = item.expect("ok") {
            text.push_str(&delta);
        }
    }
    assert_eq!(server.request_count(), 2);
    assert_eq!(text, "Hello");
    server.shutdown().await;
}

#[tokio::test]
async fn cross_layer_request_budgets_preserve_completed_tools_and_bound_http_retries() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct CountingRead(Arc<AtomicUsize>);
    #[async_trait::async_trait]
    impl PrimitiveExecutor for CountingRead {
        async fn read_file(&self, _: &str, _: &str) -> Result<String, AppError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok("completed exactly once".into())
        }
        async fn list_dir(&self, p: &str, id: &str) -> Result<Vec<DirEntry>, AppError> {
            UnusedPrimitive.list_dir(p, id).await
        }
        async fn write_file(
            &self,
            p: &str,
            c: &str,
            o: bool,
            id: &str,
        ) -> Result<WriteFileResult, AppError> {
            UnusedPrimitive.write_file(p, c, o, id).await
        }
        async fn edit_file(
            &self,
            p: &str,
            e: Vec<EditOperation>,
            id: &str,
        ) -> Result<EditFileResult, AppError> {
            UnusedPrimitive.edit_file(p, e, id).await
        }
        async fn execute_bash(
            &self,
            c: &str,
            d: Option<&str>,
            id: &str,
            w: Option<u64>,
        ) -> Result<BashResult, AppError> {
            UnusedPrimitive.execute_bash(c, d, id, w).await
        }
        async fn require_user_confirmation(
            &self,
            _: PrimitiveOperation,
            _: &str,
            _: &str,
        ) -> Result<bool, AppError> {
            Ok(true)
        }
    }
    let sse = |events: &[&str]| ScriptedHttpResponse {
        status: 200,
        headers: vec![("Content-Type".into(), "text/event-stream".into())],
        body: responses_sse_body(events),
        delay_ms: 0,
        declared_content_length: None,
    };
    let server = MockHttpServer::start(vec![
        sse(&[r#"{"type":"response.failed","response":{"status":"failed","error":{"code":"server_error","message":"temporary upstream failure"}}}"#]),
        sse(&[
            r#"{"type":"response.output_text.delta","delta":"before "}"#,
            r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_1","call_id":"once","name":"read","arguments":"{\"path\":\"/a\"}"}}"#,
            r#"{"type":"response.completed","response":{"status":"completed"}}"#,
        ]),
        ScriptedHttpResponse::json(503, r#"{"error":"temporary upstream failure"}"#),
        sse(&[
            r#"{"type":"response.output_text.delta","delta":"discarded partial"}"#,
            r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_bad","call_id":"bad","name":"write","arguments":"{\"path\":\"discarded\",\"content\":\"never\"}"}}"#,
            // EOF without response.completed: even a fully parsed call must not run.
        ]),
        sse(&[
            r#"{"type":"response.output_text.delta","delta":"after"}"#,
            r#"{"type":"response.completed","response":{"status":"completed"}}"#,
        ]),
    ]).await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 1);
    let reads = Arc::new(AtomicUsize::new(0));
    let sink = Arc::new(CrossLayerAppendSink::default());
    let bus = Arc::new(DefaultEventBus::new());
    let ends = Arc::new(Mutex::new(Vec::new()));
    let captured = ends.clone();
    bus.on(
        wire::WIRE_AUTO_RETRY_END,
        Box::new(move |ctx: EventContext| {
            captured.lock().unwrap().push(ctx.payload);
            Ok(())
        }),
    );
    let mut agent = AgentLoop::new(
        ResolvedCall::from_parts_unchecked(Arc::new(provider), "gpt-5", "gpt-5"),
        Arc::new(CountingRead(reads.clone())),
        bus,
        AgentLoopConfig {
            max_attempts: 2,
            retry_base_delay_ms: 0,
            message_append_sink: Some(sink.clone()),
            ..Default::default()
        },
        CancellationToken::new(),
    );
    let result = agent
        .run(vec![ChatMessage::user("read once")])
        .await
        .unwrap();
    assert_eq!(result.final_text, "before after");
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        server.request_count(),
        5,
        "A: two model attempts; B: two attempts plus one adapter retry"
    );
    for request in server.request_texts().iter().skip(2) {
        let body: serde_json::Value =
            serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        let outputs: Vec<_> = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["type"] == "function_call_output")
            .collect();
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0]["call_id"], "once");
        assert!(outputs[0].to_string().contains("completed exactly once"));
        assert!(!body.to_string().contains("discarded"));
    }
    {
        let messages = sink.messages.lock().unwrap();
        assert_eq!(messages.iter().filter(|m| m["role"] == "tool").count(), 1);
        assert!(messages
            .iter()
            .all(|m| !m.to_string().contains("discarded")));
        let ends = ends.lock().unwrap();
        assert_eq!(ends.len(), 2);
        assert!(ends
            .iter()
            .all(|e| e["success"] == true && e["attempt"] == 2));
    }
    server.shutdown().await;

    // Agent attempts and adapter HTTP retries remain separately bounded, not infinite.
    let server = MockHttpServer::start(vec![
        ScriptedHttpResponse::json(
            503,
            r#"{"error":"temporary"}"#
        );
        4
    ])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 1);
    let (mut agent, _) = cross_layer_agent(provider, None);
    assert!(agent.run(vec![ChatMessage::user("bounded")]).await.is_err());
    assert_eq!(
        server.request_count(),
        4,
        "2 logical attempts × (1 first HTTP + 1 adapter retry)"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn cross_layer_truncated_stream_retries_without_persisting_partial() {
    for tail in [
        "",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"r",
    ] {
        let first = format!(
            "{}{tail}",
            responses_sse_body(&[
                r#"{"type":"response.output_text.delta","delta":"partial"}"#,
                // write emits a streaming preview, so the test proves the tool was
                // actually consumed before EOF, but never executed.
                r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"write","arguments":"{\"path\":\"fixture.txt\",\"content\":\"discarded\",\"overwrite\":false}"}}"#,
            ])
        );
        let server = MockHttpServer::start(vec![
            ScriptedHttpResponse {
                status: 200,
                headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
                body: first,
                delay_ms: 0,
                declared_content_length: None,
            },
            ScriptedHttpResponse {
                status: 200,
                headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
                body: responses_sse_body(&[
                    r#"{"type":"response.output_text.delta","delta":"recovered"}"#,
                    r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":1,"output_tokens":1}}}"#,
                ]),
                delay_ms: 0,
                declared_content_length: None,
            },
        ]).await;
        let provider = responses_stream_test_provider(server.base_url.clone(), None, 0);
        let sink = Arc::new(CrossLayerAppendSink::default());
        let (mut agent, event_bus) = cross_layer_agent(provider, Some(sink.clone()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let _listeners = [
            wire::WIRE_MESSAGE_END,
            wire::WIRE_AUTO_RETRY_START,
            wire::WIRE_TOOL_EXECUTION_START,
            wire::WIRE_TOOL_CALL_STREAMING,
        ]
        .map(|event_name| {
            let events = events.clone();
            event_bus.on(
                event_name,
                Box::new(move |_context: EventContext| {
                    events.lock().unwrap().push(event_name);
                    Ok(())
                }),
            )
        });

        let outcome = agent.run(vec![ChatMessage::user("continue")]).await;
        assert!(
            matches!(outcome,
                AgentRunOutcome::Completed(ref result) if result.final_text == "recovered"
            ),
            "truncated stream must automatically recover: {outcome:?}"
        );
        assert_eq!(server.request_count(), 2);
        {
            let events = events.lock().unwrap();
            let end = events
                .iter()
                .position(|e| *e == wire::WIRE_MESSAGE_END)
                .expect("first MessageEnd");
            let retry = events
                .iter()
                .position(|e| *e == wire::WIRE_AUTO_RETRY_START)
                .expect("automatic retry");
            assert!(end < retry, "{events:?}");
            assert_eq!(
                events
                    .iter()
                    .filter(|e| **e == wire::WIRE_AUTO_RETRY_START)
                    .count(),
                1
            );
            assert!(
                events.contains(&wire::WIRE_TOOL_CALL_STREAMING),
                "fixture must deliver a tool call"
            );
            assert!(
                !events.contains(&wire::WIRE_TOOL_EXECUTION_START),
                "failed attempt must not execute tools"
            );
        }
        {
            let messages = sink.messages.lock().unwrap();
            assert_eq!(
                messages.len(),
                1,
                "only the successful assistant message persists"
            );
            let stored = messages[0].to_string();
            assert!(stored.contains("recovered"), "{stored}");
            assert!(
                !stored.contains("partial") && !stored.contains("call_1"),
                "{stored}"
            );
            assert!(
                messages[0].get("tool_calls").is_none_or(
                    |calls| calls.is_null() || calls.as_array().is_some_and(Vec::is_empty)
                )
            );
        }
        server.shutdown().await;
    }
}

#[tokio::test]
async fn cross_layer_completed_reasoning_only_retries_in_the_agent_loop() {
    let server = MockHttpServer::start(vec![
        ScriptedHttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
            body: responses_sse_body(&[
                r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":1,"output_tokens":284,"output_tokens_details":{"reasoning_tokens":284}}}}"#,
            ]),
            delay_ms: 0,
            declared_content_length: None,
        },
        ScriptedHttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
            body: responses_sse_body(&[
                r#"{"type":"response.output_text.delta","item_id":"m1","content_index":0,"delta":"recovered"}"#,
                r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":1,"output_tokens":1}}}"#,
            ]),
            delay_ms: 0,
            declared_content_length: None,
        },
    ])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 0);
    let sink = Arc::new(CrossLayerAppendSink::default());
    let (mut agent, _) = cross_layer_agent(provider, Some(sink.clone()));
    let outcome = agent.run(vec![ChatMessage::user("continue")]).await;

    assert!(
        matches!(outcome, AgentRunOutcome::Completed(ref result) if result.final_text == "recovered"),
        "completed reasoning-only output must be retried: {outcome:?}"
    );
    assert_eq!(server.request_count(), 2);
    assert!(sink.custom_entries.lock().unwrap().iter().any(|entry| {
        entry["event"] == "empty_turn"
            && entry["failure_kind"] == "hidden_output"
            && entry["attempt"] == 1
    }));
    server.shutdown().await;
}

#[tokio::test]
async fn cross_layer_completed_text_with_bare_terminal_payload_stays_stop_without_notice() {
    let response_text = "继续执行。";
    let server = MockHttpServer::start(vec![ScriptedHttpResponse {
        status: 200,
        headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
        body: responses_sse_body(&[
            &serde_json::json!({ "type": "response.output_text.delta", "item_id": "m1", "content_index": 0, "delta": response_text }).to_string(),
            r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":1,"output_tokens":245,"output_tokens_details":{"reasoning_tokens":236}}}}"#,
        ]),
        delay_ms: 0,
        declared_content_length: None,
    }])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 0);
    let (mut agent, event_bus) = cross_layer_agent(provider, None);
    let notices = Arc::new(Mutex::new(Vec::new()));
    let notices_sink = notices.clone();
    let _listener = event_bus.on(
        wire::WIRE_LLM_NOTICE,
        Box::new(move |context: EventContext| {
            notices_sink.lock().unwrap().push(context.payload);
            Ok(())
        }),
    );

    let outcome = agent.run(vec![ChatMessage::user("continue")]).await;

    assert!(
        matches!(outcome, AgentRunOutcome::Completed(ref result) if result.final_text == response_text)
    );
    assert!(notices.lock().unwrap().is_empty());
    server.shutdown().await;
}

#[tokio::test]
async fn cross_layer_terminal_error_after_whitespace_retries_without_a_tool_branch() {
    let server = MockHttpServer::start(vec![
        ScriptedHttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
            body: responses_sse_body(&[
                r#"{"type":"response.output_text.delta","item_id":"m1","content_index":0,"delta":" "}"#,
                r#"{"type":"response.failed","response":{"status":"failed","error":{"code":"server_error","message":"overloaded"}}}"#,
            ]),
            delay_ms: 0,
            declared_content_length: None,
        },
        ScriptedHttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
            body: responses_sse_body(&[
                r#"{"type":"response.output_text.delta","item_id":"m1","content_index":0,"delta":"recovered"}"#,
                r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":1,"output_tokens":1}}}"#,
            ]),
            delay_ms: 0,
            declared_content_length: None,
        },
    ])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 0);
    let sink = Arc::new(CrossLayerAppendSink::default());
    let (mut agent, _) = cross_layer_agent(provider, Some(sink.clone()));
    let outcome = agent.run(vec![ChatMessage::user("continue")]).await;

    assert!(
        matches!(outcome, AgentRunOutcome::Completed(ref result) if result.final_text == "recovered"),
        "a terminal provider failure must retry instead of becoming a blank assistant turn: {outcome:?}"
    );
    assert_eq!(server.request_count(), 2);
    assert_eq!(
        sink.messages.lock().unwrap().len(),
        1,
        "the whitespace before a terminal error must not persist as an assistant message"
    );
    assert!(sink.custom_entries.lock().unwrap().iter().any(|entry| {
        entry["event"] == "stream_terminal_error"
            && entry["discarded_text"] == " "
            && entry["code"] == "server_error"
    }));
    server.shutdown().await;
}

#[tokio::test]
async fn cross_layer_explicit_max_output_tokens_stays_fatal() {
    let server = MockHttpServer::start(vec![ScriptedHttpResponse {
        status: 200,
        headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
        body: responses_sse_body(&[
            r#"{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},"usage":{"input_tokens":1,"output_tokens":128000}}}"#,
        ]),
        delay_ms: 0,
        declared_content_length: None,
    }])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 0);
    let (mut agent, event_bus) = cross_layer_agent(provider, None);
    let notices = Arc::new(Mutex::new(Vec::new()));
    let notices_sink = notices.clone();
    let _listener = event_bus.on(
        wire::WIRE_LLM_NOTICE,
        Box::new(move |context: EventContext| {
            notices_sink.lock().unwrap().push(context.payload);
            Ok(())
        }),
    );
    let outcome = agent.run(vec![ChatMessage::user("continue")]).await;

    assert!(matches!(outcome, AgentRunOutcome::Failed(_)));
    assert_eq!(server.request_count(), 1);
    assert!(notices
        .lock()
        .unwrap()
        .iter()
        .any(|event| event["finishReason"] == "max_output_tokens"));
    server.shutdown().await;
}

#[tokio::test]
async fn responses_chat_collect_buffers_a_required_stream_transport() {
    let server = MockHttpServer::start(vec![ScriptedHttpResponse {
        status: 200,
        headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
        body: responses_sse_body(&[
            r#"{"type":"response.output_text.delta","item_id":"m1","content_index":0,"delta":"Buffered"}"#,
            r#"{"type":"response.output_text.delta","item_id":"m1","content_index":0,"delta":" summary"}"#,
            r#"{"type":"response.completed","response":{"usage":{"input_tokens":11,"output_tokens":3,"total_tokens":14}}}"#,
        ]),
        delay_ms: 0,
        declared_content_length: None,
    }])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 0);

    let response = provider
        .chat_collect(responses_stream_test_request())
        .await
        .expect("stream-only Responses gateway must still produce a buffered response");

    assert_eq!(
        response.choices[0].message.text_content(),
        Some("Buffered summary")
    );
    assert_eq!(
        response.usage.as_ref().map(|usage| usage.prompt_tokens),
        Some(11)
    );
    assert!(
        server.request_texts()[0].contains(r#""stream":true"#),
        "chat_collect must use the streaming wire transport"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn responses_chat_stream_retry_exhaustion_returns_structured_503() {
    let server = MockHttpServer::start(vec![
        ScriptedHttpResponse::json(
            503,
            r#"{"error":"upstream connect error or disconnect/reset before headers. reset reason: connection timeout"}"#,
        ),
        ScriptedHttpResponse::json(
            503,
            r#"{"error":"upstream connect error or disconnect/reset before headers. reset reason: connection timeout"}"#,
        ),
    ])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 1);
    let err = match provider.chat_stream(responses_stream_test_request()).await {
        Ok(_) => panic!("503 重试耗尽应返回错误"),
        Err(err) => err,
    };
    assert_eq!(llm_http_status(&err), Some(503));
    assert_eq!(llm_stage(&err), Some(LlmErrorStage::Connect));
    assert_eq!(server.request_count(), 2);
    server.shutdown().await;
}

#[tokio::test]
async fn responses_chat_stream_non_retryable_401_returns_immediately() {
    let server = MockHttpServer::start(vec![ScriptedHttpResponse::json(
        401,
        r#"{"error":"unauthorized"}"#,
    )])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 2);
    let err = match provider.chat_stream(responses_stream_test_request()).await {
        Ok(_) => panic!("401 不应重试"),
        Err(err) => err,
    };
    assert_eq!(llm_http_status(&err), Some(401));
    assert_eq!(server.request_count(), 1);
    server.shutdown().await;
}

#[tokio::test]
async fn responses_chat_stream_after_first_delta_body_read_error_is_not_retried() {
    use tokio_stream::StreamExt;

    let body = responses_sse_body(&[
        r#"{"type":"response.output_text.delta","item_id":"m1","content_index":0,"delta":"Hello"}"#,
    ]);
    let server = MockHttpServer::start(vec![ScriptedHttpResponse {
        status: 200,
        headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
        body,
        delay_ms: 0,
        declared_content_length: None,
    }
    .with_declared_content_length(256)])
    .await;
    let provider = responses_stream_test_provider(server.base_url.clone(), None, 2);
    let mut stream = provider
        .chat_stream(responses_stream_test_request())
        .await
        .expect("首帧出 delta 后的断流应在消费阶段上抛");

    match stream.next().await {
        Some(Ok(StreamEvent::ContentDelta { delta })) => assert_eq!(delta, "Hello"),
        other => panic!("首帧应先拿到 content delta，实际: {:?}", other),
    }

    let err = match stream.next().await {
        Some(Err(err)) => err,
        other => panic!("断流后应上抛错误且不重试，实际: {:?}", other),
    };
    assert_eq!(llm_stage(&err), Some(LlmErrorStage::BodyRead));
    assert!(
        llm_summary(&err)
            .unwrap_or_else(|| err.to_string())
            .contains(&crate::infra::i18n::tr_in(
                crate::infra::i18n::Locale::En,
                "llm.action.readStream",
                &[]
            )),
        "错误摘要应保留流读取失败语义，实际: {}",
        err
    );
    assert_eq!(server.request_count(), 1, "首个 delta 后不应重新建连");
    server.shutdown().await;
}

#[tokio::test]
async fn responses_chat_stream_fallback_after_gateway_503_uses_secondary_base() {
    use tokio_stream::StreamExt;

    let primary = MockHttpServer::start(vec![ScriptedHttpResponse::json(
        503,
        r#"{"error":"upstream connect error or disconnect/reset before headers. reset reason: connection timeout"}"#,
    )])
    .await;
    let fallback = MockHttpServer::start(vec![ScriptedHttpResponse {
        status: 200,
        headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
        body: responses_sse_body(&[
            r#"{"type":"response.output_text.delta","item_id":"m1","content_index":0,"delta":"fallback"}"#,
            r#"{"type":"response.completed","response":{"usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}}}"#,
        ]),
        delay_ms: 0,
        declared_content_length: None,
    }])
    .await;
    let provider = responses_stream_test_provider(
        primary.base_url.clone(),
        Some(fallback.base_url.clone()),
        0,
    );
    let mut stream = provider
        .chat_stream(responses_stream_test_request())
        .await
        .expect("fallback 应成功接管");
    let mut text = String::new();
    while let Some(item) = stream.next().await {
        if let StreamEvent::ContentDelta { delta } = item.expect("ok") {
            text.push_str(&delta);
        }
    }
    assert_eq!(primary.request_count(), 1);
    assert_eq!(fallback.request_count(), 1);
    assert_eq!(text, "fallback");
    primary.shutdown().await;
    fallback.shutdown().await;
}

// ============================================================================
// 多模态 wire 翻译（plan §5 单元测试）
// ============================================================================

/// 一段固定的 1x1 PNG base64（仅供 wire 形状断言，不做大小/视觉判断）。
const TINY_PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

/// PR-RJ-0：把 inline base64 fixture 解码后写到 tempfile，
/// 供新签名 `image_b64(mime, &Path)` / `file_b64(filename, mime, &Path)` 使用。
fn write_tempfile_from_b64(b64: &str) -> tempfile::NamedTempFile {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap();
    let mut f = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut f, &bytes).unwrap();
    f
}

#[test]
fn user_image_b64_renders_input_image_data_url() {
    let f = write_tempfile_from_b64(TINY_PNG_B64);
    let part = ChatMessageContentPart::image_b64("image/png", f.path())
        .expect("image_b64 should accept valid input");
    let msg = ChatMessage::user_with_parts(vec![ChatMessageContentPart::text("see this:"), part]);
    let (_ins, input) = build_responses_input_test(&[msg]);
    assert_eq!(input.len(), 1);
    let content = &input[0]["content"];
    assert_eq!(content[0]["type"], "input_text");
    assert_eq!(content[0]["text"], "see this:");
    assert_eq!(content[1]["type"], "input_image");
    let url = content[1]["image_url"].as_str().expect("image_url present");
    assert!(
        url.starts_with("data:image/png;base64,"),
        "data URL prefix wrong: {}",
        url
    );
    assert!(content[1].get("file_id").is_none());
}

#[test]
fn user_references_flatten_into_single_input_text_and_keep_attachments_afterwards() {
    let msg = ChatMessage::user_with_parts(vec![
        ChatMessageContentPart::text("before "),
        ChatMessageContentPart::reference(ContextReference::selection(
            "src/lib.rs",
            "lib.rs:10-12",
            Some(10),
            Some(12),
            Some("fn hello() {}".to_string()),
        )),
        ChatMessageContentPart::text(" between "),
        ChatMessageContentPart::reference(ContextReference::file("docs/guide.md", "guide.md")),
        ChatMessageContentPart::image_file_id("img-file").expect("image file id"),
    ]);
    let (_ins, input) = build_responses_input_test(&[msg]);
    let content = &input[0]["content"];
    assert_eq!(content[0]["type"], "input_text");
    assert_eq!(
        content[0]["text"],
        "before <selection file=\"src/lib.rs\" lines=\"10-12\">\nfn hello() {}\n</selection> between [file reference] docs/guide.md"
    );
    assert_eq!(content[1]["type"], "input_image");
    assert_eq!(content[1]["file_id"], "img-file");
}

#[test]
fn user_file_b64_renders_input_file_data_url() {
    // 一段最小合法 base64（解码后仅 "PDF"），不真发 API；只断言 wire 形状。
    let pdf_b64 = "UERG"; // base64("PDF")
    let f = write_tempfile_from_b64(pdf_b64);
    let part = ChatMessageContentPart::file_b64("sample.pdf", "application/pdf", f.path())
        .expect("file_b64 should accept valid input");
    let msg = ChatMessage::user_with_parts(vec![part]);
    let (_ins, input) = build_responses_input_test(&[msg]);
    let content = &input[0]["content"];
    assert_eq!(content[0]["type"], "input_text");
    assert_eq!(content[0]["text"], "");
    assert_eq!(content[1]["type"], "input_file");
    assert_eq!(content[1]["filename"], "sample.pdf");
    let data = content[1]["file_data"].as_str().expect("file_data present");
    assert_eq!(data, "data:application/pdf;base64,UERG");
    assert!(content[1].get("file_id").is_none());
}

#[test]
fn user_image_file_id_renders_file_id_field() {
    let part = ChatMessageContentPart::image_file_id("file-abc")
        .expect("image_file_id should accept non-empty id");
    let msg = ChatMessage::user_with_parts(vec![part]);
    let (_ins, input) = build_responses_input_test(&[msg]);
    let content = &input[0]["content"];
    assert_eq!(content[0]["type"], "input_text");
    assert_eq!(content[0]["text"], "");
    assert_eq!(content[1]["type"], "input_image");
    assert_eq!(content[1]["file_id"], "file-abc");
    assert!(content[1].get("image_url").is_none());
}

#[test]
fn user_file_file_id_renders_file_id_field() {
    let part = ChatMessageContentPart::file_file_id("file-xyz", Some("notes.pdf".to_string()))
        .expect("file_file_id should accept non-empty id");
    let msg = ChatMessage::user_with_parts(vec![part]);
    let (_ins, input) = build_responses_input_test(&[msg]);
    let content = &input[0]["content"];
    assert_eq!(content[0]["type"], "input_text");
    assert_eq!(content[0]["text"], "");
    assert_eq!(content[1]["type"], "input_file");
    assert_eq!(content[1]["file_id"], "file-xyz");
    assert!(content[1].get("filename").is_none());
    assert!(content[1].get("file_data").is_none());
}

#[test]
fn responses_build_request_body_degrades_unsupported_history_attachments_to_input_text() {
    let mut entry = responses_entry();
    entry.id = "text-only-responses".to_string();
    entry.capabilities.vision = false;
    entry.capabilities.files = false;
    let provider = provider_from_entry(entry.clone(), LlmConfig::default());
    let req = ChatRequest {
        messages: vec![ChatMessage::user_with_parts(vec![
            ChatMessageContentPart::text("before "),
            ChatMessageContentPart::image_file_id("file-image").unwrap(),
            ChatMessageContentPart::text(" between "),
            ChatMessageContentPart::file_file_id("file-pdf", Some("guide.pdf".to_string()))
                .unwrap(),
        ])],
        model: entry.id,
        temperature: None,
        max_tokens: None,
        resolved_output_limit: None,
        diagnostic_request_id: None,
        stream: Some(true),
        model_override: None,
        speed: None,
        thinking_level: None,
        cache_key: None,
        tools: None,
    };

    let expected = format!(
        "before {UNSUPPORTED_IMAGE_INPUT_PLACEHOLDER} between {UNSUPPORTED_FILE_INPUT_PLACEHOLDER}"
    );
    let body = provider.build_request_body(&req, true);
    let input = body["input"].as_array().expect("responses input");
    let content = input[0]["content"].as_array().expect("responses content");
    assert_eq!(content.len(), 1);
    assert_eq!(content[0]["type"], "input_text");
    assert_eq!(content[0]["text"].as_str(), Some(expected.as_str()));
}

#[test]
fn system_with_image_part_silently_drops_non_text() {
    // System / Assistant / Tool 角色出现非 text part 时 warn 并丢弃；wire 仅取文本。
    let mut sys = ChatMessage::system("");
    let f = write_tempfile_from_b64(TINY_PNG_B64);
    sys.content = Some(crate::core::llm::types::ChatMessageContent::Parts(vec![
        ChatMessageContentPart::text("system rules"),
        ChatMessageContentPart::image_b64("image/png", f.path()).expect("image_b64 ok"),
    ]));
    let user = ChatMessage::user("ping");
    let (ins, input) = build_responses_input_test(&[sys, user]);
    assert_eq!(ins.as_deref(), Some("system rules"));
    assert_eq!(input.len(), 1);
    assert_eq!(input[0]["role"], "user");
    assert_eq!(input[0]["content"][0]["type"], "input_text");
}
