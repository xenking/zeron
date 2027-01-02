//! Exercise the native shell's transcript and display controls.
use super::*;

#[path = "transcript/disclosures.rs"]
mod disclosures;
#[path = "transcript/events.rs"]
mod events;
#[path = "transcript/work.rs"]
mod work;

fn publish(app: &mut TestApp, state: &Json) {
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(28);
    assert_eq!(app.error(), None);
}

#[test]
fn local_clean_keeps_live_text_answers_and_expanded_results_in_their_chat() {
    let Shell { mut app, actions } = shell(1320.);
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    let first_token = state["token"].clone();
    state["bookmark_key"] = json!("first:current");
    state["j"]["running"] = json!(true);
    state["j"]["rows"] = json!([
        {"id":"one","role":"user","text":"Inspect both projects"},
        {"id":"complete","role":"tool","text":"The original result","detail":{"name":"read","complete":true}},
        {"id":"bad","role":"tool","text":"A failed check","detail":{"name":"exec","failed":true}},
        {"id":"question","role":"tool","text":"Approved","detail":{"name":"ask","ask":{"answer":"OK"}}},
        {"id":"pending","role":"tool","text":"","detail":{"name":"wait","complete":false}},
        {"id":"reply","role":"assistant","text":"A live answer"}
    ]);
    publish(&mut app, &state);
    capture(&mut app, "transcript-full", 1320, HEIGHT as u32);
    app.click("#tool-result-complete");
    app.frames(8);
    assert!(app.find("#tool-output-complete").is_some());
    app.click("#transcript-clean");
    app.frames(24);
    assert!(app.find("#tool-result-complete").is_none());
    capture(&mut app, "transcript-clean", 1320, HEIGHT as u32);
    assert!(app.find("#tool-result-bad").is_none());
    assert!(app.find("#tool-result-question").is_none());
    assert!(app.shown("#decision-history-question"));
    assert!(app.find("#tool-result-pending").is_none());
    assert!(app.tree().contains("Running tools"));
    let reply = state["j"]["rows"].as_array_mut().unwrap().pop().unwrap();
    publish(&mut app, &state);
    assert!(app.find("#tool-result-pending").is_none());
    assert!(app.tree().contains("Running tools"));
    capture(&mut app, "clean-active-status", 1320, HEIGHT as u32);
    state["j"]["rows"].as_array_mut().unwrap().push(reply);
    state["j"]["rows"][5]["text"] = json!("A live answer with the next chunk");
    publish(&mut app, &state);
    assert!(app.tree().contains("next chunk"));
    assert!(app.host.run_command("results"));
    app.frames(20);
    assert!(app.find("#tool-result-index-complete").is_some());
    assert!(app.find("#tool-output-complete").is_none());
    assert!(app.host.run_command("dismiss"));
    app.frames(20);
    assert_eq!(app.text("#draft"), "Keep this draft");
    state["bookmark_key"] = json!("second:current");
    state["token"] = json!("test-B");
    publish(&mut app, &state);
    assert!(app.find("#tool-result-complete").is_some());
    assert!(app.find("#tool-output-complete").is_none());
    state["bookmark_key"] = json!("first:current");
    state["token"] = first_token;
    publish(&mut app, &state);
    assert!(app.find("#tool-result-complete").is_none());
    app.click("#transcript-full");
    app.frames(24);
    assert!(app.find("#tool-result-complete").is_some());
    assert!(app.find("#tool-output-complete").is_some());
    assert!(app.texts().join("\n").contains("The original result"));
    assert!(!actions.borrow().iter().any(|e| e["arg"]["kind"] == "clean"));
}

