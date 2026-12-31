"""Drive Zeron with real desktop tool calls from an isolated local Jcode daemon.

Run with python3 -I desktop_control.py /path/to/jcode /path/to/jcode-harness-api-bridge.
The scripted loopback provider never requests shell commands, files or other tools.
"""

import argparse
from contextlib import ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import sys
import tempfile
from threading import Thread

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
from jcode_pair import Pair
from paired_workspace import connect

PRIMARY = "session_ade_guide_0001"
OTHER = "session_ade_other_0002"
CODE = """fn split_tokens(fresh: u64, cached: u64) -> (u64, u64) {
    let total = fresh + cached;
    let charged = total - cached;
    (charged, cached)
}
"""
# User prompt, final answer, expected tool calls. The model only receives
# the target dynamically via the first successful list, never via a fixture.
STEPS = {
    "private": ("Can you see my window?", "No windows are shared.", ["empty"]),
    "guide": ("Show how we separate cached tokens.", "Lines 2–4 keep the totals separate.",
              ["list", "state", "highlight"]),
    "paused": ("Show me the function signature.", "Ready when you are.", ["paused", "offer"]),
    "denied": ("Check whether you can send or change access.", "Both actions were refused.",
               ["current", "send", "settings"]),
    "other": ("Check this window from the other chat.", "This chat has no access.",
              ["empty", "foreign"]),
    "revoked": ("Can you still see this window?", "Window access has ended.",
                ["empty", "foreign"]),
    "menu": ("Show the model selector.", "The model menu is open.", ["full", "anchors", "picker"]),
    "propose": ("Propose a change to line wrapping.", "Review the setting before applying it.",
                ["preferences", "send", "access", "change"]),
}


def text_of(message):
    data = message.get("content") or ""
    return data if isinstance(data, str) else "".join(part.get("text", "") for part in data)


def check_result(server, step, result):
    if step in {"send", "settings", "foreign", "access"}:
        expected = {
            "send": "Unavailable for this action, window or session.",
            "settings": "No such selector for this session and access level.",
            "foreign": "window not found on this host",
            "access": "This preference cannot be changed by an agent.",
        }[step]
        assert expected in result, f"Missing denial for {step}"
        return
    data, _ = json.JSONDecoder().raw_decode(result[result.index("{"):])
    if step == "empty":
        assert data["windows"] == []
    elif step in {"list", "full"}:
        window, = data["windows"]
        policy = "full" if step == "full" else "navigation"
        assert window["client"] == "Zeron" and window["access"] == policy
        if step == "full":
            assert server.target != window["target"], "The revoked target was reused"
        assert window["sessions"] == [dict(session_id=PRIMARY)]
        server.target = window["target"]
        assert server.target == dict(window_id=window["window_id"], session_id=PRIMARY)
    elif step in {"state", "current", "paused"}:
        panel = data["panel"]
        assert panel["policy"] == "navigation" and panel["follow"] is (step != "paused")
        assert "code:relative/path.rs#L23-L28" in panel["selectors"]
        assert "preferences" not in panel and "composer" not in panel
        if step == "paused":
            assert panel["file"] is None
        if step == "current":
            assert panel["file"]["start"] == 2 and panel["file"]["end"] == 4
    elif step == "anchors":
        panel = data["panel"]
        assert panel["policy"] == "full"
        assert "Model picker" in panel["menus"] and "Add" in panel["menus"]
        assert "Cost" in panel["rig_sections"]
    elif step == "preferences":
        assert data["panel"]["policy"] == "full"
        server.wrap = data["panel"]["preferences"]["word_wrap"]
        assert type(server.wrap) is bool
    elif step in {"highlight", "picker"}:
        assert data["status"] == "scheduled" and data["sent"] is False
    elif step in {"offer", "change"}:
        assert data["status"] == "pending" and data["requires_user"] is True
    else:
        raise AssertionError(step)


def command(server, step):
    if step in {"empty", "list", "full"}:
        return dict(action="list")
    target = server.target
    if step in {"state", "current", "paused", "foreign", "preferences", "anchors"}:
        return dict(action="state", target=target)
    if step == "send":
        return dict(action="send", target=target, allow_user_window=True)
    if step == "change":
        return dict(action="click", target=target, selector="setting:word_wrap=" + json.dumps(not server.wrap))
    selector = {
        "access": "setting:access=full",
        "picker": "menu:Model picker",
        "highlight": "code:src/guide.rs#L2-L4",
        "offer": "code:src/guide.rs#L1",
        "settings": "setting:access=full",
    }[step]
    return dict(action="click", target=target, selector=selector)


