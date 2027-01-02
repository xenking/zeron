use super::*;
use serde_json::Value as Json;
use std::{cell::RefCell, rc::Rc};

type Events = Rc<RefCell<Vec<Json>>>;
pub(super) fn fixture(width: f32) -> (TestApp, Json, Events) {
    fixture_with(width, |_| {})
}

pub(super) fn fixture_with(
    width: f32,
    install: impl FnOnce(&ScriptHost),
) -> (TestApp, Json, Events) {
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
        install(&host);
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

pub(super) fn apply(app: &mut TestApp, state: &Json) {
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(12);
    assert_eq!(app.error(), None);
}

fn show(app: &mut TestApp, name: &str) {
    assert!(app.host.run_command(&name.to_lowercase()));
    app.frames(22);
    assert_eq!(app.error(), None);
    assert!(!app.shown("#session-action"));
    assert!(app.shown("#composer-menu-back"), "{}", app.tree());
}

fn resize(app: &mut TestApp, surface: &str, list: &str) {
    use zgx::input::{InputEvent, PointerButton};
    let id = format!("#{surface}-resize");
    let grip = format!("{id}-grip");
    app.frames(20);
    let h = app.bounds(list).height;
    assert!(app.find(&grip).is_none());
    app.hover(&id);
    app.frames(5);
    let (x, y) = zgx_script::driver::middle(app.bounds(&grip));
    capture(app, &format!("{surface}-resize"), 1320, 840);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.frames(2);
    app.ui.dispatch(InputEvent::PointerMove { x, y: y + 54. });
    app.frames(4);
    app.ui.dispatch(InputEvent::PointerUp {
        x,
        y: y + 54.,
        button,
    });
    app.frames(32);
    assert_eq!(app.error(), None);
    let after = app.bounds(list).height;
    assert!((h - after - 54.).abs() < 2., "{id}: {h} -> {after}");
}

#[test]
fn scrollable_suggestions_and_modes_keep_the_draft_and_keyboard_after_drag() {
    let (mut app, mut state, events) = fixture(1320.);
    prepare_text(&mut app, 1320, 840);
    state["j"]["skills"] = json!(
        (0..30)
            .map(|i| json!({"name":format!("topic{i:02}"),"mode":true}))
            .collect::<Vec<_>>()
    );
    apply(&mut app, &state);
    app.fill("#draft", "/topic");
    let editor = app.ui.focused_editor().unwrap();
    assert_eq!(editor.value().get(), "/topic");
    resize(&mut app, "mention", "#mention-list");
    assert_eq!(editor.value().get(), "/topic", "{:?}", events.borrow());
    assert_eq!(app.ui.focused_editor().unwrap().node, editor.node);
    app.fill("#draft", "/topic07");
    app.frames(12);
    assert!(app.find("#mention-resize").is_none());
    app.fill("#draft", "/mode ");
    resize(&mut app, "mode", "#mode-scroll");
    for _ in 0..14 {
        app.keys("ArrowDown");
    }
    app.frames(8);
    let scroll = app.find("#mode-scroll").unwrap();
    assert!(app.ui.scroll_report(scroll).unwrap().0 > 0.);
    app.keys("Escape");
    app.frames(8);
    assert!(app.find("#mode-picker").is_none());
    assert!(!events.borrow().iter().any(|e| e["op"] == "send"));
}

#[test]
fn side_reply_and_context_show_the_grip_only_for_overflow() {
    let (mut app, mut state, events) = fixture(1320.);
    prepare_text(&mut app, 1320, 840);
    state["draft"]["text"] = json!("Unsent review");
    state["j"]["side"] =
        json!({"id":"side","turns":[{"question":"Where?","answer":"In the new project."}]});
    apply(&mut app, &state);
    assert!(app.find("#side-scroll").is_some() && app.find("#side-resize").is_none());
    state["j"]["side"]["turns"][0]["answer"] =
        json!("Follow the highlighted changes.\n".repeat(24));
    apply(&mut app, &state);
    resize(&mut app, "side", "#side-scroll");
    state["j"]["side"] = Json::Null;
    state["j"]["budget"] = json!(16384);
    state["j"]["prompt_tokens"] = json!(7024);
    state["j"]["details"] = json!({"categories":(0..25).map(|i|json!({"kind":format!("tool_{i}"),"tokens":100})).collect::<Vec<_>>()});
    apply(&mut app, &state);
    app.click("#composer-context");
    app.frames(24);
    assert!(app.find("#context-scroll").is_none() && app.find("#context-resize").is_none());
    app.click("#context-breakdown");
    resize(&mut app, "context", "#context-scroll");
    app.click("#context-breakdown");
    app.frames(12);
    assert!(app.find("#context-scroll").is_none() && app.find("#context-resize").is_none());
    app.keys("Escape");
    assert_eq!(app.text("#draft"), "Unsent review");
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| e["op"] == "send" || e["arg"]["kind"] == "side")
    );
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
            && e["arg"]["pins"].as_array().is_none_or(Vec::is_empty)),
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
    show(&mut app, "Mode");
    assert!(app.tree().contains("Pin after this turn"));
    assert!(app.tree().contains("Pinned · Testing"));
    assert!(app.find("#skill-cancel-review").is_some());
    assert!(app.find("#skill-pin-plan").is_some());
    app.click("#skill-title-plan");
    app.frames(12);
    assert!(app.tree().contains("Phase · test · todo"));
    app.click("#skill-cancel-review");
    app.frames(5);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "cancel_pin" && e["arg"]["name"] == "review")
    );
    show(&mut app, "Skills");
    let tree = app.tree();
    for label in [
        "Suggested",
        "Project",
        "The second change has no regression coverage.",
    ] {
        assert!(tree.contains(label), "{label}: {tree}");
    }
    assert_eq!(tree.matches("#skill-row-inspect").count(), 1);
    capture(&mut app, "skills-advice", 1320, 840);
    app.click("#skill-title-inspect");
    app.frames(12);
    assert!(app.find("#skill-details-plan").is_none());
    assert!(app.find("#skill-details-inspect").is_some());
    assert!(app.find("#skill-accept").is_some());
    assert!(app.tree().contains("Check output"));
    capture(&mut app, "skills-advice-expanded", 1320, 840);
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
fn native_skills_follow_current_advice_and_confirmed_pins() {
    let (mut app, mut state, events) = fixture(1320.);
    let recommendation =
        |id: &str| json!({"id":id,"skill":"inspect","reason":"Check the changes.","is_mode":false});
    state["j"]["skill_context"]["advice"]["suggestion"] = recommendation("old");
    apply(&mut app, &state);
    show(&mut app, "Mode");
    events.borrow_mut().clear();
    app.click("#skills-refresh");
    app.click("#skill-pin-plan");
    app.frames(10);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "skill_catalog")
    );
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "pin_skill"
                && e["arg"]["name"] == "plan"
                && e["arg"]["enabled"] == false)
    );
    show(&mut app, "Skills");
    state["j"]["skill_context"]["advice"]["suggestion"] = recommendation("current");
    apply(&mut app, &state);
    app.click(r#"role:button "Mute suggestions""#);
    app.frames(10);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "suggestion"
                && e["arg"]["action"] == "mute"
                && e["arg"]["id"] == "current")
    );
    state["j"]["skill_context"]["advice"]["muted"] = json!(true);
    apply(&mut app, &state);
    assert!(app.find("#skill-accept").is_none());
    assert!(app.find("#skill-row-inspect").is_some());
    app.click(r#"role:button "Resume skill suggestions""#);
    app.frames(10);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "suggestion" && e["arg"]["action"] == "unmute")
    );
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| e["op"] == "send" || e["arg"]["id"] == "old")
    );
    assert_eq!(app.error(), None);
}

