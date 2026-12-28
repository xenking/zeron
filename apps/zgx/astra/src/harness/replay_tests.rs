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
fn exercise(test: impl FnOnce(&mut Worker)) -> Vec<Value> {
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
                    json!({"ev":"hello_ok","version":1,"server":"synthetic","capabilities":["bounded_history_v1","clean_history_v1","history_row_ids","background_tasks_v1"]})
                }
                "get_history_page" => page(&req),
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
fn event(worker: &mut Worker, ev: Value) {
    worker.event(serde_json::from_value(ev).unwrap())
}

#[test]
fn long_clean_full_history_overlaps_unicode_and_authors_survive_stream_replay() {
    for _ in 0..2 {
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
            w.command(Command::Clean { enabled: false }).unwrap();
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
            for text in ["Привет ", "😃", "一"] {
                event(
                    w,
                    json!({"ev":"text_delta","message_id":"new","session_id":"s","text":text}),
                );
            }
            assert_eq!(w.view.rows.last().unwrap().text, last.text);
            w.history(false).unwrap();
            assert_eq!(
                w.view.rows.iter().filter(|r| r.text == last.text).count(),
                1
            );
            assert_eq!(w.view.rows.last().unwrap().id, last.id);
        });
    }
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
        assert_eq!(w.view.rows[0].text, "exec\nsample\nError: exit 7");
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
