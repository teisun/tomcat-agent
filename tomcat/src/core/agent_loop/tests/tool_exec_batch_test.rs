//! # F2 批量工具端到端小测（read `paths` / edit `files`）
//!
//! 和 `tool_exec_dedup_test` 一样跑真实 `DefaultPrimitiveExecutor` + tempdir，不用 mock ——
//! 批量的价值全在「预算怎么裁、失败怎么隔离、stamp 有没有跟上」这些真实文件系统行为上，
//! mock 掉就什么都验不到了。
//!
//! 用例清单：
//! - read：顺序与分段标注、预算用尽后标 SKIPPED 并给续读提示、`path`/`paths` 互斥
//! - edit：全量预检一次报全、部分落盘、文件内原子、落盘后刷新 ReadStamp

use std::sync::Arc;

use crate::core::agent_loop::tool_exec::execute_tool_full;
use crate::core::agent_loop::types::SubagentType;
use crate::core::agent_loop::ToolCallInfo;
use crate::core::permission::{
    DefaultPermissionGate, GateConfig, PathRule, PathRuleMode, PermissionDecision, SessionGrants,
};
use crate::core::tools::contract::confirmation::{DenyAllConfirmation, UserConfirmationProvider};
use crate::core::tools::pipeline::read_state::ReadFileState;
use crate::core::tools::primitive::{DefaultPrimitiveExecutor, PrimitiveExecutor};
use crate::core::AllowAllConfirmation;
use crate::infra::events::{ToolDisplay, ToolDisplayFileEntry, ToolDisplayFileStatus};
use crate::infra::{PrimitiveConfig, TracingAuditRecorder};

fn make_executor(dir: &std::path::Path) -> Arc<dyn PrimitiveExecutor> {
    executor_with_confirmation(dir, Arc::new(AllowAllConfirmation))
}

fn executor_with_confirmation(
    dir: &std::path::Path,
    confirmation: Arc<dyn UserConfirmationProvider>,
) -> Arc<dyn PrimitiveExecutor> {
    let gate = DefaultPermissionGate::new(
        GateConfig {
            agent_definition_dir: dir.to_path_buf(),
            workspace_roots: vec![],
            agent_trail_readonly_dirs: vec![],
            user_path_rules: vec![],
            user_bash_forbidden: vec![],
            user_bash_approval: vec![],
            auto_confirm: false,
        },
        SessionGrants::new(),
    )
    .into_arc();
    Arc::new(DefaultPrimitiveExecutor::new(
        PrimitiveConfig::default(),
        confirmation,
        Arc::new(TracingAuditRecorder),
        gate,
    ))
}

#[tokio::test]
async fn mode_switch_preserves_order_and_checks_each_call_in_the_live_mode() {
    use super::mocks::{test_binding, MockLlmProvider};
    use crate::core::agent_loop::{AgentLoop, AgentLoopConfig};
    use crate::core::llm::{ChatMessage, StreamEvent};
    use crate::core::plan_runtime::{Answer, AskQuestionResult, MockAskQuestionPanel, PlanRuntime};
    use crate::infra::DefaultEventBus;
    use serde_json::json;
    for (initial_plan, approve, can_write) in [
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("code.rs");
        let original = dir.path().join("existing.rs");
        std::fs::write(&original, "original").unwrap();
        let rt = PlanRuntime::new("mode-batch");
        if initial_plan {
            rt.enter_plan().unwrap();
        }
        rt.attach_ask_question_panel(Arc::new(MockAskQuestionPanel::new(vec![
            AskQuestionResult::answered(vec![Answer {
                question_id: "mode-switch".into(),
                option_ids: vec![if approve { "switch" } else { "stay" }.into()],
                custom_text: None,
                skipped: false,
                picked_recommended: false,
            }]),
        ])));
        let calls = [
            (
                "mode_switch",
                json!({"mode": if initial_plan {"chat"} else {"plan"}}),
            ),
            ("write", json!({"path":target, "content":"written"})),
            ("read", json!({"path":original})),
        ];
        let mut stream = calls
            .into_iter()
            .enumerate()
            .map(|(index, (name, args))| {
                Ok(StreamEvent::ToolCallDelta {
                    index: index as u32,
                    id: Some(format!("call-{index}")),
                    name: Some(name.into()),
                    arguments_delta: Some(args.to_string()),
                })
            })
            .collect::<Vec<_>>();
        stream.push(Ok(StreamEvent::FinishReason {
            reason: "tool_calls".into(),
        }));
        let llm = Arc::new(MockLlmProvider::new(vec![
            stream,
            vec![
                Ok(StreamEvent::ContentDelta {
                    delta: "done".into(),
                }),
                Ok(StreamEvent::FinishReason {
                    reason: "stop".into(),
                }),
            ],
        ]));
        let mut agent = AgentLoop::new(
            test_binding(llm, "gpt-4"),
            make_executor(dir.path()),
            Arc::new(DefaultEventBus::new()),
            AgentLoopConfig {
                session_id: "mode-batch".into(),
                plan_runtime: Some(rt.clone()),
                ..Default::default()
            },
            Default::default(),
        );
        let out = agent
            .run(vec![ChatMessage::user("switch modes then write and read")])
            .await
            .unwrap();
        assert_eq!(target.exists(), can_write);
        assert!(rt.active_plan().is_none());
        let write_result = out
            .new_messages
            .iter()
            .find(|m| m.tool_call_id.as_deref() == Some("call-1"))
            .unwrap();
        assert_eq!(
            write_result
                .text_content()
                .unwrap()
                .contains("In PLAN mode"),
            !can_write
        );
        assert!(out
            .new_messages
            .iter()
            .any(|m| m.tool_call_id.as_deref() == Some("call-2")
                && m.text_content()
                    .is_some_and(|text| text.contains("original"))));
    }
}

