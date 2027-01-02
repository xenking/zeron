use super::*;
use serde_json::{Value, json};
use std::hint::black_box;

fn command(state: &mut TraceState, j: &Journal, value: Value) -> Value {
    assert!(state.action(j, &value), "Rejected {value}");
    state.project(j)
}

fn t1() -> (TraceState, Journal) {
    let j = fixture::t1();
    let mut state = TraceState::default();
    command(&mut state, &j, json!({"action":"turn","id":"t1"}));
    (state, j)
}

#[test]
fn t1_counts_parallel_time_once_and_keeps_retry_evidence() {
    let (mut state, j) = t1();
    let ui = state.project(&j);
    assert_eq!(ui["total"], 9);
    let totals = &ui["totals"];
    assert_eq!(totals["duration_ms"], 30_000);
    assert_eq!(totals["active_ms"], 30_000);
    assert_eq!(totals["tool_ms"], 25_000);
    assert_eq!(totals["failures"], 1);
    assert_eq!(totals["agents"], 1);
    assert_eq!(totals["input"], 31_000);
    assert_eq!(totals["output"], 1_900);
    assert_eq!(totals["cached_input"], 68_000);
    assert_eq!(totals["tokens"], 100_900);
    assert_eq!(totals["cost"], 0.186);
    assert_eq!(totals["cost_kind"], "estimate");
    assert_eq!(totals["by_model"][0]["model"], "Atlas Mini");
    assert_eq!(totals["by_model"][0]["calls"], 1);
    assert_eq!(totals["by_model"][1]["model"], "Atlas Pro");
    assert_eq!(totals["by_model"][1]["cost"], 0.1644);
    assert_eq!(j.span("t1").unwrap().status, Status::Succeeded);
    assert_eq!(ui["errors"], json!(["test"]));
    let axis = &ui["axis"];
    let search = command(&mut state, &j, json!({"action":"search","value":"read"}));
    assert_eq!(search["matches"], 2);
    assert_eq!(search["total"], 3);
    assert_eq!(search["rows"][1]["id"], "reviewer");
    assert_eq!(search["rows"][1]["matched"], false);
    assert_eq!(search["axis"], *axis);
    assert_eq!(
        command(&mut state, &j, json!({"action":"next"}))["selected"],
        "nested"
    );
    command(&mut state, &j, json!({"action":"reset"}));
    let errors = command(&mut state, &j, json!({"action":"filter","value":"error"}));
    assert_eq!(errors["filter"], "all");
    assert_eq!(errors["status_filter"], "failed");
    assert_eq!(errors["detail"]["exit"], 101);
    assert_eq!(errors["detail"]["retry"], "retry");
    let retry = command(&mut state, &j, json!({"action":"reveal","id":"retry"}));
    assert_eq!(retry["detail"]["exit"], 0);
    assert_eq!(retry["filter"], "all");
    assert_eq!(retry["totals"]["failures"], 1);
    let back = command(&mut state, &j, json!({"action":"back"}));
    assert_eq!(back["filter"], "all");
    assert_eq!(back["status_filter"], "failed");
    assert_eq!(back["selected"], "test");
    command(&mut state, &j, json!({"action":"reset"}));
    command(&mut state, &j, json!({"action":"select","id":"edit"}));
    let target = state.selected(&j).unwrap();
    assert!(target.turn_diff);
    assert_eq!(target.call_id.as_deref(), Some("call:edit"));
    assert_eq!(target.row_id.as_deref(), Some("row:edit"));
}

#[test]
fn t1_replay_masks_future_status_details_and_usage_and_freezes_the_source() {
    let (mut state, mut j) = t1();
    let generation = j.revision();
    command(&mut state, &j, json!({"action":"select","id":"test"}));
    let ui = command(&mut state, &j, json!({"action":"seek","value":10_000}));
    assert_eq!(ui["detail"]["status"], "running");
    assert_eq!(ui["rows"][2]["status"], "running");
    assert!(ui["detail"]["exit"].is_null() && ui["detail"]["output"].is_null());
    assert!(ui["detail"]["retry"].is_null());
    assert_eq!(ui["totals"]["failures"], 0);
    assert_eq!(ui["totals"]["duration_ms"], 10_000);
    assert_eq!(ui["totals"]["tokens"], 21_040);
    assert_eq!(ui["totals"]["cost"], 0.0216);
    assert_eq!(ui["totals"]["by_model"].as_array().unwrap().len(), 1);
    assert!(!ui.to_string().contains("Atlas Pro"));
    assert_eq!(ui["errors"], json!([]));
    assert!(!ui.to_string().contains("Draft was not restored"));
    assert!(state.selected(&j).is_none());
    assert_eq!(ui["axis"]["playhead_x"], 1.0 / 3.0);
    for action in [
        json!({"action":"speed","value":10}),
        json!({"action":"play"}),
        json!({"action":"pause"}),
        json!({"action":"restart"}),
    ] {
        command(&mut state, &j, action);
    }
    assert!(state.playing());
    let stopped = command(&mut state, &j, json!({"action":"stop"}));
    assert!(!state.playing());
    assert_eq!(stopped["replay"]["active"], true);
    assert_eq!(stopped["replay"]["position_ms"], 0);
    assert_eq!(j.revision(), generation);
    j.upsert(Span {
        id: "later".into(),
        turn: Some("t1".into()),
        title: "Later".into(),
        ..Default::default()
    });
    let end = command(&mut state, &j, json!({"action":"seek","value":30_000}));
    assert_eq!(end["total"], 9);
    assert_eq!(end["detail"]["exit"], 101);
    assert_eq!(
        command(&mut state, &j, json!({"action":"live"}))["total"],
        10
    );
}

