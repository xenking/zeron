use super::*;
use zgx_script::driver::{middle, right_click_at};

fn context(ui: &mut Window, title: &str) {
    let row = ui
        .app
        .bounds(&format!(r##"#shell-sidebar >> role:button "{title}""##));
    right_click_at(&mut ui.app.ui, middle(row));
    ui.app.frames(24);
}

#[test]
fn rename_collection_search_and_resume_roundtrip() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let sock = tmp.path().join("api.sock");
    let (_core, base) = peer("rig_fixture.py", &["--session", "managed"]);
    let (_harness, _) = peer(
        "harness_fixture.py",
        &["--socket", sock.to_str().unwrap(), "--allow-rename"],
    );
    let open = || {
        let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
        d.rig = Rig::new(&base).unwrap();
        d.hosts[0].profile = Profile::Local {
            socket: sock.clone(),
        };
        d.tabs[0].host = d.hosts[0].clone();
        let mut ui = Window::new(d);
        ui.app.click("#connect");
        ui.settle(|d| {
            !d.tab().harness.view.catalog.is_empty() && !d.rig.is_checking("fixture-host")
        });
        ui.app.frames(32);
        ui
    };
    let mut ui = open();
    organize(&mut ui, "Operator · Workspace checks", "session_1");
    assert!(ui.desk.borrow().tab().target.is_none());
    drop(ui);
    resume(&mut open(), "session_1");
}

pub(super) fn rename(ui: &mut Window, old: &str, title: &str) {
    context(ui, old);
    ui.app.click(r#"role:menuitem "Rename""#);
    ui.app.frames(30);
    assert!(ui.app.find(r#"role:textbox "Session name""#).is_some());
    ui.app.fill(r#"role:textbox "Session name""#, title);
    ui.app.keys("Enter");
    ui.settle(|d| {
        assert!(
            d.notice.is_empty() && d.tab().harness.view.error.is_none(),
            "{} {:?}",
            d.notice,
            d.tab().harness.view.error
        );
        d.tab()
            .harness
            .view
            .catalog
            .iter()
            .any(|c| c.title == title)
    });
    ui.app.frames(18);
}

fn organize(ui: &mut Window, old: &str, id: &str) {
    rename(ui, old, "Release notes");
    context(ui, "Release notes");
    ui.app.hover(r#"role:menuitem "Move to collection""#);
    ui.app.frames(40);
    ui.app.click(r#"role:menuitem "New collection…""#);
    ui.app.frames(28);
    ui.app.fill(r#"role:textbox "Collection name""#, "Launches");
    ui.app.click(r#"role:button "Create""#);
    ui.settle(|d| d.places().sections.iter().any(|s| s.sessions == [id]));
    ui.app.frames(28);
    ui.capture("navigation-collection");
}

fn resume(ui: &mut Window, id: &str) {
    ui.settle(|d| d.places().sections.iter().any(|s| s.sessions == [id]));
    ui.app.frames(24);
    assert!(ui.app.tree().contains("Launches"));
    ui.app.click(r##"#shell-sidebar >> role:button "Search""##);
    ui.app.frames(24);
    ui.app.fill("#palette-search", "Release notes");
    ui.app.frames(12);
    ui.settle(|d| {
        d.search.view()["rows"]
            .as_array()
            .is_some_and(|r| r.len() == 1)
    });
    ui.app.frames(24);
    ui.capture("navigation-search");
    ui.app
        .click(r##"#palette-list >> role:option "This Mac · Release notes""##);
    ui.settle(|d| {
        d.tab().harness.view.session_id.as_deref() == Some(id)
            && !d.tab().harness.view.rows.is_empty()
    });
    assert_eq!(ui.desk.borrow().tab().target.as_deref(), Some(id));
    ui.app.frames(32);
    ui.capture("navigation-resumed");
}

#[test]
#[ignore = "requires a disposable local daemon and a synthetic model"]
fn isolated_catalog_rename_collections_and_search() {
    let dir = tempfile::tempdir().unwrap();
    let mut ui = continuity::isolated(dir.path());
    ui.app.fill("#draft", "Inspect the sample project");
    ui.app.frames(5);
    ui.app.click("#send");
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        v.session_id.is_some() && !v.running && v.rows.len() >= 2
    });
    let id = ui.desk.borrow().tab().target.clone().unwrap();
    drop(ui);
    let mut ui = continuity::isolated(dir.path());
    ui.settle(|d| d.tab().harness.view.catalog.iter().any(|row| row.id == id));
    ui.app.frames(36);
    let old = ui
        .desk
        .borrow()
        .tab()
        .harness
        .view
        .catalog
        .iter()
        .find(|row| row.id == id)
        .unwrap()
        .title
        .clone();
    organize(&mut ui, &old, &id);
    drop(ui);
    let mut ui = continuity::isolated(dir.path());
    resume(&mut ui, &id);
    assert_eq!(
        ui.desk
            .borrow()
            .tab()
            .harness
            .view
            .rows
            .iter()
            .filter(|r| r.role == "user")
            .count(),
        1
    );
}
