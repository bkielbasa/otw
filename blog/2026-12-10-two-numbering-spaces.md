---
title: "Two numbering spaces: an inherited event the child had but never saw, and what makes a child a helper"
date: 2026-12-10
issue: [296]
tags: [processes, kernel32, concurrency, testing]
description: "An event, mutex or semaphore made inheritable in its Create call never reached the child, and one made inheritable later reached it but was ignored there: the child skipped any handle below the kernel objects' first number. Fixing it also meant deciding what makes a 64-bit child a browser's helper: a channel, not a signal."
---

OTW runs unmodified Windows programs on its own kernel. A Windows process
can hand its handles down: a handle marked *inheritable* is copied, at the
same number, into every child started with `CreateProcess(...,
bInheritHandles = TRUE, ...)`. The child is usually told the number on its
command line (`--cancel-event=0x1a4`) and uses it as if it had opened the
object itself. There are four ways to mark a handle:

| How | Example |
|---|---|
| `SECURITY_ATTRIBUTES.bInheritHandle` in the call that makes it | `CreateEvent(&sa, ...)`, `CreatePipe(&r, &w, &sa, 0)` |
| `bInheritHandle` of an `Open*` call | `OpenMutex(SYNCHRONIZE, TRUE, name)` |
| `SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT)` | after the fact |
| `DuplicateHandle` into the same process with `bInheritHandle = TRUE` | an inheritable copy of a private handle |

## The symptom

#291 had just taught OTW to share an event, mutex or semaphore between
processes: `DuplicateHandle` into another process, `SetHandleInformation`
or a `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` moved the object's state into
`kobj`, the kernel objects every process sees. The first way in the table
was left out on purpose (#296), and so were the second and fourth.

So a parent doing the textbook thing,

```c
SECURITY_ATTRIBUTES sa = { sizeof sa, NULL, TRUE };
HANDLE cancel = CreateEvent(&sa, TRUE, FALSE, NULL);
CreateProcess(..., TRUE /* bInheritHandles */, ...);
```

started a child that had nothing at that number: its `SetEvent` on the
cancel event returned TRUE and set nothing (OTW's `SetEvent` takes a handle
it does not know for one it has nothing to do for), and the parent waited
on.

## Tracking it down

The unit test for the fix started a child (Rust code standing in for a
program, with its own process id and Win32 state, as the runners start
one) after making seven handles in the parent, one per way to mark it, and
one not marked at all. The child records which numbers it owns, then sets
the events, releases the semaphore and takes the mutex; the parent then
looks at each object.

Making the Create calls share the object was the expected part. The
surprise came from the handle made inheritable with `SetHandleInformation`,
the path #291 already had: `kobj` said the child owned it, at the right
number, but the child's `SetEvent` on it changed nothing. With the line
that fixes it taken out, the test fails at the first event the parent
looks at:

```
assertion `left == right` failed: 0x201: set by the child
  left: 258      (WAIT_TIMEOUT)
 right: 0        (WAIT_OBJECT_0)
```

OTW has two numbering spaces for handles:

```
0x0000_0200 ..  each process's own: events, mutexes, semaphores, threads,
                processes, files (SharedState::alloc_handle)
0x00A0_0000 ..  kobj's: pipes, sections, jobs, tokens, and handles one
                process gave another (kobj::FIRST_HANDLE)
```

An object the parent shares keeps the number the parent already gave it
(programs hold that number), so it lives in `kobj` under a number from the
*first* space. A child inherits it at that number. But a process learns
about a shared event lazily: the first time it uses a handle it does not
know, `adopt` asks `kobj` whether it is a shared event, mutex or
semaphore, and to keep the common case (a handle that is nothing of the
kind) off the shared lock, it first skipped every number below
`FIRST_HANDLE`:

```rust
if shared.sync.objects.contains_key(&handle)
    || shared.sync.shared.contains_key(&handle)
    || handle < crate::win32::kobj::FIRST_HANDLE
{
    return;
}
```

That holds for every handle `DuplicateHandle` gives another process (they
get fresh `kobj` numbers), which is what #291's tests covered. It is false
for exactly one case: an inherited handle, whose number is the parent's.

```mermaid
sequenceDiagram
    participant P as Parent
    participant K as kobj
    participant C as Child
    P->>P: CreateEvent(&sa inherit) = 0x204 (own number)
    P->>K: share 0x204, mark inheritable
    P->>K: CreateProcess(bInheritHandles)
    K->>K: duplicate (parent, 0x204) to (child, 0x204)
    C->>C: SetEvent(0x204)
    Note over C: before: not mine, not known shared,<br/>0x204 below FIRST_HANDLE: unknown,<br/>TRUE, and nothing set
    Note over C: now: the child's state starts<br/>knowing 0x204 is shared
    C->>K: set event (pid C, 0x204)
    K-->>P: WaitForSingleObject(0x204) = WAIT_OBJECT_0
```

## The fix

- **The Create and Open calls mark the handle.**
  `CreateEvent/Mutex/Semaphore` (and the `Ex` forms, which call them) read
  `SECURITY_ATTRIBUTES.bInheritHandle` (at offset 8 in a 32-bit program, 16
  in a 64-bit one, the same reader `CreatePipe` uses), and `Open*` its
  `bInheritHandle`; when set, the object is shared and the handle marked
  inheritable in `kobj`, as `SetHandleInformation` does. A same-process
  `DuplicateHandle` asking for an inheritable copy shares the object and
  gives the copy a number of its own.
- **The child knows what it inherited.** `spawn::prepare` already copied
  every inheritable `kobj` handle at its number; it now notes which of them
  are events, mutexes or semaphores, and the child's state starts with
  them in its table of shared objects, so the lazy path is not needed for
  them.

## What makes a child a helper

Sharing those objects through `kobj` had a side effect the previous agent
spotted. OTW's runners lend the headless test script (the keys and clicks
a test types) to the program the user started; a browser's content
processes, which never take input, must not take it. `spawn::is_helper`
tells them apart, and `git log -S` shows where its rule came from: Firefox
support in November, when a 64-bit child of a 64-bit parent "with handles
to share" ran alongside its parent instead of inside the `CreateProcess`
call, because a browser and its content processes talk through pipes
while both run. The test was "inherits at all, and the parent has any
inheritable `kobj` handle". At the time only pipes, sections and files
could be one.

