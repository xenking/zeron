use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

fn setup(w: &mut Worker, root: &Path, route: &str, host: Option<&str>) {
    w.queue_markers = Some(input::QueueMarkers {
        root: root.into(),
        host: session_scope(route, host),
    });
    w.view.host_id = host.map(str::to_owned);
}

fn card(w: &Worker, state: &mut Value) {
    let d = &w.view.decisions[0];
    let mut card = json!(d);
    card["source"] = state["token"].clone();
    card["saved_input"] = d.draft.as_ref().unwrap().values();
    card["can_attach"] = json!(true);
    state["j"]["decisions"] = json!([card]);
}

fn save(w: &Worker, trace: &[Value]) {
    let d = &w.view.decisions[0];
    let draft = d.draft.as_ref().unwrap();
    for action in trace {
        assert_ne!(action["op"], "decision");
        if action["op"] == "ask_draft" {
            let arg = &action["arg"];
            assert_eq!(arg["stamp"], d.stamp);
            draft
                .edit(d, arg["key"].as_str().unwrap(), &arg["value"])
                .unwrap();
        }
    }
    draft.flush(true).unwrap();
}

fn reply(w: &mut Worker, trace: &[Value]) {
    let mut actions = trace.iter().filter(|c| c["op"] == "decision");
    let answer = &actions.next().unwrap()["arg"]["votes"][0];
    assert!(actions.next().is_none());
    w.decide(vec![serde_json::from_value(answer.clone()).unwrap()])
        .unwrap();
}

fn png() -> tempfile::NamedTempFile {
    gray_png(127)
}

fn gray_png(pixel: u8) -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut encoder = png::Encoder::new(file.as_file(), 1, 1);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let mut image = encoder.write_header().unwrap();
    image.write_image_data(&[pixel]).unwrap();
    image.finish().unwrap();
    file
}

