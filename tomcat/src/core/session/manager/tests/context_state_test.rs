//! # `ContextState` 度量 / 持久化方法
//!
//! 覆盖：
//!
//! - `estimated_token_count`：有 `last_api_usage` 时走 API 基线 + post_usage 折算；
//!   缺 `last_api_usage` 时回退到 `estimate_context_chars / 4`。
//! - `usage_ratio` + `invalidate_api_usage`：失效后 ratio 走回退分支并归零
//!   `post_usage_appended_chars`。
//! - `persist_context_observability`：把会话级观测指标（compaction 次数 /
//!   freed tokens / tool 结果累计字符）写回 `sessions.json`。

use std::path::PathBuf;

use super::super::*;
use super::mocks::temp_sessions_dir;
use crate::core::compaction::preheat::Preheat;
use crate::core::llm::{ChatMessage, ChatMessageContentPart, EffectiveModelLimits, LimitSource};

const TINY_PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

/// PR-RJ-0：把 inline base64 fixture 解码后写到 tempfile，给新签名
/// `image_b64(mime, &Path)` / `file_b64(filename, mime, &Path)` 用。
fn write_b64_tempfile(b64: &str) -> tempfile::NamedTempFile {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap();
    let mut f = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut f, &bytes).unwrap();
    f
}

#[test]
fn estimate_msg_chars_user_with_parts_counts_multimodal_weights() {
    let png = write_b64_tempfile(TINY_PNG_B64);
    let pdf = write_b64_tempfile("UERG");
    let m = ChatMessage::user_with_parts(vec![
        ChatMessageContentPart::text("hello"),
        ChatMessageContentPart::image_b64("image/png", png.path()).expect("png"),
        ChatMessageContentPart::file_b64("x.pdf", "application/pdf", pdf.path()).expect("pdf"),
    ]);
    let n = estimate_msg_chars(&m);
    assert_eq!(n, "hello".len() + 3600 + 8000);
}

/// 纯 `InputText` parts 字符数等于各 part 文本 `chars().count()` 之和。
///
/// 数字来源：[`ChatMessageContentPart::estimated_chars`](crate::core::llm::types)
/// 对 `InputText` 走 `text.chars().count()`。
#[test]
fn estimate_msg_chars_text_only_returns_string_len() {
    let m = ChatMessage::user_with_parts(vec![
        ChatMessageContentPart::text("hello"),
        ChatMessageContentPart::text(" world"),
    ]);
    assert_eq!(estimate_msg_chars(&m), "hello".len() + " world".len());
}

/// 含 `InputImage` part → 至少累计一份 IMAGE_CHAR_ESTIMATE = 3600。
///
/// 数字来源：`crate::core::llm::types` 顶部 `IMAGE_CHAR_ESTIMATE` 常量。
#[test]
fn estimate_msg_chars_with_image_part_uses_image_estimate() {
    let png = write_b64_tempfile(TINY_PNG_B64);
    let m = ChatMessage::user_with_parts(vec![ChatMessageContentPart::image_b64(
        "image/png",
        png.path(),
    )
    .expect("png")]);
    let n = estimate_msg_chars(&m);
    assert!(
        n >= 3600,
        "image part should contribute >= IMAGE_CHAR_ESTIMATE (3600), got {n}"
    );
}

/// 含 `InputFile` part → 至少累计一份 FILE_CHAR_ESTIMATE = 8000。
///
/// 数字来源：`crate::core::llm::types` 顶部 `FILE_CHAR_ESTIMATE` 常量。
#[test]
fn estimate_msg_chars_with_file_part_uses_file_estimate() {
    let pdf = write_b64_tempfile("UERG");
    let m = ChatMessage::user_with_parts(vec![ChatMessageContentPart::file_b64(
        "x.pdf",
        "application/pdf",
        pdf.path(),
    )
    .expect("pdf")]);
    let n = estimate_msg_chars(&m);
    assert!(
        n >= 8000,
        "file part should contribute >= FILE_CHAR_ESTIMATE (8000), got {n}"
    );
}

#[test]
fn test_estimated_token_count_uses_api_usage_when_present() {
    let state = ContextState {
        messages: vec![],
        estimate_context_chars: 40_000,
        context_budget_chars: 100_000,
        context_budget_tokens: 25_000,
        last_api_usage: Some(ApiUsage {
            prompt_tokens: 1000,
            completion_tokens: 200,
        }),
        post_usage_appended_chars: 400,
        transcript_path: PathBuf::new(),
        latest_plan_event: None,
        resume_control: Default::default(),
        preheat: Preheat::new(),
        session_obs: Default::default(),
        live: Default::default(),
        hydrated: true,
    };
    assert_eq!(
        state.estimated_token_count(),
        1300,
        "should use API usage base + post_usage increment"
    );
}

