use std::{
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use jcode_sdk::{
    ApiEvent, ApiRequest,
    api::{
        DirectoryEntry, FileReferenceKind, FileReferencePreview as Preview,
        FileReferenceResolution as Resolution,
    },
};
use rustix::fs::{AtFlags, Mode, OFlags, openat, renameat, unlinkat};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{Binding, relative};

const MAX_ROWS: usize = 500;
const MAX_TEXT: usize = 1 << 20;
pub(crate) const MAX_IMAGE: usize = 8 << 20;

impl super::Workspace {
    // Preview links and Markdown images only within this attachment. Never
    // switch the active editor, probe writability or start a new connection.
    fn chat_binding(&self, path: &str) -> Option<std::sync::Arc<Binding>> {
        let binding = self.binding.as_ref()?.clone();
        let file = Path::new(path);
        if self.view.draft
            || binding.context_only
            || binding.current().is_err()
            || !file.is_absolute()
            || path.len() > 4096
            || path.contains(['\\', '?', '#'])
            || path.contains("//")
            || path.chars().any(char::is_control)
            || path.split('/').any(|part| matches!(part, "." | ".."))
            || relative(&binding.cwd, path).is_err()
        {
            return None;
        }
        Some(binding)
    }

    // The transcript uses the same list to route formats its preview can't
    // display. The native side always checks the resolved target again.
    pub(crate) const CHAT_DOCUMENT_TYPES: &'static str = "mp4 mov m4v mkv webm avi mpeg mpg mp3 m4a wav flac aiff aac ogg opus \
         heic avif tiff bmp pdf rtf docx xlsx pptx pages numbers key odt ods odp";

    pub(crate) fn chat_document(
        &self,
        path: &str,
        reveal: bool,
    ) -> Option<impl FnOnce() -> Result<(), &'static str> + Send + use<>> {
        let binding = self.binding.as_ref()?.clone();
        if self.view.draft
            || !binding.local_owner
            || binding.context_only
            || binding.current().is_err()
        {
            return None;
        }
        let path = path.to_owned();
        Some(move || {
            const INVALID: &str = "File unavailable in this session";
            let root = binding.owner_root().map_err(|_| INVALID)?;
            let mut command =
                document_command(&path, &root, std::env::home_dir().as_deref(), reveal)?;
            binding.current().map_err(|_| INVALID)?;
            if command.status().is_ok_and(|exit| exit.success()) {
                Ok(())
            } else if reveal {
                Err("Finder could not show this file")
            } else {
                Err("No application could open this file")
            }
        })
    }

    pub(crate) fn chat_text(
        &self,
        path: &str,
    ) -> Option<impl FnOnce() -> Option<String> + Send + use<>> {
        let binding = self.chat_binding(path)?;
        let path = path.to_owned();
        Some(move || {
            let bytes = binding.read_chat_file(&path, None).ok()?;
            binding.current().ok()?;
            if bytes.len() > MAX_TEXT || bytes.contains(&0) {
                return None;
            }
            String::from_utf8(bytes).ok()
        })
    }

    pub(crate) fn chat_image(
        &self,
        path: &str,
    ) -> Option<impl FnOnce() -> Option<Vec<u8>> + Send + use<>> {
        let binding = self.chat_binding(path)?;
        let mime = match Path::new(path)
            .extension()?
            .to_str()?
            .to_ascii_lowercase()
            .as_str()
        {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => return None,
        };
        let path = path.to_owned();
        Some(move || {
            let bytes = binding.read_chat_file(&path, Some(mime)).ok()?;
            binding.current().ok()?;
            (bytes.len() <= MAX_IMAGE && image_type(&bytes) == Some(mime)).then_some(bytes)
        })
    }
}

