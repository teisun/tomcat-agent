use super::common::*;
use crate::core::plan_runtime::panels::{
    Answer, AskQuestionResult, AskQuestionTermination, MockAskQuestionPanel,
};

#[tokio::test]
async fn recommended_policy_uses_option_ids_without_panel_in_both_modes() {
    use crate::core::plan_runtime::{InteractionPolicy, QuestionPolicy};
    for plan_mode in [false, true] {
        let rt = PlanRuntime::new("policy");
        if plan_mode {
            rt.enter_plan().unwrap();
        }
        rt.set_interaction_policy(InteractionPolicy {
            questions: QuestionPolicy::Recommended,
            ..Default::default()
        });
        let captured = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
        let sink = captured.clone();
        rt.attach_transcript_appender(std::sync::Arc::new(move |event| {
            sink.lock().push(event);
            Ok(())
        }));
        let panel = MockAskQuestionPanel::new(vec![AskQuestionResult::answered(vec![])]);
        for count in 1..=4 {
            let questions = (0..count).map(|n| serde_json::json!({
                "id": format!("q{n}"), "prompt": "Choose",
                "options": [{"id":"first","label":"First"}, {"id":"recommended","label":"Second", "recommended":true}]
            })).collect::<Vec<_>>();
            let out = ask_question::execute_for_tool(
                &rt,
                &panel,
                &serde_json::json!({"questions":questions}),
                Default::default(),
                Some("call"),
            )
            .await
            .unwrap();
            assert_eq!(out["answer_source"], "policy_recommended");
            assert_eq!(out["answers"].as_array().unwrap().len(), count);
            assert_eq!(
                out["answers"][0]["option_ids"],
                serde_json::json!(["recommended"])
            );
            assert_eq!(out["answers"][0]["picked_recommended"], true);
            assert_eq!(captured.lock().last().unwrap()["result"], out);
        }
        assert_eq!(panel.remaining(), 1, "policy never asks the panel");
        let mut invalid = good_args();
        invalid["questions"][0]["options"][1]["recommended"] = serde_json::json!(true);
        assert!(
            ask_question::execute(&rt, &panel, &invalid, Default::default())
                .await
                .is_err()
        );
        let termination = AskQuestionTermination::default();
        termination.interrupt();
        let out = ask_question::execute(&rt, &panel, &good_args(), termination)
            .await
            .unwrap();
        assert_eq!(out["outcome"], "interrupted");
        assert!(out.get("answer_source").is_none());
    }
}

#[tokio::test]
async fn ask_question_timeout_is_only_offered_during_execution_and_records_answer_source() {
    use crate::core::plan_runtime::panels::{AskQuestionIdentity, AskQuestionPanel, Question};
    struct Host(bool);
    #[async_trait::async_trait]
    impl AskQuestionPanel for Host {
        async fn ask(&self, _: Vec<Question>, _: AskQuestionTermination) -> AskQuestionResult {
            unreachable!()
        }
        async fn ask_with_identity(
            &self,
            identity: AskQuestionIdentity,
            _: Vec<Question>,
            _: AskQuestionTermination,
        ) -> AskQuestionResult {
            assert_eq!(identity.auto_select, self.0);
            let mut result = AskQuestionResult::answered(vec![Answer {
                question_id: "q1".into(),
                option_ids: vec!["a".into()],
                picked_recommended: true,
                skipped: false,
                custom_text: None,
            }]);
            result.auto_selected = self.0;
            result
        }
    }
    for (planning, executing) in [(false, false), (true, false), (false, true)] {
        let rt = PlanRuntime::new("session");
        if planning {
            rt.enter_plan().unwrap();
        }
        if executing {
            rt.seed_active_plan_for_test("active".into(), PlanFileState::Executing);
        }
        let result = ask_question::execute(&rt, &Host(executing), &good_args(), Default::default())
            .await
            .unwrap();
        assert_eq!(
            result["answer_source"].as_str(),
            executing.then_some("timeout_recommended")
        );
    }
}

fn rt_planning() -> std::sync::Arc<PlanRuntime> {
    let rt = PlanRuntime::new("s1");
    rt.enter_plan().unwrap();
    rt
}

fn good_args() -> serde_json::Value {
    serde_json::json!({
        "questions": [{
            "id": "q1",
            "prompt": "选一个",
            "options": [
                {"id": "a", "label": "A", "recommended": true},
                {"id": "b", "label": "B"}
            ]
        }]
    })
}

