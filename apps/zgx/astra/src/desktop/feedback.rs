//! Feedback fields share the editor and preview with chat. Only the local,
//! active field can resolve an opaque marker to bytes. The question worker
//! owns persisted Ask drafts, other controls hold temporary snapshots here.
use super::*;
use crate::harness::ReplyFile;
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;

const CHANGED: &str = "The reply changed. Attach the file again.";
const TOO_MANY: &str = "Attach up to 8 files, 10 MiB each and 20 MiB in total.";

struct Entry {
    scope: String,
    key: String,
    file: ReplyFile,
}

pub(super) fn retired(arg: &Value) -> Vec<String> {
    arg["retired"]
        .as_array()
        .into_iter()
        .flatten()
        .take(8)
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect()
}

#[derive(Default)]
pub(super) struct Files {
    entries: Vec<Entry>,
}

impl Files {
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn clear_key(&mut self, scope: &str, key: &str) {
        self.entries.retain(|e| e.scope != scope || e.key != key);
    }

    pub(super) fn take_rig(
        &self,
        key: &str,
        text: &str,
    ) -> Result<(String, Vec<ReplyFile>), String> {
        self.take("rig", key, text)
    }

    // Keep the snapshots through failure and undo. The service consumes a
    // numbered copy, in the order the user put the objects in this field.
    pub(super) fn take(
        &self,
        scope: &str,
        key: &str,
        text: &str,
    ) -> Result<(String, Vec<ReplyFile>), String> {
        if !text.contains("[#draft-") {
            return Ok((text.into(), Vec::new()));
        }
        let tag = if scope == "queue" { "reply" } else { "file" };
        if text.contains(&format!("[#{tag} ")) {
            return Err(format!(
                "Remove typed [#{tag} …] references before attaching a file."
            ));
        }
        let mut wire = String::new();
        let mut files = Vec::new();
        let mut tail = text;
        let mut numbers = HashMap::new();
        while let Some((prefix, rest)) = tail.split_once("[#draft-") {
            let (id, after) = rest.split_once(']').ok_or(CHANGED)?;
            let entry = self
                .entries
                .iter()
                .find(|e| e.scope == scope && e.key == key && e.file.id == id)
                .ok_or(CHANGED)?;
            let index = numbers.entry(id).or_insert_with(|| {
                files.push(entry.file.clone());
                files.len()
            });
            wire.push_str(prefix);
            wire.push_str(&format!("[#{tag} {index}]"));
            tail = after;
        }
        wire.push_str(tail);
        Ok((wire, files))
    }

    pub(super) fn view(&self) -> Vec<Value> {
        self.entries
            .iter()
            .map(|e| {
                json!({
                    "id":e.file.id,"scope":e.scope,"key":e.key,"name":e.file.name,
                    "mime":e.file.mime(true).ok(),"size":e.file.bytes.len()
                })
            })
            .collect()
    }

    fn add(
        &mut self,
        scope: &str,
        key: &str,
        files: Vec<ReplyFile>,
        retired: &[String],
    ) -> Result<(), String> {
        // Keep cut objects for Undo while space permits. Only reclaim an
        // explicitly absent object of this field, and only for a valid batch.
        let same = |e: &Entry| e.scope == scope && e.key == key;
        let keep = |e: &Entry| !same(e) || !retired.contains(&e.file.id);
        let size = files.iter().map(|f| f.bytes.len()).sum::<usize>();
        let check = |reclaim: bool| {
            let all = self.entries.iter().filter(|e| !reclaim || keep(e));
            let here = all.clone().filter(|e| same(e));
            if files.len() + here.clone().count() > 8
                || size + here.map(|e| e.file.bytes.len()).sum::<usize>() > 20 << 20
            {
                return Err(TOO_MANY);
            }
            if files.len() + all.clone().count() > 32
                || size + all.map(|e| e.file.bytes.len()).sum::<usize>() > 64 << 20
            {
                return Err("Finish a reply before adding more files.");
            }
            Ok(())
        };
        if check(false).is_err() {
            check(true)?;
            self.entries.retain(keep);
        }
        self.entries.extend(files.into_iter().map(|file| Entry {
            scope: scope.into(),
            key: key.into(),
            file,
        }));
        Ok(())
    }
}

