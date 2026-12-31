//! The Zeron split tree owns geometry. Store its stable leaf IDs, order and
//! the focused leaf next to the private drafts. Restore all leaves before dialing.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Serialize, Deserialize, Default, PartialEq)]
pub(super) struct Layout {
    tabs: Vec<Slot>,
    focus: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    closed: Vec<shared_tabs::Closed>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_orders: Vec<String>,
}
#[derive(Serialize, Deserialize, PartialEq)]
struct Slot {
    pane: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared: Option<shared_tabs::Mark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    requested: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_title: Option<String>,
    host: String,
    identity: Option<String>,
    target: Option<String>,
    managed: bool,
    #[serde(default)]
    focused_on_host: bool,
    #[serde(default)]
    full_history: bool,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    trace: Value,
}

impl Tab {
    pub(super) fn draft_title(&self) -> &str {
        std::path::Path::new(&self.draft.cwd)
            .file_name()
            .and_then(|v| v.to_str())
            .or_else(|| {
                self.draft
                    .text
                    .lines()
                    .next()
                    .map(|s| s.split("[#draft-").next().unwrap_or("").trim())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("New chat")
    }
}
impl Desktop {
    pub(super) fn restore_layout(&mut self) -> Result<(), String> {
        let prior: Layout = self
            .store
            .read_layout()
            .map_err(|_| "Cannot read private window layout")?;
        let mut seen = HashSet::new();
        for slot in &prior.tabs {
            if uuid::Uuid::parse_str(&slot.pane).is_err() || !seen.insert(&slot.pane) {
                continue;
            }
            let Some(mut host) = self.hosts.iter().find(|h| h.key() == slot.host).cloned() else {
                continue;
            };
            if let Some(saved) = &slot.identity {
                if host.self_host_id.as_ref().is_some_and(|id| id != saved) {
                    continue;
                }
                host.self_host_id = Some(saved.clone());
            }
            if let Some(id) = &slot.target
                && (id.is_empty()
                    || self
                        .tabs
                        .iter()
                        .any(|t| t.host.key() == slot.host && t.target == slot.target))
            {
                continue;
            }
            self.insert(
                host,
                slot.target.clone(),
                slot.managed,
                false,
                slot.pane.clone(),
            )?;
            self.tabs[self.active].sharing.mark = slot.shared.clone();
            self.tabs[self.active].sharing.requested = slot.requested.clone();
            if slot.identity.is_none()
                && (slot.shared.is_none() || self.tabs[self.active].host.self_host_id.is_some())
            {
                self.tabs[self.active].protect_unbound_compose();
            }
            self.tabs[self.active].sharing.last_title = slot.last_title.clone();
            self.tabs[self.active].harness.full_history = slot.full_history;
            self.tabs[self.active].trace.restore(&slot.trace);
        }
        // insert() gives focus to each leaf during reconstruction. Restore
        // per-machine focus only after the complete set has been validated.
        for slot in prior.tabs.iter().filter(|s| s.focused_on_host) {
            if self
                .tabs
                .iter()
                .any(|t| t.pane == slot.pane && t.host.key() == slot.host)
            {
                self.host_focus.insert(slot.host.clone(), slot.pane.clone());
            }
        }
        self.shared.closed = prior.closed.clone();
        self.shared.resume_orders(&prior.pending_orders);
        self.layout = prior;
        if let Some(i) = self.tabs.iter().position(|t| t.pane == self.layout.focus) {
            self.focus(i);
        }
        if self.tabs.is_empty() {
            let host = self.default_host()?;
            self.select(host.clone(), None, false, false)?;
            // Import a pre-0.3 new-chat draft once, without altering the old profile.
            if self.layout.tabs.is_empty() {
                let mut old = self
                    .store
                    .load(&format!("{}:", host.key()))
                    .map_err(|_| "Cannot read earlier draft")?;
                if old.base.take().is_some() {
                    self.tabs[0].draft = old;
                    self.tabs[0].protect_unbound_compose();
                    self.tabs[0].edited = Some(Instant::now());
                    self.tabs[0].save(&self.store)?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn save_layout(&mut self) -> Result<(), String> {
        if self.tabs.is_empty() {
            return Ok(());
        }
        let next = Layout {
            tabs: self
                .tabs
                .iter()
                .filter(|t| !matches!(t.host.profile, Profile::Private { .. }))
                .map(|t| {
                    let host = t.host.key();
                    Slot {
                        pane: t.pane.clone(),
                        shared: t.sharing.mark.clone(),
                        requested: t.sharing.requested.clone(),
                        last_title: if t.managed || t.harness.view.read_only || t.target.is_none() {
                            None
                        } else {
                            t.sharing.last_title.clone()
                        },
                        focused_on_host: self.host_focus.get(&host) == Some(&t.pane),
                        host,
                        identity: t
                            .host
                            .self_host_id
                            .clone()
                            .or_else(|| t.harness.view.host_id.clone()),
                        target: t.target.clone(),
                        managed: t.managed,
                        full_history: t.harness.full_history,
                        trace: t.trace.bookmark(),
                    }
                })
                .collect(),
            focus: self.tab().pane.clone(),
            closed: self.shared.closed.clone(),
            pending_orders: self.shared.pending_orders(),
        };
        if self.layout != next {
            self.store
                .write_layout(&self.layout, &next)
                .map_err(|e| format!("Window layout not saved. {e}"))?;
            self.layout = next;
        }
        Ok(())
    }
    pub(super) fn peers(&self) -> Value {
        let mut peers = serde_json::Map::new();
        for t in &self.tabs {
            if t.id == self.tab().id
                || !self.visible.contains(&t.pane)
                || t.host.session_scope() != self.tab().host.session_scope()
            {
                continue;
            }
            let v = &t.harness.view;
            let online = v.online && t.target == v.session_id;
            let mut view = if online {
                json!({"rows":v.rows,"running":v.running,"model":v.model,"clean":v.clean,"session_id":v.session_id})
            } else {
                json!({"rows":[]})
            };
            display::project(&mut view, false);
            let question = if online && !t.managed && !v.read_only {
                v.decisions.first().map(|d| {
                    d.questions
                        .first()
                        .map(|q| q.question.as_str())
                        .unwrap_or(d.title.as_str())
                })
            } else {
                None
            };
            // Rendering an unfocused draft needs labels, never staged paths.
            let (_, active_files) = media::wire(&t.draft).unwrap_or_default();
            let files: Vec<_> = active_files
                .iter()
                .filter_map(|path| path.file_name()?.to_str())
                .collect();
            peers.insert(
                t.pane.clone(),
                json!({
                    "online":online, "view":view, "folders":t.folder_view(),
                    "bookmark":t.key(), "text":media::plain(&t.draft), "cwd":t.draft.cwd,
                    "files":files, "question":question,
                    "waiting":if online { v.decisions.len() } else { 0 },
                    "token":t.token(),
                }),
            );
        }
        Value::Object(peers)
    }
}
