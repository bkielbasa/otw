---
program: altkeys2233.c
issues: [2233]
prints: "What a window without a menu that handles Alt itself sees of Alt, Alt+F, Alt+Shift+F, the right Alt, a repeated Alt, F10, Alt+Down and F typed by SendInput: each key and character message with its lParam, TranslateMessage's answer for it, GetKeyState, GetKeyboardState and GetAsyncKeyState of Alt, its sides and Ctrl, and the key or character message waiting behind each key-down (PeekMessage PM_NOREMOVE); once answering the keys itself, once handing them to DefWindowProc (SC_KEYMENU and its menu loop); first MapVirtualKeyEx of Alt's codes and ToUnicodeEx of F with Alt held"
kept_as:
  - crates/otw-win32-core/src/win32/user/testdata/altkeys2233-windows.txt
---

# altkeys2233: `altkeys2233.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `altkeys2233.c` (`cl /MT altkeys2233.c user32.lib`), 64-bit, run by `altkeys2233.yml` on branch `ci-2233`, Windows Server 2025 and 2022 in a matrix | One top-level window A (WS_OVERLAPPEDWINDOW, no menu), the foreground one. Each sequence's keys are typed by SendInput, one call a key, all before the window takes a message; then the messages are taken. `T:` lines: TranslateMessage's answer for each key and character message. `A:` lines: each key and character message the procedure gets, with GetKeyState (`ks`), GetKeyboardState (`kb`) and GetAsyncKeyState's 0x8000 bit (`as`) of Alt, the left Alt, the right Alt, Ctrl and the left Ctrl, and for a key-down the next key or character message waiting for the window (`next`: PeekMessage WM_KEYFIRST..WM_KEYLAST, PM_NOREMOVE \| PM_NOYIELD, which is how Firefox looks for a key's character). Round `eat`: the procedure answers the key and character messages itself (as Firefox does). Round `def`: it hands them to DefWindowProc and lets SC_KEYMENU run; the menu loop's messages are printed, and an Esc typed 200 ms into the loop (from a timer the loop hands out) leaves it. | `crates/otw-win32-core/src/win32/user/testdata/altkeys2233-windows.txt` (Server 2025's) |

Run 51839884206 (2026-12-25), branch `ci-2233`: Server 2025 and 2022 gave
the same lines but for WM_MENUCHAR's lParam (a menu handle). (Run
51838929567, the first, was cancelled: its Esc was typed after the pump,
which never returns from the menu loop.)

What it settled (#2233):

* TranslateMessage answers nonzero for every WM_KEYDOWN, WM_KEYUP,
  WM_SYSKEYDOWN and WM_SYSKEYUP, whether the key types a character or not
  (Alt, F10, the Down arrow, every key let go), and 0 for a character
  message.
* Alt alone: WM_SYSKEYDOWN VK_MENU 0x20380001 with GetKeyState(VK_MENU)
  and (VK_LMENU) down (their toggle bits flipped), then WM_SYSKEYUP
  0xC0380001 with both up. The right Alt (US layout): 0x21380001 and
  0xC1380001, VK_RMENU down and VK_LMENU not, no Ctrl.
* Alt+F: WM_SYSKEYDOWN 'F' 0x20210001, and behind it (seen by the
  PM_NOREMOVE look inside the key-down) WM_SYSCHAR 'f' with the same
  lParam; with Shift held WM_SYSCHAR 'F'; under the right Alt the same.
  The F let go is WM_SYSKEYUP 0xE0210001, Alt's release after it WM_KEYUP
  0xC0380001. Alt+Down types no character. ToUnicodeEx of F with Alt in
  the key state gives 'f' ('F' with Shift).
* Handed to DefWindowProc: Alt, the right Alt or F10 let go alone is
  WM_SYSCOMMAND SC_KEYMENU with lParam 0; Alt+F's WM_SYSCHAR is
  SC_KEYMENU with lParam 'f' (Alt+Shift+F: 'F'); Alt+Down none.
* SC_KEYMENU in a window without a menu bar starts a menu loop all the
  same: WM_ENTERMENULOOP 0, WM_INITMENU (a menu handle: the window
  menu), then for lParam 0 WM_MENUSELECT 0x20900000 (MF_SYSMENU |
  MF_POPUP, item 0: the window menu selected, not opened) until Esc
  (WM_CAPTURECHANGED, WM_MENUSELECT 0xFFFF0000, WM_EXITMENULOOP; the
  Esc's key-down is the loop's, its WM_KEYUP the window's); for a letter
  WM_MENUCHAR (MF_SYSMENU, the letter) and the loop ends at once.
* Seen and not asked for: Alt's release waiting behind its key-down
  shows the Alt bit set (0xE0380001) to PM_NOREMOVE and clear once taken
  (0xC0380001); Alt going down twice before a message is taken comes as
  one WM_SYSKEYDOWN with repeat count 2 (0x20380002); GetAsyncKeyState
  says every key up in every message (SendInput had let them all go
  before the first was taken).
* MapVirtualKeyEx: scan 0x38 is VK_MENU (type 1) and VK_LMENU (type 3),
  0xE038 VK_RMENU (type 3); VK_LMENU and VK_RMENU are scan 0x38 (type 0),
  VK_RMENU 0xE038 by type 4.

Replayed by `user/altkeys2233_tests.rs`: both rounds, the keys typed by
SendInput, by the keyboard (as the bare-metal desktop hands its keys on)
and by the headless runner's script (which names no character under Alt).
OTW is held to all of it since #2286 and #2287 (`altmenu2286.md` measured
the rest), but for GetAsyncKeyState under the script, whose keys go down
and up as they are delivered.