#[test]
fn retired_files_are_reclaimed_only_on_pressure_and_only_in_their_own_field() {
    let mut drafts = Files::default();
    let file = |n: usize| ReplyFile {
        id: format!("{n:032x}"),
        name: "review.txt".into(),
        bytes: Arc::from(&b"a"[..]),
    };
    let cut = vec![file(0).id];
    drafts.add("report", "note", vec![file(0)], &[]).unwrap();
    drafts
        .add("report", "note", (1..8).map(file).collect(), &cut)
        .unwrap();
    assert_eq!(drafts.entries.len(), 8, "Undo is still possible");
    drafts.add("side", "follow", vec![file(9)], &cut).unwrap();
    assert!(
        drafts
            .add("report", "note", vec![file(10)], &[file(9).id])
            .is_err()
    );
    assert!(
        drafts
            .add("report", "note", vec![file(11), file(12)], &cut)
            .is_err()
    );
    let text = format!("[#draft-{}]", &cut[0]);
    assert!(drafts.take("report", "note", &text).is_ok());
    drafts.add("report", "note", vec![file(13)], &cut).unwrap();
    assert!(drafts.take("report", "note", &text).is_err());
    drafts.clear_key("report", "note");
    assert_eq!(drafts.entries.len(), 1);
    assert_eq!(drafts.entries[0].file.id, file(9).id);
}

pub(super) fn select(
    store: &Store,
    arg: &Value,
    image: Option<&zgx::image::ImageData>,
    modern: bool,
) -> Result<Vec<ReplyFile>, String> {
    let paths: Vec<PathBuf> = if image.is_some() {
        vec!["Pasted image.png".into()]
    } else if let Some(paths) = arg.get("paths") {
        serde_json::from_value(paths.clone()).map_err(|_| "Choose regular files.")?
    } else {
        let dialog = rfd::FileDialog::new();
        let dialog = if modern {
            dialog
        } else {
            dialog.add_filter("Images", &["png", "jpg", "jpeg", "webp"])
        };
        dialog.pick_files().unwrap_or_default()
    };
    if paths.len() > 8 {
        return Err(TOO_MANY.into());
    }
    let mut total = 0;
    paths
        .into_iter()
        .map(|path| {
            let snapshot = if let Some(image) = image {
                store.stage_image(image, &[])
            } else {
                store.stage(&path, &[])
            }
            .map_err(|_| "Choose a readable regular file within the attachment limit.")?;
            let bytes = media::read(&snapshot);
            store.discard(&snapshot);
            let file = ReplyFile {
                id: Uuid::new_v4().simple().to_string(),
                name: path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .ok_or("Invalid file name")?
                    .into(),
                bytes: bytes.ok_or("Could not read the selected file.")?.into(),
            };
            file.mime(modern)?;
            total += file.bytes.len();
            if total > 20 << 20 {
                return Err(TOO_MANY.into());
            }
            Ok(file)
        })
        .collect()
}

impl Tab {
    pub(super) fn prune_replies(&mut self) {
        let v = &self.harness.view;
        self.replies.entries.retain(|e| {
            if e.scope == "rig" {
                return true;
            }
            if self.managed || !v.online || v.read_only || self.target != v.session_id {
                return false;
            }
            match e.scope.as_str() {
                "queue" => v.queue.iter().any(|q| q.id == e.key),
                "side" => v.side.as_ref().is_some_and(|c| c.id == e.key),
                "report" => v.surfaces.iter().any(|card| card.has_input(&e.key)),
                "review" => {
                    self.workspace.view.session == v.session_id.as_deref().unwrap_or_default()
                }
                _ => false,
            }
        });
    }
}

impl Desktop {
    pub(super) fn prune_rig_files(&mut self) {
        if self.tab().replies.entries.is_empty() {
            return;
        }
        let mut files = std::mem::take(&mut self.tabs[self.active].replies.entries);
        files.retain(|e| e.scope != "rig" || self.keep_rig_files(&e.key));
        self.tabs[self.active].replies.entries = files;
    }