#[test]
fn s1_session_gap_background_and_reopen() {
    let j = fixture::s1();
    let mut state = TraceState::default();
    let ui = state.project(&j);
    assert_eq!(ui["totals"]["turns"], 3);
    assert_eq!(ui["totals"]["duration_ms"], 200_000);
    assert_eq!(ui["totals"]["active_ms"], 65_000);
    assert_eq!(ui["totals"]["waiting_ms"], 11_000);
    assert_eq!(ui["total"], 5);
    assert_eq!(ui["rows"][1]["kind"], "gap");
    assert_eq!(ui["rows"][4]["kind"], "background");
    assert_eq!(ui["rows"][4]["turn"], "t3");
    let replay = command(&mut state, &j, json!({"action":"seek","value":40_000}));
    assert_eq!(replay["replay"]["skip_ms"], 150_000);
    let jumped = command(&mut state, &j, json!({"action":"skip"}));
    assert_eq!(jumped["replay"]["position_ms"], 150_000);
    command(&mut state, &j, json!({"action":"live"}));
    command(&mut state, &j, json!({"action":"toggle","id":"t1"}));
    command(&mut state, &j, json!({"action":"select","id":"reviewer"}));
    command(&mut state, &j, json!({"action":"zoom","value":8}));
    let bookmark = state.bookmark();
    assert!(!bookmark.to_string().contains("Review the desktop"));
    let mut restored = TraceState::default();
    restored.restore(&bookmark);
    let reloaded = restored.project(&fixture::s1());
    assert_eq!(reloaded["selected"], "reviewer");
    assert_eq!(reloaded["axis"]["zoom"], 8.0);
    let in_turn = command(&mut restored, &j, json!({"action":"turn","id":"t2"}));
    assert_eq!(in_turn["total"], 1);
    let session = command(&mut restored, &j, json!({"action":"session"}));
    assert_eq!(session["selected"], "t2");
    assert_eq!(session["detail"]["status"], "interrupted");
    let background = command(&mut restored, &j, json!({"action":"turn","id":"t3"}));
    assert_eq!(background["totals"]["duration_ms"], 6000);
    assert_eq!(background["totals"]["active_ms"], 5000);
}

