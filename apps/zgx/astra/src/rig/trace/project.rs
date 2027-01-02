//! Map one Core trace into one span per packet. A packet can have several
//! waiting markers, but changing the packet (redrive) starts a new attempt.
use super::*;
use crate::trace::{Coverage, Detail, Edge, Kind, Quality, Span, Status};

fn clean(value: Option<&str>) -> Option<String> {
    value.filter(|v| !v.is_empty()).map(|v| safe(v, 160))
}
fn packet_id(packet: &str) -> String {
    format!("packet:{packet}")
}

fn queued(value: Option<&str>) -> Status {
    match value {
        Some("pending") => Status::Queued,
        Some("in-progress") => Status::Running,
        Some("blocked") => Status::Waiting,
        Some("canceled" | "denied") => Status::Cancelled,
        Some("failed") => Status::Failed,
        _ => Status::Unknown, // A closed queue row alone cannot complete a workflow step.
    }
}

#[derive(Default)]
struct Attempt<'a> {
    step: Option<&'a str>,
    current: bool,
    frontier: Option<&'a wire::Frontier>,
    closure: Option<&'a wire::Closure>,
    failure: Option<&'a wire::Failure>,
    packet: Option<&'a wire::Packet>,
    transitions: BTreeMap<u64, &'a wire::Transition>,
    waits: Vec<&'a wire::Closure>,
    conflict: bool,
}

impl<'a> Attempt<'a> {
    fn bind(&mut self, step: Option<&'a str>) {
        self.conflict |= self.step.is_some() && step.is_some() && self.step != step;
        self.step = self.step.or(step);
    }

    fn status(&self) -> Status {
        if self.conflict {
            return Status::Unknown;
        }
        if let Some(event) = self.closure {
            return match event.closure_reason.as_str() {
                "handoff" | "done" => Status::Succeeded,
                "failed" => Status::Failed,
                _ => Status::Unknown,
            };
        }
        if self.failure.is_some() {
            return Status::Failed;
        }
        if self.current && !self.waits.is_empty() && self.frontier.is_none() {
            return Status::Waiting;
        }
        queued(self.frontier.and_then(|f| f.queue_state.as_deref()))
    }
}

struct Graph<'a> {
    journal: Journal,
    attempts: BTreeMap<&'a str, Attempt<'a>>,
    steps: BTreeMap<&'a str, Option<&'a wire::Step>>,
    actors: BTreeMap<&'a str, Option<&'a wire::Actor>>,
    partial: bool,
}

impl<'a> Graph<'a> {
    fn gap(&mut self, message: &str) {
        self.partial = true;
        self.journal.gap(message);
    }

