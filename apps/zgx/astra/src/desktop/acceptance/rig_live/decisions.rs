use super::*;

fn request(args: &[&str], history: &str, check: impl FnOnce(&mut Window, &str)) {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let sock = tmp.path().join("api.sock");
    let (_core, base) = peer("rig_fixture.py", args);
    let (_harness, _) = peer(
        "harness_fixture.py",
        &[
            "--socket",
            sock.to_str().unwrap(),
            "--review",
            history,
            "--finish-after",
            "0.1",
        ],
    );
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new(&base).unwrap();
    desk.hosts[0].profile = Profile::Local { socket: sock };
    desk.tabs[0].host = desk.hosts[0].clone();
    let mut ui = Window::new(desk);
    ui.app.click("#connect");
    ui.settle(|d| !d.tab().harness.view.catalog.is_empty());
    show(&mut ui, "Fleet");
    ui.action("Open Jcode");
    ui.settle(|d| d.rig.view().decision_owner.is_some() && !d.rig.view().busy);
    ui.settle(|d| {
        let chat = &d.tab().harness.view;
        !chat.running
            && chat
                .rows
                .iter()
                .any(|r| r.text.contains("ready for review"))
    });
    ui.app.frames(36);
    assert!(ui.desk.borrow().tab().managed);
    assert!(ui.desk.borrow().tab().harness.view.read_only);
    // The fixture supplied a real title. The role must not replace it.
    assert!(ui.app.tree().contains("Workspace checks"));
    assert_eq!(counts(&base)["post"], 0);
    check(&mut ui, &base);
}

fn counts(base: &str) -> Value {
    ureq::get(&format!("{base}/_stats"))
        .call()
        .unwrap()
        .into_json()
        .unwrap()
}

#[test]
fn managed_choice_is_explicit_once_and_primary_is_rightmost() {
    request(&["--edit"], "short", |w, base| {
        let (_, keep) = buttons(w, "Keep edit").pop().unwrap();
        let (_, change) = buttons(w, "Request changes").pop().unwrap();
        w.capture("decision-chat");
        let mut bounds = |id| w.app.bounds(&format!("#astra-rig-action-{id}"));
        let a = bounds(&keep);
        let b = bounds(&change);
        assert!(a.x >= b.x + b.width);
        let frame = w.app.bounds(&format!("#rig-decision-{keep}"));
        let footer = w.app.bounds("#managed-chat");
        assert!(frame.y + frame.height < footer.y);
        assert_eq!(w.app.tree().matches("Keep the proposed edit?").count(), 1);
        assert!((frame.x + frame.width - (a.x + a.width)).abs() < 20.);
        w.app.keys("Enter");
        w.app.frames(8);
        assert!(!w.desk.borrow().rig.view().busy);
        assert_eq!(counts(base)["post"], 0);
        w.action("Keep edit");
        assert!(w.desk.borrow().rig.view().prompt.is_none());
        event(w, "rig", json!({"action":"click","id":keep})).unwrap();
        w.settle(|d| !d.rig.view().busy && d.rig.view().notice.contains("recorded"));
        assert!(buttons(w, "Keep edit").is_empty());
        assert_eq!(counts(base)["post"], 1);
        assert_eq!(counts(base)["recorded"], 1);
        w.capture("decision-receipt");
    });
}

#[test]
fn managed_choice_has_one_owner_after_trace_and_inbox_return() {
    request(&["--edit"], "short", |w, base| {
        let assert_one = |w: &mut Window| {
            w.app.frames(24);
            assert_eq!(w.app.tree().matches("Keep the proposed edit?").count(), 1);
            for title in ["Keep edit", "Request changes"] {
                assert_eq!(buttons(w, title).len(), 1);
                assert_eq!(
                    w.app.texts().iter().filter(|text| *text == title).count(),
                    1
                );
            }
            assert!(w.app.find("#astra-rig-confirm").is_none());
            assert_eq!(counts(base)["post"], 0);
        };
        assert_one(w);
        let (_, old) = buttons(w, "Keep edit").pop().unwrap();
        w.app.click("#trace-open");
        w.settle(|d| d.trace_page()["mode"] == "session");
        w.app.click("#trace-close");
        w.settle(|d| d.trace_page()["open"] == false);
        assert_one(w);
        show(w, "Inbox");
        assert_one(w);
        assert!(w.app.host.run_command("dismiss"));
        w.settle(|d| d.rig.view().decision_owner.is_some() && !d.rig.view().busy);
        assert_one(w);
        assert_ne!(buttons(w, "Keep edit")[0].1, old);
        event(w, "rig", json!({"action":"click","id":old})).unwrap();
        assert!(!w.desk.borrow().rig.view().busy);
        assert_eq!(counts(base)["post"], 0);
        w.capture("decision-back");
    });
}

