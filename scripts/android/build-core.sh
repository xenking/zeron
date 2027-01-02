#!/bin/bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="${1:-$ROOT/target/android-core}"
cd "$ROOT"
mkdir -p "$OUT/kotlin" "$OUT/jniLibs"
for tool in justrust cargo-ndk; do
  command -v "$tool" >/dev/null || { echo "Missing build tool: $tool" >&2; exit 1; }
done
[[ -f "${ANDROID_NDK_HOME:-}/source.properties" ]] || { echo "Set ANDROID_NDK_HOME to the Android NDK" >&2; exit 1; }
read -ra ABIS <<< "${ZERON_ANDROID_ABIS:-arm64-v8a x86_64}"
PROFILE="${ZERON_ANDROID_PROFILE:-mobile}"
TARGETS=()
# cargo-ndk can include the environment in its panic diagnostics. Never forward
# Gradle signing secrets, service credentials or unrelated developer variables.
BUILD_ENV=("HOME=$HOME" "PATH=$PATH" "USER=${USER:-builder}" "LANG=en_US.UTF-8"
  "TMPDIR=${TMPDIR:-/tmp}" "ANDROID_NDK_HOME=$ANDROID_NDK_HOME"
  "CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$ROOT/target}" "JUSTRUST_SLOTS=0")
for key in ANDROID_HOME ANDROID_SDK_ROOT CARGO_HOME RUSTUP_HOME CARGO_BUILD_JOBS \
    CARGO_PROFILE_MOBILE_DEBUG CARGO_PROFILE_MOBILE_INCREMENTAL CARGO_PROFILE_MOBILE_OPT_LEVEL; do
  if [[ -n "${!key:-}" ]]; then BUILD_ENV+=("$key=${!key}"); fi
done
for abi in "${ABIS[@]}"; do
  case "$abi" in
    arm64-v8a) triple=AARCH64_LINUX_ANDROID ;;
    x86_64) triple=X86_64_LINUX_ANDROID ;;
    *) echo "Unsupported Android ABI: $abi" >&2; exit 1 ;;
  esac
  TARGETS+=(-t "$abi")
  BUILD_ENV+=("CARGO_TARGET_${triple}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384")
done
if [[ "$PROFILE" == mobile-dist ]]; then BUILD_ENV+=("LUAU_CXXFLAGS=-DNDEBUG"); fi
env -i "${BUILD_ENV[@]}" justrust cargo ndk "${TARGETS[@]}" -P 29 --link-libcxx-shared -o "$OUT/jniLibs" \
  build --locked -p zeron-mobile --lib --profile "$PROFILE"
for abi in "${ABIS[@]}"; do
  so="$OUT/jniLibs/$abi/libzeron_mobile.so"
  [[ -s "$so" && -s "$OUT/jniLibs/$abi/libc++_shared.so" ]] || { echo "Missing native library for $abi" >&2; exit 1; }
  if [[ "$PROFILE" == mobile-dist ]] && LC_ALL=C grep -aqE 'VM[\\/]src[\\/]l[a-z]+\.cpp' "$so"; then
    echo "error: $so was built with Luau's asserts enabled" >&2
    exit 1
  fi
done
# Use the workspace's pinned UniFFI version. Bindings come from the actual
# Android library, including Android-only exports, never from a host dylib.
if [[ -n "${ZERON_BINDGEN:-}" ]]; then
  BINDGEN="$ZERON_BINDGEN"
else
  env -i "${BUILD_ENV[@]}" justrust build --locked -p zeron-mobile-bindgen --profile mobile
  BINDGEN="${CARGO_TARGET_DIR:-$ROOT/target}/mobile/uniffi-bindgen"
fi
"$BINDGEN" generate --library "$OUT/jniLibs/${ABIS[0]}/libzeron_mobile.so" \
  --language kotlin --no-format --out-dir "$OUT/kotlin"
