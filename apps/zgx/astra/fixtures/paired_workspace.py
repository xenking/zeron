"""Run Zeron's opt-in remote workspace window against a private macOS Jcode pair."""

import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()


def connect(stack, address):
    client = stack.enter_context(socket.socket(socket.AF_UNIX))
    client.connect(str(address))
    return handshake(stack, client)


def handshake(stack, client):
    client.settimeout(10)
    replies = stack.enter_context(client.makefile("rb"))
    serial = 0

    def request(name, **params):
        nonlocal serial
        serial += 1
        frame = dict(v=1, id=serial, req=name, **params)
        client.sendall(json.dumps(frame).encode() + b"\n")
        for _ in range(100):
            reply = json.loads(replies.readline())
            if reply.get("reply_to") == serial:
                return reply
        raise AssertionError(f"No reply to {name}")

    hello = request("hello", min_version=1, max_version=1, client="workspace-test")
    assert hello["ev"] == "hello_ok"
    return request, hello["capabilities"]


def verify(stack, base, daemon, bridge, routes=False):
    def executable(path, name):
        if not path.is_file() or not os.access(path, os.X_OK):
            raise SystemExit(f"Expected an executable at {path}")
        if not (path.is_relative_to("/Users") or path.is_relative_to("/Applications")):
            return path
        # The sandbox denies reads under user profiles, including checkouts.
        target = base / name
        shutil.copyfile(path, target)
        target.chmod(0o700)
        return target

    daemon = executable(daemon, "jcode")
    bridge = executable(bridge, "jcode-harness-api-bridge")
    for name in ("home", "tmp", "runtime", "state", "config", "project"):
        (base / name).mkdir()
    project = base / "project"
    legacy = base / "legacy.sock"
    env = dict(
        PATH="/usr/bin:/bin", LANG="C", HOME=str(base / "home"),
        CFFIXED_USER_HOME=str(base / "home"), XDG_CONFIG_HOME=str(base / "config"),
        GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null", GIT_ALLOW_PROTOCOL="file",
        GIT_TERMINAL_PROMPT="0", GIT_NO_LAZY_FETCH="1", TMPDIR=str(base / "tmp") + "/",
        JCODE_HOME=str(base / "state"), JCODE_RUNTIME_DIR=str(base / "runtime"),
        JCODE_TEST_SESSION="1", JCODE_NO_TELEMETRY="1", JCODE_SOCKET=str(legacy),
        JCODE_API_SOCKET=str(base / "api.sock"), JCODE_PROVIDER="openai-compatible",
        JCODE_MODEL="fixture-only", OPENAI_COMPAT_API_KEY="fixture-only",
        JCODE_OPENAI_COMPAT_DEFAULT_MODEL="fixture-only",
        JCODE_OPENAI_COMPAT_API_BASE="http://127.0.0.1:1/v1",
    )
    # The /usr/bin/git shim reads Xcode metadata and loads libraries
    # beside Developer. Allow only the selected toolchain on this Mac.
    developer = Path(subprocess.check_output(
        ["/usr/bin/xcode-select", "-p"], env=env, text=True).strip()).resolve(strict=True)
    xcode = developer.parent
    allow_xcode = ""
    if xcode.parent.parent == Path("/Applications") and xcode.parent.suffix == ".app" and xcode.name == "Contents":
        allow_xcode = f"(allow file-read* (subpath {json.dumps(str(xcode))}))"
    policy = f"""(version 1)(allow default)
    (deny network-bind (local ip))(deny network-outbound)
    (allow network-outbound (remote unix-socket (regex #"^{base}/")))
    (deny file-read* file-write* (subpath "/Users") (subpath "/Applications"))
    {allow_xcode}
    (deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.securityd.xpc"))"""

    def git(*args):
        command = ["/usr/bin/git", "-c", "core.hooksPath=/dev/null",
                   "-c", "user.name=Fixture", "-c", "user.email=test@example.invalid"]
        return subprocess.check_output([*command, *args], cwd=project, env=env, text=True).strip()

    def spawn(address, *args, **config):
        log = base / (address.name + ".log")
        with log.open("wb") as out:
            child = subprocess.Popen(
                ["/usr/bin/sandbox-exec", "-p", policy, *args],
                cwd=base, env={**env, **config}, stdin=subprocess.DEVNULL,
                stdout=out, stderr=subprocess.STDOUT,
            )
        stack.callback(stop, child)
        for _ in range(600):
            if address.is_socket():
                return
            if child.poll() is not None:
                break
            time.sleep(0.025)
        raise RuntimeError(f"{address.name} unavailable. {log.read_text()[-1600:]}")

    def open_bridge(name, **config):
        address = base / f"{name}.sock"
        spawn(address, bridge, address, legacy, JCODE_API_SOCKET=str(address), **config)
        return connect(stack, address)

    def owner_stdio():
        client, server = socket.socketpair()
        stack.enter_context(client)
        with server, (base / "stdio.log").open("ab") as log:
            child = subprocess.Popen(
                ["/usr/bin/sandbox-exec", "-p", policy, daemon, "--no-update", "api", "--stdio"],
                cwd=base, env={**env, "JCODE_HARNESS_OWNER_STDIO": "1"},
                stdin=server, stdout=server, stderr=log,
            )
        stack.callback(stop, child)
        request, caps = handshake(stack, client)
        assert {"session_git_head_v1", "session_git_view_v1", "session_git_index_v1",
                "session_file_replace_v1"}.issubset(caps)
        return request

    def native_test(test, socket, **config):
        # Keep local toolchain caches. All application paths point to the
        # private temporary directory. Neither test submits a prompt.
        tool_env = {k: v for k, v in os.environ.items()
                    if not k.startswith(("JCODE_", "ASTRA_")) or k == "ASTRA_TEST_RENDER"}
        tool_env.update({k: v for k, v in env.items() if k.startswith("JCODE_")})
        tool_env.update(CARGO_NET_OFFLINE="true", ASTRA_PAIRED_WORKSPACE=str(base),
                        JCODE_API_SOCKET=str(base / socket), **config)
        subprocess.run([
            "justrust", "test", "--local=A2UI validation on macOS", "--locked", "--rerun",
            "-j", "3", "-p", "astra", "--bin", "astra", "--", "--ignored", test,
        ], cwd=Path(__file__).resolve().parents[2], env=tool_env, check=True)

    if routes:
        # Unusable fixture values, no token exchange. The sandbox also
        # denies outbound IP and the host's credential stores.
        labels = ("fixture-a", "fixture-b")
        (base / "state" / "openai-auth.json").write_text(json.dumps({
            "active_openai_account": labels[0],
            "openai_accounts": [dict(label=label, account_id=label, access_token="fixture-" + label,
                                      refresh_token="fixture-refresh-" + label,
                                      expires_at=2200000000000) for label in labels],
        }))
        config = base / "state" / "config" / "jcode"
        config.mkdir(parents=True)
        (config / "openai_model_catalog_cache.json").write_text(json.dumps({"scopes": {
            label: dict(models=["gpt-5.4"], observed_at_unix_secs=int(time.time()),
                        reasoning_efforts={"gpt-5.4": ["low", "high"]},
                        service_tiers={"gpt-5.4": ["priority"] if label == "fixture-b" else []})
            for label in labels
        }}))
        env.update(JCODE_PROVIDER="openai", JCODE_MODEL="gpt-5.4")
        spawn(legacy, daemon, "--no-update", "--no-selfdev", "serve", "--socket", legacy)
        request, caps = open_bridge("routes")
        assert "route_pin_v1" in caps and "route_pin_settings_v1" in caps
        assert request("list_sessions")["sessions"] == []
        native_test("paired_account_routes", "routes.sock")
        assert (base / "routes-checked").read_text() == "ok"
        print("PASS isolated account selection on a real Jcode server and bridge")
        return

    source = project / "edit.rs"
    source.write_text("original")
    git("init", "--quiet", "-b", "feature/remote")
    git("add", "edit.rs")
    git("commit", "--quiet", "-m", "Private workspace test")
    head = git("rev-parse", "HEAD")
    spawn(legacy, daemon, "--no-update", "--no-selfdev", "serve", "--socket", legacy)

    owner, caps = open_bridge("disabled")
    assert "session_git_head_v1" not in caps and "session_file_replace_v1" not in caps
    session = owner("create_session", working_dir=str(project))
    assert session["ev"] == "attached"
    sid = session["session"]["session_id"]
    assert owner("rename_session", session_id=sid, title="Review remote changes")["ev"] == "ok"
    digest = hashlib.sha256(b"original").hexdigest()

    def replace(request, content, path="edit.rs", session_id=sid):
        return request("replace_session_file", session_id=session_id, path=path,
                       expected_sha256=digest, content=content)["ev"]

    def git_op(bridge, kind, **args):
        return bridge("session_git", session_id=sid, action=dict(kind=kind, **args))

    assert owner("session_git_head", session_id=sid)["ev"] == "error"
    assert git_op(owner, "status")["ev"] == "error"
    assert replace(owner, "denied") == "error"
    other = base / "second"
    other.mkdir()
    sibling = other / source.name
    sibling.write_text("original")
    git("-C", str(other), "init", "--quiet", "-b", "feature/second")
    git("-C", str(other), "add", source.name)
    git("-C", str(other), "commit", "--quiet", "-m", "Second workspace")
    left, right = owner_stdio(), owner_stdio()
    assert left("attach_session", session_id=sid)["ev"] == "attached"
    created = right("create_session", working_dir=str(other))
    assert created["ev"] == "attached"
    second = created["session"]["session_id"]
    assert sid != second and right("rename_session", session_id=second, title="Second")["ev"] == "ok"
    assert left("session_git_head", session_id=sid)["branch"] == "feature/remote"
    info = right("session_git_head", session_id=second)
    assert info["branch"] == "feature/second"
    assert replace(left, "wrong", session_id=second) == "error"
    assert replace(right, "wrong") == "error"
    assert replace(left, None) == "ok"
    assert replace(right, "second only", session_id=second) == "ok"
    action = dict(kind="stage", path="edit.rs", status=" M", expected_head=info["head"])
    assert left("session_git", session_id=second, action=action)["ev"] == "error"
    assert right("session_git", session_id=second, action=action)["ev"] == "session_git"
    assert git("-C", str(other), "diff", "--cached", "--name-only") == "edit.rs"
    assert source.read_text() == "original" and git("status", "--porcelain") == ""
    assert sibling.read_text() == "second only"
    assert left("attach_session", session_id=second)["ev"] == "attached"
    assert left("session_git_head", session_id=second)["branch"] == "feature/second"
    assert replace(left, "after switch") == "error"
    print("PASS two owner stdio chats, separate worktrees, stage, save and reattach", flush=True)

    granted = dict(JCODE_HARNESS_GIT_SESSION=sid, JCODE_HARNESS_GIT_ROOT=str(project))
    meta, caps = open_bridge("metadata", **granted)
    assert "session_git_view_v1" not in caps and "session_git_index_v1" not in caps
    assert meta("attach_session", session_id=sid)["ev"] == "attached"
    assert meta("session_git_head", session_id=sid)["head"] == head
    assert git_op(meta, "status")["ev"] == "error"
    reader, caps = open_bridge("viewer", **granted, JCODE_HARNESS_GIT_MODE="view")
    assert "session_git_view_v1" in caps and "session_git_index_v1" not in caps
    assert reader("attach_session", session_id=sid)["ev"] == "attached"
    status = git_op(reader, "status")
    assert status["ev"] == "session_git", status.get("message", "Git status unavailable")
    assert status["result"]["changes"] == []
    client, caps = open_bridge(
        "approved", **granted, JCODE_HARNESS_GIT_MODE="index",
        JCODE_HARNESS_EDIT_SESSION=sid, JCODE_HARNESS_EDIT_ROOT=str(project),
    )
    assert "session_git_head_v1" in caps and "session_file_replace_v1" in caps
    assert "session_git_view_v1" in caps and "session_git_index_v1" in caps
    assert client("session_git_head", session_id=sid)["ev"] == "error"
    assert git_op(client, "status")["ev"] == "error"
    assert replace(client, "too early") == "error"
    assert client("attach_session", session_id=sid)["ev"] == "attached"
    info = client("session_git_head", session_id=sid)
    assert info["branch"] == "feature/remote" and info["head"] == head
    assert replace(client, None) == "ok"
    assert replace(client, "wrong session", session_id="wrong") == "error"
    assert replace(client, "wrong path", path="../edit.rs") == "error"
    assert source.read_text() == "original"
    assert replace(client, "new ✓") == "ok"
    assert replace(client, "stale") == "error"
    assert source.read_text() == "new ✓"
    assert git_op(reader, "status")["result"]["changes"] == [{"path": "edit.rs", "status": " M"}]
    assert git_op(reader, "stage", path="edit.rs", status=" M", expected_head=head)["ev"] == "error"
    assert git("diff", "--cached", "--name-only") == ""
    print("PASS default, metadata, view and index permissions, verified HEAD and guarded replacement", flush=True)

    native_test("paired_workspace", "approved.sock", ASTRA_PAIRED_ID=sid)
    assert "Saved ✓" in source.read_text()
    assert git("diff", "--cached", "--name-only") == "" and git("rev-parse", "HEAD") == head
    assert git("diff", "--name-only") == "edit.rs"
    print("PASS native attached editor, consent, save, Git status, both diffs, stage and unstage")


if __name__ == "__main__":
    if sys.platform != "darwin" or not __debug__:
        raise SystemExit("Requires macOS and enabled Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    parser.add_argument("bridge", type=Path)
    parser.add_argument("--routes", action="store_true", help="Check two isolated account routes without a prompt")
    options = parser.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="z-edit-", dir="/private/tmp") as folder:
        with contextlib.ExitStack() as cleanup:
            verify(cleanup, Path(folder), options.daemon.resolve(strict=True),
                   options.bridge.resolve(strict=True), routes=options.routes)
