# Guide a user through Zeron

Start with a normal, editable conversation on **This Mac**. In the Jcode menu choose **Agent controls**. Select a level, then **Allow for this session**. The shield returns to this page. **Revoke access** closes the grant. No grant survives disconnection or relaunch.

| Level | What the user sees |
| --- | --- |
| Off | No Desktop target for this conversation. |
| Suggest | A location appears in chat. Choose **Show me** or dismiss it. |
| Navigate and present | With **Follow** on, reveal a project file, a line range, a message, a tool result, a trace or an existing report. Pause to review each location. |
| Control workspace | Also open named panels, place text in an empty draft and propose a change to a supported setting. |

## Use the Jcode tool

1. Call `desktop` with `{"action":"list"}`. Use the returned `target` unchanged. If it disappears, stop. Only the foreground conversation with a current grant can use this endpoint.
2. Call `state` with the same target. Read `panel.policy`, `follow`, `pending`, `selectors`, `cards` and the available panels. `loaded_transcript_items` contains at most 128 eligible rows in conversation order. Zeron prioritizes the viewport and then recent rows to stay within Jcode's 16 KiB inline budget. Use the indexes from the current response for `reveal`. `visible_transcript_items` is the subset in the viewport. Memory operations and hidden content are excluded. A result selector never includes the tool's output.
3. For a location, use `click` and exactly one selector. A response of `scheduled` means the UI accepted a request. Check `state` for completion. On `pending` wait for a human decision. Do not keep submitting the same request.

An example with placeholder IDs follows. Replace the entire target with the object returned in step 1.

```json
{"action":"click","target":{"window_id":"WINDOW_ID","session_id":"SESSION_ID"},"selector":"code:src/guide.rs#L2-L4"}
```

| Selector | Destination |
| --- | --- |
| `code:relative/path.rs#L12` or `#L12-L25` | The stock editor at a one-based inclusive range of up to 1,000 lines. Hidden, absolute and traversal paths are rejected. |
| `row:<id>`, `tool:<id>`, `result:<row>` | A loaded message or result. Use the exact selector from state. Reused call IDs require a specific row. |
| `diff:<row>` | Open the recorded changes for a turn in the transcript. Use the row's `diff` selector when present. **Back to result** returns to that tool's output. |
| `card:<id>` | A mounted [interactive report](SURFACES.md). Create and revise reports with the separate Jcode `applet` tool. |
| `trace:session`, `trace:turn`, `trace:turn:<id>` | Session history, latest eligible turn, or a loaded turn ID from state. |
| `pin:<id>` | Pin an existing, interactive report alongside the conversation. Use the current card ID. |
| `panel:Model picker`, `panel:Files`, `panel:Close` | Open a control or dismiss the foremost panel. Read `panels` for other names, including Find, Sidebar, Hide sidebar, Expand panel, Restore panel and Replies. |
| `menu:<name>` | Open a visible composer menu. Choose from `menus` in the current state, e.g. Add, Modes, Skills, MCP, Context, Effort, Speed, Model picker or Accounts. The user makes the selection. Accounts requires review. |
| `rig:<section>` | Offer to open an OpenRig view from `rig_sections`. The user must choose **Show me**. No command is executed. |
| `settings:appearance`, `setting:word_wrap=false` | Request navigation to a settings page, or propose one preference. Read `settings_pages` and `preferences` in state. |

Check `active_panel`, `sidebar` and `panel_expanded` after navigation. While a question, a confirmation, dictation, the command palette or the project picker is active, wait for the user to finish. An unavailable menu cannot be invoked by guessing its name.

A text search must have one match. The only accepted key action is Escape in workspace control. `set_composer` requires `allow_user_window: true`, an empty, available composer and at most 32 KiB. The original draft wins a race. Sending, recording, saving files, changing grants, refreshing provider balances, running a terminal, submitting reports and answering requests require user actions. The endpoint does not expose general keyboard injection, shell access or coordinate clicks.

## Open a stored tool result

For a stored `exec`, `codemode` or `desktop` result, use Jcode's `read_result` in the original session. Start with `{"kind":"lines","offset":0}` in `select` and follow `next_offset`. For oversized lines, use `{"kind":"bytes","offset":0}` and continue with byte offsets. Search and JSON projections omit source data.

**Open stored result** assembles only pages already present in the attached chat, without fetching more data. Zeron checks the full length and SHA-256 before displaying or copying UTF-8 text up to 1 MiB. Missing or conflicting pages leave the preview in place.

## Scope and storage

The pinned Jcode daemon supplies the calling session. The client verifies the Unix peer PID, runtime generation, connection, attached session and target. An older bridge without verified ownership, a remote client, private profile, read-only attachment or managed seat has no control endpoint. Switching chats suspends access to the former tab. Returning requires the original valid attachment and resumes with Follow paused. Do not give untrusted software access to the local profile or daemon.

Zeron remains the settings owner. The private `workspace.json` file inside `ASTRA_PROFILE` mirrors `{"version":1,"preferences":{…}}`. Keep the full object and use owner-only permissions. A changed file is a proposal. Choose **Reload** in Agent controls, review the differences and choose **Apply** or **Discard**. **Undo** reverses the last applied change. Concurrent edits require another review. Grants, credentials, account routing and the shell command registry are absent from this file.

* `scheme` accepts `system`, `auto`, `light` or `dark`.
* `accent` accepts `default`, `zeron`, `orange`, `amber`, `green`, `cyan`, `blue` or `pink`.
* `text_size` accepts 12 through 16. `code_font_size` accepts 11 through 16. `conversation_width` accepts 560 through 1200.
* `accented`, `frosted`, `reduce_motion`, `user_rail`, `word_wrap`, `clean_chat`, `compact_transcript`, `heavier_text`, `close_panel_with_last_tab`, `sounds`, `sound_done`, `sound_request` and `sound_attention` are booleans.

Opening an earlier version 1 mirror fills missing appearance and rail preferences from the current Zeron settings. Enabling autosave, exposing hidden files and changing permission policies remain manual.

## Verify

From `apps/zgx` on macOS with a matching daemon and bridge, run

```sh
justrust test --local='Zeron controls and settings on macOS' --locked -p astra --bin astra -- files::controls:: desktop::ade::
python3 -I astra/fixtures/desktop_control.py "$BIN/jcode" "$BIN/jcode-harness-api-bridge"
```

The second check starts a private Jcode daemon, its bridge and a scripted local model. It verifies real Desktop tool calls, a second session with no grant, revoked access, paused navigation, selected source text, review and undo. No provider login is needed.
