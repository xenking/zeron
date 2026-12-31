//! Each trusted Jcode host owns its own Zeron document. Opening a second
//! laptop never changes the foreground chat, its selection or its history.
use super::*;
use document::{Document, Row, Stamp};
use jcode_session_types::desktop_state::{DESKTOP_STATE_CAPABILITY, Split};
use link::Link;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use writer::{Ack, Edit, Reason, Write};

mod content;
mod document;
mod geometry;
mod link;
mod parking;
mod reconcile;
mod sidebar;
mod writer;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Mark {
    panel: String,
    session: Option<String>,
    local: Stamp,
    remote: Stamp,
    // Track the local model and effort separately from edits to the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    choice: Stamp,
    #[serde(default)]
    detached: bool,
    // Keep the decision durable until its compare-and-set is acknowledged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pending: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Closed {
    scope: String,
    panel: String,
    session: Option<String>,
    remote: Stamp,
}

// Enough for the project list while the transcript and workspace are asleep.
// This stays in memory and is never copied into Desktop state.
pub(super) struct Parked {
    pub cwd: Option<String>,
    pub role: Option<String>,
}

#[derive(Default)]
pub(super) struct Local {
    pub mark: Option<Mark>,
    // Explicit New chat (even when empty) or re-sharing a detached compose.
    // Do not sync the placeholder created on first launch or last close.
    pub requested: Option<String>,
    pub last_title: Option<String>,
    pub idle_since: Option<Instant>,
    pub parked: Option<Parked>,
    // A private fingerprint never leaves this client. Only recompute following
    // a durable checkpoint, not on each token in any of the other 50 chats.
    signature: Option<(Stamp, bool, Stamp)>,
    issue: Option<(Stamp, Stamp, Reason)>,
    revision: u64,
}

#[derive(Default)]
pub(super) struct Shared {
    links: HashMap<String, Link>,
    pub closed: Vec<Closed>,
    trees: Vec<Split>,
    moves: HashMap<String, u64>,
    version: u64,
    pub incoming: Value,
    pub changed: bool,
    last_scan: Option<Instant>,
    last_park_scan: Option<Instant>,
}

fn allowed(rig: &Rig, host: Option<&String>, id: &str) -> bool {
    !host.is_some_and(|h| {
        rig.is_checking(h) || rig.incomplete(h) || rig.managed().contains(&(h.clone(), id.into()))
    })
}

fn connected_session(tab: &Tab) -> bool {
    let view = &tab.harness.view;
    view.online
        && !view.read_only
        && !tab.managed
        && !tab.pending
        && view.session_id == tab.target
        && view.host_id == tab.host.self_host_id
}

fn can_share(tab: &Tab) -> bool {
    matches!(
        tab.host.profile,
        Profile::ThisMac { .. } | Profile::Local { .. } | Profile::Iroh { .. }
    ) && connected_session(tab)
        && tab
            .harness
            .view
            .capabilities
            .iter()
            .any(|c| c == DESKTOP_STATE_CAPABILITY)
}

impl Local {
    fn remember_title(&mut self, title: &str) {
        let title = title.trim();
        if !title.is_empty() && self.last_title.as_deref() != Some(title) {
            self.last_title = Some(
                title
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(120)
                    .collect(),
            );
        }
    }
    fn detach(&mut self) {
        if let Some(mark) = &mut self.mark {
            mark.detached = true;
            mark.pending = false;
        }
        self.issue = None;
        self.requested = None;
    }

    pub fn settled(&self) -> bool {
        self.issue.is_none()
            && self.mark.as_ref().is_some_and(|m| {
                !m.detached && self.signature.is_some_and(|(_, _, stamp)| stamp == m.local)
            })
    }
    pub fn conflicted(&self) -> bool {
        matches!(self.issue, Some((_, _, Reason::Conflict)))
    }
}

