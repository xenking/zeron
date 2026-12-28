//! Only the operator's local profile can grant a route to another host.
use crate::harness::Profile;
use anyhow::{Context, Result, ensure};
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
    #[serde(default)]
    pub hosts: Vec<Host>,
    pub core: Option<String>,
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
    pub fn key(&self) -> String {
        let route = match &self.profile {
            Profile::ThisMac { socket } | Profile::Local { socket } => {
                format!("local:{}", socket.display())
            }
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
    pub pastes: Vec<crate::harness::pastes::Paste>,
    pub parked_pastes: Vec<crate::harness::pastes::Paste>,
    pub text: String,
    pub files: Vec<PathBuf>,
    pub cwd: String,
    pub skill: Option<String>,
    pub pinned: bool,
    pub mode: String,
    pub parked: String,
    pub uncertain: bool,
}

pub struct Store(PathBuf);

fn owner(m: &fs::Metadata) -> bool {
    m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0
}

fn open_private(path: &Path) -> Result<File> {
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

impl Store {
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
        let mut keys = std::collections::HashSet::new();
        for host in &settings.hosts {
            ensure!(
                !host.name.trim().is_empty() && keys.insert(host.key()),
                "Duplicate or unnamed host in profiles.json"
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
        if !path.try_exists()? {
            return Ok(Draft::default());
        }
        Ok(serde_json::from_reader(open_private(&path)?)?)
    }
    // Retain only a private draft snapshot. User files are never moved or removed.
    pub fn stage(&self, path: &Path, existing: &[PathBuf]) -> Result<PathBuf> {
        const MIB: u64 = 1024 * 1024;
        let name = path.file_name().context("Missing file name")?;
        ensure!(
            name.to_str().is_some() && path.is_absolute(),
            "Invalid file name"
        );
        let mut remaining = 32 * MIB;
        for file in existing {
            remaining = remaining.saturating_sub(open_private(file)?.metadata()?.len());
        }
        let limit = remaining.min(16 * MIB);
        let source = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let info = source.metadata()?;
        ensure!(
            info.is_file() && info.len() <= limit,
            "Choose a regular file within the attachment budget"
        );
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
        ensure!(
            std::io::copy(&mut source.take(limit + 1), &mut output)? == info.len(),
            "Attachment changed"
        );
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
    pub fn save(&self, key: &str, draft: &Draft) -> Result<()> {
        self.replace(key, |tmp| {
            serde_json::to_writer(tmp, draft)?;
            Ok(())
        })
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
        let old = Draft {
            text: "unsent 🦀".into(),
            ..Draft::default()
        };
        store.save("owner", &old)?;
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
    fn drafts_are_private_and_separated_by_host() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path().join("profile"))?;
        let draft = Draft {
            text: "unsent".into(),
            uncertain: true,
            ..Default::default()
        };
        store.save("one:s", &draft)?;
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
        let draft = Draft {
            files: vec![file.clone()],
            ..Default::default()
        };
        store.save("one", &draft)?;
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
