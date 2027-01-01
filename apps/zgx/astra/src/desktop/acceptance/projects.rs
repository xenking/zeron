//! ZGX event handlers and the pinned SDK against disposable project servers.
use super::*;

mod chips;
mod folders;
mod pane_trace;
use std::{fs, os::unix::fs::PermissionsExt, path::Path};
use zgx_script::driver::{drag_between, middle, right_click_at};

fn prepare(root: &Path, hosts: &[&str]) -> Vec<Peer> {
    let (core, base) = peer(
        "rig_fixture.py",
        &["--session", "managed", "--host", hosts[0]],
    );
    let mut peers = vec![core];
    let mut profiles = Vec::new();
    for name in hosts {
        let socket = root.join(format!("{name}.sock"));
        let trace = root.join(format!("{name}.jsonl"));
        let mut args = vec![
            "--socket",
            socket.to_str().unwrap(),
            "--host",
            name,
            "--root",
            root.to_str().unwrap(),
            "--trace",
            trace.to_str().unwrap(),
            "--ack-delay",
            "0.05",
        ];
        if *name != "Alpha" {
            args.push("--no-delay");
        }
        if matches!(*name, "Trace" | "DraftResume") {
            args.push("--manual-review");
        }
        if *name == "Refuse" {
            args.extend(["--reject-model", "gpt-5.4"]);
        }
        peers.push(peer("projects.py", &args).0);
        profiles.push(
            json!({"name":name,"self_host_id":name,"profile":{"kind":"local","socket":socket}}),
        );
    }
    let store = Store::open(root.join("profile")).unwrap();
    let path = root.join("profile/profiles.json");
    fs::write(&path, json!({"core":base,"hosts":profiles}).to_string()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let settings = store.settings().unwrap();
    let mut after = settings.machines.clone();
    after.default_host = Some(settings.hosts[1].key());
    store.save_machines(&settings.machines, &after).unwrap();
    peers
}

fn launch(root: &Path) -> Window {
    let store = Store::open(root.join("profile")).unwrap();
    let ui = Window::stored(
        Desktop::new(store).unwrap(),
        false,
        Some(root.join("profile/script-state")),
    );
    ui.app.frames(24);
    ui
}

fn connect(ui: &mut Window) {
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.online && !d.rig.is_checking(&d.tab().host.name));
    ui.app.frames(20);
}

