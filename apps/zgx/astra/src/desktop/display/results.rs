//! Jcode exposes read_result to tools, not to SDK clients. Only combine
//! successful byte pages already present in this exact attachment.
use super::super::{Desktop, Lua, Rc, RefCell, ScriptHost, Value};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

fn successful(detail: &Value) -> Option<&str> {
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
    if !matches!(successful(detail)?, "codemode" | "exec") {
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

    let mut pages = BTreeMap::new();
    for row in &chat.rows {
        let d = &row.detail;
        if row.role != "tool" || successful(d) != Some("read_result") {
            continue;
        }
        let parsed;
        let input = if let Some(raw) = d["input"].as_str() {
            let Ok(value) = serde_json::from_str::<Value>(raw) else {
                continue;
            };
            parsed = value;
            &parsed
        } else {
            &d["tool"]["input"]
        };
        let select = &input["select"];
        if input["handle"] != handle || select["kind"] != "bytes" {
            continue;
        }
        if row.text.len() > 8 * 1024 {
            return None;
        }
        let page: Value = serde_json::from_str(&row.text).ok()?;
        let offset = page["offset"].as_u64()?;
        let bytes = STANDARD.decode(page["data"].as_str()?).ok()?;
        if page["encoding"] != "base64"
            || select["offset"].as_u64().unwrap_or(0) != offset
            || page["bytes"].as_u64()? != bytes.len() as u64
            || bytes.is_empty()
            || bytes.len() > 4096
            || offset.saturating_add(bytes.len() as u64) > size as u64
        {
            return None;
        }
        if let Some(prior) = pages.get(&offset) {
            if prior != &bytes {
                return None;
            }
        } else {
            pages.insert(offset, bytes);
        }
    }
    let mut data = Vec::new();
    for (offset, bytes) in pages {
        if offset != data.len() as u64 {
            return None;
        }
        data.extend(bytes);
    }
    if data.len() != size || format!("result:{:x}", Sha256::digest(&data)) != handle {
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
