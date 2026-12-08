---
title: "One C:\\TEMP for every test on the machine: a flaky GDI+ test that wasn't about GDI+"
date: 2026-12-08
issue: [180]
tags: [testing, concurrency, filesystem, debugging, gdi]
description: "The GDI+ tests failed now and then with a different check each time. The renderer was fine: two Windows programs in two different test processes were saving, reading back and deleting the same file in a C:\\TEMP that, without a drive of its own, every OTW run on the host shares."
---

OTW tests its GDI+ implementation with two small Windows programs,
`GDIP.EXE` (x64) and `GDIP32.EXE` (x86), built from one C file. Each one
runs a few hundred checks against the flat GDI+ API (load a PNG, save it,
read it back, lock its bits, draw paths, pens, text), then paints a scene
in a window that the Rust test compares pixel by pixel. The program's exit
code says how the checks went: 0 when all passed, otherwise
`100 × first failed check + number failed`. So exit code 4502 means
"check 45 was the first to fail, and 2 failed in all".

Issue #180 was about those two tests failing now and then on the build
host, and about the failing check moving around:

| run | 64-bit | 32-bit |
|---|---|---|
| verify | exit 201 (check 2, 1 failed) | ok |
| rerun 1 | ok | exit 4502 (check 45, 2 failed) |
| rerun 2 | ok | ok |
| rerun 3 | ok | ok |

A drawing bug fails the same check every time. A check that moves
suggests that something is shared.

## What the failing checks have in common

Check 2 is the program writing a test PNG to its temporary folder. Check
45 is one of the pixel checks on a PNG that the program has just saved
to a file and loaded back. Both concern files, and the drawing checks
around them passed. At the time, both programs named their files the same
way (`%TEMP%\gdip-test.png`, `%TEMP%\gdip-saved.png`), and the test
harness runs the 32-bit and the 64-bit test in one process on two
threads. So `GDIP.EXE` could delete or rewrite the file `GDIP32.EXE` was
reading. That had already been fixed while the guests were rebuilt for
#169: each bitness now puts a `6` or a `3` in front of its file names.

To confirm it, the guests from before #169 were put back into the
current tree, and the test binary ran 100 times on the build host
(mini2), one process at a time. 43 of the 100 failed, with exit codes
5201 (20 times), 201 and 202 (8 each), 4502 (6), 307, 305, 4501, 203:
the two codes from the issue among them. The current guests passed 100 of
100 runs the same way, and 30 of 30 under `cargo test`.

So the threads no longer collide. The question was whether anything else
was still shared. One process at a time is not how these tests run,
though.

## Where C:\TEMP is

In OTW's headless runner, drive C: is a host folder: `$OTW_DRIVE_C` if set,
otherwise `~/.otw/C`. The test programs run under the legacy user, whose
`GetTempPath` is `C:\TEMP\`, so their files go to `~/.otw/C/TEMP/`.
`~/.otw/C` is per host user, not per checkout or per process.

The build host has two job slots. Several agents use them at once, each
in its own checkout, and each full check runs all the real-program
tests. So two copies of `gdiplus_vm` in two checkouts can run in the
same second, and their `GDIP.EXE`s both write `~/.otw/C/TEMP/6gdip-saved.png`.
The per-bitness names don't help there: both processes run a `GDIP.EXE`.

```mermaid
sequenceDiagram
    participant A as test process A<br/>(slot 1) GDIP.EXE
    participant T as ~/.otw/C/TEMP<br/>(one per host user)
    participant B as test process B<br/>(slot 2) GDIP.EXE
    A->>T: GdipSaveImageToFile(6gdip-saved.png)
    B->>T: GdipSaveImageToFile(6gdip-saved.png) truncates and rewrites
    A->>T: GdipLoadImageFromFile(6gdip-saved.png)
    T-->>A: B's file, half written
    Note over A: check 45 fails (wrong pixels)
    B->>T: DeleteFileW(6gdip-saved.png)
    A->>T: read_file(6gdip-saved.png)
    T-->>A: ERROR_FILE_NOT_FOUND
    Note over A: e.g. exit 4502: first failed check 45, 2 failed
```

## Reproducing it

A small script started N copies of the already built test binary at
once and counted the processes whose tests failed. On mini2, with the
binary as it was (current guests, no drive of its own):

| how it ran | processes failed |
|---|---|
| 1 at a time, 100 rounds | 0 of 100 |
| 4 at once, 25 rounds | **75 of 100** |

The exit codes were all over the place, just like in the issue: 307,
7910, 13911, 5201, 13907, 15604, 4506, 4510, and also **4502**, the very
code from the report. The ones checked by hand were checks on a file
round trip: check 3 loads the PNG the program has just written, and
check 45 tests a pixel of the PNG it has just saved and loaded back.
The GDI+ code was never at fault. Two programs were using one folder.

## The fix

The test now gives its process a drive C: of its own before it starts a
program: `OTW_DRIVE_C=$TMPDIR/otw-gdiplus-<pid>`. The two tests in one
process share that drive, and the per-bitness file names keep them
apart. Two processes no longer share anything.

| how it ran | before | after |
|---|---|---|
| 1 at a time, 100 rounds | 0 of 100 failed | 0 of 100 failed |
| 4 at once, 25 rounds | 75 of 100 failed | 0 of 100 failed |

It also stops these tests from writing to the developer's own
`~/.otw/C`, which on a workstation is the drive their real programs
are installed on.

## What it teaches

- **A failure that moves between checks is about something shared, not
  about the code being checked.** The exit code that encodes "first
  failed check" made this visible: all the failing checks were about
  files.
- **"The two tests share a file" covers more than one process.** Fixing
  the shared name between the two threads left the folder shared with
  every other test process on the host. A test that writes files needs
  a folder that belongs to it, not a name that is probably unique.
- **Reproduce the real conditions.** A hundred runs one after another
  all passed. Four at once failed three times out of four.
  Running tests in a loop doesn't show a race between processes unless
  the loop runs them side by side.