Now every inheritable event, mutex and semaphore is one too. A 64-bit
program that hands a cancel event to a 64-bit program it starts in its
own right would have made it a helper: no scripted input, a read-only
registry on the Linux runner, no idle exit. So `is_helper` now says what
it meant: a **channel** (a pipe, a section, a file) makes a helper; a
**signal** (an event, mutex or semaphore) does not, since a program in its
own right is handed those just as often. For Firefox nothing changes: its
content processes get their IPC pipe in the handle list, and the sandbox's
"broker alive" mutex arrives by `DuplicateHandle`, not inheritance.

```mermaid
flowchart TD
    A[CreateProcess] --> B{64-bit parent and child,<br/>bInheritHandles, not ShellExecute?}
    B -- no --> N[a program in its own right:<br/>lent the scripted input]
    B -- yes --> C{inherits a pipe, section<br/>or file of its parent?}
    C -- yes --> H[helper: no scripted input]
    C -- "no (only events, mutexes,<br/>semaphores, or nothing)" --> N
```

## How it is tested

Two unit tests in `spawn.rs`, through `CreateProcessA` with OTW's real
`spawn::prepare` and a child running on a thread of its own:

- the seven-handle test above: the child owns the six marked handles at
  the parent's numbers and sees them as inheritable in turn, but not the
  one created with `bInheritHandle = FALSE`; its `SetEvent`s are seen by
  the parent (also through the original of the duplicated one), its
  `ReleaseSemaphore` counts once, and the mutex it took and never released
  is `WAIT_ABANDONED` to the parent once the child ends;
- `is_helper` for a 64-bit parent with only an inheritable event and
  mutex (no helper, for "inherit all" and for a handle list naming them),
  then with an inheritable pipe as well (a helper, both ways), and never
  for a 32-bit child.

Files, process and thread handles do not follow the inheritance flag yet
(#298, #299), and a non-inheritable same-process `DuplicateHandle` of an
event still returns the same number (#300).

## What it teaches

A fast path that skips "numbers that cannot be ours" is only as good as
the rule that hands out numbers. The rule had an exception (an object
shared late keeps its first number), and inheritance is the one
mechanism that carries such a number unchanged into another process. A
heuristic built on "what kinds of handles exist" has the same weakness:
`is_helper`'s test was right while only channels could be inherited, and
needed to say so the day signals could be too.
