use crate::core::plan_runtime::{
    Answer, AskQuestionOutcome, AskQuestionResult, AskQuestionTermination, InteractionPolicy,
    MockAskQuestionPanel, ModeSwitchPolicy, PlanRuntime, PlanStartPolicy, QuestionPolicy,
};
use crate::core::session::AgentMode;
use crate::core::tools::plan_tool::mode_switch::execute;
use serde_json::json;
use std::sync::Arc;

fn choice(id: &str) -> AskQuestionResult {
    AskQuestionResult::answered(vec![Answer {
        question_id: "mode-switch".into(),
        option_ids: vec![id.into()],
        custom_text: None,
        skipped: false,
        picked_recommended: false,
    }])
}

#[tokio::test]
async fn only_explicit_confirmation_changes_mode_and_never_starts_a_plan() {
    let rt = PlanRuntime::new("switch");
    let events = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let recorded = events.clone();
    rt.attach_transcript_appender(Arc::new(move |event| {
        recorded.lock().push(event);
        Ok(())
    }));
    rt.set_interaction_policy(InteractionPolicy {
        start: PlanStartPolicy::Auto,
        questions: QuestionPolicy::Recommended,
        ..Default::default()
    });
    let plan = json!({"mode":"plan"});
    let chat = json!({"mode":"chat"});
    assert_eq!(
        execute(&rt, &plan, Default::default(), None).await.unwrap()["reason"],
        "panel_unavailable"
    );
    for invalid in [
        json!({}),
        json!({"mode":"exec"}),
        json!({"mode":"plan","user_requested":true}),
    ] {
        assert!(execute(&rt, &invalid, Default::default(), None)
            .await
            .is_err());
    }
    for answer in [
        choice("stay"),
        AskQuestionResult::terminal(AskQuestionOutcome::Skipped),
        AskQuestionResult::terminal(AskQuestionOutcome::HostDisconnected),
        AskQuestionResult::terminal(AskQuestionOutcome::CancelledUnknown),
    ] {
        rt.attach_ask_question_panel(Arc::new(MockAskQuestionPanel::new(vec![answer])));
        assert_eq!(
            execute(&rt, &plan, Default::default(), None).await.unwrap()["changed"],
            false
        );
        assert_eq!(rt.mode(), AgentMode::Chat);
    }
    assert!(events.lock().is_empty());
    let panel = Arc::new(MockAskQuestionPanel::new(vec![
        choice("switch"),
        choice("switch"),
    ]));
    rt.attach_ask_question_panel(panel.clone());
    for target in [&plan, &chat] {
        for changed in [true, false] {
            let out = execute(&rt, target, Default::default(), Some("switch"))
                .await
                .unwrap();
            assert_eq!(out["mode"], target["mode"]);
            assert_eq!(out["changed"], changed);
        }
    }
    assert_eq!(panel.remaining(), 0);
    assert_eq!(events.lock().len(), 2);
    assert!(rt.active_plan().is_none());
}

#[tokio::test]
async fn automatic_switch_respects_interrupts_and_commit_failure() {
    let rt = PlanRuntime::new("auto");
    rt.set_interaction_policy(InteractionPolicy {
        mode_switch: ModeSwitchPolicy::Auto,
        ..Default::default()
    });
    assert_eq!(rt.interaction_policy().start, PlanStartPolicy::Ask);
    let stop = AskQuestionTermination::default();
    stop.interrupt();
    let plan = json!({"mode":"plan"});
    assert_eq!(
        execute(&rt, &plan, stop, None).await.unwrap()["changed"],
        false
    );
    execute(&rt, &plan, Default::default(), None).await.unwrap();
    assert_eq!(rt.mode(), AgentMode::Plan);
    rt.attach_transcript_appender(Arc::new(|_| {
        Err(crate::AppError::Config("disk full".into()))
    }));
    assert!(
        execute(&rt, &json!({"mode":"chat"}), Default::default(), None)
            .await
            .is_err()
    );
    assert_eq!(rt.mode(), AgentMode::Plan);
}
