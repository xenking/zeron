//! Contract tests for the actual SDK with a private synthetic peer. No
//! provider, login, account pool, saved history or network service is used.
use super::*;
mod accounts;
mod context_window;
mod menu;
mod persistent;
mod speed;
mod usage;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
};

fn route(account: Option<&str>) -> Command {
    serde_json::from_value(json!({"kind":"route","account":account})).unwrap()
}

fn runtime() -> Value {
    json!({"ev":"runtime_info","session_id":"root","provider":"native","model":"primary","account_label":"serving",
    "auth_method":"api_key","reasoning_effort":"max","speed_mode":"standard","speed_options":[
        {"mode":"standard","availability":"available"},{"mode":"fast","availability":"available"},
        {"mode":"ultrafast","availability":"unavailable","reason":"Not supported on this route"}],
    "routes":[
        {"model":"primary","provider":"proxy","api_method":"proxy","available":true,"detail":"Gateway",
        "account":"proxy:alternate","reasoning_efforts":["low"]},
        {"model":"primary","provider":"native","api_method":"native","available":true,"detail":"Direct",
        "account":"native:serving","reasoning_efforts":["medium","max"],"usage":{"count":10,"last_used_unix_secs":1000000000}},
        {"model":"primary","provider":"native","api_method":"other","available":true,"detail":"Alternate",
        "account":"native:default","reasoning_efforts":["high"]},
        {"model":"claude-5.6","provider":"native","api_method":"native","available":true,"detail":"Default medium",
        "account":"native:serving","reasoning_efforts":["medium","high","max"]},
        {"model":"blocked","provider":"native","api_method":"native","available":false,"detail":"Login expired",
        "account":"native:expired","reasoning_efforts":["max"]}
    ]})
}
fn routing() -> Value {
    json!({"mode":"auto","paid":"off","accounts":[
        {"id":"native:serving","kind":"credits","on_limit":"ask","windows":[
            {"window":"month","unit":"credits","limit":100.0,"used":12.0,"resets_at":4103700000_i64}]},
        {"id":"native:expired","kind":"subscription","on_limit":"block"}
    ],"api_keys":[{"provider":"native","keys":[
        {"account":"native:default","label":"default","source":"stored","active":true,"routed":true,
            "windows":[{"window":"5h","unit":"percent","used":50.0,"resets_at":4103700000_i64}]},
        {"account":"native:serving","label":"serving","source":"stored","active":false,"routed":true,
            "windows":[{"window":"month","unit":"credits","limit":100.0,"used":12.0,"resets_at":4103700000_i64}]}
    ]}]})
}
fn breakdown() -> Value {
    json!({"ev":"context_breakdown","session_id":"root","total_tokens":1000,"limit_tokens":8000,"estimated":false,
        "categories":[{"kind":"conversation","tokens":800},{"kind":"system_prompt","tokens":100}],
        "conversation":{"total_tokens":800,"parts":[{"kind":"user_messages","tokens":300},
            {"kind":"tool_results","tokens":400,"tools":[{"name":"lookup","tokens":350}]}]},
        "action_forecast":{"compact_measurement":{"before_tokens":700,"after_tokens":1000}}})
}
fn stats() -> Value {
    let totals = json!({"requests":2,"input_tokens":10,"output_tokens":9,"cache_read_tokens":15,
        "cache_write_tokens":3,"cache_write_reported_requests":1,"cost_micros":10000,
        "priced_requests":1,"estimated_cost_requests":0,"cache_hit_ratio":0.6});
    json!({"total":totals,"by_session":[{"session_id":"leaf","model":"primary","provider":"native","totals":totals}],
        "by_model":[{"model":"primary","provider":"native","totals":totals}]})
}

fn exercise(run: impl FnOnce(&mut Worker)) -> Vec<Value> {
    exercise_with(|_| None, run)
}

fn exercise_with(
    mut intercept: impl FnMut(&Value) -> Option<Value> + Send + 'static,
    run: impl FnOnce(&mut Worker),
) -> Vec<Value> {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("routes");
    let listener = UnixListener::bind(&path).unwrap();
    let peer = thread::spawn(move || {
        let (mut out, _) = listener.accept().unwrap();
        out.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut trace = Vec::new();
        for line in BufReader::new(out.try_clone().unwrap()).lines() {
            let Ok(line) = line else { break };
            let req: Value = serde_json::from_str(&line).unwrap();
            let mut reply = if let Some(reply) = intercept(&req) {
                reply
            } else {
                match req["req"].as_str().unwrap() {
                    "hello" => json!({"ev":"hello_ok","version":1,"server":"test","capabilities":[
                    "sessions","routing_v1","runtime_info","queued_model_switch_v1","runtime_commands",
                    "usage_stats","session_context_breakdown","session_shake_tools","draft_model_catalog"]}),
                    "list_draft_models" => {
                        json!({"ev":"draft_models","current":"primary","routes":[
                            {"model":"primary","provider":"native","api_method":"native","available":true,
                            "detail":"Direct","reasoning_efforts":["medium","max"],
                            "speed_options":[{"mode":"standard","availability":"available"},
                                {"mode":"fast","availability":"available"}]},
                            {"model":"deferred","provider":"native","api_method":"native","available":true,
                            "detail":"Queued"},
                            {"model":"blocked","provider":"native","api_method":"native","available":false,
                            "detail":"Unavailable"}
                        ]})
                    }
                    "create_session" => json!({"ev":"attached","session":{"session_id":"root",
                    "working_dir":req["working_dir"],"status":"idle"}}),
                    "send_message" => {
                        trace.push(req);
                        continue;
                    }
                    "list_models" => {
                        json!({"ev":"models","session_id":"root","models":["primary","claude-5.6","blocked"],"current":"primary"})
                    }
                    "list_sessions" => json!({"ev":"sessions","sessions":[],"workers":{}}),
                    "ping" => json!({"ev":"pong"}),
                    "get_runtime_info" => runtime(),
                    "get_routing_view" => json!({"ev":"routing_view","view":routing()}),
                    "routing_intent" => {
                        json!({"ev":"routing_status","text":"Pinned for this session"})
                    }
                    "set_model" if req["model"] == "primary" => {
                        json!({"ev":"model_switch","session_id":"root","model":"primary","state":"applied"})
                    }
                    "set_model" => {
                        json!({"ev":"model_switch","session_id":"root","model":req["model"],"state":"queued"})
                    }
                    "cancel_pending_model" | "set_reasoning_effort" => json!({"ev":"ok"}),
                    "set_speed_mode" => {
                        json!({"ev":"speed_mode_changed","session_id":"root","speed_mode":req["speed_mode"],"speed_options":[]})
                    }
                    "session_context_breakdown" => breakdown(),
                    "set_compaction_threshold" => {
                        json!({"ev":"compaction_threshold_changed","session_id":"root","effective_threshold":6000})
                    }
                    "compact" => {
                        json!({"ev":"compacted","session_id":"root","message":"Scheduled"})
                    }
                    "session_shake_tools" => {
                        let stats = json!({"outputs_elided":3,"estimated_tokens_saved":100});
                        let result = if req["action"]["kind"] == "preview" {
                            json!({"kind":"preview","confirmation":"approved","cache_at_risk":true,"stats":stats})
                        } else {
                            json!({"kind":"applied","stats":stats,"measurement":{"before_tokens":1000,"after_tokens":935}})
                        };
                        json!({"ev":"shake_tools","session_id":"root","result":result})
                    }
                    "get_usage_stats" => json!({"ev":"usage_stats","stats":stats()}),
                    other => panic!("Unexpected request: {other}"),
                }
            };
            reply["v"] = json!(1);
            reply["reply_to"] = req["id"].clone();
            if req["req"] != "hello" {
                trace.push(req);
            }
            writeln!(out, "{reply}").unwrap();
        }
        trace
    });
    let client = JcodeClient::connect_with(
        Box::new(sdk::UnixTransport::connect(&path).unwrap()),
        sdk::ConnectOptions {
            ensure_runtime: false,
            request_timeout: Some(Duration::from_secs(2)),
            ..Default::default()
        },
    )
    .unwrap();
    let mut w = Worker::new(client, 1, Arc::new(AtomicU64::new(1)), false, false);
    w.view.session_id = Some("root".into());
    run(&mut w);
    drop(w);
    peer.join().unwrap()
}
fn event(w: &mut Worker, body: Value) {
    w.event(serde_json::from_value(body).unwrap())
}

