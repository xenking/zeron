"""macOS: python3 -BI astra/fixtures/ask_files_live.py /path/to/jcode

Run a native OpenClientAsk against a disposable Unix socket pair. No model call.
"""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from jcode_pair import Pair


def verify(stack, base, binary):
    pair = Pair(base, [binary, binary.with_name("jcode-harness-api-bridge")])
    pair.env["JCODE_SKIP_UPDATE"] = "1"
    with (base / "jcode/config.toml").open("a") as cfg:
        cfg.write("[api]\nallow_remote = false\n")
    stamp = "2026-12-29T07:34:00.000Z"
    session = dict(id="session_reply_files_0001", title="Reply files", created_at=stamp,
                   updated_at=stamp, working_dir=str(base / "workspace"), status="Closed",
                   saved=True, tool_allowlist=["ask"], messages=[])
    (base / "jcode/sessions" / f'{session["id"]}.json').write_text(json.dumps(session))
    (base / ".allow-astra-ask").write_text("synthetic-only")
    pair.start(stack)
    pair.native_test(
        "isolated_native_ask_files", ASTRA_ASK_HOME=str(base),
        ASTRA_DAEMON_PID=str(pair.daemon_pid), ASTRA_API_PID=str(pair.bridge_pid),
        JUSTRUST_NO_TELEMETRY="1", ZGX_OFFSCREEN="1", ZGX_NO_ACTIVATE="1", ZGX_CLIPBOARD="memory",
        HOME=pair.env["HOME"], CFFIXED_USER_HOME=pair.env["HOME"],
        XDG_CONFIG_HOME=pair.env["XDG_CONFIG_HOME"],
        RUSTUP_HOME=os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup")),
        CARGO_HOME=os.environ.get("CARGO_HOME", str(Path.home() / ".cargo")),
    )
    assert (base / "ok").is_file(), "Native test was not exercised"
    assert not list((base / "controls").iterdir())
    print("PASS Ask paste, drop, preview, reconnect, separate draft and exact reply without a prompt")


if __name__ == "__main__":
    if sys.platform != "darwin" or not __debug__:
        raise SystemExit("Requires macOS and enabled Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="z-ask-", dir="/private/tmp") as scratch, ExitStack() as stack:
        verify(stack, Path(scratch) / "lab-ask", parser.parse_args().daemon)
