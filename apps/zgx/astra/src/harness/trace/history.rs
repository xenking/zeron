use super::*;

pub(super) fn preview(row: &Row) -> String {
    if row.trace_origin == Origin::OpenRig {
        return "OpenRig request".into();
    }
    if row.detail["pastes"].is_array() || !row.detail["memory"].is_null() {
        return "User request".into();
    }
    let first = sdk::transcript::user_prompt_text(&row.text)
        .and_then(|s| s.lines().next())
        .unwrap_or_default()
        .trim();
    if first.is_empty() {
        "User request".into()
    } else {
        safe(first, 112)
    }
}

fn human(row: &Row) -> bool {
    !row.live && sdk::transcript::is_human(&row.role)
}

fn usage(stats: &Value) -> Option<Usage> {
    if !stats.is_object() {
        return None;
    }
    let cost = stats["metered_cost_nanos"]
        .as_str()
        .and_then(|v| v.parse().ok());
    Some(Usage {
        input_tokens: stats["input_tokens"].as_u64(),
        output_tokens: stats["output_tokens"].as_u64(),
        prompt_tokens: stats["prompt_tokens"].as_u64(),
        cached_input: stats["cache_read_tokens"].as_u64(),
        cost_nanos: cost,
        currency: cost.map(|_| "USD".into()),
        cost_kind: cost.map(|_| CostKind::Estimate),
        ..Default::default()
    })
}

fn reconcile(tracker: &Tracker, rows: &[Row], before: bool) -> Option<(String, String)> {
    let pending = tracker.pending.as_ref()?;
    if tracker.recovery {
        return None;
    }
    let suffix = match &pending.after {
        Some(id) => rows.get(rows.iter().position(|r| !r.live && &r.id == id)? + 1..)?,
        None if !before => rows,
        _ => return None,
    };
    let mut candidates = suffix.iter().filter(|r| human(r));
    let user = candidates.next()?;
    if candidates.next().is_some() || user.id.starts_with("local:") {
        return None;
    }
    Some((pending.local.clone(), key("turn", "", &user.id)))
}

fn gap(j: &mut Journal, previous: &str, current: &str) {
    let Some(prev) = j.span(previous) else { return };
    let Some(turn) = j.span(current) else { return };
    if prev.clock != turn.clock || prev.quality == Quality::Unknown {
        return;
    }
    let Some((end, start)) = prev.end_ms.zip(turn.start_ms) else {
        return;
    };
    if start <= end {
        return;
    }
    j.upsert(Span {
        id: key("gap", previous, &turn.id),
        kind: Kind::Gap,
        title: "Gap".into(),
        start_ms: Some(end),
        end_ms: Some(start),
        quality: turn.quality,
        clock: turn.clock.clone(),
        host: turn.host.clone(),
        sequence: turn.sequence.map(|n| n.saturating_sub(1)),
        ..Default::default()
    });
}

