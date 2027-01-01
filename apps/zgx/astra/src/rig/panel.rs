use super::*;
use jcode_desktop_openrig::{attention::Kind, sections::ReadWindow};
use sha2::{Digest, Sha256};
#[cfg(test)]
mod inbox_tests;
mod work;

const SECTIONS: &[SectionKind] = &[
    SectionKind::Fleet,
    SectionKind::Inbox,
    SectionKind::Work,
    SectionKind::Build,
    SectionKind::Chat,
    SectionKind::Scopes,
    SectionKind::Terminals,
    SectionKind::Needs,
    SectionKind::System,
    SectionKind::Config,
    SectionKind::Connections,
    SectionKind::Usage,
    SectionKind::UsageHosts,
    SectionKind::Cost,
];

pub(crate) fn section_names() -> impl Iterator<Item = String> {
    SECTIONS.iter().map(|k| format!("{k:?}"))
}

pub(super) fn supported(name: &str) -> bool {
    section_names().any(|k| k == name)
}

fn private(text: &str) -> bool {
    let key = text.to_ascii_lowercase();
    [
        "bearer",
        "password",
        "credential",
        "secret",
        "private_key",
        "api_key",
        "auth_token",
        "terminal-token",
        "access_token",
        "token=",
    ]
    .iter()
    .any(|word| key.contains(word))
}
pub(super) fn safe(text: &str) -> String {
    if private(text) {
        return "[sensitive field withheld]".into();
    }
    let mut clean: String = text
        .chars()
        .filter(|&c| crate::trace::visible_char(c))
        .take(4096)
        .collect();
    if private(&clean) {
        return "[sensitive field withheld]".into();
    }
    if text.len() > clean.len() && clean.chars().count() == 4096 {
        clean.push('…');
    }
    clean
}

