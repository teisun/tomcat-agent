//! Exact permissions for the chat tools only. New settings are private until reviewed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Access {
    Read,
    Address,
    Proxy,
    Integer,
    Boolean,
    Text,
    Model,
    Effort,
    Root,
    Entry,
    Rule,
    Regex,
    Plugin,
    Backend,
    Domain,
}
use Access::*;

pub(super) const KEYS: &[(&str, Access)] = &[
    ("workspace", Read), // legacy section query
    ("llm.default_model", Read),
    ("llm.vision_model", Read),
    ("ui.language", Text),
    ("splash.enabled", Read),
    ("splash.animations", Read),
    ("splash.max_width", Read),
    ("llm.tool_cli_verbosity", Read),
    ("llm.thinking.show", Read),
    ("llm.thinking.print_to_stderr", Read),
    ("context.layer0_single_result_max_chars", Integer),
    ("context.layer0_placeholder_threshold_chars", Integer),
    ("context.resume_hydration_mode", Read),
    ("context.resume_lazy_threshold", Read),
    ("llm.thinking.enabled", Read),
    ("llm.thinking.level", Read),
    ("llm.thinking.format", Read),
    ("llm.thinking.max_tokens", Read),
    ("llm.max_concurrent_requests", Integer),
    ("llm.retry_count", Integer),
    ("llm.agent_max_attempts", Read),
    ("llm.agent_retry_base_delay_ms", Read),
    ("llm.stream_timeout_sec", Read),
    ("llm.non_stream_stale_timeout_sec", Read),
    ("llm.http_read_timeout_sec", Read),
    ("subagents.worker.max_per_session", Read),
    ("subagents.worker.max_total", Read),
    ("todos.auto_new_todos_on_replace_after_terminal", Read),
    ("plan.auto_checkpoint_on_build", Read),
    ("tools.write.normalize_crlf", Read),
    ("agent.id", Read),
    ("agent.agent_dir", Read),
    ("agent.workspace", Read),
    ("storage.work_dir", Read),
    ("primitive.auto_confirm", Read),
    ("primitive.wasmedge_env_path", Read),
    ("security.default_plugin_permission_level", Read),
    ("security.enable_audit_log", Read),
    ("security.audit_log_retention_days", Read),
    ("security.enable_plugin_safety_scan", Read),
    ("llm.proxy", Proxy),
    ("llm.api_base_fallback", Address),
    ("llm.thinking.persist", Read),
    ("llm.files.expires_after_seconds", Read),
    ("llm.reasoning_continuity.enabled", Read),
    ("llm.openai_responses.use_previous_response_id", Read),
    ("log.file_enabled", Boolean),
    ("preflight.auto_install_git", Read),
    ("checkpoint.retention_max", Read),
    ("checkpoint.retention_days", Read),
    ("plan.lock_timeout_ms", Integer),
    ("plan.max_review_rounds", Read),
    ("plan.max_code_review_rounds", Read),
    ("plan.verify_gate", Read),
    ("reviewer.max_turns", Read),
    ("reviewer.model_override", Read),
    ("skills.enabled", Read),
    ("skills.disabled", Read),
    ("skills.expose_to_reviewer", Read),
    ("skills.prompt_budget_pct", Integer),
    ("skills.prompt_budget_floor_chars", Read),
    ("skills.max_description_chars", Read),
    ("skills.max_skills", Read),
    ("connector.enabled", Read),
    ("connector.disabled", Read),
    ("connector.mcp.startup_timeout_ms", Integer),
    ("connector.mcp.call_timeout_ms", Integer),
    ("connector.mcp.max_concurrent_calls", Read),
    ("plugin.auto_load", Plugin),
    ("plugin.js_heap_mb", Read),
    ("plugin.call_timeout_ms", Read),
    ("plugin.interrupt_budget", Read),
    ("plugin.event_channel_capacity", Read),
    ("plugin.idle_ttl_ms", Read),
    ("tools.read.max_bytes", Integer),
    ("tools.read.refresh_mutation_stamp", Read),
    ("tools.bash.foreground_wait_ms", Read),
    ("tools.bash.max_output_chars", Integer),
    ("tools.web_search.backend", Read),
    ("tools.web_search.backends", Backend),
    ("tools.web_search.count", Integer),
    ("tools.web_search.freshness", Text),
    ("tools.web_search.country", Text),
    ("tools.web_search.language", Text),
    ("tools.web_search.domain_filter", Domain),
    ("tools.web_search.blocked_domains", Domain),
    ("tools.web_search.allowed_domains", Domain),
    ("tools.web_search.cache_ttl_secs", Integer),
    ("tools.web_search.cache_capacity", Integer),
    ("tools.web_search.timeout_ms", Integer),
    ("tools.web_fetch.max_redirects", Integer),
    ("tools.web_fetch.fetch_timeout_ms", Integer),
    ("tools.web_fetch.max_http_content_bytes", Integer),
    ("tools.web_fetch.max_markdown_chars", Integer),
    ("tools.web_fetch.markdown_head_chars", Integer),
    ("tools.web_fetch.cache_ttl_secs", Integer),
    ("tools.web_fetch.cache_capacity_bytes", Integer),
    ("tools.web_fetch.use_llm_processing", Read),
    ("serve.transport", Read),
    ("serve.max_sessions", Integer),
    ("serve.delta_coalesce_ms", Read),
    ("serve.max_buffered_frames", Read),
    ("serve.schema_out_dir", Read),
    ("context.compaction_model", Model),
    ("context.compaction_thinking_level", Effort),
    ("llm.title_model", Model),
    ("llm.title_thinking_level", Effort),
    ("subagents.plan_reviewer.model", Model),
    ("subagents.plan_reviewer.thinking_level", Effort),
    ("subagents.explorer.model", Model),
    ("subagents.explorer.thinking_level", Effort),
    ("subagents.worker.model", Model),
    ("subagents.worker.thinking_level", Effort),
    ("workspace.workspace_roots", Root),
    ("workspace.entries", Entry),
    ("workspace.project_resource_dir", Text),
    ("primitive.path_rules", Rule),
    ("primitive.bash_approval_required", Regex),
    ("primitive.bash_forbidden", Regex),
    ("session.default_mode", Text),
    ("log.level", Text),
    ("preflight.auto_install_search_tools", Boolean),
    ("preflight.show_search_tools_ui", Boolean),
    ("preflight.show_git_ui", Boolean),
    ("context.context_window_fallback", Integer),
    ("context.output_reserve_tokens", Integer),
    ("context.keep_recent_turns", Integer),
    ("context.current_tail_compactable_min_chars", Integer),
    ("context.current_tail_single_result_max_chars", Integer),
    ("context.compaction_max_tokens", Integer),
];
pub(super) fn access(key: &str) -> Option<Access> {
    KEYS.iter().find(|(k, _)| *k == key).map(|(_, a)| *a)
}
/// Suggests the allowlisted key an unknown key most likely meant.
///
/// Only unknown keys get a suggestion, and only when exactly one allowlisted key matches
/// after lowercasing and dropping `.`, `_` and `-`. Suggestions come from `KEYS`, so
/// private settings are never named.
pub(super) fn suggest(key: &str) -> Option<&'static str> {
    if access(key).is_some() {
        return None;
    }
    let normalize = |s: &str| {
        s.chars()
            .filter(|c| !matches!(c, '.' | '_' | '-'))
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let wanted = normalize(key);
    let mut matches = KEYS
        .iter()
        .map(|(k, _)| *k)
        .filter(|k| normalize(k) == wanted);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}
pub(super) fn redact(key: &str) -> bool {
    matches!(access(key), Some(Address | Proxy))
}
pub fn is_readable(key: &str) -> bool {
    access(key).is_some()
}
pub fn is_writable(key: &str) -> bool {
    !matches!(access(key), None | Some(Read | Address))
}
pub fn is_array_field(key: &str) -> bool {
    matches!(
        access(key),
        Some(Root | Entry | Rule | Regex | Plugin | Backend | Domain)
    )
}
