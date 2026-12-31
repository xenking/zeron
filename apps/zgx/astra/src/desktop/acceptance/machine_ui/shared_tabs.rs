//! Two processes with disjoint profiles. Only the owner can dial the Unix bridge.
use super::*;

const DRAFT: &str = "Owner draft from laptop";
const LOCAL: &str = "Draft written over Iroh";
const UPDATED: &str = "Owner changed B";
const VIEWER: &str = "Edited B on the second machine";
const OFFLINE: &str = "Offline changes on laptop";
const CONCURRENT: &str = "Concurrent owner changes";
fn checkpoint(ui: &mut Window, count: usize) {
    ui.settle(|d| {
        let t = d.tab();
        t.edited.is_none() && t.sharing.settled() && d.shared.synced(t, count)
    });
}

// Neither process has read permission to the other's staging directory.
fn preview() -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut png = png::Encoder::new(&mut bytes, 48, 32);
    png.set_color(png::ColorType::Rgba);
    let pixels = (0..32)
        .flat_map(|y| {
            (0..48).flat_map(move |x| {
                if (x + 2 * y) % 20 < 5 {
                    [222, 212, 255, 255]
                } else {
                    [90, 69, 156, 255]
                }
            })
        })
        .collect::<Vec<u8>>();
    png.write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
    bytes
}
fn check_files(ui: &Window, edited: bool) -> String {
    use crate::desktop::media::marker;
    let d = ui.desk.borrow();
    let t = d.tab();
    assert!(t.target.is_none() && t.draft.inline);
    let files = &t.draft.files;
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|p| p.starts_with(d.store.directory())));
    assert_eq!(fs::read(&files[0]).unwrap(), preview());
    assert_eq!(files[1].file_name().unwrap(), "details.md");
    assert_eq!(fs::read(&files[1]).unwrap(), b"Two lines\nof detail.");
    let body = format!(
        "Before {}{} after{}",
        marker(&files[0]),
        marker(&files[1]),
        if edited { "!" } else { "" }
    );
    assert_eq!(t.draft.text, body);
    body
}

// A new compose tab scrolls the tab strip to its end. Bring the original
// chat back into view before sending a real pointer event to its tab.
fn return_to_chat(ui: &mut Window, active: u64) {
    use zgx_script::driver::middle;
    let tab = format!("#jcode-tab-{active}");
    let view = ui.app.bounds("#session-tabs-scroll");
    let (x, y) = middle(view);
    let (target, _) = middle(ui.app.bounds(&tab));
    if !(view.x..view.x + view.width).contains(&target) {
        ui.app.ui.dispatch(zgx::input::InputEvent::Scroll {
            x,
            y,
            delta_x: target - x,
            delta_y: 0.,
        });
        ui.app.frames(30);
    }
    ui.app.click(&tab);
    ui.settle(|d| d.tab().id == active);
}

