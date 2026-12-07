---
title: "The same C runtime for 32-bit callers: doubles on the x87 stack, and an errno that was never OTW's to set"
date: 2026-12-07
issue: [153, 160]
tags: [msvcrt, firefox, emulation, debugging, testing]
description: "32-bit Firefox stopped at its first call into the universal C runtime: OTW had the functions, written for 64-bit callers, and no way to reach them from 32-bit code. Reusing them meant laying out a cdecl stack as the x64 convention, and putting a double on the x87 stack with eight bytes of machine code. On the way, VLC's \"cannot open config file: No error\" turned out to be what Windows prints too."
---

OTW implements the Universal C Runtime (`ucrtbase.dll`, imported through
the `api-ms-win-crt-*` API sets) once, in Rust, for 64-bit programs. 32-bit
Firefox imports 414 distinct functions from the same API sets, and stopped
at the first one:

```
OTW kernel: firefox.exe failed: api-ms-win-crt-runtime-l1-1-0.dll!_initialize_onexit_table failed
```

The function was there. OTW's import table even said so: the 32-bit
argument count came from the UCRT's table, so the import counted as
implemented. But the 32-bit dispatch never sent a `ucrtbase` call to the
UCRT code; it fell through every other DLL's handler and failed.

Of the 414 names, only six were missing by name (`_wsplitpath_s`, and
five SSE2 maths helpers in Windows App SDK DLLs Firefox ships but does not
load at start). The real gap was the calling convention.

## Same functions, another convention

A 64-bit caller passes argument *i* in the *i*th register: RCX, RDX, R8,
R9 for integers, XMM0 to XMM3 for floating point, by position (a function
`f(int, double)` gets its int in RCX and its double in XMM1). The UCRT
code reads its arguments that way: `arg(1)` for the second integer,
`xmm(0)` for the first double. A result goes to RAX or XMM0.

A 32-bit caller (`cdecl`) pushes everything on the stack, four bytes a
slot, a `double` or a 64-bit integer taking two. It removes the arguments
itself afterwards. A 64-bit integer comes back in EDX:EAX, and a `float`
or `double` comes back on the x87 register stack, in ST0.

