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
fn assert_chat_heading(w: &mut Window, mode: &str) {
    let title = w.app.bounds("#trace-title");
    let context = w.app.bounds("#trace-context");
    let close = w.app.bounds("#trace-close");
    assert!(w.app.text("#trace-title").contains(mode));
    assert!(
        w.app
            .text("#trace-context")
            .contains("Session  ·  This Mac")
    );
    assert!(context.x >= title.x + title.width && context.width > 60.);
    assert!(context.x + context.width <= close.x + 1.);
    assert!((context.y - title.y).abs() < 4., "{context:?} / {title:?}");
    assert!(w.app.bounds("#trace-page-scroll").y >= context.y + context.height);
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
    let detail = w.app.bounds("#trace-detail");
    let step = w.app.bounds("#trace-row-test");
    let input = w.app.bounds("#trace-cell-input");
    let output = w.app.bounds("#trace-cell-output");
    let actions = w.app.bounds("#trace-actions");
    assert!(detail.y >= step.y + step.height - 1. && detail.width > step.width * 2.);
    assert!((input.y - output.y).abs() <= 1. && output.x >= input.x + input.width);
    assert!(
        actions.x >= output.x + output.width && actions.height <= 50.,
        "{actions:?}"
    );
    assert!(w.app.find("#trace-detail-close").is_none());
    w.capture("trace-inline");
    let expanded = click(&mut w, "#trace-expand");
    assert_eq!(
        expanded["inline"],
        false,
        "{:?}",
        w.app.bounds("#trace-expand")
    );
    assert_chat_heading(&mut w, "Turn timeline");
    w.capture("trace-turn");
    assert_eq!(expanded["data"]["totals"]["cost_kind"], "estimate");
    let totals = expanded["data"]["totals"].clone();
    click(&mut w, "#trace-cost");
    assert!(w.app.find("#trace-usage").is_some(), "{:?}", w.app.texts());
    assert!(w.app.texts().iter().any(|text| text.contains("Atlas Mini")));
    assert!(w.app.texts().iter().any(|text| text.contains("Atlas Pro")));
    let width = w.app.bounds("#trace-cost").width;
    // All nine measures must fit together without clipping the cost.
    assert!(width > 100., "{width}");
    assert_eq!(
        w.app.bounds("#trace-active").y,
        w.app.bounds("#trace-errors").y
    );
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
    assert_eq!(p["data"]["status_filter"], "failed");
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
        assert_chat_heading(&mut w, "Session timeline");
        w.capture("trace-session");
        click(&mut w, "#trace-tree-t1");
        let p = click(&mut w, "#trace-row-read");
        assert_eq!(p["data"]["selected"], "read");
        w.capture("trace-session-detail");
        click(&mut w, "#trace-row-test");
        let retry = w.app.bounds("#trace-retry");
        let message = w.app.bounds("#trace-message-jump");
        let result = w.app.bounds("#trace-result-jump");
        let turn = w.app.bounds("#trace-turn-jump");
        let output = w.app.bounds("#trace-cell-output");
        assert!(retry.x >= output.x + output.width && message.x >= retry.x + retry.width);
        assert_eq!((retry.x, message.x), (result.x, turn.x));
        assert_eq!((retry.y, result.y), (message.y, turn.y));
        assert!(result.y >= retry.y + retry.height);
        w.capture("trace-retry-grid");
        click(&mut w, "#trace-row-read");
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
    assert_chat_heading(&mut w, "Turn timeline");
    let details = w.app.bounds("#trace-detail");
    crate::ui_tests::capture(&mut w.app, "trace-narrow", 760, 846);
    let report = w.app.bounds("#trace-row-report");
    let list = w.app.bounds("#trace-rows-scroll");
    assert!(
        details.y > report.y && report.y + report.height <= list.y + list.height + 1.,
        "{details:?} / {report:?} / {list:?}"
    );
    assert!(summary.width > 80.);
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

fn long_timeline(root: &std::path::Path) -> Window {
    timeline_with_clocks(root, false)
}

fn timeline_with_clocks(root: &std::path::Path, mixed: bool) -> Window {
    use crate::trace::{Coverage, Journal, Kind, Quality, Span, Status};
    let mut w = fixture_window(root, false);
    let mut journal = Journal::new("test/host/session".into(), 1, Coverage::Complete);
    for i in 0..180_i64 {
        journal.upsert(Span {
            id: format!("op-{i}"),
            kind: Kind::Tool,
            title: format!("Read source {i}"),
            detail: crate::trace::Detail {
                output: (i == 85).then(|| "Sample result\n".repeat(30)),
                ..Default::default()
            },
            start_ms: Some(i * 60_000),
            end_ms: Some((i + 1) * 60_000),
            status: Status::Succeeded,
            clock: if mixed && i == 179 { "remote" } else { "test" }.into(),
            quality: Quality::Server,
            ..Default::default()
        });
    }
    w.desk.borrow_mut().tabs[0].harness.view.trace = journal;
    click(&mut w, "#trace-open");
    frame(&mut w);
    w
}

#[test]
fn timeline_scroll_keeps_pixel_position_across_delayed_window_updates() {
    let tmp = tempfile::tempdir().unwrap();
    let mut w = long_timeline(tmp.path());
    let y = |w: &mut Window| w.app.bounds("#trace-row-op-6").y;
    let start = y(&mut w);
    w.app.scroll("#trace-row-op-6", 37.);
    w.app.frames(8);
    let delayed = w.desk.borrow_mut().trace_update(true).unwrap();
    let first = y(&mut w);
    w.app.scroll("#trace-row-op-6", 43.);
    w.app.frames(8);
    let latest = y(&mut w);
    assert!(first < start - 31. && latest < first - 31.);
    w.app.host.shared("astra.trace", Lua::Nil).set(delayed);
    w.app.frames(8);
    assert!(
        (y(&mut w) - latest).abs() < 1.,
        "late response rewound the list"
    );
    let page = frame(&mut w);
    assert_eq!(page["data"]["offset"], 2);
    assert!((y(&mut w) - latest).abs() < 1.);
}

#[test]
fn paused_seek_accounts_for_the_inline_result_then_allows_manual_scrolling() {
    for mixed in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let mut w = timeline_with_clocks(tmp.path(), mixed);
        let seek = |w: &mut Window, ms: u64| {
            w.desk
                .borrow_mut()
                .trace_action(&json!({"action":"seek","value":ms}))
                .unwrap();
            let cut = frame(w);
            assert_eq!(cut["data"]["replay"]["playing"], false);
        };
        seek(&mut w, if mixed { 90 } else { 5_220_000 });
        click(&mut w, "#trace-row-op-85");
        click(&mut w, "#trace-output");
        let chart = w.app.bounds("#trace-rows-scroll");
        assert!(w.app.bounds("#trace-detail").height > chart.height / 2.);
        if mixed {
            let step = click(&mut w, "#trace-play");
            assert_eq!(step["data"]["playhead_row"], "op-90");
            assert_eq!(step["data"]["replay"]["playing"], false);
        } else {
            seek(&mut w, 5_430_000);
        }
        let bar = w.app.bounds("#trace-bar-op-90");
        assert!(
            (bar.y + bar.height / 2. - chart.y - chart.height / 2.).abs() < 17.,
            "{bar:?} vs {chart:?}"
        );
        w.app.scroll("#trace-row-op-90", -62.);
        frame(&mut w);
        let shifted = w.app.bounds("#trace-bar-op-90").y;
        assert!((shifted - bar.y - 62.).abs() < 2., "{shifted} vs {bar:?}");
        // Changing the row budget must keep the cut visible even with an
        // expanded result between the first logical row and the playhead.
        let viewport = w.app.ui.runtime.signal((1320., 846.));
        w.app.host.window_size(viewport.clone());
        viewport.set((1320., 735.));
        w.app.ui.scene.borrow_mut().resize(1320., 735.);
        w.app.frames(26);
        frame(&mut w);
        let chart = w.app.bounds("#trace-rows-scroll");
        let bar = w.app.bounds("#trace-bar-op-90");
        assert!(
            (bar.y + bar.height / 2. - chart.y - chart.height / 2.).abs() < 17.,
            "paused resize: {bar:?} vs {chart:?}"
        );
        if !mixed {
            // Fit can be invoked even at 1x. A real gesture, not a change
            // in zoom or replay time, distinguishes it from manual scrolling.
            for action in ["#trace-fit", "#trace-more", "#trace-fit", "#trace-play"] {
                w.app.scroll("#trace-row-op-90", -62.);
                frame(&mut w);
                assert!(w.app.bounds("#trace-bar-op-90").y > bar.y + 60.);
                let step = click(&mut w, action);
                assert_eq!(step["data"]["playhead_row"], "op-90");
                let y = w.app.bounds("#trace-bar-op-90").y;
                assert!((y - bar.y).abs() < 2., "{action} moved the cut to {y}");
            }
        }
    }
}

