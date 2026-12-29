//! Opt-in acceptance against a disposable pair of Core + Jcode servers.
//! Only isolated homes, operator-approved loopback origins and test data are accepted.
use super::*;
mod catalogs;
mod conflict;
mod decisions;
mod iroh;
mod ownership;
use std::{fs, path::Path};

fn read(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&fs::read(dir.join(name)).unwrap()).unwrap()
}

fn peer_data(dir: &Path) -> Value {
    assert_eq!(
        fs::read_to_string(dir.join(".allow-astra-core-test"))
            .unwrap()
            .trim(),
        "synthetic-only"
    );
    let peer = read(dir, "ready");
    let base = peer["base"].as_str().unwrap();
    let port = base
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    assert!(port > 8000);
    assert_eq!(base, format!("http://127.0.0.1:{port}"));
    assert_eq!(peer["sessions"].as_array().unwrap().len(), 2);
    peer
}

fn posts(dir: &Path) -> Vec<Value> {
    // Runtime activity hooks are posted by the daemon, independently of Astra.
    read(dir, "records")["posts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["path"] != "/api/activity/hooks")
        .cloned()
        .collect()
}

fn event(ui: &Window, op: &str, arg: Value) -> Result<(), String> {
    let mut d = ui.desk.borrow_mut();
    let token = d.tab().token();
    d.act(json!({"token":token,"op":op,"arg":arg}))
}

fn show(ui: &mut Window, name: &str) {
    if matches!(name, "Fleet" | "Inbox") {
        assert!(ui.app.host.run_command(&name.to_lowercase()));
    } else {
        event(ui, "rig", json!({"action":"show","value":name})).unwrap();
    }
    ui.settle(|d| d.rig.view().section == name && !d.rig.view().busy);
    let d = ui.desk.borrow();
    let v = d.rig.view();
    assert!(!v.rows.is_empty(), "{name} {}", v.notice);
    eprintln!("{name}: {} rows", v.rows.len());
}

fn buttons(ui: &Window, name: &str) -> Vec<(String, String)> {
    let d = ui.desk.borrow();
    d.rig
        .view()
        .rows
        .iter()
        .flat_map(|r| {
            r.actions
                .iter()
                .filter(|a| a.label.contains(name))
                .map(|a| (r.label.clone(), a.id.clone()))
        })
        .collect()
}

fn selected(ui: &mut Window, action: &str, which: usize) {
    let available = buttons(ui, action);
    let (_, id) = available
        .get(which)
        .unwrap_or_else(|| panic!("Missing {action} #{which}: {}", ui.app.tree()));
    let selector = format!("#astra-rig-action-{id}");
    let frame = ui.app.bounds("#astra-rig-scroll");
    let button = ui.app.bounds(&selector);
    if button.y < frame.y || button.y + button.height > frame.y + frame.height {
        ui.app
            .scroll("#astra-rig-scroll", button.y - frame.y - frame.height / 2.);
        ui.app.frames(12);
    }
    ui.app.click(&selector);
}

fn verify_inbox(ui: &mut Window, alpha: &Path, beta: &Path) {
    show(ui, "Fleet");
    let local = buttons(ui, "Open Jcode")
        .iter()
        .position(|(name, _)| name == "operator.agent")
        .unwrap();
    selected(ui, "Open Jcode", local);
    ui.settle(|d| d.rig.view().decision_owner.is_some() && !d.rig.view().busy);
    assert_eq!(
        ui.desk.borrow().tab().harness.view.host_id.as_deref(),
        Some("lab-alpha")
    );
    let snapshot = ui.desk.borrow().state();
    let active = snapshot["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tab| tab["managed"] == true)
        .unwrap();
    assert_ne!(active["title"], active["session"]);
    assert_eq!(active["title"], "Operator · kernel");
    let catalog = snapshot["j"]["catalog"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == active["session"])
        .unwrap();
    assert_eq!(catalog["title"], active["title"]);
    let managed = buttons(ui, "Smoke test");
    assert_eq!(
        managed.len(),
        1,
        "Only the current seat may offer the answer."
    );
    assert!(
        ui.app
            .find(&format!("#astra-rig-action-{}", managed[0].1))
            .is_some()
    );
    ui.capture("rig-managed-choice");
    assert!(ui.app.host.run_command("close"));
    ui.settle(|d| d.tabs.len() == 1 && d.rig.view().decision_owner.is_none());
    show(ui, "Inbox");
    event(ui, "rig", json!({"action":"click","id":managed[0].1})).unwrap();
    assert!(!ui.desk.borrow().rig.view().busy);
    let options = buttons(ui, "Smoke test");
    assert_eq!(options.len(), 2, "{}", ui.app.tree());
    let b = options
        .iter()
        .position(|(label, _)| label.starts_with("lab-beta"))
        .unwrap();
    let scenario = || posts(alpha).is_empty() && posts(beta).is_empty();
    assert!(scenario());
    let id = options[b].1.clone();
    ui.capture("rig-two-host-decision");
    selected(ui, "Smoke test", b);
    assert!(ui.desk.borrow().rig.view().prompt.is_none());
    event(ui, "rig", json!({"action":"click","id":id})).unwrap();
    ui.settle(|d| !d.rig.view().busy && d.rig.view().prompt.is_none());
    assert!(
        ui.desk.borrow().rig.view().notice.contains("recorded"),
        "{}",
        ui.desk.borrow().rig.view().notice
    );
    let p = posts(beta);
    assert!(posts(alpha).is_empty());
    assert_eq!(p.len(), 1);
    let row = &p[0];
    assert_eq!(row["path"], "/api/mission-control/action");
    assert_eq!(row["qitemId"], "same-task");
    assert_eq!(row["questionId"], "test");
    assert_eq!(row["optionId"], "smoke");
    assert_eq!(row["verb"], "answer");
    assert_eq!(row["revision"], true);
    assert_eq!(row["status"], 200);
    let remaining = buttons(ui, "Smoke test");
    assert_eq!(remaining.len(), 1);
    assert!(!remaining[0].0.starts_with("lab-beta"));
}

#[test]
#[ignore = "requires two disposable loopback Core servers, test Jcode homes and local model"]
fn isolated_core_fleet_inbox_and_panels() {
    let root = PathBuf::from(std::env::var_os("ASTRA_TEST_CORE").unwrap())
        .canonicalize()
        .unwrap();
    assert!(root.starts_with("/private/tmp") || root.starts_with("/tmp"));
    let alpha = root.join("lab-alpha");
    let beta = root.join("lab-beta");
    let a = peer_data(&alpha);
    let b = peer_data(&beta);
    assert_ne!(a["base"], b["base"]);
    assert_eq!(
        PathBuf::from(std::env::var_os("OPENRIG_HOME").unwrap()),
        alpha.join("openrig")
    );
    assert_eq!(jcode_sdk::user_jcode_home(), alpha.join("client"));
    for key in ["OPENRIG_AUTH_BEARER_TOKEN", "OPENRIG_TERMINAL_BEARER_TOKEN"] {
        assert!(std::env::var_os(key).is_none());
    }
    let tmp = tempfile::tempdir_in(&root).unwrap();
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new(a["base"].as_str().unwrap()).unwrap();
    desk.hosts[0].profile = Profile::Local {
        socket: alpha.join("runtime/verified.sock"),
    };
    desk.tabs[0].host = desk.hosts[0].clone();
    let mut ui = Window::new(desk);
    // Before any Core reads, a registered private session is never a writable
    // personal chat, even when this connection has no identity yet.
    let advisor = a["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "advisor-lead@kernel")
        .unwrap();
    assert!(
        event(&ui, "open", json!({"id":advisor["sid"]}))
            .unwrap_err()
            .contains("Fleet")
    );
    assert_eq!(ui.desk.borrow().tabs.len(), 1);
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.online);
    assert_eq!(
        ui.desk.borrow().tab().harness.view.host_id.as_deref(),
        Some("lab-alpha")
    );
    let sid = a["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "advisor-lead@kernel")
        .unwrap()["sid"]
        .as_str()
        .unwrap();
    assert!(
        ui.desk
            .borrow_mut()
            .seat("unregistered".into(), sid.to_string())
            .is_err()
    );
    for i in 1..=2 {
        show(&mut ui, "Fleet");
        let choices = buttons(&ui, "Open Jcode");
        assert_eq!(choices.len(), 4, "{}", ui.app.tree());
        assert_eq!(
            choices.iter().filter(|(s, _)| s == "advisor.lead").count(),
            2
        );
        let first = choices
            .iter()
            .position(|(s, _)| s == "advisor.lead")
            .unwrap();
        ui.capture("rig-two-host-fleet");
        selected(&mut ui, "Open Jcode", first);
        ui.settle(|d| d.jump >= i && d.tab().harness.view.session_id.is_some());
        {
            let d = ui.desk.borrow();
            assert_eq!(d.tabs.len(), 2);
            assert_eq!(d.tab().target.as_deref(), Some(sid));
            assert_eq!(d.tab().harness.view.session_id.as_deref(), Some(sid));
            assert!(matches!(&d.tab().host.profile, Profile::Private { .. }));
            assert!(d.tab().managed && d.tab().harness.view.read_only);
        }
        assert!(
            event(&ui, "send", json!({"text":"blocked"}))
                .unwrap_err()
                .contains("read-only")
        );
    }
    assert!(ui.app.host.run_command("close"));
    ui.settle(|d| d.tabs.len() == 1 && d.tab().target.is_none());
    // A window close must not retire either Core's seats or duplicate them.
    let before = [posts(&alpha), posts(&beta)];
    drop(ui);
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new(a["base"].as_str().unwrap()).unwrap();
    desk.hosts[0].profile = Profile::Local {
        socket: alpha.join("runtime/verified.sock"),
    };
    desk.tabs[0].host = desk.hosts[0].clone();
    let mut ui = Window::new(desk);
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.online);
    show(&mut ui, "Fleet");
    assert_eq!(buttons(&ui, "Open Jcode").len(), 4);
    assert_eq!([posts(&alpha), posts(&beta)], before);
    assert!(ui.app.host.run_command("dismiss"));
    ui.settle(|d| d.rig.view().section.is_empty());
    catalogs::verify_owner(&mut ui, &alpha, &beta);
    iroh::verify(&mut ui, &alpha, &beta);
    verify_inbox(&mut ui, &alpha, &beta);
    for section in [
        "Needs",
        "Chat",
        "Work",
        "Build",
        "Scopes",
        "Usage",
        "UsageHosts",
        "Cost",
        "Connections",
        "System",
        "Config",
        "Terminals",
    ] {
        show(&mut ui, section);
        if section == "Chat" {
            assert_eq!(buttons(&ui, "Conversation").len(), 4);
        }
    }
    assert!(posts(&alpha).is_empty());
    assert_eq!(posts(&beta).len(), 1);
    catalogs::verify(&mut ui, &alpha, &beta);
    verify_messages(&mut ui, &alpha);
    verify_waits(&mut ui, &alpha);
    verify_disruption(&mut ui, &alpha, &beta);
    conflict::verify(&mut ui, &alpha, &beta);
    verify_revocation(&mut ui, &alpha);
}

fn write(ui: &mut Window, action: &str, input: &str, notice: &str) {
    selected(ui, action, 0);
    ui.settle(|d| d.rig.view().prompt.is_some());
    ui.app
        .ui
        .dispatch(zgx::input::InputEvent::Text(input.to_owned()));
    ui.app.frames(6);
    ui.app.click("#astra-rig-confirm");
    ui.settle(|d| !d.rig.view().busy && d.rig.view().prompt.is_none());
    let d = ui.desk.borrow();
    assert!(
        d.rig.view().notice.contains(notice),
        "{}: {}",
        action,
        d.rig.view().notice
    );
}

fn verify_messages(ui: &mut Window, alpha: &Path) {
    for (i, role, seat) in [
        (0, "Advisor", "advisor-lead"),
        (1, "Operator", "operator-agent"),
    ] {
        show(ui, "Chat");
        let choices = buttons(ui, "Conversation");
        assert_eq!(choices.len(), 4);
        let index = choices.iter().position(|(label, _)| label == role).unwrap();
        selected(ui, "Conversation", index);
        ui.settle(|d| !d.rig.view().busy);
        let msg = format!("Isolated message for {role}");
        write(ui, "Message", &msg, "confirmed delivery");
        ui.settle(|d| d.rig.view().rows.iter().any(|r| r.detail == msg));
        let rows = posts(alpha);
        assert_eq!(rows.len(), i + 1);
        assert_eq!(rows[i]["status"], 200);
        assert!(
            rows[i]["path"]
                .as_str()
                .unwrap()
                .starts_with(&format!("/api/jcode-conversations/{seat}"))
        );
    }
    write(ui, "Set model", "fake-model-2", "model");
    // Newer Cores apply the change in this session. Earlier servers may
    // confirm only the persisted setting. Check each against a fresh read.
    let running = match ui.desk.borrow().rig.view().notice.as_str() {
        "Core confirmed the running model and saved setting." => "Running model fake-model-2 ·",
        "Verified the saved model. Check the running model separately."
        | "Saved for next launch. The running model may differ." => "Running model fake-model ·",
        notice => panic!("Unexpected model receipt: {notice}"),
    };
    let rows = posts(alpha);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2]["status"], 200);
    assert!(
        rows[2]["path"]
            .as_str()
            .unwrap()
            .starts_with("/api/seat/set-model/node/")
    );
    show(ui, "Chat");
    let index = buttons(ui, "Conversation")
        .iter()
        .position(|(label, _)| label == "Operator")
        .unwrap();
    selected(ui, "Conversation", index);
    ui.settle(|d| !d.rig.view().busy);
    assert!(
        ui.desk
            .borrow()
            .rig
            .view()
            .rows
            .iter()
            .any(|r| r.detail.contains(running) && r.detail.contains("Saved model fake-model-2"))
    );
    ui.capture("rig-managed-model");
}

