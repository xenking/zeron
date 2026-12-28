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

mod search;
use search::Search;

struct Tab {
    host: Host,
    target: Option<String>,
    managed: bool,
    pending: bool,
    harness: Harness,
    draft: Draft,
    edited: Option<Instant>,
    sending: Option<String>,
    removed: Option<(usize, PathBuf)>,
    workspace: Workspace,
    bound: Option<(u64, String, String, bool)>,
    id: u64,
}
impl Tab {
    fn key(&self) -> String {
        format!(
            "{}:{}",
            self.host.key(),
            self.target.as_deref().unwrap_or_default()
        )
    }
    fn token(&self) -> String {
        format!("{}-{}", self.id, self.harness.view.generation)
    }
    fn save(&mut self, store: &Store) -> Result<(), String> {
        if self.edited.is_some() {
            store
                .save(&self.key(), &self.draft)
                .map_err(|_| "Draft not saved. Check your Zeron Jcode directory.")?;
            self.edited = None;
        }
        Ok(())
    }
    fn end_connection(&mut self) {
        // Only the old worker could acknowledge this write. Keep the durable
        // uncertain flag, text and attachments until the user checks history.
        self.sending = None;
        self.bound = None;
        self.workspace.clear();
    }
    fn connect(&mut self) {
        self.end_connection();
        self.pending = self.target.is_some();
        if self.host.self_host_id.is_some() || self.managed {
            self.harness.connect_bound(
                self.host.profile.clone(),
                self.host.self_host_id.clone(),
                self.managed,
            );
        } else {
            self.harness.connect(self.host.profile.clone());
        }
    }
    fn attach(&mut self) -> Result<(), String> {
        self.pending = false;
        let Some(id) = self.target.as_deref() else {
            return Ok(());
        };
        if let Some(expected) = &self.host.self_host_id {
            self.harness.open_bound(id, expected, self.managed)
        } else {
            self.harness.open(id, self.managed)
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
        if self.pending {
            return self.attach();
        }
        if let Some(id) = &view.session_id {
            if self.target.is_none() {
                let old = self.key();
                self.target = Some(id.clone());
                self.edited = Some(Instant::now());
                store
                    .save(&self.key(), &self.draft)
                    .map_err(|_| "Cannot move draft to new session")?;
                store
                    .save(&old, &Draft::default())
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
                self.bound = None;
                return self.attach();
            }
            let blocked = view.read_only
                || self.managed
                || view.host_id.as_deref().is_some_and(|h| rig.is_checking(h));
            let cwd = view.working_dir.clone().unwrap_or_default();
            let binding = (view.generation, id.clone(), cwd.clone(), blocked);
            if self.bound.as_ref() != Some(&binding) {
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
                "Accepted" | "Queued" | "Delivered" | "Idle" | "Stopped"
            )
        {
            if self.sending.take().as_deref() == Some(&self.draft.text) {
                self.draft.text.clear();
                let finished = std::mem::take(&mut self.draft.files);
                if !self.draft.pinned {
                    self.draft.skill = None;
                }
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

pub(crate) struct Desktop {
    store: Store,
    search: Search,
    hosts: Vec<Host>,
    tabs: Vec<Tab>,
    active: usize,
    next: u64,
    rig: Rig,
    recording: Option<Recording>,
    notice: String,
    dirty: bool,
    jump: u64,
}

impl Desktop {
    pub(crate) fn new(store: Store) -> Result<Self, String> {
        let settings = store
            .settings()
            .map_err(|_| "Check the format and permissions of Zeron Jcode profiles.json")?;
        let rig = (match settings.core {
            Some(base) => Rig::new(&base)?,
            None => Rig::default(),
        })
        .with_executors(settings.seat_routes)?;
        let mut app = Self {
            store,
            search: Search::default(),
            hosts: settings.hosts,
            tabs: vec![],
            active: 0,
            next: 0,
            rig,
            recording: None,
            notice: String::new(),
            dirty: true,
            jump: 0,
        };
        app.select(app.hosts[0].clone(), None, false, false)?;
        Ok(app)
    }
    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    fn focus(&mut self, idx: usize) {
        self.recording = None;
        self.active = idx;
        self.search.clear();
        self.rig.cancel();
        self.dirty = true;
    }
    fn select(
        &mut self,
        host: Host,
        target: Option<String>,
        managed: bool,
        connect: bool,
    ) -> Result<(), String> {
        let key = host.key();
        if let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.host.key() == key && t.target == target)
        {
            self.focus(index);
            let tab = &mut self.tabs[index];
            if managed {
                tab.host.self_host_id = host.self_host_id;
                if !tab.managed {
                    tab.managed = true;
                    tab.workspace.clear();
                    tab.bound = None;
                    if tab.harness.view.online {
                        return tab.attach();
                    }
                }
            }
            if connect && !tab.harness.view.online && tab.harness.view.status != "Connecting" {
                tab.connect()
            }
            return Ok(());
        }
        self.next += 1;
        let mut tab = Tab {
            host,
            target,
            managed,
            pending: false,
            harness: Harness::default(),
            workspace: Workspace::default(),
            draft: Draft::default(),
            edited: None,
            sending: None,
            removed: None,
            bound: None,
            id: self.next,
        };
        tab.draft = self
            .store
            .load(&tab.key())
            .map_err(|_| "Cannot read the private draft. Check its permissions.")?;
        if connect {
            tab.connect();
        }
        self.tabs.push(tab);
        self.focus(self.tabs.len() - 1);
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
        let rig_changed = self.rig.poll();
        dirty |= rig_changed;
        if let Some((identity, id)) = self.rig.take_open() {
            if let Err(error) = self.seat(identity, id) {
                self.notice = error;
            }
            dirty = true;
        }
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let changed = tab.harness.poll();
            if (changed || rig_changed)
                && let Some(id) = &tab.harness.view.host_id
            {
                self.rig.watch_host(id);
            }
            if changed || rig_changed {
                if let Err(error) = tab.sync(&self.store, &self.rig) {
                    self.notice = error;
                }
                if i == self.active
                    && (!tab.harness.view.online || tab.managed || tab.harness.view.read_only)
                {
                    self.recording = None;
                }
                dirty = true;
            }
            dirty |= tab.workspace.poll();
            if tab
                .edited
                .is_some_and(|e| e.elapsed() > Duration::from_millis(180))
            {
                if let Err(error) = tab.save(&self.store) {
                    self.notice = error;
                    tab.edited = Some(Instant::now());
                    dirty = true;
                }
            }
        }
        dirty | self.search.poll(&self.tabs)
    }
    // Walk only server-reported ancestry on this route, including missing catalogue parents.
    fn root(&self, tab: &Tab) -> Option<String> {
        let id = tab.target.as_deref()?;
        if tab.managed || !tab.harness.view.online {
            return Some(id.into());
        }
        let key = tab.host.key();
        let mut parents = std::collections::HashMap::new();
        for t in &self.tabs {
            let v = &t.harness.view;
            if t.managed || !v.online || t.host.key() != key {
                continue;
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
    pub(crate) fn state(&self) -> Value {
        let tab = self.tab();
        let mut catalog = &tab.harness.view.catalog;
        if catalog.is_empty() && tab.harness.view.online {
            if let Some(other) = self.tabs.iter().find(|t| {
                t.host.key() == tab.host.key()
                    && t.harness.view.online
                    && !t.harness.view.catalog.is_empty()
            }) {
                catalog = &other.harness.view.catalog;
            }
        }
        let mut groups: Vec<Vec<&Tab>> = Vec::new();
        let mut indices = std::collections::HashMap::new();
        for t in &self.tabs {
            let key = (t.host.key(), self.root(t), t.managed);
            let index = *indices.entry(key).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[index].push(t);
        }
        let tabs=groups.iter().map(|group|{
            let t=group.iter().find(|t|t.id==tab.id).copied().unwrap_or(group[0]);
            let view=&t.harness.view;
            let title=if view.online {t.target.as_ref().and_then(|id|view.catalog.iter().find(|r|r.id==*id)).map(|r|r.title.as_str()).or(t.target.as_deref()).unwrap_or("New chat")}else{"Offline"};
            let waiting=group.iter().map(|g|g.harness.view.decisions.len()).sum::<usize>();
            json!({"id":t.id,"title":title,"name":t.host.name,"waiting":waiting,"running":group.iter().any(|g|g.harness.view.running)})
        }).collect::<Vec<_>>();
        let workspace_tokens = self
            .tabs
            .iter()
            .filter(|t| t.harness.view.online && !t.managed && t.workspace.view.can_browse)
            .map(Tab::token)
            .collect::<Vec<_>>();
        let root = self.root(tab).filter(|id| Some(id) != tab.target.as_ref());
        let mut harness = serde_json::to_value(&tab.harness.view).expect("serializable harness");
        if tab.managed
            && tab.harness.view.online
            && !matches!(tab.host.profile, Profile::Private { .. })
        {
            harness["catalog"] = json!(catalog);
        }
        json!({"workspace_tokens":workspace_tokens,"root":root,"search":self.search.view(),"bookmark_key":tab.key(),"token":tab.token(),"id":tab.id,"name":tab.host.name,"tabs":tabs,
            "hosts":self.hosts.iter().map(|h|&h.name).collect::<Vec<_>>(),"j":harness,
            "can_undo":tab.removed.is_some(),"managed":tab.managed,"draft":tab.draft,"rig":self.rig.view(),"workspace":tab.workspace.view,
            "notice":self.notice,"recording":self.recording.is_some(),"jump":self.jump})
    }
    fn act(&mut self, event: Value) -> Result<(), String> {
        if event["token"].as_str() != Some(self.tab().token().as_str()) {
            return Err("View changed. Please try again.".into());
        }
        let op = event["op"].as_str().ok_or("Unknown action")?;
        let arg = &event["arg"];
        let text = |key: &str| arg[key].as_str().unwrap_or_default();
        let num = |key: &str| arg[key].as_u64().unwrap_or(0);
        let tab = &mut self.tabs[self.active];
        if op != "draft" {
            self.dirty = true;
            self.notice.clear();
        }
        if (tab.managed || tab.harness.view.read_only)
            && matches!(
                op,
                "draft"
                    | "folder"
                    | "attach"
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
            && matches!(op, "send" | "workspace" | "command" | "voice")
            && tab
                .harness
                .view
                .host_id
                .as_deref()
                .is_some_and(|h| self.rig.is_checking(h))
        {
            return Err("Checking managed session ownership. Try again shortly.".into());
        }
        if tab.draft.uncertain && matches!(op, "attach" | "remove_file" | "undo_file" | "park") {
            return Err("Review delivery before changing attachments.".into());
        }
        match op {
            "connect" => {
                self.recording = None;
                tab.connect();
            }
            "disconnect" => {
                tab.harness.disconnect();
                tab.end_connection();
                self.recording = None;
            }
            "host" => {
                let h = self
                    .hosts
                    .get((num("index") as usize).wrapping_sub(1))
                    .ok_or("No such profile")?
                    .clone();
                self.select(h, None, false, true)?;
            }
            "iroh" => {
                let target = text("target").trim();
                if target.is_empty() {
                    return Err("Enter a Jcode endpoint ID or ticket.".into());
                }
                let host = Host {
                    name: format!("Iroh {}", self.hosts.len()),
                    profile: Profile::Iroh {
                        target: target.to_owned(),
                        relay_urls: text("relays")
                            .split_whitespace()
                            .map(str::to_owned)
                            .collect(),
                    },
                    self_host_id: None,
                };
                let host = if let Some(known) = self.hosts.iter().find(|h| h.key() == host.key()) {
                    if let (
                        Profile::Iroh {
                            relay_urls: saved, ..
                        },
                        Profile::Iroh {
                            relay_urls: requested,
                            ..
                        },
                    ) = (&known.profile, &host.profile)
                        && saved != requested
                    {
                        return Err("This endpoint has a different relay configuration. Select its existing host or update the profile before reconnecting.".into());
                    }
                    // Do not drop the profile's expected self_host_id when reusing an endpoint.
                    known.clone()
                } else {
                    self.hosts.push(host.clone());
                    host
                };
                self.select(host, None, false, true)?;
            }
            "tab" => {
                let i = self
                    .tabs
                    .iter()
                    .position(|t| t.id == num("id"))
                    .ok_or("Tab closed")?;
                self.focus(i);
            }
            "close" => {
                tab.save(&self.store)?;
                if let Some((_, file)) = tab.removed.take() {
                    self.store.discard(&file);
                }
                tab.harness.close();
                self.tabs.remove(self.active);
                if self.tabs.is_empty() {
                    self.select(self.hosts[0].clone(), None, false, false)?;
                }
                self.focus(self.active.min(self.tabs.len() - 1));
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
                let host = tab.host.clone();
                if matches!(host.profile, Profile::Private { .. }) {
                    return Err("Return to your main host to open other sessions.".into());
                }
                let managed = tab
                    .harness
                    .view
                    .host_id
                    .as_ref()
                    .is_some_and(|h| self.rig.managed().contains(&(h.clone(), id.to_owned())));
                self.select(host, (op == "open").then(|| id.to_owned()), managed, true)?;
            }
            "draft" => {
                tab.draft.text = text("text").into();
                tab.draft.cwd = text("cwd").into();
                tab.draft.mode = text("mode").into();
                tab.draft.skill = arg["skill"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned);
                tab.draft.pinned = arg["pinned"].as_bool().unwrap_or(false);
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
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    for file in files {
                        let staged=self.store.stage(&file,&tab.draft.files).map_err(|_|"Cannot attach. Choose regular files up to 16 MiB each and 32 MiB total.")?;
                        tab.draft.files.push(staged);
                        tab.edited = Some(Instant::now());
                    }
                }
            }
            "remove_file" => {
                if let Some(i) = tab
                    .draft
                    .files
                    .iter()
                    .position(|p| p == std::path::Path::new(text("path")))
                {
                    let file = tab.draft.files.remove(i);
                    tab.edited = Some(Instant::now());
                    tab.save(&self.store)?;
                    if let Some((_, old)) = tab.removed.replace((i, file)) {
                        self.store.discard(&old);
                    }
                }
            }
            "undo_file" => {
                if let Some((index, file)) = tab.removed.take() {
                    tab.draft
                        .files
                        .insert(index.min(tab.draft.files.len()), file);
                    tab.edited = Some(Instant::now());
                }
            }
            "park" => {
                std::mem::swap(&mut tab.draft.text, &mut tab.draft.parked);
                tab.edited = Some(Instant::now());
            }
            "send" => {
                if tab.draft.uncertain {
                    return Err("Review delivery before submitting again.".into());
                }
                if tab.draft.text.trim().is_empty() && tab.draft.files.is_empty() {
                    return Err("Enter a message or attach a file".into());
                }
                if tab.draft.text.trim_start().starts_with('/') {
                    return Err("Unsupported slash command. Use the command menu or select a skill with Tab.".into());
                }
                if text("text") != tab.draft.text {
                    return Err("Draft changed. Review before sending.".into());
                }
                if tab.target.is_some() && tab.harness.view.session_id != tab.target {
                    return Err("Wait for the existing session to attach.".into());
                }
                tab.draft.uncertain = true;
                tab.edited = Some(Instant::now());
                tab.save(&self.store)?;
                let command = Command::Compose {
                    text: tab.draft.text.clone(),
                    files: tab.draft.files.clone(),
                    skill: tab.draft.skill.clone(),
                    mode: if tab.draft.mode.is_empty() {
                        "send".into()
                    } else {
                        tab.draft.mode.clone()
                    },
                    working_dir: Some(tab.draft.cwd.clone()),
                };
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
            "voice" => match text("action") {
                "record"
                    if tab.harness.view.online
                        && tab
                            .harness
                            .view
                            .capabilities
                            .iter()
                            .any(|s| s == "transcribe_v1") =>
                {
                    self.recording = Some(Recording::start().map_err(|e| e.to_string())?);
                }
                "finish" => {
                    let wav = self
                        .recording
                        .take()
                        .ok_or("Not recording")?
                        .finish()
                        .map_err(|e| e.to_string())?;
                    tab.harness.dispatch(Command::Transcribe { wav })?;
                }
                "cancel" => self.recording = None,
                _ => return Err("Dictation is unavailable on this host.".into()),
            },
            "command" => {
                let command: Command = serde_json::from_value(arg.clone())
                    .map_err(|_| "Unsupported Jcode operation")?;
                if matches!(
                    command,
                    Command::Compose { .. }
                        | Command::Send { .. }
                        | Command::New { .. }
                        | Command::Transcribe { .. }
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
                tab.harness.dispatch(command)?;
            }
            "rig" => match text("action") {
                "show" => self.rig.show(text("value")),
                "click" => self.rig.click(text("id")),
                "confirm" => self.rig.confirm(text("id"), text("value")),
                "cancel" => self.rig.cancel(),
                _ => return Err("Unknown Core action".into()),
            },
            "workspace" => {
                if !tab.harness.view.online {
                    return Err("Workspace unavailable".into());
                }
                if text("action") == "save"
                    && arg.get("path").is_some()
                    && (text("path") != tab.workspace.view.path
                        || arg["revision"].as_u64()
                            != Some(u64::from(tab.workspace.view.document_revision)))
                {
                    return Err("The document changed. Reopen it before saving.".into());
                }
                if text("action") == "turn_diff" {
                    tab.workspace.turn_diff(
                        text("value"),
                        tab.harness
                            .view
                            .rows
                            .iter()
                            .map(|r| (r.id.as_str(), r.role.as_str(), r.text.as_str())),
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
        for tab in &mut self.tabs {
            let _ = tab.save(&self.store);
            if let Some((_, file)) = tab.removed.take() {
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

pub fn install(cx: &mut WindowContext, host: &ScriptHost, store: Store) -> Result<(), String> {
    let app = Rc::new(RefCell::new(Desktop::new(store)?));
    let shared = host.shared(
        "astra",
        Lua::from_json(&app.borrow().state().to_string()).ok_or("Cannot publish initial view")?,
    );
    let immediate = shared.clone();
    let listener = Rc::downgrade(&app);
    host.action("astra", move |payload| {
        let Some(app) = listener.upgrade() else {
            return;
        };
        let mut desk = app.borrow_mut();
        let token = desk.tab().token();
        let event = serde_json::from_str(&payload.to_json()).unwrap_or_default();
        if let Err(err) = desk.act(event) {
            desk.notice = err;
            desk.dirty = true;
        }
        // Publish a new binding before the next gesture. Otherwise a rapid
        // second click carries the previous generation until the timer fires.
        if desk.tab().token() != token {
            let value = Lua::from_json(&desk.state().to_string());
            drop(desk);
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
            if desk.poll() {
                let data = desk.state();
                drop(desk);
                if let Some(value) = Lua::from_json(&data.to_string()) {
                    shared.set(value);
                }
            }
        }
    });
    cx.on_closed(move || drop(app));
    Ok(())
}

#[cfg(test)]
mod acceptance;

#[cfg(test)]
mod guard_tests {
    use super::*;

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
