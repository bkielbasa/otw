---
program: sendmsg.c
issues: [1812]
prints: "which window becomes active and the foreground one when the foreground window is destroyed, hidden, minimized or its process ends (#1812): one line per case, the Z order and the order windows were active in, then the foreground, active and focus windows and the activation messages the probe's windows got"
kept_as: []
---

# sendmsg round 1812: `sendmsg.exe after`

| Program | Prints | Kept as |
| --- | --- | --- |
| `sendmsg.c` (`cl /nologo /W3 sendmsg.c user32.lib`, x64), run as `sendmsg.exe after`; it starts itself as `sendmsg.exe after-b N OWNER` for another process's windows (B1, B2, B1 owned by OWNER) or none (N 0) | one line per case: `setup fg=` the foreground window before, the case's name, `[...]` the Z order from the top (`*` the foreground window) and the order windows were activated in, what was done to the top window, then `fg=`, `active=`, `focus=` and the activation messages (WM_NCACTIVATE, WM_ACTIVATE with the other window, WM_ACTIVATEAPP, WM_SETFOCUS, WM_KILLFOCUS) the probe's windows got, in order | inline, in `crates/otw-win32-core/src/win32/user/activation_tests.rs` and `foreground.rs`' tests |

Runs: 51478723014 (the first cases) and 51479369625 (the `history-*`
cases added), 2026-12-24, Windows Server 2022 and 2025, the same; a
workflow of its own on branch `ci-1812` (deleted). The probe sets the
foreground lock timeout to 0 for the run and back.

What it showed:

- Destroyed or hidden (or its process ending without destroying its
  windows): the next active and foreground window is the one active last
  before it that still can be: on show, enabled, not minimized, a tool
  window too; of whichever process. Neither the Z order nor an owned
  popup's owner decides: Z order B1 A1 A2 with A1, A2, B1 activated in
  that order gives A2; a popup P owned by A1, active after A1 and A2,
  gives A2. Windows never activated (shown with SW_SHOWNOACTIVATE) are
  passed over even when right below: the runner's console window, active
  before the probe, got it then.
- Minimized: the next in Z order that can be activated, never-activated
  ones too, an owned window's owner first.
- The window that gets it in another process: WM_ACTIVATEAPP 1 to each of
  that thread's top-level windows, WM_NCACTIVATE 1, WM_ACTIVATE 1 with 0
  as the other window, WM_SETFOCUS to the window itself (DefWindowProc):
  the focus a child had before is not given back to it (a dialog's
  procedure does that itself).
- A process without a window started and ended while A1 (its focus in a
  child) had the foreground: nothing; A1 keeps the foreground, the
  focus stays in the child. (User Account Control's prompt cannot be
  driven on the runner; OTW treats its end as this case.)

OTW: `foreground::next_after` and `Kernel::hand_on` (the order windows had
the foreground in, `Foreground::recent`), `user::activate_next`;
`Shell::has_focus` leaves the program in use active under the User
Account Control screen.
