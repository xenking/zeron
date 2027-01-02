use super::*;

// Keep the workspace receipt envelope separate from the message and clipboard.
// An arbitrary tool output beginning with "edit" is not a file operation.
impl Row {
    fn file_receipt_name(&self) -> Option<&str> {
        let tool = &self.detail["tool"];
        let name = tool["name"]
            .as_str()
            .or_else(|| self.detail["name"].as_str());
        if self.role == "tool"
            && (!self.live || self.detail["complete"] == true)
            && self.detail["hidden"] != true
            && self.detail["memory"].is_null()
            && self.detail["error"].is_null()
            && self.detail["failed"] != true
            && tool["is_error"] != true
            && let Some(name @ ("edit" | "write" | "apply_patch")) = name
        {
            Some(name)
        } else {
            None
        }
    }

    pub(crate) fn has_file_receipt(&self) -> bool {
        if self.file_receipt_name().is_none() {
            return false;
        }
        // Offer Turn diff only for a complete recorded patch. The workspace
        // revalidates all receipts and its attachment when the user opens it.
        let Some((_, raw)) = self.text.rsplit_once("\n\nFile diff:\n```diff\n") else {
            return false;
        };
        let Some(patch) = raw.trim_end().strip_suffix("```") else {
            return false;
        };
        let mut lines = patch.lines();
        lines.next().is_some_and(|line| line.starts_with("--- "))
            && lines.next().is_some_and(|line| line.starts_with("+++ "))
    }

    pub(crate) fn file_receipt(&self) -> String {
        self.file_receipt_name()
            .map(|name| format!("{name}\n{}", self.text))
            .unwrap_or_default()
    }
}

pub(super) fn observed_ms() -> Option<i64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

// Stream IDs and persisted message IDs are different namespaces. Transfer a
// local timing once, only across the just-completed prompt/reply pair. Later
// refreshes require the same persisted ID. Server statistics always win.
fn carry_observations(previous: &[Row], saved: &mut [Row]) {
    if !previous
        .iter()
        .any(|r| r.detail["observed_turn_secs"].is_number())
    {
        return;
    }
    let known: HashMap<_, _> = previous.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut incoming = saved.iter().rev();
    let completed = match (previous.last(), incoming.next()) {
        (Some(live), Some(reply))
            if live.live
                && live.role == "assistant"
                && reply.role == live.role
                && !known.contains_key(reply.id.as_str())
                && live.text == reply.text =>
        {
            let from = previous.iter().rev().find(|r| r.role == "user" && r.live);
            let mut prompts = incoming
                .take_while(|r| !known.contains_key(r.id.as_str()))
                .filter(|r| sdk::transcript::is_human(&r.role));
            from.zip(prompts.next())
                .filter(|(a, b)| {
                    history_images::same_prompt(b, a)
                        && !b.id.starts_with("local:")
                        && !reply.id.starts_with("local:")
                        && prompts.next().is_none()
                })
                .map(|_| live)
        }
        _ => None,
    };
    let len = saved.len();
    for (i, row) in saved.iter_mut().enumerate() {
        let source = if i + 1 == len && completed.is_some() {
            completed
        } else {
            known
                .get(row.id.as_str())
                .copied()
                .filter(|r| !r.live && r.text == row.text)
        };
        if row.role == "assistant"
            && row.detail["stats"]["duration_secs"].is_null()
            && let Some(seconds) = source.and_then(|r| r.detail["observed_turn_secs"].as_f64())
        {
            row.detail["observed_turn_secs"] = json!(seconds);
        }
    }
}

