//! Shared conversion for live and restored Android messages.
#[cfg(not(target_os = "android"))]
use jcode_harness_api as api;
#[cfg(target_os = "android")]
use jcode_sdk::api;
use zeron_doc::{
    MessagePart, MessageRole, MessageStatus, SessionMessageEntry, parts::fold_event_into_parts,
};
use zeron_proto::{AgentEvent, ToolCall};

fn hidden(m: &api::HistoryMessage) -> bool {
    m.memory.is_some()
        || m.tool
            .as_ref()
            .is_some_and(|t| t.name.eq_ignore_ascii_case("memory"))
}

// Only a human delivery may retire a queued prompt. A typed answer can be
// shown without exposing the system envelope it was stored in.
pub(super) fn project(m: &mut api::HistoryMessage, image_count: usize) -> Option<bool> {
    if hidden(m) {
        return None;
    }
    if let Some(ask) = &m.ask {
        m.content = ask.preview_text();
        m.tool = None;
        return Some(false);
    }
    match api::transcript::history_role(&m.role, &m.content) {
        "user" | "jarvis_user" => {
            let text = api::transcript::user_prompt_text(&m.content)?;
            if let Some(label) = m.author.as_ref().and_then(|a| a.label()) {
                m.content = if image_count > 0 && caption(text, image_count).is_empty() {
                    label
                } else {
                    format!("{label} · {text}")
                };
                return Some(false);
            }
            if text != m.content {
                m.content = text.to_owned();
            }
            Some(true)
        }
        "assistant" | "tool" | "error" | "interruption_notice" => Some(false),
        _ => None,
    }
}

pub(super) fn visible_image(image: &api::RenderedImage, messages: &[api::HistoryMessage]) -> bool {
    use api::{RenderedImageAnchor as Anchor, RenderedImageSource as Source};
    match (&image.source, &image.anchor) {
        (Source::UserInput, Some(Anchor::UserPrompt { .. })) => true,
        (Source::Other { role }, None) => role == "assistant",
        (Source::ToolResult { tool_name }, anchor) if !tool_name.eq_ignore_ascii_case("memory") => {
            match anchor {
                Some(Anchor::ToolCall { id }) => !messages.iter().any(|m| {
                    m.tool.as_ref().is_some_and(|t| t.id == *id) && (hidden(m) || m.role != "tool")
                }),
                None => true,
                _ => false,
            }
        }
        _ => false,
    }
}

// The Harness can concatenate its separate image annotation directly onto
// the last text block. Preserve prose and unrecognised markers verbatim.
pub(super) fn caption(text: &str, count: usize) -> &str {
    text.trim_end()
        .rsplit_once("Attached session images: ")
        .filter(|(_, ids)| {
            let mut markers = ids.split(", ");
            markers.clone().count() <= count
                && markers.all(|m| {
                    m.strip_prefix("[#")
                        .and_then(|v| v.strip_suffix(']'))
                        .is_some_and(api::transcript::is_session_image_id)
                })
        })
        .map_or(text, |(body, _)| body.trim_end())
}

pub(super) fn preview(path: String) -> MessagePart {
    MessagePart::Image {
        id: path.clone(),
        path,
        name: "Image".into(),
        mime_type: "image/jpeg".into(),
    }
}

pub(super) fn restored_text(
    row: &mut SessionMessageEntry,
    mut text: String,
    mut photos: Vec<String>,
) {
    if !photos.is_empty() {
        let body = caption(&text, photos.len());
        // Only human bubbles parse the attachment suffix. Agent messages
        // render as Markdown followed by explicit image parts.
        if row.role == MessageRole::User {
            text = zeron_client::attachments::with_attachments(body, &photos);
            photos.clear();
        } else {
            text.truncate(body.len());
        }
    }
    if !text.is_empty() {
        row.parts.push(MessagePart::Text {
            id: "t0".into(),
            text,
        });
    }
    row.parts.extend(photos.into_iter().map(preview));
}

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

