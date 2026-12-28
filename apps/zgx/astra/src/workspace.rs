//! Per-attachment workbench. The UI can submit gestures, never a transport,
//! checkout root, shell program or permission. Rebinding retires the old mailbox.
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

use anyhow::{Context, Result, bail, ensure};
use jcode_sdk::JcodeClient;
use serde::Serialize;

mod files;
mod git;
mod terminal;
#[cfg(test)]
mod tests;

use files::{Document, FileRow};
pub(crate) use files::{MAX_IMAGE, image_type};
use git::{Change, Comparison, Status};
use terminal::Terminal;

#[derive(Default, Serialize)]
pub struct WorkspaceView {
    pub host: String,
    pub session: String,
    pub cwd: String,
    pub local_owner: bool,
    pub can_browse: bool,
    pub busy: bool,
    pub notice: String,
    pub error: String,

    pub tree_revision: u32,
    pub document_revision: u32,
    pub git_revision: u32,
    pub comparison_revision: u32,
    pub historical: bool,
    pub query: String,
    pub files: Vec<FileRow>,
    pub path: String,
    pub text: String,
    pub image: String,
    pub editable: bool,

    pub branch: String,
    pub head: String,
    pub changes: Vec<Change>,
    pub basis: String,
    pub diff: String,

    pub terminal: String,
    pub terminal_open: bool,
}

#[derive(Default)]
pub struct Workspace {
    pub view: WorkspaceView,
    binding: Option<Arc<Binding>>,
    pending: Option<Receiver<Result<Update>>>,
    search: Option<String>,
    terminal: Option<Terminal>,
}

struct Binding {
    session: String,
    cwd: PathBuf,
    local_owner: bool,
    client: Option<JcodeClient>,
    remote_files: bool,
    remote_refs: bool,
    retired: AtomicBool,
}

impl Binding {
    fn current(&self) -> Result<()> {
        ensure!(
            !self.retired.load(Ordering::Acquire)
                && !self.client.as_ref().is_some_and(JcodeClient::is_closed),
            "Workspace disconnected"
        );
        Ok(())
    }

    fn owner_root(&self) -> Result<PathBuf> {
        self.current()?;
        ensure!(self.local_owner, "Requires a verified local owner");
        ensure!(self.cwd.is_absolute(), "No absolute working directory");
        let root = self.cwd.canonicalize().context("Workspace unavailable")?;
        ensure!(root.is_dir(), "Workspace is not a directory");
        Ok(root)
    }

    fn remote(&self) -> Result<&JcodeClient> {
        self.current()?;
        ensure!(!self.local_owner, "Unexpected file transport");
        self.client
            .as_ref()
            .context("This session has no file access")
    }
}

enum Update {
    Files {
        rows: Vec<FileRow>,
        query: String,
        clipped: bool,
    },
    Expanded {
        index: usize,
        rows: Vec<FileRow>,
        clipped: bool,
    },
    Document(Document),
    Saved(String),
    Revealed,
    Git(Status),
    Comparison(Comparison),
    Terminal(Terminal),
}

impl Workspace {
    /// Call on every attachment or permission change, including reconnection
    /// to the same server. Pass no client for a seat without file access.
    /// No I/O, scans or child processes are started until an explicit gesture.
    pub fn bind(
        &mut self,
        host: &str,
        session: &str,
        cwd: &str,
        local_owner: bool,
        client: Option<JcodeClient>,
        capabilities: &[String],
    ) {
        self.clear();
        if host.is_empty() || session.is_empty() {
            self.view.error = "Select an attached session".into();
            return;
        }
        let supports = |name: &str| {
            capabilities.iter().any(|s| s == name)
                && client.as_ref().is_some_and(|c| c.supports(name))
        };
        let remote_files = supports("session_files");
        let remote_refs = supports("file_references");
        self.view = WorkspaceView {
            host: host.into(),
            session: session.into(),
            cwd: cwd.into(),
            local_owner,
            can_browse: local_owner || remote_files,
            ..Default::default()
        };
        self.binding = Some(Arc::new(Binding {
            session: session.into(),
            cwd: PathBuf::from(cwd),
            local_owner,
            client,
            remote_files,
            remote_refs,
            retired: AtomicBool::new(false),
        }));
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// View the server's tool receipts for a specific turn. No filesystem or
    /// Git reads, even when a historical comparison is unavailable.
    pub fn turn_diff<'a>(
        &mut self,
        id: &str,
        rows: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
    ) {
        let view = &mut self.view;
        view.diff.clear();
        view.basis.clear();
        view.notice.clear();
        view.error.clear();
        view.comparison_revision += 1;
        view.historical = true;
        if self
            .binding
            .as_ref()
            .is_none_or(|b| b.current().is_err() || (!b.local_owner && b.client.is_none()))
        {
            view.error = "Workspace disconnected or restricted".into();
            return;
        }
        match git::receipts(id, rows) {
            Ok(comparison) => {
                view.diff = comparison.diff;
                view.basis = comparison.basis;
            }
            Err(reason) => view.error = reason.to_string(),
        }
    }