#[test]
fn r1_deduplicates_patches_rejects_identity_collisions_and_keeps_unknown_points() {
    let mut j = Journal::new("host-1".into(), 1, Coverage::Complete);
    let done = Span {
        id: "tool".into(),
        kind: Kind::Tool,
        title: "Run".into(),
        call_id: Some("call".into()),
        end_ms: Some(200),
        quality: Quality::Server,
        status: Status::Failed,
        revision: Some(2),
        detail: Detail {
            error: Some("Error".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(j.upsert(done.clone()));
    assert!(!j.upsert(done.clone()));
    assert!(!j.upsert(Span {
        revision: Some(1),
        ..done.clone()
    }));
    assert!(!j.upsert(Span {
        call_id: Some("other".into()),
        ..done.clone()
    }));
    let mut state = TraceState::default();
    let ui = command(&mut state, &j, json!({"action":"select","id":"tool"}));
    assert!(ui["detail"]["duration_ms"].is_null());
    assert_eq!(ui["detail"]["marker"], true);
    assert!(j.upsert(Span {
        start_ms: Some(100),
        end_ms: None,
        status: Status::Running,
        ..done.clone()
    }));
    let selected = state.project(&j);
    assert_eq!(selected["detail"]["status"], "failed");
    assert_eq!(selected["detail"]["duration_ms"], 100);
    assert_eq!(selected["detail"]["error"], "Error");
    assert_eq!(j.len(), 1);
    command(&mut state, &j, json!({"action":"seek","value":50}));
    for (scope, generation) in [("host-1", 2), ("host-2", 1)] {
        let mut other = Journal::new(scope.into(), generation, Coverage::Partial);
        other.upsert(Span {
            id: "tool".into(),
            title: "Other".into(),
            ..Default::default()
        });
        let detached = state.project(&other);
        assert_eq!(detached["rows"][0]["title"], "Other");
        assert!(detached["selected"].is_null());
        assert!(!detached.to_string().contains("Error"));
        assert!(state.selected(&other).is_none());
        let mut restored = TraceState::default();
        let bookmark = state.bookmark();
        assert!(!bookmark.to_string().contains("host-1"));
        restored.restore(&bookmark);
        let page = restored.project(&other);
        if scope == "host-2" {
            assert!(page["selected"].is_null());
            assert!(restored.selected(&other).is_none());
        } else {
            assert_eq!(page["selected"], "tool");
            assert_eq!(page["replay"]["active"], false);
        }
    }
}

#[test]
fn observed_answers_do_not_hide_a_server_timed_session_or_merge_unrelated_clocks() {
    let mut j = Journal::new("host".into(), 1, Coverage::Partial);
    let state = TraceState::default();
    for (id, start) in [("a", 2000), ("b", 3200)] {
        j.upsert(Span {
            id: id.into(),
            kind: Kind::Turn,
            host: Some("host".into()),
            clock: "recorded".into(),
            quality: Quality::Server,
            status: Status::Succeeded,
            start_ms: Some(start),
            end_ms: Some(start + 800),
            ..Default::default()
        });
    }
    j.upsert(Span {
        id: "wait".into(),
        kind: Kind::Wait,
        host: Some("host".into()),
        clock: "client".into(),
        quality: Quality::Observed,
        status: Status::Succeeded,
        turn: Some("a".into()),
        parent: Some("a".into()),
        start_ms: Some(50_100),
        end_ms: Some(50_400),
        ..Default::default()
    });
    let ui = state.project(&j);
    assert_eq!(ui["axis"]["unsynced"], true);
    assert_eq!(ui["axis"]["local_observation"], true);
    assert_eq!(ui["totals"]["duration_ms"], 2000);
    assert_eq!(ui["totals"]["observed_elapsed_ms"], 2000);
    assert!(ui["totals"]["active_ms"].is_null());
    assert_eq!(ui["replay"]["stepwise"], true);
    j.upsert(Span {
        id: "other".into(),
        kind: Kind::Turn,
        host: Some("host".into()),
        clock: "client".into(),
        quality: Quality::Observed,
        status: Status::Succeeded,
        start_ms: Some(51_000),
        end_ms: Some(51_200),
        ..Default::default()
    });
    assert!(state.project(&j)["totals"]["duration_ms"].is_null());
}

#[test]
fn r1_cycles_mixed_clocks_and_secret_previews_remain_bounded() {
    let mut j = Journal::new("host".into(), 1, Coverage::Complete);
    let mut state = TraceState::default();
    for (id, parent, start) in [("A", "B", -30_000), ("B", "A", 1_000_000)] {
        j.upsert(Span {
            id: id.into(),
            parent: Some(parent.into()),
            host: Some(id.into()),
            kind: Kind::Agent,
            actor: Some(id.into()),
            title: "Bearer synthetic-hidden-value".into(),
            start_ms: Some(start),
            end_ms: Some(start + 10),
            quality: Quality::Server,
            detail: Detail {
                input: Some("password=forbidden".into()),
                command: Some("curl --token hidden-command".into()),
                output: Some("x".repeat(64 * 1024)),
                ..Default::default()
            },
            ..Default::default()
        });
    }
    let ui = command(&mut state, &j, json!({"action":"select","id":"A"}));
    assert_eq!(ui["total"], 2);
    assert_eq!(ui["axis"]["unsynced"], true);
    assert_eq!(ui["replay"]["stepwise"], true);
    assert!(ui["totals"]["duration_ms"].is_null());
    assert_eq!(ui["totals"]["observed_active_ms"], 10);
    assert_eq!(ui["totals"]["observed_elapsed_ms"], 10);
    assert_eq!(ui["detail"]["truncated"], true);
    assert!(!ui.to_string().contains("forbidden"));
    assert!(!ui.to_string().contains("hidden-value"));
    let search = command(
        &mut state,
        &j,
        json!({"action":"search","value":"hidden-command"}),
    );
    assert_eq!(search["matches"], 0);
    assert!(!state.bookmark().to_string().contains("hidden-command"));
    command(&mut state, &j, json!({"action":"reset"}));
    let partial = command(&mut state, &j, json!({"action":"play"}));
    assert_eq!(partial["replay"]["position_ms"], 1);
    assert!(!state.playing());
}

#[test]
fn usage_picks_turn_or_model_never_both_and_never_sums_tool_estimates() {
    let (mut state, mut j) = t1();
    for id in ["t1", "plan", "read"] {
        let mut span = j.span(id).unwrap().clone();
        span.usage = Some(Usage {
            input_tokens: Some(45),
            prompt_tokens: Some(60),
            output_tokens: Some(12),
            cached_input: Some(15),
            cost_nanos: Some(15_000_000),
            currency: Some("USD".into()),
            ..Default::default()
        });
        span.detail.result_tokens = Some(200);
        j.upsert(span);
    }
    let ui = state.project(&j);
    assert_eq!(ui["totals"]["tokens"], 72);
    assert_eq!(ui["totals"]["cached_input"], 15);
    assert_eq!(ui["totals"]["cost"], 0.015);
    let before = command(&mut state, &j, json!({"action":"seek","value":2_000}));
    assert!(before["totals"]["tokens"].is_null());
    assert!(before["totals"]["cost"].is_null());
}

#[test]
fn projection_load_500_and_10000() {
    for n in [500, 10_000] {
        let mut j = Journal::new("bench".into(), 1, Coverage::Complete);
        let start = Instant::now();
        let one_turn = n == 500;
        let total = if one_turn { n + 1 } else { n };
        let stride = if one_turn { total } else { 100 };
        for i in 0..total {
            let header = i % stride == 0;
            let turn = format!("turn-{}", i / stride);
            j.upsert(Span {
                id: if header {
                    turn.clone()
                } else {
                    format!("event-{i}")
                },
                kind: if header { Kind::Turn } else { Kind::Tool },
                title: if header {
                    format!("Request {i}")
                } else {
                    format!("tool {i}")
                },
                actor: Some(format!("agent {}", i % 50)),
                parent: (!header).then(|| turn.clone()),
                turn: Some(turn),
                status: Status::Succeeded,
                start_ms: Some(i * 2),
                end_ms: Some(if header {
                    (i + stride) * 2 + 1
                } else {
                    i * 2 + 3
                }),
                quality: Quality::Server,
                ..Default::default()
            });
        }
        assert_eq!(j.len(), total as usize);
        let elapsed = |start: Instant| start.elapsed().as_micros();
        let ingest = elapsed(start);
        let mut state = TraceState::default();
        let start = Instant::now();
        if one_turn {
            assert!(state.action(&j, &json!({"action":"turn","id":"turn-0"})));
        }
        let ui = state.project(&j);
        let cold = elapsed(start);
        assert_eq!(ui["total"], if one_turn { n } else { n / stride });
        assert_eq!(
            ui["totals"]["steps"],
            if one_turn { n } else { n - n / stride }
        );
        assert_eq!(ui["rows"].as_array().unwrap().len(), 40);
        let start = Instant::now();
        for _ in 0..20 {
            black_box(state.project(&j));
        }
        let warm = elapsed(start) / 20;
        let start = Instant::now();
        for i in 0..20 {
            black_box(command(
                &mut state,
                &j,
                json!({"action":"window","value":i*3}),
            ));
        }
        let scroll = elapsed(start) / 20;
        let start = Instant::now();
        let search = command(&mut state, &j, json!({"action":"search","value":"tool 47"}));
        let query = elapsed(start);
        assert!(search["matches"].as_u64().unwrap() > 0);
        command(&mut state, &j, json!({"action":"reset"}));
        let snapshot = j.clone();
        let mut last = j.span(&format!("event-{}", total - 1)).unwrap().clone();
        let start = Instant::now();
        last.detail.exit = Some(0);
        j.upsert(last.clone());
        let closed = elapsed(start);
        let _snapshot = j.clone();
        let start = Instant::now();
        last.detail.exit = Some(1);
        j.upsert(last);
        black_box(state.project(&j));
        let publish = elapsed(start);
        assert_ne!(j.revision(), snapshot.revision());
        println!(
            "trace_bench n={n} ingest_us={ingest} cold_us={cold} warm_us={warm} query_us={query} scroll_us={scroll} closed_us={closed} update_us={publish} span_bytes={} window_bytes={}",
            j.0.bytes,
            ui.to_string().len()
        );
    }
}

#[test]
fn r1_speed_window_and_transport_validate_before_changing_state() {
    let (mut state, j) = t1();
    let original = state.project(&j);
    for action in [
        json!({"action":"window","limit":12}),
        json!({"action":"window","value":3.5,"limit":12}),
        json!({"action":"window","value":3,"limit":2.5}),
        json!({"action":"speed","value":3.0}),
        json!({"action":"seek","value":-1}),
        json!({"action":"skip"}),
        json!({"action":"stop"}),
    ] {
        assert!(!state.action(&j, &action));
        assert_eq!(state.project(&j), original);
    }
    let speed = command(&mut state, &j, json!({"action":"speed","value":4.0}));
    assert_eq!(speed["replay"]["speed"], 4);
    assert_eq!(speed["replay"]["active"], false);
    let window = command(
        &mut state,
        &j,
        json!({"action":"window","value":3.0,"limit":2.0}),
    );
    assert_eq!(window["offset"], 3);
    assert_eq!(window["limit"], 2);
    let replay = command(&mut state, &j, json!({"action":"seek","value":3_000.0}));
    assert_eq!(replay["replay"]["speed"], 4);
    assert_eq!(replay["totals"]["tokens"], 21_040);
}

#[test]
fn usage_mixed_currency_replay_unknown_and_exact_received_prices() {
    let mut j = Journal::new("usage".into(), 1, Coverage::Complete);
    for (i, (model, kind, currency, price)) in [
        ("B", CostKind::Actual, "USD", Some(123_000_009)),
        ("B", CostKind::Estimate, "USD", Some(17_000_000)),
        ("A", CostKind::Actual, "EUR", Some(25_000_000)),
        ("A", CostKind::Estimate, "EUR", None),
    ]
    .into_iter()
    .enumerate()
    {
        let span = Span {
            id: format!("model-{i}"),
            kind: Kind::Model,
            quality: Quality::Server,
            start_ms: Some(i as i64 * 100),
            end_ms: Some((i as i64 + 1) * 100),
            usage: Some(Usage {
                model: Some(model.into()),
                provider: Some("Example".into()),
                prompt_tokens: Some(30),
                cached_input: Some(20),
                output_tokens: Some(8),
                currency: price.map(|_| currency.into()),
                cost_nanos: price,
                cost_kind: price.map(|_| kind),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(j.upsert(span.clone()));
        assert!(!j.upsert(span));
    }
    let mut state = TraceState::default();
    let ui = command(&mut state, &j, json!({"action":"select","id":"model-3"}));
    let t = &ui["totals"];
    assert_eq!(ui["coverage"], "complete");
    assert_eq!(t["partial"], false);
    assert_eq!(t["usage_partial"], true);
    assert!(t["cost"].is_null() && t["currency"].is_null());
    assert_eq!(t["amounts"][0]["currency"], "EUR");
    assert_eq!(t["amounts"][0]["cost"], 0.025);
    assert_eq!(t["amounts"][0]["partial"], true);
    assert_eq!(t["amounts"][1]["currency"], "USD");
    assert_eq!(t["amounts"][1]["cost_kind"], "mixed");
    assert_eq!(t["amounts"][1]["cost_nanos"], "140000009");
    assert_eq!(t["by_model"][1]["calls"], 2);
    assert_eq!(t["by_model"][1]["partial"], false);
    assert_eq!(t["by_model"][0]["partial"], true);
    assert!(ui["detail"]["usage"]["cost"].is_null());
    assert_eq!(ui["detail"]["usage"]["partial"], true);
    let early = command(&mut state, &j, json!({"action":"seek","value":120}));
    assert_eq!(early["totals"]["cost"], 0.123000009);
    assert_eq!(early["totals"]["cost_kind"], "actual");
    assert_eq!(early["totals"]["input"], 10);
    assert_eq!(early["totals"]["tokens"], 38);
    assert_eq!(early["totals"]["by_model"][0]["calls"], 1);
    assert!(!early.to_string().contains("EUR"));
}

#[test]
fn r1_stepwise_hides_turn_totals_until_final_row_and_never_activates_speed() {
    let mut j = fixture::t1();
    j.upsert(Span {
        id: "untimed".into(),
        kind: Kind::Event,
        ..Default::default()
    });
    let mut state = TraceState::default();
    assert!(!state.action(&j, &json!({"action":"speed","value":4})));
    assert!(!state.playing());
    assert_eq!(state.project(&j)["replay"]["active"], false);
    command(&mut state, &j, json!({"action":"select","id":"t1"}));
    let head = command(&mut state, &j, json!({"action":"play"}));
    assert!(head["totals"]["duration_ms"].is_null());
    assert!(head["totals"]["observed_elapsed_ms"].is_null());
    assert!(head["totals"]["cost"].is_null());
    assert!(head["detail"]["usage"].is_null());
    let tail = command(&mut state, &j, json!({"action":"seek","value":999}));
    assert_eq!(tail["detail"]["usage"]["tokens"], 100_900);
    assert_eq!(tail["totals"]["cost"], 0.186);
}

#[test]
fn workflow_counts_only_known_participants_and_released_attempts_at_the_cursor() {
    let mut j = Journal::new("wf.test".into(), 1, Coverage::Complete);
    for (i, (kind, host, actor)) in [
        (Kind::Step, Some("h1"), Some("owner")),
        (Kind::Step, Some("h1"), Some("owner")),
        (Kind::Wait, Some("h1"), Some("supervisor")),
        (Kind::Step, Some("h2"), Some("owner")),
        (Kind::Step, None, Some("waiting")),
    ]
    .into_iter()
    .enumerate()
    {
        j.upsert(Span {
            kind,
            id: format!("p{i}"),
            host: host.map(str::to_owned),
            actor: actor.map(str::to_owned),
            start_ms: Some(i as i64 * 10),
            end_ms: Some((i as i64 + 1) * 10),
            exec_ms: Some(i as i64 * 10 + 3),
            status: Status::Succeeded,
            quality: Quality::Server,
            clock: "workflow".into(),
            ..Default::default()
        });
    }
    let mut state = TraceState::default();
    let totals = &state.project(&j)["totals"];
    assert_eq!(totals["attempts"], 4);
    assert_eq!(totals["participants"], 2);
    assert_eq!(totals["agents"], 0);
    assert!(totals["tokens"].is_null() && totals["cost"].is_null());
    assert_eq!(totals["usage_partial"], false);
    let frame = command(&mut state, &j, json!({"action":"seek","value":25}));
    assert_eq!(frame["totals"]["attempts"], 2);
    assert_eq!(frame["totals"]["participants"], 1);
    assert_eq!(frame["totals"]["active_ms"], 14);
}

#[test]
fn complete_per_request_equivalents_cover_a_subscription_turn_once() {
    let mut journal = fixture::t1();
    let mut turn = journal.span("t1").unwrap().clone();
    let usage = turn.usage.as_mut().unwrap();
    usage.cost_nanos = None;
    usage.cost_kind = None;
    usage.currency = None;
    journal.upsert(turn);
    for id in ["plan", "report"] {
        let mut span = journal.span(id).unwrap().clone();
        span.usage.as_mut().unwrap().cost_kind = Some(CostKind::ApiEquivalent);
        journal.upsert(span);
    }
    let totals = &TraceState::default().project(&journal)["totals"];
    assert_eq!(totals["cost_kind"], "api_equivalent");
    assert_eq!(totals["cost_nanos"], "186000000");
    assert_eq!(totals["by_model"][0]["cost_nanos"], "21600000");
    assert_eq!(totals["by_model"][1]["cost_nanos"], "164400000");
    assert_eq!(totals["amounts"][0]["partial"], false);
    assert_eq!(totals["usage_partial"], false);
    let mut span = journal.span("report").unwrap().clone();
    span.usage.as_mut().unwrap().output_tokens = Some(1100);
    journal.upsert(span);
    let totals = &TraceState::default().project(&journal)["totals"];
    assert_eq!(totals["amounts"][0]["partial"], true);
}

#[test]
fn usage_partial_responses_never_assign_turn_totals_to_the_only_visible_model() {
    for metered in [true, false] {
        let mut j = Journal::new("partial".into(), 1, Coverage::Partial);
        let data = fixture::t1();
        let mut turn = data.span("t1").unwrap().clone();
        let owner = turn.usage.as_mut().unwrap();
        if !metered {
            owner.cost_nanos = None;
            owner.currency = None;
        }
        j.upsert(turn);
        j.upsert(data.span("report").unwrap().clone());
        let ui = TraceState::default().project(&j);
        let totals = &ui["totals"];
        assert_eq!(totals["tokens"], 100_900);
        assert_eq!(totals["raw_input"], 31_000);
        assert_eq!(totals["by_model_partial"], true);
        assert_eq!(totals["by_model"].as_array().unwrap().len(), 1);
        assert_eq!(totals["by_model"][0]["model"], "Atlas Pro");
        assert_eq!(totals["by_model"][0]["cost"], 0.1644);
        assert_eq!(totals["by_model"][0]["tokens"], 79_860);
        assert_eq!(totals["by_model"][0]["calls"], 1);
        assert_eq!(totals["cost"], if metered { 0.186 } else { 0.1644 });
        assert_eq!(totals["amounts"][0]["partial"], !metered);
    }
}

#[test]
fn usage_same_name_different_providers_and_incomplete_cache_split_stay_distinct() {
    let mut j = Journal::new("test".into(), 1, Coverage::Complete);
    for (i, (provider, read)) in [("Alpha", Some(20)), ("Beta", None), ("Alpha", Some(15))]
        .into_iter()
        .enumerate()
    {
        j.upsert(Span {
            kind: Kind::Model,
            id: format!("provider-{i}"),
            usage: Some(Usage {
                provider: Some(provider.into()),
                model: Some("Same".into()),
                prompt_tokens: Some(40),
                output_tokens: Some(5),
                cached_input: read,
                cost_nanos: Some(0),
                cost_kind: Some(CostKind::Estimate),
                currency: Some("USD".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    let ui = TraceState::default().project(&j);
    let t = &ui["totals"];
    assert_eq!(t["tokens"], 135);
    assert_eq!(t["cached_input"], 35);
    assert!(t["input"].is_null());
    assert_eq!(t["cache_partial"], true);
    assert_eq!(t["cost"], 0.0);
    assert_eq!(t["by_model"].as_array().unwrap().len(), 2);
    assert_eq!(t["by_model"][0]["calls"], 2);
    assert_eq!(t["by_model"][0]["tokens"], 90);
    assert_eq!(t["by_model"][0]["input"], 45);
    assert_eq!(t["by_model"][1]["tokens"], 45);
    assert_eq!(t["by_model"][1]["partial"], true);
}

#[test]
fn s1_inline_turn_reopens_before_any_input_only_in_its_original_scope() {
    let j = fixture::s1();
    let mut state = TraceState::default();
    state.open_turn(&j, "t1");
    assert_eq!(state.project(&j)["can_back"], false);
    let bookmark = state.bookmark();
    let mut restored = TraceState::default();
    restored.restore(&bookmark);
    let page = restored.project(&fixture::s1());
    assert_eq!(page["turn"], "t1");
    assert_eq!(page["total"], 9);

    let mut other = Journal::new("other host".into(), j.generation(), Coverage::Complete);
    other.upsert(j.span("t1").unwrap().clone());
    assert!(restored.project(&other)["turn"].is_null());
    for scope in [Value::Null, json!("invalid")] {
        let mut damaged = bookmark.clone();
        damaged["scope"] = scope;
        damaged["selected"] = json!("t1");
        restored.restore(&damaged);
        assert!(restored.turn.is_none());
        assert!(restored.selected(&other).is_none());
    }
}

#[test]
fn r1_hidden_formatting_never_reassembles_a_credential_in_a_preview_or_query() {
    let mut j = Journal::new("isolated".into(), 1, Coverage::Complete);
    let mut state = TraceState::default();
    for input in [
        "ghp_\u{202e}fixture_private_value",
        "sk-\u{200b}fixture_private_value",
        "api_\u{0001}key=fixture_private_value",
        "{\"pwd\":\"fixture_private_value\"}",
        "<thinking>fixture_private_value</thinking>",
    ] {
        assert_eq!(safe(input, 128), WITHHELD);
        assert!(!valid_id(input));
        j.upsert(Span {
            id: "action".into(),
            title: input.into(),
            detail: Detail {
                command: Some(input.into()),
                ..Default::default()
            },
            ..Default::default()
        });
        let data = command(&mut state, &j, json!({"action":"search","value":input}));
        assert_eq!(data["matches"], 0);
        assert!(!data.to_string().contains("fixture_private_value"));
        assert!(
            !state
                .bookmark()
                .to_string()
                .contains("fixture_private_value")
        );
        command(&mut state, &j, json!({"action":"reset"}));
    }
    let data = command(&mut state, &j, json!({"action":"select","id":"action"}));
    assert_eq!(data["detail"]["command"], WITHHELD);
    assert_eq!(data["detail"]["title"], WITHHELD);
}

#[test]
fn r1_automatic_window_resize_keeps_selection_but_manual_scroll_stays_free() {
    let (mut state, j) = t1();
    command(&mut state, &j, json!({"action":"select","id":"retry"}));
    let resize = json!({"action":"window","value":0,"limit":3,"keep_selection":true});
    let view = command(&mut state, &j, resize);
    assert_eq!(view["offset"], 6);
    assert_eq!(view["rows"][1]["id"], "retry");
    let scrolled = command(
        &mut state,
        &j,
        json!({"action":"window","value":0,"limit":3}),
    );
    assert_eq!(scrolled["offset"], 0);
    assert_eq!(scrolled["selected"], "retry");
}

#[test]
fn replay_stays_on_the_finished_child_while_its_parent_is_open() {
    let (mut state, j) = t1();
    command(&mut state, &j, json!({"action":"speed","value":25}));
    command(
        &mut state,
        &j,
        json!({"action":"window","value":0,"limit":3}),
    );
    // The search runs from 8–12s inside the 3–14s reviewer branch.
    for position in [8_000, 11_999, 12_000, 13_999] {
        let view = command(&mut state, &j, json!({"action":"seek","value":position}));
        assert_eq!(view["playhead_row"], "search", "at {position}");
        assert_eq!(view["rows"][1]["id"], "search", "at {position}");
    }
    let view = command(&mut state, &j, json!({"action":"seek","value":15_000}));
    assert_eq!(view["playhead_row"], "edit");
}

#[test]
fn replay_follows_large_ranges_on_both_axes_without_opening_details() {
    let mut journal = Journal::new("synthetic/span".into(), 1, Coverage::Complete);
    for i in 0..300_i64 {
        journal.upsert(Span {
            id: format!("step-{i}"),
            kind: Kind::Tool,
            title: format!("Step {i}"),
            start_ms: Some(i * 60_000),
            end_ms: Some((i + 1) * 60_000),
            status: Status::Succeeded,
            clock: "test".into(),
            quality: Quality::Server,
            ..Default::default()
        });
    }
    let mut state = TraceState::default();
    let bounded = command(
        &mut state,
        &journal,
        json!({"action":"window","value":25,"limit":128}),
    );
    assert_eq!(bounded["rows"].as_array().unwrap().len(), 128);
    assert_eq!(bounded["before"], json!([]));
    assert_eq!(bounded["after"], json!([]));
    command(
        &mut state,
        &journal,
        json!({"action":"window","value":0,"limit":11}),
    );
    command(&mut state, &journal, json!({"action":"speed","value":25}));
    command(
        &mut state,
        &journal,
        json!({"action":"seek","value":9_030_000}),
    );
    let view = command(&mut state, &journal, json!({"action":"zoom","value":64}));
    assert_eq!(view["playhead_row"], "step-150");
    assert_eq!(view["rows"][5]["id"], "step-150");
    assert_eq!(view["axis"]["playhead_x"], 0.5);
    assert!(view["detail"].is_null());
    assert_eq!(view["replay"]["speed"], 25);
    let moved = command(&mut state, &journal, json!({"action":"window","value":42}));
    assert_eq!(moved["offset"], 42);
    let fit = command(&mut state, &journal, json!({"action":"fit"}));
    assert_eq!(fit["rows"][5]["id"], "step-150");
    assert_eq!(fit["replay"]["position_ms"], 9_030_000);
    command(&mut state, &journal, json!({"action":"zoom","value":128}));
    let start = command(&mut state, &journal, json!({"action":"seek","value":0}));
    assert_eq!(start["offset"], 0);
    assert_eq!(start["axis"]["playhead_x"], 0.0);
    let end = command(
        &mut state,
        &journal,
        json!({"action":"seek","value":18_000_000}),
    );
    assert_eq!(end["rows"][5]["id"], "step-299");
    assert_eq!(end["axis"]["playhead_x"], 1.0);
}

#[test]
fn newest_turns_stay_visible_and_expand_all_reaches_older_history() {
    let mut state = TraceState::default();
    let mut j = fixture::s1();
    for i in 0..70 {
        j.upsert(Span {
            id: format!("recent-{i}"),
            kind: Kind::Turn,
            start_ms: Some(210_000 + i * 100),
            end_ms: Some(210_050 + i * 100),
            clock: "server".into(),
            quality: Quality::Server,
            status: Status::Succeeded,
            ..Default::default()
        });
    }
    let ui = state.project(&j);
    assert_eq!(ui["group_count"], 74);
    assert_eq!(ui["groups"][63]["id"], "recent-69");
    assert_eq!(ui["turns_collapsed"], true);
    let expanded = command(&mut state, &j, json!({"action":"expand_all"}));
    assert_eq!(expanded["turns_collapsed"], false);
    assert_eq!(expanded["rows"][1]["id"], "plan");
    let collapsed = command(&mut state, &j, json!({"action":"expand_all"}));
    assert_eq!(collapsed["total"], ui["total"]);
    assert_eq!(collapsed["turns_collapsed"], true);
}

#[test]
fn slowest_ranks_only_real_steps_and_keeps_the_filter_at_the_top() {
    let mut state = TraceState::default();
    let j = fixture::s1();
    command(
        &mut state,
        &j,
        json!({"action":"window","value":3,"limit":2}),
    );
    let sorted = command(&mut state, &j, json!({"action":"slowest"}));
    assert_eq!(sorted["offset"], 0);
    assert_eq!(sorted["rows"][0]["w"], 1.0);
    assert_eq!(sorted["rows"][0]["kind"], "background");
    assert_eq!(sorted["rows"][1]["duration_ms"], 11_000);
    assert_eq!(sorted["rows"][1]["x"], 0.0);
    let tools = command(&mut state, &j, json!({"action":"filter","value":"tool"}));
    assert_eq!(tools["rows"][0]["id"], "retry");
    let failed = command(&mut state, &j, json!({"action":"status","value":"failed"}));
    assert_eq!(failed["total"], 1);
    assert_eq!(failed["rows"][0]["id"], "test");
    let none = command(&mut state, &j, json!({"action":"search","value":"absent"}));
    assert_eq!(none["total"], 0);
    let reset = command(&mut state, &j, json!({"action":"reset"}));
    assert_eq!(reset["ranked"], false);
    assert_eq!(reset["groups"].as_array().unwrap().len(), 4);
    assert_eq!(reset["rows"][0]["id"], "t1");
    let expanded = command(&mut state, &j, json!({"action":"expand_all"}));
    assert_eq!(expanded["rows"][1]["id"], "plan");
    assert_eq!(
        command(&mut state, &j, json!({"action":"expand_all"}))["total"],
        reset["total"]
    );
}

#[test]
fn ranked_stepwise_replay_follows_sequence_instead_of_duration() {
    let mut j = Journal::new("replay".into(), 1, Coverage::Partial);
    for i in (1..=12).rev() {
        assert!(j.upsert(Span {
            id: format!("tool-{i}"),
            sequence: Some(i),
            duration_ms: Some(100 * i),
            kind: Kind::Tool,
            status: Status::Succeeded,
            ..Default::default()
        }));
    }
    let mut s = TraceState::default();
    command(&mut s, &j, json!({"action":"window","value":0,"limit":3}));
    command(&mut s, &j, json!({"action":"slowest"}));
    let view = command(&mut s, &j, json!({"action":"seek","value":10}));
    assert_eq!(view["replay"]["stepwise"], true);
    assert_eq!(view["playhead_row"], "tool-10");
    assert_eq!(view["rows"][0]["id"], "tool-10");
    assert_eq!(view["offset"], 0);
}