#[test]
fn apply_limits_changes_the_compaction_gate_from_opus_to_legacy_unknown_model() {
    let mut state = ContextState {
        messages: vec![],
        estimate_context_chars: 1_088_000,
        context_budget_chars: 3_488_000,
        context_budget_tokens: 872_000,
        last_api_usage: None,
        post_usage_appended_chars: 0,
        transcript_path: PathBuf::new(),
        latest_plan_event: None,
        resume_control: Default::default(),
        preheat: Preheat::new(),
        session_obs: Default::default(),
        live: Default::default(),
        hydrated: true,
    };
    assert!(
        state.usage_ratio() < 1.0,
        "the Opus 5 872K input budget must not compact this transcript"
    );

    let legacy_unknown = EffectiveModelLimits {
        context_window: 400_000,
        model_max_output_tokens: None,
        output_reserve_tokens: 128_000,
        input_budget_tokens: 272_000,
        context_source: LimitSource::LegacyFallback,
        output_source: LimitSource::LegacyFallback,
    };

    state.apply_limits(&legacy_unknown);

    assert_eq!(state.context_budget_tokens, 272_000);
    assert_eq!(state.context_budget_chars, 1_088_000);
    assert!(
        state.usage_ratio() >= 1.0,
        "the legacy 272K fallback must trigger the normal over-budget compaction path"
    );
}

#[test]
fn test_estimated_token_count_fallback_to_chars_when_no_usage() {
    let state = ContextState {
        messages: vec![],
        estimate_context_chars: 8000,
        context_budget_chars: 100_000,
        context_budget_tokens: 25_000,
        last_api_usage: None,
        post_usage_appended_chars: 500,
        transcript_path: PathBuf::new(),
        latest_plan_event: None,
        resume_control: Default::default(),
        preheat: Preheat::new(),
        session_obs: Default::default(),
        live: Default::default(),
        hydrated: true,
    };
    assert_eq!(
        state.estimated_token_count(),
        2000,
        "should fallback to estimate_context_chars / 4 when no API usage"
    );
}

#[test]
fn test_usage_ratio_after_invalidate() {
    let mut state = ContextState {
        messages: vec![],
        estimate_context_chars: 10_000,
        context_budget_chars: 100_000,
        context_budget_tokens: 25_000,
        last_api_usage: Some(ApiUsage {
            prompt_tokens: 5000,
            completion_tokens: 1000,
        }),
        post_usage_appended_chars: 800,
        transcript_path: PathBuf::new(),
        latest_plan_event: None,
        resume_control: Default::default(),
        preheat: Preheat::new(),
        session_obs: Default::default(),
        live: Default::default(),
        hydrated: true,
    };

    state.invalidate_api_usage();

    assert!(
        state.last_api_usage.is_none(),
        "last_api_usage should be None after invalidate"
    );
    assert_eq!(
        state.post_usage_appended_chars, 0,
        "post_usage_appended_chars should be 0 after invalidate"
    );
    let ratio = state.usage_ratio();
    assert!(
        (ratio - 0.1).abs() < 1e-9,
        "usage_ratio should be 0.1 after invalidate, got {}",
        ratio
    );
}

#[test]
fn rewrite_local_tail_chars_updates_estimate_and_post_usage() {
    let mut state = ContextState {
        messages: vec![],
        estimate_context_chars: 12_000,
        context_budget_chars: 100_000,
        context_budget_tokens: 25_000,
        last_api_usage: Some(ApiUsage {
            prompt_tokens: 1_000,
            completion_tokens: 200,
        }),
        post_usage_appended_chars: 1_500,
        transcript_path: PathBuf::new(),
        latest_plan_event: None,
        resume_control: Default::default(),
        preheat: Preheat::new(),
        session_obs: Default::default(),
        live: Default::default(),
        hydrated: true,
    };

    state.rewrite_local_tail_chars(1_200, 200);

    assert_eq!(state.estimate_context_chars, 11_000);
    assert_eq!(state.post_usage_appended_chars, 500);
}

