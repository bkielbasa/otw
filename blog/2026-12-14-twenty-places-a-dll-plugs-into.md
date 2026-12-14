---
title: "Twenty places a DLL plugs into: what the rest of the Win32 core asked of sound, sockets, installers and COM"
date: 2026-12-14
issue: [399, 401]
tags: [architecture, performance, testing, com, audio, networking, installer]
description: "Registering Direct3D and GDI+ with OTW's Win32 core took four hooks. The other seven DLL families took twenty: a poll on every call, a wait that asks a socket, a window procedure, a WM_COMMAND, a job that calls the program back, a state that dies with the program. Each one is a place where the core used to name a leaf, and each became a question the core asks without knowing who answers."
---

OTW runs Windows programs on its own kernel. Its Win32 subsystem is one
crate, and the plan in #399 is to cut it in two: a core (KERNEL32, USER32,
GDI32, the loader, threads) and *leaves*, the DLL families a program may or
may not use (Direct3D, sound, WinSock, Windows Installer, COM's objects).
A leaf must be able to depend on the core; the core must not name a leaf.
The [first part](2026-12-14-a-dll-registry-that-keeps-the-order.md) put a
`Dll` trait and an explicit `register(...)` in place and moved the graphics
leaves behind it: they only had to answer calls.

This post is about the other seven families: sound, the installers, the
network, cryptography, the common controls, the shell's objects, and OLE's
objects. They were not only *called*. The core reached into them from
places that have nothing to do with a function call, and every such place
had to become a question.

## How the core named them

`scripts/module-deps.py --crates` counts every reference from a module of
the planned core to a module of a planned leaf. Before the registry there
were 272; after the graphics leaves, 233:

| leaf | references from the core | what they were |
|---|---:|---|
| audio | 27 | arg counts, calls, poll, busy, MessageBeep, CoCreateInstance, OLE32 methods |
| msi | 23 | by name, by ordinal, jobs, MSIEXEC.EXE's program, two states |
| net | 29 | ordinals, by-DLL fallback, `select`'s wait, `nt6` functions, the host's address |
| crypto | 15 | by name, `nt6` functions, Authenticode for the elevation prompt |
| comctl | 29 | ordinals, by name from any DLL, eight window procedures, GUI state |
| shell | 39 | OLE32 methods, four classes, OleCreate, ChooseColorA, a dialog's WM_COMMAND |
| com | 57 | OLE32 methods, three classes, a ProgID, 32-bit and 64-bit methods, WinRT activation |

The calls were the easy part: batch 1 had shown that a leaf can take a
chain's place as long as every family it serves is keyed by its own DLL or
by names nobody else uses, and a test asks every leaf at every place to
prove it. What was new were the places that are not a call.

## Places that are not a call

```mermaid
flowchart LR
    subgraph core[Win32 core]
        A[every system call]
        B[a thread's wait]
        C[GetMessage / PeekMessage]
        D[a window procedure]
        E[a dialog's WM_COMMAND]
        F[CoCreateInstance / OleCreate / CLSIDFromProgID]
        G[RoGetActivationFactory]
        H[a job's step]
        I[a new program in the process]
        J[the elevation prompt]
    end
    A -- poll --> audio
    B -- busy --> audio
    B -- wait_ready --> net
    C -- poll --> audio
    D -- window_proc --> comctl
    D -- window_proc --> shell
    E -- dialog_command --> shell
    F -- create_instance / ole_create / class_of_progid --> com
    F -- create_instance --> shell
    F -- create_instance --> audio
    G -- activation_factory --> com
    H -- start_job / step --> msi
    I -- reset_for_process --> net
    I -- reset_for_process --> shell
    I -- reset_for_process --> com
    J -- publisher --> crypto
```

Each arrow used to be a direct call into a named module. Now each is a
method of `Dll` with a default that does nothing, and a loop in
`dlls::registry` that the core calls without knowing who answers. Three of
them are worth a closer look.

### A poll on every system call

Sound is the one leaf the core asks on *every* call: a program that plays
a buffer with `waveOutWrite` expects its `MM_WOM_DONE` or its event when
the mixer is done, whatever the program is doing at that moment. So
`call_subsystem` polled `audio` before each call, the wait loop polled it
while parking, and `GetMessage` polled it before looking at the queue.

With the leaf's state moved out of `SharedState` into a type-keyed map, the
obvious `shared.ext.get::<audio::State>()` would *make* the state on first
use: one `Box` per process, on the first system call, for a program that
never plays a sound. That is exactly the kind of allocation #390 and #397
removed from the call path. The poll now asks
`ext.find::<State>()`, which looks without making, and a program that never
opened a device answers "not busy" from a missing slot. The registry's
allocation test asks every new place (ordinal, late 32-bit slot, by-name,
fallback, OLE32's table, `nt6`, the 32-bit `nt6` list) about a KERNEL32,
USER32 and GDI32 call and counts the heap: zero.

### A wait that asks a socket

A thread in WinSock's `select` is parked like any other waiting thread, but
it waits on no kernel object: it waits for a socket to become readable.
The scheduler's question "may this thread go on?" used to call
`winsock::select_ready` when the thread had no wait of its own. Now it asks
`registry::wait_ready`, and the network leaf answers only for threads it
has a pending `select` for; for every other thread it says `None` (and,
again, without making WinSock's state for a process that never opened a
socket).

### A job that calls the program back

`FDICopy` and `MsiInstallProductW` call the program back hundreds of times
(open this file, write these bytes, here is a progress message). OTW runs
them as *jobs*: a state machine that says which guest function to call next
and is told what it returned, so the callbacks run in the program's own
thread. The job runner was generic, but its job type was an `enum` with
one variant per leaf, and its table of job functions listed CABINET's and
MSI's exports. Now a job is a `Box<dyn Steps>`, the leaf lists its job
functions (`Dll::jobs`) and starts them (`Dll::start_job`); the runner and
the stub it writes into the process are the core's.

```mermaid
sequenceDiagram
    participant P as program thread
    participant S as job stub (guest code)
    participant J as jobs (core)
    participant L as msi leaf
    P->>S: MsiInstallProductW(path, command)
    S->>J: Start:MsiInstallProductW(&args)
    J->>L: start_job("MsiInstallProductW", args)
    L-->>J: (job, Call(handler, [type, message]))
    J-->>S: block: call handler
    loop until done
        S->>P: handler(type, message)
        P-->>S: IDOK
        S->>J: Next(block, IDOK)
        J->>L: job.step(IDOK)
        L-->>J: Call(...) or Finish(code)
    end
    S->>J: End(block)
    J-->>P: code
```

## State that goes with the windows

The common controls keep a state per window: a list view's rows, a tree
view's items, a toolbar's buttons, a subclassed window's chain. That state
lived in `GuiState`, next to the windows, and `GuiState` is replaced
wholesale when a new program takes the process's place. Putting it in the
process's `ext` would have needed a reset hook; putting an `ext` in
`GuiState` gets the reset for free. It cost one thing: `GuiState` derived
`Clone`, and a map of `Box<dyn Any>` cannot be cloned. Nothing cloned it;
the derive went.

The process-wide states that a new program must not see (WinSock's
sockets, structured storage's streams, the open color dialog) are reset by
`Dll::reset_for_process`, which resets only what the process has made.

## Where the leaves sit in the chains

The by-name places are where order could change an answer. OLE32's table
is the clearest case: it asked twelve modules in turn, and four of them
are the core's (the shell folder, OLE32's own functions, COM's,
`IMalloc`). The leaves are now all asked first, before the core's
modules, which is only the same as before if no core module claims a name
a leaf claims after it. Structured storage's functions are the example:
`CreateStreamOnHGlobal` is also in OLE32's own table, further down, and
storage won because it was asked first; it still is. The `nt6` chain is
the same story: WinINet, IP Helper, WinHTTP, WinTrust and URLMON's feature
controls moved into one slot where WinINet used to be.

The test that guards this asks, for a sample of each leaf's calls and every
entry point a leaf adds, how many leaves claim it at each of the eight
places: never more than one, and for a 32-bit program, one place only.

## The count

After the seven families, the core's references to leaves:

| leaf | before | after |
|---|---:|---:|
| audio | 27 | 0 |
| msi | 23 | 0 |
| net | 29 | 0 |
| crypto | 15 | 2 |
| comctl | 29 | 2 |
| shell | 39 | 0 |
| com | 57 | 0 |
| dwrite (batch 1) | 14 | 14 |
| **total** | **233** | **18** |

The 18 left are not calls through a chain but helpers that live in a leaf
and are used by the core: MD5 and base64 from CryptoAPI (for the default
browser's `UserChoice` hash), the icon drawing of the common controls (for
a static control showing an icon), and DirectWrite's glyph outlines (for
GDI's `GetGlyphOutline`). They belong to the core, and moving them there is
the next step's work, together with moving the files into crates of their
own.

## What it teaches

A dependency graph drawn from calls shows the calls. The places that made
this work were the others: the polls, the waits, the window procedures,
the state that must die with a program, the type that could be cloned
until it held a trait object. Each was a line in the core that named a
leaf for a reason that had nothing to do with that leaf's DLL, and each
became a question the core asks everyone, with "nothing" as the answer of
everyone who has nothing to say.
