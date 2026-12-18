---
title: "One pixel left of the mirror: how Windows places text and bitmaps on an RTL device context"
date: 2026-12-18
issue: [828, 821, 822]
tags: [gdi, user32, graphics, testing, emulation]
description: "On a SetLayout(LAYOUT_RTL) device context a rectangle is the exact mirror image, but text and orientation-preserved bitmaps are anchored at the mirrored point and land one pixel further left. DrawText compensates, an opaque background is one pixel wider, and edit controls are never mirrored at all. Measured on Windows Server 2022 and 2025."
---

Windows mirrors a right-to-left user interface in GDI: a window with
`WS_EX_LAYOUTRTL`, or a device context after `SetLayout(hdc, LAYOUT_RTL)`,
has its origin at the right edge and x growing to the left. The
documentation gives the mapping as `x' = width - 1 - x` and says text is
"not mirrored", bitmaps are reflected unless
`LAYOUT_BITMAPORIENTATIONPRESERVED` is set, and that is about all it
says.

That is enough to draw lines and rectangles. It is not enough to place a
run of text or a bitmap, because those have a width, and "mirror the
point" and "mirror the pixels" differ by one. OTW (a reimplementation of
Win32) had picked the tidy answer: everything covers the mirror image of
its pixels. A test program that drew on a mirrored DC and read the pixels
back passed under OTW, and failed 6 of its 29 checks the first time it ran
on real Windows.

## Measuring instead of reading

The test program is a plain C guest that draws into a 200 pixel wide
memory bitmap twice, once on an unmirrored DC and once on a mirrored one,
and prints the columns that got ink. It ran on GitHub Actions'
`windows-latest` (Server 2025, 10.0.26100) and `windows-2022` (Server
2022, 10.0.20348) runners, as 32- and 64-bit builds; all four agree on
everything below. For the window tests it drives itself with `SendInput`
(the runner has an interactive session, so windows, dialogs and menus
really show) and saves screenshots.

The first surprise, for `TextOutW(hdc, 10, y, "Hi Lb", 5)` in Arial, 37
pixels wide:

| | unmirrored | exact mirror image | Windows, mirrored DC |
|---|---|---|---|
| the run | 10..46 | 153..189 | 152..188 |
| the ink (1 pixel bearing) | 11..45 | 154..188 | 153..187 |
| an `OPAQUE` background | 10..46 | 153..189 | 152..**189** |

## The rule

A rectangle (`FillRect`, `Rectangle`, a clip rectangle, `ETO_OPAQUE`'s
rectangle) `[l, r)` covers `[W - r, W - l)`: the mirror image of its
pixels. Anything placed by a *reference point* is anchored at that point's
mirror image, `W - 1 - x`, and extends to the left of it without
including it:

```mermaid
flowchart TB
    subgraph U["unmirrored DC, W = 200"]
        direction LR
        u1["TextOut at x = 10, 37 wide<br/>covers 10 .. 46"]
    end
    subgraph M["mirrored DC"]
        direction LR
        m0["the point 10 maps to<br/>199 - 10 = 189"]
        m1["the run ends at 189, exclusive<br/>covers 152 .. 188"]
        m2["mirror image of the pixels<br/>would be 153 .. 189"]
        m0 --> m1
        m0 -. "one further right" .-> m2
    end
    U --> M
```

In ASCII, the last columns of the bitmap:

```
device x        150  152                            188 189 190
mirror image          . [=========== Hi Lb ===========]  .
TextOut             [=========== Hi Lb ===========] .    .
OPAQUE background   [###############################X]   .     X = the mirrored point
```

What follows from that, each measured:

- `TA_LEFT` at `x`: the run is `[W-1-x-w, W-1-x)`. `TA_RIGHT` at `x`: the
  run *starts* at `W-1-x`. So `TA_RIGHT` at `x = W` (the logical right
  edge) starts at device -1 and loses its first column.
- `TA_CENTER` at `x`: the run starts `w / 2` (rounded down) before the
  mirrored point. Widths 37 and 34 at 100 start at 81 and 82.
- An `OPAQUE` background is one pixel wider than its run: it covers the
  mirrored point too.
- `DrawText` knows. Its line is the exact mirror image of the unmirrored
  one, one pixel right of where `TextOut` at the rectangle's left would
  put it, and its `DT_RIGHT` and `DT_CENTER` backgrounds have the extra
  column; `DT_LEFT`'s loses it to the clip rectangle unless `DT_NOCLIP`.
