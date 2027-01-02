//! The real session and rail, driven by ZGX pointer events over synthetic rows.
use super::*;
use serde_json::Value as Json;
use std::{cell::Cell, rc::Rc};
use zgx::input::{InputEvent, Modifiers, PointerButton};

const FIRST: &str = r#"role:button "Message 1""#;

fn window(root: &std::path::Path) -> (TestApp, Json, Rc<Cell<usize>>) {
    let store = crate::profile::Store::open(root.join("profile")).unwrap();
    let mut state = Desktop::new(store).unwrap().state();
    let requests = Rc::new(Cell::new(0));
    let count = requests.clone();
    let app = TestApp::new(|rt| {
        let host = ScriptHost::new(
            rt,
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui/app.luau"),
        )
        .storage(root);
        host.shared("window", "main");
        host.shared("platform", "macos");
        host.shared("jcode", true);
        crate::shell_services(&host);
        host.shared("astra", Value::from_json(&state.to_string()).unwrap());
        host.action("astra", move |event| {
            let event: Json = serde_json::from_str(&event.to_json()).unwrap();
            if event["op"] == "send"
                || event["op"] == "command"
                    && matches!(
                        event["arg"]["kind"].as_str(),
                        Some("earlier" | "clear" | "queue" | "skill_catalog")
                    )
            {
                count.set(count.get() + 1);
            }
        });
        host.window_size(rt.signal((1024., 720.)));
        host
    });
    app.ui.scene.borrow_mut().resize(1024., 720.);
    app.frames(8);
    state["bookmark_key"] = json!("fixture:alpha");
    state["j"]["online"] = json!(true);
    state["j"]["session_id"] = json!("alpha");
    state["j"]["status"] = json!("Idle");
    state["j"]["capabilities"] = json!(["bounded_history_v1"]);
    state["j"]["catalog"] = json!([{"id":"alpha","title":"Review","status":"Idle"}]);
    (app, state, requests)
}

fn show(app: &TestApp, state: &Json) {
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(30);
    assert_eq!(app.error(), None);
}

fn hover(app: &mut TestApp, label: &str, expected: &str) {
    app.hover(label);
    assert!(
        app.wait_until(|app| app.texts().iter().any(|v| v == expected)),
        "Expected {expected:?}, got {:?}",
        app.texts()
            .iter()
            .map(|v| v.chars().take(55).collect::<String>())
            .collect::<Vec<_>>()
    );
    // Native tooltip fades use wall time, unlike the scripted frame clock.
    if std::env::var_os("ASTRA_TEST_RENDER").is_some() {
        let since = std::time::Instant::now();
        assert!(app.wait_until(|_| since.elapsed().as_millis() >= 180));
    }
}

fn pin(app: &mut TestApp, label: &str) {
    let b = app.bounds(label);
    let (x, y) = (b.x + b.width / 2., b.y + b.height / 2.);
    let button = PointerButton::Primary;
    let cmd = Modifiers {
        meta: true,
        ..Modifiers::default()
    };
    app.ui
        .dispatch_with_modifiers(InputEvent::PointerDown { x, y, button }, cmd);
    app.ui
        .dispatch_with_modifiers(InputEvent::PointerUp { x, y, button }, cmd);
    app.frames(12);
}

fn step(app: &mut TestApp, dy: f32) {
    let b = app.bounds("#conversation-markers");
    app.ui.dispatch_with_modifiers(
        InputEvent::Scroll {
            x: b.x + b.width / 2.,
            y: b.y + b.height / 2.,
            delta_x: 0.,
            delta_y: dy,
        },
        Modifiers {
            alt: true,
            ..Modifiers::default()
        },
    );
    app.frames(30);
    assert_eq!(app.error(), None);
}