#[tokio::test]
async fn native_plan_paths_follow_session_and_share_authorization() {
    use crate::core::plan_runtime::file_store::read_plan;
    use crate::core::plan_runtime::{InteractionPolicy, PlanReviewPolicy, PlanRuntime};
    use serde_json::json;
    let root = tempfile::tempdir().unwrap();
    let cwd = crate::infra::platform::canonicalize(root.path()).unwrap();
    let file = cwd.join("docs/custom.plan.md");
    let denied = cwd.join("denied/blocked.plan.md");
    let gate = DefaultPermissionGate::new(
        GateConfig {
            agent_definition_dir: cwd.clone(),
            workspace_roots: vec![],
            agent_trail_readonly_dirs: vec![],
            user_path_rules: vec![PathRule::new(
                denied.to_string_lossy(),
                PathRuleMode::Readonly,
            )],
            user_bash_forbidden: vec![],
            user_bash_approval: vec![],
            auto_confirm: false,
        },
        SessionGrants::new(),
    )
    .into_arc();
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(
        DefaultPrimitiveExecutor::new(
            PrimitiveConfig::default(),
            Arc::new(AllowAllConfirmation),
            Arc::new(TracingAuditRecorder),
            gate,
        )
        .with_session_cwd(cwd.clone()),
    );
    let rt = PlanRuntime::new("create");
    for role in [
        SubagentType::Worker,
        SubagentType::PlanReviewer,
        SubagentType::CodeReviewer,
        SubagentType::Explorer,
        SubagentType::Verifier,
    ] {
        let out = execute_tool_full(
            &primitive,
            &None,
            &None,
            None,
            None,
            None,
            None,
            Some(&rt),
            None,
            role,
            &Default::default(),
            &make_tc("mode_switch", json!({"mode":"plan"})),
            None,
            None,
        )
        .await;
        assert!(out.is_error, "{role:?} cannot change the parent mode");
    }
    rt.enter_plan().unwrap();
    rt.set_interaction_policy(InteractionPolicy {
        review: PlanReviewPolicy::Skip,
        ..Default::default()
    });
    let call = |rt: Arc<PlanRuntime>, tc: ToolCallInfo| {
        let primitive = primitive.clone();
        async move {
            execute_tool_full(
                &primitive,
                &None,
                &None,
                None,
                None,
                None,
                None,
                Some(&rt),
                None,
                SubagentType::User,
                &tokio_util::sync::CancellationToken::new(),
                &tc,
                None,
                None,
            )
            .await
        }
    };
    let create = |path: &str| {
        make_tc(
            "create_plan",
            json!({"goal":"external", "draft":"original", "path": path,
        "todos":[{"id":"work", "content":"before"}]}),
        )
    };
    let rejected = call(rt.clone(), create("denied/blocked.plan.md")).await;
    assert!(rejected.is_error);
    assert_permission_denied("create_plan", &rejected.model_text);
    assert!(!denied.parent().unwrap().exists() && rt.active_plan().is_none());
    assert!(
        !crate::core::plan_runtime::file_store::lock_path_for(&denied)
            .unwrap()
            .exists()
    );
    let out = call(rt.clone(), create("docs/custom.plan.md")).await;
    assert!(!out.is_error, "{}", out.model_text);
    assert_eq!(rt.active_plan_path(), Some(file.clone()));
    let original = std::fs::read(&file).unwrap();
    assert!(
        call(rt.clone(), create("docs/custom.plan.md"))
            .await
            .is_error
    );
    assert_eq!(std::fs::read(&file).unwrap(), original);
    let out = call(rt.clone(), create("nested/plans/")).await;
    assert!(!out.is_error, "{}", out.model_text);
    let plan = rt.active_plan().unwrap();
    assert_eq!(
        plan.path,
        cwd.join(format!("nested/plans/{}.plan.md", plan.id))
    );
    let out = call(rt.clone(), make_tc("update_plan", json!({"path":"docs/custom.plan.md", "ops":[{"kind":"upsert","id":"work","content":"after"}]}))).await;
    assert!(!out.is_error, "{}", out.model_text);
    assert_eq!(
        read_plan(&file).unwrap().frontmatter.todos[0].content,
        "after"
    );
    let review = |path: &'static str| {
        let primitive = primitive.clone();
        let rt = rt.clone();
        let file = file.clone();
        async move {
            crate::core::agent_loop::tool_exec::execute_tool_full_with_policy_and_connectors(
                &primitive, "review", &None, &None, &None, None, None, None, None, None,
                Some(&rt), None, None, None, SubagentType::PlanReviewer, false, &Default::default(),
                &make_tc("update_plan", json!({"path": path, "ops":[{"kind":"upsert","id":"work","content":"reviewed"}]})),
                None, None, None, None, Some(&file),
            ).await
        }
    };
    assert!(!review("docs/custom.plan.md").await.is_error);
    assert_eq!(
        read_plan(&file).unwrap().frontmatter.todos[0].content,
        "reviewed"
    );
    let sibling = cwd.join("docs/other.plan.md");
    std::fs::copy(&file, &sibling).unwrap();
    let original = std::fs::read(&sibling).unwrap();
    assert!(review("docs/other.plan.md").await.is_error);
    assert_eq!(std::fs::read(&sibling).unwrap(), original);
    let next = PlanRuntime::new_with_session_id("resume", "fresh");
    let out = call(
        next.clone(),
        make_tc("start_plan", json!({"path":"docs/custom.plan.md"})),
    )
    .await;
    assert!(!out.is_error, "{}", out.model_text);
    assert_eq!(next.active_plan_path(), Some(file.clone()));
    assert!(next.executing_plan_id().is_some());
    let executing = std::fs::read(&file).unwrap();
    let edit = |path: &std::path::Path| {
        make_tc(
            "edit",
            json!({
                "path":path, "edits":[{"old_content":"original", "new_content":"revised"}]
            }),
        )
    };
    let state = Arc::new(ReadFileState::new());
    for path in [&file, &sibling] {
        seed_read(&primitive, &state, path).await;
    }
    let revise = |tc: ToolCallInfo| {
        let rt = next.clone();
        let primitive = primitive.clone();
        let state = state.clone();
        async move {
            execute_tool_full(
                &primitive,
                &None,
                &None,
                Some(&state),
                None,
                None,
                None,
                Some(&rt),
                None,
                SubagentType::User,
                &Default::default(),
                &tc,
                None,
                None,
            )
            .await
        }
    };
    next.set_interaction_policy(InteractionPolicy {
        mode_switch: crate::core::plan_runtime::ModeSwitchPolicy::Auto,
        ..Default::default()
    });
    for mode in ["chat", "plan"] {
        let switched = call(next.clone(), make_tc("mode_switch", json!({"mode":mode}))).await;
        assert!(!switched.is_error && next.mode().as_str() == mode);
        let denied = revise(edit(&file)).await;
        assert!(
            denied.is_error && denied.model_text.contains("update_plan"),
            "{}",
            denied.model_text
        );
        assert_eq!(std::fs::read(&file).unwrap(), executing);
    }
    let edited = revise(edit(&sibling)).await;
    assert!(!edited.is_error, "{}", edited.model_text);
    assert!(read_plan(&sibling).unwrap().body.contains("revised"));
    assert_eq!(next.active_plan_path(), Some(file.clone()));
    assert!(next.executing_plan_id().is_some());
    assert_eq!(
        std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
        2
    );
}

fn assert_permission_denied(name: &str, message: &str) {
    let prefix = crate::infra::i18n::tr("error.prefix.permission", &[]);
    let reason = message.strip_prefix(&format!("{name} failed: {prefix}: "));
    assert!(reason.is_some_and(|s| !s.trim().is_empty()), "{message}");
    assert!(!message.contains("Internal error"), "{message}");
}

