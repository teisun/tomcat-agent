//! ACP method handling, using the existing native command/admission workflow.
//! Only outstanding replies live here: no completed-turn cache, replayable requests or retries.

use std::collections::{hash_map::Entry, HashMap};
use std::sync::{atomic::Ordering, Arc};

use agent_client_protocol::{
    schema::v1 as acp, Client, ConnectionTo, Dispatch, HandleDispatchFrom, Handled, UntypedMessage,
};
use parking_lot::Mutex;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

#[path = "kiro.rs"]
mod kiro;

use super::{events, permissions::PermissionBridge};
use crate::api::serve::{stdin::QueuedCommand, types::*, ServeState};
use crate::core::connector::mcp::{config::McpServerConfig, manager::SessionMcpConfig};

pub(super) struct PendingPrompt {
    request_id: String,
    accepted: bool,
    report_usage: bool,
    pub completion: Option<oneshot::Sender<acp::Result<acp::PromptResponse>>>,
    pub error: Option<String>,
    cancellation: tokio_util::sync::CancellationToken,
}

pub(super) struct Replies {
    pub commands: Mutex<HashMap<String, oneshot::Sender<ResponseFrame>>>,
    pub prompts: Mutex<HashMap<String, PendingPrompt>>,
    pub permissions: Arc<PermissionBridge>,
}

impl Replies {
    pub fn new(input: mpsc::UnboundedSender<QueuedCommand>) -> Self {
        Self {
            commands: Default::default(),
            prompts: Default::default(),
            permissions: Arc::new(PermissionBridge::new(input)),
        }
    }

    pub fn close(&self) {
        self.commands.lock().clear();
        self.prompts.lock().clear();
        self.permissions.close();
    }

    pub fn response(&self, frame: ResponseFrame) {
        // Set this in writer order, not when the prompt future eventually wakes.
        if frame.success
            && frame
                .payload
                .as_ref()
                .is_some_and(|p| p["accepted"] == true)
        {
            if let (Some(session), Some(id)) = (&frame.session_id, &frame.id) {
                if let Some(prompt) = self.prompts.lock().get_mut(session) {
                    if prompt.request_id == *id {
                        prompt.accepted = true;
                    }
                }
            }
        }
        let sender = frame
            .id
            .as_ref()
            .and_then(|id| self.commands.lock().remove(id));
        if let Some(sender) = sender {
            let _ = sender.send(frame);
        }
    }

