//! R1. The pane receiving the question owns the trace, the jump and the diff.
use super::*;

const DRAFT: &str = "Review the attached notes in B";

fn check_draft(d: &Desktop, panes: &[String], root: &Path) {
    assert_eq!(d.tabs.len(), 2);
    let a = &d.tabs[0];
    let b = &d.tabs[1];
    assert_eq!(a.pane, panes[0]);
    assert_eq!(b.pane, panes[1]);
    assert_eq!(a.host.key(), b.host.key());
    assert_eq!(a.target.as_deref(), Some("session-a"));
    assert!(b.target.is_none() && !b.trace.open && b.harness.view.decisions.is_empty());
    assert_eq!(b.draft.cwd, root.join("B").display().to_string());
    assert_eq!(crate::desktop::media::plain(&b.draft), DRAFT);
    assert_eq!(b.draft.files.len(), 1);
    assert_eq!(fs::read(&b.draft.files[0]).unwrap(), b"Only in B");
}

#[test]
fn r1_split_trace_diff_preserves_other_draft_and_layout() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _peers = prepare(root, &["Trace"]);
    let mut ui = launch(root);
    connect(&mut ui);
    project(&mut ui, root, "A");
    let a = ui.desk.borrow().tab().id;
    ui.app.click("#send");
    ui.settle(|d| {
        d.tab().harness.view.running && !d.tab().draft.uncertain && d.tab().draft.text.is_empty()
    });

    ui.app
        .click(r##"#shell-sidebar >> role:button "New chat""##);
    ui.settle(|d| d.tabs.len() == 2 && d.tab().harness.view.online);
    ui.app.frames(25);
    project(&mut ui, root, "B");
    ui.app.fill("#draft", DRAFT);
    ui.settle(|d| d.tab().draft.text == DRAFT);
    let note = root.join("B/review.md");
    fs::write(&note, b"Only in B").unwrap();
    let rect = ui.app.bounds("#draft");
    ui.app.ui.dispatch(zgx::input::InputEvent::FilesDrop {
        x: rect.x + 8.,
        y: rect.y + 8.,
        paths: vec![note].into(),
    });
    ui.settle(|d| d.tab().draft.files.len() == 1);
    ui.app.frames(32);
    let panes: Vec<_> = ui
        .desk
        .borrow()
        .tabs
        .iter()
        .map(|t| t.pane.clone())
        .collect();
    let left = format!("#split-lane-{}", panes[0]);
    let right = format!("#split-lane-{}", panes[1]);
    let tab = ui.app.bounds(&format!("#jcode-tab-{a}"));
    right_click_at(&mut ui.app.ui, middle(tab));
    ui.app.frames(26);
    ui.app.click(r#"role:menuitem "Open to the left""#);
    ui.app.frames(50);
    ui.settle(|d| d.visible == panes);
    ui.app.frames(26);
    let initial = ui.app.bounds(&left).width;
    let (x, y) = middle(ui.app.bounds("#split-divider-row:/1"));
    drag_between(&mut ui.app.ui, (x, y), (x + 42., y));
    ui.app.frames(40);
    let width = ui.app.bounds(&left).width;
    assert!((width - initial - 42.).abs() < 3.);
    let check_b = |ui: &mut Window| {
        check_draft(&ui.desk.borrow(), &panes, root);
        assert_eq!(ui.desk.borrow().tab().pane, panes[1]);
        assert_eq!(ui.desk.borrow().tabs[0].harness.view.decisions.len(), 1);
        assert!((ui.app.bounds(&left).width - width).abs() <= 2.);
        assert!(ui.app.bounds(&left).x < ui.app.bounds(&right).x);
        super::super::attachments::editor_attachment(ui, DRAFT, "review.md");
    };
    assert!(ui.desk.borrow().tabs[0].harness.view.decisions.is_empty());
    fs::write(root.join("release-review"), b"").unwrap();
    ui.settle(|d| d.tabs[0].harness.view.decisions.len() == 1);
    ui.app.frames(24);
    check_b(&mut ui);
    ui.capture("r1-01-question");

    ui.app.click(&left);
    ui.settle(|d| d.tab().id == a);
    ui.app.frames(42);
    assert!(ui.app.tree().contains("Keep the edit in project A?"));
    if ui.app.find("#jcode-inspector").is_some() {
        ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
        ui.app.frames(46);
    }
    ui.settle(|d| d.visible == panes);
    ui.app.frames(30);
    let (turn, edit) = {
        let d = ui.desk.borrow();
        let edit = d
            .tab()
            .harness
            .view
            .trace
            .spans()
            .find(|s| s.call_id.as_deref() == Some("edit-a"))
            .unwrap();
        assert!(edit.turn_diff);
        (edit.turn.clone().unwrap(), edit.id.clone())
    };
    let before = trace(root, "Trace").len();
    // The live question must not inject a premature completion marker.
    // The header still reaches its exact tool and diff through Session trace.
    assert!(ui.app.find(&format!("#turn-trace-{turn}")).is_none());
    ui.app.click("#trace-open");
    ui.settle(|d| d.tab().trace.open);
    ui.app.frames(24);
    if ui.app.find(&format!("#trace-row-{edit}")).is_none() {
        ui.app.click(&format!("#trace-tree-{turn}"));
        ui.settle(|_| true);
        ui.app.frames(24);
    }
    ui.app.click(&format!("#trace-row-{edit}"));
    ui.settle(|_| true);
    ui.app.frames(24);
    assert_eq!(
        ui.desk.borrow().trace_page()["data"]["detail"]["call_id"],
        "edit-a"
    );
    check_draft(&ui.desk.borrow(), &panes, root);
    assert!(ui.desk.borrow().tab().harness.view.trace.spans().any(|s| {
        s.turn.as_ref() == Some(&turn)
            && s.kind == crate::trace::Kind::Wait
            && s.status == crate::trace::Status::Waiting
    }));
    ui.capture("r1-02-trace");
    ui.app.click("#trace-turn_diff-jump");
    ui.settle(|d| !d.tab().trace.open);
    ui.app.frames(44);
    assert!(ui.app.tree().contains("after-a"), "{:?}", ui.app.texts());
    let back_to_result = r#"role:button "Back to result""#;
    assert!(ui.app.find(back_to_result).is_some());
    ui.capture("r1-03-diff");

    let viewport = ui.app.ui.runtime.signal((1320., 846.));
    ui.app.host.window_size(viewport.clone());
    viewport.set((760., 846.));
    ui.app.ui.scene.borrow_mut().resize(760., 846.);
    ui.app.frames(54);
    ui.settle(|d| d.visible.is_empty());
    assert!(ui.app.find(&left).is_none());
    check_draft(&ui.desk.borrow(), &panes, root);
    crate::ui_tests::capture(&mut ui.app, "r1-04-narrow", 760, 846);
    ui.app.click(back_to_result);
    ui.app.frames(34);
    assert!(ui.app.find(back_to_result).is_none());
    assert!(ui.app.find(r#"role:button "Tool actions""#).is_none());
    assert!(ui.app.find(r#"role:button "Turn diff""#).is_some());
    assert!(ui.app.tree().contains("Session trace"));
    ui.app.click("#trace-resume");
    ui.settle(|d| d.tab().trace.open);
    ui.app.frames(24);
    assert_eq!(
        ui.desk.borrow().trace_page()["data"]["detail"]["call_id"],
        "edit-a"
    );
    ui.app.click("#trace-back");
    ui.settle(|d| !d.tab().trace.open);
    ui.app.frames(16);
    assert!(ui.app.find("#trace-resume").is_none());
    viewport.set((1320., 846.));
    ui.app.ui.scene.borrow_mut().resize(1320., 846.);
    ui.app.frames(54);
    ui.settle(|d| d.visible == panes);
    ui.app.frames(30);
    assert!((ui.app.bounds(&left).width - width).abs() <= 2.);
    ui.app.click(&right);
    ui.settle(|d| d.tab().pane == panes[1]);
    ui.app.frames(44);
    check_b(&mut ui);
    for op in trace(root, "Trace")[before..]
        .iter()
        .filter_map(|e| e["req"].as_str())
    {
        assert!(
            matches!(
                op,
                "ping" | "list_sessions" | "get_runtime_info" | "get_queued_prompts"
            ),
            "Unexpected request during trace navigation: {op}"
        );
    }
    ui.capture("r1-05-back");
    ui.app.host.save();
    drop(ui);

    let mut ui = launch(root);
    check_draft(&ui.desk.borrow(), &panes, root);
    assert!(ui.desk.borrow().tabs.iter().all(|t| !t.harness.view.online));
    connect(&mut ui);
    ui.settle(|d| d.tabs[0].harness.view.decisions.len() == 1 && d.visible == panes);
    ui.app.frames(46);
    check_b(&mut ui);
    ui.capture("r1-06-restart");
    let log = trace(root, "Trace");
    for operation in ["create_session", "send_message", "attach_session"] {
        assert_eq!(
            log.iter().filter(|e| e["req"] == operation).count(),
            1,
            "{operation}"
        );
    }
    assert!(!log.iter().any(|e| matches!(
        e["req"].as_str(),
        Some(
            "queue_prompt" | "answer_question" | "ask_response" | "permission_response" | "cancel"
        )
    )));
}
