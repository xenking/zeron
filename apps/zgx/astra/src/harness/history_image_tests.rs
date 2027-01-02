use super::*;
use crate::harness::replay_tests::{exercise, exercise_pages};

fn event(w: &mut Worker, value: Value) {
    w.event(serde_json::from_value(value).unwrap());
}

fn id(n: usize) -> String {
    format!("img_{n:032x}")
}

fn picture(n: usize, call: Option<&str>) -> Value {
    let key = id(n);
    let mut image = json!({"media_type":"image/png","data":format!("jcode-lazy:{key}"),
        "session_image":{"image_id":key,"ordinal":n},
        "source":{"kind":"user_input"},"anchor":{"kind":"user_prompt","ordinal":0}});
    if let Some(call) = call {
        image["source"] = json!({"kind":"tool_result","tool_name":"read"});
        image["anchor"] = json!({"kind":"tool_call","id":call});
        image["label"] = json!(format!("/private/demo/view.png [#{key}]"));
    }
    image
}

fn page(_: &Value) -> Value {
    let mut boundary = picture(3, Some("previous"));
    boundary["history_message_index"] = json!(0);
    let mut generated = picture(11, None);
    generated["source"] = json!({"kind":"other","role":"assistant"});
    generated["anchor"] = Value::Null;
    generated["history_message_index"] = json!(1);
    let records = [
        json!({"message":{"id":"first","role":"user","content":"Before","author":{"kind":"agent","session":"child"}},"images":[boundary]}),
        json!({"message":{"id":"second","role":"user","content":format!("Compare [#{}] to [#{}]",id(7),id(4))},
                "images":[picture(4,None),picture(7,None)]}),
        json!({"message":{"id":"tool","role":"tool","content":"OK","tool":{"id":"read","name":"read"}},
                "images":[picture(8,Some("read")),generated]}),
    ];
    let parts: Vec<_> = records
        .iter()
        .enumerate()
        .rev()
        .map(|(i, record)| {
            let data = record.to_string();
            json!({"index":i,"start":0,"total":data.len(),"text":data})
        })
        .collect();
    json!({"ev":"history_page","session_id":"s","fragments":parts,"before":null})
}

#[test]
fn history_images_preserve_boundaries_and_live_identity_after_reload() {
    exercise_pages(false, page, |w| {
        let mut live = picture(8, Some("read"));
        live["data"] = json!("inline-secret");
        let pane = json!({"ev":"side_pane_images","session_id":"s","images":[live]});
        event(w, pane.clone());
        event(
            w,
            json!({"ev":"tool_done","session_id":"s","call_id":"read","name":"read","output":"OK"}),
        );
        event(w, pane.clone());
        assert_eq!(w.view.rows.len(), 1);
        assert_eq!(w.view.rows[0].images.len(), 1);
        let src = w.view.rows[0].images[0].src.clone();
        for _ in 0..2 {
            w.history(false).unwrap();
            event(w, pane.clone());
            let rows = json!(w.view.rows);
            assert_eq!(w.view.rows.len(), 5);
            assert_eq!(rows[0]["role"], "assistant");
            assert_eq!(rows[0]["images"][0]["tool"], true);
            assert_eq!(rows[1]["id"], "first");
            assert_eq!(rows[2]["text"], "Compare [#image 7] to [#image 4]");
            assert_eq!(rows[2]["images"][0]["ordinal"], 4);
            assert_eq!(rows[2]["images"][1]["ordinal"], 7);
            assert_eq!(rows[3]["images"][0]["name"], "view.png");
            assert_eq!(rows[3]["images"][0]["src"], src);
            assert_eq!(w.view.rows[3].images.len(), 1);
            assert_eq!(rows[4]["images"][0]["ordinal"], 11);
            assert!(rows[4]["images"][0]["tool"].is_null());
            let shown = rows.to_string();
            for private in ["img_", "inline-secret", "jcode-lazy:", "/private/demo"] {
                assert!(!shown.contains(private));
            }
        }
    });
}

#[test]
fn history_images_reverse_delivery_links_the_right_user_and_ignores_duplicates() {
    exercise(|w| {
        w.append("user", "First [#image 1]".into());
        w.append("user", "Second [image 2] and [#image 1]".into());
        let first = json!({"ev":"user_image_ids","session_id":"s","image_ids":[id(1)],
            "image_ordinals":[1],"original_content":"First [#image 1]","content":format!("First [#{}]",id(1))});
        let second = json!({"ev":"user_image_ids","session_id":"s","image_ids":[id(12),id(6)],
            "image_ordinals":[12,6],"original_content":"Second [image 2] and [#image 1]",
            "content":format!("Second [#{}] and [#{}]",id(6),id(12))});
        let mut wrong = second.clone();
        wrong["session_id"] = json!("other");
        event(w, wrong);
        assert!(w.view.rows[1].images.is_empty());
        event(w, second.clone());
        event(w, first);
        event(w, second);
        assert_eq!(w.view.rows[0].text, "First [#image 1]");
        assert_eq!(w.view.rows[1].text, "Second [#image 6] and [#image 12]");
        let rows = json!(w.view.rows);
        assert_eq!(rows[1]["images"][0]["ordinal"], 12);
        assert_eq!(rows[1]["images"][1]["ordinal"], 6);
        assert_eq!(w.view.rows[1].images.len(), 2);
        assert!(!rows.to_string().contains("img_"));
    });
}

