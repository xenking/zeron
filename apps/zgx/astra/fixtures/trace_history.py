"""Read a synthetic saved history through a real, isolated Jcode server twice."""

import argparse
from contextlib import ExitStack
from datetime import datetime, timedelta
import json
import os
from pathlib import Path
import socket
import sys
import tempfile

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
from jcode_pair import Pair

SESSION = "session_trace_history_0001"


def stamp(second):
    value = datetime(2026, 12, 29, 7, 34) + timedelta(seconds=second)
    return value.isoformat(timespec="milliseconds") + "Z"


def receipt(start, duration, model, fresh, cached, output, nanos):
    identity = dict(model=model, provider="Sample", request_id=f"sample-{start}")
    attempt = dict(identity=identity, sent_at=stamp(start),
                   active_stream_ms=duration, total_ms=duration)
    return dict(input_tokens=fresh, prompt_tokens=fresh + cached, output_tokens=output,
                cache_read_input_tokens=cached, cache_creation_input_tokens=0,
                attempt_timings=[attempt], request_elapsed_ms=duration,
                metered_cost_nanos=nanos)


def seed(base):
    # Historical records only. The server has no access to a model provider.
    epoch = int(datetime.fromisoformat(stamp(0).replace("Z", "+00:00")).timestamp()) * 1000
    # Receipt order differs from start order. The failed test ran from 7s to 15s,
    # but its row was written at 16s. Subtracting from the receipt is incorrect.
    tools = [
        ("source", "read", 3, 4000, 7, "desktop.rs", "Drafts are keyed by project."),
        ("review", "read", 4, 4000, 8, "session.rs", "Two panes share a project."),
        ("find", "search", 8, 4000, 12, "workspace", "The key is shared."),
        ("test", "test", 7, 8000, 16, "pane restore", "The first draft replaced the second."),
        ("edit", "edit", 15, 4000, 19, "desktop.rs", "Keyed drafts by pane.\n\nFile diff:\n"
         "```diff\n--- a/desktop.rs\n+++ b/desktop.rs\n@@ -1 +1 @@\n-let key = project;\n+let key = pane;\n```"),
        ("verify", "test", 19, 9000, 28, "pane restore", "Both drafts restored."),
    ]
    calls = [dict(type="tool_use", id=i, name=name, input=dict(target=target))
             for i, name, _, _, _, target, _ in tools]
    results = [
        dict(id=f"result-{i}", role="user", timestamp=stamp(arrival), tool_duration_ms=ms,
             tool_started_at_ms=epoch + 1000 * start,
             content=[dict(type="tool_result", tool_use_id=i, content=result, is_error=i == "test")])
        for i, _, start, ms, arrival, _, result in tools
    ]
    messages = [
        dict(id="question", role="user", timestamp=stamp(0),
             content=[dict(type="text", text="Review the desktop integration and check the draft fix.")]),
        dict(id="plan", role="assistant", timestamp=stamp(3), content=calls,
             token_usage=receipt(0, 3000, "Atlas Mini", 8400, 12000, 640, 21600000)),
        *results,
        dict(id="report", role="assistant", timestamp=stamp(30),
             content=[dict(type="text", text="Each pane now restores its own draft.")],
             token_usage=receipt(28, 2000, "Atlas Pro", 22600, 56000, 1260, 164400000)),
    ]

    # The saved decision records withdrawal, not a human reply. The later
    # background notice is a typed event with no durable task/turn identity.
    question = dict(question="Which test should run next?", options=[dict(label="Unit"), dict(label="UI")])
    messages.extend([
        dict(id="second", role="user", timestamp=stamp(150),
             content=[dict(type="text", text="Choose a follow-up test.")]),
        dict(id="ask", role="assistant", timestamp=stamp(152),
             content=[dict(type="tool_use", id="ask-1", name="ask", input=dict(questions=[question]))]),
        dict(id="withdrawn", role="user", timestamp=stamp(163), tool_duration_ms=11000,
             tool_started_at_ms=epoch + 152000,
             ask=dict(questions=[question], response={}, withdrawal_reason="Interrupted"),
             content=[dict(type="tool_result", tool_use_id="ask-1", content="No answer.", is_error=False)]),
        dict(id="stopped", role="user", timestamp=stamp(163), display_role="interruption_notice",
             content=[dict(type="text", text="[User interrupted: 1 remaining tool(s) skipped]")]),
        dict(id="third", role="user", timestamp=stamp(164),
             content=[dict(type="text", text="Start a background check.")]),
        dict(id="job", role="assistant", timestamp=stamp(170),
             content=[dict(type="text", text="The check is running in the background.")]),
        dict(id="notice", role="user", timestamp=stamp(200), display_role="background_task",
             content=[dict(type="text", text="Background delivery received.")]),
    ])
    session = dict(id=SESSION, title="Desktop review", custom_title="Desktop review",
                   created_at=stamp(0), updated_at=stamp(200), working_dir=str(base / "workspace"),
                   status="Closed", short_name="trace-history", saved=True, messages=messages)
    target = base / f"jcode/sessions/{SESSION}.json"
    target.write_text(json.dumps(session))
    return target


