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
    }
}
