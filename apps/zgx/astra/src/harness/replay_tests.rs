//! Protocol fragments, stable IDs, busy owners and late events in a synthetic transcript.
use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
};

fn page(request: &Value) -> Value {
    let clean = request["clean_chat"] == true;
    let end = request["before"]
        .as_str()
        .map_or(402, |cursor| cursor.parse::<usize>().unwrap());
    let start = end.saturating_sub(112);
    let mut parts = vec![];
    for i in (start..end).rev() {
        if clean && i % 3 == 0 {
            continue;
        }
        let mut msg =
            json!({"role":"assistant","id":format!("s:{i}"),"content":format!("Line {i} 🦀")});
        if i % 3 == 0 {
            msg["role"] = json!("tool");
            msg["tool"] = json!({"id":format!("call-{i}"),"name":"exec","duration_ms":178});
        }
        if i == 400 {
            msg["role"] = json!("user");
            msg["author"] = json!({"kind":"agent","session":"child"});
            msg["content"] = json!("Одобрено");
        }
        if i == 401 {
            msg["content"] = json!("Привет 😃一");
        }
        let data = json!({"message":msg,"images":[]}).to_string();
        let chunk = json!({"index":i,"start":0,"total":data.len(),"text":data});
        parts.push(chunk.clone());
        if i == 400 {
            parts.push(chunk);
        }
    }
    json!({"ev":"history_page","session_id":"s","fragments":parts,"before":(start>0).then(||(start+1).to_string())})
}
pub(super) fn exercise(test: impl FnOnce(&mut Worker)) -> Vec<Value> {
    exercise_pages(false, page, test)
}