#[test]
fn native_skills_search_and_details_stay_compact_and_keep_the_draft() {
    let (mut app, mut state, events) = fixture(1320.);
    prepare_text(&mut app, 1320, 840);
    state["draft"]["text"] = json!("Check these changes");
    state["draft"]["skill"] = json!("inspect");
    let mut rows = vec![
        json!({"name":"inspect","source":"project","description":"Review changes for regressions."}),
        json!({"name":"plan","mode":true,"description":"Create a plan before changing files."}),
        json!({"name":"release-notes","source":"user","package":"pstack","path":"/demo/extensions/pstack/release-notes/SKILL.md","description":format!("Summarize the changes since the last release.\n{}End of instructions.", "Compare commits against the previous tag. ".repeat(12))}),
        json!({"name":"release-notes","source":"duplicate"}),
        json!({"name":"code-review","source":"project","package":"EGM","description":"Review changed files and identify missing tests."}),
        json!({"name":"write-docs","description":"Update public guides and examples."}),
        json!({"name":"debug","description":"Trace an error to its source."}),
    ];
    rows.extend((0..50).map(|i| json!({"name":format!("project-{i:02}"),"description":"Inspect a project configuration without changing it."})));
    state["j"]["skills"] = json!(rows);
    apply(&mut app, &state);
    show(&mut app, "Skills");
    app.frames(18);
    capture(&mut app, "skills-catalog", 1320, 840);
    let tree = app.tree();
    assert_eq!(
        tree.matches("#skill-row-release-notes").count(),
        1,
        "{tree}"
    );
    assert!(
        tree.contains("Next prompt only") && app.find("#skill-clear-inspect").is_some(),
        "{tree}"
    );
    for noise in [
        "Use once",
        "Queue once",
        "No confirmed session modes",
        "Available skills",
        "duplicate",
        "Jcode recommendation",
    ] {
        assert!(!tree.contains(noise), "{noise} in {tree}");
    }
    let summary = app.bounds("#skill-summary-release-notes");
    let row = app.bounds("#skill-row-release-notes");
    let info = app.bounds("#skill-title-release-notes");
    let pin = app.bounds("#skill-pin-release-notes");
    assert!(
        summary.width > 160. && summary.height <= 22. && row.height <= 60.,
        "{summary:?} {row:?}"
    );
    assert!(summary.x + summary.width <= info.x + 1. && info.x + info.width <= pin.x + 1.);
    assert!((0.0..=10.).contains(&(row.x + row.width - pin.x - pin.width)));
    app.click("#skill-title-release-notes");
    app.frames(18);
    assert!(app.bounds("#skill-details-release-notes").height > 70.);
    capture(&mut app, "skills-details", 1320, 840);
    assert_eq!(
        app.text("#skill-location-release-notes"),
        "pstack · User · /demo/extensions/pstack/release-notes/SKILL.md"
    );
    app.click("#skill-title-release-notes");
    app.frames(10);
    assert!(app.find("#skill-details-release-notes").is_none());
    let top = app.bounds("#skills-search").y;
    app.scroll("#skills-list", 820.);
    app.frames(18);
    assert_eq!(top, app.bounds("#skills-search").y);
    let list = app.find("#skills-list").unwrap();
    assert!(app.ui.scroll_report(list).unwrap().0 > 0.);
    app.fill("#skills-search", "missing tests");
    app.frames(16);
    assert!(app.find("#skill-row-inspect").is_none());
    assert!(app.find("#skill-row-code-review").is_some());
    assert_eq!(top, app.bounds("#skills-search").y);
    capture(&mut app, "skills-filtered", 1320, 840);
    for filter in ["PSTACK", "extensions/pstack"] {
        app.fill("#skills-search", filter);
        app.frames(12);
        assert!(app.find("#skill-row-release-notes").is_some());
        assert!(app.find("#skill-row-code-review").is_none());
    }
    app.fill("#skills-search", "unknown-skill");
    app.frames(12);
    assert!(
        app.tree().to_lowercase().contains("no matching skills"),
        "{}",
        app.tree()
    );
    app.fill("#skills-search", "PROJECT-49");
    app.frames(14);
    app.click("#skill-row-project-49 >> role:option");
    app.frames(12);
    assert!(events.borrow().iter().any(|e| e["op"] == "draft"
        && e["arg"]["skill"] == "project-49"
        && e["arg"]["pins"].as_array().is_none_or(Vec::is_empty)));
    assert_eq!(app.text("#draft"), "Check these changes");
    assert!(!events.borrow().iter().any(|e| e["op"] == "send"));
    assert_eq!(app.error(), None);
}

