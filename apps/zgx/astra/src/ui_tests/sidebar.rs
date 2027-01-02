//! Exercise role names, focus and routing in the same native sidebar as the application.
use super::*;

#[path = "tab_identity.rs"]
mod tab_identity;
#[path = "tab_states.rs"]
mod tab_states;

const REVIEW: &str = r#"#shell-sidebar >> role:button "Review API changes""#;
const BUILD: &str = r#"#shell-sidebar >> role:button "Update sidebar""#;

fn publish(app: &mut TestApp, state: &Json) {
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(48);
    assert_eq!(app.error(), None);
}

#[test]
fn restored_and_live_fleet_roles_keep_their_identity() {
    use zgx::scene::{Color, NodeKind};

    // Inspect the painted glyph and text, not just the accessible row name.
    fn badge(app: &mut TestApp, title: &str, role: &str) -> (Color, Vec<u8>) {
        let row = format!(r#"#shell-sidebar >> role:button "{title}""#);
        let bounds = app.bounds(&row);
        assert!(
            (39.0..=41.0).contains(&bounds.height),
            "{title}: {bounds:?}"
        );
        let mut stack = vec![app.find(&row).unwrap()];
        let scene = app.ui.scene.borrow();
        let mut ink = None;
        let mut icons = Vec::new();
        while let Some(id) = stack.pop() {
            stack.extend(scene.children(id).iter().copied());
            if scene.visible_bounds(id).is_none() {
                continue;
            }
            match scene.kind(id) {
                NodeKind::Text { text, color, .. } if text.as_ref() == role => ink = Some(*color),
                NodeKind::Svg(svg) => icons.push(svg),
                _ => {}
            }
        }
        let ink = ink.unwrap_or_else(|| panic!("Missing {role} under {title}"));
        let icon = icons
            .iter()
            .find(|svg| svg.color().or(svg.tint()) == Some(ink))
            .unwrap_or_else(|| panic!("Missing matching icon for {role}"));
        (ink, icon.bytes().to_vec())
    }

    let Shell { mut app, actions } = shell(1380.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["name"] = json!("This Mac");
    state["new_draft"] = json!(false);
    state["tabs"] = json!([{
        "id":state["id"],"pane":state["pane"],"session":"current","here":true,"online":false,
        "title":"Coordinate release","name":"This Mac","cwd":"/fixture/zeron","waiting":0,"running":false
    },{
        "id":2,"pane":"press","session":"press","here":true,"parked":true,"online":false,
        "title":"Release notes","name":"This Mac","agent_label":"press-editor@lab",
        "cwd":"/fixture/zeron","waiting":0,"running":false
    }]);
    state["j"]["working_dir"] = json!("/fixture/zeron");
    state["j"]["online"] = json!(false);
    state["j"]["catalog"] = json!([]);
    state["j"]["sidebar_catalog"] = json!([
        {"id":"current","title":"Coordinate release","working_dir":"/fixture/zeron","agent_label":"orch.lead"},
        {"id":"press","title":"Release notes","working_dir":"/fixture/zeron"},
        {"id":"qa","title":"Verify package","working_dir":"/fixture/zeron","agent_label":"qa.verify"},
        {"id":"review","title":"Check changes","working_dir":"/fixture/review","agent_label":"review.r1"},
        {"id":"session_fox_1234_a","parent_id":"current","title":"Check upgrade","agent_label":"Check upgrade"},
        {"id":"session_owl_1235_b","parent_id":"session_fox_1234_a","title":"Audit signing"}
    ]);
    publish(&mut app, &state);
    capture(&mut app, "fleet-restored", 1380, HEIGHT as u32);
    let badges = |app: &mut TestApp| {
        let marks = [
            badge(app, "Coordinate release", "Orchestrator"),
            badge(app, "Release notes", "Press Editor"),
            badge(app, "Verify package", "QA Verifier"),
            badge(app, "Check changes", "Reviewer 1"),
        ];
        for (i, (ink, icon)) in marks.iter().enumerate() {
            for (other, glyph) in &marks[..i] {
                assert_ne!(ink, other);
                assert_ne!(icon, glyph);
            }
        }
        let fox = app.bounds(r#"#shell-sidebar >> role:button "Check upgrade" >> ~"Fox""#);
        let owl = app.bounds(r#"#shell-sidebar >> role:button "Audit signing" >> ~"Owl""#);
        assert!(owl.x > fox.x && owl.y > fox.y, "{fox:?} {owl:?}");
        for glyph in ["🦊", "🦉"] {
            assert!(
                app.find(&format!(r#"#shell-sidebar >> ~"{glyph}""#))
                    .is_some()
            );
        }
        marks
    };
    let restored = badges(&mut app);
    state["j"]["online"] = json!(true);
    state["j"]["catalog"] = state["j"]["sidebar_catalog"].take();
    state["j"]["catalog"][0]["agent_label"] = json!("Builder");
    state["tabs"].as_array_mut().unwrap().pop();
    state["tabs"][0]["online"] = json!(true);
    state["seat_by_session"] = json!({
        "current":{"seat":"orch-lead@lab","role":"orch.lead"},
        "press":{"seat":"press-editor@lab","role":"press.editor"}
    });
    state["j"]["workers"] = json!([
        {"session_id":"qa","agent_label":"qa-verify@lab","status":"running"},
        {"session_id":"session_owl_1235_b","parent_session_id":"session_fox_1234_a","status":"running"}
    ]);
    publish(&mut app, &state);
    assert_eq!(badges(&mut app), restored);
    assert!(app.host.run_command("theme"));
    app.frames(40);
    capture(&mut app, "fleet-live", 1380, HEIGHT as u32);
    for ((ink, glyph), (before, icon)) in badges(&mut app).iter().zip(restored) {
        assert_ne!(*ink, before);
        assert_eq!(*glyph, icon);
    }
    app.click(r#"#shell-sidebar >> role:button "Audit signing""#);
    app.frames(12);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|event| { event["op"] == "open" && event["arg"]["id"] == "session_owl_1235_b" })
    );
}

#[test]
fn roles_belong_to_the_session_and_active_groups_keep_native_navigation() {
    let Shell { mut app, actions } = shell(1380.);
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    state["name"] = json!("This Mac");
    state["new_draft"] = json!(false);
    state["tabs"] = json!([{
        "id":state["id"],"pane":state["pane"],"session":"current","online":true,"here":true,
        "title":"Current work","name":"This Mac","cwd":"/fixture/zeron","running":false,"waiting":0
    }]);
    state["j"]["working_dir"] = json!("/fixture/zeron");
    state["j"]["model"] = json!("gpt-5.5");
    state["j"]["provider"] = json!("openai");
    state["j"]["catalog"] = json!([
        {"id":"current","title":"Current work","working_dir":"/fixture/zeron","status":"Idle"},
        {"id":"build","title":"Update sidebar","working_dir":"/fixture/zeron","parent_id":"current","agent_label":"Builder","status":"Running"},
        {"id":"review","title":"Review API changes","working_dir":"/fixture/zeron","agent_label":"Builder","status":"Idle"},
        {"id":"operator","title":"Prepare release","working_dir":"/fixture/openrig","status":"Idle"},
        {"id":"quality","title":"Check changes","working_dir":"/fixture/openrig","agent_label":"Quality","swarm_status":"waiting_for_dependency"},
        {"id":"ordinary","title":"Reviewer notes","working_dir":"/fixture/openrig","status":"Idle"},
        {"id":"old","title":"Archived task","working_dir":"/fixture/openrig","archived":true,"status":"running"}
    ]);
    state["seat_by_session"] = json!({
        "review":{"seat":"advisor.agent","role":"advisor","status":"needs_input"},
        "operator":{"seat":"operator.agent","role":"operator","status":"idle"}
    });
    state["folders"] = json!({"can_switch":true,"roots":[{"name":"zeron","path":"/fixture/zeron","branch":"main","git":true}]});
    publish(&mut app, &state);
    capture(&mut app, "roles-projects", 1380, HEIGHT as u32);
    for (title, role) in [
        ("Review API changes", "Reviewer"),
        ("Update sidebar", "Developer"),
        ("Prepare release", "Operator"),
        ("Check changes", "QA"),
    ] {
        let row = format!(r#"#shell-sidebar >> role:button "{title}""#);
        let bounds = app.bounds(&row);
        let line = app.bounds(&format!(r#"{row} >> ~"{role}""#));
        assert!(bounds.height >= 40. && bounds.height <= 48.);
        assert!(
            line.y >= bounds.y + bounds.height / 2. - 2.
                && line.y + line.height <= bounds.y + bounds.height + 1.
        );
    }
    assert!(
        app.bounds(r#"#shell-sidebar >> role:button "Reviewer notes""#)
            .height
            <= 32.
    );
    assert!(app.find(r#"#jcode-active >> ~"2""#).is_some());
    let parent = app.bounds(CURRENT);
    let child = app.bounds(BUILD);
    let gap = child.y - parent.y - parent.height;
    assert!((-1.0..=4.0).contains(&gap), "{parent:?} {child:?}");
    app.click("#jcode-active");
    app.frames(48);
    capture(&mut app, "roles-active", 1380, HEIGHT as u32);
    assert!(app.find(CURRENT).is_none() && app.find(OLD).is_none());
    let needs = app.bounds(r#".sidebar-category >> ~"Needs you""#);
    let working = app.bounds(r#".sidebar-category >> ~"Working""#);
    assert!(
        needs.y < app.bounds(REVIEW).y
            && app.bounds(REVIEW).y < working.y
            && working.y < app.bounds(BUILD).y
    );
    assert!(app.find(&format!(r#"{REVIEW} >> ~"Reviewer""#)).is_some());
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "open" || e["op"] == "send")
    );
    app.click(REVIEW);
    app.frames(12);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "open" && e["arg"]["id"] == "review")
    );
    state["seat_by_session"] = json!({});
    state["j"]["catalog"][1]["status"] = json!("done");
    publish(&mut app, &state);
    assert!(
        app.find(r#"#shell-sidebar >> ~"No active chats in Projects.""#)
            .is_some()
    );
    app.click("#jcode-projects");
    app.frames(40);
    assert!(app.find(&format!(r#"{REVIEW} >> ~"Developer""#)).is_some());
    assert!(app.find(&format!(r#"{REVIEW} >> ~"Reviewer""#)).is_none());
    app.click("#sidebar-add-project");
    app.frames(8);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "folders" && e["arg"]["action"] == "switch")
    );
    assert_eq!(app.error(), None);
}

#[test]
fn managed_chat_uses_its_own_tab_label_without_a_catalog() {
    let Shell { mut app, .. } = shell(1380.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["managed"] = json!(true);
    state["new_draft"] = json!(false);
    state["j"]["catalog"] = json!([]);
    state["j"]["session_id"] = json!("session_hidden_id");
    state["j"]["capabilities"] = json!(["force_stop_turn_v1"]);
    state["j"]["running"] = json!(true);
    state["tabs"] = json!([{
        "id":state["id"],"pane":state["pane"],"session":"session_hidden_id","online":true,
        "here":true,"managed":true,"title":"Review · Lab","name":"This Mac","waiting":0
    }]);
    publish(&mut app, &state);
    for name in [
        "Hosts", "Queue", "Results", "Context", "Cache", "Todos", "Topics",
    ] {
        app.host
            .shared("astra.panel", Value::Nil)
            .set(Value::from(name));
        app.frames(16);
        assert_eq!(app.error(), None, "{name}");
        assert!(app.shown("#session-action"), "{name}");
        assert!(!app.shown("#jcode-inspector"));
        assert!(!app.shown(r#"role:button "Park draft text""#));
        let bounds = app.bounds("#session-action");
        if name == "Queue" {
            assert!(bounds.height <= 83.);
            assert!(!app.shown(r#"role:button "Force stop…""#));
            capture(&mut app, "managed-queue", 1380, HEIGHT as u32);
        }
        if name == "Hosts" {
            capture(&mut app, "managed-hosts", 1380, HEIGHT as u32);
        }
        assert!(
            bounds.y + bounds.height <= app.bounds("#managed-chat").y + 1.,
            "{name}"
        );
        app.click("#session-action-close");
        app.frames(10);
        assert!(!app.shown("#session-action"));
    }
    let row = r#"#shell-sidebar >> role:button "Review · Lab""#;
    let fallback = r#"#shell-sidebar >> role:button "Agent chat""#;
    assert!(app.find(row).is_some());
    assert!(
        app.find(r#"#shell-sidebar >> role:button "session_hidden_id""#)
            .is_none()
    );
    state["tabs"][0]["here"] = json!(false);
    publish(&mut app, &state);
    assert!(app.find(row).is_none());
    assert!(app.find(fallback).is_some());
    state["tabs"][0]["here"] = json!(true);
    state["j"]["catalog"] = json!([{"id":"session_hidden_id","title":"Release notes"}]);
    publish(&mut app, &state);
    assert!(
        app.find(r#"#shell-sidebar >> role:button "Release notes""#)
            .is_some()
    );
    assert!(app.find(row).is_none());
}

#[test]
fn child_request_only_marks_the_chat_that_owns_the_question() {
    let Shell { mut app, .. } = shell(1380.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["tabs"] = json!([{
        "id":state["id"],"pane":state["pane"],"session":"current","online":true,"here":true,
        "title":"Current work","name":"This Mac","cwd":"/fixture/zeron","running":true,
        "waiting":1,"session_status":"idle"
    }]);
    state["j"]["catalog"] = json!([
        {"id":"current","title":"Current work","working_dir":"/fixture/zeron","status":"idle"},
        {"id":"build","title":"Update sidebar","working_dir":"/fixture/zeron","parent_id":"current","swarm_status":"running"}
    ]);
    state["j"]["decisions"] = json!([{
        "owner":"build","source":"other","stamp":"one","kind":"question",
        "id":"ask:one","revision":2,"title":"Choose a target","blocked":false,"groupable":false,
        "questions":[],"choices":[],"images":[],
        "fields":[{"id":"target","label":"Target","kind":"text","required":true}]
    }]);
    publish(&mut app, &state);
    app.click("#jcode-active");
    app.frames(48);
    assert!(app.find(CURRENT).is_none());
    assert!(app.find(BUILD).is_some());
    assert!(app.find(r#".sidebar-category >> ~"Needs you""#).is_some());
    assert!(app.find(r#".sidebar-category >> ~"Working""#).is_none());
    state["j"]["decisions"] = json!([]);
    state["tabs"][0]["waiting"] = json!(0);
    publish(&mut app, &state);
    assert!(app.find(CURRENT).is_none());
    assert!(app.find(BUILD).is_some());
    assert!(app.find(r#".sidebar-category >> ~"Needs you""#).is_none());
    assert!(app.find(r#".sidebar-category >> ~"Working""#).is_some());
}

#[test]
fn project_fold_and_remote_folder_dialog_preserve_host_identity() {
    let Shell { mut app, actions } = shell(1320.);
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    state["folders"] = json!({"roots":[],"remote_switch":true});
    state["j"]["catalog"][0]["agent_label"] = json!("planner");
    publish(&mut app, &state);
    assert!(app.find(&format!(r#"{CURRENT} >> ~"Planner""#)).is_some());
    app.click("#jcode-projects");
    app.frames(48);
    assert!(app.find(CURRENT).is_none());
    app.click("#jcode-projects");
    app.frames(48);
    assert!(app.find(CURRENT).is_some());
    app.click("#sidebar-add-project");
    app.frames(16);
    app.fill("#remote-folder-path", "/fixture/second");
    app.keys("Enter");
    app.frames(24);
    let switches = || {
        actions
            .borrow()
            .iter()
            .filter(|e| e["op"] == "folders")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(switches().len(), 1);
    assert_eq!(switches()[0]["token"], state["token"]);
    assert_eq!(
        switches()[0]["arg"],
        json!({"action":"switch","value":"/fixture/second"})
    );
    let shortcut = app
        .host
        .commands()
        .get()
        .into_iter()
        .find(|cmd| cmd.id == "shell.new_project")
        .unwrap();
    assert_eq!(shortcut.key.as_deref(), Some("cmd+shift+n"));
    assert!(app.host.run_command(&shortcut.id));
    app.frames(24);
    assert!(app.find("#remote-folder-path").is_some());
    app.keys("Escape");
    app.frames(24);
    assert!(app.find("#remote-folder-path").is_none());
    app.click(r#"#shell-sidebar >> role:button "Search""#);
    app.frames(24);
    app.click(r#"#palette-list >> role:option "New project""#);
    app.frames(24);
    app.fill("#remote-folder-path", "/fixture/bound");
    assert_eq!(app.text("#draft"), "Keep this draft");
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| matches!(e["op"].as_str(), Some("new" | "open" | "send")))
    );
    state["token"] = json!("next-host");
    state["managed"] = json!(true);
    state["j"]["catalog"][0]["agent_label"] = Json::Null;
    publish(&mut app, &state);
    assert!(app.find("#remote-folder-path").is_none());
    assert!(app.find("#sidebar-add-project").is_none());
    assert_eq!(switches().len(), 1);
    assert!(app.bounds(CURRENT).height <= 32.);
}

#[test]
fn managed_tab_keeps_personal_projects_and_routes_back_on_the_active_token() {
    let Shell { mut app, actions } = shell(1380.);
    let mut personal: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    personal["name"] = json!("This Mac");
    personal["new_draft"] = json!(false);
    personal["j"]["working_dir"] = json!("/fixture/zeron");
    personal["j"]["catalog"] = json!([
        {"id":"current","title":"Current work","working_dir":"/fixture/zeron"},
        {"id":"review","title":"Review API changes","working_dir":"/fixture/openrig"},
        {"id":"build","title":"Update sidebar","working_dir":"/fixture/jcode"}
    ]);
    personal["seat_by_session"] = json!({"review":{"seat":"reviewer@lab","role":"advisor"}});
    personal["tabs"] = json!([
        {"id":personal["id"],"pane":personal["pane"],"session":"current","here":true,"online":true,
            "title":"Current work","name":"This Mac","cwd":"/fixture/zeron","waiting":0,"running":false},
        {"id":102,"pane":"review-pane","session":"review","here":true,"online":true,"managed":true,
            "title":"Review API changes","name":"This Mac","waiting":0,"running":false},
        {"id":103,"pane":"other-pane","session":"other","here":false,"online":true,
            "title":"Other machine","name":"Remote","cwd":"/remote/project","waiting":0,"running":false}
    ]);
    let mut seat = personal.clone();
    seat["id"] = json!(102);
    seat["token"] = json!("102-1");
    seat["pane"] = json!("review-pane");
    seat["managed"] = json!(true);
    seat["draft"]["text"] = json!("");
    seat["j"]["session_id"] = json!("review");
    seat["j"]["read_only"] = json!(true);
    seat["j"]["working_dir"] = json!("/fixture/openrig");
    seat["j"]["rows"] = json!([{"id":"summary","role":"assistant","text":"Review in progress"}]);
    // One project is present only in the live personal tab, another only in
    // the navigation catalog. The read-only seat itself has a single row.
    seat["j"]["sidebar_catalog"] = json!([personal["j"]["catalog"][2]]);
    seat["j"]["catalog"] = json!([personal["j"]["catalog"][1]]);
    let check = |app: &mut TestApp, state: &Json| {
        publish(app, state);
        for selector in [CURRENT, REVIEW, BUILD] {
            let node = app
                .find(selector)
                .unwrap_or_else(|| panic!("Missing {selector}"));
            assert!(
                app.ui.scene.borrow().visible_bounds(node).is_some(),
                "{selector}"
            );
        }
        assert!(!app.shown(r#"#shell-sidebar >> role:button "Other machine""#));
    };
    check(&mut app, &personal);
    app.click("#jcode-tab-102");
    app.frames(10);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "tab" && e["token"] == personal["token"] && e["arg"]["id"] == 102)
    );
    check(&mut app, &seat);
    capture(&mut app, "sidebar-managed-projects", 1380, HEIGHT as u32);
    app.click(&format!("#jcode-tab-{}", personal["id"]));
    app.frames(10);
    assert!(actions.borrow().iter().any(|e| e["op"] == "tab"
        && e["token"] == seat["token"]
        && e["arg"]["id"] == personal["id"]));
    check(&mut app, &personal);
    assert_eq!(app.text("#draft"), "Keep this draft");
    capture(&mut app, "sidebar-personal-projects", 1380, HEIGHT as u32);
    app.click("#jcode-tab-102");
    app.frames(10);
    check(&mut app, &seat);
    app.click(BUILD);
    app.frames(12);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "open" && e["token"] == seat["token"] && e["arg"]["id"] == "build")
    );
    assert!(!actions.borrow().iter().any(|e| e["op"] == "send"));
}
