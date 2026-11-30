use tokio::task::JoinHandle;

use crate::api::chat::ChatContext;

pub(crate) fn spawn_completion_subscriber(ctx: &ChatContext) -> JoinHandle<()> {
    let rt = &ctx.session_runtime;
    crate::core::agent_loop::background_signal::spawn_completion_subscriber(
        rt.bash_task_registry.clone(),
        rt.completion_routes.clone(),
        rt.follow_up_queue.clone(),
        rt.delivered_completion.clone(),
        |id, code| {
            eprintln!(
                "{}",
                crate::infra::i18n::tr(
                    "terminal.bgFinished",
                    &[("id", id), ("code", &code.to_string())]
                )
            )
        },
    )
}
