use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use jcode_session_types::desktop_state::DesktopStateEntry;
use std::{fs, os::unix::fs::PermissionsExt};

fn snapshot(doc: Value) -> DesktopStateSnapshot {
    DesktopStateSnapshot {
        space: "desktop".into(),
        rev: 3,
        entries: doc
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, v)| DesktopStateEntry {
                key: key.clone(),
                rev: 3,
                value: Some(v.clone()),
            })
            .collect(),
    }
}

fn sample() -> DesktopStateSnapshot {
    snapshot(json!({
        "layout":{"v":1,"rows":[[{"panel":"chat","width":0.5},{"panel":"compose","width":0.5}],
                                [{"panel":"compose","width":0.5},{"panel":"hidden","width":0.5}]]},
        "focus":{"v":1,"row":0,"panel":"compose"},
        "panel/chat":{"v":1,"kind":"session","session_id":"s-1"},
        "panel/compose":{"v":1,"kind":"compose","working_dir":"/srv/project"},
        "draft/compose":{"v":1,"text":"content from Desktop","cursor":3},
        "panel/hidden":{"v":1,"kind":"compose","working_dir":"/srv/not-in-catalog"},
    }))
}

#[test]
fn only_versioned_safe_documents_are_candidates() {
    let clean = plan(sample()).unwrap();
    assert_eq!(clean.tabs.len(), 3);
    assert_eq!(clean.skipped, 1);
    assert_eq!(&clean.tabs[0].key, "chat");
    assert_eq!(clean.tabs[0].session.as_deref(), Some("s-1"));
    assert!(clean.tabs[1].focused);
    for bad in [
        json!({"v":1,"text":"no","secret_field":"bad"}),
        json!({"v":2,"text":"newer"}),
        json!({"v":1,"text":"🫛","cursor":1}),
        json!({"v":1,"text":"no","attachments":[{"media_type":"image/png","data":"AAAA"}]}),
    ] {
        let mut dirty = sample();
        dirty
            .entries
            .iter_mut()
            .find(|e| e.key == "draft/compose")
            .unwrap()
            .value = Some(bad);
        let result = plan(dirty).unwrap();
        assert!(!result.tabs.iter().any(|p| p.key == "compose"));
    }
    for bad in [
        json!({"v":1,"kind":"session","session_id":"paired://other/s-1"}),
        json!({"v":1,"kind":"compose","working_dir":"../unknown"}),
        json!({"v":1,"kind":"compose","session_id":"s-1"}),
        json!({"v":1,"kind":"session","session_id":"s-1","launch":{"env":{}}}),
    ] {
        let mut dirty = sample();
        dirty
            .entries
            .iter_mut()
            .find(|e| e.key == "panel/chat")
            .unwrap()
            .value = Some(bad);
        assert!(!plan(dirty).unwrap().tabs.iter().any(|p| p.key == "chat"));
    }
    let mut wrong = sample();
    wrong.space = "another".into();
    assert!(plan(wrong).is_err());
    let mut future = sample();
    future.entries[0].rev = 40;
    assert!(plan(future).is_err());
    let mut duplicate = sample();
    duplicate.entries.push(duplicate.entries[0].clone());
    assert!(plan(duplicate).is_err());
}

fn host(d: &mut Desktop, alias: &str) {
    d.select(
        Host {
            name: alias.into(),
            profile: Profile::Ssh {
                alias: alias.into(),
            },
            self_host_id: None,
        },
        None,
        false,
        false,
    )
    .unwrap();
    let session: jcode_sdk::SessionInfo = serde_json::from_value(json!({
        "session_id":"s-1","title":"Workspace","status":"idle","working_dir":"/srv/project"
    }))
    .unwrap();
    d.tabs[d.active].harness.view.catalog.push(session.into());
}

fn inline(draft: Value) -> Plan {
    plan(snapshot(json!({
        "layout":{"v":1,"rows":[[{"panel":"compose","width":1.0}]]},
        "focus":{"v":1,"row":0,"panel":"compose"},
        "panel/compose":{"v":1,"kind":"compose","working_dir":"/srv/project"},
        "draft/compose":draft,
    })))
    .unwrap()
}

