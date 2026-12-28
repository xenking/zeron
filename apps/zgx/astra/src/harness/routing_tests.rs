//! Contract tests for the actual SDK with a private synthetic peer. No
//! provider, login, account pool, saved history or network service is used.
use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
};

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
            {"window":"month","unit":"credits","limit":100.0,"used":12.0,"resets_at":1800000000}]},
        {"id":"native:expired","kind":"subscription","on_limit":"block"}
    ],"api_keys":[{"provider":"native","keys":[
        {"account":"native:default","label":"default","source":"stored","active":true,"routed":true,
            "windows":[{"window":"5h","unit":"percent","used":50.0,"resets_at":1800000000}]},
        {"account":"native:serving","label":"serving","source":"stored","active":false,"routed":true,
            "windows":[{"window":"month","unit":"credits","limit":100.0,"used":12.0,"resets_at":1800000000}]}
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
            let mut reply = match req["req"].as_str().unwrap() {
                "hello" => json!({"ev":"hello_ok","version":1,"server":"test","capabilities":[
                    "sessions","routing_v1","runtime_info","queued_model_switch_v1","runtime_commands",
                    "usage_stats","session_context_breakdown","session_shake_tools"]}),
                "list_models" => {
                    json!({"ev":"models","session_id":"root","models":["primary","claude-5.6","blocked"],"current":"primary"})
                }
                "ping" => json!({"ev":"pong"}),
                "get_runtime_info" => runtime(),
                "get_routing_view" => json!({"ev":"routing_view","view":routing()}),
                "routing_intent" => json!({"ev":"routing_status","text":"Pinned for this session"}),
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
                "compact" => json!({"ev":"compacted","session_id":"root","message":"Scheduled"}),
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
        assert!(
            w.command(Command::Route {
                account: Some("native:expired".into())
            })
            .is_err()
        );
        assert!(
            w.command(Command::Route {
                account: Some("unknown".into())
            })
            .is_err()
        );
        w.command(Command::Route {
            account: Some("native:serving".into()),
        })
        .unwrap();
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
    assert_eq!(
        trace
            .iter()
            .filter(|q| q["req"] == "routing_intent")
            .count(),
        1
    );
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
        assert!(w.command(Command::Route { account: None }).is_err());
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
            assert!(
                trace
                    .borrow()
                    .iter()
                    .any(|r| r["op"] == "workspace" && r["arg"]["action"] == "git")
            );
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
                contents.contains("Models, limits and routing")
                    && contents.contains("88 left / 100"),
                "{contents}"
            );
            assert!(!trace.borrow().iter().any(|r| matches!(
                r["arg"]["kind"].as_str(),
                Some("route" | "set_model" | "speed" | "effort")
            )));
        });
    }

    #[test]
    fn unavailable_preference_opens_route_picker_without_sending_or_losing_text() {
        window(|app, state, trace| {
            models(state);
            state["j"]["model"] = json!("blocked");
            app.fill("#draft", "unsent prompt");
            publish(app, state);
            assert!(app.find("#route-search").is_some(), "{}", app.tree());
            assert!(app.texts().iter().any(|t| t.contains("Login expired")));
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
    fn serving_account_limits_and_unavailable_routes_are_visible_in_original_shell() {
        window(|app, state, _| {
            models(state);
            publish(app, state);
            assert!(app.host.run_command("models"));
            app.frames(10);
            assert_eq!(app.error(), None);
            let tree = app.texts().join("\n");
            assert!(
                tree.contains("Serving · serving")
                    && tree.contains("88 left / 100")
                    && tree.contains("Window at limit"),
                "{tree}"
            );
            app.fill("#route-search", "blocked");
            app.frames(4);
            assert!(app.tree().contains("Login expired"), "{}", app.tree());
            app.fill("#route-search", "claude");
            app.frames(4);
            assert!(app.tree().contains("Default medium") && !app.tree().contains("Login expired"));
            app.keys("Tab");
            app.frames(2);
            assert!(
                !app.tree()
                    .lines()
                    .any(|r| r.contains("#route-search") && r.contains("focused"))
            );
            app.click(r#"role:button "Star""#);
            app.frames(3);
            assert!(app.tree().contains("Unstar"));
            app.click(r#"role:button "Hide""#);
            app.frames(3);
            assert!(!app.tree().contains("Default medium"));
            app.click(r#"role:button "Show hidden""#);
            app.frames(3);
            assert!(app.tree().contains("Unhide") && app.tree().contains("Unstar"));
            app.click(r#"role:button "Unhide""#);
            app.frames(3);
            app.click(r#"role:button "Unstar""#);
            app.frames(4);
            app.fill("#route-search", "primary");
            app.frames(4);
            assert!(app.tree().contains("Last used"));
            app.click("#route-accounts");
            app.frames(4);
            let labels = app.texts().join("\n");
            assert!(
                labels.contains("native:default · Default")
                    && labels.contains("native:serving · Serving")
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
            app.frames(10);
            assert_eq!(app.error(), None);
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
