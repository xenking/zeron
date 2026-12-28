//! Exercise Zeron's original right panel using a temporary Harness session.
use super::*;
use std::{fs, io::Write};

fn fixture_git(root: &std::path::Path, args: &[&str]) -> String {
    let result = Process::new("/usr/bin/git")
        .current_dir(root)
        .env_clear()
        .env("PATH", "/bin:/usr/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_string()
}

fn gesture(ui: &mut Window, id: &str, key: &str) {
    // TestApp has no native macOS menu. Verify the registered accelerator and
    // invoke its real menu action, just as the window does after resolving it.
    let command = ui
        .app
        .host
        .commands()
        .get()
        .into_iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("Missing panel command {id}"));
    assert_eq!(command.key.as_deref().unwrap().to_ascii_lowercase(), key);
    assert!(ui.app.host.run_command(id));
    ui.app.frames(24);
    assert_eq!(ui.app.error(), None);
}

#[test]
fn native_files_and_terminal_use_the_attached_checkout() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let socket = tmp.path().join("files.sock");
    let (_peer, _) = peer(
        "harness_fixture.py",
        &[
            "--socket",
            socket.to_str().unwrap(),
            "--host",
            "workspace-test",
            "--finish-after",
            "0.02",
        ],
    );
    let mut desktop = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desktop.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desktop.hosts[0].profile = Profile::Local { socket };
    desktop.hosts[0].self_host_id = Some("workspace-test".into());
    desktop.tabs[0].host = desktop.hosts[0].clone();
    let mut ui = Window::new(desktop);
    ui.app.click("#connect");
    ui.settle(|d| !d.tab().harness.view.catalog.is_empty() && !d.rig.is_checking("workspace-test"));
    {
        let mut d = ui.desk.borrow_mut();
        let token = d.tab().token();
        d.act(json!({"token":token,"op":"open","arg":{"id":"session_1"}}))
            .unwrap();
    }
    ui.settle(|d| {
        let tab = d.tab();
        tab.harness.view.host_id.as_deref() == Some("workspace-test")
            && tab.harness.view.session_id.as_deref() == Some("session_1")
            && tab.harness.view.status == "Idle"
            && tab
                .harness
                .view
                .rows
                .iter()
                .any(|row| row.text.contains("review the pending request"))
            && !tab.managed
            && tab.workspace.view.local_owner
    });

    // Only the fixture's newly created checkout can receive edits or commands.
    let root = {
        let d = ui.desk.borrow();
        let w = &d.tab().workspace.view;
        assert_eq!(w.tree_revision, 0);
        assert!(!w.terminal_open);
        PathBuf::from(&w.cwd).canonicalize().unwrap()
    };
    assert_eq!(
        root.parent().unwrap(),
        std::env::temp_dir().canonicalize().unwrap()
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("astra-ui-")
    );
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "# Workspace checks\n"
    );
    let mut source = tempfile::Builder::new()
        .prefix("workspace.rs")
        .rand_bytes(0)
        .tempfile_in(&root)
        .unwrap();
    let original = "fn main() {\n    println!(\"Ready\");\n}\n";
    source.write_all(original.as_bytes()).unwrap();
    source.flush().unwrap();
    assert!(!root.join(".git").exists());
    fixture_git(&root, &["init", "-b", "workspace-fixture"]);
    fixture_git(&root, &["add", "--", "README.md", "workspace.rs"]);
    fixture_git(
        &root,
        &["commit", "-m", "Disposable checkout for panel tests"],
    );
    let head = fixture_git(&root, &["rev-parse", "HEAD"]);

    gesture(&mut ui, "shell.toggle_files_tab", "cmd+e");
    ui.settle(|d| {
        let w = &d.tab().workspace.view;
        !w.busy && w.files.iter().any(|f| f.path == "workspace.rs")
    });
    ui.app.frames(24);
    assert!(ui.app.find("#files-pane").is_some(), "{}", ui.app.tree());
    ui.app.click(r#"role:treeitem "workspace.rs""#);
    ui.settle(|d| {
        let w = &d.tab().workspace.view;
        w.path == "workspace.rs" && w.editable && w.text == original && !w.busy
    });
    ui.app.frames(24);
    assert!(ui.app.find("#file-viewer").is_some(), "{}", ui.app.tree());
    let edited = "fn main() {\n    println!(\"Workspace ready\");\n}\n";
    ui.app.fill("#code-editor", edited);
    ui.app.frames(8);
    assert_eq!(fs::read_to_string(source.path()).unwrap(), original);
    ui.app.keys("cmd+s");
    ui.settle(|d| !d.tab().workspace.view.busy && d.tab().workspace.view.text == edited);
    assert_eq!(fs::read_to_string(source.path()).unwrap(), edited);
    ui.capture("08-files");

    gesture(&mut ui, "shell.toggle_files_tab", "cmd+e");
    assert!(ui.app.host.run_command("changes"));
    ui.settle(|d| {
        let w = &d.tab().workspace.view;
        !w.busy && w.head == head && w.branch == "workspace-fixture" && w.changes.len() == 1
    });
    ui.app.frames(12);
    ui.app.click(r#"role:button "Compare workspace.rs""#);
    ui.settle(|d| {
        let w = &d.tab().workspace.view;
        !w.busy && w.basis.contains("working tree") && w.diff.contains("Workspace ready")
    });
    assert!(fixture_git(&root, &["diff", "--cached", "--name-only"]).is_empty());
    ui.app.click(r#"role:button "Stage""#);
    ui.settle(|d| {
        let w = &d.tab().workspace.view;
        !w.busy
            && w.changes
                .iter()
                .any(|r| r.path == "workspace.rs" && r.staged && !r.unstaged)
    });
    assert_eq!(
        fixture_git(&root, &["diff", "--cached", "--name-only"]),
        "workspace.rs"
    );
    ui.app.frames(12);
    ui.app.click(r#"role:button "Compare workspace.rs""#);
    ui.settle(|d| {
        let w = &d.tab().workspace.view;
        !w.busy && w.basis.contains(&head) && w.diff.contains("Workspace ready")
    });
    ui.capture("10-git");
    ui.app.click(r#"role:button "Unstage""#);
    ui.settle(|d| {
        let w = &d.tab().workspace.view;
        !w.busy
            && w.changes
                .iter()
                .any(|r| r.path == "workspace.rs" && r.unstaged && !r.staged)
    });
    assert!(fixture_git(&root, &["diff", "--cached", "--name-only"]).is_empty());
    assert_eq!(fs::read_to_string(source.path()).unwrap(), edited);
    assert!(ui.app.host.run_command("dismiss"));
    ui.app.frames(12);
    gesture(&mut ui, "shell.toggle_terminal", "cmd+j");
    assert!(!ui.desk.borrow().tab().workspace.view.terminal_open);
    ui.app.click(r#"role:button "Start terminal""#);
    ui.settle(|d| d.tab().workspace.view.terminal_open);
    ui.app.frames(16);
    // Clear the system prompt before rendering the fixture's output.
    ui.app.fill(
        "#panel-terminal-input",
        r#"PS1='sample $ '; printf '\033[2J\033[H'; /bin/cat workspace.rs"#,
    );
    ui.app.keys("Enter");
    ui.settle(|d| d.tab().workspace.view.terminal.contains("Workspace ready"));
    assert_eq!(ui.app.error(), None);
    ui.capture("09-terminal");
    {
        let mut d = ui.desk.borrow_mut();
        let token = d.tab().token();
        d.act(json!({"token":token,"op":"disconnect","arg":{}}))
            .unwrap();
    }
    ui.settle(|d| !d.tab().harness.view.online && !d.tab().workspace.view.terminal_open);
    assert!(ui.desk.borrow().tab().workspace.view.text.is_empty());
    assert!(ui.desk.borrow().tab().workspace.view.terminal.is_empty());
    assert_eq!(ui.app.error(), None);
}
