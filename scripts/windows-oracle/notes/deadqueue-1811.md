---
program: deadqueue.c
issues: [1811]
prints: "the characters keys give with Ctrl, Ctrl+Shift, Ctrl+Alt, Ctrl+Alt+Shift and Alt in each layout OTW has (ToUnicodeEx), and the WM_CHAR/WM_SYSCHAR TranslateMessage makes of SendInput's Ctrl+digit, Ctrl+letter, Ctrl+[ \\ ] and others on the US layout (#1811)"
kept_as: []
---

# deadqueue round 1811: `deadqueue.exe ctrl`

| Program | Prints | Kept as |
| --- | --- | --- |
| `deadqueue.c` (`cl /nologo /W3 deadqueue.c user32.lib`, x64), run as `deadqueue.exe ctrl` | one line per layout and modifiers: `vk=chars` for every virtual key ToUnicodeEx (flag 4) gives anything for (`'`: a dead key); then `input KEYS:` and the WM_CHAR, WM_SYSCHAR, WM_DEADCHAR a window got for each SendInput key press | inline: the table in `crates/otw-win32-core/src/win32/kbdlayout/ctrl.rs`, its tests, `kbdapi.rs`' and `baremetal/src/keymap.rs`' tests |

Runs: 51478723014 (US, German, French, Polish) and 51479369625 (the 18
layouts OTW has), 2026-12-24, Windows Server 2022 and 2025, the same;
branch `ci-1812` (deleted).

What it showed:

- With Ctrl (no Alt) a letter's virtual key gives its control character
  0x01-0x1A in every layout, with Shift too; Backspace 0x7F, Enter 0x0A,
  Esc 0x1B, Space 0x20 and VK_CANCEL 0x03 with Ctrl alone (not with
  Ctrl+Shift); digits, Tab, the keypad and the function keys nothing.
  TranslateMessage agrees: Ctrl+1, Ctrl+2, Ctrl+6, Ctrl+0, Ctrl+- and
  Ctrl+Tab post no WM_CHAR.
- A few keys per layout give 0x00 or 0x1B-0x1F (US: [ \ ] and VK_OEM_102
  with Ctrl; 2, 6, - with Ctrl+Shift; French: Ctrl+0 is 0x00, Ctrl+Shift
  with 5 6 8 9 gives 0x1B 0x1F 0x1C 0x1E): `kbdlayout::ctrl_char`'s table.
- Ctrl+Alt: the AltGr level in a layout with AltGr, nothing in one
  without (US).
- Alt alone: what the key gives alone (as WM_SYSCHAR), but nothing for
  the keypad's digits.
