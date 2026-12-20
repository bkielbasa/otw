---
program: caps1032.c
issues: [1032, 1036, 1039, 1045]
prints: "nib (#1032): the outline WidenPath makes (GetPath in sixteenths) of a line from 100,100 in four directions ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/caps1032b-join-windows.txt
  - crates/otw-win32-core/src/win32/testdata/caps1032b-fan-windows.txt
  - crates/otw-win32-core/src/win32/testdata/caps1032b-frame-windows.txt
  - crates/otw-win32-core/src/win32/testdata/caps1032b-world-windows.txt
  - crates/otw-win32-core/src/win32/testdata/caps1032b-plg-windows.txt
---

# caps1032b: `caps1032.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `caps1032.c` round `caps1032b` (`nib`, `join`, `world`, `frame`, `plg`, `fan`) | `nib` (#1032): the outline WidenPath makes (GetPath in sixteenths) of a line from 100,100 in four directions with CreatePen 1 to 40 wide in MM_TEXT, 1 to 6 wide in eleven mappings and six world transforms; `join`: Polyline corners of 14 turns with pens 2 to 8 wide (CreatePen, and ExtCreatePen with flat caps and mitre, bevel and round joins, square caps and mitre), and Polygon, Rectangle, Ellipse and RoundRect with them and PS_INSIDEFRAME, each drawn beside FillPath of WidenPath; `fan`: the outline of lines in 81 directions (40,k and k,40) with flat, square and round caps 1 to 12, 16, 20 and 40 wide, and in two anisotropic mappings; `world` (#1036): rectangles, ellipses and FillRect with the null pen, and pens 0 to 3, under 11 scaling world transforms and 6 mappings; `frame` (#1039): the screen's sizes and the header (bounds, frame, device, millimetres, micrometres) of enhanced metafiles recorded without a frame, of 11 rectangles and 100 more, drawn as a rectangle and as pixels; `plg` (#1045): which source pixels PlgBlt, TransparentBlt and StretchBlt take in seven mappings (flips and fractional scales) for sources 3 to 8 wide onto 1 to 24 | `crates/otw-win32-core/src/win32/testdata/caps1032b-join-windows.txt` (`join`: the Polyline, Polygon and diamond outlines), `caps1032b-fan-windows.txt` (`fan` in MM_TEXT: every flat cap, square caps every fourth direction, round caps every eighth, one line each), replayed by `gdipen::fixed::tests`; `caps1032b-frame-windows.txt` (`frame`), replayed by `emfdc::tests::a_frameless_metafiles_header_is_windows`; `caps1032b-world-windows.txt` (`world`: the `rect` and `fillrect` lines and the `pen` grids), replayed by `gdi::scaled::world_tests`; `caps1032b-plg-windows.txt` (`plg`), replayed by `gdi::scaled::tests::plg_blits_take_windows_source_pixels` and its two siblings (`transparent_`, `stretch_`) |

Runs 50537681171 (`nib`, `join`, `world`, `frame`, `plg`) and 50538646530
(`fan`) (2026-12-19, Windows Server 2025 and Server 2022, the same output
on both, branch `ci-1032b`, round `caps1032b`): #1032, #1036, #1039 and
#1045. What it settled:

