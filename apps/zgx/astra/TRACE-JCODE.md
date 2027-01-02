# Trace on Jcode sessions

Zeron reads the current authenticated Harness stream and the ordinary history page for the selected session. The chat and Trace use the same result assembler. Opening a trace, toggling branches, searching, or replaying has no transport handle and makes no request. Loading an earlier page is an explicit chat action. A trace cannot answer a question, run a command, or retry work.

The Rust entry points are [the Harness adapter](src/harness/trace.rs), [the journal](src/trace.rs), [pane-local replay](src/trace/state.rs) and [desktop routing](src/desktop/tracing.rs).

```mermaid
flowchart LR
  S[Attached Jcode session] --> L[Authorized live stream]
  S --> P[Raw or clean history page]
  L --> T[Shared transcript assembler]
  P --> T
  T --> A[Turn and Session adapter]
  A --> J[Session journal in memory]
  J --> V[Visible rows and selected detail]
  B[Local view bookmark] --> V
  V --> Z[Zeron chat pane]
  O[Authorized OpenRig graph] --> F[Workflow journal in memory]
  F --> V
  O -. verified session link .-> S
```

The two journals use the same projection code. A workflow link permits navigation after a fresh access check. It does not attribute a whole session's duration or cost to that workflow.

## Compatibility

The public Rust module is `jcode_sdk::api::history_trace`, defined in `crates/jcode-harness-api/src/events/history_trace.rs`. The Rust and TypeScript SDK extensions first appeared in xenking/jcode `c5a86de11`. Use `c3fa96bf7` or a descendant for typed OpenRig turns, whole-turn prompt sums, and legacy receipt decoding. Tools newly measured by xenking/jcode `1b209cfca` or a descendant also retain their execution start. For isolated servers with `JCODE_TEST_SESSION=1`, use xenking/jcode `c25a305a1` or a descendant so attaching a saved target never writes a temporary debug session. The pinned Rust SDK is in `astra/Cargo.toml`. Runtime availability depends on advertised capabilities and on which data the server recorded when work ran.

| Runtime signal | Available data |
| --- | --- |
| `bounded_history_v1`, `history_row_ids`, `history_trace_v1` | `get_history_page_with_trace` uses the same raw `get_history_page` request. Its metadata array aligns with messages before deduplication. The server includes the originating row ID, ordinal, and up to 512 stored attempts per visible row. |
| Older bounded history | Read the ordinary page. Use supplied row and call IDs, stored message times, tool durations and response stats. Per-request models and boundaries can be absent. |
| Unbounded legacy history | Use the existing attached snapshot or resume operation. An ID generated locally cannot be a durable message identity. |
| Server clean history | Only the clean chat request runs. Switching clean mode replaces the journal and invalidates the previous replay. The raw extension is absent on clean and compacted-error views. |
| Unsupported extension version, incomplete owner page or missing timestamps | Keep the visible transcript, show partial coverage, and leave unknown values unset. A user can load the earlier page to recover a confirmed owner. |

The server already owns the transcript and records the attempts. Current Jcode also saves the final request's provider, model and request ID on the matching attempt when known. Old sessions do not acquire new identity data on read. An assistant record links to its first visible text row or a unique matching tool-result row. Neither hidden reasoning nor raw provider traffic is included in the extension.

## Mapping

