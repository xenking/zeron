//! Only open stored results from successful tools in the current attachment.
use super::super::{Desktop, Lua, Rc, RefCell, ScriptHost, Tab, Value};
use crate::harness::Row;
use base64::{Engine, engine::general_purpose::STANDARD};
use jcode_sdk::RuntimeCommand;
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

fn target<'a>(tab: &'a Tab, request: &Value) -> Option<(&'a Row, usize)> {
    let chat = &tab.harness.view;
    let host = chat.host_id.as_deref();
    // A local Jcode daemon can run without an OpenRig identity. Require
    // the SDK's verified local process in that case, never a path fallback.
    let bound = match host {
        Some(id) => !id.is_empty() && request["host"] == id,
        None => request["host"].is_null() && tab.harness.local_runtime().is_some(),
    };
    let session = chat.session_id.as_deref()?;
    if !chat.online
        || chat.read_only
        || tab.managed
        || tab.target.as_deref()? != session
        || tab.host.self_host_id.as_deref() != host
        || request["token"] != tab.token()
        || !bound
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

    Some((row, size))
}

fn assemble(rows: &[Row], handle: &str, size: usize) -> Option<String> {
    if !rows
        .iter()
        .any(|r| successful(&r.detail) == Some("read_result"))
    {
        return None;
    }
    let mut data = vec![None; size];
    let mut lines = Vec::new();
    for row in rows {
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

fn runtime(tab: &Tab) -> Option<(u32, u64)> {
    let view = &tab.harness.view;
    if !view.capabilities.iter().any(|s| s == "stored_result_v1") {
        return None;
    }
    tab.harness.local_runtime()
}

fn verified(
    mut data: Value,
    session: &str,
    call: &str,
    handle: &str,
    size: usize,
) -> Option<String> {
    if data["session_id"] != session
        || data["call_id"] != call
        || data["handle"] != handle
        || data["bytes"].as_u64()? != size as u64
    {
        return None;
    }
    let Value::String(text) = data["text"].take() else {
        return None;
    };
    (text.len() == size && format!("result:{:x}", Sha256::digest(text.as_bytes())) == handle)
        .then_some(text)
}

pub(in crate::desktop) fn install(host: &ScriptHost, app: &Rc<RefCell<Desktop>>) {
    let app = Rc::downgrade(app);
    host.async_action("jcode.stored_result", move |arg| {
        let app = app.clone();
        async move {
            const UNAVAILABLE: &str = "Full output unavailable for this session.";
            let request: Value = serde_json::from_str(&arg.to_json()).map_err(|_| UNAVAILABLE)?;
            let handle = request["handle"].as_str().ok_or(UNAVAILABLE)?.to_owned();
            let session = request["session"].as_str().ok_or(UNAVAILABLE)?.to_owned();
            let (client, call, size, owner) = {
                let desk = app.upgrade().ok_or(UNAVAILABLE)?;
                let desk = desk.borrow();
                let tab = desk.tab();
                let (row, size) = target(tab, &request).ok_or(UNAVAILABLE)?;
                // Older servers and remote sessions can still use complete, verified pages.
                if let Some(text) = assemble(&tab.harness.view.rows, &handle, size) {
                    return Ok(Lua::from(text.as_str()));
                }
                let owner = runtime(tab).ok_or(UNAVAILABLE)?;
                let call = row.trace_call_id().ok_or(UNAVAILABLE)?.to_owned();
                (tab.harness.client().ok_or(UNAVAILABLE)?, call, size, owner)
            };
            let (tx, mut rx) = zgx::task::latest();
            let original = call.clone();
            std::thread::Builder::new()
                .name("astra-stored-result".into())
                .spawn(move || {
                    let cmd = RuntimeCommand::StoredResult;
                    let data = client
                        .runtime_command(&session, cmd, vec![call.clone(), handle.clone()])
                        .ok()
                        .filter(|v| v.command == cmd && v.session_id == session)
                        .and_then(|v| verified(v.data, &session, &call, &handle, size));
                    tx.send(data);
                })
                .map_err(|_| UNAVAILABLE)?;
            let text = rx.recv().await.flatten().ok_or(UNAVAILABLE)?;
            let desk = app.upgrade().ok_or(UNAVAILABLE)?;
            let desk = desk.borrow();
            let tab = desk.tab();
            let (row, current_size) = target(tab, &request).ok_or(UNAVAILABLE)?;
            if runtime(tab) != Some(owner)
                || current_size != size
                || row.trace_call_id() != Some(original.as_str())
            {
                return Err(UNAVAILABLE.into());
            }
            Ok(Lua::from(text.as_str()))
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stored_output_checks_receipt_session_call_size_and_content() {
        let text = "complete · 🦀\r\n";
        let handle = format!("result:{:x}", Sha256::digest(text.as_bytes()));
        let data =
            json!({"session_id":"S","call_id":"C","handle":handle,"bytes":text.len(),"text":text});
        let check = |row| verified(row, "S", "C", &handle, text.len());
        assert_eq!(check(data.clone()).as_deref(), Some(text));
        for (key, value) in [
            ("session_id", json!("T")),
            ("call_id", json!("D")),
            ("handle", json!("result:other")),
            ("bytes", json!(1)),
            ("text", json!("Complete · 🦀\r\n")),
        ] {
            let mut stale = data.clone();
            stale[key] = value;
            assert!(check(stale).is_none(), "{key}");
        }
    }
}
