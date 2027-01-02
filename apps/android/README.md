# Zeron for Android

A Jetpack Compose viewport onto the zeron mesh, built on the same Rust mobile
core as the iOS app (`crates/mobile`). **Rust decides what to paint and
where; Kotlin paints, scrolls and handles gestures.** The transcript's text
measurement, markdown layout, prefix-sum virtualization and display lists are
the exact code iOS runs — see [`docs/mobile-rewrite.md`](../../docs/mobile-rewrite.md).

The UI is Material 3 Expressive (`MaterialExpressiveTheme`, expressive motion,
flexible app bars, shape-morphing loading indicators, connected button groups,
segmented lists) themed with Zeron's own palette and Geist type.

## Direct Jcode sessions

The fork installs as `sh.zeron.android.jcode` alongside the stock app.
**Connect to Jcode** on the sign-in screen or in Settings opens a native client.
The project, model providers and tool execution stay on your Jcode host.
Mesh sign-in and demo mode remain separate.

### Iroh

1. Open **Connect to Jcode → Iroh** and copy the phone's public endpoint ID.
2. On the intended host, use the same Jcode home as the server. Authorize
   only your own trusted device with `jcode iroh allow PHONE_ENDPOINT_ID android --role owner-device`.
   This grants owner access. Revoke it with `jcode iroh revoke PHONE_ENDPOINT_ID`.
3. If needed, enable `[iroh]` with `enabled = true` in the host's Jcode
   config.toml and restart the daemon when no turns are running.
4. Paste the host ID from `jcode iroh identity` or the daemon's Iroh ticket
   into the Android client and connect. The startup ticket includes addresses
   and is useful when ID lookup is unavailable. Keep the ticket private.

### SSH

Choose **SSH**, register the phone's public key for the intended SSH account,
and supply the server IP, port, login and the full OpenSSH public host key
from a trusted source. The client requires a matching host key. The remote
account needs `jcode` on its non-interactive PATH for `jcode api --stdio`.
Remove the corresponding public key from authorized_keys to revoke access.
Each transport has a separate device key in the app's no-backup directory.
Uninstalling the app or clearing its data requires pairing again.

### Acceptance checks

Use a disposable host with two chats. Confirm an unapproved Iroh identity
and a wrong SSH host key are rejected. Create a chat in a project, send text
and a picture, open the image, then disconnect. Reopen the same chat through
the other transport and compare the history. Switch between the two chats
and verify that drafts and messages remain separate. Open a file from the
project. Exercise the queue and decisions against a host that supports them.
Try a diff, stage and unstage a file, edit a text file and attempt to save after a
concurrent change. Verify the phone preserves both versions. Check provider limits,
model choices and skills against the same host in Desktop. Only a verified owner
connection can use workspace features enabled by the host.

The phone runs a native client. Commands, Git and model calls execute on the host.
Use Desktop for the terminal, branch switching, OpenRig, applets and owner-only
approvals. A debug install and a distribution APK have different signing keys.
Keep any unsent drafts before replacing a debug install. Pair the device again
after uninstalling.

## Build & run

Requires JDK 21, the Android SDK (platform 37, NDK 29.0.14206865), and Rust
with `justrust`, `cargo-ndk`, `rsvg-convert` and
`rustup target add aarch64-linux-android x86_64-linux-android`.