def answer(server, request):
    messages = request.get("messages", [])
    # Jcode can append a tool reminder with role=user between the call and its reply.
    match = next((key for m in reversed(messages) if m["role"] == "user"
                  for key, (label, _, _) in STEPS.items() if label in text_of(m)), None)
    if not match or not request.get("tools"):
        return dict(content="Review token accounting")
    assert [t["function"]["name"] for t in request["tools"]] == ["desktop"], "Unexpected tools"
    replies = {m["tool_call_id"]: text_of(m) for m in messages if m["role"] == "tool"}
    _, final, steps = STEPS[match]
    for i, step in enumerate(steps):
        call = f"call_ade_{match}_{i}"
        if call in server.checked:
            continue
        if call in replies:
            assert call in server.sent
            check_result(server, step, replies[call])
            server.checked.add(call)
            continue
        assert call not in server.sent, f"Missing desktop result for {step}"
        server.sent.add(call)
        args = command(server, step)
        args["intent"] = "Verify navigation in the selected chat"
        return dict(tool_calls=[dict(id=call, type="function",
                                     function=dict(name="desktop", arguments=json.dumps(args)))])
    (server.base / f"done-{match}").touch()
    return dict(content=final)


class Script(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.respond("application/json", json.dumps(
            dict(data=[dict(id="fixture-only", object="model")])).encode())

    def respond(self, mime, body):
        self.send_response(200)
        self.send_header("content-type", mime)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        if self.headers.get("Authorization") != "Bearer " + self.server.key:
            self.send_error(403)
            return
        request = json.loads(self.rfile.read(int(self.headers["content-length"])))
        try:
            msg = dict(role="assistant", **self.server.answer(self.server, request))
        except Exception as error:
            (self.server.base / "failure").write_text(f"{type(error).__name__}: {error}")
            msg = dict(role="assistant", content="Desktop check failed.")
        meta = dict(id="ade", model="fixture-only")
        usage = dict(prompt_tokens=120, completion_tokens=12, total_tokens=132)
        finish = "tool_calls" if "tool_calls" in msg else "stop"
        if not request.get("stream"):
            result = dict(**meta, object="chat.completion", usage=usage,
                          choices=[dict(index=0, message=msg, finish_reason=finish)])
            self.respond("application/json", json.dumps(result).encode())
            return

        def chunk(choice, **extra):
            result = dict(**meta, object="chat.completion.chunk", choices=[dict(index=0, **choice)], **extra)
            return b"data: " + json.dumps(result).encode() + b"\n\n"

        for i, tool in enumerate(msg.get("tool_calls", [])):
            tool["index"] = i
        body = chunk(dict(delta=msg)) + chunk(dict(delta={}, finish_reason=finish), usage=usage)
        self.respond("text/event-stream", body + b"data: [DONE]\n\n")


def verify(stack, base, binaries, *, test_binary=None):
    http = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Script))
    http.answer = answer
    http.base = base
    http.key = secrets.token_hex(24)
    http.sent = set()
    http.checked = set()
    Thread(target=http.serve_forever, daemon=True).start()
    stack.callback(http.shutdown)
    lab = Pair(base, binaries, provider=http.server_port, key=http.key)
    (base / ".allow-astra-ade").write_text("synthetic-only")
    (base / "dialog.json").write_text(json.dumps(STEPS))
    source = base / "workspace/src/guide.rs"
    source.parent.mkdir()
    source.write_text(CODE)
    for sid, title in [(PRIMARY, "Token accounting"), (OTHER, "Second chat")]:
        stamp = "2026-12-29T07:34:00.000Z"
        session = dict(id=sid, title=title, custom_title=title, created_at=stamp, updated_at=stamp,
                       working_dir=str(base / "workspace"), status="Closed", short_name=sid,
                       saved=True, tool_allowlist=["desktop"], messages=[])
        (base / "jcode/sessions" / f"{sid}.json").write_text(json.dumps(session))
    lab.start(stack)
    # The bridge exits after 30 s with no clients. Hold a read-only
    # connection while a cold native build runs, without attaching any chat.
    catalog, capabilities = connect(stack, lab.api)
    assert any(c.startswith(f"local_session_daemon_v1={lab.daemon_pid}:") for c in capabilities)
    lab.native_test("isolated_ade_control", test_binary=test_binary, ASTRA_ADE_HOME=str(base),
                    ASTRA_ADE_PID=str(lab.daemon_pid), ASTRA_API_PID=str(lab.bridge_pid))
    assert (base / "ok").is_file() and not (base / "failure").exists()
    assert all((base / f"done-{name}").is_file() for name in STEPS)
    assert not list((base / "controls").iterdir())
    assert {s["session_id"] for s in catalog("list_sessions")["sessions"]} == {PRIMARY, OTHER}
    assert source.read_text() == CODE
    assert http.checked == http.sent
    assert len(http.sent) == sum(len(steps) for _, _, steps in STEPS.values())
    print(f"PASS {len(http.sent)} desktop tool calls from two local Jcode sessions")


if __name__ == "__main__":
    if sys.platform != "darwin" or not __debug__:
        raise SystemExit("Requires macOS and enabled Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    parser.add_argument("bridge", type=Path)
    parser.add_argument("--test-binary", type=Path, help="Use a prebuilt astra test executable")
    args = parser.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="z-ade-", dir="/private/tmp") as scratch:
        with ExitStack() as stack:
            verify(stack, Path(scratch) / "lab-ade", [args.daemon, args.bridge], test_binary=args.test_binary)
