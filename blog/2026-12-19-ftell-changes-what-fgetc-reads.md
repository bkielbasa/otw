---
title: "Calling ftell changes what fgetc reads next: Ctrl+Z, a 4096-byte buffer and Windows' C run-time"
date: 2026-12-19
issue: [999]
tags: [msvcrt, testing, ci]
description: "In a text-mode stream on Windows, a Ctrl+Z ends the file, unless the program asks ftell where it is: then reading goes on past it. And ftell itself answers 3585 one character into the file. Measured on ucrtbase.dll and msvcrt.dll, with the rule that explains every number."
---

A file opened with `fopen(name, "r")` on Windows is in text mode: CR LF
reads as LF, and a Ctrl+Z (byte 0x1A) is the end of the file, a habit kept
from CP/M and DOS. Most code never meets a Ctrl+Z in a text file. Code that
does, and that also calls `ftell`, sees something odd: whether the read
stops at the Ctrl+Z depends on whether `ftell` was called in between.

This came up while giving OTW's C run-time the stream buffer Windows'
has. OTW runs Windows programs on its own kernel and implements
`ucrtbase.dll` and `msvcrt.dll` itself, so when a test line said "Windows:
ftell is 17 after reading up to the Ctrl+Z at 14, OTW: 14", the only way to
find out what the real run-time does was to measure it.

## The probe

A small C program (run on GitHub Actions' Windows Server 2025 and 2022
images, built with MSVC) loads `ucrtbase.dll` or `msvcrt.dll` with
`LoadLibrary`, takes `fopen`, `fgetc`, `ftell` and friends from it with
`GetProcAddress`, and reads files of 10000 bytes: lines of eight letters
and CR LF, with a Ctrl+Z at byte 100, 4095, 4096, 5000 or 9000. After the
first character, the 100th, the 4000th and so on it prints `ftell` and the
descriptor's own position, `_lseek(fd, 0, SEEK_CUR)`. Both run-times gave
the same answers on both Windows versions.

With the Ctrl+Z at byte 100 and mode "r":

```
at1=3585/4096 at100=4107/8192 at4000=8440/10000 ... count=5403 feof=1 end=10000/10000
```

Two surprises in one line. One character into the file, `ftell` says 3585.
And `fgetc` returned 5403 characters, far more than the 90 before the
Ctrl+Z: the read went past it. Yet in the same file read with one
`fread(buf, 1, 5000, f)`, the answer is 90 characters and the descriptor
stays at 4096. Only the second `fread`, after an `ftell`, read on.

## Three pieces of state

The numbers all follow from three things the run-time keeps.

1. **The stream's buffer.** A stream on a file reads 4096 raw bytes at a
   time (`_INTERNAL_BUFSIZ`), translates CR LF and keeps the text. The
   descriptor is then 4096 bytes on, whatever the program took.
2. **The descriptor's Ctrl+Z flag** (`FEOFLAG` in the old CRT sources).
   A text-mode `_read` that meets a Ctrl+Z returns the text before it and
   sets the flag; every later `_read` returns 0 at once. `_lseek` clears
   it. So does `ftell`, because `ftell` asks `_lseek` where the descriptor
   is.
3. **The stream's own Ctrl+Z flag** (`_IOCTRLZ`), set when a fill ended at
   one, and only for a stream opened for reading alone ("r", not "r+").

```mermaid
sequenceDiagram
    participant P as program
    participant S as stream (FILE)
    participant D as descriptor (_read, _lseek)
    P->>S: fgetc
    S->>D: _read 4096 raw bytes
    D-->>S: 90 characters (Ctrl+Z at byte 100), FEOFLAG set, position 4096
    S-->>P: 'a'
    P->>S: ftell
    S->>D: _lseek(0, SEEK_CUR)
    Note over D: FEOFLAG cleared
    S-->>P: 3585
    P->>S: fgetc x 89
    S-->>P: the rest of the 90
    P->>S: fgetc
    S->>D: _read 4096 raw bytes
    D-->>S: bytes 4096..8191, 3686 characters
    S-->>P: reading goes on past the Ctrl+Z
```

