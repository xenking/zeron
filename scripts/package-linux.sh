#!/usr/bin/env bash

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
if [[ -n "${ZGX_VERSION:-}" ]]; then
  echo "This script packages the Linux engine. See apps/zgx/astra/README.md for native Jcode builds." >&2
  exit 2
fi
PROFILE="${PROFILE:-release}"
ARCH="$(uname -m)"
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | sed 's/.*"\(.*\)".*/\1/')"
OUT_DIR="$ROOT/target/package"
STAGE="$OUT_DIR/zeron-$VERSION-linux-$ARCH"
TARBALL="$STAGE.tar.gz"

cd "$ROOT"
if [[ "$PROFILE" == "release" ]]; then
  CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 LUAU_CXXFLAGS=-DNDEBUG \
    cargo build --release -p zeron
  BIN="$ROOT/target/release/zeron"
else
  cargo build -p zeron
  BIN="$ROOT/target/debug/zeron"
fi
ENGINE_BIN="${ENGINE_BIN:-$(dirname "$BIN")/zeron-engine}"
if [[ "$PROFILE" == "release" ]] && LC_ALL=C grep -aqE 'VM[\\/]src[\\/]l[a-z]+\.cpp' "$ENGINE_BIN"; then
  echo "$ENGINE_BIN was built with Luau's asserts: build it with LUAU_CXXFLAGS=-DNDEBUG" >&2
  exit 1
fi

rm -rf "$STAGE" "$TARBALL"
mkdir -p "$STAGE"
install -m 755 "$BIN" "$STAGE/zeron"
install -m 755 "$ENGINE_BIN" "$STAGE/zeron-engine"
install -m 644 "$ROOT/dist/zeron.desktop" "$STAGE/zeron.desktop"
install -m 644 "$ROOT/dist/zeron.png" "$STAGE/zeron.png"
install -m 644 "$ROOT/LICENSE" "$ROOT/THIRD_PARTY_NOTICES.md" "$STAGE/"
mkdir -p "$STAGE/licenses/fonts"
cp "$ROOT/assets/fonts/licenses/"* "$STAGE/licenses/fonts/"
cp "$ROOT/crates/voice/NOTICE.md" "$STAGE/licenses/speech-models.txt"

cat >"$STAGE/install.sh" <<'INSTALL'
#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VERSION="__VERSION__"
case "$VERSION" in
  "" | -* | .* | *[!A-Za-z0-9._+-]*)
    echo "Zeron install: invalid version '$VERSION'." >&2
    exit 1
    ;;
esac
DATA_ROOT="$HOME/.zeron"
APP_ROOT="$DATA_ROOT/app"
RELEASES_ROOT="$APP_ROOT/.releases"
case "$VERSION" in
  *-beta.*) DIR_NAME="beta-$VERSION" ;;
  *) DIR_NAME="$VERSION" ;;
esac

