//! Drive the stock composer through ZGX and inspect the local SDK socket.
use super::*;
use std::{fs, path::Path};
use zgx::input::InputEvent;

fn start(root: &Path, scenario: &str) -> (Peer, Window) {
    let (peer, ready) = peer("queue_ui.py", &[root.to_str().unwrap(), scenario]);
    assert_eq!(ready, "Ready");
    (peer, connected_window(root))
}

fn connected_window(root: &Path) -> Window {
    let mut d = Desktop::new(Store::open(root.join("profile")).unwrap()).unwrap();
    d.rig = Rig::standalone();
    d.hosts[0].profile = Profile::Local {
        socket: root.join("api.sock"),
    };
    d.tabs[0].host = d.hosts[0].clone();
    let mut ui = Window::stored(d, false, Some(root.join("ui-store")));
    ui.app.click("#connect");
    ui.settle(|d| !d.tab().harness.view.catalog.is_empty() && !d.rig.is_checking("queue-host"));
    ui.app.frames(24);
    ui
}

fn open(ui: &mut Window, project: &str) -> u64 {
    ui.app.click(&format!(
        r##"#shell-sidebar >> role:button "Project {project}""##
    ));
    let sid = format!("session-{}", project.to_lowercase());
    ui.settle(|d| {
        let view = &d.tab().harness.view;
        assert!(view.error.is_none(), "{:?}", view.error);
        view.session_id.as_deref() == Some(sid.as_str()) && view.running
    });
    ui.app.frames(22);
    ui.desk.borrow().tab().id
}

fn switch(ui: &mut Window, id: u64) {
    ui.app.click(&format!("#jcode-tab-{id}"));
    ui.settle(|d| d.tab().id == id);
    ui.app.frames(22);
}

fn draft(ui: &mut Window, text: &str) {
    ui.app.fill("#draft", text);
    ui.settle(|d| d.tab().draft.text == text);
}

fn visible(ui: &mut Window, target: &str) {
    let node = ui.app.target(target).unwrap();
    assert!(
        zgx_script::driver::shows(&ui.app.ui.scene.borrow(), node),
        "{target} is hidden"
    );
    let b = ui.app.bounds(target);
    assert!(
        b.width > 0.
            && b.height > 0.
            && b.x >= 0.
            && b.y >= 0.
            && b.x + b.width <= 1320.
            && b.y + b.height <= 846.,
        "{target} {b:?}"
    );
}

fn trace(root: &Path, name: &str) -> Vec<Value> {
    let wire = fs::read_to_string(root.join("trace.jsonl")).unwrap();
    if let Some(dir) = std::env::var_os("ASTRA_TEST_RENDER") {
        fs::write(PathBuf::from(dir).join(format!("{name}.jsonl")), &wire).unwrap();
    }
    let rows: Vec<Value> = wire
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    for row in &rows {
        assert_ne!(row["ev"], "error", "{wire}");
        assert!(
            !matches!(
                row["req"].as_str(),
                Some(
                    "send_message"
                        | "create_session"
                        | "cancel"
                        | "force_stop_turn"
                        | "stop"
                        | "close_session"
                )
            ),
            "{wire}"
        );
    }
    rows
}

#[test]
fn two_windows_cannot_both_send_the_same_pending_draft() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let (_peer, mut a) = start(root, "ime");
    open(&mut a, "A");
    draft(&mut a, "Queue this once");
    a.settle(|d| d.tab().edited.is_none());
    let mut b = connected_window(root);
    open(&mut b, "A");
    b.settle(|d| d.tab().draft.text == "Queue this once");
    // Both copies still show the saved draft. Do not pump the first ACK
    // until the second window tries to send those same bytes.
    for window in [&mut a, &mut b] {
        window.app.click("#draft");
        window.app.keys("Enter");
        window.app.frames(4);
    }
    assert!(a.desk.borrow().tab().draft.uncertain);
    assert!(
        b.desk.borrow().tab().sending.is_none(),
        "Second window submitted"
    );
    assert!(b.desk.borrow().notice.contains("another window"));
    assert_eq!(b.desk.borrow().tab().draft.text, "Queue this once");
    a.settle(|d| !d.tab().draft.uncertain && d.tab().draft.text.is_empty());
    assert_eq!(
        trace(root, "window-send")
            .iter()
            .filter(|r| r["req"] == "queue_prompt")
            .count(),
        1
    );
}