fn share_media(ui: &mut Window, base: &Path, b: &str, count: usize, viewer: bool) {
    if !base.join("media").exists() {
        return;
    }
    let active = ui.desk.borrow().tab().id;
    assert_eq!(ui.desk.borrow().tab().target.as_deref(), Some(b));
    if viewer {
        let home = ui.desk.borrow().store.directory();
        let img = home.join("preview.png");
        let file = home.join("details.md");
        fs::write(&img, preview()).unwrap();
        fs::write(&file, b"Two lines\nof detail.").unwrap();
        act(ui, "new", json!({"project":base.join("workspace")}));
        ui.settle(|d| d.tab().id != active && d.tab().harness.view.online);
        checkpoint(ui, count + 1);
        wait(&base.join("empty-seen"), || ui.settle(|_| true));
        ui.app.frames(16);
        let text = "Before  after";
        ui.app.fill("#draft", text);
        act(
            ui,
            "attach",
            json!({"paths":[img,file],"selection":{"text":text,"start":7,"end":7}}),
        );
        ui.settle(|d| d.tab().edited.is_none());
        checkpoint(ui, count + 1);
        let text = check_files(ui, false);
        assert_eq!(
            ui.desk.borrow().tab().draft.caret,
            Some(text.len() - " after".len()),
            "sender caret"
        );
        ui.capture("iroh-viewer-media");
        ui.settle(|d| d.tab().draft.text.ends_with("after!"));
        check_files(ui, true);
        ui.app.frames(24);
        let pane = ui.desk.borrow().tab().pane.clone();
        return_to_chat(ui, active);
        act(ui, "close_panes", json!({"ids":[pane]}));
        checkpoint(ui, count);
        wait(&base.join("media-returned"), || ui.settle(|_| true));
        ui.settle(|d| {
            d.machine_info()["shared_tabs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["compose"] == true)
        });
        assert_eq!(ui.desk.borrow().tab().id, active);
        fs::write(base.join("reshared"), "").unwrap();
        wait(&base.join("media-closed"), || ui.settle(|_| true));
    } else {
        ui.settle(|d| {
            d.machine_info()["shared_tabs"]
                .as_array()
                .is_some_and(|rows| {
                    rows.iter()
                        .any(|row| row["compose"] == true && row["title"] == "New chat")
                })
        });
        assert_eq!(ui.desk.borrow().tab().id, active);
        fs::write(base.join("empty-seen"), "").unwrap();
        ui.settle(|d| {
            d.machine_info()["shared_tabs"]
                .as_array()
                .is_some_and(|rows| {
                    rows.iter()
                        .any(|row| row["compose"] == true && row["title"] == "Before  after")
                })
        });
        assert_eq!(ui.desk.borrow().tab().id, active);
        let rows = ui.desk.borrow().machine_info()["shared_tabs"].clone();
        let row = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["compose"] == true)
            .unwrap();
        ui.app.frames(22);
        ui.app
            .click(&format!("#remote-tab-{}", row["id"].as_str().unwrap()));
        ui.settle(|d| d.tab().target.is_none() && d.tab().draft.files.len() == 2);
        ui.app.frames(24);
        let text = check_files(ui, false);
        assert_eq!(
            ui.desk.borrow().tab().draft.caret,
            Some(text.len() - " after".len())
        );
        assert_eq!(
            Path::new(&ui.desk.borrow().tab().draft.cwd),
            base.join("workspace")
        );
        ui.settle(|d| d.tab().harness.view.online);
        ui.app.frames(24);
        let field = ui.app.find("#draft").unwrap();
        let editor = ui.app.ui.editor(field).unwrap();
        let bytes = editor.editor.borrow().text().len() - " after".len();
        assert_eq!(
            editor.selection(),
            (bytes, bytes),
            "caret after both attachments"
        );
        ui.capture("iroh-owner-media");
        ui.app.click("#draft");
        ui.app.keys("cmd+ArrowRight");
        ui.app.ui.dispatch(zgx::input::InputEvent::Text("!".into()));
        ui.settle(|d| d.tab().draft.text == format!("{text}!"));
        assert_eq!(
            Path::new(&ui.desk.borrow().tab().draft.cwd),
            base.join("workspace")
        );
        checkpoint(ui, count + 1);
        ui.settle(|d| d.state()["draft"]["can_reshare"] == true);
        check_files(ui, true);
        ui.app.frames(20);
        ui.app.click("#shared-reopen");
        checkpoint(ui, count + 1);
        assert!(ui.desk.borrow().state()["draft"]["shared_note"].is_null());
        check_files(ui, true);
        fs::write(base.join("media-returned"), "").unwrap();
        wait(&base.join("reshared"), || ui.settle(|_| true));
        let pane = ui.desk.borrow().tab().pane.clone();
        return_to_chat(ui, active);
        act(ui, "close_panes", json!({"ids":[pane]}));
        checkpoint(ui, count);
        fs::write(base.join("media-closed"), "").unwrap();
    }
    ui.app.frames(24);
    assert_eq!(ui.app.text("#draft"), VIEWER);
}

