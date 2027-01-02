//! The only address used here is the configured local Core. A paired machine is
//! a Core host ID, never a URL, bearer or a path on the operator's computer.
use jcode_desktop_openrig::HostTarget;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::mpsc::{self, Receiver, TryRecvError};

mod api;
#[cfg(test)]
mod tests;

type ResultOf<T> = Result<T, &'static str>;

#[derive(Default)]
pub(super) struct Files {
    core: String,
    stamp: u64,
    pending: Option<Receiver<ResultOf<Reply>>>,
    writing: bool,
    // A reset drops this sole owner, cancelling a save still checking permissions.
    binding: std::sync::Arc<()>,
    hosts: Vec<Machine>,
    host: String,
    roots: Vec<Root>,
    folder: Option<Folder>,
    pins: Vec<Location>,
    doc: Option<Document>,
    editing: bool,
    editor: u64,
    latest: Option<Document>,
    conflict: bool,
    notice: &'static str,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
struct Machine {
    id: String,
    #[serde(skip)]
    binding: (String, String),
}

#[derive(Clone, PartialEq, Eq, Serialize)]
struct Root {
    name: String,
    #[serde(skip)]
    location: String,
    #[serde(skip)]
    studio: bool,
    writes: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
struct Location {
    host: String,
    root: Root,
    path: String,
}

#[derive(Serialize)]
struct Folder {
    location: Location,
    entries: Vec<Entry>,
    truncated: bool,
}

#[derive(Serialize)]
struct Entry {
    name: String,
    kind: String,
    size: Option<u64>,
    mtime: String,
}

#[derive(Serialize)]
struct Document {
    path: String,
    name: String,
    content: String,
    image: Option<String>,
    size: u64,
    limited: bool,
    editable: bool,
    #[serde(skip)]
    mtime: String,
    #[serde(skip)]
    hash: String,
}

enum Reply {
    Hosts(Vec<Machine>),
    Locations(Vec<Root>),
    Folder(Folder),
    Link(Vec<Root>, Folder, Document),
    Open(Document),
    Latest(Document),
    Saved(Document),
}

const CHANGED: &str = "This view changed. Reopen the file.";
const BLOCKED: &str = "Outside the shared folder.";
const CONFLICT: &str = "File changed. Your draft is safe.";
const UNKNOWN: &str = "Save unconfirmed. Check the latest file.";
const OFFLINE: &str = "Shared folders unavailable.";

impl Files {
    pub(super) fn needs_attention(&self) -> bool {
        self.conflict || !matches!(self.notice, "" | "Saved")
    }

    pub(super) fn view(&self) -> Value {
        let folder = self.folder.as_ref();
        json!({
            "stamp": self.stamp,
            "started": !self.core.is_empty(),
            "busy": self.pending.is_some(),
            "hosts": self.hosts, "host": self.host, "roots": self.roots,
            "folder": folder, "pins": self.pins,
            "pinned": folder.is_some_and(|f| self.pins.contains(&f.location)),
            "doc": self.doc, "editing": self.editing, "editor": self.editor,
            "conflict":self.conflict, "latest": self.latest,
            "notice": self.notice
        })
    }

    pub(super) fn reset(&mut self) {
        // Drop the receiver, including a pending response from the last Core.
        *self = Self {
            stamp: self.stamp + 1,
            ..Self::default()
        };
    }

    fn start(
        &mut self,
        work: impl FnOnce(String) -> ResultOf<Reply> + Send + 'static,
    ) -> ResultOf<()> {
        let core = self.core.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("openrig-files".into())
            .spawn(move || {
                let _ = tx.send(work(core));
            })
            .map_err(|_| OFFLINE)?;
        self.pending = Some(rx);
        self.notice = "";
        Ok(())
    }

    fn load_host(&mut self, host: String) -> ResultOf<()> {
        self.folder = None;
        self.doc = None;
        self.roots.clear();
        self.host.clone_from(&host);
        self.start(move |core| api::roots(&core, &host).map(Reply::Locations))
    }

