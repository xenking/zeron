//! Native controls only. The host captures actions in memory and never starts
//! a microphone, reads a real transcript or submits a decision to Jcode.
use super::{
    native::{publish, window},
    *,
};

fn item(stamp: &str, title: &str, name: &str) -> Value {
    json!({
        "owner":"worker","source":"worker-5","stamp":stamp,"kind":"question",
        "id":format!("ask:{stamp}"),"revision":3,"requester":name,"title":title,
        "blocked":false,"groupable":false,"fields":[],"choices":["Preview","Publish later"],"images":[],
        "questions":[{"question":title,"allow_other":false,"multi_select":false,
            "options":[{"label":"Preview"},{"label":"Publish later"}]}]
    })
}

#[test]
fn recorded_comment_is_explicit_stays_with_one_worker_and_never_becomes_a_prompt() {
    window(|app, state, trace| {
        let first = item(
            "a",
            "How should I share the release notes?",
            "Team › Writer",
        );
        let second = item("b", "What should I do with the draft?", "Team › Reviewer");
        state["j"]["decisions"] = json!([first, second]);
        publish(app, state);
        assert!(!app.tree().contains("Record comment"));
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        publish(app, state);
        app.click("#ask-comment-1-1");
        app.frames(5);
        app.fill("#comment-a-1-1", "Please");
        app.click("#record-a-1-1");
        state["recording"] = json!(true);
        publish(app, state);
        assert!(app.find("#finish-a-1-1").is_some());
        assert!(app.find("#finish-b-1-2").is_none());
        app.click("#cancel-a-1-1");
        state["recording"] = json!(false);
        publish(app, state);
        app.click("#record-a-1-1");
        state["recording"] = json!(true);
        publish(app, state);
        app.click("#finish-a-1-1");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        assert_eq!(app.tree().matches("Transcribing…").count(), 1);
        state["j"]["transcribing"] = json!(false);
        state["j"]["transcript_id"] = json!(1);
        state["j"]["transcript"] = json!("check the dates and the new screenshots first.");
        publish(app, state);
        publish(app, state);
        assert!(app.find("#voice-preview").is_none());
        assert!(app.find("#voice-append").is_none());
        assert!(!app.tree().contains("Insert into comment"));
        assert_eq!(
            app.ui.focused_editor().unwrap().value().get(),
            "Please check the dates and the new screenshots first."
        );
        crate::ui_tests::capture(app, "16-worker-comment", 1320, 846);
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|v| v["op"] == "decision" || v["op"] == "send")
        );
        assert!(
            trace
                .borrow()
                .iter()
                .any(|v| v["arg"]["kind"] == "dismiss_transcript")
        );
        state["j"]["transcript"] = Value::Null;
        publish(app, state);
        app.click("#submit-a");
        app.frames(4);
        let sent = trace.borrow();
        let recording: Vec<_> = sent
            .iter()
            .filter(|v| v["op"] == "voice")
            .map(|v| v["arg"]["action"].as_str().unwrap())
            .collect();
        assert_eq!(recording, ["record", "cancel", "record", "finish"]);
        let votes: Vec<_> = sent.iter().filter(|v| v["op"] == "decision").collect();
        assert_eq!(votes.len(), 1);
        assert_eq!(votes[0]["arg"]["source"], "worker-5");
        assert_eq!(votes[0]["arg"]["votes"][0]["stamp"], "a");
        assert_eq!(
            votes[0]["arg"]["votes"][0]["answers"][0]["comments"]["Preview"],
            "Please check the dates and the new screenshots first."
        );
        assert!(!sent.iter().any(|v| {
            v["op"] == "draft"
                && v["arg"]["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("screenshots"))
        }));
    });
}

#[test]
fn replacing_the_question_never_reassigns_its_recording_to_another_answer() {
    window(|app, state, trace| {
        let mut request = item("a", "Select a review group", "Team › Writer");
        request["questions"][0]["multi_select"] = json!(true);
        state["j"]["decisions"] = json!([request]);
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        publish(app, state);
        app.click("#ask-option-1-1");
        app.frames(4);
        app.click("#ask-comment-1-1");
        app.frames(4);
        app.click("#record-a-1-1");
        state["recording"] = json!(true);
        publish(app, state);
        app.click("#finish-a-1-1");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        state["j"]["decisions"] = json!([item("b", "Check the translation?", "Team › Translator")]);
        publish(app, state);
        state["j"]["transcribing"] = json!(false);
        state["j"]["transcript_id"] = json!(1);
        state["j"]["transcript"] = json!("This message belongs only to the review group.");
        publish(app, state);
        assert!(!app.tree().contains("This message belongs"));
        assert!(!trace.borrow().iter().any(|v| {
            v["op"] == "draft"
                && v["arg"]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("review group"))
        }));
        assert!(app.find("#voice-append").is_none());
        assert!(app.find("#select-b-1-2").is_none());
        assert!(app.find("#discard-voice-comment").is_some());
        app.click("#discard-voice-comment");
        app.frames(4);
        assert!(
            trace
                .borrow()
                .iter()
                .any(|v| v["arg"]["kind"] == "dismiss_transcript")
        );
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|v| v["op"] == "decision" || v["op"] == "send")
        );
    });
}

