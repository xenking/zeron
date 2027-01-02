//! A separate entry point. No engine lifecycle, plugin loader or script network.
use std::{path::PathBuf, sync::Arc};
use zgx_desktop::{
    AppMenu, AppMenuEntry, Application, FontData, Glass, GlassMaterial, MenuAccelerator, Titlebar,
    WindowContext, WindowOptions,
};
use zgx_script::ScriptHost;

mod math;
mod mermaid;
#[cfg(target_os = "macos")]
mod system_sound;

mod desktop;
mod diagnostics;
mod harness;
mod profile;
mod rig;
mod surfaces;
mod trace;
#[cfg(target_os = "macos")]
mod updater;
mod voice;
mod workspace;
const ID: &str = "io.github.xenking.zeron-jcode";
const NAME: &str = "Zeron Jcode";

fn entry() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or("Missing executable directory")?;
    let root = if dir.ends_with("Contents/MacOS") {
        dir.join("../Resources/ui")
    } else if cfg!(debug_assertions) {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui")
    } else {
        // An unpackaged target/release binary can use its adjacent checkout.
        dir.join("../../ui")
    };
    let path = root.join("app.luau");
    if !path.is_file() {
        return Err("Zeron Jcode interface missing. Restore the application bundle.".into());
    }
    Ok(path)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--version" => {
                println!("Zeron Jcode {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            psn if psn.starts_with("-psn_") => (),
            _ => return Err("Zeron Jcode accepts no CLI commands".into()),
        }
    }
    let path = entry()?;
    let mut app = Application::new().application_id(ID)?;
    for font in [
        &include_bytes!("../../fonts/Geist.ttf")[..],
        include_bytes!("../../fonts/Geist-Medium.ttf"),
        include_bytes!("../../fonts/Geist-SemiBold.ttf"),
        include_bytes!("../../fonts/Geist-Italic.ttf"),
        include_bytes!("../../fonts/Geist-Bold.ttf"),
        include_bytes!("../../fonts/GeistMono.ttf"),
        include_bytes!("../../fonts/GeistMono-Medium.ttf"),
    ] {
        app = app.font(FontData::new(Arc::<[u8]>::from(font))?);
    }
    app.window(WindowOptions {
        title: NAME.into(),
        width: 1240.,
        height: 820.,
        decorations: true,
        titlebar: Titlebar::Inset,
        glass: Some(Glass::new(GlassMaterial::UnderWindowBackground).plain()),
        caption_height: Some(38.),
        min_size: Some((760., 500.)),
        frame_autosave: Some(ID.into()),
        ..Default::default()
    })
    .run(move |cx| window(cx, path))
}

