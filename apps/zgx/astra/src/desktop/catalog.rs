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
    fn collection_file(&self) -> Option<PathBuf> {
        let tab = self.tab();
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
