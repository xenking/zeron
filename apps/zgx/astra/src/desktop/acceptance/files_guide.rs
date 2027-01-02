//! Native panel, backed by the same disposable SDK checkout as the file tests.
use super::*;

const SNIPPET: &str = "fn owns(tab: &Tab, key: &str) -> bool {\n    // A late reply can’t replace another draft.\n    let current = tab.key();\n    current == key\n}";

fn sample() -> String {
    let preamble = r#"struct Tab {
    host: String,
    session: Option<String>,
    pane: String,
    draft: Draft,
}

impl Tab {
    fn key(&self) -> String {
        match &self.session {
            Some(id) => format!("{}:{id}", self.host),
            None => format!("draft:{}", self.pane),
        }
    }
}

// Only restore the matching editor.

"#;
    let footer = r#"

fn restore(tab: &mut Tab, draft: Draft) {
    if owns(tab, &draft.key) {
        tab.draft = draft;
    }
}

#[test]
fn keeps_other_tabs_unchanged() {
    let mut tab = fresh_tab();
    let previous = tab.draft.clone();
    restore(&mut tab, other_draft());
    assert_eq!(tab.draft, previous);
}
"#;
    let before = "\n".repeat(273 - preamble.lines().count());
    format!("{before}{preamble}{SNIPPET}{footer}{}", "\n".repeat(100))
}

// The loopback peer has no real desktop grant. Supply only the UI grant
// bit and a synthetic voice capability. Never invoke the native recorder.
fn publish(ui: &mut Window, grant: bool) {
    let mut state = ui.desk.borrow().state();
    state["ade"] = json!({"granted": grant, "follow": grant});
    state["j"]["capabilities"]
        .as_array_mut()
        .unwrap()
        .push(json!("transcribe_v1"));
    ui.app
        .host
        .shared("astra", Lua::Nil)
        .set(Lua::from_json(&state.to_string()).unwrap());
    ui.app.frames(12);
    assert_eq!(ui.app.error(), None);
}

fn reveal(ui: &mut Window, path: &str, first: u32, last: u32, grant: bool) {
    {
        let mut d = ui.desk.borrow_mut();
        let active = d.active;
        d.tabs[active]
            .workspace
            .reveal_code(path, first, last)
            .unwrap();
    }
    ui.settle(|d| !d.tab().workspace.view.busy);
    assert!(ui.desk.borrow().tab().workspace.view.highlight.is_some());
    publish(ui, grant);
    let deadline = Instant::now() + Duration::from_secs(5);
    while ui.desk.borrow().tab().workspace.view.busy {
        assert!(Instant::now() < deadline, "panel did not settle");
        if ui.desk.borrow_mut().poll() {
            publish(ui, grant);
        }
        thread::sleep(Duration::from_millis(8));
    }
    ui.app.frames(28);
    assert_eq!(ui.app.error(), None);
}

fn selection(ui: &mut Window) -> String {
    let node = ui
        .app
        .find("#code-editor")
        .unwrap_or_else(|| panic!("Editor missing. {:?}", ui.app.texts()));
    let editor = ui.app.ui.editor(node).unwrap();
    let (a, b) = editor.selection();
    editor.editor.borrow().text()[a.min(b)..a.max(b)].to_string()
}

