//! An already connected test window, with file operations on a private
//! in-memory SDK peer. Neither SSH nor a real host is contacted.
use super::*;
use crate::workspace::tests::remote::{
    Store as RemoteFile, UNREADABLE, capabilities, peer as file_peer,
};

fn attach_remote_files(ui: &mut Window, original: &str) -> RemoteFile {
    let (client, file) = file_peer(original);
    {
        let mut desktop = ui.desk.borrow_mut();
        let active = desktop.active;
        let tab = &mut desktop.tabs[active];
        tab.host.profile = Profile::Ssh {
            alias: String::new(),
        };
        let cwd = tab.workspace.view.cwd.clone();
        tab.folders = Default::default();
        tab.workspace.bind(
            &tab.host.name,
            "session_1",
            &cwd,
            false,
            Some(client),
            &capabilities(),
        );
    }
    ui.settle(|d| d.tab().folder_view()["roots"][0]["branch"] == "feature/remote");
    file
}

#[test]
fn remote_files_refresh_only_the_visible_tab_and_keep_a_draft_on_failure() {
    let (_tmp, _peer, mut ui, _root) = checkout();
    let file = attach_remote_files(&mut ui, "original");
    gesture(&mut ui, "shell.toggle_files_tab", "cmd+e");
    ui.settle(|d| !d.tab().workspace.view.files.is_empty());
    ui.app.frames(16);
    ui.app.click(r#"role:treeitem "remote.rs""#);
    ui.settle(|d| d.tab().workspace.view.edit_offer.is_some());
    ui.app.frames(16);
    *file.lock().unwrap() = UNREADABLE.into();
    gesture(&mut ui, "shell.toggle_files_tab", "cmd+e");
    gesture(&mut ui, "shell.toggle_files_tab", "cmd+e");
    ui.settle(|d| d.tab().workspace.view.edit_offer.is_none());
    ui.app.frames(16);
    assert!(ui.app.find("#remote-file-edit").is_none());
    *file.lock().unwrap() = "original".into();
    ui.app.click(r#"role:button "Reopen""#);
    ui.settle(|d| d.tab().workspace.view.edit_offer.is_some());
    ui.app.frames(16);
    ui.app.click("#remote-file-edit");
    ui.settle(|d| d.tab().workspace.view.editable);
    ui.app.frames(16);
    let draft = "This belongs to remote.rs";
    ui.app.fill("#code-editor", draft);
    ui.app.frames(16);

    // Native Files opens a second tab when the foreground buffer is dirty.
    ui.app.click(r#"role:button "Toggle File Tree""#);
    ui.app.frames(16);
    ui.app.click(r#"role:treeitem "second.rs""#);
    ui.settle(|d| {
        let w = &d.tab().workspace.view;
        w.path == "second.rs" && w.edit_offer.is_some()
    });
    ui.app.frames(16);
    for name in ["remote.rs", "second.rs"] {
        let before = ui.desk.borrow().tab().workspace.view.document_revision;
        ui.app.click(&format!(r#"role:tab "{name}""#));
        ui.settle(|d| {
            let w = &d.tab().workspace.view;
            !w.busy && w.document_revision > before
        });
        ui.app.frames(16);
        let desk = ui.desk.borrow();
        let w = &desk.tab().workspace.view;
        assert_eq!(w.path, name);
        assert_eq!(w.document_revision, before + 1);
        assert_eq!(w.editable, name == "remote.rs");
    }
    ui.app.click("#remote-file-edit");
    ui.settle(|d| d.tab().workspace.view.editable);
    ui.app.frames(16);
    ui.app.click(r#"role:tab "remote.rs""#);
    ui.settle(|d| {
        let w = &d.tab().workspace.view;
        w.path == "remote.rs" && w.editable
    });
    ui.app.frames(16);
    *file.lock().unwrap() = UNREADABLE.into();
    gesture(&mut ui, "shell.toggle_files_tab", "cmd+e");
    gesture(&mut ui, "shell.toggle_files_tab", "cmd+e");
    ui.settle(|d| !d.tab().workspace.view.editable);
    ui.app.frames(16);
    assert!(ui.app.find("#remote-file-edit").is_none());
    let viewer = ui.app.find("#code-viewer").unwrap();
    assert_eq!(
        ui.app.ui.editor(viewer).unwrap().editor.borrow().text(),
        draft
    );
    assert!(ui.app.find("#session-file-save").is_none());
    *file.lock().unwrap() = "original".into();
    ui.app.click(r#"role:button "Reopen""#);
    ui.settle(|d| {
        let w = &d.tab().workspace.view;
        w.path == "remote.rs" && w.edit_offer.is_some()
    });
    ui.app.frames(16);
    ui.app.click("#remote-file-edit");
    ui.settle(|d| d.tab().workspace.view.editable);
    ui.app.frames(16);
    let editor = ui.app.find("#code-editor").unwrap();
    assert_eq!(
        ui.app.ui.editor(editor).unwrap().editor.borrow().text(),
        draft
    );
    assert_eq!(*file.lock().unwrap(), "original");
}

#[test]
fn remote_editor_requires_explicit_file_consent_and_keeps_conflicting_edits() {
    let (_tmp, _peer, mut ui, root) = checkout();
    let local = root.join("remote.rs");
    fs::write(&local, "local file").unwrap();
    let original = "fn message() -> &'static str {\n    \"Ready\"\n}\n";
    let file = attach_remote_files(&mut ui, original);
    assert!(
        ui.app.texts().iter().any(|t| t.contains("feature/remote")),
        "{:?}",
        ui.app.texts()
    );
    assert_eq!(ui.desk.borrow().tab().folder_view()["git"], false);
    gesture(&mut ui, "shell.toggle_files_tab", "cmd+e");
    ui.settle(|d| !d.tab().workspace.view.files.is_empty());
    ui.app.frames(20);
    ui.app.click(r#"role:treeitem "remote.rs""#);
    ui.settle(|d| d.tab().workspace.view.edit_offer.is_some());
    ui.app.frames(20);
    assert!(!ui.desk.borrow().tab().workspace.view.editable);
    assert_eq!(*file.lock().unwrap(), original);
    ui.capture("remote-preview");
    ui.app.click("#remote-file-edit");
    ui.settle(|d| d.tab().workspace.view.editable);
    ui.app.frames(20);
    assert!(ui.app.find("#remote-file-edit").is_none());
    let edited = "fn message() -> &'static str {\n    \"Saved\"\n}\n";
    ui.app.fill("#code-editor", edited);
    ui.app.frames(12);
    assert_eq!(*file.lock().unwrap(), original);
    ui.app.keys("cmd+s");
    ui.settle(|d| d.tab().workspace.view.text == edited && !d.tab().workspace.view.busy);
    ui.app.frames(16);
    assert_eq!(*file.lock().unwrap(), edited);
    ui.capture("remote-saved");
    assert!(
        ui.app.find("#session-file-save").is_none(),
        "{:?}",
        ui.app.texts()
    );

    let draft = "fn message() -> &'static str {\n    \"My unsaved edit\"\n}\n";
    ui.app.fill("#code-editor", draft);
    ui.app.frames(12);
    *file.lock().unwrap() = "Concurrent update".into();
    ui.app.keys("cmd+s");
    ui.settle(|d| d.tab().workspace.view.error.contains("not confirmed"));
    ui.app.frames(16);
    let node = ui.app.find("#code-editor").unwrap();
    let editor = ui.app.ui.editor(node).unwrap();
    assert_eq!(editor.editor.borrow().text(), draft);
    assert!(
        ui.app.find("#session-file-save").is_some(),
        "{}",
        ui.app.tree()
    );
    assert_eq!(*file.lock().unwrap(), "Concurrent update");
    assert_eq!(fs::read_to_string(local).unwrap(), "local file");
    ui.capture("remote-conflict");
    ui.app.click(r#"role:button "Reopen""#);
    ui.settle(|d| d.tab().workspace.view.text == "Concurrent update");
    ui.app.frames(16);
    assert!(ui.app.find("#remote-file-edit").is_none());
    let node = ui.app.find("#code-viewer").unwrap();
    assert_eq!(
        ui.app.ui.editor(node).unwrap().editor.borrow().text(),
        draft
    );
    ui.app.keys("cmd+s");
    ui.app.frames(12);
    assert_eq!(*file.lock().unwrap(), "Concurrent update");
    ui.capture("remote-reconcile");
    ui.app.click(r#"role:button "Keep Mine""#);
    ui.app.frames(12);
    ui.app.click("#remote-file-edit");
    ui.settle(|d| d.tab().workspace.view.editable);
    ui.app.frames(16);
    assert_eq!(*file.lock().unwrap(), "Concurrent update");
    let node = ui.app.find("#code-editor").unwrap();
    assert_eq!(
        ui.app.ui.editor(node).unwrap().editor.borrow().text(),
        draft
    );
    ui.app.click("#session-file-save");
    ui.settle(|d| d.tab().workspace.view.text == draft);
    assert_eq!(*file.lock().unwrap(), draft);
    ui.app.frames(16);
    ui.app.fill(
        "#code-editor",
        "Unsaved edits after a second concurrent write",
    );
    ui.app.frames(12);
    *file.lock().unwrap() = "Host version".into();
    ui.app.keys("cmd+s");
    ui.settle(|d| d.tab().workspace.view.error.contains("not confirmed"));
    ui.app.frames(16);
    ui.app.click(r#"role:button "Reopen""#);
    ui.settle(|d| d.tab().workspace.view.text == "Host version");
    ui.app.frames(16);
    ui.app.click(r#"role:button "Reload""#);
    ui.app.frames(16);
    let node = ui.app.find("#code-viewer").unwrap();
    assert_eq!(
        ui.app.ui.editor(node).unwrap().editor.borrow().text(),
        "Host version"
    );
    assert_eq!(*file.lock().unwrap(), "Host version");
    assert!(ui.app.find("#remote-file-edit").is_some());
    assert!(ui.app.find("#session-file-save").is_none());
    assert!(!ui.app.texts().iter().any(|text| text == "Edited"));
}

// The companion fixture launches a pinned, isolated daemon and four bridges.
// Its socket is local. Force the remote editor path on the attached SDK
// connection to exercise the same code as a remote transport without SSH.
#[test]
#[ignore = "run astra/fixtures/paired_workspace.py with both test binaries"]
fn paired_workspace() {
    let dir = PathBuf::from(std::env::var_os("ASTRA_PAIRED_WORKSPACE").unwrap());
    assert_eq!(dir.canonicalize().unwrap(), dir);
    assert_eq!(dir.parent(), Some(std::path::Path::new("/private/tmp")));
    assert!(
        dir.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("z-edit-")
    );
    let id = std::env::var("ASTRA_PAIRED_ID").unwrap();
    let root = dir.join("project");
    let file = root.join("edit.rs");
    assert_eq!(fs::read_to_string(&file).unwrap(), "new ✓");
    let mut desktop = Desktop::new(Store::open(dir.join("test-profile")).unwrap()).unwrap();
    desktop.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desktop.hosts[0].profile = Profile::Local {
        socket: dir.join("approved.sock"),
    };
    desktop.hosts[0].name = "Lab Mac".into();
    desktop.tabs[0].host = desktop.hosts[0].clone();
    let mut ui = Window::new(desktop);
    ui.app.click("#connect");
    ui.settle(|d| {
        let view = &d.tab().harness.view;
        assert!(view.error.is_none(), "{:?}", view.error);
        view.online
            && view
                .host_id
                .as_ref()
                .is_none_or(|host| !d.rig.is_checking(host))
    });
    {
        let mut d = ui.desk.borrow_mut();
        let token = d.tab().token();
        d.act(json!({"token":token,"op":"open","arg":{"id":id}}))
            .unwrap();
    }
    ui.settle(|d| {
        let tab = d.tab();
        assert!(
            tab.harness.view.error.is_none(),
            "{:?}",
            tab.harness.view.error
        );
        tab.workspace.view.session == id && tab.workspace.view.local_owner
    });
    {
        let mut d = ui.desk.borrow_mut();
        let active = d.active;
        let tab = &mut d.tabs[active];
        assert_eq!(tab.workspace.view.cwd, root.to_str().unwrap());
        tab.host.profile = Profile::Ssh {
            alias: String::new(),
        };
        tab.folders = Default::default();
        tab.workspace.bind(
            &tab.host.name,
            &id,
            root.to_str().unwrap(),
            false,
            tab.harness.client(),
            &tab.harness.view.capabilities,
        );
        assert!(tab.workspace.view.remote_edit);
    }
    ui.settle(|d| d.tab().folder_view()["roots"][0]["branch"] == "feature/remote");
    assert_eq!(ui.desk.borrow().tab().folder_view()["git"], false);
    gesture(&mut ui, "shell.toggle_files_tab", "cmd+e");
    ui.settle(|d| {
        d.tab()
            .workspace
            .view
            .files
            .iter()
            .any(|f| f.path == "edit.rs")
    });
    ui.app.frames(16);
    ui.app.click(r#"role:treeitem "edit.rs""#);
    ui.settle(|d| d.tab().workspace.view.edit_offer.is_some());
    ui.app.frames(16);
    assert!(!ui.desk.borrow().tab().workspace.view.editable);
    ui.capture("remote-paired-preview");
    ui.app.click("#remote-file-edit");
    ui.settle(|d| d.tab().workspace.view.editable);
    ui.app.frames(16);
    let edited = "fn show() -> &'static str {\n    \"Saved ✓\"\n}\n";
    ui.app.fill("#code-editor", edited);
    ui.app.frames(16);
    assert_eq!(fs::read_to_string(&file).unwrap(), "new ✓");
    ui.app.keys("cmd+s");
    ui.settle(|d| d.tab().workspace.view.text == edited && !d.tab().workspace.view.busy);
    ui.app.frames(16);
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    assert!(ui.app.find("#session-file-save").is_none());
    ui.capture("remote-paired-saved");
    ui.verify_guest_git("edit.rs", "Saved ✓", "remote-paired", Some(&root));
}

impl Window {
    pub(in crate::desktop::acceptance) fn verify_guest_git(
        &mut self,
        path: &str,
        added: &str,
        capture: &str,
        local_fixture: Option<&std::path::Path>,
    ) {
        let index = |expected: &str| {
            if let Some(root) = local_fixture {
                assert_eq!(
                    fixture_git(root, &["diff", "--cached", "--name-only"]),
                    expected
                );
            }
        };
        let changed = |d: &Desktop, staged: bool| {
            let w = &d.tab().workspace.view;
            assert!(!w.local_owner && w.error.is_empty(), "{}", w.error);
            !w.busy
                && w.changes.len() == 1
                && w.changes[0].path == path
                && w.changes[0].staged == staged
                && w.changes[0].unstaged != staged
        };
        index("");
        assert!(self.app.host.run_command("changes"));
        self.settle(|d| changed(d, false));
        let head = self.desk.borrow().tab().workspace.view.head.clone();
        assert_eq!(head.len(), 40);
        for staged in [false, true] {
            self.app.frames(18);
            self.app.click(&format!(r#"role:button "Compare {path}""#));
            self.settle(|d| {
                let w = &d.tab().workspace.view;
                changed(d, staged)
                    && w.head == head
                    && w.diff.contains(added)
                    && if staged {
                        w.basis.contains(&head[..8])
                    } else {
                        w.basis.contains(path)
                    }
            });
            self.app.frames(16);
            index(if staged { path } else { "" });
            let side = if staged { "index" } else { "working" };
            self.capture(&format!("{capture}-git-{side}"));
            self.app.click(if staged {
                r#"role:button "Unstage""#
            } else {
                r#"role:button "Stage""#
            });
            self.settle(|d| changed(d, !staged));
        }
        index("");
        let d = self.desk.borrow();
        let w = &d.tab().workspace.view;
        assert_eq!(w.head, head);
        assert!(w.diff.is_empty() && w.basis.is_empty() && !w.terminal_open);
    }
}
