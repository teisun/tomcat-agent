//! AgentRegistry 单元测试（§9.3D P3 部分）。
//!
//! 测试覆盖：
//! - `agent_registry_register_unregister_balanced`
//! - `spawn_subagent_internal_is_only_child_construction_point`（grep 锚点 + handle 计数）
//! - `cascade_abort_propagates_to_descendants`
//! - `max_spawn_depth_enforced`
//! - `max_concurrent_agents_enforced`
//! - `subagent_and_worker_quotas_are_exact_and_independent`
//! - `max_children_per_agent_enforced`
//! - `subagent_panic_does_not_kill_parent`
//! - `subagent_completes_unregisters_and_decrements_active`
//! - `parent_aborted_blocks_new_spawn`
//! - `cascade_abort_skips_unknown_session`

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::core::agent_loop::SubagentType;
use crate::infra::event_bus::EventBus;
use crate::infra::{wire, DefaultEventBus, EventContext};

fn fresh_registry() -> Arc<AgentRegistry> {
    AgentRegistry::new()
}

fn small_registry() -> Arc<AgentRegistry> {
    AgentRegistry::with_config(AgentRegistryConfig {
        max_spawn_depth: 1,
        max_concurrent_agents: 3,
        max_children_per_agent: 2,
        ..Default::default()
    })
}

/// One ordinary slot: a second admission proves the first one was given back.
fn single_slot_registry() -> Arc<AgentRegistry> {
    AgentRegistry::with_config(AgentRegistryConfig {
        max_concurrent_agents: 1,
        ..Default::default()
    })
}

#[test]
fn worker_quota_is_atomic_and_independent_of_other_roles() {
    let reg = fresh_registry();
    let _a = reg.register_root_for_test("a").unwrap();
    let _b = reg.register_root_for_test("b").unwrap();
    reg.admit("a", SubagentType::Worker, 15, None, &[]).unwrap();
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let last = || {
            barrier.wait();
            reg.admit("a", SubagentType::Worker, 1, None, &[]).is_ok()
        };
        let one = scope.spawn(last);
        assert_ne!(last(), one.join().unwrap());
    });
    reg.admit("b", SubagentType::Worker, 1, None, &[]).unwrap();
    reg.admit("a", SubagentType::Explorer, 8, None, &[])
        .unwrap();
}

#[test]
fn subagent_and_worker_quotas_are_exact_and_independent() {
    let reg = fresh_registry();
    let _roots: Vec<_> = (1..=17)
        .map(|i| reg.register_root_for_test(format!("p{i}")).unwrap())
        .collect();

    // A parent full of Workers still has all of its ordinary slots.
    reg.admit("p1", SubagentType::Worker, 16, None, &[])
        .unwrap();
    let first = reg
        .admit("p1", SubagentType::PlanReviewer, 8, None, &[])
        .unwrap();
    assert!(matches!(
        reg.admit("p1", SubagentType::PlanReviewer, 1, None, &[]),
        Err(SpawnError::ChildrenPerAgentExceeded {
            current: 8,
            max: 8,
            ..
        })
    ));

    // Every ordinary role draws from the same pool: 8 + 14 * 8 + 7 = 127.
    let roles = [
        SubagentType::CodeReviewer,
        SubagentType::Explorer,
        SubagentType::Verifier,
    ];
    for i in 2..=15usize {
        reg.admit(&format!("p{i}"), roles[i % 3], 8, None, &[])
            .unwrap();
    }
    reg.admit("p16", SubagentType::Explorer, 7, None, &[])
        .unwrap();

    // A batch that does not fit is refused whole and leaves nothing behind.
    let before = reg.active_count();
    assert_eq!(before, 17 + 16 + 127);
    assert!(matches!(
        reg.admit("p17", SubagentType::Explorer, 2, None, &[]),
        Err(SpawnError::GlobalConcurrencyExceeded {
            current: 127,
            max: 128
        })
    ));
    assert_eq!(reg.active_count(), before);
    assert!(!reg.has_children("p17"));
    reg.admit("p17", SubagentType::Explorer, 1, None, &[])
        .unwrap();

    // Ordinary pool full: only ordinary subagents are refused.
    assert!(matches!(
        reg.admit("p17", SubagentType::PlanReviewer, 1, None, &[]),
        Err(SpawnError::GlobalConcurrencyExceeded {
            current: 128,
            max: 128
        })
    ));
    reg.admit("p17", SubagentType::Worker, 1, None, &[])
        .unwrap();

    reg.unregister(&first[0].session_id);
    reg.admit("p17", SubagentType::PlanReviewer, 1, None, &[])
        .unwrap();
}

