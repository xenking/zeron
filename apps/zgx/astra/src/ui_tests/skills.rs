use super::*;
use serde_json::Value as Json;
use std::{cell::RefCell, rc::Rc};

type Events = Rc<RefCell<Vec<Json>>>;
fn fixture(width: f32) -> (TestApp, Json, Events) {
    let dir = tempfile::tempdir().unwrap();
    let store = crate::profile::Store::open(dir.path().join("profile")).unwrap();
    let mut state = Desktop::new(store).unwrap().state();
    let actions = Events::default();
    let output = actions.clone();
    let mut app = TestApp::new(|rt| {
        let host = ScriptHost::new(
            rt,
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui/app.luau"),
        );
        host.shared("window", "main");
        host.shared("platform", "macos");
        host.shared("jcode", true);
        crate::shell_services(&host);
        host.shared("astra", Value::from_json(&state.to_string()).unwrap());
        host.action("astra", move |event| {
            output
                .borrow_mut()
                .push(serde_json::from_str(&event.to_json()).unwrap());
        });
        host.window_size(rt.signal((width, 840.)));
        host
    });
    app.ui.scene.borrow_mut().resize(width, 840.);
    crate::desktop::voice_editor::install(&app.host, &app.ui);
    app.frames(8);
    state["token"] = json!("skill-a");
    state["j"]["online"] = json!(true);
    state["j"]["status"] = json!("idle");
    state["j"]["session_id"] = json!("session-one");
    state["j"]["catalog"] = json!([{"id":"session-one","title":"Review","status":"idle"}]);
    state["j"]["capabilities"] = json!([
        "runtime_commands",
        "skill_message_v1",
        "session_tools",
        "transcribe_v1"
    ]);
    state["j"]["skills"] = json!([{"name":"plan","mode":true},{"name":"inspect","source":"project","description":"Check output"}]);
    state["j"]["skill_context"]["pinned"] = json!(["quiet", "plan"]);
    apply(&mut app, &state);
    (app, state, actions)
}

fn apply(app: &mut TestApp, state: &Json) {
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(12);
    assert_eq!(app.error(), None);
}

fn show(app: &mut TestApp, name: &str) {
    app.host
        .shared("astra.panel", Value::Nil)
        .set(Value::from(name));
    app.frames(12);
    assert_eq!(app.error(), None);
}

#[test]
fn native_slash_enter_selects_a_next_prompt_skill_without_sending_or_losing_pins() {
    let (mut app, _, events) = fixture(832.);
    let tree = app.tree();
    assert_eq!(tree.matches("#jcode-composer-menu").count(), 1, "{tree}");
    assert!(tree.contains("quiet, plan · Pinned"));
    app.fill("#draft", "/insp");
    app.frames(10);
    assert!(app.tree().contains("inspect"), "{}", app.tree());
    app.keys("Enter");
    app.frames(12);
    assert_eq!(app.error(), None);
    let actions = events.borrow();
    assert!(
        actions.iter().any(|e| e["op"] == "draft"
            && e["arg"]["skill"] == "inspect"
            && e["arg"]["pinned"] == false),
        "{actions:?}"
    );
    assert!(
        actions
            .iter()
            .all(|e| e["op"] != "send" && e["arg"]["kind"] != "pin_skill")
    );
    assert!(app.tree().contains("quiet, plan · Pinned"));
}

#[test]
fn native_skills_show_pending_changes_phase_source_and_complete_advice() {
    let (mut app, mut state, events) = fixture(1320.);
    state["j"]["skill_context"]["pending"] = json!([{"name":"review","enabled":true}]);
    state["j"]["skill_context"]["advice"] = json!({
        "mode_states":[{"mode":"plan","state":"test","label":"Testing","source":"todo"}],
        "suggestion":{"id":"test-id","skill":"inspect","reason":"The second change has no regression coverage.","is_mode":false}
    });
    apply(&mut app, &state);
    show(&mut app, "Skills");
    let tree = app.tree();
    for label in [
        "Will pin review",
        "Testing",
        "todo",
        "Skill source · project",
        "The second change has no regression coverage.",
    ] {
        assert!(tree.contains(label), "{label}: {tree}");
    }
    app.click("#skill-accept");
    app.frames(5);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "suggestion"
                && e["arg"]["action"] == "accept"
                && e["arg"]["id"] == "test-id")
    );
}

