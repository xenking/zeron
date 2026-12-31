//! The applet tool, SDK, native controls and transcription adapter are real.
//! The default fixtures use a scripted model and synthetic audio.
use super::*;
use std::{env, fs, path::Path};

#[path = "feedback_fields.rs"]
mod feedback_fields;

#[path = "interactive_turn.rs"]
mod interactive_turn;

const SESSION: &str = "session_surface_guide_0001";

fn settle(w: &mut Window, base: &Path, ready: impl Fn(&crate::harness::View) -> bool) {
    observe(w, base, |view| {
        assert!(view.decisions.is_empty(), "Unexpected approval");
        ready(view)
    });
}

fn observe(w: &mut Window, base: &Path, ready: impl Fn(&crate::harness::View) -> bool) {
    w.settle(|d| {
        if let Ok(message) = fs::read_to_string(base.join("failure")) {
            panic!("Scripted provider failed: {message}");
        }
        let view = &d.tab().harness.view;
        assert!(view.error.is_none(), "{:?}", view.error);
        ready(view)
    });
    w.app.frames(20);
    assert_eq!(w.app.error(), None);
}

#[track_caller]
fn click(w: &mut Window, target: &str) {
    assert!(
        w.app.find(target).is_some(),
        "Missing {target}: {:?}",
        w.app.texts()
    );
    w.app.click(target);
    w.app.frames(16);
    assert_eq!(w.app.error(), None);
}

#[test]
#[ignore = "requires the private daemon, bridge and loopback provider in fixtures/applet.py"]
fn isolated_applet_review() {
    review(false)
}

#[test]
#[ignore = "requires the embedded Jcode bridge and loopback speech endpoint in fixtures/applet.py"]
fn isolated_applet_feedback_wav() {
    review(true)
}

