use super::super::RemoteGit;
use super::{Binding, Change, Comparison, Status};
use anyhow::{Context, Result, anyhow, bail, ensure};
use jcode_sdk::api::{SessionGitAction as Action, SessionGitResult as Reply};

impl Binding {
    fn run_remote_git(&self, action: Action) -> Result<Reply> {
        ensure!(
            matches!(self.remote_git, Some(RemoteGit::View | RemoteGit::Index)),
            "Git changes unavailable on this host"
        );
        let write = action.mutates_index();
        ensure!(
            !write || self.remote_git == Some(RemoteGit::Index),
            "This checkout is read-only"
        );
        let reply = self
            .remote()?
            .session_git(&self.session, action)
            .map_err(|_| {
                if write {
                    anyhow!("Index change unconfirmed. Refresh Git before continuing.")
                } else {
                    anyhow!("Git unavailable or checkout changed. Refresh Git.")
                }
            })?;
        self.current()?;
        Ok(reply)
    }

    pub(super) fn remote_status(
        &self,
        op: &str,
        expected_head: &str,
        selection: Option<&Change>,
    ) -> Result<Status> {
        let action = if op == "git" {
            Action::Status
        } else {
            let file = selection.context("Select a changed file")?;
            let path = file.path.clone();
            let status = file.status.clone();
            let expected_head = expected_head.to_owned();
            match op {
                "stage" if file.unstaged => Action::Stage {
                    path,
                    status,
                    expected_head,
                },
                "unstage" if file.staged => Action::Unstage {
                    path,
                    status,
                    expected_head,
                },
                _ => bail!("Action unavailable for this file"),
            }
        };
        let Reply::Status {
            branch,
            head,
            changes,
            omitted,
        } = self.run_remote_git(action)?
        else {
            bail!("No Git status for this checkout")
        };
        Ok(Status {
            branch: branch.unwrap_or_else(|| "Detached HEAD".to_owned()),
            omitted,
            head,
            changes: changes
                .into_iter()
                .map(|c| Change::new(c.path, String::new(), c.status))
                .collect(),
        })
    }

    pub(super) fn remote_comparison(
        &self,
        mode: &str,
        target: &str,
        expected_head: &str,
    ) -> Result<Comparison> {
        let staged = match mode {
            "staged" => true,
            "diff" => false,
            _ => bail!("No recorded diff for this turn"),
        };
        ensure!(!expected_head.is_empty(), "Refresh Git first");
        let Reply::Diff { patch, head } = self.run_remote_git(Action::Diff {
            staged,
            path: target.to_owned(),
            expected_head: expected_head.to_owned(),
        })?
        else {
            bail!("No Git diff for this checkout")
        };
        let basis = if staged {
            format!("{} → index", head.get(..8).context("Invalid HEAD")?)
        } else if target.is_empty() {
            "Index → working tree (tracked)".into()
        } else {
            format!("Working tree · {target}")
        };
        Ok(Comparison { basis, diff: patch })
    }
}
