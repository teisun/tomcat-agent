//! # `SessionTokenUsage::add` 累加正确性
//!
//! 验证多次调用 `add` 后 `input_tokens` / `output_tokens` 累加结果一致。

use super::super::token_usage::SessionTokenUsage;

#[test]
fn session_token_usage_add() {
    let mut u = SessionTokenUsage::default();
    u.add(10, 20);
    assert_eq!(u.input_tokens, 10);
    assert_eq!(u.output_tokens, 20);
    u.add(5, 15);
    assert_eq!(u.input_tokens, 15);
    assert_eq!(u.output_tokens, 35);
}

#[test]
fn main_usage_missing_attempt_does_not_hide_retry_or_invent_cache_writes() {
    use super::super::{RunUsage, TokenUsage};
    let mut run = RunUsage::default();
    run.record(None);
    run.record(Some(&TokenUsage {
        prompt_tokens: 40,
        completion_tokens: 7,
        cache_read_tokens: Some(10),
        ..Default::default()
    }));
    let turn = run.measured.unwrap();
    assert_eq!(
        (turn.input, turn.output, turn.cache_read),
        (40, 7, Some(10))
    );
    assert_eq!(turn.cache_write, None);
    assert!(!turn.complete);
    let mut zero = RunUsage::default();
    zero.record(Some(&TokenUsage::default()));
    assert!(zero.measured.unwrap().complete);
    zero.record(None);
    assert!(!zero.measured.unwrap().complete);
}

#[test]
fn main_usage_cache_counts_only_inputs_with_valid_reads() {
    use super::super::{RunUsage, TokenUsage, UsageSnapshot};
    let mut run = RunUsage::default();
    for (read, write) in [
        (Some(90), None),
        (None, None),
        (None, Some(10)),
        (Some(95), Some(10)),
        (Some(0), Some(100)),
    ] {
        run.record(Some(&TokenUsage {
            prompt_tokens: 100,
            completion_tokens: 2,
            cache_read_tokens: read,
            cache_write_tokens: write,
            ..Default::default()
        }));
    }
    let mut snapshot = None;
    UsageSnapshot::settle(&mut snapshot, run, true);
    assert_eq!(
        snapshot.unwrap().session,
        SessionTokenUsage {
            input_tokens: 500,
            output_tokens: 10,
            cache_read_tokens: 90,
            cache_observed_input_tokens: 200,
        }
    );
}
