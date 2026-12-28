//! Render upstream's own Luau shell in TestApp, without installing any engine,
//! account, network, or persistence services. Use an unmodified upstream UI tree.
use std::{env, fs::File, path::Path};
use zgx_script::{ScriptHost, Value, testing::TestApp};

const WIDTH: u32 = 1320;
const HEIGHT: u32 = 846;

fn mount(entry: &Path, storage: &Path) -> TestApp {
    let app = TestApp::new(|runtime| {
        let host = ScriptHost::new(runtime, entry).storage(storage);
        host.window_size(runtime.signal((WIDTH as f32, HEIGHT as f32)));
        host.shared("window", "main");
        host.shared("platform", "macos");
        if entry.ends_with("app.luau") {
            let sessions = serde_json::json!({
                "state":"offline","devices":[],"projects":[],"chats":[],"archived":[],
                "places":{"pinned":[],"sections":[]},"places_ready":false
            });
            host.shared("sessions", Value::from_json(&sessions.to_string()).unwrap());
            for name in [
                "chat.catalog",
                "chat.catalog_on",
                "chat.open",
                "chat.close",
                "settings.engine",
                "appearance",
                "fonts.list",
                "agents.list",
                "agents.load",
                "acp_registry.load",
                "account.orgs",
                "providers.list",
                "registry.list",
                "cloud.status",
            ] {
                host.action(name, |_| {});
                host.async_action(name, |_| async { Err("offline".into()) });
            }
        }
        host
    });
    app.ui
        .scene
        .borrow_mut()
        .resize(WIDTH as f32, HEIGHT as f32);
    app.frames(45);
    assert_eq!(app.error(), None);
    app
}

fn capture(app: &TestApp, file: &Path) {
    let mut gpu = zgx_gpu::GpuRenderer::new(WIDTH, HEIGHT).unwrap();
    // This scene was mounted before Metal could measure the window's text.
    gpu.install_text(&mut app.ui.scene.borrow_mut());
    app.ui.refresh_text_geometry();
    app.frames(60);
    assert_eq!(app.error(), None);
    app.ui.scene.borrow_mut().flush();
    gpu.render(
        &app.ui.scene.borrow(),
        &[zgx::scene::Rect::new(0., 0., WIDTH as f32, HEIGHT as f32)],
    )
    .unwrap();
    let pixels = gpu.readback().unwrap();
    let mut png = png::Encoder::new(File::create(file).unwrap(), WIDTH, HEIGHT);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
}

#[test]
#[ignore = "requires a separate unchanged upstream checkout and a GPU"]
fn original_shell() {
    let Some(dir) = env::var_os("ASTRA_TEST_RENDER") else {
        return;
    };
    let dir = Path::new(&dir);
    let Some(ui) = env::var_os("ASTRA_REFERENCE_UI") else {
        return;
    };
    let ui = Path::new(&ui);
    let tmp = tempfile::tempdir().unwrap();
    let shell = ui.join("shell_fixture.luau");
    {
        let app = mount(&shell, &tmp.path().join("offline"));
        assert!(app.host.run_command("fixture.dark"));
        assert!(app.host.run_command("fixture.engine_offline"));
        assert!(app.host.run_command("shell.new_chat"));
        capture(&app, &dir.join("00-original.png"));
    }
    {
        let mut app = mount(&shell, &tmp.path().join("chat"));
        assert!(app.host.run_command("fixture.dark"));
        let chats = serde_json::json!({"a1":{
            "messages":[
                {"id":"row:1","role":"user","text":"Check the workspace before we run the full suite."},
                {"id":"row:2","role":"assistant","text":"The local checkout is ready."},
                {"id":"row:3","role":"user","text":"Continue the test and wait for my decision."},
                {"id":"live","role":"assistant","text":"I checked the workspace and started the acceptance run. The existing session is still active. You can review the pending request in Inbox."}
            ],
            "session":{"id":"a1","state":"ready","running":true}
        }});
        app.host
            .shared("fixture.chats", Value::Nil)
            .set(Value::from_json(&chats.to_string()).unwrap());
        app.frames(15);
        app.click("#shell-sidebar >> role:button \"Fix the build\"");
        app.ui
            .dispatch(zgx::input::InputEvent::PointerMove { x: 0., y: 0. });
        capture(&app, &dir.join("00-original-chat.png"));
    }
    {
        let app = mount(&ui.join("app.luau"), &tmp.path().join("main"));
        capture(&app, &dir.join("00-original-main.png"));
    }
}
