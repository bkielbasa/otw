---
program: msys1894b.c
issues: [1894]
prints: "(#1894) What a window program started by a window program or a console one gets as its console and standard handles with no flags, CREATE_NEW_CONSOLE (with and without inheritance, with STARTF_USESTDHANDLES NULL), CREATE_NO_WINDOW and DETACHED_PROCESS: GetConsoleWindow, each GetStdHandle and its file type, stdout against stderr"
kept_as:
  - crates/otw-win32-core/src/win32/console/testdata/msys1894b-windows.txt
---

# msys1894b: `msys1894b.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `msys1894b.c` (x64, MSVC `/MT`, built once as a window program and once as a console one; workflow `msys1894b.yml`) | (#1894) git-bash.exe, a window program, starts mintty.exe, a window program, with CREATE_NEW_CONSOLE. Whether that child gets a console (a console window) and which standard handles it has. The parent runs shown, from a console program (`cmd /c`) and hidden. | `crates/otw-win32-core/src/win32/console/testdata/msys1894b-windows.txt` (Server 2025 x64) |

## Runs

- Run 51815029195 (2026-12-25, branch `ci-1894`): Windows Server 2025
  and Server 2022, x64. The two outputs are the same. Each case gives
  "console window no", all three standard handles NULL, stdout and
  stderr the same (NULL): CREATE_NEW_CONSOLE gives a window program no
  console.
