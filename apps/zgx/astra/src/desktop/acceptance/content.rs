//! Exercise the in-memory renderer in the same shell that owns the transcript.
use super::*;

mod disclosures;
mod review;
mod stored_result;

fn content(text: &str, role: &str, detail: Value) -> Window {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(dir.path().join("test")).unwrap()).unwrap();
    d.rig = Rig::standalone();
    let t = &mut d.tabs[0];
    t.target = Some("diagram".into());
    let v = &mut t.harness.view;
    v.online = true;
    v.session_id = t.target.clone();
    v.status = "Idle".into();
    let mut row = crate::harness::Row::default();
    row.id = "row-1".into();
    row.role = role.into();
    row.text = text.into();
    row.detail = detail;
    v.rows.push(row);
    Window::make(d, true)
}

fn open_indexed_result(ui: &mut Window) {
    assert!(ui.app.host.run_command("results"));
    wait(ui, "#tool-result-index-row-1");
    ui.app.frames(22);
    assert!(ui.app.find("#jcode-inspector").is_none());
    assert!(ui.app.find("#tool-output-row-1").is_none());
    ui.app.click("#tool-result-index-row-1");
    wait(ui, "#tool-output-row-1");
    ui.app.frames(22);
    assert!(ui.app.find("#session-action").is_none());
}

