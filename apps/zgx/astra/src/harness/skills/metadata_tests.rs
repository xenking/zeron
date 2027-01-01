use super::*;

fn advice(id: &str, skill: &str) -> ApiEvent {
    ApiEvent::SkillAdvice {
        session_id: "same".into(),
        advice: serde_json::from_value(json!({"suggestion": {
            "id":id, "skill":skill, "reason":"Live advice", "is_mode":false
        }}))
        .unwrap(),
    }
}

fn wait_for_listing(w: &mut Worker) {
    let until = Instant::now() + Duration::from_secs(3);
    while !w.poll_skills() {
        assert!(Instant::now() < until, "skill metadata did not arrive");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn live_advice_uses_its_own_host_without_replacing_newer_advice_or_pins() {
    for running in [true, false] {
        let (mut w, peer) = tests::worker(false);
        w.view.working_dir = Some("/remote/project".into());
        w.view.running = running;
        w.event(advice("new", "inspect"));
        wait_for_listing(&mut w);
        let row = w
            .view
            .skills
            .iter()
            .find(|row| row["name"] == "inspect")
            .unwrap();
        if running {
            assert_eq!(row["package"], "pstack");
            assert_eq!(row["source"], "project");
            assert_eq!(
                row["path"],
                "/remote/project/.jcode/skills/inspect/SKILL.md"
            );
        } else {
            assert_eq!(row["package"], "Poteto");
            assert_eq!(row["source"], "user");
            assert_eq!(row["path"], "/host/skills/inspect/SKILL.md");
            assert_eq!(row["description"], "Review changes");
        }
        let item = w.view.skill_context.advice.suggestion.as_ref().unwrap();
        assert_eq!(item.id, "new");
        assert_eq!(item.reason, "Live advice");
        assert!(w.view.skill_context.pinned.is_empty());
        w.event(advice("next", "inspect"));
        assert!(!w.poll_skills());
        assert!(w.session.skills.metadata.is_none());
        drop(w);
        let calls = peer.join().unwrap();
        let lookups: Vec<_> = calls
            .iter()
            .filter(|r| r["req"] == "list_draft_skills" || r["command"] == "skills")
            .collect();
        assert_eq!(lookups.len(), 1);
        if running {
            assert_eq!(lookups[0]["working_dir"], "/remote/project");
        } else {
            assert_eq!(lookups[0]["session_id"], "same");
        }
    }
}

#[test]
fn restored_modes_request_metadata_once_and_empty_or_read_only_tabs_stay_quiet() {
    let (mut w, peer) = tests::worker(true);
    assert!(!w.poll_skills());
    assert!(w.session.skills.metadata.is_none());
    w.load_attached_modes();
    assert_eq!(w.view.skill_context.pinned, ["quiet"]);
    w.view.read_only = true;
    assert!(!w.poll_skills());
    assert!(w.session.skills.metadata.is_none());
    w.view.read_only = false;
    wait_for_listing(&mut w);
    let row = w
        .view
        .skills
        .iter()
        .find(|row| row["name"] == "quiet")
        .unwrap();
    assert_eq!(row["package"], "EGM");
    assert!(w.view.skill_context.advice.suggestion.is_none());
    assert!(!w.poll_skills());
    assert!(w.session.skills.metadata.is_none());
    w.detach(2).unwrap();
    assert!(w.view.skills.is_empty());
    drop(w);
    assert_eq!(
        peer.join()
            .unwrap()
            .iter()
            .filter(|r| r["command"] == "skills")
            .count(),
        1
    );
}

#[test]
fn refresh_supersedes_background_metadata_and_does_not_invent_a_package() {
    let (mut w, peer) = tests::worker(false);
    let (tx, rx) = mpsc::channel();
    w.session.skills.metadata = Some(rx);
    w.skill_catalog(None).unwrap();
    assert!(
        tx.send(vec![json!({"name":"plan","package":"stale"})])
            .is_err()
    );
    assert!(!w.poll_skills());
    let row = w
        .view
        .skills
        .iter()
        .find(|row| row["name"] == "plan")
        .unwrap();
    assert_eq!(row["source"], "project");
    assert!(row.get("package").is_none() && row.get("path").is_none());
    assert!(w.session.skills.metadata.is_none());
    drop(w);
    peer.join().unwrap();
}
