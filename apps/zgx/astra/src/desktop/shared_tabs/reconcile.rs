use super::*;
use jcode_session_types::desktop_state::{SplitLayout, validate_entry};
use sha2::{Digest, Sha256};

impl Tab {
    pub(super) fn local_stamp(&mut self) -> Stamp {
        let d = &self.draft;
        let compose = self.target.is_none();
        if let Some((base, was_compose, stamp)) = self.sharing.signature
            && base == d.base
            && compose == was_compose
        {
            return stamp;
        }
        let text = media::editor_text(d);
        let choice = (compose && !d.route.blocked).then_some((&d.route.model, &d.route.effort));
        let stamp = if text.is_empty() && choice.is_none_or(|(m, e)| m.is_none() && e.is_none()) {
            None
        } else {
            Some(
                Sha256::digest(
                    serde_json::to_vec(&(text, &d.pastes, choice)).expect("draft fields"),
                )
                .into(),
            )
        };
        self.sharing.signature = Some((d.base, compose, stamp));
        stamp
    }

    fn compose_choice(&self) -> Stamp {
        let route = &self.draft.route;
        (self.target.is_none()
            && !route.blocked
            && (route.model.is_some() || route.effort.is_some()))
        .then(|| document::digest(&json!([route.model, route.effort])))
    }

    fn panel(&self) -> String {
        if let Some(mark) = self.sharing.mark.as_ref() {
            return mark.panel.clone();
        }
        let Some(id) = self.target.as_ref() else {
            return self
                .sharing
                .requested
                .clone()
                .unwrap_or_else(|| self.pane.clone());
        };
        // Concurrent first opens of the same chat must use the same key.
        let hash = Sha256::digest(format!("zeron-session\0{id}"));
        uuid::Uuid::from_slice(&hash[..16])
            .expect("UUID length")
            .to_string()
    }

    pub(super) fn mark(&mut self, row: &Row, local: Stamp) {
        self.sharing.requested = None;
        self.sharing.mark = Some(Mark {
            panel: row.panel.clone(),
            session: row.session.clone(),
            local,
            remote: row.stamp,
            choice: self.compose_choice(),
            detached: false,
            pending: false,
        });
        self.sharing.issue = None;
    }

    pub(super) fn receive(&mut self, row: &Row, store: &Store) -> Result<(), String> {
        if self.edited.is_some()
            || self.draft.uncertain
            || self.sending.is_some()
            || self.target != row.session
        {
            return Err("Finish editing before applying the shared draft.".into());
        }
        // Applying a peer edit never re-routes a live composer or changes the
        // local workspace. Load a model hint only on a newly opened draft.
        let mut next = self.draft.clone();
        let compose = self.target.is_none()
            && !self.harness.view.online
            && self.harness.view.status != "Connecting";
        row.content
            .apply(store, &mut next, compose)
            .map_err(|_| "Could not stage the shared attachments.")?;
        if store.save(&self.key(), &mut next).is_err() {
            for path in next.files.iter().filter(|p| !self.draft.files.contains(p)) {
                store.discard(path)
            }
            return Err("Could not save the shared draft. Both copies are unchanged.".into());
        }
        let old = std::mem::replace(&mut self.draft, next);
        for path in old.files {
            if !self.draft.parked_files.contains(&path) && !self.draft.files.contains(&path) {
                store.discard(&path)
            }
        }
        let local = self.local_stamp();
        self.mark(row, local);
        self.sharing.revision += 1;
        Ok(())
    }

