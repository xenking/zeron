use super::*;
use std::{
    env,
    io::{BufRead, BufReader},
    os::unix::{fs::symlink, net::UnixListener},
};

// Normal tests cannot start a user's Jcode. The ignored integration test runs
// a disposable copy under the same sandbox as the other real-pair fixtures.
pub(super) fn fixture() -> Option<PathBuf> {
    let root = PathBuf::from(env::var_os("ASTRA_TEST_LOCAL_START")?);
    (root.parent()? == Path::new("/private/tmp")
        && root.file_name()?.to_str()?.starts_with("zj-start-")
        && root.canonicalize().ok()? == root
        && sdk::api_socket_path() == root.join("runtime/verified.sock")
        && api::legacy_socket_path() == root.join("runtime/native.sock")
        && PathBuf::from(env::var_os("JCODE_HOME")?) == root.join("client"))
    .then_some(root)
}

pub(super) fn spawn(command: &mut Process) -> Result<Child> {
    let root = fixture().ok_or("Local startup requires a disposable test runtime.")?;
    if command.get_program() != root.join("bin/jcode").as_os_str() {
        return Err("Unexpected fixture executable.".into());
    }
    let env: HashMap<String, String> =
        serde_json::from_slice(&fs::read(root.join("fixture.json")).map_err(|_| FAILED)?)
            .map_err(|_| FAILED)?;
    Process::new("/usr/bin/sandbox-exec")
        .arg("-f")
        .arg(root.join("sandbox.sb"))
        .arg(command.get_program())
        .args(command.get_args())
        .current_dir(root.join("workspace"))
        .env_clear()
        .envs(env)
        .envs(command.get_envs().filter_map(|(key, value)| {
            key.to_string_lossy()
                .starts_with("JCODE_")
                .then_some((key, value?))
        }))
        .env("JCODE_TEMP_SERVER", "1")
        .env("JCODE_SERVER_OWNER_PID", std::process::id().to_string())
        .env("JCODE_TEMP_SERVER_IDLE_SECS", "15")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| FAILED.into())
}

#[test]
fn installed_launcher_is_pinned_and_only_starts_the_api() {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("jcode");
    fs::write(&binary, [0xcf, 0xfa, 0xed, 0xfe]).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let launcher = dir.path().join("linked jcode");
    symlink(&binary, &launcher).unwrap();
    let target = trusted_binary(&launcher).unwrap();
    let native = dir.path().join("daemon socket");
    let api = dir.path().join("api socket");
    let cmd = bridge_command(&target, &native, &api).unwrap();
    assert_eq!(
        cmd.get_program(),
        binary.canonicalize().unwrap().as_os_str()
    );
    let args: Vec<_> = cmd.get_args().collect();
    assert_eq!(args.len(), 8);
    assert_eq!(
        &args[..4],
        ["--no-update", "--no-selfdev", "--no-serverless", "--socket"]
    );
    assert_eq!(args[4], native.as_os_str());
    assert_eq!(&args[5..7], ["api-bridge", "--api-socket"]);
    assert_eq!(args[7], api.as_os_str());
    assert!(
        cmd.get_envs()
            .all(|(key, _)| !key.to_string_lossy().starts_with("OPENRIG_"))
    );
    fs::write(&binary, b"#!/bin/sh\nexit 0\n").unwrap();
    assert!(bridge_command(&target, &native, &api).is_err());
    assert!(trusted_binary(&launcher).is_err());
    fs::write(&binary, [0xcf, 0xfa, 0xed, 0xfe]).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(trusted_binary(&binary).is_err());
}

#[test]
fn local_start_refuses_other_profiles_and_unknown_daemon_owners() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("daemon.sock");
    assert_eq!(check_daemon(&socket).unwrap(), None);
    for profile in [
        Profile::ThisMac {
            socket: socket.clone(),
        },
        Profile::Local {
            socket: socket.clone(),
        },
        Profile::Private {
            socket: socket.clone(),
            device: 1,
            inode: 1,
        },
        Profile::Ssh {
            alias: "fixture".into(),
        },
        Profile::Iroh {
            target: "fixture".into(),
            relay_urls: vec![],
        },
        Profile::Paired {
            origin: "https://invalid.test".into(),
            token: String::new(),
            revocation: socket.clone(),
        },
    ] {
        assert!(!profile.can_start_jcode());
        assert!(profile.start_jcode(|| true).is_err());
    }
    fs::write(&socket, "untouched").unwrap();
    assert!(!missing(&socket) && check_daemon(&socket).is_err());
    assert_eq!(fs::read_to_string(&socket).unwrap(), "untouched");
    fs::remove_file(&socket).unwrap();
    symlink(dir.path().join("missing"), &socket).unwrap();
    assert!(!missing(&socket) && check_daemon(&socket).is_err());
    fs::remove_file(&socket).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let before = owned_socket(&socket).unwrap();
    let peer = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut ping = String::new();
        BufReader::new(&stream).read_line(&mut ping).unwrap();
        stream.write_all(b"{\"type\":\"pong\",\"id\":1}\n").unwrap();
    });
    assert!(check_daemon(&socket).is_err());
    peer.join().unwrap();
    assert_eq!(owned_socket(&socket).unwrap(), before);
    assert!(check_daemon(&socket).is_err());
    assert_eq!(owned_socket(&socket).unwrap(), before);
}
