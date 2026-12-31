//! Real ZGX gesture -> Rust services -> loopback peers -> ZGX projection.
use super::*;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command as Process, Stdio},
    thread,
};
use zgx_script::testing::TestApp;
#[cfg(target_os = "macos")]
mod perf_tabs;

struct Peer(Child);
impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn peer(script: &str, args: &[&str]) -> (Peer, String) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(script);
    let mut child = Peer(
        Process::new("python3")
            .arg(path)
            .args(args)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(child.0.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(!line.is_empty());
    (child, line.trim().to_string())
}

struct Window {
    app: TestApp,
    desk: Rc<RefCell<Desktop>>,
}
impl Window {
    fn new(desk: Desktop) -> Self {
        Self::make(desk, false)
    }
    fn make(desk: Desktop, clipboard: bool) -> Self {
        Self::stored(desk, clipboard, None)
    }
    fn stored(desk: Desktop, clipboard: bool, storage: Option<PathBuf>) -> Self {
        let desk = Rc::new(RefCell::new(desk));
        let service = Rc::downgrade(&desk);
        let load = |rt: &zgx::reactive::Runtime| {
            let host = ScriptHost::new(
                rt,
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui/app.luau"),
            );
            let host = match storage {
                Some(path) => host.storage(path),
                None => host,
            };
            host.shared("platform", "macos");
            host.shared("window", "main");
            host.shared("jcode", true);
            crate::shell_services(&host);
            install_history_images(&host, &desk);
            let active = service.clone();
            Workspace::install_terminal(move |rt| {
                active
                    .upgrade()?
                    .borrow()
                    .tab()
                    .workspace
                    .mount_terminal(rt)
            });
            crate::mermaid::install(&host, None);
            host.window_size(rt.signal((1320., 846.)));
            host.shared(
                "astra",
                Lua::from_json(&desk.borrow().state().to_string()).unwrap(),
            );
            host.shared("astra.trace", desk.borrow_mut().trace_update(true).unwrap());
            let meter = host.shared("astra.voice", Lua::from_json("{}").unwrap());
            host.action("astra", move |v| {
                let Some(service) = service.upgrade() else {
                    return;
                };
                let mut d = service.borrow_mut();
                let recording = d.recording.is_some();
                if let Err(err) = d.invoke(&v) {
                    d.notice = err;
                    d.dirty = true;
                }
                if recording != d.recording.is_some() {
                    drop(d);
                    meter.set(Lua::from_json("{}").unwrap());
                }
            });
            host
        };
        let app = if clipboard {
            TestApp::with_desktop(load)
        } else {
            TestApp::new(load)
        };
        app.ui.scene.borrow_mut().resize(1320., 846.);
        voice_editor::install(&app.host, &app.ui);
        app.frames(8);
        Self { app, desk }
    }
    #[track_caller]
    fn settle(&mut self, ready: impl Fn(&Desktop) -> bool) {
        let start = Instant::now();
        loop {
            let mut d = self.desk.borrow_mut();
            let recording = d.recording.is_some();
            let change = d.poll();
            let meter = d.voice_update(recording);
            let trace = d.trace_update(change);
            let done = ready(&d);
            let data = change.then(|| Lua::from_json(&d.state().to_string()).unwrap());
            drop(d);
            if let Some(data) = data {
                self.app.host.shared("astra", Lua::Nil).set(data);
            }
            if let Some(frame) = trace {
                self.app.host.shared("astra.trace", Lua::Nil).set(frame);
            }
            if let Some(frame) = meter {
                self.app.host.shared("astra.voice", Lua::Nil).set(frame);
            }
            self.app.frames(4);
            assert_eq!(self.app.error(), None);
            if done {
                break;
            }
            if start.elapsed() > Duration::from_secs(10) {
                panic!("Timed out. {}", self.app.tree());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    fn action(&mut self, name: &str) {
        let selector = self
            .desk
            .borrow()
            .rig
            .view()
            .rows
            .iter()
            .flat_map(|r| &r.actions)
            .find(|a| a.label.contains(name))
            .map(|a| format!("#astra-rig-action-{}", a.id))
            .unwrap_or_else(|| panic!("Missing {name}: {}", self.app.tree()));
        // Fleet may answer while the native inspector is still sliding in.
        // Wait for the button center to clear the clip, then click once.
        assert!(
            self.app.wait_until(|app| {
                let Some(node) = app.find(&selector) else {
                    return false;
                };
                let scene = app.ui.scene.borrow();
                let b = scene.hit_bounds(node);
                scene
                    .hit_test_all(b.x + b.width / 2., b.y + b.height / 2.)
                    .contains(&node)
            }),
            "{name} did not become clickable"
        );
        self.app.click(&selector);
    }
    fn wait_text(&mut self, expected: &str) {
        let start = Instant::now();
        while !self.app.texts().join(" ").contains(expected) {
            self.app.frames(4);
            assert_eq!(self.app.error(), None);
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{}",
                self.app.tree()
            );
            thread::sleep(Duration::from_millis(10));
        }
        self.app.frames(24);
    }

    fn capture(&mut self, name: &str) {
        crate::ui_tests::capture(&mut self.app, name, 1320, 846);
    }
}

#[test]
fn fleet_existing_chat_inbox_decision_and_refresh() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let sock = tmp.path().join("api.sock");
    let (_core, base) = peer("rig_fixture.py", &[]);
    let (_harness, _) = peer("harness_fixture.py", &["--socket", sock.to_str().unwrap()]);
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new(&base).unwrap();
    desk.hosts[0].profile = Profile::Local { socket: sock };
    desk.tabs[0].host = desk.hosts[0].clone();
    let mut ui = Window::new(desk);
    ui.capture("01-connect");
    ui.app.click("#connect");
    ui.settle(|d| !d.tab().harness.view.catalog.is_empty());
    for i in 0..2 {
        assert!(ui.app.host.run_command("fleet"));
        ui.settle(|d| {
            d.rig.view().section == "Fleet" && !d.rig.view().busy && !d.rig.view().rows.is_empty()
        });
        if i == 0 {
            ui.capture("02-fleet");
        }
        ui.action("Open Jcode");
        ui.settle(|d| {
            d.jump > i
                && d.tab()
                    .harness
                    .view
                    .rows
                    .iter()
                    .any(|r| r.text.contains("review the pending request"))
        });
        let desk = ui.desk.borrow();
        assert_eq!(desk.tabs.len(), 2);
        assert_eq!(desk.tab().target.as_deref(), Some("session_1"));
        assert!(desk.tab().managed && desk.tab().harness.view.read_only);
    }
    ui.settle(|d| d.rig.view().decision_owner.is_some() && !d.rig.view().busy);
    ui.app.frames(48);
    assert!(ui.app.tree().contains("Which check should run?"));
    ui.capture("03-chat");
    assert!(ui.app.host.run_command("inbox"));
    let ready = |d: &Desktop| {
        d.rig.view().section == "Inbox"
            && !d.rig.view().busy
            && d.rig
                .view()
                .rows
                .iter()
                .any(|row| row.actions.iter().any(|a| a.label.contains("Smoke test")))
    };
    ui.settle(ready);
    ui.capture("04-inbox");
    let counts = || {
        ureq::get(&format!("{base}/_stats"))
            .call()
            .unwrap()
            .into_json::<Value>()
            .unwrap()
    };
    assert_eq!(counts()["post"], 0);
    ui.settle(ready);
    ui.action("Smoke test");
    assert!(ui.desk.borrow().rig.view().prompt.is_none());
    ui.settle(|d| !d.rig.view().busy && d.rig.view().notice.contains("recorded") && !ready(d));
    assert_eq!(counts()["post"], 1);
    assert_eq!(counts()["recorded"], 1);
    ui.capture("06-receipt");
    assert!(ui.app.host.run_command("dismiss"));
    ui.settle(|d| d.rig.view().section.is_empty());
    assert!(ui.app.host.run_command("theme"));
    ui.app.frames(16);
    ui.capture("07-theme");
    assert!(ui.app.host.run_command("close"));
    ui.settle(|d| d.tabs.len() == 1);
    assert!(!ui.app.tree().contains("review the pending request"));
}

/// Use a disposable Jcode home with the fake OpenAI model and isolated socket.
/// The marker is written by the test operator, never by the application.
#[test]
#[ignore = "requires a disposable local Jcode daemon with a fake model"]
fn isolated_jcode_composer_and_reopen() {
    let dir = PathBuf::from(std::env::var_os("ASTRA_DISPOSABLE_SERVER").unwrap());
    assert_eq!(
        std::fs::read_to_string(dir.join(".allow-astra-ui-test"))
            .unwrap()
            .trim(),
        "synthetic-only"
    );
    let tmp = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desk.hosts[0].profile = Profile::Local {
        socket: dir.join("runtime/api.sock"),
    };
    desk.tabs[0].host = desk.hosts[0].clone();
    desk.tabs[0].draft.cwd = dir.join("home").display().to_string();
    let mut ui = Window::new(desk);
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.online);
    ui.app.fill("#draft", "[e2e:ask-user]");
    ui.app.frames(5);
    ui.settle(|d| d.tab().draft.text == "[e2e:ask-user]");
    ui.app.click("#send");
    ui.settle(|d| !d.tab().harness.view.decisions.is_empty());
    let sid = ui.desk.borrow().tab().target.clone().unwrap();
    assert!(ui.desk.borrow().tab().draft.text.is_empty());
    assert!(ui.app.tree().contains("Alpha"));
    ui.app.click("#ask-option-1-1");
    ui.app.frames(6);
    let stamp = ui.desk.borrow().tab().harness.view.decisions[0]
        .stamp
        .clone();
    ui.app.click(&format!("#submit-{stamp}"));
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        v.decisions.is_empty() && !v.running
    });
    assert!(ui.app.host.run_command("models"));
    ui.settle(|d| !d.tab().harness.view.models.is_empty());
    ui.app.host.run_command("dismiss");
    ui.app.host.run_command("close");
    ui.settle(|d| d.tabs.len() == 1 && d.tab().target.is_none());
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.catalog.iter().any(|s| s.id == sid));
    let token = ui.desk.borrow().tab().token();
    ui.desk
        .borrow_mut()
        .act(json!({"token":token,"op":"open","arg":{"id":sid}}))
        .unwrap();
    ui.settle(|d| {
        d.tab()
            .harness
            .view
            .rows
            .iter()
            .any(|r| r.text.contains("[e2e:ask-user]"))
    });
    assert_eq!(
        ui.desk
            .borrow()
            .tab()
            .harness
            .view
            .rows
            .iter()
            .filter(|r| r.text.contains("[e2e:ask-user]"))
            .count(),
        1
    );
    ui.app.host.run_command("files");
    ui.settle(|d| !d.tab().workspace.view.busy && d.tab().workspace.view.local_owner);
}
#[test]
fn unlisted_slash_commands_cannot_submit_even_in_a_new_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    let token = desk.tab().token();
    for command in [
        "/publish",
        "  /subscribe",
        "/diagnostics verbose",
        "/unknown",
    ] {
        desk.act(json!({"op":"draft","token":token,"arg":{"text":command}}))
            .unwrap();
        let error = desk
            .act(json!({"op":"send","token":token,"arg":{"text":command}}))
            .unwrap_err();
        assert!(error.contains("Unsupported slash"));
        assert!(!desk.tab().draft.uncertain && desk.tab().sending.is_none());
    }
}