fn verify_waits(ui: &mut Window, alpha: &Path) {
    fs::write(alpha.join("seed"), "trigger").unwrap();
    ui.settle(|_| alpha.join("extras").is_file());
    let meta = read(alpha, "extras");
    assert_eq!(meta["parked"], true);
    show(ui, "Inbox");
    let parked =
        |d: &Desktop| {
            d.rig.view().rows.iter().any(|r| {
                r.detail.contains("Parked ·") && r.detail.contains("pending-worker@kernel")
            })
        };
    assert!(parked(&ui.desk.borrow()), "{}", ui.app.tree());
    assert_eq!(buttons(ui, "Retire held message").len(), 1);
    assert_eq!(buttons(ui, "Allow fixture once").len(), 1);
    assert_eq!(buttons(ui, "Deny fixture").len(), 1);
    let count = posts(alpha).len();
    write(
        ui,
        "Allow fixture once",
        "Approved synthetic read",
        "Runner recorded",
    );
    let p = posts(alpha);
    assert_eq!(p.len(), count + 1);
    assert_eq!(
        p[count]["path"],
        format!(
            "/api/activity/permission-requests/{}/decide",
            meta["ask"].as_str().unwrap()
        )
    );
    assert_eq!(p[count]["optionId"], "allow");
    assert_eq!(p[count]["status"], 200);
    assert!(buttons(ui, "Deny fixture").is_empty());
    write(
        ui,
        "Retire held message",
        "Read in the test inbox",
        "recorded",
    );
    assert!(buttons(ui, "Retire held message").is_empty());
    let p = posts(alpha);
    assert_eq!(p.len(), count + 2);
    assert!(
        p[count + 1]["path"]
            .as_str()
            .unwrap()
            .starts_with("/api/seat/retire-held-message/operator-agent")
    );
    assert!(
        p[count + 1]["path"]
            .as_str()
            .unwrap()
            .ends_with("/held-one")
    );
    assert_eq!(p[count + 1]["status"], 200);
    fs::write(alpha.join("resume"), "trigger").unwrap();
    ui.settle(|_| alpha.join("resumed").is_file());
    show(ui, "Inbox");
    assert!(!parked(&ui.desk.borrow()));
}

