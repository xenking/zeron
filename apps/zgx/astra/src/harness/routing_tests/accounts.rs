// Exercise the real SDK framing against a private Unix socket.
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    Normal,
    Stale,
    Mismatch,
    UnconfirmedEffort,
    Removed,
    Legacy,
    Server,
    ServerAfterAuto,
}

fn host(case: Scenario, run: impl FnOnce(&mut Worker)) -> Vec<Value> {
    let server = json!({"scope":"server","model":"primary","provider":"OpenAI",
        "api_method":"openai-oauth@standard","account":"openai:standard","expires_at":2200000000u64});
    let mut pin = if case == Scenario::Server {
        server.clone()
    } else {
        Value::Null
    };
    let mut catalog_reads = 0;
    let mut model = "primary".to_string();
    let mut serving = "standard".to_string();
    let mut effort = json!("medium");
    let mut speed = json!("standard");
    exercise_with(
        move |q| {
            let mut routes = json!([
                {"model":"primary","provider":"OpenAI","api_method":"openai-oauth@standard","available":true,
                "account":"openai:standard","detail":"Standard login","reasoning_efforts":["medium"],
                "speed_options":[{"mode":"standard","availability":"available"}]},
                {"model":"primary","provider":"OpenAI","api_method":"openai-oauth@team","available":true,
                "account":"openai:team","detail":"Team login","reasoning_efforts":["medium","high"],
                "speed_options":[{"mode":"standard","availability":"available"},{"mode":"fast","availability":"available"}]},
                {"model":"secondary","provider":"OpenAI","api_method":"openai-oauth@team","available":true,
                "account":"openai:team","detail":"Second model","reasoning_efforts":["medium","high"],
                "speed_options":[{"mode":"standard","availability":"available"},{"mode":"fast","availability":"available"}]}
            ]);
            Some(match q["req"].as_str()? {
                "hello" => {
                    let mut caps = vec![
                        "sessions",
                        "runtime_info",
                        "draft_model_catalog",
                        "routing_v1",
                        "route_pin_v1",
                        "runtime_commands",
                    ];
                    if case != Scenario::Legacy {
                        caps.push("route_pin_settings_v1");
                    }
                    json!({"ev":"hello_ok","version":1,"server":"test","capabilities":caps})
                }
                "list_draft_models" => {
                    catalog_reads += 1;
                    if case == Scenario::Stale && catalog_reads > 1 {
                        routes[1]["available"] = json!(false);
                    }
                    json!({"ev":"draft_models","current":model,"routes":routes})
                }
                "get_routing_view" => {
                    json!({"ev":"routing_view","view":{"mode":"auto","paid":"off","accounts":[
                        {"id":"openai:team","kind":"subscription","on_limit":"ask","windows":[
                            {"window":"5h","unit":"percent","used":15.0,"resets_at":2200000000u64},
                            {"window":"1w","unit":"tokens","used":4600.0,"limit":10000.0}]}
                    ]}})
                }
                "get_runtime_info" => {
                    json!({"ev":"runtime_info","session_id":"root","provider":"OpenAI","model":model,
                "account_label":serving,"auth_method":"oauth","reasoning_effort":effort,"speed_mode":speed,
                "speed_options":routes[1]["speed_options"],"routes":routes})
                }
                "set_model" => {
                    let (identity, selected) = q["model"].as_str()?.split_once(':')?;
                    model = selected.to_owned();
                    serving = identity.strip_prefix("openai-oauth@")?.to_owned();
                    json!({"ev":"model_switch","session_id":"root","model":model,"state":"applied"})
                }
                "set_reasoning_effort" => {
                    if case != Scenario::UnconfirmedEffort {
                        effort = q["effort"].clone();
                    }
                    json!({"ev":"ok"})
                }
                "set_speed_mode" => {
                    speed = q["speed_mode"].clone();
                    json!({"ev":"speed_mode_changed","session_id":"root","speed_mode":speed,"speed_options":routes[1]["speed_options"]})
                }
                "routing_intent" => {
                    let action = &q["action"];
                    assert_eq!(q["session_id"], "root");
                    match action["action"].as_str().unwrap() {
                        "pin_route" => {
                            pin = action.clone();
                            pin["scope"] = json!("session");
                            if case == Scenario::Mismatch {
                                pin["account"] = json!("openai:unexpected");
                            }
                        }
                        "route_pin_status" => {
                            if case == Scenario::Removed {
                                pin = Value::Null;
                            }
                        }
                        "unpin_route" => {
                            pin = if matches!(case, Scenario::Server | Scenario::ServerAfterAuto) {
                                server.clone()
                            } else {
                                Value::Null
                            }
                        }
                        other => panic!("unexpected route mutation: {other}"),
                    }
                    json!({"ev":"route_pin_status","pin":pin})
                }
                _ => return None,
            })
        },
        run,
    )
}

