---
title: "A low jump to a high callback: keeping 64-bit window procedures and thread starts whole in a 32-bit subsystem"
date: 2026-12-10
issue: [280, 271]
tags: [memory, emulation, testing]
description: "OTW's Win32 subsystem keeps window procedures, hooks, timers and thread starts as 32-bit values. Rather than widen all of it, a 64-bit program's code above 4 GiB is handed over as a 16-byte low thunk that jumps to the whole address. Along the way: a rich edit control that read a 64-bit program's callback from the wrong field."
---

OTW runs a 64-bit Windows program on the same Win32 subsystem as a
32-bit one. The subsystem's functions take and keep 32-bit values; a
layer in front of them (`x64::call`) translates a 64-bit program's
structures and arguments. For an argument with no structure behind it,
the translation is one line:

```rust
narrow_args.push(value as u32);
```

That is right for nearly every argument: handles, flags, counts, and
pointers into the 4 GiB where OTW keeps a 64-bit process. It is wrong for
one kind: the address of a function the subsystem will call back later.
A window procedure, a hook, a timer procedure, `CreateThread`'s start, an
`EnumWindows` callback, a service's control handler. #271 fixed the
callbacks OTW calls directly; this is the rest, the ones that pass
through the subsystem's 32-bit plumbing.

## Where the callbacks go

A 64-bit program's code can lie above 4 GiB: an EXE linked at
`0x1_4000_0000` without relocations, or JIT code in a reservation OTW
places high. #271's post explains why cutting such an address to its low
half mostly worked (OTW mirrors those pages low) and when it does not
(code past the 64 MiB mirror, a reservation whose mirror could not be
made, code that compares its own address with its real range).

Following one window procedure through the subsystem shows how far the
32 bits reach:

```mermaid
flowchart LR
    P["RegisterClassExW<br/>lpfnWndProc = 0x1_2345_6780"] --> C["GuestClass.wndproc: u32"]
    C --> W["GuestWindow.wndproc: u32"]
    S["SetWindowLongPtrW<br/>(GWLP_WNDPROC)"] --> W
    W --> U["is_unicode_proc(u32)"]
    W --> D["call_proc(proc_va: u32)"]
    D --> G["call_guest(u32, ..)"]
```

