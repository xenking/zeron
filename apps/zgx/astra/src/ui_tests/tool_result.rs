use super::*;

#[test]
fn compact_file_rows_use_only_safe_arguments_and_complete_receipts() {
    let Shell { mut app, actions } = shell(1320.);
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    let patch = "Saved\n\nFile diff:\n```diff\n--- a/app.rs\n+++ b/app.rs\n@@ -1,2 +1,3 @@\n kept\n-old\n+new\n+more\n@@ -11 +12 @@\n-last\n+done\n```";
    let input = json!({"file_path":"/private/FIXTURE_OWNER/app.rs","old_string":"HIDDEN_INPUT","intent":"PRIVATE_GOAL"});
    state["j"]["running"] = json!(true);
    state["j"]["rows"] = json!([
        {"id":"request","role":"user","text":"Check the project"},
        {"id":"file","role":"tool","detail":{"tool":{"id":"saved","name":"read","input":{"file_path":"src/config.rs"}}}},
        {"id":"edit","role":"tool","text":patch,"detail":{"name":"edit","complete":true,"input":input.to_string()}},
        {"id":"check","role":"tool","text":"PRIVATE_OUTPUT","detail":{"name":"exec","complete":true,"failed":true,
            "error":"PRIVATE_ERROR","input":{"command":"PRIVATE_COMMAND","intent":"PRIVATE_GOAL","path":"sensitive-value"}}},
        {"id":"reply","role":"assistant","text":"Done"}
    ]);
    let publish = |app: &mut TestApp, state: &Json| {
        signal.set(Value::from_json(&state.to_string()).unwrap());
        app.frames(30);
        assert_eq!(app.error(), None);
    };
    publish(&mut app, &state);
    let tree = app.tree();
    for text in [
        "Read config.rs",
        "Edited app.rs",
        "exec · failed",
        "+3",
        "−2",
    ] {
        assert!(tree.contains(text), "missing {text}");
    }
    for text in [
        "PRIVATE_",
        "FIXTURE_OWNER",
        "HIDDEN_INPUT",
        "sensitive-value",
        "+more",
    ] {
        assert!(!tree.contains(text), "revealed {text}");
    }
    capture(&mut app, "compact-tools", 1320, HEIGHT as u32);
    let file = app.bounds("#tool-result-file");
    let edit = app.bounds("#tool-result-edit");
    let check = app.bounds("#tool-result-check");
    for (above, below) in [(file, edit), (edit, check)] {
        assert!(above.height >= 24. && below.height >= 24.);
        let gap = below.y - above.y - above.height;
        assert!((0.0..=6.0).contains(&gap), "Unexpected tool gap: {gap}");
    }
    app.click("#tool-result-check");
    app.frames(20);
    assert!(app.tree().contains("PRIVATE_OUTPUT"));
    app.click("#tool-arguments-check");
    app.frames(12);
    assert_eq!(app.error(), None);
    assert!(app.tree().contains("PRIVATE_COMMAND"));
    app.click("#tool-result-check");
    app.frames(20);
    assert!(!app.tree().contains("PRIVATE_"));
    for (body, failed, file) in [
        (patch.replace("+1,3", "+1,8"), false, "app.rs"),
        (patch.to_owned(), true, "app.rs"),
        (patch.to_owned(), false, "other.rs"),
        (patch.replace("```diff", "diff"), false, "app.rs"),
    ] {
        state["j"]["rows"][2]["text"] = json!(body);
        state["j"]["rows"][2]["detail"] =
            json!({"name":"edit","complete":true,"failed":failed,"input":{"path":file}});
        publish(&mut app, &state);
        assert!(!app.tree().contains("−2"));
    }
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "send" || e["op"] == "open")
    );
}

#[test]
fn inline_html_replay_keeps_one_native_report_and_only_pins_on_a_click() {
    use jcode_sdk::api::inline_html::{NAME, RECEIPT};
    use zgx_script::driver::click_at;
    let (Shell { mut app, actions }, mut state) = header::populated(1350.);
    let signal = app.host.shared("astra", Value::Nil);
    let publish = |app: &mut TestApp, state: &Json| {
        signal.set(Value::from_json(&state.to_string()).unwrap());
        app.frames(36);
        assert_eq!(app.error(), None);
    };
    let saved = crate::harness::Row::replay_for_test(json!({
        "role":"tool", "id":"saved", "content":RECEIPT,
        "tool":{"name":NAME,"id":"report","input":{"title":"Release checks",
            "html":"<h2>Build summary</h2><p>All checks passed.</p><table><tr><th>Suite</th><th>Time</th></tr><tr><td>Desktop</td><td>3.8 s</td></tr></table><script>alert('Hidden')</script>" }}
    }));
    state["tabs"][0]["session"] = json!("s");
    state["j"]["catalog"][0]["id"] = json!("s");
    state["j"]["session_id"] = json!("s");
    state["workspace"]["session"] = json!("s");
    state["draft"]["text"] = json!("Keep my draft");
    state["j"]["rows"] =
        json!([{"id":"question","role":"user","text":"How did the release checks go?"}]);
    publish(&mut app, &state);
    app.click("#draft");
    app.frames(8);
    let focus = app.ui.focused_editor().unwrap().node;
    let mut live = json!(saved);
    live["id"] = json!("tool:report");
    live["detail"] = json!({"name":NAME,"complete":true});
    state["j"]["rows"].as_array_mut().unwrap().push(live);
    publish(&mut app, &state);
    let body = format!(
        "#surface-body-{}",
        state["j"]["rows"][1]["html_report"]["id"].as_str().unwrap()
    );
    let mounted = app.find(&body).unwrap();
    let text = app.texts().join("\n");
    for label in [
        "Release checks",
        "Build summary",
        "Static HTML",
        "Suite",
        "3.8 s",
    ] {
        assert!(text.contains(label), "Missing {label}");
    }
    assert!(!text.contains(RECEIPT) && !text.contains("Hidden"));
    assert!(app.find("#pinned-surface").is_none());
    assert_eq!(app.ui.focused_editor().unwrap().node, focus);
    state["j"]["rows"][1] = json!(saved);
    publish(&mut app, &state);
    assert_eq!(app.find(&body), Some(mounted));
    assert_eq!(app.ui.focused_editor().unwrap().node, focus);
    capture(&mut app, "inline-html", 1350, HEIGHT as u32);

    let pin = app.bounds(r#"role:button "Pin report""#);
    click_at(&mut app.ui, pin);
    app.frames(48);
    let side = app.bounds("#pinned-surface");
    let draft = app.bounds("#draft");
    assert!(side.y + side.height <= draft.y && side.x >= 0. && side.x + side.width <= 1350.);
    let pinned = app.find(&body).unwrap();
    state["j"]["rows"][1]["id"] = json!("history-again");
    publish(&mut app, &state);
    assert_eq!(app.find(&body), Some(pinned));
    assert_eq!(app.text("#draft"), "Keep my draft");
    capture(&mut app, "inline-html-pinned", 1350, HEIGHT as u32);
    state["token"] = json!("other");
    state["j"]["session_id"] = json!("restore");
    publish(&mut app, &state);
    assert!(app.find("#pinned-surface").is_none() && app.find(&body).is_none());
    assert!(!app.texts().join("\n").contains("Build summary"));
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|op| op["arg"]["kind"] == "surface" || op["op"] == "send" || op["op"] == "open")
    );
}