#[test]
fn only_public_chat_and_decisions_survive_reload() {
    use serde_json::{from_value, json};
    for role in [
        "system",
        "wake:4",
        "memory",
        "compaction",
        "background_task",
        "file_activity",
    ] {
        let mut row = from_value(json!({"role":role,"content":"internal"})).unwrap();
        assert_eq!(project(&mut row, 0), None);
    }
    let mut m: api::HistoryMessage =
        from_value(json!({"role":"user","content":"<system-reminder>internal"})).unwrap();
    assert_eq!(project(&mut m, 0), None);
    m.content = "hello<system-reminder>internal".into();
    assert_eq!(project(&mut m, 0), Some(true));
    assert_eq!(m.content, "hello");
    m.author = Some(jcode_session_types::MessageAuthor::Agent {
        session: "worker".into(),
    });
    assert_eq!(project(&mut m, 0), Some(false));
    assert_eq!(m.content, "Agent worker · hello");
    m.content = "Attached session images: [#img_0123456789abcdef0123456789abcdef]".into();
    assert_eq!(project(&mut m, 1), Some(false));
    assert_eq!(m.content, "Agent worker");
    let mut row = entry("agent".into(), false);
    restored_text(&mut row, m.content.clone(), vec!["one.jpg".into()]);
    assert!(matches!(row.parts.as_slice(), [
        MessagePart::Text { text, .. }, MessagePart::Image { .. },
    ] if text == "Agent worker"));
    for role in ["assistant", "error", "interruption_notice"] {
        let mut row = from_value(json!({"role":role, "content":"Public notice"})).unwrap();
        assert_eq!(project(&mut row, 0), Some(false));
        assert_eq!(row.content, "Public notice");
    }
    m.role = "system".into();
    m.ask = Some(from_value(json!({"questions":[],"response":{}})).unwrap());
    assert_eq!(project(&mut m, 0), Some(false));
    assert!(!m.content.contains("hello"));
}

#[test]
fn agent_photos_keep_the_caption_and_render_as_distinct_images() {
    let mut row = entry("agent".into(), false);
    restored_text(&mut row,
        "Agent reviewer · LookAttached session images: [#img_0123456789abcdef0123456789abcdef], [#img_0123456789abcdef0123456789abcdee]".into(),
        vec!["one.jpg".into(), "two.jpg".into()]);
    assert!(matches!(row.parts.as_slice(), [
        MessagePart::Text { text, .. },
        MessagePart::Image { path: a, id: first, .. },
        MessagePart::Image { path: b, id: second, .. },
    ] if text == "Agent reviewer · Look" && a == "one.jpg" && b == "two.jpg" && first != second));
    assert_eq!(
        caption("Keep Attached session images: notes", 1),
        "Keep Attached session images: notes"
    );
}

#[test]
fn memory_text_and_images_stay_out_of_the_transcript() {
    use serde_json::{from_value, json};
    let mut row: api::HistoryMessage =
        from_value(json!({"role":"tool","content":"internal","tool":{"id":"a","name":"Memory"}}))
            .unwrap();
    let mut image: api::RenderedImage = from_value(json!({"media_type":"image/jpeg","data":"x","source":{"kind":"tool_result","tool_name":"memory"},"anchor":{"kind":"tool_call","id":"a"}})).unwrap();
    assert!(!visible_image(&image, &[]));
    image.source = api::RenderedImageSource::ToolResult {
        tool_name: "read".into(),
    };
    assert_eq!(project(&mut row, 0), None);
    assert!(!visible_image(&image, std::slice::from_ref(&row)));
    row.tool.as_mut().unwrap().name = "read".into();
    row.memory = Some(from_value(json!({"action":"auto_recalled"})).unwrap());
    assert_eq!(project(&mut row, 0), None);
    assert!(!visible_image(&image, std::slice::from_ref(&row)));
    row.memory = None;
    assert_eq!(project(&mut row, 0), Some(false));
    assert!(visible_image(&image, &[row]));
    image.anchor = None;
    image.source = api::RenderedImageSource::Other {
        role: "system".into(),
    };
    assert!(!visible_image(&image, &[]));
    image.source = api::RenderedImageSource::UserInput;
    image.anchor = Some(api::RenderedImageAnchor::UserPrompt { ordinal: 1 });
    assert!(visible_image(&image, &[]));
}
