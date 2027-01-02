//! Resize the existing work panel through its real pointer and keyboard paths.
use super::*;
use zgx::input::{InputEvent, PointerButton};
use zgx_script::driver::middle;

const EDGE: &str = "#panel-resize";
const GRIP: &str = "#panel-resize-grip";

fn inspector(storage: &std::path::Path) -> TestApp {
    let Shell { app, .. } = shell_with_storage(1500., Some(storage));
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    state["bookmark_key"] = json!("test-host:current");
    state["name"] = json!("This Mac");
    signal.set(Value::from_json(&state.to_string()).unwrap());
    app.frames(25);
    assert!(app.host.run_command("workers"));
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
fn a_drag_after_a_peer_split_is_a_new_edit_before_the_next_host_refresh() {
    let (Shell { mut app, actions }, mut state) = header::populated(1500.);
    state["peers"] = json!({"second":{"online":false,"files":[],"text":"Other draft"}});
    state["shared_layout"] = json!({"version":"19","trees":[{
        "kind":"row","shares":[0.45,0.55],
        "children":[{"kind":"leaf","id":"second"},{"kind":"leaf","id":state["pane"]}]
    }]});
    actions.borrow_mut().clear();
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(30);
    let edits = || {
        actions
            .borrow()
            .iter()
            .filter(|v| v["op"] == "tab_layout")
            .map(|v| v["arg"].clone())
            .collect::<Vec<_>>()
    };
    let ack = edits();
    assert_eq!(ack.len(), 1);
    assert_eq!(ack[0]["version"], "19");
    // Leave the inbound snapshot on screen. The host consumed its version
    // synchronously, so reusing it for a pointer event would lose the drag.
    actions.borrow_mut().clear();
    let (x, y) = middle(app.bounds("#split-divider-row:/1"));
    zgx_script::driver::drag_between(&mut app.ui, (x, y), (x + 72., y));
    app.frames(40);
    let changed = edits();
    assert!(!changed.is_empty());
    assert!(changed.iter().all(|v| v["version"] == ""));
    let shares = &changed.last().unwrap()["trees"][0]["shares"];
    assert!(shares[0].as_f64().unwrap() > 0.49);
    assert_eq!(app.error(), None);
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
    assert!(app.host.run_command("workers"));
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
    assert!(app.host.run_command("workers"));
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

const OPEN_FILE: &str = r#"role:button "Open changes.md""#;
const PREVIEW: &str = "#media-overlay";
const HANDLE: &str = "#preview-resize";

fn with_file(app: &mut TestApp, state: &mut Json) {
    app.host.async_action("astra.history_file", |_| async {
        Ok(Value::record([(
            "text",
            Value::from("Review the new navigation.\n\nThe sidebar keeps its width between chats."),
        )]))
    });
    state["j"]["rows"] = json!([
        {"role":"user","id":"one","text":"Compare [#file 1] with the draft.",
         "detail":{"files":[{"name":"changes.md","kind":"file","ordinal":1,"src":"journal:changes"}]}},
        {"role":"assistant","id":"two","text":"The first paragraph describes the new navigation. Review the change before publishing."}
    ]);
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(36);
    assert_eq!(app.error(), None);
}

#[test]
fn media_overlay_keeps_both_chat_lanes_still_during_drag() {
    let (Shell { mut app, actions }, mut state) = header::populated(1500.);
    state["draft"]["text"] = json!("Main draft");
    state["peers"] = json!({"second":{"online":false,"files":[],"text":"Peer draft"}});
    with_file(&mut app, &mut state);
    let tab = middle(app.bounds("#jcode-tab-102"));
    zgx_script::driver::right_click_at(&mut app.ui, tab);
    app.frames(24);
    app.click(r#"role:menuitem "Open to the left""#);
    app.frames(60);
    let active = format!("#split-lane-{}", state["pane"].as_str().unwrap());
    let layout = |app: &mut TestApp| {
        [active.as_str(), "#split-lane-second", "#draft", OPEN_FILE].map(|id| app.bounds(id))
    };
    // The first capture installs Metal text metrics, which remeasure the chip.
    capture(&mut app, "media-overlay-before", 1500, HEIGHT as u32);
    let before = layout(&mut app);
    assert!(before[1].width >= 288. && before[1].x < before[0].x);
    app.click(OPEN_FILE);
    app.frames(30);
    assert_eq!(layout(&mut app), before);
    let initial = app.bounds(PREVIEW);
    let (x, y) = middle(app.bounds(HANDLE));
    assert!((x - initial.x).abs() <= 1.);
    app.ui.input.forget_clicks();
    app.hover(HANDLE);
    app.frames(4);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    let x = x - 93.;
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.frames(4);
    assert_eq!(layout(&mut app), before);
    assert!(app.find("#preview-resize-grip").is_some());
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    app.frames(36);
    let wider = app.bounds(PREVIEW);
    assert!(
        (wider.width - initial.width - 93.).abs() <= 1.,
        "{initial:?} -> {wider:?}"
    );
    assert_eq!(layout(&mut app), before);
    capture(&mut app, "media-overlay-split", 1500, HEIGHT as u32);
    // A click over the concealed Send button must stop inside the opaque panel.
    let panel = app.find(PREVIEW).unwrap();
    let (x, y) = middle(app.bounds("#send"));
    assert!(x > wider.x && y > wider.y);
    let hit = app
        .ui
        .dispatch(InputEvent::PointerDown { x, y, button })
        .target
        .unwrap();
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    app.frames(5);
    {
        let scene = app.ui.scene.borrow();
        assert!(scene.is_within(hit, panel));
        let zgx::scene::NodeKind::Panel { quad, .. } = scene.kind(panel) else {
            panic!("Missing preview background")
        };
        assert_eq!(quad.fill.3, 255);
    }
    assert!(app.host.run_command("shell.close"));
    app.frames(20);
    assert!(app.find(PREVIEW).is_none());
    assert_eq!(layout(&mut app), before);
    assert_eq!(app.text("#draft"), "Main draft");
    assert!(app.tree().contains("Peer draft"));
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|a| a["op"] == "close" || a["op"] == "send")
    );
    assert_eq!(app.error(), None);
}

#[test]
fn media_overlay_exposes_the_current_width_limits_to_assistive_controls() {
    fn check(app: &mut TestApp, expected: f32) {
        app.frames(36);
        assert_eq!(app.error(), None);
        let room = app.bounds("#shell-page-room");
        let panel = app.bounds(PREVIEW);
        let max = room.width - 48.;
        assert!((panel.width - expected.clamp(280., max)).abs() <= 1.);
        assert!((panel.x + panel.width - room.x - room.width).abs() <= 1.);
        let edge = app.target(HANDLE).unwrap();
        let semantics = app.ui.semantics.borrow();
        let slider = semantics.get(edge).unwrap();
        assert_eq!(slider.role, zgx::semantics::Role::Slider);
        assert_eq!(slider.min, Some(280.));
        assert_eq!(slider.max, Some(f64::from(max)));
        assert!((slider.numeric_value.unwrap() - f64::from(panel.width)).abs() <= 1.);
    }

    let (Shell { mut app, .. }, mut state) = header::populated(1500.);
    app.ui.set_assistive_technology(true);
    with_file(&mut app, &mut state);
    app.click(OPEN_FILE);
    app.frames(24);
    let edge = app.target(HANDLE).unwrap();
    for width in [0., 9999., 720.] {
        assert!(app.ui.set_accessible_numeric_value(edge, width));
        check(&mut app, width as f32);
    }
    // A smaller window limits the displayed width without replacing the choice.
    app.ui.scene.borrow_mut().resize(780., HEIGHT);
    check(&mut app, 720.);
    assert!(app.bounds(PREVIEW).width < 720.);
    app.ui.scene.borrow_mut().resize(1500., HEIGHT);
    check(&mut app, 720.);
    assert_eq!(app.bounds(PREVIEW).width, 720.);
}

#[test]
fn media_overlay_remembers_width_across_chats_narrow_windows_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let launch = || {
        let Shell { mut app, .. } = shell_with_storage(1500., Some(dir.path()));
        let mut state: Json =
            serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
        with_file(&mut app, &mut state);
        assert!(app.find(PREVIEW).is_none());
        (app, state)
    };
    let (mut app, mut state) = launch();
    app.click(OPEN_FILE);
    app.frames(24);
    let initial = app.bounds(PREVIEW).width;
    let edge = app.target(HANDLE).unwrap();
    assert!(app.ui.input.focus(&app.ui.scene, Some(edge)));
    for _ in 0..4 {
        app.keys("shift+ArrowLeft");
        app.frames(3);
    }
    let chosen = app.bounds(PREVIEW).width;
    assert!((chosen - initial - 192.).abs() <= 1.);
    app.ui.scene.borrow_mut().resize(780., HEIGHT);
    app.frames(50);
    let overlay = app.bounds(PREVIEW);
    let room = app.bounds("#shell-page-room");
    assert!(overlay.width < chosen && overlay.x > room.x);
    assert!((overlay.x + overlay.width - room.x - room.width).abs() <= 1.);
    app.ui.scene.borrow_mut().resize(1500., HEIGHT);
    app.frames(50);
    assert_eq!(app.bounds(PREVIEW).width, chosen);
    state["token"] = json!("other-tab");
    state["j"]["session_id"] = json!("pending");
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(40);
    assert!(app.find(PREVIEW).is_none());
    app.click(OPEN_FILE);
    app.frames(24);
    assert_eq!(app.bounds(PREVIEW).width, chosen);
    app.host.save();
    drop(app);
    let (mut app, _) = launch();
    app.click(OPEN_FILE);
    app.frames(24);
    assert_eq!(app.bounds(PREVIEW).width, chosen);
    app.double_click(HANDLE);
    app.frames(24);
    assert_eq!(app.bounds(PREVIEW).width, initial);
    app.keys("Escape");
    app.frames(24);
    assert!(app.find(PREVIEW).is_none());
    assert_eq!(app.error(), None);
}
