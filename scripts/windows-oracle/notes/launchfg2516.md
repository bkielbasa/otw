---
program: launchfg2516.c
issues: [2516]
prints: "which window is the foreground one after a program the foreground process started (itself or through a launcher that exits or waits) shows a window, takes it away and shows another, and when the user clicks or types in another program meanwhile; one line per step with the Z order"
kept_as: []
---

# launchfg2516

| Program | Prints | Kept as |
| --- | --- | --- |
| `launchfg2516.c` (`cl /MT launchfg2516.c user32.lib`), 64-bit, run by `launchfg2516.yml` on branch `ci-2516`, Windows Server 2025 and 2022 in a matrix | per case its name, then per step what was done, `fg=` the foreground window and `[...]` the probe's visible windows from the top | inline, in `crates/otw-win32-core/src/win32/foreground.rs` and `user/stacking_tests.rs` |

The probe itself (P, window S) plays the shell. X is another process's
window, clicked before S. P starts L, L starts B, waits for it with
WaitForInputIdle and exits (or waits for its end); S is hidden, as a
launcher closes. B shows D, takes it away, then shows M. The user's
clicks and keys are SendInput. The foreground lock timeout is the
runner's: 0x7FFFFFFF on Server 2025, 200000 on Server 2022.

Runs: 52355254673 (the first 17 cases) and 52355844104 (all 25),
2026-12-28; the same on both systems but for the timeout.

What it showed:

- S hidden: X has the foreground. B's first window takes it all the same
  (`s-hidden-only`, `first`), whether L exited or waits
  (`first-l-waits`), but not once the user clicked X or typed in it
  before (`click-x-before-d`, `key-in-x-before-d`: D opens under X).
- D destroyed or hidden: the window active before it has the foreground
  (X, or S when it shows: `first-s-kept`). M then takes it, by ShowWindow
  or SetForegroundWindow (1), 12 s later too (`first-late`).
- That is no matter of having been started: B, whose window the user
  clicked away from and then clicked again, may too (`used-by-user`). It
  is B's own window going while it had the foreground: when D goes
  behind X, M opens under X (`gone-in-background`), and so does another
  window once the user left M for X or S (`twice`, `again-no-input`).
- B may even when the user clicked or typed in X, or clicked S, after D
  went (`click-x-after-d`, `key-in-x-after-d`, `s-clicked-after-d`).
- A process B started may as well, before or after D went, B ended or not
  (`child`, `child-parent-gone`, `child-before-d-goes`), but not once
  the user typed in X after it started (`child-key-in-x-after`).
- A process started long before shows its window under X (`unrelated`).

OTW: `foreground::Foreground::left`. It differs on purpose in one thing:
the user's input for another program, or turning to one, ends B's own
right too, so that no window comes up over the one the user types in.
Not measured: D minimized (OTW gives no right), B ending with D on show,
a grandchild.