#[test]
fn child_and_parent_share_a_tab_only_on_their_own_host() {
    let tmp = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    let personal = desk.hosts[0].clone();
    let other = Host {
        profile: Profile::Local {
            socket: tmp.path().join("other.sock"),
        },
        name: "Other".into(),
        self_host_id: None,
    };
    for host in [personal, other] {
        for id in ["root", "child"] {
            desk.select(host.clone(), Some(id.into()), false, false)
                .unwrap();
            desk.tabs.last_mut().unwrap().harness.view.online = true;
        }
        let v = &mut desk.tabs.last_mut().unwrap().harness.view;
        v.workers = serde_json::from_value(json!([
            {"session_id":"child","status":"running","parent_session_id":"middle"},
            {"session_id":"middle","status":"running","parent_session_id":"root"}
        ]))
        .unwrap();
    }
    let v = desk.state();
    assert_eq!(v["root"], "root");
    assert_eq!(v["tabs"].as_array().unwrap().len(), 3);
    assert_eq!(v["tabs"][2]["name"], "Other");
}
mod ade_live;
mod local_start;
mod machine_ui;
mod multihost;
mod navigation;
mod projects;
mod studio_files;
mod studio_live;
mod studio_mail;
mod studio_press;

#[test]
fn native_diagnostics_settings_toggles_clears_and_does_not_connect() {
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("profile");
    let mut desk = Desktop::new(Store::open(profile.clone()).unwrap()).unwrap();
    desk.diagnostics = crate::diagnostics::Diagnostics::new(profile.clone());
    assert!(desk.diagnostics.enabled());
    desk.diagnostics.event("app", "start", None, 1);
    let mut ui = Window::new(desk);
    assert!(ui.app.host.run_command("shell.settings"));
    ui.app.frames(36);
    ui.app.click(r#"role:tab "Jcode""#);
    ui.app.frames(36);
    assert_eq!(ui.app.error(), None);
    ui.app.scroll(r#"role:switch "Compact transcript""#, 620.);
    ui.app.frames(28);
    let toggle = ui.app.bounds(r#"role:switch "Local diagnostics""#);
    assert!(toggle.y >= 0. && toggle.y + toggle.height < 846.);
    ui.capture("diagnostics");
    ui.app.click(r#"role:switch "Local diagnostics""#);
    ui.settle(|d| !d.diagnostics.busy() && !d.diagnostics.enabled());
    ui.app.click("#clear-diagnostics");
    ui.settle(|d| !d.diagnostics.busy());
    assert!(!ui.desk.borrow().tab().harness.view.online);
    assert!(ui.desk.borrow().notice.is_empty());
    drop(ui);
    assert!(!crate::diagnostics::Diagnostics::new(profile.clone()).enabled());
    let log = profile.join("diagnostics/events.jsonl");
    assert!(std::fs::read(log).unwrap_or_default().is_empty());
}

#[test]
fn diagnostics_cover_panel_changes_without_replaying_a_command_or_clearing_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("profile");
    let mut desk = Desktop::new(Store::open(profile.clone()).unwrap()).unwrap();
    desk.diagnostics = crate::diagnostics::Diagnostics::new(profile.clone());
    let ui = Window::new(desk);
    ui.desk.borrow_mut().notice = "existing notice".into();
    for name in [
        "hosts",
        "hosts",
        "dismiss",
        "files",
        "dismiss",
        "changes",
        "dismiss",
        "shell.settings",
    ] {
        assert!(ui.app.host.run_command(name));
        ui.app.frames(24);
        assert_eq!(ui.app.error(), None);
    }
    assert_eq!(ui.desk.borrow().notice, "existing notice");
    assert!(!ui.desk.borrow().tab().harness.view.online);
    drop(ui);
    let log = profile.join("diagnostics/events.jsonl");
    let events = std::fs::read_to_string(log).unwrap_or_default();
    let rows: Vec<Value> = events
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    for area in ["host", "files", "git", "settings"] {
        let opens = rows
            .iter()
            .filter(|r| r["area"] == area && r["code"] == "open")
            .map(|r| r["samples"].as_u64().unwrap())
            .sum::<u64>();
        assert_eq!(opens, 1, "{area} panel count in {events}");
    }
    assert!(!events.contains("existing notice"));
}

#[test]
fn draft_autosave_includes_final_dictation_and_keeps_the_editor_unsent() {
    let tmp = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.tabs[0].harness.view.online = true;
    let mut ui = Window::new(desk);
    ui.app.fill("#draft", "Review ");
    ui.settle(|d| d.tab().draft.text == "Review ");
    {
        let mut desk = ui.desk.borrow_mut();
        let view = &mut desk.tabs[0].harness.view;
        view.transcript = Some("this change".into());
        view.transcript_id = 1;
        desk.dirty = true;
    }
    ui.settle(|d| d.tab().draft.text == "Review this change" && d.tab().edited.is_none());
    let desk = ui.desk.borrow();
    let tab = desk.tab();
    assert_eq!(ui.app.text("#draft"), "Review this change");
    assert_eq!(
        desk.store.load(&tab.key()).unwrap().text,
        "Review this change"
    );
    assert!(tab.sending.is_none() && tab.harness.view.queue.is_empty());
}

#[test]
fn native_shell_home() {
    let tmp = tempfile::tempdir().unwrap();
    let desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    let mut ui = Window::new(desk);
    ui.app.frames(36);
    assert_eq!(ui.app.error(), None);
    ui.capture("00-integrated");
    if let Some(dir) = std::env::var_os("ASTRA_TEST_RENDER") {
        std::fs::write(PathBuf::from(dir).join("home.tree"), ui.app.tree()).unwrap();
    }
    assert!(ui.app.tree().contains("Connect"), "{}", ui.app.tree());
    for page in ["shell.settings", "voice"] {
        ui.app.click("#draft");
        assert!(ui.app.host.run_command(page));
        ui.app.frames(24);
        assert!(ui.app.find("#shell-settings").is_some());
        assert!(ui.app.find(r#"role:tab "Archived""#).is_none());
        ui.app.keys("Escape");
        ui.app.frames(24);
        assert!(
            ui.app
                .tree()
                .lines()
                .any(|line| line.contains("#draft") && line.contains(" focused")),
            "Message field lost focus after closing {page}"
        );
        assert!(!ui.desk.borrow().tab().harness.view.online);
    }
}
mod files;

mod ask_files_live;
mod attachments;
mod btw;
mod commands;
mod content;
mod continuity;
mod queue_live;
mod queue_ui;
mod rig_live;
mod surfaces_live;

mod recovery;

mod timeline;
mod trace_focus;

mod stream_live;