pub(super) fn exercise_pages(
    trace_capability: bool,
    serve: impl Fn(&Value) -> Value + Send + 'static,
    test: impl FnOnce(&mut Worker),
) -> Vec<Value> {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("test");
    let listener = UnixListener::bind(&path).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut trace = vec![];
        for line in BufReader::new(stream.try_clone().unwrap()).lines() {
            let Ok(line) = line else { break };
            let req: Value = serde_json::from_str(&line).unwrap();
            let mut response = match req["req"].as_str().unwrap() {
                "hello" => {
                    let mut capabilities = vec![
                        "sessions",
                        "bounded_history_v1",
                        "clean_history_v1",
                        "history_row_ids",
                        "background_tasks_v1",
                        "file_attachments_v1",
                    ];
                    if trace_capability {
                        capabilities.push("history_trace_v1");
                    }
                    json!({"ev":"hello_ok","version":1,"server":"synthetic","capabilities":capabilities})
                }
                "cancel_rollout" => json!({"ev":"ok"}),
                "send_message" => {
                    trace.push(req);
                    continue;
                }
                "get_history_page" => serve(&req),
                "watch_background_tasks" => {
                    json!({"ev":"background_tasks","session_id":"s","snapshot":{
                        "tasks":[{"task_id":"t","label":"Build","status":"failed","started_at":"2020-01-01","stalled":false,"can_cancel":false,"duration_secs":2.1,"exit_code":7}],
                        "output":req["task_id"].as_str().map(|id|json!({"task_id":id,"tail":"failed once","truncated":true}))
                    }})
                }
                other => panic!("unexpected {other}"),
            };
            response["v"] = json!(1);
            response["reply_to"] = req["id"].clone();
            writeln!(stream, "{response}").unwrap();
            trace.push(req);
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
    let mut worker = Worker::new(client, 1, Arc::new(AtomicU64::new(1)), true, false);
    worker.view.session_id = Some("s".into());
    test(&mut worker);
    drop(worker);
    server.join().unwrap()
}

// Exercise the production SDK history decoder for synthetic TestApp rows.
impl Row {
    pub(crate) fn replay_for_test(message: Value) -> Self {
        let mut row = None;
        exercise(|worker| row = Some(worker.saved(serde_json::from_value(message).unwrap())));
        row.unwrap()
    }
}

fn event(worker: &mut Worker, ev: Value) {
    worker.event(serde_json::from_value(ev).unwrap())
}

#[test]
fn long_clean_full_history_overlaps_unicode_and_authors_survive_stream_replay() {
    for message_id in [Some("new"), None] {
        exercise(|w| {
            w.view.clean = true;
            w.history(false).unwrap();
            while w.view.earlier {
                w.command(Command::Earlier).unwrap();
            }
            assert_eq!(w.view.rows.len(), 268);
            assert!(w.view.rows.iter().all(|r| r.role != "tool"));
            let last = w.view.rows.last().unwrap().clone();
            assert_eq!(last.id, "s:401");
            assert_eq!(last.text, "Привет 😃一");
            assert_eq!(w.view.rows[266].role, "Agent child");
            assert!(w.view.decisions.is_empty());
            w.command(Command::Clean {
                enabled: false,
                anchor: Some("s:28".into()),
            })
            .unwrap();
            assert!(w.view.rows.iter().any(|row| row.id == "s:28"));
            while w.view.earlier {
                w.command(Command::Earlier).unwrap();
            }
            assert_eq!(w.view.rows.len(), 402);
            assert!(
                w.view
                    .rows
                    .iter()
                    .enumerate()
                    .all(|(i, r)| r.id == format!("s:{i}"))
            );
            assert_eq!(w.view.rows[399].detail["tool"]["duration_ms"], 178);
            // A byte cursor left over from "a" lies inside the following
            // multi-byte character. ReasoningDone is not a text boundary.
            let mut answer = String::new();
            for (block, delta) in [("a", "При"), ("猫", "вет "), ("123", "😃"), ("Я", "一")]
            {
                event(
                    w,
                    json!({"ev":"reasoning_delta","session_id":"s","text":block}),
                );
                event(w, json!({"ev":"reasoning_done","session_id":"s"}));
                event(
                    w,
                    json!({"ev":"text_delta","message_id":message_id,"session_id":"s","text":delta}),
                );
                answer.push_str(delta);
                assert_eq!(w.view.rows.len(), 403);
                assert_eq!(w.view.rows.last().unwrap().text, answer);
            }
            event(
                w,
                json!({"ev":"text_done","message_id":message_id,"session_id":"s"}),
            );
            assert_eq!(answer.as_bytes(), last.text.as_bytes());
            w.history(false).unwrap();
            assert_eq!(w.view.rows.len(), 402);
            assert!(!w.view.earlier);
            assert_eq!(
                w.view.rows.iter().filter(|r| r.text == last.text).count(),
                1
            );
            assert_eq!(w.view.rows.last().unwrap().id, last.id);
        });
    }
}

#[test]
fn refreshing_a_later_turn_keeps_the_readers_page_and_next_cursor() {
    for clean in [false, true] {
        for (appended, resets_cursor) in [(4, false), (145, false), (4_000, true)] {
            let mut tail = 402;
            let latest = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(tail));
            let incoming = latest.clone();
            exercise_pages(
                false,
                move |req| {
                    let mut req = req.clone();
                    if req["before"].is_null() {
                        req["before"] = json!(incoming.load(Ordering::SeqCst).to_string());
                    }
                    page(&req)
                },
                |w| {
                    w.view.clean = clean;
                    w.history(false).unwrap();
                    w.history(true).unwrap();
                    let oldest = w.view.rows[0].id.clone();
                    let cursor = w.session.before.clone();
                    tail += appended;
                    latest.store(tail, Ordering::SeqCst);
                    w.history(false).unwrap();
                    let expected = (0..tail)
                        .filter(|i| !clean || i % 3 != 0)
                        .map(|i| format!("s:{i}"))
                        .collect::<Vec<_>>();
                    if resets_cursor {
                        // The budget was exhausted before we found an overlap.
                        // No permanent refresh error or gap is allowed.
                        assert!(w.view.earlier);
                        assert_ne!(w.session.before, cursor);
                        assert_eq!(w.view.rows.last().map(|r| &r.id), expected.last());
                    } else {
                        assert_eq!(w.view.rows[0].id, oldest);
                        assert_eq!(w.session.before, cursor);
                    }
                    while w.view.earlier {
                        w.history(true).unwrap();
                    }
                    assert!(w.view.rows.iter().map(|r| &r.id).eq(expected.iter()));
                },
            );
        }
    }
}

#[test]
fn clean_server_history_keeps_the_live_tool_and_its_error() {
    exercise(|w| {
        w.view.clean = true;
        w.history(false).unwrap();
        event(
            w,
            json!({"ev":"tool_start","session_id":"s","call_id":"c","name":"exec"}),
        );
        event(
            w,
            json!({"ev":"tool_output_delta","session_id":"s","call_id":"c","delta":"prefix"}),
        );
        event(
            w,
            json!({"ev":"tool_done","session_id":"s","call_id":"c","name":"exec","output":" tail","error":"exit 7"}),
        );
        let row = w.view.rows.last().unwrap();
        assert_eq!(row.id, "tool:c");
        assert_eq!(row.text, "prefix tail");
        assert_eq!(row.detail["error"], "exit 7");
        assert_eq!(row.detail["failed"], true);
    });
}

