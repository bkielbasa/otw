---
title: "A hook that was installed and never called: starting every thread in BaseThreadInitThunk"
date: 2026-12-05
issue: [115, 133, 108]
tags: [kernel32, firefox, kernel, concurrency]
description: "Firefox's DLL blocklist detours kernel32!BaseThreadInitThunk to refuse threads that start at LoadLibrary. OTW had the function as real code, so the detour went in, but OTW started its threads straight at their routines, so the detour never ran. Threads now start where Windows starts them, in 64-bit and 32-bit processes, on bare metal and in the headless runner."
---

On Windows, no thread starts at its own routine. The kernel points a new
thread at `ntdll!RtlUserThreadStart`, which calls
`kernel32!BaseThreadInitThunk(initial, start, parameter)`, which calls the
routine and passes its result to `RtlExitUserThread`. Every thread, the
first one included, has those two frames at the bottom of its stack.

Programs rely on that funnel. Firefox's DLL blocklist
(`toolkit/xre/dllservices/mozglue/WindowsDllBlocklist.cpp`) detours
`BaseThreadInitThunk` with `patched_BaseThreadInitThunk`, which looks at
the start address and refuses a thread whose routine is `LoadLibraryA/W`
or `LoadLibraryExA/W`: the classic way to inject a DLL into another
process is `CreateRemoteThread(LoadLibraryW, "evil.dll")`.

## Installed, never called

#108 made `BaseThreadInitThunk` real x64 machine code in OTW (in
`src/win32/native.rs`), so that Firefox's interceptor finds instructions it
can relocate and writes its jump over them. It did, and its patch went in.
But OTW's threads were started like this:

```mermaid
sequenceDiagram
    participant K as OTW kernel
    participant S as subsystem (OTW_ThreadStart)
    participant H as BaseThreadInitThunk (hooked by Firefox)
    participant R as thread routine
    Note over K,R: before
    K->>S: new thread runs the OTW_ThreadStart thunk
    S->>S: DLL_THREAD_ATTACH to every DLL
    S->>R: resume at start, RCX = parameter
    R-->>K: returns to the thread-end thunk
    Note over H: patched, never reached
```

The first thread was no different: the runner set RIP to the image's entry
point, with nothing below it on the stack. So the patch Firefox wrote was
dead code, and anything that walks a thread's stack to its bottom found
neither `RtlUserThreadStart` nor `BaseThreadInitThunk`.

## Starting where Windows starts

There is one place that decides where a thread begins, the system call that
runs as a new thread's first code (`OTW_ThreadStart`, after
`DLL_THREAD_ATTACH`), and one where the first thread begins (the process
start, in the headless runner's `cpu.rs` and the bare-metal kernel's
`runner.rs`). Both now ask the subsystem for
`SystemCalls::thread_start`: the address of `BaseThreadInitThunk`'s code
in the process. That is the same copy `GetProcAddress(kernel32,
"BaseThreadInitThunk")` returns (`native::address` writes each function's
code once and caches it by name), so whatever a program patched there is
what runs.

```mermaid
sequenceDiagram
    participant K as OTW kernel
    participant S as subsystem (OTW_ThreadStart)
    participant H as BaseThreadInitThunk (hooked by Firefox)
    participant F as patched_BaseThreadInitThunk
    participant R as thread routine
    Note over K,R: after
    K->>S: new thread runs the OTW_ThreadStart thunk
    S->>S: DLL_THREAD_ATTACH to every DLL
    S->>H: resume: RIP = thunk, RCX = 0, RDX = start, R8 = parameter
    H->>F: Firefox's jump
    F->>F: start is LoadLibrary*? refuse
    F->>H: trampoline: the original code
    H->>R: call rdx (parameter in RCX)
    R-->>H: exit code in EAX
    H->>S: jmp to its system call: ExitThread(code)
```

For a new thread, the subsystem resumes with every register set
(`request_resume_full`), since the x64 convention needs R8 and the older
resume only carried the six 32-bit registers. For the first thread,
`kernel::syscall::first_thread` lays out the frame as a call would:
RSP 8 below a 16-byte boundary with the thread-end thunk as the return
address, RCX = 1 (the initial thread), RDX = the entry point, R8 = the PEB.

## Firefox, two minutes, traced