#[test]
fn retry_egress_and_cancel_rollout_only_in_the_waiting_chat() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let (_peer, mut ui) = start(root, "banners");
    let a = open(&mut ui, "A");
    ui.settle(|d| d.tab().harness.view.egress.is_some());
    let retry = r#"role:button "Retry""#;
    let cancel = r#"role:button "Cancel wait""#;
    ui.app.frames(24);
    visible(&mut ui, retry);
    ui.app.click(r#"role:tab "Fold Alerts""#);
    ui.app.frames(24);
    draft(&mut ui, "Draft A");
    visible(&mut ui, r#"role:button "Open Alerts""#);
    let b = open(&mut ui, "B");
    ui.settle(|d| d.tab().harness.view.cancellable_rollout.as_deref() == Some("rollout-B"));
    draft(&mut ui, "Keep draft B");
    ui.app.keys("Enter");
    ui.settle(|_| true);
    assert_eq!(ui.app.text("#draft"), "Keep draft B");
    visible(&mut ui, cancel);
    assert!(ui.app.find(retry).is_none());
    let reason = ui.desk.borrow().tab().harness.view.rollout.clone().unwrap();
    assert!(
        reason.contains("switching runtime") && ui.app.texts().contains(&reason),
        "{reason} {:?}",
        ui.app.texts()
    );
    ui.capture("rollout-hold");
    switch(&mut ui, a);
    visible(&mut ui, retry);
    assert!(ui.app.find(cancel).is_none());
    assert!(
        ui.app
            .texts()
            .iter()
            .any(|s| s.contains("waiting for egress proxy 'test': timed out"))
    );
    ui.capture("egress-retry");
    ui.app.click(retry);
    ui.settle(|_| {
        fs::read_to_string(root.join("trace.jsonl"))
            .unwrap()
            .contains("retry_egress")
    });
    assert!(ui.desk.borrow().tab().harness.view.running);
    assert!(ui.app.find(retry).is_some());
    switch(&mut ui, b);
    fs::write(root.join("retry_egress"), []).unwrap();
    ui.settle(|d| {
        d.tabs
            .iter()
            .any(|t| t.id == a && t.harness.view.egress.is_none() && t.harness.view.running)
    });
    ui.app.click(cancel);
    ui.settle(|d| d.tab().harness.view.cancellable_rollout.is_none());
    assert!(ui.app.find(cancel).is_none());
    assert!(ui.app.texts().contains(&reason));
    assert!(ui.desk.borrow().tab().harness.view.running);
    ui.app.click("#draft");
    ui.app.keys("Enter");
    ui.settle(|_| true);
    assert_eq!(ui.app.text("#draft"), "Keep draft B");
    ui.capture("rollout-ack");
    fs::write(root.join("cancel_rollout"), []).unwrap();
    ui.settle(|d| d.tab().harness.view.rollout.is_none());
    assert!(!ui.app.texts().contains(&reason));
    assert!(ui.desk.borrow().tab().harness.view.running);
    assert_eq!(ui.app.text("#draft"), "Keep draft B");
    ui.capture("rollout-released");
    switch(&mut ui, a);
    assert!(ui.app.find(retry).is_none());
    assert_eq!(ui.app.text("#draft"), "Draft A");
    let rows = trace(root, "banners");
    assert!(rows.iter().all(|r| r["req"] != "queue_prompt"));
    let ops: Vec<_> = rows.iter().filter(|r| r["ev"] == "received").collect();
    assert_eq!(ops.len(), 2);
    for (row, op, sid) in [
        (ops[0], "retry_egress", "session-a"),
        (ops[1], "cancel_rollout", "session-b"),
    ] {
        assert_eq!(row["action"], op);
        assert_eq!(row["attached"], sid);
        assert_eq!(row["requested"], sid);
    }
    assert_eq!(ops[1]["rollout"], "rollout-B");
}

fn queue_action(ui: &mut Window, label: &str) {
    let scope = match label {
        "Steer" | "Interrupt" => "#delivery-strip",
        _ => "#session-action",
    };
    ui.app
        .click(&format!(r#"{scope} >> role:button "{label}""#));
    ui.app.frames(10);
}

fn queue_editor(ui: &mut Window) {
    assert!(ui.app.host.run_command("queue"));
    ui.app.frames(24);
}

#[test]
fn rollout_holds_already_queued_interrupt_until_explicit_release() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), "queued-hold");
    open(&mut ui, "B");
    ui.settle(|d| {
        d.tab().harness.view.cancellable_rollout.is_some() && !d.tab().harness.view.queue.is_empty()
    });
    ui.app.frames(24);
    ui.app.frames(24);
    ui.app.click(r#"role:button "Interrupt""#);
    ui.app.frames(24);
    visible(&mut ui, r#"role:button "Cancel wait""#);
    ui.app.frames(24);
    queue_editor(&mut ui);
    ui.capture("queue-blocked");
    queue_action(&mut ui, "Interrupt");
    queue_action(&mut ui, "Cancel wait");
    ui.settle(|d| d.tab().harness.view.cancellable_rollout.is_none());
    queue_action(&mut ui, "Interrupt");
    assert!(ui.desk.borrow().tab().harness.view.rollout.is_some());
    assert_eq!(ui.desk.borrow().tab().harness.view.queue.len(), 1);
    fs::write(tmp.path().join("cancel_rollout"), []).unwrap();
    ui.settle(|d| d.tab().harness.view.rollout.is_none());
    ui.app.frames(24);
    assert_eq!(ui.desk.borrow().tab().harness.view.queue.len(), 1);
    assert!(
        trace(tmp.path(), "queue-release")
            .iter()
            .all(|r| r["req"] != "interrupt_queued_prompt")
    );
    queue_action(&mut ui, "Interrupt");
    ui.settle(|d| d.tab().harness.view.queue.is_empty());
    let rows = trace(tmp.path(), "queued-hold");
    let ops: Vec<_> = rows.iter().filter(|r| r["ev"] == "received").collect();
    assert_eq!(ops.len(), 2);
    assert_eq!(ops[0]["action"], "cancel_rollout");
    assert_eq!(ops[1]["action"], "interrupt_queued_prompt");
    assert_eq!(ops[1]["key"], "same");
    let released = rows
        .iter()
        .position(|r| r["ev"] == "rollout_admission" && r["hold"].is_null())
        .unwrap();
    assert!(
        rows[..released]
            .iter()
            .all(|r| r["req"] != "interrupt_queued_prompt")
    );
}

#[test]
fn steer_then_interrupt_targets_the_visible_prompt_only() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), "queue");
    let a = open(&mut ui, "A");
    ui.settle(|d| d.tab().harness.view.queue.len() == 1);
    draft(&mut ui, "Still editing in A");
    let b = open(&mut ui, "B");
    ui.settle(|d| d.tab().harness.view.queue.len() == 1);
    ui.app.frames(24);
    let interrupt = r#"role:button "Interrupt""#;
    visible(&mut ui, interrupt);
    ui.capture("queue-ready");
    queue_editor(&mut ui);
    visible(&mut ui, r##"#delivery-strip >> role:button "Steer""##);
    ui.capture("queue-actions");
    queue_action(&mut ui, "Steer");
    ui.settle(|d| d.tab().harness.view.queue[0].mode == "steer");
    assert!(ui.app.tree().contains("Steer"));
    ui.capture("queue-steer");
    queue_action(&mut ui, "Close");
    ui.app.frames(22);
    visible(&mut ui, interrupt);
    ui.app.click(interrupt);
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        v.queue.is_empty() && v.running && v.rows.iter().any(|r| r.text == "Follow up in B")
    });
    ui.app.frames(30);
    {
        let d = ui.desk.borrow();
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        assert!(v.queue.is_empty());
        assert_eq!(
            v.rows.iter().filter(|r| r.text == "Follow up in B").count(),
            1
        );
    }
    assert!(!ui.app.tree().contains("Turn force stopped by user"));
    ui.capture("queue-delivered");
    draft(&mut ui, "New line in B");
    ui.app.keys("Enter");
    ui.settle(|d| {
        let t = d.tab();
        t.draft.text.is_empty()
            && t.harness
                .view
                .queue
                .iter()
                .any(|q| q.text == "New line in B" && q.mode == "queue")
    });
    switch(&mut ui, a);
    assert_eq!(ui.app.text("#draft"), "Still editing in A");
    {
        let d = ui.desk.borrow();
        let q = &d.tab().harness.view.queue;
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].id, "same");
        assert_eq!(q[0].text, "Follow up in A");
        assert_eq!(q[0].mode, "queue");
    }
    switch(&mut ui, b);
    let new_id = ui.desk.borrow().tab().harness.view.queue[0].id.clone();
    assert_ne!(new_id, "same");
    ui.app.frames(24);
    let remove = r#"role:button "Remove""#;
    visible(&mut ui, remove);
    ui.app.frames(14);
    ui.capture("queue-enter");
    ui.app.click(remove);
    ui.settle(|d| d.tab().harness.view.queue.is_empty());
    let rows = trace(tmp.path(), "queue");
    let entered: Vec<_> = rows.iter().filter(|r| r["req"] == "queue_prompt").collect();
    assert_eq!(entered.len(), 1);
    assert_eq!(entered[0]["session_id"], "session-b");
    let ops: Vec<_> = rows.iter().filter(|r| r["ev"] == "received").collect();
    assert_eq!(ops.len(), 3);
    assert_eq!(ops[0]["action"], "set_queued_prompt_mode");
    assert_eq!(ops[0]["mode"], "steer");
    assert_eq!(ops[1]["action"], "interrupt_queued_prompts");
    assert_eq!(ops[2]["action"], "remove_queued_prompt");
    assert_eq!(ops[0]["key"], "same");
    assert_eq!(ops[1]["key"], "same");
    assert_eq!(ops[2]["key"], new_id);
    for row in ops {
        assert_eq!(row["attached"], "session-b");
        assert_eq!(row["requested"], "session-b");
    }
}

