---
title: "A script left for process 1, and three more: what real-program tests found once they stopped skipping"
date: 2026-12-11
issue: [383, 385]
tags: [testing, debugging, processes, input, installer, gdi, qt, fonts]
description: "Once the full check really ran the installer tests, two NotepadNext tests hung and a Visual C++ Redistributable test failed on the Mac. Behind them: an empty scripted input that the next run's first program took as its own, a GetDIBits that wrote 8 bytes past Qt's stack buffer and broke its /GS cookie, a menu laid out in other fonts on another host, and an underscore in macOS's temporary folder."
---

OTW runs Windows programs on its own kernel. For tests, the same Win32
code runs under a headless runner, which takes its mouse and keyboard
input from a script: `OTW_INPUT="t 6; m 643 516; d; u; ..."` (wait six
seconds, move, button down, button up). Some tests run real installers this
way: the Visual C++ 2015-2022 Redistributable, NotepadNext's NSIS
installer, then NotepadNext itself.

## The symptom: tests that never ran

Those tests look for their installer in `binaries/apps/`. The installers
are not in the repository, and the full check ran in fresh git worktrees
where `binaries/` did not exist. Every such test printed
`skipping: vc_redist.x64.exe is not present` and passed. On 2026-12-11 the
check started linking the installers in. The first run where the tests
really ran found:

- `notepadnext_keys` and `notepadnext_runtime`: "has been running for over
  60 seconds", and then nothing. No `ok`, no `test result` line. The
  real-program phase took 65 minutes instead of about 12.
- `vcredist_setup`: failed after 1.9 s at the check of the second install,
  on the Mac only. On mini2 (x86-64 Linux) it passed.

## The failure on the Mac: an underscore in someone else's path

The assertion that failed printed an empty message, and its message is the
installer's log. So the test had found no log. It picks WiX Burn's log from
the temporary folder by name: the bundle's own log is
`dd_vcredist_amd64_20261211211159.log`, and each package has its own,
`dd_vcredist_amd64_20261211211158_000_vcRuntimeMinimum_x64.log`. To tell
them apart, the test counted underscores. It counted them in the whole
path:

```rust
.filter(|p| name.starts_with("dd_vcredist_amd64_") && p.to_string_lossy().matches('_').count() == 3)
```

On Linux the drive is under `/tmp`. On macOS `std::env::temp_dir()` is
`/var/folders/pk/k63332_j2wl3qszb1g3bf1ph0000gp/T/`, which has an underscore
of its own. Every log had four, none matched. The drive left behind showed
that the installer had done its job: the second run's log says
`Detected package: vcRuntimeMinimum_x64, state: Present, cached: Complete`.
The test now counts underscores in the file name only. A small test pins it
with that macOS path.

## The hang: no script line at all

On both hosts the NotepadNext tests hung the same way. Each test runs three
programs one after another in one test process, each with its own
`Vm::run`: `vc_redist.x64.exe /install /quiet /norestart` with an empty
script, then the NotepadNext installer with a script that clicks through
its wizard, then NotepadNext.

The drive left behind showed vc_redist installed and the NSIS installer
unpacked to its temporary folder, but no `Program Files\Notepad Next`. With
`OTW_TRACE_INPUT` the installer's dialog came up and took the focus, but not
one `[script]` line followed: not even its first `t 6`. Run again on the
same drive, where the test skips vc_redist because it is installed
already, the installer played its whole script. So the earlier program in
the same process was what broke it.

A trace in `feed_script` and in the function that hands a script back
showed it:

```
[process] 0x1020 gives back the input: [] (waits 0)
[process] 0x100c gives back the input: [] (waits 0)
[dbg] take_back into pid 0x1 (had None, lent false, handed true): Script { commands: [], ... }
[dbg] feed: pid 0x1 wait=0 until=None script=Some([])
```

## The root cause

A program the runner starts lends its script to the programs it starts. A
program that ends gives back what is left of its script to its parent, or
to the closest ancestor still running. The runner's first program is
always process 1, and it is never among the processes the kernel objects
list. So the give-back stops at 1 and leaves the script in
`kernel.scripts[1]`, even after process 1 has ended. The kernel objects
are process-wide statics, and they outlive a `Vm::run`.

```mermaid
sequenceDiagram
    participant T as test process
    participant P1a as run 1: vc_redist (pid 1)
    participant C as its copies (0x100c, 0x1020)
    participant K as kernel objects (static)
    participant P1b as run 2: NSIS installer (pid 1)
    T->>P1a: Vm::run, OTW_INPUT=""
    P1a->>C: CreateProcess: lends its script []
    Note over K: HANDED_OVER = true (for good)
    P1a-->>T: exits
    C->>K: ended: give back [] to process 1
    Note over K: scripts[1] = []
    T->>P1b: Vm::run, OTW_INPUT="t 6; m 643 516; d; u; ..."
    P1b->>K: looks for input: HANDED_OVER, so take scripts[1]
    K-->>P1b: []
    Note over P1b: script = Some([]): OTW_INPUT never read
    P1b->>P1b: waits on its first page for a click
```

