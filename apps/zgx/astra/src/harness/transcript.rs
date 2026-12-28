use super::*;

impl Worker {
    fn row_id(&mut self) -> String {
        self.session.next_row += 1;
        format!("local:{}:{}", self.view.generation, self.session.next_row)
    }

    pub(super) fn append(&mut self, role: &str, text: String) {
        let id = self.row_id();
        self.view.rows.push(Row {
            id,
            role: role.into(),
            text,
            live: true,
            ..Row::default()
        });
    }

    fn saved(&mut self, message: sdk::HistoryMessage) -> Row {
        let role = message
            .author
            .as_ref()
            .and_then(|a| a.label())
            .unwrap_or_else(|| {
                sdk::transcript::history_role(&message.role, &message.content).to_string()
            });
        let mut text = message.content;
        for attachment in &message.attachments {
            match attachment {
                api::StoredAttachment::File { name, .. } => text.push_str(&format!("\n[{name}]")),
                api::StoredAttachment::PastedText {
                    text: paste,
                    anchor: Some(n),
                } => {
                    text = text.replacen(&format!("[#paste {n}]"), paste, 1);
                }
                api::StoredAttachment::PastedText { text: paste, .. } => text.push_str(paste),
                _ => {}
            }
        }
        let mut detail = json!({});
        if let Some(tool) = message.tool {
            detail["tool"] = json!(tool);
            text = format!(
                "{}{}\n{text}",
                tool.name,
                if tool.is_error { " failed" } else { "" }
            );
        }
        if let Some(stats) = message.response_stats {
            detail["stats"] = json!(stats);
        }
        if let Some(ask) = message.ask {
            detail["ask"] = json!(ask);
        }
        if let Some(memory) = message.memory {
            detail["memory"] = json!(memory);
        }
        Row {
            id: message.id.unwrap_or_else(|| self.row_id()),
            role,
            text,
            timestamp_ms: message.timestamp_ms,
            detail,
            live: false,
        }
    }

    pub(super) fn history(&mut self, earlier: bool) -> Result {
        let id = self.id()?.to_owned();
        let mut preceding = Vec::new();
        let (messages, before) = if self.client.supports("bounded_history_v1") {
            let cursor = if earlier {
                Some(
                    self.session
                        .before
                        .clone()
                        .ok_or("Beginning of conversation")?,
                )
            } else {
                None
            };
            let page = if self.view.clean {
                self.client.get_clean_history_page(&id, cursor.clone())
            } else {
                self.client.get_history_page(&id, cursor.clone())
            }
            .map_err(reason)?;
            if earlier && let Some(previous) = cursor {
                self.session.cursor_history.insert(previous);
                if page
                    .before
                    .as_ref()
                    .is_some_and(|v| self.session.cursor_history.contains(v))
                {
                    return Err("Invalid repeated history cursor".into());
                }
            }
            (page.messages, page.before)
        } else {
            if earlier {
                return Err("This bridge does not support history pages".into());
            }
            let snapshot = self
                .events
                .as_ref()
                .ok_or("Missing event stream")?
                .history_snapshot(&self.client, &id)
                .map_err(reason)?;
            preceding = snapshot.preceding;
            (snapshot.messages, None)
        };
        self.active()?;
        let mut rows: Vec<Row> = messages.into_iter().map(|m| self.saved(m)).collect();
        if earlier {
            let known: HashSet<&str> = self.view.rows.iter().map(|r| r.id.as_str()).collect();
            rows.retain(|r| !known.contains(r.id.as_str()));
            rows.append(&mut self.view.rows);
        } else {
            self.session.cursor_history.clear();
            for event in preceding {
                self.event(event);
            }
            let mut live: Vec<Row> = self.view.rows.drain(..).filter(|r| r.live).collect();
            let overlap = (1..=rows.len().min(live.len()))
                .rev()
                .find(|&n| {
                    rows[rows.len() - n..]
                        .iter()
                        .zip(&live)
                        .all(|(a, b)| a.role == b.role && a.text == b.text)
                })
                .unwrap_or(0);
            live.drain(..overlap);
            if self.view.running || self.session.sending.is_some() || rows.is_empty() {
                rows.append(&mut live);
            }
        }
        self.session.before = before;
        self.view.earlier = self.session.before.is_some();
        self.view.rows = rows;
        Ok(())
    }