#[test]
fn history_image_captionless_peer_and_queue_receipts_each_make_one_row() {
    exercise(|w| {
        let receipt = |n| {
            json!({"ev":"user_image_ids","session_id":"s","original_content":"",
            "content":format!("[#{}]",id(n)), "image_ids":[id(n)],"image_ordinals":[n]})
        };
        let mut invalid = receipt(3);
        invalid["image_ids"] = json!(["not-an-image"]);
        event(w, invalid);
        event(w, receipt(2));
        event(w, receipt(2));
        assert_eq!(w.view.rows.len(), 1);
        assert_eq!(w.view.rows[0].role, "user");
        assert_eq!(w.view.rows[0].images[0].src, handle(&id(2)));
        w.append("user", String::new());
        event(w, receipt(3));
        assert_eq!(w.view.rows.len(), 2);
        assert_eq!(w.view.rows[1].images[0].src, handle(&id(3)));
        assert!(w.view.rows.iter().all(|row| row.text.is_empty()));
    });
}

#[test]
fn history_image_receipt_is_scoped_to_accepted_submission_in_either_order() {
    for early in [true, false] {
        let trace = exercise(|w| {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("test.png");
            std::fs::write(&file, b"synthetic").unwrap();
            w.append("user", "Look".into());
            w.submit(
                "Look".into(),
                "send",
                None,
                vec![file],
                None,
                vec![],
                vec![],
                Default::default(),
            )
            .unwrap();
            let receipt = json!({"ev":"user_image_ids","session_id":"s","original_content":"Look",
                "content":format!("Look [#{}]",id(17)),"image_ids":[id(17)],"image_ordinals":[17]});
            let accepted = json!({"ev":"message_accepted","session_id":"s"});
            if early {
                event(w, receipt);
                assert_eq!(w.view.rows.len(), 1);
                event(w, accepted);
            } else {
                event(w, accepted);
                event(w, receipt);
            }
            assert!(w.view.rows[0].images.is_empty());
            let row = &w.view.rows[1];
            assert_eq!(row.text, "Look");
            assert_eq!(row.images[0].ordinal, 17);
            assert_eq!(row.images[0].src, handle(&id(17)));
            assert!(row.pending_images.is_none());
            assert!(!json!(row).to_string().contains("img_"));
        });
        assert_eq!(
            trace.iter().filter(|r| r["req"] == "send_message").count(),
            1
        );
    }
}

#[test]
fn history_images_same_caption_after_text_and_separate_steers() {
    exercise(|w| {
        let steer = |n| {
            json!({"ev":"soft_interrupt_injected","session_id":"s",
            "point":"turn_start","content":"Same","client_ids":[format!("client-{n}")]})
        };
        w.append("user", "Same".into());
        w.append("assistant", "Done".into());
        event(w, steer(2)); // Text only. The next two prompts both carry images.
        for n in [3, 4] {
            event(w, steer(n));
            event(
                w,
                json!({"ev":"user_image_ids","session_id":"s","original_content":"Same",
                "content":format!("Same [#{}]",id(n)), "image_ids":[id(n)],"image_ordinals":[n]}),
            );
        }
        assert_eq!(w.view.rows.len(), 5);
        assert!(w.view.rows[..3].iter().all(|row| row.images.is_empty()));
        assert_eq!(w.view.rows[3].images[0].src, handle(&id(3)));
        assert_eq!(w.view.rows[4].images[0].src, handle(&id(4)));
    });
}

#[test]
fn history_images_do_not_follow_forged_markers_past_turns_or_private_tools() {
    exercise(|w| {
        let mut text = format!("Unverified [#{}]", id(77));
        labels(&mut text, &[]);
        assert_eq!(text, "Unverified [Image]");
        w.append("user", "Same".into());
        w.append("assistant", "Done".into());
        event(
            w,
            json!({"ev":"user_image_ids","session_id":"s","original_content":"Same",
            "content":format!("Same [#{}]",id(1)),"image_ids":[id(1)]}),
        );
        let mut memory = picture(3, Some("m"));
        memory["source"]["tool_name"] = json!("memory");
        event(
            w,
            json!({"ev":"side_pane_images","session_id":"s","images":[memory]}),
        );
        event(
            w,
            json!({"ev":"side_pane_images","session_id":"other","images":[picture(4,Some("other"))]}),
        );
        assert_eq!(w.view.rows.len(), 2);
        let mut wrong = picture(2, Some("call"));
        wrong["data"] = json!(format!("jcode-lazy:{}", id(1)));
        let mut group = Vec::new();
        push(&mut group, serde_json::from_value(wrong).unwrap());
        assert!(group.is_empty());
        assert!(w.view.rows.iter().all(|r| r.images.is_empty()));
    });
}
