# Contributing to Zeron

Thanks for helping build Zeron. This guide covers how to set up, what a good
pull request looks like, and the handful of rules that keep a local-first,
multi-device app working across versions.

## Before you start

- For anything larger than a focused fix, open an issue or draft PR first so
  the approach can be agreed before you invest in it.
- Keep a pull request to one concern. A bug fix, a refactor, and a new feature
  are three PRs.
- Read [ARCHITECTURE.md](ARCHITECTURE.md) for the crate map and data model, and
  [CONTEXT.md](CONTEXT.md) for domain vocabulary. `docs/` holds design notes for
  most subsystems (sync, previews, performance, themes); check there before
  redesigning something.

## Setup

The toolchain is pinned by [`rust-toolchain.toml`](rust-toolchain.toml)
(stable, with `rustfmt` and `clippy`).

**Linux** needs the desktop system libraries CI installs:

```sh
sudo apt-get install -y libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libx11-dev libxcb1-dev libx11-xcb-dev libfontconfig1-dev libfreetype-dev \
  libasound2-dev libvulkan-dev pkg-config cmake libwebkit2gtk-4.1-dev libjson-glib-dev
```

(Add `mesa-vulkan-drivers` if you run GPU visual tests without a hardware GPU.)

**macOS** requires an Apple silicon Mac and Xcode, including actool.
The [Windows notes](docs/reference/windows-development.md) cover the standalone CLI.

### Running Zeron Jcode

Use the [desktop guide](apps/zgx/astra/README.md) to build the app, connect
to a Jcode server and choose an isolated profile. Run
`scripts/package-zgx-macos.sh` from the root to produce a local app.
The [Android guide](apps/android/README.md) covers native ARM64 builds,
pairing and the scope of direct sessions.

### Running the engine or headless CLI (`apps/zeron`)

An installed daemon holds the default data directory and IPC port. Give a
standalone engine or headless CLI run its own so the two never share state:

```sh
ZERON_DATA_DIR=~/.zeron-dev ZERON_IPC_PORT=27700 justrust run -p zeron --bin zeron-engine
# Or via the CLI binary (`apps/zeron` opens no window; use `apps/zgx` for desktop):
ZERON_DATA_DIR=~/.zeron-dev ZERON_IPC_PORT=27700 justrust run -p zeron -- headless
```

Useful knobs for exercising the UI without a real agent or account:

| Variable | Effect |
| --- | --- |
| `ZERON_HARNESS=mock` | Offers the mock harness on the engine, streaming canned turns |
| `ZERON_MOCK_SUBAGENT=1` | Mock turns spawn subagents |
| `ZERON_MOCK_THINKING=1` | Mock turns include markdown-heavy thinking |
| `ZERON_MOCK_TODO=1` | Mock turns work through an 8-item checklist (pair with `ZERON_MOCK_DELAY_MS=900` to watch the todo panel) |
| `ZERON_MOCK_BACKGROUND=1` | Mock turns leave three background processes running (printing output, stoppable from the composer's background tray) |

## Tests

From the repository root, run the suites for the clients you touched.

```sh
python3 scripts/ci/check-astra.py
scripts/ci/test-zgx.sh rust
scripts/ci/test-zgx.sh tests
scripts/ci/test-zgx.sh ui
justrust test --locked -p zeron-engine --lib
justrust test --locked -p zeron-mcp --lib
justrust test --locked -p zeron-harness
justrust test --locked -p zeron-sync --lib
justrust test --locked -p zeron-preview
```

Use isolated temporary directories and synthetic conversations. A protocol
change may also affect integration fixtures under `crates/*/tests/`.

## Code

- Match the surrounding code: its naming, its idioms, and its comment density.
  Comments explain *why*, not what.
- `justrust clippy --all-targets` should introduce no new warnings in code you
  touched.
- Format only your own changes. Parts of the tree are not rustfmt-clean, and
  whole-file reformatting buries the real diff. Drop formatting-only hunks in
  code you didn't otherwise change.
- Don't add a dependency without saying why in the PR. Dependencies ship to
  every user's machine.
- Don't bump the version. Releases are cut by maintainers; the version lives
  only in `[workspace.package]` in `Cargo.toml`.

### Compatibility across versions

Zeron runs on several devices at once, and they update independently. A UI may
talk to an older local daemon, and a chat may be hosted on a remote device
running an older engine. So:

- New fields on wire and document types (`zeron-proto`, `zeron-doc`) must be
  optional or `#[serde(default)]`. Older peers must still parse newer frames,
  and newer code must accept frames without the field.
- New behavior that needs the other side's cooperation is gated on a
  capability (`zeron_proto::capabilities`) or a device version check. Features
  degrade when a peer lacks them; they don't fail.
- Never rename or repurpose persisted keys, RPC method names, or document
  fields. Add new ones instead.
- Some infrastructure (Cloudflare worker, R2 buckets) keeps its old `comet`
  name on purpose. Don't rename it.

### Agent harnesses

- New harness integrations follow the existing drivers in `crates/harness`.
  Installs are explicit user actions and are documented in
  [crates/harness/README.md](crates/harness/README.md).
- Only drive agent CLIs in ways their terms of service allow.

## UI changes

Use [the shared design system](apps/zgx/README.md) for Luau components.
Keep actions near their source. Check keyboard and pointer interactions,
wrapping, focus and scroll position in both chat modes. Use an isolated
profile and synthetic messages for visual tests. Attach captures from
`ASTRA_TEST_RENDER` for changes that affect placement or rendering.
The [native host](apps/zgx/astra/src/) owns platform commands and event
routing. Android uses Compose with the shared Rust mobile core.

## Pull requests

**Title:** a short imperative summary, for example
`Explorer: newest subagents first`.

**Description:** two sections.

- **Summary:** what changed and why, in a few bullets. Call out anything
  reviewers should look at closely, such as compatibility, migrations, or
  behavior that changed on purpose.
- **Test plan:** the tests you added and the suites you ran, as a checklist.
  List manual checks you did, and any you didn't do.

**Screenshots are required for every visible change.**

- Show the new state, and a before/after for changes to existing UI. Include
  light and dark mode when colors or surfaces are involved. Use a short
  recording for animation, drag, or scrolling changes.
- Drag the images into the PR description so GitHub hosts them as attachments.
  **Never commit screenshots to the repository** for a PR.
- Redact personal data before uploading: email addresses, account names,
  tokens, private repo names, and home-directory paths. Pixelate them; don't
  just crop around them.

**Keep it reviewable:**

- Keep the branch mergeable with `main`. PRs are squash-merged, so the PR
  title and description become the commit.
- Respond to review by pushing new commits rather than force-pushing over
  history the reviewer already read.
- CI must pass, or the failure must be a known flake that you name in the PR.

## Security

- Never commit secrets, tokens, or real account data, including in fixtures,
  screenshots, and logs.
- Code that spawns processes, handles credentials, or opens network listeners
  gets extra scrutiny in review. Explain in the PR why it needs to exist.
- To report a vulnerability, contact a maintainer privately. Please don't open
  a public issue.

## License

Zeron is [MIT licensed](LICENSE). By contributing, you agree that your
contributions are licensed under the same terms.
