use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{PermissionsExt, symlink},
        net::UnixStream,
    },
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use jcode_sdk::{
    ApiEvent, ApiRequest, ConnectOptions, JcodeClient, Transport,
    api::{
        API_VERSION_MAJOR, ClientFrame, DirectoryEntry, FileReferenceKind, FileReferencePreview,
        FileReferenceResolution, ServerFrame, read_frame, write_frame,
    },
};
use tempfile::tempdir;

use super::Workspace;

pub(crate) mod remote;

fn owner(root: &Path) -> Workspace {
    let mut panel = Workspace::default();
    panel.bind("mac", "same-id", root.to_str().unwrap(), true, None, &[]);
    panel
}

fn act(panel: &mut Workspace, name: &str, value: &str) {
    panel.dispatch(name, value);
    wait_for(panel, name);
}

fn wait_for(panel: &mut Workspace, name: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while panel.view.busy {
        assert!(Instant::now() < deadline, "timeout in {name}");
        panel.poll();
        thread::sleep(Duration::from_millis(5));
    }
}

fn ok(panel: &mut Workspace, name: &str, value: &str) {
    act(panel, name, value);
    assert!(panel.view.error.is_empty(), "{name}: {}", panel.view.error);
}

#[test]
fn compact_tree_search_and_atomic_utf8_save_in_selected_checkout() {
    let left = tempdir().unwrap();
    let right = tempdir().unwrap();
    let file = "a/b/c/entry.rs";
    for root in [left.path(), right.path()] {
        fs::create_dir_all(root.join("a/b/c")).unwrap();
        fs::write(root.join(file), "original").unwrap();
        fs::set_permissions(root.join(file), fs::Permissions::from_mode(0o750)).unwrap();
    }
    let mut panel = owner(left.path());
    ok(&mut panel, "files", "");
    assert_eq!(panel.view.files[0].label, "a/b/c");
    ok(&mut panel, "toggle", "a/b/c");
    assert_eq!(panel.view.files[1].depth, 1);
    assert_eq!(panel.view.files[1].path, file);
    ok(&mut panel, "toggle", "a/b/c");
    assert_eq!(panel.view.files.len(), 1);
    ok(&mut panel, "files", "ENTRY");
    assert_eq!(panel.view.files[0].path, file);
    ok(&mut panel, "open", left.path().join(file).to_str().unwrap());
    assert!(panel.view.editable);
    ok(&mut panel, "save", "new 🧭\n");
    assert_eq!(
        fs::read_to_string(left.path().join(file)).unwrap(),
        "new 🧭\n"
    );
    assert_eq!(
        fs::read_to_string(right.path().join(file)).unwrap(),
        "original"
    );
    assert_eq!(
        fs::metadata(left.path().join(file))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o750
    );

    panel.bind(
        "other",
        "same-id",
        right.path().to_str().unwrap(),
        true,
        None,
        &[],
    );
    assert!(panel.view.text.is_empty());
    act(&mut panel, "save", "stale");
    assert!(!panel.view.error.is_empty());
    ok(&mut panel, "open", file);
    assert_eq!(panel.view.text, "original");
}

#[test]
fn last_clean_preview_releases_only_its_own_document_for_sleep() {
    let root = tempdir().unwrap();
    let mut panel = owner(root.path());
    let file = "note.txt";
    fs::write(root.path().join(file), "unchanged").unwrap();
    ok(&mut panel, "open", file);
    let first = u64::from(panel.view.document_revision);
    assert!(panel.in_use());
    panel.close_document("another.txt", first);
    assert_eq!(panel.view.path, file);
    panel.close_document(file, first);
    assert!(!panel.in_use());
    assert!(panel.view.text.is_empty() && !panel.view.editable);

    ok(&mut panel, "open", file);
    let next = u64::from(panel.view.document_revision);
    assert!(next > first);
    panel.close_document(file, first);
    assert_eq!(panel.view.text, "unchanged");
    panel.dispatch("files", "");
    panel.close_document(file, next);
    wait_for(&mut panel, "files");
    assert_eq!(panel.view.path, file);
    panel.view.edit_offer = Some("pending".into());
    panel.close_document(file, next);
    assert_eq!(panel.view.path, file);
    panel.view.edit_offer = None;
    panel.approved.insert(file.into());
    panel.close_document(file, next);
    assert_eq!(panel.view.path, file);
    panel.approved.clear();
    ok(&mut panel, "terminal", "");
    panel.close_document(file, next);
    assert!(panel.view.terminal_open && panel.in_use());
    assert_eq!(panel.view.text, "unchanged");
    ok(&mut panel, "close_terminal", "");
    panel.close_document(file, next);
    assert!(!panel.in_use());
}

#[test]
fn replaced_checkout_does_not_inherit_the_open_file_index_or_terminal() {
    for linked in [false, true] {
        let temp = tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let original = base.join("checkout");
        let moved = base.join("moved");
        let other = base.join("other");
        for root in [&original, &other] {
            fs::create_dir(root).unwrap();
            git(root, &["init", "-b", "fixture"]);
            fs::write(root.join("note"), "same bytes").unwrap();
        }
        let mut panel = owner(&original);
        ok(&mut panel, "open", "note");
        ok(&mut panel, "git", "");
        fs::rename(&original, &moved).unwrap();
        if linked {
            symlink(&other, &original).unwrap();
        } else {
            fs::rename(&other, &original).unwrap();
        }
        for (op, value) in [
            ("save", "wrong checkout"),
            ("stage", "note"),
            ("terminal", ""),
            ("files", ""),
            ("files", "note"),
            ("open", "note"),
            ("diff", "note"),
            ("git", ""),
        ] {
            act(&mut panel, op, value);
            assert!(
                panel.view.error.contains("folder changed"),
                "{op}: {}",
                panel.view.error
            );
        }
        assert_eq!(
            fs::read_to_string(original.join("note")).unwrap(),
            "same bytes"
        );
        assert!(git(&original, &["ls-files"]).is_empty());
        assert_eq!(
            fs::read_to_string(moved.join("note")).unwrap(),
            "same bytes"
        );
        assert!(git(&moved, &["ls-files"]).is_empty());
        assert!(!panel.view.terminal_open && !panel.view.error.is_empty());
        assert_eq!(panel.view.text, "same bytes");
        if !linked {
            panel.bind(
                "mac",
                "same-id",
                original.to_str().unwrap(),
                true,
                None,
                &[],
            );
            ok(&mut panel, "open", "note");
            ok(&mut panel, "save", "new attachment");
            assert_eq!(
                fs::read_to_string(original.join("note")).unwrap(),
                "new attachment"
            );
        }
    }
}

