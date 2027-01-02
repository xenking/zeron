//! Drive the pinned SDK over an isolated Unix peer. The peer has no input,
//! automation, network, credentials, or real computer-control implementation.
#[path = "decision_draft_tests.rs"]
mod drafts;
#[path = "decision_file_tests.rs"]
mod files;
#[path = "decision_layout_tests.rs"]
mod layout;

use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
};

fn fixture(local: bool, test: impl FnOnce(&mut Worker)) -> Vec<Value> {
    fixture_with_files(local, false, test)
}

fn fixture_with_files(local: bool, files: bool, test: impl FnOnce(&mut Worker)) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("decisions");
    let listener = UnixListener::bind(&socket).unwrap();
    let peer = thread::spawn(move || {
        let (mut out, _) = listener.accept().unwrap();
        out.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut trace = Vec::new();
        for line in BufReader::new(out.try_clone().unwrap()).lines() {
            let Ok(line) = line else { break };
            let req: Value = serde_json::from_str(&line).unwrap();
            let mut event = match req["req"].as_str().unwrap() {
                "hello" => {
                    let mut caps = vec![
                        "sessions",
                        "routing_v1",
                        "worker_budget_v1",
                        "ask_live_cards",
                        "todo_state",
                    ];
                    caps.push(if files {
                        api::REPLY_ATTACHMENTS_CAPABILITY
                    } else {
                        "ask_response_images"
                    });
                    json!({"ev":"hello_ok","version":1,"server":"decisions","capabilities":caps})
                }
                "reply_with_attachments" if files => json!({"ev":"ok"}),
                "runtime_command" => {
                    json!({"ev":"runtime_command_result","session_id":req["session_id"],
                    "command":req["command"],"data":{"budget":{"tool_calls":{"used":5,"limit":9}}},"message":"Budget updated"})
                }
                "set_spawn_grant" if req["grant"]["rights"]["max_agents"] == 9 => {
                    json!({"ev":"error","code":"permission_denied","message":"Worker cap is four"})
                }
                "ask_response" if req["request_id"] == "invalid" => {
                    json!({"ev":"error","code":"ask_field_invalid","message":"Please revise this field"})
                }
                "ask_response" if req["request_id"] == "stale-card" => {
                    json!({"ev":"error","code":"ask_revision_changed","message":"This card changed. Review it before answering."})
                }
                "ask_response" if req["request_id"] == "closed-card" => {
                    json!({"ev":"error","code":"ask_not_pending","message":"This card is no longer pending."})
                }
                "ask_response" | "set_spawn_grant" | "routing_gate_answer" => json!({"ev":"ok"}),
                "get_routing_view" => {
                    json!({"ev":"routing_view","view":{"mode":"auto","paid":"off",
                    "accounts":[{"id":"expired","kind":"subscription","on_limit":"block"}]}})
                }
                other => panic!("Unexpected operation {other}"),
            };
            event["v"] = json!(1);
            event["reply_to"] = req["id"].clone();
            if req["req"] != "hello" {
                trace.push(req);
            }
            writeln!(out, "{event}").unwrap();
        }
        trace
    });
    let transport = sdk::UnixTransport::connect(&socket).unwrap();
    let client = JcodeClient::connect_with(
        Box::new(transport),
        sdk::ConnectOptions {
            ensure_runtime: false,
            request_timeout: Some(Duration::from_secs(2)),
            ..Default::default()
        },
    )
    .unwrap();
    let mut worker = Worker::new(client, 1, Arc::new(AtomicU64::new(1)), local, false);
    worker.view.session_id = Some("root".into());
    worker.view.local_owner = local;
    test(&mut worker);
    drop(worker);
    peer.join().unwrap()
}

fn event(w: &mut Worker, value: Value) {
    w.event(serde_json::from_value(value).unwrap());
}

fn ask(id: &str, revision: u64) -> Value {
    json!({"ev":"ask_request","session_id":"root","request_id":id,"tool_call_id":format!("call-{id}"),
        "revision":revision,"requester_label":"root > lead > leaf",
        "questions":[{"question":"Choose","options":[{"label":"A"},{"label":"B"}],"allow_other":true}]})
}

fn approval(id: &str, revision: u64, computer: bool) -> Value {
    let mut offer = ask(id, revision);
    offer["kind"] = json!(if computer {
        "computer_use"
    } else {
        "worker_mcp_approval"
    });
    offer["questions"] = if computer {
        json!([{"question":"Request","options":[{"label":"Not now"},{"label":"Deny"},{"label":"Allow for this session"}],
            "approval":{"tool":"computer use","server":"fixture","arguments":{"Session":"Demo","Reason":"Scoped fixture"},
            "choices":["not_now","deny","allow_for_session"]}}])
    } else {
        json!([{"question":"Request","options":[{"label":"Deny"},{"label":"Allow once"}],
            "approval":{"tool":"demo","server":"fixture","worker":"leaf","arguments":{"scope":"test"},
            "choices":["deny","allow_once"]}}])
    };
    offer
}

