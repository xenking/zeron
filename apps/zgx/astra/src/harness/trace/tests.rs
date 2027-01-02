use super::*;
use crate::harness::replay_tests::exercise;
use crate::trace::TraceState;

fn event(w: &mut Worker, mut value: Value) {
    if value["session_id"].is_null() {
        value["session_id"] = json!("s");
    }
    w.event(serde_json::from_value(value).unwrap());
}

fn begin(w: &mut Worker) -> String {
    event(
        w,
        json!({"ev":"peer_user_message","content":"Inspect test"}),
    );
    w.session.trace.current.clone().unwrap()
}

fn page(w: &mut Worker, messages: Vec<Value>) {
    w.view.rows = messages
        .into_iter()
        .map(|v| w.saved(serde_json::from_value(v).unwrap()))
        .collect();
    w.trace_history();
}

#[test]
fn live_prefix_suffix_late_estimates_and_replay_do_not_issue_any_request() {
    let requests = exercise(|w| {
        let turn = begin(w);
        let user = w.view.rows[0].id.clone();
        for e in [
            json!({"ev":"tool_start","call_id":"c","name":"exec"}),
            json!({"ev":"tool_input_delta","call_id":"c","delta":"{\"command\":\"check\"}"}),
            json!({"ev":"tool_exec","call_id":"c","name":"exec"}),
            json!({"ev":"tool_output_delta","call_id":"c","delta":"same"}),
            json!({"ev":"tool_done","call_id":"c","name":"exec","output":"same","error":"failure"}),
            json!({"ev":"tool_done","call_id":"c","name":"exec","output":"same","error":"failure"}),
            json!({"ev":"tool_token_usage","call_id":"c","argument_tokens":5,"result_tokens":17}),
            json!({"ev":"request_usage","request_id":"provider","model":"fixture","provider":"mock","input":19,"output":21}),
            json!({"ev":"request_usage","request_id":"provider","model":"fixture","provider":"mock","input":19,"output":21}),
            json!({"ev":"text_delta","message_id":"answer","text":"complete"}),
            json!({"ev":"turn_done","success":true}),
        ] {
            event(w, e);
        }
        let j = &w.view.trace;
        let tool = j.span(&key("call", &turn, "c")).unwrap();
        assert_eq!(tool.status, Status::Failed);
        assert!(tool.start_ms <= tool.exec_ms && tool.exec_ms <= tool.end_ms);
        assert_eq!(tool.quality, Quality::Observed);
        assert_eq!(tool.detail.output.as_deref(), Some("samesame"));
        assert_eq!(tool.detail.command.as_deref(), Some("check"));
        assert_eq!(tool.detail.result_tokens, Some(17));
        assert_eq!(tool.row_id.as_deref(), Some("tool:c"));
        assert_eq!(j.len(), 3);
        assert_eq!(j.span(&turn).unwrap().row_id.as_ref(), Some(&user));
        assert_eq!(w.view.rows.iter().filter(|r| r.trace.is_some()).count(), 1);
        let summary = w.view.rows.last().unwrap().trace.as_ref().unwrap();
        assert_eq!(summary["turn"], turn);
        assert_eq!(summary["failures"], 1);
        assert_eq!(summary["status"], "succeeded");
        let mut state = TraceState::default();
        for action in [
            json!({"action":"turn","id":turn}),
            json!({"action":"select","id":tool.id}),
            json!({"action":"play"}),
            json!({"action":"restart"}),
            json!({"action":"live"}),
        ] {
            assert!(state.action(j, &action));
            let _ = state.project(j);
        }
        assert_eq!(state.project(j)["totals"]["tokens"], 40);
    });
    assert!(requests.iter().all(|req| req["req"] == "hello"));
}

