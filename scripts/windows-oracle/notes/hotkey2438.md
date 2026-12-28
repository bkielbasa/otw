---
program: hotkey2438.c
issues: [2438]
prints: "RegisterHotKey and UnregisterHotKey's answers (a combination taken, the same window and id again, another thread's or process's window, no window, modifiers and keys that are none, any id, the system's and the shell's combinations, the logo key with every letter, digit and function key), and what two processes get when the keys are typed by SendInput: WM_HOTKEY's window, wParam and lParam, the key messages the foreground window still gets, GetQueueStatus and MsgWaitForMultipleObjects for QS_HOTKEY, PeekMessage's PM_QS_* kinds, a held key with and without MOD_NOREPEAT, a low-level keyboard hook that passes or swallows the key, hot keys after their window, thread or process ended, Print Screen registered and not (the clipboard's bitmap)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/hotkey2438-windows.txt
---

# hotkey2438: `hotkey2438.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `hotkey2438.c` (`cl /MT hotkey2438.c user32.lib`), 64-bit, run by `hotkey2438.yml` on branch `ci-2438`, Windows Server 2025 and 2022 in a matrix | Process A has one visible top-level window, the foreground one, and types every key with SendInput (one call a key). Process B (the program started with `child`) has a hidden window, a thread hot key, and a second thread with a window and hot keys of its own; the two take turns through two events. `reg` and `unreg` lines: the call and its answer with GetLastError. `type`: the keys typed. `A got` / `B got`: each key, character, WM_HOTKEY and WM_APP+1 message the process's loop takes, in GetMessage's order. `A queue` / `B queue`: MsgWaitForMultipleObjects (timeout 0) for QS_POSTMESSAGE and for QS_HOTKEY, then GetQueueStatus(QS_ALLINPUT), before a message is taken. `LL`: a WH_KEYBOARD_LL hook of A's thread. `clipboard bitmap`: IsClipboardFormatAvailable(CF_BITMAP) after the clipboard was emptied and Print Screen typed. | `crates/otw-win32-core/src/win32/testdata/hotkey2438-windows.txt`: Server 2022's lines, whole sections, all but the list of logo key combinations and the Print Screen sections that repeat the ones kept |

