"""Opt-in, model-free Zeron tab sharing test with a private Jcode daemon on macOS."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
import os
from pathlib import Path
import select
import socket
from socketserver import BaseRequestHandler, ThreadingUnixStreamServer
import sys
import tempfile
import time
from threading import Barrier, Lock, Thread

sys.path.insert(0, str(Path(__file__).resolve().parent))
from jcode_pair import Pair
from paired_workspace import connect
from stream_live import LoopbackServer, Model

SPACE = "zeron-tabs"
PHASES = ("concurrent", "streaming", "choose", "waking", "opened", "resume", "pause", "bulk", "single")


class Bridge(BaseRequestHandler):
    """Transparent Unix hop after Iroh. Count requests, without saving transcripts."""

    def handle(self):
        with socket.socket(socket.AF_UNIX) as api:
            api.connect(str(self.server.api))
            buffers = {self.request: b"", api: b""}
            while True:
                readable, _, _ = select.select(list(buffers), [], [], 60)
                if not readable:
                    return
                for source in readable:
                    try:
                        data = source.recv(65536)
                        if not data:
                            return
                    except ConnectionError:
                        return
                    *lines, buffers[source] = (buffers[source] + data).split(b"\n")
                    for line in lines:
                        frame = json.loads(line)
                        if source is self.request:
                            if frame["req"] == "resolve_sessions":
                                self.server.lookups.append(frame["session_ids"])
                            elif frame["req"] == "list_sessions":
                                self.server.limits.append(frame.get("limit"))
                            elif frame["req"] == "desktop_state_watch_activity":
                                self.server.watches.append(frame["session_ids"])
                            phase = next((stage for stage in PHASES if (self.server.base / stage).exists()), "connect")
                            self.server.calls.append((phase, frame["req"], frame.get("session_id"), frame.get("space")))
                            if phase == "waking" and frame["req"] == "attach_session":
                                # Simulate a delayed join. The background client must recover the
                                # prefix while the owner continues to stream, including UTF-8.
                                deadline = time.monotonic() + 5
                                while len(self.server.model.stamps.get(0, [])) < 6:
                                    if time.monotonic() > deadline:
                                        raise TimeoutError("Owner did not stream the expected prefix")
                                    time.sleep(0.005)
                        # The writer receives an acknowledgement, not its own change broadcast.
                        # A later peer snapshot may already contain the next edit.
                        elif frame.get("ev") in ("desktop_state", "desktop_state_changed", "desktop_state_applied"):
                            self.server.states.append(frame)
                        elif frame.get("ev") == "desktop_state_activity" and frame.get("reply_to") is None:
                            self.server.pushes.append((frame["active"], frame["revision"], len(self.server.calls)))
                    try:
                        (api if source is self.request else self.request).sendall(data)
                    except ConnectionError:
                        return


def tabs(docs, *, final=False, take_shared=False, project=None):
    assert all(key in ("layout", "splits") or key.startswith(("panel/", "draft/")) for key in docs)
    slots = [slot["panel"] for row in docs.get("layout", {}).get("rows", []) for slot in row]
    panels = [docs["panel/" + name] for name in slots]
    # The service stages large writes in 64-entry transactions before switching layout.
    if final:
        assert {k[6:] for k in docs if k.startswith("panel/")} == set(slots)
        assert {k[6:] for k in docs if k.startswith("draft/")} == {slots[0]}
        assert docs["draft/" + slots[0]]["text"] == ("Concurrent owner changes" if take_shared else "Offline changes on laptop")
    for key, panel in docs.items():
        if key.startswith("panel/"):
            if panel["kind"] == "compose":
                assert project and panel == dict(v=1, kind="compose", working_dir=project) and not final, panel
            else:
                assert panel == dict(v=1, kind="session", session_id=panel["session_id"])
        if key.startswith("draft/"):
            assert set(panel) <= {"v", "text", "cursor", "model", "reasoning_effort", "attachments"}
    assert "upload-" not in json.dumps(docs)
    return [panel.get("session_id") for panel in panels]


def local_stream(stack, base):
    server = stack.enter_context(LoopbackServer(("127.0.0.1", 0), Model))
    server.ready, server.lock = Barrier(1), Lock()
    server.stamps, server.posts = {}, 0
    server.chunks, server.interval = 40, .06
    Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.shutdown)
    (base / "stream").touch()
    return server


def check_stream(stream, peer, sid, query, wake):
    sends = [(phase, name, session) for phase, name, session, _ in peer.calls
             if name.startswith("send_") or name in ("create_session", "queue_prompt")]
    assert sends == ([("streaming", "send_message", sid)] if stream and not wake else []), sends
    if not stream:
        return
    assert stream.posts == 1 and len(stream.stamps[0]) == stream.chunks
    expected = " ".join(f"S{i:04}ж" for i in range(stream.chunks))
    # Read the stored snapshot and journal without attaching a third chat window.
    saved = query("peek_session", session_id=sid, limit=12)
    assert saved["ev"] == "history" and saved["session_id"] == sid
    turns = [(row["role"], row["content"]) for row in saved["messages"]]
    assert turns == [("user", "stream test"), ("assistant", expected)], (
        "Unexpected B history", [(role, len(text)) for role, text in turns]
    )


def check_wake(peer, ids):
    assert any(set(batch) == set(ids) for batch in peer.watches)
    assert all(set(batch) <= set(ids) for batch in peer.watches)
    assert [active for active, _, _ in peer.pushes] == [[ids[1]], []], peer.pushes
    (_, start_rev, start), (_, stop_rev, stop) = peer.pushes
    assert start_rev < stop_rev
    attaches = [(phase, sid) for phase, name, sid, _ in peer.calls[start:stop] if name == "attach_session"]
    assert attaches == [("waking", ids[1])], attaches


def verify(stack, pair, count, reconnect, restore, newer, layout, media, stream=None, take_shared=False, wake=False, test_binary=None):
    if take_shared:
        (pair.base / "take-shared").touch()
    if media:
        (pair.base / "media").touch()
    pair.start(stack, embedded_bridge=True)
    query, caps = connect(stack, pair.api)
    assert "desktop_state_v1" in caps
    if wake:
        assert stream and "desktop_activity_v1" in caps
        (pair.base / "wake").touch()
    assert query("desktop_state_get", space=SPACE)["rev"] == 0

    def create(name):
        with ExitStack() as client:
            request, _ = connect(client, pair.api)
            sid = request("create_session", working_dir=str(pair.base / "workspace"))["session"]["session_id"]
            assert request("rename_session", session_id=sid, title=name)["ev"] == "ok"
            return sid

    cold = [create(f"Restored {i:03d}") for i in range(count - 2)]
    ids = [create("Workspace A"), create("Workspace B"), *cold]
    hidden = [create("Not open")]
    if restore:
        (pair.base / "restore").touch()

    (pair.base / "count").write_text(str(count))
    if layout:
        assert "desktop_splits_v1" in caps
        (pair.base / "layout").touch()
    if reconnect:
        (pair.base / "reconnect").touch()
    for side in ("owner", "viewer"):
        (pair.base / side / "tmp").mkdir(parents=True)
        (pair.base / side / "jcode").mkdir()
    peer = stack.enter_context(ThreadingUnixStreamServer(str(pair.base / "peer.sock"), Bridge))
    peer.base, peer.api, peer.calls, peer.states = pair.base, pair.api, [], []
    peer.lookups, peer.limits = [], []
    peer.watches, peer.pushes, peer.model = [], [], stream
    Thread(target=peer.serve_forever, daemon=True).start()
    stack.callback(peer.shutdown)
    beyond_legacy = set()
    with ThreadPoolExecutor(max_workers=1) as pool:
        run = pool.submit(pair.native_test, "isolated_iroh_tabs", test_binary=test_binary, ASTRA_TABS_HOME=str(pair.base),
                          ASTRA_TABS_PID=str(pair.bridge_pid), ZGX_OFFSCREEN="1",
                          ZGX_NO_ACTIVATE="1", ZGX_CLIPBOARD="memory")
        if restore:
            # Grow the catalog while the source window is closed. The clients share no profile.
            while not (pair.base / "saved").exists() and not run.done():
                time.sleep(0.05)
            if run.done():
                run.result()
                raise AssertionError("Source never paused for restore")
            try:
                hidden.extend(create(f"Newer {i}") for i in range(newer - 1))
                page = query("list_sessions", limit=100, include_archived=True)["sessions"]
                missing = set(ids).difference(row["session_id"] for row in page)
                assert len(missing) == min(count, max(0, count + newer - 100))
                legacy = query("list_sessions", limit=256, include_archived=True)["sessions"]
                beyond_legacy = set(ids).difference(row["session_id"] for row in legacy)
                assert len(beyond_legacy) == max(0, count + newer - 256)
                print(f"Catalog {count + newer}: outside first 100 = {len(missing)}, "
                      f"outside first 256 = {len(beyond_legacy)}", flush=True)
            finally:
                (pair.base / "seeded").touch()
        run.result()
    for side in ("owner", "viewer"):
        assert (pair.base / side / "passed").exists()

    totals = Counter((phase, name) for phase, name, _, _ in peer.calls)
    expected = [("single", ids[0]), ("opened" if layout or wake else "choose", ids[1]), ("concurrent", ids[1])]
    if wake:
        if reconnect:
            expected.insert(-1, ("opened", ids[0]))
        expected.insert(-1, ("waking", ids[1]))
        check_wake(peer, ids)
    if reconnect:
        expected.insert(1, ("resume", ids[0]))
    actual = [(phase, sid) for phase, name, sid, _ in peer.calls if name == "attach_session"]
    assert actual == expected, (actual, expected)
    writes = [space for _, name, _, space in peer.calls if name == "desktop_state_put"]
    assert writes == [SPACE] * (3 - int(take_shared) + int(layout) + (3 if media else 0) + (2 if stream and not wake else 0)), (writes, totals)
    check_stream(stream, peer, ids[1], query, wake)
    assert any(name == "desktop_state_subscribe" and space == SPACE for _, name, _, space in peer.calls)
    assert totals["bulk", "hello"] == 0
    stream_phase = "waking" if wake else "streaming"
    for phase in ("connect", "single", "bulk", "resume", "opened", "waking", "choose", "streaming", "concurrent"):
        histories = totals[phase, "get_history_page"] + totals[phase, "get_history"]
        # TurnDone refreshes the transcript exactly once after the live deltas.
        assert histories == totals[phase, "attach_session"] + int(stream is not None and phase == stream_phase)
    assert not reconnect or totals["resume", "hello"] == 2  # focused chat and the state channel
    if "resolve_sessions_v1" in caps:
        assert peer.lookups and all(set(batch) <= set(ids) for batch in peer.lookups)
        assert beyond_legacy <= set().union(*peer.lookups)
    else:
        assert not peer.lookups and 256 in peer.limits
    print("Iroh calls", sorted(totals.items()), flush=True)
    docs, snapshots, attachments = {}, [], []
    for event in peer.states:
        assert event["space"] == SPACE
        if event["ev"] == "desktop_state":
            docs.clear()
        for entry in event["entries"]:
            if entry.get("value") is None:
                docs.pop(entry["key"], None)
            else:
                docs[entry["key"]] = entry["value"]
        snapshots.append(tabs(docs, project=str(pair.base / "workspace") if media else None))
        for key, value in docs.items():
            if key.startswith("draft/") and value.get("attachments"):
                assert media and "/private/tmp" not in json.dumps(value)
                assert len(value["attachments"]) == 2
                assert value["attachments"][1]["label"] == "details.md"
                if value["text"].endswith(" after"):
                    assert value["cursor"] == len("Before [#image 1][#file 1]")
                attachments.append(value["text"])
    if media:
        assert set(attachments) == {"Before [#image 1][#file 1] after" + suffix for suffix in ("", "!")}
    assert ids in snapshots and snapshots[-1] == ids[1:], [len(s) for s in snapshots]
    final = query("desktop_state_get", space=SPACE)
    assert tabs({e["key"]: e["value"] for e in final["entries"]}, final=True, take_shared=take_shared) == ids[1:]
    assert query("desktop_state_get", space="desktop")["rev"] == 0
    assert sorted(s["session_id"] for s in query("list_sessions", limit=count + len(hidden))["sessions"]) == sorted(ids + hidden)
    delivery = "one Iroh send, two live views, exact history" if stream else "no prompts"
    if wake:
        delivery = "one owner turn, busy push → one background attach → idle push, no viewer send, exact history"
    print(f"PASS Iroh: {count} shared, {len(expected)} attaches, {count - 1} left, bidirectional drafts, conflict after restart, {delivery}")


if __name__ == "__main__":
    if not __debug__ or sys.platform != "darwin":
        raise SystemExit("Requires macOS with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jcode", type=Path)
    parser.add_argument("--stream", action="store_true", help="Send from the viewer and stream a local SSE reply on both clients")
    parser.add_argument("--wake", action="store_true", help="With --stream, send from the owner to a parked viewer tab")
    parser.add_argument("--tabs", type=int, default=2, help="Share 2 to 99 tabs, plus one unshared control")
    parser.add_argument("--reconnect", action="store_true", help="Disconnect and connect before choosing B")
    parser.add_argument("--restore", action="store_true", help="Restart the owner with a larger session catalog")
    parser.add_argument("--newer", type=int, default=16, help="Total unshared chats on restart, e.g. 164 with resolve_sessions_v1")
    parser.add_argument("--layout", action="store_true", help="Drag the split divider from both clients")
    parser.add_argument("--media", action="store_true", help="Share an unsent inline PNG and file between private profiles")
    parser.add_argument("--take-shared", action="store_true", help="Use the newer server draft after the offline conflict")
    parser.add_argument("--test-binary", type=Path, help="Existing native test compiled by justrust test --no-run")
    args = parser.parse_args()
    if args.wake and not args.stream:
        parser.error("--wake requires --stream")
    if args.layout and args.tabs != 2:
        parser.error("--layout requires two tabs")
    if not 2 <= args.tabs <= 99:
        parser.error("--tabs must be between 2 and 99")
    if not 1 <= args.newer <= 256 or (args.newer != 16 and not args.restore):
        parser.error("--newer accepts 1 to 256 with --restore")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="zj-tabs-") as folder, ExitStack() as stack:
        base = Path(folder)
        stream = local_stream(stack, base) if args.stream else None
        pair = Pair(base, [args.jcode.resolve(strict=True)], provider=stream.server_port if stream else None)
        verify(stack, pair, args.tabs, args.reconnect, args.restore, args.newer, args.layout, args.media, stream, args.take_shared, args.wake,
               args.test_binary.resolve(strict=True) if args.test_binary else None)