#[test]
fn turn_preview_ends_at_a_decision_and_uses_the_final_reply_in_clean_and_full() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, mut s, _) = window(root.path());
    let intro = "The checks passed. Both drafts survived the restart. The last line of the imported report includes a long Unicode value. ";
    let long = format!(
        "{intro}{}\n\nThe two project folders are ready to review.",
        "界".repeat(4000)
    );
    let preview = format!("{intro}{}…\nReview", "界".repeat(180 - intro.len()));
    s["j"]["rows"] = json!([
        {"id":"first","role":"human","text":"Review"},
        {"id":"progress","role":"assistant","text":"Checking…"},
        {"id":"tool","role":"tool","text":"stdout","detail":{"name":"exec","complete":true}},
        {"id":"final","role":"assistant","text":long},
        {"id":"ask","role":"tool","text":"Answered\nKeep changes?\nYes","detail":{
            "name":"ask","complete":true,"ask":{"questions":[{"question":"Keep changes?"}],"response":{"answers":[{"selected":["Yes"]}]}}}},
        {"id":"saved","role":"assistant","text":"Changes saved."},
        {"id":"hidden","role":"Memory read","text":"Content hidden","detail":{"hidden":true}},
        {"id":"again","role":"user","text":"Review"},
        {"id":"different","role":"assistant","text":"Another response"}
    ]);
    show(&app, &s);
    assert!(app.find(r#"role:button "Message 2""#).is_none());
    hover(&mut app, FIRST, &preview);
    capture(&mut app, "rail-long", 1024, 720);
    hover(
        &mut app,
        r#"role:button "Message 5""#,
        "Changes saved.\nKeep changes?",
    );
    hover(
        &mut app,
        r#"role:button "Message 8""#,
        "Another response\nReview",
    );
    s["j"]["rows"][3]["text"] = json!("Both project folders are ready to review.");
    show(&app, &s);
    app.click("#transcript-clean");
    app.frames(25);
    hover(
        &mut app,
        FIRST,
        "Both project folders are ready to review.\nReview",
    );
    hover(
        &mut app,
        r#"role:button "Message 4""#,
        "Changes saved.\nKeep changes?",
    );
    capture(&mut app, "rail-decision", 1024, 720);
    assert_eq!(app.error(), None);
}

#[test]
fn alt_wheel_uses_turns_across_pages_and_reaches_the_end() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, mut s, requests) = window(root.path());
    s["j"]["earlier"] = json!(true);
    s["j"]["rows"] = Json::Array(
        (0..8)
            .flat_map(|i| {
                [
                    json!({"id":format!("q{i}"),"role":"user","text":format!("Request {i}")}),
                    json!({"id":format!("a{i}"),"role":"assistant","text":format!("Reply {i}")}),
                ]
            })
            .collect(),
    );
    show(&app, &s);
    let selected = app.host.shared("chat.jcode.selected_mark", Value::Nil);
    app.click(FIRST);
    app.frames(22);
    assert!(selected.get().to_json().contains("/q0"));
    step(&mut app, 60.);
    assert!(selected.get().to_json().contains("/q1"));
    step(&mut app, -60.);
    step(&mut app, -60.);
    assert_eq!(requests.get(), 1);
    s["j"]["rows"].as_array_mut().unwrap().insert(
        0,
        json!({"id":"fragment","role":"assistant","text":"Continued"}),
    );
    show(&app, &s);
    assert_eq!(requests.get(), 2);
    s["j"]["rows"].as_array_mut().unwrap().insert(
        0,
        json!({"id":"prior","role":"user","text":"Prior request"}),
    );
    s["j"]["earlier"] = json!(false);
    show(&app, &s);
    assert!(selected.get().to_json().contains("/prior"));
    app.click("#rail-end");
    app.frames(30);
    assert!(app.tree().contains("Reply 7"));
    step(&mut app, -60.);
    assert!(selected.get().to_json().contains("/q7"));
    step(&mut app, 60.);
    assert_eq!(selected.get().to_json(), "\"\"");
    assert_eq!(requests.get(), 2);
}

