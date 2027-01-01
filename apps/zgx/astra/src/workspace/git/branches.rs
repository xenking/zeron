//! Branches belong to the local checkout, even before a worker attaches.
use super::{Binding, Status, git, read_status, run_git};
use anyhow::{Result, ensure};

impl Binding {
    pub(in crate::workspace) fn branches(
        &self,
        switch: Option<(String, String, String)>,
    ) -> Result<(Status, Vec<String>)> {
        let root = self.owner_root()?;
        let status = read_status(&root)?;
        ensure!(
            git(&root, &["rev-parse", "--show-prefix"])?
                .trim_end_matches('\n')
                .is_empty(),
            "Open the repository root to switch branches."
        );
        let names: Vec<_> = git(
            &root,
            &[
                "for-each-ref",
                "--sort=-committerdate",
                "--format=%(refname:strip=2)",
                "refs/heads/",
            ],
        )?
        .lines()
        .map(str::to_owned)
        .collect();
        let Some((target, branch, head)) = switch else {
            return Ok((status, names));
        };
        ensure!(
            status.head == head && status.branch == branch,
            "The current branch or commit changed. Refresh the branch list."
        );
        ensure!(
            target != branch && !target.starts_with('-') && names.contains(&target),
            "Choose another local branch from the refreshed list."
        );
        // Never guess a remote branch, run a recursive checkout, discard local
        // changes or overwrite ignored files. Git checks conflicts under its lock.
        let directory = self.checkout()?.directory.try_clone()?;
        run_git(
            &root,
            &[
                "switch",
                "--no-guess",
                "--no-overwrite-ignore",
                "--no-recurse-submodules",
                "--",
                &target,
            ],
            Some(directory),
        )
        .map_err(|error| {
            let text = error.to_string();
            anyhow::anyhow!(
                "{}",
                text.split_once(" · ")
                    .map_or(text.as_str(), |(_, reason)| reason)
            )
        })?;
        let current = read_status(&self.owner_root()?)?;
        ensure!(
            current.branch == target,
            "Branch changed again. Refresh the branch list."
        );
        Ok((current, names))
    }
}
