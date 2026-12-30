use super::*;

impl Worker {
    pub(super) fn command(&mut self, command: Command) -> Result {
        use Command::*;
        self.active()?;
        if (self.view.read_only || self.private) && !command.read_only() {
            return Err("This session is read-only".into());
        }
        if (self.view.read_only || self.private)
            && (matches!(&command, Models)
                || matches!(&command, Details { panel } if matches!(panel.as_str(), "usage" | "routing" | "cache")))
        {
            return Err("Account information requires a writable attachment".into());
        }
        match command {
            Surface(intent) => {
                // A patch or withdrawal may have arrived while waiting for the click.
                for i in 0..256 {
                    let Some(event) = self
                        .events
                        .as_ref()
                        .and_then(|s| s.next_timeout(Duration::ZERO))
                    else {
                        break;
                    };
                    self.event(event);
                    if i == 255 {
                        return Err("The conversation is updating. Review the latest card.".into());
                    }
                }
                self.active()?;
                let session = self.id()?.to_owned();
                let result = self
                    .session
                    .surfaces
                    .respond(&self.client, &session, intent);
                self.view.surfaces = self.session.surfaces.cards();
                result?;
            }
            Refresh => {
                if !self.private {
                    self.catalog()?;
                }
                if self.view.session_id.is_some() {
                    self.history(false)?;
                    if self.session.resume.is_none() && self.client.supports("queued_prompts") {
                        self.sync_queue()?;
                    }
                }
            }
            Rename { id, title, profile } => {
                self.supports("sessions")?;
                if !self.view.catalog.iter().any(|row| row.id == id) {
                    return Err("The selected session left the catalog.".into());
                }
                // The native bridge applies RenameSession to the attached chat.
                // Opening a sidebar menu must not rebind the active composer.
                if self.view.session_id.as_deref() == Some(&id) {
                    self.client
                        .rename_session(&id, Some(title))
                        .map_err(reason)?;
                } else {
                    let client = profile.dial()?;
                    if client.openrig_self_host_id() != self.client.openrig_self_host_id()
                        || client.runtime_identity != self.client.runtime_identity
                    {
                        return Err("The selected server changed. Reconnect first.".into());
                    }
                    self.active()?;
                    let session = client.attach_session(&id).map_err(reason)?;
                    if session.session_id != id {
                        let _ = client.detach_session(&session.session_id);
                        return Err("The server returned a different session.".into());
                    }
                    let result = self
                        .active()
                        .and_then(|_| client.rename_session(&id, Some(title)).map_err(reason));
                    let _ = client.detach_session(&id);
                    result?;
                }
                self.catalog()?;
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
                            agent_label: None,
                            spawn_grant: Value::Null,
                            swarm_status: None,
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
            TaskOutput { task_id } => {
                self.supports(api::BACKGROUND_TASKS_CAPABILITY)?;
                let owner = self.id()?.to_owned();
                if let Some(wanted) = &task_id
                    && !self.view.background["tasks"]
                        .as_array()
                        .is_some_and(|tasks| {
                            tasks.iter().any(|t| t["task_id"].as_str() == Some(wanted))
                        })
                {
                    return Err("Choose a task on this session.".into());
                }
                self.session.output_task = None;
                if self.view.background.is_object() {
                    self.view.background["output"] = Value::Null;
                }
                let reply = self
                    .client
                    .request(ApiRequest::WatchBackgroundTasks {
                        session_id: owner.clone(),
                        task_id: task_id.clone(),
                    })
                    .map_err(reason)?;
                self.active()?;
                match reply.event {
                    ApiEvent::BackgroundTasks {
                        session_id,
                        snapshot,
                    } if session_id == owner => {
                        if snapshot
                            .output
                            .as_ref()
                            .is_some_and(|o| Some(&o.task_id) != task_id.as_ref())
                        {
                            return Err("Mismatched task output.".into());
                        }
                        self.trace_tasks(&snapshot);
                        self.session.output_task = task_id;
                        self.view.background = json!(snapshot);
                    }
                    ApiEvent::Error { message, .. } => return Err(message),
                    _ => return Err("Expected the task list for this session.".into()),
                }
            }
            Side(action) => self.side(action)?,
            ForkTopic => {
                let parent = self.id()?.to_owned();
                self.fork_topic(&parent)?;
            }
            Earlier => self.history(true)?,
            Clean { enabled, anchor } => {
                self.supports("bounded_history_v1")?;
                if enabled {
                    self.supports("clean_history_v1")?;
                }
                // Publish the new projection only once it spans the row being read.
                // Keep the current page if the bridge disconnects partway through.
                let anchor = anchor.filter(|id| {
                    self.view
                        .rows
                        .iter()
                        .any(|r| &r.id == id && !r.live && (!enabled || r.role != "tool"))
                });
                let previous = mem::replace(&mut self.view.clean, enabled);
                let trace = mem::take(&mut self.view.trace);
                let tracker = mem::take(&mut self.session.trace);
                let rows = mem::take(&mut self.view.rows);
                self.view
                    .rows
                    .extend(rows.iter().filter(|r| r.live).cloned());
                let cursor = self.session.before.take();
                let seen = mem::take(&mut self.session.cursor_history);
                let result = self.history(false).and_then(|_| {
                    if let Some(id) = anchor {
                        // Bound a single toggle if an old ID vanished during compaction.
                        for _ in 0..32 {
                            if !self.view.earlier || self.view.rows.iter().any(|r| r.id == id) {
                                break;
                            }
                            self.history(true)?;
                        }
                    }
                    Ok(())
                });
                if let Err(error) = result {
                    self.view.clean = previous;
                    self.view.trace = trace;
                    self.session.trace = tracker;
                    self.view.rows = rows;
                    self.view.earlier = cursor.is_some();
                    self.session.before = cursor;
                    self.session.cursor_history = seen;
                    return Err(error);
                }
            }
            Send { text } => self.submit(
                text,
                "send",
                None,
                Vec::new(),
                None,
                false,
                vec![],
                Default::default(),
            )?,
            New { working_dir, text } => {
                if self.view.session_id.is_some() {
                    return Err("Open a new draft first".into());
                }
                self.submit(
                    text,
                    "send",
                    None,
                    Vec::new(),
                    Some(working_dir),
                    false,
                    vec![],
                    Default::default(),
                )?;
            }
            Compose {
                text,
                mode,
                skill,
                pinned,
                files,
                pastes,
                working_dir,
                context_folders,
            } => self.submit(
                text,
                &mode,
                skill,
                files,
                working_dir,
                pinned,
                pastes,
                context_folders,
            )?,
            Decide { votes } => self.decide(votes)?,
            AnswerImage {
                stamp,
                question,
                label,
                path,
            } => {
                self.answer_image(&stamp, question, label, &path)?;
            }
            AnswerFiles {
                stamp,
                question,
                label,
                field,
                files,
                retired,
            } => {
                self.answer_files(&stamp, question, label, field, files, &retired)?;
            }
            RemoveAnswerImage { stamp, image } => self.remove_answer_image(&stamp, &image)?,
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
            CancelRollout { id } => {
                if self.view.cancellable_rollout.as_ref() != Some(&id) {
                    return Err("The update is no longer waiting for this session.".into());
                }
                self.client
                    .cancel_rollout(self.id()?, &id)
                    .map_err(reason)?;
                // Waiting ends when the server releases the hold. An ACK
                // only disables repeated clicks against the same checkpoint.
                self.view.cancellable_rollout = None;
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
            RefreshAccountUsage => self.refresh_account_usage()?,
            Models => {
                self.models()?;
                self.view.routing = Value::Null;
                if self.view.session_id.is_some() && self.client.supports(sdk::ROUTE_PIN_CAPABILITY)
                {
                    self.refresh_pin()?;
                }
                if self.client.supports(sdk::ROUTING_CAPABILITY) {
                    self.view.routing = json!(self.client.routing_view().map_err(reason)?);
                    self.view.resolve_account();
                }
            }
            Route { .. }
                if !self.client.supports(sdk::ROUTE_PIN_CAPABILITY)
                    || !self.client.supports("runtime_info") =>
            {
                // Legacy Pin is inherited by child sessions. Never write a
                // broader policy as a substitute for this session's route.
                return Err("Update Jcode to select an account for this chat.".into());
            }
            SetModel { .. }
            | CancelModel
            | Effort { .. }
            | Speed { .. }
            | PersistentBudget { .. }
            | Route { .. }
                if self.view.session_id.is_none() =>
            {
                return self.view.draft_choice(command);
            }
            SetModel { model } => {
                self.check_session_pin()?;
                if self.view.route_pin.is_some() {
                    return Err("Review the pinned route before changing the model.".into());
                }
                if !self.view.models.contains(&model)
                    || (self.view.routes.iter().any(|r| r.model == model)
                        && !self
                            .view
                            .routes
                            .iter()
                            .any(|r| r.model == model && r.available))
                {
                    return Err("Choose a model listed by this session".into());
                }
                if self.view.running {
                    self.supports("queued_model_switch_v1")?;
                }
                let state = self
                    .client
                    .set_model_switch(self.id()?, &model)
                    .map_err(reason)?;
                if matches!(state, api::ModelSwitchState::Applied) {
                    self.view.route_blocked = false;
                }
                self.switch(state, Some(model));
                if matches!(state, api::ModelSwitchState::Applied)
                    && self.client.supports("runtime_info")
                {
                    self.runtime_info()?;
                }
            }
            CancelModel => {
                self.supports("queued_model_switch_v1")?;
                if self.view.pending_model.is_none() {
                    return Err("No pending model switch".into());
                }
                self.client
                    .cancel_pending_model(self.id()?)
                    .map_err(reason)?;
                self.view.pending_model = None;
                self.view.route_blocked = false;
            }
            Effort { effort } => {
                self.ensure_pin_setting(false)?;
                if self.view.pending_model.is_some()
                    || !self.view.routes.iter().any(|r| {
                        r.available
                            && self.view.model.as_ref() == Some(&r.model)
                            && self.view.matches_provider(&r.provider)
                            && r.account.as_ref().is_none_or(|account| {
                                self.view.serving_account.as_ref() == Some(account)
                                    || (self.view.account.is_none()
                                        && self
                                            .view
                                            .routes
                                            .iter()
                                            .filter(|other| {
                                                other.available
                                                    && other.model == r.model
                                                    && other.provider == r.provider
                                            })
                                            .count()
                                            == 1)
                            })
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
                if self.view.route_pin.is_some() {
                    self.runtime_info()?;
                    if self.view.effort.as_ref() != Some(&effort) {
                        self.view.route_blocked = true;
                        return Err(
                            "Prompt held. Jcode did not confirm effort. Review this route.".into(),
                        );
                    }
                } else {
                    self.view.effort = Some(effort);
                    self.refresh_duration()?;
                }
            }
            PersistentBudget { minutes } => {
                self.ensure_pin_setting(false)?;
                if self.view.running || self.view.pending_model.is_some() {
                    return Err("Wait for the turn to finish before changing its duration.".into());
                }
                self.view.check_minutes(minutes)?;
                self.set_duration(minutes)?;
            }
            Speed { mode } => {
                self.ensure_pin_setting(mode == api::SpeedMode::Standard)?;
                if self.view.pending_model.is_some() || !self.view.speed_available(mode) {
                    return Err("Speed unavailable for this account".into());
                }
                self.id()?;
                self.view.speed = Some(self.client.set_speed_mode(mode).map_err(reason)?);
                if self.view.speed != Some(mode) {
                    self.view.route_blocked = true;
                    return Err("Prompt held. The server selected a different speed.".into());
                }
            }
            Route {
                account,
                model,
                observed_model,
                provider,
                api_method,
            } => self.session_account(account, model, observed_model, provider, api_method)?,
            Details { panel } => self.details(&panel)?,
            SkillCatalog { cwd } => self.skill_catalog(cwd.as_deref())?,
            PinSkill { name, enabled } => self.pin_skill(name, enabled)?,
            CancelPin { name } => self.cancel_pin(&name)?,
            Suggestion { id, action } => self.suggestion(id, &action)?,
            Mcp {
                action,
                server,
                revision,
                uri,
            } => {
                self.mcp_action(&action, server, revision, uri)?;
            }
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
                    ApiEvent::ShakeTools { session_id, result }
                        if Some(&session_id) == self.view.session_id.as_ref() =>
                    {
                        json!(result)
                    }
                    ApiEvent::Error { message, .. } => return Err(message),
                    _ => return Err("Unexpected cleanup response".into()),
                };
            }
            Transcribe { wav } => self.transcribe(wav)?,
            LiveTranscript(result) => {
                self.check_transcription(crate::voice::STREAM)?;
                self.view.transcribing = true;
                self.session.voice = Some(result);
            }
            VoiceSettings { backend, expected } => {
                if self.private || !self.local || self.view.read_only {
                    return Err("Voice settings belong to the owning machine.".into());
                }
                self.view.voice = Some(crate::voice::settings(backend, expected)?);
            }
            DismissTranscript => {
                // Drop only this delivery channel. Audio already submitted to
                // the configured provider may still be processed there.
                self.session.voice = None;
                self.view.transcribing = false;
                self.view.transcript = None;
            }
            SetGrant {
                target,
                version,
                values,
            } => self.set_grant(&target, &version, values)?,
            WorkerBudget { target } => self.worker_budget(&target, None)?,
            ExtendWorker {
                target,
                calls,
                seconds,
                requests,
            } => {
                self.worker_budget(&target, Some((calls, seconds, requests)))?;
            }
        }
        Ok(())
    }

    fn check_transcription(&self, capability: &str) -> Result {
        self.supports(capability)?;
        if self.view.transcript.is_some() || self.session.voice.is_some() {
            return Err("Review or discard the previous recording before starting another.".into());
        }
        Ok(())
    }

    fn transcribe(&mut self, wav: Vec<u8>) -> Result {
        self.check_transcription(api::TRANSCRIBE_CAPABILITY)?;
        let client = self.client.clone();
        let current = self.current.clone();
        let generation = self.view.generation;
        // The SDK can wait up to ten minutes. Keep draining session events,
        // including approval requests, while this particular binding waits.
        let rx = self.view.wav.start(move || {
            if current.load(Ordering::Acquire) != generation {
                return Err("Transcription interrupted".into());
            }
            client.transcribe_audio(wav, None).map_err(reason)
        })?;
        self.view.transcribing = true;
        self.session.voice = Some(rx);
        Ok(())
    }

    pub(super) fn poll_dictation(&mut self) -> bool {
        let Some(rx) = &self.session.voice else {
            return false;
        };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => self.view.error = Some("Transcription interrupted".into()),
            Ok(Err(message)) => self.view.error = Some(message),
            Ok(Ok(text)) if text.trim().is_empty() => {
                self.view.error = Some("No speech recognized.".into());
            }
            Ok(Ok(text)) => {
                self.view.transcript_id += 1;
                self.view.transcript = Some(text);
            }
        }
        self.view.transcribing = false;
        self.session.voice = None;
        true
    }

    pub(super) fn runtime_info(&mut self) -> Result {
        let info = self.client.get_runtime_info(self.id()?).map_err(reason)?;
        if info.session_id != self.id()? {
            return Err("Mismatched runtime information".into());
        }
        self.view.model = info.model;
        self.view.provider = info.provider;
        self.view.account = info.account_label;
        self.view.auth_method = info.auth_method;
        self.view.effort = info.reasoning_effort;
        self.view.speed = Some(info.speed_mode);
        self.view.speed_options = info.speed_options;
        self.view.routes = info.routes;
        self.usage_catalog();
        self.view.resolve_account();
        self.view.api_speed_probe = self.view.matches_provider("OpenAI")
            && self.view.auth_method.as_deref() == Some("api_key");
        self.refresh_duration()
    }

    pub(super) fn models(&mut self) -> Result {
        if let Some(id) = self.view.session_id.clone() {
            let (models, current) = self.client.list_models(&id).map_err(reason)?;
            self.view.models = models;
            if current.is_some() {
                self.view.model = current;
            }
            if self.client.supports("runtime_info") {
                let fallback = self.view.model.clone();
                self.runtime_info()?;
                self.view.model = self.view.model.take().or(fallback);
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
            self.view.default_model = self.view.model.clone();
            self.view.routes = routes;
            self.usage_catalog();
            self.view.resolve_saved_choice();
            self.view.draft_choices();
        }
        Ok(())
    }

    fn cache_report(&self) -> Result<Value> {
        use std::collections::{BTreeMap, BTreeSet};
        let root = self.id()?;
        if root.is_empty() || self.private || self.view.read_only {
            return Err("Open a writable session to inspect usage".into());
        }
        let mut known = BTreeSet::from([root.to_owned()]);
        let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (parent, id) in self
            .view
            .catalog
            .iter()
            .map(|s| (s.parent_id.as_deref(), s.id.as_str()))
            .chain(
                self.view
                    .workers
                    .iter()
                    .map(|w| (w.parent_session_id.as_deref(), w.session_id.as_str())),
            )
        {
            if let Some(parent) = parent
                && !id.is_empty()
            {
                children.entry(parent).or_default().push(id);
            }
        }
        let mut queue = vec![root];
        while let Some(id) = queue.pop() {
            for &child in children.remove(id).unwrap_or_default().iter() {
                if known.insert(child.to_owned()) {
                    queue.push(child);
                }
            }
        }
        // Empty means every session in the daemon, so never use a default query.
        let stats = self
            .client
            .usage_stats(sdk::UsageStatsQuery {
                session_ids: known.iter().cloned().collect(),
                group_by_session: true,
                ..Default::default()
            })
            .map_err(reason)?;
        if stats
            .by_session
            .iter()
            .any(|s| !known.contains(&s.session_id))
        {
            return Err("Unexpected session in usage report".into());
        }
        let mut groups = BTreeMap::<String, sdk::UsageTotals>::new();
        for m in &stats.by_model {
            let src = &m.totals;
            let sums = groups.entry(m.provider.clone()).or_default();
            sums.requests = sums.requests.saturating_add(src.requests);
            sums.priced_requests = sums.priced_requests.saturating_add(src.priced_requests);
            sums.estimated_cost_requests = sums
                .estimated_cost_requests
                .saturating_add(src.estimated_cost_requests);
            sums.input_tokens = sums.input_tokens.saturating_add(src.input_tokens);
            sums.output_tokens = sums.output_tokens.saturating_add(src.output_tokens);
            sums.cache_read_tokens = sums.cache_read_tokens.saturating_add(src.cache_read_tokens);
            sums.cache_write_tokens = sums
                .cache_write_tokens
                .saturating_add(src.cache_write_tokens);
            sums.cache_write_reported_requests = sums
                .cache_write_reported_requests
                .saturating_add(src.cache_write_reported_requests);
            if let Some(cost) = src.cost_micros {
                sums.cost_micros = Some(sums.cost_micros.unwrap_or_default().saturating_add(cost));
            }
        }
        for sums in groups.values_mut() {
            let denominator = sums.cache_read_tokens.saturating_add(sums.input_tokens);
            if denominator != 0 {
                sums.cache_hit_ratio = Some(sums.cache_read_tokens as f64 / denominator as f64);
            }
        }
        let mut result = json!(stats);
        result["by_provider"] = json!(groups);
        Ok(result)
    }

    fn details(&mut self, panel: &str) -> Result {
        use sdk::RuntimeCommand;
        self.view.details = Value::Null;
        if panel == "swarm" && self.client.supports("todo_state") && self.view.session_id.is_some()
        {
            self.refresh_todos()?;
        }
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
                self.refresh_todos()?;
                self.view.todos.clone()
            }
            "routing" => {
                self.view.routing = json!(self.client.routing_view().map_err(reason)?);
                self.view.routing.clone()
            }
            "usage" => {
                // The old RuntimeCommand::Usage fetches from providers when
                // its cache is cold. Opening an inspector is a read only.
                if self.view.routing.is_null() && self.client.supports(sdk::ROUTING_CAPABILITY) {
                    self.view.routing = json!(self.client.routing_view().map_err(reason)?);
                }
                self.view.cached_usage()
            }
            "topics" => {
                let parent = self.id()?.to_owned();
                self.load_topics(&parent)?;
                json!(self.view.topics)
            }
            "skills" | "mode" => {
                self.skill_catalog(None)?;
                json!(self.view.skills)
            }
            "tools" => {
                self.supports("session_tools")?;
                json!(self.client.list_tools(self.id()?).map_err(reason)?)
            }
            "cache" if self.client.supports(sdk::USAGE_STATS_CAPABILITY) => self.cache_report()?,
            "context" | "cache" | "swarm" => {
                self.supports("runtime_commands")?;
                let command = match panel {
                    "context" => RuntimeCommand::Context,
                    "swarm" => RuntimeCommand::Swarm,
                    _ => RuntimeCommand::Cache,
                };
                let result = self
                    .client
                    .runtime_command(self.id()?, command, vec![])
                    .map_err(reason)?;
                if result.command != command
                    || Some(&result.session_id) != self.view.session_id.as_ref()
                {
                    return Err("Mismatched runtime command reply".into());
                }
                json!(result)
            }
            _ => return Err("Unknown Jcode panel".into()),
        };
        Ok(())
    }
}
