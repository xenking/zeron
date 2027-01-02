use crate::{
    harness::{Command, Harness, Profile},
    profile::{self, Draft, Host, Store},
    rig::Rig,
    voice::Recording,
    workspace::Workspace,
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use zgx_desktop::WindowContext;
use zgx_script::{ScriptHost, Value as Lua};

mod ade;
mod btw;
mod catalog;
mod chat_image;
mod citations;
mod diagnostics;
mod display;
mod feedback;
mod folders;
mod history_file;
mod layout;
mod machine_state;
mod machines;
mod media;
mod recovery;
mod rig_feedback;
mod rig_files;
mod rig_mail;
mod rig_press;
mod search;
mod shared_tabs;
mod tracing;
mod voice;
pub(crate) mod voice_editor;
use search::Search;

// Stable across drafts, sessions and catalog reordering. Keep account names
// and API methods out of persisted UI preferences.
pub(crate) fn model_preference_keys(scope: &str, routes: &mut [Value]) {
    use sha2::{Digest, Sha256};
    for r in routes {
        let key = (
            scope,
            &r["provider"],
            &r["api_method"],
            &r["account"],
            &r["model"],
        );
        let bytes = serde_json::to_vec(&key).expect("route identity");
        r["preference_key"] = json!(format!("{:x}", Sha256::digest(bytes)));
    }
}

struct Tab {
    sharing: shared_tabs::Local,
    activity: diagnostics::Activity,
    feedback: Option<voice::Field>,
    voice_attempt: Option<voice::Attempt>,
    replies: feedback::Files,
    pane: String,
    recovery: Option<recovery::Recovery>,
    trace: tracing::Pane,
    ade: ade::Agent,
    reveal_memory: bool,
    host: Host,
    target: Option<String>,
    managed: bool,
    // In-memory navigation only. Never use the origin to grant access.
    return_to: Option<u64>,
    pending: bool,
    harness: Harness,
    draft: Draft,
    edited: Option<Instant>,
    dirty_since: Option<Instant>,
    sending: Option<String>,
    sending_context: bool,
    removed: Option<(usize, PathBuf, usize)>,
    workspace: Workspace,
    folders: folders::Folders,
    bound: Option<(u64, String, String, bool)>,
    id: u64,
}
impl Tab {
    fn personal_scope(&self) -> Option<String> {
        let v = &self.harness.view;
        (!self.managed
            && !v.read_only
            && v.online
            && v.host_id.is_some()
            && self.host.self_host_id == v.host_id
            && !matches!(self.host.profile, Profile::Private { .. }))
        .then(|| self.host.session_scope())
    }
    fn key(&self) -> String {
        match &self.target {
            Some(id) => format!("{}:{id}", self.host.session_scope()),
            None => format!("draft:{}:{}", self.host.key(), self.pane),
        }
    }
    fn token(&self) -> String {
        format!("{}-{}", self.id, self.harness.view.generation)
    }
    fn check_direct_route(&self, rig: &Rig, id: &str) -> Result<(), String> {
        if self.host.profile.is_local()
            && (profile::reserved_local_id(&jcode_sdk::user_jcode_home(), &self.host.profile, id)
                || (self.harness.view.host_id.is_none() && rig.was_managed_locally(id)))
        {
            return Err("This session needs a verified connection through OpenRig Fleet.".into());
        }
        Ok(())
    }
    fn save_answers(&self, force: bool) -> Result<(), String> {
        for decision in &self.harness.view.decisions {
            if let Some(draft) = &decision.draft {
                draft.flush(force)?;
            }
        }
        Ok(())
    }
    fn draft_save_due(&mut self, now: Instant) -> bool {
        // An edit can move the idle deadline, but not the next checkpoint.
        // A future timestamp is the retry delay after a failed write.
        let Some(last) = self.edited.filter(|at| *at <= now) else {
            self.dirty_since = None;
            return false;
        };
        let first = *self.dirty_since.get_or_insert(last);
        now.duration_since(last) >= Duration::from_millis(180)
            || now.duration_since(first) >= Duration::from_millis(500)
    }
    fn save(&mut self, store: &Store) -> Result<(), String> {
        let answers = self.save_answers(true);
        if self.edited.is_some() {
            self.dirty_since = None;
            store
                .save(&self.key(), &mut self.draft)
                .map_err(|e| format!("Draft not saved. {e}"))?;
            self.edited = None;
        }
        answers
    }
    fn end_connection(&mut self) {
        self.feedback = None;
        self.voice_attempt = None;
        self.revoke_agent();
        self.trace.detach();
        self.reveal_memory = false;
        // Only the old worker could acknowledge this write. Keep the durable
        // uncertain flag, text and attachments until the user checks history.
        self.sending = None;
        self.bound = None;
        self.workspace.clear();
        self.folders = folders::Folders::default();
    }
    fn connect(&mut self) {
        self.connect_with_start(false);
    }
    fn connect_with_start(&mut self, start: bool) {
        self.sharing.idle_since = None;
        self.activity.connecting();
        self.recovery = None;
        self.end_connection();
        self.pending = self.target.is_some();
        self.harness.restore_draft_route(&self.draft.route);
        if start {
            self.harness
                .start_jcode(self.host.profile.clone(), self.host.self_host_id.clone());
        } else if self.host.self_host_id.is_some() || self.managed {
            self.harness.connect_bound(
                self.host.profile.clone(),
                self.host.self_host_id.clone(),
                self.managed,
            );
        } else {
            self.harness.connect(self.host.profile.clone());
        }
    }
    fn attach(&mut self, read_only: bool) -> Result<(), String> {
        self.pending = false;
        let Some(id) = self.target.as_deref() else {
            return Ok(());
        };
        if let Some(expected) = &self.host.self_host_id {
            self.harness.open_bound(id, expected, read_only)
        } else {
            self.harness.open(id, read_only)
        }
    }
    fn sync(&mut self, store: &Store, rig: &Rig) -> Result<(), String> {
        let view = &self.harness.view;
        if !view.online {
            self.end_connection();
            return Ok(());
        }
        if let Some(expected) = &self.host.self_host_id {
            if view.host_id.as_ref() != Some(expected) {
                self.harness.disconnect();
                self.end_connection();
                return Err("Host identity changed. Check the selected profile.".into());
            }
        }
        if self.host.self_host_id.is_none() && view.host_id.is_some() {
            // A session restored from a legacy peer has no trusted identity.
            // Do not attach its private draft to a newly identified daemon.
            if let Some(id) = &self.target {
                if self.draft.base.is_some() || self.edited.is_some() {
                    self.harness.disconnect();
                    self.end_connection();
                    return Err(
                        "Host identity changed. Reopen the session on the selected machine.".into(),
                    );
                }
                let scope =
                    crate::harness::session_scope(&self.host.key(), view.host_id.as_deref());
                self.draft = store
                    .load(&format!("{scope}:{id}"))
                    .map_err(|_| "Cannot read the private draft. Check its permissions.")?;
            } else {
                self.protect_unbound_compose();
            }
            self.host.self_host_id = self.harness.view.host_id.clone();
        }
        let view = &self.harness.view;
        if !self.managed
            && self.bound.is_none()
            && let Some(id) = self.target.as_deref().or(view.session_id.as_deref())
            && let Err(error) = self.check_direct_route(rig, id)
        {
            self.harness.disconnect();
            self.end_connection();
            return Err(error);
        }
        if self.pending {
            // Do not briefly grant local ownership before the HUD answers.
            // Missing nodes on a known Core permit history only, until reconnect.
            if !self.managed
                && let Some((host, id)) = view.host_id.as_ref().zip(self.target.as_ref())
            {
                if rig.managed().contains(&(host.clone(), id.clone())) {
                    self.managed = true;
                } else if rig.incomplete(host) {
                    self.attach(true)?;
                    return Err("OpenRig inventory incomplete. Reconnect to edit.".into());
                } else if rig.is_checking(host) {
                    return Ok(());
                }
            }
            return self.attach(self.managed);
        }
        if self.target == view.session_id {
            self.sharing.parked = None;
        }
        if !view.read_only && (self.target.is_none() || view.session_id.is_some()) {
            let route = self.harness.draft_route();
            if self.draft.route != route {
                self.draft.route = route;
                self.edited = Some(Instant::now());
            }
        }
        if let Some(id) = &view.session_id {
            self.harness.full_history = !view.clean;
            if self.target.is_none() {
                let old = self.key();
                self.target = Some(id.clone());
                self.edited = Some(Instant::now());
                let mut cleared = Draft {
                    base: self.draft.base.take(),
                    ..Draft::default()
                };
                store
                    .save(&self.key(), &mut self.draft)
                    .map_err(|_| "Cannot move draft to new session")?;
                store
                    .save(&old, &mut cleared)
                    .map_err(|_| "Cannot clear new chat draft")?;
            }
            if !self.managed
                && view
                    .host_id
                    .as_ref()
                    .is_some_and(|host| rig.managed().contains(&(host.clone(), id.clone())))
            {
                self.managed = true;
                self.workspace.clear();
                self.folders = folders::Folders::default();
                self.bound = None;
                self.revoke_agent();
                return self.attach(true);
            }
            // A sibling tab's fresh ownership lookup must not tear down
            // this pane's editor or PTY while its verified binding is unchanged.
            // Commands remain gated until the lookup finishes.
            let blocked = view.read_only
                || self.managed
                || view.host_id.as_deref().is_some_and(|h| {
                    rig.incomplete(h)
                        || (rig.is_checking(h) && self.bound.as_ref().is_none_or(|b| b.3))
                });
            let cwd = view.working_dir.clone().unwrap_or_default();
            let binding = (view.generation, id.clone(), cwd.clone(), blocked);
            if self.bound.as_ref() != Some(&binding) {
                self.folders = folders::Folders::default();
                self.workspace.bind(
                    &self.host.name,
                    id,
                    &cwd,
                    self.host.profile.is_local() && !blocked,
                    if blocked { None } else { self.harness.client() },
                    &view.capabilities,
                );
                self.bound = Some(binding);
            }
        }
        if self.sending.is_some() && view.delivery == "Rejected" {
            self.draft.uncertain = false;
            self.sending = None;
            self.edited = Some(Instant::now());
        }
        if self.sending.is_some()
            && matches!(
                view.delivery.as_str(),
                "Accepted" | "Queued" | "Delivered" | "Removed" | "Idle" | "Stopped"
            )
        {
            if self.sending_context && view.delivery != "Removed" {
                self.draft.context_folders.accepted();
            }
            if self.sending.take().as_deref() == Some(&self.draft.text) {
                self.draft.text.clear();
                self.draft.caret = None;
                self.draft.pastes.clear();
                let finished = std::mem::take(&mut self.draft.files);
                self.draft.skill = None;
                self.draft.pins.clear();
                self.draft.uncertain = false;
                self.edited = Some(Instant::now());
                self.save(store)?;
                for file in finished {
                    store.discard(&file);
                }
            }
            self.draft.uncertain = false;
            self.edited = Some(Instant::now());
        }
        Ok(())
    }
}

type Parents<'a> = std::collections::HashMap<&'a str, &'a str>;
type RouteParents<'a> = std::collections::HashMap<(String, Option<String>), Parents<'a>>;

pub(crate) struct Desktop {
    diagnostics: crate::diagnostics::Diagnostics,
    diagnostics_pending: bool,
    frame: RefCell<display::Frame>,
    store: Store,
    control: ade::Control,
    layout: layout::Layout,
    choices: layout::Choices,
    host_focus: std::collections::HashMap<String, String>,
    visible: Vec<String>,
    image_host: Option<ScriptHost>,
    image_names: std::collections::HashSet<String>,
    search: Search,
    collections: catalog::Catalog,
    hosts: Vec<Host>,
    machines: profile::Machines,
    restore_request: Option<machine_state::Request>,
    shared: shared_tabs::Shared,
    imported_rows: Vec<Vec<(String, f32)>>,
    machine_note: Option<(String, String)>,
    tabs: Vec<Tab>,
    active: usize,
    next: u64,
    rig: Rig,
    studio: String,
    rig_mail: rig_mail::Mail,
    rig_files: rig_files::Files,
    rig_press: rig_press::Press,
    rig_place: String,
    rig_origin: Option<String>,
    recording: Option<Recording>,
    role_voice: Option<voice::RoleClip>,
    notice: String,
    dirty: bool,
    jump: u64,
}

impl Desktop {
    pub(crate) fn new(store: Store) -> Result<Self, String> {
        let settings = store.settings().map_err(
            |_| "Check the format and permissions of Zeron Jcode profiles.json and machines.json",
        )?;
        let rig = (match settings.core {
            Some(base) => Rig::new(&base)?,
            None => Rig::default(),
        })
        .with_executors(settings.seat_routes)?;
        let mut app = Self {
            diagnostics: crate::diagnostics::Diagnostics::disabled(),
            diagnostics_pending: false,
            frame: RefCell::default(),
            store,
            control: Default::default(),
            layout: Default::default(),
            choices: Default::default(),
            host_focus: Default::default(),
            visible: vec![],
            image_host: None,
            image_names: Default::default(),
            search: Search::default(),
            collections: Default::default(),
            hosts: settings.hosts,
            machines: settings.machines,
            restore_request: None,
            shared: Default::default(),
            imported_rows: Vec::new(),
            machine_note: None,
            tabs: vec![],
            active: 0,
            next: 0,
            rig,
            rig_origin: None,
            studio: rig_press::local_studio(settings.studio.as_deref())?,
            rig_mail: Default::default(),
            rig_files: Default::default(),
            rig_press: Default::default(),
            rig_place: String::new(),
            recording: None,
            role_voice: None,
            notice: String::new(),
            dirty: true,
            jump: 0,
        };
        app.restore_layout()?;
        Ok(app)
    }
    // Only the focused tab initiates a connection. The worker reuses a running
    // API or starts one under the same lock as the manual Start action.
    fn connect_on_launch(&mut self) {
        let tab = &mut self.tabs[self.active];
        if !tab.managed
            && !tab.harness.view.read_only
            && tab.harness.view.status.is_empty()
            && tab.host.profile.is_default_mac_route()
        {
            tab.connect_with_start(true);
        }
    }
    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    fn focus(&mut self, idx: usize) {
        if idx != self.active {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                tab.ade.pause();
                tab.workspace.cancel_reveal();
                tab.trace.blur(
                    &tab.harness.view.trace,
                    self.rig.workflow().map(|w| &w.journal),
                );
            }
            // Leaving and returning to this tab must also cancel a pending seat jump.
            self.rig_origin = None;
            for tab in &mut self.tabs {
                tab.reveal_memory = false;
            }
        }
        self.recording = None;
        self.role_voice = None;
        self.active = idx;
        self.tabs[idx].sharing.idle_since = None;
        let selected = &self.tabs[idx];
        self.host_focus
            .insert(selected.host.key(), selected.pane.clone());
        self.search.clear();
        self.rig.cancel();
        self.dirty = true;
    }
    fn select(
        &mut self,
        mut host: Host,
        target: Option<String>,
        managed: bool,
        connect: bool,
    ) -> Result<(), String> {
        let from = self
            .tabs
            .get(self.active)
            .filter(|_| managed)
            .and_then(|t| {
                if t.managed {
                    self.navigation_owner(t)
                        .filter(|source| source.host.self_host_id == host.self_host_id)
                } else {
                    t.harness.view.online.then_some(t)
                }
            })
            .map(|t| t.id);
        let key = host.key();
        // A fresh tab from the default profile must inherit the same bound
        // destination as its siblings, even if the alias was reconfigured.
        if let Some(pinned) = self
            .tabs
            .iter()
            .filter(|t| t.host.key() == key)
            .find_map(|t| t.host.self_host_id.as_ref())
        {
            if host
                .self_host_id
                .as_ref()
                .is_some_and(|next| next != pinned)
            {
                return Err("Host identity changed. Check the selected profile.".into());
            }
            host.self_host_id = Some(pinned.clone());
        }
        if target.is_some()
            && let Some(index) = self
                .tabs
                .iter()
                .position(|t| t.host.session_scope() == host.session_scope() && t.target == target)
        {
            // A search hit can point back to this very editor. Only an unchanged
            // personal attachment may keep its in-progress dictation.
            let current = &self.tabs[index];
            if self.recording.is_some()
                && index == self.active
                && !managed
                && !current.managed
                && current.harness.view.online
                && !current.harness.view.read_only
                && current.harness.view.session_id == target
            {
                self.search.clear();
                return Ok(());
            }
            self.focus(index);
            let tab = &mut self.tabs[index];
            if managed {
                if let Some(id) = from.filter(|id| *id != tab.id) {
                    tab.return_to = Some(id);
                }
                tab.host.self_host_id = host.self_host_id;
                if !tab.managed {
                    tab.managed = true;
                    tab.workspace.clear();
                    tab.folders = folders::Folders::default();
                    tab.bound = None;
                    if tab.harness.view.online {
                        tab.revoke_agent();
                        return tab.attach(true);
                    }
                }
            }
            if connect && !tab.harness.view.online && tab.harness.view.status != "Connecting" {
                self.connect_session(index)
            }
            return Ok(());
        }
        // Seed only newly created personal drafts, never a restored pane,
        // shared draft or an existing session. Bind before starting its worker.
        let choice =
            if target.is_none() && !managed && !matches!(host.profile, Profile::Private { .. }) {
                let scope = host.session_scope();
                let mut choice = self.choices.get(&scope).cloned().unwrap_or_default();
                if let Some(source) = self
                    .tabs
                    .get(self.active)
                    .filter(|t| t.personal_scope().as_ref() == Some(&scope))
                {
                    choice
                        .route
                        .get_or_insert_with(|| source.harness.view.new_chat_route());
                    choice.pins.get_or_insert_with(|| {
                        if source.target.is_none() {
                            source.draft.pins.clone()
                        } else {
                            source.harness.view.skill_context.pinned.clone()
                        }
                    });
                }
                Some(choice)
            } else {
                None
            };
        self.insert(
            host,
            target,
            managed,
            false,
            uuid::Uuid::new_v4().to_string(),
        )?;
        if let Some(choice) = choice {
            let tab = &mut self.tabs[self.active];
            tab.draft.route = choice.route.unwrap_or_default();
            tab.draft.pins = choice.pins.unwrap_or_default();
            if !tab.draft.pins.is_empty() || tab.draft.route != Default::default() {
                tab.edited = Some(Instant::now());
            }
        }
        if connect {
            self.connect_session(self.active);
        }
        self.tabs[self.active].return_to = from;
        Ok(())
    }
    fn insert(
        &mut self,
        host: Host,
        target: Option<String>,
        managed: bool,
        connect: bool,
        pane: String,
    ) -> Result<(), String> {
        self.push_tab(host, target, managed, connect, pane)?;
        self.focus(self.tabs.len() - 1);
        Ok(())
    }
    fn push_tab(
        &mut self,
        host: Host,
        target: Option<String>,
        managed: bool,
        connect: bool,
        pane: String,
    ) -> Result<(), String> {
        let key = host.key();
        self.next += 1;
        let mut tab = Tab {
            sharing: Default::default(),
            activity: Default::default(),
            feedback: None,
            voice_attempt: None,
            replies: feedback::Files::default(),
            pane,
            recovery: None,
            trace: Default::default(),
            ade: Default::default(),
            reveal_memory: false,
            host,
            target,
            managed,
            return_to: None,
            pending: false,
            harness: Harness::with_queue_markers(self.store.directory(), key),
            workspace: Workspace::default(),
            folders: folders::Folders::default(),
            draft: Draft::default(),
            edited: None,
            dirty_since: None,
            sending: None,
            sending_context: false,
            removed: None,
            bound: None,
            id: self.next,
        };
        tab.draft = self.store.reopen_draft(&tab.key(), &mut self.notice);
        self.tabs.push(tab);
        if connect {
            self.connect_session(self.tabs.len() - 1);
        }
        Ok(())
    }
    fn seat(&mut self, identity: String, id: String) -> Result<(), String> {
        let matches = self
            .hosts
            .iter()
            .filter(|host| {
                host.self_host_id.as_ref() == Some(&identity)
                    || self.tabs.iter().any(|t| {
                        t.host.key() == host.key()
                            && t.harness.view.online
                            && t.harness.view.host_id.as_ref() == Some(&identity)
                    })
            })
            .collect::<Vec<_>>();
        let [host] = matches.as_slice() else {
            return Err(
                "Connect exactly one matching Jcode host or configure its self_host_id.".into(),
            );
        };
        let mut host = (*host).clone();
        if host.profile.is_local() {
            if let Some(profile) = profile::seat_route(&jcode_sdk::user_jcode_home(), &id)
                .map_err(|_| "Private seat registration is invalid")?
            {
                host.profile = profile;
            }
        }
        host.self_host_id = Some(identity);
        self.select(host, Some(id), true, true)?;
        self.jump += 1;
        self.rig.show("");
        Ok(())
    }
    fn poll(&mut self) -> bool {
        let mut dirty = std::mem::take(&mut self.dirty);
        if self.diagnostics_pending && !self.diagnostics.busy() {
            self.diagnostics_pending = false;
            dirty = true;
        }
        dirty |= self.poll_places();
        let rig_changed = self.rig.poll();
        dirty |= rig_changed;
        if dirty {
            self.prune_rig_files();
        }
        if rig_changed {
            let current = self.rig_origin.as_deref() == Some(&self.tab().token())
                && self.active_flow().is_some();
            if self.rig.apply_location(current) {
                self.rig_origin = None;
                self.tabs[self.active].trace.viewing_flow = false;
            }
            self.bind_flow();
        }
        if let Some((identity, id)) = self.rig.take_open() {
            if self.rig_origin.take().as_deref() == Some(self.tab().token().as_str()) {
                let source = self.active_flow().map(|_| self.tab().id);
                match self.seat(identity, id) {
                    Err(error) => self.notice = error,
                    Ok(()) => {
                        if let Some(source) = source {
                            if let Some(origin) = self.tabs.iter_mut().find(|t| t.id == source) {
                                origin.trace.viewing_flow = false;
                            }
                            if source != self.tab().id {
                                self.tabs[self.active].trace.return_flow = Some(source);
                            }
                        }
                    }
                }
            }
            dirty = true;
        }
        let mut switched = Vec::new();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let was_online = tab.harness.view.online;
            let route_at = tab.harness.view.chosen_route.as_ref().map(|r| r.0);
            let pin_at = tab.harness.view.chosen_pins.as_ref().map(|p| p.0);
            let changed = tab.poll_connection();
            if (changed || rig_changed)
                && let Some(id) = &tab.harness.view.host_id
            {
                let refresh = !was_online
                    && tab.harness.view.online
                    && ((tab.pending && !tab.managed) || self.rig.incomplete(id));
                self.rig.watch_host(id, refresh);
                if self.rig.incomplete(id) {
                    tab.revoke_agent();
                }
            }
            if changed || rig_changed {
                if let Err(error) = tab.sync(&self.store, &self.rig) {
                    self.notice = error;
                }
                let view = &tab.harness.view;
                if let Some((stamp, choice)) = &view.chosen_route
                    && Some(*stamp) != route_at
                    && let Some(scope) = tab.personal_scope()
                {
                    self.choices.entry(scope).or_default().route = Some(choice.clone());
                }
                if let Some((stamp, pins)) = &view.chosen_pins
                    && Some(*stamp) != pin_at
                    && let Some(scope) = tab.personal_scope()
                {
                    self.choices.entry(scope).or_default().pins = Some(pins.clone());
                }
                if i == self.active
                    && self.role_voice.is_none()
                    && (!tab.harness.view.online || tab.managed || tab.harness.view.read_only)
                {
                    self.recording = None;
                }
                dirty = true;
            }
            let switching = tab.workspace.view.switching;
            let workspace_changed = tab.workspace.poll();
            if switching && !tab.workspace.view.switching {
                switched.push((tab.id, tab.workspace.view.cwd.clone()));
            }
            dirty |= workspace_changed;
            if changed || rig_changed || workspace_changed {
                tab.prune_replies();
                tab.observe(&self.diagnostics, &self.rig);
            }
            dirty |= tab.poll_folders(i == self.active || self.visible.contains(&tab.pane));
            if let Err(error) = tab.save_answers(false) {
                dirty |= self.notice != error;
                self.notice = error;
            }
            if tab.draft_save_due(Instant::now()) {
                self.shared.edited(tab);
                if let Err(error) = tab.save(&self.store) {
                    self.diagnostics.event("draft", "failed", None, 1);
                    dirty |= self.notice != error;
                    self.notice = error;
                    // Keep unsaved edits, but avoid a tight loop on a conflict
                    // or full disk. A new keystroke resets the normal debounce.
                    tab.edited = Some(Instant::now() + Duration::from_secs(5));
                }
            }
        }
        for (source, path) in switched {
            for tab in self.tabs.iter_mut().filter(|t| t.using_checkout(&path)) {
                tab.refresh_checkout(source);
            }
        }
        let tab = &self.tabs[self.active];
        let session = &tab.harness.view;
        let owner = if tab.managed && session.online && session.session_id == tab.target {
            session
                .host_id
                .clone()
                .zip(session.session_id.clone())
                .map(|(host, native)| (tab.token(), host, native))
        } else {
            None
        };
        dirty |= self.rig.follow_decisions(owner);
        if !self.image_names.is_empty()
            && let Some(host) = &self.image_host
        {
            let tab = &self.tabs[self.active];
            let workspace = chat_image::allowed(tab);
            let owner = format!("{}-", tab.token());
            self.image_names.retain(|name| {
                if !tab.managed
                    && name.strip_prefix(&owner).is_some_and(|key| {
                        (tab.harness.view.online && (workspace || !key.starts_with("md:")))
                            || media::has_attachment(&tab.draft, key)
                    })
                {
                    return true;
                }
                host.image(name, None);
                false
            });
        }
        dirty |= self.poll_control();
        dirty |= self.poll_voice();
        dirty |= self.poll_restore();
        dirty |= self.poll_shared(dirty);
        dirty |= self.poll_parked(Instant::now());
        if dirty && let Err(e) = self.save_layout() {
            self.notice = e;
        }
        dirty |= self.poll_collections();
        dirty | self.search.poll(&self.tabs)
    }
    // Walk only server-reported ancestry on this route, including missing catalogue parents.
    fn root(&self, tab: &Tab) -> Option<String> {
        self.root_for(tab, &tab.host.session_scope(), &mut RouteParents::new())
    }

    fn root_for<'a>(
        &'a self,
        tab: &Tab,
        scope: &str,
        routes: &mut RouteParents<'a>,
    ) -> Option<String> {
        let id = tab.target.as_deref()?;
        if tab.managed || !tab.harness.view.online {
            return Some(id.into());
        }
        let parents = routes
            .entry((scope.to_owned(), tab.harness.view.host_id.clone()))
            .or_insert_with(|| {
                let mut parents = std::collections::HashMap::new();
                for t in &self.tabs {
                    let v = &t.harness.view;
                    if t.managed
                        || !v.online
                        || v.host_id != tab.harness.view.host_id
                        || t.host.session_scope() != scope
                    {
                        continue;
                    }
                    for topic in &v.topics {
                        parents.insert(topic.session_id.as_str(), topic.parent_session_id.as_str());
                    }
                    for s in &v.catalog {
                        if let Some(p) = s.parent_id.as_deref() {
                            parents.insert(s.id.as_str(), p);
                        }
                    }
                    for w in &v.workers {
                        if let Some(p) = w.parent_session_id.as_deref() {
                            parents.insert(w.session_id.as_str(), p);
                        }
                    }
                }
                parents
            });
        let mut seen = std::collections::HashSet::new();
        let mut current = id;
        while let Some(&parent) = parents.get(current) {
            if parent.is_empty() || !seen.insert(current) {
                return Some(id.into());
            }
            current = parent;
        }
        Some(current.into())
    }
    // A root can display a child's card, but never adopts its connection.
    // Compare both the route and the live host identity, never a worker label.
    fn decision_visible(&self, source: &Tab) -> bool {
        self.decision_visible_from(self.tab(), source)
    }
    fn decision_visible_from(&self, tab: &Tab, source: &Tab) -> bool {
        let a = &tab.harness.view;
        let b = &source.harness.view;
        if tab.managed
            || source.managed
            || !a.online
            || !b.online
            || a.read_only
            || b.read_only
            || tab.host.key() != source.host.key()
            || a.host_id != b.host_id
            || a.session_id.is_none()
            || b.session_id.is_none()
            || a.session_id != tab.target
            || b.session_id != source.target
        {
            return false;
        }
        tab.id == source.id || self.root(source) == a.session_id
    }

    fn decision_action(&mut self, arg: &Value) -> Result<(), String> {
        self.decision_with_image(arg, None)
    }
    fn decision_with_image(
        &mut self,
        arg: &Value,
        image: Option<&zgx::image::ImageData>,
    ) -> Result<(), String> {
        if arg["kind"] != "ask_draft"
            && self
                .tab()
                .feedback
                .as_ref()
                .is_some_and(|f| f.blocks_decision(arg))
        {
            return Err("Finish or discard dictation for this answer first.".into());
        }
        let index = self
            .tabs
            .iter()
            .position(|source| {
                arg["source"].as_str() == Some(source.token().as_str())
                    && self.decision_visible(source)
            })
            .ok_or("The original decision connection is no longer available")?;
        let source = &mut self.tabs[index];
        let view = &source.harness.view;
        if arg["kind"] == "ask_draft" {
            // A final input callback can race a withdrawal. It has no network authority.
            if let Some(d) = view.decisions.iter().find(|d| {
                !d.blocked
                    && d.kind == "question"
                    && arg["stamp"] == d.stamp
                    && Some(&d.owner) == view.session_id.as_ref()
            }) && let Some(draft) = &d.draft
            {
                draft.edit(d, arg["key"].as_str().unwrap_or_default(), &arg["value"])?;
            }
            return Ok(());
        }
        if let Some(id) = &view.session_id {
            source.check_direct_route(&self.rig, id)?;
        }
        if view
            .host_id
            .as_deref()
            .is_some_and(|host| self.rig.is_checking(host))
        {
            return Err("Checking managed session ownership. Try again shortly.".into());
        }
        let live = |stamp: &str| {
            view.decisions.iter().any(|d| {
                d.stamp == stamp && !d.blocked && Some(&d.owner) == view.session_id.as_ref()
            })
        };
        let cmd = if arg["kind"] == "answer_image" {
            let stamp = arg["stamp"]
                .as_str()
                .filter(|v| live(v))
                .ok_or("Question changed")?;
            let question = arg["question"].as_u64().ok_or("Select a question")? as usize;
            let label = arg["label"].as_str().map(str::to_owned);
            if arg["inline"] == true {
                let modern = view
                    .capabilities
                    .iter()
                    .any(|c| c == jcode_sdk::api::REPLY_ATTACHMENTS_CAPABILITY);
                if !modern && !view.capabilities.iter().any(|c| c == "ask_response_images") {
                    return Err("This server cannot receive reply attachments.".into());
                }
                let files = feedback::select(&self.store, arg, image, modern)?;
                if files.is_empty() {
                    return Ok(());
                }
                Command::AnswerFiles {
                    stamp: stamp.into(),
                    question,
                    label,
                    field: arg["field"].as_str().map(str::to_owned),
                    files,
                    retired: feedback::retired(arg),
                }
            } else {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                    .pick_file()
                else {
                    return Ok(());
                };
                Command::AnswerImage {
                    stamp: stamp.into(),
                    question,
                    label,
                    path,
                }
            }
        } else {
            let command: Command =
                serde_json::from_value(arg.clone()).map_err(|_| "Invalid decision")?;
            match &command {
                Command::Decide { votes }
                    if !votes.is_empty() && votes.iter().all(|v| live(&v.stamp)) => {}
                Command::RemoveAnswerImage { stamp, .. } if live(stamp) => {}
                _ => return Err("Review the current question on its original host".into()),
            }
            command
        };
        source.harness.dispatch(cmd)
    }

    fn return_tab(&self, tab: &Tab) -> Option<Value> {
        let id = tab.return_to?;
        let host = tab
            .harness
            .view
            .host_id
            .as_deref()
            .filter(|h| !h.is_empty())?;
        let from = self.tabs.iter().find(|t| t.id == id)?;
        let v = &from.harness.view;
        if !tab.managed
            || !tab.harness.view.online
            || tab.target.is_none()
            || tab.harness.view.session_id != tab.target
            || !v.online
            || from.managed
            || v.host_id.as_deref() != Some(host)
            || v.session_id != from.target
            || (!matches!(tab.host.profile, Profile::Private { .. })
                && tab.host.key() != from.host.key())
        {
            return None;
        }
        let title = from
            .target
            .as_ref()
            .and_then(|sid| v.catalog.iter().find(|r| &r.id == sid))
            .map(|r| r.title.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if from.target.is_none() && tab.host.key() == from.host.key() {
                    from.draft_title()
                } else {
                    "Back to chat"
                }
            });
        Some(json!({"id":id,"title":title}))
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> Value {
        serde_json::from_str(&self.published().expect("publish view").to_json()).unwrap()
    }

    fn published(&self) -> Option<Lua> {
        self.frame.borrow_mut().publish(self, self.metadata())
    }

    fn metadata(&self) -> Value {
        let tab = self.tab();
        let active_scope = tab.host.session_scope();
        let mut catalog = &tab.harness.view.catalog;
        if catalog.is_empty() && tab.harness.view.online {
            if let Some(other) = self.tabs.iter().find(|t| {
                t.host.session_scope() == active_scope
                    && t.harness.view.host_id == tab.harness.view.host_id
                    && t.harness.view.online
                    && !t.harness.view.catalog.is_empty()
            }) {
                catalog = &other.harness.view.catalog;
            }
        }
        // Share ancestry only within this immutable snapshot and a verified route.
        let mut routes = RouteParents::new();
        let mut groups: Vec<Vec<&Tab>> = Vec::new();
        let mut indices = std::collections::HashMap::new();
        for t in &self.tabs {
            let scope = t.host.session_scope();
            let root = self.root_for(t, &scope, &mut routes);
            let key = (
                scope,
                &t.harness.view.host_id,
                root,
                t.managed,
                t.target.is_none().then_some(&t.pane),
            );
            let index = *indices.entry(key).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[index].push(t);
        }
        let labels = self.tab_labels();
        let tabs=groups.iter().map(|group|{
            let t=group.iter().find(|t|t.id==tab.id).copied().unwrap_or(group[0]);
            let view=&t.harness.view;
            let scope=t.host.session_scope();
            let (listed,shared_title)=labels(t,&scope);
            let title=match t.target.as_deref() {
                None => t.draft_title(),
                Some(id) => view.catalog.iter().find(|r|view.online && r.id==id)
                    .map(|r|r.title.as_str())
                    .or_else(|| listed.map(|r| r.title.as_str())).or(shared_title)
                    .or_else(|| if t.managed || view.read_only {None} else {t.sharing.last_title.as_deref()})
                    .unwrap_or(if view.online {id} else {"Offline"}),
            };
            let bound_seat = t.managed && (listed.is_some() || (view.online && view.session_id==t.target));
            let seat = if bound_seat {
                let host = if listed.is_some() {t.host.self_host_id.as_deref()} else {view.host_id.as_deref()};
                host.zip(t.target.as_deref()).and_then(|(host,id)| self.rig.role(host,id))
            } else { None };
            let seat_title = t.target.as_deref()
                .filter(|id| bound_seat && (title.trim().is_empty() || title == *id))
                .map(|_| seat.map(crate::rig::SessionRole::chat_name)
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| "Agent chat".into()));
            let title=seat_title.as_deref().unwrap_or(title);
            // The tab summarizes its whole group. Sidebar rows belong to a single session.
            let waiting=group.iter().map(|g|g.harness.view.decisions.len()).sum::<usize>();
            let routed=waiting>0 && group.iter().any(|g| !g.harness.view.decisions.is_empty()
                && self.decision_visible_from(t,g));
            let session_status=if !view.decisions.is_empty() {"waiting"} else if view.running {"running"} else {"idle"};
            let here=scope==active_scope
                && view.host_id.as_ref().or(t.host.self_host_id.as_ref())
                    ==tab.harness.view.host_id.as_ref().or(tab.host.self_host_id.as_ref());
            let update_deferred=here && group.iter().any(|g| {
                let v=&g.harness.view;
                g.id!=tab.id && v.online && v.rollout.is_some()
            });
            let messages_pending=here && group.iter().any(|g| {
                let v=&g.harness.view;
                g.id!=tab.id && v.online && !g.managed && !v.read_only
                    && (v.unconfirmed_id.is_some() || !v.queue.is_empty())
            });
            let parked=t.sharing.parked.as_ref().filter(|_|here && !t.managed && !view.read_only && view.session_id.is_none());
            let session=view.session_id.as_deref().or_else(|| parked.and(t.target.as_deref()));
            // A catalog match is for the strip only. Keep the routing session
            // unset until the user attaches or the shared layout parks a tab.
            let label_session=listed.map(|r|r.id.as_str());
            let cwd=if here && !t.managed { view.working_dir.as_deref()
                .or_else(||parked.and_then(|p|p.cwd.as_deref()))
                .or_else(||t.target.is_none().then_some(t.draft.cwd.as_str())) }else{None};
            let attached = here && view.online && t.target == view.session_id;
            let role = if here {seat} else {None};
            json!({"id":t.id,"pane":t.pane,"here":here,"role":role,"catalog_session":label_session,
                "decision_routed":routed,
                "provider":attached.then_some(&view.provider), "model":attached.then_some(&view.model),
                "full_title":if here { t.expanded_tab_title(title) } else { None },"existing":t.target.is_some(),"session":session,"parked":parked.is_some(),"agent_label":parked.and_then(|p|p.role.as_deref()),"cwd":cwd,"managed":t.managed,"online":view.online,"title":title,"name":t.host.name,"session_status":session_status,"update_deferred":update_deferred,"messages_pending":messages_pending,"waiting":waiting,"running":group.iter().any(|g|g.harness.view.running)})
        }).collect::<Vec<_>>();
        let workspace_tokens = self
            .tabs
            .iter()
            .filter(|t| {
                (t.harness.view.online || t.current_draft_workspace())
                    && !t.managed
                    && t.workspace.view.can_browse
            })
            .map(Tab::token)
            .collect::<Vec<_>>();
        let root = self
            .root_for(tab, &active_scope, &mut routes)
            .filter(|id| Some(id) != tab.target.as_ref());
        let mut harness = serde_json::to_value(&tab.harness.view).expect("serializable harness");
        if tab.harness.view.session_id.is_some() {
            harness["session_efforts"] = json!(tab.harness.view.session_efforts());
        }
        if let Some(routes) = harness["routes"].as_array_mut() {
            model_preference_keys(&active_scope, routes);
        }
        if tab.target.is_some()
            && tab.target != tab.harness.view.session_id
            && tab.harness.view.online
        {
            // A bridge Hello is not a reconciled session. Keep this tab offline
            // until the worker has read both history and its pending queue.
            harness["online"] = json!(false);
            if harness["error"].is_null() {
                harness["error"] = json!("Restoring session snapshot…");
            }
        }
        // A restoring pane may reuse the same machine's navigation only.
        // Keep its editor offline until history and the queue are reconciled.
        let owner = self.navigation_owner(tab);
        let navigation = owner
            .or_else(|| (harness["online"] == true).then_some(tab))
            .and_then(|source| self.sidebar_snapshot(source, &mut harness))
            .or(owner)
            .filter(|source| source.id != tab.id);
        if let Some(source) = navigation {
            harness["sidebar_catalog"] = json!(source.harness.view.catalog);
        } else if harness["online"] != true
            && let Some(catalog) = self.restoring_catalog(tab)
        {
            harness["sidebar_catalog"] = json!(catalog);
        }
        harness["machine"] = self.machine_info();
        if !harness["online"].as_bool().unwrap_or(false) && tab.target.is_none() {
            harness["pending_model"] = json!(tab.draft.route.model);
            harness["effort"] = json!(tab.draft.route.effort);
            harness["speed"] = json!(tab.draft.route.speed);
        }
        harness["local_voice_settings"] = json!(
            matches!(tab.host.profile, Profile::ThisMac { .. })
                && tab.harness.view.online
                && !tab.managed
                && !tab.harness.view.read_only
        );
        if root.is_some() && harness["online"] == true {
            self.project_ancestors(tab, &mut harness["catalog"]);
        }
        if self.decision_visible(tab) {
            let mut visible = Vec::new();
            for source in std::iter::once(tab).chain(self.tabs.iter().filter(|t| t.id != tab.id)) {
                if source.harness.view.decisions.is_empty() || !self.decision_visible(source) {
                    continue;
                }
                for d in &source.harness.view.decisions {
                    let mut card = json!(d);
                    card["source"] = json!(source.token());
                    if let Some(draft) = &d.draft
                        && !d.blocked
                    {
                        card["saved_input"] = draft.values();
                    }
                    if d.kind == "routing" && source.id != tab.id {
                        let owner = &source.harness.view;
                        card["route_owner"] = json!({"model":owner.model,"routes":owner.routes,"routing":owner.routing});
                    }
                    card["issue"] = json!(source.harness.view.error);
                    let caps = &source.harness.view.capabilities;
                    let modern = caps
                        .iter()
                        .any(|c| c == jcode_sdk::api::REPLY_ATTACHMENTS_CAPABILITY);
                    card["reply_files"] = json!(modern);
                    card["can_attach"] =
                        json!(modern || caps.iter().any(|c| c == "ask_response_images"));
                    visible.push(card);
                }
            }
            harness["decisions"] = Value::Array(visible);
        }
        if tab.managed
            && tab.harness.view.online
            && !matches!(tab.host.profile, Profile::Private { .. })
        {
            harness["catalog"] = json!(catalog);
        }
        let mut draft = json!(&tab.draft);
        media::project(&tab.draft, &mut draft);
        self.shared_editor(&mut draft);
        draft.as_object_mut().unwrap().remove("context_folders");
        // Publish labels only for sessions already visible to this verified host.
        let mut seat_by_session = std::collections::BTreeMap::new();
        if harness["online"] == true
            && !matches!(tab.host.profile, Profile::Private { .. })
            && let Some(host) = tab.harness.view.host_id.as_deref()
        {
            let current = tab.harness.view.session_id.as_deref();
            for id in catalog.iter().map(|r| r.id.as_str()).chain(current) {
                if let Some(role) = self.rig.role(host, id) {
                    seat_by_session.insert(id, role);
                }
            }
            // Only replace an empty title or the raw fallback ID on a verified
            // managed seat. Keep every named session and the stored catalog intact.
            for row in harness["catalog"].as_array_mut().into_iter().flatten() {
                if let Some(id) = row["id"].as_str()
                    && let Some(role) = seat_by_session.get(id)
                    && row["title"]
                        .as_str()
                        .is_none_or(|s| s.trim().is_empty() || s == id)
                {
                    row["title"] = json!(role.chat_name());
                }
            }
        }
        if let Some(source) = navigation
            && let Some(host) = source.harness.view.host_id.as_deref()
        {
            for row in &source.harness.view.catalog {
                if let Some(role) = self.rig.role(host, &row.id) {
                    seat_by_session.insert(&row.id, role);
                }
            }
        }
        let mut state = json!({"diagnostics":self.diagnostics.status(),"ade":self.agent_view(),"return_tab":self.return_tab(tab),"seat_by_session":seat_by_session,"folders":tab.folder_view(),"places":self.places(),"pane":tab.pane,"peers":self.peers(),"workspace_tokens":workspace_tokens,"root":root,"search":self.search.view(),"bookmark_key":tab.key(),"token":tab.token(),"id":tab.id,"name":tab.host.name,"tabs":null,
            "shared_layout":self.shared.incoming,"imported_rows":self.imported_rows,"machine_list":self.machine_list(),"hosts":self.hosts.iter().map(|h|&h.name).collect::<Vec<_>>(),"j":null,
            "new_draft":tab.target.is_none() && tab.harness.view.session_id.is_none(),
            "reveal_memory":tab.reveal_memory,"can_undo":tab.removed.is_some(),"managed":tab.managed,"draft":draft,"rig":self.rig.view(),"workspace":tab.workspace.view,"can_preview":chat_image::allowed(tab),
            "reply_files":tab.replies.view(),"rig_mail":self.mail_view(),"rig_press":self.press_view(),"rig_files":self.files_view(),
            "notice":self.notice,"recording":self.recording.is_some(),"voice_live":self.voice_live(tab),"voice_feedback":tab.feedback.is_some(),"rig_voice":self.role_voice_view(),"jump":self.jump});
        state["j"] = harness;
        if let Some(issue) = tab.voice_failure() {
            state["voice_failure"] = issue;
        }
        state["tabs"] = Value::Array(tabs);
        state
    }
    fn invoke(&mut self, payload: &Lua) -> Result<(), String> {
        // Bitmap userdata is opaque to JSON. Keep it in memory for this action only.
        let image = match payload.field("arg").and_then(|arg| arg.field("image")) {
            Some(Lua::Image(image)) => Some(image.as_ref()),
            Some(_) => return Err("Invalid clipboard image".into()),
            None => None,
        };
        self.logged_action(
            serde_json::from_str(&payload.to_json()).unwrap_or_default(),
            image,
        )
    }
    #[cfg(test)]
    fn act(&mut self, event: Value) -> Result<(), String> {
        self.logged_action(event, None)
    }
    fn act_with_image(
        &mut self,
        event: Value,
        image: Option<&zgx::image::ImageData>,
    ) -> Result<(), String> {
        if event["token"].as_str() != Some(self.tab().token().as_str()) {
            return Err("View changed. Please try again.".into());
        }
        let op = event["op"].as_str().ok_or("Unknown action")?;
        if op == "tab_layout" {
            return self.tab_layout(&event["arg"]);
        }
        if op == "diagnostics" {
            return self.diagnostic_action(&event["arg"]);
        }
        if op == "ade" {
            return self.agent_ui(&event["arg"]);
        }
        if op == "trace" {
            if let Err(error) = self.trace_action(&event["arg"]) {
                self.diagnostics.event("trace", "failed", None, 1);
                self.tabs[self.active].trace.notice = Some(error);
            }
            return Ok(());
        }
        if op == "ask_draft" && event["arg"]["kind"] == "ask_draft" {
            return self.decision_action(&event["arg"]);
        }
        if op == "decision" {
            self.notice.clear();
            self.dirty = true;
            return self.decision_with_image(&event["arg"], image);
        }
        if op == "reply_file" {
            self.notice.clear();
            self.dirty = true;
            return self.reply_file(&event["arg"], image);
        }
        if matches!(op, "rig_place" | "rig_files" | "rig_mail" | "rig_press") {
            self.dirty = true;
            self.notice.clear();
            return self.place_action(op, &event["arg"]);
        }
        if op == "dismiss_voice_error" {
            let tab = &mut self.tabs[self.active];
            if let Some(issue) = tab.voice_failure()
                && issue["field"] == event["arg"]["field"]
                && issue["editor"] == event["arg"]["editor"]
            {
                tab.voice_attempt = None;
                self.dirty = true;
            }
            return Ok(());
        }
        if op == "rig_voice" {
            self.dirty = true;
            self.notice.clear();
            return self.voice_action(&event["arg"], true);
        }
        let arg = &event["arg"];
        let text = |key: &str| arg[key].as_str().unwrap_or_default();
        let num = |key: &str| arg[key].as_u64().unwrap_or(0);
        // Explicit project actions and existing sessions stay with their owner.
        let default = ((op == "new"
            && arg["choose_folder"] != true
            && matches!(text("project"), "" | "none"))
            || (op == "close" && self.tabs.len() == 1))
            .then(|| self.default_host())
            .transpose()?;
        let navigation = if op == "open" && self.tab().managed {
            self.navigation_owner(self.tab()).filter(|source| {
                source
                    .harness
                    .view
                    .catalog
                    .iter()
                    .any(|r| !r.archived && r.id == text("id").trim())
            })
        } else {
            None
        };
        if let Some(source) = navigation {
            let id = text("id").trim();
            source.check_direct_route(&self.rig, id)?;
            let managed = source
                .harness
                .view
                .host_id
                .as_ref()
                .is_some_and(|h| self.rig.managed().contains(&(h.clone(), id.to_owned())));
            let host = source.host.clone();
            self.dirty = true;
            self.notice.clear();
            return self.select(host, Some(id.to_owned()), managed, true);
        }
        // A checkout is shared by every local tab using this working folder.
        let switching = op == "workspace" && text("action") == "switch_branch";
        if (switching || op == "send")
            && let Some(cwd) = self.tab().local_checkout()
        {
            for other in &self.tabs {
                if other.workspace.view.switching
                    && self.tab().using_checkout(&other.workspace.view.cwd)
                {
                    return Err("Wait for the branch switch to finish.".into());
                }
                if switching
                    && other.using_checkout(cwd)
                    && (other.harness.view.running
                        || other.sending.is_some()
                        || other.draft.uncertain
                        || other.workspace.view.busy)
                {
                    return Err(
                        "Wait for the active work in this folder before switching branches.".into(),
                    );
                }
            }
        }
        let tab = &mut self.tabs[self.active];
        if op != "draft" && op != "panes" {
            self.dirty = true;
            self.notice.clear();
        }
        if (tab.managed || tab.harness.view.read_only)
            && matches!(
                op,
                "draft"
                    | "folder"
                    | "folders"
                    | "attach"
                    | "attach_skill"
                    | "remove_file"
                    | "undo_file"
                    | "park"
                    | "send"
                    | "reviewed"
                    | "voice"
                    | "workspace"
            )
        {
            return Err("Managed chat is read-only here.".into());
        }
        if tab.target.is_some()
            && tab.target != tab.harness.view.session_id
            && matches!(
                op,
                "send" | "workspace" | "folders" | "command" | "voice" | "attach_skill"
            )
        {
            return Err("Wait for the session snapshot before sending commands.".into());
        }
        if tab.target.is_some()
            && matches!(
                op,
                "send" | "workspace" | "folders" | "command" | "voice" | "attach_skill"
            )
            && tab
                .harness
                .view
                .host_id
                .as_deref()
                .is_some_and(|h| self.rig.is_checking(h))
        {
            return Err("Checking managed session ownership. Try again shortly.".into());
        }
        if !tab.managed
            && matches!(
                op,
                "send" | "workspace" | "folders" | "command" | "voice" | "attach_skill"
            )
            && let Some(id) = tab
                .target
                .as_deref()
                .or(tab.harness.view.session_id.as_deref())
        {
            tab.check_direct_route(&self.rig, id)?;
        }
        if tab.draft.uncertain
            && matches!(
                op,
                "attach" | "attach_skill" | "remove_file" | "undo_file" | "park"
            )
        {
            return Err("Review delivery before changing attachments.".into());
        }
        if (op == "send" || (op == "command" && text("kind") == "interrupt"))
            && (self.recording.is_some()
                || tab.harness.view.transcribing
                || tab.harness.view.transcript.is_some())
        {
            return Err("Review or discard dictation before sending.".into());
        }
        match op {
            "folders" => self.folder_action(text("action"), text("value"))?,
            "rename" | "collection" => self.catalog_action(op, arg)?,
            "panes" => {
                self.dirty = true;
                self.visible = arg["ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(6)
                    .filter_map(|id| id.as_str().map(str::to_owned))
                    .collect();
                for i in 0..self.tabs.len() {
                    if self.visible.contains(&self.tabs[i].pane) {
                        self.connect_shared_tab(i);
                    }
                }
            }
            "start_jcode" => {
                let view = &tab.harness.view;
                if !matches!(tab.host.profile, Profile::ThisMac { .. })
                    || tab.managed
                    || view.read_only
                    || view.online
                    || !view.can_start_jcode
                    || view.status != "Offline"
                {
                    return Err("Start Jcode is only available on This Mac while offline.".into());
                }
                tab.connect_with_start(true);
            }
            "connect" | "reconnect" | "disconnect" => {
                self.recording = None;
                if op == "disconnect" {
                    self.rig_mail.reset();
                    self.rig_files.reset();
                    self.rig_press = Default::default();
                }
                let selected = tab.host.key();
                let current = tab.id;
                for t in &mut self.tabs {
                    if t.host.key() != selected {
                        continue;
                    }
                    if op == "disconnect" {
                        t.recovery = None;
                        t.pending = false;
                        t.sharing.parked = None;
                        t.sharing.idle_since = None;
                        t.harness.disconnect();
                        t.end_connection();
                        // The binding is gone, so poll_connection will not see this change.
                        t.observe(&self.diagnostics, &self.rig);
                    } else {
                        let view = &t.harness.view;
                        // Attach visible panes. Restored background chats share
                        // a single state subscription until the user opens them.
                        if matches!(
                            t.host.profile,
                            Profile::ThisMac { .. }
                                | Profile::Local { .. }
                                | Profile::Iroh { .. }
                                | Profile::Ssh { .. }
                        ) && t.id != current
                            && !view.online
                            && !self.visible.contains(&t.pane)
                        {
                            // A manual Disconnect dropped the previous worker.
                            // Return this pane to its cold state only after an
                            // explicit Connect. A verified anchor is still
                            // required before any activity push can wake it.
                            if view.status == "Offline"
                                && view.error.is_none()
                                && !t.managed
                                && t.sharing.mark.is_some()
                            {
                                t.harness.view.status.clear();
                            }
                            continue;
                        }
                        // A successful Hello can still be followed by a failed attach.
                        let failed =
                            t.target.is_some() && view.session_id.is_none() && view.error.is_some();
                        if view.status != "Connecting"
                            && (op == "reconnect" || !view.online || failed)
                        {
                            t.connect();
                        }
                    }
                }
            }
            "host" => {
                let h = self
                    .hosts
                    .get((num("index") as usize).wrapping_sub(1))
                    .ok_or("No such profile")?
                    .clone();
                if arg["key"].as_str().is_some_and(|key| h.key() != key) {
                    return Err("Machine list changed. Choose the host again.".into());
                }
                let copy = arg["copy_text"] == true;
                if copy
                    && (tab.target.is_some()
                        || tab.managed
                        || tab.harness.view.read_only
                        || tab.draft.uncertain
                        || tab.draft.text.is_empty()
                        || tab.host.key() == h.key())
                {
                    return Err("Choose an unsent personal draft and a different host.".into());
                }
                if copy {
                    // Existing destination tabs may have folders, attachments
                    // or a model selected even when their editor looks empty.
                    let text = media::plain(&tab.draft);
                    let pastes = tab.draft.pastes.clone();
                    self.select(h, None, false, false)?;
                    let target = &mut self.tabs[self.active];
                    target.draft.text = text;
                    target.draft.pastes = pastes;
                    target.draft.mode = "send".into();
                    target.edited = Some(Instant::now());
                    target.save(&self.store)?;
                    target.connect();
                } else {
                    let key = h.key();
                    let focused = self.host_focus.get(&key);
                    let index = self
                        .tabs
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| t.host.key() == key)
                        .max_by_key(|(_, t)| focused == Some(&t.pane))
                        .map(|(i, _)| i);
                    if let Some(index) = index {
                        self.focus(index);
                        let selected = &mut self.tabs[index];
                        if !selected.harness.view.online
                            && selected.harness.view.status != "Connecting"
                        {
                            selected.connect();
                        }
                    } else {
                        self.select(h, None, false, true)?;
                    }
                }
            }
            "restore_tabs" => self.restore_tabs()?,
            "shared_open" | "shared_open_all" => self.shared_open(arg, op == "shared_open_all")?,
            "shared_draft" => self.resolve_draft(arg)?,
            "shared_reopen" => self.reshare()?,
            "iroh" | "ssh" | "default_host" | "forget_host" => self.machine(op, arg)?,
            "tab" => {
                let i = self
                    .tabs
                    .iter()
                    .position(|t| t.id == num("id"))
                    .ok_or("Tab closed")?;
                if i != self.active {
                    self.focus(i);
                }
                self.connect_chosen_tab(i);
            }
            "close_panes" => {
                let current = tab.id;
                let host = tab.host.key();
                let ids = arg["ids"].as_array().ok_or("Missing panes")?;
                let closing = |t: &Tab| t.host.key() == host && ids.iter().any(|id| id == &t.pane);
                let previous = self
                    .tabs
                    .iter()
                    .filter(|t| closing(t))
                    .find_map(Self::connected_scope);
                let replacement = self
                    .tabs
                    .iter()
                    .all(closing)
                    .then(|| self.default_host())
                    .transpose()?;
                for t in self.tabs.iter_mut().filter(|t| closing(t)) {
                    media::finish(t, &self.store)?;
                }
                for t in self.tabs.iter().filter(|t| closing(t)) {
                    self.shared.close(t);
                }
                self.tabs.retain_mut(|t| {
                    if !closing(t) {
                        return true;
                    }
                    if let Some((_, file, _)) = t.removed.take() {
                        self.store.discard(&file);
                    }
                    t.harness.close();
                    false
                });
                if let Some(h) = replacement {
                    self.select(h, None, false, false)?;
                }
                if let Some(index) = self.tabs.iter().position(|t| t.id == current) {
                    // Keeping the same pane is not a focus change. A close to
                    // its left may still have moved its index.
                    self.active = index;
                } else {
                    self.focus_after_close(previous);
                }
            }
            "close" => {
                media::finish(tab, &self.store)?;
                if let Some((_, file, _)) = tab.removed.take() {
                    self.store.discard(&file);
                }
                let previous = Self::connected_scope(tab);
                self.shared.close(tab);
                tab.harness.close();
                self.tabs.remove(self.active);
                if let Some(host) = default {
                    self.select(host, None, false, false)?;
                }
                self.focus_after_close(previous);
            }
            "search" => {
                self.search
                    .start(&self.tabs, self.active, text("query"), arg["all"] == true)?
            }
            "clear_search" => self.search.clear(),
            "search_hit" => {
                self.search.poll(&self.tabs);
                let t = self
                    .tabs
                    .iter()
                    .find(|t| t.id == num("tab") && t.harness.view.online && !t.managed)
                    .ok_or("Search host unavailable")?;
                let id = text("id");
                if id.is_empty() || !self.search.contains(t.id, id) {
                    return Err("Search changed".into());
                }
                t.check_direct_route(&self.rig, id)?;
                let managed = t
                    .harness
                    .view
                    .host_id
                    .as_ref()
                    .is_some_and(|h| self.rig.managed().contains(&(h.clone(), id.to_owned())));
                self.select(t.host.clone(), Some(id.to_owned()), managed, true)?;
            }
            "open" | "new" => {
                let id = text("id").trim();
                if op == "open" && id.is_empty() {
                    return Err("Enter a session ID".into());
                }
                let host = default.unwrap_or_else(|| tab.host.clone());
                if matches!(host.profile, Profile::Private { .. }) {
                    return Err("Return to your main host to open other sessions.".into());
                }
                if op == "open" {
                    tab.check_direct_route(&self.rig, id)?;
                }
                let managed = tab
                    .harness
                    .view
                    .host_id
                    .as_ref()
                    .is_some_and(|h| self.rig.managed().contains(&(h.clone(), id.to_owned())));
                let folder = if op == "new" && arg["choose_folder"] == true {
                    if tab.managed || tab.harness.view.read_only || !host.profile.is_local() {
                        return Err("Choose a project on the session's own host.".into());
                    }
                    let Some(dir) = rfd::FileDialog::new().pick_folder() else {
                        return Ok(());
                    };
                    Some(dir.display().to_string())
                } else {
                    None
                };
                let folder = folder.or_else(|| {
                    (op == "new" && !text("project").is_empty() && text("project") != "none")
                        .then(|| text("project").to_owned())
                });
                let connect = op == "open"
                    || self
                        .tabs
                        .iter()
                        .any(|t| t.host.key() == host.key() && t.harness.view.online && !t.managed);
                self.select(
                    host,
                    (op == "open").then(|| id.to_owned()),
                    managed,
                    connect,
                )?;
                if op == "new" {
                    let tab = &mut self.tabs[self.active];
                    tab.sharing.requested = Some(tab.pane.clone());
                    self.shared.edited(tab);
                }
                if let Some(folder) = folder {
                    let draft = &mut self.tabs[self.active];
                    draft.draft.cwd = folder;
                    draft.edited = Some(Instant::now());
                }
            }
            "memory_visibility" => {
                tab.reveal_memory =
                    tab.harness.view.online && arg["visible"].as_bool() == Some(true);
            }
            "draft" => {
                if let Some(pastes) = arg.get("pastes") {
                    let selected = if pastes.as_object().is_some_and(|v| v.is_empty()) {
                        vec![]
                    } else {
                        serde_json::from_value(pastes.clone()).map_err(|_| "Check pasted text")?
                    };
                    if selected != tab.draft.pastes {
                        self.dirty = true;
                        tab.draft.pastes = selected;
                    }
                }
                // An editor can echo the bound text before the caret is
                // restored. Persist a position with a text edit only.
                if tab.draft.text != text("text") {
                    tab.draft.text = text("text").into();
                    tab.draft.caret = arg["caret"]
                        .as_u64()
                        .and_then(|v| usize::try_from(v).ok())
                        .filter(|&v| {
                            v < tab.draft.text.len() && tab.draft.text.is_char_boundary(v)
                        });
                }
                if arg["inline"] == true {
                    tab.draft.inline = true;
                }
                tab.draft.cwd = text("cwd").into();
                tab.draft.mode = text("mode").into();
                tab.draft.skill = arg["skill"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned);
                if let Some(pins) = arg.get("pins") {
                    let pins: Vec<String> = if pins.as_object().is_some_and(|v| v.is_empty()) {
                        vec![]
                    } else {
                        serde_json::from_value(pins.clone()).map_err(|_| "Check pinned skills")?
                    };
                    if tab.draft.pins != pins {
                        tab.draft.pins = pins;
                        self.dirty = true;
                        if tab.target.is_none()
                            && let Some(scope) = tab.personal_scope()
                        {
                            self.choices.entry(scope).or_default().pins =
                                Some(tab.draft.pins.clone());
                        }
                    }
                }
                tab.edited = Some(Instant::now());
            }
            "folder" => {
                if !tab.host.profile.is_local() {
                    return Err("Enter the project path on the connected machine.".into());
                }
                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                    tab.draft.cwd = path.display().to_string();
                    tab.edited = Some(Instant::now());
                }
            }
            "attach" => {
                const LIMIT: &str =
                    "Cannot attach. Choose regular files up to 16 MiB each and 32 MiB total.";
                let start = tab.draft.files.len();
                let selection = media::selection(&tab.draft, arg)?;
                if let Some(image) = image {
                    let path = self
                        .store
                        .stage_image(image, &tab.draft.files)
                        .map_err(|_| LIMIT)?;
                    tab.draft.files.push(path);
                } else {
                    let files: Vec<PathBuf> = if let Some(paths) = arg.get("paths") {
                        serde_json::from_value(paths.clone()).map_err(|_| "Invalid file list")?
                    } else if let Some(files) = rfd::FileDialog::new().pick_files() {
                        files
                    } else {
                        return Ok(());
                    };
                    for file in files {
                        let Ok(staged) = self.store.stage(&file, &tab.draft.files) else {
                            for path in tab.draft.files.drain(start..) {
                                self.store.discard(&path);
                            }
                            return Err(LIMIT.into());
                        };
                        tab.draft.files.push(staged);
                    }
                }
                media::insert(&mut tab.draft, selection, start);
                tab.edited = Some(Instant::now());
            }
            "attach_skill" => {
                let preview = tab
                    .harness
                    .view
                    .skill_context
                    .preview
                    .as_ref()
                    .filter(|p| {
                        tab.host.profile.is_local()
                            && tab.harness.view.online
                            && p.receipt == text("receipt")
                            && p.uri == text("uri")
                            && p.server == text("server")
                    })
                    .ok_or("Review the current MCP skill before attaching it.")?;
                // Stage the verified bytes the owner saw, never a path or response
                // supplied by the UI. Normal attachment limits and undo apply.
                use std::os::unix::fs::PermissionsExt;
                let temp = tempfile::Builder::new()
                    .permissions(std::fs::Permissions::from_mode(0o700))
                    .tempdir()
                    .map_err(|_| "Cannot stage skill")?;
                let input = temp.path().join("SKILL.md");
                std::fs::write(&input, preview.text.as_bytes())
                    .map_err(|_| "Cannot stage skill")?;
                let staged = self
                    .store
                    .stage(&input, &tab.draft.files)
                    .map_err(|_| "Cannot attach. Check attachment size and storage.")?;
                let start = tab.draft.files.len();
                let end = media::editor_text(&tab.draft).len();
                tab.draft.files.push(staged);
                media::insert(&mut tab.draft, Some(end..end), start);
                tab.edited = Some(Instant::now());
                tab.harness.view.skill_context.preview = None;
                tab.harness.dispatch(Command::Mcp {
                    action: "discard".into(),
                    server: None,
                    revision: None,
                    uri: None,
                })?;
            }
            "remove_file" => {
                if let Some(i) = tab
                    .draft
                    .files
                    .iter()
                    .position(|p| p == std::path::Path::new(text("path")))
                {
                    let file = tab.draft.files.remove(i);
                    let key = media::marker(&file);
                    let at = tab.draft.text.find(&key).unwrap_or(tab.draft.text.len());
                    tab.draft.text = tab.draft.text.replace(&key, "");
                    tab.draft.caret = None;
                    tab.edited = Some(Instant::now());
                    tab.save(&self.store)?;
                    if let Some((_, old, _)) = tab.removed.replace((i, file, at)) {
                        self.store.discard(&old);
                    }
                }
            }
            "undo_file" => {
                if let Some((index, file, at)) = tab.removed.take() {
                    if tab.draft.inline {
                        let at = if tab.draft.text.is_char_boundary(at) {
                            at
                        } else {
                            tab.draft.text.len()
                        };
                        tab.draft.text.insert_str(at, &media::marker(&file));
                    }
                    tab.draft
                        .files
                        .insert(index.min(tab.draft.files.len()), file);
                    tab.edited = Some(Instant::now());
                }
            }
            "park" => {
                std::mem::swap(&mut tab.draft.files, &mut tab.draft.parked_files);
                std::mem::swap(&mut tab.draft.inline, &mut tab.draft.parked_inline);
                std::mem::swap(&mut tab.draft.pastes, &mut tab.draft.parked_pastes);
                std::mem::swap(&mut tab.draft.text, &mut tab.draft.parked);
                tab.draft.caret = None;
                tab.edited = Some(Instant::now());
            }
            "send" => {
                if tab.sharing.conflicted() {
                    return Err("Review the shared draft before sending.".into());
                }
                if tab.harness.view.rollout.is_some() {
                    return Err("Wait for the Jcode update before sending.".into());
                }
                if tab.draft.uncertain {
                    return Err("Review delivery before submitting again.".into());
                }
                let (message, files) = media::wire(&tab.draft)?;
                if message.trim().is_empty() && files.is_empty() {
                    return Err("Enter a message or attach a file".into());
                }
                let side = tab.side_question()?;
                if side.is_none() && tab.draft.text.trim_start().starts_with('/') {
                    return Err("Unsupported slash command. Use the command menu or select a skill with Tab.".into());
                }
                if text("text") != tab.draft.text {
                    return Err("Draft changed. Review before sending.".into());
                }
                if tab.target.is_some() && tab.harness.view.session_id != tab.target {
                    return Err("Wait for the existing session to attach.".into());
                }
                tab.draft.uncertain = true;
                let previous_edit = tab.edited.replace(Instant::now());
                if let Err(error) = tab.save(&self.store) {
                    self.diagnostics.event("draft", "failed", None, 1);
                    tab.draft.uncertain = false;
                    tab.edited = previous_edit;
                    return Err(error);
                }
                tab.sending_context = side.is_none();
                let command = side.unwrap_or_else(|| Command::Compose {
                    text: message,
                    files,
                    pastes: tab.draft.pastes.clone(),
                    skill: tab.draft.skill.clone(),
                    pins: tab.draft.pins.clone(),
                    // A busy-send preference belongs to this gesture only.
                    // Never persist an interrupt in a saved or shared draft.
                    mode: match text("delivery") {
                        "queue" | "after_yield" | "steer" | "interrupt"
                            if tab.harness.view.running =>
                        {
                            text("delivery").into()
                        }
                        "" if !tab.draft.mode.is_empty() => tab.draft.mode.clone(),
                        _ => "send".into(),
                    },
                    context_folders: tab.draft.context_folders.clone(),
                    working_dir: Some(tab.draft.cwd.clone()),
                });
                if let Err(e) = tab.harness.dispatch(command) {
                    tab.draft.uncertain = false;
                    tab.edited = Some(Instant::now());
                    return Err(e);
                }
                tab.sending = Some(tab.draft.text.clone());
            }
            "reviewed" => {
                if matches!(
                    tab.harness.view.delivery.as_str(),
                    "Submitting" | "Awaiting acceptance"
                ) {
                    return Err("Still awaiting acceptance".into());
                }
                if tab.harness.view.online && tab.sending.is_some() {
                    if !tab.harness.view.retry_ready {
                        return Err("Wait for reconciliation before dismissing.".into());
                    }
                    tab.harness.dispatch(Command::AcknowledgeUncertain)?;
                }
                tab.sending = None;
                tab.draft.uncertain = false;
                tab.edited = Some(Instant::now());
            }
            "voice" => self.voice_action(arg, false)?,
            "command" if text("kind") == "side" => tab.side_action(arg, &self.rig)?,
            "command" => {
                if tab.feedback.as_ref().is_some_and(|f| f.blocks_queue(arg)) {
                    return Err("Finish dictation for this queued message first.".into());
                }
                let command: Command = serde_json::from_value(arg.clone())
                    .map_err(|_| "Unsupported Jcode operation")?;
                // Native inspectors send Details. Resolve a draft catalog on
                // the active host in the same project as the slash picker.
                let mut command = match command {
                    Command::Details { panel }
                        if matches!(panel.as_str(), "skills" | "mode")
                            && tab.harness.view.session_id.is_none() =>
                    {
                        Command::SkillCatalog {
                            cwd: Some(tab.draft.cwd.clone()),
                        }
                    }
                    other => other,
                };
                if matches!(
                    command,
                    Command::Answer { .. }
                        | Command::Form { .. }
                        | Command::Decline { .. }
                        | Command::Decide { .. }
                        | Command::AnswerFiles { .. }
                        | Command::AnswerImage { .. }
                        | Command::RemoveAnswerImage { .. }
                ) {
                    return Err("Use the active decision card".into());
                }
                if matches!(
                    command,
                    Command::Compose { .. }
                        | Command::Send { .. }
                        | Command::New { .. }
                        | Command::Transcribe { .. }
                        | Command::VoiceSettings { .. }
                ) {
                    return Err("Use the composer".into());
                }
                if matches!(&command,Command::Edit{text,..} if text.trim_start().starts_with('/')) {
                    return Err("Slash commands cannot be queued.".into());
                }
                if tab.managed
                    && !matches!(
                        command,
                        Command::Earlier | Command::Clean { .. } | Command::Refresh
                    )
                {
                    return Err("Use OpenRig for managed seats.".into());
                }
                if let Command::Edit { id, text, files } = &mut command {
                    (*text, *files) = tab.replies.take("queue", id, text)?;
                }
                if let Command::Surface(intent) = &mut command {
                    intent.attach(&tab.harness.view.surfaces, |key, text| {
                        tab.replies.take("report", key, text)
                    })?;
                }
                let invalidate = matches!(&command, Command::Remove { .. } | Command::Compact);
                tab.harness.dispatch(command)?;
                if invalidate && !tab.draft.context_folders.is_empty() {
                    tab.draft.context_folders.invalidate();
                    tab.edited = Some(Instant::now());
                }
            }
            "rig"
                if text("action") != "show"
                    && self
                        .rig
                        .view()
                        .decision_owner
                        .as_ref()
                        .is_some_and(|owner| {
                            *owner != tab.token()
                                || !tab.managed
                                || !tab.harness.view.online
                                || tab.harness.view.session_id != tab.target
                        }) =>
            {
                return Err("This OpenRig request changed.".into());
            }
            "rig" => match text("action") {
                "show" => {
                    let tab = self.tab();
                    let seat = tab
                        .managed
                        .then(|| {
                            tab.harness
                                .view
                                .host_id
                                .clone()
                                .zip(tab.harness.view.session_id.clone())
                        })
                        .flatten();
                    self.rig.show_for(text("value"), seat);
                }
                "click" => {
                    if !self.rig.view().busy {
                        self.rig_origin = Some(self.tab().token());
                    }
                    self.rig.click(text("id"));
                }
                "confirm" => {
                    if self
                        .role_voice
                        .as_ref()
                        .is_some_and(|clip| clip.prompt == text("id"))
                    {
                        return Err("Finish or cancel dictation before confirming.".into());
                    }
                    self.confirm_rig(text("id"), text("value"))?;
                }
                "cancel" => {
                    if self
                        .rig
                        .view()
                        .prompt
                        .as_ref()
                        .is_some_and(|p| p.id == text("id"))
                    {
                        self.clear_role_voice();
                        self.clear_rig_prompt_files();
                        self.rig.cancel();
                    }
                }
                _ => return Err("Unknown Core action".into()),
            },
            "workspace" => {
                if tab.workspace.view.draft {
                    if !tab.current_draft_workspace() || text("root") != tab.workspace.view.cwd {
                        return Err("The working folder changed. Reopen the project.".into());
                    }
                } else if !tab.harness.view.online {
                    return Err("Workspace unavailable".into());
                }
                if switching
                    && (tab.local_checkout() != Some(text("root"))
                        || text("branch") != tab.workspace.view.branch
                        || text("head") != tab.workspace.view.head)
                {
                    return Err("The checkout changed. Refresh the branch list.".into());
                }
                if arg.get("root").is_some() && text("root") != tab.workspace.view.cwd {
                    return Err("The workspace folder changed. Choose the file again.".into());
                }
                if text("action") == "save"
                    && arg.get("path").is_some()
                    && (text("path") != tab.workspace.view.path
                        || arg["revision"].as_u64()
                            != Some(u64::from(tab.workspace.view.document_revision)))
                {
                    return Err("The document changed. Reopen it before saving.".into());
                }
                if text("action") == "close_document" {
                    if tab.feedback.is_none() && tab.replies.is_empty() {
                        tab.workspace.close_document(text("path"), num("revision"));
                    }
                } else if text("action") == "turn_diff" {
                    let rows = &tab.harness.view.rows;
                    let receipts: Vec<_> = rows.iter().map(|row| row.file_receipt()).collect();
                    tab.workspace.turn_diff(
                        text("value"),
                        rows.iter()
                            .zip(&receipts)
                            .map(|(r, file)| (r.id.as_str(), r.role.as_str(), file.as_str())),
                    );
                } else {
                    tab.workspace.dispatch(text("action"), text("value"));
                }
            }
            "dismiss" => (),
            _ => return Err("Unknown gesture".into()),
        }
        Ok(())
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // Stop capture before profile I/O or disconnecting its host.
        self.recording = None;
        self.role_voice = None;
        if let Some(host) = self.image_host.take() {
            for key in self.image_names.drain() {
                host.image(&key, None);
            }
        }
        let _ = self.save_layout();
        for tab in &mut self.tabs {
            let _ = media::finish(tab, &self.store);
            if let Some((_, file, _)) = tab.removed.take() {
                self.store.discard(&file);
            }
            tab.harness.close();
        }
    }
}

