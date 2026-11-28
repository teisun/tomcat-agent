//! Background Worker orchestration. Registry owns admission/cancellation; Git owns the result.
use super::{
    child_session::ChildSession,
    prod_reviewer::{resolve_subagent_runtime, ProdReviewerDeps},
    todo_runtime::TodosRuntime,
    worker_scope::{WorkerConfirmation, WorkerGate},
    worker_workspace::{WorkerSlot, WorkerWorkspace},
    PlanRuntime,
};
use crate::core::{
    agent_loop::{AgentRunOutcome, SteeringInbox, SubagentType},
    agent_registry::{ChildExit, SubagentOutcome, SubagentOutcomeLabel},
    llm::system_prompt::{build_worker_system_prompt, WorkspaceContext},
    tools::primitive::{build_bash_task_registry, BashTaskRegistry},
};
use crate::infra::{config::ModelRole, platform::EnvironmentSnapshot};
use parking_lot::{Mutex, RwLock};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

const NAMES: &[&str] = &[
    "Jerry",
    "Nibbles",
    "Spike",
    "Tyke",
    "Butch",
    "Toodles",
    "Quacker",
    "Topsy",
    "兴奋的大马猴",
    "熬夜的猫头鹰",
    "摸鱼的水獭",
    "佛系的树懒",
    "话痨的鹦鹉",
    "嘴硬的鸭子",
    "狂奔的蜗牛",
    "秃头的程序猿",
];
type Inbox = Arc<Mutex<SteeringInbox>>;
#[derive(Default)]
pub(crate) struct Workers {
    deps: OnceLock<ProdReviewerDeps>,
    tools: RwLock<Vec<Value>>,
    active: Arc<Mutex<HashMap<String, (String, Inbox)>>>,
}
pub(super) struct WorkerSession {
    pub system: String,
    pub todos: Arc<TodosRuntime>,
    pub tools: Vec<Value>,
    pub shell: Arc<BashTaskRegistry>,
    pub inbox: Inbox,
    pub history: Option<(
        Vec<crate::core::llm::ChatMessage>,
        Vec<crate::core::llm::ChatMessage>,
    )>,
}
struct NameLease {
    id: String,
    names: Arc<Mutex<HashMap<String, (String, Inbox)>>>,
}
impl Drop for NameLease {
    fn drop(&mut self) {
        self.names.lock().remove(&self.id);
    }
}
fn valid_worker_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= 32
        && !name.chars().any(char::is_control)
}
fn choose(
    requested: Option<&str>,
    active: &HashMap<String, (String, Inbox)>,
) -> Result<String, String> {
    let name = if let Some(name) = requested {
        if !valid_worker_name(name) {
            return Err("Worker name must be one non-empty line of at most 32 characters".into());
        }
        name.to_owned()
    } else {
        let choices = NAMES
            .iter()
            .copied()
            .filter(|n| !active.values().any(|(key, _)| key.eq_ignore_ascii_case(n)))
            .collect::<Vec<_>>();
        if choices.is_empty() {
            return Err("no free Worker display name".into());
        }
        choices[(uuid::Uuid::new_v4().as_u128() % choices.len() as u128) as usize].into()
    };
    if let Some((id, _)) = active
        .iter()
        .find(|(_, (n, _))| n.to_lowercase() == name.to_lowercase())
    {
        return Err(format!(
            "{name} is running ({id}); use resume_agent with this id to append work"
        ));
    }
    Ok(name)
}
impl PlanRuntime {
    /// Side-effect-free admission for new Worker arguments. Check the entire batch before
    /// creating any checkout. Git, permissions, slots and name leases are checked at launch.
    pub fn validate_worker_dispatch(&self, role: SubagentType, args: &Value) -> Result<(), String> {
        if role != SubagentType::User {
            return Err("only the main Agent dispatches Workers".into());
        }
        if self.mode() == crate::core::session::AgentMode::Plan {
            return Err("PLAN mode is read-only: use Explorer rather than Worker".into());
        }
        let items = args["tasks"]
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or("tasks must be a non-empty array")?;
        if items.len() > crate::core::agent_registry::MAX_CHILDREN_PER_AGENT as usize {
            return Err("too many dispatch tasks".into());
        }
        if args
            .get("run_in_background")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err("run_in_background must be boolean".into());
        }
        let active = self.workers.active.lock();
        let mut names = std::collections::HashSet::new();
        for item in items {
            if item["type"] != "worker" {
                return Err(
                    "use separate batches for Explorer investigations and Worker jobs".into(),
                );
            }
            if item.get("id").is_some() {
                return Err(
                    "dispatch_agent creates new children; omit id or use resume_agent".into(),
                );
            }
            for field in ["repo", "name"] {
                if !item[field].is_null() && !item[field].is_string() {
                    return Err(format!("Worker {field} must be a string or null"));
                }
            }
            for field in ["description", "prompt"] {
                if item[field].as_str().is_none_or(|s| s.trim().is_empty()) {
                    return Err(format!("Worker needs non-empty {field}"));
                }
            }
            let d = item["description"].as_str().unwrap().trim();
            if d.chars().any(char::is_control) || d.chars().count() > 120 {
                return Err("invalid Worker description".into());
            }
            if let Some(name) = item["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                choose(Some(name), &active)?;
                if !names.insert(name.to_lowercase()) {
                    return Err(format!("duplicate Worker name in batch: {name}"));
                }
            }
        }
        Ok(())
    }
}
impl Workers {
    pub(crate) fn bind(&self, deps: ProdReviewerDeps) {
        let _ = self.deps.set(deps);
    }
    pub(crate) fn set_parent_tools(&self, tools: &[Value]) {
        *self.tools.write() = super::child_tools::worker_tools(tools);
    }
    // Erase this future at the dispatch boundary: ChildSession runs the same AgentLoop
    // whose tool dispatcher calls here (the Worker role guard prevents actual recursion).
    pub(crate) fn dispatch<'a>(
        &'a self,
        rt: &'a Arc<PlanRuntime>,
        item: &'a Value,
        tool_call: &'a str,
    ) -> futures_util::future::BoxFuture<'a, Result<Value, String>> {
        self.launch(rt, item, tool_call, false)
    }
    pub(crate) fn resume<'a>(
        &'a self,
        rt: &'a Arc<PlanRuntime>,
        item: &'a Value,
        tool_call: &'a str,
    ) -> futures_util::future::BoxFuture<'a, Result<Value, String>> {
        self.launch(rt, item, tool_call, true)
    }
    fn launch<'a>(
        &'a self,
        rt: &'a Arc<PlanRuntime>,
        item: &'a Value,
        tool_call: &'a str,
        continuing: bool,
    ) -> futures_util::future::BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            let text = |key: &str| {
                item[key]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("Worker needs non-empty {key}"))
            };
            let brief = text("prompt")?.to_owned();
            if !continuing && item.get("id").is_some() {
                return Err(
                    "dispatch_agent creates new children; omit id or use resume_agent".into(),
                );
            }
            let optional = |key: &str| match &item[key] {
                Value::Null => Ok(None),
                Value::String(s) => Ok(Some(s.trim()).filter(|s| !s.is_empty())),
                _ => Err(format!("Worker {key} must be a string or null")),
            };
            let resume_id = continuing.then(|| text("id")).transpose()?;
            let repo = optional("repo")?;
            let requested = optional("name")?.map(str::to_owned);
            if let Some(id) = resume_id {
                let active = self.active.lock();
                if let Some((_, inbox)) = active.get(id) {
                    let mut q = inbox.lock();
                    if !q.is_open() {
                        return Err("Worker is finishing; retry after receiving its report".into());
                    }
                    q.push(crate::core::llm::ChatMessage::user(brief));
                    return Ok(json!({"id":id,"appended":true}));
                }
            }
            let deps = self
                .deps
                .get()
                .ok_or("Worker dispatcher not installed")?
                .clone();
            let saved = resume_id
                .map(|id| {
                    super::worker_resume::SavedWorker::open(
                        Path::new(&deps.agent_trail_dir),
                        &deps.parent_session_id,
                        id,
                    ).map_err(|err| {
                        if err != "unknown_child" { return err; }
                        let workers = deps.agent_registry.child_rows(&deps.parent_session_id).into_iter()
                            .filter(|row| row.role == "worker")
                            .map(|row| format!("{} ({}, {:?})", row.name.as_deref().unwrap_or("Worker"), row.id, row.state))
                            .collect::<Vec<_>>();
                        format!("Unknown Worker; use an ID from this session: [{}]. Start new work with dispatch_agent.", workers.join(", "))
                    })
                })
                .transpose()?;
            let description = match &saved {
                Some(s) => s.description.clone(),
                None => {
                    let d = text("description")?;
                    if d.chars().any(char::is_control) || d.chars().count() > 120 {
                        return Err("invalid Worker description".into());
                    }
                    d.to_owned()
                }
            };
            let resume_identity = resume_id.zip(saved.as_ref().map(|s| s.revision));
            let target = if let Some(s) = &saved {
                s.workspace.repo.clone()
            } else if let Some(repo) = repo {
                deps.primitive.resolve_path(repo)
            } else {
                deps.agent_workspace_dir.clone()
            };
            let root = crate::infra::platform::normalize_path("~/.tomcat/worktrees")
                .map_err(|e| e.to_string())?;
            let (model, level) = deps.resolve_model_settings(rt, Some(ModelRole::Worker));
            let tools = self.tools.read().clone();
            let runtime = resolve_subagent_runtime(
                deps.llm_resolver.as_ref(),
                &deps.context_config,
                &deps.llm_files_config,
                &deps.sessions_dir,
                &deps.parent_session_id,
                &model,
            )
            .map_err(|e| e.to_string())?;
            let registry = deps.agent_registry.clone();
            let parent = deps.parent_session_id.clone();
            let title = description.clone();
            let rt = rt.clone();
            let batch = rt.child_reports.batch()?;
            let names = self.active.clone();
            let call = tool_call.to_owned();
            let (tx, rx) = tokio::sync::oneshot::channel();
            let job = move |spawn: crate::core::agent_registry::SubagentSpawnContext| async move {
                let id = spawn.child_session_id.clone();
                let token = spawn.cancel_token.clone();
                let mut tx = Some(tx);
                let mut workspace = None;
                let mut sink = None;
                let mut details = json!({});
                let mut slot = None;
                let mut lease = None;
                let result = async {
                    let inbox = Inbox::default();
                    let name = {
                        let mut a = names.lock();
                        let assignment = choose(
                            saved
                                .as_ref()
                                .map(|s| s.name.as_str())
                                .or(requested.as_deref()),
                            &a,
                        )?;
                        a.insert(id.clone(), (assignment.clone(), inbox.clone()));
                        assignment
                    };
                    lease = Some(NameLease {
                        id: id.clone(),
                        names,
                    });
                    // Authorize the source before running repository plumbing; explicit repo is not an access grant.
                    let path = deps
                        .primitive
                        .authorize_write_path(
                            target.to_str().ok_or("non-UTF-8 repository path")?,
                            "worker",
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                    let mut w = WorkerWorkspace::prepare(&root, &path, &id)?;
                    if let Some(s) = &saved {
                        if w.repo != s.workspace.repo
                            || w.branch != s.workspace.branch
                            || w.worktree_path != s.workspace.worktree_path
                        {
                            return Err("Saved checkout identity changed; inspect the repository before resuming".into());
                        }
                        w.base_commit = s.workspace.base_commit.clone();
                    }
                    deps.primitive
                        .authorize_write_path(
                            w.repo.to_str().ok_or("non-UTF-8 repository root")?,
                            "worker",
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                    let s = WorkerSlot::reserve(&root)?;
                    let number = s.number.to_string();
                    let base = match deps.primitive.child_environment() {
                        Some(v) => v,
                        None => {
                            Arc::new(EnvironmentSnapshot::capture().map_err(|e| e.to_string())?)
                        }
                    };
                    slot = Some(s);
                    if token.is_cancelled() {
                        return Err("Worker stopped during setup".into());
                    }
                    let history = saved.as_ref().map(|s| s.history()).transpose()?;
                    if let Some(saved) = &saved {
                        w.reopen(saved.last_head.as_deref())?;
                    } else {
                        w.create()?;
                    }
                    workspace = Some(w.clone());
                    let mut deps = deps;
                    let cwd = crate::infra::platform::canonicalize(&w.worktree_path)
                        .map_err(|e| e.to_string())?;
                    let gate = Arc::new(WorkerGate {
                        parent: deps.gate.clone(),
                        root: cwd.clone(),
                        source: w.repo.clone(),
                        local_grants: Default::default(),
                    });
                    let confirm = Arc::new(WorkerConfirmation {
                        parent: deps.confirmation.clone(),
                        source: format!("{name} · {description}"),
                    });
                    let shell = build_bash_task_registry(
                        &deps.bash_config,
                        PathBuf::from(&deps.agent_trail_dir)
                            .join("tool-results/subagent-worker")
                            .join(&id),
                        gate.clone(),
                        confirm.clone(),
                        deps.audit.clone(),
                        deps.bash_ast.clone(),
                        Some(cwd.clone()),
                    );
                    shell.set_environment(Some(base));
                    deps.primitive = deps
                        .primitive
                        .scoped_worker(cwd.clone(), gate.clone(), confirm, shell.clone())
                        .map_err(|e| e.to_string())?;
                    let todos = Arc::new(TodosRuntime::open(
                        (&deps.agent_trail_dir).into(),
                        id.clone(),
                        None,
                    ));
                    if saved.is_some() {
                        if todos.snapshot().is_none() {
                            return Err(
                                "Worker todos unavailable; repair its record before resuming"
                                    .into(),
                            );
                        }
                    } else {
                        todos
                            .commit::<crate::AppError>(false, |_| Ok(()))
                            .map_err(|e| e.to_string())?;
                    }
                    let mut ticket = serde_json::to_value(&w).map_err(|e| e.to_string())?;
                    ticket.as_object_mut().expect("workspace object").extend(json!({"id":id,"type":"worker","name":name,"description":description,"slot":number,"todosPath":todos.path()}).as_object().unwrap().clone());
                    deps.agent_registry.record_worker_workspace(
                        &deps.parent_session_id,
                        &id,
                        &name,
                        w.clone(),
                        number.clone(),
                    );
                    details = ticket.clone();
                    let budget = crate::infra::config::compute_context_budget_chars_from_tokens(
                        runtime.main_call.limits.input_budget_tokens,
                    );
                    let discovered = crate::core::project_instructions::discover_rules(
                        &cwd,
                        &cwd,
                        &deps.project_resource_dir,
                        gate.as_ref(),
                    );
                    let (rules, _, _) = crate::core::project_instructions::render_rules(
                        &discovered,
                        &cwd,
                        gate.as_ref(),
                        budget,
                    );
                    let skills = crate::core::skill::discovery::discover_worker(
                        &cwd,
                        &deps.project_resource_dir,
                        &deps.skill_set.read(),
                        &deps.skills_config,
                        gate.as_ref(),
                    );
                    let mut tools = tools;
                    if skills.visible_skills().is_empty() {
                        tools.retain(|v| v["function"]["name"] != "load_skill");
                    }
                    let context = WorkspaceContext {
                        agent_workspace_dir: cwd.display().to_string(),
                        agent_definition_dir: deps.agent_definition_dir.display().to_string(),
                        agent_plans_dir: String::new(),
                        agent_trail_dir: String::new(),
                        tool_lines: None,
                    };
                    let system = build_worker_system_prompt(
                        context,
                        &tools,
                        &skills,
                        &deps.skills_config,
                        budget,
                        rules,
                        &ticket,
                    );
                    deps.skill_set = Arc::new(RwLock::new(skills));
                    let child = ChildSession::for_worker(
                        &deps,
                        runtime,
                        spawn,
                        level,
                        brief,
                        WorkerSession {
                            system,
                            todos,
                            tools,
                            shell,
                            inbox,
                            history,
                        },
                    );
                    sink = child.sink.clone();
                    sink.as_ref()
                        .ok_or("Worker transcript unavailable")?
                        .append_custom_entry(json!({"event":"worker.context","context":ticket}))
                        .map_err(|e| e.to_string())?;
                    rt.write_transcript_custom(json!({"event":"worker.started","task_id":description,"tool_call_id":call,"child_session_id":id,"name":name,"transcript_path":child.transcript_hint}));
                    if let Some(tx) = tx.take() {
                        let _ = tx.send(Ok(ticket));
                    }
                    match child.run().await {
                        AgentRunOutcome::Completed(r) => {
                            let text = super::review::extract_review_text(&r);
                            if text.trim().is_empty() {
                                Err("Worker ended without a report".into())
                            } else {
                                Ok(text)
                            }
                        }
                        AgentRunOutcome::Interrupted(_) => Err("Worker stopped".into()),
                        AgentRunOutcome::Failed(e) => Err(e.to_string()),
                    }
                };
                use futures_util::FutureExt;
                let result: Result<String, String> = std::panic::AssertUnwindSafe(result)
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| Err("Worker panicked during setup or execution".into()));
                if let Some(w) = workspace {
                    details
                        .as_object_mut()
                        .unwrap()
                        .extend(w.finish().as_object().unwrap().clone());
                    // Failed setup has no ticket/row for end-of-turn cleanup. Only retire
                    // a newly allocated, already merged branch; never touch a resumed one.
                    if tx.is_some() && saved.is_none() {
                        w.cleanup_merged_branch();
                    }
                }
                drop(slot);
                drop(lease);
                let label = if token.is_cancelled() {
                    SubagentOutcomeLabel::Interrupted
                } else if result.is_ok() {
                    SubagentOutcomeLabel::Completed
                } else {
                    SubagentOutcomeLabel::Failed
                };
                let status = match label {
                    SubagentOutcomeLabel::Completed => "completed",
                    SubagentOutcomeLabel::Failed => "failed",
                    SubagentOutcomeLabel::Interrupted => "stopped",
                };
                let error = result.as_ref().err().cloned();
                details["report"] = result.unwrap_or_else(|e| e).into();
                let notify = tx.is_none();
                if let Some(tx) = tx {
                    let _ = tx.send(Err(error
                        .clone()
                        .unwrap_or_else(|| "Worker setup failed".into())));
                }
                ChildExit::recorded(
                    SubagentOutcome {
                        child_session_id: id.clone(),
                        subagent_type: SubagentType::Worker,
                        outcome_label: label,
                        error_message: error,
                    },
                    details.to_string(),
                    sink,
                )
                .with_delivery(move || {
                    if notify {
                        batch.publish_worker(&id, status, details);
                    }
                })
            };
            registry
                .start_worker(&parent, tool_call, &title, resume_identity, job)
                .map_err(|e| e.to_string())?;
            rx.await
                .map_err(|_| "Worker stopped before its ticket was ready".to_string())?
        })
    }
}