#[test]
fn both_modes_hide_system_and_compaction_but_keep_answers_and_tight_turns() {
    let Shell { mut app, actions } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["bookmark_key"] = json!("local:project");
    state["j"]["rows"] = json!([
        {"id":"u","role":"user","text":"Prepare a short release report."},
        {"id":"a","role":"assistant","text":"I checked the changes."},
        {"id":"s","role":"system","text":"[elided xml block 198 lines; use read_result]"},
        {"id":"c","role":"compaction","text":"compacted · shake · 198k→169k\n\nCheckpoint detail"},
        {"id":"q","role":"system","text":"Answered\nInclude screenshots","detail":{"ask":{}}},
        {"id":"last","role":"assistant","text":"The report is ready."}
    ]);
    publish(&mut app, &state);
    let prompt = r#"~"Prepare a short release report.""#;
    let reply = r#"~"I checked the changes.""#;
    let distance = |app: &mut TestApp| app.bounds(reply).y - app.bounds(prompt).y;
    let full = distance(&mut app);
    assert!(!app.tree().contains("elided xml block"));
    assert!(app.find("#compaction-c").is_none());
    capture(&mut app, "history-full", 1320, HEIGHT as u32);
    app.click("#transcript-clean");
    app.frames(32);
    capture(&mut app, "history-chat", 1320, HEIGHT as u32);
    let chat = distance(&mut app);
    assert!(
        chat > 30. && chat <= 70. && (chat - full).abs() < 2.,
        "chat={chat} full={full}"
    );
    assert!(!app.tree().contains("elided xml block"));
    assert!(app.find("#compaction-c").is_none());
    assert!(app.tree().contains("Include screenshots"));
    state["j"]["rows"].as_array_mut().unwrap().extend([
        json!({"id":"sys","role":"System","text":"internal note"}),
        json!({"id":"pending","role":"compaction","text":"compacting…","detail":{"running":true}}),
        json!({"id":"mem","role":"Memory read","text":"hidden context","detail":{"hidden":true}}),
        json!({"id":"next","role":"user","text":"Explain the read_result placeholder."}),
    ]);
    publish(&mut app, &state);
    let tree = app.tree();
    assert!(tree.contains("Explain the read_result placeholder."));
    assert!(!tree.contains("internal note") && !tree.contains("hidden context"));
    assert!(app.find("#compaction-pending").is_none());
    app.click("#transcript-full");
    app.frames(32);
    assert!(!app.tree().contains("internal note"));
    assert!(app.find("#compaction-pending").is_none());
    assert!(app.find("#compaction-c").is_none());
    assert_eq!(app.text("#draft"), "Keep this draft");
    assert!(!actions.borrow().iter().any(|e| e["arg"]["kind"] == "clean"));
}

#[test]
fn both_modes_skip_wakes_and_marked_reasoning_without_hiding_the_answer() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["bookmark_key"] = json!("local:wake");
    state["j"]["rows"] = json!([
        {"id":"u","role":"user","text":"Explain wake:16 and *\u{2063}a sample\u{2063}*."},
        {"id":"w","role":"wake:16","text":"Internal worker digest"},
        {"id":"a","role":"assistant","text":"*\u{2063}Hidden step\u{2063}*  \n*\u{2063}\u{2063}\u{2063}\u{2063}*  \n"},
        {"id":"b","role":"assistant","text":"*\u{2063}Private detail\u{2063}*  \n\nPublic answer.\n\n```text\n*\u{2063}Sample code\u{2063}*\n```"}
    ]);
    publish(&mut app, &state);
    app.click("#transcript-clean");
    app.frames(24);
    let tree = app.tree();
    assert!(tree.contains("Explain wake:16") && tree.contains("a sample"));
    assert!(!tree.contains("Internal worker digest") && !tree.contains("Hidden step"));
    assert!(!tree.contains("Private detail") && tree.contains("Public answer."));
    assert!(app.texts().join(" ").contains("Sample code") || tree.contains("Sample code"));
    app.click("#transcript-full");
    app.frames(24);
    let tree = app.tree();
    assert!(!tree.contains("Internal worker digest") && !tree.contains("Hidden step"));
    assert!(!tree.contains("Private detail") && tree.contains("Public answer."));
}