#[test]
fn replay_next_at_the_last_row_cannot_page_backwards() {
    let tmp = tempfile::tempdir().unwrap();
    let mut w = long_timeline(tmp.path());
    w.desk
        .borrow_mut()
        .trace_action(&json!({"action":"seek","value":12_000_000}))
        .unwrap();
    let step = frame(&mut w);
    assert_eq!(step["data"]["playhead_row"], "op-179");
    let before = w.app.bounds("#trace-bar-op-179").y;
    for _ in 0..2 {
        click(&mut w, "#trace-page-down");
        let after = w.app.bounds("#trace-bar-op-179").y;
        assert!(
            (before - after).abs() < 1.,
            "last row moved from {before} to {after}"
        );
    }
}

#[test]
fn timeline_transport_keeps_playhead_centered_and_details_can_close() {
    let tmp = tempfile::tempdir().unwrap();
    let mut w = long_timeline(tmp.path());
    let actions = w.app.bounds("#trace-row-op-0");
    let plot = w.app.bounds("#trace-bar-op-0");
    assert!(
        actions.width > 250. && plot.width > actions.width,
        "{actions:?} / {plot:?}"
    );
    assert!(actions.x + actions.width <= plot.x);
    let top = actions.y;
    let header = w.app.bounds("#trace-transport").y;
    w.app.scroll("#trace-row-op-2", 9.);
    w.app.frames(12);
    let delta = top - w.app.bounds("#trace-row-op-0").y;
    assert!(delta > 0. && delta < 31., "sub-row scroll moved {delta}px");
    assert_eq!(header, w.app.bounds("#trace-transport").y);
    w.app.hover("#trace-row-op-2");
    w.app.frames(16);
    assert!(w.app.find("#trace-hover").is_some(), "{}", w.app.tree());
    assert_eq!(w.app.text("#trace-hover-name"), "Read source 2");
    let tip = w.app.bounds("#trace-hover");
    w.app.scroll("#trace-row-op-2", 31.);
    frame(&mut w);
    w.app.frames(12);
    assert!(w.app.find("#trace-hover").is_some(), "{}", w.app.tree());
    assert_eq!(w.app.text("#trace-hover-name"), "Read source 3");
    let after = w.app.bounds("#trace-hover");
    assert!((tip.y - after.y).abs() < 1., "{tip:?} / {after:?}");
    w.capture("trace-hover-scroll");
    click(&mut w, "#trace-row-op-2");
    assert_eq!(
        click(&mut w, "#trace-row-op-2")["data"]["detail"],
        Value::Null
    );
    for expected in [4, 10, 25] {
        assert_eq!(
            click(&mut w, "#trace-speed")["data"]["replay"]["speed"],
            expected
        );
    }
    w.desk
        .borrow_mut()
        .trace_action(&json!({"action":"seek","value":5_430_000}))
        .unwrap();
    frame(&mut w);
    let mut zoom = Value::Null;
    for _ in 0..4 {
        zoom = click(&mut w, "#trace-more");
    }
    assert_eq!(zoom["data"]["playhead_row"], "op-90");
    let chart = w.app.bounds("#trace-rows-scroll");
    let bar = w.app.bounds("#trace-bar-op-90");
    let head = w.app.bounds("#trace-playhead-op-90");
    assert!(
        (bar.y + bar.height / 2. - chart.y - chart.height / 2.).abs() < 17.,
        "{bar:?} vs {chart:?}"
    );
    assert!(
        (head.x + head.width / 2. - bar.x - bar.width / 2.).abs() < 2.,
        "{head:?} vs {bar:?}"
    );
    assert!(
        !w.app
            .texts()
            .iter()
            .any(|s| matches!(s.as_str(), "Replay" | "Live" | "Server time"))
    );
    w.capture("trace-replay-centered");
    assert_eq!(
        click(&mut w, "#trace-fit")["data"]["replay"]["position_ms"],
        5_430_000
    );
    assert_eq!(
        click(&mut w, "#trace-live")["data"]["replay"]["active"],
        false
    );
    // A wide pane presents type chips and one independent status picker.
    assert!(w.app.find(r#"role:button "Filter events""#).is_none());
    click(&mut w, r#"role:button "Filter status""#);
    w.app.frames(16);
    w.capture("trace-filter-options");
    assert_eq!(
        click(&mut w, "#select-option-2")["data"]["status_filter"],
        "failed"
    );
    assert!(w.app.find("#trace-clear").is_some());
    click(&mut w, "#trace-reset");
    click(&mut w, "#trace-close");
    assert!(w.app.find("#trace-page").is_none());
}

#[test]
fn slowest_and_filters_replace_a_deep_scrolled_window_with_visible_results() {
    let tmp = tempfile::tempdir().unwrap();
    let mut w = long_timeline(tmp.path());
    for _ in 0..3 {
        click(&mut w, "#trace-page-down");
    }
    let p = click(&mut w, "#trace-slowest");
    assert_eq!(p["data"]["offset"], 0);
    assert_eq!(p["data"]["ranked"], true);
    let first = p["data"]["rows"][0]["id"].as_str().unwrap();
    let r = w.app.bounds(&format!("#trace-row-{first}"));
    let list = w.app.bounds("#trace-rows-scroll");
    assert!((r.y - list.y).abs() < 2., "{r:?} {list:?}");
    w.capture("trace-ranked");
    let p = click(&mut w, "#trace-filter-tool");
    assert_eq!(p["data"]["filter"], "tool");
    let filter = w.app.bounds("#trace-filter-tool");
    let search = w.app.bounds("#trace-search");
    assert!((filter.y - search.y).abs() < 8.);
    assert!(search.x > filter.x + filter.width);
    w.app.fill("#trace-search", "no such operation");
    w.settle(|d| d.trace_page()["data"]["total"] == 0);
    frame(&mut w);
    assert!(w.app.find("#trace-clear").is_some());
    click(&mut w, "#trace-clear");
    assert!(w.app.find("#trace-row-op-0").is_some());
}
