//! Session-scoped semantic Desktop control. Native gestures and the
//! authenticated socket enter through separate dispatchers.
use super::{Desktop, Profile, Store, Tab};
use jcode_sdk::desktop_control::{
    DesktopAction as Action, DesktopResponse as Reply, DesktopTarget,
    SessionDesktopRequest as Request,
};
use navigation::Navigation;
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Instant;

mod navigation;
mod preferences;
mod socket;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Access {
    #[default]
    Off,
    Suggest,
    Navigation,
    Full,
}

#[derive(PartialEq)]
struct Attachment {
    runtime: (u32, u64),
    host: Option<String>,
    pane: String,
    token: String,
    session: String,
}

impl Attachment {
    fn current(t: &Tab) -> Option<Self> {
        let v = &t.harness.view;
        if t.managed
            || !v.online
            || v.read_only
            || !v.local_owner
            || !t.host.profile.is_local()
            || matches!(t.host.profile, Profile::Private { .. })
        {
            return None;
        }
        let session = v.session_id.as_deref().filter(|s| !s.is_empty())?;
        let host = v.host_id.as_deref();
        if t.target.as_deref() != Some(session)
            || t.host.self_host_id.as_deref() != host
            || host == Some("")
        {
            return None;
        }
        let runtime = t.harness.local_runtime();
        #[cfg(test)]
        let runtime = t.ade.test_runtime.or(runtime);
        Some(Self {
            runtime: runtime?,
            host: host.map(str::to_owned),
            session: session.into(),
            pane: t.pane.clone(),
            token: t.token(),
        })
    }
}

struct Grant {
    bound: Attachment,
    window: String,
    access: Access,
}

struct Offer {
    nav: Navigation,
    id: String,
}

#[derive(Default)]
pub(super) struct Agent {
    grant: Option<Grant>,
    pending: Option<Offer>,
    follow: bool,
    panel: String,
    menus: Vec<String>,
    sidebar: bool,
    expanded: bool,
    modal: bool,
    visible: std::collections::HashSet<String>,
    clean: bool,
    presentation: Option<Value>,
    last: Option<String>,
    #[cfg(test)]
    pub(super) test_runtime: Option<(u32, u64)>,
}

#[derive(Default)]
pub(super) struct Control {
    endpoint: Option<socket::Endpoint>,
    settings: preferences::Settings,
    #[cfg(test)]
    pub(super) socket_dir: Option<std::path::PathBuf>,
}

fn refused(message: &str) -> Reply {
    Reply::Error {
        code: "not_available".into(),
        message: message.into(),
    }
}

impl Agent {
    pub(super) fn in_use(&self) -> bool {
        self.grant.is_some() || self.pending.is_some() || self.presentation.is_some()
    }

    pub(super) fn pause(&mut self) {
        self.presentation = None;
        if self.grant.is_some() {
            self.follow = false;
        }
    }
    fn access(&self) -> Access {
        self.grant.as_ref().map_or(Access::Off, |g| g.access)
    }
    fn proposal(&self) -> Option<&Value> {
        self.pending.as_ref()?.nav.proposal()
    }
    fn publish(&mut self, nav: &Navigation) {
        self.presentation = Some(json!({"id":uuid::Uuid::new_v4().to_string(),"nav":nav}));
    }
    fn offer(&mut self, nav: Navigation) -> Result<Value, String> {
        if self.pending.is_some() {
            return Err("A suggestion is awaiting review.".into());
        }
        self.pending = Some(Offer {
            id: uuid::Uuid::new_v4().to_string(),
            nav,
        });
        Ok(json!({"status":"pending","requires_user":true}))
    }
}

