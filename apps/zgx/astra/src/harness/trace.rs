//! Normalize only the already-authorized Harness stream and selected history
//! page. No new subscription, request, client action, or transcript store.
use super::*;
use crate::trace::{
    CostKind, Coverage, Detail, Journal, Kind, Quality, Span, Status, Usage, safe, valid_id,
};
use sha2::{Digest, Sha256};

mod attempts;
mod history;
mod live;
#[cfg(test)]
mod tests;
mod tools;

/// Preserve wire roles before any legacy transcript role inferred from text.
/// Delivery metadata is not a permission or acceptance of a queued prompt.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Origin {
    #[default]
    Ordinary,
    OpenRig,
    OtherDelivery,
    BackgroundNotice,
    Interruption,
}

impl Origin {
    pub(super) fn for_row(message: &sdk::HistoryMessage) -> Self {
        use jcode_session_types::MessageAuthor;
        match (message.role.as_str(), &message.author) {
            ("background_task", _) => Self::BackgroundNotice,
            ("interruption_notice", _) => Self::Interruption,
            ("user", Some(MessageAuthor::Automation { source })) if source == "openrig" => {
                Self::OpenRig
            }
            ("user", Some(MessageAuthor::Automation { .. } | MessageAuthor::Agent { .. })) => {
                Self::OtherDelivery
            }
            _ => Self::Ordinary,
        }
    }
}

const OBSERVED: &str = "harness-monotonic";
const SERVER: &str = "session-history";
const LIMIT: usize = 50_000;

/// Hash namespace components independently of display aliases, cwd, or prompt
/// text. Only these opaque identifiers are eligible for trace bookmarks.
fn key(kind: &str, parent: &str, id: &str) -> String {
    let mut digest = Sha256::new();
    digest.update((parent.len() as u64).to_be_bytes());
    digest.update(parent);
    digest.update(id);
    format!("{kind}.{:x}", digest.finalize())
}

fn seconds_ms(seconds: f64) -> Option<u64> {
    (seconds.is_finite() && seconds >= 0. && seconds <= i64::MAX as f64 / 1000.)
        .then(|| (seconds * 1000.).round() as u64)
}

#[derive(Default)]
struct Count {
    steps: usize,
    tools: usize,
    agents: usize,
    failures: usize,
}

/// A pending acceptance is reconciled to a persisted message only inside
/// the unique new suffix after a previously confirmed history boundary.
struct Pending {
    local: String,
    after: Option<String>,
}

#[derive(Default)]
pub(super) struct Tracker {
    current: Option<String>,
    pending: Option<Pending>,
    calls: HashMap<String, String>,
    seen_requests: HashSet<String>,
    waits: HashMap<String, String>,
    counts: HashMap<String, Count>,
    anchors: HashMap<String, String>,
    tail: Option<String>,
    recovery: bool,
    next: u64,
}

impl Tracker {
    fn record(&mut self, j: &mut Journal, mut span: Span) -> bool {
        let id = span.id.clone();
        let old = j.span(&id);
        let previous = old.map(|s| s.status);
        if span.sequence.is_none() && old.is_none() {
            self.next = self.next.saturating_add(1);
            span.sequence = Some(self.next);
        }
        if !j.upsert(span) {
            return false;
        }
        let Some(s) = j.span(&id) else { return false };
        if s.kind == Kind::Tool
            && let Some(call) = &s.call_id
        {
            self.calls.insert(call.clone(), id.clone());
        }
        if let Some(turn) = &s.turn {
            let c = self.counts.entry(turn.clone()).or_default();
            if s.kind != Kind::Turn && previous.is_none() {
                c.steps += 1;
                c.tools += usize::from(s.kind == Kind::Tool);
                c.agents += usize::from(s.kind == Kind::Agent);
            }
            c.failures += usize::from(
                s.kind != Kind::Turn
                    && s.status == Status::Failed
                    && previous != Some(Status::Failed),
            );
        }
        true
    }

    fn summary(&self, j: &Journal, id: &str) -> Option<Value> {
        let turn = j.span(id)?;
        let count = self.counts.get(&turn.id)?;
        let duration = turn.duration_ms.or_else(|| {
            let end = turn.end_ms.or_else(|| {
                (turn.status == Status::Running && turn.quality == Quality::Observed)
                    .then(|| j.elapsed_ms())
            })?;
            u64::try_from(end.checked_sub(turn.start_ms?)?).ok()
        });
        Some(json!({
            "turn":turn.id, "status":turn.status, "duration_ms":duration,
            "steps":count.steps,"tools":count.tools,"agents":count.agents,
            "failures":count.failures,"quality":turn.quality,
        }))
    }
}

