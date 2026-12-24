---
program: state2003.c
issues: [2003]
prints: "(#2003) DrawStateW of a text (DST_PREFIXTEXT, DST_TEXT) on a grey DIB: its value, the box, count and colours of the pixels it changed, whether that is DrawTextW's picture, for wData 0, 3, 2 and -1, cx/cy, DSS_HIDEPREFIX, DSS_PREFIXONLY, DSS_DISABLED, DSS_UNION, an empty and a two-line text, in both background modes; the DC's colours afterwards; the disabled picture row by row"
kept_as:
  - crates/otw-win32-core/src/win32/user/testdata/state2003-windows.txt
---

# state2003: `state2003.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `state2003.c` (x64 and x86, MSVC; workflow `state2003.yml`) | (#2003) What DrawStateW draws for a text, as Lazarus's TBitBtn draws its caption (DST_PREFIXTEXT, no brush, no output function, wData 0, cx and cy 0, DSS_DISABLED for a disabled button, DSS_HIDEPREFIX without keyboard cues), against DrawTextW at the same point. | `crates/otw-win32-core/src/win32/user/testdata/state2003-windows.txt` (Server 2025, x64) |

## What Windows does

Windows Server 2025 and 2022 runners, x64 and x86: the same answers (one
anti-aliased pixel count of the two-line text differs).

- Every call is TRUE, an empty text and wData -1 too.
- DSS_NORMAL: exactly DrawTextW's picture at (x, y) with DT_NOCLIP, in the
  DC's text colour and background mode (OPAQUE fills the text's box with
  the background colour); wData is the length, 0 up to the NUL; wData -1
  draws nothing. cx and cy (8 x 6) do not clip. DST_TEXT is DrawTextW with
  DT_NOPREFIX; DSS_HIDEPREFIX is DT_HIDEPREFIX, DSS_PREFIXONLY
  DT_PREFIXONLY.
- "A\nB" is one line (not DrawTextW's two lines without DT_SINGLELINE).
- DSS_DISABLED: only COLOR_3DSHADOW (A0A0A0) and COLOR_3DHILIGHT (FFFFFF)
  pixels, not anti-aliased: the text in the highlight one pixel right and
  down, the shadow over it at (x, y); no background in either mode.
- DSS_UNION: black dithered pixels (19 of the text's).
- The DC's text colour, background colour and mode are as before.
