# Zeron Jcode for macOS

This fork runs Zeron's desktop interface against an existing Jcode Server.
The application opens `ui/app.luau`, installs session, file and chat bindings,
and renders the standard shell, tab strip, sidebar, composer and work panels.
OpenRig, Jcode details and Git use inspectors inside that window.
The internal Rust workspace member and bridge key are called `astra`.

## Build and run

Use an Apple silicon Mac with Xcode command line tools, current stable Rust,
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
The ignored real-server test creates a session in a disposable, running
Jcode environment with a local test provider. Never point it at a working
profile. The separate Hello test reads the local bridge identity and pings
it without requesting its session list.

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
| Hide inspector | ⌘. |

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
does not transfer extended attributes or ACLs. Some Jcode request types,
grant controls and model workflows need further integration. There is no
automatic cutover. Quit this app and use the previous client to return.