#[test]
fn ask_settlement_uses_one_tool_and_a_separate_wait_without_answer_or_leak() {
    let requests = exercise(|w| {
        let turn = begin(w);
        event(w, json!({"ev":"tool_start","call_id":"ask1","name":"ask"}));
        let questions = json!([{"question":"Confirm","options":[{"label":"A"},{"label":"B"}],"allow_other":true}]);
        event(
            w,
            json!({"ev":"ask_request","request_id":"r","tool_call_id":"ask1","questions":questions}),
        );
        let wait = key("ask", "", "r");
        assert_eq!(w.view.trace.span(&wait).unwrap().status, Status::Waiting);
        let mut state = TraceState::default();
        assert!(state.action(&w.view.trace, &json!({"action":"turn","id":turn})));
        assert!(state.action(&w.view.trace, &json!({"action":"blocker"})));
        assert_eq!(state.project(&w.view.trace)["selected"], wait);
        assert_eq!(w.view.decisions.len(), 1);
        event(
            w,
            json!({"ev":"tool_done","call_id":"ask1","name":"ask","output":"private answer",
            "ask":{"questions":questions,"response":{"answers":[{"selected":["A"]}]}}}),
        );
        assert_eq!(w.view.trace.span(&wait).unwrap().status, Status::Succeeded);
        assert_eq!(w.view.trace.len(), 3);
        let tool = key("call", &turn, "ask1");
        assert!(state.action(&w.view.trace, &json!({"action":"select","id":tool})));
        let ui = state.project(&w.view.trace);
        assert_eq!(ui["totals"]["tools"], 1);
        assert_eq!(ui["detail"]["status"], "succeeded");
        assert!(ui["detail"]["output"].is_null());
        assert!(!ui.to_string().contains("private answer"));
    });
    assert!(requests.iter().all(|req| req["req"] == "hello"));
}

#[test]
fn reconcile_by_confirmed_boundary_and_call_id_only_then_reload_and_prepend() {
    exercise(|w| {
        page(
            w,
            vec![json!({"role":"assistant","id":"past","content":"ready"})],
        );
        let old = begin(w);
        event(w, json!({"ev":"tool_start","call_id":"same","name":"edit"}));
        event(
            w,
            json!({"ev":"tool_done","call_id":"same","name":"edit","output":"changed"}),
        );
        event(w, json!({"ev":"turn_done","success":true}));
        let mut state = TraceState::default();
        assert!(state.action(&w.view.trace, &json!({"action":"turn","id":old})));
        assert!(state.action(
            &w.view.trace,
            &json!({"action":"select","id":key("call",&old,"same")})
        ));
        assert_eq!(state.project(&w.view.trace)["detail"]["turn_diff"], false);
        let mut rows = vec![
            json!({"role":"assistant","id":"past","content":"ready"}),
            json!({"role":"user","id":"prompt","timestamp_ms":1000,"content":"Server rendition"}),
            json!({"role":"tool","id":"result","timestamp_ms":1450,
                "content":"changed\n\nFile diff:\n```diff\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n```",
                "tool":{"id":"same","name":"edit","duration_ms":300,"input":{"path":"src/lib.rs"}}}),
            json!({"role":"assistant","id":"reply","timestamp_ms":2000,"content":"Done",
                "response_stats":{"prompt_tokens":9,"output_tokens":8,"metered_cost_nanos":"1000000"}}),
        ];
        page(w, rows.clone());
        let canonical = key("turn", "", "prompt");
        let ui = state.project(&w.view.trace);
        assert_eq!(ui["turn"], canonical);
        assert_eq!(ui["detail"]["row_id"], "result");
        assert_eq!(ui["detail"]["duration_ms"], 300);
        assert_eq!(ui["detail"]["turn_diff"], true);
        assert_eq!(ui["totals"]["tokens"], 17);
        assert_eq!(ui["totals"]["cost"], 0.001);
        assert_eq!(
            w.view.rows[3].trace.as_ref().unwrap()["status"],
            "succeeded"
        );
        assert_eq!(
            w.view.trace.span(&canonical).unwrap().row_id.as_deref(),
            Some("prompt")
        );
        rows.insert(
            0,
            json!({"role":"user","id":"older","timestamp_ms":10,"content":"Server rendition"}),
        );
        page(w, rows.clone());
        page(w, rows.clone());
        assert_eq!(
            w.view
                .trace
                .spans()
                .filter(|s| s.kind == Kind::Turn)
                .count(),
            2
        );
        assert_eq!(state.project(&w.view.trace)["total"], 1);
        w.view.trace = Journal::default();
        w.session.trace = Tracker::default();
        page(w, rows);
        let mut restored = TraceState::default();
        assert!(restored.action(&w.view.trace, &json!({"action":"turn","id":canonical})));
        let after = restored.project(&w.view.trace);
        assert_eq!(after["coverage"], "partial");
        assert_eq!(after["rows"][0]["marker"], true);
        assert!(after["rows"][0]["start_ms"].is_null());
        assert_eq!(after["rows"][0]["duration_ms"], 300);
        assert_eq!(
            w.view.trace.span(&canonical).unwrap().status,
            Status::Unknown
        );
    });
}