fn trace(root: &Path, host: &str) -> Vec<Value> {
    fs::read_to_string(root.join(format!("{host}.jsonl")))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn tab(ui: &mut Window, id: u64) {
    ui.app.click(&format!("#jcode-tab-{id}"));
    ui.settle(|d| d.tab().id == id);
    ui.app.frames(24);
}

fn project(ui: &mut Window, root: &Path, letter: &str) {
    let path = root.join(letter).display().to_string();
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(36);
    ui.app
        .fill(r#"role:textbox "Absolute path on this host""#, &path);
    ui.settle(|d| d.tab().draft.cwd == path);
    ui.app.click(r#"role:button "Close""#);
    ui.app.frames(44);
    let input = format!("First from {letter}");
    ui.app.fill("#draft", &input);
    ui.settle(|d| d.tab().draft.text == input);
}

fn pick_model(ui: &mut Window, model: &str) {
    ui.app.click("#composer-model");
    ui.settle(|d| d.tab().harness.view.models.iter().any(|m| m == model));
    ui.app.frames(36);
    ui.capture("model-catalog");
    assert!(
        !ui.app.tree().contains("option \"blocked"),
        "{}",
        ui.app.tree()
    );
    let name = match model {
        "gpt-5.4" => "GPT-5.4",
        "gpt-5.3-codex" => "GPT-5.3 Codex",
        _ => panic!("Missing project fixture label for {model}"),
    };
    let choice = format!(r#"role:option "{name} {model} · Fixture""#);
    assert!(ui.app.find(&choice).is_some(), "{}", ui.app.tree());
    ui.app.click(&choice);
}

fn route(ui: &mut Window, model: &str, effort: &str, speed: &str) {
    pick_model(ui, model);
    ui.settle(|d| d.tab().draft.route.model.as_deref() == Some(model));
    ui.app.frames(32);
    let label = effort[0..1].to_ascii_uppercase() + &effort[1..];
    ui.app.click(&format!(r#"role:radio "Effort · {label}""#));
    ui.settle(|d| d.tab().draft.route.effort.as_deref() == Some(effort));
    ui.app.frames(25);
    assert!(!ui.app.shown("#model-picker-standard"));
    if speed == "standard" {
        // The second click must send an explicit standard tier and survive a restart.
        ui.app.click("#model-picker-fast");
        ui.settle(|d| json!(d.tab().draft.route.speed) == "fast");
        ui.app.frames(16);
        ui.app.click("#model-picker-fast");
    } else {
        ui.app.click(&format!("#model-picker-{speed}"));
    }
    ui.settle(|d| json!(d.tab().draft.route.speed) == speed);
    ui.app.frames(16);
    let name = ui.desk.borrow().tab().host.name.clone();
    ui.capture(&format!("settings-{name}-{model}"));
    ui.app.keys("Escape");
    ui.app.frames(30);
    assert!(ui.app.find("#session-action").is_none());
}

fn composer_inset(ui: &mut Window) -> f32 {
    let model = ui.app.bounds("#composer-model");
    846. - model.y - model.height
}

#[test]
fn connections_keeps_the_left_split_focused_when_home_becomes_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
    let left = d.tab().pane.clone();
    let right = uuid::Uuid::new_v4().to_string();
    d.tabs[0].target = Some("left".into());
    d.push_tab(
        d.tab().host.clone(),
        Some("right".into()),
        false,
        false,
        right.clone(),
    )
    .unwrap();
    d.shared.incoming = json!({"version":"1","trees":[{"kind":"row",
        "children":[{"kind":"leaf","id":left},{"kind":"leaf","id":right}],
        "shares":[0.5,0.5]}]});
    let mut ui = Window::new(d);
    ui.settle(|d| d.visible.len() == 2);
    ui.app.frames(32);
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(44);
    // Simulate the attach that changes the route while Connections is open.
    {
        let mut d = ui.desk.borrow_mut();
        let view = &mut d.tabs[0].harness.view;
        view.session_id = Some("left".into());
        view.online = true;
        d.dirty = true;
    }
    ui.settle(|_| true);
    ui.app.frames(44);
    ui.capture("split-connections-after-attach");
    assert!(ui.app.find("#jcode-inspector").is_none());
    let width = ui.app.bounds("#session-action").width;
    assert!(
        width > 240.,
        "Connections lost its width on attach: {width}"
    );
    ui.app.click(r##"#session-action >> role:button "Close""##);
    ui.app.frames(42);
    ui.settle(|_| true);
    assert_eq!(ui.desk.borrow().tab().pane, left);
    assert!(ui.app.find("#session-action").is_none());
    ui.desk.borrow_mut().tabs[0].harness.view.online = false;
}

#[test]
fn ctrl_tab_cycles_the_full_native_strip_and_preserves_each_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    let host = desk.tab().host.clone();
    const N: usize = 52;
    for _ in 1..N {
        desk.push_tab(
            host.clone(),
            None,
            false,
            false,
            uuid::Uuid::new_v4().to_string(),
        )
        .unwrap();
    }
    for (i, tab) in desk.tabs.iter_mut().enumerate() {
        tab.draft.text = format!("Draft {i}");
    }
    let mut ui = Window::new(desk);
    ui.app.frames(20);
    let first = ui.desk.borrow().tab().id;
    let mut visited = std::collections::HashSet::new();
    for _ in 0..N {
        let id = ui.desk.borrow().tab().id;
        assert!(
            visited.insert(id),
            "skipped a tab after {} steps",
            visited.len()
        );
        super::multihost::shortcut(&mut ui, "shell.next_session", "ctrl+tab");
        ui.settle(|d| d.tab().id != id);
    }
    assert_eq!(ui.desk.borrow().tab().id, first);
    super::multihost::shortcut(&mut ui, "shell.previous_session", "ctrl+shift+tab");
    ui.settle(|d| d.tab().id != first);
    let d = ui.desk.borrow();
    assert_eq!(d.tabs.len(), N);
    for (i, tab) in d.tabs.iter().enumerate() {
        assert_eq!(tab.draft.text, format!("Draft {i}"));
        assert!(!tab.harness.view.online);
    }
}

#[test]
fn two_projects_reverse_creation_queue_and_restart() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _peers = prepare(root, &["Alpha", "Beta"]);
    let mut ui = launch(root);
    connect(&mut ui);
    project(&mut ui, root, "A");
    let rect = ui.app.bounds("#draft");
    ui.app.ui.dispatch(zgx::input::InputEvent::FilesDrop {
        x: rect.x + 8.,
        y: rect.y + 8.,
        paths: vec![root.join("A/note.txt")].into(),
    });
    ui.settle(|d| d.tab().draft.files.len() == 1);
    ui.app.frames(20);
    ui.capture("01-draft-a");
    let a = ui.desk.borrow().tab().id;
    ui.app
        .click(r##"#shell-sidebar >> role:button "New chat""##);
    ui.app.frames(24);
    ui.settle(|d| d.tabs.len() == 2 && d.tab().harness.view.online);
    let b = ui.desk.borrow().tab().id;
    assert!(ui.desk.borrow().tab().draft.text.is_empty());
    assert!(!ui.app.text("#draft").contains("First from A"));
    assert!(ui.desk.borrow().tab().draft.files.is_empty());
    ui.app.frames(20);
    ui.capture("02-blank-b");
    project(&mut ui, root, "B");
    route(&mut ui, "gpt-5.3-codex", "medium", "standard");
    tab(&mut ui, a);
    super::attachments::editor_attachment(&mut ui, "First from A", "note.txt");
    {
        let d = ui.desk.borrow();
        assert_eq!(d.tab().draft.cwd, root.join("A").display().to_string());
        assert_eq!(fs::read(&d.tab().draft.files[0]).unwrap(), b"attached to A");
    }
    route(&mut ui, "gpt-5.4", "high", "fast");
    assert!(
        !trace(root, "Alpha")
            .iter()
            .any(|e| e["req"] == "create_session")
    );
    ui.app.click("#send");
    ui.settle(|_| {
        trace(root, "Alpha")
            .iter()
            .any(|e| e["req"] == "create_session")
    });
    tab(&mut ui, b);
    assert_eq!(ui.app.text("#draft"), "First from B");
    ui.app.click("#send");
    ui.settle(|d| {
        d.tabs
            .iter()
            .all(|t| !t.draft.uncertain && t.harness.view.running && t.draft.text.is_empty())
    });
    assert_eq!(ui.desk.borrow().tab().id, b);
    let rows = trace(root, "Alpha");
    assert_eq!(
        rows.iter().filter(|e| e["req"] == "create_session").count(),
        2
    );
    let replies: Vec<_> = rows
        .iter()
        .filter(|e| e["ev"] == "attached" && e["operation"] == "create_session")
        .map(|e| e["project"].as_str().unwrap())
        .collect();
    assert_eq!(replies, ["B", "A"]);
    for (p, model, effort, speed, count) in [
        ("A", "gpt-5.4", "high", "fast", 1),
        ("B", "gpt-5.3-codex", "medium", "standard", 0),
    ] {
        use sha2::{Digest, Sha256};
        let sends: Vec<_> = rows
            .iter()
            .filter(|e| e["req"] == "send_message" && e["project"] == p)
            .collect();
        assert_eq!(sends.len(), 1);
        let send = sends[0];
        assert_eq!(send["model"], model);
        assert_eq!(send["effort"], effort);
        assert_eq!(send["speed"], speed);
        assert_eq!(send["attachments"], count);
        assert_eq!(
            send["content_sha256"],
            format!("{:x}", Sha256::digest(format!("First from {p}")))
        );
    }
    ui.app.frames(32);
    let panes: Vec<_> = ui
        .desk
        .borrow()
        .tabs
        .iter()
        .map(|t| t.pane.clone())
        .collect();
    let left = format!("#split-lane-{}", panes[0]);
    let right = format!("#split-lane-{}", panes[1]);
    let t = ui.app.bounds(&format!("#jcode-tab-{a}"));
    right_click_at(&mut ui.app.ui, middle(t));
    ui.app.frames(26);
    ui.app.click(r#"role:menuitem "Open to the left""#);
    ui.app.frames(50);
    ui.settle(|d| d.visible == panes);
    ui.app.frames(26);
    ui.capture("03-split");
    let started_inset = composer_inset(&mut ui);
    let original = ui.app.bounds(&left);
    let divider = ui.app.bounds("#split-divider-row:/1");
    let (x, y) = middle(divider);
    drag_between(&mut ui.app.ui, (x, y), (x - 68., y));
    ui.app.frames(40);
    let width = ui.app.bounds(&left).width;
    assert!(
        (original.width - width - 68.).abs() < 3.,
        "resize {} -> {width}",
        original.width
    );
    assert!(ui.app.bounds(&right).x > ui.app.bounds(&left).x);
    assert_eq!(ui.desk.borrow().tab().id, b);
    ui.app.fill("#draft", "Queued in B");
    ui.app.keys("Enter");
    ui.settle(|d| d.tab().harness.view.queue.len() == 1 && d.tab().draft.text.is_empty());
    ui.app.fill("#draft", "Keep this");
    ui.settle(|d| d.tab().draft.text == "Keep this" && d.tabs[0].harness.view.decisions.len() == 1);
    ui.app.frames(24);
    assert_eq!(ui.desk.borrow().tab().id, b);
    assert!(
        ui.app.tree().contains("Updated src.rs"),
        "{}",
        ui.app.tree()
    );
    ui.app
        .ui
        .dispatch(zgx::input::InputEvent::Text(" draft in B".into()));
    ui.app.frames(6);
    ui.settle(|d| d.tab().draft.text == "Keep this draft in B");
    ui.app.scroll(&format!("{right} >> #transcript"), -620.);
    ui.app.frames(25);
    let anchor = ui.app.host.shared("chat.transcript.anchor", Lua::Nil);
    let reading = anchor.get().to_json();
    assert_ne!(reading, "null", "a non-terminal message must be anchored");
    let landmark = format!(r#"{right} >> #transcript >> "Check 5""#);
    let reading_y = ui.app.bounds(&landmark).y;
    ui.capture("04-background-ask");
    ui.app.click(&left);
    ui.settle(|d| d.tab().id == a);
    ui.app.frames(42);
    ui.capture("05-ask");
    assert!(
        ui.app
            .texts()
            .iter()
            .any(|line| line.contains("Keep the edit in project A?"))
    );
    if ui.app.find("#session-action").is_some() {
        ui.app.click(r##"#session-action >> role:button "Close""##);
        ui.app.frames(46);
    }
    ui.settle(|d| d.visible == panes);
    ui.app.frames(30);
    let result = "#tool-result-tool:exec-a";
    assert!(ui.app.find(result).is_some(), "{}", ui.app.tree());
    ui.app.click(result);
    ui.app.frames(28);
    assert!(
        ui.app
            .texts()
            .iter()
            .any(|line| line.contains("Exit status 7")),
        "{}",
        ui.app.tree()
    );
    ui.capture("06-error");
    ui.app.click(r#"role:button "Turn diff""#);
    ui.app.frames(30);
    assert!(
        ui.app.texts().iter().any(|line| line.contains("after-a")),
        "{}",
        ui.app.tree()
    );
    ui.capture("07-diff");
    ui.app.click(r#"role:button "Back to result""#);
    ui.app.frames(34);
    assert!(
        ui.app
            .texts()
            .iter()
            .any(|line| line.contains("Test failed in project A"))
    );
    ui.app.click(&right);
    ui.settle(|d| d.tab().id == b);
    ui.app.frames(40);
    assert_eq!(ui.app.text("#draft"), "Keep this draft in B");
    assert_eq!(ui.desk.borrow().tab().harness.view.queue.len(), 1);
    ui.capture("08-return");
    let returned_y = ui.app.bounds(&landmark).y;
    let restored = anchor.get().to_json();
    assert!(
        (reading_y - returned_y).abs() <= 2.,
        "B reading y {reading_y} -> {returned_y}, anchor {reading} -> {restored}"
    );
    let viewport = ui.app.ui.runtime.signal((1320., 846.));
    ui.app.host.window_size(viewport.clone());
    viewport.set((760., 846.));
    ui.app.ui.scene.borrow_mut().resize(760., 846.);
    ui.app.frames(54);
    ui.settle(|d| d.visible.is_empty());
    assert!(ui.app.find(&left).is_none());
    assert_eq!(ui.app.text("#draft"), "Keep this draft in B");
    crate::ui_tests::capture(&mut ui.app, "09-narrow", 760, 846);
    viewport.set((1320., 846.));
    ui.app.ui.scene.borrow_mut().resize(1320., 846.);
    ui.app.frames(54);
    ui.settle(|d| d.visible == panes);
    assert!((ui.app.bounds(&left).width - width).abs() <= 2.);
    ui.capture("10-restored-width");
    let restored_width_y = ui.app.bounds(&landmark).y;
    assert!(
        (reading_y - restored_width_y).abs() <= 2.,
        "After resize y {reading_y} -> {restored_width_y}. Position on return {restored}, now {}",
        anchor.get().to_json()
    );
    ui.app.host.save();
    drop(ui);
    let mut ui = launch(root);
    {
        let d = ui.desk.borrow();
        assert_eq!(
            d.tabs.iter().map(|t| t.pane.clone()).collect::<Vec<_>>(),
            panes
        );
        assert_eq!(d.tab().pane, panes[1]);
        assert!(
            d.tabs
                .iter()
                .all(|t| !t.harness.view.online && t.harness.view.rows.is_empty())
        );
    }
    ui.capture("11-offline");
    connect(&mut ui);
    ui.settle(|d| {
        d.tabs.iter().all(|t| !t.harness.view.rows.is_empty())
            && d.tab().harness.view.queue.len() == 1
            && d.tabs[0].harness.view.decisions.len() == 1
            && d.visible == panes
    });
    ui.app.frames(46);
    assert!((ui.app.bounds(&left).width - width).abs() <= 2.);
    {
        let d = ui.desk.borrow();
        for (tab, project, model, effort, speed) in [
            (&d.tabs[0], "A", "gpt-5.4", "high", "fast"),
            (&d.tabs[1], "B", "gpt-5.3-codex", "medium", "standard"),
        ] {
            let v = &tab.harness.view;
            assert_eq!(
                v.rows.first().unwrap().text,
                format!("First from {project}")
            );
            assert_eq!(v.model.as_deref(), Some(model));
            assert_eq!(v.effort.as_deref(), Some(effort));
            assert_eq!(json!(v.speed), speed);
        }
        assert!(
            d.tabs[1]
                .harness
                .view
                .rows
                .last()
                .unwrap()
                .text
                .contains("Check 12")
        );
    }
    ui.capture("12-reattached");
    let docked_inset = composer_inset(&mut ui);
    assert!(
        started_inset > 0. && (started_inset - docked_inset).abs() <= 2.,
        "Model row bottom inset changed after restoring chat {started_inset} -> {docked_inset}"
    );
    let after = ui
        .app
        .host
        .shared("chat.transcript.anchor", Lua::Nil)
        .get()
        .to_json();
    assert!(
        ui.app.find(&landmark).is_some(),
        "Lost reading position after reconnect {reading} -> {after}"
    );
    let resumed_y = ui.app.bounds(&landmark).y;
    assert!(
        (reading_y - resumed_y).abs() < 3.,
        "After restart y {reading_y} -> {resumed_y} ({reading} -> {after})"
    );
    reconnect(&mut ui, root, &panes);
    same_identity_on_other_machine(&mut ui, root, &panes);
    assert_eq!(ui.app.text("#draft"), "Keep this draft in B");
    assert_eq!(
        trace(root, "Alpha")
            .iter()
            .filter(|e| e["req"] == "send_message")
            .count(),
        2
    );
    if let Some(out) = std::env::var_os("ASTRA_TEST_RENDER") {
        let dest = PathBuf::from(out);
        fs::copy(root.join("Alpha.jsonl"), dest.join("projects.jsonl")).unwrap();
        fs::copy(root.join("Beta.jsonl"), dest.join("other-machine.jsonl")).unwrap();
    }
}

#[test]
fn refused_first_model_keeps_text_and_does_not_submit() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _peers = prepare(root, &["Refuse"]);
    let mut ui = launch(root);
    connect(&mut ui);
    project(&mut ui, root, "A");
    route(&mut ui, "gpt-5.4", "high", "fast");
    ui.app.click("#send");
    ui.settle(|d| d.tab().harness.view.route_blocked && !d.tab().draft.uncertain);
    ui.app.frames(42);
    ui.app.click(r#"role:button "Open Alerts""#);
    ui.app.frames(30);
    assert!(ui.app.tree().contains("Model unavailable"));
    ui.capture("refused");
    assert_eq!(ui.app.text("#draft"), "First from A");
    ui.app.click("#draft");
    ui.app.keys("Enter");
    ui.app.frames(30);
    ui.settle(|d| !d.tab().draft.uncertain);
    assert_eq!(ui.app.text("#draft"), "First from A");
    drop(ui);
    let mut ui = launch(root);
    connect(&mut ui);
    ui.settle(|d| d.tab().harness.view.session_id.is_some());
    ui.app.frames(35);
    assert_eq!(ui.app.text("#draft"), "First from A");
    assert!(
        ui.desk.borrow().tab().harness.view.route_blocked,
        "Refused model lost its guard on restart"
    );
    ui.app.click(r#"role:button "Open Alerts""#);
    ui.app.frames(30);
    assert!(ui.app.tree().contains("Select a model again"));
    ui.capture("refused-after-restart");
    ui.app.click("#draft");
    ui.app.keys("Enter");
    ui.app.frames(30);
    ui.settle(|d| !d.tab().draft.uncertain);
    assert_eq!(ui.app.text("#draft"), "First from A");
    pick_model(&mut ui, "gpt-5.3-codex");
    ui.settle(|d| {
        !d.tab().harness.view.route_blocked
            && d.tab().harness.view.model.as_deref() == Some("gpt-5.3-codex")
            && !d.tab().draft.route.blocked
    });
    ui.app.frames(30);
    ui.app.keys("Escape");
    ui.app.frames(34);
    assert_eq!(ui.app.text("#draft"), "First from A");
    ui.capture("refused-after-new-choice");
    let rows = trace(root, "Refuse");
    assert_eq!(
        rows.iter().filter(|e| e["req"] == "create_session").count(),
        1
    );
    assert!(
        rows.iter()
            .any(|e| e["ev"] == "error" && e["operation"] == "set_model")
    );
    assert!(
        !rows
            .iter()
            .any(|e| e["req"] == "send_message" || e["req"] == "queue_prompt")
    );
    if let Some(out) = std::env::var_os("ASTRA_TEST_RENDER") {
        fs::copy(
            root.join("Refuse.jsonl"),
            PathBuf::from(out).join("refusal.jsonl"),
        )
        .unwrap();
    }
}

fn reconnect(ui: &mut Window, root: &Path, panes: &[String]) {
    let old = ui.desk.borrow().tab().token();
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(40);
    ui.app
        .click(r##"#session-action >> role:button "Reconnect""##);
    ui.settle(|d| {
        d.tab().token() != old
            && d.tabs.iter().all(|t| !t.harness.view.rows.is_empty())
            && d.tabs[0].harness.view.decisions.len() == 1
            && d.tab().harness.view.queue.len() == 1
    });
    ui.app.frames(40);
    ui.app.click(r##"#session-action >> role:button "Close""##);
    ui.app.frames(40);
    ui.settle(|d| d.visible == panes);
    assert_eq!(ui.app.text("#draft"), "Keep this draft in B");
    let log = trace(root, "Alpha");
    for (op, count) in [
        ("hello", 6),
        ("create_session", 2),
        ("attach_session", 4),
        ("send_message", 2),
        ("queue_prompt", 1),
        ("set_model", 2),
        ("set_reasoning_effort", 2),
        ("set_speed_mode", 2),
        ("answer_question", 0),
    ] {
        assert_eq!(
            log.iter().filter(|line| line["req"] == op).count(),
            count,
            "{op}"
        );
    }
    ui.capture("12-reconnected");
}

fn same_identity_on_other_machine(ui: &mut Window, root: &Path, panes: &[String]) {
    let (source, stamp) = {
        let d = ui.desk.borrow();
        (
            d.tabs[0].token(),
            d.tabs[0].harness.view.decisions[0].stamp.clone(),
        )
    };
    host(ui, "Beta");
    assert!(ui.desk.borrow().tab().draft.text.is_empty());
    assert!(!ui.app.text("#draft").contains("Keep this draft in B"));
    project(ui, root, "A");
    ui.app.fill("#draft", "First from Beta");
    ui.settle(|d| d.tab().draft.text == "First from Beta");
    ui.app.click("#send");
    ui.settle(|d| d.tab().harness.view.running && !d.tab().draft.uncertain);
    ui.app.frames(30);
    ui.app.fill("#draft", "Stay on Beta");
    ui.settle(|d| d.tab().draft.text == "Stay on Beta");
    let original = ui.desk.borrow();
    let a = &original.tabs[0];
    let current = original.tab();
    assert_eq!(current.target, a.target);
    assert_ne!(current.key(), a.key());
    assert_eq!(current.harness.view.working_dir, a.harness.view.working_dir);
    assert!(
        original.state()["j"]["decisions"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!original.decision_visible(a));
    assert!(current.harness.view.queue.is_empty());
    assert_eq!(a.harness.view.decisions.len(), 1);
    assert_eq!(original.tabs[1].harness.view.queue.len(), 1);
    drop(original);
    // Direct guards supplement the visible interactions. Do not forward a
    // callback captured before changing machines or another host's answer.
    {
        let mut d = ui.desk.borrow_mut();
        let token = d.tab().token();
        assert!(
            d.act(json!({"token":source,"op":"send","arg":{"text":"Stay on Beta"}}))
                .is_err()
        );
        assert!(d.act(json!({"token":token,"op":"decision","arg":{"source":source, "stamp":stamp,"kind":"answer"}}))
                    .unwrap_err().contains("original decision connection"));
    }
    ui.capture("13-beta");
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(40);
    ui.app.click(r#"role:button "Disconnect""#);
    ui.settle(|d| !d.tab().harness.view.online);
    ui.app.frames(38);
    assert!(ui.desk.borrow().tab().harness.view.rows.is_empty());
    assert!(!ui.app.tree().contains("First from Beta"));
    assert_eq!(ui.app.text("#draft"), "Stay on Beta");
    ui.capture("14-beta-offline");
    ui.app.click(r##"#session-action >> role:button "Alpha""##);
    ui.settle(|d| d.tab().harness.view.host_id.as_deref() == Some("Alpha"));
    ui.app.frames(42);
    ui.app.click(r##"#session-action >> role:button "Close""##);
    ui.app.frames(42);
    ui.settle(|d| d.visible == panes);
    assert_eq!(ui.app.text("#draft"), "Keep this draft in B");
    assert_eq!(ui.desk.borrow().tabs[0].harness.view.decisions.len(), 1);
    assert_eq!(ui.desk.borrow().tab().harness.view.queue.len(), 1);
    assert!(!ui.app.tree().contains("Stay on Beta"));
    ui.capture("15-alpha-still-connected");
    let log = trace(root, "Beta");
    assert_eq!(log.iter().filter(|e| e["req"] == "send_message").count(), 1);
    assert!(
        !log.iter()
            .any(|e| e["req"] == "queue_prompt" || e["req"] == "answer_question")
    );
}

#[test]
fn connect_retries_a_failed_attach_after_a_successful_handshake() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _peers = prepare(root, &["Missing"]);
    let mut ui = launch(root);
    connect(&mut ui);
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(36);
    ui.app.click("#session-by-id");
    ui.app.frames(25);
    ui.app.fill(r#"role:textbox "Session ID""#, "missing");
    ui.app.click(r#"role:button "Open session""#);
    let rejected = |d: &Desktop| {
        let t = d.tab();
        t.target.as_deref() == Some("missing")
            && t.harness.view.error.is_some()
            && t.harness.view.session_id.is_none()
            && d.state()["j"]["online"] == false
    };
    ui.settle(rejected);
    let first = ui.desk.borrow().tab().token();
    ui.app.frames(30);
    ui.app.click("#connect");
    ui.settle(|d| rejected(d) && d.tab().token() != first);
    let log = trace(root, "Missing");
    assert_eq!(log.iter().filter(|e| e["req"] == "hello").count(), 3);
    assert_eq!(
        log.iter()
            .filter(|e| e["ev"] == "error" && e["operation"] == "attach_session")
            .count(),
        2
    );
    assert!(!log.iter().any(|e| matches!(
        e["req"].as_str(),
        Some("create_session" | "send_message" | "queue_prompt")
    )));
}

fn host(ui: &mut Window, name: &str) {
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(40);
    ui.app
        .click(&format!(r##"#session-action >> role:button "{name}""##));
    ui.settle(|d| d.tab().harness.view.host_id.as_deref() == Some(name));
    ui.app.frames(42);
    ui.app.click(r##"#session-action >> role:button "Close""##);
    ui.app.frames(42);
}

#[test]
fn machine_switch_returns_to_focused_draft_with_its_unsent_options() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _peers = prepare(root, &["Office", "Home"]);
    let mut ui = launch(root);
    connect(&mut ui);
    project(&mut ui, root, "A");
    route(&mut ui, "gpt-5.4", "high", "fast");
    let a = ui.desk.borrow().tab().id;
    ui.app
        .click(r##"#shell-sidebar >> role:button "New chat""##);
    ui.settle(|d| d.tabs.len() == 2 && d.tab().harness.view.online);
    ui.app.frames(24);
    project(&mut ui, root, "B");
    tab(&mut ui, a);
    host(&mut ui, "Home");
    assert!(ui.desk.borrow().tab().draft.route.model.is_none());
    assert!(ui.desk.borrow().tab().draft.text.is_empty());
    ui.app.fill("#draft", "Only at Home");
    ui.settle(|d| d.tab().draft.text == "Only at Home");
    host(&mut ui, "Office");
    assert_eq!(ui.app.text("#draft"), "First from A");
    assert_eq!(ui.desk.borrow().tab().id, a);
    assert_eq!(ui.desk.borrow().tabs[1].draft.text, "First from B");
    host(&mut ui, "Home");
    assert_eq!(ui.app.text("#draft"), "Only at Home");
    drop(ui);
    let mut ui = launch(root);
    assert_eq!(ui.app.text("#draft"), "Only at Home");
    connect(&mut ui);
    host(&mut ui, "Office");
    assert_eq!(ui.app.text("#draft"), "First from A");
    let d = ui.desk.borrow();
    assert_eq!(
        d.tab().harness.view.pending_model.as_deref(),
        Some("gpt-5.4")
    );
    assert_eq!(d.tab().harness.view.effort.as_deref(), Some("high"));
    assert_eq!(json!(d.tab().harness.view.speed), "fast");
    assert!(d.tabs.iter().all(|t| t.target.is_none()));
    assert_eq!(d.tabs[1].draft.route.model.as_deref(), Some("gpt-5.4"));
    assert_eq!(d.tabs[1].draft.route.effort.as_deref(), Some("high"));
    for host in ["Office", "Home"] {
        assert!(
            !trace(root, host)
                .iter()
                .any(|e| e["req"] == "create_session")
        );
    }
}

#[test]
fn copy_draft_here_preserves_both_projects_and_copies_text_to_a_fresh_tab() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _peers = prepare(root, &["Office", "Home"]);
    let mut ui = launch(root);
    connect(&mut ui);
    project(&mut ui, root, "A");
    route(&mut ui, "gpt-5.4", "high", "fast");
    host(&mut ui, "Home");
    project(&mut ui, root, "B");
    let b = ui.desk.borrow().tab().id;
    host(&mut ui, "Office");
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(40);
    ui.app.click("#copy-draft-3");
    ui.app.frames(36);
    {
        let d = ui.desk.borrow();
        assert_eq!(d.tab().host.name, "Home");
        assert_eq!(d.tabs.len(), 3);
        assert_ne!(d.tab().id, b);
    }
    ui.settle(|d| d.tab().harness.view.online);
    ui.app.click(r##"#session-action >> role:button "Close""##);
    ui.app.frames(44);
    assert_eq!(ui.app.text("#draft"), "First from A");
    {
        let d = ui.desk.borrow();
        assert!(d.tab().draft.cwd.is_empty());
        assert!(d.tab().draft.context_folders.is_empty());
        assert!(d.tab().draft.route.model.is_none() && d.tab().draft.route.effort.is_none());
        assert!(d.tab().draft.files.is_empty() && d.tab().draft.skill.is_none());
        assert_eq!(d.tabs[0].draft.text, "First from A");
        assert_eq!(d.tabs[0].draft.route.model.as_deref(), Some("gpt-5.4"));
    }
    ui.capture("copy-draft-new-tab");
    tab(&mut ui, b);
    assert_eq!(ui.app.text("#draft"), "First from B");
    assert_eq!(
        ui.desk.borrow().tab().draft.cwd,
        root.join("B").display().to_string()
    );
    for name in ["Home", "Office"] {
        assert!(
            !trace(root, name)
                .iter()
                .any(|r| r["req"] == "create_session")
        );
    }
}

#[test]
fn restored_idle_tab_uses_its_own_verified_machine_catalog_without_connecting() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _peers = prepare(root, &["DraftResume"]);
    fs::write(root.join("release-review"), b"").unwrap();
    let mut ui = launch(root);
    connect(&mut ui);
    project(&mut ui, root, "B");
    ui.app.click("#send");
    ui.settle(|d| d.tab().target.as_deref() == Some("session-b") && d.tab().draft.text.is_empty());
    ui.app
        .click(r##"#shell-sidebar >> role:button "New chat""##);
    ui.settle(|d| d.tabs.len() == 2 && d.tab().harness.view.online);
    ui.app.frames(24);
    project(&mut ui, root, "A");
    ui.app.click("#send");
    ui.settle(|d| d.tab().harness.view.decisions.len() == 1);
    ui.app.host.save();
    drop(ui);

    let mut ui = launch(root);
    let title = |d: &Desktop| d.state()["tabs"][0]["title"].clone();
    assert_eq!(title(&ui.desk.borrow()), "Offline");
    connect(&mut ui);
    ui.settle(|d| {
        d.tab().harness.view.decisions.len() == 1 && d.tab().harness.view.catalog.len() == 2
    });
    ui.app.frames(24);
    {
        let mut d = ui.desk.borrow_mut();
        assert_eq!(title(&d), "Project B");
        assert!(!d.tabs[0].harness.view.online && !d.tabs[0].pending);
        assert_eq!(d.tab().target.as_deref(), Some("session-a"));
        // A worker can have a tab but must never enter the shared layout.
        // Resolve only the same label already visible on the personal sidebar.
        let b = d.tabs[1]
            .harness
            .view
            .catalog
            .iter()
            .position(|r| r.id == "session-b")
            .unwrap();
        d.tabs[1].harness.view.catalog[b].parent_id = Some("session-a".into());
        let state = d.state();
        assert_eq!(state["tabs"][0]["title"], "Project B");
        assert_eq!(state["tabs"][0]["catalog_session"], "session-b");
        assert!(state["tabs"][0]["session"].is_null());
        assert!(!d.tabs[0].harness.view.online && !d.tabs[0].pending);
        d.tabs[1].harness.view.catalog[b].archived = true;
        assert_eq!(title(&d), "Offline");
        d.tabs[1].harness.view.catalog[b].archived = false;
        d.tabs[1].harness.view.catalog[b].parent_id = None;
        d.tabs[0].host.self_host_id = Some("other".into());
        assert_eq!(title(&d), "Offline");
        d.tabs[0].host.self_host_id = Some("DraftResume".into());
        d.tabs[0].managed = true;
        assert_eq!(title(&d), "Offline");
        d.focus(0);
        assert_eq!(
            d.state()["j"]["sidebar_catalog"].as_array().unwrap().len(),
            2
        );
        assert!(d.tab().harness.view.catalog.is_empty());
        d.tabs[0].host.self_host_id = Some("other".into());
        assert!(d.state()["j"]["sidebar_catalog"].is_null());
        d.tabs[0].host.self_host_id = Some("DraftResume".into());
        d.tabs[1].harness.view.read_only = true;
        assert!(d.state()["j"]["sidebar_catalog"].is_null());
        d.focus(1);
        d.tabs[0].managed = false;
        d.tabs[1].harness.view.read_only = true;
        assert_eq!(title(&d), "Offline");
        d.tabs[1].harness.view.read_only = false;
    }
    assert!(
        !trace(root, "DraftResume")
            .iter()
            .any(|e| { e["operation"] == "attach_session" && e["project"] == "B" })
    );
    ui.capture("cold-tab-restored");
    ui.app.click(r#"role:tab "Project B""#);
    ui.settle(|d| d.tab().harness.view.session_id.as_deref() == Some("session-b"));
}

#[test]
fn sleeping_seat_keeps_verified_role_title_across_machines() {
    let temp = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(temp.path().join("profile")).unwrap()).unwrap();
    let machine = |name: &str| Host {
        profile: Profile::Local {
            socket: temp.path().join(name),
        },
        name: name.to_owned(),
        self_host_id: Some(name.to_owned()),
    };
    d.tabs[0].host = machine("Home");
    d.select(machine("Home"), Some("seat".into()), true, false)
        .unwrap();
    d.select(machine("Office"), Some("remote".into()), false, false)
        .unwrap();
    for index in [0, 2] {
        let tab = &mut d.tabs[index];
        let v = &mut tab.harness.view;
        v.online = true;
        v.host_id = tab.host.self_host_id.clone();
        v.session_id = tab.target.clone();
        let row: jcode_sdk::SessionInfo = serde_json::from_value(json!({
            "session_id":"seat", "status":"idle", "saved":true,
            "title":if index==0 {"seat"} else {"Another machine"}
        }))
        .unwrap();
        v.catalog.push(row.into());
    }
    d.rig.bind_test_operator("Home", "seat");
    let label = |d: &Desktop| d.state()["tabs"][1]["title"].clone();
    d.focus(0);
    assert_eq!(label(&d), "Operator · kernel");
    assert!(d.state()["tabs"][1]["session"].is_null());
    d.focus(2);
    assert_eq!(label(&d), "Operator · kernel");
    assert!(d.state()["tabs"][1]["role"].is_null());
    assert!(!d.tabs[1].harness.view.online);
    d.tabs[0].harness.view.host_id = Some("Office".into());
    assert_eq!(label(&d), "Offline");
}

#[test]
fn decision_draft_survives_native_shutdown_but_not_an_acknowledged_reply() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _peers = prepare(root, &["DraftResume"]);
    fs::write(root.join("release-review"), b"").unwrap();
    let mut ui = launch(root);
    connect(&mut ui);
    project(&mut ui, root, "A");
    ui.app.click("#send");
    ui.settle(|d| d.tab().harness.view.decisions.len() == 1);
    ui.app.frames(18);
    let before = ui.desk.borrow().tab().harness.view.decisions[0]
        .stamp
        .clone();
    ui.app.click("#ask-comment-1-2");
    ui.app.frames(10);
    ui.app
        .fill(&format!("#comment-{before}-1-2"), "Restore this review");
    ui.app.frames(8);
    // Deliberately quit before the idle save interval.
    ui.app.host.save();
    drop(ui);

    let mut ui = launch(root);
    assert!(!ui.app.tree().contains("Restore this review"));
    connect(&mut ui);
    ui.settle(|d| d.tab().harness.view.decisions.len() == 1);
    ui.app.frames(28);
    let after = ui.desk.borrow().tab().harness.view.decisions[0]
        .stamp
        .clone();
    assert_ne!(before, after);
    assert_eq!(
        ui.app.text(&format!("#comment-{after}-1-2")),
        "Restore this review"
    );
    let log = trace(root, "DraftResume");
    assert_eq!(log.iter().filter(|e| e["req"] == "send_message").count(), 1);
    assert!(!log.iter().any(|e| matches!(
        e["req"].as_str(),
        Some("ask_response" | "answer_question" | "queue_prompt" | "ask_draft")
    )));
    ui.capture("ask-restored");
    // Enter must confirm the restored second option, not the first row.
    ui.app.keys("Enter");
    ui.settle(|d| d.tab().harness.view.decisions.is_empty());
    ui.app.frames(20);
    let tree = ui.app.tree();
    assert!(
        tree.lines()
            .any(|line| line.contains(" focused") && line.contains("#draft")),
        "Focus did not return to the composer after the last acknowledgement"
    );
    assert!(
        !fs::read_dir(root.join("profile")).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("ask-"))
    );
    drop(ui);

    let mut ui = launch(root);
    connect(&mut ui);
    ui.settle(|d| !d.tab().harness.view.rows.is_empty());
    ui.app.frames(20);
    assert!(ui.desk.borrow().tab().harness.view.decisions.is_empty());
    assert!(!ui.app.tree().contains("Restore this review"));
    let log = trace(root, "DraftResume");
    assert_eq!(log.iter().filter(|e| e["req"] == "ask_response").count(), 1);
    assert_eq!(log.iter().filter(|e| e["req"] == "send_message").count(), 1);
}

#[test]
fn machine_sidebar_keeps_latest_catalog_across_focus_and_honors_recency() {
    let temp = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(temp.path().join("profile")).unwrap()).unwrap();
    let machine = |name: &str| Host {
        profile: Profile::Local {
            socket: temp.path().join(format!("{name}.sock")),
        },
        name: name.to_owned(),
        self_host_id: Some(name.to_owned()),
    };
    let row = |id: &str, updated: i64| {
        crate::harness::Session::from(
            serde_json::from_value::<jcode_sdk::SessionInfo>(json!({
                "session_id":id, "title":format!("Work on {id}"), "status":"idle",
                "working_dir":format!("/fixture/{id}"), "saved":true,
                "updated_at_ms":1_800_000_000_000i64 + updated
            }))
            .unwrap(),
        )
    };
    desk.tabs[0].host = machine("Museum");
    desk.tabs[0].target = Some("alpha".into());
    desk.select(machine("Museum"), Some("zeta".into()), false, false)
        .unwrap();
    desk.select(machine("Studio"), Some("remote".into()), false, false)
        .unwrap();
    let now = Instant::now();
    for (i, t) in desk.tabs.iter_mut().enumerate() {
        let v = &mut t.harness.view;
        v.online = true;
        v.host_id = t.host.self_host_id.clone();
        v.session_id = t.target.clone();
        v.status = "Idle".into();
        v.working_dir = Some(format!("/fixture/{}", t.target.as_deref().unwrap()));
        v.catalog_at = Some(now + Duration::from_millis(i as u64));
        v.catalog = match i {
            0 => vec![row("alpha", 30), row("zeta", 0)],
            // alpha is on the previous page. Preserve its own timestamp
            // while sorting the new page, down to the millisecond.
            1 => vec![row("delta", 2), row("beta", 2), row("zeta", 31)],
            _ => vec![row("remote", 999)],
        }
        .into();
    }
    desk.focus(0);
    let mut ui = Window::new(desk);
    let focus = |ui: &mut Window, i: usize| {
        let mut desk = ui.desk.borrow_mut();
        desk.focus(i);
        let state = desk.state();
        drop(desk);
        ui.app
            .host
            .shared("astra", Lua::Nil)
            .set(Lua::from_json(&state.to_string()).unwrap());
        ui.app.frames(48);
        assert_eq!(ui.app.error(), None);
    };
    let selector = |id: &str| format!(r#"#shell-sidebar >> role:button "Work on {id}""#);
    let positions = |ui: &mut Window| {
        assert!(!ui.app.shown(&selector("remote")));
        ["zeta", "alpha", "beta", "delta"].map(|id| ui.app.bounds(&selector(id)).y)
    };
    focus(&mut ui, 0);
    ui.capture("machine-sidebar-first");
    let original = positions(&mut ui);
    assert!(
        original.windows(2).all(|pair| pair[0] < pair[1]),
        "{original:?}"
    );
    focus(&mut ui, 1);
    assert_eq!(positions(&mut ui), original);
    ui.capture("machine-sidebar-second");
    focus(&mut ui, 2);
    assert!(ui.app.shown(&selector("remote")));
    assert!(!ui.app.shown(&selector("alpha")));
    focus(&mut ui, 0);
    assert_eq!(positions(&mut ui), original);
    {
        let mut desk = ui.desk.borrow_mut();
        let v = &mut desk.tabs[0].harness.view;
        v.catalog_at = Some(now + Duration::from_millis(10));
        v.catalog = vec![
            row("delta", 100),
            row("alpha", 30),
            row("beta", 2),
            row("zeta", 31),
        ]
        .into();
    }
    focus(&mut ui, 1);
    let reordered = positions(&mut ui);
    assert!(
        reordered[3] < reordered[0] && reordered[0] < reordered[1],
        "{reordered:?}"
    );
}