fn shared_draft() -> Value {
    let image = |format| {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 1)
            .write_to(&mut bytes, format)
            .unwrap();
        STANDARD.encode(bytes.into_inner())
    };
    json!({
        "v":1,"text":"Read [Paste #7, 2 chars] [#image 2] [Paste #4, 2 lines] [#image 1]",
        "cursor":4,"attachments":[
            {"media_type":"image/jpeg","label":"[#image 1]","data":image(image::ImageFormat::Jpeg)},
            {"media_type":"application/x-jcode-pasted-text","label":"[Paste #4, 2 lines]","data":STANDARD.encode("A\nB")},
            {"media_type":"image/png","label":"[#image 2]","data":image(image::ImageFormat::Png)},
            {"media_type":"application/x-jcode-pasted-text","label":"[Paste #7, 2 chars]","data":STANDARD.encode("🌱")}
        ]
    })
}

fn uploads(d: &Desktop) -> usize {
    fs::read_dir(d.store.directory())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().as_encoded_bytes().starts_with(b"upload-"))
        .count()
}

#[test]
fn restores_paste_anchors_and_private_images_in_prompt_order_once() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(root.path().join("profile")).unwrap()).unwrap();
    host(&mut d, "offline.invalid");
    let source = shared_draft();
    assert_eq!(uploads(&d), 0);
    assert!(
        d.apply_tabs(inline(source.clone()))
            .contains("1 restored offline")
    );
    let draft = d.store.load(&d.tab().key()).unwrap();
    assert_eq!(
        draft.text,
        "Read [#paste 7] [#image 1] [#paste 4] [#image 2]"
    );
    assert_eq!(draft.cwd, "/srv/project");
    assert_eq!(draft.pastes.len(), 2);
    assert_eq!(
        (draft.pastes[0].anchor, draft.pastes[0].text.as_str()),
        (7, "🌱")
    );
    assert_eq!(
        (draft.pastes[1].anchor, draft.pastes[1].text.as_str()),
        (4, "A\nB")
    );
    assert_eq!(draft.files.len(), 2);
    for (path, index) in draft.files.iter().zip([2, 0]) {
        assert!(path.starts_with(d.store.directory()));
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            STANDARD.encode(fs::read(path).unwrap()),
            source["attachments"][index]["data"]
        );
    }
    d.apply_tabs(inline(source.clone()));
    assert_eq!(uploads(&d), 2);
    d.tabs.pop();
    d.focus(d.tabs.len() - 1);
    d.apply_tabs(inline(source));
    assert_eq!(uploads(&d), 2);
    assert_eq!(d.tab().draft.files, draft.files);
    assert!(d.tabs.iter().all(|t| !t.harness.view.online && !t.pending));
}

fn gif(frames: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut enc = image::codecs::gif::GifEncoder::new(&mut bytes);
        for i in 0..frames {
            let pixels = image::RgbaImage::from_pixel(2, 1, image::Rgba([i as u8, 40, 60, 255]));
            enc.encode_frame(image::Frame::new(pixels)).unwrap();
        }
    }
    bytes
}

// Two 2 x 1 lossless frames, red and blue, encoded with img2webp.
const WEBP: &str = "UklGRoQAAABXRUJQVlA4WAoAAAACAAAAAQAAAAAAQU5JTQYAAAD/////AABBTk1GKAAAAAAAAAAAAAEAAAAAAGQAAAJWUDhMDwAAAC8BAAAABxD9j/4HIqL/AQBBTk1GKAAAAAAAAAAAAAEAAAAAAGQAAABWUDhMDwAAAC8BAAAABxDR//4HIqL/AQA=";

#[test]
fn restores_animated_images_in_order_without_reencoding_or_replacing_local_edits() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(root.path().join("profile")).unwrap()).unwrap();
    host(&mut d, "offline.invalid");
    let mut source = shared_draft();
    source["attachments"][0]["media_type"] = json!("image/gif");
    source["attachments"][0]["data"] = json!(STANDARD.encode(gif(2)));
    source["attachments"][2]["media_type"] = json!("image/webp");
    source["attachments"][2]["data"] = json!(WEBP);
    assert!(
        d.apply_tabs(inline(source.clone()))
            .contains("1 restored offline")
    );
    let draft = d.store.load(&d.tab().key()).unwrap();
    let (text, files) = media::wire(&draft).unwrap();
    assert_eq!(text, "Read [#paste 7] [#image 1] [#paste 4] [#image 2]");
    assert_eq!(files.len(), 2);
    for (path, (index, ext)) in files.iter().zip([(2, "webp"), (0, "gif")]) {
        assert_eq!(path.extension().unwrap(), ext);
        let bytes = media::read(path).unwrap();
        assert_eq!(
            STANDARD.encode(&bytes),
            source["attachments"][index]["data"]
        );
        assert!(media::preview(bytes, true, true).is_some());
    }
    let tab = &mut d.tabs[d.active];
    tab.draft.text.push_str(" local");
    tab.edited = Some(Instant::now());
    tab.save(&d.store).unwrap();
    d.tabs.pop();
    d.focus(d.tabs.len() - 1);
    d.apply_tabs(inline(source));
    assert!(d.tab().draft.text.ends_with(" local"));
    assert_eq!(d.tab().draft.files, files);
    assert_eq!(uploads(&d), 2);
}

