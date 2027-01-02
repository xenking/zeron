#!/usr/bin/env bash
# Extract only the pinned archive into the caller's private staging directory.
set -euo pipefail
dest=${1:?supply an empty destination}
version=2.11.2
sha=5bf1bedbee125ed4de7fa2499969976ba5bd8e2a5bd0c2e3a6ad8757178ac528
archive="$dest/Sparkle.tar.xz"
if [[ -n "${SPARKLE_ARCHIVE:-}" ]]; then
  cp "$SPARKLE_ARCHIVE" "$archive"
else
  curl --proto '=https' --proto-redir '=https' --fail --silent --show-error --location \
    --retry 2 --max-time 120 -o "$archive" \
    "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz"
fi
[[ "$(shasum -a 256 "$archive" | cut -d' ' -f1)" == "$sha" ]] || {
  echo "Sparkle archive checksum mismatch" >&2
  exit 1
}
tar -xJf "$archive" -C "$dest"
codesign --verify --strict --deep "$dest/Sparkle.framework"
