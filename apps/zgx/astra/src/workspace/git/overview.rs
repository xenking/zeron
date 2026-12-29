//! Small, read-only summaries for the chat's folder strip. No patch bodies,
//! index refreshes or untracked file contents cross the Git process boundary.
use super::{Change, Context, DIFF, Path, PathBuf, Result, Serialize, git, read_status, scoped};
use crate::harness::folders::{LIMIT, directory};
use std::collections::HashSet;

const MAX_CHANGES: usize = 200;
const UNTRACKED_FILES: usize = 64;
const UNTRACKED_BYTES: u64 = 8 << 20;

#[derive(Default, Serialize)]
pub(crate) struct Root {
    pub path: String,
    pub name: String,
    pub primary: bool,
    pub available: bool,
    pub can_browse: bool,
    pub git: bool,
    pub head_only: bool,
    pub branch: String,
    pub head: String,
    pub subject: String,
    pub author: String,
    pub time: String,
    pub changes: Vec<Change>,
    pub added: u64,
    pub removed: u64,
    pub untracked: usize,
    pub partial: bool,
}

#[derive(Default, Serialize)]
pub(crate) struct Overview {
    pub roots: Vec<Root>,
    pub git: bool,
    pub added: u64,
    pub removed: u64,
    pub untracked: usize,
    pub partial: bool,
}

impl Root {
    pub(crate) fn new(path: &str, primary: bool) -> Self {
        Self {
            path: path.into(),
            name: Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(path)
                .into(),
            primary,
            ..Default::default()
        }
    }

    fn last_commit(&mut self, root: &Path, oid: &str) {
        self.head = oid.chars().take(8).collect();
        if !oid.is_empty()
            && let Ok(line) = git(
                root,
                &[
                    "log",
                    "-1",
                    "--no-show-signature",
                    "--format=%an%x00%ar%x00%s",
                    oid,
                    "--",
                ],
            )
        {
            let mut fields = line.trim_end().split('\0');
            let mut next = || {
                fields
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(240)
                    .collect()
            };
            self.author = next();
            self.time = next();
            self.subject = next();
        }
    }

    fn scan(&mut self, total: &mut Overview, seen: &mut HashSet<PathBuf>) {
        let Ok(checked) = directory(&self.path) else {
            return;
        };
        // Context paths are canonical when selected. Do not follow a path
        // that has subsequently been replaced with a link to another folder.
        if !self.primary && checked != self.path {
            return;
        }
        let root = Path::new(&checked);
        self.available = true;
        let Ok(mut status) = read_status(root) else {
            self.partial = root.join(".git").exists();
            return;
        };
        self.git = true;
        self.branch = status.branch;
        self.last_commit(root, &status.head);

        // Count the net change once, including staged + unstaged edits to
        // the same file. A newly initialized repository has no HEAD yet.
        if !status.changes.is_empty()
            && tracked(root, &status.head, |path, added, removed| {
                self.added += added;
                self.removed += removed;
                if seen.insert(root.join(path)) {
                    total.added += added;
                    total.removed += removed;
                }
            })
            .is_err()
        {
            self.partial = true;
        }

        let mut bytes = UNTRACKED_BYTES;
        for change in status.changes.iter().filter(|f| f.status == "??") {
            self.untracked += 1;
            let path = root.join(&change.path);
            let unique = seen.insert(path.clone());
            total.untracked += usize::from(unique);
            let Ok(meta) = path.symlink_metadata() else {
                self.partial = true;
                continue;
            };
            if !meta.is_file()
                || meta.len() > bytes
                || self.untracked > UNTRACKED_FILES
                || !path.canonicalize().is_ok_and(|p| p.starts_with(root))
            {
                self.partial = true;
                continue;
            }
            bytes -= meta.len();
            // Ask Git only for numbers. Binary files contribute no lines.
            let output = git(
                root,
                &[
                    "diff",
                    "--no-index",
                    "--numstat",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-color",
                    "--",
                    "/dev/null",
                    &change.path,
                ],
            );
            match output.and_then(|s| count(s.split('\t').next().unwrap_or_default())) {
                Ok(n) => {
                    self.added += n;
                    if unique {
                        total.added += n;
                    }
                }
                Err(_) => self.partial = true,
            }
        }
        status.changes.truncate(MAX_CHANGES);
        self.changes = status.changes;
    }
}

impl Overview {
    pub(crate) fn inspect(cwd: &str, contexts: &[String]) -> Self {
        let mut result = Self::default();
        let mut seen = HashSet::new();
        for (i, path) in std::iter::once(cwd)
            .chain(contexts.iter().take(LIMIT).map(String::as_str))
            .enumerate()
        {
            let mut folder = Root::new(path, i == 0);
            folder.scan(&mut result, &mut seen);
            result.git |= folder.git;
            result.partial |= folder.partial || !folder.available;
            result.roots.push(folder);
        }
        result
    }
}

fn count(value: &str) -> Result<u64> {
    if value == "-" {
        Ok(0)
    } else {
        Ok(value.parse()?)
    }
}

fn tracked(root: &Path, head: &str, mut add: impl FnMut(&str, u64, u64)) -> Result<()> {
    let empty;
    let base = if head.is_empty() {
        // Hash the empty tree for this repository's hash format, no -w.
        empty = git(root, &["hash-object", "-t", "tree", "--stdin"])?;
        empty.trim()
    } else {
        head
    };
    let mut args = DIFF.to_vec();
    args.extend([
        "--numstat",
        "-z",
        "--find-renames",
        "--ignore-submodules=all",
        base,
        "--",
        ".",
    ]);
    let output = git(root, &args)?;
    let mut fields = output.split_terminator('\0');
    while let Some(row) = fields.next() {
        let mut parts = row.splitn(3, '\t');
        let added = count(parts.next().context("Missing addition count")?)?;
        let removed = count(parts.next().context("Missing removal count")?)?;
        let mut path = parts.next().context("Missing diff path")?;
        if path.is_empty() {
            // With -z, renames have an empty pathname followed by two fields.
            fields.next().context("Missing old path")?;
            path = fields.next().context("Missing rename destination")?;
        }
        add(&scoped(path, "")?, added, removed);
    }
    Ok(())
}
