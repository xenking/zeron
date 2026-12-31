//! Real ZGX controls and a real session-scoped Desktop socket. Only the
//! harness fixture's runtime identity is provided by the test process.
use super::*;
use crate::harness::Row;
use jcode_sdk::desktop_control::{
    DesktopAction as Action, DesktopResponse as Reply, DesktopTarget, RevealRow,
    request_from_session,
};
use serde_json::Value;

#[path = "files_ade_panels.rs"]
mod panels;

fn refresh(w: &mut Window) {
    w.settle(|_| true);
    w.app.frames(15);
    assert_eq!(w.app.error(), None);
}
fn click(w: &mut Window, id: &str) {
    assert!(
        w.app.find(id).is_some(),
        "{id} missing. {:?}. {:?}",
        w.app.texts(),
        w.desk.borrow().agent_view()
    );
    w.app.click(id);
    refresh(w);
}
fn ask(w: &mut Window, source: &'static str, action: Action) -> Reply {
    let socket = w.desk.borrow().agent_test_socket().unwrap();
    let worker = thread::spawn(move || {
        request_from_session(&socket, action, Duration::from_secs(3), source).unwrap()
    });
    w.settle(|_| worker.is_finished());
    worker.join().unwrap()
}
fn ok(w: &mut Window, action: Action) -> Value {
    match ask(w, "session_1", action) {
        Reply::Ok { result } => result,
        Reply::Error { message, .. } => panic!("Request rejected: {message}"),
    }
}
fn denied(w: &mut Window, action: Action) {
    assert!(matches!(ask(w, "session_1", action), Reply::Error { .. }));
}
fn select(target: &DesktopTarget, selector: &str) -> Action {
    Action::Click {
        target: target.clone(),
        selector: selector.into(),
        allow_user_window: false,
    }
}
fn grant(w: &mut Window, level: &str) -> DesktopTarget {
    assert!(w.app.host.run_command("agent-controls"));
    refresh(w);
    click(w, level);
    if level == "#agent-full" {
        w.capture("ade-controls");
    }
    click(w, "#agent-grant");
    assert_eq!(
        w.desk.borrow().agent_view()["granted"],
        true,
        "{}",
        w.desk.borrow().notice
    );
    w.app.keys("Escape");
    refresh(w);
    assert!(w.app.find("#agent-access").is_some());
    let list = ok(w, Action::List {});
    assert_eq!(list["sessions"], json!([{"session_id":"session_1"}]));
    serde_json::from_value(list["target"].clone()).unwrap()
}
fn state(w: &mut Window, target: &DesktopTarget) -> Value {
    ok(
        w,
        Action::State {
            target: target.clone(),
        },
    )["panel"]
        .clone()
}

