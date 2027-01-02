---
program: eraseflag3004.c
issues: [3004, 3042]
prints: "Per case (InvalidateRect with and without erase, ValidateRect, RedrawWindow validating, WM_SETREDRAW off and on, a child destroyed or hidden, in different orders): the parent's update region, its WM_PAINT and WM_ERASEBKGND, fErase and the pixel then on the screen; then WM_GETDLGCODE of each kind of push button of common controls 6 and the WM_COMMAND a dialog gets for Enter"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/eraseflag3004-windows.txt
---

# eraseflag3004: `eraseflag3004.c`

`cl /nologo /W3 /MT eraseflag3004.c user32.lib gdi32.lib comctl32.lib`,
x64, workflow `eraseflag3004.yml` on branch `ci-3004`, Server 2025 and
Server 2022.

## Runs

- 52706773852: the painting cases; both servers the same.
- 52707221082: the same lines, and the buttons; both servers the same.
- 52709329470: the same lines, and a tree and a list; both servers the same.

## What Windows does

- WM_SETREDRAW FALSE drops the pending update region, but not the erase
  that was asked for with it: InvalidateRect without erase, once redraw is
  on again, brings WM_ERASEBKGND. After ValidateRect it does not.
- A child destroyed or hidden while its parent's redraw is on: the parent
  gets WM_ERASEBKGND inside the call, so its background shows in the
  child's place even if redraw is turned off and on at once and no
  WM_PAINT follows (case D01), and ValidateRect afterwards does not undo
  that erase (case DVI; #3042).
- A child destroyed or hidden while redraw is off: no erase.
- WM_GETDLGCODE: 0x2020 for a command link, 0x2010 for a default one, as a
  push button's; 0x81 for a tree (check boxes or not) and a list.
- Enter, a button focused with SetFocus and DM_SETDEFID naming another:
  the dialog gets the WM_COMMAND of the one DM_SETDEFID named, whatever
  kind of push button has the focus.
