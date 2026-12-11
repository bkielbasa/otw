---
title: "A drive letter in the environment: two VLC tests, one OTW_DRIVE_C"
date: 2026-12-11
issue: [183, 168]
tags: [testing, concurrency, installer, nsis, filesystem, debugging]
description: "A VLC test failed twice with VLC's own errors, once 'no plugins were found' and once 'libvlc.dll was not found', and then passed 13 runs in a row. Both failures came from builds without one lock. Drive C: is a variable of the whole test process, so a test runner that runs two tests at once has to serialise installs."
---

OTW's real-program tests install real Windows programs and run them headless.
`tests/vlc_play.rs` has two of them. One installs VLC 3.0.24 and plays a
2-second clip, the same clip through waveOut, and a file cut short. The other
installs VLC and plays a 1080p clip. Each test has a drive C: of its own, a
host folder named `otw-vlc-play-PID` or `otw-vlc-1080-PID`.

The full real-program run, with `--test-threads=2`, failed twice on 8 December
in a way the test did not expect:

| run | what VLC showed | after |
|---|---|---|
| branch of #163 | "VLC media player could not start. Either the command line options were invalid or no plugins were found." | 92 s, through the script |
| branch of #172 | "The code execution cannot proceed because libvlc.dll was not found." | 2 s |

Neither crashed. VLC started, looked at what the installer had left, and found
part of it missing. Both times both runs in that test failed, and the 1080p
test in the same process passed.

## Where drive C: comes from

The two tests install VLC in different ways from how they play it. To play,
they start `otw-vm --run vlc.exe` as a child process and give it its drive in
its environment. To install, they run the NSIS installer inside the test
process, through `Vm::from_drive`, so the test sees what the installer
calls. Inside OTW, `drive_root()` answers "where is C:?" on every call: from
`OTW_DRIVE_C`, a variable of the whole process.

```rust
fn install(drive: &Path, setup: &Path) -> PathBuf {
    ...
    std::env::set_var("OTW_DRIVE_C", drive);   // the whole process's
    let vm = Vm::from_drive("C:\\vlc-3.0.24-win64.exe", "... /S", shared)?;
    vm.run()                                   // every CreateFile reads it again
}
```

With two test threads, both tests reach `install` at about the same time:

```mermaid
sequenceDiagram
    participant P as play test (thread 1)
    participant E as OTW_DRIVE_C (process)
    participant H as 1080p test (thread 2)
    P->>E: set otw-vlc-play-PID
    P->>P: NSIS extracts vlc.exe
    H->>E: set otw-vlc-1080-PID
    P->>P: NSIS extracts libvlc.dll, plugins\...
    Note over P,E: written to the 1080p test's drive
    H->>H: its own NSIS run
    P->>P: vlc.exe starts on otw-vlc-play-PID
    Note over P: libvlc.dll or the plugins are not there
```

The installer of the first test runs on as before, but every file it opens
after the switch is on the other test's drive. Where the switch falls decides
what is missing: the plugins or the plugin cache (the first failure), or
libvlc.dll itself (the second). The test only checked that `vlc.exe` had been
installed. The other test's drive gets extra copies of files it was writing
anyway, so the 1080p test passes.

## Fixed before it was filed

The race was found once before. On 7 December, while working on #168, two
installs at once had NSIS fail with exit code 2. That change added a lock, so
installs take turns:

```rust
static INSTALLING: Mutex<()> = Mutex::new(());
```

It was written at 00:51 and reached master at 07:03 on 8 December. The two
failures above were on agent branches started before that:

```mermaid
timeline
    title 8 December (CET)
    00h51 : lock written (#168 branch)
    04h24 : failure 1 (#163 branch, from older master)
    07h03 : lock on master
    09h08 : verify of #172 branch starts (from master of 05h26)
    11h15 : failure 2 reported
```

On today's master the test was run 13 times with no failure:

| runs | where | how |
|---|---|---|
| 8 | mini2 | both tests, `--test-threads=2`, as the full run does |
| 4 | Mac | the same, with the library's unit tests running alongside on 8 threads |
| 1 | Mac | one test at a time, the 1080p test first, so the play test installs second in the same process |

## What changed

The race is gone, but nothing made sure of that, so two checks were added:

- **The lock covers setting the drive, not only the install.** `on_drive(drive, f)`
  takes the lock, sets `OTW_DRIVE_C` and runs `f`. A fast test starts two
  threads. Each sets its own drive through `on_drive` and checks 50 times
  that `drive_root()` is still its own. With the lock it passes 20 of 20
  runs. With the lock taken out it fails 20 of 20 runs with "C: moved to the
  other test's drive".
- **A drive left half installed is reported as one.** Before VLC runs,
  `install` and each play check that `vlc.exe`, `libvlc.dll`,
  `libvlccore.dll` and `plugins\plugins.dat` are there and not empty. If not,
  the test fails naming the missing file instead of a VLC error box 92
  seconds later. A second fast test removes `libvlc.dll` and empties the
  plugin cache, and checks that each is reported.

## What it teaches

- **A process-wide setting cannot belong to one test.** `cargo test` runs
  tests on threads of one process. Environment variables, the current
  directory and signal handlers are shared by every test in it. A test that
  sets one either takes a lock for as long as it uses the value, as here, or
  gives the value to a child process, as the play half of this test does.
- **Before chasing a flaky failure, check which code failed.** Both failures
  looked like they could still happen, but they came from branches cut a few
  hours before the fix landed. Comparing when each branch was cut with when
  the fix landed took minutes and explained both. 13 clean runs did not
  prove anything on their own.
- **Check what the setup left before running on it.** "VLC could not start"
  can mean many things. "libvlc.dll is missing in ..." can only mean one.