#[test]
fn saved_draft_reads_its_own_catalog_without_creating_a_session() {
    let trace = exercise(|w| {
        w.view.session_id = None;
        w.view.pending_model = Some("removed".into());
        let (tx, rx) = std::sync::mpsc::channel();
        drop(tx);
        let published = std::cell::RefCell::new(None);
        w.run(rx, &|view| *published.borrow_mut() = Some(view));
        let view = published.into_inner().unwrap();
        assert_eq!(view.pending_model.as_deref(), Some("removed"));
        assert_eq!(view.models, ["primary", "deferred"]);
        assert!(view.session_id.is_none());
    });
    assert_eq!(
        trace
            .iter()
            .map(|r| r["req"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["list_sessions", "list_draft_models"]
    );
}

#[test]
fn serving_key_and_route_effort_never_follow_default_or_proxy() {
    let trace = exercise(|w| {
        w.command(Command::Models).unwrap();
        assert_eq!(w.view.account.as_deref(), Some("serving"));
        assert_eq!(w.view.routing["api_keys"][0]["keys"][0]["label"], "default");
        assert_eq!(w.view.routing["accounts"][0]["windows"][0]["limit"], 100.0);
        assert!(w.view.routing["accounts"][1]["windows"].is_null());
        for e in ["low", "high"] {
            assert!(w.command(Command::Effort { effort: e.into() }).is_err());
        }
        w.command(Command::Effort {
            effort: "medium".into(),
        })
        .unwrap();
        assert!(
            w.command(Command::Speed {
                mode: api::SpeedMode::Ultrafast
            })
            .is_err()
        );
        w.command(Command::Speed {
            mode: api::SpeedMode::Fast,
        })
        .unwrap();
        assert!(
            w.command(Command::SetModel {
                model: "blocked".into()
            })
            .is_err()
        );
        assert!(w.command(route(Some("native:expired"))).is_err());
        assert!(w.command(route(Some("unknown"))).is_err());
        // A route offered only for another model cannot pin this turn.
        w.view.routes.push(
            serde_json::from_value(json!({"model":"other","provider":"native",
            "api_method":"native","account":"native:other","available":true,"detail":"Secondary"}))
            .unwrap(),
        );
        assert!(w.command(route(Some("native:other"))).is_err());
        // This peer has only routing_v1. Its Pin policy also covers children.
        assert!(w.command(route(Some("native:serving"))).is_err());
        assert!(w.command(route(None)).is_err());
        event(
            w,
            json!({"ev":"routing_decision","session_id":"root","account":"native:default",
            "reason":"Window at limit","pending":"proxy:alternate"}),
        );
        assert_eq!(w.view.route_decision["pending"], "proxy:alternate");
        assert_eq!(w.view.account.as_deref(), Some("serving"));
    });
    assert_eq!(
        trace
            .iter()
            .filter(|q| q["req"] == "set_reasoning_effort")
            .count(),
        1
    );
    assert_eq!(
        trace
            .iter()
            .filter(|q| q["req"] == "set_speed_mode")
            .count(),
        1
    );
    assert!(!trace.iter().any(|q| q["req"] == "routing_intent"));
    assert!(trace.iter().all(|q| q["req"] != "set_model"));
}

#[test]
fn observer_cannot_inspect_or_change_accounts() {
    let trace = exercise(|w| {
        w.view.read_only = true;
        for panel in ["routing", "usage", "cache"] {
            assert!(
                w.command(Command::Details {
                    panel: panel.into()
                })
                .is_err()
            );
        }
        assert!(w.command(Command::Models).is_err());
        assert!(w.command(route(None)).is_err());
        event(
            w,
            json!({"ev":"model_info","session_id":"root","model":"primary","account_label":"sensitive"}),
        );
        assert!(w.view.account.is_none());
    });
    assert!(trace.is_empty());
}

#[test]
fn native_claude_switch_preserves_old_effort_until_applied_then_uses_reported_medium() {
    let trace = exercise(|w| {
        w.command(Command::Models).unwrap();
        w.view.running = true;
        for state in ["cancel", "failed", "applied"] {
            w.command(Command::SetModel {
                model: "claude-5.6".into(),
            })
            .unwrap();
            assert_eq!(w.view.pending_model.as_deref(), Some("claude-5.6"));
            assert_eq!(w.view.model.as_deref(), Some("primary"));
            assert_eq!(w.view.effort.as_deref(), Some("max"));
            assert!(
                w.command(Command::Effort {
                    effort: "medium".into()
                })
                .is_err()
            );
            if state == "cancel" {
                w.command(Command::CancelModel).unwrap();
            } else {
                event(
                    w,
                    json!({"ev":"model_switch","session_id":"root","model":"claude-5.6","state":state}),
                );
            }
            assert!(w.view.pending_model.is_none());
            if state != "applied" {
                assert_eq!(w.view.model.as_deref(), Some("primary"));
                assert_eq!(w.view.effort.as_deref(), Some("max"));
            }
        }
        assert!(w.view.effort.is_none());
        event(
            w,
            json!({"ev":"model_info","session_id":"root","provider":"native","model":"claude-5.6",
            "account_label":"serving","reasoning_effort":"medium"}),
        );
        assert_eq!(w.view.effort.as_deref(), Some("medium"));
    });
    assert!(trace.iter().all(|q| q["req"] != "set_reasoning_effort"));
}

#[test]
fn context_operations_require_matching_confirmation_and_never_send_a_prompt() {
    let trace = exercise(|w| {
        w.command(Command::Details {
            panel: "context".into(),
        })
        .unwrap();
        assert_eq!(w.view.prompt_tokens, Some(1000));
        assert_eq!(w.view.budget, Some(8000));
        assert_eq!(
            w.view.details["conversation"]["parts"][1]["tools"][0]["tokens"],
            350
        );
        w.command(Command::Threshold { tokens: Some(6000) })
            .unwrap();
        assert_eq!(w.view.details["effective_threshold"], 6000);
        w.command(Command::Compact).unwrap();
        assert!(
            w.command(Command::Shake {
                confirmation: Some("unknown".into())
            })
            .is_err()
        );
        w.command(Command::Shake { confirmation: None }).unwrap();
        assert!(
            w.command(Command::Shake {
                confirmation: Some("stale".into())
            })
            .is_err()
        );
        w.command(Command::Shake {
            confirmation: Some("approved".into()),
        })
        .unwrap();
        assert_eq!(w.view.details["measurement"]["after_tokens"], 935);
        assert!(w.view.rows.is_empty());
    });
    assert_eq!(trace.len(), 5);
    assert_eq!(trace[1]["threshold_tokens"], 6000);
    assert_eq!(trace[4]["action"]["confirmation"], "approved");
}

#[test]
fn cache_uses_only_this_session_and_descendants_and_preserves_partial_price_coverage() {
    let trace = exercise(|w| {
        w.view.workers = serde_json::from_value(json!([
            {"session_id":"lead","parent_session_id":"root","status":"running"},
            {"session_id":"leaf","parent_session_id":"lead","status":"idle"},
            {"session_id":"unrelated","parent_session_id":"other","status":"idle"}
        ]))
        .unwrap();
        w.command(Command::Details {
            panel: "cache".into(),
        })
        .unwrap();
        assert_eq!(w.view.details["by_session"][0]["session_id"], "leaf");
        let provider = &w.view.details["by_provider"]["native"];
        assert_eq!(provider["cache_read_tokens"], 15);
        assert_eq!(provider["cache_write_tokens"], 3);
        assert_eq!(provider["cache_hit_ratio"], 0.6);
        assert_eq!(provider["requests"], 2);
        assert_eq!(provider["priced_requests"], 1);
    });
    assert_eq!(
        trace[0]["query"]["session_ids"],
        json!(["lead", "leaf", "root"])
    );
    assert_eq!(trace[0]["query"]["group_by_session"], true);
}

mod native {
    use super::super::decisions::tests::native::{publish, window};
    use super::*;

    fn models(state: &mut Value) {
        let info = runtime();
        for key in ["model", "provider", "routes", "speed_options"] {
            state["j"][key] = info[key].clone();
        }
        state["j"]["models"] = json!(["primary", "blocked", "claude-5.6"]);
        state["j"]["account"] = json!("serving");
        state["j"]["serving_account"] = json!("native:serving");
        state["j"]["session_efforts"] = info["routes"][1]["reasoning_efforts"].clone();
        state["j"]["effort"] = json!("max");
        state["j"]["routing"] = routing();
        state["j"]["route_decision"] = json!({"account":"native:default","reason":"Window at limit","pending":"proxy:alternate"});
        state["j"]["speed"] = json!("standard");
        state["j"]["capabilities"] = json!(["routing_v1"]);
    }

    #[test]
    fn native_chips_reveal_bound_project_commit_and_session_routing() {
        window(|app, state, trace| {
            models(state);
            state["j"]["working_dir"] = json!("/workspace");
            state["workspace"]["cwd"] = json!("/workspace");
            state["workspace"]["session"] = json!("root");
            state["workspace"]["local_owner"] = json!(true);
            state["workspace"]["can_browse"] = json!(true);
            state["workspace"]["head"] = json!("12acf3079f7725c6");
            state["workspace"]["branch"] = json!("release");
            state["folders"] = json!({"can_add":true,"can_switch":true,"git":true,"added":47,"removed":9,
                "roots":[{"path":"/workspace", "name":"workspace", "primary":true, "can_browse":true,
                "git":true, "head":"12acf3079f7725c6", "branch":"release", "added":47, "removed":9,
                "subject":"Restore draft","author":"Reviewer","time":"Today"}]});
            publish(app, state);
            app.click("#jcode-project");
            app.frames(10);
            let contents = app.texts().join("\n");
            assert!(
                contents.contains("release · 12acf3079f")
                    && contents.contains("Copy branch")
                    && contents.contains("Open files")
                    && contents.contains("Copy project path"),
                "{contents}"
            );
            assert!(trace.borrow().iter().any(|r| r["op"] == "folders"
                && r["arg"]["action"] == "refresh"
                && r["arg"]["value"] == "/workspace"));
            app.keys("Escape");
            app.frames(8);
            app.click(r#"#chat-composer >> role:button "Model""#);
            app.frames(10);
            assert_eq!(app.error(), None);
            assert!(
                app.find("#model-picker-account").is_some(),
                "{}",
                app.tree()
            );
            app.click("#model-picker-account");
            app.frames(8);
            let contents = app.texts().join("\n");
            assert!(
                !contents.contains("Auto account") && contents.contains("88 left / 100"),
                "{contents}"
            );
            assert!(!trace.borrow().iter().any(|r| matches!(
                r["arg"]["kind"].as_str(),
                Some("route" | "set_model" | "speed" | "effort")
            )));
        });
    }

    #[test]
    fn unavailable_preference_offers_inline_picker_without_sending_or_losing_text() {
        window(|app, state, trace| {
            models(state);
            state["j"]["model"] = json!("blocked");
            app.fill("#draft", "unsent prompt");
            publish(app, state);
            assert!(app.find("#jcode-inspector").is_none(), "{}", app.tree());
            assert!(app.texts().iter().any(|t| t.contains("Login expired")));
            if app.find(r#"role:button "Open Alerts""#).is_some() {
                app.click(r#"role:button "Open Alerts""#);
                app.frames(24);
            }
            app.frames(24);
            app.click(r#"role:button "Choose model""#);
            app.frames(30);
            assert_ne!(
                app.host
                    .shared("chat.composer.open_model", zgx_script::Value::Nil)
                    .get()
                    .to_json(),
                "0"
            );
            crate::ui_tests::capture(app, "choose-model", 1320, 846);
            assert!(
                app.tree()
                    .lines()
                    .any(|l| l.contains("option ") && l.contains("primary")),
                "{}",
                app.tree()
            );
            assert!(
                app.find(r#"role:option "blocked native" >> "Login expired""#)
                    .is_some()
            );
            app.click(r#"role:option "blocked native""#);
            app.frames(8);
            assert!(
                !trace
                    .borrow()
                    .iter()
                    .any(|r| r["arg"]["kind"] == "set_model")
            );
            state["j"]["online"] = json!(false);
            state["j"]["error"] = json!("Jcode connection interrupted");
            publish(app, state);
            assert!(app.tree().contains("Jcode connection interrupted"));
            state["j"]["online"] = json!(true);
            state["j"]["error"] = Value::Null;
            state["j"]["model"] = json!("primary");
            publish(app, state);
            assert!(app.tree().contains("unsent prompt"));
            assert!(
                !trace
                    .borrow()
                    .iter()
                    .any(|r| r["op"] == "send" || r["arg"]["kind"] == "set_model")
            );
        });
    }

    #[test]
    fn composer_controls_keep_pending_and_serving_models_separate() {
        window(|app, state, trace| {
            models(state);
            state["j"]["capabilities"] = json!([
                "routing_v1",
                "runtime_commands",
                "queued_model_switch_v1",
                "session_context_breakdown",
                "session_shake_tools"
            ]);
            state["j"]["skill_context"]["pinned"] = json!(["plan", "debug"]);
            state["j"]["running"] = json!(true);
            state["j"]["prompt_tokens"] = json!(1000);
            state["j"]["budget"] = json!(8000);
            state["j"]["details"] = breakdown();
            state["j"]["details"]["meter"] = json!({"compaction_threshold_tokens":7000});
            state["draft"]["text"] = json!("Keep this draft");
            publish(app, state);
            app.frames(30);
            let shot = |app: &mut zgx_script::testing::TestApp, name: &str| {
                assert_eq!(app.error(), None);
                assert!(app.find("#jcode-inspector").is_none());
                crate::ui_tests::capture(app, name, 1320, 846);
            };
            shot(app, "controls");
            app.click("#composer-context");
            app.frames(24);
            shot(app, "context");
            assert!(app.find("#context-row-conversation").is_none());
            app.click("#context-breakdown");
            app.frames(14);
            assert!(app.tree().contains("Conversation"), "{}", app.tree());
            assert!(app.find("#context-compact").is_none());
            app.keys("Escape");
            app.frames(22);
            app.click("#composer-effort");
            app.frames(24);
            shot(app, "effort");
            assert!(app.tree().contains("option \"Medium\""), "{}", app.tree());
            for denied in ["High", "Low", "Standard", "Fast", "Super Fast"] {
                assert!(!app.tree().contains(&format!("option \"{denied}\"")));
            }
            app.keys("Escape");
            app.frames(22);
            app.click("#composer-routing");
            app.frames(24);
            shot(app, "routing");
            assert!(app.texts().join("\n").contains("88 left / 100"));
            app.keys("Escape");
            app.frames(22);
            app.click("#composer-model");
            app.frames(24);
            shot(app, "sources");
            app.click(r#"role:tab "proxy""#);
            app.frames(12);
            assert!(app.find(r#"role:option "claude-5.6 native""#).is_none());
            app.click(r#"role:tab "native""#);
            app.frames(12);
            app.click(r#"role:option "claude-5.6 native""#);
            app.frames(16);
            state["j"]["pending_model"] = json!("claude-5.6");
            publish(app, state);
            app.keys("Escape");
            app.frames(22);
            assert!(app.find("#composer-effort").is_none());
            app.click("#composer-routing");
            app.frames(24);
            shot(app, "pending");
            app.click(r#"role:option "Cancel switch Next turn · claude-5.6""#);
            app.frames(16);
            state["j"]["pending_model"] = Value::Null;
            state["j"]["running"] = json!(false);
            publish(app, state);
            app.click("#composer-context");
            app.frames(24);
            shot(app, "context-actions");
            assert!(app.find("#context-compact").is_some());
            state["token"] = json!("other-host");
            publish(app, state);
            app.frames(20);
            assert!(app.find("#context-compact").is_none());
            assert_eq!(app.text("#draft"), "Keep this draft");
            let events = trace.borrow();
            for op in ["set_model", "cancel_model"] {
                assert_eq!(
                    events.iter().filter(|e| e["arg"]["kind"] == op).count(),
                    1,
                    "{events:?}"
                );
            }
            assert!(!events.iter().any(|e| e["op"] == "send"
                || matches!(
                    e["arg"]["kind"].as_str(),
                    Some("route" | "speed" | "effort" | "compact" | "shake" | "threshold")
                )));
        });
    }

    #[test]
    fn compact_toolbar_binds_each_menu_to_its_host_and_capabilities() {
        window(|app, state, trace| {
            models(state);
            let viewport = app.ui.runtime.signal((1320., 846.));
            app.host.window_size(viewport.clone());
            state["j"]["capabilities"] = json!([
                "runtime_commands",
                "session_context_breakdown",
                "session_shake_tools",
                "routing_v1"
            ]);
            state["j"]["budget"] = json!(10000);
            state["j"]["prompt_tokens"] = json!(4100);
            state["j"]["running"] = json!(true);
            state["j"]["skill_context"]["pending"] = json!([{"name":"review", "enabled":true}]);
            state["draft"]["text"] = json!("A queued thought");
            publish(app, state);
            for width in [802., 925., 1260.] {
                viewport.set((width, 846.));
                app.ui.scene.borrow_mut().resize(width, 846.);
                app.frames(46);
                if width == 802. {
                    crate::ui_tests::capture(app, "compact-toolbar", 802, 846);
                }
                let bar = app.bounds("#composer-toolbar");
                assert!(app.find("#composer-host").is_none());
                let mut right = bar.x;
                for id in [
                    "#composer-context",
                    "#jcode-composer-menu",
                    "#composer-routing",
                    "#composer-effort",
                    "#composer-model",
                ] {
                    let btn = app.bounds(id);
                    assert!(
                        btn.width >= 20.
                            && btn.x >= right - 1.
                            && btn.x + btn.width <= bar.x + bar.width,
                        "{id} at {width}: {btn:?} / {bar:?} / {right}"
                    );
                    right = btn.x + btn.width;
                }
            }
            app.click("#jcode-composer-menu");
            app.frames(20);
            assert!(!app.shown(r#"role:option "Modes /mode""#));
            crate::ui_tests::capture(app, "mode-pending", 1260, 846);
            app.click("#skill-cancel-review");
            app.frames(12);
            assert!(
                trace
                    .borrow()
                    .iter()
                    .any(|e| e["arg"]["kind"] == "cancel_pin" && e["arg"]["name"] == "review")
            );
            app.keys("Escape");
            app.frames(24);
            state["j"]["skill_context"]["pending"] = json!([]);
            publish(app, state);
            app.click("#composer-model");
            app.frames(24);
            app.click(r#"role:option "claude-5.6 native""#);
            app.frames(16);
            assert!(
                !trace
                    .borrow()
                    .iter()
                    .any(|e| e["arg"]["kind"] == "set_model")
            );
            app.keys("Escape");
            app.frames(24);
            state["j"]["running"] = json!(false);
            state["j"]["capabilities"]
                .as_array_mut()
                .unwrap()
                .extend([json!("runtime_info"), json!("route_pin_v1")]);
            publish(app, state);
            app.click("#composer-routing");
            app.frames(22);
            app.click(r#"role:option "Auto account""#);
            app.frames(22);
            assert!(
                trace
                    .borrow()
                    .iter()
                    .any(|e| e["arg"]["kind"] == "route" && e["arg"]["account"].is_null())
            );
            app.click("#composer-context");
            app.frames(22);
            app.click("#context-shake");
            app.frames(10);
            assert!(
                trace
                    .borrow()
                    .iter()
                    .any(|e| e["arg"]["kind"] == "shake" && e["arg"]["confirmation"].is_null())
            );
            state["j"]["details"] = json!({"kind":"preview","confirmation":"fixture",
                "cache_at_risk":true,"stats":{"outputs_elided":2,"estimated_tokens_saved":230}});
            publish(app, state);
            crate::ui_tests::capture(app, "cleanup-preview", 1260, 846);
            assert!(
                app.texts()
                    .join("\n")
                    .contains("May invalidate the prompt cache"),
                "{}",
                app.tree()
            );
            app.click("#context-shake");
            app.frames(10);
            assert!(
                trace
                    .borrow()
                    .iter()
                    .any(|e| e["arg"]["kind"] == "shake" && e["arg"]["confirmation"] == "fixture")
            );
            state["j"]["read_only"] = json!(true);
            publish(app, state);
            app.frames(24);
            for id in [
                "#composer-model",
                "#composer-routing",
                "#composer-effort",
                "#context-shake",
                "#jcode-composer-menu",
            ] {
                assert!(app.find(id).is_none(), "Still showing {id}");
            }
            assert!(!trace.borrow().iter().any(|e| e["op"] == "send"));
            assert_eq!(app.text("#draft"), "A queued thought");
        });
    }

    #[test]
    fn draft_picker_offers_supported_options_without_serving_account_or_send() {
        window(|app, state, trace| {
            state["j"]["session_id"] = Value::Null;
            state["j"]["model"] = json!("default");
            state["j"]["capabilities"] = json!(["draft_model_catalog"]);
            state["j"]["pending_model"] = json!("draft-model");
            state["j"]["models"] = json!(["draft-model"]);
            state["j"]["routes"] = json!([{"model":"draft-model","provider":"test",
                "available":true,"detail":"Test route","reasoning_efforts":["high"]}]);
            state["j"]["draft_efforts"] = json!(["high"]);
            state["j"]["speed_options"] = json!([{"mode":"fast","availability":"available"}]);
            state["j"]["speed"] = Value::Null;
            state["j"]["effort"] = Value::Null;
            publish(app, state);
            assert!(app.host.run_command("models"));
            app.frames(22);
            for target in [
                r#"role:radio "Effort · High""#,
                "#model-picker-fast",
                r#"role:button "Use server defaults""#,
            ] {
                app.click(target);
                app.frames(6);
            }
            assert_eq!(app.error(), None);
            let trace = trace.borrow();
            assert!(
                trace
                    .iter()
                    .any(|r| r["arg"]["kind"] == "effort" && r["arg"]["effort"] == "high")
            );
            assert!(
                trace
                    .iter()
                    .any(|r| r["arg"]["kind"] == "speed" && r["arg"]["mode"] == "fast")
            );
            assert!(trace.iter().any(|r| r["arg"]["kind"] == "cancel_model"));
            assert!(!trace.iter().any(|r| r["op"] == "send"));
        });
    }

    #[test]
    fn saved_unavailable_draft_opens_the_picker_once_and_preserves_text() {
        window(|app, state, trace| {
            models(state);
            state["j"]["session_id"] = Value::Null;
            state["j"]["capabilities"] = json!(["draft_model_catalog"]);
            state["j"]["models"] = json!(["primary", "claude-5.6"]);
            state["j"]["pending_model"] = json!("removed");
            state["draft"]["text"] = json!("Keep this draft");
            publish(app, state);
            app.frames(36);
            crate::ui_tests::capture(app, "saved-model", 1320, 846);
            let visible = |tree: &str| {
                tree.lines()
                    .any(|l| l.contains("option \"claude-5.6 native\"") && !l.contains(" hidden"))
            };
            assert!(visible(&app.tree()), "{}", app.tree());
            assert!(
                app.texts()
                    .iter()
                    .any(|t| t.contains("Saved model unavailable"))
            );
            app.keys("Escape");
            app.frames(30);
            state["j"]["status"] = json!("Ready");
            publish(app, state);
            let tree = app.tree();
            assert!(
                !visible(&tree)
                    && tree
                        .lines()
                        .any(|l| l.contains("#draft") && l.contains("focused")),
                "{tree}"
            );
            assert_eq!(app.text("#draft"), "Keep this draft");
            assert!(
                trace
                    .borrow()
                    .iter()
                    .all(|e| e["op"] != "send" && e["arg"]["kind"] != "set_model")
            );
        });
    }

    #[test]
    fn legacy_accounts_explain_holds_without_changing_descendant_policy() {
        window(|app, state, trace| {
            models(state);
            state["j"]["route_decision"] = Value::Null;
            state["j"]["routing"]["accounts"] = json!([
                {"id":"native:expired"}, {"id":"native:retry"}, {"id":"native:limit",
                    "windows":[{"window":"1w","unit":"percent","used":25},
                               {"window":"5h","unit":"credits","limit":40,"used":40,"resets_at":4103700000_i64}]},
                {"id":"native:other"}, {"id":"native:ready"}
            ]);
            state["j"]["routing"]["api_keys"] = json!([]);
            state["j"]["routes"] = json!([
                {"model":"primary","provider":"native","account":"native:expired","available":false,"detail":"Refresh failed · run /login"},
                {"model":"primary","provider":"native","account":"native:retry","available":false,"detail":"Waiting for retry in 2 minutes"},
                {"model":"other","provider":"native","account":"native:other","available":true,"detail":"Direct"},
                {"model":"primary","provider":"native","account":"native:ready","available":true,"detail":"Direct"}
            ]);
            publish(app, state);
            app.click("#composer-routing");
            app.frames(24);
            let tree = app.tree();
            crate::ui_tests::capture(app, "routing-reasons", 1320, 846);
            for (name, reason) in [
                ("expired", "Sign in again"),
                ("retry", "Waiting for retry in 2 minutes"),
                ("limit", "5h · 100% used · reset Jan"),
                ("other", "Not offered for primary"),
                ("ready", "Direct"),
            ] {
                // The compact picker masks account identifiers by default.
                let row = tree
                    .lines()
                    .find(|l| l.contains("option ") && l.contains(reason))
                    .unwrap_or_else(|| panic!("Missing {name} · {reason}\n{tree}"));
                app.click(row.split_whitespace().next().unwrap());
                app.frames(10);
                let pinned: Vec<_> = trace
                    .borrow()
                    .iter()
                    .filter(|e| e["arg"]["kind"] == "route")
                    .map(|e| e["arg"]["account"].clone())
                    .collect();
                // Older intent APIs affect descendants. Inspect without pinning.
                assert!(
                    pinned.is_empty(),
                    "Legacy route changed for {name}: {pinned:?}"
                );
            }
            app.keys("Escape");
            app.frames(20);
            assert!(app.host.run_command("models"));
            app.frames(16);
            app.click("#model-picker-account");
            app.frames(18);
            crate::ui_tests::capture(app, "routing-accounts", 1320, 846);
            let labels = app.texts().join("\n");
            for reason in [
                "Sign in again",
                "Waiting for retry in 2 minutes",
                "5h · 100% used",
                "Not offered for primary",
            ] {
                assert!(labels.contains(reason), "{labels}");
            }
            assert!(app.host.run_command("dismiss"));
            app.frames(24);
            state["j"]["decisions"] = json!([{"owner":"root","source":"root-1","stamp":"g",
                "kind":"routing","id":"gate:g","revision":1,"title":"Quota exhausted",
                "blocked":false,"groupable":false,"questions":[],"images":[],"fields":[],
                "gate_accounts":["native:ready"],"choices":["Switch to native:ready","Cancel this turn"]}]);
            publish(app, state);
            app.frames(20);
            crate::ui_tests::capture(app, "routing-gate", 1320, 846);
            let text = app.texts().join("\n");
            for label in [
                "native:expired · Sign in again",
                "native:retry · Waiting for retry in 2 minutes",
                "native:limit · 5h · 100% used",
                "native:other · Not offered for primary",
            ] {
                assert!(text.contains(label), "{text}");
            }
            app.click("#choice-1");
            app.frames(12);
            assert_eq!(
                trace
                    .borrow()
                    .iter()
                    .find(|e| e["op"] == "decision")
                    .unwrap()["arg"]["votes"][0]["choice"],
                "Switch to native:ready"
            );
            assert!(trace.borrow().iter().all(|e| e["op"] != "send"));
        });
    }

    #[test]
    fn serving_account_limits_and_unavailable_routes_are_visible_in_original_shell() {
        window(|app, state, _| {
            models(state);
            publish(app, state);
            assert!(app.host.run_command("models"));
            app.frames(10);
            assert_eq!(app.error(), None);
            let search = r#"role:textbox "Search""#;
            assert!(app.find("#model-picker-page").is_some());
            app.fill(search, "blocked");
            app.frames(5);
            assert!(app.tree().contains("Login expired"), "{}", app.tree());
            app.fill(search, "claude");
            app.frames(5);
            assert!(app.tree().contains("claude-5.6") && !app.tree().contains("Login expired"));
            app.keys("Tab");
            app.frames(3);
            assert!(
                !app.tree()
                    .lines()
                    .any(|r| r.contains(r#"textbox "Search""#) && r.contains("focused"))
            );
            app.click(r#"role:button "Star""#);
            app.frames(3);
            assert!(app.tree().contains("Unstar"));
            app.click(r#"role:button "Hide""#);
            app.frames(3);
            assert!(app.find(r#"role:option "claude-5.6""#).is_none());
            app.click(r#"role:button "Show hidden""#);
            app.frames(3);
            assert!(app.tree().contains("Unhide") && app.tree().contains("Unstar"));
            app.click(r#"role:button "Unhide""#);
            app.frames(3);
            app.click(r#"role:button "Unstar""#);
            app.frames(4);
            app.fill(search, "primary");
            app.frames(6);
            assert!(app.find("#model-picker-controls").is_some());
            app.click("#model-picker-account");
            app.frames(4);
            let labels = app.texts().join("\n");
            assert!(
                labels.contains("native · default")
                    && labels.contains("Next")
                    && labels.contains("In use")
                    && labels.contains("Window at limit")
                    && labels.contains("Quota unknown")
                    && labels.contains("88 left / 100")
                    && labels.contains("reset Jan"),
                "{labels}"
            );
        });
    }

    #[test]
    fn context_reports_per_tool_remainder_growth_and_cache_price_coverage() {
        window(|app, state, _| {
            state["j"]["details"] = breakdown();
            publish(app, state);
            assert!(app.host.run_command("context"));
            app.frames(12);
            app.click("#context-breakdown");
            app.frames(10);
            assert_eq!(app.error(), None);
            app.click("#context-open-conversation");
            app.frames(8);
            app.click("#context-open-tool_results");
            app.frames(8);
            let tree = app.texts().join("\n");
            assert!(
                tree.contains("lookup") && tree.contains("Other") && tree.contains("+300 tokens"),
                "{tree}"
            );
            assert!(app.host.run_command("cache"));
            state["j"]["details"] = stats();
            publish(app, state);
            let tree = app.texts().join("\n");
            assert!(
                tree.contains("1/2 priced")
                    && tree.contains("native · primary")
                    && tree.contains("leaf"),
                "{tree}"
            );
        });
    }

    #[test]
    fn context_expansion_matches_meter_colors_and_only_counts_each_parent_once() {
        use zgx::scene::{Color, NodeKind};
        use zgx_script::testing::TestApp;

        fn color(app: &mut TestApp, id: &str) -> Color {
            let node = app.target(id).unwrap();
            match app.ui.scene.borrow().kind(node) {
                NodeKind::Panel { quad, .. } | NodeKind::Quad(quad) => quad.fill,
                NodeKind::Rect(fill) => *fill,
                _ => panic!("Expected a painted marker at {id}"),
            }
        }
        fn segment(app: &mut TestApp, key: &str, tokens: u32) -> Color {
            let bar = format!("#context-bar-{key}");
            let marker = format!("#context-swatch-{key}");
            let ink = color(app, &bar);
            assert_eq!(ink, color(app, &marker), "{key}");
            assert!(ink.3 > 0 && app.bounds(&bar).width > 0.);
            let amount = format!(r#"#context-row-{key} >> "{tokens}""#);
            assert!(app.find(&amount).is_some(), "{amount}\n{}", app.tree());
            ink
        }
        window(|app, state, trace| {
            state["j"]["capabilities"] = json!(["session_context_breakdown"]);
            state["j"]["prompt_tokens"] = json!(1000);
            state["j"]["budget"] = json!(1400);
            let mut data = breakdown();
            data["limit_tokens"] = json!(1400);
            data["residual_tokens"] = json!(100);
            data["conversation"]["parts"][1]["tools"] =
                json!([{"name":"lookup","tokens":250},{"name":"write","tokens":100}]);
            state["j"]["details"] = data;
            publish(app, state);
            app.click("#composer-context");
            app.frames(24);
            crate::ui_tests::capture(app, "context-closed", 1320, 846);
            assert!(app.find("#context-open-conversation").is_none());
            app.click("#context-breakdown");
            app.frames(14);
            let parent = segment(app, "conversation", 800);
            let system = segment(app, "system_prompt", 100);
            let width = app.bounds("#context-bar-conversation").width;
            assert!(!app.texts().iter().any(|s| s == "Other"));
            assert!(app.texts().join("\n").contains("+100"));
            app.click("#context-open-conversation");
            app.frames(12);
            assert!(app.find("#context-bar-conversation").is_none());
            segment(app, "user_messages", 300);
            segment(app, "tool_results", 400);
            let remainder = segment(app, "conversation-other", 100);
            app.click("#context-open-tool_results");
            app.frames(16);
            crate::ui_tests::capture(app, "context-expanded", 1320, 846);
            assert!(app.find("#context-bar-tool_results").is_none());
            let leaves = [
                ("user_messages", 300),
                ("tool-1", 250),
                ("tool-2", 100),
                ("tool_results-other", 50),
                ("conversation-other", 100),
            ];
            let mut sum = 0;
            let mut inks = Vec::new();
            for (id, value) in leaves {
                sum += value;
                let ink = segment(app, id, value);
                assert!(!inks.contains(&ink));
                inks.push(ink);
                let w = app.bounds(&format!("#context-bar-{id}")).width;
                assert!(
                    (w - width * value as f32 / 800.).abs() <= 2.,
                    "{id} {w} of {width}"
                );
            }
            assert_eq!(sum, 800);
            assert_eq!(remainder, inks[4]);
            assert_eq!(system, segment(app, "system_prompt", 100));
            state["j"]["details"]["conversation"]["parts"][1]["tools"][0]["tokens"] = json!(300);
            publish(app, state);
            assert!(app.find("#context-bar-tool_results-other").is_none());
            segment(app, "tool-1", 300);
            app.click("#context-open-conversation");
            app.frames(14);
            assert_eq!(parent, segment(app, "conversation", 800));
            assert!(app.find("#context-bar-tool-1").is_none());
            assert!(trace.borrow().iter().all(|e| e["op"] != "send"
                && !matches!(
                    e["arg"]["kind"].as_str(),
                    Some("compact" | "shake" | "threshold")
                )));
        });
    }

    #[test]
    fn marker_prepend_preserves_bookmark_and_targets_previous_row() {
        window(|app, state, trace| {
            state["j"]["rows"] = json!([{"id":"one","role":"user","text":"Question"},{"id":"two","role":"assistant","text":"Answer"}]);
            state["j"]["earlier"] = json!(true);
            publish(app, state);
            let requests = || {
                trace
                    .borrow()
                    .iter()
                    .filter(|v| v["arg"]["kind"] == "earlier")
                    .count()
            };
            assert_eq!(requests(), 0);
            app.click(r#"role:button "Message 1""#);
            assert!(app.host.run_command("jcode.bookmark"));
            app.frames(4);
            assert!(app.tree().contains("Bookmarked message 1"));
            assert!(app.host.run_command("jcode.previous"));
            app.frames(4);
            assert_eq!(requests(), 1);
            state["j"]["rows"].as_array_mut().unwrap().insert(
                0,
                json!({"id":"prior","role":"assistant","text":"Earlier reply"}),
            );
            publish(app, state);
            assert!(app.tree().contains("Bookmarked message 2"));
            assert!(app.host.run_command("jcode.bookmark"));
            app.frames(4);
            assert!(
                app.tree().contains("Bookmarked message 1")
                    && app.tree().contains("Bookmarked message 2")
            );
            assert_eq!(requests(), 1);
            let prior = state["j"]["rows"].as_array_mut().unwrap().remove(0);
            state["j"]["rows"][1]["text"] = json!(format!("Long answer {}", "界".repeat(4000)));
            publish(app, state);
            app.hover(r#"role:button "Bookmarked message 1""#);
            assert!(
                app.wait_until(|app| app
                    .texts()
                    .iter()
                    .any(|t| t.starts_with("Long answer") && t.ends_with("…\nQuestion"))),
                "{}",
                app.tree()
            );
            app.click(r#"role:button "Bookmarked message 1""#);
            assert!(app.host.run_command("jcode.previous_bookmark"));
            assert!(app.host.run_command("jcode.previous_bookmark"));
            app.frames(4);
            assert_eq!(requests(), 2);
            state["j"]["rows"].as_array_mut().unwrap().insert(0, prior);
            publish(app, state);
            assert!(app.host.run_command("jcode.bookmark"));
            app.frames(4);
            assert!(
                !app.tree().contains("Bookmarked message 1")
                    && app.tree().contains("Bookmarked message 2")
            );
            assert_eq!(requests(), 2);
        });
    }
}

#[test]
fn draft_model_effort_and_speed_do_not_create_a_session() {
    let trace = exercise(|w| {
        w.view.session_id = None;
        w.view.models = vec!["primary".into()];
        w.view.routes = serde_json::from_value(json!([{
            "model":"primary","provider":"native","api_method":"native","available":true,
            "detail":"Direct","reasoning_efforts":["medium","high"],
            "speed_options":[{"mode":"standard","availability":"available"},
                {"mode":"fast","availability":"available"}]
        }]))
        .unwrap();
        w.command(Command::SetModel {
            model: "primary".into(),
        })
        .unwrap();
        w.command(Command::Effort {
            effort: "high".into(),
        })
        .unwrap();
        w.command(Command::Speed {
            mode: api::SpeedMode::Fast,
        })
        .unwrap();
        assert_eq!(w.view.pending_model.as_deref(), Some("primary"));
        assert_eq!(w.view.effort.as_deref(), Some("high"));
        assert_eq!(w.view.speed, Some(api::SpeedMode::Fast));
        assert!(w.view.session_id.is_none());
    });
    assert!(trace.is_empty());
}

fn first_prompt() -> Command {
    Command::New {
        working_dir: "/project-a".into(),
        text: "First A".into(),
    }
}

#[test]
fn draft_uses_explicit_options_before_sending_on_the_new_connection() {
    let trace = exercise(|w| {
        w.view.session_id = None;
        w.command(Command::Models).unwrap();
        // Changing settings on the default model pins that exact model.
        w.command(Command::Effort {
            effort: "max".into(),
        })
        .unwrap();
        w.command(Command::Speed {
            mode: api::SpeedMode::Standard,
        })
        .unwrap();
        let route = w.view.draft_route();
        assert_eq!(route.model.as_deref(), Some("primary"));
        assert_eq!(
            serde_json::from_value::<DraftRoute>(json!(route)).unwrap(),
            route
        );
        w.command(first_prompt()).unwrap();
        assert_eq!(w.view.draft_route(), DraftRoute::default());
        assert!(!w.view.route_blocked);
    });
    let ops: Vec<_> = trace
        .iter()
        .map(|row| row["req"].as_str().unwrap())
        .collect();
    assert_eq!(
        ops,
        [
            "list_draft_models",
            "get_routing_view",
            "list_draft_models",
            "create_session",
            "set_model",
            "set_reasoning_effort",
            "set_speed_mode",
            "ping",
            "get_runtime_info",
            "send_message"
        ]
    );
    assert_eq!(trace[3]["working_dir"], "/project-a");
    assert_eq!(trace[4]["model"], "primary");
    assert_eq!(trace[5]["effort"], "max");
    assert_eq!(trace[6]["speed_mode"], "standard");
    assert_eq!(trace[9]["session_id"], "root");
    assert_eq!(trace[9]["content"], "First A");
}

#[test]
fn unavailable_draft_or_stale_choice_never_creates_a_session() {
    let trace = exercise(|w| {
        w.view.session_id = None;
        w.command(Command::Models).unwrap();
        assert!(
            w.command(Command::SetModel {
                model: "blocked".into()
            })
            .is_err()
        );
        assert!(w.command(first_prompt()).is_err());
        w.command(Command::CancelModel).unwrap();
        assert!(
            w.command(Command::Speed {
                mode: api::SpeedMode::Ultrafast
            })
            .is_err()
        );
        assert!(w.command(first_prompt()).is_err());
        w.command(Command::CancelModel).unwrap();
        w.command(Command::Speed {
            mode: api::SpeedMode::Fast,
        })
        .unwrap();
        w.command(Command::Effort {
            effort: "max".into(),
        })
        .unwrap();
        assert!(
            w.command(Command::SetModel {
                model: "deferred".into(),
            })
            .unwrap_err()
            .contains("Review effort")
        );
        assert!(w.view.effort.is_none() && w.view.speed.is_none());
        assert!(w.view.route_blocked);
        assert!(w.command(first_prompt()).is_err());
        w.command(Command::CancelModel).unwrap();
        w.view.pending_model = Some("blocked".into());
        assert!(w.command(first_prompt()).is_err());
        w.command(Command::CancelModel).unwrap();
        w.view.pending_model = Some("primary".into());
        w.view.effort = Some("unavailable".into());
        assert!(w.command(first_prompt()).is_err());
        assert!(w.view.session_id.is_none());
    });
    assert!(
        trace
            .iter()
            .all(|q| q["req"] == "list_draft_models" || q["req"] == "get_routing_view")
    );
}

#[test]
fn queued_switch_or_runtime_mismatch_holds_first_prompt_and_immediate_retry() {
    for model in ["deferred", "primary"] {
        let trace = exercise(|w| {
            w.view.session_id = None;
            w.command(Command::Models).unwrap();
            w.command(Command::SetModel {
                model: model.into(),
            })
            .unwrap();
            if model == "primary" {
                // The speed ACK says fast, runtime_info still reports standard.
                w.command(Command::Speed {
                    mode: api::SpeedMode::Fast,
                })
                .unwrap();
            }
            assert!(
                w.command(first_prompt())
                    .unwrap_err()
                    .contains("Prompt held")
            );
            assert!(w.view.route_blocked);
            assert!(
                w.command(Command::Send {
                    text: "Retry".into()
                })
                .is_err()
            );
        });
        assert_eq!(
            trace
                .iter()
                .filter(|q| q["req"] == "create_session")
                .count(),
            1
        );
        assert!(!trace.iter().any(|q| q["req"] == "send_message"));
    }
}

#[test]
fn desktop_effort_only_uses_the_confirmed_default_and_provider_specs_round_trip() {
    let trace = exercise(|w| {
        w.view.session_id = None;
        w.view.restore_route(
            DraftRoute {
                effort: Some("max".into()),
                ..Default::default()
            },
            None,
        );
        w.command(first_prompt()).unwrap();
    });
    assert!(
        trace
            .iter()
            .any(|r| r["req"] == "set_model" && r["model"] == "primary")
    );
    assert!(
        trace
            .iter()
            .any(|r| r["req"] == "set_reasoning_effort" && r["effort"] == "max")
    );
    let mut d = View::default();
    let saved = DraftRoute {
        model: Some("claude-oauth:claude-fable-5-2".into()),
        effort: Some("low".into()),
        ..Default::default()
    };
    d.restore_route(saved.clone(), None);
    d.models = vec!["claude-fable-5-2".into()];
    d.routes=serde_json::from_value(json!([{
        "model":"claude-fable-5-2","provider":"Anthropic","api_method":"claude-oauth","available":true,
        "detail":"","reasoning_efforts":["low","medium"]
    }])).unwrap();
    d.resolve_saved_choice();
    d.draft_choices();
    assert_eq!(d.pending_model.as_deref(), Some("claude-fable-5-2"));
    assert_eq!(d.draft_route(), saved);
    assert_eq!(d.draft_efforts, ["low", "medium"]);
    d.routes.clear();
    d.resolve_saved_choice();
    assert_eq!(d.pending_model, saved.model);
    assert!(!d.models.contains(d.pending_model.as_ref().unwrap()));
}

#[test]
fn desktop_draft_ladder_infers_missing_efforts_but_respects_explicit_empty_lists() {
    let mut draft = View::default();
    draft.models = vec!["gpt-5.6-sol".into()];
    draft.routes = serde_json::from_value(json!([{
        "model":"gpt-5.6-sol","provider":"openai","api_method":"openai","available":true,
        "detail":"","speed_options":[{"mode":"fast","availability":"available"}]
    }]))
    .unwrap();
    draft
        .draft_choice(Command::SetModel {
            model: "gpt-5.6-sol".into(),
        })
        .unwrap();
    draft
        .draft_choice(Command::Speed {
            mode: api::SpeedMode::Fast,
        })
        .unwrap();
    draft
        .draft_choice(Command::Effort {
            effort: "high".into(),
        })
        .unwrap();
    assert_eq!(draft.effort.as_deref(), Some("high"));
    let mut other = draft.routes[0].clone();
    other.model = "gpt-5.6-terra".into();
    draft.models.push(other.model.clone());
    draft.routes.push(other);
    draft
        .draft_choice(Command::SetModel {
            model: "gpt-5.6-terra".into(),
        })
        .unwrap();
    assert_eq!(draft.effort.as_deref(), Some("high"));
    assert_eq!(draft.speed, Some(api::SpeedMode::Fast));
    draft.routes[1].reasoning_efforts = Some(vec![]);
    draft.draft_choices();
    assert!(draft.draft_efforts.is_empty());
    assert!(
        draft
            .draft_choice(Command::Effort {
                effort: "high".into()
            })
            .is_err()
    );
}