    fn stream(&mut self, message_id: Option<String>, text: String, replace: bool) {
        let key = match message_id {
            Some(id) => format!("stream:{id}"),
            None => match self.session.legacy_message.clone() {
                Some(id) => id,
                None => {
                    let key = self.row_id();
                    self.session.legacy_message = Some(key.clone());
                    key
                }
            },
        };
        self.view.running = true;
        if replace && text.is_empty() {
            self.view.rows.retain(|r| !r.live || r.id != key);
        } else if let Some(row) = self
            .view
            .rows
            .iter_mut()
            .rev()
            .find(|r| r.live && r.id == key)
        {
            if replace {
                row.text = text;
            } else {
                row.text.push_str(&text);
            }
        } else {
            self.view.rows.push(Row {
                id: key,
                role: "assistant".into(),
                text,
                live: true,
                ..Row::default()
            });
        }
    }

    fn tool(&mut self, call_id: String) -> &mut Row {
        let id = format!("tool:{call_id}");
        let index = self
            .view
            .rows
            .iter()
            .rposition(|r| r.live && r.id == id)
            .unwrap_or_else(|| {
                self.view.rows.push(Row {
                    id,
                    role: "tool".into(),
                    live: true,
                    detail: json!({}),
                    ..Row::default()
                });
                self.view.rows.len() - 1
            });
        &mut self.view.rows[index]
    }

    pub(super) fn switch(&mut self, state: api::ModelSwitchState, model: Option<String>) {
        use api::ModelSwitchState::*;
        match state {
            Queued => self.view.pending_model = model,
            Applied => {
                if model.is_some() {
                    self.view.model = model;
                }
                self.view.pending_model = None;
            }
            Failed | Cancelled if model.is_none() || model == self.view.pending_model => {
                self.view.pending_model = None
            }
            _ => {}
        }
    }

