//! Exercise Markdown -> reply_images -> files.chat_image on the real ZGX host.
use super::*;
use crate::workspace::tests::{png_data, sdk_source};

fn request(ui: &mut Window, token: &str) -> Value {
    let session = ui.app.host.shared("chat.session", Lua::Nil);
    let mut s: Value = serde_json::from_str(&session.get().to_json()).unwrap();
    s["device"] = json!(token);
    s["picture_owner"] = json!(token);
    session.set(Lua::from_json(&s.to_string()).unwrap());
    let messages = json!([{"role":"assistant","id":"read-chart","text":"![Chart](chart.png)"}]);
    ui.app
        .host
        .shared("chat.messages", Lua::Nil)
        .set(Lua::from_json(&messages.to_string()).unwrap());
    let picture = |app: &TestApp| {
        let images = app
            .host
            .states()
            .into_iter()
            .find(|(key, _)| key.ends_with("::reply_images"))
            .map(|(_, v)| serde_json::from_str::<Value>(&v.to_json()).unwrap())
            .unwrap_or_default();
        let key = format!("{token}|session_1|{}/chart.png", s["cwd"].as_str().unwrap());
        images[&key].clone()
    };
    assert!(
        ui.app
            .wait_until(|app| matches!(picture(app)["state"].as_str(), Some("ready" | "failed"))),
        "error {:?}, picture {:?}, {}",
        ui.app.error(),
        picture(&ui.app),
        ui.app.tree()
    );
    picture(&ui.app)
}

#[test]
fn markdown_chat_image_uses_the_attached_sdk_host_and_releases_pixels() {
    for remote in [false, true] {
        let (_tmp, _peer, mut ui, root) = checkout();
        fs::write(root.join("chart.png"), png_data(222)).unwrap();
        if remote {
            let mut desk = ui.desk.borrow_mut();
            let index = desk.active;
            let tab = &mut desk.tabs[index];
            tab.host.profile = Profile::Ssh {
                alias: String::new(),
            };
            tab.harness.view.local_owner = false;
            let cwd = tab.workspace.view.cwd.clone();
            tab.workspace.bind(
                &tab.host.name,
                "session_1",
                &cwd,
                false,
                Some(sdk_source("remote")),
                &["session_files".into(), "file_references".into()],
            );
        }
        let token = ui.desk.borrow().tab().token();
        let picture = request(&mut ui, &token);
        let key = picture["src"]
            .as_str()
            .and_then(|s| s.strip_prefix("host:"))
            .unwrap_or_else(|| panic!("Unexpected {picture}"));
        assert!(!key.contains("chart") && !key.contains('/'));
        let red = if remote { b'r' } else { 222 };
        assert_eq!(
            ui.app.host.hosted_image(key).unwrap().pixels(),
            &[red, 0, 0, 255]
        );
        assert!(ui.desk.borrow().tab().workspace.view.path.is_empty());
        if remote {
            let mut desk = ui.desk.borrow_mut();
            let index = desk.active;
            desk.tabs[index].harness.view.read_only = true;
            desk.poll();
            assert!(ui.app.host.hosted_image(key).is_none());
        }
        ui.desk
            .borrow_mut()
            .act(json!({"token":token,"op":"disconnect"}))
            .unwrap();
        ui.settle(|d| !d.tab().harness.view.online);
        assert!(ui.app.host.hosted_image(key).is_none());
    }
}

#[test]
fn markdown_chat_image_rejects_a_stale_tab_even_with_the_same_session() {
    let (_tmp, _peer, mut ui, root) = checkout();
    fs::write(root.join("chart.png"), png_data(33)).unwrap();
    let picture = request(&mut ui, "stale");
    assert_eq!(picture["state"], "failed");
    assert!(picture["src"].is_null());
    assert!(ui.desk.borrow().image_names.is_empty());
}

#[test]
fn markdown_chat_image_limits_pending_reads_before_spawning_another() {
    let (_tmp, _peer, mut ui, root) = checkout();
    fs::write(root.join("chart.png"), png_data(33)).unwrap();
    let token = ui.desk.borrow().tab().token();
    for i in 0..4 {
        ui.desk
            .borrow_mut()
            .image_names
            .insert(format!("{token}-md:{i}"));
    }
    assert_eq!(request(&mut ui, &token)["state"], "failed");
    assert_eq!(ui.desk.borrow().image_names.len(), 4);
}
