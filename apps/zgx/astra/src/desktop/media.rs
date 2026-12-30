//! Inline editor atoms have opaque, draft-local keys. Their positions are part
//! of the saved text, so cuts, undo, drag and tab switches need no extra index.
//! Only on dispatch do we assign dense Jcode ordinals in reading order.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{io::Read, ops::Range, path::Path};

const PREFIX: &str = "[#draft-";
const GONE: &str = "This attachment is no longer in this draft.";

pub(super) fn marker(path: &Path) -> String {
    let hash = Sha256::digest(path.as_os_str().as_encoded_bytes());
    format!("{PREFIX}{:.24}]", format!("{hash:x}"))
}

fn kind(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" | "jpg" | "jpeg" | "gif" | "webp" => "image",
        "mp4" | "mov" | "webm" => "video",
        _ => "file",
    }
}

fn legacy(text: &str, files: &[PathBuf]) -> String {
    let mut text = text.to_string();
    let (mut images, mut videos) = (0, 0);
    for path in files {
        let key = marker(path);
        let old = match kind(path) {
            "image" => {
                images += 1;
                format!("[#image {images}]")
            }
            "video" => {
                videos += 1;
                format!("[video {videos}]")
            }
            _ => String::new(),
        };
        if !old.is_empty() && text.contains(&old) {
            text = text.replace(&old, &key);
        } else {
            text.push_str(&key);
        }
    }
    text
}

pub(super) fn editor_text(d: &Draft) -> String {
    if d.inline {
        d.text.clone()
    } else {
        legacy(&d.text, &d.files)
    }
}

pub(super) fn has_attachment(draft: &Draft, key: &str) -> bool {
    key.starts_with(PREFIX)
        && (!draft.inline || draft.text.contains(key))
        && draft.files.iter().any(|path| marker(path) == key)
}

pub(super) fn project(d: &Draft, view: &mut Value) {
    view.as_object_mut().unwrap().remove("parked_files");
    if d.files.is_empty() {
        return;
    }
    view["text"] = json!(editor_text(d));
    view["media"] = d
        .files
        .iter()
        .map(|p| json!({"key":marker(p), "kind":kind(p)}))
        .collect();
}

pub(super) fn selection(d: &Draft, arg: &Value) -> Result<Option<Range<usize>>, String> {
    let Some(at) = arg.get("selection") else {
        return Ok(None);
    };
    let text = editor_text(d);
    let first = at["start"].as_u64().unwrap_or(u64::MAX) as usize;
    let last = at["end"].as_u64().unwrap_or(u64::MAX) as usize;
    if text.get(first..last).is_none() || at["text"].as_str() != Some(&text) {
        return Err("Draft changed. Choose the insertion point again.".into());
    }
    Ok(Some(first..last))
}

pub(super) fn insert(d: &mut Draft, selection: Option<Range<usize>>, start: usize) {
    if d.files.len() == start {
        return;
    }
    if !d.inline {
        d.text = legacy(&d.text, &d.files[..start]);
    }
    let end = d.text.len();
    let add: String = d.files[start..].iter().map(|p| marker(p)).collect();
    let range = selection.unwrap_or(end..end);
    let caret = range.start + add.len();
    d.text.replace_range(range, &add);
    d.caret = (caret < d.text.len()).then_some(caret);
    d.inline = true;
}

// Passive lanes list attachments separately. Draft copies to another machine
// explicitly carry text only, with no attachment keys or names.
pub(super) fn plain(d: &Draft) -> String {
    d.files
        .iter()
        .fold(d.text.clone(), |text, path| text.replace(&marker(path), ""))
}

// Editor undo cannot survive closing a window. Retire its detached private
// copies only after the shortened draft wins the same optimistic save check.
pub(super) fn finish(tab: &mut Tab, store: &Store) -> Result<(), String> {
    let mut detached = Vec::new();
    let d = &mut tab.draft;
    let prior = (d.files.clone(), d.parked_files.clone());
    let mut retire = |files: &mut Vec<PathBuf>, text: &str, inline: bool| {
        if inline {
            files.retain(|p| {
                if text.contains(&marker(p)) {
                    true
                } else {
                    detached.push(p.clone());
                    false
                }
            });
        }
    };
    if !d.uncertain {
        retire(&mut d.files, &d.text, d.inline);
        retire(&mut d.parked_files, &d.parked, d.parked_inline);
    }
    if !detached.is_empty() {
        tab.edited = Some(Instant::now());
    }
    if let Err(error) = tab.save(store) {
        // Preserve the unsaved copies on a write conflict.
        (tab.draft.files, tab.draft.parked_files) = prior;
        return Err(error);
    }
    for p in detached {
        store.discard(&p);
    }
    Ok(())
}

pub(super) fn wire(d: &Draft) -> Result<(String, Vec<PathBuf>), String> {
    if !d.inline {
        return Ok((d.text.clone(), d.files.clone()));
    }
    let mut pending = d.text.as_str();
    let mut content = String::new();
    let mut files = Vec::new();
    let mut keys = std::collections::HashMap::new();
    let mut labels = std::collections::HashMap::new();
    let mut documents = 0;
    let (mut images, mut videos) = (0, 0);
    for p in &d.files {
        keys.insert(marker(p), p);
    }
    while let Some((left, tail)) = pending.split_once(PREFIX) {
        content.push_str(left);
        pending = tail;
        let Some(id) = tail
            .get(..24)
            .filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()) && tail[24..].starts_with(']'))
        else {
            content.push_str(PREFIX);
            continue;
        };
        let key = format!("{PREFIX}{id}]");
        let path = *keys.get(&key).ok_or(GONE)?;
        let label = labels.entry(key).or_insert_with(|| {
            files.push(path.clone());
            match kind(path) {
                "image" => {
                    images += 1;
                    format!("[#image {images}]")
                }
                "video" => {
                    videos += 1;
                    format!("[video {videos}]")
                }
                _ => {
                    documents += 1;
                    // The server already appends named file descriptors. Mark
                    // inline references only when more input follows.
                    if tail[25..].trim().is_empty() {
                        String::new()
                    } else {
                        format!("[#file {documents}]")
                    }
                }
            }
        });
        content.push_str(label);
        pending = &tail[25..];
    }
    content.push_str(pending);
    Ok((content, files))
}