#[test]
fn existing_dictation_needs_an_explicit_target_and_survives_panel_navigation() {
    window(|app, state, trace| {
        state["j"]["decisions"] = json!([
            item("a", "Keep the current layout?", "Team › Design"),
            item("b", "Review the labels?", "Team › Copy")
        ]);
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        publish(app, state);
        app.click("#ask-task-b");
        app.frames(5);
        app.click("#ask-comment-1-2");
        app.frames(5);
        app.click("#record-b-1-2");
        state["recording"] = json!(true);
        publish(app, state);
        app.click("#finish-b-1-2");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        assert!(app.host.run_command("dismiss"));
        app.frames(6);
        // The original comment is hidden. The result must stay out of the prompt.
        state["j"]["transcribing"] = json!(false);
        state["j"]["transcript_id"] = json!(1);
        state["j"]["transcript"] = json!("Prefer the shorter heading.");
        publish(app, state);
        assert!(app.find("#voice-append").is_none());
        assert!(app.find("#review-voice-comment").is_some());
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|v| v["arg"]["kind"] == "dismiss_transcript")
        );
        app.click("#review-voice-comment");
        app.frames(6);
        assert!(app.find("#voice-append").is_none());
        assert!(
            trace
                .borrow()
                .iter()
                .any(|v| v["arg"]["kind"] == "dismiss_transcript")
        );
        state["j"]["transcript"] = Value::Null;
        publish(app, state);
        app.click("#submit-b");
        app.frames(5);
        let sent = trace.borrow();
        let votes: Vec<_> = sent.iter().filter(|v| v["op"] == "decision").collect();
        assert_eq!(votes.len(), 1);
        assert_eq!(votes[0]["arg"]["votes"][0]["stamp"], "b");
        assert_eq!(
            votes[0]["arg"]["votes"][0]["answers"][0]["comments"]["Publish later"],
            "Prefer the shorter heading."
        );
        assert!(!sent.iter().any(|v| {
            v["op"] == "send"
                || (v["op"] == "draft"
                    && v["arg"]["text"]
                        .as_str()
                        .is_some_and(|text| text.contains("shorter heading")))
        }));
        drop(sent);
        state["j"]["decisions"] = json!([]);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        assert_eq!(app.tree().matches("Transcribing…").count(), 1);
    });
}

#[test]
fn account_dictation_failure_only_offers_retry_in_the_original_feedback_editor() {
    window(|app, state, trace| {
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        state["draft"]["text"] = json!("Keep the prompt");
        let mut card = item("notes", "What should change?", "Reviewer");
        card["fields"] = json!([
            {"id":"review","label":"Review note","kind":"text"},
            {"id":"more","label":"Details","kind":"multiline"}
        ]);
        card["choices"] = json!([]);
        card["questions"] = json!([]);
        state["j"]["decisions"] = json!([card]);
        publish(app, state);
        app.fill("#decision-notes-review", "Keep the review");
        app.click("#dictate-decision-notes-review");
        state["recording"] = json!(true);
        publish(app, state);
        let record = trace.borrow().iter().find(|e| e["op"] == "voice").unwrap()["arg"].clone();
        assert!(record["editor"].is_string());
        app.click("#finish-decision-notes-review");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        trace.borrow_mut().clear();
        state["j"]["transcribing"] = json!(false);
        let issue = "Transcription timed out. Check the connection.";
        state["voice_failure"] =
            json!({"message":issue,"field":record["field"],"editor":"retired"});
        publish(app, state);
        assert!(!app.texts().join("\n").contains(issue));
        state["voice_failure"]["editor"] = record["editor"].clone();
        publish(app, state);
        assert_eq!(app.texts().join("\n").matches(issue).count(), 1);
        assert!(app.find("#voice-retry-draft").is_none());
        assert!(app.find("#voice-retry-decision-notes-more").is_none());
        assert_eq!(app.text("#decision-notes-review"), "Keep the review");
        assert!(app.tree().contains("Keep the prompt"));
        assert!(!trace.borrow().iter().any(|e| e["op"] == "voice"));
        crate::ui_tests::capture(app, "account-dictation-feedback", 1320, 846);
        app.click("#voice-retry-decision-notes-review");
        app.frames(6);
        let actions = trace.borrow();
        let mut voice = actions.iter().filter(|e| e["op"] == "voice");
        assert_eq!(voice.next().unwrap()["arg"], record);
        assert!(voice.next().is_none());
        assert!(
            !actions
                .iter()
                .any(|e| e["op"] == "decision" || e["op"] == "send")
        );
    });
}

