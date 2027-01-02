# Native interactive replies in Zeron

Use the Jcode server's `applet` tool when the user needs to inspect results or make a choice. Query `{"action":"catalog"}` for constructors available on that server. Send a short text summary in the conversation as well. If the tool or an attached client is unavailable, use ordinary text.

## Request a review

Pass this JSON to `applet`. Give each review a unique session-local instance ID. Replace the sample file, summary and change ID with evidence from the current task.

```json
{
  "action": "mount",
  "instance": "review-42",
  "title": "Draft isolation",
  "placement": "inline",
  "express": "root = ReviewChange(\"Draft isolation\", \"Review the draft guard in src/ui.rs.\", \"change42\")",
  "wait": true
}
```

The owner can accept or request changes. The latter opens the optional note. The agent receives the note only when the owner sends the review. Dictation sends audio through Jcode to the configured speech provider. Live mode sends it while recording. Provisional words are displayed only in the active editor. `review.approve` and `review.request_changes` carry `args.change_id` and the current `state.note`. The action goes through the server to the mounting session, including when a worker requested the review from its parent.

Use `wait: true` only when blocked on the owner's answer. Otherwise omit `wait` and expect a later notification. Use the same instance for updates. Closing the expanded view only changes the local presentation. A mount acknowledgement does not mean the user saw a card. An action conveys feedback and grants no additional authority. Never replay a side effect from a repeated notice.

## Present a report

Reports open inline. Use **Pin report** beside the expand icon to work on the report next to the chat. Select its row in the chat, close the inspector or press `⌘.` to return it to the conversation. The draft and selected tab stay local until you submit a response.

A richer example for the `express` string follows. Keep the caption and checks accurate. Omit timing or a diff when their sources are unavailable. Use the same `mount` arguments as above. For a read-only final report omit the input and buttons, and leave `wait` unset.

```text
root = Card("Draft isolation", [
  Text("2 checks passed · 1 file changed", {"style":"caption"}),
  Tabs("section", [
    Tab("checks", "Checks", [
      ListItem("Drafts", {"subtitle":"Each tab keeps its own draft.", "meta":"3.2s", "leading":Icon("check-circle", {"tone":"success"})}),
      ListItem("Reconnect", {"subtitle":"No prompt was replayed.", "meta":"1.2s", "leading":Icon("check-circle", {"tone":"success"})})
    ]),
    Tab("changes", "Changes", [
      Text("desktop.rs"),
      Code("@@ -19 +19 @@\n- tab.target == target\n+ tab.key() == key", {"language":"diff"})
    ]),
    Tab("time", "Timing", [
      Progress(0.8, "Tools · 8s of 10s"),
      Progress(0.2, "Model · 2s of 10s")
    ])
  ]),
  Input("note", "What should change?", {"multiline":true}),
  Button("Request changes", "review.request_changes", {"key":"changes"}),
  Button("Accept", "review.approve", {"key":"accept","variant":"primary"})
])
```

To finalize an accepted review, explicitly update its instance, remove old controls and supply the current outcome. For example, call `applet` with the following arguments only after verifying the result.

```json
{
  "action": "update",
  "instance": "review-42",
  "title": "Draft isolation",
  "express": "root = Card(\"Draft isolation\", [Text(\"Review complete\", {\"tone\":\"success\"}), Text(\"The two draft checks passed.\")])"
}
```

A progress or state update to the same form keeps unsent edits, the caret and any files in their original fields. Untouched inputs follow the newest state. Changing an input definition, recipient, action arguments or placement starts a new form. Withdrawing or submitting a card also retires its editors. Every reply uses the latest revision and control handles.

The two Jcode macros are `ReviewChange(title, body, change_id)` and `GreetingButton(label, event, recipient)`. The latter produces a single button. The named event reaches the owning applet only on a click.

For a live task list, mount `root = TaskTable("Tasks")` once. It follows that session's todo events.

## Let the user choose the next check

Use `Grid` for equal columns and `Stack` with a horizontal direction for a row. Both adapt to the available width. This card sends selected platform IDs as an array and the repetition count as a number when the user clicks **Run checks**.

```text
root = Card("Repeat checks", [
  Grid([
    Stack([Text("Coverage"), Progress(0.88, "88%")]),
    Stack([Text("Duration"), Text("4.6 s", {"style":"title"})])
  ], {"min_column_width":160, "gap":"md"}),
  Select("targets", [{"label":"macOS","value":"mac"},{"label":"Linux","value":"linux"}],
    {"field":{"label":"Platforms","mode":"multiple","required":true,"default":["mac"]}}),
  Input("runs","Count",{"field":{"label":"Runs","mode":"number","min":1,"max":5,"required":true,"default":1}}),
  Button("Run checks","checks.run",{"variant":"primary","key":"run"})
])
```

