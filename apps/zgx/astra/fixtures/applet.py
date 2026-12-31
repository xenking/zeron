"""Exercise an Express review against an isolated Jcode pair and native Zeron window."""

import argparse
from base64 import b64encode
from contextlib import ExitStack
from email import policy
from email.parser import BytesParser
from http.server import ThreadingHTTPServer
from io import BytesIO
import json
import os
from pathlib import Path
import secrets
import sys
import tempfile
from threading import Thread
import time
import wave

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
from desktop_control import Script, text_of
from jcode_pair import Pair
from paired_workspace import connect

SESSION = "session_surface_guide_0001"
REVIEW = "Show the draft checks and let me review the change."
CLOSE = "Dismiss this review."
TYPED = "Keep the original draft"
SPOKEN = "when reconnecting."
NOTE = f"{TYPED} {SPOKEN}"
UNSENT = "My separate unsent draft"
ATTACHED = "See [#file 1] before reconnecting."
SAMPLE = "Keep each draft in its own tab."
REPORT = "Show the release checks."
CARD = r'''root = Card("Draft protection", [
    Text("2 checks passed · 1 file changed", {"style":"caption"}),
    Tabs("section", [
        Tab("checks", "Checks", [
            ListItem("Separate drafts", {"subtitle":"An edit stays in its own tab.", "leading":Icon("check-circle", {"tone":"success"})}),
            ListItem("Reconnect", {"subtitle":"Reopening a tab keeps its text.", "leading":Icon("check-circle", {"tone":"success"})})
        ]),
        Tab("changes", "Changes", [
            Text("desktop.rs"), Code("@@ -12 +12 @@\n- draft.clear();\n+ draft.restore(tab.id);", {"language":"diff"})
        ])
    ]),
    Input("note", "Review note", {"multiline":true}),
    Button("Request changes", "review.request_changes", {"key":"changes"}),
    Button("Accept", "review.approve", {"key":"accept","variant":"primary"})
])'''
FINAL = r'''root = Card("Draft protection", [
    Text("Changes requested", {"style":"caption"}),
    Text("Your note is saved with this review.")
])'''


def html_answer(server, request):
    messages = request.get("messages", [])
    if not request.get("tools") or not any(m["role"] == "user" and REPORT in text_of(m) for m in messages):
        return dict(content="Release checks")
    assert [tool["function"]["name"] for tool in request["tools"]] == ["inline_html"]
    assert UNSENT not in json.dumps(messages)
    replies = [text_of(m) for m in messages if m["role"] == "tool" and m["tool_call_id"] == "call_report"]
    if not replies:
        assert not server.calls, "Repeated HTML request"
        server.calls.append("report")
        args = dict(title="Release checks", html=(
            "<h2>Build summary</h2><table><tr><th>Suite</th><th>Time</th></tr>"
            "<tr><td>Desktop</td><td>3.8 s</td></tr></table>"
            "<script>document.title='ignored script'</script>"))
        tool = dict(name="inline_html", arguments=json.dumps(args))
        return dict(tool_calls=[dict(id="call_report", type="function", function=tool)])
    assert server.calls == ["report"] and len(replies) == 1 and "Interactive preview ready." in replies[0]
    server.calls.append("receipt")
    # Hold the final answer until the live preview has been pinned. This
    # prevents a fast history refresh from standing in for the stream.
    for _ in range(600):
        if (server.base / "pinned").is_file():
            return dict(content="All checks passed.")
        time.sleep(0.02)
    raise AssertionError("No live report before the end of the turn")


