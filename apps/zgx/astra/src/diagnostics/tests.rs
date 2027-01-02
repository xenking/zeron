use super::*;
use std::{
    fs::{self, DirBuilder, Permissions},
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::Path,
};
use tempfile::TempDir;

fn profile() -> (TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("profile");
    DirBuilder::new().mode(0o700).create(&path).unwrap();
    (tmp, path)
}

fn idle(log: &Diagnostics) {
    let start = Instant::now();
    while log.busy() || log.0.stats.pending.load(SeqCst) != 0 {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
}

fn records(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn only_static_codes_are_logged_and_interleaved_repeats_are_summarized() {
    let (_tmp, path) = profile();
    let log = Diagnostics::new(path);
    let weak = log.downgrade();
    let dir = log.directory().unwrap();
    assert!(log.ready() && log.enabled());
    log.event("app", "start", None, 1);
    log.event("token=private", "start", None, 1);
    log.event("voice", "/example/private.wav", None, 1);
    log.event("ssh", "timeout", Some(3), 1);
    log.event("ssh", "timeout", Some(7), 2);
    weak.upgrade().unwrap().event("app", "crash", None, 1);
    log.event("ssh", "timeout", Some(5), 3);
    idle(&log);
    assert_eq!(log.status()["suppressed"], 2);
    drop(log);
    assert!(weak.upgrade().is_none());
    let file = dir.join("events.jsonl");
    for item in [&dir, &file] {
        assert_eq!(item.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    let rows = records(&file);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(rows[0]["code"], "start");
    assert_eq!(rows[2]["code"], "crash");
    assert_eq!(rows[3]["count"], 5);
    assert_eq!(rows[3]["latency_ms"], 7);
    assert_eq!(rows[3]["samples"], 2);
    for row in rows {
        assert_eq!(row.as_object().unwrap().len(), 7);
        assert!(row["ts_ms"].as_u64().unwrap() > 0);
        assert!(allowed(
            row["area"].as_str().unwrap(),
            row["code"].as_str().unwrap()
        ));
    }
}

#[test]
fn switching_off_preserves_all_accepted_samples_but_skips_the_pause() {
    let (_tmp, path) = profile();
    let log = Diagnostics::new(path);
    let file = log.directory().unwrap().join("events.jsonl");
    for n in 1..=10 {
        log.event("ssh", "timeout", Some(n), 1);
    }
    assert!(log.set_enabled(false));
    idle(&log);
    let rows = records(&file);
    assert_eq!(
        rows.iter()
            .map(|r| r["samples"].as_u64().unwrap())
            .sum::<u64>(),
        10
    );
    assert_eq!(rows.last().unwrap()["latency_ms"], 10);
    log.event("ui", "failed", None, 1);
    assert!(log.set_enabled(true));
    idle(&log);
    log.event("ssh", "timeout", Some(1), 1);
    drop(log);
    let after = records(&file);
    assert_eq!(after.len(), rows.len() + 1);
    assert_eq!(after.last().unwrap()["code"], "timeout");
}

#[test]
fn section_names_are_never_taken_from_a_request() {
    for code in ["fleet", "inbox", "work"] {
        assert!(allowed("rig", code));
        assert!(!allowed("ui", code));
    }
    assert!(!allowed("rig", "private-name"));
}

#[test]
fn clear_preserves_opt_out_and_unrelated_files_across_restarts() {
    let (_tmp, path) = profile();
    let log = Diagnostics::new(path.clone());
    let dir = log.directory().unwrap();
    let file = dir.join("events.jsonl");
    for _ in 0..5 {
        log.event("trace", "open", None, 1);
    }
    idle(&log);
    fs::write(dir.join("events.1.jsonl"), b"").unwrap();
    fs::write(dir.join("keep"), b"").unwrap();
    assert!(file.exists());
    assert!(log.clear());
    idle(&log);
    assert_eq!(log.status()["suppressed"], 0);
    assert!(log.set_enabled(false));
    idle(&log);
    assert!(!log.enabled());
    drop(log);
    let log = Diagnostics::new(path.clone());
    assert!(!log.enabled());
    assert!(log.clear());
    idle(&log);
    drop(log);
    let log = Diagnostics::new(path.clone());
    log.event("app", "start", None, 1);
    idle(&log);
    assert!(!log.enabled() && !file.exists() && !dir.join("events.1.jsonl").exists());
    assert!(dir.join("keep").exists());
    assert!(log.set_enabled(true));
    drop(log);
    let log = Diagnostics::new(path);
    assert!(log.enabled());
    log.event("app", "start", None, 1);
    drop(log);
    assert_eq!(records(&file).len(), 1);
}

#[test]
fn rotates_at_the_byte_limit_and_replaces_only_the_previous_segment() {
    let (_tmp, path) = profile();
    let log = Diagnostics::new(path);
    let dir = log.directory().unwrap();
    let active = dir.join("events.jsonl");
    let previous = dir.join("events.1.jsonl");
    for code in ["start", "stop"] {
        let file = fs::File::create(&active).unwrap();
        file.set_permissions(Permissions::from_mode(0o600)).unwrap();
        file.set_len(256 * 1024).unwrap();
        log.event("app", code, None, 1);
        idle(&log);
        assert_eq!(previous.metadata().unwrap().len(), 256 * 1024);
        assert_eq!(records(&active)[0]["code"], code);
    }
    assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
}

#[test]
fn cannot_follow_links_or_lock_another_instances_journal() {
    let (tmp, path) = profile();
    let dir = path.join("diagnostics");
    symlink(tmp.path(), &dir).unwrap();
    assert!(!Diagnostics::new(path.clone()).ready());
    fs::remove_file(&dir).unwrap();
    let log = Diagnostics::new(path.clone());
    assert!(!Diagnostics::new(path.clone()).ready());
    let outside = tmp.path().join("outside");
    fs::write(&outside, b"unchanged").unwrap();
    fs::set_permissions(&outside, Permissions::from_mode(0o600)).unwrap();
    let active = dir.join("events.jsonl");
    symlink(&outside, &active).unwrap();
    log.event("app", "start", None, 1);
    idle(&log);
    assert_eq!(log.status()["error"], true);
    fs::remove_file(&active).unwrap();
    fs::hard_link(&outside, &active).unwrap();
    log.event("app", "stop", None, 1);
    idle(&log);
    assert_eq!(log.status()["dropped"], 2);
    fs::rename(&dir, path.join("moved")).unwrap();
    symlink(tmp.path(), &dir).unwrap();
    assert!(log.directory().is_none());
    assert_eq!(fs::read(outside).unwrap(), b"unchanged");
}

#[test]
fn a_full_queue_always_has_space_for_one_clear() {
    let (sender, rx) = mpsc::sync_channel(CAPACITY + 1);
    let log = Diagnostics(Arc::new(Inner {
        sender: Some(sender),
        stats: Arc::default(),
        worker: None,
        storage: None,
    }));
    log.0.stats.enabled.store(true, SeqCst);
    for _ in 0..CAPACITY + 10 {
        log.event("queue", "update", None, 1);
    }
    assert_eq!(log.status()["dropped"], 10);
    assert!(log.clear());
    assert!(!log.set_enabled(false));
    drop(log);
    assert!(matches!(rx.into_iter().nth(CAPACITY), Some(Work::Clear)));
}