#[test]
fn completed_tools_ignore_late_chunks_and_task_output_checks_scope() {
    let trace = exercise(|w| {
        event(
            w,
            json!({"ev":"tool_start","session_id":"s","call_id":"c","name":"exec"}),
        );
        event(
            w,
            json!({"ev":"tool_output_delta","session_id":"s","call_id":"c","delta":"sample"}),
        );
        let done = json!({"ev":"tool_done","session_id":"s","call_id":"c","name":"exec","output":"sample","error":"exit 7"});
        event(w, done.clone());
        event(w, done);
        event(
            w,
            json!({"ev":"tool_output_delta","session_id":"s","call_id":"c","delta":"late"}),
        );
        assert_eq!(w.view.rows.len(), 1);
        // A repeated suffix is real data. The name and error belong to metadata.
        assert_eq!(w.view.rows[0].text, "samplesample");
        assert_eq!(w.view.rows[0].detail["error"], "exit 7");
        w.command(Command::TaskOutput { task_id: None }).unwrap();
        let output = || Command::TaskOutput {
            task_id: Some("t".into()),
        };
        assert!(
            w.command(Command::TaskOutput {
                task_id: Some("foreign".into())
            })
            .is_err()
        );
        w.view.read_only = true;
        assert!(w.command(output()).is_err());
        w.view.read_only = false;
        w.command(output()).unwrap();
        assert_eq!(w.view.background["output"]["tail"], "failed once");
        assert_eq!(w.view.background["tasks"][0]["exit_code"], 7);
        event(
            w,
            json!({"ev":"background_tasks","session_id":"s","snapshot":{"tasks":[],"output":{"task_id":"wrong","tail":"private","truncated":false}}}),
        );
        assert!(w.view.background["output"].is_null());
    });
    assert_eq!(trace.len(), 3);
}

#[test]
fn late_queue_snapshot_does_not_resurrect_a_delivered_or_removed_id() {
    exercise(|w| {
        let old = json!({"ev":"queued_prompts","session_id":"s","prompts":[{"client_id":"old","content":"first","mode":"after_yield"}]});
        event(w, old.clone());
        assert_eq!(w.view.queue.len(), 1);
        w.delivered(&["old".into()]);
        event(w, old);
        assert!(w.view.queue.is_empty());
        event(
            w,
            json!({"ev":"queued_prompts","session_id":"s","prompts":[{"client_id":"new","content":"first","mode":"after_yield"}]}),
        );
        assert_eq!(w.view.queue[0].id, "new");
    });
}

#[test]
fn rollout_release_is_scoped_and_never_cancels_the_turn_or_sends_a_prompt() {
    let trace = exercise(|worker| {
        worker.view.running = true;
        let hold = |session: &str, cancellable: bool| {
            json!({
                "ev":"rollout_admission","session_id":session,
                "hold":{"phase":"checkpointing","rollout_id":"r2","cancellable":cancellable,
                        "blockers":[],"deadline_unix_ms":2_000_000_000_000_u64}
            })
        };
        let cancel = |id: &str| Command::CancelRollout { id: id.to_owned() };
        event(worker, hold("other", true));
        assert!(worker.view.rollout.is_none());
        event(worker, hold("s", false));
        assert!(worker.command(cancel("r2")).is_err());
        assert!(
            worker
                .command(Command::Send {
                    text: "keep this draft".into()
                })
                .unwrap_err()
                .contains("checkpoint")
        );
        event(worker, hold("s", true));
        assert!(worker.command(cancel("r1")).is_err());
        worker.command(cancel("r2")).unwrap();
        assert!(worker.command(cancel("r2")).is_err());
        assert!(worker.view.rollout.is_some() && worker.view.running);
        event(
            worker,
            json!({"ev":"rollout_admission","session_id":"s","hold":null}),
        );
        assert!(worker.view.rollout.is_none() && worker.view.running);
    });
    assert_eq!(trace.len(), 2);
    assert_eq!(trace[1]["req"], "cancel_rollout");
    assert_eq!(trace[1]["session_id"], "s");
    assert_eq!(trace[1]["rollout_id"], "r2");
}