fn vote(w: &Worker, id: &str, choice: &str) -> Vote {
    let d = w.view.decisions.iter().find(|d| d.id == id).unwrap();
    Vote {
        id: id.into(),
        stamp: d.stamp.clone(),
        revision: d.revision,
        choice: Some(choice.into()),
        ..Default::default()
    }
}

#[test]
fn root_routes_one_answer_per_snapshot_and_never_replays_closed_questions() {
    let trace = fixture(true, |w| {
        let mut other = ask("leaf", 1);
        other["session_id"] = json!("different");
        event(w, other);
        assert!(w.view.decisions.is_empty());
        event(w, ask("leaf", 1));
        assert_eq!(
            w.view.decisions[0].requester.as_deref(),
            Some("root > lead > leaf")
        );
        let stale = vote(w, "ask:leaf", "A");
        event(w, ask("leaf", 2));
        assert!(w.decide(vec![stale]).is_err());
        let current = vote(w, "ask:leaf", "B");
        let duplicate = vote(w, "ask:leaf", "B");
        w.decide(vec![current]).unwrap();
        assert!(w.decide(vec![duplicate]).is_err());
        event(w, ask("leaf", 2));
        assert!(w.view.decisions.is_empty());
        let phase = w.view.status.clone();
        event(w, ask("peer", 1));
        let late = vote(w, "ask:peer", "B");
        event(
            w,
            json!({"ev":"ask_closed","session_id":"root","request_id":"peer",
            "closure":{"outcome":"answered","by":"a second window"}}),
        );
        assert!(w.decide(vec![late]).is_err());
        assert_eq!(w.view.status, phase);
        assert!(
            w.view
                .decision_notice
                .as_deref()
                .is_some_and(|n| n.contains("second window"))
        );
    });
    assert_eq!(trace.len(), 1);
    assert_eq!(trace[0]["session_id"], "root");
    assert_eq!(trace[0]["request_id"], "leaf");
    assert_eq!(trace[0]["response"]["revision"], 2);
    assert_eq!(trace[0]["response"]["answers"][0]["selected"][0], "B");
}

#[test]
fn answer_alerts_show_only_the_message_and_clear_on_the_matching_close() {
    let trace = fixture(true, |w| {
        let close = |w: &mut Worker, id: &str| {
            event(
                w,
                json!({"ev":"ask_closed","session_id":"root","request_id":id,
                    "closure":{"outcome":"answered","by":"another window"}}),
            );
        };
        event(w, ask("stale-card", 1));
        event(w, ask("other", 1));
        w.view.error = w.decide(vec![vote(w, "ask:stale-card", "A")]).err();
        let message = Some("This card changed. Review it before answering.");
        assert_eq!(w.view.error.as_deref(), message);
        assert_eq!(w.view.decisions.len(), 1);
        event(w, ask("stale-card", 2));
        close(w, "other");
        assert_eq!(w.view.error.as_deref(), message);
        assert_eq!(w.view.decisions[0].revision, 2);
        close(w, "stale-card");
        assert!(w.view.error.is_none());

        event(w, ask("closed-card", 1));
        w.view.error = w.decide(vec![vote(w, "ask:closed-card", "A")]).err();
        assert_eq!(
            w.view.error.as_deref(),
            Some("This card is no longer pending.")
        );
        assert!(w.view.decisions.is_empty());

        event(w, ask("invalid", 1));
        w.view.error = w.decide(vec![vote(w, "ask:invalid", "A")]).err();
        assert_eq!(w.view.error.as_deref(), Some("Please revise this field"));
        assert!(!w.view.decisions[0].blocked);
        w.view.error = Some("Transcription interrupted".into());
        close(w, "invalid");
        assert_eq!(w.view.error.as_deref(), Some("Transcription interrupted"));
    });
    assert_eq!(trace.len(), 3);
}

