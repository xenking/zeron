use super::*;
use std::{fs, os::unix::fs::symlink};

fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut image = png::Encoder::new(&mut bytes, 1, 1);
    image.set_color(png::ColorType::Rgba);
    image
        .write_header()
        .unwrap()
        .write_image_data(&[7, 97, 45, 255])
        .unwrap();
    bytes
}

#[test]
fn mixed_chips_round_trip_in_reading_order_across_private_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let a = Store::open(dir.path().join("a")).unwrap();
    let b = Store::open(dir.path().join("b")).unwrap();
    let image = a.stage_reply("clip.png", &png(), &[]).unwrap();
    let file = a
        .stage_reply("report \u{20ac}.txt", b"one\ntwo", &[])
        .unwrap();
    let deleted = a.stage_reply("undo.md", b"retired", &[]).unwrap();
    fs::remove_file(&deleted).unwrap(); // Undo-only copies are never read.
    let photo = media::marker(&image);
    let item = media::marker(&file);
    let d = Draft {
        text: format!("Check \u{1f4dd}{item}{photo}[#paste 9]{item}\n{photo}[#paste 9]"),
        files: vec![image, file, deleted],
        inline: true,
        pastes: vec![Paste {
            anchor: 9,
            text: "first\n[#image 1]".into(),
        }],
        route: DraftRoute {
            model: Some("model".into()),
            effort: Some("high".into()),
            account: Some("not-shared".into()),
            ..Default::default()
        },
        parked: "not-shared".into(),
        parked_files: vec![dir.path().join("missing")],
        ..Default::default()
    };
    let doc = encode(&a.directory(), &d, true).unwrap().unwrap();
    assert_eq!(doc.cursor as usize, doc.text.len());
    let mut cursor_draft = d.clone();
    let mut moved = Draft::default();
    cursor_draft.caret = d.text.find('\n');
    let wire = encode(&a.directory(), &cursor_draft, true)
        .unwrap()
        .unwrap();
    assert_eq!(Some(wire.cursor as usize), wire.text.find('\n'));
    decode(wire).unwrap().apply(&b, &mut moved, true).unwrap();
    assert_eq!(moved.caret, moved.text.find('\n'));
    cursor_draft.caret = Some(7); // middle of a UTF-8 code point
    assert_eq!(
        encode(&a.directory(), &cursor_draft, true)
            .unwrap()
            .unwrap(),
        doc
    );
    assert_eq!(doc.attachments.len(), 4);
    assert_eq!(
        doc.text,
        "Check \u{1f4dd}[#file 1][#image 1][Paste #1, 2 lines][#file 1]\n[#image 1][Paste #2, 2 lines]"
    );
    let json = serde_json::to_string(&doc).unwrap();
    assert!(
        !json.contains("not-shared") && !json.contains("upload-") && !json.contains("[#draft-")
    );
    let content = decode(serde_json::from_str(&json).unwrap()).unwrap();
    assert_eq!(content.title(), "Check \u{1f4dd}");
    assert!(!format!("{content:?}").contains("Check"));
    let mut next = Draft {
        base: Some([11; 32]),
        parked: "preserve".into(),
        ..Default::default()
    };
    content.apply(&b, &mut next, true).unwrap();
    assert_eq!(next.base, Some([11; 32]));
    assert_eq!(next.parked, "preserve");
    assert_eq!(next.files.len(), 2);
    assert_eq!(next.pastes.len(), 2);
    assert_eq!(next.pastes[0].text, d.pastes[0].text);
    assert!(next.files.iter().all(|p| p.starts_with(b.directory())));
    assert_eq!(fs::read(&next.files[0]).unwrap(), b"one\ntwo");
    assert_eq!(next.files[0].file_name().unwrap(), "report \u{20ac}.txt");
    assert_eq!(fs::read(&next.files[1]).unwrap(), png());
    assert_eq!(next.route.account, None);
    assert_eq!(next.route.model, d.route.model);
    assert_eq!(next.route.effort, d.route.effort);
    assert_eq!(
        encode(&b.directory(), &next, true).unwrap().as_ref(),
        Some(&doc)
    );
}