fn team() -> Command {
    serde_json::from_value(json!({"kind":"route","account":"openai:team",
        "provider":"OpenAI","api_method":"openai-oauth@team","model":"primary"}))
    .unwrap()
}

fn secondary(observed: &str) -> Command {
    serde_json::from_value(json!({"kind":"route","account":"openai:team",
        "provider":"OpenAI","api_method":"openai-oauth@team","observed_model":observed,"model":"secondary"})).unwrap()
}

#[test]
fn first_explicit_model_and_account_do_not_require_a_server_default() {
    let trace = host(Scenario::Normal, |w| {
        w.view.session_id = None;
        w.command(Command::Models).unwrap();
        w.view.model = None;
        w.view.default_model = None;
        assert!(w.command(secondary("primary")).is_err());
        w.command(team()).unwrap();
        assert_eq!(w.view.pending_model.as_deref(), Some("primary"));
        assert_eq!(w.view.pending_account.as_deref(), Some("openai:team"));
    });
    assert!(
        trace
            .iter()
            .all(|q| q["req"] == "list_draft_models" || q["req"] == "get_routing_view")
    );
}

#[test]
fn desktop_route_resolves_the_same_account_before_the_first_send_or_stays_offline() {
    for (peer, case) in [
        ("lab", Scenario::Normal),
        ("other", Scenario::Normal),
        ("lab", Scenario::Stale),
    ] {
        let good = peer == "lab" && case == Scenario::Normal;
        let trace = host(case, |w| {
            w.view.session_id = None;
            w.view.host_id = Some(peer.into());
            w.view.restore_route(
                DraftRoute {
                    model: Some("openai-oauth@team:primary".into()),
                    effort: Some("high".into()),
                    ..Default::default()
                },
                Some("lab"),
            );
            w.command(Command::Models).unwrap();
            if peer == "lab" {
                assert_eq!(w.view.pending_model.as_deref(), Some("primary"));
                assert_eq!(w.view.pending_account.as_deref(), Some("openai:team"));
                assert_eq!(w.view.draft_route().effort.as_deref(), Some("high"));
            } else {
                assert!(w.view.route_blocked);
            }
            let result = w.command(first_prompt());
            assert_eq!(result.is_ok(), good, "{result:?}");
        });
        for request in [
            "create_session",
            "set_model",
            "set_reasoning_effort",
            "send_message",
        ] {
            assert_eq!(
                trace.iter().filter(|event| event["req"] == request).count(),
                usize::from(good),
                "{request}"
            );
        }
        if good {
            let req = trace.iter().find(|q| q["req"] == "set_model").unwrap();
            assert_eq!(req["model"], "openai-oauth@team:primary");
        }
    }
}

