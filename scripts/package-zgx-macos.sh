#!/usr/bin/env bash
# Build ad-hoc, side-by-side. Includes the signed release feed. Does not install or publish.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root/apps/zgx"
if [[ -z "${ASTRA_BIN:-}" ]]; then
  # Strip builder paths from panic locations in Rust and its dependencies.
  # Cargo's encoded form keeps checkout paths containing spaces intact.
  if [[ -z "${CARGO_ENCODED_RUSTFLAGS:-}" && -n "${RUSTFLAGS:-}" ]]; then
    read -r -a flags <<< "$RUSTFLAGS"
    CARGO_ENCODED_RUSTFLAGS="$(IFS=$'\037'; printf %s "${flags[*]}")"
  fi
  export CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS:+$CARGO_ENCODED_RUSTFLAGS$'\037'}--remap-path-prefix=$HOME=/builder"$'\037'"--remap-path-prefix=$root=/src"
  justrust build --local="macOS bundle with native ZGX and CoreAudio" --release --locked
fi
read -r version build < <(python3 - <<'PYTHON'
import tomllib
from pathlib import Path
app = tomllib.loads(Path("astra/Cargo.toml").read_text())["package"]
print(app["version"], app["metadata"]["zeron"]["build"])
PYTHON
)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && "$build" =~ ^[1-9][0-9]*$ ]]
bin="${ASTRA_BIN:-$PWD/target/release/astra}"
[[ -x "$bin" && "$("$bin" --version)" == "Zeron Jcode $version" ]] || { echo "Expected the Zeron Jcode executable" >&2; exit 1; }
out="${ASTRA_OUT:-$root/target/astra}"
mkdir -p "$out"
dir="$(mktemp -d "$out/build.XXXXXXXX")"
app="$dir/Zeron Jcode.app"
contents="$app/Contents"
res="$contents/Resources"
mkdir -p "$contents/MacOS" "$res/ui" "$res/Notices"
install -m 755 "$bin" "$contents/MacOS/Zeron Jcode"
cp -R ui/{ds,assets,locales,account,screens,templates} "$res/ui/"
# The fork has no upstream updater or its About page.
rm "$res/ui/screens/settings/about.luau"
cp ui/{.luaurc,theme.luau,app.luau,astra_panels.luau,astra_workspace.luau,astra_rig.luau} "$res/ui/"
cp "$root"/{LICENSE,THIRD_PARTY_NOTICES.md} fonts/Geist-OFL.txt "$res/Notices/"
cp astra/vendor/jcode-desktop-openrig/LICENSE "$res/Notices/OpenRig.txt"
cp "$root"/crates/zatex/fonts/{GUST-FONT-LICENSE,OFL-*}.txt "$res/Notices/"
cp astra/ZGX-LICENSE "$res/Notices/"
cp astra/JCODE-DESKTOP-LICENSE "$res/Notices/Jcode-Desktop.txt"
"$root/scripts/macos-app-icon.sh" "$res"
cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>Zeron Jcode</string>
<key>CFBundleIdentifier</key><string>io.github.xenking.zeron-jcode</string>
<key>CFBundleDisplayName</key><string>Zeron Jcode</string>
<key>CFBundleName</key><string>Zeron Jcode</string>
<key>CFBundleIconFile</key><string>zeron.icns</string>
<key>CFBundleIconName</key><string>Zeron</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>$build</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>SUFeedURL</key><string>https://github.com/xenking/zeron/releases/latest/download/appcast.xml</string>
<key>SUPublicEDKey</key><string>daUA3TMiqHJOVU8ti/dMjzKD0QOPg8SwSZ6AHgcx76c=</string>
<key>SURequireSignedFeed</key><true/>
<key>SUVerifyUpdateBeforeExtraction</key><true/>
<key>SUEnableAutomaticChecks</key><true/>
<key>SUScheduledCheckInterval</key><integer>86400</integer>
<key>SUAllowsAutomaticUpdates</key><false/>
<key>SUEnableSystemProfiling</key><false/>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSMicrophoneUsageDescription</key><string>Dictate into the selected field. Jcode sends audio to your speech provider while recording in Live mode or when you press Stop.</string>
<key>NSHumanReadableCopyright</key><string>See Resources/Notices</string>
</dict></plist>
PLIST
if [[ ! -f "$res/Assets.car" ]]; then
  [[ -s "$res/zeron.icns" ]]
  plutil -remove CFBundleIconName "$contents/Info.plist"
fi
plutil -lint "$contents/Info.plist"
[[ "$(ls -A "$contents/MacOS")" == "Zeron Jcode" ]]
[[ -z "$(find "$app" -type l -print -quit)" ]]
if LC_ALL=C grep -aEq 'zeron-engine|staging\.zeron\.sh|https://(api\.)?zeron\.sh/' "$contents/MacOS/Zeron Jcode"; then
  echo "Unexpected upstream launch or network target" >&2
  exit 1
fi
if LC_ALL=C grep -aFq -e "$HOME/" -e "$root/" "$contents/MacOS/Zeron Jcode"; then
  echo "Private build path in executable. Rebuild with this script." >&2
  exit 1
fi
# The only bundle symlinks are those inside the pinned Mac framework.
sparkle="$(mktemp -d "$dir/sparkle.XXXXXXXX")"
trap 'rm -rf "$sparkle"' EXIT
"$root/scripts/fetch-sparkle.sh" "$sparkle"
mkdir "$contents/Frameworks"
ditto "$sparkle/Sparkle.framework" "$contents/Frameworks/Sparkle.framework"
cp "$sparkle/LICENSE" "$res/Notices/Sparkle.txt"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --strict --deep "$app"
printf '%s\n' "$app"
