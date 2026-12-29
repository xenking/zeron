//! Native ZGX through the real Bun Studio HTTP handler, request guard,
//! attention store and send routes. Core and the network run in memory.
use super::studio_mail::{click, wait};
use super::*;
use std::{env, fs, path::Path};

pub(super) fn studio(dir: &Path) -> (Peer, String) {
    let path =
        env::var_os("OPENRIG_STUDIO_TEST_DIR").expect("Set the OpenRig packages/studio directory");
    let source = Path::new(&path).canonicalize().unwrap();
    assert!(source.join("server/host.mjs").is_file());
    let base = dir.canonicalize().unwrap();
    assert!(base.starts_with("/private/tmp") || base.starts_with("/tmp"));
    let workspace = base.join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    assert_eq!(workspace.canonicalize().unwrap(), workspace);
    let mut peer = Peer(
        Process::new("bun")
            .arg("--no-install")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/studio_native.mjs"))
            .arg(&workspace)
            .current_dir(&base)
            .env_clear()
            .env("PATH", env::var_os("PATH").unwrap())
            .env("HOME", &base)
            .env("TMPDIR", &base)
            .env("OPENRIG_STUDIO_TEST_DIR", source)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut url = String::new();
    BufReader::new(peer.0.stdout.take().unwrap())
        .read_line(&mut url)
        .unwrap();
    assert!(url.trim().starts_with("http://127.0.0.1:"));
    (peer, url.trim().to_owned())
}

#[test]
#[ignore = "requires Bun and a local OpenRig checkout in OPENRIG_STUDIO_TEST_DIR"]
fn studio_native_mail_actions_and_jcode_conversation() {
    // A Files client obtains the operator token from the environment or
    // OPENRIG_HOME. Never use a configured token even with a loopback peer.
    if env::var_os("ASTRA_MAIL_TEST_CHILD").is_none() {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let result = Process::new(env::current_exe().unwrap())
            .args([
                "--exact",
                thread::current().name().unwrap(),
                "--ignored",
                "--nocapture",
            ])
            .env("ASTRA_MAIL_TEST_CHILD", "1")
            .env("OPENRIG_HOME", home.path())
            .env_remove("OPENRIG_AUTH_BEARER_TOKEN")
            .env_remove("OPENRIG_TERMINAL_BEARER_TOKEN")
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    let home = env::var_os("OPENRIG_HOME").unwrap();
    assert!(
        Path::new(&home).starts_with("/tmp") && !Path::new(&home).join("terminal-token").exists()
    );
    assert!(env::var_os("OPENRIG_AUTH_BEARER_TOKEN").is_none());
    assert!(env::var_os("OPENRIG_TERMINAL_BEARER_TOKEN").is_none());
    let source = Path::new(&env::var_os("OPENRIG_STUDIO_TEST_DIR").unwrap())
        .canonicalize()
        .unwrap();
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let (_studio, url) = studio(dir.path());
    let journal = dir.path().join("workspace/activity");
    let mut desk = Desktop::new(Store::open(dir.path().join("profile")).unwrap()).unwrap();
    let (_files, core) =
        super::studio_files::files(dir.path(), source.parent().unwrap().parent().unwrap());
    desk.rig = Rig::new(&core).unwrap();
    desk.studio = url;
    let mut ui = Window::new(desk);
    assert!(ui.app.host.run_command("mail"));
    let mail = wait(&mut ui, "current");
    assert_eq!(mail["items"][0]["title"], "Keep edit?");
    assert_eq!(mail["items"][0]["ref"], "EX-1024");
    assert_eq!(mail["items"][0]["links"][0]["label"], "first-turn.md");
    let requests = dir.path().join("lab-files/requests.jsonl");
    assert!(!requests.exists());
    ui.app.fill("#rig-mail-search", "EX-1024");
    ui.app.frames(18);
    click(&mut ui, "#rig-mail-row-1");
    click(&mut ui, "#rig-mail-file-1");
    ui.settle(|d| {
        let v = d.rig_files.view();
        v["started"] == true && v["busy"] == false
    });
    ui.app.frames(32);
    let doc = ui.desk.borrow().rig_files.view();
    assert_eq!(doc["doc"]["name"], "first-turn.md", "{doc}");
    assert!(ui.app.tree().contains("First-turn review"));
    assert!(!fs::read_to_string(requests).unwrap().contains("POST"));
    ui.capture("studio-live-file-link");
    click(&mut ui, "#rig-place-back");
    // Publish the restored section before waiting for Studio's new snapshot.
    ui.settle(|d| d.rig_place == "Inbox");
    let returned = wait(&mut ui, "current");
    assert_eq!(returned["items"][0]["id"], mail["items"][0]["id"]);
    let search = ui.app.find("#rig-mail-search").unwrap();
    assert_eq!(
        ui.app
            .ui
            .editor(search)
            .unwrap()
            .editor
            .borrow()
            .text()
            .as_ref(),
        "EX-1024"
    );
    ui.app.fill("#rig-mail-search", "");
    ui.app.frames(12);
    click(&mut ui, "#rig-mail-later");
    assert_eq!(
        wait(&mut ui, "current")["items"].as_array().unwrap().len(),
        0
    );
    click(&mut ui, "#rig-mail-saved");
    assert_eq!(wait(&mut ui, "later")["items"][0]["restore"], true);
    click(&mut ui, "#rig-mail-restore");
    assert_eq!(wait(&mut ui, "later")["receipt"]["action"], "layer");
    assert!(ui.app.host.run_command("sent"));
    wait(&mut ui, "sent");
    assert!(ui.app.host.run_command("mail"));
    wait(&mut ui, "current");
    click(&mut ui, "#rig-mail-discussion");
    let opened = wait(&mut ui, "current");
    assert_eq!(opened["items"][0]["ask"], true);
    assert!(ui.app.tree().contains("The selected default model."));
    assert!(!opened.to_string().contains(&"a".repeat(64)));
    assert!(!journal.exists());
    ui.capture("studio-live-inbox");

    click(&mut ui, "#rig-mail-ask");
    ui.app.fill("#rig-mail-field", "How was this tested?");
    click(&mut ui, "#rig-mail-send");
    let thread = wait(&mut ui, "current");
    assert_eq!(thread["receipt"]["action"], "ask");
    assert!(
        thread["items"][0]["thread"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["text"] == "How was this tested?")
    );
    ui.capture("studio-live-thread");

    click(&mut ui, "#rig-mail-reply");
    ui.app.fill("#rig-mail-field", "Keep both tests.");
    click(&mut ui, "#rig-mail-send");
    assert_eq!(wait(&mut ui, "current")["receipt"]["action"], "reply");
    click(&mut ui, "#rig-mail-answer-1-2");
    let mail = wait(&mut ui, "current");
    assert_eq!(mail["receipt"]["action"], "answer");
    assert!(mail["items"].as_array().unwrap().is_empty());
    assert_eq!(fs::read_to_string(&journal).unwrap(), "ask\nnote\nanswer\n");

    click(&mut ui, "#rig-mail-history");
    let decisions = wait(&mut ui, "decided");
    let question = &decisions["items"][0]["questions"][0];
    assert_eq!(question["selected"], question["options"][1]["id"]);
    assert_eq!(question["options"][1]["label"], "Keep edit");
    assert_eq!(decisions["items"][0]["thread"], json!([]));
    ui.capture("studio-live-history");
    click(&mut ui, "#rig-mail-replies");
    assert!(
        wait(&mut ui, "replies")["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["text"] == "Keep both tests.")
    );

    assert!(ui.app.host.run_command("sent"));
    wait(&mut ui, "sent");
    click(&mut ui, "#rig-mail-discussion");
    let sent = wait(&mut ui, "sent");
    assert_eq!(sent["items"][0]["loaded"], true);
    assert!(ui.app.tree().contains("Checks passed"));
    assert!(ui.app.tree().contains("Run the release checks."));
    ui.capture("studio-live-sent");
    click(&mut ui, "#rig-mail-new-request");
    wait(&mut ui, "messages");
    click(&mut ui, "#rig-mail-row-1");
    wait(&mut ui, "messages");
    click(&mut ui, "#rig-mail-request");
    ui.app.fill("#rig-mail-field", "Confirm the signature.");
    click(&mut ui, "#rig-mail-send");
    assert_eq!(wait(&mut ui, "messages")["receipt"]["action"], "request");
    assert!(ui.app.tree().contains("Confirm the signature."));
    ui.capture("studio-live-request");
    assert_eq!(
        fs::read_to_string(&journal).unwrap(),
        "ask\nnote\nanswer\nrequest\n"
    );
}