impl Tab {
    pub(super) fn revoke_agent(&mut self) {
        if self.ade.grant.take().is_some() {
            self.workspace.cancel_reveal();
            self.ade.pending = None;
            self.ade.presentation = None;
            self.ade.last = None;
            self.ade.follow = false;
            self.ade.menus.clear();
            self.ade.modal = false;
        }
    }
    fn current_grant(&self) -> Option<&Grant> {
        let grant = self.ade.grant.as_ref()?;
        (Attachment::current(self)? == grant.bound).then_some(grant)
    }
    fn update_grant(&mut self) -> bool {
        if self.ade.grant.is_some() && self.current_grant().is_none() {
            self.revoke_agent();
            return true;
        }
        false
    }
}

impl Desktop {
    fn set_access(&mut self, level: &str) -> Result<(), String> {
        let access = match level {
            "off" => Access::Off,
            "suggest" => Access::Suggest,
            "navigation" => Access::Navigation,
            "full" => Access::Full,
            _ => return Err("Unknown access level.".into()),
        };
        let tab = &mut self.tabs[self.active];
        tab.revoke_agent();
        if access == Access::Off {
            if !self.tabs.iter().any(|t| t.ade.grant.is_some()) {
                self.control.endpoint = None;
            }
            return Ok(());
        }
        if tab
            .harness
            .view
            .host_id
            .as_deref()
            .is_some_and(|h| self.rig.is_checking(h))
        {
            return Err("Verify OpenRig workspace access first.".into());
        }
        let bound =
            Attachment::current(tab).ok_or("Attach a verified local Jcode session first.")?;
        if self.control.endpoint.is_none() {
            #[cfg(test)]
            let listener = self
                .control
                .socket_dir
                .as_deref()
                .map(socket::Endpoint::bind)
                .unwrap_or_else(socket::Endpoint::start);
            #[cfg(not(test))]
            let listener = socket::Endpoint::start();
            self.control.endpoint = Some(listener.map_err(
                |_| "Cannot open the private Jcode Desktop socket. Check its directory.",
            )?);
        }
        tab.ade.grant = Some(Grant {
            bound,
            access,
            window: uuid::Uuid::new_v4().to_string(),
        });
        tab.ade.follow = matches!(access, Access::Navigation | Access::Full);
        Ok(())
    }

    pub(super) fn agent_view(&self) -> Value {
        let tab = self.tab();
        let agent = &tab.ade;
        let granted = tab.current_grant().is_some();
        let settings = self
            .control
            .settings
            .view(if granted { agent.proposal() } else { None });
        let offer = agent.pending.as_ref().filter(|_| granted).map(|p| {
            json!({
                "id":p.id,"label":p.nav.describe(),"preferences":p.nav.proposal().is_some(),
            })
        });
        let available = Attachment::current(tab).is_some()
            && !tab
                .harness
                .view
                .host_id
                .as_deref()
                .is_some_and(|h| self.rig.is_checking(h));
        json!({"granted":granted,"available":granted || available,
            "access":if granted{agent.access()}else{Access::Off},"follow":granted&&agent.follow,
            "pending":offer,"presentation":agent.presentation.as_ref().filter(|_|granted),
            "last":agent.last,"settings":settings,"file":self.store.workspace_file()})
    }

