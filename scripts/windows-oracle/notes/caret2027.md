---
program: caret2027.c
issues: [2027]
prints: "What SystemParametersInfo answers for SPI_GETCARETTIMEOUT (with and without uiParam and pvParam, W and A) and SPI_SETCARETTIMEOUT (uiParam or pvParam as the value), GetCaretBlinkTime and the registry's CaretTimeout (#2027)"
kept_as: []
---

# caret2027: `caret2027.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `caret2027.c` (`cl /nologo /W3 caret2027.c user32.lib advapi32.lib`, x86 and x64; workflow `caret2027.yml` on branch `ci-2027`, Server 2025 and Server 2022 in a matrix) | One line per call: the call, its uiParam, whether pvParam pointed at a DWORD (filled with 0xA5A5A5A5 first), the return value, GetLastError (0xDEAD set first) and the DWORD after. | Not kept as a file: the values are pinned in `user::sysparams::caret_timeout_tests` |

Run 51714148003 (2026-12-25). What it showed (the four builds alike):

- GetCaretBlinkTime: 530. `HKCU\Control Panel\Desktop\CaretTimeout`: a
  REG_DWORD, 5000.
- SPI_GETCARETTIMEOUT (0x2022), uiParam 0, pvParam a DWORD: TRUE, 5000
  written, W and A alike. With uiParam 4: FALSE, ERROR_INVALID_PARAMETER,
  nothing written. Without pvParam: FALSE, ERROR_NOACCESS.
- SPI_SETCARETTIMEOUT (0x2023) takes the timeout in pvParam itself, not in
  uiParam: uiParam 7000 is FALSE with ERROR_INVALID_PARAMETER and keeps
  nothing; uiParam 0 with pvParam 0 is TRUE and the GET then says 0.
- (The first W call set the last error to 0; the later successful calls
  left it as it was. Not followed up.)

Why it was asked: Firefox computes how many times its caret blinks from
this timeout (the timeout over two blink times, five for 5000 ms; a
timeout of 0 or less blinks without end). OTW answered TRUE without
writing anything, and an idle Firefox's caret timer fired every 530 ms for
good (`ff2027` has the rest).