#[tokio::test]
async fn plan_authorization_cancelled_while_waiting_never_reaches_the_store() {
    use crate::core::plan_runtime::{file_store::lock_path_for, PlanRuntime};
    use crate::core::tools::primitive::PrimitiveOperation;
    use tokio_util::sync::CancellationToken;

    struct CancelOnPrompt(CancellationToken);
    #[async_trait::async_trait]
    impl UserConfirmationProvider for CancelOnPrompt {
        async fn confirm(
            &self,
            _: PrimitiveOperation,
            _: &str,
            _: &str,
        ) -> Result<bool, crate::infra::error::AppError> {
            self.0.cancel();
            std::future::pending().await
        }
    }

    let root = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    let executor = executor_with_confirmation(
        &root.path().join("definition"),
        Arc::new(CancelOnPrompt(cancel.clone())),
    );
    let rt = PlanRuntime::new("cancel-authorization");
    rt.enter_plan().unwrap();
    let path = root.path().join("external/new.plan.md");
    let call = make_tc(
        "create_plan",
        serde_json::json!({
            "path":path, "goal":"test", "draft":"draft", "todos":[{"id":"t1","content":"step"}]
        }),
    );
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        execute_tool_full(
            &executor,
            &None,
            &None,
            None,
            None,
            None,
            None,
            Some(&rt),
            None,
            SubagentType::User,
            &cancel,
            &call,
            None,
            None,
        ),
    )
    .await
    .expect("authorization should stop on cancellation");
    assert!(out.is_error && cancel.is_cancelled());
    assert_eq!(
        out.model_text,
        "create_plan failed: cancelled before writing"
    );
    assert!(!path.parent().unwrap().exists());
    assert!(!lock_path_for(&path).unwrap().exists());
    assert!(rt.active_plan().is_none());
}

#[tokio::test]
async fn update_plan_respects_explicit_denied_path() {
    assert_plan_path_rule(Some(PathRuleMode::Deny), true, true).await;
}

#[tokio::test]
async fn update_plan_respects_explicit_readonly_path() {
    assert_plan_path_rule(Some(PathRuleMode::Readonly), true, true).await;
}

#[tokio::test]
async fn update_plan_allows_authorized_external_path_without_another_confirmation() {
    assert_plan_path_rule(None, true, false).await;
}

#[tokio::test]
async fn update_plan_refuses_unknown_scope_when_permission_is_declined() {
    assert_plan_path_rule(None, false, false).await;
}

#[tokio::test]
async fn update_plan_uses_existing_permission_grant_for_unknown_scope() {
    assert_plan_path_rule(None, false, true).await;
}

async fn assert_plan_path_rule(mode: Option<PathRuleMode>, in_scope: bool, consent: bool) {
    assert_named_plan_path_rule("update_plan", SubagentType::User, mode, in_scope, consent).await;
}

#[tokio::test]
async fn start_plan_respects_native_permission_and_subagent_boundaries() {
    for (mode, in_scope, consent) in [
        (Some(PathRuleMode::Deny), true, true),
        (Some(PathRuleMode::Readonly), true, true),
        (None, true, false),
        (None, false, false),
        (None, false, true),
    ] {
        assert_named_plan_path_rule("start_plan", SubagentType::User, mode, in_scope, consent)
            .await;
    }
    for subagent in [
        SubagentType::PlanReviewer,
        SubagentType::CodeReviewer,
        SubagentType::Verifier,
        SubagentType::Explorer,
    ] {
        assert_named_plan_path_rule("start_plan", subagent, None, true, true).await;
    }
}

async fn assert_named_plan_path_rule(
    name: &str,
    subagent: SubagentType,
    mode: Option<PathRuleMode>,
    in_scope: bool,
    consent: bool,
) {
    use crate::core::plan_runtime::file_store::read_plan;
    use crate::core::plan_runtime::PlanRuntime;
    use crate::core::tools::primitive::PrimitiveOperation;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("guarded.plan.md");
    let original = "---\nplan_id: guarded\ngoal: fixture\nstate: planning\ncreated_at: 2026-01-01T00:00:00Z\nschema_version: 1\ntodos:\n- id: t1\n  content: original\n  status: pending\n---\n## Plan\nfixture body\n";
    std::fs::write(&path, original).unwrap();
    let gate = DefaultPermissionGate::new(
        GateConfig {
            agent_definition_dir: if in_scope {
                dir.path().to_path_buf()
            } else {
                dir.path().join("definition")
            },
            workspace_roots: vec![],
            agent_trail_readonly_dirs: vec![],
            user_path_rules: mode
                .map(|mode| PathRule::new(path.to_string_lossy(), mode))
                .into_iter()
                .collect(),
            user_bash_forbidden: vec![],
            user_bash_approval: vec![],
            auto_confirm: false,
        },
        SessionGrants::new(),
    )
    .into_arc();
    let decision = gate
        .check(PrimitiveOperation::Write, &path.to_string_lossy())
        .unwrap();
    assert!(match decision {
        PermissionDecision::Deny { .. } => mode.is_some(),
        PermissionDecision::Allow { .. } => mode.is_none() && in_scope,
        PermissionDecision::NeedConfirm { .. } => mode.is_none() && !in_scope,
    });
    let confirmation: Arc<dyn UserConfirmationProvider> = if consent {
        Arc::new(AllowAllConfirmation)
    } else {
        Arc::new(DenyAllConfirmation)
    };
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(DefaultPrimitiveExecutor::new(
        PrimitiveConfig::default(),
        confirmation,
        Arc::new(TracingAuditRecorder),
        gate,
    ));
    let state = Arc::new(ReadFileState::new());
    if in_scope {
        let ordinary_read = run(
            &primitive,
            &state,
            &make_tc("read", serde_json::json!({"path": path})),
        )
        .await;
        assert_eq!(ordinary_read.is_error, mode == Some(PathRuleMode::Deny));
    }

    let runtime = PlanRuntime::new("guard-session");
    runtime.bind_plan_file_for_test(path.clone());
    let call = if name == "start_plan" {
        make_tc(name, serde_json::json!({"plan_id": "guarded"}))
    } else {
        make_tc(
            name,
            serde_json::json!({"path": path, "ops": [{"kind": "upsert", "id": "t1", "content": "must not be written"}]}),
        )
    };
    let outcome = execute_tool_full(
        &primitive,
        &None,
        &None,
        Some(&state),
        None,
        None,
        None,
        Some(&runtime),
        None,
        subagent,
        &tokio_util::sync::CancellationToken::new(),
        &call,
        None,
        None,
    )
    .await;
    if mode.is_none() && (in_scope || consent) && subagent == SubagentType::User {
        assert!(
            !outcome.is_error,
            "authorized update failed: {}",
            outcome.model_text
        );
        let saved = read_plan(&path).unwrap();
        if name == "start_plan" {
            assert_eq!(
                saved.frontmatter.state,
                crate::core::plan_runtime::file_store::PlanFileState::Executing
            );
            assert_eq!(runtime.executing_plan_id().as_deref(), Some("guarded"));
            assert!(matches!(outcome.display, Some(ToolDisplay::Plan { .. })));
        } else {
            assert_eq!(saved.frontmatter.todos[0].content, "must not be written");
        }
        assert!(saved.body.contains("fixture body"));
    } else {
        assert!(
            outcome.is_error && std::fs::read_to_string(&path).unwrap() == original,
            "native {name} bypassed {mode:?} / {subagent:?}: {}",
            outcome.model_text
        );
        if subagent == SubagentType::User {
            assert_permission_denied(name, &outcome.model_text);
        }
        assert!(runtime.executing_plan_id().is_none());
        assert!(
            !crate::core::plan_runtime::file_store::lock_path_for(&path)
                .unwrap()
                .exists(),
            "rejection must precede even lock-file creation"
        );
    }
}