#[test]
fn tool_results_preserve_exact_wire_bytes_and_only_successful_file_receipts() {
    exercise(|w| {
        let sample = "a".repeat(8191) + "🦀\n\t repeated 🦀\n";
        let saved = |w: &mut Worker, name: &str, error: bool| {
            let wire = json!({"role":"tool", "id":"s:1","content":sample,
                "tool":{"id":"c","name":name,"duration_ms":42,"is_error":error}});
            w.saved(serde_json::from_value(wire).unwrap())
        };
        let stored = saved(w, "exec", true);
        assert_eq!(stored.text, sample);
        assert_eq!(stored.detail["tool"]["is_error"], true);
        assert_eq!(
            saved(w, "edit", false).file_receipt(),
            format!("edit\n{sample}")
        );
        assert!(saved(w, "write", true).file_receipt().is_empty());
        assert!(stored.file_receipt().is_empty());

        for ev in [
            json!({"ev":"tool_start","name":"exec"}),
            json!({"ev":"tool_input_delta","delta":"{\"command\":"}),
            json!({"ev":"tool_input_delta","delta":"\"build\"}"}),
            json!({"ev":"tool_exec","name":"exec"}),
            json!({"ev":"tool_output_delta","delta":&sample[..8191]}),
            json!({"ev":"tool_done","name":"exec","output":&sample[8191..],"error":"failed"}),
            json!({"ev":"tool_start","name":"late"}),
            json!({"ev":"tool_input_delta","delta":"late"}),
            json!({"ev":"tool_token_usage","argument_tokens":2,"result_tokens":100}),
        ] {
            let mut ev = ev;
            ev["session_id"] = json!("s");
            ev["call_id"] = json!("c");
            event(w, ev);
        }
        let row = &w.view.rows[0];
        assert_eq!(row.text, sample);
        assert_eq!(row.detail["name"], "exec");
        assert_eq!(row.detail["input"], r#"{"command":"build"}"#);
        assert_eq!(row.detail["tokens"]["result"], 100);
        assert!(row.detail["observed_ms"].as_u64().is_some());
        assert!(row.file_receipt().is_empty());
    });
}

/// A real SDK connection and a synthetic server with independently controlled
/// request replies, snapshots and persisted delivery receipts.
#[derive(Default)]
struct QueuePeer {
    sends: Vec<Value>,
    snapshots: usize,
    queue: Vec<Value>,
    receipt: Option<String>,
    lose_reply: bool,
    ordinary: usize,
}
type QueueLink = Arc<Mutex<QueuePeer>>;

fn queue_worker<'s>(
    scope: &'s thread::Scope<'s, '_>,
    root: &Path,
    link: &QueueLink,
    host: &str,
) -> Worker {
    let path = root.join(Uuid::new_v4().to_string());
    let socket = UnixListener::bind(&path).unwrap();
    let peer = link.clone();
    scope.spawn(move || {
        let (mut stream, _) = socket.accept().unwrap();
        let mut held = None;
        for line in BufReader::new(stream.try_clone().unwrap()).lines() {
            let Ok(line) = line else { break };
            let req: Value = serde_json::from_str(&line).unwrap();
            let mut p = peer.lock().unwrap();
            let mut reply = match req["req"].as_str().unwrap() {
                "hello" => {
                    json!({"ev":"hello_ok","version":1,"server":"fixture","capabilities":["sessions","streaming","queued_prompts","queued_prompt_mutations_v1","file_attachments_v1","history_row_ids","bounded_history_v1"]})
                }
                "attach_session" => {
                    json!({"ev":"attached","session":{"session_id":"s","title":"Synthetic","status":"idle","working_dir":"/project"}})
                }
                "get_queued_prompts" => {
                    p.snapshots += 1;
                    json!({"ev":"queued_prompts","session_id":"s","prompts":p.queue})
                }
                "get_history_page" => {
                    let fragments = p.receipt.iter().map(|id| {
                        let row = format!("s:queued:{}:123:0:0", json!([id]));
                        let wire = json!({"message":{"role":"user","id":row,"content":"message"},"images":[]}).to_string();
                        json!({"index":0, "start":0, "total":wire.len(), "text":wire})
                    }).collect::<Vec<_>>();
                    json!({"ev":"history_page","session_id":"s","fragments":fragments})
                }
                "queue_prompt" => {
                    p.sends.push(req.clone());
                    if p.lose_reply {
                        held = Some(req["id"].clone());
                        continue;
                    }
                    json!({"ev":"ok"})
                }
                "edit_queued_prompt" => {
                    p.sends.push(req.clone());
                    let item = p
                        .queue
                        .iter_mut()
                        .find(|p| p["client_id"] == req["prompt_id"])
                        .unwrap();
                    for key in ["content", "attachments", "images"] {
                        item[key] = req[key].clone();
                    }
                    json!({"ev":"queued_prompt_edited","session_id":"s","prompt_id":req["prompt_id"],"outcome":"edited"})
                }
                "remove_queued_prompt" => {
                    json!({"ev":"queued_prompt_removed","session_id":"s","prompt_id":req["prompt_id"],"outcome":"removed"})
                }
                "send_message" => {
                    p.ordinary += 1;
                    continue;
                }
                other => panic!("unexpected {other}"),
            };
            reply["v"] = json!(1);
            reply["reply_to"] = req["id"].clone();
            if writeln!(stream, "{reply}").is_err() {
                break;
            }
            if req["req"] == "remove_queued_prompt"
                && let Some(id) = held.take()
            {
                let prompt = replayed(req["prompt_id"].as_str().unwrap());
                let late = json!({"ev":"queued_prompts","session_id":"s","v":1,"prompts":[prompt]});
                writeln!(stream, "{}", json!({"ev":"ok","v":1,"reply_to":id})).unwrap();
                writeln!(stream, "{late}").unwrap();
            }
        }
    });
    let client = JcodeClient::connect_with(
        Box::new(sdk::UnixTransport::connect(&path).unwrap()),
        sdk::ConnectOptions {
            ensure_runtime: false,
            request_timeout: Some(Duration::from_millis(300)),
            ..Default::default()
        },
    )
    .unwrap();
    let mut worker = Worker::new(client, 1, Arc::new(AtomicU64::new(1)), true, false);
    worker.queue_markers = Some(input::QueueMarkers {
        root: root.join("profile"),
        host: host.into(),
    });
    worker.attach(1, "s", None, false).unwrap();
    worker
}