// Resolve only on a verified local session and only after a user gesture.
// A link may name an exported document outside the project (e.g. Downloads).
fn document_command(
    path: &str,
    root: &Path,
    home: Option<&Path>,
    reveal: bool,
) -> Result<Command, &'static str> {
    const INVALID: &str = "This file cannot be opened safely";
    if path.is_empty()
        || path.len() > 4096
        || path.chars().any(char::is_control)
        || path.contains(['\\', '?', '#', ':'])
        || path.contains("//")
        || path.split('/').any(|part| matches!(part, "." | ".."))
    {
        return Err(INVALID);
    }
    let (base, leaf) = if let Some(rest) = path.strip_prefix("~/") {
        (home.ok_or(INVALID)?, rest)
    } else if let Some(rest) = path.strip_prefix('/') {
        (Path::new("/"), rest)
    } else {
        (root, path)
    };
    let file = base.join(leaf);
    let meta = file
        .symlink_metadata()
        .map_err(|_| "File not found or unavailable")?;
    if !meta.is_file() || !file.is_absolute() {
        return Err(INVALID);
    }
    let target = file.canonicalize().map_err(|_| INVALID)?;
    if !target.starts_with(base.canonicalize().map_err(|_| INVALID)?) {
        return Err(INVALID);
    }
    // LaunchServices receives exactly one absolute file operand. No shell,
    // command text, URL handler or app name comes from the transcript.
    let mut command = Command::new("/usr/bin/open");
    if reveal {
        command.arg("-R");
    } else {
        const PREVIEW_TYPES: &str = "png jpg jpeg gif webp txt md csv tsv json log";
        let extension = target
            .extension()
            .and_then(|e| e.to_str())
            .ok_or(INVALID)?
            .to_ascii_lowercase();
        if meta.mode() & 0o111 != 0
            || !super::Workspace::CHAT_DOCUMENT_TYPES
                .split_ascii_whitespace()
                .chain(PREVIEW_TYPES.split_ascii_whitespace())
                .any(|ext| ext == extension)
        {
            return Err(INVALID);
        }
    }
    command.arg(target);
    Ok(command)
}

#[derive(Serialize)]
pub struct FileRow {
    pub path: String,
    pub label: String,
    pub depth: usize,
    pub dir: bool,
    pub expanded: bool,
}

#[derive(Default)]
pub(super) struct Document {
    pub path: String,
    pub text: String,
    pub image: String,
    pub editable: bool,
}

impl Binding {
    fn read_chat_file(&self, path: &str, mime: Option<&str>) -> Result<Vec<u8>> {
        if self.local_owner {
            ensure!(self.cwd.symlink_metadata()?.is_dir(), "Linked workspace");
            let checkout = self.checkout()?;
            let (parent, leaf) = parent_of(&checkout.directory, relative(&self.cwd, path)?)?;
            let file = open_file(&parent, leaf, false)?;
            ensure!(file.metadata()?.nlink() == 1, "Linked file");
            let bytes = read_limited(file, if mime.is_some() { MAX_IMAGE } else { MAX_TEXT })?;
            self.checkout()?;
            return Ok(bytes);
        }
        if !self.remote_refs && mime.is_none() {
            return self
                .read_session_text(relative(&self.cwd, path)?)
                .map(String::into_bytes);
        }
        ensure!(self.remote_refs, "No remote image preview");
        let client = self.remote()?;
        let expected = if mime.is_some() {
            FileReferenceKind::Image
        } else {
            FileReferenceKind::Text
        };
        // The SDK can also resolve a previously touched file outside the
        // checkout. Require the exact absolute path, including after symlinks.
        let found = client.resolve_file_references(&self.session, vec![path.into()])?;
        ensure!(
            matches!(found.as_slice(), [Resolution::Found {
            path: resolved, kind, line: None,
        }] if resolved == path && *kind == expected),
            "Unresolved workspace file"
        );
        self.current()?;
        match (
            mime,
            client.open_file_reference(&self.session, path.into())?,
        ) {
            (None, Preview::Text { content }) => Ok(content.into_bytes()),
            (Some(mime), Preview::Image { media_type, data }) => {
                ensure!(
                    media_type == mime && data.len() <= MAX_IMAGE.div_ceil(3) * 4,
                    "Invalid image"
                );
                Ok(STANDARD.decode(data)?)
            }
            _ => bail!("Unexpected file type"),
        }
    }

