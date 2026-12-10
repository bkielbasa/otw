---
title: "The second division by zero: vectored handlers for 32-bit programs, and a double fault QEMU kept from the first"
date: 2026-12-10
issue: [284]
tags: [seh, kernel, ntdll, unicorn, qemu, emulation, debugging]
description: "A 32-bit program's vectored exception handlers never saw a fault in OTW, and continue handlers were never called at all. Teaching the dispatcher Windows' order turned up a second bug under it: after one division by zero a handler had mended, Unicorn reported the next one as a double fault, and the third stopped the CPU."
---

OTW runs Windows programs on its own kernel. When one of them faults (a
null pointer, a division by zero) or calls `RaiseException`, OTW does what
NTDLL's `KiUserExceptionDispatcher` does on Windows: it writes an
`EXCEPTION_RECORD` and a `CONTEXT` onto the thread's stack and hands the
exception round the program's handlers. For 64-bit programs that round
started with the **vectored** handlers. For 32-bit programs it did not: the
32-bit dispatcher walked only the `FS:[0]` chain of frame handlers, so a
32-bit program's `AddVectoredExceptionHandler` handlers saw nothing but the
debug strings of #263. And on both sides, `AddVectoredContinueHandler`
returned a handle and kept nothing.

## The order Windows keeps

`RtlDispatchException` (what `KiUserExceptionDispatcher` calls) goes like
this, on 32-bit and 64-bit Windows alike:

```mermaid
flowchart TD
    F[fault or RaiseException] --> V{vectored exception handlers<br/>First=1 ones first}
    V -- one returns -1<br/>EXCEPTION_CONTINUE_EXECUTION --> C
    V -- all return 0 --> S{frame handlers<br/>FS:0 chain / .pdata, innermost first}
    S -- one unwinds and jumps --> J[the __except / catch block runs]
    S -- one returns ExceptionContinueExecution --> C
    S -- none takes it --> U{top-level filter<br/>SetUnhandledExceptionFilter}
    U -- -1 --> C
    U -- 1 or 0 --> T[process ends with the exception code]
    C[vectored continue handlers<br/>until one returns -1] --> R[NtContinue: resume at the CONTEXT<br/>as the handlers left it]
```

Three details matter to programs that rely on it:

- **The vectored handlers come before any frame.** A JIT or a runtime that
  turns a null dereference into a managed exception, or a crash reporter
  that wants to see every fault first, registers one and expects it to run
  even when the faulting code has its own `__try`.
- **Continue handlers run after any continue**, a vectored handler's or a
  frame handler's (and the top-level filter's, which on Windows is called
  from the `__except` around every thread's start, a frame handler). They
  do not run when a handler unwinds and jumps away.
- **`EXCEPTION_NONCONTINUABLE` is only checked on the frame path.** A frame
  handler that continues a noncontinuable exception gets
  `STATUS_NONCONTINUABLE_EXCEPTION` raised at it; a vectored handler that
  does so is simply resumed.

## One loop for both widths

The 32-bit dispatcher (`src/kernel/eh.rs`) lives in OTW's kernel, which
knows nothing of the Win32 subsystem's lists. It now takes them as a value
(`eh::Vectored`: the exception handlers, the continue handlers, the
filter), which the subsystem hands over through a new
`SystemCalls::exception_handlers()`. The loop that calls a list of
vectored handlers is one function, `eh::call_vectored`, used by the 32-bit
dispatcher, the 64-bit one (`seh64::dispatch_and_finish`) and
OutputDebugString's raise (#263), so the order and the "stop at -1" rule
are written once. The 32-bit dispatcher puts its `EXCEPTION_POINTERS` just
below its stack pointer, under the registration record it links in around
each frame handler; a process with no handlers pays nothing more than
before (and OutputDebugString still skips the lock when there is no
vectored *exception* handler: a continue handler alone never sees a debug
string, since nothing continues it).

## The test program, and a fault that changed its number

