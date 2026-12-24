---
program: split1867.c
issues: [1867, 1877]
prints: "Split buttons in common controls 6 (BS_SPLITBUTTON, BS_DEFSPLITBUTTON; a push button beside them): BCM_GETSPLITINFO, BCM_GETIDEALSIZE and WM_GETDLGCODE, the pixels WM_PRINTCLIENT draws (a palette and a row of letters a pixel row; BCSS_NOSPLIT, BCSS_ALIGNLEFT, a 30-pixel part, an image list, disabled, classic), the parent's messages while it paints, and what presses on each column of the right part, VK_DOWN, Alt+Down, F4 and space send (WM_NOTIFY BCN_DROPDOWN with its rectangle, WM_COMMAND), with the button's state and the capture"
kept_as: []
---

# split1867: `split1867.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `split1867.c` (`cl /nologo /W3 /MT split1867.c comctl32.lib user32.lib gdi32.lib uxtheme.lib`, x64, a common controls 6 manifest; workflow `split1867.yml` on branch `ci-1867`, Server 2025 and Server 2022 in a matrix) | `case NAME style= WxH`, `splitinfo ... ideal ...`, `dlgcode=`, `row N LETTERS` and `palette`, the parent's `WM_NOTIFY`/`WM_COMMAND`/`WM_CTLCOLORBTN` lines, `press`/`key` and the state after | nothing: the numbers are in `controls::split_button::tests` |

## Runs

- 51523662635 (2026-12-24, branch ci-1867): round 1. Server 2025 and 2022 give the same messages; the pixels differ only in the label's ClearType colours.
- The second run on the branch (2026-12-24): `dlgcode=` and the state after each key added.
- The third run on the branch (2026-12-24): round 2, WinSCP's Login button (its BCM_SETIMAGELIST read in OTW: a 20 x 20 list, BUTTON_IMAGELIST_ALIGN_CENTER, margins -35 (-42 first), 1, 0, 0, the label `       Login`), the same centred without margins, as push buttons, and ALIGN_LEFT.

## What Windows does

- Every button answers BCM_GETSPLITINFO (1): BCSS_STRETCH, a part 15 x 0, a glyph image list of no images. BCM_SETSPLITINFO keeps what its mask names.
- Themed, 108 x 25, Segoe UI 9: the face as a push button's (the default's blue frame too), a separator of two lines, 0xA0A0A0 at `width - size - 1` (92) and 0x696969 at 93, rows 4 to 20; a black triangle pointing down, 9 wide on row 10 to 1 on row 14, its point at column 99 (`(92 + 108 - 2) / 2`); the label centred left of the separator. A 30-pixel part: the separator at 77, the triangle 13 wide on row 9 to row 15, point 91. 160 x 30: separator at 144 to row 25, the triangle from row 13. BCSS_ALIGNLEFT: separator at 14 and 15, the point at 7, the label right of it. BCSS_NOSPLIT: no separator, the triangle and label where they were. Disabled: the 0xA0A0A0 line alone, the triangle 0xA0A0A0.
- Classic (SetWindowTheme L""): the shadow line at `face.right - size - 2` (91; 90 in the default button's black frame) and a white one right of it, from `face.top + 1` to `face.bottom - 3`; the triangle's point at 99 (98).
- A press from column 92 on (the top row too) sends WM_NOTIFY BCN_DROPDOWN (-1248) at once, its NMBCDROPDOWN rectangle the whole client area (0,0,108,25), the button holding the mouse and BM_GETSTATE showing BST_DROPDOWNPUSHED (0x400); the release ends both and sends no BN_CLICKED. Up to column 91 a press is a click (BN_CLICKED on the release). With BCSS_NOSPLIT the right part clicks too.
- VK_DOWN sends BCN_DROPDOWN (BST_DROPDOWNPUSHED while the parent is told, not after); Alt+Down and F4 nothing; space clicks.
- WM_GETDLGCODE: 0x2021 for a split button, 0x2011 for a default one (a push button's with DLGC_WANTARROWS).
- BUTTON_IMAGELIST_ALIGN_CENTER draws the image and the label both: the label centred in the label's part as if there were no image, the image at `left + (width - image + left margin - right margin) / 2` (rounded down) and `top + top margin + (height - margins - image + 1) / 2`; a split button's label part is 93 wide of 108 (up to and with the separator's first column). WinSCP's -35 puts the image over the label's seven leading blanks.
- ALIGN_LEFT puts the image at the button's left (x 3 in a push button 108 wide) and centres the label in the rest (OTW centres the two together: #1877).
- Split buttons also send an undocumented WM_NOTIFY code -1247 while they paint and on a press; nothing here answers it.
