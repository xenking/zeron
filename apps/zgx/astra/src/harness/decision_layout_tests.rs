use super::*;
use jcode_applet_types::compile_express;

fn form(w: &mut Worker, source: &str, revision: u64) {
    let mut request = ask("details", revision);
    request["questions"] = json!([]);
    request["body"] = json!(compile_express(source).unwrap());
    event(w, request);
}

const RELEASE: &str = r#"root = Card("Release details", [
    Stack([
        Input("name","Name",{"field":{"label":"Name","required":true,"default":"Preview"}}),
        Input("runs","Count",{"field":{"label":"Runs","mode":"number","min":1,"max":8,"default":2}})
    ],{"direction":"horizontal"}),
    Input("note","Changes",{"multiline":true,"field":{"label":"Feedback","required":true,"min_length":3}})
])"#;

#[test]
fn structured_ask_validates_in_place_and_delivers_only_typed_values() {
    let requests = fixture(true, |w| {
        form(w, RELEASE, 2);
        native::window(|app, state, trace| {
            let d = &w.view.decisions[0];
            assert!(!d.blocked && d.questions.is_empty());
            let mut card = json!(d);
            card["source"] = state["token"].clone();
            state["j"]["decisions"] = json!([card]);
            state["j"]["capabilities"] = json!(["transcribe_v1"]);
            state["draft"]["text"] = json!("Unrelated draft");
            native::publish(app, state);
            let id = |name| format!("#decision-{}-{name}", d.stamp);
            let submit = format!("#submit-{}", d.stamp);
            let left = app.bounds(&id("name"));
            let right = app.bounds(&id("runs"));
            assert_eq!(left.y, right.y);
            assert!(left.x + left.width <= right.x);
            assert_eq!(app.text(&id("name")), "Preview");
            assert_eq!(app.text(&id("runs")), "2");
            app.fill(&id("runs"), "10");
            app.click(&submit);
            app.frames(15);
            assert!(app.tree().contains("Maximum 8"));
            assert!(app.tree().contains("Required"));
            assert!(!trace.borrow().iter().any(|c| c["op"] == "decision"));
            crate::ui_tests::capture(app, "ask-layout-errors", 1320, 846);
            app.fill(&id("runs"), "4");
            let note = "Review ✅\nOne more pass";
            app.fill(&id("note"), note);
            app.frames(15);
            assert!(!app.tree().contains("Maximum 8"));
            assert_eq!(app.text("#draft"), "Unrelated draft");
            crate::ui_tests::capture(app, "ask-layout-wide", 1320, 846);
            app.ui.scene.borrow_mut().resize(735., 730.);
            app.frames(18);
            assert!(app.bounds(&id("name")).y < app.bounds(&id("runs")).y);
            let rendered = app.texts().join("\n");
            assert!(note.lines().all(|line| rendered.contains(line)));
            crate::ui_tests::capture(app, "ask-layout-narrow", 735, 730);
            app.click(&submit);
            app.frames(12);
            let calls = trace.borrow();
            let mut answers = calls.iter().filter(|c| c["op"] == "decision");
            let reply = &answers.next().unwrap()["arg"]["votes"][0];
            assert!(answers.next().is_none());
            assert!(!calls.iter().any(|c| c["op"] == "send"));
            w.decide(vec![serde_json::from_value(reply.clone()).unwrap()])
                .unwrap();
        });
    });
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["req"], "ask_response");
    let answer = &requests[0]["response"];
    assert_eq!(answer["revision"], 2);
    assert_eq!(
        answer["fields"],
        json!({"name":"Preview","runs":4,"note":"Review ✅\nOne more pass"})
    );
}

#[test]
fn structured_choices_clear_defaults_and_keep_real_booleans() {
    let requests = fixture(true, |w| {
        form(
            w,
            r#"root = Card("Build options", [
            Select("targets", [{"label":"Mac","value":"apple"},{"label":"Linux","value":"linux"}],
                {"field":{"label":"Targets","mode":"multiple","required":true,"default":["apple"]}}),
            Select("channel", [{"label":"Beta","value":"preview"},{"label":"Stable","value":"release"}],
                {"field":{"label":"Channel","mode":"dropdown","default":"preview"}}),
            Toggle("Notify","notify",{"field":{"label":"Notify"}})
        ])"#,
            3,
        );
        native::window(|app, state, trace| {
            let d = &w.view.decisions[0];
            assert!(!d.blocked);
            let mut card = json!(d);
            card["source"] = state["token"].clone();
            state["j"]["decisions"] = json!([card]);
            native::publish(app, state);
            let submit = format!("#submit-{}", d.stamp);
            app.click(r#"role:checkbox "Mac""#);
            app.frames(12);
            app.click(&submit);
            app.frames(12);
            assert!(app.tree().contains("Required"));
            assert!(!trace.borrow().iter().any(|c| c["op"] == "decision"));
            app.click(r#"role:checkbox "Linux""#);
            app.click(r#"role:button "Clear selection""#);
            app.frames(12);
            crate::ui_tests::capture(app, "ask-layout-choices", 1320, 846);
            app.click(&submit);
            app.frames(12);
            let calls = trace.borrow();
            let reply = &calls.iter().find(|c| c["op"] == "decision").unwrap()["arg"]["votes"][0];
            w.decide(vec![serde_json::from_value(reply.clone()).unwrap()])
                .unwrap();
        });
    });
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0]["response"]["fields"],
        json!({"targets":["linux"],"notify":false})
    );
}

#[test]
fn structured_questions_cannot_create_actions_or_reuse_values_after_revision() {
    fixture(true, |w| {
        form(
            w,
            r#"root = Card("Check",[Input("name","",{"field":{"label":"Name"}}),Button("Go","go")])"#,
            1,
        );
        assert!(w.view.decisions[0].blocked);
        form(w, RELEASE, 2);
        let mut old = vote(w, "ask:details", "");
        old.choice = None;
        old.fields = Some(
            [
                ("name".into(), json!("Preview")),
                ("note".into(), json!("valid")),
            ]
            .into(),
        );
        form(w, RELEASE, 3);
        assert!(w.decide(vec![old]).is_err());
    });
}
