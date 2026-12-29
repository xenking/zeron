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
pin = "e8f1d4c4436a2ee5a9d5822a08016c7c74eba261"
failures = []


def check(ok, path, what):
    if not ok:
        failures.append(f"{path.relative_to(root)}: {what}")


manifest = app / "Cargo.toml"
deps = tomllib.loads(manifest.read_text())["dependencies"]
for crate in ("jcode-sdk", "jcode-build-support", "jcode-base", "jcode-applet-types"):
    info = deps[crate]
    check(info.get("rev") == pin and info.get("git") == "https://github.com/xenking/jcode",
          manifest, "Review the Jcode revision and bridge identity together")
check("iroh" in deps["jcode-sdk"]["features"], manifest, "Missing peer transport")
lock = zgx / "Cargo.lock"
packages = tomllib.loads(lock.read_text())["package"]
for crate in ("jcode-sdk", "jcode-build-support", "jcode-base", "jcode-applet-types"):
    resolved = [p.get("source", "") for p in packages if p["name"] == crate]
    check(len(resolved) == 1 and resolved[0].endswith("#" + pin),
          lock, f"Incorrect pin for {crate}")
check(not any(p["name"].startswith(("zeron-", "sentry")) for p in packages),
      lock, "Unexpected runtime dependency")
transport = app / "src/harness/transport.rs"
check(pin in transport.read_text() and "ensure_runtime: false" in transport.read_text(),
      transport, "Expected the matching, attach-only bridge")
ui = list((zgx / "ui").glob("astra*.luau"))
ui += list((zgx / "ui/screens").glob("*/jcode.luau"))
ui += [zgx / "ui/screens/settings/jcode.luau", zgx / "ui/app.luau", zgx / "ui/ds/composer.luau", zgx / "ui/screens/shell/page.luau",
       zgx / "ui/ds/lightbox.luau", zgx / "ui/ds/mermaid.luau"]
ui += [zgx / f"ui/screens/chat/{module}.luau"
       for module in ("markers", "pastes", "skills", "approvals", "dictation", "voice_preview", "routes", "results",
                      "peer", "project_header", "tool_result", "turn_diff", "side_question", "display_mode",
                      "modes", "swarm", "quick_controls", "quick_context", "managed")]
ui += [zgx / "ui/screens/shell/roles.luau"]
entry = app / "src/main.rs"
check('root.join("app.luau")' in entry.read_text(), entry, "Unexpected UI entry point")
check('require("@app/screens/shell")' in (zgx / "ui/app.luau").read_text(),
      zgx / "ui/app.luau", "Expected the native Zeron shell")
paths = ui + [p for p in app.rglob("*") if p.is_file() and "target" not in p.parts]
paths += [scripts / "package-zgx-macos.sh"]
private = re.compile(r"/(?:Users|home)/[A-Za-z0-9._-]+/|/private/var/folders/|BEGIN (?:OPENSSH |RSA )?PRIVATE KEY|gh[pousr]_[a-zA-Z0-9]{30,}")
upstream = re.compile(r"(?:https?|wss?)://(?:[\w.-]+\.)?zeron\.sh\b|zeron-engine|ensure_runtime:\s*true|\.ensure_runtime\(")
for path in paths:
    check(not path.is_symlink(), path, "Symlink in the client tree")
    source = path.read_text()
    check(not private.search(source), path, "Check for a private path or credential")
    if path.name == "package-zgx-macos.sh":
        continue
    check(not upstream.search(source), path, "Unexpected upstream service or engine")
    if (path.name.endswith("_fixture.luau") or "tests" in path.parts or path.name == "tests.rs"
            or "ui_tests" in path.parts or "acceptance" in path.parts
            or path.name.endswith("_tests.rs")):
        continue
    if path in ui or (app / "src" in path.parents and path.suffix == ".rs"):
        # Test data and protocol payloads may contain any Unicode.
        production = source.split("#[cfg(test)]\nmod tests {")[0]
        check(not any(c.isalpha() and not c.isascii() and "LATIN" not in unicodedata.name(c, "")
                      for c in production), path, "Review non-English product copy")
if failures:
    sys.exit("\n".join(failures))
print(f"Zeron Jcode contracts passed for {len(paths)} files and Jcode {pin[:12]}")
