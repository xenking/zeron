//! Remote operations stay on the attached SDK client. Local Git uses literal
//! pathspecs and never reuses an inherited GIT_DIR, index or remote helper.
use std::{
    fs::File,
    io::Read,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use jcode_sdk::workspace_git::{FileRules, require_unfiltered};
use serde::{Deserialize, Serialize};

use super::{Binding, relative};
mod branches;
pub(crate) mod overview;
mod remote;

const MAX_OUTPUT: u64 = 2 * 1024 * 1024;
const DIFF: &[&str] = &[
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--relative",
];

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub path: String,
    pub old_path: String,
    pub status: String,
    pub staged: bool,
    pub unstaged: bool,
}

impl Change {
    // A staged removal can coexist with a new untracked file at the same path.
    pub(super) fn matches_side(&self, path: &str, staged: bool) -> bool {
        self.path == path && if staged { self.staged } else { self.unstaged }
    }

    fn new(path: String, old_path: String, status: String) -> Self {
        Self {
            path,
            old_path,
            staged: !status.starts_with([' ', '?']),
            unstaged: !status.ends_with(' '),
            status,
        }
    }
}

pub(super) struct Status {
    pub branch: String,
    pub head: String,
    pub changes: Vec<Change>,
    pub omitted: usize,
}

pub(crate) struct Comparison {
    pub basis: String,
    pub diff: String,
}

#[derive(Deserialize)]
struct Turn {
    turn: String,
    base: String,
    head: String,
}

impl Binding {
    pub(super) fn status(
        &self,
        op: &str,
        expected_head: &str,
        selection: Option<&Change>,
    ) -> Result<Status> {
        if !self.local_owner {
            return self.remote_status(op, expected_head, selection);
        }
        let root = self.owner_root()?;
        let status = read_status(&root)?;
        if op == "git" {
            return Ok(status);
        }
        let change = selection.context("Select a changed file")?;
        ensure!(
            status.head == expected_head && status.changes.contains(change),
            "Checkout changed. Refresh Git before continuing"
        );
        let mut args = match op {
            // UD means the other side deleted our modified file. Resolve
            // it with the checked worktree bytes, just like git add.
            "stage" if change.unstaged && change.status.ends_with('D') && change.status != "UD" => {
                vec!["update-index", "--force-remove", "--"]
            }
            "stage" if change.unstaged => vec!["add", "--"],
            "unstage" if change.staged && status.head.is_empty() => vec!["rm", "--cached", "--"],
            "unstage" if change.staged => vec!["restore", "--staged", "--"],
            _ => bail!("Action unavailable for this file"),
        };
        args.push(&change.path);
        if op == "unstage" && !change.old_path.is_empty() {
            args.push(&change.old_path);
        }
        let checkout = self.checkout()?;
        run_git(&root, &args, Some(checkout.directory.try_clone()?))?;
        read_status(&self.owner_root()?)
    }

    pub(super) fn compare(
        &self,
        mode: &str,
        target: &str,
        expected_head: &str,
    ) -> Result<Comparison> {
        if !self.local_owner {
            return self.remote_comparison(mode, target, expected_head);
        }
        if mode == "turn_diff" {
            // Only immutable object IDs supplied with the turn are meaningful.
            // HEAD, a branch, a timestamp or the current checkout is not a turn.
            let turn: Turn = serde_json::from_str(target)
                .context("No historical diff. This turn has no recorded base and head")?;
            ensure!(
                !turn.turn.is_empty() && oid(&turn.base) && oid(&turn.head),
                "This turn has no immutable comparison"
            );
            let root = self.owner_root()?;
            let mut args = DIFF.to_vec();
            args.extend([turn.base.as_str(), turn.head.as_str(), "--", "."]);
            let diff = git(&root, &args).context("Historical objects unavailable locally")?;
            return Ok(Comparison {
                basis: format!("Turn {} · {} → {}", turn.turn, turn.base, turn.head),
                diff,
            });
        }

        let root = self.owner_root()?;
        let status = read_status(&root)?;
        let staged = mode == "staged";
        let mut args = DIFF.to_vec();
        let basis = if staged {
            args.push("--cached");
            format!(
                "{} → index",
                if status.head.is_empty() {
                    "Empty tree"
                } else {
                    &status.head
                }
            )
        } else {
            "Index → working tree (tracked)".to_owned()
        };
        args.push("--");
        if target.is_empty() {
            args.push(".");
        } else {
            let selected = status
                .changes
                .iter()
                .find(|c| c.matches_side(target, staged))
                .context("No change on the selected side. Refresh Git")?;
            if selected.status == "??" {
                let path = root.join(target);
                ensure!(
                    path.symlink_metadata()?.is_file() && path.canonicalize()?.starts_with(&root),
                    "No preview for links or special files"
                );
                let diff = git(
                    &root,
                    &[
                        "diff",
                        "--no-index",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--no-color",
                        "--",
                        "/dev/null",
                        target,
                    ],
                )?;
                return Ok(Comparison {
                    basis: format!("Untracked · /dev/null → {target}"),
                    diff,
                });
            }
            args.push(&selected.path);
            if staged && !selected.old_path.is_empty() {
                args.push(&selected.old_path);
            }
        }
        let diff = git(&root, &args)?;
        ensure!(head(&root)? == status.head, "HEAD moved. Refresh Git");
        Ok(Comparison { basis, diff })
    }
}

fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn head(root: &Path) -> Result<String> {
    let value = git(root, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
    let id = value.trim();
    ensure!(id.is_empty() || oid(id), "Invalid HEAD");
    Ok(id.into())
}

fn read_status(root: &Path) -> Result<Status> {
    // Git follows symlinked administration directories. Never import a
    // different checkout through a .git link (worktree files are valid).
    for ancestor in root.ancestors() {
        match ancestor.join(".git").symlink_metadata() {
            Ok(meta) => {
                ensure!(!meta.is_symlink(), "Linked Git directories are unavailable");
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
    }
    let prefix = git(root, &["rev-parse", "--show-prefix"])?;
    let prefix = prefix.trim_end_matches('\n');
    let head = head(root)?;
    let branch = git(root, &["symbolic-ref", "--short", "-q", "HEAD"])?;
    let branch = if branch.is_empty() {
        "Detached HEAD"
    } else {
        branch.trim_end()
    }
    .into();
    let listing = git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--renames",
            "--untracked-files=all",
            "--",
            ".",
        ],
    )?;
    let mut fields = listing.split_terminator('\0');
    let mut changes = Vec::new();
    while let Some(row) = fields.next() {
        let status = row.get(..2).context("Invalid Git status")?;
        let path = scoped(row.get(3..).context("Missing Git path")?, prefix)?;
        let old_path = if status.contains(['R', 'C']) {
            scoped(fields.next().context("Missing original Git path")?, prefix)?
        } else {
            String::new()
        };
        changes.push(Change::new(path, old_path, status.into()));
    }
    Ok(Status {
        branch,
        head,
        changes,
        omitted: 0,
    })
}

fn scoped(path: &str, prefix: &str) -> Result<String> {
    let rel = path
        .strip_prefix(prefix)
        .context("Git path outside workspace")?;
    ensure!(!PathBuf::from(rel).is_absolute(), "Invalid Git path");
    Ok(relative(Path::new(""), rel)?.into())
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    run_git(root, args, None)
}

fn run_git(root: &Path, args: &[&str], pinned: Option<File>) -> Result<String> {
    let mut command = git_command(root, pinned.as_ref())?;
    if matches!(
        args.first().copied(),
        Some("status" | "diff" | "add" | "switch" | "restore" | "rm")
    ) {
        // Never launch checkout-defined filters during background status or a preview.
        // Query names only, keeping the directory handle pinned for mutations.
        let mut rules = FileRules::read()?;
        let keys = execute_git(
            git_command(root, pinned.as_ref())?,
            &[
                "config",
                "--null",
                "--name-only",
                "--get-regexp",
                r"^(filter\..*\.(clean|smudge|process|required)|core\.(attributesfile|autocrlf|eol|safecrlf|filemode))$",
            ],
        )?;
        for key in keys.split_terminator('\0') {
            if key == "core.attributesfile" {
                ensure!(
                    args.first() != Some(&"add"),
                    "Custom Git attributes. Stage this file with Git in your terminal."
                );
                continue;
            }
            if key.starts_with("core.") {
                rules.prefer_checkout(key);
                continue;
            }
            ensure!(
                !key.contains(['=', '\n', '\r']),
                "Unsupported Git filter name"
            );
            let value = if key.ends_with(".required") {
                "false"
            } else {
                ""
            };
            command.arg("-c").arg(format!("{key}={value}"));
        }
        rules.apply(&mut command)?;
        if let ["add", "--", path] = args {
            let mut attrs = git_command(root, pinned.as_ref())?;
            rules.apply(&mut attrs)?;
            let attributes = execute_git(attrs, &["check-attr", "-z", "filter", "--", path])?;
            require_unfiltered(path, &attributes)?;
        }
    }
    execute_git(command, args)
}

fn git_command(root: &Path, pinned: Option<&File>) -> Result<Command> {
    let mut command = Command::new("/usr/bin/git");
    if let Some(directory) = pinned {
        let directory = directory.try_clone()?;
        // An index mutation must not resolve the checkout by name again.
        // SAFETY: the child runs only async-signal-safe fchdir on an owned fd.
        unsafe {
            command.pre_exec(move || rustix::process::fchdir(&directory).map_err(Into::into));
        }
    } else {
        command.current_dir(root);
    }
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args([
            "--no-pager",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "color.ui=false",
            "-c",
            "submodule.recurse=false",
        ]);
    Ok(command)
}

fn execute_git(mut command: Command, args: &[&str]) -> Result<String> {
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Git unavailable")?;
    let stdout = child.stdout.take().context("Git stdout unavailable")?;
    let stderr = child.stderr.take().context("Git stderr unavailable")?;
    let out = thread::spawn(move || bounded(stdout));
    let err = thread::spawn(move || bounded(stderr));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Git operation timed out");
        }
        thread::sleep(Duration::from_millis(5));
    };
    let output = out
        .join()
        .map_err(|_| anyhow::anyhow!("Git reader stopped"))??;
    let errors = err
        .join()
        .map_err(|_| anyhow::anyhow!("Git error reader stopped"))??;
    if status.code() == Some(1)
        && (args.contains(&"--get-regexp")
            || args.contains(&"--no-index")
            || args.contains(&"--quiet")
            || args.contains(&"-q"))
        && errors.is_empty()
    {
        return Ok(output);
    }
    ensure!(status.success(), "Git {status} · {}", errors.trim());
    Ok(output)
}

