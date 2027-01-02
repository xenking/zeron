//! Only the operator's local profile can grant a route to another host.
pub(crate) mod catalog;
mod machines;
mod workspace_preferences;
use crate::harness::Profile;
use anyhow::{Context, Result, ensure};
pub(crate) use machines::{Machines, Remote};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(skip)]
    pub machines: Machines,
    #[serde(default)]
    pub hosts: Vec<Host>,
    pub core: Option<String>,
    pub studio: Option<String>,
    #[serde(default)]
    pub seat_routes: Vec<crate::rig::Executor>,
}

#[derive(Deserialize, Clone)]
pub struct Host {
    pub name: String,
    pub profile: Profile,
    pub self_host_id: Option<String>,
}

impl Host {
    pub fn session_scope(&self) -> String {
        crate::harness::session_scope(&self.key(), self.self_host_id.as_deref())
    }
    pub fn key(&self) -> String {
        let route = match &self.profile {
            Profile::ThisMac { socket } | Profile::Local { socket } => {
                format!("local:{}", socket.display())
            }
            Profile::Ssh { alias } => format!("ssh:{alias}"),
            Profile::Iroh { target, .. } => format!("iroh:{target}"),
            Profile::Paired { origin, .. } => format!("paired:{origin}"),
            Profile::Private {
                socket,
                device,
                inode,
            } => format!("private:{}:{device}:{inode}", socket.display()),
        };
        format!("{:x}", Sha256::digest(route.as_bytes()))
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub route: crate::harness::DraftRoute,
    // Compare the last bytes read, including drafts saved by earlier versions.
    #[serde(skip)]
    pub base: Option<[u8; 32]>,
    pub pastes: Vec<crate::harness::pastes::Paste>,
    pub parked_pastes: Vec<crate::harness::pastes::Paste>,
    pub text: String,
    // UTF-8 byte position in the saved text. None means the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret: Option<usize>,
    pub files: Vec<PathBuf>,
    // Only anchored files are sent. Keep a deleted chip available for editor undo.
    pub inline: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parked_files: Vec<PathBuf>,
    pub parked_inline: bool,
    pub cwd: String,
    #[serde(skip_serializing_if = "crate::harness::folders::Context::is_empty")]
    pub context_folders: crate::harness::folders::Context,
    pub skill: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
    #[serde(rename = "pinned", skip_serializing)]
    pub old_pin: bool,
    pub mode: String,
    pub parked: String,
    pub uncertain: bool,
}

pub struct Store(PathBuf);

const MAX_LAYOUT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DRAFT_BYTES: u64 = 64 * 1024 * 1024;

fn owner(m: &fs::Metadata) -> bool {
    m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0
}

pub(crate) fn open_private(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let info = file.metadata()?;
    ensure!(
        info.is_file() && owner(&info),
        "Expected an owner-only file"
    );
    Ok(file)
}

/// Serialize attempts for a single credential across tabs and app instances.
/// The marker is empty until an explicit refusal. It never contains a secret.
pub(crate) fn lock_pairing(path: &Path) -> Result<(File, bool)> {
    ensure!(path.is_absolute(), "Pairing has no private store");
    let marker = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let info = marker.metadata()?;
    ensure!(
        info.is_file() && owner(&info) && info.nlink() == 1,
        "Invalid pairing state"
    );
    marker.lock()?;
    let revoked = marker.metadata()?.len() != 0;
    Ok((marker, revoked))
}

impl Store {
    pub(crate) fn directory(&self) -> PathBuf {
        self.0.clone()
    }