GEN_ROOT=""
CUR_TMP=""
BIN_TMP=""
ENG_OUT=""
PUBLISHING=0
PUBLISHED=0
cleanup() {
  trap '' INT TERM HUP
  [ -n "$CUR_TMP" ] && rm -f "$CUR_TMP" || true
  [ -n "$BIN_TMP" ] && rm -f "$BIN_TMP" || true
  [ -n "$ENG_OUT" ] && rm -f "$ENG_OUT" || true
  if [ "$PUBLISHED" -eq 0 ] && [ -n "$GEN_ROOT" ]; then
    local cur_now="" cur_now_real="" gen_now="$GEN_ROOT/$DIR_NAME" gen_now_real=""
    [ -L "$APP_ROOT/current" ] && cur_now="$(readlink "$APP_ROOT/current" 2>/dev/null || true)"
    [ -e "$APP_ROOT/current" ] && cur_now_real="$(cd "$APP_ROOT/current" && pwd -P 2>/dev/null || true)"
    [ -d "$gen_now" ] && gen_now_real="$(cd "$gen_now" && pwd -P 2>/dev/null || true)"
    if [ "$cur_now" = "$gen_now" ] \
      || { [ -n "$cur_now_real" ] && [ "$cur_now_real" = "$gen_now_real" ]; }; then
      :
    elif [ "$PUBLISHING" -eq 1 ] && { [ -e "$APP_ROOT/current" ] || [ -L "$APP_ROOT/current" ]; } \
      && [ -z "$cur_now" ] && [ -z "$cur_now_real" ]; then
      :
    else
      rm -rf "$GEN_ROOT" || true
    fi
  fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

dir_in_use() {
  local d_check="$1" d_real exe_link exe_path
  [ -n "$d_check" ] || return 1
  d_real="$(cd "$d_check" && pwd -P 2>/dev/null || true)"
  [ -n "$d_real" ] || return 1
  [ -d /proc ] && [ -L /proc/self/exe ] && [ -n "$(readlink /proc/self/exe 2>/dev/null || true)" ] || return 0
  for exe_link in /proc/[0-9]*/exe; do
    [ -L "$exe_link" ] || continue
    exe_path="$(readlink "$exe_link" 2>/dev/null || true)"
    exe_path="${exe_path% (deleted)}"
    case "$exe_path" in
      "$d_real" | "$d_real"/*) return 0 ;;
    esac
  done
  return 1
}

verify_staged_release() {
  local target="$1"
  if ! "$target/zeron" --version </dev/null >/dev/null; then
    echo "Zeron could not start; see the loader error above. Install the missing runtime libraries (including ALSA, libasound.so.2), then retry." >&2
    return 1
  fi
  if [ -f "$target/package-manifest.json" ] || [ -f "$target/zgx-package" ] \
    || LC_ALL=C grep -aq -- "--verify-package" "$target/zeron" 2>/dev/null; then
    if ! "$target/zeron" --verify-package </dev/null >/dev/null; then
      echo "Zeron install: the staged desktop package is incomplete or damaged; existing installation was not modified." >&2
      return 1
    fi
  elif [ -d "$target/ui" ] || [ -d "$target/plugins-builtin" ]; then
    if [ ! -d "$target/ui" ] || [ ! -f "$target/ui/intro.luau" ] \
      || [ ! -d "$target/plugins-builtin" ] \
      || [ ! -f "$target/zeron-engine" ] || [ -L "$target/zeron-engine" ] \
      || [ ! -x "$target/zeron-engine" ] || [ ! -s "$target/zeron-engine" ]; then
      echo "Zeron install: the staged desktop package is incomplete or damaged; existing installation was not modified." >&2
      return 1
    fi
    local eng_ver eng_num
    ENG_OUT="$(mktemp)"
    if command -v timeout >/dev/null 2>&1; then
      timeout -s KILL 10 "$target/zeron-engine" --version </dev/null >"$ENG_OUT" || {
        rm -f "$ENG_OUT"
        ENG_OUT=""
        echo "Zeron install: the staged desktop engine helper could not start; existing installation was not modified." >&2
        return 1
      }
    else
      "$target/zeron-engine" --version </dev/null >"$ENG_OUT" || {
        rm -f "$ENG_OUT"
        ENG_OUT=""
        echo "Zeron install: the staged desktop engine helper could not start; existing installation was not modified." >&2
        return 1
      }
    fi
    eng_ver="$(head -n 2 "$ENG_OUT" 2>/dev/null || true)"
    rm -f "$ENG_OUT"
    ENG_OUT=""
    eng_num="${eng_ver#zeron-engine }"
    case "$eng_ver" in
      "zeron-engine "[0-9]*)
        case "$eng_num" in
          *[!A-Za-z0-9._+-]*)
            echo "Zeron install: the staged desktop engine helper reported an invalid version; existing installation was not modified." >&2
            return 1
            ;;
        esac
        ;;
      *)
        echo "Zeron install: the staged desktop engine helper reported an invalid version; existing installation was not modified." >&2
        return 1
        ;;
    esac
  fi
  return 0
}

if ! command -v flock >/dev/null 2>&1; then
  echo "Zeron install: 'flock' (from util-linux) is required to install safely." >&2
  exit 1
fi

mkdir -p "$APP_ROOT" "$RELEASES_ROOT"
exec 9>"$DATA_ROOT/.install.lock"
flock 9

HERE_REAL="$(cd "$HERE" && pwd -P)"
CURRENT_REAL=""
if [ -e "$APP_ROOT/current" ]; then
  CURRENT_REAL="$(cd "$APP_ROOT/current" && pwd -P 2>/dev/null || true)"
fi

if [ -n "$CURRENT_REAL" ] && [ "$HERE_REAL" = "$CURRENT_REAL" ]; then
  verify_staged_release "$HERE" || exit 1
  ACTIVE_DEST="$HERE"
  mkdir -p "$HOME/.local/bin"
  BIN_TMP="$HOME/.local/bin/.zeron.$$"
  rm -f "$BIN_TMP"
  ln -s "$APP_ROOT/current/zeron" "$BIN_TMP"
  if ! mv -Tf "$BIN_TMP" "$HOME/.local/bin/zeron"; then
    echo "Zeron install: could not update $HOME/.local/bin/zeron." >&2
    exit 1
  fi
  BIN_TMP=""
else
  if [ -e "$APP_ROOT/current" ] && [ ! -L "$APP_ROOT/current" ]; then
    echo "Zeron install: $APP_ROOT/current exists and is not a symlink; refusing to overwrite it." >&2
    exit 1
  fi
  GEN_ROOT="$(mktemp -d "$RELEASES_ROOT/$DIR_NAME.gen-XXXXXX")"
  GEN_DEST="$GEN_ROOT/$DIR_NAME"
  mkdir -p "$GEN_DEST"
  cp -Rp "$HERE/." "$GEN_DEST/"
  verify_staged_release "$GEN_DEST" || exit 1

  CUR_TMP="$APP_ROOT/.current.$$"
  rm -f "$CUR_TMP"
  ln -s "$GEN_DEST" "$CUR_TMP"
  PUBLISHING=1
  if ! mv -Tf "$CUR_TMP" "$APP_ROOT/current"; then
    PUBLISHING=0
    echo "Zeron install: could not update $APP_ROOT/current; existing installation was not modified." >&2
    exit 1
  fi
  CUR_TMP=""
  PUBLISHED=1
  PUBLISHING=0
  ACTIVE_DEST="$GEN_DEST"

  mkdir -p "$HOME/.local/bin"
  BIN_TMP="$HOME/.local/bin/.zeron.$$"
  rm -f "$BIN_TMP"
  ln -s "$APP_ROOT/current/zeron" "$BIN_TMP"
  if ! mv -Tf "$BIN_TMP" "$HOME/.local/bin/zeron"; then
    echo "Zeron install: could not update $HOME/.local/bin/zeron; previous releases were left intact." >&2
    exit 1
  fi
  BIN_TMP=""

  ACTIVE_REAL="$(cd "$APP_ROOT/current" && pwd -P 2>/dev/null || true)"
  GEN_REAL="$(cd "$GEN_DEST" && pwd -P)"
  if [ "$ACTIVE_REAL" = "$GEN_REAL" ]; then
    for old_gen in "$RELEASES_ROOT/$DIR_NAME.gen-"*; do
      [ -e "$old_gen" ] || [ -L "$old_gen" ] || continue
      [ "$old_gen" = "$GEN_ROOT" ] && continue
      old_real=""
      if [ -d "$old_gen/$DIR_NAME" ]; then
        old_real="$(cd "$old_gen/$DIR_NAME" && pwd -P 2>/dev/null || true)"
      fi
      [ -n "$ACTIVE_REAL" ] && [ "$old_real" = "$ACTIVE_REAL" ] && continue
      [ -n "$old_real" ] && [ "$old_real" = "$HERE_REAL" ] && continue
      case "$HERE_REAL" in
        "$old_gen" | "$old_gen"/*) continue ;;
      esac
      dir_in_use "$old_gen" && continue
      rm -rf "$old_gen" || echo "warn: could not remove superseded release at $old_gen" >&2
    done
    LEGACY_DEST="$APP_ROOT/$DIR_NAME"
    if [ -e "$LEGACY_DEST" ] || [ -L "$LEGACY_DEST" ]; then
      LEGACY_REAL=""
      if [ -d "$LEGACY_DEST" ]; then
        LEGACY_REAL="$(cd "$LEGACY_DEST" && pwd -P 2>/dev/null || true)"
      fi
      if [ -z "$LEGACY_REAL" ] || { [ "$LEGACY_REAL" != "$ACTIVE_REAL" ] && [ "$LEGACY_REAL" != "$HERE_REAL" ] && ! dir_in_use "$LEGACY_DEST"; }; then
        rm -rf "$LEGACY_DEST" || echo "warn: could not remove superseded release at $LEGACY_DEST" >&2
      fi
    fi
  fi
fi

install_desktop_entry() {
  src="$1"
  app="$2"
  [ -f "$src/zeron.desktop" ] && [ -f "$src/zeron.png" ] || return 1
  case "${XDG_DATA_HOME:-}" in
    /*) data_home="$XDG_DATA_HOME" ;;
    *) data_home="$HOME/.local/share" ;;
  esac
  apps_dir="$data_home/applications"
  icon_dir="$data_home/icons/hicolor/1024x1024/apps"
  bin="$app/current/zeron"
  icon="$app/current/zeron.png"
  case "$bin" in
    *[!A-Za-z0-9_./-]*)
      exec_bin="\"$(printf '%s' "$bin" | sed -e 's/\\/\\\\\\\\/g' -e 's/["`$]/\\\\&/g' -e 's/%/%%/g')\""
      ;;
    *) exec_bin="$bin" ;;
  esac
  try_bin="$(printf '%s' "$bin" | sed 's/\\/\\\\/g')"
  icon_val="$(printf '%s' "$icon" | sed 's/\\/\\\\/g')"

  mkdir -p "$apps_dir" "$icon_dir" || return 1
  entry_tmp="$apps_dir/.zeron.desktop.$$"
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
      Exec=*) printf 'Exec=%s %%u\n' "$exec_bin" ;;
      TryExec=*) printf 'TryExec=%s\n' "$try_bin" ;;
      Icon=*) printf 'Icon=%s\n' "$icon_val" ;;
      *) printf '%s\n' "$line" ;;
    esac
  done <"$src/zeron.desktop" >"$entry_tmp" || { rm -f "$entry_tmp"; return 1; }
  mv -f "$entry_tmp" "$apps_dir/zeron.desktop" || { rm -f "$entry_tmp"; return 1; }
  cp "$src/zeron.png" "$icon_dir/.zeron.png.$$" \
    && mv -f "$icon_dir/.zeron.png.$$" "$icon_dir/zeron.png" || return 1

  command -v update-desktop-database >/dev/null 2>&1 \
    && update-desktop-database "$apps_dir" >/dev/null 2>&1 || true
  [ -f "$data_home/icons/hicolor/icon-theme.cache" ] \
    && command -v gtk-update-icon-cache >/dev/null 2>&1 \
    && gtk-update-icon-cache -q -t -f "$data_home/icons/hicolor" >/dev/null 2>&1 || true
  return 0
}
install_desktop_entry "$ACTIVE_DEST" "$APP_ROOT" \
  || echo "warn: could not install the desktop entry — Zeron won't appear in application launchers"

echo "Installed Zeron $VERSION. It updates itself from now on."
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *) echo "Add ~/.local/bin to your PATH to run \`zeron\` from a terminal." ;;
esac
INSTALL
sed -i "s/__VERSION__/$VERSION/" "$STAGE/install.sh"
chmod 755 "$STAGE/install.sh"

tar -czf "$TARBALL" -C "$OUT_DIR" "$(basename "$STAGE")"
rm -rf "$STAGE"
echo "packaged: $TARBALL"
tar -tzf "$TARBALL"