#[test]
fn managed_choice_follows_long_history_in_a_narrow_window() {
    request(&["--edit"], "long", |w, base| {
        w.app.ui.scene.borrow_mut().resize(870., 720.);
        w.app.frames(48);
        let (_, keep) = buttons(w, "Keep edit").pop().unwrap();
        crate::ui_tests::capture(&mut w.app, "decision-narrow", 870, 720);
        let frame = w.app.bounds(&format!("#rig-decision-{keep}"));
        let footer = w.app.bounds("#managed-chat");
        assert!(
            frame.y > 0. && frame.y + frame.height < footer.y,
            "{frame:?} {footer:?}"
        );
        assert!(
            footer.y - frame.y - frame.height < 110.,
            "stale composer height"
        );
        assert_eq!(w.app.tree().matches("Keep the proposed edit?").count(), 1);
        w.action("Request changes");
        w.settle(|d| !d.rig.view().busy && d.rig.view().notice.contains("recorded"));
        assert_eq!(counts(base)["post"], 1);
    });
}

#[test]
fn request_requires_review_if_the_option_performs_a_repair() {
    request(&["--edit", "--repair"], "short", |w, base| {
        assert!(buttons(w, "Keep edit").is_empty());
        show(w, "Inbox");
        w.action("Keep edit");
        w.settle(|d| d.rig.view().prompt.is_some());
        w.app.click("#astra-rig-cancel");
        w.settle(|d| d.rig.view().prompt.is_none());
        assert_eq!(counts(base)["post"], 0);
    });
}

#[test]
fn managed_decision_rechecks_current_binding() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let marker = dir.path().join("rebound");
    request(
        &["--edit", "--rebound", marker.to_str().unwrap()],
        "short",
        |w, base| {
            fs::write(marker.as_path(), b"rebind").unwrap();
            w.action("Keep edit");
            w.settle(|d| !d.rig.view().busy && d.rig.view().notice.contains("changed"));
            assert_eq!(counts(base)["post"], 0);
        },
    );
}

#[test]
fn managed_response_is_reviewed_inline() {
    request(&["--resolve"], "short", |w, base| {
        let mut previous = None;
        for cancel in [true, false] {
            w.action("Record decision");
            w.settle(|d| {
                d.rig
                    .view()
                    .prompt
                    .as_ref()
                    .is_some_and(|p| p.inline.is_some())
            });
            w.app.fill("#role-feedback", "Please run both tests.");
            w.app.frames(8);
            assert!(!w.app.tree().contains("#astra-rig-scroll"));
            assert_eq!(counts(base)["post"], 0);
            if cancel {
                previous = w
                    .desk
                    .borrow()
                    .rig
                    .view()
                    .prompt
                    .as_ref()
                    .map(|p| p.id.clone());
                w.app.click("#astra-rig-cancel");
                w.settle(|d| d.rig.view().prompt.is_none());
            } else {
                let old = previous.take().unwrap();
                event(w, "rig", json!({"action":"cancel","id": old})).unwrap();
                event(
                    w,
                    "rig",
                    json!({"action":"confirm","id": old,"value":"Stale"}),
                )
                .unwrap();
                assert!(w.desk.borrow().rig.view().prompt.is_some());
                assert_eq!(counts(base)["post"], 0);
                w.capture("decision-input");
                w.app.click("#astra-rig-confirm");
                w.settle(|d| !d.rig.view().busy && d.rig.view().notice.contains("recorded"));
            }
        }
        assert_eq!(counts(base)["post"], 1);
        assert_eq!(counts(base)["recorded"], 1);
    });
}
