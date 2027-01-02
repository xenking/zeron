# Windows icon

`zeron.ico` contains 16, 24, 32, 48, 64, 128, and 256 pixel PNG frames made from
`../icon/zeron-solid-macos-Dark.png` by `scripts/make-app-icons.py`. An `.exe`'s
icon can't follow the system's light or dark setting, and this one reads on
either.

The standalone CLI and engine compile `zeron.rc` through `apps/zeron/build.rs`.
Resource ID 1 is used for the executable in the taskbar and Explorer. The
installer (`zeron.iss`) uses the same icon for its window and uninstall entry.
