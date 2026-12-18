//! # Token 消耗统计
//!
//! Sum final request samples, never the context estimate or individual streaming frames.

use serde::{Deserialize, Serialize};

/// 会话级 Token 消耗汇总，由调用方在每次 LLM 调用后累加；
/// 持久化到 SessionEntry.input_tokens / output_tokens 由上层完成。
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub struct SessionTokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    /// Only requests with a valid, explicit cache read count contribute to this denominator.
    #[serde(default)]
    pub cache_observed_input_tokens: u64,
}

impl SessionTokenUsage {
    pub fn add(&mut self, prompt_tokens: u32, completion_tokens: u32) {
        self.input_tokens += u64::from(prompt_tokens);
        self.output_tokens += u64::from(completion_tokens);
    }
}

/// Inclusive counts: cache is part of input and reasoning is part of output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TurnUsage {
    pub input: u64,
    pub output: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
    pub complete: bool,
}

/// One absolute view for live consumers and restored sessions. Only a run delta
/// can be applied here: replaying a snapshot is never an addition.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    pub session: SessionTokenUsage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_turn: Option<TurnUsage>,
}

impl UsageSnapshot {
    pub(crate) fn settle(snapshot: &mut Option<Self>, run: RunUsage, starts_turn: bool) {
        if snapshot.is_none() && run.measured.is_none() {
            return;
        }
        let usage = snapshot.get_or_insert_with(Self::default);
        if let Some(delta) = run.measured {
            let session = &mut usage.session;
            session.input_tokens = session.input_tokens.saturating_add(delta.input);
            session.output_tokens = session.output_tokens.saturating_add(delta.output);
            if let Some(read) = delta.cache_read {
                session.cache_read_tokens = session.cache_read_tokens.saturating_add(read);
                session.cache_observed_input_tokens = session
                    .cache_observed_input_tokens
                    .saturating_add(run.cache_observed_input);
            }
        }
        if starts_turn {
            usage.last_turn = run.measured;
        } else if let Some(previous) = &mut usage.last_turn {
            if let Some(delta) = run.measured {
                previous.merge(delta);
            } else if run.missing {
                previous.complete = false;
            }
        } else if let Some(delta) = run.measured {
            // A resumed run cannot attest to the missing first segment.
            usage.last_turn = Some(TurnUsage {
                complete: false,
                ..delta
            });
        }
    }
}

impl TurnUsage {
    pub(crate) fn merge(&mut self, other: Self) {
        fn add_known(left: &mut Option<u64>, right: Option<u64>) {
            if let Some(value) = right {
                *left = Some(left.unwrap_or_default().saturating_add(value));
            }
        }
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        add_known(&mut self.cache_read, other.cache_read);
        add_known(&mut self.cache_write, other.cache_write);
        self.complete &= other.complete;
    }
}

/// No reported sample is distinct from a measured zero. A missing first attempt
/// must also make a subsequent successful retry a partial measurement.
#[derive(Debug, Default)]
pub(crate) struct RunUsage {
    pub measured: Option<TurnUsage>,
    // The matching numerator is already summed in measured.cache_read.
    pub cache_observed_input: u64,
    pub missing: bool,
}

impl RunUsage {
    pub fn record(&mut self, sample: Option<&super::TokenUsage>) {
        let Some(sample) = sample else {
            self.missing = true;
            if let Some(turn) = &mut self.measured {
                turn.complete = false;
            }
            return;
        };
        let input = u64::from(sample.prompt_tokens);
        let read = sample.cache_read_tokens.map(u64::from);
        let write = sample.cache_write_tokens.map(u64::from);
        let valid = read.unwrap_or_default() + write.unwrap_or_default() <= input;
        let next = TurnUsage {
            input,
            output: u64::from(sample.completion_tokens),
            cache_read: read.filter(|_| valid),
            cache_write: write.filter(|_| valid),
            complete: !self.missing && valid,
        };
        if next.cache_read.is_some() {
            self.cache_observed_input = self.cache_observed_input.saturating_add(input);
        }
        match &mut self.measured {
            Some(turn) => turn.merge(next),
            None => self.measured = Some(next),
        }
    }
}
