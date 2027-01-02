//! The raw history page has one optional, already validated trace record per
//! message. No lookup by order, model or timestamp can replace a request ID.
use super::*;
use sdk::api::history_trace::HistoryUsage;

fn usage(row: &HistoryUsage) -> Usage {
    let (amount, kind) = match row.metered_cost_nanos.as_deref() {
        Some(nanos) => (Some(nanos), CostKind::Estimate),
        None => (row.api_equivalent_nanos.as_deref(), CostKind::ApiEquivalent),
    };
    let cost = amount.and_then(|s| s.parse().ok());
    Usage {
        model: row.model.clone(),
        provider: row.provider.clone(),
        prompt_tokens: row.prompt_tokens,
        cached_input: row.cache_read_tokens,
        output_tokens: row.output_tokens,
        cost_nanos: cost,
        cost_kind: cost.map(|_| kind),
        currency: cost.map(|_| "USD".into()),
        ..Default::default()
    }
}

pub(super) fn restore(tracker: &mut Tracker, j: &mut Journal, row: &Row, turn: &str) -> bool {
    let Some(meta) = &row.history_trace else {
        return false;
    };
    let Some(owner) = j.span(turn) else {
        return false;
    };
    if owner.row_id.as_deref() != Some(&meta.turn_row_id) {
        j.gap("A recorded response has no matching request in the loaded range");
        return false;
    }
    let host = owner.host.clone();
    if meta.omitted_attempts > 0 {
        j.gap("The server omitted one or more provider attempts");
    }
    let mut restored = false;
    for (idx, attempt) in meta.attempts.iter().enumerate() {
        let request = attempt
            .usage
            .as_ref()
            .and_then(|data| data.request_id.as_deref());
        let id = match request {
            Some(native) => key("request", "", native),
            None => key(
                "attempt",
                turn,
                &format!("{}.{}", attempt.round, attempt.attempt),
            ),
        };
        if j.span(&id).is_some() {
            j.gap("Duplicate provider attempt in loaded history");
            continue;
        }
        let Some(end_ms) = i64::try_from(attempt.duration_ms)
            .ok()
            .and_then(|d| attempt.started_at_ms.checked_add(d))
        else {
            j.gap("Invalid provider timing");
            continue;
        };
        let usage = attempt.usage.as_ref().map(usage);
        let title = usage
            .as_ref()
            .and_then(|u| u.model.clone())
            .unwrap_or_else(|| format!("Model attempt {}", attempt.attempt));
        // All attempts carried by a visible row precede that row. The SDK
        // caps the count at 512, and transcript positions are 1024 apart.
        let sequence = tracker
            .next
            .saturating_sub((meta.attempts.len() - idx) as u64);
        restored |= tracker.record(
            j,
            Span {
                id,
                kind: Kind::Model,
                title,
                turn: Some(turn.into()),
                parent: Some(turn.into()),
                host: host.clone(),
                row_id: Some(row.id.clone()),
                sequence: Some(sequence),
                start_ms: Some(attempt.started_at_ms),
                end_ms: Some(end_ms),
                duration_ms: Some(attempt.duration_ms),
                status: if attempt.cancelled {
                    Status::Cancelled
                } else {
                    Status::Unknown
                },
                quality: Quality::Server,
                clock: SERVER.into(),
                usage,
                ..Default::default()
            },
        );
    }
    restored
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{harness::replay_tests::exercise_pages, trace::TraceState};

    fn page(request: &Value) -> Value {
        let mut records = vec![];
        let earlier = request["before"].as_str() == Some("older");
        let clean = request["clean_chat"] == true;
        let before = (!earlier && !clean).then_some("older");
        if earlier || clean {
            records.push(json!({
                "message":{"id":"prompt","role":"user","content":"Test","timestamp_ms":1000},
                "images":[],
                "trace":{"version":1,"turn_row_id":"prompt","turn_ordinal":17}
            }));
        }
        if !earlier {
            records.push(json!({
                "message":{"id":"answer","role":"assistant","content":"Done","timestamp_ms":3000,
                  "response_stats":{"prompt_tokens":200,"output_tokens":12,"cache_read_tokens":110,
                  "metered_cost_nanos":"3000000"}},
                "images":[],
                "trace":{"version":1,"turn_row_id":"prompt","turn_ordinal":17,"attempts":[
                  {"round":1,"attempt":1,"started_at_ms":1100,"duration_ms":100,"cancelled":true},
                  {"round":1,"attempt":2,"started_at_ms":1250,"duration_ms":1200,
                   "usage":{"request_id":"r","provider":"Example","model":"Recorded model",
                            "prompt_tokens":200,"output_tokens":12,"cache_read_tokens":110,
                            "metered_cost_nanos":"3000000"}}
                ]}
            }));
        }
        let fragments: Vec<_> = records
            .iter()
            .enumerate()
            .rev()
            .map(|(index, row)| {
                let text = row.to_string();
                json!({"index":index,"start":0,"total":text.len(),"text":text})
            })
            .collect();
        json!({"ev":"history_page","session_id":"s","before":before,"fragments":fragments})
    }

    #[test]
    fn s1_typed_sdk_reloads_earlier_owner_and_counts_only_the_recorded_attempt() {
        let requests = exercise_pages(true, page, |w| {
            w.history(false).unwrap();
            assert!(w.view.trace.is_empty());
            w.history(true).unwrap();
            assert_eq!(w.view.trace.len(), 3);
            let turn = key("turn", "", "prompt");
            let id = key("request", "", "r");
            let j = &w.view.trace;
            assert_eq!(j.span(&turn).unwrap().title, "17. Test");
            assert_eq!(j.span(&id).unwrap().row_id.as_deref(), Some("answer"));
            let mut state = TraceState::default();
            assert!(state.action(j, &json!({"action":"turn","id":turn})));
            assert!(state.action(j, &json!({"action":"select","id":id})));
            let ui = state.project(j);
            assert_eq!(ui["total"], 2);
            assert_eq!(ui["totals"]["models"], 2);
            assert_eq!(ui["totals"]["tokens"], 212);
            assert_eq!(ui["totals"]["cost"], 0.003);
            assert_eq!(ui["totals"]["by_model"][0]["model"], "Recorded model");
            assert_eq!(ui["detail"]["usage"]["input"], 90);
            assert_eq!(ui["detail"]["duration_ms"], 1200);
            assert_eq!(ui["rows"][0]["status"], "cancelled");
            assert_eq!(ui["rows"][1]["status"], "unknown");
            assert_eq!(ui["rows"][1]["response"], true);
            assert!(state.action(j, &json!({"action":"seek","value":500})));
            let early = state.project(j);
            assert!(early["totals"]["tokens"].is_null());
            assert!(early["totals"]["cost"].is_null());
            assert!(early["detail"]["usage"].is_null());
            assert_eq!(early["detail"]["status"], "running");
            assert!(state.action(j, &json!({"action":"live"})));
            let bookmark = state.bookmark();
            w.history(false).unwrap();
            // Refresh retains the loaded prompt and its exhausted cursor.
            assert_eq!(w.view.trace.len(), 3);
            assert_eq!(w.history(true).unwrap_err(), "Beginning of conversation");
            let mut restarted = TraceState::default();
            restarted.restore(&bookmark);
            let restored = restarted.project(&w.view.trace);
            assert_eq!(restored["detail"], ui["detail"]);
            assert_eq!(restored["totals"], ui["totals"]);
        });
        assert_eq!(requests.len(), 4);
        assert_eq!(
            requests.iter().filter(|r| r["before"] == "older").count(),
            1
        );
        assert!(
            requests
                .iter()
                .all(|r| matches!(r["req"].as_str(), Some("hello" | "get_history_page")))
        );
    }

    fn two_rounds(unknown: bool) -> Value {
        let rows = [
            json!({"message":{"id":"u","role":"user","content":"Test","timestamp_ms":1000},
                   "trace":{"version":1,"turn_row_id":"u","turn_ordinal":1},"images":[]}),
            json!({"message":{"id":"tool","role":"tool","timestamp_ms":1600,"content":"Visible result",
                   "tool":{"id":"read-1","name":"read","duration_ms":150,"input":{}}},
                   "trace":{"version":if unknown { 99 } else { 1 },"turn_row_id":"u","turn_ordinal":1,"tool_started_at_ms":1400,"attempts":[{
                       "round":1,"attempt":1,"started_at_ms":1100,"duration_ms":300,
                       "usage":{"request_id":"r1","provider":"One","model":"Alpha",
                                "prompt_tokens":200,"cache_read_tokens":120,"output_tokens":20,"metered_cost_nanos":"1300000"}
                   }]},"images":[]}),
            json!({"message":{"id":"answer","role":"assistant","timestamp_ms":4000,"content":"Result",
                   "response_stats":{"input_tokens":600,"turn_prompt_tokens":600,"prompt_tokens":400,
                   "cache_read_tokens":210,"output_tokens":65,"metered_cost_nanos":8700000}},
                   "trace":{"version":1,"turn_row_id":"u","turn_ordinal":1,"attempts":[{
                       "round":2,"attempt":1,"started_at_ms":1900,"duration_ms":1000,
                       "usage":{"request_id":"r2","provider":"Two","model":"Beta",
                                "prompt_tokens":400,"cache_read_tokens":90,"output_tokens":45,"metered_cost_nanos":"7400000"}
                   }]},"images":[]}),
        ];
        complete_page(&rows)
    }

    fn complete_page(rows: &[Value]) -> Value {
        let fragments: Vec<_> = rows
            .iter()
            .enumerate()
            .rev()
            .map(|(index, row)| {
                let text = row.to_string();
                json!({"index":index,"start":0,"total":text.len(),"text":text})
            })
            .collect();
        json!({"ev":"history_page","session_id":"s","before":null,"fragments":fragments})
    }

    #[test]
    fn original_sdk_message_stats_and_per_model_rounds_do_not_double_count() {
        for unknown in [false, true] {
            let requests = exercise_pages(
                true,
                move |_| two_rounds(unknown),
                |w| {
                    w.history(false).unwrap();
                    let mut state = TraceState::default();
                    let j = &w.view.trace;
                    let turn = key("turn", "", "u");
                    let tool = j.span(&key("call", &turn, "read-1")).unwrap();
                    assert_eq!(tool.start_ms, (!unknown).then_some(1400));
                    assert_eq!(tool.end_ms, Some(if unknown { 1600 } else { 1550 }));
                    assert_eq!(tool.duration_ms, Some(150));
                    assert!(state.action(j, &json!({"action":"select","id":turn})));
                    let ui = state.project(j);
                    assert_eq!(ui["detail"]["usage"]["tokens"], 665);
                    assert_eq!(ui["detail"]["usage"]["input"], 390);
                    assert_eq!(ui["detail"]["usage"]["cached_input"], 210);
                    assert_eq!(ui["detail"]["usage"]["cost_nanos"], "8700000");
                    assert!(ui["detail"]["usage"]["model"].is_null());
                    assert!(state.action(j, &json!({"action":"turn","id":turn})));
                    let t = &state.project(j)["totals"];
                    assert_eq!(t["tokens"], 665);
                    assert_eq!(t["cost_nanos"], "8700000");
                    assert_eq!(t["by_model_partial"], unknown);
                    let by_model = t["by_model"].as_array().unwrap();
                    assert_eq!(by_model.len(), if unknown { 1 } else { 2 });
                    let beta = by_model.last().unwrap();
                    assert_eq!(beta["model"], "Beta");
                    assert_eq!(beta["input"], 310);
                    assert_eq!(beta["tokens"], 445);
                    assert_eq!(beta["cost_nanos"], "7400000");
                    if !unknown {
                        assert_eq!(by_model[0]["model"], "Alpha");
                        assert_eq!(by_model[0]["input"], 80);
                        assert!(state.action(j, &json!({"action":"seek","value":700})));
                        let cut = state.project(j);
                        assert_eq!(cut["totals"]["tokens"], 220);
                        assert_eq!(cut["totals"]["cost_nanos"], "1300000");
                        assert!(!cut.to_string().contains("Beta"));
                    }
                },
            );
            assert_eq!(requests.len(), 2);
        }
    }

    #[test]
    fn persisted_request_replaces_its_own_live_marker_without_reopening_or_double_charging() {
        let requests = exercise_pages(
            true,
            |_| two_rounds(false),
            |w| {
                for event in [
                    json!({"ev":"peer_user_message","session_id":"s","content":"Test"}),
                    json!({"ev":"tool_start","session_id":"s","call_id":"read-1","name":"read"}),
                    json!({"ev":"tool_exec","session_id":"s","call_id":"read-1","name":"read"}),
                    json!({"ev":"tool_done","session_id":"s","call_id":"read-1","name":"read","output":"Visible result"}),
                    json!({"ev":"request_usage","session_id":"s","request_id":"r2","provider":"Two","model":"Beta",
                    "input":400,"output":45,"cache_read_input":90}),
                    json!({"ev":"turn_done","session_id":"s","success":true}),
                ] {
                    w.event(serde_json::from_value(event).unwrap());
                }
                let id = key("request", "", "r2");
                assert_eq!(w.view.trace.span(&id).unwrap().quality, Quality::Observed);
                w.history(false).unwrap();
                let recorded = w.view.trace.span(&id).unwrap();
                assert_eq!(recorded.quality, Quality::Server);
                assert_eq!(recorded.duration_ms, Some(1000));
                assert_eq!(recorded.row_id.as_deref(), Some("answer"));
                for _ in 0..2 {
                    let ui = TraceState::default().project(&w.view.trace);
                    let turn = w.view.trace.span(&key("turn", "", "u")).unwrap();
                    assert_eq!(turn.status, Status::Succeeded);
                    assert_eq!(turn.start_ms, Some(1000));
                    assert_eq!(turn.end_ms, Some(4000));
                    assert_eq!(ui["axis"]["unsynced"], false);
                    assert_eq!(ui["totals"]["tool_ms"], 150);
                    assert_eq!(ui["totals"]["models"], 2);
                    assert_eq!(ui["totals"]["by_model"][1]["calls"], 1);
                    assert_eq!(ui["totals"]["tokens"], 665);
                    assert_eq!(ui["totals"]["cost_nanos"], "8700000");
                    w.history(false).unwrap();
                }
            },
        );
        assert_eq!(requests.len(), 4);
    }

    #[test]
    fn metadata_only_request_keeps_its_model_and_unknown_usage_on_refresh() {
        let page = complete_page(&[
            json!({"message":{"id":"u","role":"user","content":"Test","timestamp_ms":1000},
                   "trace":{"version":1,"turn_row_id":"u","turn_ordinal":1},"images":[]}),
            json!({"message":{"id":"answer","role":"tool","content":"Shown","timestamp_ms":3000,
                   "tool":{"id":"reply","name":"user_response","input":{"content":"Answer"}},
                   "response_stats":{"duration_secs":2.0}},
                   "trace":{"version":1,"turn_row_id":"u","turn_ordinal":1,"attempts":[{
                       "round":1,"attempt":1,"started_at_ms":1100,"duration_ms":1500,
                       "usage":{"request_id":"r","provider":"Local","model":"Original"}
                   }]},"images":[]}),
        ]);
        for live in [false, true] {
            let history = page.clone();
            exercise_pages(
                true,
                move |_| history.clone(),
                |w| {
                    let id = key("request", "", "r");
                    if live {
                        for event in [
                            json!({"ev":"peer_user_message","session_id":"s","content":"Test"}),
                            json!({"ev":"request_usage","session_id":"s","request_id":"r",
                                   "provider":"Local","model":"Original"}),
                            json!({"ev":"turn_done","session_id":"s","success":true}),
                        ] {
                            w.event(serde_json::from_value(event).unwrap());
                        }
                        assert_eq!(w.view.trace.span(&id).unwrap().quality, Quality::Observed);
                    }
                    w.view.model = Some("Current".into());
                    for _ in 0..2 {
                        w.history(false).unwrap();
                        let recorded = w.view.trace.span(&id).unwrap();
                        assert_eq!(recorded.quality, Quality::Server);
                        assert_eq!(recorded.row_id.as_deref(), Some("answer"));
                        let ui = TraceState::default().project(&w.view.trace);
                        let totals = &ui["totals"];
                        assert_eq!(totals["models"], 1);
                        let models = totals["by_model"].as_array().unwrap();
                        assert_eq!(models.len(), 1);
                        let model = &models[0];
                        assert_eq!(model["model"], "Original");
                        assert_eq!(model["provider"], "Local");
                        assert_eq!(model["calls"], 1);
                        for report in [totals, model] {
                            assert_eq!(report["usage_partial"], true);
                            for field in [
                                "tokens",
                                "input",
                                "output",
                                "cached_input",
                                "cost",
                                "cost_nanos",
                            ] {
                                assert_eq!(report.get(field), Some(&Value::Null), "{field}");
                            }
                        }
                    }
                },
            );
        }
    }

    #[test]
    fn clean_and_legacy_transport_ignore_even_unsolicited_trace_metadata() {
        for clean in [true, false] {
            let requests = exercise_pages(clean, page, |w| {
                w.view.clean = clean;
                w.history(false).unwrap();
                if w.view.earlier {
                    w.history(true).unwrap();
                }
                let view = TraceState::default().project(&w.view.trace);
                assert_eq!(view["coverage"], "partial");
                assert!(view["totals"]["models"].is_null());
                assert!(!view.to_string().contains("Recorded model"));
                assert!(w.view.rows.iter().all(|r| r.history_trace.is_none()));
            });
            if clean {
                assert_eq!(requests.len(), 2);
                assert_eq!(requests[1]["clean_chat"], true);
            }
        }
    }
}
