use super::*;
use crate::harness::{
    Worker,
    replay_tests::{exercise, exercise_pages},
};

fn event(w: &mut Worker, msg: Value) {
    w.event(serde_json::from_value(msg).unwrap());
}

fn message(id: &str, html: &str) -> Value {
    json!({"id":id,"role":"tool","content":RECEIPT,
        "tool":{"id":"one","name":NAME,"input":{"title":"Sample","html":html}}})
}

#[test]
fn inline_html_replay_reuses_the_same_call_across_page_and_stream_ids() {
    // The desktop fixture exercises backticks, Unicode and executable HTML.
    let source = "<pre>\u{60}\u{60}\u{60}\nλ</pre><script>document.title = 'ok'</script>";
    let trace = exercise_pages(
        false,
        move |_| {
            let messages = [message("saved", source), message("repeated", source)];
            let fragments = messages
                .into_iter()
                .enumerate()
                .map(|(i, m)| {
                    let text = json!({"message":m,"images":[]}).to_string();
                    json!({"index":i,"start":0,"total":text.len(),"text":text})
                })
                .collect::<Vec<_>>();
            json!({"ev":"history_page","session_id":"s","fragments":fragments})
        },
        |w| {
            let input = message("", source)["tool"]["input"].to_string();
            let start = json!({"ev":"tool_start","session_id":"s","call_id":"one","name":NAME});
            let done = json!({"ev":"tool_done","session_id":"s","call_id":"one","name":NAME,"output":RECEIPT});
            event(w, start.clone());
            for delta in [&input[..4], &input[4..]] {
                event(
                    w,
                    json!({"ev":"tool_input_delta","session_id":"s","call_id":"one","delta":delta}),
                );
                let snapshot = json!(w.view.rows);
                assert!(snapshot[0].get("html_report").is_none());
                assert!(snapshot[0]["detail"].get("input").is_none());
                assert_eq!(snapshot[0]["detail"]["name"], NAME);
            }
            assert_eq!(w.view.rows[0].detail["input"], input);
            let mut foreign = done.clone();
            foreign["session_id"] = json!("other");
            event(w, foreign);
            assert!(w.view.rows[0].html_report.is_none());
            event(w, done.clone());
            let live = w.view.rows[0].html_report.as_ref().unwrap().0.clone();
            assert_eq!(live["view"]["children"][0]["text"], "\u{60}\u{60}\u{60}\nλ");
            assert!(!json!(w.view.rows).to_string().contains("document.title"));
            event(w, done.clone());
            w.view.running = true;
            w.history(false).unwrap();
            event(w, start);
            event(w, done);
            assert_eq!(w.view.rows.len(), 1);
            assert!(!w.view.rows[0].live);
            assert!(Arc::ptr_eq(
                &live,
                &w.view.rows[0].html_report.as_ref().unwrap().0
            ));
            let changed =
                w.saved(serde_json::from_value(message("saved", "<h1>Changed</h1>")).unwrap());
            assert_ne!(changed.html_report.as_ref().unwrap().0["id"], live["id"]);
            w.view.session_id = Some("other".into());
            let other = w.saved(serde_json::from_value(message("saved", source)).unwrap());
            assert_ne!(other.html_report.as_ref().unwrap().0["id"], live["id"]);
        },
    );
    assert_eq!(
        trace
            .iter()
            .map(|v| v["req"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["hello", "get_history_page"]
    );
}

#[test]
fn inline_html_never_mounts_unmatched_failed_or_empty_results() {
    exercise(|w| {
        for (id, start, output, error) in [
            ("no-start", None, RECEIPT, None),
            ("wrong-name", Some("exec"), RECEIPT, None),
            ("empty", Some(NAME), "", None),
            ("failed", Some(NAME), RECEIPT, Some("denied")),
            ("partial", Some(NAME), RECEIPT, None),
            ("no-receipt", Some(NAME), "ok", None),
        ] {
            if let Some(name) = start {
                event(
                    w,
                    json!({"ev":"tool_start","session_id":"s","call_id":id,"name":name}),
                );
            }
            let input = if id == "partial" {
                "{".into()
            } else {
                message("", "<p>Hi</p>")["tool"]["input"].to_string()
            };
            event(
                w,
                json!({"ev":"tool_input_delta","session_id":"s","call_id":id,"delta":input}),
            );
            event(
                w,
                json!({"ev":"tool_done","session_id":"s","call_id":id,"name":NAME,"output":output,"error":error}),
            );
        }
        assert!(w.view.rows.iter().all(|r| r.html_report.is_none()));
        for (field, invalid) in [
            ("/role", json!("assistant")),
            ("/content", json!("Rejected")),
            ("/tool/id", json!("")),
            ("/tool/name", json!("exec")),
            ("/tool/input/html", json!(" ")),
            ("/tool/input/title", json!("")),
            (
                "/tool/input/html",
                json!("λ".repeat(sdk::api::inline_html::MAX_BYTES / 2 + 1)),
            ),
        ] {
            let mut m = message("saved", "<p>Report</p>");
            *m.pointer_mut(field).unwrap() = invalid;
            assert!(
                w.saved(serde_json::from_value(m).unwrap())
                    .html_report
                    .is_none()
            );
        }
        let mut m = message("saved", "<p>Report</p>");
        m["tool"]["is_error"] = json!(true);
        assert!(
            w.saved(serde_json::from_value(m).unwrap())
                .html_report
                .is_none()
        );
    });
}

#[test]
fn inline_html_only_maps_literal_report_elements_without_resources_or_actions() {
    let nodes = render(r#"<!doctype html><head><style>body {background:url(file:///tmp/x)}</style></head>
        <h2>Tests &amp; checks</h2><p><a href="https://example.invalid">Status</a></p>
        <ul><li>Passed</li></ul>
        <table><thead><tr><th>Suite</th><th>Time</th></tr></thead>
        <tbody><tr><td>Desktop</td><td>3.8 s</td></tr></tbody></table>
        <img src="file:///tmp/x" onerror="run()"><button onclick="run()">Send</button>
        <iframe src="https://example.invalid">Untrusted</iframe><script>document.body='<h1>Fake</h1>'</script>"#).unwrap();
    assert_eq!(
        nodes,
        vec![
            json!({"kind":"text","style":"heading","text":"Tests & checks"}),
            json!({"kind":"text","style":"","text":"Status"}),
            json!({"kind":"text","text":"• Passed"}),
            json!({"kind":"table","columns":["Suite","Time"],"rows":[["Desktop","3.8 s"]]}),
        ]
    );
    assert!(render("<script>alert(1)</script><img src='file:///tmp/x'>").is_none());
    assert!(render("<li><script/>alert(1)</script></li>").is_none());
    assert!(render(&"<p>Line</p>".repeat(257)).is_none());
    assert!(
        render(&format!(
            "<table>{}</table>",
            "<tr><td>Cell</td></tr>".repeat(513)
        ))
        .is_none()
    );
}
