//! Native, demand-driven OpenRig panel. Credentials, URLs, bindings and action payloads
//! remain on the Rust side. A view never owns the lifecycle of its seats.
use jcode_desktop_openrig::{
    self as core, HostTarget, SectionKind, Snapshot,
    attention::{Action, Receipt},
    build, chat,
    fleet::{Fleet, Host, Runtime},
    inbox::{Item, ItemId},
    managed,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

mod decisions;
mod panel;
pub(crate) use panel::section_names;
mod trace;
pub(crate) use trace::WorkflowTrace;
#[cfg(test)]
mod tests;

#[derive(Default, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    pub section: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision_owner: Option<String>,
    pub inspecting: bool,
    pub busy: bool,
    pub notice: String,
    pub rows: Vec<Row>,
    pub prompt: Option<Prompt>,
    pub workflow_scope: Option<String>,
}

#[derive(Default, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub depth: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<decisions::Card>,
    pub label: String,
    pub status: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inbox: Option<InboxSummary>,
    pub actions: Vec<Button>,
    pub focused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<WorkTag>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<&'static str>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct InboxSummary {
    pub key: String,
    pub text: String,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct WorkTag {
    tab: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    instance: Option<String>,
    owner: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
struct WorkKey {
    host: String,
    tab: &'static str,
    id: String,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Button {
    pub id: String,
    pub is_link: bool,
    pub label: String,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Prompt {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attach: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline: Option<String>,
    pub title: String,
    pub effect: String,
    pub input: String,
    pub required: bool,
}

/// Explicit operator-provided alias. Core endpoint strings are never used as connection addresses.
#[derive(serde::Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Executor {
    host_id: String,
    endpoint: String,
    executor_host_id: String,
}

fn executor<'a>(
    routes: &'a [Executor],
    host_id: &'a str,
    endpoint: Option<&str>,
) -> Option<&'a str> {
    match endpoint {
        None => Some(host_id),
        Some(alias) => routes
            .iter()
            .find(|r| r.host_id == host_id && r.endpoint == alias)
            .map(|r| r.executor_host_id.as_str()),
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Seat {
    host: String,
    machine: String,
    target: HostTarget,
    rig: String,
    pod: Option<String>,
    node: String,
    name: Option<String>,
    native: String,
    endpoint: Option<String>,
    binding: Option<managed::Binding>,
}

impl Seat {
    fn resolve(fleet: &Fleet, target: &HostTarget, native: &str) -> Option<Self> {
        let expected = fleet.hosts.iter().find(|h| &h.target == target)?;
        let identity = expected
            .self_host_id
            .as_deref()
            .filter(|id| !id.is_empty() && id.trim() == *id && !id.chars().any(char::is_control))?;
        let (host, rig, pod, seat) = fleet.jcode_seat(identity, native)?;
        if &host.target != target
            || host.error.is_some()
            || seat.route_error.is_some()
            || seat.session_status.as_deref() != Some("running")
        {
            return None;
        }
        Some(Self {
            host: identity.into(),
            machine: host.queue_host_id().to_owned(),
            target: target.clone(),
            rig: rig.id.clone(),
            pod: pod.id.clone(),
            node: seat.id.clone(),
            name: seat.canonical_session_name.clone(),
            native: native.into(),
            endpoint: seat.jcode_endpoint.clone(),
            binding: seat.binding.clone(),
        })
    }

    fn check(&self, base: &str) -> Result<(), String> {
        let mut fleet = core::fetch_section(base, SectionKind::Fleet).fleet;
        managed::resolve_executors(&mut fleet);
        if Self::resolve(&fleet, &self.target, &self.native).as_ref() != Some(self) {
            return Err("The seat changed or disconnected. Reopen Fleet.".into());
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Operation {
    Open(Seat),
    Inspect(WorkKey),
    Trace(trace::Entry),
    OpenOwner(WorkKey, Seat),
    Conversation(Seat),
    Preview(String, Arc<build::Entry>),
    Back,
    Decision {
        seat: Option<Box<Seat>>,
        host: String,
        target: HostTarget,
        item: Arc<Item>,
        offered: Action,
    },
    Relay {
        host: String,
        recipient: chat::Recipient,
    },
    Message(Seat, managed::Recipient),
    Model(Seat, managed::ModelChoice),
}

impl Operation {
    fn prompt(&self) -> Option<Prompt> {
        let (title, effect, input, required) = match self {
            Self::Decision {
                host,
                item,
                offered,
                ..
            } => (
                format!(
                    "{} · {} · {}",
                    host,
                    item.title.as_deref().unwrap_or(item.kind().label()),
                    offered.label()
                ),
                offered.effect(),
                offered.input_label().unwrap_or("Reason (optional)"),
                offered.input_label().is_some(),
            ),
            Self::Relay { host, .. } => (
                format!("Message · {host}"),
                "Send this message once via OpenRig to the selected agent.".into(),
                "Message",
                true,
            ),
            Self::Message(seat, ..) => (
                format!(
                    "Message · {} / {}",
                    seat.machine,
                    seat.name.as_deref().unwrap_or(&seat.node)
                ),
                "Send via Core to the currently bound conversation only.".into(),
                "Message",
                true,
            ),
            Self::Model(seat, ..) => (
                format!("Seat model · {} / {}", seat.machine, seat.node),
                "Ask Core to save this model. It may also change the running conversation.".into(),
                "Model ID",
                true,
            ),
            _ => return None,
        };
        let id = next_id();
        Some(Prompt {
            attach: matches!(self, Self::Message(_, recipient) if recipient.can_attach())
                .then(|| format!("rig-seat-{id}")),
            id,
            inline: None,
            title: panel::safe(&title),
            effect: panel::safe(&effect),
            input: input.into(),
            required,
        })
    }

    fn execute(
        self,
        base: &str,
        text: &str,
        files: &[crate::harness::ReplyFile],
        valid: &AtomicBool,
        routes: &[Executor],
    ) -> Result<String, String> {
        let check = || {
            if valid.load(Ordering::Acquire) {
                Ok(())
            } else {
                Err("View changed. Nothing sent.".to_owned())
            }
        };
        check()?;
        match self {
            Self::Decision {
                seat,
                host,
                target,
                item,
                offered,
            } => {
                let snapshot = if let Some(seat) = seat {
                    decisions::recheck(base, &seat, &item, routes)?
                } else {
                    Snapshot::decision(base, &host, &item.id).ok_or(
                        "The source of this request is unavailable. Refresh and try again.",
                    )?
                };
                if !panel::can_decide(&snapshot, &item)
                    .is_some_and(|(h, t)| h == host && t == &target)
                    || !item.actions().contains(&offered)
                {
                    return Err(
                        "Request, revision or host changed. Review the latest offer.".into(),
                    );
                }
                let confirmed = offered
                    .confirm(text)
                    .ok_or("Complete the required field.")?;
                check()?;
                match confirmed.execute(&target)? {
                    Receipt::RunnerAnswered => Ok("Runner recorded the answer.".into()),
                    Receipt::RunnerRefused(reason) => Ok(format!("Runner refused · {reason}")),
                    Receipt::Recorded => Ok("Core recorded the decision.".into()),
                }
            }
            Self::Relay { host, recipient } => {
                let fleet = core::fetch_section(base, SectionKind::Fleet).fleet;
                let still_offered=chat::roster(&fleet).zip(&fleet.hosts).any(|(roster,h)|{
                    h.self_host_id.as_ref()==Some(&host)&&h.error.is_none()&&roster.seats.into_iter().any(|s|
                        matches!(s.access,chat::Access::Relay{recipient:current,..} if current==recipient))
                });
                if !still_offered {
                    return Err("Agent changed or disconnected. No message was sent.".into());
                }
                check()?;
                recipient.send(text)
            }
            Self::Message(seat, recipient) => {
                seat.check(base)?;
                let (_, fresh) = managed::conversation(
                    base,
                    &seat.machine,
                    seat.name.as_deref().ok_or("Seat not named.")?,
                )?;
                if fresh.as_ref() != Some(&recipient) {
                    return Err("Conversation binding or send permission changed.".into());
                }
                check()?;
                if files.is_empty() {
                    recipient.send(text)?;
                } else {
                    let payload = crate::harness::ReplyFile::rig_packets(files)?;
                    check()?;
                    recipient.send_with_files(text, payload)?;
                }
                Ok("Core confirmed delivery.".into())
            }
            Self::Model(seat, choice) => {
                seat.check(base)?;
                if managed::model_choice(&seat.target, &seat.node)? != choice {
                    return Err("Saved model changed. Reopen the conversation.".into());
                }
                check()?;
                choice.set(text).map(str::to_owned)
            }
            _ => Err("Select an offered action.".into()),
        }
    }
}

fn next_id() -> String {
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    format!("r{}", SEQUENCE.fetch_add(1, Ordering::Relaxed))
}

/// Presentation only. Never use a sidebar label to route a request or grant access.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SessionRole {
    seat: String,
    role: String,
    status: Option<String>,
}

impl SessionRole {
    pub(crate) fn trace_name(&self) -> String {
        self.label(false)
    }

    pub(crate) fn chat_name(&self) -> String {
        self.label(true)
    }

    fn label(&self, compact: bool) -> String {
        let clean = |text: &str| {
            crate::trace::safe(text.trim(), 96)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut role = clean(&self.role);
        let mut seat = clean(&self.seat);
        if compact && !role.is_empty() {
            if let Some((local, rig)) = seat.split_once('@')
                && !rig.is_empty()
                && (local == role || local.strip_suffix("-agent") == Some(role.as_str()))
            {
                seat = rig.to_owned();
            }
            if let Some(initial) = role.get_mut(..1) {
                initial.make_ascii_uppercase();
            }
        }
        if role.is_empty() || role.eq_ignore_ascii_case(&seat) {
            seat
        } else if seat.is_empty() {
            role
        } else {
            format!("{role} · {seat}")
        }
    }
}

type RoleMap = BTreeMap<String, BTreeMap<String, SessionRole>>;
// Only a positively identified or configured Core may restrict an otherwise
// personal Jcode host. A partial inventory must never stand in for an empty one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum InventoryState {
    Standalone,
    Complete,
    Incomplete,
}

fn inventory_state(
    fleet: &Fleet,
    ids: &BTreeSet<String>,
    selected: &str,
    required: bool,
) -> InventoryState {
    for id in ids {
        let mut hosts = fleet
            .hosts
            .iter()
            .filter(|host| host.self_host_id.as_ref() == Some(id));
        let Some(host) = hosts.next() else {
            return if required || ids.len() > 1 {
                InventoryState::Incomplete
            } else {
                InventoryState::Standalone
            };
        };
        let Some(rigs) = &host.rigs else {
            return InventoryState::Incomplete;
        };
        if hosts.next().is_some() || host.error.is_some() {
            return InventoryState::Incomplete;
        }
        for rig in rigs {
            let Some(pods) = &rig.pods else {
                return InventoryState::Incomplete;
            };
            // Other IDs here are only the configured origins of this executor.
            // Their /nodes can carry a nativeRef without its execution endpoint.
            if id != selected
                && pods
                    .iter()
                    .flat_map(|p| &p.seats)
                    .any(|s| s.route_error.is_some())
            {
                return InventoryState::Incomplete;
            }
        }
    }
    InventoryState::Complete
}

fn unique<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

#[derive(Default)]
struct Page {
    trace_index: Arc<trace::Index>,
    routes: Arc<[Executor]>,
    rows: Vec<Row>,
    actions: BTreeMap<String, Operation>,
    managed: BTreeSet<(String, String)>,
    local_managed: BTreeSet<String>,
    // None on pages such as Work that did not load a new Fleet.
    roles: Option<RoleMap>,
}

#[derive(Default, Clone)]
enum Detail {
    #[default]
    List,
    Decisions(String, String),
    Work(WorkKey),
    Conversation(Seat),
    Preview(String, Arc<build::Entry>),
}

struct Subscription {
    active: Arc<AtomicBool>,
    dirty: Arc<AtomicBool>,
}
impl Drop for Subscription {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}
impl Subscription {
    fn new(base: String) -> Self {
        let active = Arc::new(AtomicBool::new(true));
        let dirty = Arc::new(AtomicBool::new(false));
        let (enabled, invalidate) = (active.clone(), dirty.clone());
        thread::spawn(move || {
            let mut delay = 1;
            while enabled.load(Ordering::Acquire) {
                let mut seen = false;
                let _ = core::subscribe_events(
                    &base,
                    || !enabled.load(Ordering::Acquire),
                    |_| {
                        seen = true;
                        invalidate.store(true, Ordering::Release);
                        enabled.load(Ordering::Acquire)
                    },
                );
                invalidate.store(true, Ordering::Release);
                if seen {
                    delay = 1;
                }
                for _ in 0..10 * delay {
                    if !enabled.load(Ordering::Acquire) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                delay = (delay * 2).min(30);
            }
        });
        Self { active, dirty }
    }
}

enum Reply {
    Page(Page),
    Trace(Result<Box<WorkflowTrace>, String>),
    Locate(Result<Seat, String>),
    Open(Result<Seat, String>),
    Write(Result<String, String>),
}

// A write belongs to its original conversation, not the currently visible tab.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ReceiptTarget {
    Section(String),
    Decision(String, String),
}

struct Job {
    rx: Receiver<Reply>,
    active: Arc<AtomicBool>,
    write: Option<ReceiptTarget>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}

enum FleetFocus {
    Chat(String, String),
    Execution(Box<Seat>),
}

pub struct Rig {
    trace_index: Arc<trace::Index>,
    routes: Arc<[Executor]>,
    base: Option<String>,
    require_core: bool,
    checked: BTreeMap<String, InventoryState>,
    lookup: BTreeMap<String, Receiver<(InventoryState, Page)>>,
    view: View,
    managed: BTreeSet<(String, String)>,
    local_managed: BTreeSet<String>,
    roles: RoleMap,
    actions: BTreeMap<String, Operation>,
    prompt: Option<Operation>,
    detail: Detail,
    events: Option<Subscription>,
    job: Option<Job>,
    receipts: BTreeMap<ReceiptTarget, String>,
    open: Option<(String, String)>,
    location: Option<Box<Seat>>,
    focus: Option<FleetFocus>,
    workflow: Option<Box<WorkflowTrace>>,
    trace_focus: Option<trace::Entry>,
    last_read: Instant,
    refresh: bool,
}

impl Default for Rig {
    fn default() -> Self {
        let mut rig = Self::new(&core::default_base_url()).unwrap_or_else(|_| Self::init(None));
        rig.require_core = std::env::var_os("OPENRIG_URL").is_some_and(|url| !url.is_empty());
        rig
    }
}

impl Rig {
    /// Accept an operator-configured local Core origin, never a value from an applet.
    pub fn new(base: &str) -> Result<Self, String> {
        if !HostTarget::primary(base, "local").is_local_machine()
            || base
                .trim_end_matches('/')
                .split_once("://")
                .is_none_or(|(_, authority)| authority.contains(['/', '@']))
            || !["http://", "https://"]
                .iter()
                .any(|scheme| base.starts_with(scheme))
            || base
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        {
            return Err("Configure a trusted loopback OpenRig origin.".into());
        }
        Ok(Self::init(Some(base.trim_end_matches('/').to_owned())))
    }

    #[cfg(test)]
    pub(crate) fn standalone() -> Self {
        Self::init(None)
    }

    pub(crate) fn local_origin(&self) -> Result<&str, String> {
        self.base
            .as_deref()
            .ok_or_else(|| "Check the local OpenRig Core address.".into())
    }

    fn init(base: Option<String>) -> Self {
        Self {
            base,
            trace_index: Arc::default(),
            routes: Arc::default(),
            require_core: true,
            checked: BTreeMap::new(),
            lookup: BTreeMap::new(),
            view: View::default(),
            managed: BTreeSet::new(),
            local_managed: BTreeSet::new(),
            roles: RoleMap::new(),
            actions: BTreeMap::new(),
            prompt: None,
            detail: Detail::List,
            events: None,
            job: None,
            receipts: BTreeMap::new(),
            open: None,
            location: None,
            focus: None,
            workflow: None,
            trace_focus: None,
            last_read: Instant::now(),
            refresh: false,
        }
    }

    pub fn with_executors(mut self, routes: Vec<Executor>) -> Result<Self, String> {
        let mut keys = BTreeSet::new();
        for route in &routes {
            if [&route.host_id, &route.endpoint, &route.executor_host_id]
                .iter()
                .any(|v| v.is_empty() || v.trim() != **v || v.chars().any(char::is_control))
                || route.host_id == route.executor_host_id
                || !keys.insert((&route.host_id, &route.endpoint))
            {
                return Err("Invalid or ambiguous OpenRig seat route.".into());
            }
        }
        self.routes = routes.into();
        Ok(self)
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub(crate) fn role(&self, host: &str, session: &str) -> Option<&SessionRole> {
        self.roles.get(host)?.get(session)
    }

    /// A disconnected Core cannot release previously known seats for direct Harness sends.
    pub fn managed(&self) -> &BTreeSet<(String, String)> {
        &self.managed
    }

    /// A local connection may lose its identity if Core goes offline on reconnect.
    /// This list can deny a write, never authorize a route or bind a seat.
    pub fn was_managed_locally(&self, native: &str) -> bool {
        self.local_managed.contains(native)
    }

    /// Refresh on a new direct attach, even if Fleet is closed. Concurrent
    /// tabs on the same host share a single lookup. Idle frames do no work.
    pub fn watch_host(&mut self, id: &str, refresh: bool) {
        if !refresh && self.checked.contains_key(id) {
            return;
        }
        let Some(base) = self.base.clone() else {
            return;
        };
        if id.trim().is_empty() || self.lookup.contains_key(id) {
            return;
        }
        if self.lookup.len() >= 4 {
            // A cached answer is not sufficient to admit this new attachment.
            // Unseen hosts will be picked up as soon as another lookup finishes.
            if let Some(state) = self.checked.get_mut(id) {
                *state = InventoryState::Incomplete;
            }
            return;
        }
        let routes = self.routes.clone();
        let required = self
            .checked
            .get(id)
            .is_some_and(|v| *v != InventoryState::Standalone)
            || self.managed.iter().any(|(host, _)| host == id)
            || routes
                .iter()
                .any(|r| r.host_id == id || r.executor_host_id == id);
        let configured = self.require_core;
        let mut ids = BTreeSet::from([id.to_owned()]);
        ids.extend(
            routes
                .iter()
                .filter(|r| r.executor_host_id == id)
                .map(|r| r.host_id.clone()),
        );
        let (tx, rx) = mpsc::sync_channel(1);
        let selected = id.to_owned();
        self.lookup.insert(selected.clone(), rx);
        thread::spawn(move || {
            // An offline configured Core has not established that the session
            // is personal. Only the optional loopback discovery may be absent.
            let fleet = core::fetch_hud_fleet(&base, &ids);
            let required = required || (configured && fleet.is_none());
            let mut fleet = fleet.unwrap_or_default();
            if !routes.is_empty() {
                managed::resolve_executors(&mut fleet);
            }
            let state = inventory_state(&fleet, &ids, &selected, required);
            let mut page = Page {
                routes,
                ..Default::default()
            };
            page.identify(&fleet);
            let _ = tx.send((state, page));
        });
    }

    pub fn is_checking(&self, id: &str) -> bool {
        self.base.is_some()
            && !id.trim().is_empty()
            && (!self.checked.contains_key(id)
                || self.lookup.contains_key(id)
                || self.incomplete(id))
    }

    pub fn incomplete(&self, id: &str) -> bool {
        !self.lookup.contains_key(id) && self.checked.get(id) == Some(&InventoryState::Incomplete)
    }

    pub fn take_open(&mut self) -> Option<(String, String)> {
        self.open.take()
    }

    /// The requesting tab must still own Trace after the asynchronous check.
    /// Keep the entire seat for the independent Fleet inventory read.
    pub(crate) fn apply_location(&mut self, current: bool) -> bool {
        let Some(seat) = self.location.take() else {
            return false;
        };
        if !current || self.workflow.is_none() {
            return false;
        }
        self.show("Fleet");
        self.focus = Some(FleetFocus::Execution(seat));
        true
    }

    pub fn show(&mut self, section: &str) {
        self.show_for(section, None);
    }

    fn writing(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.write.is_some())
    }

    fn receipt_target(&self) -> ReceiptTarget {
        match &self.detail {
            Detail::Decisions(host, session) => {
                ReceiptTarget::Decision(host.clone(), session.clone())
            }
            _ => ReceiptTarget::Section(self.view.section.clone()),
        }
    }

    fn restore_receipt(&mut self) {
        if let Some(notice) = self.receipts.remove(&self.receipt_target()) {
            self.view.notice = notice;
        }
    }

    pub fn show_for(&mut self, section: &str, seat: Option<(String, String)>) {
        self.workflow = None;
        self.trace_focus = None;
        self.trace_index = Arc::default();
        self.focus = seat
            .filter(|_| section == "Fleet")
            .map(|(host, session)| FleetFocus::Chat(host, session));
        self.cancel();
        self.open = None;
        self.location = None;
        self.detail = Detail::List;
        self.actions.clear();
        // Cancel obsolete reads. A confirmed write must complete, even if
        // the operator navigates away before the first request leaves.
        if !self.writing() {
            self.job = None;
        }
        self.view = View {
            section: section.into(),
            ..Default::default()
        };
        self.refresh = false;
        if !panel::supported(section) {
            self.events = None;
            return;
        }
        let Some(base) = self.base.clone() else {
            self.view.notice = "Invalid OpenRig origin. Configure a trusted loopback Core.".into();
            return;
        };
        self.restore_receipt();
        self.events.get_or_insert_with(|| Subscription::new(base));
        if self.writing() {
            self.refresh = true;
            self.view.busy = true;
        } else {
            self.read(true);
        }
    }

    fn start(
        &mut self,
        busy: bool,
        write: bool,
        run: impl FnOnce(String, &AtomicBool) -> Reply + Send + 'static,
    ) {
        let Some(base) = self.base.clone() else {
            return;
        };
        if self.writing() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let active = Arc::new(AtomicBool::new(true));
        let flag = active.clone();
        let write = write.then(|| self.receipt_target());
        thread::spawn(move || {
            let reply = run(base, &flag);
            let _ = tx.send(reply);
        });
        self.job = Some(Job { rx, active, write });
        self.view.busy = busy;
    }

    fn read(&mut self, busy: bool) {
        self.refresh = false;
        if let Some(flow) = &self.workflow {
            self.read_trace(flow.entry.clone(), busy, false);
            return;
        }
        let section = self.view.section.clone();
        self.view.inspecting = matches!(self.detail, Detail::Work(_) | Detail::Preview(..));
        let detail = self.detail.clone();
        let routes = self.routes.clone();
        // Refresh trace shortcuts less often than the active view. A new
        // destination or explicit refresh always gets its own lookup.
        let index = if busy {
            Arc::default()
        } else {
            self.trace_index.clone()
        };
        self.start(busy, false, move |base, _| {
            Reply::Page(panel::load(&base, &section, &detail, routes, index))
        });
    }

    pub fn click(&mut self, id: &str) {
        if self.view.busy || self.prompt.is_some() || self.workflow.is_some() {
            return;
        }
        let Some(op) = self.actions.get(id).cloned() else {
            return;
        };
        let card = self
            .view
            .rows
            .iter()
            .find(|row| row.actions.iter().any(|a| a.id == id))
            .and_then(|row| row.decision.as_ref());
        self.view.notice.clear();
        match op {
            Operation::Open(seat) => {
                self.start(true, false, move |base, _| {
                    Reply::Open(seat.check(&base).map(|_| seat))
                });
                return;
            }
            Operation::Inspect(key) => self.detail = Detail::Work(key),
            Operation::Trace(entry) => {
                self.read_trace(entry, true, true);
                return;
            }
            Operation::OpenOwner(key, seat) => {
                self.start(true, false, move |base, _| {
                    Reply::Open(key.check(&base, &seat).map(|_| seat))
                });
                return;
            }
            Operation::Conversation(seat) => self.detail = Detail::Conversation(seat),
            Operation::Preview(host, entry) => self.detail = Detail::Preview(host, entry),
            Operation::Back => self.detail = Detail::List,
            Operation::Decision { .. } if card.is_some_and(|c| c.direct) => {
                self.submit(op, String::new(), Vec::new());
                return;
            }
            _ => {
                self.view.prompt = op.prompt();
                if let Some(prompt) = &mut self.view.prompt
                    && card.is_some()
                {
                    prompt.inline = Some(id.to_owned());
                }
                self.prompt = Some(op);
                return;
            }
        }
        self.actions.clear();
        self.view.rows.clear();
        self.read(true);
    }

    pub fn confirm(&mut self, id: &str, text: &str) {
        self.confirm_with_files(id, text, Vec::new());
    }

    pub fn confirm_with_files(
        &mut self,
        id: &str,
        text: &str,
        files: Vec<crate::harness::ReplyFile>,
    ) {
        if self.view.busy || !self.view.prompt.as_ref().is_some_and(|p| p.id == id) {
            return;
        }
        if !files.is_empty()
            && self
                .view
                .prompt
                .as_ref()
                .and_then(|p| p.attach.as_ref())
                .is_none()
        {
            self.view.notice = "This request cannot receive attachments.".into();
            return;
        }
        if text.len() > 65_536
            || text.contains('\0')
            || self
                .view
                .prompt
                .as_ref()
                .is_some_and(|p| p.required && text.trim().is_empty())
        {
            self.view.notice = "Check the required input and length.".into();
            return;
        }
        let Some(op) = self.prompt.take() else {
            return;
        };
        self.submit(op, text.to_owned(), files);
    }

    fn submit(&mut self, op: Operation, input: String, files: Vec<crate::harness::ReplyFile>) {
        self.view.prompt = None;
        self.actions.clear();
        // Keep the now-disabled row in place while Core verifies the revision.
        if !matches!(op, Operation::Decision { .. }) {
            self.view.rows.clear();
        }
        self.view.notice.clear();
        let routes = self.routes.clone();
        self.start(true, true, move |base, valid| {
            Reply::Write(op.execute(&base, &input, &files, valid, &routes))
        });
    }

    pub fn cancel(&mut self) {
        self.prompt = None;
        self.view.prompt = None;
    }

    fn replace(&mut self, mut page: Page) -> bool {
        self.trace_index = page.trace_index;
        let count = self.managed.len() + self.local_managed.len();
        self.managed.append(&mut page.managed);
        self.local_managed.append(&mut page.local_managed);
        let mut changed = count != self.managed.len() + self.local_managed.len();
        if let Some(roles) = page.roles {
            changed |= roles != self.roles;
            self.roles = roles;
        }
        if self
            .prompt
            .as_ref()
            .is_some_and(|p| !page.actions.values().any(|next| next == p))
        {
            self.cancel();
            changed = true;
            self.view.notice = "Offer changed. Review the current selection.".into();
        }
        if let Some(focus) = &self.focus {
            // Never pick the first seat when aliases map to the same executor.
            let mut matches = page.rows.iter_mut().filter(|r| {
                r.actions.iter().any(|a| {
                    let Some(Operation::Open(seat)) = page.actions.get(&a.id) else {
                        return false;
                    };
                    match focus {
                        FleetFocus::Chat(identity, native) => {
                            &seat.native == native
                                && executor(&self.routes, &seat.host, seat.endpoint.as_deref())
                                    == Some(identity)
                        }
                        FleetFocus::Execution(expected) => seat == expected.as_ref(),
                    }
                })
            });
            if let Some(row) = matches.next()
                && matches.next().is_none()
            {
                row.focused = true;
            } else if matches!(focus, FleetFocus::Execution(_)) {
                self.focus = None;
                self.view.notice = "Execution changed or unavailable. Return to Trace.".into();
                changed = true;
            }
        }
        if let Some(entry) = &self.trace_focus {
            for row in &mut page.rows {
                row.focused = row.actions.iter().any(|button| {
                    matches!(page.actions.get(&button.id), Some(Operation::Trace(key)) if entry.matches_return(key))
                });
            }
        }
        // Preserve opaque handles and focus if a read returns the same set of offered actions.
        let mut actions = BTreeMap::new();
        for button in page.rows.iter_mut().flat_map(|row| row.actions.iter_mut()) {
            if let Some(value) = page.actions.remove(&button.id) {
                if let Some(key) = self
                    .actions
                    .iter()
                    .find_map(|(k, v)| (v == &value).then(|| k.clone()))
                {
                    self.actions.remove(&key);
                    button.id = key;
                }
                actions.insert(button.id.clone(), value);
            }
        }
        self.actions = actions;
        self.last_read = Instant::now();
        if self.view.rows == page.rows {
            return changed;
        }
        self.view.rows = page.rows;
        true
    }

    pub fn poll(&mut self) -> bool {
        let count = self.managed.len() + self.local_managed.len();
        let pending = self.lookup.len();
        self.lookup.retain(|id, rx| match rx.try_recv() {
            Ok((state, page)) => {
                self.checked.insert(id.clone(), state);
                let mut roles = page.roles.unwrap_or_default();
                // A targeted HUD response must not overwrite a newer Fleet snapshot
                // or publish projected labels belonging to another executor.
                if let Some(own) = roles.remove(id) {
                    self.roles.entry(id.clone()).or_insert(own);
                }
                self.managed.extend(page.managed);
                self.local_managed.extend(page.local_managed);
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.checked.insert(id.clone(), InventoryState::Incomplete);
                false
            }
        });
        let mut changed =
            count != self.managed.len() + self.local_managed.len() || pending != self.lookup.len();
        if let Some(job) = &self.job {
            let reply = match job.rx.try_recv() {
                Ok(reply) => reply,
                Err(mpsc::TryRecvError::Empty) => return changed,
                Err(mpsc::TryRecvError::Disconnected) if job.write.is_some() => {
                    Reply::Write(Err("No receipt from Core".into()))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.view.busy = false;
                    self.view.notice = "Core read failed.".into();
                    self.job = None;
                    self.workflow = None;
                    self.view.workflow_scope = None;
                    self.replace(Page::default());
                    return true;
                }
            };
            let write = job.write.clone();
            changed |= self.view.busy;
            self.view.busy = false;
            self.job = None;
            match reply {
                Reply::Page(page) => changed |= self.replace(page),
                Reply::Trace(result) => {
                    self.receive_trace(result);
                    changed = true;
                }
                Reply::Locate(Ok(seat)) => {
                    self.location = Some(Box::new(seat));
                    return true;
                }
                Reply::Open(Ok(seat)) => {
                    if let Some(identity) =
                        executor(&self.routes, &seat.host, seat.endpoint.as_deref())
                    {
                        self.open = Some((identity.to_owned(), seat.native));
                    } else {
                        self.view.notice = "No trusted executor profile for this seat.".into();
                    }
                }
                Reply::Open(Err(err)) | Reply::Locate(Err(err)) => {
                    self.view.notice = err;
                    self.refresh = true;
                }
                Reply::Write(result) => {
                    let notice = result.map(|value| panel::safe(&value)).unwrap_or_else(|e| {
                        format!(
                            "{} · Check the refreshed state before trying again.",
                            panel::safe(&e)
                        )
                    });
                    if let Some(target) = write
                        && target != self.receipt_target()
                    {
                        self.receipts.insert(target, notice);
                    } else {
                        self.view.notice = notice;
                    }
                    self.refresh = self.events.is_some();
                    changed = true;
                }
            }
        }
        if let Some(events) = &self.events {
            let elapsed = self.last_read.elapsed();
            let interval = match (&self.detail, self.view.section.as_str()) {
                _ if self.workflow.is_some() => 10,
                (Detail::Conversation(_), _) => 2,
                (Detail::Decisions(..), _) => 10,
                (Detail::List, "Inbox" | "Needs" | "Fleet" | "Chat") => 10,
                _ => 60,
            };
            if self.refresh
                || elapsed >= Duration::from_secs(interval)
                || (elapsed >= Duration::from_secs(2) && events.dirty.swap(false, Ordering::AcqRel))
            {
                self.read(self.refresh);
            }
        }
        changed
    }
}
