"""Check the public native client, including the runtime SDK pin."""
from pathlib import Path
import re
import sys
import tomllib
import unicodedata

root = Path(__file__).resolve().parents[2]
zgx = root / "apps/zgx"
app = zgx / "astra"
scripts = root / "scripts"
pin = "28e5009d4b92efc9b1a52b57bc49d54550345c0a"
failures = []


def check(ok, path, what):
    if not ok:
        failures.append(f"{path.relative_to(root)}: {what}")


pins = ("jcode-sdk", "jcode-build-support", "jcode-provider-core", "jcode-logging", "jcode-storage", "jcode-applet-types", "jcode-session-types")
manifest = app / "Cargo.toml"
deps = tomllib.loads(manifest.read_text())["dependencies"]
for crate in pins:
    info = deps[crate]
    check(info.get("rev") == pin and info.get("git") == "https://github.com/xenking/jcode",
          manifest, "Review the Jcode revision and bridge identity together")
check("iroh" in deps["jcode-sdk"]["features"], manifest, "Missing peer transport")
lock = zgx / "Cargo.lock"
packages = tomllib.loads(lock.read_text())["package"]
for crate in pins:
    resolved = [p.get("source", "") for p in packages if p["name"] == crate]
    check(len(resolved) == 1 and resolved[0].endswith("#" + pin),
          lock, f"Incorrect pin for {crate}")
check(not any(p["name"] == "jcode-base" or p["name"].startswith(("zeron-", "sentry")) for p in packages),
      lock, "Unexpected runtime dependency")
transport = app / "src/harness/transport.rs"
check(pin in transport.read_text() and "ensure_runtime: false" in transport.read_text(),
      transport, "Expected the matching, attach-only bridge")
# Follow the bundle's directory copy so new screens and controls cannot
# silently fall outside the text and upstream-service checks.
ui = set((zgx / "ui").glob("astra*.luau"))
ui.update(zgx / "ui" / name for name in ("app.luau", "theme.luau"))
for directory in ("ds", "account", "screens", "templates"):
    ui.update((zgx / "ui" / directory).rglob("*.luau"))
ui.discard(zgx / "ui/screens/settings/about.luau")  # upstream updater, excluded from bundle
entry = app / "src/main.rs"
check('root.join("app.luau")' in entry.read_text(), entry, "Unexpected UI entry point")
check('require("@app/screens/shell")' in (zgx / "ui/app.luau").read_text(),
      zgx / "ui/app.luau", "Expected the native Zeron shell")
paths = sorted(ui) + [p for p in app.rglob("*") if p.is_file() and "target" not in p.parts]
paths += [scripts / name for name in ("package-zgx-macos.sh", "fetch-sparkle.sh", "release-zgx-macos.sh")]
private = re.compile(r"/(?:Users|home)/[A-Za-z0-9._-]+/|/private/var/folders/|BEGIN (?:OPENSSH |RSA )?PRIVATE KEY|gh[pousr]_[a-zA-Z0-9]{30,}")
upstream = re.compile(r"(?:https?|wss?)://(?:[\w.-]+\.)?zeron\.sh\b|zeron-engine|ensure_runtime:\s*true|\.ensure_runtime\(")
for path in paths:
    check(not path.is_symlink(), path, "Symlink in the client tree")
    source = path.read_text()
    # A literal upstream placeholder for cloud project names.
    inspected = source.replace("/home/user/{short}", "") if path.name == "add_project.luau" else source
    # Studio's Press endpoint includes a literal path segment named home.
    if path.suffix == ".rs" and "desktop" in path.parts:
        inspected = inspected.replace("/api/places/home/press/", "/api/places/PRESS/")
    check(not private.search(inspected), path, "Check for a private path or credential")
    if path.name == "package-zgx-macos.sh":
        continue
    check(not upstream.search(source), path, "Unexpected upstream service or engine")
    if (path.name.endswith("_fixture.luau") or "tests" in path.parts or path.name == "tests.rs"
            or "ui_tests" in path.parts or "acceptance" in path.parts
            or path.name.endswith("_tests.rs")):
        continue
    if path in (zgx / "ui/ds/locale_en.luau", zgx / "ui/ds/emoji_data.luau"):
        continue  # Native language names and emoji aliases.
    if path == zgx / "ui/screens/chat/sensitive_terms.luau":
        # Credential labels are input data. Only allow a list of literals here.
        check(re.fullmatch(r'-- [^\n]*\nreturn table\.freeze\(\{(?:\s*"[\w ]+",)+\s*\}\)\s*',
                           source) is not None, path, "Expected a static list of input terms")
        continue
    if path in ui or (app / "src" in path.parents and path.suffix == ".rs"):
        # Test data and protocol payloads may contain any Unicode.
        production = source.split("#[cfg(test)]\nmod tests {")[0]
        check(not any(c.isalpha() and not c.isascii() and "LATIN" not in unicodedata.name(c, "")
                      for c in production), path, "Review non-English product copy")
if failures:
    sys.exit("\n".join(failures))
print(f"Zeron Jcode contracts passed for {len(paths)} files and Jcode {pin[:12]}")
