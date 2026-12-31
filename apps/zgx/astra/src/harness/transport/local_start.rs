//! Only app launch on This Mac and the Start button can start a private API.
use super::*;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    process::{Child, Command as Process, Stdio},
};

#[cfg(test)]
mod tests;

const COMPANION: &str = "/Applications/Jcode.app/Contents/MacOS/jcode";
const UNTRUSTED: &str = "Check the installed Jcode executable.";
const FAILED: &str = "Could not start the local Jcode API.";
const BUSY: &str = "Local Jcode is not ready. Try connecting again.";

#[derive(Clone)]
pub(super) struct Endpoint {
    pub socket: PathBuf,
    pub target: generation::ImmutableTarget,
    pub owner: Option<(u32, (u64, u64))>,
}

// Serialize the final check and startup across tabs and windows. No UI thread
// takes this lock. The child owns only its private API, never the shared daemon.
static STARTED: Mutex<Option<Endpoint>> = Mutex::new(None);

pub(super) fn missing(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

#[cfg(test)]
pub(super) fn fixture_route(socket: &Path) -> bool {
    tests::fixture().is_some_and(|root| root.join("runtime/verified.sock") == socket)
}

fn companion(_base: &Path) -> &'static Path {
    #[cfg(test)]
    if fixture_route(_base) {
        return Path::new("/nonexistent-jcode-fixture");
    }
    Path::new(COMPANION)
}

pub(super) fn endpoint(base: &Path) -> Result<Endpoint> {
    if let Some(active) = STARTED.lock().map_err(|_| FAILED)?.clone() {
        return Ok(active);
    }
    let (socket, target) = bundle_endpoint(base, companion(base))?;
    Ok(Endpoint {
        socket,
        target,
        owner: None,
    })
}

fn eligible(base: &Path) -> bool {
    default_route(base) && std::env::var_os("JCODE_INSTALL_DIR").is_none()
}

fn no_api(base: &Path) -> bool {
    missing(base)
        && (missing(companion(base))
            || bundle_endpoint(base, companion(base)).is_ok_and(|(path, _)| missing(&path)))
}

impl Profile {
    pub(crate) fn is_default_mac_route(&self) -> bool {
        matches!(self, Self::ThisMac { socket } if eligible(socket))
    }

    pub(in crate::harness) fn can_start_jcode(&self) -> bool {
        matches!(self, Self::ThisMac { socket } if eligible(socket) && no_api(socket) &&
            STARTED.lock().is_ok_and(|active| active.is_none()))
    }

