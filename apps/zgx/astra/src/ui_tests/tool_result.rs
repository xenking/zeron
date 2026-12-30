use super::*;

#[test]
fn compact_file_rows_use_only_safe_arguments_and_complete_receipts() {
    let Shell { mut app, actions } = shell(1320.);
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    let patch = "Saved\n\nFile diff:\n```diff\n--- a/app.rs\n+++ b/app.rs\n@@ -1,2 +1,3 @@\n kept\n-old\n+new\n+more\n@@ -11 +12 @@\n-last\n+done\n```";
    let input = json!({"file_path":"/private/FIXTURE_OWNER/app.rs","old_string":"HIDDEN_INPUT","intent":"PRIVATE_GOAL"});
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
    for text in ["read config.rs", "edit app.rs", "exec · failed", "+3", "−2"] {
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
    app.click(r#"role:button "Show arguments""#);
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