#[tokio::test]
async fn ask_question_visible_in_chat() {
    let rt = PlanRuntime::new("s1");
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
        answers: vec![Answer {
            question_id: "q1".into(),
            option_ids: vec!["a".into()],
            custom_text: None,
            skipped: false,
            picked_recommended: true,
        }],
    }]);
    let out = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .expect("CHAT 模式应允许 ask_question");
    assert_eq!(out["cancelled"], false);
}

#[tokio::test]
async fn ask_question_emits_transcript_event_on_answer() {
    let rt = rt_planning();
    let captured = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    {
        let sink = std::sync::Arc::clone(&captured);
        rt.attach_transcript_appender(std::sync::Arc::new(move |extra| {
            sink.lock().push(extra);
            Ok(())
        }));
    }
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
        answers: vec![Answer {
            question_id: "q1".into(),
            option_ids: vec!["a".into()],
            custom_text: None,
            skipped: false,
            picked_recommended: true,
        }],
    }]);

    let out = ask_question::execute_for_tool(
        &rt,
        &panel,
        &good_args(),
        AskQuestionTermination::default(),
        Some("ask-call-1"),
    )
    .await
    .unwrap();
    assert_eq!(out["cancelled"], false);

    let guard = captured.lock();
    assert_eq!(guard.len(), 1, "成功回答应写一条 transcript 自定义事件");
    assert_eq!(
        guard[0]["event"],
        crate::infra::wire::WIRE_PLAN_ASK_QUESTION
    );
    assert_eq!(guard[0]["mode"], "plan");
    assert_eq!(guard[0]["questions"][0]["id"], "q1");
    assert_eq!(guard[0]["result"]["answers"][0]["question_id"], "q1");
    assert_eq!(guard[0]["tool_call_id"], "ask-call-1");
}

#[tokio::test]
async fn ask_question_emits_transcript_event_on_cancelled() {
    let rt = rt_planning();
    let captured = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    {
        let sink = std::sync::Arc::clone(&captured);
        rt.attach_transcript_appender(std::sync::Arc::new(move |extra| {
            sink.lock().push(extra);
            Ok(())
        }));
    }
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        outcome: crate::core::plan_runtime::AskQuestionOutcome::CancelledUnknown,
        answers: vec![],
    }]);

    let out = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .unwrap();
    assert_eq!(out["cancelled"], true);

    let guard = captured.lock();
    assert_eq!(guard.len(), 1, "取消也应写一条 transcript 自定义事件");
    assert_eq!(
        guard[0]["event"],
        crate::infra::wire::WIRE_PLAN_ASK_QUESTION
    );
    assert_eq!(guard[0]["result"]["cancelled"], true);
    assert!(guard[0]["result"]["answers"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn ask_question_answers_skips_and_custom_answers_preserve_execution() {
    let rt = PlanRuntime::new("s1");
    rt.seed_active_plan_for_test("plan_x".into(), PlanFileState::Executing);
    for answer in [
        Answer {
            question_id: "q1".into(),
            option_ids: vec!["a".into()],
            custom_text: None,
            skipped: false,
            picked_recommended: true,
        },
        Answer {
            question_id: "q1".into(),
            option_ids: vec![],
            custom_text: None,
            skipped: true,
            picked_recommended: false,
        },
        Answer {
            question_id: "q1".into(),
            option_ids: vec!["__custom__".into()],
            custom_text: Some("custom answer".into()),
            skipped: false,
            picked_recommended: false,
        },
    ] {
        let panel = MockAskQuestionPanel::new(vec![AskQuestionResult::answered(vec![answer])]);
        let result =
            ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
                .await
                .unwrap();
        assert_eq!(result["outcome"], "answered");
        assert_eq!(rt.executing_plan_id().as_deref(), Some("plan_x"));
    }
    let wrong_panel = MockAskQuestionPanel::new(vec![AskQuestionResult::answered(vec![Answer {
        question_id: "wrong-question".into(),
        option_ids: vec!["a".into()],
        custom_text: None,
        skipped: false,
        picked_recommended: true,
    }])]);
    assert!(ask_question::execute(
        &rt,
        &wrong_panel,
        &good_args(),
        AskQuestionTermination::default()
    )
    .await
    .is_err());
    assert_eq!(rt.executing_plan_id().as_deref(), Some("plan_x"));
}

#[tokio::test]
async fn ask_question_schema_bounds_questions_count() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![]);
    let err = ask_question::execute(
        &rt,
        &panel,
        &serde_json::json!({"questions": []}),
        AskQuestionTermination::default(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ToolError::BadArgs(_)));

    let many: Vec<_> = (0..5)
        .map(|i| {
            serde_json::json!({
                "id": format!("q{i}"),
                "prompt": "x",
                "options": [
                    {"id":"a","label":"A","recommended":true},
                    {"id":"b","label":"B"}
                ]
            })
        })
        .collect();
    let err = ask_question::execute(
        &rt,
        &panel,
        &serde_json::json!({"questions": many}),
        AskQuestionTermination::default(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ToolError::BadArgs(_)));
}

