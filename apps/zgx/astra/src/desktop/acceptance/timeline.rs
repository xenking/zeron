//! Native ZGX scenarios with deterministic producer journals. The real
//! bridge tests below record request counts separately from this renderer.
use super::*;
use crate::{harness::Row, trace::fixture};

fn row(id: &str, role: &str, text: &str) -> Row {
    let mut r = Row::default();
    r.id = id.into();
    r.role = role.into();
    r.text = text.into();
    r
}
fn fixture_window(root: &std::path::Path, workflow: bool) -> Window {
    let mut d = Desktop::new(Store::open(root.join("test")).unwrap()).unwrap();
    let t = &mut d.tabs[0];
    t.target = Some("review".into());
    let v = &mut t.harness.view;
    v.online = true;
    v.session_id = t.target.clone();
    v.status = "Idle".into();
    v.trace = fixture::s1();
    let mut answer = row(
        "report",
        "assistant",
        "The draft now belongs to its own pane. The first test failed, then passed after the fix.",
    );
    answer.trace = Some(
        json!({"turn":"t1","duration_ms":30000,"steps":9,"agents":1,"quality":"server","status":"succeeded","failures":1}),
    );
    let mut result = row("row:test", "tool", "Draft was not restored");
    result.detail = json!({"tool":{"id":"call:test","name":"test","is_error":true,"input":{"command":"justrust test desktop"}}});
    v.rows = vec![
        row(
            "row:t1",
            "user",
            "Review the desktop integration and check the draft fix.",
        ),
        result,
        answer,
    ]
    .into();
    if workflow {
        d.rig.install_workflow_fixture();
        d.rig_origin = Some(d.tab().token());
        d.bind_flow();
    }
    let w = Window::new(d);
    w.app.frames(12);
    assert_eq!(w.app.error(), None);
    w
}

fn frame(w: &mut Window) -> Value {
    w.settle(|_| true);
    w.app.frames(10);
    assert_eq!(w.app.error(), None);
    w.desk.borrow().trace_page()
}
#[track_caller]
fn click(w: &mut Window, target: &str) -> Value {
    if w.app.find(target).is_none() {
        panic!(
            "Missing {target} ({:?}), visible labels: {:?}",
            w.app.error(),
            w.app.texts()
        );
    }
    w.app.click(target);
    frame(w)
}
#[test]
fn t1_turn_action_to_retry_and_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let mut w = fixture_window(tmp.path(), false);
    w.capture("trace-closed");
    let col = w.app.bounds("#trace-anchor-t1");
    let p = click(&mut w, "#turn-trace-t1");
    assert_eq!(p["data"]["total"], 9, "{p}");
    assert_eq!(p["inline"], true, "column {col:?}");
    let p = click(&mut w, "#trace-row-test");
    assert_eq!(p["data"]["detail"]["exit"], 101);
    w.capture("trace-inline");
    let expanded = click(&mut w, "#trace-expand");
    assert_eq!(
        expanded["inline"],
        false,
        "{:?}",
        w.app.bounds("#trace-expand")
    );
    w.capture("trace-turn");
    assert_eq!(expanded["data"]["totals"]["cost_kind"], "estimate");
    let totals = expanded["data"]["totals"].clone();
    click(&mut w, "#trace-cost");
    assert!(w.app.find("#trace-usage").is_some(), "{:?}", w.app.texts());
    assert!(w.app.texts().iter().any(|text| text.contains("Atlas Mini")));
    assert!(w.app.texts().iter().any(|text| text.contains("Atlas Pro")));
    let width = w.app.bounds("#trace-cost").width;
    assert!(width > 110., "{width}");
    assert!((w.app.bounds("#trace-tools").width - width).abs() < 1.1);
    w.capture("trace-models");
    click(&mut w, "#trace-tokens");
    assert!(w.app.find("#trace-usage").is_none());
    let p = click(&mut w, "#trace-errors");
    assert_eq!(p["data"]["matches"], 1);
    let p = click(&mut w, "#trace-retry");
    assert_eq!(p["data"]["detail"]["exit"], 0);
    assert_eq!(p["data"]["filter"], "all");
    w.capture("trace-retry");
    let p = click(&mut w, "#trace-back");
    assert_eq!(p["data"]["filter"], "error");
    click(&mut w, "#trace-reset");
    let p = click(&mut w, "#trace-play");
    assert_eq!(p["data"]["replay"]["playing"], true);
    let paused = click(&mut w, "#trace-play");
    assert_eq!(paused["data"]["replay"]["playing"], false);
    let p = click(&mut w, "#trace-live");
    assert_eq!(p["data"]["replay"]["active"], false);
    assert_eq!(p["data"]["totals"], totals);
    click(&mut w, "#trace-close");
    assert!(w.app.find("#trace-page").is_none());
    assert!(w.app.find("#trace-resume").is_none());
}
#[test]
fn s1_session_expands_the_exact_turn_then_restores_from_a_fresh_journal() {
    let tmp = tempfile::tempdir().unwrap();
    {
        let mut w = fixture_window(tmp.path(), false);
        let p = click(&mut w, "#trace-open");
        assert_eq!(p["data"]["totals"]["turns"], 3);
        w.capture("trace-session");
        click(&mut w, "#trace-tree-t1");
        let p = click(&mut w, "#trace-row-read");
        assert_eq!(p["data"]["selected"], "read");
        w.capture("trace-session-detail");
        let bar = w.app.bounds("#trace-bar-read");
        assert!(bar.width > 200., "{bar:?}");
        click(&mut w, "#trace-more");
    }
    let mut w = fixture_window(tmp.path(), false);
    let p = frame(&mut w);
    assert_eq!(p["data"]["axis"]["zoom"], 2.);
    assert_eq!(p["data"]["selected"], "read");
    w.capture("trace-restored");
}
#[test]
fn w1_workflow_shows_the_failed_packet_and_the_replacement() {
    let tmp = tempfile::tempdir().unwrap();
    let mut w = fixture_window(tmp.path(), true);
    let p = click(&mut w, "#trace-row-packet:q-c");
    assert_eq!(p["data"]["detail"]["status"], "failed");
    assert_eq!(p["links"]["session"], true);
    w.capture("trace-workflow");
    let p = click(&mut w, "#trace-retry");
    assert_eq!(p["data"]["selected"], "packet:q-e");
    w.capture("trace-workflow-retry");
    let p = click(&mut w, "#trace-back");
    assert_eq!(p["data"]["selected"], "packet:q-c");
}