Runs 52307313893 and 52308563644 (2026-12-28), branch `ci-2438`. The
second is the one kept: it registers MOD_NOREPEAT after unregistering the
id (the first run's call failed with 1409 and measured nothing), looks at
B's queue right after it took a hot key, and types Print Screen last.
Server 2025 and 2022 gave the same lines but for: the logo key
combinations the shell had taken; one GetQueueStatus that showed QS_TIMER
too; and Print Screen, which on Server 2025 opens a screenshot tool that
takes the foreground (its Print Screen sections are not used).

What it settled (#2438):

* A combination (modifiers and key) is one registration's in the whole
  session. A second RegisterHotKey of it fails with
  ERROR_HOTKEY_ALREADY_REGISTERED (1409): from another process, another
  thread, the same thread under another id or window, and under the same
  window and id as well. MOD_NOREPEAT is no part of it.
* A second combination under a window and id that has one is kept beside
  the first (both taken); one UnregisterHotKey of the window and id
  removes both, a second one fails with ERROR_HOTKEY_NOT_REGISTERED
  (1419). So does UnregisterHotKey from another thread of the process
  (of the window's hot key, of the first thread's own) and of another
  process's window.
* RegisterHotKey for a window of another thread of the process, or of
  another process: ERROR_WINDOW_OF_OTHER_THREAD (1408). A handle that is
  no window: ERROR_INVALID_WINDOW_HANDLE (1400), from UnregisterHotKey
  too.
* Modifiers: any of MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
  MOD_NOREPEAT (0x4000), none, or MOD_NOREPEAT alone; another bit (0x10,
  0x20, 0x8000, 0x10000) is ERROR_INVALID_FLAGS (1004). Any key number
  registers: 0, 0xFF, 0x151, 0x1234 (0x151 and 0x51 are two
  combinations), Shift, Ctrl, Alt, the logo key.
* Any id registers: 0, 0xBFFF, 0xC000, 0xFFFF, 0x10000, 0x12345,
  0x7FFFFFFF, -1, -2, -3. WM_HOTKEY's wParam is the id, a negative one
  sign-extended to the pointer's size; lParam is the key in the high
  word and the modifiers in the low one, without MOD_NOREPEAT.
* The key going down with exactly the registered modifiers held posts
  the message: to the window, or with hwnd NULL to the thread that
  registered with no window. The left or the right Ctrl and Alt alike;
  with Shift held too, or without Alt, it is not the hot key and the
  window gets WM_KEYDOWN as ever.
* Nobody gets the key's WM_KEYDOWN. The foreground window (of the
  registering process or another) gets the modifiers' messages and the
  key's WM_KEYUP.
* Each further key-down of a held key is the hot key again (four
  key-downs, four WM_HOTKEY). With MOD_NOREPEAT only the first after the
  key was up is; the repeats post nothing and reach nobody.
* WM_HOTKEY is among the posted messages, in the order they were posted
  (a message posted before the key was typed comes before it, one posted
  after comes after), before the key messages. GetQueueStatus shows it as
  QS_HOTKEY | QS_POSTMESSAGE (0x0088); MsgWaitForMultipleObjects wakes
  for either; PeekMessage takes it with PM_QS_POSTMESSAGE, not with
  PM_QS_INPUT, PM_QS_SENDMESSAGE or PM_QS_PAINT; a thread's own one is
  found with the window -1, a window's with the window. A thread asleep
  in GetMessage, or in MsgWaitForMultipleObjects for QS_HOTKEY, wakes.
* Seen and not asked for: right after GetMessage took the hot key, a
  MsgWaitForMultipleObjects for QS_HOTKEY with no timeout answered 0
  once more, though GetQueueStatus said nothing waits; after that
  GetQueueStatus it timed out.
* A WH_KEYBOARD_LL hook gets the key (and every other one) before it is
  a hot key; when the hook swallows the key there is no WM_HOTKEY (and no
  key message).
* The hot keys of a destroyed window are gone (its combination can be
  registered again), a thread's own stay; an ended thread's are gone, its
  window's too; an ended process's are gone.
* Print Screen and Alt+Print Screen register, under IDHOT_SNAPDESKTOP
  (-2), IDHOT_SNAPWINDOW (-1) or any id. Unregistered, the system puts a
  bitmap on the clipboard and the window gets only the key's WM_KEYUP
  (WM_SYSKEYUP with Alt). Registered, the window gets WM_HOTKEY (and the
  same key-ups) and there is no bitmap, whether the procedure answers
  WM_HOTKEY or hands it to DefWindowProc; DefWindowProc called by hand
  with WM_HOTKEY and either id puts none there either.
* Taken already (1409), on both versions: Ctrl+Alt+Del, Alt+Tab,
  Alt+Shift+Tab, Ctrl+Alt+Tab, Ctrl+Esc, Ctrl+Shift+Esc, Alt+F4, F12.
  Free: Alt+Esc, Alt+Space, Print Screen, Alt+Print Screen, F10,
  Shift+F10, Ctrl+Tab, the logo key alone, the menu key, a volume and a
  media key, Num Lock, Caps Lock.
* The logo key (explorer running: Shell_TrayWnd was there): most letters
  and every digit alone are taken, fewer with Shift, Ctrl or Alt, and
  which ones differs between Server 2022 and 2025 (Win+G, Win+N and
  Win+F11 are taken on 2025 only; Win+J on 2022 only). A free one
  (Win+F9) registered and typed: WM_HOTKEY with MOD_WIN in lParam; the
  window got the logo key's WM_KEYDOWN, F9's WM_KEYUP and the logo key's
  WM_KEYUP, and kept the foreground.

Replayed by `crates/otw-win32-core/src/win32/hotkey_tests.rs` (the two
processes a 64-bit and a 32-bit one, each way round) and, for a thread
asleep in GetMessage or MsgWaitForMultipleObjects, by
`sync/process_wake_tests.rs`. The two waits of a `queue` line are
replayed since #2497 ([mwmo2497](mwmo2497.md)). OTW is not held to the
wait "seen and not asked for" (mwmo2497 could not repeat it), to the
`LL` and `clipboard` lines, nor to the key messages of Print Screen and the logo key (the tests say what they leave out). The
combinations OTW refuses as taken are its own shell's, not explorer's
(`hotkey::shell_owns`).