fn make_tc(name: &str, args: serde_json::Value) -> ToolCallInfo {
    ToolCallInfo {
        id: format!("tc-{name}"),
        name: name.to_string(),
        arguments: args.to_string(),
    }
}

async fn run(
    primitive: &Arc<dyn PrimitiveExecutor>,
    state: &Arc<ReadFileState>,
    tc: &ToolCallInfo,
) -> crate::core::agent_loop::tool_exec::ToolExecOutcome {
    execute_tool_full(
        primitive,
        &None,
        &None,
        Some(state),
        None,
        None,
        None,
        None,
        None,
        SubagentType::User,
        &tokio_util::sync::CancellationToken::new(),
        tc,
        None,
        None,
    )
    .await
}

fn files_display(
    outcome: &crate::core::agent_loop::tool_exec::ToolExecOutcome,
) -> Vec<ToolDisplayFileEntry> {
    match outcome.display.as_ref() {
        Some(ToolDisplay::Files { files, .. }) => files.clone(),
        other => panic!("expected a Files display, got {other:?}"),
    }
}

fn status_of(entries: &[ToolDisplayFileEntry], suffix: &str) -> Option<ToolDisplayFileStatus> {
    entries
        .iter()
        .find(|e| e.file.ends_with(suffix))
        .unwrap_or_else(|| panic!("no entry ending in {suffix} among {entries:?}"))
        .status
}

// ---------------------------------------------------------------- batch read

#[tokio::test]
async fn windowed_and_truncated_reads_hash_only_the_returned_view_and_still_reject_stale_edits() {
    use crate::core::tools::pipeline::read_state::hash_content;
    use crate::core::tools::primitive::ReadResult;
    let dir = tempfile::tempdir().unwrap();
    let root = crate::infra::platform::canonicalize(dir.path()).unwrap();
    let path = root.join("large.log");
    let primitive = make_executor(&root);
    let original = format!("target\n{}", "filler\n".repeat(20_000));
    for windowed in [true, false] {
        std::fs::write(&path, &original).unwrap();
        let state = Arc::new(ReadFileState::new());
        let (offset, limit) = if windowed {
            (Some(2), Some(1))
        } else {
            (None, None)
        };
        let outcome = run(&primitive, &state, &make_tc("read", serde_json::json!({
            "path": path, "offset": offset, "limit": limit, "line_numbers": false, "hashline": false
        }))).await;
        assert!(!outcome.is_error, "{}", outcome.model_text);
        let ReadResult::Text(view) = primitive
            .read(path.to_str().unwrap(), offset, limit, false, false, "agent")
            .await
            .unwrap()
        else {
            panic!("text view")
        };
        let stamp = state.get(&path).expect("read stamp");
        assert!(view.truncated);
        assert_eq!(
            stamp.content_hash,
            hash_content(view.content.as_bytes()),
            "a partial view must not hash unread file bytes"
        );
        assert_ne!(stamp.content_hash, hash_content(original.as_bytes()));
        let updated = format!("{original}external edit\n");
        std::fs::write(&path, &updated).unwrap();
        let edit = run(
            &primitive,
            &state,
            &make_tc(
                "edit",
                serde_json::json!({
                    "path": path, "old_content": "target", "new_content": "overwritten"
                }),
            ),
        )
        .await;
        assert!(edit.model_text.contains("Stale"), "{}", edit.model_text);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), updated);
    }
}

