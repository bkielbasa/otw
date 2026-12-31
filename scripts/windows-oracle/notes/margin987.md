---
program: margin987.c crtlocale.c
issues: [986, 1000]
prints: "when a narrow single-line edit keeps its TrueType font's margins (#986): edits 2 to 90 wide with no border ..."
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/margin987-windows.txt
---

# margin987: `margin987.c`, `crtlocale.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `margin987.c` | when a narrow single-line edit keeps its TrueType font's margins (#986): edits 2 to 90 wide with no border, WS_BORDER and WS_EX_CLIENTEDGE, in DejaVu Sans, Arial, Courier New, Consolas, Georgia, Tahoma, Segoe UI, Times New Roman and Verdana at 11, 13, 16, 20, 24 and 32 pixels, given the font by WM_SETFONT, then EC_USEFONTINFO, and EC_USEFONTINFO after being made narrow: the client area, EM_GETRECT and EM_GETMARGINS at each width, with each font's GetCharWidthInfo, tmAveCharWidth and the width of a-z and A-Z. What it showed: the margins come where the room between the borders is at least the two margins and twice the average character width (the width of a-z and A-Z over 52, rounded; not "'**'", which only Arial at 16 matched), and in a control whose client area is empty; narrower, a control keeps the margins it had. All 43254 places agree with that rule. EM_GETRECT (#1000): the border's inset and the margins in from the client area's sides where the client area is wider than the two margins, else the client area inside the inset alone (left past right where the margins fit but the inset leaves less: WS_BORDER 7 wide, margins 3 and 3, 5 to 2); a client area of nothing keeps the width the edit last had (296 shrunk from 300, 80 made 4 wide with WS_EX_CLIENTEDGE) | `crates/otw-win32-core/src/win32/testdata/margin987-windows.txt`, replayed by `controls::tests::a_narrow_edit_keeps_its_fonts_margins_as_on_windows` and `a_narrow_edits_formatting_rectangle_is_windows` |

Run 50504227192 (2026-12-19, a trimmed copy of this workflow on branch
`ci-987`): `margin987.c` (#986) on Windows Server 2025 10.0.26100 and
Server 2022 10.0.20348 (the same output), and `crtlocale.c` built for x86
(`ilammy/msvc-dev-cmd` with `arch: x86`) run as `crtlocale.exe DLL streams
PART` for `msvcrt` and `ucrtbase`, the parts as for #942 (#987): every
line but the export list the same as x64's, so
`crtlocale-streams-msvcrt.txt` is replayed for 32-bit MSVCRT.DLL as well.
