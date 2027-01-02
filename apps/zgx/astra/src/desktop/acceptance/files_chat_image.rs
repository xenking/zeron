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
        ui.app.frames(30);
        let room = ui.app.bounds("#shell-page-room");
        ui.app.click(r#"role:button "Open Chart""#);
        ui.app.frames(24);
        assert!(ui.app.find("#preview-fit").is_some());
        assert_eq!(ui.app.bounds("#shell-page-room"), room);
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
        ui.app.frames(12);
        assert!(ui.app.find("#media-overlay").is_none());
        assert!(ui.app.host.hosted_image(key).is_none());
    }
}

#[test]
fn markdown_chat_image_returns_after_browsing_a_context_folder() {
    let (tmp, _peer, mut ui, root) = checkout();
    fs::write(root.join("chart.png"), png_data(42)).unwrap();
    let other = tmp.path().canonicalize().unwrap().join("context");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("chart.png"), png_data(3)).unwrap();
    let token = ui.desk.borrow().tab().token();
    let first = request(&mut ui, &token);
    let prior = first["src"]
        .as_str()
        .unwrap()
        .strip_prefix("host:")
        .unwrap();
    let choose = |ui: &mut Window, action: &str, value: &std::path::Path| {
        let mut d = ui.desk.borrow_mut();
        d.act(json!({"op":"folders","token":token,"arg":{"action":action,"value":value}}))
            .unwrap_or_else(|err| {
                panic!(
                    "{action} {value:?} ({:?}): {err}",
                    d.tab().draft.context_folders.paths
                )
            });
        d.poll();
        let state = d.state();
        drop(d);
        ui.app
            .host
            .shared("astra", Lua::Nil)
            .set(Lua::from_json(&state.to_string()).unwrap());
        ui.app.frames(12);
    };
    choose(&mut ui, "add", &other);
    choose(&mut ui, "select", &other);
    assert!(ui.desk.borrow().tab().workspace.view.context_only);
    assert!(ui.app.host.hosted_image(prior).is_none());
    let primary = std::path::PathBuf::from(
        ui.desk
            .borrow()
            .tab()
            .harness
            .view
            .working_dir
            .as_ref()
            .unwrap(),
    );
    choose(&mut ui, "select", &primary);
    assert_eq!(ui.desk.borrow().tab().token(), token);
    let restored = request(&mut ui, &token);
    let key = restored["src"]
        .as_str()
        .unwrap()
        .strip_prefix("host:")
        .unwrap();
    assert_ne!(key, prior);
    assert_eq!(
        ui.app.host.hosted_image(key).unwrap().pixels(),
        &[42, 0, 0, 255]
    );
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