#[tokio::test]
async fn batch_read_keeps_request_order_and_labels_each_section() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(root.join(name), format!("content of {name}\n")).unwrap();
    }
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());

    let tc = make_tc(
        "read",
        serde_json::json!({
            "paths": [
                { "path": root.join("c.txt").to_string_lossy() },
                { "path": root.join("a.txt").to_string_lossy() },
                { "path": root.join("b.txt").to_string_lossy() },
            ],
            "line_numbers": false
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(!outcome.is_error, "batch read should succeed");

    let text = &outcome.model_text;
    let c = text.find("content of c.txt").expect("c present");
    let a = text.find("content of a.txt").expect("a present");
    let b = text.find("content of b.txt").expect("b present");
    assert!(c < a && a < b, "sections must follow request order: {text}");
    assert!(text.contains("[1/3]") && text.contains("[2/3]") && text.contains("[3/3]"));

    let entries = files_display(&outcome);
    assert_eq!(entries.len(), 3);
    assert!(entries[0].file.ends_with("c.txt"));
    assert!(
        entries.iter().all(|e| e.range.is_some()),
        "each read entry carries its line range: {entries:?}"
    );
    assert_eq!(
        state.len(),
        3,
        "every file in the batch gets its own read stamp"
    );
}

#[tokio::test]
async fn batch_read_marks_overflow_entries_skipped_with_resume_hint() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    // 第一个文件就足以吃光 128 KiB 预算，后面两个必须被显式跳过而不是静默丢掉。
    let big: String = (0..2000)
        .map(|i| format!("{i:0>99}\n"))
        .collect::<Vec<_>>()
        .concat();
    std::fs::write(root.join("big.txt"), &big).unwrap();
    std::fs::write(root.join("small.txt"), "small\n").unwrap();
    std::fs::write(root.join("tiny.txt"), "tiny\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());

    let tc = make_tc(
        "read",
        serde_json::json!({
            "paths": [
                { "path": root.join("big.txt").to_string_lossy() },
                { "path": root.join("small.txt").to_string_lossy(), "offset": 1 },
                { "path": root.join("tiny.txt").to_string_lossy() },
            ],
            "line_numbers": false
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(!outcome.is_error);

    assert!(outcome
        .model_text
        .contains("SKIPPED: output budget exhausted"));
    assert!(
        outcome.model_text.contains("offset=1"),
        "skipped entry must hand back a resume call that keeps its window: {}",
        outcome.model_text
    );

    let entries = files_display(&outcome);
    assert_eq!(status_of(&entries, "big.txt"), None);
    assert_eq!(
        status_of(&entries, "small.txt"),
        Some(ToolDisplayFileStatus::Skipped)
    );
    assert_eq!(
        status_of(&entries, "tiny.txt"),
        Some(ToolDisplayFileStatus::Skipped)
    );
    assert!(entries
        .iter()
        .filter(|e| e.status == Some(ToolDisplayFileStatus::Skipped))
        .all(|e| e.note.as_deref().is_some_and(|n| n.contains("resume:"))));
}

#[tokio::test]
async fn batch_read_reports_per_file_failure_without_failing_the_batch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("ok.txt"), "ok\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());

    let tc = make_tc(
        "read",
        serde_json::json!({
            "paths": [
                { "path": root.join("missing.txt").to_string_lossy() },
                { "path": root.join("ok.txt").to_string_lossy() },
            ],
            "line_numbers": false
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(!outcome.is_error, "one bad path must not sink the batch");
    assert!(outcome.model_text.contains("FAILED"));
    assert!(outcome.model_text.contains("ok"));

    let entries = files_display(&outcome);
    assert_eq!(
        status_of(&entries, "missing.txt"),
        Some(ToolDisplayFileStatus::Failed)
    );
    assert_eq!(status_of(&entries, "ok.txt"), None);
}

/// 顶层 `path` 与 `paths` 同时给出时按「都要」处理，不罚一次往返。
///
/// 实测里模型会把批量的第一个文件顺手也填进单文件槽位（重复），偶尔也会填一个批量
/// 里没有的文件（多出来的）。两种都不是意图冲突，而读又没有副作用。
#[tokio::test]
async fn batch_read_merges_a_stray_top_level_path_instead_of_rejecting() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("a.txt"), "aaa\n").unwrap();
    std::fs::write(root.join("b.txt"), "bbb\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());

    let duplicate = run(
        &primitive,
        &state,
        &make_tc(
            "read",
            serde_json::json!({
                "path": root.join("a.txt").to_string_lossy(),
                "paths": [{ "path": root.join("a.txt").to_string_lossy() }],
                "line_numbers": false
            }),
        ),
    )
    .await;
    assert!(!duplicate.is_error, "{}", duplicate.model_text);
    assert_eq!(files_display(&duplicate).len(), 1, "重复的不该读两遍");

    let extra = run(
        &primitive,
        &state,
        &make_tc(
            "read",
            serde_json::json!({
                "path": root.join("b.txt").to_string_lossy(),
                "paths": [{ "path": root.join("a.txt").to_string_lossy() }],
                "line_numbers": false
            }),
        ),
    )
    .await;
    assert!(!extra.is_error, "{}", extra.model_text);
    let files: Vec<String> = files_display(&extra)
        .iter()
        .map(|e| e.file.clone())
        .collect();
    assert_eq!(files.len(), 2, "多出来的那个不能被丢掉: {files:?}");
    assert!(files[0].ends_with("b.txt"), "{files:?}");
}

// ---------------------------------------------------------------- batch edit

/// 先 read 一遍，拿到 edit 需要的 ReadStamp。
async fn seed_read(
    primitive: &Arc<dyn PrimitiveExecutor>,
    state: &Arc<ReadFileState>,
    path: &std::path::Path,
) {
    let tc = make_tc(
        "read",
        serde_json::json!({ "path": path.to_string_lossy(), "line_numbers": false }),
    );
    let outcome = run(primitive, state, &tc).await;
    assert!(
        !outcome.is_error,
        "seed read failed: {}",
        outcome.model_text
    );
}

/// The public dispatcher must guard every batch target, not just `args.path`.
#[tokio::test]
#[serial_test::serial(env_lock)]
#[allow(clippy::await_holding_lock)] // HOME is process-global; this fixture holds the shared test lock.
async fn batch_edit_enforces_plan_policy_per_target() {
    use crate::core::plan_runtime::PlanRuntime;

    let _home_lock = crate::test_support::home_env_lock().lock().unwrap();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(value) => std::env::set_var("HOME", value),
                None => std::env::remove_var("HOME"),
            }
        }
    }
    let _restore = RestoreHome(std::env::var_os("HOME"));
    std::env::set_var("HOME", home.path());
    let plans = home.path().join(".tomcat/plans");
    std::fs::create_dir_all(&plans).unwrap();
    let plan = plans.join("guard.plan.md");
    let source = home.path().join("source.txt");
    let primitive = make_executor(home.path());

    for (case, subagent, executing) in [
        ("planning", SubagentType::User, false),
        ("reviewer", SubagentType::PlanReviewer, false),
        ("executing", SubagentType::User, true),
    ] {
        for empty_top_path in [false, true] {
            let original_plan = "---\nplan_id: guard\ngoal: guard\nstate: executing\ncreated_at: 2026-01-01T00:00:00Z\nschema_version: 1\ntodos: []\n---\n## Plan\noriginal body\n";
            std::fs::write(&plan, original_plan).unwrap();
            std::fs::write(&source, "original body\n").unwrap();
            let state = Arc::new(ReadFileState::new());
            seed_read(&primitive, &state, &plan).await;
            seed_read(&primitive, &state, &source).await;
            // Reviewer authority must not depend on a parent runtime being supplied.
            let runtime = (subagent == SubagentType::User).then(|| {
                let rt = PlanRuntime::new("guard-session");
                if executing {
                    rt.bind_plan_file_for_test(plan.clone());
                } else {
                    rt.enter_plan().unwrap();
                }
                rt
            });
            let mut args = serde_json::json!({"files": [
                {"path": plan, "edits": [{"old_content": "original body", "new_content": "changed body"}]},
                {"path": source, "edits": [{"old_content": "original body", "new_content": "changed body"}]}
            ]});
            if empty_top_path {
                args["path"] = serde_json::json!("");
            }
            let target = crate::infra::platform::canonicalize(&plan).unwrap();
            let outcome =
                crate::core::agent_loop::tool_exec::execute_tool_full_with_policy_and_connectors(
                    &primitive,
                    "guard-session",
                    &None,
                    &None,
                    &None,
                    Some(&state),
                    None,
                    None,
                    None,
                    None,
                    runtime.as_ref(),
                    None,
                    None,
                    None,
                    subagent,
                    false,
                    &tokio_util::sync::CancellationToken::new(),
                    &make_tc("edit", args),
                    None,
                    None,
                    None,
                    None,
                    (subagent == SubagentType::PlanReviewer).then_some(target.as_path()),
                )
                .await;
            let entries = files_display(&outcome);
            let (allowed, denied) = if executing {
                (&source, &plan)
            } else {
                (&plan, &source)
            };
            assert_eq!(
                status_of(&entries, allowed.file_name().unwrap().to_str().unwrap()),
                Some(ToolDisplayFileStatus::Applied),
                "{case}: {}",
                outcome.model_text
            );
            assert_eq!(
                status_of(&entries, denied.file_name().unwrap().to_str().unwrap()),
                Some(ToolDisplayFileStatus::Failed),
                "{case}: {}",
                outcome.model_text
            );
            assert!(std::fs::read_to_string(allowed)
                .unwrap()
                .contains("changed body"));
            assert_eq!(
                std::fs::read_to_string(denied).unwrap(),
                if executing {
                    original_plan
                } else {
                    "original body\n"
                }
            );
            assert!(
                outcome.model_text.contains("failed without writing: 1"),
                "{}",
                outcome.model_text
            );
        }
    }
}

/// Exercise both project write exceptions through the PLAN-mode dispatcher.
#[tokio::test]
#[serial_test::serial(env_lock)]
#[allow(clippy::await_holding_lock)] // HOME is process-global; this fixture holds the shared test lock.
async fn plan_mode_main_session_may_create_and_edit_project_work_files() {
    use crate::core::plan_runtime::PlanRuntime;

    let _home_lock = crate::test_support::home_env_lock().lock().unwrap();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(value) => std::env::set_var("HOME", value),
                None => std::env::remove_var("HOME"),
            }
        }
    }
    let _restore = RestoreHome(std::env::var_os("HOME"));
    std::env::set_var("HOME", home.path());
    std::fs::create_dir_all(home.path().join(".tomcat/plans")).unwrap();
    // The project lives under the gate's authorized dir, so only the Plan guard decides.
    let project = home.path().join("project");
    std::fs::create_dir_all(project.join("src")).unwrap();
    let source = project.join("src/lib.rs");
    std::fs::write(&source, "original body\n").unwrap();
    let script = project.join(".agents/scripts/probe.py");
    let notes = project.join(".agents/other/investigation/notes.txt");
    let external = project.join("docs/revision.plan.md");
    let primitive = make_executor(home.path());
    let state = Arc::new(ReadFileState::new());

    let runtime = PlanRuntime::new("scripts-session");
    runtime.attach_project_root(project.clone());
    runtime.enter_plan().unwrap();
    let exec = |tc: ToolCallInfo, subagent: SubagentType| {
        let primitive = primitive.clone();
        let state = state.clone();
        let runtime = runtime.clone();
        async move {
            execute_tool_full(
                &primitive,
                &None,
                &None,
                Some(&state),
                None,
                None,
                None,
                Some(&runtime),
                None,
                subagent,
                &tokio_util::sync::CancellationToken::new(),
                &tc,
                None,
                None,
            )
            .await
        }
    };

    // Neither directory exists yet: writing files creates their parent directories.
    for path in [&script, &notes, &external] {
        let written = exec(
            make_tc(
                "write",
                serde_json::json!({"path": path, "content": "original body\n"}),
            ),
            SubagentType::User,
        )
        .await;
        assert!(!written.is_error, "{}", written.model_text);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original body\n");
        seed_read(&primitive, &state, path).await;
    }

    // An Explorer child in the same Plan session gets no exception (it is refused even earlier,
    // by its read-only tool allowlist).
    let explorer = exec(
        make_tc(
            "write",
            serde_json::json!({"path": project.join(".agents/other/x.txt"), "content": "x"}),
        ),
        SubagentType::Explorer,
    )
    .await;
    assert!(explorer.is_error, "{}", explorer.model_text);
    assert!(!project.join(".agents/other/x.txt").exists());

    seed_read(&primitive, &state, &source).await;
    let edited = exec(
        make_tc(
            "edit",
            serde_json::json!({"files": [
                {"path": script, "edits": [{"old_content": "original body", "new_content": "changed body"}]},
                {"path": external, "edits": [{"old_content": "original body", "new_content": "changed body"}]},
                {"path": notes, "edits": [{"old_content": "original body", "new_content": "changed body"}]},
                {"path": source, "edits": [{"old_content": "original body", "new_content": "changed body"}]}
            ]}),
        ),
        SubagentType::User,
    )
    .await;
    let entries = files_display(&edited);
    assert_eq!(
        status_of(&entries, "probe.py"),
        Some(ToolDisplayFileStatus::Applied),
        "{}",
        edited.model_text
    );
    assert_eq!(
        status_of(&entries, "lib.rs"),
        Some(ToolDisplayFileStatus::Failed),
        "{}",
        edited.model_text
    );
    assert!(std::fs::read_to_string(&script)
        .unwrap()
        .contains("changed body"));
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "original body\n");

    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "changed body\n");
    assert_eq!(
        std::fs::read_to_string(&external).unwrap(),
        "changed body\n"
    );
    seed_read(&primitive, &state, &external).await;
    let hash = crate::core::tools::primitive::compute_line_hash("changed body");
    let hashed = exec(
        make_tc(
            "hashline_edit",
            serde_json::json!({"path":external, "edits":[{
                "op":"replace", "pos":format!("1#{hash}"), "lines":"revised\n"
            }]}),
        ),
        SubagentType::User,
    )
    .await;
    assert!(!hashed.is_error, "{}", hashed.model_text);
    assert_eq!(std::fs::read_to_string(&external).unwrap(), "revised\n");
    for path in [&script, &notes, &external] {
        let deleted = exec(
            make_tc("delete", serde_json::json!({"path": path})),
            SubagentType::User,
        )
        .await;
        assert!(
            deleted.is_error && deleted.model_text.contains("In PLAN mode"),
            "{}",
            deleted.model_text
        );
        assert!(path.exists());
    }
}

