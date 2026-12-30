use super::*;

#[test]
fn long_dictation_toggles_and_tab_return_keep_the_chat_anchor_and_draft() {
    let Shell { mut app, actions } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let mut other = state.clone();
    other["token"] = json!("other");
    other["bookmark_key"] = json!("fixture:pending");
    other["j"]["session_id"] = json!("pending");
    other["draft"]["text"] = json!("Other draft");
    state["bookmark_key"] = json!("fixture:current");
    let text = "Keep this paragraph visible. ".repeat(160) + "Last recorded word.";
    let before = "Keep this draft";
    let expected = format!("{before} {text}");
    state["j"]["capabilities"]
        .as_array_mut()
        .unwrap()
        .push(json!("transcribe_v1"));
    state["j"]["rows"] = Json::Array((0..30).flat_map(|i| [
        json!({"id":format!("u{i}"),"role":"user","text":format!("Question {i}")}),
        json!({"id":format!("a{i}"),"role":"assistant","text":format!("Stable answer {i}")}),
    ]).collect());
    publish(&mut app, &state);
    app.click("#draft");
    app.ui
        .focused_editor()
        .unwrap()
        .set_selection(before.len(), before.len());
    app.scroll("#transcript", -1100.);
    app.frames(40);
    assert!(app.find("#pinned-dictation").is_none());
    let row = r#"~"Stable answer 21""#;
    let y = app.bounds(row).y;
    let keep = |app: &mut TestApp, draft: &str| {
        app.frames(40);
        let now = app.bounds(row).y;
        assert!((now - y).abs() < 3., "Answer moved from {y} to {now}");
        assert_eq!(app.text("#draft"), draft);
        assert!(app.find("#voice-preview").is_none());
    };
    state["j"]["transcribing"] = json!(true);
    publish(&mut app, &state);
    keep(&mut app, before);
    state["j"]["transcribing"] = json!(false);
    state["j"]["transcript"] = json!(text);
    state["j"]["transcript_id"] = json!(3);
    publish(&mut app, &state);
    keep(&mut app, &expected);
    state["draft"]["text"] = json!(expected);
    state["j"]["transcript"] = Json::Null;
    publish(&mut app, &state);
    keep(&mut app, &expected);
    publish(&mut app, &other);
    assert_eq!(app.text("#draft"), "Other draft");
    publish(&mut app, &state);
    keep(&mut app, &expected);
    assert!(!actions.borrow().iter().any(|e| e["op"] == "send"));
    assert_eq!(app.error(), None);
}

#[test]
fn queue_expands_both_pastes_at_edited_positions_without_sending() {
    let Shell { mut app, actions } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let first = "first\n".repeat(11);
    let second = "second\n".repeat(11);
    state["j"]["queue"] = json!([{"id":"queued","text":"edited [#paste 9] between [#paste 4] end",
        "mode":"queue","attachments":2,"editing":true,
        "pastes":[{"anchor":4,"text":first},{"anchor":9,"text":second}]}]);
    publish(&mut app, &state);
    assert!(app.host.run_command("queue"));
    app.frames(24);
    for anchor in [4, 9] {
        app.click(&format!(r#"role:button "Preview paste #{anchor}""#));
        app.frames(16);
        app.click(r#"role:button "Expand into text""#);
        app.frames(16);
    }
    app.click(r#"role:button "Save""#);
    app.frames(8);
    let actions = actions.borrow();
    let edits = actions
        .iter()
        .filter(|e| e["arg"]["kind"] == "edit")
        .collect::<Vec<_>>();
    assert_eq!(edits.len(), 1, "{actions:?}");
    assert_eq!(edits[0]["arg"]["id"], "queued");
    assert_eq!(
        edits[0]["arg"]["text"],
        format!("edited {second} between {first} end")
    );
    assert!(
        !actions
            .iter()
            .any(|e| e["op"] == "send" || e["arg"]["kind"] == "interrupt")
    );
    assert_eq!(app.text("#draft"), "Keep this draft");
    assert_eq!(app.error(), None);
}

#[test]
fn send_gesture_preserves_the_edited_anchor_order_of_restored_pastes() {
    let Shell { mut app, actions } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let first = json!({"anchor":4,"text":"first\\n".repeat(11)});
    let second = json!({"anchor":9,"text":"second\\n".repeat(11)});
    state["token"] = json!("restored");
    state["draft"]["text"] = json!("before [#paste 4] between [#paste 9] end");
    state["draft"]["pastes"] = json!([first, second]);
    publish(&mut app, &state);
    let text = "edited [#paste 9] between [#paste 4] end";
    app.fill("#draft", text);
    app.click("#send");
    app.frames(16);
    let actions = actions.borrow();
    let send = actions.iter().position(|e| e["op"] == "send").unwrap();
    let draft = actions[..send]
        .iter()
        .rev()
        .find(|e| e["op"] == "draft")
        .unwrap();
    assert_eq!(draft["arg"]["text"], text);
    assert_eq!(draft["arg"]["pastes"], json!([second, first]));
    assert_eq!(actions[send]["arg"]["text"], text);
    assert_eq!(actions.iter().filter(|e| e["op"] == "send").count(), 1);
    assert_eq!(app.error(), None);
}
