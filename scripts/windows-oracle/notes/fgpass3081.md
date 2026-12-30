---
program: fgpass3081.c
issues: [3080, 3081]
prints: "which window is the foreground one, the Z order and the activation messages a new window got, when the program that shows it was started by a program the foreground one (a window's, or one in a console) started, with keys and clicks in between; and when a dialog owned by another process's window, enabled or disabled by its own process, closes: who enables the owner and when, and which window has the foreground"
kept_as: []
---

# fgpass3081

| Program | Prints | Kept as |
| --- | --- | --- |
| `fgpass3081.c`, built twice (`fgpass3081.exe` for the console subsystem, `fgpass3081w.exe` for the window one), 64-bit, run by `fgpass3081.yml` on branch `ci-3081`, Windows Server 2025 and 2022 in a matrix | `out\fgpass3081.txt`: per case its name, then per step what was done, `fg=` the foreground window and `[...]` the probe's visible windows from the top; in the dialog cases what S was told (`S:`). `out\fgpass3081-b.txt`: per case what the started programs saw: the messages M got and whether it is the thread's active window, has the focus, is the foreground window; in the dialog cases whether the owner is enabled as the dialog is activated and destroyed | inline, in `crates/otw-win32-core/src/win32/user/started_chain_tests.rs`, `user/refused_front_tests.rs` and `user/handed_owner_tests.rs` |

P is the probe, S its window; X is another program's window, clicked
before S; C is a console program in a console of its own. B is a window
program with no window until it is asked for M. The user's keys and clicks
are SendInput. The foreground lock timeout is the runner's: 0x7FFFFFFF on
Server 2025, 200000 on Server 2022.

Runs: 52775558965 (25 cases) and 52777292173 (28: the clicks on a refused
M), 2026-12-30; the same on both systems but for the timeout, and the
second run repeats the first.

## The right to take the foreground (#3081)

- It does not come from the parent. M takes the foreground when the
  foreground program started B (`w-child`), when what it started did, that
  one ended or not (`w-grandchild`, `w-grandchild-ended`), one further down
  (`w-great-ended`), and 12 seconds later (`w-grandchild-late`); the same
  from a console (`c-child`, `c-grandchild`, `c-grandchild-ended`,
  `c-great-ended`).
- It ends with the user's next key or click after B started: a key in the
  window or console that still has the foreground (`w-child-key`,
  `w-grandchild-key-after`, `c-grandchild-key-after`), a click on X
  (`w-child-click-x`, `w-grandchild-click-x`, `c-child-click-x`,
  `c-grandchild-click-x`).
- A program started after that key has it again, whoever started it, a
  program that itself lost it too (`w-key-then-child`,
  `w-grandchild-key-between`, `c-grandchild-key-between`: the key came
  after A started and before A started B). With confg2552's
  `started-behind-x` this reads: a process started since the user's last
  key or click may take the foreground.
- A window refused the foreground lies right under the foreground window
  (`[ S M1 X ]`, `[ X M2 CONSOLE ]`), not on top. It is its thread's active
  window and has its focus all the same, and is told so, but its frame is
  told to look inactive: WM_ACTIVATEAPP 1, WM_NCACTIVATE 0, WM_ACTIVATE 1,
  WM_SETFOCUS (a window that takes it: WM_NCACTIVATE 1).
- The user clicks such a window (`w-child-key-click`,
  `w-child-click-x-click`): it has the foreground and is told only
  WM_NCACTIVATE 1. Clicked away from and clicked again
  (`w-child-click-x-click-s`), it is told all of it: WM_NCACTIVATE 0,
  WM_ACTIVATE 0, WM_ACTIVATEAPP 0, WM_KILLFOCUS, then WM_ACTIVATEAPP 1,
  WM_NCACTIVATE 1, WM_ACTIVATE 2, WM_SETFOCUS.

Not measured: an elevation question in between (the runner has none to
answer); SetForegroundWindow by a refused program.

## A dialog owned by another process's window (#3080)

B, which P started, shows a MessageBox, a DialogBox or an Open dialog
(GetOpenFileName) owned by S; Esc closes it.

- S enabled (`dlg-msgbox`, `dlg-box`, `dlg-file`): the dialog disables it
  before it is activated (S: WM_ENABLE 0, then WM_NCACTIVATE 0,
  WM_ACTIVATE 0), and enables it again while it is still on show (S:
  WM_ENABLE 1 with the dialog visible), before it is hidden and destroyed;
  then S is told WM_NCACTIVATE 1, WM_ACTIVATE 1, WM_SETFOCUS and has the
  foreground.
- S disabled by P itself before (`pre-msgbox`, `pre-box`, `pre-file`): the
  dialog leaves it disabled, and it is disabled still when the dialog is
  destroyed and returns. S is activated all the same: WM_NCACTIVATE 1,
  WM_ACTIVATE 1, WM_SETFOCUS with S disabled, and S is the foreground
  window, not X. P enabling it then changes nothing, and
  SetForegroundWindow(S) returns 1.

Not measured: a disabled owner that was not the window active last before
the dialog.

## OTW

`foreground::Kernel::process_started` and `Foreground::from_console` (what
a program that may take the foreground by having been started starts may
too, until the user's next key or click; what a window program started
from a console starts comes from that console), `Foreground::kept` (the
answer to a dialog of OTW's own shell over the program is no input to the
program), `user::show` and `zorder::refused_under_foreground` (the refused
window's frame and place), `user::owner_can_take_activation` and
`foreground::HAND_ON_OWNER` (the disabled owner). It differs on purpose
where confg2552 and launchfg2516 say so (a program started by one that
may not take the foreground itself stays behind), and in `w-child-key`: a
child of the foreground process may take the foreground whatever the user
typed since.
