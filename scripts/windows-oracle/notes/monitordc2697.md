---
program: monitordc2697.c
issues: [2697, 2647]
prints: "CreateDC/IC of monitor device names and what the DC says; ImmGetDefaultIMEWnd and its window"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/monitordc2697-windows.txt
---

`cl /nologo /W3 monitordc2697.c gdi32.lib user32.lib imm32.lib`, run with no
arguments (monitordc2697.yml, branch `ci-2697`).

Run 52501370929 (2026-12-29), Windows Server 2025 and 2022, x86 and x64: all
four give the same answers (but the primary monitor's work area).

CreateDC and CreateIC, A and W:

- A monitor's device name (`\\.\DISPLAY1`, any case) gives a DC as the
  driver, as the device, or as both. A device that is one counts whatever the
  driver is.
- A device that starts `\\.\` and is no monitor gives none, whatever the
  driver is: `\Monitor0` or a backslash after the name, `DISPLAY0`, `DISPLAY9`.
- The driver `DISPLAY` gives the whole screen with any other device name, or
  none. With no name at all, `DISPLAY1` or an unknown name there is no DC.
- Failing with a device name, neither name starting `\\.\`, leaves
  ERROR_INVALID_PRINTER_NAME (1801); every other case leaves the last error.
- Every DC given has the screen DC's GetDeviceCaps, clip box and origin.
  EnumDisplayMonitors on a monitor's DC, and on any IC, lists none, where the
  screen's DC lists one (OTW lists one for each).

ImmGetDefaultIMEWnd:

- One hidden, disabled window of class `IME` (style 8C000000) for each thread
  with a window, listed by EnumThreadWindows from the first window on, owned
  by it and gone with the last one. NULL asks for the calling thread's (none
  before it has a window); the desktop has none; a handle that is no window
  leaves ERROR_INVALID_WINDOW_HANDLE.
- Another process's window gives that process's (OTW gives none).
- WM_IME_CONTROL: IMC_GETOPENSTATUS 0, IMC_GETCONVERSIONMODE 1 (OTW's window
  answers 0 to both).

Replayed by `gdi/dc_tests.rs` and `user/ime_tests.rs`.
