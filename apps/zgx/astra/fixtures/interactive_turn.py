"""Opt-in live interaction with a test Claude subscription on macOS.

This sends synthetic prompts to the provider and consumes quota. The app,
bridge and build never receive an auth path. Only the temporary daemon can
read the test login through its isolated Jcode home.
"""
import argparse
from contextlib import ExitStack
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from jcode_pair import Pair, stop
from paired_workspace import connect

SESSION = "session_surface_guide_0001"
TOOLS = {"choices": "ask", "form": "ask", "report": "applet", "tabs": "applet",
         "reply": "user_response", "session": "ask,user_response"}


def dialog(case):
    if case == "session":
        return dict(dialog("choices"), switch=dict(dialog("reply"), id="claude-sonnet-5-6", label="Sonnet 5.6"))
    if case == "reply":
        a, b = secrets.randbelow(49) + 32, secrets.randbelow(82) + 12
        return dict(scenario=case, expected=str(a + b), prompt=(
            f'Use the user_response tool once to show a Markdown answer titled "Test count". '
            f'Add {a} and {b}. Your content should say the total number of tests in bold.'))
    if case == "choices":
        return dict(scenario=case, expected="Mac + Linux / Stable", prompt=(
            "Please ask me two questions together with the ask tool. First, let me select several builds "
            "from Mac, Windows, Linux, in that order. Second, let me choose one channel, Beta or Stable. "
            "Give options short descriptions. After I choose, reply in the format Build + Build / Channel "
            "with only my selections in option order."))
    note = secrets.token_hex(3)
    if case == "form":
        return dict(scenario=case, expected="Delta-" + note, prompt=(
            'Create a release form via ask with body.express and no questions. Use a Card titled '
            '"Release details". Put a required Input bound to "name" with default "Preview" next to '
            'an Input bound to "count" (number, min 1, max 8, default 2), in one horizontal Stack. '
            'Add a required multiline Input bound to "note". Every Input must have a field label. '
            'When the form arrives, respond with the note exactly as entered.'))
    if case == "report":
        return dict(scenario=case, expected="Compare build " + note, prompt=(
            'Use applet once to present an inline ReviewChange for my approval of a mock change called '
            '"Build preview". Its purpose is to show elapsed time on each test. Set wait=true. Use the '
            'Express constructor ReviewChange(title, summary, change_id). After the action, reply with '
            'the exact text from state.note. Do not send a second applet.'))
    assert case == "tabs"
    return dict(scenario=case, expected="Add test " + note, prompt=(
        'Show an inline applet for a mock code review. Check the constructor catalog before writing Express. '
        'Make one Card with Tabs bound to section. Two Tab pages: Checks shows two passing checks and '
        'Changes shows the file draft.rs. Under Tabs put a multiline Input bound to note with placeholder '
        '"Optional note", then buttons "Request changes" (review.request_changes) and "Approve" '
        '(review.approve). Use instance draft-report and wait=true. After the action update the same '
        'applet once with a short read-only confirmation, then reply in chat with the exact text from state.note.'))


def check_receipts(base, totals, model, case):
    database = base / "jcode/request-usage-v1.sqlite3"
    with ExitStack() as stack:
        db = sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)
        stack.callback(db.close)
        rows = db.execute(
            "SELECT model, sum(cached_input), sum(uncached_input), sum(output), "
            "sum(cost_micros), count(*), count(cost_micros) "
            "FROM requests JOIN request_stats USING(request_id) WHERE session_id=? GROUP BY model",
            (SESSION,)).fetchall()
    assert {r[0] for r in rows} == ({model, "claude-sonnet-5-6"} if case == "session" else {model})
    assert len(rows) == len(totals["by_model"])
    for key, cached, fresh, output, micros, calls, priced in rows:
        group = next(m for m in totals["by_model"] if m["model"] == key)
        assert (group["cached_input"], group["input"], group["output"]) == (cached, fresh, output)
        assert group["tokens"] == cached + fresh + output
        if calls == priced:
            assert group["cost_kind"] == "api_equivalent" and int(group["cost_nanos"]) == micros * 1000
        else:
            assert group["usage_partial"]
    assert totals["tokens"] == sum(sum(row[1:4]) for row in rows)
    if all(row[5] == row[6] for row in rows):
        assert int(totals["cost_nanos"]) == sum(row[4] for row in rows) * 1000
        assert not totals["usage_partial"]
    return sum(row[5] for row in rows)


