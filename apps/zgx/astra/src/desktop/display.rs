//! Project safe display values once for all views, including previews and clipboard actions.
use jcode_session_types::assistant_text::{USER_RESPONSE_SHOWN, USER_RESPONSE_TOOL};
use serde_json::{Value, json};

pub(super) mod results;

// The tool receipt is not the answer. Live input arrives as JSON fragments,
// while a restored history row normally carries an object.
fn answer(row: &Value) -> Option<String> {
    let detail = &row["detail"];
    if results::successful(detail)? != USER_RESPONSE_TOOL {
        return None;
    }
    let stored = &detail["tool"]["input"];
    let input = if stored.is_null() {
        &detail["input"]
    } else {
        stored
    };
    let decoded;
    let input = if let Some(s) = input.as_str() {
        decoded = serde_json::from_str::<Value>(s).ok()?;
        &decoded
    } else {
        input
    };
    let output = row["text"].as_str().unwrap_or_default();
    if output.starts_with("Desktop is disconnected.") {
        return None;
    }
    let text = match input["content"].as_str() {
        Some(content) => content,
        None if input.is_null() && output != USER_RESPONSE_SHOWN => output,
        None => return None,
    };
    if text.trim().is_empty() {
        return None;
    }
    let body = super::citations::clean(text);
    match input["title"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        Some(title) => Some(format!(
            "### {}\n\n{body}",
            title.replace(['\r', '\n'], " ")
        )),
        None => Some(body.into_owned()),
    }
}

pub(super) fn project(view: &mut Value, reveal: bool) {
    for row in view["rows"].as_array_mut().into_iter().flatten() {
        let detail = &row["detail"];
        let memory = &detail["memory"];
        let memory_tool = ["name", "tool"].iter().any(|&k| {
            let name = if k == "name" {
                &detail[k]
            } else {
                &detail[k]["name"]
            };
            name.as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case("memory"))
        });
        if row["role"] == "memory" || !memory.is_null() || memory_tool {
            let action = memory["action"].as_str().unwrap_or("unknown");
            let kind = match action {
                "auto_recalled" | "recalled" | "searched" | "listed" | "related" => "Memory read",
                "saved" | "tagged" | "linked" | "forgot" => "Memory write",
                _ => "Memory activity",
            };
            let count = memory["items"].as_array().map(Vec::len).unwrap_or_default();
            let label = if count > 0 {
                format!("{kind} · {action} · {count}")
            } else {
                kind.to_owned()
            };
            if !reveal {
                row["detail"] = json!({"hidden":true, "entries":count});
                row["text"] = json!("Content hidden");
            }
            row["role"] = json!(label);
        } else if row["role"] == "tool"
            && let Some(content) = answer(row)
        {
            row["detail"] = json!({"stats": detail["stats"]});
            row["text"] = Value::String(content);
            row["role"] = json!("assistant");
        } else if row["role"] == "tool"
            && let Some((handle, size)) = row["text"]
                .as_str()
                .and_then(|s| results::receipt(s, detail))
        {
            row["result_ref"] = json!({"handle":handle,"bytes":size});
        } else if matches!(row["role"].as_str(), Some("user" | "human"))
            && let Some(text) = row["text"].as_str()
            && let (visible, true) = jcode_session_types::strip_transcription(text)
        {
            // A saved voice prompt may end with instructions meant only for the model.
            let prompt = jcode_sdk::transcript::user_prompt_text(&visible).unwrap_or_default();
            row["text"] = Value::String(prompt.to_owned());
            row["dictated"] = Value::Bool(true);
        } else if row["role"] == "assistant"
            && let Some(text) = row["text"].as_str()
            && let std::borrow::Cow::Owned(clean) = super::citations::clean(text)
        {
            row["text"] = Value::String(clean);
        }
    }
}

