"""Private macOS daemon and bridge for the opt-in ZGX fixtures."""

import os
from pathlib import Path
import shutil
import subprocess
import time


def stop(proc):
    proc.terminate()
    try:
        proc.wait(timeout=4)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()


class Pair:
    def __init__(self, base, binaries, *, provider=None, key="fixture-only"):
        self.base = base
        for item in ("jcode/sessions", "runtime", "workspace", "profile", "client",
                     "home", "tmp", "cfg", "openrig", "controls", "bin"):
            (base / item).mkdir(parents=True, mode=0o700)
        (base / "jcode/config.toml").write_text(
            "[server]\nmobile_push = false\n[gateway]\nenabled = false\n"
            "[features]\nmemory = false\ncheck_updates = false\nauto_poke = false\ntodo_reminders = false\n"
        )
        for binary, name in zip(binaries, ("jcode", "jcode-harness-api-bridge")):
            if not binary.is_file() or not os.access(binary, os.X_OK):
                raise SystemExit(f"Missing executable {binary}")
            # The daemon sandbox cannot read a checkout below /Users.
            target = base / "bin" / name
            shutil.copyfile(binary, target)
            target.chmod(0o700)
        self.native = base / "runtime/native.sock"
        self.api = base / "runtime/verified.sock"
        self.env = dict(
            PATH="/usr/bin:/bin", LANG="C", HOME=str(base / "home"),
            CFFIXED_USER_HOME=str(base / "home"), TMPDIR=str(base / "tmp") + "/",
            XDG_CONFIG_HOME=str(base / "cfg"), OPENRIG_HOME=str(base / "openrig"),
            JCODE_HOME=str(base / "jcode"), JCODE_RUNTIME_DIR=str(base / "runtime"),
            JCODE_SOCKET=str(self.native), JCODE_API_SOCKET=str(self.api), JCODE_TEST_SESSION="1",
            JCODE_DESKTOP_CONTROL_DIR=str(base / "controls"),
            JCODE_NO_AUTO_UPDATE="1", JCODE_NO_TELEMETRY="1", JCODE_MEMORY_ENABLED="false",
            JCODE_DISABLE_CLAUDE_MCP="1", JCODE_GATEWAY_ENABLED="false",
            JCODE_PROVIDER="openai-compatible", JCODE_MODEL="fixture-only",
            JCODE_OPENAI_COMPAT_DEFAULT_MODEL="fixture-only", OPENAI_COMPAT_API_KEY=key,
            JCODE_OPENAI_COMPAT_API_BASE=f"http://127.0.0.1:{provider or 1}/v1",
        )
        self.policy = f"""(version 1)(allow default)
        (deny network-bind (local ip))(deny network-outbound)
        (allow network-outbound (remote unix-socket (regex #"^{base}/")))
        (deny file-read* file-write* (subpath "/Users") (subpath "/Applications"))
        (deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.securityd.xpc"))"""
        if provider is not None:
            assert type(provider) is int and 1024 <= provider <= 65535
            self.policy += f'(allow network-outbound (remote tcp "localhost:{provider}"))'

    def start(self, stack, *, embedded_bridge=False):
        def spawn(address, *command):
            proc = subprocess.Popen(["/usr/bin/sandbox-exec", "-p", self.policy, *command],
                                    env=self.env, cwd=self.base / "workspace", stdin=subprocess.DEVNULL)
            stack.callback(stop, proc)
            for _ in range(400):
                if proc.poll() is not None:
                    break
                if address.is_socket():
                    return proc.pid
                time.sleep(0.05)
            raise RuntimeError(f"{address.name} unavailable")

        self.daemon_pid = spawn(
            self.native, self.base / "bin/jcode", "--no-update", "--no-selfdev",
            "--provider", "openai-compatible", "--model", "fixture-only", "serve", "--socket", self.native,
        )
        if embedded_bridge:
            # The Jcode executable installs its configured transcription adapter.
            self.bridge_pid = spawn(
                self.api, self.base / "bin/jcode", "--no-update", "--no-selfdev",
                "--socket", self.native, "api-bridge", "--api-socket", self.api,
            )
        else:
            self.bridge_pid = spawn(
                self.api, self.base / "bin/jcode-harness-api-bridge", self.api, self.native,
            )

    def native_test(self, test, *, test_binary=None, **config):
        tool_env = {k: os.environ[k] for k in (
            "HOME", "USER", "LOGNAME", "SHELL", "PATH", "TMPDIR", "LANG", "DEVELOPER_DIR",
            "RUSTUP_HOME", "RUSTUP_TOOLCHAIN", "CARGO_HOME", "SDKROOT", "ASTRA_TEST_RENDER",
            "CARGO_TARGET_DIR", "CARGO_INCREMENTAL", "CARGO_PROFILE_TEST_DEBUG", "JUSTRUST_TEST_PARALLEL",
        ) if k in os.environ}
        # A test may redirect HOME for Jcode. Keep the compiler wrapper path
        # stable so the build cache survives the temporary profile.
        tool_env["JUSTRUST_HOME"] = os.environ.get("JUSTRUST_HOME", str(Path.home() / ".justrust"))
        tool_env.update({k: v for k, v in self.env.items() if k.startswith("JCODE_")})
        tool_env.update(CARGO_NET_OFFLINE="true", ASTRA_PROFILE=str(self.base / "profile"),
                        OPENRIG_HOME=str(self.base / "openrig"), JCODE_HOME=str(self.base / "client"),
                        **config)
        if test_binary is not None:
            subprocess.run([test_binary, "--ignored", "--nocapture", "--test-threads=1", test],
                           cwd=Path(__file__).resolve().parents[2], env=tool_env, check=True, timeout=180)
            return
        subprocess.run([
            "justrust", "test", "--local=Native macOS acceptance", "--locked", "--rerun",
            "-j", "3", "-p", "astra", "--bin", "astra", "--", test, "--ignored", "--nocapture",
        ], cwd=Path(__file__).resolve().parents[2], env=tool_env, check=True)
