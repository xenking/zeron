use super::*;

#[test]
fn restored_unknown_turn_is_open_in_full_and_one_disclosure_in_clean() {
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
        if mode == "#transcript-full" {
            assert!(tree.contains("Ready to publish") && tree.contains("latest changes"));
            assert!(!tree.contains("elided xml") && !tree.contains("compacted"));
            assert!(app.find("#turn-work-past").is_none());
            assert!(app.find("#turn-trace-past").is_some());
            assert!(app.find("#tool-result-exec").is_some());
            assert!(app.find("#tool-result-read").is_some());
            continue;
        }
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
    assert!(app.find("#tool-result-check").is_some());
    assert!(app.find("#tool-result-build").is_some());
    assert!(app.find("#turn-work-a1").is_none());
    app.click("#transcript-clean");
    app.frames(24);
    assert!(app.tree().contains("Notes verified."));
    assert!(!app.tree().contains("Private runtime data"));
    assert!(app.find("#tool-result-check").is_none());
    assert!(app.find("#tool-result-build").is_none());
    app.click("#turn-work-a1");
    app.frames(20);
    assert!(app.find("#tool-result-check").is_some());
    assert!(app.find("#tool-result-build").is_none());
    assert!(app.tree().contains("Running now."));
    assert!(app.find("#turn-work-a2").is_none());
    state["bookmark_key"] = json!("another:replay");
    state["token"] = json!("another");
    publish(&mut app, &state);
    assert!(app.find("#tool-result-check").is_some());
    assert!(app.find("#tool-result-build").is_some());
    app.click("#transcript-clean");
    app.frames(24);
    assert!(app.find("#tool-result-check").is_none());
    assert!(app.find("#tool-result-build").is_none());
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
        assert!(app.texts().iter().any(|s| s == "One check failed."));
        if mode == "#transcript-full" {
            assert!(app.find("#tool-result-failed").is_some());
            assert!(app.find("#turn-work-finished").is_none());
        } else {
            assert!(app.find("#tool-result-failed").is_none());
            app.click("#turn-work-finished");
            app.frames(20);
            assert!(app.tree().contains("Running the checks."));
            assert!(app.find("#tool-result-failed").is_none());
            app.click("#turn-work-finished");
            app.frames(20);
        }
    }
    app.click("#transcript-full");
    state["j"]["rows"][3]["trace"]["failures"] = json!(0);
    publish(&mut app, &state);
    assert!(app.shown("#tool-result-failed"));
    assert!(app.find("#turn-work-finished").is_none());
}

#[test]
fn image_reads_and_partial_traces_never_interrupt_the_turn() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["bookmark_key"] = json!("fixture:images");
    state["j"]["running"] = json!(true);
    state["j"]["rows"] = json!([
        {"id":"question","role":"user","text":"Check the image and verify the export."},
        {"id":"preview","role":"tool","text":"Read image","images":[{"name":"frame.png","ordinal":1,"tool":true}],
         "detail":{"tool":{"id":"r1","name":"read","input":{"file_path":"frame.png"}}}},
        {"id":"packet","role":"assistant","text":"","trace":{"turn":"partial","status":"unknown","steps":10}},
        {"id":"progress","role":"assistant","text":"Checking the dimensions.","trace":{"turn":"ongoing","status":"unknown","steps":11}},
        {"id":"check","role":"tool","text":"1920x1080","detail":{"tool":{"id":"t1","name":"bash","input":{"command":"identify frame.png"}}}}
    ]);
    publish(&mut app, &state);
    app.click("#transcript-full");
    app.frames(18);
    for running in [true, false] {
        state["j"]["running"] = json!(running);
        publish(&mut app, &state);
        assert!(app.find("#tool-result-check").is_some());
        assert!(app.find("#trace-anchor-partial").is_none());
        assert!(app.find("#trace-anchor-ongoing").is_none());
        assert!(!app.tree().contains("Turn trace"));
    }
    state["j"]["rows"].as_array_mut().unwrap().push(json!({
        "id":"answer","role":"assistant","text":"The image is ready at 1920 × 1080.",
        "trace":{"turn":"final","status":"unknown","duration_ms":18200,"steps":12}
    }));
    for mode in ["#transcript-full", "#transcript-clean"] {
        app.click(mode);
        state["j"]["running"] = json!(true);
        publish(&mut app, &state);
        assert!(app.find("#trace-anchor-final").is_none());
        state["j"]["running"] = json!(false);
        publish(&mut app, &state);
        if mode == "#transcript-full" {
            assert!(app.find("#turn-work-final").is_none());
            assert!(app.find("#tool-result-preview").is_some());
            assert!(app.find("#tool-result-check").is_some());
            assert!(app.tree().contains("Checking the dimensions."));
            assert!(app.tree().contains("1920 × 1080"));
            continue;
        }
        assert!(app.find("#turn-work-final").is_some());
        assert!(app.find("#tool-result-preview").is_none());
        assert!(!app.tree().contains("Checking the dimensions."));
        assert!(app.tree().contains("1920 × 1080"));
        capture(&mut app, "image-turn-final", 1320, HEIGHT as u32);
        app.click("#turn-work-final");
        app.frames(22);
        assert!(app.find("#tool-result-preview").is_some());
        assert!(app.find("#tool-result-check").is_some());
        assert!(app.find("#trace-anchor-ongoing").is_none());
        assert!(app.find("#trace-anchor-partial").is_none());
        assert!(app.tree().contains("Checking the dimensions."));
        app.click("#turn-work-final");
        app.frames(16);
    }
    assert_eq!(app.error(), None);
}

