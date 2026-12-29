use super::Event;
use anyhow::{Result, ensure};
use rustix::{
    fs::{AtFlags, Mode, OFlags, mkdirat, openat, renameat, unlinkat},
    io::Errno,
};
use std::{
    fs::{File, Metadata},
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
};

const ACTIVE: &str = "events.jsonl";
const PREVIOUS: &str = "events.1.jsonl";
const LIMIT: u64 = 256 * 1024;

pub(super) struct Storage {
    dir: File,
    path: PathBuf,
    state: File,
}

fn private(info: &Metadata) -> bool {
    info.uid() == rustix::process::geteuid().as_raw() && info.mode() & 0o077 == 0
}

fn file(dir: &File, name: &str) -> Result<File> {
    let file = File::from(openat(
        dir,
        name,
        OFlags::RDWR
            | OFlags::CREATE
            | OFlags::APPEND
            | OFlags::NOFOLLOW
            | OFlags::CLOEXEC
            | OFlags::NONBLOCK,
        Mode::from_raw_mode(0o600),
    )?);
    let info = file.metadata()?;
    ensure!(
        info.is_file() && private(&info) && info.nlink() == 1,
        "Unsafe diagnostic file"
    );
    Ok(file)
}

impl Storage {
    pub(super) fn open(profile: PathBuf) -> Result<Self> {
        ensure!(profile.is_absolute(), "Expected an absolute profile");
        let root = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&profile)?;
        ensure!(private(&root.metadata()?), "Expected a private profile");
        match mkdirat(&root, "diagnostics", Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
        let dir = File::from(openat(
            &root,
            "diagnostics",
            OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        ensure!(private(&dir.metadata()?), "Expected a private directory");
        // One writer per profile, including across concurrent app instances.
        let state = file(&dir, ".state")?;
        state.try_lock()?;
        Ok(Self {
            dir,
            path: profile.join("diagnostics"),
            state,
        })
    }

    pub(super) fn directory(&self) -> Option<PathBuf> {
        let actual = self.path.symlink_metadata().ok()?;
        let pinned = self.dir.metadata().ok()?;
        (actual.is_dir()
            && private(&actual)
            && actual.dev() == pinned.dev()
            && actual.ino() == pinned.ino())
        .then(|| self.path.clone())
    }

    pub(super) fn enabled(&self) -> Result<bool> {
        Ok(self.state.metadata()?.len() == 0)
    }

    pub(super) fn set_enabled(&self, enabled: bool) -> Result<()> {
        self.state.set_len(u64::from(!enabled))?;
        self.state.sync_data()?;
        Ok(())
    }

    pub(super) fn write(&self, event: &Event) -> Result<()> {
        let mut line = serde_json::to_vec(event)?;
        line.push(b'\n');
        let mut out = file(&self.dir, ACTIVE)?;
        let len = out.metadata()?.len();
        ensure!(
            len <= LIMIT && line.len() as u64 <= LIMIT,
            "Invalid diagnostic segment"
        );
        if len + line.len() as u64 > LIMIT {
            renameat(&self.dir, ACTIVE, &self.dir, PREVIOUS)?;
            out = file(&self.dir, ACTIVE)?;
        }
        out.write_all(&line)?;
        Ok(())
    }

    pub(super) fn clear(&self) -> Result<()> {
        for name in [ACTIVE, PREVIOUS] {
            match unlinkat(&self.dir, name, AtFlags::empty()) {
                Ok(()) | Err(Errno::NOENT) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
}
