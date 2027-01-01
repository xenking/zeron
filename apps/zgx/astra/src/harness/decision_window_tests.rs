//! Exercise the real composer, including guarded replies and keyboard focus.
//! Native file and audio actions are captured without opening a device.
use super::{
    native::{publish, window},
    *,
};
use zgx_script::testing::TestApp;

fn request() -> Value {
    json!({
        "owner":"root","source":"root-4","stamp":"q","kind":"question",
        "id":"ask:release","revision":3,"requester":"Release manager","title":"Release",
        "blocked":false,"groupable":false,"fields":[],"choices":[],"images":[],
        "questions":[
            {"header":"Checks","question":"Checks: Which checks should I run?",
                "allow_other":true,"multi_select":true,
                "options":[{"label":"Unit tests (Recommended)","description":"Run the fast checks first."},
                    {"label":"Integration tests","description":"Exercise the local server and client together."},
                    {"label":"Accessibility","description":"Check focus order and keyboard navigation."}]},
            {"header":"Output","question":"Where should I save the report?",
                "allow_other":true,"multi_select":false,
                "options":[{"label":"This chat"},{"label":"Project files"},
                    {"label":"Release notes"},{"label":"Draft only"}]}
        ]
    })
}

fn click(app: &mut TestApp, target: &str) {
    app.click(target);
    app.frames(12);
    assert_eq!(app.error(), None);
}

fn keys(app: &mut TestApp, sequence: &[&str]) {
    for key in sequence {
        app.keys(key);
        app.frames(6);
        assert_eq!(app.error(), None);
    }
}

fn visible(app: &mut TestApp, id: &str) -> bool {
    app.find(id)
        .is_some_and(|node| app.ui.scene.borrow().layout_visible(node))
}

#[test]
fn inline_ask_owns_the_keyboard_until_the_message_and_its_selection_return() {
    window(|app, state, trace| {
        state["draft"]["text"] = json!("Keep this prompt");
        publish(app, state);
        click(app, "#draft");
        let editor = app.ui.focused_editor().unwrap();
        editor.set_selection(5, 9);
        state["j"]["decisions"] = json!([request()]);
        publish(app, state);
        assert!(app.find("#ask-tasks").is_none());
        for id in ["#draft", "#send", "#composer-toolbar"] {
            assert!(!visible(app, id), "{id} visible below an inline request");
        }
        assert!(app.host.run_command("shell.focus_composer"));
        assert!(app.host.run_command("shell.model_picker"));
        keys(app, &["i", "cmd+/"]);
        assert!(
            app.tree()
                .lines()
                .any(|l| l.contains("#ask-card") && l.contains("focused"))
        );
        assert!(
            !app.tree()
                .lines()
                .any(|l| l.contains(" dialog ") && !l.contains(" hidden"))
        );
        click(app, "#ask-collapse");
        for id in ["#draft", "#send", "#composer-toolbar"] {
            assert!(visible(app, id), "{id} not restored after collapse");
        }
        assert_eq!(app.ui.focused_editor().unwrap().selection(), (5, 9));
        assert_eq!(app.text("#draft"), "Keep this prompt");
        crate::ui_tests::capture(app, "review-collapsed", 1320, 846);
        click(app, "#decision-review");
        keys(app, &["Escape"]);
        assert_eq!(app.ui.focused_editor().unwrap().selection(), (5, 9));
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|e| matches!(e["op"].as_str(), Some("decision" | "send")))
        );
    });
}

fn vote(calls: &[Value]) -> &Value {
    assert!(!calls.iter().any(|e| e["op"] == "send"));
    let mut votes = calls
        .iter()
        .filter(|e| e["op"] == "decision" && e["arg"]["kind"] == "decide");
    let ask = votes.next().expect("Expected an explicit reply");
    assert!(votes.next().is_none());
    let vote = &ask["arg"]["votes"][0];
    serde_json::from_value::<Vote>(vote.clone()).unwrap();
    vote
}

