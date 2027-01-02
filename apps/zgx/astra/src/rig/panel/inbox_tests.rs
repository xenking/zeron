use super::*;

#[test]
fn inbox_keeps_participants_and_hides_only_metadata() {
    let mut snap = Snapshot::fixture();
    let items = &mut snap.inbox.as_mut().unwrap().items;
    let item = items
        .iter_mut()
        .find(|i| i.source.as_deref() == Some("operator-agent@kernel"))
        .unwrap();
    item.reason = item.body.clone();
    let mut page = Page::default();
    page.inbox(&snap);
    let row = page
        .rows
        .iter()
        .find(|r| r.label.starts_with("worker-east ·"))
        .unwrap();
    let compact = &row.inbox.as_ref().unwrap().text;
    assert!(compact.contains("operator-agent@kernel → human@kernel"));
    assert!(!compact.contains("Queue · q1"));
    assert!(row.detail.contains("Queue · q1"));
    for view in [compact, &row.detail] {
        assert_eq!(view.matches("maintenance window").count(), 1);
    }
}

#[test]
fn inbox_keeps_exact_action_and_remembered_permission_warning() {
    let native = "- **Tool:** Bash\n- **The exact action:**\n```\nprintf '%s' src/**/*.rs\n```\nOpenRig takes an answer here until 07:15 UTC.";
    let shown = permission_text(native);
    assert!(shown.contains("printf '%s' src/**/*.rs"));
    assert!(shown.contains("07:15 UTC"));
    assert!(!shown.contains("**Tool:**"));
    let runner = "- **Tool call:** Inspect files\n**The options the agent offered:**\n- Allow (allow_always, permanent): remembered for similar requests.";
    let shown = permission_text(runner);
    assert!(shown.contains("Inspect files"));
    assert!(shown.contains("remembered for similar requests"));
    assert!(shown.contains("allow_always, permanent"));
    let unknown = "idle-at-prompt with 1 open obligation(s) and 0 unhealthy HELD row(s) — Remedy: check disk health";
    assert_eq!(parked_summary(unknown), unknown);
}

#[test]
fn withheld_or_incomplete_requests_do_not_offer_a_decision() {
    for body in [
        "Bearer hidden".into(),
        "a".repeat(4097),
        "build\u{202e}log".into(),
    ] {
        let mut snap = Snapshot::fixture();
        assert!(
            snap.inbox
                .as_ref()
                .unwrap()
                .items
                .iter()
                .any(|item| { !item.actions().is_empty() && can_decide(&snap, item).is_some() })
        );
        for item in &mut snap.inbox.as_mut().unwrap().items {
            item.body = Some(body.clone());
        }
        let mut page = Page::default();
        page.inbox(&snap);
        assert!(
            !page
                .actions
                .values()
                .any(|op| matches!(op, Operation::Decision { .. }))
        );
        assert!(
            page.rows
                .iter()
                .any(|r| r.detail.contains("review the full text"))
        );
        assert!(
            !serde_json::to_string(&page.rows)
                .unwrap()
                .contains('\u{202e}')
        );
    }
}

#[test]
fn inbox_hides_sensitive_fields_in_collapsed_and_expanded_views() {
    let mut snap = Snapshot::fixture();
    for item in &mut snap.inbox.as_mut().unwrap().items {
        item.body = Some("Bearer private-marker".into());
    }
    let mut page = Page::default();
    page.inbox(&snap);
    let state = serde_json::to_string(&page.rows).unwrap();
    assert!(!state.contains("private-marker"));
    assert!(state.contains("[sensitive field withheld]"));
}

