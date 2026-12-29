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
fn readonly_and_sensitive_fields_offer_no_microphone() {
    let (Shell { mut app, actions }, _) = header::populated(1024.);
    let _ = report(&mut app, r#"root = Input("note", "Notes")"#, true);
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
