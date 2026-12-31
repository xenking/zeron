//! The sidebar is a projection of the selected, verified machine. Only
//! choosing an individual chat can request its history and change focus.
use super::*;

type Catalog<'a> = HashMap<&'a str, &'a crate::harness::Session>;
fn catalog(t: &Tab) -> Catalog<'_> {
    t.harness
        .view
        .catalog
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect()
}

impl Row {
    fn current_title<'a>(&'a self, latest: &Catalog<'a>) -> Option<&'a str> {
        let Some(row) = self.session.as_deref().and_then(|id| latest.get(id)) else {
            // A validated session can be outside the initial catalog page.
            return Some(&self.title);
        };
        (!row.archived && row.worker.is_none() && row.parent_id.is_none()).then_some(
            if row.title.trim().is_empty() {
                self.title.as_str()
            } else {
                row.title.as_str()
            },
        )
    }
    fn id(&self) -> String {
        self.session
            .clone()
            .unwrap_or_else(|| format!("draft.{}", self.panel))
    }
    fn matches(&self, tab: &Tab) -> bool {
        if self.session.is_some() {
            return tab.target == self.session;
        }
        tab.target.is_none()
            && tab
                .sharing
                .mark
                .as_ref()
                .is_some_and(|m| m.panel == self.panel)
    }
}

impl Desktop {
    fn shared_link(&self, tab: &Tab) -> Option<&Link> {
        if tab.managed || tab.harness.view.read_only {
            return None;
        }
        let link = self.shared.links.get(&tab.host.session_scope())?;
        self.tabs
            .iter()
            .any(|t| (t.id, t.harness.view.generation) == link.anchor && can_share(t))
            .then_some(link)
    }
    fn listed(&self, t: &Tab, r: &Row) -> bool {
        r.session.as_ref().is_none_or(|id| {
            allowed(&self.rig, t.host.self_host_id.as_ref(), id)
                && (!t.host.profile.is_local()
                    || t.host.self_host_id.is_some()
                    || !self.rig.was_managed_locally(id))
        })
    }
    pub(in crate::desktop) fn restoring_catalog(
        &self,
        tab: &Tab,
    ) -> Option<&[crate::harness::Session]> {
        if tab.target.is_none() || (!tab.pending && tab.harness.view.status != "Connecting") {
            return None;
        }
        let link = self.shared_link(tab)?;
        let anchor = self.tabs.iter().find(|t| {
            (t.id, t.harness.view.generation) == link.anchor
                && t.host.self_host_id == tab.host.self_host_id
                && can_share(t)
        })?;
        Some(&anchor.harness.view.catalog)
    }
    pub(in crate::desktop) fn shared_info(&self, info: &mut Value) {
        let t = self.tab();
        let Some(link) = self.shared_link(t) else {
            return;
        };
        info["sharing"] = json!(if link.lost {
            "unavailable"
        } else if link.refused {
            "full"
        } else if link.doc.is_some() {
            "ready"
        } else {
            "connecting"
        });
        let Some(doc) = link.doc.as_ref() else { return };
        let scope = t.host.session_scope();
        let mut opened = HashSet::new();
        let mut sessions = HashSet::new();
        for tab in self
            .tabs
            .iter()
            .filter(|tab| tab.host.session_scope() == scope)
        {
            if let Some(id) = tab.target.as_deref() {
                sessions.insert(id);
            } else if let Some(mark) = &tab.sharing.mark {
                opened.insert(mark.panel.as_str());
            }
        }
        let latest = catalog(t);
        info["shared_version"] = json!(doc.rev.to_string());
        info["shared_tabs"]=Value::Array(doc.rows.iter().filter(|r|self.listed(t,r)).filter_map(|r|{
            let open=r.session.as_ref().map_or_else(||opened.contains(r.panel.as_str()),|id|sessions.contains(id.as_str()));
            if open&&t.host.profile.is_local(){return None}
            let title = r.current_title(&latest)?;
            let active = r.session.as_ref().is_some_and(|id| link.activity.as_ref().is_some_and(|a| a.active.contains(id)));
            Some(json!({"id":r.id(),"panel":r.panel,"title":title,"open":open,"active":active,"selected":r.matches(t),"compose":r.session.is_none()}))
        }).collect());
    }