#[test]
fn ime_and_parked_text_stay_in_the_owning_composer() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), "ime");
    let a = open(&mut ui, "A");
    let suggestion = r#"role:option "/queue""#;
    draft(&mut ui, "/qu");
    ui.app.frames(16);
    visible(&mut ui, suggestion);
    ui.capture("composer-suggestion");
    ui.app.keys("Escape");
    ui.app.frames(16);
    ui.capture("composer-escape");
    if let Some(node) = ui.app.find(suggestion) {
        assert!(!zgx_script::driver::shows(&ui.app.ui.scene.borrow(), node));
    }
    let field = ui.app.find("#draft").unwrap();
    let editor = ui.app.ui.editor(field).unwrap();
    assert_eq!(editor.editor.borrow().text(), "/qu");
    assert_eq!(ui.desk.borrow().tab().draft.text, "/qu");
    draft(&mut ui, "/que");
    ui.app.frames(16);
    visible(&mut ui, suggestion);
    ui.app.keys("Tab");
    ui.settle(|d| d.tab().draft.text.is_empty());
    ui.app.frames(24);
    assert!(ui.app.find("#session-action").is_some());
    draft(&mut ui, "План ");
    let node = ui.app.find("#draft").unwrap();
    let editor = ui.app.ui.editor(node).unwrap();
    ui.app.ui.dispatch(InputEvent::ImePreedit {
        text: "も".into(),
        cursor: Some((3, 3)),
    });
    ui.app.ui.dispatch(InputEvent::ImePreedit {
        text: String::new(),
        cursor: None,
    });
    ui.app.frames(6);
    assert!(editor.editor.borrow().preedit().is_none());
    assert_eq!(ui.desk.borrow().tab().draft.text, "План ");
    for text in ["に", "にほん"] {
        ui.app.ui.dispatch(InputEvent::ImePreedit {
            text: text.into(),
            cursor: Some((text.len(), text.len())),
        });
        ui.app.frames(6);
        assert_eq!(editor.editor.borrow().preedit().unwrap().text, text);
        assert_eq!(ui.desk.borrow().tab().draft.text, "План ");
    }
    ui.capture("ime-preedit");
    ui.app.ui.dispatch(InputEvent::ImeCommit("日本".into()));
    ui.settle(|d| d.tab().draft.text == "План 日本");
    assert!(editor.editor.borrow().preedit().is_none());
    queue_action(&mut ui, "Park draft text");
    ui.settle(|d| d.tab().draft.text.is_empty() && d.tab().draft.parked == "План 日本");
    ui.capture("ime-parked");
    draft(&mut ui, "Другой текст");
    queue_action(&mut ui, "Swap parked text");
    ui.settle(|d| d.tab().draft.text == "План 日本" && d.tab().draft.parked == "Другой текст");
    queue_action(&mut ui, "Close");
    let b = open(&mut ui, "B");
    assert!(ui.desk.borrow().tab().draft.text.is_empty());
    assert!(!ui.app.text("#draft").contains("План"));
    assert!(ui.desk.borrow().tab().draft.parked.is_empty());
    draft(&mut ui, "In B");
    switch(&mut ui, a);
    assert_eq!(ui.app.text("#draft"), "План 日本");
    assert_eq!(ui.desk.borrow().tab().draft.parked, "Другой текст");
    ui.capture("ime-restored");
    switch(&mut ui, b);
    assert_eq!(ui.app.text("#draft"), "In B");
    assert!(
        trace(tmp.path(), "composer")
            .iter()
            .all(|r| r["req"] != "queue_prompt")
    );
}

