//! One local endpoint per window, open only while a session has a grant.
use super::{Reply, Request, refused};
use jcode_sdk::desktop_control::{SESSION_SOCKET_SUFFIX, socket_dir};
use std::{
    fs::{self, DirBuilder, Permissions},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub(super) struct Envelope {
    pub(super) pid: u32,
    pub(super) request: Request,
    pub(super) expiry: Instant,
    pub(super) reply: mpsc::Sender<Reply>,
}

pub(super) struct Endpoint {
    pub(super) messages: mpsc::Receiver<Envelope>,
    path: PathBuf,
    inode: u64,
    done: Arc<AtomicBool>,
}

impl Endpoint {
    pub(super) fn start() -> io::Result<Self> {
        Self::bind(&socket_dir())
    }

    pub(super) fn bind(dir: &Path) -> io::Result<Self> {
        match DirBuilder::new().mode(0o700).create(dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o077 != 0
        {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        let unique = uuid::Uuid::new_v4().simple().to_string();
        let path = dir.join(format!("z-{}{}", &unique[..16], SESSION_SOCKET_SUFFIX));
        let listener = UnixListener::bind(&path)?;
        let (tx, messages) = mpsc::sync_channel(2);
        let done = Arc::new(AtomicBool::new(false));
        let endpoint = Self {
            messages,
            inode: path.symlink_metadata()?.ino(),
            path,
            done: done.clone(),
        };
        fs::set_permissions(&endpoint.path, Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        thread::Builder::new()
            .name("agent-controls".into())
            .spawn(move || {
                while !done.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = serve(stream, &tx);
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(35))
                        }
                        Err(_) => break,
                    }
                }
            })?;
        Ok(endpoint)
    }

    #[cfg(test)]
    pub(super) fn path(&self) -> PathBuf {
        self.path.clone()
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        if self
            .path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket() && m.ino() == self.inode)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn serve(mut socket: UnixStream, tx: &mpsc::SyncSender<Envelope>) -> io::Result<()> {
    use jcode_build_support::runtime_generation::socket_peer_pid;
    let Some(pid) = socket_peer_pid(&socket) else {
        return Ok(());
    };
    // macOS may inherit O_NONBLOCK from the listener. The worker reads one
    // bounded line, which the SDK can send in several separate writes.
    socket.set_nonblocking(false)?;
    let expiry = Instant::now() + Duration::from_millis(1250);
    socket.set_read_timeout(Some(Duration::from_millis(350)))?;
    socket.set_write_timeout(Some(Duration::from_millis(350)))?;
    let mut data = Vec::new();
    BufReader::new(&socket)
        .take(96 * 1024)
        .read_until(b'\n', &mut data)?;
    let valid = data.last() == Some(&b'\n');
    let outcome = match valid
        .then(|| serde_json::from_slice::<Request>(&data).ok())
        .flatten()
    {
        Some(request)
            if request.request.v == jcode_sdk::desktop_control::DESKTOP_CONTROL_VERSION =>
        {
            let (reply, rx) = mpsc::channel();
            if tx
                .try_send(Envelope {
                    pid,
                    request,
                    expiry,
                    reply,
                })
                .is_err()
            {
                refused("The window is busy.")
            } else {
                rx.recv_timeout(expiry.saturating_duration_since(Instant::now()))
                    .unwrap_or_else(|_| refused("The window is not available."))
            }
        }
        _ => refused("Unsupported Desktop request."),
    };
    let mut line = serde_json::to_vec(&outcome)?;
    line.push(b'\n');
    socket.write_all(&line)
}

#[test]
fn fragmented_request_on_a_nonblocking_listener_gets_a_complete_reply() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let path = dir.path().join("desktop.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let mut client = UnixStream::connect(path).unwrap();
    let (server, _) = listener.accept().unwrap();
    // An accepted stream can inherit the listener's nonblocking flag.
    server.set_nonblocking(true).unwrap();
    let (tx, rx) = mpsc::sync_channel(1);
    client.write_all(b"{").unwrap();
    let handle = thread::spawn(move || serve(server, &tx));
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(40)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    let request = Request {
        source_session_id: "fixture".into(),
        request: jcode_sdk::desktop_control::DesktopRequest {
            v: jcode_sdk::desktop_control::DESKTOP_CONTROL_VERSION,
            action: super::Action::List {},
        },
    };
    let payload = serde_json::to_vec(&request).unwrap();
    client.write_all(&payload[1..]).unwrap();
    client.write_all(b"\n").unwrap();
    let envelope = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(envelope.request.source_session_id, "fixture");
    let result = serde_json::json!({"text":"x".repeat(12 * 1024)});
    envelope
        .reply
        .send(Reply::Ok {
            result: result.clone(),
        })
        .unwrap();
    let mut line = String::new();
    BufReader::new(client).read_line(&mut line).unwrap();
    handle.join().unwrap().unwrap();
    assert!(line.ends_with('\n'));
    assert!(
        matches!(serde_json::from_str::<Reply>(&line).unwrap(), Reply::Ok { result: received } if received == result)
    );
}