    pub fn dispatch(&mut self, action: &str, value: &str) {
        self.view.error.clear();
        self.view.notice.clear();
        if let Err(error) = self.start(action, value) {
            self.view.error = format!("{error:#}");
        }
    }

    fn start(&mut self, action: &str, value: &str) -> Result<()> {
        let binding = Arc::clone(self.binding.as_ref().context("Workspace disconnected")?);
        binding.current()?;
        if matches!(action, "input" | "interrupt" | "close_terminal") {
            ensure!(binding.local_owner, "Requires a verified local owner");
            if action == "close_terminal" {
                self.terminal = None;
                self.view.terminal_open = false;
                self.view.terminal.clear();
                return Ok(());
            }
            let pty = self.terminal.as_mut().context("Terminal closed")?;
            return if action == "input" {
                pty.line(value)
            } else {
                pty.interrupt()
            };
        }

        if self.pending.is_some() && action == "files" {
            // Only supersede pending search text. Never enqueue a mutation.
            self.search = Some(value.into());
            return Ok(());
        }
        ensure!(
            self.pending.is_none(),
            "Workspace busy, try again when ready"
        );

        let job: Box<dyn FnOnce() -> Result<Update> + Send> = match action {
            "files" => {
                let query = value.to_owned();
                Box::new(move || {
                    let (rows, clipped) = binding.files(&query)?;
                    Ok(Update::Files {
                        rows,
                        query,
                        clipped,
                    })
                })
            }
            "toggle" => {
                let rows = &mut self.view.files;
                let index = rows
                    .iter()
                    .position(|r| r.dir && r.path == value)
                    .context("Folder is no longer visible")?;
                let depth = rows[index].depth;
                if rows[index].expanded {
                    let count = rows[index + 1..]
                        .iter()
                        .take_while(|r| r.depth > depth)
                        .count();
                    rows.drain(index + 1..index + 1 + count);
                    rows[index].expanded = false;
                    self.view.tree_revision += 1;
                    return Ok(());
                }
                let path = rows[index].path.clone();
                Box::new(move || {
                    let (rows, clipped) = binding.directory(&path, depth + 1)?;
                    Ok(Update::Expanded {
                        index,
                        rows,
                        clipped,
                    })
                })
            }
            "open" => {
                let path = value.to_owned();
                Box::new(move || binding.open(&path).map(Update::Document))
            }
            "save" => {
                ensure!(self.view.editable, "Document is read-only");
                let path = self.view.path.clone();
                let original = self.view.text.clone();
                let text = value.to_owned();
                Box::new(move || {
                    binding.save(&path, &original, &text)?;
                    Ok(Update::Saved(text))
                })
            }
            "reveal" => {
                let path = value.to_owned();
                Box::new(move || {
                    binding.reveal(&path)?;
                    Ok(Update::Revealed)
                })
            }
            "git" | "stage" | "unstage" => {
                self.view.historical = false;
                let operation = action.to_owned();
                let path = value.to_owned();
                let head = self.view.head.clone();
                let change = self.view.changes.iter().find(|c| c.path == path).cloned();
                Box::new(move || {
                    binding
                        .status(&operation, &head, change.as_ref())
                        .map(Update::Git)
                })
            }
            "diff" | "staged" | "turn_diff" => {
                self.view.diff.clear();
                self.view.basis.clear();
                self.view.historical = false;
                let mode = action.to_owned();
                let target = value.to_owned();
                Box::new(move || binding.compare(&mode, &target).map(Update::Comparison))
            }
            "terminal" => {
                if self.terminal.is_some() {
                    return Ok(());
                }
                Box::new(move || {
                    let root = binding.owner_root()?;
                    let terminal = Terminal::start(&root)?;
                    binding.current()?;
                    Ok(Update::Terminal(terminal))
                })
            }
            _ => bail!("Unknown workspace action"),
        };
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("workspace".into())
            .spawn(move || {
                let _ = tx.send(job());
            })?;
        self.pending = Some(rx);
        self.view.busy = true;
        Ok(())
    }