#[test]
#[ignore = "requires the isolated Jcode pair in fixtures/applet.py --inline-html"]
fn isolated_inline_html_report() {
    let (mut w, base, dialog) = window(false);
    let draft = dialog["draft"].as_str().unwrap();
    w.app.fill("#draft", dialog["review"].as_str().unwrap());
    w.app.frames(12);
    click(&mut w, "#send");
    let report = |v: &crate::harness::View| {
        let mut rows = v
            .rows
            .iter()
            .filter(|r| r.trace_call_id() == Some("call_report"));
        let row = rows.next()?;
        assert!(rows.next().is_none(), "Duplicate HTML call");
        json!(row)["html_report"]["id"].as_str().map(str::to_owned)
    };
    settle(&mut w, &base, |v| report(v).is_some());
    let id = report(&w.desk.borrow().tab().harness.view).unwrap();
    let body = format!("#surface-body-{id}");
    assert!(w.app.find(&body).is_some());
    assert!(w.app.find("#pinned-surface").is_none());
    w.wait_text("Build summary");
    w.wait_text("3.8 s");
    assert!(!w.app.tree().contains("ignored script"));
    w.app.fill("#draft", draft);
    w.settle(|d| d.tab().draft.text == draft);
    click(&mut w, r#"role:button "Pin report""#);
    w.app.frames(40);
    assert!(w.app.find("#pinned-surface").is_some());
    let pinned = w.app.find(&body).unwrap();
    w.app.click("#draft");
    let focus = w.app.ui.focused_editor().unwrap().node;
    fs::write(base.join("pinned"), b"").unwrap();
    let done = |v: &crate::harness::View| {
        !v.running && v.rows.iter().any(|r| r.text.contains("All checks passed."))
    };
    settle(&mut w, &base, done);
    assert_eq!(w.app.find(&body), Some(pinned));
    assert_eq!(w.app.ui.focused_editor().unwrap().node, focus);
    assert_eq!(w.app.text("#draft"), draft);
    w.capture("inline-html-live");
    drop(w);

    let (mut w, _, _) = window(false);
    settle(&mut w, &base, done);
    {
        let desk = w.desk.borrow();
        let view = &desk.tab().harness.view;
        assert_eq!(report(view), Some(id));
        assert_eq!(view.rows.iter().filter(|r| r.role == "user").count(), 1);
    }
    assert!(w.app.find(&body).is_some());
    assert!(w.app.find("#pinned-surface").is_none());
    assert!(!w.app.tree().contains("ignored script"));
    w.capture("inline-html-restored");
    fs::write(base.join("ok"), b"").unwrap();
}

// Only substitute the microphone. Keep the real voice controls, Harness
// command, SDK channel, provider upload and asynchronous transcript delivery.
fn synthetic_take(w: &mut Window, sample: i16, expected: &'static str) {
    let service = Rc::downgrade(&w.desk);
    let state = w.app.host.shared("astra", Lua::Nil);
    let owner = RefCell::new(None);
    w.app.host.replace_action("astra", move |payload| {
        let service = service.upgrade().unwrap();
        let mut desk = service.borrow_mut();
        let event: Value = serde_json::from_str(&payload.to_json()).unwrap();
        if event["op"] != "voice" {
            desk.invoke(&payload).unwrap();
            return;
        }
        assert_eq!(event["token"], desk.tab().token());
        let field = event["arg"]["field"].as_str().unwrap();
        assert!(
            field.starts_with(expected),
            "Unexpected voice field {field}"
        );
        if expected == "surface/" {
            assert!(field.ends_with("/1/note"));
        }
        let recording = match event["arg"]["action"].as_str() {
            Some("record") => {
                assert!(owner.replace(Some(field.to_owned())).is_none());
                true
            }
            Some("finish") => {
                assert_eq!(owner.take().as_deref(), Some(field));
                let wav = crate::voice::wav16(&[sample; 4800], 48_000).unwrap();
                let active = desk.active;
                let h = &mut desk.tabs[active].harness;
                h.dispatch(Command::Transcribe { wav }).unwrap();
                h.view.transcribing = true;
                false
            }
            action => panic!("unexpected voice action {action:?}"),
        };
        let mut view = desk.state();
        view["recording"] = json!(recording);
        drop(desk);
        state.set(Lua::from_json(&view.to_string()).unwrap());
    });
    click(w, r#"role:button "Dictate feedback""#);
    click(w, r#"role:button "Finish dictation""#);
    assert!(w.app.find(r#"role:button "Discard result""#).is_some());
}

fn window(voice: bool) -> (Window, PathBuf, Value) {
    isolated_window(voice, "synthetic-only")
}

// Run via astra/fixtures/voice_live.py. The microphone is disabled in test
// builds. Jcode's native daemon, bridge and Soniox adapter are real.
#[test]
#[ignore]
fn isolated_live_dictation() {
    let (mut w, base, _) = isolated_window(true, "synthetic-live-only");
    assert!(w.desk.borrow().state()["voice_live"] == true);
    crate::ui_tests::prepare_text(&mut w.app, 1320, 846);
    w.app.fill("#draft", "Please");
    let editor = w.app.ui.focused_editor().unwrap();
    let check_draft = |w: &mut Window, clip: u64, expected: &str| {
        // Wait for the editor's dismiss_transcript to round-trip. Neither a
        // provider revision nor an undelivered preview counts as insertion.
        settle(w, &base, |v| {
            assert!(!v.running && v.queue.is_empty());
            assert!(!v.rows.iter().any(|row| row.role == "user"));
            v.transcript_id == clip && v.transcript.is_none() && !v.transcribing
        });
        let d = w.desk.borrow();
        assert!(d.recording.is_none() && d.tab().sending.is_none());
        assert_eq!(d.tab().draft.text, expected);
        drop(d);
        assert_eq!(editor.value().get(), expected);
        assert_eq!(editor.editor.borrow().text(), expected);
        assert!(editor.editor.borrow().preedit().is_none());
        assert!(w.app.find("#voice-discard-pending").is_none());
        assert!(w.app.find("#voice-preview").is_none());
        assert!(w.app.find("#voice-append").is_none());
        assert!(w.app.find("#voice-discard").is_none());
        assert!(
            !w.app
                .texts()
                .iter()
                .any(|s| s == "Dictation" || s == "Insert")
        );
    };
    for scenario in ["cancel", "discard", "finish"] {
        click(&mut w, "#voice-start");
        w.settle(|d| {
            assert!(d.notice.is_empty(), "{}", d.notice);
            d.recording.is_some()
        });
        let mut first = false;
        let mut revised = false;
        for i in 0..10 {
            let db = [0.01, 0.6, 0.18, 0.005, 0.9, 0.08][i % 6];
            w.desk
                .borrow_mut()
                .recording
                .as_mut()
                .unwrap()
                .feed_pcm(&[db; 5760]);
            thread::sleep(Duration::from_millis(125));
            w.settle(|d| {
                assert!(d.recording.is_some(), "{}", d.notice);
                assert_eq!(d.tab().draft.text, "Please");
                assert!(!d.tab().harness.view.transcribing);
                true
            });
            assert_eq!(w.app.ui.focused_editor().unwrap().node, editor.node);
            assert_eq!(editor.value().get(), "Please");
            if let Some(mark) = editor.editor.borrow().preedit() {
                first |= mark.text == " check";
                revised |= mark.text == " check the draft";
            }
            if revised && i >= 5 {
                break;
            }
        }
        assert!(
            first && revised,
            "Both revisions must appear while recording"
        );
        if scenario == "cancel" {
            click(&mut w, r#"role:button "Cancel dictation""#);
            check_draft(&mut w, 0, "Please");
            continue;
        }
        if scenario == "finish" {
            w.app.frames(8);
            w.capture("voice-live-words");
            let wave = w.app.bounds("#voice-wave");
            let caret = editor.input_method_area();
            let gap = wave.x - caret.x - caret.width;
            assert!(
                (3.0..=10.0).contains(&gap),
                "gap {gap}, wave {wave:?}, caret {caret:?}"
            );
        }
        click(&mut w, "#voice-finish");
        w.settle(|d| d.recording.is_none() && d.tab().harness.view.transcribing);
        assert!(w.app.find("#voice-discard-pending").is_some());
        assert_eq!(editor.value().get(), "Please");
        assert_eq!(w.desk.borrow().tab().draft.text, "Please");
        if scenario == "discard" {
            click(&mut w, "#voice-discard-pending");
            check_draft(&mut w, 0, "Please");
            continue;
        }
        w.capture("voice-live-wait");
        check_draft(&mut w, 1, "Please Check the draft.");
        assert_eq!(w.app.ui.focused_editor().unwrap().node, editor.node);
        w.capture("voice-live-inserted");
        assert!(editor.undo());
        check_draft(&mut w, 1, "Please");
    }
    // A one-minute live recording must finish in its original field before
    // the provider times out. No actual device or wall-clock minute needed.
    let field = r#"role:textbox "What should change?""#;
    click(&mut w, r#"role:button "Dictate feedback""#);
    w.settle(|d| d.recording.is_some());
    let feedback = w.app.ui.focused_editor().unwrap();
    assert_eq!(w.app.find(field), Some(feedback.node));
    w.app.hover(field);
    let envelope = [
        0.01, 0.08, 0.34, 0.18, 0.02, 0.005, 0.10, 0.53, 0.21, 0.13, 0.08, 0.56, 0.25, 0.05, 0.02,
        0.01, 0.17, 0.32,
    ];
    for i in 0..500 {
        let mut d = w.desk.borrow_mut();
        let clip = d.recording.as_mut().unwrap();
        for n in 0..2 {
            clip.feed_pcm(&[envelope[(2 * i + n) % envelope.len()]; 2880]);
        }
        drop(d);
        if i < 9 {
            thread::sleep(Duration::from_millis(125));
            w.settle(|d| d.recording.is_some());
        }
        if i == 8 {
            assert_eq!(
                feedback.editor.borrow().preedit().unwrap().text,
                "check the draft"
            );
            assert!(feedback.value().get().is_empty());
            w.capture("voice-live-feedback");
        }
    }
    w.settle(|d| d.recording.is_none() && d.tab().harness.view.transcribing);
    w.capture("voice-live-limit");
    settle(&mut w, &base, |v| {
        v.transcript_id == 2 && v.transcript.is_none() && !v.transcribing
    });
    assert_eq!(feedback.value().get(), "Check the draft.");
    assert_eq!(editor.value().get(), "Please");
    w.capture("voice-live-delivered");
    assert!(!w.desk.borrow().tab().harness.view.running);
    fs::write(base.join("ok"), b"").unwrap();
}

fn isolated_window(voice: bool, scope: &str) -> (Window, PathBuf, Value) {
    let base = PathBuf::from(env::var_os("ASTRA_APPLET_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(base.starts_with("/private/tmp") && base.ends_with("lab-applet"));
    assert_eq!(
        fs::read_to_string(base.join(".allow-astra-applet")).unwrap(),
        scope
    );
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    assert_eq!(jcode_sdk::user_jcode_home(), base.join("client"));
    let socket = base.join("runtime/verified.sock");
    assert_eq!(socket.canonicalize().unwrap(), socket);
    assert_eq!(jcode_sdk::api_socket_path(), socket);
    let pid = |key| env::var(key).unwrap().parse::<u32>().unwrap();
    let daemon = pid("ASTRA_APPLET_PID");
    let api = pid("ASTRA_API_PID");
    assert_ne!(api, daemon);
    let dialog: Value =
        serde_json::from_slice(&fs::read(base.join("dialog.json")).unwrap()).unwrap();
    let mut desk = Desktop::new(Store::open(base.join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desk.hosts[0].profile = if scope == "synthetic-live-only" {
        Profile::ThisMac { socket }
    } else {
        Profile::Local { socket }
    };
    desk.tabs[0].host = desk.hosts[0].clone();
    desk.tabs[0].target = Some(SESSION.into());
    desk.tabs[0].connect();
    let mut w = Window::make(desk, dialog["sample"].is_string());
    observe(&mut w, &base, |view| {
        assert!(dialog["resume_answer"] == true || view.decisions.is_empty());
        view.online && view.session_id.as_deref() == Some(SESSION)
    });
    let client = w.desk.borrow().tab().harness.client().unwrap();
    assert_eq!(client.runtime_identity.as_ref().unwrap().pid, api);
    assert_eq!(client.local_session_daemon().unwrap().0, daemon);
    if voice {
        assert!(client.supports("transcribe_v1"));
    }
    (w, base, dialog)
}

const REVIEW_NOTE: &str = r#"role:textbox "Review note""#;

fn review_file(w: &mut Window, base: &Path, dialog: &Value) {
    use zgx::input::{InputEvent, PointerButton};
    let draft = dialog["draft"].as_str().unwrap();
    let sample = dialog["sample"].as_str().unwrap();
    let file = base.join("workspace/review.txt");
    fs::write(&file, sample).unwrap();
    // Pin the same live form after typing, then replace the selected character with a file.
    w.app.type_text(REVIEW_NOTE, "See X");
    w.app.frames(12);
    click(w, r#"role:button "Pin report""#);
    w.app.frames(38);
    assert!(w.app.find("#pinned-surface").is_some());
    let node = w.app.find(REVIEW_NOTE).unwrap();
    let editor = w.app.ui.editor(node).unwrap();
    assert_eq!(editor.editor.borrow().text(), "See X");
    editor.set_selection(4, 5);
    w.app
        .desktop
        .as_ref()
        .unwrap()
        .copy_files(vec![file.clone()]);
    w.app.ui.paste_into(&editor, Some("review.txt"));
    w.settle(|d| {
        matches!(d.tab().replies.view().as_slice(), [f]
        if f["scope"] == "report" && f["name"] == "review.txt")
    });
    // Both the preview and the later action must now use the staged bytes.
    fs::remove_file(&file).unwrap();
    w.app.frames(24);
    assert_eq!(editor.editor.borrow().text(), "See review.txt");
    assert_eq!(editor.editor.borrow().atoms().len(), 1);
    drop(editor);
    assert_eq!(w.app.text("#draft"), draft);
    w.capture("surface-live-pinned-file");

    let b = w.app.bounds(REVIEW_NOTE);
    let (x, y) = (b.x + 46., b.y + 10.);
    let button = PointerButton::Primary;
    w.app.ui.dispatch(InputEvent::PointerMove { x, y });
    w.app.frames(3);
    w.app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    w.app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    w.app.frames(32);
    assert!(w.app.find("#media-preview").is_some());
    assert!(
        w.app
            .wait_until(|app| app.texts().iter().any(|text| text.contains(sample)))
    );
    w.capture("surface-live-file-preview");
    click(w, r#"role:button "Close preview""#);
    w.app.frames(20);
    assert!(w.app.find("#media-preview").is_none());
    assert!(w.app.find("#pinned-surface").is_some());
    let node = w.app.find(REVIEW_NOTE).unwrap();
    let editor = w.app.ui.editor(node).unwrap();
    assert_eq!(editor.editor.borrow().text(), "See review.txt");
    assert_eq!(editor.editor.borrow().atoms().len(), 1);
    w.app.click(REVIEW_NOTE);
    let end = editor.editor.borrow().text().len();
    editor.set_selection(end, end);
    w.app
        .ui
        .dispatch(InputEvent::Text(" before reconnecting.".into()));
    w.app.frames(18);
    assert_eq!(
        editor.editor.borrow().text(),
        dialog["note"].as_str().unwrap()
    );
    assert_eq!(editor.editor.borrow().atoms().len(), 1);
    click(w, r#"role:button "Return report to chat""#);
    w.app.frames(38);
    assert!(w.app.find("#pinned-surface").is_none());
    assert_eq!(w.app.text("#draft"), draft);
    assert!(!w.app.tree().contains("[#draft-"));
}

fn review(voice: bool) {
    let (mut w, base, dialog) = window(voice);
    let draft = dialog["draft"].as_str().unwrap();
    let client = w.desk.borrow().tab().harness.client().unwrap();
    w.app.fill("#draft", dialog["review"].as_str().unwrap());
    w.app.frames(10);
    let reopen = !voice && client.supports(jcode_session_types::HISTORY_ATTACHMENTS_CAPABILITY);
    if reopen {
        let file = base.join("workspace/checklist.txt");
        fs::write(&file, b"One stored prompt.\n").unwrap();
        let node = w.app.find("#draft").unwrap();
        let editor = w.app.ui.editor(node).unwrap();
        let end = editor.editor.borrow().text().len();
        editor.set_selection(end, end);
        w.app
            .desktop
            .as_ref()
            .unwrap()
            .copy_files(vec![file.clone()]);
        w.app.ui.paste_into(&editor, Some("checklist.txt"));
        w.settle(|d| d.tab().draft.files.len() == 1);
        fs::remove_file(file).unwrap();
        w.app.frames(15);
        assert_eq!(editor.editor.borrow().atoms().len(), 1);
        w.capture("surface-live-prompt-file");
    }
    click(&mut w, "#send");
    settle(&mut w, &base, |view| view.surfaces.len() == 1);
    let first = json!(w.desk.borrow().tab().harness.view.surfaces[0]);
    assert_eq!(first["revision"], "1");
    assert_eq!(first["anchor"]["call_id"], "call_surface_mount");
    assert!(w.app.texts().join("\n").contains("Separate drafts"));
    w.capture("surface-live-inline");
    w.app.fill("#draft", draft);
    settle(&mut w, &base, |v| v.surfaces.len() == 1);
    click(&mut w, r#"role:tab "Changes""#);
    click(&mut w, r#"role:button "Expand report""#);
    assert!(w.app.texts().join("\n").contains("desktop.rs"));
    w.capture("surface-live-expand");
    click(&mut w, r#"role:button "Close report""#);
    click(&mut w, r#"role:button "Request changes""#);
    let field = REVIEW_NOTE;
    if voice {
        synthetic_take(&mut w, 1000, "surface/");
        // Unmount before the next desktop poll can deliver this result.
        click(&mut w, r#"role:button "Cancel""#);
        assert!(w.app.find(field).is_none());
        settle(&mut w, &base, |v| {
            v.transcript.as_deref() == Some("Old review only.")
        });
        assert!(w.app.find("#voice-append").is_none());
        assert!(!w.app.tree().contains("Old review only."));
        assert_eq!(w.app.text("#draft"), draft);
        w.capture("surface-live-voice-closed");
        click(&mut w, "#discard-voice-comment");
        settle(&mut w, &base, |v| v.transcript.is_none() && !v.transcribing);
        click(&mut w, r#"role:button "Request changes""#);
        w.app.type_text(field, dialog["typed"].as_str().unwrap());
        synthetic_take(&mut w, 2000, "surface/");
        w.capture("surface-live-voice-waiting");
        settle(&mut w, &base, |v| {
            v.transcript_id == 2 && v.transcript.is_none() && !v.transcribing
        });
        assert_eq!(w.app.text("#draft"), draft);
        assert_eq!(w.desk.borrow().tab().draft.text, draft);
    } else if client.supports(jcode_sdk::api::REPLY_ATTACHMENTS_CAPABILITY) {
        review_file(&mut w, &base, &dialog);
    } else {
        assert!(dialog["sample"].is_null());
        w.app.type_text(field, dialog["note"].as_str().unwrap());
    }
    w.app.frames(12);
    let node = w.app.find(field).unwrap();
    let editor = w.app.ui.editor(node).unwrap();
    assert_eq!(
        editor.editor.borrow().text(),
        dialog["note"].as_str().unwrap()
    );
    if dialog["sample"].is_string() {
        assert_eq!(editor.editor.borrow().atoms().len(), 1);
    }
    assert!(!base.join("received").exists());
    w.capture("surface-live-note");
    assert_eq!(
        w.app.find(r#"role:button "Dictate feedback""#).is_some(),
        client.supports("transcribe_v1")
    );
    click(&mut w, r#"role:button "Request changes""#);
    settle(&mut w, &base, |v| {
        base.join("saved").is_file()
            && !v.running
            && v.surfaces.len() == 1
            && json!(v.surfaces[0])["revision"] == "2"
            && v.rows
                .iter()
                .any(|r| r.text.contains("I will keep the original draft"))
    });
    assert!(base.join("received").exists());
    assert!(
        w.app
            .texts()
            .join("\n")
            .contains("Your note is saved with this review.")
    );
    assert!(w.app.find(r#"role:button "Request changes""#).is_none());
    assert_eq!(w.desk.borrow().tab().draft.text, draft);
    assert!(w.desk.borrow().tab().replies.view().is_empty());
    w.capture("surface-live-saved");

    // Ask for a withdrawal on the same connection without replacing the unsent draft.
    client
        .send_message(SESSION, dialog["close"].as_str().unwrap(), vec![], None)
        .unwrap();
    settle(&mut w, &base, |v| {
        base.join("withdrawn").is_file()
            && !v.running
            && v.surfaces.is_empty()
            && v.rows.iter().any(|r| r.text.contains("Review dismissed."))
    });
    assert!(w.app.find(r#"role:button "Expand report""#).is_none());
    assert_eq!(w.desk.borrow().tab().draft.text, draft);
    w.capture("surface-live-withdrawn");
    if reopen {
        drop(w);
        let (mut w, _, _) = window(false);
        settle(&mut w, &base, |v| {
            v.rows.iter().any(|r| r.text.contains("Review dismissed."))
        });
        assert!(!w.app.tree().contains("session-file://"));
        assert!(!w.app.tree().contains("[#file "));
        for (name, text, shot) in [
            (
                "checklist.txt",
                "One stored prompt.",
                "surface-live-history-prompt",
            ),
            (
                "review.txt",
                dialog["sample"].as_str().unwrap(),
                "surface-live-history-reply",
            ),
        ] {
            click(&mut w, &format!("role:button \"Open {name}\""));
            w.wait_text(text);
            w.capture(shot);
            click(&mut w, r#"role:button "Close preview""#);
            assert_eq!(w.app.text("#draft"), draft);
        }
    }
    fs::write(base.join("ok"), b"").unwrap();
}
