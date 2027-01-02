//! Same session and message IDs on two independent synthetic Harness servers.
use super::*;

fn action(ui: &Window, op: &str, arg: Value) -> Result<(), String> {
    let mut desk = ui.desk.borrow_mut();
    let token = desk.tab().token();
    desk.act(json!({"token":token,"op":op,"arg":arg}))
}

fn hits(ui: &Window) -> Vec<Value> {
    ui.desk.borrow().search.view()["rows"]
        .as_array()
        .unwrap()
        .clone()
}

fn await_history(ui: &mut Window, host: &str, label: &str, other: &str) -> u64 {
    let history = format!("{label} · Check the workspace");
    let streaming = format!("{label} · I checked");
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        v.online
            && v.host_id.as_deref() == Some(host)
            && v.session_id.as_deref() == Some("session_1")
            && v.rows.iter().any(|r| r.text.contains(&history))
            && v.rows.iter().any(|r| r.text.contains(&streaming))
    });
    let desk = ui.desk.borrow();
    let tab = desk.tab();
    assert_eq!(tab.target.as_deref(), Some("session_1"));
    assert!(
        tab.harness
            .view
            .rows
            .iter()
            .all(|r| !r.text.contains(other))
    );
    tab.id
}

fn ready(d: &Desktop, query: &str, n: usize) -> bool {
    let view = d.search.view();
    view["query"] == query && view["busy"] == false && view["rows"].as_array().unwrap().len() == n
}

// Use the shortcut and action registered by the main shell. TestApp has no
// platform menu, so bind this one accelerator like the desktop window does.
pub(super) fn shortcut(ui: &mut Window, expected: &str, keys: &str) {
    use zgx::{
        actions::{Action, KeyBinding, Keymap},
        input::{EventPhase, InputEvent},
    };
    use zgx_desktop::MenuAction;
    let app = &mut ui.app;
    let entry = app
        .host
        .commands()
        .get()
        .into_iter()
        .find(|c| c.id == expected)
        .unwrap();
    let combo = entry.key.as_deref().unwrap();
    assert_eq!(combo.to_ascii_lowercase(), keys);
    let binding = KeyBinding::new(
        [crate::accelerator(combo).unwrap().0],
        Action::new(MenuAction(entry.id.clone())),
    )
    .unwrap();
    let root = app.ui.scene.borrow().root();
    let _binding = app.ui.input.bind_keys(root, Keymap::new().bind(binding));
    let heard = Rc::new(RefCell::new(None));
    let result = heard.clone();
    let _listener = app.ui.input.listen(root, move |event| {
        if event.phase == EventPhase::Capture || event.default_prevented() {
            return;
        }
        if let InputEvent::Action(event_action) = &event.event
            && let Some(action) = event_action.downcast_ref::<MenuAction>()
        {
            *result.borrow_mut() = Some(action.0.clone());
            event.prevent_default();
        }
    });
    app.keys(keys);
    assert_eq!(heard.borrow().as_deref(), Some(expected));
    assert!(app.host.run_command(expected));
}

