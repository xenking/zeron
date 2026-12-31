//! Real ZGX window -> API bridge -> Jcode agent -> desktop tool -> Zeron endpoint.
//! Only the model is scripted. All socket peers are separate OS processes.
use super::*;
use jcode_sdk::{ConnectOptions, JcodeClient, desktop_control};
use std::{env, fs, os::unix::fs::PermissionsExt, path::Path};

const PRIMARY: &str = "session_ade_guide_0001";
const OTHER: &str = "session_ade_other_0002";

fn refresh(w: &mut Window) {
    w.settle(|_| true);
    w.app.frames(12);
    assert_eq!(w.app.error(), None);
}

#[track_caller]
fn click(w: &mut Window, id: &str) {
    assert!(
        w.app.find(id).is_some(),
        "Missing {id}: {:?}",
        w.app.texts()
    );
    w.app.click(id);
    refresh(w);
}

fn prompt(w: &mut Window, dir: &Path, step: &str, other: Option<&JcodeClient>) {
    let dialog: Value =
        serde_json::from_slice(&fs::read(dir.join("dialog.json")).unwrap()).unwrap();
    let question = dialog[step][0].as_str().unwrap();
    let answer = dialog[step][1].as_str().unwrap();
    let done = dir.join(format!("done-{step}"));
    assert!(!done.exists());
    // Drive the first request through the actual composer. The later probes
    // preserve a user draft while exercising the underlying Jcode chat.
    if step == "private" {
        w.app.fill("#draft", question);
        w.app.frames(10);
        click(w, "#send");
    } else if let Some(other) = other {
        other.send_message(OTHER, question, vec![], None).unwrap();
    } else {
        let client = w.desk.borrow().tab().harness.client().unwrap();
        client
            .send_message(PRIMARY, question, vec![], None)
            .unwrap();
    }
    w.settle(|d| {
        if let Ok(message) = fs::read_to_string(dir.join("failure")) {
            panic!("Provider check failed during {step}: {message}");
        }
        let view = &d.tab().harness.view;
        assert!(view.error.is_none(), "{:?}", view.error);
        assert!(
            view.decisions.is_empty(),
            "Unexpected approval during {step}"
        );
        done.is_file()
            && (other.is_some()
                || (!view.running && view.rows.iter().any(|r| r.text.contains(answer))))
    });
    refresh(w);
}

fn highlighted(w: &mut Window, lines: (u32, u32)) {
    w.settle(|d| !d.tab().workspace.view.busy);
    refresh(w);
    let d = w.desk.borrow();
    let view = &d.tab().workspace.view;
    assert!(view.error.is_empty(), "{}", view.error);
    assert_eq!(view.path, "src/guide.rs");
    assert!(view.text.contains("let total = fresh + cached;"));
    let h = view.highlight.as_ref().expect("Expected code highlight");
    assert_eq!(h.path, view.path);
    assert_eq!((h.start, h.end), lines);
    assert!(w.app.find("#code-editor").is_some());
    assert!(w.app.find("#code-guide").is_some());
}

fn check_preferences(w: &mut Window, dir: &Path) {
    assert!(w.app.host.run_command("agent-controls"));
    refresh(w);
    click(w, "#agent-full");
    assert!(desktop_control::endpoints().unwrap().is_empty());
    click(w, "#agent-grant");
    w.app.keys("Escape");
    refresh(w);
    let file = w.desk.borrow().store.workspace_file();
    let before = fs::read(&file).unwrap();
    let mut expected: Value = serde_json::from_slice(&before).unwrap();
    let wrap = expected["preferences"]["word_wrap"].as_bool().unwrap();
    expected["preferences"]["word_wrap"] = json!(!wrap);
    let draft = w.desk.borrow().tab().draft.text.clone();
    prompt(w, dir, "menu", None);
    assert!(
        w.app.find("#model-sources").is_some(),
        "{:?}",
        w.app.texts()
    );
    w.capture("ade-live-menu");
    w.app.keys("Escape");
    refresh(w);
    assert_eq!(w.desk.borrow().tab().draft.text, draft);
    prompt(w, dir, "propose", None);
    assert_eq!(w.desk.borrow().agent_view()["pending"]["preferences"], true);
    click(w, "#agent-show");
    assert_eq!(fs::read(&file).unwrap(), before);
    w.capture("ade-live-review");
    click(w, "#agent-apply");
    refresh(w);
    let actual: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(actual, expected);
    click(w, "#agent-undo");
    refresh(w);
    assert_eq!(fs::read(&file).unwrap(), before);
    click(w, "#agent-revoke");
    assert!(desktop_control::endpoints().unwrap().is_empty());
}