Two details make it stick. Since commit f7ddf394 (#134, the script follows
the keyboard to the foreground window's process), lending a script to a
child sets a static `HANDED_OVER` flag that never goes back. Once it is
set, a process that has its script also takes whatever waits for it in
the kernel objects. And taking back an empty script did
`script.get_or_insert_with(VecDeque::new)`. For a process that had not read
its script yet (`None`, which means "read `OTW_INPUT` on first use"), that
put an empty script in place of the one in `OTW_INPUT`.

The installer then sat on its welcome page, and `OTW_IDLE_EXIT` did not
end it either. The test's own 25-minute watchdog was longer than the
check's 15-minute limit, so the test binary was killed with no
`test result` line.

The regression was confirmed by bisect endpoints: at f7ddf394~1 the keys
test played the installer's script and passed in 192.6 s; at f7ddf394 it
played no script line in four minutes.

## The fix

- `Vm::run` for process 1 calls `spawn::new_run()`, which drops what an
  earlier run left for process 1.
- Taking back an empty script no longer changes a process's script: one
  that has not read `OTW_INPUT` yet still reads it.

Two unit tests pin it without an installer:
`an_empty_script_given_back_leaves_a_program_that_has_not_read_its_own_to_read_otw_input`
and `a_new_run_drops_what_the_last_runs_programs_gave_back_to_process_1`.

## Behind the hang: a stack cookie

With the script played, `notepadnext_runtime` passed on mini2, but
`notepadnext_keys` failed on both hosts: Ctrl+S saved the file once, and
after Alt+F4 the second save never came. The "Save file?" box that Alt+F4
should bring up never showed. NotepadNext just ended. The script hang had
hidden this since 2026-12-04.

To bisect it without the first bug in the way, the test ran on a drive that
already had vc_redist and NotepadNext installed (the test skips installers
that are there), so each run had one program in its process. Nine steps over
570 commits gave adef52cc, "16- and 32-bit BI_BITFIELDS DIBs are written by
their masks" (#269), with its parent passing 2 of 2 runs and it failing 2
of 2. Then an API trace showed the end:

```
api GDI32.dll!CreateDIBSection args=[00020148, 001faad0, 00000000, 001faac8, 0, 0]
ret GDI32.dll!CreateDIBSection = 0x20154
api GDI32.dll!GetDIBits args=[00020148, 00020154, 0, 0x10, 01223380, 001fa950, 0]
ret GDI32.dll!GetDIBits = 0x10
[eh] unhandled exception 0xc0000409 at 0x10984c8a
api KERNEL32.dll!TerminateProcess args=[ffffffff, c0000409]
```

`0xC0000409` is `STATUS_STACK_BUFFER_OVERRUN`: the /GS cookie check
failing. Qt makes the message box's icon with `SHGetStockIconInfo`, then
reads it into a 32-bit BI_RGB DIB section of its own, and reads that back
with `GetDIBits` into a `BITMAPINFO` on its stack: a 40-byte header and
one colour, 44 bytes. Since #269, OTW's `GetDIBits` wrote the bitmap's
three colour masks at +40..+52 whenever the bitmap was as deep as asked,
for a BI_RGB request too. That is 8 bytes past Qt's buffer, onto the
cookie. A sketch of the stack (the cookie's exact place is the
compiler's choice):

```
 0x1fa950  BITMAPINFOHEADER (40 bytes)   biCompression = BI_RGB
 0x1fa978  bmiColors[0]     (4 bytes)    <- red mask written here
 0x1fa97c  (past the buffer)             <- green mask
 0x1fa980  (past the buffer: /GS cookie) <- blue mask
```

Now the masks go only where the caller has room for them: after a header
that asks for BI_BITFIELDS (that `BITMAPINFO` carries three masks), or into
a V4/V5 header's own mask fields. A unit test fills the 12 bytes after a
BI_RGB header with a pattern and checks that GetDIBits leaves it alone,
for 32 and 16 bits, and that a V5 header gets its masks.

## And on the Mac: Recent Files instead of Exit

`notepadnext_runtime` still hung on the Mac only. It saved the file, and
then the click meant for File > Exit, at (45, 374), opened another window.
Screenshots from the script (`s path`) showed why. On the Mac, the File menu
is in OTW's own fonts, the set bare metal has in `C:\WINDOWS\FONTS`
(Selawik for Segoe UI, Tahoma). The row at y = 374 is "Recent Files", and
Exit is at 402. On mini2 the nix shell sets `OTW_FONT_DIRS` to DejaVu and
Liberation only. The menu came out in another face with shorter rows, and
Exit was at 374. The test had been calibrated there. It now sets
`OTW_FONT_DIRS` to OTW's own fonts, as the GDI+ tests already do, and
clicks where the items are with them.

```mermaid
flowchart LR
    A[test sets OTW_FONT_DIRS?] -->|no, mini2 nix shell| B[DejaVu + Liberation only]
    A -->|no, Mac| C[OTW's fonts/: Selawik, Tahoma, ...]
    A -->|yes, now| C
    B --> D[menu rows shorter: Exit at y=374]
    C --> E[menu rows taller: Exit at y=402]
```

## What it teaches

- A test that skips when its input is missing should not look like a pass.
  These tests skipped for days, and hid what broke meanwhile.
- State that is "per process" in the emulated OS but a static in the host
  process is shared by every run in that host process. Tests that run
  several programs in a row do exercise that. The kernel objects were
  already known to leak between unit tests (#272). Here they leaked between
  the steps of one test.
- A failure that kills the program "cleanly" can be a memory error. A
  silent exit at Alt+F4 was a /GS cookie broken by a Win32 call writing 8
  bytes more than the caller's structure holds. Before writing anything a
  structure may not have, check what the caller asked for.
- A click script tuned on one host is tuned to that host's fonts.
- A test helper that parses paths should look only at the part it means.
  `/var/folders/.../T/` is the default on every Mac.
