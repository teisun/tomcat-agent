//! # OpenAI 流式解析焦小测
//!
//! 覆盖：
//!
//! - `openai_chunk_to_stream_events`：含 `usage` 的 chunk 输出 `StreamEvent::Usage`，
//!   不含 `usage` 时不会生成 Usage 事件。
//! - `SseEventStream`：把多段 `data: {...}\n\n` 流式解析成 `ContentDelta` /
//!   `FinishReason` 等事件序列。

use super::*;
use crate::core::llm::provider::LlmProvider;
use crate::core::llm::tests::mocks::{MockHttpServer, ScriptedHttpResponse};
use crate::core::llm::types::{
    ChatMessage, ChatRequest, ContinuityMetadata, ReasoningContinuation, ReasoningFormat,
    ReplayRequirement, StreamEvent, ThinkingSource,
};
use crate::core::llm::{Capabilities, Credential, ModelEntry};
use crate::infra::error::{
    classify_llm_failure, llm_http_status, llm_stage, llm_summary, AppError, LlmErrorStage,
    LlmFailureKind,
};
use crate::infra::LlmConfig;
use bytes::Bytes;
use std::time::Duration;

const STREAM_TEST_KEY_ENV: &str = "__OPENAI_STREAM_TEST_KEY__";

#[test]
fn test_openai_chunk_with_usage_emits_usage_event() {
    let chunk: OpenAiStreamChunk = serde_json::from_str(
        r#"{"choices":[],"usage":{"prompt_tokens":150,"completion_tokens":42,"total_tokens":192,"prompt_tokens_details":{"cached_tokens":120}}}"#,
    )
    .expect("should parse chunk with usage");
    let events = openai_chunk_to_stream_events(chunk);
    assert_eq!(events.len(), 1, "should emit exactly one Usage event");
    match &events[0] {
        StreamEvent::Usage {
            prompt_tokens,
            completion_tokens,
            cache_read_tokens,
            cache_write_tokens,
            total_tokens,
            ..
        } => {
            assert_eq!(*prompt_tokens, 150);
            assert_eq!(*completion_tokens, 42);
            assert_eq!(*cache_read_tokens, Some(120));
            assert_eq!(*cache_write_tokens, None);
            assert_eq!(*total_tokens, Some(192));
        }
        other => panic!("expected StreamEvent::Usage, got {:?}", other),
    }
}

#[test]
fn test_openai_chunk_without_usage_no_usage_event() {
    let chunk: OpenAiStreamChunk =
        serde_json::from_str(r#"{"choices":[{"delta":{"content":"hi"}}]}"#)
            .expect("should parse chunk without usage");
    let events = openai_chunk_to_stream_events(chunk);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, StreamEvent::Usage { .. })),
        "should not contain Usage event when chunk has no usage field"
    );
    assert_eq!(events.len(), 1);
    assert!(matches!(&events[0], StreamEvent::ContentDelta { delta } if delta == "hi"));
}

