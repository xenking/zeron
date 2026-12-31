use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
};

fn fixture(
    version: u32,
    host: &'static str,
    closed_after_send: bool,
) -> (Profile, thread::JoinHandle<Vec<Value>>) {
    let socket = std::env::temp_dir().join(format!("a-{}.sock", &Uuid::new_v4().to_string()[..12]));
    let listener = UnixListener::bind(&socket).unwrap();
    let profile = Profile::Local {
        socket: socket.clone(),
    };
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut trace = Vec::new();
        for line in BufReader::new(stream.try_clone().unwrap()).lines() {
            let Ok(line) = line else {
                break;
            };
            let request: Value = serde_json::from_str(&line).unwrap();
            let id = request["id"].clone();
            let session =
                json!({"session_id":"same","title":host,"status":"idle","working_dir":"/project"});
            let event = match request["req"].as_str().unwrap() {
                "hello" if host == "dictation" => {
                    json!({"ev":"hello_ok","version":version,"server":"fixture","capabilities":["sessions","transcribe_v1"]})
                }
                "transcribe_audio" if host == "dictation" => {
                    json!({"ev":"error","code":"transcription_unavailable",
                        "message":"Sign in to your Jcode account to use account transcription (private detail)"})
                }
                "hello" => {
                    json!({"ev":"hello_ok","version":version,"server":"fixture","capabilities":["sessions","streaming","queued_prompts","history_row_ids","session_search","routing_v1",format!("openrig_self_host_id={host}")]})
                }
                "ping" => json!({"ev":"pong"}),
                "list_sessions" => {
                    if host == "burst" {
                        // Emit before the explicit list reply so the reader
                        // has queued the entire burst when catalog returns.
                        for index in 0..550 {
                            let delta = json!({"v":1,"ev":"text_delta","session_id":"same",
                                "message_id":"burst","text":format!("{index}ж ")});
                            writeln!(stream, "{delta}").unwrap();
                        }
                    }
                    if host == "slow" && !trace.iter().any(|r: &Value| r["req"] == "list_sessions")
                    {
                        trace.push(request);
                        continue;
                    }
                    json!({"ev":"sessions","sessions":[session,{"session_id":"worker","parent_session_id":"same","status":"idle"}]})
                }
                "attach_session" => {
                    if host == "held" && !trace.iter().any(|r| r["req"] == "attach_session") {
                        trace.push(request);
                        let rejection = json!({"v":1, "reply_to":id, "ev":"error", "code":"unknown_session",
                            "message":"Failed to restore session: Session same still has a runtime owner"});
                        writeln!(stream, "{rejection}").unwrap();
                        continue;
                    }
                    if host == "surfaces" {
                        let view = jcode_applet_types::compile_express(
                            r#"root = ReviewChange("Check", "Patch", "f42")"#,
                        )
                        .unwrap();
                        let event = json!({"v":1,"ev":"applet_state","session_id":"same","snapshot":{"instances":[{
                            "id":"review","applet":"jcode.agent",
                            "scope":{"kind":"session","session_id":"same"},
                            "placement":{"kind":"inline","session_id":"same","anchor":{"kind":"end"}},
                            "document":{"title":"Review","revision":7,"view":view,"state":{"version":"one"}}
                        }]}});
                        writeln!(stream, "{event}").unwrap();
                        let other = json!({"v":1,"ev":"applet_state","session_id":"unrelated","snapshot":{}});
                        writeln!(stream, "{other}").unwrap();
                    }
                    if host == "egress" {
                        for event in [
                            json!({"v":1,"ev":"connection_phase","session_id":"same","phase":"waiting for egress proxy 'test': timed out"}),
                            json!({"v":1,"ev":"connection_phase","session_id":"unrelated","phase":"streaming"}),
                        ] {
                            writeln!(stream, "{event}").unwrap();
                        }
                    }
                    for event in [
                        json!({"v":1,"ev":"session_recovery","session_id":"same","continuation_message":"never resubmit","reconnect_notice":"Resuming"}),
                        json!({"v":1,"ev":"ask_request","session_id":"same","request_id":"q","tool_call_id":"t","revision":2,"questions":[{"question":"Pick","options":[{"label":"A"},{"label":"B"}]}]}),
                        json!({"v":1,"ev":"ask_request","session_id":"same","request_id":"owner","tool_call_id":"o","kind":"hook_approval","revision":1,"questions":[{"question":"Approve?","options":[{"label":"A"},{"label":"B"}]}]}),
                        json!({"v":1,"ev":"routing_gate","session_id":"elsewhere","gate_id":"unrelated","reason":"wait","options":[]}),
                    ] {
                        writeln!(stream, "{event}").unwrap();
                    }
                    json!({"ev":"attached","session":session,"pending_ask_ids":["q","owner"]})
                }
                "get_history" => {
                    json!({"ev":"history","session_id":"same","messages":[{"role":"user","content":host,"id":"real:1"}]})
                }
                "get_queued_prompts" => {
                    json!({"ev":"queued_prompts","session_id":"same","prompts":[{"client_id":"p","content":"later","mode":"after_yield"}]})
                }
                "applet_action" if host == "surfaces" => json!({"ev":"ok"}),
                "ask_response" | "detach_session" => json!({"ev":"ok"}),
                "retry_egress" => {
                    let next = json!({"v":1,"ev":"connection_phase","session_id":"same","phase":"retrying (2/4)"});
                    writeln!(stream, "{next}").unwrap();
                    json!({"ev":"ok"})
                }
                "send_message" => {
                    trace.push(request);
                    if closed_after_send {
                        break;
                    }
                    for event in [
                        json!({"v":1,"ev":"message_accepted","session_id":"same"}),
                        json!({"v":1,"ev":"text_delta","session_id":"same","message_id":"m","text":"incomplete"}),
                        json!({"v":1,"ev":"text_done","session_id":"same","message_id":"m"}),
                        json!({"v":1,"ev":"text_replace","session_id":"same","message_id":"m","text":"A\u{1f603}"}),
                        json!({"v":1,"ev":"text_delta","session_id":"same","message_id":"m","text":"\u{4e00}"}),
                        json!({"v":1,"ev":"ask_closed","session_id":"same","request_id":"owner","closure":{"outcome":"answered","by":"another client"}}),
                    ] {
                        writeln!(stream, "{event}").unwrap();
                    }
                    continue;
                }
                other => panic!("Unexpected operation: {other}"),
            };
            trace.push(request);
            let mut reply = event;
            reply["v"] = json!(1);
            reply["reply_to"] = id;
            if writeln!(stream, "{reply}").is_err() {
                break;
            }
        }
        std::fs::remove_file(socket).unwrap();
        trace
    });
    (profile, server)
}

