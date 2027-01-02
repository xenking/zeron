//! Preview a stored attachment without interpreting the visible file name
//! as a local path. Resolve its owner before and after the background read.
use super::*;
use std::sync::Arc;

const GONE: &str = "Attachment unavailable in this session";

pub(super) fn install(host: &ScriptHost, app: &Rc<RefCell<Desktop>>) {
    let weak = Rc::downgrade(app);
    let reads = Arc::new(());
    host.async_action("astra.history_file", move |payload| {
        let weak = weak.clone();
        let reads = reads.clone();
        async move {
            let args: Value = serde_json::from_str(&payload.to_json()).map_err(|_| GONE)?;
            let session = args["session"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(GONE)?;
            let src = args["src"]
                .as_str()
                .filter(|s| s.starts_with("attachment:"))
                .ok_or(GONE)?;
            let thumb = args["thumbnail"] == true;
            let lookup = |desk: &Desktop| {
                let tab = desk.tab();
                let view = &tab.harness.view;
                if args["token"] != tab.token()
                    || tab.managed
                    || !view.online
                    || view.read_only
                    || tab.target != view.session_id
                    || view.session_id.as_deref() != Some(session)
                    || view
                        .host_id
                        .as_ref()
                        .is_some_and(|id| desk.rig.is_checking(id))
                {
                    return None;
                }
                tab.check_direct_route(&desk.rig, session).ok()?;
                let client = tab.harness.client()?;
                let (row, file) = view.rows.iter().find_map(|row| {
                    let file = row.files.iter().find(|f| f.src == src)?;
                    Some((row.id.clone(), file.clone()))
                })?;
                Some((client, row, file))
            };
            let (client, row, file) = {
                let desk = weak.upgrade().ok_or(GONE)?;
                let desk = desk.try_borrow().map_err(|_| GONE)?;
                lookup(&desk).ok_or(GONE)?
            };
            // Eight pictures can belong to the same answer. A long history
            // must not create an unbounded thread per thumbnail.
            if thumb && (file.kind != "image" || Arc::strong_count(&reads) > 9) {
                return Err(GONE.into());
            }
            let (tx, mut rx) = zgx::task::latest();
            let id = session.to_owned();
            std::thread::Builder::new()
                .name("astra-history-file".into())
                .spawn(move || {
                    let _read = reads;
                    let data = file
                        .read(&client, &id, &row)
                        .and_then(|bytes| media::preview(bytes, file.kind == "image", thumb));
                    tx.send(data);
                })
                .map_err(|_| GONE)?;
            let (mut data, image) = rx.recv().await.flatten().ok_or(GONE)?;
            let app = weak.upgrade().ok_or(GONE)?;
            let mut desk = app.try_borrow_mut().map_err(|_| GONE)?;
            lookup(&desk).ok_or(GONE)?;
            if let Some(image) = image {
                let key = format!("{}-{}", desk.tab().token(), src);
                let host = desk.image_host.clone().ok_or(GONE)?;
                data["src"] = json!(format!("host:{key}"));
                desk.image_names.insert(key.clone());
                drop(desk);
                host.image(&key, Some(image));
            }
            Lua::from_json(&data.to_string()).ok_or_else(|| GONE.to_owned())
        }
    });
}