#[tokio::test]
async fn ask_question_schema_bounds_options_count() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![]);
    let args = serde_json::json!({"questions": [{
        "id":"q1","prompt":"x","options":[{"id":"a","label":"A","recommended":true}]
    }]});
    let err = ask_question::execute(&rt, &panel, &args, AskQuestionTermination::default())
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::BadArgs(_)));

    let args = serde_json::json!({"questions": [{
        "id":"q1","prompt":"x","options":[
            {"id":"a","label":"A","recommended":true},
            {"id":"b","label":"B"},
            {"id":"c","label":"C"},
            {"id":"d","label":"D"},
            {"id":"e","label":"E"}
        ]
    }]});
    let err = ask_question::execute(&rt, &panel, &args, AskQuestionTermination::default())
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::BadArgs(_)));
}

#[tokio::test]
async fn ask_question_requires_exactly_one_recommended() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![]);
    let args = serde_json::json!({"questions": [{
        "id":"q1","prompt":"x","options":[
            {"id":"a","label":"A"},
            {"id":"b","label":"B"}
        ]
    }]});
    let err = ask_question::execute(&rt, &panel, &args, AskQuestionTermination::default())
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::BadArgs(_)));

    let args = serde_json::json!({"questions": [{
        "id":"q1","prompt":"x","options":[
            {"id":"a","label":"A","recommended":true},
            {"id":"b","label":"B","recommended":true}
        ]
    }]});
    let err = ask_question::execute(&rt, &panel, &args, AskQuestionTermination::default())
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::BadArgs(_)));
}

#[tokio::test]
async fn ask_question_rejects_reserved_custom_id() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![]);
    let args = serde_json::json!({"questions": [{
        "id":"q1","prompt":"x","options":[
            {"id":"__custom__","label":"X","recommended":true},
            {"id":"b","label":"B"}
        ]
    }]});
    let err = ask_question::execute(&rt, &panel, &args, AskQuestionTermination::default())
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::BadArgs(_)));
}

#[tokio::test]
async fn ask_question_blocks_until_answered() {
    let _g = env_mutex().lock();
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        answers: vec![Answer {
            question_id: "q1".into(),
            option_ids: vec!["a".into()],
            custom_text: None,
            skipped: false,
            picked_recommended: true,
        }],
        outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
    }])
    .with_delay(std::time::Duration::from_millis(80));
    let start = std::time::Instant::now();
    let out = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .unwrap();
    assert!(start.elapsed() >= std::time::Duration::from_millis(70));
    assert_eq!(out["answers"][0]["picked_recommended"], true);
}

#[tokio::test]
async fn ask_question_handles_user_abort_returns_cancelled_not_err() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        answers: vec![],
        outcome: crate::core::plan_runtime::AskQuestionOutcome::CancelledUnknown,
    }]);
    let out = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .unwrap();
    assert_eq!(out["cancelled"], true);
    assert!(out["answers"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn ask_question_first_ctrl_c_returns_interrupted_via_signal() {
    let _g = env_mutex().lock();
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        answers: vec![],
        outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
    }])
    .with_delay(std::time::Duration::from_secs(2));
    let termination = AskQuestionTermination::default();
    let termination_clone = termination.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        termination_clone.interrupt();
    });
    let out = ask_question::execute(&rt, &panel, &good_args(), termination)
        .await
        .unwrap();
    assert_eq!(out["cancelled"], true);
    assert_eq!(out["outcome"], "interrupted");
}

#[tokio::test]
async fn custom_answer_limit_counts_unicode_characters_not_bytes() {
    for glyph in ["a", "中", "🙂"] {
        for (count, allowed) in [(500, true), (501, false)] {
            let text = glyph.repeat(count);
            let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
                auto_selected: false,
                outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
                answers: vec![Answer {
                    question_id: "q1".into(),
                    option_ids: vec!["__custom__".into()],
                    custom_text: Some(text.clone()),
                    skipped: false,
                    picked_recommended: false,
                }],
            }]);
            let out = ask_question::execute(
                &rt_planning(),
                &panel,
                &good_args(),
                AskQuestionTermination::default(),
            )
            .await;
            if allowed {
                assert_eq!(out.unwrap()["answers"][0]["custom_text"], text);
            } else {
                assert!(matches!(out, Err(ToolError::Internal(_))));
            }
        }
    }
}