def exercise(stack, base, args):
    pair = Pair(base, [args.daemon])
    tools = TOOLS[args.case]
    for key in list(pair.env):
        if "OPENAI_COMPAT" in key:
            del pair.env[key]
    pair.env.update(JCODE_PROVIDER="claude", JCODE_MODEL=args.model, JCODE_TOOLS=tools,
                    JCODE_DISABLE_BASE_TOOLS="true", JCODE_NO_UPDATE="1", RUST_LOG="error")
    now = datetime.now(timezone.utc).isoformat()
    session = dict(id=SESSION, title="Release preview", created_at=now, updated_at=now, saved=True,
                   working_dir=str(base / "workspace"), status="Closed", short_name=SESSION,
                   tool_allowlist=tools.split(","), messages=[])
    saved = base / "jcode/sessions" / f"{SESSION}.json"
    saved.write_text(json.dumps(session))
    (base / ".allow-astra-applet").write_text("interaction-only")
    spec = dialog(args.case)
    (base / "dialog.json").write_text(json.dumps(spec))
    with (base / "jcode/config.toml").open("a") as cfg:
        cfg.write("\n[tools]\ncodemode=false\ndisable_base_tools=true\nenabled=" + json.dumps(tools.split(","))
                  + '\nuser_response=true\n[agents]\nmemory_sidecar_enabled=false\n[ambient]\nenabled=false\n'
                    '[provider]\ndefault_provider="claude"\n')
    login = base / "jcode/auth.json"
    login.symlink_to(args.auth_file)
    stack.callback(login.unlink, missing_ok=True)
    binary = str(base / "bin/jcode")

    def start(policy, address, *command):
        proc = subprocess.Popen(
            ["/usr/bin/sandbox-exec", "-p", policy, binary, "--no-update", "--no-selfdev", *command],
            cwd=base / "workspace", env=pair.env, stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        stack.callback(stop, proc)
        for _ in range(500):
            if proc.poll() is not None:
                break
            if address.is_socket():
                return proc.pid
            time.sleep(0.05)
        raise RuntimeError("Could not start the isolated Jcode pair")

    policy = pair.policy + f"""
    (deny process-exec)(allow process-exec (literal {json.dumps(binary)}))
    (allow file-read* (literal {json.dumps(str(args.auth_file))}))
    (allow network-outbound (remote tcp "*:443"))
    (allow network-outbound (remote unix-socket (literal "/private/var/run/mDNSResponder")))"""
    pid = start(policy, pair.native, "-p", "claude", "-m", args.model, "serve", "--socket", str(pair.native))
    bridge = start(pair.policy, pair.api, "--socket", str(pair.native), "api-bridge", "--api-socket", str(pair.api))
    query, caps = connect(stack, pair.api)
    assert any(cap.startswith(f"local_session_daemon_v1={pid}:") for cap in caps)
    assert [s["session_id"] for s in query("list_sessions")["sessions"]] == [SESSION]
    steps = [dict(hold_answer=True), dict(resume_answer=True)] if args.resume_answer else [{}]
    for step in [*steps, dict(restore=True)]:
        (base / "dialog.json").write_text(json.dumps(dict(spec, **step)))
        pair.native_test("isolated_interactive_turn", ASTRA_APPLET_HOME=str(base),
                         ASTRA_APPLET_PID=str(pid), ASTRA_API_PID=str(bridge))
        if step.get("hold_answer"):
            assert list((base / "profile").glob("ask-*.json")), "No private answer draft"
        elif args.resume_answer:
            assert not list((base / "profile").glob("ask-*")), "Submitted answer still on disk"
    result = json.loads((base / "outcome.json").read_text())
    assert result["returned"] and result["draft_preserved"]
    for file in (saved, saved.with_suffix(".journal.jsonl")):
        if file.exists():
            assert "Keep this draft private" not in file.read_text()
    assert [s["session_id"] for s in query("list_sessions")["sessions"]] == [SESSION]
    count = check_receipts(base, result["totals"], args.model, args.case)
    restored = json.loads((base / "restored.json").read_text())
    assert count == check_receipts(base, restored, args.model, args.case)
    if args.summary:
        keys = ("turns", "duration_ms", "models", "tokens", "input", "output",
                "cached_input", "cost_nanos", "cost_kind", "by_model", "usage_partial")
        with args.summary.open("x") as file:
            json.dump(dict(scenario=args.case, provider_calls=count, tools=result["tools"],
                           draft_preserved=True, restored=True, one_session=True, resumed_answer=args.resume_answer,
                           totals={k: restored[k] for k in keys}), file, indent=2)
            file.write("\n")
    print(f"PASS {args.case}, {count} provider receipts, draft intact, history restored")


if __name__ == "__main__":
    if sys.platform != "darwin" or not __debug__:
        raise SystemExit("Requires macOS and enabled Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    parser.add_argument("case", choices=TOOLS)
    parser.add_argument("--model", choices=("claude-haiku-5-5", "claude-sonnet-5-6"), required=True)
    parser.add_argument("--auth-file", type=Path, required=True, help="Private Claude auth.json for this test")
    parser.add_argument("--resume-answer", action="store_true", help="Restart the client after editing an Ask response, before Submit")
    parser.add_argument("--summary", type=Path, help="New file for counters only, without identifiers or conversation text")
    parser.add_argument("--accept-provider-usage", action="store_true", required=True)
    args = parser.parse_args()
    if args.resume_answer and args.case not in ("choices", "form"):
        parser.error("Use --resume-answer with choices or form")
    if args.summary and (args.summary.exists() or not args.summary.parent.is_dir()):
        parser.error("Use a new summary file in an existing directory")
    if args.case == "session" and args.model != "claude-haiku-5-5":
        parser.error("The two-model run starts with Haiku 5.5")
    if args.auth_file.is_symlink() or not args.auth_file.is_file():
        parser.error("Expected a regular test login file")
    args.auth_file = args.auth_file.resolve(strict=True)
    if (not args.auth_file.is_relative_to("/Users") or args.auth_file.stat().st_mode & 0o077
            or args.auth_file.stat().st_uid != os.getuid()):
        parser.error("Expected a private user-owned login file under /Users")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="interactive-", dir="/private/tmp") as tmp, ExitStack() as stack:
        exercise(stack, Path(tmp) / "lab-applet", args)
