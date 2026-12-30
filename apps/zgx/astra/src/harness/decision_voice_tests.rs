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
        assert_eq!(app.tree().matches("#voice-preview").count(), 1);
        assert_eq!(app.tree().matches("#voice-append").count(), 1);
        assert!(app.tree().contains("Insert into comment"));
        crate::ui_tests::capture(app, "16-worker-comment", 1320, 846);
        app.click("#voice-append");
        app.frames(6);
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
        state["j"]["transcript_id"] = json!(1);
        state["j"]["transcript"] = json!("This message belongs only to the review group.");
        publish(app, state);
        assert_eq!(app.tree().matches("#voice-append").count(), 1);
        state["j"]["decisions"] = json!([item("b", "Check the translation?", "Team › Translator")]);
        publish(app, state);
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
        state["j"]["transcript_id"] = json!(8);
        state["j"]["transcript"] = json!("Prefer the shorter heading.");
        publish(app, state);
        assert!(!app.tree().contains("Insert into comment"));
        assert_eq!(app.tree().matches("#voice-append").count(), 1);
        app.click("#ask-next-request");
        app.frames(5);
        app.click("#ask-comment-1-2");
        app.frames(5);
        app.click("#select-b-1-2");
        app.frames(5);
        assert_eq!(app.tree().matches("#voice-append").count(), 1);
        assert!(app.tree().contains("Insert into comment"));
        assert!(app.host.run_command("dismiss"));
        app.frames(6);
        assert!(app.find("#voice-append").is_none());
        assert!(app.find("#review-voice-comment").is_some());
        app.click("#review-voice-comment");
        app.frames(5);
        assert_eq!(app.tree().matches("#voice-append").count(), 1);
        app.click("#voice-append");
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
        assert!(
            !sent
                .iter()
                .any(|v| v["op"] == "send" || (v["op"] == "voice" && v["arg"]["action"] != "claim"))
        );
        assert!(sent.iter().any(|v| v["op"] == "voice"
            && v["arg"]["action"] == "claim"
            && v["arg"]["decision"] == "b"));
        drop(sent);
        state["j"]["decisions"] = json!([]);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        assert_eq!(app.tree().matches("Transcribing…").count(), 1);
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
        app.click("#dictate-queue-same");
        state["recording"] = json!(true);
        publish(app, state);
        app.click("#queue-save-same");
        app.click("#finish-queue-same");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        app.click("#queue-save-same");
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
        app.click("#queue-save-same");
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
        app.click("#ask-next-request");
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
        app.click("#ask-previous-request");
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
