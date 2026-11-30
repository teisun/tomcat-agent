//! `thinking_policy` 单测：覆盖 ThinkingLevel/Format 解析与 resolve_request_fields 映射表。

use super::super::thinking_policy::{
    clamp_reasoning_level, default_thinking_format_for_api, effective_request_level,
    lowest_supported_reasoning_level, resolve_anthropic_request, resolve_request_fields,
    should_persist_thinking, should_strip_on_resend, strip_anthropic_thinking_blocks,
    thinking_config_for_request, thinking_format_for_api, ThinkingFormat, ThinkingLevel,
    ThinkingRequestFields,
};
use crate::infra::config::ThinkingConfig;

fn cfg_with(enabled: bool, level: &str) -> ThinkingConfig {
    ThinkingConfig {
        enabled,
        level: level.to_string(),
        ..ThinkingConfig::default()
    }
}

#[test]
fn effective_request_level_reflects_model_tiers_and_request_policy() {
    use ThinkingLevel::{High, Low, Off};
    for (enabled, supported, expected) in [
        (true, &[][..], None),
        (false, &["high", "low"], Some(Low)),
        (false, &["off"], Some(Off)),
        (true, &["high", "low"], Some(High)),
    ] {
        let tiers = supported.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            effective_request_level(&cfg_with(enabled, "low"), High, &tiers),
            expected,
            "enabled={enabled}, supported={supported:?}"
        );
    }
}

#[test]
fn level_parse_known_strings() {
    assert_eq!(
        ThinkingLevel::parse_or_medium("off"),
        (ThinkingLevel::Off, true)
    );
    assert_eq!(
        ThinkingLevel::parse_or_medium("MINIMAL"),
        (ThinkingLevel::Minimal, true)
    );
    assert_eq!(
        ThinkingLevel::parse_or_medium("Medium"),
        (ThinkingLevel::Medium, true)
    );
    assert_eq!(
        ThinkingLevel::parse_or_medium("xhigh"),
        (ThinkingLevel::Xhigh, true)
    );
    assert_eq!(
        ThinkingLevel::parse_or_medium("x-high"),
        (ThinkingLevel::Xhigh, true)
    );
    assert_eq!(
        ThinkingLevel::parse_or_medium("max"),
        (ThinkingLevel::Max, true)
    );
    assert_eq!(
        ThinkingLevel::parse_or_medium("none"),
        (ThinkingLevel::Off, true)
    );
}

#[test]
fn level_parse_unknown_falls_back_to_medium_and_signals_false() {
    assert_eq!(
        ThinkingLevel::parse_or_medium("turbo"),
        (ThinkingLevel::Medium, false)
    );
}

#[test]
fn format_resolve_auto_by_wire_api() {
    assert_eq!(
        ThinkingFormat::Auto.resolve_for_api("openai"),
        ThinkingFormat::Openai
    );
    assert_eq!(
        ThinkingFormat::Auto.resolve_for_api("openai-responses"),
        ThinkingFormat::Openai
    );
    assert_eq!(
        ThinkingFormat::Auto.resolve_for_api("anthropic-messages"),
        ThinkingFormat::AnthropicAdaptive
    );
    assert_eq!(
        ThinkingFormat::Auto.resolve_for_api("google-gemini"),
        ThinkingFormat::Gemini
    );
    assert_eq!(thinking_format_for_api("openai"), ThinkingFormat::Openai);
    assert_eq!(
        thinking_format_for_api("openai-responses"),
        ThinkingFormat::Openai
    );
    assert_eq!(
        thinking_format_for_api("google-gemini"),
        ThinkingFormat::Gemini
    );
    assert_eq!(
        thinking_format_for_api("deepseek"),
        ThinkingFormat::Deepseek
    );
    assert_eq!(thinking_format_for_api("doubao"), ThinkingFormat::Doubao);
    assert_eq!(
        default_thinking_format_for_api("openai-responses"),
        "openai"
    );
    assert_eq!(
        default_thinking_format_for_api("anthropic-messages"),
        "anthropic-adaptive"
    );
    assert_eq!(default_thinking_format_for_api("google-gemini"), "gemini");
    assert_eq!(
        crate::core::llm::thinking_policy::safe_supported_reasoning_levels_for(
            "google-gemini",
            None
        ),
        vec!["low".to_string(), "medium".to_string(), "high".to_string()]
    );
    assert_eq!(
        crate::core::llm::thinking_policy::gemini_thinking_level(ThinkingLevel::Xhigh),
        Some("xhigh")
    );
    assert_eq!(
        crate::core::llm::thinking_policy::gemini_thinking_level(ThinkingLevel::Max),
        Some("max")
    );
    assert_eq!(
        crate::core::llm::thinking_policy::gemini_thinking_level(ThinkingLevel::Minimal),
        Some("minimal")
    );
    assert_eq!(
        crate::core::llm::thinking_policy::gemini_thinking_level(ThinkingLevel::Off),
        None
    );
    // 已显式指定的 format 不会被改写
    assert_eq!(
        ThinkingFormat::Doubao.resolve_for_api("openai"),
        ThinkingFormat::Doubao
    );
}

