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
    app.click(r##"#delivery-strip >> role:button "Edit""##);
    app.frames(12);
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
    // The editor owns the composer until the server acknowledges replacement.
    assert!(app.find("#draft").is_none());
    state["j"]["queue"][0] = json!({"id":"queued", "text":edits[0]["arg"]["text"], "mode":"queue", "attachments":0, "editing":false});
    drop(actions);
    publish(&mut app, &state);
    assert!(app.find("#delivery-edit").is_none());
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
    assert!(app.find("#turn-work-summary").is_none());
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
        "Tool actions",
        "Copy original",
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
    assert_eq!(
        highlighted(&mut app, "#tool-input-build-call-2"),
        "justrust check --workspace"
    );
    app.click("#tool-arguments-build");
    app.frames(12);
    assert_eq!(
        highlighted(&mut app, "#tool-input-build"),
        "await prepareProject()"
    );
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
    assert!(app.find("#tool-actions-legacy").is_none());
    let at = zgx_script::driver::middle(app.bounds("#tool-output-legacy"));
    zgx_script::driver::right_click_at(&mut app.ui, at);
    app.frames(16);
    assert!(!app.tree().contains("Raw output"));
    app.click(r#"role:menuitem "Copy tool output""#);
    app.frames(16);
    assert_eq!(
        app.desktop.as_ref().unwrap().clipboard(),
        format!("{literal}{footer}")
    );
    assert!(!app.text("#tool-text-legacy").contains("calls:"));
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

#[test]
fn tool_batch_replay_pairs_input_and_output_by_dispatch_order() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let raw = "--- [1] bash ---\nmain\n\n--- [2] bash ---\nAll checks passed.\n\nCompleted: 2 succeeded, 0 failed";
    let row = crate::harness::Row::replay_for_test(json!({
        "id":"build","role":"tool","content":raw,"tool":{
            "name":"batch","id":"parent","duration_ms":946,
            "input":{"intent":"Review the current build","tool_calls":[
                {"tool":"functions.bash","parameters":{"command":"git branch --show-current"}},
                {"tool":"bash","intent":"Check the workspace","command":"justrust check --workspace"}
            ]},
            "codemode_status":"success","codemode_calls":[
                {"tool":"bash","status":"success","duration_ms":9,"preview":"git"},
                {"tool":"bash","status":"success","duration_ms":920,"preview":"justrust"}
            ]}}
    ));
    state["j"]["rows"] = json!([{"id":"u","role":"user","text":"Which branch passed?"},row]);
    publish(&mut app, &state);
    app.click("#tool-result-build");
    app.frames(16);
    assert!(app.find("#tool-arguments-build").is_none());
    assert!(!app.tree().contains("All checks passed."));
    app.click("#tool-result-build-call-2");
    app.frames(20);
    assert_eq!(
        highlighted(&mut app, "#tool-input-build-call-2"),
        "justrust check --workspace"
    );
    assert_eq!(app.text("#tool-text-build-call-2"), "All checks passed.");
    assert!(app.find("#tool-text-build-call-1").is_none());
    assert!(app.find("#tool-input-build-call-1").is_none());
    assert!(app.find("#tool-text-build").is_none());
    assert!(!app.texts().join("\n").lines().any(|text| text == "main"));
    app.click("#tool-result-build-call-1");
    app.frames(20);
    assert_eq!(
        highlighted(&mut app, "#tool-input-build-call-1"),
        "git branch --show-current"
    );
    assert_eq!(app.text("#tool-text-build-call-1"), "main");
    let text = app.texts().join("\n");
    assert_eq!(text.matches("All checks passed.").count(), 1);
    for hidden in [
        "tool_calls",
        "--- [",
        "Completed:",
        "parameters",
        "Arguments",
    ] {
        assert!(!text.contains(hidden), "{hidden} in {text}");
    }
    capture(&mut app, "tool-batch-commands", 1320, HEIGHT as u32);
    // An embedded separator is indistinguishable from a real boundary. Leave
    // the aggregate accessible without assigning its contents to a child.
    state["j"]["rows"][1]["text"] = json!(raw.replace("main", "main\n\n--- [2] bash ---\nUnbound"));
    publish(&mut app, &state);
    assert!(app.find("#tool-text-build-call-1").is_none());
    assert!(app.find("#tool-text-build-call-2").is_none());
    assert!(app.tree().contains("Combined result"));
    assert!(app.text("#tool-text-build").contains("Unbound"));
    assert!(app.find("#tool-actions-build").is_none());
    let at = zgx_script::driver::middle(app.bounds("#tool-output-build"));
    zgx_script::driver::right_click_at(&mut app.ui, at);
    app.frames(15);
    app.click(r#"role:menuitem "Copy tool output""#);
    app.frames(12);
    assert!(
        app.desktop
            .as_ref()
            .unwrap()
            .clipboard()
            .contains("Unbound")
    );
    assert_eq!(
        app.text("#tool-text-build"),
        state["j"]["rows"][1]["text"].as_str().unwrap()
    );
    assert_eq!(app.error(), None);
}

#[test]
fn tool_batch_images_use_only_the_bound_gallery_once() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let mut raw = String::new();
    let mut images = Vec::new();
    let mut calls = Vec::new();
    let mut receipts = Vec::new();
    for (i, (name, rgb)) in [
        ("Before.png", [66, 117, 205, 255]),
        ("During.png", [65, 150, 120, 255]),
        ("After.png", [217, 145, 80, 255]),
    ]
    .into_iter()
    .enumerate()
    {
        let ordinal = i + 1;
        let key = format!("fixture{ordinal}");
        let image = zgx::image::ImageData::new(3, 2, rgb.repeat(6)).unwrap();
        app.host.image(&key, Some(std::sync::Arc::new(image)));
        let path = format!("/fixture/hidden/{name}");
        images
            .push(json!({"name":name,"ordinal":ordinal,"src":format!("jcode:{key}"),"tool":true}));
        calls.push(json!({"tool":"read","parameters":{"file_path":path}}));
        receipts.push(json!({"tool":"read","duration_ms":10,"status":"success",
            "subject":{"key":"file_path","value":path}}));
        raw.push_str(&format!("--- [{ordinal}] read ---\nImage: {path} (502.5 KB)\nDimensions: 1108x1428\nImage sent to model for vision analysis.\n\n"));
    }
    raw.push_str("Completed: 3 succeeded, 0 failed");
    app.host.async_action("astra.history_image", |arg| {
        let args: Json = serde_json::from_str(&arg.to_json()).unwrap();
        let key = args["src"]
            .as_str()
            .unwrap()
            .strip_prefix("jcode:fixture")
            .unwrap();
        assert!(matches!(key, "1" | "2" | "3"));
        let uri = format!("host:fixture{key}");
        async move { Ok(Value::record([("src", Value::from(uri.as_str()))])) }
    });
    state["j"]["rows"] = json!([
        {"id":"u","role":"user","text":"Compare the three screenshots."},
        {"id":"compare","role":"tool","images":images,"text":raw,"detail":{"tool":{
            "id":"batch","name":"batch","input":{"intent":"Compare the screenshots","tool_calls":calls},
            "codemode_status":"success","codemode_calls":receipts}}}
    ]);
    publish(&mut app, &state);
    app.click("#tool-result-compare");
    app.frames(32);
    assert_eq!(app.error(), None);
    let tree = app.tree();
    for hidden in [
        "Arguments",
        "tool_calls",
        "file_path",
        "parameters",
        "/fixture/hidden/",
        "Image sent to model",
        "--- [",
        "Viewed 3 images",
        "Completed:",
    ] {
        assert!(!tree.contains(hidden), "{hidden} in {tree}");
    }
    for (i, name) in ["Before", "During", "After"].into_iter().enumerate() {
        let label = format!("Open {name}.png");
        assert_eq!(tree.matches(&label).count(), 1, "{tree}");
        let title = app.bounds(&format!("#tool-title-compare-call-{}", i + 1));
        let tile = app.bounds(&format!(r#"role:button "{label}""#));
        assert!(tile.y >= title.y + title.height && tile.y - title.y < 40.);
    }
    capture(&mut app, "tool-batch-images", 1320, HEIGHT as u32);
    app.click("#tool-result-compare-call-2");
    app.frames(16);
    assert_eq!(
        highlighted(&mut app, "#tool-input-compare-call-2"),
        "{\n  \"file_path\": \"/fixture/hidden/During.png\"\n}"
    );
    assert!(app.find("#tool-input-compare-call-1").is_none());
    assert!(app.find("#tool-input-compare-call-3").is_none());
    assert!(app.find("#tool-text-compare").is_none());
    assert_eq!(app.tree().matches("Open During.png").count(), 1);
    app.click("#tool-result-compare-call-2");
    app.frames(16);
    // A mixed gallery cannot be moved wholesale into tool rows.
    state["j"]["rows"][1]["detail"]["files"] = json!([
        {"kind":"file", "name":"report.md", "ordinal":1}
    ]);
    publish(&mut app, &state);
    assert!(app.tree().contains("Viewed 3 images"));
    assert_eq!(app.tree().matches("Open During.png").count(), 1);
    state["j"]["rows"][1]["detail"]["files"] = json!([]);
    // Reordered/unmatched media should remain in the parent gallery only.
    state["j"]["rows"][1]["images"]
        .as_array_mut()
        .unwrap()
        .swap(0, 1);
    publish(&mut app, &state);
    let tree = app.tree();
    assert!(tree.contains("Viewed 3 images"));
    assert_eq!(tree.matches("Open Before.png").count(), 1);
}

#[test]
fn tool_single_and_stored_search_show_literal_content_without_json_envelopes() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["j"]["rows"] = json!([
        {"id":"u","role":"user","text":"Find the release version."},
        {"id":"run","role":"tool","text":"\u{1b}[32mRelease ready\u{1b}[0m",
            "detail":{"name":"bash","complete":true,"input":{"intent":"Check release","command":"git describe --tags"}}},
        {"id":"search","role":"tool","text":json!({"items":[
            {"line":3,"byte_in_line":2,"preview":"version = 17"}],"next_offset":4}).to_string(),
            "detail":{"name":"read_result","complete":true,
                "input":{"handle":"result:private","select":{"kind":"search","query":"version"}}}},
        {"id":"js","role":"tool","text":"result:\n{\"checks\":{\"passed\":12,\"failed\":0}}\n",
            "detail":{"name":"exec","complete":true,"input":{"code":"return report()","intent":"Count checks"}}}
    ]);
    publish(&mut app, &state);
    for selector in [
        "#tool-result-run",
        "#tool-arguments-run",
        "#tool-result-search",
        "#tool-result-js",
        "#tool-arguments-js",
    ] {
        app.click(selector);
        app.frames(16);
    }
    assert_eq!(
        highlighted(&mut app, "#tool-input-run"),
        "git describe --tags"
    );
    assert_eq!(app.text("#tool-text-run"), "Release ready");
    assert_eq!(app.text("#tool-text-search"), "4  version = 17");
    assert_eq!(highlighted(&mut app, "#tool-input-js"), "return report()");
    assert!(highlighted(&mut app, "#tool-text-js").contains("\n    \"passed\": 12"));
    assert!(!app.tree().contains("next_offset") && !app.tree().contains("result:private"));
    assert_eq!(app.error(), None);
    capture(&mut app, "tool-standalone", 1320, HEIGHT as u32);
}

// The driver text() helper only looks at plain Text nodes. Inspect the native
// paragraph to prove the syntax tokens actually reached the rendered scene.
fn highlighted(app: &mut TestApp, selector: &str) -> String {
    let id = app
        .find(selector)
        .unwrap_or_else(|| panic!("Missing {selector}"));
    let scene = app.ui.scene.borrow();
    let mut pending = vec![id];
    while let Some(node) = pending.pop() {
        if let zgx::scene::NodeKind::RichText { text, .. } = scene.kind(node) {
            let runs = text.runs();
            assert!(
                runs.iter().any(|r| r.color != runs[0].color),
                "Single colour on {selector}"
            );
            return text.text().to_owned();
        }
        pending.extend(scene.children(node).iter().copied());
    }
    panic!(
        "Expected syntax highlighting on {selector}: {:?}",
        scene.kind(id)
    )
}

#[test]
fn tool_todo_switches_between_a_single_checklist_and_formatted_sections() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let output = concat!(
        "[\n",
        "{\"content\":\"Check the native build\",\"status\":\"completed\",\"priority\":\"high\",\"confidence_history\":[\"validated\"],\"stage\":1},\n",
        "{\"content\":\"Inspect the transcript\",\"status\":\"in_progress\",\"assigned_to\":\"@self\",\"stage\":2},\n",
        "{\"content\":\"Update the release notes\",\"status\":\"pending\",\"stage\":3}\n",
        "]\n\nPlan:\n{\"ready\":false,\"notes\":null}\n\nGoals:\n[{\"name\":\"Desktop\"}]",
        "\n\n(Descriptions and history omitted; call todo with no changes to read them.)"
    );
    let row = crate::harness::Row::replay_for_test(json!({
        "id":"tasks","role":"tool","content":output,"tool":{
            "name":"todo","id":"t1","duration_ms":56,
            "input":{"intent":"Update the release checklist","update":[
                {"name":"Inspect the transcript","status":"in_progress"}
            ]}
        }
    }));
    state["j"]["rows"] =
        json!([{"id":"request","role":"user","text":"Which tasks are left?"}, row]);
    publish(&mut app, &state);
    app.click("#tool-result-tasks");
    app.frames(20);
    let texts = app.texts().join("\n");
    assert!(texts.contains("1 of 3 completed") && texts.contains("in progress"));
    assert_eq!(texts.matches("Check the native build").count(), 1);
    assert!(!texts.contains("confidence_history"));
    assert!(app.find("#tool-text-tasks").is_none());
    capture(&mut app, "tool-todo-list", 1320, HEIGHT as u32);
    app.click("#tool-notes-tasks");
    app.frames(12);
    assert!(highlighted(&mut app, "#tool-extra-tasks").contains("Plan:\n{\n  \"ready\": false"));
    app.click("#tool-notes-tasks");
    app.frames(12);
    app.click("#tool-json-tasks");
    app.frames(16);
    let text = highlighted(&mut app, "#tool-text-tasks");
    assert!(
        text.starts_with("[\n  {\n    \"content\": \"Check the native build\","),
        "{text}"
    );
    assert!(text.contains("\n    \"confidence_history\": [\n      \"validated\"\n    ]"));
    assert!(text.contains("Plan:\n{\n  \"ready\": false,\n  \"notes\": null\n}"));
    assert!(text.contains("Goals:\n[\n  {\n    \"name\": \"Desktop\"\n  }\n]"));
    assert!(text.ends_with("read them.)"));
    assert_eq!(
        app.texts()
            .join("\n")
            .matches("Check the native build")
            .count(),
        1
    );
    assert!(app.bounds("#tool-output-tasks").height <= 281.);
    capture(&mut app, "tool-todo-json", 1320, HEIGHT as u32);
    let at = zgx_script::driver::middle(app.bounds("#tool-output-tasks"));
    zgx_script::driver::right_click_at(&mut app.ui, at);
    app.frames(16);
    app.click(r#"role:menuitem "Copy tool output""#);
    app.frames(16);
    assert_eq!(app.desktop.as_ref().unwrap().clipboard(), output);
    app.click("#tool-json-tasks");
    app.frames(16);
    app.click("#tool-arguments-tasks");
    app.frames(16);
    assert!(highlighted(&mut app, "#tool-input-tasks").contains("\n  \"update\": [\n    {"));
    assert!(app.find("#tool-text-tasks").is_none());
    assert_eq!(app.error(), None);
    capture(&mut app, "tool-todo-arguments", 1320, HEIGHT as u32);
}

#[test]
fn tool_sources_use_native_shell_and_javascript_runs_without_changing_the_clipboard() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let bash = r#"cd ~/Projects/demo && echo "branch: $(git branch --show-current); tree: $(git status --short)"; printf '%s\n' "A && B"; git log -3 --oneline"#;
    let js = r#"const branch = await tools.bash({ command: "git branch --show-current" }); const result = { branch, ready: true }; return result;"#;
    state["j"]["rows"] = json!([
        {"id":"u","role":"user","text":"Compare the current checkout and release branch."},
        {"id":"sh","role":"tool","text":"branch: main; tree: clean","detail":{"name":"bash","complete":true,
            "input":{"command":bash,"timeout":90000,"intent":"Inspect the checkout"}}},
        {"id":"js","role":"tool","text":"result:\n{\"branch\":\"main\",\"ready\":true}\n","detail":{
            "name":"codemode","complete":true,"input":{"code":js,"intent":"Prepare a release report"}}}
    ]);
    publish(&mut app, &state);
    for selector in [
        "#tool-result-sh",
        "#tool-arguments-sh",
        "#tool-result-js",
        "#tool-arguments-js",
    ] {
        app.click(selector);
        app.frames(16);
    }
    let command = highlighted(&mut app, "#tool-input-sh");
    assert!(
        command.contains("&&\necho ") && command.contains(";\nprintf "),
        "{command}"
    );
    assert!(command.contains("A && B") && command.contains("); tree: $("));
    assert_eq!(
        highlighted(&mut app, "#tool-options-sh"),
        "{\n  \"timeout\": 90000\n}"
    );
    let source = highlighted(&mut app, "#tool-input-js");
    assert!(
        source.contains(";\nconst result") && source.contains(";\nreturn result;"),
        "{source}"
    );
    assert!(highlighted(&mut app, "#tool-text-js").contains("\n  \"ready\": true"));
    assert_eq!(app.error(), None);
    capture(&mut app, "tool-source-shell-js", 1320, HEIGHT as u32);
    for (selector, raw) in [("#tool-output-sh", bash), ("#tool-output-js", js)] {
        let at = zgx_script::driver::middle(app.bounds(selector));
        zgx_script::driver::right_click_at(&mut app.ui, at);
        app.frames(16);
        app.click(r#"role:menuitem "Copy source""#);
        app.frames(16);
        assert_eq!(app.desktop.as_ref().unwrap().clipboard(), raw);
    }
}

#[test]
fn tool_batch_formats_only_its_own_json_and_falls_back_for_invalid_or_large_data() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let record = r#"{"id":9007199254740993,"label":"space, ] \" { : ","empty":[{},[]],"active":false,"v":-1.25e-6}"#;
    let partial = r#"[{"status":"pending","content":"not finished"#;
    let batch = |text: &str| {
        format!(
            "--- [1] bash ---\n{text}\n\n--- [2] read ---\nOther output\n\nCompleted: 2 succeeded, 0 failed"
        )
    };
    state["j"]["rows"] = json!([
        {"id":"u","role":"user","text":"Check the export."},
        {"id":"export","role":"tool","text":batch(record),"detail":{"name":"batch","complete":true,
            "input":{"intent":"Inspect the exported record","tool_calls":[
                {"tool":"bash","parameters":{"command":"cat exported.json"}},
                {"tool":"read","parameters":{"file_path":"notes.txt"}}
            ]}}}
    ]);
    publish(&mut app, &state);
    app.click("#tool-result-export");
    app.frames(16);
    app.click("#tool-result-export-call-1");
    app.frames(16);
    let id = "#tool-text-export-call-1";
    let text = highlighted(&mut app, id);
    assert!(text.contains("\n  \"id\": 9007199254740993,"), "{text}");
    assert!(text.contains("\n  \"v\": -1.25e-6"));
    assert_eq!(
        serde_json::from_str::<Json>(&text).unwrap(),
        serde_json::from_str::<Json>(record).unwrap()
    );
    assert!(!app.texts().join("\n").contains("Other output"));
    assert!(app.find("#tool-text-export").is_none());
    capture(&mut app, "tool-batch-json", 1320, HEIGHT as u32);
    let large = json!({"body":"a".repeat(65536)}).to_string();
    for raw in [partial, large.as_str()] {
        state["j"]["rows"][1]["text"] = json!(batch(raw));
        publish(&mut app, &state);
        assert_eq!(app.text(id), raw);
        assert!(app.bounds("#tool-output-export").height <= 281.);
    }
    state["j"]["rows"][1]["text"] = json!(batch(record));
    publish(&mut app, &state);
    assert_eq!(highlighted(&mut app, id), text);
}

#[test]
fn tool_script_json_is_not_a_stored_page_and_heredoc_boundaries_survive() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    let raw = r#"{"items":[{"line":2,"preview":"note","id":9007199254740993}],"next_offset":7}"#;
    let script = format!("cat <<END && echo {}\nbody\nEND", "example".repeat(16));
    state["j"]["rows"] = json!([
        {"id":"u","role":"user","text":"Check the export."},
        {"id":"script","role":"tool","text":format!("result: {raw}"),"detail":{
            "name":"exec","complete":true,"input":{"code":"return report()"}}},
        {"id":"here","role":"tool","text":"body","detail":{
            "name":"bash","complete":true,"input":{"command":script}}}
    ]);
    publish(&mut app, &state);
    for selector in [
        "#tool-result-script",
        "#tool-result-here",
        "#tool-arguments-here",
    ] {
        app.click(selector);
        app.frames(14);
    }
    let display = highlighted(&mut app, "#tool-text-script");
    assert_eq!(
        serde_json::from_str::<Json>(&display).unwrap(),
        serde_json::from_str::<Json>(raw).unwrap()
    );
    assert_eq!(highlighted(&mut app, "#tool-input-here"), script);
}