#[test]
fn native_skills_narrow_search_keeps_refresh_reachable() {
    let (mut app, _, events) = fixture(664.);
    prepare_text(&mut app, 664, 840);
    show(&mut app, "Mode");
    app.fill("#skills-search", &"long search ".repeat(10));
    app.frames(18);
    let panel = app.bounds("#skill-picker-page");
    let field = app.bounds("#skills-search");
    let refresh = app.bounds("#skills-refresh");
    assert!(field.width > 80. && field.x + field.width < refresh.x);
    assert!(refresh.width >= 20. && refresh.x + refresh.width <= panel.x + panel.width);
    assert!(refresh.x + refresh.width <= 664.);
    capture(&mut app, "skills-search-narrow", 664, 840);
    app.click("#skills-refresh");
    app.frames(8);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "skill_catalog")
    );
    assert_eq!(app.error(), None);
}

#[test]
fn native_skills_draft_pins_are_removable_without_session_commands() {
    let (mut app, mut state, events) = fixture(860.);
    prepare_text(&mut app, 860, 840);
    state["j"]["session_id"] = Json::Null;
    state["j"]["skill_context"]["pinned"] = json!([]);
    state["j"]["capabilities"] = json!(["draft_skills", "runtime_commands", "skill_message_v1"]);
    state["draft"]["text"] = json!("Draft notes");
    apply(&mut app, &state);
    show(&mut app, "Skills");
    app.click("#skill-pin-inspect");
    app.frames(18);
    assert!(app.tree().contains("Pinned to draft"));
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["op"] == "draft" && e["arg"]["pins"] == json!(["inspect"]))
    );
    capture(&mut app, "skills-draft", 860, 840);
    // The project can lose a skill after it was staged on an unsent draft.
    state["draft"]["pins"] = json!(["inspect"]);
    state["j"]["skills"] = json!([]);
    apply(&mut app, &state);
    assert!(app.find("#skill-pin-inspect").is_none());
    assert!(app.find(r#"role:button "Unpin from draft""#).is_some());
    app.click("#skill-clear-inspect");
    app.frames(18);
    assert!(app.find("#skill-clear-inspect").is_none());
    assert!(app.find("#skill-row-inspect").is_none());
    assert_eq!(app.text("#draft"), "Draft notes");
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| e["op"] == "send" || e["arg"]["kind"] == "pin_skill")
    );
    assert_eq!(app.error(), None);
}