#[test]
fn feedback_dictation_inserts_only_once_in_the_recording_field_and_preserves_the_prompt() {
    window(|app, state, trace| {
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        state["draft"]["text"] = json!("Keep my main draft");
        let mut card = item("notes", "What should change?", "Reviewer");
        card["fields"] = json!([
            {"id":"review","label":"Review note","kind":"text"},
            {"id":"more","label":"Details","kind":"multiline"},
            {"id":"count","label":"Limit","kind":"number","initial":2},
            {"id":"password","label":"Password","kind":"text"}
        ]);
        card["choices"] = json!([]);
        card["questions"] = json!([]);
        state["j"]["decisions"] = json!([card]);
        publish(app, state);
        assert!(app.find("#dictate-decision-notes-count").is_none());
        assert!(app.find("#dictate-decision-notes-password").is_none());
        assert!(app.find("#dictate-decision-notes-more").is_some());
        let area = app.bounds("#decision-notes-more");
        let mic = app.bounds("#dictate-decision-notes-more");
        assert!(mic.x > area.x + area.width / 2. && mic.y > area.y + area.height / 3.);
        app.fill("#decision-notes-review", "Please");
        app.click("#dictate-decision-notes-review");
        state["recording"] = json!(true);
        publish(app, state);
        app.click("#submit-notes");
        app.frames(2);
        assert!(!trace.borrow().iter().any(|v| v["op"] == "decision"));
        app.click("#finish-decision-notes-review");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        state["j"]["transcribing"] = json!(false);
        state["j"]["transcript_id"] = json!(8);
        // A clip with a different sequence must never enter this field.
        state["j"]["transcript"] = json!("unexpected clip");
        publish(app, state);
        assert!(!app.tree().contains("Please unexpected clip"));
        state["j"]["transcript_id"] = json!(1);
        state["j"]["transcript"] = json!("check both panes.");
        publish(app, state);
        publish(app, state);
        assert_eq!(
            trace
                .borrow()
                .iter()
                .filter(|e| e["arg"]["kind"] == "dismiss_transcript")
                .count(),
            1
        );
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|v| v["op"] == "send" || v["op"] == "decision")
        );
        state["j"]["transcript"] = Value::Null;
        publish(app, state);
        assert!(app.tree().contains("Keep my main draft"));
        crate::ui_tests::capture(app, "voice-form", 1320, 846);
        app.click("#submit-notes");
        app.frames(4);
        let fields = trace
            .borrow()
            .iter()
            .find(|v| v["op"] == "decision")
            .unwrap()["arg"]["votes"][0]["fields"]
            .clone();
        assert_eq!(fields["review"], "Please check both panes.");
        assert_ne!(fields["more"], "check both panes.");
    });
}

#[test]
fn managed_feedback_needs_an_explicit_voice_source_and_inserts_into_one_live_field() {
    window(|app, state, trace| {
        app.ui.scene.borrow_mut().resize(870., 760.);
        state["managed"] = json!(true);
        state["j"]["read_only"] = json!(true);
        state["rig"]["section"] = json!("Chat");
        state["rig"]["prompt"] = json!({"id":"note","title":"Message · Reviewer","effect":"Send to Reviewer via Core only after confirming.","input":"Message","required":true});
        state["rig_voice"] = json!({"prompt":"note","sources":[]});
        publish(app, state);
        assert!(app.host.run_command("fleet"));
        app.frames(16);
        app.fill("#role-feedback", "Please");
        app.click("#role-voice-choose");
        app.frames(12);
        assert!(app.tree().contains("Connect a personal Jcode tab"));
        crate::ui_tests::capture(app, "voice-managed-offline", 870, 760);
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|e| e["op"] == "voice" || e["op"] == "rig_voice")
        );
        state["rig_voice"]["sources"] = json!([{"token":"2-4","name":"Lab Mac"}]);
        publish(app, state);
        crate::ui_tests::capture(app, "voice-managed-source", 870, 760);
        app.click("#role-source-2-4");
        app.frames(6);
        let event = trace
            .borrow()
            .iter()
            .find(|e| e["op"] == "rig_voice")
            .unwrap()
            .clone();
        assert_eq!(event["arg"]["source"], "2-4");
        assert_eq!(event["arg"]["prompt"], "note");
        let field = event["arg"]["field"].clone();
        state["recording"] = json!(true);
        state["rig_voice"]["clip"] =
            json!({"id":"clip-1","field":field,"source":"Lab Mac","status":"recording"});
        publish(app, state);
        assert!(app.find("#role-voice-cancel").is_some());
        let area = app.bounds("#role-feedback");
        let mic = app.bounds("#role-voice-finish");
        assert!(mic.x > area.x + area.width / 2. && mic.y > area.y + area.height / 3.);
        crate::ui_tests::capture(app, "voice-managed-recording", 870, 760);
        app.click("#astra-rig-confirm");
        app.click("#role-voice-finish");
        state["recording"] = json!(false);
        state["rig_voice"]["clip"]["status"] = json!("waiting");
        publish(app, state);
        app.click("#astra-rig-confirm");
        app.frames(4);
        assert!(app.find("#role-voice-cancel").is_some());
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|e| e["arg"]["action"] == "confirm")
        );
        state["rig_voice"]["clip"] = json!({"id":"old","field":"different","status":"ready","source":"Lab Mac","text":"Not for this field."});
        publish(app, state);
        assert!(!app.tree().contains("Not for this field."));
        state["rig_voice"]["clip"] = json!({"id":"clip-1","field":field,"source":"Lab Mac","status":"ready","text":"check the trace."});
        publish(app, state);
        publish(app, state);
        state["rig_voice"]["clip"] = Value::Null;
        publish(app, state);
        crate::ui_tests::capture(app, "voice-managed-review", 870, 760);
        app.click("#astra-rig-confirm");
        app.frames(6);
        let sent = trace.borrow();
        let confirms = sent
            .iter()
            .filter(|e| e["op"] == "rig" && e["arg"]["action"] == "confirm")
            .collect::<Vec<_>>();
        assert_eq!(confirms.len(), 1);
        assert_eq!(confirms[0]["arg"]["value"], "Please check the trace.");
        assert!(
            !sent
                .iter()
                .any(|e| e["op"] == "send" || e["op"] == "voice" || e["op"] == "decision")
        );
        assert_eq!(
            sent.iter()
                .filter(|e| e["op"] == "rig_voice" && e["arg"]["action"] == "dismiss")
                .count(),
            1
        );
    });
}

