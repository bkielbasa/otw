---
program: launch2546.c
issues: [2546]
prints: "where CreateProcess finds a program, in order (the copy that ran is deleted and the call made again): bare names, names with a dot or a folder, lpApplicationName, unquoted lines with blanks, empty, quoted and relative parts of PATH, NoDefaultCurrentDirectoryInExePath (#2546)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/launch2546-windows.txt
---

# launch2546: `launch2546.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `launch2546.c` (x86 and x64) | 71 cases: the files, current folder, `PATH` and names each was set up with, each child's module path and command line in turn, the last error | `crates/otw-win32-core/src/win32/testdata/launch2546-windows.txt` (one line a case; its header says how it is written) |

Run: 52386080478 (2026-12-28), Windows Server 2025 and 2022, x64 and x86:
the two versions print the same, and x86 differs from x64 only in SysWOW64
standing for System32. Branch `ci-2546` (deleted).

What it showed, for a name in the command line:

- The order is the caller's program's folder, the current folder, the
  system folder, `C:\Windows\System`, `C:\Windows`, the folders of `PATH`.
  SetSearchPathMode, SetDllDirectory and lpCurrentDirectory change nothing.
- `PATH` is the caller's own, not that of the environment it gives.
- `NoDefaultCurrentDirectoryInExePath` leaves the current folder out, but
  not for a name with a folder in it.
- An empty part of `PATH` with a `;` after it is the current folder, in its
  place among the others and also with `NoDefaultCurrentDirectoryInExePath`;
  a `;` at the end adds nothing, nor does an empty `PATH`. Quotes and blanks around a part belong to it, so it names nothing; a relative
  part is taken against the current folder; `%NAME%` is not expanded.
- `.exe` is added when the file has no dot (a dot in its folder does not
  count), and then the name without it is not tried. `x.` is the file `x`.
- `sub\x.exe` is looked for in all of these folders; `.\x.exe`, `..\x.exe`,
  `C:x.exe` and `\x.exe` name one file.
- A full path is tried as it is, then with `.exe`, even when it has a dot.
- Unquoted with blanks: the shortest name is looked for everywhere before
  the next. One found past a blank is quoted in the child's command line.
- The search ends at a folder of the name (error 5) and at a file that is
  no program (216).
- A line that starts with a blank fails with 87.

For lpApplicationName: the current folder only (also with
`NoDefaultCurrentDirectoryInExePath`), no `.exe` added, no quotes taken
(123); an empty string fails with 3.

Replayed by `sync/launch_search_tests.rs`, which lists where OTW differs.
