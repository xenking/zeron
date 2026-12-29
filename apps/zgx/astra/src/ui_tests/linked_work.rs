//! Native transcript actions follow the current host and server-reported links.
use super::*;

fn publish(app: &mut TestApp, state: &Json) {
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(28);
    assert_eq!(app.error(), None);
}

// The native popover retains its node tree while closed.
fn linked_work_is_visible(app: &mut TestApp) -> bool {
    app.tree()
        .lines()
        .any(|line| line.contains("#linked-work-openrig ") && !line.contains(" hidden"))
}

#[test]
fn linked_work_tracks_only_this_session_and_dismisses_on_host_switch() {
    let (Shell { mut app, actions }, mut s) = header::populated(1440.);
    assert_eq!(
        app.tree().matches("#swarm-status ").count(),
        1,
        "{}",
        app.tree()
    );
    app.click("#swarm-status");
    app.frames(24);
    let text = app.texts().join("\n");
    for label in [
        "2 agents",
        "1 needs you",
        "Reviewer · Needs you",
        "Developer · Working",
        "Linked work",
        "OpenRig Work",
    ] {
        assert!(text.contains(label), "{label} {text}");
    }
    assert!(app.find("#status-worker-test").is_none());
    assert!(app.find("#status-worker-fleet").is_none());
    assert!(app.bounds("#status-worker-review").y < app.bounds("#status-worker-meter").y);
    capture(&mut app, "linked-work", 1440, HEIGHT as u32);
    s["j"]["workers"][1]["status"] = json!("waiting_for_dependency");
    publish(&mut app, &s);
    assert!(!app.texts().iter().any(|line| line == "1 needs you"));
    assert!(
        app.texts()
            .iter()
            .any(|line| line == "Reviewer · Waiting for dependency")
    );
    app.click("#status-worker-review");
    app.frames(20);
    assert!(!linked_work_is_visible(&mut app));
    assert!(
        actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "open" && e["token"] == s["token"] && e["arg"]["id"] == "review")
    );
    app.click("#swarm-status");
    app.frames(20);
    assert!(linked_work_is_visible(&mut app));
    s["token"] = json!("alternate-host/2");
    s["j"]["host_id"] = json!("alternate-host");
    s["name"] = json!("Other host");
    s["j"]["workers"] = json!([
        {"session_id":"orphan","status":"running","agent_label":"Unrelated"},
        {"session_id":"review","status":"running","parent_session_id":"other"}
    ]);
    s["j"]["catalog"] = json!([
        {"id":"current","title":"Current work","status":"Idle"},
        {"id":"review","title":"Independent chat","status":"Idle"},
        {"id":"topic","title":"Question","parent_id":"current","status":"Idle"}
    ]);
    s["j"]["topics"] = json!([{"session_id":"topic","parent_session_id":"current"}]);
    s["seat_by_session"] = json!({"review":{"role":"QA","seat":"qa.agent","status":"needs_input"}});
    publish(&mut app, &s);
    assert!(app.find("#swarm-status").is_none(), "{}", app.tree());
    assert!(!linked_work_is_visible(&mut app));
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "send" || e["op"] == "new")
    );
}

#[test]
fn work_opens_explicitly_and_a_managed_reply_returns_to_the_known_tab() {
    let (Shell { mut app, actions }, mut s) = header::populated(1440.);
    s["seat_by_session"]["review"] =
        json!({"role":"advisor","seat":"advisor.agent","status":"needs_input"});
    s["j"]["workers"][1]["status"] = json!("idle");
    s["j"]["workers"][1]["agent_label"] = json!("Operator");
    publish(&mut app, &s);
    app.click("#swarm-status");
    app.frames(25);
    assert!(
        app.texts()
            .iter()
            .any(|line| line == "Reviewer · Needs you")
    );
    app.click("#linked-work-openrig");
    app.frames(25);
    assert!(!linked_work_is_visible(&mut app));
    assert!(
        actions.borrow().iter().any(|e| e["op"] == "rig"
            && e["arg"]["action"] == "show"
            && e["arg"]["value"] == "Work"),
        "{:?}",
        actions.borrow()
    );
    assert_eq!(
        app.host.shared("astra.panel", Value::Nil).get().to_json(),
        r#""OpenRig""#
    );
    app.host
        .shared("astra.panel", Value::Nil)
        .set(Value::from_json(r#""""#).unwrap());
    s["token"] = json!("managed/2");
    s["managed"] = json!(true);
    s["j"]["read_only"] = json!(true);
    s["j"]["session_id"] = json!("review");
    s["j"]["workers"] = json!([]);
    s["return_tab"] = json!({"id":42,"title":"Original parent"});
    publish(&mut app, &s);
    assert!(
        app.find(r#"#side-back >> ~"Original parent""#).is_some(),
        "{}",
        app.tree()
    );
    assert!(app.find("#swarm-status").is_none());
    actions.borrow_mut().clear();
    app.click("#side-back");
    app.frames(12);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "tab" && e["arg"]["id"] == 42 && e["token"] == s["token"])
    );
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| matches!(e["op"].as_str(), Some("open" | "send" | "new")))
    );
}

