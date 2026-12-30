//! Two processes with disjoint profiles. Only the owner can dial the Unix bridge.
use super::*;

const DRAFT: &str = "Owner draft from laptop";
const LOCAL: &str = "Draft written over Iroh";
const UPDATED: &str = "Owner changed B";
const VIEWER: &str = "Edited B on the second machine";
const OFFLINE: &str = "Offline changes on laptop";
const CONCURRENT: &str = "Concurrent owner changes";
fn checkpoint(ui: &mut Window, count: usize) {
    ui.settle(|d| {
        let t = d.tab();
        t.edited.is_none() && t.sharing.settled() && d.shared.synced(t, count)
    });
}

#[test]
#[ignore = "run via astra/fixtures/iroh_tabs.py with a private Jcode executable"]
fn isolated_iroh_tabs() {
    let base = PathBuf::from(env::var_os("ASTRA_TABS_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert_eq!(base.parent(), Some(Path::new("/private/tmp")));
    assert!(
        base.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("zj-tabs-")
    );
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    if let Ok(side) = env::var("ASTRA_TABS_SIDE") {
        let count: usize = fs::read_to_string(base.join("count"))
            .unwrap()
            .parse()
            .unwrap();
        assert!((2..=99).contains(&count));
        let home = base.join(&side);
        assert_eq!(jcode_sdk::user_jcode_home(), home.join("jcode"));
        assert_eq!(PathBuf::from(env::var_os("HOME").unwrap()), home);
        match side.as_str() {
            "owner" => owner(&base, &home, count),
            "viewer" => viewer(&base, &home, count, None),
            _ => unreachable!(),
        }
        fs::write(home.join("passed"), "").unwrap();
        return;
    }

    let mut local = client(&base, "owner", "viewer");
    let mut remote = client(&base, "viewer", "owner");
    assert!(remote.0.wait().unwrap().success());
    assert!(local.0.wait().unwrap().success());
}

fn client(base: &Path, side: &str, other: &str) -> Peer {
    let home = base.join(side);
    let mut cmd = Process::new("/usr/bin/sandbox-exec");
    // The viewer gets no local API, relay, discovery service, or access to the owner's files.
    let mut policy = format!(
        r#"(version 1)(allow default)(deny network-outbound)
        (allow network-outbound (remote udp "localhost:*"))
        (deny file-read* file-write* (subpath "{0}/{other}") (subpath "{0}/jcode"))
        (deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.securityd.xpc"))"#,
        base.display()
    );
    let api = if side == "owner" {
        policy += &format!(
            r##"(allow network-outbound (remote unix-socket (regex #"^{}/")))"##,
            base.display()
        );
        base.join("runtime/verified.sock")
    } else {
        home.join("no-local-bridge.sock")
    };
    cmd.args(["-p", &policy])
        .arg(env::current_exe().unwrap())
        .args([
            "--ignored",
            "--nocapture",
            "--exact",
            thread::current().name().unwrap(),
        ])
        .env_clear()
        .current_dir(&home)
        .env("HOME", &home)
        .env("CFFIXED_USER_HOME", &home)
        .env("TMPDIR", home.join("tmp"))
        .env("XDG_CONFIG_HOME", &home)
        .env("OPENRIG_HOME", home.join("rig"))
        .env("JCODE_HOME", home.join("jcode"))
        .env("JCODE_TEST_SESSION", "1")
        .env("JCODE_API_SOCKET", api)
        .env("ASTRA_PROFILE", home.join("profile"))
        .env("ASTRA_TABS_HOME", base)
        .env("ASTRA_TABS_SIDE", side)
        .env("ZGX_OFFSCREEN", "1")
        .env("ZGX_NO_ACTIVATE", "1")
        .env("ZGX_CLIPBOARD", "memory");
    if let Some(dir) = env::var_os("ASTRA_TEST_RENDER") {
        cmd.env("ASTRA_TEST_RENDER", dir);
    }
    if side == "owner" {
        cmd.env("ASTRA_TABS_PID", env::var("ASTRA_TABS_PID").unwrap());
    }
    Peer(cmd.spawn().unwrap())
}

fn connect(home: &Path, transport: &str, count: usize) -> Window {
    let mut ui = launch(home);
    assert_eq!(ui.desk.borrow().machine_info()["transport"], transport);
    ui.app
        .click(r##"#jcode-inspector >> role:button "Connect""##);
    ui.settle(|d| d.tab().harness.view.catalog.len() >= count + 1);
    ui
}

fn act(ui: &Window, op: &str, arg: Value) {
    let mut desk = ui.desk.borrow_mut();
    let token = desk.tab().token();
    desk.act(json!({"token":token, "op":op, "arg":arg}))
        .unwrap();
}

// Keep polling the publisher while the other process drives its window.
fn wait(path: &Path, mut poll: impl FnMut()) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(40),
            "Peer missed {:?}",
            path.file_name()
        );
        poll();
        thread::sleep(Duration::from_millis(25));
    }
}

fn owner(base: &Path, home: &Path, count: usize) {
    let mut ui = connect(home, "This Mac", count);
    let id = |title: &str| {
        ui.desk
            .borrow()
            .tab()
            .harness
            .view
            .catalog
            .iter()
            .find(|s| s.title == title)
            .unwrap()
            .id
            .clone()
    };
    let a = id("Workspace A");
    let b = id("Workspace B");
    let pid: u32 = env::var("ASTRA_TABS_PID").unwrap().parse().unwrap();
    assert_eq!(
        ui.desk
            .borrow()
            .tab()
            .harness
            .search_client()
            .unwrap()
            .runtime_identity
            .as_ref()
            .unwrap()
            .pid,
        pid
    );
    ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
    ui.app.frames(32);
    for id in [&a, &b] {
        act(&ui, "open", json!({"id":id}));
        ui.settle(|d| d.tab().harness.view.session_id.as_ref() == Some(id));
    }
    ui.app.frames(24);
    ui.app.fill("#draft", DRAFT);
    ui.settle(|d| d.tab().draft.text == DRAFT);

    let restore = base.join("restore").exists();
    if restore {
        ui.settle(|d| d.tab().edited.is_none());
    }
    if count > 2 {
        // Recreate a large restored layout without attaching background sessions.
        let mut d = ui.desk.borrow_mut();
        let host = d.tab().host.clone();
        let mut cold: Vec<_> = d
            .tab()
            .harness
            .view
            .catalog
            .iter()
            .filter(|s| s.title.starts_with("Restored "))
            .map(|s| (s.title.clone(), s.id.clone()))
            .collect();
        assert_eq!(cold.len(), count - 2);
        cold.sort();
        for (_, id) in cold {
            d.push_tab(
                host.clone(),
                Some(id),
                false,
                false,
                uuid::Uuid::new_v4().to_string(),
            )
            .unwrap();
        }
        d.dirty = true;
    }
    if restore {
        ui.desk.borrow_mut().save_layout().unwrap();
        drop(ui);
        fs::write(base.join("saved"), "").unwrap();
        wait(&base.join("seeded"), || {});
        ui = launch(home);
        {
            let d = ui.desk.borrow();
            assert_eq!(d.tabs.len(), count + 1);
            assert!(d.tabs.iter().all(|t| !t.harness.view.online));
            assert_eq!(d.tab().target.as_ref(), Some(&b));
        }
        // A single Connect attaches only the active chat, even on the source Mac.
        ui.app
            .click(r##"#jcode-inspector >> role:button "Connect""##);
        ui.settle(|d| d.tab().harness.view.session_id.as_ref() == Some(&b));
        assert_eq!(
            ui.desk
                .borrow()
                .tabs
                .iter()
                .filter(|t| t.harness.view.online)
                .count(),
            1
        );
    }
    if restore {
        ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
        ui.app.frames(24);
    }
    checkpoint(&mut ui, count);
    let peer = loopback(base.join("peer.sock"));
    fs::write(base.join("ticket.tmp"), &peer.ticket).unwrap();
    fs::rename(base.join("ticket.tmp"), base.join("ticket")).unwrap();
    wait(&base.join("opened"), || ui.settle(|_| true));
    ui.settle(|d| {
        d.tabs
            .iter()
            .any(|t| t.target.as_ref() == Some(&a) && t.draft.text == LOCAL)
    });
    assert_eq!(ui.desk.borrow().tab().draft.text, DRAFT);
    ui.app.fill("#draft", UPDATED);
    ui.settle(|d| d.tab().draft.text == UPDATED);
    checkpoint(&mut ui, count);
    let left = ui
        .desk
        .borrow()
        .tabs
        .iter()
        .find(|t| t.target.as_ref() == Some(&a))
        .unwrap()
        .pane
        .clone();
    act(&ui, "close_panes", json!({"ids":[left]}));
    checkpoint(&mut ui, count - 1);
    ui.settle(|d| d.tab().draft.text == VIEWER);
    ui.app.frames(16);
    assert_eq!(ui.app.text("#draft"), VIEWER);
    ui.capture("iroh-owner-received");
    fs::write(base.join("returned"), "").unwrap();
    wait(&base.join("offline"), || ui.settle(|_| true));
    ui.app.fill("#draft", CONCURRENT);
    ui.settle(|d| d.tab().draft.text == CONCURRENT);
    checkpoint(&mut ui, count - 1);
    fs::write(base.join("concurrent"), "").unwrap();
    wait(&base.join("updated"), || ui.settle(|_| true));
    ui.settle(|d| d.tab().draft.text == OFFLINE);
    peer.revoke.send(false).unwrap();
    wait(&base.join("revoked"), || ui.settle(|_| true));
    peer.runtime.block_on(peer.endpoint.close());
    let (authorized, _) = peer.runtime.block_on(peer.server).unwrap();
    assert!(authorized >= 2);
    assert_eq!(ui.desk.borrow().tab().draft.text, OFFLINE);
}

#[test]
#[ignore = "requires a disposable Iroh guest and an isolated test identity"]
fn isolated_guest_tabs() {
    let base = PathBuf::from(env::var_os("ASTRA_REMOTE_GUEST").unwrap())
        .canonicalize()
        .unwrap();
    assert_eq!(base.parent(), Some(Path::new("/private/tmp")));
    assert!(
        base.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("z6-")
    );
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    assert_eq!(jcode_sdk::user_jcode_home(), base.join("store"));
    assert_eq!(
        PathBuf::from(env::var_os("HOME").unwrap()),
        base.join("home")
    );
    let ip: std::net::Ipv4Addr = fs::read_to_string(base.join("allow-guest-tabs"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(ip.is_private() || ip.is_loopback());
    let home = base.join("viewer");
    fs::create_dir(&home).unwrap();
    viewer(&base, &home, 2, Some(ip));
}

fn viewer(base: &Path, home: &Path, count: usize, guest: Option<std::net::Ipv4Addr>) {
    wait(&base.join("ticket"), || {});
    let mut target = fs::read_to_string(base.join("ticket")).unwrap();
    if let Some(ip) = guest {
        use iroh::EndpointAddr;
        use iroh_tickets::endpoint::EndpointTicket;
        // Keep only the private address verified by the guest setup channel.
        let endpoint = EndpointAddr::from(target.parse::<EndpointTicket>().unwrap());
        let socket = endpoint
            .ip_addrs()
            .find(|addr| addr.ip() == std::net::IpAddr::V4(ip))
            .map(|addr| std::net::SocketAddr::new(addr.ip(), addr.port()))
            .expect("Guest ticket has no direct route");
        target =
            EndpointTicket::new(EndpointAddr::new(endpoint.id).with_ip_addr(socket)).to_string();
    }
    let remote = profile::Remote::Iroh {
        name: "Laptop".into(),
        target,
        relay_urls: vec!["https://127.0.0.1:9/".into()],
    };
    let store = Store::open(home.join("profile")).unwrap();
    store
        .save_machines(
            &Default::default(),
            &profile::Machines {
                default_host: Some(remote.host().key()),
                profiles: vec![remote],
            },
        )
        .unwrap();
    let mut ui = connect(home, "Iroh", count);
    // The source's oldest chats may not be in the viewer's first catalog page.
    ui.settle(|d| {
        d.machine_info()["shared_tabs"]
            .as_array()
            .is_some_and(|rows| rows.len() == count)
    });
    if guest.is_some() {
        let d = ui.desk.borrow();
        let v = &d.tab().harness.view;
        assert!(!v.local_owner);
        assert!(v.capabilities.iter().any(|c| c == "resolve_sessions_v1"));
        assert_eq!(v.catalog.len(), 3);
    }
    let list = ui.desk.borrow().machine_info();
    let rows = &list["shared_tabs"];
    assert_eq!(rows[0]["title"], "Workspace A");
    assert_eq!(rows[1]["title"], "Workspace B");
    let a = rows[0]["id"].as_str().unwrap().to_owned();
    let b = rows[1]["id"].as_str().unwrap().to_owned();
    assert!(ui.desk.borrow().tabs.iter().all(|t| t.target.is_none()));
    ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
    ui.app.frames(32);
    ui.capture("iroh-shared-tabs");
    ui.app.click("#remote-tabs");
    ui.app.frames(16);
    ui.app.click("#remote-tabs");
    ui.app.frames(16);

    fs::write(base.join("single"), "").unwrap();
    for _ in 0..2 {
        ui.app.click(&format!("#remote-tab-{a}"));
        ui.settle(|d| d.tab().harness.view.session_id.as_ref() == Some(&a));
        assert_eq!(
            ui.desk
                .borrow()
                .tabs
                .iter()
                .filter(|t| t.target.is_some())
                .count(),
            1
        );
    }
    fs::write(base.join("bulk"), "").unwrap();
    for attempt in 0..2 {
        if attempt == 0 {
            ui.app.click("#open-remote-tabs");
            ui.settle(|d| d.tabs.iter().filter(|t| t.target.is_some()).count() == count);
            ui.app.frames(32);
            ui.capture("iroh-open-tabs");
        } else {
            let v = ui.desk.borrow().machine_info()["shared_version"].clone();
            act(&ui, "shared_open_all", json!({"version":v}));
        }
        let desk = ui.desk.borrow();
        assert_eq!(desk.tab().target.as_ref(), Some(&a));
        assert_eq!(
            desk.tabs.iter().filter(|t| t.target.is_some()).count(),
            count
        );
        for t in &desk.tabs {
            assert_eq!(
                t.draft.text,
                if t.target.as_ref() == Some(&b) {
                    DRAFT
                } else {
                    ""
                }
            );
        }
    }
    let settled = Instant::now();
    ui.settle(|_| settled.elapsed() >= Duration::from_millis(350));
    if base.join("reconnect").exists() {
        fs::write(base.join("pause"), "").unwrap();
        act(&ui, "disconnect", json!({}));
        ui.settle(|d| d.tabs.iter().all(|t| !t.harness.view.online));
        fs::write(base.join("resume"), "").unwrap();
        act(&ui, "connect", json!({}));
        ui.settle(|d| {
            d.tab().harness.view.session_id.as_ref() == Some(&a)
                && d.machine_info()["shared_tabs"]
                    .as_array()
                    .is_some_and(|rows| rows.len() == count)
        });
    }
    let tab = {
        let desk = ui.desk.borrow();
        assert_eq!(
            desk.tabs
                .iter()
                .filter(|t| t.target.is_some() && t.harness.view.online)
                .count(),
            1
        );
        let tab = desk
            .tabs
            .iter()
            .find(|t| t.target.as_ref() == Some(&b))
            .unwrap();
        assert!(!tab.harness.view.online);
        tab.id
    };
    let first = ui.desk.borrow().tab().id;
    ui.app.fill("#draft", LOCAL);
    ui.settle(|d| d.tab().draft.text == LOCAL);
    checkpoint(&mut ui, count);
    fs::write(base.join("opened"), "").unwrap();
    ui.settle(|d| {
        let m = d.machine_info();
        let rows = &m["shared_tabs"];
        rows.as_array().is_some_and(|r| r.len() == count - 1) && rows[0]["id"] == b
    });
    assert_eq!(
        ui.desk.borrow().tab().harness.view.session_id.as_ref(),
        Some(&a)
    );
    fs::write(base.join("choose"), "").unwrap();
    ui.app.click(&format!("#jcode-tab-{tab}"));
    ui.settle(|d| d.tab().harness.view.session_id.as_ref() == Some(&b));
    ui.settle(|d| d.tab().draft.text == UPDATED);
    ui.app.frames(20);
    assert_eq!(ui.app.text("#draft"), UPDATED);
    ui.capture("iroh-viewer-received");
    // The host closed A. The viewer still owns its local tab, focus and draft.
    ui.app.click(&format!("#jcode-tab-{first}"));
    ui.settle(|d| d.tab().id == first && d.tab().harness.view.session_id.as_ref() == Some(&a));
    ui.app.frames(24);
    assert_eq!(ui.app.text("#draft"), LOCAL);
    assert!(ui.app.find(&format!("#remote-tab-{a}")).is_none());
    ui.capture("iroh-retained-a");
    if guest.is_some() {
        act(&ui, "disconnect", json!({}));
    } else {
        ui.app.click(&format!("#jcode-tab-{tab}"));
        ui.settle(|d| d.tab().id == tab);
        ui.app.fill("#draft", VIEWER);
        ui.settle(|d| d.tab().draft.text == VIEWER);
        checkpoint(&mut ui, count - 1);
        wait(&base.join("returned"), || ui.settle(|_| true));
        act(&ui, "disconnect", json!({}));
        ui.settle(|d| d.tabs.iter().all(|t| !t.harness.view.online));
        ui.app.fill("#draft", OFFLINE);
        ui.settle(|d| d.tab().draft.text == OFFLINE && d.tab().edited.is_none());
        ui.desk.borrow_mut().save_layout().unwrap();
        drop(ui);
        fs::write(base.join("offline"), "").unwrap();
        wait(&base.join("concurrent"), || {});
        ui = launch(home);
        {
            let d = ui.desk.borrow();
            assert_eq!(d.tab().draft.text, OFFLINE);
            assert_eq!(d.tab().target.as_ref(), Some(&b));
            assert!(d.tabs.iter().all(|t| !t.harness.view.online));
        }
        ui.app
            .click(r##"#jcode-inspector >> role:button "Connect""##);
        ui.settle(|d| {
            d.tab().harness.view.session_id.as_ref() == Some(&b) && d.tab().sharing.conflicted()
        });
        ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
        ui.app.frames(24);
        assert_eq!(ui.app.text("#draft"), OFFLINE);
        assert_eq!(
            ui.desk.borrow().state()["draft"]["shared_conflict"]["preview"],
            CONCURRENT
        );
        ui.capture("iroh-conflict");
        let stale = json!({"token":ui.desk.borrow().tab().token(),"op":"shared_draft","arg":{"choice":"shared","version":"0"}});
        assert!(ui.desk.borrow_mut().act(stale).is_err());
        assert_eq!(ui.desk.borrow().tab().draft.text, OFFLINE);
        ui.app.click("#shared-keep");
        checkpoint(&mut ui, count - 1);
        assert_eq!(ui.desk.borrow().tab().draft.text, OFFLINE);
        fs::write(base.join("updated"), "").unwrap();
    }
    ui.settle(|d| {
        d.tabs.iter().all(|t| !t.harness.view.online)
            && d.machine_info()["shared_tabs"]
                .as_array()
                .is_none_or(Vec::is_empty)
    });
    let done = if guest.is_some() {
        "disconnected"
    } else {
        "revoked"
    };
    fs::write(base.join(done), "").unwrap();
}