#[test]
fn grouped_approvals_validate_every_revision_before_first_write() {
    let trace = fixture(true, |w| {
        for n in 1..=5 {
            event(w, approval(&n.to_string(), 1, false));
        }
        let votes = |w: &Worker| {
            (1..=5)
                .map(|n| {
                    vote(
                        w,
                        &format!("ask:{n}"),
                        if n % 2 == 1 { "Deny" } else { "Allow once" },
                    )
                })
                .collect::<Vec<_>>()
        };
        let stale = votes(w);
        event(w, approval("4", 2, false));
        assert!(w.decide(stale).is_err());
        let mixed = votes(w);
        w.decide(mixed).unwrap();
        assert!(w.view.decisions.is_empty());
    });
    assert_eq!(trace.len(), 5);
    assert_eq!(trace[3]["response"]["revision"], 2);
    assert_eq!(
        trace[1]["response"]["answers"][0]["selected"][0],
        "Allow once"
    );
    assert_eq!(trace[2]["response"]["answers"][0]["selected"][0], "Deny");
}

#[test]
fn computer_consent_is_local_explicit_single_and_bound_to_the_presenting_connection() {
    let mut previous = None;
    let trace = fixture(true, |w| {
        event(w, approval("mac", 1, true));
        assert!(!w.view.decisions[0].groupable);
        assert!(
            w.decide(vec![vote(w, "ask:mac", "Allow for this session")])
                .is_err()
        );
        let mut confirmed = vote(w, "ask:mac", "Allow for this session");
        confirmed.confirm_computer = true;
        let mut old = vote(w, "ask:mac", "Allow for this session");
        old.confirm_computer = true;
        previous = Some(old);
        w.decide(vec![confirmed]).unwrap();
    });
    assert_eq!(trace.len(), 1);
    assert_eq!(trace[0]["req"], "ask_response");
    assert_eq!(trace[0]["session_id"], "root");
    for local in [true, false] {
        assert!(
            fixture(local, |w| {
                event(w, approval("mac", 1, true));
                assert_eq!(w.view.decisions[0].blocked, !local);
                if let Some(stale) = previous.take() {
                    assert!(w.decide(vec![stale]).is_err());
                }
                if !local {
                    let mut confirmed = vote(w, "ask:mac", "Allow for this session");
                    confirmed.confirm_computer = true;
                    assert!(w.decide(vec![confirmed]).is_err());
                }
                let mut malformed = approval("bad", 1, true);
                malformed["questions"][0]["options"][1]["label"] = json!("Yes");
                event(w, malformed);
                assert!(w.view.decisions.last().unwrap().blocked);
                let mut single = approval("single", 1, true);
                single["questions"][0]["options"] = json!([{"label":"Allow for this session"}]);
                single["questions"][0]["approval"]["choices"] = json!(["allow_for_session"]);
                event(w, single);
                assert!(w.view.decisions.last().unwrap().blocked);
            })
            .is_empty()
        );
    }
}

#[test]
fn surfaces_ask_express_remains_a_validated_ask_response() {
    let trace = fixture(true, |w| {
        let mut request = ask("feedback", 9);
        request["questions"] = json!([]);
        let body = jcode_applet_types::compile_express(
            r#"root = Input("note","Comment",{"field":{"label":"Feedback","required":true}})"#,
        )
        .unwrap();
        request["body"] = json!(body);
        event(w, request);
        assert!(w.view.surfaces.is_empty());
        assert_eq!(w.view.decisions[0].fields[0]["id"], "note");
        let answer = |w: &Worker, fields| Vote {
            choice: None,
            fields: Some(fields),
            ..vote(w, "ask:feedback", "")
        };
        assert!(w.decide(vec![answer(w, BTreeMap::new())]).is_err());
        let fields = [("note".into(), json!("Keep it simple"))].into();
        w.decide(vec![answer(w, fields)]).unwrap();
    });
    assert_eq!(trace.len(), 1);
    assert_eq!(trace[0]["req"], "ask_response");
    assert_eq!(trace[0]["response"]["revision"], 9);
    assert_eq!(trace[0]["response"]["fields"]["note"], "Keep it simple");
}