#[test]
fn desktop_animation_rejects_corrupt_later_frames_and_counts_the_whole_sequence() {
    let accept = |mime: &str, bytes: &[u8]| {
        let draft = json!({"v":1,"text":"[#image 1]","attachments":[
            {"media_type":mime,"label":"[#image 1]","data":STANDARD.encode(bytes)}
        ]});
        !inline(draft).tabs.is_empty()
    };
    let mut still = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(2, 1)
        .write_to(&mut still, image::ImageFormat::WebP)
        .unwrap();
    assert!(accept("image/webp", still.get_ref()));
    assert!(!accept("image/gif", still.get_ref()));
    assert!(accept("image/gif", &gif(64)));
    assert!(!accept("image/gif", &gif(65)));
    let mut gif = gif(2);
    assert!(!accept("image/gif", &gif[..gif.len() - 5]));
    assert!(!accept("image/gif", &gif[..gif.len() - 1]));
    gif[6..8].copy_from_slice(&8193u16.to_le_bytes());
    assert!(!accept("image/gif", &gif));
    let mut webp = STANDARD.decode(WEBP).unwrap();
    assert!(!accept("image/webp", &webp[..webp.len() - 7]));
    assert!(!accept("image/webp", &webp[..webp.len() - 48]));
    // VP8X stores canvas width and height minus one, as little-endian u24s.
    webp[24..30].copy_from_slice(&[0, 8, 0, 0, 8, 0]);
    assert!(!accept("image/webp", &webp));
}

#[test]
fn rejects_incomplete_ambiguous_or_external_inline_content() {
    for (index, field, value) in [
        (0, "label", "../../file.jpg"),
        (0, "media_type", "application/x-jcode-file-reference"),
        (0, "data", "/9j/"),
        (1, "label", "[Paste #4, 3 lines]"),
        (1, "data", "/w=="),
        (2, "media_type", "image/jpeg"),
        (3, "data", "not base64"),
    ] {
        let mut doc = shared_draft();
        doc["attachments"][index][field] = json!(value);
        assert!(inline(doc).tabs.is_empty(), "{index} · {field}");
    }
    for extra in ["[#image 1]", "[#paste 7]", "[Paste #4, 2 lines]"] {
        let mut doc = shared_draft();
        doc["text"] = json!(format!("{extra} {}", doc["text"].as_str().unwrap()));
        assert!(inline(doc).tabs.is_empty());
    }
    let mut doc = shared_draft();
    let repeated = doc["attachments"][0].clone();
    doc["attachments"].as_array_mut().unwrap().push(repeated);
    assert!(inline(doc).tabs.is_empty());
}

#[test]
fn restore_splits_only_new_panes_and_honors_compose_choices_before_typing() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(root.path().join("profile")).unwrap()).unwrap();
    host(&mut d, "offline.invalid");
    let snapshot = || {
        snapshot(json!({
            "layout":{"v":1,"rows":[[{"panel":"a","width":0.4},{"panel":"b","width":0.6}],
                                    [{"panel":"c","width":1.0}]]},
            "focus":{"v":1,"row":0,"panel":"b"},
            "panel/a":{"v":1,"kind":"session","session_id":"s-1"},
            "panel/b":{"v":1,"kind":"compose"},
            "panel/c":{"v":1,"kind":"compose"},
            "draft/a":{"v":1,"text":"session text","model":"alien","reasoning_effort":"max"},
            "draft/b":{"v":1,"text":"","cursor":0,"model":"openai-api:gpt-5.4","reasoning_effort":"high"},
            "draft/c":{"v":1,"text":"keep me","model":"bad://unexpected"}
        }))
    };
    let before = d.tabs.len();
    d.apply_tabs(plan(snapshot()).unwrap());
    assert_eq!(d.active, before + 1);
    assert_eq!(
        d.imported_rows,
        vec![
            vec![
                (d.tabs[before].pane.clone(), 0.4),
                (d.tab().pane.clone(), 0.6)
            ],
            vec![(d.tabs[before + 2].pane.clone(), 1.0)]
        ]
    );
    assert_eq!(d.tabs[before].draft.route, Default::default());
    let stored = d.store.load(&d.tab().key()).unwrap();
    assert_eq!(stored.route.model.as_deref(), Some("openai-api:gpt-5.4"));
    assert_eq!(stored.route.effort.as_deref(), Some("high"));
    assert_eq!(d.state()["j"]["pending_model"], "openai-api:gpt-5.4");
    assert!(d.tabs[before + 2].draft.route.blocked);
    assert_eq!(d.tabs[before + 2].draft.text, "keep me");
    d.focus(before - 1);
    d.apply_tabs(plan(snapshot()).unwrap());
    assert_eq!(d.tabs.len(), before + 3);
    assert!(d.imported_rows.is_empty());
    assert!(d.tabs.iter().all(|t| !t.harness.view.online));
}

