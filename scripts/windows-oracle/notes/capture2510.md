---
program: capture2510.c
issues: [2510]
prints: "which of two processes gets the mouse's moves, buttons and wheel when a button pressed on one's window is held over the other's, with and without SetCapture, one or two buttons, the foreground given away, the window hidden or destroyed, the process ended or hung, and with a capture but no button down"
kept_as: []
---

# capture2510: `capture2510.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `capture2510.c` (`cl /MT capture2510.c user32.lib`), 64-bit, run by `capture2510.yml` on branch `ci-2510`, Windows Server 2025 and 2022 in a matrix | The parent types the mouse with SendInput; processes A and B have a window each, side by side, and log the mouse messages, WM_CAPTURECHANGED and WM_ACTIVATE they get. The program's head comment explains the lines. | Not kept: the tests name the section each replays |

Runs 52350542925 and 52351052093 (2026-12-28), branch `ci-2510`; the second
has the sections from "moves alone" to "pressed on neither" too. Server
2025 and 2022 differ only in the order of lines two processes write at
the same time.

What it settled (#2510):

* While a button is held, the moves and every button are the process's
  whose window was pressed, wherever the pointer is. With SetCapture its
  window gets them over B's window and over neither; without it, they
  reach no window at all over B: B gets no move, no release, and no press
  of a second button either.
* It makes no difference to B that A calls SetCapture late (the pointer
  over B already; A gets them from then on), calls ReleaseCapture, hides
  its window, or gives B the foreground (A hears WM_CAPTURECHANGED 0): B
  gets nothing until the button is up. The other way round, a SetCapture
  of A's while the button pressed on B is held gets A nothing.
* A press that does not activate A's window (MA_NOACTIVATE, B in front)
  is A's the same.
* With two buttons, until the last one is up.
* A's window destroyed, or its process ended: B gets the moves and the
  release at once.
* A press on neither (the desktop): neither gets the moves or the
  release.
* The wheel is the window's under the pointer, also while A has the mouse.
* No button down and A with the capture: the first move onto B's window is
  A's, the ones after it B's, as documented. A press on B then makes B the
  active one, A hears WM_CAPTURECHANGED 0, and the press is B's (A got a
  WM_LBUTTONDOWN and WM_LBUTTONUP there first).
* A hung with the capture (Sleep for 12 s): B got nothing, also after the
  button was up and at a new press on it, until A answered again.

Pinned by `tests/baremetal_desktop_holds.rs` (which program) and
`crates/otw-win32-core/src/win32/user/held2510_tests.rs` (which of its
windows). OTW is not held to three things: the one move that crosses onto
B with no button down is B's, so is the whole press on B (A hears nothing
of it), and a hung program gives the mouse back when the buttons are up.
