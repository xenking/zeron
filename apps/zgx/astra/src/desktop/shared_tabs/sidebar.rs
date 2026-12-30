//! The sidebar is a projection of the selected, verified machine. Only
//! choosing an individual chat can request its history and change focus.
use super::*;

impl Row {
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
        info["shared_version"] = json!(doc.rev.to_string());
        info["shared_tabs"]=Value::Array(doc.rows.iter().filter(|r|self.listed(t,r)).filter_map(|r|{
            let open=r.session.as_ref().map_or_else(||opened.contains(r.panel.as_str()),|id|sessions.contains(id.as_str()));
            if open&&t.host.profile.is_local(){return None}
            Some(json!({"id":r.id(),"panel":r.panel,"title":r.title,"open":open,"selected":r.matches(t),"compose":r.session.is_none()}))
        }).collect());
    }

    pub(in crate::desktop) fn shared_title<'a>(&'a self, t: &Tab) -> Option<&'a str> {
        self.shared_link(t)?
            .doc
            .as_ref()?
            .rows
            .iter()
            .find(|r| r.matches(t) && self.listed(t, r))
            .map(|r| r.title.as_str())
    }

    pub(in crate::desktop) fn shared_open(&mut self, arg: &Value, all: bool) -> Result<(), String> {
        let t = self.tab();
        let host = t.host.clone();
        let scope = host.session_scope();
        let doc = self
            .shared_link(t)
            .and_then(|l| l.doc.clone())
            .ok_or("Reconnect to this machine.")?;
        let version = doc.rev.to_string();
        if arg["version"] != version {
            return Err("The tab list changed. Choose again.".into());
        }
        let rows: Vec<_> = doc
            .rows
            .iter()
            .filter(|r| {
                self.listed(t, r) && (all || (arg["id"] == r.id() && arg["panel"] == r.panel))
            })
            .collect();
        if rows.is_empty() {
            return Err("The tab list changed. Choose again.".into());
        }
        for r in rows {
            let i = if let Some(i) = self
                .tabs
                .iter()
                .position(|tab| tab.host.session_scope() == scope && r.matches(tab))
            {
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
                .is_none_or(|m| m.detached || m.panel != r.panel)
            {
                self.shared
                    .closed
                    .retain(|c| c.scope != scope || c.panel != r.panel);
                tab.sharing.mark = Some(Mark {
                    panel: r.panel.clone(),
                    session: r.session.clone(),
                    local: None,
                    remote: None,
                    detached: false,
                    pending: false,
                });
                if r.stamp.is_some()
                    && tab.edited.is_none()
                    && tab.draft.text.is_empty()
                    && tab.draft.files.is_empty()
                    && !tab.draft.uncertain
                    && tab.sending.is_none()
                    && !(i == self.active && self.recording.is_some())
                    && !tab.harness.view.transcribing
                    && tab.harness.view.transcript.is_none()
                {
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

    // Clicking a restored tab is an explicit history request, including
    // local copies kept after a peer closed them and pre-sync servers.
    pub(in crate::desktop) fn connect_chosen_tab(&mut self, i: usize) {
        let t = &self.tabs[i];
        if t.harness.view.online
            || t.harness.view.status == "Connecting"
            || !t.shareable(&self.rig)
            || !matches!(
                t.host.profile,
                Profile::ThisMac { .. } | Profile::Local { .. } | Profile::Iroh { .. }
            )
            || t.target
                .as_ref()
                .is_some_and(|id| t.check_direct_route(&self.rig, id).is_err())
        {
            return;
        }
        let scope = t.host.session_scope();
        if self.tabs.iter().any(|s| {
            let v = &s.harness.view;
            !s.managed
                && !s.pending
                && !v.read_only
                && v.online
                && v.session_id == s.target
                && s.host.session_scope() == scope
                && v.host_id == s.host.self_host_id
        }) {
            self.tabs[i].connect();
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
            self.tabs[i].connect();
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
            draft["shared_note"] = json!("Closed on the other device. Kept here.");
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
        if arg["version"] != doc.rev.to_string()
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
