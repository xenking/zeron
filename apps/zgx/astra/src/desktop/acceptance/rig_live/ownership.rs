use super::*;

#[test]
fn missing_inventory_holds_direct_access_until_a_verified_reconnect() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let sock = tmp.path().join("api.sock");
    let missing = tmp.path().join("unavailable");
    fs::write(&missing, "/api/rigs/rig-1/nodes").unwrap();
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
    assert!(event(&ui, "send", json!({})).is_err());
    assert!(event(&ui, "ade", json!({"action":"access","value":"full"})).is_err());
    assert_eq!(ui.desk.borrow().agent_view()["available"], false);
    for route in ["/api/rigs/summary", "/healthz"] {
        fs::write(&missing, route).unwrap();
        event(&ui, "reconnect", json!({})).unwrap();
        ui.settle(read_only);
        assert!(ui.desk.borrow().rig.incomplete("fixture-host"));
    }
    fs::remove_file(&missing).unwrap();
    event(&ui, "reconnect", json!({})).unwrap();
    ui.settle(|d| read_only(d) && d.tab().managed);
    assert!(!ui.desk.borrow().rig.is_checking("fixture-host"));
    assert!(event(&ui, "send", json!({})).is_err());
    ui.capture("verified-ownership");
}
