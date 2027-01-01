use super::*;

fn draft(root: &std::path::Path, scenario: &str) -> (Peer, Window) {
    let (peer, started) = peer(
        "commands.py",
        &["--root", root.to_str().unwrap(), "--scenario", scenario],
    );
    assert_eq!(started, "Ready");
    let mut d = Desktop::new(Store::open(root.join("profile")).unwrap()).unwrap();
    d.rig = Rig::new("http://127.0.0.1:1").unwrap();
    d.hosts[0].profile = Profile::Local {
        socket: root.join("api.sock"),
    };
    d.tabs[0].host = d.hosts[0].clone();
    let mut ui = Window::make(d, true);
    ui.app.click("#connect");
    ui.settle(|d| {
        assert!(
            d.tab().harness.view.error.is_none(),
            "{:?}",
            d.tab().harness.view.error
        );
        !d.tab().harness.view.catalog.is_empty() && !d.rig.is_checking("fixture-host")
    });
    ui.app.frames(28);
    (peer, ui)
}

fn start(root: &std::path::Path, scenario: &str) -> (Peer, Window) {
    let (peer, mut ui) = draft(root, scenario);
    ui.app
        .click(r##"#shell-sidebar >> role:button "Coordinator""##);
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        v.session_id.as_deref() == Some("root")
            && (if scenario == "modes" {
                v.skill_context.pinned.len() == 3
            } else {
                !v.workers.is_empty()
            })
    });
    ui.app.frames(30);
    (peer, ui)
}

fn trace(dir: &std::path::Path, name: &str) -> String {
    let log = std::fs::read_to_string(dir.join("trace.jsonl")).unwrap();
    for op in [
        "send_message",
        "send_skill_message",
        "create_session",
        "queue_prompt",
        "set_spawn_grant",
    ] {
        assert!(!log.contains(op), "{log}");
    }
    if let Some(root) = std::env::var_os("ASTRA_TEST_RENDER") {
        std::fs::write(PathBuf::from(root).join(format!("{name}.jsonl")), &log).unwrap();
    }
    log
}