#[test]
fn changed_deleted_linked_and_read_only_documents_remain_intact() {
    let root = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let path = root.path().join("note");
    fs::write(&path, "first").unwrap();
    let mut panel = owner(root.path());
    ok(&mut panel, "open", "note");
    fs::write(&path, "external edit").unwrap();
    act(&mut panel, "save", "overwrite");
    assert!(panel.view.error.contains("changed on disk"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "external edit");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    fs::remove_file(&path).unwrap();
    act(&mut panel, "save", "overwrite");
    assert!(!path.exists());

    let foreign = outside.path().join("note");
    fs::write(&foreign, "first").unwrap();
    symlink(&foreign, &path).unwrap();
    symlink(outside.path(), root.path().join("link")).unwrap();
    act(&mut panel, "save", "overwrite");
    assert!(!panel.view.error.is_empty());
    for value in [
        "note",
        "link/note",
        "../note",
        ".git/config",
        foreign.to_str().unwrap(),
    ] {
        act(&mut panel, "open", value);
        assert!(!panel.view.error.is_empty(), "{value}");
    }
    assert_eq!(fs::read_to_string(&foreign).unwrap(), "first");
    let locked = root.path().join("locked");
    fs::write(&locked, "read-only").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();
    ok(&mut panel, "open", "locked");
    assert!(!panel.view.editable);
    act(&mut panel, "save", "overwrite");
    assert_eq!(fs::read_to_string(locked).unwrap(), "read-only");
}

pub(crate) fn png_data(red: u8) -> Vec<u8> {
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, 1, 1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[red, 0, 0, 255]).unwrap();
    writer.finish().unwrap();
    data
}

#[test]
fn image_preview_is_bound_to_session_and_never_editable() {
    let root = tempdir().unwrap();
    fs::write(root.path().join("sample.png"), png_data(30)).unwrap();
    let mut panel = owner(root.path());
    ok(&mut panel, "open", "sample.png");
    assert!(panel.view.image.starts_with("data:image/png;base64,"));
    assert!(!panel.view.editable);
    panel.clear();
    assert!(panel.view.image.is_empty());
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let result = Command::new("/usr/bin/git")
        .current_dir(dir)
        .env_clear()
        .env("PATH", "/bin:/usr/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().into()
}

#[test]
fn stage_modify_delete_conflict_keeps_the_resolved_worktree() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-b", "fixture"]);
    git(root, &["commit", "--allow-empty", "-m", "deleted"]);
    let file = root.join("note.txt");
    for contents in ["base", "ours"] {
        fs::write(&file, contents).unwrap();
        git(root, &["add", "note.txt"]);
        git(root, &["commit", "-m", contents]);
    }
    git(root, &["read-tree", "-i", "-m", "HEAD~", "HEAD", "HEAD~2"]);
    assert_eq!(git(root, &["status", "--porcelain"]), "UD note.txt");
    fs::write(&file, "resolved").unwrap();
    let mut panel = owner(root);
    ok(&mut panel, "git", "");
    ok(&mut panel, "stage", "note.txt");
    assert_eq!(git(root, &["show", ":note.txt"]), "resolved");
    assert_eq!(fs::read_to_string(file).unwrap(), "resolved");
}

#[test]
fn stage_preserves_git_line_ending_policy() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-b", "fixture"]);
    git(root, &["commit", "--allow-empty", "-m", "base"]);
    let mut panel = owner(root);
    for (name, mode) in [("normalize", "input"), ("keep", "false")] {
        git(root, &["config", "core.autocrlf", mode]);
        fs::write(root.join(name), "sample\r\nline two\r\n").unwrap();
        git(root, &["add", "--", name]);
        let index_name = format!(":{name}");
        let expected = git(root, &["rev-parse", &index_name]);
        git(root, &["restore", "--staged", "--", name]);
        ok(&mut panel, "git", "");
        ok(&mut panel, "stage", name);
        assert_eq!(git(root, &["rev-parse", &index_name]), expected, "{mode}");
    }
}

#[test]
fn stage_checks_per_checkout_attributes_and_status_never_launches_a_filter() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-b", "fixture"]);
    fs::write(root.join("report.txt"), "first\n").unwrap();
    git(root, &["add", "report.txt"]);
    git(root, &["commit", "-m", "initial"]);
    fs::write(root.join("report.txt"), "updated content\n").unwrap();
    fs::write(
        root.join(".git/info/attributes"),
        "report.txt filter=fixture\n",
    )
    .unwrap();
    git(
        root,
        &["config", "filter.fixture.clean", "touch filter-ran; cat"],
    );
    let mut panel = owner(root);
    ok(&mut panel, "git", "");
    ok(&mut panel, "diff", "report.txt");
    assert!(panel.view.diff.contains("updated content"));
    act(&mut panel, "stage", "report.txt");
    assert!(
        panel.view.error.contains("Git filter"),
        "{}",
        panel.view.error
    );
    assert!(!root.join("filter-ran").exists());
    assert_eq!(git(root, &["show", ":report.txt"]), "first");
    fs::remove_file(root.join(".git/info/attributes")).unwrap();
    fs::write(root.join("local.rules"), "report.txt filter=fixture\n").unwrap();
    git(root, &["config", "core.attributesFile", "local.rules"]);
    ok(&mut panel, "git", "");
    act(&mut panel, "stage", "report.txt");
    assert!(
        panel.view.error.contains("Custom Git attributes"),
        "{}",
        panel.view.error
    );
    assert_eq!(git(root, &["show", ":report.txt"]), "first");
    git(root, &["config", "--unset", "core.attributesFile"]);
    fs::write(root.join(".git/info/attributes"), "report.txt -filter\n").unwrap();
    ok(&mut panel, "git", "");
    ok(&mut panel, "stage", "report.txt");
    assert_eq!(git(root, &["show", ":report.txt"]), "updated content");
    fs::write(
        root.join(".git/info/attributes"),
        "report.txt filter=fixture\n",
    )
    .unwrap();
    fs::remove_file(root.join("report.txt")).unwrap();
    ok(&mut panel, "git", "");
    ok(&mut panel, "stage", "report.txt");
    assert_eq!(
        git(root, &["diff", "--cached", "--name-status"]),
        "D\treport.txt"
    );
    assert!(!root.join("filter-ran").exists());
}

#[test]
fn git_literal_actions_staged_untracked_rename_and_immutable_turn_base() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-b", "fixture"]);
    fs::write(root.join("old.txt"), "first\n").unwrap();
    fs::write(root.join("kept.txt"), "initial\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "first"]);
    let first = git(root, &["rev-parse", "HEAD"]);
    git(root, &["mv", "old.txt", "moved name.txt"]);
    fs::write(root.join("kept.txt"), "second\n").unwrap();
    fs::write(root.join("*.txt"), "literal\n").unwrap();
    let mut panel = owner(root);
    ok(&mut panel, "git", "");
    assert_eq!(panel.view.head, first);
    assert_eq!(panel.view.branch, "fixture");
    assert_eq!(panel.view.changes.len(), 3);
    assert!(
        panel
            .view
            .changes
            .iter()
            .any(|c| c.staged && c.old_path == "old.txt")
    );
    ok(&mut panel, "staged", "moved name.txt");
    assert!(panel.view.diff.contains("rename from old.txt"));
    ok(&mut panel, "diff", "*.txt");
    assert!(panel.view.diff.contains("+literal"));
    ok(&mut panel, "stage", "*.txt");
    assert!(
        panel
            .view
            .changes
            .iter()
            .any(|c| c.path == "kept.txt" && !c.staged)
    );
    ok(&mut panel, "unstage", "*.txt");
    ok(&mut panel, "diff", "kept.txt");
    assert!(panel.view.diff.contains("+second"));
    ok(&mut panel, "stage", "kept.txt");
    ok(&mut panel, "staged", "kept.txt");
    assert!(panel.view.basis.contains(&first));
    git(root, &["commit", "-m", "second"]);
    let second = git(root, &["rev-parse", "HEAD"]);
    fs::write(root.join("kept.txt"), "later, unrelated\n").unwrap();
    let target = serde_json::json!({"turn":"T1","base":first,"head":second});
    ok(&mut panel, "turn_diff", &target.to_string());
    assert!(panel.view.diff.contains("+second"));
    assert!(!panel.view.diff.contains("unrelated"));
    assert!(panel.view.basis.contains("T1"));
    act(&mut panel, "turn_diff", "T2");
    assert!(panel.view.error.contains("historical"));
    assert!(panel.view.diff.is_empty());
    assert!(panel.view.basis.is_empty());
}