#[test]
fn test_openai_chunk_reasoning_content_emits_thinking() {
    let chunk: OpenAiStreamChunk =
        serde_json::from_str(r#"{"choices":[{"delta":{"reasoning_content":"step 1"}}]}"#)
            .expect("should parse chunk with reasoning_content");
    let events = openai_chunk_to_stream_events(chunk);
    assert_eq!(events.len(), 1);
    // chat-completions 单一 reasoning 流归类为 Summary（无独立 summary/raw 双流），
    // 以便默认 `show="summary"` 档位可显示。
    assert!(
        matches!(
            &events[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Summary,
                signature: None
            } if delta == "step 1"
        ),
        "got: {:?}",
        events[0]
    );
}

#[test]
fn test_openai_chunk_reasoning_alias_falls_back() {
    let chunk: OpenAiStreamChunk =
        serde_json::from_str(r#"{"choices":[{"delta":{"reasoning":"alt-name"}}]}"#)
            .expect("should parse chunk with reasoning alias");
    let events = openai_chunk_to_stream_events(chunk);
    assert_eq!(events.len(), 1);
    assert!(
        matches!(
            &events[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Summary,
                ..
            } if delta == "alt-name"
        ),
        "got: {:?}",
        events[0]
    );
}

#[test]
fn test_openai_chunk_thinking_and_content_order() {
    let chunk: OpenAiStreamChunk = serde_json::from_str(
        r#"{"choices":[{"delta":{"reasoning_content":"plan","content":"answer"}}]}"#,
    )
    .expect("should parse chunk with both reasoning and content");
    let events = openai_chunk_to_stream_events(chunk);
    assert_eq!(events.len(), 2, "thinking + content should both emit");
    assert!(
        matches!(
            &events[0],
            StreamEvent::Thinking {
                delta,
                source: ThinkingSource::Summary,
                ..
            } if delta == "plan"
        ),
        "expected Thinking first; got: {:?}",
        events[0]
    );
    assert!(
        matches!(&events[1], StreamEvent::ContentDelta { delta } if delta == "answer"),
        "expected ContentDelta second; got: {:?}",
        events[1]
    );
}

#[test]
fn test_openai_chunk_empty_reasoning_is_ignored() {
    let chunk: OpenAiStreamChunk =
        serde_json::from_str(r#"{"choices":[{"delta":{"reasoning_content":""}}]}"#)
            .expect("should parse chunk with empty reasoning_content");
    let events = openai_chunk_to_stream_events(chunk);
    assert!(
        events.is_empty(),
        "empty reasoning should not emit Thinking, got {:?}",
        events
    );
}

#[tokio::test]
async fn sse_stream_drain_skips_empty_first_block_and_keeps_following_events() {
    use tokio_stream::StreamExt;

    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"plan\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
        "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let source = tokio_stream::iter(vec![Ok(Bytes::from_static(body.as_bytes()))]);
    let mut stream = SseEventStream::new(
        source,
        ProviderCompatProfile::chat_completions("kimi-k2.7-code"),
        true,
    );

    let mut visible = String::new();
    let mut thinking = String::new();
    let mut saw_finish = false;
    while let Some(item) = stream.next().await {
        match item.expect("stream event") {
            StreamEvent::Thinking { delta, .. } => thinking.push_str(&delta),
            StreamEvent::ContentDelta { delta } => visible.push_str(&delta),
            StreamEvent::FinishReason { .. } => saw_finish = true,
            _ => {}
        }
    }

    assert_eq!(thinking, "plan");
    assert_eq!(visible, "ok");
    assert!(saw_finish, "stream should still emit finish reason");
}

#[tokio::test]
async fn sse_stream_eof_without_terminal_is_interrupted() {
    use tokio_stream::StreamExt;

    for tail in ["", "data: {\"choices\":[{\"delta\":{\"content\":\"a"] {
        let source = tokio_stream::iter(vec![
            Ok(Bytes::from(
                "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
            )),
            Ok(Bytes::from(tail)),
        ]);
        let mut stream = SseEventStream::new(
            source,
            ProviderCompatProfile::chat_completions("gpt-4"),
            true,
        );
        assert!(
            matches!(stream.next().await.expect("delta").expect("valid delta"),
                StreamEvent::ContentDelta { delta } if delta == "partial"
            )
        );
        let error = stream
            .next()
            .await
            .expect("interruption")
            .expect_err("no terminal signal");
        assert_eq!(
            classify_llm_failure(&error).kind,
            LlmFailureKind::StreamInterrupted
        );
        assert_eq!(llm_stage(&error), Some(LlmErrorStage::BodyRead));
        assert!(!llm_summary(&error).expect("summary").contains("raw="));
        assert!(stream.next().await.is_none());
        assert!(stream.next().await.is_none());
    }
}

#[tokio::test]
async fn sse_provider_errors_preserve_classification_instead_of_becoming_network_eof() {
    use tokio_stream::StreamExt;

    for (fields, expected) in [
        (
            json!({"code":"invalid_api_key", "type":"invalid_request_error"}),
            LlmFailureKind::Authentication,
        ),
        (
            json!({"code":null, "type":"authentication_error"}),
            LlmFailureKind::Authentication,
        ),
        (
            json!({"code":"insufficient_quota"}),
            LlmFailureKind::Billing,
        ),
        (
            json!({"type":"rate_limit_error"}),
            LlmFailureKind::RateLimit,
        ),
        (
            json!({"type":"server_error"}),
            LlmFailureKind::UpstreamTransient,
        ),
        (json!({}), LlmFailureKind::Unknown),
    ] {
        for prefix in [
            "",
            "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
        ] {
            let mut error = fields.clone();
            error["message"] = json!("original provider summary");
            // No [DONE]: the explicit error itself must terminate the response.
            let body = format!("{prefix}data: {}\n\n", json!({"error":error}));
            let source = tokio_stream::iter(vec![Ok(Bytes::from(body))]);
            let mut stream = SseEventStream::new(
                source,
                ProviderCompatProfile::chat_completions("gpt-4"),
                true,
            );
            if !prefix.is_empty() {
                assert!(
                    matches!(stream.next().await.unwrap().unwrap(), StreamEvent::ContentDelta { delta } if delta == "partial")
                );
            }
            let event = stream.next().await.unwrap().unwrap();
            let StreamEvent::LlmError { message, code, .. } = event else {
                panic!("expected provider error, got {event:?}");
            };
            assert_eq!(message, "original provider summary");
            let failure = crate::infra::error::llm_stream_terminal_error("openai", message, code);
            assert_eq!(classify_llm_failure(&failure).kind, expected, "{error}");
            assert!(matches!(
                stream.next().await.unwrap().unwrap(),
                StreamEvent::FinishReason { .. }
            ));
            assert!(
                stream.next().await.is_none(),
                "provider error must not be followed by a synthetic network error"
            );
        }
    }
}

#[tokio::test]
async fn sse_stream_eof_after_terminal_ends_cleanly() {
    use tokio_stream::StreamExt;

    for (terminal, has_finish) in [
        (
            "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\n",
            true,
        ),
        ("data: [DONE]\n\n", false),
    ] {
        let body =
            format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"ok\"}}}}]}}\n\n{terminal}");
        let source = tokio_stream::iter(vec![Ok(Bytes::from(body))]);
        let mut stream = SseEventStream::new(
            source,
            ProviderCompatProfile::chat_completions("gpt-4"),
            true,
        );
        assert!(
            matches!(stream.next().await.expect("delta").expect("valid delta"),
                StreamEvent::ContentDelta { delta } if delta == "ok"
            )
        );
        if has_finish {
            assert!(
                matches!(stream.next().await.expect("finish").expect("valid finish"),
                    StreamEvent::FinishReason { reason } if reason == "stop"
                )
            );
        }
        assert!(stream.next().await.is_none());
        assert!(stream.next().await.is_none());
    }
}

#[tokio::test]
async fn sse_stream_eof_residual_invalid_first_frame_is_retryable_transport() {
    use tokio_stream::StreamExt;

    // 没有 `\n\n` 分隔符，旧实现会在 EOF 直接 flush 后正常结束，导致 agent 静默停下。
    let source = tokio_stream::iter(vec![Ok(Bytes::from("data: {not-json"))]);
    let mut stream = SseEventStream::new(
        source,
        ProviderCompatProfile::chat_completions("gpt-4"),
        true,
    );

    let error = stream
        .next()
        .await
        .expect("residual malformed frame must be surfaced")
        .expect_err("malformed first frame cannot become a normal EOF");
    assert_eq!(
        classify_llm_failure(&error).kind,
        LlmFailureKind::StreamInterrupted,
        "before any valid event, a malformed gateway frame is transport-retryable"
    );
}

#[tokio::test]
async fn sse_stream_parse_after_first_event_remains_protocol_error() {
    use tokio_stream::StreamExt;

    let source = tokio_stream::iter(vec![
        Ok(Bytes::from(
            "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
        )),
        Ok(Bytes::from("data: {not-json\n\n")),
    ]);
    let mut stream = SseEventStream::new(
        source,
        ProviderCompatProfile::chat_completions("gpt-4"),
        true,
    );
    assert!(matches!(
        stream
            .next()
            .await
            .expect("first event")
            .expect("valid chunk"),
        StreamEvent::ContentDelta { .. }
    ));
    let error = stream
        .next()
        .await
        .expect("later malformed frame must surface")
        .expect_err("later protocol corruption must fail");
    assert_eq!(llm_stage(&error), Some(LlmErrorStage::Parse));
}

/// 回归：chat-completions 类 provider 的 reasoning 单流必须发成 `ThinkingSource::Summary`。
///
/// 这些模型（deepseek/mimo/doubao 等）没有 OpenAI Responses 的独立 summary/raw 双流，
/// 其唯一 reasoning 面应在默认 `show="summary"` 档位可见；若退回 `Raw` 会被
/// `CliTurnRenderer` 的 raw 过滤吞掉、导致 thinking UI 空白（本次修复锁死的契约）。
#[test]
fn test_chat_completions_reasoning_classified_as_summary_source() {
    for field in ["reasoning_content", "reasoning", "reasoning_text"] {
        let chunk: OpenAiStreamChunk = serde_json::from_str(&format!(
            r#"{{"choices":[{{"delta":{{"{field}":"thinking"}}}}]}}"#
        ))
        .expect("should parse reasoning chunk");
        let events = openai_chunk_to_stream_events(chunk);
        assert!(
            matches!(
                events.first(),
                Some(StreamEvent::Thinking {
                    source: ThinkingSource::Summary,
                    ..
                })
            ),
            "字段 {field} 的 reasoning 应归类为 Summary，实际: {:?}",
            events
        );
    }
}

#[test]
fn test_openai_request_body_does_not_serialize_reasoning_when_none() {
    let body = OpenAiRequestBody {
        model: "gpt-4".into(),
        messages: vec![],
        temperature: None,
        max_tokens: None,
        stream: false,
        tools: None,
        stream_options: None,
        service_tier: None,
        reasoning_effort: None,
        thinking: None,
        prompt_cache_key: None,
    };
    let j = serde_json::to_value(&body).unwrap();
    assert!(
        j.get("reasoning_effort").is_none(),
        "None reasoning_effort 不应进 wire JSON: {}",
        j
    );
    assert!(
        j.get("thinking").is_none(),
        "None thinking 不应进 wire JSON: {}",
        j
    );
    assert!(
        j.get("max_completion_tokens").is_none(),
        "None max_tokens 应彻底省略而非序列化为 null: {}",
        j
    );
    assert!(j.get("prompt_cache_key").is_none());
}

#[test]
fn test_openai_request_body_serializes_scoped_prompt_cache_key() {
    let body = OpenAiRequestBody {
        model: "gpt-5.4".into(),
        messages: vec![],
        temperature: None,
        max_tokens: None,
        stream: true,
        tools: None,
        stream_options: None,
        service_tier: None,
        reasoning_effort: None,
        thinking: None,
        prompt_cache_key: Some("session-1:subagent:verifier".to_string()),
    };
    let wire = serde_json::to_value(&body).expect("serialize request body");
    assert_eq!(wire["prompt_cache_key"], "session-1:subagent:verifier");
}

#[test]
fn test_openai_request_body_serializes_reasoning_effort() {
    let body = OpenAiRequestBody {
        model: "gpt-5".into(),
        messages: vec![],
        temperature: None,
        max_tokens: None,
        stream: true,
        tools: None,
        stream_options: None,
        service_tier: None,
        reasoning_effort: Some("high".into()),
        thinking: None,
        prompt_cache_key: None,
    };
    let j = serde_json::to_value(&body).unwrap();
    assert_eq!(
        j.get("reasoning_effort").and_then(|v| v.as_str()),
        Some("high")
    );
    assert!(j.get("thinking").is_none());
}

#[test]
fn test_openai_request_body_serializes_thinking_object() {
    let body = OpenAiRequestBody {
        model: "doubao-seed-1.6-thinking".into(),
        messages: vec![],
        temperature: None,
        max_tokens: None,
        stream: true,
        tools: None,
        stream_options: None,
        service_tier: None,
        reasoning_effort: None,
        thinking: Some(serde_json::json!({"type":"enabled"})),
        prompt_cache_key: None,
    };
    let j = serde_json::to_value(&body).unwrap();
    assert_eq!(j["thinking"]["type"], "enabled");
    assert!(j.get("reasoning_effort").is_none());
}

#[test]
fn test_openai_request_body_serializes_deepseek_thinking_fields_together() {
    let body = OpenAiRequestBody {
        model: "deepseek-v4-pro".into(),
        messages: vec![],
        temperature: None,
        max_tokens: None,
        stream: true,
        tools: None,
        stream_options: None,
        service_tier: None,
        reasoning_effort: Some("high".into()),
        thinking: Some(serde_json::json!({"type":"enabled"})),
        prompt_cache_key: None,
    };
    let j = serde_json::to_value(&body).unwrap();
    assert_eq!(
        j.get("reasoning_effort").and_then(|v| v.as_str()),
        Some("high")
    );
    assert_eq!(j["thinking"]["type"], "enabled");
}

#[test]
fn test_openai_provider_disabled_thinking_has_no_reasoning_fields_in_request() {
    use crate::core::llm::thinking_policy::{resolve_request_fields, ThinkingFormat};
    use crate::infra::config::ThinkingConfig;
    let cfg = ThinkingConfig {
        enabled: false,
        ..ThinkingConfig::default()
    };
    let r = resolve_request_fields(&cfg, ThinkingFormat::Openai);
    assert!(
        r.reasoning_effort.is_none(),
        "enabled=false 不应写 reasoning_effort"
    );
    assert!(r.thinking.is_none());
}

#[test]
fn test_openai_provider_thinking_high_writes_reasoning_effort() {
    use crate::core::llm::thinking_policy::{resolve_request_fields, ThinkingFormat};
    use crate::infra::config::ThinkingConfig;
    let cfg = ThinkingConfig {
        enabled: true,
        level: "high".into(),
        ..ThinkingConfig::default()
    };
    let r = resolve_request_fields(&cfg, ThinkingFormat::Openai);
    assert_eq!(r.reasoning_effort.as_deref(), Some("high"));
}

#[tokio::test]
async fn sse_stream_parses_and_yields_events() {
    use tokio_stream::StreamExt;

    let chunks: Vec<Result<Bytes, AppError>> = vec![
        Ok(Bytes::from(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n",
        )),
        Ok(Bytes::from(
            "data: {\"choices\":[{\"delta\":{\"content\":\" world\"}}]}\n\n",
        )),
        Ok(Bytes::from(
            "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\n",
        )),
    ];
    let stream = tokio_stream::iter(chunks);
    let mut event_stream = SseEventStream::new(
        stream,
        ProviderCompatProfile::chat_completions("gpt-5"),
        true,
    );
    let mut events = Vec::new();
    while let Some(item) = event_stream.next().await {
        events.push(item);
    }
    assert_eq!(events.len(), 3);
    assert!(matches!(&events[0], Ok(StreamEvent::ContentDelta { delta } ) if delta == "Hello"));
    assert!(matches!(&events[1], Ok(StreamEvent::ContentDelta { delta } ) if delta == " world"));
    assert!(matches!(&events[2], Ok(StreamEvent::FinishReason { reason } ) if reason == "stop"));
}

#[test]
fn test_openai_chunk_deepseek_finish_emits_reasoning_snapshot() {
    let mut state = OpenAiReasoningState {
        source_profile: ProviderCompatProfile::chat_completions("deepseek-v4-pro"),
        continuity_enabled: true,
        ..OpenAiReasoningState::default()
    };
    let chunk: OpenAiStreamChunk = serde_json::from_str(
        r#"{"choices":[{"delta":{"reasoning_content":"step 1","tool_calls":[{"index":0,"id":"call_1","function":{"name":"read","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}"#,
    )
    .expect("parse deepseek chunk");
    let events = openai_chunk_to_stream_events_with_state(chunk, &mut state);
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ReasoningSnapshot {
            thinking_text: Some(text),
            reasoning_continuation: Some(continuation),
            continuity: Some(continuity)
        } if text == "step 1"
            && continuity.had_tool_call
            && continuity.replay_requirement == ReplayRequirement::SameProfileRequired
            && continuation.opaque_payload["reasoning_content"] == serde_json::json!("step 1")
    )));
}