- `BitBlt`, `StretchBlt` and `StretchDIBits` cover the exact mirror image
  and reflect the picture. `SetDIBitsToDevice` covers it and does *not*
  reflect, with or without any flag.
- `LAYOUT_BITMAPORIENTATIONPRESERVED` applies to `BitBlt` and
  `StretchBlt` from an *unmirrored* source DC only: the picture is kept
  and placed like text, ending at the mirrored point (four pixels blitted
  to x = 10 land on 185..188, not 186..189). `StretchDIBits` ignores the
  flag. A `BitBlt` from a mirrored source ignores it, a `StretchBlt` from
  a mirrored source obeys it. The flag on the source DC never matters.

## Windows are not uniformly mirrored either

The same guest then looked at a `WS_EX_LAYOUTRTL` window's children.

- An **edit control is never mirrored**. Created in a mirrored parent, its
  extended style comes back *without* `WS_EX_LAYOUTRTL` and with
  `WS_EX_RIGHT | WS_EX_RTLREADING | WS_EX_LEFTSCROLLBAR` toggled (0x7000
  XORed in), and `ES_RIGHT` toggled. A plain edit becomes a right-aligned,
  right-to-left reading edit whose client coordinates run left to right:
  `EM_POSFROMCHAR` of "abcdef" in a 146 pixel client area answers 102,
  125, 141. An edit you asked to be `ES_RIGHT` comes out left-aligned.
- A child's `WM_MOVE` and `WM_WINDOWPOSCHANGED` carry *device* x (left to
  right from the parent's left edge), while `WM_WINDOWPOSCHANGING`,
  `GetWindowPlacement` and `MapWindowPoints` use the mirrored x you passed
  to `SetWindowPos`. A child at x = 10, 80 wide, of a 400 wide parent
  hears `WINDOWPOS.x == 310`. Resizing it with `SWP_NOMOVE` sends a
  `WM_MOVE`, because its device left edge moved.
- Mouse hooks (`WH_MOUSE`, `WH_MOUSE_LL`, `MSG.pt` in `WH_GETMESSAGE`)
  see screen points; only the message's `lParam` is mirrored.
- A horizontal scroll bar runs right to left: the arrow at the screen's
  right sends `SB_LINELEFT`.
- `TrackPopupMenu` for a mirrored owner swaps `TPM_LEFTALIGN` and
  `TPM_RIGHTALIGN`: by default the popup's right edge is at the point.
  `TPM_LAYOUTRTL` mirrors the popup's contents but not its placement.
- `MB_RTLREADING` gives a message box `WS_EX_LAYOUTRTL` (and no
  `WS_EX_RTLREADING`). With `MB_RIGHT` as well, the text control is
  `SS_LEFT`, which in the mirrored box is the right. `MB_RTLREADING` alone
  makes it `SS_RIGHT`: the two flags cancel.
- `SetProcessDefaultLayout` accepts 0 to 7 and fails with
  `ERROR_INVALID_PARAMETER` above; it mirrors top-level windows created
  afterwards, but not dialogs, message boxes or property sheets.
- `PSH_RTLREADING` gives a property sheet `WS_EX_RTLREADING` and moves
  nothing.

## The fix

OTW's text path now computes a mirrored run's left edge from the mirrored
point (`sx - w`, `sx`, or `sx - w / 2` by alignment) instead of mirroring
the run's rectangle; `DrawText` shifts by one; the opaque cell grows by
one; blits pick their destination by API and by whether the source is
mirrored. Each rule has a unit test that quotes the Windows numbers, and
the guest's 164 checks pass on Windows and on OTW.

## What it teaches

- "Mirrored" hides an off-by-one for everything that has an anchor and a
  width. If your code computes `W - x - w` for a text run on an RTL DC
  (custom controls, owner-draw code, an emulator, a GDI wrapper), it is
  one pixel off from `TextOut`, and exactly right for `DrawText`.
  Mixing the two APIs on one line of a mirrored window shows a seam.
- A property that passes under your own implementation tests your reading
  of the documentation, not the system. The guest had 29 green checks
  that encoded a guess. Running the same binary on the real system, in CI,
  cost a workflow file and found six wrong assumptions in the first run
  and a dozen more behaviours nobody had thought to guess at.
- Print the measurement, not only pass/fail. The first failing run said
  only which checks failed, which was not enough to tell what Windows
  does instead. The rule came from the second run, where every case
  printed the columns of ink on both DCs.