    fn browse(&mut self, location: Location) -> ResultOf<()> {
        if !self.roots.contains(&location.root) || self.host != location.host {
            return Err(BLOCKED);
        }
        self.start(move |core| api::folder(&core, location).map(Reply::Folder))
    }

    pub(super) fn act(&mut self, core: &str, arg: &Value) -> Result<(), String> {
        if !HostTarget::primary(core, "local").is_local_machine() {
            self.reset();
            return Err("Select a local OpenRig Core.".into());
        }
        if !self.core.is_empty() && self.core != core {
            self.reset();
        }
        if self.pending.is_some() {
            return Err("Wait for OpenRig.".into());
        }
        let action = arg["action"].as_str().unwrap_or("");
        if (action != "roots" || !self.core.is_empty()) && arg["stamp"] != self.stamp {
            return Err(CHANGED.into());
        }
        if self.editing && !matches!(action, "save" | "cancel" | "latest" | "use_latest") {
            return Err("Finish editing this file first.".into());
        }
        self.stamp += 1;
        self.notice = "";
        let name = arg["name"].as_str().unwrap_or("");
        match action {
            "roots" => {
                self.core = core.to_owned();
                if arg.get("root").is_some() || arg.get("path").is_some() {
                    let root = arg["root"].as_str().ok_or(BLOCKED)?.to_owned();
                    let path = arg["path"].as_str().ok_or(BLOCKED)?.to_owned();
                    self.start(move |core| api::link(&core, &root, &path))?;
                } else {
                    self.load_host(self.host.clone())?;
                }
            }
            "machines" => self.start(move |core| api::hosts(&core).map(Reply::Hosts))?,
            "host" if name.is_empty() || self.hosts.iter().any(|h| h.id == name) => {
                self.load_host(name.to_owned())?;
            }
            "root" => {
                let root = self
                    .roots
                    .iter()
                    .find(|r| r.name == name)
                    .ok_or(BLOCKED)?
                    .clone();
                self.browse(Location {
                    host: self.host.clone(),
                    root,
                    path: String::new(),
                })?;
            }
            "pinned" => {
                let id = arg["index"].as_u64().ok_or(CHANGED)? as usize;
                self.browse(self.pins.get(id).ok_or(CHANGED)?.clone())?;
            }
            "pin" => {
                let f = &self.folder.as_ref().ok_or(CHANGED)?.location;
                if let Some(i) = self.pins.iter().position(|p| p == f) {
                    self.pins.remove(i);
                } else if self.pins.len() < 32 {
                    self.pins.push(f.clone());
                } else {
                    return Err("Unpin a folder first.".into());
                }
            }
            "up" | "refresh" => {
                let mut loc = self.folder.as_ref().ok_or(CHANGED)?.location.clone();
                if action == "up" {
                    loc.path = loc
                        .path
                        .rsplit_once('/')
                        .map(|(p, _)| p.to_owned())
                        .unwrap_or_default();
                }
                self.browse(loc)?;
            }
            "open" => {
                let f = self.folder.as_ref().ok_or(CHANGED)?;
                let entry = f.entries.iter().find(|e| e.name == name).ok_or(BLOCKED)?;
                let mut loc = f.location.clone();
                let child = if loc.path.is_empty() {
                    name.to_owned()
                } else {
                    format!("{}/{name}", loc.path)
                };
                if child.len() > 4096 {
                    return Err(BLOCKED.into());
                }
                match entry.kind.as_str() {
                    "dir" => {
                        loc.path = child;
                        self.browse(loc)?;
                    }
                    "file" => {
                        self.start(move |core| api::read(&core, &loc, &child).map(Reply::Open))?
                    }
                    _ => self.notice = BLOCKED,
                }
            }
            "close" => self.doc = None,
            "edit" if self.doc.as_ref().is_some_and(|d| d.editable) => {
                self.editor = self.stamp;
                self.editing = true;
            }
            "cancel" if self.editing => {
                self.editing = false;
                self.latest = None;
                // Don't offer to edit a stale copy again.
                if self.conflict {
                    self.doc = None;
                }
                self.conflict = false;
            }
            "save" if self.editing && !self.conflict => {
                let text = arg["content"].as_str().ok_or(CHANGED)?;
                if text.len() > api::TEXT_LIMIT || text.contains('\0') {
                    return Err("Only text files up to 256 KB can be saved.".into());
                }
                let doc = self.doc.as_ref().filter(|d| d.editable).ok_or(CHANGED)?;
                let loc = self.folder.as_ref().ok_or(CHANGED)?.location.clone();
                let path = doc.path.clone();
                let body = json!({
                    "root": loc.root.name, "path": path, "content": text, "actor": "zeron-jcode",
                    "expectedMtime": doc.mtime, "expectedContentHash": doc.hash,
                });
                let machine = self.hosts.iter().find(|h| h.id == loc.host).cloned();
                let binding = std::sync::Arc::downgrade(&self.binding);
                self.start(move |core| {
                    api::write(&core, machine, &loc, &path, body, binding).map(Reply::Saved)
                })?;
                self.writing = true;
            }
            "latest" if self.editing && self.conflict => {
                let loc = self.folder.as_ref().ok_or(CHANGED)?.location.clone();
                let path = self.doc.as_ref().ok_or(CHANGED)?.path.clone();
                self.latest = None;
                self.start(move |core| api::read(&core, &loc, &path).map(Reply::Latest))?;
            }
            "use_latest"
                if self.editing
                    && self.conflict
                    && self.latest.as_ref().is_some_and(|d| d.editable) =>
            {
                self.doc = self.latest.take();
                self.conflict = false;
            }
            _ => return Err(CHANGED.into()),
        }
        Ok(())
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(rx) = self.pending.as_ref() else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(if self.writing { UNKNOWN } else { OFFLINE }),
        };
        self.pending = None;
        self.stamp += 1;
        match result {
            Ok(Reply::Hosts(hosts)) => {
                let changed = |host: &str| {
                    !host.is_empty()
                        && !self.hosts.iter().any(|h| h.id == host && hosts.contains(h))
                };
                self.pins.retain(|p| !changed(&p.host));
                if changed(&self.host) {
                    self.doc = None;
                    self.folder = None;
                    self.roots.clear();
                    self.host.clear();
                    self.notice = "Machine changed. Choose it again.";
                } else if hosts.is_empty() {
                    self.notice = "No paired machines.";
                }
                self.hosts = hosts;
            }
            Ok(Reply::Locations(roots)) => {
                self.roots = roots;
                self.pins
                    .retain(|p| p.host != self.host || self.roots.contains(&p.root));
                if let Some(root) = self.roots.first().cloned() {
                    let loc = Location {
                        host: self.host.clone(),
                        root,
                        path: String::new(),
                    };
                    if let Err(e) = self.browse(loc) {
                        self.notice = e;
                    }
                }
            }
            Ok(Reply::Folder(folder)) => {
                self.doc = None;
                self.folder = Some(folder);
            }
            Ok(Reply::Link(roots, folder, doc)) => {
                self.host.clear();
                self.roots = roots;
                self.folder = Some(folder);
                self.doc = Some(doc);
            }
            Ok(Reply::Open(doc)) => self.doc = Some(doc),
            Ok(Reply::Latest(doc)) => self.latest = Some(doc),
            Ok(Reply::Saved(doc)) => {
                if let Some(f) = &mut self.folder
                    && let Some(e) = f.entries.iter_mut().find(|e| e.name == doc.name)
                {
                    e.size = Some(doc.size);
                    e.mtime.clone_from(&doc.mtime);
                }
                self.doc = Some(doc);
                self.editing = false;
                self.notice = "Saved";
            }
            Err(e) => {
                self.notice = e;
                if self.writing {
                    self.conflict = true;
                }
            }
        }
        self.writing = false;
        true
    }
}
