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

#[path = "files_chat_image.rs"]
mod chat_images;
#[path = "files_ade.rs"]
mod controls;
#[path = "files_guide.rs"]
mod guide;
#[path = "files_remote.rs"]
mod remote;

fn checkout() -> (tempfile::TempDir, Peer, Window, PathBuf) {
    checkout_window(false)
}
fn checkout_window(clipboard: bool) -> (tempfile::TempDir, Peer, Window, PathBuf) {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let socket = tmp.path().join("files.sock");
    let (peer, _) = peer(
        "harness_fixture.py",
        &[
            "--socket",
            socket.to_str().unwrap(),
            "--host",
            "workspace-test",
            "--skills",
            "--session-tools",
            "--finish-after",
            "0.02",
        ],
    );
    let mut desktop = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desktop.rig = Rig::standalone();
    desktop.hosts[0].profile = Profile::Local { socket };
    desktop.hosts[0].self_host_id = Some("workspace-test".into());
    desktop.tabs[0].host = desktop.hosts[0].clone();
    let mut ui = Window::make(desktop, clipboard);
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
    (tmp, peer, ui, root)
}

#[test]
fn native_files_and_terminal_use_the_attached_checkout() {
    let (_tmp, _peer, mut ui, root) = checkout();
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
    assert!(ui.app.host.run_command("files"));
    ui.app.frames(12);
    ui.settle(|d| !d.tab().workspace.view.busy);
    assert!(ui.app.find("#files-pane").is_some());
    let editor = ui
        .app
        .find("#code-editor")
        .unwrap_or_else(|| panic!("{}", ui.app.tree()));
    assert_eq!(
        ui.app.ui.editor(editor).unwrap().editor.borrow().text(),
        edited
    );
    assert!(ui.app.find("#astra-workspace").is_none());
    gesture(&mut ui, "shell.toggle_files_tab", "cmd+e");
    gesture(&mut ui, "shell.toggle_terminal", "cmd+j");
    assert!(!ui.desk.borrow().tab().workspace.view.terminal_open);
    ui.app.click(r#"role:button "Start terminal""#);
    ui.settle(|d| d.tab().workspace.view.terminal_open);
    ui.app.frames(16);
    assert!(
        ui.app.find("#panel-terminal-input").is_none(),
        "Terminal still has only line input"
    );
    ui.app.type_text(
        "#panel-terminal-surface",
        r#"PS1='sample $ '; printf '\033[2J\033[H'; /bin/cat workspace.rs | /usr/bin/tee receipt"#,
    );
    ui.app.keys("Enter");
    ui.settle(|_| {
        fs::read_to_string(root.join("receipt"))
            .unwrap_or_default()
            .contains("Workspace ready")
    });
    assert_eq!(ui.app.error(), None);
    ui.capture("09-terminal");
    gesture(&mut ui, "shell.toggle_terminal", "cmd+j");
    assert!(ui.app.find("#panel-terminal-surface").is_none());
    gesture(&mut ui, "shell.toggle_terminal", "cmd+j");
    assert!(ui.app.find("#panel-terminal-surface").is_some());
    assert!(ui.app.find(r#"role:button "Start terminal""#).is_none());
    exercise_input(&mut ui, &root);
    {
        let mut d = ui.desk.borrow_mut();
        let token = d.tab().token();
        d.act(json!({"token":token,"op":"disconnect","arg":{}}))
            .unwrap();
    }
    ui.settle(|d| !d.tab().harness.view.online && !d.tab().workspace.view.terminal_open);
    assert!(ui.desk.borrow().tab().workspace.view.text.is_empty());
    assert!(ui.app.find("#panel-terminal-surface").is_none());
    assert_eq!(ui.app.error(), None);
}

/// Read the bytes and size delivered to a real foreground program. No
/// controller injection: input comes from ZGX key and pointer events.
fn exercise_input(ui: &mut Window, root: &std::path::Path) {
    let probe = root.join("probe.py");
    fs::write(
        &probe,
        r#"
import os, select, time, tty
from pathlib import Path
tty.setraw(0)
# A cursor reply confirms the emulator has applied both mouse modes.
os.write(1, b'\x1b[?1000h\x1b[?1006h\x1b[6n')
reply = b''
while not reply.endswith(b'R'):
    if not select.select([0], [], [], 3)[0]:
        raise TimeoutError("No terminal cursor reply")
    part = os.read(0, 128)
    if not part or len(reply) > 256:
        raise ValueError("Invalid terminal cursor reply")
    reply += part
initial = os.get_terminal_size(0)
Path('initial').write_text(str(tuple(initial)))
until = time.monotonic() + 15
while time.monotonic() < until:
    if select.select([0], [], [], 0.05)[0]:
        data = os.read(0, 256)
        if not data:
            break
        with open('keys', 'ab') as f:
            f.write(data)
    size = os.get_terminal_size(0)
    if size != initial:
        Path('resized').write_text(str(tuple(size)))
        break
"#,
    )
    .unwrap();
    ui.app.type_text(
        "#panel-terminal-surface",
        "exec /usr/bin/python3 -I -S probe.py",
    );
    ui.app.keys("Enter");
    ui.settle(|_| root.join("initial").is_file());
    ui.app.frames(10);
    ui.app.keys("ArrowUp");
    ui.app.keys("ctrl+c");
    ui.app.click("#panel-terminal-surface");
    let keys = || fs::read(root.join("keys")).unwrap_or_default();
    ui.settle(|_| keys().contains(&b'm'));
    let data = keys();
    assert!(data.windows(3).any(|x| x == b"\x1b[A"), "{data:?}");
    assert!(data.contains(&3), "{data:?}");
    assert!(data.windows(5).any(|x| x == b"\x1b[<0;"), "{data:?}");
    assert!(data.contains(&b'M') && data.contains(&b'm'), "{data:?}");
    ui.app.ui.scene.borrow_mut().resize(1320., 650.);
    ui.settle(|d| root.join("resized").is_file() && !d.tab().workspace.view.terminal_open);
    assert_ne!(
        fs::read(root.join("initial")).unwrap(),
        fs::read(root.join("resized")).unwrap()
    );
    assert!(ui.app.find(r#"role:button "Start terminal""#).is_some());
}

#[test]
fn relaunch_restores_only_the_owner_terminal_tab_without_a_process() {
    let dir = tempfile::tempdir().unwrap();
    let storage = dir.path().join("ui");
    let mut desk = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
    let tab = &mut desk.tabs[0];
    tab.target = Some("same-chat".into());
    tab.harness.view.online = true;
    tab.harness.view.session_id = tab.target.clone();
    tab.harness.view.status = "Idle".into();
    tab.workspace.bind(
        "owner",
        "same-chat",
        dir.path().to_str().unwrap(),
        true,
        None,
        &[],
    );
    let mount = |key: &str, generation: &str, owner: bool| {
        let mut state = desk.state();
        state["token"] = json!(generation);
        state["bookmark_key"] = json!(key);
        state["workspace"]["local_owner"] = json!(owner);
        let app = TestApp::new(|rt| {
            let host = ScriptHost::new(
                rt,
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui/app.luau"),
            )
            .storage(&storage);
            host.shared("platform", "macos");
            host.shared("window", "main");
            host.shared("jcode", true);
            crate::shell_services(&host);
            host.window_size(rt.signal((1320., 846.)));
            host.shared("astra", Lua::from_json(&state.to_string()).unwrap());
            host.action("astra", |v| {
                assert_ne!(
                    v.field("arg").and_then(|arg| arg.field("action")),
                    Some(&Lua::from("terminal"))
                );
            });
            host
        });
        app.ui.scene.borrow_mut().resize(1320., 846.);
        app.frames(32);
        assert_eq!(app.error(), None);
        app
    };
    let start = r#"role:button "Start terminal""#;
    let mut original = mount("alpha:same-chat", "1-1", true);
    assert!(original.find(start).is_none());
    assert!(original.host.run_command("shell.toggle_terminal"));
    original.frames(32);
    assert!(original.find(start).is_some(), "{}", original.tree());
    original.host.save();
    drop(original);
    assert!(mount("beta:same-chat", "2-2", true).find(start).is_none());
    assert!(mount("alpha:same-chat", "1-2", false).find(start).is_none());
    let mut restored = mount("alpha:same-chat", "1-3", true);
    assert!(restored.find(start).is_some(), "{}", restored.tree());
    assert!(restored.find("#panel-terminal-surface").is_none());
    assert!(!desk.tab().workspace.view.terminal_open);

    // An explicit start during a file read must not launch a shell later in
    // another checkout. The action recorder above rejects any such launch.
    let shared = restored.host.shared("astra", Lua::Nil);
    let mut snapshot: Value = serde_json::from_str(&shared.get().to_json()).unwrap();
    snapshot["workspace"]["busy"] = json!(true);
    shared.set(Lua::from_json(&snapshot.to_string()).unwrap());
    restored.frames(8);
    restored.click(start);
    restored.frames(8);
    snapshot["workspace"]["cwd"] = json!("/different-checkout");
    snapshot["workspace"]["busy"] = json!(false);
    shared.set(Lua::from_json(&snapshot.to_string()).unwrap());
    restored.frames(18);
    assert_eq!(restored.error(), None);
    assert!(restored.find(start).is_some());
}