#[test]
fn explicit_format_wins_over_wire_auto_detection() {
    assert_eq!(
        ThinkingFormat::Openai.resolve_for_api("anthropic-messages"),
        ThinkingFormat::Openai
    );
    assert_eq!(
        ThinkingFormat::Auto.resolve_for_api("openai"),
        ThinkingFormat::Openai
    );
}

#[test]
fn disabled_or_off_yields_no_fields() {
    let off = resolve_request_fields(&cfg_with(false, "high"), ThinkingFormat::Openai);
    assert_eq!(off, ThinkingRequestFields::default());
    let off2 = resolve_request_fields(&cfg_with(true, "off"), ThinkingFormat::Openai);
    assert_eq!(off2, ThinkingRequestFields::default());
}

#[test]
fn openai_level_maps_to_reasoning_effort() {
    let r = resolve_request_fields(&cfg_with(true, "minimal"), ThinkingFormat::Openai);
    assert_eq!(r.reasoning_effort.as_deref(), Some("minimal"));
    assert!(r.thinking.is_none());
    let r = resolve_request_fields(&cfg_with(true, "medium"), ThinkingFormat::Openai);
    assert_eq!(r.reasoning_effort.as_deref(), Some("medium"));
    let r = resolve_request_fields(&cfg_with(true, "xhigh"), ThinkingFormat::Openai);
    assert_eq!(r.reasoning_effort.as_deref(), Some("xhigh"));
    let r = resolve_request_fields(&cfg_with(true, "max"), ThinkingFormat::Openai);
    assert_eq!(r.reasoning_effort.as_deref(), Some("max"));
}

#[test]
fn doubao_level_maps_to_thinking_object() {
    let r = resolve_request_fields(&cfg_with(true, "high"), ThinkingFormat::Doubao);
    let v = r.thinking.expect("doubao 应返回 thinking 对象");
    assert_eq!(v["type"], "enabled");
    assert!(v.get("max_tokens").is_none());
    assert!(
        r.reasoning_effort.is_none(),
        "互斥：豆包不应出 reasoning_effort"
    );
}

#[test]
fn doubao_max_tokens_propagates_when_set() {
    let mut c = cfg_with(true, "high");
    c.max_tokens = Some(2048);
    let r = resolve_request_fields(&c, ThinkingFormat::Doubao);
    assert_eq!(r.thinking.as_ref().unwrap()["max_tokens"], 2048);
}

#[test]
fn deepseek_writes_effort_and_thinking_enable_flag() {
    let r = resolve_request_fields(&cfg_with(true, "high"), ThinkingFormat::Deepseek);
    assert_eq!(r.reasoning_effort.as_deref(), Some("high"));
    assert_eq!(r.thinking.as_ref().unwrap()["type"], "enabled");
}

