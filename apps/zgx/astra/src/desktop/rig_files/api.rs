use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use jcode_desktop_openrig::{files_asset, files_request};
use std::collections::BTreeSet;
use url::form_urlencoded::Serializer;

pub(super) const TEXT_LIMIT: usize = 256 * 1024;
const READ_ONLY: &str = "This folder is read only.";
const BAD_REPLY: &str = "OpenRig returned an unexpected file.";
const NO_PREVIEW: &str = "Preview unavailable.";
const IMAGE_LIMIT: usize = 2 * 1024 * 1024;

fn route(verb: &str, host: &str, file: Option<(&str, &str)>) -> String {
    let mut query = Serializer::new(String::new());
    if !host.is_empty() {
        query.append_pair("host", host);
    }
    if let Some((root, path)) = file {
        query.append_pair("root", root);
        query.append_pair("path", path);
    }
    let mut path = format!("/api/files/{verb}");
    let query = query.finish();
    if !query.is_empty() {
        path.push('?');
        path.push_str(&query);
    }
    path
}

fn get(core: &str, path: &str) -> ResultOf<Value> {
    files_request(core, path, None).map_err(|e| match e.status {
        Some(400) => BLOCKED,
        Some(401 | 403) => "File access denied.",
        Some(404) => "Folder or file unavailable.",
        Some(413) => "Too large to preview.",
        _ => OFFLINE,
    })
}