// A failed check can open changes made by an earlier edit in the same turn.
// Mirror workspace::git::receipts boundaries without rebuilding the patch for
// every button. The workspace verifies the attachment again when opened.
pub(super) fn mark_turn_diffs(view: &mut Value, tab: &super::Tab) {
    let workspace = &tab.workspace.view;
    if tab.managed
        || view["online"] != true
        || !workspace.can_browse
        || view["session_id"] != workspace.session
    {
        return;
    }
    let Some(rows) = view["rows"].as_array_mut() else {
        return;
    };
    if rows.len() != tab.harness.view.rows.len() {
        return;
    }
    let starts = |r: &crate::harness::Row| {
        r.role == "user" || r.role.starts_with("Agent ") || r.role.starts_with("Automation ")
    };
    let mut first = 0;
    for turn in tab.harness.view.rows.chunk_by(|_, r| !starts(r)) {
        let end = first + turn.len();
        if starts(&turn[0])
            && turn
                .iter()
                .any(|r| r.role == "tool" && r.has_file_receipt())
        {
            for row in &mut rows[first..end] {
                if matches!(row["role"].as_str(), Some("tool" | "assistant")) {
                    row["turn_diff"] = Value::Bool(true);
                }
            }
        }
        first = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn user_response_preserves_markdown_on_live_and_restored_rows_only_after_success() {
        let payload = json!({"title":"Check","content":"**Done**"});
        let mut view = json!({"rows":[
            {"role":"tool","text":USER_RESPONSE_SHOWN,"detail":{"name":"user_response","input":payload.to_string(),"complete":true}},
            {"role":"tool","text":USER_RESPONSE_SHOWN,"detail":{"tool":{"id":"c","name":"user_response","input":payload},"stats":{"tokens":3}}},
            {"role":"tool","text":"Restored answer","detail":{"tool":{"id":"d","name":"user_response"}}},
            {"role":"tool","text":USER_RESPONSE_SHOWN,"detail":{"tool":{"id":"e","name":"user_response"}}},
            {"role":"tool","text":"pending","detail":{"name":"user_response","input":payload,"complete":false}},
            {"role":"tool","text":"bad","detail":{"name":"user_response","input":payload,"complete":true,"failed":true}},
            {"role":"tool","text":"bad","detail":{"tool":{"name":"user_response","id":"f","input":payload,"is_error":true}}},
            {"role":"tool","text":"bad","detail":{"name":"another_tool","input":payload,"complete":true}}
        ]});
        project(&mut view, false);
        let rows = view["rows"].as_array().unwrap();
        for row in &rows[..2] {
            assert_eq!(row["role"], "assistant");
            assert_eq!(row["text"], "### Check\n\n**Done**");
            assert!(row["detail"]["tool"].is_null());
        }
        assert_eq!(rows[1]["detail"]["stats"]["tokens"], 3);
        assert_eq!(rows[2]["text"], "Restored answer");
        assert_eq!(rows[2]["role"], "assistant");
        assert!(rows[3..].iter().all(|r| r["role"] == "tool"));
    }
    #[test]
    fn memory_is_hidden_before_rendering_and_copying_in_every_shape() {
        let mut view = json!({"rows":[
            {"role":"memory","text":"private fact","detail":{"memory":{"action":"auto_recalled","items":[{"content":"private content"}]}}},
            {"role":"tool","text":"private output","detail":{"tool":{"name":"memory","input":"private query"},"memory":{"action":"saved","items":[]}}},
            {"role":"tool","text":"private stream","detail":{"name":"memory","input":"private arguments"}},
            {"role":"assistant","text":"Visible\u{e200}cite\u{e202}turn1\u{e201}"},
            {"role":"user","text":"Verbatim\u{e200}cite\u{e202}turn1\u{e201}"}
        ]});
        let mut shown = view.clone();
        project(&mut shown, true);
        assert!(shown.to_string().contains("private fact"));
        project(&mut view, false);
        assert!(!view.to_string().contains("private"));
        assert_eq!(view["rows"][0]["role"], "Memory read · auto_recalled · 1");
        assert_eq!(view["rows"][1]["role"], "Memory write");
        assert_eq!(view["rows"][3]["text"], "Visible");
        assert!(view["rows"][4]["text"].as_str().unwrap().contains("turn1"));
    }
}