Use `"mode":"dropdown"` on a single-choice field for longer lists. A `ListItem` with an `on_press` action submits directly from the row. Add one only when the action is clear. Expanding the card, switching tabs, editing fields and changing the selection leave the draft local. The window keeps up to 64 card drafts in memory, each scoped to its attachment and current card revision. An explicit `host.close` button dismisses the card without sending field values.

For a question that waits for one answer, use `ask` with a labeled `body.express`. It shares the layout and fields above. Omit action buttons and tabs. The answer remains an `AskResponse` with the server's validation and revision checks. Example arguments for `ask` follow.

```json
{"body":{"express":"root = Input(\"note\",\"Comment\",{\"field\":{\"label\":\"Feedback\",\"required\":true}})"}}
```

For a file reveal, let the user request it using an ordinary named event, then follow [the desktop control contract](AGENT-CONTROL.md) for that window and project. A card cannot directly open a path or bypass Follow. Never request credentials through a card.

## Read-only HTML reports

Call Jcode's `inline_html` tool with a small document, for example

```json
{"title":"Release checks","html":"<h2>Build</h2><ul><li>Desktop passed</li><li>Server pending</li></ul>"}
```

Zeron waits for a matching successful receipt. It converts headings,
lists, paragraphs, code and rectangular tables into native report blocks.
Use up to 256 KiB of input, 256 blocks, 16 columns and 512 cells. No
scripts, styles, forms or network resources run. Use Express above for
interactive controls. Streaming arguments remain hidden. Reopening the
same completed call restores the same document ID in its session.
Duplicate results cannot start another action or open a new window.

Test a live pinned preview and history replay with an isolated Jcode,
its matching bridge and a scripted local model. Run from `apps/zgx`.

```sh
python3 -BI astra/fixtures/applet.py "$BIN/jcode" "$BIN/jcode-harness-api-bridge" --inline-html
```

## Interoperability and limits

