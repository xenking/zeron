//! Real ZGX controls and a real session-scoped Desktop socket. Only the
//! harness fixture's runtime identity is provided by the test process.
use super::*;
use jcode_sdk::desktop_control::{
    DesktopAction as Action, DesktopResponse as Reply, DesktopTarget, request_from_session,
};
use serde_json::Value;

fn refresh(w: &mut Window) {
    w.settle(|_| true);
    w.app.frames(15);
    assert_eq!(w.app.error(), None);
}
fn click(w: &mut Window, id: &str) {
    assert!(
        w.app.find(id).is_some(),
        "{id} missing. {:?}. {:?}",
        w.app.texts(),
        w.desk.borrow().agent_view()
    );
    w.app.click(id);
    refresh(w);
}
fn ask(w: &mut Window, source: &'static str, action: Action) -> Reply {
    let socket = w.desk.borrow().agent_test_socket().unwrap();
    let worker = thread::spawn(move || {
        request_from_session(&socket, action, Duration::from_secs(3), source).unwrap()
    });
    w.settle(|_| worker.is_finished());
    worker.join().unwrap()
}
fn ok(w: &mut Window, action: Action) -> Value {
    match ask(w, "session_1", action) {
        Reply::Ok { result } => result,
        Reply::Error { message, .. } => panic!("Request rejected: {message}"),
    }
}
fn denied(w: &mut Window, action: Action) {
    assert!(matches!(ask(w, "session_1", action), Reply::Error { .. }));
}
fn select(target: &DesktopTarget, selector: &str) -> Action {
    Action::Click {
        target: target.clone(),
        selector: selector.into(),
        allow_user_window: false,
    }
}
fn grant(w: &mut Window, level: &str) -> DesktopTarget {
    assert!(w.app.host.run_command("agent-controls"));
    refresh(w);
    click(w, level);
    if level == "#agent-full" {
        w.capture("ade-controls");
    }
    click(w, "#agent-grant");
    assert_eq!(
        w.desk.borrow().agent_view()["granted"],
        true,
        "{}",
        w.desk.borrow().notice
    );
    w.app.keys("Escape");
    refresh(w);
    assert!(w.app.find("#agent-access").is_some());
    let list = ok(w, Action::List {});
    assert_eq!(list["sessions"], json!([{"session_id":"session_1"}]));
    serde_json::from_value(list["target"].clone()).unwrap()
}
fn state(w: &mut Window, target: &DesktopTarget) -> Value {
    ok(
        w,
        Action::State {
            target: target.clone(),
        },
    )["panel"]
        .clone()
}

#[test]
fn follows_one_session_pauses_for_review_and_revokes_the_socket() {
    let (tmp, _peer, mut w, root) = checkout();
    fs::write(
        root.join("guide.rs"),
        "fn guide() {\n    let visible = true;\n    assert!(visible);\n}\n",
    )
    .unwrap();
    assert!(w.desk.borrow().agent_test_socket().is_none());
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    refresh(&mut w);
    let target = grant(&mut w, "#agent-navigate");
    let file = w.desk.borrow().agent_test_socket().unwrap();
    let panel = state(&mut w, &target);
    assert_eq!(panel["policy"], "navigation");
    let on_screen = panel["visible_transcript_items"].as_array().unwrap();
    assert!(!on_screen.is_empty(), "Live edge has no rows: {panel}");
    assert!(on_screen.iter().all(|item| {
        panel["loaded_transcript_items"]
            .as_array()
            .unwrap()
            .contains(item)
    }));
    click(&mut w, "#agent-access");
    assert_eq!(
        state(&mut w, &target)["visible_transcript_items"],
        json!([])
    );
    w.app.keys("Escape");
    refresh(&mut w);
    assert_eq!(
        state(&mut w, &target)["visible_transcript_items"],
        json!(on_screen)
    );
    assert!(matches!(
        ask(&mut w, "other", Action::List {}),
        Reply::Error { .. }
    ));
    let mut forged = target.clone();
    forged.session_id = "other".into();
    denied(&mut w, Action::State { target: forged });
    for bad in [
        "send",
        "panel:Files",
        "panel:Model picker",
        "code:../guide.rs#L1",
        "code:/etc/hosts#L1",
        "code:.env#L1",
        "code:guide.rs#L4-L2",
        "code:guide.rs#L0",
        "setting:word_wrap=true",
    ] {
        denied(&mut w, select(&target, bad));
    }
    let accepted = ok(&mut w, select(&target, "code:guide.rs#L2-L4"));
    assert_eq!(accepted["status"], "scheduled");
    w.settle(|d| !d.tab().workspace.view.busy);
    refresh(&mut w);
    assert!(w.app.find("#code-guide").is_some());
    assert!(w.app.find("#code-editor").is_some());
    assert!(state(&mut w, &target)["file"].is_object());
    w.capture("ade-follow");
    click(&mut w, "#agent-follow");
    assert_eq!(state(&mut w, &target)["follow"], false);
    assert_eq!(
        ok(&mut w, select(&target, "code:guide.rs#L1"))["status"],
        "pending"
    );
    denied(&mut w, select(&target, "code:guide.rs#L4"));
    w.capture("ade-paused");
    click(&mut w, "#agent-dismiss");
    assert!(state(&mut w, &target)["pending"].is_null());
    assert_eq!(
        ok(&mut w, select(&target, "code:guide.rs#L1"))["status"],
        "pending"
    );
    click(&mut w, "#agent-show");
    w.settle(|d| !d.tab().workspace.view.busy);
    assert_eq!(state(&mut w, &target)["follow"], false);
    click(&mut w, "#agent-access");
    click(&mut w, "#agent-revoke");
    assert!(!file.exists());
    w.app.keys("Escape");
    refresh(&mut w);
    let later = grant(&mut w, "#agent-suggest");
    assert_ne!(target.window_id, later.window_id);
    denied(&mut w, Action::State { target });
    assert_eq!(state(&mut w, &later)["follow"], false);
    let socket = w.desk.borrow().agent_test_socket().unwrap();
    {
        let mut d = w.desk.borrow_mut();
        let i = d.active;
        d.tabs[i].harness.view.online = false;
        assert!(d.poll_control());
    }
    assert!(!socket.exists());
}

