//! Native clipboard, draft persistence and disposable server acceptance.
use super::*;

fn open_profile(dir: &std::path::Path) -> Desktop {
    let mut desktop = Desktop::new(Store::open(dir.join("drafts")).unwrap()).unwrap();
    desktop.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desktop
}

#[test]
fn an_explicit_destination_change_keeps_text_but_never_copies_modes_or_creates_a_chat() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = open_profile(dir.path());
    d.hosts.push(Host {
        name: "Another host".into(),
        profile: Profile::Local {
            socket: dir.path().join("absent"),
        },
        self_host_id: None,
    });
    let source = &mut d.tabs[0].draft;
    source.text = "Review [#paste 1]".into();
    source.skill = Some("source-mode".into());
    source.pins.push("another-mode".into());
    source.mode = "steer".into();
    source.cwd = "/source".into();
    source.pastes = vec![crate::harness::pastes::Paste {
        anchor: 1,
        text: "original".into(),
    }];
    let token = d.tab().token();
    d.act(json!({"op":"host","token":token,"arg":{"index":2,"copy_text":true}}))
        .unwrap();
    let tab = d.tab();
    assert_eq!(tab.draft.text, "Review [#paste 1]");
    assert_eq!(tab.draft.pastes[0].text, "original");
    assert!(tab.draft.skill.is_none() && tab.draft.pins.is_empty() && tab.draft.cwd.is_empty());
    assert_eq!(tab.draft.mode, "send");
    assert_eq!(d.tabs[0].draft.skill.as_deref(), Some("source-mode"));
    assert!(
        d.tabs
            .iter()
            .all(|t| t.target.is_none() && t.harness.view.session_id.is_none())
    );
}

