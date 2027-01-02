# Zeron for Android

A native Jetpack Compose client for Jcode, built on the same Rust mobile
core as the iOS app (`crates/mobile`). **Rust decides what to paint and
where; Kotlin paints, scrolls and handles gestures.** The transcript's text
measurement, markdown layout, prefix-sum virtualization and display lists are
the exact code iOS runs — see [`docs/mobile-rewrite.md`](../../docs/mobile-rewrite.md).

The UI is Material 3 Expressive (`MaterialExpressiveTheme`, expressive motion,
flexible app bars, shape-morphing loading indicators, connected button groups,
segmented lists) themed with Zeron's own palette and Geist type.

## Direct Jcode sessions

The fork installs as `sh.zeron.android.jcode` alongside the stock app. It opens
directly into connection settings. The Android launcher does not initialize a
Zeron account, mesh discovery, sign-in callbacks, or a cloud session.

### Iroh

1. Set `enabled = true` under `[iroh]` on the computer and configure
   `relay_urls = ["https://relay.example.org"]`. Restart the daemon when idle.
2. In **Iroh** on the phone, use **Copy command** and run the command on
   the intended host. This gives the device owner access. If the relay
   has an allowlist, use **Copy phone ID** to register the same public key.
   Revoke access with `jcode iroh revoke PHONE_ENDPOINT_ID` and remove the
   phone from the relay's list.
3. Paste the output of `jcode iroh identity` in the endpoint field, or enter
   the computer's public ID and HTTPS relay URL separately. Keep any path
   prefix. A private Tailscale relay needs Tailscale on the phone. A publicly
   reachable relay works over a normal internet connection.
4. **Relay only** is on by default. Turning it off also allows direct paths.
   For a direct connection without a relay, paste a ticket with an IP address,
   turn off **Relay only** and leave the URL empty. The client ignores
   relay URLs embedded in tickets and never falls back to public discovery.
5. Select **Connect**. After a successful connection the settings are saved
   on the phone. From Sessions, the gear returns to connection settings.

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

`JcodeWorkspace` owns connection settings and the session catalog.
`JcodeConversation` attaches the native transcript and composer to the
current session. The Rust adapter in `crates/mobile/src/jcode.rs` opens
the authenticated connection. The route policy in `jcode_relay.rs` uses
the active Android network for DNS, including split DNS with a VPN.