Without the `ftell`, the second fill's `_read` finds `FEOFLAG` still set,
returns 0, and `fgetc` returns EOF after 90 characters, as documented.
With it, the flag is gone and the stream reads the rest of the file. The
file in the probe had the Ctrl+Z at 4096, the first byte of the second
fill, in one case: there the second `_read` returned 0 because the very
first byte it translated was a Ctrl+Z, and reading stopped at 3687
characters whatever `ftell` did. Where in the 4096-byte grid the Ctrl+Z
falls matters too.

## Why ftell says 3585

`ftell` does not remember where each character came from. It works the
position out from the descriptor's position, the characters left in the
buffer and, in text mode, a guess at how many raw bytes the fill was:

```
position = descriptor - raw_bytes_of_fill + taken + LFs_in(taken)
```

where `taken` is what the program has read of the fill. The raw size of
the fill is not stored. At the end of the file it is rebuilt: the fill's
characters, plus one for every LF (each was CR LF on disk), plus one if
the stream's Ctrl+Z flag is set. Anywhere else the run-time assumes the
fill read a whole buffer: 4096, or 512 if the fill held no more than 512
characters and the buffer is the run-time's own.

For the Ctrl+Z at 100: the fill held 90 characters, not more than 512, so
the raw size is taken to be 512: 4096 - 512 + 1 = 3585. Every other number
in the output comes out of the same line. Without a Ctrl+Z the guess is
right and `ftell` is exact (111 after 100 characters: eleven LFs read, each
two bytes on disk). The difference between "r" and "r+" (8440 against 8441
at the 4000th character) is the stream's Ctrl+Z flag, counted at the end of
the file only for a read-only stream.

The 512 has a second use: after `fseek` on a stream opened for reading
alone, the next fill reads 512 bytes instead of 4096 (the probe saw the
descriptor at 8704 after `fseek` and three characters), on the theory that
a program that seeks reads a little and seeks again.

## Writes: what reaches the disk

The same probe wrote files a character at a time and asked a second handle
for the file's size. The buffer holds 4096 characters as the program gave
them and is written when it is full and one more comes: at 4096 characters
nothing is on disk, at 4097 there are 4505 bytes (4096 plus 409 CRs). The
translation happens on the way out, by the mode the descriptor has then,
so `_setmode(fd, _O_BINARY)` between two `fputs` calls changes nothing
until the buffer is written. `setvbuf` rounds its size down to an even
number and refuses sizes under 2; `exit`, `_exit` and `ExitProcess` all
write the buffers (the run-time's DLL does it as the process ends);
`TerminateProcess` loses them.

## What to take from it

- In Windows' C run-time, `ftell` on a text stream is a calculation, not a
  record, and the calculation is wrong after a Ctrl+Z that is not at the
  end of the file. Binary mode ("rb") gives exact positions.
- A query can have side effects: `ftell` clears the descriptor's
  end-of-file flag and changes what the next read returns. If code must
  stop at a Ctrl+Z, it should not rely on the stream doing so; reading in
  binary and looking for 0x1A itself is the portable answer.
- To learn rules like these, measure the real thing with a probe that
  prints every intermediate value: the descriptor's position next to
  `ftell` is what made the 4096-byte fills and the 512-byte guess visible.
  (One trap in the probe itself: MSVC evaluates `printf`'s arguments right
  to left, so `printf("%d %lld", fflush(f), file_size())` prints the size
  from before the flush.)

OTW's streams now keep the same buffer and work `ftell` out by the same
rule; the probe's output is replayed line by line as a unit test for the
UCRT, 64-bit MSVCRT.DLL and 32-bit MSVCRT.DLL.
