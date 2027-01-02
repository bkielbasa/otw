---
program: enummon2815.c enummon2815.yml
issues: [2815]
prints: "what EnumDisplayMonitors returns, leaves in GetLastError and passes to its callback across screen, monitor, window, memory, printer, metafile, information and invalid DCs"
kept_as: []
---

`cl /nologo /W3 enummon2815.c user32.lib gdi32.lib winspool.lib`, run with no
arguments (enummon2815.yml, branch `ci-2815`).

Run 53295935706 (2027-01-02), Windows Server 2025 and 2022, x86 and x64: all
four give the same answers.

EnumDisplayMonitors:

- Returns 0 (FALSE), calls no callback (even when the callback pointer is
  NULL) and leaves GetLastError alone for:
  - any `CreateDC` DC made with a monitor's device name (`\\.\DISPLAY1`, any
    case) as the driver, as the device, or as both (including
    `CreateDC("DISPLAY", "\\\\.\\DISPLAY1", ...)` and
    `CreateDC("\\\\.\\DISPLAY1", "DISPLAY", ...)`),
  - any `CreateIC` DC (`"DISPLAY"`, `"\\\\.\\DISPLAY1"`, or a printer),
  - memory DCs (`CreateCompatibleDC`), printer `CreateDC` DCs, enhanced and
    Windows metafile DCs (`CreateEnhMetaFileA`, `CreateMetaFileA`),
  - invalid handles, deleted DCs (`DeleteDC`), released DCs (`ReleaseDC`) and
    window DCs after `DestroyWindow`.
- Returns 1 (TRUE), or the callback's return value when the callback stops
  enumeration with 0, and leaves GetLastError alone for `NULL`, `GetDC(NULL)`,
  `GetWindowDC(NULL)`, `CreateDC` of `"DISPLAY"` without a monitor device
  name, and live window DCs (`GetDC`, `GetWindowDC`, `BeginPaint`).

Pinned by `gdi::dc_tests`.