pub fn profile_store() -> Result<(Store, PathBuf), String> {
    let root = std::env::var_os("ASTRA_PROFILE")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join("Library/Application Support/Zeron Jcode"))
        })
        .ok_or("Home directory unavailable")?;
    let store = Store::open(root.clone())
        .map_err(|_| "Zeron Jcode requires a private profile directory")?;
    let settings = root.join("script-state");
    Store::open(settings.clone()).map_err(|_| "Expected a private settings directory")?;
    Ok((store, settings))
}

mod tool_diff;

fn install_history_images(host: &ScriptHost, app: &Rc<RefCell<Desktop>>) {
    media::install(host, app);
    feedback::install(host, app);
    history_file::install(host, app);
    chat_image::install(host, app);
    tool_diff::install(host, app);
    display::results::install(host, app);
    app.borrow_mut().image_host = Some(host.clone());
    let desk = Rc::downgrade(app);
    host.async_action("astra.history_image", move |payload| {
        let desk = desk.clone();
        async move {
            const UNAVAILABLE: &str = "Image unavailable in this session";
            let args: Value = serde_json::from_str(&payload.to_json()).map_err(|_| UNAVAILABLE)?;
            let session = args["session"].as_str().ok_or(UNAVAILABLE)?.to_owned();
            let lookup = |desk: &Desktop| {
                let tab = desk.tab();
                if args["token"] != tab.token()
                    || tab.harness.view.session_id.as_ref() != Some(&session)
                    || tab.managed
                {
                    return None;
                }
                let client = tab.harness.client()?;
                let image = tab
                    .harness
                    .view
                    .rows
                    .iter()
                    .flat_map(|row| &row.images)
                    .find(|image| args["src"] == image.src)?;
                Some((client, image.clone()))
            };
            let (client, image) =
                lookup(&desk.upgrade().ok_or(UNAVAILABLE)?.borrow()).ok_or(UNAVAILABLE)?;
            let (tx, mut rx) = zgx::task::latest();
            let id = session.clone();
            std::thread::Builder::new()
                .name("astra-history-image".into())
                .spawn(move || {
                    tx.send(image.preview(&client, &id));
                })
                .map_err(|_| UNAVAILABLE)?;
            let bitmap = rx.recv().await.flatten().ok_or(UNAVAILABLE)?;
            let app = desk.upgrade().ok_or(UNAVAILABLE)?;
            let mut desk = app.borrow_mut();
            let (_, image) = lookup(&desk).ok_or(UNAVAILABLE)?;
            let key = format!("{}-{}", desk.tab().token(), image.src);
            let host = desk.image_host.clone().ok_or(UNAVAILABLE)?;
            desk.image_names.insert(key.clone());
            drop(desk);
            host.image(&key, Some(bitmap));
            Ok(Lua::record([(
                "src",
                Lua::from(format!("host:{key}").as_str()),
            )]))
        }
    });
}

