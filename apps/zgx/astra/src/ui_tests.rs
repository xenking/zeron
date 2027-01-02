use super::*;
use crate::desktop::Desktop;
use serde_json::json;
use zgx_script::{Value, testing::TestApp};

#[test]
fn window_connect_chat_panels_and_shortcuts() {
    let dir = tempfile::tempdir().unwrap();
    let store = crate::profile::Store::open(dir.path().join("profile")).unwrap();
    let mut state = Desktop::new(store).unwrap().state();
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
        host.action("astra", |_| {});
        host.window_size(rt.signal((1320., 846.)));
        host
    });
    app.ui.scene.borrow_mut().resize(1320., 846.);
    app.frames(5);
    assert!(app.tree().contains("Connect to Jcode"), "{}", app.tree());
    assert!(app.tree().contains("#shell-sidebar") && app.tree().contains("#shell-chats"));
    app.fill("#draft", "Unsent buffer");
    app.keys("Enter");
    app.frames(4);
    assert!(app.tree().contains("Unsent buffer"));
    app.click("#connect");
    state["j"]["online"] = json!(true);
    state["j"]["session_id"] = json!("session_1");
    state["j"]["status"] = json!("Running");
    state["j"]["pending_model"] = json!("next-model");
    state["j"]["running"] = json!(true);
    state["j"]["turn_epoch"] = json!(1);
    state["j"]["rollout"] = json!("Waiting for a slot");
    state["j"]["cancellable_rollout"] = json!("update-1");
    state["j"]["retry_ready"] = json!(true);
    state["j"]["unconfirmed_id"] = json!("prompt-1");
    state["j"]["earlier"] = json!(true);
    state["j"]["capabilities"] = json!([
        "runtime_commands",
        "skill_message_v1",
        "queued_prompt_active_skill",
        "bounded_history_v1",
        "clean_history_v1",
        "queued_prompt_mutations_v1",
        "force_stop_turn_v1"
    ]);
    state["j"]["skills"] = json!([{"name":"plan","mode":true},{"name":"inspect"}]);
    state["j"]["details"] = json!({"total_tokens":1000, "limit_tokens":8000,
        "categories":[{"kind":"conversation","tokens":800},{"kind":"system_prompt","tokens":100}],
        "conversation":{"total_tokens":800,"parts":[{"kind":"user","tokens":790}]},
        "action_forecast":{"compact_measurement":{"before_tokens":700,"after_tokens":1000}}});
    state["j"]["workers"] =
        json!([{"session_id":"child","agent_label":"Worker","status":"running"}]);
    state["j"]["background"] =
        json!({"tasks":[{"task_id":"a","label":"Build","status":"completed"}]});
    state["j"]["catalog"] =
        json!([{"id":"session_1","title":"Running example","status":"Running"}]);
    state["j"]["rows"] = json!([{"id":"1","role":"user","text":"Example message"},{"id":"2","role":"assistant","text":"Ready for review"}]);
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(10);
    assert!(app.tree().contains("Ready for review"), "{}", app.tree());
    app.click("#jcode-composer-menu");
    app.frames(12);
    app.click(r#"role:option "Modes /mode""#);
    app.frames(16);
    assert!(app.find(r#"role:option "inspect""#).is_none());
    app.click(r#"role:option "plan""#);
    app.frames(16);
    assert_eq!(app.error(), None);
    state["j"]["skill_context"]["pinned"] = json!(["plan"]);
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(12);
    assert!(app.tree().contains("plan · Pinned"), "{}", app.tree());
    app.keys("Escape");
    app.frames(20);
    app.click("#composer-attach");
    app.frames(18);
    app.click(r#"role:option "Skills /skills""#);
    app.frames(16);
    assert!(
        !app.tree()
            .lines()
            .any(|l| l.contains("option \"plan\"") && !l.contains("hidden"))
    );
    app.click(r#"role:option "inspect""#);
    app.frames(12);
    assert!(app.tree().contains("inspect · Next prompt only"));
    app.click("#next-skill");
    app.frames(12);
    assert!(app.find("#next-skill").is_none());
    assert!(app.tree().contains("plan · Pinned"));
    for action in [
        "shell.settings",
        "shell.new_chat",
        "shell.toggle_sidebar",
        "shell.toggle_sidebar",
        "context",
        "workers",
        "models",
        "queue",
        "results",
        "hosts",
        "files",
        "changes",
        "fleet",
        "inbox",
        "theme",
        "dismiss",
    ] {
        assert!(app.host.run_command(action));
        app.frames(5);
        assert_eq!(app.error(), None);
        if action == "shell.settings" {
            // The synthetic host records New Chat without creating a tab.
            // Return to the transcript through the native settings action.
            app.click(r#"role:button "Back to chats""#);
            app.frames(12);
        }
        if action == "context" {
            app.click("#context-breakdown");
            app.frames(10);
            let text = app.texts().join("\n");
            assert!(text.contains("+300 tokens"), "{text}");
            assert!(!text.contains("Other"), "{text}");
            app.click("#context-open-conversation");
            app.frames(10);
            assert!(app.texts().join("\n").contains("Other"));
            assert!(app.find("#context-bar-conversation-other").is_some());
        }
        if action == "models" {
            assert!(app.find(r#"role:button "Cancel switch""#).is_some());
        }
        if action == "queue" {
            for (waiting, ready) in [(true, true), (false, false), (false, true)] {
                state["j"]["retry_ready"] = json!(ready);
                state["j"]["rollout"] = json!(waiting.then_some("Waiting for a slot"));
                state["j"]["cancellable_rollout"] = json!(waiting.then_some("update-1"));
                app.host
                    .shared("astra", Value::Nil)
                    .set(Value::from_json(&state.to_string()).unwrap());
                app.frames(8);
                assert!(app.find(r#"role:button "Remove from queue""#).is_some());
                assert_eq!(
                    app.find(r#"role:button "Retry same ID""#).is_some(),
                    ready && !waiting
                );
                assert_eq!(
                    app.find(r##"#session-action >> role:button "Cancel wait""##)
                        .is_some(),
                    waiting,
                    "{}",
                    app.tree()
                );
            }
            assert!(app.find(r#"role:button "Force stop…""#).is_some());
            app.click(r#"role:button "Force stop…""#);
            app.frames(3);
            assert!(app.texts().join("\n").contains("Confirm force stop"));
            // A running -> running snapshot can span a completed turn.
            state["j"]["turn_epoch"] = json!(2);
            for running in [true, false, true] {
                state["j"]["running"] = json!(running);
                app.host
                    .shared("astra", Value::Nil)
                    .set(Value::from_json(&state.to_string()).unwrap());
                app.frames(4);
                assert!(!app.texts().join("\n").contains("Confirm force stop"));
            }
            assert!(app.find(r#"role:button "Retry same ID""#).is_some());
            assert!(app.find(r#"role:button "Cancel wait""#).is_none());
        }
        if action == "results" {
            assert!(app.find(r#"role:button "Load earlier""#).is_some());
            assert!(app.find(r#"role:button "Clean Chat""#).is_none());
        }
        if action == "workers" {
            assert!(app.texts().join("\n").contains("Task history"));
        }
    }
    state["j"]["online"] = json!(false);
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(5);
    assert!(!app.tree().contains("Ready for review"));
    assert!(
        app.host.error().get().is_none(),
        "{:?}",
        app.host.error().get()
    );
}

#[test]
fn native_markers_follow_message_ids_across_page_and_profile_changes() {
    use std::{cell::Cell, rc::Rc};
    let dir = tempfile::tempdir().unwrap();
    let store = crate::profile::Store::open(dir.path().join("profile")).unwrap();
    let mut state = Desktop::new(store).unwrap().state();
    let earlier = Rc::new(Cell::new(0u32));
    let count = earlier.clone();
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
            let msg: serde_json::Value = serde_json::from_str(&event.to_json()).unwrap();
            if msg["op"] == "command" && msg["arg"]["kind"] == "earlier" {
                count.set(count.get() + 1);
            }
        });
        host.window_size(rt.signal((960., 668.)));
        host
    });
    app.ui.scene.borrow_mut().resize(960., 668.);
    app.frames(6);
    let publish = |app: &TestApp, state: &serde_json::Value| {
        app.host
            .shared("astra", Value::Nil)
            .set(Value::from_json(&state.to_string()).unwrap());
        app.frames(14);
        assert_eq!(app.error(), None);
    };
    state["bookmark_key"] = json!("host_a:session_1");
    state["j"]["online"] = json!(true);
    state["j"]["session_id"] = json!("session_1");
    state["j"]["status"] = json!("Idle");
    state["j"]["capabilities"] = json!(["bounded_history_v1"]);
    state["j"]["earlier"] = json!(true);
    state["j"]["catalog"] = json!([{"id":"session_1","title":"Review","status":"idle"}]);
    state["j"]["rows"] = json!([{"id":"one","role":"user","text":"Inspect the patch"},{"id":"two","role":"assistant","text":"Ready for review"}]);
    publish(&app, &state);
    assert_eq!(earlier.get(), 0);
    app.click(r#"role:button "Message 1""#);
    app.frames(6);
    assert!(app.host.run_command("jcode.bookmark"));
    app.frames(6);
    assert!(app.tree().contains("Bookmarked message 1"));
    assert!(app.host.run_command("jcode.previous"));
    app.frames(6);
    assert_eq!(earlier.get(), 1);
    // A streamed tail must neither trigger a duplicate fetch nor steal the jump.
    state["j"]["rows"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"tail","role":"assistant","text":"Live tail"}));
    publish(&app, &state);
    assert_eq!(earlier.get(), 1);
    state["j"]["earlier"] = json!(false);
    state["j"]["rows"].as_array_mut().unwrap().insert(
        0,
        json!({"id":"previous","role":"assistant","text":"Earlier result"}),
    );
    publish(&app, &state);
    assert!(app.tree().contains("Bookmarked message 2"));
    assert!(app.host.run_command("jcode.bookmark"));
    app.frames(6);
    assert!(app.tree().contains("Bookmarked message 1"));
    let first = state["j"]["rows"].as_array_mut().unwrap().remove(0);
    state["j"]["earlier"] = json!(true);
    publish(&app, &state);
    app.click(r#"role:button "Bookmarked message 1""#);
    app.frames(3);
    assert!(app.host.run_command("jcode.previous_bookmark"));
    app.frames(5);
    assert_eq!(earlier.get(), 2);
    state["j"]["rows"].as_array_mut().unwrap().insert(0, first);
    publish(&app, &state);
    let selected = app.host.shared("chat.jcode.selected_mark", Value::Nil);
    assert!(selected.get().to_json().contains("/previous"));
    assert!(app.host.run_command("jcode.previous"));
    app.frames(5);
    assert_eq!(earlier.get(), 3);
    state["bookmark_key"] = json!("host_b:session_1");
    state["token"] = json!("2-1");
    state["id"] = json!(2);
    publish(&app, &state);
    state["j"]["rows"].as_array_mut().unwrap().insert(
        0,
        json!({"id":"stale","role":"assistant","text":"Different profile"}),
    );
    publish(&app, &state);
    assert!(!app.tree().contains("Bookmarked message"));
    assert!(!selected.get().to_json().contains("/stale"));
    assert_eq!(earlier.get(), 3);
}

mod about;
mod composer_menu;
mod file_mentions;
mod layout;
mod rail;
mod resize_dock;
mod resize_model;
mod skill_hint;
mod skills;

mod appearance;

// Use the packaged monospace face when measuring code and tool receipts.
fn window_renderer(width: u32, height: u32) -> zgx_gpu::GpuRenderer {
    let gpu = zgx_gpu::GpuRenderer::new(width, height).unwrap();
    for bytes in [
        &include_bytes!("../../fonts/GeistMono.ttf")[..],
        include_bytes!("../../fonts/GeistMono-Medium.ttf"),
    ] {
        let font = zgx_gpu::text::FontData::new(std::sync::Arc::<[u8]>::from(bytes)).unwrap();
        gpu.context().add_font(&font);
    }
    gpu
}

// Caret placement depends on shaped text, so install the same metrics as
// the window before starting a dictation in a recorded scenario.
pub(crate) fn prepare_text(app: &mut TestApp, width: u32, height: u32) {
    if std::env::var_os("ASTRA_TEST_RENDER").is_some() {
        let gpu = window_renderer(width, height);
        gpu.install_text(&mut app.ui.scene.borrow_mut());
        app.ui.refresh_text_geometry();
        app.frames(6);
    }
}

pub(crate) fn capture(app: &mut TestApp, name: &str, width: u32, height: u32) {
    let Some(dir) = std::env::var_os("ASTRA_TEST_RENDER") else {
        return;
    };
    let mut gpu = window_renderer(width, height);
    // This scene was mounted before Metal could measure the window's text.
    gpu.install_text(&mut app.ui.scene.borrow_mut());
    app.ui.refresh_text_geometry();
    app.frames(6);
    app.ui.scene.borrow_mut().flush();
    gpu.render(
        &app.ui.scene.borrow(),
        &[zgx::scene::Rect::new(0., 0., width as f32, height as f32)],
    )
    .unwrap();
    let pixels = gpu.readback().unwrap();
    let file = std::fs::File::create(PathBuf::from(dir).join(format!("{name}.png"))).unwrap();
    let mut png = png::Encoder::new(file, width, height);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
}
