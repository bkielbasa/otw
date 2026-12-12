---
title: "Bands of equal height: why four processors drew Firefox's frames like two and a quarter"
date: 2026-12-12
issue: [382, 390]
tags: [firefox, graphics, d3d11, performance, profiling, concurrency, scheduling]
description: "With the kernel's floating point fixed, a 4-CPU VM was still half idle while Firefox's WebRender drew. Counting where each helper thread's time went showed that it was not waking up late: it was waiting for the last band. The bands were cut by height over the whole target, while WebRender draws into a part of it."
---

The previous round (#289) built the x86_64 kernel with SSE, and Firefox's
GPU process stopped being killed for an IPC reply timeout. Its frames were
still slow, though, and the kernel's sampling profiler said why only in
part. Every 10 seconds, while WebRender drew the WebGL cube page on a
4-CPU VM, it reported:

```
[profile] 39989 samples: idle 49.6%, programs 0.7%, kernel 49.6%
[profile] kernel: d3d11 pixels 38.2%, d3d11.dll!D3D_Context_DrawIndexedInstanced 4.9%, ...
```

Half the machine was idle, and the pixel stage, the part of OTW's software
Direct3D 11 that is split across the processors, kept about 1.5 of the
4 CPUs busy. That could have several causes:

- draws too small to split, which run on the calling thread alone;
- helper threads that wake up late on bare metal;
- serial work in the draw before the pixel stage (the vertex shaders);
- uneven bands: the work is split by rows, and some bands take longer.

A sampling profiler that sees "idle" cannot tell these apart, so the first
step was to measure each one.

## How a draw is split

OTW runs Direct3D 11 in software. A draw's vertex stage runs on the thread
that called `DrawIndexedInstanced`. Then, for a draw that covers enough
pixels, the pixel stage is cut into bands of rows (#255). Each band
rasterizes every primitive of the draw, clipped to its rows, and shades
and blends its own pixels. A pixel belongs to one band and every band takes
the primitives in order, so the output is the same as on one processor,
byte for byte. The bands go to `platform::parallel::run`, which hands them
out to the caller and to helper threads as each one becomes free.

```mermaid
flowchart LR
  D["DrawIndexedInstanced<br/>(calling thread)"] --> V["vertex stage<br/>calling thread"]
  V --> S{"enough pixels?"}
  S -- no --> A["pixel stage on<br/>the calling thread"]
  S -- yes --> B["bands of rows"]
  B --> P0["caller"] & P1["helper 1"] & P2["helper 2"] & P3["helper 3"]
```

Until now the bands had equal heights. There were `2 × threads` of them
across the clip rectangle, which is usually the whole viewport, and only
draws covering 16K pixels or more were split.

## Measuring the idle time

`OTW_D3D_STATS=1` (new) sums, over every draw, where the time went and
prints the sums every 10 seconds. For a split pixel stage, every band
records the thread it ran on and when it started and ended, relative to
when the job was posted. From that, each thread's share of the job's
wall time is divided into four parts:

- **shading**: running a band;
- **late**: from the moment the job was posted until the thread took its
  first band. This is the wake-up latency. A helper that never came counts
  as late for the whole job;
- **tail**: from the thread's last band to the end of the job, when it had
  nothing left to take while another thread was still shading;
- **gaps**: between a thread's bands, when it ran something else.

```mermaid
gantt
  dateFormat x
  axisFormat %L
  section caller
  band 0          :0, 40
  band 4          :40, 70
  tail            :crit, 70, 100
  section helper 1
  late            :done, 0, 5
  band 1          :5, 100
  section helper 2
  late            :done, 0, 5
  band 2          :5, 30
  tail            :crit, 30, 100
```

The four parts add up to the threads' time exactly. A unit test checks
that every thread-microsecond is counted once.

The same VM and page (4 CPUs, 6 GB, KVM on mini2's Ryzen, Firefox with
the GPU process on and `gfx.webrender.software` false), in steady state:

```
[d3d stats] 10 s: 1373 draws, 8808 ms (88% of the time); before the pixel stage 200 ms (2%), pixel stage alone 1793 ms (20%), split 6811 ms (77%)
[d3d stats] alone: Small 767 (1793 ms)
[d3d stats] 606 split: 2.25 threads on average of 3.99; their time: shading 56%, late 0%, tail 43%, gaps 0%
```

This answered most of the questions at once:

- The render thread was in a draw 88% of the time, so the draws were the
  bottleneck.
- The vertex stage and the rest of the draw before the pixel stage took 2%.
  It was not the serial part to worry about.
- Helpers were never late (0%). Waking them on bare metal is fast: `wake`
  sends an IPI to a halted CPU for each task it readies (#164).
- Gaps were 0%. A helper gives way to other ready tasks between bands, but
  there were none.
- **Tail: 43%.** Of the threads' time in split draws, 43% went to
  waiting for the last band.
- Draws under 16K pixels, 767 of them in 10 s, took 20% of the time on one
  thread, 2.3 ms each on average.

## Why the last band took so long

WebRender draws into its texture cache (2048 × 2048 render targets), into
picture-cache tiles and into the frame. Its batches often cover only part
of the target. The clip rectangle is the viewport, which is the whole
target, so a draw of a few hundred rows near the top of a 2048-row target
got eight bands of 256 rows: one or two of them held all its pixels, and
the others had nothing to shade. Even a draw over the whole frame is
uneven, because text, borders and images are not spread evenly over the
rows.

```mermaid
flowchart TB
  subgraph before["before: 8 bands of equal height over the target"]
    direction TB
    b0["band 0: rows 0-255, all the quads"] --- b1["band 1: rows 256-511, a few"] --- b2["bands 2-7: nothing"]
  end
  subgraph after["after: 16 bands of about equal work, only where the draw is"]
    direction TB
    a0["bands 0-13: rows 0-200, ~1/16 of the work each"] --- a1["bands 14-15: the sparse rows below"]
  end
```

## The fix: cut by work, not by height

Before splitting, OTW now goes over the draw's primitives once and works out
each one's screen box: the rows it may cover and how wide it is there, a
pixel wider than it can be on every side, clipped to the clip rectangle. A
primitive crossing w = 0 counts as the whole rectangle. Adding the widths
row by row (a difference array: +width at the box's first row, -width
after its last, then a running sum) gives an estimate of the work on each
row, in O(primitives + rows).

The bands are then cut from that estimate:

- they cover only the rows from the first one with any weight to the
  last;
- they carry about the same weight each. A cut falls where the running sum
  passes k/n of the total;
- cuts fall between pairs of rows, so the four pixels of a 2×2 quad (the
  unit derivatives are taken over) stay in one band;
- there are four per processor (16 on four CPUs), so a band that costs more
  than its estimate, because of a heavier shader or pixels that fail the
  depth test, is made up for by the others.

More bands would cost more set-up, since each band looks at every
primitive. The same screen boxes avoid most of that: a band passes over a
primitive whose box misses its rows without setting it up. With an
estimate per row, a draw is now split from 4K pixels instead of 16K.

## On the VM

The same profile and page on the same VM. The rows are the steady-state
10-second reports from two separate runs (the "before" kernel with the
same counters built in):

| per 10 s, steady state | before | after |
|---|---|---|
| idle (profiler) | 49.6-50.2% | 17.1-18.9% |
| draws | 1345-1388 | 1937-2094 |
| frames presented | 79-91 | 110-128 |
| threads busy in a split draw | 2.25 of 4 | 3.63-3.70 of 4 |
| their time: shading / late / tail / gaps | 56 / 0 / 43 / 0% | 91-92 / 1 / 4-5 / 2-3% |
| pixel stage on one thread | 20% of draw time | 2% |
| 2048 × 2048 draws over 300 ms | 4, 644 ms average, up to 745 ms | none |

The same draws now come out about 50% faster: frames presented went from
about 84 to about 120 per 10 s. The remaining idle time is mostly outside
the draws. The render thread spends about 20% of its time doing other
things (WebRender's own CPU work in xul.dll), and then the other three
processors have nothing to do.

Two separate runs share the host with whatever else runs there. To rule
that out, the two kernels were also booted at the same time on the same
host, side by side, each with 4 CPUs, for 5 minutes each. Both ran slower
than alone, but under the same conditions:

| per 10 s, steady state, both VMs at once | before | after |
|---|---|---|
| idle (profiler) | 49.8-50.7% | 17.3-20.7% |
| draws | 765-917 | 1284-1531 |
| frames presented | 54-70 | 89-120 |
| threads busy in a split draw | 2.15-2.19 of 4 | 3.57-3.64 of 4 |
| tail | 45-46% | 6-8% |

That is about 65% more draws and frames in the same time, and no GPU
process was killed in any of the runs.

## What else the counters showed

The CPU time per draw went up a little: about 12.5 ms of processor time per
draw before and about 13.5 ms after, for the extra bands' set-up and for
more processors meeting at shared data. The kernel's profile report now
also counts calls to the kernel heap, which is one allocator behind one
spin lock. While WebRender draws, there are 2.4 to 3 million allocations
and frees a second, and 6 to 7% of them find the lock taken. That is the
next thing to look at (#390).

## What it teaches

- **Idle time has a shape. Measure the shape, not only the amount.**
  "Half idle" could have been slow wake-ups, serial code or uneven work.
  Timestamps on each band, split into late, tail and gaps, showed that it
  was all tail, and that the wake-up path suspected first cost nothing.
- **An even split of the space is not an even split of the work.** Bands
  of equal height are balanced only if the work is spread evenly over the
  rows, and a renderer that draws into a corner of a big texture breaks
  that on almost every draw.
- **Check the host before you compare runs.** In one "after" run, the draws
  fell back to the "before" rate for a minute while a compile job ran on
  the VM's host. Steady-state windows of runs under the same conditions are
  what can be compared.

## Tests

None of these need a VM:

- `d3d11::stats`: a split job's thread time is shading, late, tail and gaps,
  each thread-microsecond counted once. Helpers that never came are late for
  the whole job. The report gives the average number of threads busy.
- `d3d11::pipeline`: row weights add up the boxes' widths row by row. Small
  draws and one processor are not split. The bands cover only the rows a
  draw touches, cut between pairs of rows, and carry about the same weight
  each (most of the bands go to the heavy rows). A primitive's box is a
  pixel wider than it, clipped, or the whole rectangle when it crosses
  w = 0. Many small triangles in one corner of a 512 × 512 target, drawn on
  1, 4 and 8 processors, give the same colours and depths byte for byte. The
  earlier test of overlapping triangles over a whole target still does.