#[test]
fn native_transcript_links_preview_text_lines_and_image_before_explicit_edit() {
    let (_tmp, _peer, mut ui, root) = checkout();
    let path = root.join("main.rs");
    let text = (1..=250)
        .map(|n| format!("let value_{n} = {n};\n"))
        .collect::<String>();
    fs::write(&path, &text).unwrap();
    fs::write(root.join("mock.png"), png_data(48)).unwrap();
    let links = json!([{"role":"assistant","id":"links",
        "text":"Inspect [the source](main.rs), [the result](./mock.png), `main.rs:3:8` and [the change](main.rs#L170-L171)."}]);
    ui.app
        .host
        .shared("chat.messages", Lua::Nil)
        .set(Lua::from_json(&links.to_string()).unwrap());
    ui.app.frames(30);
    ui.capture("preview-links-before");
    let room = ui.app.bounds("#shell-page-room");
    let editor = ui.app.bounds("#draft");
    let chosen = |ui: &mut Window, target: &str| {
        let node = ui.app.find(target).unwrap();
        let edit = ui.app.ui.editor(node).unwrap();
        edit.editor.borrow().selected_text().into_owned()
    };
    for link in [
        "the source",
        "the result",
        "the result",
        "main.rs:3:8",
        "the change",
    ] {
        ui.app.click(&format!(r#"role:link "{link}""#));
        let viewer = if link == "the result" {
            "#preview-fit"
        } else {
            "#code-viewer"
        };
        assert!(
            ui.app.wait_until(|a| a.find(viewer).is_some()),
            "{link} {:?} {}",
            ui.app.error(),
            ui.app.tree()
        );
        ui.app.frames(18);
        assert_eq!(ui.app.bounds("#shell-page-room"), room);
        assert_eq!(ui.app.bounds("#draft"), editor);
        assert!(ui.app.find("#code-editor").is_none());
        assert!(ui.desk.borrow().tab().workspace.view.path.is_empty());
        let panel = ui.app.find("#media-overlay").unwrap();
        let focused = ui.app.ui.input.focused().expect("preview takes focus");
        assert!(ui.app.ui.scene.borrow().is_within(focused, panel), "{link}");
        if link == "the result" {
            assert_eq!(ui.desk.borrow().image_names.len(), 1);
        }
        if link == "the change" {
            assert_eq!(
                chosen(&mut ui, viewer),
                "let value_170 = 170;\nlet value_171 = 171;"
            );
            ui.capture("preview-link-range");
            break;
        }
        if link == "main.rs:3:8" {
            let node = ui.app.find(viewer).unwrap();
            let first = text.find("let value_3 =").unwrap() + 7;
            assert_eq!(ui.app.ui.editor(node).unwrap().selection(), (first, first));
        }
        if link == "the source" {
            ui.app.click(r#"role:button "Close preview""#);
        } else {
            ui.app.keys("Escape");
        }
        ui.app.frames(20);
        assert!(ui.app.find("#media-overlay").is_none());
    }
    ui.app.click(r#"role:button "Open in editor""#);
    ui.settle(|d| d.tab().workspace.view.path == "main.rs" && !d.tab().workspace.view.busy);
    ui.app.frames(35);
    assert!(ui.app.find("#media-overlay").is_none());
    assert_eq!(
        chosen(&mut ui, "#code-editor"),
        "let value_170 = 170;\nlet value_171 = 171;"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), text);
    ui.capture("preview-link-editor");
}

#[test]
fn native_transcript_links_retry_image_without_an_extra_click() {
    let (_tmp, _peer, mut ui, root) = checkout();
    let link = r#"role:link "plot""#;
    let messages = json!([{"role":"assistant","id":"plot","text":"Inspect [plot](plot.png)."}]);
    ui.app
        .host
        .shared("chat.messages", Lua::Nil)
        .set(Lua::from_json(&messages.to_string()).unwrap());
    ui.app.frames(20);
    ui.app.click(link);
    assert!(
        ui.app
            .wait_until(|a| a.tree().contains("Preview unavailable"))
    );
    assert_eq!(ui.app.error(), None);
    assert!(ui.app.find(r#"role:button "Open in editor""#).is_none());
    ui.app.keys("Escape");
    ui.app.frames(20);

    // A file generated after the first click becomes available on the next
    // permitted retry. The loaded pixels must reach that open preview.
    fs::write(root.join("plot.png"), png_data(54)).unwrap();
    let clock = zgx::clock::VirtualClock::with_epoch(
        std::time::SystemTime::now() + std::time::Duration::from_secs(4),
    );
    ui.app.click(link);
    drop(clock);
    assert!(ui.app.wait_until(|app| {
        ui.desk
            .borrow()
            .image_names
            .iter()
            .any(|key| app.host.hosted_image(key).is_some())
    }));
    ui.app.frames(24);
    assert!(
        ui.app.find("#preview-fit").is_some(),
        "loaded image not shown"
    );
    assert!(!ui.app.tree().contains("Preview unavailable"));
    assert!(ui.app.find(r#"role:button "Open in editor""#).is_some());
}

#[test]
fn transcript_document_clicks_route_markdown_code_and_quoted_exports_to_the_owner() {
    let (_tmp, _peer, mut ui, _) = checkout();
    let token = ui.desk.borrow().tab().token();
    // Replace the launch boundary. Tests must never ask Finder or a media
    // player to open a document on the machine running the test.
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorder = events.clone();
    ui.app
        .host
        .replace_async_action("files.chat_document", move |arg| {
            let event: Value = serde_json::from_str(&arg.to_json()).unwrap();
            recorder.borrow_mut().push(event);
            async { Ok(Lua::Nil) }
        });
    let links = json!([{"role":"assistant","id":"exports","text":
        "Original `~/Downloads/710.mp4` and [710-vertical.mp4](file:///tmp/fixture/Downloads/710-vertical.mp4).\n\nAlso \"~/Downloads/Two clips.mp4\", '/tmp/fixture/Downloads/Export 2.mov' and [a PDF](/tmp/fixture/Downloads/Two%20pages.pdf).\n\nCheck `~/Downloads/Clip 3.mp4` and ~/Downloads/final.mp4. Keep `open ~/Downloads/710.mp4` as code.\n\nSkip '/invalid but keep ~/Downloads/later.mov"}]);
    ui.app
        .host
        .shared("chat.messages", Lua::Nil)
        .set(Lua::from_json(&links.to_string()).unwrap());
    ui.app.frames(28);
    assert!(events.borrow().is_empty());
    assert!(
        ui.app
            .find(r#"role:link "open ~/Downloads/710.mp4""#)
            .is_none()
    );
    for (label, path) in [
        ("~/Downloads/710.mp4", "~/Downloads/710.mp4"),
        (
            "710-vertical.mp4",
            "/tmp/fixture/Downloads/710-vertical.mp4",
        ),
        ("~/Downloads/Two clips.mp4", "~/Downloads/Two clips.mp4"),
        (
            "/tmp/fixture/Downloads/Export 2.mov",
            "/tmp/fixture/Downloads/Export 2.mov",
        ),
        ("a PDF", "/tmp/fixture/Downloads/Two pages.pdf"),
        ("~/Downloads/Clip 3.mp4", "~/Downloads/Clip 3.mp4"),
        ("~/Downloads/final.mp4", "~/Downloads/final.mp4"),
        ("~/Downloads/later.mov", "~/Downloads/later.mov"),
    ] {
        let target = format!(r#"role:link "{label}""#);
        assert!(
            ui.app.find(&target).is_some(),
            "Missing {label}, {:?}, {}",
            ui.app.error(),
            ui.app.tree()
        );
        ui.app.click(&target);
        ui.app.frames(18);
        assert_eq!(
            *events.borrow(),
            vec![json!({"target":{"chat":"session_1","device":token},"path":path,"action":"open"})]
        );
        events.borrow_mut().clear();
        let bounds = ui.app.bounds(&target);
        zgx_script::driver::right_click_at(&mut ui.app.ui, zgx_script::driver::middle(bounds));
        ui.app.frames(16);
        let reveal = r#"role:menuitem "Show in Finder""#;
        assert!(ui.app.find(reveal).is_some(), "{}", ui.app.tree());
        if label == "710-vertical.mp4" {
            ui.capture("transcript-document-menu");
        }
        ui.app.click(reveal);
        ui.app.frames(18);
        assert_eq!(
            *events.borrow(),
            vec![
                json!({"target":{"chat":"session_1","device":token},"path":path,"action":"reveal"})
            ]
        );
        events.borrow_mut().clear();
    }
    assert_eq!(ui.app.error(), None);
}

#[test]
fn transcript_document_missing_file_reports_failure_without_launching() {
    let (_tmp, _peer, mut ui, _) = checkout();
    let links =
        json!([{"role":"assistant","id":"missing","text":"[Missing movie](missing-file-710.mp4)"}]);
    ui.app
        .host
        .shared("chat.messages", Lua::Nil)
        .set(Lua::from_json(&links.to_string()).unwrap());
    ui.app.frames(28);
    ui.app.click(r#"role:link "Missing movie""#);
    assert!(
        ui.app
            .wait_until(|a| a.tree().contains("File not found or unavailable")),
        "{:?} {}",
        ui.app.error(),
        ui.app.tree()
    );
    assert_eq!(ui.app.error(), None);
}