#[test]
fn native_tools_show_only_explicit_local_controls_and_attach_the_reviewed_receipt() {
    let (mut app, mut state, events) = fixture(1320.);
    state["j"]["details"] = json!([{"name":"lookup","description":"Search the catalog"}]);
    apply(&mut app, &state);
    show(&mut app, "Tools");
    assert!(!app.tree().contains("#mcp-list"));
    assert!(app.tree().contains("Search the catalog"));
    state["j"]["skill_context"]["local_mcp"] = json!(true);
    state["j"]["skill_context"]["mcp"] = json!([
        {"name":"docs","enabled":false,"transport":"Local","revision":"revision-one","tools":[],"skills":[]},
        {"name":"lookup","enabled":true,"transport":"Local","revision":"revision-two","tools":[{"name":"verify"}],"skills":[]}
    ]);
    apply(&mut app, &state);
    assert!(app.tree().contains("docs · Disabled"));
    assert!(app.tree().contains("lookup · Enabled"));
    assert!(!events.borrow().iter().any(|e| e["arg"]["kind"] == "mcp"));
    app.click(r#"role:button "Enable startup""#);
    app.frames(6);
    assert!(!events.borrow().iter().any(|e| e["arg"]["kind"] == "mcp"));
    app.click(r#"role:button "Confirm""#);
    app.frames(6);
    assert!(events.borrow().iter().any(|e| e["arg"]["kind"] == "mcp"
        && e["arg"]["action"] == "enable"
        && e["arg"]["revision"] == "revision-one"
        && e["arg"]["server"] == "docs"));
    events.borrow_mut().clear();
    state["j"]["skill_context"]["preview"] = json!({"uri":"skill://team/docs/SKILL.md","server":"docs","receipt":"snapshot","text":"# Review then attach"});
    apply(&mut app, &state);
    assert!(app.tree().contains("Review then attach"));
    assert!(!events.borrow().iter().any(|e| e["arg"]["kind"] == "mcp"));
    app.click("#mcp-attach");
    app.frames(6);
    assert!(events.borrow().iter().any(|e| e["op"] == "attach_skill"
        && e["arg"]["receipt"] == "snapshot"
        && e["arg"]["uri"] == "skill://team/docs/SKILL.md"
        && e["arg"].get("text").is_none()));
}

#[test]
fn changing_voice_provider_requires_confirmation_and_discard_preserves_draft() {
    let (mut app, mut state, events) = fixture(1320.);
    state["draft"]["text"] = json!("Keep these words");
    state["j"]["local_voice_settings"] = json!(true);
    state["j"]["voice"] = json!({"backend":"auto","superwhisper":true,"bridge":false});
    apply(&mut app, &state);
    assert!(app.host.run_command("voice"));
    app.frames(24);
    assert_eq!(app.error(), None);
    assert!(app.tree().contains("Bridge not found"), "{}", app.tree());
    capture(&mut app, "15-voice-settings", 1320, 840);
    app.click(r#"role:button "Transcription service""#);
    app.frames(10);
    assert!(app.tree().contains("Soniox"), "{}", app.tree());
    app.click(r#"~"Soniox""#);
    app.frames(6);
    assert!(!events.borrow().iter().any(|e| e["op"] == "voice"));
    app.click("#voice-save");
    app.frames(6);
    assert!(events.borrow().iter().any(|e| e["op"] == "voice"
        && e["arg"]["backend"] == "soniox"
        && e["arg"]["expected"] == "auto"));
    app.keys("Escape");
    app.frames(18);
    state["j"]["transcript_id"] = json!(1);
    state["j"]["transcript"] = json!("Do not append this");
    apply(&mut app, &state);
    app.click("#voice-discard");
    app.frames(6);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "dismiss_transcript")
    );
    assert!(!events.borrow().iter().any(|e| {
        e["op"] == "send"
            || e["arg"]["text"]
                .as_str()
                .is_some_and(|s| s.contains("append this"))
    }));
    assert!(app.tree().contains("Keep these words"));
    assert_eq!(app.error(), None);
}

#[test]
fn a_full_local_clip_waits_for_explicit_finish_and_no_longer_counts_time() {
    let (mut app, mut state, events) = fixture(1320.);
    state["recording"] = json!(true);
    apply(&mut app, &state);
    let meter = json!({"token":state["token"],"field":"","limit":true});
    app.host
        .shared("astra.voice", Value::Nil)
        .set(Value::from_json(&meter.to_string()).unwrap());
    app.frames(12);
    assert!(app.find("#voice-limit").is_some());
    assert!(app.find("#voice-wave").is_none());
    assert!(!events.borrow().iter().any(|e| e["op"] == "voice"));
    capture(&mut app, "voice-62-local-limit", 1320, 840);
    app.click("#voice-finish");
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["op"] == "voice" && e["arg"]["action"] == "finish")
    );
}

