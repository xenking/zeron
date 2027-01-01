//! Portable draft content for zeron-tabs. A peer supplies bytes, never a local path.
use crate::{
    desktop::{
        machine_state::content::{Budget, malformed_choice},
        media,
    },
    harness::{DraftRoute, pastes::Paste},
    profile::{Draft, Store},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use jcode_session_types::{
    desktop_state::{DraftAttachment, DraftDoc, MAX_ENTRY_BYTES},
    paste_label, paste_marker,
};
use rustix::fs::{Mode, OFlags, openat};
use std::{
    collections::HashMap, fs::File, io::Read, os::unix::fs::MetadataExt, path::Path, sync::Arc,
};

const PASTE: &str = "application/x-jcode-pasted-text";
const FILE: &str = "application/octet-stream";

// Open both components relative to pinned, owner-only directories. A stale
// undo entry, symlink or hard link cannot expand what a draft can publish.
fn staged(root: &Path, path: &Path, limit: usize) -> Result<Vec<u8>, ()> {
    let dir = path.parent().ok_or(())?;
    let name = dir.file_name().ok_or(())?;
    if !root.is_absolute()
        || dir.parent() != Some(root)
        || !name.as_encoded_bytes().starts_with(b"upload-")
    {
        return Err(());
    }
    let open = |base: &File, id: &std::ffi::OsStr, flags: OFlags| {
        openat(
            base,
            id,
            flags | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map(File::from)
        .map_err(|_| ())
    };
    let private = |f: &File| {
        let m = f.metadata().map_err(|_| ())?;
        (m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0)
            .then_some(m)
            .ok_or(())
    };
    let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let home = File::from(rustix::fs::open(root, flags, Mode::empty()).map_err(|_| ())?);
    private(&home)?;
    let folder = open(&home, name, flags)?;
    private(&folder)?;
    let file = open(&folder, path.file_name().ok_or(())?, OFlags::RDONLY)?;
    let meta = private(&file)?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > limit as u64 {
        return Err(());
    }
    let mut data = Vec::new();
    file.take(meta.len() + 1)
        .read_to_end(&mut data)
        .map_err(|_| ())?;
    (data.len() as u64 == meta.len()).then_some(data).ok_or(())
}

fn regular(name: &str) -> bool {
    let path = Path::new(name);
    name.len() <= 255
        && !name.trim().is_empty()
        && path.file_name().and_then(|p| p.to_str()) == Some(name)
        && !name.contains(['\\', ':'])
        && !name.chars().any(char::is_control)
        && !matches!(
            path.extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "png" | "jpeg" | "jpg" | "webp" | "gif" | "mp4" | "mov" | "webm"
        )
}

fn check(doc: &DraftDoc) -> Result<(), ()> {
    if doc.v != 1
        || doc.text.contains('\0')
        || doc.text.contains("[#draft-")
        || !doc.text.is_char_boundary(doc.cursor as usize)
        || doc.attachments.len() > 128
        || malformed_choice(doc)
        || doc.model.as_ref().is_some_and(|m| m.contains('@'))
        || doc.text.len() > MAX_ENTRY_BYTES
        || serde_json::to_vec(doc).map_err(|_| ())?.len() > MAX_ENTRY_BYTES
    {
        return Err(());
    }
    Ok(())
}

// Match only in the source. Pasted code can itself contain literal chip labels.
fn tokens(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.match_indices('[').filter_map(|(at, _)| {
        let tail = &text[at..];
        let end = tail.bytes().take(64).position(|b| b == b']')?;
        (!tail[1..end].contains('[')).then_some((at, &tail[..=end]))
    })
}

// Translate the insertion point as a chip changes representation. Snap a
// cursor inside a label to its end. A chip is one atomic item in the editor.
fn remap(caret: &mut usize, at: usize, old: usize, new: usize) {
    if *caret > at {
        *caret = at + new + caret.saturating_sub(at + old);
    }
}

fn replace_keys<'a>(
    text: &str,
    mut caret: usize,
    replacement: impl Fn(&str) -> Option<&'a str>,
) -> (String, usize) {
    let mut result = String::with_capacity(text.len());
    let mut last = 0;
    for (i, key) in tokens(text) {
        if let Some(value) = replacement(key) {
            result.push_str(&text[last..i]);
            remap(&mut caret, result.len(), key.len(), value.len());
            result.push_str(value);
            last = i + key.len();
        }
    }
    result.push_str(&text[last..]);
    (result, caret)
}

pub(super) fn encode(root: &Path, draft: &Draft, compose: bool) -> Result<Option<DraftDoc>, ()> {
    if draft.uncertain || draft.text.len() > MAX_ENTRY_BYTES {
        return Err(());
    }
    let mut doc = DraftDoc {
        v: 1,
        text: String::new(),
        cursor: 0,
        model: None,
        reasoning_effort: None,
        attachments: vec![],
    };
    if compose
        && !draft.route.blocked
        && !draft.route.model.as_ref().is_some_and(|m| m.contains('@'))
    {
        doc.model.clone_from(&draft.route.model);
        doc.reasoning_effort.clone_from(&draft.route.effort);
    }
    let source = media::editor_text(draft);
    let mut caret = draft
        .caret
        .filter(|&i| source.is_char_boundary(i))
        .unwrap_or(source.len());
    if source.is_empty() && doc.model.is_none() && doc.reasoning_effort.is_none() {
        return Ok(None);
    }
    let files: HashMap<_, _> = draft.files.iter().map(|p| (media::marker(p), p)).collect();
    let pastes: HashMap<_, _> = draft
        .pastes
        .iter()
        .map(|p| (paste_marker(p.anchor), &p.text))
        .collect();
    let mut labels: HashMap<&str, String> = HashMap::new();
    let (mut images, mut names, mut snippets) = (0, 0, 0);
    let mut budget = Budget::new();
    let mut remaining = MAX_ENTRY_BYTES;
    let mut last = 0;
    for (pos, key) in tokens(&source) {
        if let Some(label) = labels.get(key) {
            doc.text.push_str(&source[last..pos]);
            remap(&mut caret, doc.text.len(), key.len(), label.len());
            doc.text.push_str(label);
            last = pos + key.len();
            continue;
        }
        let (label, mime, name, bytes) = if let Some(path) = files.get(key) {
            let data = staged(root, path, remaining)?;
            let name = path.file_name().and_then(|n| n.to_str()).ok_or(())?;
            if let Some(mime) = crate::workspace::image_type(&data) {
                budget.image(mime, &data).ok_or(())?;
                images += 1;
                (format!("[#image {images}]"), mime, None, data)
            } else if regular(name) {
                names += 1;
                (
                    format!("[#file {names}]"),
                    FILE,
                    Some(name.to_owned()),
                    data,
                )
            } else {
                return Err(());
            }
        } else if let Some(text) = pastes.get(key) {
            if text.len() > remaining || text.contains('\0') {
                return Err(());
            }
            snippets += 1;
            (
                paste_label(snippets, text),
                PASTE,
                None,
                text.as_bytes().to_vec(),
            )
        } else {
            continue;
        };
        if source.contains(&label) || doc.attachments.len() >= 128 {
            return Err(());
        }
        let data = STANDARD.encode(bytes);
        remaining = remaining.checked_sub(data.len()).ok_or(())?;
        doc.attachments.push(DraftAttachment {
            media_type: mime.into(),
            label: Some(name.unwrap_or_else(|| label.clone())),
            data,
        });
        doc.text.push_str(&source[last..pos]);
        remap(&mut caret, doc.text.len(), key.len(), label.len());
        doc.text.push_str(&label);
        if mime != PASTE {
            labels.insert(key, label);
        }
        last = pos + key.len();
    }
    doc.text.push_str(&source[last..]);
    if (1..=snippets).any(|n| doc.text.contains(&paste_marker(n))) {
        return Err(());
    }
    doc.cursor = caret.try_into().map_err(|_| ())?;
    check(&doc)?;
    Ok(Some(doc))
}

#[derive(Clone, Debug, Default)]
pub(super) struct Content(Arc<Decoded>);

#[derive(Default)]
struct Decoded {
    title: String,
    text: String,
    caret: usize,
    route: DraftRoute,
    pastes: Vec<Paste>,
    files: Vec<(String, Option<String>, Vec<u8>)>,
}

impl std::fmt::Debug for Decoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedDraft")
            .field("files", &self.files.len())
            .finish_non_exhaustive()
    }
}