#[test]
fn inbox_disclosure_stays_with_its_host_across_refresh_and_filter() {
    use crate::{ScriptHost, desktop::Desktop, profile::Store};
    use zgx_script::{Value, testing::TestApp};
    let mut snap = Snapshot::fixture();
    let inbox = snap.inbox.as_mut().unwrap();
    let mut other = inbox
        .items
        .iter()
        .find(|i| i.source.as_deref() == Some("operator-agent@kernel"))
        .unwrap()
        .clone();
    other.title = Some("Review request".into());
    other.body = Some("Pending maintenance".into());
    let mut first = other.clone();
    first.id = ItemId::Queue {
        host: "local".into(),
        item: "q1".into(),
    };
    inbox.items = vec![first, other];
    let rows = |snapshot: &Snapshot| {
        let mut page = Page::default();
        page.inbox(snapshot);
        page.rows
            .into_iter()
            .filter(|r| r.inbox.is_some())
            .collect::<Vec<_>>()
    };
    let mut view = View {
        section: "Inbox".into(),
        rows: rows(&snap),
        ..Default::default()
    };
    let key = |row: &Row| format!("#rig-details-{}", row.inbox.as_ref().unwrap().key);
    let a = key(&view.rows[0]);
    let b = key(&view.rows[1]);
    assert_ne!(a, b);
    let dir = tempfile::tempdir().unwrap();
    let mut state = Desktop::new(Store::open(dir.path().join("profile")).unwrap())
        .unwrap()
        .state();
    state["rig"] = serde_json::to_value(&view).unwrap();
    let mut app = TestApp::new(|rt| {
        let host = ScriptHost::new(
            rt,
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui/app.luau"),
        );
        host.shared("window", "main");
        host.shared("platform", "macos");
        host.shared("jcode", true);
        crate::shell_services(&host);
        host.shared("astra", Value::from_json(&state.to_string()).unwrap());
        host.action("astra", |_| {});
        host.window_size(rt.signal((980., 720.)));
        host
    });
    app.ui.scene.borrow_mut().resize(980., 720.);
    app.frames(8);
    assert!(app.host.run_command("inbox"));
    app.frames(12);
    let shown = |app: &mut TestApp, disclosure: &str| {
        app.text(&disclosure.replace("rig-details-", "rig-text-"))
            .contains("Queue · q1")
    };
    assert!(!shown(&mut app, &a) && !shown(&mut app, &b));
    app.click(&a);
    app.frames(6);
    assert!(shown(&mut app, &a) && !shown(&mut app, &b));
    let mut refresh = |app: &mut TestApp, snapshot: &Snapshot| {
        view.rows = rows(snapshot);
        state["rig"] = serde_json::to_value(&view).unwrap();
        app.host
            .shared("astra", Value::Nil)
            .set(Value::from_json(&state.to_string()).unwrap());
        app.frames(8);
    };
    snap.inbox.as_mut().unwrap().items.reverse();
    refresh(&mut app, &snap);
    assert!(shown(&mut app, &a) && !shown(&mut app, &b));
    app.click("#astra-rig-filter");
    app.frames(8);
    app.ui
        .dispatch(zgx::input::InputEvent::Text("worker-east".into()));
    app.frames(8);
    assert!(app.find(&a).is_none() && app.find(&b).is_some());
    assert!(!shown(&mut app, &b));
    app.click("#astra-rig-filter");
    app.frames(8);
    assert!(app.find(&a).is_some() && !shown(&mut app, &a));
    app.click(&b);
    app.frames(6);
    assert!(!shown(&mut app, &a) && shown(&mut app, &b));
    snap.inbox.as_mut().unwrap().items.remove(0);
    refresh(&mut app, &snap);
    assert!(app.find(&b).is_none() && !shown(&mut app, &a));
    app.click(&a);
    app.frames(6);
    assert!(shown(&mut app, &a));
    let host = snap
        .fleet
        .hosts
        .iter_mut()
        .find(|h| h.queue_host_id() == "local")
        .unwrap();
    host.self_host_id = Some("different-origin".into());
    refresh(&mut app, &snap);
    let replacement = key(&rows(&snap)[0]);
    assert_ne!(a, replacement);
    assert!(app.find(&a).is_none() && !shown(&mut app, &replacement));
}
