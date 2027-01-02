//! This space is per daemon. GPUI's "desktop" stays a read-only import.
use super::{
    content::{self, Content},
    geometry,
};
use jcode_sdk::desktop_state::DesktopStateMirror;
use jcode_session_types::desktop_state::{
    DraftDoc, LayoutDoc, MAX_ENTRIES_PER_SPACE, MAX_SPACE_BYTES, PanelDoc, PanelKind, Split,
    SplitLayout, validate_entry,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

pub(super) const SPACE: &str = "zeron-tabs";
pub(super) type Digest32 = [u8; 32];
pub(super) type Stamp = Option<Digest32>;

pub(super) fn digest(v: &Value) -> Digest32 {
    Sha256::digest(serde_json::to_vec(v).expect("JSON document")).into()
}

// The Desktop format accepts dots, but never use one to address a native session.
pub(super) fn native_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[derive(Clone)]
pub(super) struct Row {
    pub panel: String,
    pub session: Option<String>,
    pub title: String,
    pub project: Option<String>,
    pub stamp: Stamp,
    pub content: Content,
}
#[derive(Default)]
pub(super) struct Document {
    pub rev: u64,
    pub rows: Vec<Row>,
    pub trees: Vec<Split>,
    pub skipped: HashSet<String>,
    by_panel: HashMap<String, usize>,
    by_session: HashMap<String, usize>,
}
impl Document {
    pub fn panel(&self, panel: &str) -> Option<&Row> {
        self.by_panel.get(panel).map(|i| &self.rows[*i])
    }
    pub fn session(&self, id: &str) -> Option<&Row> {
        self.by_session.get(id).map(|i| &self.rows[*i])
    }
}

// Never re-read 95 other drafts or request 95 other titles for one keystroke.
#[derive(Default)]
pub(super) struct Cache {
    names: HashMap<String, Option<String>>,
    drafts: HashMap<String, Option<(Digest32, Content, usize)>>,
}
impl Cache {
    pub fn size(&self, mirror: &DesktopStateMirror, key: &str) -> usize {
        // Draft bytes dominate a shared window. Reuse the length computed
        // during decoding rather than encoding every sibling on each edit.
        if let Some(panel) = key.strip_prefix("draft/")
            && let Some(Some((_, _, size))) = self.drafts.get(panel)
        {
            return *size;
        }
        serde_json::to_vec(mirror.get(key).expect("live key"))
            .expect("JSON value")
            .len()
    }
    pub fn invalidate(&mut self, key: &str) {
        if let Some(panel) = key.strip_prefix("draft/") {
            self.drafts.remove(panel);
        }
    }
    pub fn lookup(
        &mut self,
        ids: impl IntoIterator<Item = String>,
        resolve: impl FnOnce(Vec<String>) -> Result<HashMap<String, String>, ()>,
    ) -> Result<(), ()> {
        let missing: HashSet<_> = ids
            .into_iter()
            .filter(|id| !self.names.contains_key(id))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let mut names = resolve(missing.iter().cloned().collect())?;
        for id in missing {
            self.names.insert(id.clone(), names.remove(&id));
        }
        Ok(())
    }
    pub fn known(&self, id: &str) -> bool {
        self.names.get(id).is_some_and(Option::is_some)
    }

    pub fn read(
        &mut self,
        m: &DesktopStateMirror,
        resolve: impl FnOnce(Vec<String>) -> Result<HashMap<String, String>, ()>,
    ) -> Result<Document, ()> {
        let mut doc = Document {
            rev: m.rev(),
            ..Default::default()
        };
        let Some(raw) = m.get("layout") else {
            return Ok(doc);
        };
        let layout: LayoutDoc =
            serde_json::from_value(validate_entry("layout", raw).map_err(|_| ())?)
                .map_err(|_| ())?;
        let splits: Option<SplitLayout> = m
            .get("splits")
            .and_then(|v| validate_entry("splits", v).ok())
            .and_then(|v| serde_json::from_value(v).ok());
        doc.trees = geometry::decode(&layout, splits.as_ref());
        let mut ids = HashSet::new();
        let mut present = HashSet::new();
        let mut budget = MAX_SPACE_BYTES;
        for slot in layout.rows.into_iter().flatten() {
            let panel = slot.panel;
            if !present.insert(panel.clone()) || present.len() > MAX_ENTRIES_PER_SPACE {
                return Err(());
            }
            doc.skipped.insert(panel.clone());
            let key = format!("panel/{panel}");
            let Some(def) = m
                .get(&key)
                .and_then(|v| validate_entry(&key, v).ok())
                .and_then(|v| serde_json::from_value::<PanelDoc>(v).ok())
            else {
                continue;
            };
            if (def.kind == PanelKind::Session) != def.session_id.is_some()
                || def
                    .session_id
                    .as_ref()
                    .is_some_and(|id| !native_id(id) || !ids.insert(id.clone()))
            {
                continue;
            }
            let (stamp, content) = if let Some(raw) = m.get(&format!("draft/{panel}")) {
                let Some((stamp, content, len)) =
                    self.drafts.entry(panel.clone()).or_insert_with(|| {
                        let bytes = serde_json::to_vec(raw).ok()?;
                        let doc = serde_json::from_value::<DraftDoc>(raw.clone()).ok()?;
                        Some((
                            Sha256::digest(&bytes).into(),
                            content::decode(doc).ok()?,
                            bytes.len(),
                        ))
                    })
                else {
                    continue;
                };
                budget = budget.checked_sub(*len).ok_or(())?;
                (Some(*stamp), content.clone())
            } else {
                (None, Content::default())
            };
            doc.rows.push(Row {
                panel,
                session: def.session_id,
                title: String::new(),
                project: def.working_dir,
                stamp,
                content,
            });
        }
        self.drafts.retain(|k, _| present.contains(k));
        self.names.retain(|k, _| ids.contains(k));
        self.lookup(ids, resolve)?;
        doc.rows.retain_mut(|r| {
            r.title = if let Some(id) = &r.session {
                let Some(Some(name)) = self.names.get(id) else {
                    return false;
                };
                name.clone()
            } else {
                r.content.title()
            };
            doc.skipped.remove(&r.panel);
            true
        });
        // Build once per revision on the state worker. Both cold tab titles
        // and draft reconciliation look up every row during a refresh.
        for (i, row) in doc.rows.iter().enumerate() {
            doc.by_panel.insert(row.panel.clone(), i);
            if let Some(id) = &row.session {
                doc.by_session.insert(id.clone(), i);
            }
        }
        Ok(doc)
    }
}