#[test]
fn test_openai_chunk_deepseek_tool_turn_without_reasoning_does_not_emit_snapshot() {
    let mut state = OpenAiReasoningState {
        source_profile: ProviderCompatProfile::chat_completions("deepseek-v4-pro"),
        continuity_enabled: true,
        ..OpenAiReasoningState::default()
    };
    let chunk: OpenAiStreamChunk = serde_json::from_str(
        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"read","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}"#,
    )
    .expect("parse deepseek chunk without reasoning");
    let events = openai_chunk_to_stream_events_with_state(chunk, &mut state);
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, StreamEvent::ReasoningSnapshot { .. })),
        "非思考模式或无 reasoning_content 的 tool turn 不应伪造 continuity snapshot: {:?}",
        events
    );
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ToolCallDelta {
            index: 0,
            name: Some(name),
            ..
        } if name == "read"
    )));
}

#[test]
fn tool_owned_media_split_keeps_deepseek_reasoning_before_wire_user() {
    use crate::core::llm::{ChatMessageContent, ChatMessageContentPart};
    let assistant=ChatMessage::assistant_with_tool_calls(None,vec![serde_json::json!({"id":"one","type":"function","function":{"name":"read","arguments":"{}"}})])
        .with_reasoning_state(None,Some(ReasoningContinuation {
            source_provider:"openai".into(),source_api:"chat_completions".into(),source_model:"deepseek-v4-pro".into(),
            format:ReasoningFormat::DeepseekReasoningContent,opaque_payload:serde_json::json!({"reasoning_content":"inspect pixels"}),fallback_text:None,provider_refs:None,
        }),Some(ContinuityMetadata {had_tool_call:true,replay_requirement:ReplayRequirement::SameProfileRequired}));
    let mut tool = ChatMessage::tool("one", "");
    tool.content = Some(ChatMessageContent::Parts(vec![
        ChatMessageContentPart::image_base64_data("image/png", "aGVsbG8=").unwrap(),
    ]));
    let wire = transport_messages(
        &[ChatMessage::user("look"), assistant, tool],
        "deepseek-v4-pro",
        true,
        None,
    );
    assert_eq!(wire[1]["reasoning_content"], "inspect pixels");
    assert_eq!(wire[2]["role"], "tool");
    assert_eq!(wire[3]["role"], "user");
    assert_eq!(wire[3]["content"][1]["type"], "image_url");
}

