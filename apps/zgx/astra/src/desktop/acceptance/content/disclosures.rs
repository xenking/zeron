//! Test what reaches the native renderer and its isolated clipboard.
use super::*;
use crate::harness::Row;

#[test]
fn citation_markup_keeps_the_single_real_destination_and_literal_code() {
    let marker = "\u{e200}cite\u{e202}turn1view0\u{e201}";
    let url = "https://example.invalid/docs/a_(b)";
    let source = format!("Résumé.{marker} [Source]({url})\n\n```txt\n{marker}\n```");
    let mut ui = content(&source, "assistant", Value::Null);
    wait(&mut ui, "Copy code");
    ui.app.frames(24);
    let node = ui.app.target("#transcript >> .message-assistant").unwrap();
    assert!(ui.app.ui.select_all_text(node));
    let html = ui.app.ui.selected_html();
    assert_eq!(html.matches("href=").count(), 1, "{html}");
    assert!(html.contains(&format!("href=\"{url}\"")), "{html}");
    let text = ui.app.ui.selected_text();
    assert!(text.contains("Résumé. Source"), "{text}");
    assert_eq!(text.matches(marker).count(), 1, "{text}");
    ui.app.click(r#"role:button "Copy code""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard().trim(), marker);
    assert_eq!(ui.app.error(), None);
    ui.capture("citation-source-and-code");
}

#[test]
fn replay_masks_reads_and_writes_before_rendering_and_copy() {
    for (action, role, label) in [
        ("auto_recalled", "memory", "Memory read"),
        ("saved", "tool", "Memory write"),
    ] {
        let mut message = json!({"role":role,"content":"synthetic-private-result",
            "memory":{"action":action,"query":"synthetic-private-query",
                "items":[{"id":"synthetic-private-id","content":"synthetic-private-item"}]}});
        if role == "tool" {
            message["tool"] = json!({"name":"memory","id":"mem","input":"synthetic-private-input"});
        }
        let row = Row::replay_for_test(message);
        let mut ui = content(&row.text, &row.role, row.detail.clone());
        let description = format!("{label} · {action} · 1");
        assert!(
            !ui.desk
                .borrow()
                .state()
                .to_string()
                .contains("synthetic-private")
        );
        wait(&mut ui, &description);
        assert!(ui.app.host.run_command("results"));
        wait(&mut ui, "Copy memory");
        ui.app.frames(20);
        let tree = ui.app.tree();
        assert!(!tree.contains("synthetic-private"));
        assert!(tree.matches(&description).count() >= 2, "{tree}");
        assert!(tree.contains("Content hidden"));
        ui.capture(&format!("masked-{action}"));
        ui.app.click(r#"role:button "Copy memory""#);
        assert_eq!(
            ui.app.desktop.as_ref().unwrap().clipboard(),
            "Content hidden"
        );
        assert_eq!(ui.app.error(), None);
    }
}

#[test]
fn reordered_pastes_replay_in_place_and_copy_the_entire_prompt() {
    let first = "first\n".repeat(12);
    let second = "second\n".repeat(12);
    let row = Row::replay_for_test(json!({"role":"user",
        "content":"edited [#paste 9] between [#paste 4] end",
        "attachments":[{"type":"pasted_text","anchor":4,"text":first},
                       {"type":"pasted_text","anchor":9,"text":second}]}));
    let expected = format!("edited {second} between {first} end");
    assert_eq!(row.text, expected);
    let mut ui = content(&row.text, &row.role, row.detail.clone());
    ui.app.frames(24);
    assert!(!ui.app.tree().contains("[#paste"));
    let expand = r#"role:button "Expand message""#;
    if ui.app.find(expand).is_some() {
        ui.app.click(expand);
        ui.app.frames(30);
    }
    ui.app.hover("#transcript >> .message-user");
    ui.app.frames(24);
    assert!(ui.app.find(r#"role:button "Copy message""#).is_none());
    assert_eq!(
        // Native text selection follows the rendered Markdown, which drops
        // one leading separator after a pasted paragraph's final newline.
        copy_message_selection(&mut ui, "#transcript >> .message-user"),
        format!("edited {second}between {first}end")
    );
    assert_eq!(ui.app.error(), None);
}

#[test]
fn pinned_only_dictation_disclosure_keeps_the_real_transcript_anchor() {
    for width in [1320, 700] {
        check_history_disclosure(width);
    }
}

fn check_history_disclosure(width: u32) {
    let words = "Keep all the details in this voice note. ".repeat(65) + "Final spoken word.";
    let source = jcode_session_types::wrap_transcription(&format!("[#image 7] {words}"));
    let row = Row::replay_for_test(json!({"role":"user","id":"spoken","content":source}));
    let mut ui = content(&row.text, &row.role, row.detail.clone());
    let size = ui.app.ui.runtime.signal((width as f32, 846.));
    ui.app.host.window_size(size);
    ui.app.ui.scene.borrow_mut().resize(width as f32, 846.);
    let capture = |ui: &mut Window, label: &str| {
        let name = if width == 1320 {
            label.to_string()
        } else {
            format!("{label}-{width}")
        };
        crate::ui_tests::capture(&mut ui.app, &name, width, 846);
    };
    let mut state = ui.desk.borrow().state();
    assert_eq!(ui.desk.borrow().tab().harness.view.rows[0].text, source);
    assert_eq!(state["j"]["rows"][0]["dictated"], true);
    state["bookmark_key"] = json!("host:chat");
    state["draft"]["text"] = json!("Keep my edits");
    state["j"]["rows"]
        .as_array_mut()
        .unwrap()
        .extend((0..75).map(
            |i| json!({"id":format!("answer-{i}"),"role":"assistant","text":format!("Answer {i}")}),
        ));
    let publish = |app: &mut TestApp, state: &Value| {
        app.host
            .shared("astra", Lua::Nil)
            .set(Lua::from_json(&state.to_string()).unwrap());
        app.frames(40);
        assert_eq!(app.error(), None);
    };
    publish(&mut ui.app, &state);
    ui.app.scroll("#transcript", -50_000.);
    ui.app.frames(48);
    assert!(ui.app.find("#pinned-dictation").is_none());
    let tree = ui.app.tree();
    assert!(!tree.contains("<transcription>") && !tree.contains("Expand message"));
    assert!(ui.app.bounds("#transcript >> .message-user").height > 160.);
    capture(&mut ui, "dictation-inline");
    ui.app.scroll("#transcript", 50_000.);
    ui.app.frames(44);
    ui.app.scroll("#transcript", -1100.);
    ui.app.frames(44);
    capture(&mut ui, "dictation-compact");
    let visible = ui
        .app
        .texts()
        .into_iter()
        .find(|s| {
            s.starts_with("Answer ") && {
                let selector = format!(r#"~"{s}""#);
                if ui.app.find(&selector).is_none() {
                    return false;
                }
                let y = ui.app.bounds(&selector).y;
                y > 380. && y < 590.
            }
        })
        .unwrap();
    let landmark = format!(r#"~"{visible}""#);
    let y = ui.app.bounds(&landmark).y;
    let anchor = ui.app.host.shared("chat.transcript.anchor", Lua::Nil);
    let current = anchor.get().to_json();
    assert_ne!(current, "null");
    let compact = ui.app.bounds("#pinned-dictation");
    assert!(
        compact.height < 90. && compact.x + compact.width <= width as f32,
        "{compact:?}"
    );
    let check = |app: &mut TestApp, stage: &str| {
        app.frames(32);
        assert_eq!(app.error(), None);
        assert_eq!(app.text("#draft"), "Keep my edits");
        let measured = app.bounds(&landmark).y;
        assert_eq!(anchor.get().to_json(), current);
        eprintln!("dictation {width} {stage} {visible} y={measured} initial={y}");
        assert!((measured - y).abs() <= 2., "{stage}: {y} -> {measured}");
    };
    ui.app.click("#pinned-dictation-toggle");
    check(&mut ui.app, "open");
    assert!(ui.app.bounds("#pinned-dictation").height > compact.height);
    assert_eq!(
        ui.app.text("#pinned-dictation-body"),
        format!("[Image #7] {words}")
    );
    capture(&mut ui, "dictation-expanded");
    ui.app.keys("Space");
    check(&mut ui.app, "close");
    assert!(ui.app.find("#pinned-dictation-body").is_none());
    ui.app.keys("Enter");
    check(&mut ui.app, "reopen");
    ui.app.ui.input.pause_scrolling();
    ui.app.scroll("#pinned-dictation-body", 154.);
    ui.app.frames(20);
    let offset = ui
        .app
        .host
        .shared("chat.dictation.offset.9/host:chat/row-1", Lua::Nil);
    let before = offset.get().to_json();
    assert!(before.parse::<f64>().unwrap() > 0.);
    eprintln!(
        "dictation {width} scroll={before} compact={} expanded={}",
        compact.height,
        ui.app.bounds("#pinned-dictation").height
    );
    let mut other = state.clone();
    other["token"] = json!("other");
    other["bookmark_key"] = json!("host:other");
    other["j"]["session_id"] = json!("other");
    other["j"]["rows"] = json!([{"id":"row-1","role":"user","text":"Ordinary prompt"}]);
    other["draft"]["text"] = json!("Other draft");
    publish(&mut ui.app, &other);
    assert!(ui.app.find("#pinned-dictation").is_none());
    assert_eq!(ui.app.text("#draft"), "Other draft");
    publish(&mut ui.app, &state);
    check(&mut ui.app, "tab-return");
    assert_eq!(
        ui.app.text("#pinned-dictation-body"),
        format!("[Image #7] {words}")
    );
    assert_eq!(offset.get().to_json(), before);
    ui.app.scroll("#pinned-dictation-body", 50_000.);
    ui.app.frames(20);
    check(&mut ui.app, "read-end");
    capture(&mut ui, "dictation-end");
    // Finish the gesture in the nested scroll view before scrolling the conversation.
    ui.app.ui.input.pause_scrolling();
    ui.app.scroll("#transcript", -50_000.);
    ui.app.frames(40);
    assert!(ui.app.find("#pinned-dictation").is_none());
    assert!(ui.app.bounds("#transcript >> .message-user").height > 160.);
    // A newer ordinary prompt keeps the stock disclosure, even in this chat.
    state["j"]["rows"].as_array_mut().unwrap().push(json!({
        "id":"typed","role":"user","text":"An ordinary typed paragraph. ".repeat(60)
    }));
    publish(&mut ui.app, &state);
    ui.app.scroll("#transcript", 50_000.);
    ui.app.frames(40);
    assert!(ui.app.find("#pinned-dictation").is_none());
    assert!(ui.app.find(r#"role:button "Expand message""#).is_some());
}

#[test]
fn only_complete_human_dictation_is_projected_and_memory_stays_hidden() {
    let literal = "A lone <transcription>";
    let voice = "<transcription>private note</transcription>";
    let mut view = json!({"rows":[
        {"role":"user","text":literal},
        {"role":"assistant","text":voice},
        {"role":"human","text":"Typed <transcription>one</transcription> and <transcription>two</transcription>\n<system-reminder>model only"},
        {"role":"user","text":voice,"detail":{"memory":{"action":"saved"}}}
    ]});
    crate::desktop::display::project(&mut view, false);
    let rows = &view["rows"];
    assert_eq!(rows[0]["text"], literal);
    assert_eq!(rows[1]["text"], voice);
    assert_eq!(rows[2]["text"], "Typed one and two");
    assert_eq!(rows[2]["dictated"], true);
    assert_eq!(rows[3]["text"], "Content hidden");
    for i in [0, 1, 3] {
        assert!(rows[i]["dictated"].is_null());
    }
}
