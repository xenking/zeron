//! Exercise the in-memory renderer in the same shell that owns the transcript.
use super::*;

fn content(text: &str, role: &str, detail: Value) -> Window {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(dir.path().join("test")).unwrap()).unwrap();
    d.rig = Rig::new("http://127.0.0.1:1").unwrap();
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
    let bad = "not-a-diagram\n A[Пример]";
    let mut ui = content(&format!("```mermaid\n{bad}\n```"), "assistant", Value::Null);
    wait(&mut ui, "Copy code");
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
    ui.app.host.run_command("results");
    wait(&mut ui, "Show result");
    ui.app.frames(15);
    ui.app.click(r#"role:button "Show result""#);
    ui.app.frames(16);
    wait(&mut ui, "Command failed");
    let tree = ui.app.tree();
    assert!(tree.find("Prepare").unwrap() < tree.find("Command failed").unwrap());
    assert_eq!(tree.matches("exited 7").count(), 1);
    ui.app.click(r#"role:button "Copy result""#);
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
    assert!(ui.app.host.run_command("results"));
    wait(&mut ui, "Show result");
    ui.app.frames(28);
    assert_eq!(ui.app.tree().matches("todo").count(), 1);
    assert!(ui.app.tree().contains("1 failed"));
    assert!(!ui.app.tree().contains("listTasks()"));
    ui.capture("tool-todo");
    ui.app.click(r#"role:button "Show result""#);
    ui.app.frames(10);
    assert!(!ui.app.tree().contains("0.1s"));
    assert!(ui.app.tree().contains("Missing test task"));
    ui.app.click(r#"role:button "Copy result""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), result);
    ui.app.click(r#"role:button "Full output""#);
    ui.app.click(r#"role:button "Copy result""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), raw);
    ui.app.click(r#"role:button "Copy source""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), "listTasks()");
    ui.app.click(r#"role:button "Show arguments""#);
    ui.app.frames(8);
    assert!(ui.app.tree().contains("intent"));
    ui.app.click(r#"role:button "Collapse""#);
    ui.app.frames(10);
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
    assert!(ui.app.host.run_command("results"));
    wait(&mut ui, "Show result");
    ui.app.frames(25);
    ui.app.click(r#"role:button "Show result""#);
    wait(&mut ui, "Estimated tokens");
    let tree = ui.app.tree();
    for part in ["~11 ms", "5 in", "450 out", "omitted by Jcode · 2"] {
        assert!(tree.contains(part), "{part} in {tree}");
    }
    assert_eq!(tree.matches("exit 7").count(), 1);
    assert!(!tree.contains("Full output"));
    ui.app.click(r#"role:button "Copy result""#);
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
    ui.app.click(r#"role:button "Show result""#);
    wait(&mut ui, "Invocation 41 ms");
    let tree = ui.app.tree();
    for part in ["job failed · 12.5 s", "exit 7", "08:10:21", "Truncated"] {
        assert!(tree.contains(part), "{part} in {tree}");
    }
    ui.app.click(r#"role:button "Copy task output""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), "only tail\n");
    ui.capture("tool-background");
    state["j"]["background"]["output"]["truncated"] = json!(false);
    update(&mut ui, &state);
    assert!(!ui.app.tree().contains("Truncated"));
    state["j"]["read_only"] = json!(true);
    update(&mut ui, &state);
    assert!(!ui.app.tree().contains("only tail"));
    assert!(!ui.app.tree().contains("Copy task output"));
}

#[test]
fn compact_tool_regular_messages_do_not_show_wire_metadata() {
    let mut ui = content(
        "Ready",
        "assistant",
        json!({"stats":{"test_metadata":"internal-field"}}),
    );
    assert!(ui.app.host.run_command("results"));
    wait(&mut ui, "Copy result");
    ui.app.frames(20);
    assert!(!ui.app.tree().contains("internal-field"));
    assert!(!ui.app.tree().contains("Show arguments"));
    ui.app.click(r#"role:button "Copy result""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), "Ready");
}