fn until(h: &mut Harness, condition: impl Fn(&View) -> bool) {
    for _ in 0..600 {
        h.poll();
        if condition(&h.view) {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("timeout: {} {:?}", h.view.status, h.view.error)
}

fn open(
    host: &'static str,
    close: bool,
    read_only: bool,
) -> (Harness, thread::JoinHandle<Vec<Value>>) {
    let (profile, server) = fixture(1, host, close);
    let mut h = Harness::default();
    h.connect(profile);
    until(&mut h, |v| v.catalog.len() == 2);
    assert!(h.open_bound("same", "another-host", read_only).is_err());
    h.open_bound("same", host, read_only).unwrap();
    until(&mut h, |v| {
        v.rows.len() == 1 && v.decisions.len() == 2 && v.queue.len() == 1
    });
    assert_eq!(h.view.rows[0].text, host);
    (h, server)
}

#[test]
fn surfaces_harness_binds_click_to_session_and_sends_exactly_one_typed_action() {
    for read_only in [true, false] {
        let (mut h, server) = open("surfaces", false, read_only);
        until(&mut h, |v| v.surfaces.len() == 1);
        let card = json!(h.view.surfaces[0]);
        let command = || {
            serde_json::from_value::<Command>(json!({
                "kind":"surface", "session":"same", "card":card["id"], "revision":"7",
                "control":card["view"]["children"][2]["control"], "values":{"note":"Ready"}
            }))
            .unwrap()
        };
        if read_only {
            assert_eq!(card["disabled"], true);
            assert!(h.dispatch(command()).is_err());
        } else {
            h.dispatch(command()).unwrap();
            h.dispatch(command()).unwrap();
            until(&mut h, |v| {
                v.error
                    .as_deref()
                    .is_some_and(|e| e.contains("current card"))
            });
        }
        h.disconnect();
        assert!(h.view.surfaces.is_empty());
        let trace = server.join().unwrap();
        assert_eq!(trace[0]["supports_applets"], true);
        assert_eq!(trace[0]["supports_user_response"], true);
        assert_eq!(trace[0]["supports_inline_html"], true);
        let actions = trace
            .iter()
            .filter(|v| v["req"] == "applet_action")
            .collect::<Vec<_>>();
        assert_eq!(actions.len(), usize::from(!read_only));
        if let Some(action) = actions.first() {
            assert_eq!(action["session_id"], "same");
            assert_eq!(action["instance"], "review");
            assert_eq!(action["source_key"], "approve");
            assert_eq!(
                action["action"],
                json!({"action":"review.approve","args":{"change_id":"f42"}})
            );
            assert_eq!(action["state"], json!({"note":"Ready","version":"one"}));
        }
    }
}

#[test]
fn owner_conflict_reads_saved_messages_and_close_cancels_resume() {
    let (profile, server) = fixture(1, "held", false);
    let mut h = Harness::default();
    h.connect(profile);
    until(&mut h, |v| !v.catalog.is_empty());
    h.open("same", false).unwrap();
    until(&mut h, |v| v.read_only && !v.rows.is_empty());
    assert_eq!(h.view.rows[0].text, "held");
    assert!(h.dispatch(Command::Cancel).is_err());
    h.close();
    until(&mut h, |v| v.status == "Connected");
    thread::sleep(Duration::from_millis(1100));
    h.disconnect();
    let requests = server.join().unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r["req"] == "attach_session")
            .count(),
        1
    );
    assert!(!requests.iter().any(|r| r["req"] == "detach_session"));
}

