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
