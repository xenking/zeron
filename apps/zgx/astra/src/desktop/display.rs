//! Project safe display values once for all views, including previews and clipboard actions.
use serde_json::{Value, json};

pub(super) mod results;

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

#[cfg(test)]
mod tests {
    use super::*;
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
