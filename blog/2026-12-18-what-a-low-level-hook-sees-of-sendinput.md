---
title: "What a low-level keyboard hook really sees of SendInput: an unfilled scan code, a Shift that will not turn right, and two key states that disagree"
date: 2026-12-18
issue: [840, 848]
tags: [input, user32, testing]
description: "Measured on Windows Server 2025: KBDLLHOOKSTRUCT's scanCode and LLKHF_EXTENDED are whatever the caller of SendInput gave, VK_SHIFT with KEYEVENTF_EXTENDEDKEY stays the left Shift, and GetKeyState and GetAsyncKeyState can name different sides for the same key."
---

Key remappers, macro tools and input-method helpers all do the same two
things: they watch the keyboard with a `WH_KEYBOARD_LL` hook, and they type
with `SendInput`. Their own typing comes back through their own hook, so
they must recognise it, and many do it by the fields of `KBDLLHOOKSTRUCT`:
`LLKHF_INJECTED`, `dwExtraInfo`, and often the scan code and the extended
flag. What those two fields hold for an injected key is not written down
anywhere precise. The documentation of `KEYBDINPUT` says what the fields
*mean*; it does not say what the hook, the window and the two key-state
functions get when the fields disagree with each other, or are simply left
zero, which is what most callers do.

An implementation of user32 has to pick an answer. Ours had picked from
memory: the hook got the scan code the layout has for the virtual key, and
`LLKHF_EXTENDED` for the keys of the extended set. That is tidy, and it is
not what Windows does.

## Measuring instead of remembering

GitHub's `windows-latest` runners run their jobs in an interactive session,
and `SendInput` works there. So the measurement is a small program that
drives itself: a window with the focus, a `WH_KEYBOARD_LL` hook on a second
thread, and a table of 61 `KEYBDINPUT`s, each typed down and then up. For
each it prints the hook's `wParam` and structure, the window's key message,
and for Shift, Ctrl and Alt what `GetKeyState` and `GetAsyncKeyState` say
of the key without a side, the left one and the right one while it is down.
A 32-bit and a 64-bit build printed the same 355 lines on Windows Server
2025 (10.0.26100.34034).

```mermaid
sequenceDiagram
    participant P as program (SendInput)
    participant R as raw input thread
    participant H as hook thread (WH_KEYBOARD_LL)
    participant Q as window's queue
    P->>R: KEYBDINPUT { wVk, wScan, dwFlags }
    R->>H: KBDLLHOOKSTRUCT { vkCode = sided key, scanCode = wScan, flags }
    H-->>R: 0 (let it go)
    Note over R: GetAsyncKeyState follows vkCode (the sided key)
    R->>Q: WM_KEYDOWN, wParam = key without a side, lParam = wScan, extended bit
    Note over Q: GetKeyState follows the message's extended bit
```

## What Windows printed

**The scan code is the caller's, even when it is nothing.** `SendInput` of
`VK_A` with `wScan` 0 reaches the hook with `scanCode` 0, and the window
with a `WM_KEYDOWN` whose `lParam` is `0x00000001`: no scan code at all.
Windows does not call `MapVirtualKey` for you. Give it `wScan` 0x55
with `VK_A` and both get 0x55; give it 0x1234 and they get 0x34. A program
that looks its key up by the scan code in `lParam`, as Qt does, sees an
injected key without one unless the injector filled it in.

**`LLKHF_EXTENDED` is `KEYEVENTF_EXTENDEDKEY`, not a property of the key.**
`VK_LEFT` without the flag arrives not extended; `VK_A` with the flag
arrives extended, and its window message has bit 24 set. One exception:
the right Shift is always extended for a hook, with or without the flag,
though its window message never is.

**Which side: three keys, two rules.**

| typed | hook's vkCode | GetAsyncKeyState | GetKeyState |
| --- | --- | --- | --- |
| `VK_CONTROL` | left Ctrl | left | left |
| `VK_CONTROL` + EXTENDEDKEY | right Ctrl | right | right |
| `VK_RCONTROL` (no flag) | right Ctrl, not extended | right | **left** |
| `VK_LCONTROL` + EXTENDEDKEY | left Ctrl, extended | left | **right** |
| `VK_SHIFT` + EXTENDEDKEY | **left** Shift, extended | left | **right** |
| `VK_SHIFT`, wScan 0x36 | right Shift, extended | right | right |
| `VK_LSHIFT`, wScan 0x36 | left Shift | left | left |

`VK_MENU` behaves as `VK_CONTROL` does. The generic Ctrl and Alt become the
right key with the flag; the generic Shift never does, it turns right only
by the right Shift's scan code. A key named with its side keeps it for the
hook and for `GetAsyncKeyState`. But `GetKeyState`, the state of the
thread that took the message, goes by the message's extended bit alone: so
`VK_RCONTROL` sent without the flag is the right Ctrl to one function and
the left Ctrl to the other, at the same moment, in the same program.

**The hook's message for Alt is not the window's.** Alt going down is
`WM_SYSKEYDOWN` for both. Alt coming up is `WM_SYSKEYUP` for the window and
`WM_KEYUP` for the hook, whose `LLKHF_ALTDOWN` is already off.

**`KEYEVENTF_SCANCODE` ignores `wVk` entirely**, takes the low seven bits
of `wScan` (0x9E types `A`, as 0x1E does; the high byte 0xE0 is not an
extended prefix, only the flag is), and a scan code without a key comes
through anyway, as virtual key 0xFF. So does a `KEYBDINPUT` of all zeros:
the hook and the window get a key press with virtual key 0.

## The fix, and the test that keeps it

The event a program injects now carries the scan code and the flag it was
given to the hook as they are, and the side is chosen by the rules in the
table. The measuring program is one of the project's own test programs, so
the same binary runs under the implementation, and the test expects the
lines Windows printed, verbatim; a unit test holds the 61 cases as a table
for the function that turns a `KEYBDINPUT` into an event.

The window message took a second step. Its `lParam` is now built from the
same two things the caller gave, and `GetKeyState`'s side follows the
flag. One detail made that more than a formula: a Shift's message never
has the extended bit, yet `GetKeyState` still says "right" for `VK_SHIFT`
with `KEYEVENTF_EXTENDEDKEY`, and `VK_LSHIFT` with the right Shift's scan
code (0x36) in its `lParam` is still the left one. So the side cannot be
read back from the message: it has to travel beside it in the input queue
and be applied when the message is taken. The test now compares every
line, the `lParam`s and the bold rows included.

## What it teaches

- If you inject keys, fill in `wScan` (`MapVirtualKey(vk, MAPVK_VK_TO_VSC)`)
  and set `KEYEVENTF_EXTENDEDKEY` for the keys that have it. Nothing does
  it for you, and the programs you type into see the difference.
- To type a right Shift, send `VK_RSHIFT`; `VK_SHIFT` with the extended
  flag is a left Shift whose `GetKeyState` says right.
- If you recognise keys in a low-level hook by `LLKHF_EXTENDED` or the scan
  code, remember that for injected keys both are whatever another program
  chose to put there.
- When an API's behaviour for inconsistent input is undocumented, a table
  of cases run on the real thing costs an hour and replaces every guess at
  once. A CI runner with an interactive session is enough of a Windows
  machine for it.
