//! Attachment labels are part of the draft, including in a non-focused split.
use super::*;

const NAMES: [&str; 2] = [
    "Alpha - notes for a long-running migration and the proposed integration plan.txt",
    "Beta - additional source notes for the release and follow-up meeting.md",
];

fn attach(ui: &mut Window, root: &Path, index: usize) {
    let path = root.join(NAMES[index]);
    fs::write(&path, "Notes").unwrap();
    let rect = ui.app.bounds("#draft");
    ui.app.ui.dispatch(zgx::input::InputEvent::FilesDrop {
        x: rect.x + 8.,
        y: rect.y + 8.,
        paths: vec![path].into(),
    });
    ui.settle(|d| d.tab().draft.files.len() == 1);
    ui.app.frames(32);
}

fn check_chips(ui: &mut Window, active: usize, lanes: &[String]) {
    for (i, lane) in lanes.iter().enumerate() {
        let pane = ui.app.bounds(lane);
        // The active editor is a shared overlay positioned over its lane.
        if i == active {
            let draft = ui.app.bounds("#draft");
            assert!(draft.x >= pane.x && draft.x + draft.width <= pane.x + pane.width + 1.);
            let body = if i == 0 {
                String::new()
            } else {
                "Review the attachment and compare the change.\n".repeat(16)
            };
            super::super::attachments::editor_attachment(ui, &body, NAMES[i]);
            continue;
        }
        let chip = ui.app.bounds(&format!(r#""{}""#, NAMES[i]));
        assert!(chip.x >= pane.x && chip.x + chip.width <= pane.x + pane.width + 1.);
        assert!(
            chip.width > 36. && chip.y >= pane.y && chip.y + chip.height <= pane.y + pane.height
        );
        let remove = format!(r#"role:button "Remove {}""#, NAMES[i]);
        assert_eq!(ui.app.find(&remove).is_some(), i == active);
    }
    let d = ui.desk.borrow();
    let peer = &d.tabs[1 - active];
    let peers = d.peers();
    let snapshot = &peers[&peer.pane];
    assert_eq!(snapshot["files"], json!([NAMES[1 - active]]));
    assert_eq!(
        snapshot["view"]["capabilities"],
        json!(peer.harness.view.capabilities)
    );
}

#[test]
fn split_drafts_keep_long_attachment_names_on_focus_and_resize() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _peers = prepare(root, &["Office"]);
    let mut ui = launch(root);
    connect(&mut ui);
    project(&mut ui, root, "A");
    ui.app.fill("#draft", "");
    ui.settle(|d| d.tab().draft.text.is_empty());
    attach(&mut ui, root, 0);
    let a = ui.desk.borrow().tab().id;
    ui.app
        .click(r##"#shell-sidebar >> role:button "New chat""##);
    ui.settle(|d| d.tabs.len() == 2 && d.tab().harness.view.online);
    ui.app.frames(25);
    project(&mut ui, root, "B");
    let body = "Review the attachment and compare the change.\n".repeat(16);
    ui.app.fill("#draft", &body);
    ui.settle(|d| d.tab().draft.text == body);
    attach(&mut ui, root, 1);

    let lanes: Vec<_> = ui
        .desk
        .borrow()
        .tabs
        .iter()
        .map(|t| format!("#split-lane-{}", t.pane))
        .collect();
    let t = ui.app.bounds(&format!("#jcode-tab-{a}"));
    right_click_at(&mut ui.app.ui, middle(t));
    ui.app.frames(26);
    ui.app.click(r#"role:menuitem "Open to the left""#);
    ui.app.frames(50);
    ui.settle(|d| d.visible.len() == 2);
    ui.app.frames(34);
    ui.capture("chips-focused-b");
    check_chips(&mut ui, 1, &lanes);
    ui.app.click(&lanes[0]);
    ui.settle(|d| d.tab().id == a);
    ui.app.frames(44);
    ui.capture("chips-focused-a");
    check_chips(&mut ui, 0, &lanes);
    let viewport = ui.app.ui.runtime.signal((1320., 846.));
    ui.app.host.window_size(viewport.clone());
    viewport.set((760., 846.));
    ui.app.ui.scene.borrow_mut().resize(760., 846.);
    ui.app.frames(54);
    ui.settle(|d| d.visible.is_empty());
    crate::ui_tests::capture(&mut ui.app, "chips-narrow", 760, 846);
    super::super::attachments::editor_attachment(&mut ui, "", NAMES[0]);
    assert!(ui.app.find(&format!(r#""{}""#, NAMES[1])).is_none());
    viewport.set((1320., 846.));
    ui.app.ui.scene.borrow_mut().resize(1320., 846.);
    ui.app.frames(54);
    ui.settle(|d| d.visible.len() == 2);
    ui.app.frames(32);
    check_chips(&mut ui, 0, &lanes);
    assert!(
        !trace(root, "Office")
            .iter()
            .any(|e| e["req"] == "create_session")
    );
}
