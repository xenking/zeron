use super::*;

fn catalog() -> Value {
    json!({"ev":"draft_models","current":"gpt","routes":[
        {"model":"gpt","provider":"OpenAI","api_method":"openai-oauth@work",
         "account":"openai:work","detail":"Work","available":true},
        {"model":"claude","provider":"Anthropic","api_method":"claude-oauth@work",
         "account":"claude:work","detail":"Work","available":true},
        {"model":"gpt","provider":"OpenAI","api_method":"openai-api",
         "account":"openai:key","detail":"Key","available":true},
        {"model":"gpt","provider":"OpenAI","api_method":"openai-oauth@bad",
         "account":"openai:bad","detail":"Duplicate","available":true},
        {"model":"gpt","provider":"OpenAI","api_method":"openai-oauth@missing",
         "account":"openai:missing","detail":"Unknown","available":true},
        {"model":"gpt","provider":"proxy","api_method":"openai-oauth@other",
         "account":"openai:other","detail":"Wrong provider","available":true},
        {"model":"gpt","provider":"OpenAI","api_method":"openai-oauth@work",
         "account":"openai:diff","detail":"Wrong method","available":true}
    ]})
}

fn usage() -> Value {
    let snapshot = |label: &str| {
        json!({
            "label":label,"email":"private@other.test","exhausted":false,"five_hour_ratio":0.25
        })
    };
    json!({"ev":"account_usage",
    "anthropic":[snapshot("work")],
    "providers":[
        {"provider_name":"private@other.test","error":false,
        "account":{"provider":"openai","label":"work","display_name":"hidden@mail.test","plan":"Team","kind":"credits"},
        "limits":[{"name":"Fast (5h)","usage_percent":37.25}],
        "credits":{"unit":"usd","state":"known","balance":42.5,"limit":100,"resets_at":"2030-01-01T00:00:00Z"}},
        {"provider_name":"OpenCode Go (API key) [work]","error":false,
        "limits":[{"name":"Monthly","usage_percent":84.5},{"name":"invalid","usage_percent":-1}]},
        {"provider_name":"unrelated@hidden.test","error":false,"limits":[],"credits":{"unit":"credits","state":"known","balance":55}},
        {"provider_name":"Other","error":false,"limits":[],
        "account":{"provider":"openai","label":"foreign","display_name":"private@other.test","kind":"subscription"}}
    ],
    "openai":[
        {"label":"work","email":"hidden@mail.test","exhausted":false,
        "banked_resets":3,"banked_usable":1,"primary_label":"5-hour","five_hour_ratio":0.5,"five_hour_resets_at":"2030-01-01T00:00:00Z",
        "secondary_label":"7d","seven_day_ratio":0.125,"seven_day_resets_at":"not a date",
        "additional_windows":[{"label":"Spark (5h)","usage_ratio":1.0},
            {"label":"invalid","usage_ratio":1.5},{"label":"some@hidden.test","usage_ratio":0.8}]},
        snapshot("work@example.org"),snapshot("other"),snapshot("diff"),snapshot("key"),
        snapshot("bad"),snapshot("bad"),
        {"label":"missing","exhausted":false,"five_hour_ratio":0.0,"error":"private-server-error"}
    ]})
}

fn wait(w: &mut Worker) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !w.poll_account_usage() {
        assert!(Instant::now() < deadline, "provider refresh stalled");
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!w.view.account_usage_loading);
}

