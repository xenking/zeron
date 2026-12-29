//! Exercise the public Studio server on loopback. The two files and the
//! message queue belong exclusively to the disposable test profile.
use super::studio_live::studio;
use super::studio_mail::{click, wait};
use super::*;
use std::fs;

#[test]
fn studio_address_is_local_and_launch_is_quiet() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let d = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
    assert_eq!(d.studio, "http://127.0.0.1:9440");
    assert_eq!(d.rig_place, "");
    assert!(!d.rig_mail.busy());
    assert!(d.state()["rig_press"].is_null());
    assert!(d.state()["rig_files"].is_null());
    for url in [
        "http://remote.invalid:9440",
        "http://a@localhost:9440",
        "http://127.0.0.1:9440/other",
        "http://127.0.0.1:9440?from=app",
    ] {
        assert!(rig_press::local_studio(Some(url)).is_err())
    }
}

#[test]
#[ignore = "requires a Bun Studio checkout in OPENRIG_STUDIO_TEST_DIR"]
fn studio_press_issue_navigation_and_people() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let day = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
        .date_naive()
        .to_string();
    let issue = dir.path().join("workspace/project/press").join(&day);
    fs::create_dir_all(issue.join("posts")).unwrap();
    let head = json!({"kind":"front-page","date":day,"title":"Morning brief","author":"reviewer@team","summary":"One change needs review.","needs":["EX-1024"]});
    let html = format!(
        r#"<!doctype html><html><head><script type="application/openrig-press+json">{head}</script></head><body><article><h2>First message</h2><p>Startup checks passed on both machines.</p><p><a href="/needs?ref=EX-1024">View request</a></p><script>shouldNotRun()</script><img src="https://example.invalid/none"></article></body></html>"#
    );
    fs::write(issue.join("front-page.html"), html).unwrap();
    fs::write(issue.join("posts/review.md"),format!("---\nkind: post\ndate: {day}\nauthor: reviewer@team\ntitle: Release notes\nsummary: Two hosts verified.\n---\n\nThe **selected** model was used on the first turn.\n\n[Review notes](/files/work/review/note.md)\n")).unwrap();
    let (_studio, url) = studio(dir.path());
    let mut d = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
    d.studio = url;
    d.rig = Rig::new("http://127.0.0.1:1").unwrap();
    let mut w = Window::new(d);
    w.app.fill("#draft", "Keep this draft");
    w.app.frames(16);
    assert!(w.app.host.run_command("press"));
    let ready = |d: &Desktop| {
        let v = d.press_view();
        v["busy"] == false
    };
    w.settle(ready);
    w.app.frames(18);
    let list = w.desk.borrow().press_view();
    let rows = list["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{list}");
    w.capture("studio-press");
    for (test, kind) in [("post", "post"), ("front", "front-page")] {
        let which = rows.iter().position(|row| row["kind"] == kind).unwrap() + 1;
        click(&mut w, &format!("#rig-press-row-{which}"));
        w.settle(ready);
        w.app.frames(18);
        let view = w.desk.borrow().press_view();
        let body = &view["detail"]["body"];
        assert!(body["text"].as_str().is_some(), "{view}");
        w.capture(&format!("studio-press-{test}"));
        if test == "post" {
            assert_eq!(body["links"][0]["ref"]["root"], "work");
            click(&mut w, "#rig-press-back");
            w.settle(ready);
        } else {
            assert!(w.app.tree().contains("Startup checks passed"));
            assert!(!w.app.tree().contains("shouldNotRun"));
            assert_eq!(body["links"][0]["ref"], "EX-1024");
            click(&mut w, "#rig-press-link-1");
            let item = wait(&mut w, "current");
            assert_eq!(item["selected"], item["items"][0]["id"], "{item}");
            w.capture("studio-press-inbox");
            click(&mut w, "#rig-place-back");
            w.settle(ready);
            assert_eq!(
                w.desk.borrow().press_view()["detail"]["title"],
                "Morning brief"
            );
        }
    }
    assert!(w.app.host.run_command("people"));
    w.settle(ready);
    w.app.frames(18);
    let list = w.desk.borrow().press_view();
    assert_eq!(list["items"][0]["title"], "Sam", "{list}");
    w.capture("studio-people");
    click(&mut w, "#rig-people-agents");
    w.settle(ready);
    w.app.frames(18);
    assert_eq!(w.desk.borrow().press_view()["section"], "Agents");
    w.capture("studio-agents");
    click(&mut w, "#rig-agent-1");
    w.settle(ready);
    w.app.frames(18);
    assert!(
        w.app.tree().contains("The selected default model."),
        "{}",
        w.desk.borrow().press_view()
    );
    w.capture("studio-agent-thread");
    click(&mut w, "#rig-agent-current");
    w.settle(ready);
    w.app.frames(18);
    assert!(
        w.app.tree().contains("Keep edit?"),
        "{}",
        w.desk.borrow().press_view()
    );
    w.capture("studio-agent-requests");
    click(&mut w, "#rig-agent-request-1");
    let item = wait(&mut w, "current");
    assert_eq!(item["selected"], item["items"][0]["id"]);
    click(&mut w, "#rig-place-back");
    w.settle(ready);
    w.app.frames(18);
    assert_eq!(w.desk.borrow().press_view()["detail"]["mode"], "current");
    click(&mut w, "#rig-agent-decided");
    w.settle(ready);
    w.app.frames(18);
    assert_eq!(w.desk.borrow().press_view()["detail"]["mode"], "decided");
    click(&mut w, "#rig-place-back");
    w.settle(|d| d.rig_place.is_empty());
    assert_eq!(w.app.text("#draft"), "Keep this draft");
    assert!(!dir.path().join("workspace/activity").exists());
}