    pub fn open(dir: PathBuf) -> Result<Self> {
        ensure!(
            dir.is_absolute(),
            "Expected an absolute application directory"
        );
        DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let m = dir.symlink_metadata()?;
        ensure!(
            m.is_dir() && owner(&m),
            "Expected a private application directory"
        );
        Ok(Self(dir))
    }
    pub fn settings(&self) -> Result<Settings> {
        let path = self.0.join("profiles.json");
        let mut settings: Settings = if path.try_exists()? {
            serde_json::from_reader(open_private(&path)?.take(256 * 1024))?
        } else {
            Settings::default()
        };
        settings.hosts.insert(
            0,
            Host {
                name: "This Mac".into(),
                profile: Profile::local(),
                self_host_id: None,
            },
        );
        settings.machines = self.machines()?;
        for remote in &settings.machines.profiles {
            settings.hosts.push(remote.host());
        }
        let mut keys = std::collections::HashSet::new();
        for host in &mut settings.hosts {
            if let Profile::Paired {
                origin,
                token,
                revocation,
            } = &mut host.profile
                && let Ok(url) = url::Url::parse(origin)
            {
                let address = url.origin().ascii_serialization();
                let key = Sha256::new()
                    .chain_update(address)
                    .chain_update([0])
                    .chain_update(token.as_bytes())
                    .finalize();
                *revocation = self.0.join(format!("paired-{key:x}.state"));
            }
            if matches!(host.profile, Profile::Ssh { .. }) {
                host.profile.validate_remote().map_err(anyhow::Error::msg)?;
            }
            ensure!(
                !host.name.trim().is_empty() && keys.insert(host.key()),
                "Duplicate or unnamed host in local profiles"
            );
        }
        Ok(settings)
    }
    fn file(&self, key: &str) -> PathBuf {
        self.0
            .join(format!("draft-{:x}.json", Sha256::digest(key.as_bytes())))
    }
    pub fn load(&self, key: &str) -> Result<Draft> {
        let path = self.file(key);
        if matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            return Ok(Draft::default());
        }
        let mut bytes = Vec::new();
        open_private(&path)?
            .take(MAX_DRAFT_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_DRAFT_BYTES,
            "Draft exceeds the local limit"
        );
        let mut draft: Draft = serde_json::from_slice(&bytes)?;
        // Older snapshots used the next-message field for a single pin.
        if std::mem::take(&mut draft.old_pin)
            && let Some(pin) = draft.skill.take()
        {
            draft.pins.push(pin);
        }
        draft.base = Some(Sha256::digest(&bytes).into());
        Ok(draft)
    }
    // Retain only a private draft snapshot. User files are never moved or removed.
    pub fn stage(&self, path: &Path, existing: &[PathBuf]) -> Result<PathBuf> {
        let name = path.file_name().context("Missing file name")?;
        ensure!(
            name.to_str().is_some() && path.is_absolute(),
            "Invalid file name"
        );
        let source = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let info = source.metadata()?;
        self.upload(name, existing, |output, limit| {
            ensure!(
                info.is_file() && info.len() <= limit,
                "Choose a regular file within the attachment budget"
            );
            ensure!(
                std::io::copy(&mut source.take(limit + 1), output)? == info.len(),
                "Attachment changed"
            );
            Ok(())
        })
    }
    pub fn stage_image(
        &self,
        image: &zgx::image::ImageData,
        existing: &[PathBuf],
    ) -> Result<PathBuf> {
        self.upload("Pasted image.png".as_ref(), existing, |output, _| {
            let mut png = png::Encoder::new(output, image.width(), image.height());
            png.set_color(png::ColorType::Rgba);
            png.set_depth(png::BitDepth::Eight);
            png.set_compression(png::Compression::Fast);
            let mut writer = png.write_header()?;
            writer.write_image_data(image.pixels())?;
            writer.finish()?;
            Ok(())
        })
    }
    // A Desktop snapshot supplies bytes only. Neither the attachment label nor
    // a path from the peer may select a local file.
    pub(crate) fn stage_desktop_image(
        &self,
        bytes: &[u8],
        existing: &[PathBuf],
    ) -> Result<PathBuf> {
        let ext = match crate::workspace::image_type(bytes) {
            Some("image/png") => "png",
            Some("image/jpeg") => "jpg",
            Some("image/gif") => "gif",
            Some("image/webp") => "webp",
            _ => anyhow::bail!("Unsupported Desktop image"),
        };
        let name = format!("Desktop image {}.{ext}", existing.len() + 1);
        self.upload(name.as_ref(), existing, |file, limit| {
            ensure!(bytes.len() as u64 <= limit, "Attachment is too large");
            file.write_all(bytes)?;
            Ok(())
        })
    }
    pub(crate) fn stage_reply(
        &self,
        name: &str,
        bytes: &[u8],
        existing: &[PathBuf],
    ) -> Result<PathBuf> {
        ensure!(
            Path::new(name).file_name().and_then(|s| s.to_str()) == Some(name)
                && !name.contains('\\'),
            "Invalid attachment name"
        );
        self.upload(name.as_ref(), existing, |file, limit| {
            ensure!(bytes.len() as u64 <= limit, "Attachment budget exceeded");
            file.write_all(bytes)?;
            Ok(())
        })
    }
    fn upload(
        &self,
        name: &std::ffi::OsStr,
        existing: &[PathBuf],
        write: impl FnOnce(&mut File, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        const MIB: u64 = 1024 * 1024;
        let mut remaining = 32 * MIB;
        for file in existing {
            remaining = remaining.saturating_sub(open_private(file)?.metadata()?.len());
        }
        let limit = remaining.min(16 * MIB);
        let dir = tempfile::Builder::new()
            .prefix("upload-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&self.0)?;
        let staged = dir.path().join(name);
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staged)?;
        write(&mut output, limit)?;
        ensure!(output.metadata()?.len() <= limit, "Attachment is too large");
        output.sync_all()?;
        let _ = dir.keep();
        Ok(staged)
    }
    pub fn discard(&self, file: &Path) {
        let Some(dir) = file.parent() else { return };
        if dir.parent() != Some(self.0.as_path())
            || !dir
                .file_name()
                .is_some_and(|s| s.as_encoded_bytes().starts_with(b"upload-"))
        {
            return;
        }
        if !dir
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && owner(&m))
        {
            return;
        }
        if open_private(file).is_ok() && fs::remove_file(file).is_ok() {
            let _ = fs::remove_dir(dir);
        }
    }
    pub fn save(&self, key: &str, draft: &mut Draft) -> Result<()> {
        let bytes = serde_json::to_vec(&draft)?;
        ensure!(
            bytes.len() as u64 <= MAX_DRAFT_BYTES,
            "Draft exceeds the local limit"
        );
        let fingerprint = Sha256::digest(&bytes).into();
        // Serialize compare-and-rename across windows without blocking the UI.
        // The directory inode is stable even while the draft itself is replaced.
        let dir = File::open(&self.0)?;
        dir.try_lock()?;
        let result = (|| -> Result<()> {
            let current = self.load(key)?.base;
            // Ordinary saves may converge on identical bytes. The pending
            // marker authorizes a send, so only its first writer can claim it.
            ensure!(
                current == draft.base || (!draft.uncertain && current == Some(fingerprint)),
                "Draft changed in another window. Check that chat before sending."
            );
            if current != Some(fingerprint) {
                self.replace(key, |tmp| {
                    tmp.write_all(&bytes)?;
                    Ok(())
                })?;
            }
            draft.base = Some(fingerprint);
            Ok(())
        })();
        // A concurrently spawned child can hold the same open description
        // until exec. Release it explicitly on both success and conflict.
        dir.unlock()?;
        result
    }
    fn replace(&self, key: &str, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(&self.0)?;
        write(tmp.as_file_mut())?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(self.file(key))?;
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    home: PathBuf,
    socket: PathBuf,
    socket_device: u64,
    socket_inode: u64,
}

fn trusted_directory(dir: &Path) -> Result<()> {
    ensure!(
        dir.is_absolute()
            && !dir
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir)),
        "Invalid local directory"
    );
    for ancestor in dir.ancestors() {
        let m = ancestor.symlink_metadata()?;
        ensure!(
            m.is_dir()
                && (m.uid() == 0 || m.uid() == rustix::process::geteuid().as_raw())
                && (m.mode() & 0o022 == 0 || (m.uid() == 0 && m.mode() & 0o1000 != 0)),
            "Untrusted ancestor"
        );
    }
    ensure!(
        owner(&dir.symlink_metadata()?),
        "Expected an owner-only directory"
    );
    Ok(())
}