#[test]
fn observed_turn_follows_a_single_new_pair_then_requires_stable_ids() {
    let row = |id: &str, role: &str, text: &str| {
        Row::from(crate::harness::RowData {
            id: id.into(),
            role: role.into(),
            text: text.into(),
            detail: json!({}),
            ..Default::default()
        })
    };
    let mut live = [
        row("local:1", "user", "go"),
        row("stream:2", "assistant", "ok"),
    ];
    live[0].live = true;
    live[1].live = true;
    live[1].detail = json!({"observed_turn_secs":9.75});
    let pair = [
        row("prompt-2", "user", "go"),
        row("message-2", "assistant", "ok"),
    ];
    let mut next = pair.clone();
    carry_observations(&live, &mut next);
    assert_eq!(next[1].detail["observed_turn_secs"], 9.75);
    let mut refreshed = pair.clone();
    carry_observations(&next, &mut refreshed);
    assert_eq!(refreshed[1].detail["observed_turn_secs"], 9.75);
    let mut changed = pair.clone();
    changed[1].detail = json!({"stats":{"duration_secs":10.}});
    carry_observations(&next, &mut changed);
    assert!(changed[1].detail["observed_turn_secs"].is_null());
    let mut ambiguous = vec![
        row("prompt-1", "user", "go"),
        row("message-1", "assistant", "ok"),
    ];
    ambiguous.extend(pair);
    carry_observations(&live, &mut ambiguous);
    assert!(
        ambiguous
            .iter()
            .all(|r| r.detail["observed_turn_secs"].is_null())
    );
}

impl Worker {
    fn row_id(&mut self) -> String {
        self.session.next_row += 1;
        format!("local:{}:{}", self.view.generation, self.session.next_row)
    }

    pub(super) fn append(&mut self, role: &str, text: String) {
        let id = self.row_id();
        self.view.rows.push(Row::from(crate::harness::RowData {
            id,
            role: role.into(),
            text,
            timestamp_ms: observed_ms(),
            live: true,
            ..Default::default()
        }));
    }

