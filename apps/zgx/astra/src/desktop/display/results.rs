//! Jcode exposes read_result to tools, not to SDK clients. Only combine
//! successful byte or line pages already present in this exact attachment.
use super::super::{Desktop, Lua, Rc, RefCell, ScriptHost, Value};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};

pub(super) fn successful(detail: &Value) -> Option<&str> {
    let tool = &detail["tool"];
    if !detail["memory"].is_null()
        || detail["hidden"] == true
        || detail["failed"] == true
        || !detail["error"].is_null()
        || tool["is_error"] == true
    {
        return None;
    }
    if tool["id"].is_string() {
        tool["name"].as_str()
    } else if detail["complete"] == true {
        detail["name"].as_str()
    } else {
        None
    }
}

// Both receipt forms are emitted by Jcode's result_artifact. An arbitrary
// result: fragment, path, URL or embedded log line is never a reference.
pub(super) fn receipt(text: &str, detail: &Value) -> Option<(String, usize)> {
    if !matches!(successful(detail)?, "codemode" | "exec" | "desktop") {
        return None;
    }
    let text = text
        .strip_prefix("result:\n")
        .or_else(|| text.strip_prefix("console:\n"))
        .unwrap_or(text);
    let (count, tail) = text
        .strip_prefix("Result stored (")?
        .split_once(" bytes)")?;
    let size = count.parse::<usize>().ok()?;
    let mut lines = tail.lines();
    let head = lines.next()?;
    let handle = if let Some(id) = head.strip_prefix(": ") {
        id.strip_suffix(". Use read_result.")
            .unwrap_or(id)
            .to_owned()
    } else if head == ". Use read_result." {
        let wire = lines.next()?;
        if wire.len() > 16 * 1024 {
            return None;
        }
        let object: Value = serde_json::from_str(wire).ok()?;
        if object["bytes"].as_u64()? != size as u64 {
            return None;
        }
        object["handle"].as_str()?.to_owned()
    } else {
        return None;
    };
    let hash = handle.strip_prefix("result:")?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some((handle, size))
}

// Repeated requests and overlaps are common. Never let a later page replace
// a byte from a different response, even if the final hash would match.
fn fill(data: &mut [Option<u8>], start: usize, bytes: &[u8]) -> Option<usize> {
    let end = start.checked_add(bytes.len())?;
    for (slot, &byte) in data.get_mut(start..end)?.iter_mut().zip(bytes) {
        if slot.is_some_and(|old| old != byte) {
            return None;
        }
        *slot = Some(byte);
    }
    Some(end)
}

fn resolve(tab: &super::super::Tab, request: &Value) -> Option<String> {
    let chat = &tab.harness.view;
    let host = chat.host_id.as_deref().filter(|id| !id.is_empty())?;
    let session = chat.session_id.as_deref()?;
    if !chat.online
        || chat.read_only
        || tab.managed
        || tab.target.as_deref()? != session
        || tab.host.self_host_id.as_deref()? != host
        || request["token"] != tab.token()
        || request["host"] != host
        || request["session"] != session
    {
        return None;
    }
    let row = chat
        .rows
        .iter()
        .find(|r| r.role == "tool" && request["id"] == r.id)?;
    let (handle, size) = receipt(&row.text, &row.detail)?;
    if request["handle"] != handle || size == 0 || size > 1 << 20 {
        return None;
    }

    let mut data = vec![None; size];
    let mut lines = Vec::new();
    for row in &chat.rows {
        let d = &row.detail;
        if row.role != "tool" || successful(d) != Some("read_result") {
            continue;
        }
        let input = if d["tool"]["input"].is_null() {
            &d["input"]
        } else {
            &d["tool"]["input"]
        };
        let parsed;
        let input = if let Some(raw) = input.as_str() {
            let Ok(value) = serde_json::from_str::<Value>(raw) else {
                continue;
            };
            parsed = value;
            &parsed
        } else {
            input
        };
        let select = &input["select"];
        if input["handle"] != handle || !matches!(select["kind"].as_str(), Some("bytes" | "lines"))
        {
            continue;
        }
        // read_result caps the encoded items at 8 KiB, plus a JSON envelope.
        if row.text.len() > 8 * 1024 + 64 {
            return None;
        }
        let offset = if select["offset"].is_null() {
            0
        } else {
            usize::try_from(select["offset"].as_u64()?).ok()?
        };
        if select["kind"] == "lines" {
            lines.push((offset, row.text.as_str()));
            continue;
        }
        let page: Value = serde_json::from_str(&row.text).ok()?;
        let bytes = STANDARD.decode(page["data"].as_str()?).ok()?;
        if page["encoding"] != "base64"
            || page["offset"].as_u64()? != offset.min(size) as u64
            || page["bytes"].as_u64()? != bytes.len() as u64
            || (bytes.is_empty() && offset < size)
            || bytes.len() > 4096
        {
            return None;
        }
        fill(&mut data, offset.min(size), &bytes)?;
    }

    // Line offsets count physical lines, including original CRLFs. Locate
    // them in one forward scan of the bytes assembled so far.
    lines.sort_unstable_by_key(|(offset, _)| *offset);
    let (mut line, mut cursor) = (0, 0);
    for (offset, raw) in lines {
        let page: Value = serde_json::from_str(raw).ok()?;
        let items = page["items"].as_array()?;
        if items.is_empty() {
            continue; // EOF or oversized line, which can still arrive as bytes.
        }
        if items.len() > 256 || offset > size {
            return None;
        }
        while line < offset {
            if data.get(cursor).copied().flatten()? == b'\n' {
                line += 1;
            }
            cursor += 1;
        }
        let mut end = cursor;
        for item in items {
            let text = item.as_str()?;
            end = fill(&mut data, end, text.as_bytes())?;
            if text.is_empty()
                || text.strip_suffix('\n').unwrap_or(text).contains('\n')
                || (!text.ends_with('\n') && end != size)
            {
                return None;
            }
        }
        if !page["next_offset"].is_null()
            && page["next_offset"].as_u64()? != (offset + items.len()) as u64
        {
            return None;
        }
    }
    let data: Vec<u8> = data.into_iter().collect::<Option<_>>()?;
    if format!("result:{:x}", Sha256::digest(&data)) != handle {
        return None;
    }
    String::from_utf8(data).ok()
}

pub(in crate::desktop) fn install(host: &ScriptHost, app: &Rc<RefCell<Desktop>>) {
    let app = Rc::downgrade(app);
    host.function("jcode.stored_result", move |arg| {
        let Some(desk) = app.upgrade() else {
            return Lua::Nil;
        };
        let Ok(request) = serde_json::from_str(&arg.to_json()) else {
            return Lua::Nil;
        };
        resolve(desk.borrow().tab(), &request).map_or(Lua::Nil, |s| Lua::from(s.as_str()))
    });
}