#[test]
fn agent_registry_register_unregister_balanced() {
    let reg = fresh_registry();
    {
        let _g = reg.register_root_for_test("s1").unwrap();
        assert_eq!(reg.active_count(), 1);
    }
    assert_eq!(reg.active_count(), 0, "Drop 应自动 unregister");
}

#[test]
fn register_duplicate_session_id_rejected() {
    let reg = fresh_registry();
    let _g = reg.register_root_for_test("s1").unwrap();
    let err = reg.register_root_for_test("s1").unwrap_err();
    matches!(err, RegisterError::DuplicateSessionId(_));
}

#[tokio::test]
async fn child_ids_do_not_repeat_after_registry_recreation() {
    let mut ids = std::collections::HashSet::new();
    for _ in 0..3 {
        let registry = fresh_registry();
        let _root = registry.register_root_for_test("root").unwrap();
        for _ in 0..3 {
            let outcome = registry
                .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
                    SubagentOutcome {
                        child_session_id: ctx.child_session_id,
                        subagent_type: ctx.subagent_type,
                        outcome_label: SubagentOutcomeLabel::Completed,
                        error_message: None,
                    }
                })
                .await
                .unwrap();
            let suffix = outcome
                .child_session_id
                .strip_prefix("root-child-plan_reviewer-")
                .unwrap();
            assert_eq!(suffix.len(), 16);
            assert!(suffix.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert!(ids.insert(outcome.child_session_id));
        }
    }
}

#[tokio::test]
async fn spawn_subagent_internal_is_only_child_construction_point() {
    // grep 仓库 `AgentLoop::new` 的真正唯一性由 P4 集成测断言；
    // 这里只断言 `spawn_subagent_internal` 在 register + unregister 计数上是收支平衡的。
    let reg = fresh_registry();
    let _g = reg.register_root_for_test("root").unwrap();
    assert_eq!(reg.active_count(), 1);
    let outcome = reg
        .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
            SubagentOutcome {
                child_session_id: ctx.child_session_id,
                subagent_type: ctx.subagent_type,
                outcome_label: SubagentOutcomeLabel::Completed,
                error_message: None,
            }
        })
        .await
        .unwrap();
    assert!(outcome.child_session_id.contains("child"));
    assert_eq!(outcome.outcome_label, SubagentOutcomeLabel::Completed);
    // 子结束后 active_count 复原
    assert_eq!(reg.active_count(), 1);
}

#[tokio::test]
async fn cascade_abort_propagates_to_descendants() {
    let reg = fresh_registry();
    let _g = reg.register_root_for_test("root").unwrap();

    // 派生一个子并让它「等」父 abort
    let reg_clone = Arc::clone(&reg);
    let join = tokio::spawn(async move {
        reg_clone
            .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
                ctx.cancel_token.cancelled().await;
                SubagentOutcome {
                    child_session_id: ctx.child_session_id,
                    subagent_type: ctx.subagent_type,
                    outcome_label: SubagentOutcomeLabel::Interrupted,
                    error_message: Some("cascade abort".into()),
                }
            })
            .await
    });

    // 等到子已 register（async sleep；tokio::test 默认 single-thread）
    let mut waited = Duration::from_secs(2);
    while reg.active_count() != 2 && waited > Duration::ZERO {
        tokio::time::sleep(Duration::from_millis(5)).await;
        waited = waited.saturating_sub(Duration::from_millis(5));
    }
    assert_eq!(reg.active_count(), 2, "子应已注册");
    reg.cascade_abort("root");

    let outcome = tokio::time::timeout(Duration::from_secs(2), join)
        .await
        .expect("timeout waiting for child")
        .unwrap()
        .unwrap();
    assert_eq!(outcome.outcome_label, SubagentOutcomeLabel::Interrupted);
    assert_eq!(reg.active_count(), 1, "子结束后只剩 root");
}