impl Worker {
    fn trace_init(&mut self) -> bool {
        if self.current.load(Ordering::Acquire) != self.view.generation {
            return false;
        }
        let Some(id) = self.view.session_id.as_deref() else {
            return false;
        };
        if self.view.trace.scope().is_empty()
            || self.view.trace.generation() != self.view.generation
        {
            let route = self
                .queue_markers
                .as_ref()
                .map(|m| m.host.clone())
                .or_else(|| self.view.host_id.clone())
                // A legacy binding with no verified profile key is never
                // restorable as another server merely by sharing an alias.
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            let modes = format!(
                "{}:{}:{}:{id}",
                self.view.clean, self.view.read_only, self.private
            );
            let scope = key("harness", &route, &modes);
            self.view.trace = Journal::new(scope, self.view.generation, Coverage::LiveOnly);
            self.session.trace = Tracker::default();
        }
        true
    }

    fn trace_write(&mut self, mut span: Span) {
        if span.host.is_none() {
            span.host.clone_from(&self.view.host_id);
        }
        let turn = span.turn.clone();
        if self.session.trace.record(&mut self.view.trace, span)
            && let Some(turn) = turn
        {
            self.trace_inline(&turn);
        }
    }

    fn trace_inline(&mut self, turn: &str) {
        let Some(anchor) = self
            .session
            .trace
            .anchors
            .get(turn)
            .map(String::as_str)
            .or_else(|| self.view.trace.span(turn).and_then(|s| s.row_id.as_deref()))
        else {
            return;
        };
        if let Some(row) = self.view.rows.iter_mut().rev().find(|r| r.id == anchor) {
            row.trace = self.session.trace.summary(&self.view.trace, turn);
        }
    }

    pub(super) fn trace_accepted(&mut self) {
        if !self.trace_init() {
            return;
        }
        let Some(row) = self.view.rows.last() else {
            return;
        };
        if self.session.trace.current.is_some() {
            // Injected messages may steer an existing response. Without a
            // new boundary there is no evidence that another turn started.
            self.view
                .trace
                .gap("Additional input within an active response");
            return;
        }
        let id = key("pending", self.view.trace.scope(), &row.id);
        let turn = Span {
            id: id.clone(),
            turn: Some(id.clone()),
            row_id: Some(row.id.clone()),
            title: history::preview(row),
            start_ms: Some(self.view.trace.elapsed_ms()),
            kind: Kind::Turn,
            status: Status::Running,
            quality: Quality::Observed,
            clock: OBSERVED.into(),
            ..Default::default()
        };
        self.session.trace.current = Some(id.clone());
        self.session.trace.recovery = false;
        self.session.trace.pending = Some(Pending {
            local: id,
            after: self.session.trace.tail.clone(),
        });
        self.trace_write(turn);
    }

    pub(super) fn trace_answer(&mut self, id: &str) {
        if !self.trace_init() {
            return;
        }
        let Some(turn) = self
            .session
            .trace
            .current
            .as_deref()
            .and_then(|t| self.view.trace.span(t))
        else {
            return;
        };
        let turn_id = turn.id.clone();
        let target = self
            .view
            .rows
            .iter()
            .rfind(|r| r.live && r.id == id)
            .map(|row| row.id.clone())
            .or_else(|| turn.row_id.clone());
        let Some(target) = target else { return };
        let prev = self
            .session
            .trace
            .anchors
            .get(&turn_id)
            .or(turn.row_id.as_ref());
        if prev == Some(&target) {
            return;
        }
        if let Some(row) = self.view.rows.iter_mut().rfind(|r| Some(&r.id) == prev) {
            row.trace = None;
        }
        self.session.trace.anchors.insert(turn_id.clone(), target);
        self.trace_inline(&turn_id);
    }

    fn trace_stop(&mut self, status: Status) {
        let Some(id) = self.session.trace.current.take() else {
            return;
        };
        let Some(mut turn) = self.view.trace.span(&id).cloned() else {
            return;
        };
        turn.status = status;
        if turn.clock == OBSERVED {
            turn.end_ms = Some(self.view.trace.elapsed_ms());
        }
        self.trace_write(turn);
    }
}
