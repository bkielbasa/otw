---
title: "Four bytes of padding that x86 doesn't have: a completion port, mio, and a mutex at 0xffffffff"
date: 2026-12-11
issue: [248, 236]
tags: [kernel32, concurrency, firefox, debugging, testing]
description: "32-bit Firefox's browser process died about 30 s in, locking a mutex at 0xffffffff in Rust code. The pointer came from GetQueuedCompletionStatusEx: OTW spaced 32-bit OVERLAPPED_ENTRY records 20 bytes apart instead of 16, so mio read the next packet's key, the waker's usize::MAX, as an OVERLAPPED pointer."
---

Once 32-bit Firefox 161 got its browser window titled on OTW (#206, #237),
it ran for about half a minute. Then the browser process died on one of
xul's threads:

```
[eh] access violation reading 0xffffffff at 0x1368b54c (firefox.exe 0x1008, thread 4820)
[eh] unhandled exception 0xc0000005 at 0x1368b54c; this program has performed an illegal operation and will be shut down
```

The GPU process then logged `CompositorBridgeChild receives IPC close
with reason=AbnormalShutdown`, and that was the end of the browser.

The bug turned out to be a struct layout. OTW wrote a 64-bit
`OVERLAPPED_ENTRY` stride into a 32-bit program's array.

## The faulting instruction

xul.dll was loaded at `0x10ea0000`, so the fault is at RVA `0x27eb54c`.
Disassembled (preferred base `0x10000000`):

```
127eb540  push ebp
127eb541  mov  ebp, esp
127eb543  push ebx / push edi / push esi
127eb546  mov  esi, ecx            ; where to put the guard
127eb548  mov  cl, 1
127eb54a  xor  eax, eax
127eb54c  lock cmpxchg byte [edx], cl   ; <- edx = 0xffffffff
127eb552  mov  eax, [0x189acc48]    ; GLOBAL_PANIC_COUNT
127eb557  test eax, 0x7fffffff
...
127eb560  mov  cl, [edx+1]          ; the poison flag
```

It's Rust's `std::sync::Mutex::lock`: a one-byte futex state set from 0
to 1, then a check of the global panic count and of the poison byte
right after the state. Something had handed it a mutex at address -1.

## Who called it

`OTW_TRACE_FAULTS` prints the registers and the top of the stack at a
fault. With the dump widened to 128 words, the return address was
`0x11f634cd`, which is `0x110c34cd` in the file:

```
110c34ba  mov  [ebp-0x1c], edi
110c34bd  lea  edi, [ebp-0x2c]
110c34c0  lea  esi, [edx-8]        ; the ArcInner: strong and weak counts
110c34c3  mov  ecx, edi
110c34c5  mov  [ebp-0x60], esi
110c34c8  call 0x127eb540          ; Mutex::lock
```

`edx - 8` is `Arc::from_raw`: a pointer to the data, and the two
reference counts just below it. The panic locations referenced from the
same function name the file:
`third_party/rust/mio/src/sys/windows/selector.rs`. This is mio's
Windows selector, the event loop under Firefox's Rust IPC (AudioIPC,
among others). Its `feed_events` goes through the packets that
`GetQueuedCompletionStatusEx` returned:

```rust
for iocp_event in iocp_events.iter() {
    if iocp_event.overlapped().is_null() {
        events.push(Event::from_completion_status(iocp_event)); // a waker
        continue;
    } else if iocp_event.token() % 2 == 1 {
        // a named pipe: the OVERLAPPED carries a callback
        ...
        continue;
    }
    let sock_state = from_overlapped(iocp_event.overlapped()); // Arc::from_raw
    let mut sock_guard = sock_state.lock().unwrap();
    ...
}
```

So a packet came back with `lpOverlapped == 0xffffffff` and an even key.
Nothing in Firefox posts that packet.

## The packets on the wire

The entries OTW returned were wrong. `OVERLAPPED_ENTRY` is:

```c
typedef struct _OVERLAPPED_ENTRY {
    ULONG_PTR    lpCompletionKey;
    LPOVERLAPPED lpOverlapped;
    ULONG_PTR    Internal;
    DWORD        dwNumberOfBytesTransferred;
} OVERLAPPED_ENTRY;
```

Three pointer-sized fields and a `DWORD`. On x64 that's 8+8+8+4, padded
to 32 bytes. On x86 it's 4+4+4+4 = 16, with no padding. OTW computed the
spacing as `3 * ptr_size + 8`. That's right for x64 (32), but for x86 it
gives 20, as if the 4 bytes of x64 padding were still there.

With one packet per call nothing goes wrong: entry 0 starts at offset 0
either way. With two packets, entry 1 lands 4 bytes late:

| offset | what OTW wrote (20-byte stride) | what mio reads (16-byte stride) |
|---|---|---|
| 0x00 | entry 0 key | entry 0 key |
| 0x04 | entry 0 overlapped | entry 0 overlapped |
| 0x08 | entry 0 internal | entry 0 internal |
| 0x0c | entry 0 bytes | entry 0 bytes |
| 0x10 | (untouched) | entry 1 **key**: stale |
| 0x14 | entry 1 key = `usize::MAX` | entry 1 **overlapped** = 0xffffffff |
| 0x18 | entry 1 overlapped = 0 | entry 1 internal |
| 0x1c | entry 1 internal | entry 1 bytes |