#[tokio::test]
async fn max_spawn_depth_enforced() {
    let reg = small_registry(); // max_spawn_depth = 1
    let _g = reg.register_root_for_test("root").unwrap();
    // depth 0 → 1：允许
    let outcome = reg
        .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
            // 在子内部再 spawn 一层 → depth 2 应拒
            SubagentOutcome {
                child_session_id: ctx.child_session_id,
                subagent_type: ctx.subagent_type,
                outcome_label: SubagentOutcomeLabel::Completed,
                error_message: None,
            }
        })
        .await
        .unwrap();
    assert_eq!(outcome.outcome_label, SubagentOutcomeLabel::Completed);

    // 直接尝试以子 session_id 作为父 spawn —— 但子已 unregister，故先重建一个 depth=1 的 handle
    let depth1_handle = Arc::new(AgentHandle {
        session_id: "deep-1".to_string(),
        subagent_type: SubagentType::PlanReviewer,
        spawn_depth: 1,
        parent_session_id: Some("root".into()),
        cancel_token: Mutex::new(CancellationToken::new()),
        children: Mutex::new(Vec::new()),
        row: Default::default(),
        finished: Default::default(),
    });
    reg.register(depth1_handle).unwrap();
    let err = reg
        .spawn_subagent_internal("deep-1", SubagentType::PlanReviewer, |ctx| async move {
            SubagentOutcome {
                child_session_id: ctx.child_session_id,
                subagent_type: ctx.subagent_type,
                outcome_label: SubagentOutcomeLabel::Completed,
                error_message: None,
            }
        })
        .await
        .unwrap_err();
    matches!(err, SpawnError::DepthExceeded { .. });
    reg.unregister("deep-1");
}

#[tokio::test]
async fn max_concurrent_agents_enforced() {
    let reg = small_registry(); // max_concurrent_agents=3
    let _g1 = reg.register_root_for_test("a").unwrap();
    let _g2 = reg.register_root_for_test("b").unwrap();
    let _g3 = reg.register_root_for_test("c").unwrap();
    // Three roots use no quota; three children fill it.
    reg.admit("a", SubagentType::Explorer, 2, None, &[])
        .unwrap();
    reg.admit("b", SubagentType::Explorer, 1, None, &[])
        .unwrap();
    let err = reg
        .spawn_subagent_internal("c", SubagentType::PlanReviewer, |ctx| async move {
            SubagentOutcome {
                child_session_id: ctx.child_session_id,
                subagent_type: ctx.subagent_type,
                outcome_label: SubagentOutcomeLabel::Completed,
                error_message: None,
            }
        })
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        SpawnError::GlobalConcurrencyExceeded { current: 3, max: 3 }
    ));
}

#[tokio::test]
async fn max_children_per_agent_enforced() {
    let reg = small_registry(); // max_children_per_agent=2
    let _g = reg.register_root_for_test("root").unwrap();
    // 阻塞 future 占位让 children 累计
    let started = Arc::new(AtomicU32::new(0));
    let release = Arc::new(tokio::sync::Notify::new());
    for _ in 0..2 {
        let reg_clone = Arc::clone(&reg);
        let started_clone = Arc::clone(&started);
        let release_clone = Arc::clone(&release);
        tokio::spawn(async move {
            reg_clone
                .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
                    started_clone.fetch_add(1, Ordering::Relaxed);
                    release_clone.notified().await;
                    SubagentOutcome {
                        child_session_id: ctx.child_session_id,
                        subagent_type: ctx.subagent_type,
                        outcome_label: SubagentOutcomeLabel::Completed,
                        error_message: None,
                    }
                })
                .await
                .unwrap();
        });
    }
    // 等两个子都 started
    let mut waited = Duration::from_secs(2);
    while started.load(Ordering::Relaxed) < 2 && waited > Duration::ZERO {
        tokio::time::sleep(Duration::from_millis(5)).await;
        waited = waited.saturating_sub(Duration::from_millis(5));
    }
    assert_eq!(started.load(Ordering::Relaxed), 2);

    // 第三次 spawn 应被 per-agent 限流拦下
    let err = reg
        .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
            SubagentOutcome {
                child_session_id: ctx.child_session_id,
                subagent_type: ctx.subagent_type,
                outcome_label: SubagentOutcomeLabel::Completed,
                error_message: None,
            }
        })
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        SpawnError::ChildrenPerAgentExceeded {
            current: 2,
            max: 2,
            ..
        }
    ));

    // 释放阻塞任务
    release.notify_waiters();
    release.notify_waiters();
}

