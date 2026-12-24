---
program: zorder1957.c
issues: [1957]
prints: "Where SetParent puts a window in its new parent's Z order, and the DC an owner-drawn list box gives WM_DRAWITEM when sent WM_PAINT with a DC (#1957)"
kept_as:
  - crates/otw-win32-core/src/win32/user/testdata/zorder1957-windows.txt
---

# zorder1957: `zorder1957.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `zorder1957.c` (`cl /MT zorder1957.c user32.lib gdi32.lib`), 32- and 64-bit, run by `zorder1957.yml` on a branch of its own | Where SetParent puts a window (#1957): the children of a window from the top after each step: children made one after another (each new one at the bottom), SetParent to the window's own parent (shown and hidden) and to another parent (the window goes to the top of its new parent's children and leaves the old one's), a hidden child shown with SWP_NOZORDER (stays put), and Total Commander's case (a panel, a list over it, SetParent(list, its parent)). Then an LBS_OWNERDRAWFIXED list sent WM_PAINT with a memory DC, with and without a clip region in it: each WM_DRAWITEM's item, whether its hDC is that DC, GetClipBox of it and rcItem. Run 51632648176 (2026-12-24, Windows Server 2025 and 2022, x86 and x64: the same output); replayed by `setparent_tests.rs` and quoted by `list_box_tests.rs` | `crates/otw-win32-core/src/win32/user/testdata/zorder1957-windows.txt` |
