//! Deliver a finished background shell to its owning conversation exactly once.
use super::{BackgroundCompletionRoutes, CompletionRoute};
use crate::core::llm::{ChatMessage, MessageKind};
use crate::core::tools::primitive::{
    BackgroundTaskLifecycleEvent, BashTaskId, BashTaskRegistry, BashTaskStatus,
};
use parking_lot::Mutex;
use std::{collections::HashSet, sync::Arc};
use tokio::{sync::broadcast::error::RecvError, task::JoinHandle};

/// Membership means the signal is already in the inbox (or was intentionally skipped).
pub(super) type SettledTasks = Arc<Mutex<HashSet<BashTaskId>>>;

pub(crate) fn spawn_completion_subscriber(
    registry: Arc<BashTaskRegistry>,
    routes: BackgroundCompletionRoutes,
    queue: Arc<Mutex<Vec<ChatMessage>>>,
    delivered: SettledTasks,
    on_queued: impl Fn(&str, i32) + Send + 'static,
) -> JoinHandle<()> {
    // Subscribe before returning: even a child that immediately runs `true` is observed.
    let mut rx = registry.subscribe_lifecycle();
    tokio::spawn(async move {
        let mut missed = Vec::new();
        loop {
            let event = if let Some(event) = missed.pop() {
                event
            } else {
                match rx.recv().await {
                    Ok(event) => event,
                    Err(RecvError::Closed) => break,
                    Err(RecvError::Lagged(skipped)) => {
                        tracing::warn!(
                            target: "tomcat_chat_diag",
                            phase = "completion_subscriber_lagged",
                            skipped,
                            "lifecycle broadcast subscriber lagged; reconciling finished tasks"
                        );
                        // A skipped broadcast must not strand a child in its finish hold.
                        missed.extend(
                            registry
                                .background_tasks()
                                .into_iter()
                                .filter(|t| {
                                    matches!(
                                        t.status,
                                        BashTaskStatus::Finished { .. } | BashTaskStatus::Stopped
                                    )
                                })
                                .map(|t| BackgroundTaskLifecycleEvent {
                                    task_id: t.task_id,
                                    command: t.command,
                                    log_path: t.log_path,
                                    final_status: t.status,
                                }),
                        );
                        continue;
                    }
                }
            };
            let BackgroundTaskLifecycleEvent {
                task_id,
                final_status,
                log_path,
                command,
            } = event;
            if delivered.lock().contains(&task_id) {
                continue;
            }
            let claimed = {
                let mut routes = routes.lock();
                match routes.get(&task_id) {
                    Some(CompletionRoute::ToolWillDeliver | CompletionRoute::Delivered) => false,
                    _ => {
                        routes.insert(task_id.clone(), CompletionRoute::Delivered);
                        true
                    }
                }
            };
            if let (true, BashTaskStatus::Finished { exit_code }) = (claimed, final_status) {
                let tail = registry.tail_log(&task_id, 4096).await;
                let cmd = command.replace('"', "\\\"");
                let mut msg = ChatMessage::user(format!("<background-task-finished task_id=\"{task_id}\" exit_code=\"{exit_code}\" log_path=\"{log_path}\" command=\"{cmd}\">\n{tail}\n</background-task-finished>"));
                msg.kind = MessageKind::Signal;
                queue.lock().push(msg);
                on_queued(&task_id, exit_code);
            }
            delivered.lock().insert(task_id);
        }
    })
}
