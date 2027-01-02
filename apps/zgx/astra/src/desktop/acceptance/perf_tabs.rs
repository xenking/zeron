//! Offscreen native tab-switch matrix. No daemon, sockets, screen or user profile.
//! Set ZGX_OFFSCREEN=1 ZGX_NO_ACTIVATE=1 ZGX_CLIPBOARD=memory and point
//! ASTRA_TABS_LAB at an empty temporary directory for the per-case JSON.
//! justrust test -p astra --bin astra -- --ignored --exact desktop::acceptance::perf_tabs::tab_matrix --nocapture
//! Override ASTRA_TABS_CASES with comma-separated tabs:turns:cycles triples.
//! Submit starts at dispatch, after focus. Readback excludes the system display.
//! Set ASTRA_TABS_REOPEN=1 to close every background pane after each round,
//! keep the first chat and its catalog, collect idle memory and refill the tabs.
//! ASTRA_TABS_CTRL=1 runs the command bound to Ctrl+Tab instead of
//! using ArrowRight / Home on the tab strip. Both paths must visit every tab.
use super::*;
use crate::harness::{Row, Session};
use std::{env, ffi::c_void, fs};
use zgx_gpu::{GpuRenderer, Readback};
const WIDTH: u32 = 1320;
const HEIGHT: u32 = 846;
const TEST: &str = "desktop::acceptance::perf_tabs::tab_matrix";

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}
struct Pool(*mut c_void);
impl Pool {
    fn new() -> Self {
        // SAFETY: Each push is matched by a pop on this same test thread.
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: Nested pools are stack-scoped on the rendering thread.
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}
pub(super) fn memory(stage: &str, w: Option<&Window>, gpu: Option<&GpuRenderer>) -> Value {
    // SAFETY: An all-zero rusage_info_v2 is valid. The kernel fills this buffer
    // for our own process using the matching version.
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: The buffer belongs to this frame and matches RUSAGE_INFO_V2.
    let result = unsafe {
        libc::proc_pid_rusage(
            std::process::id() as i32,
            libc::RUSAGE_INFO_V2,
            (&raw mut info).cast(),
        )
    };
    assert_eq!(result, 0);
    let mut report = zgx::memory::Report::default();
    if let Some(gpu) = gpu {
        gpu.memory(&mut report);
    }
    let device = report
        .lines
        .iter()
        .find(|l| l.area == "gpu" && l.name == "device allocated")
        .and_then(|l| l.bytes);
    json!({"stage":stage,"rss":info.ri_resident_size,"footprint":info.ri_phys_footprint,"device":device,
        "lua":w.map(|w|w.app.host.script_memory()), "nodes":w.map(|w|w.app.ui.scene.borrow().len())})
}

fn id(i: usize) -> String {
    format!("session_{i:03}")
}
fn text(i: usize) -> String {
    format!("Draft {i:03} — keep this note")
}
fn row(id: String, role: &str, body: String) -> Row {
    let mut row = Row::default();
    row.id = id;
    row.role = role.into();
    row.text = body;
    row
}
fn seed(d: &mut Desktop, n: usize, turns: usize, root: &std::path::Path) {
    let mut h = d.hosts[0].clone();
    h.profile = Profile::Local {
        socket: root.join("never-created.sock"),
    };
    d.tabs[0].host = h.clone();
    d.tabs[0].target = Some(id(0));
    for i in 1..n {
        d.select(h.clone(), Some(id(i)), false, false).unwrap();
    }
    let catalog: Vec<_> = (0..n)
        .map(|i| {
            Session::from(
                serde_json::from_value::<jcode_sdk::SessionInfo>(json!({
                  "session_id":id(i), "title":format!("Refine project navigation {i:03}"),
                  "status":"idle","working_dir":"/fixture/editor", "saved":true,
                  "updated_at_ms":1_800_000_000_000 - i as i64 * 1000
                }))
                .unwrap(),
            )
        })
        .collect();
    for (i, t) in d.tabs.iter_mut().enumerate() {
        t.draft.text = text(i);
        let v = &mut t.harness.view;
        v.online = true;
        v.host_id = Some("bench".into());
        v.session_id = t.target.clone();
        v.model = Some("Bench Model".into());
        v.budget = Some(200_000);
        v.prompt_tokens = Some((turns * 250) as u64);
        v.working_dir = Some("/fixture/editor".into());
        v.catalog = catalog.clone().into();
        v.status = "Idle".into();
        v.clean = false;
        v.rows.clear();
        for k in 0..turns {
            let key = format!("tab{i}-turn{k}");
            v.rows.push(row(format!("{key}-q"),"user",format!("Review tab {i} checkpoint {k} and check the UTF-8 draft after a switch. Preserve the existing folders.")));
            let mut tool=row(format!("{key}-t"),"tool",(0..8).map(|m|format!("test pane_{i}_{k}_{m} ... ok (fixture: project navigation and history isolation)\n")).collect());
            tool.detail = json!({"name":"test","id":key,"tool":{"id":key,"name":"test","input":{"command":"justrust test editor"}},"complete":true});
            v.rows.push(tool);
            let summary = "Each editor keeps the cursor, its own draft and the active file. The background view accepted its reply without stealing focus.\n";
            v.rows.push(row(format!("{key}-a"),"assistant",format!("**Result {i}/{k}**\n\n{} \n\n- Проверка UTF-8 🐈\n- Original tab retained.\n\n```rust\nassert_eq!(tab, {i});\n```",summary.repeat(3))));
        }
    }
    d.focus(0);
    let state = d.state();
    assert_eq!(state["tabs"].as_array().unwrap().len(), n);
    assert_eq!(state["j"]["rows"].as_array().unwrap().len(), turns * 3);
}

// Window::stored normally publishes only in settle(). Match Desktop::install
// so the editor's first frame already shows the new session and its draft.
pub(super) fn bind(w: &Window) {
    let shared = w.app.host.shared("astra", Lua::Nil);
    let voice = w.app.host.shared("astra.voice", Lua::Nil);
    let service = Rc::downgrade(&w.desk);
    w.app.host.replace_action("astra", move |payload| {
        let service = service.upgrade().unwrap();
        let mut d = service.borrow_mut();
        let old = d.tab().token();
        d.invoke(&payload).unwrap();
        if d.tab().token() != old {
            let value = Lua::from_json(&d.state().to_string()).unwrap();
            drop(d);
            voice.set(Lua::from_json("{}").unwrap());
            shared.set(value);
        }
    });
}

fn us(t: Instant) -> u64 {
    t.elapsed().as_micros() as u64
}

fn run(n: usize, turns: usize, cycles: usize, path: &std::path::Path) {
    let _outer = Pool::new();
    let ctrl = env::var("ASTRA_TABS_CTRL").as_deref() == Ok("1");
    let reopen = env::var("ASTRA_TABS_REOPEN").as_deref() == Ok("1");
    let mut snapshots = vec![memory("baseline", None, None)];
    let mut d = Desktop::new(Store::open(path.join("profile")).unwrap()).unwrap();
    seed(&mut d, n, turns, path);
    let bytes: usize = d
        .tabs
        .iter()
        .flat_map(|t| t.harness.view.rows.iter())
        .map(|r| r.text.len())
        .sum();
    snapshots.push(memory("seeded", None, None));
    let mount = Instant::now();
    let mut w = Window::stored(d, false, Some(path.join("ui-store")));
    bind(&w);
    let mount_us = us(mount);
    let mut gpu = GpuRenderer::new(WIDTH, HEIGHT).unwrap();
    gpu.install_text(&mut w.app.ui.scene.borrow_mut());
    w.app.ui.refresh_text_geometry();
    let mut pixels = Vec::new();
    let mut staging = Readback::default();
    let damage = [zgx::scene::Rect::new(0., 0., WIDTH as f32, HEIGHT as f32)];
    let mut draw = |w: &mut Window, gpu: &mut GpuRenderer, start: Instant| {
        w.app.frame();
        w.app.ui.scene.borrow_mut().flush();
        gpu.render(&w.app.ui.scene.borrow(), &damage).unwrap();
        let submit = us(start);
        gpu.readback_into(&mut pixels, &mut staging).unwrap();
        let readback = us(start);
        assert_eq!(pixels.len(), (WIDTH * HEIGHT * 4) as usize);
        // Inspect the actual scene submitted to Metal, after timing and before any extra frame.
        if turns > 0 {
            use zgx::scene::NodeKind;
            let scene = w.app.ui.scene.borrow();
            let active = w.desk.borrow().active;
            let expected = format!("Result {active}/");
            let ask = format!("Review tab {active} checkpoint ");
            let mut stack = vec![scene.root()];
            let mut responses = Vec::new();
            while let Some(node) = stack.pop() {
                stack.extend(scene.children(node).iter().rev());
                let content: &str = match scene.kind(node) {
                    NodeKind::Text { text, .. } => text,
                    NodeKind::RichText { text, .. } => text.text(),
                    _ => continue,
                };
                let b = scene.bounds(node);
                if !zgx_script::driver::shows(&scene, node)
                    || b.y + b.height <= 0.
                    || b.y >= HEIGHT as f32
                {
                    continue;
                }
                if content.contains("Review tab ") {
                    assert!(content.contains(&ask), "stale prompt in {active} {content}");
                }
                if content.contains("Result ") && content.contains('/') {
                    responses.push(content);
                }
            }
            assert!(
                !responses.is_empty() && responses.iter().all(|v| v.contains(&expected)),
                "unexpected response in {active}: {responses:?}"
            );
        }
        assert_eq!(w.app.text("#draft"), text(w.desk.borrow().active));
        assert_eq!(w.app.error(), None);
        (submit, readback)
    };
    w.settle(|_| true);
    let (_, first_frame_us) = draw(&mut w, &mut gpu, mount);
    snapshots.push(memory("mounted", Some(&w), Some(&gpu)));
    // A headless TestApp has no system menu to dispatch native equivalents.
    let next = "shell.next_session";
    if ctrl {
        let commands = w.app.host.commands().get();
        let c = commands.iter().find(|c| c.id == next).unwrap();
        assert_eq!(c.key.as_deref(), Some("ctrl+tab"));
    }
    let mut samples = Vec::new();
    let mut unique = Vec::new();
    for cycle in 0..cycles {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..n {
            let _pool = Pool::new();
            let before = w.desk.borrow().active;
            if !ctrl {
                let id = w.desk.borrow().tab().id;
                let target = w.app.target(&format!("#jcode-tab-{id}")).unwrap();
                w.app.ui.input.focus(&w.app.ui.scene, Some(target));
                assert_eq!(w.app.ui.input.focused(), Some(target));
            }
            let start = Instant::now();
            if ctrl {
                assert!(w.app.host.run_command(next));
            } else {
                w.app.keys(if before + 1 == n {
                    "Home"
                } else {
                    "ArrowRight"
                });
            }
            let (submit, readback) = draw(&mut w, &mut gpu, start);
            let active = w.desk.borrow().active;
            assert_eq!(active, (before + 1) % n, "switch {}", samples.len() + 1);
            assert!(seen.insert(active));
            w.settle(|_| true);
            w.app.frames(10);
            assert_eq!(w.desk.borrow().active, active);
            assert!(w.desk.borrow().notice.is_empty());
            samples.push([cycle as u64, active as u64, submit, readback]);
        }
        unique.push(seen.len());
        snapshots.push(memory(&format!("cycle-{cycle}"), Some(&w), Some(&gpu)));
        if reopen {
            {
                let mut d = w.desk.borrow_mut();
                assert_eq!(d.active, 0);
                let ids: Vec<_> = d.tabs.iter().skip(1).map(|t| t.pane.clone()).collect();
                let token = d.tab().token();
                d.act(json!({"op":"close_panes","token":token,"arg":{"ids":ids}}))
                    .unwrap();
                assert_eq!(d.tabs.len(), 1);
                assert_eq!(d.tab().harness.view.catalog.len(), n);
            }
            w.settle(|_| true);
            draw(&mut w, &mut gpu, Instant::now());
            snapshots.push(memory(&format!("closed-{cycle}"), Some(&w), Some(&gpu)));
        }
        w.app.host.collect_garbage();
        zgx_desktop::release_thread_heap();
        snapshots.push(memory(&format!("idle-{cycle}"), Some(&w), Some(&gpu)));
        if reopen && cycle + 1 < cycles {
            seed(&mut w.desk.borrow_mut(), n, turns, path);
            w.settle(|_| true);
            draw(&mut w, &mut gpu, Instant::now());
        }
    }
    let mut sorted = samples.iter().map(|r| r[2]).collect::<Vec<_>>();
    sorted.sort_unstable();
    let p = [50, 95, 99].map(|q| sorted[(q * sorted.len()).div_ceil(100) - 1]);
    eprintln!("{n} tabs × {turns} turns. Submit p50/p95/p99 in µs {p:?}. Unique tabs {unique:?}");
    let report = json!({"ctrl_tab_command":ctrl,"close_between_rounds":reopen,"tabs":n,"turns_per_tab":turns,
       "total_body_bytes":bytes,"cycles":cycles,"snapshots":snapshots,"unique_per_cycle":unique,
       "mount_us":mount_us,"first_frame_us":first_frame_us,"submit_p50_p95_p99_us":p,
       "columns":["cycle","active","submit_us","readback_us"],"samples":samples});
    fs::write(
        path.join("metrics.json"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();
}

#[test]
#[ignore = "isolated benchmark only"]
fn tab_matrix() {
    let out = PathBuf::from(env::var_os("ASTRA_TABS_LAB").unwrap())
        .canonicalize()
        .unwrap();
    assert!(
        fs::read_dir(&out).unwrap().next().is_none(),
        "Use a new empty output directory"
    );
    for (k, v) in [
        ("ZGX_OFFSCREEN", "1"),
        ("ZGX_NO_ACTIVATE", "1"),
        ("ZGX_CLIPBOARD", "memory"),
    ] {
        assert_eq!(env::var(k).unwrap(), v);
    }
    if let Ok(spec) = env::var("ASTRA_TABS_CHILD") {
        let args: Vec<usize> = spec.split(':').map(|s| s.parse().unwrap()).collect();
        assert!(matches!(args.as_slice(), [2..=100, 0..=512, 1..=3]));
        assert!(args[0] * args[1] <= 30_000);
        assert_eq!(PathBuf::from(env::var_os("HOME").unwrap()), out);
        run(args[0], args[1], args[2], &out);
        return;
    }
    let cases = env::var("ASTRA_TABS_CASES")
        .unwrap_or_else(|_| "5:0:3,5:48:3,50:0:3,50:48:3,100:0:3,100:48:3".into());
    for spec in cases.split(',') {
        assert!(spec.bytes().all(|c| c.is_ascii_digit() || c == b':'));
        let dst = out.join(spec.replace(':', "-") + ".json");
        assert!(!dst.exists());
        let temp = tempfile::tempdir_in(&out).unwrap();
        let scratch = temp.path();
        let status = Process::new(env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                TEST,
                "--nocapture",
                "--test-threads=1",
            ])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", scratch)
            .env("CFFIXED_USER_HOME", scratch)
            .env("TMPDIR", scratch)
            .env("JCODE_HOME", scratch.join("jcode"))
            .env("ZGX_OFFSCREEN", "1")
            .env("ZGX_NO_ACTIVATE", "1")
            .env("ZGX_CLIPBOARD", "memory")
            .env(
                "ASTRA_TABS_REOPEN",
                env::var("ASTRA_TABS_REOPEN").unwrap_or_default(),
            )
            .env(
                "ASTRA_TABS_CTRL",
                env::var("ASTRA_TABS_CTRL").unwrap_or_default(),
            )
            .env("ASTRA_TABS_CHILD", spec)
            .env("ASTRA_TABS_LAB", scratch)
            .stdin(Stdio::null())
            .current_dir(scratch)
            .status()
            .unwrap();
        assert!(status.success(), "failed {spec}");
        fs::rename(scratch.join("metrics.json"), dst).unwrap();
    }
}
