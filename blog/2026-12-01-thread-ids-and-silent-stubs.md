---
title: "Thread 3 of which process? System-wide thread ids, and stubs that say what they hid"
date: 2026-12-01
issue: [86, 88]
tags: [kernel32, processes, firefox, debugging, testing, sandbox]
description: "Per-process thread numbers made OpenThread open the caller's own thread, and a bare-metal stub switch hid missing functions behind a bare 0: why both needed system-wide answers."
---

Two loose ends came out of the about:support investigation (#69, see
[the post on the two runners](2026-12-01-two-runners-one-stub.md)). Both
are about something OTW got "locally right" and globally wrong.

## Part 1: thread 3 of which process?

### The symptom

Firefox's about:support lists every process with its threads, their
names and CPU times. It gets them through `ChromeUtils.requestProcInfo()`,
which does what Task Manager-like tools do on Windows:

```
NtQuerySystemInformation(SystemProcessInformation)   -> every process, every thread id
for each thread of a child process:
    OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, tid)
    GetThreadTimes(handle, ...)
    GetThreadDescription(handle, ...)
```

The headless runner's trace (parent process, thread 112) showed the ids it
asked for:

```
api kernel32.dll!OpenThread ... args=[00000040, 00000000, 00000015] t=112
api kernel32.dll!OpenThread ... args=[00000040, 00000000, 00000001] t=112
api kernel32.dll!GetThreadTimes ... args=[000004a1, ...]
```

Thread 1. OTW numbered threads per process: every process's first thread
was 1, the next 2, and so on. A child's thread 1 and the parent's thread 1
had the same id, and `OpenThread`, which looked the id up among the
caller's own threads, cheerfully handed the parent a handle to *its own*
first thread. about:support showed the parent's thread names and times
under the content process.

### What Windows promises

On Windows, process ids and thread ids come from one namespace (the
kernel's handle table for client ids, `PspCidTable`). An id is a multiple
of 4 and, while the object lives, names exactly one process or thread in
the whole system. That is why `OpenThread` takes only an id, no process:
the id is enough. Programs rely on it in more places than `OpenThread`:
`PostThreadMessage` to another process's thread, Toolhelp32's
`THREADENTRY32` with its owner pid, `GetWindowThreadProcessId`,
`AttachThreadInput`, debuggers, crash reporters.

```mermaid
flowchart LR
    subgraph before["Before: per-process numbers"]
        P1["parent<br/>threads 1, 2, 3"]
        C1["content process<br/>threads 1, 2, 3"]
        O1["OpenThread(3)"] -->|"looks among the caller's threads"| P1
    end
    subgraph after["After: one counter for processes and threads"]
        P2["parent (pid 0x1004)<br/>its threads: ids of the same counter"]
        C2["content (pid 0x10c0)<br/>its threads: ids of the same counter"]
        O2["OpenThread(a content thread id)"] -->|"registry: that id belongs to 0x10c0"| C2
    end
```

### The fix

A small registry (`win32::tid`) now hands out every id, process and
thread alike, from one counter (`0x1000 + 4n`, which is where OTW's process
ids already came from), and remembers which process each live thread
belongs to. The runners no longer invent ids: both the headless runner and
the bare-metal kernel ask the subsystem for the first thread's id and for
each new one (two new `SystemCalls` methods), so the same number appears
in `GetCurrentThreadId`, the TEB's `ClientId` (whose `UniqueProcess`, by
the way, was a hard-coded 1 and is now the pid), `CreateThread`'s
`lpThreadId`, the thread lists of `NtQuerySystemInformation` and
Toolhelp32, the logs and the window owners.

