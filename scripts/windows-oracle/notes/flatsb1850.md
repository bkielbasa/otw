---
program: flatsb1850.c
issues: [1850]
prints: "COMCTL32's flat scroll bars as the Delphi VCL imports them: each FlatSB_* function on a window before InitializeFlatSB, after it, after a second one and after UninitializeFlatSB, with the window's standard vertical scroll bar after each call; InitializeFlatSB, FlatSB_SetScrollProp and UninitializeFlatSB of a destroyed window; common controls 5 and 6"
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/flatsb1850-windows.txt
---

# flatsb1850: `flatsb1850.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `flatsb1850.c` (`cl /nologo /W3 flatsb1850.c comctl32.lib user32.lib`, and with `/DV6` for a common controls 6 manifest; x86 both ways, x64 with `/DV6`; a trimmed workflow on branch `ci-1850`, `windows-2025`) | One line per call: what, the return value, the last error, then the window's standard vertical scroll bar (range, page, position) and its WS_VSCROLL/WS_HSCROLL; `prop=` the value a FlatSB_GetScrollProp left (`21845`: untouched) | `crates/otw-win32-comctl/src/win32/testdata/flatsb1850-windows.txt` (the version 6 x86 run; x64 printed the same), replayed by `flatsb_tests.rs` |

Run 51513989998 (2026-12-24, Windows Server 2025 10.0.26100). What it showed:

- Common controls 6: InitializeFlatSB is TRUE for any window, a destroyed
  one too; UninitializeFlatSB is S_OK; FlatSB_GetScrollProp and
  FlatSB_SetScrollProp are FALSE and leave the value alone, before and
  after InitializeFlatSB. FlatSB_SetScrollInfo, GetScrollInfo,
  SetScrollPos, GetScrollPos, SetScrollRange, GetScrollRange,
  EnableScrollBar and ShowScrollBar answer as USER32's and change the
  window's standard scroll bar. No call sets the last error.
- Common controls 5 (no manifest) differs: before InitializeFlatSB the
  properties read 0 (FALSE); after it they are kept (WSB_PROP_VSTYLE 2,
  WSB_PROP_CYVSCROLL 17) and TRUE; InitializeFlatSB of a destroyed window
  fails with ERROR_INVALID_WINDOW_HANDLE and UninitializeFlatSB then
  answers 1. OTW serves version 6's behaviour.