    pub(in crate::harness) fn start_jcode(&self, current: impl Fn() -> bool) -> Result {
        let socket = match self {
            Self::ThisMac { socket } if eligible(socket) => socket,
            _ => return Err("Select This Mac to start Jcode.".into()),
        };
        let mut active = STARTED.lock().map_err(|_| FAILED)?;
        // Another client may have started the API since the button appeared.
        if active.is_some() || !no_api(socket) {
            return Ok(());
        }
        let native = api::legacy_socket_path();
        let previous = check_daemon(&native)?;
        let target = installed()?;
        let runtime = socket.parent().ok_or(FAILED)?;
        let meta = runtime.symlink_metadata().map_err(|_| FAILED)?;
        if !meta.is_dir()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o022 != 0
        {
            return Err(FAILED.into());
        }
        let dir = tempfile::Builder::new()
            .prefix("zj-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(runtime)
            .map_err(|_| FAILED)?;
        let path = dir.path().join("api.sock");
        let mut command = bridge_command(&target, &native, &path)?;
        if !current() || !no_api(socket) {
            return Ok(());
        }
        #[cfg(test)]
        let mut child = tests::spawn(&mut command)?;
        #[cfg(not(test))]
        let mut child = command.spawn().map_err(|_| FAILED)?;
        let pid = child.id();
        let ready = wait_ready(&path, &mut child, current).and_then(|inode| {
            // api-bridge may listen even if starting its daemon failed.
            let serving = check_daemon(&native)?.ok_or(BUSY)?;
            if previous.is_some_and(|id| id != serving) {
                return Err(BUSY.into());
            }
            Ok(inode)
        });
        let inode = match ready {
            Ok(inode) => inode,
            Err(error) => {
                // Only the unpublished bridge child belongs to this attempt.
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        *active = Some(Endpoint {
            socket: path,
            target,
            owner: Some((pid, inode)),
        });
        thread::spawn(move || {
            let _ = child.wait();
            if let Ok(mut slot) = STARTED.lock() {
                *slot = None;
            }
            drop(dir);
        });
        Ok(())
    }
}

fn check_daemon(native: &Path) -> Result<Option<(u32, u64)>> {
    if missing(native) {
        return Ok(None);
    }
    let inode = owned_socket(native)?;
    let peer =
        generation::probe_socket_identity(native, Duration::from_millis(500)).map_err(|_| BUSY)?;
    if owned_socket(native)? != inode
        || !matches!(
            generation::assess_reconnect(&peer, Duration::from_secs(30)),
            generation::GenerationVerdict::Ready(_)
        )
    {
        return Err(BUSY.into());
    }
    Ok(Some((peer.pid, peer.generation)))
}

fn installed() -> Result<generation::ImmutableTarget> {
    let launcher = jcode_build_support::launcher_binary_path().map_err(|_| UNTRUSTED)?;
    let paths = [
        launcher,
        PathBuf::from(COMPANION),
        PathBuf::from("/opt/homebrew/bin/jcode"),
        PathBuf::from("/usr/local/bin/jcode"),
    ];
    let path = paths
        .iter()
        .find(|p| !missing(p))
        .ok_or("Install Jcode on this Mac or choose another host.")?;
    trusted_binary(path)
}

fn trusted_binary(path: &Path) -> Result<generation::ImmutableTarget> {
    if !path.is_absolute() {
        return Err(UNTRUSTED.into());
    }
    let target = generation::pin_path(path).map_err(|_| UNTRUSTED)?;
    let file = &target.binary_path;
    let m = fs::symlink_metadata(file).map_err(|_| UNTRUSTED)?;
    if !m.is_file()
        || file.file_name().is_none_or(|name| name != "jcode")
        || (m.uid() != 0 && m.uid() != rustix::process::geteuid().as_raw())
        || m.mode() & 0o6022 != 0
        || m.mode() & 0o111 == 0
    {
        return Err(UNTRUSTED.into());
    }
    // Do not invoke a shell wrapper, even at a standard installation path.
    let mut magic = [0; 4];
    fs::File::open(file)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(|_| UNTRUSTED)?;
    if !matches!(
        u32::from_be_bytes(magic),
        0xcffaedfe | 0xcafebabe | 0xcafebabf
    ) {
        return Err(UNTRUSTED.into());
    }
    Ok(target)
}

fn bridge_command(
    target: &generation::ImmutableTarget,
    native: &Path,
    socket: &Path,
) -> Result<Process> {
    let mut cmd = Process::new(&target.binary_path);
    cmd.env_clear();
    for key in [
        "HOME", "USER", "LOGNAME", "SHELL", "LANG", "LC_ALL", "LC_CTYPE", "TMPDIR", "PATH",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    generation::prepare_launch(&mut cmd, target).map_err(|_| UNTRUSTED)?;
    cmd.env("JCODE_NO_MENUBAR", "1")
        .env("JCODE_NON_INTERACTIVE", "1")
        .env("JCODE_NO_AUTO_UPDATE", "1")
        .env("JCODE_NO_TELEMETRY", "1")
        .args(["--no-update", "--no-selfdev", "--no-serverless", "--socket"])
        .arg(native)
        .args(["api-bridge", "--api-socket"])
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(cmd)
}

fn wait_ready(path: &Path, child: &mut Child, current: impl Fn() -> bool) -> Result<(u64, u64)> {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        if !current() || child.try_wait().map_err(|_| FAILED)?.is_some() {
            return Err(FAILED.into());
        }
        if !missing(path) {
            return owned_socket(path);
        }
        if Instant::now() >= until {
            return Err(BUSY.into());
        }
        thread::sleep(Duration::from_millis(25));
    }
}