#[test]
#[ignore = "requires the disposable daemon and loopback provider in fixtures/desktop_control.py"]
fn isolated_ade_control() {
    let dir = PathBuf::from(env::var_os("ASTRA_ADE_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(dir.starts_with("/private/tmp") && dir.ends_with("lab-ade"));
    assert_eq!(
        fs::read_to_string(dir.join(".allow-astra-ade")).unwrap(),
        "synthetic-only"
    );
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    assert_eq!(jcode_sdk::user_jcode_home(), dir.join("client"));
    let socket = dir.join("runtime/verified.sock");
    assert_eq!(jcode_sdk::api_socket_path(), socket);
    assert_eq!(socket.canonicalize().unwrap(), socket);
    let controls = desktop_control::socket_dir();
    assert_eq!(controls, dir.join("controls"));
    assert_eq!(controls.canonicalize().unwrap(), controls);
    assert!(desktop_control::endpoints().unwrap().is_empty());
    let pid = |name| env::var(name).unwrap().parse::<u32>().unwrap();
    let daemon = pid("ASTRA_ADE_PID");
    let bridge = pid("ASTRA_API_PID");
    assert_ne!(daemon, bridge);
    assert_ne!(daemon, std::process::id());

    let mut desk = Desktop::new(Store::open(dir.join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desk.hosts[0].profile = Profile::Local {
        socket: socket.clone(),
    };
    desk.tabs[0].host = desk.hosts[0].clone();
    desk.tabs[0].target = Some(PRIMARY.into());
    desk.tabs[0].connect();
    let mut w = Window::new(desk);
    w.settle(|d| {
        let t = d.tab();
        let v = &t.harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        v.online && v.session_id.as_deref() == Some(PRIMARY) && t.workspace.view.can_browse
    });
    {
        let d = w.desk.borrow();
        let t = d.tab();
        let c = t.harness.client().unwrap();
        assert_eq!(c.runtime_identity.as_ref().unwrap().pid, bridge);
        let owner = t.harness.local_runtime().expect("Verified local daemon");
        assert_eq!(owner.0, daemon);
        assert!(owner.1 > 0);
        assert_eq!(d.agent_view()["available"], true);
        assert_eq!(d.agent_view()["granted"], false);
    }
    prompt(&mut w, &dir, "private", None);
    assert!(w.app.host.run_command("agent-controls"));
    refresh(&mut w);
    click(&mut w, "#agent-navigate");
    assert!(desktop_control::endpoints().unwrap().is_empty());
    assert_eq!(w.desk.borrow().agent_view()["granted"], false);
    w.capture("ade-live-grant");
    click(&mut w, "#agent-grant");
    assert_eq!(w.desk.borrow().agent_view()["follow"], true);
    let endpoints = desktop_control::endpoints().unwrap();
    assert_eq!(endpoints.len(), 1);
    let socket_file = &endpoints[0];
    assert_eq!(
        socket_file.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    w.app.keys("Escape");
    refresh(&mut w);
    prompt(&mut w, &dir, "guide", None);
    highlighted(&mut w, (2, 4));
    w.capture("ade-live-follow");

    let draft = "Keep this draft.";
    w.app.fill("#draft", draft);
    refresh(&mut w);
    prompt(&mut w, &dir, "denied", None);
    {
        let d = w.desk.borrow();
        assert_eq!(d.agent_view()["access"], "navigation");
        assert_eq!(d.tab().draft.text, draft);
        assert!(d.tab().sending.is_none());
    }
    click(&mut w, "#agent-follow");
    assert_eq!(w.desk.borrow().agent_view()["follow"], false);
    prompt(&mut w, &dir, "paused", None);
    assert!(w.desk.borrow().agent_view()["pending"].is_object());
    assert!(w.desk.borrow().tab().workspace.view.highlight.is_none());
    w.capture("ade-live-paused");
    click(&mut w, "#agent-show");
    highlighted(&mut w, (1, 1));
    assert_eq!(w.desk.borrow().agent_view()["follow"], false);

    // Keep the grant active while the other chat attempts to reuse the
    // captured target. The tool must use its real source session for both calls.
    let other = JcodeClient::connect(ConnectOptions {
        socket_path: Some(socket),
        ensure_runtime: false,
        ..ConnectOptions::default()
    })
    .unwrap();
    other.attach_session(OTHER).unwrap();
    prompt(&mut w, &dir, "other", Some(&other));
    other.detach_session(OTHER).unwrap();
    assert_eq!(w.desk.borrow().agent_view()["granted"], true);
    continuity::select(&mut w, OTHER);
    assert_eq!(w.desk.borrow().agent_view()["granted"], false);
    assert_eq!(w.desk.borrow().agent_view()["access"], "off");
    assert!(w.desk.borrow().tab().workspace.view.highlight.is_none());
    continuity::select(&mut w, PRIMARY);
    refresh(&mut w);
    assert_eq!(w.desk.borrow().tab().draft.text, draft);
    click(&mut w, "#agent-access");
    click(&mut w, "#agent-revoke");
    assert!(!socket_file.exists());
    w.app.keys("Escape");
    refresh(&mut w);
    prompt(&mut w, &dir, "revoked", None);
    assert_eq!(w.desk.borrow().agent_view()["granted"], false);
    assert_eq!(w.desk.borrow().tab().draft.text, draft);
    assert!(w.app.host.run_command("shell.settings"));
    refresh(&mut w);
    click(&mut w, r#"role:tab "About""#);
    click(&mut w, "#about-check");
    let page = w.app.texts().join("\n");
    assert!(
        page.contains("Checked locally")
            && page.contains("connected")
            && page.contains("Jcode API bridge")
            && page.contains("Bridge revision matches the SDK."),
        "{page}"
    );
    w.capture("about-live");
    click(&mut w, r#"role:button "Back to chats""#);
    check_preferences(&mut w, &dir);
    assert_eq!(w.desk.borrow().tab().draft.text, draft);
    fs::write(dir.join("ok"), b"").unwrap();
}