#[test]
fn queue_feedback_waits_for_the_matching_clip_and_resets_on_attachment_change() {
    window(|app, state, trace| {
        state["j"]["capabilities"] = json!(["transcribe_v1", "queued_prompt_mutations_v1"]);
        state["j"]["queue"] =
            json!([{"id":"same","text":"Please","mode":"queue","attachments":0,"editing":true}]);
        publish(app, state);
        assert!(app.host.run_command("queue"));
        app.frames(16);
        app.click(r##"#delivery-strip >> role:button "Edit""##);
        app.frames(12);
        app.click("#dictate-queue-same");
        state["recording"] = json!(true);
        publish(app, state);
        app.click("#delivery-save");
        app.click("#finish-queue-same");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        app.click("#delivery-save");
        app.frames(4);
        assert!(!trace.borrow().iter().any(|e| e["arg"]["kind"] == "edit"));
        state["j"]["transcribing"] = json!(false);
        state["j"]["transcript_id"] = json!(1);
        state["j"]["transcript"] = json!("keep this private");
        publish(app, state);
        state["j"]["transcript"] = Value::Null;
        publish(app, state);
        assert!(app.tree().contains("Please keep this private"));
        state["token"] = json!("other-4");
        publish(app, state);
        assert!(!app.tree().contains("keep this private"));
        assert!(app.find("#delivery-edit").is_none());
        app.click(r##"#delivery-strip >> role:button "Edit""##);
        app.frames(12);
        app.click("#delivery-save");
        app.frames(4);
        let edit = trace
            .borrow()
            .iter()
            .find(|e| e["arg"]["kind"] == "edit")
            .unwrap()
            .clone();
        assert_eq!(edit["token"], "other-4");
        assert_eq!(edit["arg"]["text"], "Please");
    });
}

#[test]
fn discarded_transcription_cannot_reach_the_next_answer_or_the_main_draft() {
    let requests = fixture(false, |worker| {
        let (tx, rx) = mpsc::sync_channel(1);
        worker.session.voice = Some(rx);
        worker.view.transcribing = true;
        worker.command(Command::DismissTranscript).unwrap();
        assert!(!worker.view.transcribing);
        assert!(tx.send(Ok("late result".into())).is_err());
        assert!(!worker.poll_dictation());
        assert!(worker.view.transcript.is_none());
    });
    assert!(requests.is_empty());

    window(|app, state, trace| {
        app.ui.scene.borrow_mut().resize(820., 770.);
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        let mut notes = item("note", "Which details matter?", "Reviewer");
        notes["questions"] = json!([]);
        notes["choices"] = json!([]);
        notes["fields"] = json!([{"id":"body","label":"Review details","kind":"multiline"}]);
        state["j"]["decisions"] =
            json!([notes, item("other", "Keep the original files?", "Builder")]);
        publish(app, state);
        app.fill("#decision-note-body", "Keep this local.");
        app.click("#dictate-decision-note-body");
        state["recording"] = json!(true);
        publish(app, state);
        crate::ui_tests::capture(app, "voice-review-narrow", 820, 770);
        app.click("#finish-decision-note-body");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        app.click("#submit-note");
        app.click("#ask-task-other");
        app.frames(6);
        app.click("#ask-option-1-1");
        app.frames(5);
        app.click("#submit-other");
        app.frames(4);
        let votes = trace
            .borrow()
            .iter()
            .filter(|e| e["op"] == "decision")
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(votes.len(), 1);
        assert_eq!(votes[0]["arg"]["votes"][0]["stamp"], "other");
        app.click("#discard-voice-comment");
        app.frames(4);
        app.click("#ask-task-note");
        app.frames(6);
        state["j"]["transcribing"] = json!(false);
        state["j"]["transcript_id"] = json!(1);
        state["j"]["transcript"] = json!("abandoned words");
        publish(app, state);
        assert!(!app.tree().contains("abandoned words"));
        state["j"]["transcript"] = Value::Null;
        publish(app, state);
        assert!(app.tree().contains("Keep this local."));
        assert!(app.find("#dictate-decision-note-body").is_some());
        app.click("#dictate-decision-note-body");
        state["recording"] = json!(true);
        publish(app, state);
        app.click("#finish-decision-note-body");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        assert!(app.find("#discard-voice-comment").is_none());
        state["j"]["decisions"] = json!([]);
        publish(app, state);
        assert!(app.find("#voice-append").is_none());
        app.click("#discard-voice-comment");
        app.frames(3);
        assert!(
            trace
                .borrow()
                .iter()
                .any(|e| e["arg"]["kind"] == "dismiss_transcript")
        );
        assert!(!trace.borrow().iter().any(|e| e["op"] == "send"));
    });
}

fn provisional(app: &zgx_script::testing::TestApp, token: &Value, field: &str, partial: &str) {
    use zgx_script::Value as Lua;
    let frame = json!({"token":token, "field":field, "voice_partial":partial,
        "voice_levels":[0.1,0.2,0.5,1.,0.7,0.4,0.1,0.2,0.2,0.3,0.1,0.15,0.25,0.4,0.85,1.,0.6,0.3,0.6,0.75,0.5,0.2,0.12,0.21,0.67,0.4,0.16]});
    app.host
        .shared("astra.voice", Lua::Nil)
        .set(Lua::from_json(&frame.to_string()).unwrap());
    app.frames(12);
    assert_eq!(app.error(), None);
}

#[test]
fn incoming_question_waits_for_the_original_live_draft_and_never_receives_its_words() {
    window(|app, state, trace| {
        crate::ui_tests::prepare_text(app, 1320, 846);
        let before = "Review old before release";
        state["draft"]["text"] = json!(before);
        state["voice_live"] = json!(true);
        state["j"]["capabilities"] = json!(["transcribe_v1", "transcribe_stream_v1"]);
        publish(app, state);
        app.click("#draft");
        let editor = app.ui.focused_editor().unwrap();
        let start = before.find("old").unwrap();
        editor.set_selection(start, start + 3);
        assert!(app.host.run_command("shell.dictate"));
        state["recording"] = json!(true);
        publish(app, state);
        provisional(app, &state["token"], "", "interim");
        let mut card = item("review", "Which audience?", "Reviewer");
        card["questions"][0]["allow_other"] = json!(true);
        state["j"]["decisions"] = json!([card]);
        publish(app, state);
        provisional(app, &state["token"], "", "updated interim");
        assert!(
            app.find("#voice-finish")
                .is_some_and(|id| app.ui.scene.borrow().layout_visible(id))
        );
        assert!(app.find("#ask-card").is_none() && app.find("#jcode-inspector").is_none());
        assert_eq!(app.ui.focused_editor().unwrap().node, editor.node);
        assert_eq!(editor.value().get(), before);
        assert_eq!(
            editor.editor.borrow().preedit().unwrap().text,
            "updated interim"
        );
        crate::ui_tests::capture(app, "ask-while-dictating", 1320, 846);
        assert!(app.host.run_command("shell.dictate"));
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        assert!(
            app.find("#voice-discard-pending").is_some_and(|id| app
                .ui
                .scene
                .borrow()
                .layout_visible(id))
        );
        state["j"]["transcribing"] = json!(false);
        state["j"]["transcript_id"] = json!(1);
        state["j"]["transcript"] = json!("final text");
        publish(app, state);
        publish(app, state);
        let after = "Review final text before release";
        assert_eq!(editor.value().get(), after);
        state["j"]["transcript"] = Value::Null;
        state["draft"]["text"] = json!(after);
        publish(app, state);
        assert!(app.find("#ask-card").is_some());
        assert!(!app.text("#ask-other-1").contains("final text"));
        app.fill("#ask-other-1", "Public summary only");
        app.click("#ask-collapse");
        app.frames(12);
        assert_eq!(app.ui.focused_editor().unwrap().node, editor.node);
        assert_eq!(editor.value().get(), after);
        assert_eq!(editor.selection(), (start + 10, start + 10));
        app.click("#decision-review");
        app.frames(16);
        assert_eq!(app.text("#ask-other-1"), "Public summary only");
        let log = trace.borrow();
        assert_eq!(
            log.iter()
                .filter(|event| event["arg"]["kind"] == "dismiss_transcript")
                .count(),
            1
        );
        assert!(
            log.iter()
                .any(|event| event["op"] == "voice" && event["arg"]["action"] == "finish")
        );
        assert!(!log.iter().any(|event| {
            event["op"] == "send"
                || event["op"] == "decision"
                || event.to_string().contains("interim")
                || (event["op"] != "draft" && event.to_string().contains("final text"))
        }));
    });
}

#[test]
fn cancel_live_voice_on_worker_arrival_preserves_drafts_for_identical_question_handles() {
    window(|app, state, trace| {
        state["draft"]["text"] = json!("Private draft");
        state["voice_live"] = json!(true);
        state["j"]["capabilities"] = json!(["transcribe_v1", "transcribe_stream_v1"]);
        let mut first = item("first", "How should I respond?", "Reviewer");
        first["questions"][0]["allow_other"] = json!(true);
        state["j"]["decisions"] = json!([first]);
        publish(app, state);
        app.fill("#ask-other-1", "For the first attachment");
        app.click("#ask-collapse");
        app.frames(12);
        app.click("#draft");
        let editor = app.ui.focused_editor().unwrap();
        editor.set_selection(0, 7);
        app.click("#voice-start");
        state["recording"] = json!(true);
        publish(app, state);
        provisional(app, &state["token"], "", "discarded interim");
        let mut second = first.clone();
        second["stamp"] = json!("second");
        second["source"] = json!("worker-9");
        // A different request appears first. This is also the case where a
        // worker was reattached and its new connection reused the old ID.
        second["id"] = json!("ask:second");
        state["j"]["decisions"] = json!([second, first]);
        publish(app, state);
        app.click("#voice-cancel");
        state["recording"] = json!(false);
        publish(app, state);
        assert_eq!(app.text("#ask-other-1"), "For the first attachment");
        assert_eq!(editor.value().get(), "Private draft");
        assert_eq!(editor.selection(), (0, 7));
        assert!(editor.editor.borrow().preedit().is_none());
        second["id"] = first["id"].clone();
        second["stamp"] = json!("reattached");
        state["j"]["decisions"] = json!([first, second]);
        publish(app, state);
        app.click("#ask-task-reattached");
        app.frames(12);
        assert!(!app.tree().contains("For the first attachment"));
        app.fill("#ask-other-1", "For the second attachment");
        app.click("#ask-task-first");
        app.frames(12);
        assert_eq!(app.text("#ask-other-1"), "For the first attachment");
        app.click("#ask-task-reattached");
        app.frames(12);
        assert_eq!(app.text("#ask-other-1"), "For the second attachment");
        assert!(!trace.borrow().iter().any(|event| event["op"] == "send"
            || event["op"] == "decision"
            || event.to_string().contains("discarded interim")));
    });
}

#[test]
fn live_feedback_revises_the_selection_without_persisting_words_or_sending() {
    window(|app, state, trace| {
        crate::ui_tests::prepare_text(app, 1320, 846);
        state["voice_live"] = json!(true);
        state["j"]["capabilities"] = json!(["transcribe_v1", "transcribe_stream_v1"]);
        let mut card = item("voice", "What should change?", "Reviewer");
        card["fields"] = json!([
            {"id":"note","label":"Review note","kind":"multiline"},
            {"id":"short","label":"Title","kind":"text"}
        ]);
        card["choices"] = json!([]);
        card["questions"] = json!([]);
        state["j"]["decisions"] = json!([card]);
        publish(app, state);
        let text = "Please 🌿 check here.";
        let target = "#decision-voice-note";
        app.fill(target, text);
        let editor = app.ui.focused_editor().unwrap();
        let start = text.find("check").unwrap();
        editor.set_selection(start + 5, start);
        app.click("#dictate-decision-voice-note");
        assert!(
            trace
                .borrow()
                .iter()
                .any(|v| v["op"] == "voice" && v["arg"]["live"] == true)
        );
        state["recording"] = json!(true);
        publish(app, state);
        let field = "decision-voice-note";
        provisional(app, &json!("another"), field, "wrong tab");
        provisional(app, &state["token"], "decision-voice-short", "wrong field");
        assert!(editor.editor.borrow().preedit().is_none());
        assert_eq!(app.ui.focused_editor().unwrap().node, editor.node);
        for phrase in ["reconsider", "проверь ещё раз"] {
            provisional(app, &state["token"], field, phrase);
            assert_eq!(editor.value().get(), text);
            assert_eq!(editor.editor.borrow().preedit().unwrap().text, phrase);
            assert!(
                !trace
                    .borrow()
                    .iter()
                    .any(|v| v.to_string().contains(phrase))
            );
        }
        let wave = app.bounds("#voice-wave");
        let bounds = app.bounds(target);
        assert!(
            (40.0..=48.).contains(&wave.width)
                && wave.x > editor.input_method_area().x
                && wave.x + wave.width <= bounds.x + bounds.width
                && wave.y >= bounds.y
                && wave.y <= bounds.y + 4.,
            "wave={wave:?}, field={bounds:?}"
        );
        crate::ui_tests::capture(app, "voice-63-selection", 1320, 846);
        // Moving the caret inside the same input clears native preedit.
        // Restore the same hypothesis even if the speaker pauses.
        editor.set_selection(text.len(), text.len());
        app.frames(10);
        provisional(app, &state["token"], field, "проверь ещё раз");
        assert_eq!(
            editor.editor.borrow().preedit().unwrap().text,
            " проверь ещё раз"
        );
        assert_eq!(editor.value().get(), text);
        let wave = app.bounds("#voice-wave");
        assert!((4.0..=10.).contains(&(wave.x - editor.input_method_area().x)));
        editor.set_selection(start + 5, start);
        app.frames(10);
        assert_eq!(
            editor.editor.borrow().preedit().unwrap().text,
            "проверь ещё раз"
        );
        assert!(app.host.run_command("shell.dictate"));
        app.frames(3);
        assert!(
            trace
                .borrow()
                .iter()
                .any(|v| v["arg"]["action"] == "finish" && v["arg"]["field"] == field)
        );
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        assert!(app.find("#discard-decision-voice-note").is_some());
        assert!(app.find("#voice-wave").is_none());
        assert_eq!(app.tree().matches("Transcribing…").count(), 1);
        crate::ui_tests::capture(app, "voice-63-wait", 1320, 846);
        state["j"]["transcribing"] = json!(false);
        state["j"]["transcript_id"] = json!(1);
        state["j"]["transcript"] = json!("review");
        publish(app, state);
        assert_eq!(editor.value().get(), "Please 🌿 review here.");
        assert_eq!(editor.selection(), (start + 6, start + 6));
        assert!(editor.editor.borrow().preedit().is_none());
        assert!(editor.undo());
        assert_eq!(editor.value().get(), text);
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|v| v["op"] == "send" || v["op"] == "decision")
        );
    });
}