#[test]
fn native_fields_and_images_are_scoped_to_the_question_and_explicit_answer() {
    let trace = fixture(true, |w| {
        let mut request = ask("form", 7);
        request["questions"] = json!([]);
        request["body"] = json!({"type":"stack","children":[
            {"type":"input","bind":"n","field":{"label":"Count","mode":"number","required":true,"min":1,"max":5}},
            {"type":"toggle","bind":"ok","field":{"label":"Proceed"}},
            {"type":"select","bind":"tag","field":{"label":"Category"},"options":[{"value":"a","label":"Alpha"}]}
        ]});
        event(w, request);
        assert_eq!(w.view.decisions[0].fields.len(), 3);
        let form = |w: &Worker, n: i32| Vote {
            choice: None,
            fields: Some(
                [
                    ("n".into(), json!(n)),
                    ("ok".into(), json!(false)),
                    ("tag".into(), json!("a")),
                ]
                .into(),
            ),
            ..vote(w, "ask:form", "")
        };
        assert!(w.decide(vec![form(w, 0)]).is_err());
        w.decide(vec![form(w, 4)]).unwrap();
        event(w, ask("img", 1));
        let d = w.view.decisions[0].clone();
        let file = tempfile::NamedTempFile::new().unwrap();
        {
            let mut encoder = png::Encoder::new(file.as_file(), 1, 1);
            encoder.set_color(png::ColorType::Grayscale);
            encoder.set_depth(png::BitDepth::Eight);
            let mut image = encoder.write_header().unwrap();
            image.write_image_data(&[127]).unwrap();
            image.finish().unwrap();
        }
        w.answer_image(&d.stamp, 1, Some("B".into()), file.path())
            .unwrap();
        drop(file);
        assert!(w.decide(vec![vote(w, "ask:img", "Removed")]).is_err());
        assert_eq!(w.view.decisions[0].images.len(), 1);
        let mut answer = vote(w, "ask:img", "B");
        answer.comment = "Image note".into();
        w.decide(vec![answer]).unwrap();
        event(w, ask("invalid", 1));
        let before = w.view.decisions[0].stamp.clone();
        assert!(w.decide(vec![vote(w, "ask:invalid", "A")]).is_err());
        assert!(!w.view.decisions[0].blocked);
        assert_eq!(w.view.decisions[0].stamp, before);
    });
    assert_eq!(trace.len(), 3);
    assert_eq!(trace[0]["response"]["fields"]["n"], 4);
    assert_eq!(trace[0]["response"]["fields"]["ok"], false);
    assert_eq!(
        trace[1]["response"]["answers"][0]["comments"]["B"],
        "Image note"
    );
    assert_eq!(
        trace[1]["response"]["answers"][0]["comment_images"]["B"][0][0],
        "image/png"
    );
}

#[test]
fn gate_changes_invalidate_old_routes_and_cancel_drops_only_the_waiting_turn() {
    let trace = fixture(true, |w| {
        let mut gate = json!({"ev":"routing_gate","session_id":"root","gate_id":"gate","reason":"limit",
            "limit":{"account":"alpha","provider":"p","model":"m","used_percent":94},
            "options":[{"kind":"switch","account":"beta","detail":"changed","target":{"model":"m2","provider":"proxy","paid":true,
            "model_choices":[{"route_id":41,"provider":"proxy","model":"m3","api_method":"stream","paid":true}]}}]});
        event(w, gate.clone());
        assert_eq!(w.view.routing["accounts"][0]["id"], "expired");
        let d = &w.view.decisions[0];
        assert!(d.title.contains("alpha") && d.title.contains("94%"));
        assert_eq!(d.choices.len(), 2);
        assert_eq!(d.gate_accounts, ["beta", "alpha"]);
        assert!(d.choices[0].contains("beta") && d.choices[0].contains("paid"));
        let stale = vote(w, "gate:gate", &d.choices[0]);
        gate["options"] = json!([{"kind":"wait_until","resets_at":500}]);
        event(w, gate.clone());
        assert!(w.decide(vec![stale]).is_err());
        let wait = vote(w, "gate:gate", &w.view.decisions[0].choices[0]);
        w.decide(vec![wait]).unwrap();
        gate["wait"] = json!({"recheck_at":300,"resets_at":500});
        event(w, gate);
        let cancel = vote(w, "gate:gate", w.view.decisions[0].choices.last().unwrap());
        w.decide(vec![cancel]).unwrap();
        event(
            w,
            json!({"ev":"routing_gate","session_id":"root","gate_id":"second","reason":"limit",
            "options":[{"kind":"switch","account":"beta","detail":"Alternate","target":{"model":"m2","provider":"proxy","paid":true,
            "model_choices":[{"route_id":41,"provider":"proxy","model":"m3","api_method":"stream","paid":true}]}}]}),
        );
        let invalid = vote(w, "gate:second", "1. Switch to beta · Alternate");
        assert!(w.decide(vec![invalid]).is_err());
        let choice = &w
            .view
            .decisions
            .iter()
            .find(|d| d.id == "gate:second")
            .unwrap()
            .choices[0];
        let explicit = vote(w, "gate:second", choice);
        w.decide(vec![explicit]).unwrap();
    });
    assert_eq!(trace[0]["req"], "get_routing_view");
    let trace = &trace[1..];
    assert_eq!(trace.len(), 3);
    assert_eq!(trace[0]["choice"]["kind"], "wait");
    assert_eq!(trace[1]["choice"]["kind"], "cancel");
    assert_eq!(
        trace[2]["choice"],
        json!({"kind":"switch_model","route_id":41})
    );
    assert!(trace.iter().all(|r| r["req"] == "routing_gate_answer"));
}

