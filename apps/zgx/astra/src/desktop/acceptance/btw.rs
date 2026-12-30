use super::*;

fn start(dir: &std::path::Path, fault: Option<&str>) -> (Peer, Window, PathBuf) {
    start_with_files(dir, fault, false)
}

fn start_with_files(
    dir: &std::path::Path,
    fault: Option<&str>,
    files: bool,
) -> (Peer, Window, PathBuf) {
    let sock = dir.join("api.sock");
    let trace = dir.join("side.jsonl");
    let mut settings = vec![
        "--socket",
        sock.to_str().unwrap(),
        "--side-trace",
        trace.to_str().unwrap(),
    ];
    if files {
        settings.push("--attachments");
    }
    if let Some(error) = fault {
        settings.extend(["--side-fault", error]);
    }
    let (harness, _) = peer("harness_fixture.py", &settings);
    let mut d = Desktop::new(Store::open(dir.join("profile")).unwrap()).unwrap();
    d.rig = Rig::new("http://127.0.0.1:1").unwrap();
    d.hosts[0].profile = Profile::Local { socket: sock };
    d.tabs[0].host = d.hosts[0].clone();
    let mut ui = Window::make(d, true);
    ui.app.click("#connect");
    ui.settle(|d| !d.tab().harness.view.catalog.is_empty() && !d.rig.is_checking("fixture-host"));
    ui.app.frames(30);
    ui.app
        .click(r##"#shell-sidebar >> role:button "Operator · Workspace checks""##);
    ui.settle(|d| d.tab().harness.view.session_id.as_deref() == Some("session_1"));
    ui.app.frames(25);
    (harness, ui, trace)
}

#[test]
fn btw_reply_files_are_scoped_to_the_active_side_topic() {
    use crate::harness::btw::Action;
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let (_harness, mut ui, trace) = start_with_files(dir.path(), None, true);
    let path = dir.path().join("one.txt");
    std::fs::write(&path, b"note").unwrap();
    {
        let mut d = ui.desk.borrow_mut();
        let active = d.active;
        let tab = &mut d.tabs[active];
        tab.harness
            .dispatch(Command::Side(Action::Start {
                profile: tab.host.profile.clone(),
                question: "Check [#file 1]".into(),
                files: vec![path.clone()],
                pastes: vec![],
            }))
            .unwrap();
    }
    let done = |d: &Desktop, n| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        v.side
            .as_ref()
            .is_some_and(|c| !c.running && c.turns.len() == n)
    };
    ui.settle(|d| done(d, 1));
    ui.app.fill("#draft", "Keep this parent draft");
    ui.settle(|d| d.tab().draft.text == "Keep this parent draft");
    {
        let mut desk = ui.desk.borrow_mut();
        let Desktop {
            tabs, active, rig, ..
        } = &mut *desk;
        for (id, turn) in [("other", 1), ("side-1", 0)] {
            let args = json!({"action":"follow","id":id,"turn":turn,"text":"Do not send"});
            assert!(tabs[*active].side_action(&args, rig).is_err());
        }
    }
    {
        let mut desk = ui.desk.borrow_mut();
        let pixel = zgx::image::ImageData::new(1, 1, vec![40, 105, 219, 255]).unwrap();
        let target = json!({"scope":"side","key":"side-1","paths":[path]});
        desk.reply_file(&target, None).unwrap();
        std::fs::remove_file(path).unwrap();
        desk.reply_file(&target, Some(&pixel)).unwrap();
        let entries = desk.tab().replies.view();
        assert_eq!(entries.len(), 2);
        let text = format!(
            "Compare [#draft-{}] and [#draft-{}]",
            entries[1]["id"].as_str().unwrap(),
            entries[0]["id"].as_str().unwrap()
        );
        let Desktop {
            tabs, active, rig, ..
        } = &mut *desk;
        let args = json!({"action":"follow","id":"side-1","turn":1,"text":text});
        tabs[*active].side_action(&args, rig).unwrap();
    }
    ui.settle(|d| done(d, 2));
    let desk = ui.desk.borrow();
    let tab = desk.tab();
    let history = tab
        .harness
        .client()
        .unwrap()
        .get_side_question_history("side-1")
        .unwrap();
    assert_eq!(history[0].content, "Check [#file 1]");
    assert_eq!(history[2].content, "Compare [#image 1] and [#file 1]");
    assert_eq!(tab.draft.text, "Keep this parent draft");
    assert!(tab.harness.view.queue.is_empty());
    let ops = std::fs::read_to_string(trace).unwrap();
    assert_eq!(ops.matches("send_message").count(), 2);
    assert!(!ops.contains("queue_prompt"));
}

