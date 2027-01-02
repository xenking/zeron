use super::skills::{apply, fixture};
use super::*;
use serde_json::Value as Json;

fn project(s: &mut Json) {
    s["workspace"]["can_browse"] = json!(true);
    s["workspace"]["session"] = json!("session-one");
    s["workspace"]["cwd"] = json!("/project");
    s["j"]["working_dir"] = json!("/project");
}

fn reply(s: &mut Json, query: &str, path: &str, dir: bool) {
    let w = &mut s["workspace"];
    let next = w["request_revision"].as_u64().unwrap() + 1;
    w["request_revision"] = json!(next);
    w["tree_revision"] = json!(next);
    w["query"] = json!(query);
    w["files"] = json!([{"path":path,"label":path,"dir":dir,"depth":0,"expanded":false}]);
}

#[test]
fn file_mentions_use_the_native_picker_at_the_caret_and_keep_attachment_chips() {
    let (mut app, mut s, events) = fixture(1190.);
    prepare_text(&mut app, 1190, 840);
    project(&mut s);
    s["draft"]["text"] = json!("[#draft-abc] Check later");
    s["draft"]["files"] = json!(["/project/notes.txt"]);
    s["draft"]["media"] = json!([{"key":"[#draft-abc]","kind":"file"}]);
    apply(&mut app, &s);
    app.click("#draft");
    let editor = app.ui.focused_editor().unwrap();
    let here = "notes.txt Check".len();
    editor.set_selection(here, here);
    app.click("#composer-attach");
    app.frames(12);
    app.click(r#"role:option "Mention a file @""#);
    app.frames(18);
    assert_eq!(app.error(), None);
    assert_eq!(editor.value().get(), "notes.txt Check @ later");
    assert_eq!(editor.selection(), (here + 2, here + 2));
    assert!(events.borrow().iter().any(|e| e["op"] == "workspace"
        && e["token"] == "skill-a"
        && e["arg"]["action"] == "files"
        && e["arg"]["root"] == "/project"
        && e["arg"]["value"] == ""));
    reply(&mut s, "", "src", true);
    apply(&mut app, &s);
    app.click("#mention-1");
    app.frames(18);
    assert_eq!(editor.value().get(), "notes.txt Check @src/ later");
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["op"] == "workspace" && e["arg"]["value"] == "src/")
    );
    reply(&mut s, "src/", "src/lib.rs", false);
    apply(&mut app, &s);
    assert!(app.shown("#mention-1"));
    capture(&mut app, "file-mention", 1190, 840);
    app.keys("Enter");
    app.frames(12);
    assert_eq!(app.error(), None);
    assert_eq!(editor.value().get(), "notes.txt Check @src/lib.rs later");
    let at = "notes.txt Check @src/lib.rs ".len();
    assert_eq!(editor.selection(), (at, at));
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["op"] == "draft"
                && e["arg"]["text"] == "[#draft-abc] Check @src/lib.rs later")
    );
    assert!(events.borrow().iter().all(|e| e["op"] != "send"));
}

#[test]
fn file_mentions_wait_for_the_owner_and_discard_late_search_results() {
    let (mut app, mut s, events) = fixture(1024.);
    prepare_text(&mut app, 1024, 840);
    project(&mut s);
    apply(&mut app, &s);
    app.click("#draft");
    let editor = app.ui.focused_editor().unwrap();
    for text in ["Review ", "@", "l", "i", "b"] {
        app.ui.dispatch(zgx::input::InputEvent::Text(text.into()));
        app.frames(1);
    }
    app.keys("Enter");
    assert!(events.borrow().iter().all(|e| e["op"] != "send"));
    assert_eq!(editor.value().get(), "Review @lib");
    app.frames(18);
    let reads = || {
        events
            .borrow()
            .iter()
            .filter(|e| e["op"] == "workspace")
            .count()
    };
    assert_eq!(app.error(), None);
    assert_eq!(editor.value().get(), "Review @lib");
    assert_eq!(editor.selection(), (11, 11));
    assert!(app.shown("#mention-list"), "{}", app.tree());
    assert_eq!(reads(), 1, "{:?}", events.borrow());
    app.keys("Enter");
    assert!(
        events.borrow().iter().all(|e| e["op"] != "send"),
        "{:?}",
        events.borrow()
    );
    assert_eq!(editor.value().get(), "Review @lib");
    // A different host can have the same session id and workspace directory.
    s["token"] = json!("skill-b");
    s["draft"]["text"] = json!("New draft");
    reply(&mut s, "lib", "private/lib.rs", false);
    apply(&mut app, &s);
    assert!(!app.shown("#mention-1"));
    assert_eq!(editor.value().get(), "New draft");
    app.fill("#draft", "@cancel");
    s["j"]["online"] = json!(false);
    apply(&mut app, &s);
    app.frames(20);
    assert_eq!(reads(), 1);
    s["j"]["online"] = json!(true);
    s["workspace"]["session"] = json!("another");
    apply(&mut app, &s);
    app.fill("#draft", "@other");
    app.frames(20);
    assert_eq!(reads(), 1);
    assert!(!app.shown("#mention-1"));
}

#[test]
fn file_mentions_cancel_with_escape_then_enter_sends_the_literal_draft() {
    let (mut app, mut s, events) = fixture(1024.);
    project(&mut s);
    apply(&mut app, &s);
    app.fill("#draft", "Review @maybe");
    app.frames(18);
    app.keys("Escape");
    app.frames(12);
    assert!(!app.shown("#mention-list"));
    assert!(events.borrow().iter().all(|e| e["op"] != "send"));
    app.keys("Enter");
    app.frames(4);
    let captured = events.borrow();
    let sends: Vec<_> = captured.iter().filter(|e| e["op"] == "send").collect();
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0]["arg"]["text"], "Review @maybe");
}

#[test]
fn file_mentions_drop_results_when_workspace_access_is_revoked_and_retry_after_restore() {
    let (mut app, mut s, events) = fixture(1024.);
    project(&mut s);
    apply(&mut app, &s);
    app.fill("#draft", "@read");
    app.frames(18);
    s["workspace"]["can_browse"] = json!(false);
    reply(&mut s, "read", "private/read.rs", false);
    apply(&mut app, &s);
    assert!(!app.shown("#mention-list"));
    s["workspace"]["can_browse"] = json!(true);
    apply(&mut app, &s);
    app.frames(12);
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| e["op"] == "workspace")
            .count(),
        2
    );
    reply(&mut s, "read", "public/read.rs", false);
    apply(&mut app, &s);
    assert!(app.shown("#mention-1"));
    app.keys("Enter");
    app.frames(4);
    assert_eq!(
        app.ui.focused_editor().unwrap().value().get(),
        "@public/read.rs "
    );
    assert!(events.borrow().iter().all(|e| e["op"] != "send"));
}