#[test]
fn current_model_guards_cross_model_account_changes_in_both_draft_and_session() {
    let trace = host(Scenario::Normal, |w| {
        w.view.session_id = None;
        w.command(Command::Models).unwrap();
        assert!(w.command(secondary("wrong")).is_err());
        w.command(secondary("primary")).unwrap();
        assert_eq!(w.view.pending_model.as_deref(), Some("secondary"));
        assert!(w.view.account.is_none());
        w.command(Command::CancelModel).unwrap();
        w.view.session_id = Some("root".into());
        w.command(Command::Models).unwrap();
        assert!(w.command(secondary("wrong")).is_err());
        w.view.running = true;
        assert!(w.command(secondary("primary")).is_err());
        w.view.running = false;
        w.command(secondary("primary")).unwrap();
        assert_eq!(w.view.model.as_deref(), Some("secondary"));
        assert_eq!(w.view.serving_account.as_deref(), Some("openai:team"));
        w.command(Command::Effort {
            effort: "high".into(),
        })
        .unwrap();
        w.command(Command::Speed {
            mode: api::SpeedMode::Fast,
        })
        .unwrap();
        assert!(w.command(secondary("primary")).is_err());
    });
    assert_eq!(trace.iter().filter(|q| q["req"] == "set_model").count(), 1);
    assert_eq!(
        trace
            .iter()
            .filter(|q| q["action"]["action"] == "pin_route")
            .count(),
        1
    );
    let trace = host(Scenario::Server, |w| {
        w.command(Command::Models).unwrap();
        assert!(w.command(secondary("primary")).is_err());
    });
    assert!(!trace.iter().any(|q| q["req"] == "set_model"));
}

#[test]
fn serving_account_uses_the_reported_credential_not_another_providers_same_label() {
    let mut v = View {
        account:Some("team".into()), model:Some("shared".into()),
        auth_method:Some("oauth".into()), provider:Some("Claude".into()),
        routes:serde_json::from_value(json!([
            {"model":"shared","provider":"Anthropic","api_method":"claude-oauth@team","account":"claude:team","available":true,"detail":"One"},
            {"model":"shared","provider":"OpenAI","api_method":"openai-oauth@team","account":"openai:team","available":true,"detail":"Two"}
        ])).unwrap(),..View::default()
    };
    v.resolve_account();
    assert_eq!(v.serving_account.as_deref(), Some("claude:team"));
    v.auth_method = Some("api_key".into());
    v.resolve_account();
    assert!(v.serving_account.is_none());
}

fn select(w: &mut Worker) {
    w.view.session_id = None;
    w.command(Command::Models).unwrap();
    assert_eq!(w.view.default_model.as_deref(), Some("primary"));
    assert_eq!(w.view.draft_efforts, ["medium"]);
    assert_eq!(w.view.routing["accounts"][0]["windows"][0]["used"], 15.0);
    assert_eq!(
        w.view.routing["accounts"][0]["windows"][1]["limit"],
        10000.0
    );
    w.command(team()).unwrap();
    assert_eq!(w.view.pending_account.as_deref(), Some("openai:team"));
    assert!(w.view.account.is_none());
    assert!(w.view.session_id.is_none());
}

