//! Context belongs to a draft/session on a single host. Selecting a folder
//! here only changes the files panel. It never retargets the Jcode worker.
use super::*;
use crate::harness::folders::{LIMIT, directory, reminder};
use crate::workspace::{Overview, Root};
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

#[derive(Default)]
pub(super) struct Folders {
    // Preserve the working folder's editor and PTY while inspecting a second root.
    working: Option<Workspace>,
    cwd: String,
    extra: Vec<String>,
    overview: Option<Overview>,
    pending: Option<Receiver<Overview>>,
    refresh: Option<Instant>,
    running: bool,
    git_revision: u32,
    saved: bool,
}

impl Folders {
    pub(super) fn in_use(&self) -> bool {
        self.working.is_some() || self.pending.is_some()
    }
}

impl Tab {
    fn folder_path(&self) -> &str {
        if self.target.is_some() {
            self.harness.view.working_dir.as_deref().unwrap_or_default()
        } else {
            &self.draft.cwd
        }
    }

    fn restricted(&self) -> bool {
        self.managed
            || self.harness.view.read_only
            || matches!(self.host.profile, Profile::Private { .. })
            || (self.target.is_some()
                && (!self.harness.view.online
                    || self.target != self.harness.view.session_id
                    || self.bound.as_ref().is_none_or(|b| b.3)))
    }

    fn local_folders(&self) -> bool {
        !self.restricted() && self.host.profile.is_local()
    }

    fn local_draft(&self) -> bool {
        self.target.is_none()
            && self.harness.view.session_id.is_none()
            && self.local_folders()
            && Path::new(&self.draft.cwd).is_absolute()
    }

    pub(super) fn current_draft_workspace(&self) -> bool {
        let w = &self.workspace.view;
        self.local_draft()
            && w.draft
            && w.host == self.host.name
            && if w.context_only {
                self.draft.context_folders.paths.contains(&w.cwd)
                    && self
                        .folders
                        .working
                        .as_ref()
                        .is_some_and(|primary| primary.view.cwd == self.draft.cwd)
            } else {
                w.cwd == self.draft.cwd
            }
    }

    pub(super) fn local_checkout(&self) -> Option<&str> {
        (self.local_folders() && !self.folder_path().is_empty()).then(|| self.folder_path())
    }

    pub(super) fn using_checkout(&self, root: &str) -> bool {
        self.host.profile.is_local()
            && !root.is_empty()
            && Path::new(self.folder_path()).starts_with(root)
    }

    pub(super) fn refresh_checkout(&mut self, source: u64) {
        self.folders.refresh = Some(Instant::now());
        // Background tabs can retain a diff even when their panel is closed.
        let work = self.folders.working.as_mut().unwrap_or(&mut self.workspace);
        let view = &work.view;
        if self.id != source
            && (view.draft || view.local_owner)
            && !view.busy
            && !view.historical
            && view.git_revision != 0
        {
            work.dispatch(
                if view.branches.is_empty() {
                    "git"
                } else {
                    "branches"
                },
                "",
            );
        }
    }

    fn remote_folders(&self) -> Option<impl FnOnce() -> Overview + Send + use<>> {
        let view = &self.workspace.view;
        if self.host.profile.is_local()
            || self.restricted()
            || self.target.as_deref() != Some(view.session.as_str())
            || self.host.name != view.host
            || self.folder_path() != view.cwd
        {
            return None;
        }
        self.workspace.remote_head()
    }

    fn same_folders(&self) -> bool {
        self.folders.cwd == self.folder_path()
            && self.folders.extra == self.draft.context_folders.paths
    }