    pub fn poll(&mut self) -> bool {
        if self.binding.as_ref().is_some_and(|b| b.current().is_err()) {
            self.clear();
            self.view.error = "Workspace disconnected".into();
            return true;
        }
        let mut changed = false;
        if let Some(result) = self.pending.as_ref().map(Receiver::try_recv)
            && !matches!(result, Err(TryRecvError::Empty))
        {
            self.pending = None;
            self.view.busy = false;
            changed = true;
            match result {
                Ok(Ok(update)) => self.apply(update),
                Ok(Err(error)) => self.view.error = format!("{error:#}"),
                Err(_) => self.view.error = "Workspace operation interrupted".into(),
            }
            if let Some(query) = self.search.take() {
                self.dispatch("files", &query);
            }
        }
        if let Some(terminal) = &mut self.terminal {
            changed |= terminal.poll(&mut self.view.terminal);
            if terminal.ended {
                self.terminal = None;
                self.view.terminal_open = false;
                self.view.notice = "Terminal exited".into();
                changed = true;
            }
        }
        changed
    }

    fn apply(&mut self, update: Update) {
        let view = &mut self.view;
        match update {
            Update::Files {
                rows,
                query,
                clipped,
            } => {
                view.tree_revision += 1;
                view.files = rows;
                view.query = query;
                if clipped {
                    view.notice = "Showing a limited result set".into();
                }
            }
            Update::Expanded {
                index,
                rows,
                clipped,
            } => {
                view.tree_revision += 1;
                view.files[index].expanded = true;
                view.files.splice(index + 1..index + 1, rows);
                if clipped {
                    view.notice = "Directory listing truncated".into();
                }
            }
            Update::Document(doc) => {
                view.document_revision += 1;
                view.path = doc.path;
                view.text = doc.text;
                view.image = doc.image;
                view.editable = doc.editable;
                if !view.editable {
                    view.notice = "Read-only preview".into();
                }
            }
            Update::Saved(text) => {
                view.text = text;
                view.notice = "Saved".into();
            }
            Update::Revealed => view.notice = "Revealed in Finder".into(),
            Update::Git(status) => {
                view.git_revision += 1;
                view.branch = status.branch;
                view.head = status.head;
                view.changes = status.changes;
                if !view.historical {
                    view.diff.clear();
                    view.basis.clear();
                }
            }
            Update::Comparison(_) if view.historical => {}
            Update::Comparison(result) => {
                view.comparison_revision += 1;
                view.diff = result.diff;
                view.basis = result.basis;
            }
            Update::Terminal(terminal) => {
                self.terminal = Some(terminal);
                view.terminal.clear();
                view.terminal_open = true;
            }
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if let Some(binding) = &self.binding {
            binding.retired.store(true, Ordering::Release);
        }
    }
}

/// Common path contract for UI links, SDK listings and literal Git pathspecs.
/// Absolute paths are meaningful only relative to this attachment's root.
fn relative<'a>(cwd: &Path, value: &'a str) -> Result<&'a str> {
    use std::path::Component;
    let path = Path::new(value);
    let name = if path.is_absolute() {
        ensure!(cwd.is_absolute(), "No session root");
        path.strip_prefix(cwd).context("Path outside workspace")?
    } else {
        path
    };
    ensure!(
        name.components().all(|part| match part {
            Component::Normal(segment) => !segment.eq_ignore_ascii_case(".git"),
            _ => false,
        }) && name.file_name().is_some()
            && !value.contains('\0'),
        "Invalid workspace path"
    );
    name.to_str().context("Expected UTF-8 path")
}
