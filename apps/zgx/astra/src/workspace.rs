//! Per-attachment workbench. The UI can submit gestures, never a transport,
//! checkout root, shell program or permission. Rebinding retires the old mailbox.
use std::{
    collections::HashSet,
    fs::File,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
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
pub(crate) mod tests;

use files::{Document, FileRow};
pub(crate) use files::{MAX_IMAGE, image_type};
pub(crate) use git::overview::{Overview, Root};
use git::{Change, Comparison, Status};
use terminal::Shell;

#[derive(Serialize)]
pub(crate) struct Highlight {
    pub id: String,
    pub path: String,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RemoteGit {
    Head,
    View,
    Index,
}

#[derive(Default, Serialize)]
pub struct WorkspaceView {
    pub host: String,
    pub session: String,
    pub cwd: String,
    pub draft: bool,
    pub local_owner: bool,
    pub context_only: bool,
    pub can_browse: bool,
    pub remote_edit: bool,
    pub(crate) remote_git: Option<RemoteGit>,
    pub busy: bool,
    pub notice: String,
    pub error: String,

    pub request_revision: u32,
    pub tree_revision: u32,
    pub tree_truncated: bool,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit_offer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) highlight: Option<Highlight>,

    pub branches: Vec<String>,
    pub switching: bool,
    pub branch: String,
    pub head: String,
    pub changes: Vec<Change>,
    pub git_omitted: usize,
    pub basis: String,
    pub diff: String,

    pub terminal_open: bool,
}

impl WorkspaceView {
    fn clear_git_snapshot(&mut self) {
        self.branches.clear();
        self.head.clear();
        self.changes.clear();
        self.git_omitted = 0;
        self.branch.clear();
        if !self.historical {
            self.diff.clear();
            self.basis.clear();
        }
    }
}

#[derive(Default)]
pub struct Workspace {
    pub view: WorkspaceView,
    binding: Option<Arc<Binding>>,
    // A human opts in for a specific session file. Never saved in a draft,
    // restored on reconnect, or shared between tabs with the same path.
    approved: HashSet<String>,
    pending: Option<Receiver<Result<Update>>>,
    revealing: bool,
    search: Option<String>,
    terminal: Option<Shell>,
}

// Pin the directory on first use, off the UI thread. The path alone can be
// reused by a different checkout while an editor or Git panel is open.
struct Checkout {
    path: PathBuf,
    directory: File,
    device: u64,
    inode: u64,
}

impl Checkout {
    fn open(path: PathBuf) -> Result<Self> {
        let directory = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&path)
            .context("Workspace unavailable")?;
        let meta = directory.metadata()?;
        Ok(Self {
            path,
            directory,
            device: meta.dev(),
            inode: meta.ino(),
        })
    }
}

struct Binding {
    session: String,
    cwd: PathBuf,
    checkout: OnceLock<Checkout>,
    local_owner: bool,
    context_only: bool,
    client: Option<JcodeClient>,
    remote_files: bool,
    remote_refs: bool,
    remote_git: Option<RemoteGit>,
    remote_edit: bool,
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
        Ok(self.checkout()?.path.clone())
    }

    fn checkout(&self) -> Result<&Checkout> {
        self.current()?;
        ensure!(self.local_owner, "Requires a verified local owner");
        ensure!(self.cwd.is_absolute(), "No absolute working directory");
        let root = self.cwd.canonicalize().context("Workspace unavailable")?;
        ensure!(
            !self.context_only || root == self.cwd,
            "Context folder changed. Choose it again."
        );
        if self.checkout.get().is_none() {
            let _ = self.checkout.set(Checkout::open(root.clone())?);
        }
        let checkout = self.checkout.get().context("Workspace unavailable")?;
        let meta = self.cwd.metadata().context("Workspace unavailable")?;
        ensure!(
            root == checkout.path && meta.dev() == checkout.device && meta.ino() == checkout.inode,
            "Workspace folder changed. Reconnect before continuing."
        );
        Ok(checkout)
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
    Document(Document, Option<Highlight>),
    DocumentUnavailable {
        path: String,
        error: String,
    },
    Saved(String),
    RemoteRefused,
    Revealed,
    Git(Status),
    Branches(Status, Vec<String>),
    Comparison(Comparison),
    Terminal(zgx::terminal::TerminalOptions),
}