#[test]
fn follows_one_session_pauses_for_review_and_revokes_the_socket() {
    let (tmp, _peer, mut w, root) = checkout();
    fs::write(
        root.join("guide.rs"),
        "fn guide() {\n    let visible = true;\n    assert!(visible);\n}\n",
    )
    .unwrap();
    assert!(w.desk.borrow().agent_test_socket().is_none());
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    refresh(&mut w);
    let target = grant(&mut w, "#agent-navigate");
    let file = w.desk.borrow().agent_test_socket().unwrap();
    let panel = state(&mut w, &target);
    assert_eq!(panel["policy"], "navigation");
    let on_screen = panel["visible_transcript_items"].as_array().unwrap();
    assert!(!on_screen.is_empty(), "Live edge has no rows: {panel}");
    assert!(on_screen.iter().all(|item| {
        panel["loaded_transcript_items"]
            .as_array()
            .unwrap()
            .contains(item)
    }));
    click(&mut w, "#agent-access");
    assert_eq!(
        state(&mut w, &target)["visible_transcript_items"],
        json!([])
    );
    w.app.keys("Escape");
    refresh(&mut w);
    assert_eq!(
        state(&mut w, &target)["visible_transcript_items"],
        json!(on_screen)
    );
    assert!(matches!(
        ask(&mut w, "other", Action::List {}),
        Reply::Error { .. }
    ));
    let mut forged = target.clone();
    forged.session_id = "other".into();
    denied(&mut w, Action::State { target: forged });
    for bad in [
        "send",
        "panel:Files",
        "panel:Model picker",
        "code:../guide.rs#L1",
        "code:/etc/hosts#L1",
        "code:.env#L1",
        "code:guide.rs#L4-L2",
        "code:guide.rs#L0",
        "setting:word_wrap=true",
    ] {
        denied(&mut w, select(&target, bad));
    }
    let accepted = ok(&mut w, select(&target, "code:guide.rs#L2-L4"));
    assert_eq!(accepted["status"], "scheduled");
    w.settle(|d| !d.tab().workspace.view.busy);
    refresh(&mut w);
    assert!(w.app.find("#code-guide").is_some());
    assert!(w.app.find("#code-editor").is_some());
    assert!(state(&mut w, &target)["file"].is_object());
    w.capture("ade-follow");
    click(&mut w, "#agent-follow");
    assert_eq!(state(&mut w, &target)["follow"], false);
    assert_eq!(
        ok(&mut w, select(&target, "code:guide.rs#L1"))["status"],
        "pending"
    );
    denied(&mut w, select(&target, "code:guide.rs#L4"));
    w.capture("ade-paused");
    click(&mut w, "#agent-dismiss");
    assert!(state(&mut w, &target)["pending"].is_null());
    assert_eq!(
        ok(&mut w, select(&target, "code:guide.rs#L1"))["status"],
        "pending"
    );
    click(&mut w, "#agent-show");
    w.settle(|d| !d.tab().workspace.view.busy);
    assert_eq!(state(&mut w, &target)["follow"], false);
    click(&mut w, "#agent-access");
    click(&mut w, "#agent-revoke");
    assert!(!file.exists());
    w.app.keys("Escape");
    refresh(&mut w);
    let later = grant(&mut w, "#agent-suggest");
    assert_ne!(target.window_id, later.window_id);
    denied(&mut w, Action::State { target });
    assert_eq!(state(&mut w, &later)["follow"], false);
    let socket = w.desk.borrow().agent_test_socket().unwrap();
    {
        let mut d = w.desk.borrow_mut();
        let i = d.active;
        d.tabs[i].harness.view.online = false;
        assert!(d.poll_control());
    }
    assert!(!socket.exists());
}