    fn ingest(&mut self, s: &'a wire::Snapshot) {
        let flow = &s.instance.workflow;
        if s.trail_completeness.as_deref() != Some("complete") {
            self.gap("Workflow history missing or incomplete");
        }
        if !s.unknowns.is_empty() {
            self.gap("Core reported unresolved workflow bindings")
        }
        if let Some(spec) = &s.instance.started_spec {
            for step in &spec.spec.steps {
                self.steps
                    .entry(&step.id)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(step));
            }
        }
        for packet in flow.current_frontier.iter().flatten() {
            self.attempts.entry(packet).or_default().current = true;
        }
        for item in &s.frontier {
            if let Some(a) = self.attempts.get_mut(item.packet_id.as_str()) {
                a.bind(item.step_id.as_deref());
                a.conflict |= a.frontier.replace(item).is_some_and(|old| old != item);
            } else {
                self.gap("Frontier packet missing from the selected instance")
            }
        }
        let mut events = BTreeMap::new();
        for event in &s.trail {
            if event.instance_id != flow.instance_id || !valid_id(&event.trail_id) {
                self.gap("Skipped an unverified workflow event");
                continue;
            }
            events
                .entry(&event.trail_id)
                .and_modify(|v: &mut Option<&wire::Closure>| {
                    if *v != Some(event) {
                        *v = None
                    }
                })
                .or_insert(Some(event));
        }
        for event in events.values() {
            let Some(event) = *event else {
                self.gap("Conflicting workflow events");
                continue;
            };
            if event.closure_reason == "resumed" {
                continue;
            } // operator, not the executor
            let a = self.attempts.entry(&event.prior_qitem_id).or_default();
            a.bind(Some(&event.step_id));
            if event.closure_reason == "waiting" {
                a.waits.push(event);
            } else {
                a.conflict |= a.current || a.closure.replace(event).is_some();
            }
        }
        for failure in &s.failures {
            if failure.instance_id != flow.instance_id || !valid_id(&failure.occurrence_id) {
                self.gap("Skipped an unverified failure");
                continue;
            }
            let a = self.attempts.entry(&failure.failed_packet_id).or_default();
            a.bind(Some(&failure.step_id));
            a.conflict |= a.failure.replace(failure).is_some_and(|old| old != failure)
                || a.closure.is_some_and(|e| e.closure_reason != "failed");
        }
        let before = self.attempts.len();
        self.attempts
            .retain(|id, _| id.len() <= 256 && valid_id(id));
        if before != self.attempts.len() {
            self.gap("Unsafe or missing packet identifiers")
        }
        let packets = s
            .execution_history
            .as_ref()
            .map(|h| &h.packets)
            .unwrap_or(&s.queue_window);
        for packet in packets {
            if let Some(a) = self.attempts.get_mut(packet.packet_id.as_str()) {
                a.conflict |= a.packet.replace(packet).is_some_and(|old| old != packet);
            }
        }
        if let Some(history) = &s.execution_history {
            if history.truncated {
                self.gap("Execution history truncated")
            }
            for actor in &history.actors {
                self.actors
                    .entry(&actor.trail_id)
                    .and_modify(|v| {
                        if *v != Some(actor) {
                            *v = None;
                        }
                    })
                    .or_insert(Some(actor));
            }
            for event in &history.transitions {
                if let Some(a) = self.attempts.get_mut(event.packet_id.as_str()) {
                    a.conflict |= a
                        .transitions
                        .insert(event.transition_id, event)
                        .is_some_and(|prior| prior != event);
                }
            }
        } else {
            self.gap("Execution bindings and claim timestamps unavailable")
        }
        if self.attempts.is_empty() {
            self.gap("No step history available")
        }
        // A conflicting duplicate cannot choose the actor, clock or evidence
        // by delivery order. Keep the packet identity and current membership.
        for attempt in self.attempts.values_mut().filter(|a| a.conflict) {
            *attempt = Attempt {
                current: attempt.current,
                conflict: true,
                ..Default::default()
            };
        }
        if self
            .attempts
            .values()
            .any(|a| a.conflict || a.step.is_none() || a.status() == Status::Unknown)
        {
            self.gap("Missing or conflicting step bindings")
        }
        self.edges(&events);
    }

    fn edges(&mut self, events: &BTreeMap<&'a String, Option<&'a wire::Closure>>) {
        let mut completed: BTreeMap<&str, Option<&str>> = BTreeMap::new();
        for (&id, a) in &self.attempts {
            if let Some(step) = a.step
                && a.status() == Status::Succeeded
            {
                completed
                    .entry(step)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(id));
            }
        }
        let missing = std::cell::Cell::new(false);
        let attempts = &self.attempts;
        let journal = &mut self.journal;
        let mut link = |from: &str, to: &str, relation: &str, evidence: &str| {
            if !attempts.get(from).is_some_and(|a| !a.conflict)
                || !attempts.get(to).is_some_and(|a| !a.conflict)
                || from == to
            {
                missing.set(true);
                return;
            }
            journal.link(Edge {
                from: packet_id(from),
                to: packet_id(to),
                relation: relation.into(),
                evidence: evidence.into(),
            });
        };
        for (&id, a) in attempts {
            if a.conflict {
                continue;
            }
            if let Some(next) = a.failure.and_then(|f| f.redrive_packet_id.as_deref())
                && attempts.get(next).is_some_and(|b| b.step == a.step)
            {
                link(id, next, "retry", "failure.redrivePacketId");
            }
            if let Some(blocker) = a.frontier.and_then(|p| p.blocked_on.as_deref())
                && attempts.contains_key(blocker)
            {
                link(id, blocker, "blocked_by", "frontier.blockedOn");
            }
            if let Some(request) = a.packet.and_then(|p| p.reply_to.as_deref())
                && attempts.contains_key(request)
            {
                link(request, id, "reply", "packet.replyTo");
            }
            let required = a.frontier.map(|p| &p.depends_on).or_else(|| {
                self.steps
                    .get(a.step?)
                    .copied()
                    .flatten()
                    .map(|step| &step.depends_on)
            });
            if let Some(deps) = required {
                for step in deps {
                    if let Some(Some(from)) = completed.get(step.as_str()) {
                        link(
                            from,
                            id,
                            if deps.len() > 1 { "join" } else { "depends" },
                            "step.depends_on",
                        );
                    } else {
                        missing.set(true);
                    }
                }
            }
        }
        for event in events.values().flatten() {
            let Some(next) = event.next_qitem_id.as_deref() else {
                continue;
            };
            let prior = event.prior_qitem_id.as_str();
            if event.closure_reason == "resumed" {
                if let Some(a) = attempts.get(prior)
                    && a.status() == Status::Failed
                    && a.step == Some(event.step_id.as_str())
                    && attempts.get(next).is_some_and(|b| b.step == a.step)
                    && a.failure
                        .and_then(|f| f.redrive_packet_id.as_ref())
                        .is_none()
                {
                    link(prior, next, "retry", "trail.resumed");
                }
            } else if matches!(event.closure_reason.as_str(), "handoff" | "done") {
                link(prior, next, "dispatch", "trail.nextQitemId");
                // Only dependency-mode Core stamps the full fan-out in closure evidence.
                // Corroborate every extra target with a real binding and a pinned edge.
                if event.next_packets.first().map(String::as_str) == Some(next) {
                    for target in event.next_packets.iter().skip(1) {
                        if let Some(known) = attempts.get(target.as_str())
                            && let Some(step) = known.step
                            && self
                                .steps
                                .get(step)
                                .copied()
                                .flatten()
                                .is_some_and(|def| def.depends_on.contains(&event.step_id))
                            && completed.get(event.step_id.as_str()) == Some(&Some(prior))
                        {
                            link(prior, target, "dispatch", "projected frontier");
                        }
                    }
                }
            }
        }
        if missing.get() {
            self.gap("Some workflow links could not be verified")
        }
    }
}