pub fn install(
    cx: &mut WindowContext,
    host: &ScriptHost,
    store: Store,
    diagnostics: crate::diagnostics::Diagnostics,
) -> Result<(), String> {
    let mut desktop = Desktop::new(store)?;
    desktop.diagnostics = diagnostics;
    if std::env::var_os("ASTRA_PROFILE").is_none() {
        desktop.connect_on_launch();
    }
    voice_editor::install(host, &cx.ui);
    let app = Rc::new(RefCell::new(desktop));
    install_history_images(host, &app);
    let desk = Rc::downgrade(&app);
    Workspace::install_terminal(move |rt| {
        desk.upgrade()?.borrow().tab().workspace.mount_terminal(rt)
    });
    let shared = host.shared(
        "astra",
        app.borrow()
            .published()
            .ok_or("Cannot publish initial view")?,
    );
    let trace = host.shared(
        "astra.trace",
        app.borrow_mut().trace_update(true).unwrap_or(Lua::Nil),
    );
    // A waveform tick must not republish the transcript or save the layout.
    let voice = host.shared("astra.voice", Lua::from_json("{}").unwrap());
    let reset_voice = voice.clone();
    let immediate = shared.clone();
    let listener = Rc::downgrade(&app);
    host.action("astra", move |payload| {
        let Some(app) = listener.upgrade() else {
            return;
        };
        let mut desk = app.borrow_mut();
        let token = desk.tab().token();
        let recording = desk.recording.is_some();
        if let Err(err) = desk.invoke(&payload) {
            desk.notice = err;
            desk.dirty = true;
        }
        // Publish a new binding before the next gesture. Otherwise a rapid
        // second click carries the previous generation until the timer fires.
        if desk.tab().token() != token || recording != desk.recording.is_some() {
            let value = desk.published();
            drop(desk);
            reset_voice.set(Lua::from_json("{}").unwrap());
            if let Some(value) = value {
                immediate.set(value);
            }
        }
    });
    let state = Rc::downgrade(&app);
    cx.tasks.spawn(async move {
        loop {
            zgx::timer::sleep(Duration::from_millis(33)).await;
            let Some(app) = state.upgrade() else { break };
            let mut desk = app.borrow_mut();
            let start = Instant::now();
            let recording = desk.recording.is_some();
            let changed = desk.poll();
            let meter = desk.voice_update(recording);
            let frame = desk.trace_update(changed);
            let data = changed.then(|| desk.published()).flatten();
            if start.elapsed() >= Duration::from_millis(100) {
                desk.diagnostics
                    .event("ui", "slow", Some(start.elapsed().as_millis() as u64), 1);
            }
            drop(desk);
            if let Some(preview) = meter {
                voice.set(preview);
            }
            if let Some(value) = data {
                shared.set(value);
            }
            if let Some(frame) = frame {
                trace.set(frame);
            }
        }
    });
    cx.on_closed(move || {
        app.borrow().diagnostics.event("app", "close", None, 1);
        drop(app);
    });
    Ok(())
}

