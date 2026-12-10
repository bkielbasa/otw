---
title: "Data that only passes through: a 64-bit program's pointers in a 32-bit subsystem, and the dialog procedure that moved to offset 8"
date: 2026-12-10
issue: [282, 283]
tags: [memory, user32, emulation, testing]
description: "Code above 4 GiB can be called through a low thunk; data cannot. How OTW gives a 64-bit program its own pointers back whole (thread parameters, enumeration lParams, message parameters, window user data) without widening its 32-bit subsystem, and why SetWindowLongPtr(DWLP_DLGPROC) wrote the wrong slot."
---

OTW runs 64-bit Windows programs on a Win32 subsystem whose values are
32 bits wide. A layer in front of it (`x64::call`) translates the
program's structures and narrows each plain argument to its low half.
[#280](2026-12-10-a-low-jump-to-a-high-callback.md) dealt with the code
addresses among those arguments: one above 4 GiB becomes a 16-byte low
thunk that jumps to the whole address. This post is about the rest:
*data* the program hands over only to get it back.

## What passes through

Much of what a program gives USER32 and KERNEL32 is never looked at by
them. It is kept, or carried along, and handed back to the program's own
code later:

| The program passes | It comes back as |
|---|---|
| `CreateThread`'s `lpParameter` | the thread routine's argument |
| `EnumWindows(proc, lParam)`, `EnumFontFamiliesEx`, `EnumDisplayMonitors`, `EnumResourceNames` | the callback's `lParam` |
| `SetWindowSubclass(.., uIdSubclass, dwRefData)` | the subclass procedure's last two arguments |
| `SetWindowLongPtr(GWLP_USERDATA)`, extra bytes, `SetProp` | `GetWindowLongPtr`, `GetProp` |
| `CreateWindowEx(.., lpParam)`, `CreateDialogParam(.., dwInitParam)` | `CREATESTRUCT.lpCreateParams`, `WM_INITDIALOG`'s `lParam` |
| `SendMessage`/`PostMessage`/`CallWindowProc` wParam and lParam | the window procedure's wParam and lParam |
| a window procedure's `LRESULT` | `SendMessage`'s result |
| `RegisterServiceCtrlHandlerEx`'s context | the handler's `lpContext` |

Each went through `value as u32` and was stored as a `u32`. A pointer
below 4 GiB survives that, and most of a 64-bit process lives there in
OTW. A pointer into one of the program's reservations above 4 GiB does
not: its low half is another address. #271 showed why it mostly worked
anyway (OTW mirrors the first 64 MiB of such a reservation low, so the
cut pointer reads the same bytes) and where it stops working: past the
mirror, or as soon as the program compares the pointer it got with the
one it gave.

A thunk is no answer for data: the program dereferences it, so it must
be the real address.

## Widen the subsystem, or remember the upper halves

The obvious fix is to make every one of those fields `u64`: the
message queue's entries, every `wparam: u32` and `lparam: u32` down the
message path, `call_wndproc`, the dialog manager, the hook chain. That
is most of a 9,000-line `user.rs`, shared with every 32-bit program,
for values that almost never need it.

The values have one thing in common: the subsystem does not compute
with them. It receives a value and later hands back the same value. So
the upper half only has to travel *beside* the low half, from where it
leaves the program to where it returns to it. OTW keeps three things,
per process, in `x64::WideData`:

- **the whole arguments of the call in progress**, but only for a call
  with an argument that does not fit 32 bits (for every other call, the
  list stays empty);
- **messages in flight**: posted, or sent to another thread, with a
  wide wParam or lParam;
- **a whole result**: a value the subsystem returns whole, beside the
  low half its function returns.

Where the subsystem keeps a pass-through value, it asks for the whole
one (`x64::whole(ctx, narrow)`: the argument whose low half is `narrow`)
and keeps that as a `u64`: thread starts, subclass entries, the service
handler, window user data. Where it calls back, it calls with 64-bit
arguments (`call_guest_wide`), which on a 32-bit program's CPU are
pushed as their low halves, as before.

## Messages: three numbers side by side

The message path needed no new parameters. When the subsystem is about
to call a 64-bit window procedure with `(hwnd, msg, wParam, lParam)`,
it looks for the message in the call in progress: a call that relays
a message (`SendMessage(hwnd, msg, w, l)`, `CallWindowProc(proc, hwnd,
msg, w, l)`, `DefSubclassProc`, `CallNextHookEx`) has the message number,
wParam and lParam as three consecutive arguments. If the low halves
match, the procedure gets the whole ones.

```mermaid
sequenceDiagram
    participant P as 64-bit program
    participant X as x64::call
    participant S as subsystem (32-bit)
    participant W as window procedure
    P->>X: SendMessageW(hwnd, WM_USER, 0x1_0000_0011, 0x2_0000_0022)
    X->>X: an argument does not fit: keep the call's arguments
    X->>S: SendMessageA(hwnd, 0x400, 0x11, 0x22)
    S->>X: call_proc(proc, hwnd, 0x400, 0x11, 0x22)
    X->>X: 0x400, 0x11, 0x22 side by side in the call: the whole values
    X->>W: (hwnd, 0x400, 0x1_0000_0011, 0x2_0000_0022)
    W-->>X: RAX = 0x1_0000_0042
    X->>X: give_back: keep (0x42, 0x1_0000_0042)
    X-->>S: 0x42
    S-->>X: 0x42
    X-->>P: 0x1_0000_0042
```

A posted message leaves the call that posted it, so it goes into the
in-flight list instead. When `GetMessage` or `PeekMessage` fills the
program's `MSG` with it, the whole wParam and lParam are written back
into the 8-byte fields; when the program then calls
`DispatchMessage(&msg)`, the `MSG` it passes holds them whole, and the
dispatch is treated like a call that relays them. A message sent to
another thread's window is found in the same list by the receiving
thread. The list is bounded (64 entries): a message never retrieved is
forgotten eventually.

The `LRESULT` goes the other way. The procedure's whole `RAX` is noted
beside its low half; when the subsystem's function returns that same
low half to `x64::call`, the program gets the whole value. A result
that the usual sign extension restores (-1) is not noted at all.

### What it costs

`x64::call` runs for every API call a 64-bit program makes; the message
path runs for every message VLC and Firefox handle. For the usual call
with nothing above 4 GiB, the cost is a scan of the arguments and a
check that two lists are empty: no lookup, no allocation. A 32-bit
program never fills any of it.

## The dialog procedure at offset 8 (#282)

`SetWindowLongPtrW` and `GetWindowLongPtrW` were aliases of their
32-bit forms. For a negative index (`GWLP_WNDPROC`, `GWLP_USERDATA`)
that was only a matter of width. For a positive one, the index is a
byte offset into the window's extra bytes, and the 32-bit form reads and
writes 4 bytes there. A 64-bit program that keeps `this` in its
window's extra bytes (`cbWndExtra = sizeof(void*)`,
`SetWindowLongPtrW(hwnd, 0, this)`, a very common pattern) got the low
half back.

