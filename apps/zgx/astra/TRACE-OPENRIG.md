# OpenRig workflow traces

Open **Work → Workflows → Trace** to inspect one run. Runs sharing a name
stay separate. Each step has a row for each packet that attempted it. A failed
attempt and a retry can have different executors. Select an attempt to inspect
its sender, destination, role, timing and verified links. **Back** restores the
source row when it still exists. Replay only moves a local cursor.

For an active packet, **Open current owner** follows its present assignment.
For a completed packet, **Open executing session** requires evidence recorded
at execution time. Either link opens an existing managed session. From there,
open Session Trace and select a recorded turn to inspect its tools. **Fleet**
locates the verified seat. Returning to the workflow preserves the selection
and the draft in the originating tab.

## Read path

```text
Approved origin + /healthz.selfHostId
  ├─ Work list → exact instance + creation time
  │    ↕ currentFrontier packet IDs
  └─ Queue list → current destination
        ↓ selected run
     Workflow trace → trail + failures + frontier
        ├─ 404/405 → inspection → 404/405 → verified list row
        └─ optional history → packet times, decisions and executor binding
                                 ↓ fresh Fleet and conversation check
                           existing managed Jcode session
                                 ↓ explicit user selection
                           Session Trace → Turn Trace → tool result
```

The adapter in `vendor/jcode-desktop-openrig/src/work/trace.rs` uses the
ordinary Work client and terminal authorization. It checks the configured
origin, including its port, and the Core's `/healthz` identity around the
read. It rejects redirects, arbitrary URLs and unsafe instance IDs. Each
request has an eight-second timeout and an 8 MiB response limit.

| Source | Meaning |
| --- | --- |
| `GET /api/workflow/list?limit=101` | The exact `instanceId`, `createdAt` when present and `currentFrontier` packet IDs |
| `GET /api/queue/list?limit=101&sort=updated` | Current assignments by `qitemId` and `destinationSession`. A row belongs to a run only if the packet is in its frontier. |
| `GET /api/workflow/{id}/trace?full=true&executions=1` | Current frontier, recorded closures and failures, plus any optional packet history |
| `GET /api/workflow/{id}` | Compatibility read of `frontierPackets` and `failureOccurrences` if the trace route returns 404 or 405 |
| Fleet and Jcode conversation inventory | Current seat, executor and conversation binding for the same verified Core |

Work reads at most 16 approved hosts and displays the first 100 rows per
list and host. The extra row reports truncation. A seat-specific lookup
reads only the relevant Work catalog. Current assignments must match a
unique packet and instance on that host. Ambiguous assignments from a
managed chat lead to a choice of matching runs in Work. Fleet, Inbox and
chat actions use their own typed seat or packet data. A matching role,
display name or search result alone cannot open a conversation.

If the compatibility read also returns 404 or 405, a unique matching row
in the current list can still identify the run. History remains incomplete.
A denied request, changed host, mismatched instance or failed connection
stops the read. A failed refresh removes access to the previous projection.
The existing event subscription schedules refreshes when dirty, with a
two-second minimum interval and a ten-second periodic check while open.
Zoom, replay, selection and filtering do not request individual conversations.

## Mapping into the timeline

`src/rig/trace/project.rs` builds a journal for one workflow. The internal
packet key remains stable as an assignment becomes a closure. Times use
server milliseconds on that Core's clock. Missing times and unverified
links stay unavailable.

| Evidence | Projection |
| --- | --- |
| `instance.currentFrontier` and `frontier[].packetId` | Current step, queue state, `ownerSession` and recorded blockers |
| `trail[].priorQitemId`, `trailId`, `stepId`, `stepRole`, `actorSession` and `closedAt` | Attempt, recorded role, actor and completion. A resumption identifies a recovery action and does not replace the executor. |
| `failures[].failedPacketId` and `redrivePacketId` | A retry edge when the two packets refer to the same step |
| `trail[].nextQitemId` and `instance.startedSpec.spec.steps[].depends_on` | Dispatch and dependency links. Extra fan-out targets require a matching first successor, concrete packets and corroboration by the pinned specification. |
| `executionHistory.packets[]` | `queuedAt`, `claimedAt`, source, destination and `replyTo` for a known packet |
| `executionHistory.transitions[]` | Ordered changes by `transitionId`, including actual blocked intervals |
| `executionHistory.decisions[]` | Recorded answer, approval, denial or resolution by action ID and time. The answer body stays in Core. |
| `executionHistory.actors[]` | Opaque binding for a particular `trailId`, packet and actor |

