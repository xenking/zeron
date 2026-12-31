use super::{
    skills::{apply, fixture},
    *,
};
use serde_json::Value as Json;

#[test]
fn the_jcode_composer_only_stops_on_escape_when_enabled() {
    let (mut app, mut state, events) = fixture(1320.);
    state["j"]["running"] = json!(true);
    state["j"]["status"] = json!("Running");
    apply(&mut app, &state);
    app.click("#draft");
    app.keys("Escape");
    app.frames(10);
    assert!(!events.borrow().iter().any(|e| e["arg"]["kind"] == "cancel"));

    app.host
        .set_state("settings_escape_stops", Value::Bool(true))
        .unwrap();
    app.click("#draft");
    app.keys("Escape");
    app.frames(10);
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| e["op"] == "command" && e["arg"]["kind"] == "cancel")
            .count(),
        1
    );

    assert_eq!(app.error(), None);
}

#[test]
fn the_jcode_composer_obeys_the_reviewed_send_binding() {
    for (binding, newline, send) in [
        ("mod_enter", "Enter", "cmd+Enter"),
        ("enter", "shift+Enter", "Enter"),
    ] {
        let (mut app, _, events) = fixture(1320.);
        app.host
            .set_state("settings_send_with", Value::from(binding))
            .unwrap();
        app.fill("#draft", "First line");
        // ZGX paints each line separately. TestApp::text only sees the first one.
        let editor = app.ui.focused_editor().unwrap();
        assert_eq!(editor.node, app.find("#draft").unwrap());
        app.keys(newline);
        app.frames(12);
        assert_eq!(editor.value().get(), "First line\n", "{binding}");
        app.ui
            .dispatch(zgx::input::InputEvent::Text("Second line".into()));
        app.frames(12);
        let expected = "First line\nSecond line";
        assert_eq!(editor.value().get(), expected, "{binding}");
        {
            let actions = events.borrow();
            let draft = actions.iter().rfind(|e| e["op"] == "draft").unwrap();
            assert_eq!(draft["arg"]["text"], expected, "{binding}");
            assert!(actions.iter().all(|e| e["op"] != "send"), "{binding}");
        }
        app.keys(send);
        app.frames(12);
        let actions = events.borrow();
        let mut sent = actions.iter().filter(|e| e["op"] == "send");
        assert_eq!(sent.next().unwrap()["arg"]["text"], expected, "{binding}");
        assert!(sent.next().is_none(), "{binding}");
        assert_eq!(app.error(), None);
    }
}

