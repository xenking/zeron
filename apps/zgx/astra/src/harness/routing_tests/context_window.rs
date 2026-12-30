//! Native context meter and per-session policy edits.
use super::*;
use crate::harness::decisions::tests::native::{publish, window};
use crate::ui_tests::capture;
use zgx::input::{InputEvent, PointerButton};
use zgx_script::driver::middle;

fn sample(state: &mut Value) {
    let j = &mut state["j"];
    j["capabilities"] = json!(["session_context_breakdown", "session_shake_tools"]);
    j["model"] = json!("GPT-6.3 Astra");
    j["running"] = json!(false);
    j["prompt_tokens"] = json!(76000);
    j["budget"] = json!(180000);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let session = |id, expires| {
        Session::from(
            serde_json::from_value::<sdk::SessionInfo>(json!({
                "session_id":id, "status":"idle", "updated_at_ms":now,
                "context":{"model":"GPT-6.3 Astra","cache_expires_at_ms":expires}
            }))
            .unwrap(),
        )
    };
    j["catalog"] = json!([
        session("other", now + 500_000),
        session("root", now + 90_000)
    ]);
    j["rows"][0]["timestamp_ms"] = json!(now - 1000);
    j["details"] = json!({
        "session_id":"root", "model":"GPT-6.3 Astra", "total_tokens":76000, "limit_tokens":180000,
        "meter":{"state":"live","occupied_tokens":76000,"model_window_tokens":200000,
           "effective_budget_tokens":180000,"compaction_threshold_tokens":160000,"compaction_mode":"reactive"},
        "categories":[{"kind":"system_prompt","tokens":5100},{"kind":"builtin_tools","tokens":3800},
            {"kind":"skills_modes","tokens":2600},{"kind":"dynamic_tools","tokens":1800},
            {"kind":"agents","tokens":700},{"kind":"conversation","tokens":62000}],
        "conversation":{"parts":[{"kind":"tool_results","tokens":12000,
            "tools":[{"name":"search","tokens":6400},{"name":"read","tokens":5600}]},
            {"kind":"user_messages","tokens":50000}]}
    });
    state["draft"]["text"] = json!("Leave my draft alone");
}

#[test]
fn context_window_opens_compact_over_the_model_window_and_expands_on_request() {
    window(|app, state, trace| {
        sample(state);
        publish(app, state);
        app.click("#composer-context");
        app.frames(26);
        assert!(app.find("#context-row-conversation").is_none());
        assert!(app.find("#context-shake").is_some());
        assert!(app.find("#context-compact").is_some());
        assert!(app.texts().join(" ").contains("Warm · ~2m"));
        let rail = app.bounds("#context-meter");
        let marker = app.bounds("#context-threshold");
        assert!((middle(marker).0 - rail.x - rail.width * 0.8).abs() < 2.);
        assert!(app.texts().join(" ").contains("76k / 200k · 38%"));
        assert!(app.bounds("#context-window").width <= 322.);
        capture(app, "context-window-compact", 1320, 846);
        app.click("#context-breakdown");
        app.frames(12);
        app.click("#context-open-conversation");
        app.frames(12);
        app.click("#context-open-tool_results");
        app.frames(12);
        assert!(app.find("#context-row-tool-1").is_some());
        capture(app, "context-window-tools", 1320, 846);
        app.click("#context-breakdown");
        app.frames(12);
        assert!(app.find("#context-row-tool-1").is_none());
        assert_eq!(app.text("#draft"), "Leave my draft alone");
        assert!(!trace.borrow().iter().any(|e| e["op"] == "send"
            || matches!(
                e["arg"]["kind"].as_str(),
                Some("compact" | "shake" | "threshold")
            )));
    });
}

fn writes(trace: &[Value]) -> Vec<u64> {
    trace
        .iter()
        .filter(|e| e["arg"]["kind"] == "threshold")
        .map(|e| e["arg"]["tokens"].as_u64().unwrap())
        .collect()
}

#[test]
fn context_window_releases_once_and_keeps_the_confirmed_value_and_categories() {
    window(|app, state, trace| {
        sample(state);
        publish(app, state);
        app.click("#composer-context");
        app.frames(24);
        let (x, y) = middle(app.bounds("#context-threshold"));
        let target = middle(app.bounds("#context-meter")).0;
        let button = PointerButton::Primary;
        app.ui.dispatch(InputEvent::PointerDown { x, y, button });
        for at in [(x + target) / 2., target] {
            app.ui.dispatch(InputEvent::PointerMove { x: at, y });
            app.frames(3);
            assert!(writes(&trace.borrow()).is_empty());
        }
        assert!(app.texts().join(" ").contains("100k"));
        app.ui.dispatch(InputEvent::PointerUp {
            x: target,
            y,
            button,
        });
        app.frames(4);
        assert_eq!(writes(&trace.borrow()), [100000]);
        state["j"]["details"] = json!({"effective_threshold":101333});
        publish(app, state);
        assert!(app.find("#context-bar-conversation").is_some());
        app.click("#context-edit");
        app.frames(6);
        assert_eq!(app.text("#context-tokens"), "101333");
        for bad in ["0", "180001", "1.25"] {
            app.fill("#context-tokens", bad);
            app.keys("Enter");
            app.frames(5);
            assert_eq!(writes(&trace.borrow()), [100000]);
        }
        app.fill("#context-tokens", "148999");
        app.frames(8);
        capture(app, "context-window-exact", 1320, 846);
        app.keys("Enter");
        app.frames(4);
        assert_eq!(writes(&trace.borrow()), [100000, 148999]);
        assert!(!trace.borrow().iter().any(|e| e["op"] == "send"));
    });
}

