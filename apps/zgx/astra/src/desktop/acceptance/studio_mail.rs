//! Real ZGX gestures, native Studio adapter and a disposable HTTP peer.
//! Never start the microphone or contact a configured Studio.
use super::*;
use std::fs;

#[track_caller]
pub(super) fn click(ui: &mut Window, selector: &str) {
    ui.app.frames(15);
    assert!(
        ui.app.find(selector).is_some(),
        "Missing {selector}: {:?}",
        ui.app.texts()
    );
    ui.app.click(selector);
    ui.app.frames(18);
    assert_eq!(ui.app.error(), None);
}

#[track_caller]
pub(super) fn wait(ui: &mut Window, layer: &str) -> Value {
    ui.settle(|d| {
        let v = d.rig_mail.view();
        !d.rig_mail.busy() && v["ready"] == true && v["layer"] == layer
    });
    ui.app.frames(24);
    let v = ui.desk.borrow().rig_mail.view();
    assert_eq!(v["notice"], "", "{v}");
    assert_eq!(ui.app.error(), None);
    v
}

fn draft(ui: &mut Window) -> String {
    let node = ui.app.find("#rig-mail-field").unwrap();
    let field = ui.app.ui.editor(node).unwrap();
    field.editor.borrow().text().into_owned()
}

#[test]
fn studio_mail_files_stay_with_the_local_ask_until_confirmed_or_cancelled() {
    ask_with_file(false);
}

#[test]
fn studio_mail_files_follow_the_selected_paired_agent_and_endpoint() {
    ask_with_file(true);
}

fn ask_with_file(paired: bool) {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let journal = dir.path().join("writes");
    let file = dir.path().join("notes.txt");
    fs::write(&file, b"abc").unwrap();
    let mode = if paired {
        "--paired-files"
    } else {
        "--attachments"
    };
    let (_studio, address) = peer("studio_mail.py", &[journal.to_str().unwrap(), mode]);
    let mut d = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
    d.rig = Rig::new("http://127.0.0.1:1").unwrap();
    d.studio = address;
    let mut ui = Window::make(d, true);
    assert!(ui.app.host.run_command("mail"));
    wait(&mut ui, "current");
    click(&mut ui, "#rig-mail-discussion");
    wait(&mut ui, "current");
    for cancel in [true, false] {
        click(&mut ui, "#rig-mail-ask");
        assert!(ui.app.find("#rig-mail-attach").is_some());
        ui.app.fill("#rig-mail-field", "Check ");
        let node = ui.app.find("#rig-mail-field").unwrap();
        let editor = ui.app.ui.editor(node).unwrap();
        ui.app
            .desktop
            .as_ref()
            .unwrap()
            .copy_files(vec![file.clone()]);
        ui.app.ui.paste_into(&editor, Some("notes.txt"));
        ui.settle(|d| d.tab().replies.view().len() == 1);
        ui.app.frames(20);
        assert_eq!(editor.editor.borrow().atoms().len(), 1);
        assert!(!journal.exists());
        if cancel {
            click(&mut ui, "#rig-mail-cancel");
            assert!(ui.desk.borrow().tab().replies.view().is_empty());
        }
    }
    ui.capture(if paired {
        "studio-mail-paired-file"
    } else {
        "studio-mail-local-file"
    });
    fs::remove_file(file).unwrap();
    click(&mut ui, "#rig-mail-send");
    let mail = wait(&mut ui, "current");
    assert_eq!(mail["receipt"]["action"], "ask");
    assert_eq!(
        fs::read_to_string(&journal).unwrap().trim(),
        "send-with-files"
    );
    assert!(ui.desk.borrow().tab().replies.view().is_empty());
}