Dialogs had it worse. Their extra bytes hold three pointer-sized slots,
and on x64 they move:

```
                 32-bit   64-bit
DWLP_MSGRESULT     0        0   (LRESULT)
DWLP_DLGPROC       4        8   (DLGPROC)
DWLP_USER          8       16   (LONG_PTR)
```

OTW recognised only offset 4 as the dialog procedure. A 64-bit program
that replaced its dialog's procedure with
`SetWindowLongPtrW(dlg, DWLP_DLGPROC, proc)` wrote four bytes at 8, and
the dialog kept calling its old procedure. Worse, a 64-bit program's
`SetWindowLongW(dlg, 4, ...)` (half of `DWLP_MSGRESULT`) would have
replaced it.

The `*Ptr` forms now have a 64-bit form of their own for these indices:
8 bytes at a positive offset, `GWLP_USERDATA` kept whole, and on a
dialog `DWLP_DLGPROC` at 8 is the procedure, a code address kept like
`GWLP_WNDPROC` (a thunk above 4 GiB) and given back as the program set
it. A 64-bit dialog gets the 48 extra bytes of `DLGWINDOWEXTRA` on
Win64, and `DWLP_MSGRESULT` is read and written as a whole `LRESULT`.

## Tests

Each family has a unit test whose value is `0x1_0000_0042` (its low
half, `0x42`, a value of its own), a wParam of `0x1_0000_0011` and an
lParam of `0x2_0000_0022`: extra bytes and user data through both `Ptr`
forms (and the plain `SetWindowLongW` still 4 bytes); a dialog's
procedure, user slot and message result at their x64 offsets; a message
sent and handed on with `CallWindowProcW`, its result coming back
whole; a message posted, peeked, retrieved and dispatched;
`EnumWindows`, `EnumDisplayMonitors` and `EnumFontFamiliesExW`;
`CreateThread` and `_beginthreadex`; a subclass's id, reference data and
messages; window properties; `lpCreateParams` in `WM_CREATE` and the
`WM_INITDIALOG` parameter of `CreateDialogIndirectParamW`; a hook handed
on with `CallNextHookEx`; and the service handler's context. A 32-bit
program's values go through as they did, and leave nothing behind.

## What it teaches

- **Look at what the value is for, not what type it has.** A pointer the
  system only carries does not need a 64-bit system; it needs its upper
  half not to be dropped on the way.
- **The argument list is already a record of the message.** Relaying
  functions put the message, wParam and lParam side by side; matching
  three numbers there is cheaper and safer than widening the queue.
- **Offsets are part of the ABI.** `DWLP_DLGPROC` is not "4", it is
  `sizeof(LRESULT)`. A constant that was right for one pointer size was
  silently wrong for the other, and nothing failed: the dialog just
  kept its old procedure.
