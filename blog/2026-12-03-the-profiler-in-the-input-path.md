---
title: "The profiler in the input path: a report that stalled the keys it was timing"
date: 2026-12-03
issue: [105, 79]
tags: [profiling, performance, scheduling, kernel, input, firefox]
description: "With the kernel's profiler on, keys typed into Firefox after Ctrl+L still went to the page. Without it, they never did. The profiler's own report was summed and written out in the desktop's loop, and on a kernel whose tasks are not preempted that held the keys up for up to 330 ms every ten seconds."
---

## The symptom

#79 was about keys typed into Firefox right after Ctrl+L going to the
page instead of the address bar. After the process-lock fixes (#89, #90,
#91) it mostly went away, but not entirely: in some rounds the first two
to four keys typed 40 ms apart after Ctrl+L still reached the page's
focused `<input>`:

```
D:Control^@6200 D:l^@6226 D:a@6281 D:s@6348 IBLUR@6377 BLUR@6378
```

The keys reached Firefox's content process about 60 ms apart, although
they had been typed 40 ms apart. The machine was 91-96% idle meanwhile.

## Narrowing it down

The useful experiment was to run the same session (fresh image, Firefox's
first run, the same test page, Ctrl+L followed by nine keys 40 ms apart,
eight rounds) on two kernels built from the same commit:

| kernel | rounds with the whole URL in the address bar |
|---|---|
| built with `OTW_PROFILE=1` | 5 of 8 (1 with one key in the page, 2 with every key in the page) |
| without the profiler | **8 of 8**; Ctrl+L to the page's `blur` in 56-83 ms |

So what was left was the measuring tool. The profiler's own `[latency]`
line showed it: `desktop step work ... max 330412 us`. Every so often,
one pass of the desktop's loop took a third of a second, and keys were
delivered only between passes.

## Root cause

OTW's desktop is a kernel task running a loop: read PS/2 and USB input,
hand it to programs, draw, sleep 1 ms. Once every ten seconds that same
loop also produced the status reports:

```mermaid
sequenceDiagram
    participant K as Keyboard
    participant D as Desktop task (loop)
    participant F as Firefox
    K->>D: Ctrl+L
    D->>F: WM_KEYDOWN
    Note over D: 10-second mark:<br/>profile_report()<br/>65,536 samples, a format! each,<br/>exports looked up, kilobytes to the serial port
    K--xD: a (waits)
    K--xD: s (waits)
    K--xD: d (waits)
    Note over D: up to 330 ms later
    D->>F: a, s, d in a burst
```

Three things made that expensive:

1. **The summary allocated per sample.** The ring holds 65,536 samples.
   For every one of them the report built a `String` key with `format!`
   (`"xul.dll!SomeExport+0x1c"`, `"[task 12]"`, `"3@0xffff..."`) and
   inserted it into a `BTreeMap<String, u64>`.
2. **It wrote to the serial port from the desktop's loop.** COM1 is
   driven by polling, one `inb` (line status) and one `outb` per byte, each
   a VM exit under QEMU. The "kernel code" line alone lists 80 entries.
3. **Kernel tasks are not preempted.** OTW's scheduler only preempts
   *program* code: a timer interrupt in user mode can switch tasks, one in
   kernel mode cannot. A kernel task runs until it sleeps or yields. So
   anything the desktop task did in a pass, every key waited for.

Firefox made it worse than an idle desktop, because every distinct place
in xul.dll became its own string. On an idle desktop it is smaller but
still easy to see. With `OTW_PROFILE_SECONDS=5`, on QEMU/KVM with 8 CPUs:

| | desktop step work, max per 5 s | frame, max |
|---|---|---|
| before (report in the loop) | 16.7-21.5 ms | 7.3-10.9 ms |
| after (report on its own task) | **7.0-7.8 ms** | 7.0-7.8 ms |

Before, the longest step was the frame plus about 10 ms of report. After,
the longest step is just the longest frame.

## The fix

- **The reports run on a task of their own** (`baremetal/src/report.rs`).
  It sleeps until the next multiple of the interval, then runs the
  status report, the profile report and the latency report. The desktop
  keeps only the `OTW_TRACE_STATUS` window list, which reads its own state.
- **The report works in short spells** (`baremetal/src/pace.rs`). Since
  kernel tasks aren't preempted, a task sharing a CPU with the desktop
  would still hold it up. A `Pace` tracks how long the work has run, and
  after 2 ms the task calls `sched::yield_now()` and starts a new spell.
  It also yields before each log line.
- **Samples are summed by numbers.** Program code is counted by
  `(module, offset)`, tagged kernel work by `(tag, task)`, other kernel
  code by `(task, address)`. Names are made once per distinct key, not
  once per sample.
- **Status lines are written after the program's lock is given back.**
  The status report collects its `[calls]`, `[threads]` and `[stack]`
  lines while it holds Firefox's lock urgently, then writes them, so
  Firefox's threads don't wait on the serial port.

```mermaid
flowchart LR
    subgraph before[Before]
      L1[desktop loop] --> I1[input] --> D1[draw] --> R1[report every 10 s<br/>up to 330 ms] --> L1
    end
    subgraph after[After]
      L2[desktop loop] --> I2[input] --> D2[draw] --> L2
      T[report task] --> S[sleep to the next 10 s] --> W[2 ms of work] --> Y[yield] --> W
    end
```

The unit tests (`tests/baremetal_pace.rs`, which runs the kernel's
`pace.rs` on the host) simulate the report's 65,536 samples at 4 µs
each on a fake clock: no run without stepping aside lasts more than 2 ms,
short work never steps aside, and a new spell starts when the task gets
the CPU back.

## What it teaches

- **Compare runs with and without the measuring tool** before trusting
  what it measures. Eight rounds with the profiler and eight without
  settled in minutes what the profile itself couldn't show: the remaining
  delay came from the profiler.
- **On a kernel without kernel preemption, every loop that serves input
  is a latency budget.** Periodic housekeeping in that loop, however rare,
  shows up as a stall at the worst moment. Put it on a task of its own,
  and have long work yield on a time budget rather than a count.
