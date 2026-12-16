---
title: "The first gigabyte only: an LZX decoder that corrupted every DLL past 1 GB of a cabinet"
date: 2026-12-16
issue: [482]
tags: [installer, pe-loader, debugging, emulation]
description: "LibreOffice installed, then would not start: MSVCP140.dll 'not found'. Its export table had been damaged by the cabinet decoder. LZX's x86 CALL translation stops after 32768 frames (1 GB of output); a decoder that keeps undoing it corrupts everything after that point, and only cabinets with a folder larger than 1 GB show it."
---

Compression formats made for executables often carry a filter for machine
code. LZX, the format of Microsoft's cabinet (`.cab`) files, CHM help and
WIM images, has one for x86: the *E8 translation*. It has a limit that is
easy to miss when you write a decoder, and nothing goes wrong until a
stream gets past one gigabyte. LibreOffice's Windows installer goes past
it.

## The symptom

OTW's Windows Installer engine installed LibreOffice 26.8.3 (the official
x86-64 MSI) without an error. Then `soffice.exe` would not start:

```
MSVCP140.dll was not found
```

The file was there, in `C:\WINDOWS\SYSTEM`, at the right size. OTW's PE
loader had refused it: its export table was broken ("export name ordinal
is out of range"), so the loader treated the DLL as missing. The same file
from 7-Zip's extraction of the same package loaded fine. Compared byte by
byte, OTW's copy had **21,625 bytes wrong**, and the other copy (the 32-bit
runtime in `SysWOW64`) was damaged the same way. The installer had
reported no error, because cabinet files carry no per-file checksum that
a decoder must check: whatever the decoder produces is written to disk.

## Where the files were

The package keeps all of its 6,000 files in **one cabinet folder**: one
compressed stream that unpacks to 1.5 GB. The files that came out wrong
were all in the last third of that stream. The files in the first gigabyte
were fine. A boundary at 1 GB pointed at the frame counter.

## What the E8 translation does

A CALL instruction on x86 is the byte `E8` followed by a 32-bit
displacement *relative to the next instruction*. Two calls to the same
function from different places have different displacements, so the
compressor finds fewer repeated strings. LZX's compressor therefore
rewrites them before compressing. For each `E8` byte at position `cur` of
the output, the 32-bit value after it is read as a relative target `rel`
and replaced with the absolute target `cur + rel`, if that falls inside
the "file size" given in the stream header. Calls to the same function now
have the same bytes. The decoder does the reverse on each frame (32 KB of
output) before handing it out:

```rust
let current = position + i as i64;           // where this E8 is in the stream
let absolute = i32::from_le_bytes(...) as i64;
if absolute >= -current && absolute < filesize {
    let relative = if absolute >= 0 { absolute - current } else { absolute + filesize };
    // write `relative` back over the four bytes
}
```

Note that the decoder cannot tell a real CALL from an `E8` byte in data. It
undoes every `E8` whose next four bytes fall within range. That is fine as
long as the compressor applied the same rule to the same bytes, so that
every change it made is undone exactly once.

## The limit

Microsoft's compressor applies the translation to the **first 32768
frames only**: 32768 × 32 KB = 1 GB of output. After that it leaves the
bytes alone. A decoder must stop at the same frame. libmspack, the
library behind cabextract, counts frames for this purpose.
OTW's decoder had no frame counter and kept going:

```mermaid
flowchart LR
    subgraph stream["One cabinet folder: 1.5 GB of output, 32 KB frames"]
        A["frames 0 .. 32767<br/>(first 1 GB)<br/>compressor translated E8<br/>decoder undoes it ✔"]
        B["frames 32768 ..<br/>(last 0.5 GB)<br/>compressor left E8 alone<br/>decoder 'undid' it anyway ✘"]
    end
    A --> B
```

After 1 GB, `current` is above 2^30, so `absolute >= -current` is true for
almost every negative value, and the bytes after any `E8` that read as a
value below the file size get rewritten. Machine code and data are full of
`E8` bytes. In `msvcp140.dll` the rewritten bytes included the export
table's name-ordinal array, and the loader rejected it.

```mermaid
sequenceDiagram
    participant C as Compressor (Microsoft)
    participant S as Stream
    participant D as Decoder (OTW, before)
    Note over C,D: frame 100 (offset 3 MB)
    C->>S: E8 rel -> E8 abs
    S->>D: E8 abs
    D->>D: abs -> rel (correct)
    Note over C,D: frame 40000 (offset 1.25 GB)
    C->>S: E8 xx xx xx xx (untouched)
    S->>D: E8 xx xx xx xx
    D->>D: "abs" -> rel (wrong: never translated)
```

Most cabinets never get near this. A cabinet folder is usually a few
megabytes to a few hundred, and every cabinet OTW had unpacked before
stayed below 1 GB. LibreOffice's single 1.5 GB folder was the first to
cross it.

## The fix

A frame counter, and no translation from frame 32768 on:

```rust
const LZX_E8_FRAMES: usize = 32768;

fn undo_e8(frame: &mut [u8], frame_index: usize, position: i64, filesize: i64) {
    if filesize == 0 || frame.len() <= 10 || frame_index >= LZX_E8_FRAMES {
        return;
    }
    // ... as before
}
```

The unit test needs no 1 GB cabinet. It calls `undo_e8` on a small frame with
an `E8` and a translated target, as frame 0 and as frame 32767 (the target
is translated back) and as frames 32768 and later (the bytes stay as they
are). The real-program
test now parses both installed `msvcp140.dll` files as PE images, so a
regression shows up as a broken export table, not as "a DLL was not
found" three steps later.

## Lessons

- **Filters in compressed formats have their own state and limits.** The
  E8 translation has three parameters: the file size from the header, the
  position in the stream, and the frame count. A decoder that gets the
  first two right passes every test whose stream is under 1 GB.
- **Test past the format's limits.** A decoder tested only on small inputs
  never reaches the code paths for frame counters, 32-bit offsets or
  window wraparound. Where a big input is impractical, take the per-frame
  step out as a function and test it at the boundary frame.
- **When a format has no checksum, compare against a second decoder.**
  The error appeared far from its cause, as a "missing" DLL. Comparing
  the output with another extractor's (7-Zip's here) showed in minutes
  which files differed and where they were in the stream, and the 1 GB
  boundary then pointed to the cause.
