//! Set ASTRA_TEST_FILES_LAUNCH to the root of an OpenRig checkout with its
//! Bun dependencies installed. Both file services bind only to loopback.
use super::*;
use std::{env, fs, path::Path};

#[track_caller]
fn wait(ui: &mut Window) -> Value {
    ui.settle(|d| {
        let s = d.rig_files.view();
        d.rig_place == "Files" && s["started"] == true && s["busy"] == false
    });
    ui.app.frames(20);
    assert_eq!(ui.app.error(), None);
    ui.desk.borrow().rig_files.view()
}

#[track_caller]
fn click(ui: &mut Window, selector: &str) -> Value {
    ui.app.frames(8);
    let old = ui.desk.borrow().rig_files.view()["stamp"].clone();
    assert!(
        ui.app.find(selector).is_some(),
        "Missing {selector}: {:?}",
        ui.app.texts()
    );
    ui.app.click(selector);
    ui.app.frames(14);
    let view = wait(ui);
    assert_ne!(
        old,
        view["stamp"],
        "No change from {selector}: {:?}",
        ui.app.texts()
    );
    view
}

pub(super) fn files(dir: &Path, source: &Path) -> (Peer, String) {
    let base = dir.join("lab-files");
    assert!(source.is_absolute() && source.join("packages/daemon/src/routes/files.ts").is_file());
    fs::create_dir(&base).unwrap();
    let mut daemon = Peer(
        Process::new("bun")
            .arg("--no-install")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/studio_files.ts"))
            .arg(source)
            .current_dir(&base)
            .env_clear()
            .env("PATH", env::var_os("PATH").unwrap())
            .env("HOME", &base)
            .env("OPENRIG_HOME", base.join("home"))
            .env("TMPDIR", &base)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut url = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap())
        .read_line(&mut url)
        .unwrap();
    assert!(url.trim().starts_with("http://127.0.0.1:"));
    (daemon, url.trim().to_owned())
}

