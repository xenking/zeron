#!/usr/bin/env python3
"""Compare two offline runs: tabs/*.json and stream_live.py --parallel in stream/.
Exit 0 for comparable runs, 1 for regressions, 2 for incomplete or invalid data.
"""

import argparse
import json
import math
from pathlib import Path
import sys

STREAMS = [(1, 120, 20, 1), (52, 120, 20, 1), (52, 4096, 0, 1), (52, 120, 20, 52)]


def require(ok, message):
    if not ok:
        raise ValueError(message)


def read(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except OSError as error:
        raise ValueError(f"{path.name}: {error.strerror}") from error


def natural(n):
    return type(n) is int and n >= 0


def tab_case(d):
    n, turns, cycles = d["tabs"], d["turns_per_tab"], d["cycles"]
    reopen, size = d["close_between_rounds"], d["total_body_bytes"]
    require(all(map(natural, (n, turns, cycles, size))) and n >= 2 and cycles > 0
            and (size > 0) == (turns > 0), "invalid tab workload")
    require(d["ctrl_tab_command"] is True and type(reopen) is bool, "expected Ctrl+Tab and a reopen flag")
    require(d["columns"] == ["cycle", "active", "submit_us", "readback_us"], "unexpected sample columns")
    rows = d["samples"]
    require(len(rows) == n * cycles and d["unique_per_cycle"] == [n] * cycles, "incomplete cycles")
    for i, row in enumerate(rows):
        require(len(row) == 4 and all(map(natural, row)) and row[:2] == [i // n, (i + 1) % n]
                and 0 < row[2] <= row[3], f"invalid switch {i + 1}")
    # perf_tabs.rs uses nearest rank. Readback includes submit time.
    times = sorted(r[2] for r in rows)
    quantiles = [times[math.ceil(p * len(rows) / 100) - 1] for p in (50, 95, 99)]
    require(quantiles == d["submit_p50_p95_p99_us"], "submit quantiles do not match samples")
    stats = {"submit_p95_ms": quantiles[1] / 1000,
             "readback_p95_ms": sorted(r[3] for r in rows)[math.ceil(95 * len(rows) / 100) - 1] / 1000}
    stages = ["baseline", "seeded", "mounted"]
    for i in range(cycles):
        stages.append(f"cycle-{i}")
        if reopen:
            stages.append(f"closed-{i}")
        stages.append(f"idle-{i}")
    snapshots = d["snapshots"]
    require([s["stage"] for s in snapshots] == stages, "missing or out-of-order memory snapshots")
    for metric in ("footprint", "rss"):
        require(all(natural(s[metric]) and s[metric] > 0 for s in snapshots), f"missing {metric}")
        stats[f"cycle_max_{metric}_mib"] = max(s[metric] for s in snapshots
                                               if s["stage"].startswith("cycle-")) / 2**20
        stats[f"idle_{metric}_mib"] = snapshots[-1][metric] / 2**20
    return f"{'reopen' if reopen else 'tabs'}/{n}-{turns}-{cycles}", size, stats


def stream_case(d, summary, config):
    tabs, chunks, interval, streams = config
    require((d["tabs"], d["chunks"], d["interval_ms"], d["streams"]) == config
            and all(natural(d[k]) for k in ("tabs", "chunks", "streams")), "stream workload mismatch")
    require(summary["exact"] is True and (summary["chunks"], summary["streams"]) == (chunks, streams),
            "response not verified or mismatched summary")
    sent, source = d["sent_us"], d["source_us"]
    require(natural(sent) and sent > 0, "invalid send time")
    out = {}
    # The 52-stream fixture flattens by tab, not by clock. Only tab zero has frames.
    for key, count in (("source", streams * chunks), ("view", streams * chunks), ("frame", chunks)):
        stamps = d[key + "_us"]
        require(len(stamps) == count and all(map(natural, stamps)), f"missing {key} stamps")
        for start in range(0, count, chunks):
            part = stamps[start:start + chunks]
            require(part == sorted(part) and part[0] >= sent, f"invalid {key} stamps in tab {start // chunks}")
        if key == "source":
            continue
        elapsed = sorted(t - s for t, s in zip(stamps, source[:count]))
        require(elapsed[0] >= 0, f"negative {key} latency")
        # Match stream_live.py, which rounds the index instead of using nearest rank.
        name = key + "_p95_ms"
        out[name] = elapsed[round((count - 1) * .95)] / 1000
        require(out[name] == d[name] == summary[name], f"{name} does not match raw stamps")
    require(all(f >= v for f, v in zip(d["frame_us"], d["view_us"][:chunks])), "frame precedes view")
    if "memory" in d:
        samples = d["memory"]
        require(isinstance(samples, list) and len(samples) >= 2
                and [s["stage"] for s in samples] == ["connected"] + ["receiving"] * (len(samples) - 2)
                + ["complete"], "incomplete stream memory samples")
        for metric in ("footprint", "rss"):
            require(all(natural(s[metric]) and s[metric] > 0 for s in samples), f"missing stream {metric}")
            out[f"sampled_max_{metric}_mib"] = max(s[metric] for s in samples) / 2**20
    return out


def load(root):
    cases, sizes = {}, {}
    for folder in ("tabs", "tabs/reopen", "reopen"):
        for path in sorted((root / folder).glob("*.json")):
            try:
                key, size, stats = tab_case(read(path))
                require(key not in cases, f"duplicate {key}")
                require(folder == "tabs" or key.startswith("reopen/"), "expected reopen workload")
                cases[key], sizes[key] = stats, size
            except (KeyError, TypeError, ValueError, IndexError) as error:
                raise ValueError(f"{path.name}: {error}") from error
    require(any(k.startswith("tabs/") for k in sizes), "missing ordinary Ctrl+Tab cases in tabs/")
    base = root / "stream"
    summary = read(base / "summary.json")
    require(summary["clock"] == "Unix microseconds, synthetic SSE to offscreen TestApp", "different clock")
    entries = {c["case"]: c for c in summary["cases"]}
    expected = {f"{t}-tabs-{c}-chunks" + (f"-{s}-streams" if s > 1 else ""): (t, c, i, s)
                for t, c, i, s in STREAMS}
    require(len(entries) == len(summary["cases"]), "duplicate stream summary")
    for label, found in (("summary", set(entries)), ("files", {p.stem for p in base.glob("*.json")} - {"summary"})):
        require(found == expected.keys(), f"stream {label} mismatch: {sorted(found ^ expected.keys())}")
    for name, config in expected.items():
        try:
            cases["stream/" + name] = stream_case(read(base / (name + ".json")), entries[name], config)
        except (KeyError, TypeError, ValueError, IndexError) as error:
            raise ValueError(f"{name}: {error}") from error
    return cases, sizes


def compare(args):
    runs = []
    for label in ("baseline", "candidate"):
        try:
            runs.append(load(getattr(args, label)))
        except (OSError, KeyError, TypeError, ValueError, IndexError) as error:
            raise ValueError(f"{label}: {error}") from error
    (old, sizes), (new, sizes2) = runs
    require(old.keys() == new.keys(), f"unmatched cases: {sorted(old.keys() ^ new.keys())}")
    require(sizes == sizes2, f"body sizes changed: {[k for k in sizes if sizes[k] != sizes2[k]]}")
    if args.cases:
        wanted = {"tabs/" + item.replace(":", "-") for item in args.cases.split(",")}
        require(wanted <= sizes.keys(), f"required cases missing: {sorted(wanted - sizes.keys())}")
    failures = []
    for key, metrics in old.items():
        changes = []
        require(metrics.keys() <= new[key].keys(), f"missing measurements for {key}")
        for name, before in metrics.items():
            after = new[key][name]
            floor = args.mib if name.endswith("_mib") else args.stream_ms if key.startswith("stream/") else args.tab_ms
            if after > before and after - before >= floor and after >= before * (1 + args.percent / 100):
                percentage = f" (+{(after / before - 1):.1%})" if before else ""
                changes.append(f"{name} {before:.2f} -> {after:.2f}{percentage}")
        if changes:
            failures.append(key + "  " + ", ".join(changes))
    return dict(status="regression" if failures else "ok", failures=failures,
                body_bytes=sizes, baseline=old, candidate=new)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--cases", help="require the specified ASTRA_TABS_CASES even if missing in both runs")
    parser.add_argument("--json", action="store_true", help="print all metrics as JSON")
    for key, default in (("percent", 20), ("tab-ms", 2), ("stream-ms", 10), ("mib", 16)):
        parser.add_argument("--" + key, type=float, default=default, help=f"minimum increase (default {default})")
    args = parser.parse_args()
    if any(not math.isfinite(x) or x < 0 for x in (args.percent, args.tab_ms, args.stream_ms, args.mib)):
        parser.error("limits must be finite and non-negative")
    try:
        report = compare(args)
    except ValueError as error:
        if args.json:
            print(json.dumps(dict(status="invalid", error=str(error))))
        else:
            print(f"Invalid benchmark: {error}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(report, indent=2))
    elif report["failures"]:
        print("\n".join(report["failures"]))
    else:
        print(f"OK: {len(report['body_bytes'])} tab cases and {len(STREAMS)} stream cases")
    return int(bool(report["failures"]))


if __name__ == "__main__":
    sys.exit(main())