#[cfg(test)]
mod acceptance;

#[cfg(test)]
mod guard_tests {
    use super::*;

    #[test]
    fn tab_families_are_local_to_the_snapshot_route_and_live_host() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let mut host = d.hosts[0].clone();
        host.profile = Profile::Local {
            socket: tmp.path().join("fixture"),
        };
        d.tabs[0].host = host.clone();
        d.tabs[0].target = Some("root".into());
        for name in ["child", "other", "seat", "offline", "elsewhere"] {
            if name == "elsewhere" {
                host.profile = Profile::Local {
                    socket: tmp.path().join("different"),
                };
            }
            d.select(host.clone(), Some(name.into()), false, false)
                .unwrap();
        }
        for t in &mut d.tabs {
            let id = t.target.as_deref().unwrap();
            let v = &mut t.harness.view;
            t.managed = id == "seat";
            v.online = id != "offline";
            v.host_id = Some(if id == "other" { "B" } else { "A" }.into());
            v.session_id = t.target.clone();
            if id != "child" {
                v.workers = serde_json::from_value(json!([
                    {"session_id":"child","parent_session_id":id,"status":"running"}
                ]))
                .unwrap();
            }
        }
        d.focus(1);
        let state = d.state();
        assert_eq!(state["root"], "root");
        assert_eq!(state["tabs"].as_array().unwrap().len(), 5);
        d.tabs[1].harness.view.host_id = Some("B".into());
        assert_eq!(d.state()["root"], "other");
        d.tabs[2].harness.view.workers.clear();
        let detached = d.state();
        assert!(detached["root"].is_null());
        assert_eq!(detached["tabs"].as_array().unwrap().len(), 6);
    }

    #[test]
    fn background_update_holds_include_children_but_never_expose_another_chat() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        d.tabs[0].target = Some("root".into());
        let host = d.hosts[0].clone();
        for id in ["child", "sibling", "elsewhere", "offline"] {
            d.select(host.clone(), Some(id.into()), false, false)
                .unwrap();
        }
        d.focus(0);
        for t in &mut d.tabs {
            let id = t.target.as_deref().unwrap();
            let v = &mut t.harness.view;
            v.host_id = Some(if id == "elsewhere" { "B" } else { "A" }.into());
            v.online = id != "offline";
            v.session_id = t.target.clone();
            if id == "root" {
                v.workers = serde_json::from_value(json!([
                    {"session_id":"child","parent_session_id":id,"status":"running"}
                ]))
                .unwrap();
            } else if id == "sibling" {
                v.unconfirmed_id = Some("other-delivery-id".into());
            } else {
                v.rollout = Some("other-rollout-detail".into());
            }
        }
        let state = d.state();
        let tabs = state["tabs"].as_array().unwrap();
        assert_eq!(tabs.len(), 4);
        assert_eq!(tabs[0]["update_deferred"], true);
        assert_eq!(tabs[1]["messages_pending"], true);
        assert!(tabs[1..].iter().all(|t| t["update_deferred"] == false));
        assert!(!state.to_string().contains("other-rollout-detail"));
        assert!(!state.to_string().contains("other-delivery-id"));
        d.tabs[1].harness.view.rollout = None;
        d.tabs[2].harness.view.read_only = true;
        assert!(
            d.state()["tabs"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| { t["update_deferred"] == false && t["messages_pending"] == false })
        );
    }

    #[test]
    fn startup_preserves_malformed_layout_and_never_truncates_large_valid_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let mut d = Desktop::new(Store::open(dir.clone()).unwrap()).unwrap();
        d.save_layout().unwrap();
        let pane = d.tab().pane.clone();
        let path = dir.join("window.json");
        let mut bytes = vec![b' '; 2 * 1024 * 1024 + 7];
        bytes.extend(std::fs::read(&path).unwrap());
        std::fs::write(&path, bytes).unwrap();
        drop(d);
        let d = Desktop::new(Store::open(dir.clone()).unwrap()).unwrap();
        assert_eq!(d.tab().pane, pane);
        drop(d);
        std::fs::write(&path, b"broken").unwrap();
        let mut d = Desktop::new(Store::open(dir.clone()).unwrap()).unwrap();
        assert!(!d.notice.is_empty());
        assert_eq!(d.tabs.len(), 1);
        d.save_layout().unwrap();
        let saved = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .find(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("window.damaged-")
            })
            .unwrap();
        assert_eq!(std::fs::read(saved.path()).unwrap(), b"broken");
        assert!(serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).is_ok());
    }

    #[test]
    fn startup_keeps_other_drafts_and_the_saved_focus_when_one_draft_is_unreadable() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let mut d = Desktop::new(Store::open(dir.clone()).unwrap()).unwrap();
        d.tabs[0].draft.text = "first".into();
        d.tabs[0].edited = Some(Instant::now());
        d.tabs[0].save(&d.store).unwrap();
        let host = d.hosts[0].clone();
        let pane = uuid::Uuid::new_v4().to_string();
        d.insert(host, None, false, false, pane.clone()).unwrap();
        d.tabs[1].draft.text = "keep".into();
        d.tabs[1].edited = Some(Instant::now());
        d.tabs[1].save(&d.store).unwrap();
        d.save_layout().unwrap();
        drop(d);
        let path = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .find(|e| {
                e.file_name().to_string_lossy().starts_with("draft-")
                    && std::fs::read_to_string(e.path()).unwrap().contains("first")
            })
            .unwrap()
            .path();
        std::fs::write(&path, b"{").unwrap();
        let mut d = Desktop::new(Store::open(dir.clone()).unwrap()).unwrap();
        assert_eq!(d.tabs.len(), 2);
        assert_eq!(d.tab().pane, pane);
        assert_eq!(d.tab().draft.text, "keep");
        assert!(!d.notice.is_empty());
        assert!(d.tabs[0].draft.text.is_empty());
        d.tabs[0].draft.text = "fresh".into();
        d.tabs[0].edited = Some(Instant::now());
        d.tabs[0].save(&d.store).unwrap();
        assert_eq!(d.store.load(&d.tabs[0].key()).unwrap().text, "fresh");
        assert!(
            std::fs::read_dir(dir).unwrap().flatten().any(|e| e
                .file_name()
                .to_string_lossy()
                .contains(".damaged-")
                && std::fs::read(e.path()).unwrap() == b"{")
        );
    }

    #[test]
    fn unchanged_layout_skips_disk_and_failed_focus_save_can_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let mut d = Desktop::new(Store::open(dir.clone()).unwrap()).unwrap();
        let host = d.hosts[0].clone();
        d.select(host, Some("second".into()), false, false).unwrap();
        d.save_layout().unwrap();
        let path = dir.join("window.json");
        let prior = std::fs::read(&path).unwrap();
        std::fs::write(&path, b"{").unwrap();
        d.save_layout().unwrap();
        d.focus(0);
        assert!(d.save_layout().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{");
        std::fs::write(&path, prior).unwrap();
        d.save_layout().unwrap();
        let stored: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(stored["focus"], d.tab().pane);
        assert_eq!(stored["tabs"][0]["focused_on_host"], true);
        assert_eq!(stored["tabs"][1]["focused_on_host"], false);
    }

    #[test]
    fn draft_autosave_checkpoints_continuous_typing_then_saves_the_idle_tail() {
        let tmp = tempfile::tempdir().unwrap();
        let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let start = Instant::now();
        let mut checkpoints = Vec::new();
        for i in 0..=12 {
            desk.act(json!({"op":"draft","token":desk.tab().token(),"arg":{"text":i.to_string()}}))
                .unwrap();
            let tab = &mut desk.tabs[0];
            let tick = start + Duration::from_millis(i * 100);
            tab.edited = Some(tick);
            if tab.draft_save_due(tick) {
                tab.save(&desk.store).unwrap();
                checkpoints.push(desk.store.load(&tab.key()).unwrap().text);
            }
        }
        assert_eq!(checkpoints, ["5", "11"]);
        let tab = &mut desk.tabs[0];
        assert!(!tab.draft_save_due(start + Duration::from_millis(1379)));
        assert!(tab.draft_save_due(start + Duration::from_millis(1380)));
        tab.save(&desk.store).unwrap();
        assert_eq!(desk.store.load(&tab.key()).unwrap().text, "12");
        assert!(!tab.draft_save_due(start + Duration::from_secs(2)));
    }

    #[test]
    fn draft_autosave_does_not_bypass_the_write_retry_delay() {
        let tmp = tempfile::tempdir().unwrap();
        let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let lock = std::fs::File::open(desk.store.directory()).unwrap();
        lock.try_lock().unwrap();
        let now = Instant::now();
        desk.tabs[0].draft.text = "Keep this".into();
        desk.tabs[0].edited = Some(now - Duration::from_secs(1));
        desk.poll();
        drop(lock);
        let tab = &mut desk.tabs[0];
        let retry = tab.edited.unwrap();
        assert!(retry >= now + Duration::from_secs(5));
        assert!(!tab.draft_save_due(now + Duration::from_secs(4)));
        assert!(desk.store.load(&tab.key()).unwrap().text.is_empty());
        assert!(tab.draft_save_due(retry + Duration::from_millis(180)));
        tab.save(&desk.store).unwrap();
        assert_eq!(desk.store.load(&tab.key()).unwrap().text, "Keep this");
    }

    #[test]
    fn root_decision_projection_keeps_the_child_connection_and_rejects_stale_or_foreign_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let local = desk.hosts[0].clone();
        let other = Host {
            profile: Profile::Local {
                socket: tmp.path().join("other"),
            },
            name: "Other".into(),
            self_host_id: None,
        };
        for (host, id, stamp) in [
            (local.clone(), "root", ""),
            (local, "child", "current"),
            (other, "child", "foreign"),
        ] {
            desk.select(host, Some(id.into()), false, false).unwrap();
            let view = &mut desk.tabs.last_mut().unwrap().harness.view;
            view.online = true;
            view.session_id = Some(id.into());
            if id == "child" {
                view.workers = serde_json::from_value(json!([
                    {"session_id":"child","parent_session_id":"lead","status":"waiting"},
                    {"session_id":"lead","parent_session_id":"root","status":"running"}
                ]))
                .unwrap();
                view.decisions.push(crate::harness::Decision {
                    id: "ask:same".into(),
                    stamp: stamp.into(),
                    owner: id.into(),
                    kind: "question".into(),
                    title: "Choose".into(),
                    requester: None,
                    revision: 4,
                    choices: vec!["A".into()],
                    gate_accounts: Vec::new(),
                    blocked: false,
                    questions: vec![],
                    fields: vec![],
                    layout: None,
                    images: vec![],
                    attachments: vec![],
                    draft: None,
                    groupable: false,
                });
            }
        }
        desk.focus(1);
        let visible = desk.state();
        assert_eq!(visible["j"]["decisions"].as_array().unwrap().len(), 1);
        let card = &visible["j"]["decisions"][0];
        assert_eq!(card["owner"], "child");
        assert_eq!(card["source"], desk.tabs[2].token());
        assert_eq!(card["stamp"], "current");
        let mut payload = json!({"kind":"decide","source":desk.tabs[3].token(),
            "votes":[{"stamp":"foreign","id":"ask:same","revision":4,"choice":"A"}]});
        assert!(
            desk.decision_action(&payload)
                .unwrap_err()
                .contains("original")
        );
        payload["source"] = card["source"].clone();
        assert!(
            desk.decision_action(&payload)
                .unwrap_err()
                .contains("current")
        );
        payload["votes"][0]["stamp"] = card["stamp"].clone();
        desk.tabs[2].harness.view.generation += 1;
        assert!(
            desk.decision_action(&payload)
                .unwrap_err()
                .contains("original")
        );
        desk.tabs[2].managed = true;
        assert!(
            desk.state()["j"]["decisions"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn lost_ack_can_be_reviewed_after_reconnect_without_replaying_the_draft() {
        let tmp = tempfile::tempdir().unwrap();
        let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let tab = &mut desk.tabs[0];
        tab.draft.text = "check delivery".into();
        tab.draft.uncertain = true;
        tab.sending = Some(tab.draft.text.clone());
        tab.sync(&desk.store, &desk.rig).unwrap();
        assert!(tab.sending.is_none() && tab.draft.uncertain);
        tab.harness.view.online = true;
        let token = tab.token();
        assert!(
            desk.act(json!({"op":"send","token":token,"arg":{"text":"check delivery"}}))
                .is_err()
        );
        desk.act(json!({"op":"reviewed","token":token})).unwrap();
        assert_eq!(desk.tab().draft.text, "check delivery");
        assert!(!desk.tab().draft.uncertain);
    }

    #[test]
    fn reopening_the_active_personal_chat_keeps_dictation_until_ownership_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let host = Host {
            name: "Fixture".into(),
            profile: Profile::Ssh {
                alias: "fixture".into(),
            },
            self_host_id: None,
        };
        let target = Some("session_chat".to_string());
        desk.select(host.clone(), target.clone(), false, false)
            .unwrap();
        let tab = &mut desk.tabs[desk.active];
        tab.harness.view.online = true;
        tab.harness.view.session_id = target.clone();
        let token = tab.token();
        desk.recording = Some(Recording::fixture(token.clone(), "keep this clip"));
        desk.act(json!({"op":"open", "token":token, "arg":{"id":"session_chat"}}))
            .unwrap();
        assert_eq!(desk.recording.as_ref().unwrap().owner, token);

        // The fixture has no connected server. Rebinding to a managed owner
        // must stop the clip even when the subsequent read-only attach fails.
        assert!(desk.select(host, target, true, false).is_err());
        assert!(desk.tab().managed);
        assert!(desk.recording.is_none());
    }

    #[test]
    fn dictation_stops_stale_send_and_queue_shortcuts_before_dispatch() {
        let tmp = tempfile::tempdir().unwrap();
        let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        let token = desk.tab().token();
        desk.tabs[0].draft.text = "Keep this draft".into();
        for transcribing in [true, false] {
            let view = &mut desk.tabs[0].harness.view;
            view.transcribing = transcribing;
            view.transcript = (!transcribing).then(|| "Spoken".into());
            for event in [
                json!({"op":"send", "token":token, "arg":{"text":"Keep this draft"}}),
                json!({"op":"command","token":token,"arg":{"kind":"interrupt","id":"first"}}),
            ] {
                assert!(desk.act(event).unwrap_err().contains("dictation"));
                assert_eq!(desk.tab().draft.text, "Keep this draft");
                assert!(!desk.tab().draft.uncertain);
            }
        }
    }

    #[test]
    fn managed_tabs_reject_local_actions_before_opening_any_picker_or_recorder() {
        let tmp = tempfile::tempdir().unwrap();
        let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        desk.tabs[0].managed = true;
        let token = desk.tab().token();
        for op in [
            "draft",
            "folder",
            "attach",
            "remove_file",
            "undo_file",
            "park",
            "send",
            "reviewed",
            "voice",
            "workspace",
        ] {
            let error = desk.act(json!({"op":op,"token":token})).unwrap_err();
            assert!(error.contains("read-only"), "{op}");
        }
    }

    #[test]
    fn a_changed_relay_list_never_reuses_a_previous_route_silently() {
        let tmp = tempfile::tempdir().unwrap();
        let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        desk.hosts.push(Host {
            name: "Configured".into(),
            profile: Profile::Iroh {
                target: "fixture".into(),
                relay_urls: vec![],
            },
            self_host_id: Some("expected".into()),
        });
        let token = desk.tab().token();
        let error = desk
            .act(json!({"op":"iroh","token":token,
            "arg":{"target":"fixture","relays":"https://relay.example"}}))
            .unwrap_err();
        assert!(error.contains("relay configuration"));
        assert_eq!(desk.tabs.len(), 1);
    }
}

#[cfg(test)]
mod panes_tests;
