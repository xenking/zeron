use super::skills::{apply, fixture};
use super::*;

fn open_about(app: &mut TestApp) {
    assert!(app.host.run_command("shell.settings"));
    app.frames(36);
    app.click(r#"role:tab "About""#);
    app.frames(36);
    assert_eq!(app.error(), None);
    assert!(app.texts().join("\n").contains("About Zeron Jcode"));
}

fn check(app: &mut TestApp) -> String {
    app.click("#about-check");
    app.frames(12);
    assert_eq!(app.error(), None);
    app.texts().join("\n")
}

fn assert_local(events: &[serde_json::Value]) {
    for event in events {
        assert!(
            !matches!(
                event["op"].as_str(),
                Some("send" | "command" | "connect" | "reconnect" | "start_jcode" | "open" | "new")
            ),
            "{event}"
        );
    }
}

#[test]
fn release_notes_stay_in_settings_and_preserve_the_draft() {
    let (mut app, mut state, events) = fixture(1024.);
    state["j"]["server"] = json!("jcode-harness-api-bridge/1.2.3");
    apply(&mut app, &state);
    assert!(!app.texts().join("\n").contains("Release notes"));
    app.fill("#draft", "Keep this unsent.");
    app.frames(12);
    events.borrow_mut().clear();
    for length in [9, 10] {
        state["j"]["revision"] = json!(&harness::SDK_REVISION[..length]);
        apply(&mut app, &state);
        open_about(&mut app);
        let page = app.texts().join("\n");
        assert_eq!(page.matches("Release notes").count(), 1, "{page}");
        assert!(
            page.contains(
                include_str!("../../RELEASE_NOTES.txt")
                    .lines()
                    .next()
                    .unwrap()
            )
        );
        assert!(page.contains(env!("CARGO_PKG_VERSION")));
        assert!(page.contains("Jcode API bridge 1.2.3"), "{page}");
        assert!(!page.contains("Jcode Server 1.2.3"));
        assert!(check(&mut app).contains("Bridge revision matches the SDK."));
        assert!(check(&mut app).contains("Check again"));
        app.click(r#"role:button "Back to chats""#);
        app.frames(36);
        app.click("#draft");
        assert_eq!(
            app.ui.focused_editor().unwrap().value().get(),
            "Keep this unsent."
        );
    }
    assert_local(&events.borrow());
}

#[test]
fn compatibility_review_tracks_the_selected_host_and_reports_missing_data() {
    let (mut app, mut state, events) = fixture(1024.);
    state["j"]["server"] = json!("jcode/1.2.3");
    state["j"]["revision"] = json!(harness::SDK_REVISION);
    apply(&mut app, &state);
    events.borrow_mut().clear();
    open_about(&mut app);
    assert!(app.texts().join("\n").contains("Jcode Server 1.2.3"));
    assert!(check(&mut app).contains("Server revision matches the SDK."));
    state["token"] = json!("second-2");
    state["j"]["revision"] = json!("123456789");
    apply(&mut app, &state);
    assert!(!app.texts().join("\n").contains("Checked locally"));
    let page = check(&mut app);
    assert!(
        page.contains("Revisions differ") && page.contains("connected"),
        "{page}"
    );
    state["j"]["revision"] = json!("untrusted-text");
    state["j"]["server"] = json!("unexpected/untrusted-text");
    apply(&mut app, &state);
    let page = check(&mut app);
    assert!(page.contains("Revision comparison unavailable."));
    assert!(!page.contains("untrusted-text"));
    state["j"]["online"] = json!(false);
    apply(&mut app, &state);
    assert!(app.find("#about-check").is_none());
    assert!(app.texts().join("\n").contains("Connect to a server"));
    state["j"]["unsupported_protocol"] = json!(true);
    apply(&mut app, &state);
    assert!(app.texts().join("\n").contains("Incompatible protocol"));
    app.click(r#"role:button "Connections""#);
    app.frames(36);
    assert!(app.find("#host-details").is_none());
    assert!(
        app.find(r##"#session-action >> role:button "Connect""##)
            .is_some()
    );
    assert_local(&events.borrow());
}

#[test]
fn background_holds_report_the_host_without_opening_the_current_queue() {
    let (mut app, mut state, events) = fixture(1320.);
    let tab = &mut state["tabs"][0];
    tab["online"] = json!(true);
    tab["here"] = json!(false);
    tab["messages_pending"] = json!(true);
    tab["update_deferred"] = json!(true);
    apply(&mut app, &state);
    events.borrow_mut().clear();
    open_about(&mut app);
    assert!(app.texts().join("\n").contains("No update hold reported"));
    state["tabs"][0]["here"] = json!(true);
    for (field, label) in [
        ("update_deferred", "Update deferred"),
        ("messages_pending", "Messages pending"),
    ] {
        apply(&mut app, &state);
        assert!(app.texts().join("\n").contains(label));
        assert!(app.find(r#"role:button "Review queue""#).is_none());
        if field == "update_deferred" {
            capture(&mut app, "about-background-hold", 1320, 840);
        }
        state["tabs"][0][field] = json!(false);
    }
    for (field, value, idle, label) in [
        ("waiting", json!(1), json!(0), "Request pending"),
        ("running", json!(true), json!(false), "Active chats"),
    ] {
        state["tabs"][0][field] = value;
        apply(&mut app, &state);
        assert!(app.texts().join("\n").contains(label));
        state["tabs"][0][field] = idle;
    }
    apply(&mut app, &state);
    assert!(app.texts().join("\n").contains("No update hold reported"));
    assert_local(&events.borrow());
}

#[test]
fn update_review_distinguishes_active_chats_from_an_actual_server_hold() {
    let (mut app, mut state, events) = fixture(1320.);
    prepare_text(&mut app, 1320, 840);
    state["tabs"][0]["online"] = json!(true);
    state["tabs"][0]["here"] = json!(false);
    state["tabs"][0]["session_status"] = json!("waiting");
    apply(&mut app, &state);
    events.borrow_mut().clear();
    open_about(&mut app);
    assert!(app.texts().join("\n").contains("No update hold reported"));
    state["tabs"][0]["here"] = json!(true);
    apply(&mut app, &state);
    assert!(app.texts().join("\n").contains("Request pending"));
    state["tabs"][0]["session_status"] = json!("running");
    apply(&mut app, &state);
    assert!(app.texts().join("\n").contains("Active chats"));
    state["j"]["running"] = json!(true);
    state["j"]["rollout"] = json!("Saving a checkpoint for the active turn.");
    apply(&mut app, &state);
    assert!(app.find(r#"role:button "Review queue""#).is_none());
    state["j"]["cancellable_rollout"] = json!("hold-1");
    apply(&mut app, &state);
    let page = check(&mut app);
    assert!(page.contains("Update deferred"));
    assert!(page.contains("Saving a checkpoint for the active turn."));
    capture(&mut app, "about-update-review", 1320, 840);
    app.click(r#"role:button "Review queue""#);
    app.frames(36);
    assert!(
        app.find(r##"#session-action >> role:button "Cancel wait""##)
            .is_some()
    );
    assert_local(&events.borrow());
}

#[test]
fn desktop_checks_work_offline_and_do_not_touch_server_or_draft() {
    use std::{cell::Cell, rc::Rc};
    let automatic = Rc::new(Cell::new(true));
    let count = Rc::new(Cell::new(0));
    let (mut app, mut state, events) = super::skills::fixture_with(1024., |host| {
        host.shared("jcode.desktop_build", "38");
        let pref = automatic.clone();
        host.function("jcode.automatic_updates", move |arg| {
            if let Value::Bool(on) = arg {
                pref.set(on);
            }
            Value::Bool(pref.get())
        });
        let calls = count.clone();
        host.async_action("jcode.check_updates", move |_| {
            calls.set(calls.get() + 1);
            async { Ok(Value::from("unpublished")) }
        });
    });
    state["j"]["online"] = json!(false);
    apply(&mut app, &state);
    app.fill("#draft", "Unsent while offline");
    events.borrow_mut().clear();
    assert!(app.host.run_command("shell.check_updates"));
    app.frames(16);
    assert_eq!(count.get(), 1);
    assert!(
        app.texts()
            .join(" ")
            .contains("No desktop release is published yet.")
    );
    open_about(&mut app);
    assert!(app.find("#about-check").is_none());
    assert!(app.texts().join(" ").contains("Desktop updates"));
    app.click(r#"role:switch "Check automatically""#);
    app.frames(22);
    assert!(!automatic.get());
    app.click("#desktop-update-check");
    app.frames(12);
    assert_eq!(count.get(), 2);
    assert_eq!(app.error(), None);
    app.frames(220);
    capture(&mut app, "desktop-updates", 1024, 840);
    app.click(r#"role:button "Back to chats""#);
    app.frames(36);
    assert_eq!(app.text("#draft"), "Unsent while offline");
    assert_local(&events.borrow());
}
