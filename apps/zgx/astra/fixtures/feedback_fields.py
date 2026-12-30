"""Script the decision and side-question turns in applet.py --feedback-fields."""

import json
import time

from desktop_control import text_of


TRANSCRIPTS = ("the full suite.", "Abandoned phrase.", "we retry?", "the draft first.")
DIALOG = dict(review="Ask which checks I want.", draft="Leave my main draft alone.",
              side="Why did this fail?", answer="Run the full suite.", follow="Should we retry?")


def answer(server, request):
    messages = request.get("messages", [])
    wire = json.dumps(messages)
    assert all(text not in wire for text in (DIALOG["draft"], TRANSCRIPTS[1], TRANSCRIPTS[3]))
    user = [text_of(m) for m in messages if m["role"] == "user"]
    # Follow-up turns carry the original question in their inherited history.
    for name, response in (("follow", "Yes, after checking the draft."),
                           ("side", "An update arrived after this tab closed.")):
        if any(DIALOG[name] in msg for msg in user):
            if name not in server.calls:
                server.calls.append(name)
                (server.base / name).touch()
            return dict(content=response)
    if not request.get("tools") or not any(DIALOG["review"] in msg for msg in user):
        return dict(content="Draft protection")
    assert [t["function"]["name"] for t in request["tools"]] == ["ask"]
    replies = [text_of(m) for m in messages if m.get("tool_call_id") == "call_feedback"]
    if replies:
        assert len(replies) == 1 and DIALOG["answer"] in replies[0]
        server.calls.append("answer")
        (server.base / "answered").touch()
        return dict(content="Review recorded.")
    assert not server.calls
    server.calls.append("ask")
    deadline = time.monotonic() + 12
    while not (server.base / "draft-ready").exists():
        assert time.monotonic() < deadline, "No draft before the question"
        time.sleep(0.01)
    question = dict(question="Which checks should run?", allow_other=True,
                    options=[dict(label="Smoke test"), dict(label="Formatting")])
    args = dict(intent="Confirm the requested checks", questions=[question])
    tool = dict(name="ask", arguments=json.dumps(args))
    return dict(tool_calls=[dict(id="call_feedback", type="function", function=tool)])
