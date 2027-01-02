#!/usr/bin/env bash
# Prepare a signed, single-item Sparkle feed and the exact archive it names.
# Only --publish writes to GitHub. Keep the signing key on the release Mac.
set -euo pipefail
umask 077
repo=xenking/zeron
account=io.github.xenking.zeron-jcode
[[ $# == 1 || ( $# == 2 && $2 == --publish ) ]] || {
  echo "usage: scripts/release-zgx-macos.sh RELEASE_NOTES.txt [--publish]" >&2
  exit 2
}
notes=$1
[[ "$notes" == /* ]] || notes="$PWD/$notes"
cd "$(dirname "$0")/.."
[[ -s "$notes" ]] || { echo "Missing plain text release notes" >&2; exit 1; }
sha="$(git rev-parse HEAD)"
clean() {
  [[ -z "$(git status --porcelain)" && "$(git rev-parse HEAD)" == "$sha" ]] || {
    echo "Release requires one clean commit throughout packaging" >&2; exit 1
  }
}
on_main() {
  [[ "$(gh api "repos/$repo/commits/main" --jq .sha)" == "$sha" ]] || {
    echo "Publish the reviewed main revision" >&2
    exit 1
  }
}
clean
if [[ ${2:-} == --publish ]]; then
  [[ -z ${ASTRA_BIN:-} ]] || { echo "Publishing requires a fresh build" >&2; exit 1; }
  on_main
fi
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
scripts/fetch-sparkle.sh "$stage"
export SPARKLE_ARCHIVE="$stage/Sparkle.tar.xz"
bin="$stage/bin"
key="$("$bin/generate_keys" --account "$account" -p)"
scripts/package-zgx-macos.sh > "$stage/package.log" || { cat "$stage/package.log" >&2; exit 1; }
app="$(tail -1 "$stage/package.log")"
plist="$app/Contents/Info.plist"
read_key() { plutil -extract "$1" raw "$plist"; }
[[ "$(read_key CFBundleIdentifier)" == "$account" && "$(read_key SUPublicEDKey)" == "$key" &&
   "$(read_key SURequireSignedFeed)" == true && "$(read_key SUVerifyUpdateBeforeExtraction)" == true &&
   "$(read_key SUFeedURL)" == "https://github.com/$repo/releases/latest/download/appcast.xml" ]] || {
  echo "Release key or update configuration mismatch" >&2; exit 1
}
[[ "$(lipo -archs "$app/Contents/MacOS/Zeron Jcode")" == arm64 ]] || exit 1
version=$(read_key CFBundleShortVersionString)
build=$(read_key CFBundleVersion)
tag="zeron-jcode-v$version-$build"
base="https://github.com/$repo/releases/download/$tag/"
out="$(dirname "$app")/release"
mkdir "$out"
archive="$out/Zeron-Jcode-$version-$build-macOS-arm64.zip"
feed="$out/appcast.xml"
ditto -c -k --sequesterRsrc --keepParent "$app" "$archive"
ditto -x -k "$archive" "$stage/extracted"
codesign --verify --strict --deep "$stage/extracted/Zeron Jcode.app"
cp "$notes" "${archive%.zip}.txt"
"$bin/generate_appcast" --account "$account" --download-url-prefix "$base" \
  --maximum-deltas 0 --embed-release-notes "$out"
"$bin/sign_update" --account "$account" --verify "$feed"
signature="$(python3 - "$feed" "$archive" "$base" "$build" "$version" <<'PY'
from pathlib import Path
import sys
import xml.etree.ElementTree as ET

feed, archive, base, build, version = sys.argv[1:]
ns = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
item, = ET.parse(feed).findall("./channel/item")
file = Path(archive)
asset, = item.findall("enclosure")
if (asset.get("url") != base + file.name or int(asset.get("length")) != file.stat().st_size
        or item.findtext(ns + "version") != build or item.findtext(ns + "shortVersionString") != version
        or not item.findtext("description") or item.find(ns + "releaseNotesLink") is not None):
    sys.exit("Unexpected release item or archive")
print(asset.attrib[ns + "edSignature"])
PY
)"
"$bin/sign_update" --account "$account" --verify "$archive" "$signature"
assets=("$archive" "$feed")
if [[ -n ${ZERON_ANDROID_APK:-} ]]; then
  apk="$out/Zeron-Jcode-$version-$build-Android-arm64.apk"
  cp "$ZERON_ANDROID_APK" "$apk"
  scripts/android/verify-release.sh "$apk" "$version" "$build"
  assets+=("$apk")
fi
(cd "$out" && shasum -a 256 "${assets[@]##*/}" > SHA256SUMS)
assets+=("$out/SHA256SUMS")
clean
if [[ ${2:-} == --publish ]]; then
  # Never re-use a tag. GitHub ignores --target for an existing tag.
  tags="$(gh api "repos/$repo/git/matching-refs/tags/$tag" --jq '.[].ref')"
  if grep -Fxq "refs/tags/$tag" <<< "$tags"; then
    echo "Release tag already exists" >&2; exit 1
  fi
  # gh evaluates --jq per page. Use the largest build across every page.
  latest="$(gh api --paginate "repos/$repo/releases?per_page=100" --jq '
    [.[] | select(.draft==false and .prerelease==false) | .tag_name
    | capture("^zeron-jcode-v[0-9.]+-(?<build>[0-9]+)$").build | tonumber] | max // 0' | sort -n | tail -1)"
  [[ "$latest" =~ ^[0-9]+$ && "$build" -gt "$latest" ]] || { echo "Increase the build number" >&2; exit 1; }
  on_main
  gh release create "$tag" -R "$repo" --target "$sha" --latest \
    --title "Zeron Jcode $version ($build)" --notes-file "${archive%.zip}.txt" "${assets[@]}"
fi
echo "$out"