#[test]
fn live_and_restored_decisions_render_the_same_outcome() {
    let trace = fixture(true, |w| {
        for (id, outcome, expected) in [
            ("decline", json!({"response":{}}), "Declined"),
            (
                "withdraw",
                json!({"response":{},"withdrawal_reason":"Stopped"}),
                "Withdrawn · Stopped",
            ),
            (
                "answer",
                json!({"response":{"answers":[{"selected":["A"]}]},"answered_by":"another window"}),
                "Answered · another window",
            ),
        ] {
            let mut record = outcome;
            let req = ask(id, 1);
            record["questions"] = req["questions"].clone();
            event(w, req);
            event(
                w,
                json!({"ev":"ask_settled","session_id":"root","tool_call_id":format!("call-{id}"),"record":record}),
            );
            assert!(w.view.decisions.is_empty());
            let live = w.view.decision_notice.as_ref().unwrap().clone();
            assert!(live.starts_with(expected));
            let row = w.saved(
                serde_json::from_value(json!({"role":"system","content":"old","ask":record}))
                    .unwrap(),
            );
            assert_eq!(row.text, live);
        }
    });
    assert!(trace.is_empty());
}

#[test]
fn grant_and_budget_requests_require_owner_and_correct_target() {
    for local in [true, false] {
        let trace = fixture(local, |w| {
            event(
                w,
                json!({"ev":"swarm_status","session_id":"root","updated_at_unix_ms":1,
                "members":[{"session_id":"lead","parent_session_id":"root","status":"running"},
                    {"session_id":"leaf","parent_session_id":"lead","status":"waiting"}]}),
            );
            let version = w.view.swarm_version.clone();
            let values = |n: &str| [n, "0", "10", "60", "route", "profile"].map(str::to_owned);
            assert!(w.set_grant("leaf", "incorrect", values("2")).is_err());
            assert!(w.set_grant("other", &version, values("2")).is_err());
            assert!(w.worker_budget("leaf", Some((1, 0, 0))).is_err());
            assert!(w.set_grant("leaf", &version, values("9")).is_err());
            assert_eq!(w.set_grant("leaf", &version, values("2")).is_ok(), local);
            w.view.session_id = Some("leaf".into());
            assert_eq!(w.worker_budget("leaf", Some((4, 0, 1))).is_ok(), local);
            w.view.read_only = true;
            assert!(w.worker_budget("leaf", Some((1, 1, 0))).is_err());
            assert!(w.set_grant("leaf", &version, values("3")).is_err());
        });
        if local {
            assert_eq!(trace.len(), 3);
            assert_eq!(trace[1]["req"], "set_spawn_grant");
            assert_eq!(trace[1]["session_id"], "root");
            assert_eq!(trace[1]["target_session_id"], "leaf");
            assert_eq!(trace[2]["session_id"], "leaf");
            assert_eq!(
                trace[2]["args"],
                json!(["extend", "tool_calls=4", "requests=1"])
            );
        } else {
            assert!(trace.is_empty());
        }
    }
}

pub(in crate::harness) mod native {
    use super::*;
    use crate::{desktop::Desktop, profile::Store};
    use std::{cell::RefCell, rc::Rc};
    use zgx_script::{ScriptHost, Value as Lua, testing::TestApp};

    pub(in crate::harness) fn window(
        test: impl FnOnce(&mut TestApp, &mut Value, Rc<RefCell<Vec<Value>>>),
    ) {
        let temp = tempfile::tempdir().unwrap();
        let mut state = Desktop::new(Store::open(temp.path().join("profile")).unwrap())
            .unwrap()
            .state();
        let trace = Rc::new(RefCell::new(Vec::new()));
        let sent = trace.clone();
        let mut app = TestApp::new(|rt| {
            let host = ScriptHost::new(
                rt,
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui/app.luau"),
            );
            host.shared("window", "main");
            host.shared("platform", "macos");
            host.shared("jcode", true);
            crate::shell_services(&host);
            host.shared("astra", Lua::from_json(&state.to_string()).unwrap());
            host.action("astra", move |v| {
                sent.borrow_mut()
                    .push(serde_json::from_str(&v.to_json()).unwrap());
            });
            host.window_size(rt.signal((1320., 846.)));
            host
        });
        app.ui.scene.borrow_mut().resize(1320., 846.);
        crate::desktop::voice_editor::install(&app.host, &app.ui);
        app.frames(8);
        state["j"]["session_id"] = json!("root");
        state["j"]["online"] = json!(true);
        state["j"]["local_owner"] = json!(true);
        state["j"]["catalog"] =
            json!([{"id":"root","title":"Team","status":"Running","working_dir":"/workspace"}]);
        state["j"]["rows"] = json!([{"id":"one","role":"user","text":"Run the test"}]);
        publish(&mut app, &state);
        test(&mut app, &mut state, trace);
        assert_eq!(app.error(), None);
    }
    pub(in crate::harness) fn publish(app: &mut TestApp, state: &Value) {
        app.host
            .shared("astra", Lua::Nil)
            .set(Lua::from_json(&state.to_string()).unwrap());
        app.frames(10);
        assert_eq!(app.error(), None);
    }