#[test]
fn semantic_diff_opens_the_recorded_change_and_failed_calls_require_full() {
    let (tmp, _peer, mut w, root) = checkout();
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    let target = grant(&mut w, "#agent-navigate");
    let edit = "Saved\n\nFile diff:\n```diff\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-# Workspace checks\n+# Draft isolation\n```";
    {
        let mut d = w.desk.borrow_mut();
        let mut change = Row::default();
        change.id = "change".into();
        change.role = "tool".into();
        change.text = edit.into();
        change.detail =
            json!({"tool":{"id":"write","name":"edit","input":{"file_path":"README.md"}}});
        let mut failure = change.clone();
        failure.id = "failed".into();
        failure.text = "Expected an independent draft".into();
        failure.detail = json!({"tool":{"id":"check","name":"exec","is_error":true}});
        let mut prompt = Row::default();
        prompt.role = "user".into();
        prompt.id = "prompt".into();
        prompt.text = "Show the draft change and the failing check.".into();
        let i = d.active;
        d.tabs[i].harness.view.rows = vec![prompt, change, failure].into();
        d.dirty = true;
    }
    refresh(&mut w);
    let full = state(&mut w, &target);
    assert_eq!(
        full["loaded_transcript_items"][1]["diff"], "diff:change",
        "{full}"
    );
    assert!(!full.to_string().contains("Draft isolation"));
    denied(&mut w, select(&target, "diff:failed"));
    denied(&mut w, select(&target, "diff:prompt"));
    assert_eq!(
        ok(&mut w, select(&target, "diff:change"))["status"],
        "scheduled"
    );
    refresh(&mut w);
    assert!(
        w.app.find(r#"role:button "Back to result""#).is_some(),
        "{}",
        w.app.tree()
    );
    assert!(w.app.texts().join("\n").contains("Draft isolation"));
    w.capture("ade-turn-diff");
    click(&mut w, r#"role:button "Back to result""#);
    click(&mut w, "#transcript-clean");
    refresh(&mut w);
    w.capture("ade-clean");
    let panel = state(&mut w, &target);
    assert!(!panel.to_string().contains("diff:change"), "{panel}");
    assert!(
        !panel["visible_transcript_items"]
            .to_string()
            .contains("tool:check"),
        "{panel}"
    );
    denied(&mut w, select(&target, "tool:check"));
    click(&mut w, "#transcript-full");
    refresh(&mut w);
    let restored = state(&mut w, &target);
    assert!(
        restored["visible_transcript_items"]
            .to_string()
            .contains("tool:check"),
        "{restored}"
    );
    assert_eq!(
        ok(&mut w, select(&target, "tool:check"))["status"],
        "scheduled"
    );
    refresh(&mut w);
    assert!(
        w.app
            .texts()
            .join("\n")
            .contains("Expected an independent draft")
    );
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "# Workspace checks\n"
    );
}

#[test]
fn long_desktop_state_stays_inline_and_indexes_use_the_returned_rows() {
    let (tmp, _peer, mut w, _) = checkout();
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    let target = grant(&mut w, "#agent-full");
    {
        let mut d = w.desk.borrow_mut();
        let active = d.active;
        d.tabs[active].harness.view.rows = (0..165)
            .map(|i| {
                let mut r = Row::default();
                r.id = format!("row-{i}");
                r.role = if i % 2 == 0 { "assistant" } else { "user" }.into();
                r.text = format!("Part {i} · {}", "long \"quoted\" string\n".repeat(14));
                r
            })
            .collect();
        d.dirty = true;
    }
    refresh(&mut w);
    let response = ok(
        &mut w,
        Action::State {
            target: target.clone(),
        },
    );
    assert!(serde_json::to_vec_pretty(&response).unwrap().len() <= 16 * 1024);
    let panel = &response["panel"];
    let rows = panel["loaded_transcript_items"].as_array().unwrap();
    assert!(rows.len() > 6 && rows.len() < 128, "{panel}");
    assert_eq!(rows.last().unwrap()["selector"], "row:row-164");
    assert!(
        panel["visible_transcript_items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| rows.contains(r))
    );
    let first = &rows[0]["selector"];
    let at = |index| Action::Reveal {
        target: target.clone(),
        row: RevealRow::Index {
            index,
            end_index: None,
        },
    };
    denied(&mut w, at(rows.len()));
    assert_eq!(ok(&mut w, at(0))["status"], "scheduled");
    refresh(&mut w);
    w.app.frames(36);
    w.capture("ade-reveal");
    let next = state(&mut w, &target);
    assert!(
        next["visible_transcript_items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["selector"] == *first),
        "{first} {:?} {:?}",
        next["last"],
        next["visible_transcript_items"]
    );
    // The viewport can be outside the recent 128 rows. Keep its selectors
    // and the latest update accessible without serializing the whole chat.
    w.app.scroll("#transcript", -90_000.);
    w.app.frames(42);
    let old = state(&mut w, &target);
    assert!(
        old["visible_transcript_items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["selector"] == "row:row-0"),
        "{}",
        old["visible_transcript_items"]
    );
    let loaded = old["loaded_transcript_items"].as_array().unwrap();
    assert_eq!(loaded[0]["selector"], "row:row-0");
    assert_eq!(loaded.last().unwrap()["selector"], "row:row-164");
}

#[test]
fn presentation_settings_mirror_the_native_switches_and_require_review() {
    let (tmp, _peer, mut w, _) = checkout();
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    let target = grant(&mut w, "#agent-full");
    let before = state(&mut w, &target)["preferences"].clone();
    assert_eq!(before.as_object().unwrap().len(), 48, "{before}");
    assert_eq!(before["theme_dark"], "zeron-dark");
    assert_eq!(before["send_with"], "enter");
    assert_eq!(before["escape_stops"], false);
    assert_eq!(before["math_font"], "fira");
    assert_eq!(before["sidebar_width"], 272);
    assert_eq!(before["panel_width"], 0);
    for bad in [
        "setting:text_size=200",
        "setting:accent=other",
        "setting:autosave=true",
        "setting:show_all_files=true",
        "setting:theme_dark=imported-theme",
        "setting:code_font=Helvetica Neue",
        "setting:math_size=200",
        "setting:send_with=shift_enter",
        "setting:escape_stops=1",
        "setting:sidebar_sort=host",
        "setting:sidebar_width=800",
        "setting:panel_width=1",
        "setting:preview_width=-1",
        "setting:settings_files_autosave_delay=300",
        "setting:jcode_live_voice=true",
        "setting:shell_keymap={}",
    ] {
        denied(&mut w, select(&target, bad));
    }
    assert_eq!(
        ok(&mut w, select(&target, "setting:accent=orange"))["status"],
        "pending"
    );
    assert_eq!(state(&mut w, &target)["preferences"], before);
    click(&mut w, "#agent-show");
    click(&mut w, "#agent-apply");
    refresh(&mut w);
    assert_eq!(state(&mut w, &target)["preferences"]["accent"], "orange");
    click(&mut w, "#agent-undo");
    refresh(&mut w);
    assert_eq!(state(&mut w, &target)["preferences"], before);
    w.app.keys("Escape");
    refresh(&mut w);
    assert_eq!(
        ok(&mut w, select(&target, "settings:jcode"))["status"],
        "pending"
    );
    click(&mut w, "#agent-show");
    refresh(&mut w);
    click(&mut w, r#"role:switch "Compact transcript""#);
    click(&mut w, r#"role:switch "User message rail""#);
    click(&mut w, r#"role:switch "Close panel with last tab""#);
    click(&mut w, r#"role:switch "Session sounds""#);
    click(&mut w, r#"role:switch "Input required""#);
    click(&mut w, r#"role:switch "Escape stops the current response""#);
    click(&mut w, r#"role:button "Send message with""#);
    click(&mut w, "#select-option-2");
    w.capture("ade-settings");
    let current = state(&mut w, &target)["preferences"].clone();
    for key in [
        "compact_transcript",
        "user_rail",
        "close_panel_with_last_tab",
        "sounds",
        "sound_request",
        "escape_stops",
        "send_with",
    ] {
        assert_ne!(current[key], before[key], "{key}");
    }
    assert_eq!(
        w.desk
            .borrow()
            .store
            .workspace_preferences()
            .unwrap()
            .unwrap()["preferences"],
        current
    );
}

#[test]
fn dark_palette_uses_the_original_picker_and_requires_approval_on_the_session_socket() {
    let (tmp, _peer, mut w, _) = checkout();
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    let target = grant(&mut w, "#agent-full");
    let before = state(&mut w, &target)["preferences"].clone();
    let proposal = "setting:theme_dark=ristretto";
    assert_eq!(ok(&mut w, select(&target, proposal))["status"], "pending");
    assert_eq!(state(&mut w, &target)["preferences"], before);
    click(&mut w, "#agent-show");
    assert!(w.app.texts().join(" ").contains("Ristretto"));
    click(&mut w, "#agent-apply");
    refresh(&mut w);
    assert_eq!(
        state(&mut w, &target)["preferences"]["theme_dark"],
        "ristretto"
    );
    click(&mut w, "#agent-undo");
    refresh(&mut w);
    assert_eq!(state(&mut w, &target)["preferences"], before);
    w.app.keys("Escape");
    refresh(&mut w);
    assert_eq!(
        ok(&mut w, select(&target, "settings:appearance"))["status"],
        "pending"
    );
    click(&mut w, "#agent-show");
    click(&mut w, r#"role:button "Dark theme""#);
    click(&mut w, r#"role:menuitem "Ristretto""#);
    assert_eq!(
        state(&mut w, &target)["preferences"]["theme_dark"],
        "ristretto"
    );
    w.app
        .host
        .set_state("appearance", Lua::from("dark"))
        .unwrap();
    refresh(&mut w);
    w.capture("ristretto-appearance");
    w.app.keys("Escape");
    refresh(&mut w);
    w.capture("ristretto-chat");
    assert_eq!(
        w.desk
            .borrow()
            .store
            .workspace_preferences()
            .unwrap()
            .unwrap()["preferences"]["theme_dark"],
        "ristretto"
    );
}

#[test]
fn grants_stage_only_an_empty_draft_and_review_preferences() {
    let (tmp, _peer, mut w, _root) = checkout();
    w.desk
        .borrow_mut()
        .bind_agent_test(tmp.path().join("grant"));
    refresh(&mut w);
    let target = grant(&mut w, "#agent-full");
    let panel = state(&mut w, &target);
    assert_eq!(panel["policy"], "full");
    assert_eq!(
        ok(&mut w, select(&target, "panel:Model picker"))["status"],
        "scheduled"
    );
    refresh(&mut w);
    assert!(w.app.find("#model-sources").is_some());
    assert!(w.desk.borrow().tab().draft.text.is_empty());
    w.app.keys("Escape");
    refresh(&mut w);
    let wrap = panel["preferences"]["word_wrap"]
        .as_bool()
        .expect("mirrored Zeron preference");
    let file = w.desk.borrow().store.workspace_file();
    let before = fs::read(&file).unwrap();
    for s in [
        "setting:access=full",
        "setting:allow_edit=true",
        "settings:token",
        "panel:Terminal",
    ] {
        denied(&mut w, select(&target, s));
    }
    let proposal = select(&target, &format!("setting:word_wrap={}", !wrap));
    assert_eq!(ok(&mut w, proposal)["status"], "pending");
    assert_eq!(fs::read(&file).unwrap(), before);
    click(&mut w, "#agent-show");
    w.capture("ade-proposal");
    click(&mut w, "#agent-apply");
    refresh(&mut w);
    assert_eq!(
        state(&mut w, &target)["preferences"]["word_wrap"],
        !wrap,
        "{}",
        w.desk.borrow().notice
    );
    click(&mut w, "#agent-undo");
    refresh(&mut w);
    assert_eq!(state(&mut w, &target)["preferences"]["word_wrap"], wrap);
    assert_eq!(fs::read(&file).unwrap(), before);
    w.app.keys("Escape");
    refresh(&mut w);
    let draft = |allow| Action::SetComposer {
        target: target.clone(),
        text: "Keep this draft.".into(),
        allow_user_window: allow,
    };
    denied(&mut w, draft(false));
    assert_eq!(ok(&mut w, draft(true))["sent"], false);
    denied(&mut w, draft(true));
    denied(
        &mut w,
        Action::Send {
            target: target.clone(),
            allow_user_window: true,
        },
    );
    denied(
        &mut w,
        Action::PressKey {
            target,
            key: "Enter".into(),
            allow_user_window: true,
        },
    );
    assert_eq!(w.desk.borrow().tab().draft.text, "Keep this draft.");
    assert!(w.desk.borrow().tab().sending.is_none());
}