def inspect(stack, path):
    client = stack.enter_context(socket.socket(socket.AF_UNIX))
    client.settimeout(8)
    client.connect(str(path))
    replies = stack.enter_context(client.makefile("rb"))

    def request(serial, name, **params):
        frame = dict(v=1, id=serial, req=name, **params)
        client.sendall(json.dumps(frame).encode() + b"\n")
        for _ in range(100):
            reply = json.loads(replies.readline())
            if reply.get("reply_to") == serial:
                return reply
        raise AssertionError(f"No reply to {name}")

    def check_catalog(serial):
        catalog = request(serial, "list_sessions")
        assert catalog["ev"] == "sessions"
        assert [entry["session_id"] for entry in catalog["sessions"]] == [SESSION], \
            "Attaching a saved transcript must not create a new session"

    hello = request(1, "hello", min_version=1, max_version=1, client="trace-test")
    assert "history_trace_v1" in hello["capabilities"]
    check_catalog(2)
    assert request(3, "attach_session", session_id=SESSION)["ev"] == "attached"

    def page(serial, clean):
        raw = request(serial, "get_history_page", session_id=SESSION, before=None,
                      limit=128, clean_chat=clean)
        assert raw["ev"] == "history_page" and raw.get("before") is None
        return [json.loads(row["text"]) for row in reversed(raw["fragments"])]

    records = page(4, False)
    attempts = [a["usage"] for r in records for a in (r.get("trace") or {}).get("attempts", [])]
    assert len(records) == 14
    assert [r["trace"]["turn_ordinal"] for r in records if r["message"]["role"] == "user"] == [1, 2, 3]
    assert [row["message"]["role"] for row in records[8:]] == [
        "user", "tool", "interruption_notice", "user", "assistant", "background_task",
    ]
    assert records[8]["message"]["timestamp_ms"] - records[7]["message"]["timestamp_ms"] == 120000
    assert records[9]["message"]["tool"]["ask"]["withdrawal_reason"] == "Interrupted"
    assert "trace" not in records[-1]
    assert all("tool_started_at_ms" in row["trace"] for row in records[1:7] + [records[9]])
    assert [(a["model"], a["prompt_tokens"], a["metered_cost_nanos"]) for a in attempts] == [
        ("Atlas Mini", 20400, "21600000"), ("Atlas Pro", 78600, "164400000"),
    ]
    clean = page(5, True)
    assert [row["message"]["role"] for row in clean] == [
        "user", "assistant", "user", "tool", "interruption_notice", "user", "assistant",
    ]
    assert clean[3]["message"]["tool"]["ask"]["withdrawal_reason"] == "Interrupted"
    assert all("trace" not in row for row in clean)
    assert request(6, "detach_session", session_id=SESSION)["ev"] == "ok"
    check_catalog(7)
    return records


def verify(base, binaries):
    pair = Pair(base, binaries)
    (base / ".allow-astra-trace-history").write_text("synthetic-only")
    session = seed(base)
    original = session.read_bytes()
    prior = None
    for phase in ("first", "restart"):
        (base / "phase").write_text(phase)
        with ExitStack() as stack:
            pair.start(stack)
            raw = inspect(stack, pair.api)
            assert prior is None or raw == prior
            prior = raw
            print(f"PASS raw and clean history ({phase})", flush=True)
            pair.native_test("isolated_two_model_history", ASTRA_TRACE_HISTORY_HOME=str(base))
        assert (base / f"ok-{phase}").is_file(), "Native history test did not run"
        assert session.read_bytes() == original
        assert list(session.parent.glob("*.json")) == [session], \
            "Reloading the trace left an unexpected session snapshot"
        for path in (base / "profile").rglob("*"):
            if path.is_file():
                data = path.read_bytes()
                assert b"The first draft replaced the second." not in data
                assert b"Review the desktop integration and check the draft fix." not in data
        for path in (pair.native, pair.api):
            path.unlink(missing_ok=True)


if __name__ == "__main__":
    if sys.platform != "darwin" or not __debug__:
        raise SystemExit("Requires macOS and enabled Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    parser.add_argument("bridge", type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="z-trace-", dir="/private/tmp") as scratch:
        verify(Path(scratch) / "lab-history", [args.daemon, args.bridge])
