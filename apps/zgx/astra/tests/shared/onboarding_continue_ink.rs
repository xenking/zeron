use zgx::scene::{Color, NodeId, NodeKind};
use zgx::theme::tok;
use zgx_script::{ScriptHost, testing::TestApp};

use super::ui_dir;

fn ink(app: &TestApp, node: NodeId) -> Option<Color> {
    let scene = app.ui.scene.borrow();
    let mut stack = vec![node];
    while let Some(id) = stack.pop() {
        if let NodeKind::Text { color, .. } = scene.kind(id) {
            return Some(*color);
        }
        stack.extend(scene.children(id).iter().rev().copied());
    }
    None
}

fn words(app: &mut TestApp, name: &str) -> Option<Color> {
    let button = app
        .find(&format!("role:button \"{name}\""))
        .unwrap_or_else(|| panic!("no {name}:\n{}", app.tree()));
    ink(app, button)
}

#[test]
fn the_footer_wears_each_schemes_ink() {
    let mut app = TestApp::new(|runtime| {
        let host = ScriptHost::new(runtime, ui_dir().join("app.luau"));
        host.shared("onboarding.start", "appearance");
        host.shared("onboarding.arrived", true);
        host.action("appearance", |_| {});
        host
    });
    app.ui.scene.borrow_mut().resize(1205., 705.);
    app.frames(30);
    assert_eq!(app.error(), None, "setup failed to load");
    for scheme in ["Light", "Dark", "Light", "System", "Dark", "Light"] {
        app.click(&format!("role:radio \"{scheme}\""));
        app.frames(30);
        let theme = app.ui.theme().root().clone();
        assert_eq!(
            words(&mut app, "Continue"),
            Some(theme.color_untracked(tok::TEXT_PRIMARY)),
            "after {scheme}: Continue's words in the scheme's text.primary"
        );
        assert_eq!(
            words(&mut app, "Back"),
            Some(theme.color_untracked(tok::TEXT_SECONDARY)),
            "after {scheme}: Back's words at rest in the scheme's text.secondary"
        );
    }
}
