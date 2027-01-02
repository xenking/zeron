"""Run synthetic SSE through real local Jcode and an offscreen ZGX test on macOS.

python3 -BI astra/fixtures/stream_live.py /path/to/jcode --out /tmp/stream-results
Pass --test-binary to reuse an astra test executable built with justrust.
--parallel adds 52 simultaneous replies. Source and View samples are grouped by tab,
then by marker. Frame times always cover the foreground tab only.
--iroh routes the same cases through a direct loopback QUIC peer. It requires
--test-binary for sandboxing. Use separate output directories per transport.
--iroh --mixed runs one 53-tab case. After three replies start, advance only
the idle clock, then measure the remaining live streams and client memory.
Add --soak to use real idle time and reopen sleeping tabs from the tab strip.
"""

import argparse
from contextlib import ExitStack
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import socket
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Barrier, Lock, Thread
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from jcode_pair import Pair

TEST = "desktop::acceptance::stream_live::isolated_stream_timing"
HISTORY_BYTES = 64 * 1024


def warm_history(tab):
    rows = []
    for n in range(16):
        text = (f"History {tab:03}/{n:02} " + "Synthetic conversation. " * 180)[:4095] + "."
        rows.append(dict(id=f"warm-{tab}-{n}", role="assistant" if n % 2 else "user",
                         timestamp=f"2026-01-01T00:00:{n:02}Z", content=[dict(type="text", text=text)]))
    assert sum(len(m["content"][0]["text"].encode()) for m in rows) == HISTORY_BYTES
    return rows


class LoopbackServer(ThreadingHTTPServer):
    request_queue_size = 128


