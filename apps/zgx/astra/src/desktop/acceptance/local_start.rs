use super::*;

#[test]
fn local_start_skips_managed_read_only_and_non_default_tabs() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    d.tabs[0].managed = true;
    d.connect_on_launch();
    d.tabs[0].managed = false;
    d.tabs[0].harness.view.read_only = true;
    d.connect_on_launch();
    d.tabs[0].harness.view.read_only = false;
    for profile in [
        Profile::Ssh {
            alias: "fixture".into(),
        },
        Profile::Iroh {
            target: "fixture".into(),
            relay_urls: vec![],
        },
        Profile::Local {
            socket: tmp.path().join("explicit.sock"),
        },
        Profile::ThisMac {
            socket: tmp.path().join("override.sock"),
        },
    ] {
        d.tabs[0].host.profile = profile;
        d.connect_on_launch();
        assert_eq!(d.tab().harness.view.generation, 0);
    }
}

#[test]
fn local_start_button_requires_a_failed_default_local_connection() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    let attempt = json!({"token":d.tab().token(), "op":"start_jcode"});
    assert!(d.act(attempt.clone()).is_err());
    d.tabs[0].harness.view.can_start_jcode = true;
    d.tabs[0].harness.view.status = "Offline".into();
    d.tabs[0].managed = true;
    assert!(d.act(attempt.clone()).is_err());
    d.tabs[0].managed = false;
    d.tabs[0].harness.view.read_only = true;
    assert!(d.act(attempt.clone()).is_err());
    d.tabs[0].harness.view.read_only = false;
    d.tabs[0].host.profile = Profile::Local {
        socket: tmp.path().join("absent.sock"),
    };
    assert!(d.act(attempt).is_err());
    d.tabs[0].harness.view.can_start_jcode = false;
    let mut ui = Window::new(d);
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.error.is_some());
    assert!(!ui.desk.borrow().tab().harness.view.can_start_jcode);
    assert!(!ui.app.tree().contains("Start Jcode"));
    // A stale UI snapshot cannot grant launch authority on a custom socket.
    let mut snapshot = ui.desk.borrow().state();
    snapshot["j"]["can_start_jcode"] = json!(true);
    ui.app
        .host
        .shared("astra", Lua::Nil)
        .set(Lua::from_json(&snapshot.to_string()).unwrap());
    ui.app.frames(8);
    assert!(ui.app.tree().contains("Start Jcode"));
    ui.app.ui.input.forget_clicks();
    ui.app.click("#connect");
    assert!(ui.desk.borrow().notice.contains("This Mac"));
}

