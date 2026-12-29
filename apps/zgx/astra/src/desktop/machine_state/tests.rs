use super::*;
use jcode_session_types::desktop_state::DesktopStateEntry;

fn snapshot(doc: Value) -> DesktopStateSnapshot {
    DesktopStateSnapshot {
        space: "desktop".into(),
        rev: 3,
        entries: doc
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, v)| DesktopStateEntry {
                key: key.clone(),
                rev: 3,
                value: Some(v.clone()),
            })
            .collect(),
    }
}

fn sample() -> DesktopStateSnapshot {
    snapshot(json!({
        "layout":{"v":1,"rows":[[{"panel":"chat","width":0.5},{"panel":"compose","width":0.5}],
                                [{"panel":"compose","width":0.5},{"panel":"hidden","width":0.5}]]},
        "focus":{"v":1,"row":0,"panel":"compose"},
        "panel/chat":{"v":1,"kind":"session","session_id":"s-1"},
        "panel/compose":{"v":1,"kind":"compose","working_dir":"/srv/project"},
        "draft/compose":{"v":1,"text":"content from Desktop","cursor":3},
        "panel/hidden":{"v":1,"kind":"compose","working_dir":"/srv/not-in-catalog"},
    }))
}

#[test]
fn only_versioned_safe_documents_are_candidates() {
    let clean = plan(sample()).unwrap();
    assert_eq!(clean.tabs.len(), 3);
    assert_eq!(clean.skipped, 1);
    assert_eq!(&clean.tabs[0].key, "chat");
    assert_eq!(clean.tabs[0].session.as_deref(), Some("s-1"));
    assert!(clean.tabs[1].focused);
    for bad in [
        json!({"v":1,"text":"no","secret_field":"bad"}),
        json!({"v":2,"text":"newer"}),
        json!({"v":1,"text":"🫛","cursor":1}),
        json!({"v":1,"text":"no","model":"external"}),
        json!({"v":1,"text":"no","attachments":[{"media_type":"image/png","data":"AAAA"}]}),
    ] {
        let mut dirty = sample();
        dirty
            .entries
            .iter_mut()
            .find(|e| e.key == "draft/compose")
            .unwrap()
            .value = Some(bad);
        let result = plan(dirty).unwrap();
        assert!(!result.tabs.iter().any(|p| p.key == "compose"));
    }
    for bad in [
        json!({"v":1,"kind":"session","session_id":"paired://other/s-1"}),
        json!({"v":1,"kind":"compose","working_dir":"../unknown"}),
        json!({"v":1,"kind":"compose","session_id":"s-1"}),
        json!({"v":1,"kind":"session","session_id":"s-1","launch":{"env":{}}}),
    ] {
        let mut dirty = sample();
        dirty
            .entries
            .iter_mut()
            .find(|e| e.key == "panel/chat")
            .unwrap()
            .value = Some(bad);
        assert!(!plan(dirty).unwrap().tabs.iter().any(|p| p.key == "chat"));
    }
    let mut wrong = sample();
    wrong.space = "another".into();
    assert!(plan(wrong).is_err());
    let mut future = sample();
    future.entries[0].rev = 40;
    assert!(plan(future).is_err());
    let mut duplicate = sample();
    duplicate.entries.push(duplicate.entries[0].clone());
    assert!(plan(duplicate).is_err());
}

fn host(d: &mut Desktop, alias: &str) {
    d.select(
        Host {
            name: alias.into(),
            profile: Profile::Ssh {
                alias: alias.into(),
            },
            self_host_id: None,
        },
        None,
        false,
        false,
    )
    .unwrap();
    let session: jcode_sdk::SessionInfo = serde_json::from_value(json!({
        "session_id":"s-1","title":"Workspace","status":"idle","working_dir":"/srv/project"
    }))
    .unwrap();
    d.tabs[d.active].harness.view.catalog.push(session.into());
}

#[test]
fn merge_is_explicit_machine_local_and_never_overwrites_a_private_draft() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(root.path().join("profile")).unwrap()).unwrap();
    host(&mut d, "one.invalid");
    let origin = d.active;
    d.tabs[origin].draft.text = "typing".into();
    let note = d.apply_tabs(plan(sample()).unwrap());
    assert!(note.contains("2 restored offline"));
    assert_eq!(d.active, origin);
    assert_eq!(d.tab().draft.text, "typing");
    let imported = origin + 2;
    let key = d.tabs[imported].pane.clone();
    assert_eq!(d.tabs[imported].draft.text, "content from Desktop");
    assert_eq!(d.tabs[imported].draft.cwd, "/srv/project");
    assert_eq!(d.tabs[origin + 1].target.as_deref(), Some("s-1"));
    assert_eq!(d.tabs.len(), imported + 1);
    d.tabs[imported].draft.text = "newer local draft".into();
    d.tabs[imported].edited = Some(Instant::now());
    d.tabs[imported].save(&d.store).unwrap();
    d.apply_tabs(plan(sample()).unwrap());
    assert_eq!(d.tabs.len(), imported + 1);
    assert_eq!(d.tabs[imported].draft.text, "newer local draft");
    d.tabs.remove(imported);
    d.tabs[origin].draft.text.clear();
    d.apply_tabs(plan(sample()).unwrap());
    assert_eq!(d.active, imported);
    assert_eq!(d.tab().pane, key);
    assert_eq!(d.tab().draft.text, "newer local draft");
    host(&mut d, "two.invalid");
    d.apply_tabs(plan(sample()).unwrap());
    assert_ne!(d.tab().pane, key);
    assert_eq!(d.tab().draft.text, "content from Desktop");
    assert_eq!(
        d.tabs
            .iter()
            .filter(|t| t.target.as_deref() == Some("s-1"))
            .count(),
        2
    );
    assert!(d.tabs.iter().all(|t| !t.harness.view.online && !t.pending));
}

#[test]
fn permissions_and_focus_changes_drop_a_pending_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(root.path().join("profile")).unwrap()).unwrap();
    host(&mut d, "one.invalid");
    let source = d.active;
    d.tabs[source].harness.view.online = true;
    assert!(!d.restore_ready());
    d.tabs[source]
        .harness
        .view
        .capabilities
        .push(DESKTOP_STATE_CAPABILITY.into());
    d.tabs[source].managed = true;
    assert!(!d.restore_ready());
    d.tabs[source].managed = false;
    assert!(d.restore_ready());
    let (sender, result) = mpsc::channel();
    d.restore_request = Some(Request {
        token: d.tab().token(),
        result,
    });
    host(&mut d, "two.invalid");
    let count = d.tabs.len();
    sender.send(plan(sample())).unwrap();
    assert!(d.poll_restore());
    assert!(d.restore_request.is_none());
    assert_eq!(d.tabs.len(), count);
    assert_eq!(d.tab().host.name, "two.invalid");
}