#[test]
fn live_feedback_shortcut_respects_focus_sensitive_answers_and_undo() {
    window(|app, state, trace| {
        crate::ui_tests::prepare_text(app, 1320, 846);
        state["voice_live"] = json!(true);
        state["j"]["capabilities"] = json!(["transcribe_v1", "transcribe_stream_v1"]);
        let mut request = item("answer", "Pick a reviewer", "Team");
        request["questions"][0]["allow_other"] = json!(true);
        state["j"]["decisions"] = json!([request]);
        publish(app, state);
        app.fill("#ask-other-1", "Morgan");
        let editor = app.ui.focused_editor().unwrap();
        editor.set_selection(0, 6);
        assert!(app.host.run_command("shell.dictate"));
        app.frames(5);
        let field = "answer-answer-1";
        assert!(
            trace
                .borrow()
                .iter()
                .any(|v| v["arg"]["action"] == "record" && v["arg"]["field"] == field)
        );
        state["recording"] = json!(true);
        publish(app, state);
        provisional(app, &state["token"], field, "Sam");
        assert_eq!(editor.editor.borrow().preedit().unwrap().text, "Sam");
        crate::ui_tests::capture(app, "voice-63-short", 1320, 846);
        let wave = app.bounds("#voice-wave");
        let bar = app.bounds("#voice-bar-3");
        let cross = app.bounds("#cancel-answer-answer-1");
        assert!(
            wave.width >= 36.
                && (4.0..=10.).contains(&(wave.x - editor.input_method_area().x))
                && bar.height >= 10.
                && wave.x + wave.width <= cross.x
                && wave.y < cross.y + cross.height
                && bar.x >= wave.x,
            "wave={wave:?}, bar={bar:?}, cancel={cross:?}"
        );
        app.click("#cancel-answer-answer-1");
        state["recording"] = json!(false);
        publish(app, state);
        assert!(editor.editor.borrow().preedit().is_none());
        assert_eq!(editor.value().get(), "Morgan");
        assert_eq!(editor.selection(), (0, 6));
        let mut private = item("private", "Enter the API key", "Team");
        private["questions"][0]["allow_other"] = json!(true);
        state["j"]["decisions"] = json!([private]);
        publish(app, state);
        app.click("#ask-other-1");
        assert!(app.host.run_command("shell.dictate"));
        app.click("#ask-comment-1-1");
        app.frames(5);
        assert!(app.find("#dictate-answer-private-1").is_none());
        assert!(app.find("#record-private-1-1").is_none());
        assert_eq!(
            trace
                .borrow()
                .iter()
                .filter(|e| e["arg"]["action"] == "record")
                .count(),
            1
        );
    });
}