#[tokio::test]
async fn ask_question_custom_text_required_when_custom_selected() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        answers: vec![Answer {
            question_id: "q1".into(),
            option_ids: vec!["__custom__".into()],
            custom_text: None,
            skipped: false,
            picked_recommended: false,
        }],
        outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
    }]);
    let err = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::Internal(_)));
}

#[tokio::test]
async fn ask_question_custom_text_forbidden_otherwise() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        answers: vec![Answer {
            question_id: "q1".into(),
            option_ids: vec!["a".into()],
            custom_text: Some("不该出现".into()),
            skipped: false,
            picked_recommended: true,
        }],
        outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
    }]);
    let err = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::Internal(_)));
}

#[tokio::test]
async fn ask_question_result_carries_picked_recommended_flag() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        answers: vec![Answer {
            question_id: "q1".into(),
            option_ids: vec!["b".into()],
            custom_text: None,
            skipped: false,
            picked_recommended: false,
        }],
        outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
    }]);
    let out = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .unwrap();
    assert_eq!(out["answers"][0]["picked_recommended"], false);
    assert_eq!(out["answers"][0]["option_ids"][0], "b");
}

#[tokio::test]
async fn ask_question_ui_appends_custom_slot_via_panel_round_trip() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        answers: vec![Answer {
            question_id: "q1".into(),
            option_ids: vec!["__custom__".into()],
            custom_text: Some("free text answer".into()),
            skipped: false,
            picked_recommended: false,
        }],
        outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
    }]);
    let out = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .unwrap();
    assert_eq!(out["answers"][0]["option_ids"][0], "__custom__");
    assert_eq!(out["answers"][0]["custom_text"], "free text answer");
}

#[tokio::test]
async fn ask_question_result_carries_skipped_flag_for_skipped_question() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        answers: vec![Answer {
            question_id: "q1".into(),
            option_ids: vec![],
            custom_text: None,
            skipped: true,
            picked_recommended: false,
        }],
        outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
    }]);
    let out = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .unwrap();
    assert_eq!(out["cancelled"], false);
    assert_eq!(out["answers"][0]["skipped"], true);
    assert_eq!(out["answers"][0]["option_ids"], serde_json::json!([]));
}

#[tokio::test]
async fn ask_question_skipped_answer_rejects_option_ids() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult {
        auto_selected: false,
        answers: vec![Answer {
            question_id: "q1".into(),
            option_ids: vec!["a".into()],
            custom_text: None,
            skipped: true,
            picked_recommended: false,
        }],
        outcome: crate::core::plan_runtime::AskQuestionOutcome::Answered,
    }]);
    let err = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .expect_err("skipped answer should reject option_ids");
    assert!(
        err.to_string().contains("skipped=true"),
        "unexpected error: {err}"
    );
}

fn env_mutex() -> &'static parking_lot::Mutex<()> {
    static M: parking_lot::Mutex<()> = parking_lot::const_mutex(());
    &M
}

#[tokio::test]
async fn ask_question_ignores_removed_timeout_env_and_waits_for_answer() {
    let _g = env_mutex().lock();
    std::env::set_var("TOMCAT_ASK_QUESTION_TIMEOUT_MS", "1");
    std::env::set_var("TOMCAT__ASK_QUESTION__TIMEOUT_MS", "1");
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![AskQuestionResult::answered(vec![Answer {
        question_id: "q1".into(),
        option_ids: vec!["a".into()],
        custom_text: None,
        skipped: false,
        picked_recommended: true,
    }])])
    .with_delay(std::time::Duration::from_millis(80));
    let start = std::time::Instant::now();
    let out = ask_question::execute(&rt, &panel, &good_args(), AskQuestionTermination::default())
        .await
        .unwrap();
    std::env::remove_var("TOMCAT__ASK_QUESTION__TIMEOUT_MS");
    assert!(start.elapsed() >= std::time::Duration::from_millis(70));
    assert_eq!(out["outcome"], "answered");
}

#[tokio::test]
async fn ask_question_duplicate_question_id_rejected() {
    let rt = rt_planning();
    let panel = MockAskQuestionPanel::new(vec![]);
    let args = serde_json::json!({"questions": [
        {"id":"q1","prompt":"x","options":[
            {"id":"a","label":"A","recommended":true},
            {"id":"b","label":"B"}
        ]},
        {"id":"q1","prompt":"y","options":[
            {"id":"a","label":"A","recommended":true},
            {"id":"b","label":"B"}
        ]}
    ]});
    let err = ask_question::execute(&rt, &panel, &args, AskQuestionTermination::default())
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::BadArgs(_)));
}