impl Tab {
    // An old socket path alone cannot authorize publishing a private draft
    // to a newly identified server. Keep the existing Share again affordance.
    pub(super) fn protect_unbound_compose(&mut self) {
        if self.target.is_none()
            && (self.sharing.mark.is_some()
                || !self.draft.text.is_empty()
                || !self.draft.files.is_empty()
                || !self.draft.parked.is_empty()
                || !self.draft.parked_files.is_empty()
                || !self.draft.cwd.is_empty())
        {
            self.sharing = Local {
                mark: Some(Mark {
                    panel: uuid::Uuid::new_v4().to_string(),
                    detached: true,
                    ..Mark::default()
                }),
                ..Local::default()
            };
        }
    }

    // A peer-supplied path by itself never grants access to a directory.
    fn known_project(&self, rig: &Rig, dir: &str) -> bool {
        let path = std::path::Path::new(dir);
        let v = &self.harness.view;
        !dir.is_empty()
            && path.is_absolute()
            && !dir.chars().any(char::is_control)
            && !path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
            && can_share(self)
            && v.catalog.iter().any(|s| {
                s.working_dir.as_deref() == Some(dir)
                    && !s.archived
                    && s.worker.is_none()
                    && s.parent_id.is_none()
                    && document::native_id(&s.id)
                    && allowed(rig, v.host_id.as_ref(), &s.id)
                    && self.check_direct_route(rig, &s.id).is_ok()
            })
    }
    fn shareable(&self, rig: &Rig) -> bool {
        let v = &self.harness.view;
        !self.managed
            && !v.read_only
            && !self.pending
            && (!v.online || can_share(self))
            && self.target.as_deref().is_none_or(|id| {
                document::native_id(id)
                    && allowed(rig, self.host.self_host_id.as_ref(), id)
                    && (self.host.self_host_id.is_some()
                        || !self.host.profile.is_local()
                        || !rig.was_managed_locally(id))
                    && v.catalog
                        .iter()
                        .find(|r| r.id == id)
                        .is_none_or(|r| !r.archived && r.worker.is_none() && r.parent_id.is_none())
            })
    }
}

impl Shared {
    #[cfg(test)]
    pub fn synced(&self, t: &Tab, count: usize) -> bool {
        let Some(link) = self.links.get(&t.host.session_scope()) else {
            return false;
        };
        !link.busy
            && !self.changed
            && self.incoming.is_null()
            && link.doc.as_ref().is_some_and(|doc| doc.rows.len() == count)
    }
    pub fn pending_orders(&self) -> Vec<String> {
        let mut hosts: Vec<_> = self.moves.keys().cloned().collect();
        hosts.sort_unstable();
        hosts
    }
    pub fn resume_orders(&mut self, hosts: &[String]) {
        for host in hosts {
            self.version += 1;
            self.moves.insert(host.clone(), self.version);
        }
    }

    pub fn edited(&mut self, tab: &Tab) {
        self.changed = true;
        if let Some(link) = self.links.get_mut(&tab.host.session_scope()) {
            link.refused = false;
        }
    }
    pub fn close(&mut self, tab: &Tab) {
        self.edited(tab);
        if let Some(mark) = tab.sharing.mark.as_ref().filter(|s| !s.detached)
            && !tab.managed
            && !tab.harness.view.read_only
        {
            self.remember_close(tab.host.session_scope(), mark);
        }
    }
    fn remember_close(&mut self, scope: String, mark: &Mark) {
        self.closed
            .retain(|x| x.scope != scope || x.panel != mark.panel);
        if let Some(link) = self.links.get_mut(&scope) {
            link.refused = false;
        }
        self.closed.push(Closed {
            scope,
            panel: mark.panel.clone(),
            session: mark.session.clone(),
            remote: mark.remote,
        });
        self.changed = true;
    }
    fn ack(&mut self, scope: &str, tabs: &mut [Tab], ack: Ack) {
        for (pane, mark) in ack.marked {
            if let Some(t) = tabs.iter_mut().find(|t| t.pane == pane) {
                if t.host.session_scope() == scope && !t.managed {
                    t.sharing.mark = Some(mark);
                    t.sharing.requested = None;
                    t.sharing.issue = None;
                }
            } else {
                // The user closed a pane while its first publication was in flight.
                self.remember_close(scope.to_owned(), &mark);
            }
        }
        for (pane, local, remote, reason) in ack.issues {
            if let Some(t) = tabs
                .iter_mut()
                .find(|t| t.pane == pane && t.host.session_scope() == scope)
            {
                t.sharing.issue = Some((local, remote, reason));
            }
        }
        if !ack.refused {
            self.closed.retain(|c| !ack.closed.contains(c));
            if ack.moved.is_some() && self.moves.get(scope) == ack.moved.as_ref() {
                self.moves.remove(scope);
            }
        } else if let Some(link) = self.links.get_mut(scope) {
            link.refused = true;
        }
    }
}