#[test]
fn main_usage_survives_reload_without_readding_history_or_reusing_stale_values() {
    use crate::core::llm::{RunUsage, TokenUsage, UsageSnapshot};
    let dir = tempfile::tempdir().unwrap();
    let mgr = SessionManager::new(dir.path().to_owned());
    mgr.new_current_session(None).unwrap();
    let load = || init_context_state(&mgr, &Default::default(), "system").unwrap();
    let mut state = load();
    assert!(state.session_obs.usage.is_none());
    let sample = |prompt_tokens, completion_tokens| {
        let mut run = RunUsage::default();
        run.record(Some(&TokenUsage {
            prompt_tokens,
            completion_tokens,
            ..Default::default()
        }));
        run
    };
    UsageSnapshot::settle(&mut state.session_obs.usage, sample(200, 40), true);
    UsageSnapshot::settle(&mut state.session_obs.usage, sample(40, 7), true);
    mgr.persist_context_observability(&state).unwrap();
    mgr.persist_context_observability(&state).unwrap();
    let before = load().session_obs.usage;
    assert_eq!(before, state.session_obs.usage);
    for (new, expected) in [(true, 30), (false, 77)] {
        let mut view = before;
        UsageSnapshot::settle(&mut view, sample(25, 5), new);
        let usage = view.unwrap();
        let turn = usage.last_turn.unwrap();
        assert_eq!(turn.input + turn.output, expected);
        assert_eq!(
            usage.session.input_tokens + usage.session.output_tokens,
            317
        );
    }
    UsageSnapshot::settle(&mut state.session_obs.usage, RunUsage::default(), true);
    mgr.persist_context_observability(&state).unwrap();
    let after = load().session_obs.usage.unwrap();
    assert_eq!(after.session, before.unwrap().session);
    assert!(after.last_turn.is_none());
    mgr.new_current_session(None).unwrap();
    assert!(load().session_obs.usage.is_none());
}

#[test]
fn main_usage_cache_weights_survive_reload_and_ignore_invalid_baselines() {
    use crate::core::llm::{RunUsage, TokenUsage, UsageSnapshot};
    let dir = tempfile::tempdir().unwrap();
    let mgr = SessionManager::new(dir.path().to_owned());
    mgr.new_current_session(None).unwrap();
    let settle = |prompt_tokens, read| {
        let mut state = init_context_state(&mgr, &Default::default(), "system").unwrap();
        let mut run = RunUsage::default();
        run.record(Some(&TokenUsage {
            prompt_tokens,
            completion_tokens: 1,
            cache_read_tokens: Some(read),
            ..Default::default()
        }));
        UsageSnapshot::settle(&mut state.session_obs.usage, run, true);
        mgr.persist_context_observability(&state).unwrap();
        let session = state.session_obs.usage.unwrap().session;
        (
            session.cache_read_tokens,
            session.cache_observed_input_tokens,
        )
    };
    assert_eq!(settle(100, 90), (90, 100));
    assert_eq!(settle(900, 882), (972, 1000));
    assert_eq!(settle(80, 0), (972, 1080));

    // Last-turn cache detail is not a baseline for an older or damaged session.
    for (read, observed) in [(Some(81), Some(80)), (Some(10), Some(1081)), (None, None)] {
        mgr.update_session(mgr.current_session_key(), |entry| {
            entry.cache_read_tokens = read;
            entry.cache_observed_input_tokens = observed;
        })
        .unwrap();
        let entry = mgr.current_session_entry().unwrap().unwrap();
        assert_eq!(
            entry.usage().unwrap().session,
            crate::SessionTokenUsage {
                input_tokens: 1080,
                output_tokens: 3,
                ..Default::default()
            }
        );
    }
    assert_eq!(settle(40, 10), (10, 40));
}