#[test]
fn live_composer_uses_the_caret_and_retains_explicit_review() {
    window(|app, state, trace| {
        crate::ui_tests::prepare_text(app, 1320, 846);
        state["voice_live"] = json!(true);
        state["j"]["capabilities"] = json!(["transcribe_v1", "transcribe_stream_v1"]);
        state["draft"]["text"] = json!("Review for Friday");
        publish(app, state);
        app.click("#draft");
        let editor = app.ui.focused_editor().unwrap();
        editor.set_selection(6, 6);
        app.click("#voice-start");
        state["recording"] = json!(true);
        publish(app, state);
        provisional(app, &state["token"], "", "the changes");
        assert_eq!(
            editor.editor.borrow().preedit().unwrap().text,
            " the changes"
        );
        crate::ui_tests::capture(app, "voice-63-composer", 1320, 846);
        app.click("#voice-finish");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        assert!(app.find("#voice-discard-pending").is_some());
        state["j"]["transcribing"] = json!(false);
        state["j"]["transcript_id"] = json!(1);
        state["j"]["transcript"] = json!("the final changes");
        publish(app, state);
        assert!(app.find("#voice-append").is_none());
        assert!(app.find("#voice-preview").is_none());
        // A stale publication before the acknowledgement must not paste twice.
        publish(app, state);
        assert_eq!(
            trace
                .borrow()
                .iter()
                .filter(|e| e["arg"]["kind"] == "dismiss_transcript")
                .count(),
            1
        );
        assert_eq!(editor.value().get(), "Review the final changes for Friday");
        assert_eq!(app.ui.focused_editor().unwrap().node, editor.node);
        crate::ui_tests::capture(app, "voice-64-composer-final", 1320, 846);
        assert!(editor.undo());
        assert_eq!(editor.value().get(), "Review for Friday");
        publish(app, state);
        assert_eq!(editor.value().get(), "Review for Friday");
        assert!(!trace.borrow().iter().any(|v| v["op"] == "send"));
    });
}