The DBGSTR test guest (32- and 64-bit builds of one C file) already
registered a vectored handler for #263. It now also divides 42 by zero
with inline `div ecx`, under two vectored exception handlers (`a`, and `b`
added with First=1), two continue handlers (`c`, and `d` with First=1),
and later a top-level filter `f`. Each handler writes its letter down; the
one whose turn it is to mend the fault sets ECX (RCX) in the CONTEXT to 1
and returns -1, so the `div` runs again and gives 42. The expected
letters are `bdc`, then `badc`, then (with the filter mending it) `bafdc`.

The first division went exactly so. The second did not reach the
dispatcher at all:

```
[eh] integer divide by zero at 0x0040146e
[eh] vectored handler 0x401990: Some(ffffffff)
[eh] vectored handler 0x401a50: Some(0)
[eh] vectored handler 0x4019f0: Some(0)
[eh] continue at 0x0040146e
guest execution error: unhandled CPU interrupt 8 at 0x00401507
```

Interrupt 8 is a **double fault**, at `0x401507`, which is the second
`divl %ecx`. On a real CPU a double fault means an exception happened
*while delivering* another one. Nothing was being delivered: the first
division had been handled and the program had run on for dozens of
instructions.

## What QEMU remembers

OTW runs programs on Unicorn, which is QEMU's CPU emulator with hooks.
QEMU decides whether a new exception is a double fault in
`check_exception` (`target/i386/excp_helper.c`):

```c
int first_contributory = env->old_exception == 0 ||
                         (env->old_exception >= 10 && env->old_exception <= 13);
int second_contributory = intno == 0 || (intno >= 10 && intno <= 13);
if (env->old_exception == EXCP08_DBLE) { /* triple fault: reset */ }
if (first_contributory && second_contributory) intno = EXCP08_DBLE;
if (second_contributory || ...) env->old_exception = intno;
```

`old_exception` is "the exception being delivered". QEMU clears it to -1
at the end of `do_interrupt_all`, once the exception has gone through the
IDT to its handler. Unicorn never calls `do_interrupt_all` for a user-mode
emulation with an interrupt hook: the hook *is* the delivery. So the
divide error's 0 stayed in `old_exception` for the rest of the run:

```mermaid
sequenceDiagram
    participant P as program
    participant Q as QEMU (Unicorn)
    participant O as OTW's interrupt hook
    P->>Q: div ecx (ECX 0)
    Q->>Q: check_exception: old -1, new 0 → #DE; old := 0
    Q->>O: interrupt 0
    O->>P: dispatcher → handler mends ECX → resume
    Note over Q: old_exception still 0 (do_interrupt_all never ran)
    P->>Q: div ecx again (ECX 0)
    Q->>Q: old 0 and new 0 both contributory → #DF; old := 8
    Q->>O: interrupt 8 — OTW: "unhandled CPU interrupt"
    P->>Q: (had OTW gone on) a third #DE
    Q->>Q: old 8 → triple fault → reset request, the CPU halts
```

With a workaround that took an interrupt 8 at a `div` as a divide error,
the test got one fault further and then stopped dead ("guest stopped
without calling ExitProcess"): that was the triple fault. The divide error
is the only contributory exception OTW sees through that hook (page faults
and protection faults come through memory hooks), which is why it never
showed before: a program had to survive one division by zero and then
meet another. Any `#DE` a program handles, a second one in a loop, a
runtime that relies on catching integer division faults, would have died.

## The fix

The workaround came out again. Unicorn is vendored in OTW (with a list of
its changes in `vendor/unicorn-engine-sys/OTW.md`), so the fix went where
the bug was: in `cpu_handle_exception` (`accel/tcg/cpu-exec.c`), before
calling the interrupt hooks, OTW's copy now resets
`env->old_exception = -1` for x86, as `do_interrupt_all` would have after
delivering it. A unit test runs three `div ecx` faults on a bare Unicorn
engine whose hook mends ECX, and checks the hook saw `[0, 0, 0]`. With it,
both DBGSTR builds pass every check: `bdc`, `badc`, `bafdc`, and removing a
handle from the wrong list returns 0.

## What it teaches

- An emulator's hook that stands in for part of the hardware takes on the
  state that part would have kept. QEMU's "exception in flight" is not
  architectural state, so no register dump showed it; the only clue was
  the interrupt *number* changing between two identical faults.
- Test the second occurrence. One handled fault proved the dispatcher;
  only the second and third showed the CPU had not finished with the
  first.