// The independent connection blocks until our foreground catalog has made a
// second round trip. A shared stream would deadlock this test.
fn check_refresh(
    host: &'static str,
    before_reply: impl FnOnce(&mut Worker),
    done: impl FnOnce(&mut Worker),
) {
    let trace = exercise_with(
        |req| match req["req"].as_str()? {
            "hello" => Some(
                json!({"ev":"hello_ok","version":1,"server":"test","capabilities":[
                    "routing_v1","sessions","draft_model_catalog","openrig_self_host_id=test"
                ]}),
            ),
            "list_draft_models" => Some(catalog()),
            _ => None,
        },
        |w| {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("background");
            let listener = UnixListener::bind(&socket).unwrap();
            w.usage_profile = Some(Profile::Local { socket });
            w.view.session_id = None;
            w.command(Command::Models).unwrap();
            assert!(w.view.account_usage_available);
            listener.set_nonblocking(true).unwrap();
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            listener.set_nonblocking(false).unwrap();
            let (ready, started) = mpsc::channel();
            let (finish, go) = mpsc::channel();
            let peer = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut requests = Vec::new();
                for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                    let Ok(line) = line else { break };
                    let req: Value = serde_json::from_str(&line).unwrap();
                    let method = req["req"].as_str().unwrap();
                    requests.push(method.to_owned());
                    let mut reply = match method {
                        "hello" => {
                            json!({"ev":"hello_ok","version":1,"server":"test","capabilities":[
                                "routing_v1",format!("openrig_self_host_id={host}")
                            ]})
                        }
                        "ping" => json!({"ev":"pong"}),
                        "get_routing_view" => json!({"ev":"routing_view","view":{
                            "mode":"auto","paid":"off","api_keys":[{"provider":"opencode-go","keys":[{
                                "account":"opencode-go:work","source":"stored","active":true,"routed":true,
                                "windows":[{"window":"month","unit":"percent","used":84.5}]
                            }]}]
                        }}),
                        "get_account_usage" => {
                            ready.send(()).unwrap();
                            go.recv_timeout(Duration::from_secs(3)).unwrap();
                            usage()
                        }
                        _ => panic!("unexpected background operation {method}"),
                    };
                    reply["v"] = json!(1);
                    reply["reply_to"] = req["id"].clone();
                    writeln!(stream, "{reply}").unwrap();
                }
                requests
            });
            let refresh = serde_json::from_value(json!({"kind":"refresh_account_usage"})).unwrap();
            w.command(refresh).unwrap();
            assert!(w.view.account_usage_loading);
            if host == "test" {
                started.recv_timeout(Duration::from_secs(3)).unwrap();
                assert!(w.command(Command::RefreshAccountUsage).is_err());
                w.command(Command::Refresh).unwrap();
                before_reply(w);
                finish.send(()).unwrap();
            }
            wait(w);
            assert!(w.view.session_id.is_none());
            done(w);
            let methods = peer.join().unwrap();
            if host == "test" {
                assert_eq!(
                    methods,
                    ["hello", "ping", "get_account_usage", "get_routing_view"]
                );
            } else {
                assert_eq!(methods, ["hello", "ping"]);
            }
        },
    );
    assert!(trace.iter().all(|v| matches!(
        v["req"].as_str(),
        Some("list_draft_models" | "get_routing_view" | "list_sessions")
    )));
}

#[test]
fn opening_usage_or_routing_only_reads_cached_limits() {
    let snapshot = json!({"ev":"routing_view","view":{
        "mode":"auto","paid":"off","accounts":[
            {"id":"openai:work","kind":"subscription","on_limit":"ask","windows":[
                {"window":"5h","unit":"percent","used":75.0,"resets_at":4103700000_i64},
                {"window":"1w","unit":"percent","used":40.0,"resets_at":1}]},
            {"id":"claude:review@not-real.test","kind":"subscription","on_limit":"ask",
             "windows":[{"window":"1w","unit":"percent","used":7.0}]},
            {"id":"openai:foreign","kind":"subscription","on_limit":"ask",
             "windows":[{"window":"1w","unit":"percent","used":6.0}]}
        ]
    }});
    let trace = exercise_with(
        move |req| (req["req"] == "get_routing_view").then(|| snapshot.clone()),
        |w| {
            let mut entries = catalog()["routes"].clone();
            entries[1]["account"] = json!("claude:review@not-real.test");
            entries[1]["api_method"] = json!("claude-oauth@review@not-real.test");
            w.view.routes = serde_json::from_value(entries).unwrap();
            for panel in ["usage", "routing", "usage"] {
                w.command(Command::Details {
                    panel: panel.into(),
                })
                .unwrap();
            }
            let details = &w.view.details;
            assert_eq!(details["session_id"], "root");
            assert_eq!(details["command"], "usage");
            assert_eq!(details["data"]["openai"][0]["five_hour_ratio"], 0.75);
            assert!(details["data"]["openai"][0]["seven_day_ratio"].is_null());
            assert_eq!(details["data"]["anthropic"][0]["seven_day_ratio"], 0.07);
            assert!(details["message"].as_str().unwrap().contains("5h 25% left"));
            assert!(!details.to_string().contains("not-real.test"));
            assert!(!details.to_string().contains("foreign"));
            assert!(w.session.usage.is_none());
        },
    );
    assert_eq!(trace.len(), 2);
    assert!(trace.iter().all(|req| req["req"] == "get_routing_view"));
}

#[test]
fn legacy_usage_does_not_fall_back_to_runtime_provider_requests() {
    let trace = exercise(|w| {
        w.client
            .capabilities
            .retain(|name| name != sdk::ROUTING_CAPABILITY);
        w.command(Command::Details {
            panel: "usage".into(),
        })
        .unwrap();
        assert_eq!(w.view.details["message"], "No cached OAuth limits.");
        assert!(w.session.usage.is_none());
    });
    assert!(trace.is_empty());
}

