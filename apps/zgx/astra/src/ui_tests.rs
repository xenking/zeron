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
    state["j"]["rollout"] = json!("Waiting for a slot");
    state["j"]["retry_ready"] = json!(true);
    state["j"]["unconfirmed_id"] = json!("prompt-1");
    state["j"]["earlier"] = json!(true);
    state["j"]["capabilities"] = json!([
        "bounded_history_v1",
        "clean_history_v1",
        "force_stop_turn_v1"
    ]);
    state["j"]["details"] = json!({"total_tokens":1000,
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
        if action == "context" {
            assert!(app.tree().contains("+300 tokens"), "{}", app.tree());
            assert!(app.tree().contains("Other"));
        }
        if action == "models" {
            assert!(app.tree().contains("Cancel switch"));
        }
        if action == "queue" {
            assert!(app.tree().contains("Force stop…"));
            app.click(r#"role:button "Force stop…""#);
            app.frames(3);
            assert!(app.tree().contains("Confirm force stop"));
            for running in [false, true] {
                state["j"]["running"] = json!(running);
                app.host
                    .shared("astra", Value::Nil)
                    .set(Value::from_json(&state.to_string()).unwrap());
                app.frames(4);
                assert!(!app.tree().contains("Confirm force stop"));
            }
            assert!(app.tree().contains("Retry same ID") && app.tree().contains("Cancel wait"));
        }
        if action == "results" {
            assert!(app.tree().contains("Load earlier") && app.tree().contains("Clean Chat"));
        }
        if action == "workers" {
            assert!(app.tree().contains("Task history"));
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