#[test]
fn user_rail_projects_prompts_and_bookmarks_jump_to_rows_and_the_tail() {
    let Shell { mut app, actions } = shell(1320.);
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    state["bookmark_key"] = json!("first:current");
    state["j"]["rows"] = Json::Array(
        (0..20)
            .map(|i| {
                json!({
                    "id":format!("turn-{i}"),"role":if i % 2 == 0 {"user"} else {"assistant"},
                    "text":format!("Turn {i} with enough content to scroll.")
                })
            })
            .collect(),
    );
    publish(&mut app, &state);
    assert!(app.find(r#"role:button "Message 2""#).is_none());
    app.click(r#"role:button "Message 1""#);
    app.frames(32);
    let selected = app.host.shared("chat.jcode.selected_mark", Value::Nil);
    assert!(selected.get().to_json().contains("/turn-0"));
    // Cmd-click the rail without moving the transcript to the bookmark.
    use zgx::input::{InputEvent, Modifiers, PointerButton};
    let b = app.bounds(r#"role:button "Message 3""#);
    let (x, y) = (b.x + b.width / 2., b.y + b.height / 2.);
    let button = PointerButton::Primary;
    let command = Modifiers {
        meta: true,
        ..Modifiers::default()
    };
    app.ui
        .dispatch_with_modifiers(InputEvent::PointerDown { x, y, button }, command);
    app.ui
        .dispatch_with_modifiers(InputEvent::PointerUp { x, y, button }, command);
    app.frames(12);
    assert!(app.tree().contains("Bookmarked message 3"));
    assert!(selected.get().to_json().contains("/turn-0"));
    assert!(app.host.run_command("jcode.bookmark"));
    app.frames(12);
    assert!(app.tree().contains("Bookmarked message 1"));
    capture(&mut app, "message-rail", 1320, HEIGHT as u32);
    assert!(app.host.run_command("jcode.toggle_rail"));
    app.frames(12);
    assert!(app.find("#rail-end").is_none());
    assert!(app.host.run_command("jcode.toggle_rail"));
    app.frames(12);
    assert!(app.tree().contains("Bookmarked message 1"));
    app.click("#rail-end");
    app.frames(32);
    assert!(app.tree().contains("Turn 19 with enough"));
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "earlier")
    );
}

#[test]
fn clean_preserves_the_reader_when_only_spacing_changes() {
    let Shell { mut app, .. } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["j"]["rows"] = Json::Array(
        (0..40)
            .map(|n| {
                json!({"id":format!("line-{n}"),"role":if n%2==0 {"user"}else{"assistant"},
                "text":format!("Review note {n}")})
            })
            .collect(),
    );
    publish(&mut app, &state);
    app.click(r#"role:button "Message 11""#);
    app.frames(35);
    let row = r#"~"Review note 10""#;
    let delta = app.bounds(row).y - app.bounds("#transcript").y - 10.;
    app.scroll("#transcript", delta);
    app.frames(35);
    let before = app.bounds(row);
    for mode in ["#transcript-clean", "#transcript-full"] {
        app.click(mode);
        app.frames(50);
        let now = app.bounds(row);
        assert!((before.y - now.y).abs() < 3., "{mode}: {before:?} {now:?}");
    }
}

#[test]
fn local_clean_preserves_reading_position_if_the_top_tool_disappears() {
    let Shell { mut app, actions } = shell(1320.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["j"]["rows"] = Json::Array((0..12).flat_map(|i| [
        json!({"id":format!("u{i}"),"role":"user","text":format!("Question {i}")}),
        json!({"id":format!("t{i}"),"role":"tool","text":"Output","detail":{"name":"read","complete":true}}),
        json!({"id":format!("check{i}"),"role":"tool","text":"Passed","detail":{"name":"test","complete":true}}),
        json!({"id":format!("a{i}"),"role":"assistant","text":format!("Stable answer {i}")}),
    ]).collect());
    publish(&mut app, &state);
    app.click(r#"role:button "Message 21""#);
    app.frames(32);
    let row = r#"~"Stable answer 5""#;
    let tool = app.bounds("#tool-result-t5");
    let top = app.bounds("#transcript").y;
    app.scroll("#transcript", tool.y - top + 2.);
    app.frames(40);
    assert!(
        app.find(row).is_some(),
        "Before Clean: {}",
        app.texts().join(" | ")
    );
    let before = app.bounds(row);
    assert!(before.y > top && before.y < top + 120., "{before:?}");
    let anchor = app.host.shared("chat.transcript.anchor", Value::Nil);
    let start = anchor.get().to_json();
    app.click("#transcript-clean");
    app.frames(55);
    assert!(
        app.find(row).is_some(),
        "After Clean: {start} -> {} · {:?}",
        anchor.get().to_json(),
        before
    );
    let after = app.bounds(row);
    assert!((before.y - after.y).abs() < 3., "{before:?} {after:?}");
    app.click("#transcript-full");
    app.frames(55);
    assert!(
        app.find(row).is_some(),
        "After Full: {}",
        app.texts().join(" | ")
    );
    let restored = app.bounds(row);
    assert!(
        (before.y - restored.y).abs() < 3.,
        "{before:?} {restored:?}"
    );
    assert!(!actions.borrow().iter().any(|e| e["arg"]["kind"] == "clean"));
}

#[test]
fn local_clean_does_not_submit_or_replace_a_pending_decision() {
    let Shell { mut app, actions } = shell(1380.);
    let mut state: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    state["j"]["decisions"] = json!([{
        "owner":"current","source":state["token"],"stamp":"filter","kind":"question",
        "id":"ask:q","revision":2,"title":"Choose a target","blocked":false,"groupable":false,
        "questions":[],"choices":[],"images":[],
        "fields":[{"id":"target","label":"Target","kind":"text","required":true}]
    }]);
    publish(&mut app, &state);
    app.fill("#decision-filter-target", "Pending answer");
    for _ in 0..2 {
        assert!(app.host.run_command("clean"));
        app.frames(16);
        assert_eq!(app.text("#decision-filter-target"), "Pending answer");
        assert_eq!(app.text("#draft"), "Keep this draft");
        assert!(
            !actions
                .borrow()
                .iter()
                .any(|e| e["op"] == "decision" || e["op"] == "send")
        );
    }
    app.click("#submit-filter");
    app.frames(6);
    let trace = actions.borrow();
    let mut replies = trace.iter().filter(|e| e["op"] == "decision");
    let vote = &replies.next().unwrap()["arg"]["votes"][0];
    assert_eq!(vote["stamp"], "filter");
    assert_eq!(vote["fields"]["target"], "Pending answer");
    assert!(replies.next().is_none());
}

#[test]
fn legacy_server_clean_waits_for_explicit_restore_and_only_on_supported_hosts() {
    let Shell { mut app, actions } = shell(1320.);
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    state["j"]["clean"] = json!(true);
    state["j"]["capabilities"] = json!([]);
    publish(&mut app, &state);
    assert!(app.host.run_command("clean"));
    app.frames(20);
    let requests = || {
        actions
            .borrow()
            .iter()
            .filter(|e| e["arg"]["kind"] == "clean")
            .count()
    };
    assert_eq!(requests(), 0);
    state["j"]["capabilities"] = json!(["bounded_history_v1"]);
    publish(&mut app, &state);
    assert_eq!(requests(), 0);
    assert!(app.host.run_command("clean"));
    app.frames(25);
    assert_eq!(requests(), 1);
    state["j"]["error"] = json!("Cannot load full history");
    publish(&mut app, &state);
    assert_eq!(requests(), 1);
}

#[test]
fn decisions_in_clean_chat_are_readable_records_without_tool_controls() {
    for width in [1320, 760] {
        let Shell { mut app, .. } = shell(width as f32);
        let mut state: Json =
            serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
        state["bookmark_key"] = json!("fixture:decisions");
        state["j"]["running"] = json!(false);
        let settled = crate::harness::Row::replay_for_test(json!({
            "id":"ask","role":"tool","timestamp_ms":1735689630000_i64,"content":"Do not render this raw result",
            "tool":{"name":"ask","id":"a1","ask":{
                "questions":[{"question":"Which checks should run?","options":[]},{"question":"Where should the report go?","options":[]}],
                "response":{"answers":[{"selected":["Unit tests","Integration tests"],"comments":{"Integration tests":"Include offline operation."}},{"other":"Save the report beside the build."}]}
            }}
        }));
        state["j"]["rows"] = json!([
            {"id":"request","role":"user","text":"Prepare a release build.","timestamp_ms":1735689600000_i64},
            settled,
            {"id":"receipt","role":"tool","text":"Duplicate wait receipt","detail":{"tool":{"ask_receipt":true,"name":"ask","id":"a2"}}},
            {"id":"legacy","role":"tool","text":"Keep all files.","detail":{"tool":{"name":"ask","input":{"question":"Keep the artifacts?"}}}},
            {"id":"declined","role":"system","text":"Declined","detail":{"ask":{"questions":[{"question":"Publish the package?"}],"response":{}}}},
            {"id":"broken","role":"tool","text":"bad receipt","detail":{"receipts":{"codemode_calls":[{"status":"failed"}]}}},
            {"id":"end","role":"assistant","text":"The local build is ready.","timestamp_ms":1735689670000_i64}
        ]);
        publish(&mut app, &state);
        assert!(app.host.run_command("clean"));
        app.frames(36);
        for id in ["ask", "legacy", "declined"] {
            assert!(
                app.find(&format!("#decision-history-{id}")).is_some(),
                "{id}"
            );
            assert!(app.find(&format!("#tool-result-{id}")).is_none());
        }
        assert!(app.find("#tool-result-broken").is_none());
        for label in [
            "Which checks should run?",
            "Unit tests",
            "Integration tests",
            "Include offline operation.",
            "Where should the report go?",
            "Save the report beside the build.",
            "Keep the artifacts?",
            "Keep all files.",
            "Declined",
            "Publish the package?",
        ] {
            assert!(app.texts().iter().any(|t| t == label), "{label}");
        }
        let card = app.bounds("#decision-history-ask");
        assert!(app.find("#message-time-ask").is_none());
        app.hover("#decision-history-ask");
        app.frames(24);
        let clock = app.bounds("#message-time-ask");
        assert!(clock.y >= card.y + card.height - 1., "{clock:?} {card:?}");
        assert!(
            (clock.x + clock.width - card.x - card.width).abs() <= 1.,
            "{clock:?} {card:?}"
        );
        assert_eq!(card, app.bounds("#decision-history-ask"));
        app.hover("#draft");
        app.frames(24);
        assert!(app.find("#message-time-ask").is_none());
        assert_eq!(card, app.bounds("#decision-history-ask"));
        assert!(app.find("#decision-history-receipt").is_none());
        assert!(!app.tree().contains("Do not render this raw result"));
        assert!(!app.tree().contains("Duplicate wait receipt"));
        capture(
            &mut app,
            if width == 1320 {
                "decisions-chat"
            } else {
                "decisions-narrow"
            },
            width,
            HEIGHT as u32,
        );
        assert_eq!(app.error(), None);
    }
}