#[test]
fn clamp_reasoning_level_matches_supported_model_set() {
    let supported_openai = vec![
        "low".to_string(),
        "medium".to_string(),
        "high".to_string(),
        "xhigh".to_string(),
    ];
    assert_eq!(
        clamp_reasoning_level(ThinkingLevel::Xhigh, &supported_openai),
        ThinkingLevel::Xhigh
    );
    assert_eq!(
        clamp_reasoning_level(ThinkingLevel::Max, &supported_openai),
        ThinkingLevel::Xhigh
    );

    let supported_deepseek = vec!["high".to_string(), "max".to_string()];
    assert_eq!(
        clamp_reasoning_level(ThinkingLevel::Medium, &supported_deepseek),
        ThinkingLevel::High
    );
    assert_eq!(
        clamp_reasoning_level(ThinkingLevel::Xhigh, &supported_deepseek),
        ThinkingLevel::High
    );
    assert_eq!(
        clamp_reasoning_level(ThinkingLevel::Max, &supported_deepseek),
        ThinkingLevel::Max
    );
}

#[test]
fn clamp_reasoning_level_uses_safe_toggle_default_for_empty_list() {
    assert_eq!(
        clamp_reasoning_level(ThinkingLevel::Off, &[]),
        ThinkingLevel::Off
    );
    assert_eq!(
        clamp_reasoning_level(ThinkingLevel::Low, &[]),
        ThinkingLevel::High
    );
}

#[test]
fn removed_qwen_format_uses_the_existing_unknown_value_fallback() {
    assert_eq!(
        ThinkingFormat::parse_or_auto(Some("qwen")),
        ThinkingFormat::Auto
    );
}

#[test]
fn anthropic_request_maps_to_enabled_budget_tokens() {
    let r = resolve_anthropic_request(
        &cfg_with(true, "high"),
        ThinkingFormat::Anthropic,
        None,
        Some(128_000),
    );
    assert_eq!(r.max_tokens, 128_000);
    assert_eq!(r.thinking.as_ref().unwrap()["type"], "enabled");
    assert_eq!(r.thinking.as_ref().unwrap()["budget_tokens"], 4096);
    assert_eq!(r.thinking.as_ref().unwrap()["display"], "summarized");
    assert!(r.effort.is_none());
}

#[test]
fn anthropic_request_caps_budget_against_requested_max_tokens() {
    let r = resolve_anthropic_request(
        &cfg_with(true, "xhigh"),
        ThinkingFormat::Anthropic,
        Some(1024),
        Some(128_000),
    );
    assert_eq!(r.max_tokens, 1024);
    assert!(
        r.thinking.is_none(),
        "classic thinking must be omitted when the cap cannot satisfy 1024 <= budget < max"
    );

    let fitted = resolve_anthropic_request(
        &cfg_with(true, "xhigh"),
        ThinkingFormat::Anthropic,
        Some(8_192),
        Some(128_000),
    );
    let fitted_budget = fitted.thinking.as_ref().unwrap()["budget_tokens"]
        .as_u64()
        .unwrap();
    assert!(
        (1_024..8_192).contains(&fitted_budget),
        "classic budget must satisfy the Anthropic protocol bounds"
    );

    let off = resolve_anthropic_request(
        &cfg_with(true, "off"),
        ThinkingFormat::Anthropic,
        Some(400),
        Some(128_000),
    );
    assert!(off.thinking.is_none());
    assert_eq!(off.max_tokens, 400);
}

#[test]
fn anthropic_adaptive_request_emits_effort() {
    let r = resolve_anthropic_request(
        &cfg_with(true, "max"),
        ThinkingFormat::AnthropicAdaptive,
        Some(4096),
        Some(128_000),
    );
    assert_eq!(r.max_tokens, 4096);
    assert_eq!(r.thinking.as_ref().unwrap()["type"], "adaptive");
    assert_eq!(r.thinking.as_ref().unwrap()["display"], "summarized");
    assert_eq!(r.effort.as_deref(), Some("max"));
}

