use super::*;

#[test]
fn failover_is_one_disclosure_and_worker_limit_errors_survive_clean_chat() {
    let Shell { mut app, actions } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["bookmark_key"] = json!("fixture:routing");
    let reason = "limit: requests: coordinator denied the extension: check the worker allocation";
    let switch = format!("automatic failover for this turn only after: {reason}");
    let restore = "returning to the selected model for the next turn";
    let error = format!(
        "Automatic failover exhausted or excluded by provider.failover_excluded_models: {reason}"
    );
    state["j"]["rows"] = json!([
        {"id":"prompt","role":"user","text":"Summarize the results"},
        {"id":"provider","role":"setting_change","text":format!("Provider: A → B (sample-account) ({switch})")},
        {"id":"model","role":"setting_change","text":format!("Model: primary → fallback-v1 ({switch})")},
        {"id":"return","role":"setting_change","text":format!("Provider: B (sample-account) → A ({restore})")},
        {"id":"reset","role":"setting_change","text":format!("Model: fallback-v1 → primary ({restore})")},
        {"id":"failed","role":"error","text":error}
    ]);
    publish(&mut app, &state);
    let tree = app.tree();
    for label in [
        "Automatic failover",
        "fallback-v1",
        "Worker request limit reached",
    ] {
        assert!(tree.contains(label), "missing {label}");
    }
    for detail in [
        "setting_change",
        "**error**",
        "sample-account",
        "coordinator denied",
        "failover_excluded_models",
    ] {
        assert!(!tree.contains(detail), "revealed {detail}");
    }
    for id in ["model", "return", "reset"] {
        assert!(app.find(&format!("#history-event-{id}")).is_none());
    }
    assert!(app.bounds("#history-event-provider").height <= 28.);
    capture(&mut app, "history-failover", 1320, HEIGHT as u32);

    app.click("#history-event-provider");
    app.frames(16);
    let details = app.texts().join("\n");
    assert!(details.contains("sample-account") && details.contains("fallback-v1 → primary"));
    app.click("#transcript-clean");
    app.frames(28);
    assert!(app.find("#history-event-provider").is_none());
    assert!(!app.tree().contains("sample-account"));
    app.click("#history-event-failed");
    app.frames(16);
    assert!(app.texts().join("\n").contains("failover_excluded_models"));

    // Same ID, new payload. Neither a recycled row nor a different chat should
    // expose the previous attachment's details.
    state["j"]["rows"][5]["text"] = json!("Rate limit reached\nFresh diagnostic");
    publish(&mut app, &state);
    assert!(app.texts().join("\n").contains("Fresh diagnostic"));
    assert!(!app.tree().contains("failover_excluded_models"));
    state["token"] = json!("second");
    state["bookmark_key"] = json!("fixture:second");
    publish(&mut app, &state);
    assert!(app.find("#history-event-provider").is_some());
    assert!(app.find("#history-detail-failed").is_none());
    assert!(app.find("#history-detail-provider").is_none());
    assert_eq!(app.text("#draft"), "Keep this draft");
    assert!(!actions.borrow().iter().any(|e| e["op"] == "send"));
}

#[test]
fn typed_notices_preserve_turn_boundaries_and_quoted_examples() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["bookmark_key"] = json!("fixture:notices");
    state["j"]["rows"] = json!([
        {"id":"u","role":"user","text":"Explain automatic failover after a timeout."},
        {"id":"first","role":"setting_change","text":"Model: a → b (automatic failover after: timeout)"},
        {"id":"a","role":"assistant","text":"The request timed out."},
        {"id":"second","role":"setting_change","text":"Model: b → a (returning to the selected model for the next turn)"},
        {"id":"m","role":"mode_notice","text":"Modes loaded: /review"},
        {"id":"w","role":"swarm_worker_notice","text":"Worker paused"},
        {"id":"i","role":"interruption_notice","text":"[User interrupted: 2 remaining tool(s) skipped]"}
    ]);
    publish(&mut app, &state);
    for id in ["first", "second", "m", "w", "i"] {
        assert!(app.find(&format!("#history-event-{id}")).is_some(), "{id}");
    }
    app.click("#transcript-clean");
    app.frames(28);
    let tree = app.tree();
    assert!(tree.contains("Explain automatic failover") && tree.contains("The request timed out."));
    assert!(tree.contains("Worker paused") && tree.contains("2 tools skipped"));
    for id in ["first", "second", "m"] {
        assert!(app.find(&format!("#history-event-{id}")).is_none());
    }
    assert_eq!(app.error(), None);
}

#[test]
fn narrow_history_wraps_long_errors_and_keeps_memory_as_a_label_only() {
    let Shell { mut app, .. } = shell(832.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["bookmark_key"] = json!("fixture:narrow");
    state["j"]["rows"] = json!([
        {"id":"limit","role":"error","text":"Rate limit reached. ".repeat(200)},
        {"id":"masked","role":"Memory read","text":"PRIVATE_BODY","detail":{"hidden":true,"entries":1}}
    ]);
    publish(&mut app, &state);
    assert!(app.tree().contains("Memory read") && !app.tree().contains("PRIVATE_BODY"));
    assert!(app.find("#history-event-masked").is_none());
    app.click("#history-event-limit");
    app.frames(24);
    let header = app.bounds("#history-event-limit");
    let detail = app.bounds("#history-detail-limit");
    assert!(detail.height > header.height && detail.height <= 211.);
    assert!(detail.width <= header.width + 1.);
    assert!(detail.y >= header.y + header.height - 1.);
    app.scroll("#history-detail-limit", -160.);
    app.frames(24);
    let label = app.bounds("#history-label-masked");
    assert!(label.y >= detail.y + detail.height - 1.);
    assert!(app.find("#history-detail-masked").is_none());
    assert_eq!(app.error(), None);
}
