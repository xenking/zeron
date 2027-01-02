# Reading a trace in Zeron

Start in the chat or in OpenRig Work. Trace uses the selected pane. Select a step
to show its details directly below the row. Input and output share a row
when space allows. The action icons stay together on the right.

| Start | Inspect | Return |
| --- | --- | --- |
| The clock beside **Worked for…** or the activity line on a response | **Turn** shows requests, tools, overlaps and available results for that turn. A recorded patch opens in the existing viewer. | **Back to result** returns to the tool. Follow the trace link to the original step. |
| The clock in the header or ⌥⌘T | **Session** groups the loaded history into turns. Choose a row, then **Open turn**. | **Back** restores the session selection. Close the trace to return to chat. |
| **Work → Workflows → Trace** | **Workflow** follows a run, including its dependencies and retries. Choose a packet and **Open executing session** when available. | Open the session trace, inspect a turn, then use the workflow return link in the managed chat. |

Choose **Play** or drag the slider to replay recorded events locally.
The timeline follows the active row and keeps the cursor in view as you
zoom. **Fit** shows the full duration at the same playback position.
The speed button cycles through 1×, 4×, 10× and 25×. Pause to scroll
through the rows. The square stop button returns to the current timeline.
If timestamps are incomplete, **Step** advances one event at a time.

Select the row again to collapse its details, or **Close** to leave
the timeline. A retry link opens the recorded attempt. Viewing or replaying
a trace never runs work. Load older messages in the chat to extend coverage.

Combine a step type, a status and a search term in the same toolbar.
**Slowest** ranks steps with a positive duration. It excludes turn headers,
gaps, and notices. Bars in this view compare elapsed times with the longest matching
step. Switch it off for chronological order. **Reset** clears all filters.

## Where the numbers come from

One total is shown for the selected range. The model breakdown attributes
only requests with evidence. **Uncached** adds fresh input and output when
every receipt separates cache hits. **Total tokens** includes cached input,
so the cached column is already part of that total. A leading ≥ marks a
lower bound and a dash means the value is unknown. The breakdown keeps
providers and currencies separate. Parent and child receipts never count
the same spend twice. A cost estimate from Jcode represents API-equivalent
usage and may differ from an invoice.

For a subscription, **API equiv.** uses the session host's recorded price
for a matching request, provider, model and token counts. It measures the
equivalent API use without implying a subscription charge. A metered
receipt takes precedence. Zeron never reads a user's billing database.
When a provider omits usage, a compatible server still records the model
and timing of each local call. Tokens and cost remain unknown. Older entries
without that record cannot be attributed to the currently selected model.

An answer delivered by `user_response` keeps its totals when you reopen
the chat. Local waits may use a different clock from server operations.
When all turns share confirmed boundaries on one clock, their overall
duration remains available while replay follows the recorded sequence.

* [Jcode mappings and diagram](TRACE-JCODE.md) describe stable row IDs,
  history capabilities, measured and inferred timings, per-model usage,
  reconnects, redaction and native tests.
* [OpenRig mappings](TRACE-OPENRIG.md) cover graph and packet identity,
  history fallback, revalidation of the executor and read-only navigation.

On reconnect Zeron resolves its local view bookmark against the current
authorized history. It does not store a second copy of the session.
A missing or revoked target cannot be reopened from a saved label.

## Design reference

See the [waterfall](https://github.com/openbot-hub/openbot/blob/35e72023a08bc456699f13293a2d734781ca4eda/packages/ui/src/features/conversation/TraceWaterfall.tsx),
[stories](https://github.com/openbot-hub/openbot/blob/35e72023a08bc456699f13293a2d734781ca4eda/src/renderer/stories/TraceWaterfall.stories.tsx)
and [turn contract](https://github.com/openbot-hub/openbot/blob/35e72023a08bc456699f13293a2d734781ca4eda/packages/contracts/src/ipc-conversation-trace.ts)
at OpenBot revision `35e72023a08bc456699f13293a2d734781ca4eda` for grouping and interaction.
The Zeron implementation renders native ZGX controls over the two sources above.
