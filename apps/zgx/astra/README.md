# Zeron Jcode 0.9.0 for macOS

This fork runs Zeron's desktop interface against Jcode Server.
The application opens `ui/app.luau`, installs session, file and chat bindings,
and renders the standard shell, tab strip, sidebar, composer and work panels.
OpenRig Studio opens in the same tab strip. Jcode details, Git, project
files and Core inspectors use the resizable work panel.
Open a section from the menu or with ⌘K. Closing it returns to the previous workspace.
The internal Rust workspace member and bridge key are called `astra`.

## In 0.9.0

Read the [release notes](RELEASE_NOTES.txt) for what changed in chat and the [Android guide](../../android/README.md) for the companion app.
Local project MCP settings and resources go through a verified Jcode bridge. The desktop no longer starts a separate MCP client.

## In 0.8.3

* **Desktop updates** — check for signed GitHub releases from the application menu or **Settings → About**. Daily checks are on by default while the app is running. Turn them off with **Check automatically**. You decide when to install and restart.
* **Timelines** — the chat name and host share the expanded timeline header. The action column grows with the window.

## In 0.8.2

* **Remote workspaces** — use Git and edit files in each chat on an owner-paired Iroh or SSH host. The host verifies the working directory, session policy and current version of the file. [Setup and limits](REMOTE-FILES.md).
* **OpenRig** — send files to a selected local or authenticated paired Jcode agent. Both Core instances must support file relay. If the agent changes, reopen its conversation before sending.
* **Recovery** — a completed tool turn retains its result across a disconnect during handoff.

## In 0.8.1

* **Settings → About** shows release notes and the SDK revision. Choose
  **Check compatibility** to compare it with the connected server's
  handshake. **Check again** reads the current connection locally.
  A revision mismatch can still allow a working protocol. Reconnect
  after a manual update. Review pending turns and queue holds first.
  Background chats on the same host report holds without exposing their
  message text. **Review queue** only opens the current chat's queue.
* Under [Agent controls](AGENT-CONTROL.md), **Control workspace** lets
  the current session show composer menus, resize the work panel, pin a
  report and request a switch to an OpenRig view. You review changes to
  48 supported preferences and can undo the last change. Grants expire
  with the attachment. Only the user can send, grant access or record.
* **Settings → Appearance** includes an optional Ristretto dark theme,
  local math fonts and formula scaling. **Settings → Jcode** configures
  the composer send key and Escape behavior.
* [Express forms](SURFACES.md) preserve local edits across compatible
  updates. A completed `inline_html` call can show a read-only native
  preview in the chat or in the work panel.

## Build and run

Use an Apple silicon Mac with Xcode (including actool), current stable Rust,
justrust and Python 3.11 or later. Run from the repository root.

```sh
python3 scripts/ci/check-astra.py
scripts/ci/test-zgx.sh rust
scripts/ci/test-zgx.sh tests
scripts/ci/test-zgx.sh ui
scripts/package-zgx-macos.sh
```

