use super::*;
use crate::trace::WITHHELD;

impl Row {
    /// The server's call ID is distinct from both stream and stored row IDs.
    pub(crate) fn trace_call_id(&self) -> Option<&str> {
        if self.role != "tool" {
            return None;
        }
        let id = if self.live {
            self.id.strip_prefix("tool:")?
        } else {
            self.detail["tool"]["id"].as_str()?
        };
        valid_id(id).then_some(id)
    }
}

// The native chat keeps memory results hidden until its own explicit reveal.
// A Trace preview, search or replay never inherits that reveal.
fn hidden(row: &Row) -> bool {
    row.detail["hidden"] == true
        || !row.detail["memory"].is_null()
        || [&row.detail["name"], &row.detail["tool"]["name"]]
            .iter()
            .any(|name| {
                name.as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case("memory"))
            })
}

fn input(value: &Value, detail: &mut Detail, codemode: bool) {
    if value.is_null() {
        return;
    }
    let raw = value
        .as_str()
        .map(std::borrow::Cow::Borrowed)
        .unwrap_or_else(|| std::borrow::Cow::Owned(value.to_string()));
    let decoded = if value.is_string() && raw.len() <= 16 * 1024 {
        serde_json::from_str::<Value>(&raw).ok()
    } else {
        None
    };
    let args = decoded.as_ref().unwrap_or(value);
    // A serialized command can contain escaped key names. Check both the
    // actual argument object and the text before showing or indexing either.
    let text = if raw.contains('\\')
        && decoded
            .as_ref()
            .is_some_and(|v| safe(&v.to_string(), 16 * 1024) == WITHHELD)
    {
        WITHHELD.into()
    } else {
        safe(&raw, 16 * 1024)
    };
    detail.truncated |= raw.len() > 16 * 1024;
    if text != WITHHELD {
        detail.description = args
            .get("description")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|v| safe(v, 192));
        detail.command = args
            .get("command")
            .or_else(|| args.get("cmd"))
            .or_else(|| {
                if codemode {
                    args.get("code").or_else(|| args.get("js"))
                } else {
                    None
                }
            })
            .and_then(Value::as_str)
            .map(|s| safe(s, 16 * 1024));
        if let Some(file) = args
            .get("file_path")
            .or_else(|| args.get("path"))
            .and_then(Value::as_str)
        {
            detail.files = vec![safe(file, 512)];
        }
    }
    detail.input = Some(text);
}

/// Reuse the parsed row and its single existing prefix/suffix assembly. No
/// separate output buffer, no interpreted Markdown or inferred exit codes.
pub(super) fn enrich(span: &mut Span, row: &Row, allow_diff: bool) {
    let source = if row.live {
        &row.detail
    } else {
        &row.detail["tool"]
    };
    if let Some(name) = source["name"].as_str() {
        span.title = name.to_owned();
    }
    let d = &mut span.detail;
    let closed = !row.live || row.detail["complete"] == true;
    // Only the settled transcript knows which arguments may be retained.
    // Partial inputs can be withdrawn, including by an inline HTML receipt.
    if closed {
        *d = Detail {
            argument_tokens: d.argument_tokens,
            result_tokens: d.result_tokens,
            ..Detail::default()
        };
        span.row_id = Some(row.id.clone());
        let failed = source["is_error"] == true || source["failed"] == true;
        span.status = if failed {
            Status::Failed
        } else {
            Status::Succeeded
        };
        if hidden(row) {
            span.title = "Memory activity".into();
            *d = Detail {
                description: Some("Content hidden".into()),
                ..Default::default()
            };
        } else if row.detail["ask"].is_object() || span.title == "ask" {
            // Ask settlements may contain human answers and form fields.
            // The existing authorized card owns their display.
            d.description = Some("Decision recorded in chat".into());
            if row.detail["ask"]["withdrawal_reason"].is_string() {
                span.status = Status::Cancelled;
            }
        } else {
            input(&source["input"], d, span.title == "codemode");
            d.output = (!row.text.is_empty()).then(|| safe(&row.text, 16 * 1024));
            d.truncated |= row.text.len() > 16 * 1024;
            d.error = source["error"].as_str().map(|s| safe(s, 4096));
        }
        span.duration_ms = source["duration_ms"].as_u64().or(span.duration_ms);
        span.turn_diff = allow_diff
            && !hidden(row)
            && span.turn.is_some()
            && d.output.as_deref() != Some(WITHHELD)
            && row.has_file_receipt();
    }
    d.argument_tokens = row.detail["tokens"]["arguments"]
        .as_u64()
        .or(d.argument_tokens);
    d.result_tokens = row.detail["tokens"]["result"].as_u64().or(d.result_tokens);
    if !closed && span.row_id.is_none() {
        span.row_id = Some(row.id.clone());
    }
}

