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
    assert!(matches!(count, 1 | 52) && matches!(chunks, 120 | 4096));
    let streams = options["streams"].as_u64().unwrap_or(1) as usize;
    let cycle = options["cycle"] == true;
    let mut switches = vec![];
    assert!(streams == 1 || (streams == count && chunks == 120));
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
        if i % 4 == 3 || i + 1 == count {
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
        let changed = d.poll();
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
