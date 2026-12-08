---
title: "Who writes to ~/.otw? Finding every test that shares the user's drive C: with a throwaway HOME"
date: 2026-12-08
issue: [182, 180]
tags: [testing, concurrency, filesystem, debugging]
description: "Issue #182 listed seven test files that ran Windows programs on the developer's own drive C:. With those seven fixed, running each test binary with a fresh HOME found ten more, and the unit tests: just mapping a program creates files on drive C:."
---

OTW runs Windows programs against a drive C: that is a folder on the
host. Where that folder is comes from one function, `crt::drive_root`:
the `OTW_DRIVE_C` variable if it is set, otherwise `~/.otw/C`. The
default exists for a developer running `otw-vm --run setup.exe`, who
wants the program to stay installed for the next run.

For tests the default is wrong. `~/.otw/C` belongs to the host user, so
every test process on the machine shares it: both job slots of a build
host, other checkouts of the repository, and on a workstation the
developer's own installed programs, along with `C:\TEMP` and the registry file
`C:\WINDOWS\REGISTRY.REG`. That is how the GDI+ tests became flaky
([#180](2026-12-08-one-temp-folder-for-every-test.md)). Two copies of a
program saved and deleted the same file in one shared `C:\TEMP`. With
four copies of the test running at once, 75 of 100 processes failed.

## The list in the issue was a guess

Issue #182 listed the test files that start guest programs and do not set
`OTW_DRIVE_C`: seven of them, found by reading the code for
`Session::spawn` and similar calls. Reading code to find who uses a
default is unreliable, because the default is reached indirectly. A safer
way is to remove the default and see who notices.

So, with the seven listed files already moved to a drive of their own,
every test binary of the default suite (70 of them, found with
`cargo test --no-run --message-format=json`) was run on its own, with
`HOME` and `TMPDIR` pointing at fresh, empty folders. Afterwards the script
checked whether `$HOME/.otw` existed. Ten more binaries had created it,
and so had the unit tests:

| created `~/.otw/C` | test binaries |
|---|---|
| test binaries not in #182's list | audio_vm, dep_vm, eh_vm, hello_vm, hello64_vm, seh64_vm, sound_vm, threads64_vm, tids_vm, winsock_vm |
| unit tests | `otw_vm` (2,183 tests) |

(The seven from the list, and gdiplus_vm before #180, would have shown up
the same way.)

Every one of them left the same files:

```
.otw/C/WINDOWS/Desktop
.otw/C/WINDOWS/SYSTEM/CMD.EXE
.otw/C/WINDOWS/SYSTEM/CONHOST.EXE
.otw/C/WINDOWS/SYSTEM/msiexec.exe  sc.exe  regsvr32.exe  services.exe
.otw/C/WINDOWS/REGISTRY.REG
```

That set gives the cause away. These are not files a program writes.
They are what `crt::prepare_drive` creates: the folders every Windows
installation has, plus stand-in files for the system programs that OTW
runs itself, which installers check for before they start them.
`Vm::new` calls `prepare_drive`. So any test that maps a program, even
one that only checks the import table (`pe_smoke`) or prints "hello",
writes to drive C:. The tests the issue missed were the simple ones: they
never touch a file, so nobody reading them thought about the drive.

```mermaid
flowchart TD
    T["a test: Vm::new(image)"] --> P["crt::prepare_drive()"]
    P --> R{"crt::drive_root()"}
    R -->|"unit test: TEST_DRIVE set"| A["the test's own folder"]
    R -->|"OTW_DRIVE_C set"| B["that folder"]
    R -->|"before: neither"| H["~/.otw/C<br/>(shared by every process of the user)"]
    R -->|"after, in unit tests"| L["$TMPDIR/otw-lib-tests-PID"]
    style H fill:#f88
    style L fill:#8d8
```

## The fix

**Integration tests.** `tests/common/drive.rs` has one function,
`drive::own("tag")`. The first call in a process creates an empty
`$TMPDIR/otw-tag-PID`, points `OTW_DRIVE_C` at it and registers a C
`atexit` handler that removes it. Later calls return the same folder.
`OTW_DRIVE_C` is an environment variable, so all the tests of one binary
share one drive. That was also true of `~/.otw/C`, but now it is shared
by one process instead of the whole machine. The seventeen files (the seven listed and the ten found) call it before
their first `Vm`, and `gdiplus_vm` uses it in place of its own copy of the
code.

Why `atexit`? Rust does not run destructors for statics, and libtest has
no hook for "all tests are done". But libtest ends either by calling
`std::process::exit` (when a test failed) or by returning from `main`.
Both go through the C library's `exit`, which runs the `atexit` handlers.
A test pins this down: it runs its own binary as a child with one test
selected, the child prints the path of its drive, and the parent checks
that the folder is gone once the child has exited.

**Unit tests.** Unit tests that care about the drive already set a
thread-local `TEST_DRIVE`. The rest fell through to `~/.otw/C`. Under
`cfg(test)`, `drive_root` now falls back to a per-process
`$TMPDIR/otw-lib-tests-PID` (removed at exit the same way) and never uses
`$HOME`.

## The numbers

The same script, after the fix, on mini2:

- Each binary alone with a fresh `HOME`: none of the 70 creates
  `~/.otw`.
- Each of the 18 changed test binaries (plus the helper's own test), run
  as two processes at a time for 10 rounds: 0 of 20 processes failed in
  every binary. Afterwards no `otw-*` folder was left in `TMPDIR` and
  nothing was under `HOME`.

The same run also showed something else. The unit tests that give
themselves a drive mostly do not remove it, which leaves 157 `otw-*-PID`
folders in `TMPDIR` on every run (#190).

## What it teaches

- If a fallback is reached indirectly, you cannot find its users by
  reading the code. Take the fallback away, here with a fresh `HOME`, and
  look at what gets created. It took one script and one run.
- The files that were left behind showed which function wrote them. A
  fixed set of system stand-ins pointed at `prepare_drive`, not at any
  program.
- "Per process" is the right unit when the setting is an environment
  variable. Clean it up with `atexit`, which runs on both of libtest's
  exit paths.
