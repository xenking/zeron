//! Run with python3 -I astra/fixtures/applet.py /path/to/jcode --feedback-fields.
use super::*;

fn inserted(w: &mut Window, base: &Path, clip: u64) {
    observe(w, base, |v| {
        v.transcript_id == clip && v.transcript.is_none() && !v.transcribing
    });
    assert!(w.app.find("#voice-append").is_none());
}

fn other_answer(w: &mut Window, base: &Path, dialog: &Value) {
    let draft = dialog["draft"].as_str().unwrap();
    w.app.fill("#draft", dialog["review"].as_str().unwrap());
    click(w, "#send");
    // Type before Ask replaces the editor, just as in a busy live turn.
    settle(w, base, |v| v.running);
    w.app.fill("#draft", draft);
    w.settle(|d| d.tab().draft.text == draft && d.tab().edited.is_none());
    fs::write(base.join("draft-ready"), b"").unwrap();
    observe(w, base, |v| v.decisions.len() == 1);
    assert!(
        !w.app
            .find("#draft")
            .is_some_and(|node| w.app.ui.scene.borrow().layout_visible(node))
    );
    let field = r#"role:textbox "Other answer""#;
    let stamp = w.desk.borrow().tab().harness.view.decisions[0]
        .stamp
        .clone();
    let submit = format!("#submit-{stamp}");
    w.app.fill(field, "Run");
    synthetic_take(w, 1000, "answer-");
    click(w, &submit);
    inserted(w, base, 1);
    assert_eq!(w.app.text(field), dialog["answer"].as_str().unwrap());
    assert_eq!(w.desk.borrow().tab().draft.text, draft);
    assert_eq!(w.desk.borrow().tab().harness.view.decisions.len(), 1);
    assert!(!base.join("answered").exists());
    w.capture("voice-live-other");
    click(w, &submit);
    observe(w, base, |v| {
        base.join("answered").is_file() && !v.running && v.decisions.is_empty()
    });
    assert_eq!(w.app.text("#draft"), draft);
    assert_eq!(w.desk.borrow().tab().draft.text, draft);
}

fn follow_up(w: &mut Window, base: &Path, dialog: &Value) {
    let draft = dialog["draft"].as_str().unwrap();
    w.app.fill(
        "#draft",
        &format!("/btw {}", dialog["side"].as_str().unwrap()),
    );
    click(w, "#send");
    settle(w, base, |v| {
        v.side
            .as_ref()
            .is_some_and(|s| !s.running && s.turns.len() == 1)
    });
    w.app.fill("#draft", draft);
    click(w, "#side-follow");
    synthetic_take(w, 2000, "side-");
    // Close and remount the exact same slot before delivering its old result.
    click(w, r#"role:button "Cancel""#);
    click(w, "#side-follow");
    w.app.fill("#side-question", "Should");
    settle(w, base, |v| {
        v.transcript.as_deref() == Some("Abandoned phrase.")
    });
    assert_eq!(w.app.text("#side-question"), "Should");
    assert_eq!(w.app.text("#draft"), draft);
    assert!(w.app.find("#voice-append").is_none());
    click(w, "#discard-voice-comment");
    inserted(w, base, 2);
    synthetic_take(w, 3000, "side-");
    click(w, "#side-send");
    inserted(w, base, 3);
    let question = dialog["follow"].as_str().unwrap();
    assert_eq!(w.app.text("#side-question"), question);
    assert_eq!(w.app.text("#draft"), draft);
    assert!(!base.join("follow").exists());
    w.capture("voice-live-follow");
    click(w, "#side-send");
    settle(w, base, |v| {
        v.side
            .as_ref()
            .is_some_and(|s| !s.running && s.turns.len() == 2 && s.turns[1].question == question)
            && base.join("follow").is_file()
    });
    assert_eq!(w.desk.borrow().tab().draft.text, draft);
    click(w, "#side-dismiss");
    settle(w, base, |v| v.side.is_none());
}

fn editor(w: &mut Window, base: &Path, draft: &str) {
    let code = "fn save() {\n    restore();\n}\n";
    let file = base.join("workspace/review.rs");
    fs::write(&file, code).unwrap();
    assert_eq!(
        jcode_sdk::desktop_control::socket_dir(),
        base.join("controls")
    );
    assert!(w.app.host.run_command("agent-controls"));
    w.app.frames(20);
    click(w, "#agent-navigate");
    click(w, "#agent-grant");
    assert_eq!(w.desk.borrow().agent_view()["follow"], true);
    w.app.keys("Escape");
    w.app.frames(20);
    {
        let mut d = w.desk.borrow_mut();
        let active = d.active;
        d.tabs[active]
            .workspace
            .reveal_code("review.rs", 2, 2)
            .unwrap();
    }
    w.settle(|d| d.tab().workspace.view.highlight.is_some());
    w.app.frames(30);
    click(w, "#code-guide-comment");
    w.app.fill("#code-review-body", "Check");
    synthetic_take(w, 4000, "review-");
    click(w, "#code-review-add");
    inserted(w, base, 4);
    assert_eq!(w.app.text("#code-review-body"), "Check the draft first.");
    assert_eq!(w.app.text("#draft"), draft);
    assert_eq!(w.desk.borrow().tab().draft.text, draft);
    w.capture("voice-live-editor");
    click(w, "#code-review-add");
    let expected = format!("{draft}\n\nReview review.rs:2\nCheck the draft first.");
    assert_eq!(w.desk.borrow().tab().draft.text, expected);
    assert!(!w.desk.borrow().tab().harness.view.running);
    assert_eq!(fs::read_to_string(file).unwrap(), code);
    click(w, "#agent-access");
    click(w, "#agent-revoke");
}

#[test]
#[ignore = "requires the isolated embedded bridge from applet.py --feedback-fields"]
fn isolated_feedback_fields_wav() {
    let (mut w, base, dialog) = window(true);
    other_answer(&mut w, &base, &dialog);
    follow_up(&mut w, &base, &dialog);
    editor(&mut w, &base, dialog["draft"].as_str().unwrap());
    fs::write(base.join("ok"), b"").unwrap();
}