fn submit_pending(w: &mut Worker) -> String {
    w.command(Command::Compose {
        text: "message".into(),
        mode: "after_yield".into(),
        skill: None,
        pins: vec![],
        files: vec![],
        pastes: vec![],
        context_folders: Default::default(),
        working_dir: None,
    })
    .unwrap();
    w.view.unconfirmed_id.clone().unwrap()
}

fn settle_ack(w: &mut Worker, ready: impl Fn(&Worker) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !ready(w) {
        w.check_ack();
        assert!(
            Instant::now() < deadline,
            "{} {:?}",
            w.view.delivery,
            w.view.error
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn replayed(id: &str) -> Value {
    json!({"client_id":id,"content":"message","mode":"after_yield"})
}

#[test]
fn queue_reply_files_retain_existing_media_and_pastes_without_number_collisions() {
    thread::scope(|scope| {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let link = QueueLink::default();
        let literal = "Show [#reply 1] as text";
        assert_eq!(
            input::append_reply_files(literal.into(), vec![], "[#reply ", &mut vec![], &mut vec![])
                .unwrap(),
            literal
        );
        let mut prompt = replayed("editing");
        prompt["content"] = json!("Old [#file 1] [#image 1] [video 1] [#paste 7]");
        prompt["images"] = json!([["image/png", "b2xk"], ["video/mp4", "b2xk"]]);
        prompt["attachments"] = json!([
            {"type":"file","name":"old.txt","mime":"text/plain","size":3,"data":"b2xk"},
            {"type":"pasted_text","anchor":7,"text":"old paste"}
        ]);
        link.lock().unwrap().queue.push(prompt.clone());
        let mut w = queue_worker(scope, tmp.path(), &link, "first");
        let file = |name: &str, bytes: &[u8]| ReplyFile {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            bytes: bytes.into(),
        };
        let png = b"\x89PNG\r\n\x1a\n";
        let edit = |text: &str| Command::Edit {
            id: "editing".into(),
            text: text.into(),
            files: vec![
                file("new.md", b"note"),
                file("clip.mov", b"mov"),
                file("paste.png", png),
            ],
        };
        for invalid in [
            "[#reply 1]",
            "[#reply 2][#reply 1][#reply 3]",
            "[#reply 1][#reply 2][#reply 4]",
        ] {
            assert!(w.command(edit(invalid)).is_err());
        }
        w.command(edit(
        "[#reply 1] Old [#file 1] [#image 1] [video 1] [#paste 7] [#reply 2] [#reply 3] [#reply 1]",
    ))
    .unwrap();
        let peer = link.lock().unwrap();
        assert_eq!(peer.ordinary, 0);
        let [wire] = peer.sends.as_slice() else {
            panic!("expected exactly one edit")
        };
        assert_eq!(wire["req"], "edit_queued_prompt");
        assert_eq!(wire["prompt_id"], "editing");
        assert_eq!(
            wire["content"],
            "[#file 2] Old [#file 1] [#image 1] [video 1] [#paste 7] [video 2] [#image 2] [#file 2]"
        );
        assert_eq!(
            wire["images"],
            json!([
                ["image/png", "b2xk"],
                ["video/mp4", "b2xk"],
                ["video/quicktime", STANDARD.encode(b"mov")],
                ["image/png", STANDARD.encode(png)]
            ])
        );
        assert_eq!(
            wire["attachments"],
            json!([
                prompt["attachments"][0],prompt["attachments"][1],
                {"type":"file","name":"new.md","mime":"text/markdown","size":4,"data":STANDARD.encode(b"note")}
            ])
        );
        assert_eq!(w.view.queue[0].text, wire["content"]);
        assert_eq!(w.view.queue[0].attachments, 7);
    });
}

#[test]
fn lost_queue_ack_requires_explicit_retry_at_fifteen_seconds_with_identical_id() {
    thread::scope(|scope| {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let link = QueueLink::default();
        link.lock().unwrap().lose_reply = true;
        let mut w = queue_worker(scope, tmp.path(), &link, "first");
        let id = submit_pending(&mut w);
        let retry = || Command::RetryQueue { id: id.clone() };
        settle_ack(&mut w, |w| w.view.delivery == "Unconfirmed");
        let started = w.session.sending.as_ref().unwrap().started;
        w.check_ack_at(started + Duration::from_millis(14999));
        assert!(!w.view.retry_ready && w.command(retry()).is_err());
        w.check_ack_at(started + Duration::from_secs(15));
        assert!(w.view.retry_ready);
        assert!(
            w.command(Command::RetryQueue {
                id: "different".into()
            })
            .is_err()
        );
        assert_eq!(link.lock().unwrap().sends.len(), 1);
        link.lock().unwrap().lose_reply = false;
        w.command(retry()).unwrap();
        assert!(!w.view.retry_ready && w.command(retry()).is_err());
        settle_ack(&mut w, |_| link.lock().unwrap().sends.len() == 2);
        let peer = link.lock().unwrap();
        assert!(peer.sends.iter().all(|r| r["client_id"] == id
            && r["content"] == "message"
            && r["mode"] == "after_yield"));
        drop(peer);
        event(
            &mut w,
            json!({"ev":"queued_prompts","session_id":"s","prompts":[replayed(&id),replayed(&id)]}),
        );
        assert_eq!(w.view.queue.len(), 1);
        assert!(w.view.unconfirmed_id.is_none() && w.command(retry()).is_err());
    });
}

#[test]
fn transport_ok_alone_is_not_delivery_and_history_can_settle_a_lost_ack() {
    thread::scope(|scope| {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        for receipt in [true, false] {
            let link = QueueLink::default();
            let mut w = queue_worker(scope, tmp.path(), &link, "first");
            let id = submit_pending(&mut w);
            settle_ack(&mut w, |_| link.lock().unwrap().snapshots >= 2);
            assert_eq!(w.view.unconfirmed_id.as_ref(), Some(&id));
            assert!(w.view.queue.is_empty());
            let started = w.session.sending.as_ref().unwrap().started;
            w.check_ack_at(started + Duration::from_secs(15));
            if receipt {
                link.lock().unwrap().receipt = Some(id.clone());
            } else {
                link.lock().unwrap().queue = vec![replayed(&id)];
            }
            w.command(Command::RetryQueue { id: id.clone() }).unwrap();
            assert_eq!(link.lock().unwrap().sends.len(), 1);
            assert!(w.view.unconfirmed_id.is_none() && !w.view.retry_ready);
            assert_eq!(
                w.view.delivery,
                if receipt { "Delivered" } else { "Queued" }
            );
            if receipt {
                assert_eq!(w.view.rows.len(), 1);
                event(
                    &mut w,
                    json!({"ev":"queued_prompts","session_id":"s","prompts":[replayed(&id)]}),
                );
                assert!(w.view.queue.is_empty());
            }
        }
    });
}

#[test]
fn explicit_removal_survives_late_snapshot_and_new_sdk_connection_without_saving_messages() {
    thread::scope(|scope| {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let profile = tmp.path().join("profile");
        std::fs::create_dir(&profile).unwrap();
        let link = QueueLink::default();
        link.lock().unwrap().lose_reply = true;
        let mut w = queue_worker(scope, tmp.path(), &link, "first");
        let id = submit_pending(&mut w);
        settle_ack(&mut w, |_| !link.lock().unwrap().sends.is_empty());
        assert!(!w.view.retry_ready);
        assert_eq!(profile.read_dir().unwrap().count(), 0);
        w.command(Command::Remove { id: id.clone() }).unwrap();
        assert_eq!(w.view.delivery, "Removed");
        let mut markers = profile.read_dir().unwrap();
        let marker = markers.next().unwrap().unwrap();
        assert_eq!(marker.metadata().unwrap().len(), 0);
        assert!(!marker.file_name().to_str().unwrap().contains(&id));
        assert!(markers.next().is_none());
        let late = w
            .events
            .as_ref()
            .unwrap()
            .next_timeout(Duration::from_secs(2))
            .unwrap();
        w.event(late);
        w.check_ack();
        assert_eq!(w.view.delivery, "Removed");
        assert!(w.view.queue.is_empty());
        let stale = || json!({"ev":"queued_prompts","session_id":"s","prompts":[replayed(&id)]});
        event(&mut w, stale());
        assert!(w.view.queue.is_empty() && w.view.unconfirmed_id.is_none());
        drop(w);
        link.lock().unwrap().queue = vec![replayed(&id)];
        let mut restarted = queue_worker(scope, tmp.path(), &link, "first");
        assert!(restarted.view.queue.is_empty());
        event(&mut restarted, stale());
        assert!(restarted.view.queue.is_empty());
        assert!(
            restarted
                .command(Command::RetryQueue { id: id.clone() })
                .is_err()
        );
        let other = queue_worker(scope, tmp.path(), &link, "second");
        assert_eq!(other.view.queue[0].id, id);
        assert_eq!(link.lock().unwrap().sends.len(), 1);
    });
}

#[test]
fn a_stop_confirmation_cannot_cross_a_coalesced_turn_boundary() {
    let requests = exercise(|w| {
        w.set_status("generating".into());
        let turn_epoch = w.view.turn_epoch;
        w.set_status("tool_running".into());
        assert_eq!(turn_epoch, w.view.turn_epoch);
        event(w, json!({"ev":"turn_done","session_id":"s","success":true}));
        w.set_status("generating".into());
        assert_ne!(turn_epoch, w.view.turn_epoch);
        assert!(
            w.command(Command::Stop { turn_epoch })
                .unwrap_err()
                .contains("active turn changed")
        );
    });
    assert!(!requests.iter().any(|r| r["req"] == "force_stop_turn"));
}

#[test]
fn terminal_events_clear_the_previous_persistent_deadline_and_fallback() {
    exercise(|w| {
        for (state, end) in [
            (
                json!({"mode":"persistent","started_at":"2026-12-15T00:00:00Z","deadline":"2026-12-15T01:30:00Z"}),
                json!({"ev":"turn_stopped","session_id":"s","reason":"cancelled","message":"Stop"}),
            ),
            (
                json!({"mode":"fell_back_to_max"}),
                json!({"ev":"turn_done","session_id":"s","success":true}),
            ),
        ] {
            w.set_status("generating".into());
            event(
                w,
                json!({"ev":"persistent_turn","session_id":"s","state":state}),
            );
            assert!(w.view.persistent_turn.is_some());
            event(w, json!({"ev":"turn_done","session_id":"another"}));
            assert!(w.view.persistent_turn.is_some());
            event(w, end);
            assert!(!w.view.running);
            w.set_status("generating".into());
            assert!(w.view.persistent_turn.is_none());
        }
    });
}

#[test]
fn observed_turn_timing_requires_an_uninterrupted_accepted_prompt() {
    thread::scope(|scope| {
        for recovery in [false, true] {
            let tmp = tempfile::tempdir_in("/tmp").unwrap();
            let link = QueueLink::default();
            let mut w = queue_worker(scope, tmp.path(), &link, "first");
            w.command(Command::Send {
                text: "once".into(),
            })
            .unwrap();
            settle_ack(&mut w, |_| link.lock().unwrap().ordinary == 1);
            event(&mut w, json!({"ev":"message_accepted","session_id":"s"}));
            w.session.observed_turn.as_mut().unwrap().0 -= Duration::from_secs(12);
            if recovery {
                event(
                    &mut w,
                    json!({"ev":"session_recovery","session_id":"s","continuation_message":"reconnect"}),
                );
            }
            event(
                &mut w,
                json!({"ev":"text_delta","session_id":"s","message_id":"text-1","text":"reply"}),
            );
            event(
                &mut w,
                json!({"ev":"turn_done","session_id":"s","success":true}),
            );
            assert!(w.session.observed_turn.is_none());
            let seconds = w.view.rows.last().unwrap().detail["observed_turn_secs"].as_f64();
            if recovery {
                assert!(seconds.is_none());
                continue;
            }
            assert!(seconds.unwrap() >= 12.);
            assert_eq!(link.lock().unwrap().ordinary, 1);
        }
    });
}

#[test]
fn compaction_events_settle_one_row_and_clear_on_failure() {
    exercise(|w| {
        let start = json!({"ev":"compaction_divider","session_id":"s","content":"compacting…","running":true});
        let finish =
            json!({"ev":"compaction_divider","session_id":"s","content":"compacted\n\nDetail"});
        event(
            w,
            json!({"ev":"compaction_divider","session_id":"other","content":"no"}),
        );
        for ev in [start.clone(), start.clone(), finish.clone(), finish] {
            event(w, ev);
        }
        assert_eq!(w.view.rows.len(), 1);
        assert_eq!(w.view.rows[0].text, "compacted\n\nDetail");
        assert_eq!(w.view.rows[0].detail["running"], false);
        event(w, start);
        event(
            w,
            json!({"ev":"background_progress","session_id":"s","task_id":"context-compaction","done":true,"label":"Context compaction","summary":"compaction failed"}),
        );
        assert_eq!(w.view.rows.len(), 1);
        assert_eq!(w.view.error.as_deref(), Some("compaction failed"));
    });
}

#[test]
fn ordinary_sends_cannot_use_the_queue_retry_path() {
    thread::scope(|scope| {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let link = QueueLink::default();
        let mut w = queue_worker(scope, tmp.path(), &link, "first");
        w.command(Command::Send {
            text: "once".into(),
        })
        .unwrap();
        settle_ack(&mut w, |_| link.lock().unwrap().ordinary == 1);
        let started = w.session.sending.as_ref().unwrap().started;
        w.check_ack_at(started + Duration::from_secs(20));
        assert_eq!(w.view.delivery, "Unconfirmed");
        assert!(
            w.command(Command::RetryQueue { id: "other".into() })
                .is_err()
        );
        assert_eq!(link.lock().unwrap().ordinary, 1);
        assert!(link.lock().unwrap().sends.is_empty());
    });
}

#[test]
fn replayed_delivery_retires_the_prompt_without_echoing_it_or_resetting_the_current_turn() {
    exercise(|w| {
        let turn = (Instant::now(), "active".to_owned());
        w.session.observed_turn = Some(turn.clone());
        let rows = w.view.rows.len();
        for content in [json!("stale retry"), Value::Null] {
            w.view.unconfirmed_id = Some("req1".into());
            event(
                w,
                json!({"ev":"soft_interrupt_injected", "session_id":"s",
                    "client_ids":["req1"], "content":content, "point":"already_delivered"}),
            );
            assert!(w.view.unconfirmed_id.is_none());
            assert_eq!(w.view.rows.len(), rows);
            assert_eq!(w.session.observed_turn.as_ref(), Some(&turn));
        }
    });
}

#[test]
fn machine_injections_and_history_cannot_confirm_a_human_queue_id() {
    exercise(|w| {
        w.view.unconfirmed_id = Some("draft".into());
        let receipt = r#"s:queued:["draft"]:1:0:0"#;
        for (author, display, expected) in [
            (
                json!({"kind":"agent","session":"child"}),
                "user",
                "Agent child",
            ),
            (
                json!({"kind":"automation","source":"review"}),
                "user",
                "Automation review",
            ),
            (Value::Null, "swarm", "swarm"),
            (Value::Null, "background_task", "background_task"),
        ] {
            event(
                w,
                json!({"ev":"soft_interrupt_injected","session_id":"s","content":"Approved",
                "display_role":display,"author":author,"client_ids":["draft"],"point":"D"}),
            );
            assert_eq!(w.view.rows.last().unwrap().role, expected);
            assert_eq!(w.view.unconfirmed_id.as_deref(), Some("draft"));
            let saved = w.saved(
                serde_json::from_value(json!({
                    "role":display,"id":receipt,"content":"Approved","author":author
                }))
                .unwrap(),
            );
            assert_eq!(saved.role, expected);
            assert_eq!(w.view.unconfirmed_id.as_deref(), Some("draft"));
            assert!(w.view.decisions.is_empty());
        }
        let human = w.saved(
            serde_json::from_value(json!({
                "role":"user","id":receipt,"content":"Approved","author":{"kind":"human"}
            }))
            .unwrap(),
        );
        assert_eq!(human.role, "user");
        assert!(w.view.unconfirmed_id.is_none());
        w.view.unconfirmed_id = Some("legacy".into());
        event(
            w,
            json!({"ev":"soft_interrupt_injected","session_id":"s","client_ids":["legacy"],"point":"D"}),
        );
        assert!(w.view.unconfirmed_id.is_none());
    });
}

#[test]
fn restored_history_does_not_offer_a_video_to_the_image_viewer() {
    let prompt =
        serde_json::from_value(json!({"role":"user","id":"s:1","content":"Review"})).unwrap();
    let images = ["video/mp4", "image/png", "video/webm", "image/jpeg"].map(|mime| {
        serde_json::from_value(
            json!({"media_type":mime,"data":"test","source":{"kind":"user_input"},
            "anchor":{"kind":"user_prompt","ordinal":0}}),
        )
        .unwrap()
    });
    let groups = json!(history_images::by_row(&[prompt], images.into()).0);
    for (i, name) in ["Video 1", "Image 1", "Video 2", "Image 2"]
        .iter()
        .enumerate()
    {
        assert_eq!(groups[0][i]["name"], *name);
        assert_eq!(groups[0][i]["video"] == true, i % 2 == 0);
    }
}
