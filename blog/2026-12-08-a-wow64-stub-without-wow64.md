---
title: "A WOW64 system call stub without WOW64: export tables for a 32-bit NTDLL"
date: 2026-12-08
issue: [194, 207, 208]
tags: [firefox, ntdll, sandbox, processes, pe-loader]
description: "32-bit Firefox's sandbox broker reads NTDLL's export table itself, and copies the Nt* stubs it finds there into its child. OTW now gives 32-bit processes an NTDLL image whose stubs look like Windows 10's WOW64 ones, and whose `call edx` lands in a two-instruction routine instead of a CPU mode switch."
---

32-bit Firefox got through start-up under OTW in #172: allocator, xul.dll,
its first windows and the event loop. Then, 2.7 seconds in, a thread of
firefox.exe called address 0:

```
api KERNEL32.dll!GetModuleHandleW ret=0x004015d3 args=[0045aaf4]   ; L"ntdll.dll" -> 0xFFF00000
[eh] access violation executing 0x00000000 at 0x00000000 (thread 4316)
```

On bare metal it was the same, `firefox.exe exited with 3221225477`
(0xC0000005), before any window appeared.

## What the thread was doing

The code right after that `GetModuleHandleW` is the Chromium sandbox's
setup of its own NTDLL function table. It does not use `GetProcAddress`.
It walks the PE headers at the module handle, finds the export directory,
and binary-searches the names:

```
4015c8:  push 0x45aaf4            ; L"ntdll.dll"
4015cd:  call [GetModuleHandleW]
4015e1:  push 0x45b3ed            ; "NtAllocateVirtualMemory"
4015e6:  call 0x40ae40            ; its own export lookup
4015eb:  mov  [0x46586c], eax
4015f2:  push 0x45c424            ; "NtCreateFile"
...                               ; 31 names in all
```

The 31 names (read from the `push` operands with a short Python script) are
twenty `Nt*` functions, seven `Rtl*` functions, and `_strnicmp`, `strlen`,
`wcslen` and `memcpy`. They are almost the same list 64-bit Firefox looks up,
and OTW already serves that one: a 64-bit process's NTDLL image has an export
table whose entries are small stubs. A 32-bit process's NTDLL, added in #172
so that mozglue's header checks pass, was one page of PE32 headers with an
empty data directory. Every lookup returned NULL, and the first call through
the table went to 0.

## The stubs have to be the right shape

Returning an address is not enough. The broker uses those stubs a second
way: when it starts a sandboxed child, it reads the child's NTDLL stubs for
the functions it intercepts (`NtCreateFile`, `NtMapViewOfSection`, ...),
checks that they are system call stubs, copies them aside, and patches the
originals to jump to its interceptor. The interceptor later calls the copy
to reach the real function.

firefox.exe's resolver shows exactly what it accepts. A flag picks the
variant. Under WOW64 on Windows 10 (and OTW says a 32-bit NT program runs
under WOW64) it reads 16 bytes and checks four of them:

```
40b073:  call [ReadProcessMemory]     ; 16 bytes of the child's stub
40b08b:  cmp  byte [ebp-0x28], 0xb8   ; mov eax, imm32
40b095:  cmp  byte [ebp-0x23], 0xba   ; mov edx, imm32
40b09f:  movzx eax, word [ebp-0x1e]
40b0a3:  cmp  eax, 0xd2ff             ; call edx
40b0ae:  cmp  byte [ebp-0x1c], 0xc2   ; ret imm16
```

That is the stub of a 32-bit NTDLL under WOW64 on Windows 10:

```
B8 nn nn nn nn    mov  eax, service number
BA xx xx xx xx    mov  edx, Wow64SystemServiceCall
FF D2             call edx
C2 kk kk          ret  4 * argument count
```

On Windows, `Wow64SystemServiceCall` switches the CPU to 64-bit mode and
enters the 64-bit NTDLL. OTW has no 64-bit NTDLL behind a 32-bit process.
What it has are thunks: addresses that, when executed, reach OTW's Rust
implementation of a function with the caller's stack as its arguments.

## Where `call edx` lands

The 64-bit stubs end in a `syscall` that the runners intercept. For 32-bit
processes the routine `edx` names can be ordinary guest code instead,
because a thunk only needs the stack the way a direct `call` would leave it.
After `call edx` there is one return address too many on the stack (the one
into the stub), so the routine drops it and jumps through a table:

```
NTDLL + 0x7FF0:   83 C4 04          add esp, 4
                  FF 24 85 <table>  jmp [table + eax*4]
NTDLL + 0x7000:   table[n] = system service thunk of export n
```

```mermaid
sequenceDiagram
    participant C as caller (xul.dll or the sandbox's interceptor)
    participant S as NTDLL stub (or the broker's copy of it)
    participant R as NTDLL+0x7FF0
    participant T as service thunk
    participant O as OTW (Rust)
    C->>S: push args, call NtCreateFile
    Note over S: mov eax, n / mov edx, 0xFFF07FF0
    S->>R: call edx
    Note over R: add esp, 4 (drop the return into the stub)
    R->>T: jmp [0xFFF07000 + eax*4]
    T->>O: ntdll.dll!NtCreateFile(args), as a system service
    O-->>C: ret 44, straight back to the caller
```