#[test]
fn configured_off_sends_lowest_declared_level_and_stays_off_without_levels() {
    let levels = |items: &[&str]| {
        items
            .iter()
            .map(|item| item.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        lowest_supported_reasoning_level(&levels(&["max", "low", "high"])),
        Some(ThinkingLevel::Low)
    );
    assert_eq!(
        lowest_supported_reasoning_level(&levels(&["off", "high"])),
        Some(ThinkingLevel::High)
    );
    assert_eq!(lowest_supported_reasoning_level(&[]), None);

    for cfg in [cfg_with(false, "high"), cfg_with(true, "off")] {
        let lowest =
            thinking_config_for_request(&cfg, Some(ThinkingLevel::Max), Some(ThinkingLevel::Low));
        assert!(lowest.enabled);
        assert_eq!(lowest.level, "low");
        assert_eq!(
            resolve_request_fields(&lowest, ThinkingFormat::Openai)
                .reasoning_effort
                .as_deref(),
            Some("low")
        );
        let anthropic = resolve_anthropic_request(
            &lowest,
            ThinkingFormat::AnthropicAdaptive,
            None,
            Some(128_000),
        );
        assert_eq!(anthropic.effort.as_deref(), Some("low"));
        assert_eq!(
            anthropic.thinking.as_ref().unwrap()["display"],
            "summarized"
        );

        let undeclared = thinking_config_for_request(&cfg, Some(ThinkingLevel::Max), None);
        assert_eq!(
            resolve_request_fields(&undeclared, ThinkingFormat::Openai),
            ThinkingRequestFields::default()
        );
        assert!(resolve_anthropic_request(
            &undeclared,
            ThinkingFormat::AnthropicAdaptive,
            None,
            Some(128_000),
        )
        .thinking
        .is_none());
    }

    let medium = cfg_with(true, "medium");
    let requested =
        thinking_config_for_request(&medium, Some(ThinkingLevel::Max), Some(ThinkingLevel::Low));
    assert_eq!(requested.level, "max");
}

#[test]
fn anthropic_adaptive_effort_changes_do_not_change_the_output_cap() {
    let high = resolve_anthropic_request(
        &cfg_with(true, "high"),
        ThinkingFormat::AnthropicAdaptive,
        None,
        Some(128_000),
    );
    let xhigh = resolve_anthropic_request(
        &cfg_with(true, "xhigh"),
        ThinkingFormat::AnthropicAdaptive,
        None,
        Some(128_000),
    );

    assert_eq!(high.max_tokens, 128_000);
    assert_eq!(xhigh.max_tokens, 128_000);
    assert_ne!(high.effort, xhigh.effort);
}

#[test]
fn anthropic_request_uses_model_cap_and_never_raises_explicit_cap() {
    let adaptive = resolve_anthropic_request(
        &cfg_with(true, "xhigh"),
        ThinkingFormat::AnthropicAdaptive,
        None,
        Some(128_000),
    );
    assert_eq!(adaptive.max_tokens, 128_000);

    let capped = resolve_anthropic_request(
        &cfg_with(true, "max"),
        ThinkingFormat::Anthropic,
        Some(8_192),
        Some(128_000),
    );
    assert_eq!(capped.max_tokens, 8_192);
    assert!(
        capped.thinking.as_ref().unwrap()["budget_tokens"]
            .as_u64()
            .unwrap()
            < 8_192
    );

    let over_cap = resolve_anthropic_request(
        &cfg_with(true, "high"),
        ThinkingFormat::AnthropicAdaptive,
        Some(256_000),
        Some(128_000),
    );
    assert_eq!(over_cap.max_tokens, 128_000);
}

#[test]
fn anthropic_request_uses_conservative_fallback_for_unknown_models() {
    let request = resolve_anthropic_request(
        &cfg_with(true, "xhigh"),
        ThinkingFormat::AnthropicAdaptive,
        None,
        None,
    );
    assert_eq!(request.max_tokens, 32_000);
}

#[test]
fn strip_on_resend_default_is_true_for_known_formats() {
    let cfg = ThinkingConfig::default();
    // 默认 strip_on_resend=true，已知 format 下具备「保留剥离意愿」语义。
    assert!(should_strip_on_resend(&cfg, ThinkingFormat::Openai));
    assert!(should_strip_on_resend(&cfg, ThinkingFormat::Deepseek));
    assert!(should_strip_on_resend(&cfg, ThinkingFormat::Doubao));
}

#[test]
fn strip_on_resend_off_when_explicitly_disabled() {
    let cfg = ThinkingConfig {
        strip_on_resend: false,
        ..ThinkingConfig::default()
    };
    assert!(!should_strip_on_resend(&cfg, ThinkingFormat::Openai));
    assert!(!should_strip_on_resend(&cfg, ThinkingFormat::Deepseek));
}

#[test]
fn strip_on_resend_returns_false_for_auto_unresolved_format() {
    let cfg = ThinkingConfig::default();
    // Auto 未推断时不下结论，留给 caller 显式 resolve 后再判。
    assert!(!should_strip_on_resend(&cfg, ThinkingFormat::Auto));
}

#[test]
fn persist_default_is_false_even_when_enabled() {
    let cfg = ThinkingConfig {
        enabled: true,
        persist: false,
        ..ThinkingConfig::default()
    };
    assert!(!should_persist_thinking(&cfg));
}

#[test]
fn persist_requires_both_enabled_and_persist_true() {
    let mut cfg = ThinkingConfig {
        enabled: false,
        persist: true,
        ..ThinkingConfig::default()
    };
    // 仅 persist=true、enabled=false → 不持久化（避免 thinking 关闭时落孤儿数据）。
    assert!(!should_persist_thinking(&cfg));
    cfg.enabled = true;
    assert!(should_persist_thinking(&cfg));
}

#[test]
fn anthropic_strip_removes_thinking_blocks() {
    let mut v = serde_json::json!([
        {"type": "thinking", "data": "internal"},
        {"type": "text", "text": "hello"},
        {"type": "thinking", "data": "more"},
    ]);
    let removed = strip_anthropic_thinking_blocks(&mut v);
    assert_eq!(removed, 2);
    let arr = v.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["type"], "text");
}