#[test]
fn restoring_a_draft_account_requires_the_same_verified_host() {
    let trace = host(Scenario::Normal, |w| {
        select(w);
        w.command(Command::Speed {
            mode: api::SpeedMode::Fast,
        })
        .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let store = crate::profile::Store::open(temp.path().join("profile")).unwrap();
        let mut draft = store.load("draft:alias:pane").unwrap();
        draft.text = "Keep the text".into();
        draft.files.push("note.txt".into());
        draft.cwd = "/project-a".into();
        draft.context_folders.paths.push("/project-b".into());
        draft.route = w.view.draft_route();
        store.save("draft:alias:pane", &mut draft).unwrap();
        let saved = draft.route.clone();
        for reported in [None, Some("new-host")] {
            w.view.host_id = reported.map(str::to_owned);
            w.view.restore_route(saved.clone(), None);
            w.command(Command::Models).unwrap();
            assert!(w.view.route_blocked);
            assert!(w.view.pending_account.is_none() && w.view.speed.is_none());
            assert!(
                w.command(Command::Speed {
                    mode: api::SpeedMode::Standard
                })
                .is_err()
            );
            assert!(
                w.command(Command::Effort {
                    effort: "medium".into()
                })
                .is_err()
            );
            assert!(w.command(first_prompt()).is_err());
            w.command(team()).unwrap();
            assert!(!w.view.route_blocked);
            assert_eq!(w.view.pending_account, saved.account);
        }
        w.view.restore_route(saved.clone(), Some("old-host"));
        assert!(w.view.route_blocked);
        draft.route = w.view.draft_route();
        store.save("draft:alias:pane", &mut draft).unwrap();
        let reopened = store.load("draft:alias:pane").unwrap();
        assert!(reopened.route.blocked);
        assert_eq!(reopened.text, "Keep the text");
        assert_eq!(reopened.files, [PathBuf::from("note.txt")]);
        assert_eq!(reopened.cwd, "/project-a");
        assert_eq!(reopened.context_folders.paths, ["/project-b"]);
        w.command(Command::CancelModel).unwrap();
        assert_eq!(w.view.draft_route(), DraftRoute::default());
        w.view.restore_route(saved.clone(), Some("new-host"));
        assert_eq!(w.view.draft_route(), saved);
    });
    assert!(
        trace
            .iter()
            .all(|q| q["req"] == "list_draft_models" || q["req"] == "get_routing_view")
    );
}