// The SVG for a chip is constructed from our own, decoded pixels. Never
// interpolate a file name, original vector document or untrusted URL here.
pub(super) fn thumbnail(image: &zgx::image::ImageData) -> Option<String> {
    let buffer =
        image::RgbaImage::from_raw(image.width(), image.height(), image.pixels().to_vec())?;
    let small = image::DynamicImage::ImageRgba8(buffer).thumbnail(156, 96);
    let mut bytes = std::io::Cursor::new(Vec::new());
    small.write_to(&mut bytes, image::ImageFormat::Png).ok()?;
    let data = STANDARD.encode(bytes.into_inner());
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="156" height="96" viewBox="0 0 156 96"><defs><clipPath id="c"><rect width="156" height="96" rx="12"/></clipPath></defs><image width="156" height="96" preserveAspectRatio="xMidYMid slice" clip-path="url(#c)" xlink:href="data:image/png;base64,{data}"/></svg>"##
    ))
}

fn lookup(desk: &Desktop, args: &Value) -> Option<PathBuf> {
    let tab = desk.tab();
    if args["token"] != tab.token() || tab.managed {
        return None;
    }
    let key = args["key"].as_str()?;
    let path = tab.draft.files.iter().find(|p| marker(p) == key)?;
    if path.parent()?.parent()? != desk.store.directory() || !editor_text(&tab.draft).contains(key)
    {
        return None;
    }
    Some(path.clone())
}

pub(super) fn read(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    profile::open_private(path)
        .ok()?
        .take((16 << 20) + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= 16 << 20).then_some(bytes)
}

pub(super) fn preview(
    bytes: Vec<u8>,
    picture: bool,
    thumb: bool,
) -> Option<(Value, Option<std::sync::Arc<zgx::image::ImageData>>)> {
    if picture {
        crate::workspace::image_type(&bytes)?;
        let image = zgx_gpu::assets::decode_image_kept(bytes.into()).ok()?;
        if thumb {
            return Some((json!({"svg":thumbnail(&image)?}), None));
        }
        return Some((json!({}), Some(image)));
    }
    if bytes.len() <= 1 << 20
        && !bytes.contains(&0)
        && let Ok(text) = std::str::from_utf8(&bytes)
    {
        return Some((json!({"text":text}), None));
    }
    Some((json!({"size":bytes.len()}), None))
}

pub(super) fn install(host: &ScriptHost, app: &Rc<RefCell<Desktop>>) {
    // The editor owns compact thumbnails. Full-size bitmaps are only for the
    // current preview gallery. A late decode cannot reopen a closed gallery.
    let gallery = Rc::new(std::cell::Cell::new(0u64));
    let closed = gallery.clone();
    let weak = Rc::downgrade(app);
    host.action("astra.close_draft_media", move |owner| {
        let Some(app) = weak.upgrade() else { return };
        let Ok(mut desk) = app.try_borrow_mut() else {
            return;
        };
        let token = desk.tab().token();
        if owner != Lua::from(token.as_str()) {
            return;
        }
        closed.set(closed.get().wrapping_add(1));
        let Some(host) = desk.image_host.clone() else {
            return;
        };
        let prefix = format!("{token}-{PREFIX}");
        desk.image_names.retain(|name| {
            if !name.starts_with(&prefix) {
                return true;
            }
            host.image(name, None);
            false
        });
    });
    let weak = Rc::downgrade(app);
    host.async_action("astra.draft_media", move |payload| {
        let gallery = gallery.clone();
        let opened = gallery.get();
        let weak = weak.clone();
        async move {
            let args: Value = serde_json::from_str(&payload.to_json()).map_err(|_| GONE)?;
            let path = lookup(
                &*weak.upgrade().ok_or(GONE)?.try_borrow().map_err(|_| GONE)?,
                &args,
            )
            .ok_or(GONE)?;
            let thumb = args["thumbnail"] == true;
            let (tx, mut rx) = zgx::task::latest();
            let input = path.clone();
            std::thread::Builder::new()
                .name("astra-attachment".into())
                .spawn(move || {
                    let result = read(&input)
                        .and_then(|bytes| preview(bytes, kind(&input) == "image", thumb));
                    tx.send(result);
                })
                .map_err(|_| GONE)?;
            let (mut data, image) = rx.recv().await.flatten().ok_or(GONE)?;
            let desk = weak.upgrade().ok_or(GONE)?;
            let mut desk = desk.try_borrow_mut().map_err(|_| GONE)?;
            if (!thumb && gallery.get() != opened) || lookup(&desk, &args).as_ref() != Some(&path) {
                return Err(GONE.into());
            }
            if let Some(image) = image {
                let key = format!("{}-{}", desk.tab().token(), marker(&path));
                let host = desk.image_host.clone().ok_or(GONE)?;
                data["src"] = json!(format!("host:{key}"));
                desk.image_names.insert(key.clone());
                drop(desk);
                host.image(&key, Some(image));
            }
            Lua::from_json(&data.to_string()).ok_or_else(|| GONE.to_owned())
        }
    });
}