    // Only changes of folder, completed turns, successful edits, Git actions
    // and explicit refreshes start work. No filesystem access in state().
    pub(super) fn poll_folders(&mut self, visible: bool) -> bool {
        let mut changed = false;
        if !self.current_draft_workspace() && (self.workspace.view.draft || self.local_draft()) {
            self.folders.working = None;
            if self.local_draft() {
                self.workspace
                    .bind_draft(&self.host.name, &self.draft.cwd, false);
            } else {
                self.workspace.clear();
            }
            changed = true;
        }
        let remote = self.remote_folders();
        if (!self.local_folders() && remote.is_none()) || self.folder_path().is_empty() {
            if !self.folders.cwd.is_empty() {
                self.folders = Folders::default();
                return true;
            }
            return changed;
        }
        if !self.same_folders() {
            self.folders.cwd = self.folder_path().to_owned();
            self.folders
                .extra
                .clone_from(&self.draft.context_folders.paths);
            self.folders.overview = None;
            // Coalesce changes to a draft's typed folder path.
            self.folders.refresh = Some(Instant::now() + Duration::from_millis(120));
            changed = true;
        }
        let folders = &mut self.folders;
        let running = self.harness.view.running;
        let saved = self.workspace.view.notice == "Saved";
        if (folders.running && !running)
            || (!folders.saved && saved)
            || folders.git_revision != self.workspace.view.git_revision
        {
            folders.refresh = Some(Instant::now());
        }
        folders.running = running;
        folders.saved = saved;
        folders.git_revision = self.workspace.view.git_revision;
        if let Some(rx) = &folders.pending {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return changed,
                Ok(mut overview) if folders.refresh.is_none() => {
                    for root in &mut overview.roots {
                        root.can_browse = root.available && self.workspace.view.can_browse;
                    }
                    folders.overview = Some(overview);
                }
                _ => {}
            }
            folders.pending = None;
            changed = true;
        }
        if visible && folders.refresh.is_some_and(|due| Instant::now() >= due) {
            folders.refresh = None;
            let cwd = folders.cwd.clone();
            let extra = folders.extra.clone();
            let (sender, receiver) = mpsc::channel();
            if thread::Builder::new()
                .name("folder-summary".into())
                .spawn(move || {
                    let result = match remote {
                        Some(read) => read(),
                        None => Overview::inspect(&cwd, &extra),
                    };
                    let _ = sender.send(result);
                })
                .is_ok()
            {
                folders.pending = Some(receiver);
            }
            changed = true;
        }
        changed
    }

    pub(super) fn folder_view(&self) -> Value {
        let cwd = self.folder_path();
        let local = self.local_folders();
        let blocked = self.restricted();
        let extra = &self.draft.context_folders.paths;
        let active = if blocked {
            ""
        } else if self.workspace.view.context_only {
            &self.workspace.view.cwd
        } else {
            cwd
        };
        let has_summary = local || self.remote_folders().is_some();
        let mut view = if has_summary
            && self.same_folders()
            && let Some(overview) = &self.folders.overview
        {
            json!(overview)
        } else {
            let mut preview = Overview::default();
            if !cwd.is_empty() {
                let mut primary = Root::new(cwd, true);
                if blocked {
                    primary.path.clear();
                } else {
                    primary.available = !local && self.harness.view.online;
                    primary.can_browse = self.workspace.view.can_browse
                        && (self.target.is_some() || self.current_draft_workspace());
                }
                preview.roots.push(primary);
                if local {
                    preview
                        .roots
                        .extend(extra.iter().take(LIMIT).map(|p| Root::new(p, false)));
                }
            }
            json!(preview)
        };
        view["selected"] = json!(active);
        let editable = !blocked && !self.draft.uncertain && self.sending.is_none();
        view["local_checkout"] = json!(local);
        view["can_switch"] = json!(local && editable);
        view["can_remove"] = json!(local && editable);
        view["remote_switch"] = json!(!local && editable);
        view["can_add"] = json!(local && editable && !cwd.is_empty() && extra.len() < LIMIT);
        view["busy"] = json!(
            has_summary
                && !cwd.is_empty()
                && (!self.same_folders()
                    || self.folders.pending.is_some()
                    || self.folders.refresh.is_some())
        );
        view
    }

    fn select_folder(&mut self, path: &str) -> Result<(), String> {
        if self.restricted()
            || (self.target.is_none() && !self.current_draft_workspace())
            || !self.workspace.view.can_browse
        {
            return Err("Attach this chat to view its files.".into());
        }
        if self.workspace.view.cwd == path {
            return Ok(());
        }
        if self.workspace.view.busy {
            return Err("Wait for the current file operation.".into());
        }
        if self.folder_path() == path {
            if let Some(working) = self.folders.working.take() {
                self.workspace = working;
            }
            return Ok(());
        }
        if !self.local_folders()
            || !self.draft.context_folders.paths.iter().any(|p| p == path)
            || directory(path)? != path
        {
            return Err("Choose a context folder in this chat.".into());
        }
        let mut next = Workspace::default();
        if let Some(session) = &self.target {
            let client = self.harness.client().ok_or("Workspace disconnected.")?;
            next.bind_context(&self.host.name, session, path, Some(client));
        } else {
            next.bind_draft(&self.host.name, path, true);
        }
        if self.folders.working.is_none() {
            self.folders.working = Some(std::mem::take(&mut self.workspace));
        }
        self.workspace = next;
        Ok(())
    }
}