#[test]
fn native_tools_show_only_explicit_local_controls_and_attach_the_reviewed_receipt() {
    let (mut app, mut state, events) = fixture(1320.);
    state["j"]["session_tools"] =
        json!({"tools":[{"name":"lookup","description":"Search the catalog"}]});
    apply(&mut app, &state);
    show(&mut app, "Tools");
    assert!(app.find("#mcp-check-local").is_none());
    app.click("#mcp-server-1");
    app.frames(10);
    assert!(app.tree().contains("Search the catalog"));
    state["j"]["working_dir"] = json!("/project");
    state["j"]["skill_context"]["local_mcp"] = json!(true);
    state["j"]["skill_context"]["mcp"] = json!([
        {"name":"docs","enabled":false,"transport":"Local","revision":"revision-one","tools":[],"skills":[]},
        {"name":"lookup","enabled":true,"transport":"Local","revision":"revision-two","tools":[{"name":"verify"}],"skills":[]}
    ]);
    apply(&mut app, &state);
    assert!(app.tree().contains("Disabled"));
    assert!(app.tree().contains("Cached"));
    assert!(app.find("#mcp-check-local").is_some());
    app.click("#mcp-server-1");
    app.frames(8);
    assert_eq!(app.error(), None);
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "mcp" && e["arg"]["action"] != "tools")
    );
    app.click(r#"role:button "Enable startup""#);
    app.frames(6);
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "mcp" && e["arg"]["action"] != "tools")
    );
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
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| e["arg"]["kind"] == "mcp" && e["arg"]["action"] != "tools")
    );
    app.click("#mcp-attach");
    app.frames(6);
    assert!(events.borrow().iter().any(|e| e["op"] == "attach_skill"
        && e["arg"]["receipt"] == "snapshot"
        && e["arg"]["uri"] == "skill://team/docs/SKILL.md"
        && e["arg"].get("text").is_none()));
}

