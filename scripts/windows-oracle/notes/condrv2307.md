---
program: condrv2307.c
issues: [2307]
prints: "the console driver's device as a console's host sees it: what opening \\Device\\ConDrv\\Server and \\Reference (and other names) under it gives, their file type and device, the status of each host request made wrongly (short packets, unknown identifiers and codes, pieces past a request's input or output, the reference's handle), the connect request of a program started with PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE naming a record of three handles (descriptor, CONSOLE_SERVER_MSG), the descriptor and message of every request Windows' own client makes for the console calls of that program (modes, WriteConsole, WriteFile, the buffer's information, input records, the title, ReadFile), the disconnect, and what the server's read gives once the program is gone, with and without a reference left; then the program's own words (its handles, modes, code pages, what it read and the window it was told)"
kept_as:
  - crates/otw-win32-core/src/win32/console/testdata/condrv2307-windows.txt
---

# condrv2307: `condrv2307.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `condrv2307.c` (`cl /nologo /W3 condrv2307.c ntdll.lib advapi32.lib`, x64; workflow `condrv2307.yml`, branch `ci-2307`, `windows-2025` and `windows-2022`) | the host's side line by line (`request N:` for each request it read, indented what it did with it), then `== the program's own words` | `crates/otw-win32-core/src/win32/console/testdata/condrv2307-windows.txt` (Server 2025), replayed by `console/condrv/tests.rs` |

Run 51915971390 (2026-12-26); runs 51868720255, 51869688531 and
51915474618 were earlier rounds of the same program. The request layouts
are the published ones (Windows Terminal's `dep/Console/condrv.h` and
`conmsgl1.h`, `conmsgl2.h`); what the run adds is in the doc comments of
`console/condrv/mod.rs` and `client.rs`. The two servers print the same
but for:

- bytes the client leaves as they were (the upper halves and paddings of
  the message bodies of requests 1 to 7), which Server 2022 shows as
  whatever was in them and Server 2025 as zeros;
- the group of the connect message, an identifier that is neither the
  program's nor the host's.

Not asked here: a second program in the same console, `\Input`, `\Output`
and `\Connect` under a reference (what a program itself opens), and the
client requests a host makes of its own console (`\Device\ConDrv\Console`).
