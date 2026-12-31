use super::{
    skills::{apply, fixture},
    *,
};

const MODES: &str = r#"role:option "Modes /mode""#;
const SKILLS: &str = r#"role:option "Skills /skills""#;
const MCP: &str = r#"role:option "MCP""#;
const FILE: &str = r#"role:option "Attach a file…""#;

fn open(app: &mut TestApp, anchor: &str) {
    app.click(anchor);
    app.frames(20);
    for item in [MODES, SKILLS, MCP, FILE] {
        assert!(app.shown(item), "{anchor}: {item}\n{}", app.tree());
    }
}

#[test]
fn composer_plus_keeps_all_actions_and_never_nests_another_mcp_picker() {
    let (mut app, mut state, events) = fixture(1320.);
    prepare_text(&mut app, 1320, 840);
    state["j"]["skills"] = json!([
        {"name":"Plan","mode":true, "icon":"checklist"},
        {"name":"Review","mode":true, "icon":"eye"},
        {"name":"Debug","mode":true, "icon":"bug"},
        {"name":"Concise","mode":true},
        {"name":"Inspect","mode":false}
    ]);
    state["j"]["skill_context"]["pinned"] = json!(["Plan", "Review", "Debug"]);
    state["j"]["session_tools"] = json!({"count":3, "failed":["Mail"],"tools":[
        {"name":"mcp__Calendar__list_events"},{"name":"mcp__Calendar__new_event"},
        {"name":"mcp__Workspace__list_files"}
    ]});
    apply(&mut app, &state);
    app.fill("#draft", "Check the release notes");
    app.frames(20);
    for n in 1..=3 {
        assert!(app.shown(&format!("#mode-icon-{n}")));
    }
    assert!(!app.shown("#mode-label"));
    for (action, frame) in [
        (MODES, "composer-modes"),
        (SKILLS, "composer-skills"),
        (MCP, "composer-mcp"),
    ] {
        open(&mut app, "#composer-attach");
        if action == MODES {
            capture(&mut app, "composer-add", 1320, 840);
        }
        app.click(action);
        app.frames(24);
        assert_eq!(app.error(), None);
        assert!(!app.shown(FILE) && !app.shown(MCP));
        assert_eq!(app.shown(r#"role:option "Plan""#), action == MODES);
        assert_eq!(app.shown(r#"role:option "Inspect""#), action == SKILLS);
        if action == MCP {
            app.click("#mcp-server-1");
            app.frames(20);
            let tree = app.tree();
            assert!(
                tree.contains("list_events") && tree.contains("new_event"),
                "{tree}"
            );
            assert!(
                !tree
                    .lines()
                    .any(|l| l.contains("Tools & MCP") && !l.contains("hidden"))
            );
        }
        capture(&mut app, frame, 1320, 840);
        app.keys("Escape");
        app.frames(24);
        assert!(!app.shown("#mcp-scroll"));
        assert_eq!(app.text("#draft"), "Check the release notes");
    }
    let events = events.borrow();
    assert_eq!(
        events
            .iter()
            .filter(|e| e["arg"]["kind"] == "mcp" && e["arg"]["action"] == "tools")
            .count(),
        1,
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .all(|e| e["op"] != "send" && e["op"] != "attach")
    );
}

#[test]
fn pinned_icons_open_modes_directly_and_the_unpinned_plus_still_opens_add() {
    let (mut app, mut state, events) = fixture(1320.);
    prepare_text(&mut app, 1320, 840);
    app.fill("#draft", "Keep this text");
    for icon in ["#mode-icon-1", "#mode-icon-2"] {
        app.click(icon);
        app.frames(24);
        assert!(app.shown(r#"role:textbox "Find a mode""#), "{}", app.tree());
        assert!(app.shown(r#"role:option "plan""#));
        assert!(!app.shown(FILE) && !app.shown(MODES) && !app.shown(SKILLS));
        if icon == "#mode-icon-2" {
            capture(&mut app, "composer-pinned-modes", 1320, 840);
        }
        app.keys("Escape");
        app.frames(24);
        assert_eq!(app.text("#draft"), "Keep this text");
    }
    assert!(
        events
            .borrow()
            .iter()
            .all(|event| event["op"] != "send" && event["arg"]["kind"] != "pin_skill")
    );
    state["j"]["skill_context"]["pinned"] = json!([]);
    apply(&mut app, &state);
    open(&mut app, "#jcode-composer-menu");
}

#[test]
fn composer_root_only_labels_one_fitting_mode_and_drops_the_old_tab_menu() {
    for (width, name, show) in [
        (1320., "Plan", true),
        (650., "Plan", false),
        (860., "Extremely-long-review-and-testing-mode", false),
    ] {
        let (mut app, mut state, _) = fixture(width);
        prepare_text(&mut app, width as u32, 840);
        state["j"]["skill_context"]["pinned"] = json!([name]);
        apply(&mut app, &state);
        app.frames(20);
        assert_eq!(
            app.shown("#mode-label"),
            show,
            "{width}: {name}\n{}",
            app.tree()
        );
        assert!(app.shown("#mode-icon-1"));
        if show {
            capture(&mut app, "composer-mode-single", width as u32, 840);
        }
        app.click("#jcode-composer-menu");
        app.frames(18);
        assert!(app.shown(r#"role:textbox "Find a mode""#));
        assert!(!app.shown(MODES));
        state["token"] = json!("skill-b");
        apply(&mut app, &state);
        assert!(!app.shown(r#"role:textbox "Find a mode""#));
    }
}