fn palette(ui: &mut Window, all: bool, query: &str) {
    shortcut(ui, "shell.palette", "cmd+k");
    let app = &mut ui.app;
    app.frames(18);
    assert_eq!(app.error(), None);
    if all {
        app.click(r##"#palette-list >> role:option "Search connected hosts""##);
    }
    app.fill("#palette-search", query);
    app.frames(10);
}

fn select(ui: &mut Window, title: &str) {
    ui.app.frames(12);
    ui.app
        .click(&format!(r##"#palette-list >> role:option "{title}""##));
}

#[test]
fn two_profiles_same_session_partial_search_and_disconnect() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let a = tmp.path().join("a.sock");
    let b = tmp.path().join("b.sock");
    let (_core, base) = peer("rig_fixture.py", &[]);
    let (_first, _) = peer(
        "harness_fixture.py",
        &[
            "--socket",
            a.to_str().unwrap(),
            "--host",
            "alpha",
            "--label",
            "Cobalt",
        ],
    );
    let (_second, _) = peer(
        "harness_fixture.py",
        &[
            "--socket",
            b.to_str().unwrap(),
            "--host",
            "beta",
            "--label",
            "Coral",
            "--slow-query",
            "delayed",
            "--delay-seconds",
            "5",
        ],
    );
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new(&base).unwrap();
    desk.hosts = vec![
        Host {
            name: "Blue".into(),
            profile: Profile::Local { socket: a },
            self_host_id: Some("alpha".into()),
        },
        Host {
            name: "Red".into(),
            profile: Profile::Local { socket: b },
            self_host_id: Some("beta".into()),
        },
    ];
    desk.tabs[0].host = desk.hosts[0].clone();
    let mut ui = Window::new(desk);
    ui.app.click("#connect");
    ui.settle(|d| !d.tab().harness.view.catalog.is_empty());

    // The catalogue tab has no attached session. Search and open its hit.
    palette(&mut ui, false, "checks");
    ui.settle(|d| ready(d, "checks", 1));
    let first = hits(&ui).remove(0);
    assert_eq!(first["host"], "Blue");
    assert_eq!(first["snippet"], "Cobalt · checks");
    select(&mut ui, "Blue · Cobalt · Workspace checks");
    let blue = await_history(&mut ui, "alpha", "Cobalt", "Coral");

    action(&ui, "host", json!({"index":2})).unwrap();
    ui.settle(|d| {
        d.tab().harness.view.host_id.as_deref() == Some("beta")
            && !d.tab().harness.view.catalog.is_empty()
    });
    palette(&mut ui, false, "checks");
    ui.settle(|d| ready(d, "checks", 1));
    let red_hit = hits(&ui).remove(0);
    assert_eq!(red_hit["host"], "Red");
    assert_eq!(red_hit["id"], "session_1");
    assert_eq!(red_hit["snippet"], "Coral · checks");
    select(&mut ui, "Red · Coral · Workspace checks");
    let red = await_history(&mut ui, "beta", "Coral", "Cobalt");
    assert_ne!(blue, red);

    // Each profile now has two tabs. Only one query per profile should contribute.
    palette(&mut ui, true, "workspace");
    ui.settle(|d| ready(d, "workspace", 2));
    let matches = hits(&ui);
    assert!(matches.iter().all(|hit| hit["id"] == "session_1"));
    let blue_hit = matches
        .iter()
        .find(|hit| hit["host"] == "Blue")
        .unwrap()
        .clone();
    assert!(
        matches
            .iter()
            .any(|hit| hit["tab"] == red && hit["host"] == "Red")
    );
    assert_eq!(blue_hit["snippet"], "Cobalt · workspace");
    select(&mut ui, "Blue · Cobalt · Workspace checks");
    assert_eq!(await_history(&mut ui, "alpha", "Cobalt", "Coral"), blue);
    assert_eq!(ui.desk.borrow().tabs.len(), 4);

    // Pasting an exact ID selects the current profile without waiting for an index.
    action(&ui, "search", json!({"query":"session_1","all":true})).unwrap();
    let direct = hits(&ui);
    assert_eq!(direct.len(), 1);
    assert_eq!(direct[0]["tab"], blue);
    assert_eq!(direct[0]["role"], "id");
    action(&ui, "tab", json!({"id":red})).unwrap();
    assert!(hits(&ui).is_empty());

    // The faster host is usable during the shared four-second deadline.
    let started = Instant::now();
    action(&ui, "search", json!({"query":"delayed","all":true})).unwrap();
    ui.settle(|d| {
        let v = d.search.view();
        v["busy"] == true && v["rows"][0]["snippet"] == "Cobalt · delayed"
    });
    assert_eq!(hits(&ui).len(), 1);
    ui.settle(|d| ready(d, "delayed", 1));
    assert!(started.elapsed() >= Duration::from_secs(4));
    assert!(
        ui.desk.borrow().search.view()["notice"]
            .as_str()
            .unwrap()
            .contains("Red · Timed out")
    );
    action(&ui, "search", json!({"query":"fresh","all":true})).unwrap();
    ui.settle(|d| ready(d, "fresh", 2));
    let fresh = hits(&ui);
    assert!(
        fresh
            .iter()
            .all(|r| r["snippet"].as_str().unwrap().ends_with(" · fresh"))
    );
    // Poll beyond the fixture's late answer. It must never replace the second query.
    ui.settle(|_| started.elapsed() > Duration::from_millis(5400));
    assert_eq!(hits(&ui), fresh);

    // A different tab for Red remains connected. A result bound to the previous
    // generation still expires, and the Blue session is unaffected.
    let stale = fresh.iter().find(|r| r["tab"] == red).unwrap().clone();
    let generation = ui.desk.borrow().tab().harness.view.generation;
    action(&ui, "disconnect", json!({})).unwrap();
    ui.settle(|d| !d.tab().harness.view.online && ready(d, "fresh", 1));
    assert!(ui.desk.borrow().tab().harness.view.rows.is_empty());
    assert!(ui.desk.borrow().tab().harness.view.generation > generation);
    assert_eq!(hits(&ui)[0]["host"], "Blue");
    assert!(action(&ui, "search_hit", stale.clone()).is_err());
    action(&ui, "connect", json!({})).unwrap();
    assert_eq!(await_history(&mut ui, "beta", "Coral", "Cobalt"), red);
    assert!(action(&ui, "search_hit", stale).is_err());
    action(&ui, "tab", json!({"id":blue})).unwrap();
    assert_eq!(await_history(&mut ui, "alpha", "Cobalt", "Coral"), blue);
}

#[test]
fn reusing_one_socket_and_session_id_only_recovers_the_matching_hosts_text() {
    let tmp = tempfile::tempdir_in("/private/tmp").unwrap();
    let path = tmp.path().join("same.sock");
    let (_core, base) = peer("rig_fixture.py", &[]);
    for (name, expected, edit) in [
        ("Cobalt", "", "Cobalt draft"),
        ("Coral", "", "Coral draft"),
        ("Cobalt", "Cobalt draft", ""),
    ] {
        let (_peer, _) = peer(
            "harness_fixture.py",
            &[
                "--socket",
                path.to_str().unwrap(),
                "--host",
                name,
                "--label",
                name,
            ],
        );
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        d.rig = Rig::new(&base).unwrap();
        // The profile has no configured ID. Learn it from the SDK Hello.
        d.hosts[0].profile = Profile::Local {
            socket: path.clone(),
        };
        d.hosts[0].name = "Lab".into();
        d.tabs[0].host = d.hosts[0].clone();
        let mut ui = Window::new(d);
        ui.app.click("#connect");
        ui.settle(|d| !d.tab().harness.view.catalog.is_empty());
        palette(&mut ui, false, "checks");
        ui.settle(|d| ready(d, "checks", 1));
        select(&mut ui, &format!("Lab · {name} · Workspace checks"));
        ui.settle(|d| d.tab().harness.view.session_id.as_deref() == Some("session_1"));
        ui.app.frames(36);
        assert_eq!(ui.desk.borrow().tab().draft.text, expected);
        if expected.is_empty() {
            assert!(!ui.app.text("#draft").contains("draft"));
        } else {
            assert_eq!(ui.app.text("#draft"), expected);
        }
        if !edit.is_empty() {
            ui.app.fill("#draft", edit);
            ui.settle(|d| d.tab().draft.text == edit);
        }
        ui.capture(&format!(
            "same-address-{name}-{}",
            if expected.is_empty() { "new" } else { "return" }
        ));
        action(&ui, "close", json!({})).unwrap();
        ui.settle(|d| d.tabs.len() == 1 && d.tab().target.is_none());
        drop(ui);
        drop(_peer);
        std::fs::remove_file(&path).unwrap();
    }
}
