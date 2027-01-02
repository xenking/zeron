"""Opt in with python3 -BI astra/fixtures/local_start.py /path/to/jcode.

No installed runtime, real credentials, provider, or network access is needed.
The ignored TestApp test chooses when to start the sandboxed CLI.
"""
import argparse
import json
from pathlib import Path
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from jcode_pair import Pair


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("jcode", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="zj-start-", dir="/private/tmp") as folder:
        root = Path(folder)
        pair = Pair(root, [args.jcode])
        # Model the normal launcher symlink, but only inside the test client home.
        (root / "client/bin").mkdir(mode=0o700)
        (root / "client/bin/jcode").symlink_to(root / "bin/jcode")
        (root / "sandbox.sb").write_text(pair.policy)
        (root / "fixture.json").write_text(json.dumps(pair.env))
        try:
            pair.native_test(
                "isolated_local_start_and_reuse", ASTRA_TEST_LOCAL_START=str(root),
                ZGX_OFFSCREEN="1", ZGX_NO_ACTIVATE="1", ZGX_CLIPBOARD="memory",
            )
            assert (root / "passed").read_text() == "cold reuse warm"
        finally:
            # The test daemon follows its test process owner. Never send a
            # signal to a PID read from a socket or from a file.
            deadline = time.monotonic() + 20
            while pair.native.exists() and time.monotonic() < deadline:
                time.sleep(0.1)
        if pair.native.exists() or any((root / "runtime").glob("zj-*")):
            raise RuntimeError("Disposable Jcode runtime did not shut down cleanly")
        print("PASS: foreign file preserved, cold start, API reuse, warm daemon and cleanup")


if __name__ == "__main__":
    main()
