#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RESOURCES="$1"

if ! xcrun --find actool >/dev/null 2>&1; then
  export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

ICONSET="$WORK/zeron.iconset"
mkdir "$ICONSET"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$ROOT/dist/macos/icon-1024.png" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  retina=$((size * 2))
  sips -z "$retina" "$retina" "$ROOT/dist/macos/icon-1024.png" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$RESOURCES/zeron.icns"

mkdir "$WORK/car"
if xcrun actool "$ROOT/dist/macos/Zeron.icon" \
  --compile "$WORK/car" \
  --platform macosx \
  --minimum-deployment-target 13.0 \
  --app-icon Zeron \
  --output-partial-info-plist "$WORK/partial.plist" >/dev/null 2>"$WORK/actool.log"; then
  mv "$WORK/car/Assets.car" "$RESOURCES/Assets.car"
elif grep -q 'AssetCatalogAgent-AssetRuntime' "$WORK/actool.log" && [[ -s "$RESOURCES/zeron.icns" ]]; then
  # On a Mac without an available asset runtime, use the complete retina
  # iconset just built above. A malformed source catalog still fails the build.
  echo "Xcode asset runtime disconnected. Using the macOS ICNS icon." >&2
else
  cat "$WORK/actool.log" >&2
  exit 1
fi