#[test]
fn bookmarks_survive_replay_and_restart_without_retaining_text_or_hidden_memory() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, mut s, _) = window(root.path());
    s["j"]["rows"] = json!([
        {"id":"a","role":"user","text":"Repeated request"},
        {"id":"stream:reply","role":"assistant","text":"Answer from stream"},
        {"id":"private","role":"Memory read","text":"Content hidden","detail":{"hidden":true}},
        {"id":"b","role":"user","text":"Repeated request"}
    ]);
    show(&app, &s);
    hover(&mut app, FIRST, "Answer from stream\nRepeated request");
    s["j"]["rows"][1]["text"] = json!("Updated answer");
    show(&app, &s);
    assert!(
        app.texts()
            .iter()
            .any(|t| t == "Updated answer\nRepeated request")
    );
    app.click(FIRST);
    app.frames(8);
    assert!(app.host.run_command("jcode.next"));
    assert!(app.host.run_command("jcode.bookmark"));
    app.frames(8);
    assert!(app.tree().contains("Bookmarked message 2"));
    assert!(app.host.run_command("jcode.next"));
    assert!(app.host.run_command("jcode.bookmark"));
    app.frames(8);
    assert!(!app.tree().contains("Bookmarked message 3"));
    pin(&mut app, r#"role:button "Message 4""#);
    assert!(app.tree().contains("Bookmarked message 4"));
    drop(app);
    let file = std::fs::read_dir(root.path())
        .unwrap()
        .flatten()
        .flat_map(|entry| std::fs::read_dir(entry.path()).unwrap().flatten())
        .find(|f| {
            f.file_name()
                .to_string_lossy()
                .ends_with("chat.jcode.bookmarks.json")
        })
        .expect("saved bookmarks");
    let saved = std::fs::read(file.path()).unwrap();
    assert_eq!(
        serde_json::from_slice::<Json>(&saved).unwrap(),
        json!({"13/fixture:alpha/reply":true, "13/fixture:alpha/b":true})
    );
    let (mut app, _, _) = window(root.path());
    s["j"]["rows"][1]["id"] = json!("reply");
    s["j"]["rows"][1]["text"] = json!("Answer after reconnect");
    show(&app, &s);
    assert!(app.tree().contains("Bookmarked message 2"));
    assert!(app.tree().contains("Bookmarked message 4"));
    assert!(app.find(r#"role:button "Message 3""#).is_none());
    hover(&mut app, FIRST, "Answer after reconnect\nRepeated request");
    hover(
        &mut app,
        r#"role:button "Bookmarked message 2""#,
        "Answer after reconnect\nRepeated request",
    );
    pin(&mut app, r#"role:button "Bookmarked message 4""#);
    assert!(!app.tree().contains("Bookmarked message 4"));
}

#[test]
fn dense_rail_scrolls_to_a_prompt_and_the_context_menu_toggles_its_bookmark() {
    use zgx_script::driver::{middle, right_click_at};
    let root = tempfile::tempdir().unwrap();
    let (mut app, mut s, requests) = window(root.path());
    s["j"]["rows"] = Json::Array((0..61).flat_map(|i| [
        json!({"id":format!("u{i}"),"role":"user","text":format!("Question number {i}")}),
        json!({"id":format!("r{i}"),"role":"assistant","text":format!("Result {i}: all checks passed.")}),
    ]).collect());
    show(&app, &s);
    let rail = app.bounds("#conversation-markers");
    assert!(rail.height > 40. && rail.height < app.bounds("#transcript").height * 0.36);
    // Only ticks near the viewport should be mounted. Visiting both ends
    // must preserve the original row numbers and bookmark targets.
    let last = r#"role:button "Message 121""#;
    app.scroll("#conversation-markers", 1600.);
    app.frames(32);
    assert!(app.find(last).is_some());
    assert!(app.find(FIRST).is_none());
    app.scroll("#conversation-markers", -1600.);
    app.frames(32);
    assert!(app.find(last).is_none());
    app.click(FIRST);
    app.frames(40);
    let top = app.bounds("#transcript").y;
    let prompt = app.bounds(r#""Question number 0""#);
    assert!((prompt.y - top).abs() < 85., "{prompt:?} vs {top}");
    let at = middle(app.bounds(FIRST));
    right_click_at(&mut app.ui, at);
    app.frames(22);
    app.click(r#"role:menuitem "Bookmark message""#);
    app.frames(22);
    let marked = r#"role:button "Bookmarked message 1""#;
    hover(
        &mut app,
        marked,
        "Result 0: all checks passed.\nQuestion number 0",
    );
    capture(&mut app, "rail-dense", 1024, 720);
    let at = middle(app.bounds(marked));
    right_click_at(&mut app.ui, at);
    app.frames(22);
    app.click(r#"role:menuitem "Remove bookmark""#);
    app.frames(22);
    assert!(app.find(FIRST).is_some());
    assert_eq!(requests.get(), 0);
    assert_eq!(app.error(), None);
}

#[test]
fn local_clear_commands_drop_only_the_current_views_bookmarks_and_keep_new_rows() {
    for (command, running) in [("/cls", false), ("/clear-view", true)] {
        let root = tempfile::tempdir().unwrap();
        let (mut app, mut s, calls) = window(root.path());
        s["j"]["running"] = json!(running);
        s["j"]["earlier"] = json!(true);
        s["j"]["capabilities"] = json!([
            "bounded_history_v1",
            "queued_prompt_fifo_v1",
            "runtime_commands"
        ]);
        s["j"]["rows"] = json!([
            {"id":"same","role":"user","text":"Before local clear"},
            {"id":"local:2:1","role":"user","text":"Temporary row"},
            {"id":"stream:reply","role":"assistant","text":"Already read"}
        ]);
        show(&app, &s);
        pin(&mut app, FIRST);
        pin(&mut app, r#"role:button "Message 2""#);
        let mut other = s.clone();
        other["token"] = json!("other-2");
        other["bookmark_key"] = json!("second-host:alpha");
        other["j"]["rows"] = json!([{"id":"same","role":"user","text":"Other host"}]);
        show(&app, &other);
        pin(&mut app, FIRST);
        show(&app, &s);
        assert!(app.tree().contains("Bookmarked message 1"));
        assert!(app.tree().contains("Bookmarked message 2"));
        app.fill("#draft", command);
        app.frames(8);
        if running {
            app.click("#send");
        } else {
            app.keys("Enter");
        }
        app.frames(24);
        let tree = app.tree();
        assert_eq!(calls.get(), 0, "{tree}");
        assert!(
            !tree.contains("Before local clear") && !tree.contains("Already read"),
            "{tree}"
        );
        assert!(!tree.contains("Bookmarked message"));
        assert!(app.find(FIRST).is_none());
        let temp = app.host.shared("chat.jcode.temporary_marks", Value::Nil);
        assert!(!temp.get().to_json().contains("local:2:1"));

        // A late history page or stream-to-history ID transition must not
        // revive cleared rows. New messages can still be read and bookmarked.
        s["j"]["running"] = json!(false);
        s["j"]["rows"][2]["id"] = json!("reply");
        let rows = s["j"]["rows"].as_array_mut().unwrap();
        rows.insert(0, json!({"id":"old","role":"user","text":"Even older"}));
        rows.push(json!({"id":"new","role":"user","text":"After local clear"}));
        show(&app, &s);
        assert!(app.tree().contains("After local clear"));
        assert!(!app.tree().contains("Even older"));
        assert!(app.find(FIRST).is_some());
        assert!(app.host.run_command("jcode.previous"));
        assert!(app.host.run_command("jcode.previous"));
        app.frames(8);
        assert_eq!(calls.get(), 0);
        pin(&mut app, FIRST);
        show(&app, &other);
        assert!(app.tree().contains("Other host"));
        assert!(app.tree().contains("Bookmarked message 1"));
        show(&app, &s);
        assert!(!app.tree().contains("Before local clear"));
        assert!(app.tree().contains("Bookmarked message 1"));
        if running {
            assert!(app.host.run_command("history"));
            app.frames(16);
            assert_eq!(calls.get(), 0);
        } else {
            s["token"] = json!("fresh-3");
            show(&app, &s);
        }
        assert!(app.tree().contains("Before local clear"));
        assert!(!app.tree().contains("Bookmarked message 2"));
        assert!(app.tree().contains("Bookmarked message 5"));
        // /clear is a different command. This fake host never acknowledges
        // it, so neither the transcript nor its bookmark may change locally.
        app.fill("#draft", "/clear");
        app.click("#send");
        app.frames(8);
        assert!(app.tree().contains("Before local clear"));
        assert!(app.tree().contains("Bookmarked message 5"));
        assert_eq!(app.error(), None);
    }
}
