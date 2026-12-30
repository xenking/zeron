//! Explicitly opt in to the same isolated remote guest over SSH and Iroh.
//! The optional write path requires a separate marker, guest-only path, account
//! and exact, disposable file contents. The default scenario never writes.
use super::*;

const SESSION: &str = "session_lan_0001";
const TITLE: &str = "Review remote project";

#[test]
#[ignore = "requires a disposable Jcode guest, trusted SSH alias and a private Iroh ticket"]
fn guest_connections_and_trace() {
    let root = PathBuf::from(env::var_os("ASTRA_REMOTE_GUEST").unwrap());
    let read = |k: &str| fs::read_to_string(root.join(k)).unwrap().trim().to_string();
    assert_eq!(jcode_sdk::user_jcode_home(), root.join("store"));
    let mode = read("mode");
    assert!(matches!(mode.as_str(), "ssh" | "iroh"));
    let tmp = tempfile::tempdir().unwrap();
    let mut ui = launch(tmp.path());
    ui.desk.borrow_mut().rig = Rig::new("http://127.0.0.1:1").unwrap();
    ui.app.click(&format!("#{mode}-settings"));
    ui.app.frames(20);
    if mode == "ssh" {
        ui.app.fill("#ssh-alias", &read("alias"));
    } else {
        ui.app.fill(r#"role:textbox "Name (optional)""#, "Lab");
        ui.app
            .fill(r#"role:textbox "Endpoint ID or ticket""#, &read("ticket"));
        ui.app
            .fill(r#"role:textbox "Relay URLs (optional)""#, &read("relay"));
    }
    ui.app.frames(8);
    ui.app.click(r#"role:button "Save profile""#);
    ui.settle(|d| {
        assert!(d.notice.is_empty(), "{}", d.notice);
        d.hosts.len() == 2
    });
    let name = ui.desk.borrow().hosts[1].name.clone();
    assert!(ui.desk.borrow().tabs.iter().all(|t| !t.harness.view.online));
    drop(ui);

    let mut ui = launch(tmp.path());
    ui.desk.borrow_mut().rig = Rig::new("http://127.0.0.1:1").unwrap();
    ui.app
        .click(&format!(r##"#jcode-inspector >> role:button "{name}""##));
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        if v.catalog.is_empty() {
            return false;
        }
        assert!(
            v.catalog.len() == 1 && v.catalog[0].id == SESSION,
            "Expected only the guest fixture"
        );
        true
    });
    ui.app.frames(24);
    let row = format!(r##"#shell-sidebar >> role:button "{TITLE}""##);
    assert!(ui.app.find(&row).is_some(), "Guest checkout missing");
    if mode == "ssh" && root.join("allow-guest-rename").exists() {
        let work = read("allow-guest-rename");
        assert!(work.starts_with("/run/ztest-") && work.ends_with("/workspace"));
        assert_eq!(Path::new(&work).components().count(), 4);
        assert_eq!(read("allow-guest-replace"), work);
        let changed = "Check remote channel";
        super::super::navigation::rename(&mut ui, TITLE, changed);
        assert!(ui.desk.borrow().tab().target.is_none());
        ui.capture("lan-ssh-rename");
        super::super::navigation::rename(&mut ui, changed, TITLE);
        assert!(ui.desk.borrow().tab().target.is_none());
    }
    ui.app.click(&row);
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?}", v.error);
        v.session_id.as_deref() == Some(SESSION)
            && v.rows.iter().any(|r| r.text.contains("trial branch"))
    });
    {
        let d = ui.desk.borrow();
        assert!(!d.tab().harness.view.local_owner);
        assert!(!d.tab().workspace.view.terminal_open);
        assert_eq!(d.agent_view()["available"], false);
        let v = &d.tab().harness.view;
        println!(
            "{mode} attached. Session rows {}, capabilities {}, trace {}, host verified {}.",
            v.rows.len(),
            v.capabilities.len(),
            v.capabilities.iter().any(|c| c == "history_trace_v1"),
            v.host_id.is_some()
        );
    }
    ui.app.frames(25);
    ui.capture(&format!("lan-{mode}-chat"));
    assert!(ui.app.find("#trace-open").is_some());
    ui.app.click("#trace-open");
    ui.settle(|_| true);
    ui.app.frames(18);
    assert!(ui.app.find("#trace-page").is_some());
    ui.capture(&format!("lan-{mode}-session"));
    ui.app.keys("Escape");
    ui.settle(|_| true);
    ui.app.frames(22);
    assert!(ui.app.find("#trace-page").is_none());
    if !ui.desk.borrow().tab().workspace.view.can_browse {
        println!("Remote files not advertised by this server.");
        return;
    }
    assert!(ui.app.host.run_command("shell.toggle_files_tab"));
    ui.settle(|d| {
        d.tab()
            .workspace
            .view
            .files
            .iter()
            .any(|f| f.path == "review.rs")
    });
    ui.app.frames(18);
    ui.app.click(r#"role:treeitem "review.rs""#);
    ui.settle(|d| !d.tab().workspace.view.busy);
    ui.app.frames(22);
    assert!(ui.app.find("#code-viewer").is_some());
    assert!(ui.app.find("#session-file-save").is_none());
    ui.capture(&format!("lan-{mode}-file"));
    if root.join("allow-guest-replace").exists() {
        let work = read("allow-guest-replace");
        assert!(work.starts_with("/run/ztest-") && work.ends_with("/workspace"));
        assert_eq!(Path::new(&work).components().count(), 4);
        ui.settle(|d| d.tab().folder_view()["roots"][0]["branch"] == "trial");
        let original = "fn main() {\n    println!(\"LAN fixture\");\n}\n";
        let after_ssh = "fn main() {\n    println!(\"SSH saved ✓\");\n}\n";
        let (expected, edited) = if mode == "ssh" {
            (original, after_ssh)
        } else {
            (after_ssh, original)
        };
        {
            let d = ui.desk.borrow();
            let t = d.tab();
            assert_eq!(t.workspace.view.text, expected);
            assert_eq!(t.folder_view()["roots"][0]["path"], work);
            assert!(!t.workspace.view.editable);
            assert!(t.workspace.view.remote_edit);
            assert!(
                t.harness
                    .view
                    .capabilities
                    .iter()
                    .any(|s| s == "history_trace_v1")
            );
        }
        if mode == "iroh" && root.join("allow-guest-index").exists() {
            assert_eq!(read("allow-guest-index"), work);
            ui.verify_guest_git("review.rs", "SSH saved ✓", "lan-iroh", None);
            assert!(ui.app.host.run_command("files"));
            ui.app.frames(20);
        }
        ui.settle(|d| d.tab().workspace.view.edit_offer.is_some());
        ui.app.frames(18);
        ui.app.click("#remote-file-edit");
        ui.settle(|d| d.tab().workspace.view.editable);
        ui.app.frames(20);
        ui.app.fill("#code-editor", edited);
        ui.app.frames(16);
        ui.app.keys("cmd+s");
        ui.settle(|d| d.tab().workspace.view.text == edited && !d.tab().workspace.view.busy);
        ui.app.frames(16);
        assert!(ui.app.find("#session-file-save").is_none());
        ui.capture(&format!("lan-{mode}-saved"));
        if mode == "ssh" && root.join("allow-guest-index").exists() {
            assert_eq!(read("allow-guest-index"), work);
            ui.verify_guest_git("review.rs", "SSH saved ✓", "lan-ssh", None);
        } else if mode == "iroh" && root.join("allow-guest-index").exists() {
            assert!(ui.app.host.run_command("changes"));
            ui.settle(|d| {
                let w = &d.tab().workspace.view;
                !w.busy && w.git_revision > 0 && !w.head.is_empty() && w.changes.is_empty()
            });
            ui.app.frames(16);
            assert!(ui.app.texts().iter().any(|s| s == "No visible changes"));
            ui.capture("lan-iroh-restored");
        }
        // A separate fixture marker opts in to the held queue exercise.
        if root.join("allow-guest-queue").exists() {
            assert_eq!(read("allow-guest-queue"), work);
            held_queue(&mut ui, &root, &mode, &work);
        }
    }
}

// SSH writes once. A fresh app on Iroh reads back the server-owned bytes
// after the Mac sources are gone, then removes the item without sending it.
fn held_queue(ui: &mut Window, root: &Path, mode: &str, work: &str) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use jcode_sdk::api::Attachment;

    const TEXT: &str = "Review [#file 1] [video 1] [#image 1]";
    const PROBE: &[u8] = b"\x00guest\xff\n";
    let receipt = root.join("queue-receipt");
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    let token = work
        .strip_prefix("/run/ztest-")
        .unwrap()
        .strip_suffix("/workspace")
        .unwrap();
    assert!(token.len() == 18 && token.bytes().all(|b| b.is_ascii_hexdigit()));
    let client = {
        let d = ui.desk.borrow();
        let t = d.tab();
        let v = &t.harness.view;
        assert_eq!(v.session_id.as_deref(), Some(SESSION));
        assert_eq!(v.working_dir.as_deref(), Some(work));
        assert!(!v.local_owner && !v.read_only && !v.running && v.online);
        assert!(matches!(
            (mode, &t.host.profile),
            ("ssh", Profile::Ssh { .. }) | ("iroh", Profile::Iroh { .. })
        ));
        t.harness.client().unwrap()
    };
    let dispatch = |ui: &Window, cmd| {
        let mut d = ui.desk.borrow_mut();
        let idx = d.active;
        d.tabs[idx].harness.dispatch(cmd).unwrap();
    };
    if mode == "ssh" {
        assert!(!receipt.exists() && client.get_queued_prompts(SESSION).unwrap().is_empty());
        let source = tempfile::tempdir_in(root.join("tmp")).unwrap();
        let files = ["probe.bin", "clip.mp4", "still.png"].map(|name| source.path().join(name));
        for (path, bytes) in files.iter().zip([PROBE, b"clip", b"still"]) {
            fs::write(path, bytes).unwrap();
        }
        dispatch(
            ui,
            Command::Compose {
                text: TEXT.into(),
                mode: "after_yield".into(),
                skill: None,
                pinned: false,
                files: files.to_vec(),
                pastes: vec![],
                context_folders: Default::default(),
                working_dir: None,
            },
        );
        ui.settle(|d| {
            let v = &d.tab().harness.view;
            assert!(v.error.is_none() && !v.running);
            v.queue.len() == 1 && v.unconfirmed_id.is_none()
        });
        source.close().unwrap();
        assert!(files.iter().all(|f| !f.exists()));
        fs::write(&receipt, &ui.desk.borrow().tab().harness.view.queue[0].id).unwrap();
    }
    let id = fs::read_to_string(receipt).unwrap();
    assert!(!id.is_empty());
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none() && !v.running);
        v.queue.len() == 1
            && v.queue[0].id == id
            && v.queue[0].text == TEXT
            && v.queue[0].attachments == 3
    });
    let rows = client.get_queued_prompts(SESSION).unwrap();
    let [row] = rows.as_slice() else {
        panic!("Expected one held item")
    };
    assert_eq!(row.client_id, id);
    assert_eq!(row.content, TEXT);
    assert_eq!(
        row.images,
        [
            ("video/mp4".into(), STANDARD.encode(b"clip")),
            ("image/png".into(), STANDARD.encode(b"still")),
        ]
    );
    assert_eq!(
        row.attachments,
        [Attachment::File {
            name: "probe.bin".into(),
            mime: "application/octet-stream".into(),
            size: PROBE.len() as u64,
            data: Some(STANDARD.encode(PROBE)),
            path: None,
        }]
    );
    ui.capture(&format!("lan-{mode}-queue"));
    if mode == "iroh" {
        dispatch(ui, Command::Remove { id });
        ui.settle(|d| {
            let v = &d.tab().harness.view;
            assert!(v.error.is_none() && !v.running);
            v.queue.is_empty()
        });
        assert!(client.get_queued_prompts(SESSION).unwrap().is_empty());
    }
}