#[test]
fn guide_follows_visible_range_jumps_back_and_appends_review_to_draft() {
    let (_tmp, _peer, mut ui, root) = checkout();
    let file = root.join("desktop.rs");
    let original = sample();
    fs::write(&file, &original).unwrap();
    ui.app.fill("#draft", "Keep this draft.");
    reveal(&mut ui, "desktop.rs", 274, 278, false);
    assert!(ui.app.find("#code-guide").is_none());
    assert!(ui.app.find("#files-pane").is_none());
    reveal(&mut ui, "desktop.rs", 274, 278, true);
    assert!(ui.app.find("#code-guide").is_some(), "{:?}", ui.app.texts());
    ui.capture("guide-range");
    assert_eq!(selection(&mut ui), SNIPPET);
    ui.app.scroll("#code-editor", -3700.);
    ui.app.frames(16);
    assert!(
        selection(&mut ui).is_empty(),
        "Scroll should virtualize the selected range out of the visible editor"
    );
    ui.app.click("#code-guide-jump");
    ui.app.frames(12);
    assert_eq!(selection(&mut ui), SNIPPET);
    ui.app.click("#code-guide-comment");
    ui.app.frames(32);
    assert_eq!(ui.app.error(), None);
    ui.app
        .fill("#code-review-body", "Check this before restoring.");
    assert!(ui.app.find(r#"role:button "Dictate feedback""#).is_some());
    ui.capture("guide-comment");
    assert_eq!(ui.desk.borrow().tab().draft.text, "Keep this draft.");
    ui.app.click("#code-review-add");
    ui.app.frames(12);
    assert_eq!(
        ui.desk.borrow().tab().draft.text,
        "Keep this draft.\n\nReview desktop.rs:274\nCheck this before restoring."
    );
    assert!(!ui.desk.borrow().tab().harness.view.running);
    ui.app.click("#code-guide-dismiss");
    ui.settle(|d| d.tab().workspace.view.highlight.is_none());
    assert!(ui.app.find("#code-guide").is_none());
    assert!(ui.app.find("#code-editor").is_some());
    assert_eq!(fs::read_to_string(file).unwrap(), original);
}

#[test]
fn comment_with_file_and_bitmap_moves_into_the_matching_local_draft_once() {
    let (_tmp, _peer, mut ui, root) = checkout_window(true);
    fs::write(root.join("desktop.rs"), sample()).unwrap();
    ui.app.fill("#draft", "Keep this draft.");
    reveal(&mut ui, "desktop.rs", 274, 278, true);
    ui.app.click("#code-guide-comment");
    ui.app.frames(32);
    let id = "#code-review-body";
    let clipboard = ui.app.desktop.clone().unwrap();
    ui.app.fill(id, "Compare  here.");
    let node = ui.app.find(id).unwrap();
    let editor = ui.app.ui.editor(node).unwrap();
    editor.set_selection(8, 8);
    let file = root.join("AGENTS.md");
    fs::write(&file, b"Before edit.").unwrap();
    clipboard.copy_files(vec![file.clone()]);
    ui.app.ui.paste_into(&editor, Some("Never paste a path"));
    ui.settle(|d| !d.tab().replies.view().is_empty());
    ui.app.frames(16);
    assert_eq!(editor.editor.borrow().text(), "Compare AGENTS.md here.");
    fs::remove_file(file).unwrap();
    let rgba = [80, 14, 110, 255, 109, 112, 255, 255];
    clipboard.copy_files(vec![]);
    clipboard.copy_image(2, 1, rgba.to_vec());
    ui.app.ui.paste_into(&editor, None);
    ui.settle(|d| d.tab().replies.view().len() == 2);
    ui.app.frames(42);
    assert_eq!(
        editor.editor.borrow().text(),
        "Compare AGENTS.md\u{fffc} here."
    );
    assert_eq!(ui.desk.borrow().tab().draft.text, "Keep this draft.");
    assert!(ui.desk.borrow().tab().draft.files.is_empty());
    ui.capture("19-review-attachments");
    ui.app.click("#code-review-add");
    ui.app.frames(24);
    assert_eq!(ui.app.error(), None);
    let d = ui.desk.borrow();
    assert!(d.notice.is_empty(), "{}", d.notice);
    assert!(d.tab().replies.view().is_empty());
    let draft = d.store.load(&d.tab().key()).unwrap();
    let (wire, files) = crate::desktop::media::wire(&draft).unwrap();
    assert_eq!(
        wire,
        "Keep this draft.\n\nReview desktop.rs:274\nCompare [#file 1][#image 1] here."
    );
    assert_eq!(files.len(), 2);
    assert_eq!(fs::read(&files[0]).unwrap(), b"Before edit.");
    let image = zgx_gpu::assets::decode_image(&fs::read(&files[1]).unwrap()).unwrap();
    assert_eq!(image.pixels(), rgba);
    assert!(!d.tab().harness.view.running);
}

#[test]
fn guide_cannot_replace_an_unsaved_editor_or_force_a_save() {
    let (_tmp, _peer, mut ui, root) = checkout();
    let file = root.join("desktop.rs");
    fs::write(&file, "old").unwrap();
    reveal(&mut ui, "desktop.rs", 1, 1, true);
    ui.app.fill("#code-editor", "my unsaved edit");
    ui.app.frames(16);
    reveal(&mut ui, "desktop.rs", 1, 1, true);
    let node = ui.app.find("#code-editor").unwrap();
    let editor = ui.app.ui.editor(node).unwrap();
    assert_eq!(editor.editor.borrow().text(), "my unsaved edit");
    assert!(selection(&mut ui).is_empty());
    reveal(&mut ui, "README.md", 1, 1, true);
    ui.capture("guide-markdown");
    assert_eq!(selection(&mut ui), "# Workspace checks");
    reveal(&mut ui, "desktop.rs", 1, 1, true);
    let node = ui.app.find("#code-editor").unwrap();
    let editor = ui.app.ui.editor(node).unwrap();
    assert_eq!(editor.editor.borrow().text(), "my unsaved edit");
    publish(&mut ui, false);
    assert!(ui.app.find("#code-guide").is_none());
    assert_eq!(fs::read_to_string(file).unwrap(), "old");
}
