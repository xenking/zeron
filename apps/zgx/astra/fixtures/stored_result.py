"""macOS: python3 -BI astra/fixtures/stored_result.py /path/to/jcode [--legacy]

Replay a synthetic Code Mode result over a real daemon and its embedded bridge.
No model, credentials, exposed port, or request to a provider is required.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from jcode_pair import Pair
from paired_workspace import connect

SESSION = "session_stored_result_0001"


def seed(base, legacy):
    # Match result_artifact::render_text's complete lines in each 192-byte window.
    # CRLF and multibyte characters in the middle expose lossy copies.
    cases = ["Draft isolation", "Keyboard focus", "Project files", "Session trace", "Worker replies"]
    rows = [f"{i + 1:03}   ✓ {cases[i % 5]} · Workspace {i // 5 + 1} · {10 + i % 43} ms"
            + ("\r\n" if 80 <= i < 160 else "\n") for i in range(400)]
    payload = ("Release checks\n" + "".join(rows) + "End of checks\n").encode()
    size = len(payload)
    assert 16 * 1024 < size < 1024 * 1024
    head = payload[:192].rsplit(b"\n", 1)[0].decode() + "\n"
    tail = payload[-193:].split(b"\n", 1)[1].decode()
    omitted = size - len((head + tail).encode())
    digest = hashlib.sha256(payload).hexdigest()
    stored = base / "jcode/session-tool-results" / SESSION / digest
    stored.parent.mkdir(parents=True, mode=0o700)
    stored.write_bytes(payload)
    # Distinguish serving the preview from reading the original server file.
    os.utime(stored, ns=(0, stored.stat().st_mtime_ns))
    lines = payload.count(b"\n")
    body = (f"result:\nResult stored ({size} bytes): result:{digest}\n"
            f"{lines} lines, {omitted} bytes omitted. "
            f'read_result select={{"kind":"lines","offset":{head.count(chr(10))}}}.\n'
            f"{head}\n[…]\n{tail}\n")
    receipt = body + "\n[0 tool calls, 0.1s]"
    now = datetime.now(timezone.utc) - timedelta(minutes=1)

    def message(role, block, **extra):
        n = len(rows)
        rows.append(dict(role=role, content=[block], id=f"message-{n}",
                         timestamp=(now + timedelta(seconds=n)).isoformat(), **extra))

    rows = []
    message("user", dict(type="text", text="Check the release."))
    message("assistant", dict(type="tool_use", id="run-1", name="codemode", input=dict(code="return report")))
    message("user", dict(type="tool_result", tool_use_id="run-1", content=receipt, is_error=False),
            tool_duration_ms=100, codemode=dict(codemode_status="success", report_body_bytes=len(body.encode())))
    message("assistant", dict(type="text", text="The report is ready."))
    session = dict(id=SESSION, title="Release checks", custom_title="Release checks", short_name="checks",
                   created_at=rows[0]["timestamp"], updated_at=rows[-1]["timestamp"], saved=True, status="Closed",
                   working_dir=str(base / "workspace"), tool_allowlist=["codemode", "read_result"], messages=rows)
    (base / "jcode/sessions" / f"{SESSION}.json").write_text(json.dumps(session))
    (base / "spec.json").write_text(json.dumps(dict(
        handle=f"result:{digest}", size=size, preview=f"{head}\n[…]\n{tail}".strip(), receipt=receipt, legacy=legacy)))
    return stored


def verify(base, args):
    pair = Pair(base, [args.daemon])
    stored = seed(base, args.legacy)
    with ExitStack() as stack:
        pair.start(stack, embedded_bridge=True)
        query, caps = connect(stack, pair.api)
        assert ("stored_result_v1" in caps) == (not args.legacy), "Check daemon version and --legacy"
        assert [r["session_id"] for r in query("list_sessions")["sessions"]] == [SESSION]
        # Only the server owns this file. No original payload is passed into TestApp.
        with ThreadPoolExecutor(max_workers=1) as worker:
            test = worker.submit(pair.native_test, "isolated_stored_result",
                                 ASTRA_RESULT_HOME=str(base), ASTRA_RESULT_DAEMON=str(pair.daemon_pid),
                                 ASTRA_RESULT_API=str(pair.bridge_pid))
            while not test.done():
                if (base / "preview-ready").exists() and not (base / "open").exists():
                    assert stored.stat().st_atime_ns == 0, "Result read before Open stored result"
                    (base / "open").touch()
                if (base / "preview-restored").exists() and stored.exists():
                    assert not args.legacy and stored.stat().st_atime_ns > 0, "No server read"
                    stored.unlink()
                    (base / "removed").touch()
                time.sleep(0.02)
            test.result()
        assert (base / "passed").is_file(), "Native test was not exercised"
        refusal = (base / "passed").read_text()
        if args.legacy:
            assert stored.stat().st_atime_ns == 0
        else:
            assert not stored.exists()
        assert [r["session_id"] for r in query("list_sessions")["sessions"]] == [SESSION]
        usage = base / "jcode/request-usage-v1.sqlite3"
        if usage.exists():
            db = sqlite3.connect(usage.as_uri() + "?mode=ro", uri=True)
            try:
                assert db.execute("SELECT count(*) FROM requests").fetchone() == (0,)
            finally:
                db.close()
    if args.summary:
        spec = json.loads((base / "spec.json").read_text())
        with args.summary.open("x") as out:
            json.dump(dict(stored_result_v1=not args.legacy, provider_calls=0, bytes=spec["size"],
                           sha256=stored.name, read_before_click=False, exact_preview=True,
                           exact_copy=not args.legacy, preview_restored=not args.legacy,
                           refusal=refusal), out, indent=2)
            out.write("\n")
    print("PASS", "legacy preview" if args.legacy else "stored result + missing file", "no provider calls")


if __name__ == "__main__":
    if sys.platform != "darwin" or not __debug__:
        raise SystemExit("Requires macOS and enabled assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    parser.add_argument("--legacy", action="store_true", help="Require a daemon without stored_result_v1")
    parser.add_argument("--summary", type=Path, help="Save checked counters and digests in a new JSON file")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="z-result-", dir="/private/tmp") as tmp:
        verify(Path(tmp) / "lab-result", parser.parse_args())
