//! Local opt-in latency and correctness check. The provider records its own SSE stamps.
use super::*;
use std::{
    env, fs,
    time::{SystemTime, UNIX_EPOCH},
};

fn now_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros() as u64
}

fn asleep(t: &Tab) -> bool {
    let v = &t.harness.view;
    !v.online
        && v.session_id.is_none()
        && v.rows.is_empty()
        && v.error.is_none()
        && t.bound.is_none()
        && t.recovery.is_none()
}

const UNSENT: &str = "Unsent draft in B";

fn click_tab(w: &mut Window, index: usize) {
    let id = w.desk.borrow().tabs[index].id;
    w.app.click(&format!("#jcode-tab-{id}"));
    w.settle(|d| {
        let t = d.tab();
        t.id == id && t.harness.view.online && t.harness.view.session_id == t.target
    });
    w.app.frames(24);
}

fn start_soak(w: &mut Window) -> Instant {
    // The first three tabs will stream. The next two must sleep and then
    // recover, first by closing the last active tab and then by clicking B.
    w.app.frames(24);
    click_tab(w, 4);
    w.app.fill("#draft", UNSENT);
    w.settle(|d| {
        let t = d.tab();
        t.draft.text == UNSENT && t.edited.is_none() && t.sharing.settled()
    });
    click_tab(w, 0);
    w.settle(|d| d.tabs[3..].iter().all(|t| t.sharing.idle_since.is_some()));
    let since = w.desk.borrow().tabs[3..]
        .iter()
        .filter_map(|t| t.sharing.idle_since)
        .max()
        .unwrap();
    while since.elapsed() < Duration::from_secs(21) {
        thread::sleep(Duration::from_millis(33));
        w.settle(|_| true);
    }
    since
}

fn check_restored(w: &mut Window, index: usize, draft: &str) {
    let editor = w.app.text("#draft");
    if draft.is_empty() {
        assert!(editor.is_empty() || editor.starts_with("Ask anything"));
    } else {
        assert_eq!(editor, draft);
    }
    let d = w.desk.borrow();
    let t = d.tab();
    let v = &t.harness.view;
    assert_eq!(v.session_id, Some(format!("session_stream_{index:03}")));
    assert!(v.online && v.error.is_none() && !v.running && v.queue.is_empty());
    assert_eq!(t.draft.text, draft);
    assert_eq!(v.rows.len(), 16);
    for (n, row) in v.rows.iter().enumerate() {
        assert_eq!(row.role, if n % 2 == 0 { "user" } else { "assistant" });
        let mut text = format!(
            "History {index:03}/{n:02} {}",
            "Synthetic conversation. ".repeat(180)
        );
        text.truncate(4095);
        text.push('.');
        assert!(row.text == text, "changed history in tab {index}, row {n}");
    }
}

