//! A second SDK client opens a question without running a model. Only the
//! clipboard and drag source are simulated. The daemon and bridge are real.
use super::*;
use jcode_sdk::{ApiEvent, ApiRequest, ConnectOptions, JcodeClient, UnixTransport, api};
use std::{env, fs, path::Path};
use zgx::input::{InputEvent, PointerButton};

const SESSION: &str = "session_reply_files_0001";
const DRAFT: &str = "Keep this in the composer";
const LEFT: &str = "Check \u{1f30e} ";
const MID: &str = " with ";
const RIGHT: &str = " before release.";
const NOTE: &[u8] = b"Release notes\n";
const FIELD: &str = "#ask-other-1";

fn window(base: &Path) -> Window {
    let mut desk = Desktop::new(Store::open(base.join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desk.hosts[0].profile = Profile::Local {
        socket: base.join("runtime/verified.sock"),
    };
    desk.select(desk.hosts[0].clone(), Some(SESSION.into()), false, true)
        .unwrap();
    let mut w = Window::make(desk, true);
    w.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        v.online && v.session_id.as_deref() == Some(SESSION)
    });
    let client = w.desk.borrow().tab().harness.client().unwrap();
    let pid = |key| env::var(key).unwrap().parse::<u32>().unwrap();
    assert_eq!(
        client.runtime_identity.as_ref().unwrap().pid,
        pid("ASTRA_API_PID")
    );
    assert_eq!(
        client.local_session_daemon().unwrap().0,
        pid("ASTRA_DAEMON_PID")
    );
    assert!(client.supports(api::REPLY_ATTACHMENTS_CAPABILITY));
    w.app.frames(12);
    w
}

fn open(client: &JcodeClient) -> String {
    let request = ApiRequest::OpenClientAsk {
        session_id: SESSION.into(),
        opened_by: api::AskOpener {
            client: "Test reviewer".into(),
            key: "files".into(),
        },
        questions: vec![api::AskQuestion {
            question: "Which release should we review?".into(),
            header: None,
            options: ["Current", "Previous"]
                .into_iter()
                .map(|label| api::AskOption {
                    label: label.into(),
                    description: None,
                })
                .collect(),
            multi_select: false,
            allow_other: true,
            approval: None,
        }],
        body: None,
    };
    let reply = client.request(request).unwrap();
    let ApiEvent::ClientAskState {
        request_id,
        created: true,
        ..
    } = reply.event
    else {
        panic!("Ask not opened: {:?}", reply.event)
    };
    request_id
}

