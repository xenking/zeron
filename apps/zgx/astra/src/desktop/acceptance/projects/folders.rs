//! Backend gestures only. The normal SDK connects to disposable local Harness
//! and OpenRig fixtures. No UI hooks, native folder picker or live profile.
use super::*;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

fn desktop(root: &Path) -> Desktop {
    Desktop::new(Store::open(root.join("profile")).unwrap()).unwrap()
}

fn wait(d: &mut Desktop, ready: impl Fn(&Tab) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        d.poll();
        if ready(d.tab())
            && !d
                .tab()
                .harness
                .view
                .host_id
                .as_deref()
                .is_some_and(|host| d.rig.is_checking(host))
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Timed out: {}",
            d.tab().harness.view.status
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn action(d: &mut Desktop, action: &str, path: &str) -> Result<(), String> {
    d.act(json!({"op":"folders","token":d.tab().token(),"arg":{"action":action,"value":path}}))
}

fn send(d: &mut Desktop, text: &str, mode: &str) {
    d.act(json!({"op":"draft","token":d.tab().token(),
        "arg":{"text":text,"mode":mode,"cwd":d.tab().draft.cwd}}))
        .unwrap();
    d.act(json!({"op":"send","token":d.tab().token(),"arg":{"text":text}}))
        .unwrap();
    wait(d, |t| !t.draft.uncertain);
}

#[test]
fn folder_context_moves_once_with_the_draft_and_only_changes_are_sent() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _servers = prepare(&root, &["Office", "Home"]);
    let a = root.join("A").display().to_string();
    let b = root.join("B").display().to_string();
    let mut d = desktop(&root);
    assert!(
        d.tab().folder_view()["roots"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(d.tab().folder_view()["can_switch"], true);
    action(&mut d, "switch", &b).unwrap();
    action(&mut d, "add", &a).unwrap();
    assert!(action(&mut d, "add", &a).is_err());
    assert!(action(&mut d, "add", &b).is_err());
    assert!(
        action(
            &mut d,
            "add",
            &root.join("A/note.txt").display().to_string()
        )
        .is_err()
    );
    assert_eq!(d.tab().draft.cwd, b);
    assert!(trace(&root, "Office").is_empty());
    let old_key = d.tab().key();
    d.tabs[0].save(&d.store).unwrap();
    d.save_layout().unwrap();
    drop(d);

    let mut d = desktop(&root);
    assert_eq!(d.tab().folder_view()["roots"][1]["path"], a);
    assert_eq!(d.tab().draft.cwd, b);
    d.tabs[0].connect();
    wait(&mut d, |t| t.harness.view.online);
    assert!(
        !trace(&root, "Office")
            .iter()
            .any(|r| r["req"] == "create_session")
    );
    send(&mut d, "Start in B", "send");
    wait(&mut d, |t| {
        t.target.is_some() && t.harness.view.running && t.workspace.view.local_owner
    });
    assert_eq!(
        d.tab().harness.view.working_dir.as_deref(),
        Some(b.as_str())
    );
    assert!(d.store.load(&old_key).unwrap().context_folders.is_empty());
    assert_eq!(
        d.store.load(&d.tab().key()).unwrap().context_folders.paths,
        [a.as_str()]
    );
    action(&mut d, "select", &a).unwrap();
    assert_eq!(d.tab().workspace.view.cwd, a);
    assert!(d.tab().workspace.view.context_only);
    assert!(action(&mut d, "select", root.to_str().unwrap()).is_err());
    d.act(json!({"op":"workspace","token":d.tab().token(),"arg":{"action":"open","value":"note.txt"}})).unwrap();
    wait(&mut d, |t| !t.workspace.view.busy);
    assert_eq!(d.tab().workspace.view.text, "attached to A");
    assert_eq!(
        d.tab().harness.view.working_dir.as_deref(),
        Some(b.as_str())
    );
    send(&mut d, "Keep the same context", "queue");
    let row = trace(&root, "Office");
    let sends: Vec<_> = row
        .iter()
        .filter(|r| matches!(r["req"].as_str(), Some("send_message" | "queue_prompt")))
        .collect();
    let expected = crate::harness::folders::reminder(true, Some(&b), std::slice::from_ref(&a))
        .unwrap()
        .unwrap();
    assert_eq!(sends.len(), 2);
    assert_eq!(
        sends[0]["reminder_sha256"],
        format!("{:x}", Sha256::digest(expected))
    );
    assert_eq!(sends[0]["attachments"], 0);
    assert_eq!(sends[0]["project"], "B");
    assert!(sends[1].get("reminder_sha256").is_none());
    assert!(
        !serde_json::to_string(&row)
            .unwrap()
            .contains(root.to_str().unwrap())
    );
    d.tabs[0].save(&d.store).unwrap();
    d.save_layout().unwrap();
    drop(d);

    let mut d = desktop(&root);
    d.tabs[0].connect();
    wait(&mut d, |t| {
        t.workspace.view.local_owner && t.harness.view.running
    });
    assert_eq!(d.tab().folder_view()["roots"][1]["path"], a);
    send(&mut d, "After reconnect", "queue");
    let row = trace(&root, "Office");
    assert!(
        row.iter()
            .rev()
            .find(|r| r["req"] == "queue_prompt")
            .unwrap()
            .get("reminder_sha256")
            .is_none()
    );
    action(&mut d, "select", &a).unwrap();
    action(&mut d, "remove", &a).unwrap();
    assert_eq!(d.tab().workspace.view.cwd, b);
    assert!(d.tab().workspace.view.local_owner);
    for op in ["save", "stage", "open"] {
        assert!(
            d.act(json!({"op":"workspace","token":d.tab().token(),
            "arg":{"root":a,"action":op,"value":"note.txt"}}))
                .is_err()
        );
    }
    send(&mut d, "Only B", "queue");
    let row = trace(&root, "Office");
    assert!(
        row.iter()
            .rev()
            .find(|r| r["req"] == "queue_prompt")
            .unwrap()["reminder_sha256"]
            .is_string()
    );
    assert_eq!(
        row.iter().filter(|r| r["req"] == "create_session").count(),
        1
    );
    assert!(root.join("A/note.txt").is_file());
    action(&mut d, "add", &a).unwrap();
    let token = d.tab().token();
    action(&mut d, "switch", &a).unwrap();
    assert_eq!(d.tabs.len(), 2);
    assert!(d.tab().target.is_none());
    assert_eq!(d.tab().draft.cwd, a);
    assert!(d.tab().draft.context_folders.is_empty());
    assert!(
        d.act(json!({"op":"folders","token":token,"arg":{"action":"add","value":b}}))
            .is_err()
    );
    let home = d.hosts.iter().find(|h| h.name == "Home").unwrap().clone();
    d.select(home, None, false, false).unwrap();
    action(&mut d, "switch", &b).unwrap();
    assert!(d.tab().draft.context_folders.is_empty());
    assert!(trace(&root, "Home").is_empty());
}

#[test]
fn folder_permissions_follow_the_host_and_replaced_links_hold_first_send() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _servers = prepare(&root, &["Office"]);
    let mut d = desktop(&root);
    let a = root.join("A").display().to_string();
    let b = root.join("B").display().to_string();
    action(&mut d, "switch", &b).unwrap();
    action(&mut d, "add", &a).unwrap();
    d.tabs[0].connect();
    wait(&mut d, |t| t.harness.view.online);
    fs::rename(root.join("A"), root.join("private")).unwrap();
    std::os::unix::fs::symlink(root.join("private"), root.join("A")).unwrap();
    send(&mut d, "Do not send", "send");
    assert!(d.tab().target.is_none());
    assert_eq!(d.tab().draft.text, "Do not send");
    assert!(d.tab().harness.view.error.is_some());
    assert!(
        !trace(&root, "Office")
            .iter()
            .any(|r| r["req"] == "create_session")
    );
    action(&mut d, "remove", &a).unwrap();
    assert!(action(&mut d, "add", &a).is_err());
    assert!(action(&mut d, "switch", &a).is_err());
    action(&mut d, "add", root.join("private").to_str().unwrap()).unwrap();
    d.tabs[0].managed = true;
    let managed = d.tab().folder_view();
    assert!(!managed.to_string().contains(root.to_str().unwrap()));
    assert_eq!(managed["roots"][0]["name"], "B");
    assert_eq!(managed["roots"].as_array().unwrap().len(), 1);
    for flag in ["can_add", "can_remove", "can_switch", "remote_switch"] {
        assert_eq!(managed[flag], false);
    }
    assert!(action(&mut d, "add", &a).is_err());
    assert!(action(&mut d, "remove", &a).is_err());
    let remote = Host {
        name: "Elsewhere".into(),
        self_host_id: None,
        profile: Profile::Ssh {
            alias: "offline.invalid".into(),
        },
    };
    d.select(remote, None, false, false).unwrap();
    assert_eq!(d.tab().folder_view()["remote_switch"], true);
    assert_eq!(d.tab().folder_view()["can_add"], false);
    assert!(action(&mut d, "switch", "relative").is_err());
    action(&mut d, "switch", "/srv/project").unwrap();
    assert_eq!(d.tab().draft.cwd, "/srv/project");
    assert!(action(&mut d, "add", &a).is_err());
    assert!(
        !d.tab()
            .folder_view()
            .to_string()
            .contains(root.to_str().unwrap())
    );
    assert!(!d.tab().harness.view.online);
}

#[test]
fn folder_overview_is_cached_until_a_real_refresh() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _servers = prepare(&root, &["Office"]);
    let mut d = desktop(&root);
    let b = root.join("B");
    let init = std::process::Command::new("/usr/bin/git")
        .current_dir(&b)
        .env_clear()
        .env("PATH", "/bin:/usr/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["init", "-b", "fixture", "-q"])
        .status()
        .unwrap();
    assert!(init.success());
    fs::write(b.join("first.txt"), "first line\n").unwrap();
    action(&mut d, "switch", b.to_str().unwrap()).unwrap();
    action(&mut d, "add", root.join("A").to_str().unwrap()).unwrap();
    wait(&mut d, |t| t.folder_view()["busy"] == false);
    let first = d.tab().folder_view();
    assert_eq!(first["roots"][0]["branch"], "fixture");
    assert_eq!(first["roots"][0]["can_browse"], true);
    assert_eq!(first["untracked"], 1);
    fs::write(b.join("additional.txt"), "line one\nline two\n").unwrap();
    for _ in 0..10 {
        d.poll();
        assert_eq!(d.tab().folder_view(), first);
    }
    action(&mut d, "refresh", "").unwrap();
    wait(&mut d, |t| t.folder_view()["busy"] == false);
    let next = d.tab().folder_view();
    assert_eq!(next["untracked"], 2);
    assert_eq!(next["added"], 3);
    assert!(trace(&root, "Office").is_empty());
}

#[test]
fn project_draft_reviews_diff_and_switches_before_connecting() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _servers = prepare(root, &["Office"]);
    let b = root.join("B");
    let run = |args: &[&str]| crate::workspace::tests::git(&b, args);
    run(&["init", "-b", "main"]);
    fs::write(b.join("review.txt"), "base\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "Initial project"]);
    run(&["branch", "feature/reader"]);
    fs::write(b.join("review.txt"), "draft change\n").unwrap();
    let mut ui = launch(root);
    action(&mut ui.desk.borrow_mut(), "switch", b.to_str().unwrap()).unwrap();
    ui.settle(|d| d.tab().folder_view()["roots"][0]["branch"] == "main");
    ui.app.frames(24);
    ui.app.click("#jcode-changes");
    ui.settle(|d| !d.tab().workspace.view.changes.is_empty());
    ui.app.frames(30);
    ui.app.click(r#"role:button "Compare review.txt""#);
    ui.settle(|d| d.tab().workspace.view.diff.contains("+draft change"));
    ui.app.frames(24);
    ui.capture("draft-git");
    ui.app.click("#jcode-project");
    ui.app.frames(20);
    ui.capture("draft-menu");
    assert!(ui.app.tree().contains("Switch branch"));
    ui.app.click(r#""Switch branch…""#);
    ui.settle(|d| !d.tab().workspace.view.branches.is_empty());
    ui.app.frames(24);
    ui.capture("draft-branches");
    ui.app.click("#branch-switch-1");
    ui.settle(|d| d.tab().folder_view()["roots"][0]["branch"] == "feature/reader");
    assert_eq!(run(&["branch", "--show-current"]), "feature/reader");
    assert_eq!(run(&["diff", "--name-only"]), "review.txt");
    assert!(trace(root, "Office").is_empty());
    assert!(ui.desk.borrow().tab().target.is_none());
    ui.app.click("#jcode-project");
    ui.app.frames(20);
    ui.app.click(r#""New chat in this project""#);
    ui.settle(|d| {
        d.tabs.len() == 2
            && d.tab().draft.cwd == b.to_str().unwrap()
            && d.tab().folder_view()["roots"][0]["branch"] == "feature/reader"
    });
    ui.app.frames(24);
    ui.capture("same-project-draft");
    ui.app.click("#jcode-project");
    ui.app.frames(20);
    ui.app.click(r#""Switch branch…""#);
    ui.settle(|d| !d.tab().workspace.view.branches.is_empty());
    ui.app.frames(24);
    ui.capture("same-project-branches");
    ui.desk.borrow_mut().tabs[0].harness.view.running = true;
    ui.app.click("#branch-switch-1");
    ui.settle(|d| d.notice.contains("active work"));
    assert_eq!(run(&["branch", "--show-current"]), "feature/reader");
    ui.desk.borrow_mut().tabs[0].harness.view.running = false;
    ui.app.click("#branch-switch-1");
    ui.settle(|d| d.tabs.iter().all(|t| t.workspace.view.branch == "main"));
    assert_eq!(run(&["branch", "--show-current"]), "main");
}

#[test]
fn new_chat_uses_the_last_selected_route_before_the_first_message() {
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let root = dir.path();
    let _servers = prepare(root, &["Office"]);
    let mut ui = launch(root);
    connect(&mut ui);
    ui.settle(|d| d.tab().harness.view.model.as_deref() == Some("gpt-5.4"));
    project(&mut ui, root, "A");
    route(&mut ui, "gpt-5.3-codex", "high", "fast");
    ui.app
        .click(r##"#shell-sidebar >> role:button "New chat""##);
    ui.settle(|d| d.tabs.len() == 2 && d.tab().harness.view.online);
    {
        let d = ui.desk.borrow();
        let choice = &d.tab().draft.route;
        assert_eq!(choice.model.as_deref(), Some("gpt-5.3-codex"));
        assert_eq!(choice.effort.as_deref(), Some("high"));
        assert_eq!(json!(choice.speed), "fast");
        assert!(d.tab().draft.text.is_empty() && d.tab().draft.files.is_empty());
        assert!(d.tab().draft.cwd.is_empty());
    }
    ui.settle(|d| !d.tab().harness.view.draft_efforts.is_empty());
    ui.app.fill(
        "#draft",
        "Summarize the changes in this project.\nInclude the test results.",
    );
    ui.app.frames(48);
    ui.capture("new-chat-options");
    let draft = ui.app.bounds("#draft");
    let attach = ui.app.bounds("#composer-attach");
    assert!(
        draft.y > 550. && draft.y + draft.height <= attach.y,
        "{draft:?} {attach:?}"
    );
    assert!(ui.app.tree().contains("GPT-5.3 Codex"));
    assert!(
        !trace(root, "Office")
            .iter()
            .any(|e| e["req"] == "create_session")
    );
    drop(ui);
    let mut d = desktop(root);
    let host = d.default_host().unwrap();
    d.select(host, None, false, false).unwrap();
    assert_eq!(d.tab().draft.route.model.as_deref(), Some("gpt-5.3-codex"));
    assert_eq!(d.tab().draft.route.effort.as_deref(), Some("high"));
    assert_eq!(json!(d.tab().draft.route.speed), "fast");
}
