---
title: "Forty bytes of ARM64: giving ARM64 processes a BaseThreadInitThunk their threads start in"
date: 2026-12-05
issue: [140, 115]
tags: [arm64, kernel32, kernel, firefox]
description: "x64 and 32-bit threads in OTW start in kernel32!BaseThreadInitThunk, so a program's detour on it runs. ARM64 processes had no OTW machine code at all, so their threads still started at the routine. Now they get ten ARM64 instructions with Windows' register contract, the one copy GetProcAddress returns, and every ARM64 thread, the first one included, starts there."
---

On Windows every thread begins the same way: the kernel starts it in
`ntdll!RtlUserThreadStart`, which calls
`kernel32!BaseThreadInitThunk(initial, start, parameter)`, which calls the
thread's routine and passes its result to `RtlExitUserThread`. Firefox's DLL
blocklist detours `BaseThreadInitThunk` to refuse threads that start at
`LoadLibrary` (the classic DLL injection). [An earlier
post](2026-12-05-threads-start-in-base-thread-init-thunk.md) made OTW's
x64 and 32-bit threads go through that function, so the detour runs.

ARM64 processes were left out. OTW runs ARM64 Windows programs (in a
Unicorn ARM64 CPU in the headless runner, at EL0 on the ARM64 bare-metal
kernel), but it had no ARM64 machine code of its own in them: every import
of a system DLL, and what `GetProcAddress` returns for one, is an `svc #0`
thunk (one 4-byte word in a row of them), and `KERNEL32.dll`'s export
table in the process is 16-byte stubs (`ldr x16, #8; br x16; .quad
target`) pointing at those thunks. `native::thread_start` returned `None` for
ARM64, so threads started at their routine with LR set to the thread-end
thunk, and a detour on `BaseThreadInitThunk` was written into code that
nothing ever called.

```mermaid
sequenceDiagram
    participant K as OTW kernel
    participant S as subsystem (OTW_ThreadStart)
    participant H as BaseThreadInitThunk
    participant R as thread routine
    Note over K,R: before (ARM64)
    K->>S: new thread: PC = OTW_ThreadStart thunk, LR = thread-end thunk
    S->>S: DLL_THREAD_ATTACH
    S->>R: resume at start, X0 = parameter
    R-->>K: ret to the thread-end thunk
    Note over H: GetProcAddress gave an svc thunk; never on the path
```

## The contract on ARM64

Windows on ARM keeps the same function and arguments; the calling
convention (AAPCS64) puts them in registers: `X0` the initial-thread flag,
`X1` the routine, `X2` its parameter. The return address is in `LR` (X30),
not on the stack. Its body calls the routine with the parameter in `X0`
and hands the result, still in `X0`, to the exit.

OTW's version, written into the process once (in the same page as the x64
processes' native code, `native::place`), is ten words:

```text
A9BF7BFD  stp  x29, x30, [sp, #-16]!   ; frame record: a stack walk finds LR
910003FD  mov  x29, sp
AA0103E8  mov  x8, x1                  ; the routine
AA0203E0  mov  x0, x2                  ; its parameter
D63F0100  blr  x8
58000070  ldr  x16, #12                ; the literal below
D61F0200  br   x16                     ; its system call: ExitThread(x0)
D4200000  brk  #0                      ; not reached
xxxxxxxx  .quad <system call thunk>
xxxxxxxx
```

Two choices in there:

- **The first 16 bytes are relocatable.** An ARM64 detour overwrites the
  start of a function with `ldr x16, #8; br x16; .quad hook` (16 bytes) and
  copies the instructions it replaced into a trampoline. Instructions that
  depend on the PC (`adr`, `adrp`, `b`, `bl`, `ldr` literal, `cbz`) have to
  be rewritten when they move; the four here (`stp`, `mov`s) are copied
  as they are. The x86 version has the `mov edi, edi` hot-patch prologue
  for the same reason.
- **The exit is an absolute jump.** A `b` reaches ±128 MiB, and the page
  this code lands in and the import thunks it must reach are not
  guaranteed to be that close. So the last 8 bytes hold the thunk's
  address and `ldr x16` loads it (x16 is the intra-procedure-call
  scratch register, the one veneers use). `native::placed_arm64` fills it
  in. The code is 40 bytes and placed on a 16-byte boundary, so the literal
  is 8-byte aligned.

The thunk is `BaseThreadInitThunk`'s own system call, which OTW already had
for x64: `nt6::win10::thread_returned` is `ExitThread` with the code
first. On ARM64 it gets its first argument from `X0`, where the routine
left the result.

## One copy, two paths in

`native::address`, which is what `GetProcAddress(kernel32,
"BaseThreadInitThunk")` and run-time import binding go through, now returns
this code for ARM64 processes too (and only this function: every other
KERNEL32 function stays a system call there). `native::thread_start`
returns the same address, cached by name, so a patch the program makes is
what threads run through.

The threads reach it in two ways:

- **CreateThread.** The new thread's first code is still the
  `OTW_ThreadStart` system call (DLL_THREAD_ATTACH to every DLL). It now
  resumes with the full register set (`request_resume_full`): PC = the
  thunk, `X0 = 0`, `X1 = start`, `X2 = parameter`, `X29 = 0` (the outermost
  frame), SP and `LR` as the kernel made them, so the routine's return
  would still land on the thread-end thunk.