    pub(super) fn agent_ui(&mut self, arg: &Value) -> Result<(), String> {
        let text = |name: &str| arg[name].as_str().unwrap_or_default();
        let op = text("action");
        if op == "observed" {
            let agent = &mut self.tabs[self.active].ade;
            agent.panel = text("panel").to_owned();
            agent.sidebar = arg["sidebar"] == true;
            agent.expanded = arg["expanded"] == true;
            agent.modal = arg["modal"] == true;
            // Only mounted, session-bound popovers. These names can request
            // presentation, never the action of an item inside the popover.
            agent.menus = arg["menus"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|name| {
                    matches!(
                        *name,
                        "Add"
                            | "Modes"
                            | "Skills"
                            | "MCP"
                            | "Context"
                            | "Accounts"
                            | "Effort"
                            | "Speed"
                            | "Model picker"
                    )
                })
                .map(str::to_owned)
                .collect();
            agent.visible = arg["visible"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .take(128)
                .map(str::to_owned)
                .collect();
            agent.clean = arg["clean"] == true;
            return Ok(());
        }
        if op == "preferences" {
            let had_error = self.control.settings.has_error();
            if self.control.settings.observe(&self.store, &arg["values"])? {
                if !had_error && self.control.settings.has_error() {
                    self.diagnostics.event("settings", "failed", None, 1);
                }
                for tab in &mut self.tabs {
                    if tab.ade.proposal().is_some() {
                        tab.ade.pending = None;
                    }
                }
                self.dirty = true;
            }
            return Ok(());
        }
        self.notice.clear();
        self.dirty = true;
        let tab = &mut self.tabs[self.active];
        tab.update_grant();
        let agent = &mut tab.ade;
        match op {
            "access" => return self.set_access(text("value")),
            "reload" => {
                self.control.settings.reload(&self.store);
                if self.control.settings.needs_review() {
                    for tab in &mut self.tabs {
                        if tab.ade.proposal().is_some() {
                            tab.ade.pending = None;
                        }
                    }
                }
            }
            "apply" | "discard" | "undo" => {
                if agent.proposal().is_some()
                    && !agent.pending.as_ref().is_some_and(|p| p.id == text("id"))
                {
                    return Err("Review the current suggestion.".into());
                }
                self.control.settings.decide(
                    &self.store,
                    op,
                    arg["revision"].as_u64().ok_or("Reload settings.")?,
                    agent.proposal(),
                )?;
                if agent.proposal().is_some() {
                    agent.pending = None;
                }
            }
            "ack"
                if agent
                    .presentation
                    .as_ref()
                    .is_some_and(|p| p["id"] == text("id")) =>
            {
                agent.presentation = None;
                if arg["ok"] == false {
                    agent.last = Some("That position is no longer visible.".into());
                }
            }
            "follow" if matches!(agent.access(), Access::Navigation | Access::Full) => {
                agent.follow = arg["enabled"] == true;
                if !agent.follow {
                    agent.presentation = None;
                    tab.workspace.cancel_reveal();
                }
            }
            "show" | "dismiss"
                if agent.grant.is_some()
                    && agent.pending.as_ref().is_some_and(|p| p.id == text("id")) =>
            {
                let offer = agent.pending.take().ok_or("Nothing pending.")?;
                if op == "show" {
                    self.present(offer.nav)?;
                }
            }
            _ => return Err("This control is no longer available.".into()),
        }
        Ok(())
    }

    fn user_is_answering(&self) -> bool {
        let v = &self.tab().harness.view;
        self.tab().ade.modal
            || self.recording.is_some()
            || self.role_voice.is_some()
            || self.rig.view().prompt.is_some()
            || v.transcribing
            || v.transcript.is_some()
            || self
                .tabs
                .iter()
                .any(|t| !t.harness.view.decisions.is_empty() && self.decision_visible(t))
    }

    fn present(&mut self, nav: Navigation) -> Result<Value, String> {
        if self.user_is_answering() {
            return Err("Finish the current request or dictation first.".into());
        }
        let tab = &mut self.tabs[self.active];
        let label = nav.describe();
        match &nav {
            Navigation::Code { path, start, end } => {
                if tab.workspace.view.busy {
                    return Err("Wait for the current editor operation.".into());
                }
                tab.workspace.reveal_code(path, *start, *end)?;
            }
            Navigation::Trace { turn } => {
                let arg = match turn {
                    None => json!({"action":"open_session"}),
                    Some(id) => json!({"action":"open_turn","id":id,"inline":false}),
                };
                self.trace_action(&arg)?;
            }
            Navigation::Draft { text } => {
                if !tab.can_stage_draft()
                    || self.recording.is_some()
                    || tab.ade.access() != Access::Full
                {
                    return Err("The composer is in use. The original draft was preserved.".into());
                }
                tab.draft.text = text.clone();
                tab.edited = Some(Instant::now());
            }
            Navigation::Preference { .. } => {
                return Err("Review the preference in Agent controls.".into());
            }
            _ => tab.ade.publish(&nav),
        }
        self.tabs[self.active].ade.last = Some(label);
        self.dirty = true;
        Ok(json!({"status":"scheduled","sent":false}))
    }

    fn desktop_action(&mut self, pid: u32, request: Request) -> Result<Value, String> {
        let tab = self.tab();
        if tab
            .harness
            .view
            .host_id
            .as_deref()
            .is_some_and(|h| self.rig.is_checking(h))
        {
            return Err("Verify OpenRig workspace access first.".into());
        }
        let grant = tab
            .current_grant()
            .filter(|g| g.bound.runtime.0 == pid && g.bound.session == request.source_session_id)
            .ok_or("No active grant for this session.")?;
        let action = request.request.action;
        let target = DesktopTarget {
            window_id: grant.window.clone(),
            session_id: grant.bound.session.clone(),
        };
        match &action {
            Action::List {} => {
                return Ok(json!({"window_id":target.window_id,"client":"Zeron",
                "sessions":[{"session_id":target.session_id}],"target":target,"access":grant.access}));
            }
            Action::State { target: t }
            | Action::Click { target: t, .. }
            | Action::ExpandTool { target: t, .. }
            | Action::SetComposer { target: t, .. }
            | Action::Search { target: t, .. }
            | Action::Reveal { target: t, .. }
            | Action::PressKey { target: t, .. }
                if *t == target => {}
            _ => return Err("Unavailable for this action, window or session.".into()),
        }
        if matches!(action, Action::State { .. }) {
            let mut state = tab.accessible(&target, &self.control.settings).0;
            if self.user_is_answering() {
                state["panel"]["draft_available"] = json!(false);
                if tab.ade.access() == Access::Full {
                    state["panel"]["menus"] = json!([]);
                }
            }
            return Ok(state);
        }
        if self.user_is_answering() {
            return Err("Finish the current request or dictation first.".into());
        }
        if tab.ade.presentation.is_some() || tab.ade.pending.is_some() {
            return Err("A previous request is still pending.".into());
        }
        let nav = tab.navigation(action, &self.control.settings)?;
        if tab.ade.panel.starts_with("settings:")
            || !tab.ade.follow
            || nav.needs_review()
            || self.active_flow().is_some()
        {
            self.dirty = true;
            return self.tabs[self.active].ade.offer(nav);
        }
        self.present(nav)
    }

    pub(super) fn poll_control(&mut self) -> bool {
        if self.control.endpoint.is_none() {
            return false;
        }
        let mut changed = false;
        for t in &mut self.tabs {
            changed |= t.update_grant();
        }
        if !self.tabs.iter().any(|t| t.ade.grant.is_some()) {
            self.control.endpoint = None;
            return true;
        }
        if let Some(message) = self
            .control
            .endpoint
            .as_ref()
            .and_then(|ep| ep.messages.try_recv().ok())
        {
            let read_only = matches!(
                &message.request.request.action,
                Action::State { .. } | Action::List {}
            );
            let result = if Instant::now() >= message.expiry {
                refused("Desktop request expired.")
            } else {
                match self.desktop_action(message.pid, message.request) {
                    Ok(result) => Reply::Ok { result },
                    Err(error) => refused(&error),
                }
            };
            let ok = matches!(&result, Reply::Ok { .. });
            if !read_only || !ok {
                self.diagnostics
                    .event("ade", if ok { "success" } else { "denied" }, None, 1);
            }
            let _ = message.reply.send(result);
            changed |= self.dirty;
        }
        changed
    }
}

#[cfg(test)]
impl Desktop {
    pub(super) fn bind_agent_test(&mut self, dir: std::path::PathBuf) {
        self.control.socket_dir = Some(dir);
        self.tabs[self.active].ade.test_runtime = Some((std::process::id(), 17));
        self.dirty = true;
    }
    pub(super) fn agent_test_socket(&self) -> Option<std::path::PathBuf> {
        self.control.endpoint.as_ref().map(socket::Endpoint::path)
    }
}
