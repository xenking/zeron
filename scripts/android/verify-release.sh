#!/usr/bin/env bash
# Validate the exact Android artifact before adding it to a Zeron Jcode release.
set -euo pipefail
apk=${1:?APK path}
version=${2:?Zeron version}
build=${3:?Build number}
tools="${ANDROID_HOME:?Set ANDROID_HOME}/build-tools/37.0.0"
expected=50498dab32cd92568e90cdb6915229459a958f3949f0df0ec47fc076a240a4c3
"$tools/zipalign" -c -P 16 4 "$apk"
certs="$("$tools/apksigner" verify --print-certs "$apk")"
signers="$(sed -En 's/^(V[0-9.]+ Signer:|Signer #[0-9]+) certificate SHA-256 digest: ([a-f0-9]{64})$/\2/p' <<< "$certs" | sort -u)"
[[ "$signers" == "$expected" ]] || { echo "Unexpected Android signing identity" >&2; exit 1; }
manifest="$("$tools/aapt" dump badging "$apk")"
grep -Fq "package: name='sh.zeron.android.jcode' versionCode='$build' versionName='$version'" <<< "$manifest" &&
grep -Eq "^native-code: 'arm64-v8a'[[:space:]]*$" <<< "$manifest" &&
! grep -Fq "application-debuggable" <<< "$manifest" || {
  echo "Expected a matching, non-debuggable arm64 APK" >&2
  exit 1
}
