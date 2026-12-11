---
title: "Room for colours nobody asked for: an 8 GiB colour table that only bare metal noticed"
date: 2026-12-11
issue: [336]
tags: [gdi, memory, kernel, testing, debugging]
description: "Starting Windows 95 Paint stopped the whole OS. A 24-bit DIB section's header came with a biClrUsed Paint never set, and OTW made room for that many colours, 8 GiB. On Linux the headless runner never noticed, because the pages are only promised until something touches them."
---

The user opened the Start menu, chose Accessories > Paint, and OTW
stopped: the kernel's blue screen, "Restart the machine to continue".
This was the genuine 32-bit Paint from Windows 95 (`MSPAINT.EXE` with
MFC 3.0) on an image built from that day's master. Paint is one of the
oldest programs OTW runs. It has had a real-program test since the
first weeks, and that test still passed.

## Two runners, one subsystem

OTW runs a Windows program in two ways. On bare metal the program runs
natively in ring 3, and its imports trap into OTW's Win32 subsystem in
the kernel. The headless runner (`otw-vm --run`) runs the same
subsystem as a Linux process and runs the program's code under Unicorn.
The GDI code is the same Rust code in both. So when the runner was
given Paint, it was expected to fail the same way:

```
$ OTW_INPUT="w 3; m 120 100; d; m 160 140; u; w 2" OTW_IDLE_EXIT=3 \
    otw-vm binaries/win95/MSPAINT.EXE --run
...
guest exited with status 0x00000000 after 9829 API calls
```

It did not fail. Neither did a second start with the settings Paint had
saved, nor a third with the thumbnail view switched on in the registry
(Paint's saved `ShowThumbnail`/`ThumbWidth=0` looked like a good
suspect for a while). Whatever stopped OTW happened only on bare metal.

## The message

A test image with Paint on drive C:, booted in QEMU with the serial port
logged, gave the kernel's last words:

```
OTW kernel: asked to run C:\WINDOWS\MSPAINT.EXE
OTW kernel: running C:\WINDOWS\MSPAINT.EXE (32-bit, 4 modules, 19362 imports) after 40 ms of loading
OTW kernel: stopped: panicked at library/alloc/src/alloc.rs:699:9:
memory allocation of 8570923464 bytes failed
```

A request for 8,570,923,464 bytes is not a leak. It is one request,
and the number tells you something: 8,570,923,464 = 4 × 2,142,730,866,
and 2,142,730,866 is 0x7FB77A72. Something wanted room for about two
billion 4-byte things. The kernel has no stack unwinding, so to find
the call, a kernel was built that logs every import a program calls on
the serial port. The last lines before the panic:

```
[api] GDI32.dll!GetDeviceCaps
[api] GDI32.dll!CreateCompatibleDC
[api] MSVCRT20.dll!memset
[api] MSVCRT20.dll!memset
[api] GDI32.dll!SetStretchBltMode
[api] GDI32.dll!CreateDIBSection
OTW kernel: stopped: panicked at ... memory allocation of 8570923464 bytes failed
```

## biClrUsed

`CreateDIBSection` reads the program's `BITMAPINFOHEADER` with
`read_dib_info`. That function works out how many colour-table entries
there are:

```rust
let color_count = if bpp <= 8 {
    if clr_used == 0 || clr_used > (1 << bpp) { 1usize << bpp } else { clr_used as usize }
} else {
    clr_used as usize
};
let mut colors = Vec::with_capacity(color_count);
if bpp <= 8 {
    // ... read the table into `colors`
}
```

For 1, 4 and 8 bits a pixel, `biClrUsed` is clamped to the 2, 16 or 256
entries a table can have. Above 8 bits, `biClrUsed` counts an optional
colour table. GDI does not use it to make a section, and many programs
never fill it in. Paint's 24-bit picture header came with
`biClrUsed = 0x7FB77A72`: Paint never sets the field, so it holds
whatever that memory held before. The colours are read only for 8 bits and fewer, so
`colors` stays empty. But `Vec::with_capacity` had already asked for
room for 0x7FB77A72 `u32` colours: 8 GiB.

Windows makes the section, and Paint goes on to draw in it. OTW asked
its heap for 8 GiB, and on bare metal that heap is the kernel's.

