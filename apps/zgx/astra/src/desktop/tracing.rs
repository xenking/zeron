//! Route a trace to the selected pane. The journal stays with its producer.
//! The independent shared value lets replay update without publishing the
//! transcript, refocusing the editor or writing a layout every frame.
use super::*;
use crate::trace::{Journal, TraceState};

#[derive(Default)]
pub(super) struct Pane {
    pub(super) chat: TraceState,
    pub(super) flow: TraceState,
    pub(super) open: bool,
    inline: bool,
    flow_key: Option<String>,
    pub(super) viewing_flow: bool,
    pub(super) return_flow: Option<u64>,
    return_chat: Option<u64>,
    suspended: bool,
    changed: bool,
    last_tick: Option<Instant>,
    jump: Option<Value>,
    can_resume: bool,
    pub(super) notice: Option<String>,
}

impl Pane {
    pub(super) fn bookmark(&self) -> Value {
        if !self.open && self.flow_key.is_none() {
            return Value::Null;
        }
        json!({
            "open": self.open, "inline":self.inline, "chat":self.chat.bookmark(),
            "flow_ref": self.flow_key, "flow": self.flow_key.as_ref().map(|_|self.flow.bookmark()),
        })
    }
    pub(super) fn restore(&mut self, value: &Value) {
        *self = Self::default();
        self.open = value["open"] == true;
        self.chat.restore(&value["chat"]);
        self.inline = value["inline"] == true && self.chat.turn.is_some();
        self.flow_key = value["flow_ref"]
            .as_str()
            .filter(|s| {
                s.len() == 67
                    && s.starts_with("wf.")
                    && s[3..].bytes().all(|b| b.is_ascii_hexdigit())
            })
            .map(str::to_owned);
        if self.flow_key.is_some() {
            self.flow.restore(&value["flow"]);
        }
    }
    pub(super) fn detach(&mut self) {
        // Drop the replay snapshot and private search text on a route change.
        if self.open {
            self.chat.restore(&self.chat.bookmark());
            self.inline = false;
        } else {
            self.chat = TraceState::default();
        }
        self.jump = None;
        self.can_resume = false;
        self.notice = None;
    }
    pub(super) fn blur(&mut self, journal: &Journal, flow: Option<&Journal>) {
        if self.chat.playing() {
            self.chat.action(journal, &json!({"action":"pause"}));
        }
        if let Some(flow) = flow
            && self.flow.playing()
        {
            self.flow.action(flow, &json!({"action":"pause"}));
        }
        self.jump = None;
    }
    pub(super) fn close_flow(&mut self) {
        self.viewing_flow = false;
        self.flow_key = None;
        self.flow = TraceState::default();
    }
}

impl Tab {
    fn trace_ready(&self) -> bool {
        let v = &self.harness.view;
        v.online && v.session_id.is_some() && v.session_id == self.target
    }
    fn trace_jump(&mut self, arg: &Value) -> Result<(), String> {
        let v = &self.harness.view;
        let target = self
            .trace
            .chat
            .selected(&v.trace)
            .filter(|t| Some(t.id.as_str()) == arg["id"].as_str())
            .ok_or("Select a recorded event in Live first.")?;
        let kind = arg["action"].as_str().unwrap_or_default();
        let id = target
            .row_id
            .as_deref()
            .ok_or("No message is linked to this event.")?;
        let row = v.rows.iter().find(|row| row.id == id);
        if kind != "message" {
            if v.clean
                || target.call_id.is_none()
                || !row.is_some_and(|r| {
                    r.role == "tool" && r.trace_call_id() == target.call_id.as_deref()
                })
            {
                return Err("This result is unavailable in the current history.".into());
            }
            if kind == "turn_diff"
                && (!target.turn_diff
                    || self.managed
                    || v.session_id.as_deref() != Some(self.workspace.view.session.as_str()))
            {
                return Err("This turn has no accessible recorded diff.".into());
            }
        } else if row.is_none() && !v.earlier {
            return Err("Message is outside the available history.".into());
        }
        self.trace.jump = Some(json!({"kind":kind,"row":id,"call":target.call_id}));
        // Only a jump from the timeline has a destination to return to.
        // Closing the inspector is not a jump, even if a turn is selected.
        self.trace.can_resume = true;
        self.trace.open = false;
        Ok(())
    }
}