    #[test]
    fn reconnect_restores_only_the_current_question_without_replaying_an_answer() {
        window(|app, state, trace| {
            let mut card = json!({"owner":"root","source":"1-3","stamp":"before","kind":"question",
                "id":"ask:q","revision":2,"title":"Choose a target","blocked":false,"groupable":false,
                "questions":[],"choices":[],"images":[],
                "fields":[{"id":"target","label":"Target","kind":"text","required":true},
                          {"id":"count","label":"Count","kind":"number","initial":1}]});
            state["bookmark_key"] = json!("test-host:root");
            state["j"]["host_id"] = json!("test-host");
            state["token"] = card["source"].clone();
            state["j"]["decisions"] = json!([card]);
            publish(app, state);
            app.fill("#decision-before-target", "Draft target");
            app.fill("#decision-before-count", "42");
            app.frames(3);
            state["j"]["online"] = json!(false);
            state["j"]["session_id"] = Value::Null;
            state["j"]["decisions"] = json!([]);
            publish(app, state);
            assert!(!app.tree().contains("Draft target"));

            card["stamp"] = json!("after");
            card["source"] = json!("1-6");
            state["token"] = card["source"].clone();
            state["j"]["online"] = json!(true);
            state["j"]["session_id"] = json!("root");
            // The session snapshot can arrive before the pending ask event.
            publish(app, state);
            assert!(!app.tree().contains("Draft target"));
            state["j"]["decisions"] = json!([card]);
            publish(app, state);
            assert!(app.tree().contains("Draft target"));
            assert!(!trace.borrow().iter().any(|v| v["op"] == "decision"));
            app.click("#submit-after");
            app.frames(3);
            let calls = trace.borrow();
            let mut sent = calls.iter().filter(|v| v["op"] == "decision");
            let request = sent.next().unwrap();
            assert!(sent.next().is_none());
            assert_eq!(request["token"], "1-6");
            assert_eq!(request["arg"]["source"], "1-6");
            let vote = &request["arg"]["votes"][0];
            assert_eq!(vote["stamp"], "after");
            assert_eq!(vote["fields"], json!({"target":"Draft target","count":42}));
            drop(calls);

            state["j"]["decisions"] = json!([]);
            publish(app, state);
            card["stamp"] = json!("reused");
            state["j"]["decisions"] = json!([card]);
            publish(app, state);
            assert!(!app.tree().contains("Draft target"));
            app.fill("#decision-reused-target", "Another draft");
            app.frames(3);
            card["revision"] = json!(3);
            card["stamp"] = json!("revised");
            state["j"]["decisions"] = json!([card]);
            publish(app, state);
            assert!(!app.tree().contains("Another draft"));

            // Even a faulty peer reusing both ID and revision must not get
            // another prompt's text, nor may another host with matching IDs.
            app.fill("#decision-revised-target", "Private target");
            app.frames(3);
            card["stamp"] = json!("changed");
            card["title"] = json!("A different question");
            card["source"] = json!("1-7");
            state["token"] = card["source"].clone();
            state["j"]["decisions"] = json!([card]);
            publish(app, state);
            assert!(!app.tree().contains("Private target"));
            app.fill("#decision-changed-target", "Host specific");
            app.frames(3);
            card["stamp"] = json!("other");
            card["source"] = json!("1-8");
            state["token"] = card["source"].clone();
            state["j"]["host_id"] = json!("new-host");
            state["j"]["decisions"] = json!([card]);
            publish(app, state);
            assert!(app.tree().contains("A different question"));
            assert!(!app.tree().contains("Host specific"));
        });
    }

