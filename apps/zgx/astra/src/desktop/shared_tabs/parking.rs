//! The machine subscription outlives each background transcript. Keep a
//! verified anchor and visible panes attached. A sleeping pane only holds its
//! durable draft, layout and title until a user or the server needs it.
use super::*;

const IDLE: Duration = Duration::from_secs(30);

impl Tab {
    pub(super) fn has_local_work(&self) -> bool {
        self.sending.is_some()
            || self.recovery.is_some()
            || self.feedback.is_some()
            || !self.replies.is_empty()
            || self.edited.is_some()
            || self.draft.uncertain
            || self.return_to.is_some()
            || self.trace.open
            || self.trace.viewing_flow
            || self.ade.in_use()
            || self.workspace.in_use()
            || self.folders.in_use()
    }

    fn can_sleep(&self, id: &str) -> bool {
        let v = &self.harness.view;
        !self.has_local_work()
            && self.sharing.settled()
            && self.harness.can_park()
            && !v.topics.iter().any(|c| c.parent_session_id == id)
            && !v
                .workers
                .iter()
                .any(|c| c.parent_session_id.as_deref() == Some(id))
            && !v
                .catalog
                .iter()
                .any(|c| c.parent_id.as_deref() == Some(id) && !c.archived)
    }
}

impl Desktop {
    #[cfg(test)]
    pub(in crate::desktop) fn monitored_tabs(&self) -> usize {
        self.shared
            .links
            .values()
            .filter_map(|l| l.activity.as_ref())
            .map(|a| a.watched.len())
            .sum()
    }

    pub(in crate::desktop) fn poll_parked(&mut self, now: Instant) -> bool {
        if self.shared.links.is_empty()
            || self
                .shared
                .last_park_scan
                .is_some_and(|at| now >= at && now.duration_since(at) < Duration::from_millis(250))
        {
            return false;
        }
        self.shared.last_park_scan = Some(now);
        let anchors: HashSet<_> = self
            .tabs
            .iter()
            .filter(|t| can_share(t))
            .map(|t| (t.id, t.harness.view.generation))
            .collect();
        // A visible managed seat borrows its verified personal catalog.
        // Preserve that one source while the user is reading the seat.
        let navigation = self.navigation_owner(self.tab()).map(|source| source.id);
        let mut keep = HashSet::new();
        let mut wake = Vec::new();
        let mut sleep = Vec::new();
        for (i, t) in self.tabs.iter_mut().enumerate() {
            let scope = t.host.session_scope();
            let Some(link) = self
                .shared
                .links
                .get(&scope)
                .filter(|l| anchors.contains(&l.anchor) && !l.lost)
            else {
                t.sharing.idle_since = None;
                continue;
            };
            let v = &t.harness.view;
            let anchor = (t.id, v.generation) == link.anchor;
            let watched = t.target.as_deref().and_then(|id| {
                let activity = link.activity.as_ref()?;
                let mark = t.sharing.mark.as_ref()?;
                (!mark.detached
                    && mark.session == t.target
                    && activity.watched.contains(id)
                    && link.doc.as_ref()?.session(id)?.panel == mark.panel
                    && t.shareable(&self.rig))
                .then_some((id, activity.active.contains(id)))
            });
            let visible = i == self.active || self.visible.contains(&t.pane);
            if let Some((id, active)) = watched {
                // A click may have raced an OpenRig inventory refresh.
                // Retry the selected pane once the route is verified.
                if (active || visible)
                    && !v.online
                    && (v.status.is_empty()
                        || (t.sharing.parked.is_some() && v.status == "Offline"))
                    && t.recovery.is_none()
                    && v.error.is_none()
                    && t.check_direct_route(&self.rig, id).is_ok()
                {
                    wake.push(i);
                }
                if !active && !visible && navigation != Some(t.id) && t.can_sleep(id) {
                    let since = *t.sharing.idle_since.get_or_insert_with(Instant::now);
                    if now.saturating_duration_since(since) >= IDLE {
                        sleep.push((i, scope, anchor));
                    }
                    continue;
                }
            }
            t.sharing.idle_since = None;
            if !anchor && can_share(t) {
                keep.insert(scope);
            }
        }

        // Transfer an idle anchor only to another verified, retained tab.
        // Never interrupt a write or start a second host connection on loss.
        let mut changed = false;
        for (i, scope, anchor) in sleep {
            if anchor && (!keep.contains(&scope) || self.shared.links[&scope].busy) {
                continue;
            }
            let t = &mut self.tabs[i];
            let v = &t.harness.view;
            t.sharing.parked = Some(Parked {
                cwd: v.working_dir.clone(),
                role: v
                    .catalog
                    .iter()
                    .find(|c| Some(&c.id) == t.target.as_ref())
                    .and_then(|c| c.agent_label.clone()),
            });
            t.sharing.idle_since = None;
            t.harness.disconnect();
            t.end_connection();
            changed = true;
        }
        for i in wake {
            self.connect_shared_tab(i);
            changed = true;
        }
        self.shared.changed |= changed;
        changed
    }
}
