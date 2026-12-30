use super::*;
use zgx::input::{InputEvent, PointerButton};
use zgx_script::driver::middle;

fn picker(models: usize, accounts: usize, height: u32, new_chat: bool) -> TestApp {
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
        host.window_size(rt.signal((1180., height as f32)));
        host
    });
    app.ui.scene.borrow_mut().resize(1180., height as f32);
    app.frames(8);
    prepare_text(&mut app, 1180, height);
    let j = &mut state["j"];
    j["online"] = json!(true);
    j["status"] = json!("Idle");
    if !new_chat {
        j["session_id"] = json!("review");
        j["catalog"] = json!([{"id":"review","title":"Review","status":"Idle"}]);
    }
    j["capabilities"] = json!([
        "routing_v1",
        "runtime_info",
        "route_pin_v1",
        "draft_model_catalog",
        "route_pin_settings_v1"
    ]);
    j["model"] = json!("gpt-5.4");
    j["provider"] = json!("OpenAI");
    j["account"] = json!("Team01");
    j["serving_account"] = json!("openai:Team01");
    let mut routes = Vec::new();
    let mut ids = vec!["gpt-5.4".to_owned()];
    ids.extend((1..models).map(|i| format!("demo-model-{i:02}")));
    let mut rows = Vec::new();
    for i in 1..=accounts {
        let account = format!("openai:Team{i:02}");
        rows.push(json!({"id":account, "windows":[{"window":"5h", "unit":"percent", "used":i}]}));
        for model in &ids {
            routes.push(
                json!({"model":model, "provider":"OpenAI", "account":account,
                "api_method":"native", "available":true, "reasoning_efforts":["low", "high"]}),
            );
        }
    }
    j["models"] = json!(ids);
    j["routes"] = json!(routes);
    j["session_efforts"] = json!(["low", "high"]);
    j["routing"] = json!({"mode":"auto","accounts":rows});
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(30);
    app.click("#composer-model");
    app.frames(30);
    assert_eq!(app.error(), None);
    app
}

fn expand(app: &mut TestApp, selector: &str) {
    let grip = format!("{selector}-grip");
    assert!(app.find(&grip).is_none());
    let before = app.bounds(selector);
    let (x, y) = middle(before);
    app.hover(selector);
    app.frames(4);
    assert!((middle(app.bounds(&grip)).0 - x).abs() <= 1.);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.frames(2);
    app.ui.dispatch(InputEvent::PointerMove { x, y: y - 64. });
    app.frames(6);
    assert!(app.find(&grip).is_some());
    app.ui.dispatch(InputEvent::PointerUp {
        x,
        y: y - 64.,
        button,
    });
    app.frames(24);
    let after = app.bounds(selector);
    assert!(
        after.y >= 0. && after.y < before.y - 54.,
        "{before:?} -> {after:?}"
    );
    app.hover("#draft");
    app.frames(4);
    assert!(app.find(&grip).is_none());
    assert_eq!(app.error(), None);
}

#[test]
fn model_resize_follows_filtered_results_and_keeps_keyboard_search() {
    let mut app = picker(24, 1, 810, false);
    expand(&mut app, "#model-resize");
    app.hover("#model-resize");
    app.frames(4);
    capture(&mut app, "picker-resize", 1180, 810);
    app.fill(r#"role:textbox "Search""#, "GPT-5.4");
    app.frames(16);
    assert!(app.find("#model-resize").is_none());
    assert!(app.find(r#"role:option "GPT-5.4""#).is_some());
    app.keys("Tab");
    app.frames(6);
    app.fill("#model-sources", "Team01");
    app.keys("Enter");
    app.frames(8);
    assert!(app.find(r#"role:option "GPT-5.4""#).is_some());
    assert!(app.find("#model-resize").is_none());
}

#[test]
fn source_only_overflow_and_routing_resize_have_independent_limits() {
    let mut app = picker(1, 18, 810, false);
    expand(&mut app, "#model-resize");
    app.fill("#model-sources", "Team01");
    app.frames(16);
    assert!(app.find("#model-resize").is_none());
    app.click("#model-picker-account");
    app.frames(32);
    expand(&mut app, "#routing-resize");
    app.hover("#routing-resize");
    app.frames(4);
    capture(&mut app, "routing-resize", 1180, 810);
    app.keys("Escape");
    app.frames(24);
    assert!(app.find("#routing-resize").is_none());
}

#[test]
fn model_resize_stays_in_a_short_window() {
    let mut app = picker(22, 1, 500, false);
    let edge = app.bounds("#model-resize");
    assert!(edge.y >= 0. && edge.y + edge.height < app.bounds("#composer-model").y);
    let footer = app.bounds("#model-picker-account");
    assert!(footer.y + footer.height <= 500. && footer.y + footer.height - edge.y < 300.);
}

#[test]
fn new_chat_resize_tracks_the_real_popup_side() {
    for (height, below) in [(720, false), (1160, true)] {
        let mut app = picker(22, 1, height, true);
        let button = app.bounds("#composer-model");
        let edge = app.bounds("#model-resize");
        let search = app.bounds("#model-sources");
        let footer = app.bounds("#model-picker-account");
        assert_eq!(search.y > button.y, below, "{button:?} -> {search:?}");
        if below {
            assert!(edge.y > footer.y, "{footer:?} -> {edge:?}");
        } else {
            assert!(edge.y < search.y, "{search:?} -> {edge:?}");
        }
    }
}