pub(super) fn receipts(tracker: &mut Tracker, j: &mut Journal, row: &Row, parent: &str) {
    if hidden(row) {
        return;
    }
    let Some(source) = j.span(parent) else { return };
    let turn = source.turn.clone();
    let host = source.host.clone();
    let r = if row.live {
        &row.detail["receipts"]
    } else {
        &row.detail["tool"]
    };
    let Some(calls) = r["codemode_calls"].as_array() else {
        return;
    };
    if r["codemode_calls_omitted"].as_u64().unwrap_or_default() > 0 || calls.len() > 512 {
        j.gap("Some nested receipts were omitted");
    }
    for (ordinal, call) in calls.iter().take(512).enumerate() {
        let Some(tool) = call["tool"].as_str() else {
            continue;
        };
        let status = match call["status"].as_str() {
            Some("success") => Status::Succeeded,
            Some("error") => Status::Failed,
            Some("interrupted") => Status::Interrupted,
            Some("running") => Status::Running,
            _ => Status::Unknown,
        };
        let start = call["started_at_ms"].as_i64();
        let duration = call["duration_ms"].as_u64();
        let end = if status.terminal() {
            start
                .zip(duration)
                .and_then(|(a, d)| a.checked_add(i64::try_from(d).ok()?))
        } else {
            None
        };
        // The receipt has no independent call ID. Its ordinal is local to
        // this exact wrapper, never a Results or session-navigation handle.
        let id = key("receipt", parent, &ordinal.to_string());
        if j.span(&id)
            .is_some_and(|s| s.title != tool || s.start_ms.is_some() && start != s.start_ms)
        {
            j.gap("Nested call identity changed");
            continue;
        }
        let detail = if tool.eq_ignore_ascii_case("memory") {
            Detail::default()
        } else {
            Detail {
                description: call["intent"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| safe(s, 192)),
                error: call["diagnostic"].as_str().map(str::to_owned),
                ..Default::default()
            }
        };
        tracker.record(
            j,
            Span {
                id,
                parent: Some(parent.into()),
                turn: turn.clone(),
                kind: Kind::Tool,
                title: tool.into(),
                actor: call["actor"].as_str().map(str::to_owned),
                host: host.clone(),
                status,
                start_ms: start,
                end_ms: end,
                duration_ms: duration,
                quality: Quality::Server,
                clock: SERVER.into(),
                detail,
                ..Default::default()
            },
        );
    }
}

impl Worker {
    pub(super) fn trace_tool_start(&mut self, call: &str, name: &str, exec: bool) {
        if !valid_id(call) {
            self.view.trace.gap("Tool without a stable call ID");
            return;
        }
        let active = self.session.trace.current.clone();
        let existing = self
            .session
            .trace
            .calls
            .get(call)
            .and_then(|id| self.view.trace.span(id));
        if let Some(s) = existing
            && (s.turn == active || active.is_none())
        {
            if s.status.terminal()
                || (exec && s.exec_ms.is_some())
                || (!exec && (name.is_empty() || s.title == name))
            {
                return;
            }
        }
        let id = key("call", active.as_deref().unwrap_or("unlinked"), call);
        let now = self.view.trace.elapsed_ms();
        let mut span = self.view.trace.span(&id).cloned().unwrap_or_else(|| Span {
            id,
            title: "Tool".into(),
            kind: Kind::Tool,
            status: Status::Running,
            parent: active.clone(),
            turn: active,
            host: self.view.host_id.clone(),
            call_id: Some(call.into()),
            row_id: Some(format!("tool:{call}")),
            quality: Quality::Observed,
            clock: OBSERVED.into(),
            start_ms: Some(now),
            ..Default::default()
        });
        if !name.is_empty() {
            span.title = name.into();
        }
        if exec {
            span.exec_ms = Some(now);
        }
        self.trace_write(span);
    }

    pub(in crate::harness) fn trace_tool_result(&mut self, call: &str, done: bool) {
        if self.view.clean || !self.trace_init() || !valid_id(call) {
            return;
        }
        let Some(row) = self
            .view
            .rows
            .iter()
            .rfind(|r| r.live && r.trace_call_id() == Some(call))
        else {
            return;
        };
        let current = self.session.trace.current.clone();
        let old = self
            .session
            .trace
            .calls
            .get(call)
            .and_then(|id| self.view.trace.span(id));
        if !done && old.is_none() {
            // Receipts and token estimates can arrive out of order or after
            // a page was truncated. They do not prove another call started.
            // The regular tool row retains them for a later matching result.
            self.view
                .trace
                .gap("Some receipts have no matching tool in the loaded range");
            return;
        }
        if done && old.is_some_and(|s| s.status.terminal()) {
            return;
        }
        let mut span = old.cloned().unwrap_or_else(|| Span {
            id: key("call", current.as_deref().unwrap_or("unlinked"), call),
            title: "Tool".into(),
            kind: Kind::Tool,
            parent: current.clone(),
            turn: current,
            host: self.view.host_id.clone(),
            call_id: Some(call.to_owned()),
            quality: Quality::Observed,
            clock: OBSERVED.into(),
            ..Default::default()
        });
        if done && span.clock == OBSERVED {
            span.end_ms = Some(self.view.trace.elapsed_ms());
        }
        enrich(&mut span, row, !self.private);
        let turn = span.turn.clone();
        let id = span.id.clone();
        self.session.trace.record(&mut self.view.trace, span);
        receipts(&mut self.session.trace, &mut self.view.trace, row, &id);
        if let Some(turn) = turn {
            self.trace_inline(&turn);
        }
    }
}