#[test]
fn draft_route_is_private_restorable_and_checked_before_send() {
    let trace = host(Scenario::Normal, |w| {
        select(w);
        assert_eq!(w.view.draft_efforts, ["medium", "high"]);
        w.command(Command::Effort {
            effort: "high".into(),
        })
        .unwrap();
        w.command(Command::Speed {
            mode: api::SpeedMode::Fast,
        })
        .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let store = crate::profile::Store::open(tmp.path().join("profiles")).unwrap();
        let mut saved = store.load("host:one").unwrap();
        saved.route = w.view.draft_route();
        store.save("host:one", &mut saved).unwrap();
        assert_eq!(store.load("host:one").unwrap().route, saved.route);
        assert_eq!(store.load("host:two").unwrap().route, DraftRoute::default());
        w.command(first_prompt()).unwrap();
        assert_eq!(w.view.draft_route(), DraftRoute::default());
        assert_eq!(w.view.account.as_deref(), Some("team"));
        assert_eq!(w.view.route_pin.as_ref().unwrap().account, "openai:team");
        assert!(w.view.pending_account.is_none());
        assert_eq!(w.view.effort.as_deref(), Some("high"));
        assert_eq!(w.view.speed, Some(api::SpeedMode::Fast));
    });
    let ops = trace
        .iter()
        .map(|q| q["req"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        ops,
        [
            "list_draft_models",
            "get_routing_view",
            "list_draft_models",
            "create_session",
            "routing_intent",
            "set_model",
            "routing_intent",
            "set_reasoning_effort",
            "set_speed_mode",
            "ping",
            "get_runtime_info",
            "routing_intent",
            "send_message"
        ]
    );
    assert_eq!(trace[4]["action"]["action"], "route_pin_status");
    assert_eq!(trace[5]["model"], "openai-oauth@team:primary");
    assert_eq!(trace[6]["action"]["action"], "pin_route");
    assert_eq!(trace[11]["action"]["action"], "route_pin_status");
}

#[test]
fn stale_or_unconfirmed_pin_holds_first_prompt_without_fallback() {
    for case in [Scenario::Stale, Scenario::Mismatch, Scenario::Removed] {
        let trace = host(case, |w| {
            select(w);
            assert!(w.command(first_prompt()).is_err());
            if case == Scenario::Stale {
                assert!(w.view.session_id.is_none());
            }
            assert!(w.view.route_blocked);
            assert!(
                w.command(Command::Send {
                    text: "Retry".into()
                })
                .is_err()
            );
        });
        assert!(trace.iter().all(|q| q["req"] != "send_message"));
    }
}

#[test]
fn server_control_precedes_first_draft_and_same_model_account_changes() {
    for draft in [true, false] {
        let trace = host(Scenario::Server, |w| {
            if draft {
                select(w);
                assert!(
                    w.command(first_prompt())
                        .unwrap_err()
                        .contains("Review the server route")
                );
                assert!(!w.view.route_blocked);
                assert!(w.view.pending_account.is_none());
            } else {
                w.command(Command::Models).unwrap();
            }
            assert!(w.command(team()).is_err());
            assert!(w.command(route(None)).is_err());
            assert_eq!(
                w.view.route_pin.as_ref().unwrap().scope,
                sdk::RoutingRoutePinScope::Server
            );
        });
        assert!(!trace.iter().any(|q| matches!(
            q["req"].as_str(),
            Some("set_model" | "send_message" | "set_speed_mode" | "set_reasoning_effort")
        )));
        assert!(
            trace
                .iter()
                .filter(|q| q["req"] == "routing_intent")
                .all(|q| q["action"]["action"] == "route_pin_status")
        );
    }
}

#[test]
fn session_pin_replaces_only_this_session_and_auto_reveals_the_server_pin() {
    let trace = host(Scenario::ServerAfterAuto, |w| {
        w.command(Command::Models).unwrap();
        assert!(w.view.route_pin.is_none());
        w.view.running = true;
        assert!(w.command(team()).is_err());
        w.view.running = false;
        w.command(team()).unwrap();
        assert_eq!(
            w.view.route_pin.as_ref().unwrap().scope,
            sdk::RoutingRoutePinScope::Session
        );
        w.command(route(None)).unwrap();
        assert_eq!(
            w.view.route_pin.as_ref().unwrap().scope,
            sdk::RoutingRoutePinScope::Server
        );
        assert_eq!(w.view.account.as_deref(), Some("team"));
        assert_eq!(
            w.view.route_pin.as_ref().unwrap().account,
            "openai:standard"
        );
    });
    assert!(
        !trace
            .iter()
            .any(|q| q["req"] == "create_session" || q["req"] == "send_message")
    );
}

#[test]
fn legacy_pin_never_offers_unenforceable_settings_and_auto_restores_choices() {
    let trace = host(Scenario::Legacy, |w| {
        select(w);
        assert!(w.view.draft_efforts.is_empty());
        assert!(!w.view.speed_available(api::SpeedMode::Fast));
        assert!(
            w.command(Command::Speed {
                mode: api::SpeedMode::Fast
            })
            .is_err()
        );
        w.command(route(None)).unwrap();
        assert!(w.view.pending_account.is_none());
        assert_eq!(w.view.draft_efforts, ["medium"]);
        let mut other = w.view.routes[1].clone();
        other.provider = "proxy".into();
        w.view.routes.push(other);
        assert!(w.command(route(Some("openai:team"))).is_err());
        w.command(team()).unwrap();
    });
    assert_eq!(trace.len(), 2);
}

#[test]
fn unchanged_runtime_effort_after_ack_does_not_claim_success() {
    let trace = host(Scenario::UnconfirmedEffort, |w| {
        w.command(Command::Models).unwrap();
        w.command(team()).unwrap();
        assert!(
            w.command(Command::Effort {
                effort: "high".into()
            })
            .is_err()
        );
        assert_eq!(w.view.effort.as_deref(), Some("medium"));
        assert!(w.view.route_blocked);
        assert!(
            w.command(Command::Send {
                text: "Held".into()
            })
            .is_err()
        );
    });
    assert!(trace.iter().all(|q| q["req"] != "send_message"));
}

#[test]
fn previously_unseen_server_override_holds_once_without_requiring_an_illegal_unpin() {
    let trace = host(Scenario::Server, |w| {
        w.view.session_id = None;
        assert!(
            w.command(first_prompt())
                .unwrap_err()
                .contains("Review the server route")
        );
        assert!(!w.view.route_blocked);
        assert_eq!(
            w.view.route_pin.as_ref().unwrap().scope,
            sdk::RoutingRoutePinScope::Server
        );
        w.command(Command::Send {
            text: "Reviewed".into(),
        })
        .unwrap();
    });
    assert_eq!(
        trace.iter().filter(|q| q["req"] == "send_message").count(),
        1
    );
    assert!(trace.iter().all(|q| q["action"]["action"] != "unpin_route"));
}

#[test]
#[ignore = "run astra/fixtures/paired_workspace.py --routes with both private test binaries"]
fn paired_account_routes() {
    let base = PathBuf::from(std::env::var_os("ASTRA_PAIRED_WORKSPACE").unwrap());
    assert_eq!(base.canonicalize().unwrap(), base);
    assert_eq!(base.parent(), Some(Path::new("/private/tmp")));
    assert!(
        base.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("z-edit-")
    );
    assert_eq!(std::env::var("JCODE_TEST_SESSION").unwrap(), "1");
    let connect = || {
        let client = JcodeClient::connect_with(
            Box::new(sdk::UnixTransport::connect(&base.join("routes.sock")).unwrap()),
            sdk::ConnectOptions {
                ensure_runtime: false,
                request_timeout: Some(Duration::from_secs(20)),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(client.supports("route_pin_settings_v1"));
        Worker::new(client, 1, Arc::new(AtomicU64::new(1)), true, false)
    };
    let mut first = connect();
    let mut second = connect();
    let open = |w: &mut Worker, label: &str| {
        w.command(Command::Models).unwrap();
        assert!(w.view.session_id.is_none());
        assert!(w.view.routing.is_object());
        let account = format!("openai:{label}");
        let model = w
            .view
            .routes
            .iter()
            .filter(|r| r.available && r.account.as_ref() == Some(&account))
            .max_by_key(|r| (r.model == "gpt-5.4", r.reasoning_efforts.is_some()))
            .expect("private OpenAI account not in the draft catalog")
            .clone();
        w.command(Command::SetModel {
            model: model.model.clone(),
        })
        .unwrap();
        w.command(route(Some(&account))).unwrap();
        let (effort, mode) = if label == "fixture-b" {
            ("high", api::SpeedMode::Fast)
        } else {
            ("low", api::SpeedMode::Standard)
        };
        assert_eq!(
            w.view.speed_available(api::SpeedMode::Fast),
            label == "fixture-b"
        );
        w.command(Command::Effort {
            effort: effort.into(),
        })
        .unwrap();
        w.command(Command::Speed { mode }).unwrap();
        let draft = w.check_draft_route().unwrap();
        // Stop before Send. Only the model and account operations run on
        // the same session connection a real first turn would use.
        assert!(w.view.session_id.is_none());
        let stream = w.client.events(None);
        let attached = w
            .client
            .create_session(Some(base.join("project").to_str().unwrap().into()))
            .unwrap();
        w.bound(attached, false, stream);
        w.apply_draft_route(draft).unwrap();
        w.check_session_pin().unwrap();
        assert_eq!(w.view.serving_account.as_ref(), Some(&account));
        assert_eq!(w.view.route_pin.as_ref().unwrap().account, account);
        assert_eq!(w.view.effort.as_deref(), Some(effort));
        assert_eq!(w.view.speed, Some(mode));
    };
    open(&mut first, "fixture-b");
    open(&mut second, "fixture-a");
    assert_ne!(first.view.session_id, second.view.session_id);
    first.check_session_pin().unwrap();
    first.runtime_info().unwrap();
    assert_eq!(first.view.speed, Some(api::SpeedMode::Fast));
    assert_eq!(first.view.effort.as_deref(), Some("high"));
    first.command(route(None)).unwrap();
    assert!(first.view.route_pin.is_none());
    second.check_session_pin().unwrap();
    second.runtime_info().unwrap();
    assert_eq!(second.view.speed, Some(api::SpeedMode::Standard));
    assert_eq!(second.view.effort.as_deref(), Some("low"));
    assert_eq!(
        second.view.route_pin.as_ref().unwrap().account,
        "openai:fixture-a"
    );
    std::fs::write(base.join("routes-checked"), "ok").unwrap();
}
