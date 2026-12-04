---
title: "A function KERNEL32 does not have: VLC, WaitOnAddress, and a condition variable that was never looked up"
date: 2026-12-04
issue: [126]
tags: [kernel32, debugging, msvcrt, user32, qt]
description: "VLC 3.0.24 crashed at a null call in libvlccore's DllMain because OTW answered GetProcAddress(kernel32, \"WaitOnAddress\") where Windows says no. VLC's Windows 8 branch skips looking up InitializeConditionVariable, then calls it. Being more generous than Windows was the bug."
---

OTW is an operating system that runs unmodified Windows programs on its own
kernel by reimplementing the Win32 API. A user installed VLC media player
3.0.24 (64-bit) through OTW's App Center; the installer finished, but
starting `vlc.exe` ended at once with a message box: *vlc.exe exited with
code 3221225477*, that is `0xC0000005`, an access violation.

This post follows that crash to its cause, and then the two smaller gaps
behind it that kept VLC's window from appearing. The first is the
interesting one: OTW did not lack anything. It had a function that the real
KERNEL32.dll does not export, and VLC depends on not finding it.

## Reproducing it without the GUI

OTW has a headless runner that executes the same Win32 code as the
bare-metal kernel on a CPU emulator, against a host folder standing in for
drive C:. The test installs VLC the way a script would, with the NSIS
installer's silent switch (`vlc-3.0.24-win64.exe /S`), then starts
`C:\Program Files\VideoLAN\VLC\vlc.exe`. With `OTW_TRACE_FAULTS=1`:

```
[module] GetProcAddress(0xfff10000, GetThreadUILanguage) not found
[module] GetProcAddress(0xfff00000, wine_get_version) not found
[stub] ADVAPI32.dll!CryptGenRandom returns 0x0 (Zero)
[dep] code was to run in data at 0x0
[eh] access violation executing 0x00000000 at 0x00000000 (thread 4100, rsp 0x1ffdf8, [rsp] 0x100f0ea1)
[eh] unhandled exception 0xc0000005 at 0x0
```

A call to address 0. The return address on the stack, `0x100f0ea1`, is the
only clue to who made it.

## Finding the caller

OTW's 64-bit processes live in a 32-bit address space, so a DLL linked at
0x140000000 is loaded low and relocated. `vlc.exe` imports `libvlc.dll`,
which imports `libvlccore.dll`; the first went to 0x10000000 and
`libvlccore.dll` right after it, at 0x10040000. The return address is then
RVA 0xB0EA1 in `libvlccore.dll`, or 0x1400B0EA1 in a disassembly at its
preferred base:

```
1400b0e94:  lea    rcx,[rip+0x22599d]       # 0x1402d6838
1400b0e9b:  call   QWORD PTR [rip+0x225987] # 0x1402d6828   <- calls 0
1400b0ea1:  mov    rcx,QWORD PTR [rip+0x203888]
```

An indirect call through a global function pointer at 0x1402D6828. The
pointer is written in only one place in the whole DLL:

```
1400b0f55:  lea    rdx,[rip+0x10ca9e]       # "InitializeConditionVariable"
1400b0f5c:  mov    rcx,r12                  # GetModuleHandleW(L"kernel32.dll")
1400b0f5f:  call   rbp                      # GetProcAddress
1400b0f64:  mov    [rip+0x2258bd],rax       # 0x1402d6828
```

and that block is reached only when one of three earlier lookups fails:

```
lea  rdx, "WaitOnAddress"        ; call GetProcAddress ; je 1400b0f55
lea  rdx, "WakeByAddressAll"     ; call GetProcAddress ; je 1400b0f55
lea  rdx, "WakeByAddressSingle"  ; call GetProcAddress ; je 1400b0f55
; all three found: TlsAlloc, InitializeCriticalSection x2,
; then call [InitializeConditionVariable]   <- never looked up
```

This is VLC 3's `DllMain` in `src/win32/thread.c`. Built to run on Windows
XP, it cannot import the Vista and Windows 8 synchronisation functions, so
it looks them up. When `WaitOnAddress` and its two partners are missing it
builds its own fallback and, in the same branch, looks up the Vista
condition variable functions. When they are found, it goes straight on and
calls `InitializeConditionVariable` through a pointer nobody set.

```mermaid
flowchart TD
    A["DllMain(DLL_PROCESS_ATTACH)"] --> B["h = GetModuleHandle(L&quot;kernel32.dll&quot;)"]
    B --> C{"GetProcAddress(h, WaitOnAddress),<br/>WakeByAddressAll, WakeByAddressSingle"}
    C -- "any NULL (Windows: always)" --> D["fallback wait tables<br/>LOOKUP(InitializeConditionVariable)<br/>LOOKUP(SleepConditionVariableCS)<br/>LOOKUP(WakeAllConditionVariable)"]
    C -- "all found (OTW before the fix)" --> E["skip the lookups"]
    D --> F["TlsAlloc, InitializeCriticalSection"]
    E --> F
    F --> G["InitializeConditionVariable(&super_variable)"]
    G -- "pointer set" --> H["libvlccore loads"]
    G -- "pointer NULL" --> X["call 0: 0xC0000005"]
```