impl Graph<'_> {
    fn seat(
        &self,
        key: &Key,
        id: &str,
        a: &Attempt<'_>,
        fleet: &Fleet,
        routes: &[Executor],
    ) -> Option<Seat> {
        if a.conflict {
            return None;
        }
        let seat = if let Some(event) = a.closure {
            // A durable binding stamped by Core at projection is necessary.
            // Looking up an old actor name in today's Fleet would open a successor.
            let proof = (*self.actors.get(event.trail_id.as_str())?)?;
            if proof.packet_id != id || Some(&proof.session) != event.actor_session.as_ref() {
                return None;
            }
            let seat = key.item().seat(fleet, &proof.session)?;
            if seat.binding.as_ref() != Some(&proof.binding) {
                return None;
            }
            seat
        } else {
            if !a.current || a.status().terminal() {
                return None;
            }
            key.item()
                .seat(fleet, a.frontier?.owner_session.as_deref()?)?
        };
        if !key.matches(&seat) || seat.binding.is_none() {
            return None;
        }
        executor(routes, &seat.host, seat.endpoint.as_deref())?;
        Some(seat)
    }
}

/// Only the typed action and its recorded time cross this projection.
/// The decision text and any operator-supplied evidence stay in Core.
fn decisions(history: &wire::History, journal: &mut Journal) {
    let mut by_id = BTreeMap::new();
    for d in &history.decisions {
        by_id
            .entry(&d.action_id)
            .and_modify(|entry: &mut Option<&wire::Decision>| {
                if *entry != Some(d) {
                    *entry = None
                }
            })
            .or_insert(Some(d));
    }
    for (action, d) in by_id {
        let Some(d) = d.filter(|_| action.len() <= 256 && valid_id(action)) else {
            journal.gap("Unverified workflow decision");
            continue;
        };
        let parent = packet_id(&d.packet_id);
        let Some(step) = journal.span(&parent).filter(|s| s.kind == Kind::Step) else {
            continue;
        };
        let title = match d.verb.as_str() {
            "resolve" => "Blocker resolved",
            "approve" => "Approval recorded",
            "deny" => "Request denied",
            "answer" => "Answer recorded",
            _ => continue,
        };
        let id = format!("decision:{action}");
        let at = d.acted_at.map(|t| t.timestamp_millis());
        let span = Span {
            id: id.clone(),
            parent: Some(parent.clone()),
            kind: Kind::Event,
            title: title.into(),
            actor: clean(d.actor_session.as_deref()),
            host: step.host.clone(),
            clock: step.clock.clone(),
            start_ms: at,
            end_ms: at,
            status: Status::Succeeded,
            quality: if at.is_some() {
                Quality::Server
            } else {
                Quality::Unknown
            },
            ..Default::default()
        };
        if journal.upsert(span) {
            journal.link(Edge {
                from: parent,
                to: id,
                relation: "reply".into(),
                evidence: "decision.actionId".into(),
            });
        }
    }
}