#[test]
fn tool_owned_media_kimi_keeps_thinking_across_wire_user_but_strips_it_after_a_real_user() {
    use crate::core::llm::{ChatMessageContent, ChatMessageContentPart};
    let mut assistant = ChatMessage::assistant_with_tool_calls(
        None,
        vec![
            serde_json::json!({"id":"one","type":"function","function":{"name":"read","arguments":"{}"}}),
        ],
    );
    assistant.reasoning_continuation = Some(ReasoningContinuation {
        source_provider: "openai".into(),
        source_api: "chat_completions".into(),
        source_model: "kimi-k3".into(),
        format: ReasoningFormat::DeepseekReasoningContent,
        opaque_payload: serde_json::json!({"reasoning_content":"inspect pixels"}),
        fallback_text: None,
        provider_refs: None,
    });
    let mut tool = ChatMessage::tool("one", "");
    tool.content = Some(ChatMessageContent::Parts(vec![
        ChatMessageContentPart::image_base64_data("image/png", "aGVsbG8=").unwrap(),
    ]));
    let mut messages = vec![ChatMessage::user("look"), assistant, tool];

    let current = transport_messages(&messages, "kimi-k3", true, None);
    assert_eq!(current[1]["reasoning_content"], "inspect pixels");
    assert_eq!(current[3]["content"][1]["type"], "image_url");
    let other = transport_messages(&messages, "deepseek-v4-pro", true, None);
    assert!(
        other[1].get("reasoning_content").is_none(),
        "never replay Kimi thinking into another model"
    );

    messages.push(ChatMessage::user("continue"));
    let next_turn = transport_messages(&messages, "kimi-k3", true, None);
    assert!(
        next_turn[1].get("reasoning_content").is_none(),
        "a new real user turn strips older thinking, Kimi included"
    );
    assert_eq!(next_turn[1]["tool_calls"][0]["id"], "one");
    assert_eq!(next_turn[4]["content"], "continue");
}

fn chat_reasoning_tool_turn(model: &str, reasoning: &str) -> ChatMessage {
    ChatMessage::assistant_with_tool_calls(
        None,
        vec![serde_json::json!({
            "id":"call_1",
            "type":"function",
            "function":{"name":"read","arguments":"{}"}
        })],
    )
    .with_reasoning_state(
        None,
        Some(ReasoningContinuation {
            source_provider: "openai".to_string(),
            source_api: "chat_completions".to_string(),
            source_model: model.to_string(),
            format: ReasoningFormat::DeepseekReasoningContent,
            opaque_payload: serde_json::json!({ "reasoning_content": reasoning }),
            fallback_text: None,
            provider_refs: None,
        }),
        Some(ContinuityMetadata {
            had_tool_call: true,
            replay_requirement: ReplayRequirement::SameProfileRequired,
        }),
    )
}