impl Workspace {
    pub(crate) fn in_use(&self) -> bool {
        !self.view.path.is_empty() || self.has_active_work()
    }

    fn has_active_work(&self) -> bool {
        let v = &self.view;
        self.terminal.is_some()
            || self.pending.is_some()
            || self.revealing
            || self.search.is_some()
            || !self.approved.is_empty()
            || v.busy
            || v.terminal_open
            || v.edit_offer.is_some()
            || v.historical
    }

    /// Only the last clean Files view can retire its preview. Keep the
    /// revision monotonic so a delayed close cannot retire a reopened file.
    pub(crate) fn close_document(&mut self, path: &str, revision: u64) {
        if path.is_empty()
            || self.view.path != path
            || u64::from(self.view.document_revision) != revision
            || self.has_active_work()
        {
            return;
        }
        self.view.path.clear();
        self.view.text = String::new();
        self.view.image = String::new();
        self.view.editable = false;
        self.view.highlight = None;
    }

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
        self.bind_root(
            host,
            Some(session),
            cwd,
            local_owner,
            false,
            client,
            capabilities,
        );
    }

    pub(crate) fn bind_context(
        &mut self,
        host: &str,
        session: &str,
        cwd: &str,
        client: Option<JcodeClient>,
    ) {
        self.bind_root(host, Some(session), cwd, false, true, client, &[]);
    }

    /// A local draft has no worker, terminal, editor grant or index access.
    pub(crate) fn bind_draft(&mut self, host: &str, cwd: &str, context: bool) {
        self.bind_root(host, None, cwd, false, context, None, &[]);
    }

    fn bind_root(
        &mut self,
        host: &str,
        session: Option<&str>,
        cwd: &str,
        local_owner: bool,
        context_only: bool,
        client: Option<JcodeClient>,
        capabilities: &[String],
    ) {
        self.clear();
        let draft = session.is_none();
        let session = session.unwrap_or_default();
        if host.is_empty()
            || (!draft && session.is_empty())
            || (draft && !Path::new(cwd).is_absolute())
        {
            self.view.error = "Select an attached session".into();
            return;
        }
        let supports = |name: &str| {
            capabilities.iter().any(|s| s == name)
                && client.as_ref().is_some_and(|c| c.supports(name))
        };
        let remote_files = supports("session_files");
        let remote_refs = supports("file_references");
        let remote = !draft && !local_owner && !context_only && Path::new(cwd).is_absolute();
        let remote_git = if !remote || !supports(jcode_sdk::api::SESSION_GIT_HEAD) {
            None
        } else if !supports(jcode_sdk::api::SESSION_GIT_VIEW) {
            Some(RemoteGit::Head)
        } else if supports(jcode_sdk::api::SESSION_GIT_INDEX) {
            Some(RemoteGit::Index)
        } else {
            Some(RemoteGit::View)
        };
        let remote_edit = remote && remote_files && supports(jcode_sdk::api::SESSION_FILE_REPLACE);
        self.view = WorkspaceView {
            host: host.into(),
            session: session.into(),
            cwd: cwd.into(),
            draft,
            local_owner,
            context_only,
            can_browse: draft || local_owner || context_only || remote_files,
            remote_edit,
            remote_git,
            ..Default::default()
        };
        self.binding = Some(Arc::new(Binding {
            session: session.into(),
            cwd: PathBuf::from(cwd),
            checkout: OnceLock::new(),
            local_owner: draft || local_owner || context_only,
            context_only,
            client,
            remote_files,
            remote_refs,
            remote_git,
            remote_edit,
            retired: AtomicBool::new(false),
        }));
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Keep the very same authenticated attachment on the background worker.
    /// A remote HEAD tells us nothing about status, index or context folders.
    pub(crate) fn remote_head(&self) -> Option<impl FnOnce() -> Overview + Send + use<>> {
        let binding = self.binding.as_ref()?;
        if binding.remote_git.is_none() || binding.current().is_err() {
            return None;
        }
        let source = Arc::clone(binding);
        Some(move || {
            let mut root = Root::new(&source.cwd.to_string_lossy(), true);
            root.available = true;
            if let Ok(client) = source.remote()
                && let Ok((branch, head)) = client.session_git_head(&source.session)
                && source.current().is_ok()
            {
                root.git = true;
                root.head_only = true;
                root.branch = branch.unwrap_or_default();
                root.head = head;
            }
            Overview {
                roots: vec![root],
                ..Default::default()
            }
        })
    }

    /// View the server's tool receipts for a specific turn. No filesystem or
    /// Git reads, even when a historical comparison is unavailable.
    pub fn turn_diff<'a>(
        &mut self,
        id: &str,
        rows: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
    ) {
        let result = self.recorded_diff(id, rows);
        let view = &mut self.view;
        view.diff.clear();
        view.basis.clear();
        view.notice.clear();
        view.error.clear();
        view.comparison_revision += 1;
        view.historical = true;
        match result {
            Ok(comparison) => {
                view.diff = comparison.diff;
                view.basis = comparison.basis;
            }
            Err(reason) => view.error = reason.to_string(),
        }
    }

    /// Inspect in-memory receipts without changing a Git panel or starting IO.
    pub(crate) fn recorded_diff<'a>(
        &self,
        id: &str,
        rows: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
    ) -> Result<Comparison> {
        let binding = self
            .binding
            .as_ref()
            .context("Workspace disconnected or restricted")?;
        ensure!(
            binding.local_owner || binding.client.is_some(),
            "Workspace disconnected or restricted"
        );
        binding.current()?;
        git::receipts(id, rows)
    }

    /// The desktop broker verifies the active grant before calling this.
    /// Return after queueing the read. Only a successful, scoped text read
    /// publishes a location to the native Files pane.
    pub(crate) fn reveal_code(&mut self, path: &str, start: u32, end: u32) -> Result<(), String> {
        if !self.view.can_browse || self.view.session.is_empty() {
            return Err("This attachment has no file access.".into());
        }
        if start == 0 || end < start || path.chars().any(char::is_control) {
            return Err("Choose a file and a valid line range.".into());
        }
        let path = relative(Path::new(&self.view.cwd), path).map_err(|e| e.to_string())?;
        let highlight = Highlight {
            id: uuid::Uuid::new_v4().to_string(),
            path: path.into(),
            start,
            end,
        };
        self.start("open", path, Some(highlight))
            .map_err(|e| e.to_string())?;
        self.revealing = true;
        self.view.highlight = None;
        self.view.error.clear();
        self.view.notice.clear();
        Ok(())
    }

    pub(crate) fn cancel_reveal(&mut self) {
        self.view.highlight = None;
        if self.revealing {
            // Retire this mailbox without disturbing a user's save or read.
            self.revealing = false;
            self.pending = None;
            self.view.busy = false;
            self.search = None;
        }
    }

    pub fn dispatch(&mut self, action: &str, value: &str) {
        if action == "dismiss_highlight" {
            if self.view.highlight.as_ref().is_some_and(|h| h.id == value) {
                self.view.highlight = None;
            }
            return;
        }
        self.view.error.clear();
        self.view.notice.clear();
        self.view.request_revision = self.view.request_revision.wrapping_add(1);
        if let Err(error) = self.start(action, value, None) {
            self.view.error = format!("{error:#}");
        }
    }

    fn start(&mut self, action: &str, value: &str, highlight: Option<Highlight>) -> Result<()> {
        let binding = Arc::clone(self.binding.as_ref().context("Workspace disconnected")?);
        binding.current()?;
        if self.view.draft {
            ensure!(
                matches!(
                    action,
                    "files"
                        | "toggle"
                        | "open"
                        | "git"
                        | "diff"
                        | "staged"
                        | "branches"
                        | "switch_branch"
                ),
                "Connect a session to edit files, change the index or open a terminal."
            );
        }
        if binding.context_only {
            ensure!(
                matches!(
                    action,
                    "files" | "toggle" | "open" | "git" | "diff" | "staged"
                ),
                "Context folders are read-only."
            );
        }
        if matches!(action, "focus_terminal" | "close_terminal") {
            ensure!(binding.local_owner, "Requires a verified local owner");
            if action == "close_terminal" {
                self.terminal = None;
                self.view.terminal_open = false;
            } else if let Some(term) = self.terminal.as_ref().and_then(Shell::controller) {
                term.focus();
            }
            return Ok(());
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
        if action == "allow_edit" {
            ensure!(
                binding.remote_edit && self.view.edit_offer.as_deref() == Some(value),
                "The file changed. Reopen it to request editing."
            );
            self.approved.insert(self.view.path.clone());
            self.view.edit_offer = None;
            self.view.editable = true;
            self.view.document_revision += 1;
            return Ok(());
        }

        // A scan or diff can outlive the directory name it started from.
        let source = Arc::clone(&binding);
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
                Box::new(move || {
                    let mut doc = match binding.open(&path) {
                        Ok(doc) => doc,
                        Err(error) if binding.remote_edit => {
                            return Ok(Update::DocumentUnavailable {
                                path: relative(&binding.cwd, &path)?.to_owned(),
                                error: format!("{error:#}"),
                            });
                        }
                        Err(error) => return Err(error),
                    };
                    if let Some(hint) = &highlight {
                        ensure!(
                            relative(&binding.cwd, &doc.path)? == hint.path
                                && doc.image.is_empty()
                                && !doc.text.contains('\0'),
                            "Choose a text file from the current workspace."
                        );
                        ensure!(
                            doc.text.split('\n').nth(hint.end as usize - 1).is_some(),
                            "The requested lines are outside this file."
                        );
                        doc.path.clone_from(&hint.path);
                    }
                    Ok(Update::Document(doc, highlight))
                })
            }
            "save" => {
                ensure!(
                    self.view.editable
                        && (binding.local_owner || self.approved.contains(&self.view.path)),
                    "Document is read-only"
                );
                let path = self.view.path.clone();
                let original = self.view.text.clone();
                let text = value.to_owned();
                // A write may reach the host even if its reply is lost. Re-read
                // status the next time Git opens, preserving recorded turn diffs.
                self.view.clear_git_snapshot();
                self.view.git_revision = 0;
                Box::new(move || match binding.save(&path, &original, &text) {
                    Ok(()) => Ok(Update::Saved(text)),
                    Err(_) if !binding.local_owner => Ok(Update::RemoteRefused),
                    Err(err) => Err(err),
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
                let change = self
                    .view
                    .changes
                    .iter()
                    .find(|c| c.matches_side(&path, action == "unstage"))
                    .cloned();
                // An interrupted index update can still have reached the host.
                // Do not keep an actionable row or a clean claim until it replies.
                if !binding.local_owner {
                    self.view.clear_git_snapshot();
                    self.view.git_revision += 1;
                }
                Box::new(move || {
                    binding
                        .status(&operation, &head, change.as_ref())
                        .map(Update::Git)
                })
            }
            "branches" | "switch_branch" => {
                ensure!(
                    binding.local_owner && !binding.context_only,
                    "Choose a local working folder."
                );
                let switch = if action == "switch_branch" {
                    ensure!(
                        self.view.branches.iter().any(|b| b == value),
                        "Refresh the branch list."
                    );
                    Some((
                        value.to_owned(),
                        self.view.branch.clone(),
                        self.view.head.clone(),
                    ))
                } else {
                    None
                };
                self.view.historical = false;
                Box::new(move || {
                    let (status, names) = binding.branches(switch)?;
                    Ok(Update::Branches(status, names))
                })
            }
            "diff" | "staged" | "turn_diff" => {
                self.view.diff.clear();
                self.view.basis.clear();
                self.view.historical = false;
                let mode = action.to_owned();
                let target = value.to_owned();
                let head = self.view.head.clone();
                Box::new(move || {
                    binding
                        .compare(&mode, &target, &head)
                        .map(Update::Comparison)
                })
            }
            "terminal" => {
                if self.terminal.is_some() {
                    return Ok(());
                }
                Box::new(move || terminal::options(binding.checkout()?).map(Update::Terminal))
            }
            _ => bail!("Unknown workspace action"),
        };
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("workspace".into())
            .spawn(move || {
                let result = job().and_then(|update| {
                    if source.local_owner
                        && matches!(
                            update,
                            Update::Files { .. }
                                | Update::Expanded { .. }
                                | Update::Document(_, Some(_))
                                | Update::Git(_)
                                | Update::Branches(_, _)
                                | Update::Comparison(_)
                        )
                    {
                        source.checkout()?;
                    }
                    Ok(update)
                });
                let _ = tx.send(result);
            })?;
        self.view.switching = action == "switch_branch";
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
            self.revealing = false;
            changed = true;
            match result {
                Ok(Ok(update)) => self.apply(update),
                Ok(Err(error)) => self.view.error = format!("{error:#}"),
                Err(_) => self.view.error = "Workspace operation interrupted".into(),
            }
            self.view.switching = false;
            if let Some(query) = self.search.take() {
                self.dispatch("files", &query);
            }
        }
        if let Some(term) = self.terminal.as_ref().and_then(Shell::controller)
            && (term.exited().is_some() || term.is_closed() || term.backend().is_none())
        {
            if term.backend().is_none() && !term.is_closed() {
                self.view.error = "The terminal could not start in this workspace.".into();
            } else if let Some(code) = term.exited().filter(|&code| code != 0) {
                self.view.error = format!("Shell exited with status {code}.");
            } else {
                self.view.notice = "Terminal exited".into();
            }
            self.terminal = None;
            self.view.terminal_open = false;
            changed = true;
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
                view.tree_truncated = clipped;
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
                view.tree_truncated = clipped;
                view.files.splice(index + 1..index + 1, rows);
                if clipped {
                    view.notice = "Directory listing truncated".into();
                }
            }
            Update::DocumentUnavailable { path, error } => {
                self.approved.remove(&path);
                if view.path == path {
                    view.edit_offer = None;
                    view.editable = false;
                }
                view.error = error;
            }
            Update::Document(doc, highlight) => {
                view.document_revision += 1;
                // Files re-reads the visible tab on return from Git. A click can
                // already be queued for the same preview while that read is in flight.
                let same_preview = view.path == doc.path && view.text == doc.text;
                if highlight.is_some() || !same_preview {
                    view.highlight = highlight;
                }
                view.path = doc.path;
                view.text = doc.text;
                view.image = doc.image;
                view.editable = doc.editable && !view.context_only && !view.draft;
                let previous = view.edit_offer.take().filter(|_| same_preview);
                if view.remote_edit {
                    if !view.editable {
                        self.approved.remove(&view.path);
                    } else if !self.approved.contains(&view.path) {
                        view.editable = false;
                        view.edit_offer =
                            Some(previous.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()));
                    }
                }
                if !view.editable {
                    view.notice = "Read-only preview".into();
                }
            }
            Update::Saved(text) => {
                view.highlight = None;
                view.text = text;
                view.notice = "Saved".into();
            }
            Update::RemoteRefused => {
                self.approved.remove(&view.path);
                view.editable = false;
                view.error = "Save not confirmed. Your edits are still here.".into();
            }
            Update::Revealed => view.notice = "Revealed in Finder".into(),
            Update::Branches(status, names) => {
                if view.switching {
                    view.notice = format!("Switched to {}", status.branch);
                    view.files.clear();
                    view.tree_revision = 0;
                    view.path.clear();
                    view.image.clear();
                    view.text.clear();
                    view.editable = false;
                    view.highlight = None;
                    view.document_revision += 1;
                }
                self.apply(Update::Git(status));
                self.view.branches = names;
            }
            Update::Git(status) => {
                view.branches.clear();
                view.git_revision += 1;
                view.branch = status.branch;
                view.head = status.head;
                view.changes = status.changes;
                view.git_omitted = status.omitted;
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
            Update::Terminal(options) => {
                self.terminal = Some(Shell::new(options));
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
