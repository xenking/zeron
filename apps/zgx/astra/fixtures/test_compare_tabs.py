"""Regression checks for compare_tabs.py. Only synthetic local files, no live provider."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


def write(path, data):
    path.write_text(json.dumps(data))


def tabs(path, *, submit=10000, memory=200, reopen=False):
    stages = ["baseline", "seeded", "mounted", "cycle-0"]
    if reopen:
        stages.append("closed-0")
    stages.append("idle-0")
    write(path, dict(tabs=2, turns_per_tab=1, cycles=1, total_body_bytes=16,
                     ctrl_tab_command=True, close_between_rounds=reopen, unique_per_cycle=[2],
                     columns=["cycle", "active", "submit_us", "readback_us"],
                     samples=[[0, i, submit, submit + 1000] for i in (1, 0)],
                     snapshots=[dict(stage=s, rss=200*2**20, footprint=memory*2**20) for s in stages],
                     submit_p50_p95_p99_us=[submit]*3, mount_us=1, first_frame_us=2))


def streams(path, delay=20000):
    cases = []
    for n, chunks, count in [(1, 120, 1), (52, 120, 1), (52, 4096, 1), (52, 120, 52)]:
        name = f"{n}-tabs-{chunks}-chunks" + ("-52-streams" if count == 52 else "")
        stride = 20000 if chunks == 120 else 0
        # The next tab starts earlier than the previous tab finishes.
        source = [10000 + i + j * stride for i in range(count) for j in range(chunks)]
        lag = delay if count == 52 else 20000
        stats = dict(chunks=chunks, streams=count, view_p95_ms=lag / 1000, frame_p95_ms=lag / 1000 + 1)
        cases.append(dict(case=name, exact=True, **stats))
        write(path / (name + ".json"), dict(tabs=n, interval_ms=stride/1000, sent_us=1,
              source_us=source, view_us=[t + lag for t in source],
              frame_us=[t + lag + 1000 for t in source[:chunks]], **stats))
    write(path / "summary.json", dict(clock="Unix microseconds, synthetic SSE to offscreen TestApp",
          binaries={"jcode": "0"*64, "jcode-harness-api-bridge": "1"*64}, cases=cases))


class Monitor(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.a, self.b = (Path(temp.name) / d for d in ("baseline", "candidate"))
        self.old = self.a / "tabs/2-1-1.json"
        self.new = self.b / "tabs/2-1-1.json"
        self.old.parent.mkdir(parents=True)
        (self.a / "stream").mkdir()
        tabs(self.old)
        streams(self.a / "stream")
        shutil.copytree(self.a, self.b)
        self.parallel = self.b / "stream/52-tabs-120-chunks-52-streams.json"

    def check(self, status, *args):
        cmd = [sys.executable, "-BI", Path(__file__).with_name("compare_tabs.py"), self.a, self.b, *args]
        result = subprocess.run(cmd, text=True, capture_output=True)
        self.assertEqual(result.returncode, status, result.stdout + result.stderr)
        self.assertNotIn("Traceback", result.stderr)
        return result.stdout + result.stderr

    def test_ok_and_json(self):
        self.assertEqual(len(self.check(0, "--cases", "2:1:1").splitlines()), 1)
        self.assertEqual(json.loads(self.check(0, "--json"))["status"], "ok")
        self.check(2, "--cases", "50:512:3")
        self.check(2, "--percent", "nan")

    def test_thresholds_need_both_conditions(self):
        tabs(self.old, submit=1000, memory=10)
        tabs(self.new, submit=2000, memory=20)
        self.check(0)
        tabs(self.old, submit=20000)
        tabs(self.new, submit=22000, memory=220)
        self.check(0)
        tabs(self.new, submit=24000, memory=240)
        log = self.check(1)
        self.assertIn("submit_p95_ms", log)
        self.assertIn("idle_footprint_mib", log)
        self.assertEqual(len(log.splitlines()), 1)
        self.check(0, "--percent", "21")

    def test_split_and_mixed_reopen(self):
        (self.a / "reopen").mkdir()
        tabs(self.a / "reopen/2-1-1.json", reopen=True)
        self.check(2)
        tabs(self.b / "tabs/close-2-1-1.json", reopen=True)
        self.check(0)
        tabs(self.b / "tabs/duplicate.json", reopen=True)
        self.check(2)

    def test_incomplete_or_mismatched_tabs(self):
        for key, bad in (("total_body_bytes", 17), ("unique_per_cycle", [1]),
                         ("ctrl_tab_command", False), ("samples", []), ("snapshots", []),
                         ("submit_p50_p95_p99_us", [1, 1, 1])):
            with self.subTest(key=key):
                write(self.new, dict(json.loads(self.old.read_text()), **{key: bad}))
                self.check(2)

    def test_parallel_coverage(self):
        streams(self.b / "stream", delay=29500)
        self.check(0)
        streams(self.b / "stream", delay=30000)
        self.assertIn("52-streams", self.check(1))
        original = json.loads(self.parallel.read_text())
        for field in ("frame_us", "view_us", "source_us"):
            with self.subTest(field=field):
                write(self.parallel, dict(original, **{field: original[field][:-1]}))
                self.check(2)
        write(self.parallel, dict(original, view_p95_ms=123))
        self.check(2)
        self.parallel.unlink()
        self.assertEqual(json.loads(self.check(2, "--json"))["status"], "invalid")

    def test_stream_footprint(self):
        path = self.a / "stream" / self.parallel.name
        d = json.loads(path.read_text())
        samples = [dict(stage=s, rss=210*2**20, footprint=200*2**20)
                   for s in ("connected", "receiving", "complete")]
        write(path, dict(d, memory=samples))
        self.check(2)
        write(self.parallel, dict(d, memory=samples))
        self.check(0)
        samples[1]["footprint"] = 245*2**20
        write(self.parallel, dict(d, memory=samples))
        self.assertIn("sampled_max_footprint_mib", self.check(1))
        write(self.parallel, dict(d, memory=samples[:-1]))
        self.check(2)

    def test_invalid_stream_summary(self):
        file = self.b / "stream/summary.json"
        d = json.loads(file.read_text())
        d["cases"][-1]["exact"] = False
        write(file, d)
        self.check(2)
        d["cases"].pop()
        write(file, d)
        self.check(2)


if __name__ == "__main__":
    unittest.main()