#[test]
fn context_window_cancels_an_unfinished_drag_and_refuses_a_different_session() {
    window(|app, state, trace| {
        sample(state);
        publish(app, state);
        let button = PointerButton::Primary;
        for change_owner in [false, true] {
            if app.find("#context-meter").is_none() {
                app.click("#composer-context");
                app.frames(24);
            }
            let (x, y) = middle(app.bounds("#context-threshold"));
            app.ui.dispatch(InputEvent::PointerDown { x, y, button });
            app.ui.dispatch(InputEvent::PointerMove { x: x - 45., y });
            app.frames(4);
            if change_owner {
                state["token"] = json!("other-host");
                publish(app, state);
            } else {
                app.keys("Escape");
            }
            app.frames(24);
            app.ui.dispatch(InputEvent::PointerUp {
                x: x - 45.,
                y,
                button,
            });
            app.frames(5);
            assert!(writes(&trace.borrow()).is_empty());
        }
    });
}

#[test]
fn context_window_keyboard_stages_before_commit_and_escape_preserves_the_draft() {
    window(|app, state, trace| {
        sample(state);
        publish(app, state);
        app.click("#composer-context");
        app.frames(24);
        app.click("#context-threshold");
        app.keys("ArrowLeft");
        app.frames(6);
        assert!(writes(&trace.borrow()).is_empty());
        assert!(app.texts().join(" ").contains("158k"));
        app.keys("Enter");
        app.frames(6);
        assert_eq!(writes(&trace.borrow()), [158000]);
        app.click("#context-edit");
        app.frames(8);
        app.fill("#context-tokens", "44001");
        app.keys("Escape");
        app.frames(18);
        assert_eq!(writes(&trace.borrow()), [158000]);
        assert_eq!(app.text("#draft"), "Leave my draft alone");
        assert!(!trace.borrow().iter().any(|e| e["op"] == "send"));
    });
}

#[test]
fn context_window_uses_only_current_cache_and_supported_actions() {
    window(|app, state, trace| {
        sample(state);
        state["j"]["details"]["meter"]["compaction_mode"] = json!("provider_native");
        state["j"]["details"]["action_forecast"] =
            json!({"compact_status":"unsupported","shake_status":"no_eligible"});
        publish(app, state);
        app.click("#composer-context");
        app.frames(24);
        assert!(app.find("#context-edit").is_none());
        assert!(app.find("#context-threshold").is_some());
        app.click("#context-compact");
        app.click("#context-shake");
        app.frames(4);
        assert!(app.find("#context-cache").is_some());
        state["j"]["catalog"][1]["cache_expires_at_ms"] = json!(1);
        publish(app, state);
        assert!(app.texts().join(" ").contains("Cold cache"));
        state["j"]["catalog"][1]["cache_model"] = json!("other");
        publish(app, state);
        assert!(app.find("#context-cache").is_none());
        state["j"]["catalog"][1]["cache_model"] = json!("GPT-6.3 Astra");
        state["j"]["catalog"][1]["updated_at_ms"] = json!(1);
        publish(app, state);
        assert!(app.find("#context-cache").is_none());
        state["j"]["capabilities"] = json!([]);
        publish(app, state);
        assert!(app.find("#context-shake").is_none());
        assert!(!trace.borrow().iter().any(|e| matches!(
            e["arg"]["kind"].as_str(),
            Some("compact" | "shake" | "threshold")
        )));
    });
}

#[test]
fn context_window_uses_confirmed_threshold_during_cleanup_and_cancels_locally() {
    window(|app, state, trace| {
        sample(state);
        publish(app, state);
        assert!(
            app.tree().contains("Context window · 38%"),
            "{}",
            app.tree()
        );
        app.click("#composer-context");
        app.frames(24);
        app.click("#context-edit");
        app.frames(6);
        app.fill("#context-tokens", "150000");
        app.click("#context-apply");
        app.frames(8);
        assert_eq!(writes(&trace.borrow()), [150000]);
        state["j"]["details"] = json!({"effective_threshold":145000});
        publish(app, state);
        assert!(
            app.tree().contains("Context window · 38%"),
            "{}",
            app.tree()
        );
        app.click("#context-shake");
        state["j"]["details"] = json!({"kind":"preview","confirmation":"one-time",
            "cache_at_risk":true,"stats":{"estimated_tokens_saved":650}});
        publish(app, state);
        assert!(app.find("#context-edit").is_none());
        assert!(app.texts().join(" ").contains("145k"));
        app.click("#context-cancel");
        app.frames(12);
        assert!(app.find("#context-edit").is_some());
        assert!(app.find("#context-cancel").is_none());
        let events = trace.borrow();
        let shakes: Vec<_> = events
            .iter()
            .filter(|e| e["arg"]["kind"] == "shake")
            .collect();
        assert_eq!(shakes.len(), 1);
        assert!(shakes[0]["arg"]["confirmation"].is_null());
        assert_eq!(writes(&events), [150000]);
    });
}