    fn accepts_feedback(&self, scope: &str, key: &str) -> bool {
        let tab = self.tab();
        let v = &tab.harness.view;
        if key.is_empty() || key.len() > 2048 {
            return false;
        }
        if scope == "rig" {
            return self.can_attach_rig(key);
        }
        let Some(session) = &v.session_id else {
            return false;
        };
        if tab.managed
            || !v.online
            || v.read_only
            || tab.target.as_ref() != Some(session)
            || tab.check_direct_route(&self.rig, session).is_err()
        {
            return false;
        }
        match scope {
            "queue" => v.queue.iter().any(|q| q.id == key),
            "side" => v
                .side
                .as_ref()
                .is_some_and(|c| c.id == key && !c.running && !c.unconfirmed),
            "report" => {
                v.capabilities
                    .iter()
                    .any(|v| v == jcode_sdk::api::REPLY_ATTACHMENTS_CAPABILITY)
                    && v.surfaces.iter().any(|c| c.has_input(key))
            }
            "review" => tab.workspace.view.session == *session && tab.workspace.view.path == key,
            _ => false,
        }
    }

    pub(super) fn reply_file(
        &mut self,
        arg: &Value,
        image: Option<&zgx::image::ImageData>,
    ) -> Result<(), String> {
        let scope = arg["scope"].as_str().ok_or(CHANGED)?;
        let key = arg["key"].as_str().ok_or(CHANGED)?;
        if arg["discard"] == true {
            self.tabs[self.active].replies.clear_key(scope, key);
            return Ok(());
        }
        if !self.accepts_feedback(scope, key) {
            return Err(CHANGED.into());
        }
        let modern = !matches!(scope, "side" | "queue")
            || self
                .tab()
                .harness
                .view
                .capabilities
                .iter()
                .any(|v| v == "file_attachments_v1");
        let files = select(&self.store, arg, image, modern)?;
        self.tabs[self.active]
            .replies
            .add(scope, key, files, &retired(arg))
    }

    // A review stages a local copy in the main draft. No send, upload or
    // new session runs here, and a failed batch leaves both editors alone.
    fn adopt_review(&mut self, args: &Value) -> Result<Value, String> {
        let tab = self.tab();
        let path = args["path"].as_str().ok_or(CHANGED)?;
        let line = args["line"].as_u64().filter(|n| *n > 0).ok_or(CHANGED)?;
        if args["token"] != tab.token()
            || !self.accepts_feedback("review", path)
            || tab.draft.uncertain
            || tab.sending.is_some()
            || tab.harness.view.session_id.as_deref() != args["session"].as_str()
        {
            return Err(CHANGED.into());
        }
        let before = media::editor_text(&tab.draft);
        if args["before"].as_str() != Some(&before) {
            return Err("Draft changed. Try adding the comment again.".into());
        }
        let body = args["body"].as_str().ok_or(CHANGED)?;
        let (_, files) = tab.replies.take("review", path, body)?;
        if files.is_empty() {
            return Err(CHANGED.into());
        }
        let mut next = tab.draft.clone();
        let start = next.files.len();
        let key = tab.key();
        let mut text = body.to_owned();
        let mut stage = || -> Result<(), String> {
            for file in &files {
                let staged = self
                    .store
                    .stage_reply(&file.name, &file.bytes, &next.files)
                    .map_err(
                        |_| "Cannot add the files to this draft. Check its size and try again.",
                    )?;
                text = text.replace(&format!("[#draft-{}]", file.id), &media::marker(&staged));
                next.files.push(staged);
            }
            let gap = if before.is_empty() { "" } else { "\n\n" };
            next.text = format!("{before}{gap}Review {path}:{line}\n{text}");
            next.inline = true;
            media::wire(&next)?;
            self.store
                .save(&key, &mut next)
                .map_err(|_| "Could not save the draft. Review the current chat.".to_owned())
        };
        if let Err(error) = stage() {
            for p in &next.files[start..] {
                self.store.discard(p);
            }
            return Err(error);
        }
        let tab = &mut self.tabs[self.active];
        tab.edited = None;
        tab.draft = next;
        tab.replies.clear_key("review", path);
        self.dirty = true;
        let mut draft = json!(tab.draft);
        media::project(&tab.draft, &mut draft);
        Ok(draft)
    }

