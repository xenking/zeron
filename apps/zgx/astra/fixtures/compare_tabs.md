# Native tab and stream regression check

Collect one new directory per revision from `apps/zgx` on the same Mac with the same build settings, hardware and comparable background load. Use an absolute path to the matching Jcode executable. Keep `jcode-harness-api-bridge` beside it. Record client and server revisions with the result bundle.

```sh
set -eu
RUN=$(mktemp -d)
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
export ZGX_OFFSCREEN=1 ZGX_NO_ACTIVATE=1 ZGX_CLIPBOARD=memory
export ASTRA_TABS_CTRL=1 ASTRA_TABS_CASES='50:0:3,50:48:3,100:48:3,50:512:3'
export CARGO_NET_OFFLINE=true CARGO_PROFILE_TEST_DEBUG=0 JUSTRUST_TEST_PARALLEL=0
mkdir "$RUN/tabs" "$RUN/reopen"
for mode in tabs reopen
do
    export ASTRA_TABS_LAB="$RUN/$mode" ASTRA_TABS_REOPEN=0
    if [ "$mode" = reopen ]; then export ASTRA_TABS_REOPEN=1; fi
    justrust test --local='Offscreen tab matrix' --offline --locked --rerun -j 2 \
        -p astra --bin astra -- --ignored --exact desktop::acceptance::perf_tabs::tab_matrix \
        --nocapture --test-threads=1
done
python3 -BI astra/fixtures/stream_live.py "$JCODE" --parallel --out "$RUN/stream"
printf '%s\n' "$RUN"
```

Use the two printed paths as `BASE` and `CURRENT`. Comparison only reads local JSON. A known matrix supplied via `--cases` catches ordinary tab cases omitted from both runs. The optional reopen series must match if present. Its JSON can also live in `tabs/reopen` or in `tabs` with distinct filenames.

```sh
python3 -BI astra/fixtures/compare_tabs.py "$BASE" "$CURRENT" --cases "$ASTRA_TABS_CASES"
python3 -BI astra/fixtures/test_compare_tabs.py
```

Exit **0** means comparable with no flagged slowdown. **1** prints one line per affected case. **2** means invalid or incomplete input, including missing parallel markers, changed case sets, transcript size, tab sequence or inconsistent quantiles. Add `--json` for all measurements.

Both thresholds must be reached. Defaults are 20% (`--percent`) plus 2 ms for tab p95 (`--tab-ms`), 10 ms for stream p95 (`--stream-ms`) or 16 MiB for memory (`--mib`). Repeat a flagged case under similar load before attributing a regression.

- Native timing starts at command dispatch. Submit ends at Metal submission. Readback includes submission. The test checks the Ctrl+Tab binding, order, drafts and visible messages in the first submitted scene. Reported p95 uses nearest rank.
- Memory compares the largest sampled end-of-cycle and final post-GC process footprint and RSS. Reopen closes background tabs before GC. These samples cannot establish an absolute peak or rule out a leak.
- Streaming checks a real local Jcode daemon and synthetic loopback SSE. View spans all markers. Frame covers the foreground stream only. On macOS the client records footprint and RSS before sending, at 250 ms intervals while receiving and at completion. Missing measurements after a baseline with samples invalidate the comparison. Older baselines still compare timing. The four required cases and rounded p95 index match `stream_live.py --parallel`.
- Neither fixture measures physical keyboard, compositor, display or hosted provider latency. Timing alone does not verify that the intended binaries were used.

### Switching during simultaneous generation

Run this combined check in a separate directory. It needs the same isolated
environment as the stream suite above.

```sh
python3 -BI astra/fixtures/stream_live.py "$JCODE" --cycle --out "$RUN/live-cycle"
```

All 52 real Jcode sessions receive 120 numbered fragments from a loopback model
at 60 ms intervals. The native client cycles through each tab while it is still
receiving text. Every first frame must show fragments belonging to that chat.
The check also verifies all 6,240 markers in the client and stored histories.
`switch_p95_ms` ends at the offscreen UI frame, before GPU submission. Keep this
timing separate from the Metal matrix and the fixed-foreground stream suite.
