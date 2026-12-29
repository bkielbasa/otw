---
title: "\"Network service crashed\", with exit code 0: the 15 seconds a Chromium child waits"
date: 2026-12-29
issue: [2905]
tags: [debugging, profiling, processes, emulation, unicorn, qemu, performance]
description: "An Electron app on a slow machine logs that its network service crashed and shows a grey window. Nothing crashed: a Chromium child ends itself, with code 0, when its browser process has not answered within 15 seconds. The exit code is the clue, one switch proves it, and the real fault was a quadratic memmove in another process."
---

An Electron app starts, shows its menu bar and an empty grey window, and
stays that way. Its log has one line that seems to explain it:

```
ERROR:network_service_instance_impl.cc: Network service crashed or was terminated, restarting service.
```

It happened on busy machines and not on idle ones. That reads like a race:
a lost wake-up, a pipe completed twice, a handle duplicated too early. It
was none of them, and two cheap checks would have said so on the first day.

## Look at the exit code first

The browser process prints "crashed or was terminated" for any end it did
not ask for. The program here (LosslessCut, on OTW, which runs Windows
programs on its own implementation of the Windows API) was made to fail on
purpose by starting it at background priority. The trace then said:

```
 40.0  LosslessCut.exe (--utility-sub-type=network.mojom.NetworkService) starts
 56.9  LosslessCut.exe exited with 0x0
 69.2  Network service crashed or was terminated, restarting service.
```

A failed check in Chromium ends with a breakpoint, 0x80000003. An access
violation is 0xC0000005. Zero is neither: the process left on purpose. The
call that ended it was `TerminateProcess(GetCurrentProcess(), 0)`, made by
its own main thread.

Chromium's `content/child/child_thread_impl.cc` has the reason. A new child
pings the browser process and starts a timer. If no answer has come after
`kConnectionTimeoutS`, 15 seconds, it takes itself for an orphan and
terminates with code 0.

```mermaid
sequenceDiagram
    participant B as browser, main thread
    participant N as network service
    B->>N: CreateProcess
    N->>B: ping
    Note over N: 15 s timer starts
    Note over B: busy with its own start-up
    Note over N: no answer: TerminateProcess(self, 0)
    B->>B: gets to the ping, 17 s later
    Note over B: "Network service crashed or was terminated"
```

## One switch proves it

The limit has a command line switch, `--ipc-connection-timeout=<seconds>`.
With 100 instead of 15, at the same low priority, the service stayed and the
page loaded. So nothing was lost between the two processes. The answer was
only late, and the question became a different one: what does the browser's
main thread do for 15 seconds?

This is worth remembering for any "works on my machine" Electron report
from slow hardware, a loaded CI runner or an emulator. The log line names
the victim. The slow process is the other one.

## The idle machine had it too

On an idle machine the same stretch, from starting the service to starting
the renderer, took 5 seconds. That was enough to pass, so nobody had
looked, but it is absurd for what happens there. A failure that needs load
to show is often a cost that is there all the time.

A count of calls and time per API function in the browser process:

| call | calls | time |
|---|---|---|
| `VirtualAlloc`, browser process | 5032 | 13.87 s |
| `VirtualAlloc`, network service | 367 | 0.09 s |

2.8 ms a call in one process and 0.24 ms in the other is the signature of a
cost that grows with what is already there. A sampling profiler had 1619 of
1926 samples of the main thread in `memmove`.

## Two squares in one function

OTW's test runner uses Unicorn, which is QEMU's CPU emulation as a library.
Every commit in a large reservation is a memory region of its own there,
and after each one QEMU renders a "flat view", a sorted array of all of
them. An [earlier post](2026-12-19-a-thousand-regions-in-unicorn.md) took
two quadratic searches out of that. Two quadratic moves were left:

- **The order of the list.** A new region goes to the front of QEMU's list.
  A heap maps at rising addresses, so walking the list visits falling ones,
  and each region is inserted at the front of the array: everything already
  there moves up by one.
- **A tidy-up that always moves.** The pass that merges neighbours closes
  the gap after every element, also when nothing was merged and there is no
  gap: a `memmove` of the whole rest of the array onto itself. Some C
  libraries return at once when source and destination are the same. You
  cannot count on it.

For 300 regions mapped one after another that is 9 million array elements
moved. Rendering the regions in address order and merging in a single pass
with a read and a write index brings it to none.

| idle machine | before | after |
|---|---|---|
| one `VirtualAlloc` in the browser process | 2.8 ms | 0.37 ms |
| network service started to renderer started | 5.0 s | 1.0 s |

The limit is still Chromium's, and this did not make it go away. Run at
background priority, the old build ran into it every time and the new one
in one batch of eight, when the machine was busy with other work as well.
With several busy processes for every CPU, both still ran into it. A fixed
wall-clock limit in a program is a budget: what can be done from outside is
to spend less of it.

## A test with no clock

The fault was a matter of time, and a test that measures time fails on the
next busy machine. The engine counts the array elements it moves instead,
and the test maps 300 regions in rising, falling and mixed order and
expects none. A second test reads every region back, since an order that is
fast and wrong would pass the first.
