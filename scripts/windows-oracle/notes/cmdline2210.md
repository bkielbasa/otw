---
program: cmdline2210.c
issues: [2210]
prints: "(#2210) the command line, argc and argv a child reads when CreateProcessW/A named it by the command line alone: unquoted in a folder with spaces, with and without .exe, arguments, a tab, a program name with a space, quoted, with an application name, no space, missing, in the current folder"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/cmdline2210-windows.txt
---

# cmdline2210: `cmdline2210.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `cmdline2210.c` (MSVC `/MT`, x64 and x86; workflow `cmdline2210.yml`) | What a child reads as its command line; the MSYS2 runtime starts its console helper unquoted in `C:\Program Files`. | `crates/otw-win32-core/src/win32/testdata/cmdline2210-windows.txt` (Server 2025 x64) |

## Runs

- Run 51838228154 (2026-12-25, branch `ci-2210`): Windows Server 2025
  and 2022, x64 and x86. The four outputs are the same.

## What it showed

- A program found past a space (or in a name with one) is put in quotes
  in the child's command line, as it was given: no `.exe` is added, the
  rest is kept to the blank. CreateProcessA does the same.
- A tab ends the program's name too.
- With an application name, a quoted program or a program found before
  the first space the line stays as given; so argv[0] is `C:\otw` when
  the application name came with an unquoted line.
- The caller's buffer is as it was after the call.
