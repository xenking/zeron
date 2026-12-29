# Files on a remote Jcode session

The project menu shows the branch supplied by the attached host. For a detached HEAD it shows a short commit ID. Open the menu to refresh it. The reply covers the working folder only. The app never infers a clean working tree, a diff count, or a branch for a second folder from this metadata.

1. Open **Files** (⌘E) and choose an existing text file. It opens read-only. Zeron checks whether the bridge accepts this path and version without writing anything.
2. Choose **Edit on host** to enable editing for this file in this tab's current attachment. Closing the connection, rebinding the tab or switching the session clears that consent.
3. Use **Save** or ⌘S. A successful reply updates the saved version. Further edits to that file on this attachment need no further prompt. An agent opening a file or pointing to lines grants no edit permission.
4. On an unconfirmed save the editor keeps your text. **Reopen** reads the host's current version. If it differs, choose **Keep Mine** to keep your buffer or **Reload** to use the host copy. If the bridge rejected the write, choose **Edit on host** again before **Save**. The app never retries automatically. A missing reply can mean a write succeeded.

## Enable only the requested operations

No extra Zeron build flags are required. The Unix Jcode bridge must support Harness API 1.34 and have a private `JCODE_HOME`. Start a dedicated bridge with the approved session ID and its canonical absolute working directory in the corresponding environment variables. Each row is optional and disabled by default.

| Operation | Capability | Session ID | Working directory |
| --- | --- | --- | --- |
| Read branch and HEAD | `session_git_head_v1` | `JCODE_HARNESS_GIT_SESSION` | `JCODE_HARNESS_GIT_ROOT` |
| Replace existing text | `session_file_replace_v1` | `JCODE_HARNESS_EDIT_SESSION` | `JCODE_HARNESS_EDIT_ROOT` |

These are bridge-wide grants for full-access clients attached to that session. The bridge does not distinguish devices. Use a trusted, dedicated connection. Keep the settings out of shared shell profiles and app bundles. To revoke access, stop that bridge and start a fresh one without the corresponding pair. Older or restricted servers retain their existing file preview behavior.

The bridge checks the session record, tool policy and pinned directory before writing. It compares the SHA-256 of the original UTF-8 bytes, then replaces an existing file by a same-directory rename. The directory must be separate from `JCODE_HOME`. Files must be owned, writable, single-link, regular files of at most 1 MiB. Hidden path components, symlinks, special mode bits, NULs and files with extended attributes on Linux or macOS are excluded. Locks are advisory. An uncooperative external writer can race the final check. Custom ACLs are not copied.

Branch lookup needs a regular `.git/HEAD` with either a detached ID or a loose local branch reference. Linked worktrees, packed-only references, non-ASCII branch names and unborn branches may be unavailable. The bridge does not invoke Git or read a remote index.

## Reproduce the paired window check

On macOS, from `apps/zgx`, set `BIN` to the directory holding trusted binaries from the same Jcode revision as the SDK pin. The fixture copies binaries from a user checkout into its temporary directory before launching the sandbox.

```sh
CARGO_NET_OFFLINE=true justrust check --local='A2UI validation on macOS' --locked -p astra --tests -j 3
python3 astra/fixtures/paired_workspace.py "$BIN/jcode" "$BIN/jcode-harness-api-bridge"
```

The fixture creates temporary profiles, a Git checkout, an isolated daemon and two Unix bridges. It denies the runtime processes access to user profiles and external networking. The first bridge verifies default denial. The second checks attachment, branch, commit, path, consent and version checks. The native window test uses the remote editor over the private SDK socket. SSH and Iroh transport are outside this check. No prompt is submitted. Set `ASTRA_TEST_RENDER` to an empty directory to capture the native window.