#[test]
fn persist_context_observability_writes_sessions_json() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let key = mgr.current_session_key();
    mgr.create_session(key, None).unwrap();

    let state = ContextState {
        messages: vec![],
        estimate_context_chars: 0,
        context_budget_chars: 1000,
        context_budget_tokens: 250,
        last_api_usage: None,
        post_usage_appended_chars: 0,
        transcript_path: PathBuf::from("dummy.jsonl"),
        latest_plan_event: None,
        resume_control: Default::default(),
        preheat: Preheat::new(),
        session_obs: super::super::types::SessionContextObservation {
            compaction_count: 7,
            compaction_tokens_freed: 12345,
            tool_result_chars_persisted: 999,
            ..Default::default()
        },
        live: super::super::types::ContextLiveMetrics {
            context_utilization_ratio: 0.42,
            ..Default::default()
        },
        hydrated: true,
    };
    mgr.persist_context_observability(&state).unwrap();

    let entry = mgr.get_session(key).unwrap().expect("session entry");
    assert_eq!(
        entry.compaction_count,
        Some(state.session_obs.compaction_count)
    );
    assert_eq!(
        entry.compaction_tokens_freed,
        Some(state.session_obs.compaction_tokens_freed as u64)
    );
    assert_eq!(
        entry.tool_result_chars_persisted,
        Some(state.session_obs.tool_result_chars_persisted as u64)
    );
    assert_eq!(entry.context_utilization_ratio, Some(0.42));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persist_context_observability_stays_on_pinned_session_after_external_repoint() {
    let dir = temp_sessions_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = SessionManager::new(dir.clone());
    let original = mgr.new_current_session(None).expect("original session");
    mgr.pin_session(&original.session_id).unwrap();

    let external = SessionManager::new_scoped(dir.clone(), mgr.current_session_key().to_string());
    let hijacked = external
        .new_current_session(None)
        .expect("hijacked session");

    let state = ContextState {
        messages: vec![],
        estimate_context_chars: 0,
        context_budget_chars: 1000,
        context_budget_tokens: 250,
        last_api_usage: None,
        post_usage_appended_chars: 0,
        transcript_path: PathBuf::from("dummy.jsonl"),
        latest_plan_event: None,
        resume_control: Default::default(),
        preheat: Preheat::new(),
        session_obs: super::super::types::SessionContextObservation {
            compaction_count: 7,
            compaction_tokens_freed: 12345,
            tool_result_chars_persisted: 999,
            ..Default::default()
        },
        live: super::super::types::ContextLiveMetrics {
            context_utilization_ratio: 0.42,
            ..Default::default()
        },
        hydrated: true,
    };
    mgr.persist_context_observability(&state).unwrap();

    let original_entry = mgr
        .get_session_by_id(&original.session_id)
        .unwrap()
        .expect("original entry");
    let hijacked_entry = mgr
        .get_session_by_id(&hijacked.session_id)
        .unwrap()
        .expect("hijacked entry");
    assert_eq!(original_entry.compaction_count, Some(7));
    assert_eq!(original_entry.compaction_tokens_freed, Some(12345));
    assert_eq!(original_entry.tool_result_chars_persisted, Some(999));
    assert_eq!(original_entry.context_utilization_ratio, Some(0.42));
    assert_eq!(hijacked_entry.compaction_count, None);
    assert_eq!(hijacked_entry.compaction_tokens_freed, None);
    assert_eq!(hijacked_entry.tool_result_chars_persisted, None);
    assert_eq!(hijacked_entry.context_utilization_ratio, None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_obs_counts_tail_changes_and_miss_tokens() {
    let mut obs = super::super::types::SessionContextObservation::default();

    obs.observe_ephemeral_tail(Some("tail A"));
    obs.observe_provider_usage(100, Some(90));
    obs.observe_ephemeral_tail(Some("tail A"));
    obs.observe_provider_usage(200, Some(0));
    obs.observe_ephemeral_tail(Some("tail B"));
    obs.observe_provider_usage(300, Some(0));

    assert_eq!(obs.tail_changed_count, 1);
    assert_eq!(obs.tail_change_miss_tokens, 300);
    assert_eq!(obs.consecutive_cache_miss_max, 2);
    assert_eq!(obs.prompt_tokens_total, 600);
    assert_eq!(obs.cache_read_tokens_total, 90);
    assert_eq!(obs.cache_observed_request_count, 3);
    assert_eq!(obs.cache_hit_ratio(), Some(0.15));
}

#[test]
fn session_obs_keeps_missing_cache_usage_out_of_hit_rate() {
    let mut obs = super::super::types::SessionContextObservation::default();
    obs.observe_ephemeral_tail(None);
    obs.observe_provider_usage(100, None);

    assert_eq!(obs.prompt_tokens_total, 100);
    assert_eq!(obs.cache_read_tokens_total, 0);
    assert_eq!(obs.cache_observed_request_count, 0);
    assert_eq!(obs.cache_hit_ratio(), None);
    assert_eq!(obs.consecutive_cache_miss_max, 0);
}

/// Replay the audited build's cardinalities: 343 provider usage records, 146 cold reads, and
/// the observed 24-request cold streak. Values are normalized to 10k-token requests so this
/// regression tests the accumulator, not a local absolute-token baseline.
#[test]
fn cache_hit_ratio_accumulates_from_provider_usage() {
    let mut obs = super::super::types::SessionContextObservation::default();
    let mut samples = Vec::with_capacity(343);
    samples.extend(std::iter::repeat_n(Some(0), 24));
    for _ in 0..122 {
        samples.push(Some(7_142));
        samples.push(Some(0));
    }
    samples.extend(std::iter::repeat_n(Some(7_142), 75));
    assert_eq!(samples.len(), 343);

    for cache_read_tokens in samples {
        obs.observe_provider_usage(10_000, cache_read_tokens);
    }

    assert_eq!(obs.cache_observed_request_count, 343);
    assert_eq!(obs.consecutive_cache_miss_max, 24);
    assert_eq!(
        obs.cache_read_tokens_total,
        197 * 7_142,
        "197 of the 343 audited usage samples reported non-zero cache reads"
    );
    let hit_rate = obs
        .cache_hit_ratio()
        .expect("all replay samples report cache usage");
    assert!(
        (hit_rate - 0.41).abs() < 0.005,
        "audited build's normalized replay should retain its approximately 41% hit ratio, got {hit_rate:.3}"
    );
}
