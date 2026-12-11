---
title: "Tests that passed by not running: a missing folder, an idle-round wait, and a crash that made IE5's test pass"
date: 2026-12-12
issue: [384, 386]
tags: [testing, installer, debugging, input, kernel32]
description: "For days OTW's full check reported every real-program test green while a dozen of them never ran: their installers were looked for in a folder the check's fresh checkouts don't have. Turning them on found IE5 Setup broken since December 4, a test 'hang' that was only missing output, and an IE5 pass that had always come from a crash."
---

OTW has two kinds of tests. Unit tests pin down one behaviour of OTW's
own code; "real-program" tests (`#[ignore]`, run by `make test-real`)
install and drive real Windows programs: Notepad++, NotepadNext, the
Visual C++ runtime, IrfanView, IE5, Paint, Firefox, VLC. Before every
merge a script runs both kinds on a build host and reports something like
"38 real-program tests ok".

## Green, and not run

Looking at how long each real-program test took, a dozen of them took
0.00 s:

| test binary | time |
|---|---|
| `vlc_play` | 292 s |
| `firefox_start` | 151 s |
| `notepadpp_setup` | **0.00 s** |
| `ie5_setup` | **0.00 s** |
| `vcredist_setup` | **0.00 s** |
| `paint_alloc` | **0.00 s** |

Installing Notepad++ in no time at all is not plausible. Those tests look
for their installer in the repository's `binaries/apps/` folder and, if it
is not there, print `skipping: … is not present` and return: a passing
test. `binaries/` is not in git (the programs are not ours to
distribute), and the check runs in a fresh checkout per run. So every one
of those tests had skipped, in every check, while the summary said "ok".
libtest captures a passing test's output, so the "skipping" line was never
seen either.

```mermaid
flowchart LR
    A[full check: fresh checkout] --> B{binaries/apps/npp….exe?}
    B -- no --> C["eprintln skipping (captured)"] --> D[return: test ok]
    B -- yes --> E[install and drive Notepad++] --> F[assertions]
```

The check now links the build host's installer folder into
`binaries/apps/` before the real-program tests, runs them with
`--show-output`, and prints how many skipped and why. The first run with
them really running found five failures.

## A "hang" that was only missing output (#386)

`firefox_stub_download` ended without any `test … ok` or `test result:`
line, which looked like a crash or a hang. It wasn't: the stub installer's
VM runs on the test thread and cannot be stopped from outside, so the test
has a watcher thread that ends the process with `std::process::exit(0)`
once the installer has done its work. libtest prints its result lines when
the test function returns, which it never does. The test now prints its
own verdict in libtest's format before it exits:

```
test the_stub_installer_downloads_verifies_and_installs_firefox ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out (ended by its watcher)
```

## IE5: broken since December 4 (#384)

`ie5_installs_and_shows_a_page` failed after 8 s: "IEXPLORE.EXE was
installed". A `git bisect` over ten builds (each a 15-minute test run on a
build host) found the first bad commit: f7ddf394 of December 4, "the
keyboard follows the foreground window".

The test drives IE5 Setup with a script of input steps. `w N` waits N
*idle rounds* of the message loop; `t N` waits N seconds. While the
install runs, the wizard starts helper programs one after another, and
OTW lends the rest of the script to each child (so a child's dialog can
take the clicks meant for it). f7ddf394 added a rule for WiX Burn: a
parent that has the foreground takes back a script it lent to a child that
has not looked for input yet. IE5's install helpers never look for input,
so the wizard took its script straight back, and its `w 300` counted down
while the install was still copying files:

```mermaid
sequenceDiagram
    participant S as input script
    participant W as ie5wzd (wizard)
    participant C as install child
    Note over S,C: before f7ddf394
    W->>C: lends "w 300; Next; w 5; Next; w 60"
    C-->>C: copies files (no input asked)
    C->>W: exits, script returns
    S->>W: w 300 counts down, then Next on "Restart" page
    Note over S,C: since f7ddf394
    W->>C: lends the script
    W->>W: has the foreground: takes it back at once
    S->>W: w 300 counts down during the copy
    S->>W: Next, Next land on the progress page
    W-->>W: script empty: modal dialog cancelled, exit after 9 s
```

On the Mac it failed even without the take-back: a faster host gets
through 300 idle rounds before the install starts its first child. A wait
for real work counted in idle rounds depends on the host's speed; the test
now waits in seconds (`t 60`) for the install.

## A pass that came from a crash

With the wait fixed, the wizard still never showed its last pages, even at
the "good" commit. It stopped on

```
unimplemented import KERNEL32.dll!GetProcessVersion
```

and died with an access violation. The test had passed because, when the
wizard's process ended, OTW ran the restart steps that install
`IEXPLORE.EXE` and register MSHTML, which is all the test checked.
`GetProcessVersion` now returns the subsystem version from the program's
PE header (4.0 for IE5's wizard). The wizard then shows "Installation
Incomplete" and "Restart Computer" as on Windows 95, and the test's last
step keeps input pending (`t 120`) so the restart's RunOnceEx progress box,
which registers MSHTML, is not cancelled for lack of input.

The test now passes in about 190 s on both build hosts, by running.

## What it teaches

- A test that skips silently is a test that passes. If a skip is
  possible, count the skips where the results are read.
- A whole-suite "ok" can hide a test that never ran; per-test timings
  show it at once (nothing real takes 0.00 s).
- Waits in a scripted UI test should be in the unit the awaited work is
  in: seconds for an install, idle rounds only for "after the UI settles".
- A pass deserves the same suspicion as a failure: IE5's came from a
  crash that happened to do the right thing on its way out.