#[test]
fn grants_stage_only_an_empty_draft_and_review_preferences() {
    let (tmp, _peer, mut w, _root) = checkout();
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    refresh(&mut w);
    let target = grant(&mut w, "#agent-full");
    let panel = state(&mut w, &target);
    assert_eq!(panel["policy"], "full");
    assert_eq!(
        ok(&mut w, select(&target, "panel:Model picker"))["status"],
        "scheduled"
    );
    refresh(&mut w);
    assert!(w.app.find("#model-sources").is_some());
    assert!(w.desk.borrow().tab().draft.text.is_empty());
    w.app.keys("Escape");
    refresh(&mut w);
    let wrap = panel["preferences"]["word_wrap"]
        .as_bool()
        .expect("mirrored Zeron preference");
    let file = w.desk.borrow().store.workspace_file();
    let before = fs::read(&file).unwrap();
    for s in [
        "setting:access=full",
        "setting:allow_edit=true",
        "settings:token",
        "panel:Terminal",
    ] {
        denied(&mut w, select(&target, s));
    }
    let proposal = select(&target, &format!("setting:word_wrap={}", !wrap));
    assert_eq!(ok(&mut w, proposal)["status"], "pending");
    assert_eq!(fs::read(&file).unwrap(), before);
    click(&mut w, "#agent-show");
    w.capture("ade-proposal");
    click(&mut w, "#agent-apply");
    refresh(&mut w);
    assert_eq!(
        state(&mut w, &target)["preferences"]["word_wrap"],
        !wrap,
        "{}",
        w.desk.borrow().notice
    );
    click(&mut w, "#agent-undo");
    refresh(&mut w);
    assert_eq!(state(&mut w, &target)["preferences"]["word_wrap"], wrap);
    assert_eq!(fs::read(&file).unwrap(), before);
    w.app.keys("Escape");
    refresh(&mut w);
    let draft = |allow| Action::SetComposer {
        target: target.clone(),
        text: "Keep this draft.".into(),
        allow_user_window: allow,
    };
    denied(&mut w, draft(false));
    assert_eq!(ok(&mut w, draft(true))["sent"], false);
    denied(&mut w, draft(true));
    denied(
        &mut w,
        Action::Send {
            target: target.clone(),
            allow_user_window: true,
        },
    );
    denied(
        &mut w,
        Action::PressKey {
            target,
            key: "Enter".into(),
            allow_user_window: true,
        },
    );
    assert_eq!(w.desk.borrow().tab().draft.text, "Keep this draft.");
    assert!(w.desk.borrow().tab().sending.is_none());
}