fn registration(home: &Path, id: &str) -> Result<Option<PathBuf>> {
    if !id.starts_with("session_")
        || id.len() > 200
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Ok(None);
    }
    let registry = home.join("openrig-desktop-routes");
    let file = registry.join(format!("{id}.json"));
    match file.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        result => {
            result?;
        }
    }
    Ok(Some(file))
}

/// A broken, stale or unreadable registration must not fall back to a writable
/// session on the default local daemon. Remote session IDs belong to their host.
pub fn reserved_local_id(home: &Path, profile: &Profile, id: &str) -> bool {
    matches!(profile, Profile::ThisMac { .. } | Profile::Local { .. })
        && !matches!(registration(home, id), Ok(None))
}

/// A seat ID can select an operator-written registration, never a server-supplied path.
pub fn seat_route(home: &Path, id: &str) -> Result<Option<Profile>> {
    let Some(file) = registration(home, id)? else {
        return Ok(None);
    };
    trusted_directory(home)?;
    trusted_directory(file.parent().context("Missing registration directory")?)?;
    let file = open_private(&file)?;
    ensure!(file.metadata()?.len() <= 4096, "Oversized registration");
    let route: Registration = serde_json::from_reader(file.take(4097))?;
    trusted_directory(&route.home)?;
    ensure!(
        route.home.canonicalize()? != home.canonicalize()?,
        "Not an isolated seat"
    );
    let sessions = route.home.join("sessions");
    trusted_directory(&sessions)?;
    open_private(&sessions.join(format!("{id}.json")))?;
    trusted_directory(route.socket.parent().context("Missing socket parent")?)?;
    let socket = route.socket.symlink_metadata()?;
    ensure!(
        socket.file_type().is_socket()
            && owner(&socket)
            && (socket.dev(), socket.ino()) == (route.socket_device, route.socket_inode),
        "Socket identity changed"
    );
    Ok(Some(Profile::Private {
        socket: route.socket,
        device: route.socket_device,
        inode: route.socket_inode,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registered_id_is_reserved_even_if_broken_and_never_applies_to_a_peer() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path();
        let registry = home.join("openrig-desktop-routes");
        fs::create_dir(&registry)?;
        let id = "session_1";
        let local = Profile::Local {
            socket: home.join("test.sock"),
        };
        let remote = Profile::Iroh {
            target: "test".into(),
            relay_urls: vec![],
        };
        assert!(!reserved_local_id(home, &local, id));
        fs::write(registry.join("session_1.json"), "invalid")?;
        assert!(reserved_local_id(home, &local, id));
        assert!(seat_route(home, id).is_err());
        assert!(!reserved_local_id(home, &local, "session_2"));
        assert!(!reserved_local_id(home, &remote, id));
        std::os::unix::fs::symlink("missing", registry.join("session_2.json"))?;
        assert!(reserved_local_id(home, &local, "session_2"));
        Ok(())
    }

    #[test]
    fn interrupted_write_keeps_the_old_draft_and_insecure_settings_are_refused() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path().join("profile"))?;
        let mut old = Draft {
            text: "unsent 🦀".into(),
            ..Draft::default()
        };
        store.save("owner", &mut old)?;
        assert!(
            store
                .replace("owner", |partial| {
                    partial.write_all(b"{\"text\":")?;
                    Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into())
                })
                .is_err()
        );
        assert_eq!(store.load("owner")?.text, old.text);
        assert_eq!(fs::read_dir(&store.0)?.count(), 1);
        let path = store.0.join("profiles.json");
        fs::write(&path, "{}")?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(store.settings().is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        assert_eq!(store.settings()?.hosts.len(), 1);
        fs::rename(&path, store.0.join("real"))?;
        std::os::unix::fs::symlink("real", &path)?;
        assert!(store.settings().is_err());
        Ok(())
    }
    #[test]
    fn stale_window_cannot_clobber_newer_draft_on_disk() -> Result<()> {
        let root = tempfile::tempdir()?;
        let a = Store::open(root.path().join("client"))?;
        let b = Store::open(root.path().join("client"))?;
        let mut one = a.load("host:a")?;
        let mut other = b.load("host:a")?;
        let pending = File::open(&a.0)?;
        pending.try_lock()?;
        assert!(a.save("host:a", &mut one).is_err());
        assert!(!a.file("host:a").exists());
        pending.unlock()?;
        one.text = "first".into();
        a.save("host:a", &mut one)?;
        other.text = "stale".into();
        assert!(b.save("host:a", &mut other).is_err());
        other = b.load("host:a")?;
        one.text = "current".into();
        a.save("host:a", &mut one)?;
        other.text = "preserve both".into();
        assert!(b.save("host:a", &mut other).is_err());
        assert_eq!(b.load("host:a")?.text, "current");
        assert_eq!(other.text, "preserve both");
        Ok(())
    }

    #[test]
    fn drafts_are_private_and_separated_by_host() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path().join("profile"))?;
        let mut draft = Draft {
            text: "unsent".into(),
            uncertain: true,
            ..Default::default()
        };
        store.save("one:s", &mut draft)?;
        assert_eq!(store.load("one:s")?.text, "unsent");
        assert!(store.load("one:s")?.uncertain);
        assert!(store.load("two:s")?.text.is_empty());
        assert!(owner(&store.file("one:s").metadata()?));
        Ok(())
    }
    #[test]
    fn draft_retains_selected_bytes_and_never_removes_originals() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path().join("profile"))?;
        let original = tmp.path().join("data.mp4");
        fs::write(&original, b"original")?;
        let file = store.stage(&original, &[])?;
        let mut draft = Draft {
            files: vec![file.clone()],
            ..Default::default()
        };
        store.save("one", &mut draft)?;
        fs::write(&original, b"changed")?;
        store.discard(&original);
        assert_eq!(fs::read(&original)?, b"changed");
        assert_eq!(fs::read(&store.load("one")?.files[0])?, b"original");
        store.discard(&file);
        assert!(!file.exists());
        Ok(())
    }
    #[test]
    fn untrusted_seat_cannot_supply_a_path() {
        assert!(
            seat_route(Path::new("/"), "session_../../other")
                .unwrap()
                .is_none()
        );
    }
}

