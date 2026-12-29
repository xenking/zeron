//! A read-only projection of one explicitly selected OpenRig workflow.
//! The panel owns the HTTP job and event invalidation. Replay and filters
//! only see a Journal. No routing decision is made from a displayed string.
use super::*;
use crate::trace::{Journal, safe, valid_id};
use jcode_desktop_openrig::work::trace as wire;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

mod index;
mod project;
#[cfg(test)]
mod tests;
pub(super) use index::Index;

fn unique<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

#[derive(Clone, PartialEq, Eq)]
struct Key {
    origin: wire::Origin,
    instance: String,
    created: Option<i64>,
}

impl Key {
    fn scope(&self, base: &str) -> String {
        let input = (
            base,
            self.origin.target.alias(),
            self.origin.target.origin(),
            &self.origin.id,
            &self.instance,
            self.created,
        );
        format!(
            "wf.{:x}",
            Sha256::digest(serde_json::to_vec(&input).expect("primitive keys"))
        )
    }

    fn matches(&self, seat: &Seat) -> bool {
        self.origin.id == seat.host
            && self.origin.target.alias() == seat.machine
            && (self.origin.target == seat.target
                || (self.origin.target.is_local_machine()
                    && seat.target.is_local_machine()
                    && self.origin.target.origin() == seat.target.origin()))
    }