#[test]
fn git_separates_recreated_paths_and_reloads_after_an_editor_save() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-b", "fixture"]);
    fs::write(root.join("same.rs"), "first\n").unwrap();
    git(root, &["add", "same.rs"]);
    git(root, &["commit", "-m", "first"]);
    git(root, &["rm", "--cached", "same.rs"]);
    fs::write(root.join("same.rs"), "second\n").unwrap();

    let mut panel = owner(root);
    ok(&mut panel, "git", "");
    assert_eq!(panel.view.changes.len(), 2);
    ok(&mut panel, "staged", "same.rs");
    assert!(panel.view.diff.contains("-first"));
    ok(&mut panel, "diff", "same.rs");
    assert!(panel.view.diff.contains("+second"));
    ok(&mut panel, "stage", "same.rs");
    assert_eq!(git(root, &["show", ":same.rs"]), "second");
    ok(&mut panel, "unstage", "same.rs");
    ok(&mut panel, "diff", "same.rs");
    ok(&mut panel, "open", "same.rs");
    ok(&mut panel, "save", "third\n");
    assert_eq!(panel.view.git_revision, 0);
    assert!(panel.view.changes.is_empty() && panel.view.head.is_empty());
    assert!(panel.view.diff.is_empty() && panel.view.basis.is_empty());
    ok(&mut panel, "git", "");
    ok(&mut panel, "diff", "same.rs");
    assert!(panel.view.diff.contains("+third"));
}

#[test]
fn two_checkouts_keep_same_relative_paths_index_diffs_and_ptys_isolated() {
    let left = tempdir().unwrap();
    let right = tempdir().unwrap();
    let workspaces = [
        ("left", left.path(), "first checkout"),
        ("right", right.path(), "second checkout"),
    ];
    for (name, root, marker) in workspaces {
        git(root, &["init", "-b", name]);
        fs::write(root.join("value"), "base\n").unwrap();
        git(root, &["add", "--", "value"]);
        git(root, &["commit", "-m", name]);
        fs::write(root.join("value"), format!("{marker}\n")).unwrap();
    }
    let mut panel = Workspace::default();
    for (name, root, marker) in workspaces {
        panel.bind(name, "same-id", root.to_str().unwrap(), true, None, &[]);
        assert!(panel.terminal.is_none() && !panel.view.terminal_open);
        assert!(panel.view.head.is_empty() && panel.view.diff.is_empty());
        assert!(panel.view.path.is_empty() && panel.view.text.is_empty());
        ok(&mut panel, "open", "value");
        assert_eq!(panel.view.text.trim(), marker);
        ok(&mut panel, "git", "");
        assert_eq!(panel.view.branch, name);
        assert_eq!(panel.view.head, git(root, &["rev-parse", "HEAD"]));
        ok(&mut panel, "diff", "value");
        assert!(panel.view.diff.contains(&format!("+{marker}")));
        if name == "left" {
            ok(&mut panel, "stage", "value");
        }
        assert_eq!(
            git(left.path(), &["diff", "--cached", "--name-only"]),
            "value"
        );
        assert!(git(right.path(), &["diff", "--cached", "--name-only"]).is_empty());
        ok(&mut panel, "terminal", "");
        exercise_shell(&mut panel, root, marker);
    }
}

// Mount the production terminal renderer on a ZGX test window. Its PTY is
// live and the only commands read a synthetic marker under this checkout.
fn exercise_shell(panel: &mut Workspace, root: &Path, marker: &str) -> zgx::terminal::Terminal {
    use zgx_script::{ScriptHost, testing::TestApp};
    let mut term = None;
    let mut app = TestApp::new(|rt| {
        let handle = panel.mount_terminal(rt).unwrap();
        term = Some(handle.clone());
        Workspace::install_terminal(move |_| Some(handle.clone()));
        ScriptHost::inline(
            rt,
            "terminal",
            r#"return ui.host_view { name = "jcode-terminal", id = "pty", w_full = true, h_full = true }"#,
        )
    });
    app.ui.scene.borrow_mut().resize(510., 300.);
    app.frames(8);
    app.type_text("#pty", "/bin/cat value > result");
    app.keys("Enter");
    let deadline = Instant::now() + Duration::from_secs(5);
    while fs::read_to_string(root.join("result"))
        .unwrap_or_default()
        .trim()
        != marker
    {
        app.frames(4);
        assert_eq!(app.error(), None);
        assert!(Instant::now() < deadline, "{}", app.tree());
        thread::sleep(Duration::from_millis(10));
    }
    term.unwrap()
}

#[test]
fn owner_pty_runs_in_checkout_and_closes_with_binding() {
    let root = tempdir().unwrap();
    fs::write(root.path().join("value"), "fixture-pty-42\n").unwrap();
    let mut panel = owner(root.path());
    assert!(!panel.view.terminal_open);
    ok(&mut panel, "terminal", "");
    let term = exercise_shell(&mut panel, root.path(), "fixture-pty-42");
    panel.clear();
    assert!(term.is_closed());
    assert!(!panel.view.terminal_open);
    assert!(panel.terminal.is_none());
    act(&mut panel, "input", "echo ignored");
    assert!(!panel.view.error.is_empty());
}

#[test]
fn missing_remote_access_cannot_fall_back_to_local_even_at_identical_path() {
    let root = tempdir().unwrap();
    fs::write(root.path().join("value"), "local").unwrap();
    let mut panel = owner(root.path());
    ok(&mut panel, "open", "value");
    panel.bind(
        "paired",
        "same-id",
        root.path().to_str().unwrap(),
        false,
        None,
        &[],
    );
    for action in [
        "files", "open", "save", "reveal", "git", "stage", "unstage", "diff", "terminal", "input",
    ] {
        act(&mut panel, action, "value");
        assert!(!panel.view.error.is_empty(), "{action}");
        assert!(panel.view.text.is_empty());
        assert!(!panel.view.terminal_open);
    }
}

struct Pair(UnixStream);
impl Transport for Pair {
    fn split(
        self: Box<Self>,
    ) -> jcode_sdk::Result<(Box<dyn BufRead + Send>, Box<dyn Write + Send>)> {
        let output = self.0.try_clone().unwrap();
        Ok((Box::new(BufReader::new(self.0)), Box::new(output)))
    }
}

fn sdk_peer() -> JcodeClient {
    sdk_source("remote")
}

pub(crate) fn sdk_source(label: &'static str) -> JcodeClient {
    sdk_source_with(label, None)
}

