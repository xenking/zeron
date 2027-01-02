//! Project safe display values once for all views, including previews and clipboard actions.
use super::{Lua, Tab};
use crate::harness::RowData;
use jcode_session_types::assistant_text::{USER_RESPONSE_SHOWN, USER_RESPONSE_TOOL};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Weak;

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

#[cfg(test)]
pub(super) fn project(view: &mut Value, reveal: bool) {
    for row in view["rows"].as_array_mut().into_iter().flatten() {
        project_row(row, reveal);
    }
}

fn project_row(row: &mut Value, reveal: bool) {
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

// Only the visible panes of the last frame. The weak handle prevents address
// reuse without retaining large tool results. A writer changes identity via
// Arc::make_mut even when the renderer holds the sole weak reference.
#[derive(Default)]
pub(super) struct Frame(HashMap<(*const RowData, bool, bool), (Weak<RowData>, Lua)>);

impl Frame {
    fn rows(&mut self, previous: &Frame, tab: &Tab, active: bool, online: bool) -> Option<Lua> {
        let view = &tab.harness.view;
        let workspace = &tab.workspace.view;
        let reveal = active && tab.reveal_memory;
        let diffs = active
            && online
            && !tab.managed
            && workspace.can_browse
            && view.session_id.as_ref() == Some(&workspace.session);
        let starts = |r: &crate::harness::Row| {
            r.role == "user" || r.role.starts_with("Agent ") || r.role.starts_with("Automation ")
        };
        let mut rows = Vec::with_capacity(view.rows.len());
        for turn in view.rows.chunk_by(|_, r| !starts(r)) {
            let diff = diffs
                && starts(&turn[0])
                && turn
                    .iter()
                    .any(|r| r.role == "tool" && r.has_file_receipt());
            for row in turn {
                let identity = row.identity();
                let include_diff = diff && matches!(row.role.as_str(), "tool" | "assistant");
                let key = (identity.as_ptr(), reveal, include_diff);
                let item = if let Some((_, display)) = previous.0.get(&key) {
                    display.clone()
                } else {
                    let mut data = json!(row);
                    project_row(&mut data, reveal);
                    if include_diff && matches!(data["role"].as_str(), Some("tool" | "assistant")) {
                        data["turn_diff"] = Value::Bool(true);
                    }
                    Lua::from_json(&data.to_string())?
                };
                self.0.insert(key, (identity, item.clone()));
                rows.push(item);
            }
        }
        Some(Lua::List(rows.into()))
    }

    pub(super) fn publish(&mut self, desk: &super::Desktop, mut state: Value) -> Option<Lua> {
        fn with(metadata: &Value, key: &str, child: Lua) -> Option<Lua> {
            let Lua::Map(fields) = Lua::from_json(&metadata.to_string())? else {
                return None;
            };
            Some(Lua::record(
                fields
                    .iter()
                    .cloned()
                    .chain([zgx_script::Field(key.into(), child)]),
            ))
        }

        let mut next = Self::default();
        let active = state["j"].take();
        let rows = next.rows(self, desk.tab(), true, active["online"] == true)?;
        let view = with(&active, "rows", rows)?;
        let mut peers = state["peers"].take();
        let mut visible = Vec::new();
        for (pane, peer) in peers.as_object_mut()? {
            let summary = peer["view"].take();
            let rows = if peer["online"] == true {
                let tab = desk
                    .tabs
                    .iter()
                    .find(|tab| tab.pane == *pane && tab.token() == peer["token"])?;
                next.rows(self, tab, false, true)?
            } else {
                Lua::List(Vec::<Lua>::new().into())
            };
            visible.push((
                pane.as_str(),
                with(peer, "view", with(&summary, "rows", rows)?)?,
            ));
        }
        let Lua::Map(fields) = with(&state, "j", view)? else {
            return None;
        };
        let published = Lua::record(
            fields
                .iter()
                .cloned()
                .chain([zgx_script::Field("peers".into(), Lua::record(visible))]),
        );
        *self = next;
        Some(published)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_reuses_unchanged_rows_without_sharing_hidden_memory_or_stale_text() {
        use crate::desktop::{Desktop, Store};
        use crate::harness::Row;
        fn at(value: &Lua, index: usize) -> &zgx_script::Map {
            let row = &value.field("j").unwrap().field("rows").unwrap().list()[index];
            let Lua::Map(fields) = row else { panic!("row") };
            fields
        }
        let dir = tempfile::tempdir().unwrap();
        let mut desk = Desktop::new(Store::open(dir.path().join("drafts")).unwrap()).unwrap();
        let tab = &mut desk.tabs[0];
        let mut row = Row::default();
        row.role = "memory".into();
        row.id = "memory".into();
        row.text = "private memo".into();
        tab.harness.view.rows.push(row);
        for n in 0..500 {
            let mut row = Row::default();
            row.id = n.to_string();
            row.role = "assistant".into();
            row.text = "history".repeat(125);
            tab.harness.view.rows.push(row);
        }
        let first = desk.published().unwrap();
        assert!(!first.to_json().contains("private memo"));
        let prior = desk.tabs[0].harness.view.rows.clone();
        desk.tabs[0].harness.view.rows[500].text = "visible update".into();
        let second = desk.published().unwrap();
        assert!(!prior[500].text.contains("visible update"));
        assert!(second.to_json().contains("visible update"));
        for n in 0..500 {
            assert!(zgx_script::Slice::ptr_eq(at(&first, n), at(&second, n)));
        }
        assert!(!zgx_script::Slice::ptr_eq(
            at(&first, 500),
            at(&second, 500)
        ));
        desk.tabs[0].reveal_memory = true;
        assert!(desk.published().unwrap().to_json().contains("private memo"));
        desk.tabs[0].reveal_memory = false;
        let hidden = desk.published().unwrap();
        assert!(!hidden.to_json().contains("private memo"));
        // A renderer weak reference alone must invalidate on a second edit.
        desk.tabs[0].harness.view.rows[500].text = "latest revision".into();
        assert!(
            desk.published()
                .unwrap()
                .to_json()
                .contains("latest revision")
        );
        desk.tabs[0].harness.view.rows.clear();
        desk.published().unwrap();
        assert!(desk.frame.borrow().0.is_empty());
    }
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