#[test]
fn clean_switch_revokes_replay_and_ignores_all_hidden_live_tool_data() {
    let requests = exercise(|w| {
        let turn = begin(w);
        event(
            w,
            json!({"ev":"tool_start","call_id":"secret-call-id","name":"exec"}),
        );
        event(
            w,
            json!({"ev":"tool_done","call_id":"x","name":"exec","output":"hidden output"}),
        );
        let mut state = TraceState::default();
        assert!(state.action(&w.view.trace, &json!({"action":"turn","id":turn})));
        assert!(state.action(&w.view.trace, &json!({"action":"play"})));
        w.command(Command::Clean {
            enabled: true,
            anchor: None,
        })
        .unwrap();
        event(
            w,
            json!({"ev":"tool_done","call_id":"hidden","name":"exec","output":"hidden data"}),
        );
        let clean = state.project(&w.view.trace);
        assert!(!clean.to_string().contains("hidden"));
        assert!(!clean.to_string().contains("secret-call"));
        assert!(clean["totals"]["tools"].is_null());
        assert_eq!(clean["replay"]["active"], false);
        assert!(state.selected(&w.view.trace).is_none());
    });
    assert_eq!(
        requests
            .iter()
            .filter(|req| req["req"] == "get_history_page")
            .count(),
        1
    );
}

#[test]
fn do_not_attach_replayed_events_to_another_turn_or_mistake_connection_loss_for_stop() {
    exercise(|w| {
        let turn = begin(w);
        event(
            w,
            json!({"ev":"tool_done","call_id":"late","name":"exec","output":"result"}),
        );
        event(w, json!({"ev":"tool_start","call_id":"late","name":"exec"}));
        let tool = key("call", &turn, "late");
        assert_eq!(w.view.trace.span(&tool).unwrap().status, Status::Succeeded);
        assert!(w.view.trace.span(&tool).unwrap().start_ms.is_none());
        event(
            w,
            json!({"ev":"session_recovery","continuation_message":"test"}),
        );
        assert_eq!(w.view.trace.span(&turn).unwrap().status, Status::Unknown);
        let n = w.view.trace.len();
        event(
            w,
            json!({"ev":"tool_start","call_id":"x","session_id":"elsewhere","name":"exec"}),
        );
        w.current.store(2, Ordering::Release);
        event(w, json!({"ev":"tool_start","call_id":"y","name":"exec"}));
        assert_eq!(w.view.trace.len(), n);
    });
}

#[test]
fn background_without_confirmed_turn_survives_a_stopped_turn() {
    exercise(|w| {
        let turn = begin(w);
        event(
            w,
            json!({"ev":"background_progress","task_id":"task","label":"Build","summary":"Running"}),
        );
        event(
            w,
            json!({"ev":"turn_stopped","reason":"interrupted","message":"Cancelled"}),
        );
        event(w, json!({"ev":"turn_done","success":false}));
        let task = key("task", "", "task");
        assert_eq!(
            w.view.trace.span(&turn).unwrap().status,
            Status::Interrupted
        );
        assert_eq!(w.view.trace.span(&task).unwrap().status, Status::Running);
        event(
            w,
            json!({"ev":"background_tasks","snapshot":{"tasks":[{
                "task_id":"task","label":"Build","status":"failed","started_at":"2026-12-02T01:02:03Z",
                "duration_secs":5.5,"stalled":false,"can_cancel":false,"exit_code":2
            }]}}),
        );
        let bg = w.view.trace.span(&task).unwrap();
        assert!(bg.turn.is_none());
        assert_eq!(bg.detail.exit, Some(2));
        assert_eq!(bg.status, Status::Failed);
        assert_eq!(bg.end_ms.unwrap() - bg.start_ms.unwrap(), 5500);
        assert_eq!(bg.quality, Quality::Server);
        assert_eq!(
            w.view.rows[0].trace.as_ref().unwrap()["status"],
            "interrupted"
        );
    });
}

