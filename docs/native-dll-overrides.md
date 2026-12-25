# Native DLL overrides (diagnosis only)

When a program misbehaves under OTW, the bug can be in OTW's version of an
upper-level DLL (comctl32, riched20, gdiplus, ...) or in the layers under it
(kernel32, user32, gdi32). The headless runner (`otw-vm --run`) can load
named upper-level DLLs from a folder **you** fill from your own licensed
Windows, in place of OTW's own versions, on top of OTW's own lower layers,
much like Wine's native DLL overrides (#2124):

- the program works with the real DLL: the bug is in OTW's version of it;
- it fails the same way: the bug is lower down, and the mode's list of what
  the real DLL imports that OTW lacks shows where to look.

Results are for diagnosis only. They say nothing about what OTW supports.

## Rules

- Off unless both variables below are set; only in the headless runner
  (never on the bare-metal kernel, in the OS image, in CI or in a test).
- OTW and its scripts never fetch such files (not from the web, not from a
  CI runner), never commit them and never ship them. The folder is yours,
  outside the repository; copy files only from a Windows you have a licence
  for.
- kernel32, kernelbase, ntdll, user32, gdi32, win32u, advapi32, the C
  runtime (msvcrt, ucrtbase, msvcp_win) and API set names (`api-ms-*`,
  `ext-ms-*`) always stay OTW's own. If you name one, the runner says it is
  not overridden and goes on without it.
- An API set that Windows hosts in a DLL you name (for example
  `ext-ms-win-uxtheme-themes-l1-1-0` in uxtheme, which a Windows 11
  comctl32 imports) goes to that native DLL, for imports, `LoadLibrary`
  and delay loads alike (#2129); the table of which DLL hosts which set
  was measured on Windows Server 2025
  (`crates/otw-win32-core/src/win32/native_api_sets.txt`). Sets of the
  DLLs above, and every set whose DLL is not named, stay OTW's.

## Filling the folder

```
natives/
  x64/            64-bit DLLs, from C:\Windows\System32
    riched20.dll
    msftedit.dll
    gdiplus.dll   (System32 or WinSxS amd64_microsoft.windows.gdiplus_*)
    uxtheme.dll
    comctl32.dll  version 5.82, from System32: for programs without a manifest
    sxs/
      comctl32.dll  version 6, from C:\Windows\WinSxS\amd64_microsoft.windows.common-controls_6595b64144ccf1df_6.0.*\
  x86/            32-bit DLLs, from C:\Windows\SysWOW64 (and the WinSxS x86_ folders)
    ...           the same layout
```

- comctl32: Windows has two. Version 6 (with the visual styles, the task
  dialog) lives only in WinSxS; a program whose manifest asks for Common
  Controls 6 gets `sxs/comctl32.dll` when it is there, else the width's
  `comctl32.dll`. Any other program gets the width's `comctl32.dll`.
- `comctl32v5` instead of `comctl32` in `OTW_NATIVE` takes the width's
  `comctl32.dll` (version 5) for every program, a Common Controls 6 one's
  too: version 6 of Windows 11 calls USER32 functions OTW has not got
  (ordinal-only ones among them) and stops in its first window (#2198).
- When a program makes a window of a class nobody registered and a native
  comctl32 is loaded, the native's `InitCommonControlsEx` is called once
  for every `ICC_*` class (version 5, which refuses version 6's flags,
  again without them), and the class looked for again. Windows
  registers a version 6 comctl32's classes as their windows are first
  made; a program that called only `InitCommonControls` (7-Zip's File
  Manager) found none of them otherwise (#2198).
- A DLL is taken only for the width of the process: a 32-bit program needs
  the `x86` files.
- `.manifest` files and other files in the folder are ignored.

## Running

```
OTW_NATIVE_DLLS=$HOME/natives OTW_NATIVE=comctl32,uxtheme \
  cargo run --release -- path/to/App.exe --run
```

Names are DLL names with or without `.dll`, separated by commas. A named DLL
whose file is not in the folder is OTW's own as usual. The override applies
to imports of the program and of its DLLs, to `LoadLibrary` (and so to
delay loads, which a program's delay-load helper makes through
`LoadLibrary` and `GetProcAddress`, and the delay loads of Windows 8 and
later DLLs, which go through `ResolveDelayLoadedAPI`, #2128), and to the
other named natives' imports of each other. `GetModuleHandle`, `GetProcAddress` and resources
(`FindResource`, `LoadString`, dialog templates) answer from the real file.
`GetModuleFileName` says the DLL is in `C:\WINDOWS\SYSTEM32` (x64) or
`C:\WINDOWS\SysWOW64` (x86), but the file there on drive C: is not the one
loaded.

## Reading the output

On standard error:

```
[native] diagnostic mode: comctl32, uxtheme from /home/me/natives (results are for diagnosis only)
[native] comctl32.dll x64 6.10.22621.2506 from /home/me/natives/x64/sxs/comctl32.dll: 3 of its imports OTW lacks
[native]   comctl32.dll needs KERNEL32.dll!SomeFunction (through api-ms-win-core-foo-l1-1-0.dll)
...
[native] comctl32.dll called KERNEL32.dll!SomeFunction, which OTW lacks
[native] summary: loaded comctl32.dll (x64); 3 of their imports OTW lacks; 1 of those called
```

- One line per native DLL loaded: name, width, file version (from its
  version resource), the file, and how many of its imports OTW cannot give.
- Then each such import, sorted: `DLL!name` (`#n` for an ordinal), with the
  API set it came through.
- The run goes on. Calling a missing function does what it always does (the
  run stops, or with `OTW_STUB_MISSING=1` a 64-bit program gets a stub);
  when the caller is a native DLL, the line above names it.
- At the end, the summary: which natives were loaded, how many of their
  imports OTW lacks, how many of those were called.

The list of missing imports is a to-do list for OTW's lower layers. It does
not mean the program will fail: most DLLs import much more than any one
program uses.

`OTW_TRACE_CLASSES=1` prints each window class registered (`[class]`
lines: its name, instance and style), to see which DLL's classes a
program's windows were made of.
