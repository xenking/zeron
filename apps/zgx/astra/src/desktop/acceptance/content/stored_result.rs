//! Only the disposable daemon has the stored bytes. Its client receives a
//! receipt, the expected digest and a session-bound identifier over the SDK.
use super::*;
use sha2::{Digest, Sha256};
use std::{env, fs, path::Path};

const SESSION: &str = "session_stored_result_0001";

fn barrier(base: &Path, signal: &str, reply: &str) {
    fs::write(base.join(signal), []).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while !base.join(reply).exists() {
        assert!(
            Instant::now() < until,
            "Fixture did not acknowledge {signal}"
        );
        thread::sleep(Duration::from_millis(15));
    }
}

fn copy(ui: &mut Window, row: &str) -> String {
    output_menu(ui, row);
    let preview = r#"role:menuitem "Copy output preview""#;
    if ui.app.find(preview).is_some() {
        ui.app.click(preview);
    } else {
        ui.app.click(r#"role:menuitem "Copy tool output""#);
    }
    ui.app.frames(8);
    ui.app.desktop.as_ref().unwrap().clipboard().to_owned()
}

fn await_output(ui: &mut Window, ready: impl Fn(&str) -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        ui.settle(|_| true);
        if ready(&ui.app.tree()) {
            return;
        }
        assert!(Instant::now() < until, "Unexpected stored result state");
        thread::sleep(Duration::from_millis(15));
    }
}

#[test]
#[ignore = "requires the isolated local Jcode pair from astra/fixtures/stored_result.py"]
fn isolated_stored_result() {
    let base = PathBuf::from(env::var_os("ASTRA_RESULT_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(base.starts_with("/private/tmp") && base.ends_with("lab-result"));
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    assert_eq!(jcode_sdk::user_jcode_home(), base.join("client"));
    let socket = base.join("runtime/verified.sock");
    assert_eq!(socket.canonicalize().unwrap(), socket);
    assert_eq!(jcode_sdk::api_socket_path(), socket);
    let spec: Value = serde_json::from_slice(&fs::read(base.join("spec.json")).unwrap()).unwrap();
    let legacy = spec["legacy"].as_bool().unwrap();
    let mut desk = Desktop::new(Store::open(base.join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new("http://127.0.0.1:1").unwrap();
    desk.hosts[0].profile = Profile::Local { socket };
    desk.tabs[0].host = desk.hosts[0].clone();
    desk.tabs[0].target = Some(SESSION.into());
    desk.tabs[0].connect();
    let mut ui = Window::make(desk, true);
    ui.settle(|d| {
        let view = &d.tab().harness.view;
        assert!(view.error.is_none(), "{:?}", view.error);
        view.online
            && view.session_id.as_deref() == Some(SESSION)
            && view.rows.iter().any(|r| r.role == "tool")
    });
    let row = {
        let d = ui.desk.borrow();
        let h = &d.tab().harness;
        let client = h.client().unwrap();
        let pid = |key| env::var(key).unwrap().parse::<u32>().unwrap();
        assert_eq!(
            client.runtime_identity.as_ref().unwrap().pid,
            pid("ASTRA_RESULT_API")
        );
        if let Some((daemon, _)) = client.local_session_daemon() {
            assert_eq!(daemon, pid("ASTRA_RESULT_DAEMON"));
        } else {
            assert!(legacy, "A current daemon must prove its identity");
            assert!(h.local_runtime().is_none());
        }
        assert_eq!(client.supports("stored_result_v1"), !legacy);
        assert_eq!(h.local_runtime(), client.local_session_daemon());
        assert!(h.view.local_owner && !h.view.read_only && !d.tab().managed);
        let row = h.view.rows.iter().find(|r| r.role == "tool").unwrap();
        assert_eq!(row.detail["tool"]["id"], "run-1");
        assert_eq!(row.detail["tool"]["name"], "codemode");
        assert_eq!(row.text, spec["receipt"]);
        row.id.clone()
    };
    ui.app.frames(28);
    let open = r#"role:button "Open stored result""#;
    let back = r#"role:button "Show preview""#;
    assert!(ui.app.find(open).is_none());
    ui.app.click(&format!("#tool-result-{row}"));
    assert!(!ui.app.tree().contains("Tool actions"));
    ui.app.frames(24);
    assert_eq!(copy(&mut ui, &row), spec["preview"]);
    ui.capture("stored-live-preview");
    barrier(&base, "preview-ready", "open");
    let refusal = if legacy && ui.app.find(open).is_none() {
        assert!(ui.app.tree().contains("Stored output requires access"));
        "no_host_identity"
    } else {
        if !legacy {
            ui.app.click(open);
            await_output(&mut ui, |tree| tree.contains("Show preview"));
            ui.app.frames(20);
            ui.capture("stored-live-full");
            let output = copy(&mut ui, &row);
            assert_eq!(output.len() as u64, spec["size"].as_u64().unwrap());
            assert_eq!(
                format!("result:{:x}", Sha256::digest(output.as_bytes())),
                spec["handle"]
            );
            ui.app.click(back);
            ui.app.frames(20);
            assert_eq!(copy(&mut ui, &row), spec["preview"]);
            barrier(&base, "preview-restored", "removed");
        }
        ui.app.click(open);
        await_output(&mut ui, |tree| {
            tree.contains("Full output unavailable for this session.")
                || legacy && tree.contains("Jcode has no direct download.")
        });
        if legacy {
            "unsupported"
        } else {
            "missing_artifact"
        }
    };
    assert!(ui.app.find(back).is_none());
    assert_eq!(copy(&mut ui, &row), spec["preview"]);
    ui.capture(if legacy {
        "stored-live-legacy"
    } else {
        "stored-live-missing"
    });
    assert_eq!(ui.app.error(), None);
    fs::write(base.join("passed"), refusal).unwrap();
}
