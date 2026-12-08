---
title: "Half the lock back: VLC's process lock from 51% to 20% held, and a trace that was most of SwapBuffers"
date: 2026-12-08
issue: [202, 203, 204]
tags: [performance, locking, profiling, opengl, msvcrt, gdi, concurrency]
description: "After #176, VLC played a 1080p clip at 30 fps on bare-metal OTW, but its process lock was still held half the time. Texture uploads now read and convert the frame without the lock, msvcrt's string functions run as machine code in the program, malloc and free use the heap's own lock, stderr lines print without the lock, and clears and frame copies run in bands. The lock is now held a fifth of the time, and the biggest SwapBuffers cost turned out to be the frame trace's own log line."
---

The [previous post](2026-12-08-asleep-with-the-lock-held.md) took VLC 3.0.24's
1080p clip from 11 to 30 frames a second on OTW's bare-metal kernel. 30 is the
clip's own rate, so the player kept up. But the lock profiler still showed
vlc.exe's process lock held **about half of the time**. Each process in OTW has
one big lock (`BigLock`). A thread holds it while it is inside one of OTW's
Win32 functions. While a thread holds it, every other thread of the program
that makes any API call waits for it, `malloc` included. A lock held half the
time leaves no headroom for a 4K clip, two players or a slower machine.

