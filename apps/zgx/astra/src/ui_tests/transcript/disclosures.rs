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

#[test]
fn tool_receipts_and_source_are_separate_from_the_readable_stored_preview() {
    let Shell { mut app, actions } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let handle = format!("result:{}", "ab".repeat(32));
    let report = format!(
        "console:\nResult stored (7768 bytes): {handle}\n\
         35 lines, 5200 bytes omitted. read_result select={{\"kind\":\"lines\",\"offset\":12}}.\n\
         Build complete\n\nresult: undefined\n"
    );
    let footer = "\ncalls:\n  #1 read ok 12ms 45B\n  #2 bash ok 2690ms 35B\n\n[2 tool calls, 2.8s, stored: log]";
    let input = json!({"intent":"Check the build","code":"await prepareProject()"});
    state["j"]["host_id"] = json!("fixture");
    state["j"]["rows"] = json!([
        {"id":"prompt","role":"user","text":"Review the build."},
        {"id":"build","role":"tool","timestamp_ms":1760000002873_i64,
            "text":format!("{report}{footer}"),"result_ref":{"handle":handle,"bytes":7768},
            "detail":{"tool":{"name":"functions.exec","id":"one","input":input.to_string(),
                "duration_ms":2800,"report_body_bytes":report.len(),
                "codemode_calls":[
                    {"tool":"read","status":"success","duration_ms":12,"started_at_ms":1760000000080_i64,
                        "subject":{"key":"file_path","value":"src/config.rs"}},
                    {"tool":"bash","status":"success","duration_ms":2690,"started_at_ms":1760000000120_i64,
                        "subject":{"key":"command","value":"justrust check --workspace"}}
                ]}}},
        {"id":"summary","role":"assistant","text":"Checks passed."}
    ]);
    publish(&mut app, &state);
    app.click("#turn-work-summary");
    app.frames(24);
    assert!(app.texts().join("\n").contains("Check the build"));
    let duration = app.bounds("#tool-duration-build");
    let clock = app.bounds("#tool-clock-build");
    assert!(duration.x + duration.width <= clock.x);
    let icon = app.bounds("#tool-icon-build");
    let title = app.bounds("#tool-title-build");
    let chevron = app.bounds("#tool-chevron-build");
    assert!(title.x >= icon.x + icon.width && title.x - icon.x <= 28.);
    assert!((0.0..=10.0).contains(&(chevron.x - title.x - title.width)));
    assert!(chevron.x + chevron.width <= duration.x);
    app.click("#tool-title-build");
    app.frames(26);
    assert_eq!(app.error(), None);
    let tree = app.tree();
    for shown in [
        "config.rs",
        "justrust",
        "Open stored result",
        "Build complete",
        "Source",
        "Tool actions",
    ] {
        assert!(tree.contains(shown), "Missing {shown} in {tree}");
    }
    for hidden in [
        "--workspace",
        "prepareProject",
        "console:",
        &handle,
        "read_result select",
        "result: undefined",
        "stored: log",
        "Copy result",
        "Copy source",
        "Show arguments",
    ] {
        assert!(!tree.contains(hidden), "Unexpected {hidden}");
    }
    let first = app.bounds("#tool-icon-build-call-1");
    let second = app.bounds("#tool-result-build-call-2");
    let guide = app.bounds("#tool-guide-build");
    assert!(guide.width <= 2. && guide.x > icon.x && guide.x < first.x);
    assert!(first.x - icon.x >= 20. && first.y - icon.y <= 38.);
    assert!(guide.y <= first.y && guide.y + guide.height >= second.y + second.height - 1.);
    assert!((app.bounds("#tool-clock-build-call-2").x - clock.x).abs() <= 1.);
    assert_eq!(app.text("#tool-title-build-call-1"), "Read config.rs");
    assert_eq!(app.text("#tool-title-build-call-2"), "Ran justrust …");
    let output = app.bounds("#tool-text-build");
    assert!(second.y + second.height <= output.y);
    capture(&mut app, "tool-receipts", 1320, HEIGHT as u32);
    app.click("#tool-result-build-call-2");
    app.frames(12);
    assert!(app.tree().contains("justrust check --workspace"));
    app.click("#tool-arguments-build");
    app.frames(12);
    assert!(app.tree().contains("await prepareProject()"));
    assert_eq!(app.error(), None);
    app.click("#tool-chevron-build");
    app.frames(12);
    assert!(!app.tree().contains("prepareProject"));
    assert!(!actions.borrow().iter().any(|e| e["op"] == "send"));
}