// Measure resolved Zeron roles so the test catches a palette that appears
// in Settings but never reaches the active window.
fn contrast(ink: &Json, background: &Json) -> f64 {
    let luminance = |v: &Json| {
        let color = v.as_str().unwrap().strip_prefix('#').unwrap();
        assert!(color.len() == 6 || color.ends_with("ff"), "{color}");
        let linear = |i: usize| {
            let c = f64::from(u8::from_str_radix(&color[i..i + 2], 16).unwrap()) / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(0) + 0.7152 * linear(2) + 0.0722 * linear(4)
    };
    let (a, b) = (luminance(ink), luminance(background));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn ristretto_keeps_text_code_controls_and_terminal_legible_and_restores_zeron() {
    let app = TestApp::new(|rt| {
        let host = ScriptHost::new(
            rt,
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui/theme_check_fixture.luau"),
        );
        host.shared("jcode", true);
        host
    });
    app.host
        .shared("theme_check.keys", Value::Nil)
        .set(Value::from_json(r#"["zeron.window","text.primary","accent"]"#).unwrap());
    let read = || -> Json {
        app.frames(6);
        assert_eq!(app.error(), None);
        assert!(app.host.run_command("read"));
        app.frames(3);
        let raw = app
            .host
            .shared("theme_check.report", Value::Nil)
            .signal()
            .with_untracked(|v| v.to_json());
        serde_json::from_str(&raw).unwrap()
    };
    let base = read();
    app.host
        .set_state("theme_dark", Value::from("ristretto"))
        .unwrap();
    let report = read();
    assert_eq!(report["current"], "theme-dark");
    assert_ne!(
        report["asked"]["zeron.window"],
        base["asked"]["zeron.window"]
    );
    let p = &report["resolved"];
    let check = |fg: &str, bg: &str, minimum: f64| {
        let ratio = contrast(&p[fg], &p[bg]);
        assert!(ratio >= minimum, "{fg} on {bg} = {ratio:.2}");
    };
    for bg in [
        "zeron.window",
        "zeron.menu.solid",
        "zeron.composer.solid",
        "popover.bg",
    ] {
        check("text.primary", bg, 9.);
        for fg in [
            "text.secondary",
            "text.tertiary",
            "accent",
            "zeron.tone.info.ink",
            "zeron.tone.warning.ink",
            "zeron.diff.added",
            "zeron.diff.removed",
            "zeron.git.modified",
            "zeron.status.done",
            "zeron.status.failed",
            "zeron.status.approval",
        ] {
            check(fg, bg, 4.5);
        }
    }
    for role in [
        "text",
        "comment",
        "keyword",
        "string",
        "number",
        "type",
        "function",
        "property",
        "variable",
        "punctuation",
        "tag",
        "attribute",
        "inserted",
        "deleted",
    ] {
        check(&format!("zeron.syntax.{role}"), "zeron.window", 4.5);
    }
    for i in 0..16 {
        check(&format!("terminal.ansi.{i}"), "terminal.background", 4.5);
    }
    for (fg, bg) in [
        ("terminal.foreground", "terminal.background"),
        ("terminal.cursor_text", "terminal.cursor"),
        ("accent.text", "accent"),
        ("zeron.primary.text", "zeron.primary.bg"),
        ("zeron.destructive.text", "zeron.destructive.bg"),
    ] {
        check(fg, bg, 4.5);
    }
    app.host
        .set_state("theme_dark", Value::from("zeron-dark"))
        .unwrap();
    assert_eq!(read()["asked"], base["asked"]);
}

#[test]
fn reviewed_values_and_undo_survive_a_round_trip_through_native_controls() {
    let (mut app, mut state, events) = fixture(1320.);
    let mirrored = || {
        events
            .borrow()
            .iter()
            .rev()
            .find(|e| e["op"] == "ade" && e["arg"]["action"] == "preferences")
            .expect("an observed preference snapshot")["arg"]["values"]
            .clone()
    };
    let original = mirrored();
    let mut proposal = original.clone();
    // Include inverted booleans, grouped selections, the automatic width
    // sentinel and picker defaults. The profile must see each change once.
    for key in [
        "sidebar_by_project",
        "sidebar_by_device",
        "sidebar_device_first",
        "sidebar_compact",
        "sidebar_show_branch",
        "sidebar_show_pr",
        "sidebar_show_harness",
        "sidebar_show_project_icon",
        "sidebar_show_location",
        "sidebar_show_archived",
        "sidebar_show_project_filter",
        "sidebar_show_empty_projects",
        "sidebar_keep_active",
        "files_tree",
        "diff_split",
        "diff_wrap",
        "markdown_code_fit",
        "escape_stops",
        "render_math",
    ] {
        proposal[key] = json!(!original[key].as_bool().unwrap());
    }
    for (key, value) in [
        ("send_with", "mod_enter"),
        ("sidebar_sort", "created"),
        ("theme_dark", "ristretto"),
        ("interface_font", "Avenir Next"),
        ("code_font", "Menlo"),
        ("math_font", "euler"),
    ] {
        proposal[key] = json!(value);
    }
    for (key, value) in [
        ("sidebar_width", 315),
        ("panel_width", 550),
        ("preview_width", 390),
        ("math_size", 135),
    ] {
        proposal[key] = json!(value);
    }
    for (revision, values) in [(1, &proposal), (2, &original)] {
        events.borrow_mut().clear();
        state["ade"]["settings"] = json!({"revision":revision, "apply":values});
        apply(&mut app, &state);
        assert_eq!(&mirrored(), values);
        assert!(
            !events
                .borrow()
                .iter()
                .any(|e| e["op"] == "send" || e["op"] == "command")
        );
    }
}

#[test]
fn active_jcode_reply_obeys_math_size_and_falls_back_to_code_when_disabled() {
    let (mut app, mut state, _) = fixture(1320.);
    state["j"]["rows"] = json!([
        {"id":"intro", "role":"user", "text":"Show a formula."},
        {"id":"math", "role":"assistant", "text":"```math\nx^2\n```"}
    ]);
    apply(&mut app, &state);
    app.frames(32);
    let formula = r#"role:img "x^2""#;
    let initial = app.bounds(formula);
    app.host.set_state("math_size", Value::from(150.0)).unwrap();
    app.frames(16);
    assert!(app.bounds(formula).height > initial.height);
    app.host
        .set_state("math_render", Value::Bool(false))
        .unwrap();
    app.frames(24);
    assert!(app.find(formula).is_none());
    assert!(app.tree().contains("x^2"), "{}", app.tree());
    assert_eq!(app.error(), None);
}