#[test]
fn failed_restore_discards_all_staged_images_and_keeps_focus() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(root.path().join("profile")).unwrap()).unwrap();
    host(&mut d, "offline.invalid");
    let before = (d.tabs.len(), d.active);
    let lock = fs::File::open(d.store.directory()).unwrap();
    lock.try_lock().unwrap();
    assert!(d.apply_tabs(inline(shared_draft())).contains("1 skipped"));
    lock.unlock().unwrap();
    assert_eq!((d.tabs.len(), d.active), before);
    assert_eq!(uploads(&d), 0);
    let mut partially_valid = inline(shared_draft());
    partially_valid.tabs[0].content.images[1].clear();
    assert!(d.apply_tabs(partially_valid).contains("1 skipped"));
    assert_eq!((d.tabs.len(), d.active), before);
    assert_eq!(uploads(&d), 0);
}

#[test]
fn merge_is_explicit_machine_local_and_never_overwrites_a_private_draft() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(root.path().join("profile")).unwrap()).unwrap();
    host(&mut d, "one.invalid");
    let origin = d.active;
    d.tabs[origin].draft.text = "typing".into();
    let note = d.apply_tabs(plan(sample()).unwrap());
    assert!(note.contains("2 restored offline"));
    assert_eq!(d.active, origin);
    assert_eq!(d.tab().draft.text, "typing");
    let imported = origin + 2;
    let key = d.tabs[imported].pane.clone();
    assert_eq!(d.tabs[imported].draft.text, "content from Desktop");
    assert_eq!(d.tabs[imported].draft.cwd, "/srv/project");
    assert_eq!(d.tabs[origin + 1].target.as_deref(), Some("s-1"));
    assert_eq!(d.tabs.len(), imported + 1);
    d.tabs[imported].draft.text = "newer local draft".into();
    d.tabs[imported].edited = Some(Instant::now());
    d.tabs[imported].save(&d.store).unwrap();
    d.apply_tabs(plan(sample()).unwrap());
    assert_eq!(d.tabs.len(), imported + 1);
    assert_eq!(d.tabs[imported].draft.text, "newer local draft");
    d.tabs.remove(imported);
    d.tabs[origin].draft.text.clear();
    d.apply_tabs(plan(sample()).unwrap());
    assert_eq!(d.active, imported);
    assert_eq!(d.tab().pane, key);
    assert_eq!(d.tab().draft.text, "newer local draft");
    host(&mut d, "two.invalid");
    d.apply_tabs(plan(sample()).unwrap());
    assert_ne!(d.tab().pane, key);
    assert_eq!(d.tab().draft.text, "content from Desktop");
    assert_eq!(
        d.tabs
            .iter()
            .filter(|t| t.target.as_deref() == Some("s-1"))
            .count(),
        2
    );
    assert!(d.tabs.iter().all(|t| !t.harness.view.online && !t.pending));
}

#[test]
fn permissions_and_focus_changes_drop_a_pending_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(root.path().join("profile")).unwrap()).unwrap();
    host(&mut d, "one.invalid");
    let source = d.active;
    d.tabs[source].harness.view.online = true;
    assert!(!d.restore_ready());
    d.tabs[source]
        .harness
        .view
        .capabilities
        .push(DESKTOP_STATE_CAPABILITY.into());
    d.tabs[source].managed = true;
    assert!(!d.restore_ready());
    d.tabs[source].managed = false;
    assert!(d.restore_ready());
    let (sender, result) = mpsc::channel();
    d.restore_request = Some(Request {
        token: d.tab().token(),
        result,
    });
    host(&mut d, "two.invalid");
    let count = d.tabs.len();
    sender.send(plan(sample())).unwrap();
    assert!(d.poll_restore());
    assert!(d.restore_request.is_none());
    assert_eq!(d.tabs.len(), count);
    assert_eq!(d.tab().host.name, "two.invalid");
}