fn component(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 512
        && !matches!(s, "." | "..")
        && !s.contains(['/', '\\'])
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn name(value: &Value) -> ResultOf<String> {
    value
        .as_str()
        .filter(|s| component(s))
        .map(str::to_string)
        .ok_or(BLOCKED)
}

pub(super) fn hosts(core: &str) -> ResultOf<Vec<Machine>> {
    // Only the explicit "Machines" action asks Core to probe its paired registry.
    let value = get(core, "/api/hosts")?;
    let mut ids = BTreeSet::new();
    let mut hosts = vec![];
    for h in value["hosts"].as_array().ok_or(BAD_REPLY)?.iter().take(128) {
        if h["transport"] != "http" || h["self"] == true || h["id"] == "local" {
            continue;
        }
        let id = name(&h["id"])?;
        if !ids.insert(id.clone()) {
            return Err(BAD_REPLY);
        }
        let origin = h["url"].as_str().unwrap_or("").to_string();
        let machine = h["machineId"]
            .as_str()
            .or(h["hostId"].as_str())
            .unwrap_or("")
            .to_string();
        hosts.push(Machine {
            id,
            binding: (origin, machine),
        });
    }
    Ok(hosts)
}

pub(super) fn roots(core: &str, host: &str) -> ResultOf<Vec<Root>> {
    let value = get(core, &route("roots", host, None))?;
    let mut seen = BTreeSet::new();
    value["roots"]
        .as_array()
        .ok_or(BAD_REPLY)?
        .iter()
        .take(128)
        .map(|r| {
            let name = name(&r["name"])?;
            if !seen.insert(name.clone()) {
                return Err(BAD_REPLY);
            }
            let location = r["path"]
                .as_str()
                .filter(|p| p.starts_with('/') && p.len() <= 4096)
                .unwrap_or("")
                .to_owned();
            let studio = r["studioFiles"] == true;
            let writes = r["writes"] == true
                && !location.is_empty()
                && r.get("studioFiles") != Some(&Value::Null)
                && (!studio || value.get("studioFilesUnavailable").is_none());
            Ok(Root {
                name,
                location,
                studio,
                writes,
            })
        })
        .collect()
}

fn payload(core: &str, loc: &Location, verb: &str, path: &str) -> ResultOf<Value> {
    let v = get(core, &route(verb, &loc.host, Some((&loc.root.name, path))))?;
    if v["root"] != loc.root.name || v["path"] != path {
        return Err(BAD_REPLY);
    }
    Ok(v)
}

pub(super) fn folder(core: &str, location: Location) -> ResultOf<Folder> {
    let v = payload(core, &location, "list", &location.path)?;
    let rows = v["entries"].as_array().ok_or(BAD_REPLY)?;
    let mut names = BTreeSet::new();
    let mut entries = Vec::new();
    for row in rows.iter().take(1000) {
        let Ok(n) = name(&row["name"]) else {
            continue;
        };
        if !names.insert(n.clone()) {
            return Err(BAD_REPLY);
        }
        let kind = match row["type"].as_str() {
            Some("file") => "file",
            Some("dir") => "dir",
            _ => "other",
        };
        entries.push(Entry {
            name: n,
            kind: kind.into(),
            size: row["size"].as_u64(),
            mtime: row["mtime"]
                .as_str()
                .filter(|s| s.len() <= 48)
                .unwrap_or("")
                .to_owned(),
        });
    }
    Ok(Folder {
        location,
        truncated: entries.len() != rows.len() || v["truncated"] == true,
        entries,
    })
}

fn encoded(bytes: Vec<u8>) -> Option<String> {
    if bytes.len() > IMAGE_LIMIT
        || !matches!(
            crate::workspace::image_type(&bytes)?,
            "image/png" | "image/jpeg"
        )
    {
        return None;
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    (width > 0
        && height > 0
        && width <= 4096
        && height <= 4096
        && width.saturating_mul(height) <= 2_000_000)
        .then(|| STANDARD.encode(bytes))
}

fn svg(text: &str) -> Option<String> {
    use resvg::tiny_skia::{Pixmap, Transform};
    if text.len() > 96 * 1024 || text.matches('<').take(1025).count() > 1024 {
        return None;
    }
    // No file resolution, data URIs or linked resources, including in defs.
    let lower = text.to_ascii_lowercase();
    if [
        "<!doctype",
        "<!entity",
        "href",
        "<filter",
        "<mask",
        "<pattern",
        "<image",
        "<use",
        "<script",
        "<foreignobject",
    ]
    .iter()
    .any(|part| lower.contains(part))
    {
        return None;
    }
    let opts = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(text, &opts).ok()?;
    let (w, h) = (tree.size().width(), tree.size().height());
    if !(1.0..=4096.0).contains(&w) || !(1.0..=4096.0).contains(&h) {
        return None;
    }
    let scale = (920.0 / w.max(h)).min(2.0);
    let mut png = Pixmap::new((w * scale).ceil() as u32, (h * scale).ceil() as u32)?;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut png.as_mut(),
    );
    encoded(png.encode_png().ok()?)
}

pub(super) fn read(core: &str, loc: &Location, path: &str) -> ResultOf<Document> {
    let name = path
        .rsplit('/')
        .next()
        .filter(|s| component(s))
        .ok_or(BLOCKED)?
        .to_owned();
    let ext = name
        .rsplit_once('.')
        .map(|(_, s)| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
        if !loc.host.is_empty() {
            return Err("Open this image on the paired machine.");
        }
        let bytes = files_asset(core, &route("asset", "", Some((&loc.root.name, path))))
            .map_err(|_| NO_PREVIEW)?;
        let size = bytes.len() as u64;
        let image = Some(encoded(bytes).ok_or(NO_PREVIEW)?);
        return Ok(Document {
            path: path.into(),
            name,
            image,
            size,
            content: String::new(),
            limited: false,
            editable: false,
            mtime: String::new(),
            hash: String::new(),
        });
    }
    let v = payload(core, loc, "read", path)?;
    document(loc, path, name, v)
}

pub(super) fn document(loc: &Location, path: &str, name: String, v: Value) -> ResultOf<Document> {
    let text = v["content"].as_str().ok_or(BAD_REPLY)?;
    if v["binary"] == true || text.contains('\0') {
        return Err("Binary file. Preview unavailable.");
    }
    let size = v["totalBytes"]
        .as_u64()
        .or(v["size"].as_u64())
        .unwrap_or(text.len() as u64);
    let limited = v["truncated"] == true || size != text.len() as u64 || text.len() > TEXT_LIMIT;
    let content = text[..text.floor_char_boundary(TEXT_LIMIT)].to_owned();
    let image = if name.to_ascii_lowercase().ends_with(".svg") && loc.host.is_empty() && !limited {
        svg(&content)
    } else {
        None
    };
    let mtime = v["mtime"].as_str().unwrap_or("").to_owned();
    let hash = v["contentHash"].as_str().unwrap_or("").to_owned();
    let editable = loc.root.writes
        && !limited
        && image.is_none()
        && v["binary"] == false
        && v["truncated"] == false
        && v["size"] == size
        && v.get("resolvedPath").is_none_or(|p| p == path)
        && chrono::DateTime::parse_from_rfc3339(&mtime).is_ok()
        && hash.len() == 64
        && hash.bytes().all(|b| b.is_ascii_hexdigit());
    Ok(Document {
        path: path.into(),
        name,
        content,
        image,
        size,
        limited,
        editable,
        mtime,
        hash,
    })
}

pub(super) fn write(
    core: &str,
    machine: Option<Machine>,
    loc: &Location,
    path: &str,
    mut body: Value,
    binding: std::sync::Weak<()>,
) -> ResultOf<Document> {
    // Aliases, root grants and the document can all change while the editor is open.
    if !loc.host.is_empty() {
        let m = machine.ok_or(CHANGED)?;
        if m.id != loc.host || m.binding.0.is_empty() || !hosts(core)?.contains(&m) {
            return Err(CHANGED);
        }
    }
    if !loc.root.writes || !roots(core, &loc.host)?.contains(&loc.root) {
        return Err(READ_ONLY);
    }
    let current = read(core, loc, path)?;
    if !current.editable
        || body["expectedMtime"] != current.mtime
        || body["expectedContentHash"] != current.hash
    {
        return Err(CONFLICT);
    }
    if loc.root.studio {
        let ms = chrono::DateTime::parse_from_rfc3339(&current.mtime)
            .map_err(|_| CHANGED)?
            .timestamp_millis();
        body = json!({"root":loc.root.name,"path":path,"content":body["content"],"actor":"zeron-jcode","baseMtime":ms});
    }
    let text = body["content"].as_str().ok_or(CHANGED)?.to_owned();
    if binding.strong_count() == 0 {
        return Err(CHANGED);
    }
    files_request(core, &route("write", &loc.host, None), Some(body)).map_err(|e| {
        match e.status {
            Some(409) => CONFLICT,
            Some(401 | 403 | 405) => READ_ONLY,
            Some(404) => "File no longer available.",
            _ => UNKNOWN,
        }
    })?;
    // Verify with a read, never by replaying a write whose receipt was lost.
    let saved = read(core, loc, path).map_err(|_| UNKNOWN)?;
    if saved.limited || saved.content != text {
        return Err(UNKNOWN);
    }
    Ok(saved)
}

// A Press link names only a file in one of this Core's local shared roots.
// It cannot choose a host, a URL, or a path outside the listed directory.
pub(super) fn link(core: &str, root: &str, path: &str) -> ResultOf<Reply> {
    if !component(root) || path.len() > 4096 || !path.split('/').all(component) {
        return Err(BLOCKED);
    }
    let roots = roots(core, "")?;
    let selected = roots
        .iter()
        .find(|r| r.name == root)
        .ok_or(BLOCKED)?
        .clone();
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    let folder = folder(
        core,
        Location {
            host: String::new(),
            root: selected,
            path: parent.into(),
        },
    )?;
    if !folder
        .entries
        .iter()
        .any(|e| e.name == name && e.kind == "file")
    {
        return Err(BLOCKED);
    }
    let doc = read(core, &folder.location, path)?;
    Ok(Reply::Link(roots, folder, doc))
}