    pub(super) fn event(&mut self, event: ApiEvent) {
        use ApiEvent::*;
        let Some(id) = self.view.session_id.as_deref() else {
            return;
        };
        match event {
            TextDelta {
                session_id,
                message_id,
                text,
            } if session_id == id => self.stream(message_id, text, false),
            TextReplace {
                session_id,
                message_id,
                text,
            } if session_id == id => self.stream(message_id, text, true),
            TextDone { session_id, .. } if session_id == id => self.session.legacy_message = None,
            ToolStart {
                session_id,
                call_id,
                name,
            }
            | ToolExec {
                session_id,
                call_id,
                name,
            } if session_id == id && !self.view.clean => {
                let row = self.tool(call_id);
                row.text = format!("{name}…");
                row.detail["name"] = json!(name);
            }
            ToolInputDelta {
                session_id,
                call_id,
                delta,
            } if session_id == id && !self.view.clean => {
                let row = self.tool(call_id);
                let mut input = row.detail["input"]
                    .take()
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                input.push_str(&delta);
                row.detail["input"] = Value::String(input);
            }
            ToolOutputDelta {
                session_id,
                call_id,
                delta,
            } if session_id == id && !self.view.clean => self.tool(call_id).text.push_str(&delta),
            ToolReceipts {
                session_id,
                call_id,
                codemode,
            } if session_id == id && !self.view.clean => {
                self.tool(call_id).detail["receipts"] = json!(codemode)
            }
            ToolTokenUsage {
                session_id,
                call_id,
                argument_tokens,
                result_tokens,
            } if session_id == id && !self.view.clean => {
                self.tool(call_id).detail["tokens"] =
                    json!({"arguments":argument_tokens,"result":result_tokens})
            }
            ToolDone {
                session_id,
                call_id,
                name,
                output,
                error,
                codemode,
                memory,
                ask,
            } if session_id == id && !self.view.clean => {
                let row = self.tool(call_id);
                let prefix = row
                    .text
                    .strip_prefix(&format!("{name}…"))
                    .unwrap_or(&row.text);
                row.text = format!("{name}\n{prefix}{output}");
                if let Some(error) = error {
                    row.text.push_str(&format!("\nError: {error}"));
                }
                row.detail["receipts"] = json!(codemode);
                row.detail["memory"] = json!(memory);
                row.detail["ask"] = json!(ask);
            }
            SessionStatus {
                session_id, status, ..
            } if session_id == id => self.set_status(status),
            ConnectionPhase { session_id, phase } if session_id == id => {
                self.view.egress = api::is_waiting_for_egress_phase(&phase).then(|| phase.clone());
                self.view.status = phase;
            }
            SessionRecovery {
                session_id,
                reconnect_notice,
                ..
            } if session_id == id => {
                self.view.status = reconnect_notice.unwrap_or_else(|| "Recovering".into())
            }
            MessageAccepted { session_id } if session_id == id => self.accepted(),
            PeerUserMessage {
                session_id,
                content,
            } if session_id == id => self.append("user", content),
            AgentMessage {
                session_id,
                from_session,
                from_name,
                message,
            } if session_id == id => self.append(
                &format!("Agent {}", from_name.unwrap_or(from_session)),
                message,
            ),
            SoftInterruptInjected {
                session_id,
                content,
                client_ids,
                display_role,
                author,
                ..
            } if session_id == id => {
                if let Some(content) = content {
                    let role = author
                        .and_then(|a| a.label())
                        .or(display_role)
                        .unwrap_or_else(|| "user".into());
                    self.append(&role, content);
                }
                self.delivered(&client_ids);
            }
            TurnStopped {
                session_id,
                message,
                ..
            } if session_id == id => {
                self.set_status("Stopped".into());
                self.view.error = Some(message);
            }
            TurnDone {
                session_id,
                success,
                ..
            } if session_id == id => {
                self.set_status(
                    if success == Some(false) {
                        "Stopped"
                    } else {
                        "Idle"
                    }
                    .into(),
                );
                if self.view.delivery == "Accepted" {
                    self.view.delivery = self.view.status.clone();
                }
                self.session.legacy_message = None;
                self.session.refresh = true;
            }
            Error { message, .. } => {
                self.view.error = Some(message);
                if self.session.sending.is_some() {
                    self.view.delivery = "Unconfirmed".into();
                }
            }
            QueuedPrompts {
                session_id,
                prompts,
            } if session_id == id => self.queue(prompts),
            RolloutAdmission { session_id, hold } if session_id == id => {
                self.view.rollout = hold.as_ref().map(|h| h.message());
                self.session.rollout = hold.filter(|h| h.cancellable).map(|h| h.rollout_id);
            }
            ContextOccupancy {
                session_id,
                prompt_tokens,
            } if session_id == id => self.view.prompt_tokens = Some(prompt_tokens),
            TokenUsage {
                session_id,
                prompt_tokens,
                effective_budget,
                ..
            } if session_id == id => {
                self.view.prompt_tokens = prompt_tokens.or(self.view.prompt_tokens);
                self.view.budget = effective_budget.or(self.view.budget);
            }
            ModelInfo {
                session_id,
                provider,
                model,
                reasoning_effort,
                account_label,
                ..
            } if session_id == id => {
                self.view.model = model;
                self.view.provider = provider;
                self.view.effort = reasoning_effort;
                self.view.account = account_label;
            }
            ModelSwitch {
                session_id,
                state,
                model,
                error,
            } if session_id == id => {
                self.switch(state, model);
                if error.is_some() {
                    self.view.error = error;
                }
            }
            RoutingDecision {
                session_id,
                account,
                ..
            } if session_id == id => self.view.account = Some(account),
            SwarmStatus {
                session_id,
                updated_at_unix_ms,
                members,
            } if session_id == id && updated_at_unix_ms >= self.session.swarm_version => {
                self.session.swarm_version = updated_at_unix_ms;
                self.view.workers = members;
            }
            BackgroundTasks {
                session_id,
                snapshot,
            } if session_id == id => self.view.background = json!(snapshot),
            _ => self.decision(event),
        }
    }
}
