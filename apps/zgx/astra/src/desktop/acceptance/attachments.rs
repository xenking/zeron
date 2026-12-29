//! Real composer, FakeDesktop clipboard and an isolated Harness SDK peer.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{fs, path::Path};

pub(super) fn window(root: &Path) -> Window {
    let mut desk = Desktop::new(Store::open(root.join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desk.hosts[0].profile = Profile::Local {
        socket: root.join("api.sock"),
    };
    desk.tabs[0].host = desk.hosts[0].clone();
    let mut ui = Window::make(desk, true);
    ui.app.click("#connect");
    ui.settle(|d| !d.tab().harness.view.catalog.is_empty());
    continuity::select(&mut ui, "session_1");
    ui.settle(|d| d.tab().harness.view.running && !d.rig.is_checking("fixture-host"));
    ui
}

#[test]
fn native_paste_drop_preview_undo_and_queued_bytes_survive_reopen() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let root = dir.path();
    let socket = root.join("api.sock");
    let (_peer, _) = peer(
        "harness_fixture.py",
        &["--socket", socket.to_str().unwrap(), "--attachments"],
    );
    let mut ui = window(root);
    ui.app.fill("#draft", "Check these files");
    let clipboard = ui.app.desktop.clone().unwrap();
    let node = ui.app.find("#draft").unwrap();
    let editor = ui.app.ui.editor(node).unwrap();

    // Drive the same editor paste hook as the native Cmd+V handler. Finder
    // supplies a text representation too. It must not enter the message.
    let file = root.join("notes.bin");
    let bytes = b"\0notes\xff";
    fs::write(&file, bytes).unwrap();
    clipboard.copy_files(vec![file.clone()]);
    ui.app.ui.paste_into(&editor, Some("notes.bin"));
    ui.settle(|d| d.tab().draft.files.len() == 1);
    fs::remove_file(file).unwrap();

    clipboard.copy_files(vec![]);
    let rgba = [19, 115, 239, 255, 21, 180, 74, 255];
    clipboard.copy_image(2, 1, rgba.to_vec());
    ui.app.ui.paste_into(&editor, None);
    ui.settle(|d| d.tab().draft.files.len() == 2);
    let image = fs::read(&ui.desk.borrow().tab().draft.files[1]).unwrap();
    let decoded = zgx_gpu::assets::decode_image(&image).unwrap();
    assert_eq!(decoded.pixels(), rgba);

    let dropped = root.join("sample.PNG");
    let mut original = Vec::new();
    {
        let mut png = png::Encoder::new(&mut original, 1, 1);
        png.set_color(png::ColorType::Rgb);
        let mut writer = png.write_header().unwrap();
        writer.write_image_data(&[249, 165, 38]).unwrap();
        writer.finish().unwrap();
    }
    fs::write(&dropped, &original).unwrap();
    let rect = ui.app.bounds("#draft");
    ui.app.ui.dispatch(zgx::input::InputEvent::FilesDrop {
        x: rect.x + 8.,
        y: rect.y + 8.,
        paths: vec![dropped.clone()].into(),
    });
    ui.settle(|d| d.tab().draft.files.len() == 3);
    fs::remove_file(dropped).unwrap();
    let staged = ui.desk.borrow().tab().draft.files.clone();
    assert_eq!(fs::read(&staged[0]).unwrap(), bytes);
    assert_eq!(fs::read(&staged[2]).unwrap(), original);
    drop(ui);

    let mut ui = window(root);
    assert_eq!(ui.desk.borrow().tab().draft.files, staged);
    let cargo = ui.app.host.shared("chat.composer.cargo", Lua::Nil).get();
    let items: Value = serde_json::from_str(&cargo.to_json()).unwrap();
    assert_eq!(items[0]["kind"], "file");
    for i in [1, 2] {
        assert_eq!(items[i]["kind"], "image");
        assert_eq!(items[i]["src"], json!(staged[i]));
    }
    ui.capture("17-pasted-files");
    ui.app.click(r#"role:button "Pasted image.png""#);
    ui.app.frames(16);
    assert!(ui.app.tree().contains("Image Pasted image.png"));
    ui.app.keys("escape");
    ui.app.frames(20);
    ui.app.hover(r#"role:button "Pasted image.png""#);
    ui.app.frames(12);
    ui.app.click(r#"role:button "Remove Pasted image.png""#);
    ui.settle(|d| d.tab().draft.files.len() == 2 && d.tab().removed.is_some());
    ui.app.frames(16);
    ui.app.click(r#"role:button "Open Alerts""#);
    ui.app.frames(20);
    ui.app.click(r#"role:button "Undo""#);
    assert_eq!(ui.desk.borrow().tab().draft.files, staged);
    ui.settle(|d| d.tab().draft.files == staged);
    ui.app.frames(24);
    ui.app.click("#send");
    ui.settle(|d| {
        let t = d.tab();
        assert!(t.harness.view.error.is_none(), "{:?}", t.harness.view.error);
        t.harness.view.queue.len() == 1 && t.draft.files.is_empty()
    });
    drop(ui);
    assert!(staged.iter().all(|path| !path.exists()));

    let ui = window(root);
    let client = ui.desk.borrow().tab().harness.client().unwrap();
    let queue = client.get_queued_prompts("session_1").unwrap();
    assert_eq!(queue.len(), 1);
    let prompt = &queue[0];
    assert_eq!(prompt.content, "Check these files");
    assert_eq!(
        prompt.images,
        [
            ("image/png".into(), STANDARD.encode(image)),
            ("image/png".into(), STANDARD.encode(original)),
        ]
    );
    let [
        jcode_sdk::api::Attachment::File {
            name,
            data: Some(data),
            path: None,
            ..
        },
    ] = prompt.attachments.as_slice()
    else {
        panic!("Expected one inline file")
    };
    assert_eq!(name, "notes.bin");
    assert_eq!(*data, STANDARD.encode(bytes));
}

#[test]
fn invalid_drop_rolls_back_the_batch_and_offline_undo_stays_available() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("notes.txt");
    let link = root.join("alias");
    fs::write(&file, b"private copy").unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let mut desk = Desktop::new(Store::open(root.join("profile")).unwrap()).unwrap();
    let token = desk.tab().token();
    let attach = |paths: Vec<&PathBuf>| json!({"op":"attach","token":token,"arg":{"paths":paths}});
    assert!(desk.act(attach(vec![&file, &link])).is_err());
    assert!(desk.tab().draft.files.is_empty());
    assert!(fs::read_dir(root.join("profile")).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("upload-")
    }));
    desk.act(attach(vec![&file])).unwrap();
    let staged = desk.tab().draft.files.clone();
    desk.act(json!({"token":token,"op":"remove_file","arg":{"path":staged[0]}}))
        .unwrap();
    let mut ui = Window::make(desk, true);
    ui.app.frames(20);
    ui.app.click(r#"role:button "Open Alerts""#);
    ui.app.frames(20);
    ui.app.click(r#"role:button "Undo""#);
    assert_eq!(ui.desk.borrow().tab().draft.files, staged);
}

#[test]
fn history_image_is_loaded_for_the_right_prompt_and_forgotten_on_disconnect() {
    let mut original = Vec::new();
    {
        let mut png = png::Encoder::new(&mut original, 3, 2);
        png.set_color(png::ColorType::Rgb);
        let mut writer = png.write_header().unwrap();
        writer.write_image_data(&[40, 105, 219].repeat(6)).unwrap();
        writer.finish().unwrap();
    }
    let encoded = STANDARD.encode(original);
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let root = dir.path();
    let socket = root.join("api.sock");
    let (_peer, _) = peer(
        "harness_fixture.py",
        &[
            "--socket",
            socket.to_str().unwrap(),
            "--history-image",
            &encoded,
        ],
    );
    let mut ui = window(root);
    let key = {
        let desk = ui.desk.borrow();
        let rows = &desk.tab().harness.view.rows;
        assert!(rows[0].images.is_empty());
        assert_eq!(rows[2].id, "row:3");
        assert_eq!(rows[2].images.len(), 1);
        // Raw image data and server image IDs stay out of projected metadata.
        let state = desk.state().to_string();
        assert!(!state.contains(&encoded) && !state.contains("jcode-lazy:"));
        format!("{}-{}", desk.tab().token(), rows[2].images[0].src)
    };
    let pictures = |app: &TestApp| {
        app.host
            .states()
            .into_iter()
            .find(|(key, _)| key.ends_with("::reply_images"))
            .map(|(_, v)| v.to_json())
            .unwrap_or_default()
    };
    assert!(
        ui.app.wait_until(|app| pictures(app).contains(&key)),
        "{} {:?} {}",
        pictures(&ui.app),
        ui.app.error(),
        ui.app.tree()
    );
    let image = ui.app.host.hosted_image(&key).unwrap();
    assert_eq!(image.pixels(), &[40, 105, 219, 255].repeat(6));
    // The display filter must leave the source page and image handles intact.
    assert!(!ui.desk.borrow().tab().harness.view.clean);
    for _ in 0..2 {
        assert!(ui.app.host.run_command("clean"));
        ui.app.frames(12);
        let desk = ui.desk.borrow();
        assert!(!desk.tab().harness.view.clean);
        let rows = &desk.tab().harness.view.rows;
        assert!(rows[0].images.is_empty());
        assert_eq!(rows[2].images.len(), 1);
        assert_eq!(
            format!("{}-{}", desk.tab().token(), rows[2].images[0].src),
            key
        );
        assert_eq!(
            ui.app.host.hosted_image(&key).unwrap().pixels(),
            image.pixels()
        );
    }
    ui.capture("18-history-image");
    ui.app.click(r#"role:button "Open Sketch.png""#);
    ui.app.frames(24);
    assert!(ui.app.tree().contains("Image Sketch.png"));
    {
        let mut desk = ui.desk.borrow_mut();
        let token = desk.tab().token();
        desk.act(json!({"token":token,"op":"disconnect"})).unwrap();
    }
    ui.settle(|d| !d.tab().harness.view.online);
    ui.app.frames(30);
    assert!(!ui.app.tree().contains("Sketch.png"));
    assert!(!pictures(&ui.app).contains(&key));
    assert!(ui.app.host.hosted_image(&key).is_none());
    assert!(fs::read_dir(root.join("profile")).unwrap().all(|e| {
        !e.unwrap()
            .path()
            .extension()
            .is_some_and(|ext| ext == "png")
    }));
}
