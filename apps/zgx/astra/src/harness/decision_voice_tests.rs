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
        app.fill("#comment-a-direct", "Please");
        app.click("#record-a-direct");
        state["recording"] = json!(true);
        publish(app, state);
        assert!(app.find("#finish-a-direct").is_some());
        assert!(app.find("#finish-b-direct").is_none());
        app.click("#cancel-a-direct");
        state["recording"] = json!(false);
        publish(app, state);
        app.click("#record-a-direct");
        state["recording"] = json!(true);
        publish(app, state);
        app.click("#finish-a-direct");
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
        app.click("#choice-1");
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
            votes[0]["arg"]["votes"][0]["comment"],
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
        app.click(r#"role:button "Preview""#);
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
        assert!(app.find("#select-b-direct").is_none());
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
        app.click("#select-b-direct");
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
        app.click("#choice-b-2");
        app.frames(5);
        let sent = trace.borrow();
        let votes: Vec<_> = sent.iter().filter(|v| v["op"] == "decision").collect();
        assert_eq!(votes.len(), 1);
        assert_eq!(votes[0]["arg"]["votes"][0]["stamp"], "b");
        assert_eq!(
            votes[0]["arg"]["votes"][0]["comment"],
            "Prefer the shorter heading."
        );
        assert!(
            !sent
                .iter()
                .any(|v| matches!(v["op"].as_str(), Some("voice" | "send")))
        );
        drop(sent);
        state["j"]["decisions"] = json!([]);
        state["j"]["transcribing"] = json!(true);
        publish(app, state);
        assert_eq!(app.tree().matches("Transcribing…").count(), 1);
    });
}