fn stream_text() -> String {
    (0..40)
        .map(|i| format!("S{i:04}ж"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn park_b(ui: &mut Window, first: u64, b: &str, count: usize) {
    ui.app.click(&format!("#jcode-tab-{first}"));
    ui.settle(|d| {
        d.tab().id == first && d.tab().draft.text == LOCAL && d.monitored_tabs() == count
    });
    checkpoint(ui, count);
    {
        let mut d = ui.desk.borrow_mut();
        let changed = d.poll_parked(Instant::now() + Duration::from_secs(35));
        d.dirty |= changed;
    }
    ui.settle(|d| {
        let background = d
            .tabs
            .iter()
            .find(|t| t.target.as_deref() == Some(b))
            .unwrap();
        assert_eq!(d.tab().id, first);
        assert!(d.tab().harness.view.online);
        !background.harness.view.online && d.monitored_tabs() == count
    });
    ui.app.frames(24);
    assert_eq!(ui.app.text("#draft"), LOCAL);
}

fn stream_reply(
    ui: &mut Window,
    base: &Path,
    id: &str,
    count: usize,
    viewer: bool,
    before_close: bool,
) {
    let wake = base.join("wake").exists();
    if !base.join("stream").exists() || wake != before_close {
        return;
    }
    let prompt = "stream test";
    let foreground = (wake && viewer).then(|| ui.desk.borrow().tab().id);
    if wake && viewer {
        let tab = ui
            .desk
            .borrow()
            .tabs
            .iter()
            .find(|t| t.target.as_deref() == Some(id))
            .unwrap()
            .id;
        ui.app.click(&format!("#jcode-tab-{tab}"));
        ui.settle(|d| d.tab().id == tab && d.tab().harness.view.session_id.as_deref() == Some(id));
        assert_eq!(ui.desk.borrow().tab().draft.text, DRAFT);
        fs::write(base.join("warm"), "").unwrap();
    } else if wake {
        assert_eq!(ui.desk.borrow().tab().draft.text, DRAFT);
        wait(&base.join("warm"), || ui.settle(|_| true));
        ui.app.fill("#draft", prompt);
    } else if viewer {
        fs::write(base.join("streaming"), "").unwrap();
        ui.app.fill("#draft", prompt);
    }
    ui.settle(|d| d.tab().draft.text == prompt);
    checkpoint(ui, count);
    assert!(ui.desk.borrow().tab().draft.files.is_empty());
    assert_eq!(ui.app.text("#draft"), prompt);
    if let Some(first) = foreground {
        park_b(ui, first, id, count);
        if base.join("reconnect").exists() {
            // Drop both the hot anchor and the parked worker. Connecting A
            // again must not attach B until the owner's new turn starts.
            act(ui, "disconnect", json!({}));
            ui.settle(|d| d.monitored_tabs() == 0 && d.tabs.iter().all(|t| !t.harness.view.online));
            act(ui, "connect", json!({}));
            ui.settle(|d| {
                d.tab().id == first
                    && d.tab().harness.view.online
                    && d.tabs.iter().filter(|t| t.harness.view.online).count() == 1
                    && d.monitored_tabs() == count
            });
            checkpoint(ui, count);
        }
        fs::write(base.join("waking"), "").unwrap();
    } else if wake {
        wait(&base.join("waking"), || ui.settle(|_| true));
        ui.app.click("#send");
    } else if viewer {
        wait(&base.join("stream-ready"), || ui.settle(|_| true));
        ui.app.click("#send");
    } else {
        fs::write(base.join("stream-ready"), "").unwrap();
    }

    let answer = stream_text();
    let seen = std::cell::Cell::new(0);
    for partial in [true, false] {
        ui.settle(|d| {
            let tab = if let Some(first) = foreground {
                assert_eq!(d.tab().id, first);
                assert_eq!(d.tab().draft.text, LOCAL);
                assert!(d.tab().harness.view.online && d.tab().sending.is_none());
                let b = d
                    .tabs
                    .iter()
                    .find(|t| t.target.as_deref() == Some(id))
                    .unwrap();
                if !b.harness.view.online || b.harness.view.session_id.is_none() {
                    return false;
                }
                b
            } else {
                d.tab()
            };
            let view = &tab.harness.view;
            assert_eq!(view.session_id.as_deref(), Some(id));
            assert!(view.online && view.error.is_none());
            let mut rows = view
                .rows
                .iter()
                .filter(|r| matches!(r.role.as_str(), "user" | "assistant"));
            let Some(user) = rows.next() else {
                return false;
            };
            assert_eq!((user.role.as_str(), user.text.as_str()), ("user", prompt));
            let Some(reply) = rows.next() else {
                return false;
            };
            assert!(rows.next().is_none() && reply.role == "assistant");
            let text = reply.text.as_str();
            assert!(answer.starts_with(text) && text.len() >= seen.get());
            seen.set(text.len());
            if partial {
                assert_ne!(text, answer, "missed the live stream");
                view.running && text.contains("S0006ж")
            } else {
                !view.running && text == answer && tab.draft.text.is_empty()
            }
        });
        if foreground.is_some() {
            assert_eq!(ui.app.text("#draft"), LOCAL);
            if partial {
                ui.capture("iroh-viewer-wake");
            }
            continue;
        }
        ui.wait_text(if partial { "S0000ж" } else { "S0039ж" });
        if partial {
            // Capture during the reply after the initial text fade-in.
            ui.wait_text("S0006ж");
            ui.app.frames(15);
            ui.capture(if viewer {
                "iroh-viewer-stream"
            } else {
                "iroh-owner-stream"
            });
        }
    }
    checkpoint(ui, count);
    ui.app.frames(24);
    if let Some(first) = foreground {
        assert_eq!(ui.desk.borrow().tab().id, first);
        assert_eq!(ui.app.text("#draft"), LOCAL);
        fs::write(base.join("wake-delivered"), "").unwrap();
        return;
    }
    if wake {
        wait(&base.join("wake-delivered"), || ui.settle(|_| true));
    }
    let editor = ui.app.text("#draft");
    assert!(
        editor.is_empty() || editor.starts_with("Ask anything"),
        "editor {editor:?}, viewer {viewer}"
    );
}

#[test]
#[ignore = "run via astra/fixtures/iroh_tabs.py with a private Jcode executable"]
fn isolated_iroh_tabs() {
    let base = PathBuf::from(env::var_os("ASTRA_TABS_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert_eq!(base.parent(), Some(Path::new("/private/tmp")));
    assert!(
        base.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("zj-tabs-")
    );
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    if let Ok(side) = env::var("ASTRA_TABS_SIDE") {
        let count: usize = fs::read_to_string(base.join("count"))
            .unwrap()
            .parse()
            .unwrap();
        assert!((2..=99).contains(&count));
        let home = base.join(&side);
        assert_eq!(jcode_sdk::user_jcode_home(), home.join("jcode"));
        assert_eq!(PathBuf::from(env::var_os("HOME").unwrap()), home);
        match side.as_str() {
            "owner" => owner(&base, &home, count),
            "viewer" => viewer(&base, &home, count, None),
            _ => unreachable!(),
        }
        fs::write(home.join("passed"), "").unwrap();
        return;
    }

    let mut local = client(&base, "owner", "viewer");
    let mut remote = client(&base, "viewer", "owner");
    assert!(remote.0.wait().unwrap().success());
    assert!(local.0.wait().unwrap().success());
}

fn client(base: &Path, side: &str, other: &str) -> Peer {
    let home = base.join(side);
    let mut cmd = Process::new("/usr/bin/sandbox-exec");
    // The viewer gets no local API, relay, discovery service, or access to the owner's files.
    let mut policy = format!(
        r#"(version 1)(allow default)(deny network-outbound)
        (allow network-outbound (remote udp "localhost:*"))
        (deny file-read* file-write* (subpath "{0}/{other}") (subpath "{0}/jcode"))
        (deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.securityd.xpc"))"#,
        base.display()
    );
    let api = if side == "owner" {
        policy += &format!(
            r##"(allow network-outbound (remote unix-socket (regex #"^{}/")))"##,
            base.display()
        );
        base.join("runtime/verified.sock")
    } else {
        home.join("no-local-bridge.sock")
    };
    cmd.args(["-p", &policy])
        .arg(env::current_exe().unwrap())
        .args([
            "--ignored",
            "--nocapture",
            "--exact",
            thread::current().name().unwrap(),
        ])
        .env_clear()
        .current_dir(&home)
        .env("HOME", &home)
        .env("CFFIXED_USER_HOME", &home)
        .env("TMPDIR", home.join("tmp"))
        .env("XDG_CONFIG_HOME", &home)
        .env("OPENRIG_HOME", home.join("rig"))
        .env("JCODE_HOME", home.join("jcode"))
        .env("JCODE_TEST_SESSION", "1")
        .env("JCODE_API_SOCKET", api)
        .env("ASTRA_PROFILE", home.join("profile"))
        .env("ASTRA_TABS_HOME", base)
        .env("ASTRA_TABS_SIDE", side)
        .env("ZGX_OFFSCREEN", "1")
        .env("ZGX_NO_ACTIVATE", "1")
        .env("ZGX_CLIPBOARD", "memory");
    if let Some(dir) = env::var_os("ASTRA_TEST_RENDER") {
        cmd.env("ASTRA_TEST_RENDER", dir);
    }
    if side == "owner" {
        cmd.env("ASTRA_TABS_PID", env::var("ASTRA_TABS_PID").unwrap());
    }
    Peer(cmd.spawn().unwrap())
}

fn connect(home: &Path, transport: &str, count: usize) -> Window {
    let mut ui = launch(home);
    assert_eq!(ui.desk.borrow().machine_info()["transport"], transport);
    ui.app
        .click(r##"#jcode-inspector >> role:button "Connect""##);
    ui.settle(|d| d.tab().harness.view.catalog.len() > count);
    ui
}

fn act(ui: &Window, op: &str, arg: Value) {
    let mut desk = ui.desk.borrow_mut();
    let token = desk.tab().token();
    desk.act(json!({"token":token, "op":op, "arg":arg}))
        .unwrap();
}

// Keep polling the publisher while the other process drives its window.
fn wait(path: &Path, mut poll: impl FnMut()) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(40),
            "Peer missed {:?}",
            path.file_name()
        );
        poll();
        thread::sleep(Duration::from_millis(25));
    }
}

fn lanes(ui: &Window, a: &str, b: &str) -> [String; 2] {
    let d = ui.desk.borrow();
    [a, b].map(|id| {
        d.tabs
            .iter()
            .find(|t| t.target.as_deref() == Some(id))
            .unwrap()
            .pane
            .clone()
    })
}

fn move_split(ui: &mut Window, left: &str, dx: f32) -> f32 {
    use zgx_script::driver::{drag_between, middle};
    let lane = format!("#split-lane-{left}");
    let start = ui.app.bounds(&lane).width;
    let (x, y) = middle(ui.app.bounds("#split-divider-row:/1"));
    drag_between(&mut ui.app.ui, (x, y), (x + dx, y));
    ui.app.frames(40);
    let width = ui.app.bounds(&lane).width;
    assert!((width - start - dx).abs() < 3., "{start} -> {width}");
    width
}

// Opening a split and dragging its divider can arrive in separate revisions.
// Both clients must reach the final width, even if a half-width frame was drawn.
fn expect_split_width(ui: &mut Window, left: &str, expected: f32) {
    let lane = format!("#split-lane-{left}");
    let start = Instant::now();
    loop {
        ui.settle(|_| true);
        let actual = ui.app.bounds(&lane).width;
        if (actual - expected).abs() < 3. {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(6),
            "expected shared split width {expected}, got {actual}"
        );
        thread::sleep(Duration::from_millis(30));
    }
}

fn split_owner(base: &Path, ui: &mut Window, a: &str, b: &str) {
    use zgx_script::driver::{middle, right_click_at};
    let panes = lanes(ui, a, b);
    let id = ui
        .desk
        .borrow()
        .tabs
        .iter()
        .find(|t| t.pane == panes[0])
        .unwrap()
        .id;
    let t = ui.app.bounds(&format!("#jcode-tab-{id}"));
    right_click_at(&mut ui.app.ui, middle(t));
    ui.app.frames(26);
    ui.app.click(r#"role:menuitem "Open to the left""#);
    ui.app.frames(50);
    ui.settle(|d| d.visible == panes);
    ui.app.frames(26);
    let width = move_split(ui, &panes[0], -68.);
    checkpoint(ui, 2);
    fs::write(base.join("left"), width.to_string()).unwrap();
    wait(&base.join("moved"), || ui.settle(|_| true));
    expect_split_width(ui, &panes[0], width + 98.);
    assert_eq!(ui.desk.borrow().tab().target.as_deref(), Some(b));
    ui.capture("iroh-owner-split");
}

fn split_viewer(base: &Path, ui: &mut Window, a: &str, b: &str) {
    wait(&base.join("left"), || ui.settle(|_| true));
    let width = fs::read_to_string(base.join("left"))
        .unwrap()
        .parse::<f32>()
        .unwrap();
    let panes = lanes(ui, a, b);
    ui.settle(|d| {
        d.visible == panes
            && d.tabs
                .iter()
                .any(|t| t.harness.view.session_id.as_deref() == Some(b))
    });
    ui.app.frames(26);
    expect_split_width(ui, &panes[0], width);
    assert_eq!(ui.desk.borrow().tab().target.as_deref(), Some(a));
    ui.capture("iroh-viewer-split");
    move_split(ui, &panes[0], 98.);
    checkpoint(ui, 2);
    fs::write(base.join("moved"), "").unwrap();
}

fn owner(base: &Path, home: &Path, count: usize) {
    let mut ui = connect(home, "This Mac", count);
    let id = |title: &str| {
        ui.desk
            .borrow()
            .tab()
            .harness
            .view
            .catalog
            .iter()
            .find(|s| s.title == title)
            .unwrap()
            .id
            .clone()
    };
    let a = id("Workspace A");
    let b = id("Workspace B");
    let pid: u32 = env::var("ASTRA_TABS_PID").unwrap().parse().unwrap();
    assert_eq!(
        ui.desk
            .borrow()
            .tab()
            .harness
            .search_client()
            .unwrap()
            .runtime_identity
            .as_ref()
            .unwrap()
            .pid,
        pid
    );
    ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
    ui.app.frames(32);
    for id in [&a, &b] {
        act(&ui, "open", json!({"id":id}));
        ui.settle(|d| d.tab().harness.view.session_id.as_ref() == Some(id));
    }
    ui.app.frames(24);
    ui.app.fill("#draft", DRAFT);
    ui.settle(|d| d.tab().draft.text == DRAFT);

    let restore = base.join("restore").exists();
    if restore {
        ui.settle(|d| d.tab().edited.is_none());
    }
    if count > 2 {
        // Recreate a large restored layout without attaching background sessions.
        let mut d = ui.desk.borrow_mut();
        let host = d.tab().host.clone();
        let mut cold: Vec<_> = d
            .tab()
            .harness
            .view
            .catalog
            .iter()
            .filter(|s| s.title.starts_with("Restored "))
            .map(|s| (s.title.clone(), s.id.clone()))
            .collect();
        assert_eq!(cold.len(), count - 2);
        cold.sort();
        for (_, id) in cold {
            d.push_tab(
                host.clone(),
                Some(id),
                false,
                false,
                uuid::Uuid::new_v4().to_string(),
            )
            .unwrap();
        }
        d.dirty = true;
    }
    if restore {
        ui.desk.borrow_mut().save_layout().unwrap();
        drop(ui);
        fs::write(base.join("saved"), "").unwrap();
        wait(&base.join("seeded"), || {});
        ui = launch(home);
        {
            let d = ui.desk.borrow();
            assert_eq!(d.tabs.len(), count + 1);
            assert!(d.tabs.iter().all(|t| !t.harness.view.online));
            assert_eq!(d.tab().target.as_ref(), Some(&b));
        }
        // A single Connect attaches only the active chat, even on the source Mac.
        ui.app
            .click(r##"#jcode-inspector >> role:button "Connect""##);
        ui.settle(|d| d.tab().harness.view.session_id.as_ref() == Some(&b));
        assert_eq!(
            ui.desk
                .borrow()
                .tabs
                .iter()
                .filter(|t| t.harness.view.online)
                .count(),
            1
        );
    }
    if restore {
        ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
        ui.app.frames(24);
    }
    checkpoint(&mut ui, count);
    let peer = loopback(base.join("peer.sock"));
    fs::write(base.join("ticket.tmp"), &peer.ticket).unwrap();
    fs::rename(base.join("ticket.tmp"), base.join("ticket")).unwrap();
    wait(&base.join("opened"), || ui.settle(|_| true));
    ui.settle(|d| {
        d.tabs
            .iter()
            .any(|t| t.target.as_ref() == Some(&a) && t.draft.text == LOCAL)
    });
    stream_reply(&mut ui, base, &b, count, false, true);
    if base.join("layout").exists() {
        split_owner(base, &mut ui, &a, &b);
    }
    if !base.join("wake").exists() {
        assert_eq!(ui.desk.borrow().tab().draft.text, DRAFT);
    }
    ui.app.fill("#draft", UPDATED);
    ui.settle(|d| d.tab().draft.text == UPDATED);
    checkpoint(&mut ui, count);
    let left = ui
        .desk
        .borrow()
        .tabs
        .iter()
        .find(|t| t.target.as_ref() == Some(&a))
        .unwrap()
        .pane
        .clone();
    act(&ui, "close_panes", json!({"ids":[left]}));
    checkpoint(&mut ui, count - 1);
    ui.settle(|d| d.tab().draft.text == VIEWER);
    ui.app.frames(16);
    assert_eq!(ui.app.text("#draft"), VIEWER);
    ui.capture("iroh-owner-received");
    fs::write(base.join("returned"), "").unwrap();
    share_media(&mut ui, base, &b, count - 1, false);
    stream_reply(&mut ui, base, &b, count - 1, false, false);
    wait(&base.join("offline"), || ui.settle(|_| true));
    // The viewer stays offline until we publish the conflicting draft.
    // Even the last subscription must release its stream on this peer.
    ui.settle(|_| peer.live_streams() == 0);
    ui.app.fill("#draft", CONCURRENT);
    ui.settle(|d| d.tab().draft.text == CONCURRENT);
    checkpoint(&mut ui, count - 1);
    fs::write(base.join("concurrent"), "").unwrap();
    wait(&base.join("updated"), || ui.settle(|_| true));
    let expected = if base.join("take-shared").exists() {
        CONCURRENT
    } else {
        OFFLINE
    };
    ui.settle(|d| d.tab().draft.text == expected);
    peer.revoke.send(false).unwrap();
    wait(&base.join("revoked"), || ui.settle(|_| true));
    peer.runtime.block_on(peer.endpoint.close());
    let (authorized, _) = peer.runtime.block_on(peer.server).unwrap();
    assert!(authorized >= 2);
    assert_eq!(ui.desk.borrow().tab().draft.text, expected);
}

#[test]
#[ignore = "requires a disposable Iroh guest and an isolated test identity"]
fn isolated_guest_tabs() {
    let base = PathBuf::from(env::var_os("ASTRA_REMOTE_GUEST").unwrap())
        .canonicalize()
        .unwrap();
    assert_eq!(base.parent(), Some(Path::new("/private/tmp")));
    assert!(
        base.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("z6-")
    );
    assert_eq!(env::var("JCODE_TEST_SESSION").unwrap(), "1");
    assert_eq!(jcode_sdk::user_jcode_home(), base.join("store"));
    assert_eq!(
        PathBuf::from(env::var_os("HOME").unwrap()),
        base.join("home")
    );
    let ip: std::net::Ipv4Addr = fs::read_to_string(base.join("allow-guest-tabs"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(ip.is_private() || ip.is_loopback());
    let home = base.join("viewer");
    fs::create_dir(&home).unwrap();
    viewer(&base, &home, 2, Some(ip));
}

fn viewer(base: &Path, home: &Path, count: usize, guest: Option<std::net::Ipv4Addr>) {
    wait(&base.join("ticket"), || {});
    let mut target = fs::read_to_string(base.join("ticket")).unwrap();
    if let Some(ip) = guest {
        use iroh::EndpointAddr;
        use iroh_tickets::endpoint::EndpointTicket;
        // Keep only the private address verified by the guest setup channel.
        let endpoint = EndpointAddr::from(target.parse::<EndpointTicket>().unwrap());
        let socket = endpoint
            .ip_addrs()
            .find(|addr| addr.ip() == std::net::IpAddr::V4(ip))
            .map(|addr| std::net::SocketAddr::new(addr.ip(), addr.port()))
            .expect("Guest ticket has no direct route");
        target =
            EndpointTicket::new(EndpointAddr::new(endpoint.id).with_ip_addr(socket)).to_string();
    }
    let remote = profile::Remote::Iroh {
        name: "Laptop".into(),
        target,
        relay_urls: vec!["https://127.0.0.1:9/".into()],
    };
    let store = Store::open(home.join("profile")).unwrap();
    store
        .save_machines(
            &Default::default(),
            &profile::Machines {
                default_host: Some(remote.host().key()),
                profiles: vec![remote],
            },
        )
        .unwrap();
    let mut ui = connect(home, "Iroh", count);
    // The source's oldest chats may not be in the viewer's first catalog page.
    ui.settle(|d| {
        d.machine_info()["shared_tabs"]
            .as_array()
            .is_some_and(|rows| rows.len() == count)
    });
    if guest.is_some() {
        let d = ui.desk.borrow();
        let v = &d.tab().harness.view;
        assert!(!v.local_owner);
        assert!(v.capabilities.iter().any(|c| c == "resolve_sessions_v1"));
        assert_eq!(v.catalog.len(), 3);
    }
    let list = ui.desk.borrow().machine_info();
    let rows = &list["shared_tabs"];
    assert_eq!(rows[0]["title"], "Workspace A");
    assert_eq!(rows[1]["title"], "Workspace B");
    let a = rows[0]["id"].as_str().unwrap().to_owned();
    let b = rows[1]["id"].as_str().unwrap().to_owned();
    assert!(ui.desk.borrow().tabs.iter().all(|t| t.target.is_none()));
    ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
    ui.app.frames(32);
    ui.capture("iroh-shared-tabs");
    ui.app.click("#remote-tabs");
    ui.app.frames(16);
    ui.app.click("#remote-tabs");
    ui.app.frames(16);

    fs::write(base.join("single"), "").unwrap();
    for _ in 0..2 {
        ui.app.click(&format!("#remote-tab-{a}"));
        ui.settle(|d| d.tab().harness.view.session_id.as_ref() == Some(&a));
        assert_eq!(
            ui.desk
                .borrow()
                .tabs
                .iter()
                .filter(|t| t.target.is_some())
                .count(),
            1
        );
    }
    fs::write(base.join("bulk"), "").unwrap();
    for attempt in 0..2 {
        if attempt == 0 {
            ui.app.click("#open-remote-tabs");
            ui.settle(|d| d.tabs.iter().filter(|t| t.target.is_some()).count() == count);
            ui.app.frames(32);
            ui.capture("iroh-open-tabs");
        } else {
            let v = ui.desk.borrow().machine_info()["shared_version"].clone();
            act(&ui, "shared_open_all", json!({"version":v}));
        }
        let desk = ui.desk.borrow();
        assert_eq!(desk.tab().target.as_ref(), Some(&a));
        assert_eq!(
            desk.tabs.iter().filter(|t| t.target.is_some()).count(),
            count
        );
        for t in &desk.tabs {
            assert_eq!(
                t.draft.text,
                if t.target.as_ref() == Some(&b) {
                    DRAFT
                } else {
                    ""
                }
            );
        }
    }
    let settled = Instant::now();
    ui.settle(|_| settled.elapsed() >= Duration::from_millis(350));
    if base.join("reconnect").exists() {
        fs::write(base.join("pause"), "").unwrap();
        act(&ui, "disconnect", json!({}));
        ui.settle(|d| d.tabs.iter().all(|t| !t.harness.view.online));
        fs::write(base.join("resume"), "").unwrap();
        act(&ui, "connect", json!({}));
        ui.settle(|d| {
            d.tab().harness.view.session_id.as_ref() == Some(&a)
                && d.machine_info()["shared_tabs"]
                    .as_array()
                    .is_some_and(|rows| rows.len() == count)
        });
    }
    let tab = {
        let desk = ui.desk.borrow();
        assert_eq!(
            desk.tabs
                .iter()
                .filter(|t| t.target.is_some() && t.harness.view.online)
                .count(),
            1
        );
        let tab = desk
            .tabs
            .iter()
            .find(|t| t.target.as_ref() == Some(&b))
            .unwrap();
        assert!(!tab.harness.view.online);
        tab.id
    };
    let first = ui.desk.borrow().tab().id;
    ui.app.fill("#draft", LOCAL);
    ui.settle(|d| d.tab().draft.text == LOCAL);
    checkpoint(&mut ui, count);
    fs::write(base.join("opened"), "").unwrap();
    if guest.is_none() {
        stream_reply(&mut ui, base, &b, count, true, true);
    }
    if base.join("layout").exists() {
        split_viewer(base, &mut ui, &a, &b);
    }
    ui.settle(|d| {
        let m = d.machine_info();
        let rows = &m["shared_tabs"];
        rows.as_array().is_some_and(|r| r.len() == count - 1) && rows[0]["id"] == b
    });
    assert_eq!(
        ui.desk.borrow().tab().harness.view.session_id.as_ref(),
        Some(&a)
    );
    if base.join("layout").exists() {
        ui.settle(|d| d.visible.is_empty());
        ui.app.frames(28);
    }
    fs::write(base.join("choose"), "").unwrap();
    ui.app.click(&format!("#jcode-tab-{tab}"));
    ui.settle(|d| d.tab().harness.view.session_id.as_ref() == Some(&b));
    ui.settle(|d| d.tab().draft.text == UPDATED);
    ui.app.frames(20);
    assert_eq!(ui.app.text("#draft"), UPDATED);
    if guest.is_none() && base.join("wake").exists() {
        ui.wait_text("S0039ж");
        ui.capture("iroh-viewer-awake");
    }
    ui.capture("iroh-viewer-received");
    // The host closed A. The viewer still owns its local tab, focus and draft.
    ui.app.click(&format!("#jcode-tab-{first}"));
    ui.settle(|d| d.tab().id == first && d.tab().harness.view.session_id.as_ref() == Some(&a));
    ui.app.frames(24);
    assert_eq!(ui.app.text("#draft"), LOCAL);
    assert!(ui.app.find(&format!("#remote-tab-{a}")).is_none());
    ui.capture("iroh-retained-a");
    if guest.is_some() {
        act(&ui, "disconnect", json!({}));
    } else {
        ui.app.click(&format!("#jcode-tab-{tab}"));
        ui.settle(|d| d.tab().id == tab);
        ui.app.fill("#draft", VIEWER);
        ui.settle(|d| d.tab().draft.text == VIEWER);
        checkpoint(&mut ui, count - 1);
        wait(&base.join("returned"), || ui.settle(|_| true));
        share_media(&mut ui, base, &b, count - 1, true);
        stream_reply(&mut ui, base, &b, count - 1, true, false);
        act(&ui, "disconnect", json!({}));
        ui.settle(|d| d.tabs.iter().all(|t| !t.harness.view.online));
        ui.app.fill("#draft", OFFLINE);
        ui.settle(|d| d.tab().draft.text == OFFLINE && d.tab().edited.is_none());
        ui.desk.borrow_mut().save_layout().unwrap();
        drop(ui);
        fs::write(base.join("offline"), "").unwrap();
        wait(&base.join("concurrent"), || {});
        ui = launch(home);
        {
            let d = ui.desk.borrow();
            assert_eq!(d.tab().draft.text, OFFLINE);
            assert_eq!(d.tab().target.as_ref(), Some(&b));
            assert!(d.tabs.iter().all(|t| !t.harness.view.online));
        }
        ui.app
            .click(r##"#jcode-inspector >> role:button "Connect""##);
        ui.settle(|d| {
            d.tab().harness.view.session_id.as_ref() == Some(&b) && d.tab().sharing.conflicted()
        });
        ui.app.click(r##"#jcode-inspector >> role:button "Close""##);
        ui.app.frames(24);
        assert_eq!(ui.app.text("#draft"), OFFLINE);
        assert_eq!(
            ui.desk.borrow().state()["draft"]["shared_conflict"]["preview"],
            CONCURRENT
        );
        if base.join("stream").exists() {
            let d = ui.desk.borrow();
            let mut messages = d
                .tab()
                .harness
                .view
                .rows
                .iter()
                .filter(|r| matches!(r.role.as_str(), "user" | "assistant"));
            assert_eq!(messages.next().unwrap().text, "stream test");
            assert_eq!(messages.next().unwrap().text, stream_text());
            assert!(messages.next().is_none());
        }
        ui.capture("iroh-conflict");
        let stale = json!({"token":ui.desk.borrow().tab().token(),"op":"shared_draft","arg":{"choice":"shared","version":"0"}});
        assert!(ui.desk.borrow_mut().act(stale).is_err());
        assert_eq!(ui.desk.borrow().tab().draft.text, OFFLINE);
        let (button, expected) = if base.join("take-shared").exists() {
            ("#shared-use", CONCURRENT)
        } else {
            ("#shared-keep", OFFLINE)
        };
        ui.app.click(button);
        checkpoint(&mut ui, count - 1);
        ui.app.frames(16);
        assert_eq!(ui.desk.borrow().tab().draft.text, expected);
        assert_eq!(ui.app.text("#draft"), expected);
        assert!(ui.app.find("#shared-keep").is_none());
        fs::write(base.join("updated"), "").unwrap();
    }
    ui.settle(|d| {
        d.tabs.iter().all(|t| !t.harness.view.online)
            && d.machine_info()["shared_tabs"]
                .as_array()
                .is_none_or(Vec::is_empty)
    });
    let done = if guest.is_some() {
        "disconnected"
    } else {
        "revoked"
    };
    fs::write(base.join(done), "").unwrap();
}
