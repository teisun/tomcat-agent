use super::*;
use crate::infra::error::{LlmErrorStage, LlmFailureKind};
use crate::infra::events::{AgentEvent, AgentIdleOutcome, TurnFailure, WireEvent};
use serde_json::json;

#[tokio::test]
async fn main_usage_only_reports_the_accepted_kiro_prompt() {
    for (kiro, outcome, turn, expected) in [
        (
            true,
            "completed",
            json!({"input":200,"output":40,"cacheRead":30,"cacheWrite":5,"complete":true}),
            json!({"inputTokens":165,"outputTokens":40,"cachedReadTokens":30,"cachedWriteTokens":5,"totalTokens":240}),
        ),
        (
            true,
            "completed",
            json!({"input":200,"output":40,"cacheRead":30,"complete":true}),
            json!({"inputTokens":170,"outputTokens":40,"cachedReadTokens":30,"totalTokens":240}),
        ),
        (
            true,
            "interrupted",
            json!({"input":40,"output":7,"cacheRead":10,"cacheWrite":2,"complete":false}),
            json!({"inputTokens":28,"outputTokens":7,"cachedReadTokens":10,"cachedWriteTokens":2,"totalTokens":47}),
        ),
        (
            true,
            "completed",
            json!({"input":0,"output":0,"complete":true}),
            json!({"inputTokens":0,"outputTokens":0,"totalTokens":0}),
        ),
        // Malformed cache counters cannot produce a valid disjoint breakdown.
        (
            true,
            "completed",
            json!({"input":10,"output":2,"cacheRead":8,"cacheWrite":4,"complete":true}),
            Value::Null,
        ),
        (true, "completed", Value::Null, Value::Null),
        (
            false,
            "completed",
            json!({"input":40,"output":7,"complete":true}),
            Value::Null,
        ),
    ] {
        let (input, _commands) = mpsc::unbounded_channel();
        let replies = Replies::new(input);
        let (completion, result) = oneshot::channel();
        replies.prompts.lock().insert(
            "s".into(),
            PendingPrompt {
                request_id: "B".into(),
                accepted: false,
                report_usage: kiro,
                completion: Some(completion),
                error: None,
                cancellation: Default::default(),
            },
        );
        let accepted = |id: &str| {
            ResponseFrame::ok(
                Some(id.into()),
                Some("s".into()),
                Some(json!({"accepted":true})),
            )
        };
        replies.response(accepted("A"));
        replies.event(&json!({"type":"session_settled", "sessionId":"s", "outcome":"failed"}));
        assert!(replies.prompts.lock()["s"].completion.is_some());
        replies.response(accepted("B"));
        let event = json!({"type":"session_settled", "sessionId":"s", "outcome":outcome,
            "usage":{"session":{"input_tokens":240,"output_tokens":47},"lastTurn":turn}});
        replies.event(&event);
        replies.event(&event);
        let reply = serde_json::to_value(result.await.unwrap().unwrap()).unwrap();
        assert_eq!(
            reply["stopReason"],
            if outcome == "completed" {
                "end_turn"
            } else {
                "cancelled"
            }
        );
        assert_eq!(
            reply.get("usage"),
            (!expected.is_null()).then_some(&expected)
        );
    }
}

async fn failed_prompt(failure: Option<TurnFailure>) -> Value {
    let (input, _commands) = mpsc::unbounded_channel();
    let replies = Replies::new(input);
    let (completion, result) = oneshot::channel();
    replies.prompts.lock().insert(
        "s1".into(),
        PendingPrompt {
            request_id: "prompt-1".into(),
            accepted: true,
            report_usage: false,
            completion: Some(completion),
            error: None,
            cancellation: tokio_util::sync::CancellationToken::new(),
        },
    );
    // Deliberately localized: classification must never depend on display text.
    replies.event(&json!({"type":"agent_end", "sessionId":"s1", "error":"请求失败，请稍后重试"}));
    let idle = serde_json::to_value(WireEvent {
        session_id: Some("s1".into()),
        event: AgentEvent::AgentIdle {
            outcome: AgentIdleOutcome::Failed,
            failure,
        },
    })
    .unwrap();
    replies.event(&idle);
    assert!(
        replies.prompts.lock()["s1"].completion.is_some(),
        "idle is not terminal for an ACP prompt"
    );
    let mut settled = idle;
    settled["type"] = json!("session_settled");
    replies.event(&settled);
    let error = serde_json::to_value(result.await.unwrap().unwrap_err()).unwrap();
    assert_eq!(error["code"], -32603);
    assert_eq!(error["message"], "请求失败，请稍后重试");
    error
}

#[tokio::test]
async fn stream_interruption_reports_stable_network_diagnostics_without_changing_summary() {
    for (phase, diagnostic) in [
        (
            Some(LlmErrorStage::Connect),
            "network error: unable to connect to the model provider",
        ),
        (
            Some(LlmErrorStage::Send),
            "network error: error sending request to the model provider",
        ),
        (
            Some(LlmErrorStage::ReadTimeout),
            "network error: i/o timeout waiting for the model provider",
        ),
        (
            Some(LlmErrorStage::BodyRead),
            "network error: model provider stream disconnected",
        ),
        (
            Some(LlmErrorStage::IdleTimeout),
            "network error: model provider stream disconnected",
        ),
        (None, "network error: model provider stream disconnected"),
    ] {
        let error = failed_prompt(Some(TurnFailure {
            kind: LlmFailureKind::StreamInterrupted,
            phase,
        }))
        .await;
        assert_eq!(error["data"], diagnostic);
    }
}

#[tokio::test]
async fn http_account_and_unclassified_failures_are_never_disguised_as_network_errors() {
    for kind in [
        LlmFailureKind::RateLimit,
        LlmFailureKind::UpstreamTransient,
        LlmFailureKind::Authentication,
        LlmFailureKind::Billing,
        LlmFailureKind::Unknown,
    ] {
        let error = failed_prompt(Some(TurnFailure {
            kind,
            phase: Some(LlmErrorStage::Send),
        }))
        .await;
        assert!(error.get("data").is_none(), "{error}");
    }
    assert!(failed_prompt(None).await.get("data").is_none());
}