#[test]
fn models_outside_the_old_replay_table_capture_and_replay_current_turn_reasoning() {
    for model in ["glm-5.2", "mimo-v2.6-pro", "my-relay-model"] {
        let mut state = OpenAiReasoningState {
            source_profile: ProviderCompatProfile::chat_completions(model),
            continuity_enabled: true,
            ..OpenAiReasoningState::default()
        };
        let chunk: OpenAiStreamChunk = serde_json::from_str(
            r#"{"choices":[{"delta":{"reasoning_content":"step","tool_calls":[{"index":0,"id":"call_1","function":{"name":"read","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}"#,
        )
        .unwrap();
        let events = openai_chunk_to_stream_events_with_state(chunk, &mut state);
        assert!(
            events.iter().any(|event| matches!(
                event,
                StreamEvent::ReasoningSnapshot {
                    reasoning_continuation: Some(continuation),
                    ..
                } if continuation.source_model == model
                    && continuation.opaque_payload["reasoning_content"] == "step"
            )),
            "{model} must record reasoning_content"
        );

        let messages = [
            ChatMessage::user("look"),
            chat_reasoning_tool_turn(model, "step"),
            ChatMessage::tool("call_1", "ok"),
        ];
        let wire = transport_messages(&messages, model, true, None);
        assert_eq!(wire[1]["reasoning_content"], "step", "{model}");
        let disabled = transport_messages(&messages, model, false, None);
        assert!(disabled[1].get("reasoning_content").is_none(), "{model}");
    }
}

#[test]
fn three_turn_sessions_replay_only_the_current_turn_for_every_model() {
    for model in ["deepseek-v4-flash", "kimi-k3", "kimi-k2.7-code"] {
        let messages = [
            ChatMessage::user("one"),
            chat_reasoning_tool_turn(model, "first"),
            ChatMessage::tool("call_1", "ok"),
            ChatMessage::user("two"),
            chat_reasoning_tool_turn(model, "second"),
            ChatMessage::tool("call_1", "ok"),
            ChatMessage::user("three"),
            chat_reasoning_tool_turn(model, "third"),
            ChatMessage::tool("call_1", "ok"),
        ];
        let wire = transport_messages(&messages, model, true, None);
        assert!(wire[1].get("reasoning_content").is_none(), "{model}");
        assert!(wire[4].get("reasoning_content").is_none(), "{model}");
        assert_eq!(wire[7]["reasoning_content"], "third", "{model}");
        for index in [1, 4, 7] {
            assert_eq!(wire[index]["tool_calls"][0]["id"], "call_1", "{model}");
        }
    }
}

#[test]
fn switching_models_or_legacy_vendor_sources_strip_reasoning_without_empty_fields() {
    let deepseek = [
        ChatMessage::user("look"),
        chat_reasoning_tool_turn("deepseek-v4-pro", "deepseek step"),
        ChatMessage::tool("call_1", "ok"),
    ];
    let to_mimo = transport_messages(&deepseek, "mimo-v2.6-pro", true, None);
    assert!(to_mimo[1].get("reasoning_content").is_none());

    let mut legacy = chat_reasoning_tool_turn("deepseek-v4-pro", "legacy step");
    legacy
        .reasoning_continuation
        .as_mut()
        .unwrap()
        .source_provider = "deepseek".to_string();
    let legacy_wire = transport_messages(
        &[
            ChatMessage::user("look"),
            legacy,
            ChatMessage::tool("call_1", "ok"),
        ],
        "deepseek-v4-pro",
        true,
        None,
    );
    assert!(legacy_wire[1].get("reasoning_content").is_none());

    let plain = ChatMessage::assistant_with_tool_calls(
        None,
        vec![
            serde_json::json!({"id":"call_1","type":"function","function":{"name":"read","arguments":"{}"}}),
        ],
    );
    let plain_wire = transport_messages(
        &[
            ChatMessage::user("look"),
            plain,
            ChatMessage::tool("call_1", "ok"),
        ],
        "glm-5.2",
        true,
        None,
    );
    assert!(plain_wire[1].get("reasoning_content").is_none());
}

#[test]
fn deepseek_tool_turn_replays_reasoning_content() {
    let message = ChatMessage::assistant_with_tool_calls(
        None,
        vec![serde_json::json!({
            "id":"call_1",
            "type":"function",
            "function":{"name":"read","arguments":"{}"}
        })],
    )
    .with_reasoning_state(
        Some("safe summary".to_string()),
        Some(ReasoningContinuation {
            source_provider: "openai".to_string(),
            source_api: "chat_completions".to_string(),
            source_model: "deepseek-v4-pro".to_string(),
            format: ReasoningFormat::DeepseekReasoningContent,
            opaque_payload: serde_json::json!({"reasoning_content":"internal plan"}),
            fallback_text: Some("safe summary".to_string()),
            provider_refs: None,
        }),
        Some(ContinuityMetadata {
            had_tool_call: true,
            replay_requirement: ReplayRequirement::SameProfileRequired,
        }),
    );
    let wire = transport_messages(&[message], "deepseek-v4-flash", true, None);
    assert_eq!(wire[0]["reasoning_content"], "internal plan");
}

#[test]
fn test_transport_messages_deepseek_non_tool_turn_replays_reasoning_content() {
    let message = ChatMessage::assistant("answer").with_reasoning_state(
        Some("safe summary".to_string()),
        Some(ReasoningContinuation {
            source_provider: "openai".to_string(),
            source_api: "chat_completions".to_string(),
            source_model: "deepseek-v4-pro".to_string(),
            format: ReasoningFormat::DeepseekReasoningContent,
            opaque_payload: serde_json::json!({"reasoning_content":"internal plan"}),
            fallback_text: Some("safe summary".to_string()),
            provider_refs: None,
        }),
        Some(ContinuityMetadata {
            had_tool_call: false,
            replay_requirement: ReplayRequirement::SameProfileOptional,
        }),
    );
    let wire = transport_messages(&[message], "deepseek-v4-pro", true, None);
    assert_eq!(wire[0]["reasoning_content"], "internal plan");
}

#[test]
fn test_transport_messages_deepseek_tool_turn_without_reasoning_state_keeps_plain_tool_call() {
    let message = ChatMessage::assistant_with_tool_calls(
        Some("calling tool"),
        vec![serde_json::json!({
            "id":"call_1",
            "type":"function",
            "function":{"name":"read","arguments":"{}"}
        })],
    );
    let wire = transport_messages(&[message], "deepseek-v4-pro", true, None);
    assert_eq!(wire[0]["content"], "calling tool");
    assert_eq!(wire[0]["tool_calls"][0]["id"], "call_1");
    assert!(wire[0].get("reasoning_content").is_none());
}