#[test]
fn select_a_mode_or_next_skill_before_creation() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = draft(tmp.path(), "modes");
    ui.app.fill("#draft", "Keep this draft");
    ui.app.frames(14);
    ui.app.click("#jcode-composer-menu");
    ui.app.frames(18);
    ui.app.click(r#"role:option "Modes /mode""#);
    ui.settle(|d| d.tab().harness.view.skills.len() == 10);
    ui.app.frames(22);
    ui.capture("mode-menu");
    ui.app.fill(r#"role:textbox "Find a mode""#, "quiet");
    ui.app.frames(8);
    ui.app.keys("Enter");
    ui.settle(|d| d.tab().draft.pins == ["quiet"]);
    ui.app.frames(12);
    assert!(
        ui.app.tree().contains("quiet · Pinned"),
        "{}",
        ui.app.tree()
    );
    ui.app.click(r#"role:option "quiet""#);
    ui.settle(|d| d.tab().draft.pins.is_empty());
    ui.app.frames(14);
    ui.app.keys("alt+Enter");
    ui.settle(|d| d.tab().draft.skill.as_deref() == Some("quiet") && d.tab().draft.pins.is_empty());
    ui.app.frames(24);
    ui.capture("mode-once");
    ui.app.click("#next-skill");
    ui.settle(|d| d.tab().draft.skill.is_none());
    ui.app.frames(16);
    ui.app.click("#jcode-composer-menu");
    ui.app.frames(18);
    ui.app.click(r#"role:option "Skills /skills""#);
    ui.app.frames(18);
    ui.app.fill(r#"role:textbox "Find a skill""#, "verify");
    ui.app.frames(10);
    ui.app.keys("alt+Enter");
    ui.settle(|d| d.tab().draft.pins == ["verify-jcode"]);
    ui.app.keys("Escape");
    ui.app.frames(26);
    assert!(ui.app.find("#jcode-inspector").is_none());
    assert_eq!(ui.app.text("#draft"), "Keep this draft");
    let log = trace(tmp.path(), "draft-modes");
    assert!(
        log.contains("list_draft_skills") && !log.contains("toggle"),
        "{log}"
    );
    ui.app.fill("#draft", "/mode quiet");
    ui.app.frames(12);
    ui.app.keys("Enter");
    ui.settle(|d| d.tab().draft.pins == ["verify-jcode", "quiet"]);
    ui.app.fill("#draft", "/write-gu");
    ui.app.frames(12);
    ui.app.keys("Enter");
    ui.settle(|d| d.tab().draft.skill.as_deref() == Some("write-guide"));
    ui.app
        .fill("#draft", "Keep this text and one-shot skill here");
    ui.app.frames(12);
    ui.app
        .click(r##"#shell-sidebar >> role:button "New chat""##);
    ui.settle(|d| d.tabs.len() == 2 && d.tab().harness.view.online);
    ui.app.frames(24);
    let d = ui.desk.borrow();
    assert!(d.tab().draft.text.is_empty());
    assert_eq!(d.tab().draft.pins, ["verify-jcode", "quiet"]);
    assert!(d.tab().draft.skill.is_none());
    assert!(ui.app.tree().contains("verify-jcode, quiet · Pinned"));
    drop(d);
    ui.capture("draft-pins");
    ui.app.fill("#draft", "/mode quiet");
    ui.app.frames(18);
    ui.app.keys("Enter");
    ui.settle(|d| d.tab().draft.pins == ["verify-jcode"]);
    ui.app
        .click(r##"#shell-sidebar >> role:button "New chat""##);
    ui.settle(|d| d.tabs.len() == 3 && d.tab().harness.view.online);
    assert_eq!(ui.desk.borrow().tab().draft.pins, ["verify-jcode"]);
    assert!(!trace(tmp.path(), "next-pins").contains("toggle"));
}

#[test]
fn mode_filter_toggle_and_escape() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), "modes");
    ui.app.fill("#draft", "Verification draft");
    ui.app.frames(12);
    ui.capture("modes-before");
    ui.app.fill("#draft", "/mode");
    ui.settle(|d| d.tab().harness.view.skills.len() == 10);
    ui.app.frames(25);
    ui.capture("modes-open");
    for name in [
        "selfdev",
        "swarm",
        "poteto-mode",
        "plan",
        "debug",
        "multitask",
        "ask",
        "quiet",
        "verify-jcode",
        "write-guide",
    ] {
        assert!(
            ui.app.find(&format!("#mode-{name}")).is_some(),
            "Missing {name} {}",
            ui.app.tree()
        );
    }
    for group in ["Active", "Modes", "Skills"] {
        assert!(ui.app.tree().contains(group));
    }
    ui.app.fill("#draft", "/mode quiet");
    ui.app.frames(18);
    assert!(ui.app.find("#mode-quiet").is_some() && ui.app.find("#mode-plan").is_none());
    ui.capture("modes-filtered");
    ui.app.click("#mode-quiet");
    ui.settle(|d| d.tab().harness.view.skill_context.pinned.len() == 4);
    ui.app.frames(14);
    ui.capture("modes-confirmed");
    assert_eq!(ui.desk.borrow().tab().draft.text, "/mode quiet");
    assert!(
        ui.app
            .tree()
            .contains(r#"#draft textbox "Message" ="/mode quiet""#)
    );
    ui.app.keys("Tab");
    ui.settle(|d| d.tab().harness.view.skill_context.pinned.len() == 3);
    ui.app.frames(8);
    ui.app.keys("Enter");
    ui.settle(|d| d.tab().draft.text.is_empty());
    ui.app.frames(15);
    assert!(ui.app.find("#mode-quiet").is_none());
    ui.app.fill("#draft", "/mode plan");
    ui.app.frames(12);
    ui.app.keys("Escape");
    ui.app.frames(15);
    assert!(ui.app.find("#mode-plan").is_none());
    ui.app.fill("#draft", "Verification draft");
    ui.app.frames(16);
    ui.app.click("#mode-icon-1");
    ui.app.frames(18);
    assert!(!ui.app.shown(r#"role:option "Modes /mode""#));
    ui.capture("mode-menu-confirmed");
    ui.app.fill(r#"role:textbox "Find a mode""#, "quiet");
    ui.app.frames(8);
    assert!(ui.app.find(r#"role:option "quiet""#).is_some());
    assert!(ui.app.find(r#"role:option "verify-jcode""#).is_none());
    ui.app.keys("Escape");
    ui.app.frames(28);
    assert!(
        ui.app
            .tree()
            .contains(r#"#draft textbox "Message" ="Verification draft""#)
    );
    ui.capture("modes-closed");
    let log = trace(tmp.path(), "modes");
    assert_eq!(log.matches("toggle").count(), 2, "{log}");
}

fn swarm(scenario: &str, status: bool) {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), scenario);
    ui.app.fill("#draft", "Preserve the coordinator draft");
    ui.app.frames(14);
    let before = ui.desk.borrow().tabs.len();
    let visible = ui.desk.borrow().state()["tabs"].as_array().unwrap().len();
    let count = if scenario == "nested" { 3 } else { 1 };
    let badge = format!(r#"#jcode-active >> ~"{count}""#);
    assert!(ui.app.find(&badge).is_some());
    let name = format!(
        "swarm-{scenario}-{}",
        if status { "status" } else { "sidebar" }
    );
    let selector = if status {
        assert!(ui.app.find("#swarm-status").is_some(), "{}", ui.app.tree());
        ui.app.click("#swarm-status");
        ui.app.frames(25);
        if scenario == "flat" {
            ui.app.click("#finished-workers");
            ui.app.frames(14);
            assert!(ui.app.tree().contains("Test runner"));
            ui.capture("swarm-flat-finished");
            ui.app.click("#finished-workers");
            ui.app.frames(12);
        } else {
            ui.app.click("#agent-permissions");
            ui.app.frames(12);
            let text = ui.app.texts().join("\n");
            for phrase in [
                "/poteto-mode, /swarm · task · 4 agents · depth 2 · 120s",
                "/swarm · task · 2 agents · depth 1",
                "scout · No spawn · 60s",
            ] {
                assert!(text.contains(phrase), "{text}");
            }
            ui.capture("swarm-nested-grants");
            ui.app.click("#agent-permissions");
            ui.app.frames(12);
        }
        "#status-worker-fox".to_string()
    } else {
        let label = if scenario == "flat" {
            "btw-enter"
        } else {
            "Validate the API"
        };
        format!(r##"#shell-sidebar >> role:button "{label}""##)
    };
    ui.capture(&name);
    if scenario == "nested" {
        let mut prev = -1.;
        if !status {
            let mut title = |name: &str| {
                ui.app.bounds(&format!(
                    r##"#shell-sidebar >> role:button "{name}" >> .session-title"##
                ))
            };
            let root = title("Coordinator");
            let first = title("Review release notes");
            let next = title("Coordinate migration");
            assert!(root.x < first.x && root.y < first.y);
            assert_eq!(first.x, next.x, "Sibling chats must share a branch");
            assert!(ui.app.host.run_command("theme"));
            ui.app.frames(34);
            ui.capture("swarm-nested-light");
            assert!(ui.app.host.run_command("theme"));
            ui.app.frames(34);
        }
        let d = ui.desk.borrow();
        let v = &d.tab().harness.view;
        assert!(!v.catalog.iter().any(|r| r.id == "owl"));
        assert!(v.workers.iter().any(|w| w.session_id == "owl"));
        for (id, label) in [
            ("heron", "Coordinate migration"),
            ("owl", "Coordinate API review"),
            ("fox", "Validate the API"),
        ] {
            let sel = if status {
                format!("#status-worker-{id}")
            } else {
                format!(r##"#shell-sidebar >> role:button "{label}""##)
            };
            let title = if status {
                sel.clone()
            } else {
                format!("{sel} >> .session-title")
            };
            let left = ui.app.bounds(&title).x;
            assert!(left > prev, "Rows must be nested. {sel} {left} <= {prev}");
            prev = left;
        }
    }
    ui.app.click(&selector);
    ui.settle(|d| {
        assert!(
            d.notice.is_empty() && d.tab().harness.view.error.is_none(),
            "{} {:?}",
            d.notice,
            d.tab().harness.view.error
        );
        d.tab().harness.view.session_id.as_deref() == Some("fox")
    });
    ui.app.frames(20);
    {
        let d = ui.desk.borrow();
        assert_eq!(d.tabs.len(), before + 1);
        let state = d.state();
        assert_eq!(state["root"], "root");
        let tabs = state["tabs"].as_array().unwrap();
        assert_eq!(tabs.len(), visible);
        assert!(tabs.iter().any(|t| t["session"] == "fox"));
        assert!(!tabs.iter().any(|t| t["session"] == "root"));
        assert_eq!(
            d.tabs
                .iter()
                .filter(|t| t.target.as_deref() == Some("fox"))
                .count(),
            1
        );
        let cwd = PathBuf::from(d.tab().harness.view.working_dir.as_ref().unwrap());
        assert_eq!(cwd, tmp.path().join("worker"));
        if scenario == "flat" {
            assert!(cwd.join(".git").is_file());
        }
        assert!(d.tabs.iter().any(|t| t.target.as_deref() == Some("root")
            && t.draft.text == "Preserve the coordinator draft"));
    }
    assert!(ui.app.find("#status-worker-fox").is_none());
    assert!(
        ui.app.find(&badge).is_some(),
        "A live worker disappeared after focus"
    );
    ui.capture(&format!("{name}-focused"));
    let parent = if scenario == "flat" {
        "Coordinator"
    } else {
        "Coordinate API review"
    };
    assert!(
        ui.app
            .find(&format!(r#"#side-back >> ~"{parent}""#))
            .is_some(),
        "{}",
        ui.app.tree()
    );
    if scenario == "nested" {
        let row = |name: &str| {
            ui.app.bounds(&format!(
                r##"#shell-sidebar >> role:button "{name}" >> .session-title"##
            ))
        };
        let names = [
            "Coordinator",
            "Coordinate migration",
            "Coordinate API review",
            "Validate the API",
        ];
        for [parent, child] in names.map(row).array_windows() {
            assert!(
                parent.x < child.x && parent.y < child.y,
                "{parent:?} {child:?}"
            );
        }
        assert!(ui.app.find(r#"#side-root >> ~"Coordinator""#).is_some());
        ui.app.click("#side-root");
    } else {
        assert!(ui.app.find("#side-root").is_none());
        ui.app.click("#side-back");
    }
    ui.settle(|d| d.tab().harness.view.session_id.as_deref() == Some("root"));
    ui.app.frames(20);
    assert_eq!(
        ui.desk.borrow().tab().draft.text,
        "Preserve the coordinator draft"
    );
    assert_eq!(
        ui.desk.borrow().state()["tabs"].as_array().unwrap().len(),
        visible
    );
    assert!(ui.app.find("#side-back").is_none());
    assert!(ui.app.find("#side-root").is_none());
    assert!(ui.app.find("#linked-work-openrig").is_none());
    assert!(ui.app.find(&badge).is_some());
    if scenario == "nested" {
        ui.capture(&format!("{name}-returned"));
    }
    assert_eq!(
        trace(tmp.path(), &name).matches("attach_session").count(),
        2
    );
}

#[test]
fn swarm_flat_sidebar() {
    swarm("flat", false)
}
#[test]
fn swarm_flat_status() {
    swarm("flat", true)
}
#[test]
fn swarm_nested_sidebar() {
    swarm("nested", false)
}
#[test]
fn swarm_nested_status() {
    swarm("nested", true)
}

#[test]
fn swarm_sidebar_keeps_the_parents_of_active_rows_beyond_the_first_page() {
    let tmp = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    let view = &mut desk.tabs[0].harness.view;
    view.online = true;
    let rows = [
        ("orphan", "Notes", "missing-parent", "idle"),
        ("draft", "Draft", "", "idle"),
        ("tests", "Tests", "", "idle"),
        ("docs", "Docs", "", "idle"),
        ("root", "Coordinator", "", "idle"),
        ("branch", "Backend", "root", "idle"),
        ("child", "Read API", "branch", "running"),
        ("sibling", "Update CLI", "root", "running"),
        ("other", "Older notes", "", "idle"),
    ];
    for (idx, (id, title, parent, status)) in rows.into_iter().enumerate() {
        let row: jcode_sdk::SessionInfo = serde_json::from_value(json!({
            "session_id": id, "title": title, "status": status,
            "parent_session_id": (!parent.is_empty()).then_some(parent),
            "updated_at_ms": 1_798_000_000_000_i64 - idx as i64 * 60_000,
            "working_dir": "/demo/workspace"
        }))
        .unwrap();
        view.catalog.push(row.into());
    }
    let mut ui = Window::new(desk);
    ui.app.frames(36);
    let mut bounds = |name: &str| {
        ui.app.bounds(&format!(
            r##"#shell-sidebar >> role:button "{name}" >> .session-title"##
        ))
    };
    let orphan = bounds("Notes");
    let root = bounds("Coordinator");
    let parent = bounds("Backend");
    let child = bounds("Read API");
    let sibling = bounds("Update CLI");
    assert_eq!(orphan.x, root.x);
    assert!(root.x < parent.x && parent.x < child.x);
    assert!(root.y < parent.y && parent.y < child.y && child.y < sibling.y);
    assert_eq!(sibling.x, parent.x);
    assert!(
        ui.app
            .find(r##"#shell-sidebar >> role:button "missing-parent""##)
            .is_none()
    );
    assert!(
        ui.app
            .find(r##"#shell-sidebar >> role:button "Older notes""##)
            .is_none()
    );
    ui.capture("swarm-paged-sidebar");
}

#[test]
fn swarm_missing_parent_ignores_same_socket_with_a_different_live_host() {
    let tmp = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    let host = desk.hosts[0].clone();
    for (session, identity) in [("middle", "former"), ("child", "current")] {
        desk.select(host.clone(), Some(session.into()), false, false)
            .unwrap();
        let v = &mut desk.tabs.last_mut().unwrap().harness.view;
        v.online = true;
        v.host_id = Some(identity.into());
        v.session_id = Some(session.into());
        if session == "child" {
            let row: jcode_sdk::SessionInfo = serde_json::from_value(json!({
                "session_id": "child", "parent_session_id": "middle", "status": "idle"
            }))
            .unwrap();
            v.catalog.push(row.into());
        } else {
            v.workers=serde_json::from_value(json!([
                {"session_id":"middle","parent_session_id":"root","status":"running","agent_label":"Former owner"}
            ])).unwrap();
        }
    }
    let state = desk.state();
    assert_eq!(state["root"], "middle");
    assert_eq!(state["j"]["catalog"].as_array().unwrap().len(), 1);
    assert_eq!(state["tabs"].as_array().unwrap().len(), 3);
    assert!(!state.to_string().contains("Former owner"));
    assert_eq!(state["tabs"][1]["here"], false);
    assert_eq!(state["tabs"][2]["here"], true);
}
