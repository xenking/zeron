"""Drive an isolated Jcode API and a disposable Zeron window. No model requests."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import socket
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from jcode_pair import Pair


def verify(stack, pair):
    pair.start(stack, embedded_bridge=True)
    client = stack.enter_context(socket.socket(socket.AF_UNIX))
    client.settimeout(10)
    client.connect(str(pair.api))
    replies = stack.enter_context(client.makefile("rb"))

    def request(serial, name, **params):
        frame = dict(v=1, id=serial, req=name, **params)
        client.sendall(json.dumps(frame).encode() + b"\n")
        for _ in range(100):
            reply = json.loads(replies.readline())
            if reply.get("reply_to") == serial:
                return reply
        raise AssertionError("No response to " + name)

    hello = request(1, "hello", min_version=1, max_version=1, client="desktop-restore-test")
    assert "desktop_state_v1" in hello["capabilities"]
    assert request(2, "desktop_state_get", space="desktop")["rev"] == 0
    docs = {
        "layout": dict(rows=[[dict(panel="left", width=0.4), dict(panel="right", width=0.6)]]),
        "focus": dict(row=0, panel="right"),
        "panel/left": dict(kind="compose"),
        "panel/right": dict(kind="compose"),
        "draft/left": dict(text="Hold for review", cursor=0, model="missing", reasoning_effort="high"),
        "draft/right": dict(text="", cursor=0, model="fixture-only"),
    }
    changes = [dict(key=k, value=dict(v=1, **v)) for k, v in docs.items()]
    assert request(3, "desktop_state_put", space="desktop", device="Desktop",
                   expected_rev=0, changes=changes)["ev"] == "desktop_state_applied"
    pair.native_test("isolated_desktop_restore", ASTRA_RESTORE_HOME=str(pair.base),
                     ASTRA_RESTORE_PID=str(pair.bridge_pid), ZGX_OFFSCREEN="1",
                     ZGX_NO_ACTIVATE="1", ZGX_CLIPBOARD="memory")
    assert (pair.base / "passed").read_text() == "drafts restored"
    assert request(4, "desktop_state_get", space="desktop")["rev"] == 1
    assert request(5, "list_sessions").get("sessions") == []


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jcode", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="zj-restore-") as folder, ExitStack() as stack:
        verify(stack, Pair(Path(folder), [args.jcode]))
    print("PASS Desktop restore, split, offline choices and catalog, no writes or sessions")