mod history;
mod live;

#[test]
fn trace_search_narrow_layout_and_model_scope() {
    let tmp = tempfile::tempdir().unwrap();
    let mut w = fixture_window(tmp.path(), false);
    click(&mut w, "#turn-trace-t1");
    click(&mut w, "#trace-expand");
    let p = click(&mut w, "#trace-row-plan");
    assert_eq!(p["data"]["detail"]["usage"]["model"], "Atlas Mini");
    assert!(w.app.texts().iter().any(|v| v.contains("Atlas Mini")));
    assert!(!w.app.texts().iter().any(|v| v.contains("Atlas Pro")));
    w.capture("trace-cost-step");
    let p = click(&mut w, "#trace-scope-actor");
    assert!(p["data"]["actor"].is_string());
    click(&mut w, "#trace-reset");
    w.app.fill("#trace-search", "read");
    w.settle(|d| d.trace_page()["data"]["query"] == "read");
    let p = frame(&mut w);
    assert_eq!(p["data"]["matches"], 2);
    assert_eq!(p["data"]["total"], 3, "{p}");
    w.capture("trace-filtered");
    w.app.keys("Enter");
    frame(&mut w);
    w.app.keys("Escape");
    let p = frame(&mut w);
    assert_ne!(p["data"]["query"], "read");
    assert!(w.app.find("#trace-page").is_some());
    assert!(w.app.host.run_command("theme"));
    click(&mut w, "#trace-row-report");
    click(&mut w, "#trace-cost");
    w.capture("trace-models-light");
    let viewport = w.app.ui.runtime.signal((1320., 846.));
    w.app.host.window_size(viewport.clone());
    viewport.set((760., 846.));
    w.app.ui.scene.borrow_mut().resize(760., 846.);
    w.app.frames(26);
    frame(&mut w);
    let summary = w.app.bounds("#trace-cost");
    let scores = w.app.bounds("#trace-errors");
    assert!(scores.y > summary.y, "compact metrics should wrap");
    let details = w.app.bounds("#trace-detail");
    assert!(details.y > w.app.bounds("#trace-row-report").y);
    assert!(summary.width > 80.);
    crate::ui_tests::capture(&mut w.app, "trace-narrow", 760, 846);
    click(&mut w, "#trace-cost");
    w.app.scroll("#trace-page-scroll", -450.);
    w.app.frames(18);
    crate::ui_tests::capture(&mut w.app, "trace-narrow-detail", 760, 846);
    w.app.keys("Escape");
    frame(&mut w);
    assert!(w.app.find("#trace-page").is_none());
}

#[test]
fn native_usage_keeps_partial_totals_and_mixed_currency_receipts_distinct() {
    let tmp = tempfile::tempdir().unwrap();
    let mut w = fixture_window(tmp.path(), false);
    click(&mut w, "#turn-trace-t1");
    click(&mut w, "#trace-expand");
    let mut page = click(&mut w, "#trace-cost");
    let totals = &mut page["data"]["totals"];
    // Independently observed counters cannot be added when their coverage differs.
    totals["input"] = json!(200);
    totals["output"] = json!(200);
    totals["tokens"] = json!(130);
    totals["tokens_excluding_cache"] = json!(115);
    totals["cached_input"] = json!(15);
    totals["tokens_partial"] = json!(true);
    totals["cache_partial"] = json!(true);
    totals["usage_partial"] = json!(true);
    totals["amounts"] = json!([
        {"currency":"USD","cost":9007199.254740993,"cost_nanos":"9007199254740993","partial":true},
        {"currency":"EUR","cost":0.000000001,"cost_nanos":"1"}
    ]);
    w.app
        .host
        .shared("astra.trace", Lua::Nil)
        .set(Lua::from_json(&page.to_string()).unwrap());
    w.app.frames(20);
    assert_eq!(w.app.error(), None);
    let text = w.app.texts().join("\n");
    for receipt in [
        "≥115",
        "≥15",
        "2 currencies",
        "≥$9007199.254740993",
        "€0.000000001",
    ] {
        assert!(text.contains(receipt), "{receipt} missing in {text}");
    }
    assert!(!text.contains("≥400"));

    // A compact lower bound cannot exceed the known value.
    let totals = &mut page["data"]["totals"];
    totals["amounts"] = json!([
        {"currency":"USD","cost":0.1239,"cost_nanos":"123900000","partial":true}
    ]);
    totals["tokens_excluding_cache"] = Value::Null;
    totals["tokens"] = json!(1_000_099);
    totals["cached_input"] = json!(999_999);
    w.app
        .host
        .shared("astra.trace", Lua::Nil)
        .set(Lua::from_json(&page.to_string()).unwrap());
    w.app.frames(20);
    assert_eq!(w.app.error(), None);
    let labels = w.app.texts();
    for expected in ["≥1M", "≥999.9K", "≥$0.123"] {
        assert!(
            labels.iter().any(|text| text == expected),
            "{expected} missing in {labels:?}"
        );
    }
}
