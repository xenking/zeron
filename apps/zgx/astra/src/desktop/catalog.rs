use super::*;
use jcode_sdk::collections::{self, Collections};
use profile::catalog::Places;
use std::{sync::mpsc, thread};

#[derive(Default)]
pub(super) struct Catalog {
    path: Option<PathBuf>,
    data: Option<Collections>,
    pending: Option<mpsc::Receiver<anyhow::Result<Collections>>>,
    queued: Option<Places>,
}

impl Catalog {
    fn run(&mut self, task: impl FnOnce() -> anyhow::Result<Collections> + Send + 'static) {
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(task());
        });
    }

    fn save(&mut self, places: Places) {
        if self.pending.is_some() {
            self.queued = Some(places);
            return;
        }
        let (Some(path), Some(expected)) = (self.path.clone(), self.data.clone()) else {
            return;
        };
        self.run(move || {
            collections::update_at(&path, |data| {
                anyhow::ensure!(
                    *data == expected,
                    "Collections changed in another window. Please retry."
                );
                places.apply(data)
            })
            .map(|(data, ())| data)
        });
    }
}

impl Desktop {
    // Catalog reads are per connection, navigation is per machine. Changing
    // focus must not reload an older page or lose background worker states.
    pub(super) fn sidebar_snapshot(&self, owner: &Tab, harness: &mut Value) -> Option<&Tab> {
        let view = &owner.harness.view;
        let host = view.host_id.as_deref().filter(|id| !id.is_empty())?;
        let scope = owner.host.session_scope();
        let same_machine = self.tabs.iter().filter(|t| {
            let v = &t.harness.view;
            !t.managed
                && !v.read_only
                && v.online
                && v.session_id == t.target
                && !matches!(t.host.profile, Profile::Private { .. })
                && v.host_id.as_deref() == Some(host)
                && t.host.self_host_id.as_deref().is_none_or(|id| id == host)
                && t.host.session_scope() == scope
        });
        if !same_machine.clone().any(|t| t.id == owner.id) {
            return None;
        }
        let latest = same_machine
            .clone()
            .filter(|t| t.harness.view.catalog_at.is_some() || !t.harness.view.catalog.is_empty())
            .max_by_key(|t| (t.harness.view.catalog_at, t.id));
        // The tab strip collapses a whole swarm into one representative.
        // Publish activity by owner, without sharing any of the request text.
        let mut activity = Vec::new();
        let mut workers = std::collections::BTreeMap::new();
        for t in same_machine {
            let v = &t.harness.view;
            if let Some(id) = &v.session_id {
                let row = v.catalog.iter().find(|r| &r.id == id);
                activity.push(json!({"id": id, "working_dir": v.working_dir,
                    "title":row.map(|r| &r.title), "parent_id":row.and_then(|r| r.parent_id.as_ref()),
                    "updated_at_ms":row.and_then(|r| r.updated_at_ms),
                    "agent_label":row.and_then(|r| r.agent_label.as_ref()),
                    "running":v.running, "waiting":!v.decisions.is_empty()}));
            }
            for w in &v.workers {
                workers.insert(
                    &w.session_id,
                    json!({"session_id":w.session_id,
                    "status":w.status, "working_dir":w.working_dir,
                    "parent_session_id":w.parent_session_id, "agent_label":w.agent_label}),
                );
            }
        }
        harness["sidebar_sessions"] = Value::Array(activity);
        harness["sidebar_workers"] = Value::Array(workers.into_values().collect());
        latest
    }

    // An OpenRig seat can expose only its own row. Navigation still belongs
    // to the verified personal connection. Never use a different machine's
    // catalog, and never grant the seat a writable session or a search result.
    pub(super) fn navigation_owner(&self, seat: &Tab) -> Option<&Tab> {
        if !seat.managed {
            return None;
        }
        let private = matches!(seat.host.profile, Profile::Private { .. });
        let host = seat
            .host
            .self_host_id
            .as_deref()
            .filter(|h| !h.is_empty())?;
        let view = &seat.harness.view;
        if view.host_id.as_deref().is_some_and(|id| id != host) {
            return None;
        }
        self.tabs
            .iter()
            .filter(|t| {
                let v = &t.harness.view;
                let same_route = if private {
                    seat.return_to == Some(t.id)
                } else {
                    t.host.key() == seat.host.key()
                };
                same_route
                    && !t.managed
                    && !t.pending
                    && !v.read_only
                    && v.online
                    && !matches!(t.host.profile, Profile::Private { .. })
                    && t.target == v.session_id
                    && v.host_id.as_deref() == Some(host)
                    && v.host_id == t.host.self_host_id
                    && !v.catalog.is_empty()
            })
            .max_by_key(|t| (seat.return_to == Some(t.id), t.harness.view.catalog.len()))
    }