#[test]
fn notes_other_review_and_edits_go_to_the_ordered_answers_only_once() {
    window(|app, state, trace| {
        state["j"]["decisions"] = json!([request()]);
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        state["draft"]["text"] = json!("Keep my draft");
        publish(app, state);
        assert!(app.find("#jcode-inspector").is_none());
        assert!(app.bounds("#ask-option-1-1").y < app.bounds("#ask-option-1-2").y);
        click(app, "#ask-option-1-3");
        click(app, "#ask-option-1-1");
        crate::ui_tests::capture(app, "ask-multi", 1320, 846);
        click(app, "#ask-comment-1-1");
        app.fill("#comment-q-1-1", "Skip slow tests");
        app.fill(r#"role:textbox "Other answer""#, "Check the CLI too");
        app.frames(6);
        crate::ui_tests::capture(app, "ask-notes", 1320, 846);
        click(app, "#ask-next");
        assert_eq!(
            app.bounds("#ask-option-2-1").y,
            app.bounds("#ask-option-2-2").y
        );
        click(app, "#ask-option-2-1");
        click(app, "#ask-option-2-4");
        crate::ui_tests::capture(app, "ask-grid", 1320, 846);
        click(app, "#ask-next");
        assert!(app.tree().contains("Skip slow tests"));
        crate::ui_tests::capture(app, "ask-review", 1320, 846);
        click(app, "#ask-review-row-1");
        assert_eq!(app.text("#comment-q-1-1"), "Skip slow tests");
        assert_eq!(app.text("#ask-other-1"), "Check the CLI too");
        let last = app.bounds("#ask-option-1-3");
        assert!(last.y + last.height <= app.bounds("#ask-reply-row").y);
        click(app, "#ask-option-1-3");
        click(app, "#ask-tab-3");
        click(app, "#ask-back");
        app.fill("#ask-other-2", "Save in a scratch file");
        click(app, "#ask-next");
        assert_eq!(app.text("#draft"), "Keep my draft");
        assert!(!trace.borrow().iter().any(|e| e["op"] == "decision"));
        click(app, "#submit-q");
        click(app, "#submit-q");
        let calls = trace.borrow();
        let sent = vote(&calls);
        assert_eq!(sent["revision"], 3);
        assert_eq!(
            sent["answers"],
            json!([
                {"selected":["Unit tests (Recommended)"],"comments":{"Unit tests (Recommended)":"Skip slow tests"},
                    "other":"Check the CLI too"},
                {"other":"Save in a scratch file"}
            ])
        );
    });
}

#[test]
fn keys_pick_move_review_and_submit_without_leaking_into_the_prompt() {
    window(|app, state, trace| {
        state["j"]["decisions"] = json!([request()]);
        publish(app, state);
        let empty = app.text("#draft");
        keys(app, &["2", "3", "2", "1", "Enter"]);
        assert!(app.find("#ask-option-2-1").is_some());
        keys(app, &["ArrowDown", "Enter"]);
        assert!(app.find("#ask-review").is_some());
        keys(app, &["ArrowUp", "ArrowUp", "Enter"]);
        assert!(app.find("#ask-option-1-1").is_some());
        keys(app, &["ArrowRight", "Tab", "Enter"]);
        assert_eq!(app.text("#draft"), empty);
        assert_eq!(
            vote(&trace.borrow())["answers"],
            json!([
                {"selected":["Unit tests (Recommended)","Accessibility"]},
                {"selected":["Project files"]}
            ])
        );
    });
}

#[test]
fn keyboard_editing_other_and_comments_escapes_back_to_the_composer() {
    window(|app, state, trace| {
        state["j"]["decisions"] = json!([request()]);
        publish(app, state);
        keys(app, &["ArrowDown", "n"]);
        type_in_reply(app, "Keep logs");
        keys(app, &["Escape", "ArrowDown", "ArrowDown", "Enter"]);
        assert!(
            app.tree()
                .lines()
                .any(|l| l.contains("#ask-other-1") && l.contains("focused"))
        );
        type_in_reply(app, "Only on the Mac");
        keys(app, &["Tab"]);
        assert!(app.find("#ask-option-2-1").is_some());
        keys(app, &["Escape"]);
        assert!(app.find("#ask-card").is_none());
        assert!(
            app.tree()
                .lines()
                .any(|l| l.contains("#draft") && l.contains("focused"))
        );
        assert!(!trace.borrow().iter().any(|e| e["op"] == "decision"));
        click(app, "#decision-review");
        click(app, "#ask-option-2-2");
        keys(app, &["Enter", "Enter"]);
        assert_eq!(
            vote(&trace.borrow())["answers"][0],
            json!({
                "selected":["Integration tests"],"comments":{"Integration tests":"Keep logs"},
                "other":"Only on the Mac"
            })
        );
    });
}

#[test]
fn other_enter_advances_only_for_an_active_photo_on_that_answer() {
    window(|app, state, trace| {
        let mut d = request();
        d["can_attach"] = json!(true);
        d["images"] = json!([
            {"id":"a","name":"option.png","question":1,"label":"Integration tests"},
            {"id":"b","name":"other.png","question":2}
        ]);
        state["j"]["decisions"] = json!([d]);
        publish(app, state);
        click(app, "#ask-option-1-2");
        click(app, "#ask-other-1");
        keys(app, &["Enter"]);
        assert!(app.find("#ask-other-1").is_some());

        click(app, "#ask-tab-2");
        click(app, "#ask-other-2");
        keys(app, &["Enter"]);
        assert!(app.find("#ask-review").is_some());
        assert!(app.tree().contains("Image attached"));

        click(app, "#ask-back");
        click(app, "#ask-option-2-1");
        click(app, "#ask-other-2");
        keys(app, &["Enter"]);
        assert!(app.find("#ask-other-2").is_some());
        assert!(app.tree().contains("Not included"));
        assert!(!trace.borrow().iter().any(|e| e["op"] == "decision"));
    });
}

#[test]
fn inline_other_and_comment_keep_caret_files_and_place_controls_at_the_right_edge() {
    use zgx_script::Value as Lua;
    fn contents(app: &mut TestApp, name: &str) -> String {
        let id = app.find(name).unwrap();
        app.ui
            .editor(id)
            .unwrap()
            .editor
            .borrow()
            .text()
            .to_string()
    }
    window(|app, state, trace| {
        app.host.async_action("astra.feedback_media", move |_| async {
            Ok(Lua::record([("svg", Lua::from(r##"<svg xmlns="http://www.w3.org/2000/svg" width="156" height="96"><rect width="156" height="96" fill="#25252e"/><path d="M20 24h98M20 48h60M20 72h80" stroke="#b79bea" stroke-width="6"/></svg>"##))]))
        });
        let mut d = request();
        d["can_attach"] = json!(true);
        d["reply_files"] = json!(true);
        state["j"]["decisions"] = json!([d]);
        state["j"]["capabilities"] = json!(["transcribe_v1", "reply_attachments_v1"]);
        state["draft"]["text"] = json!("Existing main draft");
        publish(app, state);
        click(app, "#ask-comment-1-2");
        let note = "#comment-q-1-2";
        let own = "#ask-other-1";
        let plus = "#ask-attach-1-other";
        let mic = "#dictate-answer-q-1";
        app.fill(own, "Compare  with the reference");
        app.frames(24);
        assert_eq!(
            contents(app, own),
            "Compare  with the reference",
            "{}",
            app.tree()
        );
        let a = app.bounds(plus);
        let b = app.bounds(mic);
        let box_ = app.bounds(own);
        assert!(
            a.x > box_.x + box_.width * 0.7 && a.x + a.width <= b.x + 1. && (a.y - b.y).abs() <= 1.,
            "plus={a:?}, mic={b:?}, input={box_:?}"
        );
        crate::ui_tests::capture(app, "19-inline-single", 1320, 846);
        app.fill(own,"An ordinary sentence without hard breaks should still move the two controls into a stack when the question is too narrow for all the words.");
        app.frames(32);
        let top = app.bounds(plus);
        let bottom = app.bounds(mic);
        assert!(
            (top.x - bottom.x).abs() <= 1. && top.y + top.height <= bottom.y + 1.,
            "wrapped: plus={top:?} mic={bottom:?}"
        );
        crate::ui_tests::capture(app, "19-inline-wrap", 1320, 846);
        app.fill(own, "Compare  with the reference");
        app.frames(32);
        assert!((app.bounds(plus).y - app.bounds(mic).y).abs() <= 1.);
        app.ui.focused_editor().unwrap().set_selection(8, 8);
        click(app, plus);
        assert_eq!(
            contents(app, own),
            "Compare  with the reference",
            "{}",
            app.tree()
        );
        let image = "b2aa050f1049479081662a22a333d833";
        let file = "868f04d0b7d8477685641762fd747a21";
        d["images"] =
            json!([{"id":image,"name":"layout.png","question":1,"inline":true,"mime":"image/png"}]);
        state["j"]["decisions"] = json!([d]);
        publish(app, state);
        app.frames(25);
        assert_eq!(
            contents(app, own),
            "Compare \u{fffc} with the reference",
            "{}",
            app.tree()
        );
        app.fill(note,"Check both the short input and a long comment.\nKeep the recording controls inside the field.");
        app.frames(32);
        let top = app.bounds("#ask-attach-1-2");
        let bottom = app.bounds("#record-q-1-2");
        assert!(
            top.x > app.bounds(note).x + app.bounds(note).width * 0.7
                && (top.x - bottom.x).abs() < 1.
                && top.y + top.height <= bottom.y + 1.,
            "plus={top:?} mic={bottom:?}"
        );
        click(app, "#ask-attach-1-2");
        d["images"].as_array_mut().unwrap().push(json!({"id":file,"name":"AGENTS.md","question":1,"label":"Integration tests","inline":true,"mime":"text/markdown"}));
        state["j"]["decisions"] = json!([d]);
        publish(app, state);
        app.frames(28);
        assert!(contents(app, note).contains("AGENTS.md"));
        assert!(!app.tree().contains("[#draft-"));
        crate::ui_tests::capture(app, "19-inline-comments", 1320, 846);
        app.ui.scene.borrow_mut().resize(740., 760.);
        app.frames(32);
        crate::ui_tests::capture(app, "19-inline-comments-narrow", 740, 760);
        assert!(!visible(app, "#draft"));
        click(app, "#ask-next");
        click(app, "#ask-option-2-1");
        click(app, "#ask-next");
        assert!(!app.tree().contains("[#draft-"));
        crate::ui_tests::capture(app, "19-inline-review", 740, 760);
        assert!(app.texts().iter().any(|s| s.contains("[layout.png]")));
        click(app, "#ask-review-row-1");
        assert_eq!(contents(app, own), "Compare \u{fffc} with the reference");
        assert!(contents(app, note).contains("AGENTS.md"));
        click(app, "#ask-tab-3");
        click(app, "#submit-q");
        let calls = trace.borrow();
        let answer = &vote(&calls)["answers"][0];
        assert_eq!(
            answer["other"],
            format!("Compare [#draft-{image}] with the reference")
        );
        assert!(
            answer["comments"]["Integration tests"]
                .as_str()
                .unwrap()
                .contains(&format!("[#draft-{file}]"))
        );
        assert!(calls.iter().all(|e| e["op"] != "send"));
    });
}

#[test]
fn compact_card_switches_to_stacked_options_and_retains_per_question_attachments() {
    window(|app, state, trace| {
        app.ui.scene.borrow_mut().resize(820., 740.);
        state["j"]["capabilities"] = json!(["transcribe_v1", "reply_attachments_v1"]);
        let mut d = request();
        d["can_attach"] = json!(true);
        state["j"]["decisions"] = json!([d]);
        publish(app, state);
        click(app, "#ask-option-1-2");
        click(app, "#ask-comment-1-2");
        click(app, "#ask-attach-1-2");
        d["images"] =
            json!([{"id":"f","name":"focus.png","question":1,"label":"Integration tests"}]);
        state["j"]["decisions"] = json!([d]);
        publish(app, state);
        click(app, "#ask-tab-2");
        assert!(app.bounds("#ask-option-2-1").y < app.bounds("#ask-option-2-2").y);
        assert!(app.tree().contains("focus.png"));
        assert!(app.bounds("#ask-other-2").width > 96.);
        let attach = app.bounds("#ask-attach-2-other");
        let discard = app.bounds("#ask-decline");
        let mic = app.bounds("#dictate-answer-q-2");
        assert!(attach.width > 0. && attach.x + attach.width <= mic.x + 1.);
        assert!(mic.width > 0. && mic.x + mic.width <= discard.x);
        crate::ui_tests::capture(app, "ask-narrow", 820, 740);
        click(app, "#ask-attach-2-other");
        click(app, "#ask-remove-f");
        let calls = trace.borrow();
        let images: Vec<_> = calls
            .iter()
            .filter(|e| e["op"] == "decision")
            .map(|e| &e["arg"])
            .collect();
        assert_eq!(images.len(), 3);
        assert_eq!(images[0]["label"], "Integration tests");
        assert_eq!(images[0]["question"], 1);
        assert!(images[1]["label"].is_null());
        assert_eq!(images[1]["question"], 2);
        assert_eq!(images[2]["image"], "f");
        assert!(
            images
                .iter()
                .all(|a| a["source"] == "root-4" && a["stamp"] == "q")
        );
    });
}

#[test]
fn collapse_resume_reorder_and_replacement_never_retarget_the_draft() {
    window(|app, state, trace| {
        let mut d = request();
        state["j"]["decisions"] = json!([d]);
        state["draft"]["text"] = json!("Private prompt");
        publish(app, state);
        click(app, "#ask-comment-1-1");
        app.fill("#comment-q-1-1", "Unit tests only");
        click(app, "#ask-tab-2");
        app.fill("#ask-other-2", "Keep local");
        click(app, "#ask-collapse");
        assert!(app.find("#ask-card").is_none());
        assert!(!app.tree().contains("Keep local"));
        assert_eq!(app.text("#draft"), "Private prompt");
        click(app, "#decision-review");
        assert_eq!(app.text("#ask-other-2"), "Keep local");
        d["revision"] = json!(4);
        d["stamp"] = json!("new");
        d["questions"][0]["options"]
            .as_array_mut()
            .unwrap()
            .swap(0, 2);
        state["j"]["decisions"] = json!([d]);
        publish(app, state);
        click(app, "#ask-tab-1");
        assert_eq!(app.text("#comment-new-1-3"), "Unit tests only");
        assert!(app.find("#comment-new-1-1").is_none());
        d["revision"] = json!(5);
        d["stamp"] = json!("changed");
        d["questions"][0]["question"] = json!("Which checks should I skip?");
        state["j"]["decisions"] = json!([d]);
        publish(app, state);
        assert!(!app.tree().contains("Unit tests only"));
        click(app, "#ask-tab-2");
        assert!(!app.tree().contains("Keep local"));
        click(app, "#ask-tab-3");
        click(app, "#submit-changed");
        let calls = trace.borrow();
        let sent = vote(&calls);
        assert_eq!(sent["stamp"], "changed");
        let parsed: Vote = serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(parsed.answers.unwrap(), vec![AskAnswer::default(); 2]);
    });
}

#[test]
fn overlapping_requests_cannot_steal_notes_or_turn_discard_into_an_answer() {
    window(|app, state, trace| {
        let first = request();
        let mut second = first.clone();
        second["stamp"] = json!("worker");
        second["id"] = json!("ask:other");
        second["owner"] = json!("worker");
        second["source"] = json!("worker-5");
        second["requester"] = json!("Developer");
        state["j"]["decisions"] = json!([first]);
        publish(app, state);
        app.fill("#ask-other-1", "Release is private");
        state["j"]["decisions"] = json!([second, first]);
        publish(app, state);
        assert_eq!(app.text("#ask-other-1"), "Release is private");
        click(app, "#ask-task-worker");
        assert!(!app.tree().contains("Release is private"));
        app.fill("#ask-other-1", "Debug report");
        click(app, "#ask-task-q");
        assert_eq!(app.text("#ask-other-1"), "Release is private");
        click(app, "#ask-task-worker");
        assert_eq!(app.text("#ask-other-1"), "Debug report");
        click(app, "#ask-decline");
        let calls = trace.borrow();
        let sent = vote(&calls);
        assert_eq!(sent["stamp"], "worker");
        assert_eq!(sent["decline"], true);
        assert!(sent.get("answers").is_none());
    });
}

#[test]
fn option_pictures_load_only_for_the_visible_local_owner() {
    use std::{cell::RefCell, rc::Rc};
    use zgx_script::Value as Lua;
    window(|app, state, trace| {
        let reads = Rc::new(RefCell::new(Vec::new()));
        let calls = reads.clone();
        let pixel = zgx::image::ImageData::new(1, 1, vec![40, 105, 219, 255]).unwrap();
        app.host.image("ask-local", Some(Arc::new(pixel)));
        app.host.async_action("files.chat_image", move |arg| {
            calls
                .borrow_mut()
                .push(serde_json::from_str::<Value>(&arg.to_json()).unwrap());
            async { Ok(Lua::record([("src", Lua::from("host:ask-local"))])) }
        });
        let mut local = request();
        local["source"] = state["token"].clone();
        local["questions"][0]["options"][1]["description"] = json!(
            "Inspect the preview.\n\n![Local chart](chart.png)\n\n![Remote chart](https://example.invalid/chart.png)"
        );
        let mut worker = local.clone();
        worker["id"] = json!("ask:worker");
        worker["stamp"] = json!("worker");
        worker["owner"] = json!("worker");
        worker["source"] = json!("worker-5");
        state["j"]["working_dir"] = json!("/workspace");
        state["j"]["decisions"] = json!([local, worker]);
        publish(app, state);
        app.frames(20);
        assert!(reads.borrow().is_empty());
        click(app, "#ask-option-1-2");
        assert!(app.wait_until(|a| {
            a.host.states().iter().any(|(key, value)| {
                key.ends_with("::reply_images") && value.to_json().contains("host:ask-local")
            })
        }));
        assert!(app.tree().contains("Remote chart"));
        app.frames(24);
        let card = app.bounds("#ask-card");
        click(app, r#"role:button "Open Local chart""#);
        assert!(app.find("#preview-fit").is_some());
        assert_eq!(app.bounds("#ask-card"), card);
        click(app, r#"role:button "Close preview""#);
        click(app, "#ask-task-worker");
        click(app, "#ask-option-1-2");
        assert!(app.tree().contains("Local chart"));
        assert_eq!(
            reads.borrow().as_slice(),
            &[json!({
                "target":{"chat":"root","device":state["token"]}, "path":"/workspace/chart.png"
            })]
        );
        assert!(!trace.borrow().iter().any(|e| e["op"] == "decision"));
    });
}

#[test]
fn rich_options_preview_diagrams_tables_and_code_without_answering_on_focus() {
    window(|app, state, trace| {
        crate::mermaid::install(&app.host, None);
        let mut card = request();
        card["questions"][0]["options"] = json!([
            {"label":"Dictation (Recommended)", "description":"Voice input in chat and answers.\n\nKeep the **microphone** inside the field.\n\n```mermaid\nflowchart LR\n A[Speech] --> B[Text]\n B --> C[Draft]\n B --> D[Cancel]\n```"},
            {"label":"Switching tabs", "description":"Check answer order and draft isolation.\n\n| Action | Draft |\n|---|---|\n| First tab | Keep text |\n| Second tab | Empty |"},
            {"label":"Reconnect","description":"Restore without resending.\n\n```rust\nassert_eq!(sends, 1);\n```"},
            {"label":"Keyboard","description":"Navigate fields and buttons."},
            {"label":"Images","description":"Local previews only.\n\n![Remote preview](https://example.invalid/image.png)\n\n![Worker preview](local.png)"}
        ]);
        state["j"]["working_dir"] = json!("/workspace");
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        state["j"]["decisions"] = json!([card]);
        publish(app, state);
        assert!(app.wait_until(|ui| ui.tree().contains("View diagram")));
        app.frames(32);
        crate::ui_tests::capture(app, "ask-details", 1320, 846);
        let first = app.bounds("#ask-option-1-1");
        let body = app.bounds("#ask-detail-1-1");
        assert!(body.x >= first.x + first.width, "{body:?} {first:?}");
        click(app, r#"role:button "Show source""#);
        assert!(app.tree().contains("flowchart LR"));
        click(app, r#"role:button "Show diagram""#);
        app.hover("#ask-option-1-2");
        click(app, "#ask-option-1-2");
        assert_eq!(first.y, app.bounds("#ask-option-1-1").y);
        assert!(app.find("#ask-detail-1-2").is_some());
        assert!(app.tree().contains("Keep text"));
        crate::ui_tests::capture(app, "ask-details-table", 1320, 846);
        app.hover("#ask-reply-row");
        app.frames(16);
        assert!(app.bounds("#ask-option-1-1").y > first.y);
        keys(app, &["ArrowDown"]);
        assert!(app.find("#ask-detail-1-3").is_some());
        assert!(app.tree().contains("sends"));
        click(app, "#ask-check-1-3");
        click(app, "#ask-comment-1-3");
        app.fill("#comment-q-1-3", "Use the local socket");
        app.frames(12);
        crate::ui_tests::capture(app, "ask-details-code", 1320, 846);
        app.ui.scene.borrow_mut().resize(820., 740.);
        app.frames(20);
        crate::ui_tests::capture(app, "ask-details-narrow", 820, 740);
        let heading = app.bounds("#ask-option-1-3");
        let stacked = app.bounds("#ask-detail-1-3");
        assert!(
            stacked.y >= heading.y + heading.height,
            "{stacked:?} {heading:?}"
        );
        assert!(app.find("#ask-resize").is_some());
        assert_eq!(app.text("#comment-q-1-3"), "Use the local socket");
        click(app, "#ask-option-1-3");
        keys(app, &["ArrowDown", "ArrowDown"]);
        assert!(app.find("#ask-detail-1-5").is_some());
        assert!(app.tree().contains("Remote preview"));
        assert!(app.tree().contains("Worker preview"));
        assert!(!trace.borrow().iter().any(|e| e["op"] == "decision"));
        click(app, "#ask-tab-3");
        click(app, "#submit-q");
        let calls = trace.borrow();
        assert_eq!(
            vote(&calls)["answers"][0],
            json!({"selected":["Reconnect"],"comments":{"Reconnect":"Use the local socket"}})
        );
    });
}

#[test]
fn long_content_is_capped_and_resizable_without_colliding_with_the_editor() {
    use zgx::input::{InputEvent, PointerButton};
    window(|app, state, trace| {
        let mut d = request();
        d["questions"][0]["question"] = json!(
            "Review the **release** checklist.\n\nRun `jcode --version` first.\nWhich checks should I include?"
        );
        d["questions"][0]["options"] = json!([
            {"label":"Evaluate all local checks before the final upload (Recommended)",
                "description":"Test the draft on both compact and large windows and include the result in the summary."},
            {"label":"Integration tests","description":"Check both offline and online with the same queue."},
            {"label":"Unit tests","description":"Check the native host and transport."},
            {"label":"Accessibility","description":"Check the keyboard order and labels."},
            {"label":"Documentation","description":"Compare the examples with real commands."},
            {"label":"Formatting","description":"Inspect only the changed files."}
        ]);
        state["j"]["decisions"] = json!([d]);
        publish(app, state);
        crate::ui_tests::capture(app, "ask-long", 1320, 846);
        let h = app.bounds("#ask-scroll").height;
        assert!(h > 180. && h < 340.);
        let card = app.bounds("#ask-card");
        let edge = app.bounds("#ask-resize");
        let (x, y) = (edge.x + edge.width * 0.5, edge.y + edge.height * 0.5);
        assert!((edge.y - card.y).abs() <= 1., "{edge:?} {card:?}");
        assert!(app.find("#ask-resize-grip").is_none());
        app.hover("#ask-resize");
        app.frames(8);
        let grip = app.bounds("#ask-resize-grip");
        assert!(
            (grip.x + grip.width * 0.5 - card.x - card.width * 0.5).abs() <= 1.
                && grip.y >= card.y
                && grip.y + grip.height <= app.bounds("#ask-tab-1").y,
            "grip {grip:?}, card {card:?}"
        );
        assert_eq!(app.bounds("#ask-scroll").height, h);
        crate::ui_tests::capture(app, "ask-resize-hover", 1320, 846);
        app.ui.dispatch(InputEvent::PointerDown {
            x,
            y,
            button: PointerButton::Primary,
        });
        app.frames(2);
        // Keep the grip while dragging beyond the card, then hide it on release.
        let x = card.x - 16.;
        app.ui.dispatch(InputEvent::PointerMove { x, y: y + 100. });
        app.frames(6);
        assert!(app.find("#ask-resize-grip").is_some());
        app.ui.dispatch(InputEvent::PointerUp {
            x,
            y: y + 100.,
            button: PointerButton::Primary,
        });
        app.frames(12);
        let shrunken = app.bounds("#ask-scroll").height;
        assert!(shrunken < h - 40., "height {h} -> {shrunken}");
        assert!(app.find("#ask-resize-grip").is_none());
        click(app, "#ask-tab-1");
        keys(app, &["ArrowDown"; 5]);
        crate::ui_tests::capture(app, "ask-scrolled", 1320, 846);
        let target = app.find("#ask-option-1-6").unwrap();
        let last = app.ui.scene.borrow().transformed_bounds(target);
        let reply = app.bounds("#ask-reply-row");
        assert!(
            last.y + last.height <= reply.y && reply.y + reply.height <= card.y + card.height,
            "option {last:?}, reply {reply:?}"
        );
        keys(app, &["Enter"]);
        let end = app.bounds("#ask-option-2-4");
        assert!(app.bounds("#ask-reply-row").y - end.y - end.height < 20.);
        assert!(app.find("#ask-resize").is_none());
        assert!(app.find("#ask-resize-grip").is_none());
        click(app, "#ask-tab-1");
        assert!((app.bounds("#ask-scroll").height - shrunken).abs() <= 1.);
        app.double_click("#ask-resize");
        app.frames(12);
        assert_eq!(app.error(), None);
        assert!((app.bounds("#ask-scroll").height - h).abs() <= 1.);
        app.hover("#ask-reply-row");
        assert!(app.find("#ask-resize-grip").is_none());
        assert!(!trace.borrow().iter().any(|e| e["op"] == "decision"));
    });
}

#[test]
fn four_tabs_and_a_second_ask_keep_every_control_reachable_in_a_short_window() {
    window(|app, state, trace| {
        app.ui.scene.borrow_mut().resize(790., 620.);
        let mut d = request();
        let mut extra = d["questions"][1].clone();
        d["requester"] = json!("Project team › Release engineering");
        d["questions"][0]["header"] = json!("Verification");
        d["questions"][1]["header"] = json!("Report destination");
        extra["header"] = json!("Notifications");
        extra["question"] = json!("Where should I leave the notification?");
        d["questions"].as_array_mut().unwrap().push(extra.clone());
        extra["header"] = json!("Archive");
        extra["question"] = json!("Where should I keep the archive?");
        d["questions"].as_array_mut().unwrap().push(extra);
        let mut other = request();
        other["id"] = json!("ask:incoming");
        other["stamp"] = json!("incoming");
        state["j"]["decisions"] = json!([d, other]);
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        publish(app, state);
        click(app, "#ask-tab-2");
        click(app, "#ask-option-2-1");
        crate::ui_tests::capture(app, "ask-four", 790, 620);
        let frame = app.bounds("#ask-card");
        for control in [
            "#ask-tab-1",
            "#ask-tab-2",
            "#ask-tab-3",
            "#ask-tab-4",
            "#ask-tab-5",
            "#ask-task-q",
            "#ask-task-incoming",
            "#ask-collapse",
            "#ask-other-2",
            "#ask-next",
            "#ask-back",
            "#ask-decline",
        ] {
            let bounds = app.bounds(control);
            assert!(
                bounds.width >= 18.
                    && bounds.x >= frame.x
                    && bounds.x + bounds.width <= frame.x + frame.width + 1.,
                "{control} {bounds:?} outside {frame:?}"
            );
        }
        click(app, "#ask-tab-5");
        click(app, "#ask-review-row-3");
        assert!(app.find("#ask-question-3").is_some());
        keys(app, &["shift+Tab"]);
        assert!(app.find("#ask-question-2").is_some());
        assert!(!trace.borrow().iter().any(|e| e["op"] == "decision"));
    });
}

#[test]
fn opening_a_grid_note_keeps_focus_through_the_switch_to_list_layout() {
    window(|app, state, trace| {
        let mut d = request();
        let mut q = d["questions"][1].clone();
        q["allow_other"] = json!(false);
        d["questions"] = json!([q]);
        state["j"]["decisions"] = json!([d]);
        publish(app, state);
        assert!(app.find("#ask-other-1").is_none());
        assert!(app.find("#ask-tab-1").is_none());
        assert_eq!(
            app.bounds("#ask-option-1-1").y,
            app.bounds("#ask-option-1-2").y
        );
        keys(app, &["ArrowDown", "n"]);
        assert!(
            app.tree()
                .lines()
                .any(|l| l.contains("#comment-q-1-2") && l.contains("focused"))
        );
        app.fill("#comment-q-1-2", "Use the project root");
        keys(app, &["Enter"]);
        assert!(!trace.borrow().iter().any(|e| e["op"] == "decision"));
        keys(app, &["Escape", "Enter"]);
        assert_eq!(
            vote(&trace.borrow())["answers"][0]["comments"]["Project files"],
            "Use the project root"
        );
    });
}

// Match the desktop event path. TestApp::fill bypasses shortcuts and
// TestApp::keys only sends the physical events, without committed text.
fn type_in_reply(app: &mut TestApp, text: &str) {
    use zgx::input::{InputEvent, Key, Modifiers};
    let modifiers = Modifiers::default();
    for ch in text.chars() {
        let key = if ch == ' ' {
            Key::Space
        } else {
            Key::Character(ch.to_string())
        };
        let down = app.ui.dispatch(InputEvent::KeyDown {
            key: key.clone(),
            modifiers,
            repeat: false,
        });
        if !down.default_prevented || app.ui.input.has_pending_keys() {
            app.ui.dispatch(InputEvent::Text(ch.to_string()));
        }
        app.ui.dispatch(InputEvent::KeyUp { key, modifiers });
        app.frames(2);
    }
    app.frames(10);
    assert_eq!(app.error(), None);
}

#[test]
fn comment_accepts_spaces_and_a_short_preview_fits_its_content() {
    window(|app, state, trace| {
        let mut card = request();
        card["questions"] = json!([{"header":"main", "question":"Which changes should go into the next release?",
            "allow_other":false,"multi_select":false,
            "options":[{"label":"Everything (Recommended)", "description":"Include all the changes currently running on the test server. The previous rollback will be reverted. Keep the test server on the same branch as the release."},
                {"label":"Only fixes", "description":"Skip new features."}]}]);
        card["can_attach"] = json!(true);
        card["reply_files"] = json!(true);
        card["saved_input"] = json!({});
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        state["j"]["decisions"] = json!([card]);
        publish(app, state);
        app.frames(24);
        click(app, "#ask-comment-1-1");
        assert!(app.ui.focused_editor().is_some());
        let note = "check  2 new files";
        type_in_reply(app, note);
        crate::ui_tests::capture(app, "ask-compact", 1320, 846);
        assert_eq!(app.text("#comment-q-1-1"), note);
        let last = app.bounds("#ask-option-1-2");
        let detail = app.bounds("#ask-detail-1-1");
        let gap =
            app.bounds("#ask-reply-row").y - (last.y + last.height).max(detail.y + detail.height);
        assert!((0.0..24.0).contains(&gap), "gap below the choices: {gap}");
        assert!(app.find("#ask-resize").is_none());
        assert!(app.find("#comment-q-1-2").is_none());
        keys(app, &["Escape", "ArrowDown", "Space"]);
        assert!(app.find("#ask-detail-1-2").is_some());
        keys(app, &["ArrowUp", "Space"]);
        click(app, "#submit-q");
        assert_eq!(
            vote(&trace.borrow())["answers"][0]["comments"]["Everything (Recommended)"],
            note
        );
    });
}
