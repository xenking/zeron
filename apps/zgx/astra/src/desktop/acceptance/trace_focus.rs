//! The expanded timeline owns only its pane. Exercise the shell outside
//! the scrolling chart, where a wheel has no chart handler to consume it.
use super::*;
use zgx::input::InputEvent;
use zgx_script::driver::middle;

#[test]
fn shell_trace_focus_and_wheel_stay_in_the_expanded_pane() {
    let tmp = tempfile::tempdir().unwrap();
    let mut desktop = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    let tab = &mut desktop.tabs[0];
    tab.target = Some("review".into());
    let view = &mut tab.harness.view;
    view.online = true;
    view.session_id = tab.target.clone();
    view.status = "Idle".into();
    view.trace = crate::trace::fixture::s1();
    let mut window = Window::new(desktop);
    window.app.frames(30);
    let sidebar = r#"#shell-sidebar >> role:button "New chat""#;
    let original = window.app.bounds(sidebar);
    window.app.click("#trace-open");
    window.settle(|d| d.tab().trace.open);
    window.app.frames(24);
    let app = &mut window.app;
    let layer = app.find("#shell-trace-layer").unwrap();
    let close = app.bounds("#trace-close");
    let (x, y) = middle(close);
    app.hover("#trace-close");
    app.frames(10);
    let focus = app.ui.input.focused().expect("timeline takes focus");
    assert!(app.ui.scene.borrow().is_within(focus, layer));
    for (delta_x, delta_y) in [(0., -156.), (0., 64.), (-38., 0.), (4., 23.)] {
        app.ui.input.pause_scrolling();
        let wheel = app.ui.dispatch(InputEvent::Scroll {
            x,
            y,
            delta_x,
            delta_y,
        });
        app.frames(6);
        assert!(wheel.default_prevented, "unhandled wheel over header");
        assert!(
            app.ui
                .scene
                .borrow()
                .is_within(wheel.target.unwrap(), layer)
        );
        assert!(
            app.ui
                .scene
                .borrow()
                .is_within(app.ui.input.hovered().unwrap(), layer)
        );
        assert_eq!(app.ui.input.focused(), Some(focus));
        assert_eq!(app.bounds(sidebar), original);
        assert_eq!(app.bounds("#trace-close"), close);
        assert_eq!(app.error(), None);
    }
    window.capture("shell-timeline-focus");
    window.app.click("#trace-close");
    window.settle(|d| !d.tab().trace.open);
    window.app.frames(24);
    let sidebar = window.app.find("#shell-sidebar").unwrap();
    assert!(
        window.app.ui.input.focused().is_none_or(|node| !window
            .app
            .ui
            .scene
            .borrow()
            .is_within(node, sidebar))
    );
    window.app.click("#draft");
    window.app.frames(4);
    assert!(
        window
            .app
            .tree()
            .lines()
            .any(|line| line.contains("#draft") && line.contains(" focused"))
    );
}
