use super::*;

impl Worker {
    pub(super) fn command(&mut self, command: Command) -> Result {
        use Command::*;
        self.active()?;
        if (self.view.read_only || self.private) && !command.read_only() {
            return Err("This session is read-only".into());
        }
        match command {
            Refresh => {
                if !self.private {
                    self.catalog()?;
                }
                if self.view.session_id.is_some() {
                    self.history(false)?;
                    if self.client.supports("queued_prompts") {
                        self.sync_queue()?;
                    }
                }
            }
            Search { query } => {
                if self.private {
                    return Err("Private connection is scoped to a single session".into());
                }
                if query.trim().is_empty() {
                    return self.catalog();
                }
                self.supports("session_search")?;
                let results = self
                    .client
                    .search_sessions(&query, Some(100))
                    .map_err(reason)?;
                if results.query != query {
                    return Err("Stale search result".into());
                }
                let mut found = Vec::new();
                for hit in results.titles.into_iter().chain(results.messages) {
                    let mut row = self
                        .view
                        .catalog
                        .iter()
                        .find(|s| s.id == hit.session_id)
                        .cloned()
                        .unwrap_or_else(|| Session {
                            title: if hit.title.is_empty() {
                                hit.session_id.clone()
                            } else {
                                hit.title
                            },
                            status: "Search result".into(),
                            id: hit.session_id,
                            working_dir: None,
                            saved: false,
                            archived: false,
                            archived_at_ms: None,
                            updated_at_ms: Some(hit.timestamp_ms),
                            parent_id: None,
                            worker: None,
                            snippet: None,
                            message_id: None,
                        });
                    row.message_id = hit.message_id;
                    row.snippet = Some(hit.snippet);
                    found.push(row);
                }
                self.view.catalog = found;
            }
            Earlier => self.history(true)?,
            Clean { enabled } => {
                self.supports("bounded_history_v1")?;
                if enabled {
                    self.supports("clean_history_v1")?;
                }
                let previous = mem::replace(&mut self.view.clean, enabled);
                if let Err(error) = self.history(false) {
                    self.view.clean = previous;
                    return Err(error);
                }
            }
            Send { text } => self.submit(text, "send", None, Vec::new(), None)?,
            New { working_dir, text } => {
                if self.view.session_id.is_some() {
                    return Err("Open a new draft first".into());
                }
                self.submit(text, "send", None, Vec::new(), Some(working_dir))?;
            }
            Compose {
                text,
                mode,
                skill,
                files,
                working_dir,
            } => self.submit(text, &mode, skill, files, working_dir)?,
            Answer {
                id,
                revision,
                choice,
                comment,
            } => self.answer(id, revision, Some((choice, comment)), None)?,
            Decline { id, revision } => self.answer(id, revision, None, None)?,
            Form {
                id,
                revision,
                answers,
            } => self.answer(id, revision, None, Some(answers))?,
            Cancel => self.client.cancel(self.id()?).map_err(reason)?,
            Stop => {
                self.supports("force_stop_turn_v1")?;
                self.client.force_stop_turn(self.id()?).map_err(reason)?;
            }
            RetryEgress => {
                if self.view.egress.is_none() {
                    return Err("The attached turn is not waiting for egress".into());
                }
                // An ACK only confirms the probe. The next server phase ends the wait.
                self.client.retry_egress(self.id()?).map_err(reason)?;
            }
            CancelRollout => {
                let rollout = self
                    .session
                    .rollout
                    .as_ref()
                    .ok_or("No cancellable rollout")?;
                self.client
                    .cancel_rollout(self.id()?, rollout)
                    .map_err(reason)?;
            }
            AcknowledgeUncertain => {
                if self.session.sending.is_some() && !self.view.retry_ready {
                    return Err("Waiting for the server".into());
                }
                self.session.sending = None;
                self.view.retry_ready = false;
                self.view.unconfirmed_id = None;
                self.view.delivery = "Unconfirmed delivery dismissed".into();
            }
            Remove { .. }
            | Edit { .. }
            | Hold { .. }
            | Mode { .. }
            | Interrupt { .. }
            | Reorder { .. }
            | RetryQueue { .. } => self.mutate_queue(command)?,
            Models => self.models()?,
            SetModel { model } => {
                if !self.view.models.contains(&model) {
                    return Err("Choose a model listed by this session".into());
                }
                if self.view.session_id.is_none() {
                    self.view.pending_model = Some(model);
                    return Ok(());
                }
                if self.view.running {
                    self.supports("queued_model_switch_v1")?;
                }
                let state = self
                    .client
                    .set_model_switch(self.id()?, &model)
                    .map_err(reason)?;
                self.switch(state, Some(model));
            }
            CancelModel => {
                if self.view.session_id.is_none() {
                    self.view.pending_model = None;
                    return Ok(());
                }
                self.supports("queued_model_switch_v1")?;
                if self.view.pending_model.is_none() {
                    return Err("No pending model switch".into());
                }
                self.client
                    .cancel_pending_model(self.id()?)
                    .map_err(reason)?;
                self.view.pending_model = None;
            }
            Effort { effort } => {
                if self.view.pending_model.is_some()
                    || !self.view.routes.iter().any(|r| {
                        r.available
                            && self.view.model.as_ref() == Some(&r.model)
                            && self.view.provider.as_ref() == Some(&r.provider)
                            && r.reasoning_efforts
                                .as_ref()
                                .is_some_and(|list| list.contains(&effort))
                    })
                {
                    return Err("Effort is not available for the serving model".into());
                }
                self.client
                    .set_reasoning_effort(self.id()?, &effort)
                    .map_err(reason)?;
                self.view.effort = Some(effort);
            }
            Speed { mode } => {
                if !self
                    .view
                    .speed_options
                    .iter()
                    .any(|s| s.mode == mode && s.availability == api::SpeedAvailability::Available)
                {
                    return Err("Speed unavailable for this account".into());
                }
                self.id()?;
                self.view.speed = Some(self.client.set_speed_mode(mode).map_err(reason)?);
            }
            Route { account } => {
                self.view.status = self
                    .client
                    .routing_intent(self.id()?, sdk::RoutingIntentAction::Pin { account })
                    .map_err(reason)?;
            }
            Details { panel } => self.details(&panel)?,
            Compact => self.view.status = self.client.compact(self.id()?).map_err(reason)?,
            Threshold { tokens } => {
                self.supports(api::CONTEXT_BREAKDOWN_CAPABILITY)?;
                let effective = self
                    .client
                    .set_compaction_threshold(self.id()?, tokens)
                    .map_err(reason)?;
                self.view.details = json!({"effective_threshold":effective});
            }
            Shake { confirmation } => {
                self.supports(api::SHAKE_TOOLS_CAPABILITY)?;
                let action = match confirmation {
                    None => api::ShakeToolsAction::Preview,
                    Some(confirmation) if self.view.details["confirmation"] == confirmation => {
                        api::ShakeToolsAction::Apply { confirmation }
                    }
                    Some(_) => return Err("Refresh the tool cleanup preview".into()),
                };
                self.view.details = match self
                    .client
                    .request(ApiRequest::SessionShakeTools {
                        session_id: self.id()?.into(),
                        action,
                    })
                    .map_err(reason)?
                    .event
                {
                    ApiEvent::ShakeTools { result, .. } => json!(result),
                    ApiEvent::Error { message, .. } => return Err(message),
                    _ => return Err("Unexpected cleanup response".into()),
                };
            }
            Transcribe { wav } => {
                self.supports(api::TRANSCRIBE_CAPABILITY)?;
                self.view.transcript = None;
                self.view.transcript =
                    Some(self.client.transcribe_audio(wav, None).map_err(reason)?);
            }
            DismissTranscript => self.view.transcript = None,
            ExtendWorker { calls, seconds } => {
                self.supports("worker_budget_v1")?;
                if !self.local || (calls == 0 && seconds == 0) {
                    return Err("Only the local owner can extend a worker budget".into());
                }
                let mut args = vec!["extend".into()];
                if calls > 0 {
                    args.push(format!("tool_calls={calls}"));
                }
                if seconds > 0 {
                    args.push(format!("runtime_secs={seconds}"));
                }
                self.view.status = self
                    .client
                    .runtime_command(self.id()?, sdk::RuntimeCommand::WorkerBudget, args)
                    .map_err(reason)?
                    .message;
            }
        }
        Ok(())
    }