fn finish_soak(w: &mut Window, peer: &super::machine_ui::Loopback, report: &mut Value) {
    let mut close_to_watch_ms = Vec::new();
    for closed in 1..=3 {
        let id = w.desk.borrow().tab().id;
        let selector = format!("#jcode-tab-{id}");
        w.app.hover(&selector);
        w.app.frames(32);
        let start = Instant::now();
        w.app
            .click(&format!(r#"{selector} >> role:button "Close tab""#));
        w.settle(|d| {
            let t = d.tab();
            d.tabs.len() == 53 - closed
                && d.active == 0
                && t.harness.view.online
                && t.harness.view.session_id == t.target
                && d.monitored_tabs() == d.tabs.len()
                && peer.live_streams() == 1 + (3 - closed).max(1)
        });
        close_to_watch_ms.push(start.elapsed().as_millis());
        w.app.frames(24);
    }
    report["close_to_watch_ms"] = json!(close_to_watch_ms);
    check_restored(w, 3, "");
    report["live_after_close"] = json!(peer.live_streams());
    assert!(w.desk.borrow().tabs[1..].iter().all(asleep));
    let start = Instant::now();
    click_tab(w, 1);
    check_restored(w, 4, UNSENT);
    report["click_to_draft_ms"] = json!(start.elapsed().as_millis());
    let d = w.desk.borrow();
    assert_eq!(d.tabs.len(), 50);
    assert!(d.tabs[2..].iter().all(asleep));
    report["live_after_click"] = json!(peer.live_streams());
    report["monitored_after_click"] = json!(d.monitored_tabs());
    report["restored_histories"] = json!(2);
    report["draft_restored"] = json!(true);
}

#[test]
#[ignore = "isolated daemon and loopback SSE in fixtures/stream_live.py"]
fn isolated_stream_timing() {
    let base = PathBuf::from(env::var_os("ASTRA_STREAM_TEST").unwrap())
        .canonicalize()
        .unwrap();
    assert!(base.starts_with("/private/tmp"));
    assert_eq!(env::var("ZGX_OFFSCREEN").as_deref(), Ok("1"));
    assert_eq!(env::var("JCODE_TEST_SESSION").as_deref(), Ok("1"));
    assert_eq!(jcode_sdk::user_jcode_home(), base.join("client"));
    let options: Value =
        serde_json::from_slice(&fs::read(base.join("timing.json")).unwrap()).unwrap();
    let socket = base.join("runtime/verified.sock");
    assert_eq!(socket.canonicalize().unwrap(), socket);
    let peer = if options["iroh"] == true {
        assert_eq!(env::var("ZGX_NO_ACTIVATE").as_deref(), Ok("1"));
        assert_eq!(env::var("ZGX_CLIPBOARD").as_deref(), Ok("memory"));
        assert_eq!(
            PathBuf::from(env::var_os("HOME").unwrap()),
            base.join("home")
        );
        let unused = base.join("client/no-local-api.sock");
        assert_eq!(jcode_sdk::api_socket_path(), unused);
        assert!(!unused.try_exists().unwrap());
        assert!(!base.join("client/iroh").try_exists().unwrap());
        Some(super::machine_ui::loopback(socket.clone()))
    } else {
        assert_eq!(jcode_sdk::api_socket_path(), socket);
        None
    };
    let count = options["tabs"].as_u64().unwrap() as usize;
    let chunks = options["chunks"].as_u64().unwrap() as usize;
    let streams = options["streams"].as_u64().unwrap_or(1) as usize;
    let cycle = options["cycle"] == true;
    let mixed = options["mixed"] == true;
    let soak = options["soak"] == true;
    assert!(!soak || mixed);
    if mixed {
        assert!(peer.is_some() && !cycle);
        assert_eq!((count, streams, chunks), (53, 3, 120));
        assert_eq!(options["history_bytes_per_idle_tab"], 64 * 1024);
    } else {
        assert!(matches!(count, 1 | 52) && matches!(chunks, 120 | 4096));
        assert!(streams == 1 || (streams == count && chunks == 120));
    }
    let mut switches = vec![];
    // Disjoint marker ranges keep swaps detectable and the foreground markers unchanged.
    let expected: Vec<_> = (0..streams)
        .map(|i| {
            (0..chunks)
                .map(|n| format!("S{:04}ж", i * chunks + n))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let mut desk = Desktop::new(Store::open(base.join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desk.hosts[0].profile = match &peer {
        Some(p) => Profile::Iroh {
            target: p.ticket.clone(),
            // Same private policy as the tab test. No public relay or discovery.
            relay_urls: vec!["https://127.0.0.1:9/".into()],
        },
        None => Profile::Local { socket },
    };
    desk.tabs.clear();
    let start = Instant::now();
    for i in 0..count {
        desk.select(
            desk.hosts[0].clone(),
            Some(format!("session_stream_{i:03}")),
            false,
            true,
        )
        .unwrap();
        if (mixed && i == 0) || i % 4 == 3 || i + 1 == count {
            while desk
                .tabs
                .iter()
                .any(|t| !t.harness.view.online || t.harness.view.session_id != t.target)
            {
                assert!(
                    start.elapsed() < Duration::from_secs(45),
                    "attachment timeout"
                );
                desk.poll();
                thread::sleep(Duration::from_millis(6));
            }
        }
    }
    desk.focus(0);
    let mut window = Window::new(desk);
    let mut parking = Value::Null;
    let mut park_start = None;
    let mut parked = false;
    if mixed {
        let p = peer.as_ref().unwrap();
        window.settle(|d| d.monitored_tabs() == count && p.live_streams() == count + 1);
        let d = window.desk.borrow();
        assert_eq!(d.tabs.len(), count);
        let mut bytes = 0;
        for (i, t) in d.tabs.iter().enumerate() {
            let v = &t.harness.view;
            assert!(
                v.online && v.session_id == t.target && v.error.is_none(),
                "warm tab {i}"
            );
            assert_eq!(t.target, Some(format!("session_stream_{i:03}")));
            if i >= streams {
                let n = v.rows.iter().map(|r| r.text.len()).sum::<usize>();
                assert_eq!(n, 64 * 1024, "warm history in tab {i}");
                bytes += n;
            }
        }
        parking = json!({"history_bytes":bytes, "monitored_before":d.monitored_tabs(),
            "live_before":p.live_streams(), "warm_ms":start.elapsed().as_millis(),
            "debug_assertions":cfg!(debug_assertions), "idle_advance_s":if soak {0} else {31}});
    }
    let real_idle = soak.then(|| start_soak(&mut window));
    #[cfg(target_os = "macos")]
    if cycle {
        assert_eq!((streams, count), (52, 52));
        super::perf_tabs::bind(&window);
    }
    window.app.fill("#draft", "stream test");
    window.app.frames(4);
    #[cfg(target_os = "macos")]
    let mut samples = vec![super::perf_tabs::memory("connected", Some(&window), None)];
    let sent = now_us();
    window.app.click("#send");
    for i in 1..streams {
        window.desk.borrow_mut().tabs[i]
            .harness
            .dispatch(Command::Send {
                text: format!("stream test {i:02}"),
            })
            .unwrap();
    }
    let mut received = vec![Vec::new(); streams];
    let mut visible = vec![];
    let mut last = vec![0; streams];
    let run = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(33));
        let mut d = window.desk.borrow_mut();
        let mut changed = d.poll();
        let polled = now_us();
        let mut done = true;
        for (i, sample) in expected.iter().enumerate() {
            let tab = &d.tabs[i];
            let view = &tab.harness.view;
            assert!(
                view.online && view.session_id == tab.target && view.error.is_none(),
                "tab {i}"
            );
            let mut rows = view
                .rows
                .iter()
                .filter(|row| row.role == "assistant" && !row.text.is_empty());
            let text = rows.next().map(|r| r.text.as_str()).unwrap_or_default();
            assert!(
                rows.next().is_none() && sample.starts_with(text) && text.len() >= last[i],
                "duplicate, mixed or truncated stream in tab {i}"
            );
            last[i] = text.len();
            // Each numbered marker takes seven UTF-8 bytes, plus a space between markers.
            received[i].resize((text.len() + 1) / 8, polled);
            done &= !view.running && text == sample.as_str();
        }
        if mixed && !parked && received.iter().all(|r| !r.is_empty()) {
            let p = peer.as_ref().unwrap();
            assert!(
                d.tabs[..streams].iter().all(|t| t.harness.view.running)
                    && received.iter().all(|r| r.len() < chunks),
                "all three replies must still be streaming during parking, live streams {}",
                p.live_streams()
            );
            if park_start.is_none() {
                assert_eq!(p.live_streams(), count + 1);
                assert_eq!(d.monitored_tabs(), count);
                #[cfg(target_os = "macos")]
                samples.push(super::perf_tabs::memory("before_park", Some(&window), None));
                park_start = Some(Instant::now());
            }
            // The soak uses only normal Desktop::poll, including while idle.
            if !soak {
                changed |= d.poll_parked(Instant::now() + Duration::from_secs(31));
            }
            let sleeping = d.tabs[streams..].iter().filter(|t| asleep(t)).count();
            if sleeping == count - streams
                && p.live_streams() == streams + 1
                && d.monitored_tabs() == count
            {
                assert!(d.tabs[..streams].iter().all(|t| t.harness.view.running));
                parked = true;
                parking["parked"] = json!(sleeping);
                parking["live_after"] = json!(p.live_streams());
                parking["monitored_after"] = json!(d.monitored_tabs());
                parking["park_us"] = json!(park_start.unwrap().elapsed().as_micros());
                if let Some(since) = real_idle {
                    parking["idle_ms"] = json!(since.elapsed().as_millis());
                }
                parking["markers_at_park"] =
                    json!(received.iter().map(Vec::len).collect::<Vec<_>>());
                #[cfg(target_os = "macos")]
                samples.push(super::perf_tabs::memory("parked", Some(&window), None));
            }
        }
        if parked {
            assert!(d.tabs[streams..].iter().all(asleep));
            assert_eq!(peer.as_ref().unwrap().live_streams(), streams + 1);
        }
        let trace = d.trace_update(changed);
        let data = changed.then(|| Lua::from_json(&d.state().to_string()).unwrap());
        drop(d);
        if let Some(data) = data {
            window.app.host.shared("astra", Lua::Nil).set(data);
        }
        if let Some(trace) = trace {
            window.app.host.shared("astra.trace", Lua::Nil).set(trace);
        }
        let switch = cycle && switches.len() < count && received.iter().all(|r| !r.is_empty());
        let start = now_us();
        if switch {
            assert!(window.app.host.run_command("shell.next_session"));
        }
        window.app.frames(1);
        let rendered = now_us();
        assert_eq!(window.app.error(), None);
        let active = window.desk.borrow().active;
        let highest = window
            .app
            .texts()
            .iter()
            .flat_map(|line| line.split_whitespace())
            .filter_map(|word| {
                word.strip_prefix('S')?
                    .strip_suffix('ж')?
                    .parse::<usize>()
                    .ok()
            })
            .inspect(|n| assert_eq!(*n / chunks, active, "another chat in the foreground frame"))
            .max();
        if switch {
            assert_eq!(active, (switches.len() + 1) % count);
            assert!(highest.is_some(), "missing live reply on first frame");
            assert!(
                received[active].len() < chunks,
                "tab completed before switch"
            );
            switches.push(rendered - start);
        }
        if active == 0
            && let Some(n) = highest
        {
            assert!(n < chunks && n + 1 >= visible.len());
            visible.resize(n + 1, rendered);
        }
        #[cfg(target_os = "macos")]
        if run.elapsed().as_millis() >= 250 * samples.len() as u128 {
            samples.push(super::perf_tabs::memory("receiving", Some(&window), None));
        }
        if done && visible.len() == chunks {
            break;
        }
        assert!(run.elapsed() < Duration::from_secs(30), "incomplete stream");
    }
    let d = window.desk.borrow();
    assert_eq!(d.tabs.len(), count);
    for (i, t) in d.tabs.iter().enumerate() {
        let v = &t.harness.view;
        if mixed {
            assert_eq!(t.target, Some(format!("session_stream_{i:03}")));
            if i >= streams {
                assert!(asleep(t));
                continue;
            }
        }
        assert!(v.online && v.session_id == t.target);
        for role in ["user", "assistant"] {
            assert_eq!(
                v.rows.iter().filter(|r| r.role == role).count(),
                usize::from(i < streams)
            );
        }
    }
    let received: Vec<_> = received.into_iter().flatten().collect();
    let mut report = if cycle {
        assert_eq!(switches.len(), count);
        json!({"view_us":received,"switch_frame_us":switches,"sent_us":sent})
    } else {
        json!({"view_us":received,"frame_us":visible,"sent_us":sent})
    };
    #[cfg(target_os = "macos")]
    {
        samples.push(super::perf_tabs::memory("complete", Some(&window), None));
        report["memory"] = serde_json::Value::Array(samples);
    }
    if let Some(peer) = peer {
        use std::os::unix::fs::MetadataExt;

        if mixed {
            assert!(parked);
            assert_eq!(d.monitored_tabs(), count);
            assert_eq!(peer.live_streams(), streams + 1);
            parking["live_complete"] = json!(peer.live_streams());
            parking["stream_ms"] = json!(run.elapsed().as_millis());
            report["parking"] = parking;
        }
        assert_eq!(d.machine_info()["transport"], "Iroh");
        for t in &d.tabs {
            assert!(
                matches!(&t.host.profile, Profile::Iroh { target, .. } if target == &peer.ticket)
            );
        }
        let key = base
            .join("client/iroh/secret.key")
            .symlink_metadata()
            .unwrap();
        assert!(key.is_file() && key.mode() & 0o777 == 0o600);
        drop(d);
        if soak {
            finish_soak(&mut window, &peer, &mut report["parking"]);
        }
        drop(window);
        let opened = peer.stream_count();
        let (accepted, denied) = peer.finish();
        assert_eq!(denied, 0);
        assert_eq!(accepted, 1);
        assert!(opened >= count);
        report["iroh_streams"] = json!(opened);
        report["iroh_connections"] = json!(accepted);
    }
    fs::write(base.join("client.json"), report.to_string()).unwrap();
}
