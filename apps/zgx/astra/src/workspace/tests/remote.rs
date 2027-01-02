use super::*;
use jcode_sdk::api::{ErrorCode, SESSION_FILE_REPLACE, SESSION_GIT_HEAD};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

pub(crate) type Store = Arc<Mutex<String>>;
// An unreadable file, distinct from an empty text document.
pub(crate) const UNREADABLE: &str = "\0denied";

pub(crate) fn capabilities() -> Vec<String> {
    ["session_files", SESSION_FILE_REPLACE, SESSION_GIT_HEAD]
        .map(String::from)
        .to_vec()
}

pub(crate) fn peer(original: &str) -> (JcodeClient, Store) {
    let file = Arc::new(Mutex::new(original.to_owned()));
    (sdk_source_with("remote", Some(file.clone())), file)
}

pub(super) fn respond(file: &Store, request: ApiRequest) -> ApiEvent {
    let mut text = file.lock().unwrap();
    match request {
        ApiRequest::ListDirectory { session_id, .. } => ApiEvent::DirectoryEntries {
            session_id,
            entries: ["remote.rs", "second.rs"]
                .into_iter()
                .map(|path| DirectoryEntry {
                    path: path.into(),
                    is_dir: false,
                })
                .collect(),
            truncated: false,
        },
        ApiRequest::SessionGitHead { session_id } if session_id != "denied" => {
            ApiEvent::SessionGitHead {
                branch: (session_id != "detached").then(|| "feature/remote".into()),
                head: "b".repeat(40),
                session_id: if session_id == "mismatch" {
                    "other".into()
                } else {
                    session_id
                },
            }
        }
        ApiRequest::ReadFile {
            session_id, path, ..
        } if text.as_str() != UNREADABLE => ApiEvent::FileContent {
            session_id,
            path,
            content: text.clone(),
            size: text.len() as u64,
            truncated: false,
        },
        ApiRequest::ReplaceSessionFile {
            session_id,
            path,
            expected_sha256,
            content,
        } if session_id == "session_1"
            && matches!(path.as_str(), "remote.rs" | "second.rs")
            && expected_sha256 == format!("{:x}", Sha256::digest(text.as_bytes())) =>
        {
            if let Some(content) = content {
                *text = content;
            }
            ApiEvent::Ok
        }
        _ => ApiEvent::Error {
            code: ErrorCode::PermissionDenied,
            message: "Denied".into(),
        },
    }
}

#[test]
fn remote_reread_failure_retires_its_offer_and_previous_consent() {
    let mut panel = Workspace::default();
    let (client, file) = peer("preview");
    panel.bind(
        "server",
        "session_1",
        "/tmp/project",
        false,
        Some(client),
        &capabilities(),
    );
    ok(&mut panel, "open", "remote.rs");
    let first = panel.view.edit_offer.clone().unwrap();
    *file.lock().unwrap() = UNREADABLE.into();
    act(&mut panel, "open", "second.rs");
    assert_eq!(panel.view.edit_offer.as_ref(), Some(&first));
    act(&mut panel, "open", "remote.rs");
    assert!(!panel.view.error.is_empty() && panel.view.edit_offer.is_none());
    assert_eq!(panel.view.text, "preview");
    act(&mut panel, "allow_edit", &first);
    assert!(!panel.view.editable);
    *file.lock().unwrap() = "preview".into();
    ok(&mut panel, "open", "remote.rs");
    let fresh = panel.view.edit_offer.clone().unwrap();
    assert_ne!(first, fresh);
    ok(&mut panel, "allow_edit", &fresh);
    *file.lock().unwrap() = UNREADABLE.into();
    act(&mut panel, "open", "remote.rs");
    assert!(!panel.view.editable && panel.view.edit_offer.is_none());
    *file.lock().unwrap() = "preview".into();
    ok(&mut panel, "open", "remote.rs");
    assert!(!panel.view.editable && panel.view.edit_offer.is_some());
    act(&mut panel, "save", "stale write");
    assert_eq!(*file.lock().unwrap(), "preview");
}