Zeron opts in to `supports_applets` for ordinary chat connections. Jcode compiles Express into typed `jcode.applet/1` documents. The implementation reuses the [pinned Jcode types](https://github.com/xenking/jcode/tree/909ae76572acf26925eea945476c48deddfb842d/crates/jcode-applet-types) and native Zeron UI components. It has no GPUI or browser runtime dependency.

[A2UI inference formats](https://a2ui.org/concepts/inference-formats/) distinguish authoring syntax from the wire representation. [Niach's Rust compiler](https://github.com/Niach/a2ui-express-compiler-rust/tree/125bd3945ab93ee85dbae33a46d2a9490ed127ee) emits A2UI 1.0 surface messages. Those would require a separate mapping to Jcode nodes, state and actions. [Niach's gen-eui](https://github.com/Niach/a2ui-gen-eui/tree/356e8d4ca5ceec9e0dd14ef762a5fe49516779e6) generates Express with a local GGUF model. Both repositories use Apache-2.0. Neither dependency is bundled.

- An inline card follows its tool call or message. If the anchor is on an earlier history page, the card waits for that page. Panel, composer, sidebar and overlay placements appear inline. Background instances stay hidden. Expansion is a local, dismissible modal.
- Text and Markdown are literal. Diff blocks use Zeron's read-only diff renderer. Wide tables and tabs scroll horizontally. `Scroll` keeps its own vertical viewport, bounded to 40–480 points. Icons come from Zeron's bundled set. Inline PNG and JPEG data must have matching headers and fit the image limits. Other formats use alt text. HTML and unknown nodes show fallback text in applets.
- No scripts, WebView, external image fetches, file reads, host prompts, clipboard writes or host URL actions. The only supported host action is an explicit `host.close` button. Field changes and navigation stay local. An explicit click submits the declared control.
- Only active, writable attachments can submit. The worker resolves opaque handles, owner, source key, revision, allowed input types and options before calling `AppletAction`. The protocol has no expected-revision argument, so the client cannot make a server-side atomic comparison. It drains queued events before dispatch, invalidates old handles after an answer or update, and never retries uncertain delivery.
- Keep an applet within 256 nodes, 12 levels, 64 KiB text, 512 table cells, 64 bindings, 32 choices per field, 16 KiB per text entry, 32 KiB state, 256 KiB image data and 512 KiB per serialized document. Labeled fields also follow Jcode's form limits of 20 fields and 8,192 characters per text entry. An Ask selector accepts up to 100 options. Each image is capped at two million pixels. A session accepts up to 64 mounts and 2 MiB of documents. Invalid documents, duplicate bindings, duplicate instance IDs and foreign scopes do not expose controls.

The `surfaces` test filter covers Jcode Express compilation, a disposable Harness peer, typed Ask responses, native transcript rendering, modal and tab continuity, feedback dictation with a synthetic clip, and stale, disabled or malformed actions.

## Optional test with a live model

Run from `apps/zgx` on macOS with an explicitly chosen test login and the matching Jcode daemon. This uses subscription quota. Run one case per invocation. The script does not discover accounts. The temporary server may read the specified login and use HTTPS. The test client uses a separate profile. Server and bridge process IDs are checked before interacting with the session.

```sh
python3 -BI astra/fixtures/interactive_turn.py /path/to/jcode session \
  --auth-file "$TEST_AUTH_FILE" --accept-provider-usage --model claude-haiku-5-5
```

The `session` case asks Haiku for a multiple choice and a single choice, then switches to Sonnet in the model picker for the second turn. The other cases are `choices`, `form`, `reply`, `report` and `tabs`. For the last two, use `--model claude-sonnet-5-6`. An unexpected model output can fail a case. The test compares recorded request counters and costs with the trace before and after a client restart. It checks that the draft did not enter server history. `--summary` accepts a new filename for the counters. `ASTRA_TEST_RENDER` optionally saves screenshots locally. Keep captures private until reviewed.

With `choices` or `form`, add `--resume-answer` to close the client before
submitting. The test reopens the same request in a fresh window, checks
the selected options or edited fields, then submits once. The final
restart checks the transcript and usage separately.

## Files in a reply

On a host with `reply_attachments_v1`, the owner can insert pictures and files in an Ask answer, a choice comment or a personal applet text field. Files stay bound to the original form and field. Stale reply revisions are rejected. Sensitive fields and forwarded applets cannot upload files. An applet action names its files in a separate field receipt. Use the exact `session-file://` reference with Jcode's read tool in that same session. A file name or a typed marker alone grants no access.

On a host with `history_attachments_v1`, the desktop can retrieve an attachment from its exact stored row without asking the model to run again. A client without this capability can still show the name. Use `python3 -BI astra/fixtures/ask_files_live.py /path/to/jcode` with the matching bridge next to the daemon to exercise paste, drop, preview, restart, submission and reopening from history.

## Run a complete review locally

From `apps/zgx` on macOS, use a Jcode executable built at the revision pinned in `astra/Cargo.toml`. The first run uses Jcode's built-in API bridge. The optional second command exercises the standalone bridge.

```sh
shots="$(mktemp -d)"
ASTRA_TEST_RENDER="$shots" python3 -I astra/fixtures/applet.py /path/to/jcode
printf '%s\n' "$shots"
python3 -I astra/fixtures/applet.py /path/to/jcode /path/to/jcode-harness-api-bridge
```

The fixture runs a temporary daemon and API bridge. A scripted model on loopback can call only `applet`. The test sends a synthetic request through Zeron's composer, opens the inline report and expanded diff, then requests changes. It verifies that Jcode receives the named action and saves both the note and the selected tab with revision 2. A final `close` removes the instance from the chat and server storage. A separate composer draft stays local throughout.

The first command runs `isolated_applet_feedback_wav`. The test window intercepts microphone start and finish and supplies two 100 ms synthetic 48 kHz sample buffers to the desktop WAV encoder. The embedded bridge uses Jcode's subscription adapter with a private loopback endpoint. The fixture verifies both multipart uploads, including every 16 kHz mono PCM16 sample, and returns fixed transcripts. After the first field closes the late transcript can only be discarded. The second transcript appends to the typed review, which stays local until the explicit button press. This exercises delivery and field ownership without a microphone, a live provider or an accuracy measurement.

The second command runs `isolated_applet_review` with typed input. On the paired server it checks a file in the first prompt, a file in a pinned report and their previews after deleting the originals and reconnecting. Both runs check that the microphone follows `transcribe_v1`. The daemon and bridge use temporary homes with external network and Keychain access blocked. The `surface-live-*.png` captures cover the inline card, expansion, note, updated report and withdrawal. The built-in bridge run also captures the closed field and the pending transcription.

For the other feedback surfaces, run
`python3 -I astra/fixtures/applet.py /path/to/jcode --feedback-fields`.
It sends four synthetic clips through the same embedded bridge. Check
the Other answer text, a late reply after closing and reopening Follow-up,
a current follow-up, and an editor comment. Each insertion is local.
The comment reaches the composer only on **Add to draft**.
