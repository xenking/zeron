//! Markdown and Ask previews belong to a single active Harness attachment.
use super::*;

const UNAVAILABLE: &str = "Image unavailable in this workspace";
const MAX_IMAGES: usize = 32;
const MAX_BYTES: usize = 64 << 20;
const MAX_READS: usize = 4;

pub(super) fn allowed(tab: &Tab) -> bool {
    let chat = &tab.harness.view;
    let work = &tab.workspace.view;
    !tab.managed
        && chat.online
        && !chat.read_only
        && !work.context_only
        && tab.target == chat.session_id
        && chat.session_id.as_ref() == Some(&work.session)
        && chat.working_dir.as_ref() == Some(&work.cwd)
        && tab.host.profile.is_local() == work.local_owner
        && chat.local_owner == work.local_owner
}

fn owner<'a>(desk: &'a Desktop, token: &str, session: &str) -> Option<&'a Workspace> {
    let tab = desk.tab();
    if !allowed(tab)
        || tab.token() != token
        || session != tab.workspace.view.session
        || tab
            .harness
            .view
            .host_id
            .as_ref()
            .is_some_and(|id| desk.rig.is_checking(id))
    {
        return None;
    }
    tab.check_direct_route(&desk.rig, session).ok()?;
    tab.harness.client()?;
    Some(&tab.workspace)
}

fn request(arg: &Lua) -> Option<(&str, &str, &str)> {
    let target = arg.field("target")?;
    let (Lua::Str(session), Lua::Str(token), Lua::Str(path)) = (
        target.field("chat")?,
        target.field("device")?,
        arg.field("path")?,
    ) else {
        return None;
    };
    Some((session, token, path))
}

pub(super) fn install(host: &ScriptHost, app: &Rc<RefCell<Desktop>>) {
    // Reuse the preview's attachment and route checks. A remote reference
    // must never fall through to a same-named file on the desktop.
    host.shared("files.chat_document_types", Workspace::CHAT_DOCUMENT_TYPES);
    let desk = Rc::downgrade(app);
    host.async_action("files.chat_document", move |arg| {
        let desk = desk.clone();
        async move {
            const GONE: &str = "File unavailable on this machine";
            let (session, token, path) = request(&arg).ok_or(GONE)?;
            let reveal = match arg.field("action") {
                Some(Lua::Str(op)) if &**op == "open" => false,
                Some(Lua::Str(op)) if &**op == "reveal" => true,
                _ => return Err(GONE.into()),
            };
            let (tx, mut rx) = zgx::task::latest();
            {
                let app = desk.upgrade().ok_or(GONE)?;
                let app = app.try_borrow().map_err(|_| GONE)?;
                let launch = owner(&app, token, session)
                    .and_then(|w| w.chat_document(path, reveal))
                    .ok_or(GONE)?;
                std::thread::Builder::new()
                    .name("astra-chat-document".into())
                    .spawn(move || tx.send(launch()))
                    .map_err(|_| GONE)?;
            }
            let result = rx.recv().await.ok_or(GONE)?;
            let app = desk.upgrade().ok_or(GONE)?;
            let app = app.try_borrow().map_err(|_| GONE)?;
            owner(&app, token, session).ok_or(GONE)?;
            Ok(match result {
                Ok(()) => Lua::Nil,
                Err(message) => Lua::record([("error", Lua::from(message))]),
            })
        }
    });
    let desk = Rc::downgrade(app);
    let reads = std::sync::Arc::new(());
    host.async_action("files.chat_text", move |arg| {
        let desk = desk.clone();
        let reads = reads.clone();
        async move {
            const GONE: &str = "File unavailable in this workspace";
            let (session, token, path) = request(&arg).ok_or(GONE)?;
            if std::sync::Arc::strong_count(&reads) > MAX_READS + 1 {
                return Err(GONE.into());
            }
            let (tx, mut rx) = zgx::task::latest();
            {
                let app = desk.upgrade().ok_or(GONE)?;
                let app = app.try_borrow().map_err(|_| GONE)?;
                let read = owner(&app, token, session)
                    .and_then(|w| w.chat_text(path))
                    .ok_or(GONE)?;
                std::thread::Builder::new()
                    .name("astra-chat-text".into())
                    .spawn(move || {
                        let _read = reads;
                        tx.send(read());
                    })
                    .map_err(|_| GONE)?;
            }
            let text = rx.recv().await.flatten().ok_or(GONE)?;
            let app = desk.upgrade().ok_or(GONE)?;
            let app = app.try_borrow().map_err(|_| GONE)?;
            owner(&app, token, session).ok_or(GONE)?;
            Ok(Lua::record([("text", Lua::from(text.as_str()))]))
        }
    });
    let desk = Rc::downgrade(app);
    host.async_action("files.chat_image", move |arg| {
        let desk = desk.clone();
        async move {
            let (session, token, path) = request(&arg).ok_or(UNAVAILABLE)?;
            let prefix = format!("{token}-md:");
            let key = format!("{prefix}{}", uuid::Uuid::new_v4());
            let (tx, mut rx) = zgx::task::latest();
            {
                let app = desk.upgrade().ok_or(UNAVAILABLE)?;
                let mut app = app.borrow_mut();
                let read = owner(&app, token, session)
                    .and_then(|w| w.chat_image(path))
                    .ok_or(UNAVAILABLE)?;
                let host = app.image_host.as_ref().ok_or(UNAVAILABLE)?;
                let names = app
                    .image_names
                    .iter()
                    .filter(|name| name.starts_with(&prefix));
                if names.clone().count() >= MAX_IMAGES
                    || names
                        .filter(|name| host.hosted_image(name).is_none())
                        .count()
                        >= MAX_READS
                {
                    return Err(UNAVAILABLE.into());
                }
                std::thread::Builder::new()
                    .name("astra-chat-image".into())
                    .spawn(move || {
                        tx.send(read().and_then(|bytes| {
                            zgx_gpu::assets::decode_image_kept(bytes.into()).ok()
                        }));
                    })
                    .map_err(|_| UNAVAILABLE)?;
                // The desktop purges this reservation on disconnect or a tab
                // change. A late result must not resurrect a forgotten picture.
                app.image_names.insert(key.clone());
            }
            let image = rx.recv().await.flatten();
            let app = desk.upgrade().ok_or(UNAVAILABLE)?;
            let mut app = app.borrow_mut();
            if !app.image_names.remove(&key) {
                return Err(UNAVAILABLE.into());
            }
            owner(&app, token, session).ok_or(UNAVAILABLE)?;
            let image = image.ok_or(UNAVAILABLE)?;
            let host = app.image_host.clone().ok_or(UNAVAILABLE)?;
            let used = app
                .image_names
                .iter()
                .filter(|name| name.starts_with(&prefix))
                .filter_map(|name| host.hosted_image(name))
                .map(|i| i.bytes())
                .sum::<usize>();
            if used + image.bytes() > MAX_BYTES {
                return Err(UNAVAILABLE.into());
            }
            app.image_names.insert(key.clone());
            drop(app);
            host.image(&key, Some(image));
            Ok(Lua::record([(
                "src",
                Lua::from(format!("host:{key}").as_str()),
            )]))
        }
    });
}
