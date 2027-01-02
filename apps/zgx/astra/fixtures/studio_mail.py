"""Disposable Studio peer. Records operation names, never bodies or headers."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import sys
from urllib.parse import urlsplit, parse_qs

journal = Path(sys.argv[1])
paired = "--paired-files" in sys.argv[2:]
attachments = paired or "--attachments" in sys.argv[2:]
agent = "/api/studio" + ("/machines/office" if paired else "") + "/agents/review%40rig"
conversation = agent + ("/current" if paired else "/conversation")
needs = "/api/places/needs/"
network = "/api/studio/network"
review_id = "qitem-abcdefgh1234"
stamp = "2026-12-29T10:42:00Z"
review = dict(id=review_id, open=True, title="Keep the proposed edit?",
              body="The first message used the default model on a fresh chat. Both startup tests now pass.",
              revision="r1", at=stamp, machineName="This Mac", reference=dict(ref="R-104"),
              ask=dict(intent="decision", questions=[dict(id="edit", question="Keep the proposed edit?",
                      options=[dict(id="discard", label="Discard"), dict(id="keep", label="Keep edit", recommended=True)])]))
review["from"] = dict(kind="agent", address="review@rig", name="Reviewer")
if paired:
    review.update(machine="office", machineName="Office Mac")
release = dict(id="qitem-release321", open=True, title="Check the release package",
               body="Compare release notes with the signed build.", machine="peer1",
               machineName="Build server", revision="r2", at="2026-12-29T10:36:00Z",
               reference=dict(ref="R-107"), ask=dict(intent="todo", questions=[
                   dict(id="package", question="Verify the signature", options=[dict(id="done", label="Done")]),
                   dict(id="notes", question="Read the notes", options=[dict(id="done", label="Done")])]))
release["from"] = dict(kind="agent", name="Operator")
current = [review, release]
sent = dict(id="s1", agentId="a1", agentName="Design lead", state="claimed",
            summary="Check the app mark at 16 pixels.", at=stamp, answered=True)
requests = [dict(id="s1", text=sent["summary"], answer="Violet stays clear at small sizes.", direction="sent", at=stamp)]


class Studio(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def emit(self, body, status=200):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        url = urlsplit(self.path)
        path = url.path
        if path == needs + "items":
            layer = parse_qs(url.query).get("layer", ["current"])[0]
            return self.emit(dict(known=True, canWrite=True, canAnswer=True, layersKnown=True,
                                  layer=layer, viewKey="viewer", items=current if layer == "current" else []))
        if path == needs + "sent":
            return self.emit(dict(known=True, viewKey="viewer", items=[dict(
                id=review_id, at=stamp, status="picked-up", title=review["title"],
                preview="Keep both tests.", by=dict(who=dict(name="Reviewer")))]))
        if path == network:
            return self.emit(dict(network=dict(id="net", name="Design"), sentAs="Team lead",
                                  agents=[dict(id="a1", name="Design lead", place="Design network")]))
        if path == network + "/sent":
            return self.emit(dict(sent=[sent]))
        if path == network + "/a1/requests":
            return self.emit(dict(requests=requests))
        if path == network + "/a1/messages":
            return self.emit(dict(available=True, messages=[{
                "from": "Reviewer", "to": "Design lead", "text": "Check the smaller size.", "at": stamp}]))
        if path == conversation:
            target = dict(machine="office", seat="review@rig", endpoint="compute-2", attachmentBinding="b" * 64) if paired else {}
            return self.emit(dict(**target, canSend=True, canAttach=attachments, binding="a" * 64 if attachments else None, messages=[
                {"from": "me", "about": {"item": review_id}, "text": "Does this change existing chats?", "at": stamp},
                {"from": "agent", "text": "No. Only the first message in a new chat.", "at": stamp}]))
        self.emit({}, 404)

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        op = self.path.rsplit("/", 1)[-1]
        with journal.open("a") as log:
            print(op, file=log)
        if attachments and self.path == agent + "/send-with-files":
            if (data.get("binding") == "a" * 64 and data.get("about", {}).get("item") == review_id
                    and data.get("endpoint") == ("compute-2" if paired else None)
                    and data.get("attachmentBinding") == ("b" * 64 if paired else None)
                    and data.get("text", "").strip() == "Check [#file 1]"
                    and data.get("files") == [dict(name="notes.txt", mime="text/plain", data="YWJj")]):
                return self.emit(dict(delivered=True, files=1))
            return self.emit({}, 409)
        if self.path == network + "/a1/requests" and data == {"text": "Check dark mode."}:
            requests.append(dict(id="s2", text=data["text"], direction="sent", at=stamp))
            return self.emit(dict(ok=True, id="s2"))
        if self.path == needs + "answer" and data.get("id") == release["id"]:
            if (data.get("viewKey") == "viewer" and data.get("revision") == "r2"
                    and data.get("machine") == release["machine"] and data.get("choices") == {"package": "done"}):
                release["ask"]["answers"] = data["choices"]
                release["revision"] = "r3"
                return self.emit(dict(ok=True, outcome="partial"))
            return self.emit({}, 409)
        if data.get("viewKey") != "viewer" or data.get("id") != review_id or data.get("revision") != "r1":
            return self.emit({}, 409)
        if self.path == needs + "reply" and data.get("text") == "Save for recovery.":
            return self.emit(dict(unknown=True))
        if self.path == needs + "reply" and data.get("text") == "Keep both tests.":
            return self.emit(dict(ok=True, outcome="sent"))
        if self.path == needs + "answer" and data.get("choices") == {"edit": "keep"} and review in current:
            current.remove(review)
            return self.emit(dict(ok=True, outcome="recorded"))
        self.emit({}, 409)


with HTTPServer(("127.0.0.1", 0), Studio) as server:
    print("http://127.0.0.1:" + str(server.server_port), flush=True)
    server.serve_forever()