#[test]
fn interrupt_still_surfaces_real_turn_failures() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), "queue-failure");
    open(&mut ui, "B");
    ui.settle(|d| d.tab().harness.view.queue.len() == 1);
    ui.app.frames(24);
    ui.app.click(r#"role:button "Interrupt""#);
    ui.settle(|d| d.tab().harness.view.error.as_deref() == Some("Provider unavailable"));
    ui.app.frames(24);
    assert!(ui.app.tree().contains("Provider unavailable"));
}

#[test]
fn inline_steer_consumes_the_receipt_without_stopping_or_resubmitting() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), "steer");
    open(&mut ui, "B");
    ui.settle(|d| d.tab().harness.view.queue.len() == 1);
    ui.app.frames(24);
    ui.app.click(r#"role:button "Steer""#);
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        v.queue.is_empty() && v.rows.iter().any(|r| r.text == "Follow up in B")
    });
    ui.app.frames(30);
    let desk = ui.desk.borrow();
    let v = &desk.tab().harness.view;
    assert!(v.running && v.error.is_none() && v.queue.is_empty());
    let rows = trace(tmp.path(), "inline-steer");
    let ops: Vec<_> = rows.iter().filter(|r| r["ev"] == "received").collect();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["action"], "set_queued_prompt_mode");
    assert_eq!(ops[0]["mode"], "steer");
    assert_eq!(ops[0]["key"], "same");
}