* (`nib`, `fan`, `join`) A wide pen is a convex, centrally symmetric
  polygon in sixteenths of a pixel: a diamond (0,±8) (±8,0) for 1 pixel,
  (±8,±16) (±16,0) for 2 (not the same turned a quarter), up to 16
  vertices for 6; from 7 a circle-like polygon of 8 vertices, 16 from 12
  (12 has some 45-degree halves split), the axis vertices at the radius.
  In a mapping the device width rounded half up picks the polygon
  (1.5 → 2); an anisotropic one gets an ellipse's polygon (2 by 3: 16 by
  24 with (11,17) at 45 degrees; 3 by 2: a diamond 24 by 16). A round
  cap is the polygon's vertex furthest to the line's left (ties to the
  largest x, then y) snapped to the nearest half pixel (ties away from
  zero), the vertices round the back each a sixteenth nearer the end
  point, and the opposite vertex snapped: all 1215 round caps of the fan
  and all 160 nib lines. A flat cap's side points are half-pixel points
  on a staircase that turns with the line (2 wide: (0,-1) pixels to 18
  degrees, (0.5,-1) to 51, (0.5,-0.5) to 66, (1,-0.5) to 77, (1,0)); no
  rule found reproduces all 1215, so OTW keeps the measured table. A
  square cap is the flat one moved out by round(r·d/|d|). Joins: the
  inner side goes in to the corner and out (three points); the outer
  side of a round join runs over the polygon's vertices between the two
  sides, a bevel goes straight across, a mitre adds the sides' meeting
  point rounded, within the mitre limit. Every Polyline corner of
  CreatePen, mitre, bevel and square pens is that to the sixteenth;
  ExtCreatePen's flat caps with round joins also go round the inner
  side, differently (81 of 84 the same pixels). Polygons are two
  figures, the right side's corners from the second point and the left
  side's back from the first. Wide-pen Polyline, Polygon, Ellipse and
  RoundRect draw what FillPath of WidenPath fills; Rectangle does not
  (its corners are square).
* (`frame`) A 1024 x 768 screen at 96 DPI is HORZSIZE 271 and VERTSIZE
  203 millimetres (270.93 and 203.2, rounded), and an enhanced
  metafile's header says 270933 x 203200 micrometres (cut down). A
  metafile recorded without a frame gets its bounds in 0.01 mm of the
  whole millimetres, rounded: (0,0,31,23) is (0,0,820,608), all 222
  headers (#1039).
* (`world`) Rectangle with the null pen: in GM_ADVANCED its corners
  are transformed without rounding and filled as a path is, a pixel in
  when its top left corner is (no pixel off the right and bottom, even
  under the identity); in GM_COMPATIBLE in a mapping each side is taken
  in sixteenths, the right and bottom a pixel in, then rounded halves up
  (31 x 23 onto 48 x 24: (2,2,15,11) is 3..21 by 2..10); a played
  enhanced metafile's rectangle is the GM_ADVANCED one of (l, t, r - 1,
  b - 1). FillRect rounds each corner from sixteenths, halves up. A pen
  is its width times the world transform's and the mapping's scale,
  rounded halves up (2.5 times 1 is 3, 1.25 times 1 is 1), a width of 0
  always one pixel; stock pens are width 0. In GM_ADVANCED the points
  are widened where the transform puts them, fractions kept; GM_COMPATIBLE
  rounds them to pixels first. All 204 rectangles and FillRects, 49 of
  68 pens (#1036; the rest is #1079).
* (`plg`, and the #1035 `blit` round again) PlgBlt takes its points
  in sixteenths of a pixel, the mapping's scale and its offset each
  rounded and then added (4/3 from window origin 1 to viewport origin
  5: 3 is 4 + 3.6875). A parallelogram that is a rectangle with whole
  pixel corners on the device is StretchBlt's, to the pixel (all of
  MM_TEXT and of the mappings that only flip; from a mapped source the
  same, its BLACKONWHITE ANDing too). Any other rectangle covers the
  pixels whose top left corner is in it and gives pixel X the source
  pixel floor((X - near) n / length), its mirror image on an axis that
  runs back: all 2016 PlgBlt, TransparentBlt and StretchBlt cases.
  TransparentBlt into a mapping that flips it goes the same way on both
  axes, the flipped one's pixels the rounded corners' one further on
  and taken at X - 1. A BitBlt between two DCs that both flip it is not
  stretched when their extents differ by one: as wide as the
  destination's, from the source's start rounded down back (3..14 at
  -1.5 from 190 is 169..186 from 41..57); a MaskBlt is stretched (#1045).