```sh
cd apps/android
ZERON_ANDROID_ABIS=arm64-v8a ./gradlew :app:assembleDebug :app:testDebugUnitTest
# Optional install on a connected test device
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

The `buildCore` task runs `scripts/android/build-core.sh`, which builds
`crates/mobile` for Android (`jniLibs`) and generates its Kotlin bindings into
`target/android-core/`. `-PzeronSkipCore` reuses the last build while
iterating on Kotlin; `ZERON_ANDROID_ABIS=arm64-v8a` builds one ABI.
`scripts/android/gen-icons.sh` rasterizes the shared tool/file SVG icons
(needs `rsvg-convert`). The Geist fonts are read straight from the iOS app's
`Fonts/` folder, so both platforms measure and draw the same bytes.

Set `ANDROID_NDK_HOME` to use an installed NDK instead of the default.
The arm64 build was also tested with JDK 17 and NDK 27.2.12479018.
The native build uses the pinned Jcode SDK and UniFFI generator. An existing
matching workspace generator may be supplied via `ZERON_BINDGEN`.

## Release signing

The Android build uses the version and build number in
`apps/zgx/astra/Cargo.toml`. Keep the same signing identity across releases.
Only a debug build uses the debug key. A release without signing credentials
produces an unsigned APK for a separate signing step.

Run `ZERON_ANDROID_ABIS=arm64-v8a ZERON_ANDROID_PROFILE=mobile-dist ./gradlew :app:assembleRelease`
from this directory. For Gradle signing provide `ZERON_ANDROID_KEYSTORE`,
`ZERON_ANDROID_KEYSTORE_PASSWORD`, `ZERON_ANDROID_KEY_ALIAS` and
`ZERON_ANDROID_KEY_PASSWORD` through your secret store. Verify the release
certificate with `apksigner verify --verbose --print-certs` before publishing
the APK and SHA-256 checksum to the Zeron Jcode GitHub release.

## Layout

```
core/        AppModel (owns CoreClient, republishes snapshots as flows),
             CredentialStore, Fonts + AndroidMeasurer (Minikin fallback
             measurement for glyphs Geist lacks)
design/      ZeronTheme (Material 3 Expressive), transcript palette
transcript/  TranscriptState (layout engine + viewport: anchoring, follow the
             tail), Transcript (virtualized rows over LayoutFrame), RowModel
             (canvas painter for Rust display lists, streaming veil, fades),
             Widgets (copy, disclosures, tool rail, shimmer, images…)
terminal/    TerminalView (a shell on the chat's host: paints the Rust
             emulator's frames, IME and hardware keys, scrollback fling,
             pinch to resize, selection), TerminalGlyphs (box drawing, blocks)
ui/          Sign-in and the welcome pages, sessions (a Material 3 bottom
             app bar with the New session FAB), session + composer,
             companions (subagents, side chats, terminals: chips above the
             composer and a sheet), subagent transcripts, terminal + key bar,
             new session (Cloud too), search, settings, and Cloud: Providers,
             an agent's accounts, Cloud, Billing, GitHub, Cloud projects.
             TabletShell: large screens (≥ 700dp wide) put the sessions
             sidebar beside the open session and its companions in an
             inspector column (iPad's split); Settings is a dialog there.
```

The core links C++ (`libc++_shared.so` ships beside it: `build-core.sh` passes
`--link-libcxx-shared` to cargo-ndk).

## Launch extras

Mirrors the iOS launch arguments:

```sh
adb shell am start -n sh.zeron.android/.MainActivity \
  --ez demo true --es route chat:chat-veil
```

| Extra | Effect |
| --- | --- |
| `--ez demo true` | Offline demo workspace (Rust `DemoHost`) |
| `--ez fast true` / `--ez longreply true` | Demo stream speed / reply length |
| `--ez big true` / `--ez huge true` | Demo transcripts with 120 / 600 turns |
| `--es route chat:<id>` / `new` / `search` / `settings` (`more`) / `archived` | Open a screen at launch (with nobody signed in, on the demo) |
| `--es route cloud` / `cloud:billing` / `cloud:repos` / `billing` / `providers[:cloud\|:<device id>]` / `accounts:cloud:<harness>` / `accounts:device:<id>:<harness>` / `new:cloud` / `welcome[:<step>]` | Cloud pages, a new session set to Cloud, the welcome pages |
| `--ez cloud true` | Offer Cloud in the demo (its pages read the demo's Cloud) |
| `--es companion companions` / `terminal` / `side-chat:<id>` / `subagent:<tool id>` / `model-picker` | With `route chat:<id>`, open the companions sheet, a terminal, a side chat, a subagent or the model picker over it (`model-picker` also works with `route new`) |
| `--ez terminal-demo true` | The opened terminal types a short script (screenshots) |
| `--ez signedout true` | Clear stored credentials |
| `--es wallpaper <path>` / `none` | Set (or clear) the wallpaper from a file the app can read, e.g. `adb push art.jpg /data/local/tmp/ && adb shell run-as sh.zeron.android cp /data/local/tmp/art.jpg files/` then `--es wallpaper /data/user/0/sh.zeron.android/files/art.jpg` |
| `--es wallpaper-effect <none\|dither\|ascii\|halftone\|scanlines>` | Wallpaper effect |