fn sdk_source_with(label: &'static str, remote: Option<remote::Store>) -> JcodeClient {
    let (client, mut server) = UnixStream::pair().unwrap();
    thread::spawn(move || {
        let mut reader = BufReader::new(server.try_clone().unwrap());
        while let Ok(frame) = read_frame::<_, ClientFrame>(&mut reader) {
            let event = match frame.request {
                ApiRequest::Hello { .. } => ApiEvent::HelloOk {
                    runtime_identity: None,
                    version: API_VERSION_MAJOR,
                    server: "fixture".into(),
                    capabilities: if remote.is_some() {
                        remote::capabilities()
                    } else {
                        vec!["session_files".into(), "file_references".into()]
                    },
                },
                request if remote.is_some() => remote::respond(remote.as_ref().unwrap(), request),
                ApiRequest::FindFiles { session_id, .. } => ApiEvent::Files {
                    session_id,
                    paths: vec![format!("{label}.rs")],
                },
                ApiRequest::ResolveFileReferences {
                    session_id,
                    references,
                } => ApiEvent::FileReferences {
                    session_id,
                    resolutions: references
                        .into_iter()
                        .map(|path| FileReferenceResolution::Found {
                            kind: if path.ends_with(".png") {
                                FileReferenceKind::Image
                            } else {
                                FileReferenceKind::Text
                            },
                            path: if path.ends_with("/alias.png") {
                                "/other/chart.png".into()
                            } else if path == "foreign.rs" {
                                "/another/project.rs".into()
                            } else {
                                path
                            },
                            line: None,
                        })
                        .collect(),
                },
                ApiRequest::OpenFileReference { session_id, path } => {
                    ApiEvent::FileReferenceOpened {
                        session_id: if path.ends_with("wrong") || path.ends_with("/wrong.png") {
                            "other".into()
                        } else {
                            session_id
                        },
                        preview: if path.ends_with(".png") {
                            FileReferencePreview::Image {
                                media_type: "image/png".into(),
                                data: STANDARD.encode(png_data(label.as_bytes()[0])),
                            }
                        } else {
                            FileReferencePreview::Text {
                                content: label.into(),
                            }
                        },
                    }
                }
                ApiRequest::ListDirectory { session_id, .. } => ApiEvent::DirectoryEntries {
                    session_id,
                    entries: vec![DirectoryEntry {
                        path: format!("{label}.txt"),
                        is_dir: false,
                    }],
                    truncated: false,
                },
                ApiRequest::ReadFile {
                    session_id, path, ..
                } => ApiEvent::FileContent {
                    session_id: if path == "wrong" {
                        "other".into()
                    } else {
                        session_id
                    },
                    path,
                    content: "remote".into(),
                    size: 6,
                    truncated: false,
                },
                _ => panic!("unexpected request"),
            };
            let reply = ServerFrame {
                v: API_VERSION_MAJOR,
                reply_to: Some(frame.id),
                event,
            };
            if write_frame(&mut server, &reply).is_err() {
                break;
            }
        }
    });
    JcodeClient::connect_with(
        Box::new(Pair(client)),
        ConnectOptions {
            ensure_runtime: false,
            request_timeout: Some(Duration::from_secs(2)),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn chat_text_preview_is_scoped_read_only_and_rejects_retired_bindings() {
    let root = tempdir().unwrap();
    let cwd = root.path().to_str().unwrap();
    let mut panel = owner(root.path());
    let file = root.path().join("main.rs");
    fs::write(&file, "local draft").unwrap();
    fs::write(root.path().join("raw.txt"), b"hidden\0data").unwrap();
    symlink("main.rs", root.path().join("other.rs")).unwrap();
    let read = |path: &str| panel.chat_text(path).and_then(|job| job());
    assert_eq!(read(file.to_str().unwrap()).as_deref(), Some("local draft"));
    for path in [
        "main.rs",
        "/another/main.rs",
        "https://example.invalid/main.rs",
    ] {
        assert!(read(path).is_none());
    }
    for path in [
        "../main.rs",
        "raw.txt",
        "other.rs",
        "./main.rs",
        ".git/config",
    ] {
        assert!(read(&format!("{cwd}/{path}")).is_none());
    }
    let pending = panel.chat_text(file.to_str().unwrap()).unwrap();
    panel.bind(
        "remote",
        "s",
        cwd,
        false,
        Some(sdk_source("remote")),
        &["file_references".into()],
    );
    assert!(pending().is_none());
    let read = |path: &str| {
        panel
            .chat_text(&format!("{cwd}/{path}"))
            .and_then(|job| job())
    };
    assert_eq!(read("main.rs").as_deref(), Some("remote"));
    assert!(read("wrong").is_none());
    assert!(read("alias.png").is_none());
    assert_eq!(panel.view.document_revision, 0);
    assert!(panel.view.path.is_empty());
    assert!(panel.view.edit_offer.is_none());
    panel.bind_context("mac", "s", cwd, None);
    assert!(panel.chat_text(file.to_str().unwrap()).is_none());
}

#[test]
fn chat_images_only_read_regular_rasters_in_the_current_binding() {
    let root = tempdir().unwrap();
    let cwd = root.path().to_str().unwrap();
    let mut panel = owner(root.path());
    let png = png_data(60);
    fs::write(root.path().join("local.png"), &png).unwrap();
    fs::write(root.path().join("text.png"), "not an image").unwrap();
    fs::write(root.path().join("too-large.png"), &png).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(root.path().join("too-large.png"))
        .unwrap()
        .set_len(super::MAX_IMAGE as u64 + 1)
        .unwrap();
    symlink("local.png", root.path().join("alias.png")).unwrap();
    symlink(".", root.path().join("link")).unwrap();
    let read = |path: &str| panel.chat_image(path).and_then(|job| job());
    assert_eq!(read(&format!("{cwd}/local.png")), Some(png));
    for path in [
        "local.png",
        "/outside.png",
        "https://example.invalid/x.png",
        "file:///demo.png",
    ] {
        assert!(read(path).is_none());
    }
    for path in [
        "../local.png",
        "./local.png",
        "link/local.png",
        "alias.png",
        "text.png",
        "too-large.png",
        ".git/config.png",
        "diagram.svg",
        "a\\b.png",
        "//host/logo.png",
    ] {
        assert!(read(&format!("{cwd}/{path}")).is_none(), "{path}");
    }
    let pending = panel.chat_image(&format!("{cwd}/local.png")).unwrap();
    panel.bind(
        "remote",
        "s",
        cwd,
        false,
        Some(sdk_source("remote")),
        &["file_references".into()],
    );
    assert!(pending().is_none());
    let remote = |name: &str| {
        panel
            .chat_image(&format!("{cwd}/{name}"))
            .and_then(|job| job())
    };
    assert_eq!(remote("local.png"), Some(png_data(b'r')));
    assert!(remote("alias.png").is_none());
    assert!(remote("wrong.png").is_none());
    assert!(remote("text.jpg").is_none());
    panel.bind("remote", "s", cwd, false, None, &[]);
    assert!(
        panel
            .chat_image(&format!("{cwd}/local.png"))
            .and_then(|read| read())
            .is_none()
    );
    panel.bind_context("mac", "s", cwd, None);
    assert!(panel.chat_image(&format!("{cwd}/local.png")).is_none());
}

#[test]
fn same_absolute_path_two_sdk_hosts_keep_text_image_and_search_scoped() {
    let dir = tempdir().unwrap();
    let cwd = dir.path().to_str().unwrap();
    fs::write(dir.path().join("README.md"), "local text").unwrap();
    fs::write(dir.path().join("same.png"), png_data(255)).unwrap();
    let mut panel = Workspace::default();
    for host in ["first", "second"] {
        panel.bind(
            host,
            "same-id",
            cwd,
            false,
            Some(sdk_source(host)),
            &["session_files".into(), "file_references".into()],
        );
        assert!(panel.view.image.is_empty() && panel.view.files.is_empty());
        ok(&mut panel, "files", "");
        assert_eq!(panel.view.files[0].path, format!("{host}.txt"));
        ok(&mut panel, "files", ".rs");
        assert_eq!(panel.view.files[0].path, format!("{host}.rs"));
        ok(&mut panel, "open", &format!("{cwd}/README.md"));
        assert_eq!(panel.view.text, host);
        assert!(!panel.view.editable);
        for command in [
            "save",
            "git",
            "diff",
            "stage",
            "unstage",
            "terminal",
            "input",
            "focus_terminal",
        ] {
            act(&mut panel, command, "README.md");
            assert!(!panel.view.error.is_empty(), "{host}: {command}");
            assert!(!panel.view.terminal_open && panel.view.changes.is_empty());
            assert_eq!(
                fs::read_to_string(dir.path().join("README.md")).unwrap(),
                "local text"
            );
        }
        ok(&mut panel, "open", &format!("{cwd}/same.png"));
        let image = STANDARD.encode(png_data(host.as_bytes()[0]));
        assert_eq!(panel.view.image, format!("data:image/png;base64,{image}"));
        assert!(panel.view.text.is_empty() && !panel.view.editable);
        act(&mut panel, "reveal", "same.png");
        assert!(!panel.view.error.is_empty());
        act(&mut panel, "open", "wrong");
        assert!(!panel.view.error.is_empty());
        assert_ne!(panel.view.text, host);
    }
    panel.bind("guest", "same-id", cwd, false, None, &[]);
    assert!(panel.view.image.is_empty() && panel.view.files.is_empty());
    act(&mut panel, "open", &format!("{cwd}/README.md"));
    assert!(!panel.view.error.is_empty() && panel.view.text.is_empty());
}

#[test]
fn sdk_reads_attached_host_and_rejects_wrong_session_and_late_replies() {
    let dir = tempdir().unwrap();
    let cwd = dir.path().to_str().unwrap();
    fs::write(dir.path().join("remote.txt"), "local").unwrap();
    let mut panel = Workspace::default();
    panel.bind(
        "remote",
        "same-id",
        cwd,
        false,
        Some(sdk_peer()),
        &["session_files".into()],
    );
    ok(&mut panel, "files", "");
    assert_eq!(panel.view.files[0].path, "remote.txt");
    ok(&mut panel, "open", "remote.txt");
    assert_eq!(panel.view.text, "remote");
    assert!(!panel.view.editable);
    act(&mut panel, "open", "wrong");
    assert!(panel.view.error.contains("Mismatched"));
    panel.dispatch("open", "remote.txt");
    assert!(panel.view.busy);
    panel.bind("local", "same-id", cwd, true, None, &[]);
    ok(&mut panel, "open", "remote.txt");
    assert_eq!(panel.view.text, "local");
    assert!(panel.view.editable);
    assert!(panel.view.files.is_empty());
}

#[test]
fn guide_validates_file_range_and_rejects_stale_dismissal() {
    let root = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let file = root.path().join("code.rs");
    let source = "first\nsecond 🧭\nthird";
    fs::write(&file, source).unwrap();
    fs::write(outside.path().join("secret"), "private").unwrap();
    fs::write(root.path().join("data.bin"), b"no\0text").unwrap();
    fs::write(root.path().join("image.png"), png_data(20)).unwrap();
    symlink(outside.path(), root.path().join("link")).unwrap();
    let mut panel = owner(root.path());
    for (path, from, to) in [
        ("code.rs", 0, 1),
        ("code.rs", 3, 1),
        ("../secret", 1, 1),
        ("/another/code.rs", 1, 1),
        (".Git/config", 1, 1),
        ("code\n.rs", 1, 1),
    ] {
        assert!(panel.reveal_code(path, from, to).is_err());
        assert!(!panel.view.busy && panel.view.highlight.is_none());
    }
    for (path, last) in [
        ("code.rs", 4),
        ("link/secret", 1),
        ("data.bin", 1),
        ("image.png", 1),
    ] {
        panel.reveal_code(path, 1, last).unwrap();
        wait_for(&mut panel, "refuse");
        assert!(!panel.view.error.is_empty());
        assert!(panel.view.highlight.is_none() && panel.view.text.is_empty());
    }
    panel.reveal_code(file.to_str().unwrap(), 2, 3).unwrap();
    wait_for(&mut panel, "guide");
    let h = panel.view.highlight.as_ref().unwrap();
    assert_eq!((h.start, h.end, h.path.as_str()), (2, 3, "code.rs"));
    assert_eq!(panel.view.text, source);
    let old = h.id.clone();
    panel.reveal_code("code.rs", 1, 1).unwrap();
    wait_for(&mut panel, "second");
    panel.dispatch("dismiss_highlight", &old);
    let fresh = panel.view.highlight.as_ref().unwrap().id.clone();
    assert_ne!(old, fresh);
    panel.dispatch("dismiss_highlight", &fresh);
    assert!(panel.view.highlight.is_none());
    assert_eq!(panel.view.text, source);
}

#[test]
fn guide_revocation_drops_only_the_guide_and_preserves_a_users_read() {
    let root = tempdir().unwrap();
    fs::write(root.path().join("code.rs"), "yes").unwrap();
    let mut panel = owner(root.path());
    panel.reveal_code("code.rs", 1, 1).unwrap();
    panel.cancel_reveal();
    assert!(!panel.view.busy && panel.view.highlight.is_none() && panel.view.text.is_empty());
    panel.dispatch("open", "code.rs");
    assert!(panel.reveal_code("code.rs", 1, 1).is_err());
    panel.cancel_reveal();
    wait_for(&mut panel, "own");
    assert_eq!(panel.view.text, "yes");
    assert!(panel.view.highlight.is_none());
    panel.reveal_code("code.rs", 1, 1).unwrap();
    panel.bind("other", "different", "/", false, None, &[]);
    panel.poll();
    assert!(panel.view.highlight.is_none() && panel.view.text.is_empty());
    assert!(panel.reveal_code("code.rs", 1, 1).is_err());
}

#[test]
fn guide_remote_reads_only_the_authorized_path_and_context_stays_read_only() {
    let root = tempdir().unwrap();
    let canonical = root.path().canonicalize().unwrap();
    let cwd = canonical.to_str().unwrap();
    let file = canonical.join("code.rs");
    fs::write(&file, "local").unwrap();
    let mut panel = Workspace::default();
    panel.bind(
        "other",
        "same-id",
        cwd,
        false,
        Some(sdk_source("remote")),
        &["session_files".into(), "file_references".into()],
    );
    for path in ["wrong", "image.png", "foreign.rs"] {
        panel.reveal_code(path, 1, 1).unwrap();
        wait_for(&mut panel, "foreign");
        assert!(!panel.view.error.is_empty());
        assert!(panel.view.highlight.is_none() && panel.view.text.is_empty());
    }
    panel.reveal_code(file.to_str().unwrap(), 1, 1).unwrap();
    wait_for(&mut panel, "remote");
    assert_eq!(panel.view.text, "remote");
    assert!(!panel.view.editable && panel.view.highlight.is_some());
    panel.bind_context("other", "same-id", cwd, None);
    panel.reveal_code("code.rs", 1, 1).unwrap();
    wait_for(&mut panel, "context");
    assert!(!panel.view.editable && panel.view.highlight.is_some());
    assert_eq!(panel.view.text, "local");
    act(&mut panel, "save", "blocked");
    assert!(!panel.view.error.is_empty());
    assert_eq!(fs::read_to_string(file).unwrap(), "local");
}

#[test]
fn chat_turn_uses_only_recorded_tool_results_and_not_neighboring_turns() {
    let dir = tempdir().unwrap();
    let mut panel = owner(dir.path());
    let patch =
        "edit\nsaved\n\nFile diff:\n```diff\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-before\n+after\n```\n";
    let other = patch.replace("+after", "+not-this-turn");
    let rows = [
        ("a", "user", "start"),
        ("b", "tool", patch),
        ("c", "assistant", "done"),
        ("d", "user", "continue"),
        ("e", "tool", other.as_str()),
        ("f", "assistant", "done"),
        ("g", "user", patch),
        ("h", "assistant", patch),
    ];
    panel.turn_diff("c", rows);
    assert!(panel.view.historical);
    assert!(panel.view.diff.contains("+after"));
    assert!(!panel.view.diff.contains("not-this-turn"));
    panel.turn_diff("h", rows);
    assert!(panel.view.diff.is_empty());
    assert!(panel.view.error.contains("No recorded"));
    panel.bind(
        "remote",
        "same-id",
        "/absent",
        false,
        Some(sdk_peer()),
        &["session_files".into()],
    );
    panel.turn_diff("d", rows);
    assert!(panel.view.diff.contains("not-this-turn"));
    assert!(!panel.view.local_owner);
    panel.turn_diff("missing", rows);
    assert!(panel.view.diff.is_empty());
    assert!(panel.view.error.contains("no longer loaded"));
}

#[test]
fn native_transcript_links_open_session_text_and_png_without_local_fallback() {
    use serde_json::json;
    use std::{cell::RefCell, path::PathBuf, rc::Rc};
    use zgx_script::{ScriptHost, Value as Lua, testing::TestApp};
    let tmp = tempdir().unwrap();
    let root = tmp.path().to_str().unwrap();
    fs::write(tmp.path().join("source.rs"), "local-only-text").unwrap();
    fs::write(tmp.path().join("sample.png"), png_data(255)).unwrap();
    let mut state = crate::desktop::Desktop::new(
        crate::profile::Store::open(tmp.path().join("profile")).unwrap(),
    )
    .unwrap()
    .state();
    let panel = Rc::new(RefCell::new(Workspace::default()));
    let service = Rc::clone(&panel);
    let reveals = Rc::new(RefCell::new(Vec::new()));
    let recorder = reveals.clone();
    // Only an explicitly requested pass on a disposable macOS runner may open Finder.
    let system_finder = std::env::var("ASTRA_CI_FINDER").as_deref() == Ok("1")
        && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted");
    let mut app = TestApp::new(|rt| {
        let host = ScriptHost::new(
            rt,
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui/app.luau"),
        );
        host.shared("window", "main");
        host.shared("platform", "macos");
        host.shared("jcode", true);
        crate::shell_services(&host);
        host.shared("astra", Lua::from_json(&state.to_string()).unwrap());
        host.action("astra", move |v| {
            let ev: serde_json::Value = serde_json::from_str(&v.to_json()).unwrap();
            if ev["op"] == "workspace" {
                let mut ws = service.borrow_mut();
                assert_eq!(ev["token"], ws.view.host);
                let action = ev["arg"]["action"].as_str().unwrap();
                if action == "close_document" {
                    assert_eq!(ev["arg"]["root"], ws.view.cwd);
                    ws.close_document(
                        ev["arg"]["path"].as_str().unwrap(),
                        ev["arg"]["revision"].as_u64().unwrap(),
                    );
                    return;
                }
                if action == "reveal" {
                    assert!(ws.view.local_owner);
                    recorder.borrow_mut().push((
                        ws.view.host.clone(),
                        ev["arg"]["value"].as_str().unwrap().to_owned(),
                    ));
                    if system_finder {
                        ws.dispatch(action, ev["arg"]["value"].as_str().unwrap());
                    } else {
                        // The local fake completes synchronously, like any accepted request.
                        ws.view.request_revision += 1;
                        ws.apply(super::Update::Revealed);
                    }
                    return;
                }
                assert!(
                    matches!(action, "files" | "toggle" | "open")
                        || (action == "save" && ws.view.local_owner)
                );
                ws.dispatch(action, ev["arg"]["value"].as_str().unwrap_or(""));
            }
        });
        host.window_size(rt.signal((1320., 846.)));
        host
    });
    app.ui.scene.borrow_mut().resize(1320., 846.);
    app.frames(10);
    let update = |app: &TestApp, s: &mut serde_json::Value| {
        s["workspace"] = json!(panel.borrow().view);
        app.host
            .shared("astra", Lua::Nil)
            .set(Lua::from_json(&s.to_string()).unwrap());
        app.frames(8);
        assert_eq!(app.error(), None);
    };
    state["j"]["online"] = json!(true);
    state["j"]["session_id"] = json!("same");
    state["j"]["catalog"] =
        json!([{"id":"same","title":"Review links","working_dir":root,"status":"idle"}]);
    state["j"]["working_dir"] = json!(root);
    state["j"]["status"] = json!("Idle");
    for host in ["first", "second"] {
        panel.borrow_mut().bind(
            host,
            "same",
            root,
            false,
            Some(sdk_source(host)),
            &["session_files".into(), "file_references".into()],
        );
        state["name"] = json!(host);
        state["token"] = json!(host);
        state["workspace_tokens"] = json!([host]);
        state["j"]["rows"] = json!([{"id":host,"role":"assistant","text":format!(
            "Check [the source]({root}/source.rs#L1) and [the image](./sample.png).\n\n\
             Inspect `./source.rs:1`, `src/main.rs#L1` and `Makefile`. Keep `git show src/main.rs`, `console.log`, \
             `v0.5.0`, `./gradlew`, `pre-commit`, `./build.sh`, `../source.rs`, `/outside/demo.rs`, \
             `dir/foo.unknownext` and `https://example.invalid/a.rs` as code.\n\n```\nsrc/fenced.rs:12\n```"
        )}]);
        update(&app, &mut state);
        app.frames(36);
        assert!(
            app.find(r#"role:link "src/main.rs#L1""#).is_some(),
            "{}",
            app.tree()
        );
        assert!(app.find(r#"role:link "Makefile""#).is_some());
        for code in [
            "git show src/main.rs",
            "console.log",
            "v0.5.0",
            "./gradlew",
            "pre-commit",
            "./build.sh",
            "src/fenced.rs:12",
            "../source.rs",
            "/outside/demo.rs",
            "dir/foo.unknownext",
            "https://example.invalid/a.rs",
        ] {
            assert!(
                app.find(&format!(r#"role:link "{code}""#)).is_none(),
                "{code}"
            );
        }
        for (link, name) in [
            ("the source", "source.rs"),
            ("the image", "sample.png"),
            ("./source.rs:1", "source.rs"),
        ] {
            let selector = format!(r#"role:link "{link}""#);
            assert!(app.find(&selector).is_some(), "{selector}");
            let node = app.find(&selector).unwrap();
            let bounds = app.ui.scene.borrow().hit_bounds(node);
            zgx_script::driver::right_click_at(&mut app.ui, zgx_script::driver::middle(bounds));
            app.frames(18);
            assert!(
                app.find(r#"role:menuitem "Open""#).is_some(),
                "{}",
                app.tree()
            );
            assert!(app.find(r#"role:menuitem "Reveal in Finder""#).is_none());
            // Open in the context menu requests the full workspace editor.
            // A plain click is a read-only preview, tested with the desktop host.
            app.click(r#"role:menuitem "Open""#);
            app.frames(25);
            for i in 0..90 {
                panel.borrow_mut().poll();
                update(&app, &mut state);
                if i >= 10 && panel.borrow().view.path.ends_with(name) && !panel.borrow().view.busy
                {
                    break;
                }
                thread::sleep(Duration::from_millis(4));
            }
            app.frames(26);
            let ws = panel.borrow();
            assert!(
                ws.view.path.ends_with(name),
                "{host} expected {name}, got {} ({})",
                ws.view.path,
                ws.view.error
            );
            assert!(app.find("#file-viewer").is_some());
            assert!(!ws.view.editable && !app.tree().contains("local-only-text"));
            if name.ends_with(".png") {
                let encoded = STANDARD.encode(png_data(host.as_bytes()[0]));
                assert_eq!(ws.view.image, format!("data:image/png;base64,{encoded}"));
                assert!(app.tree().contains("Image sample.png"), "{}", app.tree());
                assert!(!app.tree().contains("Image unavailable"));
            } else {
                assert_eq!(ws.view.text, host);
                assert!(app.find("#code-viewer").is_some(), "{}", app.tree());
                assert_eq!(app.text("#code-viewer"), host);
            }
        }
    }
    assert!(reveals.borrow().is_empty());
    panel
        .borrow_mut()
        .bind("local", "same", root, true, None, &[]);
    state["token"] = json!("local");
    state["j"]["host_id"] = json!("trusted-local");
    state["name"] = json!("local");
    state["workspace_tokens"] = json!(["local"]);
    state["j"]["rows"] =
        json!([{"id":"local","role":"assistant","text":"Inspect [the source](source.rs)."}]);
    update(&app, &mut state);
    app.frames(36);
    let node = app.find(r#"role:link "the source""#).unwrap();
    let bounds = app.ui.scene.borrow().hit_bounds(node);
    zgx_script::driver::right_click_at(&mut app.ui, zgx_script::driver::middle(bounds));
    app.frames(18);
    let reveal = r#"role:menuitem "Reveal in Finder""#;
    assert!(app.find(reveal).is_some(), "{}", app.tree());
    app.click(reveal);
    for _ in 0..12 {
        panel.borrow_mut().poll();
        update(&app, &mut state);
        thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(
        reveals.borrow().as_slice(),
        &[("local".to_owned(), "source.rs".to_owned())]
    );
    if system_finder {
        let deadline = Instant::now() + Duration::from_secs(10);
        while panel.borrow().view.busy {
            assert!(Instant::now() < deadline, "Finder did not open");
            panel.borrow_mut().poll();
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(panel.borrow().view.notice, "Revealed in Finder");
        let result = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(
                r#"on run argv
                set targetFile to (POSIX file (item 1 of argv)) as alias
                repeat 40 times
                    tell application "Finder" to set chosen to selection as alias list
                    if chosen is {targetFile} then return "matched"
                    delay 0.1
                end repeat
                return "not selected"
            end run"#,
            )
            .arg(tmp.path().join("source.rs"))
            .output()
            .unwrap();
        assert!(result.status.success());
        assert_eq!(result.stdout, b"matched\n");
    }
    zgx_script::driver::right_click_at(&mut app.ui, zgx_script::driver::middle(bounds));
    app.frames(18);
    app.click(r#"role:menuitem "Open""#);
    for _ in 0..24 {
        panel.borrow_mut().poll();
        update(&app, &mut state);
        thread::sleep(Duration::from_millis(4));
    }
    assert!(panel.borrow().view.editable);
    app.fill("#code-editor", "// ");
    // Publish fresh host snapshots between keystrokes, without refocusing
    // the editor. The caret must stay in place and the file remain untouched.
    for ch in "Café ☕".chars() {
        app.ui
            .dispatch(zgx::input::InputEvent::Text(ch.to_string()));
        update(&app, &mut state);
    }
    let read = || fs::read_to_string(tmp.path().join("source.rs")).unwrap();
    assert_eq!(read(), "local-only-text");
    app.keys("cmd+s");
    for _ in 0..24 {
        panel.borrow_mut().poll();
        update(&app, &mut state);
        thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(read(), "// Café ☕");
    assert!(panel.borrow().in_use());
    app.hover(r#"role:tab "source.rs""#);
    app.frames(12);
    app.click(r#"role:tab "source.rs" >> role:button "Close Tab""#);
    app.frames(50);
    assert_eq!(app.error(), None);
    assert!(!panel.borrow().in_use(), "{}", app.tree());
    assert_eq!(read(), "// Café ☕");

    // An attachment owns no unsaved text. Revoke even within the editor's
    // 300 ms debounce and then explicitly open the same path on a new checkout.
    for (token, machine, expected) in [
        ("local", "trusted-local", "// Café ☕"),
        ("unrelated", "other", "// Café ☕"),
        ("local-reconnected", "trusted-local", "before the drop"),
    ] {
        panel
            .borrow_mut()
            .bind(token, "same", root, true, None, &[]);
        state["token"] = json!(token);
        state["j"]["host_id"] = json!(machine);
        state["j"]["online"] = json!(true);
        state["workspace_tokens"] = json!([token]);
        update(&app, &mut state);
        app.frames(36);
        let node = app.find(r#"role:link "the source""#).unwrap();
        let bounds = app.ui.scene.borrow().hit_bounds(node);
        zgx_script::driver::right_click_at(&mut app.ui, zgx_script::driver::middle(bounds));
        app.frames(18);
        app.click(r#"role:menuitem "Open""#);
        for _ in 0..24 {
            panel.borrow_mut().poll();
            update(&app, &mut state);
            thread::sleep(Duration::from_millis(4));
        }
        let editor = app.find("#code-editor").unwrap();
        assert_eq!(
            app.ui.editor(editor).unwrap().editor.borrow().text(),
            expected,
            "{token}"
        );
        if token == "local" {
            app.fill("#code-editor", "before the drop");
        }
        state["j"]["online"] = json!(false);
        state["workspace_tokens"] = json!([]);
        update(&app, &mut state);
        app.frames(24);
        assert!(app.find("#session-file-save").is_none());
        assert_eq!(read(), "// Café ☕");
    }
}

#[test]
fn folder_overview_counts_net_staged_and_untracked_changes_once() {
    let temp = tempdir().unwrap();
    let tmp = temp.path().canonicalize().unwrap();
    let a = tmp.join("a");
    let nested = a.join("sub");
    let b = tmp.join("b");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir(&b).unwrap();
    git(&a, &["init", "-b", "first"]);
    git(&b, &["init", "-b", "second"]);
    fs::write(nested.join("tracked"), "old\nkeep\n").unwrap();
    git(&a, &["add", "sub/tracked"]);
    git(&a, &["commit", "-m", "Initial"]);
    fs::write(nested.join("tracked"), "new\nkeep\n").unwrap();
    git(&a, &["add", "sub/tracked"]);
    fs::write(nested.join("tracked"), "new\nkeep\nextra\n").unwrap();
    fs::write(nested.join("new file"), "one\ntwo").unwrap();
    fs::write(b.join("new"), "first\n").unwrap();
    git(&b, &["add", "new"]);
    fs::write(b.join("new"), "first\nsecond\n").unwrap();
    fs::write(b.join("binary"), [0, 1, 2]).unwrap();
    let index = fs::read(a.join(".git/index")).unwrap();
    let metadata = super::Overview::inspect(
        a.to_str().unwrap(),
        &[b.display().to_string(), nested.display().to_string()],
    );
    assert!(metadata.git && !metadata.partial);
    assert_eq!(metadata.roots.len(), 3);
    let first = &metadata.roots[0];
    assert!(first.primary && first.available);
    assert_eq!(
        (&*first.branch, &*first.subject, &*first.author),
        ("first", "Initial", "Fixture")
    );
    assert_eq!(first.head.len(), 8);
    assert!(!first.time.is_empty());
    assert_eq!((first.added, first.removed, first.untracked), (4, 1, 1));
    assert!(
        first
            .changes
            .iter()
            .any(|c| c.staged && c.unstaged && c.path == "sub/tracked")
    );
    let second = &metadata.roots[1];
    assert_eq!(&second.branch, "second");
    assert!(second.head.is_empty());
    assert_eq!((second.added, second.removed, second.untracked), (2, 0, 1));
    assert_eq!(metadata.roots[2].added, 4);
    assert_eq!(
        (metadata.added, metadata.removed, metadata.untracked),
        (6, 1, 2)
    );
    assert_eq!(fs::read(a.join(".git/index")).unwrap(), index);
    let other = tmp.join("other");
    fs::create_dir(&other).unwrap();
    symlink(a.join(".git"), other.join(".git")).unwrap();
    let imported = super::Overview::inspect(other.to_str().unwrap(), &[]);
    assert!(!imported.git && imported.partial);
    assert!(imported.roots[0].changes.is_empty());
}

#[test]
fn folder_context_retains_read_access_only_and_drops_replaced_links() {
    let temp = tempdir().unwrap();
    let tmp = temp.path().canonicalize().unwrap();
    let path = tmp.join("context");
    let secret = tmp.join("outside");
    fs::create_dir(&path).unwrap();
    fs::create_dir(&secret).unwrap();
    fs::write(path.join("item"), "context\n").unwrap();
    fs::write(secret.join("item"), "other\n").unwrap();
    git(&path, &["init", "-b", "context"]);
    let mut panel = Workspace::default();
    panel.bind_context("Mac", "s", path.to_str().unwrap(), None);
    ok(&mut panel, "files", "");
    ok(&mut panel, "open", "item");
    assert!(panel.view.context_only && !panel.view.local_owner && !panel.view.editable);
    assert_eq!(panel.view.text, "context\n");
    ok(&mut panel, "git", "");
    assert_eq!(panel.view.branch, "context");
    ok(&mut panel, "diff", "item");
    assert!(panel.view.diff.contains("+context"));
    for name in ["save", "stage", "unstage", "terminal", "reveal"] {
        act(&mut panel, name, "item");
        assert!(panel.view.error.contains("read-only"), "{name}");
    }
    assert_eq!(fs::read(path.join("item")).unwrap(), b"context\n");
    assert!(git(&path, &["diff", "--cached", "--name-only"]).is_empty());
    fs::rename(&path, tmp.join("old")).unwrap();
    symlink(&secret, &path).unwrap();
    for name in ["files", "open", "git"] {
        act(&mut panel, name, "item");
        assert!(!panel.view.error.is_empty());
        assert!(!panel.view.text.contains("other"));
    }
}

#[test]
fn draft_branch_switch_preserves_edits_and_rejects_conflicts_and_stale_choices() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.to_str().unwrap();
    let run = |args: &[&str]| git(&root, args);
    run(&["init", "-b", "main"]);
    fs::write(root.join("file.txt"), "base\n").unwrap();
    fs::write(root.join("keep.txt"), "original\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "base"]);
    run(&["switch", "-c", "topic/test"]);
    fs::write(root.join("file.txt"), "different\n").unwrap();
    run(&["commit", "-am", "other"]);
    run(&["switch", "main"]);
    run(&["branch", "same"]);
    fs::write(root.join("keep.txt"), "mine\n").unwrap();
    run(&["add", "keep.txt"]);
    fs::write(root.join("file.txt"), "unsaved\n").unwrap();

    let mut w = Workspace::default();
    w.bind_draft("mac", path, false);
    ok(&mut w, "open", "file.txt");
    assert!(!w.view.editable);
    ok(&mut w, "git", "");
    ok(&mut w, "staged", "keep.txt");
    assert!(w.view.diff.contains("+mine"));
    ok(&mut w, "diff", "file.txt");
    assert!(w.view.diff.contains("+unsaved"));
    for op in ["stage", "unstage", "save", "terminal"] {
        act(&mut w, op, "file.txt");
        assert!(!w.view.error.is_empty());
    }
    ok(&mut w, "branches", "");
    assert!(w.view.branches.iter().any(|b| b == "topic/test"));
    act(&mut w, "switch_branch", "topic/test");
    assert!(w.view.error.contains("overwritten"), "{}", w.view.error);
    assert_eq!(run(&["branch", "--show-current"]), "main");
    assert_eq!(
        fs::read_to_string(root.join("file.txt")).unwrap(),
        "unsaved\n"
    );
    run(&["switch", "same"]);
    act(&mut w, "switch_branch", "main");
    assert!(w.view.error.contains("changed"), "{}", w.view.error);
    assert_eq!(run(&["branch", "--show-current"]), "same");
    fs::write(root.join("file.txt"), "base\n").unwrap();
    ok(&mut w, "branches", "");
    act(&mut w, "switch_branch", "--discard-changes");
    assert!(!w.view.error.is_empty());
    ok(&mut w, "switch_branch", "topic/test");
    assert_eq!(run(&["branch", "--show-current"]), "topic/test");
    assert_eq!(w.view.branch, "topic/test");
    assert_eq!(w.view.changes.len(), 1);
    assert!(w.view.changes[0].staged);
    assert_eq!(fs::read_to_string(root.join("keep.txt")).unwrap(), "mine\n");
    assert!(w.view.path.is_empty() && w.view.diff.is_empty());
    w.bind_draft("mac", path, true);
    act(&mut w, "branches", "");
    assert!(w.view.error.contains("read-only"));
    let mut attached = owner(&root);
    ok(&mut attached, "branches", "");
    ok(&mut attached, "switch_branch", "main");
    assert_eq!(run(&["branch", "--show-current"]), "main");
}
