use super::{
    skills::{apply, fixture},
    *,
};
use serde_json::Value as Json;

#[test]
fn the_jcode_composer_obeys_the_reviewed_enter_and_escape_bindings() {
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

    state["j"]["running"] = json!(false);
    state["j"]["status"] = json!("Idle");
    apply(&mut app, &state);
    app.host
        .set_state("settings_send_with", Value::from("mod_enter"))
        .unwrap();
    app.fill("#draft", "First line");
    app.keys("Enter");
    app.frames(12);
    assert!(app.text("#draft").contains('\n'));
    assert!(!events.borrow().iter().any(|e| e["op"] == "send"));
    app.keys("cmd+Enter");
    app.frames(12);
    assert_eq!(
        events.borrow().iter().filter(|e| e["op"] == "send").count(),
        1
    );
    assert_eq!(app.error(), None);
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
