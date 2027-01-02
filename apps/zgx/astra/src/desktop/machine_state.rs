//! Explicit, one-way restore from the same "desktop" space used by Jcode
//! Desktop. No writer, background subscriber, session attach or prompt replay.
use super::*;
use jcode_sdk::desktop_state::DesktopStateSnapshot;
use jcode_session_types::desktop_state::{
    DESKTOP_STATE_CAPABILITY, DraftDoc, FocusDoc, LayoutDoc, MAX_ENTRIES_PER_SPACE,
    MAX_SPACE_BYTES, PanelDoc, PanelKind, validate_entry,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};
pub(super) mod content;

pub(super) struct Request {
    token: String,
    result: Receiver<Result<Plan, String>>,
}

#[derive(Default)]
struct Plan {
    tabs: Vec<Panel>,
    skipped: usize,
}

struct Panel {
    key: String,
    row: usize,
    width: f32,
    session: Option<String>,
    directory: Option<String>,
    content: content::DraftContent,
    focused: bool,
}

const INVALID: &str = "This machine returned an invalid Desktop snapshot.";

fn plan(snapshot: DesktopStateSnapshot) -> Result<Plan, String> {
    if snapshot.space != "desktop" || snapshot.entries.len() > MAX_ENTRIES_PER_SPACE {
        return Err(INVALID.into());
    }
    let mut budget = MAX_SPACE_BYTES;
    let mut entries = HashMap::new();
    for entry in snapshot.entries {
        if entry.rev > snapshot.rev || entries.contains_key(&entry.key) {
            return Err(INVALID.into());
        }
        let trusted = if let Some(raw) = entry.value {
            let size = serde_json::to_vec(&raw).map_err(|_| INVALID)?.len();
            budget = budget.checked_sub(size).ok_or(INVALID)?;
            validate_entry(&entry.key, &raw).ok()
        } else {
            None
        };
        // Distinguish an absent draft from a present but rejected document.
        entries.insert(entry.key, trusted);
    }
    if entries.is_empty() {
        return Ok(Plan::default());
    }
    let layout: LayoutDoc =
        serde_json::from_value(entries.remove("layout").flatten().ok_or(INVALID)?)
            .map_err(|_| INVALID)?;
    let focus: Option<FocusDoc> = entries
        .remove("focus")
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok());
    let mut plan = Plan::default();
    let mut media = content::Budget::new();
    // Desktop saves up to four workspaces with horizontal panels.
    for (row, slots) in layout.rows.into_iter().take(4).enumerate() {
        for slot in slots {
            plan.skipped += 1;
            let id = slot.panel;
            let Some(raw) = entries.remove(&format!("panel/{id}")).flatten() else {
                continue;
            };
            let Ok(panel) = serde_json::from_value::<PanelDoc>(raw) else {
                continue;
            };
            if (panel.kind == PanelKind::Session) != panel.session_id.is_some() {
                continue;
            }
            let content = match entries.remove(&format!("draft/{id}")) {
                None => content::DraftContent::default(),
                Some(Some(raw)) => {
                    let Ok(draft) = serde_json::from_value::<DraftDoc>(raw) else {
                        continue;
                    };
                    let Some(content) = media.read(draft) else {
                        continue;
                    };
                    content
                }
                Some(None) => continue,
            };
            let focused = focus
                .as_ref()
                .is_some_and(|f| f.row as usize == row && f.panel.as_ref() == Some(&id));
            plan.tabs.push(Panel {
                key: id,
                row,
                width: slot.width.clamp(0.05, 8.0),
                session: panel.session_id,
                directory: panel.working_dir,
                content,
                focused,
            });
            plan.skipped -= 1;
        }
    }
    Ok(plan)
}

fn pane_key(host: &Host, panel: &str) -> String {
    // A remote panel name is never a local draft key or an existing pane ID.
    let digest = Sha256::digest(format!(
        "desktop\0{}\0{}\0{panel}",
        host.key(),
        host.self_host_id.as_deref().unwrap_or_default()
    ));
    uuid::Uuid::from_slice(&digest[..16]).unwrap().to_string()
}

impl Desktop {
    fn restore_ready(&self) -> bool {
        let tab = self.tab();
        let view = &tab.harness.view;
        view.online
            && tab.target == view.session_id
            && !tab.managed
            && !view.read_only
            && !matches!(tab.host.profile, Profile::Private { .. })
            && self.recording.is_none()
            && !view.transcribing
            && view.transcript.is_none()
            && !view
                .host_id
                .as_deref()
                .is_some_and(|host| self.rig.is_checking(host))
            && view
                .capabilities
                .iter()
                .any(|cap| cap == DESKTOP_STATE_CAPABILITY)
    }

    pub(super) fn machine_info(&self) -> Value {
        let transport = match &self.tab().host.profile {
            Profile::ThisMac { .. } => "This Mac",
            Profile::Local { .. } => "Local",
            Profile::Ssh { .. } => "SSH",
            Profile::Iroh { .. } => "Iroh",
            Profile::Paired { .. } => "Paired",
            Profile::Private { .. } => "OpenRig",
        };
        let note = self
            .machine_note
            .as_ref()
            .filter(|(t, _)| t == &self.tab().token())
            .map(|(_, m)| m);
        let mut info = json!({"transport":transport,"can_restore":self.restore_ready(),"restoring":self.restore_request.is_some(),"note":note});
        self.shared_info(&mut info);
        info
    }