#[test]
fn held_prompt_cannot_interrupt_even_via_shortcut() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), "editing");
    open(&mut ui, "B");
    ui.settle(|d| d.tab().harness.view.queue.len() == 1);
    ui.app.frames(24);
    visible(&mut ui, r#"role:button "Resume""#);
    assert!(ui.app.find(r#"role:button "Interrupt""#).is_none());
    ui.app.click("#draft");
    ui.app.keys("cmd+enter");
    ui.app.frames(24);
    visible(&mut ui, r##"#delivery-strip >> role:button "Resume""##);
    assert!(ui.app.find(r#"role:button "Interrupt""#).is_none());
    assert!(ui.app.find(r#"role:button "Steer""#).is_none());
    ui.app.frames(24);
    assert!(ui.desk.borrow().tab().harness.view.running);
    assert!(
        trace(tmp.path(), "held")
            .iter()
            .all(|r| r["ev"] != "received")
    );
}

#[test]
fn running_default_steers_then_interrupts_only_the_new_message() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), "defaults");
    open(&mut ui, "A");
    ui.app.click("#composer-delivery");
    ui.app.frames(26);
    ui.capture("queue-defaults");
    ui.app
        .click(r#"role:option "Steer Guide the next step without stopping work in progress""#);
    ui.app.frames(24);
    draft(&mut ui, "Guide this turn");
    ui.app.keys("Enter");
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        v.queue.len() == 1 && v.queue[0].mode == "steer" && d.tab().draft.text.is_empty()
    });
    ui.app.frames(25);
    ui.capture("queue-guiding");
    ui.app.click("#composer-delivery");
    ui.app.frames(26);
    ui.app
        .click(r#"role:option "Interrupt Stop the current turn and send now""#);
    ui.app.frames(24);
    draft(&mut ui, "Replace work");
    ui.app.frames(24);
    ui.capture("queue-replace");
    ui.app.keys("Enter");
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        v.queue.len() == 1
            && v.running
            && v.rows.iter().any(|r| r.text == "Replace work")
            && d.tab().draft.text.is_empty()
    });
    ui.app.frames(24);
    let desk = ui.desk.borrow();
    let v = &desk.tab().harness.view;
    assert_eq!(v.queue[0].text, "Guide this turn");
    assert_eq!(v.queue[0].mode, "steer");
    assert!(v.error.is_none(), "{:?}", v.error);
    let rows = trace(tmp.path(), "queue-defaults");
    let received: Vec<_> = rows.iter().filter(|r| r["ev"] == "received").collect();
    assert_eq!(
        rows.iter().filter(|r| r["req"] == "queue_prompt").count(),
        2
    );
    assert_eq!(received.len(), 1);
    assert_eq!(received[0]["action"], "interrupt_queued_prompts");
    assert_eq!(received[0]["ids"].as_array().unwrap().len(), 1);
    assert_ne!(received[0]["key"], v.queue[0].id);
    drop(desk);
    drop(ui);

    // This preference is local and independent of the saved draft.
    let mut reopened = connected_window(tmp.path());
    open(&mut reopened, "B");
    visible(
        &mut reopened,
        r#"role:button "Default during a turn · Interrupt""#,
    );
}

#[test]
fn mixed_queue_batch_skips_held_rows_and_uses_server_order() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), "mixed");
    open(&mut ui, "A");
    ui.settle(|d| d.tab().harness.view.queue.len() == 3);
    ui.app.frames(25);
    let batch = r#"role:button "Interrupt & send all""#;
    visible(&mut ui, batch);
    ui.capture("queue-mixed");
    ui.app.ui.scene.borrow_mut().resize(720., 846.);
    ui.app.frames(32);
    visible(&mut ui, batch);
    ui.capture("queue-narrow");
    ui.app.click(batch);
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        v.running && v.queue.len() == 1 && v.queue[0].id == "paused"
    });
    ui.app.frames(24);
    assert!(!ui.app.tree().contains("Turn force stopped by user"));
    assert!(ui.app.find(batch).is_none());
    let rows = trace(tmp.path(), "queue-mixed");
    let received: Vec<_> = rows.iter().filter(|r| r["ev"] == "received").collect();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0]["action"], "interrupt_queued_prompts");
    assert_eq!(received[0]["ids"], serde_json::json!(["later", "guide"]));
}