mio's waker posts its packet with no `OVERLAPPED` and the waker's token
as the key. An API trace of the run shows which token Firefox uses:

```
api kernel32.dll!PostQueuedCompletionStatus ret=0x119348fc args=[000004dc, 00000001, ffffffff, 00000000]
```

That call comes from xul (`0x10a948f6` in the file), and the key is
`usize::MAX`. So
whenever a socket or pipe packet and a wake-up were queued together,
the 32-bit program read the waker's key as the next packet's
`lpOverlapped`: not null, so not a wake-up. With a stale even key it
wasn't a named pipe either, so mio treated it as an AFD socket state and
locked its mutex.

```mermaid
sequenceDiagram
    participant W as waker (another thread)
    participant IO as pipe / socket I/O
    participant P as OTW completion port
    participant S as mio selector (xul thread)
    IO->>P: packet {key 2, overlapped 0x4000, 5 bytes}
    W->>P: PostQueuedCompletionStatus {key usize::MAX, overlapped NULL}
    S->>P: GetQueuedCompletionStatusEx(entries, 4)
    P-->>S: 2 entries, written 20 bytes apart
    Note over S: entry[1] read 16 bytes in:<br/>overlapped = 0xffffffff (the waker's key)
    S->>S: from_overlapped(0xffffffff) = Arc::from_raw
    S->>S: Mutex::lock: lock cmpxchg byte [0xffffffff]
    Note over S: access violation, browser process ends
```

The 64-bit Firefox never hit this because x64 has the padding. 32-bit
Firefox needed several packets in one call, which is why it took about
30 s of IPC traffic.

## The fix

The stride is now the struct's real size, three pointers and a `DWORD`
rounded up to the pointer:

```rust
fn overlapped_entry_size(ptr_size: u32) -> u32 {
    (3 * ptr_size + 4).next_multiple_of(ptr_size)
}
```

That's 16 for a 32-bit process and 32 for a 64-bit one.

## Testing it

As always, the fix was first checked on the real program. 32-bit Firefox
in the headless runner faulted 15 to 30 s in before the fix. After it, it
ran 240 s without a fault, with its window titled `Mozilla Firefox`.

Then two unit tests pinned it down with no guest at all. They post two
packets on a port, a socket's `{key 2, OVERLAPPED 0x4000, 5 bytes}` and
then the waker's `{key usize::MAX, NULL}`, and take both with one
`GetQueuedCompletionStatusEx`:

- **32-bit**, through the same stack-argument dispatch a 32-bit import
  uses: the entries are at `+0x00` and `+0x10`, 4-byte fields, and the
  bytes after the second entry are untouched. With the old stride, the
  second entry reads `[0xcccccccc, 0xffffffff, 0, 0]`, which is exactly
  the crash.
- **64-bit**: the entries are at `+0x00` and `+0x20`.

A real-program test (`tests/firefox32_start.rs`, `#[ignore]`, run by
`make test-real`) runs 32-bit Firefox for two minutes. It fails on any
unhandled exception, and if the browser window never gets its title.
With the old stride put back, it fails after 15 s, on the same
instruction.

## On the VM: a window at last (#236)

#236 was the bare-metal symptom: 32-bit Firefox started its browser, GPU
and content processes on the VM, but no window ever appeared. With #206's
cross-process windows and DirectComposition on master, and this fix on
top, a fresh test image on QEMU runs it from the Run dialog
(`C:\Firefox\firefox.exe -no-remote -profile C:\profile about:blank`):

```mermaid
timeline
    title 32-bit Firefox 161 on the OTW kernel (QEMU, 4 CPUs, 3 GiB)
    0 s : launcher runs 43 ms, 800 system calls, exits 0
        : browser process starts
    a few s : GPU process, then content, RDD, utility processes
    30 s : window "Mozilla Firefox" painted, tab strip and address bar
    60 s : "Welcome to Firefox" dialog over a New Tab, painted
    300 s : still running, no unhandled exception, QMP quit
```

> Screenshot (VM, 1920x1080, at 30 s): the window already painted, with
> "New Tab", "Search or enter address" and the toolbar, and a grey page.
> From 60 s to the end of the run at 300 s: the same
> 1280x950 Firefox window titled "Mozilla Firefox" with its tab strip
> ("New Tab"), toolbar and search field, and the "Welcome to Firefox"
> terms dialog in the middle, with its Continue button. The taskbar shows
> "Mozilla Firefox".

Before, the browser process died in mio's selector before it painted
anything. A few things are still left in the serial log. The GPU process
can't write WebRender's shader cache (`Access is denied`, os error 5),
and `Failed to get D3D11VideoDevice` is the expected fallback when there
is no video decoder.

## What it teaches

A layout written as "pointer-sized fields plus something" is easy to get
right for one bitness and wrong for the other. Padding at the end of a
struct exists only when the alignment needs it, and x86 doesn't need it
here. The bug also hid well. The first entry was always right, so every
single-packet test passed, and the symptom showed up far from the cause:
a Rust mutex in a third-party crate, locking an address that was really
somebody else's key.