Open the printed app in Finder. The local build uses ad hoc code signing
and bundle identifier `io.github.xenking.zeron-jcode`. Packaging fetches
a pinned [Sparkle](https://sparkle-project.org/documentation/publishing/)
archive and checks its SHA-256 and framework signature. Set `SPARKLE_ARCHIVE`
to an absolute path to reuse a downloaded copy. This build does not
include an Apple Developer ID signature or notarization.

### Desktop releases

Install the first updater-enabled build (38 or newer) manually. It checks
`xenking/zeron` on GitHub for the latest stable release with an
`appcast.xml` asset. Reserve GitHub Latest for these releases. An empty
channel has no update to offer. Branch pushes do not install software.
The server, CLI and older Jcode Desktop use separate update paths.

On the release Mac, keep the Sparkle signing key in Keychain under
`io.github.xenking.zeron-jcode`. Existing clients trust its public key.
Do not replace it when rebuilding or put the private key in the checkout.
Increase `package.metadata.zeron.build` in `apps/zgx/astra/Cargo.toml`
for every release. Update the package version and lockfile as appropriate.
Test and commit the changes, then run from the repository root with a
plain text notes file outside the clean working tree.

```sh
scripts/release-zgx-macos.sh apps/zgx/astra/RELEASE_NOTES.txt
```

The printed directory contains a signed feed with embedded notes and
the arm64 ZIP. The script verifies both signatures and the extracted
app. To include the matching signed Android build, set `ZERON_ANDROID_APK`
to its absolute path and `ANDROID_HOME` to the SDK. The script verifies the
Android application ID, version, ABI, alignment and pinned signer.
To publish the approved tip of `main` on GitHub, run the same
command with `--publish` on the signing Mac with GitHub CLI access.
That flag rebuilds from source and creates a GitHub Release containing
the verified assets and SHA-256 checksums. A local dry run does not publish or move any tag.

### Testing

Tests use disposable profiles and synthetic loopback peers. Set
`ASTRA_TEST_RENDER` to an existing directory for Metal captures.
The opt-in tests create sessions, edit queued prompts and answer requests
in disposable environments. Never point them at a working profile.
The separate Hello test reads the local bridge identity and pings it
without requesting its session list. The Iroh integration test requires
a dedicated local relay and disposable certificate. Only the test build
can trust that certificate, and only in its marked test directory.

Run `python3 -BI astra/fixtures/stored_result.py /path/to/jcode` from
`apps/zgx` with a daemon built at the pinned revision. The fixture verifies
the bytes returned to the result card, then checks the response after
the file is removed. Pass `--legacy` with an older daemon to check preview-only
behavior.

Run `python3 -BI astra/fixtures/voice_live.py /path/to/jcode` with Bun and the
pinned server. The native window uses synthetic PCM and a loopback Soniox
peer. It covers revised words before Stop, cancel, a delayed result discarded
before a new recording, insertion, Undo and the one-minute limit in a restored
feedback card. Test builds cannot open the physical microphone.

Run `python3 -BI astra/fixtures/local_start.py /path/to/jcode` from
`apps/zgx` to test launch, reconnect, manual start and reuse of a running
daemon in a disposable macOS sandbox with no network access.

## Connect

When Zeron opens on **This Mac**, the focused chat connects automatically.
Zeron checks for an existing local API or compatible Jcode app bridge.
If both are absent, it opens a private API using the installed Jcode
executable, reusing the local daemon when available. Background tabs
stay idle until needed. Disconnect keeps the host offline for this run
until you connect again.

Choose **Connect to Jcode** in the lower left to retry, or **Start Jcode**
if the API is missing. Remote hosts, custom profiles (`ASTRA_PROFILE`),
socket overrides and managed tabs require an explicit connection.

Zeron looks for the Jcode launcher in `~/.local/bin`, Jcode.app,
`/opt/homebrew/bin` and `/usr/local/bin`. Explicit sockets have no fallback.
Use the **Local** row (or the connected machine name) in the lower left
or **Jcode → Connections** to choose another profile, enter an existing
session ID, or connect to a trusted Iroh endpoint using your Jcode identity
and relay policy.

For SSH, use an existing alias or `user@host`. The Jcode SDK uses
non-interactive SSH with strict host-key checking. Configure authentication
and the remote Jcode stdio bridge first. The client does not install remote
software or fall back to this Mac. Secondary channels for an open SSH tab
reuse its authenticated connection. The tab owns the SSH connection and
only the main chat advertises interactive cards. If it drops, reconnect before
trying again. Use **Save profile** to keep a profile and
**Set default** beside a machine to choose the destination of ⌘N.
A session and its permissions always stay on their original host.
When available, the server identity also scopes private session drafts,
reading positions and removed queue entries. Older peers without an
identity can only be distinguished by their configured address.

### Tabs on another laptop

Connect to the other laptop's Jcode Server using its trusted Iroh profile.
Under **Tabs on …**, click a chat to open it, or choose **Open all** to bring
in its open tabs without changing focus. Opening a list does not attach to
each chat. Use Ctrl+Tab and Ctrl+Shift+Tab to cycle the tab strip.

On a server with `desktop_activity_v1`, one subscription carries the
shared layout, drafts and the set of busy sessions. A background tab
loads its history on selection or when a turn starts. After 30 seconds
of inactivity it can release its transcript and stream. The client keeps
visible panes and sessions with work in progress attached. Examples include
pending approvals, queued prompts, active terminals, open files and control
grants. One live attachment per connected machine anchors the subscription.
A busy chat that has only been listed gets a status indicator. The client
connects to that chat only once you open it.

The session streams and the subscription use one QUIC connection per Iroh
peer under the same identity and relay policy. Servers without the activity
capability keep opened sessions attached until closed or disconnected.
[Reproduce the mixed workload and the delayed wake test](fixtures/compare_tabs.md#idle-tabs-and-remote-activity).

Full-access local and Iroh clients share the machine's `zeron-tabs` space.
Saving a chat draft also saves its text, pasted blocks and supported inline
attachments to that server. Anyone with owner access to the same host can
read them. An explicit **New chat** appears even before typing. An empty startup
placeholder stays local. A compose tab can carry a model, effort and insertion
point. A new tab can also open in a project already listed by that same server.
Both devices check the project against the host catalog before using it.
Account selection, credentials, local attachment paths, additional folders,
parked drafts, unsent voice previews and OpenRig-controlled sessions stay out
of the document. Sending always takes a separate user action. Disconnect to
stop the live subscription.

Moving, splitting or closing an open tab updates the shared layout. A partial
open keeps the other tabs intact. Nested horizontal and vertical splits need
`desktop_splits_v1`. On older servers the client uses horizontal rows.
`resolve_sessions_v1` lets the client look up older sessions beyond the
first 256 entries. Missing, archived or managed chats are omitted.

Jcode stores the shared layout and drafts in the server's
`desktop-state-v1.sqlite3`. Each write checks the affected keys' revisions.
Activity changes are transient. Zeron keeps its own window and draft files
in the local profile. It never copies SQLite database files between devices.

After a disconnected edit, reconnect to the same server. If both versions
changed, compare the incoming draft in the composer, then choose **Keep mine**
or **Use shared**. A tab closed elsewhere stays local while focused, running
or holding a draft, terminal or open file. Opening it from the sidebar or
choosing **Open all** keeps the retained draft private. Choose **Share again**
to put it back on the server.
A private compose draft restored without a confirmed server or a shared
record stays on this device. Confirm the destination before choosing
**Share again**. Editing text on one laptop preserves the other laptop's
last shared model and effort until you choose a different setting.
The window remembers the last known tab titles in the private local profile.
Shared state allows up to 256 entries and 16 MiB per host
space. The 4 MiB limit per entry includes encoded attachments. A draft that
cannot be shared remains in the private profile.

### Import from Jcode Desktop

On a compatible connection **Restore Desktop tabs** reads the host's Desktop
state once. It can bring over sessions, folders, draft text, pasted text
blocks and inline PNG, JPEG, GIF or WebP images. Each row of new panels becomes
a native split with the saved proportions, up to six panes per split. Local
drafts and existing groups keep their contents and geometry.

New chats keep the model and reasoning effort when the source Desktop wrote
them. Connecting checks the selection against that host. A missing route
holds the first message for review. Open sessions keep their server settings.
Invalid chips, file references and unsupported media skip that panel.
Zeron keeps the original bytes in the private draft store. Animated GIF and
WebP frames count toward the shared limit of 64 frames and 32 million pixels
per restore. Animated WebP also has a 4-megapixel canvas limit. Restore never sends
the prompt or writes to GPUI's `desktop` space. Imported chats become ordinary
Zeron tabs and follow the host's sharing rules described above.
Run `python3 -BI astra/fixtures/desktop_restore.py /path/to/jcode` from
`apps/zgx` to verify an isolated import with the embedded API bridge.

Choose a session in the sidebar or a project for a new draft. Only send
to a server and model you intend to use. The server owns execution, queues,
permissions and transcript history. Disconnecting drops the active history
from the view. Check the server history before dismissing an uncertain send.
A managed seat opens in read-only mode. Eligible OpenRig requests have
actions in the chat. **Jcode → Core requests** lists pending requests across seats.

| Action | Shortcut or menu |
| --- | --- |
| New chat, open a project | ⌘N, ⇧⌘N |
| Search | ⌘K |
| Connections | ⇧⌘H |
| Fleet and Inbox | ⇧⌘F and ⇧⌘I |
| Toggle Files, save an edited file | ⌘E, ⌘S |
| Terminal | ⌘J, then Start terminal in an owned local checkout |
| Message navigation and bookmark | ⌥⌘↑, ⌥⌘↓ and ⌥⌘B |
| [Session trace](TRACE.md) | ⌥⌘T or the clock in the chat header |
| History and recorded patches | Jcode → Turn results and diffs |
| [Agent controls](AGENT-CONTROL.md) | Jcode → Agent controls |
| Hide the current panel | ⌘. |
| Voice and Jcode preferences | ⌘, |

## OpenRig

Open **Inbox** (⇧⌘I) or **Files** in the sidebar. The OpenRig menu in
the header switches sections. Escape follows a link back or returns to
the previous chat. No connection is made to Studio at startup.

- **Inbox**, **Your replies**, **Sent to agents** and **Agent messages**
  use Studio. Pick the recipient before sending a new request. Studio
  accepts text and links to shared files. Binary uploads are unavailable.
  A pending delivery is never retried automatically. Check the thread
  before resending. Comments and dictation go into the current draft.
- **Press** displays local reading copies and internal links. Scripts and
  remote assets stay inactive. **People** and **Agents** show the Studio
  directory. A local seat can show its conversation and linked requests.
  This does not sign into a seat or grant control of a managed chat.
- **Files** uses shared roots from Core. ⌘E still opens project files.
  Folder pins and in-progress edits live in this window. A paired host
  must be available through the selected local Core. To save, choose Edit
  and Save on a writable text file up to 256 KiB. A changed revision stops
  the save. Compare the latest copy before discarding a draft.
- The optional top-level `studio` key in `profiles.json` defaults to
  `http://127.0.0.1:9440`. Use a trusted loopback origin without a path
  or credentials. Core defaults to `http://127.0.0.1:7433`. Keep both
  running separately. Studio never borrows the Core bearer token.

For the opt-in window tests, point `ASTRA_TEST_FILES_LAUNCH` at a checkout
of OpenRig with its build dependencies installed. Set
`OPENRIG_STUDIO_TEST_DIR` to its `packages/studio` folder. Run from
`apps/zgx` with Bun available. Tests use disposable data and local services.

```sh
justrust test --local="Native macOS windows" --locked --rerun --bin astra -- studio_ --ignored --test-threads=1
```

## Working in chat

While a turn is running, use the delivery menu below the composer or
**Settings → Composer → Send during a turn** to choose a default on this
device. **Queue** waits until the agent finishes and sends messages in order.
**Steer** provides input at the next step without cancelling the current work.
**Interrupt** stops the turn and sends the new message. With no turn running,
sending always starts a normal turn.

Use the controls above the input to edit, remove or change the delivery
of a pending message. Drag within a group to reorder. **Interrupt & send all**
sends the available messages from both groups together in server order.
Messages on hold stay in the queue.

* Add a project from the sidebar to open a separate draft. The folder
  button in the chat header adds a context folder to the current local
  draft. It sends the path as context with the next message. Removing
  a folder only updates future messages. Click a branch or the change
  count to choose a repository. The main working folder stays unchanged.
* Click the model below the composer. The selected row shows the effort
  levels and speeds supported by that route. One bolt selects Fast, two
  select Super Fast. Click the active bolt again for standard speed. In the toolbar, the
  effort icon and active bolts open separate menus. Standard hides the bolts.
  If the provider reports a different speed for the last reply, hover
  over the bolt to see it. An unverified tier may cost extra. Availability
  depends on the selected model and credential. The paired Jcode server
  restores the speed from this chat when you reconnect. Older servers
  may show Standard after a restart even when acceleration is still active.
  Select **Routing & limits** to inspect account quotas in the same menu.
  **In use** marks the serving account. **Pinned** indicates a manual choice.
  Search by account or provider. Quota cards include accounts that cannot
  serve the selected model. Only compatible routes can be selected.
  **Auto account** releases a pinned account for this chat. Use **Refresh
  from providers** to check balances explicitly. Missing limits stay unknown.
  Global fallback policies and saved resets are read-only here.
  The server creates a session on first send. If it rejects a setting,
  review the held draft and choose an available route before sending.
* On supported ChatGPT sessions, choose **Persistent** to set the time
  for future turns. Select a preset or enter minutes and press Return.
  Jcode accepts 1 to 1440 minutes and defaults to 24 hours. A change
  stays in this chat. Older hosts and other routes keep their own limits.
* Right-click a tab to open it beside the active conversation. The
  keyboard follows the selected pane. A narrow window shows one pane
  until there is room for the group. Relaunch restores the layout and
  focused chat. For remote hosts, connect to load sessions and questions.
* Drag the edge of a scrollable panel above the editor to change its
  height. Drag the inside edge of the right panel to change its width.
  The grip appears on hover. Double-click the grip to reset it.
* Click the context ring for the current count and compaction threshold.
  Expand **Breakdown** for categories, conversation parts and tool results.
  Where Jcode supports it, drag the marker on the usage bar or click
  **Compact at** and enter an exact token count.
* Paste or drop a file at the cursor. The plus sits on the left in chat.
  Narrow panes and feedback forms group it with the microphone on the
  right. The plus moves above the microphone when both fit. Click a
  thumbnail or file name to inspect the stored copy over the chat.
  Drag the left edge to resize the preview. Both chat columns stay put.
  Zeron remembers the width across launches and fits the image as you
  resize. Use the arrows to switch attachments and Escape to close.
  Staged draft images can be opened before reconnecting. Images from
  server history require the original live connection.
* Type **@** to search files on the selected host. In a reply, clicking
  a supported workspace link previews the file and highlights any linked
  range. Choose **Open in editor** to work on it in the Files panel.
  In local chats, click an exported video or document to open it in its
  default application. Right-click to **Show in Finder**. Supported paths
  can also appear in inline code or quotes. A remote session cannot open a
  file on this Mac by mentioning an absolute path.
* A pending question temporarily replaces the composer. Switch between
  pending questions without losing the separate drafts. For long choices,
  click the title to preview the details and the box to select the answer.
  Details move under the choice in narrow windows. Choose
  several options when allowed, add a comment to a choice or type your
  own answer. Use **Review** to revisit a question before submitting.
  When a verified host offers the same pending question after a restart,
  the private Zeron profile restores your selections, notes and attachments.
  Files and notes follow their options. Changing your selection leaves
  the other choices available for editing and out of the submitted answer.
  A new revision or a different session cannot reuse that draft.
  Reopening never submits it. Responding or discarding clears the draft
  once the server retires the request.
  You can expand Jcode [forms and reports](SURFACES.md) or pin one next
  to the chat. The current tab, selections and feedback follow the report.
* The server advertises supported attachment types. Older hosts may allow
  images only in answers, or show saved names without a preview. Plain
  text previews are limited to 1 MiB. Other binary files show their size.
  OpenRig messaging accepts files only on a verified local Jcode route.
* Open the menu beside a chat title to rename it, move it to a
  collection or copy the session ID. The sidebar shares the same menu. **Active** shows work in progress and requests
  that need a reply. Branches connect agents to their visible parent.
  Each agent row has a role name and icon.
* Click the agent count below a reply to open linked work. In OpenRig
  **Work**, filter by owner and state. Inspect a workflow to open the
  current executor. **Back to Fleet** returns to that seat when it can
  be matched to a single verified route.
* **Full** and **Clean** hide system reminders, wake events, compaction
  records and marked scratch text. Both show decisions and session errors.
  **Full** shows messages and calls in order, even after a restart. Open
  individual calls to inspect them. Adjacent setting changes share one row.
  **Clean** hides setting changes and failed calls, even in expanded work.
  Hover over the reply time to inspect a turn's duration. Select text and use ⌘C to copy it.
  Change the default
  in **Settings → Jcode → Clean chat by default** or switch one chat from
  its header.
* In **Clean**, open **Worked for…** to read progress and tool calls above
  the answer. Decisions, attachments and replies with links remain visible
  even if the agent keeps working after delivering a file.
  When elapsed time is unavailable the disclosure shows the number of
  steps. The small clock opens the [turn timeline](TRACE.md).
  While the agent works, use the clock in the header for live activity.
  Only a jump to a message, tool or diff leaves a return link in the chat.
* Use `/cls` or `/clear-view` to hide the messages on this connection and
  remove this chat's bookmarks. **Earlier messages** brings the hidden
  messages back. The server history stays intact.
* Expand a tool to inspect its output, error and nested calls. Open **Source**
  or **Arguments** for input. Expand a batch step to see its command,
  output and attached image. Right-click the output itself to copy it.
  A saved preview and a fully loaded result have distinct commands.
  **Turn diff** opens the changes recorded for that turn. **Back to
  result** returns to the call.
* **Connections** lets you copy unsent text and its pasted blocks to a
  new tab on another host. Existing drafts stay in place. The project,
  file attachments, model and skill choices belong to the original host.
* **Turn results and diffs** shows collapsed tool calls, individual Code
  Mode steps, task output and recorded changes. For a saved tool output,
  **Open stored result** first checks the pages already in this session.
  A verified local owner using a server with `stored_result_v1` can also
  request up to 1 MiB of UTF-8 text on demand. The original successful call,
  read permission, size and digest must match. This never starts a turn.
  On older or remote connections, incomplete results keep the preview.
  Memory contents are hidden until explicitly revealed.
  Switching away from that chat restores the hidden view.
* Type `/btw` and a question for a separate topic on the selected host.
  **Follow-up** continues the same topic. **Open in sidechat** opens its
  transcript. Return to the parent to resume its draft.
* Use the mode icons to open **Modes** directly, or **+** for the full
  menu. **Modes** pins a mode,
  **Skills** queues a skill for the next message and **MCP** lists the
  servers and tools reported for this session. Expand a server in place.
  Older hosts may expose only a total. A verified local Jcode bridge can
  show cached project servers without connecting or importing settings.
  Refresh and resource requests may start the selected server. Review
  its configuration and the resource before enabling or attaching it.
  Startup changes apply to new sessions in this project.
* In Skills, Modes and MCP, the arrow beside search takes you back to
  **Add**. Skills show the package or source reported by this session's
  host. Search by name, package, path or description. Expand a name in
  **Skills** for its description and location. The plus applies it to the
  next prompt. The pin applies to the session.
* Hover over a skill suggestion above the draft to read the reason.
  The play button applies it to the next message. Dismiss it with × or
  mute suggestions for this session. **Resume skill suggestions** in
  **Skills** turns them back on.
* Expand a tool to see its input and output. Batch results appear with
  the corresponding calls when the boundaries are unambiguous. Otherwise
  the combined result stays available. Select **JSON** on a task list for
  the complete report. Right-click an output for the original text.
* In the model picker, the highlighted row includes the available reasoning
  levels, speeds and favorite star. Hover a symbol for its name. Persistent
  reasoning has a separate duration editor when the server offers one.
* Expand an [interactive reply](SURFACES.md) in place to inspect details.
  Use the microphone inside a feedback field to dictate into that field.
  Review the text before submitting. Closing the field invalidates its
  recording target.
* Click the microphone or press ⌘D in a supported field. Eight bars follow
  your words and stay beside Stop when space runs out. Their height adapts
  to recent speech peaks. Audio samples pass through at the original level.
  Stop finishes the recording, and the small spinner indicates
  that Jcode is completing the transcript. Escape cancels dictation.
  The final words replace the selection in the original draft or feedback
  field in one edit. Use ⌘Z to undo it. The × beside Stop cancels capture.
  Sending a message or answering a question remains a separate action.
* **Settings → Voice → Live dictation** applies to This Mac when the Jcode
  executable's built-in API bridge advertises `transcribe_stream_v1`
  and the connection can verify the identity of the local server.
  In Live mode audio goes to Soniox as you speak. Underlined words can
  change. Cancel discards the text and stops further capture. Audio already
  received by the service cannot be recalled. Disable Live to send audio only
  after Stop. Older servers and remote hosts use this latter mode.
  OpenRig requires choosing a personal voice host for each recording.
  At one minute a live recording finishes automatically in the original
  field. A local clip stops recording and waits for Stop or Cancel.
  Switching chats or opening Settings stops capture. Closing a different
  tab leaves it running. Live failures never trigger a second upload.
  Changing the shared provider requires confirmation.
* To use account dictation, choose **Settings → Voice → Transcription
  service → Jcode subscription**, save and reconnect Jcode. The account
  belongs to the server. Auto never selects a subscription. Audio is
  submitted after Stop. **Record again** starts a new recording in the
  same field. Dismiss an error to keep editing without uploading anything.
* After a bridge restart the client reconnects to the selected host.
  An uncertain send still needs review. Reconnecting never resends it.
* A session in use by another owner can show saved history while waiting.
  Closing the tab stops retries. Failed handshakes never switch hosts.

## Private profiles

The default directory is `~/Library/Application Support/Zeron Jcode`.
Use `ASTRA_PROFILE` with an absolute path for a separate development profile.
The application keeps personal draft text, staged files, preferences and
bookmark identifiers, saved profiles and the pane layout there. Treat the directory as sensitive. It must be
owned by you with mode 0700. An optional `profiles.json` must be mode 0600.
This Mac is always present. The following example shows extra entries.
Replace all example values and omit any section you do not use.

```json
{
  "core": "http://127.0.0.1:7433",
  "hosts": [
    {
      "name": "Lab",
      "profile": {"kind": "local", "socket": "/absolute/path/to/api.sock"},
      "self_host_id": "lab-host"
    },
    {
      "name": "Remote",
      "profile": {"kind": "iroh", "target": "endpoint-id", "relay_urls": ["https://relay.example"]},
      "self_host_id": "remote-host"
    }
  ],
  "seat_routes": [
    {"host_id": "lab-host", "endpoint": "executor-label", "executor_host_id": "remote-host"}
  ]
}
```

The local Core origin defaults to loopback. Explicit executor aliases are
trusted operator settings. A Core response cannot grant a new connection.
A paired profile requires HTTPS. A revoked credential is blocked across
restarts. Pair the device again, update the token in the private profile
and relaunch the app. For local development only,
`ASTRA_DEBUG_LOOPBACK=1` also permits HTTP on a literal loopback IP.

## Local diagnostics

To investigate a problem, open **Settings → Jcode → Local diagnostics → Show
in Finder**. The journal is on by default in this build. Turn it off here to
keep the setting across restarts. **Clear** removes both segments while
preserving the setting. No records are sent anywhere.

Inside the private profile, `diagnostics/events.jsonl` and the older
`events.1.jsonl` each hold up to 256 KiB. The journal records UTC epoch
milliseconds, build version, fixed event codes, counts and elapsed times.
It omits keystrokes, messages, audio, paths, identities, tokens and raw
errors. Gesture times measure local dispatch. Connection and running-state
times measure the transitions the window observed. A send or choice records
an attempt, never a server receipt. For call details use the chat trace.

Switches between work panels and settings record a fixed category only.
Fleet, Inbox and Work have separate codes. Mail, Press and shared files
record completion or a notice without the contents. Typing and rendering stay silent.
Repeated codes within five seconds share one summary with a sample count
and maximum duration. A bounded queue can drop events under load. Closing
the window drains it. A hard kill can lose the most recent events. A second
writer or unsafe directory leaves diagnostics unavailable without blocking chat.

## Limits

This is a test build. Check the selected host and session before a write.
[Remote edits and Git](REMOTE-FILES.md) need separate grants from the
attached Jcode bridge. Older servers retain supported file previews.
A branch grant shows HEAD. The optional view mode enables Git status
and diffs, and index mode permits single-file staging and unstaging.
Extra context folders allow inspection, including local Git diffs.
Terminal access requires an owned local working folder. A restored
terminal panel starts a new shell only on request.
Local file replacement checks the loaded version and preserves mode bits. It
does not transfer extended attributes or ACLs. Capabilities and the
effective account, limits and model come from the running server.
Model availability, microphone permissions and provider transcription
need verification on the intended setup. There is no automatic cutover.
Quit this app and use the previous client to return.

## Native chat acceptance

Run from `apps/zgx` with a disposable directory in `ASTRA_TEST_RENDER`
to save the native screenshots. The fixtures contain synthetic messages.

```sh
ZGX_OFFSCREEN=1 ZGX_NO_ACTIVATE=1 ZGX_CLIPBOARD=memory justrust test --local="Native Zeron chat" --locked --rerun --bin astra -- transcript:: sidebar:: layout::tool_result desktop::acceptance::content:: desktop::acceptance::timeline:: desktop::acceptance::projects:: ui_tests::skill_hint:: ui_tests::skills::native_skills_ harness::routing_tests::menu:: --test-threads=3
```

| Fixture | Check before shipping |
| --- | --- |
| `skill-hint-1320`, `skill-hint-664`, `skill-hint-overflow` | Apply, dismiss or mute a suggestion and inspect the reason above the draft. A suggestion or pending pin never counts as an alert. A real error takes priority. Change tabs between pointer down and up without accepting either suggestion. |
| `skills-advice`, `skills-advice-expanded`, `skills-catalog`, `skills-filtered`, `skills-search-narrow`, `skills-details`, `skills-draft` | Keep search fixed, filter by description, and expand a row for its complete text. Each skill and its primary action appear once. Check pin, cancel, mute and resume. Retain typed drafts and distinguish a single use from a confirmed pin. |
| `picker-inline`, `picker-inline-narrow`, `picker-inline-compact`, `picker-inline-switched`, `model-astra` | At 1320, 760 and 664 px the highlighted model has one centered row and no checkmark. Keep icons, speed and star independently clickable. With the filter active, an external selection moves the controls to the new row. Collapse the effort label as space runs out. Check the duration field only for Persistent. |
| `composer-skills`, `composer-modes`, `composer-mcp` | Check Back next to search, package badges, keyboard return and preservation of the draft. |
| `picker-fast-only`, `picker-fast-on`, `picker-ultrafast-on`, `picker-limits`, `picker-routing-pinned` | Toggle each supported speed off. Verify account status and limits, refresh without moving the menu and return to the filtered model list. |
| `tool-source-shell-js`, `tool-batch-json`, `tool-todo-list`, `tool-todo-json` | Check highlighted code and JSON, original clipboard text, nested results, long numbers, task status and extra sections. |
| `tabs-compact-hover`, `tabs-status-hover` | Keep the leading icon visible. Close appears on the right on hover, after any status. Compare neighbor positions and spacing with idle tabs. Only a clipped title fades at its right edge and the final letters become visible when scrolling ends. |
| `history-folded`, `history-unfolded` | Reopen existing history in both modes. Full lists work in order. Clean offers one disclosure. The final answer appears once. Switching modes preserves the draft and reading position. |
| `deliverable-full`, `deliverable-clean` | Switch Full → Clean → Full → Clean with an Ask, tools on both sides, a file link, later checks and a second answer. Repeat with a home-relative path in inline code. The decision, file, follow-up and draft survive every switch. Reopening work restores calls in their original positions. |
| `transcript-document-menu` | Click local links, quoted and inline paths, including spaces and percent escapes. Check Open and Show in Finder target the same file. Exercise missing files, remote paths and executable exclusions. |
| `trace-replay-centered`, `trace-narrow-detail` | Play at 25× past the first viewport. The playhead and active row stay in view together. Pause and resume beside the slider. Close the detail without closing the timeline. |
| `trace-hover-scroll`, `trace-filter-options` | Scroll under the pointer without moving it. The tooltip follows the new row. Keep focus inside the timeline and keep the sidebar stationary. Filter names fit. No repeated clock source labels. |
| `history-full`, `history-chat` | No internal XML, wake, compaction or empty rows. Retain settled answers and fenced examples. A failed command only appears in Full, including after expanding the work in Clean. |
| `tool-receipts`, `tool-lines`, `tool-batch` | Check live and replayed results. Icons, subject, time and duration line up. The chevron follows the subject. A thin guide connects indented calls. Long output scrolls inside the result. Reveal source. No ellipsis or copy bar. Right-click the output to copy the preview or full output. |
| `history-failover` | One expandable route change in Full. Both views keep the worker limit error and its diagnostic. |
| `fleet-restored`, `fleet-live` | Confirm Press Editor, QA Verifier and Orchestrator have distinct glyphs and tints. Nested workers retain their tree and identity after reconnect. |
| `03-split`, `04-background-ask` | Verify focus, reply order, queue, attachment, draft and scroll position through a two-project restart. |
| `queue-steer` | Steer guides the next step without cancelling work. Interrupt stops the turn and sends the selected message. A late click after delivery must not stop the new answer or duplicate the prompt. Resume held messages before sending. |
| `message-times`, `turn-time` | Clocks sit below prompts, replies and answered cards on the right. Full transcript always shows them. Clean chat reveals them on hover without moving the text. Selected text copies without metadata. Never fabricate missing historical times. |
| `source-anthropic`, `source-openai` | Check account models through the parent provider and the specific account. An ambiguous ID must use an explicit route. |
| `sidebar-managed-projects`, `sidebar-personal-projects` | Switch from a personal chat to a managed seat and back. Other projects remain available on the same verified host. Preserve the draft and exclude a foreign machine. |
| `tabs-hover`, `header-hover` | Check role and model identity, horizontal reveal of long titles and wrapped tooltips. For paged history, use a matching first owner prompt preview only. Preserve custom names. Never use a draft or a later page as the original prompt. |
| `composer-pinned-modes`, `composer-add` | Mode glyphs open Modes directly. The plus button opens the full menu. |
| `decisions-chat`, `decisions-narrow` | Check a saved Ask with two questions, choices, a comment and free text, a legacy receipt and a declined request. Each is a read-only decision. Pending questions still use the interactive composer. |
| `tabs-background-requests`, `tabs-adjacent-badges`, `tabs-compact` | A routed question takes priority over running state on both surfaces. Check live, background and grouped tabs. Short tabs fit the title and hovering never displaces neighbors. |
| `machine-sidebar-first`, `machine-sidebar-second` | Switch between partial catalogs on the same verified host. Row order follows activity and stable IDs, independent of focus. Check the gap below Files. |
| `image-turn-final`, `r1-02-trace` | A preview followed by another call has no interim trace or blank row. Show a single disclosure only for a completed turn in Clean. Follow a live diff from the header and return without disturbing a second draft. |
| `tool-batch-commands`, `tool-batch-images`, `tool-standalone` | Expand each child separately. Confirm its input and matching output, code, image and time. Ambiguous boundaries must never attach output to an unrelated call. No raw protocol dumps in the transcript. |
| `chat-actions`, `17-connections-832`, `17-connections-1320` | Check title actions, no single-pane grip, one footer and one row per profile, default management and no server internals. Check both widths and retain unsent drafts. |
| `accounts-wide`, `accounts-narrow`, `picker-refreshed`, `routing-reasons` | Check remaining quota, reset times, unknown and exhausted windows, search, pin and automatic routing. Incompatible accounts show usage without a route action. Refresh requires a click. |
| `cold-tab-restored` | Restart on a personal chat with sleeping tabs. Match worker labels to the verified sidebar catalog without attaching or sharing those sessions. Never borrow an archived row or the identity of another machine. |
