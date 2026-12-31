---
program: dpi23.c
issues: [23, 1773, 1771]
prints: "(#23) a program's DPI awareness from its manifest and the awareness calls, the DPI and metrics it is told, and GetSystemMetricsForDpi, SystemParametersInfoForDpi and AdjustWindowRectExForDpi at 96 to 240 DPI; (#1771, `virt`) an unaware window's rectangles, the pointer and the screen as unaware and per-monitor threads see them, at each monitor scale the runner takes"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/dpi23-windows.txt
  - crates/otw-win32-controls/src/win32/testdata/dpi1773-windows.txt
---

# dpi23: `dpi23.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `dpi23.c` (the workflow `dpi23.yml` builds it for x64, and again with each of `dpi23-sys.manifest`, `-pm`, `-pmv2`, `-both` and `-false` embedded; it runs it plain, with lists of awareness calls, and each manifest build) | The process's state (GetDpiForSystem, LOGPIXELSX/Y, IsProcessDPIAware, GetProcessDpiAwareness, the thread's and a new window's context, GetDpiForWindow, the dialog base units, the stock fonts, a few metrics) at the start and after each call of its arguments (`aware`, `ctxN`, `shN`, `threadN`); plain, also GetSystemMetricsForDpi 0..99, NONCLIENTMETRICS, ICONMETRICS and the icon title font by SystemParametersInfoForDpi and AdjustWindowRectExForDpi of four styles at 96, 120, 144, 168, 192 and 240 DPI, and each context's awareness and GetDpiFromDpiAwarenessContext | `crates/otw-win32-core/src/win32/testdata/dpi23-windows.txt` (Server 2025: the plain run whole, the state lines of the others). Replayed by `dpi_tests.rs` |
| `dpi23.exe fonts1773 aware fonts1773` (#1773; and `dpi23-sys.exe fonts1773`) | Each stock font's GetObject LOGFONT and TEXTMETRIC, GetDialogBaseUnits, MapDialogRect of a dialog without DS_SETFONT, with "MS Shell Dlg" 8 and with DS_SHELLFONT, GRE_Initialize's values, and the FNT headers (cell, average and widest width, the letters' summed widths) of the System, fixed and OEM fonts of Windows' small (vga*.fon) and large (8514*.fon) sets | `crates/otw-win32-core/src/win32/testdata/dpi1773-windows.txt` (the first `[fonts1773]` block, numbers only). Replayed by `dpi_tests.rs` (`an_aware_program_is_told_the_stock_fonts_at_the_scale`) |

The runner's own scale is 100 % (96 DPI) and a new one would take a new
sign-in, so what a program is told at another system DPI is not measured:
the ...ForDpi functions give Windows' metrics at each DPI instead. The
`virt` round (#1771) tries the monitor's scale, which follows Settings'
slider without a new sign-in; on the runners it does not change (below).

## Runs

- 51410963156 (2026-12-23, branch `ci-23`, Server 2025 and 2022): kept. The two agree but for the work area (Server 2022's taskbar is 8 pixels lower: SM_CYFULLSCREEN, SM_CYMAXIMIZED) and index 93, which has no SM_ name.
- 51446078836 (2026-12-23, branch `ci-1771`, Server 2025 and 2022, `dpi23.exe virt` only, built by a trimmed workflow): not kept. ChangeDisplaySettings to 1920 x 1080 worked, but SystemParametersInfo 0x9F (Settings' scale slider) answered TRUE at every step and changed nothing: SPI 0x9E read 0 back and GetDpiForMonitor stayed 96. So DPI virtualization itself was not measured; at 100 % an unaware and a per-monitor-v2 thread see the same screen, work area, window rectangles and pointer, and every mapping is the identity. OTW's virtualization (`win32/virtualized.rs`, #1771) follows Microsoft's documentation instead.

## What Windows does

- A program without a manifest is DPI unaware (-1): GetDpiForSystem, LOGPIXELS and GetDpiForWindow 96, IsProcessDPIAware 0.
- The manifest: `dpiAware` true is system aware (-2), true/pm per monitor (-3); `dpiAwareness` "PerMonitorV2, PerMonitor" -4; `dpiAwareness` wins over `dpiAware` (both: "unaware"); `dpiAware` false is unaware, and fixed: SetProcessDPIAware afterwards answers TRUE and changes nothing.
- The first SetProcessDPIAware, SetProcessDpiAwareness (0, 1, 2: -1, -2, -3) or SetProcessDpiAwarenessContext (also -1 and -5) fixes it; later SetProcessDpiAwarenessContext is FALSE with error 5, SetProcessDpiAwareness E_ACCESSDENIED, SetProcessDPIAware TRUE without effect.
- IsProcessDPIAware, GetProcessDpiAwareness(NULL) and a new window's context follow the calling thread's context (SetThreadDpiAwarenessContext).
- GetDpiFromDpiAwarenessContext: 96 for -1 and -5, the system DPI for -2, 0 for -3 and -4.
- At each DPI: the scroll bars, caption, menu, borders, padded border, icons (SM_CXICON 32 to 80), icon spacing and the five fonts (-12 to -30) are MulDiv'ed, a half away from 0; the caption's buttons 1.65 times as wide as high; cursors 32, 48 or 64; SM_CXMIN and SM_CXMENUCHECK follow no rule (kept as measured); the screen, work area, minimized and maximized sizes do not change with the DPI asked.
- 51446012072 (2026-12-23, branch `ci-1775`, deleted; Server 2025 and 2022 the same): round fonts1773 (#1773), kept as `dpi1773-windows.txt`. At 96 DPI unaware, after SetProcessDPIAware and with the system-aware manifest alike: the stock fonts' LOGFONTs as OTW had them (System 16 by 7, Terminal 12 by 8, Fixedsys 15 by 8, DEFAULT_GUI_FONT -11 "MS Shell Dlg"), GetDialogBaseUnits 0x00100008, a dialog without a font 8 x 16 base units and with "MS Shell Dlg" 8 (DS_SHELLFONT too) 6 x 13. The large set's files: 8514sys.fon System 20 high, average 9, its letters 525 (base unit 10), made for 120 DPI; 8514fix.fon and 8514oem.fon 20 by 10. The scaled stock fonts are not measured (the runner stays at 96): OTW follows Microsoft's documentation (DEFAULT_GUI_FONT "gets bigger as the DPI grows", the large set for large fonts) with those headers.