A Core supporting execution history version 1 checks the terminal bearer
when configured. Without a token, only direct local clients can read the
extension. Its limits are 10,000 packet and trail inputs each, 16,000
transitions and 2,000 decisions. The reader checks `truncated` and
`trailCompleteness`. The default recent trail can omit events beyond 50,
so this view requests full history. Older Cores can still provide a trail.
If the extension is absent or unknown, exact queue matches can supply a
creation time. They cannot establish claim time or historical identity.

## Identity and limits

A supporting Core can record a binding when a local, transport-identified
Jcode seat projects its own open packet with a matching occupant generation.
Past closures cannot be backfilled from today's seats. Before a jump,
Zeron rereads the run and the current inventory, then compares the stored
binding, packet, actor, unique seat and executor route. A replaced occupant,
ambiguous binding or inaccessible route leaves the historical row visible
without a session link. Locate in Fleet stays on the selected attempt until
the check succeeds on the requesting tab. The subsequent Fleet read must
match the entire checked seat before highlighting a row. A shared executor
and session ID alone cannot identify that row.

Navigation state stores an opaque scope derived
from the configured Core, host alias, origin, host identity, instance and
creation timestamp. Reopening the view requires resolving that scope again
in the current catalog.

Repeated records with the same source ID and the same projected fields
are idempotent. Disagreeing identities disable navigation. Conflicting
step data loses its unverified owner and timing and is marked unknown.
The live header lists each active packet once, with blockers first.
Use **All branches** to reveal the rest, or **Blocker** to bring the
selected step into view. Resizing keeps the selected row in the
visible window. Paging and search use the in-memory journal.

Core does not establish which individual Jcode turn or tool belongs to a
packet. Session and turn details therefore remain in the separate Jcode
journal. A workflow never inherits the usage of an entire session. Reading
this view cannot resume, approve, dispatch or rerun work.

## Decisions in a managed chat

The active, online, read-only Jcode chat can show one pending Core request
at the end of the conversation. It reads the verified seat's queue and
human action feed. The seat name, session ID, executor, origin and binding
must agree. Changing the attachment or opening Inbox invalidates the
chat's controls. Inbox and the chat share the same operation handles and
confirmation policy. A trace selection never serves as an answer.

A single versioned question with distinct short choices can be answered
with one explicit click. Only an option marked `recommended` is emphasized.
No option is selected automatically. Core is read again before the one-shot
write and receives its expected revision. A changed request or binding
prevents the write. Ambiguous, sensitive, multi-question and permission
requests retain the Inbox review path. A required written decision opens
in place and supports dictation from a selected personal host. It stays
separate from the Jcode transcript and chat draft.

## Checks

From `apps/zgx` with dependencies already available, run

```sh
CARGO_NET_OFFLINE=true justrust check --local='Trace validation on macOS' --locked -p astra --tests -j 3
CARGO_NET_OFFLINE=true justrust test --local='Trace validation on macOS' --locked --rerun -j 3 -p astra --bin astra -- rig::trace::
CARGO_NET_OFFLINE=true justrust test --local='Trace validation on macOS' --locked --rerun -j 3 -p astra --bin astra -- r1_fifty_parallel_owners_use_a_bounded_window --nocapture --test-threads=1
CARGO_NET_OFFLINE=true justrust test --local='Trace validation on macOS' --locked --rerun -j 3 -p astra --bin astra -- rig_live::decisions
CARGO_NET_OFFLINE=true justrust test --local='Trace validation on macOS' --locked --rerun -j 3 -p astra --bin astra -- r1_fifty_owners_use_one_live_feed_across_reopens --nocapture --test-threads=1
CARGO_NET_OFFLINE=true justrust test --local='Trace validation on macOS' --locked --rerun -j 3 -p astra --bin astra -- r1_large_session_and_turn_page --nocapture --test-threads=1
```

The unit suite covers branching, retry, wait and decision events, inaccessible
or changed seats, legacy data, conflicting evidence and a bounded window
over 50 owners. The ZGX tests page through 10,000 synthetic events and
500 tools in one turn, then exercise a 50-owner workflow on a loopback
HTTP fixture. Run the last two commands separately with frame capture
disabled. The workflow test records time from a gesture to a settled
view, including search debounce, and from publication to the next
displayed snapshot, including the SSE refresh delay. It checks the one
subscription across four opens and waits for it to close after leaving
Work. The memory samples include the entire test process. Idle timings
measure TestApp ticks without input, which can skip rendering.

Two additional tests, `isolated_w1_workflow_navigation` and
`w1_live_window`, require a disposable Core with five synthetic Jcode
sessions and a separate participant controlling the gate. They are ignored
by default and must never be run against an operator profile.