#[test]
fn compact_model_names_leave_picker_ids_and_unknown_ids_intact() {
    let (Shell { mut app, actions }, mut s) = header::populated(1440.);
    assert!(
        app.find(r#"#composer-model >> ~"Opus 4.6""#).is_some(),
        "{}",
        app.tree()
    );
    app.click("#composer-model");
    app.frames(26);
    assert!(app.tree().contains("option \"Opus 4.6"), "{}", app.tree());
    let search = app
        .tree()
        .lines()
        .find(|l| l.contains("textbox") && l.contains("focused"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned();
    app.fill(&search, "claude-opus-4-6");
    app.frames(20);
    assert!(
        app.tree().contains("option \"Opus 4.6 claude-opus-4-6"),
        "{}",
        app.tree()
    );
    app.keys("Escape");
    app.frames(22);
    s["j"]["pending_model"] = json!("gpt-5.4");
    publish(&mut app, &s);
    assert!(app.texts().iter().any(|line| line == "Opus 4.6 → GPT-5.4"));
    s["j"]["pending_model"] = Json::Null;
    s["j"]["model"] = json!("custom/claude-opus-4-6");
    s["j"]["models"] = json!(["custom/claude-opus-4-6"]);
    s["j"]["provider"] = Json::Null;
    s["j"]["routes"] = json!([
        {"model":"custom/claude-opus-4-6","provider":"anthropic","available":true},
        {"model":"custom/claude-opus-4-6","provider":"openrouter","available":true}
    ]);
    publish(&mut app, &s);
    assert!(
        app.find(r#"#composer-model >> ~"custom/claude-opus-4-6""#)
            .is_some(),
        "{}",
        app.tree()
    );
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "send" || e["arg"]["kind"] == "set_model")
    );
}

#[test]
fn reply_turn_diff_is_unique_on_hover_and_waits_for_the_recorded_comparison() {
    let (Shell { mut app, actions }, mut s) = header::populated(1440.);
    let agents = app.bounds("#swarm-status");
    let diff = app.bounds("#reply-turn-diff");
    assert!(agents.x + agents.width <= diff.x + 0.5 && (agents.y - diff.y).abs() < 1.);
    app.hover("#reply-turn-diff");
    app.frames(24);
    let tree = app.tree();
    let visible = |control: &str| {
        tree.lines()
            .filter(|row| row.contains(control) && !row.contains(" hidden"))
            .count()
    };
    assert_eq!(visible("button \"Turn diff\""), 1, "{tree}");
    assert_eq!(visible("#swarm-status "), 1);
    assert_eq!(visible("button \"Copy message\""), 1, "{tree}");
    capture(&mut app, "turn-hover", 1440, HEIGHT as u32);
    app.click("#reply-turn-diff");
    app.frames(10);
    assert!(app.find("#astra-workspace").is_none());
    let workspace = &mut s["workspace"];
    workspace["historical"] = json!(true);
    workspace["comparison_revision"] = json!(1);
    workspace["basis"] = json!("Turn diff · 1 recorded file change");
    workspace["diff"] = json!(
        "--- ui/screens/chat/composer.luau\n+++ ui/screens/chat/composer.luau\n@@ -1 +1 @@\n-old\n+new\n"
    );
    publish(&mut app, &s);
    // The workspace can fall past the line budget of the full-window tree.
    assert!(
        app.shown(r#"#astra-workspace >> "Turn diff · 1 recorded file change""#),
        "missing recorded comparison in the Git panel: {:?}",
        app.texts()
    );
    assert_eq!(
        app.host.shared("astra.panel", Value::Nil).get().to_json(),
        r#""Git""#
    );
    assert_eq!(
        actions
            .borrow()
            .iter()
            .filter(|e| e["op"] == "workspace")
            .count(),
        1
    );
    assert!(actions.borrow().iter().any(|e| e["token"] == s["token"]
        && e["arg"]["action"] == "turn_diff"
        && e["arg"]["value"] == "header-edit"
        && e["arg"]["root"] == s["workspace"]["cwd"]));
    capture(&mut app, "turn-open", 1440, HEIGHT as u32);
}

#[test]
fn reply_turn_diff_stays_with_its_source_when_the_chat_changes() {
    let (Shell { mut app, actions }, mut s) = header::populated(832.);
    app.click("#reply-turn-diff");
    app.frames(8);
    let previous = s["j"]["rows"].as_array().unwrap().len();
    s["j"]["rows"].as_array_mut().unwrap().extend([
        json!({"id":"next","role":"user","text":"Use the same project"}),
        json!({"id":"answer","role":"assistant","text":"No edits needed."}),
    ]);
    s["workspace"]["historical"] = json!(true);
    s["workspace"]["comparison_revision"] = json!(1);
    publish(&mut app, &s);
    assert!(app.find("#reply-turn-diff").is_none());
    assert!(app.find("#astra-workspace").is_none());
    assert!(app.find("#swarm-status").is_some());
    assert_eq!(
        actions
            .borrow()
            .iter()
            .filter(|e| e["op"] == "workspace")
            .count(),
        1
    );
    s["j"]["rows"].as_array_mut().unwrap().truncate(previous);
    s["workspace"]["session"] = json!("not-the-current-chat");
    publish(&mut app, &s);
    assert!(app.find("#reply-turn-diff").is_none());
    s["workspace"]["session"] = s["j"]["session_id"].clone();
    let edit = s["j"]["rows"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["id"] == "header-edit")
        .unwrap();
    edit["id"] = json!("no-recorded-patch");
    publish(&mut app, &s);
    assert!(app.find("#reply-turn-diff").is_none());
}
