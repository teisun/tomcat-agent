//! SessionManager：会话 CRUD、transcript 追加与只读、上下文组装、会话级配置隔离。
//!
//! sessions.json RMW uses both an in-process mutex and a stable cross-process lock file.

mod context;
mod deletion;
mod session_impl;
#[cfg(test)]
mod tests;
mod types;

pub(crate) use context::worker_history;
pub use context::{
    init_context_state, init_context_state_with_limits, INTERRUPTED_TOOL_RESULT_TEXT,
    PENDING_TOOL_RESULT_TEXT, UNKNOWN_RESTART_TOOL_RESULT_TEXT,
};
pub use deletion::DeleteSessionOutcome;
pub(crate) use session_impl::extract_user_text_from_content;
#[allow(unused_imports)]
pub use session_impl::generate_entry_id;
pub(crate) use session_impl::uuid_for_session;
pub use session_impl::SessionManager;
pub use session_impl::{derive_title_from_user_message, is_rule_derived_title};
pub use types::{
    compound_turn_id, estimate_msg_chars, estimated_tokens_from_chars, turn_count, AgentMode,
    ApiUsage, CompactionResult, ContextLiveMetrics, ContextState, PlanEventKind, PlanEventRef,
    PlanModeTransition, ResumeControlState,
};

pub trait MessageAppendSink: Send + Sync {
    fn append_message(
        &self,
        value: serde_json::Value,
    ) -> Result<String, crate::infra::error::AppError>;

    fn append_custom_entry(
        &self,
        extra: serde_json::Value,
    ) -> Result<(), crate::infra::error::AppError>;

    fn append_message_with_id(
        &self,
        value: serde_json::Value,
        forced_id: &str,
    ) -> Result<String, crate::infra::error::AppError> {
        let _ = forced_id;
        self.append_message(value)
    }
}

const BRANCH_MAX_ENTRIES: usize = 2000;

#[cfg(test)]
use crate::core::session::transcript::{
    BranchSummaryEntry, BranchSummaryTextEntry, MessageEntry, TranscriptEntry,
};
#[cfg(test)]
use crate::infra::config::ContextConfig;
#[cfg(test)]
use context::{
    compute_fold_start, filter_turns_by_day, fold_entries_to_messages, is_user_message, parse_date,
};