The same holds for hooks (`GuestHook.proc_va`), timers
(`GuestTimer.proc_va`, and the `WM_TIMER` message's `lParam`), thread
starts (`sync.starts`, then every runner's `create_thread(entry: u32)`),
dialog procedures, subclass procedures, and the service handler. Each
value is also *compared*: a class is re-registered with the same
procedure, `RemoveWindowSubclass` finds the subclass by its procedure,
the A/W conversion looks up the procedure's character set.

## Two ways to keep 64 bits

**Widen everything.** Make every one of those fields and parameters a
`u64`, down to `create_thread` on the Unicorn runner, the ARM64 runner
and the bare-metal kernel. Correct, and a change through a dozen files
that are also used by every 32-bit program, for values that are almost
always below 4 GiB.

**Hand the subsystem a low address that means the high one.** A thunk:
16 bytes of code below 4 GiB that jump to the whole address.

```
x64:    FF 25 00 00 00 00      jmp [rip+0]
        80 67 45 23 01 00 00 00   .quad 0x1_2345_6780
ARM64:  50 00 00 58            ldr x16, #8
        00 02 1F D6            br  x16
        80 67 45 23 01 00 00 00   .quad 0x1_2345_6780
```

The subsystem keeps, compares and calls the thunk exactly as it keeps a
32-bit procedure. The jump leaves every argument register and the stack
as they were, so the function runs at its own address with the
arguments the subsystem gave it, and returns straight to the caller. On
ARM64 the thunk uses `x16`, the register the procedure call standard
reserves for veneers between a call and its target.

Windows itself does something close to this: a window procedure of the
other character set is handed out by `GetWindowLongPtr` as a handle that
only `CallWindowProc` understands.

OTW makes one thunk per address, the first time it is seen, 256 to a
page, in memory it allocates `PAGE_EXECUTE_READ` like any other code it
writes for the program. A map from address to thunk makes the second
`SetWindowLongPtr` of the same procedure give the same thunk, so the
comparisons above still hold. A map back from thunk to address lets
`GetWindowLongPtrW(GWLP_WNDPROC)`, `SetWindowLongPtrW`'s previous value
and `GetClassInfoExW` give the program back the address it set, not the
thunk, so a program that checks whether its subclass is still in place
sees its own function.

```mermaid
sequenceDiagram
    participant P as 64-bit program
    participant X as x64::call
    participant S as subsystem (32-bit)
    participant T as thunk 0x3000_0010
    P->>X: SetWindowLongPtrW(hwnd, GWLP_WNDPROC, 0x1_2345_6780)
    X->>X: argument 2 is code above 4 GiB: thunk
    X->>S: SetWindowLongW(hwnd, -4, 0x3000_0010)
    Note over S: window.wndproc = 0x3000_0010
    P->>X: SendMessageW(hwnd, WM_USER, ..)
    X->>S: SendMessageA(..)
    S->>T: call_guest(0x3000_0010, hwnd, msg, w, l)
    T->>P: jmp 0x1_2345_6780
    P-->>S: ret (LRESULT)
    P->>X: GetWindowLongPtrW(hwnd, GWLP_WNDPROC)
    X->>S: GetWindowLongW(hwnd, -4) = 0x3000_0010
    X-->>P: 0x1_2345_6780
```

## Which arguments are code

The narrowing loop does not know what an argument means, so a table
names the code arguments of each function the subsystem implements:
`CallWindowProc`'s first, `SetWindowsHookEx`'s second,
`DialogBoxParam`'s fourth, `SetTimer`'s fourth, `EnumWindows`' first,
`CreateThread`'s third, `RegisterServiceCtrlHandlerEx`'s second, and so
on through the `Enum*` functions of USER, GDI, resources and locales.
`SetWindowLongPtr` counts only with `GWLP_WNDPROC`; `GWLP_USERDATA` is
data.

Code addresses inside structures are read where the subsystem reads the
structure: `WNDCLASS(EX)`'s procedure, a `PROPSHEETPAGE`'s dialog
procedure and callback, a `SERVICE_TABLE_ENTRY`'s `ServiceMain`. The C
runtime's `_beginthreadex`, which already had a 64-bit form, cut its
start address on the way to `CreateThread`; it now makes a thunk too.

A few functions call back at once and are simple enough to get a 64-bit
form of their own instead: `InitOnceExecuteOnce`,
`TrySubmitThreadpoolCallback`, and `CreateThreadpoolWork` with
`SubmitThreadpoolWork`. These pass the context pointer whole too, which a
thunk could not do for them.

## The cost on the hot path

`x64::call` runs for every API call a 64-bit program makes; Firefox and
VLC make millions. The table is a string match, so it is consulted only
when some argument is above 4 GiB:

```rust
let code_args = if args.iter().any(|&value| is_high_code(value)) {
    code_args(x64_name, args)
} else {
    &[]
};
```

For the usual call, that is a scan of a handful of integers. Sign-extended
values such as `INVALID_HANDLE_VALUE` or `HWND_MESSAGE` do not count:
`is_high_code` takes only user-mode addresses between 4 GiB and
`0x8000_0000_0000`. The thunk itself costs one indirect jump per call.

## A callback read from the wrong field

Pinning `EM_STREAMIN` turned up an older bug. The rich edit control read
its `EDITSTREAM` at fixed 32-bit offsets:

```rust
let cookie = memory.read_u32(lparam).unwrap_or(0);
let callback = memory.read_u32(lparam + 8).unwrap_or(0);
```

```
EDITSTREAM          32-bit   64-bit
dwCookie (DWORD_PTR)  0        0  (8 bytes)
dwError  (DWORD)      4        8
pfnCallback           8       16
```

In a 64-bit program, offset 8 is `dwError`, which the program sets to 0.
The control called address 0, got no text, and the stream came in
empty. It now reads the structure in the process's layout and calls the
callback at its whole address with the whole cookie.

## Tests

Each family has a unit test with a callback at `0x1_2345_6780`, whose
low half `0x2345_6780` would be an address of its own: a window class
procedure (registered, given back by `GetClassInfoExW`, called by
`SendMessageW`), a subclass through `SetWindowLongPtrW` and
`CallWindowProcW`, a hook, a timer (kept and dispatched), `EnumWindows`,
`CreateThread` and `_beginthreadex`, run-once and thread-pool callbacks,
the service control handler, and `EM_STREAMIN`. Each checks that what
the subsystem kept or called is a low thunk whose bytes jump to the
whole address. Two more run a thunk under Unicorn, x64 and ARM64, with
both `0x1_2345_6780` and `0x2345_6780` mapped and hooked: only the first
is reached, with the argument registers untouched, and on x64 with no
stack frame of the thunk's own. A 32-bit program's `RegisterClassA` keeps
its procedure as it was and makes no thunk.

## What it teaches

- **Translate at the boundary, for code too.** OTW already copies a
  64-bit program's structures into 32-bit ones at the edge of the
  subsystem. A thunk is the same idea for a function pointer: the inside
  stays 32-bit, and the edge makes a 32-bit value that means the 64-bit
  one.
- **Give back what was given.** A stand-in value is invisible only if
  the program never sees it. The reverse map is what keeps
  `GetWindowLongPtr` honest.
- **Structure offsets hide in fixed numbers.** `lparam + 8` looked like a
  field access. It was the 32-bit layout written as a constant, wrong for
  every 64-bit program, and nothing failed loudly: an empty stream looks
  like an empty file.