    #[test]
    fn visible_child_form_preserves_input_until_ack_and_sends_to_child_only() {
        window(|app, state, trace| {
            let mut card = json!({"owner":"leaf","source":"leaf-3","stamp":"present","kind":"question",
                "id":"ask:q","revision":2,"requester":"Team > Lead > Analyst","title":"Select a target",
                "blocked":false,"groupable":false,"questions":[],"choices":[],"images":[],
                "fields":[{"id":"target","label":"Target","kind":"text","required":true}]});
            state["j"]["decisions"] = json!([card]);
            publish(app, state);
            assert!(app.tree().contains("Analyst"));
            app.fill("#decision-present-target", "First value");
            app.click("#submit-present");
            app.frames(3);
            let sent = trace
                .borrow()
                .iter()
                .find(|v| v["op"] == "decision")
                .unwrap()
                .clone();
            assert_eq!(sent["arg"]["source"], "leaf-3");
            assert_eq!(sent["arg"]["votes"][0]["fields"]["target"], "First value");
            assert!(serde_json::from_value::<Command>(sent["arg"].clone()).is_ok());
            card["issue"] = json!("Invalid answer");
            state["j"]["decisions"] = json!([card]);
            publish(app, state);
            assert!(app.tree().contains("First value"));
            state["j"]["decisions"] = json!([]);
            publish(app, state);
            assert!(!app.tree().contains("First value"));
        });
    }

    #[test]
    fn incoming_permission_never_captures_a_typing_keystroke() {
        window(|app, state, trace| {
            app.fill("#draft", "Keep typing");
            let editor = app.ui.input.focused().unwrap();
            state["j"]["decisions"] = json!([{"owner":"root","source":"root-1","stamp":"p",
                "kind":"mcp_approval","id":"ask:p","revision":1,"requester":"Team","title":"Use a tool",
                "blocked":false,"groupable":false,"questions":[],"images":[],"fields":[],
                "choices":["Allow once","Deny"]}]);
            publish(app, state);
            assert!(app.find("#choice-1").is_some());
            assert_eq!(app.ui.input.focused(), Some(editor));
            app.keys("Space");
            app.frames(4);
            assert!(!trace.borrow().iter().any(|v| v["op"] == "decision"));
            app.click("#choice-2");
            app.frames(4);
            let trace = trace.borrow();
            let votes: Vec<_> = trace.iter().filter(|v| v["op"] == "decision").collect();
            assert_eq!(votes.len(), 1);
            assert_eq!(votes[0]["arg"]["votes"][0]["choice"], "Deny");
        });
    }

    #[test]
    fn keyboard_routing_gate_selects_the_specific_offered_choice() {
        window(|app, state, trace| {
            state["j"]["decisions"] = json!([{"owner":"root","source":"root-1","stamp":"g",
                "kind":"routing","id":"gate:g","revision":1,"requester":"Team","title":"Quota exhausted",
                "blocked":false,"groupable":false,"questions":[],"images":[],"fields":[],
                "choices":["Wait for reset","Cancel this turn"]}]);
            publish(app, state);
            assert!(app.tree().contains("Wait for reset"));
            let choice = app.find("#choice-1").unwrap();
            assert_ne!(app.ui.input.focused(), Some(choice));
            assert!(app.ui.input.focus(&app.ui.scene, Some(choice)));
            app.keys("ArrowDown");
            app.frames(2);
            app.keys("Enter");
            app.frames(4);
            let sent = trace.borrow();
            let votes: Vec<_> = sent.iter().filter(|v| v["op"] == "decision").collect();
            assert_eq!(votes.len(), 1);
            assert_eq!(votes[0]["arg"]["votes"][0]["choice"], "Cancel this turn");
        });
    }

    #[test]
    fn budget_meter_requires_an_attached_local_owner_and_targets_the_open_worker() {
        window(|app, state, trace| {
            state["j"]["capabilities"] = json!(["worker_budget_v1"]);
            state["j"]["worker_budget"] =
                json!({"tool_calls":{"used":10,"limit":10},"requests":{"used":4,"limit":8}});
            publish(app, state);
            assert!(app.host.run_command("workers"));
            app.frames(8);
            let lines = app.texts().join("\n");
            assert!(
                lines.contains("Limit reached")
                    && lines.contains("10 / 10")
                    && lines.contains("4 / 8"),
                "{lines}"
            );
            app.fill("#extra-worker-calls", "99");
            state["token"] = json!("second-tab");
            state["j"]["session_id"] = json!("worker-2");
            publish(app, state);
            app.click("#refresh-worker-budget");
            app.frames(4);
            assert!(
                trace.borrow().iter().any(
                    |v| v["arg"]["kind"] == "worker_budget" && v["arg"]["target"] == "worker-2"
                )
            );
            app.click("#extend-worker-budget");
            app.frames(4);
            assert!(
                !trace
                    .borrow()
                    .iter()
                    .any(|v| v["arg"]["kind"] == "extend_worker")
            );
            assert!(app.texts().join(" ").contains("Enter an amount to add."));
            app.fill("#extra-worker-calls", "2");
            app.fill("#extra-worker-seconds", "120");
            app.frames(4);
            assert!(!app.texts().join(" ").contains("Enter an amount to add."));
            crate::ui_tests::capture(app, "worker-budget", 1320, 846);
            app.click("#extend-worker-budget");
            app.frames(4);
            let sent = trace.borrow();
            let request = sent
                .iter()
                .find(|v| v["arg"]["kind"] == "extend_worker")
                .unwrap();
            assert_eq!(request["arg"]["calls"], 2);
            assert_eq!(request["arg"]["target"], "worker-2");
            assert_eq!(request["arg"]["seconds"], 120);
            assert_eq!(request["arg"]["requests"], 0);
            assert!(serde_json::from_value::<Command>(request["arg"].clone()).is_ok());
            drop(sent);
            state["j"]["local_owner"] = json!(false);
            publish(app, state);
            assert!(!app.tree().contains("Extend limits"));
        });
    }

