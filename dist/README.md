# Packaging

## Zeron Jcode for macOS and Android

Start on an Apple silicon Mac with Xcode, stable Rust, justrust, Python 3.11+
and the [desktop prerequisites](../apps/zgx/astra/README.md).
For a local build, run this command from the repository root.

```sh
scripts/package-zgx-macos.sh
```

The last output line gives the path to the ad-hoc signed app under
`target/astra/build.*/`. Packaging leaves the installed app and profile alone.
The app connects directly to Jcode. It does not bundle the standalone engine.

For a release, use a clean, reviewed main checkout on the release Mac.
Build and sign the [arm64 Android APK](../apps/android/README.md) first.
Set `ANDROID_HOME` to the SDK and `ZERON_ANDROID_APK` to the signed APK.
Both apps must use the same version and build number. Keep the existing
Android signing identity and Sparkle key in the release environment.

```sh
scripts/release-zgx-macos.sh apps/zgx/astra/RELEASE_NOTES.txt
```

Check the extracted bundle, signed appcast, macOS ZIP, optional APK and
`SHA256SUMS` in the output directory. Run the same command with
`--publish` to create the GitHub release and make it available to Sparkle.
The tag is `zeron-jcode-v<version>-<build>`. Never reuse a tag.

## Standalone engine

The Linux and Windows packaging scripts build `apps/zeron`. They are
independent of the Jcode app releases.

On Linux, `scripts/package-linux.sh` creates the engine tarball under
`target/package/`. Set `PROFILE=debug` for a smoke build. The archive
includes the command, installer, XDG desktop entry and icon.

On Windows, install Inno Setup 6 and the
[Windows prerequisites](../docs/reference/windows-development.md).
Pass the HTTPS releases URL for your distribution.

```powershell
./scripts/package-windows.ps1 -ReleasesUrl https://example.org/releases
```

The outputs in `target/package/` are a portable ZIP, updater payload and
per-user installer.