#[test]
fn anthropic_strip_is_noop_on_non_array() {
    let mut v = serde_json::json!({"type":"text", "text":"hi"});
    assert_eq!(strip_anthropic_thinking_blocks(&mut v), 0);
    let mut v = serde_json::json!("plain string");
    assert_eq!(strip_anthropic_thinking_blocks(&mut v), 0);
}

#[test]
fn anthropic_strip_keeps_unknown_types() {
    let mut v = serde_json::json!([
        {"type": "tool_use", "name": "bash"},
        {"type": "thinking", "data": "x"},
        {"unknown": true},
    ]);
    let removed = strip_anthropic_thinking_blocks(&mut v);
    assert_eq!(removed, 1, "只剥 type=thinking，其它包括无 type 的全保留");
    assert_eq!(v.as_array().unwrap().len(), 2);
}

#[test]
fn level_to_effort_table_is_stable() {
    let cases = [
        ("off", None),
        ("minimal", Some("minimal")),
        ("low", Some("low")),
        ("medium", Some("medium")),
        ("high", Some("high")),
        ("xhigh", Some("xhigh")),
        ("max", Some("max")),
    ];
    for (level, expected) in cases {
        let r = resolve_request_fields(&cfg_with(true, level), ThinkingFormat::Openai);
        assert_eq!(
            r.reasoning_effort.as_deref(),
            expected,
            "level={} 不符: {:?}",
            level,
            r
        );
    }
}