    pub(super) fn saved(&mut self, message: sdk::HistoryMessage) -> Row {
        let trace_origin = trace::Origin::for_row(&message);
        let role = message
            .author
            .as_ref()
            .and_then(|a| a.label())
            .unwrap_or_else(|| {
                sdk::transcript::history_role(&message.role, &message.content).to_string()
            });
        // Agent and automation rows can use the provider's user role.
        // Only a human delivery can retire a queued prompt.
        if sdk::transcript::is_human(&role)
            && let Some(id) = &message.id
        {
            self.queue_receipt(id);
        }
        let pasted = message
            .attachments
            .iter()
            .filter_map(|a| match a {
                api::StoredAttachment::PastedText {
                    text,
                    anchor: Some(anchor),
                } => Some(pastes::Paste {
                    anchor: *anchor,
                    text: text.clone(),
                }),
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut text = message.content.clone();
        jcode_session_types::expand_stored_pastes(&mut text, &message.attachments);
        let mut files = history_files::Files::for_role(&role);
        for attachment in &message.attachments {
            if let api::StoredAttachment::File {
                name, mime, path, ..
            } = attachment
            {
                files.stored(name, mime, path.is_some());
            }
        }
        let mut detail = json!({});
        let html_report = if role == "tool" && !self.private {
            inline_html::saved(&self.view, &message)
        } else {
            None
        };
        if !pasted.is_empty() {
            detail["pastes"] = json!(pasted);
        }
        if let Some(mut tool) = message.tool {
            // HistoryMessage.content already contains the result, verbatim.
            if tool.name == api::inline_html::NAME {
                detail["complete"] = json!(true);
                tool.input = Value::Null;
            }
            detail["tool"] = json!(tool);
            text = message.content;
        }
        if let Some(stats) = message.response_stats {
            detail["stats"] = json!(stats);
        }
        if let Some(ask) = message
            .ask
            .map(|ask| json!(ask))
            .or_else(|| detail["tool"].get("ask").filter(|v| !v.is_null()).cloned())
        {
            text = decisions::settlement_with_files(&ask, &mut files);
            detail["ask"] = ask;
        } else if text.contains("[applet action] instance ") && text.contains("] = session-file://")
        {
            text = decisions::reply_display(&text, &mut files);
        }
        let owner = message.id.as_deref().filter(|_| {
            !self.private
                && !self.view.read_only
                && self
                    .client
                    .supports(jcode_session_types::HISTORY_ATTACHMENTS_CAPABILITY)
        });
        let files = files.project(&mut detail, owner);
        if let Some(memory) = message.memory {
            detail["memory"] = json!(memory);
        }
        Row::from(crate::harness::RowData {
            id: message.id.unwrap_or_else(|| self.row_id()),
            files,
            images: Vec::new(),
            pending_images: None,
            role,
            text,
            timestamp_ms: message.timestamp_ms,
            trace: None,
            trace_origin,
            history_trace: None,
            detail,
            html_report,
            live: false,
        })
    }

    fn history_page(
        &mut self,
        cursor: Option<String>,
        preceding: &mut Vec<ApiEvent>,
    ) -> Result<(Vec<Row>, Option<String>)> {
        let id = self.id()?.to_owned();
        let mut metadata = Vec::new();
        let (messages, images, before) = if self.client.supports("bounded_history_v1") {
            let page = if self.view.clean {
                self.client.get_clean_history_page(&id, cursor.clone())
            } else if self
                .client
                .supports(sdk::api::history_trace::HISTORY_TRACE_CAPABILITY)
            {
                self.client
                    .get_history_page_with_trace(&id, cursor.clone())
                    .map(|loaded| {
                        metadata = loaded.traces;
                        loaded.page
                    })
            } else {
                self.client.get_history_page(&id, cursor.clone())
            }
            .map_err(reason)?;
            (page.messages, page.images, page.before)
        } else {
            if cursor.is_some() {
                return Err("This bridge does not support history pages".into());
            }
            if self.session.resume.is_some() {
                let (messages, images) =
                    self.client.get_history_with_images(&id).map_err(reason)?;
                (messages, images, None)
            } else {
                let snapshot = self
                    .events
                    .as_ref()
                    .ok_or("Missing event stream")?
                    .history_snapshot(&self.client, &id)
                    .map_err(reason)?;
                *preceding = snapshot.preceding;
                (snapshot.messages, snapshot.images, None)
            }
        };
        self.active()?;
        // Image ordinals refer to the original page, before deduplication
        // and before a user row may be relabelled as an agent or coordinator.
        let (attached, mut boundaries) =
            history_images::by_row(&messages, if self.private { vec![] } else { images });
        let mut metadata = metadata.into_iter();
        let mut rows = Vec::with_capacity(messages.len() + boundaries.len());
        let mut boundary = |index, rows: &mut Vec<Row>| {
            if let Some(images) = boundaries.remove(&index).filter(|v| !v.is_empty()) {
                rows.push(history_images::standalone(images, false));
            }
        };
        let end = messages.len();
        for (index, (message, images)) in messages.into_iter().zip(attached).enumerate() {
            boundary(index, &mut rows);
            let mut row = self.saved(message);
            history_images::labels(&mut row.text, &images);
            row.images = images;
            row.history_trace = metadata.next().flatten().map(Arc::new);
            rows.push(row);
        }
        boundary(end, &mut rows);
        Ok((rows, before))
    }

    pub(super) fn history(&mut self, earlier: bool) -> Result {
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
        let mut preceding = Vec::new();
        let (mut rows, mut before) = self.history_page(cursor.clone(), &mut preceding)?;
        let mut unique = HashSet::new();
        rows.retain(|r| unique.insert(r.id.clone()));
        if let Some(previous) = cursor {
            if before
                .as_ref()
                .is_some_and(|v| *v == previous || self.session.cursor_history.contains(v))
            {
                self.view.trace.gap("Repeated history cursor");
                return Err("Invalid repeated history cursor".into());
            }
            self.session.cursor_history.insert(previous);
            let known: HashSet<&str> = self.view.rows.iter().map(|r| r.id.as_str()).collect();
            rows.retain(|r| !known.contains(r.id.as_str()));
            rows.append(&mut self.view.rows);
        } else {
            // A tail refresh replaces only the overlapping part of a reader's
            // loaded history. A long turn may span multiple bounded pages.
            let mut prefix = None;
            if !self.session.cursor_history.is_empty() && self.client.supports("history_row_ids") {
                let mut seen = HashSet::new();
                while let Some(next) = before.as_ref() {
                    if let Some(index) = self
                        .view
                        .rows
                        .iter()
                        .position(|r| !r.live && unique.contains(&r.id))
                    {
                        prefix = Some(index);
                        before = self.session.before.clone();
                        break;
                    }
                    if !seen.insert(next.clone()) {
                        return Err("Invalid repeated history cursor".into());
                    }
                    // Compaction may have removed every overlap. Publish the
                    // contiguous tail with its own Earlier cursor in that case.
                    if seen.len() > 32 {
                        break;
                    }
                    let (mut older, cursor) = self.history_page(before, &mut preceding)?;
                    older.retain(|r| unique.insert(r.id.clone()));
                    older.append(&mut rows);
                    rows = older;
                    before = cursor;
                }
            }
            if prefix.is_none() {
                self.session.cursor_history.clear();
            }
            for event in preceding {
                self.event(event);
            }
            carry_observations(&self.view.rows, &mut rows);
            let mut older: Vec<Row> = self.view.rows[..prefix.unwrap_or_default()]
                .iter()
                .filter(|r| !r.live)
                .cloned()
                .collect();
            let mut live: Vec<Row> = self
                .view
                .rows
                .drain(..)
                .filter(|r| r.live && !unique.contains(&r.id))
                .collect();
            let overlap = (1..=rows.len().min(live.len()))
                .rev()
                .find(|&n| {
                    rows[rows.len() - n..].iter().zip(&live).all(|(a, b)| {
                        if a.role == "tool" {
                            // Parallel calls can return identical bytes.
                            a.trace_call_id()
                                .is_some_and(|id| b.trace_call_id() == Some(id))
                        } else {
                            a.role == b.role && history_images::same_prompt(a, b)
                        }
                    })
                })
                .unwrap_or(0);
            live.drain(..overlap);
            if self.view.running || self.session.sending.is_some() || rows.is_empty() {
                rows.append(&mut live);
            }
            if !older.is_empty() {
                older.append(&mut rows);
                rows = older;
            }
        }
        // A stored result and a replayed stream can overlap away from the
        // page boundary. The stored receipt is authoritative for its call.
        let mut html_calls = HashSet::new();
        rows.retain(|row| {
            row.html_call()
                .is_none_or(|id| html_calls.insert(id.to_owned()))
        });
        self.session.before = before;
        self.view.earlier = self.session.before.is_some();
        self.view.rows = rows.into();
        self.trace_history();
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
        self.set_running(true);
        let anchor = key.clone();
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
            self.view.rows.push(Row::from(crate::harness::RowData {
                id: key,
                role: "assistant".into(),
                text,
                timestamp_ms: observed_ms(),
                live: true,
                ..Default::default()
            }));
        }
        self.trace_answer(&anchor);
    }

    pub(super) fn tool(&mut self, call_id: String) -> &mut Row {
        let id = format!("tool:{call_id}");
        let index = self
            .view
            .rows
            .iter()
            .rposition(|r| (r.live && r.id == id) || (!r.live && r.html_call() == Some(&call_id)))
            .unwrap_or_else(|| {
                self.view.rows.push(Row::from(crate::harness::RowData {
                    id,
                    role: "tool".into(),
                    live: true,
                    detail: json!({"complete":false}),
                    ..Default::default()
                }));
                self.view.rows.len() - 1
            });
        &mut self.view.rows[index]
    }

    pub(super) fn switch(&mut self, state: api::ModelSwitchState, model: Option<String>) {
        use api::ModelSwitchState::*;
        match state {
            Queued => self.view.pending_model = model,
            Applied => {
                if model.is_some() && model != self.view.model {
                    // Do not attach the previous route's max effort or speed to
                    // the newly applied model while waiting for ModelInfo.
                    self.view.model = model;
                    self.view.effort = None;
                    self.view.speed = None;
                    self.view.reported_speed = None;
                    self.view.speed_options.clear();
                    self.view.persistent_budget = None;
                    self.view.persistent_turn = None;
                    self.view.speed_probes.clear();
                    self.view.account = None;
                    self.view.serving_account = None;
                    self.view.auth_method = None;
                    self.view.provider = None;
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
        let inspect = self.trace_event(&event);
        let Some(id) = self.view.session_id.as_deref() else {
            return;
        };
        match event {
            SidePaneImages { session_id, images } if session_id == id && !self.private => {
                self.side_images(images);
            }
            UserImageIds {
                session_id,
                original_content,
                content,
                image_ids,
                image_ordinals,
            } if session_id == id && !self.private => {
                self.user_images(&original_content, &content, image_ids, &image_ordinals);
            }
            AppletState {
                session_id,
                snapshot,
            } if session_id == id && !self.private => {
                self.view.surfaces = self.session.surfaces.replace(
                    id,
                    snapshot,
                    self.view.rows.last().map(|row| row.id.as_str()),
                    self.view.read_only,
                );
            }
            SkillAdvice { session_id, advice } if session_id == id => {
                self.view.skill_context.advice = advice;
            }
            McpReady {
                session_id,
                tool_count,
                failed_servers,
            } if session_id == id && !self.private && !self.view.read_only => {
                self.view.session_tools.ready(tool_count, failed_servers);
            }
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
            CompactionDivider {
                session_id,
                content,
                running,
                ..
            } if session_id == id => {
                // Running and finished are two updates to one divider, even
                // when another event arrived between them.
                if let Some(row) = self
                    .view
                    .rows
                    .iter_mut()
                    .rev()
                    .find(|r| r.live && r.role == "compaction" && r.detail["running"] == true)
                {
                    row.text = content;
                    row.detail["running"] = json!(running);
                } else if !self
                    .view
                    .rows
                    .last()
                    .is_some_and(|r| r.role == "compaction" && r.text == content && !running)
                {
                    self.append("compaction", content);
                    self.view.rows.last_mut().unwrap().detail = json!({"running": running});
                }
            }
            BackgroundProgress {
                session_id,
                task_id,
                summary,
                done: true,
                ..
            } if session_id == id && task_id == "context-compaction" => {
                self.view
                    .rows
                    .retain(|r| !(r.live && r.role == "compaction" && r.detail["running"] == true));
                self.view.error = Some(summary);
            }
            MemoryInjected {
                session_id,
                content,
                memory,
                ..
            } if session_id == id => {
                let row_id = self.row_id();
                self.view.rows.push(Row::from(crate::harness::RowData {
                    id: row_id,
                    role: "memory".into(),
                    text: content,
                    detail: json!({"memory":memory}),
                    live: true,
                    ..Default::default()
                }));
            }
            // Clean history is a server paging option. Preserve live tool events,
            // including failures and ask settlements, in either display mode.
            ToolStart {
                session_id,
                call_id,
                name,
            } if session_id == id => {
                let row = self.tool(call_id);
                if row.detail["complete"] != true {
                    row.detail["name"] = json!(name);
                    row.detail["complete"] = json!(false);
                }
            }
            ToolExec {
                session_id,
                call_id,
                name,
            } if session_id == id => {
                let row = self.tool(call_id);
                if row.detail["complete"] != true {
                    row.detail["name"] = json!(name);
                    row.detail["complete"] = json!(false);
                    if row.detail["exec_ms"].is_null() {
                        row.detail["exec_ms"] = json!(observed_ms());
                    }
                }
            }
            ToolInputDelta {
                session_id,
                call_id,
                delta,
            } if session_id == id => {
                let row = self.tool(call_id);
                if row.detail["complete"] != true {
                    match &mut row.detail["input"] {
                        Value::String(input) => input.push_str(&delta),
                        input => *input = Value::String(delta),
                    }
                }
            }
            ToolOutputDelta {
                session_id,
                call_id,
                delta,
            } if session_id == id => {
                let row = self.tool(call_id);
                if row.detail["complete"] != true {
                    row.text.push_str(&delta);
                }
            }
            ToolReceipts {
                session_id,
                call_id,
                codemode,
            } if session_id == id => self.tool(call_id).detail["receipts"] = json!(codemode),
            ToolTokenUsage {
                session_id,
                call_id,
                argument_tokens,
                result_tokens,
            } if session_id == id => {
                self.tool(call_id).detail["tokens"] =
                    json!({"arguments":argument_tokens,"result":result_tokens})
            }
            ToolDone {
                session_id,
                call_id,
                ask: Some(record),
                ..
            } if session_id == id => {
                let row = self.tool(call_id.clone());
                row.detail["name"] = json!("ask");
                row.detail["complete"] = json!(true);
                self.settle_call(&call_id, json!(record));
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
            } if session_id == id => {
                let allow_html = !self.private && name == api::inline_html::NAME;
                let row = self.tool(call_id);
                if row.detail["complete"] == true {
                    return;
                }
                let started_html = row.detail["name"] == api::inline_html::NAME;
                row.detail["complete"] = json!(true);
                row.detail["name"] = json!(name);
                // Harness v1 sends zero or more prefix chunks and a final
                // suffix. Repeated bytes at the seam belong to the output.
                row.text.push_str(&output);
                row.timestamp_ms = observed_ms();
                if let (Some(start), Some(end)) = (row.detail["exec_ms"].as_i64(), row.timestamp_ms)
                    && end >= start
                {
                    row.detail["observed_ms"] = json!(end - start);
                }
                if let Some(error) = error {
                    row.detail["failed"] = json!(true);
                    row.detail["error"] = json!(error);
                }
                if let Some(receipt) = codemode {
                    row.detail["receipts"] = json!(receipt);
                }
                row.detail["memory"] = json!(memory);
                if memory.is_some() || name.eq_ignore_ascii_case("memory") {
                    row.images.clear();
                }
                row.detail["ask"] = json!(ask);
                if allow_html && started_html {
                    row.html_report = inline_html::live(&session_id, row);
                }
                if started_html || name == api::inline_html::NAME {
                    row.detail["input"] = Value::Null;
                }
            }
            SessionRenamed {
                session_id,
                display_title,
                ..
            } if session_id == id => {
                if let Some(row) = self.view.catalog.iter_mut().find(|row| row.id == id) {
                    row.title = display_title;
                }
            }
            SessionStatus {
                session_id,
                status,
                pending_soft_interrupts,
            } if session_id == id => {
                // Status events without a queue snapshot leave its state unknown.
                if let Some(count) = pending_soft_interrupts {
                    self.view.soft_interrupts_pending = count > 0;
                }
                self.set_status(status);
            }
            ConnectionPhase { session_id, phase } if session_id == id => {
                self.view.egress = api::is_waiting_for_egress_phase(&phase).then(|| phase.clone());
                self.view.status = phase;
            }
            SessionRecovery {
                session_id,
                reconnect_notice,
                ..
            } if session_id == id => {
                self.session.observed_turn = None;
                self.view.status = reconnect_notice.unwrap_or_else(|| "Recovering".into())
            }
            MessageAccepted { session_id } if session_id == id => self.accepted(),
            PeerUserMessage {
                session_id,
                content,
            } if session_id == id => {
                self.session.observed_turn = None;
                self.append("user", content);
                self.trace_accepted();
            }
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
                point,
                client_ids,
                display_role,
                author,
                ..
            } if session_id == id => {
                let role = author.and_then(|a| a.label()).or(display_role);
                if sdk::transcript::confirms_input(role.as_deref()) {
                    self.delivered(&client_ids);
                }
                // A retry can acknowledge an older prompt while another turn is streaming.
                if point != "already_delivered" {
                    self.session.observed_turn = None;
                    if let Some(content) = content {
                        self.append(role.as_deref().unwrap_or("user"), content);
                    }
                }
            }
            TurnStopped {
                session_id,
                reason,
                message,
                ..
            } if session_id == id => {
                self.session.observed_turn = None;
                self.set_status("Stopped".into());
                // Stop and Send now both end a turn deliberately. The trace
                // retains the interruption. Preserve any unrelated error.
                if !matches!(reason, sdk::TurnStopReason::Interrupted) {
                    self.view.error = Some(message);
                }
            }
            TurnDone {
                session_id,
                success,
                pending_soft_interrupts,
                ..
            } if session_id == id => {
                // Only a capable bridge omits the count specifically for zero.
                if pending_soft_interrupts.is_some() || self.client.supports("soft_interrupt_ids") {
                    self.view.soft_interrupts_pending = pending_soft_interrupts.unwrap_or(0) > 0;
                }
                if let Some((start, prompt)) = self.session.observed_turn.take()
                    && success != Some(false)
                    && self
                        .view
                        .rows
                        .iter()
                        .rev()
                        .find(|r| r.role == "user")
                        .is_some_and(|r| r.id == prompt && r.live)
                    && let Some(reply) = self.view.rows.last_mut()
                    && reply.role == "assistant"
                    && reply.live
                    && !reply.text.is_empty()
                {
                    reply.detail["observed_turn_secs"] = json!(start.elapsed().as_secs_f64());
                }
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
                self.session.observed_turn = None;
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
                self.view.cancellable_rollout =
                    hold.filter(|h| h.cancellable).map(|h| h.rollout_id);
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
                auth_method,
                ..
            } if session_id == id => {
                if model != self.view.model
                    || provider
                        .as_deref()
                        .map_or(self.view.provider.is_some(), |p| {
                            !self.view.matches_provider(p)
                        })
                    || account_label != self.view.account
                    || auth_method != self.view.auth_method
                {
                    // Jcode can emit ModelInfo before ModelSwitch(Applied).
                    // Never carry a paid tier onto the new credential.
                    self.view.speed = None;
                    self.view.reported_speed = None;
                    self.view.speed_options.clear();
                    self.view.persistent_budget = None;
                    self.view.persistent_turn = None;
                }
                self.view.model = model;
                self.view.provider = provider;
                self.view.effort = reasoning_effort;
                self.view.account = if self.private || self.view.read_only {
                    None
                } else {
                    account_label
                };
                self.view.auth_method = if self.private || self.view.read_only {
                    None
                } else {
                    auth_method
                };
                self.view.resolve_account();
                self.view.runtime_probes();
            }
            PersistentTurn { session_id, state } if session_id == id => {
                self.view.persistent_turn = Some(state);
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
                reason,
                warnings,
                pending,
            } if session_id == id && !self.private && !self.view.read_only => {
                self.view.route_decision = json!({"account":account, "reason":reason, "warnings":warnings, "pending":pending});
            }
            SpeedModeChanged {
                session_id,
                speed_mode,
                speed_options,
            } if session_id == id => {
                if self.view.speed != Some(speed_mode) {
                    self.view.reported_speed = None;
                }
                self.view.speed = Some(speed_mode);
                self.view.speed_options = speed_options;
            }
            SpeedModeReported {
                session_id,
                requested,
                actual,
            } if session_id == id && requested.is_some() && requested == self.view.speed => {
                self.view.reported_speed = Some(actual);
            }
            SwarmStatus {
                session_id,
                updated_at_unix_ms,
                members,
            } if session_id == id && updated_at_unix_ms >= self.session.swarm_version => {
                self.session.swarm_version = updated_at_unix_ms;
                if self.view.workers != members {
                    self.view.swarm_version = Uuid::new_v4().to_string();
                }
                self.view.workers = members;
            }
            BackgroundTasks {
                session_id,
                snapshot,
            } if session_id == id => {
                let mut snapshot = snapshot;
                if self.view.read_only
                    || snapshot
                        .output
                        .as_ref()
                        .is_some_and(|o| self.session.output_task.as_ref() != Some(&o.task_id))
                {
                    snapshot.output = None;
                }
                self.view.background = json!(snapshot);
            }
            _ => self.decision(event),
        }
        if let Some((call_id, done)) = inspect {
            self.trace_tool_result(&call_id, done);
        }
    }
}
