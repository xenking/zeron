# Zeron Jcode for macOS

This fork runs Zeron's desktop interface against an existing Jcode Server.
The application opens `ui/app.luau`, installs session, file and chat bindings,
and renders the standard shell, tab strip, sidebar, composer and work panels.
OpenRig, Jcode details and Git share the resizable work panel with Files.
Open a section from the menu or with ⌘K. Closing it returns to the previous workspace.
The internal Rust workspace member and bridge key are called `astra`.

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

Open the printed app in Finder. The local build uses ad hoc signing,
bundle identifier `io.github.xenking.zeron-jcode` and manual updates only.
The package has a single executable. The old upstream application, its
release scripts and the root Rust workspace are outside this build.
Do not use upstream installation instructions for this branch.

Tests use disposable profiles and synthetic loopback peers. Set
`ASTRA_TEST_RENDER` to an existing directory for Metal captures.
The opt-in tests create sessions, edit queued prompts and answer requests
in disposable environments. Never point them at a working profile.
The separate Hello test reads the local bridge identity and pings it
without requesting its session list. The Iroh integration test requires
a dedicated local relay and disposable certificate. Only the test build
can trust that certificate, and only in its marked test directory.

## Connect

Choose **Connect to Jcode** in the lower left. The client uses the SDK socket
or a compatible, already running Jcode app bridge. An explicit socket has
no fallback. It will not launch services. Use **Jcode → Connections** to
choose another profile, enter an existing session ID, or connect to a
trusted Iroh endpoint using your Jcode identity and relay policy.

Choose a session in the sidebar or a project for a new draft. Only send
to a server and model you intend to use. The server owns execution, queues,
permissions and transcript history. Disconnecting drops the active history
from the view. Check the server history before dismissing an uncertain send.
A managed seat opens in read-only mode. Answer its OpenRig requests in Inbox.

| Action | Shortcut or menu |
| --- | --- |
| Search | ⌘K |
| Connections | ⇧⌘H |
| Fleet and Inbox | ⇧⌘F and ⇧⌘I |
| Toggle Files, save an edited file | ⌘E, ⌘S |
| Terminal | ⌘J, then Start terminal in an owned local checkout |
| Message navigation and bookmark | ⌥⌘↑, ⌥⌘↓ and ⌥⌘B |
| History and recorded patches | Jcode → Turn results and diffs |
| Hide the current panel | ⌘. |
| Voice and Jcode preferences | ⌘, |

## Working in chat

* **Connections** lets you copy unsent text and its pasted blocks to an
  empty draft on another host. The original stays in place. The project,
  file attachments, model and skill choices belong to the original host.
* **Turn results and diffs** shows collapsed tool calls, individual Code
  Mode steps, task output and recorded changes. Jcode may supply only a
  tail of the output. Memory contents are hidden until explicitly revealed.
  Switching away from that chat restores the hidden view.
* **Side questions** creates a child on the selected Jcode server. Open
  the parent again and choose Continue topic to reuse the existing child.
* The composer offers one-shot and pinned skills. The Tools panel
  reads local MCP configuration and cached schema data. Explicit refresh
  and resource requests may start the configured server. Review its
  command and the resource before enabling it or attaching bytes.
* Click the microphone again to finish recording. Review the transcript
  inside the composer and choose Insert or discard it. Inserting text
  leaves the draft unsent. **Settings → Voice** changes the shared Jcode
  service on this Mac after confirmation.
* After a bridge restart the client reconnects to the selected host.
  An uncertain send still needs review. Reconnecting never resends it.
* A session in use by another owner can show saved history while waiting.
  Closing the tab stops retries. Failed handshakes never switch hosts.

## Private profiles

The default directory is `~/Library/Application Support/Zeron Jcode`.
Use `ASTRA_PROFILE` with an absolute path for a separate development profile.
The application keeps personal draft text, staged files, preferences and
bookmark identifiers there. Treat the directory as sensitive. It must be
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
A paired profile requires HTTPS. For local development only,
`ASTRA_DEBUG_LOOPBACK=1` also permits HTTP on a literal loopback IP.

## Limits

This is a test build. Check the selected host and session before a write.
Remote Git, remote PTY and remote file replacement are unavailable. Local
file replacement checks the loaded version and preserves mode bits. It
does not transfer extended attributes or ACLs. Capabilities and the
effective account, limits and model come from the running server.
Model availability, microphone permissions and provider transcription
need verification on the intended setup. There is no automatic cutover.
Quit this app and use the previous client to return.
