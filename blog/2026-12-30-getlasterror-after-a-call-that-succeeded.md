---
title: "A download with a hole of zeros: GetLastError after a call that returned TRUE"
date: 2026-12-30
issue: [2968]
tags: [debugging, kernel32, concurrency, scheduling, emulation]
description: "A BitTorrent client left one 32 KiB piece of zeros in a 3 MB file, sometimes. No write was lost and no byte of the network stream was wrong. Asio reads GetLastError after GetQueuedCompletionStatus returns TRUE, and a system call that is restarted after a wait must give back the thread state its first try found, not the state that try left."
---

A BitTorrent client (qBittorrent 5.3, libtorrent, Boost.Asio) downloads a
3,000,000-byte file from one peer on 127.0.0.1. Most runs give the whole
file. Some give a file with one or two pieces of 32,768 zero bytes, the
torrent stuck at 98.9 %, the only peer dropped. Some runs download nothing
for 17 seconds and then work.

Lost data invites a theory about the write path, and I had two good ones.
Both were real faults and neither was this one.

## What it was not

**A mapped file.** libtorrent 2.0 writes through mapped views, and the
bookkeeping between a mapped view and `WriteFile` is where an emulator
loses bytes. A trace of the file calls ended that in one run: this build
ships libtorrent 2.1, which opens the file once and writes each piece
with one `WriteFile` of 32,768 bytes at an `OVERLAPPED` offset. No
`CreateFileMapping` at all.

**The write at an offset.** A positioned write was done as "seek, then
write" on a handle that other threads use too. A model test with chosen
thread orders showed it could put a piece at another thread's offset. So I
made every positioned write read back what it had written, and ran 16
downloads: two had zero pieces, and the read-back never fired. Every write
that was made landed where it should. The pieces of zeros were never
written at all.

**The network stream.** Dumping every byte handed to the program's
receive buffers and parsing it as BitTorrent messages gave 184 intact
blocks in a run that still ended with piece 5 missing.

So the bytes arrived, and the program did not write them. That is a
decision the program made, and the question became what it was told.

## What the program was told

The second symptom was easier to read than the first. In a run that
"downloaded nothing", the tracker's HTTP reply (138 bytes of headers)
arrived, the completion packet for the receive was taken from the port,
and the program never read the body. It announced again 17 seconds later
and that time everything worked.

Asio's completion loop on Windows is, in outline:

```c
SetLastError(0);
BOOL ok = GetQueuedCompletionStatus(port, &bytes, &key, &overlapped, timeout);
DWORD last_error = GetLastError();
if (overlapped) {
    // the operation's result is (last_error, bytes)
    op->complete(error_code(last_error), bytes);
}
```

It does not branch on `ok`. It clears the last error, makes the call and
takes whatever `GetLastError` says afterwards as the result of the I/O
operation. On Windows a `GetQueuedCompletionStatus` that returns TRUE does
not touch the last error, so the result is 0.

Printing the last error around each call in the emulated kernel32 gave,
in every run, about a hundred lines of this pair:

```
GQCS kept Some(0)   outcome Some(0) error after 258
GQCS kept Some(258) outcome Some(1) error after 258
```

`258` is `WAIT_TIMEOUT`. The call returned TRUE with a packet, and left
`WAIT_TIMEOUT` in the last error.

## Why: a restarted call that remembered the wrong "before"

OTW already knew that a successful `GetQueuedCompletionStatus` must leave
the last error alone: the dispatcher reads the thread's last error before
such a call and writes it back if the call succeeds. That was measured on
Windows and has tests.

But a thread that has to wait inside a call comes off the CPU, and when
it is scheduled again the whole call is made a second time. The first
try, finding no packet and unwinding, set `WAIT_TIMEOUT` on its way out.
The second try began by reading "the last error before the call" and
found the first try's 258. It then succeeded, and faithfully restored 258.

```mermaid
sequenceDiagram
    participant P as program (Asio)
    participant D as dispatcher
    participant G as GetQueuedCompletionStatus
    P->>D: SetLastError(0), then the call
    D->>D: before = last error = 0
    D->>G: first try
    G-->>D: no packet: thread off the CPU, last error = 258
    Note over D: the thread waits, a receive ends, its packet is queued
    D->>D: before = last error = 258 (wrong: this is the same call)
    D->>G: the call made again
    G-->>D: TRUE, packet of 138 bytes
    D->>D: succeeded: restore "before" = 258
    D-->>P: TRUE, GetLastError() = 258
    P->>P: receive "failed" with error 258: drop the connection
```

For the hundred packets a run posts to itself the error does not matter:
handler packets ignore it. It matters only when the packet taken after a
wait belongs to a socket operation. Then a receive that delivered 16 KiB
of a piece is reported as failed: libtorrent throws the block away and
disconnects the peer. With one peer and a tracker interval of 30 seconds,
that is a piece of zeros in a file that never completes. When it hits the
tracker's reply, it is an announce that "failed" and is retried later.

It also explains the timing dependence. With each emulated thread on its
own host thread nothing is restarted, and the fault never showed (0 of 16
runs). With the threads taking turns on one CPU, it depended on whether
the packet was already queued when the call was made.

## The fix

The last error a call was made with is now kept per thread while the
thread is off the CPU in that call, and the call made again uses it
instead of reading the thread's current one. After it: 32 downloads in a
row whole and seeded back to a second peer byte for byte, where before
about one run in eight had a hole and one in three stalled.

## What it teaches

- **"Success leaves the last error alone" is an interface.** Real code
  reads `GetLastError` after calls that returned TRUE. Asio does it on its
  hottest path. An implementation that is right about the return value and
  sloppy about the last error is wrong.
- **A restartable call has two kinds of state.** What it must redo
  (the wait) and what it must remember from its first entry (the
  deadline, and here the caller's thread state). Anything captured "at
  entry" in a call that can be re-entered is captured twice, and the
  second capture sees the first try's leftovers. Linux has the same shape
  in `ERESTARTSYS` and `restart_syscall`: the kernel keeps the original
  arguments so that the restarted call is the same call.
- **Check the theory against the program before fixing.** Two plausible
  faults in the write path were found by reading and by model tests, and
  fixing them would have closed the issue with the bug still there. The
  read-back check that printed nothing in two failing runs was the most
  useful output of the day.
- **When data is missing, ask who decided not to write it.** The file
  layer, the network layer and the hash were all innocent because the
  loss was a decision taken above them, on one wrong integer.
