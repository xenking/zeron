use super::*;
use std::{env, fs, os::unix::fs::PermissionsExt, path::Path};

mod guest;
mod paired;
mod shared_tabs;

#[test]
#[ignore = "run with astra/fixtures/desktop_restore.py and a private Jcode binary"]
fn isolated_desktop_restore() {
    let root = PathBuf::from(env::var_os("ASTRA_RESTORE_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(
        root.starts_with("/private/tmp")
            && root
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("zj-restore-")
    );
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    assert_eq!(jcode_sdk::user_jcode_home(), root.join("client"));
    assert_eq!(
        jcode_sdk::api_socket_path(),
        root.join("runtime/verified.sock").canonicalize().unwrap()
    );
    let mut w = launch(&root);
    w.app
        .click(r##"#jcode-inspector >> role:button "Connect""##);
    w.settle(|d| d.machine_info()["can_restore"] == true);
    let pid = env::var("ASTRA_RESTORE_PID")
        .unwrap()
        .parse::<u32>()
        .unwrap();
    assert_eq!(
        w.desk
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
    w.app.frames(24);
    w.app
        .click(r##"#jcode-inspector >> role:button "Restore Desktop tabs""##);
    w.settle(|d| d.tabs.len() == 3 && d.visible.len() == 2);
    w.app.frames(36);
    let d = w.desk.borrow();
    assert_eq!(d.tab().draft.route.model.as_deref(), Some("fixture-only"));
    assert!(d.tab().draft.text.is_empty());
    assert!(!d.tab().harness.view.online);
    assert_eq!(d.tabs[1].draft.route.effort.as_deref(), Some("high"));
    let left = format!("#split-lane-{}", d.tabs[1].pane);
    let right = format!("#split-lane-{}", d.tab().pane);
    drop(d);
    let a = w.app.bounds(&left).width;
    let b = w.app.bounds(&right).width;
    assert!((a / (a + b) - 0.4).abs() < 0.01);
    w.capture("desktop-import");
    w.app
        .click(r##"#jcode-inspector >> role:button "Connect""##);
    w.settle(|d| {
        d.tab()
            .harness
            .view
            .models
            .iter()
            .any(|m| m == "fixture-only")
    });
    assert_eq!(
        w.desk.borrow().tab().harness.view.pending_model.as_deref(),
        Some("fixture-only")
    );
    w.app.click(&left);
    w.settle(|d| d.tab().pane == d.tabs[1].pane);
    w.app.frames(28);
    if !w.desk.borrow().tab().harness.view.online {
        w.app
            .click(r##"#jcode-inspector >> role:button "Connect""##);
    }
    w.settle(|d| !d.tab().harness.view.models.is_empty());
    w.app.frames(36);
    assert_eq!(w.app.text("#draft"), "Hold for review");
    assert_eq!(
        w.desk.borrow().tab().harness.view.pending_model.as_deref(),
        Some("missing")
    );
    w.capture("desktop-review");
    fs::write(root.join("passed"), "drafts restored").unwrap();
}

fn assert_shared_draft(draft: &Draft) {
    assert_eq!(
        draft.route.model.as_deref(),
        Some("claude-oauth:claude-fable-5-2")
    );
    assert_eq!(draft.route.effort.as_deref(), Some("low"));
    let (text, files) = crate::desktop::media::wire(draft).unwrap();
    assert_eq!(text, "Private fixture text [#paste 3] [#image 1]");
    assert_eq!(files, draft.files);
    assert_eq!(draft.pastes.len(), 1);
    assert_eq!(draft.pastes[0].anchor, 3);
    assert_eq!(draft.pastes[0].text, "inline\ncontent");
    assert_eq!(draft.files.len(), 1);
    let path = &draft.files[0];
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(image::image_dimensions(path).unwrap(), (1, 1));
}

fn launch(root: &Path) -> Window {
    let store = Store::open(root.join("profile")).unwrap();
    let mut ui = Window::stored(
        Desktop::new(store).unwrap(),
        false,
        Some(root.join("profile/script-state")),
    );
    ui.app.frames(24);
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(44);
    ui
}

#[test]
fn connections_save_alias_change_default_reopen_iroh_and_revoke() {
    // Run UI clicks in isolation. A blur or Save must never launch SSH.
    let temp = tempfile::tempdir_in("/private/tmp").unwrap();
    const KEY: &str = "ASTRA_MACHINE_UI_TEST";
    const STUB: &str = r#"#!/bin/sh
case "$*" in
    *SessionType=default*ControlMaster=yes*restore.invalid*"api --stdio")
        echo primary >> "$HOME/restore-channels" ;;
    *SessionType=default*ControlMaster=no*ProxyCommand=/bin/false*restore.invalid*"api --stdio")
        echo companion >> "$HOME/restore-channels" ;;
    *) echo no >> "$HOME/ssh-called"; exit 1 ;;
esac
exec /usr/bin/nc -U "$HOME/peer.sock"
"#;
    let dir = if let Some(dir) = env::var_os(KEY) {
        assert_eq!(env::var_os("PATH").as_ref(), Some(&dir));
        assert_eq!(env::var_os("HOME").as_ref(), Some(&dir));
        let dir = PathBuf::from(dir);
        assert_eq!(fs::read_to_string(dir.join("ssh")).unwrap(), STUB);
        dir
    } else {
        let ssh = temp.path().join("ssh");
        fs::write(&ssh, STUB).unwrap();
        fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
        let root = temp.path();
        let (_core, base) = peer("rig_fixture.py", &["--session", "managed"]);
        let (_harness, _) = peer(
            "harness_fixture.py",
            &[
                "--socket",
                root.join("peer.sock").to_str().unwrap(),
                "--side-trace",
                root.join("machine.jsonl").to_str().unwrap(),
                "--label",
                "Iroh",
                "--desktop-tabs",
            ],
        );
        Store::open(root.join("profile")).unwrap();
        let profiles = root.join("profile/profiles.json");
        fs::write(&profiles, json!({"core":base,"hosts":[]}).to_string()).unwrap();
        fs::set_permissions(&profiles, fs::Permissions::from_mode(0o600)).unwrap();
        let mut child = Process::new(env::current_exe().unwrap());
        child
            .args(["--exact", thread::current().name().unwrap()])
            .env_clear()
            .env(KEY, temp.path())
            .env("HOME", temp.path())
            .env("PATH", temp.path())
            .env("JCODE_HOME", temp.path().join("jcode"));
        if let Some(dir) = env::var_os("ASTRA_TEST_RENDER") {
            child.env("ASTRA_TEST_RENDER", dir);
        }
        let output = child.output().unwrap();
        let report = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && report.contains("1 passed"),
            "{report}"
        );
        assert_eq!(
            fs::read_to_string(temp.path().join("ssh-called")).unwrap(),
            "no\n"
        );
        let channels = fs::read_to_string(root.join("restore-channels")).unwrap();
        assert!(channels.starts_with("primary\ncompanion\n"), "{channels}");
        if let Some(out) = env::var_os("ASTRA_TEST_RENDER") {
            fs::copy(
                root.join("machine.jsonl"),
                PathBuf::from(out).join("machine.jsonl"),
            )
            .unwrap();
        }
        return;
    };

    assert_eq!(jcode_sdk::user_jcode_home(), dir.join("jcode"));
    fs::create_dir_all(dir.join("jcode")).unwrap();
    // Even if a text field submits too early, the only relay is loopback.
    fs::write(
        dir.join("jcode/config.toml"),
        "[iroh]\nrelay_urls = [\"https://127.0.0.1:9/\"]\n",
    )
    .unwrap();
    ssh(&dir);
    iroh(&dir);
    ssh_restore(&dir);
    let trace = fs::read_to_string(dir.join("machine.jsonl")).unwrap();
    assert!(!trace.contains("Private fixture text"));
    assert!(!trace.contains("iVBOR") && !trace.contains("aW5saW5lCmNvbnRlbnQ="));
    assert!(!trace.contains("Keep the SSH draft"));
    assert_eq!(trace.matches("desktop_state_get").count(), 3);
    let calls = trace
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap());
    let mut subscriptions = 0;
    for call in calls {
        match call["req"].as_str() {
            Some("desktop_state_get") => assert_eq!(call["space"], "desktop"),
            Some("desktop_state_subscribe") => {
                assert_eq!(call["space"], "zeron-tabs");
                subscriptions += 1;
            }
            _ => {}
        }
    }
    assert!(subscriptions > 0);
    for forbidden in [
        "desktop_state_put",
        "send_message",
        "create_session",
        "queue_prompt",
    ] {
        assert!(!trace.contains(forbidden), "{forbidden}");
    }
}

fn ssh(dir: &Path) {
    let launch = || launch(dir);
    let mut ui = launch();
    ui.app.click("#ssh-settings");
    ui.app.frames(20);
    ui.app.type_text("#ssh-alias", "user@host.invalid");
    ui.app.frames(12);
    ui.app.click(r#"role:button "Save profile""#);
    ui.settle(|d| d.hosts.len() == 2);
    ui.app.frames(18);
    assert!(ui.desk.borrow().tabs.iter().all(|t| !t.harness.view.online));
    assert_eq!(ui.desk.borrow().tabs.len(), 1);
    let key = ui.desk.borrow().hosts[1].key();
    ui.app.click("#ssh-settings");
    ui.app.click("#machine-default");
    ui.app.frames(20);
    ui.app.click(r#"role:button "Set default""#);
    ui.settle(|d| d.machines.default_host.as_ref() == Some(&key));
    ui.app.frames(20);
    ui.capture("machine-01-ssh-saved");
    drop(ui);

    let mut ui = launch();
    assert_eq!(ui.desk.borrow().machines.default_host.as_ref(), Some(&key));
    ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
    ui.app.frames(40);
    ui.app.click(r#"role:button "New chat""#);
    ui.settle(|d| d.tab().host.key() == key);
    ui.app.frames(36);
    assert!(!dir.join("ssh-called").exists());
    ui.app.click("#connect");
    ui.settle(|d| !d.tab().harness.view.online && d.tab().harness.view.error.is_some());
    ui.app.frames(42);
    assert_eq!(ui.desk.borrow().tab().host.key(), key);
    assert!(ui.desk.borrow().tab().harness.view.catalog.is_empty());
    assert!(ui.desk.borrow().tab().recovery.is_none());
    assert!(dir.join("ssh-called").exists());
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(40);
    assert!(ui.app.tree().contains("SSH · user@host.invalid"));
    assert!(!ui.app.tree().contains("Restore Desktop tabs"));
    ui.capture("machine-02-ssh-offline");
    ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
    ui.app.frames(34);
    let id = ui.desk.borrow().tab().id;
    ui.app.hover(&format!("#jcode-tab-{id}"));
    ui.app.frames(32);
    ui.app.click(r#"role:button "Close tab""#);
    ui.settle(|d| d.tabs.len() == 1 && d.tab().host.profile.is_local());
    ui.app.frames(32);
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(44);
    assert!(ui.desk.borrow().tabs.iter().all(|t| !t.harness.view.online));
    ui.app.click("#machine-default");
    ui.app.frames(20);
    ui.app.click(r#"role:button "Set default""#);
    ui.settle(|d| d.machines.default_host.is_none());
    ui.app.frames(18);
    ui.app.click(r#"role:button "Forget profile""#);
    ui.settle(|d| d.hosts.len() == 1);
    ui.app.frames(20);
    ui.capture("machine-03-ssh-forgotten");
    assert_eq!(ui.app.error(), None);
}

// Use the real SDK and a disposable, direct Iroh endpoint. Authorization
// belongs to the peer, independently of the profile saved in the application.
pub(super) struct Loopback {
    streams: std::sync::Arc<crate::harness::peer_tests::StreamCounts>,
    runtime: tokio::runtime::Runtime,
    endpoint: iroh::Endpoint,
    pub(super) ticket: String,
    revoke: tokio::sync::watch::Sender<bool>,
    server: tokio::task::JoinHandle<(usize, usize)>,
}

impl Loopback {
    pub(super) fn stream_count(&self) -> usize {
        self.streams
            .opened
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn live_streams(&self) -> usize {
        self.streams.live.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn finish(self) -> (usize, usize) {
        self.runtime.block_on(self.endpoint.close());
        self.runtime.block_on(self.server).unwrap()
    }
}

pub(super) fn loopback(socket: PathBuf) -> Loopback {
    use iroh::{Endpoint, EndpointAddr, RelayMode, endpoint::presets};
    use iroh_tickets::endpoint::EndpointTicket;

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let endpoint = runtime.block_on(async {
        Endpoint::builder(presets::Minimal)
            .clear_ip_transports()
            .clear_address_lookup()
            .alpns(vec![jcode_sdk::IROH_HARNESS_ALPN.to_vec()])
            .bind_addr("127.0.0.1:0")
            .unwrap()
            .relay_mode(RelayMode::Disabled)
            .bind()
            .await
            .unwrap()
    });
    let addr = endpoint.bound_sockets()[0];
    assert!(addr.ip().is_loopback());
    let ticket =
        EndpointTicket::new(EndpointAddr::new(endpoint.id()).with_ip_addr(addr)).to_string();
    let (revoke, access) = tokio::sync::watch::channel(true);
    let streams = std::sync::Arc::new(crate::harness::peer_tests::StreamCounts::default());
    let stats = streams.clone();
    let listen = endpoint.clone();
    let server = runtime.spawn(async move {
        let mut client = None;
        let mut authorized = 0;
        let mut denied = 0;
        while let Some(incoming) = listen.accept().await {
            let Ok(peer) = incoming.await else {
                continue;
            };
            assert_eq!(*client.get_or_insert(peer.remote_id()), peer.remote_id());
            if !*access.borrow() {
                denied += 1;
                peer.close(1u32.into(), b"revoked");
                continue;
            }
            authorized += 1;
            tokio::spawn(crate::harness::peer_tests::forward(
                peer,
                socket.clone(),
                access.clone(),
                stats.clone(),
            ));
        }
        (authorized, denied)
    });
    Loopback {
        streams,
        runtime,
        endpoint,
        ticket,
        revoke,
        server,
    }
}

fn iroh(root: &Path) {
    use std::os::unix::fs::MetadataExt;

    let key = root.join("jcode/iroh/secret.key");
    assert!(
        !key.try_exists().unwrap(),
        "SSH must not create an Iroh identity"
    );
    let Loopback {
        streams: _,
        runtime,
        endpoint,
        ticket,
        revoke,
        server,
    } = loopback(root.join("peer.sock"));
    let mut ui = launch(root);
    ui.app.click("#iroh-settings");
    ui.app.frames(28);
    ui.app.fill(r#"role:textbox "Name (optional)""#, "Lab");
    ui.app
        .fill(r#"role:textbox "Endpoint ID or ticket""#, &ticket);
    let relay = "https://127.0.0.1:9/";
    ui.app
        .fill(r#"role:textbox "Relay URLs (optional)""#, relay);
    ui.app.click(r#"role:button "Save profile""#);
    ui.settle(|d| d.hosts.len() == 2);
    assert_eq!(ui.desk.borrow().tabs.len(), 1);
    assert_eq!(fs::read_to_string(root.join("machine.jsonl")).unwrap(), "");
    ui.app.click("#iroh-settings");
    ui.app.frames(32);
    ui.capture("machine-04-iroh-saved");
    drop(ui);

    let mut ui = launch(root);
    assert!(matches!(&ui.desk.borrow().hosts[1].profile,
         Profile::Iroh {target,relay_urls} if target==&ticket && relay_urls==&[relay]));
    assert!(
        !key.try_exists().unwrap(),
        "Save and restart must not dial Iroh"
    );
    ui.app.click(r##"#jcode-inspector >> role:button "Lab""##);
    ui.settle(|d| d.tab().harness.view.catalog.len() == 1 && !d.rig.is_checking("fixture-host"));
    let identity = key.symlink_metadata().unwrap();
    assert!(identity.is_file());
    assert_eq!(identity.mode() & 0o777, 0o600);
    ui.app.frames(38);
    ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
    ui.app.frames(36);
    ui.app
        .click(r##"#shell-sidebar >> role:button "Iroh · Workspace checks""##);
    ui.settle(|d| !d.tab().harness.view.rows.is_empty());
    ui.app.frames(36);
    assert!(ui.app.tree().contains("The local checkout is ready."));
    ui.capture("machine-05-iroh-connected");
    drop(ui);

    let mut ui = launch(root);
    assert_eq!(ui.desk.borrow().tab().host.name, "Lab");
    assert!(ui.desk.borrow().tab().harness.view.rows.is_empty());
    ui.app
        .click(r##"#jcode-inspector >> role:button "Connect""##);
    ui.settle(|d| !d.tab().harness.view.rows.is_empty());
    ui.app.frames(36);
    ui.capture("machine-06-iroh-reopened");
    ui.settle(|d| d.machine_info()["can_restore"] == true);
    ui.app.frames(24);
    assert_eq!(ui.desk.borrow().machine_info()["transport"], "Iroh");
    let before = ui.desk.borrow().tabs.len();
    let trace = root.join("machine.jsonl");
    assert!(
        !fs::read_to_string(&trace)
            .unwrap()
            .contains("desktop_state_get")
    );
    for number in 1..=2 {
        ui.app
            .click(r##"#jcode-inspector >> role:button "Restore Desktop tabs""##);
        ui.settle(|d| {
            d.restore_request.is_none()
                && fs::read_to_string(&trace)
                    .unwrap()
                    .matches("desktop_state_get")
                    .count()
                    == number
        });
        ui.app.frames(16);
        let d = ui.desk.borrow();
        assert_eq!(d.tabs.len(), before + 1, "{}", d.notice);
        assert_eq!(d.tab().target.as_deref(), Some("session_1"));
        assert!(d.tab().harness.view.online);
        let extra = d.tabs.last().unwrap();
        assert_shared_draft(&extra.draft);
        assert_eq!(extra.host.key(), d.tab().host.key());
        assert!(extra.target.is_none() && !extra.harness.view.online);
    }
    assert!(ui.app.tree().contains("No new tabs"));
    assert!(ui.desk.borrow().notice.is_empty());
    ui.capture("machine-06b-iroh-restored");
    revoke.send(false).unwrap();
    ui.settle(|d| {
        d.tabs.iter().all(|t| {
            !t.harness.view.online
                && t.harness.view.rows.is_empty()
                && t.harness.view.catalog.is_empty()
        })
    });
    ui.app.frames(42);
    assert_eq!(ui.desk.borrow().tab().host.name, "Lab");
    assert!(!ui.app.tree().contains("The local checkout is ready."));
    ui.capture("machine-07-iroh-revoked");
    ui.app
        .click(r##"#jcode-inspector >> role:button "Connect""##);
    ui.settle(|d| d.tab().harness.view.error.is_some() && !d.tab().harness.view.online);
    assert_eq!(ui.desk.borrow().tab().host.name, "Lab");
    assert!(ui.desk.borrow().tab().recovery.is_none());
    runtime.block_on(endpoint.close());
    let (authorized, denied) = runtime.block_on(server).unwrap();
    assert_eq!(key.symlink_metadata().unwrap().ino(), identity.ino());
    assert!(
        authorized >= 2 && denied >= 1,
        "{authorized} allowed, {denied} denied"
    );
}

// A second, explicit SSH selection exercises SDK stdio framing without sshd,
// user keys or a network. The only "ssh" on the child's PATH is STUB above.
fn ssh_restore(root: &Path) {
    let local = root.join("ssh-restore");
    Store::open(local.join("profile")).unwrap();
    let mut config: Value =
        serde_json::from_slice(&fs::read(root.join("profile/profiles.json")).unwrap()).unwrap();
    config["hosts"] =
        json!([{"name":"Lab SSH","profile":{"kind":"ssh","alias":"restore.invalid"}}]);
    let path = local.join("profile/profiles.json");
    fs::write(&path, config.to_string()).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    let mut ui = launch(&local);
    ui.app
        .click(r##"#jcode-inspector >> role:button "Lab SSH""##);
    ui.settle(|d| {
        d.machine_info()["can_restore"] == true && d.tab().harness.view.catalog.len() == 1
    });
    ui.app.frames(24);
    assert_eq!(ui.desk.borrow().machine_info()["transport"], "SSH");
    let n = ui.desk.borrow().tabs.len();
    ui.capture("machine-08-ssh-ready");
    let trace = root.join("machine.jsonl");
    let attempts = fs::read_to_string(&trace)
        .unwrap()
        .matches("attach_session")
        .count();
    ui.app
        .click(r##"#jcode-inspector >> role:button "Restore Desktop tabs""##);
    ui.settle(|d| d.restore_request.is_none() && d.tabs.len() == n + 2);
    ui.settle(|d| d.visible.len() == 2);
    ui.app.frames(22);
    ui.capture("machine-09-ssh-restored");
    let d = ui.desk.borrow();
    assert_eq!(d.tab().target.as_deref(), Some("session_1"));
    assert_eq!(d.tab().host.name, "Lab SSH");
    assert!(!d.tab().harness.view.online);
    assert_shared_draft(&d.tabs.last().unwrap().draft);
    assert!(d.notice.is_empty());
    let imported = d.tabs.last().unwrap().id;
    let left = format!("#split-lane-{}", d.tab().pane);
    let right = format!("#split-lane-{}", d.tabs.last().unwrap().pane);
    drop(d);
    let width = ui.app.bounds(&left).width;
    let ratio = width / (width + ui.app.bounds(&right).width);
    assert!(
        (ratio - 0.6).abs() < 0.01,
        "Desktop frame split was {ratio}"
    );
    ui.app.click(&right);
    ui.settle(|d| d.tab().id == imported);
    ui.app.frames(22);
    assert!(
        ui.app
            .tree()
            .contains("Private fixture text [#paste 3] \u{fffc}"),
        "{}",
        ui.app.tree()
    );
    ui.capture("machine-10-restored-draft");
    ui.app.host.save();
    drop(ui);
    let mut ui = launch(&local);
    let d = ui.desk.borrow();
    assert_shared_draft(&d.tab().draft);
    assert!(d.tabs.iter().all(|t| !t.harness.view.online));
    assert_eq!(
        fs::read_to_string(trace)
            .unwrap()
            .matches("attach_session")
            .count(),
        attempts
    );

    // Only an explicit Connect may attach the restored session. Opening a
    // second folder on this host leaves both the session and its draft intact.
    let original = d
        .tabs
        .iter()
        .find(|t| t.target.as_deref() == Some("session_1"))
        .unwrap()
        .id;
    let before = d.tabs.len();
    drop(d);
    ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
    ui.app.frames(36);
    ui.settle(|d| d.visible.len() == 2);
    let restored = ui.app.bounds(&left).width;
    // The Connections inspector was open before restart. Closing it gives
    // both lanes more room without changing the imported 60:40 split.
    let available = restored + ui.app.bounds(&right).width;
    assert!(restored > width);
    assert!((restored - available * ratio).abs() <= 2.);
    ui.app.click(&left);
    ui.settle(|d| d.tab().id == original);
    ui.app.frames(24);
    ui.app.click("#connect");
    ui.settle(|d| d.tab().folder_view()["remote_switch"] == true);
    ui.app.frames(32);
    ui.app.fill("#draft", "Keep the SSH draft");
    ui.settle(|d| d.tab().draft.text == "Keep the SSH draft");
    ui.app.click("#sidebar-add-project");
    ui.app.frames(24);
    ui.capture("machine-11a-remote-path");
    assert!(
        ui.app.find("#remote-folder-path").is_some(),
        "{}",
        ui.app.tree()
    );
    ui.app.fill("#remote-folder-path", "/srv/second project");
    ui.capture("machine-11-ssh-new-project");
    ui.app.keys("Enter");
    ui.settle(|d| d.tabs.len() == before + 1 && d.tab().harness.view.online);
    ui.app.frames(24);
    {
        let d = ui.desk.borrow();
        assert_eq!(d.tab().host.name, "Lab SSH");
        assert!(d.tab().target.is_none() && d.tab().draft.text.is_empty());
        assert_eq!(d.tab().draft.cwd, "/srv/second project");
    }
    ui.app.click(&format!("#jcode-tab-{original}"));
    ui.settle(|d| d.tab().id == original);
    ui.app.frames(24);
    assert_eq!(
        ui.desk.borrow().tab().harness.view.session_id.as_deref(),
        Some("session_1")
    );
    assert_eq!(ui.app.text("#draft"), "Keep the SSH draft");

    // A single click must not turn every restored tab into an SSH process.
    {
        let mut d = ui.desk.borrow_mut();
        let host = d.tab().host.clone();
        let act = |d: &mut Desktop, op: &str| {
            d.act(json!({"op":op,"arg":{},"token":d.tab().token()}))
                .unwrap()
        };
        act(&mut d, "disconnect");
        for i in 0..52 {
            d.push_tab(
                host.clone(),
                Some(format!("cold_{i}")),
                false,
                false,
                uuid::Uuid::new_v4().to_string(),
            )
            .unwrap();
        }
        act(&mut d, "connect");
        assert_eq!(d.tab().harness.view.status, "Connecting");
        assert!(
            d.tabs
                .iter()
                .rev()
                .take(52)
                .all(|t| t.harness.view.status != "Connecting")
        );
    }
    ui.settle(|d| d.tab().harness.view.online);
    assert!(
        ui.desk
            .borrow()
            .tabs
            .iter()
            .rev()
            .take(52)
            .all(|t| !t.harness.view.online && t.harness.view.error.is_none())
    );
}

#[test]
fn dedicated_desktop_read_rejects_a_different_hello_identity() {
    use jcode_sdk::{ConnectOptions, JcodeClient, UnixTransport};
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let launch = |name: &str| {
        let socket = dir.path().join(format!("{name}.sock"));
        let trace = dir.path().join(format!("{name}.jsonl"));
        let (peer, _) = peer(
            "harness_fixture.py",
            &[
                "--socket",
                socket.to_str().unwrap(),
                "--host",
                name,
                "--side-trace",
                trace.to_str().unwrap(),
                "--desktop-tabs",
            ],
        );
        (peer, socket, trace)
    };
    let (_one, origin, _) = launch("origin");
    let (_two, replacement, trace) = launch("replacement");
    let client = JcodeClient::connect_with(
        Box::new(UnixTransport::connect(&origin).unwrap()),
        ConnectOptions {
            ensure_runtime: false,
            ..ConnectOptions::default()
        },
    )
    .unwrap();
    let target = Profile::Local {
        socket: replacement,
    };
    let error = target.desktop_snapshot(&client).unwrap_err();
    assert!(error.contains("identity changed"));
    let requests = fs::read_to_string(trace).unwrap();
    assert!(requests.contains("hello"));
    assert!(!requests.contains("desktop_state_get"));
    let verified = Profile::Local { socket: origin };
    let state = verified.desktop_snapshot(&client).unwrap();
    assert_eq!(state.space, "desktop");
    assert_eq!(state.rev, 5);
}

#[test]
fn desktop_restore_checks_both_local_generations_before_reading() {
    use jcode_sdk::{ConnectOptions, JcodeClient, UnixTransport};
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let socket = dir.path().join("desktop.sock");
    let trace = dir.path().join("reads.jsonl");
    let (_peer, _) = peer(
        "harness_fixture.py",
        &[
            "--socket",
            socket.to_str().unwrap(),
            "--side-trace",
            trace.to_str().unwrap(),
            "--desktop-tabs",
            "--desktop-restarts",
        ],
    );
    let active = JcodeClient::connect_with(
        Box::new(UnixTransport::connect(&socket).unwrap()),
        ConnectOptions {
            ensure_runtime: false,
            ..ConnectOptions::default()
        },
    )
    .unwrap();
    let profile = Profile::Local { socket };
    assert_eq!(active.local_session_daemon().unwrap().1, 1);
    for changed in ["bridge", "daemon"] {
        let error = profile.desktop_snapshot(&active).unwrap_err();
        assert!(error.contains("identity changed"), "{changed}: {error}");
        assert!(
            !fs::read_to_string(&trace)
                .unwrap()
                .contains("desktop_state_get")
        );
    }
    assert_eq!(profile.desktop_snapshot(&active).unwrap().rev, 5);
    let requests = fs::read_to_string(trace).unwrap();
    assert_eq!(requests.matches("desktop_state_get").count(), 1);
    assert!(!requests.contains("attach_session"));
}