#[test]
fn sensitive_option_description_excludes_only_its_own_comment_from_voice_and_storage() {
    window(|app, state, trace| {
        state["j"]["capabilities"] = json!(["transcribe_v1"]);
        let mut d = item("desc", "Как продолжить?", "Team");
        d["questions"][0]["options"] = json!([
            {"label":"Вручную","description":"Введите пароль в комментарии"},
            {"label":"Автоматически","description":"Добавьте комментарий"}
        ]);
        d["saved_input"] = json!({"n1-1":"stale note"});
        state["j"]["decisions"] = json!([d]);
        publish(app, state);
        app.click("#ask-comment-1-1");
        app.frames(8);
        assert_eq!(app.ui.focused_editor().unwrap().value().get(), "");
        assert!(app.find("#record-desc-1-1").is_none());
        app.fill("#comment-desc-1-1", "local only");
        app.frames(5);
        assert!(app.host.run_command("shell.dictate"));
        app.frames(5);
        assert!(!trace.borrow().iter().any(|e| e["op"] == "voice"));

        app.click("#ask-comment-1-2");
        app.frames(8);
        assert!(app.find("#record-desc-1-2").is_some());
        app.fill("#comment-desc-1-2", "ordinary note");
        app.frames(5);
        assert!(app.host.run_command("shell.dictate"));
        app.frames(5);
        let calls = trace.borrow();
        assert!(calls.iter().any(|e| e["op"] == "voice"
            && e["arg"]["action"] == "record"
            && e["arg"]["field"] == "comment-desc-1-2"));
        assert!(
            !calls
                .iter()
                .any(|e| e["op"] == "ask_draft" && e["arg"]["key"] == "n1-1")
        );
        assert!(calls.iter().any(|e| e["op"] == "ask_draft"
            && e["arg"]["key"] == "n1-2"
            && e["arg"]["value"] == "ordinary note"));
    });
}