#[test]
fn remote_edit_needs_a_fresh_offer_for_this_file_and_attachment() {
    let tmp = tempdir().unwrap();
    let cwd = tmp.path().to_str().unwrap();
    let local = tmp.path().join("remote.rs");
    fs::write(&local, "local").unwrap();
    let mut panel = Workspace::default();
    let (client, file) = peer("server");
    panel.bind(
        "one",
        "session_1",
        cwd,
        false,
        Some(client.clone()),
        &capabilities(),
    );
    ok(&mut panel, "open", "remote.rs");
    let first = panel.view.edit_offer.clone().unwrap();
    ok(&mut panel, "open", "remote.rs");
    assert_eq!(panel.view.edit_offer.as_deref(), Some(first.as_str()));
    *file.lock().unwrap() = "changed on host".into();
    ok(&mut panel, "open", "remote.rs");
    let stale = panel.view.edit_offer.clone().unwrap();
    assert_ne!(first, stale);
    act(&mut panel, "allow_edit", &first);
    assert!(!panel.view.editable);
    *file.lock().unwrap() = "server".into();
    assert!(!panel.view.editable);
    act(&mut panel, "save", "no consent");
    assert!(!panel.view.error.is_empty());
    ok(&mut panel, "open", "second.rs");
    act(&mut panel, "allow_edit", &stale);
    assert!(!panel.view.editable);
    ok(&mut panel, "open", "remote.rs");
    let offer = panel.view.edit_offer.clone().unwrap();
    assert_ne!(offer, stale);
    ok(&mut panel, "allow_edit", &offer);
    assert!(panel.view.editable && panel.view.edit_offer.is_none());
    assert_eq!(*file.lock().unwrap(), "server");
    ok(&mut panel, "save", "updated");
    ok(&mut panel, "open", "second.rs");
    assert!(!panel.view.editable);
    ok(&mut panel, "open", "remote.rs");
    assert!(panel.view.editable);
    ok(&mut panel, "save", "updated again");
    *file.lock().unwrap() = "concurrent update".into();
    act(&mut panel, "save", "do not overwrite");
    assert!(!panel.view.editable && panel.view.error.contains("not confirmed"));
    assert_eq!(panel.view.text, "updated again");
    ok(&mut panel, "open", "remote.rs");
    assert_eq!(panel.view.text, "concurrent update");
    let new_offer = panel.view.edit_offer.clone().unwrap();
    ok(&mut panel, "allow_edit", &new_offer);
    panel.bind(
        "two",
        "session_1",
        cwd,
        false,
        Some(client.clone()),
        &capabilities(),
    );
    ok(&mut panel, "open", "remote.rs");
    assert!(!panel.view.editable);
    act(&mut panel, "allow_edit", &new_offer);
    assert!(!panel.view.editable);
    panel.bind("two", "denied", cwd, false, Some(client), &capabilities());
    ok(&mut panel, "open", "remote.rs");
    assert!(!panel.view.editable && panel.view.edit_offer.is_none());
    assert_eq!(*file.lock().unwrap(), "concurrent update");
    assert_eq!(fs::read_to_string(local).unwrap(), "local");
}

#[test]
fn remote_head_only_uses_a_verified_session_and_never_claims_clean_status() {
    let (client, _) = peer("server");
    let mut panel = Workspace::default();
    panel.bind(
        "server",
        "session_1",
        "/tmp/project",
        false,
        Some(client.clone()),
        &[],
    );
    assert!(panel.remote_head().is_none());
    for id in ["session_1", "detached", "mismatch", "denied"] {
        panel.bind(
            "server",
            id,
            "/tmp/project",
            false,
            Some(client.clone()),
            &capabilities(),
        );
        let overview = panel.remote_head().unwrap()();
        assert_eq!(overview.roots.len(), 1);
        assert!(!overview.git);
        let root = &overview.roots[0];
        let allowed = matches!(id, "session_1" | "detached");
        assert_eq!(root.git, allowed);
        assert_eq!(root.head_only, allowed);
        assert_eq!(root.head.len(), if allowed { 40 } else { 0 });
        assert_eq!(
            root.branch,
            if id == "session_1" {
                "feature/remote"
            } else {
                ""
            }
        );
        let pending = panel.remote_head().unwrap();
        panel.clear();
        assert!(!pending().roots[0].git);
    }
}