impl Desktop {
    pub(super) fn folder_action(&mut self, action: &str, value: &str) -> Result<(), String> {
        let tab = &mut self.tabs[self.active];
        if tab.restricted() {
            return Err("Folders are unavailable for this chat.".into());
        }
        if action == "select" {
            return tab.select_folder(value);
        }
        if action == "refresh" {
            if tab.local_folders() || tab.remote_folders().is_some() {
                tab.folders.refresh = Some(Instant::now());
            }
            return Ok(());
        }
        if tab.workspace.view.switching {
            return Err("Wait for the branch switch to finish.".into());
        }
        if tab.draft.uncertain || tab.sending.is_some() {
            return Err("Confirm delivery before changing folders.".into());
        }
        if !tab.local_folders() && action != "switch" {
            return Err("This host only exposes the session's working folder.".into());
        }
        match action {
            "remove" => {
                let index = tab
                    .draft
                    .context_folders
                    .paths
                    .iter()
                    .position(|p| p == value)
                    .ok_or("Choose a context folder in this chat.")?;
                if tab.workspace.view.context_only && tab.workspace.view.cwd == value {
                    let primary = tab.folder_path().to_owned();
                    tab.select_folder(&primary)?;
                }
                tab.draft.context_folders.paths.remove(index);
            }
            "add" | "switch" => {
                let path = if !tab.local_folders() {
                    if !Path::new(value).is_absolute() || value.chars().any(char::is_control) {
                        return Err("Enter a folder on the connected machine.".into());
                    }
                    value.into()
                } else if value.is_empty() {
                    let Some(picked) = rfd::FileDialog::new().pick_folder() else {
                        return Ok(());
                    };
                    directory(
                        picked
                            .to_str()
                            .ok_or("Choose a folder with a UTF-8 path.")?,
                    )?
                } else {
                    directory(value)?
                };
                if action == "add" {
                    let mut extra = tab.draft.context_folders.paths.clone();
                    extra.push(path);
                    reminder(true, Some(tab.folder_path()), &extra)?;
                    tab.draft.context_folders.paths = extra;
                } else if tab.target.is_some() {
                    let host = tab.host.clone();
                    self.select(host, None, false, true)?;
                    let new = &mut self.tabs[self.active];
                    new.draft.cwd = path;
                    new.edited = Some(Instant::now());
                    return Ok(());
                } else {
                    tab.draft.context_folders.paths.retain(|p| p != &path);
                    tab.draft.cwd = path;
                }
            }
            _ => return Err("Unknown folder action.".into()),
        }
        tab.edited = Some(Instant::now());
        Ok(())
    }
}
