---
program: altmenu2286.c
issues: [2286, 2287]
prints: "The menu loop SC_KEYMENU starts in a window without a menu bar (overlapped, without WS_SYSMENU, WS_POPUP, WS_POPUP with WS_SYSMENU, with a bar, with an empty bar), started by Alt, Alt+F, Alt+Space and F10, and what the arrows, Space, Enter, Esc, Tab, Alt, F10, a letter, a click, SetForegroundWindow, ReleaseCapture, SetCapture, WM_CANCELMODE and EndMenu do in it; each key message as PM_NOREMOVE shows it and as taken; which key-downs come as one with a repeat count, and what EDIT and the rich edit controls make of a WM_CHAR with one; GetAsyncKeyState right after SendInput"
kept_as:
  - crates/otw-win32-core/src/win32/user/testdata/altmenu2286-windows.txt
---

# altmenu2286: `altmenu2286.c`

What `altkeys2233.c` left open. Built and run by `altmenu2286.yml`
(`cl /MT altmenu2286.c user32.lib`, 64-bit) on branch `ci-2286`, Windows
Server 2025 and 2022 in a matrix.

| Run | Date | Gave |
| --- | --- | --- |
| 52395966747 | 2026-12-28 | Parts `loop` and `keys` |
| 52396861498 | 2026-12-28 | The same again, and part `more`; kept |

Server 2025 and 2022 gave the same lines but for window handles and the
number of WM_ENTERIDLE.

A title `## KIND START STEPS ANSWER` names the window, the keys typed
first (`A` Alt, `F` Alt+F, `S` Alt+Space, `T` F10), the steps done from a
timer 150 ms apart (a letter each, `step` in the program) and WM_MENUCHAR's
answer (`ffffffff`: DefWindowProc's).

What it settled for the menu loop (#2286):

* It runs in every window with WS_SYSMENU, a caption or not, with an empty
  menu bar too. Without WS_SYSMENU nothing follows WM_SYSCOMMAND
  SC_KEYMENU, not for Alt+Space either: the next keys are the window's.
* Alt or F10 selects the window menu's place (WM_MENUSELECT 0x20900000)
  and opens nothing. Down, Up, Space and Enter open the window menu, its
  first item selected; the place is not told again. Left and Right send
  WM_NEXTMENU and change nothing. Esc closes the window menu, a second one
  the loop. (Restore is told enabled here, 0x2080, and disabled, 0x2083, in
  `ncmouse1600.c`'s round r1664. Most likely the probe itself: it asks
  GetSystemMenu in WM_INITMENU, which makes the window a menu of its own.
  The tests do not compare those two bits.)
* A letter: WM_MENUCHAR inside the loop (MF_SYSMENU, the menu that holds
  the window menu; with a bar 0 and the bar; with the window menu open
  MF_SYSMENU | MF_POPUP and it). With nothing open the loop ends unless
  the answer names the item: MNC_EXECUTE opens the window menu,
  MNC_SELECT selects its place. With the window menu open it goes on.
* Tab ends the loop with nothing open (in the open menu it is a
  WM_MENUCHAR 9), Alt and F10 do always. Alt+F in the loop ends it by the
  Alt, and its F starts the next.
* A click ends it and is then the clicked window's. SetForegroundWindow of
  another window sends WM_CANCELMODE first; the loop ends before
  WM_ACTIVATE 0, or right after it if the window keeps WM_CANCELMODE from
  DefWindowProc. A posted WM_CANCELMODE and EndMenu end it.
* ReleaseCapture and SetCapture answer 0 and change nothing in the loop.

And for the keys (#2287):

* PM_NOREMOVE shows Alt's own release with the context bit (29) set and
  Alt's WM_KEYDOWN under Ctrl with it clear: Alt as the thread has it
  before the message. Taken, they are the other way round. The other keys'
  are the same both ways. (The right Shift pressed under the left one is
  shown with the extended bit, 0x41360001, and taken without; OTW does not
  follow that.)
* The same key going down again (the same scan code, extended flag and,
  for KEYEVENTF_UNICODE, character) while its key-down is the last key
  message and not taken adds 1 to that message's repeat count: also after
  PM_NOREMOVE showed it, and with a pointer move or a posted message
  between. Its one WM_CHAR carries the count. A key-up, another key, the
  other Ctrl or the keypad's Enter between them keeps them apart.
* EDIT types the character of a WM_CHAR as many times as its count (0:
  once) and deletes as many for a Backspace; Delete and the arrows go once
  whatever the count. The rich edit controls go once.
* GetAsyncKeyState follows SendInput at once, whether the messages were
  taken or not: 0x8001, then 0x8000, 0 after the release, 1 after a press
  and release.

Replayed by `user/altmenu2286_tests.rs` (the loop) and
`user/repeats2287_tests.rs` (the keys).