impl Desktop {
    pub(super) fn active_flow(&self) -> Option<&crate::rig::WorkflowTrace> {
        let pane = &self.tab().trace;
        self.rig
            .workflow()
            .filter(|w| pane.viewing_flow && pane.flow_key.as_deref() == Some(w.scope()))
    }
    pub(super) fn bind_flow(&mut self) {
        // A late response can only open in the pane that requested it.
        let Some(key) = self.rig.workflow_ref() else {
            return;
        };
        if self.rig_origin.as_deref() != Some(&self.tab().token()) {
            return;
        }
        let pane = &mut self.tabs[self.active].trace;
        if pane.viewing_flow && pane.flow_key.as_ref() == Some(&key) {
            return;
        }
        if pane.flow_key.as_ref() != Some(&key) {
            pane.flow = TraceState::default();
            pane.flow_key = Some(key);
        }
        pane.viewing_flow = true;
        pane.changed = true;
        pane.notice = None;
        self.rig_origin = None;
    }
    pub(super) fn trace_page(&self) -> Value {
        let tab = self.tab();
        let p = &tab.trace;
        let v = &tab.harness.view;
        let flow = self.active_flow();
        let mut out = json!({"token":tab.token(),"open":false,"suspended":p.suspended,"jump":p.jump,"notice":p.notice,
            "return_flow":p.return_flow.is_some()||(!p.viewing_flow && p.flow_key.is_some()),
            "return_chat":p.return_chat.is_some(),
            "resume":!p.open && p.can_resume && tab.trace_ready(),
            "resume_session":p.chat.turn.is_none(),
        });
        if let Some(w) = flow {
            let state = p.flow.project(&w.journal);
            out["open"] = json!(true);
            out["scope"] = json!(w.scope());
            out["mode"] = json!("workflow");
            if state["replay"]["active"] == true {
                // Only stable identity belongs to a historical frame.
                out["workflow"] = json!({"name":w.summary["name"],"version":w.summary["version"],
                    "rig":w.summary["rig"],"instance":w.summary["instance"],"host":w.summary["host"]});
            } else {
                out["workflow"] = w.summary.clone();
                if let Some(t) = p.flow.selected(&w.journal) {
                    out["links"] = w.links(&t.id);
                }
            }
            if !self.rig.view().notice.is_empty() {
                out["notice"] = json!(crate::trace::safe(&self.rig.view().notice, 512));
            }
            out["data"] = state;
        } else if p.open {
            out["open"] = json!(true);
            out["mode"] = json!(if p.chat.turn.is_some() {
                "turn"
            } else {
                "session"
            });
            out["host"] = json!(crate::trace::safe(&tab.host.name, 128));
            out["name"] = json!(
                v.catalog
                    .iter()
                    .find(|r| Some(&r.id) == v.session_id.as_ref())
                    .map(|r| crate::trace::safe(&r.title, 128))
                    .filter(|s| !s.is_empty() && Some(s) != v.session_id.as_ref())
                    .or_else(|| self
                        .rig
                        .role(v.host_id.as_deref()?, v.session_id.as_deref()?)
                        .map(crate::rig::SessionRole::trace_name)
                        .filter(|s| !s.is_empty()))
                    .unwrap_or_else(|| "Session".into())
            );
            if !tab.trace_ready() {
                out["status"] = json!(if v.status == "Connecting" || v.online {
                    "loading"
                } else {
                    "offline"
                });
            } else {
                let state = p.chat.project(&v.trace);
                let inline = p.inline
                    && p.chat.turn.is_some()
                    && v.rows.iter().any(|r| {
                        r.trace
                            .as_ref()
                            .is_some_and(|t| t["turn"].as_str() == p.chat.turn.as_deref())
                    });
                out["inline"] = json!(inline);
                out["earlier"] = json!(v.earlier && state["replay"]["active"] != true);
                out["data"] = state;
            }
        }
        out
    }