def answer(server, request):
    messages = request.get("messages", [])
    user = [text_of(msg) for msg in messages if msg["role"] == "user"]
    assert UNSENT not in json.dumps(messages), "The unrelated draft left the composer"
    if not request.get("tools") or not any(REVIEW in text or CLOSE in text for text in user):
        return dict(content="Draft protection")
    assert [tool["function"]["name"] for tool in request["tools"]] == ["applet"]
    replies = {msg["tool_call_id"]: text_of(msg) for msg in messages if msg["role"] == "tool"}
    path = server.base / "jcode/agent_applets" / f"{SESSION}.json"

    def invoke(action, **params):
        call = f"call_surface_{action}"
        assert call not in server.calls, f"Repeated {action}"
        server.calls.append(call)
        args = dict(intent="Review the draft safeguards", action=action, instance="draft-review", **params)
        tool = dict(name="applet", arguments=json.dumps(args))
        return dict(tool_calls=[dict(id=call, type="function", function=tool)])

    if any(CLOSE in text for text in user):
        if "call_surface_close" not in replies:
            return invoke("close")
        assert "Closed applet" in replies["call_surface_close"] and not path.exists()
        (server.base / "withdrawn").touch()
        return dict(content="Review dismissed.")
    if "call_surface_mount" not in replies:
        return invoke("mount", placement="inline", title="Draft protection",
                      express=CARD, wait=True, timeout_seconds=40)
    state = dict(section="changes", note=ATTACHED if server.files else NOTE)
    if "call_surface_update" not in replies:
        message = replies["call_surface_mount"]
        assert "[applet action]" in message, f"Expected a user reply, got {message[:200]}"
        assert "`review.request_changes`" in message and "from `changes`" in message
        values, _ = json.JSONDecoder().raw_decode(message.split("state: ", 1)[1])
        assert values == state
        if server.files:
            assert not (server.base / "workspace/review.txt").exists()
            root = server.base / "jcode/session-tool-results" / SESSION
            stored, = root.glob("reply-*")
            assert not stored.is_symlink() and stored.read_bytes() == SAMPLE.encode()
            name = stored.name.removeprefix("reply-")
            assert name.endswith(".txt") and len(name) == 36
            expected = f'Field "note" [#file 1] = session-file://{name} ("review.txt", {len(SAMPLE.encode())} bytes)'
            assert [line for line in message.splitlines() if "session-file://" in line] == [expected]
            assert "[#draft-" not in message and str(server.base) not in message
            assert SAMPLE not in message and b64encode(SAMPLE.encode()).decode() not in message
        (server.base / "received").touch()
        return invoke("update", express=FINAL)
    assert "revision 2" in replies["call_surface_update"]
    instance, = json.loads(path.read_text())["instances"]
    assert instance["id"] == "draft-review"
    assert instance["document"]["revision"] == 2 and instance["document"]["state"] == state
    (server.base / "saved").touch()
    return dict(content="I will keep the original draft on reconnect.")


class ReviewScript(Script):
    """The embedded bridge posts a WAV to this loopback-only subscription endpoint."""

    def do_POST(self):
        if self.path != "/v1/audio/transcriptions":
            return super().do_POST()
        try:
            assert self.headers["Authorization"] == "Bearer " + self.server.key
            size = int(self.headers["Content-Length"])
            assert 0 < size < 8192
            header = f"Content-Type: {self.headers['Content-Type']}\r\n\r\n".encode()
            form = BytesParser(policy=policy.default).parsebytes(header + self.rfile.read(size))
            part, = form.iter_parts()
            assert part.get_content_type() == "audio/wav" and part.get_filename() == "recording.wav"
            sequence = len(self.server.clips) + 1
            assert sequence <= len(self.server.transcripts)
            with wave.open(BytesIO(part.get_payload(decode=True))) as audio:
                assert (audio.getnchannels(), audio.getsampwidth(), audio.getframerate()) == (1, 2, 16000)
                assert audio.getnframes() == 1600
                assert audio.readframes(1600) == (sequence * 1000).to_bytes(2, "little") * 1600
            self.server.clips.append(sequence)
            text = self.server.transcripts[sequence - 1]
            self.respond("application/json", json.dumps(dict(text=text)).encode())
        except Exception as error:
            (self.server.base / "failure").write_text(f"Voice fixture: {type(error).__name__}: {error}")
            self.send_error(400)