impl Store {
    // Only initial opens may move malformed JSON aside. Normal saves must
    // still compare against the exact snapshot, even after a failed read.
    fn reopen<T: Default>(
        &self,
        path: PathBuf,
        read: impl Fn() -> Result<T>,
        label: &str,
        notice: &mut String,
    ) -> T {
        if let Ok(value) = read() {
            return value;
        }
        let mut recover = || -> Result<T> {
            let dir = File::open(&self.0)?;
            dir.try_lock()?;
            // Another window might have repaired the file before the lock.
            match read() {
                Ok(value) => Ok(value),
                Err(e)
                    if e.downcast_ref::<serde_json::Error>()
                        .is_some_and(|e| !e.is_io()) =>
                {
                    let backup =
                        path.with_extension(format!("damaged-{}.json", uuid::Uuid::new_v4()));
                    fs::rename(&path, backup)?;
                    *notice = format!(
                        "Could not restore {label}. The original is saved in the private profile."
                    );
                    Ok(T::default())
                }
                Err(e) => Err(e),
            }
        };
        recover().unwrap_or_else(|_| {
            *notice = format!("Cannot open {label}. The original file is unchanged. Check the profile before saving.");
            T::default()
        })
    }

    pub(crate) fn reopen_draft(&self, key: &str, notice: &mut String) -> Draft {
        self.reopen(self.file(key), || self.load(key), "a draft", notice)
    }