    pub fn event(&self, event: &Value) {
        let Some(session_id) = event["sessionId"].as_str() else {
            return;
        };
        let mut pending = self.prompts.lock();
        if !pending
            .get(session_id)
            .is_some_and(|prompt| prompt.accepted)
        {
            return;
        }
        if event["type"] == "session_settled" {
            if let Some(prompt) = pending.get_mut(session_id) {
                let Some(completion) = prompt.completion.take() else {
                    return;
                };
                let outcome = if prompt.cancellation.is_cancelled() {
                    Some("interrupted")
                } else {
                    event["outcome"].as_str()
                };
                let result = match outcome {
                    Some("completed") => Ok(acp::PromptResponse::new(acp::StopReason::EndTurn)),
                    Some("interrupted") => Ok(acp::PromptResponse::new(acp::StopReason::Cancelled)),
                    _ => {
                        let mut error = failed(
                            prompt
                                .error
                                .take()
                                .unwrap_or_else(|| "Agent turn failed".into()),
                        );
                        if let Ok(failure) = serde_json::from_value::<
                            crate::infra::events::TurnFailure,
                        >(event["failure"].clone())
                        {
                            use crate::infra::error::{LlmErrorStage, LlmFailureKind};
                            if failure.kind == LlmFailureKind::StreamInterrupted {
                                // Keep the display summary; give hosts a locale-independent diagnostic.
                                // HTTP/account failures deliberately do not enter this branch.
                                let diagnostic = match failure.phase {
                                    Some(LlmErrorStage::Connect) => {
                                        "network error: unable to connect to the model provider"
                                    }
                                    Some(LlmErrorStage::Send) => {
                                        "network error: error sending request to the model provider"
                                    }
                                    Some(LlmErrorStage::ReadTimeout) => {
                                        "network error: i/o timeout waiting for the model provider"
                                    }
                                    _ => "network error: model provider stream disconnected",
                                };
                                error = error.data(Value::String(diagnostic.into()));
                            }
                        }
                        Err(error)
                    }
                };
                let _ = completion.send(result.map(|response| {
                    if prompt.report_usage {
                        response.usage(kiro::prompt_usage(event))
                    } else {
                        response
                    }
                }));
            }
        } else if matches!(event["type"].as_str(), Some("agent_end" | "llm_error")) {
            if let (Some(prompt), Some(error)) = (
                pending.get_mut(session_id),
                event["error"]
                    .as_str()
                    .or_else(|| event["errorMessage"].as_str()),
            ) {
                prompt.error = Some(error.to_owned());
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct Adapter {
    pub state: Arc<ServeState>,
    pub input: mpsc::UnboundedSender<QueuedCommand>,
    pub replies: Arc<Replies>,
    pub(super) kiro: Option<Arc<tokio::sync::Mutex<kiro::Connection>>>,
}

impl HandleDispatchFrom<Client> for Adapter {
    async fn handle_dispatch_from(
        &mut self,
        message: Dispatch,
        connection: ConnectionTo<Client>,
    ) -> acp::Result<Handled<Dispatch>> {
        match message {
            Dispatch::Request(request, responder) if request.method == "initialize" => {
                let initialized = self.initialize(request.params);
                if initialized.is_ok() && self.kiro.is_none() {
                    self.replies.permissions.attach(connection.clone());
                }
                responder.respond_with_result(initialized)?;
            }
            // Do not clone an uninitialized adapter: a queued request could otherwise
            // run as standard ACP after a subsequent initialize enabled discovery.
            Dispatch::Request(_, responder) if !self.state.initialized.load(Ordering::Acquire) => {
                responder.respond_with_result(Err::<Value, _>(failed("not_initialized")))?;
            }
            Dispatch::Request(request, responder) if request.method == "session/prompt" => {
                // Register cancellation in receive order, before spawning any work.
                match decode(request.params).and_then(|request| self.prompt(request)) {
                    Ok(prompt) => {
                        connection.spawn(async move {
                            responder.respond_with_result(prompt.await.and_then(json))
                        })?;
                    }
                    Err(error) => {
                        responder.respond_with_result(Err::<Value, _>(error))?;
                    }
                }
            }
            Dispatch::Request(request, responder) => {
                let adapter = self.clone();
                // Reserve Kiro setup in wire order. Never wait on the SDK reader.
                let setup = self.kiro.as_ref().map(|k| k.clone().try_lock_owned());
                // Do not block the SDK's input loop: cancel, permission replies and EOF
                // must still be observed while bootstrap or a prompt is awaiting its result.
                connection.spawn(async move {
                    let result = match setup {
                        Some(Ok(mut kiro)) => kiro.request(&adapter, request).await,
                        Some(Err(_)) => Err(failed("busy")),
                        None => adapter.request(request).await,
                    };
                    responder.respond_with_result(result)
                })?;
            }
            Dispatch::Notification(notification) if notification.method == "session/cancel" => {
                self.ready()?;
                let request: acp::CancelNotification = decode(notification.params)?;
                let session_id = request.session_id.to_string();
                if self.kiro.is_some()
                    && self.state.active_session_id().as_deref() != Some(session_id.as_str())
                {
                    return Ok(Handled::Yes);
                }
                if let Some(prompt) = self.replies.prompts.lock().get(&session_id) {
                    prompt.cancellation.cancel();
                }
                self.input
                    .send(
                        ServeCommand::Interrupt {
                            id: None,
                            session_id: Some(session_id),
                        }
                        .into(),
                    )
                    .map_err(|_| failed("connection_closed"))?;
            }
            Dispatch::Notification(_) => {}
            Dispatch::Response(result, router) => {
                router.route_with_result(result)?;
            }
        }
        Ok(Handled::Yes)
    }

    fn describe_chain(&self) -> impl std::fmt::Debug {
        "Tomcat ACP v1"
    }
}

impl Adapter {
    fn ready(&self) -> acp::Result<()> {
        if self.state.lifetime.is_cancelled() {
            return Err(failed("connection_closed"));
        }
        if !self.state.initialized.load(Ordering::Acquire) {
            return Err(failed("not_initialized"));
        }
        Ok(())
    }

    fn initialize(&mut self, params: Value) -> acp::Result<Value> {
        let request: acp::InitializeRequest = decode(params)?;
        if self.state.initialized.swap(true, Ordering::SeqCst) {
            return Err(invalid("already_initialized"));
        }
        let client_name = request.client_info.map(|info| info.name);
        if let Some(super::launch::Dialect::Kiro) =
            self.state.acp_options.and_then(|opts| opts.dialect)
        {
            self.kiro = Some(Arc::new(tokio::sync::Mutex::new(kiro::Connection::new(
                client_name.as_deref(),
            ))));
        }
        self.state.set_acp_client_name(client_name);
        let mut capabilities = acp::AgentCapabilities::default();
        capabilities.load_session = true;
        capabilities.mcp_capabilities.http = true;
        capabilities.prompt_capabilities.embedded_context = true;
        json(
            acp::InitializeResponse::new(agent_client_protocol::schema::ProtocolVersion::V1)
                .agent_capabilities(capabilities)
                .agent_info(acp::Implementation::new(
                    "tomcat",
                    env!("CARGO_PKG_VERSION"),
                )),
        )
    }

    async fn request(&self, request: UntypedMessage) -> acp::Result<Value> {
        self.ready()?;
        match request.method.as_str() {
            "session/new" => {
                let request: acp::NewSessionRequest = decode(request.params)?;
                let session_mcp =
                    validate_setup(&request.mcp_servers, &request.additional_directories)?;
                let cwd = request.cwd.to_string_lossy().into_owned();
                let response = self
                    .call(|id| {
                        QueuedCommand::from(ServeCommand::NewSession {
                            id: Some(id),
                            params: NewSessionParams {
                                cwd: Some(cwd),
                                mode: Some(ServeSessionMode::Code),
                                ..Default::default()
                            },
                        })
                        .with_session_mcp(session_mcp)
                    })
                    .await?;
                let id = response
                    .session_id
                    .ok_or_else(|| failed("missing_session_id"))?;
                self.apply_initial_mode(&id).await?;
                if self.kiro.is_some() {
                    return self.kiro_session(&id).await;
                }
                let options = self.config_options(&id).await?;
                json(acp::NewSessionResponse::new(id).config_options(options))
            }
            "session/load" => {
                let request: acp::LoadSessionRequest = decode(request.params)?;
                let session_mcp =
                    validate_setup(&request.mcp_servers, &request.additional_directories)?;
                let id = request.session_id.to_string();
                self.call(|request_id| {
                    QueuedCommand::from(ServeCommand::LoadExternalSession {
                        id: Some(request_id),
                        session_id: id.clone(),
                        cwd: request.cwd.to_string_lossy().into_owned(),
                    })
                    .with_session_mcp(session_mcp)
                })
                .await
                .map_err(|error| match error.message.as_str() {
                    "missing_session_record" if self.kiro.is_some() => failed("session not found"),
                    "missing_session_record" => failed("unknown_session"),
                    _ => error,
                })?;
                self.replay(&id).await?;
                self.apply_initial_mode(&id).await?;
                if self.kiro.is_some() {
                    return self.kiro_session(&id).await;
                }
                let options = self.config_options(&id).await?;
                json(acp::LoadSessionResponse::new().config_options(options))
            }
            "session/set_config_option" => {
                let request: acp::SetSessionConfigOptionRequest = decode(request.params)?;
                let value = request
                    .value
                    .as_value_id()
                    .ok_or_else(|| invalid("configuration must be a select value"))?
                    .to_string();
                let config_id = request.config_id.to_string();
                let session_id = request.session_id.to_string();
                if config_id == "model" {
                    self.set_model(&session_id, value).await?;
                } else if config_id == "effort" {
                    self.set_effort(&session_id, &value).await?;
                } else if config_id == "agent_mode" {
                    self.set_mode(&session_id, parse_choice(&value)?).await?;
                } else {
                    use crate::core::plan_runtime::interaction::InteractionPolicySetting;
                    let setting = match config_id.as_str() {
                        "plan_review" => InteractionPolicySetting::Review(parse_choice(&value)?),
                        "question_policy" => {
                            InteractionPolicySetting::Questions(parse_choice(&value)?)
                        }
                        "plan_start" => InteractionPolicySetting::Start(parse_choice(&value)?),
                        "mode_switch" => {
                            InteractionPolicySetting::ModeSwitch(parse_choice(&value)?)
                        }
                        _ => return Err(invalid("unknown_config_option")),
                    };
                    self.call(|id| ServeCommand::SetInteractionPolicy {
                        id: Some(id),
                        session_id: Some(session_id.clone()),
                        setting,
                    })
                    .await?;
                }
                json(acp::SetSessionConfigOptionResponse::new(
                    self.config_options(&session_id).await?,
                ))
            }
            _ => Err(acp::Error::method_not_found()),
        }
    }

    async fn set_model(&self, session_id: &str, model: String) -> acp::Result<()> {
        self.call(|id| ServeCommand::SetModel {
            id: Some(id),
            session_id: Some(session_id.into()),
            model,
        })
        .await?;
        Ok(())
    }

    async fn set_effort(&self, session_id: &str, value: &str) -> acp::Result<()> {
        let level = if value == "default" {
            None
        } else {
            Some(
                crate::core::llm::ThinkingLevel::parse(value)
                    .filter(|level| level.as_str() == value)
                    .ok_or_else(|| invalid("invalid_thinking_level"))?,
            )
        };
        self.call(|id| ServeCommand::SetSessionThinkingLevel {
            id: Some(id),
            session_id: Some(session_id.into()),
            level,
        })
        .await?;
        Ok(())
    }

    async fn apply_initial_mode(&self, session_id: &str) -> acp::Result<()> {
        if let Some(mode) = self.state.acp_options.and_then(|options| options.mode) {
            self.set_mode(session_id, mode).await.map_err(|error| {
                tracing::warn!(%session_id, %error, "ACP initial mode configuration failed");
                failed("session_config_failed")
            })?;
        }
        Ok(())
    }

    async fn set_mode(
        &self,
        session_id: &str,
        mode: crate::core::session::AgentMode,
    ) -> acp::Result<()> {
        let slot = self
            .state
            .registry
            .get(session_id)
            .ok_or_else(|| failed("unknown_session"))?;
        if !self.state.controls(&slot) {
            return Err(failed("read_only_session"));
        }
        let state = self
            .call(|id| ServeCommand::GetState {
                id: Some(id),
                session_id: Some(session_id.to_owned()),
            })
            .await?
            .payload
            .unwrap_or_default();
        if state["agentMode"] != mode.as_str() {
            self.call(|id| ServeCommand::SetPlanMode {
                id: Some(id),
                session_id: Some(session_id.to_owned()),
                action: match mode {
                    crate::core::session::AgentMode::Chat => SetPlanModeAction::Exit,
                    crate::core::session::AgentMode::Plan => SetPlanModeAction::Enter,
                },
                plan_id: None,
            })
            .await?;
        }
        Ok(())
    }

    async fn call<C: Into<QueuedCommand> + Send>(
        &self,
        command: impl FnOnce(String) -> C,
    ) -> acp::Result<ResponseFrame> {
        self.native(command(uuid::Uuid::new_v4().to_string())).await
    }

    async fn native(&self, command: impl Into<QueuedCommand>) -> acp::Result<ResponseFrame> {
        self.ready()?;
        let command = command.into();
        let id = command
            .command
            .command_id()
            .ok_or_else(|| failed("missing_internal_request_id"))?
            .to_owned();
        self.await_response(id, || self.input.send(command).is_ok())
            .await
    }

    async fn await_response(
        &self,
        id: String,
        enqueue: impl FnOnce() -> bool,
    ) -> acp::Result<ResponseFrame> {
        let (sender, response) = oneshot::channel();
        self.replies.commands.lock().insert(id.clone(), sender);
        if !enqueue() {
            self.replies.commands.lock().remove(&id);
            return Err(failed("connection_closed"));
        }
        let response = response.await.map_err(|_| failed("connection_closed"))?;
        if !response.success {
            return Err(failed(
                response.error.unwrap_or_else(|| "Command failed".into()),
            ));
        }
        Ok(response)
    }

    fn prompt(
        &self,
        request: acp::PromptRequest,
    ) -> acp::Result<
        impl std::future::Future<Output = acp::Result<acp::PromptResponse>> + Send + 'static,
    > {
        self.ready()?;
        let text = prompt_text(request.prompt)?;
        let session_id = request.session_id.to_string();
        let kiro = self
            .kiro
            .as_ref()
            .map(|k| k.clone().try_lock_owned())
            .transpose()
            .map_err(|_| failed("busy"))?;
        if let Some(connection) = &kiro {
            connection.allow_prompt(self, &session_id)?;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let (completion, result) = oneshot::channel();
        let cancellation = self.state.lifetime.child_token();
        {
            let mut pending = self.replies.prompts.lock();
            match pending.entry(session_id.clone()) {
                Entry::Occupied(_) => return Err(failed("busy")),
                Entry::Vacant(entry) => {
                    entry.insert(PendingPrompt {
                        request_id: id.clone(),
                        accepted: false,
                        report_usage: kiro.is_some(),
                        completion: Some(completion),
                        cancellation: cancellation.clone(),
                        error: None,
                    });
                }
            }
        }
        let adapter = self.clone();
        Ok(async move {
            let outcome = async {
                let completion = async {
                    adapter
                        .native(QueuedCommand {
                            command: ServeCommand::Prompt {
                                id: Some(id.clone()),
                                session_id: Some(session_id.clone()),
                                text,
                                params: Default::default(),
                            },
                            turn_token: Some(cancellation.clone()),
                            session_mcp: None,
                        })
                        .await?;
                    result.await.map_err(|_| failed("connection_closed"))?
                };
                tokio::pin!(completion);
                let stop = || async {
                    // EOF belongs to the existing disconnect cleanup, not this turn.
                    if adapter.state.lifetime.is_cancelled() {
                        return Ok(());
                    }
                    adapter
                        .state
                        .finish_cancelled_turn(&session_id)
                        .await
                        .map_err(|error| failed(error.to_string()))
                };
                // Both acceptance and session_settled pass through the output writer.
                // Stop work independently of that backpressure; keep the terminal
                // and pending-prompt ownership behind the same ordered output.
                tokio::select! {
                    response = &mut completion => {
                        let response = response?;
                        if response.stop_reason == acp::StopReason::Cancelled {
                            stop().await?;
                        }
                        Ok(response)
                    }
                    _ = cancellation.cancelled() => {
                        let (response, stopped) = tokio::join!(&mut completion, stop());
                        let response = response?;
                        stopped?;
                        Ok(response)
                    }
                }
            }
            .await;
            drop(kiro);
            let mut pending = adapter.replies.prompts.lock();
            if pending
                .get(&session_id)
                .is_some_and(|prompt| prompt.request_id == id)
            {
                pending.remove(&session_id);
            }
            outcome
        })
    }

    pub(super) async fn config_options(
        &self,
        session_id: &str,
    ) -> acp::Result<Vec<acp::SessionConfigOption>> {
        let state = self
            .call(|id| ServeCommand::GetState {
                id: Some(id),
                session_id: Some(session_id.into()),
            })
            .await?
            .payload
            .unwrap_or_default();
        let current = state["model"]
            .as_str()
            .ok_or_else(|| failed("missing_session_model"))?;
        let catalog = self
            .call(|id| ServeCommand::ListModels { id: Some(id) })
            .await?
            .payload
            .unwrap_or_default();
        let choices = catalog["models"]
            .as_array()
            .ok_or_else(|| failed("missing_model_catalog"))?
            .iter()
            .filter_map(|model| {
                model["id"].as_str().map(|id| {
                    acp::SessionConfigSelectOption::new(
                        id.to_owned(),
                        model["name"].as_str().unwrap_or(id),
                    )
                })
            })
            .collect::<Vec<_>>();
        let mut effort_choices = vec![acp::SessionConfigSelectOption::new("default", "Default")];
        if let Some(levels) = catalog["models"]
            .as_array()
            .and_then(|models| models.iter().find(|model| model["id"] == current))
            .and_then(|model| model["supportedReasoningLevels"].as_array())
        {
            effort_choices.extend(levels.iter().filter_map(Value::as_str).map(|level| {
                acp::SessionConfigSelectOption::new(level.to_owned(), level.to_owned())
            }));
        }
        let slot = self
            .state
            .registry
            .get(session_id)
            .ok_or_else(|| failed("unknown_session"))?;
        let entry = slot
            .ctx
            .session_runtime
            .session
            .current_session_entry()
            .map_err(|error| failed(error.to_string()))?;
        let effort = if effort_choices.len() > 1
            && entry
                .as_ref()
                .and_then(|entry| entry.thinking_level.as_deref())
                .and_then(crate::core::llm::ThinkingLevel::parse)
                .is_some()
        {
            slot.ctx
                .resolve_thinking_level(current, entry.as_ref())
                .as_str()
                .to_owned()
        } else {
            "default".to_owned()
        };
        use crate::core::plan_runtime::{
            ModeSwitchPolicy, PlanReviewPolicy, PlanStartPolicy, QuestionPolicy,
        };
        Ok(vec![
            acp::SessionConfigOption::select("model", "Model", current.to_owned(), choices)
                .category(acp::SessionConfigOptionCategory::Model),
            acp::SessionConfigOption::select(
                "agent_mode",
                "Session Mode",
                state["agentMode"]
                    .as_str()
                    .ok_or_else(|| failed("missing_session_mode"))?
                    .to_owned(),
                vec![
                    acp::SessionConfigSelectOption::new("chat", "Chat"),
                    acp::SessionConfigSelectOption::new("plan", "Plan"),
                ],
            )
            .category(acp::SessionConfigOptionCategory::Mode),
            acp::SessionConfigOption::select("effort", "Reasoning Effort", effort, effort_choices)
                .category(acp::SessionConfigOptionCategory::ThoughtLevel),
            policy_option::<PlanReviewPolicy>("plan_review", "Plan Review", &state["planReview"])?,
            policy_option::<QuestionPolicy>(
                "question_policy",
                "Question Policy",
                &state["questionPolicy"],
            )?,
            policy_option::<PlanStartPolicy>("plan_start", "Plan Start", &state["planStart"])?,
            policy_option::<ModeSwitchPolicy>(
                "mode_switch",
                "Mode Switch Confirmation",
                &state["modeSwitch"],
            )?,
        ])
    }

    async fn replay(&self, session_id: &str) -> acp::Result<()> {
        use crate::core::session::transcript::{TranscriptEntry, TranscriptReader};

        let slot = self
            .state
            .registry
            .get(session_id)
            .ok_or_else(|| failed("unknown_session"))?;
        let path = slot
            .ctx
            .session_runtime
            .session
            .transcript_path(&slot.session_id);
        let id = slot.session_id.clone();
        let mut reader = tokio::task::spawn_blocking(move || TranscriptReader::open(&path, &id))
            .await
            .map_err(|e| failed(e.to_string()))?
            .map_err(|e| failed(e.to_string()))?;
        loop {
            self.ready()?;
            let id = session_id.to_owned();
            let (next, lines) =
                tokio::task::spawn_blocking(move || -> Result<_, crate::AppError> {
                    let Some(entries) = reader.next_batch()? else {
                        return Ok((reader, None));
                    };
                    let mut lines = Vec::new();
                    for entry in entries {
                        if let TranscriptEntry::Message(entry) = entry {
                            for update in events::history_updates(entry.message) {
                                lines.push(events::notification(&id, update)?);
                            }
                        }
                    }
                    Ok((reader, Some(lines)))
                })
                .await
                .map_err(|e| failed(e.to_string()))?
                .map_err(|e| failed(e.to_string()))?;
            reader = next;
            let Some(lines) = lines else { return Ok(()) };
            if lines.is_empty() {
                continue;
            }
            for line in lines {
                self.state
                    .writer
                    .send(OutFrame::Acp {
                        session_id: Some(session_id.into()),
                        line,
                    })
                    .map_err(|e| failed(e.to_string()))?;
            }
            // A session-scoped response is consumed internally by the single writer.
            // Even the last batch must drain before the SDK queues a global reply.
            let id = uuid::Uuid::new_v4().to_string();
            let marker = ResponseFrame::ok(Some(id.clone()), Some(session_id.into()), None);
            self.await_response(id, || {
                self.state.writer.send(OutFrame::Response(marker)).is_ok()
            })
            .await?;
        }
    }
}

fn parse_choice<T: clap::ValueEnum>(value: &str) -> acp::Result<T> {
    T::from_str(value, false).map_err(invalid)
}

fn policy_option<T: clap::ValueEnum>(
    id: &str,
    name: &str,
    current: &Value,
) -> acp::Result<acp::SessionConfigOption> {
    let current = current
        .as_str()
        .ok_or_else(|| failed(format!("missing_{id}")))?;
    parse_choice::<T>(current)?;
    let options = T::value_variants()
        .iter()
        .filter_map(|value| value.to_possible_value())
        .map(|value| {
            acp::SessionConfigSelectOption::new(
                value.get_name().to_owned(),
                value.get_name().to_owned(),
            )
        })
        .collect::<Vec<_>>();
    Ok(acp::SessionConfigOption::select(
        id.to_owned(),
        name.to_owned(),
        current.to_owned(),
        options,
    ))
}

fn validate_setup(
    mcp: &[acp::McpServer],
    directories: &[std::path::PathBuf],
) -> acp::Result<SessionMcpConfig> {
    if !directories.is_empty() {
        return Err(invalid("additional_directories is not supported"));
    }
    let mut servers = std::collections::BTreeMap::new();
    for server in mcp {
        let mut config = McpServerConfig::default();
        let name = match server {
            acp::McpServer::Stdio(server) => {
                config.command = server.command.to_string_lossy().into_owned();
                config.args = server.args.clone();
                config.env = server
                    .env
                    .iter()
                    .map(|e| (e.name.clone(), e.value.clone()))
                    .collect();
                crate::infra::platform::EnvironmentSnapshot::from_values(config.env.clone())
                    .map_err(|e| invalid(e.to_string()))?;
                &server.name
            }
            acp::McpServer::Http(server) => {
                config.url = Some(server.url.clone());
                for header in &server.headers {
                    reqwest::header::HeaderName::try_from(header.name.as_str())
                        .map_err(|_| invalid("invalid MCP HTTP header name"))?;
                    reqwest::header::HeaderValue::try_from(header.value.as_str())
                        .map_err(|_| invalid("invalid MCP HTTP header value"))?;
                }
                config.headers = server
                    .headers
                    .iter()
                    .map(|h| (h.name.clone(), h.value.clone()))
                    .collect();
                &server.name
            }
            _ => {
                return Err(invalid(
                    "unsupported MCP transport; use stdio or Streamable HTTP",
                ))
            }
        };
        config.validate(name).map_err(|e| invalid(e.to_string()))?;
        if servers.insert(name.clone(), config).is_some() {
            return Err(invalid("duplicate session MCP server name"));
        }
    }
    Ok(SessionMcpConfig(servers))
}

fn prompt_text(blocks: Vec<acp::ContentBlock>) -> acp::Result<String> {
    let mut parts = Vec::new();
    for block in blocks {
        match block {
            acp::ContentBlock::Text(text) => parts.push(text.text),
            acp::ContentBlock::ResourceLink(link) => {
                parts.push(format!("Referenced resource: {} ({})", link.name, link.uri))
            }
            acp::ContentBlock::Resource(resource) => match resource.resource {
                acp::EmbeddedResourceResource::TextResourceContents(text) => {
                    parts.push(format!("Resource {}:\n{}", text.uri, text.text))
                }
                _ => return Err(invalid("binary embedded resources are not supported")),
            },
            _ => return Err(invalid("unsupported prompt content type")),
        }
    }
    let text = parts.join("\n");
    if text.trim().is_empty() {
        return Err(invalid("empty prompt"));
    }
    Ok(text)
}

pub(super) fn failed(message: impl Into<String>) -> acp::Error {
    acp::Error::new(-32603, message)
}
fn invalid(message: impl Into<String>) -> acp::Error {
    acp::Error::new(-32602, message)
}
fn decode<T: DeserializeOwned>(value: Value) -> acp::Result<T> {
    serde_json::from_value(value).map_err(|e| invalid(e.to_string()))
}
fn json(value: impl Serialize) -> acp::Result<Value> {
    serde_json::to_value(value).map_err(|e| failed(e.to_string()))
}

#[cfg(test)]
#[path = "tests/setup_test.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/prompt_failure_test.rs"]
mod prompt_failure_test;