    pub(super) fn trace_update(&mut self, refresh: bool) -> Option<Lua> {
        let w = self.rig.workflow();
        let tab = &mut self.tabs[self.active];
        let ready = tab.trace_ready();
        let p = &mut tab.trace;
        let mut update = std::mem::take(&mut p.changed);
        if !p.suspended
            && p.last_tick
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(80))
        {
            p.last_tick = Some(Instant::now());
            if let Some(w) =
                w.filter(|w| p.viewing_flow && Some(w.scope()) == p.flow_key.as_deref())
            {
                update |= p.flow.tick(&w.journal);
            } else if p.open && ready {
                update |= p.chat.tick(&tab.harness.view.trace);
            }
        }
        if !update && !refresh {
            return None;
        }
        let data = self.trace_page();
        self.tabs[self.active].trace.jump = None;
        Lua::from_json(&data.to_string())
    }

    pub(super) fn trace_action(&mut self, arg: &Value) -> Result<(), String> {
        let action = arg["action"].as_str().ok_or("Missing trace action.")?;
        let tab = &mut self.tabs[self.active];
        tab.trace.changed = true;
        tab.trace.notice = None;
        match action {
            "visibility" => {
                tab.trace.suspended = arg["value"] == false;
                if tab.trace.suspended {
                    tab.trace.blur(
                        &tab.harness.view.trace,
                        self.rig.workflow().map(|w| &w.journal),
                    );
                }
                return Ok(());
            }
            "return_chat" | "return_flow" => {
                let from = if action == "return_flow" {
                    tab.trace.return_flow
                } else {
                    tab.trace.return_chat
                };
                if let Some(id) = from {
                    let previous = self
                        .tabs
                        .iter()
                        .position(|t| t.id == id)
                        .ok_or("The previous pane was closed.")?;
                    self.tabs[self.active].trace.return_flow = None;
                    self.tabs[self.active].trace.return_chat = None;
                    self.focus(previous);
                }
                if action == "return_flow" {
                    let reference = self
                        .tab()
                        .trace
                        .flow_key
                        .clone()
                        .ok_or("Workflow is no longer available.")?;
                    self.rig.restore_workflow(&reference)?;
                    self.rig_origin = Some(self.tab().token());
                    self.dirty = true;
                }
                return Ok(());
            }
            "workflow" if tab.managed && tab.trace_ready() => {
                let v = &tab.harness.view;
                self.rig.trace_for_seat(
                    v.host_id.as_deref().ok_or("Host is not verified.")?,
                    v.session_id.as_deref().ok_or("Session is not attached.")?,
                )?;
                self.rig_origin = Some(tab.token());
                self.dirty = true;
                return Ok(());
            }
            _ => {}
        }
        if let Some(scope) = arg["scope"].as_str() {
            let w = self
                .rig
                .workflow()
                .filter(|w| {
                    w.scope() == scope
                        && tab.trace.viewing_flow
                        && tab.trace.flow_key.as_deref() == Some(scope)
                })
                .ok_or("The workflow has changed. Open Trace again.")?;
            match action {
                "close" | "refresh" => {
                    self.rig.workflow_action(
                        scope,
                        "",
                        if action == "close" { "back" } else { "refresh" },
                    )?;
                    if action == "close" {
                        self.rig_origin = None;
                        tab.trace.close_flow();
                    }
                    self.dirty = true;
                }
                "open_session" | "fleet" => {
                    let t = tab
                        .trace
                        .flow
                        .selected(&w.journal)
                        .filter(|t| Some(t.id.as_str()) == arg["id"].as_str())
                        .ok_or("Select a current workflow attempt.")?;
                    self.rig.workflow_action(
                        scope,
                        &t.id,
                        if action == "open_session" {
                            "session"
                        } else {
                            "fleet"
                        },
                    )?;
                    // Remain on the selected attempt until the seat is revalidated.
                    self.rig_origin = Some(tab.token());
                    self.dirty = true;
                }
                _ => {
                    tab.trace.flow.action(&w.journal, arg);
                }
            }
        } else if self.active_flow().is_some() {
            return Err("Close the current workflow before selecting another trace.".into());
        } else {
            let tab = &mut self.tabs[self.active];
            if action == "close" {
                tab.trace.blur(&tab.harness.view.trace, None);
                tab.trace.open = false;
                tab.trace.can_resume = false;
                tab.trace.inline = false;
            } else if !tab.trace_ready() {
                return Err("Connect this session to see its trace.".into());
            } else {
                let v = &tab.harness.view;
                let p = &mut tab.trace;
                match action {
                    "open_turn" => {
                        let id = arg["id"].as_str().ok_or("Select a turn.")?;
                        if !v
                            .rows
                            .iter()
                            .any(|r| r.trace.as_ref().is_some_and(|t| t["turn"] == id))
                            || v.trace
                                .span(id)
                                .is_none_or(|s| s.kind != crate::trace::Kind::Turn)
                        {
                            return Err("Turn is no longer in this history.".into());
                        }
                        if p.chat.turn.as_deref() != Some(id) {
                            p.chat.open_turn(&v.trace, id);
                        }
                        p.open = true;
                        p.inline = arg["inline"] == true;
                    }
                    "open_session" if arg.get("id").is_none() => {
                        p.chat.action(&v.trace, &json!({"action":"session"}));
                        p.open = true;
                        p.inline = false;
                    }
                    "resume" => {
                        p.open = true;
                        p.inline = false;
                    }
                    _ if !p.open => return Err("Trace is closed.".into()),
                    "expand" => p.inline = false,
                    "inline" => p.inline = p.chat.turn.is_some(),
                    "turn" | "session" => {
                        p.chat.action(&v.trace, arg);
                        p.inline = false;
                    }
                    "message" | "result" | "turn_diff" => tab.trace_jump(arg)?,
                    "open_session" => {
                        let t = p
                            .chat
                            .selected(&v.trace)
                            .filter(|t| arg["id"] == t.id)
                            .ok_or("Select a linked session in Live first.")?;
                        let id = t.session_id.ok_or("No linked session.")?;
                        if tab.managed
                            || !v
                                .catalog
                                .iter()
                                .any(|s| s.id == id && s.parent_id == v.session_id)
                            || matches!(tab.host.profile, Profile::Private { .. })
                            || v.host_id.as_ref().is_some_and(|h| {
                                self.rig.managed().contains(&(h.clone(), id.clone()))
                            })
                        {
                            return Err(
                                "No direct child session on this route. Check Fleet.".into()
                            );
                        }
                        tab.check_direct_route(&self.rig, &id)?;
                        let source = tab.id;
                        let host = tab.host.clone();
                        self.select(host, Some(id), false, true)?;
                        self.tabs[self.active].trace.return_chat = Some(source);
                    }
                    _ => {
                        p.chat.action(&v.trace, arg);
                    }
                }
            }
        }
        if matches!(
            action,
            "open_session"
                | "open_turn"
                | "session"
                | "turn"
                | "close"
                | "resume"
                | "inline"
                | "expand"
                | "select"
                | "dismiss_detail"
                | "toggle"
                | "reveal"
                | "back"
                | "slowest"
                | "expand_all"
                | "status"
                | "blocker"
                | "filter"
                | "fit"
                | "pan"
                | "zoom"
                | "now"
                | "reset"
                | "message"
                | "turn_diff"
                | "result"
        ) {
            self.save_layout()?;
        }
        Ok(())
    }
}