    pub(super) fn restore_tabs(&mut self) -> Result<(), String> {
        if self.restore_request.is_some() || !self.restore_ready() {
            return Err("Desktop restore is unavailable for this connection.".into());
        }
        let tab = self.tab();
        let token = tab.token();
        let profile = tab.host.profile.clone();
        // A fresh composer owns a catalog connection but no session yet.
        let active = tab
            .harness
            .search_client()
            .ok_or("This machine disconnected.")?;
        let (sender, result) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("desktop-read".into())
            .spawn(move || {
                let snapshot = profile.desktop_snapshot(&active).and_then(plan);
                let _ = sender.send(snapshot);
            })
            .map_err(|_| "Could not start Desktop restore.")?;
        self.machine_note = None;
        self.restore_request = Some(Request { token, result });
        Ok(())
    }

    pub(super) fn poll_restore(&mut self) -> bool {
        let Some(request) = &self.restore_request else {
            return false;
        };
        if self.tab().token() != request.token || !self.restore_ready() {
            self.restore_request = None;
            return true;
        }
        let result = match request.result.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("Desktop restore interrupted.".into()),
            Ok(result) => result,
        };
        self.restore_request = None;
        match result {
            Ok(plan) => {
                let note = self.apply_tabs(plan);
                self.machine_note = Some((self.tab().token(), note));
            }
            Err(error) => self.notice = error,
        }
        true
    }

    fn apply_tabs(&mut self, plan: Plan) -> String {
        let source = self.tab();
        let host = source.host.clone();
        let key = host.key();
        let active = self.active;
        let view = &source.harness.view;
        let keep_focus = !source.draft.text.is_empty()
            || !source.draft.files.is_empty()
            || source.draft.route != Default::default()
            || !source.draft.context_folders.is_empty()
            || source.draft.uncertain
            || source.sending.is_some();
        let mut sessions = HashSet::new();
        let mut directories = HashSet::new();
        let needed = plan
            .tabs
            .iter()
            .filter_map(|p| p.session.as_deref())
            .collect::<HashSet<_>>();
        let paths = plan
            .tabs
            .iter()
            .filter_map(|p| p.directory.as_deref())
            .collect::<HashSet<_>>();
        for row in &view.catalog {
            if !needed.contains(row.id.as_str())
                && !row
                    .working_dir
                    .as_deref()
                    .is_some_and(|dir| paths.contains(dir))
            {
                continue;
            }
            if row.archived
                || row.worker.is_some()
                || row.parent_id.is_some()
                || view.host_id.as_ref().is_some_and(|host| {
                    self.rig.managed().contains(&(host.clone(), row.id.clone()))
                })
                || source.check_direct_route(&self.rig, &row.id).is_err()
            {
                continue;
            }
            sessions.insert(row.id.clone());
            directories.extend(row.working_dir.clone());
        }

        let (mut added, mut kept, mut skipped) = (0, 0, plan.skipped);
        let mut rows = vec![Vec::new(); 4];
        let mut focus = None;
        for panel in plan.tabs {
            // A snapshot cannot grant a route to an unknown session, seat,
            // arbitrary local path or another host.
            if panel
                .session
                .as_ref()
                .is_some_and(|id| !sessions.contains(id))
                || panel
                    .directory
                    .as_ref()
                    .is_some_and(|cwd| !directories.contains(cwd))
            {
                skipped += 1;
                continue;
            }
            let pane = pane_key(&host, &panel.key);
            if let Some(index) = self.tabs.iter().position(|t| {
                t.pane == pane
                    || (panel.session.is_some() && t.host.key() == key && t.target == panel.session)
            }) {
                let old = &self.tabs[index];
                if old.host.key() != key
                    || old.target != panel.session
                    || old.managed
                    || old.host.self_host_id != host.self_host_id
                {
                    skipped += 1;
                    continue;
                }
                if panel.focused {
                    focus = Some(index);
                }
                kept += 1;
                continue;
            }
            if self
                .insert(host.clone(), panel.session, false, false, pane)
                .is_err()
            {
                skipped += 1;
                continue;
            }
            let index = self.active;
            let tab = &mut self.tabs[index];
            // A closed local draft, even one deliberately cleared, wins.
            if tab.draft.base.is_none() {
                tab.draft.text = panel.content.text;
                tab.draft.pastes = panel.content.pastes;
                if tab.target.is_none() {
                    tab.draft.route = panel.content.route;
                }
                tab.draft.cwd = panel.directory.unwrap_or_default();
                tab.edited = Some(Instant::now());
                let staged = panel.content.images.iter().all(|bytes| {
                    let Ok(path) = self.store.stage_desktop_image(bytes, &tab.draft.files) else {
                        return false;
                    };
                    tab.draft.files.push(path);
                    true
                });
                if !staged || tab.save(&self.store).is_err() {
                    if tab.draft.base.is_none() {
                        for path in &tab.draft.files {
                            self.store.discard(path);
                        }
                    }
                    self.tabs.pop();
                    skipped += 1;
                    continue;
                }
            }
            if panel.focused {
                focus = Some(index);
            }
            rows[panel.row].push((tab.pane.clone(), panel.width));
            added += 1;
        }
        // Only new leaves get an initial geometry. Subsequent edits and
        // launches use the same persisted split trees as every Zeron tab.
        rows.retain(|r| !r.is_empty());
        self.imported_rows = rows;
        self.focus(if keep_focus {
            active
        } else {
            focus.unwrap_or(active)
        });
        let mut note = if added == 0 {
            "No new tabs".into()
        } else {
            format!("{added} restored offline")
        };
        if kept > 0 {
            note.push_str(&format!(" · {kept} already open"));
        }
        if skipped > 0 {
            note.push_str(&format!(" · {skipped} skipped"));
        }
        if added > 0 && !self.tab().harness.view.online {
            note.push_str(". Connect to load the restored tabs.");
        }
        note
    }
}

#[cfg(test)]
mod tests;