## Why it works on Windows

On Windows the "all found" branch never runs, because KERNEL32.dll does
not export `WaitOnAddress`, `WakeByAddressAll` or `WakeByAddressSingle`.
They live in KernelBase.dll and are reached through the API set
`api-ms-win-core-synch-l1-2-0.dll`; the documentation's "DLL" line names
that API set, not KERNEL32. `GetProcAddress(GetModuleHandle(L"kernel32.dll"),
"WaitOnAddress")` returns NULL on every version of Windows, so VLC always
takes the fallback branch, and the bug in its Windows 8 branch is never
seen. (VLC 4 looks the functions up in the API set instead.)

OTW implements its system DLLs in Rust, and its module handles were
generous: `GetModuleHandle("KERNELBASE.dll")` and
`GetModuleHandle("api-ms-win-core-synch-l1-2-0.dll")` returned KERNEL32's
own handle, and `GetProcAddress` on that handle served anything OTW
implements under KERNEL32's name. That was added for Rust's `parking_lot`
(Firefox's `xul.dll`), which asks the API set for `WaitOnAddress` and must
find it. The same answer, given to a program asking KERNEL32, was wrong.

## The fix

KERNELBASE is now a module of its own, with its own handle: in a 64-bit
process a page of PE headers right above KERNEL32's image (programs read
headers at a module handle), in a 32-bit one a synthetic handle like the
other system DLLs'. The API sets that KERNEL32 serves resolve to it, both
in `GetModuleHandle` and in `LoadLibrary`. Calls through KERNELBASE still
reach the same Rust functions, at the same addresses as through KERNEL32.

`GetProcAddress` on KERNEL32's handle now refuses the three functions that
Windows' KERNEL32 does not export, with `ERROR_PROC_NOT_FOUND`; on
KERNELBASE's they are there, so `parking_lot` is unaffected:

| lookup | Windows | OTW before | OTW after |
|---|---|---|---|
| `GetProcAddress(kernel32, "WaitOnAddress")` | NULL (127) | found | NULL (127) |
| `GetProcAddress(api-ms-win-core-synch-l1-2-0, "WaitOnAddress")` | found | found | found |
| `GetModuleHandle("api-ms-win-core-synch-l1-2-0.dll") == GetModuleHandle("kernel32.dll")` | no | yes | no |
| `GetProcAddress(kernel32, "InitializeConditionVariable")` | found | found | found |

A unit test pins each row for 32- and 64-bit processes, without VLC.

## What came after the crash

With `libvlccore` loaded, VLC got further and stopped twice more, each time
on something OTW lacked rather than had:

- **`_wfindfirst` / `_wfindnext`.** VLC finds its 300-odd plugins with
  MinGW-w64's `opendir`/`readdir`, which sit on MSVCRT's `_wfindfirst`,
  `_wfindnext` and `_findclose`. OTW had none of them; the stub returned 0,
  which for `_wfindfirst` is a valid search handle and for `_wfindnext`
  means "another entry". VLC would have read garbage forever. They are now
  implemented on KERNEL32's FindFirstFile, filling MSVCRT's 64-bit
  `_wfinddata64i32_t` (64-bit times, a 32-bit size, the name at offset 36).
  VLC then reports `plug-ins loaded: 492 modules`.
- **`UpdateLayeredWindow`.** VLC's interface is Qt 5, which checks USER32
  for the layered-window functions as it starts and gives up without them:
  `This version of Windows is not supported (User32.dll is missing the
  symbols 'SetLayeredWindowAttributes', 'UpdateLayeredWindow')`, then
  `abort()`. OTW now has `UpdateLayeredWindow` and
  `UpdateLayeredWindowIndirect` (move and size the window, copy the picture
  from the source DC; OTW composes windows opaque, so alpha is not applied)
  and `GetLayeredWindowAttributes`.

Small ones on the way: `CryptGenRandom` (VLC's random bytes),
`IsValidLanguageGroup` (Qt's font setup), MSVCRT's `_flsbuf`/`_filbuf`,
which MinGW's `putc` and `getc` macros call when the `FILE`'s count runs
out (VLC's log lines to stderr), and `_stat64` (without it VLC reported
its configuration file as read-only).

With these, VLC shows its main window, on the headless test runner and on
OTW booted in a VM, started from the Start menu. The first-start dialog
over it ("Privacy and Network Access Policy") did not react to its
Continue button. That turned out to be a separate story about Qt and a
message hook OTW never called; it has
[a post of its own](2026-12-04-qt-wakes-itself-from-a-hook.md).

## What it teaches

- A compatibility layer can be wrong by having *more* than Windows. Programs
  that support old Windows versions probe with `GetProcAddress` and take
  different paths on the answer; the path Windows never takes is the one
  nobody tested. Where a function lives (KERNEL32, KernelBase, an API set)
  is part of the contract, not a detail.
- A return address in a relocated DLL is easy to place: subtract the load
  base, add the preferred base, and disassemble around it. The write to the
  pointer that was called, found by searching the disassembly for its
  address, led straight to the branch.
- A stub that returns 0 is not always a harmless failure: for
  `_wfindfirst` it is success.
