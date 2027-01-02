"""Mode and swarm sessions for the real SDK, scoped to the test's new directory."""
import argparse
import json
import os
from pathlib import Path
import socketserver
import subprocess
import threading

parser = argparse.ArgumentParser()
parser.add_argument("--root", type=Path, required=True)
parser.add_argument("--scenario", choices=("modes", "flat", "nested"), required=True)
opt = parser.parse_args()
lead, worker = opt.root / "coordinator", opt.root / "worker"
lead.mkdir()
if opt.scenario == 'flat':
    env = dict(HOME=str(opt.root), PATH=os.environ['PATH'], GIT_CONFIG_NOSYSTEM="1",
               GIT_CONFIG_GLOBAL="/dev/null", GIT_TERMINAL_PROMPT="0")

    def git(*args):
        subprocess.run(["git", "-c", "user.name=Fixture", "-c", "user.email=test@example.invalid",
                        *args], env=env, cwd=lead, check=True, stdout=subprocess.DEVNULL)

    git("init", "-q", "-b", "main")
    git("commit", "-qm", "empty", "--allow-empty")
    git("worktree", "add", "-q", "--detach", str(worker))
else:
    worker.mkdir()

pins = ["selfdev", "swarm", "poteto-mode"] if opt.scenario == "modes" else []
skills = [dict(name="poteto-mode", mode=True, icon="crown"),
          dict(name="selfdev"), dict(name="swarm"),
          *(dict(name=name, mode=True) for name in ("plan", "debug", "multitask", "ask")),
          dict(name="quiet", mode=True, icon="moon"),
          dict(name="verify-jcode"), dict(name="write-guide")]
sessions = {"root": dict(session_id="root", status="idle", working_dir=str(lead), title="Coordinator")}
live = []


def member(sid, owner, label, status, grant=None, title=None):
    record = dict(session_id=sid, parent_session_id=owner, agent_label=label,
                  working_dir=str(worker if sid == "fox" else lead), spawn_grant=grant)
    sessions[sid] = dict(record, title=title, status="idle", swarm_status=status)
    if status in ("running", "working"):
        live.append(dict(record, status=status))


if opt.scenario == "flat":
    member("fox", "root", None, "working", title="btw-enter")
    member("finished", "root", "Test runner", "completed", title="Retry the broken test run")
elif opt.scenario == "nested":
    member("fox", "owl", "Validate the API", "running",
           dict(profile="scout", tools=["read"], limits=dict(requests=15, runtime_secs=60)))
    member("owl", "heron", "Coordinate API review", "running",
           dict(modes=["swarm"], profile="task", spawn=dict(depth=1, max_agents=2)))
    member("robin", "root", "Review release notes", "running")
    member("heron", "root", "Coordinate migration", "ready",
           dict(modes=["poteto-mode", "swarm"], profile="task",
                spawn=dict(depth=2, max_agents=4), limits=dict(runtime_secs=120)))
lock = threading.Lock()


class Handler(socketserver.StreamRequestHandler):
    def send(self, event, tag=None, **fields):
        data = dict(v=1, ev=event, **fields)
        if tag is not None:
            data["reply_to"] = tag
        self.wfile.write(json.dumps(data).encode() + b"\n")

    def handle(self):
        attached = None
        for line in self.rfile:
            p = json.loads(line)
            op, sid, tag = p["req"], p.get("session_id"), p["id"]
            cmd, args = p.get("command"), p.get("args", [])
            with lock:
                with (opt.root / "trace.jsonl").open("a") as trace:
                    print(json.dumps(dict(req=op, session=sid, command=cmd, args=args)), file=trace)
            if op == "hello":
                self.send("hello_ok", tag, version=1, server="fixture/1", capabilities=[
                    "sessions", "streaming", "runtime_commands", "openrig_self_host_id=fixture-host",
                    "draft_skills", "skill_message_v1"])
            elif op == "ping":
                self.send("pong", tag)
            elif op == "list_draft_skills" and attached is None:
                self.send("draft_skills", tag, skills=skills)
            elif op == "list_sessions":
                # A short catalog omits the immediate parent. Only the root's
                # live swarm snapshot supplies its label and parent link.
                self.send("sessions", tag, sessions=[s for sid, s in sessions.items() if sid != "owl"], workers={})
            elif op == "attach_session" and sid in sessions:
                attached = sid
                self.send("attached", tag, session=sessions[sid], pending_ask_ids=[])
                if sid == "root" and live:
                    self.send("swarm_status", session_id=sid, updated_at_unix_ms=1, members=live)
            elif op == "detach_session" and sid == attached:
                self.send("ok", tag)
                attached = None
            elif op == "get_history" and sid == attached:
                self.send("history", tag, session_id=sid,
                          messages=[dict(role="assistant", content=f"Attached to {sid}")])
            elif op == "runtime_command" and sid == attached and cmd in ("mode", "skills", "swarm"):
                if cmd == "mode" and len(args) == 2 and args[0] == "toggle":
                    name = args[1]
                    if name in pins:
                        pins.remove(name)
                    else:
                        pins.append(name)
                data = dict(pinned_skills=pins, skills=skills) if cmd != "swarm" else dict(members=live)
                self.send("runtime_command_result", tag, session_id=sid, command=cmd, data=data, message="")
            else:
                self.send("error", tag, code="permission_denied", message=f"Unexpected {op}")


with socketserver.ThreadingUnixStreamServer(str(opt.root / "api.sock"), Handler) as server:
    server.daemon_threads = True
    print("Ready", flush=True)
    server.serve_forever()
