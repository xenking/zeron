use super::*;
use serde_json::Value as Json;
use zgx::input::{InputEvent, PointerButton};
use zgx_script::driver::middle;

fn queue(app: &mut TestApp, state: &mut Json, count: usize) {
    state["j"]["queue"] = Json::Array(
        (1..=count)
            .map(|i| json!({"id":format!("q{i}"),"text":format!("Update {i}")}))
            .collect(),
    );
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(40);
    assert_eq!(app.error(), None);
}

#[test]
fn tray_resize_tracks_real_overflow_hover_and_scroll_position() {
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
        host.window_size(rt.signal((1024., 720.)));
        host
    });
    app.ui.scene.borrow_mut().resize(1024., 720.);
    app.frames(8);
    prepare_text(&mut app, 1024, 720);
    state["j"]["online"] = json!(true);
    state["j"]["session_id"] = json!("review");
    state["j"]["status"] = json!("Idle");
    state["j"]["catalog"] = json!([{"id":"review","title":"Review","status":"Idle"}]);
    state["can_undo"] = json!(true);
    queue(&mut app, &mut state, 1);
    assert!(app.find(r#"role:button "Open Queued""#).is_none());
    let short = app.bounds("#delivery-scroll");
    assert!(short.height > 20. && short.height < 84., "{short:?}");
    assert!(app.find("#delivery-resize").is_none());

    queue(&mut app, &mut state, 18);
    let before = app.bounds("#delivery-scroll");
    let scroll = app.find("#delivery-scroll").unwrap();
    let edge = app.bounds("#delivery-resize");
    assert!(edge.y + edge.height < before.y);
    assert!(app.find("#delivery-resize-grip").is_none());
    app.scroll("#delivery-scroll", 90.);
    app.frames(24);
    let (offset, range, _) = app.ui.scroll_report(scroll).unwrap();
    assert!(offset > 40. && range > 160., "{offset} / {range}");
    app.hover("#delivery-resize");
    app.frames(4);
    let (x, y) = middle(edge);
    let grip = app.bounds("#delivery-resize-grip");
    assert!((middle(grip).0 - middle(before).0).abs() <= 1.);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.frames(2);
    app.ui.dispatch(InputEvent::PointerMove { x, y: y - 72. });
    app.frames(4);
    assert!(app.find("#delivery-resize-grip").is_some());
    let during = app.bounds("#delivery-scroll");
    assert!(
        during.height > before.height + 60.,
        "{before:?} -> {during:?}"
    );
    app.ui.dispatch(InputEvent::PointerUp {
        x,
        y: y - 72.,
        button,
    });
    app.frames(30);
    let after = app.bounds("#delivery-scroll");
    assert!((after.height - during.height).abs() <= 1.);
    assert!(after.y + after.height < app.bounds("#draft").y);
    assert!((app.ui.scroll_report(scroll).unwrap().0 - offset).abs() <= 1.);
    app.hover("#delivery-resize");
    app.frames(4);
    capture(&mut app, "queue-resize", 1024, 720);
    app.hover("#draft");
    app.frames(4);
    assert!(app.find("#delivery-resize-grip").is_none());
    app.click(r#"role:button "Toggle queued messages""#);
    app.frames(36);
    assert!(app.find("#delivery-resize").is_none());
    app.click(r#"role:button "Toggle queued messages""#);
    app.frames(36);
    assert!((app.bounds("#delivery-scroll").height - after.height).abs() <= 1.);
    queue(&mut app, &mut state, 1);
    assert!(app.find("#delivery-resize").is_none());
    assert!((app.bounds("#delivery-scroll").height - short.height).abs() <= 1.);
}
