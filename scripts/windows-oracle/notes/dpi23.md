---
program: dpi23.c
issues: [23]
prints: "(#23) a program's DPI awareness from its manifest and the awareness calls, the DPI and metrics it is told, and GetSystemMetricsForDpi, SystemParametersInfoForDpi and AdjustWindowRectExForDpi at 96 to 240 DPI"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/dpi23-windows.txt
---

# dpi23: `dpi23.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `dpi23.c` (the workflow `dpi23.yml` builds it for x64, and again with each of `dpi23-sys.manifest`, `-pm`, `-pmv2`, `-both` and `-false` embedded; it runs it plain, with lists of awareness calls, and each manifest build) | The process's state (GetDpiForSystem, LOGPIXELSX/Y, IsProcessDPIAware, GetProcessDpiAwareness, the thread's and a new window's context, GetDpiForWindow, the dialog base units, the stock fonts, a few metrics) at the start and after each call of its arguments (`aware`, `ctxN`, `shN`, `threadN`); plain, also GetSystemMetricsForDpi 0..99, NONCLIENTMETRICS, ICONMETRICS and the icon title font by SystemParametersInfoForDpi and AdjustWindowRectExForDpi of four styles at 96, 120, 144, 168, 192 and 240 DPI, and each context's awareness and GetDpiFromDpiAwarenessContext | `crates/otw-win32-core/src/win32/testdata/dpi23-windows.txt` (Server 2025: the plain run whole, the state lines of the others). Replayed by `dpi_tests.rs` |

The runner's own scale is 100 % (96 DPI) and a new one would take a new
sign-in, so what a program is told at another system DPI is not measured:
the ...ForDpi functions give Windows' metrics at each DPI instead.

## Runs

- 51410963156 (2026-12-23, branch `ci-23`, Server 2025 and 2022): kept. The two agree but for the work area (Server 2022's taskbar is 8 pixels lower: SM_CYFULLSCREEN, SM_CYMAXIMIZED) and index 93, which has no SM_ name.

## What Windows does

- A program without a manifest is DPI unaware (-1): GetDpiForSystem, LOGPIXELS and GetDpiForWindow 96, IsProcessDPIAware 0.
- The manifest: `dpiAware` true is system aware (-2), true/pm per monitor (-3); `dpiAwareness` "PerMonitorV2, PerMonitor" -4; `dpiAwareness` wins over `dpiAware` (both: "unaware"); `dpiAware` false is unaware, and fixed: SetProcessDPIAware afterwards answers TRUE and changes nothing.
- The first SetProcessDPIAware, SetProcessDpiAwareness (0, 1, 2: -1, -2, -3) or SetProcessDpiAwarenessContext (also -1 and -5) fixes it; later SetProcessDpiAwarenessContext is FALSE with error 5, SetProcessDpiAwareness E_ACCESSDENIED, SetProcessDPIAware TRUE without effect.
- IsProcessDPIAware, GetProcessDpiAwareness(NULL) and a new window's context follow the calling thread's context (SetThreadDpiAwarenessContext).
- GetDpiFromDpiAwarenessContext: 96 for -1 and -5, the system DPI for -2, 0 for -3 and -4.
- At each DPI: the scroll bars, caption, menu, borders, padded border, icons (SM_CXICON 32 to 80), icon spacing and the five fonts (-12 to -30) are MulDiv'ed, a half away from 0; the caption's buttons 1.65 times as wide as high; cursors 32, 48 or 64; SM_CXMIN and SM_CXMENUCHECK follow no rule (kept as measured); the screen, work area, minimized and maximized sizes do not change with the DPI asked.