pub(super) fn decode(doc: DraftDoc) -> Result<Content, ()> {
    check(&doc)?;
    let mut out = Decoded {
        text: doc.text,
        caret: doc.cursor as usize,
        route: DraftRoute {
            model: doc.model,
            effort: doc.reasoning_effort,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut budget = Budget::new();
    let (mut names, mut images) = (0, 0);
    let mut last = 0;
    for a in doc.attachments {
        let bytes = STANDARD.decode(&a.data).map_err(|_| ())?;
        let label = a.label.ok_or(())?;
        let (key, name) = match a.media_type.as_str() {
            PASTE => {
                let text = String::from_utf8(bytes).map_err(|_| ())?;
                let anchor = out.pastes.len() as u32 + 1;
                let marker = paste_marker(anchor);
                if text.contains('\0')
                    || label != paste_label(anchor, &text)
                    || out.text.contains(&marker)
                    || out.text.matches(&label).count() != 1
                {
                    return Err(());
                }
                let pos = out.text.find(&label).filter(|p| *p >= last).ok_or(())?;
                remap(&mut out.caret, pos, label.len(), marker.len());
                out.text.replace_range(pos..pos + label.len(), &marker);
                last = pos + marker.len();
                out.pastes.push(Paste { anchor, text });
                continue;
            }
            FILE if regular(&label) && crate::workspace::image_type(&bytes).is_none() => {
                names += 1;
                (format!("[#file {names}]"), Some(label))
            }
            mime @ ("image/png" | "image/jpeg" | "image/gif" | "image/webp") => {
                images += 1;
                if label != format!("[#image {images}]") {
                    return Err(());
                }
                budget.image(mime, &bytes).ok_or(())?;
                (label, None)
            }
            _ => return Err(()),
        };
        last = out.text.find(&key).filter(|p| *p >= last).ok_or(())? + key.len();
        out.files.push((key, name, bytes));
    }
    let line = out.text.lines().next().unwrap_or_default();
    let keys = out
        .files
        .iter()
        .map(|f| f.0.as_str())
        .collect::<std::collections::HashSet<_>>();
    let (first, _) = replace_keys(line, 0, |key| {
        (keys.contains(key) || key.starts_with("[#paste ")).then_some("")
    });
    out.title = first
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    Ok(Content(Arc::new(out)))
}

impl Content {
    pub(super) fn model_hint(&self) -> &DraftRoute {
        &self.0.route
    }

    pub(super) fn title(&self) -> String {
        if self.0.title.is_empty() {
            "New chat".into()
        } else {
            self.0.title.clone()
        }
    }

    pub(super) fn apply(&self, store: &Store, draft: &mut Draft, compose: bool) -> Result<(), ()> {
        if draft.uncertain {
            return Err(());
        }
        let mut files = Vec::new();
        let mut labels = HashMap::new();
        let root = store.directory();
        for (label, name, data) in &self.0.files {
            // A text/cursor change repeats all payloads. Reuse only this
            // tab's private slot after validating both path and exact bytes.
            let unchanged = draft.files.get(files.len()).filter(|path| {
                name.as_ref()
                    .is_none_or(|n| path.file_name() == Some(n.as_ref()))
                    && staged(&root, path, data.len()).is_ok_and(|bytes| bytes == *data)
            });
            let staged = if let Some(path) = unchanged {
                Ok(path.clone())
            } else if let Some(name) = name {
                store.stage_reply(name, data, &files)
            } else {
                store.stage_desktop_image(data, &files)
            };
            let Ok(path) = staged else {
                for p in files.iter().filter(|p| !draft.files.contains(p)) {
                    store.discard(p);
                }
                return Err(());
            };
            labels.insert(label.as_str(), media::marker(&path));
            files.push(path);
        }
        draft.files = files;
        let (text, caret) = replace_keys(&self.0.text, self.0.caret, |key| {
            labels.get(key).map(String::as_str)
        });
        draft.caret = (caret < text.len()).then_some(caret);
        draft.text = text;
        draft.inline = !draft.files.is_empty();
        draft.pastes.clone_from(&self.0.pastes);
        // Account-qualified models are intentionally omitted on the wire.
        // Absence of that hint cannot reset the local provider or effort.
        let private_choice = self.0.route.model.is_none()
            && draft
                .route
                .model
                .as_deref()
                .is_some_and(|m| m.contains('@'));
        if compose && !draft.route.blocked && !private_choice {
            if draft.route.model != self.0.route.model {
                draft.route = self.0.route.clone();
            } else {
                draft.route.effort.clone_from(&self.0.route.effort);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
