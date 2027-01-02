use super::*;

fn assert_send_blocked(ui: &Window) {
    let mut desk = ui.desk.borrow_mut();
    let index = desk.active;
    desk.tabs[index].draft.text = "Blocked".into();
    drop(desk);
    let error = event(ui, "send", json!({})).unwrap_err();
    assert_eq!(error, "Managed chat is read-only here.");
    assert_eq!(ui.desk.borrow().tab().draft.text, "Blocked");
}

#[test]
fn direct_open_refreshes_a_previously_empty_inventory_with_fleet_closed() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let sock = tmp.path().join("api.sock");
    let absent = tmp.path().join("unseated");
    fs::write(&absent, b"").unwrap();
    let (_core, base) = peer("rig_fixture.py", &["--unseated", absent.to_str().unwrap()]);
    let (_harness, _) = peer("harness_fixture.py", &["--socket", sock.to_str().unwrap()]);
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new(&base).unwrap();
    desk.hosts[0].profile = Profile::Local { socket: sock };
    desk.tabs[0].host = desk.hosts[0].clone();
    let mut ui = Window::new(desk);
    ui.app.click("#connect");
    ui.settle(|d| !d.tab().harness.view.catalog.is_empty() && !d.rig.is_checking("fixture-host"));
    assert!(ui.desk.borrow().rig.managed().is_empty());
    fs::remove_file(absent).unwrap();
    event(&ui, "open", json!({"id":"session_1"})).unwrap();
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(
            v.session_id.is_none() || (v.read_only && !v.local_owner),
            "Stale inventory permitted a writable attach"
        );
        v.session_id.as_deref() == Some("session_1") && !v.rows.is_empty()
    });
    assert!(ui.desk.borrow().tab().managed);
    assert!(ui.desk.borrow().rig.view().section.is_empty());
    assert_send_blocked(&ui);
}

#[test]
fn missing_inventory_holds_direct_access_until_a_verified_reconnect() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let sock = tmp.path().join("api.sock");
    let missing = tmp.path().join("unavailable");
    fs::write(&missing, "/healthz").unwrap();
    let (_core, base) = peer(
        "rig_fixture.py",
        &["--unavailable", missing.to_str().unwrap()],
    );
    let (_harness, _) = peer("harness_fixture.py", &["--socket", sock.to_str().unwrap()]);
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new(&base).unwrap();
    let mut host = desk.hosts[0].clone();
    host.profile = Profile::Local { socket: sock };
    host.self_host_id = Some("fixture-host".into());
    desk.select(host, Some("session_1".into()), false, true)
        .unwrap();
    let mut ui = Window::new(desk);
    let read_only = |d: &Desktop| {
        let v = &d.tab().harness.view;
        assert!(!v.local_owner);
        assert!(v.session_id.is_none() || v.read_only);
        v.session_id.as_deref() == Some("session_1") && !v.rows.is_empty()
    };
    ui.settle(read_only);
    assert!(ui.desk.borrow().rig.incomplete("fixture-host"));
    assert!(!ui.desk.borrow().tab().managed);
    assert_send_blocked(&ui);
    assert!(event(&ui, "ade", json!({"action":"access","value":"full"})).is_err());
    assert_eq!(ui.desk.borrow().agent_view()["available"], false);
    for route in ["/api/rigs/summary", "/api/rigs/rig-1/nodes", "/healthz"] {
        fs::write(&missing, route).unwrap();
        event(&ui, "reconnect", json!({})).unwrap();
        ui.settle(read_only);
        assert!(ui.desk.borrow().rig.incomplete("fixture-host"));
    }
    fs::remove_file(&missing).unwrap();
    event(&ui, "reconnect", json!({})).unwrap();
    ui.settle(|d| read_only(d) && d.tab().managed);
    assert!(!ui.desk.borrow().rig.is_checking("fixture-host"));
    assert_send_blocked(&ui);
    ui.capture("verified-ownership");
}