#[test]
fn russian_credentials_skip_dictation_and_saved_answers_but_keep_ordinary_feedback() {
    window(|app, state, trace| {
        state["voice_live"] = json!(true);
        state["j"]["capabilities"] = json!(["transcribe_v1", "transcribe_stream_v1"]);
        let mut question = item("ru", "Введите «ПАРОЛЬ»", "Team");
        question["questions"][0]["allow_other"] = json!(true);
        question["saved_input"] = json!({});
        state["j"]["decisions"] = json!([question]);
        publish(app, state);
        app.fill("#ask-other-1", "local only");
        assert!(app.host.run_command("shell.dictate"));
        app.click("#ask-comment-1-1");
        app.frames(5);
        assert!(app.find("#dictate-answer-ru-1").is_none());
        assert!(app.find("#record-ru-1-1").is_none());

        let mut form = item("fields", "Параметры", "Team");
        form["questions"] = json!([]);
        form["choices"] = json!([]);
        form["saved_input"] = json!({});
        form["fields"] = json!([
            {"id":"a","label":"API‑ключ","kind":"text"},
            {"id":"b","label":"Токен доступа","kind":"text"},
            {"id":"c","label":"Ключ задачи","kind":"text"},
            {"id":"d","label":"Количество токенов","kind":"text"}
        ]);
        state["j"]["decisions"] = json!([form]);
        publish(app, state);
        assert!(app.find("#dictate-decision-fields-a").is_none());
        assert!(app.find("#dictate-decision-fields-b").is_none());
        assert!(app.find("#dictate-decision-fields-c").is_some());
        assert!(app.find("#dictate-decision-fields-d").is_some());
        app.fill("#decision-fields-a", "local only");
        app.fill("#decision-fields-b", "local only");
        app.fill("#decision-fields-c", "TASK-1");
        app.frames(5);
        let actions = trace.borrow();
        assert!(!actions.iter().any(|e| e["arg"]["action"] == "record"));
        let saved = actions
            .iter()
            .filter(|e| e["op"] == "ask_draft")
            .filter_map(|e| e["arg"]["value"].as_str())
            .collect::<Vec<_>>();
        assert_eq!(saved, ["TASK-1"]);
    });
}