`OTW_TRACE_THREADS=1` now prints, for each thread, where it starts and the
first bytes of `BaseThreadInitThunk` at that moment. Firefox 64-bit in the
headless runner (`otw-vm --run firefox.exe -no-remote -profile C:\profile
about:blank`, stopped after 120 s):

```text
through thunk: 380, hooked: 374, created: 380
[thread] starts 0x41d540(0x5821f6e0) through BaseThreadInitThunk at 0x50010000 (hooked): [49, bb, b0, f6, 02]
[thread] starts 0x5f2810c0(0x0) through BaseThreadInitThunk at 0x50010000 (hooked): [49, bb, b0, f6, 02]
```

Every one of the 380 threads, across the parent and its content, GPU and
utility processes, went through the thunk. `49 BB` is `mov r11, imm64`,
the start of the 13-byte absolute jump Mozilla's interceptor writes
(`mov r11, target; jmp r11`), so 374 of them ran
`patched_BaseThreadInitThunk` first. The other six found OTW's own `48 83 EC 28`
(`sub rsp, 0x28`) still there: threads started before the blocklist had
been set up in their process. The real-program test
(`tests/firefox_start.rs`) now runs with the trace on and fails if no
thread went through a hooked thunk.

## The 32-bit one (#133)

32-bit Firefox hooks the same function, and there it is not x64 code.
Windows' x86 `BaseThreadInitThunk` is `__fastcall`: the initial-thread
flag in ECX, the routine in EDX, the parameter on the stack. OTW's version
starts with the five bytes every Windows function starts with, the
hot-patch prologue an interceptor expects to overwrite:

```text
8B FF        mov  edi, edi
55           push ebp
8B EC        mov  ebp, esp
FF 75 08     push dword [ebp+8]   ; the parameter
FF D2        call edx             ; start(parameter), stdcall
50           push eax             ; exit code
50           push eax             ; a return address's slot
E9 xx xx xx xx  jmp <its system call: ExitThread>
```

The second `push eax` makes the stack look like a `stdcall` call, so the
system call finds the exit code as its first argument. The routine's own
stack discipline does not matter: the code never returns through `ebp`.

32-bit threads start through it only in programs told an NT 6 or later
Windows (the ones `needs_nt` tells Windows 10). A program told Windows 95
starts its threads as Windows 95 did, with no `BaseThreadInitThunk` at all.

The same issue also had the Windows Runtime in it: `DllGetActivationFactory`
handed out WinRT objects with 8-byte vtable entries and interface
pointers, and every method declared four arguments, which for a 32-bit
`stdcall` caller means popping 16 bytes whatever it pushed. The objects are
now built in the process's pointer size, and each method and function
(`RoGetActivationFactory`, the `HSTRING` ones) pops its own arguments:
`AddRef(this)` one slot, `GetColorValue(this, type, &color)` three,
`RemoveColorValuesChanged(this, INT64 token)` three.

## What stays as it was

ARM64 processes have no machine code of OTW's own (their imports are
16-byte export stubs), so their threads still start at the routine; that is
#140. The thread-end thunk is still under the thunk as its return address:
nothing returns to it now, but a stack walker sees a sane frame.

## Tests

- `syscall::tests`: the first thread's frame for x64 and x86 (stack
  alignment, return address, PEB in R8 or on the stack).
- `sync::tests`: `CreateThread` then the new thread's first call, for x64
  (RIP at the thunk GetProcAddress returns, RCX/RDX/R8, the stack and the
  other registers kept), for a 32-bit NT program (EIP, ECX/EDX, the
  parameter above the return address, the hot-patch prologue) and for one
  told Windows 95 (the routine, as before).
- `native::tests`, in Unicorn: the x64 and the x86 code call a routine and
  reach the system call with its result.

## What it teaches

- **Real code is only half of being hookable.** A detour on a function
  nobody calls is silent: the interceptor reports success, and nothing
  tells you the protection is not there. What matters is that the system's
  own control flow goes through the patched bytes.
- **One copy.** The thread start and `GetProcAddress` must agree on the
  address, or the program patches one copy and the system runs the other.
- **Calling conventions are part of the contract.** x64's version takes R8,
  which a resume path built for 32-bit registers could not set; x86's is
  `__fastcall`, not the `stdcall` one would guess.