#[test]
fn inline_edit_never_overwrites_the_composer_draft() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui) = start(tmp.path(), "queue");
    open(&mut ui, "A");
    ui.settle(|d| d.tab().harness.view.queue.len() == 1);
    draft(&mut ui, "Keep this draft");
    ui.app.frames(24);
    let edit = r##"#delivery-strip >> role:button "Edit""##;
    visible(&mut ui, edit);
    ui.app.click(edit);
    ui.app.frames(24);
    ui.settle(|d| d.tab().harness.view.queue[0].editing);
    assert_eq!(ui.app.text("#delivery-edit"), "Follow up in A");
    assert!(
        ui.app.find("#draft").is_none(),
        "only one composer is mounted"
    );
    assert!(ui.app.find("#delivery-strip").is_none());
    ui.app.fill("#delivery-edit", "Discard this change");
    ui.app.click(r#"role:button "Cancel""#);
    ui.settle(|d| !d.tab().harness.view.queue[0].editing);
    ui.app.frames(24);
    assert_eq!(ui.app.text("#draft"), "Keep this draft");
    ui.app.click(edit);
    ui.app.frames(24);
    ui.app
        .fill("#delivery-edit", "Check the layout on small screens");
    ui.app.frames(24);
    ui.capture("queue-inline-edit");
    ui.app.click("#delivery-save");
    ui.settle(|d| d.tab().harness.view.queue[0].text == "Check the layout on small screens");
    ui.app.frames(24);
    assert!(ui.app.find("#delivery-edit").is_none());
    assert_eq!(ui.app.text("#draft"), "Keep this draft");
    assert_eq!(
        trace(tmp.path(), "queue-edit")
            .iter()
            .filter(|r| r["action"] == "edit_queued_prompt")
            .count(),
        1
    );
}
