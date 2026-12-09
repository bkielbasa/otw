---
title: "A wait handle with nobody behind it: giving 32-bit programs RegisterWaitForSingleObject's thread"
date: 2026-12-09
issue: [237, 236, 248]
tags: [kernel32, concurrency, calling-conventions, testing, firefox]
description: "32-bit programs on OTW got a wait handle from RegisterWaitForSingleObject, but no thread ever waited on it, so the callback never ran. The fix is the same 82-byte wait thread OTW uses for x64, rewritten as 70 bytes of stdcall i386, with handles 4 bytes apart."
---

`RegisterWaitForSingleObject(&wait, object, callback, context, timeout,
flags)` asks Windows to watch a handle for you. A thread-pool thread
waits on `object`. Each time the object is signalled, or `timeout` runs
out, it calls `callback(context, timedOut)`. With
`WT_EXECUTEONLYONCE` it calls back only once. `UnregisterWait(Ex)` stops
it. Sandbox brokers serve their targets this way, and installers and
launchers use it to watch child processes.

## The symptom

While working on 32-bit Firefox (#207), we noticed that in a 32-bit
process `RegisterWaitForSingleObject` returned TRUE and a wait handle,
but the callback never ran. Nothing failed. The handle was the constant
`0x5A17`, and no thread stood behind it:

```rust
"RegisterWaitForSingleObject" => {
    let _ = memory.write_ptr(p(0), 0x5A17);
    ok(1)
}
```

Firefox's launcher got by: all it does is register a wait on the browser
process and later call `UnregisterWaitEx(wait, event)`, waiting for that
event. So `UnregisterWaitEx` set the event at once, "as the thread would
on its way out". But a program that waits for its callback to run waits
forever, and does so quietly (#237).

## How the 64-bit version works

On x64, OTW starts a real guest thread for each wait. The thread runs a
small piece of machine code, `STUB`, on a block of memory of its own:

| offset | field |
|-------:|-------|
| 0x00 | stop event (waited on first) |
| 0x08 | the object |
| 0x10 | callback |
| 0x18 | context |
| 0x20 | timeout |
| 0x24 | WT_* flags |
| 0x28 | `WaitForMultipleObjects` thunk |
| 0x30 | the thread's handle |
| 0x38 | UnregisterWaitEx's completion event, or EXITED |
| 0x40 | `SetEvent` thunk |

The stop event comes first so that an object that stays signalled can't
keep the thread from seeing the stop request: `WaitForMultipleObjects`
with `bWaitAll = FALSE` reports the lowest signalled index.
`UnregisterWaitEx` sets the stop event and swaps its completion event
into the block. The thread swaps `EXITED` back in on its way out, and
whoever sees the other side's value sets the event. That way the event
is set exactly once, after the last callback has returned (#128).

```mermaid
sequenceDiagram
    participant P as program thread
    participant K as OTW (kernel32)
    participant W as wait thread (STUB32)
    P->>K: RegisterWaitForSingleObject(&w, obj, cb, ctx, 50, 0)
    K->>W: CreateThread(STUB32, block)
    loop until stopped
        W->>K: WaitForMultipleObjects(2, [stop, obj], FALSE, 50)
        K-->>W: 1 (obj) or WAIT_TIMEOUT
        W->>P: cb(ctx, fired) on the wait thread
    end
    P->>K: UnregisterWaitEx(w, done)
    K->>W: SetEvent(stop), block.completion = done
    K-->>W: 0 (stop)
    W->>K: xchg(block.completion, EXITED) -> done
    W->>K: SetEvent(done)
    K-->>P: WaitForSingleObject(done) returns
```

## What changes in 32 bits

The x64 stub can't simply be reused in a 32-bit process. A 32-bit
thread runs in 32-bit mode, where the stub's REX prefixes (`0x48`,
`0x44`, `0x45`) decode as `dec`/`inc` instructions. Three things are
different in a 32-bit process:

1. **Calling convention.** `WaitForMultipleObjects`, `SetEvent` and a
   `WAITORTIMERCALLBACK` are all `stdcall`. Arguments are pushed right to
   left, and the callee pops them, so the stub doesn't fix up `esp` after
   each call. The thread's own entry point is stdcall too: it gets its
   block at `[esp + 4]` and must return with `ret 4`.
2. **Handle width.** `WaitForMultipleObjects` takes an array of
   `HANDLE`, and in a 32-bit process a `HANDLE` is 4 bytes. The x64 block
   has the object at `0x08`. Read as a 32-bit array, that would be
   `[stop, 0]`, which is the stop event and then a null handle. So the
   32-bit block puts the object at `0x04`, in the upper half of the stop
   event's 8-byte slot, which is free there. Every other field keeps its
   offset, so `UnregisterWait` and the thread-exit path are shared
   between both bitnesses.
3. **The `dec eax` trick.** The x64 stub uses `FF C8` (`dec eax`) to test
   `r == 1`. In i386, `0x48` alone is `dec eax`, one byte shorter. That
   shifts every relative jump after it.

The i386 stub is 70 bytes:

```text
    push ebx
    mov  ebx, [esp + 8]          ; the block (thread argument)
again:
    push dword [ebx + 0x20]      ; timeout
    push 0                       ; bWaitAll = FALSE
    push ebx                     ; handles: [stop, object]
    push 2
    call [ebx + 0x28]            ; WaitForMultipleObjects (pops 16 bytes)
    cmp  eax, 0x102              ; WAIT_TIMEOUT -> fired = TRUE
    je   timed_out
    dec  eax                     ; 1 = the object -> fired = FALSE
    jne  done                    ; 0 = stop, or an error
    xor  edx, edx
    jmp  call
timed_out:
    mov  edx, 1
call:
    push edx                     ; TimerOrWaitFired
    push dword [ebx + 0x18]      ; context
    call [ebx + 0x10]            ; the program's callback (stdcall)
    test byte [ebx + 0x24], 8    ; WT_EXECUTEONLYONCE
    jz   again
done:
    mov  ecx, EXITED
    xchg [ebx + 0x38], ecx
    test ecx, ecx
    jz   out
    push ecx
    call [ebx + 0x40]            ; SetEvent(completion)
out:
    pop  ebx
    xor  eax, eax
    ret  4
```

It's hand-assembled, so a single wrong jump displacement would send the
thread into the middle of an instruction. One unit test decodes the stub
from the start and checks that every `jcc`/`jmp` target lands on an
instruction boundary.

## Testing it

As always, we fixed it against a real program first. `UCRT32.EXE`, the
project's 32-bit test guest built with clang for i686, got four new
checks:

- two `SetEvent`s on the object give two callbacks with `fired = FALSE`;
- `UnregisterWaitEx(w, INVALID_HANDLE_VALUE)` returns only after the
  wait thread has stopped;
- a 50 ms timeout with `WT_EXECUTEONLYONCE` calls back exactly once, with
  `fired = TRUE`;
- `UnregisterWaitEx(w, event)` sets `event`.

Before the fix the guest hung on the first check. After it, all four
pass under `otw-vm --run`.

Then we pinned it down with unit tests that need no guest at all. Unicorn
runs `STUB32` on its own, against fake stdcall functions placed at the
block's thunk addresses. A fake `WaitForMultipleObjects` returns a
scripted series of results (say `1, WAIT_TIMEOUT, 0`). Each fake
function reads its arguments from the stack, pops them with `ret n` as
the real one would, and overwrites `eax`, `ecx` and `edx`, which a callee
may clobber. The tests check:

- the callback runs once per signal and once per timeout, with the right
  `fired` flag, then stops;
- with `WT_EXECUTEONLYONCE` it runs once;
- the completion event reaches `SetEvent`;
- the thread returns with `ebx` kept and its argument popped (`ret 4`);
- the handles in the block are 4 bytes apart;
- every jump lands on an instruction.

## What it teaches

A stub that "always succeeds" is worse than one that fails. The fake
`0x5A17` handle let every caller carry on, and the bug only showed in
programs that expected the callback to run. In a program like Firefox,
with a dozen threads, that's very hard to trace back to its cause. Once
the real machinery existed for one bitness, porting it was mostly about
the two things that really differ between the ABIs: who pops the
arguments, and how wide a `HANDLE` is.

## Where 32-bit Firefox stands (#236)

With the wait thread in place, 32-bit Firefox 161 starts its browser, GPU
and content processes on the VM. Its window still doesn't appear. The
three suspects named in #236 turned out to be harmless fallbacks:

- **`VirtualAlloc(0xf0de0000, 64 KiB, MEM_RESERVE)`**, in every process.
  It comes from mozglue and is a hint above 3 GiB. OTW's 32-bit address
  space ends at `0xC0000000`, so the call fails with 487 and mozglue
  moves on.
- **"no room for 0x40000000 bytes"** in the browser process. This is
  xul's attempt to reserve 1 GiB, between a `CreateFileMappingW` of
  0x70800 bytes and the matching `MapViewOfFileEx`. The view is then
  mapped at `0x201c0000` without it.
- **`CreateCustomFontCollection is not implemented`** in the GPU
  process. Firefox falls back to the system collection.

The real blocker is compositing. The browser creates its top-level window
(style `0x02cf0000`), but the GPU process logs `RcANGLE(no compositor
window)` and the parent logs `Failed to connect WebRenderBridgeChild`.
That's the 64-bit GPU-process problem tracked in #206. A headless run
with the #206 work (cross-process windows, DirectComposition) applied on
top gets further. The window gets its title `Mozilla Firefox` and its
size (`SetWindowPos(…, 0x3a1, 0x260, …)`). About 30 s in, the browser
process then faults on one of xul's threads, in a
`lock cmpxchg byte [edx], cl` (a mutex lock) with `edx = 0xffffffff`.
That's the next stop, #248. The two reservations above are #250, the font collection #249.
