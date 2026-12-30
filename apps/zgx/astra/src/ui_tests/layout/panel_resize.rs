//! Resize the existing work panel through its real pointer and keyboard paths.
use super::*;
use zgx::input::{InputEvent, PointerButton};
use zgx_script::driver::middle;

const EDGE: &str = "#panel-resize";
const GRIP: &str = "#panel-resize-grip";

fn inspector(storage: &std::path::Path) -> TestApp {
    let Shell { mut app, .. } = shell_with_storage(1500., Some(storage));
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    state["bookmark_key"] = json!("test-host:current");
    state["name"] = json!("This Mac");
    signal.set(Value::from_json(&state.to_string()).unwrap());
    app.frames(25);
    app.click("#connect");
    app.frames(48);
    assert_eq!(app.error(), None);
    app
}

fn width(app: &mut TestApp) -> f32 {
    let chat = app.bounds("#shell-page-room");
    let files = app.bounds("#shell-files");
    let inspector = app.bounds("#jcode-inspector");
    let draft = app.bounds("#draft");
    assert!(
        (inspector.width - files.width).abs() <= 1.,
        "{inspector:?} {files:?}"
    );
    assert!(
        chat.width >= 332. && chat.x + chat.width <= files.x,
        "{chat:?} {files:?}"
    );
    assert!(
        draft.width > 80. && draft.x + draft.width <= files.x,
        "{draft:?} {files:?}"
    );
    assert!(files.width >= 279. && files.x + files.width <= app.bounds("#shell").width);
    files.width
}

fn drag(app: &mut TestApp, by: f32) -> f32 {
    app.ui.input.forget_clicks();
    app.hover(EDGE);
    app.frames(4);
    let (x, y) = middle(app.bounds(EDGE));
    let (gx, gy) = middle(app.bounds(GRIP));
    assert!((gx - x).abs() <= 1. && (gy - y).abs() <= 1.);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.frames(1);
    let x = x - by;
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.frames(2);
    let during = width(app);
    assert!(app.find(GRIP).is_some());
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    app.ui.input.forget_clicks();
    app.frames(36);
    assert!((width(app) - during).abs() <= 1.);
    app.hover("#draft");
    app.frames(3);
    assert!(app.find(GRIP).is_none());
    during
}

#[test]
fn panel_resize_temporarily_shows_the_focused_chat_when_the_split_no_longer_fits() {
    let (Shell { mut app, actions }, mut state) = header::populated(1500.);
    let active = format!("#split-lane-{}", state["pane"].as_str().unwrap());
    let other = "#split-lane-second";
    state["draft"]["text"] = json!("Main draft");
    state["peers"] = json!({"second":{"online":false,"files":[],"text":"Peer draft"}});
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(25);
    let tab = middle(app.bounds("#jcode-tab-102"));
    zgx_script::driver::right_click_at(&mut app.ui, tab);
    app.frames(24);
    app.click(r#"role:menuitem "Open to the left""#);
    app.frames(60);
    let before = app.bounds(other);
    assert!(before.x < app.bounds(&active).x && before.width >= 288.);
    assert!(app.host.run_command("cache"));
    app.frames(60);
    let chosen = drag(&mut app, 500.);
    let after = app.bounds(other);
    assert!(
        after.width >= 288. && after.width < before.width,
        "{before:?} {after:?}"
    );
    assert!(app.bounds(&active).width >= 288.);
    capture(&mut app, "panel-split", 1500, HEIGHT as u32);
    app.ui.scene.borrow_mut().resize(780., HEIGHT);
    app.frames(60);
    assert!(width(&mut app) < chosen);
    assert_eq!(app.text("#draft"), "Main draft");
    assert!(
        !app.find(other)
            .is_some_and(|id| app.ui.scene.borrow().layout_visible(id))
    );
    app.ui.scene.borrow_mut().resize(1500., HEIGHT);
    app.frames(60);
    assert!((width(&mut app) - chosen).abs() <= 1.);
    assert_eq!(app.bounds(other), after);
    assert_eq!(app.text("#draft"), "Main draft");
    assert!(app.tree().contains("Peer draft"));
    assert!(!actions.borrow().iter().any(|event| event["op"] == "send"));
    assert_eq!(app.error(), None);
}

#[test]
fn panel_resize_follows_the_pointer_and_remembers_the_choice_after_window_changes() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = inspector(temp.path());
    let initial = width(&mut app);
    assert!(app.find(GRIP).is_none());
    let chosen = drag(&mut app, 93.);
    assert!(
        (chosen - initial - 93.).abs() <= 1.,
        "{initial} -> {chosen}"
    );
    app.hover(EDGE);
    app.frames(5);
    capture(&mut app, "panel-wide", 1500, HEIGHT as u32);
    for (index, w) in [1100, 940, 780, 812, 920, 1500].into_iter().enumerate() {
        app.ui.scene.borrow_mut().resize(w as f32, HEIGHT);
        app.frames(60);
        let actual = width(&mut app);
        assert!(actual <= chosen + 1.);
        if index == 2 {
            assert!((actual - 433.).abs() <= 1., "narrow panel {actual}");
            capture(&mut app, "panel-narrow", w, HEIGHT as u32);
        }
    }
    assert!((width(&mut app) - chosen).abs() <= 1.);
    for _ in 0..2 {
        assert!(app.host.run_command("shell.toggle_sidebar"));
        app.frames(48);
        assert!((width(&mut app) - chosen).abs() <= 1.);
    }
    assert!(app.host.run_command("dismiss"));
    app.frames(48);
    app.click("#connect");
    app.frames(48);
    assert!((width(&mut app) - chosen).abs() <= 1.);
    app.click("#panel-expand");
    app.frames(48);
    assert_eq!(app.bounds(EDGE).width, 0.);
    app.click("#panel-expand");
    app.frames(48);
    assert!((width(&mut app) - chosen).abs() <= 1.);
    assert_eq!(app.text("#draft"), "Keep this draft");
    app.host.save();
    drop(app);

    let mut app = inspector(temp.path());
    assert!((width(&mut app) - chosen).abs() <= 1.);
    assert!((drag(&mut app, -500.) - 280.).abs() <= 1.);
    app.double_click(EDGE);
    app.frames(48);
    assert!((width(&mut app) - initial).abs() <= 1.);
    let edge = app.target(EDGE).unwrap();
    assert!(app.ui.input.focus(&app.ui.scene, Some(edge)));
    for (key, by) in [("ArrowLeft", 12.), ("shift+ArrowRight", -36.), ("Home", 0.)] {
        app.keys(key);
        app.frames(48);
        let now = width(&mut app);
        assert!((now - initial - by).abs() <= 1., "{initial} {key} {now}");
    }
    assert_eq!(app.error(), None);
}
