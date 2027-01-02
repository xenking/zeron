//! Project operations use the attached session's host and its current grants.
//! A stale digest, HEAD or porcelain status must never trigger a blind retry.
use super::{JcodeChat, Result, api, err, host_error};
use api::{SessionGitAction as Git, SessionGitResult as Response};
use sha2::{Digest, Sha256};

#[derive(uniffi::Record)]
pub struct JcodeFile {
    path: String,
    text: String,
    truncated: bool,
    edit_digest: Option<String>,
}

#[derive(uniffi::Record)]
pub struct JcodeChange {
    path: String,
    status: String,
}

#[derive(uniffi::Record)]
pub struct JcodeChanges {
    branch: Option<String>,
    head: String,
    files: Vec<JcodeChange>,
    omitted: u64,
    can_stage: bool,
}

#[uniffi::export]
impl JcodeChat {
    pub fn project_file(&self, path: String) -> Result<JcodeFile> {
        let file = self
            .client
            .read_file(&self.id, &path, Some(128 * 1024))
            .map_err(host_error)?;
        let mut edit_digest = None;
        if !file.truncated
            && file.size == file.content.len() as u64
            && self.client.supports(api::SESSION_FILE_REPLACE)
        {
            let digest = format!("{:x}", Sha256::digest(file.content.as_bytes()));
            if self
                .client
                .replace_session_file(&self.id, &path, &digest, None)
                .is_ok()
            {
                edit_digest = Some(digest);
            }
        }
        Ok(JcodeFile {
            path,
            text: file.content,
            truncated: file.truncated,
            edit_digest,
        })
    }

    pub fn save_file(&self, path: String, digest: String, content: String) -> Result<()> {
        self.client
            .replace_session_file(&self.id, &path, &digest, Some(content))
            .map_err(host_error)
    }

    pub fn has_git(&self) -> bool {
        self.client.supports(api::SESSION_GIT_VIEW)
    }

    pub fn changes(&self) -> Result<JcodeChanges> {
        self.git_status(Git::Status)
    }

    pub fn diff(&self, expected_head: String, path: String, staged: bool) -> Result<String> {
        let action = Git::Diff {
            expected_head,
            path,
            staged,
        };
        match self
            .client
            .session_git(&self.id, action)
            .map_err(host_error)?
        {
            Response::Diff { patch, .. } => Ok(patch),
            _ => Err(err("Expected a diff from the project")),
        }
    }

    pub fn update_index(
        &self,
        expected_head: String,
        path: String,
        status: String,
        stage: bool,
    ) -> Result<JcodeChanges> {
        self.git_status(if stage {
            Git::Stage {
                expected_head,
                path,
                status,
            }
        } else {
            Git::Unstage {
                expected_head,
                path,
                status,
            }
        })
    }
}

impl JcodeChat {
    fn git_status(&self, action: Git) -> Result<JcodeChanges> {
        match self
            .client
            .session_git(&self.id, action)
            .map_err(host_error)?
        {
            Response::Status {
                branch,
                head,
                changes,
                omitted,
            } => Ok(JcodeChanges {
                branch,
                head,
                files: changes
                    .into_iter()
                    .map(|c| JcodeChange {
                        path: c.path,
                        status: c.status,
                    })
                    .collect(),
                omitted: omitted as u64,
                can_stage: self.client.supports(api::SESSION_GIT_INDEX),
            }),
            _ => Err(err("Expected the current project changes")),
        }
    }
}