The thunk pops the arguments itself (stdcall) and returns to the stub's
caller, so the stub's own `ret 44` never runs. It only has to be there for
the broker's check. The stub contains only absolute addresses inside
NTDLL's image, so the broker's copy works wherever it puts it, just as on
Windows. Since NTDLL is at the same address in every process and the tables
are written in the same order, the stub the broker finds in its own process
is the one it reads in the child.

The table points at the *system service* thunk rather than the ordinary one.
That keeps the same distinction the 64-bit `syscall` path makes: a call that
enters through a stub is the kernel's part, and must not be handed to a
sandbox's interception again. The other exports (`Rtl*`, and KERNEL32's
list) are a plain `jmp rel32` to their thunks. NTDLL's C library functions
(`strlen`, `memcpy`, `_strnicmp`) point at MSVCRT's cdecl implementations,
which is also what Windows' NTDLL exports for them.

| NTDLL+ | 32-bit image (PE32 at 0xFFF00000) |
|---|---|
| 0x0000 | headers; export data directory at optional header + 96 |
| 0x1000 | export directory, function/name/ordinal tables, names |
| 0x7000 | service table (one thunk per export) |
| 0x7FF0 | `add esp, 4; jmp [0xFFF07000 + eax*4]` |
| 0x8000 | 16-byte stubs, one per export |

## The next two stops

With the table in place, the broker resolved everything and started its
GPU process. The child then ended at once, with exit code 0, and the parent
logged:

```
WARNING: Failed to launch gpu subprocess @SB::LA::SpawnTarget (Error:-2147024878)
```

-2147024878 is 0x80070012, `HRESULT_FROM_WIN32(ERROR_NO_MORE_FILES)`, an odd
error for starting a process. The API trace showed where it came from: the
broker asked for the child's PEB address (`NtQueryInformationProcess`, which
now goes through the new export), then called `ReadProcessMemory` on the PEB,
then `GetLastError`, then `TerminateProcess(child, 0)`. In a 32-bit process,
`ReadProcessMemory` was still answered by a handler from OTW's Windows 95
days, written when only one process could exist: nothing to read, fail with
ERROR_NO_MORE_FILES. The 64-bit path had long since sent it to the other
process. Now the 32-bit one does too. While it was there, a 32-bit NT
program's PEB also got its `ImageBaseAddress` (PEB + 8). The broker reads it
next and checks for `MZ` at that address, and it had been 0.

With that fixed, the GPU process starts and keeps running. The browser
process now stops about five seconds in, in xul.dll:

```
[module] GetProcAddress(0xbec80000, DWriteCreateFactory) not found
guest execution failed: guest execution error: unhandled CPU interrupt 3 at 0x11fef8e5
```

The `int3` follows a store to `gMozCrashReason`, and the string it stores
reads `MOZ_CRASH(Could not initialize gfxPlatformFontList)`. OTW's
DirectWrite exists only for 64-bit programs. That is #207. One more thing
showed up along the way: Firefox's launcher process now gets far enough to
read the child's NTDLL export table and the `NtMapViewOfSection` stub, then
gives up because OTW cannot map a section into another process (#208). The
launcher handles this, reports it, and the first process carries on as the
browser.

On bare metal (a mini2 VM, x86_64 kernel, Firefox started from the Menu)
the picture is the same. The launcher's child runs 0 ms, as the launcher
ends it. The GPU process now starts and runs for 299 ms (89,262 system
calls) instead of being terminated. The browser process runs 2,347 ms,
678,697 system calls and 54 threads, up from 602,786 calls and 51 threads,
and then stops at the same `int3`:

```
[eh] at xul.dll+0x114f8e4
[eh] unhandled exception 0x80000003 at 0x11fef8e4; this program has performed an illegal operation and will be shut down
OTW kernel: C:\Program Files\Mozilla Firefox\firefox.exe ran 2347 ms, 678697 system calls, 54 threads
```

There is no access violation at 0 any more. It still dies before its first
window, waiting now on a 32-bit DirectWrite (#207).

```mermaid
flowchart LR
    A["broker: NTDLL exports<br/>NULL, calls 0"] -- "PE32 export table,<br/>WOW64-shaped stubs" --> B["GPU process ended:<br/>0x80070012"]
    B -- "ReadProcessMemory to the child,<br/>PEB.ImageBaseAddress" --> C["GPU process runs"]
    C --> D["MOZ_CRASH: Could not initialize<br/>gfxPlatformFontList (#207)"]
```

## What it teaches

- When a program walks your export table itself, it may want more than
  addresses. The Chromium sandbox reads the *bytes* at those addresses and
  checks them against the shape of a real Windows system call stub, so the
  stub has to look right even where its tail never runs.
- A mode switch can be replaced by an ordinary jump when the thing behind
  it is a function call. The only work `Wow64SystemServiceCall` has to do
  here is fix up the stack.
- Old shortcuts last. "There is only one process, so ReadProcessMemory
  fails" was true when it was written, and it hid as ERROR_NO_MORE_FILES
  inside an HRESULT, two layers up.
