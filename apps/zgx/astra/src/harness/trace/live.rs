use super::*;
use jcode_session_types::AskClosure;
use sdk::TurnStopReason;

fn stopped(reason: &TurnStopReason) -> Status {
    match reason {
        TurnStopReason::Interrupted => Status::Interrupted,
        TurnStopReason::Failure
        | TurnStopReason::Crash
        | TurnStopReason::ProviderGuardrail
        | TurnStopReason::LimitReached => Status::Failed,
        TurnStopReason::Unknown => Status::Unknown,
    }
}

impl Worker {
    /// Return the ID requiring a post-reduction row inspection. In particular
    /// ToolDone must first run the normal ask or suffix handling path.
    pub(in crate::harness) fn trace_event(&mut self, event: &ApiEvent) -> Option<(String, bool)> {
        use ApiEvent::*;
        if !self.trace_init() {
            return None;
        }
        let owner = self.view.session_id.as_deref()?;
        match event {
            TurnStopped {
                session_id, reason, ..
            } if owner == session_id => self.trace_stop(stopped(reason)),
            TurnDone {
                session_id,
                success,
                stop_reason,
                ..
            } if owner == session_id => {
                let status = stop_reason.as_ref().map(stopped).unwrap_or(match success {
                    Some(true) => Status::Succeeded,
                    Some(false) => Status::Failed,
                    None => Status::Unknown,
                });
                self.trace_stop(status);
            }
            SessionRecovery { session_id, .. } if owner == session_id => {
                self.view
                    .trace
                    .gap("Connection resumed without an exact event cursor");
                self.session.trace.recovery = true;
                self.session.trace.current = None;
                // Losing the stream cannot establish a cancellation or failure.
                let open: Vec<_> = self
                    .view
                    .trace
                    .spans()
                    .filter(|s| {
                        s.end_ms.is_none() && matches!(s.status, Status::Running | Status::Waiting)
                    })
                    .map(|s| (s.id.clone(), s.turn.clone()))
                    .collect();
                for (id, turn) in open {
                    self.view.trace.interrupt_observation(&id);
                    if let Some(turn) = turn {
                        self.trace_inline(&turn);
                    }
                }
            }
            _ if self.view.clean => {}
            ToolStart {
                session_id,
                call_id,
                name,
            } if owner == session_id => self.trace_tool_start(call_id, name, false),
            ToolExec {
                session_id,
                call_id,
                name,
            } if owner == session_id => self.trace_tool_start(call_id, name, true),
            ToolInputDelta {
                session_id,
                call_id,
                ..
            } if owner == session_id => {
                if !self.session.trace.calls.contains_key(call_id) {
                    self.trace_tool_start(call_id, "", false);
                }
            }
            ToolDone {
                session_id,
                call_id,
                ask,
                ..
            } if owner == session_id => {
                if let Some(record) = ask {
                    self.trace_wait_by_call(call_id, record.withdrawal_reason.is_some());
                }
                return Some((call_id.clone(), true));
            }
            ToolReceipts {
                session_id,
                call_id,
                ..
            }
            | ToolTokenUsage {
                session_id,
                call_id,
                ..
            } if owner == session_id => return Some((call_id.clone(), false)),
            RequestUsage {
                session_id,
                request_id,
                model,
                provider,
                input,
                output,
                cache_read_input,
                cache_creation_input,
                ..
            } if owner == session_id => {
                if !valid_id(request_id) {
                    self.view.trace.gap("Missing provider request ID");
                    return None;
                }
                let id = key("request", "", request_id);
                // A page can supersede a live receipt with a turn total.
                // A reconnect replay of its request ID is still the same charge.
                let seen = &mut self.session.trace.seen_requests;
                if self.view.trace.span(&id).is_some() || seen.contains(&id) {
                    return None;
                }
                if seen.len() >= LIMIT {
                    self.view.trace.gap("Live request ID limit reached");
                    return None;
                }
                seen.insert(id.clone());
                let turn = self.session.trace.current.clone();
                self.trace_write(Span {
                    id,
                    parent: turn.clone(),
                    turn,
                    kind: Kind::Model,
                    title: model.clone(),
                    end_ms: Some(self.view.trace.elapsed_ms()),
                    quality: Quality::Observed,
                    clock: OBSERVED.into(),
                    usage: Some(Usage {
                        provider: Some(provider.clone()),
                        model: Some(model.clone()),
                        prompt_tokens: jcode_base::provider::SimpleCompletionUsage {
                            input_tokens: *input,
                            output_tokens: *output,
                            cache_read_input_tokens: *cache_read_input,
                            cache_creation_input_tokens: *cache_creation_input,
                            ..Default::default()
                        }
                        .prompt(provider)
                        .and_then(|prompt| prompt.checked_tokens()),
                        input_tokens: *input,
                        output_tokens: *output,
                        cached_input: *cache_read_input,
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            AskRequest {
                session_id,
                request_id,
                tool_call_id,
                kind,
                revision,
                opened_by,
                ..
            } if owner == session_id => {
                if !valid_id(request_id) {
                    return None;
                }
                let id = key("ask", "", request_id);
                let linked = self
                    .session
                    .trace
                    .calls
                    .get(tool_call_id)
                    .and_then(|id| self.view.trace.span(id));
                let parent = linked.map(|s| s.id.clone());
                let turn = linked.and_then(|s| s.turn.clone()).or_else(|| {
                    (opened_by.is_none() && kind.is_question())
                        .then(|| self.session.trace.current.clone())
                        .flatten()
                });
                let title = if kind.is_question() {
                    "Waiting for an answer"
                } else {
                    "Waiting for approval"
                };
                if valid_id(tool_call_id) && self.session.trace.waits.len() < LIMIT {
                    self.session
                        .trace
                        .waits
                        .insert(tool_call_id.clone(), id.clone());
                }
                self.trace_wait(id, title, turn, parent, *revision);
            }
            AskClosed {
                session_id,
                request_id,
                closure,
            } if owner == session_id => {
                self.trace_wait_done(
                    &key("ask", "", request_id),
                    match closure {
                        AskClosure::Answered { .. } => Status::Succeeded,
                        AskClosure::Withdrawn { .. } => Status::Cancelled,
                    },
                );
            }
            AskSettled {
                session_id,
                tool_call_id,
                record,
            } if owner == session_id => {
                self.trace_wait_by_call(tool_call_id, record.withdrawal_reason.is_some());
            }
            RoutingGate {
                session_id,
                gate_id,
                ..
            } if owner == session_id && valid_id(gate_id) => {
                self.trace_wait(
                    key("gate", "", gate_id),
                    "Waiting for routing",
                    self.session.trace.current.clone(),
                    None,
                    None,
                );
            }
            RoutingGateClosed {
                session_id,
                gate_id,
            } if owner == session_id => {
                // The protocol explicitly includes abandonment in GateClosed.
                self.trace_wait_done(&key("gate", "", gate_id), Status::Unknown);
            }
            BackgroundProgress {
                session_id,
                task_id,
                label,
                done,
                ..
            } if owner == session_id && valid_id(task_id) && task_id != "context-compaction" => {
                let id = key("task", "", task_id);
                let now = self.view.trace.elapsed_ms();
                if self
                    .view
                    .trace
                    .span(&id)
                    .is_none_or(|s| !s.status.terminal() && s.end_ms.is_none())
                {
                    self.trace_write(Span {
                        id,
                        title: label.clone(),
                        kind: Kind::Background,
                        status: if *done {
                            Status::Unknown
                        } else {
                            Status::Running
                        },
                        start_ms: (!*done).then_some(now),
                        end_ms: done.then_some(now),
                        quality: Quality::Observed,
                        clock: OBSERVED.into(),
                        ..Default::default()
                    });
                }
            }
            BackgroundTasks {
                session_id,
                snapshot,
            } if owner == session_id => {
                self.trace_tasks(snapshot);
            }
            SwarmStatus {
                session_id,
                updated_at_unix_ms,
                members,
            } if owner == session_id && *updated_at_unix_ms >= self.session.swarm_version => {
                for member in members.iter().filter(|m| {
                    m.parent_session_id.as_ref() == Some(session_id)
                        && m.session_id != *session_id
                        && valid_id(&m.session_id)
                }) {
                    // A direct parent proves session membership, not a particular
                    // turn, tool invocation, workflow, start time, or outcome.
                    let name = member
                        .agent_label
                        .clone()
                        .unwrap_or_else(|| "Subagent".into());
                    let id = key("worker", "", &member.session_id);
                    let status = match member.status.as_str() {
                        "running" | "processing" | "generating" => Status::Running,
                        "waiting" => Status::Waiting,
                        "queued" => Status::Queued,
                        "failed" | "error" => Status::Failed,
                        "interrupted" => Status::Interrupted,
                        "cancelled" => Status::Cancelled,
                        _ => Status::Unknown,
                    };
                    self.trace_write(Span {
                        id,
                        title: name.clone(),
                        actor: Some(name),
                        kind: Kind::Agent,
                        session_id: Some(member.session_id.clone()),
                        status,
                        revision: Some(*updated_at_unix_ms),
                        ..Default::default()
                    });
                }
            }
            _ => {}
        }
        None
    }

    fn trace_wait(
        &mut self,
        id: String,
        title: &str,
        turn: Option<String>,
        parent: Option<String>,
        revision: Option<u64>,
    ) {
        if self
            .view
            .trace
            .span(&id)
            .is_some_and(|s| s.end_ms.is_some())
        {
            return;
        }
        self.trace_write(Span {
            id,
            parent: parent.or_else(|| turn.clone()),
            turn,
            kind: Kind::Wait,
            title: title.into(),
            status: Status::Waiting,
            revision,
            start_ms: Some(self.view.trace.elapsed_ms()),
            quality: Quality::Observed,
            clock: OBSERVED.into(),
            ..Default::default()
        });
    }

    fn trace_wait_by_call(&mut self, call: &str, withdrawn: bool) {
        if let Some(id) = self.session.trace.waits.get(call).cloned() {
            self.trace_wait_done(
                &id,
                if withdrawn {
                    Status::Cancelled
                } else {
                    Status::Succeeded
                },
            );
        }
    }

    fn trace_wait_done(&mut self, id: &str, status: Status) {
        if let Some(mut span) = self
            .view
            .trace
            .span(id)
            .filter(|s| s.end_ms.is_none())
            .cloned()
        {
            span.status = status;
            span.end_ms = Some(self.view.trace.elapsed_ms());
            self.trace_write(span);
        }
    }

    pub(in crate::harness) fn trace_tasks(&mut self, snapshot: &api::BackgroundTasksSnapshot) {
        use api::BackgroundTaskStatus as Task;
        if self.view.clean || !self.trace_init() {
            return;
        }
        for task in &snapshot.tasks {
            if !valid_id(&task.task_id) {
                continue;
            }
            let id = key("task", "", &task.task_id);
            let status = if task.cancelled {
                Status::Cancelled
            } else {
                match task.status {
                    Task::Running => Status::Running,
                    Task::Completed => Status::Succeeded,
                    Task::Failed => Status::Failed,
                    Task::Interrupted => Status::Interrupted,
                    Task::Superseded => Status::Unknown,
                }
            };
            let start = chrono::DateTime::parse_from_rfc3339(&task.started_at)
                .ok()
                .map(|dt| dt.timestamp_millis());
            let duration = task.duration_secs.and_then(seconds_ms);
            let end = if status.terminal() {
                start
                    .zip(duration)
                    .and_then(|(a, d)| a.checked_add(i64::try_from(d).ok()?))
            } else {
                None
            };
            self.trace_write(Span {
                id,
                title: task.label.clone(),
                kind: Kind::Background,
                status,
                start_ms: start,
                end_ms: end,
                duration_ms: duration,
                clock: if start.is_some() {
                    SERVER.into()
                } else {
                    String::new()
                },
                quality: if start.is_some() || duration.is_some() {
                    Quality::Server
                } else {
                    Quality::Unknown
                },
                detail: Detail {
                    exit: task.exit_code,
                    error: task.error.clone(),
                    ..Default::default()
                },
                ..Default::default()
            });
        }
    }
}
