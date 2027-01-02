---
program: conpty2914.c
issues: [2914, 2978]
prints: "a pseudoconsole whose maker ends (ExitProcess, TerminateProcess) or closes its pipe ends without ClosePseudoConsole: how the program in it (no ctrl handler, one answering TRUE, one FALSE, cmd.exe) ends, its exit code, and whether the handler ran"
kept_as:
  - crates/otw-win32-console/src/win32/testdata/conpty2914-windows.txt
---

# conpty2914: `conpty2914.c`

`cl /nologo /W3 /MT conpty2914.c`, x64, workflow `conpty2914.yml` on
branch `ci-2914`, Server 2025 and Server 2022.

## Runs

- 52665074076. Kept: cases both servers printed alike.

## What Windows does

- The maker ends, either way: every program in the pseudoconsole ends at
  once with 0xC000013A, its handler told CTRL_CLOSE_EVENT first, as by
  ClosePseudoConsole (ctrl2404).
- The maker lives and closes its pipe ends: Server 2025 ends the programs
  the same way; Server 2022 lets them run. OTW lets them run.