impl Worker {
    pub(in crate::harness) fn trace_history(&mut self) {
        if !self.trace_init() {
            return;
        }
        let old = &self.view.trace;
        let mut previous = mem::take(&mut self.session.trace);
        let rows = &self.view.rows;
        let alias = reconcile(&previous, rows, self.view.earlier);
        let mut next = old.refreshed(Coverage::Partial);
        next.set_cursor(self.session.before.clone());
        if self.view.clean {
            next.gap("Clean history omits tool calls and results");
        } else {
            next.gap("Loaded history does not include every live event");
        }
        if self.view.earlier {
            next.gap("Earlier messages are available");
        }
        if previous.recovery {
            next.gap("Connection resumed without an exact event cursor");
        }
        if let Some((from, to)) = &alias {
            next.alias(from.clone(), to.clone());
        }
        let mut tracker = Tracker {
            tail: rows.iter().rfind(|r| !r.live).map(|r| r.id.clone()),
            recovery: previous.recovery,
            current: previous
                .current
                .take()
                .map(|id| next.resolve(&id).to_owned()),
            waits: mem::take(&mut previous.waits),
            seen_requests: mem::take(&mut previous.seen_requests),
            pending: if alias.is_some() {
                None
            } else {
                previous.pending.take()
            },
            ..Default::default()
        };
        let host = self.view.host_id.clone();
        let mut turn: Option<String> = None;
        let mut turn_start = None;
        let mut seen_turns = HashSet::new();
        let mut neighbors = Vec::new();
        // A prepend or a refresh of the same page cannot cover a newer
        // unlinked request. Only a new receipt at the live edge can do so.
        let boundary = previous
            .tail
            .as_deref()
            .and_then(|tail| rows.iter().rposition(|r| !r.live && r.id == tail));
        let mut unkeyed_attempts = HashSet::new();
        let mut new_totals = false;
        for (index, row) in rows.iter().enumerate().filter(|(_, r)| !r.live) {
            // A standalone image is a display boundary, not a new model answer.
            if row.id.starts_with("inline:jcode:") && !row.images.is_empty() {
                continue;
            }
            tracker.next = (index as u64 + 1).saturating_mul(1024);
            if row.id.starts_with("local:") {
                next.gap("Some history rows have no stable server ID");
            }
            if row.trace_origin == Origin::OtherDelivery {
                turn = None;
                continue;
            }
            if matches!(
                row.trace_origin,
                Origin::Interruption | Origin::BackgroundNotice
            ) {
                if self.view.clean {
                    continue;
                }
                // A notice can precede a resumed answer. Only a confirmed
                // boundary on both sides can close a persisted response.
                let interrupted = row.trace_origin == Origin::Interruption;
                if interrupted
                    && let Some(id) = turn.as_deref()
                    && let Some(mut span) = next.span(id).cloned()
                    && span.clock == SERVER
                    && !span.status.terminal()
                    && let Some(prior) = index.checked_sub(1).and_then(|n| rows.get(n))
                    && prior
                        .history_trace
                        .as_ref()
                        .is_some_and(|m| span.row_id.as_ref() == Some(&m.turn_row_id))
                    && rows.get(index + 1).is_some_and(|r| {
                        (human(r) || r.trace_origin == Origin::OpenRig)
                            && r.history_trace
                                .as_ref()
                                .is_some_and(|m| m.turn_row_id == r.id)
                    })
                    && let Some(end) = row.timestamp_ms
                    && span.start_ms.is_some_and(|start| start <= end)
                    && span.end_ms.is_none_or(|previous| previous <= end)
                {
                    span.status = Status::Interrupted;
                    span.end_ms = Some(end);
                    tracker.record(&mut next, span);
                    continue;
                }
                // This row proves delivery only. It supplies neither a task
                // identity nor a start, outcome or owner for a background job.
                let (kind, title) = if interrupted {
                    (Kind::Event, "Interruption notice")
                } else {
                    (Kind::Background, "Background task update")
                };
                tracker.record(
                    &mut next,
                    Span {
                        id: key("notice", "", &row.id),
                        kind,
                        title: title.into(),
                        row_id: Some(row.id.clone()),
                        host: host.clone(),
                        clock: SERVER.into(),
                        end_ms: row.timestamp_ms,
                        quality: if row.timestamp_ms.is_some() {
                            Quality::Server
                        } else {
                            Quality::Unknown
                        },
                        ..Default::default()
                    },
                );
                continue;
            }
            if human(row) || row.trace_origin == Origin::OpenRig {
                let id = key("turn", "", &row.id);
                turn_start = row.timestamp_ms;
                let observed = alias
                    .as_ref()
                    .filter(|(_, to)| to == &id)
                    .and_then(|(from, _)| old.span(from))
                    .or_else(|| old.span(&id))
                    .filter(|s| s.quality == Quality::Observed);
                let mut span = observed.cloned().unwrap_or_else(|| Span {
                    kind: Kind::Turn,
                    start_ms: row.timestamp_ms,
                    quality: if row.timestamp_ms.is_some() {
                        Quality::Server
                    } else {
                        Quality::Unknown
                    },
                    clock: SERVER.into(),
                    ..Default::default()
                });
                // Keep the observed interval, but read charges exclusively
                // from this revision of the corresponding assistant row.
                span.usage = None;
                span.id = id.clone();
                span.turn = Some(id.clone());
                span.host.clone_from(&host);
                span.row_id = Some(row.id.clone());
                span.title = match &row.history_trace {
                    Some(meta) if meta.turn_row_id == row.id && !self.view.clean => {
                        format!("{}. {}", meta.turn_ordinal, preview(row))
                    }
                    _ => preview(row),
                };
                if row.trace_origin == Origin::OpenRig {
                    span.actor = Some("OpenRig".into());
                }
                span.sequence = Some(tracker.next);
                if let Some(last) = turn.take() {
                    neighbors.push((last, id.clone()));
                }
                tracker.record(&mut next, span);
                seen_turns.insert(id.clone());
                turn = Some(id);
                continue;
            }
            if !self.view.clean
                && let Some(meta) = &row.history_trace
            {
                let explicit = key("turn", "", &meta.turn_row_id);
                if !seen_turns.contains(&explicit) || turn.as_deref() != Some(&explicit) {
                    next.gap("A request starts outside the loaded history range");
                    turn = None;
                } else if attempts::restore(&mut tracker, &mut next, row, &explicit)
                    && boundary.is_none_or(|tail| index > tail)
                    && meta.attempts.iter().any(|a| {
                        a.usage
                            .as_ref()
                            .and_then(|u| u.request_id.as_ref())
                            .is_none()
                    })
                {
                    unkeyed_attempts.insert(explicit);
                }
            }
            // A completed user_response may be the only visible answer.
            // Keep its tool receipt below as well as the recorded turn total.
            let shown_reply = row.role == "tool"
                && row.detail["tool"]["name"]
                    == jcode_session_types::assistant_text::USER_RESPONSE_TOOL
                && row.detail["tool"]["is_error"] != true
                && row.detail["stats"].is_object();
            if (row.role == "assistant" || shown_reply)
                && let Some(id) = &turn
            {
                tracker.anchors.insert(id.clone(), row.id.clone());
                let stats = &row.detail["stats"];
                if stats.is_object()
                    && let Some(mut span) = next.span(id).cloned()
                {
                    // Only the final answer has response stats.
                    // Its stored timestamp is a message boundary,
                    // never the beginning of an inferred provider request.
                    if let Some(meta) = &row.history_trace
                        && span.row_id.as_ref() == Some(&meta.turn_row_id)
                        && let Some((first, last)) = turn_start.zip(row.timestamp_ms)
                        && first <= last
                    {
                        // A live TurnDone is still the only proof of success.
                        // Keep it across repeated refreshes only for the same
                        // terminal row, then put both endpoints on host time.
                        if let Some(prior) = old.span(id)
                            && previous.anchors.get(id) == Some(&row.id)
                            && prior.status.terminal()
                        {
                            span.status = prior.status;
                        }
                        if matches!(span.status, Status::Succeeded | Status::Failed) {
                            span.clock = SERVER.into();
                            span.start_ms = Some(first);
                        }
                    }
                    if span.clock == SERVER {
                        span.end_ms = row.timestamp_ms;
                        if span.end_ms.is_some() {
                            span.quality = Quality::Server;
                        }
                    }
                    span.duration_ms = stats["duration_secs"]
                        .as_f64()
                        .and_then(seconds_ms)
                        .or(span.duration_ms);
                    span.usage = usage(stats);
                    if span.usage.as_ref().is_some_and(|u| u != &Usage::default()) {
                        let prior = old.span(id);
                        new_totals |= boundary.is_none_or(|tail| index > tail)
                            || (prior.is_some_and(|s| s.usage.is_none())
                                && previous.anchors.get(id) == Some(&row.id));
                    }
                    tracker.record(&mut next, span);
                }
                if !shown_reply {
                    continue;
                }
            }
            if self.view.clean {
                continue;
            }
            if let Some(call) = row.trace_call_id() {
                let target = turn.as_deref().unwrap_or("unlinked");
                let id = key("call", target, call);
                if next.span(&id).is_some() {
                    next.gap("Ambiguous repeated call ID in one response");
                    continue;
                }
                let old_turn = alias
                    .as_ref()
                    .filter(|(_, to)| to == target)
                    .map_or(target, |(from, _)| from.as_str());
                let old_id = key("call", old_turn, call);
                let observed = old.span(&old_id).filter(|s| s.quality == Quality::Observed);
                let mut span = observed.cloned().unwrap_or_else(|| Span {
                    kind: Kind::Tool,
                    call_id: Some(call.into()),
                    end_ms: row.timestamp_ms,
                    quality: if row.timestamp_ms.is_some()
                        || row.detail["tool"]["duration_ms"].is_u64()
                    {
                        Quality::Server
                    } else {
                        Quality::Unknown
                    },
                    clock: SERVER.into(),
                    ..Default::default()
                });
                span.id = id.clone();
                span.parent.clone_from(&turn);
                span.turn.clone_from(&turn);
                span.host.clone_from(&host);
                span.sequence = Some(tracker.next);
                tools::enrich(&mut span, row, !self.private);
                // An explicit start and elapsed time describe the same tool.
                // Its receipt can land much later, after an earlier parallel call.
                if let Some(meta) = &row.history_trace
                    && let Some(owner) = turn.as_deref().and_then(|id| next.span(id))
                    && owner.row_id.as_deref() == Some(&meta.turn_row_id)
                    && let Some((start, end)) =
                        meta.tool_interval(row.detail["tool"]["duration_ms"].as_u64())
                {
                    span.clock = SERVER.into();
                    span.quality = Quality::Server;
                    span.start_ms = Some(start);
                    span.exec_ms = Some(start);
                    span.end_ms = Some(end);
                }
                if observed.is_some() {
                    next.alias(old_id, id.clone());
                }
                tracker.record(&mut next, span);
                tools::receipts(&mut tracker, &mut next, row, &id);
            } else if row.role == "tool" {
                next.gap("Some tool records lack a call ID");
            } else if row.detail["ask"].is_object() {
                // An attached client's independent decision is not a tool and
                // is not attributable to the previous user's request.
                tracker.record(
                    &mut next,
                    Span {
                        id: key("decision", "", &row.id),
                        kind: Kind::Wait,
                        title: "Decision recorded".into(),
                        row_id: Some(row.id.clone()),
                        host: host.clone(),
                        end_ms: row.timestamp_ms,
                        clock: SERVER.into(),
                        quality: if row.timestamp_ms.is_some() {
                            Quality::Server
                        } else {
                            Quality::Unknown
                        },
                        status: if row.detail["ask"]["withdrawal_reason"].is_string() {
                            Status::Cancelled
                        } else {
                            Status::Succeeded
                        },
                        ..Default::default()
                    },
                );
            }
        }
        // A reply can replace both observed endpoints with host timestamps.
        // Link turns after that replacement, just as on a fresh reopen.
        for (previous, current) in neighbors {
            gap(&mut next, &previous, &current);
        }
        // Preserve live-only facts for this exact attachment. Never import
        // another page by matching text, cwd, an alias, or nearby timestamps.
        if let Some(id) = tracker.pending.as_ref().map(|p| &p.local) {
            let still_live = rows
                .iter()
                .any(|r| r.live && old.span(id).and_then(|s| s.row_id.as_ref()) == Some(&r.id));
            if !still_live {
                next.gap("Could not reconcile a live response with stored history");
            }
            if !still_live && tracker.recovery {
                // A recovery has no resumable cursor. If the authoritative
                // transcript replaced the local prompt, carrying that orphan
                // forward would count its turn, calls and charges twice.
                tracker.pending = None;
            } else if let Some(anchor) = previous.anchors.get(id) {
                tracker.anchors.insert(id.clone(), anchor.clone());
            }
        }
        let pending = tracker.pending.as_ref().map(|p| p.local.clone());
        let row_ids: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        for span in old.spans() {
            if next.span(&span.id).is_some() || span.kind == Kind::Gap {
                continue;
            }
            let keep = match &span.turn {
                Some(id) => {
                    pending.as_ref() == Some(id)
                        || (seen_turns.contains(next.resolve(id))
                            && (span.clock == OBSERVED || span.kind == Kind::Wait))
                }
                None => {
                    (matches!(span.kind, Kind::Background | Kind::Agent) && span.row_id.is_none())
                        || span.clock == OBSERVED
                }
            };
            if !keep || self.view.clean && span.kind != Kind::Turn {
                continue;
            }
            if span.kind == Kind::Model
                && span.clock == OBSERVED
                && span.end_ms.is_some()
                && match span.turn.as_deref() {
                    Some(id) => unkeyed_attempts.contains(next.resolve(id)),
                    None => new_totals || !unkeyed_attempts.is_empty(),
                }
            {
                // The request was observed without a turn (for example
                // immediately after reconnect), or the stored attempt has
                // no request ID. Never add it above a potentially overlapping
                // receipt and never guess its owner by model or timestamp.
                next.gap("A live request had no matching persisted request ID");
                continue;
            }
            let mut span = span.clone();
            span.turn = span.turn.map(|id| next.resolve(&id).to_owned());
            span.parent = span.parent.map(|id| next.resolve(&id).to_owned());
            if let Some(call) = &span.call_id
                && let Some(id) = &span.turn
            {
                let remap = key("call", id, call);
                next.alias(span.id, remap.clone());
                span.id = remap;
            }
            if let Some(row) = &span.row_id
                && !row_ids.contains(row.as_str())
            {
                span.row_id = None;
                span.turn_diff = false;
            }
            tracker.record(&mut next, span);
        }
        let mut anchors = HashMap::new();
        for span in next.spans().filter(|s| s.kind == Kind::Turn) {
            if let Some(anchor) = tracker.anchors.get(&span.id).or(span.row_id.as_ref()) {
                anchors.insert(anchor.as_str(), span.id.as_str());
            }
        }
        for row in &mut self.view.rows {
            row.trace = anchors
                .get(row.id.as_str())
                .and_then(|id| tracker.summary(&next, id));
        }
        self.session.trace = tracker;
        self.view.trace = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::replay_tests::exercise;
    use crate::trace::TraceState;

    fn event(w: &mut Worker, mut value: Value) {
        value["session_id"] = json!("s");
        w.event(serde_json::from_value(value).unwrap());
    }

    fn page(w: &mut Worker, rows: &[Value]) {
        w.view.rows = rows
            .iter()
            .map(|r| w.saved(serde_json::from_value(r.clone()).unwrap()))
            .collect();
        w.trace_history();
    }

    fn totals(w: &Worker) -> Value {
        TraceState::default().project(&w.view.trace)["totals"].take()
    }

    fn request(w: &mut Worker, id: &str) {
        event(
            w,
            json!({"ev":"request_usage","request_id":id,"provider":"local",
            "model":"recorded","input":10,"output":3}),
        );
    }

    fn answer(id: &str) -> Value {
        json!({"id":id,"role":"assistant","content":"Result",
            "response_stats":{"prompt_tokens":10,"output_tokens":3,"metered_cost_nanos":"2000"}})
    }

    #[test]
    fn a_trailing_history_image_does_not_steal_the_answer_trace() {
        exercise(|w| {
            page(
                w,
                &[
                    json!({"id":"prompt","role":"user","content":"Inspect"}),
                    answer("answer"),
                ],
            );
            let image = serde_json::from_value(json!({
                "source":{"kind":"other","role":"assistant"},
                "media_type":"image/png","data":"fixture","history_message_index":0
            }))
            .unwrap();
            let (_, mut boundaries) = history_images::by_row(&[], vec![image]);
            w.view.rows.push(history_images::standalone(
                boundaries.remove(&0).unwrap(),
                false,
            ));
            w.trace_history();
            assert!(w.view.rows[1].trace.is_some());
            assert!(w.view.rows[2].trace.is_none());
        });
    }

    #[test]
    fn a_confirmed_desktop_reply_keeps_its_receipt_and_host_gap_on_refresh() {
        exercise(|w| {
            let turn = key("turn", "", "second");
            w.view.trace.upsert(Span {
                id: turn.clone(),
                kind: Kind::Turn,
                turn: Some(turn.clone()),
                status: Status::Succeeded,
                clock: OBSERVED.into(),
                quality: Quality::Observed,
                start_ms: Some(50),
                end_ms: Some(500),
                ..Default::default()
            });
            for (i, owner) in ["first", "second"].iter().enumerate() {
                let start = 1000 + i * 800;
                let meta: sdk::api::history_trace::HistoryTrace = serde_json::from_value(json!({
                    "version":1,"turn_row_id":owner,"turn_ordinal":i+1
                }))
                .unwrap();
                for value in [
                    json!({"id":owner,"role":"user","content":"Show it","timestamp_ms":start}),
                    json!({"id":format!("answer-{i}"),"role":"tool","content":"Shown to the user.",
                        "timestamp_ms":start+500,
                        "tool":{"id":format!("reply-{i}"),"name":"user_response","input":{"content":"Answer"}},
                        "response_stats":{"turn_prompt_tokens":20,"output_tokens":2}}),
                ] {
                    let mut row = w.saved(serde_json::from_value(value).unwrap());
                    row.history_trace = Some(meta.clone().into());
                    w.view.rows.push(row);
                }
            }
            for _ in 0..2 {
                w.trace_history();
                assert_eq!(w.view.trace.span(&turn).unwrap().clock, SERVER);
                assert_eq!(totals(w)["turns"], 2);
                assert_eq!(totals(w)["tokens"], 44);
                assert_eq!(totals(w)["tools"], 2);
                let gaps: Vec<_> = w
                    .view
                    .trace
                    .spans()
                    .filter(|s| s.kind == Kind::Gap)
                    .collect();
                assert_eq!(gaps.len(), 1);
                assert_eq!((gaps[0].start_ms, gaps[0].end_ms), (Some(1500), Some(1800)));
            }
        });
    }

    #[test]
    fn refresh_replaces_or_retracts_usage_on_an_observed_turn() {
        exercise(|w| {
            event(w, json!({"ev":"peer_user_message","content":"Check"}));
            event(w, json!({"ev":"turn_done","success":true}));
            let user = json!({"id":"u","role":"user","content":"Check"});
            let mut response = answer("a");
            page(w, &[user.clone(), response.clone()]);
            let id = key("turn", "", "u");
            assert_eq!(w.view.trace.span(&id).unwrap().quality, Quality::Observed);
            assert_eq!(totals(w)["tokens"], 13);
            response["response_stats"]["output_tokens"] = json!(8);
            page(w, &[user.clone(), response.clone()]);
            assert_eq!(totals(w)["tokens"], 18);
            response["response_stats"] = Value::Null;
            page(w, &[user.clone(), response]);
            assert!(totals(w)["tokens"].is_null());
            assert!(totals(w)["cost_nanos"].is_null());
            page(w, &[user.clone(), answer("a")]);
            page(w, &[user]);
            assert!(totals(w)["tokens"].is_null());
            assert!(w.view.trace.span(&id).unwrap().usage.is_none());
        });
    }

    #[test]
    fn detached_live_receipts_survive_old_pages_but_never_duplicate_new_turn_totals() {
        exercise(|w| {
            request(w, "first");
            let mut rows = vec![
                json!({"id":"u","role":"user","content":"Check"}),
                answer("a"),
            ];
            page(w, &rows);
            assert_eq!(totals(w)["tokens"], 13);
            assert!(w.view.trace.span(&key("request", "", "first")).is_none());
            request(w, "second");
            request(w, "second");
            page(w, &rows);
            assert_eq!(totals(w)["tokens"], 26);
            rows.splice(
                0..0,
                [
                    json!({"id":"older","role":"user","content":"Earlier"}),
                    answer("old"),
                ],
            );
            page(w, &rows);
            assert_eq!(totals(w)["tokens"], 39);
            assert!(w.view.trace.span(&key("request", "", "second")).is_some());
            rows.extend([
                json!({"id":"next","role":"user","content":"Next"}),
                answer("next-answer"),
            ]);
            page(w, &rows);
            assert_eq!(totals(w)["tokens"], 39);
            assert!(w.view.trace.span(&key("request", "", "second")).is_none());
            request(w, "third");
            assert_eq!(totals(w)["tokens"], 52);
        });
    }
    #[test]
    fn unchanged_legacy_attempt_does_not_hide_the_next_live_round() {
        exercise(|w| {
            event(w, json!({"ev":"peer_user_message","content":"Check"}));
            request(w, "first");
            let user = json!({"id":"u","role":"user","content":"Check"});
            page(w, &[user]);
            assert_eq!(totals(w)["tokens"], 13);
            let mut row = w.saved(
                serde_json::from_value(json!({
                    "id":"a","role":"assistant","content":"First round"
                }))
                .unwrap(),
            );
            row.history_trace = Some(Arc::new(
                serde_json::from_value(json!({
                    "version":1,"turn_row_id":"u","turn_ordinal":1,
                    "attempts":[{"round":1,"attempt":1,"started_at_ms":100,
                        "duration_ms":5,"usage":{"prompt_tokens":10,"output_tokens":3}}]
                }))
                .unwrap(),
            ));
            w.view.rows.push(row);
            w.trace_history();
            assert_eq!(totals(w)["tokens"], 13);
            assert!(w.view.trace.span(&key("request", "", "first")).is_none());
            request(w, "second");
            w.trace_history();
            assert!(w.session.trace.current.is_some());
            assert!(w.view.trace.span(&key("request", "", "second")).is_some());
            assert_eq!(totals(w)["tokens"], 26);
        });
    }
}
