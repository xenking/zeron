# Zeron Jcode for macOS

The native host lives in [astra/](astra/). Start with its [build and
connection guide](astra/README.md) and [feature map](astra/SURFACES.md).
This Cargo workspace builds the `astra` binary. Launch it without a positional
argument. Keep development data in a separate profile.

From the repository root, use an Apple silicon Mac with Xcode, stable Rust,
justrust and Python 3.11 or later.

```sh
python3 scripts/ci/check-astra.py
scripts/ci/test-zgx.sh rust
scripts/ci/test-zgx.sh tests
scripts/ci/test-zgx.sh ui
scripts/package-zgx-macos.sh
```

## Where to make a change

- `astra/src/harness/` connects to Jcode and projects events into chat state.
- `astra/src/workspace/` handles the local file browser, Git and workspace actions.
- `ui/screens/chat/` and `ui/screens/shell/` render the conversation and its navigation.
- `ui/ds/` holds shared components. Read the [composer guide](docs/composer.md) and
  [localization notes](docs/i18n.md) when changing controls.
- `astra/src/desktop/acceptance/` drives the real interface with isolated local peers.
  Set `ASTRA_TEST_RENDER` to an existing empty directory for screenshots.

The root workspace still supplies a standalone engine and a native
[Android client](../android/README.md). The desktop app uses Jcode Server
directly. Engine plugin packages and the older UI templates are outside
this app's rendering path.

## The design system's rules

zgx's design guide has three layers, and this follows them:

1. **Values live in the theme.** Colours, type, radii and spacing are
   tokens: the standard ones (`$text.secondary`, `$space.3`, `$radius.lg`) set
   by `themes/*.json`, and Zeron's own under `zeron.*`, declared in
   `tokens.luau` in terms of standard ones so any theme styles them. To try a
   palette, edit the JSON; every window restyles without reloading scripts.
2. **Components turn tokens into styles** with `ui.variants` (shadcn's
   `cva`): one recipe per component, its axes typed. Axes chosen by a state or
   function (`selected = function() … end`) restyle in Rust without calling
   the script.
3. **Spacing is a scale.** Every padding, margin and gap is a step of
   `space.1`–`space.8` (4, 8, 12, 16, 24, 32, 48, 64), written out in both
   theme files, or one of two half-steps for controls: `zeron.space.hair` (2)
   and `zeron.space.snug` (10). Fixed geometry, like a title bar's height or
   where a control sits beside the traffic lights, is a named constant, not a
   spacing token.
4. **The lint keeps screens honest.** Entries call `ui.theme.strict("warn")`
   first. A hard-coded colour, spacing, radius, type size or shadow in a
   screen warns and names the token to use. `ui.raw(value, "why")` is the
   greppable escape hatch. `ZGX_DESIGN_LINT=error` makes the lint fail.
5. **Corners are concentric. No exceptions.** Anything inside a rounded
   container, its hover wash and selection included, takes the container's
   radius less the inset between them, so the two curves run parallel: a 16
   corner with 4 of inset holds a 12 corner, and a pill's contents are pills.
   Never a fixed radius inside a rounded parent. This holds for what follows
   the container's edge (washes, rows, thumbs, controls in a bar), and there
   an inset at or past the radius means square. A button standing well inside
   a card or dialog keeps its own corner. Work it out from the tokens, so it
   holds when a radius changes, and check every state, not only the one at
   rest. `control.nest` and `control.contain` do this.
6. **A container's inset is even.** A bar, pill, group or card holding
   controls leaves the same room on all four sides of them, measured from the
   controls' boxes, so the top and bottom never read tighter than the sides.
   It's one value, not `px` and `py`. Words inside a button are not this:
   a button's own label keeps its wider side padding.
7. **Data changes in place; never rebuild for it.** The interface is built
   once and follows its states, so new data reaches only what shows it.
   A list is a keyed `ui.each` (`(item, i, row)` when its items change),
   its rows staying their items' as others come and go. A value that
   changes is read through a function or a state bound to the prop that
   shows it. `ui.presence` and `ui.switch` are for real swaps (loading,
   empty, failed, found; one page to another), keyed by which kind shows,
   never by the data: a key built from data (`table.concat` of ids, a
   count, a name) makes the whole part again for every change, losing its
   focus, its scroll and its place in the flow. Where zgx fixes a prop
   when a node is made (a textarea's `highlight`, a popover's `placement`),
   key by that alone and say why. `zgx lint` doesn't catch this; the
   tests in `ui/tests/*_in_place.test.luau` do, by node identity.

Screens import only from `@ds` plus zgx's layout primitives
(`ui.column`, `ui.row`, `ui.presence`…). Anything a second screen would want
moves into `ds/`, and into the gallery, before it is used.

Glass uses one wash for hover, pressed and selected; selection adds only a
ring, never a drop shadow. The dark window is a #080808 scrim at 90% over the
under-window blur.
