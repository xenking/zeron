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

The owner can accept or request changes. The latter opens the optional note. Text entered by keyboard or dictation remains local until the owner sends the review. `review.approve` and `review.request_changes` carry `args.change_id` and the current `state.note`. The action goes through the server to the mounting session, including when a worker requested the review from its parent.

Use `wait: true` only when blocked on the owner's answer. Otherwise omit `wait` and expect a later notification. Use the same instance for updates. Closing the expanded view only changes the local presentation. A mount acknowledgement does not mean the user saw a card. An action conveys feedback and grants no additional authority. Never replay a side effect from a repeated notice.

## Present a report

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

For a live task list, mount `root = TaskTable("Tasks")` once. It follows that session's todo events. For a structured question with required or numeric fields, use `ask` with a labeled `body.express`. This remains an `AskResponse` with the server's validation and revision checks. Example arguments for `ask` follow.

```json
{"body":{"express":"root = Input(\"note\",\"Comment\",{\"field\":{\"label\":\"Feedback\",\"required\":true}})"}}
```

For a file reveal, let the user request it using an ordinary named event, then follow [the desktop control contract](AGENT-CONTROL.md) for that window and project. A card cannot directly open a path or bypass Follow. Never request credentials through a card.

## Interoperability and limits

Zeron opts in to `supports_applets` for ordinary chat connections. Jcode compiles Express into typed `jcode.applet/1` documents. The implementation reuses the [pinned Jcode types](https://github.com/xenking/jcode/tree/e798ad33a0c7afda8375fe3ae414274ef7b1dfaf/crates/jcode-applet-types) and native Zeron UI components. It has no GPUI or browser runtime dependency.

[A2UI inference formats](https://a2ui.org/concepts/inference-formats/) distinguish authoring syntax from the wire representation. [Niach's Rust compiler](https://github.com/Niach/a2ui-express-compiler-rust/tree/125bd3945ab93ee85dbae33a46d2a9490ed127ee) emits A2UI 1.0 surface messages. Those would require a separate mapping to Jcode nodes, state and actions. [Niach's gen-eui](https://github.com/Niach/a2ui-gen-eui/tree/356e8d4ca5ceec9e0dd14ef762a5fe49516779e6) generates Express with a local GGUF model. Both repositories use Apache-2.0. Neither dependency is bundled.

- Inline tool and message anchors stay in the transcript. Panel, composer, sidebar and overlay placements appear inline. Background instances stay hidden. Expansion is a local, dismissible modal.
- Text and Markdown are literal. Diff blocks use Zeron's read-only diff renderer. Tables, progress, tabs, lists, fields and task summaries are native. Grids and scroll regions flow inside the card. Inline PNG and JPEG data must have matching headers and fit the image limits. Other formats use alt text. HTML and unknown nodes show fallback text.
- No scripts, WebView, external image fetches, file reads, host prompts, clipboard writes or host URL actions. The only supported host action is an explicit `host.close` button. Field changes and navigation stay local. An explicit click submits the declared control.
- Only active, writable attachments can submit. The worker resolves opaque handles, owner, source key, revision, allowed input types and options before calling `AppletAction`. The protocol has no expected-revision argument, so the client cannot make a server-side atomic comparison. It drains queued events before dispatch, invalidates old handles after an answer or update, and never retries uncertain delivery.
- Keep a card within 256 nodes, 12 levels, 64 KiB text, 512 table cells, 64 bindings, 32 choices per field, 16 KiB per text entry, 32 KiB state, 256 KiB image data and 512 KiB per serialized document. Each image is capped at two million pixels. A session accepts up to 64 mounts and 2 MiB of documents. Invalid documents, duplicate bindings, duplicate instance IDs and foreign scopes do not expose controls.

The `surfaces` test filter covers Jcode Express compilation, a disposable Harness peer, typed Ask responses, native transcript rendering, modal and tab continuity, feedback dictation with a synthetic clip, and stale, disabled or malformed actions.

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

The second command runs `isolated_applet_review` with typed input only. Both runs check that the microphone follows `transcribe_v1`. The daemon and bridge use temporary homes, with external network and Keychain access blocked. The `surface-live-*.png` captures cover the inline card, expansion, note, updated report and withdrawal. The built-in bridge run also captures the closed field and the pending transcription.

For the other feedback surfaces, run
`python3 -I astra/fixtures/applet.py /path/to/jcode --feedback-fields`.
It sends four synthetic clips through the same embedded bridge. Check
the Other answer text, a late reply after closing and reopening Follow-up,
a current follow-up, and an editor comment. Each insertion is local.
The comment reaches the composer only on **Add to draft**.
