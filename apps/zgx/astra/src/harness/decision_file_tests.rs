use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

fn file(name: &str, data: &[u8]) -> ReplyFile {
    ReplyFile {
        id: Uuid::new_v4().to_string(),
        name: name.into(),
        bytes: data.into(),
    }
}

fn marker(f: &ReplyFile) -> String {
    format!("[#draft-{}]", f.id.replace('-', ""))
}

fn attach(
    stamp: &str,
    question: usize,
    label: Option<&str>,
    field: Option<&str>,
    files: Vec<ReplyFile>,
) -> Command {
    Command::AnswerFiles {
        stamp: stamp.into(),
        question,
        label: label.map(str::to_string),
        field: field.map(str::to_string),
        files,
        retired: vec![],
    }
}

#[test]
fn reply_files_use_only_active_markers_in_reading_order_per_answer() {
    let trace = fixture_with_files(true, true, |w| {
        let mut request = ask("a", 5);
        request["questions"][0]["multi_select"] = json!(true);
        event(w, request);
        let stamp = w.view.decisions[0].stamp.clone();
        let one = file("one.txt", b"first");
        let two = file("two.md", b"second");
        let other = file("note.json", b"{}");
        w.command(attach(
            &stamp,
            1,
            Some("A"),
            None,
            vec![one.clone(), two.clone(), file("cut.pdf", b"cut")],
        ))
        .unwrap();
        w.command(attach(
            &stamp,
            1,
            Some("B"),
            None,
            vec![file("inactive.txt", b"inactive")],
        ))
        .unwrap();
        w.command(attach(&stamp, 1, None, None, vec![other.clone()]))
            .unwrap();
        let d = &w.view.decisions[0];
        assert_eq!(
            d.images[0],
            json!({"id":one.id,"question":1,"label":"A","field":null,"name":"one.txt","size":5,"mime":"text/plain","inline":true})
        );
        assert!(Arc::ptr_eq(
            &d.attachment(&one.id).unwrap().bytes,
            &one.bytes
        ));
        assert!(!json!(d).to_string().contains(&STANDARD.encode(&one.bytes)));
        let answer = |w: &Worker, note: String| Vote {
            choice: None,
            answers: Some(vec![AskAnswer {
                selected: vec!["A".into()],
                comments: [("A".into(), note)].into(),
                other: Some(marker(&other)),
                ..Default::default()
            }]),
            ..vote(w, "ask:a", "")
        };
        for bad in [
            marker(&other),
            marker(&one).repeat(17),
            marker(&file("unknown", b"")),
            "[#draft-broken]".into(),
        ] {
            assert!(w.decide(vec![answer(w, bad)]).is_err());
        }
        let note = format!(
            "Check {} and {} then {}",
            marker(&two),
            marker(&one),
            marker(&two)
        );
        w.decide(vec![answer(w, note)]).unwrap();
    });
    assert_eq!(trace.len(), 1);
    let request = &trace[0];
    assert_eq!(request["req"], "reply_with_attachments");
    assert_eq!(request["session_id"], "root");
    assert_eq!(request["reply"]["request_id"], "a");
    let answer = &request["reply"]["response"]["answers"][0];
    assert_eq!(answer["other"], "[#file 1]");
    assert_eq!(
        answer["comments"]["A"],
        "Check [#file 1] and [#file 2] then [#file 1]"
    );
    let parts = request["attachments"].as_array().unwrap();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0]["target"], json!({"kind":"other","question":1}));
    assert_eq!(
        parts[1]["target"],
        json!({"kind":"comment","question":1,"option":"A"})
    );
    assert_eq!(
        parts[1]["file"],
        json!({"type":"file","name":"two.md","mime":"text/markdown","size":6,"data":STANDARD.encode(b"second")})
    );
    assert_eq!(parts[2]["file"]["name"], "one.txt");
    for hidden in [
        "#draft-",
        "cut.pdf",
        "inactive.txt",
        "comment_images",
        "other_images",
    ] {
        assert!(!request.to_string().contains(hidden));
    }
}