The earlier attempt (#146) had routed 32-bit UCRT calls through MSVCRT's
32-bit path, which widens each stack slot to one 64-bit argument. That
works for `strlen`. It does not for `_fseeki64(FILE *, __int64, int)`:
the offset's high half would be read as `origin`. And it cannot work for
`pow`, which takes four slots and must answer in ST0.

The fix keeps one implementation and adds a thin layer in front of it
(`src/win32/ucrt/x86.rs`). A function whose arguments are not all 32-bit
integers or pointers gets a signature, a short string such as `"iqi"` for
`_fseeki64` or `"dd"` for `pow` (the maths functions get theirs from the
table of maths functions OTW already had). The layer turns the caller's
slots into what the 64-bit code reads: two slots joined for a `q`, a `d`
or `f` placed in "XMM register *i*" of a view of the process's memory
(`Fp`, which answers `xmm(i)` from those values and keeps what the code
writes to XMM0). Every printf of the UCRT takes its options as an
`unsigned __int64` first, so `__stdio_common_vsprintf` is seven slots,
not six.

```mermaid
sequenceDiagram
    participant P as 32-bit caller
    participant N as bound code (x87)
    participant T as import thunk
    participant X as ucrt::x86::call
    participant U as ucrt::call (the 64-bit code)
    P->>N: push y (2 slots), push x (2 slots), call pow
    N->>N: copy the caller's six slots
    N->>T: call
    T->>X: system call: slots [xlo, xhi, ylo, yhi]
    X->>X: signature "dd": XMM0 = x, XMM1 = y
    X->>U: pow(args [0, 0]) through Fp
    U-->>X: XMM0 = x^y
    X-->>T: EDX:EAX = the double's bits
    T-->>N: ret
    N->>N: push edx, push eax, fld qword [esp]
    N-->>P: ret, result in ST0
```

## A double for the x87 stack

Nothing in OTW's system-call return path writes the x87 registers, on
Unicorn or on the bare-metal kernel. (The older C library code had a
`fpu_result` field "the CPU backend loads"; no backend ever did.) Adding
it to both backends means editing the saved FPU state: the top-of-stack
field of the status word, the tag word, and an 80-bit register.

There is a way that needs neither backend. OTW can already bind an import
to a few bytes of machine code instead of the system call, and that code
may end with a jump to the system call for the part it cannot do itself
(`EnterCriticalSection` works so). For a function with a floating-point
result the import is bound to this:

```nasm
push dword [esp+0x18]   ; six times: a copy of the caller's slots 1..6
...
call .syscall           ; the function, which leaves the bits in EDX:EAX
add  esp, 0x18
push edx
push eax
fld  qword [esp]        ; (fld dword [esp] for a float)
add  esp, 8
ret
.syscall:
jmp  <the import's system call>
```

The copy is there because the system call reads its arguments above its
own return address; the `call` pushes one more, so the slots have to be
pushed again below it. Six slots is more than any such function takes
(`fma` takes six); what lies beyond a shorter argument list is the
caller's frame, read and not used. The same code is bound for imports
resolved at load time, for the imports of DLLs loaded later, and for
`GetProcAddress`.

MSVC's `_libm_sse2_pow_precise` and its siblings need none of this: in
32-bit code they take XMM0 and XMM1 and answer in XMM0, exactly the 64-bit
code's own convention.

## A 32-bit UCRT program of OTW's own

`UCRT32.EXE` (`scripts/guests/ucrt32.c`, built with llvm-mingw for i686,
whose C library imports the `api-ms-win-crt-*` sets as MSVC's does) checks
each of these: a start-up initialiser in `.CRT$XCU` that `_initterm` must
run, `pow`, `sqrt`, `atan2` and `strtod` on the x87 stack, `snprintf`
with a double and a `long long` in a 32-bit `va_list`, `_strtoi64`,
`_i64toa` and `lldiv` with 64-bit integers, a `qsort` callback,
`_wsplitpath_s`, `_fseeki64`, and errno per thread. Each failed check sets
a bit of the exit code. Its first run in the headless runner stopped at
`_strtoi64`, the UCRT's other name for `strtoll`, which OTW knew only in
its 64-bit MSVCRT. With that alias it prints `ucrt32 done: 0`.

32-bit Firefox now runs the C runtime start-up of `firefox.exe`, mozglue
and the next DLL (`_initialize_onexit_table`, `_initterm_e`, `_initterm`)
and stops in a DLL initialiser at `QueryUnbiasedInterruptTime`, a kernel
function OTW has only on its 64-bit path (#166). `default-browser-agent.exe`
gets to its `main` and starts Firefox.
On the bare-metal kernel (QEMU on mini2, started from the Run dialog) it
is the same: `UCRT32.EXE exited with 0`, and `firefox.exe` makes the same
274 system calls before the same missing entry point.

## "cannot open config file: No error"

#160 was filed from VLC's first start under OTW:

```
main libvlc error: cannot open config file (C:\Users\admin\AppData\Roaming\vlc\vlcrc): No error
```

VLC prints this only when `errno` is not `ENOENT` after the open fails, so
the issue assumed a 64-bit `_wopen` that failed without setting errno. A
trace of every API call VLC made (`OTW_TRACE_API=1`, 713,000 lines) showed
no `_wopen` at all. VLC's messages before its logger module loads are
queued and printed later in one burst, so the two lines sit next to each
other in the output with nothing between them; the open itself happened
thousands of calls earlier:

```
api SHELL32.dll!SHGetFolderPathW   ... CSIDL_APPDATA
api msvcrt.dll!_errno              <- widen_path: errno = 0
api KERNEL32.dll!MultiByteToWideChar (x2)
api KERNEL32.dll!CreateFileW       ... OPEN_EXISTING   -> INVALID_HANDLE_VALUE
api msvcrt.dll!free
api msvcrt.dll!_errno              <- config_OpenConfigFile: errno != ENOENT?
api msvcrt.dll!_errno              <- vlc_strerror_c(errno)
```

VLC 3.0's Windows `vlc_open` calls `CreateFileW` itself and returns -1
when it fails, without touching errno; the helper that converts the path
first sets `errno = 0`. No C runtime sees the failure, so on Windows too
errno is 0 and VLC prints "No error". OTW was doing what Windows does.

The same hunt turned up three things OTW did differently from Windows:

- **32-bit MSVCRT had two errnos.** Its `_errno` came from the older C
  library code, a variable of its own, while the functions MSVCRT hands on
  to the UCRT code wrote the UCRT's. And the older library's `fopen` set
  neither. A 32-bit MinGW program's failed `fopen` left errno 0.
- **errno was one variable for the whole process.** Windows' C runtimes
  keep it per thread. Now each thread gets its own `errno` and `_doserrno`
  on first use, shared by every C runtime of the process, and freed when
  the thread ends.
- **Only four Win32 errors had an errno, and `_doserrno` was never set.**
  The failing file calls now set both from the Win32 error with the C
  runtime's own `_dosmaperr` table (ERROR_SHARING_VIOLATION is EACCES,
  ERROR_ALREADY_EXISTS is EEXIST, an error the table does not list is
  EINVAL).

## What it teaches

- A trace that looks like it shows cause and effect may be a replay: VLC's
  early messages are printed long after they were made. Find the call
  whose arguments match (here the path passed to `CreateFileW`), not the
  call printed next to the message.
- Before fixing an emulation to give the "right" answer, find out what the
  real system answers. Here it was the same wrong-looking line.
- One implementation, two conventions: a small table of signatures and a
  memory view with stand-in registers let 32-bit callers use code written
  for 64-bit ones, without a second copy to keep in step.