#[test]
fn concurrent_preflight_and_register_respects_global_limit_atomically() {
    let reg = AgentRegistry::with_config(AgentRegistryConfig {
        max_spawn_depth: 4,
        max_concurrent_agents: 2,
        max_children_per_agent: 16,
        ..Default::default()
    });
    let _g = reg.register_root_for_test("root").unwrap();
    let barrier = Arc::new(std::sync::Barrier::new(8));
    let mut joins = Vec::new();
    for _ in 0..8 {
        let reg_clone = Arc::clone(&reg);
        let barrier_clone = Arc::clone(&barrier);
        joins.push(std::thread::spawn(move || {
            barrier_clone.wait();
            reg_clone.admit("root", SubagentType::PlanReviewer, 1, None, &[])
        }));
    }

    let mut successes = Vec::new();
    let mut errors = Vec::new();
    for join in joins {
        match join.join().unwrap() {
            Ok(children) => successes.extend(children),
            Err(err) => errors.push(err),
        }
    }

    assert_eq!(successes.len(), 2, "root 不占名额，2 个名额应恰好全部发出");
    assert_eq!(errors.len(), 6);
    assert!(
        errors
            .iter()
            .all(|err| matches!(err, SpawnError::GlobalConcurrencyExceeded { .. })),
        "其余并发注册都应因全局并发配额被拒，实际 = {errors:?}"
    );
    assert_eq!(reg.active_count(), 3, "root + 2 个子");
    for child in successes {
        reg.unregister(&child.session_id);
    }
}

#[test]
fn concurrent_preflight_and_register_respects_children_limit_atomically() {
    let reg = AgentRegistry::with_config(AgentRegistryConfig {
        max_spawn_depth: 4,
        max_concurrent_agents: 16,
        max_children_per_agent: 1,
        ..Default::default()
    });
    let _g = reg.register_root_for_test("root").unwrap();
    let barrier = Arc::new(std::sync::Barrier::new(8));
    let mut joins = Vec::new();
    for _ in 0..8 {
        let reg_clone = Arc::clone(&reg);
        let barrier_clone = Arc::clone(&barrier);
        joins.push(std::thread::spawn(move || {
            barrier_clone.wait();
            reg_clone.admit("root", SubagentType::PlanReviewer, 1, None, &[])
        }));
    }

    let mut successes = Vec::new();
    let mut errors = Vec::new();
    for join in joins {
        match join.join().unwrap() {
            Ok(children) => successes.extend(children),
            Err(err) => errors.push(err),
        }
    }

    assert_eq!(
        successes.len(),
        1,
        "同一父 Agent 的并发子注册必须原子受限于 max_children_per_agent=1"
    );
    assert!(
        errors
            .iter()
            .all(|err| matches!(err, SpawnError::ChildrenPerAgentExceeded { .. })),
        "其余并发注册都应因父 children 配额被拒，实际 = {errors:?}"
    );
    for child in successes {
        reg.unregister(&child.session_id);
    }
}

#[tokio::test]
async fn whole_batch_admission_and_prior_turn_cancellation() {
    let reg = AgentRegistry::with_config(AgentRegistryConfig {
        max_concurrent_agents: 5,
        max_children_per_agent: 2,
        ..Default::default()
    });
    let _root = reg.register_root("root").unwrap();
    let job = |ctx: SubagentSpawnContext| async move {
        ctx.cancel_token.cancelled().await;
        SubagentOutcome {
            child_session_id: ctx.child_session_id,
            subagent_type: ctx.subagent_type,
            outcome_label: SubagentOutcomeLabel::Interrupted,
            error_message: None,
        }
    };
    assert!(matches!(
        reg.start_batch("root", SubagentType::Explorer, vec![job; 3]),
        Err(SpawnError::ChildrenPerAgentExceeded { .. })
    ));
    assert_eq!(reg.active_count(), 1);
    let children = reg
        .start_batch("root", SubagentType::Explorer, vec![job; 2])
        .unwrap();
    assert_ne!(children[0].id, children[1].id);
    reg.rearm_root("root", CancellationToken::new()).unwrap();
    assert!(
        matches!(
            reg.admit("root", SubagentType::Explorer, 1, None, &[]),
            Err(SpawnError::ChildrenPerAgentExceeded { current: 2, .. })
        ),
        "上一回合的子 Agent 仍占名额"
    );
    reg.cascade_abort("root");
    for child in children {
        assert_eq!(
            child.wait().await.unwrap().outcome_label,
            SubagentOutcomeLabel::Interrupted
        );
    }
    assert!(!reg.has_children("root"));
    reg.rearm_root("root", CancellationToken::new()).unwrap();
    reg.admit("root", SubagentType::Explorer, 2, None, &[])
        .unwrap();
}