| Source | Reducer behavior |
| --- | --- |
| Accepted prompt and peer user delivery | Start an observed turn after acknowledgment. Its initial reference is local. Reconcile only against one unambiguous new human row after the previous confirmed history boundary. |
| Stable user row, explicit `MessageAuthor::Automation { source: "openrig" }` | Use the native row ID and session scope. An automation label starts a work turn with a generic title. It cannot establish an authorization or session jump. An unrelated agent or service delivery ends the prior attribution. |
| `ToolStart`, `ToolInputDelta`, `ToolExec` | Key one preparation/execution record by turn and native call ID. Record monotonic observation times. |
| `ToolOutputDelta`, `ToolDone` | The existing transcript combines prefix and terminal suffix once. Inspect the resulting row after normal reduction and preserve errors. A duplicate terminal event cannot reopen or double-count the call. |
| `ToolReceipts`, `ToolTokenUsage` | Attach late metadata to the matching operation. Nested codemode receipts retain the wrapper and ordinal. Their own start and duration support separate bars. Tool estimates stay outside token totals. |
| Memory activity, pastes and dictation | Trace keeps memory contents out of previews and search. Pasted attachments use a generic turn label. A dictated prompt uses the SDK display text without the model wrapper or trailing instructions. |
| Ask, approval, settlement, routing gate | Keep a wait separate from a tool. Preserve explicit withdrawal or interruption. Do not expose human answers. A closed routing gate alone does not establish approval. |
| `RequestUsage` | One record per request ID. Remember up to 50,000 observed ID digests for this attachment so a replay after a history refresh cannot add the charge again. Take the provider and model from that request. Normalize input with Jcode's checked cache convention. An end observation alone is a marker. |
| `trace.attempts[]` | Stored `sent_at` plus checked `total_ms` gives a server interval. The receipt belongs only to its own final attempt. A cancellation requires a recorded cancellation completion. Other historical outcomes remain unknown. |
| Tool row with `trace.tool_started_at_ms` and `tool.duration_ms` | Use the measured UTC start plus checked monotonic duration. Parallel reads time their own work before the caller joins. A missing start leaves a receipt marker and the recorded duration. A later message timestamp never moves a tool to a different interval. |
| Final assistant `response_stats` | Use the authorized turn counters and metered estimate, including tool-only rounds. The persisted row timestamp is a message boundary. A stored tool duration alone cannot locate its exact execution window. |
| `TurnDone`, `TurnStopped`, recovery | Close only the confirmed turn. A lost connection leaves unresolved operations unknown. If the refreshed transcript replaces a local prompt after recovery, retire its unlinked copy and charges without guessing the new turn ID. Background jobs survive. |
| Stored `interruption_notice` | Close a loaded response as interrupted only between its own confirmed record and the next confirmed user or OpenRig turn. A notice before a resumed answer remains a point. |
| Stored `background_task` | Show a delivery marker in Session. Without a task ID, owner or start there is no inferred success, turn link or elapsed activity. The marker disappears if that row leaves the loaded range. |
| Background progress and task snapshots | Use the native task ID and explicit task status. A valid RFC 3339 start and confirmed duration share the server clock. Keep unlinked jobs on a separate lane. |
| `SwarmStatus` | Only an explicit parent session identifies a child session. A new label cannot prove a new turn, tool, workflow or attempt. |

The journal is scoped to the verified connection, native session, generation and visibility mode. Native IDs are kept separate from display labels. A jump resolves a fresh target in the live pane. Replay holds a local snapshot and disables external targets. A bookmark retains only a scope digest, opaque selection/branch keys, position, filter type and zoom. It excludes text, search content, receipts and the replay snapshot.

## Time and usage

Wall time uses comparable endpoints. Active, waiting and tool time each use the union of their own intervals. Categories can overlap. Queuing a workflow step does not count as active work. A claim starts that step's active interval. Different clock domains stay distinct, with no global active total and stepwise replay. An observed interval includes transport delays.

Whole-turn metrics take precedence per field. Request records feed the provider and model breakdown independently. A single named request never inherits a whole turn's counters or price. Parent receipts, tool estimates and cumulative stream snapshots cannot inflate usage.

| Projection | Meaning |
| --- | --- |
| `raw_input` | Provider input in the original convention. Different transports can include or exclude cache reads. |
| `prompt_tokens`, `cached_input`, `input`, `output` | Full normalized prompt, reads from cache, remaining prompt after reads, and generated tokens. Unavailable values are null. |
| `tokens` | Full normalized prompt plus output. Cached input is already included. In old daemon records `turn_prompt_tokens` is the full sum. Stored `prompt_tokens` alone can describe only the last request. |
| `tokens_excluding_cache`, `tokens_partial` | Show the noncached total only if token and cache counters cover the same complete set of receipts. Unknown cache remains unknown even when the total is known. |
| `cost_nanos`, `cost`, `currency`, `cost_kind` | Exact decimal nanos, display amount, currency, and source classification. Jcode metered receipts are API-equivalent USD estimates. No client rate table runs. |
| `amounts[]`, `by_model[]` | Keep currencies separate. A mixed-currency grand amount is null. Group known provider/model pairs independently, with at most 128 returned groups and explicit omitted counts. |
| `usage_partial`, `cache_partial`, `by_model_partial`, `coverage` | Metric completeness, the cache split, attribution completeness, and history availability are independent. Missing prices do not imply a free call. |

A journal admits up to 50,000 operations, 200,000 links and 32 MiB of accounted span/link data. The UI receives 40 rows by default, at most 128 rows, up to 64 selected links, and one bounded preview. Sensitive fields are withheld before search and projection. Counters and gaps expose omitted data. Opening a large trace cannot cause hidden paging or subscribe to additional sessions.

## Reproducible reducer checks

From `apps/zgx`, run

```sh
CARGO_NET_OFFLINE=true justrust check --local='Trace validation on macOS' --locked -p astra --tests -j 3
CARGO_NET_OFFLINE=true justrust test --local='Trace validation on macOS' --locked --rerun -j 3 -p astra --bin astra -- trace:: --nocapture
CARGO_NET_OFFLINE=true justrust test --local='Trace validation on macOS' --locked --rerun -j 3 -p astra --bin astra -- harness::
CARGO_NET_OFFLINE=true justrust test --local='Trace validation on macOS' --locked --rerun -j 3 -p astra --bin astra -- trace::tests::projection_load_500_and_10000 --nocapture --test-threads=1
```