#[test]
fn exported_file_and_follow_up_survive_switching_modes_in_one_session() {
    let Shell { mut app, actions } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["bookmark_key"] = json!("fixture:exports");
    state["j"]["running"] = json!(false);
    state["j"]["local_owner"] = json!(true);
    state["j"]["rows"] = json!([
        {"id":"q","role":"user","text":"Export the video and verify the final frames.","timestamp_ms":1773336183000_i64},
        {"id":"read","role":"tool","text":"Frames","detail":{"tool":{"id":"r1","name":"read","input":{"file_path":"frame.png"}}}},
        {"id":"ask","role":"tool","text":"Vertical","detail":{"tool":{"name":"ask","input":{"question":"Choose an orientation."}}}},
        {"id":"render","role":"tool","text":"Export complete","detail":{"tool":{"id":"b1","name":"bash","input":{"intent":"Export the vertical video"}}}},
        {"id":"done","role":"assistant","text":"Ready — [clip-vertical.mp4](file:///tmp/demo/Downloads/clip-vertical.mp4) **341 MB**","timestamp_ms":1773336302000_i64},
        {"id":"check","role":"tool","text":"All frames passed","detail":{"tool":{"id":"b2","name":"bash","input":{"intent":"Compare the frames"}}}},
        {"id":"qa","role":"assistant","text":"All thirteen scenes match. HDR and audio are intact.","timestamp_ms":1773336356000_i64,
            "trace":{"turn":"export","steps":24,"status":"unknown","tools":3}}
    ]);
    for (index, file) in [
        "Ready — [clip-vertical.mp4](file:///tmp/demo/Downloads/clip-vertical.mp4) **341 MB**",
        "Ready — `~/Downloads/clip-vertical.mp4` **341 MB**",
        "Ready — ~/clip.mp4 **341 MB**",
        "Ready — '/tmp/fixture/Export video.mp4' **341 MB**",
    ]
    .iter()
    .enumerate()
    {
        state["j"]["rows"][4]["text"] = json!(file);
        publish(&mut app, &state);
        for mode in [
            "#transcript-full",
            "#transcript-clean",
            "#transcript-full",
            "#transcript-clean",
        ] {
            let full = mode == "#transcript-full";
            app.click(mode);
            app.frames(32);
            assert!(app.shown("#decision-history-ask"));
            assert_eq!(app.find("#message-time-done").is_some(), full);
            assert_eq!(app.find("#message-time-qa").is_some(), full);
            assert!(app.texts().join(" ").contains("341 MB"));
            assert!(app.tree().contains("All thirteen scenes"));
            for id in ["read", "render", "check"] {
                assert_eq!(app.find(&format!("#tool-result-{id}")).is_some(), full);
            }
            assert_eq!(app.find("#turn-work-export").is_some(), !full);
            assert!(app.find("#turn-trace-export").is_some());
            if index == 0 {
                capture(
                    &mut app,
                    if full {
                        "deliverable-full"
                    } else {
                        "deliverable-clean"
                    },
                    1320,
                    HEIGHT as u32,
                );
            }
            if !full {
                app.click("#turn-work-export");
                app.frames(20);
                for id in ["read", "render", "check"] {
                    assert!(app.shown(&format!("#tool-result-{id}")));
                }
                assert_eq!(app.tree().matches("341 MB").count(), 1);
                assert!(app.shown("#decision-history-ask"));
            }
        }
    }
    assert_eq!(app.text("#draft"), "Keep this draft");
    assert!(actions.borrow().iter().all(|e| e["op"] != "send"));
    assert_eq!(app.error(), None);
}

#[test]
fn clean_in_a_split_targets_the_clicked_conversation_on_the_first_click() {
    let (Shell { mut app, actions }, mut state) = super::super::header::populated(2020.);
    state["bookmark_key"] = json!("machine:current");
    state["j"]["running"] = json!(false);
    state["j"]["rows"] = json!([
        {"id":"owner-check","role":"tool","text":"ok","detail":{"tool":{"name":"bash","id":"c1","input":{"intent":"Check the main project"}}}}
    ]);
    let mut peer = state["j"].clone();
    peer["session_id"] = json!("restore");
    peer["rows"] = json!([
        {"id":"prompt","role":"user","text":"Run the export."},
        {"id":"progress","role":"assistant","text":"Preparing the video."},
        {"id":"render","role":"tool","text":"done","detail":{"tool":{"name":"bash","id":"e1","input":{"intent":"Check the export"}}}},
        {"id":"answer","role":"assistant","text":"Your export is ready."}
    ]);
    state["peers"] = json!({"second":{"online":true,"token":"other-token","bookmark":"machine:restore","files":[],"text":"","view":peer}});
    state["shared_layout"] = json!({"version":"19","trees":[{
        "kind":"row","shares":[0.5,0.5],
        "children":[{"kind":"leaf","id":"second"},{"kind":"leaf","id":state["pane"]}]
    }]});
    publish(&mut app, &state);
    assert!(app.tree().contains("Preparing the video."));
    actions.borrow_mut().clear();
    app.click(r##"#peer-second >> role:button "Clean chat""##);
    app.frames(26);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "tab" && e["arg"]["id"] == 102)
    );
    assert!(app.tree().contains("Your export is ready."));
    assert!(!app.tree().contains("Preparing the video."));
    assert!(app.find("#tool-result-owner-check").is_some());
    assert!(!actions.borrow().iter().any(|e| e["op"] == "send"));
    assert_eq!(app.error(), None);
}
