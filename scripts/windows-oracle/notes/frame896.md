---
program: frame896.c
issues: [896]
prints: "the frame's metrics, AdjustWindowRectEx of 38 top-level and 10 child kinds of frame, each window's client ..."
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/frame896-windows.txt
---

# frame896: `frame896.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `frame896.c` | the frame's metrics, AdjustWindowRectEx of 38 top-level and 10 child kinds of frame, each window's client area, DefWindowProc's WM_NCCALCSIZE, what of it DWM shows (DWMWA_EXTENDED_FRAME_BOUNDS), WM_NCHITTEST at every pixel and one round it, the screen's pixels across each edge over a backdrop, dialogs from templates, maximized windows (place, WM_GETMINMAXINFO, hit tests) and MDI children (#896) | `crates/otw-win32-core/src/win32/testdata/frame896-windows.txt` |

Run 50521084241 (2026-12-19, Windows Server 2025 10.0.26100 and Server
2022 10.0.20348, `cl /nologo /W3 frame896.c user32.lib gdi32.lib
dwmapi.lib`, run as `frame896.exe > frame896.txt`, x64, no manifest, from
a workflow of its own on branch `ci-896`): #896. The Server 2025 output is
kept; Server 2022's differs in the work area (728 against 720 high) and
the frame line's colours only. What it settled: a captioned window's
frame is SM_CXSIZEFRAME 4 + SM_CXPADDEDBORDER 4 = 8, an uncaptioned
WS_THICKFRAME one 7 (8 with WS_BORDER, WS_DLGFRAME or
WS_EX_DLGMODALFRAME), WS_DLGFRAME 3, WS_BORDER 1, WS_EX_CLIENTEDGE 2 more,
WS_EX_STATICEDGE 1 more but not round a wide frame (AdjustWindowRectEx
says one less there). Of a top-level window with a wide frame DWM shows
the frame's top and, at the left, right and bottom, the one pixel next to
the client area (7 0 193 93 of a WS_OVERLAPPEDWINDOW 200 x 100); the rest
is an invisible border the backdrop shows through and WM_NCHITTEST still
sizes by. Maximized, it hangs its frame over the work area's edges
(-8,-8 to 1032,728) and none of the frame shows. WM_NCHITTEST: the
caption's corners 19 (18 at the top row) wide, the bottom's 18 and 17, a
tool window's 15 and 14 with a sizing band of 3 at the top; a frame that
does not size is HTCAPTION at the top and sides and HTBORDER below; the
caption buttons are the close 35 wide, maximize and minimize 33 with a gap
of 2, a help button 34 (HTHELP), a tool window's close 21; the icon 19
wide, none for WS_EX_DLGMODALFRAME without an icon of its own; a child
with a frame the same but its frame shows whole.
