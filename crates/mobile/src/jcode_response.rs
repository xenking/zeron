//! Shared conversion for live and restored Android messages.
use zeron_doc::{
    MessagePart, MessageRole, MessageStatus, SessionMessageEntry, parts::fold_event_into_parts,
};
use zeron_proto::{AgentEvent, ToolCall};

pub(super) fn entry(id: String, user: bool) -> SessionMessageEntry {
    SessionMessageEntry {
        id,
        role: if user {
            MessageRole::User
        } else {
            MessageRole::Assistant
        },
        created_at: 0,
        device_id: String::new(),
        status: Some(MessageStatus::Complete),
        continuation_of: None,
        duration_ms: None,
        parts: vec![],
    }
}
pub(super) fn tool(
    row: &mut SessionMessageEntry,
    id: String,
    name: String,
    input: Option<serde_json::Value>,
    result: Option<(String, bool)>,
) {
    use jcode_session_types::assistant_text::{USER_RESPONSE_SHOWN, USER_RESPONSE_TOOL};

    // Both live completions and stored history use this path. The tool
    // receipt is not the answer, and failed calls remain inspectable.
    if name == USER_RESPONSE_TOOL
        && let Some((receipt, false)) = &result
        && !receipt.starts_with("Desktop is disconnected.")
    {
        let stored = input.as_ref().unwrap_or(&serde_json::Value::Null);
        let decoded = stored.as_str().and_then(|s| serde_json::from_str(s).ok());
        let value = decoded.as_ref().unwrap_or(stored);
        let content = value["content"].as_str().or_else(|| {
            (value.is_null() && receipt != USER_RESPONSE_SHOWN).then_some(receipt.as_str())
        });
        if let Some(body) = content.filter(|s| !s.trim().is_empty()) {
            let title = value["title"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let text = match title {
                Some(t) => format!("### {}\n\n{body}", t.replace(['\r', '\n'], " ")),
                None => body.to_owned(),
            };
            row.parts.push(MessagePart::Text {
                id: "t0".into(),
                text,
            });
            return;
        }
    }
    let field = |key: &str| input.as_ref()?.get(key)?.as_str().map(str::to_owned);
    let call = match (
        name.as_str(),
        field("command"),
        field("path").or_else(|| field("file_path")),
    ) {
        ("bash" | "exec", Some(command), _) => ToolCall::Exec { command },
        ("read", _, Some(path)) => ToolCall::ReadFile { path },
        _ => ToolCall::Unknown { name, input },
    };
    fold_event_into_parts(
        &mut row.parts,
        &AgentEvent::ToolCall {
            id: id.clone(),
            call,
        },
    );
    if let Some((output, is_error)) = result {
        fold_event_into_parts(
            &mut row.parts,
            &AgentEvent::ToolResult {
                id,
                is_error,
                output: Some(output),
                diff: None,
                preview_paths: vec![],
                image_payloads: vec![],
                exit_code: None,
            },
        );
    }
}

#[test]
fn responses_show_markdown_only_after_success() {
    let body = "**Verified**\n".repeat(40);
    let input = serde_json::json!({"content":body, "title":"Result"});
    for value in [input.clone(), serde_json::json!(input.to_string())] {
        for status in [None, Some(false), Some(true)] {
            let mut row = entry("answer".into(), false);
            tool(
                &mut row,
                "a".into(),
                "user_response".into(),
                Some(value.clone()),
                status.map(|failed| ("Shown to the user.".into(), failed)),
            );
            assert_eq!(
                matches!(row.parts.as_slice(), [MessagePart::Text {text, ..}] if *text == format!("### Result\n\n{body}")),
                status == Some(false),
            );
        }
    }
}
