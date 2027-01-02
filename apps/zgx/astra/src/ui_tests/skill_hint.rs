use super::skills::{apply, fixture};
use super::*;

fn suggestion() -> serde_json::Value {
    json!({
        "id": "s1",
        "skill": "principle-prove-it-works",
        "reason": "Check the export against the original before delivery.",
        "is_mode": false
    })
}

#[test]
fn skill_hint_offers_one_click_actions_without_an_alert_or_draft_edit() {
    for (width, button, action) in [
        (1320, "queue", "accept"),
        (664, "dismiss", "dismiss"),
        (760, "mute", "mute"),
    ] {
        let (mut app, mut state, events) = fixture(width as f32);
        prepare_text(&mut app, width, 840);
        state["draft"]["text"] = json!("Keep this draft");
        state["j"]["skills"] = json!([{"name":"principle-prove-it-works","source":"user","package":"Poteto","description":"Verify that the exported file matches the original."}]);
        state["j"]["skill_context"]["advice"]["suggestion"] = suggestion();
        apply(&mut app, &state);
        app.frames(30);
        let tree = app.tree();
        assert!(!tree.contains("Alerts") && !tree.contains("Jcode recommends"));
        assert!(
            tree.contains("Poteto") && !tree.contains("Queue once"),
            "{tree}"
        );
        let hint = app.bounds("#skill-hint");
        assert!(hint.height <= 28.);
        let mute = app.bounds("#skill-hint-mute");
        if width == 1320 {
            assert!(app.bounds("#skill-hint-reason").width > 100.);
        }
        let details = app.bounds("#skill-hint-details");
        let queue = app.bounds("#skill-hint-queue");
        let dismiss = app.bounds("#skill-hint-dismiss");
        assert!(hint.height <= 36. && hint.height > 0.);
        assert!(details.x + details.width <= queue.x && queue.x + queue.width <= dismiss.x);
        assert!(dismiss.x + dismiss.width <= mute.x && mute.x + mute.width <= hint.x + hint.width);
        assert!(hint.width >= 0.9 * app.bounds("#draft").width);
        assert!(queue.width >= 20. && mute.width >= 20.);
        capture(&mut app, &format!("skill-hint-{width}"), width, 840);
        app.click(&format!("#skill-hint-{button}"));
        app.frames(5);
        let log = events.borrow();
        assert_eq!(
            log.iter()
                .filter(|e| e["arg"]["kind"] == "suggestion"
                    && e["arg"]["id"] == "s1"
                    && e["arg"]["action"] == action)
                .count(),
            1
        );
        assert!(log.iter().all(|e| e["op"] != "send"));
        drop(log);
        state["j"]["skill_context"]["advice"]["suggestion"] = json!(null);
        apply(&mut app, &state);
        assert!(app.find("#skill-hint").is_none());
        assert!(app.tree().contains("Keep this draft"));
    }
}

#[test]
fn skill_hint_steps_aside_for_details_and_real_alerts() {
    let (mut app, mut state, _) = fixture(1320.);
    state["j"]["skill_context"]["advice"]["suggestion"] = suggestion();
    for (key, value) in [
        ("error", json!("Connection failed")),
        ("read_only", json!(true)),
        ("online", json!(false)),
    ] {
        let original = state["j"][key].take();
        state["j"][key] = value;
        apply(&mut app, &state);
        assert!(app.find("#skill-hint").is_none());
        if key == "error" {
            assert!(app.tree().contains("Alerts"));
        }
        state["j"][key] = original;
    }
    state["j"]["skill_context"]["advice"]["muted"] = json!(true);
    apply(&mut app, &state);
    assert!(app.find("#skill-hint").is_none());
    state["j"]["skill_context"]["advice"]["muted"] = json!(false);
    apply(&mut app, &state);
    app.click("#skill-hint-details");
    app.frames(15);
    assert!(app.find("#skill-hint").is_none());
    assert!(app.find("#skill-accept").is_some());
    assert!(app.host.run_command("mode"));
    app.frames(18);
    assert!(app.find("#skill-hint").is_none());
    assert!(app.find("#skill-accept").is_none());
    assert!(app.host.run_command("dismiss"));
    app.frames(24);
    assert!(app.shown("#skill-hint"));
}

#[test]
fn skill_hint_pending_pin_can_be_canceled_without_hiding_real_errors() {
    let (mut app, mut state, events) = fixture(1320.);
    state["j"]["skill_context"]["pending"] = json!([{"name":"review","enabled":true}]);
    state["j"]["skill_context"]["advice"]["suggestion"] = suggestion();
    apply(&mut app, &state);
    assert!(!app.tree().contains("Alerts"));
    assert!(app.find("#skill-hint-queue").is_none());
    app.click("#skill-hint-dismiss");
    app.frames(5);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "cancel_pin" && e["arg"]["name"] == "review")
    );
    state["j"]["error"] = json!("Connection failed");
    apply(&mut app, &state);
    assert!(app.tree().contains("Alerts"));
    assert!(app.find("#skill-hint").is_none());
}

#[test]
fn skill_hint_does_not_move_an_accept_click_to_a_new_tab() {
    use zgx::input::{InputEvent, PointerButton};
    let (mut app, mut state, events) = fixture(664.);
    prepare_text(&mut app, 664, 840);
    state["j"]["skill_context"]["advice"]["suggestion"] = suggestion();
    state["j"]["skill_context"]["advice"]["suggestion"]["skill"] = json!("release-".repeat(16));
    apply(&mut app, &state);
    app.frames(40);
    let queue = app.bounds("#skill-hint-queue");
    let close = app.bounds("#skill-hint-dismiss");
    let row = app.bounds("#skill-hint");
    capture(&mut app, "skill-hint-overflow", 664, 840);
    assert!(app.bounds("#skill-hint-details").width > 90.);
    assert!(queue.width >= 20. && queue.x + queue.width <= close.x);
    assert!(
        close.x + close.width <= row.x + row.width,
        "{row:?} / {close:?}"
    );
    let (x, y) = zgx_script::driver::middle(queue);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.frames(2);
    state["token"] = json!("skill-b");
    state["j"]["session_id"] = json!("session-two");
    state["j"]["catalog"] = json!([{"id":"session-two","title":"Plan","status":"idle"}]);
    apply(&mut app, &state);
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    app.frames(18);
    assert!(
        events
            .borrow()
            .iter()
            .all(|e| e["arg"]["kind"] != "suggestion")
    );
    app.click("#skill-hint-dismiss");
    app.frames(4);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["arg"]["action"] == "dismiss")
    );
}
