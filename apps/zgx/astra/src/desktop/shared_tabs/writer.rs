//! Change only the panes this client edited. A read, focus or partial open is
//! never a layout write. Attachments are encoded on the state worker.
use super::{
    Closed, Mark, content,
    document::{self, Cache, Document, Stamp},
    geometry,
};
use crate::profile::Draft;
use jcode_sdk::desktop_state::DesktopStateMirror;
use jcode_session_types::desktop_state::{
    DesktopStateChange as Change, MAX_CHANGES_PER_PUT, MAX_ENTRIES_PER_SPACE, MAX_SPACE_BYTES,
    PanelDoc, PanelKind, Split, SplitLayout, validate_entry,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

pub(super) struct Edit {
    pub pane: String,
    pub panel: String,
    pub session: Option<String>,
    pub local: Stamp,
    pub expected: Stamp,
    pub draft: Draft,
}

#[derive(Default)]
pub(super) struct Write {
    pub rev: u64,
    pub edits: Vec<Edit>,
    pub closed: Vec<Closed>,
    pub order: Vec<Split>,
    pub moved: Option<u64>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Reason {
    Conflict,
    Invalid,
    Hidden,
    Limit,
}

#[derive(Default)]
pub(super) struct Ack {
    pub marked: Vec<(String, Mark)>,
    pub issues: Vec<(String, Stamp, Stamp, Reason)>,
    pub closed: Vec<Closed>,
    pub moved: Option<u64>,
    pub refused: bool,
}

#[derive(Default)]
pub(super) struct Plan {
    pub batches: Vec<Vec<Change>>,
    pub ack: Ack,
}

fn change(m: &DesktopStateMirror, group: &mut Vec<Change>, key: String, value: Option<Value>) {
    if m.get(&key) != value.as_ref() {
        group.push(Change { key, value });
    }
}

fn fits(m: &DesktopStateMirror, batches: &[Vec<Change>]) -> bool {
    let mut sizes: HashMap<_, _> = m
        .keys()
        .filter_map(|k| Some((k, serde_json::to_vec(m.get(k)?).ok()?.len())))
        .collect();
    for batch in batches {
        for c in batch {
            match &c.value {
                Some(v) => {
                    sizes.insert(&c.key, serde_json::to_vec(v).expect("JSON value").len());
                }
                None => {
                    sizes.remove(c.key.as_str());
                }
            }
        }
        if sizes.len() > MAX_ENTRIES_PER_SPACE || sizes.values().sum::<usize>() > MAX_SPACE_BYTES {
            return false;
        }
    }
    true
}

pub(super) fn plan(
    m: &DesktopStateMirror,
    doc: &Document,
    cache: &Cache,
    write: Write,
    root: &Path,
    native: bool,
) -> Plan {
    let mut result = Plan::default();
    let mut present: HashSet<_> = doc.rows.iter().map(|r| r.panel.clone()).collect();
    let mut groups = Vec::new();
    let mut fresh = HashMap::new();
    for edit in write.edits {
        let panel = edit.panel;
        let row = doc.rows.iter().find(|r| r.panel == panel);
        let remote = row.and_then(|r| r.stamp);
        let mut block = |reason| {
            result
                .ack
                .issues
                .push((edit.pane.clone(), edit.local, remote, reason))
        };
        if doc.skipped.contains(&panel)
            || edit.session.as_ref().is_some_and(|id| !cache.known(id))
            || row.is_some_and(|r| r.session.is_some() && r.session != edit.session)
        {
            block(Reason::Hidden);
            continue;
        }
        let Ok(draft) = content::encode(root, &edit.draft, edit.session.is_none()) else {
            block(Reason::Invalid);
            continue;
        };
        let next = draft.map(|d| json!(d));
        let stamp = next.as_ref().map(document::digest);
        if remote != edit.expected && stamp != remote {
            block(Reason::Conflict);
            continue;
        }
        let key = format!("panel/{panel}");
        let definition = json!(PanelDoc {
            v: 1,
            kind: if edit.session.is_some() {
                PanelKind::Session
            } else {
                PanelKind::Compose
            },
            session_id: edit.session.clone(),
            title: None,
            working_dir: None,
        });
        if validate_entry(&key, &definition).is_err() {
            block(Reason::Invalid);
            continue;
        }
        let mut group = vec![];
        if row.is_none() {
            fresh.insert(panel.clone(), panel.clone());
            present.insert(panel.clone());
        }
        if row.is_none_or(|r| r.session != edit.session) {
            change(m, &mut group, key, Some(definition));
        }
        change(m, &mut group, format!("draft/{panel}"), next);
        if !group.is_empty() {
            groups.push(group)
        }
        result.ack.marked.push((
            edit.pane,
            Mark {
                panel,
                session: edit.session,
                local: edit.local,
                remote: stamp,
                detached: false,
            },
        ));
    }

    let mut removed = HashSet::new();
    let mut obsolete = Vec::new();
    for close in write.closed {
        // Don't drop a newer draft that arrived while this client was offline.
        if doc.rows.iter().any(|row| {
            row.panel == close.panel && row.session == close.session && row.stamp == close.remote
        }) && removed.insert(close.panel.clone())
        {
            for prefix in ["panel", "draft"] {
                change(m, &mut obsolete, format!("{prefix}/{}", close.panel), None);
            }
        }
        result.ack.closed.push(close);
    }
    let mut layout = vec![];
    if !fresh.is_empty() || !removed.is_empty() || write.moved.is_some() {
        // On reconnect accept the peer's order, adding just the unpublished
        // panes. Only a local drag/resize can rearrange the existing panes.
        let edited = if write.moved.is_some() || doc.trees.is_empty() {
            let allowed = present.into_iter().map(|k| (k.clone(), k)).collect();
            geometry::map(&write.order, &allowed)
        } else {
            geometry::map(&write.order, &fresh)
        };
        let trees = geometry::merge(&doc.trees, &edited, &removed);
        let slots = geometry::layout(&trees);
        let mapped: HashSet<_> = slots
            .rows
            .iter()
            .flatten()
            .map(|s| s.panel.as_str())
            .collect();
        if fresh.keys().any(|panel| !mapped.contains(panel.as_str())) {
            return Plan::refused(result.ack);
        }
        change(m, &mut layout, "layout".into(), Some(json!(slots)));
        if native {
            let value = json!(SplitLayout { v: 1, trees });
            if validate_entry("splits", &value).is_err() {
                return Plan::refused(result.ack);
            }
            change(m, &mut layout, "splits".into(), Some(value));
        }
    }
    result.ack.moved = write.moved;
    // Keep a panel and its draft together. Publish both layout keys atomically
    // once every new pane exists, and delete only explicitly retired keys.
    let mut batch = Vec::new();
    for group in groups
        .into_iter()
        .chain([layout])
        .chain(obsolete.chunks(2).map(<[_]>::to_vec))
    {
        if group.len() + batch.len() > MAX_CHANGES_PER_PUT {
            result.batches.push(std::mem::take(&mut batch));
        }
        batch.extend(group);
    }
    if !batch.is_empty() {
        result.batches.push(batch)
    }
    if !result.batches.is_empty() && !fits(m, &result.batches) {
        return Plan::refused(result.ack);
    }
    result
}
impl Plan {
    pub fn refused(mut ack: Ack) -> Self {
        ack.issues.extend(
            ack.marked
                .drain(..)
                .map(|(pane, mark)| (pane, mark.local, mark.remote, Reason::Limit)),
        );
        ack.refused = true;
        Self {
            batches: vec![],
            ack,
        }
    }
}
