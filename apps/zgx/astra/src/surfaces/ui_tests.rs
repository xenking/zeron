//! The synthetic reply travels through the production Express compiler,
//! applet projection and Zeron transcript. No live profile or server.
use super::*;
use jcode_applet_types::compile_express;

const REPORT: &str = r#"root = Card("Draft isolation", [
    Text("3 checks passed · 1 file changed", {"style":"caption"}),
    Tabs("section", [
        Tab("checks", "Checks", [
            ListItem("Drafts", {"subtitle":"Each tab has its own text, file and folder.", "meta":"3.2s", "leading":Icon("check-circle", {"tone":"success"})}),
            ListItem("Reverse replies", {"subtitle":"B stays focused when A arrives last.", "meta":"4.6s", "leading":Icon("check-circle", {"tone":"success"})}),
            ListItem("Reconnect", {"subtitle":"Both panels restore without resending.", "meta":"1.2s", "leading":Icon("check-circle", {"tone":"success"})})
        ]),
        Tab("changes", "Changes", [
            Text("desktop.rs"), Code("@@ -19 +19 @@\n- tab.host == host && tab.target == target\n+ tab.host == host && tab.key() == key", {"language":"diff"})
        ]),
        Tab("time", "Timing", [
            Progress(0.833, "Tools · 25s"), Progress(0.367, "Reviewer · 11s"), Progress(0.167, "Model · 5s"),
            Text("Overlapping work is counted once in elapsed time.", {"style":"caption","tone":"dim"})
        ])
    ]),
    Input("note", "What should change?", {"multiline":true}),
    Button("Request changes", "review.request_changes", {"key":"changes"}),
    Button("Accept", "review.approve", {"key":"accept","variant":"primary"})
])"#;

fn publish(app: &mut TestApp, state: &Json) {
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(30);
    assert_eq!(app.error(), None);
}

fn report(app: &mut TestApp, source: &str, read_only: bool) -> Json {
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    let view = compile_express(source).unwrap();
    let snapshot = serde_json::from_value(json!({"instances":[{
        "id":"review","applet":"jcode.agent",
        "scope":{"kind":"session","session_id":"current"},
        "placement":{"kind":"inline","session_id":"current","anchor":{"kind":"tool_call","call_id":"key"}},
        "document":{"title":"Draft isolation","revision":7,"view":view}
    }]})).unwrap();
    let mut session = crate::surfaces::Session::default();
    state["name"] = json!("This Mac");
    state["draft"]["text"] = json!("");
    state["tabs"][0]["title"] = json!("Fix draft isolation");
    state["tabs"][0]["cwd"] = json!("/fixture/zeron");
    state["workspace"]["cwd"] = json!("/fixture/zeron");
    state["folders"]["roots"][0]["name"] = json!("zeron");
    state["folders"]["roots"][0]["path"] = json!("/fixture/zeron");
    state["folders"]["roots"][0]["branch"] = json!("xk/zeron-jcode-macos");
    let j = &mut state["j"];
    j["read_only"] = json!(read_only);
    j["capabilities"]
        .as_array_mut()
        .unwrap()
        .push(json!("transcribe_v1"));
    j["working_dir"] = json!("/fixture/zeron");
    j["catalog"][0]["title"] = json!("Fix draft isolation");
    for i in 0..=2 {
        j["catalog"][i]["working_dir"] = json!("/fixture/zeron");
    }
    j["rows"] = json!([
        {"id":"summary-request","role":"user","text":"Summarize the draft fix. Include the tests, the change and anything I should verify."},
        {"id":"summary-answer","role":"assistant","text":"Drafts now keep their own identity until the server assigns a session. The first test failed, then passed after the fix."},
        {"id":"tool:key","role":"tool","detail":{"name":"applet","complete":true},"text":"Raw applet row"}
    ]);
    j["surfaces"] = json!(session.replace("current", snapshot, Some("summary-answer"), read_only));
    publish(app, &state);
    state
}

#[test]
fn a_card_outside_the_loaded_page_waits_for_its_original_anchor() {
    let (Shell { mut app, actions }, _) = header::populated(1240.);
    let mut state = report(&mut app, REPORT, false);
    let original = state["j"]["rows"].clone();
    let tail = json!([{"id":"later","role":"assistant","text":"The next answer"}]);
    let expand = r#"role:button "Expand report""#;
    assert!(app.find(expand).is_some());
    state["j"]["rows"] = tail.clone();
    publish(&mut app, &state);
    assert!(app.texts().join("\n").contains("The next answer"));
    assert!(app.find(expand).is_none());

    state["j"]["rows"] = original;
    publish(&mut app, &state);
    assert!(app.find(expand).is_some());
    state["j"]["surfaces"][0]["anchor"] = json!({"kind":"after_message","message_id":"earlier"});
    state["j"]["rows"] = tail;
    publish(&mut app, &state);
    assert!(app.find(expand).is_none());
    state["j"]["rows"].as_array_mut().unwrap().insert(
        0,
        json!({"id":"stream:earlier","role":"assistant","text":"The original answer"}),
    );
    publish(&mut app, &state);
    assert!(app.find(expand).is_some());
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|a| a["arg"]["kind"] == "surface")
    );
}