#[test]
fn entering_settings_cancels_an_active_microphone_without_submitting() {
    let (mut app, mut state, events) = fixture(1320.);
    state["recording"] = json!(true);
    apply(&mut app, &state);
    assert!(app.find("#voice-finish").is_some());
    assert!(app.host.run_command("voice"));
    app.frames(20);
    let events = events.borrow();
    assert_eq!(
        events
            .iter()
            .filter(|e| e["op"] == "voice" && e["arg"]["action"] == "cancel")
            .count(),
        1
    );
    assert!(
        !events
            .iter()
            .any(|e| e["op"] == "send" || e["arg"]["action"] == "finish")
    );
}

#[test]
fn live_voice_preference_only_changes_the_next_eligible_recording() {
    let (mut app, mut state, events) = fixture(1320.);
    state["j"]["local_voice_settings"] = json!(true);
    state["j"]["voice"] = json!({"backend":"soniox","superwhisper":false,"bridge":false});
    state["voice_live"] = json!(false);
    apply(&mut app, &state);
    assert!(app.host.run_command("voice"));
    app.frames(24);
    let switch = r#"role:switch "Live dictation""#;
    assert!(app.find(switch).is_none());
    state["voice_live"] = json!(true);
    apply(&mut app, &state);
    capture(&mut app, "voice-62-settings", 1320, 840);
    app.click(switch);
    app.keys("Escape");
    app.frames(20);
    assert!(!events.borrow().iter().any(|e| e["op"] == "voice"));
    app.click("#voice-start");
    app.frames(8);
    assert!(events.borrow().iter().any(|e| e["op"] == "voice"
        && e["arg"]["action"] == "record"
        && e["arg"]["live"] == false));
}