fn output_menu(ui: &mut Window, row: &str) {
    use zgx_script::driver::{middle, right_click_at};
    assert!(ui.app.find(r#"role:button "Tool actions""#).is_none());
    assert!(ui.app.find(&format!("#tool-actions-{row}")).is_none());
    let at = middle(ui.app.bounds(&format!("#tool-output-{row}")));
    right_click_at(&mut ui.app.ui, at);
    ui.app.frames(20);
}

fn wait(ui: &mut Window, word: &str) {
    let until = Instant::now() + Duration::from_secs(5);
    while !ui.app.tree().contains(word) {
        ui.app.frames(4);
        assert_eq!(ui.app.error(), None);
        assert!(
            Instant::now() < until,
            "Missing {word} in {}",
            ui.app.tree()
        );
        thread::sleep(Duration::from_millis(15));
    }
}

// TestApp has no AppKit menu loop. Use the same selection-copy path as
// Command-C with the window's isolated desktop and clipboard.
fn copy_message_selection(ui: &mut Window, selector: &str) -> String {
    let node = ui.app.target(selector).unwrap();
    assert!(ui.app.ui.select_all_text(node), "{selector} should select");
    let selection = ui.app.ui.selected_text();
    let clipboard = ui.app.desktop.as_ref().unwrap();
    let platform = zgx::platform::PlatformService(clipboard.clone());
    assert!(ui.app.ui.copy_selection(&platform));
    assert_eq!(clipboard.clipboard(), selection);
    selection
}

#[test]
fn native_diagram_source_lightbox_zoom_and_theme_roundtrip() {
    let graph = "flowchart LR\n A[Пример] --> B[Ответ]";
    let mut ui = content(
        &format!("```mermaid\n{graph}\n```"),
        "assistant",
        Value::Null,
    );
    for n in 0..2 {
        wait(&mut ui, "View diagram");
        ui.app.frames(16);
        ui.app.click(r#"role:button "Copy code""#);
        assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard().trim(), graph);
        ui.app.click(r#"role:button "Show source""#);
        wait(&mut ui, "Show diagram");
        ui.app.frames(12);
        ui.app.click(r#"role:button "Show diagram""#);
        wait(&mut ui, "View diagram");
        ui.app.frames(16);
        ui.app.click(r#"role:button "View diagram""#);
        wait(&mut ui, "Zoom in");
        ui.app.frames(25);
        ui.app.click(r#"role:button "Zoom in""#);
        ui.app.frames(20);
        ui.capture(if n == 0 { "11-graph" } else { "12-graph-theme" });
        ui.app.click(r#"role:button "Zoom out""#);
        ui.app.keys("Escape");
        ui.app.frames(75);
        assert_eq!(ui.app.error(), None);
        assert!(
            ui.app
                .tree()
                .lines()
                .all(|line| !line.contains("dialog \"Image viewer\"") || line.contains("hidden"))
        );
        assert!(
            ui.app
                .tree()
                .lines()
                .any(|line| line.contains("View diagram") && line.contains("focused"))
        );
        assert!(ui.app.host.run_command("theme"));
        ui.app.frames(20);
    }
}

#[test]
fn native_invalid_diagram_retains_copyable_source() {
    // A hyphenated word can parse as an edge. This edge lacks its source.
    let bad = "flowchart LR\n --> A[Пример]";
    let mut ui = content(&format!("```mermaid\n{bad}\n```"), "assistant", Value::Null);
    // Copy is available while rendering too. Check the actual error state.
    wait(&mut ui, "Couldn't draw this diagram");
    ui.app.frames(20);
    ui.app.click(r#"role:button "Copy code""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard().trim(), bad);
    assert!(!ui.app.tree().contains("View diagram"));
}

#[test]
fn code_mode_summary_error_and_copy_contain_one_result() {
    let body = "build output\nexited 7";
    let mut ui = content(
        body,
        "tool",
        json!({"tool":{"id":"abc","name":"codemode",
        "input":{"intent":"Build the project","code":"build()"},"codemode_status":"error","duration_ms":400,
        "codemode_calls":[{"tool":"exec","status":"success","duration_ms":110,"intent":"Prepare"},
                          {"tool":"exec","status":"error","duration_ms":290,"diagnostic":"Command failed"}]}}),
    );
    wait(&mut ui, "2 calls");
    assert!(ui.app.tree().contains("1 failed"));
    assert!(!ui.app.tree().contains("exited 7"));
    ui.app.frames(15);
    ui.app.click("#tool-result-row-1");
    ui.app.frames(16);
    wait(&mut ui, "Command failed");
    let tree = ui.app.tree();
    assert!(tree.find("Prepare").unwrap() < tree.find("Command failed").unwrap());
    assert_eq!(tree.matches("exited 7").count(), 1);
    output_menu(&mut ui, "row-1");
    ui.app.click(r#"role:menuitem "Copy tool output""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), body);
    ui.capture("13-group");
}

#[test]
fn code_mode_single_todo_and_exact_report_boundaries() {
    let result = "Пример 🦀\n\t";
    let raw = format!("{result}\n[1 tool call, 0.1s]");
    let mut ui = content(
        &raw,
        "tool",
        json!({"tool":{"id":"abc","name":"codemode","input":{"code":"listTasks()","intent":"Plan"},
            "codemode_calls":[{"tool":"todo","status":"error","duration_ms":0,"diagnostic":"Missing test task"}],
            "report_body_bytes":result.len(),"codemode_status":"success","duration_ms":120}}),
    );
    ui.app.frames(20);
    assert!(ui.app.tree().contains("1 failed"));
    assert!(!ui.app.tree().contains("listTasks()"));
    open_indexed_result(&mut ui);
    assert!(ui.app.find("#tool-result-row-1-call-1").is_some());
    ui.capture("tool-todo");
    assert!(!ui.app.tree().contains("0.1s"));
    assert!(ui.app.tree().contains("Missing test task"));
    output_menu(&mut ui, "row-1");
    ui.app.click(r#"role:menuitem "Copy result only""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), result);
    output_menu(&mut ui, "row-1");
    ui.app.click(r#"role:menuitem "Copy tool output""#);
    assert!(!ui.app.tree().contains("0.1s"));
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), raw);
    output_menu(&mut ui, "row-1");
    ui.app.click(r#"role:menuitem "Copy source""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), "listTasks()");
    ui.app.click("#tool-arguments-row-1");
    ui.app.frames(8);
    assert!(ui.app.tree().contains("listTasks"));
    assert!(!ui.app.tree().contains("intent"));
    ui.app.click("#tool-result-row-1");
    ui.app.frames(8);
    assert!(!ui.app.tree().contains("listTasks()"));
    assert!(!ui.app.tree().contains("Пример"));
}

#[test]
fn compact_tool_invalid_boundary_and_omitted_calls_keep_all_text() {
    let output = "🦀 complete\nexit 7";
    let mut ui = content(
        output,
        "tool",
        json!({"name":"exec","input":"{\"command\":\"check\"}","error":"exit 7","failed":true,
            "observed_ms":11,"complete":true,"tokens":{"arguments":5,"result":450},
            "receipts":{"codemode_calls_omitted":2,"report_body_bytes":2}}),
    );
    open_indexed_result(&mut ui);
    let tree = ui.app.tree();
    assert!(!tree.contains("Estimated tokens"));
    for part in ["~11 ms", "omitted by Jcode · 2"] {
        assert!(tree.contains(part), "{part} in {tree}");
    }
    assert_eq!(tree.matches("exit 7").count(), 1);
    assert!(!tree.contains("Copy original"));
    output_menu(&mut ui, "row-1");
    ui.app.click(r#"role:menuitem "Copy tool output""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), output);
}

#[test]
fn compact_tool_background_job_time_differs_from_invocation_and_copy_is_only_tail() {
    let mut ui = content(
        "running",
        "tool",
        json!({"tool":{"id":"bg-1","name":"bg","input":{"action":"status","task_id":"job-1"},"duration_ms":41}}),
    );
    assert!(ui.app.host.run_command("results"));
    let mut state = ui.desk.borrow().state();
    state["j"]["capabilities"] = json!(["background_tasks_v1"]);
    state["j"]["background"] = json!({
        "tasks":[{"label":"Compile","task_id":"job-1","duration_secs":12.5,"status":"failed",
            "started_at":"2026-01-01T08:10:21Z","exit_code":7}],
        "output":{"task_id":"job-1","tail":"only tail\n","truncated":true}
    });
    let update = |ui: &mut Window, state: &Value| {
        ui.app
            .host
            .shared("astra", Lua::Nil)
            .set(Lua::from_json(&state.to_string()).unwrap());
        ui.app.frames(30);
        assert_eq!(ui.app.error(), None);
    };
    update(&mut ui, &state);
    assert!(ui.app.find("#tool-result-index-row-1").is_none());
    assert!(!ui.app.tree().contains("only tail"));
    ui.app.click("#tool-result-job-job-1");
    wait(&mut ui, "Latest output only");
    let tree = ui.app.tree();
    assert!(!tree.contains("08:10:21"));
    assert!(ui.app.find("#tool-duration-job-job-1").is_some());
    for part in ["Compile", "failed · exit 7", "12.5 s", "Latest output only"] {
        assert!(tree.contains(part), "{part} in {tree}");
    }
    ui.app.click(r#"role:button "Copy task output""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), "only tail\n");
    ui.capture("tool-background");
    state["j"]["background"]["output"]["truncated"] = json!(false);
    update(&mut ui, &state);
    assert!(!ui.app.tree().contains("Latest output only"));
    state["j"]["read_only"] = json!(true);
    update(&mut ui, &state);
    assert!(!ui.app.tree().contains("only tail"));
    assert!(!ui.app.tree().contains("Copy task output"));
}

#[test]
fn copy_message_uses_only_the_visible_text_of_a_chat_reply_or_prompt() {
    for role in ["assistant", "user", "human"] {
        let mut ui = content(
            "Visible text",
            role,
            json!({"stats":{"test_metadata":"internal-field"}}),
        );
        ui.app.frames(24);
        ui.app.hover(r##"#transcript >> "Visible text""##);
        ui.app.frames(24);
        assert!(ui.app.find(r#"role:button "Copy message""#).is_none());
        assert!(ui.app.find("#transcript >> .message-actions").is_none());
        let selector = if role == "assistant" {
            "#transcript >> .message-assistant"
        } else {
            "#transcript >> .message-user"
        };
        assert_eq!(copy_message_selection(&mut ui, selector), "Visible text");
        assert_eq!(ui.app.error(), None);
    }
}

#[test]
fn copy_message_is_absent_on_commands_memory_and_empty_replies() {
    for (role, text, detail) in [
        ("command", "Do not copy", Value::Null),
        ("assistant", "Command output", json!({"command":"check"})),
        (
            "assistant",
            "Private",
            json!({"memory":{"action":"recalled"}}),
        ),
        ("assistant", "  ", Value::Null),
    ] {
        let private = !detail["memory"].is_null();
        let mut ui = content(text, role, detail);
        ui.app.frames(24);
        if text.trim().is_empty() {
            assert!(ui.app.find("#transcript >> .message-assistant").is_none());
        } else if private {
            // Clean may omit it. Full may retain a masked memory event.
            assert!(!ui.app.texts().iter().any(|s| s.contains(text)));
        } else {
            ui.app.hover("#transcript >> .message-assistant");
            ui.app.frames(24);
        }
        assert!(!ui.app.tree().contains("button \"Copy message\""), "{role}");
        assert_eq!(ui.app.error(), None);
    }
}

#[test]
fn compact_tool_regular_messages_do_not_show_wire_metadata() {
    let mut ui = content(
        "Ready",
        "assistant",
        json!({"stats":{"test_metadata":"internal-field"}}),
    );
    assert!(ui.app.host.run_command("results"));
    wait(&mut ui, "#reply-index-row-1");
    ui.app.frames(20);
    assert!(!ui.app.tree().contains("internal-field"));
    assert!(!ui.app.tree().contains("Show arguments"));
    ui.app.click("#reply-index-row-1");
    ui.app.frames(16);
    assert!(ui.app.find("#session-action").is_none());
    assert_eq!(
        copy_message_selection(&mut ui, "#transcript >> .message-assistant"),
        "Ready"
    );
}

#[test]
fn inline_failure_opens_only_its_turn_and_returns_to_result() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
    d.rig = Rig::standalone();
    let tab = &mut d.tabs[0];
    tab.target = Some("chat".into());
    tab.draft.text = "unfinished response".into();
    let chat = &mut tab.harness.view;
    chat.online = true;
    chat.session_id = tab.target.clone();
    chat.status = "Idle".into();
    tab.workspace.bind(
        "local",
        "chat",
        dir.path().to_str().unwrap(),
        true,
        None,
        &[],
    );
    tab.workspace.view.basis = "existing staged comparison".into();
    let mut append = |id: &str, role: &str, text: &str, detail| {
        let mut row = crate::harness::Row::default();
        row.id = id.into();
        row.role = role.into();
        row.text = text.into();
        row.detail = detail;
        chat.rows.push(row);
    };
    for id in ["first", "second"] {
        append(id, "user", "Update the demo", Value::Null);
        append(
            &format!("edit-{id}"),
            "tool",
            &format!(
                "Saved\n\nFile diff:\n```diff\n--- src.rs\n+++ src.rs\n@@ -1 +1 @@\n-old\n+changed-{id}\n```"
            ),
            json!({"tool":{"id":id, "name":"edit"}}),
        );
        append(
            &format!("check-{id}"),
            "tool",
            &format!("output-{id}"),
            json!({"name":"exec","error":format!("failure-{id}"),"failed":true,"complete":true,
                  "tokens":{"arguments":4,"result":12}}),
        );
    }
    let mut ui = Window::make(d, true);
    ui.app.frames(26);
    assert!(!ui.app.tree().contains("failure-second"));
    let hit = ui.app.bounds("#tool-result-check-second");
    assert!(hit.width < 140. && hit.y > 0. && hit.y < 846.);
    ui.app.click("#tool-result-check-second");
    wait(&mut ui, "failure-second");
    assert!(!ui.app.tree().contains("output-first"));
    ui.app.frames(25);
    let before = ui.app.bounds("#tool-result-check-second");
    ui.capture("tool-failure");
    ui.app.click(r#"role:button "Turn diff""#);
    wait(&mut ui, "changed-second");
    assert!(!ui.app.tree().contains("changed-first"));
    assert_eq!(
        ui.desk.borrow().tab().workspace.view.basis,
        "existing staged comparison"
    );
    ui.capture("tool-turn-diff");
    ui.app.click(r#"role:button "Back to result""#);
    wait(&mut ui, "output-second");
    ui.app.frames(25);
    let restored = ui.app.bounds("#tool-result-check-second");
    assert!(
        (before.y - restored.y).abs() <= 1.,
        "before {before:?}, after {restored:?}"
    );
    assert!(!ui.app.tree().contains("changed-second"));
    assert_eq!(ui.desk.borrow().tab().draft.text, "unfinished response");
    output_menu(&mut ui, "check-second");
    ui.app.click(r#"role:menuitem "Copy tool output""#);
    assert_eq!(
        ui.app.desktop.as_ref().unwrap().clipboard(),
        "output-second"
    );
}