- **The first thread.** `kernel::syscall::first_thread_arm64` gives
  `BaseThreadInitThunk(TRUE, entry point, PEB)`: `X0 = 1`, `X1` the entry
  point, `X2` the PEB (from the TEB at `X18 + 0x60`), SP 16-byte aligned
  with nothing pushed. The headless runner's `cpu_arm64::build` and the
  bare-metal kernel's process start (`runner.rs`, the `Arch::IS_ARM64`
  branch) both use it, after the DLLs' `DllMain`s, as for x64.

```mermaid
sequenceDiagram
    participant K as OTW kernel
    participant S as subsystem (OTW_ThreadStart)
    participant H as BaseThreadInitThunk (ARM64 code)
    participant R as thread routine
    participant E as its system call (ExitThread)
    Note over K,E: after
    K->>S: new thread: PC = OTW_ThreadStart thunk
    S->>S: DLL_THREAD_ATTACH
    S->>H: resume: X0 = 0, X1 = start, X2 = parameter
    H->>H: stp x29, x30 (frame record)
    H->>R: blr x8, X0 = parameter
    R-->>H: X0 = exit code
    H->>E: ldr x16, literal; br x16
    E-->>K: the thread ends
```

## Checking it

`OTW_TRACE_THREADS` prints where each thread starts and the first bytes of
the code there; for ARM64 "hooked" means the first word is no longer OTW's
`stp x29, x30, [sp, #-16]!`.

Firefox 161 for Windows on ARM (the `win64-aarch64` build, its `core`
folder unpacked from the installer) in the headless runner, through
`tests/firefox_start.rs` with `OTW_FIREFOX_DIR` pointing at it,
`-no-remote -profile C:\profile about:blank`, stopped after 150 s:

```text
starts: 228 hooked: 228 created: 228
[thread] starts 0x4226b0(0x4821f500) through BaseThreadInitThunk at 0x40010000 (hooked): [50, 00, 00, 58, 00]
[thread] starts 0x65722180(0x0) through BaseThreadInitThunk at 0x40010000 (hooked): [50, 00, 00, 58, 00]
```

All 228 threads Firefox created went through the thunk, and every one of
them found it detoured: `50 00 00 58` is `0x58000050`, `ldr x16, #8`, the
first word of the 16-byte absolute jump Mozilla's ARM64 interceptor
writes (`ldr x16, #8; br x16; .quad patched_BaseThreadInitThunk`). So the
interceptor accepted the four instructions it had to move into its
trampoline, and the DLL blocklist's check now runs on ARM64 too. Firefox
kept running for the whole 150 s with no function stubbed and none of the
functions it looks up at start missing, which is what the test checks.
Before this change `GetProcAddress` gave Firefox the function's system-call
thunk, a single `svc #0` word in a row of them, 4 bytes apart; whatever an
interceptor did there, no thread started through it.

On the ARM64 bare-metal kernel (QEMU `virt`, emulated Cortex `max` CPU, 8
CPUs), two of the test programs started from the Run dialog. Their first
threads now begin in this code, and `THREADS64.EXE`'s workers come in
through `OTW_ThreadStart`:

```text
OTW kernel: running C:\THREADS64.EXE (64-bit, 1 modules, 17732 imports) after 115 ms of loading
OTW kernel: C:\THREADS64.EXE ran 9687 ms, 40026 system calls, 5 threads (at 76862 ms)
OTW kernel: THREADS64.EXE exited with 0
OTW kernel: running C:\GLTRI.EXE (64-bit, 1 modules, 17767 imports) after 108 ms of loading
```

`THREADS64.EXE` exits with 0 only if each of its four workers got its
parameter (`0x0A641234`, which the thunk moves from `X2` to `X0`) and their
20000 locked increments all happened; it waits for the workers to end, and
each one ends by returning from its routine into the thunk's `ExitThread`.
`GLTRI.EXE` drew its OpenGL triangle and quads in its window.

## Tests

- `native::tests::an_arm64_thread_starts_through_base_thread_init_thunk`
  runs the code in a Unicorn ARM64 CPU: `X1` a routine that adds one,
  `X2 = 41`; it reaches a system-call address 512 MiB away (out of `b`'s
  range) with `X0 = 42`, and leaves a frame record holding the caller's LR.
- `sync::tests::arm64_threads_start_in_base_thread_init_thunk`:
  `CreateThread`, then the new thread's `OTW_ThreadStart`: PC at the
  address `GetProcAddress` gives, `X0..X2 = 0, start, parameter`, SP, LR
  and the callee-saved registers kept, the literal pointing at the system
  call.
- `syscall::tests::the_first_arm64_thread_enters_base_thread_init_thunk_with_x0_to_x2`
  pins the first thread's registers and stack.
- `tests/arm64_guests.rs` (programs built with llvm-mingw for ARM64: hello,
  SEH, threads in parallel, OpenGL, fonts, DEP, App Center) passes with
  every thread starting in the new code.

## What it teaches

- **A hook point is a contract, not a symbol.** Exporting the name was not
  enough on x64 and it was not enough on ARM64: the function has to be code
  the program can patch, with the register contract the patch expects, on
  the path every thread takes.
- **Long jumps are an ARM64 placement problem.** x86 code reaches anything
  in ±2 GiB with a `jmp rel32`; ARM64's `b` reaches 128 MiB. Code written
  into a process at run time should not assume its distance to its target:
  a literal and `br x16` cost 12 bytes and always work.
