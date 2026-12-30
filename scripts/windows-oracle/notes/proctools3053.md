---
program: proctools3053.c
issues: [3053]
prints: "tasklist.exe and taskkill.exe on processes the probe starts itself: the table, list and CSV layouts and their widths, the /v, /svc and /m columns, the filters (IMAGENAME, PID, STATUS, WINDOWTITLE, MEMUSAGE, SESSION, wildcards and syntax errors), the taskkill outcomes (WM_CLOSE without /f, /f, /t, /im, /pid, /fi, refusals for the system and for an elevated or another user's process) and every exit code"
kept_as:
  - crates/otw-win32-core/src/win32/proctools/testdata/proctools3053-windows.txt
---

# proctools3053: `proctools3053.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `proctools3053.c` (`cl proctools3053.c user32.lib advapi32.lib`), 64-bit, run by `proctools3053.yml` on a branch of its own | Its own copies of itself, named tkchild.exe: a window, a window that ignores WM_CLOSE, a window that never answers, console ones, a tree with a child, a console process under a restricted token; then the outputs of tasklist and taskkill with their exit codes. Runs 52738721794 (layouts, filters, taskkill), 52739563366 (the STATUS and WINDOWTITLE filters against Notepad, a control), 52740059088 (taskkill /fi, mixed outcomes, SESSION), 2026-12-30, Windows Server 2025 and 2022: the same on both, except the machine name and the module lists | `proctools/testdata/proctools3053-windows.txt`; replayed by `proctools/tests.rs` and `proctools/taskkill_tests.rs` |

What it settled:

- tasklist's table: columns 25, 8, 16, 11, 12 (with the verbose ones 15, 50,
  12, 72 and the services and modules columns 44), a blank line first,
  every cell padded, numbers right aligned; the list's labels end at column
  14 with a blank line between records; CSV has no blank line.
- The filters match without case (IMAGENAME, WINDOWTITLE); a `*` only at the
  end of a value after some text (`tkc*`); `IMAGENAME eq tkchild` (no
  extension) does not match; STATUS running, not responding and unknown;
  a value that is not what the name takes is a syntax error (exit 1).
- A process with a window and a title shows in WINDOWTITLE; a hung window's
  row shows "Not Responding" and a second row for dwm.exe (the window's
  ghost, which Windows draws; OTW draws none).
- taskkill without /f asks a window to close (WM_CLOSE): a window that
  ignores it stays, a hung one is still asked; a process with no window
  cannot be asked and needs /f. With /f it ends. /t takes the children
  (their console hosts too). PID 4 is refused (measured
  without /f only; the probe never ends it).
- Exit codes: 128 when a PID or image asked for is not there, whatever else
  happened; 0 when one process was ended or asked to close, even with others
  refused; 1 when only refusals or windowless processes; a no-match filter
  prints INFO and exits 0; a wildcard in /im is a plain letter without /fi.
- Rights: an unelevated program (a medium-integrity token of the same user)
  is refused an elevated window of its user, and ends its own process.

Not measured: taskkill against another user's process (the runners have one
user), a service's name in /svc (no service runs in the probe), /m with CSV
or list, `/v` with `/svc`, a remote system (/s), which lines go to the
standard error (the probe ran everything with `2>&1`), an option with a `-`,
`/pid` or `/im` with a filter that does not hold, and a process running as
SYSTEM other than PID 4.