impl Desktop {
    pub(super) fn poll_shared(&mut self, dirty: bool) -> bool {
        let mut redraw = false;
        let shared = &mut self.shared;
        shared.changed |= dirty;
        let mut acks = Vec::new();
        for (scope, link) in &mut shared.links {
            let (changed, ack) = link.poll();
            redraw |= changed;
            if let Some(ack) = ack {
                acks.push((scope.clone(), ack))
            }
        }
        for (scope, ack) in acks {
            shared.ack(&scope, &mut self.tabs, ack)
        }
        if redraw {
            shared.last_park_scan = None;
        }
        shared.changed |= redraw;
        if !shared.changed
            || shared
                .last_scan
                .is_some_and(|at| at.elapsed() < Duration::from_millis(120))
        {
            return redraw;
        }
        shared.changed = false;
        shared.last_scan = Some(Instant::now());
        let mut anchors = HashMap::new();
        for t in self.tabs.iter().filter(|t| can_share(t)) {
            let scope = t.host.session_scope();
            let anchor = (t.id, t.harness.view.generation);
            if !anchors.contains_key(&scope)
                || shared.links.get(&scope).is_some_and(|l| l.anchor == anchor)
            {
                anchors.insert(scope, t);
            }
        }
        // Closing the last pane can leave no chat transport at all. Allow a
        // final explicit close on the live state connection. Offline closes
        // remain in window.json and are reconciled on the next user connect.
        shared.links.retain(|scope, link| {
            // A close may race the very first PUT. Its ACK is the first
            // durable association between the pane and the remote draft.
            if link.busy || anchors.contains_key(scope) {
                return true;
            }
            if let Some(doc) = &link.doc
                && !link.refused
            {
                let closed: Vec<_> = shared
                    .closed
                    .iter()
                    .filter(|x| &x.scope == scope)
                    .cloned()
                    .collect();
                if !closed.is_empty() {
                    if !link.busy {
                        link.send(Write {
                            rev: doc.rev,
                            closed,
                            ..Default::default()
                        });
                    }
                    if link.busy {
                        return true;
                    }
                }
            }
            redraw = true;
            false
        });
        for (scope, t) in &anchors {
            let anchor = (t.id, t.harness.view.generation);
            if shared
                .links
                .get(scope)
                .is_none_or(|link| !link.busy && link.anchor != anchor)
                && let Some(active) = t.harness.search_client()
            {
                shared.links.insert(
                    scope.clone(),
                    Link::start(
                        anchor,
                        t.host.profile.clone(),
                        active,
                        self.store.directory(),
                    ),
                );
                redraw = true;
            }
        }
        let scopes: Vec<_> = anchors.into_keys().collect();
        for scope in scopes {
            let Some(link) = self.shared.links.get(&scope) else {
                continue;
            };
            let Some(doc) = link.doc.clone() else {
                continue;
            };
            if !link.busy
                && self
                    .tabs
                    .iter()
                    .any(|t| (t.id, t.harness.view.generation) == link.anchor && can_share(t))
            {
                redraw |= self.reconcile(&scope, &doc);
            }
        }
        redraw
    }
}

#[cfg(test)]
mod tests;
