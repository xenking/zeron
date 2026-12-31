use super::*;

#[test]
fn restored_unknown_turn_is_one_disclosure_and_the_original_answer() {
    let Shell { mut app, actions } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["bookmark_key"] = json!("fixture:history");
    state["j"]["running"] = json!(false);
    state["j"]["rows"] = json!([
        {"id":"q","role":"user","text":"Check the release notes and prepare the report.","timestamp_ms":1773336183000_i64},
        {"id":"update","role":"assistant","text":"I’ll check the latest changes and run the release checks."},
        {"id":"system","role":"system","text":"[elided xml block 198 lines; use read_result]"},
        {"id":"read","role":"tool","text":"Release notes","timestamp_ms":1773336184000_i64,
          "detail":{"tool":{"id":"a","name":"read","input":{"file_path":"docs/release.md"},"duration_ms":30}}},
        {"id":"comp","role":"compaction","text":"compacted · shake · 198k→169k"},
        {"id":"exec","role":"tool","text":"console:\n3 checks passed\n\nresult: undefined","timestamp_ms":1773336185000_i64,
          "detail":{"tool":{"id":"b","name":"exec","input":{"intent":"Run the release checks"},"duration_ms":2884}}},
        {"id":"final","role":"assistant","text":"**Ready to publish.** All three checks passed.","timestamp_ms":1773336356000_i64,
         "trace":{"turn":"past","duration_ms":173592,"steps":30,"status":"unknown","tools":2}}
    ]);
    publish(&mut app, &state);
    for mode in ["#transcript-full", "#transcript-clean"] {
        app.click(mode);
        app.frames(30);
        let tree = app.tree();
        assert!(
            tree.contains("Worked for 2m 53s") && tree.contains("Ready to publish"),
            "{tree}"
        );
        assert!(!tree.contains("latest changes") && !tree.contains("elided xml"));
        assert!(!tree.contains("compacted") && !tree.contains("30 steps"));
        assert!(app.find("#tool-result-read").is_none());
        let prompt = app.bounds(".message-user");
        let work = app.bounds("#turn-work-past");
        let answer = app.bounds(".message-assistant");
        assert!(work.y >= prompt.y + prompt.height - 1.);
        let gap = answer.y - work.y - work.height;
        assert!((0.0..=12.0).contains(&gap), "gap {gap}");
        capture(&mut app, "history-folded", 1320, HEIGHT as u32);
        app.click("#turn-work-past");
        app.frames(30);
        assert!(app.tree().contains("latest changes"));
        assert!(app.find("#tool-result-read").is_some());
        assert!(app.find("#tool-result-exec").is_some());
        assert!(!app.tree().contains("elided xml") && !app.tree().contains("compacted"));
        assert_eq!(app.tree().matches("Ready to publish").count(), 1);
        capture(&mut app, "history-unfolded", 1320, HEIGHT as u32);
        app.click("#turn-work-past");
        app.frames(30);
        assert!(app.find("#tool-result-exec").is_none());
        assert!(app.find("#turn-trace-past").is_some());
    }
    assert_eq!(app.text("#draft"), "Keep this draft");
    assert!(actions.borrow().iter().all(|e| e["op"] != "send"));
}

#[test]
fn actual_replay_rows_fold_only_the_finished_turn_and_keep_the_active_request() {
    use crate::harness::Row;
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["bookmark_key"] = json!("fixture:replay");
    state["j"]["running"] = json!(true);
    let mut rows = vec![];
    for raw in [
        json!({"id":"u1","role":"user","content":"Read the release notes"}),
        json!({"id":"hidden","role":"user","content":"<system-reminder>Private runtime data</system-reminder>"}),
        json!({"id":"check","role":"tool","tool":{"id":"abc","name":"read","input":{"path":"release.md"}},"content":"Ready"}),
        json!({"id":"a1","role":"assistant","content":"Notes verified."}),
        json!({"id":"u2","role":"user","content":"Run the checks"}),
        json!({"id":"build","role":"tool","tool":{"id":"def","name":"exec","input":{"intent":"Build the release"}},"content":"Started"}),
        json!({"id":"a2","role":"assistant","content":"Running now."}),
    ] {
        rows.push(Row::replay_for_test(raw));
    }
    state["j"]["rows"] = json!(rows);
    publish(&mut app, &state);
    assert!(app.tree().contains("Notes verified."));
    assert!(!app.tree().contains("Private runtime data"));
    assert!(app.find("#tool-result-check").is_none());
    assert!(app.find("#tool-result-build").is_some());
    app.click("#turn-work-a1");
    app.frames(20);
    assert!(app.find("#tool-result-check").is_some());
    assert!(app.find("#tool-result-build").is_some());
    assert!(app.find("#turn-work-a2").is_none());
    state["bookmark_key"] = json!("another:replay");
    state["token"] = json!("another");
    publish(&mut app, &state);
    assert!(app.find("#tool-result-check").is_none());
    assert!(app.find("#tool-result-build").is_some());
}

#[test]
fn restored_failure_is_only_disclosed_in_full_even_when_unfolded() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["bookmark_key"] = json!("fixture:failed");
    state["j"]["running"] = json!(false);
    state["j"]["rows"] = json!([
        {"id":"user","role":"user","text":"Check this revision."},
        {"id":"note","role":"assistant","text":"Running the checks."},
        {"id":"failed","role":"tool","text":"Exit status 7","detail":{"tool":{"id":"test","name":"bash","input":{"command":"justrust test"},"is_error":true}}},
        {"id":"final","role":"assistant","text":"One check failed.",
         "trace":{"turn":"finished","duration_ms":2800,"steps":3,"status":"unknown","tools":1,"failures":1}}
    ]);
    publish(&mut app, &state);
    for mode in ["#transcript-full", "#transcript-clean"] {
        app.click(mode);
        app.frames(30);
        assert_eq!(
            app.find("#trace-failed-finished").is_some(),
            mode == "#transcript-full"
        );
        assert!(app.find("#tool-result-failed").is_none());
        assert!(app.texts().iter().any(|s| s == "One check failed."));
        app.click("#turn-work-finished");
        app.frames(20);
        assert_eq!(
            app.find("#tool-result-failed").is_some(),
            mode == "#transcript-full"
        );
        app.click("#turn-work-finished");
        app.frames(20);
    }
    app.click("#transcript-full");
    state["j"]["rows"][3]["trace"]["failures"] = json!(0);
    publish(&mut app, &state);
    assert!(app.shown("#tool-result-failed"));
    assert!(app.find("#turn-work-finished").is_none());
}