    fn reply_lookup(&self, args: &Value) -> Option<ReplyFile> {
        if args["token"] != self.tab().token() {
            return None;
        }
        let target = &args["target"];
        let id = args["id"].as_str()?;
        let scope = target["scope"].as_str()?;
        if scope == "ask" {
            let tab = self
                .tabs
                .iter()
                .find(|t| target["source"] == t.token() && self.decision_visible(t))?;
            let v = &tab.harness.view;
            let d = v.decisions.iter().find(|d| {
                target["stamp"] == d.stamp && !d.blocked && v.session_id.as_ref() == Some(&d.owner)
            })?;
            let meta = d
                .images
                .iter()
                .find(|m| m["id"] == id && m["inline"] == true)?;
            if meta["question"] != target["question"]
                || meta["label"] != target["label"]
                || meta["field"] != target["field"]
            {
                return None;
            }
            d.attachment(id)
        } else {
            let key = target["key"].as_str()?;
            if !self.accepts_feedback(scope, key) {
                return None;
            }
            self.tab()
                .replies
                .entries
                .iter()
                .find(|e| e.key == key && e.scope == scope && e.file.id == id)
                .map(|e| e.file.clone())
        }
    }
}

pub(super) fn install(host: &ScriptHost, app: &Rc<RefCell<Desktop>>) {
    let weak = Rc::downgrade(app);
    host.function("astra.adopt_review", move |payload| {
        let Some(app) = weak.upgrade() else {
            return Lua::Nil;
        };
        let Ok(mut desk) = app.try_borrow_mut() else {
            return Lua::Nil;
        };
        let Ok(args) = serde_json::from_str::<Value>(&payload.to_json()) else {
            return Lua::Nil;
        };
        match desk.adopt_review(&args) {
            Ok(draft) => Lua::from_json(&draft.to_string()).unwrap_or(Lua::Nil),
            Err(error) => {
                desk.notice = error;
                desk.dirty = true;
                Lua::Nil
            }
        }
    });
    let weak = Rc::downgrade(app);
    host.async_action("astra.feedback_media", move |payload| {
        let weak = weak.clone();
        async move {
            let args: Value = serde_json::from_str(&payload.to_json()).map_err(|_| CHANGED)?;
            let file = weak
                .upgrade()
                .ok_or(CHANGED)?
                .try_borrow()
                .map_err(|_| CHANGED)?
                .reply_lookup(&args)
                .ok_or(CHANGED)?;
            let image = file.mime(true)?.starts_with("image/");
            let thumb = args["thumbnail"] == true;
            let bytes = file.bytes.clone();
            let (tx, mut rx) = zgx::task::latest();
            std::thread::Builder::new()
                .name("astra-reply".into())
                .spawn(move || {
                    tx.send(media::preview(bytes.to_vec(), image, thumb));
                })
                .map_err(|_| CHANGED)?;
            let (mut data, image) = rx.recv().await.flatten().ok_or(CHANGED)?;
            let desk = weak.upgrade().ok_or(CHANGED)?;
            let mut desk = desk.try_borrow_mut().map_err(|_| CHANGED)?;
            let now = desk.reply_lookup(&args).ok_or(CHANGED)?;
            if !Arc::ptr_eq(&now.bytes, &file.bytes) {
                return Err(CHANGED.into());
            }
            if let Some(image) = image {
                let key = format!("{}-reply-{}", desk.tab().token(), file.id);
                let host = desk.image_host.clone().ok_or(CHANGED)?;
                data["src"] = json!(format!("host:{key}"));
                desk.image_names.insert(key.clone());
                drop(desk);
                host.image(&key, Some(image));
            }
            Lua::from_json(&data.to_string()).ok_or_else(|| CHANGED.into())
        }
    });
}