#[tokio::test]
async fn dropped_spawn_future_cancels_and_unregisters_child() {
    let registry = single_slot_registry();
    let _root = registry.register_root_for_test("root-drop").unwrap();
    let started = Arc::new(tokio::sync::Notify::new());
    let started_in_child = Arc::clone(&started);
    let (release, cleanup) = tokio::sync::oneshot::channel();
    let registry_for_spawn = Arc::clone(&registry);
    let task = tokio::spawn(async move {
        registry_for_spawn
            .spawn_subagent_internal(
                "root-drop",
                SubagentType::CodeReviewer,
                move |ctx| async move {
                    started_in_child.notify_one();
                    ctx.cancel_token.cancelled().await;
                    cleanup.await.unwrap();
                    SubagentOutcome {
                        child_session_id: ctx.child_session_id,
                        subagent_type: ctx.subagent_type,
                        outcome_label: SubagentOutcomeLabel::Interrupted,
                        error_message: None,
                    }
                },
            )
            .await
    });
    started.notified().await;
    task.abort();
    let _ = task.await;
    assert_eq!(
        registry.active_count(),
        2,
        "dropping the waiter cannot release a cleaning child's quota"
    );
    let _other = registry.register_root_for_test("other").unwrap();
    assert!(matches!(
        registry.admit("other", SubagentType::Explorer, 1, None, &[]),
        Err(SpawnError::GlobalConcurrencyExceeded { current: 1, max: 1 })
    ));
    release.send(()).unwrap();
    registry.wait_for_children("root-drop").await;
    assert_eq!(
        registry.active_count(),
        2,
        "only the two roots must remain after dropped future"
    );
    registry
        .admit("other", SubagentType::Explorer, 1, None, &[])
        .unwrap();
    assert!(registry
        .handles
        .read()
        .get("root-drop")
        .unwrap()
        .children
        .lock()
        .is_empty());
}

#[tokio::test]
async fn subagent_panic_does_not_kill_parent() {
    let reg = single_slot_registry();
    let _g = reg.register_root_for_test("root").unwrap();
    let err = reg
        .spawn_subagent_internal("root", SubagentType::PlanReviewer, |_ctx| async move {
            panic!("intentional panic");
            #[allow(unreachable_code)]
            SubagentOutcome {
                child_session_id: String::new(),
                subagent_type: SubagentType::PlanReviewer,
                outcome_label: SubagentOutcomeLabel::Failed,
                error_message: None,
            }
        })
        .await
        .unwrap_err();
    assert!(matches!(err, SpawnError::Panic(_)));

    // 父侧 active count 已回到 1（panic 路径也走 unregister）
    assert_eq!(reg.active_count(), 1);

    // 父 token 未被污染
    let parent = reg.handles.read().get("root").cloned().unwrap();
    assert!(!parent.is_aborted());

    // 还能继续 spawn
    let outcome = reg
        .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
            SubagentOutcome {
                child_session_id: ctx.child_session_id,
                subagent_type: ctx.subagent_type,
                outcome_label: SubagentOutcomeLabel::Completed,
                error_message: None,
            }
        })
        .await
        .unwrap();
    assert_eq!(outcome.outcome_label, SubagentOutcomeLabel::Completed);
}

#[tokio::test]
async fn subagent_events_bind_payload_and_context_to_child_session() {
    let bus: Arc<dyn EventBus> = Arc::new(DefaultEventBus::new());
    let reg = fresh_registry().attach_event_bus(Arc::clone(&bus));
    let _g = reg.register_root_for_test("root").unwrap();
    let captured = Arc::new(StdMutex::new(Vec::<EventContext>::new()));
    for event_name in [wire::WIRE_SUB_AGENT_START, wire::WIRE_SUB_AGENT_END] {
        let captured_cb = Arc::clone(&captured);
        bus.on(
            event_name,
            Box::new(move |ctx: EventContext| {
                captured_cb.lock().unwrap().push(ctx);
                Ok(())
            }),
        );
    }

    let outcome = reg
        .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
            SubagentOutcome {
                child_session_id: ctx.child_session_id,
                subagent_type: ctx.subagent_type,
                outcome_label: SubagentOutcomeLabel::Completed,
                error_message: None,
            }
        })
        .await
        .unwrap();

    let captured = captured.lock().unwrap().clone();
    assert_eq!(captured.len(), 2, "子 agent 应发出 start/end 两条事件");
    for ctx in &captured {
        assert_eq!(
            ctx.session_id.as_deref(),
            Some(outcome.child_session_id.as_str()),
            "SubAgent* 的 ctx.session_id 应绑定 child session"
        );
        assert_eq!(
            ctx.payload.get("sessionId").and_then(|v| v.as_str()),
            Some(outcome.child_session_id.as_str()),
            "SubAgent* 的 payload.sessionId 应绑定 child session"
        );
        assert_eq!(
            ctx.payload.get("parentSessionId").and_then(|v| v.as_str()),
            Some("root"),
            "parentSessionId 语义字段仍需保留"
        );
        assert_eq!(
            ctx.payload.get("childSessionId").and_then(|v| v.as_str()),
            Some(outcome.child_session_id.as_str()),
            "childSessionId 语义字段仍需保留"
        );
    }
}

