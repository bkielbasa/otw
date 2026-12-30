---
program: lastpopup3027.c
issues: [3027]
prints: "GetLastActivePopup, and the window in front after SwitchToThisWindow, SetForegroundWindow and Alt+Tab to a window with owned popups (modal, nested, modeless, hidden, disabled, of another thread or process, minimized)"
kept_as:
  - crates/otw-win32-core/src/win32/user/testdata/lastpopup3027-windows.txt
---

# lastpopup3027

| Program | Prints | Kept as |
| --- | --- | --- |
| `lastpopup3027.c` (`cl /nologo /W3 /MT lastpopup3027.c user32.lib`, x64) | per case: a `glap` line, then per way of switching a line with the foreground window, the windows' enabled, visible and iconic states and GetLastActivePopup after | `crates/otw-win32-core/src/win32/user/testdata/lastpopup3027-windows.txt` |

M is unowned; D and E are owned by M, or E by D. A second process takes
the foreground and switches to M.

Run: 52712883675, 2026-12-30, Windows Server 2022 and 2025; branch
`ci-3027` (deleted), workflow `lastpopup3027.yml`. The two differ only in
`min-modeless alttab`, which is not kept.

What it showed:

- GetLastActivePopup(M) names the window of M's group active last: owned
  windows of owned windows, of other threads and of other processes
  count; a hidden or disabled one stays named; one never activated is not.
- SetForegroundWindow(M) and SwitchToThisWindow(M, ...) activate M itself,
  disabled or not. Choosing the popup is the caller's work.
- Alt+Tab goes to the last active popup when it is on show and enabled,
  else to M.
- A minimized M's popups are hidden with it.

Not settled: where Alt+Tab goes when the last active popup is hidden, or M
is minimized (the window used last was then another program's, the
console's, so Alt+Tab went there). The runner has `Shell_TrayWnd`, but the
taskbar's buttons and Win+number were not driven.

Traps: a tap of Alt sent to the probe's own window opens its menu loop and
the run never ends (the first two runs); SystemParametersInfo with
SPIF_SENDCHANGE was taken out with it.