#[test]
fn account_dictation_requires_an_explicit_selection_and_save() {
    let (mut app, mut state, events) = fixture(1024.);
    state["j"]["local_voice_settings"] = json!(true);
    state["j"]["voice"] = json!({"backend":"auto","superwhisper":false,"bridge":false});
    state["voice_live"] = json!(true);
    apply(&mut app, &state);
    assert!(app.host.run_command("voice"));
    app.frames(24);
    assert!(
        app.texts()
            .join("\n")
            .contains("Your subscription is never selected automatically")
    );
    for save in [false, true] {
        app.click(r#"role:button "Transcription service""#);
        app.frames(12);
        app.click(r#"~"Jcode subscription""#);
        app.frames(12);
        assert!(app.texts().join("\n").contains("Audio is sent after Stop"));
        assert!(app.find(r#"role:switch "Live dictation""#).is_none());
        assert!(!events.borrow().iter().any(|e| e["op"] == "voice"));
        if save {
            capture(&mut app, "account-dictation-settings", 1024, 840);
            app.click("#voice-save");
        } else {
            app.click("#voice-cancel-settings");
        }
        app.frames(12);
        assert_eq!(app.error(), None);
    }
    let actions = events.borrow();
    let mut voice = actions.iter().filter(|e| e["op"] == "voice");
    let action = &voice.next().unwrap()["arg"];
    assert_eq!(action["action"], "settings");
    assert_eq!(action["backend"], "subscription");
    assert_eq!(action["expected"], "auto");
    assert!(voice.next().is_none());
}

#[test]
fn account_dictation_retry_records_fresh_audio_only_after_a_click() {
    let (mut app, mut state, events) = fixture(820.);
    prepare_text(&mut app, 820, 840);
    state["draft"]["text"] = json!("Keep the earlier draft");
    apply(&mut app, &state);
    app.click("#voice-start");
    state["recording"] = json!(true);
    apply(&mut app, &state);
    app.click("#voice-finish");
    state["recording"] = json!(false);
    state["j"]["transcribing"] = json!(true);
    apply(&mut app, &state);
    events.borrow_mut().clear();
    let message = "This host needs a signed-in Jcode account.";
    state["j"]["transcribing"] = json!(false);
    state["voice_failure"] = json!({"field":"","message":message});
    for _ in 0..3 {
        apply(&mut app, &state);
        assert_eq!(app.texts().join("\n").matches(message).count(), 1);
        assert_eq!(app.text("#draft"), "Keep the earlier draft");
    }
    let retry = app.bounds("#voice-retry-draft");
    assert!(
        retry.width > 0.
            && retry.x >= 0.
            && retry.x + retry.width <= 820.
            && retry.y + retry.height <= 840.
    );
    assert!(!events.borrow().iter().any(|e| e["op"] == "voice"));
    capture(&mut app, "account-dictation-error", 820, 840);
    app.click("#voice-retry-draft");
    app.frames(12);
    assert_eq!(app.text("#draft"), "Keep the earlier draft");
    let events = events.borrow();
    let mut voice = events.iter().filter(|e| e["op"] == "voice");
    let retry = voice.next().unwrap();
    assert_eq!(retry["arg"]["action"], "record");
    assert!(retry["arg"]["field"].is_null() && retry["arg"]["wav"].is_null());
    assert!(voice.next().is_none());
    assert!(
        !events
            .iter()
            .any(|e| e["op"] == "send" || e["op"] == "command")
    );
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
    events.borrow_mut().clear();
    state["j"]["transcribing"] = json!(true);
    apply(&mut app, &state);
    app.click("#voice-discard-pending");
    state["j"]["transcribing"] = json!(false);
    // A result already in the host's queue must not beat the cancel gesture.
    state["j"]["transcript_id"] = json!(1);
    state["j"]["transcript"] = json!("Do not append this");
    apply(&mut app, &state);
    assert_eq!(app.text("#draft"), "Keep these words");
    state["j"]["transcript"] = Json::Null;
    apply(&mut app, &state);
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| e["arg"]["kind"] == "dismiss_transcript")
            .count(),
        1
    );
    assert!(!events.borrow().iter().any(
        |e| e["op"] == "send" || (e["op"] == "draft" && e["arg"]["text"] != "Keep these words")
    ));
    assert_eq!(app.text("#draft"), "Keep these words");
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
    capture(&mut app, "voice-63-local-limit", 1320, 840);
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
    capture(&mut app, "voice-63-settings", 1320, 840);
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
    for phase in ["recording", "transcribing"] {
        state["recording"] = json!(phase == "recording");
        state["j"]["transcribing"] = json!(phase == "transcribing");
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
    let prefix = "Unsent edits";
    let expected = format!("{prefix} {text}");
    state["draft"]["text"] = json!(prefix);
    apply(&mut app, &state);
    app.click("#draft");
    let editor = app.ui.focused_editor().unwrap();
    editor.set_selection(prefix.len(), prefix.len());
    state["j"]["transcript"] = json!(text);
    state["j"]["transcript_id"] = json!(7);
    apply(&mut app, &state);
    assert_eq!(app.text("#draft"), expected);
    assert_eq!(editor.selection(), (expected.len(), expected.len()));
    // The server may publish another snapshot before acknowledging dismissal.
    state["j"]["prompt_tokens"] = json!(123);
    apply(&mut app, &state);
    assert_eq!(app.text("#draft"), expected);
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| e["arg"]["kind"] == "dismiss_transcript")
            .count(),
        1
    );
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| e["op"] == "draft" && e["token"] == "skill-a" && e["arg"]["text"] == expected)
    );
    state["draft"]["text"] = json!(expected);
    state["j"]["transcript"] = Json::Null;
    apply(&mut app, &state);
    let mut other = state.clone();
    other["token"] = json!("skill-b");
    other["j"]["transcript_id"] = json!(6);
    other["draft"]["text"] = json!("Other edits");
    apply(&mut app, &other);
    assert_eq!(app.text("#draft"), "Other edits");
    // IDs are scoped to their owner even on two hosts with the same session ID.
    other["j"]["transcript_id"] = json!(7);
    other["j"]["transcript"] = json!("Second clip");
    apply(&mut app, &other);
    assert_eq!(app.text("#draft"), "Other edits Second clip");
    apply(&mut app, &state);
    assert_eq!(app.text("#draft"), expected);
    assert!(events.borrow().iter().any(|e| e["op"] == "draft"
        && e["token"] == "skill-b"
        && e["arg"]["text"] == "Other edits Second clip"));
    assert!(!events.borrow().iter().any(|e| e["op"] == "send"));
    assert_eq!(app.error(), None);
}