    pub(in crate::desktop) fn tab_labels<'a>(
        &'a self,
    ) -> impl Fn(&Tab, &str) -> (Option<&'a crate::harness::Session>, Option<&'a str>) {
        let online: HashSet<_> = self
            .tabs
            .iter()
            .filter(|t| can_share(t))
            .map(|t| (t.id, t.harness.view.generation))
            .collect();
        // A sleeping worker must keep its own machine's label while
        // another machine is focused. Index the newest verified personal
        // catalog once per route, only when there are sleeping sessions.
        let mut sources: HashMap<String, &Tab> = HashMap::new();
        if self
            .tabs
            .iter()
            .any(|t| t.target.is_some() && !t.harness.view.online)
        {
            for t in &self.tabs {
                let v = &t.harness.view;
                if !connected_session(t)
                    || v.host_id.as_deref().is_none_or(str::is_empty)
                    || matches!(t.host.profile, Profile::Private { .. })
                    || (v.catalog_at.is_none() && v.catalog.is_empty())
                {
                    continue;
                }
                let source = sources.entry(t.host.session_scope()).or_insert(t);
                if (v.catalog_at, t.id) > (source.harness.view.catalog_at, source.id) {
                    *source = t;
                }
            }
        }
        let catalogs: HashMap<_, _> = sources
            .into_iter()
            .map(|(scope, t)| (scope, catalog(t)))
            .collect();
        move |t, scope| {
            // Local labels and permission to share a tab have different
            // boundaries. A worker visible in this machine's sidebar can
            // identify a sleeping tab, but never joins the shared document.
            let latest = catalogs.get(scope);
            if !t.harness.view.online
                && !t.pending
                && !matches!(t.host.profile, Profile::Private { .. })
                && let Some(host) = t.host.self_host_id.as_ref()
                && t.harness.view.host_id.as_ref().is_none_or(|id| id == host)
                && let Some(&row) = t.target.as_deref().and_then(|id| latest?.get(id))
                && !row.archived
                && (if t.managed {
                    self.rig.role(host, &row.id).is_some()
                } else {
                    !t.harness.view.read_only
                        && allowed(&self.rig, Some(host), &row.id)
                        && !row.title.trim().is_empty()
                        && row.title != row.id
                })
            {
                return (Some(row), None);
            }
            let shared = self.shared.links.get(scope).and_then(|link| {
                if !online.contains(&link.anchor) || t.managed || t.harness.view.read_only {
                    return None;
                }
                let row = link.doc.as_ref()?.session(t.target.as_deref()?)?;
                if !self.listed(t, row) {
                    return None;
                }
                if let Some(latest) = latest {
                    row.current_title(latest)
                } else {
                    Some(row.title.as_str())
                }
            });
            (None, shared)
        }
    }

    pub(in crate::desktop) fn shared_open(&mut self, arg: &Value, all: bool) -> Result<(), String> {
        let t = self.tab();
        let host = t.host.clone();
        let scope = host.session_scope();
        let link = self.shared_link(t).ok_or("Reconnect to this machine.")?;
        let doc = link.doc.clone().ok_or("Reconnect to this machine.")?;
        let latest = catalog(t);
        let source = self
            .tabs
            .iter()
            .find(|s| (s.id, s.harness.view.generation) == link.anchor);
        let version = doc.rev.to_string();
        if arg["version"] != version {
            return Err("The tab list changed. Choose again.".into());
        }
        let rows: Vec<_> = doc
            .rows
            .iter()
            .filter(|r| {
                self.listed(t, r)
                    && r.current_title(&latest).is_some()
                    && (all || (arg["id"] == r.id() && arg["panel"] == r.panel))
            })
            .map(|r| {
                let project = r.project.as_deref().filter(|path| {
                    r.session.is_none() && source.is_some_and(|s| s.known_project(&self.rig, path))
                });
                (r, project)
            })
            .collect();
        if rows.is_empty() {
            return Err("The tab list changed. Choose again.".into());
        }
        // Session IDs exclude dots. Compose IDs have a dedicated prefix.
        let mut opened = HashMap::new();
        for (i, tab) in self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.host.session_scope() == scope)
        {
            if let Some(id) = &tab.target {
                opened.entry(id.clone()).or_insert(i);
            } else if let Some(mark) = &tab.sharing.mark {
                opened.entry(format!("draft.{}", mark.panel)).or_insert(i);
            }
        }
        for (r, project) in rows {
            let existing = opened.get(&r.id());
            let i = if let Some(&i) = existing {
                i
            } else {
                self.push_tab(
                    host.clone(),
                    r.session.clone(),
                    false,
                    false,
                    uuid::Uuid::new_v4().to_string(),
                )?;
                self.tabs.len() - 1
            };
            let tab = &mut self.tabs[i];
            if tab.managed || tab.harness.view.read_only {
                continue;
            }
            if tab
                .sharing
                .mark
                .as_ref()
                .is_none_or(|m| !m.detached && m.panel != r.panel)
            {
                self.shared
                    .closed
                    .retain(|c| c.scope != scope || c.panel != r.panel);
                if r.session.is_some() {
                    tab.sharing.remember_title(&r.title);
                }
                tab.sharing.requested = None;
                tab.sharing.mark = Some(Mark {
                    panel: r.panel.clone(),
                    session: r.session.clone(),
                    local: None,
                    ..Mark::default()
                });
                let initial_project =
                    project.filter(|_| existing.is_none() && tab.draft.cwd.is_empty());
                if (r.stamp.is_some() || initial_project.is_some())
                    && tab.edited.is_none()
                    && tab.draft.text.is_empty()
                    && tab.draft.files.is_empty()
                    && !tab.draft.uncertain
                    && tab.sending.is_none()
                    && !(i == self.active && self.recording.is_some())
                    && !tab.harness.view.transcribing
                    && tab.harness.view.transcript.is_none()
                {
                    if let Some(path) = initial_project {
                        tab.draft.cwd = path.to_owned();
                    }
                    tab.receive(r, &self.store)?;
                }
            }
            if !all {
                if self.active != i {
                    self.focus(i)
                }
                self.connect_shared_tab(i);
            }
        }
        self.shared.changed = true;
        Ok(())
    }

    // Start subsequent attachments from this machine's recent unfiltered
    // index. Only the per-session handshake, queue and history need fetching.
    pub(in crate::desktop) fn connect_session(&mut self, i: usize) {
        let tab = &self.tabs[i];
        if let Some(id) = &tab.target
            && !tab.managed
        {
            let scope = tab.host.session_scope();
            let seed = self
                .tabs
                .iter()
                .filter(|t| {
                    t.id != tab.id
                        && can_share(t)
                        && t.host.session_scope() == scope
                        && t.host.self_host_id == tab.host.self_host_id
                })
                .find_map(|t| {
                    let catalog = t.harness.recent_catalog()?;
                    let eligible = t.harness.view.catalog.iter().any(|s| {
                        s.id == *id && !s.archived && s.worker.is_none() && s.parent_id.is_none()
                    }) || self
                        .shared
                        .links
                        .get(&scope)
                        .and_then(|l| l.doc.as_ref())
                        .is_some_and(|d| d.session(id).is_some());
                    eligible.then_some(catalog)
                });
            self.tabs[i].harness.initial_catalog = seed;
        }
        self.tabs[i].connect();
    }

    pub(in crate::desktop) fn connected_scope(t: &Tab) -> Option<String> {
        can_share(t).then(|| t.host.session_scope())
    }

    pub(in crate::desktop) fn focus_after_close(&mut self, previous: Option<String>) {
        let i = self.active.min(self.tabs.len() - 1);
        self.focus(i);
        let t = &self.tabs[i];
        // The old anchor is already gone. Its selected successor may be
        // asleep or a cold row from Open all. Never redial a different host.
        if previous.is_some_and(|scope| scope == t.host.session_scope())
            && !t.harness.view.online
            && t.harness.view.error.is_none()
            && (t.sharing.parked.is_some() || t.harness.view.status.is_empty())
            && (t.sharing.parked.is_some()
                || t.sharing
                    .mark
                    .as_ref()
                    .is_some_and(|m| !m.detached && m.session == t.target))
            && t.shareable(&self.rig)
            && t.target
                .as_ref()
                .is_none_or(|id| t.check_direct_route(&self.rig, id).is_ok())
        {
            self.connect_session(i);
        } else {
            self.connect_shared_tab(i);
        }
    }

    // Clicking a restored tab is an explicit history request, including
    // local copies kept after a peer closed them and pre-sync servers.
    pub(in crate::desktop) fn connect_chosen_tab(&mut self, i: usize) {
        let t = &self.tabs[i];
        // Clicking a restored public seat is an explicit read-only open.
        // Its main connection must still list the seat on this exact host.
        if t.managed
            && !t.harness.view.online
            && t.harness.view.status != "Connecting"
            && !matches!(t.host.profile, Profile::Private { .. })
            && let Some(id) = &t.target
            && let Some(source) = self.navigation_owner(t)
            && source
                .harness
                .view
                .catalog
                .iter()
                .any(|r| &r.id == id && !r.archived)
            && source.check_direct_route(&self.rig, id).is_ok()
        {
            self.connect_session(i);
            return;
        }
        if t.harness.view.online
            || t.harness.view.status == "Connecting"
            || !t.shareable(&self.rig)
            || !matches!(
                t.host.profile,
                Profile::ThisMac { .. }
                    | Profile::Local { .. }
                    | Profile::Iroh { .. }
                    | Profile::Ssh { .. }
            )
            || t.target
                .as_ref()
                .is_some_and(|id| t.check_direct_route(&self.rig, id).is_err())
        {
            return;
        }
        let scope = t.host.session_scope();
        if t.sharing.parked.is_some()
            || self.tabs.iter().any(|s| {
                let v = &s.harness.view;
                !s.managed
                    && !s.pending
                    && !v.read_only
                    && v.online
                    && v.session_id == s.target
                    && s.host.session_scope() == scope
                    && v.host_id == s.host.self_host_id
            })
        {
            self.connect_session(i);
        }
    }

    pub(in crate::desktop) fn connect_shared_tab(&mut self, i: usize) {
        let t = &self.tabs[i];
        if t.harness.view.online || t.harness.view.status == "Connecting" || !t.shareable(&self.rig)
        {
            return;
        }
        if self.shared_link(t).is_some_and(|l| {
            l.doc
                .as_ref()
                .is_some_and(|d| d.rows.iter().any(|r| r.matches(t) && self.listed(t, r)))
        }) {
            self.connect_session(i);
        }
    }

    pub(in crate::desktop) fn shared_editor(&self, draft: &mut Value) {
        let t = self.tab();
        if t.sharing.revision > 0 {
            draft["shared_edit"] = json!(t.sharing.revision);
        }
        if t.managed || t.harness.view.read_only {
            return;
        }
        if t.sharing.mark.as_ref().is_some_and(|m| m.detached) {
            draft["shared_note"] = json!("Kept on this device");
            if self.shared_link(t).is_some_and(|l| l.doc.is_some()) && t.shareable(&self.rig) {
                draft["can_reshare"] = json!(true);
            }
            return;
        }
        let Some((_, stamp, reason)) = t.sharing.issue else {
            return;
        };
        match reason {
            Reason::Conflict => {
                if let Some(doc) = self.shared_link(t).and_then(|l| l.doc.as_ref())
                    && let Some(row) = doc
                        .rows
                        .iter()
                        .find(|r| r.matches(t) && r.stamp == stamp && self.listed(t, r))
                {
                    draft["shared_conflict"] = json!({"version":doc.rev.to_string(),"panel":row.panel,"preview":if stamp.is_some(){row.content.title()}else{"Empty draft".into()}});
                }
            }
            Reason::Invalid => {
                draft["shared_note"] = json!("Draft saved locally. Check attachments or size.")
            }
            Reason::Limit => {
                draft["shared_note"] = json!("Shared space full. Draft saved locally.")
            }
            Reason::Hidden => (),
        }
    }

    pub(in crate::desktop) fn reshare(&mut self) -> Result<(), String> {
        let t = self.tab();
        if !t.sharing.mark.as_ref().is_some_and(|m| m.detached)
            || !t.shareable(&self.rig)
            || !self.shared_link(t).is_some_and(|l| l.doc.is_some())
        {
            return Err("Reconnect to this machine.".into());
        }
        let t = &mut self.tabs[self.active];
        // The previous panel ID may now refer to a submitted session.
        t.sharing.mark = None;
        t.sharing.requested = t.target.is_none().then(|| uuid::Uuid::new_v4().to_string());
        self.shared.edited(t);
        Ok(())
    }

    pub(in crate::desktop) fn resolve_draft(&mut self, arg: &Value) -> Result<(), String> {
        let tab = self.tab();
        let err = "The shared draft changed. Review both copies.";
        let doc = self
            .shared_link(tab)
            .and_then(|l| l.doc.clone())
            .ok_or(err)?;
        let Some((_, remote, Reason::Conflict)) = tab.sharing.issue else {
            return Err(err.into());
        };
        let version = doc.rev.to_string();
        if arg["version"] != version
            || !tab.shareable(&self.rig)
            || self.recording.is_some()
            || tab.draft.uncertain
            || tab.sending.is_some()
            || tab.harness.view.transcribing
            || tab.harness.view.transcript.is_some()
        {
            return Err(err.into());
        }
        let row = doc
            .rows
            .iter()
            .find(|r| {
                r.matches(tab)
                    && arg["panel"] == r.panel
                    && r.stamp == remote
                    && self.listed(tab, r)
            })
            .ok_or(err)?;
        let tab = &mut self.tabs[self.active];
        tab.save(&self.store)?;
        match arg["choice"].as_str() {
            Some("mine") => {
                let local = tab.local_stamp();
                tab.mark(row, local);
                tab.sharing.mark.as_mut().unwrap().pending = true;
            }
            Some("shared") => tab.receive(row, &self.store)?,
            _ => return Err(err.into()),
        }
        self.shared.changed = true;
        Ok(())
    }
}
