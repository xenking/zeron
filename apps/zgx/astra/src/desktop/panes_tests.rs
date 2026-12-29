use super::*;
#[test]
fn two_project_draft_model_regression() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("A");
    std::fs::create_dir(&a).unwrap();
    let note = a.join("note.txt");
    std::fs::write(&note, "attached to A").unwrap();
    let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    d.hosts[0].profile = Profile::Local {
        socket: tmp.path().join("absent"),
    };
    d.tabs[0].host = d.hosts[0].clone();
    let staged = d.store.stage(&note, &[]).unwrap();
    d.tabs[0].draft.files.push(staged);
    d.act(json!({"op":"draft","token":d.tab().token(),"arg":{"text":"First from A","cwd":a}}))
        .unwrap();
    let first = d.tab().key();
    d.act(json!({"op":"new","token":d.tab().token()})).unwrap();
    assert!(
        d.tab().draft.text.is_empty() && d.tab().draft.files.is_empty(),
        "New chat in B borrowed A's text or file"
    );
    assert_ne!(first, d.tab().key());
    assert_eq!(d.state()["tabs"].as_array().unwrap().len(), 2);
    d.focus(0);
    assert_eq!(d.tab().draft.text, "First from A");
    assert_eq!(d.tab().draft.cwd, a.to_str().unwrap());
    assert_eq!(
        std::fs::read(&d.tab().draft.files[0]).unwrap(),
        b"attached to A"
    );
    assert!(d.tabs.iter().all(|t| t.target.is_none()));
}

#[test]
fn repointed_alias_does_not_open_or_load_another_machines_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    let machine = |identity: &str| Host {
        name: "Office".into(),
        profile: Profile::Ssh {
            alias: "office".into(),
        },
        self_host_id: Some(identity.into()),
    };
    let id = Some("same-id".to_string());
    d.select(machine("A"), id.clone(), false, false).unwrap();
    let a = d.active;
    let file = tmp.path().join("note.txt");
    std::fs::write(&file, "from A").unwrap();
    d.tabs[a].draft.text = "Local notes in A".into();
    d.tabs[a]
        .draft
        .files
        .push(d.store.stage(&file, &[]).unwrap());
    d.tabs[a].edited = Some(Instant::now());
    d.tabs[a].save(&d.store).unwrap();
    let key = d.tab().key();
    d.tabs.remove(a);
    d.focus(0);

    // A later connection has the same alias, path and session ID. Only
    // the authenticated server's reported identity distinguishes it.
    d.select(machine("B"), id.clone(), false, false).unwrap();
    assert!(d.tab().draft.text.is_empty() && d.tab().draft.files.is_empty());
    assert_ne!(key, d.tab().key());
    d.select(machine("A"), id.clone(), false, false)
        .unwrap_err();
    assert_eq!(d.tab().host.self_host_id.as_deref(), Some("B"));
    d.tabs.remove(d.active);
    d.focus(0);
    d.select(machine("A"), id, false, false).unwrap();
    assert_eq!(d.tab().draft.text, "Local notes in A");
    assert_eq!(std::fs::read(&d.tab().draft.files[0]).unwrap(), b"from A");
}