fn verify_disruption(ui: &mut Window, alpha: &Path, beta: &Path) {
    let before = posts(alpha).len();
    show(ui, "Fleet");
    assert_eq!(buttons(ui, "Open Jcode").len(), 4);
    fs::write(beta.join("offline"), "trigger").unwrap();
    show(ui, "Fleet");
    assert_eq!(buttons(ui, "Open Jcode").len(), 2);
    fs::remove_file(beta.join("offline")).unwrap();
    show(ui, "Fleet");
    assert_eq!(buttons(ui, "Open Jcode").len(), 4);
    show(ui, "Inbox");
    assert_eq!(buttons(ui, "Smoke test").len(), 1);
    let id = buttons(ui, "Smoke test")[0].1.clone();
    ui.settle(|_| {
        read(alpha, "records")["gets"]["/api/activity/events"]
            .as_u64()
            .unwrap_or_default()
            >= 3
    });
    ui.settle(|d| d.rig.view().section == "Inbox" && !d.rig.view().busy);
    let options = buttons(ui, "Smoke test");
    assert_eq!(options.len(), 1);
    assert_eq!(options[0].1, id);
    assert!(ui.desk.borrow().rig.view().prompt.is_none());
    assert_eq!(posts(alpha).len(), before);
}

fn verify_revocation(ui: &mut Window, alpha: &Path) {
    show(ui, "Chat");
    let idx = buttons(ui, "Conversation")
        .iter()
        .position(|(name, _)| name == "Advisor")
        .unwrap();
    selected(ui, "Conversation", idx);
    ui.settle(|d| !d.rig.view().busy);
    let before = posts(alpha).len();
    selected(ui, "Message", 0);
    ui.settle(|d| d.rig.view().prompt.is_some());
    ui.app
        .ui
        .dispatch(zgx::input::InputEvent::Text("Should not be sent".into()));
    ui.app.frames(6);
    fs::write(alpha.join("revoke"), "trigger").unwrap();
    ui.settle(|_| alpha.join("revoked").is_file());
    ui.app.click("#astra-rig-confirm");
    ui.settle(|d| !d.rig.view().busy && d.rig.view().prompt.is_none());
    assert_eq!(posts(alpha).len(), before);
    assert!(buttons(ui, "Message").is_empty());
    assert!(ui.app.host.run_command("dismiss"));
    ui.settle(|d| d.rig.view().section.is_empty());

    // Reconnect via the unmodified bridge while Core identity is unavailable.
    // This second, already-known managed seat has no private registration.
    // Connect is idempotent for online panes. End the verified binding first.
    event(ui, "disconnect", json!({})).unwrap();
    ui.settle(|d| !d.tab().harness.view.online);
    let data = peer_data(alpha);
    let operator = data["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "operator-agent@kernel")
        .unwrap()["sid"]
        .as_str()
        .unwrap();
    {
        let mut desk = ui.desk.borrow_mut();
        let profile = Profile::Local {
            socket: alpha.join("runtime/api.sock"),
        };
        assert!(!profile::reserved_local_id(
            &jcode_sdk::user_jcode_home(),
            &profile,
            operator
        ));
        assert!(desk.rig.was_managed_locally(operator));
        desk.tabs[0].host.profile = profile;
    }
    // The previous verified binding must fail closed when the bridge stops
    // proving its identity. No session may be attached on the changed host.
    event(ui, "connect", json!({})).unwrap();
    ui.settle(|d| d.tab().harness.view.status == "Host changed");
    {
        let mut d = ui.desk.borrow_mut();
        assert!(!d.tab().harness.view.online);
        assert!(d.tab().harness.view.session_id.is_none());
        assert_eq!(d.tab().host.self_host_id.as_deref(), Some("lab-alpha"));
        // Model a freshly configured, identity-less local route. Core still
        // remembers managed seats and must reject direct writable opens.
        let mut fresh = d.hosts[0].clone();
        fresh.profile = d.tab().host.profile.clone();
        assert!(fresh.self_host_id.is_none());
        d.tabs[0].host = fresh;
    }
    event(ui, "connect", json!({})).unwrap();
    ui.settle(|d| d.tab().harness.view.online && d.tab().harness.view.host_id.is_none());
    assert!(
        event(ui, "open", json!({"id":operator}))
            .unwrap_err()
            .contains("Fleet")
    );
    assert_eq!(ui.desk.borrow().tabs.len(), 1);
}

#[test]
fn openrig_inspector_filter_navigation_and_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let (_core, base) = peer("rig_fixture.py", &[]);
    let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    d.rig = Rig::new(&base).unwrap();
    let mut ui = Window::new(d);
    show(&mut ui, "Fleet");
    ui.app.frames(36);
    ui.app
        .drag(r#"role:slider "Resize files""#, "#astra-rig-close");
    ui.app.frames(48);
    let inspector = ui.app.bounds("#jcode-inspector");
    assert!(inspector.width <= 390., "{inspector:?}");
    let close = ui.app.bounds("#astra-rig-close");
    assert!(close.x + close.width <= inspector.x + inspector.width);
    assert!(!ui.app.tree().contains("#astra-rig-fleet"));
    assert!(!ui.app.tree().contains("#astra-rig-inbox"));
    ui.app.click("#astra-rig-filter");
    ui.app.frames(8);
    ui.app
        .ui
        .dispatch(zgx::input::InputEvent::Text("operator.agent".into()));
    ui.app.frames(6);
    let tree = ui.app.tree();
    assert!(tree.contains("Test Mac") && tree.contains("kernel"));
    assert!(tree.contains("Open Jcode"));
    ui.capture("rig-filter");
    ui.app
        .ui
        .dispatch(zgx::input::InputEvent::Text(" missing".into()));
    ui.app.frames(6);
    assert!(ui.app.tree().contains("No matches"), "{}", ui.app.tree());
    ui.app.click("#astra-rig-filter");
    ui.app.frames(6);
    assert!(ui.app.tree().contains("Open Jcode"));
    ui.app.click("#astra-rig-refresh");
    ui.settle(|d| !d.rig.view().busy && !d.rig.view().rows.is_empty());

    ui.app.click(r#"role:button "OpenRig section""#);
    ui.app.frames(12);
    ui.capture("rig-sections");
    ui.app.click("#select-option-2");
    ui.settle(|d| d.rig.view().section == "Inbox" && !d.rig.view().busy);
    ui.capture("rig-inbox-narrow");
    let d = ui.desk.borrow();
    for (name, is_link) in [
        ("Open Jcode", true),
        ("Conversation", true),
        ("Smoke test", false),
        ("Full suite", false),
    ] {
        let action = d
            .rig
            .view()
            .rows
            .iter()
            .flat_map(|r| &r.actions)
            .find(|a| a.label == name)
            .unwrap();
        assert_eq!(action.is_link, is_link);
        let rect = ui.app.bounds(&format!("#astra-rig-action-{}", action.id));
        let frame = ui.app.bounds("#astra-rig-scroll");
        assert!(rect.x >= frame.x && rect.x + rect.width <= frame.x + frame.width);
    }
    drop(d);
    assert!(!ui.app.tree().contains("#astra-rig-confirm"));
    ui.app.click("#astra-rig-close");
    ui.settle(|d| d.rig.view().section.is_empty() && d.rig.view().prompt.is_none());
    assert!(!ui.app.tree().contains("#astra-rig-scroll"));
    let stats: Value = ureq::get(&format!("{base}/_stats"))
        .call()
        .unwrap()
        .into_json()
        .unwrap();
    assert_eq!(stats["post"], 0);
}

#[test]
fn work_filters_current_owner_chat_and_exact_fleet_return() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let sock = tmp.path().join("api.sock");
    let (_core, base) = peer("rig_fixture.py", &[]);
    let (_harness, _) = peer("harness_fixture.py", &["--socket", sock.to_str().unwrap()]);
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new(&base).unwrap();
    desk.hosts[0].profile = Profile::Local { socket: sock };
    desk.tabs[0].host = desk.hosts[0].clone();
    let mut ui = Window::new(desk);
    ui.app.click("#connect");
    ui.settle(|d| !d.tab().harness.view.catalog.is_empty());
    ui.app.fill("#draft", "Keep the original task open");
    ui.settle(|d| d.tab().draft.text == "Keep the original task open");
    let main = ui.desk.borrow().tab().id;
    ui.app.click("#fleet");
    ui.settle(|d| d.rig.view().section == "Fleet" && !d.rig.view().busy);
    ui.app.frames(32);
    ui.app.click(r#"role:button "OpenRig section""#);
    ui.app.frames(12);
    ui.app.click("#select-option-5");
    ui.settle(|d| d.rig.view().section == "Work" && !d.rig.view().busy);
    ui.app.frames(12);
    assert!(ui.app.tree().contains("Audit build inputs"));
    ui.app.click(r#"role:button "Owner""#);
    ui.app.frames(12);
    ui.app.click("#select-option-2");
    ui.app.frames(12);
    let tree = ui.app.tree();
    assert!(!tree.contains("Audit build inputs"));
    assert!(tree.contains("Record the acceptance run"));
    ui.app.click(r#"role:button "State""#);
    ui.app.frames(12);
    ui.app.click("#select-option-2");
    ui.app.frames(12);
    let tree = ui.app.tree();
    assert!(!tree.contains("Record the acceptance run"));
    assert!(tree.contains("Review the staged migration"));
    ui.capture("rig-work-filtered");
    let index = buttons(&ui, "Inspect")
        .iter()
        .position(|(title, _)| title == "Review the staged migration")
        .unwrap();
    selected(&mut ui, "Inspect", index);
    ui.settle(|d| !d.rig.view().busy);
    assert!(ui.app.tree().contains("Review the staged migration"));
    ui.action("Back");
    ui.settle(|d| !d.rig.view().busy);
    assert!(!ui.app.tree().contains("Record the acceptance run"));
    ui.app.click(r#"role:radio "Workflows""#);
    ui.app.frames(12);
    assert!(ui.app.tree().contains("gated-release"));
    let index = buttons(&ui, "Inspect")
        .iter()
        .position(|(title, _)| title == "gated-release")
        .unwrap();
    selected(&mut ui, "Inspect", index);
    ui.settle(|d| !d.rig.view().busy);
    ui.capture("rig-work-owner");
    assert!(
        ui.desk
            .borrow()
            .rig
            .view()
            .rows
            .iter()
            .any(|row| row.detail.contains("Owner operator@kernel")
                && row.detail.contains("Creator advisor@kernel")),
        "{}",
        ui.app.tree()
    );
    ui.action("Open Jcode session");
    ui.settle(|d| {
        d.tab().managed && d.tab().harness.view.session_id.as_deref() == Some("session_1")
    });
    assert!(ui.desk.borrow().tab().harness.view.read_only);
    ui.app.frames(36);
    ui.capture("rig-work-chat");
    assert!(ui.app.find("#send").is_none());
    assert!(ui.app.find("#draft").is_none());
    assert_eq!(ui.desk.borrow().state()["return_tab"]["id"], main);
    // The return affordance is bound to two live sessions on the same executor.
    {
        let mut d = ui.desk.borrow_mut();
        let origin = d.tabs.iter().position(|t| t.id == main).unwrap();
        let saved = d.tabs[origin]
            .harness
            .view
            .host_id
            .replace("foreign".into());
        assert!(d.return_tab(d.tab()).is_none());
        d.tabs[origin].harness.view.host_id = saved;
        d.tabs[origin].harness.view.online = false;
        assert!(d.return_tab(d.tab()).is_none());
        d.tabs[origin].harness.view.online = true;
        let selected = d.active;
        let before = d.tabs[selected]
            .harness
            .view
            .session_id
            .replace("other".into());
        assert!(d.return_tab(d.tab()).is_none());
        d.tabs[selected].harness.view.session_id = before;
        assert_eq!(d.state()["return_tab"]["id"], main);
    }
    ui.app.click("#back-to-fleet");
    ui.settle(|d| d.rig.view().section == "Fleet" && !d.rig.view().busy);
    ui.app.frames(36);
    let tree = ui.app.tree();
    assert!(
        tree.contains("Test Mac")
            && tree.contains("operator.agent")
            && tree.contains("Show all seats")
    );
    ui.capture("rig-work-fleet");
    ui.app.click(r#"role:button "Show all seats""#);
    ui.app.frames(12);
    assert!(!ui.app.tree().contains("Show all seats"));
    assert!(ui.app.host.run_command("dismiss"));
    ui.app.frames(30);
    ui.app.click("#side-back");
    ui.settle(|d| d.tab().id == main);
    ui.app.frames(32);
    assert_eq!(ui.app.text("#draft"), "Keep the original task open");
    assert!(ui.app.find("#back-to-fleet").is_none());
    ui.capture("rig-work-return");
    // Start the route validation, move away and back before polling the reply.
    ui.app.click("#fleet");
    ui.settle(|d| d.rig.view().section == "Fleet" && !d.rig.view().busy);
    ui.app.frames(30);
    ui.action("Open Jcode");
    {
        let mut d = ui.desk.borrow_mut();
        assert!(d.rig.view().busy);
        let origin = d.active;
        let seat = d.tabs.iter().position(|t| t.managed).unwrap();
        d.focus(seat);
        d.focus(origin);
    }
    ui.settle(|d| !d.rig.view().busy);
    assert_eq!(ui.desk.borrow().tab().id, main);
    assert_eq!(
        ui.desk.borrow().tab().draft.text,
        "Keep the original task open"
    );
}
