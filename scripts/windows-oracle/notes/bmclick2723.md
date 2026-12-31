---
program: bmclick2723.c
issues: [2723]
prints: "What a push button, check box, group box, radio button and split button get and tell their parent on BM_CLICK, a sent press and Space when something comes between: the button disabled, hidden, in an inactive or disabled window; the capture, the focus or the button gone while the focus moves; a message box; BM_CLICK sent again from inside; with a comctl32 6 manifest and without"
kept_as:
  - crates/otw-win32-controls/src/win32/controls/testdata/bmclick2723-windows.txt
---

# bmclick2723: `bmclick2723.c`

`cl /nologo /W3 /MT bmclick2723.c user32.lib comctl32.lib`, with a common
controls 6 manifest and (`/DNOMANIFEST`) without, x64 and x86, as
`bmclick2723.yml` says, on the throwaway branch `ci-2723` (deleted),
Windows Server 2025 and 2022.

## Runs

- 52581975401 (2026-12-29): stopped at the first message box, which the
  probe did not close (it posted IDOK; a box with only OK wants IDCANCEL or
  WM_CLOSE).
- 52583978931: whole, but the build without a manifest on 2022 x64 stopped
  at a message box.
- 52584541738: whole, with the round `mouse-leaves` more; the build without
  a manifest on 2022 x86 stopped at a message box. So each system was whole
  in one of the two, and what is there agrees line for line.

## What Windows does

- BM_CLICK while the button's own BM_CLICK goes on is ignored, from its
  WM_LBUTTONDOWN, from the focus messages, from BN_CLICKED and from a
  message box shown there. Another button is clicked.
- A press takes the capture, then the focus. If the button has not the
  capture any more after that (the parent let it go, took it, disabled or
  hid the button, moved the focus on, showed a message box), it is not
  pushed (no BM_SETSTATE 1) and the release does not click.
- WM_KILLFOCUS while a press holds the mouse: BM_SETSTATE 0 and the capture
  goes, so a message box shown then can be clicked. No BN_CLICKED (Space
  held down does say it: `space-leaves`).
- WM_CAPTURECHANGED while pushed by a press: BM_SETSTATE 0.
- A disabled button: comctl32 6's is clicked, without the focus; user32's
  own ignores BM_CLICK. A hidden one is clicked and gets the focus. So is
  one in a window that is not active, which becomes active. In a disabled
  window the button is clicked and the focus stays where it is.
- A group box is clicked and gets the focus like a push button.
- A split button with its drop-down part at the left (BCSS_ALIGNLEFT) is
  clicked by BM_CLICK; a press at the same (0, 0) drops down.
- An auto check box does not send itself BM_GETCHECK for the new state.
  An auto radio button asks WM_GETDLGCODE of the group's buttons.
- WM_KEYUP of Space without its WM_KEYDOWN, and WM_LBUTTONUP without the
  capture, do nothing, though BM_SETSTATE pushed the button.
- Space takes the capture as well.