fn wait_spans(a: &Attempt<'_>, step: &Span, journal: &mut Journal) {
    let mut pending: Option<&wire::Transition> = None;
    let mut intervals = Vec::new();
    for t in a.transitions.values() {
        if t.state == "blocked" {
            pending.get_or_insert(t);
        } else if queued(Some(&t.state)) != Status::Unknown
            || matches!(t.state.as_str(), "done" | "handed-off")
        {
            if let Some(start) = pending.take() {
                intervals.push((start, Some(*t)));
            }
        }
    }
    if let Some(start) = pending {
        intervals.push((start, None))
    }
    let mut add = |event: String, start: Option<i64>, end: Option<i64>, status: Status| {
        let id = format!("wait:{event}");
        journal.upsert(Span {
            id: id.clone(),
            parent: Some(step.id.clone()),
            kind: Kind::Wait,
            title: "Waiting for a decision or dependency".into(),
            actor: step.actor.clone(),
            host: step.host.clone(),
            clock: step.clock.clone(),
            start_ms: start,
            end_ms: end,
            status,
            quality: if start.or(end).is_some() {
                Quality::Server
            } else {
                Quality::Unknown
            },
            ..Default::default()
        });
        journal.link(Edge {
            from: step.id.clone(),
            to: id,
            relation: "wait".into(),
            evidence: event,
        });
    };
    if intervals.is_empty() {
        for wait in &a.waits {
            let at = wait.closed_at.map(|t| t.timestamp_millis());
            add(
                format!("trail:{}", wait.trail_id),
                None,
                at,
                Status::Unknown,
            );
        }
    }
    for (start, end) in intervals {
        let status = if end.is_some() {
            Status::Succeeded
        } else if step.status == Status::Waiting {
            Status::Waiting
        } else {
            Status::Unknown
        };
        add(
            format!("transition:{}", start.transition_id),
            start.ts.map(|t| t.timestamp_millis()),
            end.and_then(|t| t.ts).map(|t| t.timestamp_millis()),
            status,
        );
    }
}