    // A short catalog can omit a parent still known to the coordinator.
    // Fill only gaps on the focused path, without importing sibling sessions.
    pub(super) fn project_ancestors(&self, tab: &Tab, catalog: &mut Value) {
        let view = &tab.harness.view;
        let (Some(mut id), Some(host), Some(rows)) = (
            view.session_id.as_deref(),
            view.host_id.as_deref(),
            catalog.as_array_mut(),
        ) else {
            return;
        };
        if tab.managed || matches!(tab.host.profile, Profile::Private { .. }) {
            return;
        }
        let scope = tab.host.session_scope();
        let mut seen = std::collections::HashSet::new();
        while seen.insert(id) {
            if let Some(row) = view.catalog.iter().find(|r| r.id == id) {
                let Some(parent) = row.parent_id.as_deref() else {
                    break;
                };
                id = parent;
                continue;
            }
            let Some((row, parent)) = self.tabs.iter().find_map(|source| {
                let v = &source.harness.view;
                if source.managed
                    || !v.online
                    || matches!(source.host.profile, Profile::Private { .. })
                    || v.host_id.as_deref() != Some(host)
                    || source.host.session_scope() != scope
                {
                    return None;
                }
                if let Some(w) = v.workers.iter().find(|w| w.session_id == id) {
                    return Some((
                        json!({"id":id,"title":w.agent_label,"agent_label":w.agent_label,
                        "parent_id":w.parent_session_id,"working_dir":w.working_dir,
                        "status":w.status,"swarm_status":w.status}),
                        w.parent_session_id.as_deref(),
                    ));
                }
                let r = v.catalog.iter().find(|r| r.id == id)?;
                Some((
                    json!({"id":id,"title":r.title,"agent_label":r.agent_label,
                        "parent_id":r.parent_id,"working_dir":r.working_dir,"archived":r.archived,
                        "status":r.status,"swarm_status":r.swarm_status}),
                    r.parent_id.as_deref(),
                ))
            }) else {
                break;
            };
            rows.push(row);
            let Some(parent) = parent else { break };
            id = parent;
        }
    }

    fn collection_file(&self) -> Option<PathBuf> {
        let tab = self
            .navigation_owner(self.tab())
            .unwrap_or_else(|| self.tab());
        let v = &tab.harness.view;
        (v.online
            && !tab.managed
            && !v.read_only
            && !matches!(tab.host.profile, Profile::Private { .. }))
        .then(|| self.store.collection_file(&tab.host, v.host_id.as_deref()))
    }

    pub(super) fn poll_collections(&mut self) -> bool {
        let path = self.collection_file();
        let current = &mut self.collections;
        let mut changed = false;
        if let Some(receiver) = &current.pending {
            let result = match receiver.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(_) => Err(anyhow::anyhow!("Collection update stopped.")),
            };
            current.pending = None;
            changed = true;
            match result {
                Ok(data) => {
                    current.data = Some(data);
                    if let Some(next) = current.queued.take() {
                        current.save(next);
                        return false;
                    }
                }
                Err(error) => {
                    self.notice = format!("Collections unavailable. {error}");
                    current.queued = None;
                    if current.data.take().is_some() {
                        current.path = None;
                    }
                }
            }
        }
        if current.path != path {
            current.path = path.clone();
            current.data = None;
            if let Some(path) = path {
                current.run(move || collections::load_from(&path));
            }
            changed = true;
        }
        changed
    }

    pub(super) fn places(&self) -> Places {
        self.collections
            .data
            .as_ref()
            .filter(|_| self.collections.path == self.collection_file())
            .map(Places::read)
            .unwrap_or_default()
    }

    pub(super) fn catalog_action(&mut self, op: &str, arg: &Value) -> Result<(), String> {
        if self.tab().managed {
            return Err("Connect a writable profile first.".into());
        }
        let path = self
            .collection_file()
            .ok_or("Connect a writable profile first.")?;
        let tab = self.tab();
        let view = &tab.harness.view;
        let known = |id: &str| view.catalog.iter().any(|row| row.id == id);
        if op == "rename" {
            let id = arg["id"]
                .as_str()
                .filter(|id| known(id))
                .ok_or("Select a session in this catalog.")?;
            let title = arg["title"]
                .as_str()
                .map(str::trim)
                .filter(|text| {
                    !text.is_empty()
                        && text.chars().count() <= 200
                        && !text.chars().any(char::is_control)
                })
                .ok_or("Enter a title of up to 200 characters.")?;
            tab.check_direct_route(&self.rig, id)?;
            if let Some(host) = &view.host_id
                && (self.rig.is_checking(host)
                    || self.rig.managed().contains(&(host.clone(), id.into())))
            {
                return Err("Check this session in OpenRig Fleet before renaming.".into());
            }
            let profile = tab.host.profile.clone();
            return self.tabs[self.active].harness.dispatch(Command::Rename {
                id: id.into(),
                title: title.into(),
                profile,
            });
        }
        let data = self
            .collections
            .data
            .as_ref()
            .filter(|_| self.collections.path.as_ref() == Some(&path))
            .ok_or("Wait for collections to load.")?;
        let places: Places =
            serde_json::from_value(arg.clone()).map_err(|_| "Invalid sidebar placement.")?;
        for id in places
            .pinned
            .iter()
            .chain(places.sections.iter().flat_map(|s| &s.sessions))
        {
            if !known(id) && !data.members.contains_key(id) {
                return Err("The session is no longer in this catalog.".into());
            }
        }
        self.collections.save(places);
        Ok(())
    }
}
