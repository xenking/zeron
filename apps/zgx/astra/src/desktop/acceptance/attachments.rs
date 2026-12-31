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

pub(super) fn editor_attachment(ui: &mut Window, text: &str, file: &str) {
    let node = ui.app.find("#draft").unwrap();
    let el = ui.app.ui.editor(node).unwrap();
    let editor = el.editor.borrow();
    let [item] = editor.atoms() else {
        panic!("Expected one inline file")
    };
    let value = editor.text();
    assert_eq!(&value[..item.range.start], text);
    assert_eq!(item.range.end, value.len());
    let marks: Value = serde_json::from_str(
        &ui.app
            .host
            .shared("chat.composer.atoms", Lua::Nil)
            .get()
            .to_json(),
    )
    .unwrap();
    assert_eq!(marks[0]["data"]["file_icon"], file);
    let d = ui.desk.borrow();
    assert_eq!(super::super::media::plain(&d.tab().draft), text);
    assert_eq!(
        super::super::media::wire(&d.tab().draft).unwrap().1,
        d.tab().draft.files
    );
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
    ui.app.frames(20);
    ui.capture("17-pasted-files");
    use zgx::input::{InputEvent, PointerButton};
    let room = ui.app.bounds("#shell-page-room");
    let bounds = ui.app.bounds("#draft");
    // The preceding file chip changes width with font metrics. Click the
    // image that was pasted, even if it wrapped to a different line.
    let node = ui.app.find("#draft").unwrap();
    let draft = ui.app.ui.editor(node).unwrap();
    let atoms = draft.atoms();
    assert_eq!(atoms.len(), staged.len());
    let image_rect = draft.range_boxes(atoms[1].range.clone())[0];
    let (x, y) = zgx_script::driver::middle(image_rect);
    assert_eq!(draft.atom_at(x, y).unwrap().0.id, atoms[1].id);
    let button = PointerButton::Primary;
    ui.app.ui.dispatch(InputEvent::PointerMove { x, y });
    ui.app.frames(2);
    ui.app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    ui.app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    ui.app.frames(42);
    assert!(
        ui.app.find("#media-preview").is_some(),
        "no preview: {:?} {:?}",
        ui.app.error(),
        ui.app.host.shared("astra.panel", Lua::Nil).get().to_json()
    );
    assert!(ui.app.tree().contains("Pasted image.png"));
    ui.settle(|d| !d.image_names.is_empty());
    assert_eq!(ui.app.bounds("#shell-page-room"), room);
    assert_eq!(ui.app.bounds("#draft"), bounds);
    assert!(ui.app.bounds("#media-overlay").x < bounds.x + bounds.width);
    ui.capture("17-inline-preview");
    let wide = ui.app.bounds("#preview-viewport").width;
    ui.app.hover("#preview-resize");
    ui.app.frames(10);
    assert!(ui.app.find("#preview-resize-grip").is_some());
    ui.capture("17-inline-edge");
    let (x, y) = zgx_script::driver::middle(ui.app.bounds("#preview-resize"));
    ui.app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    ui.app
        .ui
        .dispatch(InputEvent::PointerMove { x: x + 120., y });
    ui.app.frames(4);
    ui.app.ui.dispatch(InputEvent::PointerUp {
        x: x + 120.,
        y,
        button,
    });
    ui.app.frames(38);
    assert!(ui.app.bounds("#preview-viewport").width < wide - 80.);
    let view = ui.app.bounds("#preview-viewport");
    let img = ui.app.bounds("#preview-fit");
    assert!(
        img.width > 150. && img.x >= view.x - 1. && img.x + img.width <= view.x + view.width + 1.
    );
    assert_eq!(ui.app.bounds("#shell-page-room"), room);
    assert_eq!(ui.app.bounds("#draft"), bounds);
    ui.capture("17-inline-narrow");
    ui.app.click("#preview-fit");
    ui.app.frames(16);
    ui.app.click(r#"role:button "Fit""#);
    ui.app.frames(12);
    assert!(ui.app.find("#preview-fit").is_some());
    assert!(ui.app.tree().contains("Pasted image.png"));
    ui.app.click(r#"role:button "Next attachment""#);
    ui.settle(|d| d.image_names.len() == 2);
    ui.app.frames(16);
    assert!(ui.app.tree().contains("sample.PNG"));
    ui.app.click(r#"role:button "Previous attachment""#);
    ui.app.frames(14);
    ui.app.click(r#"role:button "Previous attachment""#);
    assert!(ui.app.wait_until(|app| app.tree().contains("7 bytes")));
    assert_eq!(ui.app.error(), None);
    ui.capture("17-binary-fallback");
    ui.app.click(r#"role:button "Next attachment""#);
    ui.app.frames(16);
    ui.app.click(r#"role:button "Remove Pasted image.png""#);
    ui.app.frames(36);
    assert_eq!(
        super::super::media::wire(&ui.desk.borrow().tab().draft)
            .unwrap()
            .1,
        vec![staged[0].clone(), staged[2].clone()]
    );
    ui.app.keys("cmd+z");
    ui.app.frames(16);
    assert_eq!(
        super::super::media::wire(&ui.desk.borrow().tab().draft)
            .unwrap()
            .1,
        staged
    );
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
    assert_eq!(
        prompt.content,
        "Check these files[#file 1][#image 1][#image 2]"
    );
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
fn inline_media_follows_the_utf8_selection_and_sends_the_visible_order() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let root = dir.path();
    let (_peer, _) = peer(
        "harness_fixture.py",
        &[
            "--socket",
            root.join("api.sock").to_str().unwrap(),
            "--attachments",
        ],
    );
    let mut ui = window(root);
    let left = "Compare \u{1f30e} ";
    let middle = " with ";
    let right = " in the release report.";
    ui.app.fill("#draft", &format!("{left}A{middle}B{right}"));
    let clipboard = ui.app.desktop.clone().unwrap();
    let node = ui.app.find("#draft").unwrap();
    let editor = ui.app.ui.editor(node).unwrap();
    let b = left.len() + 1 + middle.len();
    editor.set_selection(b + 1, b);
    clipboard.copy_image(52, 32, [20, 151, 241, 255].repeat(52 * 32));
    ui.app.ui.paste_into(&editor, None);
    ui.settle(|d| d.tab().draft.files.len() == 1);
    ui.app.frames(12);
    editor.set_selection(left.len(), left.len() + 1);
    clipboard.copy_image(52, 32, [238, 89, 72, 255].repeat(52 * 32));
    ui.app.ui.paste_into(&editor, None);
    ui.settle(|d| d.tab().draft.files.len() == 2);
    ui.app.frames(36);
    assert_eq!(editor.editor.borrow().atoms().len(), 2);
    assert_eq!(
        editor.editor.borrow().text(),
        format!("{left}\u{fffc}{middle}\u{fffc}{right}")
    );
    let caret = left.len() + '\u{fffc}'.len_utf8();
    assert_eq!(editor.selection(), (caret, caret));
    ui.app
        .ui
        .dispatch(zgx::input::InputEvent::Text(" here".into()));
    ui.app.frames(5);
    let paths = ui.desk.borrow().tab().draft.files.clone();
    let expected = format!("{left}[#image 1] here{middle}[#image 2]{right}");
    ui.settle(|d| super::super::media::wire(&d.tab().draft).unwrap().0 == expected);
    let mut rendered = 0;
    for _ in 0..80 {
        ui.app.frames(3);
        let atoms = ui.app.host.shared("chat.composer.atoms", Lua::Nil).get();
        let list: Value = serde_json::from_str(&atoms.to_json()).unwrap();
        rendered = list
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| {
                a["style"]["svg"]["code"]
                    .as_str()
                    .is_some_and(|c| c.contains("data:image/png;base64,"))
            })
            .count();
        if rendered == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(rendered, 2);
    // Finishing a thumbnail is a style update. It must not write an old
    // draft back over the next paste or start another persistence timer.
    ui.settle(|d| d.tab().edited.is_none());
    let marks = ui.app.host.shared("chat.composer.atoms", Lua::Nil);
    let mut restyled: Value = serde_json::from_str(&marks.get().to_json()).unwrap();
    restyled[0]["style"]["svg"]["width"] = json!(5.11);
    marks.set(Lua::from_json(&restyled.to_string()).unwrap());
    ui.app.frames(6);
    assert!(
        ui.desk.borrow().tab().edited.is_none(),
        "A restyle emitted a draft write"
    );
    ui.capture("inline-selection");
    drop(ui);
    let mut ui = window(root);
    ui.app.frames(28);
    let current = super::super::media::wire(&ui.desk.borrow().tab().draft).unwrap();
    assert_eq!(current.0, expected);
    assert_eq!(current.1, [paths[1].clone(), paths[0].clone()]);
    let bytes = current
        .1
        .iter()
        .map(|p| ("image/png".into(), STANDARD.encode(fs::read(p).unwrap())))
        .collect::<Vec<_>>();
    ui.app.click("#send");
    ui.settle(|d| d.tab().harness.view.queue.len() == 1 && d.tab().draft.files.is_empty());
    let client = ui.desk.borrow().tab().harness.client().unwrap();
    let prompts = client.get_queued_prompts("session_1").unwrap();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].content, expected);
    assert_eq!(prompts[0].images, bytes);
}

#[test]
fn offline_draft_image_keeps_its_pixels_after_restart_until_removed() {
    let dir = tempfile::tempdir().unwrap();
    let open = || {
        let desk = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
        Window::make(desk, true)
    };
    let pixels = [20, 151, 241, 255].repeat(52 * 32);
    {
        let mut ui = open();
        let node = ui.app.find("#draft").unwrap();
        let editor = ui.app.ui.editor(node).unwrap();
        ui.app
            .desktop
            .as_ref()
            .unwrap()
            .copy_image(52, 32, pixels.clone());
        ui.app.ui.paste_into(&editor, None);
        ui.settle(|d| d.tab().draft.files.len() == 1);
    }
    let mut ui = open();
    ui.app.frames(36);
    let key = {
        let d = ui.desk.borrow();
        let t = d.tab();
        assert!(!t.harness.view.online);
        format!(
            "{}-{}",
            t.token(),
            super::super::media::marker(&t.draft.files[0])
        )
    };
    let mut chip = ui.app.bounds("#draft");
    chip.width = 68.;
    chip.height = 44.;
    zgx_script::driver::click_at(&mut ui.app.ui, chip);
    assert!(ui.app.wait_until(|app| app.find("#preview-fit").is_some()));
    for _ in 0..3 {
        ui.settle(|_| true);
        assert_eq!(ui.app.host.hosted_image(&key).unwrap().pixels(), pixels);
    }
    ui.capture("draft-preview-offline");
    ui.app.keys("Escape");
    ui.app.frames(20);
    assert!(ui.app.find("#preview-fit").is_none());
    assert!(ui.app.host.hosted_image(&key).is_none());
    assert!(ui.desk.borrow().image_names.is_empty());
    assert_eq!(ui.desk.borrow().tab().draft.files.len(), 1);
    zgx_script::driver::click_at(&mut ui.app.ui, chip);
    assert!(ui.app.wait_until(|app| app.find("#preview-fit").is_some()));
    assert_eq!(ui.app.host.hosted_image(&key).unwrap().pixels(), pixels);
    ui.app.click(r#"role:button "Remove Pasted image.png""#);
    ui.settle(|d| !d.tab().draft.text.contains("[#draft-"));
    assert!(ui.app.host.hosted_image(&key).is_none());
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
    assert!(ui.app.wait_until(|a| a.find("#preview-fit").is_some()));
    ui.app.frames(24);
    ui.capture("18-history-preview");
    {
        let mut desk = ui.desk.borrow_mut();
        let token = desk.tab().token();
        desk.act(json!({"token":token,"op":"disconnect"})).unwrap();
    }
    ui.settle(|d| !d.tab().harness.view.online);
    ui.app.frames(30);
    assert!(ui.app.find("#media-preview").is_none());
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

#[test]
fn history_image_receipts_place_inline_and_viewed_items_in_visual_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(dir.path().join("test")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    let tab = &mut desk.tabs[0];
    tab.target = Some("photos".into());
    tab.harness.view.session_id = tab.target.clone();
    tab.harness.view.online = true;
    let mut ui = Window::make(desk, true);
    let mut state = ui.desk.borrow().state();
    let publish = |ui: &mut Window, state: &Value| {
        ui.app
            .host
            .shared("astra", Lua::Nil)
            .set(Lua::from_json(&state.to_string()).unwrap());
        ui.app.frames(35);
        assert_eq!(ui.app.error(), None);
    };
    for (key, rgb) in [("a", [66, 117, 205, 255]), ("b", [74, 154, 128, 255])] {
        let image = zgx::image::ImageData::new(3, 2, rgb.repeat(6)).unwrap();
        ui.app.host.image(key, Some(std::sync::Arc::new(image)));
    }
    let reads = Rc::new(RefCell::new(Vec::new()));
    let calls = reads.clone();
    ui.app.host.async_action("astra.history_image", move |arg| {
        let args: Value = serde_json::from_str(&arg.to_json()).unwrap();
        let src = args["src"].as_str().unwrap();
        calls.borrow_mut().push(src.to_owned());
        let uri = match src {
            "jcode:a" => "host:a",
            "jcode:b" => "host:b",
            _ => panic!("unexpected image"),
        };
        async move { Ok(Lua::record([("src", Lua::from(uri))])) }
    });
    state["j"]["rows"] = json!([
        {"role":"user","id":"u","text":"Compare [#image 7] with [#image 4]."},
        {"role":"assistant","id":"r","text":"Both images are available."}
    ]);
    publish(&mut ui, &state);
    assert!(reads.borrow().is_empty());
    state["j"]["rows"][0]["images"] = json!([
        {"name":"A.png","src":"jcode:a","ordinal":4},
        {"name":"B.png","src":"jcode:b","ordinal":7}
    ]);
    state["j"]["rows"][1]["images"] = json!([
        {"name":"Before.png","src":"jcode:a","ordinal":1,"tool":true},
        {"name":"After.png","src":"jcode:b","ordinal":2,"tool":true}
    ]);
    publish(&mut ui, &state);
    ui.capture("18-history-inline");
    let gallery = r#"role:button "Viewed 2 images""#;
    let first = r#"role:button "Open B.png""#;
    let second = r#"role:button "Open A.png""#;
    let viewed = r#"role:button "Open Before.png""#;
    assert!(ui.app.find(gallery).is_some(), "{}", ui.app.tree());
    let a = ui.app.bounds(first);
    let b = ui.app.bounds(second);
    assert!(a.x + a.width < b.x && a.y == b.y, "{a:?} {b:?}");
    assert!(!ui.app.tree().contains("[#image "));
    assert_eq!(ui.app.tree().matches("Open A.png").count(), 1);
    ui.app.click(first);
    ui.app.frames(30);
    assert!(ui.app.find("#preview-fit").is_some());
    assert_eq!(reads.borrow().last().unwrap(), "jcode:b");
    ui.app.click(r#"role:button "Next attachment""#);
    ui.app.frames(30);
    assert_eq!(reads.borrow().last().unwrap(), "jcode:a");
    ui.app.click(r#"role:button "Close preview""#);
    ui.app.frames(30);
    ui.app.click(gallery);
    ui.app.frames(24);
    assert!(ui.app.find(viewed).is_none());
    ui.app.click(gallery);
    ui.app.frames(24);
    ui.app.click(viewed);
    ui.app.frames(30);
    assert!(ui.app.find("#preview-fit").is_some());
    ui.capture("18-history-viewed");
    ui.app.click(r#"role:button "Close preview""#);
    let size = ui.app.ui.runtime.signal((760., 846.));
    ui.app.host.window_size(size);
    ui.app.ui.scene.borrow_mut().resize(760., 846.);
    ui.app.frames(40);
    crate::ui_tests::capture(&mut ui.app, "18-history-narrow", 760, 846);
    assert!(ui.app.bounds(second).x + ui.app.bounds(second).width <= 760.);
    // Repeating a marker links the same image. Without a marker A stays at
    // the end. Collapsing tool output must leave generated images visible.
    let rows = &mut state["j"]["rows"];
    rows[0]["id"] = json!("mixed");
    rows[0]["text"] = json!("Check [#image 7] then compare [#image 7] with the last screenshot.");
    rows[1]["images"][1]["tool"] = json!(false);
    publish(&mut ui, &state);
    assert!(ui.app.find(r#"role:button "Show B.png""#).is_some());
    assert_eq!(ui.app.tree().matches("Open B.png").count(), 1);
    assert!(ui.app.find(second).is_some());
    ui.app.click(r#"role:button "Viewed 1 image""#);
    ui.app.frames(24);
    assert!(ui.app.find(viewed).is_none());
    assert!(ui.app.find(r#"role:button "Open After.png""#).is_some());
    crate::ui_tests::capture(&mut ui.app, "18-history-mixed", 760, 846);
    assert_eq!(ui.app.error(), None);
}

#[test]
fn history_file_names_open_only_the_bound_journal_entry_on_click() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = Desktop::new(Store::open(dir.path().join("test")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    let tab = &mut desk.tabs[0];
    tab.target = Some("journal".into());
    tab.harness.view.session_id = tab.target.clone();
    tab.harness.view.online = true;
    let mut ui = Window::make(desk, true);
    let mut state = ui.desk.borrow().state();
    let token = state["token"].clone();
    let reads = Rc::new(RefCell::new(Vec::new()));
    let calls = reads.clone();
    ui.app.host.async_action("astra.history_file", move |arg| {
        let args: Value = serde_json::from_str(&arg.to_json()).unwrap();
        let src = args["src"].as_str().unwrap();
        let thumbnail = args["thumbnail"] == true;
        assert_eq!(args, json!({"src":src, "session":"journal", "token":token, "thumbnail":thumbnail}));
        let preview = match (src, thumbnail) {
            ("journal:a", false) => ("text", "First version"),
            ("journal:b", false) => ("text", "Second version"),
            ("journal:c", false) => ("text", "Reviewed version"),
            ("journal:d", true) => ("svg", r##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="18"><rect width="28" height="18" fill="#4275cd"/></svg>"##),
            ("journal:d", false) => ("src", "host:photo"),
            _ => panic!("unbound file"),
        };
        if !thumbnail { calls.borrow_mut().push(src.to_owned()); }
        async move { Ok(Lua::record([(preview.0, Lua::from(preview.1))])) }
    });
    let image = zgx::image::ImageData::new(3, 2, [66, 117, 205, 255].repeat(6)).unwrap();
    ui.app.host.image("photo", Some(std::sync::Arc::new(image)));
    ui.app.host.async_action("astra.history_image", |_| async {
        Ok(Lua::record([("src", Lua::from("host:photo"))]))
    });
    let publish = |ui: &mut Window, state: &Value| {
        ui.app
            .host
            .shared("astra", Lua::Nil)
            .set(Lua::from_json(&state.to_string()).unwrap());
        ui.app.frames(35);
        assert_eq!(ui.app.error(), None);
    };
    state["j"]["rows"] = json!([
        {"role":"user","id":"u","text":"Compare [#file 2] with [#image 1] and [#file 1]."},
        {"role":"assistant","id":"a","text":"I prepared [#file 1] for review."}
    ]);
    publish(&mut ui, &state);
    let first = r#"role:button "Open notes.txt""#;
    let photo = r#"role:button "Open photo.png""#;
    let other = r#"role:button "Open original.md""#;
    let reply = r#"role:button "Open result.md""#;
    assert!(ui.app.find(first).is_none());
    state["j"]["rows"][0]["detail"]["files"] = json!([
        {"name":"original.md","src":"journal:a","ordinal":1,"kind":"file"},
        {"name":"notes.txt","src":"journal:b","ordinal":2,"kind":"file"},
        {"name":"unavailable.pdf","ordinal":3,"kind":"file"}
    ]);
    state["j"]["rows"][0]["images"] = json!([{"name":"photo.png","src":"jcode:photo","ordinal":1}]);
    state["j"]["rows"][1]["detail"]["files"] =
        json!([{"name":"result.md","src":"journal:c","ordinal":1,"kind":"file"}]);
    state["j"]["rows"].as_array_mut().unwrap().push(json!({
        "role":"tool","id":"reply","text":"Answered\nKeep [diagram.png]",
        "detail":{"name":"ask","complete":true,"ask":{"answer":"Keep"},
            "files":[{"name":"diagram.png","src":"journal:d","ordinal":1,"kind":"image"}]}
    }));
    publish(&mut ui, &state);
    assert!(reads.borrow().is_empty());
    let tree = ui.app.tree();
    assert!(!tree.contains("[#file ") && !tree.contains("journal:"));
    assert!(tree.contains("unavailable.pdf"));
    assert!(
        ui.app
            .find(r#"role:button "Open unavailable.pdf""#)
            .is_none()
    );
    assert_eq!(tree.matches("Open result.md").count(), 1);
    let a = ui.app.bounds(first);
    let b = ui.app.bounds(photo);
    let c = ui.app.bounds(other);
    assert!(
        a.x + a.width < b.x && b.x + b.width < c.x,
        "{a:?} {b:?} {c:?}"
    );
    ui.app.click(first);
    ui.app.frames(24);
    assert!(ui.app.tree().contains("Second version"));
    let initial = ui.app.bounds("#media-overlay").width;
    let edge = ui.app.target("#preview-resize").unwrap();
    assert!(ui.app.ui.input.focus(&ui.app.ui.scene, Some(edge)));
    ui.app.keys("shift+ArrowRight");
    ui.app.frames(20);
    let chosen = ui.app.bounds("#media-overlay").width;
    assert!((chosen - initial + 48.).abs() <= 1.);
    ui.capture("19-journal-file");
    for _ in 0..2 {
        ui.app.click(r#"role:button "Next attachment""#);
        ui.app.frames(24);
    }
    assert!(ui.app.tree().contains("First version"));
    ui.app.click(r#"role:button "Close preview""#);
    ui.app.frames(24);
    ui.app.click(reply);
    ui.app.frames(24);
    assert!(ui.app.tree().contains("Reviewed version"));
    ui.app.click(r#"role:button "Close preview""#);
    ui.app.frames(24);
    assert!(ui.app.find("#tool-result-reply").is_none());
    assert!(ui.app.find("#decision-history-reply").is_some());
    assert!(ui.app.texts().iter().any(|t| t == "Keep"));
    ui.app.click(r#"role:button "Open diagram.png""#);
    ui.app.frames(24);
    assert!(ui.app.find("#preview-fit").is_some());
    assert_eq!(ui.app.bounds("#media-overlay").width, chosen);
    ui.capture("19-journal-answer");
    assert_eq!(
        &*reads.borrow(),
        &["journal:b", "journal:a", "journal:c", "journal:d"]
    );
    state["j"]["session_id"] = json!("different");
    state["j"]["rows"] = json!([]);
    publish(&mut ui, &state);
    assert!(ui.app.find("#preview-viewport").is_none());
    state["j"]["rows"] = json!([{"role":"system","id":"files","text":"Included [#file 1] and [#file 1].",
        "detail":{"files":[{"name":"notes.txt","ordinal":1,"kind":"file"},
             {"name":"Very long unclickable document name meant to wrap tightly inside the panel.txt",
              "ordinal":2,"kind":"file"}]}}]);
    let size = ui.app.ui.runtime.signal((740., 846.));
    ui.app.host.window_size(size);
    ui.app.ui.scene.borrow_mut().resize(740., 846.);
    publish(&mut ui, &state);
    assert!(ui.app.find(first).is_none());
    assert!(!ui.app.tree().contains("[#file "));
    assert_eq!(reads.borrow().len(), 4);
    crate::ui_tests::capture(&mut ui.app, "19-journal-narrow", 740, 846);
}