#[test]
fn btw_uses_a_separate_connection_and_keeps_the_main_draft() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let (_harness, mut ui, trace) = start(dir.path(), None);
    exercise(&mut ui, "session_1");
    let ops = std::fs::read_to_string(trace).unwrap();
    let rows: Vec<Value> = ops
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let requests = |name: &str| rows.iter().filter(|r| r["req"] == name).count();
    assert_eq!(requests("fork_side_question"), 1, "{ops}");
    assert_eq!(requests("send_message"), 2, "{ops}");
    assert_eq!(
        requests("attach_session"),
        3,
        "Only the parent, side topic and promoted chat attach: {ops}"
    );
    assert_eq!(requests("queue_prompt"), 0, "{ops}");
    assert_eq!(requests("create_session"), 0, "{ops}");
    assert_eq!(requests("promote_side_question"), 1, "{ops}");
    assert!(
        rows.iter()
            .filter(|r| r["req"] == "send_message")
            .all(|r| r["session"] == "side-1")
    );
    if let Some(root) = std::env::var_os("ASTRA_TEST_RENDER") {
        std::fs::write(PathBuf::from(root).join("side-operations.jsonl"), ops).unwrap();
    }
}

fn exercise(ui: &mut Window, parent: &str) {
    let open_tabs = ui.desk.borrow().tabs.len();
    ui.app.fill("#draft", "/btw Why did this change?");
    ui.app.frames(6);
    ui.app.keys("Enter");
    ui.settle(|d| {
        assert!(d.notice.is_empty(), "{}", d.notice);
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        v.side
            .as_ref()
            .is_some_and(|c| !c.running && !c.turns[0].answer.is_empty())
            && d.tab().draft.text.is_empty()
    });
    ui.app.frames(28);
    let first = ui
        .desk
        .borrow()
        .tab()
        .harness
        .view
        .side
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(first.turns[0].question, "Why did this change?");
    assert_eq!(ui.desk.borrow().tabs.len(), open_tabs);
    assert!(
        ui.app.tree().contains(&first.turns[0].answer),
        "{}",
        ui.app.tree()
    );
    ui.capture("btw-answer");
    ui.app.fill("#draft", "Keep this parent draft");
    ui.app.frames(8);
    ui.app.click("#side-follow");
    ui.app.frames(8);
    ui.app.fill("#side-question", "And why now?");
    ui.app.frames(6);
    ui.app.keys("Enter");
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(
            d.notice.is_empty() && v.error.is_none(),
            "{} {:?}",
            d.notice,
            v.error
        );
        v.side
            .as_ref()
            .is_some_and(|c| c.turns.len() == 2 && !c.running && !c.turns[1].answer.is_empty())
    });
    ui.app.frames(24);
    {
        let d = ui.desk.borrow();
        assert_eq!(d.tab().draft.text, "Keep this parent draft");
        let v = &d.tab().harness.view;
        let c = v.side.as_ref().unwrap();
        assert_eq!(c.id, first.id);
        assert_eq!(c.turns[1].question, "And why now?");
        assert_eq!(v.session_id.as_deref(), Some(parent));
        assert!(!v.rows.iter().any(|r|r.text.contains("And why now?") || r.text.contains("Why did this change?")));
    }
    ui.capture("btw-follow");
    let viewport = ui.app.ui.runtime.signal((1320., 846.));
    ui.app.host.window_size(viewport.clone());
    viewport.set((700., 846.));
    ui.app.ui.scene.borrow_mut().resize(700., 846.);
    ui.app.frames(48);
    assert_eq!(ui.app.text("#draft"), "Keep this parent draft");
    assert!(ui.app.bounds("#side-follow").width > 0.);
    crate::ui_tests::capture(&mut ui.app, "btw-narrow", 700, 846);
    viewport.set((1320., 846.));
    ui.app.ui.scene.borrow_mut().resize(1320., 846.);
    ui.app.frames(48);
    ui.app.click("#side-dismiss");
    ui.settle(|d| d.tab().harness.view.side.is_none());
    ui.app.frames(18);
    ui.app.fill("#draft", "btw");
    ui.app.keys("Enter");
    ui.settle(|d| d.tab().draft.text.is_empty());
    ui.app.frames(28);
    assert!(
        ui.app.find(r#"role:button "View answer""#).is_some(),
        "{}",
        ui.app.tree()
    );
    ui.capture("btw-history");
    ui.app.click(r#"role:button "View answer""#);
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        v.side
            .as_ref()
            .is_some_and(|c| c.id == first.id && c.turns.len() == 2)
    });
    ui.app.frames(20);
    ui.app.fill("#draft", "Another parent draft");
    ui.app.frames(5);
    ui.app.click("#side-promote");
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(
            d.notice.is_empty() && v.error.is_none(),
            "{} {:?}",
            d.notice,
            v.error
        );
        v.session_id.as_deref() == Some(&first.id)
    });
    ui.app.frames(28);
    ui.capture("btw-sidechat");
    ui.app.click("#side-back");
    ui.settle(|d| d.tab().harness.view.session_id.as_deref() == Some(parent));
    ui.app.frames(22);
    assert_eq!(ui.desk.borrow().tab().draft.text, "Another parent draft");
    assert_eq!(ui.app.error(), None);
    ui.capture("btw-back");
}