The harder part was the code that *knew* the first thread was 1. Thread
1's TLS slots lived in a separate table, `Sleep` took a shortcut when
"thread 1" was alone, `CoGetApartmentType` reported the main STA for
thread 1, and a parent that set a token on its suspended child's first
thread (Chromium's sandbox broker does) stored it under thread 1 of the
child. All of those now ask the process for its own first thread, and the
registry gives a process its first-thread id whoever asks first: the
child as it starts, or the parent before that.

### OpenThread across processes, and who may

With global ids, `OpenThread` of another process's thread can find the
right thread, so it opens it, but not for anyone. A thread's security is
its process token's default: the DACL gives everything to the process's
user (or to Administrators when the process is elevated) and to SYSTEM,
and the mandatory label stops a lower integrity level from anything but
looking. OTW models just that:

| Caller | `THREAD_QUERY_LIMITED_INFORMATION` | `THREAD_SET_INFORMATION` |
|---|---|---|
| same user, same level | yes | yes |
| same user, low integrity | yes (looking is not writing up) | `ERROR_ACCESS_DENIED` |
| another user | `ERROR_ACCESS_DENIED` | `ERROR_ACCESS_DENIED` |
| sandboxed (restricted token, restricting SID NULL) | `ERROR_ACCESS_DENIED` | `ERROR_ACCESS_DENIED` |

The handle is signalled when the thread ends (so a `WaitForSingleObject`
on it works), `GetThreadId` returns the id, and `GetThreadTimes` reports
when its process started. While at it, `PostThreadMessage` to another
process's thread now lands in that thread's queue in that process,
instead of in the poster's own queue.

## Part 2: stubs that say what they hid

The same investigation found that the bare-metal kernel runs every
program with `OTW_STUB_MISSING=1`: a 64-bit program that calls a function
OTW lacks gets 0 back and goes on. The only trace was a `[stub]` line in
the serial log. Firefox had silently received 0 from four functions, and
for two of them 0 meant success:

| Function | Returns | What 0 meant |
|---|---|---|
| `OpenThread` | HANDLE | NULL: failure, fine |
| `CreateTransaction` | HANDLE | NULL: failure, fine |
| `DeriveAppContainerSidFromAppContainerName` | HRESULT | S_OK, with no SID |
| `RegCreateKeyTransactedW` | LSTATUS | ERROR_SUCCESS, with no key (#85) |

### Keep stubbing, but not silently

Making bare metal stop at the first missing function, like the runner,
would turn "Firefox's profile import is a little off" into "Firefox
vanished". For a desktop user, limping on is better. So the decision
(recorded in `src/win32/stubs.rs`) is to keep stubbing on bare metal, and
change two things.

**The value.** A stub cannot know the signature of a function nobody
implemented, but the name often says enough. The stub now returns a
failure of the function's kind when it is known: a short reviewed table
(`DeriveAppContainerSidFromAppContainerName` returns an HRESULT,
`GetNamedSecurityInfo` a Win32 error code, `CoTaskMemAlloc` a pointer)
and families whose return type is uniform: NTDLL's `Nt*`/`Zw*`/`Ldr*` and
`BCrypt*` give `STATUS_NOT_IMPLEMENTED`, the registry's `Reg*` (but not
`Register*`), ETW's `Event*`, `Net*` and `Wlan*` give
`ERROR_CALL_NOT_IMPLEMENTED`, `Dll*` entry points, `Wer*` and `Dwm*` give
`E_NOTIMPL`, cfgmgr32's `CM_*` `CR_CALL_NOT_IMPLEMENTED`. Everything else
gets 0 and `SetLastError(ERROR_CALL_NOT_IMPLEMENTED)`: FALSE, NULL, a
failure for most of the Win32 API. Only 64-bit code is stubbed: the
caller removes the arguments there, while a 32-bit `stdcall` function
removes its own, and how many there are is unknown.

```mermaid
flowchart TD
    A["64-bit program calls dll!Function<br/>that OTW lacks"] --> B{"OTW_STUB_MISSING?"}
    B -- "no (headless runner default)" --> X["program ends:<br/>unimplemented import dll!Function"]
    B -- "yes (bare metal)" --> K{"kind known?<br/>table, then name family"}
    K -- "HRESULT" --> H["E_NOTIMPL"]
    K -- "NTSTATUS" --> N["STATUS_NOT_IMPLEMENTED"]
    K -- "Win32 error code" --> W["ERROR_CALL_NOT_IMPLEMENTED"]
    K -- "unknown, BOOL, handle, pointer" --> Z["0 + last error 120"]
    H & N & W & Z --> R["recorded per process;<br/>first call logged;<br/>OTW_STUB_REPORT line"]
    R --> E["at process end:<br/>summary in the serial log"]
```

**The record.** Both runners now hand a missing function to the subsystem
(`SystemCalls::missing`), which records it per process, logs the first
call with the value it chose, appends a line to the file
`OTW_STUB_REPORT` names (as it happens, so that a run that is killed still
tells), and prints a summary when the process ends, in this form (from
the unit test that pins it):

```
[stub] firefox.exe ended; functions OTW lacks that it called (stubbed): 2
[stub]   kernel32.dll!OpenThread x3
[stub]   ktmw32.dll!CreateTransaction x1
```

### A test that fails on new ones

`make test-real` now runs the real-program tests the way bare metal runs
programs: every installer test (Firefox, IE5, IrfanView 32 and 64,
Notepad++, NotepadNext, the VC++ runtime) holds a `stubs::Watch` that
turns stubbing on and, when the test ends, fails if any process needed a
function missing from the reviewed list `tests/stubs-allowed.txt`. A new
test, `firefox_start`, runs Firefox itself in the headless runner for 150
seconds with a report file and checks the same list. Today the list is
empty: in those runs no program calls a function OTW lacks. The two bad
ones Firefox reaches later on bare metal are being implemented (#85)
rather than allowed, and an entry needs a reason ("Firefox copes with the
failure") to be added.

Back on bare metal (a QEMU VM with Firefox 161 on drive C:), Firefox
started from the Run dialog on `about:support` filled every table; the
serial log named its processes by the new ids (`[Parent 4100, ...]`,
`[Child 4288, ...]`: 0x1004 and 0x10c0, multiples of 4 from the shared
counter), and the ten Firefox processes and the crash reporter it
started ended with no `[stub]` line at all.

## What it teaches

- Ids that are unique "here" are not ids. When the original has a global
  namespace, anything keyed by that id (opening, posting, tokens, logs)
  has to agree on it, and so does every place that quietly assumed "the
  first one is 1".
- Once an id names a thing in another process, opening it is an access
  decision. Model the target's security (user, integrity, restricted
  tokens), not the caller's convenience.
- A fallback that returns 0 is a guess about the return type. For HRESULT,
  NTSTATUS and LSTATUS functions it guesses "success", the worst possible
  answer. If you must stub, fail in the function's own vocabulary, and
  keep a record somebody reads, preferably a test.