#[test]
fn dictation_replaces_the_selection_once_and_undo_survives_a_late_snapshot() {
    let (mut app, mut state, events) = fixture(1320.);
    let before = "Review old for Friday";
    state["draft"]["text"] = json!(before);
    apply(&mut app, &state);
    app.click("#draft");
    let editor = app.ui.focused_editor().unwrap();
    let start = before.find("old").unwrap();
    editor.set_selection(start, start + 3);
    assert!(app.host.run_command("shell.dictate"));
    state["recording"] = json!(true);
    apply(&mut app, &state);
    app.click("#voice-cancel");
    state["recording"] = json!(false);
    apply(&mut app, &state);
    assert_eq!(app.text("#draft"), before);
    assert_eq!(editor.selection(), (start, start + 3));
    assert!(app.host.run_command("shell.dictate"));
    state["recording"] = json!(true);
    apply(&mut app, &state);
    assert!(app.host.run_command("shell.dictate"));
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| e["op"] == "voice")
            .map(|e| e["arg"]["action"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["record", "cancel", "record", "finish"]
    );
    state["recording"] = json!(false);
    state["j"]["transcript_id"] = json!(1);
    state["j"]["transcript"] = json!("the changes");
    apply(&mut app, &state);
    assert_eq!(app.text("#draft"), "Review the changes for Friday");
    assert_eq!(app.ui.focused_editor().unwrap().node, editor.node);
    app.keys("cmd+z");
    assert_eq!(app.text("#draft"), before);
    state["j"]["prompt_tokens"] = json!(456);
    apply(&mut app, &state);
    assert_eq!(app.text("#draft"), before);
    assert!(!events.borrow().iter().any(|e| e["op"] == "send"));
}