#[test]
fn owner_retry_reuses_client_and_reconciles_history_before_write() {
    let (profile, server) = fixture(1, "held", false);
    let mut h = Harness::default();
    h.connect(profile);
    until(&mut h, |v| !v.catalog.is_empty());
    h.open("same", false).unwrap();
    until(&mut h, |v| v.read_only && !v.rows.is_empty());
    until(&mut h, |v| !v.read_only && v.queue.len() == 1);
    assert_eq!(h.view.rows.len(), 1);
    assert_eq!(h.view.decisions.len(), 2);
    h.disconnect();
    let requests = server.join().unwrap();
    assert_eq!(requests.iter().filter(|r| r["req"] == "hello").count(), 1);
    assert_eq!(
        requests
            .iter()
            .filter(|r| r["req"] == "attach_session")
            .count(),
        2
    );
    assert_eq!(
        requests
            .iter()
            .filter(|r| r["req"] == "detach_session")
            .count(),
        1
    );
}

#[test]
fn account_dictation_sdk_refusal_never_retries_or_creates_a_turn() {
    let (profile, server) = fixture(1, "dictation", false);
    let mut h = Harness::default();
    h.connect(profile);
    until(&mut h, |v| v.catalog.len() == 2);
    h.dispatch(Command::Transcribe {
        wav: crate::voice::wav16(&[0; 800], 16_000).unwrap(),
    })
    .unwrap();
    assert!(h.view.transcribing);
    until(&mut h, |v| !v.transcribing);
    let issue = h.view.voice_error.as_deref().unwrap();
    assert!(issue.contains("signed-in Jcode account") && !issue.contains("private detail"));
    assert!(h.view.error.is_none() && h.view.transcript.is_none());
    assert_eq!(h.view.transcript_id, 0);
    h.disconnect();
    let wire = server.join().unwrap();
    let operations: Vec<_> = wire
        .iter()
        .map(|entry| entry["req"].as_str().unwrap())
        .collect();
    assert_eq!(
        operations,
        ["hello", "ping", "list_sessions", "transcribe_audio"]
    );
}