def verify(stack, base, binaries, *, fields=False, inline_html=False, test_binary=None):
    if fields:
        from feedback_fields import answer as model, TRANSCRIPTS as transcripts, DIALOG as dialog
        assert len(binaries) == 1
    elif inline_html:
        model, transcripts = html_answer, ()
        dialog = dict(review=REPORT, draft=UNSENT)
    else:
        model = answer
        transcripts = ("Old review only.", SPOKEN)
        dialog = dict(review=REVIEW, close=CLOSE, note=NOTE, typed=TYPED, draft=UNSENT)
    http = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Script if inline_html else ReviewScript))
    http.answer = model
    http.transcripts = transcripts
    http.base = base
    http.key = secrets.token_hex(24)
    http.calls = []
    http.clips = []
    Thread(target=http.serve_forever, daemon=True).start()
    stack.callback(http.shutdown)
    pair = Pair(base, binaries, provider=http.server_port, key=http.key)
    pair.env["JCODE_SKIP_UPDATE"] = "1"
    with (base / "jcode/config.toml").open("a") as config:
        config.write("[api]\nallow_remote = false\n")
    stamp = "2026-12-29T07:34:00.000Z"
    session = dict(id=SESSION, title="Draft protection", created_at=stamp, updated_at=stamp,
                   working_dir=str(base / "workspace"), status="Closed", short_name=SESSION,
                   saved=True, tool_allowlist=["inline_html" if inline_html else "ask" if fields else "applet"], messages=[])
    (base / "jcode/sessions" / f"{SESSION}.json").write_text(json.dumps(session))
    (base / ".allow-astra-applet").write_text("synthetic-only")
    embedded = len(binaries) == 1
    if embedded and not inline_html:
        with (base / "jcode/config.toml").open("a") as config:
            config.write('[dictation]\nbackend = "subscription"\ntimeout_secs = 8\n')
        pair.env.update(JCODE_API_BASE=f"http://127.0.0.1:{http.server_port}/v1", JCODE_API_KEY=http.key)
    pair.start(stack, embedded_bridge=embedded)
    # Only the sandboxed processes receive these loopback settings.
    pair.env.pop("JCODE_API_KEY", None)
    pair.env.pop("JCODE_API_BASE", None)
    catalog, caps = connect(stack, pair.api)
    assert any(cap.startswith(f"local_session_daemon_v1={pair.daemon_pid}:") for cap in caps)
    if embedded and not inline_html:
        assert "transcribe_v1" in caps
    http.files = not embedded and not inline_html and "reply_attachments_v1" in caps
    if http.files:
        dialog.update(sample=SAMPLE, note=ATTACHED.replace("[#file 1]", "review.txt"))
    (base / "dialog.json").write_text(json.dumps(dialog))
    test = "isolated_applet_feedback_wav" if embedded else "isolated_applet_review"
    if fields:
        test = "isolated_feedback_fields_wav"
    if inline_html:
        test = "isolated_inline_html_report"
    pair.native_test(test, test_binary=test_binary, ASTRA_APPLET_HOME=str(base),
                     ASTRA_APPLET_PID=str(pair.daemon_pid), ASTRA_API_PID=str(pair.bridge_pid),
                     JUSTRUST_NO_TELEMETRY="1", ZGX_OFFSCREEN="1", ZGX_NO_ACTIVATE="1", ZGX_CLIPBOARD="memory",
                     HOME=pair.env["HOME"], CFFIXED_USER_HOME=pair.env["HOME"], XDG_CONFIG_HOME=pair.env["XDG_CONFIG_HOME"],
                     RUSTUP_HOME=os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup")),
                     CARGO_HOME=os.environ.get("CARGO_HOME", str(Path.home() / ".cargo")))
    assert (base / "ok").exists() and not (base / "failure").exists()
    assert http.clips == (list(range(1, len(transcripts) + 1)) if embedded else [])
    assert not list((base / "controls").iterdir())
    if inline_html:
        assert http.calls == ["report", "receipt"]
        print("PASS single HTML call, pinned live report, stable history replay and clean reopen")
        return
    if fields:
        assert http.calls == ["ask", "answer", "side", "follow"]
        print("PASS feedback WAV for Other answer, side follow-up and inline code review")
        return
    if embedded:
        print("PASS two synthetic WAV uploads via Jcode, closed-field rejection and dictated review")
    assert http.calls == ["call_surface_mount", "call_surface_update", "call_surface_close"]
    assert [s["session_id"] for s in catalog("list_sessions")["sessions"]] == [SESSION]
    if http.files:
        print("PASS pinned Express note, deleted-source preview, exact file bytes and edited reply")
    print("PASS native Express review, expanded diff, feedback persisted by Jcode and withdrawal")


if __name__ == "__main__":
    if sys.platform != "darwin" or not __debug__:
        raise SystemExit("Requires macOS and enabled Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    parser.add_argument("bridge", type=Path, nargs="?", help="Use a standalone bridge instead of Jcode's embedded API")
    parser.add_argument("--test-binary", type=Path, help="Use a prebuilt astra test executable")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--feedback-fields", action="store_true", help="Exercise decisions, side questions and code comments with synthetic audio")
    mode.add_argument("--inline-html", action="store_true", help="Verify the inline_html tool and native replay")
    args = parser.parse_args()
    if args.feedback_fields and args.bridge:
        parser.error("--feedback-fields needs Jcode's built-in API bridge")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="z-card-", dir="/private/tmp") as scratch:
        with ExitStack() as stack:
            verify(stack, Path(scratch) / "lab-applet", [args.daemon, args.bridge] if args.bridge else [args.daemon],
                   fields=args.feedback_fields, inline_html=args.inline_html, test_binary=args.test_binary)
