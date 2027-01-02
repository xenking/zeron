# Template folders

Zeron Jcode has a native interface. Use its appearance settings to change the
theme. Template folders apply only to standalone hosts that provide a base
interface in the templates directory under `.zeron/`. Opening the native app
doesn't create that directory or apply a template.

## Manage a folder

On a host with a base template, run `zeron template list` to see the directory,
installed IDs and active selection. Use lowercase letters, digits and dashes
in new IDs.

```sh
zeron template create dusk
zeron template create dusk-blue --from dusk
zeron template status dusk-blue
zeron template use dusk-blue
```

`zeron template status <id>` reports inherited files, outdated copies and
errors supplied by the host. To return to the base interface, run
`zeron template use zeron`. To move a copy into `.removed/`, run
`zeron template delete dusk-blue`.

## Folder layout

| Path | Purpose |
| --- | --- |
| `zeron-template.json` | ID, display name, author and version |
| `app.luau` | Root window |
| `screens/shell/` | Sidebar, title bar, split layout and navigation |
| `screens/chat/` | Sessions and composer |
| `screens/files/` | Files |
| `screens/settings/` | Settings pages |
| `ds/` | Design tokens, reusable components and themes |
| `assets/` | Icons and artwork |

A file in the folder overrides its counterpart in the base interface. Delete
the override to inherit the base copy again. Keep IDs and classes that plugins
use to find elements. Account and plugin-management screens stay under host
control. To inspect a template, read its manifest and source files directly.