#[test]
#[ignore = "requires Bun and an OpenRig checkout in ASTRA_TEST_FILES_LAUNCH"]
fn studio_files_shared_folders_preview_conflict_and_paired_save() {
    let fixture =
        env::var_os("ASTRA_TEST_FILES_LAUNCH").expect("Set the OpenRig checkout directory");
    let source = Path::new(&fixture).canonicalize().unwrap();
    assert!(source.join("packages/daemon/src/routes/files.ts").is_file());
    // Keep the host's terminal token and operator identity out of both peers.
    if env::var_os("ASTRA_FILES_TEST_CHILD").is_none() {
        let temp = tempfile::tempdir_in("/tmp").unwrap();
        let result = Process::new(env::current_exe().unwrap())
            .args([
                "--exact",
                thread::current().name().unwrap(),
                "--ignored",
                "--nocapture",
            ])
            .env("ASTRA_FILES_TEST_CHILD", "1")
            .env("OPENRIG_HOME", temp.path())
            .env_remove("OPENRIG_AUTH_BEARER_TOKEN")
            .env_remove("OPENRIG_TERMINAL_BEARER_TOKEN")
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    assert!(env::var_os("OPENRIG_AUTH_BEARER_TOKEN").is_none());
    assert!(env::var_os("OPENRIG_TERMINAL_BEARER_TOKEN").is_none());
    let home = env::var_os("OPENRIG_HOME").unwrap();
    assert!(
        Path::new(&home).starts_with("/tmp") && !Path::new(&home).join("terminal-token").exists()
    );
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let base = dir.path().join("lab-files");
    let (_daemon, url) = files(dir.path(), &source);
    let mut d = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
    d.rig = Rig::new(url.trim()).unwrap();
    let mut ui = Window::new(d);
    assert!(ui.app.host.run_command("shared-files"));
    let view = wait(&mut ui);
    assert_eq!(view["folder"]["location"]["root"]["name"], "work", "{view}");
    assert!(
        !fs::read_to_string(base.join("requests.jsonl"))
            .unwrap()
            .contains("/api/hosts")
    );
    ui.capture("studio-files-root");
    let f = click(&mut ui, r#"role:button "Open review""#);
    assert_eq!(f["folder"]["location"]["path"], "review");
    assert_eq!(click(&mut ui, "#rig-files-pin")["pinned"], true);
    click(&mut ui, "#rig-files-up");
    let f = click(&mut ui, r#"role:button "Quick look at first-turn.md""#);
    assert_eq!(f["doc"]["name"], "first-turn.md");
    assert!(ui.app.tree().contains("First-turn review"));
    ui.capture("studio-files-preview");
    click(&mut ui, "#rig-files-close");
    let f = click(&mut ui, r#"role:button "Open mark.svg""#);
    assert!(f["doc"]["image"].is_string() && f["doc"]["editable"] == false);
    assert!(
        ui.app
            .wait_until(|app| app.find("#rig-files-image").is_some()),
        "No decoded bitmap: {:?}",
        ui.app.texts()
    );
    ui.app.frames(12);
    ui.capture("studio-files-image");
    click(&mut ui, "#rig-files-close");
    let png = click(&mut ui, r#"role:button "Open logo.png""#);
    assert_eq!(png["doc"]["size"], 68);
    assert!(
        ui.app
            .wait_until(|app| app.find("#rig-files-image").is_some())
    );
    click(&mut ui, "#rig-files-close");
    let binary = click(&mut ui, r#"role:button "Open binary.bin""#);
    assert!(binary["doc"].is_null() && binary["notice"].as_str().unwrap().contains("Binary"));
    let large = click(&mut ui, r#"role:button "Open partial.txt""#);
    assert_eq!(large["doc"]["limited"], true);
    assert!(ui.app.find("#rig-files-edit").is_none());
    click(&mut ui, "#rig-files-close");
    let denied = click(&mut ui, r#"role:button "Open outside""#);
    assert!(denied["doc"].is_null() && denied["notice"].as_str().unwrap().contains("Outside"));
    ui.capture("studio-files-denied");
    let file = base.join("local/handoff.txt");
    let peer = base.join("paired/handoff.txt");
    click(&mut ui, r#"role:button "Open handoff.txt""#);
    click(&mut ui, "#rig-files-edit");
    ui.app.fill("#code-editor", "Local draft");
    ui.app.frames(12);
    ui.app.click("#rig-place-back");
    ui.settle(|d| d.rig_place.is_empty());
    ui.app.frames(16);
    assert!(ui.app.host.run_command("shared-files"));
    assert_eq!(wait(&mut ui)["editing"], true);
    assert_eq!(ui.app.text("#code-editor"), "Local draft");
    fs::write(&file, "Changed elsewhere").unwrap();
    let conflict = click(&mut ui, "#rig-files-save");
    assert_eq!(conflict["conflict"], true);
    assert_eq!(ui.app.text("#code-editor"), "Local draft");
    assert!(!base.join("local-audit.jsonl").exists());
    assert_eq!(
        click(&mut ui, "#rig-files-latest")["latest"]["content"],
        "Changed elsewhere"
    );
    ui.capture("studio-files-conflict");
    click(&mut ui, "#rig-files-use-latest");
    assert_eq!(ui.app.text("#code-editor"), "Changed elsewhere");
    ui.app.click("#rig-files-restore");
    ui.app.frames(20);
    assert_eq!(ui.app.text("#code-editor"), "Local draft");
    assert_eq!(click(&mut ui, "#rig-files-save")["notice"], "Saved");
    assert_eq!(fs::read_to_string(&file).unwrap(), "Local draft");
    assert_eq!(
        fs::read_to_string(base.join("local-audit.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    click(&mut ui, "#rig-files-close");
    click(&mut ui, "#rig-files-machines");
    assert_eq!(click(&mut ui, "#rig-files-host-1")["host"], "Build server");
    let remote_image = click(&mut ui, r#"role:button "Open logo.png""#);
    assert!(
        remote_image["doc"].is_null()
            && remote_image["notice"].as_str().unwrap().contains("paired")
    );
    let paired = click(&mut ui, r#"role:button "Open handoff.txt""#);
    assert_eq!(paired["doc"]["content"], "Initial text on paired.");
    click(&mut ui, "#rig-files-edit");
    ui.app.fill("#code-editor", "Remote draft");
    ui.app.frames(12);
    ui.capture("studio-files-paired");
    assert_eq!(click(&mut ui, "#rig-files-save")["notice"], "Saved");
    assert_eq!(fs::read_to_string(&peer).unwrap(), "Remote draft");
    assert_eq!(fs::read_to_string(&file).unwrap(), "Local draft");
    assert_eq!(
        fs::read_to_string(base.join("paired-audit.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    let viewport = ui.app.ui.runtime.signal((1320., 846.));
    ui.app.host.window_size(viewport.clone());
    viewport.set((650., 846.));
    ui.app.ui.scene.borrow_mut().resize(650., 846.);
    ui.app.frames(36);
    assert!(ui.app.find("#rig-files-locations").is_some());
    crate::ui_tests::capture(&mut ui.app, "studio-files-narrow", 650, 846);
}