fn bounded(reader: impl Read) -> Result<String> {
    let mut bytes = Vec::new();
    reader.take(MAX_OUTPUT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_OUTPUT,
        "Git output too large. Select a smaller comparison"
    );
    String::from_utf8(bytes).context("Git output contains non-UTF-8 paths or content")
}

/// Harness currently persists these exact unified patches in the result of
/// successful file tools. Never infer history from user text or edit inputs.
pub(super) fn receipts<'a>(
    target: &str,
    rows: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
) -> Result<Comparison> {
    let rows: Vec<_> = rows.into_iter().collect();
    let selected = rows
        .iter()
        .position(|row| row.0 == target && !target.is_empty())
        .context("This turn is no longer loaded")?;
    let starts_turn = |row: &(&str, &str, &str)| {
        row.1 == "user" || row.1.starts_with("Automation ") || row.1.starts_with("Agent ")
    };
    let start = rows[..=selected]
        .iter()
        .rposition(starts_turn)
        .context("Load the beginning of this turn to see its file changes")?;
    let mut diff = String::new();
    let mut count = 0;
    for &(_, role, text) in rows[start + 1..].iter().take_while(|r| !starts_turn(r)) {
        if role != "tool" || !matches!(text.lines().next(), Some("edit" | "write" | "apply_patch"))
        {
            continue;
        }
        let Some((_, raw)) = text.rsplit_once("\n\nFile diff:\n```diff\n") else {
            continue;
        };
        let patch = raw
            .trim_end()
            .strip_suffix("```")
            .context("Incomplete historical patch")?;
        let mut lines = patch.lines();
        ensure!(
            lines.next().is_some_and(|s| s.starts_with("--- "))
                && lines.next().is_some_and(|s| s.starts_with("+++ ")),
            "Invalid historical patch"
        );
        ensure!(
            diff.len() + patch.len() <= MAX_OUTPUT as usize,
            "Turn diff too large"
        );
        diff.push_str(patch);
        count += 1;
    }
    ensure!(
        count > 0,
        "No recorded file changes in this view. Load full history to include tool results."
    );
    Ok(Comparison {
        basis: format!(
            "Turn diff · {count} recorded file change{}",
            if count == 1 { "" } else { "s" }
        ),
        diff,
    })
}