This post covers three follow-up issues: the drawing calls (#202), the C
runtime (#203) and an idle sleep on other runners (#204).

## Where the lock went

Every run below is in the same mini2 VM (QEMU/KVM, 8 CPUs, 3 GB). VLC plays
the clip in a loop (`--no-qt-privacy-ask --loop`). The kernel is built with
`OTW_PROFILE=1` and `OTW_TRACE_GL_FRAMES=1`. Each figure is the mean over ten
steady 5-second profile periods. On master (090b006):

| call | calls / 5 s | lock time / 5 s | per call |
|---|---:|---:|---:|
| `glTexSubImage2D` | 656 | 914 ms | 1.39 ms |
| `SwapBuffers` | 218 | 742 ms | 3.39 ms |
| `_flsbuf` | 287 | 411 ms | 1.43 ms |
| `glClear` | 223 | 332 ms | 1.48 ms |
| `BitBlt` | 229 | 307 ms | 1.34 ms |
| `malloc` + `free` | 209,512 | 446 ms | 2 us |
| `strcmp` + `memcpy` + `strlen` | 151,497 | 433 ms | 3 us |

The lock was held 45-56% of the time. The holds fall into two groups. A few
hundred calls each held the lock for over a millisecond of pixel work. A few
hundred thousand C runtime calls each held it for 2-4 us. They are short, but
each one is a chance to queue behind one of the long holds.

## glTexSubImage2D: reading the frame without the lock

VLC uploads each frame as three planes (Y, U, V) with `glTexSubImage2D`. For
the Y plane, OTW reads 2 MB out of the program's memory and expands each byte
into a 32-bit texel (8 MB). Then it copies the texels into the texture.

None of that needs the process's state. It needs only the program's memory,
and the program's own threads read that memory anyway. Reading it from a
thread that has given the lock up is safe only if nothing of the process's
own is touched. On bare metal, the usual read brings in pages that are not
there yet, and that uses the runner's per-process state. So `GuestMemory`
gets a new method, `read_bytes_unlocked`, which reads through the page tables
only. That is how the lock-free calls already read a thread's stack. It
returns `None` for a page that is not there yet, and on runners that do not
offer it. Then the upload goes the old way, with the lock:

```mermaid
sequenceDiagram
    participant V as VLC video output thread
    participant L as vlc.exe's lock
    participant D as decoder thread

    V->>L: glTexSubImage2D takes the lock
    V->>V: unpack alignment, row length (lock held)
    V-->>L: gives it up (slow::rendering)
    par without the lock
        V->>V: read_bytes_unlocked: 2 MB from the page tables
        V->>V: bytes to ARGB texels (8 MB)
    and
        D->>L: malloc, SleepConditionVariableCS: run
    end
    V->>L: takes it back
    V->>V: whole texture? the new Vec is its storage (no copy)
```

The last step changed too. When the update covers the whole texture, as each
video plane does, the new texel buffer simply becomes the texture's storage.
Before, it was copied in texel by texel with bounds checks. A partial update
is copied a row at a time. `glTexSubImage2D` dropped out of the profile, and
the frame trace's upload stage fell from 4.1 to 2.2 ms a frame.

## The C runtime: three different fixes

**Pure functions.** `strcmp`, `strlen`, `memcpy` and friends touch nothing
of the process's state. OTW already had x86-64 machine code for them, written
for the UCRT (`ucrt::native_x64`). That code is placed in the program and
bound in place of the import, so a call never enters the kernel. VLC imports
them from the older MSVCRT.DLL, and MSVCRT's functions of those names are the
UCRT's (`msvcrt64` forwards them). So a 64-bit program's MSVCRT import of any
function that MSVCRT takes unchanged now gets the same machine code. Its own
printf forms, its aliases and anything with state are left out. Some 150,000
system calls in each 5-second period stopped happening at all.

**The heap.** `malloc` and `free` change the process's heap, so they cannot
skip OTW. But on Windows a heap serialises on its own lock, not on the
process. `GuestHeap` is now an `Arc<Mutex<...>>` with the same methods. The
subsystem still uses it under the process's lock as before. The bare-metal
runner keeps a second handle to the same heap. A 64-bit program's `malloc` and
`free` from MSVCRT or the UCRT are answered on the CPU that trapped, in the
existing lock-free call path (#102), with only the heap's lock held. A request
the free space cannot meet goes the usual way, because that way grows the
heap. So does a `free` of a block the heap did not give out. Two details
matter. A clone of the state still copies the heap. And a reset (a new
desktop program) empties the heap in place, so the kernel's handle sees the
new heap too.

**stderr.** `_flsbuf` cost 1.43 ms a call, and the cost was not in
`_flsbuf`. MinGW's `putc` calls it for every character of VLC's log. Without
a console, OTW sends stderr to the kernel's log a line at a time (#159), and
on bare metal that log is the serial port: about 3 ms a line. The character
that ended a line paid for printing the whole line, with the process's lock
held. Now a stderr write that contains a newline, and every stdout write
(stdout flushes each one), is made through `slow::blocking`, which runs it
without the lock.

The profiler counts the lock-free calls: **263,000 answered per 5 seconds**,
up from 7,000.

## SwapBuffers: the measuring tool was the cost

After those changes `SwapBuffers` was the biggest holder: 2.9 ms a call. Yet
the frame trace said a swap took 0.42 ms. The kernel's sampling profiler
agreed with the trace. The frame copy and the rest of `SwapBuffers` together
came to well under a millisecond a call.

The rest was the trace itself. `OTW_TRACE_GL_FRAMES` prints its line
(`[gl frames] SwapBuffers 1234: upload ... us since the last`) when the swap
call ends, still inside the call, with the process's lock held. That line
goes to the serial port, at about 3 ms a line. #176's post warned "don't
print where you hand over a lock", and here was the same mistake at another
spot. The trace now builds its line under the lock and prints it after
`kernel::lock::released`.

```mermaid
gantt
    title SwapBuffers' hold of vlc.exe's lock (one frame, approximate)
    dateFormat x
    axisFormat %L us
    section before
    frame copy (8 MB, 1 CPU)        :0, 700
    trace line on the serial port   :700, 3300
    section after
    frame copy (bands on 8 CPUs)    :0, 230
```

The copy also got cheaper. The 8 MB copy from the GL frame into the window's
surface, and the 1080p `glClear`, are now split into bands of rows on the
kernel's worker tasks (`platform::parallel`, #164), and `glClear` fills whole
rows instead of going a pixel at a time. They still run under the lock. Doing
them without it would mean lending the window's surface out of the process's
state while other threads may draw into it, and the desktop composes the
screen from it. That is left for later.

## The numbers

Mean over ten steady profile periods, each 5 seconds of playback:

| | master | + uploads, C runtime, stderr | + bands, trace off the lock |
|---|---:|---:|---:|
| lock held | 45-56% (mean 51%) | 20-33% (27%) | 17-25% (**20%**) |
| calls answered without the lock | 7,189 | 263,286 | 263,116 |
| `glTexSubImage2D` | 914 ms | gone | gone |
| `SwapBuffers` | 742 ms (3.4 ms a call) | 649 ms | 101 ms |
| `glClear` | 332 ms (1.5 ms a call) | 192 ms | 65 ms (0.29 ms) |
| `_flsbuf` | 411 ms | gone | gone |
| `malloc`, `free`, `strcmp`, `memcpy`, `strlen` | 879 ms | gone | gone |
| frame rate (median, mean) | 29.9, 28.5 fps | 30.0, 29.2 fps | 29.9, 28.2 fps |
| upload / clear / swap stage (median) | 4.1 / 1.5 / 0.8 ms | 2.3 / 0.9 / 0.4 ms | 2.2 / 0.3 / 0.4 ms |

The frame rate does not move, because the clip runs at 30 frames a second and
VLC already kept up. What moves is the headroom. Before, a decoder thread that
called `malloc` found the lock taken one time in two. Now it does not take the
lock at all, and other calls find the lock free four times in five.

What still holds the lock: `BitBlt` of Qt's backing store (1.4 ms a call, its
DIB section decoded under the lock), `glCompileShader` each time the clip
loops, and smaller C runtime calls that keep per-thread or per-process state
(`realloc`, `_errno`, `getenv`, `_aligned_malloc`).

## The idle sleep elsewhere (#204)

#176 made `GetMessage` on bare metal park without the lock. Runners that do
not park (the headless runner, and a host whose pump returns at once) still
pumped and then slept up to 10 ms, so an idle loop would not spin, and that
sleep held the lock. It now sleeps inside `kernel::lock::unlocked`. A unit
test pins this down. A memory's `pump` signals another thread, which then
takes the process's lock and notes whether `GetMessage` had already returned.
With the old sleep it always had. Now the other thread gets the lock during
the sleep, and `GetMessage` still returns the timer's `WM_TIMER` on time.

## What it teaches

- **Ask what a call really needs.** `strcmp` needs no lock and no kernel
  entry. `malloc` needs the heap, not the process. A texture upload needs
  the program's memory, not its state. Each needed its own fix.
- **Look under the averages.** `_flsbuf`'s 1.4 ms a call was really one
  character in eighty paying for a serial-port line.
- **Check a measurement against another measurement.** The lock profiler
  and the frame trace disagreed about `SwapBuffers` by a factor of seven. The
  difference was the frame trace's own `eprintln!`.
- **Keep a slow path that is always correct.** `read_bytes_unlocked`
  returning `None`, and the heap calls going "the usual way", keep each fast
  path small. Anything unusual takes the path that already worked.