    pub(super) fn files(&self, query: &str) -> Result<(Vec<FileRow>, bool)> {
        if query.is_empty() {
            return self.directory("", 0);
        }
        let mut paths = if self.local_owner {
            let root = self.owner_root()?;
            let needle = query.to_lowercase();
            ignore::WalkBuilder::new(&root)
                .hidden(false)
                .filter_entry(|e| e.file_name() != ".git")
                .build()
                .take_while(|_| self.current().is_ok())
                .take(100_000)
                .flatten()
                .filter(|e| e.file_type().is_some_and(|ty| ty.is_file()))
                .filter_map(|e| {
                    e.path()
                        .strip_prefix(&root)
                        .ok()?
                        .to_str()
                        .map(str::to_owned)
                })
                .filter(|path| path.to_lowercase().contains(&needle))
                .take(MAX_ROWS)
                .collect::<Vec<_>>()
        } else {
            let client = self.remote()?;
            ensure!(self.remote_files, "Server does not support file search");
            let event = client
                .request(ApiRequest::FindFiles {
                    session_id: self.session.clone(),
                    query: query.into(),
                    limit: Some(MAX_ROWS as u32),
                })?
                .event;
            match event {
                ApiEvent::Files { session_id, paths } if session_id == self.session => paths,
                ApiEvent::Error { message, .. } => bail!("{message}"),
                _ => bail!("Mismatched file search response"),
            }
        };
        paths.sort_unstable();
        let clipped = paths.len() >= MAX_ROWS;
        let rows = paths
            .into_iter()
            .take(MAX_ROWS)
            .filter(|p| relative(&self.cwd, p).is_ok())
            .map(|path| FileRow {
                label: path.clone(),
                path,
                depth: 0,
                dir: false,
                expanded: false,
            })
            .collect();
        Ok((rows, clipped))
    }

