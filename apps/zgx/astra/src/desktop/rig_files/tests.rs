use super::*;

fn location() -> Location {
    Location {
        host: String::new(),
        root: Root {
            name: "work".into(),
            location: "/private/hidden".into(),
            studio: false,
            writes: true,
        },
        path: "review".into(),
    }
}

fn read(text: &str) -> Value {
    json!({"content":text,"size":text.len(),"totalBytes":text.len(),"contentHash":"e".repeat(64),
        "mtime":"2026-06-14T04:05:06.123Z", "binary":false, "truncated":false, "resolvedPath":"review/note.md"})
}

#[test]
fn only_complete_text_with_a_known_revision_in_a_writable_root_is_editable() {
    let mut loc = location();
    let doc = |loc: &Location, v| api::document(loc, "review/note.md", "note.md".into(), v);
    assert!(doc(&loc, read("hello")).unwrap().editable);
    for (key, value) in [
        ("binary", json!(true)),
        ("truncated", json!(true)),
        ("size", json!(1)),
        ("totalBytes", json!(1)),
        ("contentHash", json!("old")),
        ("resolvedPath", json!("other")),
        ("mtime", Value::Null),
    ] {
        let mut v = read("hello");
        v[key] = value;
        assert!(!doc(&loc, v).is_ok_and(|d| d.editable), "{key}");
    }
    let input = "x".repeat(api::TEXT_LIMIT - 1) + "😊";
    let part = doc(&loc, read(&input)).unwrap();
    assert!(part.limited && !part.editable);
    assert_eq!(part.content.len(), api::TEXT_LIMIT - 1);
    assert!(doc(&loc, read("a\0b")).is_err());
    loc.root.writes = false;
    assert!(!doc(&loc, read("hello")).unwrap().editable);
}

#[test]
fn press_links_are_local_and_invalid_paths_stop_before_any_http_request() {
    for path in [
        "",
        ".",
        "../note",
        "a/../b",
        "/file",
        "folder//name",
        "file\\..",
        "a\u{202e}b",
        "a\n",
    ] {
        assert!(matches!(api::link("invalid", "work", path), Err(BLOCKED)));
    }
    let mut files = Files::default();
    for address in [
        "https://example.invalid",
        "http://user@127.0.0.1",
        "http://localhost/path",
        "file:///tmp",
    ] {
        assert!(files.act(address, &json!({"action":"roots"})).is_err());
        assert!(!files.view()["started"].as_bool().unwrap());
    }
}

#[test]
fn obsolete_responses_aliases_and_save_buttons_cannot_retarget_an_edit() {
    let loc = location();
    let mut f = Files {
        core: "http://127.0.0.1:1".into(),
        stamp: 12,
        roots: vec![loc.root.clone()],
        hosts: vec![Machine {
            id: "peer".into(),
            binding: ("http://example.invalid".into(), "hidden-machine-id".into()),
        }],
        folder: Some(Folder {
            location: loc.clone(),
            entries: vec![],
            truncated: false,
        }),
        doc: Some(api::document(&loc, "review/note.md", "note.md".into(), read("hello")).unwrap()),
        ..Default::default()
    };
    let core = f.core.clone();
    let public = f.view().to_string();
    for hidden in [
        "/private/hidden",
        "example.invalid",
        "hidden-machine-id",
        "contentHash",
        "http://127.0.0.1",
    ] {
        assert!(!public.contains(hidden));
    }
    f.act(&core, &json!({"action":"edit","stamp":12})).unwrap();
    for arg in [
        json!({"action":"save","stamp":12,"content":"stale"}),
        json!({"action":"host","name":"peer","stamp":13}),
        json!({"action":"roots","root":"work","path":"other","stamp":13}),
        json!({"action":"close","stamp":13}),
    ] {
        assert!(f.act(&core, &arg).is_err());
        assert!(f.editing && f.pending.is_none());
    }
    let (tx, rx) = mpsc::sync_channel(1);
    f.pending = Some(rx);
    f.writing = true;
    drop(tx);
    assert!(f.poll() && f.editing && f.conflict);
    assert_eq!(f.notice, UNKNOWN);
    assert!(
        f.act(
            &core,
            &json!({"action":"save","stamp":f.stamp,"content":"retry"})
        )
        .is_err()
    );
    assert!(f.pending.is_none());
    let (tx, rx) = mpsc::sync_channel(1);
    f.pending = Some(rx);
    f.reset();
    assert!(tx.send(Ok(Reply::Locations(vec![loc.root]))).is_err());
    assert!(!f.poll() && f.folder.is_none() && f.doc.is_none() && !f.editing);
}

#[test]
fn svg_preview_has_no_external_images_and_rasterizes_locally() {
    let doc =
        |svg: &str| api::document(&location(), "mark.svg", "mark.svg".into(), read(svg)).unwrap();
    let good = doc(
        r#"<svg width="40" height="30" xmlns="http://www.w3.org/2000/svg"><rect x="1" y="1" width="20" height="10" fill="red"/></svg>"#,
    );
    assert!(good.image.as_ref().is_some_and(|s| s.starts_with("iVBOR")));
    assert!(!good.editable);
    assert!(doc(r#"<svg width="40" height="30" xmlns="http://www.w3.org/2000/svg"><image href="file:///tmp/nonexistent" /></svg>"#).image.is_none());
    assert!(
        doc(r#"<svg width="99000" height="30" xmlns="http://www.w3.org/2000/svg"/>"#)
            .image
            .is_none()
    );
}