#[tokio::test]
async fn parent_aborted_blocks_new_spawn() {
    let reg = fresh_registry();
    let _g = reg.register_root_for_test("root").unwrap();
    reg.cascade_abort("root");
    let err = reg
        .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
            SubagentOutcome {
                child_session_id: ctx.child_session_id,
                subagent_type: ctx.subagent_type,
                outcome_label: SubagentOutcomeLabel::Completed,
                error_message: None,
            }
        })
        .await
        .unwrap_err();
    matches!(err, SpawnError::ParentAborted(_));
}

#[tokio::test]
async fn rearm_root_replaces_cancelled_token_and_allows_new_spawn() {
    let reg = fresh_registry();
    let _g = reg.register_root_for_test("root").unwrap();
    reg.cascade_abort("root");
    assert!(
        reg.handles.read().get("root").expect("root").is_aborted(),
        "cascade_abort 后 root token 应已取消"
    );

    reg.rearm_root("root", CancellationToken::new())
        .expect("rearm root");
    let parent = reg.handles.read().get("root").cloned().unwrap();
    assert!(
        !parent.is_aborted(),
        "rearm_root 后 root token 应恢复未取消"
    );

    let outcome = reg
        .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
            SubagentOutcome {
                child_session_id: ctx.child_session_id,
                subagent_type: ctx.subagent_type,
                outcome_label: SubagentOutcomeLabel::Completed,
                error_message: None,
            }
        })
        .await
        .expect("spawn after rearm should succeed");
    assert_eq!(outcome.outcome_label, SubagentOutcomeLabel::Completed);
}

#[tokio::test]
async fn parent_turn_token_cancel_propagates_to_spawned_child_tokens() {
    let reg = fresh_registry();
    let _g = reg.register_root_for_test("root").unwrap();
    let turn_token = CancellationToken::new();
    reg.rearm_root("root", turn_token.child_token())
        .expect("rearm root with turn token");

    let reg_clone = Arc::clone(&reg);
    let join = tokio::spawn(async move {
        reg_clone
            .spawn_subagent_internal("root", SubagentType::PlanReviewer, |ctx| async move {
                ctx.cancel_token.cancelled().await;
                SubagentOutcome {
                    child_session_id: ctx.child_session_id,
                    subagent_type: ctx.subagent_type,
                    outcome_label: SubagentOutcomeLabel::Interrupted,
                    error_message: Some("turn token cancelled".into()),
                }
            })
            .await
    });

    let mut waited = Duration::from_secs(2);
    while reg.active_count() != 2 && waited > Duration::ZERO {
        tokio::time::sleep(Duration::from_millis(5)).await;
        waited = waited.saturating_sub(Duration::from_millis(5));
    }
    assert_eq!(reg.active_count(), 2, "子应已注册");
    turn_token.cancel();

    let outcome = tokio::time::timeout(Duration::from_secs(2), join)
        .await
        .expect("timeout waiting for child")
        .unwrap()
        .unwrap();
    assert_eq!(outcome.outcome_label, SubagentOutcomeLabel::Interrupted);
    assert_eq!(reg.active_count(), 1, "子结束后只剩 root");
}

#[tokio::test]
async fn parent_not_found_returns_err() {
    let reg = fresh_registry();
    let err = reg
        .spawn_subagent_internal("ghost", SubagentType::PlanReviewer, |ctx| async move {
            SubagentOutcome {
                child_session_id: ctx.child_session_id,
                subagent_type: ctx.subagent_type,
                outcome_label: SubagentOutcomeLabel::Completed,
                error_message: None,
            }
        })
        .await
        .unwrap_err();
    matches!(err, SpawnError::ParentNotFound(_));
}

#[test]
fn cascade_abort_skips_unknown_session() {
    let reg = fresh_registry();
    // 不应 panic、不应卡死
    reg.cascade_abort("nonexistent");
}