#[test]
fn two_native_pastes_reopen_in_order_and_expand_at_the_original_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let first = "🐈".repeat(501);
    let second = "sample\n".repeat(10);
    let mut ui = Window::make(open_profile(dir.path()), true);
    ui.app.fill("#draft", "before ");
    let clipboard = ui.app.desktop.clone().unwrap();
    // Command-V is dispatched by the desktop host. TestApp only sends raw
    // key events, so drive the same paste hook with its isolated clipboard.
    let node = ui.app.find("#draft").unwrap();
    let editor = ui.app.ui.editor(node).unwrap();
    clipboard.copy(first.clone());
    ui.app.ui.paste_into(&editor, Some(&clipboard.clipboard()));
    ui.app.frames(5);
    ui.app
        .ui
        .dispatch(zgx::input::InputEvent::Text(" between ".into()));
    ui.app.frames(5);
    clipboard.copy(second.clone());
    ui.app.ui.paste_into(&editor, Some(&clipboard.clipboard()));
    ui.app.frames(5);
    assert_eq!(ui.app.error(), None);
    {
        let desk = ui.desk.borrow();
        let draft = &desk.tab().draft;
        assert_eq!(
            draft.pastes.len(),
            2,
            "{:?} {}",
            draft.text.chars().take(42).collect::<String>(),
            desk.notice
        );
        assert_eq!(draft.text, "before [#paste 1] between [#paste 2]");
        assert_eq!(draft.pastes[1].text, second);
    }
    drop(ui);
    let mut ui = Window::make(open_profile(dir.path()), true);
    assert_eq!(ui.desk.borrow().tab().draft.pastes.len(), 2);
    assert!(ui.app.tree().contains("[#paste 2]"), "{}", ui.app.tree());
    assert!(ui.app.host.run_command("results"));
    ui.app.frames(8);
    assert_eq!(ui.app.error(), None);
    ui.app.click(r#"role:button "Preview paste #2""#);
    ui.app.frames(8);
    ui.app.click(r#"role:button "Expand into text""#);
    ui.app.frames(8);
    let desk = ui.desk.borrow();
    let draft = &desk.tab().draft;
    assert_eq!(draft.text, format!("before [#paste 1] between {second}"));
    assert_eq!(draft.pastes.len(), 1);
    assert_eq!(draft.pastes[0].text, first);
}

#[test]
fn hidden_memory_never_reaches_native_detail_copy_or_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = open_profile(dir.path());
    let tab = &mut d.tabs[0];
    tab.target = Some("test".into());
    let v = &mut tab.harness.view;
    v.online = true;
    v.session_id = Some("test".into());
    let mut r = crate::harness::Row::default();
    r.id = "mem:example".into();
    r.role = "tool".into();
    r.detail = json!({"memory":{"action":"recalled","items":[{"content":"hidden-example"}]}});
    r.text = "hidden-example".into();
    v.rows.push(r);
    let mut ui = Window::make(d, true);
    assert!(ui.app.host.run_command("results"));
    ui.app.frames(10);
    assert!(!ui.app.tree().contains("hidden-example"));
    assert!(ui.app.tree().contains("Content hidden"));
    ui.app.click(r#"role:button "Copy result""#);
    assert_eq!(
        ui.app.desktop.as_ref().unwrap().clipboard(),
        "Content hidden"
    );
    ui.app.click(r#"role:button "Reveal memory in this chat""#);
    ui.settle(|d| d.tab().reveal_memory);
    assert!(ui.app.tree().contains("hidden-example"));
    ui.app.click(r#"role:button "Hide memory contents""#);
    ui.settle(|d| !d.tab().reveal_memory);
    ui.app.frames(14);
    assert!(!ui.app.tree().contains("hidden-example"));
    assert!(
        !ui.desk
            .borrow()
            .state()
            .to_string()
            .contains("hidden-example")
    );
    assert!(
        !ui.app
            .desktop
            .as_ref()
            .unwrap()
            .clipboard()
            .contains("hidden-example")
    );
}

pub(super) fn isolated(dir: &std::path::Path) -> Window {
    let root = PathBuf::from(std::env::var_os("ASTRA_DISPOSABLE_SERVER").unwrap());
    assert_eq!(
        std::fs::read_to_string(root.join(".allow-astra-ui-test"))
            .unwrap()
            .trim(),
        "synthetic-only"
    );
    let mut desktop = open_profile(dir);
    desktop.hosts[0].profile = Profile::Local {
        socket: root.join("runtime/api.sock"),
    };
    desktop.tabs[0].host = desktop.hosts[0].clone();
    desktop.tabs[0].draft.cwd = root.join("home").display().to_string();
    let mut ui = Window::new(desktop);
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.online);
    ui
}

pub(super) fn select(ui: &mut Window, id: &str) {
    let mut desk = ui.desk.borrow_mut();
    let token = desk.tab().token();
    desk.act(json!({"token":token,"op":"open","arg":{"id":id}}))
        .unwrap();
    drop(desk);
    ui.settle(|d| d.tab().harness.view.session_id.as_deref() == Some(id));
}

#[test]
#[ignore = "requires a disposable local daemon with a synthetic model"]
fn isolated_side_topic_survives_application_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut ui = isolated(dir.path());
    ui.app.fill("#draft", "Inspect the sample project");
    ui.app.frames(5);
    ui.app.click("#send");
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        v.session_id.is_some() && !v.running && v.rows.len() >= 2
    });
    let parent = ui.desk.borrow().tab().target.clone().unwrap();
    assert!(ui.app.host.run_command("topics"));
    ui.app.frames(12);
    assert!(
        ui.app.find("#new-side-question").is_some(),
        "{}",
        ui.app.tree()
    );
    ui.app.click("#new-side-question");
    ui.settle(|d| !d.tab().harness.view.topics.is_empty());
    let child = ui.desk.borrow().tab().harness.view.topics[0]
        .session_id
        .clone();
    assert_ne!(parent, child);
    ui.app.frames(8);
    ui.app.click(r#"role:button "Continue topic""#);
    ui.settle(|d| d.tab().harness.view.session_id.as_ref() == Some(&child));
    ui.app.fill("#draft", "Follow up on the isolated topic");
    ui.app.frames(5);
    ui.app.click("#send");
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        !v.running && v.rows.iter().any(|r| r.text.contains("isolated topic"))
    });
    drop(ui);
    let mut ui = isolated(dir.path());
    select(&mut ui, &parent);
    ui.app.frames(10);
    assert!(ui.app.host.run_command("topics"));
    ui.settle(|d| {
        d.tab()
            .harness
            .view
            .topics
            .iter()
            .any(|t| t.session_id == child && t.parent_session_id == parent)
    });
    ui.app.frames(10);
    ui.app.click(r#"role:button "Continue topic""#);
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        v.session_id.as_ref() == Some(&child)
            && v.rows.iter().any(|r| r.text.contains("isolated topic"))
    });
    let d = ui.desk.borrow();
    assert_eq!(
        d.tab()
            .harness
            .view
            .rows
            .iter()
            .filter(|r| r.text.contains("isolated topic"))
            .count(),
        1
    );
    assert_eq!(d.root(d.tab()).as_deref(), Some(parent.as_str()));
}