#[test]
#[ignore = "requires the private sandbox created by astra/fixtures/local_start.py"]
fn isolated_local_start_and_reuse() {
    let root = PathBuf::from(std::env::var_os("ASTRA_TEST_LOCAL_START").unwrap());
    assert_eq!(root.parent(), Some(std::path::Path::new("/private/tmp")));
    assert_eq!(root.canonicalize().unwrap(), root);
    let native = root.join("runtime/native.sock");
    assert_eq!(
        jcode_sdk::api_socket_path(),
        root.join("runtime/verified.sock")
    );
    assert_eq!(jcode_sdk::api::legacy_socket_path(), native);
    let mut d = Desktop::new(Store::open(root.join("profile")).unwrap()).unwrap();
    d.rig = Rig::new("http://127.0.0.1:1").unwrap();
    let mut ui = Window::new(d);
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.can_start_jcode);
    assert!(!native.exists());
    // A file installed between first contact and Start must not be replaced
    // or bypassed, even if the UI still offers to start the local API.
    let default_api = jcode_sdk::api_socket_path();
    std::fs::write(&default_api, "reserved").unwrap();
    ui.app.ui.input.forget_clicks();
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.error.is_some());
    assert!(!ui.desk.borrow().tab().harness.view.can_start_jcode);
    assert!(!native.exists());
    assert_eq!(std::fs::read(&default_api).unwrap(), b"reserved");
    std::fs::remove_file(&default_api).unwrap();
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.can_start_jcode);
    ui.capture("local-start");
    drop(ui);

    // Real cold launch. Only the restored focused pane may start a worker.
    let mut d = Desktop::new(Store::open(root.join("profile")).unwrap()).unwrap();
    d.rig = Rig::new("http://127.0.0.1:1").unwrap();
    d.select(d.hosts[0].clone(), None, false, false).unwrap();
    d.save_layout().unwrap();
    let focus = d.tab().pane.clone();
    drop(d);
    let mut d = Desktop::new(Store::open(root.join("profile")).unwrap()).unwrap();
    d.rig = Rig::new("http://127.0.0.1:1").unwrap();
    assert_eq!(d.tab().pane, focus);
    assert_eq!(d.active, 1);
    d.connect_on_launch();
    assert_eq!(d.tab().harness.view.status, "Connecting");
    assert_eq!(d.tabs[0].harness.view.generation, 0);
    let mut ui = Window::new(d);
    assert!(!ui.app.tree().contains("This Mac · Offline"));
    ui.settle(|d| d.tab().harness.view.online);
    assert!(!ui.desk.borrow().tabs[0].harness.view.online);
    // Inspect the catalog connection without creating a chat session.
    let original = ui.desk.borrow().tab().harness.search_client().unwrap();
    let bridge = original.runtime_identity.as_ref().unwrap().pid;
    let daemon = original.local_session_daemon().unwrap();
    let socket = original.socket_path().to_path_buf();
    assert!(socket.starts_with(root.join("runtime")));
    assert_ne!(socket, jcode_sdk::api_socket_path());
    let mut second = Desktop::new(Store::open(root.join("second")).unwrap()).unwrap();
    second.rig = Rig::new("http://127.0.0.1:1").unwrap();
    second.connect_on_launch();
    let mut second = Window::new(second);
    second.settle(|d| d.tab().harness.view.online);
    let peer = second.desk.borrow().tab().harness.search_client().unwrap();
    assert_eq!(peer.runtime_identity.as_ref().unwrap().pid, bridge);
    assert_eq!(peer.local_session_daemon(), Some(daemon));
    drop((peer, second));
    assert!(!ui.app.tree().contains("Start Jcode"));
    let token = ui.desk.borrow().tab().token();
    assert!(
        ui.desk
            .borrow_mut()
            .act(json!({"token":token, "op":"start_jcode"}))
            .is_err()
    );
    ui.desk
        .borrow_mut()
        .act(json!({"token":token, "op":"reconnect"}))
        .unwrap();
    ui.settle(|d| d.tab().harness.view.online);
    let reused = ui.desk.borrow().tab().harness.search_client().unwrap();
    assert_eq!(reused.local_session_daemon(), Some(daemon));
    assert_eq!(reused.runtime_identity.as_ref().unwrap().pid, bridge);
    let token = ui.desk.borrow().tab().token();
    ui.desk
        .borrow_mut()
        .act(json!({"token":token, "op":"disconnect"}))
        .unwrap();
    ui.desk.borrow_mut().connect_on_launch();
    assert_eq!(ui.desk.borrow().tab().harness.view.status, "Offline");
    drop((original, reused));
    jcode_sdk::bundle_bridge::retire_bridge_if_pid(&socket, bridge, Duration::from_secs(2))
        .unwrap();
    ui.settle(|_| !socket.parent().unwrap().exists());
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.can_start_jcode);
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(36);
    ui.app.click("#start-jcode");
    ui.settle(|d| d.tab().harness.view.online);
    let revived = ui.desk.borrow().tab().harness.search_client().unwrap();
    assert_eq!(revived.local_session_daemon(), Some(daemon));
    let second = revived.runtime_identity.as_ref().unwrap().pid;
    assert_ne!(second, bridge);
    assert!(!jcode_sdk::api_socket_path().exists());
    let socket = revived.socket_path().to_path_buf();
    let token = ui.desk.borrow().tab().token();
    ui.desk
        .borrow_mut()
        .act(json!({"token":token, "op":"disconnect"}))
        .unwrap();
    drop(revived);
    jcode_sdk::bundle_bridge::retire_bridge_if_pid(&socket, second, Duration::from_secs(2))
        .unwrap();
    ui.settle(|_| !socket.parent().unwrap().exists());
    std::fs::write(root.join("passed"), "cold reuse warm").unwrap();
}
