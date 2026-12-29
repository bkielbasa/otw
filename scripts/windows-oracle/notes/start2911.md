---
program: start2911.c
issues: [2911]
prints: "What USER32's SetWindowCompositionAttribute answers by attribute, size, value and window, and DWMWA_USE_IMMERSIVE_DARK_MODE after it; StrFormatByteSizeEx's text and HRESULT by number, flags and room"
kept_as:
  - crates/otw-win32-core/src/win32/user/testdata/start2911-wca-windows.txt
  - crates/otw-win32-core/src/win32/smallapi/testdata/start2911-size-windows.txt
---

# start2911: `start2911.c`

`cl /nologo /W3 /MT start2911.c user32.lib shlwapi.lib dwmapi.lib`, x64 and
x86, as `start2911.yml` says, on the throwaway branch `ci-2911` (deleted),
Windows Server 2025 and 2022. `p.exe w` is the windows' part, `p.exe s` the
sizes'. x64 and x86 print the same.

## Runs

- 52637200330.

## What Windows does

- Attribute 26 of SetWindowCompositionAttribute, the dark mode colours, is
  DWMWA_USE_IMMERSIVE_DARK_MODE under another name: DwmGetWindowAttribute
  gives what it set. Four bytes and more, a top-level window only.
- The two servers differ in attribute 8 with 16 bytes (87 on 2025, 5 on
  2022) and above 26: 2025 takes 27 to 30, 2022 has none of them (87).
- StrFormatByteSizeEx rounds first and picks the unit after: 1023488 is
  "0.98 MB" with flag 1 and "999 KB" with flag 2. Any flags but 1 and 2 are
  E_INVALIDARG. It never writes a part of the text.

## Kept

A part of the lines of both.