#[test]
fn test_transport_messages_deepseek_post_tool_final_assistant_replays_reasoning_content() {
    let tool_turn = ChatMessage::assistant_with_tool_calls(
        None,
        vec![serde_json::json!({
            "id":"call_1",
            "type":"function",
            "function":{"name":"read","arguments":"{}"}
        })],
    )
    .with_reasoning_state(
        Some("tool summary".to_string()),
        Some(ReasoningContinuation {
            source_provider: "openai".to_string(),
            source_api: "chat_completions".to_string(),
            source_model: "deepseek-v4-pro".to_string(),
            format: ReasoningFormat::DeepseekReasoningContent,
            opaque_payload: serde_json::json!({"reasoning_content":"tool plan"}),
            fallback_text: Some("tool summary".to_string()),
            provider_refs: None,
        }),
        Some(ContinuityMetadata {
            had_tool_call: true,
            replay_requirement: ReplayRequirement::SameProfileRequired,
        }),
    );
    let final_assistant = ChatMessage::assistant("done").with_reasoning_state(
        Some("final summary".to_string()),
        Some(ReasoningContinuation {
            source_provider: "openai".to_string(),
            source_api: "chat_completions".to_string(),
            source_model: "deepseek-v4-pro".to_string(),
            format: ReasoningFormat::DeepseekReasoningContent,
            opaque_payload: serde_json::json!({"reasoning_content":"final plan"}),
            fallback_text: Some("final summary".to_string()),
            provider_refs: None,
        }),
        Some(ContinuityMetadata {
            had_tool_call: false,
            replay_requirement: ReplayRequirement::SameProfileOptional,
        }),
    );

    let wire = transport_messages(
        &[
            ChatMessage::user("lookup weather"),
            tool_turn,
            ChatMessage::tool("call_1", r#"{"forecast":"sunny"}"#),
            ChatMessage::user("answer directly"),
            final_assistant,
        ],
        "deepseek-v4-flash",
        true,
        None,
    );

    // 历史 tool turn（wire[1]）在「answer directly」这条真实 user 之前，落在可 replay 窗口外，
    // 按续传文档 §4.2.6 与 replay_window_strips_older_history_but_keeps_latest_assistant 一致：
    // 一律静默 StripOpaque——丢弃隐藏 reasoning_content，只保留可见 tool_call。
    assert!(wire[1].get("reasoning_content").is_none());
    assert_eq!(wire[1]["tool_calls"][0]["id"], "call_1");
    // 最新 assistant turn（wire[4]）在窗口内，同 profile → 高保真回放 reasoning_content。
    assert_eq!(wire[4]["reasoning_content"], "final plan");
}

#[test]
fn test_openai_chunk_mimo_finish_emits_reasoning_snapshot() {
    let mut state = OpenAiReasoningState {
        source_profile: ProviderCompatProfile::chat_completions("mimo-v2.5-pro"),
        continuity_enabled: true,
        ..OpenAiReasoningState::default()
    };
    let chunk: OpenAiStreamChunk = serde_json::from_str(
        r#"{"choices":[{"delta":{"reasoning_content":"mimo step","tool_calls":[{"index":0,"id":"call_1","function":{"name":"read","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}"#,
    )
    .expect("parse mimo chunk");
    let events = openai_chunk_to_stream_events_with_state(chunk, &mut state);
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ReasoningSnapshot {
            thinking_text: Some(text),
            reasoning_continuation: Some(continuation),
            continuity: Some(continuity)
        } if text == "mimo step"
            && continuity.had_tool_call
            && continuation.source_provider == "openai"
            && continuation.opaque_payload["reasoning_content"] == serde_json::json!("mimo step")
    )));
}

#[test]
fn mimo_tool_turn_replays_reasoning_content() {
    let message = ChatMessage::assistant_with_tool_calls(
        None,
        vec![serde_json::json!({
            "id":"call_1",
            "type":"function",
            "function":{"name":"read","arguments":"{}"}
        })],
    )
    .with_reasoning_state(
        Some("mimo summary".to_string()),
        Some(ReasoningContinuation {
            source_provider: "openai".to_string(),
            source_api: "chat_completions".to_string(),
            source_model: "mimo-v2.5-pro".to_string(),
            format: ReasoningFormat::DeepseekReasoningContent,
            opaque_payload: serde_json::json!({"reasoning_content":"mimo plan"}),
            fallback_text: Some("mimo summary".to_string()),
            provider_refs: None,
        }),
        Some(ContinuityMetadata {
            had_tool_call: true,
            replay_requirement: ReplayRequirement::SameProfileRequired,
        }),
    );
    let wire = transport_messages(&[message], "mimo-v2.5-pro", true, None);
    assert_eq!(wire[0]["reasoning_content"], "mimo plan");
    assert_eq!(wire[0]["content"], serde_json::Value::Null);
    assert_eq!(wire[0]["tool_calls"][0]["function"]["name"], "read");
}

#[tokio::test]
async fn streaming_think_scrubber_hides_split_tags() {
    use tokio_stream::StreamExt;

    let chunks: Vec<Result<Bytes, AppError>> = vec![
        Ok(Bytes::from(
            "data: {\"choices\":[{\"delta\":{\"content\":\"<th\"}}]}\n\n",
        )),
        Ok(Bytes::from(
            "data: {\"choices\":[{\"delta\":{\"content\":\"ink>pla\"}}]}\n\n",
        )),
        Ok(Bytes::from(
            "data: {\"choices\":[{\"delta\":{\"content\":\"n</thi\"}}]}\n\n",
        )),
        Ok(Bytes::from(
            "data: {\"choices\":[{\"delta\":{\"content\":\"nk>Final answer\"}}]}\n\n",
        )),
        Ok(Bytes::from(
            "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\n",
        )),
    ];
    let stream = tokio_stream::iter(chunks);
    let mut event_stream = SseEventStream::new(
        stream,
        ProviderCompatProfile::chat_completions("deepseek-v4-pro"),
        true,
    );
    let mut visible = String::new();
    let mut thinking = String::new();
    let mut events = Vec::new();

    while let Some(item) = event_stream.next().await {
        let event = item.expect("stream event");
        match &event {
            StreamEvent::ContentDelta { delta } => visible.push_str(delta),
            StreamEvent::Thinking { delta, .. } => thinking.push_str(delta),
            _ => {}
        }
        events.push(event);
    }

    assert_eq!(visible, "Final answer");
    assert_eq!(thinking, "plan");
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ReasoningSnapshot {
            thinking_text: Some(text),
            ..
        } if text == "plan"
    )));
    assert!(events.iter().all(|event| !matches!(
        event,
        StreamEvent::ContentDelta { delta }
            if delta.contains("<think")
                || delta.contains("</think")
                || delta.contains("plan")
    )));
}