class Model(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path not in ("/v1/models", "/models"):
            self.send_error(404)
            return
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b'{"object":"list","data":[{"id":"fixture-only","object":"model"}]}')

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        ids = [int(m or 0) for msg in body["messages"] if msg.get("role") == "user"
               for m in re.findall(r"\bstream test(?: ([0-9]{2}))?\b", str(msg.get("content")))]
        with self.server.lock:
            self.server.posts += 1
            if (self.path != "/v1/chat/completions" or not body.get("stream") or len(ids) != 1
                    or ids[0] >= self.server.ready.parties or ids[0] in self.server.stamps):
                self.send_error(400)
                return
            stream = ids[0]
            self.server.stamps[stream] = stamps = []
        self.connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()

        def emit(delta, stop=None):
            frame = dict(id=f"chatcmpl-stream-{stream}", object="chat.completion.chunk", model="fixture-only",
                         created=int(time.time()), choices=[dict(index=0, delta=delta, finish_reason=stop)])
            self.wfile.write(b"data: " + json.dumps(frame, ensure_ascii=False).encode() + b"\n\n")

        emit({"role": "assistant"})
        # Wait for every request before timing the first content delta.
        self.server.ready.wait()
        for index in range(self.server.chunks):
            if index and self.server.interval:
                time.sleep(self.server.interval)
            token = (" " if index else "") + f"S{stream * self.server.chunks + index:04}ж"
            stamps.append(time.time_ns() // 1000)
            emit({"content": token})
        emit({}, "stop")
        self.wfile.write(b"data: [DONE]\n\n")


def run_case(args, binaries, base, tabs, chunks, interval, streams=1):
    with ExitStack() as stack:
        server = stack.enter_context(LoopbackServer(("127.0.0.1", 0), Model))
        server.ready, server.lock = Barrier(streams, timeout=15), Lock()
        server.stamps, server.posts = {}, 0
        server.chunks, server.interval = chunks, interval
        Thread(target=server.serve_forever, daemon=True).start()
        stack.callback(server.shutdown)
        pair = Pair(base, binaries, provider=server.server_port, key=secrets.token_hex(24))
        config = dict(tabs=tabs, chunks=chunks, interval_ms=interval * 1000, streams=streams)
        if args.iroh:
            config["iroh"] = True
        if args.cycle:
            config["cycle"] = True
        if args.mixed:
            config.update(mixed=True, history_bytes_per_idle_tab=HISTORY_BYTES)
        if args.soak:
            config["soak"] = True
        (base / "timing.json").write_text(json.dumps(config))
        for index in range(tabs):
            sid = f"session_stream_{index:03}"
            date = "2026-01-01T00:00:00Z"
            data = dict(id=sid, title=f"Test {index}", created_at=date, updated_at=date,
                        working_dir=str(base / "workspace"), status="Closed", saved=True,
                        tool_allowlist=["ask"], messages=[])
            if args.mixed and index >= streams:
                data["messages"] = warm_history(index)
                data["updated_at"] = data["messages"][-1]["timestamp"]
            (base / "jcode/sessions" / (sid + ".json")).write_text(json.dumps(data))
        pair.env["JCODE_SKIP_UPDATE"] = "1"
        with (base / "jcode/config.toml").open("a") as cfg:
            cfg.write("[api]\nallow_remote = false\n")
        pair.start(stack)
        config_env = dict(ASTRA_STREAM_TEST=str(base), ZGX_OFFSCREEN="1",
                          ZGX_NO_ACTIVATE="1", ZGX_CLIPBOARD="memory", JCODE_DESKTOP_MUTE_SOUNDS="1")
        if args.test_binary:
            # Keep the test host separate from both the build environment and the daemon.
            env = dict(pair.env, **config_env, ASTRA_PROFILE=str(base / "profile"))
            env["JCODE_HOME"] = str(base / "client")
            policy = f'(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote unix-socket (literal "{pair.api}")))'
            policy += '(deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.securityd.xpc"))'
            if args.iroh:
                # Only the in-process peer gets the bridge path. A default SDK
                # connection must fail rather than bypassing the measured route.
                env.pop("OPENAI_COMPAT_API_KEY")
                env["JCODE_API_SOCKET"] = str(base / "client/no-local-api.sock")
                env["JCODE_SOCKET"] = str(base / "client/no-local-daemon.sock")
                env["JCODE_RUNTIME_DIR"] = str(base / "client")
                policy += '(allow network-outbound (remote udp "localhost:*"))'
                policy += f'(deny file-read* file-write* (subpath "{base}/jcode"))'
            subprocess.run(["/usr/bin/sandbox-exec", "-p", policy, args.test_binary, "--ignored",
                            "--exact", TEST, "--test-threads=1"], env=env, cwd=base,
                           check=True, timeout=150 if args.soak else 100)
        else:
            pair.native_test(TEST, **config_env)
        samples = json.loads((base / "client.json").read_text())
        if args.iroh:
            assert samples.get("iroh_connections") == 1, "expected one shared Iroh connection"
            assert samples.get("iroh_streams", 0) >= tabs, "missing authenticated Iroh streams"
        deadline = time.monotonic() + 8
        for i in range(streams):
            expected = " ".join(f"S{i * chunks + k:04}ж" for k in range(chunks))
            path = base / f"jcode/sessions/session_stream_{i:03}.json"
            while True:
                rows = json.loads(path.read_text())["messages"]
                answers = [row for row in rows if row["role"] == "assistant"]
                texts = ["".join(block.get("text", "") for block in row["content"]) for row in answers]
                if texts == [expected]:
                    break
                if time.monotonic() >= deadline:
                    raise AssertionError(f"Missing, changed or duplicate stored response in tab {i}")
                time.sleep(0.1)
        if args.mixed:
            for index in range(streams, tabs):
                path = base / f"jcode/sessions/session_stream_{index:03}.json"
                rows = json.loads(path.read_text())["messages"]
                assert [(r["role"], r["content"]) for r in rows] == [
                    (r["role"], r["content"]) for r in warm_history(index)
                ], f"Changed inactive history in tab {index}"

    assert server.posts == len(server.stamps) == streams
    assert all(len(values) == chunks for values in server.stamps.values())
    source = [t for i in range(streams) for t in server.stamps[i]]
    report = dict(config, source_us=source, **samples)
    metrics = [("view", streams * chunks)]
    if args.cycle:
        times = sorted(samples["switch_frame_us"])
        assert len(times) == tabs and times[0] > 0
        report["switch_p95_ms"] = times[round((tabs - 1)*.95)] / 1000
    else:
        metrics.append(("frame", chunks))
    for key, size in metrics:
        seen = samples[key + "_us"]
        assert len(seen) == size
        for offset in range(0, size, chunks):
            times = seen[offset:offset + chunks]
            assert times == sorted(times)
        latency = sorted(t - s for t, s in zip(seen, source[:size]))
        assert latency[0] >= 0
        report[key + "_p95_ms"] = latency[round((size - 1) * .95)] / 1000
    name = f"{tabs}-tabs-{chunks}-chunks" + (f"-{streams}-streams" if streams > 1 else "")
    if args.cycle:
        name += "-cycle"
    if args.mixed:
        name += "-mixed"
        parking = report["parking"]
        assert parking["history_bytes"] == (tabs - streams) * HISTORY_BYTES
        assert parking["monitored_before"] == parking["monitored_after"] == tabs
        assert parking["live_before"] == tabs + 1
        assert parking["live_after"] == parking["live_complete"] == streams + 1
        assert parking["parked"] == tabs - streams
        memory = {s["stage"]: s for s in samples["memory"]}
        for field in ("footprint", "rss"):
            before, after = (memory[s][field] for s in ("before_park", "parked"))
            assert min(before, after) > 0
            parking[field + "_bytes"] = dict(before=before, after=after, change=after-before,
                                             complete=memory["complete"][field])
        parking["unchanged_histories"] = tabs - streams
        parking["exact_replies"] = streams
        if args.soak:
            name += "-soak"
            assert parking["idle_advance_s"] == 0 and parking["idle_ms"] >= 30_000
            assert all(0 < n < chunks for n in parking["markers_at_park"])
            assert parking["live_after_close"] == 2 and parking["live_after_click"] == 3
            assert parking["monitored_after_click"] == tabs - streams
            assert parking["restored_histories"] == 2 and parking["draft_restored"]
            parking["model_posts"] = server.posts
    (args.out / (name + ".json")).write_text(json.dumps(report) + "\n")
    key = "switch_p95_ms" if args.cycle else "frame_p95_ms"
    case = dict(case=name, chunks=chunks, streams=streams, exact=True, view_p95_ms=report["view_p95_ms"],
                **{key: report[key]})
    if args.iroh:
        case["iroh_connections"] = samples["iroh_connections"]
        case["iroh_streams"] = samples["iroh_streams"]
    if args.mixed:
        case["parking"] = report["parking"]
    return case


def digest(path):
    with path.open("rb") as stream:
        h = sha256()
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(block)
        return h.hexdigest()


def main():
    if not __debug__ or sys.platform != "darwin":
        raise SystemExit("Use macOS with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jcode", type=Path)
    parser.add_argument("--test-binary", type=Path)
    parser.add_argument("--iroh", action="store_true", help="Use direct loopback Iroh (requires --test-binary)")
    parser.add_argument("--parallel", action="store_true", help="Also stream 52 replies of 120 markers together")
    parser.add_argument("--mixed", action="store_true", help="Park 50 warm tabs while 3 replies stream over Iroh")
    parser.add_argument("--soak", action="store_true", help="Use the real idle timeout, then close and reopen tabs")
    parser.add_argument("--cycle", action="store_true", help="Switch through all 52 live replies using Ctrl+Tab")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--max-frame-p95-ms", type=float)
    args = parser.parse_args()
    if args.soak and not (args.mixed and args.iroh and args.test_binary):
        parser.error("--soak requires --iroh --mixed --test-binary")
    if args.iroh and not args.test_binary:
        parser.error("--iroh requires --test-binary for a private, sandboxed client")
    if args.mixed and (not args.iroh or args.parallel or args.cycle):
        parser.error("--mixed requires --iroh and runs separately from --parallel and --cycle")
    if args.cycle and (args.parallel or args.max_frame_p95_ms is not None):
        parser.error("--cycle runs separately and measures tab switching")
    os.umask(0o077)
    args.out.mkdir(parents=True)
    if args.test_binary:
        args.test_binary = args.test_binary.resolve(strict=True)
    binaries = [args.jcode.resolve(strict=True), args.jcode.with_name("jcode-harness-api-bridge").resolve(strict=True)]
    result = dict(binaries={p.name: digest(p) for p in binaries + ([args.test_binary] if args.test_binary else [])},
                  clock="Unix microseconds, synthetic SSE to offscreen TestApp", cases=[])
    if args.iroh:
        result["transport"] = "iroh-loopback"
    root = Path(tempfile_dir).resolve() if (tempfile_dir := os.getenv("TMPDIR")) else Path("/private/tmp")
    if not re.fullmatch(r"/private/tmp(?:/[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*)*", str(root)) or len(str(root)) > 56:
        root = Path("/private/tmp")
    cases = [(1, 120, .02), (52, 120, .02), (52, 4096, 0)]
    if args.mixed:
        cases = [(53, 120, .115 if args.soak else .05, 3)]
    elif args.cycle:
        cases = [(52, 120, .06, 52)]
    elif args.parallel:
        cases.append((52, 120, .02, 52))
    for case in cases:
        with TemporaryDirectory(prefix="stream-", dir=root) as tmp:
            result["cases"].append(run_case(args, binaries, Path(tmp), *case))
    (args.out / "summary.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result["cases"], indent=2))
    if args.max_frame_p95_ms is not None:
        assert all(c["frame_p95_ms"] <= args.max_frame_p95_ms for c in result["cases"])


if __name__ == "__main__":
    main()
