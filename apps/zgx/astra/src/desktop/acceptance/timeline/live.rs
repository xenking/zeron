//! Offscreen ZGX with a real disposable Core and Jcode. The synthetic
//! participant alone resolves the gate. No write is sent from the window.
use super::*;
use crate::trace::Kind;
use std::{fs, path::Path};

/// Optional offscreen capture at actual pointer positions, including navigation
/// between frames. The screen and system pointer are never used.
fn tap(w: &mut Window, selector: &str) -> Value {
    if std::env::var_os("ASTRA_W1_GESTURES").is_some() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        w.app.hover(selector);
        w.app.frames(4);
        w.capture(&format!(
            "gesture-{:03}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    }
    let page = click(w, selector);
    // Leave the row after the click, so a delayed hover cannot hide the next result.
    zgx_script::driver::hover_at(&mut w.app.ui, (8., 8.));
    w.app.frames(12);
    page
}

fn read(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&fs::read(dir.join(name)).unwrap()).unwrap()
}

/// RSS covers the entire test process. Run this test alone, without captures,
/// for comparable measurements. No private profile or daemon is involved.
fn process_rss_kib() -> Option<u64> {
    let out = Process::new("/bin/ps")
        .args(["-p", &std::process::id().to_string(), "-o", "rss="])
        .output()
        .ok()?;
    std::str::from_utf8(&out.stdout).ok()?.trim().parse().ok()
}

#[test]
fn r1_large_session_and_turn_page_without_dropping_the_selected_call() {
    use crate::trace::{Coverage, Journal, Quality, Span, Status};

    let tmp = tempfile::tempdir().unwrap();
    let mut w = fixture_window(tmp.path(), false);
    let mut history = Journal::new("test/host/session".to_owned(), 1, Coverage::Complete);
    // Twenty turns, including a full 500-tool first turn. All tool outputs
    // may look alike. Only the source IDs establish the selected call.
    for n in 0..10_000_i64 {
        let head = n % 501 == 0;
        let turn = format!("t{}", n / 501 + 1);
        history.upsert(Span {
            id: if head {
                turn.clone()
            } else {
                format!("read-{n}")
            },
            kind: if head { Kind::Turn } else { Kind::Tool },
            title: if head {
                format!("Review {}", n / 501 + 1)
            } else {
                format!("Read file {n}")
            },
            parent: (!head).then(|| turn.clone()),
            turn: Some(turn),
            call_id: (!head).then(|| format!("call-{n}")),
            start_ms: Some(n * 10),
            end_ms: Some(if head {
                ((n + 501) * 10).min(100_000)
            } else {
                n * 10 + 8
            }),
            status: Status::Succeeded,
            clock: "test-pair".into(),
            quality: Quality::Server,
            ..Default::default()
        });
    }
    assert_eq!(history.len(), 10_000);
    w.desk.borrow_mut().tabs[0].harness.view.trace = history;

    let idle = |w: &Window| {
        let start = Instant::now();
        w.app.frames(30);
        start.elapsed().as_nanos() / 30
    };
    // One replacement in the producer snapshot through Desktop::poll,
    // trace_update and the offscreen shell. No network or daemon is timed.
    let publish = |w: &mut Window, id: &str, title: &str, visible: bool| {
        let mut next = w.desk.borrow().tab().harness.view.trace.clone();
        let mut row = next.span(id).unwrap().clone();
        row.title = title.into();
        let start = Instant::now();
        assert!(next.upsert(row));
        {
            let mut desktop = w.desk.borrow_mut();
            desktop.tabs[0].harness.view.trace = next;
            desktop.dirty = true;
        }
        w.settle(|_| true);
        let us = start.elapsed().as_micros();
        assert_eq!(w.app.texts().iter().any(|s| s == title), visible, "{id}");
        us
    };
    let open = |w: &mut Window, target: &str, leave: &str| {
        let once = |w: &mut Window| {
            let start = Instant::now();
            click(w, target);
            start.elapsed().as_micros()
        };
        let cold = once(w);
        let rss = process_rss_kib();
        let mut warm = 0;
        for _ in 0..3 {
            click(w, leave);
            warm += once(w);
        }
        (cold, warm / 3, rss)
    };
    let scroll = |w: &mut Window, first: &str| {
        let start = Instant::now();
        w.app.scroll(first, 150.);
        let p = frame(w);
        let us = start.elapsed().as_micros();
        assert!(p["data"]["offset"].as_u64().unwrap() > 0);
        assert_eq!(click(w, "#trace-page-up")["data"]["offset"], 0);
        us
    };
    let search = |w: &mut Window, query: &str| {
        let start = Instant::now();
        w.app.fill("#trace-search", query);
        w.settle(|d| d.trace_page()["data"]["matches"] == 1);
        start.elapsed().as_micros()
    };

    let closed_rss = process_rss_kib();
    let closed_idle_ns = idle(&w);
    let closed_session_us = publish(&mut w, "t1", "Pending review", false);
    let closed_turn_us = publish(&mut w, "read-1", "Pending read", false);
    let (session_us, session_warm_us, session_rss) = open(&mut w, "#trace-open", "#trace-close");
    let session = frame(&mut w);
    assert_eq!(session["data"]["totals"]["turns"], 20);
    assert_eq!(session["data"]["total"], 20);
    assert!(session["data"]["limit"].as_u64().unwrap() < 20);
    let session_idle_ns = idle(&w);
    let session_live_us = publish(&mut w, "t1", "Live review", true);
    let session_scroll_us = scroll(&mut w, "#trace-row-t1");
    let p = click(&mut w, "#trace-page-down");
    assert!(p["data"]["offset"].as_u64().unwrap() > 0);
    assert!(w.app.find("#trace-row-t20").is_some());
    click(&mut w, "#trace-page-up");
    let session_search_us = search(&mut w, "Review 20");
    assert!(w.app.find("#trace-row-t20").is_some());
    click(&mut w, "#trace-reset");
    click(&mut w, "#trace-row-t1");
    let (turn_us, turn_warm_us, turn_rss) = open(&mut w, "#trace-turn-jump", "#trace-back");
    let turn = frame(&mut w);
    assert_eq!(turn["data"]["total"], 500);
    let turn_idle_ns = idle(&w);
    let turn_live_us = publish(&mut w, "read-1", "Live read", true);
    let turn_scroll_us = scroll(&mut w, "#trace-row-read-1");
    let started = Instant::now();
    let p = click(&mut w, "#trace-page-down");
    let page_us = started.elapsed().as_micros();
    assert_eq!(p["data"]["offset"], p["data"]["limit"]);
    let rows = p["data"]["rows"].as_array().unwrap();
    let id = rows.last().unwrap()["id"].as_str().unwrap();
    let selector = format!("#trace-row-{id}");
    click(&mut w, &selector);
    w.app.ui.scene.borrow_mut().resize(790., 846.);
    w.app.frames(16);
    w.settle(|d| d.trace_page()["data"]["limit"] != p["data"]["limit"]);
    let compact = frame(&mut w);
    assert_eq!(compact["data"]["selected"], id);
    let row = w.app.bounds(&selector);
    let details = w.app.bounds("#trace-detail");
    let chart = w.app.bounds("#trace-rows-scroll");
    assert!(
        row.y >= chart.y - 1.
            && details.y >= row.y + row.height - 1.
            && details.y + details.height <= chart.y + chart.height + 1.,
        "{row:?} {details:?} {chart:?}"
    );
    let search_us = search(&mut w, "Read file 500");
    assert_eq!(frame(&mut w)["data"]["rows"][0]["id"], "read-500");
    click(&mut w, "#trace-row-read-500");
    let back = click(&mut w, "#trace-back");
    assert_eq!(back["mode"], "session");
    assert_eq!(back["data"]["selected"], "t1");
    click(&mut w, "#trace-close");
    assert!(w.app.find("#trace-page").is_none());
    let final_rss = process_rss_kib();
    println!(
        "trace_native events=10000 steps=500 session_us={session_us} turn_us={turn_us} page_us={page_us} search_us={search_us} \
         session_warm_us={session_warm_us} session_search_us={session_search_us} session_scroll_us={session_scroll_us} \
         turn_warm_us={turn_warm_us} turn_scroll_us={turn_scroll_us} \
         closed_session_us={closed_session_us} session_live_us={session_live_us} closed_turn_us={closed_turn_us} turn_live_us={turn_live_us} \
         closed_idle_ns={closed_idle_ns} session_idle_ns={session_idle_ns} turn_idle_ns={turn_idle_ns} \
         closed_rss_kib={closed_rss:?} session_rss_kib={session_rss:?} turn_rss_kib={turn_rss:?} final_rss_kib={final_rss:?}"
    );
}

#[test]
fn r1_fifty_owners_use_one_live_feed_across_reopens() {
    let tmp = tempfile::tempdir().unwrap();
    let snapshot = tmp.path().join("workflow.json");
    let publish = |blocker| {
        let next = tmp.path().join("next");
        let data = Rig::parallel_workflow_sample(blocker);
        fs::write(&next, data.to_string()).unwrap();
        fs::rename(next, &snapshot).unwrap();
    };
    publish(42);
    let (_core, base) = peer(
        "rig_fixture.py",
        &["--workflow", snapshot.to_str().unwrap()],
    );
    let stats = || -> Value {
        ureq::get(&format!("{base}/_stats"))
            .call()
            .unwrap()
            .into_json()
            .unwrap()
    };
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new(&base).unwrap();
    let mut w = Window::new(desk);
    workflows(&mut w);
    w.settle(|_| stats()["sse"] == 1);
    let closed_get = stats()["get"].as_u64().unwrap();
    let closed_rss = process_rss_kib();
    let start = Instant::now();
    w.app.frames(30);
    let closed_idle_ns = start.elapsed().as_nanos() / 30;
    assert_eq!(stats()["get"], closed_get);
    let open = |w: &mut Window| {
        let start = Instant::now();
        w.action("Trace");
        w.settle(|d| d.active_flow().is_some() && !d.rig.view().busy);
        w.app.frames(12);
        start.elapsed().as_micros()
    };
    let close = |w: &mut Window| {
        w.app.click("#trace-close");
        w.settle(|d| d.active_flow().is_none() && !d.rig.view().busy);
        w.app.frames(16);
    };
    let cold = open(&mut w);
    let opened_rss = process_rss_kib();
    let data = frame(&mut w);
    assert_eq!(data["data"]["totals"]["participants"], 50);
    assert_eq!(data["workflow"]["active"].as_array().unwrap().len(), 50);
    let rows = data["data"]["rows"].as_array().unwrap();
    assert_eq!(rows.len() as u64, data["data"]["limit"].as_u64().unwrap());
    assert!(rows.len() >= 14, "Viewport should use available height");
    let first = format!("#trace-row-{}", rows[0]["id"].as_str().unwrap());
    let top = w.app.bounds(&first);
    let read_get = stats()["get"].as_u64().unwrap();
    let start = Instant::now();
    w.app.frames(30);
    let open_idle_ns = start.elapsed().as_nanos() / 30;
    w.capture("workflow-fifty");
    assert!(
        top.y + top.height < 470.,
        "The active branch list displaced the timeline: {top:?}"
    );
    assert!(w.app.find("#trace-branch-blockers-packet:q-42").is_some());
    assert!(w.app.find("#trace-branch-active-packet:q-42").is_none());
    assert!(w.app.find("#trace-branch-active-packet:q-44").is_none());
    click(&mut w, "#trace-branches");
    assert!(w.app.find("#trace-branch-active-packet:q-44").is_some());
    click(&mut w, "#trace-branches");
    assert!(w.app.find("#trace-branch-active-packet:q-44").is_none());
    let start = Instant::now();
    w.app.scroll(&first, 150.);
    let scrolled = frame(&mut w);
    let scroll_us = start.elapsed().as_micros();
    assert_ne!(scrolled["data"]["offset"], data["data"]["offset"]);
    let blocked = click(&mut w, "#trace-blocker");
    assert_eq!(blocked["data"]["selected"], "packet:q-42");
    let row = w.app.bounds("#trace-row-packet:q-42");
    assert!(row.y + row.height <= 846., "{row:?}");
    assert_eq!(blocked["data"]["detail"]["status"], "waiting");
    assert_eq!(blocked["links"]["session"], false);
    let start = Instant::now();
    w.app.fill("#trace-search", "agent-42@lab");
    w.settle(|d| d.trace_page()["data"]["query"] == "agent-42@lab");
    let search_us = start.elapsed().as_micros();
    assert_eq!(frame(&mut w)["data"]["matches"], 1);
    click(&mut w, "#trace-reset");
    assert_eq!(stats()["get"], read_get);
    let start = Instant::now();
    publish(31);
    w.settle(|d| {
        d.active_flow()
            .is_some_and(|w| w.summary["blockers"][0]["id"] == "packet:q-31")
    });
    let live_us = start.elapsed().as_micros();
    assert_eq!(stats()["traces"], 2);
    assert!(w.app.find("#trace-branch-blockers-packet:q-42").is_none());
    assert!(w.app.find("#trace-branch-blockers-packet:q-31").is_some());
    let p = click(&mut w, "#trace-blocker");
    assert_eq!(p["data"]["selected"], "packet:q-31");
    w.capture("workflow-fifty-live");
    w.app.ui.scene.borrow_mut().resize(790., 846.);
    w.app.frames(18);
    let frame = frame(&mut w);
    assert_eq!(frame["data"]["selected"], "packet:q-31");
    let row = w.app.bounds("#trace-row-packet:q-31");
    let details = w.app.bounds("#trace-detail");
    let chart = w.app.bounds("#trace-rows-scroll");
    assert!(
        row.y >= chart.y - 1.
            && details.y >= row.y + row.height - 1.
            && details.y + details.height <= chart.y + chart.height + 1.,
        "{row:?} {details:?} {chart:?}"
    );
    assert!(w.app.find("#trace-branches").is_some());
    assert!(w.app.find("#trace-branch-blockers-packet:q-31").is_some());
    crate::ui_tests::capture(&mut w.app, "workflow-fifty-narrow", 790, 846);
    w.app.ui.scene.borrow_mut().resize(1320., 846.);
    w.app.frames(18);
    close(&mut w);
    let mut warm = 0;
    for _ in 0..3 {
        warm += open(&mut w);
        close(&mut w);
    }
    let seen = stats();
    assert_eq!(seen["traces"], 5);
    assert_eq!(seen["post"], 0);
    assert_eq!(seen["streams"], 1);
    assert_eq!(seen["peak"], 1);
    assert!(w.app.host.run_command("dismiss"));
    w.settle(|d| d.rig.view().section.is_empty() && stats()["sse"] == 0);
    let final_rss = process_rss_kib();
    println!(
        "workflow_native n=50 cold_us={cold} warm_us={} scroll_us={scroll_us} search_us={search_us} live_us={live_us} closed_idle_ns={closed_idle_ns} open_idle_ns={open_idle_ns} closed_get={closed_get} open_get={} closed_rss_kib={closed_rss:?} open_rss_kib={opened_rss:?} final_rss_kib={final_rss:?} final={}",
        warm / 3,
        read_get - closed_get,
        stats()
    );
}

fn signal(dir: &Path, name: &str, done: &str) {
    fs::write(dir.join(name), b"test").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !dir.join(done).exists() {
        assert!(Instant::now() < deadline, "Waiting for {done}");
        thread::sleep(Duration::from_millis(25));
    }
}

fn open_lab(dir: &Path, profile: &Path, ready: &Value) -> Window {
    let base = ready["base"].as_str().unwrap();
    let port = base
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    assert!(port > 8000 && base == format!("http://127.0.0.1:{port}"));
    let mut desk = Desktop::new(Store::open(profile.to_owned()).unwrap()).unwrap();
    desk.rig = Rig::new(base).unwrap();
    desk.hosts[0].profile = Profile::Local {
        socket: dir.join("runtime/verified.sock"),
    };
    desk.tabs[0].host = desk.hosts[0].clone();
    let mut w = Window::new(desk);
    w.app.click("#connect");
    w.settle(|d| d.tab().harness.view.online);
    assert_eq!(
        w.desk.borrow().tab().harness.view.host_id.as_deref(),
        Some("lab-w1")
    );
    w
}

fn workflows(w: &mut Window) {
    w.app.click("#fleet");
    w.settle(|d| d.rig.view().section == "Fleet" && !d.rig.view().busy);
    w.app.frames(32);
    w.app.click(r#"role:button "OpenRig section""#);
    w.app.frames(12);
    w.app.click("#select-option-5");
    w.settle(|d| d.rig.view().section == "Work" && !d.rig.view().busy);
    w.app.frames(12);
    w.app.click(r#"role:radio "Workflows""#);
    w.app.frames(12);
}

fn work(w: &mut Window, instance: &str) -> Value {
    workflows(w);
    let button = {
        let d = w.desk.borrow();
        let rows = &d.rig.view().rows;
        assert_eq!(rows.iter().filter(|r| r.label == "release").count(), 2);
        let row = rows
            .iter()
            .find(|r| r.label == "release" && r.status == "waiting")
            .unwrap();
        row.actions
            .iter()
            .find(|a| a.label == "Trace")
            .unwrap()
            .id
            .clone()
    };
    w.capture("w1-01-work");
    tap(w, &format!("#astra-rig-action-{button}"));
    w.settle(|d| d.active_flow().is_some() && !d.rig.view().busy);
    let p = frame(w);
    assert_eq!(p["workflow"]["instance"], instance);
    p
}

#[test]
#[ignore = "requires a fresh, isolated W1 Core, synthetic model and five managed sessions"]
fn w1_live_window() {
    let dir = PathBuf::from(std::env::var_os("ASTRA_TEST_WORKFLOW_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(dir.starts_with("/private/tmp") && dir.ends_with("lab-w1"));
    assert_eq!(
        fs::read_to_string(dir.join(".allow-astra-core-test")).unwrap(),
        "synthetic-only"
    );
    assert_eq!(
        PathBuf::from(std::env::var_os("OPENRIG_HOME").unwrap()),
        dir.join("openrig")
    );
    assert_eq!(jcode_sdk::user_jcode_home(), dir.join("client"));
    for key in ["OPENRIG_AUTH_BEARER_TOKEN", "OPENRIG_TERMINAL_BEARER_TOKEN"] {
        assert!(std::env::var_os(key).is_none());
    }
    let ready = read(&dir, "ready");
    assert_eq!(ready["sessions"].as_array().unwrap().len(), 5);
    assert!(!dir.join("approved").exists() && !dir.join("revoked").exists());
    let instance = ready["instance"].as_str().unwrap();
    let span = |name: &str| format!("packet:{}", ready["packets"][name].as_str().unwrap());
    let c = span("c");
    let e = span("e");
    let g = span("g");
    let tmp = tempfile::tempdir_in(&dir).unwrap();
    let profile = tmp.path().join("profile");
    let mut w = open_lab(&dir, &profile, &ready);
    w.app.fill("#draft", "Review the release gate");
    w.settle(|d| d.tab().draft.text == "Review the release gate");
    let original = w.desk.borrow().tab().id;
    let p = work(&mut w, instance);
    let scope = p["scope"].clone();
    assert_eq!(p["data"]["coverage"], "complete", "{}", p["data"]["gaps"]);
    assert_eq!(p["workflow"]["partial"], false, "{}", p["data"]["gaps"]);
    assert_eq!(p["workflow"]["blockers"][0]["id"], g);
    assert_eq!(p["data"]["totals"]["attempts"], 5);
    assert_eq!(p["data"]["totals"]["participants"], 4);
    assert!(
        w.desk
            .borrow()
            .active_flow()
            .unwrap()
            .journal
            .spans()
            .all(|s| s.title != "ship" && !s.id.contains("unrelated"))
    );
    w.capture("w1-02-gate");
    let p = tap(&mut w, "#trace-play");
    assert_eq!(p["data"]["replay"]["active"], true);
    assert!(p["workflow"].get("active").is_none() && p.get("links").is_none());
    // Pump the actual replay clock. No additional API calls drive these frames.
    let mut previous = 0;
    for index in 0..20 {
        thread::sleep(Duration::from_millis(42));
        let p = frame(&mut w);
        let replay = &p["data"]["replay"];
        let now = replay["position_ms"].as_u64().unwrap();
        assert!(now >= previous);
        if now > previous {
            w.capture(&format!("w1-02-replay-{index:02}"));
        }
        previous = now;
        if replay["playing"] != true {
            break;
        }
    }
    let p = tap(&mut w, "#trace-live");
    assert_eq!(p["data"]["replay"]["active"], false);
    assert_eq!(p["workflow"]["blockers"][0]["id"], g);
    let p = tap(&mut w, &format!("#trace-row-{c}"));
    assert_eq!(p["data"]["detail"]["status"], "failed");
    assert_eq!(p["links"]["session"], true);
    w.capture("w1-03-failure");
    let p = tap(&mut w, "#trace-retry");
    assert_eq!(p["data"]["selected"], e);
    w.capture("w1-04-retry");
    let p = tap(&mut w, "#trace-back");
    assert_eq!(p["data"]["selected"], c);
    for (index, letter) in ["c", "e"].into_iter().enumerate() {
        let id = span(letter);
        let session = ready["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["letter"] == letter)
            .unwrap();
        let sid = session["sid"].as_str().unwrap();
        let p = tap(&mut w, &format!("#trace-row-{id}"));
        assert_eq!(p["links"]["actor"], format!("{letter}-agent@lab"));
        tap(&mut w, "#trace-open_session-jump");
        w.settle(|d| {
            assert!(d.notice.is_empty(), "Open {letter}: {}", d.notice);
            assert!(
                d.rig.view().notice.is_empty(),
                "Open {letter} via Core: {}",
                d.rig.view().notice
            );
            assert!(
                d.tab().trace.notice.is_none(),
                "Trace {:?}",
                d.tab().trace.notice
            );
            assert!(
                d.tab().id != original || d.rig.view().busy || d.rig_origin.is_some(),
                "No pending jump"
            );
            d.tab().managed
                && d.tab().harness.view.online
                && d.tab().harness.view.session_id.as_deref() == Some(sid)
        });
        let p = frame(&mut w);
        assert_eq!(p["return_flow"], true);
        assert_eq!(w.desk.borrow().tab().target.as_deref(), Some(sid));
        assert_eq!(
            w.desk.borrow().tab().harness.view.model.as_deref(),
            session["model"].as_str()
        );
        let state = w.desk.borrow().state();
        let title = state["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == state["id"])
            .unwrap()["title"]
            .as_str()
            .unwrap();
        assert_ne!(title, sid);
        assert!(
            w.app
                .find(&format!(r#"#shell-sidebar >> role:button "{title}""#))
                .is_some(),
            "Missing sidebar title for {letter}"
        );
        w.capture(&format!("w1-05-{index}-session"));
        let p = tap(&mut w, "#trace-open");
        assert_eq!(p["mode"], "session");
        assert_ne!(p["data"]["coverage"], "complete");
        w.capture(&format!("w1-05-{index}-trace"));
        let (turn, tool) = {
            let desk = w.desk.borrow();
            let j = &desk.tab().harness.view.trace;
            let turn = j
                .spans()
                .find(|s| s.kind == Kind::Turn && s.actor.as_deref() == Some("OpenRig"))
                .expect("the seat has an automation turn");
            let tool = j
                .spans()
                .find(|s| s.kind == Kind::Tool && s.turn.as_ref() == Some(&turn.id))
                .expect("read tool linked to the automation turn");
            if std::env::var_os("ASTRA_W1_TOOL_BOUNDS").is_some() {
                let start = tool.start_ms.expect("tool start supplied by Jcode");
                let elapsed = tool.duration_ms.expect("elapsed time supplied by Jcode");
                assert_eq!(tool.exec_ms, Some(start));
                assert_eq!(tool.end_ms, Some(start + i64::try_from(elapsed).unwrap()));
            }
            let usage = turn
                .usage
                .as_ref()
                .expect("usage supplied by the isolated provider");
            assert!(usage.input_tokens.is_some_and(|n| n > 0));
            // Count both provider rounds, including the response after the tool.
            assert!(usage.prompt_tokens.is_some_and(|n| n > 0));
            assert_eq!(usage.prompt_tokens, session["prompt_tokens"].as_u64());
            assert_eq!(usage.output_tokens, session["output_tokens"].as_u64());
            assert!(usage.output_tokens.is_some_and(|n| n > 0));
            (turn.id.clone(), tool.id.clone())
        };
        let p = tap(&mut w, &format!("#trace-row-{turn}"));
        assert_eq!(p["data"]["selected"], turn);
        let p = tap(&mut w, "#trace-turn-jump");
        assert_eq!(p["mode"], "turn");
        assert_eq!(p["data"]["turn"], turn);
        let p = tap(&mut w, &format!("#trace-row-{tool}"));
        assert_eq!(
            p["data"]["detail"]["status"],
            if letter == "c" { "failed" } else { "succeeded" }
        );
        tap(&mut w, "#trace-output");
        w.capture(&format!("w1-05-{index}-turn"));
        let p = tap(&mut w, "#trace-back");
        assert_eq!(p["mode"], "session");
        tap(&mut w, "#trace-close");
        tap(&mut w, "#trace-return_flow");
        w.settle(|d| d.tab().id == original && d.active_flow().is_some() && !d.rig.view().busy);
        let p = frame(&mut w);
        assert_eq!(p["scope"], scope);
        assert_eq!(p["data"]["selected"], id);
        assert_eq!(w.desk.borrow().tab().draft.text, "Review the release gate");
        assert!(
            w.desk
                .borrow()
                .active_flow()
                .unwrap()
                .journal
                .spans()
                .all(|s| s.usage.is_none())
        );
        if index == 0 {
            w.capture("w1-05-0-workflow");
        }
    }
    w.capture("w1-06-back");
    signal(&dir, "snapshot", "counts");
    for key in ["queue", "transitions", "trail", "reads"] {
        assert_eq!(read(&dir, "counts")[key], ready[key]);
    }
    assert_eq!(read(&dir, "records")["writes"], json!([]));
    signal(&dir, "approve", "approved");
    let d = format!(
        "packet:{}",
        read(&dir, "ready")["packets"]["d"].as_str().unwrap()
    );
    tap(&mut w, "#trace-refresh");
    w.settle(|desk| {
        desk.active_flow()
            .is_some_and(|f| f.journal.span(&d).is_some())
            && !desk.rig.view().busy
    });
    let p = frame(&mut w);
    assert_eq!(p["workflow"]["active"][0]["id"], d);
    assert_eq!(p["workflow"]["active"][0]["owner"], "d-agent@lab");
    assert_eq!(p["workflow"]["blockers"], json!([]));
    assert!(
        w.desk
            .borrow()
            .active_flow()
            .unwrap()
            .journal
            .spans()
            .any(|s| s.id.starts_with("decision:") && s.parent.as_deref() == Some(&g))
    );
    w.capture("w1-07-resolved");
    tap(&mut w, &format!("#trace-row-{e}"));
    tap(&mut w, "#trace-more");
    drop(w);
    let mut w = open_lab(&dir, &profile, &ready);
    assert_eq!(w.desk.borrow().tab().draft.text, "Review the release gate");
    tap(&mut w, "#trace-return_flow");
    w.settle(|desk| desk.active_flow().is_some() && !desk.rig.view().busy);
    let p = frame(&mut w);
    assert_eq!(p["scope"], scope);
    assert_eq!(p["data"]["selected"], e);
    assert_eq!(p["data"]["axis"]["zoom"], 2.0);
    w.capture("w1-07-restored");
    tap(&mut w, "#trace-fit");
    let p = tap(&mut w, &format!("#trace-row-{c}"));
    assert_eq!(p["links"]["fleet"], true);
    signal(&dir, "revoke", "revoked");
    // Clicking the stale link must stay on C while the read revokes it.
    tap(&mut w, "#trace-fleet-jump");
    w.settle(|d| {
        d.active_flow()
            .is_some_and(|f| f.links(&c)["fleet"] == false)
            && !d.rig.view().busy
    });
    let p = frame(&mut w);
    assert_eq!(p["scope"], scope);
    assert_eq!(p["data"]["selected"], c);
    assert!(p["notice"].as_str().is_some_and(|n| n.contains("changed")));
    assert!(w.app.find("#trace-fleet-jump").is_none());
    assert!(w.app.find("#trace-open_session-jump").is_none());
    tap(&mut w, "#trace-refresh");
    w.settle(|d| !d.rig.view().busy);
    let p = tap(&mut w, &format!("#trace-row-{c}"));
    assert!(p["notice"].is_null());
    assert_eq!(p["links"]["session"], false);
    assert_eq!(p["workflow"]["partial"], true);
    assert_eq!(p["data"]["detail"]["status"], "failed");
    w.capture("w1-07-revoked");
    let p = tap(&mut w, &format!("#trace-row-{e}"));
    assert_eq!(p["links"]["session"], true);
    tap(&mut w, "#trace-fleet-jump");
    w.settle(|d| d.rig.view().section == "Fleet" && !d.rig.view().busy);
    assert!(
        w.desk
            .borrow()
            .rig
            .view()
            .rows
            .iter()
            .any(|r| r.focused && r.label == "e.agent")
    );
    w.capture("w1-08-fleet");
    tap(&mut w, "#trace-return_flow");
    w.settle(|d| d.active_flow().is_some() && !d.rig.view().busy);
    let p = frame(&mut w);
    assert_eq!(p["scope"], scope);
    assert_eq!(p["data"]["selected"], e);
    w.capture("w1-09-back");
    fs::write(dir.join("missing"), b"test").unwrap();
    tap(&mut w, "#trace-refresh");
    w.settle(|d| !d.rig.view().busy);
    let p = frame(&mut w);
    assert_eq!(p["workflow"]["partial"], true);
    assert!(
        w.desk
            .borrow()
            .active_flow()
            .unwrap()
            .journal
            .span(&e)
            .is_none()
    );
    assert!(w.app.find("#trace-open_session-jump").is_none());
    w.capture("w1-10-unavailable");
    fs::remove_file(dir.join("missing")).unwrap();
    tap(&mut w, "#trace-refresh");
    w.settle(|d| {
        d.active_flow()
            .is_some_and(|t| t.journal.span(&e).is_some())
            && !d.rig.view().busy
    });
    tap(&mut w, "#trace-close");
    w.settle(|d| d.rig.view().section == "Work" && !d.rig.view().busy);
    assert!(
        w.desk
            .borrow()
            .rig
            .view()
            .rows
            .iter()
            .any(|r| r.focused && r.label == "release")
    );
    w.app.frames(20);
    let selected = w
        .desk
        .borrow()
        .rig
        .view()
        .rows
        .iter()
        .find(|r| r.focused)
        .unwrap()
        .actions[0]
        .id
        .clone();
    let button = w.app.bounds(&format!("#astra-rig-action-{selected}"));
    let scroll = w.app.bounds("#astra-rig-scroll");
    assert!(
        button.width >= scroll.width * 0.7,
        "Work row {button:?} unused width in {scroll:?}"
    );
    assert!(button.y >= scroll.y && button.y + button.height <= scroll.y + scroll.height);
    assert!(!w.app.tree().contains("Unrelated task"));
    w.capture("w1-11-work");
    assert_eq!(read(&dir, "records")["writes"], json!([]));
}