#[test]
fn openrig_actor_requires_typed_delivery_and_does_not_infer_a_target_or_success() {
    let requests = exercise(|w| {
        let rows = vec![
            json!({"role":"system","id":"system","timestamp_ms":0,"content":"unavailable"}),
            json!({"role":"user","id":"unrelated","author":{"kind":"automation","source":"other"},"timestamp_ms":10,"content":"Automation openrig"}),
            json!({"role":"user","id":"packet","author":{"kind":"automation","source":"openrig"},"timestamp_ms":20,"content":"Private workflow payload"}),
            json!({"role":"assistant","id":"ack","timestamp_ms":50,"content":"Ready",
                "response_stats":{"prompt_tokens":25,"output_tokens":2,"cache_read_tokens":10}}),
        ];
        page(w, rows.clone());
        let key = key("turn", "", "packet");
        let mut state = TraceState::default();
        let j = &w.view.trace;
        assert_eq!(j.len(), 1);
        assert!(state.action(j, &json!({"action":"select","id":key})));
        let ui = state.project(j);
        assert_eq!(ui["detail"]["actor"], "OpenRig");
        assert_eq!(ui["detail"]["status"], "unknown");
        assert_eq!(ui["detail"]["row_id"], "packet");
        assert_eq!(ui["detail"]["usage"]["input"], 15);
        assert_eq!(ui["detail"]["usage"]["tokens"], 27);
        assert!(ui["detail"]["usage"]["cost"].is_null());
        assert!(ui["detail"]["session_id"].is_null());
        assert!(!ui.to_string().contains("Private workflow"));
        assert!(state.action(j, &json!({"action":"turn","id":key})));
        assert_eq!(state.project(j)["totals"]["duration_ms"], 30);
        page(w, rows[..3].to_vec());
        let j = &w.view.trace;
        assert!(state.project(j)["totals"]["tokens"].is_null());
        assert_eq!(j.span(&key).unwrap().status, Status::Unknown);
    });
    assert!(requests.iter().all(|r| r["req"] == "hello"));
}

#[test]
fn r1_distinct_parallel_calls_identical_output_and_bounded_redacted_detail() {
    let requests = exercise(|w| {
        let turn = begin(w);
        for id in ["a", "b"] {
            event(w, json!({"ev":"tool_start","call_id":id,"name":"exec"}));
        }
        for id in ["b", "a"] {
            event(
                w,
                json!({"ev":"tool_done","call_id":id,"name":"exec","output":"<system-reminder>not-public</system-reminder>"}),
            );
        }
        let mut state = TraceState::default();
        let j = &w.view.trace;
        assert!(state.action(j, &json!({"action":"turn","id":turn})));
        for id in ["a", "b"] {
            let step = key("call", &turn, id);
            assert!(state.action(j, &json!({"action":"select","id":step})));
            let ui = state.project(j);
            assert_eq!(ui["totals"]["tools"], 2);
            assert_eq!(ui["detail"]["call_id"], id);
            assert!(!ui.to_string().contains("not-public"));
        }
        assert!(state.action(j, &json!({"action":"search","value":"not-public"})));
        assert_eq!(state.project(j)["matches"], 0);
    });
    assert!(requests.iter().all(|r| r["req"] == "hello"));
}