    fn models(&mut self) -> Result {
        if let Some(id) = self.view.session_id.clone() {
            let (models, current) = self.client.list_models(&id).map_err(reason)?;
            self.view.models = models;
            if current.is_some() {
                self.view.model = current;
            }
            if self.client.supports("runtime_info") {
                let info = self.client.get_runtime_info(&id).map_err(reason)?;
                if info.session_id != id {
                    return Err("Mismatched runtime information".into());
                }
                self.view.model = info.model.or_else(|| self.view.model.take());
                self.view.provider = info.provider;
                self.view.account = info.account_label;
                self.view.effort = info.reasoning_effort;
                self.view.speed = Some(info.speed_mode);
                self.view.speed_options = info.speed_options;
                self.view.routes = info.routes;
            }
        } else {
            self.supports("draft_model_catalog")?;
            let (current, routes) = self.client.list_draft_models().map_err(reason)?;
            self.view.models = routes
                .iter()
                .filter(|r| r.available)
                .map(|r| r.model.clone())
                .collect();
            self.view.model = current;
            self.view.routes = routes;
        }
        Ok(())
    }

    fn details(&mut self, panel: &str) -> Result {
        use sdk::RuntimeCommand;
        self.view.details = Value::Null;
        self.view.details = match panel {
            "context" if self.client.supports(api::CONTEXT_BREAKDOWN_CAPABILITY) => {
                let frame = self
                    .client
                    .request(ApiRequest::SessionContextBreakdown {
                        session_id: self.view.session_id.clone(),
                        model: None,
                        cwd: self.view.working_dir.clone(),
                        summary_only: false,
                        include_snapcompact: true,
                    })
                    .map_err(reason)?;
                match frame.event {
                    ApiEvent::ContextBreakdown { breakdown }
                        if breakdown.session_id == self.view.session_id =>
                    {
                        self.view.prompt_tokens = breakdown.total_tokens;
                        self.view.budget = breakdown.limit_tokens.and_then(|n| n.try_into().ok());
                        json!(breakdown)
                    }
                    ApiEvent::Error { message, .. } => return Err(message),
                    _ => return Err("Unexpected context response".into()),
                }
            }
            "todos" => {
                self.supports("todo_state")?;
                json!(self.client.todo_state(self.id()?).map_err(reason)?)
            }
            "routing" => json!(self.client.routing_view().map_err(reason)?),
            "topics" => json!(
                self.client
                    .list_side_questions(self.id()?)
                    .map_err(reason)?
            ),
            "skills" if self.client.supports(api::DRAFT_SKILLS_CAPABILITY) => {
                self.view.skills = self
                    .client
                    .list_draft_skills(self.view.working_dir.as_deref())
                    .map_err(reason)?;
                json!(self.view.skills)
            }
            "tools" => {
                self.supports("session_tools")?;
                json!(self.client.list_tools(self.id()?).map_err(reason)?)
            }
            "context" | "skills" | "usage" | "cache" | "mode" | "swarm" => {
                self.supports("runtime_commands")?;
                let command = match panel {
                    "context" => RuntimeCommand::Context,
                    "skills" => RuntimeCommand::Skills,
                    "usage" => RuntimeCommand::Usage,
                    "mode" => RuntimeCommand::Mode,
                    "swarm" => RuntimeCommand::Swarm,
                    _ => RuntimeCommand::Cache,
                };
                let result = self
                    .client
                    .runtime_command(self.id()?, command, vec![])
                    .map_err(reason)?;
                if panel == "skills" {
                    self.view.skills = result.data["skills"]
                        .as_array()
                        .or_else(|| result.data.as_array())
                        .cloned()
                        .unwrap_or_default();
                }
                json!(result)
            }
            _ => return Err("Unknown Jcode panel".into()),
        };
        Ok(())
    }
}