#[test]
fn reply_files_restore_only_on_the_same_card_and_text_field() {
    let dir = tempfile::tempdir().unwrap();
    let profile = |w: &mut Worker| {
        w.queue_markers = Some(input::QueueMarkers {
            root: dir.path().join("private"),
            host: session_scope("route", None),
        });
    };
    let mut form = ask("f", 3);
    form["questions"] = json!([]);
    form["body"] = json!({"type":"stack","children":[
        {"type":"input","bind":"notes","field":{"label":"Notes","required":true,"max_length":9}},
        {"type":"input","bind":"details","placeholder":"Введите пароль","field":{"label":"Details"}},
        {"type":"toggle","bind":"ok","field":{"label":"Ready"}}
    ]});
    let mut source = file("example.txt", b"example");
    source.id = Uuid::new_v4().simple().to_string();
    let mut stamp = String::new();
    assert!(
        fixture_with_files(true, true, |w| {
            profile(w);
            event(w, form.clone());
            stamp = w.view.decisions[0].stamp.clone();
            for bad in ["details", "ok", "missing"] {
                assert!(
                    w.command(attach(&stamp, 0, None, Some(bad), vec![source.clone()]))
                        .is_err()
                );
            }
            w.command(attach(&stamp, 0, None, Some("notes"), vec![source.clone()]))
                .unwrap();
            let card = &w.view.decisions[0];
            let draft = card.draft.as_ref().unwrap();
            assert!(draft.edit(card, "f2", &json!(marker(&source))).is_err());
            draft.edit(card, "f1", &json!(marker(&source))).unwrap();
        })
        .is_empty()
    );
    let trace = fixture_with_files(true, true, |w| {
        profile(w);
        let mut foreign = form.clone();
        foreign["request_id"] = json!("different");
        event(w, foreign);
        assert!(w.view.decisions[0].attachment(&source.id).is_none());
        event(w, form);
        assert!(
            w.command(attach(&stamp, 0, None, Some("notes"), vec![source.clone()]))
                .is_err()
        );
        let d = &w.view.decisions[1];
        assert_ne!(d.stamp, stamp);
        assert_eq!(d.images[0]["field"], "notes");
        assert_eq!(d.images[0]["question"], 0);
        assert_eq!(d.attachment(&source.id).unwrap().bytes, source.bytes);
        let restored = d.draft.as_ref().unwrap().values();
        assert_eq!(restored, json!({"f1":marker(&source)}));
        let send = |w: &Worker, id: &str| Vote {
            choice: None,
            fields: Some([("notes".into(), restored["f1"].clone())].into()),
            ..vote(w, id, "")
        };
        assert!(w.decide(vec![send(w, "ask:different")]).is_err());
        w.decide(vec![send(w, "ask:f")]).unwrap();
    });
    assert_eq!(trace.len(), 1);
    assert_eq!(
        trace[0]["reply"]["response"]["fields"]["notes"],
        "[#file 1]"
    );
    assert_eq!(
        trace[0]["attachments"][0]["target"],
        json!({"kind":"field","bind":"notes"})
    );
    assert_eq!(
        trace[0]["attachments"][0]["file"]["data"],
        STANDARD.encode(&source.bytes)
    );
    assert_eq!(
        std::fs::read_dir(dir.path().join("private"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn reply_files_never_follow_removed_markers_or_untrusted_controls() {
    assert!(
        serde_json::from_value::<Command>(
            json!({"kind":"answer_files","stamp":"s","question":1,"files":[]})
        )
        .is_err()
    );
    let trace = fixture_with_files(true, true, |w| {
        let mut request = ask("a", 1);
        request["questions"][0]["options"][1]["description"] =
            json!("Введите пароль в комментарии");
        event(w, request);
        let stamp = w.view.decisions[0].stamp.clone();
        let one = file("one.txt", b"one");
        assert!(
            w.command(attach(&stamp, 1, Some("B"), None, vec![one.clone()]))
                .is_err()
        );
        w.view.session_id = Some("other".into());
        assert!(
            w.command(attach(&stamp, 1, Some("A"), None, vec![one.clone()]))
                .is_err()
        );
        w.view.session_id = Some("root".into());
        for invalid in [
            vec![one.clone(), one.clone()],
            vec![one.clone(), file("../x", b"")],
            (0..9).map(|_| file("x", b"")).collect(),
        ] {
            assert!(
                w.command(attach(&stamp, 1, Some("A"), None, invalid))
                    .is_err()
            );
            assert!(w.view.decisions[0].images.is_empty());
        }
        w.command(attach(&stamp, 1, Some("A"), None, vec![one.clone()]))
            .unwrap();
        w.command(Command::RemoveAnswerImage {
            stamp: stamp.clone(),
            image: one.id.clone(),
        })
        .unwrap();
        assert!(w.view.decisions[0].attachment(&one.id).is_none());
        let mut v = vote(w, "ask:a", "A");
        v.comment = marker(&one);
        assert!(w.decide(vec![v]).is_err());
        w.command(attach(&stamp, 1, Some("A"), None, vec![one.clone()]))
            .unwrap();
        w.decide(vec![vote(w, "ask:a", "A")]).unwrap();
        event(w, approval("protected", 2, false));
        assert!(
            w.command(attach(
                &w.view.decisions[0].stamp,
                1,
                Some("Deny"),
                None,
                vec![one]
            ))
            .is_err()
        );
    });
    assert_eq!(trace.len(), 1);
    assert_eq!(trace[0]["req"], "ask_response");
    assert!(!trace[0].to_string().contains("one.txt"));
}

#[test]
fn reply_files_on_legacy_sdk_send_only_referenced_pictures() {
    let trace = fixture(true, |w| {
        event(w, ask("old", 1));
        let stamp = w.view.decisions[0].stamp.clone();
        let picture = file("paste.png", b"\x89PNG\r\n\x1a\n");
        let cmd = |items| attach(&stamp, 1, Some("A"), None, items);
        assert!(
            w.command(cmd(vec![picture.clone(), file("memo.txt", b"text")]))
                .is_err()
        );
        assert!(w.view.decisions[0].images.is_empty());
        w.command(cmd(vec![
            picture.clone(),
            file("cut.png", b"\x89PNG\r\n\x1a\ncut"),
        ]))
        .unwrap();
        let mut answer = vote(w, "ask:old", "A");
        answer.comment = marker(&picture);
        w.decide(vec![answer]).unwrap();
    });
    assert_eq!(trace.len(), 1);
    assert_eq!(trace[0]["req"], "ask_response");
    let a = &trace[0]["response"]["answers"][0];
    assert_eq!(a["comments"]["A"], "[#image 1]");
    assert_eq!(
        a["comment_images"]["A"],
        json!([["image/png", STANDARD.encode(b"\x89PNG\r\n\x1a\n")]])
    );
}

#[test]
fn reply_files_reclaim_only_unreferenced_markers_of_the_replaced_answer() {
    let trace = fixture_with_files(true, true, |w| {
        event(w, ask("replace", 1));
        let stamp = w.view.decisions[0].stamp.clone();
        let files: Vec<_> = (0..8).map(|_| file("review.txt", b"sample")).collect();
        let removed = vec![files[0].id.clone()];
        w.command(attach(&stamp, 1, None, None, files)).unwrap();
        let replace = |label| Command::AnswerFiles {
            stamp: stamp.clone(),
            question: 1,
            label,
            field: None,
            files: vec![file("final.txt", b"complete")],
            retired: removed.clone(),
        };
        assert!(w.command(replace(Some("A".into()))).is_err());
        assert_eq!(w.view.decisions[0].images[0]["id"], removed[0]);
        w.command(replace(None)).unwrap();
        let images = &w.view.decisions[0].images;
        assert_eq!(images.len(), 8);
        assert!(images.iter().all(|item| item["id"] != removed[0]));
        assert_eq!(images[7]["name"], "final.txt");
    });
    assert!(trace.is_empty());
}

#[test]
fn reply_files_reject_oversized_drops_before_modifying_an_answer() {
    for (modern, mib) in [(false, 8), (true, 10)] {
        let mut data = vec![0; mib << 20];
        data[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        let bytes: Arc<[u8]> = data.into();
        let trace = fixture_with_files(true, modern, |w| {
            event(w, ask("size", 3));
            let stamp = &w.view.decisions[0].stamp.clone();
            let exact = || ReplyFile {
                id: Uuid::new_v4().to_string(),
                name: "edge.png".into(),
                bytes: bytes.clone(),
            };
            let drop_files = |files| attach(stamp, 1, None, None, files);
            let mut oversized = exact();
            let mut large = bytes.to_vec();
            large.push(0);
            oversized.bytes = large.into();
            assert!(w.command(drop_files(vec![oversized])).is_err());
            assert!(w.view.decisions[0].images.is_empty());
            w.command(drop_files(vec![exact(), exact()])).unwrap();
            assert!(
                w.command(drop_files(vec![file("extra.png", b"\x89PNG\r\n\x1a\n")]))
                    .is_err()
            );
            assert_eq!(w.view.decisions[0].images.len(), 2);
        });
        assert!(trace.is_empty());
    }
}

#[test]
fn reply_files_in_history_only_shorten_complete_descriptions_in_answers() {
    let uri = "session-file://4tMQKpxWI8vjCMYjY81LEoQkBFqhUHpu.png";
    let file = format!(r#"{uri} ("sample \"2\".png", 322 bytes)"#);
    // A decomposed accent is common in file names on macOS. Jcode quotes names with Rust Debug.
    let name = "Cafe\u{301}.txt";
    assert_eq!(
        reply_text(&format!("{uri} ({name:?}, 17 bytes)")),
        format!("[{name}]")
    );
    let record = json!({
        "questions":[{"question":format!("Compare {uri}")}],
        "answered_by":"client astra-zgx",
        "response":{
            "answers":[{"selected":["A"],"comments":{"A":file},"other":format!("Use {file} or {file}.")}],
            "fields":{"notes":file}
        }
    });
    let text = settlement(&record);
    assert_eq!(
        text,
        format!(
            "Answered\nCompare {uri}\nA · [sample \"2\".png]\nUse [sample \"2\".png] or [sample \"2\".png].\nnotes · [sample \"2\".png]"
        )
    );
    assert_eq!(record["response"]["fields"]["notes"], file);
    for literal in [
        uri.to_owned(),
        format!(r#"{uri} ("bad\u{{202e}}name.png", 12 bytes)"#),
        format!(r#"{uri} ("\u{{61}}.txt", 12 bytes)"#),
        format!(r#"{uri} ("../sample.png", 1 bytes)"#),
        format!(r#"{uri} ("sample.png", -1 bytes)"#),
        format!(r#"{uri} ("bad\nname.png", 3 bytes)"#),
        r#"session-file://manual.txt ("typed", 4 bytes)"#.into(),
    ] {
        assert_eq!(reply_text(&literal), literal);
    }
}