#[test]
fn explicit_refresh_only_publishes_exact_oauth_windows_and_keeps_chat_responsive() {
    check_refresh(
        "test",
        |w| {
            w.command(Command::Details {
                panel: "usage".into(),
            })
            .unwrap();
            assert_eq!(w.view.details["message"], "No cached OAuth limits.");
        },
        |w| {
            assert_eq!(w.view.account_usage_error, None);
            let report = &w.view.details["data"]["openai"][0];
            assert_eq!(report["five_hour_ratio"], 0.5);
            assert_eq!(report["seven_day_ratio"], 0.125);
            assert_eq!(report["additional_windows"][0]["label"], "Spark (5h)");
            let windows = &w.view.account_windows;
            assert_eq!(windows.len(), 2);
            assert_eq!(windows["claude:work"][0].used, 25.0);
            let openai = &windows["openai:work"];
            assert_eq!(openai.len(), 3);
            assert_eq!(openai[0].window, "5h");
            assert_eq!(openai[0].used, 50.0);
            assert_eq!(openai[0].resets_at, Some(1893456000));
            assert_eq!(openai[1].window, "1w");
            assert_eq!(openai[1].used, 12.5);
            assert_eq!(openai[1].resets_at, None);
            assert_eq!(openai[2].window, "Spark (5h)");
            let reports = &w.view.account_reports;
            let team = reports
                .iter()
                .find(|r| r["account"] == "openai:work")
                .unwrap();
            assert_eq!(team["credits"]["balance"], 42.5);
            assert_eq!(team["credits"]["resets_at"], 1893456000);
            assert_eq!(team["windows"][0]["used"], 37.25);
            assert_eq!(team["banked"], 3);
            assert_eq!(team["usable"], 1);
            assert_eq!(team["plan"], "Team");
            assert_eq!(reports[0]["provider"], "OpenCode Go (API key) [work]");
            assert!(reports[0]["account"].is_null());
            assert_eq!(reports[0]["windows"].as_array().unwrap().len(), 1);
            assert_eq!(
                w.view.routing["api_keys"][0]["keys"][0]["windows"][0]["used"],
                84.5
            );
            let public = json!(w.view).to_string();
            for secret in [
                "foreign",
                "other.test",
                "example.org",
                "mail.test",
                "hidden.test",
                "private-server-error",
            ] {
                assert!(!public.contains(secret));
            }
            w.view.routes.clear();
            w.usage_catalog();
            assert!(w.view.account_windows.is_empty());
            assert!(w.view.account_reports.is_empty());
            assert!(!w.view.account_usage_available);
            assert_eq!(w.view.details["message"], "No cached OAuth limits.");
            assert_eq!(w.view.details["data"]["openai"], json!([]));
            assert!(w.command(Command::RefreshAccountUsage).is_err());
        },
    );
}

#[test]
fn mismatched_host_is_rejected_before_a_provider_request() {
    check_refresh(
        "other",
        |_| {},
        |w| {
            assert!(w.view.account_usage_error.is_some());
            assert!(w.view.account_windows.is_empty());
        },
    );
}

#[test]
fn late_refresh_cannot_publish_in_another_session() {
    check_refresh(
        "test",
        |w| w.current.store(2, Ordering::Release),
        |w| {
            assert!(w.view.account_usage_error.is_none());
            assert!(w.view.account_windows.is_empty());
        },
    );
}

#[test]
fn anonymous_local_socket_cannot_authorize_a_second_connection() {
    exercise(|w| {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("replacement");
        let listener = UnixListener::bind(&socket).unwrap();
        w.usage_profile = Some(Profile::Local { socket });
        w.view.routes = serde_json::from_value(catalog()["routes"].clone()).unwrap();
        w.usage_catalog();
        assert!(!w.view.account_usage_available);
        assert!(w.command(Command::RefreshAccountUsage).is_err());
        assert!(w.session.usage.is_none());
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    });
}

#[test]
fn read_only_and_managed_cannot_trigger_provider_network_calls() {
    exercise(|w| {
        w.client
            .capabilities
            .push("openrig_self_host_id=known".into());
        w.usage_profile = Some(Profile::Local {
            socket: "/unreachable".into(),
        });
        w.view.routes = serde_json::from_value(catalog()["routes"].clone()).unwrap();
        for private in [false, true] {
            w.private = private;
            w.view.read_only = !private;
            w.usage_catalog();
            assert!(!w.view.account_usage_available);
            assert!(w.command(Command::RefreshAccountUsage).is_err());
            assert!(!w.view.account_usage_loading);
        }
    });
}

#[test]
fn api_key_only_catalog_can_refresh_without_any_oauth_route() {
    exercise(|w| {
        w.client
            .capabilities
            .push("openrig_self_host_id=test".into());
        w.usage_profile = Some(Profile::Local {
            socket: "/unused".into(),
        });
        w.view.routes = serde_json::from_value(json!([{
            "provider":"OpenCode Go", "model":"deepseek", "api_method":"opencode-go",
            "account":"opencode-go", "available":true, "detail":"API key"
        }]))
        .unwrap();
        w.usage_catalog();
        assert!(w.view.account_usage_available);
        assert!(w.session.usage.is_none());
    });
}
