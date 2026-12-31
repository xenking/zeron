"""macOS: python3 -BI astra/fixtures/voice_live.py /path/to/jcode

Exercise native dictation through the real embedded bridge and a local Soniox double.
Only the microphone and provider are synthetic. No model or credentials are needed.
"""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import secrets
import select
import shutil
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from applet import SESSION, UNSENT
from jcode_pair import Pair, stop
from paired_workspace import connect


def provider(stack, pair):
    bun = shutil.which("bun")
    if not bun:
        raise SystemExit("Bun is required to run the loopback Soniox fixture")
    base = pair.base
    policy = "(version 1)(allow default)(deny network-outbound (remote ip))"
    process = subprocess.Popen(
        ["/usr/bin/sandbox-exec", "-p", policy, bun, HERE / "voice_live.ts"],
        cwd=base, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
        env=dict(HOME=str(base / "home"), TMPDIR=str(base / "tmp"), PATH="/usr/bin:/bin"),
    )
    stack.callback(process.stdout.close)
    stack.callback(stop, process)
    key = secrets.token_hex(24)
    with process.stdin as pipe:
        pipe.write(key)
    assert select.select([process.stdout], [], [], 8)[0], "Soniox fixture did not start"
    port = int(process.stdout.readline())
    assert 1024 < port < 65536
    pair.policy += f'(allow network-outbound (remote tcp "localhost:{port}"))'
    # Only the sandboxed Jcode pair has the throwaway provider credential.
    pair.env["SONIOX_API_KEY"] = key
    with (base / "jcode/config.toml").open("a") as config:
        config.write('[dictation]\nbackend = "soniox"\nmodel = "stt-rt-v6"\n'
                     f'base_url = "ws://127.0.0.1:{port}/transcribe-websocket"\n')
    return process


def check_streams(base):
    # The transport can close a moment after the client has received its final reply.
    report = base / "streams.jsonl"
    for _ in range(200):
        assert not (base / "failure").exists(), "Unexpected provider request or stream"
        if report.exists() and report.read_text().count("\n") >= 4:
            break
        time.sleep(0.02)
    else:
        raise AssertionError("Missing recording")
    streams = sorted(map(json.loads, report.read_text().splitlines()), key=lambda s: s["id"])
    assert [s["id"] for s in streams] == [1, 2, 3, 4]
    for stream in streams:
        assert stream["configured"] and stream["revisions"] == 2
        assert stream["samples"] >= 4 * 1920
    assert not streams[0]["eos"] and not streams[0]["final"]
    assert streams[1]["eos"]
    assert all(s["eos"] and s["final"] for s in streams[2:])
    assert streams[3]["samples"] == 60 * 16000


def verify(stack, base, binary, *, test_binary=None):
    pair = Pair(base, [binary])
    ws = provider(stack, pair)
    stamp = "2026-12-29T07:34:00.000Z"
    session = dict(id=SESSION, title="Live dictation", created_at=stamp, updated_at=stamp,
                   working_dir=str(base / "workspace"), status="Closed", short_name=SESSION,
                   saved=True, tool_allowlist=[], messages=[])
    (base / "jcode/sessions" / f"{SESSION}.json").write_text(json.dumps(session))
    applets = base / "jcode/agent_applets"
    applets.mkdir(exist_ok=True)
    card = dict(id="review", applet="jcode.agent", scope=dict(kind="session", session_id=SESSION),
                placement=dict(kind="inline", session_id=SESSION, anchor=dict(kind="end")),
                document=dict(revision=1, title="Draft review", state=dict(feedback=""),
                              view=dict(type="card", children=[dict(type="input", bind="feedback",
                                        multiline=True, placeholder="What should change?")])))
    (applets / f"{SESSION}.json").write_text(json.dumps(dict(instances=[card])))
    (base / ".allow-astra-applet").write_text("synthetic-live-only")
    (base / "dialog.json").write_text(json.dumps(dict(draft=UNSENT)))
    pair.start(stack, embedded_bridge=True)
    pair.env.pop("SONIOX_API_KEY")
    catalog, caps = connect(stack, pair.api)
    assert any(cap.startswith(f"local_session_daemon_v1={pair.daemon_pid}:") for cap in caps)
    assert {"transcribe_v1", "transcribe_stream_v1"}.issubset(caps), "Jcode needs live Soniox support"
    pair.native_test("isolated_live_dictation", test_binary=test_binary, ASTRA_APPLET_HOME=str(base),
                     ZGX_OFFSCREEN="1", ZGX_NO_ACTIVATE="1", ZGX_CLIPBOARD="memory",
                     ASTRA_APPLET_PID=str(pair.daemon_pid), ASTRA_API_PID=str(pair.bridge_pid))
    assert (base / "ok").is_file(), "Native test was not exercised"
    assert [s["session_id"] for s in catalog("list_sessions")["sessions"]] == [SESSION]
    assert not list((base / "controls").iterdir())
    assert ws.poll() is None
    check_streams(base)
    print("PASS four loopback streams, revised previews, cancel, discard, restart and 60-second limit")


if __name__ == "__main__":
    if sys.platform != "darwin" or not __debug__:
        raise SystemExit("Requires macOS and enabled Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    parser.add_argument("--test-binary", type=Path, help="Use a prebuilt astra test executable")
    args = parser.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="z-voice-", dir="/private/tmp") as scratch, ExitStack() as stack:
        verify(stack, Path(scratch) / "lab-applet", args.daemon, test_binary=args.test_binary)