fn preview(w: &mut Window) {
    // The first atom is a thumbnail, centred after the UTF-8 prefix.
    let card = w.app.bounds("#ask-card");
    let b = w.app.bounds(FIELD);
    assert!(b.height >= 40., "Inline image clipped {b:?}");
    let (x, y) = (b.x + 81., b.y + 22.);
    let button = PointerButton::Primary;
    w.app.ui.dispatch(InputEvent::PointerMove { x, y });
    w.app.frames(2);
    w.app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    w.app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    w.app.frames(42);
    assert!(
        w.app.find("#media-preview").is_some(),
        "No preview {:?}",
        w.app.error()
    );
    w.settle(|d| !d.image_names.is_empty());
    assert_eq!(w.app.bounds("#ask-card"), card);
    assert_eq!(w.app.bounds(FIELD), b);
    w.capture("ask-files-preview");
    let app = &mut w.app;
    app.ui.scene.borrow_mut().resize(820., 750.);
    app.frames(60);
    let before_drag = app.bounds(FIELD);
    let initial = app.bounds("#preview-fit").width;
    app.hover("#preview-resize");
    app.frames(5);
    assert!(app.find("#preview-resize-grip").is_some());
    crate::ui_tests::capture(app, "ask-files-preview-820", 820, 750);
    let (x, y) = zgx_script::driver::middle(app.bounds("#preview-resize"));
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.ui.dispatch(InputEvent::PointerMove { x: x + 104., y });
    app.frames(3);
    app.ui.dispatch(InputEvent::PointerUp {
        x: x + 104.,
        y,
        button,
    });
    app.frames(40);
    let fit = app.bounds("#preview-fit");
    let field = app.bounds(FIELD);
    assert!(fit.width < initial - 55. && field.x + field.width > fit.x);
    assert_eq!(field, before_drag);
    crate::ui_tests::capture(app, "ask-files-preview-drag", 820, 750);
    for width in [780, 940, 1100] {
        app.ui.scene.borrow_mut().resize(width as f32, 750.);
        app.frames(46);
        let fit = app.bounds("#preview-fit");
        let card = app.bounds("#ask-card");
        let field = app.bounds(FIELD);
        let question = app.bounds("#ask-question-1");
        let room = app.bounds("#shell-page-room");
        let overlay = app.bounds("#media-overlay");
        assert!(card.x + card.width > overlay.x && fit.x + fit.width < width as f32);
        assert!((overlay.x + overlay.width - room.x - room.width).abs() <= 1.);
        assert!(question.y >= card.y && question.y + question.height < field.y);
        assert!(
            field.width >= 200. && field.height >= 40. && field.y + field.height <= 750.,
            "Answer clipped at {width}: {field:?}"
        );
        assert_eq!(app.error(), None);
        crate::ui_tests::capture(app, &format!("ask-files-width-{width}"), width, 750);
    }
    app.ui.scene.borrow_mut().resize(1320., 846.);
    app.frames(46);
    assert_eq!(w.app.bounds("#ask-card"), card);
    w.app.click(r#"role:button "Close preview""#);
    w.app.frames(42);
    assert_eq!(w.app.bounds(FIELD), b);
}

fn stored(base: &Path, file: &crate::harness::ReplyFile) -> String {
    let dir = base.join("jcode/session-tool-results").join(SESSION);
    let ext = Path::new(&file.name).extension().unwrap();
    let files = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry.path().extension() == Some(ext)
                && entry.file_name().to_string_lossy().starts_with("reply-")
        })
        .collect::<Vec<_>>();
    let [entry] = &files[..] else {
        panic!("Expected one stored {}", file.name)
    };
    assert!(entry.file_type().unwrap().is_file());
    assert_eq!(fs::read(entry.path()).unwrap(), file.bytes.as_ref());
    let name = entry.file_name().into_string().unwrap();
    let token = name.strip_prefix("reply-").unwrap();
    format!(
        "session-file://{token} ({:?}, {} bytes)",
        file.name,
        file.bytes.len()
    )
}