#[test]
fn dictation_is_inline_and_never_opens_or_shrinks_the_chat() {
    for width in [832, 1320] {
        let (mut app, mut state, events) = fixture(width as f32);
        state["j"]["session_id"] = Json::Null;
        state["j"]["catalog"] = json!([]);
        state["j"]["skill_context"]["pinned"] = json!([]);
        state["draft"]["cwd"] = json!("/tmp/Workspace");
        apply(&mut app, &state);
        app.click("#voice-start");
        state["recording"] = json!(true);
        apply(&mut app, &state);
        capture(&mut app, &format!("voice-64-recording-{width}"), width, 840);
        let wave = app.bounds("#voice-wave");
        let cancel = app.bounds("#voice-cancel");
        let stop = app.bounds("#voice-finish");
        let send = app.bounds("#send");
        assert!(
            wave.x + wave.width < cancel.x
                && (stop.x - cancel.x - cancel.width - 8.).abs() <= 1.
                && (cancel.y - stop.y).abs() <= 1.
                && stop.x + stop.width <= send.x,
            "{width}: wave {wave:?}, cancel {cancel:?}, stop {stop:?}, send {send:?}"
        );
        for button in [cancel, stop] {
            assert!(
                (button.width - 28.).abs() <= 1. && (button.height - 28.).abs() <= 1.,
                "{button:?}"
            );
        }
        app.click("#voice-finish");
        state["recording"] = json!(false);
        state["j"]["transcribing"] = json!(true);
        apply(&mut app, &state);
        assert!(app.find("#voice-discard-pending").is_some());
        assert!(app.find("#voice-cancel").is_none());
        assert!(app.find("#voice-finish").is_none());
        assert_eq!(app.ui.focused_editor().unwrap().value().get(), "");
        state["j"]["transcribing"] = json!(false);
        state["j"]["transcript_id"] = json!(2);
        state["j"]["transcript"] = json!("Check the release notes before publishing.");
        apply(&mut app, &state);
        app.frames(40);
        assert_eq!(
            app.host.shared("astra.panel", Value::Nil).get().to_json(),
            "\"\""
        );
        let tree = app.tree();
        for duplicate in [
            "#voice-preview",
            "#voice-expand",
            "#voice-append",
            "#voice-discard",
            "Dictation ready",
            "Check local voice settings",
            "Alerts",
            "Cache",
            "SuperWhisper",
        ] {
            assert!(!tree.contains(duplicate), "{tree}");
        }
        assert_eq!(
            app.text("#draft"),
            "Check the release notes before publishing."
        );
        capture(&mut app, &format!("14-dictation-{width}"), width, 840);
        assert!(
            events
                .borrow()
                .iter()
                .any(|e| e["op"] == "draft" && e["arg"]["text"] == state["j"]["transcript"])
        );
        assert!(events.borrow().iter().all(|e| e["op"] != "send"));
    }
}

