use super::*;

#[test]
fn only_recent_unfiltered_catalogs_are_reused_and_attach_refreshes_the_title() {
    let mut h = Harness::default();
    h.view.online = true;
    let info = |title| {
        serde_json::from_value::<sdk::SessionInfo>(json!({
            "session_id":"s", "status":"idle", "title":title
        }))
        .unwrap()
    };
    let mut row = Session::from(info("Draft"));
    row.agent_label = Some("Review".into());
    h.view.catalog = vec![row].into();
    assert!(h.recent_catalog().is_none());
    h.view.catalog_at = Some(Instant::now() - Duration::from_secs(32));
    assert!(h.recent_catalog().is_none());
    h.view.catalog_at = Some(Instant::now());
    let seed = h.recent_catalog().unwrap();
    h.view.attached_session(info(""));
    h.view.attached_session(info("Draft"));
    assert!(Arc::ptr_eq(&h.view.catalog.0, &seed.rows.0));
    h.view.attached_session(info("Renamed"));
    assert_eq!(h.view.catalog.len(), 1);
    assert_eq!(h.view.catalog[0].title, "Renamed");
    assert_eq!(h.view.catalog[0].agent_label.as_deref(), Some("Review"));
    assert_eq!(seed.rows[0].title, "Draft");
    assert_eq!(h.view.catalog_at, Some(seed.at));
    h.view.read_only = true;
    assert!(h.recent_catalog().is_none());
}

fn idle(w: &mut Worker) -> (Harness, Receiver<(u64, Action)>) {
    w.set_status("idle".into());
    let (actions, rx) = mpsc::sync_channel(2);
    let mut h = Harness::default();
    h.view = w.view.clone();
    h.binding = Some(Binding {
        actions,
        issued_commands: 0,
        current: w.current.clone(),
        latest: Default::default(),
        client: Arc::new(Mutex::new(Some(w.client.clone()))),
    });
    assert!(h.can_park());
    (h, rx)
}

#[test]
fn parking_waits_for_the_last_applied_command_and_unconsumed_updates() {
    replay_tests::exercise(|w| {
        let (mut h, rx) = idle(w);
        h.dispatch(Command::DismissTranscript).unwrap();
        h.dispatch(Command::DismissTranscript).unwrap();
        assert!(h.dispatch(Command::DismissTranscript).is_err());
        assert!(!h.can_park());
        // Drain the real worker deterministically without a catalog request.
        w.private = true;
        h.binding.as_mut().unwrap().actions = mpsc::sync_channel(1).0;
        let updates = std::cell::RefCell::new(Vec::new());
        w.run(rx, &|view| updates.borrow_mut().push(view));
        let mut snapshots = updates.into_inner();
        let last = snapshots.pop().unwrap();
        let latest = h.binding.as_ref().unwrap().latest.clone();
        for view in snapshots {
            *latest.lock().unwrap() = Some(view);
            assert!(h.poll());
            assert!(!h.can_park());
        }
        *latest.lock().unwrap() = Some(last);
        assert!(h.poll());
        assert!(h.can_park());
        let mut update = h.view.clone();
        update.status = "Recovering".into();
        *latest.lock().unwrap() = Some(update);
        assert!(!h.can_park());
        assert!(h.poll());
        assert!(!h.can_park());
    });
}

#[test]
fn parking_distinguishes_pending_approval_from_completed_history() {
    replay_tests::exercise(|w| {
        let (mut h, _rx) = idle(w);
        w.event(
            serde_json::from_value(json!({
                "ev":"ask_request","session_id":"s","request_id":"q","tool_call_id":"t",
                "questions":[{"question":"Pick","options":[{"label":"A"},{"label":"B"}]}]
            }))
            .unwrap(),
        );
        h.view = w.view.clone();
        assert!(!h.can_park());
        w.event(
            serde_json::from_value(json!({
                "ev":"ask_closed","session_id":"s","request_id":"q",
                "closure":{"outcome":"answered","by":"another client"}
            }))
            .unwrap(),
        );
        w.set_status("Completed".into());
        w.append("assistant", "Done".into());
        h.view = w.view.clone();
        assert!(h.view.decision_notice.is_some() && h.can_park());
    });
}

#[test]
fn parking_keeps_unsettled_turns_and_stalled_background_work() {
    replay_tests::exercise(|w| {
        let (mut h, _rx) = idle(w);
        for status in [
            "waiting_for_approval",
            "tool_running",
            "Waiting for an answer",
        ] {
            h.view.status = status.into();
            assert!(!h.can_park(), "{status}");
        }
        h.view.status = "Idle".into();
        h.view.background = json!({"tasks":[{"status":"running","stalled":true}]});
        assert!(!h.can_park());
        h.view.background = json!({"tasks":[{"status":"completed"},{"status":"failed"}]});
        assert!(h.can_park());
        h.view.unconfirmed_id = Some("q".into());
        assert!(!h.can_park());
        h.view.unconfirmed_id = None;
        h.view.transcript = Some("Draft".into());
        assert!(!h.can_park());
    });
}

#[test]
fn parking_requires_confirmation_that_soft_interrupts_drained() {
    for capable in [false, true] {
        replay_tests::exercise(|w| {
            if capable {
                w.client.capabilities.push("soft_interrupt_ids".into());
            }
            let (mut h, _rx) = idle(w);
            let mut parkable_after = |event: Value| {
                w.event(serde_json::from_value(event).unwrap());
                h.view = w.view.clone();
                h.can_park()
            };
            let status = json!({"ev":"session_status","session_id":"s","status":"idle"});
            let done = json!({"ev":"turn_done","session_id":"s","success":true});
            let mut snapshot = status.clone();
            snapshot["pending_soft_interrupts"] = json!(2);
            assert!(!parkable_after(snapshot.clone()));
            assert!(!parkable_after(status.clone()));
            snapshot["pending_soft_interrupts"] = json!(0);
            assert!(parkable_after(snapshot));
            let mut queued = done.clone();
            queued["pending_soft_interrupts"] = json!(1);
            assert!(!parkable_after(queued));
            assert!(!parkable_after(status));
            assert!(!parkable_after(
                json!({"ev":"turn_done","session_id":"other"})
            ));
            assert_eq!(parkable_after(done), capable);
        });
    }
}