#[test]
fn guarded_hello_rejects_wrong_major_before_catalog() {
    let (profile, server) = fixture(2, "one", false);
    let mut h = Harness::default();
    h.connect(profile);
    until(&mut h, |v| v.error.is_some());
    assert!(!h.view.online);
    assert!(h.view.unsupported_protocol);
    assert_eq!(h.view.error.as_deref(), Some(UNSUPPORTED_PROTOCOL));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn only_version_refusals_are_reported_as_an_incompatible_pair() {
    for (kind, unsupported) in [
        (
            sdk::ErrorKind::Harness(api::ErrorCode::UnsupportedVersion),
            true,
        ),
        (sdk::ErrorKind::Paired(sdk::PairedFailure::TooOld), true),
        (sdk::ErrorKind::Paired(sdk::PairedFailure::Revoked), false),
        (sdk::ErrorKind::Protocol, false),
        (sdk::ErrorKind::Timeout, false),
    ] {
        let error = reason(sdk::Error::new(kind, "untrusted peer text"));
        let status = offline(7, error);
        assert_eq!(status.unsupported_protocol, unsupported);
        if unsupported {
            assert_eq!(status.error.as_deref(), Some(UNSUPPORTED_PROTOCOL));
        }
    }
}

#[test]
fn same_id_different_machines_and_read_only_fleet_detach() {
    let (mut first, a) = open("one", false, true);
    let (mut second, b) = open("two", false, true);
    first.open_bound("same", "one", true).unwrap();
    assert!(
        first
            .dispatch(Command::Send {
                text: "forbidden".into()
            })
            .is_err()
    );
    assert!(first.dispatch(Command::Cancel).is_err());
    assert!(first.open("same", false).is_err());
    assert_ne!(first.view.rows[0].text, second.view.rows[0].text);
    first.close();
    until(&mut first, |v| v.status == "Connected");
    assert!(first.view.rows.is_empty() && first.view.decisions.is_empty());
    first.disconnect();
    second.disconnect();
    for server in [a, b] {
        let trace = server.join().unwrap();
        assert_eq!(
            trace
                .iter()
                .filter(|r| r["req"] == "attach_session")
                .count(),
            1
        );
        assert_eq!(trace.last().unwrap()["req"], "detach_session");
        assert_eq!(
            trace[0]["client"],
            format!("astra-zgx/{}", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn typed_revision_owner_only_and_utf8_correction() {
    let (mut h, server) = open("one", false, false);
    let answer = |id: &str, revision| Command::Answer {
        id: id.into(),
        revision,
        choice: "A".into(),
        comment: "test".into(),
    };
    h.dispatch(answer("ask:q", 1)).unwrap();
    until(&mut h, |v| v.error.is_some());
    h.dispatch(answer("ask:owner", 1)).unwrap();
    h.dispatch(answer("ask:q", 2)).unwrap();
    until(&mut h, |v| v.decisions.len() == 1);
    h.dispatch(Command::Send {
        text: "message".into(),
    })
    .unwrap();
    assert!(
        h.dispatch(Command::Send {
            text: "message".into()
        })
        .is_err()
    );
    until(&mut h, |v| v.decisions.is_empty() && v.rows.len() == 3);
    assert_eq!(h.view.rows[2].text, "A\u{1f603}\u{4e00}");
    assert_eq!(h.view.delivery, "Accepted");
    h.disconnect();
    let trace = server.join().unwrap();
    let answers: Vec<_> = trace
        .iter()
        .filter(|r| r["req"] == "ask_response")
        .collect();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["response"]["revision"], 2);
    assert_eq!(answers[0]["response"]["answers"][0]["selected"][0], "A");
    assert_eq!(
        trace.iter().filter(|r| r["req"] == "send_message").count(),
        1
    );
}

#[test]
fn disconnect_between_write_and_acceptance_hides_history_without_a_replay() {
    let (mut h, server) = open("one", true, false);
    h.dispatch(Command::Send {
        text: "once".into(),
    })
    .unwrap();
    until(&mut h, |v| !v.online);
    assert_eq!(h.view.delivery, "Unconfirmed");
    assert!(h.view.rows.is_empty() && h.view.catalog.is_empty() && h.view.decisions.is_empty());
    assert!(h.client().is_none());
    assert_eq!(
        server
            .join()
            .unwrap()
            .iter()
            .filter(|r| r["req"] == "send_message")
            .count(),
        1
    );
}

#[test]
fn rejects_insecure_remote_and_unverified_local_targets() {
    assert!(
        Profile::Iroh {
            target: "x".into(),
            relay_urls: vec!["http://localhost".into()]
        }
        .dial()
        .is_err()
    );
    assert!(
        Profile::Paired {
            origin: "http://127.0.0.1".into(),
            token: "example".into(),
            revocation: PathBuf::new(),
        }
        .dial()
        .is_err()
    );
    assert!(
        Profile::Local {
            socket: "relative".into()
        }
        .dial()
        .is_err()
    );
    assert!(
        Profile::Private {
            socket: std::env::temp_dir(),
            device: 0,
            inode: 0
        }
        .dial()
        .is_err()
    );
}

#[test]
fn bound_host_is_checked_before_catalog_and_seats_do_not_list() {
    let (profile, server) = fixture(1, "one", false);
    let mut h = Harness::default();
    h.connect_bound(profile, Some("two".into()), true);
    until(&mut h, |view| view.error.is_some());
    assert!(!h.view.online);
    assert_eq!(server.join().unwrap().len(), 2);
    let (profile, server) = fixture(1, "one", false);
    h.connect_bound(profile, Some("one".into()), true);
    until(&mut h, |view| view.online);
    assert!(h.view.read_only);
    h.open_bound("same", "one", true).unwrap();
    until(&mut h, |view| !view.rows.is_empty());
    assert!(h.client().is_none());
    h.disconnect();
    let trace = server.join().unwrap();
    assert_ne!(trace[0]["supports_applets"], true);
    assert_ne!(trace[0]["supports_user_response"], true);
    assert_ne!(trace[0]["supports_inline_html"], true);
    assert!(!trace.iter().any(|r| r["req"] == "list_sessions"));
}

#[test]
fn only_an_attached_writable_egress_wait_can_request_a_probe() {
    let (mut h, server) = open("egress", false, false);
    until(&mut h, |v| v.egress.is_some());
    assert_eq!(
        h.view.egress.as_deref(),
        Some("waiting for egress proxy 'test': timed out")
    );
    h.dispatch(Command::RetryEgress).unwrap();
    until(&mut h, |v| {
        v.egress.is_none() && v.status == "retrying (2/4)"
    });
    assert!(h.dispatch(Command::RetryEgress).is_err());
    h.disconnect();
    let trace = server.join().unwrap();
    let probes: Vec<_> = trace
        .iter()
        .filter(|r| r["req"] == "retry_egress")
        .collect();
    assert_eq!(probes.len(), 1);
    assert_eq!(probes[0]["session_id"], "same");
    assert!(!trace.iter().any(|r| r["req"] == "send_message"));

    let (mut h, server) = open("egress", false, true);
    until(&mut h, |v| v.egress.is_some());
    assert!(h.dispatch(Command::RetryEgress).is_err());
    h.close();
    until(&mut h, |v| v.session_id.is_none() && v.egress.is_none());
    h.disconnect();
    assert!(
        !server
            .join()
            .unwrap()
            .iter()
            .any(|r| r["req"] == "retry_egress")
    );
}

#[test]
fn timed_out_catalog_retries_read_only_on_the_same_connection() {
    let (Profile::Local { socket }, server) = fixture(1, "slow", false) else {
        unreachable!()
    };
    let options = sdk::ConnectOptions {
        request_timeout: Some(Duration::from_millis(150)),
        ensure_runtime: false,
        ..Default::default()
    };
    let stream = sdk::UnixTransport::connect(&socket).unwrap();
    let client = JcodeClient::connect_with(Box::new(stream), options).unwrap();
    let mut worker = Worker::new(client, 1, Arc::new(AtomicU64::new(1)), true, false);
    let (tx, rx) = mpsc::sync_channel(1);
    let (updates, snapshots) = mpsc::channel();
    let background =
        thread::spawn(move || worker.run(rx, &|v| updates.send((Instant::now(), v)).unwrap()));
    let mut timeout = None;
    loop {
        let (published, view) = snapshots.recv_timeout(Duration::from_secs(3)).unwrap();
        if view.error.is_some() {
            timeout = Some(published);
        }
        if !view.catalog.is_empty() {
            assert!(view.error.is_none());
            assert!(published.duration_since(timeout.unwrap()) >= Duration::from_millis(400));
            break;
        }
    }
    drop(tx);
    background.join().unwrap();
    let trace = server.join().unwrap();
    assert_eq!(
        trace
            .iter()
            .map(|r| r["req"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["hello", "list_sessions", "list_sessions"]
    );
}

#[test]
fn attach_can_finish_before_sender_publishes_generation() {
    let (profile, server) = fixture(1, "fast", false);
    let mut h = Harness::default();
    h.connect(profile);
    until(&mut h, |v| v.catalog.len() == 2);
    let generation = h.view.generation + 1;
    // Model a descheduled sender immediately after a successful try_send.
    // The worker must be able to fetch history before the UI thread resumes.
    h.binding
        .as_ref()
        .unwrap()
        .actions
        .try_send((
            generation,
            Action::Open {
                id: "same".into(),
                host: Some("fast".into()),
                read_only: false,
            },
        ))
        .unwrap();
    h.view.clear_session(generation);
    until(&mut h, |v| !v.rows.is_empty() || v.error.is_some());
    assert_eq!(h.view.error, None);
    assert_eq!(h.view.rows[0].text, "fast");
    assert_eq!(
        h.binding.as_ref().unwrap().current.load(Ordering::Acquire),
        generation
    );
    h.disconnect();
    let trace = server.join().unwrap();
    assert_eq!(
        trace
            .iter()
            .filter(|r| r["req"] == "attach_session")
            .count(),
        1
    );
}

#[test]
fn full_batches_yield_to_commands_without_sleep_and_preserve_every_delta() {
    let (Profile::Local { socket }, server) = fixture(1, "burst", false) else {
        unreachable!()
    };
    let stream = sdk::UnixTransport::connect(&socket).unwrap();
    let options = sdk::ConnectOptions {
        ensure_runtime: false,
        ..Default::default()
    };
    let client = JcodeClient::connect_with(Box::new(stream), options).unwrap();
    let mut worker = Worker::new(client, 1, Arc::new(AtomicU64::new(1)), true, false);
    worker.attach(1, "same", Some("burst"), false).unwrap();
    worker.catalog().unwrap();
    for _ in 0..2 {
        let published = worker.view.clone();
        let rows = json!(published.rows);
        assert!(Arc::ptr_eq(&worker.view.rows.0, &published.rows.0));
        assert_eq!(worker.pump_events(), (true, Duration::ZERO));
        assert_eq!(json!(published.rows), rows);
        assert!(!Arc::ptr_eq(&worker.view.rows.0, &published.rows.0));
        assert!(Arc::ptr_eq(&worker.view.catalog.0, &published.catalog.0));
    }
    let snapshot = worker.view.clone();
    let catalog = json!(snapshot.catalog);
    worker.view.catalog[0].title.push_str(" changed");
    assert_eq!(json!(snapshot.catalog), catalog);
    assert!(!Arc::ptr_eq(&worker.view.catalog.0, &snapshot.catalog.0));
    assert!(Arc::ptr_eq(&worker.view.rows.0, &snapshot.rows.0));
    let idle = Duration::from_millis(25);
    assert_eq!(worker.pump_events(), (true, idle));
    assert_eq!(worker.pump_events(), (false, idle));
    let expected: String = (0..550).map(|i| format!("{i}ж ")).collect();
    let text: String = worker
        .view
        .rows
        .iter()
        .filter(|row| row.role == "assistant")
        .map(|row| row.text.as_str())
        .collect();
    assert_eq!(text, expected);
    drop(worker);
    assert!(
        !server
            .join()
            .unwrap()
            .iter()
            .any(|r| r["req"] == "send_message")
    );
}