#[test]
fn dictation_blocks_enter_and_queue_shortcut_only_in_its_own_tab() {
    let (mut app, mut state, events) = fixture(1320.);
    state["j"]["running"] = json!(true);
    state["j"]["queue"] = json!([{"id":"first","text":"A","mode":"queue"}]);
    let mut other = state.clone();
    // The same session ID can exist on two different machines.
    other["token"] = json!("skill-b");
    other["j"]["queue"][0]["id"] = json!("second");
    for phase in ["recording", "transcribing", "preview"] {
        state["recording"] = json!(phase == "recording");
        state["j"]["transcribing"] = json!(phase == "transcribing");
        state["j"]["transcript"] = if phase == "preview" {
            json!("Spoken")
        } else {
            Json::Null
        };
        state["draft"]["text"] = json!("Keep this draft");
        apply(&mut app, &state);
        app.fill("#draft", "Keep this draft");
        events.borrow_mut().clear();
        app.keys("Enter");
        app.keys("cmd+Enter");
        app.frames(8);
        assert!(app.tree().contains("Keep this draft"), "{phase}");
        app.fill("#draft", "");
        app.keys("cmd+Enter");
        app.frames(8);
        assert!(
            events
                .borrow()
                .iter()
                .all(|e| e["op"] != "send" && e["arg"]["kind"] != "interrupt"),
            "{phase}"
        );
    }
    apply(&mut app, &other);
    app.click("#draft");
    app.keys("cmd+Enter");
    app.frames(8);
    let actions = events.borrow();
    let interrupts = actions
        .iter()
        .filter(|e| e["arg"]["kind"] == "interrupt")
        .collect::<Vec<_>>();
    assert_eq!(interrupts.len(), 1, "{actions:?}");
    assert_eq!(interrupts[0]["token"], "skill-b");
    assert_eq!(interrupts[0]["arg"]["id"], "second");
    assert_eq!(app.error(), None);
}

#[test]
fn native_disclosure_keeps_the_full_dictation_draft_and_position_per_tab() {
    let (mut app, mut state, events) = fixture(1320.);
    let text = "Long recorded sentence. ".repeat(160) + "last word";
    state["draft"]["text"] = json!("Unsent edits");
    state["j"]["transcript"] = json!(text);
    state["j"]["transcript_id"] = json!(7);
    apply(&mut app, &state);
    assert!(!app.tree().contains("Dictation ready"));
    app.scroll("#voice-preview", 460.);
    app.frames(12);
    let position = app.host.shared("astra.voice.offset.skill-a.7", Value::Nil);
    let before = position.get().to_json();
    assert!(before.parse::<f64>().unwrap() > 0., "{before}");
    app.click("#voice-expand");
    app.frames(8);
    let mut other = state.clone();
    other["token"] = json!("skill-b");
    other["j"]["transcript"] = Json::Null;
    other["draft"]["text"] = json!("Other edits");
    apply(&mut app, &other);
    assert!(!app.tree().contains("#voice-preview"));
    apply(&mut app, &state);
    app.click("#voice-expand");
    app.frames(8);
    assert_eq!(position.get().to_json(), before);
    assert!(app.tree().contains("Unsent edits"));
    app.click("#voice-append");
    app.frames(12);
    let expected = format!("Unsent edits {text}");
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["op"] == "draft" && e["arg"]["text"] == expected)
    );
    assert!(!events.borrow().iter().any(|e| e["op"] == "send"));
    assert_eq!(app.error(), None);
}

#[test]
fn dictation_is_inline_and_never_opens_or_shrinks_the_chat() {
    for width in [832, 1320] {
        let (mut app, mut state, events) = fixture(width as f32);
        state["j"]["session_id"] = Json::Null;
        state["j"]["catalog"] = json!([]);
        state["j"]["skill_context"]["pinned"] = json!([]);
        state["j"]["transcript_id"] = json!(2);
        state["j"]["transcript"] = json!("Check the release notes before publishing.");
        state["draft"]["cwd"] = json!("/tmp/Workspace");
        apply(&mut app, &state);
        app.frames(40);
        assert_eq!(
            app.host.shared("astra.panel", Value::Nil).get().to_json(),
            "\"\""
        );
        let tree = app.tree();
        for duplicate in [
            "Dictation ready",
            "Check local voice settings",
            "Alerts",
            "Cache",
            "SuperWhisper",
        ] {
            assert!(!tree.contains(duplicate), "{tree}");
        }
        assert!(tree.contains("Check the release notes"), "{tree}");
        capture(&mut app, &format!("14-dictation-{width}"), width, 840);
        app.click("#voice-append");
        app.frames(12);
        assert!(
            events
                .borrow()
                .iter()
                .any(|e| e["op"] == "draft" && e["arg"]["text"] == state["j"]["transcript"])
        );
        assert!(events.borrow().iter().all(|e| e["op"] != "send"));
    }
}
