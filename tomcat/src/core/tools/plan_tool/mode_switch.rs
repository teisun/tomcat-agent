//! Explicit, controller-confirmed mode change. Never starts or parks a plan.
use serde::Deserialize;
use serde_json::{json, Value};

use crate::core::plan_runtime::{
    AskQuestionIdentity, AskQuestionOutcome, AskQuestionTermination, ModeSwitchPolicy, PlanRuntime,
    Question, QuestionOption,
};
use crate::core::session::AgentMode;
use crate::infra::i18n::tr;

use super::ToolError;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    mode: Target,
}

// AgentMode also accepts legacy persisted values such as `exec`; this tool does not.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Target {
    Chat,
    Plan,
}

pub(crate) async fn execute(
    runtime: &PlanRuntime,
    args: &Value,
    termination: AskQuestionTermination,
    call: Option<&str>,
) -> Result<Value, ToolError> {
    let Args { mode } =
        serde_json::from_value(args.clone()).map_err(|e| ToolError::BadArgs(e.to_string()))?;
    let (target, prompt, label, current) = match mode {
        Target::Chat => (AgentMode::Chat, "plan.switch.chat", "Chat", "Plan"),
        Target::Plan => (AgentMode::Plan, "plan.switch.plan", "Plan", "Chat"),
    };
    if runtime.mode() == target {
        return Ok(json!({"mode":target.as_str(), "changed":false}));
    }
    let unchanged =
        |reason: &str| json!({"mode":runtime.mode().as_str(), "changed":false, "reason":reason});
    if termination.reason().is_some() {
        return Ok(unchanged("interrupted"));
    }
    if runtime.interaction_policy().mode_switch == ModeSwitchPolicy::Ask {
        let Some(panel) = runtime.ask_question_panel() else {
            return Ok(unchanged("panel_unavailable"));
        };
        let result = panel
            .ask_with_identity(
                AskQuestionIdentity {
                    auto_select: false,
                    session_id: runtime.current_session_id(),
                    tool_call_id: call.map(str::to_owned),
                },
                vec![Question {
                    id: "mode-switch".into(),
                    prompt: tr(prompt, &[]),
                    allow_custom: false,
                    options: vec![
                        QuestionOption {
                            id: "switch".into(),
                            label: tr("plan.switch.accept", &[("mode", label)]),
                            recommended: true,
                        },
                        QuestionOption {
                            id: "stay".into(),
                            label: tr("plan.switch.stay", &[("mode", current)]),
                            recommended: false,
                        },
                    ],
                }],
                termination.clone(),
            )
            .await;
        if termination.reason().is_some()
            || matches!(
                result.outcome,
                AskQuestionOutcome::Interrupted
                    | AskQuestionOutcome::HostDisconnected
                    | AskQuestionOutcome::CancelledUnknown
            )
        {
            return Ok(unchanged("interrupted"));
        }
        if !result.is_single_choice("mode-switch", "switch") {
            return Ok(unchanged("user_declined"));
        }
    }
    match target {
        AgentMode::Chat => runtime.exit_plan(),
        AgentMode::Plan => runtime.enter_plan(),
    }
    .map_err(|e| ToolError::Internal(e.to_string()))?;
    Ok(json!({"mode":target.as_str(), "changed":true}))
}
