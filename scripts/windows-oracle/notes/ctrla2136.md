---
program: ctrla2136.c
issues: [2136]
prints: "Ctrl+A in a single-line edit, a multiline edit and a combo box's edit (WM_CHAR 0x01 with Ctrl up and down, WM_KEYDOWN 'A' with Ctrl down, Ctrl then A in one SendInput, as keybd_event calls, through IsDialogMessage), Shift then A and Alt then F in one SendInput: each key and character message the edit got with GetKeyState of Ctrl, Shift and Alt, then EM_GETSEL and the text; with a comctl32 6 manifest and without"
kept_as:
  - crates/otw-win32-controls/src/win32/controls/testdata/ctrla2136-windows.txt
  - crates/otw-win32-controls/src/win32/controls/testdata/ctrla2136v5-windows.txt
---

# ctrla2136: `ctrla2136.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `ctrla2136.c` (`cl /nologo /W3 /MT ctrla2136.c user32.lib`, a common controls 6 manifest; again with `/DNOMANIFEST`; x64; workflow `ctrla2136.yml` on the throwaway branch `ci-2136`, `windows-2025` and `windows-2022`; no arguments) | per edit and round: the key and character messages the subclassed edit got (`  NAME msg=... w=... l=... ctrl= shift= alt=`, GetKeyState's down bits as it got each), printed before the round's `ROUND NAME sel=S,E text="..."` line | `crates/otw-win32-core/src/win32/controls/testdata/ctrla2136-windows.txt` (comctl32 6) and `ctrla2136v5-windows.txt` (no manifest), both the Server 2025 run's; replayed by `controls/ctrla2136_tests.rs` |

Run 51767539770 (2026-12-25, Windows Server 2025 and 2022, branch
`ci-2136`, deleted). Both versions printed the same.

What it showed:

- comctl32 6's edit (single-line, multiline and a CBS_DROPDOWN combo
  box's alike) selects all on WM_CHAR 0x01, whether the thread's key
  state has Ctrl down or up; WM_KEYDOWN 'A' with Ctrl down and no
  character selects nothing. user32's edit (no manifest) selects nothing
  on either, nor on a real Ctrl+A.
- Ctrl down, A down, A up, Ctrl up in one SendInput (and as four
  keybd_event calls with nothing taken between, and pumped through
  IsDialogMessage): the edit gets WM_KEYDOWN Ctrl, WM_KEYDOWN 'A' with
  GetKeyState(VK_CONTROL) down, TranslateMessage's WM_CHAR 0x01, WM_KEYUP
  'A' with Ctrl still down, WM_KEYUP Ctrl with it up. The key state
  follows each message as it is taken, and the character is made of it.
- Shift then A in one SendInput: WM_CHAR 'A' (0x41), the text "Ahello
  world". Alt then F: WM_SYSKEYDOWN Alt and F, WM_SYSCHAR 'f' (0x66),
  WM_SYSKEYUP F, Alt's own release WM_KEYUP.
- SendInput's keys without a scan code have none in their lParam
  (0x00000001); keybd_event's have the one given.
