#![allow(clippy::await_holding_lock)]

use std::sync::Arc;

use serial_test::serial;

use super::super::*;
use crate::core::agent_loop::types::SubagentType;

struct UnusedPrimitive;

#[async_trait::async_trait]
impl PrimitiveExecutor for UnusedPrimitive {
    async fn read(
        &self,
        _path: &str,
        _offset: Option<u64>,
        _limit: Option<u64>,
        _line_numbers: bool,
        _hashline: bool,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::ReadResult, AppError> {
        unreachable!("reviewer guard 应在 primitive 之前 short-circuit")
    }
    async fn read_file(&self, _path: &str, _plugin_id: &str) -> Result<String, AppError> {
        unreachable!()
    }
    async fn list_dir(
        &self,
        _path: &str,
        _plugin_id: &str,
    ) -> Result<Vec<crate::core::tools::primitive::DirEntry>, AppError> {
        unreachable!()
    }
    async fn write_file(
        &self,
        _path: &str,
        _content: &str,
        _overwrite: bool,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::WriteFileResult, AppError> {
        unreachable!()
    }
    async fn edit_file(
        &self,
        _path: &str,
        _edits: Vec<crate::core::tools::primitive::EditOperation>,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::EditFileResult, AppError> {
        unreachable!()
    }
    async fn execute_bash(
        &self,
        _command: &str,
        _cwd: Option<&str>,
        _plugin_id: &str,
        _foreground_wait_ms: Option<u64>,
    ) -> Result<crate::core::tools::primitive::BashResult, AppError> {
        unreachable!()
    }
    async fn hashline_edit(
        &self,
        _path: &str,
        _segments: Vec<crate::core::tools::primitive::HashlineSegment>,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::EditFileResult, AppError> {
        unreachable!()
    }
    async fn search_files(
        &self,
        _args: crate::core::tools::primitive::SearchFilesArgs,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::SearchFilesOutput, AppError> {
        unreachable!()
    }
    async fn require_user_confirmation(
        &self,
        _operation: crate::core::tools::primitive::PrimitiveOperation,
        _preview: &str,
        _plugin_id: &str,
    ) -> Result<bool, AppError> {
        unreachable!()
    }
}

struct EditOkPrimitive;

#[async_trait::async_trait]
impl PrimitiveExecutor for EditOkPrimitive {
    async fn read(
        &self,
        _path: &str,
        _offset: Option<u64>,
        _limit: Option<u64>,
        _line_numbers: bool,
        _hashline: bool,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::ReadResult, AppError> {
        unreachable!()
    }
    async fn read_file(&self, _path: &str, _plugin_id: &str) -> Result<String, AppError> {
        Ok("## Goal\n\nupdated smoke\n\n## Notes\n".to_string())
    }
    async fn list_dir(
        &self,
        _path: &str,
        _plugin_id: &str,
    ) -> Result<Vec<crate::core::tools::primitive::DirEntry>, AppError> {
        unreachable!()
    }
    async fn write_file(
        &self,
        _path: &str,
        _content: &str,
        _overwrite: bool,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::WriteFileResult, AppError> {
        unreachable!()
    }
    async fn edit_file(
        &self,
        path: &str,
        _edits: Vec<crate::core::tools::primitive::EditOperation>,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::EditFileResult, AppError> {
        Ok(crate::core::tools::primitive::EditFileResult {
            path: path.to_string(),
            applied: true,
            added: Some(1),
            removed: Some(1),
            diff: None,
            diff_truncated: false,
        })
    }
    async fn execute_bash(
        &self,
        _command: &str,
        _cwd: Option<&str>,
        _plugin_id: &str,
        _foreground_wait_ms: Option<u64>,
    ) -> Result<crate::core::tools::primitive::BashResult, AppError> {
        unreachable!()
    }
    async fn hashline_edit(
        &self,
        _path: &str,
        _segments: Vec<crate::core::tools::primitive::HashlineSegment>,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::EditFileResult, AppError> {
        unreachable!()
    }
    async fn search_files(
        &self,
        _args: crate::core::tools::primitive::SearchFilesArgs,
        _plugin_id: &str,
    ) -> Result<crate::core::tools::primitive::SearchFilesOutput, AppError> {
        unreachable!()
    }
    async fn require_user_confirmation(
        &self,
        _operation: crate::core::tools::primitive::PrimitiveOperation,
        _preview: &str,
        _plugin_id: &str,
    ) -> Result<bool, AppError> {
        unreachable!()
    }
}

#[tokio::test]
async fn todos_dispatch_requires_only_its_own_runtime_and_keeps_role_guards() {
    use crate::core::plan_runtime::todo_runtime::TodosRuntime;
    let dir = tempfile::tempdir().unwrap();
    let todos = Arc::new(TodosRuntime::open(dir.path().into(), "child", None));
    let plan = crate::core::plan_runtime::PlanRuntime::new("parent");
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    let call = ToolCallInfo {
        id: "todos-call".into(),
        name: "todos".into(),
        arguments: serde_json::json!({"draft":"child document"}).to_string(),
    };
    for (todo_runtime, plan_runtime, role, success) in [
        (None, Some(&plan), SubagentType::User, false),
        (Some(&todos), None, SubagentType::User, true),
        (Some(&todos), Some(&plan), SubagentType::PlanReviewer, true),
        (Some(&todos), Some(&plan), SubagentType::CodeReviewer, false),
        (Some(&todos), None, SubagentType::Explorer, true),
    ] {
        let result = execute_tool_full_with_policy(
            &primitive,
            "child",
            &None,
            &None,
            None,
            None,
            None,
            None,
            todo_runtime,
            plan_runtime,
            None,
            role,
            false,
            &tokio_util::sync::CancellationToken::new(),
            &call,
            None,
            None,
        )
        .await;
        assert_eq!(
            !result.is_error, success,
            "{:?}: {}",
            role, result.model_text
        );
        if success {
            let value: serde_json::Value = serde_json::from_str(&result.model_text).unwrap();
            assert_eq!(value["todos_path"], todos.path().to_str().unwrap());
        }
    }
}

#[tokio::test]
async fn reviewer_blocks_non_whitelisted_tool() {
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    let tc = ToolCallInfo {
        id: "tc1".into(),
        name: "bash".into(),
        arguments: "{}".into(),
    };
    let outcome = execute_tool_full(
        &primitive,
        &None,
        &None,
        None,
        None,
        None,
        None,
        None,
        None,
        SubagentType::PlanReviewer,
        &tokio_util::sync::CancellationToken::new(),
        &tc,
        None,
        None,
    )
    .await;
    assert!(outcome.is_error);
    assert!(outcome
        .model_text
        .contains("reviewer sub-Agent may not call"));
}

#[tokio::test]
async fn reviewer_blocks_web_search_tool() {
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    let tc = ToolCallInfo {
        id: "tc_web_search".into(),
        name: "web_search".into(),
        arguments: r#"{"query":"rust tokio tutorial"}"#.into(),
    };
    let outcome = execute_tool_full(
        &primitive,
        &None,
        &None,
        None,
        None,
        None,
        None,
        None,
        None,
        SubagentType::PlanReviewer,
        &tokio_util::sync::CancellationToken::new(),
        &tc,
        None,
        None,
    )
    .await;
    assert!(outcome.is_error);
    assert!(outcome
        .model_text
        .contains("reviewer sub-Agent may not call `web_search`"));
}

#[tokio::test]
async fn code_reviewer_blocks_write_capable_tools() {
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    let tc = ToolCallInfo {
        id: "tc_code_edit".into(),
        name: "edit".into(),
        arguments: r#"{"path":"~/.tomcat/plans/demo.plan.md","old_string":"a","new_string":"b"}"#
            .into(),
    };
    let outcome = execute_tool_full(
        &primitive,
        &None,
        &None,
        None,
        None,
        None,
        None,
        None,
        None,
        SubagentType::CodeReviewer,
        &tokio_util::sync::CancellationToken::new(),
        &tc,
        None,
        None,
    )
    .await;
    assert!(outcome.is_error);
    assert!(outcome
        .model_text
        .contains("allowed: read/search_files/list_dir/bash"));
}

#[tokio::test]
async fn reviewer_blocks_create_plan_subagent() {
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    let tc = ToolCallInfo {
        id: "tc1".into(),
        name: "create_plan".into(),
        arguments: "{}".into(),
    };
    let outcome = execute_tool_full(
        &primitive,
        &None,
        &None,
        None,
        None,
        None,
        None,
        None,
        None,
        SubagentType::PlanReviewer,
        &tokio_util::sync::CancellationToken::new(),
        &tc,
        None,
        None,
    )
    .await;
    assert!(outcome.is_error);
    assert!(outcome
        .model_text
        .contains("reviewer sub-Agent may not call `create_plan`"));
}

#[tokio::test]
async fn verifier_blocks_non_whitelisted_tools() {
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    for (name, arguments) in [
        ("update_plan", "{}"),
        ("web_search", r#"{"query":"rust async"}"#),
        (
            "package_install",
            r#"{"source":"/tmp/never-installs","scope":"agent"}"#,
        ),
        ("write", r#"{"path":"/tmp/demo.txt","content":"hi"}"#),
        (
            "edit",
            r#"{"path":"/tmp/demo.txt","old_string":"a","new_string":"b"}"#,
        ),
    ] {
        let tc = ToolCallInfo {
            id: format!("tc_{name}"),
            name: name.into(),
            arguments: arguments.into(),
        };
        let outcome = execute_tool_full(
            &primitive,
            &None,
            &None,
            None,
            None,
            None,
            None,
            None,
            None,
            SubagentType::Verifier,
            &tokio_util::sync::CancellationToken::new(),
            &tc,
            None,
            None,
        )
        .await;
        assert!(outcome.is_error, "{name} 应被 verifier 白名单拒绝");
        assert!(
            outcome
                .model_text
                .contains(&format!("verifier sub-Agent may not call `{name}`")),
            "{name} 拒绝文案异常: {}",
            outcome.model_text
        );
    }
}

#[test]
fn verifier_allowed_tools_include_web_fetch() {
    let tools = crate::core::plan_runtime::verify::verifier_allowed_tools_with_policy(false);
    assert!(tools.contains(&"web_fetch"));
}

#[tokio::test]
async fn verifier_web_fetch_requires_runtime_after_whitelist() {
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    let tc = ToolCallInfo {
        id: "tc_web_fetch_no_runtime".into(),
        name: "web_fetch".into(),
        arguments: r#"{"url":"https://example.com"}"#.into(),
    };
    let outcome = execute_tool_full(
        &primitive,
        &None,
        &None,
        None,
        None,
        None,
        None,
        None,
        None,
        SubagentType::Verifier,
        &tokio_util::sync::CancellationToken::new(),
        &tc,
        None,
        None,
    )
    .await;

    assert!(outcome.is_error, "未注入 runtime 时应返回结构化错误");
    assert!(
        outcome
            .model_text
            .contains("web_fetch runtime was not supplied"),
        "runtime 缺失文案异常: {}",
        outcome.model_text
    );
}

#[tokio::test]
async fn verifier_web_fetch_succeeds_when_runtime_is_present() {
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = Arc::new(
        crate::core::tools::web_fetch::WebFetchRuntime::new(
            &crate::infra::AppConfig::default(),
            dir.path().join("tool-results"),
        )
        .expect("build web_fetch runtime"),
    );
    runtime.insert_cached_output_for_test(
        "https://example.com/verifier",
        crate::core::tools::web_fetch::WebFetchFormat::Markdown,
        crate::core::tools::web_fetch::types::WebFetchOutput::new(
            "https://example.com/verifier".to_string(),
            200,
            "OK".to_string(),
            "text/html; charset=utf-8".to_string(),
            10,
            "# Verifier".to_string(),
            10,
            3,
            None,
            None,
            false,
            Vec::new(),
        ),
    );
    let tc = ToolCallInfo {
        id: "tc_web_fetch_runtime".into(),
        name: "web_fetch".into(),
        arguments: r#"{"url":"https://example.com/verifier"}"#.into(),
    };
    let outcome = execute_tool_full(
        &primitive,
        &None,
        &None,
        None,
        None,
        Some(&runtime),
        None,
        None,
        None,
        SubagentType::Verifier,
        &tokio_util::sync::CancellationToken::new(),
        &tc,
        None,
        None,
    )
    .await;

    assert!(
        !outcome.is_error,
        "unexpected verifier web_fetch error: {}",
        outcome.model_text
    );
    let value: serde_json::Value =
        serde_json::from_str(&outcome.model_text).expect("valid web_fetch json");
    assert_eq!(value["url"], "https://example.com/verifier");
    assert_eq!(value["result"], "# Verifier");
}

#[tokio::test]
#[serial(env_lock)]
async fn reviewer_edit_precheck_accepts_tilde_plan_path() {
    let _home_lock = crate::test_support::home_env_lock().lock().unwrap();
    let old_home = std::env::var("HOME").ok();
    let temp_home = tempfile::tempdir().unwrap();
    std::env::set_var("HOME", temp_home.path());

    struct HomeGuard(Option<String>);
    impl Drop for HomeGuard {
        fn drop(&mut self) {
            match &self.0 {
                Some(home) => std::env::set_var("HOME", home),
                None => std::env::remove_var("HOME"),
            }
        }
    }
    let _guard = HomeGuard(old_home);

    let plan_id = "reviewer_tilde_smoke";
    let plan_path = crate::core::plan_runtime::file_store::plan_path_for_id(plan_id).unwrap();
    std::fs::create_dir_all(plan_path.parent().unwrap()).unwrap();
    std::fs::write(
        &plan_path,
        "---\nplan_id: reviewer_tilde_smoke\ngoal: smoke\nmode: planning\nschema_version: 1\ntodos: []\n---\n## Goal\n\nsmoke\n\n## Notes\n\nold note\n\n## Todos Board\n\n<!-- todos-board:auto:begin -->\n<!-- todos-board:auto:end -->\n",
    )
    .unwrap();

    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(EditOkPrimitive);
    let tc = ToolCallInfo {
        id: "tc1".into(),
        name: "edit".into(),
        arguments: serde_json::json!({
            "path": format!("~/.tomcat/plans/{plan_id}.plan.md"),
            "old_content": "## Goal\n\nsmoke\n\n## Notes",
            "new_content": "## Goal\n\nupdated smoke\n\n## Notes"
        })
        .to_string(),
    };
    let outcome = crate::core::agent_loop::tool_exec::execute_tool_full_with_policy_and_connectors(
        &primitive,
        "review",
        &None,
        &None,
        &None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        SubagentType::PlanReviewer,
        false,
        &tokio_util::sync::CancellationToken::new(),
        &tc,
        None,
        None,
        None,
        None,
        Some(&crate::infra::platform::canonicalize(&plan_path).unwrap()),
    )
    .await;

    assert!(
        !outcome.is_error,
        "unexpected error: {}",
        outcome.model_text
    );
    assert!(outcome
        .model_text
        .contains("Edited: ~/.tomcat/plans/reviewer_tilde_smoke.plan.md"));
}

#[tokio::test]
async fn explorer_blocks_every_write_and_nesting_tool() {
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    for (name, arguments) in [
        ("write", r#"{"path":"/tmp/demo.txt","content":"hi"}"#),
        (
            "edit",
            r#"{"path":"/tmp/demo.txt","old_string":"a","new_string":"b"}"#,
        ),
        ("update_plan", "{}"),
        ("dispatch_agent", r#"{"tasks":[{"prompt":"nested"}]}"#),
        (
            "package_install",
            r#"{"source":"/tmp/never-installs","scope":"agent"}"#,
        ),
    ] {
        let tc = ToolCallInfo {
            id: format!("tc_{name}"),
            name: name.into(),
            arguments: arguments.into(),
        };
        let outcome = execute_tool_full(
            &primitive,
            &None,
            &None,
            None,
            None,
            None,
            None,
            None,
            None,
            SubagentType::Explorer,
            &tokio_util::sync::CancellationToken::new(),
            &tc,
            None,
            None,
        )
        .await;
        assert!(outcome.is_error, "{name} 应被 explorer 白名单拒绝");
        assert!(
            outcome.model_text.contains(&format!(
                "explorer sub-Agent is read-only and may not call `{name}`"
            )),
            "{name} 拒绝文案异常: {}",
            outcome.model_text
        );
    }
}

#[tokio::test]
async fn package_install_rejects_plan_mode_before_backend_lookup() {
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    let runtime = crate::core::plan_runtime::PlanRuntime::new("install-plan-guard");
    runtime.enter_plan().unwrap();
    let tc = ToolCallInfo {
        id: "tc_install_plan".into(),
        name: "package_install".into(),
        arguments: r#"{"source":"/tmp/never-installs","scope":"agent"}"#.into(),
    };
    let outcome = execute_tool_full(
        &primitive,
        &None,
        &None,
        None,
        None,
        None,
        None,
        Some(&runtime),
        None,
        SubagentType::User,
        &tokio_util::sync::CancellationToken::new(),
        &tc,
        None,
        None,
    )
    .await;

    assert!(outcome.is_error);
    assert!(outcome.model_text.contains("unavailable in Plan mode"));
}

#[tokio::test]
async fn package_install_without_backend_is_a_zero_write_error() {
    let primitive: Arc<dyn PrimitiveExecutor> = Arc::new(UnusedPrimitive);
    let tc = ToolCallInfo {
        id: "tc_install_missing_backend".into(),
        name: "package_install".into(),
        arguments: r#"{"source":"/tmp/never-installs","scope":"agent"}"#.into(),
    };
    let outcome = execute_tool_full(
        &primitive,
        &None,
        &None,
        None,
        None,
        None,
        None,
        None,
        None,
        SubagentType::User,
        &tokio_util::sync::CancellationToken::new(),
        &tc,
        None,
        None,
    )
    .await;

    assert!(outcome.is_error);
    assert!(outcome
        .model_text
        .contains("no installation backend is available for this session"));
}