    fn list(&self, dir: &str) -> Result<(Vec<DirectoryEntry>, bool)> {
        let (mut entries, truncated) = if self.local_owner {
            let root = self.owner_root()?;
            let path = root.join(dir).canonicalize()?;
            ensure!(path.starts_with(&root), "Folder outside workspace");
            let mut entries = Vec::new();
            for entry in fs::read_dir(&path)? {
                let entry = entry?;
                let ty = entry.file_type()?;
                if !ty.is_dir() && !ty.is_file() {
                    continue;
                }
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                let path = if dir.is_empty() {
                    name
                } else {
                    format!("{dir}/{name}")
                };
                entries.push(DirectoryEntry {
                    path,
                    is_dir: ty.is_dir(),
                });
                if entries.len() > MAX_ROWS {
                    break;
                }
            }
            (entries, false)
        } else {
            let client = self.remote()?;
            ensure!(
                self.remote_files,
                "Server does not support directory listings"
            );
            let event = client
                .request(ApiRequest::ListDirectory {
                    session_id: self.session.clone(),
                    path: dir.into(),
                })?
                .event;
            match event {
                ApiEvent::DirectoryEntries {
                    session_id,
                    entries,
                    truncated,
                } if session_id == self.session => (entries, truncated),
                ApiEvent::Error { message, .. } => bail!("{message}"),
                _ => bail!("Mismatched directory response"),
            }
        };
        let clipped = truncated || entries.len() > MAX_ROWS;
        entries.truncate(MAX_ROWS);
        entries.retain(|e| {
            relative(&self.cwd, &e.path).is_ok()
                && Path::new(&e.path).parent() == Some(Path::new(dir))
        });
        entries.sort_unstable_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.path.cmp(&b.path)));
        Ok((entries, clipped))
    }

    pub(super) fn directory(&self, dir: &str, depth: usize) -> Result<(Vec<FileRow>, bool)> {
        let (entries, clipped) = self.list(dir)?;
        let mut rows = Vec::new();
        // Bound work in large repositories. Remote listings require round trips,
        // so compress only the branch selected by the user there.
        let mut budget = if self.local_owner {
            64
        } else if entries.len() == 1 {
            8
        } else {
            0
        };
        for entry in entries {
            let mut path = entry.path;
            while entry.is_dir && budget > 0 {
                budget -= 1;
                let Ok((mut children, false)) = self.list(&path) else {
                    break;
                };
                if children.len() != 1 || !children[0].is_dir {
                    break;
                }
                path = children.remove(0).path;
            }
            let label = Path::new(&path)
                .strip_prefix(dir)?
                .to_string_lossy()
                .into_owned();
            rows.push(FileRow {
                path,
                label,
                depth,
                dir: entry.is_dir,
                expanded: false,
            });
        }
        Ok((rows, clipped))
    }

    fn read_session_text(&self, path: &str) -> Result<String> {
        ensure!(
            self.remote_files,
            "File previews unavailable on this server"
        );
        let event = self
            .remote()?
            .request(ApiRequest::ReadFile {
                session_id: self.session.clone(),
                path: path.into(),
                max_bytes: Some(MAX_TEXT as u64),
            })?
            .event;
        match event {
            ApiEvent::FileContent {
                session_id,
                path: returned,
                content,
                truncated,
                ..
            } if session_id == self.session && returned == path => {
                ensure!(!truncated && content.len() <= MAX_TEXT, "File too large");
                Ok(content)
            }
            ApiEvent::Error { message, .. } => bail!("{message}"),
            _ => bail!("Mismatched file preview response"),
        }
    }

    pub(super) fn open(&self, value: &str) -> Result<Document> {
        let path = relative(&self.cwd, value)?;
        let mut doc = Document {
            path: path.into(),
            ..Default::default()
        };
        if self.local_owner {
            let (parent, leaf) = parent_of(&self.checkout()?.directory, path)?;
            let file = open_file(&parent, leaf, false)?;
            let meta = file.metadata()?;
            let bytes = read_limited(file, MAX_IMAGE)?;
            if let Some(mime) = image_type(&bytes) {
                doc.image = format!("data:{mime};base64,{}", STANDARD.encode(bytes));
            } else {
                ensure!(
                    bytes.len() <= MAX_TEXT && !bytes.contains(&0),
                    "Not a small text file"
                );
                doc.text = String::from_utf8(bytes).context("Expected UTF-8 text")?;
                doc.editable = !self.context_only
                    && !self.session.is_empty()
                    && meta.nlink() == 1
                    && !meta.permissions().readonly()
                    && open_file(&parent, leaf, true).is_ok();
            }
            return Ok(doc);
        }
        let client = self.remote()?;
        if self.remote_refs {
            let mut resolutions =
                client.resolve_file_references(&self.session, vec![value.into()])?;
            let Some(Resolution::Found { path: resolved, .. }) = resolutions.pop() else {
                bail!("Missing or ambiguous file on session host");
            };
            ensure!(
                resolutions.is_empty() && relative(&self.cwd, &resolved)? == path,
                "The host resolved a different workspace path."
            );
            match client.open_file_reference(&self.session, resolved)? {
                Preview::Text { content } => {
                    ensure!(
                        content.len() <= MAX_TEXT && !content.contains('\0'),
                        "Not a small text file"
                    );
                    doc.text = content;
                }
                Preview::Image { media_type, data } => {
                    ensure!(data.len() <= MAX_IMAGE * 4 / 3 + 4, "Image too large");
                    let bytes = STANDARD.decode(&data)?;
                    ensure!(image_type(&bytes) == Some(&media_type), "Unsupported image");
                    doc.image = format!("data:{media_type};base64,{data}");
                }
                Preview::Directory { .. } => bail!("Open the folder from Files"),
            }
        } else {
            doc.text = self.read_session_text(path)?;
        }
        if self.remote_edit && doc.image.is_empty() && !doc.text.contains('\0') {
            let digest = format!("{:x}", Sha256::digest(doc.text.as_bytes()));
            doc.editable = client
                .replace_session_file(&self.session, path, &digest, None)
                .is_ok();
        }
        self.current()?;
        Ok(doc)
    }

    pub(super) fn reveal(&self, path: &str) -> Result<()> {
        let root = self.owner_root()?;
        let target = root.join(relative(&self.cwd, path)?).canonicalize()?;
        ensure!(target.starts_with(root), "Path outside workspace");
        self.checkout()?;
        ensure!(
            Command::new("/usr/bin/open")
                .arg("-R")
                .arg(target)
                .status()?
                .success(),
            "Finder could not reveal this path"
        );
        Ok(())
    }

    pub(super) fn save(&self, path: &str, original: &str, text: &str) -> Result<()> {
        ensure!(!self.context_only, "Context folders are read-only");
        ensure!(
            text.len() <= MAX_TEXT && !text.contains('\0'),
            "Invalid text or file too large"
        );
        let path = relative(&self.cwd, path)?;
        if !self.local_owner {
            ensure!(self.remote_edit, "Document is read-only");
            let digest = format!("{:x}", Sha256::digest(original.as_bytes()));
            self.remote()?.replace_session_file(
                &self.session,
                path,
                &digest,
                Some(text.to_owned()),
            )?;
            return self.current();
        }
        let root = self.checkout()?;
        let (parent, leaf) = parent_of(&root.directory, path)?;
        let before = open_file(&parent, leaf, true)?.metadata()?;
        ensure!(
            before.nlink() == 1 && !before.permissions().readonly(),
            "File is read-only or linked"
        );
        // Both the temporary file and the final rename are relative to the
        // same opened directory, including if its path changes concurrently.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let tmp = format!(
            ".astra-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let fd = openat(
            &parent,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )?;
        let result = (|| {
            let mut file = File::from(fd);
            file.write_all(text.as_bytes())?;
            file.set_permissions(fs::Permissions::from_mode(before.mode() & 0o777))?;
            file.sync_all()?;
            let current = open_file(&parent, leaf, true)?;
            let meta = current.metadata()?;
            ensure!(
                meta.ino() == before.ino()
                    && meta.dev() == before.dev()
                    && meta.mode() == before.mode()
                    && meta.nlink() == 1
                    && read_limited(current, MAX_TEXT)? == original.as_bytes(),
                "File changed on disk. Reopen before saving"
            );
            self.checkout()?;
            renameat(&parent, tmp.as_str(), &parent, leaf)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = unlinkat(&parent, tmp.as_str(), AtFlags::empty());
        }
        result
    }
}