#[tokio::test(start_paused = true)]
async fn idle_timeout_errors_when_no_bytes_arrive() {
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
async fn keepalive_bytes_still_trigger_idle_timeout_when_no_events_arrive() {
    use tokio_stream::wrappers::IntervalStream;
    use tokio_stream::StreamExt;

    let interval = tokio::time::interval(Duration::from_millis(200));
    let source = IntervalStream::new(interval).map(|_| Ok(Bytes::from_static(b": keepalive\n\n")));
    let event_stream = SseEventStream::new(
        source,
        ProviderCompatProfile::chat_completions("gpt-5"),
        true,
    );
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

fn stream_test_provider(
    base_url: String,
    api_base_fallback: Option<String>,
    retry_count: u32,
) -> OpenAiProvider {
    let entry = ModelEntry {
        id: "gpt-5.4".to_string(),
        model_name: None,
        api: "openai".to_string(),
        provider: "openai".to_string(),
        api_key_env: Some(STREAM_TEST_KEY_ENV.to_string()),
        base_url: Some(base_url),
        capabilities: Capabilities::default(),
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
    };
    let mut runtime = LlmConfig::default().runtime();
    runtime.api_base_fallback = api_base_fallback;
    runtime.retry_count = retry_count;
    runtime.stream_timeout_sec = 0;
    let credential = Credential {
        provider: "openai".to_string(),
        env_name: STREAM_TEST_KEY_ENV.to_string(),
        value: "stub-key".to_string(),
    };
    let mut provider =
        OpenAiProvider::new(&entry, &runtime, &credential).expect("应该能构造 openai provider");
    provider.client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("build no-proxy reqwest client");
    provider
}

fn stream_test_request() -> ChatRequest {
    ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        model: "gpt-4.1".to_string(),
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

fn sse_body(events: &[&str]) -> String {
    let mut body = String::new();
    for event in events {
        body.push_str("data: ");
        body.push_str(event);
        body.push_str("\n\n");
    }
    body.push_str("data: [DONE]\n\n");
    body
}

#[tokio::test]
async fn chat_collect_streams_complete_text_and_rejects_partial_eof() {
    let first = r#"{"choices":[{"delta":{"content":"Whole "}}]}"#;
    let second = r#"{"choices":[{"delta":{"content":"title"},"finish_reason":"stop"}]}"#;
    let response = |body| ScriptedHttpResponse {
        status: 200,
        headers: vec![("Content-Type".into(), "text/event-stream".into())],
        body,
        delay_ms: 0,
        declared_content_length: None,
    };
    let server = MockHttpServer::start(vec![
        response(sse_body(&[first, second])),
        response(format!("data: {first}\n\n")),
    ])
    .await;
    let provider = stream_test_provider(server.base_url.clone(), None, 2);
    let mut request = stream_test_request();
    request.stream = Some(false); // title and compaction callers ask for a complete response
    let complete = provider.chat_collect(request.clone()).await.unwrap();
    assert_eq!(
        complete.choices[0].message.text_content(),
        Some("Whole title")
    );
    assert_eq!(complete.choices[0].finish_reason.as_deref(), Some("stop"));
    let error = provider.chat_collect(request).await.unwrap_err();
    assert_eq!(
        classify_llm_failure(&error).kind,
        LlmFailureKind::StreamInterrupted
    );
    assert_eq!(
        server.request_count(),
        2,
        "one request per collection; no retry after text"
    );
    for request in server.request_texts() {
        let (_, body) = request.split_once("\r\n\r\n").unwrap();
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["stream"], true);
    }
    server.shutdown().await;
}

#[tokio::test]
async fn preheat_with_openai_header_timeout_retries_only_at_provider_layer() {
    use crate::core::compaction::preheat::{Preheat, PreheatOutcome};
    use std::sync::Arc;

    let mut delayed = ScriptedHttpResponse::json(200, "{}");
    delayed.delay_ms = 1_250;
    let server = MockHttpServer::start(vec![delayed; 3]).await;
    let mut provider = stream_test_provider(server.base_url.clone(), None, 2);
    provider.http_read_timeout_sec = 1;
    provider.client = reqwest::Client::builder()
        .no_proxy()
        .read_timeout(Duration::from_secs(1))
        .build()
        .unwrap();
    let mut message = ChatMessage::user("summarize me");
    message.msg_id = Some("u1".into());
    let emitter = Arc::new(crate::infra::ScopedEventEmitter::new(
        Arc::new(crate::infra::DefaultEventBus::new()),
        "streaming-preheat",
    ));
    let mut preheat = Preheat::new();
    assert!(preheat.try_start(
        0.8,
        &[message],
        std::path::Path::new(""),
        None,
        Arc::new(provider),
        None,
        None,
        &crate::infra::config::ContextConfig::default(),
        emitter,
        None,
    ));
    assert!(matches!(
        preheat.await_result(Duration::from_secs(20)).await,
        PreheatOutcome::Exhausted
    ));
    assert_eq!(
        server.request_count(),
        3,
        "two transport retries and no outer retry"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn stream_post_once_gateway_503_sets_connect_stage() {
    let server = MockHttpServer::start(vec![ScriptedHttpResponse::json(
        503,
        r#"{"error":"upstream connect error or disconnect/reset before headers. reset reason: connection timeout"}"#,
    )])
    .await;
    let provider = stream_test_provider(server.base_url.clone(), None, 0);
    let body = OpenAiRequestBody {
        model: "gpt-4.1".to_string(),
        messages: transport_messages(&stream_test_request().messages, "gpt-4.1", true, None),
        temperature: Some(0.0),
        max_tokens: Some(16),
        stream: true,
        tools: None,
        stream_options: Some(StreamOptionsBody {
            include_usage: true,
        }),
        service_tier: None,
        reasoning_effort: None,
        thinking: None,
        prompt_cache_key: Some("session:main".to_string()),
    };
    let err = provider
        .stream_post_once(&server.base_url, &body)
        .await
        .expect_err("503 网关错误应直接返回");
    assert_eq!(llm_http_status(&err), Some(503));
    assert_eq!(llm_stage(&err), Some(LlmErrorStage::Connect));
    server.shutdown().await;
}

#[tokio::test]
async fn stream_post_once_header_read_timeout_maps_to_retryable_read_timeout() {
    let mut delayed = ScriptedHttpResponse::json(
        200,
        r#"{"id":"chatcmpl_timeout","choices":[{"message":{"role":"assistant","content":"ok"},"finish_reason":"stop","index":0}]}"#,
    );
    delayed.delay_ms = 1_100;
    let server = MockHttpServer::start(vec![delayed]).await;
    let mut provider = stream_test_provider(server.base_url.clone(), None, 0);
    provider.http_read_timeout_sec = 1;
    provider.client = reqwest::Client::builder()
        .no_proxy()
        .read_timeout(Duration::from_secs(1))
        .build()
        .expect("build read-timeout reqwest client");
    let body = OpenAiRequestBody {
        model: "gpt-4.1".to_string(),
        messages: transport_messages(&stream_test_request().messages, "gpt-4.1", true, None),
        temperature: Some(0.0),
        max_tokens: Some(16),
        stream: true,
        tools: None,
        stream_options: Some(StreamOptionsBody {
            include_usage: true,
        }),
        service_tier: None,
        reasoning_effort: None,
        thinking: None,
        prompt_cache_key: None,
    };
    let err = provider
        .stream_post_once(&server.base_url, &body)
        .await
        .expect_err("响应头迟迟不来时应命中读超时");
    assert_eq!(llm_stage(&err), Some(LlmErrorStage::ReadTimeout));
    assert!(OpenAiProvider::is_retriable(&err));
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
async fn chat_stream_retries_503_before_first_delta_and_succeeds() {
    use tokio_stream::StreamExt;

    let server = MockHttpServer::start(vec![
        ScriptedHttpResponse::json(
            503,
            r#"{"error":"upstream connect error or disconnect/reset before headers. reset reason: connection timeout"}"#,
        ),
        ScriptedHttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
            body: sse_body(&[
                r#"{"choices":[{"delta":{"content":"OK"}}]}"#,
                r#"{"choices":[{"finish_reason":"stop"}]}"#,
            ]),
            delay_ms: 0,
            declared_content_length: None,
        },
    ])
    .await;
    let provider = stream_test_provider(server.base_url.clone(), None, 1);
    let mut stream = provider
        .chat_stream(stream_test_request())
        .await
        .expect("503 后应自动重试成功");
    let mut out = Vec::new();
    while let Some(item) = stream.next().await {
        out.push(item.expect("stream item should be ok"));
    }
    let text: String = out
        .iter()
        .filter_map(|evt| match evt {
            StreamEvent::ContentDelta { delta } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(server.request_count(), 2, "建连阶段应重试一次");
    assert_eq!(text, "OK", "重试后应只输出一份内容");
    server.shutdown().await;
}

#[tokio::test]
async fn chat_stream_retry_exhaustion_returns_structured_503() {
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
    let provider = stream_test_provider(server.base_url.clone(), None, 1);
    let err = match provider.chat_stream(stream_test_request()).await {
        Ok(_) => panic!("503 重试耗尽应返回错误"),
        Err(err) => err,
    };
    assert_eq!(llm_http_status(&err), Some(503));
    assert_eq!(llm_stage(&err), Some(LlmErrorStage::Connect));
    assert_eq!(server.request_count(), 2);
    server.shutdown().await;
}

#[tokio::test]
async fn chat_stream_non_retryable_401_returns_immediately() {
    let server = MockHttpServer::start(vec![ScriptedHttpResponse::json(
        401,
        r#"{"error":"unauthorized"}"#,
    )])
    .await;
    let provider = stream_test_provider(server.base_url.clone(), None, 2);
    let err = match provider.chat_stream(stream_test_request()).await {
        Ok(_) => panic!("401 不应重试"),
        Err(err) => err,
    };
    assert_eq!(llm_http_status(&err), Some(401));
    assert_eq!(server.request_count(), 1);
    server.shutdown().await;
}

#[tokio::test]
async fn chat_stream_after_first_delta_body_read_error_is_not_retried() {
    use tokio_stream::StreamExt;

    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"}}]}\n\n".to_string();
    let server = MockHttpServer::start(vec![ScriptedHttpResponse {
        status: 200,
        headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
        body,
        delay_ms: 0,
        declared_content_length: None,
    }
    .with_declared_content_length(256)])
    .await;
    let provider = stream_test_provider(server.base_url.clone(), None, 2);
    let mut stream = provider
        .chat_stream(stream_test_request())
        .await
        .expect("首帧出 delta 后的断流应在消费阶段上抛");

    match stream.next().await {
        Some(Ok(StreamEvent::ContentDelta { delta })) => assert_eq!(delta, "OK"),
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
async fn chat_stream_fallback_after_gateway_503_uses_secondary_base() {
    use tokio_stream::StreamExt;

    let primary = MockHttpServer::start(vec![ScriptedHttpResponse::json(
        503,
        r#"{"error":"upstream connect error or disconnect/reset before headers. reset reason: connection timeout"}"#,
    )])
    .await;
    let fallback = MockHttpServer::start(vec![ScriptedHttpResponse {
        status: 200,
        headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
        body: sse_body(&[
            r#"{"choices":[{"delta":{"content":"fallback ok"}}]}"#,
            r#"{"choices":[{"finish_reason":"stop"}]}"#,
        ]),
        delay_ms: 0,
        declared_content_length: None,
    }])
    .await;
    let provider =
        stream_test_provider(primary.base_url.clone(), Some(fallback.base_url.clone()), 0);
    let mut stream = provider
        .chat_stream(stream_test_request())
        .await
        .expect("fallback 应接管成功");
    let mut text = String::new();
    while let Some(item) = stream.next().await {
        if let StreamEvent::ContentDelta { delta } = item.expect("ok") {
            text.push_str(&delta);
        }
    }
    assert_eq!(primary.request_count(), 1);
    assert_eq!(fallback.request_count(), 1);
    assert_eq!(text, "fallback ok");
    primary.shutdown().await;
    fallback.shutdown().await;
}
