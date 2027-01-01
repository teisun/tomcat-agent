use super::*;
use serde_json::json;

#[test]
fn replay_skips_superseded_messages_for_all_roles() {
    for mut message in [
        json!({"role": "user", "content": "old request"}),
        json!({"role": "assistant", "content": "old reply", "thinking_text": "old thought"}),
        json!({"role": "tool", "tool_call_id": "call-1", "content": "[pending]"}),
    ] {
        assert!(!history_updates(message.clone()).is_empty(), "{message}");
        message["superseded"] = true.into();
        assert!(history_updates(message.clone()).is_empty(), "{message}");
        if message["role"] != "user" {
            message["turn_failed"] = true.into();
            assert!(history_updates(message.clone()).is_empty(), "{message}");
        }
    }
}

#[test]
fn replay_keeps_only_user_actions_even_after_turn_failure() {
    for failed in [false, true] {
        let mut message = json!({"role": "user", "content": "continue"});
        if failed {
            message["superseded"] = true.into();
            message["turn_failed"] = true.into();
        }

        // Older transcripts omit kind. The same text must survive with or without it.
        assert_user_input(&message);
        for kind in [
            MessageKind::Normal,
            MessageKind::Steering,
            MessageKind::PlanBuild,
        ] {
            message["kind"] = json!(kind);
            assert_user_input(&message);
        }
        for kind in [
            MessageKind::Nudge,
            MessageKind::Signal,
            MessageKind::ToolMedia,
            MessageKind::CompactionSummary,
            MessageKind::EphemeralTail,
        ] {
            message["kind"] = json!(kind);
            assert!(history_updates(message.clone()).is_empty(), "{message}");
        }
    }
}

fn assert_user_input(message: &Value) {
    let updates = json!(history_updates(message.clone()));
    assert_eq!(updates.as_array().unwrap().len(), 1, "{message}");
    assert_eq!(updates[0]["sessionUpdate"], "user_message_chunk");
    assert_eq!(updates[0]["content"]["text"], message["content"]);
}