    pub(crate) fn reopen_layout<T: serde::de::DeserializeOwned + Default>(
        &self,
        notice: &mut String,
    ) -> T {
        self.reopen(
            self.0.join("window.json"),
            || self.read_layout(),
            "the window layout",
            notice,
        )
    }

    fn read_layout<T: serde::de::DeserializeOwned + Default>(&self) -> Result<T> {
        let path = self.0.join("window.json");
        if matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            return Ok(T::default());
        }
        let file = open_private(&path)?;
        ensure!(
            file.metadata()?.len() <= MAX_LAYOUT_BYTES,
            "Window layout exceeds the local limit"
        );
        Ok(serde_json::from_reader(std::io::BufReader::new(
            file.take(MAX_LAYOUT_BYTES + 1),
        ))?)
    }
    pub(crate) fn write_layout<T: serde::de::DeserializeOwned + Default + PartialEq + Serialize>(
        &self,
        old: &T,
        next: &T,
    ) -> Result<()> {
        let dir = File::open(&self.0)?;
        dir.try_lock()?;
        let current: T = self.read_layout()?;
        if &current != next {
            ensure!(&current == old, "Another window changed this layout");
            let mut tmp = tempfile::NamedTempFile::new_in(&self.0)?;
            {
                let mut buf = std::io::BufWriter::new(&mut tmp);
                serde_json::to_writer(&mut buf, next)?;
                std::io::Write::flush(&mut buf)?;
            }
            ensure!(
                tmp.as_file().metadata()?.len() <= MAX_LAYOUT_BYTES,
                "Window layout exceeds the local limit"
            );
            tmp.as_file().sync_all()?;
            tmp.persist(self.0.join("window.json"))?;
        }
        dir.unlock()?;
        Ok(())
    }
}
