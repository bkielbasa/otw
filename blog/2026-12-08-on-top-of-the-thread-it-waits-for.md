---
title: "On top of the thread it waits for: a spinner that was never time-sliced, and a callback that could not wait"
date: 2026-12-08
issue: [225, 215]
tags: [scheduling, concurrency, firefox, emulation, unicorn, debugging, testing]
description: "Firefox's background task sometimes never ended on OTW's headless runner. It looked like a lost wake-up of a futex-style lock. It was two ways a cooperative runner put a thread on top of the one it waited for: a time slice that stopped ending, and a network-change callback made inside the API call that registered it."
---

OTW runs unmodified Windows programs. For tests it has a headless runner,
`otw-vm --run`, which runs the same Win32 code under the Unicorn CPU
emulator. A 64-bit process's threads there take turns on **one** emulated
CPU, cooperatively. Two of the slow real-program tests would sometimes run
until their time limit:

- `firefox_default_browser_agent_registers_and_removes_its_task` (#191,
  #225): `default-browser-agent.exe register-task` starts
  `firefox.exe --backgroundtask defaultagent`, which registers a daily task
  with the Task Scheduler. Sometimes Firefox never ended, and the agent
  waited for it until the test gave up.
- `firefox_installs_its_maintenance_service_and_registers_its_proxy`
  (#215): the uninstaller never finished, and the test waited 15 minutes
  for Firefox to be removed.

Both failed only when the machine was busy. Run alone, they passed. The
best evidence #225 had was one hung run with `OTW_TRACE_WAITS=1`: a
Firefox thread had waited 20 s in `WaitOnAddress` on a word whose value
was 2, the same as the compare value. In Rust's `std::sync::Mutex` on
Windows, 2 means "locked, with waiters". That looks like the classic
futex bug: the unlocking thread's wake-up comes between the waiter's
compare and its sleep, and is lost. Tracing the process's lock
(`OTW_TRACE_LOCK=1`) made the hang go away, which fits a race too.

It was not a lost wake-up. It was two different ways the runner put a
thread on top of the thread it was waiting for, on the same host stack,
where the one underneath could not run until the one on top let go.

## Reading the wait code first

A lost wake-up needs a waiter that sleeps on stale information and is
never told otherwise. OTW's `WaitOnAddress` does not have one:

- The waiter registers its interest in the address's wake key before it
  looks at the value. A wake that comes later sets the parked thread's
  flag, and its sleep returns at once.
- Every pass of the wait loop reads the word again
  (`address_changed`). A thread that is off the CPU is checked by the
  same read each time the scheduler looks for a thread to run.
- A parked waiter wakes up at least once a second anyway
  (`PARK_LIMIT_MS`) and reads the word again.

So a lost wake-up could cost at most a second, never forever. A word that
stays at 2 means the lock really is held, and its holder never gets to
release it. The question was why the holder never ran.

## Reproducing without busy loops

The issue's reproduction pinned the run to three CPUs alongside four busy
loops. On mini2, 20 direct runs of the agent under that load hung once.
That is too rare to debug with, and the load slows everyone else's jobs.

The runner time-slices a 64-bit process's threads at API calls: a thread
that has had the CPU for 15 ms gives it up at its next call
(`OTW_SLICE_MS` changes the 15). CPU load changes *where* a slice ends.
1 ms slices end it at many more places, with no load at all. On an idle
Mac, 30 runs of the agent with `OTW_SLICE_MS=1`:

| | runs | hung |
|---|---:|---:|
| 15 ms slices, mini2 with 4 busy loops on its 3 CPUs | 20 | 1 |
| 1 ms slices, idle Mac | 30 | **11** |

## What the threads were doing

`OTW_TRACE_WAITS` reports a wait only once it has lasted 20 s. In these
hangs it named only the agent, waiting for Firefox's process. No Firefox
thread had been in one wait for 20 s. So the next probe kept the last 40
calls of every thread (`OTW_LAST_CALLS=40`), and a watchdog printed them
60 s into the run. Firefox's process, one hang (call numbers count all of
the process's calls in order):

```
[calls] thread 4156:
[calls]   #37455651 WINMM.dll!timeGetTime([]) from 0x628b34b0 = 0xea79
[calls]   #37455652 WINMM.dll!timeGetTime([]) from 0x628b3926 = 0xea79
[calls]   #37455653 WINMM.dll!timeGetTime([]) from 0x628b34b0 under way
[calls] thread 4108:
[calls]   #129157 WSOCK32.dll!#19([2, 698d59b4, 1, 0]) from 0x48322f70 = 0x1
[calls]   #129158 WINMM.dll!timeGetTime([]) from 0x61432cdc under way
[calls] thread 4136:
[calls]   #129028 ...WaitOnAddress([804238, 495ff777, 1, ffffffff]) off the CPU (made again)
...
```

The whole process had made about 130,000 calls before thread 4156 started
spinning. Then 4156 alone made 37 million, all of them `timeGetTime` from
two places in `xul.dll`: a loop that only reads the clock, waiting for
something to change. The first thread, 4108, had a call **under way**:
`timeGetTime`, 129,158th, started long before and never finished. Every
other thread was off the CPU, waiting. All 11 hangs looked the same: the
same two return addresses in 4156, and the first thread inside
`timeGetTime` from `0x61432cdc`.

A call that is under way for a minute, on a thread that is not the one
running, means the thread is lower down the same host stack.

## How a cooperative runner lets other threads run

On the headless runner, only the running thread is on the emulated CPU.
A thread that waits comes off the CPU, and its call is made again when it
next runs. The **first** thread cannot come off: nothing is under it to
return to. When it waits, or its slice is up, the runner gives the CPU to
the other threads *nested inside* its call: `run_ready_threads` runs each
thread that can go on until that thread comes off the CPU again, then
returns into the first thread's call.

`preempt` is the time-slicing check made at each API call. It had a
guard so that it would not start a nested run inside a nested run:

```rust
if now.duration_since(started) < slice || shared.sync.preempting {
    return false;
}
shared.sync.slice_start = Some(now);
if memory.suspend_thread() {
    return true;                 // this thread comes off the CPU
}
// the first thread: let the others run, nested in this call
shared.sync.preempting = true;
run_ready_threads(ctx, memory);
shared.sync.preempting = false;
```

The guard returned before `suspend_thread`. So while the first thread was
letting the others run, **no thread was time-sliced at all**. A nested
thread came off the CPU only when it waited. One that spun without
waiting kept the CPU until it was done, and here it was waiting for the
first thread, which could not go on until the spinning thread came off
the CPU.

```mermaid
sequenceDiagram
    participant T1 as thread 4108 (first thread)
    participant S as preempt / run_ready_threads
    participant T2 as thread 4156

    T1->>S: timeGetTime: slice is up
    S->>S: preempting = true
    S->>T2: run it, nested in T1's call
    loop 37 million times
        T2->>S: timeGetTime
        S-->>T2: slice up, but preempting: stay on the CPU
    end
    Note over T1: under way in timeGetTime, below T2 on the same stack
    Note over T2: waits for something T1 does next
```

On Windows, the kernel would have taken 4156 off the CPU at the end of
its quantum, and 4108 would have gone on. A spin-wait that only reads the
clock is fine there. It was fatal here.

This also explains why the bug needed load. The first thread's slice must
end at an API call at the moment it is about to do what 4156 will spin
for, and the time it ends depends on how fast the emulator runs. Load
moved that point around, and 1 ms slices moved it much more often.

## The fix

The guard now stops only the nested run. A nested thread is time-sliced
like any other: once its slice is up, it comes off the CPU at its next
API call, `run_ready_threads` goes on to the next thread, and the first
thread's call finishes:

```rust
let preempting = { /* slice not up: return false */ shared.sync.preempting };
if memory.suspend_thread() {
    return true;
}
if preempting {
    return false;    // already letting the others run, further down this stack
}
```

```mermaid
sequenceDiagram
    participant T1 as thread 4108 (first thread)
    participant S as preempt / run_ready_threads
    participant T2 as thread 4156

    T1->>S: timeGetTime: slice is up
    S->>T2: run it, nested in T1's call
    T2->>S: timeGetTime (15 ms later)
    S-->>T2: comes off the CPU (call made again later)
    S-->>T1: timeGetTime returns
    T1->>T1: does what T2 waits for
    T1->>S: next slice: T2 runs, sees it, goes on
```

## The second hang: a callback that could not wait

With the fix, 1 ms slices on the idle Mac no longer hung (0 of 30). Under
the original load on mini2, though, 3 runs of 40 still did, and these
were not the spinner. They showed exactly the picture from #225:

```
[waits] process 0x1008 thread 4152 has waited 20 s for []
        (address 0x4821bb30 = Some([2]) waiting while [2], ...)
```

So the probe also printed, for each thread, the runner's own view of it:
the threads nested on the host stack, the callback levels, and the guest
return addresses on its stack. For thread 4152 in all three hangs:

```
running [4108, 4152] levels [4ff9f6c8]
stack 0x10057eda ... 0x6316feb8 0x67dfeb71 0x6311fbed ...
```

`levels` is not empty: 4152 was **inside a callback** that OTW had made
into the program's code. `0x6311fbed` is the return address of a call to
`IPHLPAPI.DLL!NotifyIpInterfaceChange(AF_UNSPEC, callback, context,
InitialNotification = TRUE, &handle)`. OTW made the initial notification
by calling the callback right there, inside `NotifyIpInterfaceChange`,
on the thread that registered it.

A thread inside a callback cannot come off the CPU either: the callback's
return goes back into a host function that is still running. So when the
callback asked for a lock (`WaitOnAddress` on a Rust mutex word, value 2)
it could only wait where it was. The lock's holder was the first thread,
4108, nested underneath it: its slice had been up at a
`WakeByAddressSingle` and it was letting 4152 run.

```mermaid
sequenceDiagram
    participant T1 as thread 4108 (first thread)
    participant S as preempt / run_ready_threads
    participant T2 as thread 4152
    participant CB as Firefox's change callback

    T1->>T1: takes the lock (word = 1)
    T1->>S: WakeByAddressSingle: slice is up
    S->>T2: run it, nested in T1's call
    T2->>CB: NotifyIpInterfaceChange calls it inline
    CB->>CB: lock is held: word = 2, WaitOnAddress
    Note over CB: inside a callback: cannot come off the CPU
    Note over T1: under way below it, holds the lock
    CB->>CB: parks, wakes every second, word still 2, forever
```

On Windows, IP Helper delivers its notifications, the initial one
included, on a worker thread of its own, not inside the registering call,
and the registering thread goes on. Firefox's callback relies on that: it
takes a lock that other Firefox threads hold.

The fix makes OTW do the same. When `InitialNotification` is set,
`NotifyIpInterfaceChange`, `NotifyUnicastIpAddressChange` and
`NotifyRouteChange2` start a thread at a built-in entry point,
`OTW_IpChangeCallbacks`, which makes the callback (unless the
registration was cancelled first) and ends. That thread is an ordinary
thread: when it waits for the lock it comes off the CPU, and the first
thread goes on and releases it. Only on a runner that cannot start
threads is the callback still made inline.

## Pinning it down

Unit tests, with no emulator and no Firefox:

- `a_thread_run_while_the_first_thread_is_preempted_is_time_sliced_too`
  (`win32::sync`) uses the runner's cooperative-threads test double
  (`Threads`). The first thread's slice is up at an API call. Thread 2,
  run nested in that call, makes API calls in a loop and stops only when
  one takes it off the CPU, or after a second. With the old guard it spun
  the full second (`left: [2]`). With the fix it comes off the CPU after
  one slice.
- `a_thread_run_while_the_first_thread_is_preempted_does_not_preempt_again`:
  a nested thread that cannot come off the CPU (inside a callback) does
  not start another nested run from inside the first one.
- `the_initial_change_notification_comes_on_a_thread_of_its_own`
  (`nt6::net`): registering with `InitialNotification` makes no call into
  the program; it starts one thread, whose entry makes the callback with
  (context, no row, `MibInitialNotification`), and makes nothing if the
  registration was cancelled first.
- Two tests pin the property the investigation started from, with a hook
  that runs between the waiter's last look at the word and its park: a
  store plus `WakeByAddress` there ends the wait at once
  (`a_wake_between_the_last_look_and_the_park_is_not_lost`), and a store
  without a wake ends it at the next look, within a park limit
  (`a_store_between_the_last_look_and_the_park_ends_the_wait_without_a_wake`).
  With a wake that lands before the park dropped in `kobj` (as if the
  waiter registered its interest after looking), the first test fails
  after a whole park limit, 1.007 s; the second still passes.

## The numbers

Each run starts `default-browser-agent.exe register-task` (or the
uninstaller's `firefox.exe --backgroundtask uninstall`) on the headless
runner and counts it as hung if it has not ended after 150 s (passing
runs take 7 to 10 s). The load runs pin the job to three of mini2's CPUs
with four busy loops on them, as in #225.

| | before | fix 1 (time slices) | fix 1 + 2 (callback thread) |
|---|---:|---:|---:|
| agent, 1 ms slices, idle Mac | 11 / 30 hung | 0 / 30 | |
| agent, 15 ms slices, mini2 under load | 4 / 60 hung (all the spinner) | 3 / 40 (all the callback) | 1 / 40 (neither: see below) |
| uninstall task, 1 ms slices, idle Mac | 2 / 30 hung (the spinner) | | 0 / 30 |

The one hang left under load is a different one. Every other run, hung
or not, has Firefox's first lines of output (`*** You are running in
background task mode. ***`) within seconds. This one has none: Firefox
stopped before its first output, much earlier than either cause above,
and no Firefox thread was in a 20 s wait. It is filed as #231.

The real tests with 1 ms slices on the Mac:
`firefox_default_browser_agent_registers_and_removes_its_task` failed 3
of 6 runs before (two at the 900 s limit, one with #191's "no task was
registered") and passed 6 of 6 after;
`firefox_installs_its_maintenance_service_and_registers_its_proxy` passed
5 of 5 before and 6 of 6 after (its hang, #215, is the uninstall task in
the table).

## What it teaches

- **Check the mechanism before you trust the symptom.** "Waiting in
  `WaitOnAddress` on a value equal to its compare value" reads like a lost
  futex wake-up. But OTW's waiter reads the word again on every pass, so
  a lost wake-up could cost a second at most. The word stayed 2 because
  its holder never ran, and that is a scheduling problem.
- **A cooperative scheduler built on nesting has one rule:** a thread
  run on top of another must come off the CPU on its own, or the one
  under it waits for good. Every way a nested thread can keep the CPU
  (spinning in a callback, #59; spinning while time-slicing is off, and
  waiting inside a callback Windows would have made on another thread,
  here) is a deadlock that real Windows does not have.
- **Make a callback where Windows makes it.** A callback Windows delivers
  on a thread-pool thread may take any lock the program has. Made inline,
  inside the registering call, it runs with the caller's locks and the
  caller's scheduling limits.
- **Shrink the time slice to find slice bugs.** CPU load is a slow and
  noisy way to move preemption points. `OTW_SLICE_MS=1` made a 1-in-20
  hang a 1-in-3 hang on an idle machine.
- **Fix one cause, then look again under the original conditions.** The
  1 ms slices found the spinner; only the original load found the
  callback, and it was the callback that matched the issue's trace.
- **Log calls per thread, numbered across the process.** A thread with
  37 million calls and another with one call under way for a minute
  pointed at the cause in one look.