    fn item(&self) -> WorkKey {
        WorkKey {
            host: self.origin.target.alias().into(),
            tab: "Workflows",
            id: self.instance.clone(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Source {
    Work(WorkKey),
    Seat(Seat),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Entry {
    key: Key,
    source: Source,
}

fn inventory(base: &str, ids: BTreeSet<String>) -> Fleet {
    let mut fleet = core::fetch_hud_fleet(base, &ids).unwrap_or_default();
    managed::resolve_executors(&mut fleet);
    fleet
}

impl Entry {
    pub(super) fn matches_return(&self, row: &Entry) -> bool {
        self == row
            || (self.key == row.key
                && matches!(self.source, Source::Seat(_))
                && matches!(&row.source, Source::Work(item) if item.tab == "Workflows"))
    }

    fn verify(&self, snap: &wire::Snapshot, fleet: &Fleet) -> Result<(), String> {
        let flow = &snap.instance.workflow;
        if self.key.instance != flow.instance_id
            || self
                .key
                .created
                .is_some_and(|t| flow.created_at.map(|ts| ts.timestamp_millis()) != Some(t))
        {
            return Err("The selected workflow changed. Reopen Work.".into());
        }
        let current = flow.current_frontier.as_deref().unwrap_or_default();
        let valid = match &self.source {
            Source::Work(item) if item.tab == "Queue" => {
                current.contains(&item.id)
                    && unique(snap.frontier.iter().filter(|p| p.packet_id == item.id)).is_some()
            }
            Source::Work(_) => true,
            Source::Seat(seat) => {
                self.key.matches(seat)
                    && Seat::resolve(fleet, &seat.target, &seat.native).as_ref() == Some(seat)
                    && snap.frontier.iter().any(|p| {
                        current.contains(&p.packet_id)
                            && p.owner_session.is_some()
                            && p.owner_session == seat.name
                    })
            }
        };
        valid
            .then_some(())
            .ok_or("The work assignment changed. Reopen Work.".into())
    }

    fn read(
        self,
        base: &str,
        routes: &[Executor],
        check_source: bool,
    ) -> Result<Box<WorkflowTrace>, String> {
        let snap = self
            .key
            .origin
            .trace(base, &self.key.instance)
            .map_err(|e| format!("Workflow trace unavailable · {}", safe(&e, 90)))?;
        let fleet = inventory(base, BTreeSet::from([self.key.origin.id.clone()]));
        if check_source {
            self.verify(&snap, &fleet)?;
        } else if self.key.created.is_some_and(|t| {
            snap.instance
                .workflow
                .created_at
                .map(|ts| ts.timestamp_millis())
                != Some(t)
        }) {
            return Err("The selected workflow instance changed.".into());
        }
        let scope = self.key.scope(base);
        Ok(Box::new(project::build(self, scope, &snap, &fleet, routes)))
    }
}

/// The navigation handle deliberately lives outside the serializable projection.
#[derive(Clone, PartialEq, Eq)]
struct Link {
    seat: Option<Seat>,
    historical: bool,
    actor: Option<String>,
    owner: Option<String>,
    sender: Option<String>,
    recipient: Option<String>,
    role: Option<String>,
    packet: String,
    step: Option<String>,
}

pub(crate) struct WorkflowTrace {
    pub(super) entry: Entry,
    pub journal: Journal,
    pub summary: Value,
    links: BTreeMap<String, Link>,
}

impl WorkflowTrace {
    pub fn scope(&self) -> &str {
        self.journal.scope()
    }

    pub fn links(&self, span: &str) -> Value {
        let Some(link) = self.links.get(span) else {
            return json!({"session":false,"fleet":false});
        };
        let available = link.seat.is_some();
        json!({
            "session":available, "fleet":available,
            "session_label": if link.historical {"Open executing session"} else {"Open current owner"},
            "actor":link.actor, "owner":link.owner, "sender":link.sender, "recipient":link.recipient,
            "role":link.role, "packet":link.packet, "step":link.step,
        })
    }
}

impl Rig {
    pub(crate) fn workflow(&self) -> Option<&WorkflowTrace> {
        self.workflow.as_deref()
    }

    pub(crate) fn workflow_ref(&self) -> Option<String> {
        self.workflow().map(|w| w.scope().to_owned())
    }

    pub(super) fn read_trace(&mut self, entry: Entry, busy: bool, check_source: bool) {
        self.refresh = false;
        let routes = self.routes.clone();
        self.start(busy, false, move |base, _| {
            Reply::Trace(entry.read(&base, &routes, check_source))
        });
    }

    pub(super) fn receive_trace(&mut self, result: Result<Box<WorkflowTrace>, String>) {
        self.last_read = Instant::now();
        match result {
            Ok(trace) => {
                self.trace_focus = Some(trace.entry.clone());
                self.view.workflow_scope = Some(trace.scope().to_owned());
                self.workflow = Some(trace);
            }
            Err(err) => {
                self.view.notice = err;
                self.view.workflow_scope = None;
                self.workflow = None;
                if self.view.rows.is_empty() {
                    // A failed HUD lookup is not a request to load the whole Fleet.
                    self.events = None;
                    self.refresh = false;
                }
            }
        }
    }

    /// The persisted value is an opaque scope. Re-resolve in the current user's
    /// bounded catalog. A matching name, changed host or a missing row won't do.
    pub(crate) fn restore_workflow(&mut self, reference: &str) -> Result<(), String> {
        if !reference
            .strip_prefix("wf.")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("Invalid workflow reference.".into());
        }
        let reference = reference.to_owned();
        self.trace_lookup(move |base, routes| {
            let (index, _) = Index::catalog(base);
            let Some(key) = unique(index.keys().filter(|k| k.scope(base) == reference)) else {
                return Reply::Trace(Err(
                    "The workflow is outside the current Work list or its host changed.".into(),
                ));
            };
            let entry = Entry {
                key: key.clone(),
                source: Source::Work(key.item()),
            };
            Reply::Trace(entry.read(base, &routes, true))
        })
    }

    /// Explicit HUD action. For multiple matches let the user select a Work row.
    pub(crate) fn trace_for_seat(&mut self, host: &str, session: &str) -> Result<(), String> {
        if !self.managed.contains(&(host.into(), session.into())) {
            return Err("Select a verified managed conversation.".into());
        }
        let host = host.to_owned();
        let native = session.to_owned();
        self.trace_lookup(move |base, routes| {
            let mut ids = BTreeSet::from([host.clone()]);
            ids.extend(
                routes
                    .iter()
                    .filter(|r| r.executor_host_id == host)
                    .map(|r| r.host_id.clone()),
            );
            let fleet = inventory(base, ids);
            let seat = unique(
                fleet
                    .hosts
                    .iter()
                    .filter_map(|h| Seat::resolve(&fleet, &h.target, &native))
                    .filter(|s| executor(&routes, &s.host, s.endpoint.as_deref()) == Some(&host)),
            );
            let Some(seat) = seat else {
                return Reply::Trace(Err("No unique live seat for this conversation.".into()));
            };
            let (mut work, origin) = match wire::Origin::one_host(base, &seat.machine, &seat.host) {
                Ok(result) => result,
                Err(e) => return Reply::Trace(Err(safe(&e, 96))),
            };
            let index = Index::new(&work, &[origin]);
            let assigned = index.assigned(&seat);
            if let [key] = assigned.as_slice() {
                let entry = Entry {
                    key: key.clone(),
                    source: Source::Seat(seat),
                };
                return Reply::Trace(entry.read(base, &routes, true));
            }
            if assigned.is_empty() {
                return Reply::Trace(Err(
                    "No current workflow verified for this seat in the available Work list.".into(),
                ));
            }
            // Resolve only when a seat has a single current assignment.
            // Otherwise keep the original Work list with the relevant instances in view.
            for h in &mut work.hosts {
                if let Ok(flows) = &mut h.workflows {
                    flows
                        .items
                        .retain(|f| assigned.iter().any(|a| a.instance == f.instance_id));
                }
            }
            let mut page = Page {
                trace_index: index,
                routes,
                ..Default::default()
            };
            page.work(work);
            for row in &mut page.rows {
                if row.work.as_ref().is_some_and(|w| w.tab == "Workflows") {
                    row.focused = true;
                    for action in &row.actions {
                        if let Some(Operation::Trace(entry)) = page.actions.get_mut(&action.id) {
                            entry.source = Source::Seat(seat.clone());
                        }
                    }
                }
            }
            Reply::Page(page)
        })
    }

    fn trace_lookup(
        &mut self,
        run: impl FnOnce(&str, Arc<[Executor]>) -> Reply + Send + 'static,
    ) -> Result<(), String> {
        let base = self.base.clone().ok_or("Configure a trusted Core first.")?;
        if self.writing.load(Ordering::Acquire) || self.prompt.is_some() {
            return Err("Finish the pending Core action first.".into());
        }
        self.show("");
        self.view.section = "Work".into();
        self.events = Some(Subscription::new(base));
        let routes = self.routes.clone();
        self.start(true, false, move |base, _| run(&base, routes));
        Ok(())
    }

    pub(crate) fn workflow_action(
        &mut self,
        scope: &str,
        span: &str,
        action: &str,
    ) -> Result<(), String> {
        let current = self
            .workflow()
            .filter(|t| t.scope() == scope)
            .ok_or("Workflow changed. Reopen Trace.")?;
        match action {
            "back" => {
                self.job = None;
                self.workflow = None;
                self.view.workflow_scope = None;
                self.view.notice.clear();
                self.read(true);
            }
            "refresh" => {
                if self.job.is_none() {
                    self.view.notice.clear();
                    self.read(true);
                }
            }
            "session" | "fleet" => {
                if self.view.busy {
                    return Err("Wait for the current Core read.".into());
                }
                let expected = current
                    .links
                    .get(span)
                    .filter(|l| l.seat.is_some())
                    .cloned()
                    .ok_or("No verified Jcode binding for this attempt.")?;
                let entry = current.entry.clone();
                let routes = self.routes.clone();
                let id = span.to_owned();
                let locate = action == "fleet";
                self.view.notice.clear();
                self.start(true, false, move |base, _| {
                    let result = entry.read(&base, &routes, false).and_then(|trace| {
                        if trace.links.get(&id) != Some(&expected) {
                            return Err(
                                "The execution, seat or access changed. Refresh Trace.".into()
                            );
                        }
                        expected.seat.ok_or("Session unavailable.".into())
                    });
                    if locate {
                        Reply::Locate(result)
                    } else {
                        Reply::Open(result)
                    }
                });
            }
            _ => return Err("Unknown workflow navigation action.".into()),
        }
        Ok(())
    }
}