    #[test]
    fn active_work_counts_follow_live_updates_and_edited_grants_survive_rejection() {
        window(|app, state, trace| {
            state["j"]["swarm_version"] = json!("version-one");
            state["j"]["workers"] = json!([
                {"session_id":"lead","parent_session_id":"root","agent_label":"Lead","working_dir":"/another","status":"running"},
                {"session_id":"leaf","parent_session_id":"lead","agent_label":"Analyst","status":"waiting",
                  "spawn_grant":{"spawn":{"max_agents":2,"depth":1},"limits":{"tool_calls":4}}}
            ]);
            state["j"]["catalog"].as_array_mut().unwrap().push(json!({"id":"leaf","title":"Analyst","parent_id":"lead","status":"Waiting","working_dir":"/another",
                "worker":{"effort":"medium","phase":"review","input_tokens":5,"output_tokens":7}}));
            state["j"]["todos"] = json!({"todos":[{"id":"q","content":"Audit draft","status":"pending","stage":2,
                "group":"review","assigned_to":"leaf"}]});
            state["j"]["background"] =
                json!({"tasks":[{"task_id":"t","label":"Compile","status":"running"}]});
            publish(app, state);
            assert!(app.host.run_command("workers"));
            app.frames(10);
            assert_eq!(app.error(), None);
            assert!(app.tree().contains("Team › Lead › Analyst"));
            let workers = app.texts().join("\n");
            assert!(
                workers.contains("waiting · review · Effort · medium · 5 in · 7 out")
                    && workers.contains("2 agents · depth 1 · 4 calls"),
                "{workers}"
            );
            assert!(app.tree().contains("Compile"));
            app.click(r#"role:button "Pin tasks""#);
            app.frames(4);
            assert!(app.tree().contains("Phase 2 · review · leaf"));
            app.click(r#"role:button "Unpin tasks""#);
            app.frames(4);
            app.click("#work-background-tasks");
            app.frames(5);
            assert!(!app.tree().contains("Compile") && app.tree().contains("Analyst"));
            app.click("#grant-lead");
            app.frames(5);
            app.fill("#limit-1", "9");
            app.click("#apply-worker-grant");
            app.frames(5);
            let grant = trace
                .borrow()
                .iter()
                .find(|v| v["arg"]["kind"] == "set_grant")
                .unwrap()
                .clone();
            assert_eq!(grant["arg"]["target"], "lead");
            assert_eq!(grant["arg"]["values"][0], "9");
            assert!(serde_json::from_value::<Command>(grant["arg"].clone()).is_ok());
            state["j"]["error"] = json!("Worker cap is four");
            publish(app, state);
            assert!(app.tree().contains("Worker cap is four"));
            app.click("#apply-worker-grant");
            app.frames(4);
            let last = trace
                .borrow()
                .iter()
                .rev()
                .find(|v| v["arg"]["kind"] == "set_grant")
                .unwrap()
                .clone();
            assert_eq!(last["arg"]["values"][0], "9");
            // Close the six-field editor before checking the counts below it.
            app.click("#grant-lead");
            app.frames(4);
            state["j"]["workers"][1]["status"] = json!("completed");
            state["j"]["background"]["tasks"][0]["status"] = json!("completed");
            publish(app, state);
            assert!(
                app.tree().contains("Completed workers") && app.tree().contains("Task history"),
                "{}",
                app.tree()
            );
            assert!(!app.tree().contains("#work-background-tasks"));
            state["j"]["local_owner"] = json!(false);
            publish(app, state);
            assert!(!app.tree().contains("Edit limits") && !app.tree().contains("Apply limits"));
        });
    }
}

#[path = "decision_voice_tests.rs"]
mod voice;

#[path = "decision_window_tests.rs"]
mod answer_window;