    fn reconcile_draft(&mut self, row: Option<&Row>, store: &Store, write: &mut Write) -> bool {
        let local = self.local_stamp();
        let stamp = row.and_then(|r| r.stamp);
        if let Some((here, there, _)) = self.sharing.issue {
            if (here, there) == (local, stamp) {
                return false;
            }
            self.sharing.issue = None;
        }
        let prior = self.sharing.mark.as_ref();
        let changed = prior.map_or(local.is_some(), |p| {
            p.pending || p.local != local || p.session != self.target
        });
        if let Some(r) = row {
            let remote_changed = prior.map_or(stamp.is_some(), |p| p.remote != stamp);
            if !changed {
                if remote_changed {
                    if self.receive(r, store).is_err() {
                        self.sharing.issue = Some((local, stamp, Reason::Invalid))
                    }
                    return true;
                }
                // A reopened session can carry a new panel ID and the same
                // draft. Future closes and activity watches must follow it.
                if prior.is_none_or(|p| p.panel != r.panel) {
                    self.mark(r, local);
                    return true;
                }
                return false;
            }
        }
        let choice = self.compose_choice();
        let mut draft = self.draft.clone();
        // A connected editor keeps its own routing. Editing only its text
        // must also keep the other device's last accepted model hint.
        if self.target.is_none()
            && let Some(r) = row
            && prior.is_some_and(|m| !m.pending && m.choice == choice && m.remote == r.stamp)
        {
            draft.route = r.content.model_hint().clone();
        }
        write.edits.push(Edit {
            pane: self.pane.clone(),
            panel: row.map_or_else(|| self.panel(), |r| r.panel.clone()),
            session: self.target.clone(),
            project: None,
            draft,
            local,
            choice,
            expected: prior.and_then(|p| p.remote),
        });
        false
    }
}

// The UI sends only actual split tree edits. Compare common leaves so a
// viewport refresh, adding missing peers or closing a tab is not a reorder.
impl Desktop {
    pub(in crate::desktop) fn tab_layout(&mut self, arg: &Value) -> Result<(), String> {
        let shared = &mut self.shared;
        let expected = shared.incoming["version"].as_str().unwrap_or_default();
        if arg["version"].as_str() != Some(expected) {
            return Ok(());
        }
        let data = json!({"v":1,"trees":arg["trees"]});
        let Ok(raw) = validate_entry("splits", &data) else {
            return Ok(());
        };
        let geometry: SplitLayout =
            serde_json::from_value(raw).map_err(|_| "Invalid tab layout")?;
        let next = geometry.trees;
        let ids = |trees: &[Split]| {
            geometry::layout(trees)
                .rows
                .into_iter()
                .flatten()
                .map(|s| s.panel)
                .collect::<HashSet<_>>()
        };
        let known = ids(&next);
        if !known
            .iter()
            .all(|id| self.tabs.iter().any(|t| &t.pane == id))
        {
            return Ok(());
        }
        if shared.incoming.is_null() {
            let old = ids(&shared.trees);
            let mut hosts: HashMap<String, HashMap<String, String>> = HashMap::new();
            for t in &self.tabs {
                if known.contains(&t.pane) && old.contains(&t.pane) {
                    hosts
                        .entry(t.host.session_scope())
                        .or_default()
                        .insert(t.pane.clone(), t.pane.clone());
                }
            }
            for (scope, panes) in hosts {
                if geometry::map(&shared.trees, &panes) != geometry::map(&next, &panes) {
                    shared.version += 1;
                    if let Some(l) = shared.links.get_mut(&scope) {
                        l.refused = false;
                    }
                    shared.moves.insert(scope, shared.version);
                }
            }
        }
        shared.incoming = Value::Null;
        shared.trees = next;
        shared.changed = true;
        Ok(())
    }