fn parent_of<'a>(root: &File, relative: &'a str) -> Result<(File, &'a Path)> {
    let path = Path::new(relative);
    let mut dir = root.try_clone()?;
    for name in path.parent().context("Missing parent")?.iter() {
        dir = File::from(openat(
            &dir,
            name,
            OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
    }
    Ok((
        dir,
        Path::new(path.file_name().context("Missing file name")?),
    ))
}

fn open_file(parent: &File, leaf: &Path, writable: bool) -> Result<File> {
    let access = if writable {
        OFlags::RDWR
    } else {
        OFlags::RDONLY
    };
    let file = File::from(openat(
        parent,
        leaf,
        access | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )?);
    ensure!(file.metadata()?.is_file(), "Expected a regular file");
    Ok(file)
}

fn read_limited(file: File, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "File too large");
    Ok(bytes)
}

pub(crate) fn image_type(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF8") {
        Some("image/gif")
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

#[test]
fn transcript_document_paths_reject_commands_links_and_foreign_workspaces() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("project");
    fs::create_dir(&root).unwrap();
    fs::create_dir(home.join("Downloads")).unwrap();
    let movie = home.join("Downloads/710 vertical.mp4");
    fs::write(&movie, b"fixture").unwrap();
    let resolve = |path: &str| document_command(path, &root, Some(home), false);
    let expected = movie.canonicalize().unwrap();
    for path in ["~/Downloads/710 vertical.mp4", movie.to_str().unwrap()] {
        let open = resolve(path).unwrap();
        assert_eq!(open.get_program(), "/usr/bin/open");
        assert_eq!(open.get_args().collect::<Vec<_>>(), [expected.as_os_str()]);
        let show = document_command(path, &root, Some(home), true).unwrap();
        assert_eq!(show.get_program(), "/usr/bin/open");
        assert_eq!(
            show.get_args().collect::<Vec<_>>(),
            [std::ffi::OsStr::new("-R"), expected.as_os_str()]
        );
    }
    let literal = root.join("clip ;$HOME & final.mp4");
    fs::write(&literal, b"fixture").unwrap();
    let open = resolve("clip ;$HOME & final.mp4").unwrap();
    assert_eq!(
        open.get_args().collect::<Vec<_>>(),
        [literal.canonicalize().unwrap().as_os_str()]
    );
    symlink(&movie, root.join("link.mp4")).unwrap();
    fs::write(root.join("run.command"), b"fixture").unwrap();
    fs::write(root.join("exec.mp4"), b"fixture").unwrap();
    fs::set_permissions(root.join("exec.mp4"), fs::Permissions::from_mode(0o755)).unwrap();
    for path in [
        "link.mp4",
        "run.command",
        "exec.mp4",
        "../Downloads/710 vertical.mp4",
        "open ~/Downloads/710 vertical.mp4",
        "file:///tmp/movie.mp4",
        "https://example.invalid/a.mp4",
    ] {
        assert!(resolve(path).is_err(), "{path}");
    }
    let mut foreign = super::Workspace::default();
    foreign.bind("remote", "chat", root.to_str().unwrap(), false, None, &[]);
    assert!(foreign.chat_document("movie.mp4", false).is_none());
    assert!(foreign.chat_document("movie.mp4", true).is_none());
}