#[test]
fn studio_mail_search_draft_reply_and_network_thread() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let journal = dir.path().join("writes");
    let (_studio, address) = peer("studio_mail.py", &[journal.to_str().unwrap()]);
    let mut d = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
    d.rig = Rig::new("http://127.0.0.1:1").unwrap();
    d.studio = address;
    let mut ui = Window::new(d);
    assert!(ui.app.host.run_command("mail"));
    let mail = wait(&mut ui, "current");
    assert_eq!(mail["items"].as_array().unwrap().len(), 2);
    assert!(ui.app.find("#rig-mail-answer-1-2").is_some());

    ui.app.fill("#rig-mail-search", "r-107");
    ui.app.frames(24);
    assert!(ui.app.find("#rig-mail-row-1").is_none());
    assert!(ui.app.find("#rig-mail-row-2").is_some());
    ui.app.fill("#rig-mail-search", "");
    click(&mut ui, "#rig-mail-row-1");
    click(&mut ui, "#rig-mail-discussion");
    assert_eq!(wait(&mut ui, "current")["items"][0]["loaded"], true);
    assert!(ui.app.tree().contains("Does this change existing chats?"));
    ui.capture("studio-mail-inbox");
    click(&mut ui, "#rig-mail-expand");
    assert!(ui.app.find("#rig-mail-list").is_none());
    click(&mut ui, "#rig-mail-expand");
    click(&mut ui, "#rig-mail-more");
    click(&mut ui, r#"role:option "Write answer""#);
    ui.app.fill("#rig-mail-field", "Only this answer.");
    click(&mut ui, "#rig-mail-cancel");
    click(&mut ui, "#rig-mail-reply");
    assert!(ui.app.find("#rig-mail-attach").is_none());
    assert!(draft(&mut ui).is_empty());
    assert!(ui.app.find("#role-voice-choose").is_some());
    ui.app.fill("#rig-mail-field", "Keep both tests.");
    ui.capture("studio-mail-reply");
    click(&mut ui, "#rig-mail-row-2");
    assert!(ui.app.find("#rig-mail-step-1").is_some());
    click(&mut ui, "#rig-mail-reply");
    assert_eq!(draft(&mut ui), "");
    click(&mut ui, "#rig-mail-cancel");
    click(&mut ui, "#rig-mail-row-1");
    click(&mut ui, "#rig-mail-reply");
    assert_eq!(draft(&mut ui), "Keep both tests.");

    let viewport = ui.app.ui.runtime.signal((1320., 846.));
    ui.app.host.window_size(viewport.clone());
    viewport.set((650., 846.));
    ui.app.ui.scene.borrow_mut().resize(650., 846.);
    ui.app.frames(48);
    assert!(ui.app.find("#rig-mail-back").is_some());
    assert!(ui.app.find("#rig-mail-list").is_none());
    assert_eq!(draft(&mut ui), "Keep both tests.");
    crate::ui_tests::capture(&mut ui.app, "studio-mail-narrow", 650, 846);
    viewport.set((1320., 846.));
    ui.app.ui.scene.borrow_mut().resize(1320., 846.);
    ui.app.frames(48);

    assert!(
        !journal.exists(),
        "Reading and changing drafts must be local"
    );
    click(&mut ui, "#rig-mail-send");
    assert_eq!(wait(&mut ui, "current")["receipt"]["action"], "reply");
    assert_eq!(fs::read_to_string(&journal).unwrap(), "reply\n");
    click(&mut ui, "#rig-mail-reply");
    assert_eq!(draft(&mut ui), "");
    click(&mut ui, "#rig-mail-cancel");
    click(&mut ui, "#rig-mail-answer-1-2");
    let mail = wait(&mut ui, "current");
    assert_eq!(mail["receipt"]["action"], "answer");
    assert_eq!(mail["items"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read_to_string(&journal).unwrap(), "reply\nanswer\n");

    click(&mut ui, "#rig-mail-replies");
    assert_eq!(wait(&mut ui, "replies")["items"][0]["status"], "picked-up");
    assert!(ui.app.tree().contains("Keep both tests."));
    ui.capture("studio-mail-replies");
    assert!(ui.app.host.run_command("sent"));
    wait(&mut ui, "sent");
    click(&mut ui, "#rig-mail-discussion");
    assert_eq!(wait(&mut ui, "sent")["items"][0]["loaded"], true);
    assert!(ui.app.tree().contains("Violet stays clear at small sizes."));
    ui.capture("studio-mail-sent");
    assert!(ui.app.host.run_command("messages"));
    wait(&mut ui, "messages");
    click(&mut ui, "#rig-mail-row-1");
    assert_eq!(wait(&mut ui, "messages")["items"][0]["loaded"], true);
    assert!(ui.app.tree().contains("Check the smaller size."));
    click(&mut ui, "#rig-mail-request");
    ui.app.fill("#rig-mail-field", "Check dark mode.");
    assert!(ui.app.tree().contains("Team lead"));
    ui.capture("studio-mail-request");
    assert_eq!(fs::read_to_string(&journal).unwrap(), "reply\nanswer\n");
    click(&mut ui, "#rig-mail-send");
    assert_eq!(wait(&mut ui, "messages")["receipt"]["action"], "request");
    assert!(ui.app.tree().contains("Check dark mode."));
    assert_eq!(
        fs::read_to_string(&journal).unwrap(),
        "reply\nanswer\nrequests\n"
    );
}

#[test]
fn studio_mail_filters_review_remote_step_and_preserve_uncertain_draft() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let journal = dir.path().join("writes");
    let (_studio, address) = peer("studio_mail.py", &[journal.to_str().unwrap()]);
    let mut d = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
    d.rig = Rig::new("http://127.0.0.1:1").unwrap();
    d.studio = address;
    let mut ui = Window::new(d);
    assert!(ui.app.host.run_command("mail"));
    wait(&mut ui, "current");
    click(&mut ui, "#rig-mail-sources");
    click(&mut ui, r#"role:option "Build server""#);
    assert!(ui.app.find("#rig-mail-row-1").is_none());
    click(&mut ui, "#rig-mail-row-2");
    assert!(!journal.exists());
    click(&mut ui, "#rig-mail-step-1");
    ui.settle(|d| !d.rig_mail.busy() && d.rig_mail.view()["receipt"]["action"] == "answer");
    ui.app.frames(24);
    assert!(ui.app.tree().contains("1 of 2"));
    assert!(ui.app.find("#rig-mail-step-2").is_some());
    ui.capture("studio-mail-checklist");
    click(&mut ui, "#rig-mail-step-1");
    assert_eq!(fs::read_to_string(&journal).unwrap(), "answer\n");
    click(&mut ui, "#rig-mail-sources");
    click(&mut ui, r#"role:option "All sources""#);

    click(&mut ui, "#rig-mail-row-1");
    click(&mut ui, "#rig-mail-reply");
    ui.app.fill("#rig-mail-field", "Save for recovery.");
    click(&mut ui, "#rig-mail-send");
    ui.settle(|d| !d.rig_mail.busy());
    assert!(ui.app.tree().contains("Delivery unconfirmed"));
    ui.capture("studio-mail-uncertain");
    assert!(ui.app.find("#rig-mail-send").is_none());
    assert_eq!(fs::read_to_string(&journal).unwrap(), "answer\nreply\n");
    click(&mut ui, "#rig-mail-refresh");
    wait(&mut ui, "current");
    click(&mut ui, "#rig-mail-reply");
    assert_eq!(draft(&mut ui), "Save for recovery.");
    click(&mut ui, "#rig-mail-cancel");
    click(&mut ui, "#rig-mail-saved");
    wait(&mut ui, "later");
    assert!(ui.app.find("#rig-mail-reply").is_none());
    click(&mut ui, "#rig-mail-view");
    click(&mut ui, r#"role:option "Needs you""#);
    wait(&mut ui, "current");
    assert!(ui.app.find("#rig-mail-row-1").is_some());
    assert_eq!(fs::read_to_string(&journal).unwrap(), "answer\nreply\n");

    click(&mut ui, "#rig-mail-history");
    wait(&mut ui, "decided");
    assert!(ui.app.host.run_command("mail"));
    wait(&mut ui, "current");
    click(&mut ui, "#rig-mail-reply");
    ui.app.fill("#rig-mail-field", "Keep both tests.");
    click(&mut ui, "#rig-mail-send");
    click(&mut ui, "#rig-place-back");
    ui.settle(|d| d.rig_place.is_empty() && !d.rig_mail.busy());
    assert_eq!(
        ui.desk.borrow().rig_mail.view()["receipt"]["action"],
        "reply"
    );
    assert!(ui.app.host.run_command("mail"));
    ui.settle(|d| d.rig_place == "Inbox");
    wait(&mut ui, "current");
    click(&mut ui, "#rig-mail-reply");
    assert!(draft(&mut ui).is_empty());
    assert_eq!(
        fs::read_to_string(&journal).unwrap(),
        "answer\nreply\nreply\n"
    );
}
