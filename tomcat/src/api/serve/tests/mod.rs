//! `serve` 模块单元测试入口。
//!
//! 说明：
//! - 物理位置统一收敛到 `src/api/serve/tests/`
//! - 共享测试夹具继续复用父模块的 `test_support`
//! - 业务源文件不再内联 `#[cfg(test)] mod tests { ... }`

pub(crate) use super::ask_question::*;
pub(crate) use super::commands::*;
pub(crate) use super::control::*;
pub(crate) use super::ndjson::*;
pub(crate) use super::schema::*;
pub(crate) use super::stdin::*;
pub(crate) use super::test_support::*;
pub(crate) use super::types::*;
pub(crate) use super::writer::*;
pub(crate) use super::*;

mod ask_question_test;
mod attachment_test;
mod commands_test;
mod confirmation_test;
mod connection_test;
mod control_test;
mod event_pump_test;
#[path = "../../../../tests/support/fixture_process.rs"]
mod fixture_process;
use fixture_process::fixture_process_alive;
mod instruction_prompt_test;
mod ndjson_test;
mod registry_test;
mod rewind_and_resend_test;
mod schema_test;
mod session_cwd_test;
mod session_delete_test;
mod session_files_test;
mod session_job_test;
mod stdin_test;
mod writer_test;

fn configure_stdio_fixture(work: &std::path::Path) -> std::path::PathBuf {
    let server = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mcp/fake_stdio_server.mjs");
    let pid = work.join("stdio.pid");
    let config = serde_json::json!({"mcpServers": {"fake": {
        "command": "node", "args": [server, "--pid-file", pid]
    }}});
    std::fs::write(work.join("mcp.json"), config.to_string()).unwrap();
    pid
}

async fn ready_stdio_pid(
    registry: &crate::core::connector::ConnectorRegistry,
    path: &std::path::Path,
) -> u32 {
    let manager = registry.mcp_manager();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while manager.tool_defs("fake").is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("stdio catalog ready");
    let pid = std::fs::read_to_string(path).unwrap().parse().unwrap();
    assert!(fixture_process_alive(pid));
    pid
}

async fn wait_for_stdio_exit(pid: u32) {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while fixture_process_alive(pid) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("stdio child exits after the last owner releases it");
}

fn seed_main_usage(slot: &SessionSlot) {
    let mut state = slot.turn_state.lock();
    let context = &mut state.as_mut().unwrap().context_state;
    context.session_obs.usage = Some(crate::core::llm::UsageSnapshot {
        session: crate::SessionTokenUsage {
            input_tokens: 240,
            output_tokens: 47,
            ..Default::default()
        },
        last_turn: Some(crate::core::llm::TurnUsage {
            input: 40,
            output: 7,
            cache_read: None,
            cache_write: None,
            complete: true,
        }),
    });
    slot.ctx
        .session_runtime
        .session
        .persist_context_observability(context)
        .unwrap();
}

fn usage_sample() -> crate::StreamEvent {
    crate::StreamEvent::Usage {
        prompt_tokens: 25,
        completion_tokens: 5,
        total_tokens: Some(30),
        cache_read_tokens: None,
        cache_write_tokens: None,
        reasoning_tokens: None,
        text_tokens: None,
    }
}

async fn wait_for_turn_idle(slot: &SessionSlot) {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while slot.is_busy() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

async fn assert_main_usage(slot: &SessionSlot, expected_turn: u64, total: u64) {
    wait_for_turn_idle(slot).await;
    let snapshot = slot
        .ctx
        .session_runtime
        .session
        .current_session_entry()
        .unwrap()
        .unwrap()
        .usage()
        .unwrap();
    let turn = snapshot.last_turn.expect("missing measured turn");
    assert_eq!(turn.input + turn.output, expected_turn);
    assert_eq!(
        snapshot.session.input_tokens + snapshot.session.output_tokens,
        total
    );
}