#[tokio::test]
async fn batch_edit_applies_every_passing_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let one = root.join("one.txt");
    let two = root.join("two.txt");
    std::fs::write(&one, "alpha\nbeta\n").unwrap();
    std::fs::write(&two, "gamma\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());
    seed_read(&primitive, &state, &one).await;
    seed_read(&primitive, &state, &two).await;

    let tc = make_tc(
        "edit",
        serde_json::json!({
            "files": [
                {
                    "path": one.to_string_lossy(),
                    "edits": [
                        { "old_content": "alpha", "new_content": "ALPHA" },
                        { "old_content": "beta", "new_content": "BETA" }
                    ]
                },
                {
                    "path": two.to_string_lossy(),
                    "old_content": "gamma",
                    "new_content": "GAMMA"
                }
            ]
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(!outcome.is_error, "{}", outcome.model_text);
    assert_eq!(std::fs::read_to_string(&one).unwrap(), "ALPHA\nBETA\n");
    assert_eq!(std::fs::read_to_string(&two).unwrap(), "GAMMA\n");

    let entries = files_display(&outcome);
    assert_eq!(entries.len(), 2);
    assert!(entries
        .iter()
        .all(|e| e.status == Some(ToolDisplayFileStatus::Applied)));
    assert!(outcome.model_text.contains("all changes written"));
}

#[tokio::test]
async fn batch_edit_reports_all_precheck_failures_in_one_shot() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let good = root.join("good.txt");
    let unread = root.join("unread.txt");
    let notebook = root.join("nb.ipynb");
    std::fs::write(&good, "keep\n").unwrap();
    std::fs::write(&unread, "untouched\n").unwrap();
    std::fs::write(&notebook, "{}\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());
    seed_read(&primitive, &state, &good).await;

    let tc = make_tc(
        "edit",
        serde_json::json!({
            "files": [
                { "path": unread.to_string_lossy(), "old_content": "untouched", "new_content": "x" },
                { "path": good.to_string_lossy(), "old_content": "keep", "new_content": "KEPT" },
                { "path": notebook.to_string_lossy(), "old_content": "{}", "new_content": "[]" }
            ]
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(!outcome.is_error);

    // 两个失败项在同一次返回里都报出来了，模型不用靠反复试错逐个发现。
    assert!(
        outcome.model_text.contains("NoPriorRead"),
        "{}",
        outcome.model_text
    );
    assert!(
        outcome.model_text.contains("Notebook"),
        "{}",
        outcome.model_text
    );
    // 部分落盘：通过预检的照常写，失败的磁盘内容原样保留。
    assert_eq!(std::fs::read_to_string(&good).unwrap(), "KEPT\n");
    assert_eq!(std::fs::read_to_string(&unread).unwrap(), "untouched\n");
    assert_eq!(std::fs::read_to_string(&notebook).unwrap(), "{}\n");
    assert!(
        outcome.model_text.contains("failed without writing: 2"),
        "结果必须把磁盘状态说死：{}",
        outcome.model_text
    );

    let entries = files_display(&outcome);
    assert_eq!(
        status_of(&entries, "good.txt"),
        Some(ToolDisplayFileStatus::Applied)
    );
    assert_eq!(
        status_of(&entries, "unread.txt"),
        Some(ToolDisplayFileStatus::Failed)
    );
    assert_eq!(
        status_of(&entries, "nb.ipynb"),
        Some(ToolDisplayFileStatus::Failed)
    );
}

#[tokio::test]
async fn batch_edit_is_atomic_within_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let target = root.join("atomic.txt");
    let other = root.join("other.txt");
    std::fs::write(&target, "first\nsecond\n").unwrap();
    std::fs::write(&other, "ok\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());
    seed_read(&primitive, &state, &target).await;
    seed_read(&primitive, &state, &other).await;

    let tc = make_tc(
        "edit",
        serde_json::json!({
            "files": [
                {
                    "path": target.to_string_lossy(),
                    "edits": [
                        { "old_content": "first", "new_content": "FIRST" },
                        { "old_content": "nowhere-to-be-found", "new_content": "boom" }
                    ]
                },
                { "path": other.to_string_lossy(), "old_content": "ok", "new_content": "OK" }
            ]
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;

    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "first\nsecond\n",
        "一个段落匹配失败，这个文件的所有段落都不能落盘"
    );
    assert_eq!(
        std::fs::read_to_string(&other).unwrap(),
        "OK\n",
        "同批的其它文件不受牵连"
    );
    let entries = files_display(&outcome);
    assert_eq!(
        status_of(&entries, "atomic.txt"),
        Some(ToolDisplayFileStatus::Failed)
    );
    assert_eq!(
        status_of(&entries, "other.txt"),
        Some(ToolDisplayFileStatus::Applied)
    );
}

#[tokio::test]
async fn batch_edit_refreshes_read_stamp_so_the_next_edit_is_not_stale() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let target = root.join("twice.txt");
    std::fs::write(&target, "one\ntwo\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());
    seed_read(&primitive, &state, &target).await;

    let first = run(
        &primitive,
        &state,
        &make_tc(
            "edit",
            serde_json::json!({
                "files": [{
                    "path": target.to_string_lossy(),
                    "old_content": "one",
                    "new_content": "ONE"
                }]
            }),
        ),
    )
    .await;
    assert!(!first.is_error, "{}", first.model_text);

    // 没有 F2-c 的 stamp 刷新，这一步会被 Stale 挡下 —— 而改动正是上一步我们自己做的。
    let second = run(
        &primitive,
        &state,
        &make_tc(
            "edit",
            serde_json::json!({
                "files": [{
                    "path": target.to_string_lossy(),
                    "old_content": "two",
                    "new_content": "TWO"
                }]
            }),
        ),
    )
    .await;
    assert!(!second.is_error, "{}", second.model_text);
    assert!(
        !second.model_text.contains("Stale"),
        "落盘后必须刷新 ReadStamp：{}",
        second.model_text
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "ONE\nTWO\n");
}

#[tokio::test]
async fn batch_edit_rejects_duplicate_paths_but_tolerates_a_bare_repeated_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let target = root.join("dup.txt");
    std::fs::write(&target, "a\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());
    seed_read(&primitive, &state, &target).await;

    let dup = run(
        &primitive,
        &state,
        &make_tc(
            "edit",
            serde_json::json!({
                "files": [
                    { "path": target.to_string_lossy(), "old_content": "a", "new_content": "b" },
                    { "path": target.to_string_lossy(), "old_content": "b", "new_content": "c" }
                ]
            }),
        ),
    )
    .await;
    assert!(dup.is_error);
    assert!(
        dup.model_text.contains("appears more than once in files"),
        "{}",
        dup.model_text
    );
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "a\n",
        "入参非法时不能有任何落盘"
    );

    // 顶层只是把 files[0] 的路径又写了一遍，没有带上任何自己的编辑段 —— 意图并不含糊，
    // 照做就是了。真歧义（顶层带着 files 里没有的编辑）另有用例覆盖。
    let repeated_path = run(
        &primitive,
        &state,
        &make_tc(
            "edit",
            serde_json::json!({
                "path": target.to_string_lossy(),
                "files": [{ "path": target.to_string_lossy(), "old_content": "a", "new_content": "b" }]
            }),
        ),
    )
    .await;
    assert!(!repeated_path.is_error, "{}", repeated_path.model_text);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "b\n");
}

// -------------------------------------- strict schema 的空壳字段（真实事故回放）
//
// 走 strict schema 的模型会把它没用到的那套字段也一并填上空值。下面两条用例的入参
// 是 2026-07-27 冒烟里 gpt-5.6-sol 实际发出来的形状：批量编辑连续失败 16 次，全部
// 卡在「`path`/`edits` 与 `files` 互斥」和「files[0] 缺少非空的 `path`」上。
// 形态必须由「内容在哪」决定，而不是由「哪个键出现过」决定。

#[tokio::test]
async fn batch_edit_ignores_the_empty_edits_placeholder_next_to_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let one = root.join("one.txt");
    let two = root.join("two.txt");
    std::fs::write(&one, "alpha\n").unwrap();
    std::fs::write(&two, "gamma\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());
    seed_read(&primitive, &state, &one).await;
    seed_read(&primitive, &state, &two).await;

    let tc = make_tc(
        "edit",
        serde_json::json!({
            "edits": [{ "old_content": "", "new_content": "", "replace_all": false }],
            "new_content": "",
            "old_content": "",
            "files": [
                {
                    "path": one.to_string_lossy(),
                    "edits": [{ "old_content": "alpha", "new_content": "ALPHA", "replace_all": false }],
                    "old_content": "",
                    "new_content": "",
                    "replace_all": false
                },
                {
                    "path": two.to_string_lossy(),
                    "edits": [{ "old_content": "gamma", "new_content": "GAMMA", "replace_all": false }],
                    "old_content": "",
                    "new_content": "",
                    "replace_all": false
                }
            ]
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(!outcome.is_error, "{}", outcome.model_text);
    assert_eq!(std::fs::read_to_string(&one).unwrap(), "ALPHA\n");
    assert_eq!(std::fs::read_to_string(&two).unwrap(), "GAMMA\n");
}

/// 模型把整批编辑原样抄进顶层槽位时不算歧义，照批量做。
///
/// 2026-07-27 冒烟第二次撞上的形状：`files` 里两个文件，顶层 `edits` 是这两段的逐字
/// 拷贝，`path` 填第一个文件。同一个意图写了两遍，不是两套意图。
#[tokio::test]
async fn batch_edit_tolerates_the_top_level_copy_of_the_same_intent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let one = root.join("one.txt");
    let two = root.join("two.txt");
    std::fs::write(&one, "alpha\n").unwrap();
    std::fs::write(&two, "gamma\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());
    seed_read(&primitive, &state, &one).await;
    seed_read(&primitive, &state, &two).await;

    let tc = make_tc(
        "edit",
        serde_json::json!({
            "path": one.to_string_lossy(),
            "edits": [
                { "old_content": "alpha", "new_content": "ALPHA", "replace_all": false },
                { "old_content": "gamma", "new_content": "GAMMA", "replace_all": false }
            ],
            "files": [
                {
                    "path": one.to_string_lossy(),
                    "edits": [{ "old_content": "alpha", "new_content": "ALPHA", "replace_all": false }]
                },
                {
                    "path": two.to_string_lossy(),
                    "edits": [{ "old_content": "gamma", "new_content": "GAMMA", "replace_all": false }]
                }
            ]
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(!outcome.is_error, "{}", outcome.model_text);
    assert_eq!(std::fs::read_to_string(&one).unwrap(), "ALPHA\n");
    assert_eq!(std::fs::read_to_string(&two).unwrap(), "GAMMA\n");
}

/// 顶层真有一段别处没有的编辑时仍然拒绝：edit 会落盘，两套意图必须问清楚。
#[tokio::test]
async fn batch_edit_still_rejects_a_top_level_edit_that_files_does_not_contain() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let one = root.join("one.txt");
    let other = root.join("other.txt");
    std::fs::write(&one, "alpha\n").unwrap();
    std::fs::write(&other, "delta\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());
    seed_read(&primitive, &state, &one).await;
    seed_read(&primitive, &state, &other).await;

    let tc = make_tc(
        "edit",
        serde_json::json!({
            "path": other.to_string_lossy(),
            "old_content": "delta",
            "new_content": "DELTA",
            "files": [{
                "path": one.to_string_lossy(),
                "edits": [{ "old_content": "alpha", "new_content": "ALPHA", "replace_all": false }]
            }]
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(outcome.is_error);
    assert!(
        outcome.model_text.contains("is not present in `files`"),
        "{}",
        outcome.model_text
    );
    assert_eq!(
        std::fs::read_to_string(&one).unwrap(),
        "alpha\n",
        "入参有歧义时不能有任何落盘"
    );
}

/// 模型也会拿字面量 `"placeholder"` 去填它用不到的槽位。
#[tokio::test]
async fn batch_edit_ignores_a_literal_placeholder_segment() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let one = root.join("one.txt");
    std::fs::write(&one, "alpha\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());
    seed_read(&primitive, &state, &one).await;

    let tc = make_tc(
        "edit",
        serde_json::json!({
            "path": "",
            "edits": [{ "old_content": "placeholder", "new_content": "placeholder", "replace_all": false }],
            "files": [{
                "path": one.to_string_lossy(),
                "edits": [{ "old_content": "alpha", "new_content": "ALPHA", "replace_all": false }]
            }]
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(!outcome.is_error, "{}", outcome.model_text);
    assert_eq!(std::fs::read_to_string(&one).unwrap(), "ALPHA\n");
}

#[tokio::test]
async fn single_edit_ignores_the_empty_files_placeholder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let target = root.join("only.txt");
    std::fs::write(&target, "alpha\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());
    seed_read(&primitive, &state, &target).await;

    let tc = make_tc(
        "edit",
        serde_json::json!({
            "path": target.to_string_lossy(),
            "edits": [{ "old_content": "alpha", "new_content": "ALPHA", "replace_all": false }],
            "files": [{
                "path": "",
                "edits": [{ "old_content": "", "new_content": "", "replace_all": false }],
                "old_content": "",
                "new_content": "",
                "replace_all": false
            }]
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(!outcome.is_error, "{}", outcome.model_text);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "ALPHA\n");
}

#[tokio::test]
async fn single_read_ignores_the_empty_paths_placeholder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let file = root.join("solo.txt");
    std::fs::write(&file, "one\ntwo\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());

    let tc = make_tc(
        "read",
        serde_json::json!({
            "path": file.to_string_lossy(),
            "paths": [{ "path": "" }],
            "line_numbers": false
        }),
    );
    let outcome = run(&primitive, &state, &tc).await;
    assert!(!outcome.is_error, "{}", outcome.model_text);
    assert!(outcome.model_text.contains("one"), "{}", outcome.model_text);
}

// ------------------------------------------------------- F3 区间包含与失效

#[tokio::test]
async fn read_dedup_hits_when_the_window_falls_inside_an_earlier_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let file = root.join("wide.txt");
    let body: String = (1..=200).map(|i| format!("line {i}\n")).collect();
    std::fs::write(&file, body).unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());

    let wide = make_tc(
        "read",
        serde_json::json!({
            "path": file.to_string_lossy(), "offset": 100, "limit": 50, "line_numbers": false
        }),
    );
    let first = run(&primitive, &state, &wide).await;
    assert!(first.model_text.contains("line 100"));

    // 更窄的窗口落在已读区间里：内容就在上下文里，不该再读一遍。
    let narrow = make_tc(
        "read",
        serde_json::json!({
            "path": file.to_string_lossy(), "offset": 110, "limit": 10, "line_numbers": false
        }),
    );
    let second = run(&primitive, &state, &narrow).await;
    assert!(
        second.model_text.contains("earlier read covered L100-149"),
        "{}",
        second.model_text
    );

    // 越界的窗口有一半没读过，必须真读。
    let overlapping = make_tc(
        "read",
        serde_json::json!({
            "path": file.to_string_lossy(), "offset": 140, "limit": 30, "line_numbers": false
        }),
    );
    let third = run(&primitive, &state, &overlapping).await;
    assert!(
        third.model_text.contains("line 160"),
        "部分重叠不能命中去重: {}",
        third.model_text
    );
}

#[tokio::test]
async fn read_stamp_dies_with_the_tool_result_it_came_from() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let file = root.join("evicted.txt");
    std::fs::write(&file, "alpha\nbeta\n").unwrap();
    let primitive = make_executor(&root);
    let state = Arc::new(ReadFileState::new());

    let tc = make_tc(
        "read",
        serde_json::json!({ "path": file.to_string_lossy(), "line_numbers": false }),
    );
    run(&primitive, &state, &tc).await;
    assert_eq!(state.len(), 1);

    // 结果被落盘/换成占位符之后，"参考上一次读取结果" 指向的东西已经不存在了。
    assert_eq!(state.invalidate_tool_call(&tc.id), 1);

    let again = run(&primitive, &state, &tc).await;
    assert!(
        again.model_text.contains("alpha"),
        "结果被驱逐后必须真读，而不是回一句和上次一样: {}",
        again.model_text
    );
}