#[test]
#[ignore = "requires a disposable Jcode daemon and a synthetic model"]
fn isolated_btw_user_gestures() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ui = continuity::isolated(tmp.path());
    ui.app.fill("#draft", "Inspect the sample project");
    ui.app.frames(8);
    ui.app.click("#send");
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        v.session_id.is_some() && !v.running && v.rows.len() >= 2
    });
    let parent = ui.desk.borrow().tab().target.clone().unwrap();
    ui.app.frames(28);
    exercise(&mut ui, &parent);
}

#[test]
fn btw_rejects_wrong_parent_and_never_repeats_a_lost_ack() {
    for fault in ["owner", "missing-ack"] {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let (_peer, mut ui, trace) = start(dir.path(), Some(fault));
        let prompt = "/btw What is the current status?";
        ui.app.fill("#draft", prompt);
        ui.app.frames(6);
        ui.app.keys("Enter");
        ui.settle(|d| {
            let v = &d.tab().harness.view;
            if fault == "owner" {
                v.error
                    .as_ref()
                    .is_some_and(|s| s.contains("invalid side topic"))
            } else {
                v.delivery == "Unconfirmed"
            }
        });
        ui.app.frames(16);
        assert!(ui.app.find("#side-follow").is_none());
        assert!(ui.app.find("#side-promote").is_none());
        let mut desk = ui.desk.borrow_mut();
        assert_eq!(desk.tab().draft.text, prompt);
        assert_eq!(desk.tab().draft.uncertain, fault == "missing-ack");
        if fault == "missing-ack" {
            assert!(desk.tab().harness.view.side.as_ref().unwrap().unconfirmed);
            let token = desk.tab().token();
            assert!(
                desk.act(json!({"token":token,"op":"send","arg":{"text":prompt}}))
                    .unwrap_err()
                    .contains("Review delivery")
            );
        }
        let ops = std::fs::read_to_string(&trace).unwrap();
        assert_eq!(ops.matches("fork_side_question").count(), 1);
        assert_eq!(
            ops.matches("send_message").count(),
            usize::from(fault == "missing-ack")
        );
        assert!(!ops.contains("queue_prompt"));
    }
}

#[test]
fn btw_requires_review_if_the_follow_up_has_no_receipt() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui, trace) = start(dir.path(), Some("missing-follow-ack"));
    ui.app.fill("#draft", "/btw First question");
    ui.app.frames(6);
    ui.app.click("#send");
    ui.settle(|d| {
        d.tab()
            .harness
            .view
            .side
            .as_ref()
            .is_some_and(|c| !c.running)
            && d.tab().draft.text.is_empty()
    });
    ui.app.frames(24);
    ui.app.fill("#draft", "Main draft");
    ui.app.frames(8);
    ui.app.click("#side-follow");
    ui.app.frames(8);
    ui.app.fill("#side-question", "Another question");
    ui.app.frames(8);
    ui.app.click("#side-send");
    ui.settle(|d| {
        d.tab()
            .harness
            .view
            .side
            .as_ref()
            .is_some_and(|c| c.unconfirmed)
    });
    ui.app.frames(18);
    assert!(ui.app.find("#side-follow").is_none());
    assert!(ui.app.find("#side-promote").is_none());
    assert_eq!(ui.app.text("#draft"), "Main draft");
    ui.app.click("#side-history");
    ui.app.frames(30);
    ui.app.click(r#"role:button "View answer""#);
    ui.settle(|d| {
        d.tab()
            .harness
            .view
            .side
            .as_ref()
            .is_some_and(|c| !c.unconfirmed && c.turns.len() == 2)
    });
    ui.app.frames(18);
    assert!(ui.app.find("#side-follow").is_some());
    assert_eq!(ui.app.text("#draft"), "Main draft");
    let ops = std::fs::read_to_string(trace).unwrap();
    assert_eq!(ops.matches("fork_side_question").count(), 1);
    assert_eq!(ops.matches("send_message").count(), 2);
    assert!(!ops.contains("queue_prompt"));
}

#[test]
fn btw_excludes_other_slash_commands_and_preserves_plain_sentences() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let (_peer, mut ui, trace) = start(dir.path(), None);
    for text in ["/btwice test", "/btw /publish", "/shutdown", "/unknown"] {
        ui.app.fill("#draft", text);
        ui.app.frames(8);
        ui.app.keys("Enter");
        ui.settle(|d| !d.notice.is_empty() || d.tab().harness.view.error.is_some());
        ui.app.frames(18);
        assert_eq!(ui.desk.borrow().tab().draft.text, text);
    }
    let ops = std::fs::read_to_string(trace).unwrap();
    assert!(
        !ops.contains("fork_side_question")
            && !ops.contains("send_message")
            && !ops.contains("queue_prompt")
    );
    for text in ["BTW", "btw which files?", "tell me btw", "the /btw command"] {
        let mut d = ui.desk.borrow_mut();
        let index = d.active;
        d.tabs[index].draft.text = text.into();
        assert!(d.tab().side_question().unwrap().is_none());
    }
}
