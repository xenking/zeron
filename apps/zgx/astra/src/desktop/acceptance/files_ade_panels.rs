//! Exercise actual menu anchors, not a copy of the menu catalog.
use super::*;

fn open(w: &mut Window, target: &DesktopTarget, selector: &str) -> Value {
    assert_eq!(
        ok(w, select(target, selector))["status"],
        "scheduled",
        "{selector}"
    );
    refresh(w);
    state(w, target)
}

#[test]
fn workspace_shows_the_native_menu_and_reviews_rig_without_overwriting_the_draft() {
    let (tmp, _peer, mut w, _) = checkout();
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    refresh(&mut w);
    let target = grant(&mut w, "#agent-full");
    w.app.fill("#draft", "Keep my draft.");
    refresh(&mut w);
    let panel = state(&mut w, &target);
    let menus = panel["menus"].as_array().unwrap();
    for name in ["Add", "Model picker"] {
        assert!(
            menus.contains(&json!(name)),
            "{name} missing from {menus:?}"
        );
    }
    assert!(
        panel["rig_sections"]
            .as_array()
            .unwrap()
            .contains(&json!("Build"))
    );
    assert_eq!(panel["draft_available"], false);
    for bad in [
        "menu:Attach",
        "menu:Send",
        "rig:Run",
        "pin:absent",
        "panel:Terminal",
    ] {
        denied(&mut w, select(&target, bad));
    }
    let add = open(&mut w, &target, "menu:Add");
    assert_eq!(add["active_panel"], "menu:Add", "{add}");
    assert!(w.app.texts().iter().any(|t| t.starts_with("Attach a file")));
    w.capture("ade-add-menu");
    for name in ["Modes", "Skills", "MCP"] {
        assert!(
            menus.contains(&json!(name)),
            "{name} missing from {menus:?}"
        );
        let selector = format!("menu:{name}");
        let shown = open(&mut w, &target, &selector);
        assert_eq!(
            shown["active_panel"],
            selector,
            "{shown} {:?}",
            w.app.texts()
        );
    }
    assert_eq!(
        open(&mut w, &target, "menu:Model picker")["active_panel"],
        "menu:Model picker"
    );
    let reachable = |app: &mut zgx_script::testing::TestApp| {
        let Some(n) = app.find("#model-sources") else {
            return false;
        };
        let scene = app.ui.scene.borrow();
        let b = scene.hit_bounds(n);
        scene
            .hit_test_all(b.x + b.width / 2., b.y + b.height / 2.)
            .contains(&n)
    };
    assert!(w.app.wait_until(reachable));
    w.capture("ade-model-open");
    let closed = open(&mut w, &target, "panel:Close");
    assert_ne!(closed["active_panel"], "menu:Model picker");
    // Cached popovers can outlive the animation. They must no longer take clicks.
    assert!(w.app.wait_until(|app| !reachable(app)));
    w.capture("ade-model-closed");
    assert_eq!(open(&mut w, &target, "panel:Find")["active_panel"], "Find");
    assert!(w.app.find("#chat-find").is_some());
    open(&mut w, &target, "panel:Close");
    assert!(w.app.find("#chat-find").is_none());
    assert_eq!(
        open(&mut w, &target, "panel:Hide sidebar")["sidebar"],
        false
    );
    assert_eq!(open(&mut w, &target, "panel:Sidebar")["sidebar"], true);
    assert_eq!(
        open(&mut w, &target, "panel:Files")["active_panel"],
        "Files"
    );
    assert_eq!(
        open(&mut w, &target, "panel:Expand panel")["panel_expanded"],
        true
    );
    assert_eq!(
        open(&mut w, &target, "panel:Restore panel")["panel_expanded"],
        false
    );
    open(&mut w, &target, "panel:Close");
    assert_eq!(
        ok(&mut w, select(&target, "settings:about"))["status"],
        "pending"
    );
    assert!(w.app.find("#about-check").is_none());
    click(&mut w, "#agent-show");
    assert!(w.app.find("#about-check").is_some());
    click(&mut w, r#"role:button "Back to chats""#);
    assert_eq!(
        ok(&mut w, select(&target, "rig:Build"))["status"],
        "pending"
    );
    assert_ne!(w.desk.borrow().rig.view().section, "Build");
    click(&mut w, "#agent-show");
    assert_eq!(w.desk.borrow().rig.view().section, "Build");
    assert_eq!(state(&mut w, &target)["active_panel"], "rig:Build");
    open(&mut w, &target, "panel:Close");
    assert_eq!(w.desk.borrow().tab().draft.text, "Keep my draft.");
}

#[test]
fn actions_cannot_take_focus_from_an_answer_or_transcription() {
    let (tmp, _peer, mut w, _) = checkout();
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    refresh(&mut w);
    let target = grant(&mut w, "#agent-full");
    let active = w.desk.borrow().active;
    w.desk.borrow_mut().tabs[active].harness.view.transcribing = true;
    assert_eq!(state(&mut w, &target)["draft_available"], false);
    denied(&mut w, select(&target, "panel:Find"));
    {
        let mut d = w.desk.borrow_mut();
        let v = &mut d.tabs[active].harness.view;
        v.transcribing = false;
        v.decisions.push(crate::harness::Decision {
            id: "ask:wait".into(),
            stamp: "ask:1".into(),
            owner: "session_1".into(),
            kind: "question".into(),
            title: "Choose".into(),
            requester: None,
            revision: 1,
            choices: vec!["A".into()],
            gate_accounts: Vec::new(),
            blocked: false,
            questions: vec![],
            fields: vec![],
            layout: None,
            images: vec![],
            attachments: vec![],
            draft: None,
            groupable: false,
        });
        d.dirty = true;
    }
    refresh(&mut w);
    let response = state(&mut w, &target);
    assert_eq!(response["menus"], json!([]));
    assert_eq!(response["draft_available"], false);
    for selector in [
        "menu:Add",
        "panel:Close",
        "panel:Find",
        "settings:appearance",
    ] {
        denied(&mut w, select(&target, selector));
    }
    assert_eq!(w.desk.borrow().tab().harness.view.decisions.len(), 1);
    assert!(w.app.find("#chat-find").is_none());
}

#[test]
fn pin_uses_an_existing_card_and_never_chooses_an_action() {
    let (tmp, _peer, mut w, _) = checkout();
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    refresh(&mut w);
    let target = grant(&mut w, "#agent-full");
    let mut session = crate::surfaces::Session::default();
    let snapshot = serde_json::from_value(json!({"instances":[{
        "id":"review","applet":"jcode.agent",
        "scope":{"kind":"session","session_id":"session_1"},
        "placement":{"kind":"inline","session_id":"session_1","anchor":{"kind":"end"}},
        "document":{"title":"Review first turn","revision":3,"view":
            jcode_applet_types::compile_express(r#"root = ReviewChange("Review first turn", "Check the first response.", "change1")"#).unwrap()}
    }]})).unwrap();
    {
        let mut d = w.desk.borrow_mut();
        let i = d.active;
        d.tabs[i].harness.view.surfaces = session.replace("session_1", snapshot, None, false);
        d.dirty = true;
    }
    refresh(&mut w);
    let s = state(&mut w, &target);
    let id = s["cards"][0]["id"].as_str().expect("live report");
    let pin = format!("pin:{id}");
    let panel = open(&mut w, &target, &pin);
    assert_eq!(panel["active_panel"], "Report", "{panel}");
    assert!(w.app.find("#pinned-surface").is_some());
    assert!(w.app.texts().iter().any(|t| t == "Request changes"));
    w.capture("ade-pin-report");
    open(&mut w, &target, "panel:Close");
    assert!(w.app.find("#pinned-surface").is_none());
    {
        let mut d = w.desk.borrow_mut();
        let i = d.active;
        d.tabs[i].harness.view.surfaces.clear();
        d.dirty = true;
    }
    denied(&mut w, select(&target, &pin));
}