pub(super) fn build(
    entry: Entry,
    scope: String,
    s: &wire::Snapshot,
    fleet: &Fleet,
    routes: &[Executor],
) -> WorkflowTrace {
    let mut graph = Graph {
        journal: Journal::new(scope.clone(), 1, Coverage::Complete),
        attempts: BTreeMap::new(),
        steps: BTreeMap::new(),
        actors: BTreeMap::new(),
        partial: false,
    };
    graph.ingest(s);
    let w = &s.instance.workflow;
    let host = safe(&entry.key.origin.id, 160);
    let mut active = Vec::new();
    let mut blockers = Vec::new();
    let mut links = BTreeMap::new();
    let mut rows = Vec::new();
    let mut missing_actor = false;
    let mut missing_timing = false;
    for (&id, a) in &graph.attempts {
        let span_id = packet_id(id);
        let seat = graph.seat(&entry.key, id, a, fleet, routes);
        let status = a.status();
        let step = clean(a.step);
        let f = a.frontier;
        let actor = clean(a.closure.and_then(|e| e.actor_session.as_deref()));
        let owner = clean(f.and_then(|p| p.owner_session.as_deref()));
        let sender = clean(a.packet.and_then(|p| p.source_session.as_deref()));
        let recipient = clean(a.packet.and_then(|p| p.destination_session.as_deref()));
        let role = clean(a.closure.and_then(|e| e.step_role.as_deref()));
        let mut description = Vec::new();
        let lane = actor.clone().or_else(|| owner.clone());
        let label = step.clone().unwrap_or_else(|| "Unresolved step".into());
        if a.current {
            active.push(json!({"id":span_id,"step":step,"owner":owner,"state":status}));
        }
        if a.closure.is_some() && seat.is_none() {
            missing_actor = true;
        }
        if status == Status::Waiting || f.is_some_and(|p| p.blocked_on.is_some()) {
            let reason = if f.is_some_and(|p| p.gate.is_some()) {
                "Waiting for a decision".to_owned()
            } else if let Some(id) = f
                .and_then(|p| p.blocked_on.as_deref())
                .filter(|id| graph.attempts.contains_key(*id))
            {
                format!("Blocked by {id}")
            } else if f.is_some_and(|p| !p.depends_on.is_empty() || p.blocked_on.is_some()) {
                "Waiting for a dependency".into()
            } else {
                "Waiting".into()
            };
            if reason != "Waiting" {
                description.push(reason.clone());
            }
            let mut parts = Vec::new();
            if let Some(owner) = &owner {
                parts.push(owner.as_str());
            }
            if !label.eq_ignore_ascii_case("decision") || !f.is_some_and(|p| p.gate.is_some()) {
                parts.push(&label);
            }
            parts.push(&reason);
            blockers.push(json!({"id":span_id, "label":parts.join(" · ")}));
        } else if a.failure.is_some_and(|e| e.status == "unresolved") {
            blockers.push(json!({"id":span_id,"label":format!("{label} · unresolved failure")}));
        }
        let stamp = a
            .closure
            .and_then(|e| e.closed_at)
            .or_else(|| a.failure.and_then(|e| e.failed_at));
        let mut start = a
            .packet
            .and_then(|p| p.queued_at)
            .map(|t| t.timestamp_millis());
        let end = stamp.map(|t| t.timestamp_millis());
        let mut exec = a
            .packet
            .and_then(|p| p.claimed_at)
            .map(|t| t.timestamp_millis());
        if start.zip(end).is_some_and(|(a, b)| a > b) {
            start = None;
            exec = None;
        }
        if exec.is_some_and(|t| start.is_some_and(|s| t < s) || end.is_some_and(|e| t > e)) {
            exec = None;
        }
        missing_timing |= start.is_none() || status.terminal() && end.is_none();
        let span = Span {
            id: span_id.clone(),
            kind: Kind::Step,
            title: label,
            actor: lane,
            host: Some(host.clone()),
            clock: scope.clone(),
            status,
            start_ms: start,
            exec_ms: exec,
            end_ms: end,
            quality: if start.or(end).is_some() {
                Quality::Server
            } else {
                Quality::Unknown
            },
            revision: s.instance.version,
            detail: Detail {
                description: (!description.is_empty()).then(|| description.join(" · ")),
                ..Default::default()
            },
            ..Default::default()
        };
        links.insert(
            span_id,
            Link {
                seat,
                historical: a.closure.is_some(),
                actor,
                owner,
                sender,
                recipient,
                role,
                packet: id.to_owned(),
                step,
            },
        );
        rows.push((span, a));
    }
    if missing_actor {
        graph
            .journal
            .gap("Some historical seats cannot be verified")
    }
    if missing_timing {
        graph.journal.gap("Some packet timestamps are unavailable")
    }
    rows.sort_by(|(a, _), (b, _)| {
        (&a.actor, a.start_ms.or(a.end_ms), &a.id).cmp(&(&b.actor, b.start_ms.or(b.end_ms), &b.id))
    });
    for (i, (mut span, a)) in rows.into_iter().enumerate() {
        span.sequence = Some(i as u64);
        wait_spans(a, &span, &mut graph.journal);
        graph.journal.upsert(span);
    }
    if let Some(history) = &s.execution_history {
        decisions(history, &mut graph.journal);
    }
    let summary = json!({
        "name":safe(&w.workflow_name,160),"version":clean(w.workflow_version.as_deref()),
        "instance":safe(&w.instance_id,256),"host":host,"rig":clean(s.instance.bound_rig.as_deref()),
        "status":clean(w.status.as_deref()),"creator":clean(w.created_by_session.as_deref()),
        "active":active,"blockers":blockers,"partial":graph.partial||missing_actor||missing_timing,
    });
    WorkflowTrace {
        entry,
        journal: graph.journal,
        summary,
        links,
    }
}
