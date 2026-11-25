use super::*;
use serde_json::json;

#[test]
fn requires_root_nonplanning_mode_and_only_id_prompt() {
    let args = json!({"id":"known", "prompt":"continue"});
    assert!(validate(SubagentType::User, AgentMode::Chat, &args).is_ok());
    assert!(validate(SubagentType::User, AgentMode::Plan, &args).is_err());
    assert!(validate(SubagentType::Worker, AgentMode::Chat, &args).is_err());
    for invalid in [
        json!({"id":"known"}),
        json!({"id":" ","prompt":"work"}),
        json!({"id":"known","prompt":"work","repo":"other"}),
    ] {
        assert!(validate(SubagentType::User, AgentMode::Chat, &invalid).is_err());
    }
}