    pub(super) fn reconcile(&mut self, scope: &str, doc: &Document) -> bool {
        let mut redraw = false;
        let mut write = Write {
            rev: doc.rev,
            ..Default::default()
        };
        let shared = &mut self.shared;
        write.closed = shared
            .closed
            .iter()
            .filter(|x| x.scope == scope)
            .cloned()
            .collect();
        let mut panes = HashMap::new();
        let mut order = vec![];
        let mut close = Vec::new();
        let mut separate = vec![];
        let mut rebind = Vec::new();
        let mut claimed = HashSet::new();
        let mut defer_move = false;
        let retry = !shared.links[scope].refused;
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if t.host.session_scope() != scope || !t.shareable(&self.rig) {
                continue;
            }
            if t.target.is_none()
                && t.sharing.mark.is_none()
                && t.sharing.requested.is_none()
                && t.draft.text.is_empty()
                && t.draft.files.is_empty()
                && t.draft.cwd.is_empty()
            {
                continue;
            }
            if t.sharing.mark.as_ref().is_some_and(|p| p.detached) {
                continue;
            }
            // The same compose pane may turn into different sessions on two
            // laptops. Never bind a newly submitted session to its peer's edits.
            if t.target.is_some()
                && let Some(m) = &t.sharing.mark
                && m.session.is_none()
                && doc.panel(&m.panel).is_some_and(|r| {
                    r.session != t.target && (r.session.is_some() || r.stamp != m.remote)
                })
            {
                t.sharing = Local::default();
            }
            let panel = t.panel();
            let row = doc
                .panel(&panel)
                .or_else(|| t.target.as_deref().and_then(|id| doc.session(id)));
            if let Some(id) = &t.target {
                if let Some(current) = t.harness.view.catalog.iter().find(|s| s.id == *id) {
                    t.sharing.remember_title(&current.title);
                } else if let Some(r) = row
                    && r.session == t.target
                    && t.sharing.last_title.is_none()
                {
                    t.sharing.remember_title(&r.title);
                }
            }
            if doc.skipped.contains(&panel) {
                continue;
            }
            if t.edited.is_some()
                || t.draft.uncertain
                || t.sending.is_some()
                || t.harness.view.transcribing
                || t.harness.view.transcript.is_some()
                || (i == self.active && self.recording.is_some())
            {
                // Text may be transient, but this pane still participates
                // in drag, split and resize operations on either machine.
                if let Some(r) = row.filter(|r| r.session == t.target) {
                    if claimed.insert(r.panel.clone()) {
                        panes.insert(t.pane.clone(), r.panel.clone());
                        order.push(r.panel.clone());
                    }
                } else {
                    defer_move = true;
                }
                continue;
            }
            if t.sharing.mark.is_some() && row.is_none() {
                // Remote close. Never discard text, a running turn or the focus.
                let local = t.local_stamp();
                if i == self.active
                    || t.has_local_work()
                    || t.harness.view.running
                    || t.sharing
                        .mark
                        .as_ref()
                        .is_some_and(|m| m.pending || m.local != local)
                    || (t.target.is_none() && !t.draft.cwd.is_empty())
                    || !t.draft.text.is_empty()
                    || !t.draft.files.is_empty()
                    || !t.draft.parked.is_empty()
                    || !t.draft.parked_files.is_empty()
                    || !t.harness.view.decisions.is_empty()
                    || !t.harness.view.queue.is_empty()
                    || self.visible.contains(&t.pane)
                {
                    t.sharing.detach();
                    if self.visible.len() > 1 && self.visible.contains(&t.pane) {
                        separate.push(Split::Leaf { id: t.pane.clone() });
                    }
                } else {
                    close.push(i)
                }
                redraw = true;
                continue;
            }
            if let Some(r) = row
                && r.session != t.target
            {
                // The other device submitted this compose tab. A different
                // session can never take over an existing session binding.
                if t.target.is_none()
                    && let Some(id) = &r.session
                {
                    let local = t.local_stamp();
                    if !allowed(&self.rig, t.host.self_host_id.as_ref(), id)
                        || t.check_direct_route(&self.rig, id).is_err()
                    {
                        continue;
                    }
                    if !t.has_local_work()
                        && t.sharing
                            .mark
                            .as_ref()
                            .is_some_and(|m| m.local == local && !m.pending)
                        && t.draft.parked.is_empty()
                        && t.draft.parked_files.is_empty()
                        && t.draft.parked_pastes.is_empty()
                    {
                        rebind.push((i, r));
                    } else {
                        t.sharing.detach();
                    }
                    redraw = true;
                    continue;
                }
                if t.sharing.mark.as_ref().is_none_or(|p| p.session.is_some()) {
                    continue;
                }
            }
            let id = row.map_or(panel, |r| r.panel.clone());
            if !claimed.insert(id.clone()) || write.closed.iter().any(|c| c.panel == id) {
                continue;
            }
            panes.insert(t.pane.clone(), id.clone());
            order.push(id);
            if retry && matches!(t.sharing.issue, Some((_, _, Reason::Limit))) {
                t.sharing.issue = None;
            }
            redraw |= t.reconcile_draft(row, &self.store, &mut write);
        }
        for (i, row) in rebind {
            if self
                .tabs
                .iter()
                .any(|t| t.target == row.session && t.host.session_scope() == scope)
            {
                self.tabs[i].sharing.detach();
                continue;
            }
            let tab = &mut self.tabs[i];
            let key = format!("{scope}:{}", row.session.as_ref().unwrap());
            let Ok(saved) = self.store.load(&key) else {
                continue;
            };
            if !saved.text.is_empty() || !saved.files.is_empty() || saved.uncertain {
                tab.sharing.detach();
                continue;
            }
            let view = &tab.harness.view;
            let resume = view.online || view.status.is_empty() || view.status == "Connecting";
            let anchor = shared.links[scope].anchor == (tab.id, view.generation);
            tab.harness.disconnect();
            tab.end_connection();
            tab.target.clone_from(&row.session);
            tab.draft = saved;
            tab.sharing = Local::default();
            if row.stamp.is_none() {
                tab.mark(row, None)
            } else if tab.receive(row, &self.store).is_err() {
                tab.sharing.issue = Some((None, row.stamp, Reason::Invalid))
            }
            if resume {
                // A peer submitted this draft. Treat its new session as a
                // cold tab so a busy notification can wake it, preserving
                // both an explicit Disconnect and the current focus.
                tab.harness.view.status.clear();
                if anchor || i == self.active || self.visible.contains(&tab.pane) {
                    tab.connect()
                }
            }
            shared.changed = true;
        }
        for i in close.into_iter().rev() {
            let mut tab = self.tabs.remove(i);
            tab.harness.close();
            if i < self.active {
                self.active -= 1
            }
            shared.changed = true;
        }
        // When a peer closes one half of a split, preserve any active
        // draft as a separate local tab. Its sibling is no longer split.
        if !separate.is_empty() && shared.incoming.is_null() {
            shared.version += 1;
            shared.incoming = json!({"version":shared.version.to_string(),"trees":separate});
        }
        let mut local = geometry::map(&shared.trees, &panes);
        let mapped: HashSet<_> = geometry::layout(&local)
            .rows
            .into_iter()
            .flatten()
            .map(|s| s.panel)
            .collect();
        for id in order {
            if !mapped.contains(&id) {
                local.push(Split::Leaf { id })
            }
        }
        let link = shared.links.get_mut(scope).unwrap();
        if link.refused {
            return redraw;
        }
        write.moved = shared.moves.get(scope).copied();
        if write.moved.is_some() && (defer_move || (shared.trees.is_empty() && !panes.is_empty())) {
            // The Luau tree is loaded separately from the window metadata.
            // Do not advertise a placeholder flat strip while restoring it.
            return redraw;
        }
        if !write.edits.is_empty() || !write.closed.is_empty() || write.moved.is_some() {
            write.order = local;
            // Send only a project already listed by this exact server. The
            // UI's local file paths and additional folders are not portable.
            if let Some(source) = self
                .tabs
                .iter()
                .find(|t| (t.id, t.harness.view.generation) == link.anchor && can_share(t))
            {
                for e in &mut write.edits {
                    if e.session.is_none()
                        && doc.panel(&e.panel).is_none()
                        && source.known_project(&self.rig, &e.draft.cwd)
                    {
                        e.project = Some(e.draft.cwd.clone());
                    }
                }
            }
            link.send(write);
        } else if !panes.is_empty() && shared.incoming.is_null() {
            let reverse = panes
                .iter()
                .map(|(pane, panel)| (panel.clone(), pane.clone()))
                .collect();
            let incoming = geometry::map(&doc.trees, &reverse);
            let expected = geometry::map(&local, &reverse);
            if !incoming.is_empty() && incoming != expected {
                shared.version += 1;
                shared.incoming = json!({"version":shared.version.to_string(),"trees":incoming});
                redraw = true;
            }
        }
        redraw
    }
}