#[test]
fn only_an_unblocked_compose_shares_choices_and_held_delivery_stays_local() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Draft::default();
    assert!(encode(tmp.path(), &d, true).unwrap().is_none());
    d.route.effort = Some("medium".into());
    let doc = encode(tmp.path(), &d, true).unwrap().unwrap();
    assert_eq!(doc.reasoning_effort.as_deref(), Some("medium"));
    assert!(encode(tmp.path(), &d, false).unwrap().is_none());
    d.route.blocked = true;
    assert!(encode(tmp.path(), &d, true).unwrap().is_none());
    d.text = "continue".into();
    let doc = encode(tmp.path(), &d, true).unwrap().unwrap();
    assert_eq!(doc.reasoning_effort, None);
    d.route.blocked = false;
    d.route.model = Some("provider@private-account:model".into());
    let mut hinted = encode(tmp.path(), &d, true).unwrap().unwrap();
    assert!(hinted.model.is_none() && hinted.reasoning_effort.is_none());
    hinted.model.clone_from(&d.route.model);
    assert!(decode(hinted).is_err());
    d.uncertain = true;
    assert!(encode(tmp.path(), &d, true).is_err());
    d.uncertain = false;
    d.text = "x".repeat(MAX_ENTRY_BYTES);
    assert!(encode(tmp.path(), &d, false).is_err());
}

#[test]
fn shared_drafts_refuse_paths_symlinks_and_hardlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let a = Store::open(tmp.path().join("a")).unwrap();
    let b = Store::open(tmp.path().join("b")).unwrap();
    let file = a.stage_reply("local.txt", b"only here", &[]).unwrap();
    let outside = b.stage_reply("file.txt", b"other", &[]).unwrap();
    let parent = file.parent().unwrap();
    let dir = a.directory().join("upload-linked");
    symlink(outside.parent().unwrap(), &dir).unwrap();
    symlink(&outside, parent.join("link")).unwrap();
    fs::hard_link(&outside, parent.join("hard")).unwrap();
    for p in [
        dir.join("file.txt"),
        parent.join("link"),
        parent.join("hard"),
        outside,
    ] {
        let d = Draft {
            inline: true,
            text: media::marker(&p),
            files: vec![p],
            ..Default::default()
        };
        assert!(encode(&a.directory(), &d, false).is_err());
    }
    let d = Draft {
        text: "\u{20ac}".into(),
        files: vec![file],
        ..Default::default()
    };
    let mut doc = encode(&a.directory(), &d, false).unwrap().unwrap();
    doc.cursor = 1;
    assert!(decode(doc.clone()).is_err());
    doc.cursor = 0;
    doc.attachments[0].label = Some("../file".into());
    assert!(decode(doc.clone()).is_err());
    doc.attachments[0].media_type = "image/png".into();
    doc.attachments[0].label = Some("[#image 1]".into());
    assert!(decode(doc).is_err());
}

#[test]
fn peer_typing_keeps_private_routing_and_reuses_only_matching_uploads() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path().join("profile")).unwrap();
    let mut draft = Draft::default();
    draft.route.model = Some("model@local".into());
    draft.route.account = Some("work".into());
    draft.route.effort = Some("high".into());
    let incoming = |text: &str, bytes: &[u8]| {
        Content(Arc::new(Decoded {
            text: format!("{text} [#file 1]"),
            files: vec![("[#file 1]".into(), Some("note.txt".into()), bytes.to_vec())],
            ..Default::default()
        }))
    };
    incoming("first", b"hi")
        .apply(&store, &mut draft, true)
        .unwrap();
    let original = draft.files[0].clone();
    incoming("second", b"hi")
        .apply(&store, &mut draft, true)
        .unwrap();
    assert!(draft.text.starts_with("second "));
    assert_eq!(draft.files[0], original);
    assert_eq!(draft.route.account.as_deref(), Some("work"));
    assert_eq!(draft.route.model.as_deref(), Some("model@local"));
    assert_eq!(draft.route.effort.as_deref(), Some("high"));
    incoming("other", b"no")
        .apply(&store, &mut draft, true)
        .unwrap();
    assert_ne!(draft.files[0], original);
    assert_eq!(fs::read(&draft.files[0]).unwrap(), b"no");
}

#[test]
fn staging_failure_retires_only_the_new_copies() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("b")).unwrap();
    let mut draft = Draft {
        text: "old".into(),
        files: vec![store.stage_reply("keep.txt", b"old", &[]).unwrap()],
        ..Default::default()
    };
    let incoming = Content(Arc::new(Decoded {
        text: "[#file 1][#file 2]".into(),
        files: vec![
            ("[#file 1]".into(), Some("keep.txt".into()), b"old".to_vec()),
            ("[#file 2]".into(), Some("../bad".into()), vec![2]),
        ],
        ..Default::default()
    }));
    assert!(incoming.apply(&store, &mut draft, false).is_err());
    assert_eq!(draft.text, "old");
    assert_eq!(fs::read(&draft.files[0]).unwrap(), b"old");
    assert_eq!(fs::read_dir(store.directory()).unwrap().count(), 1);
}