#[test]
fn tool_live_lines_scroll_without_overlapping_the_next_row() {
    let Shell { mut app, .. } = shell(820.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let items = (1..=50)
        .map(|i| format!("  {i}\t# Example {i}\n"))
        .collect::<Vec<_>>();
    state["j"]["rows"] = json!([
        {"id":"prompt","role":"user","text":"What is in the file?"},
        {"id":"page","role":"tool","text":"","detail":{"name":"read_result","complete":false,
            "input":"{\"select\":"}},
        {"id":"reply","role":"assistant","text":"Summary below the page"}
    ]);
    publish(&mut app, &state);
    app.click("#tool-result-page");
    app.frames(16);
    let page = &mut state["j"]["rows"][1];
    page["text"] = json!(json!({"items":items,"next_offset":50}).to_string());
    page["detail"] = json!({"name":"read_result","complete":true,"observed_ms":120,
        "input":json!({"select":{"kind":"lines","offset":0}}).to_string()});
    publish(&mut app, &state);
    let tree = app.tree();
    assert!(tree.contains("Lines from 1") && tree.contains("~120 ms"));
    assert!(!tree.contains("next_offset") && !tree.contains("\\t#"));
    let text = app.text("#tool-text-page");
    assert!(text.contains("# Example 1\n") && text.contains("# Example 50"));
    let body = app.bounds("#tool-output-page");
    let next = app.bounds(r#"~"Summary below the page""#);
    assert!(body.height > 100. && body.height <= 281., "{body:?}");
    assert!(body.y + body.height <= next.y, "{body:?} {next:?}");
    let before = app.bounds("#tool-text-page");
    assert!(before.height > body.height);
    capture(&mut app, "tool-lines", 820, HEIGHT as u32);
    app.scroll("#tool-output-page", 185.);
    app.frames(24);
    assert!(app.bounds("#tool-text-page").y < before.y - 50.);
    assert_eq!(app.error(), None);
}

#[test]
fn tool_legacy_footer_preserves_literal_report_content_and_raw_access() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let literal = "result:\nExample 🦀\n[1 tool call, 0.3s]\n";
    let footer = "\ncalls:\n  #1 read ok 100ms 20B\n\n[1 tool call, 0.1s]";
    state["j"]["rows"] = json!([
        {"id":"prompt","role":"user","text":"Read this example."},
        {"id":"legacy","role":"tool","text":format!("{literal}{footer}"),
            "detail":{"tool":{"name":"codemode","id":"one",
                "input":{"code":"await tools.read(privatePath); await tools.bash(privateCommand)"}}}}
    ]);
    publish(&mut app, &state);
    assert!(app.texts().join("\n").contains("read + bash"));
    assert!(!app.tree().contains("privateCommand"));
    app.click("#tool-result-legacy");
    app.frames(20);
    assert_eq!(
        app.text("#tool-text-legacy"),
        "Example 🦀\n[1 tool call, 0.3s]"
    );
    assert!(app.find("#tool-result-legacy-call-1").is_some());
    assert!(app.find("#tool-chevron-legacy-call-1").is_none());
    app.click("#tool-actions-legacy");
    app.frames(16);
    app.click(r#"role:button "Raw output""#);
    app.frames(16);
    assert_eq!(app.text("#tool-text-legacy"), format!("{literal}{footer}"));
    assert_eq!(app.error(), None);
}

#[test]
fn tool_batch_requests_are_replaced_by_their_recorded_calls() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let input = json!({"intent":"Adding failed command recovery", "tool_calls":[
        {"tool":"read","parameters":{"file_path":"src/recovery.rs"}},
        {"tool":"bash","parameters":{"command":"justrust test PRIVATE_ARGUMENT"}}
    ]});
    state["j"]["running"] = json!(true);
    state["j"]["rows"] = json!([
        {"id":"prompt","role":"user","text":"Check command recovery."},
        {"id":"batch","role":"tool","text":"","detail":{"name":"batch","complete":false,
            "exec_ms":1760000000120_i64,"input":input.to_string()}}
    ]);
    publish(&mut app, &state);
    app.click("#tool-icon-batch");
    app.frames(20);
    assert_eq!(
        app.text("#tool-title-batch"),
        "Adding failed command recovery"
    );
    assert_eq!(app.text("#tool-title-batch-call-2"), "Run justrust …");
    assert!(app.tree().contains("requested"));
    assert!(app.find("#tool-duration-batch-call-2").is_none());
    state["j"]["rows"][1]["detail"]["receipts"] = json!({"codemode_calls":[
        {"tool":"read","status":"success","duration_ms":30,"started_at_ms":1760000000120_i64,
            "subject":{"key":"file_path","value":"src/recovery.rs"}},
        {"tool":"bash","status":"success","duration_ms":1400,"started_at_ms":1760000000180_i64,
            "subject":{"key":"command","value":"justrust test PRIVATE_ARGUMENT"}}
    ]});
    state["j"]["rows"][1]["detail"]["complete"] = json!(true);
    state["j"]["rows"][1]["detail"]["observed_ms"] = json!(1450);
    publish(&mut app, &state);
    assert_eq!(app.text("#tool-title-batch-call-2"), "Ran justrust …");
    let text = app.texts().join("\n");
    assert_eq!(text.matches("Read recovery.rs").count(), 1);
    assert!(!text.contains("requested") && !text.contains("PRIVATE_ARGUMENT"));
    assert!(app.find("#tool-guide-batch").is_some());
    capture(&mut app, "tool-batch", 1320, HEIGHT as u32);
    app.click("#tool-chevron-batch");
    app.frames(20);
    assert!(app.find("#tool-guide-batch").is_none());
    assert_eq!(app.error(), None);
}