fn describe(parts: &[(&str, Option<&str>)]) -> String {
    parts
        .iter()
        .filter_map(|(label, value)| {
            let value = value.filter(|s| !s.is_empty())?;
            Some(if label.is_empty() {
                value.to_owned()
            } else {
                format!("{label} {value}")
            })
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn reviewable(kind: build::Kind) -> bool {
    matches!(
        kind,
        build::Kind::Agent | build::Kind::Rig | build::Kind::Workflow | build::Kind::Application
    )
}

impl Row {
    fn new(depth: u8, label: &str, status: Option<&str>, detail: &str) -> Self {
        Self {
            depth,
            label: safe(label),
            status: safe(status.unwrap_or("")),
            detail: safe(detail),
            ..Default::default()
        }
    }
}

// Only collapse the exact OpenRig one-shot template. A custom instruction,
// a remembered choice or a changed policy must be visible without disclosure.
fn once_notice(item: &Item, body: &str) -> Option<&'static str> {
    let source = item.source.as_deref()?;
    let action = permission_action(item)?;
    let [question] = item.questions.as_deref()? else {
        return None;
    };
    let [yes, no] = question["options"].as_array()?.as_slice() else {
        return None;
    };
    let allow = yes["label"].as_str()?;
    let deny = no["label"].as_str()?;
    if question["id"] != "permission" || !allow.starts_with("Allow") || !deny.starts_with("Deny") {
        return None;
    }
    let yes_id = yes["id"].as_str()?;
    let no_id = no["id"].as_str()?;
    let conversation = body.lines().nth(3)?.strip_prefix("- **Conversation:** ")?;
    let expected = format!("{source}'s agent asks permission for one tool call, and is waiting on it.

- **Tool call:** {action}, as the agent described it.
- **Conversation:** {conversation}
- **Why you:** you are the default person, and no one else is chosen for this seat.

**The options the agent offered:**
- {allow} (allow_once, {yes_id}): allows this one tool call.
- {deny} (reject_once, {no_id}): refuses this one tool call.

Your answer, a choice or your own words, goes to this host's receiving agent, which decides this one request while the agent waits: it acts on a clear answer at once, and asks you back when your words aren't clear. Where no agent can decide here, your answer is kept and the request waits, and nothing runs: decide directly with rig seat decide-permission, or set up a receiving agent. Closing this without answering counts as no answer, and then OpenRig's default applies: the request is permitted. If the agent's turn ends first, your answer isn't sent.");
    (body == expected)
        .then_some("OpenRig allows this call by default if the request ends unanswered.")
}

// The exact action can contain Markdown of its own. Leave the entire fenced payload untouched.
fn permission_text(body: &str) -> String {
    let (head, payload) = body.split_at(body.find("\n```").unwrap_or(body.len()));
    let mut text = head.to_owned();
    for label in [
        "Tool call",
        "Conversation",
        "Why you",
        "The options the agent offered",
        "Tool",
        "The exact action",
    ] {
        text = text.replace(&format!("**{label}:**"), &format!("{label}:"));
    }
    text + payload
}

fn permission_action(item: &Item) -> Option<&str> {
    if item.kind() != Kind::Permission {
        return None;
    }
    item.title
        .as_deref()?
        .strip_prefix(&format!("Permission: {} asks to ", item.source.as_deref()?))
}

fn parked_summary(body: &str) -> String {
    let reason = body.strip_suffix(" — Remedy: attach a live watchdog id, arm an atomic timer, or name a live blocker qitem. The queue is a conveyor: work with a workspace home that is deferred/not-imminent belongs in its workspace mission/slice, not in HELD.").unwrap_or(body);
    if let Some(open) = reason
        .strip_prefix("idle-at-prompt with ")
        .and_then(|s| s.strip_suffix(" open obligation(s) and 0 unhealthy HELD row(s)"))
        .and_then(|s| s.parse::<usize>().ok())
    {
        return format!(
            "Waiting for input · {open} open {}",
            if open == 1 { "task" } else { "tasks" }
        );
    }
    reason.into()
}

fn inbox_text(item: &Item, compact: bool) -> String {
    let (from, to) = (item.source.as_deref(), item.destination.as_deref());
    let route = match (from, to) {
        (Some(a), Some(b)) => format!("{a} → {b}"),
        _ => describe(&[("From", from), ("To", to)]),
    };
    let mut lines = vec![route];
    let title = item.title.as_deref().unwrap_or_default();
    let body = item.body.as_deref().unwrap_or_default();
    let source = from.unwrap_or_default();
    let action = permission_action(item);
    if !body.is_empty() && body != title {
        lines.push(match item.kind() {
            _ if private(body) => safe(body),
            Kind::Permission if compact && body == "permission_prompt" => {
                "Permission prompt".into()
            }
            Kind::Permission if compact => once_notice(item, body)
                .map(str::to_owned)
                .unwrap_or_else(|| permission_text(body)),
            Kind::Permission => permission_text(body),
            Kind::Parked if compact => parked_summary(body),
            _ => body.to_owned(),
        });
    }
    if let Some(reason) = item.reason.as_deref()
        && reason.trim() != body.trim()
        && reason != title
    {
        lines.push(format!("Reason: {reason}"));
    }
    for q in item
        .questions
        .iter()
        .flatten()
        .filter_map(|q| q["question"].as_str())
    {
        if q != body
            && q != title
            && !action.is_some_and(|a| q == format!("Allow {source} to {a}?"))
        {
            lines.push(q.into());
        }
    }
    lines.retain(|line| !line.is_empty());
    safe(&lines.join("\n"))
}

impl Page {
    fn add(&mut self, depth: u8, label: &str, status: Option<&str>, detail: &str) {
        self.rows.push(Row::new(depth, label, status, detail));
    }

    pub(super) fn offer(&mut self, row: &mut Row, label: &str, operation: Operation) {
        let id = next_id();
        let is_link = matches!(
            operation,
            Operation::Open(_)
                | Operation::OpenOwner(..)
                | Operation::Conversation(_)
                | Operation::Trace(_)
        );
        self.actions.insert(id.clone(), operation);
        row.actions.push(Button {
            id,
            is_link,
            label: safe(label),
        });
    }

    fn issue(&mut self, issue: &str) {
        self.add(0, "OpenRig", Some("Unavailable"), issue);
    }

    pub(super) fn identify(&mut self, fleet: &Fleet) {
        let mut roles = RoleMap::new();
        for host in &fleet.hosts {
            if let Some(id) = &host.self_host_id {
                for seat in host
                    .rigs
                    .iter()
                    .flatten()
                    .flat_map(|r| r.pods.iter().flatten())
                    .flat_map(|p| &p.seats)
                {
                    if let Some(native) = &seat.jcode_session_id {
                        let owner = executor(&self.routes, id, seat.jcode_endpoint.as_deref())
                            .unwrap_or(id);
                        let unique = self.managed.insert((owner.to_owned(), native.clone()));
                        let by_session = roles.entry(owner.to_owned()).or_default();
                        if !unique {
                            // Distinct origins may resolve to the same executor.
                            by_session.remove(native);
                        } else if executor(&self.routes, id, seat.jcode_endpoint.as_deref())
                            .is_some()
                            && Seat::resolve(fleet, &host.target, native).is_some()
                            && !seat.logical_id.trim().is_empty()
                        {
                            let role = seat
                                .logical_id
                                .strip_suffix(".agent")
                                .unwrap_or(&seat.logical_id);
                            let name = seat.canonical_session_name.as_deref().unwrap_or(role);
                            by_session.insert(
                                native.clone(),
                                SessionRole {
                                    seat: safe(name),
                                    role: safe(role),
                                    status: seat.activity.as_deref().map(safe),
                                },
                            );
                        }
                        if host.queue_host_id() == "local" && seat.jcode_endpoint.is_none() {
                            self.local_managed.insert(native.clone());
                        }
                    }
                }
            }
        }
        self.roles = Some(roles);
    }

    fn link(
        &mut self,
        row: &mut Row,
        fleet: &Fleet,
        target: &HostTarget,
        id: &str,
        show_trace: bool,
    ) {
        if let Some(seat) = Seat::resolve(fleet, target, id) {
            if executor(&self.routes, &seat.host, seat.endpoint.as_deref()).is_some() {
                self.offer(row, "Open Jcode", Operation::Open(seat.clone()));
            } else {
                row.detail
                    .push_str(" · Separate execution host. Use Core for this conversation.");
            }
            if seat.name.is_some() {
                self.offer(row, "Conversation", Operation::Conversation(seat.clone()));
            }
            if show_trace {
                self.seat_trace(row, &seat);
            }
        } else {
            row.detail
                .push_str(" · No unique live Jcode binding on this host.");
        }
    }

    pub(super) fn fleet(&mut self, fleet: &Fleet) {
        for host in &fleet.hosts {
            self.add(
                0,
                &host.name,
                host.status.as_deref(),
                host.error.as_deref().unwrap_or_else(|| {
                    if host.self_host_id.is_none() {
                        "Missing host identity"
                    } else {
                        host.queue_host_id()
                    }
                }),
            );
            let Some(rigs) = &host.rigs else {
                self.add(1, "Rigs", Some("Unavailable"), "");
                continue;
            };
            if rigs.is_empty() {
                self.add(1, "No rigs", None, "");
            }
            for rig in rigs {
                let ambiguous = rigs
                    .iter()
                    .any(|other| other.id != rig.id && other.name == rig.name);
                self.add(
                    1,
                    &rig.name,
                    rig.status.as_deref(),
                    if ambiguous { &rig.id } else { "" },
                );
                let Some(pods) = &rig.pods else {
                    self.add(2, "Seats", Some("Unavailable"), "");
                    continue;
                };
                for pod in pods {
                    self.add(
                        2,
                        pod.name
                            .as_deref()
                            .or(pod.id.as_deref())
                            .unwrap_or("Ungrouped"),
                        None,
                        "",
                    );
                    for s in &pod.seats {
                        let pct = s.context_percent.map(|n| format!("{n:.1}%"));
                        let activity = s.activity.as_deref();
                        let idle = activity.is_some_and(|value| value.eq_ignore_ascii_case("idle"));
                        let count = s
                            .current_work_count
                            .filter(|n| *n != 0 || !idle)
                            .map(|n| n.to_string());
                        let session = s.session_status.as_deref().filter(|value| {
                            ![s.status.as_deref(), activity]
                                .into_iter()
                                .flatten()
                                .any(|other| other.eq_ignore_ascii_case(value))
                        });
                        let configured = s
                            .model
                            .as_deref()
                            .filter(|model| Some(*model) != s.running_model.as_deref());
                        let detail = describe(&[
                            ("", s.runtime.as_ref().map(Runtime::label)),
                            ("", activity),
                            ("Session", session),
                            ("Work", count.as_deref()),
                            ("Context", pct.as_deref()),
                            (
                                if configured.is_some() { "Running" } else { "" },
                                s.running_model.as_deref(),
                            ),
                            ("Configured", configured),
                            ("", s.route_error),
                            ("", s.canonical_session_name.as_deref()),
                            ("Waiting", s.attention_reason()),
                        ]);
                        let mut row = Row::new(3, &s.logical_id, s.status.as_deref(), &detail);
                        if let Some(id) = &s.jcode_session_id {
                            self.link(&mut row, fleet, &host.target, id, true);
                        } else if s.runtime == Some(Runtime::Jcode) {
                            row.detail.push_str(" · No verified Jcode session.");
                        }
                        self.rows.push(row);
                    }
                }
            }
        }
    }

    fn inbox(&mut self, snap: &Snapshot) {
        let Some(inbox) = &snap.inbox else {
            self.issue("Inbox not loaded");
            return;
        };
        for h in &inbox.hosts {
            self.add(
                0,
                &h.host_id,
                Some(&h.status),
                h.error.as_deref().unwrap_or_default(),
            );
        }
        for issue in &inbox.issues {
            self.issue(issue);
        }
        for (index, item) in inbox.items.iter().enumerate() {
            if inbox.items[..index].iter().any(|prior| prior.id == item.id) {
                continue;
            }
            let kind = match &item.id {
                ItemId::Queue { item, .. } => format!("Queue · {item}"),
                ItemId::Seat { rig, node, .. } => format!("Seat · {rig}/{node}"),
                ItemId::Parked { rig, node, .. } => format!("Parked · {rig}/{node}"),
                ItemId::HeldMessage {
                    rig, node, message, ..
                } => format!("Held · {rig}/{node}/{message}"),
            };
            let when = item.updated_at.or(item.created_at).map(|v| v.to_rfc3339());
            let metadata = describe(&[("", Some(&kind)), ("", when.as_deref())]);
            let detail = format!("{}\n{metadata}", inbox_text(item, false));
            let title = item.title.as_deref().unwrap_or(item.kind().label());
            let label = match permission_action(item) {
                Some(action) => format!("{} · Permission: {action}", item.id.host_id()),
                None => format!("{} · {title}", item.id.host_id()),
            };
            let mut row = Row::new(0, &label, item.state.as_deref(), &detail);
            if let Some(link) = &item.session {
                self.link(&mut row, &snap.fleet, &link.target, &link.native_id, false);
            }
            // A formatted label includes the machine and detail adds metadata.
            // Neither may push part of the request beyond the display limit.
            let complete = row.label == label && row.detail == detail;
            let decision = can_decide(snap, item).filter(|_| complete);
            let unavailable = decision.is_none() && !item.actions().is_empty();
            if let Some((host, target)) = decision {
                row.decision = decisions::Card::new(item);
                self.offers(&mut row, host, target, item, None);
                if let ItemId::Queue { item: packet, .. } = &item.id {
                    let source = WorkKey {
                        host: item.id.host_id().into(),
                        tab: "Queue",
                        id: packet.clone(),
                    };
                    self.work_trace(&mut row, &source, Some(host));
                }
            }
            if row.decision.is_none() {
                let mut text = inbox_text(item, true);
                if unavailable {
                    let notice = if !complete || !can_show_request(item) {
                        " · Open the original request to review the full text."
                    } else {
                        " · Cannot verify a unique item and host."
                    };
                    row.detail.push_str(notice);
                    text.push_str(notice);
                }
                // Do not transfer disclosure state when a local alias moves to another Core.
                let origin = snap
                    .fleet
                    .hosts
                    .iter()
                    .find(|h| h.queue_host_id() == item.id.host_id())
                    .and_then(|h| h.self_host_id.as_deref());
                let scope = (origin, &item.id, &item.source, &item.destination);
                row.inbox = Some(InboxSummary {
                    key: format!("inbox-{:x}", Sha256::digest(format!("{scope:?}"))),
                    text,
                });
            }
            self.rows.push(row);
        }
        if inbox.items.is_empty() && !inbox.hosts.is_empty() && inbox.issues.is_empty() {
            self.add(0, "No pending requests", None, "");
        }
    }

    fn chat(&mut self, fleet: &Fleet) {
        for (roster, h) in chat::roster(fleet).zip(&fleet.hosts) {
            self.add(
                0,
                roster.name,
                h.status.as_deref(),
                h.error.as_deref().unwrap_or_default(),
            );
            for seat in roster.seats {
                let mut row = Row::new(
                    1,
                    seat.role.label(),
                    seat.status,
                    seat.runtime.map(Runtime::label).unwrap_or(""),
                );
                match seat.access {
                    chat::Access::Native { target, session_id } => {
                        self.link(&mut row, fleet, target, session_id, true)
                    }
                    chat::Access::Relay { recipient, reason } => {
                        row.detail = safe(reason.explanation());
                        if let Some(host) = identity(fleet, h)
                            && !matches!(seat.runtime, Some(Runtime::Jcode))
                        {
                            self.offer(
                                &mut row,
                                "Message",
                                Operation::Relay {
                                    host: host.into(),
                                    recipient,
                                },
                            );
                        }
                    }
                    chat::Access::Unavailable(reason) => row.detail = safe(reason.explanation()),
                }
                self.rows.push(row);
            }
        }
    }

    fn read<T>(
        &mut self,
        label: &str,
        result: Result<ReadWindow<T>, String>,
        render: impl Fn(&mut Self, T),
    ) {
        match result {
            Ok(window) => {
                self.add(
                    1,
                    label,
                    Some(&window.items.len().to_string()),
                    if window.truncated { "Partial list" } else { "" },
                );
                for item in window.items {
                    render(self, item);
                }
            }
            Err(error) => self.add(1, label, Some("Unavailable"), &error),
        }
    }

    pub(super) fn build(&mut self, build: build::Build) {
        if let Some(issue) = build.discovery_issue {
            self.issue(&issue);
        }
        for host in build.hosts {
            self.add(0, &host.host, None, "");
            for (catalog, result) in host.catalogs {
                self.read(catalog.label(), result, |page, entry| {
                    let mut row =
                        Row::new(2, &entry.name, entry.version.as_deref(), entry.kind.label());
                    row.category = Some(entry.kind.label());
                    let label = if reviewable(entry.kind) {
                        "Review"
                    } else {
                        "Details"
                    };
                    page.offer(
                        &mut row,
                        label,
                        Operation::Preview(host.host.clone(), Arc::new(entry)),
                    );
                    page.rows.push(row);
                });
            }
        }
    }

    // Metadata is a read-only snapshot of the selected host's catalog, even
    // when a different host advertises an entry with the same id.
    fn artifact(&mut self, host: &str, entry: &build::Entry) {
        self.back(&entry.name);
        self.add(
            0,
            host,
            Some(entry.kind.label()),
            entry.summary.as_deref().unwrap_or(""),
        );
        for (key, value) in [("Version", &entry.version), ("Source", &entry.source)] {
            if let Some(text) = value {
                self.add(1, key, None, text);
            }
        }
        if matches!(entry.kind, build::Kind::Plugin | build::Kind::AgentImage) {
            let runtimes = entry.runtimes.join(", ");
            self.add(
                1,
                "Runtimes",
                None,
                if runtimes.is_empty() {
                    "Unknown"
                } else {
                    &runtimes
                },
            );
        }
        if entry.kind == build::Kind::Plugin {
            let count = entry.skill_count.map(|n| n.to_string());
            self.add(1, "Skill count", count.as_deref().or(Some("Unknown")), "");
        }
        if let Some(files) = &entry.files {
            self.read("Files", Ok(files.clone()), |page, path| {
                page.add(2, &path, None, "")
            });
        }
    }

    pub(super) fn preview(&mut self, result: Result<build::Preview, String>) {
        match result {
            Ok(build::Preview::Workflow(window)) => self.read("Steps", Ok(window), |page, step| {
                page.add(
                    2,
                    &step.step_id,
                    step.role.as_deref(),
                    step.objective.as_deref().unwrap_or(""),
                )
            }),
            Ok(build::Preview::Agent(window) | build::Preview::Rig(window)) => {
                self.read("Members", Ok(window), |page, member| {
                    page.add(
                        2,
                        &member.name,
                        member.runtime.as_deref(),
                        &describe(&[
                            ("Model", member.model.as_deref()),
                            ("Agent", member.agent_ref.as_deref()),
                            ("Profile", member.profile.as_deref()),
                        ]),
                    )
                })
            }
            Err(error) => self.issue(&error),
        }
    }

    pub(super) fn section(&mut self, snapshot: &Snapshot, name: &str) {
        let Some(section) = snapshot
            .sections
            .iter()
            .find(|s| format!("{:?}", s.kind) == name)
        else {
            self.issue("Missing section");
            return;
        };
        for row in &section.rows {
            let limited = private(&row.label) || section.kind == SectionKind::Config;
            let mut fields: Vec<_> = row
                .detail
                .iter()
                .filter(|(k, _)| {
                    !private(k)
                        && (!limited
                            || matches!(
                                k.as_str(),
                                "scope" | "visibility" | "application" | "override"
                            ))
                })
                // A sensitive account field must not hide independent cost or usage facts.
                .map(|(k, v)| format!("{k} {}", safe(v)))
                .collect();
            if !limited && let Some(meter) = &row.meter {
                fields.push(safe(&meter.label));
            }
            self.add(
                row.depth,
                &row.label,
                if limited {
                    Some("Read only")
                } else {
                    row.status.as_deref()
                },
                &fields.join(" · "),
            );
        }
        if section.rows.is_empty() && snapshot.error.is_none() {
            self.add(0, "No records", None, "");
        }
    }

    fn back(&mut self, title: &str) {
        let mut row = Row::new(0, title, None, "");
        self.offer(&mut row, "Back", Operation::Back);
        self.rows.push(row);
    }

    fn conversation(&mut self, base: &str, seat: &Seat) -> Result<(), String> {
        let name = seat.name.as_deref().ok_or("No canonical seat name.")?;
        self.back(&format!("{} / {name}", seat.machine));
        seat.check(base)?;
        let (chat, recipient) = managed::conversation(base, &seat.machine, name)?;
        if seat
            .binding
            .as_ref()
            .is_none_or(|expected| !chat.matches(expected))
            || seat.endpoint != chat.endpoint
        {
            return Err("The conversation changed. Reopen Fleet.".into());
        }
        let mut row = Row::new(
            0,
            "Managed conversation",
            Some(&chat.state),
            &describe(&[
                ("Running model", chat.model.as_deref()),
                ("", chat.why.as_deref()),
            ]),
        );
        if let Some(recipient) = recipient {
            self.offer(
                &mut row,
                "Message",
                Operation::Message(seat.clone(), recipient),
            );
        }
        if matches!(chat.state.as_str(), "idle" | "working")
            && seat.machine == "local"
            && let Ok(choice) = managed::model_choice(&seat.target, &seat.node)
        {
            if let Some(saved) = &choice.saved {
                row.detail
                    .push_str(&format!(" · Saved model {}", safe(saved)));
            }
            self.offer(
                &mut row,
                "Set model",
                Operation::Model(seat.clone(), choice),
            );
        }
        if let Ok((work, origin)) =
            core::work::trace::Origin::one_host(base, &seat.machine, &seat.host)
        {
            self.trace_index = trace::Index::new(&work, &[origin]);
            self.seat_trace(&mut row, seat);
        }
        self.rows.push(row);
        for msg in chat.messages {
            self.add(1, &msg.role, None, &msg.text);
        }
        Ok(())
    }
}

fn identity<'a>(fleet: &'a Fleet, h: &'a Host) -> Option<&'a str> {
    let id = h.self_host_id.as_deref()?;
    (h.error.is_none()
        && !id.is_empty()
        && id.trim() == id
        && !id.chars().any(char::is_control)
        && fleet
            .hosts
            .iter()
            .filter(|peer| peer.self_host_id.as_deref() == Some(id))
            .count()
            == 1)
        .then_some(id)
}

// Check the same projection when offering and when consuming a decision.
fn can_show_request(item: &Item) -> bool {
    let text = [
        item.title.as_deref(),
        item.source.as_deref(),
        item.destination.as_deref(),
        item.body.as_deref(),
        item.reason.as_deref(),
    ]
    .into_iter()
    .flatten()
    .chain(
        item.questions
            .iter()
            .flatten()
            .filter_map(|q| q["question"].as_str()),
    )
    .collect::<Vec<_>>()
    .join("\n");
    safe(&text) == text && item.actions().iter().all(|a| safe(a.label()) == a.label())
}

pub(super) fn can_decide<'a>(snap: &'a Snapshot, item: &Item) -> Option<(&'a str, &'a HostTarget)> {
    let inbox = snap.inbox.as_ref()?;
    let mut same = inbox.items.iter().filter(|i| i.id == item.id);
    if same.next() != Some(item) || same.next().is_some() || !can_show_request(item) {
        return None;
    }
    let target = snap.attention_target(&item.id)?;
    let host = snap.fleet.hosts.iter().find(|h| &h.target == target)?;
    if matches!(item.id, ItemId::Queue { .. })
        && !inbox
            .hosts
            .iter()
            .any(|r| r.host_id == item.id.host_id() && r.status == "ok" && r.error.is_none())
    {
        return None;
    }
    Some((identity(&snap.fleet, host)?, target))
}

pub(super) fn load(base: &str, section: &str, detail: &Detail, routes: Arc<[Executor]>) -> Page {
    let mut page = Page {
        routes,
        ..Default::default()
    };
    match detail {
        Detail::Decisions(host, native) => page.decisions(base, host, native),
        Detail::Conversation(seat) => {
            if let Err(err) = page.conversation(base, seat) {
                page.issue(&err);
            }
        }
        Detail::Work(key) => page.inspect(base, key),
        Detail::Preview(host, entry) => {
            page.artifact(host, entry);
            if reviewable(entry.kind) {
                page.preview(build::fetch_preview(base, host, &entry.id));
            }
        }
        Detail::List => match section {
            "Work" => {
                let (index, work) = trace::Index::catalog(base);
                page.trace_index = index;
                page.work(work);
            }
            "Build" => page.build(build::fetch_build(base)),
            _ => {
                let mut snap = match section {
                    "Fleet" | "Chat" => core::fetch_inventory(base, false),
                    "Inbox" | "Needs" => core::fetch_inventory(base, true),
                    _ => core::fetch_snapshot(base),
                };
                if matches!(section, "Fleet" | "Inbox" | "Chat" | "Needs")
                    || !page.routes.is_empty()
                {
                    managed::resolve_executors(&mut snap.fleet);
                }
                page.identify(&snap.fleet);
                if matches!(section, "Fleet" | "Chat" | "Inbox" | "Needs")
                    && !snap.fleet.hosts.is_empty()
                {
                    page.trace_index = trace::Index::catalog(base).0;
                }
                if let Some(err) = &snap.error {
                    page.issue(err);
                }
                match section {
                    "Fleet" => page.fleet(&snap.fleet),
                    "Inbox" | "Needs" => page.inbox(&snap),
                    "Chat" => page.chat(&snap.fleet),
                    _ => page.section(&snap, section),
                }
            }
        },
    }
    page
}
