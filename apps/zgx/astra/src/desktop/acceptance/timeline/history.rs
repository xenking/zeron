//! Opt-in ZGX acceptance against a disposable Jcode daemon and API bridge.
//! The lab runs this test twice, restarting both processes between runs.
//! Only attach the preseeded read-only history, never submit a prompt.
use super::*;
use crate::trace::{Kind, Status, TraceState};
use std::{env, fs};

const SESSION: &str = "session_trace_history_0001";

fn verify_totals(t: &Value) {
    assert_eq!(t["models"], 2, "{t}");
    assert_eq!(t["tools"], 6);
    assert_eq!(t["failures"], 1);
    assert_eq!(t["duration_ms"], 30_000);
    assert_eq!(t["active_ms"], 30_000);
    assert_eq!(t["tool_ms"], 25_000);
    assert_eq!(t["input"], 31_000);
    assert_eq!(t["output"], 1_900);
    assert_eq!(t["cached_input"], 68_000);
    assert_eq!(t["tokens"], 100_900);
    assert_eq!(t["tokens_excluding_cache"], 32_900);
    assert_eq!(t["tokens_partial"], false);
    assert_eq!(t["cost_kind"], "estimate");
    assert_eq!(t["currency"], "USD");
    assert_eq!(t["cost_nanos"], "186000000");
    assert_eq!(t["by_model_partial"], false, "{t}");
    let rows = t["by_model"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for (name, input, output, cache, cost) in [
        ("Atlas Mini", 8_400, 640, 12_000, "21600000"),
        ("Atlas Pro", 22_600, 1_260, 56_000, "164400000"),
    ] {
        let m = rows.iter().find(|r| r["model"] == name).unwrap();
        assert_eq!(m["provider"], "Sample");
        assert_eq!(m["calls"], 1);
        assert_eq!(m["input"], input);
        assert_eq!(m["output"], output);
        assert_eq!(m["cached_input"], cache);
        assert_eq!(m["cost_nanos"], cost);
        assert_eq!(m["cost_kind"], "estimate");
    }
}

#[test]
#[ignore = "requires a seeded, disposable, read-only Jcode history socket"]
fn isolated_two_model_history() {
    let dir = PathBuf::from(env::var_os("ASTRA_TRACE_HISTORY_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(dir.starts_with("/private/tmp") && dir.ends_with("lab-history"));
    assert_eq!(
        fs::read_to_string(dir.join(".allow-astra-trace-history")).unwrap(),
        "synthetic-only"
    );
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    assert_eq!(jcode_sdk::user_jcode_home(), dir.join("client"));
    let socket = dir.join("runtime/verified.sock");
    assert_eq!(jcode_sdk::api_socket_path(), socket);
    assert_eq!(socket.canonicalize().unwrap(), socket);
    let phase = fs::read_to_string(dir.join("phase")).unwrap();
    assert!(matches!(phase.as_str(), "first" | "restart"));

    let mut desk = Desktop::new(Store::open(dir.join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    assert_eq!(desk.tabs.len(), 1);
    if phase == "restart" {
        assert_eq!(desk.tab().target.as_deref(), Some(SESSION));
        assert!(desk.tab().trace.open);
    } else {
        assert!(desk.tab().target.is_none());
        let tab = &mut desk.tabs[0];
        tab.target = Some(SESSION.into());
        tab.managed = true;
    }
    // Enforce a read-only attachment even when the fixture session is idle.
    assert!(desk.tab().managed);
    desk.hosts[0].profile = Profile::Local { socket };
    desk.tabs[0].host = desk.hosts[0].clone();
    desk.tabs[0].connect();
    let mut w = Window::new(desk);
    w.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        v.session_id.as_deref() == Some(SESSION) && !v.rows.is_empty()
    });
    let (turn, mini, failed) = {
        let d = w.desk.borrow();
        let v = &d.tab().harness.view;
        assert!(v.read_only && !v.clean);
        let j = &v.trace;
        let mut turns: Vec<_> = j.spans().filter(|s| s.kind == Kind::Turn).collect();
        turns.sort_by_key(|turn| turn.start_ms);
        assert_eq!(turns.len(), 3);
        let turn = turns[0];
        let zero = turn.start_ms.unwrap();
        assert_eq!(turns[1].start_ms, Some(zero + 150_000));
        assert_eq!(turns[1].end_ms, Some(zero + 163_000));
        assert_eq!(turns[1].status, Status::Interrupted);
        assert_eq!(turns[2].start_ms, Some(zero + 164_000));
        let ask = j
            .spans()
            .find(|s| s.call_id.as_deref() == Some("ask-1"))
            .unwrap();
        assert_eq!(ask.status, Status::Cancelled);
        assert_eq!(ask.turn.as_ref(), Some(&turns[1].id));
        assert!(ask.detail.output.is_none() && ask.detail.input.is_none());
        let notice = j.spans().find(|s| s.kind == Kind::Background).unwrap();
        assert_eq!(notice.status, Status::Unknown);
        assert!(notice.turn.is_none() && notice.start_ms.is_none());
        assert_eq!(notice.end_ms, Some(zero + 200_000));
        assert!(j.spans().any(|s| s.kind == Kind::Gap
            && s.start_ms == Some(zero + 30_000)
            && s.end_ms == Some(zero + 150_000)));
        let mut session = TraceState::default();
        let p = session.project(j);
        assert_eq!(p["totals"]["turns"], 3);
        assert_eq!(p["totals"]["duration_ms"], 200_000);
        assert_eq!(p["totals"]["active_ms"], 41_000);
        assert!(!p.to_string().contains("Which test should run next?"));
        assert!(session.action(j, &json!({"action":"seek","value":40_000})));
        assert_eq!(session.project(j)["replay"]["skip_ms"], 150_000);
        assert!(session.action(j, &json!({"action":"skip"})));
        assert_eq!(session.project(j)["replay"]["position_ms"], 150_000);
        let edit = j
            .spans()
            .find(|s| s.call_id.as_deref() == Some("edit"))
            .unwrap();
        assert!(
            !edit.turn_diff,
            "Managed reads cannot open a workspace diff"
        );
        let row = v
            .rows
            .iter()
            .find(|row| edit.row_id.as_ref() == Some(&row.id))
            .unwrap();
        assert!(row.file_receipt().contains("+let key = pane;"));
        let mini = j
            .spans()
            .find(|s| s.kind == Kind::Model && s.title == "Atlas Mini")
            .unwrap();
        let test = j
            .spans()
            .find(|s| s.call_id.as_deref() == Some("test"))
            .unwrap();
        assert_eq!(mini.turn.as_ref(), Some(&turn.id));
        assert_eq!(test.start_ms, Some(zero + 7_000));
        assert_eq!(test.end_ms, Some(zero + 15_000));
        let mut replay = crate::trace::TraceState::default();
        assert!(replay.action(j, &json!({"action":"turn","id":turn.id})));
        assert!(replay.action(j, &json!({"action":"select","id":test.id})));
        assert!(replay.action(j, &json!({"action":"seek","value":10_000})));
        let cut = replay.project(j);
        assert_eq!(cut["detail"]["status"], "running");
        assert_eq!(cut["totals"]["failures"], 0);
        assert_eq!(cut["totals"]["tool_ms"], 7_000);
        assert_eq!(cut["totals"]["cost_nanos"], "21600000");
        assert!(!cut.to_string().contains("Atlas Pro"));
        (turn.id.clone(), mini.id.clone(), test.id.clone())
    };
    if phase == "first" {
        let p = click(&mut w, "#trace-open");
        assert_eq!(p["data"]["totals"]["turns"], 3);
        assert_eq!(p["data"]["totals"]["active_ms"], 41_000);
        w.capture("trace-jcode-session");
        click(&mut w, &format!("#trace-row-{turn}"));
        let p = click(&mut w, "#trace-turn-jump");
        assert_eq!(p["data"]["turn"], turn);
    }
    let p = frame(&mut w);
    assert_eq!(p["mode"], "turn");
    assert_eq!(p["data"]["turn"], turn);
    verify_totals(&p["data"]["totals"]);
    if phase == "restart" {
        assert_eq!(p["data"]["selected"], mini);
        assert_eq!(p["data"]["detail"]["usage"]["cost_nanos"], "21600000");
        w.capture("trace-jcode-restored");
    } else {
        let p = click(&mut w, &format!("#trace-row-{failed}"));
        assert_eq!(p["data"]["detail"]["status"], "failed");
        w.capture("trace-jcode-failed");
    }
    click(&mut w, "#trace-cost");
    assert!(w.app.find("#trace-usage").is_some());
    let labels = w.app.texts();
    for expected in [
        "Atlas Mini",
        "Atlas Pro",
        "32.9K",
        "68K",
        "8 400",
        "22 600",
        "12 000",
        "56 000",
        "$0.0216",
        "$0.1644",
        "$0.186",
    ] {
        assert!(
            labels.iter().any(|s| s.contains(expected)),
            "Missing {expected}"
        );
    }
    w.capture(&format!("trace-jcode-models-{phase}"));
    click(&mut w, "#trace-cost");
    if phase == "first" {
        let p = click(&mut w, &format!("#trace-row-{mini}"));
        assert_eq!(p["data"]["detail"]["usage"]["model"], "Atlas Mini");
        w.capture("trace-jcode-mini");
        w.desk.borrow_mut().save_layout().unwrap();
    }
    fs::write(dir.join(format!("ok-{phase}")), b"").unwrap();
}