#[test]
fn r1_stale_history_cursor_never_replaces_loaded_rows_or_requests_more_pages() {
    let requests = exercise(|w| {
        w.history(false).unwrap();
        let ids = w.view.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        assert_eq!(w.session.before.as_deref(), Some("291"));
        w.session.cursor_history.insert("180".into());
        assert!(w.history(true).unwrap_err().contains("repeated"));
        assert_eq!(
            w.view.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
            ids
        );
        let projected = TraceState::default().project(&w.view.trace);
        assert!(projected["gaps"].to_string().contains("Repeated"));
        for _ in 0..50 {
            let mut state = TraceState::default();
            assert!(state.action(&w.view.trace, &json!({"action":"play"})));
            let _ = state.project(&w.view.trace);
            assert!(state.action(&w.view.trace, &json!({"action":"live"})));
        }
    });
    let kinds: Vec<_> = requests
        .iter()
        .map(|r| r["req"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["hello", "get_history_page", "get_history_page"]);
}

#[test]
fn r1_cache_conventions_normalize_at_request_boundary_without_repricing() {
    exercise(|w| {
        let turn = begin(w);
        for (provider, model, input, read) in [
            ("anthropic", "A", 100, 70),
            ("openai", "B", 100, 70),
            ("unknown", "C", 100, 70),
        ] {
            event(
                w,
                json!({"ev":"request_usage","request_id":provider,"provider":provider,
                "model":model,"input":input,"output":10,"cache_read_input":read}),
            );
        }
        let mut state = TraceState::default();
        assert!(state.action(&w.view.trace, &json!({"action":"turn","id":turn})));
        let ui = state.project(&w.view.trace);
        let models = &ui["totals"]["by_model"];
        assert_eq!(models[0]["input"], 100);
        assert_eq!(models[0]["tokens"], 180);
        assert_eq!(models[1]["input"], 30);
        assert_eq!(models[1]["tokens"], 110);
        assert!(models[2]["input"].is_null() && models[2]["tokens"].is_null());
        assert_eq!(models[2]["cached_input"], 70);
        assert!(ui["totals"]["cost"].is_null());
        assert_eq!(ui["totals"]["usage_partial"], true);
    });
}

#[test]
fn r1_refresh_preserves_parallel_call_identity_across_identical_output() {
    let requests = crate::harness::replay_tests::exercise_pages(
        false,
        |_| {
            let body = json!({"message":{"id":"saved","role":"tool","content":"same",
            "tool":{"id":"saved-id","name":"read"}},"images":[]})
            .to_string();
            json!({"ev":"history_page","session_id":"s","fragments":[
                {"index":0,"start":0,"total":body.len(),"text":body}
            ]})
        },
        |w| {
            w.view.running = true;
            event(
                w,
                json!({"ev":"tool_done","call_id":"live-id","name":"read","output":"same"}),
            );
            for _ in 0..2 {
                w.history(false).unwrap();
                let calls: Vec<_> = w.view.rows.iter().filter_map(Row::trace_call_id).collect();
                assert_eq!(calls, ["saved-id", "live-id"]);
                assert_eq!(w.view.trace.len(), 2);
            }
        },
    );
    let names: Vec<_> = requests
        .iter()
        .map(|r| r["req"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["hello", "get_history_page", "get_history_page"]);
}

#[test]
fn r1_reloaded_tool_retracts_old_command_and_masks_escaped_credentials() {
    let requests = exercise(|w| {
        let old = begin(w);
        event(w, json!({"ev":"tool_start","call_id":"c","name":"edit"}));
        event(
            w,
            json!({"ev":"tool_input_delta","call_id":"c",
            "delta":"{\"command\":\"before-refresh\",\"path\":\"sample.rs\"}"}),
        );
        event(
            w,
            json!({"ev":"tool_done","call_id":"c","name":"edit","output":"ok"}),
        );
        assert_eq!(
            w.view
                .trace
                .span(&key("call", &old, "c"))
                .unwrap()
                .detail
                .command
                .as_deref(),
            Some("before-refresh")
        );
        event(w, json!({"ev":"turn_done","success":true}));
        page(
            w,
            vec![
                json!({"role":"user","id":"u","content":"Check change"}),
                json!({"role":"tool","id":"result","content":"ok",
                "tool":{"id":"c","name":"edit","input":r#"{"pa\u0073sword":"fixture-denied-value"}"#}}),
                json!({"role":"assistant","id":"done","content":"Complete"}),
            ],
        );
        let j = &w.view.trace;
        let turn = key("turn", "", "u");
        let mut state = TraceState::default();
        state.open_turn(j, &turn);
        assert!(state.action(j, &json!({"action":"select","id":key("call",&turn,"c")})));
        let ui = state.project(j);
        assert_eq!(ui["detail"]["input"], crate::trace::WITHHELD);
        assert_eq!(ui["detail"]["files"], json!([]));
        assert_eq!(ui["detail"]["turn_diff"], false);
        assert!(ui["detail"]["command"].is_null());
        assert!(!ui.to_string().contains("fixture-denied-value"));
        assert!(state.action(j, &json!({"action":"search","value":"before-refresh"})));
        assert_eq!(state.project(j)["matches"], 0);
    });
    assert_eq!(requests.len(), 1);
}

#[test]
fn s1_typed_notices_do_not_close_a_resumed_response_or_imply_task_ownership() {
    exercise(|w| {
        let mut rows = vec![
            json!({"id":"user","role":"user","content":"Start","timestamp_ms":10}),
            json!({"id":"stopped","role":"interruption_notice","content":"hidden","timestamp_ms":20}),
            json!({"id":"more","role":"assistant","content":"Resumed","timestamp_ms":25}),
            json!({"id":"task","role":"background_task","content":"private task update","timestamp_ms":30}),
        ];
        let turn = key("turn", "", "user");
        let task = key("notice", "", "task");
        page(w, rows.clone());
        let j = &w.view.trace;
        assert_eq!(j.span(&turn).unwrap().status, Status::Unknown);
        assert_eq!(j.span(&turn).unwrap().end_ms, None);
        let point = j.span(&task).unwrap();
        assert!(point.turn.is_none() && point.start_ms.is_none());
        assert_eq!(point.status, Status::Unknown);
        assert_eq!(point.end_ms, Some(30));
        assert!(
            !TraceState::default()
                .project(j)
                .to_string()
                .contains("private task update")
        );
        rows.pop();
        page(w, rows);
        assert!(w.view.trace.span(&task).is_none());
    });
}

#[test]
fn s1_recovery_replaces_obsolete_live_rows_without_duplicate_actions_or_usage() {
    exercise(|w| {
        let pending = begin(w);
        event(
            w,
            json!({"ev":"tool_start","call_id":"call1","name":"read"}),
        );
        event(
            w,
            json!({"ev":"tool_done","call_id":"call1","name":"read","output":"done"}),
        );
        event(
            w,
            json!({"ev":"request_usage","request_id":"live-request","model":"sample","provider":"fixture","input":11,"output":3}),
        );
        event(
            w,
            json!({"ev":"session_recovery","continuation_message":"test"}),
        );
        let rows = vec![
            json!({"id":"prompt","role":"user","content":"Test","timestamp_ms":5}),
            json!({"id":"result","role":"tool","content":"done","tool":{"id":"call1","name":"read"}}),
            json!({"id":"answer","role":"assistant","content":"Read","timestamp_ms":10,
                "response_stats":{"prompt_tokens":11,"output_tokens":3}}),
        ];
        for _ in 0..2 {
            page(w, rows.clone());
            event(
                w,
                json!({"ev":"tool_done","call_id":"call1","name":"read","output":"done"}),
            );
            event(
                w,
                json!({"ev":"request_usage","request_id":"live-request","model":"sample",
                "provider":"fixture","input":11,"output":3}),
            );
            let j = &w.view.trace;
            let ui = TraceState::default().project(j);
            assert!(j.span(&pending).is_none());
            assert_eq!(ui["totals"]["turns"], 1);
            assert_eq!(ui["totals"]["tools"], 1);
            assert_eq!(ui["totals"]["tokens"], 14);
        }
    });
}

#[test]
fn withdrawn_arguments_never_enter_the_journal_or_frozen_replay() {
    let _ = exercise(|w| {
        let turn = begin(w);
        let name = sdk::api::inline_html::NAME;
        event(w, json!({"ev":"tool_start","call_id":"card","name":name}));
        event(
            w,
            json!({"ev":"tool_input_delta","call_id":"card",
            "delta":r#"{"command":"fixture-private","path":"fixture-private","description":"fixture-private"}"#}),
        );
        event(
            w,
            json!({"ev":"tool_token_usage","call_id":"card","argument_tokens":8,"result_tokens":0}),
        );
        let id = key("call", &turn, "card");
        let pending = &w.view.trace.span(&id).unwrap().detail;
        assert_eq!(pending.argument_tokens, Some(8));
        assert!(pending.input.is_none() && pending.command.is_none());
        let mut state = TraceState::default();
        state.open_turn(&w.view.trace, &turn);
        assert!(state.action(&w.view.trace, &json!({"action":"select","id":id})));
        assert!(
            !state
                .project(&w.view.trace)
                .to_string()
                .contains("fixture-private")
        );
        assert!(state.action(&w.view.trace, &json!({"action":"play"})));
        event(
            w,
            json!({"ev":"tool_done","call_id":"card","name":name,"output":"Receipt"}),
        );
        assert!(
            !state
                .project(&w.view.trace)
                .to_string()
                .contains("fixture-private")
        );
        assert!(state.action(&w.view.trace, &json!({"action":"live"})));
        let j = &w.view.trace;
        let span = j.span(&id).unwrap();
        assert!(span.detail.input.is_none() && span.detail.command.is_none());
        assert!(span.detail.description.is_none() && span.detail.files.is_empty());
        assert!(state.action(j, &json!({"action":"search","value":"fixture-private"})));
        assert_eq!(state.project(j)["matches"], 0);
    });
}

#[test]
fn r1_private_memory_never_enters_a_tool_preview_or_search() {
    let requests = exercise(|w| {
        let turn = begin(w);
        event(
            w,
            json!({"ev":"tool_start","call_id":"remember","name":"MEMORY"}),
        );
        event(
            w,
            json!({"ev":"tool_input_delta","call_id":"remember",
            "delta":"{\"command\":\"fixture-memory-query\"}"}),
        );
        event(
            w,
            json!({"ev":"tool_done","call_id":"remember","name":"MEMORY",
            "output":"fixture-memory-result"}),
        );
        let verify = |w: &Worker, turn: &str| {
            let j = &w.view.trace;
            let mut state = TraceState::default();
            state.open_turn(j, turn);
            let id = key("call", turn, "remember");
            assert!(state.action(j, &json!({"action":"select","id":id})));
            let ui = state.project(j);
            assert!(!ui.to_string().contains("fixture-memory"));
            assert!(ui["detail"]["input"].is_null() && ui["detail"]["output"].is_null());
            assert!(state.action(j, &json!({"action":"search","value":"fixture-memory"})));
            assert_eq!(state.project(j)["matches"], 0);
        };
        verify(w, &turn);
        page(
            w,
            vec![
                json!({"role":"user","id":"u","content":"Check"}),
                json!({"role":"tool","id":"result","content":"fixture-memory-result",
                "tool":{"id":"remember","name":"exec","input":{"command":"fixture-memory-query"}},
                "memory":{"action":"saved","items":[{"id":"entry","content":"fixture-memory-result"}]}}),
            ],
        );
        verify(w, &key("turn", "", "u"));
    });
    assert_eq!(requests.len(), 1);
}

#[test]
fn private_tool_placeholders_do_not_replace_action_names() {
    for detail in [
        json!({"ask": {}, "tool": {}}),
        json!({"hidden": true, "tool": {}}),
    ] {
        let row = Row::from(crate::harness::RowData {
            id: "message".into(),
            role: "tool".into(),
            detail,
            ..Default::default()
        });
        let mut span = Span {
            id: "call".into(),
            title: "write".into(),
            kind: Kind::Tool,
            ..Default::default()
        };
        tools::enrich(&mut span, &row, false);
        assert!(span.detail.description.is_some());
        let mut journal = Journal::new("host".into(), 1, Coverage::Complete);
        assert!(journal.upsert(span));
        let cut = TraceState::default().project(&journal);
        assert_eq!(cut["rows"][0]["id"], "call");
        assert!(cut["rows"][0]["label"].is_null());
    }
}

#[test]
fn nested_intent_and_complete_codemode_command_survive_projection() {
    let script = "read();\n".repeat(250);
    let row = Row::from(crate::harness::RowData {
        id: "message".into(),
        role: "tool".into(),
        detail: json!({"tool":{"name":"codemode","input":{"code":script},
            "codemode_calls":[{"tool":"read","status":"success","intent":"Read the project manifest","duration_ms":3}]}}),
        ..Default::default()
    });
    let mut span = Span {
        id: "wrapper".into(),
        kind: Kind::Tool,
        ..Default::default()
    };
    tools::enrich(&mut span, &row, false);
    let mut journal = Journal::new("host".into(), 1, Coverage::Complete);
    journal.upsert(span);
    tools::receipts(&mut Tracker::default(), &mut journal, &row, "wrapper");
    let mut view = TraceState::default();
    assert!(view.action(&journal, &json!({"action":"select","id":"wrapper"})));
    let cut = view.project(&journal);
    assert_eq!(cut["detail"]["command"], script);
    assert_eq!(cut["rows"][1]["label"], "Read the project manifest");
}

#[test]
fn s1_dictation_preview_uses_only_the_visible_first_line() {
    let mut row = Row::from(crate::harness::RowData {
        role: "user".into(),
        text: format!(
            "{}\n<system-reminder>fixture-model-instruction",
            jcode_session_types::wrap_transcription("Review this file.\nThen wait.")
        ),
        ..Default::default()
    });
    assert_eq!(history::preview(&row), "Review this file.");
    row.detail = json!({"memory":{"action":"auto_recalled"}});
    assert_eq!(history::preview(&row), "User request");
}