#[test]
fn local_restart_restores_multi_select_notes_and_embedded_images_without_openrig_or_resend() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("private");
    let mut request = ask("resume", 4);
    request["questions"][0]["multi_select"] = json!(true);
    request["questions"][0]["options"][1]["label"] = json!("Hidden offer");
    request["questions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"question":"Second","options":[{"label":"Next"}],"allow_other":true}));
    let mut old_stamp = String::new();
    let mut old_image = String::new();
    let first = fixture(true, |w| {
        setup(w, &root, "route", None);
        event(w, request.clone());
        old_stamp = w.view.decisions[0].stamp.clone();
        native::window(|app, state, trace| {
            card(w, state);
            native::publish(app, state);
            app.click("#ask-option-1-1");
            app.click("#ask-comment-1-2");
            app.frames(12);
            app.fill(&format!("#comment-{old_stamp}-1-2"), "My note");
            app.frames(8);
            app.click("#ask-tab-2");
            app.frames(8);
            app.fill("#ask-other-2", "A separate answer");
            app.frames(12);
            save(w, &trace.borrow());
        });
        let file = png();
        w.answer_image(&old_stamp, 1, Some("Hidden offer".into()), file.path())
            .unwrap();
        old_image = w.view.decisions[0].images[0]["id"].as_str().unwrap().into();
        w.answer_image(&old_stamp, 2, None, file.path()).unwrap();
        drop(file);
    });
    assert!(first.is_empty());
    for file in fs::read_dir(&root).unwrap() {
        let file = file.unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
        let contents = fs::read_to_string(file.path()).unwrap();
        for private in [
            "Hidden offer",
            "Choose",
            "root > lead > leaf",
            "call-resume",
            "ask:resume",
            "Second",
            &old_stamp,
        ] {
            assert!(!contents.contains(private));
        }
    }
    let requests = fixture(true, |w| {
        setup(w, &root, "route", None);
        event(w, request.clone());
        let d = w.view.decisions[0].clone();
        assert_ne!(d.stamp, old_stamp);
        assert_eq!(d.images.len(), 2);
        assert_ne!(d.images[0]["id"], old_image);
        assert!(w.remove_answer_image(&d.stamp, &old_image).is_err());
        assert!(!json!(d).to_string().contains("My note"));
        native::window(|app, state, trace| {
            card(w, state);
            native::publish(app, state);
            assert_eq!(app.text("#ask-other-2"), "A separate answer");
            assert!(
                !trace
                    .borrow()
                    .iter()
                    .any(|c| c["op"] == "decision" || c["op"] == "ask_draft")
            );
            app.click("#ask-tab-1");
            app.frames(10);
            assert_eq!(app.text(&format!("#comment-{}-1-2", d.stamp)), "My note");
            app.click("#ask-tab-3");
            app.frames(10);
            app.click(&format!("#submit-{}", d.stamp));
            app.frames(12);
            reply(w, &trace.borrow());
        });
        // An input callback racing the successful answer cannot revive it.
        let old = d.draft.as_ref().unwrap();
        old.edit(&d, "o1", &json!("late")).unwrap();
        old.flush(true).unwrap();
    });
    assert_eq!(requests.len(), 1);
    let answers = &requests[0]["response"]["answers"];
    assert_eq!(answers[0]["selected"], json!(["A", "Hidden offer"]));
    assert_eq!(answers[0]["comments"]["Hidden offer"], "My note");
    assert_eq!(
        answers[0]["comment_images"]["Hidden offer"][0][0],
        "image/png"
    );
    assert_eq!(answers[1]["other"], "A separate answer");
    assert_eq!(answers[1]["other_images"][0][0], "image/png");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn restart_keeps_form_edits_and_explicit_clears_but_never_defaults_or_sensitive_data() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("private");
    let mut request = ask("form", 7);
    request["questions"] = json!([]);
    request["body"] = json!(
        jcode_applet_types::compile_express(
            r#"root = Card("Private release", [
        Input("name","Changes",{"field":{"label":"Name","required":true,"default":"Unedited"}}),
        Input("n","Count",{"field":{"label":"Runs","mode":"number","min":1,"max":8,"default":2}}),
        Select("targets", [{"label":"Mac","value":"apple"},{"label":"Linux","value":"linux"}],
            {"field":{"label":"Targets","mode":"multiple","required":true,"default":["apple"]}}),
        Select("channel", [{"label":"Beta","value":"preview"},{"label":"Stable","value":"release"}],
            {"field":{"label":"Channel","mode":"dropdown","default":"preview"}}),
        Input("secret","API key",{"field":{"label":"Credential"}}),
        Input("extra","Access token",{"field":{"label":"Value"}})
    ])"#
        )
        .unwrap()
    );
    let trace = fixture(true, |w| {
        setup(w, &root, "route", None);
        event(w, request.clone());
        native::window(|app, state, trace| {
            card(w, state);
            native::publish(app, state);
            let id = |key| format!("#decision-{}-{key}", w.view.decisions[0].stamp);
            app.fill(&id("n"), "11");
            app.fill(&id("secret"), "do not store");
            app.fill(&id("extra"), "private by placeholder");
            app.click(r#"role:checkbox "Mac""#);
            app.click(r#"role:checkbox "Linux""#);
            app.click(r#"role:button "Clear selection""#);
            app.frames(12);
            save(w, &trace.borrow());
        });
    });
    assert!(trace.is_empty());
    let file = fs::read_dir(&root).unwrap().next().unwrap().unwrap().path();
    let contents = fs::read_to_string(file).unwrap();
    for private in [
        "Unedited",
        "apple",
        "linux",
        "do not store",
        "private by placeholder",
        "release",
        "Private release",
        "secret",
        "targets",
    ] {
        assert!(!contents.contains(private));
    }
    let requests = fixture(true, |w| {
        setup(w, &root, "route", None);
        event(w, request);
        native::window(|app, state, trace| {
            card(w, state);
            native::publish(app, state);
            let stamp = &w.view.decisions[0].stamp;
            let id = |key| format!("#decision-{stamp}-{key}");
            assert_eq!(app.text(&id("n")), "11");
            assert_eq!(app.text(&id("secret")), "API key");
            assert_eq!(app.text(&id("extra")), "Access token");
            let submit = format!("#submit-{stamp}");
            app.click(&submit);
            app.frames(12);
            assert!(app.tree().contains("Maximum 8"));
            assert!(!trace.borrow().iter().any(|c| c["op"] == "decision"));
            app.fill(&id("n"), "3");
            app.click(&submit);
            app.frames(12);
            reply(w, &trace.borrow());
        });
    });
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0]["response"]["fields"],
        json!({"name":"Unedited","n":3,"targets":["linux"]})
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn failed_answer_write_retries_on_shutdown_without_repeating_on_each_frame() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profile");
    assert!(
        fixture(true, |w| {
            setup(w, &root, "route", None);
            event(w, ask("ask-only", 1));
            let card = &w.view.decisions[0];
            let draft = card.draft.as_ref().unwrap();
            draft.edit(card, "o1", &json!("latest")).unwrap();
            let held = dir.path().join("original");
            std::fs::rename(&root, &held).unwrap();
            std::fs::write(&root, b"occupied").unwrap();
            assert!(draft.flush(true).is_err());
            draft.flush(false).unwrap();
            std::fs::remove_file(&root).unwrap();
            std::fs::rename(held, &root).unwrap();
            draft.flush(true).unwrap();
        })
        .is_empty()
    );
    assert!(
        fixture(true, |w| {
            setup(w, &root, "route", None);
            event(w, ask("ask-only", 1));
            assert_eq!(
                w.view.decisions[0].draft.as_ref().unwrap().values()["o1"],
                "latest"
            );
        })
        .is_empty()
    );
}

#[test]
fn exact_host_route_session_and_request_are_required_and_unverified_remote_is_excluded() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profile");
    let offer = ask("one", 9);
    assert!(
        fixture(false, |w| {
            setup(w, &root, "route", Some("host"));
            event(w, offer.clone());
            let d = &w.view.decisions[0];
            let draft = d.draft.as_ref().unwrap();
            draft.edit(d, "o1", &json!("right answer")).unwrap();
            for wrong in [
                ("s1", json!([1, 2])),
                ("s1", json!([3])),
                ("n1-9", json!("x")),
                ("o2", json!("x")),
                ("o1", json!(false)),
                ("f1", json!("x")),
                ("p", json!(4)),
            ] {
                assert!(draft.edit(d, wrong.0, &wrong.1).is_err());
            }
            let img = png();
            w.answer_image(&d.stamp.clone(), 1, None, img.path())
                .unwrap();
        })
        .is_empty()
    );
    for (local, host, route, session, id) in [
        (false, Some("foreign"), "route", "root", "one"),
        (false, Some("host"), "elsewhere", "root", "one"),
        (false, Some("host"), "route", "elsewhere", "one"),
        (false, Some("host"), "route", "root", "elsewhere"),
        (false, None, "route", "root", "one"),
        (true, Some("host"), "route", "root", "one"),
    ] {
        assert!(
            fixture(local, |w| {
                setup(w, &root, route, host);
                w.view.session_id = Some(session.into());
                let mut other = offer.clone();
                other["session_id"] = json!(session);
                other["request_id"] = json!(id);
                event(w, other);
                let d = &w.view.decisions[0];
                assert_eq!(d.draft.is_none(), host.is_none());
                assert!(
                    d.draft
                        .as_ref()
                        .is_none_or(|draft| draft.values() == json!({}))
                );
                assert!(d.images.is_empty());
            })
            .is_empty()
        );
    }
    assert!(
        fixture(false, |w| {
            setup(w, &root, "route", Some("host"));
            w.view.read_only = true;
            event(w, offer.clone());
            assert!(w.view.decisions[0].draft.is_none());
            assert!(w.view.decisions[0].images.is_empty());
        })
        .is_empty()
    );
    assert!(
        fixture(false, |w| {
            setup(w, &root, "route", Some("host"));
            event(w, offer.clone());
            let d = w.view.decisions[0].clone();
            assert_eq!(d.draft.as_ref().unwrap().values()["o1"], "right answer");
            assert_eq!(d.images.len(), 1);
            w.remove_answer_image(&d.stamp, d.images[0]["id"].as_str().unwrap())
                .unwrap();
            event(w, approval("consent", 1, false));
            assert!(w.view.decisions[1].draft.is_none());
        })
        .is_empty()
    );
    assert!(
        fixture(false, |w| {
            setup(w, &root, "route", Some("host"));
            event(w, offer.clone());
            assert!(w.view.decisions[0].images.is_empty());
            assert_eq!(
                w.view.decisions[0].draft.as_ref().unwrap().values()["o1"],
                "right answer"
            );
            event(
                w,
                json!({"ev":"ask_closed","session_id":"root","request_id":"one",
            "closure":{"outcome":"answered","by":"another client"}}),
            );
        })
        .is_empty()
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn different_revision_tool_or_wording_retires_inputs_and_cannot_retarget_an_image() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profile");
    let offer = ask("one", 12);
    for (key, value) in [
        ("/revision", json!(13)),
        ("/tool_call_id", json!("new-call")),
        ("/questions/0/question", json!("Completely different")),
        ("/questions/0/options/0/label", json!("New label")),
        ("/requester_label", json!("Other agent")),
    ] {
        assert!(
            fixture(true, |w| {
                setup(w, &root, "route", None);
                event(w, offer.clone());
                let d = w.view.decisions[0].clone();
                d.draft
                    .as_ref()
                    .unwrap()
                    .edit(&d, "s1", &json!([1]))
                    .unwrap();
                w.answer_image(&d.stamp, 1, Some("A".into()), png().path())
                    .unwrap();
            })
            .is_empty()
        );
        let mut changed = offer.clone();
        *changed.pointer_mut(key).unwrap() = value;
        for request in [changed, offer.clone()] {
            assert!(
                fixture(true, |w| {
                    setup(w, &root, "route", None);
                    event(w, request);
                    let d = &w.view.decisions[0];
                    assert_eq!(d.draft.as_ref().unwrap().values(), json!({}), "{key}");
                    assert!(d.images.is_empty(), "{key}");
                })
                .is_empty()
            );
        }
    }
}

#[test]
fn failed_validation_keeps_private_form_draft_until_explicit_discard() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profile");
    let mut request = ask("details", 7);
    request["questions"] = json!([]);
    request["body"] = json!({"type":"stack","children":[
        {"type":"input","bind":"n","field":{"label":"Count","mode":"number","required":true,"min":1,"max":5}},
        {"type":"toggle","bind":"ok","field":{"label":"Proceed"}}
    ]});
    assert!(
        fixture(true, |w| {
            setup(w, &root, "route", None);
            event(w, request.clone());
            let d = &w.view.decisions[0];
            let draft = d.draft.as_ref().unwrap();
            draft.edit(d, "f1", &json!("9")).unwrap();
            draft.edit(d, "f2", &json!(true)).unwrap();
            let invalid = Vote {
                choice: None,
                fields: Some([("n".into(), json!(9))].into()),
                ..vote(w, "ask:details", "")
            };
            assert!(w.decide(vec![invalid]).is_err());
        })
        .is_empty()
    );
    let requests = fixture(true, |w| {
        setup(w, &root, "route", None);
        event(w, request);
        assert_eq!(
            w.view.decisions[0].draft.as_ref().unwrap().values(),
            json!({"f1":"9","f2":true})
        );
        let decline = Vote {
            choice: None,
            decline: true,
            ..vote(w, "ask:details", "")
        };
        w.decide(vec![decline]).unwrap();
    });
    assert_eq!(requests.len(), 1);
    assert!(requests[0]["response"]["fields"].is_null());
    assert!(requests[0]["response"]["answers"].is_null());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn image_picker_waits_for_success_then_selects_the_option_and_reviews_image_only_answers() {
    let dir = tempfile::tempdir().unwrap();
    let requests = fixture(true, |w| {
        setup(w, &dir.path().join("profile"), "route", None);
        let mut request = ask("images", 1);
        request["questions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"question":"Second","options":[{"label":"Next"}],"allow_other":true}));
        event(w, request);
        native::window(|app, state, trace| {
            card(w, state);
            native::publish(app, state);
            app.click("#ask-comment-1-2");
            app.frames(8);
            app.click("#ask-attach-1-2");
            app.frames(8);
            assert!(
                trace
                    .borrow()
                    .iter()
                    .any(|c| c["arg"]["kind"] == "answer_image" && c["arg"]["label"] == "B")
            );
            assert!(!trace.borrow().iter().any(|c| c["op"] == "ask_draft"));
            app.click("#ask-tab-2");
            app.frames(8);
            app.click("#ask-option-2-1");
            app.frames(8);
            trace.borrow_mut().clear();
            let stamp = w.view.decisions[0].stamp.clone();
            w.answer_image(&stamp, 1, Some("B".into()), png().path())
                .unwrap();
            w.answer_image(&stamp, 2, None, png().path()).unwrap();
            card(w, state);
            native::publish(app, state);
            app.click("#ask-tab-3");
            app.frames(12);
            let tree = app.tree();
            assert!(
                tree.contains("Image attached") && !tree.contains("Unanswered"),
                "{tree}"
            );
            save(w, &trace.borrow());
            assert_eq!(
                w.view.decisions[0].draft.as_ref().unwrap().values()["s1"],
                json!([2])
            );
            app.click(&format!("#submit-{stamp}"));
            app.frames(12);
            reply(w, &trace.borrow());
        });
    });
    assert_eq!(requests.len(), 1);
    let answers = &requests[0]["response"]["answers"];
    assert_eq!(answers[0]["selected"], json!(["B"]));
    assert_eq!(answers[1]["selected"], json!([]));
    assert_eq!(answers[1]["other_images"][0][0], "image/png");
}

#[test]
fn restored_photos_and_notes_follow_only_active_answers_in_review_and_on_the_wire() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("private");
    let mut request = ask("pictures", 1);
    let mut multi = request["questions"][0].clone();
    multi["multi_select"] = json!(true);
    let mut empty = multi.clone();
    multi["question"] = json!("Multiple");
    empty["question"] = json!("Skip");
    request["questions"]
        .as_array_mut()
        .unwrap()
        .extend([multi, empty]);
    let inactive = gray_png(0);
    let active = png();
    let first = fixture(true, |w| {
        setup(w, &root, "route", None);
        event(w, request.clone());
        let d = w.view.decisions[0].clone();
        let draft = d.draft.as_ref().unwrap();
        draft.edit(&d, "s1", &json!([2])).unwrap();
        draft.edit(&d, "s2", &json!([1, 2])).unwrap();
        draft.edit(&d, "s3", &json!(0)).unwrap();
        for question in 1..=3 {
            draft
                .edit(&d, &format!("n{question}-1"), &json!("Private A"))
                .unwrap();
            w.answer_image(&d.stamp, question, Some("A".into()), inactive.path())
                .unwrap();
        }
        w.answer_image(&d.stamp, 1, None, inactive.path()).unwrap();
        w.answer_image(&d.stamp, 2, Some("B".into()), active.path())
            .unwrap();
        w.answer_image(&d.stamp, 2, None, active.path()).unwrap();
    });
    assert!(first.is_empty());
    let requests = fixture(true, |w| {
        setup(w, &root, "route", None);
        event(w, request);
        native::window(|app, state, trace| {
            card(w, state);
            native::publish(app, state);
            assert!(app.tree().contains("Not included"));
            app.click("#ask-tab-2");
            app.frames(10);
            app.click("#ask-option-2-1");
            app.frames(10);
            app.click("#ask-tab-4");
            app.frames(10);
            let tree = app.tree();
            assert!(tree.contains("Unanswered"));
            assert!(!tree.contains("Private A") && !tree.contains("Not included"));
            assert!(!tree.contains(inactive.path().file_name().unwrap().to_str().unwrap()));
            assert!(tree.contains(active.path().file_name().unwrap().to_str().unwrap()));
            app.click(&format!("#submit-{}", w.view.decisions[0].stamp));
            app.frames(12);
            reply(w, &trace.borrow());
        });
    });
    assert_eq!(requests.len(), 1);
    let answers = &requests[0]["response"]["answers"];
    assert_eq!(answers[0], json!({"selected":["B"]}));
    let active_image = json!([
        "image/png",
        STANDARD.encode(fs::read(active.path()).unwrap())
    ]);
    assert_eq!(
        answers[1],
        json!({"selected":["B"],"comment_images":{"B":[active_image]},"other_images":[active_image]})
    );
    assert_eq!(answers[2], json!({"selected":[]}));
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn invalid_or_untrusted_files_cannot_supply_an_answer() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profile");
    let request = ask("trusted", 2);
    fixture(true, |w| {
        setup(w, &root, "route", None);
        event(w, request.clone());
        let d = &w.view.decisions[0];
        d.draft
            .as_ref()
            .unwrap()
            .edit(d, "s1", &json!([1]))
            .unwrap();
    });
    let path = fs::read_dir(&root).unwrap().next().unwrap().unwrap().path();
    let ignore = || {
        assert!(
            fixture(true, |w| {
                setup(w, &root, "route", None);
                event(w, request.clone());
                let d = &w.view.decisions[0];
                assert_eq!(d.draft.as_ref().unwrap().values(), json!({}));
            })
            .is_empty()
        )
    };
    let original = fs::read(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    ignore();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let target = dir.path().join("outside");
    fs::rename(&path, &target).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    ignore();
    fs::remove_file(&path).unwrap();
    fs::rename(&target, &path).unwrap();
    let mut file: Value = serde_json::from_slice(&original).unwrap();
    file["data"]["s1"] = json!([99]);
    fs::write(&path, file.to_string()).unwrap();
    ignore();
}