#[test]
fn jcode_composer_reclaims_the_button_gutters_for_multiline_text() {
    for width in [832, 1320] {
        let (mut app, mut state, events) = fixture(width as f32);
        prepare_text(&mut app, width, 840);
        state["j"]["skill_context"]["pinned"] = json!([]);
        apply(&mut app, &state);
        app.fill("#draft", "Review the draft");
        app.frames(40);
        let editor = app.ui.focused_editor().unwrap();
        let check = |app: &mut TestApp, multiline: bool| {
            let attach = app.bounds("#composer-attach");
            let mic = app.bounds("#voice-start");
            let send = app.bounds("#send");
            let draft = app.bounds("#draft");
            assert!(
                (if multiline {
                    draft.x < attach.x + attach.width
                        && draft.x + draft.width > mic.x
                        && draft.y + draft.height <= attach.y
                } else {
                    attach.x + attach.width < draft.x && draft.x + draft.width < mic.x
                }) && mic.x + mic.width < send.x
                    && (attach.y - mic.y).abs() <= 1.
                    && (mic.y - send.y).abs() <= 1.,
                "{width}: {draft:?}, {attach:?}, {mic:?}, {send:?}"
            );
            assert_eq!(app.ui.focused_editor().unwrap().node, editor.node);
        };
        capture(&mut app, &format!("composer-compact-{width}"), width, 840);
        check(&mut app, false);
        let compact = app.bounds("#draft");
        let initial = app.bounds("#chat-composer");
        editor.set_selection(6, 6);
        app.keys("shift+Enter");
        app.frames(40);
        check(&mut app, true);
        let grown = app.bounds("#chat-composer").height - initial.height;
        assert!(
            grown > compact.height && grown <= compact.height + 48.,
            "{width}: {grown} vs {compact:?}"
        );
        assert_eq!(editor.value().get(), "Review\n the draft");
        app.keys("cmd+z");
        app.frames(40);
        check(&mut app, false);
        assert_eq!(editor.value().get(), "Review the draft");
        assert_eq!(editor.selection(), (6, 6));
        assert_eq!(app.bounds("#chat-composer").height, initial.height);
        let long = "Review the changes in both versions and explain the differences. ".repeat(4);
        app.fill("#draft", &long);
        app.frames(40);
        capture(&mut app, &format!("composer-wrapped-{width}"), width, 840);
        check(&mut app, true);
        assert_eq!(editor.value().get(), long);
        app.fill("#draft", "Review");
        app.frames(40);
        check(&mut app, false);
        editor.set_selection(3, 3);
        app.click("#composer-attach");
        app.frames(18);
        assert!(events.borrow().iter().all(|e| e["op"] != "attach"));
        app.click(r#"role:option "Attach a file…""#);
        app.frames(12);
        let actions = events.borrow();
        let mut attached = actions.iter().filter(|e| e["op"] == "attach");
        assert_eq!(
            attached.next().unwrap()["arg"]["selection"],
            json!({"text":"Review","start":3,"end":3})
        );
        assert!(attached.next().is_none());
        assert!(events.borrow().iter().all(|e| e["op"] != "send"));
        assert_eq!(app.error(), None);
    }
}

#[test]
fn jcode_composer_places_controls_below_multiline_text_in_narrow_fields() {
    let (mut app, mut state, events) = fixture(664.);
    prepare_text(&mut app, 664, 840);
    state["j"]["skill_context"]["pinned"] = json!([]);
    apply(&mut app, &state);
    for (lines, stacked) in [(1, false), (2, true), (3, true), (1, false)] {
        app.fill("#draft", &vec!["Draft"; lines].join("\n"));
        app.frames(45);
        capture(&mut app, &format!("compact-field-{lines}"), 664, 840);
        let draft = app.bounds("#draft");
        let plus = app.bounds("#composer-attach");
        let mic = app.bounds("#voice-start");
        let send = app.bounds("#send");
        assert!(app.bounds("#chat-composer").width < 400.);
        assert!(mic.x + mic.width < send.x && plus.x + plus.width < mic.x);
        assert!((plus.y - mic.y).abs() <= 1.);
        if stacked {
            assert!(draft.y + draft.height <= plus.y && draft.x + draft.width > mic.x);
        } else {
            assert!(draft.x + draft.width <= plus.x);
        }
        app.frames(40);
        assert_eq!(app.bounds("#composer-attach").x, plus.x);
        assert_eq!(app.error(), None);
    }
    assert!(events.borrow().iter().all(|e| e["op"] != "send"));
}

#[test]
fn jcode_composer_recording_reuses_the_attachment_slot_without_losing_selection() {
    let (mut app, mut state, _) = fixture(832.);
    prepare_text(&mut app, 832, 840);
    let text = "Please review the updated release notes.";
    state["draft"]["text"] = json!(text);
    apply(&mut app, &state);
    app.click("#draft");
    let editor = app.ui.focused_editor().unwrap();
    editor.set_selection(7, 13);
    let before = app.bounds("#composer-attach");
    app.click("#voice-start");
    state["recording"] = json!(true);
    apply(&mut app, &state);
    assert!(app.find("#composer-attach").is_none());
    let wave = app.bounds("#voice-wave");
    capture(&mut app, "composer-recording-832", 832, 840);
    let cancel = app.bounds("#voice-cancel");
    assert!(
        wave.x + wave.width < cancel.x || wave.y + wave.height <= cancel.y,
        "{wave:?} -> {cancel:?}"
    );
    app.click("#voice-finish");
    state["recording"] = json!(false);
    state["j"]["transcribing"] = json!(true);
    apply(&mut app, &state);
    assert!(app.find("#composer-attach").is_none());
    app.click("#voice-discard-pending");
    state["j"]["transcribing"] = json!(false);
    apply(&mut app, &state);
    app.frames(40);
    assert_eq!(app.bounds("#composer-attach"), before);
    assert_eq!(editor.value().get(), text);
    assert_eq!(editor.selection(), (7, 13));
}
