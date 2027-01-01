//! Native transcript and isolated clipboard regressions.
use super::*;
use crate::harness::Row;

fn publish(ui: &mut Window, state: &Value) {
    ui.app
        .host
        .shared("astra", Lua::Nil)
        .set(Lua::from_json(&state.to_string()).unwrap());
    ui.app.frames(40);
    assert_eq!(ui.app.error(), None);
}

#[test]
fn message_times_below_prompt_and_reply_follow_display_mode_without_reflow() {
    let mut ui = content("Check the package.", "user", Value::Null);
    let mut state = ui.desk.borrow().state();
    state["j"]["rows"] = json!([
        {"id":"sent","role":"user","text":"Check the package.","timestamp_ms":1_735_689_600_000_i64},
        {"id":"received","role":"assistant","text":"The package is ready.","timestamp_ms":1_735_690_020_000_i64}
    ]);
    publish(&mut ui, &state);
    ui.capture("message-times");
    let mut times = Vec::new();
    let mut right_edges = Vec::new();
    for (id, class) in [("sent", "user"), ("received", "assistant")] {
        let clock = format!("#message-time-{id}");
        let label = ui.app.text(&clock);
        let (hour, minute) = label.split_once(':').expect("HH:MM");
        assert_eq!((hour.len(), minute.len()), (2, 2));
        let (hour, minute) = (hour.parse::<u32>().unwrap(), minute.parse::<u32>().unwrap());
        assert!(hour < 24 && minute < 60);
        times.push(hour * 60 + minute);
        let body = format!("#transcript >> .message-{class}");
        let message = ui.app.bounds(&body);
        let time = ui.app.bounds(&clock);
        assert!(
            (15.0..=44.0).contains(&time.width) && (8.0..=20.0).contains(&time.height),
            "{time:?}"
        );
        assert!(
            (time.x + time.width - message.x - message.width).abs() <= 1.,
            "{message:?} {time:?}"
        );
        let bottom = message.y + message.height;
        assert!(
            time.y > message.y + 14. && (-0.5..=7.).contains(&(bottom - time.y - time.height)),
            "{message:?} {time:?}"
        );
        right_edges.push(time.x + time.width);
        ui.app.hover(&body);
        ui.app.frames(24);
        assert_eq!(ui.app.bounds(&clock), time);
        assert_eq!(ui.app.bounds(&body), message);
        assert!(ui.app.find(r#"role:button "Copy message""#).is_none());
        assert!(ui.app.find("#transcript >> .message-actions").is_none());
    }
    // Don't assume the machine's time zone.
    assert_eq!((times[1] + 1440 - times[0]) % 1440, 7);
    assert!((right_edges[0] - right_edges[1]).abs() <= 1.);
    ui.app.click("#transcript-clean");
    ui.app.frames(32);
    for (id, class) in [("sent", "user"), ("received", "assistant")] {
        let body = format!("#transcript >> .message-{class}");
        let clock = format!("#message-time-{id}");
        let before = ui.app.bounds(&body);
        assert!(ui.app.find(&clock).is_none());
        ui.app.hover(&body);
        ui.app.frames(24);
        assert!(ui.app.shown(&clock));
        assert_eq!(ui.app.bounds(&body), before);
        let other = if id == "sent" { "received" } else { "sent" };
        assert!(ui.app.find(&format!("#message-time-{other}")).is_none());
        ui.app.hover(&clock);
        ui.app.frames(16);
        assert!(ui.app.shown(&clock));
        ui.app.hover("#draft");
        ui.app.frames(16);
        assert!(ui.app.find(&clock).is_none());
        assert_eq!(ui.app.bounds(&body), before);
    }
    ui.app.click("#transcript-full");
    ui.app.frames(32);
    assert!(ui.app.shown("#message-time-sent"));
    assert!(ui.app.shown("#message-time-received"));
    state["j"]["rows"][0]["timestamp_ms"] = Value::Null;
    state["j"]["rows"][1]["timestamp_ms"] = json!(0);
    publish(&mut ui, &state);
    assert!(ui.app.find("#message-time-sent").is_none());
    assert!(ui.app.find("#message-time-received").is_none());
}

#[test]
fn whole_turn_time_is_separate_from_tool_time_and_not_copied() {
    let row = Row::replay_for_test(json!({"role":"assistant","content":"All tests pass.",
        "response_stats":{"duration_secs":12.5,"tool_calls":3}}));
    let mut ui = content(&row.text, &row.role, row.detail);
    let mut state = ui.desk.borrow().state();
    state["j"]["rows"][0]["timestamp_ms"] = json!(1_735_689_600_000_i64);
    publish(&mut ui, &state);
    let clock = "#message-time-row-1";
    let time = ui.app.text(clock);
    assert_eq!(time.len(), 5);
    ui.app.hover("#transcript >> .message-assistant");
    ui.app.frames(48);
    assert!(!ui.app.tree().contains("Turn 12.5 s"));
    assert!(ui.app.find(r#"role:button "Copy message""#).is_none());
    ui.app.hover(clock);
    wait(&mut ui, "Turn 12.5 s · 3 tool calls");
    assert_eq!(ui.app.text(clock), time);
    if std::env::var_os("ASTRA_TEST_RENDER").is_some() {
        let since = Instant::now();
        assert!(ui.app.wait_until(|_| since.elapsed().as_millis() >= 180));
    }
    ui.capture("turn-time");
    assert_eq!(
        copy_message_selection(&mut ui, "#transcript >> .message-assistant"),
        row.text
    );
    ui.app.hover("#draft");
    ui.app.frames(24);
    state["j"]["rows"][0]["detail"] = json!({"observed_turn_secs":13.8});
    publish(&mut ui, &state);
    ui.app.hover(clock);
    wait(&mut ui, "Observed 13.8 s");
    ui.app.hover("#draft");
    ui.app.frames(24);
    state["j"]["rows"][0]["detail"] = json!({"stats":{"tool_calls":1}});
    publish(&mut ui, &state);
    ui.app.hover(clock);
    wait(&mut ui, "1 tool call");
    let tree = ui.app.tree();
    assert!(!tree.contains("Observed ") && !tree.contains("Turn 0"));
}

#[test]
fn compaction_stays_out_of_the_feed_after_history_reload() {
    let row = Row::replay_for_test(json!({"role":"compaction","content":
        "compacted · 12400→3210 · 2.1 s\n\nPreserved the branch and pending changes."}));
    assert_eq!(row.role, "compaction");
    let mut ui = content(&row.text, &row.role, row.detail);
    for mode in ["#transcript-full", "#transcript-clean"] {
        ui.app.click(mode);
        ui.app.frames(24);
        assert!(ui.app.find("#compaction-row-1").is_none());
        assert!(!ui.app.tree().contains("12400→3210"));
        assert!(!ui.app.tree().contains("Preserved the branch"));
        assert_eq!(ui.app.error(), None);
    }
}

#[test]
fn mermaid_node_and_connection_selection_preserve_source_after_deselect() {
    let graph = "graph LR\n A[Пример] -->|Успех| B[Ответ]\n B --> C[Готово]";
    let mut ui = content(
        &format!("~~~mermaid\n{graph}\n~~~"),
        "assistant",
        Value::Null,
    );
    for theme in ["dark", "light"] {
        wait(&mut ui, "View diagram");
        ui.app.frames(30);
        ui.app.click(r#"role:button "Node · Пример""#);
        wait(&mut ui, "Copy node");
        ui.app.frames(20);
        ui.capture(&format!("mermaid-node-{theme}"));
        ui.app.click(r#"role:button "Copy node""#);
        assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), "Пример");
        ui.app.click(r#"role:button "Connection · Успех""#);
        wait(&mut ui, "Copy connection");
        ui.app.frames(20);
        ui.capture(&format!("mermaid-edge-{theme}"));
        ui.app.click(r#"role:button "Copy connection""#);
        assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), "Успех");
        ui.app.click(r#"role:button "Connection · Ответ → Готово""#);
        ui.app.frames(20);
        ui.app.click(r#"role:button "Copy connection""#);
        assert_eq!(
            ui.app.desktop.as_ref().unwrap().clipboard(),
            "Ответ → Готово"
        );
        ui.app.click(r#"role:button "Connection · Ответ → Готово""#);
        wait(&mut ui, "Copy code");
        ui.app.frames(20);
        ui.app.click(r#"role:button "Copy code""#);
        assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard().trim(), graph);
        assert_eq!(ui.app.error(), None);
        assert!(ui.app.host.run_command("theme"));
        ui.app.frames(20);
    }
}

#[test]
fn video_and_image_keep_separate_numbers_and_original_bytes_after_reopen() {
    use super::super::attachments::window;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::fs;

    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let socket = root.join("api.sock");
    let (_server, _) = peer(
        "harness_fixture.py",
        &["--socket", socket.to_str().unwrap(), "--attachments"],
    );
    let mut ui = window(root);
    ui.app.fill("#draft", "Review this scene");
    let video = root.join("scene.webm");
    let png = root.join("still.PNG");
    let bytes = [0x1a, 0x45, 0xdf, 0xa3];
    let mut picture = Vec::new();
    {
        let mut png = png::Encoder::new(&mut picture, 1, 1);
        png.set_color(png::ColorType::Rgb);
        png.write_header()
            .unwrap()
            .write_image_data(&[27, 124, 163])
            .unwrap();
    }
    fs::write(&video, bytes).unwrap();
    fs::write(&png, &picture).unwrap();
    let bounds = ui.app.bounds("#draft");
    ui.app.ui.dispatch(zgx::input::InputEvent::FilesDrop {
        x: bounds.x + 8.,
        y: bounds.y + 8.,
        paths: vec![video.clone(), png.clone()].into(),
    });
    ui.settle(|d| d.tab().draft.files.len() == 2);
    fs::remove_file(video).unwrap();
    fs::remove_file(png).unwrap();
    drop(ui);
    let mut ui = window(root);
    ui.app.frames(25);
    let cargo: Value = serde_json::from_str(
        &ui.app
            .host
            .shared("chat.composer.cargo", Lua::Nil)
            .get()
            .to_json(),
    )
    .unwrap();
    assert_eq!(cargo[0]["kind"], "file");
    assert!(cargo[0]["src"].is_null());
    assert_eq!(cargo[0]["meta"], "Video 1");
    assert_eq!(cargo[1]["kind"], "image");
    assert_eq!(cargo[1]["index"], 1);
    assert_eq!(cargo[1]["meta"], "Image 1");
    ui.capture("video-draft");
    ui.app.click("#send");
    ui.settle(|d| d.tab().harness.view.queue.len() == 1 && d.tab().draft.files.is_empty());
    drop(ui);
    let mut ui = window(root);
    ui.settle(|d| d.tab().harness.view.queue.len() == 1);
    let client = ui.desk.borrow().tab().harness.client().unwrap();
    let queue = client.get_queued_prompts("session_1").unwrap();
    assert_eq!(queue[0].content, "Review this scene[video 1][#image 1]");
    assert_eq!(
        queue[0].images,
        [
            ("video/webm".into(), STANDARD.encode(bytes)),
            ("image/png".into(), STANDARD.encode(picture))
        ]
    );
    assert_eq!(
        ui.desk.borrow().tab().harness.view.queue[0].media,
        ["Video 1", "Image 1"]
    );
    ui.app.frames(24);
    ui.app.click(r#"role:button "Open Queued""#);
    ui.app.frames(24);
    ui.app.click(r#"role:button "Edit""#);
    wait(&mut ui, "Video 1 · Image 1");
    ui.app.frames(24);
    ui.capture("video-queue");
    assert_eq!(ui.app.error(), None);
}

#[test]
fn stored_result_uses_only_verified_bytes_in_the_current_session() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};

    let output = "Проверено 🦀\nAll checks passed.\n";
    let handle = format!("result:{:x}", Sha256::digest(output.as_bytes()));
    let receipt = format!(
        "result:\nResult stored ({} bytes): {handle}\nPreview",
        output.len()
    );
    let mut ui = content(
        &receipt,
        "tool",
        json!({"tool":{"id":"tool-A","name":"codemode","input":{"code":"return report()"}}}),
    );
    let part = |offset: usize, data: &[u8]| {
        let page = json!({"encoding":"base64","offset":offset,"bytes":data.len(),"data":STANDARD.encode(data),
            "next_offset":(offset+data.len()<output.len()).then_some(offset+data.len())});
        Row::replay_for_test(
            json!({"id":format!("part-{offset}"),"role":"tool","content":page.to_string(),
            "tool":{"id":format!("read-{offset}"),"name":"read_result",
                "input":{"handle":handle,"select":{"kind":"bytes","offset":offset}}}}),
        )
    };
    // Out of order and split within a Unicode scalar.
    let (start, end) = output.as_bytes().split_at(5);
    {
        let mut d = ui.desk.borrow_mut();
        let t = &mut d.tabs[0];
        t.host.self_host_id = Some("host-A".into());
        let j = &mut t.harness.view;
        j.host_id = t.host.self_host_id.clone();
        j.rows.extend([part(5, end), part(0, start)]);
    }
    let state = ui.desk.borrow().state();
    publish(&mut ui, &state);
    ui.app.click("#tool-result-row-1");
    wait(&mut ui, "Open stored result");
    ui.app.frames(24);
    output_menu(&mut ui, "row-1");
    assert!(!ui.app.tree().contains("Copy result link"));
    ui.app.click(r#"role:menuitem "Copy output preview""#);
    ui.app.frames(16);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), "Preview");
    ui.app.click(r#"role:button "Open stored result""#);
    wait(&mut ui, "All checks passed.");
    ui.app.frames(24);
    ui.capture("stored-result");
    output_menu(&mut ui, "row-1");
    ui.app.click(r#"role:menuitem "Copy tool output""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), output);

    ui.app.frames(24);
    // Revocation must hide previously expanded data even if the row remains.
    let mut restricted = state.clone();
    restricted["j"]["read_only"] = json!(true);
    publish(&mut ui, &restricted);
    wait(&mut ui, "Stored output requires access");
    assert!(!ui.app.tree().contains("All checks passed."));
    assert!(!ui.app.tree().contains("Copy result link"));

    // Exercise the native guard with a stale UI. The current owner must
    // always be checked again on click, not just when constructing the card.
    publish(&mut ui, &state);
    assert!(!ui.app.tree().contains("Show preview"));
    for fault in [
        "host",
        "session",
        "token",
        "read_only",
        "managed",
        "missing",
        "corrupt",
        "wrong_handle",
        "memory",
        "failed",
    ] {
        {
            let mut d = ui.desk.borrow_mut();
            let t = &mut d.tabs[0];
            t.managed = fault == "managed";
            let j = &mut t.harness.view;
            j.read_only = fault == "read_only";
            j.host_id = Some(if fault == "host" { "host-B" } else { "host-A" }.into());
            j.session_id = Some(
                if fault == "session" {
                    "other"
                } else {
                    "diagram"
                }
                .into(),
            );
            j.generation = if fault == "token" {
                33
            } else {
                state["j"]["generation"].as_u64().unwrap()
            };
            j.rows.truncate(1);
            if fault != "missing" {
                j.rows.push(part(5, end));
            }
            let mut head = part(0, if fault == "corrupt" { b"wrong" } else { start });
            if fault == "wrong_handle" {
                head.detail["tool"]["input"]["handle"] = json!("result:other");
            }
            if fault == "memory" {
                head.detail["memory"] = json!({});
            }
            if fault == "failed" {
                head.detail["tool"]["is_error"] = json!(true);
            }
            j.rows.push(head);
        }
        ui.app.click(r#"role:button "Open stored result""#);
        wait(&mut ui, "Full output unavailable for this session");
        ui.app.frames(14);
        assert!(!ui.app.tree().contains("All checks passed."), "{fault}");
    }
    ui.capture("stored-unavailable");
    assert_eq!(ui.app.error(), None);
}

#[test]
fn stored_result_combines_the_original_lines_and_overlapping_byte_pages() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};

    let mut lines = vec!["Результаты · UTF-8 🦀\r\n".to_string()];
    lines.extend((1..=240).map(|n| {
        format!(
            "Check {n:03} · native navigation · previous tab restored without resending the turn.\n"
        )
    }));
    // Exactly 8 KiB of encoded items. The JSON envelope is additional.
    lines.push(format!("{}\n", "x".repeat(8187)));
    lines.push("\n".into());
    lines.push("No failures".into());
    let output = lines.concat();
    assert!(output.len() > 16 * 1024);
    let handle = format!("result:{:x}", Sha256::digest(&output));
    let mut ui = content(
        &format!("Result stored ({} bytes): {handle}", output.len()),
        "tool",
        json!({"tool":{"id":"run","name":"desktop","input":{"action":"state"}}}),
    );
    let part = |id: &str, select: Value, body: Value| {
        Row::replay_for_test(json!({"id":id, "role":"tool", "content":body.to_string(),
            "tool":{"id":id, "name":"read_result","input":{"handle":handle,"select":select}}}))
    };
    let block = |start: usize, end: usize| {
        let items = &lines[start..end];
        assert!(json!(items).to_string().len() <= 8193);
        part(
            &format!("lines-{start}"),
            json!({"kind":"lines","offset":start,"limit":items.len()}),
            json!({"items":items,"next_offset":(end < lines.len()).then_some(end)}),
        )
    };
    let head = |id: &str, bytes: &[u8]| {
        part(
            id,
            json!({"kind":"bytes","limit":bytes.len()}),
            json!({"encoding":"base64","offset":0,"bytes":bytes.len(),"data":STANDARD.encode(bytes),"next_offset":bytes.len()}),
        )
    };
    let start = &output.as_bytes()[..lines[0].len() + 4];
    {
        let mut d = ui.desk.borrow_mut();
        let t = &mut d.tabs[0];
        t.host.self_host_id = Some("host-A".into());
        let j = &mut t.harness.view;
        j.host_id = t.host.self_host_id.clone();
        let mut live = block(80, 160);
        live.detail = json!({"complete":true,"name":"read_result","input":live.detail["tool"]["input"].to_string()});
        j.rows.extend([
            block(242, lines.len()),
            block(241, 242),
            block(159, 241),
            live,
            block(1, 81),
            head("head", start),
            head("repeat", &start[..5]),
        ]);
    }
    let state = ui.desk.borrow().state();
    publish(&mut ui, &state);
    ui.app.click("#tool-result-row-1");
    wait(&mut ui, "Open stored result");
    ui.app.frames(18);
    ui.app.click(r#"role:button "Open stored result""#);
    wait(&mut ui, "Show preview");
    ui.app.frames(18);
    assert!(!ui.app.tree().contains("Turn diff"));
    ui.capture("stored-lines");
    output_menu(&mut ui, "row-1");
    ui.app.click(r#"role:menuitem "Copy tool output""#);
    assert_eq!(ui.app.desktop.as_ref().unwrap().clipboard(), output);
    ui.app.click(r#"role:button "Show preview""#);
    ui.app.frames(16);
    // A contradictory prefix invalidates an otherwise complete result.
    ui.desk.borrow_mut().tabs[0]
        .harness
        .view
        .rows
        .push(head("changed", b"wrong"));
    ui.app.click(r#"role:button "Open stored result""#);
    wait(&mut ui, "Full output unavailable for this session");
    assert!(!ui.app.tree().contains("Show preview"));
    assert_eq!(ui.app.error(), None);
}

#[test]
fn stored_result_descriptor_is_exact_and_does_not_treat_logs_as_links() {
    let handle = format!("result:{}", "a".repeat(64));
    let descriptor = json!({"bytes":21900,"handle":handle,"preview":"preview"});
    let text = format!("Result stored (21900 bytes). Use read_result.\n{descriptor}");
    let tool = json!({"tool":{"id":"run","name":"exec"}});
    let mut view = json!({"rows":[
        {"role":"tool","text":text,"detail":tool},
        {"role":"tool","text":format!("log\n{text}"),"detail":tool},
        {"role":"tool","text":"Result stored (2 bytes): result:../../outside","detail":tool},
        {"role":"tool","text":text,"detail":{"tool":{"name":"read","id":"read"}}},
        {"role":"tool","text":text,"detail":{"tool":{"name":"exec","id":"memory"},"memory":{}}},
        {"role":"assistant","text":text,"detail":tool}
    ]});
    super::super::super::display::project(&mut view, false);
    assert_eq!(view["rows"][0]["result_ref"]["handle"], handle);
    for row in &view["rows"].as_array().unwrap()[1..] {
        assert!(row["result_ref"].is_null());
    }
}