fn window(cx: &mut WindowContext, path: PathBuf) {
    let store = desktop::profile_store();
    let log = match &store {
        Ok((store, _)) => diagnostics::Diagnostics::new(store.directory()),
        Err(_) => diagnostics::Diagnostics::disabled(),
    };
    log.event("app", "start", None, 1);
    let weak = log.downgrade();
    let prior = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |details| {
        if let Some(log) = weak.upgrade() {
            log.event("app", "crash", None, 1);
        }
        prior(details);
    }));
    let host = ScriptHost::new(&cx.ui.runtime, path);
    // ZGX settings, tab preferences and bookmark IDs follow the same
    // owner-only profile as drafts, including when testing a second host.
    let host = match &store {
        Ok((_, dir)) => host.storage(dir.clone()),
        Err(_) => host,
    };
    let host = host.large_heap_goal(150).limits(zgx_script::Limits {
        load: Some(std::time::Duration::from_secs(30)),
        call: Some(std::time::Duration::from_secs(5)),
        ..Default::default()
    });
    host.window_chrome(
        cx.window_info.titlebar_area.clone(),
        cx.window_info.controls.clone(),
    );
    let handle = cx.window.clone();
    host.action("close", move |_| handle.close());
    let handle = cx.window.clone();
    host.action("window.full_screen", move |v| {
        handle.set_fullscreen(matches!(v, zgx_script::Value::Bool(true)))
    });
    host.shared("window", "main");
    host.shared("jcode", true);
    crate::shell_services(&host);
    #[cfg(target_os = "macos")]
    updater::install(&host);
    let handle = cx.window.clone();
    host.action("appearance.set_heavier_text", move |on| {
        zgx_gpu::text::set_font_smoothing(Some(matches!(on, zgx_script::Value::Bool(true))));
        handle.request_redraw();
    });
    host.window_size(cx.viewport.clone());
    host.window_zoom(&cx.ui);
    host.shared("platform", "macos");
    mermaid::install(&host);
    if let Err(err) = store.and_then(|(store, _)| desktop::install(cx, &host, store, log.clone())) {
        log.event("app", "failed", None, 1);
        eprintln!("Zeron Jcode: {err}");
        host.shared("startup_error", err.as_str());
    }
    if let Err(error) = host.reload() {
        log.event("ui", "failed", None, 1);
        eprintln!("Zeron Jcode interface failed to load: {error}");
    }
    let mut menus = Vec::<AppMenu>::new();
    for command in host.commands().get() {
        if command.separator {
            if let Some(menu) = menus.iter_mut().find(|m| m.label == command.menu) {
                if !matches!(menu.entries.last(), None | Some(AppMenuEntry::Separator)) {
                    menu.entries.push(AppMenuEntry::Separator);
                }
            }
            continue;
        }
        if command.id.is_empty() || command.title.is_empty() {
            continue;
        }
        let mut item = AppMenuEntry::item(command.title, command.id.as_str());
        if let Some(key) = command.key.as_deref().and_then(accelerator) {
            item = item.accelerator(key);
        }
        if let Some(menu) = menus.iter_mut().find(|m| m.label == command.menu) {
            menu.entries.push(item);
        } else {
            menus.push(AppMenu::new(command.menu, [item]));
        }
    }
    for menu in &mut menus {
        if matches!(menu.entries.last(), Some(AppMenuEntry::Separator)) {
            menu.entries.pop();
        }
    }
    let _ = cx.windows.set_reserved_shortcuts(
        host.reserved_keys()
            .get()
            .iter()
            .filter_map(|key| accelerator(key))
            .collect(),
    );
    if let Err(error) = cx.windows.set_menus(menus) {
        eprintln!("Zeron Jcode menu error: {error:?}");
    }
    let commands = host.clone();
    cx.on_menu_action(move |action| {
        commands.run_command(&action.0);
    });
    cx.render(host.view());
    cx.on_closed(move || {
        host.save();
    });
}
pub fn accelerator(text: &str) -> Option<MenuAccelerator> {
    use zgx::input::{Key, Modifiers};
    let mut modifiers = Modifiers::default();
    let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let key = parts.pop()?.to_ascii_lowercase();
    for part in parts {
        match part.to_ascii_lowercase().as_str() {
            "cmd" | "command" if cfg!(target_os = "macos") => modifiers.meta = true,
            "cmd" | "command" => modifiers.control = true,
            "super" | "meta" => modifiers.meta = true,
            "ctrl" | "control" => modifiers.control = true,
            "alt" | "opt" | "option" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            other => {
                eprintln!("Zeron Jcode: menus: unknown modifier `{other}` in `{text}`");
                return None;
            }
        }
    }
    let key = match key.as_str() {
        "arrowleft" | "left" => Key::ArrowLeft,
        "arrowright" | "right" => Key::ArrowRight,
        "arrowup" | "up" => Key::ArrowUp,
        "arrowdown" | "down" => Key::ArrowDown,
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "escape" | "esc" => Key::Escape,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "space" => Key::Space,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        single if single.chars().count() == 1 => Key::Character(single.into()),
        other => {
            eprintln!("Zeron Jcode: menus: unknown key `{other}` in `{text}`");
            return None;
        }
    };
    Some(MenuAccelerator::new(key, modifiers))
}

#[cfg(test)]
mod ui_tests;

// Fixed macOS families keep font choices local and predictable. The stock
// picker supplies Geist and Geist Mono through its default entries.
const FONTS: &[(&str, bool)] = &[
    ("Avenir Next", false),
    ("Helvetica Neue", false),
    ("Menlo", true),
    ("Monaco", true),
];

// Legacy optional services are not registered in the client. Their UI callers
// need an explicit unavailable response, including while restoring appearance.
fn shell_services(host: &ScriptHost) {
    use zgx_script::Value;
    host.shared(
        "jcode.build",
        Value::record([
            ("version", Value::from(env!("CARGO_PKG_VERSION"))),
            (
                "notes",
                Value::from(include_str!("../RELEASE_NOTES.txt").trim()),
            ),
            ("revision", Value::from(harness::SDK_REVISION)),
            (
                "protocol",
                Value::Num(jcode_sdk::api::API_VERSION_MAJOR.into()),
            ),
        ]),
    );
    #[cfg(target_os = "macos")]
    host.action("sound.play", |kind| {
        let zgx_script::Value::Str(kind) = kind else {
            return;
        };
        let data: &[u8] = match kind.to_string().as_str() {
            "request" => include_bytes!("../../sounds/request.wav"),
            "attention" => include_bytes!("../../sounds/attention.wav"),
            "done" => include_bytes!("../../sounds/done.wav"),
            _ => return,
        };
        std::thread::spawn(move || {
            use std::io::Write;
            if let Ok(mut sound) = tempfile::Builder::new().suffix(".wav").tempfile()
                && sound.write_all(data).is_ok()
            {
                let _ = system_sound::play_file(sound.path());
            }
        });
    });
    for name in [
        "chat.catalog",
        "chat.catalog_on",
        "chat.open",
        "chat.close",
        "sessions.seen",
        "appearance",
    ] {
        host.action(name, |_| {});
    }
    math::install(host);
    host.async_action("fonts.list", |_| async {
        use zgx_script::Value;
        Ok(Value::List(
            FONTS
                .iter()
                .map(|&(family, mono)| {
                    Value::record([("family", Value::from(family)), ("mono", Value::Bool(mono))])
                })
                .collect(),
        ))
    });
    for name in [
        "settings.engine",
        "agents.list",
        "agents.load",
        "acp_registry.load",
        "account.orgs",
        "providers.list",
        "registry.list",
        "cloud.status",
    ] {
        host.async_action(name, |_| async {
            Err("Unavailable on this Jcode connection".into())
        });
    }
}
