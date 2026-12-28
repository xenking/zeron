use super::*;

#[test]
#[ignore = "requires two generations of a disposable local Jcode with a held fake provider"]
fn isolated_bridge_restart_and_confirmed_stop() {
    let dir = PathBuf::from(std::env::var_os("ASTRA_RECOVERY_ROOT").unwrap());
    assert_eq!(
        std::fs::read_to_string(dir.join(".allow-astra-ui-test"))
            .unwrap()
            .trim(),
        "synthetic-only"
    );
    let tmp = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desk.hosts[0].profile = Profile::Local {
        socket: dir.join("runtime/api.sock"),
    };
    desk.tabs[0].host = desk.hosts[0].clone();
    desk.tabs[0].draft.cwd = dir.join("home").display().to_string();
    let mut ui = Window::new(desk);
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.online);
    ui.app.fill("#draft", "First isolated recovery message");
    ui.settle(|d| d.tab().draft.text == "First isolated recovery message");
    ui.app.click("#send");
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        v.session_id.is_some()
            && !v.running
            && v.rows.iter().any(|r| r.role == "assistant")
            && d.tab().draft.text.is_empty()
    });
    ui.app.fill("#draft", "Text not sent");
    ui.settle(|d| d.tab().draft.text == "Text not sent");
    let old = ui.desk.borrow().tab().token();
    let sid = ui.desk.borrow().tab().target.clone().unwrap();
    let before = ui
        .desk
        .borrow()
        .tab()
        .harness
        .client()
        .unwrap()
        .runtime_identity
        .as_ref()
        .unwrap()
        .pid;
    std::fs::write(dir.join("restart"), "restart").unwrap();
    ui.settle(|d| !d.tab().harness.view.online && d.tab().recovery.is_some());
    {
        let mut desk = ui.desk.borrow_mut();
        let token = desk.tab().token();
        assert!(
            desk.act(json!({"token":token,"op":"command","arg":{"kind":"cancel"}}))
                .is_err()
        );
        assert_eq!(desk.tab().draft.text, "Text not sent");
        assert!(!desk.tab().draft.uncertain);
    }
    ui.settle(|d| {
        d.tab().harness.view.session_id.as_ref() == Some(&sid) && d.tab().harness.view.online
    });
    {
        let mut desk = ui.desk.borrow_mut();
        assert_ne!(
            desk.tab()
                .harness
                .client()
                .unwrap()
                .runtime_identity
                .as_ref()
                .unwrap()
                .pid,
            before
        );
        assert_ne!(desk.tab().token(), old);
        assert!(
            desk.act(json!({"token":old,"op":"send","arg":{"text":"Text not sent"}}))
                .is_err()
        );
        let v = &desk.tab().harness.view;
        assert_eq!(
            v.rows
                .iter()
                .filter(|r| r.role == "user" && r.text.contains("First isolated recovery message"))
                .count(),
            1
        );
        assert!(!v.rows.iter().any(|r| r.text.contains("Text not sent")));
        assert_eq!(desk.tab().draft.text, "Text not sent");
    }
    println!("Distinct bridge PID, same session, one user row, no replay, stale commands rejected");
    ui.app.fill("#draft", "[e2e:hold:forced]");
    ui.settle(|d| d.tab().draft.text == "[e2e:hold:forced]");
    ui.app.click("#send");
    ui.settle(|d| d.tab().harness.view.running && dir.join("forced.held").exists());
    assert!(ui.app.host.run_command("queue"));
    ui.app.frames(8);
    ui.app.click(r#"role:button "Force stop…""#);
    ui.app.frames(4);
    assert!(ui.desk.borrow().tab().harness.view.running);
    assert!(ui.app.tree().contains("Confirm force stop"));
    ui.app.click(r#"role:button "Confirm force stop""#);
    ui.settle(|d| !d.tab().harness.view.running);
    assert!(ui.desk.borrow().tab().harness.view.online);
    assert!(matches!(
        ui.desk.borrow().tab().harness.view.status.as_str(),
        "Stopped" | "Idle" | "idle" | "stopped"
    ));
    std::fs::write(dir.join("forced.release"), "done").unwrap();
    println!("Stopped the held turn only after explicit confirmation");
}