#[test]
fn inline_report_and_expanded_view_share_state_without_sending_on_render() {
    let (Shell { mut app, actions }, _) = header::populated(1350.);
    let state = report(&mut app, REPORT, false);
    let sent = || {
        actions
            .borrow()
            .iter()
            .filter(|a| a["arg"]["kind"] == "surface")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(app.texts().join("\n").contains("Draft isolation"));
    assert!(!app.texts().join("\n").contains("Raw applet row"));
    capture(&mut app, "surface-inline", 1350, HEIGHT as u32);
    app.click(r#"role:tab "Changes""#);
    app.frames(14);
    assert_eq!(app.error(), None);
    assert!(app.texts().join("\n").contains("desktop.rs"));
    capture(&mut app, "surface-diff", 1350, HEIGHT as u32);
    app.click(r#"role:tab "Timing""#);
    app.frames(12);
    assert!(app.texts().join("\n").contains("Tools · 25s"));
    app.click(r#"role:button "Expand report""#);
    app.frames(25);
    assert_eq!(app.error(), None);
    capture(&mut app, "surface-expanded", 1350, HEIGHT as u32);
    app.click(r#"role:button "Close report""#);
    app.frames(20);
    app.click(r#"role:button "Request changes""#);
    app.frames(12);
    assert!(sent().is_empty());
    app.type_text(
        r#"role:textbox "What should change?""#,
        "Keep the existing draft",
    );
    assert!(app.find(r#"role:button "Dictate feedback""#).is_some());
    capture(&mut app, "surface-comment", 1350, HEIGHT as u32);
    app.click(r#"role:button "Request changes""#);
    app.frames(10);
    let sent = sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["arg"]["values"],
        json!({"section":"time","note":"Keep the existing draft"})
    );
    assert_eq!(sent[0]["arg"]["card"], state["j"]["surfaces"][0]["id"]);
    assert_eq!(sent[0]["arg"]["session"], "current");
    assert_eq!(sent[0]["arg"]["revision"], "7");
    assert_eq!(sent[0]["token"], state["token"]);
}

#[test]
fn review_in_an_action_row_collects_the_note_before_dispatch() {
    let (Shell { mut app, actions }, _) = header::populated(1050.);
    let mut state = report(
        &mut app,
        r#"root = Card("Review", [
        Tabs("section", [Tab("checks","Checks",[Text("Two checks passed")]), Tab("changes","Changes",[Text("draft.rs")])]),
        Input("note","Optional note",{"multiline":true}),
        Stack([Button("Request changes","review.request_changes"),Button("Approve","review.approve")],{"direction":"horizontal"})
    ])"#,
        false,
    );
    let card = &mut state["j"]["surfaces"][0];
    card["id"] = json!("review-with-empty-state");
    card["view"]["children"][1]["value"] = json!("");
    publish(&mut app, &state);
    let change = r#"role:button "Request changes""#;
    let field = r#"role:textbox "Optional note""#;
    assert!(app.find(field).is_none());
    app.click(r#"role:tab "Changes""#);
    app.frames(12);
    app.click(change);
    app.frames(12);
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "surface")
    );
    app.type_text(field, "Add coverage");
    app.click(change);
    app.frames(12);
    let calls = actions.borrow();
    let mut submitted = calls.iter().filter(|e| e["arg"]["kind"] == "surface");
    assert_eq!(
        submitted.next().unwrap()["arg"]["values"],
        json!({"section":"changes","note":"Add coverage"})
    );
    assert!(submitted.next().is_none());
}

#[test]
fn dictation_goes_only_into_the_mounted_note_and_never_submits_it() {
    let (Shell { mut app, actions }, _) = header::populated(1100.);
    let mut state = report(&mut app, REPORT, false);
    state["draft"]["text"] = json!("Unrelated draft");
    publish(&mut app, &state);
    app.click(r#"role:button "Request changes""#);
    app.frames(12);
    app.type_text(r#"role:textbox "What should change?""#, "Typed");
    // shell() records UI intents in memory. No recorder or transcription
    // provider is connected. Publish a synthetic result to the same field.
    app.click(r#"role:button "Dictate feedback""#);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "voice" && e["arg"]["action"] == "record")
    );
    state["recording"] = json!(true);
    publish(&mut app, &state);
    app.click(r#"role:button "Request changes""#);
    app.click(r#"role:button "Finish dictation""#);
    state["recording"] = json!(false);
    state["j"]["transcript_id"] = json!(1);
    state["j"]["transcript"] = json!("and spoken");
    publish(&mut app, &state);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "dismiss_transcript")
    );
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "surface" || e["op"] == "send")
    );
    state["j"]["transcript"] = Json::Null;
    publish(&mut app, &state);
    assert_eq!(app.text("#draft"), "Unrelated draft");
    app.click(r#"role:button "Request changes""#);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "surface"
                && e["arg"]["values"]["note"] == "Typed and spoken")
    );
}

#[test]
fn live_review_previews_revised_words_and_respects_a_new_keyboard_focus() {
    let (Shell { mut app, actions }, _) = header::populated(1100.);
    crate::ui_tests::prepare_text(&mut app, 1100, HEIGHT as u32);
    let mut state = report(&mut app, REPORT, false);
    state["voice_live"] = json!(true);
    state["draft"]["text"] = json!("Unrelated draft");
    publish(&mut app, &state);
    app.click(r#"role:button "Request changes""#);
    app.frames(12);
    let field = r#"role:textbox "What should change?""#;
    app.click(r#"role:button "Dictate feedback""#);
    state["recording"] = json!(true);
    publish(&mut app, &state);
    let editor = app.ui.focused_editor().unwrap();
    assert_eq!(app.find(field), Some(editor.node));
    let key = actions
        .borrow()
        .iter()
        .find(|e| e["op"] == "voice")
        .unwrap()["arg"]["field"]
        .clone();
    let signal = app.host.shared("astra.voice", Value::Nil);
    for text in [
        "",
        "Keep",
        "Keep the cursor in the comment field",
        "Follow the pronunciation.\nKeep the cursor here.",
        "Keep the cursor in the comment field",
    ] {
        let sample = json!({"token":state["token"],"field":key,"voice_partial":text,
            "voice_levels":[0.2,0.7,1.,0.6,0.2,0.,0.1,0.1,0.4,0.7,0.9,0.8,0.5,0.3,0.6,0.7,0.15,0.,0.25,0.6,0.15]});
        signal.set(Value::from_json(&sample.to_string()).unwrap());
        app.frames(15);
        if !text.is_empty() {
            assert_eq!(editor.editor.borrow().preedit().unwrap().text, text);
        }
        let wave = app.bounds("#voice-wave");
        let caret = editor.input_method_area();
        assert!(
            (4.0..=10.).contains(&(wave.x - caret.x)),
            "{text} {wave:?} {caret:?}"
        );
        assert!(
            (wave.y + wave.height / 2. - caret.y - caret.height / 2.).abs() < 1.5,
            "{text} {wave:?} {caret:?}"
        );
        if text.contains('\n') {
            capture(&mut app, "voice-63-wrap", 1100, HEIGHT as u32);
        }
        assert!(editor.value().get().is_empty());
    }
    capture(&mut app, "voice-63-report", 1100, HEIGHT as u32);
    app.click(r#"role:button "Finish dictation""#);
    state["recording"] = json!(false);
    state["j"]["transcribing"] = json!(true);
    publish(&mut app, &state);
    capture(&mut app, "voice-63-report-wait", 1100, HEIGHT as u32);
    app.click("#draft");
    let draft = app.ui.focused_editor().unwrap();
    assert_ne!(draft.node, editor.node);
    assert!(editor.editor.borrow().preedit().is_none());
    state["j"]["transcribing"] = json!(false);
    state["j"]["transcript_id"] = json!(1);
    state["j"]["transcript"] = json!("Keep the cursor in the comment field.");
    publish(&mut app, &state);
    assert_eq!(app.ui.focused_editor().unwrap().node, draft.node);
    assert_eq!(draft.value().get(), "Unrelated draft");
    assert_eq!(
        editor.value().get(),
        "Keep the cursor in the comment field."
    );
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| e["op"] == "send" || e["arg"]["kind"] == "surface")
    );
}

#[test]
fn readonly_and_sensitive_fields_offer_no_microphone() {
    let (Shell { mut app, actions }, _) = header::populated(1024.);
    let _ = report(&mut app, r#"root = Input("note", "Notes")"#, true);
    assert!(app.find(r#"role:button "Pin report""#).is_none());
    assert!(app.find(r#"role:button "Dictate feedback""#).is_none());
    let _ = report(
        &mut app,
        r#"root = Input("api_key", "Enter an API key")"#,
        false,
    );
    assert!(app.find(r#"role:button "Dictate feedback""#).is_none());
    assert!(app.texts().join("\n").contains("Sensitive fields"));
    assert!(!actions.borrow().iter().any(|e| e["op"] == "voice"));
}

#[test]
fn feedback_draft_is_scoped_to_the_card_and_its_current_tab() {
    let (Shell { mut app, actions }, _) = header::populated(1024.);
    let state = report(&mut app, REPORT, false);
    let note = r#"role:textbox "What should change?""#;
    let open = r#"role:button "Request changes""#;
    app.click(open);
    app.frames(12);
    app.fill(note, "Keep this comment");
    let mut other = state.clone();
    other["token"] = json!("other");
    other["j"]["session_id"] = json!("restore");
    other["j"]["surfaces"][0]["id"] = json!("second-card");
    publish(&mut app, &other);
    assert!(app.find(note).is_none());
    app.click(open);
    app.frames(12);
    assert_eq!(app.text(note), "What should change?");
    app.fill(note, "Other tab");
    publish(&mut app, &state);
    assert_eq!(app.text(note), "Keep this comment");
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|a| a["arg"]["kind"] == "surface")
    );
    let mut revised = state.clone();
    revised["j"]["surfaces"][0]["id"] = json!("revised");
    revised["j"]["surfaces"][0]["revision"] = json!("8");
    publish(&mut app, &revised);
    assert!(app.find(note).is_none());
    app.click(open);
    app.frames(12);
    assert_eq!(app.text(note), "What should change?");
}

#[test]
fn pinned_report_keeps_one_editor_and_one_submission_in_wide_and_narrow_windows() {
    for width in [1350., 760.] {
        let (Shell { mut app, actions }, _) = header::populated(width);
        let mut state = report(&mut app, REPORT, false);
        state["draft"]["text"] = json!("My chat draft");
        publish(&mut app, &state);
        let changes = r#"role:button "Request changes""#;
        let note = r#"role:textbox "What should change?""#;
        let pin = r#"role:button "Pin report""#;
        app.click(r#"role:tab "Timing""#);
        app.frames(10);
        app.click(changes);
        app.frames(12);
        app.fill(note, "Keep the draft");
        app.click(pin);
        app.frames(50);
        assert_eq!(app.error(), None);
        let side = app.bounds("#pinned-surface");
        let draft = app.bounds("#draft");
        let submit = app.bounds(changes);
        assert!(
            side.y + side.height <= draft.y && side.x >= 0. && side.x + side.width <= width,
            "{width} {side:?} {draft:?}"
        );
        assert!(
            submit.x >= side.x
                && submit.x + submit.width <= width
                && submit.y + submit.height < HEIGHT,
            "{width} {side:?} {submit:?}"
        );
        assert!(app.find(pin).is_none());
        assert_eq!(
            app.tree()
                .matches("textbox \"What should change?\"")
                .count(),
            1
        );
        assert_eq!(app.text(note), "Keep the draft");
        assert!(app.texts().join("\n").contains("Tools · 25s"));
        app.click(r#"role:tab "Checks""#);
        app.frames(12);
        app.fill(note, "Cover the retry");
        app.click("#fold-report");
        app.frames(12);
        assert!(app.bounds("#report-dock").height < 50.);
        app.click("#unfold-report");
        app.frames(12);
        assert_eq!(app.text(note), "Cover the retry");
        capture(
            &mut app,
            &format!("surface-pinned-{}", width as u32),
            width as u32,
            HEIGHT as u32,
        );
        app.click(r#"role:button "Return report to chat""#);
        app.frames(45);
        assert!(app.find("#pinned-surface").is_none());
        assert_eq!(app.text(note), "Cover the retry");
        assert_eq!(app.text("#draft"), "My chat draft");
        app.click(pin);
        app.frames(45);
        assert!(
            !actions
                .borrow()
                .iter()
                .any(|a| a["arg"]["kind"] == "surface")
        );
        app.double_click(changes);
        app.frames(10);
        // Closing the inspector while a reply is in flight must not re-arm it.
        app.click(r#"role:button "Return report to chat""#);
        app.frames(45);
        assert!(app.find("#pinned-surface").is_none());
        app.click(changes);
        let calls = actions.borrow();
        let mut sent = calls.iter().filter(|a| a["arg"]["kind"] == "surface");
        let action = sent.next().unwrap();
        assert_eq!(
            action["arg"]["values"],
            json!({"note":"Cover the retry","section":"checks"})
        );
        assert_eq!(action["arg"]["card"], state["j"]["surfaces"][0]["id"]);
        assert!(sent.next().is_none());
        drop(calls);
        // A local rejection keeps the existing revision available for edits.
        state["notice"] = json!("Harness is busy or offline");
        publish(&mut app, &state);
        app.click(pin);
        app.frames(45);
        assert_eq!(app.text(note), "Cover the retry");
        assert!(app.find("#pinned-surface").is_some());
        state["notice"] = json!("");
        state["j"]["surfaces"][0]["id"] = json!("new-token");
        state["j"]["surfaces"][0]["revision"] = json!("8");
        publish(&mut app, &state);
        assert!(app.find("#pinned-surface").is_none() && app.find(note).is_none());
    }
}

#[test]
fn pinned_report_survives_virtualization_and_closes_on_owner_change() {
    let (Shell { mut app, actions }, _) = header::populated(1350.);
    let source = REPORT.replace(
        "Tab(\"checks\", \"Checks\", [",
        &format!(
            "Tab(\"checks\", \"Checks\", [{}",
            "Text(\"A passing check\"),".repeat(25)
        ),
    );
    let state = report(&mut app, &source, false);
    let note = r#"role:textbox "What should change?""#;
    let pin = r#"role:button "Pin report""#;
    let body = format!(
        "#surface-body-{}",
        state["j"]["surfaces"][0]["id"].as_str().unwrap()
    );
    let position = |app: &mut TestApp| {
        let scroll = app.find(&body).unwrap();
        app.ui.scroll_report(scroll).unwrap().0
    };
    app.scroll(&body, 175.);
    app.frames(24);
    let before = position(&mut app);
    assert!(before > 60.);
    app.click(pin);
    app.frames(48);
    let mut later = state.clone();
    later["j"]["rows"] = json!([{"id":"later","role":"assistant","text":"Next answer"}]);
    publish(&mut app, &later);
    assert!(app.find("#surface-back").is_none());
    app.click(r#"role:button "Request changes""#);
    app.frames(12);
    app.fill(note, "Working note");
    publish(&mut app, &state);
    app.click("#surface-back");
    app.frames(48);
    assert_eq!(app.text(note), "Working note");
    let after = position(&mut app);
    assert!((before - after).abs() < 2., "{before} -> {after}");
    app.click(pin);
    app.frames(48);
    publish(&mut app, &later);
    app.fill(note, "While away");
    assert!(app.host.run_command("dismiss"));
    app.frames(48);
    assert!(app.find("#pinned-surface").is_none());
    publish(&mut app, &state);
    assert_eq!(app.text(note), "While away");
    app.click(pin);
    app.frames(48);
    assert!(app.host.run_command("cache"));
    app.frames(40);
    assert!(app.find("#session-action").is_some() && app.find("#pinned-surface").is_none());
    assert!(app.host.run_command("dismiss"));
    app.frames(48);
    app.click(pin);
    app.frames(48);
    let mut other = state.clone();
    other["token"] = json!("other");
    other["j"]["session_id"] = json!("restore");
    publish(&mut app, &other);
    assert!(app.find("#pinned-surface").is_none() && app.find(note).is_none());
    publish(&mut app, &state);
    assert_eq!(app.text(note), "While away");
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|a| a["arg"]["kind"] == "surface")
    );
}

#[test]
fn task_table_tracks_only_this_sessions_live_tasks() {
    let (Shell { mut app, .. }, _) = header::populated(1024.);
    let mut state = report(&mut app, r#"root = TaskTable("Deployment")"#, false);
    state["j"]["todos"] = json!({"todos":[{"content":"First task","status":"underway"}]});
    publish(&mut app, &state);
    assert!(app.texts().join("\n").contains("First task"));
    state["j"]["todos"] = json!({"todos":[{"content":"Next task","status":"completed"}]});
    publish(&mut app, &state);
    assert!(app.texts().join("\n").contains("Next task"));
    assert!(!app.texts().join("\n").contains("First task"));
}

const MATRIX: &str = r#"root = Card("Draft isolation", [
    Text("Choose where to repeat the checks.", {"style":"caption"}),
    Grid([
        Stack([Text("Checks",{"tone":"dim","style":"caption"}),Text("12 passed",{"tone":"success","style":"title"}),Progress(1,null)],{"gap":"xs"}),
        Stack([Text("Duration",{"tone":"dim","style":"caption"}),Text("4.6 s",{"style":"title"}),Progress(0.46,null)],{"gap":"xs"}),
        Stack([Text("Coverage",{"tone":"dim","style":"caption"}),Text("88%",{"style":"title"}),Progress(0.88,null)],{"gap":"xs"})
    ],{"min_column_width":165, "gap":"lg"}),
    Divider(),
    Select("targets", [{"label":"macOS","value":"mac"},{"label":"Linux","value":"linux"},{"label":"Windows","value":"win"}],
        {"field":{"label":"Platforms","mode":"multiple","default":["mac"],"required":true}}),
    Stack([Toggle("Include logs","logs"),Chip("Local only",{"tone":"dim"})],{"direction":"horizontal","align":"between"}),
    Button("Run checks","checks.run",{"variant":"primary","key":"run"})
])"#;

#[test]
fn grid_wraps_in_chat_and_multi_selection_survives_expansion() {
    for width in [1350., 800.] {
        let (Shell { mut app, actions }, _) = header::populated(width);
        let state = report(&mut app, MATRIX, false);
        let sent = || {
            actions
                .borrow()
                .iter()
                .filter(|a| a["arg"]["kind"] == "surface")
                .cloned()
                .collect::<Vec<_>>()
        };
        let first = app.bounds(r#""12 passed""#);
        let last = app.bounds(r#""88%""#);
        if width > 1000. {
            assert!(
                (first.y - last.y).abs() < 1. && first.x < last.x,
                "{first:?} {last:?}"
            );
        } else {
            assert!(last.y > first.y, "{first:?} {last:?}");
        }
        app.click(r#"role:checkbox "macOS""#);
        app.click(r#"role:button "Run checks""#);
        app.frames(10);
        assert!(sent().is_empty());
        assert!(app.texts().join("\n").contains("Platforms · Required"));
        app.click(r#"role:checkbox "macOS""#);
        app.click(r#"role:checkbox "Windows""#);
        app.click(r#"role:checkbox "Windows""#);
        app.frames(18);
        assert!(!app.texts().join("\n").contains("Platforms · Required"));
        app.click(r#"role:button "Expand report""#);
        app.frames(18);
        assert_eq!(app.error(), None);
        app.click(r#"#expanded-surface >> role:checkbox "Linux""#);
        app.click(r#"#expanded-surface >> role:switch "Include logs""#);
        app.frames(15);
        let close = app.bounds(r#"role:button "Close report""#);
        assert!(close.x + close.width < width, "{width} {close:?}");
        if width < 1000. {
            capture(&mut app, "surface-grid-modal", width as u32, HEIGHT as u32);
        }
        app.click(r#"role:button "Close report""#);
        app.frames(18);
        capture(
            &mut app,
            &format!("surface-grid-{}", width as u32),
            width as u32,
            HEIGHT as u32,
        );
        assert!(sent().is_empty());
        app.click(r#"role:button "Run checks""#);
        let sent = sent();
        assert_eq!(sent.len(), 1, "{width}");
        assert_eq!(
            sent[0]["arg"]["values"],
            json!({"targets":["mac","linux"],"logs":true}),
            "{width}"
        );
        assert_eq!(sent[0]["arg"]["card"], state["j"]["surfaces"][0]["id"]);
    }
}

#[test]
fn numeric_validation_is_local_and_optional_dropdown_can_be_cleared() {
    let (Shell { mut app, actions }, _) = header::populated(900.);
    report(
        &mut app,
        r#"root = Card("Draft isolation", [
        Stack([
            Input("runs", "Count", {"field":{"label":"Repeat checks","mode":"number","min":1,"max":5,"required":true}}),
            Select("branch",[{"label":"Current branch","value":"local"},{"label":"Upstream","value":"origin"}],
                {"field":{"label":"Compare with","mode":"dropdown","default":"local"}})
        ],{"direction":"horizontal","gap":"md"}),
        Input("reason","Reason",{"multiline":true,"field":{"label":"Review note","min_length":3}}),
        Button("Run tests","run",{"variant":"primary"})
    ])"#,
        false,
    );
    let field = r#"role:textbox "Repeat checks *""#;
    assert!(app.find(field).is_some(), "{}", app.tree());
    app.fill(field, "9");
    app.click(r#"role:button "Run tests""#);
    app.frames(10);
    assert_eq!(app.error(), None);
    assert!(app.texts().join("\n").contains("Repeat checks · Maximum 5"));
    assert_eq!(app.tree().matches("button \"Dictate feedback\"").count(), 1);
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|a| a["arg"]["kind"] == "surface")
    );
    app.fill(field, "3");
    app.frames(12);
    assert!(!app.texts().join("\n").contains("Repeat checks · Maximum 5"));
    app.click(r#"role:button "Compare with""#);
    app.frames(10);
    app.click(r#"#select-option-2"#);
    app.frames(10);
    assert!(app.texts().join("\n").contains("Upstream"));
    capture(&mut app, "surface-fields", 900, HEIGHT as u32);
    app.click(r#"role:button "Clear selection""#);
    app.click(r#"role:button "Run tests""#);
    app.frames(12);
    assert_eq!(app.error(), None);
    let got = actions.borrow();
    let answer = got.iter().find(|a| a["arg"]["kind"] == "surface").unwrap();
    assert_eq!(
        answer["arg"]["values"],
        json!({"runs":3,"reason":"","branch":null})
    );
}

#[test]
fn narrow_table_and_scroll_region_do_not_push_footer_out_of_view() {
    let (Shell { mut app, actions }, _) = header::populated(760.);
    report(
        &mut app,
        r#"root = Card("Draft isolation", [
        Table(["Check","Attempts","Result","Platform","Duration"],[
          ["Replies","2","Passed","macOS","4.6s"],["Drafts","1","Passed","Linux","3.2s"]
        ]),
        Scroll([
            ListItem("First attempt",{"subtitle":"Several tabs received results in the opposite order to their requests.","meta":"4.6s"}),
            ListItem("Retry",{"subtitle":"Focus stayed on the active tab through a full reconnect.","meta":"1.2s"}),
            ListItem("Final state",{"subtitle":"No prompt was replayed and no local draft was lost.","meta":"0.3s"})
        ],{"max_height":94}),
        Button("Keep changes","keep",{"variant":"primary"})
    ])"#,
        false,
    );
    let first = app.bounds(r#""First attempt""#);
    let last = app.bounds(r#""Final state""#);
    let button = app.bounds(r#"role:button "Keep changes""#);
    assert!(last.y > first.y + 90., "{first:?} {last:?}");
    assert!(button.y < 680. && button.x + button.width < 760.);
    app.scroll(r#""First attempt""#, 180.);
    app.frames(14);
    assert_eq!(app.error(), None);
    assert!(app.bounds(r#""Final state""#).y < last.y - 40.);
    assert_eq!(app.bounds(r#"role:button "Keep changes""#).y, button.y);
    let end = app.bounds(r#""Duration""#);
    let start = app.find(r#""Attempts""#).unwrap();
    zgx_script::driver::wheel(&mut app.ui, start, 240., 0., None);
    app.frames(12);
    let scrolled = app.bounds(r#""Duration""#);
    assert!(
        scrolled.x < end.x && scrolled.x + scrolled.width <= 720.,
        "{end:?} {scrolled:?}"
    );
    assert_eq!(app.bounds(r#"role:button "Keep changes""#).y, button.y);
    capture(&mut app, "surface-narrow", 760, HEIGHT as u32);
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|a| a["arg"]["kind"] == "surface")
    );
}

#[test]
fn list_row_sends_its_own_token_without_a_duplicate_button() {
    let (Shell { mut app, actions }, _) = header::populated(1050.);
    let state = report(
        &mut app,
        r#"root = Card("Draft isolation", [
        Text("3 checks passed · 1 file changed",{"style":"caption"}),
        List([
            ListItem("Separate drafts",{"key":"a","leading":Icon("check-circle",{"tone":"success"}),"subtitle":"Local drafts stay in their original tabs.","meta":"3.2s", "on_press":{"action":"inspect","args":{"test":"drafts"}}}),
            ListItem("Reverse replies",{"key":"b","leading":Icon("check-circle",{"tone":"success"}),"subtitle":"An older reply cannot move focus to the wrong tab.","meta":"4.6s","badges":["Retried"],"on_press":{"action":"inspect","args":{"test":"reverse"}}}),
            ListItem("Reconnect",{"meta":"1.2s","leading":Icon("check-circle",{"tone":"success"}),"subtitle":"Both panels restore without resending."})
        ])
    ])"#,
        false,
    );
    capture(&mut app, "surface-rows", 1050, HEIGHT as u32);
    let tree = app.tree();
    assert_eq!(
        tree.matches("button \"Reverse replies\"").count(),
        1,
        "{tree}"
    );
    assert!(app.find(r#"role:button "Reconnect""#).is_none());
    app.click(r#"role:button "Reverse replies""#);
    app.frames(12);
    assert_eq!(app.error(), None);
    let got = actions.borrow();
    let delivered: Vec<_> = got
        .iter()
        .filter(|a| a["arg"]["kind"] == "surface")
        .collect();
    assert_eq!(delivered.len(), 1);
    assert_eq!(
        delivered[0]["arg"]["control"],
        state["j"]["surfaces"][0]["view"]["children"][1]["children"][1]["control"]
    );
}

#[test]
fn token_counters_are_editable_without_exposing_credentials() {
    let (Shell { mut app, .. }, _) = header::populated(1120.);
    report(
        &mut app,
        r#"root = Card("Limits", [
            Input("max_tokens", "Max tokens", {"field":{"label":"Max tokens","mode":"number"}}),
            Input("token_count", "Token count"),
            Input("access_token", "Max tokens"),
            Input("authToken", "Token count"),
            Input("other", "Token count and API key")
        ])"#,
        false,
    );
    assert!(app.find(r#"role:textbox "Max tokens""#).is_some());
    assert!(app.find(r#"role:textbox "Token count""#).is_some());
    assert_eq!(app.tree().matches("button \"Dictate feedback\"").count(), 1);
    assert!(app.texts().join("\n").contains("Sensitive fields"));
}

fn review_snapshot(
    body: &str,
    change: &str,
    revision: u64,
    note: &str,
) -> jcode_applet_types::AgentApplets {
    let source = format!(r#"root = ReviewChange("Draft isolation", "{body}", "{change}")"#);
    serde_json::from_value(json!({"instances":[{
        "id":"review","applet":"jcode.agent",
        "scope":{"kind":"session","session_id":"current"},
        "placement":{"kind":"inline","session_id":"current","anchor":{"kind":"tool_call","call_id":"key"}},
        "document":{"title":"Draft isolation","revision":revision,"view":compile_express(&source).unwrap(),
            "state":{"note":note}}
    }]})).unwrap()
}

#[test]
fn review_change_retains_the_edit_and_caret_but_replies_to_the_fresh_control_once() {
    let (Shell { mut app, actions }, _) = header::populated(1160.);
    let mut state = report(&mut app, REPORT, false);
    let mut session = crate::surfaces::Session::default();
    let refresh =
        |app: &mut TestApp, state: &mut Json, session: &mut crate::surfaces::Session, body, rev| {
            state["j"]["surfaces"] = json!(session.replace(
                "current",
                review_snapshot(body, "change-42", rev, ""),
                None,
                false
            ));
            publish(app, state);
        };
    refresh(&mut app, &mut state, &mut session, "Running checks", 7);
    let note = r#"role:textbox "Optional note""#;
    let change = r#"role:button "Request changes""#;
    app.click(change);
    app.frames(10);
    app.fill(note, "Keep my drft");
    app.keys("ArrowLeft");
    app.keys("ArrowLeft");
    app.frames(8);
    let old = state["j"]["surfaces"][0].clone();
    refresh(&mut app, &mut state, &mut session, "Three checks passed", 8);
    assert!(app.texts().iter().any(|t| t == "Three checks passed"));
    assert_eq!(app.text(note), "Keep my drft");
    app.ui.dispatch(zgx::input::InputEvent::Text("a".into()));
    app.frames(15);
    assert_eq!(app.text(note), "Keep my draft");
    let fresh = state["j"]["surfaces"][0].clone();
    assert_ne!(old["id"], fresh["id"]);
    refresh(&mut app, &mut state, &mut session, "Three checks passed", 8);
    assert_eq!(app.text(note), "Keep my draft");
    assert_eq!(state["j"]["surfaces"][0], fresh);
    capture(&mut app, "express-live-revision", 1160, HEIGHT as u32);
    app.click(change);
    app.frames(15);
    publish(&mut app, &state);
    let events = actions.borrow();
    let mut replies = events.iter().filter(|e| e["arg"]["kind"] == "surface");
    let reply = &replies.next().unwrap()["arg"];
    assert_eq!(reply["card"], fresh["id"]);
    assert_eq!(reply["revision"], "8");
    assert_eq!(reply["control"], fresh["view"]["children"][3]["control"]);
    assert_eq!(reply["values"]["note"], "Keep my draft");
    assert!(replies.next().is_none());
}

#[test]
fn greeting_button_is_a_native_single_click_even_after_a_repeated_snapshot() {
    let (Shell { mut app, actions }, _) = header::populated(1120.);
    let state = report(
        &mut app,
        r#"root = GreetingButton("Continue", "hello", "reviewer")"#,
        false,
    );
    publish(&mut app, &state);
    let calls = || {
        actions
            .borrow()
            .iter()
            .filter(|e| e["arg"]["kind"] == "surface")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(calls().is_empty());
    app.click(r#"role:button "Continue""#);
    app.frames(12);
    publish(&mut app, &state);
    let sent = calls();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["arg"]["control"],
        state["j"]["surfaces"][0]["view"]["control"]
    );
}

#[test]
fn pinned_review_retains_unsent_input_across_progress_then_resets_on_a_new_change() {
    let (Shell { mut app, actions }, _) = header::populated(1350.);
    let mut state = report(&mut app, REPORT, false);
    let mut session = crate::surfaces::Session::default();
    let mut update = |state: &mut Json, body, id, revision| {
        state["j"]["surfaces"] = json!(session.replace(
            "current",
            review_snapshot(body, id, revision, ""),
            None,
            false
        ));
    };
    update(&mut state, "Before", "first", 1);
    publish(&mut app, &state);
    app.click(r#"role:button "Pin report""#);
    app.frames(50);
    app.click(r#"role:button "Request changes""#);
    app.frames(15);
    let note = r#"role:textbox "Optional note""#;
    app.fill(note, "Keep the draft.");
    let mut away = state.clone();
    away["j"]["rows"] = json!([{"id":"later","role":"assistant","text":"The next answer"}]);
    publish(&mut app, &away);
    assert!(app.find("#pinned-surface").is_some());
    update(&mut away, "Checked", "first", 2);
    publish(&mut app, &away);
    assert!(app.find("#pinned-surface").is_some());
    assert_eq!(app.text(note), "Keep the draft.");
    app.fill(note, "Review this.");
    update(&mut state, "Rechecked", "first", 3);
    publish(&mut app, &state);
    assert!(app.find("#pinned-surface").is_some());
    assert_eq!(app.text(note), "Review this.");
    app.click(r#"role:button "Return report to chat""#);
    app.frames(48);
    assert_eq!(app.text(note), "Review this.");
    update(&mut state, "New change", "second", 4);
    publish(&mut app, &state);
    assert!(app.find(note).is_none());
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "surface")
    );
}