The load test uses a 500-step turn and a 10,000-record session with 100 turn groups. Warm open and window changes are averages over 20 projections. Closed update measures one copy-on-write journal change after publishing a snapshot. Open update also rebuilds the visible projection as a JSON value. The separate window size measurement serializes that value outside the timer. Byte counts are the reducer's accounted payload and the serialized initial window. They exclude allocator overhead, the chat transcript, UI and GPU. These are debug Rust measurements on an Apple M4 Pro, 48 GiB, macOS 27.0.1 arm64, rustc 1.101.0. They do not measure display latency.

| Synthetic data | Ingest ms | Cold ms | Warm ms | Search ms | Scroll ms | Closed update ms | Open update ms | Payload bytes | Window bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Turn, 500 steps | 7.595 | 1.591 | 0.528 | 1.048 | 0.532 | 0.059 | 1.375 | 382829 | 14793 |
| Session, 10000 records | 171.816 | 16.380 | 0.524 | 19.575 | 0.528 | 0.562 | 16.498 | 7691684 | 15090 |

T1 verifies nine expanded steps, overlapping calls, one failed test, a confirmed retry, 25 seconds of tool coverage over 30 seconds, and a replay cut at 10 seconds. Synthetic Atlas Mini and Atlas Pro receipts total 31,000 uncached input, 68,000 cached input, 1,900 output and USD 0.186 estimated. S1 covers the two-minute gap, question, interruption, surviving background task, stable selection and earlier history. R1 includes malformed or repeated cursors, duplicate and late events, private field suppression, host and generation isolation, missing metrics, cycles and incompatible clocks. A synthetic Unix SDK transport logs only the initial handshake and two explicit page requests through 50 reducer cycles that create a trace view, replay, return to live state and drop the view. The native workflow test separately observes the lifetime of its live feed. No subscription or execution request appears. The OpenRig end-to-end test has its own disposable hosts.

## Native window checks with synthetic data

From `apps/zgx` on macOS, run

```sh
CARGO_NET_OFFLINE=true justrust test --local='Trace validation on macOS' --locked --rerun -j 3 -p astra --bin astra -- desktop::acceptance::timeline:: desktop::acceptance::projects::pane_trace:: --test-threads=1
```

The [ZGX window tests](src/desktop/acceptance/timeline.rs) exercise T1 through the inline and expanded views, model receipts, search and replay. S1 recreates the journal and checks the selected call and zoom. A separate large session has 10,000 records in 20 turns. R1 pages through its 500-call first turn and keeps the selected call visible on resize. The two ignored tests require dedicated Jcode or OpenRig servers.

The [split-pane R1 test](src/desktop/acceptance/projects/pane_trace.rs) runs the native shell against one disposable Unix socket. Pane A receives a question while B holds an unsent draft and attachment. Turn diff stays open when the window narrows from 1,320 to 760 points. Back to result and Turn trace return to the same call. After Back, widening and restarting the window, the test verifies pane order, width, focus, the pending question, draft text, folder and attachment bytes. Navigation cannot fetch more history, send the draft or answer the question. These offscreen tests are separate from packaged app checks.

## Native restart acceptance

From `apps/zgx` on macOS, use the matching local Jcode daemon and standalone bridge built from the same pinned checkout. Set `ASTRA_TEST_RENDER` to an existing private directory for optional offscreen Metal PNGs.

```sh
python3 -I astra/fixtures/trace_history.py "$JCODE_BIN" "$JCODE_BRIDGE_BIN"
```

The fixture creates a disposable home and a synthetic saved session. It verifies the real raw and clean history responses, starts the normal ZGX application shell in a test window, selects Session → Turn → error → model, and saves a view bookmark. Both server processes and the window then restart. The same raw page and selection must return without a new prompt. The test checks that the original session file remains byte-for-byte identical. The catalog and snapshot directory must each contain only the original session before and after restart. No generation, billing, shell execution or live user history is involved.

The stored example repeats T1's six tools and two provider receipts. Its error is delivered one second after execution ends, and results do not arrive in start order. The native totals must show 30 seconds elapsed, 25 seconds in the union of tools, one failure, and exactly two model calls. The replay cut at 10 seconds contains only the first receipt and hides the later failure. The saved session has no explicit delegation or retry link, so the native test expects no invented relationships. The separate T1 reducer fixture exercises confirmed relationships.

The second turn starts after a 120-second gap. Its measured `ask` call lasts 11 seconds and ends in withdrawal. The saved tool interval cannot establish the exact time the question was visible. A typed interruption notice separates that turn from the third. A typed background delivery at 200 seconds has no linked task identity. On both starts the native Session projection counts three turns, 41 seconds of covered activity, and the same gap. Replay can skip directly from that gap to 150 seconds. The read-only attachment cannot open the recorded edit in a workspace. The live and reducer tests cover distinct wait intervals and explicitly linked background jobs.