```mermaid
sequenceDiagram
    participant P as MSPAINT.EXE
    participant G as OTW GDI (read_dib_info)
    participant H as Heap
    P->>G: CreateDIBSection(hdc, {24 bpp, biClrUsed = 0x7FB77A72})
    G->>H: Vec::with_capacity(0x7FB77A72) = 8,570,923,464 bytes
    alt headless runner (Linux)
        H-->>G: OK: address space promised, no page touched
        G-->>P: a section, the 8 GiB never used
    else bare metal
        H-->>G: no: the kernel heap has 3 GiB at most
        G->>G: handle_alloc_error, panic
        Note over G: the whole OS stops (blue screen)
    end
```

## Why the runner never noticed

On Linux, a large allocation is an `mmap` of anonymous memory, and with
the default overcommit setting the kernel promises the pages without
providing any. `Vec::with_capacity` writes nothing, so no page of the
8 GiB was ever touched, and the process's resident size did not change.
The runner went on, Paint drew, and the real-program test passed. The
same request on bare metal goes to a heap with real memory behind every
byte, and that heap said no. In Rust, a failed allocation aborts; in a
`no_std` kernel it ends in the panic handler, which stops the machine.

The bug was not new: that line dates from the first commit. What was
new is the value. `biClrUsed` is uninitialised in Paint, so its value
depends on what was in that memory before, and that changes whenever
OTW changes what runs earlier in the process. Under the headless runner
the leftover value is small even today. On the bare-metal build of
that day it was 0x7FB77A72.

## The fix

Room is made for colours only where colours are read:

```rust
let mut colors = Vec::with_capacity(if bpp <= 8 { color_count } else { 0 });
```

A second, related gap was in the bare-metal kernel's reads of a
program's memory. `Runner::read` made its buffer first and checked the
pages after:

```rust
let mut bytes = vec![0u8; len];
(self.touch(address, len) && self.space.read(address, &mut bytes)).then_some(bytes)
```

Any call given a wrong length, a few gigabytes, would have stopped the
kernel the same way before the page check could fail it. Now
`memory::range_usable` comes first. It refuses a range that ends past
the program's part of the address space (4 GiB for a 32-bit program)
before asking about any page, and stops at the first page that is
missing. Only then is the buffer made. The lock-free reads of a
thread's stack (`read_present`, `read_bytes_unlocked`) check the same
way.

## Tests that see what bare metal sees

The unit tests pin both fixes with OTW's code alone:

- `a_24_bit_section_takes_no_room_for_the_colours_its_header_leaves_as_it_was`
  makes Paint's header (24 bits, `biClrUsed = 0x7FB77A72`) and checks
  that `read_dib_info` keeps a colour vector with a capacity of 0, that
  the section draws, and that an 8-bit header with the same
  `biClrUsed` still gets its 256 colours.
- `a_range_past_a_32_bit_programs_memory_is_refused_before_any_page_is_asked`
  and `a_range_is_asked_page_by_page_and_not_past_the_first_missing_one`
  check `range_usable`: Paint's 8,570,923,464 bytes are refused with no
  page asked, a range that wraps past the end is refused, and a long
  range stops at the first hole.

The real-program test (`tests/paint_alloc.rs`, run by
`make test-real`) runs Paint headless under a global allocator that
records the largest block OTW asks for, and fails above 256 MiB.
Overcommit hides a big request from the process, but an allocator that
counts still sees it. It cannot replay #336 by itself: under the runner
the leftover `biClrUsed` in Paint's header happens to be small, and the
test passes with or without the fix. Leftover memory is not something a
test can count on, so the unit test above carries Paint's actual value,
and the allocator test guards against the next request of this kind.

## What it teaches

A test environment that is more forgiving than the real one passes code
that is not correct. Linux's overcommit turned "allocate 8 GiB" into a
no-op, so the headless runner could not show the one difference that
mattered. The bare-metal kernel's heap has a byte of memory behind
every byte it gives out. A test that wants to stand in for bare metal
has to measure what bare metal would refuse.

The other lesson is about values a program leaves unset. Windows ignores
`biClrUsed` above 8 bits a pixel, and decades of programs have relied
on that. An implementation that reads a field Windows ignores, even
just to size a buffer, has to be ready for any value in it.