#[test]
#[ignore = "requires a sandboxed Jcode daemon and bridge from fixtures/ask_files_live.py"]
fn isolated_native_ask_files() {
    let base = PathBuf::from(env::var_os("ASTRA_ASK_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(base.starts_with("/private/tmp") && base.ends_with("lab-ask"));
    assert_eq!(
        fs::read_to_string(base.join(".allow-astra-ask")).unwrap(),
        "synthetic-only"
    );
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    assert_eq!(Path::new(&env::var("HOME").unwrap()), base.join("home"));
    assert_eq!(jcode_sdk::user_jcode_home(), base.join("client"));
    let socket = base.join("runtime/verified.sock");
    assert_eq!(socket.canonicalize().unwrap(), socket);
    assert_eq!(jcode_sdk::api_socket_path(), socket);
    let client = JcodeClient::connect_with(
        Box::new(UnixTransport::connect(&socket).unwrap()),
        ConnectOptions {
            ensure_runtime: false,
            ..ConnectOptions::default()
        },
    )
    .unwrap();
    assert!(client.supports("client_asks"));
    client.attach_session(SESSION).unwrap();
    let mut w = window(&base);
    w.app.fill("#draft", DRAFT);
    w.settle(|d| d.tab().draft.text == DRAFT && d.tab().edited.is_none());
    let request = open(&client);
    w.settle(|d| d.tab().harness.view.decisions.len() == 1);
    w.app.frames(16);
    assert!(
        !w.app
            .find("#draft")
            .is_some_and(|node| w.app.ui.scene.borrow().layout_visible(node))
    );
    w.app.click(FIELD);
    w.app.fill(FIELD, &format!("{LEFT}A{MID}B{RIGHT}"));
    w.app.frames(8);
    let node = w.app.find(FIELD).unwrap();
    let editor = w.app.ui.editor(node).unwrap();
    // Asymmetry makes the thumbnail's crop and orientation visible in the capture.
    let rgba = (0_i32..52 * 32)
        .flat_map(|i| {
            let (x, y) = (i % 52, i / 52);
            if y > 13 + (x - 12).abs() / 2 {
                [55, 76, 116, 255]
            } else if y > 9 + (x - 34).abs() / 2 {
                [96, 132, 180, 255]
            } else if (x - 17).pow(2) + (y - 9).pow(2) < 25 {
                [251, 207, 110, 255]
            } else {
                [169, 210, 245, 255]
            }
        })
        .collect::<Vec<u8>>();
    editor.set_selection(LEFT.len(), LEFT.len() + 1);
    w.app
        .desktop
        .as_ref()
        .unwrap()
        .copy_image(52, 32, rgba.clone());
    w.app.ui.paste_into(&editor, None);
    w.settle(|d| d.tab().harness.view.decisions[0].images.len() == 1);
    w.app.frames(18);
    let image_text = format!("{LEFT}\u{fffc}{MID}");
    assert_eq!(
        editor.editor.borrow().text(),
        format!("{image_text}B{RIGHT}")
    );
    let b = image_text.len();
    editor.set_selection(b + 1, b);
    let file = base.join("workspace/notes.txt");
    fs::write(&file, NOTE).unwrap();
    let rect = w.app.bounds(FIELD);
    w.app.ui.dispatch(InputEvent::FilesDrop {
        x: rect.x + 16.,
        y: rect.y + 8.,
        paths: vec![file.clone()].into(),
    });
    w.settle(|d| d.tab().harness.view.decisions[0].images.len() == 2);
    // Restart can only recover the original bytes from the reply draft.
    fs::remove_file(file).unwrap();
    w.app.frames(28);
    let visible = format!("{image_text}notes.txt{RIGHT}");
    assert_eq!(editor.editor.borrow().text(), visible);
    assert_eq!(editor.editor.borrow().atoms().len(), 2);
    drop(editor);
    let (image, note) = {
        let desk = w.desk.borrow();
        let ask = &desk.tab().harness.view.decisions[0];
        let file = |i: usize| {
            ask.attachment(ask.images[i]["id"].as_str().unwrap())
                .unwrap()
        };
        (file(0), file(1))
    };
    assert_eq!(
        zgx_gpu::assets::decode_image(&image.bytes)
            .unwrap()
            .pixels(),
        rgba
    );
    assert_eq!(note.bytes.as_ref(), NOTE);
    let raw = format!(
        "{LEFT}[#draft-{}]{MID}[#draft-{}]{RIGHT}",
        image.id, note.id
    );
    w.settle(|d| {
        d.tab().harness.view.decisions[0]
            .draft
            .as_ref()
            .unwrap()
            .values()["o1"]
            == raw
    });
    w.capture("ask-files-middle");
    preview(&mut w);
    drop(w);
    // Keep the opener connected. The desktop drops its own socket, editor and in-memory files.
    assert!(client.get_history(SESSION).unwrap().is_empty());
    assert!(client.get_queued_prompts(SESSION).unwrap().is_empty());
    let list = || {
        client
            .request(ApiRequest::ListClientAsks {
                session_id: SESSION.into(),
            })
            .unwrap()
            .event
    };
    let ApiEvent::ClientAsks { open, resolved, .. } = list() else {
        panic!("Cannot list asks")
    };
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].request_id, request);
    assert!(resolved.is_empty());

    let mut w = window(&base);
    w.settle(|d| d.tab().harness.view.decisions.len() == 1);
    w.app.frames(26);
    let stamp = {
        let desk = w.desk.borrow();
        assert_eq!(desk.tab().draft.text, DRAFT);
        let ask = &desk.tab().harness.view.decisions[0];
        assert_eq!(ask.draft.as_ref().unwrap().values()["o1"], raw);
        for f in [&image, &note] {
            assert_eq!(ask.attachment(&f.id).unwrap().bytes, f.bytes)
        }
        ask.stamp.clone()
    };
    let node = w.app.find(FIELD).unwrap();
    let editor = w.app.ui.editor(node).unwrap();
    assert_eq!(editor.editor.borrow().text(), visible);
    assert_eq!(editor.editor.borrow().atoms().len(), 2);
    assert!(!w.app.tree().contains("[#draft-"));
    w.capture("ask-files-resume");
    w.app.click(&format!("#submit-{stamp}"));
    w.settle(|d| d.tab().harness.view.decisions.is_empty());
    w.app.frames(24);
    assert_eq!(w.app.text("#draft"), DRAFT);
    let ApiEvent::ClientAsks { open, resolved, .. } = list() else {
        panic!("Cannot list replies")
    };
    assert!(open.is_empty());
    let [record] = &resolved[..] else {
        panic!("Expected exactly one answer")
    };
    assert_eq!(record.opened_by.as_ref().unwrap().key, "files");
    let [answer] = record.response.answers.as_deref().unwrap() else {
        panic!("Expected one choice")
    };
    let expected = format!(
        "{LEFT}{}{MID}{}{RIGHT}",
        stored(&base, &image),
        stored(&base, &note)
    );
    assert_eq!(answer.other.as_deref(), Some(expected.as_str()));
    assert!(answer.selected.is_empty());
    assert!(client.get_queued_prompts(SESSION).unwrap().is_empty());
    let history = client.get_history(SESSION).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].role, "system");
    assert!(history[0].ask.is_some());
    w.settle(|d| {
        d.tab()
            .harness
            .view
            .rows
            .iter()
            .any(|r| r.detail.get("ask").is_some())
    });
    w.app.frames(24);
    let visible = w.app.texts().join(" ");
    assert!(w.app.tree().contains("Pasted image.png") && visible.contains("notes.txt"));
    assert!(!visible.contains("session-file://") && !visible.contains("client astra-zgx"));
    w.capture("ask-files-done");
    if client.supports(jcode_session_types::HISTORY_ATTACHMENTS_CAPABILITY) {
        // Neither the editor nor the staged source survives this restart.
        // Opening a chip must read the stored answer from its original row.
        drop(w);
        let mut w = window(&base);
        w.settle(|d| d.tab().harness.view.rows.iter().any(|r| r.files.len() == 2));
        w.app.frames(24);
        let tree = w.app.tree();
        assert!(
            !tree.contains("session-file://") && !tree.contains("[#file "),
            "{tree}"
        );
        let open_note = r#"role:button "Open notes.txt""#;
        let open_image = r#"role:button "Open Pasted image.png""#;
        assert_eq!(tree.matches("Open notes.txt").count(), 1, "{tree}");
        let thumb = w.app.bounds(open_image);
        assert!(
            thumb.width >= 60. && thumb.height >= 36.,
            "Missing inline preview"
        );
        w.capture("ask-files-history");
        w.app.click(open_note);
        w.wait_text("Release notes");
        w.capture("ask-files-reopened-note");
        w.app.click(r#"role:button "Close preview""#);
        w.app.frames(24);
        w.app.click(open_image);
        w.settle(|d| d.image_names.iter().any(|key| key.contains("-attachment:")));
        w.app.frames(24);
        assert!(w.app.find("#preview-fit").is_some());
        w.capture("ask-files-reopened-image");
        assert_eq!(w.app.text("#draft"), DRAFT);
        assert_eq!(client.get_history(SESSION).unwrap().len(), 1);
        assert!(client.get_queued_prompts(SESSION).unwrap().is_empty());
    }
    fs::write(base.join("ok"), b"").unwrap();
}
