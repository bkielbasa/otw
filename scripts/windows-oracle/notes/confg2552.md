---
program: confg2552.c
issues: [2552]
prints: "which window is the foreground one after a program started from a console window (by the program in it, a nested one, one that ended) or by a program with a window shows its window, and when the user types or clicks, or the console closes, in between; one line per step"
kept_as: []
---

# confg2552

| Program | Prints | Kept as |
| --- | --- | --- |
| `confg2552.c`, built twice (`confg2552.exe` for the console subsystem, `confg2552w.exe` for the window one), 64-bit, run by `confg2552.yml` on branch `ci-2552`, Windows Server 2025 and 2022 in a matrix | per case its name, then per step what was done and `fg=` the foreground window | inline, in `crates/otw-win32-core/src/win32/user/started_front_tests.rs` |

C is a console program in a console of its own, whose window has the
foreground; B is a window program C starts, M its window; X is another
program's window, active before. The user's keys and clicks are SendInput.
The foreground lock timeout is the runner's: 0x7FFFFFFF on Server 2025,
200000 on Server 2022.

Run 52382654479, 2026-12-28: the same on both systems but for the timeout.
(In the first run, 52382047920, Server 2025 showed the console in Windows
Terminal and Server 2022's console covered X: not used.)

What it showed:

- M takes the foreground from the console (`child`), also when a console
  program C started in its console started B, itself ended or not
  (`nested`, `nested-ended`), and when the console closed and X has the
  foreground meanwhile (`console-gone`).
- A program in the console may itself: C, whose console came up with it
  (`self`), and one C started (`nested-self`).
- Two programs C started may one after the other (`two-before`), the
  second also when it was started with the first one's window in front
  (`two-after`).
- None of them may once the user pressed a key, in the console too, or
  clicked another window, going back to the console or not
  (`key-in-console`, `self-key-in-console`, `click-x`, `key-in-x`,
  `console-gone-key`, `click-x-and-back`, `self-click-x-and-back`).
- A process that only attached to the console may not (`attached`).
- With X clicked before, C itself may not (`self-behind-x`), but M of a B
  started then comes up over X (`started-behind-x`).
- From a program with a window it is the same: M takes the foreground
  (`window-child`), not once the user pressed a key in that window
  (`window-key-in-s`).

OTW: `foreground::Foreground::from_console`. It differs on purpose in
`started-behind-x`: a program a console behind the user's window starts
stays behind. `window-key-in-s` is not done: a child of the foreground
process may take the foreground whatever the user typed since.
