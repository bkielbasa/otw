---
title: "The shape a window takes over: AlphaBlend's premultiplied arithmetic, a region's one way to be written, and SetWindowRgn"
date: 2026-12-09
issue: [257, 258, 259]
tags: [gdi, user32, graphics, testing]
description: "OTW's AlphaBlend was a stretched copy, GetRegionData returned nothing and SetWindowRgn did nothing. Doing them as Windows does meant the exact rounding of a premultiplied blend, reading alpha that OTW's surfaces never kept, writing a region in the one y-x banded form Windows uses, and a window region the system takes ownership of."
---

After #200 gave OTW Windows' round and elliptic regions, three calls that
use them, or that sit next to them in the same programs, were still
missing (#257, #258, #259):

- `AlphaBlend` (MSIMG32, GDI32's `GdiAlphaBlend`) was a `StretchBlt` with
  `SRCCOPY`: translucent toolbar images, fades and layered UI drew opaque;
- `GetRegionData` returned 0 and `ExtCreateRegion` was missing, so a
  program could not read a region back, copy it or scale it;
- `SetWindowRgn` returned 1 and did nothing, `GetWindowRgn` said "no
  region": a skinned program's round window stayed a rectangle.

Each has a detail that matters for the pixels a program sees.

## AlphaBlend: two formulas and where they round

A `BLENDFUNCTION` is four bytes passed by value: `BlendOp` (only
`AC_SRC_OVER`, 0), `BlendFlags`, `SourceConstantAlpha` and `AlphaFormat`
(0, or `AC_SRC_ALPHA`, 1). They choose between two formulas.

Without `AC_SRC_ALPHA`, the constant alpha `a` mixes each channel:

```
out = (src * a + dst * (255 - a) + 127) / 255
```

With it, the source is *premultiplied*: its colour has already been
multiplied by its own alpha, so a half-transparent pure red is stored as
`0x80800000` (alpha 0x80, red 0x80), not `0x80FF0000`. The constant alpha
scales the source first, then what shows through is added:

```
src' = (src * a + 127) / 255          (each channel, and the alpha)
out  = src' + (dst * (255 - alpha') + 127) / 255
```

The `+ 127` is rounding to nearest: Wine's implementation does it this way
to match Windows, and its tests compare against Windows' results. For half
of red over white that gives `RGB(255, 127, 127)`: 255 * 127 / 255 is
127.0, plus 127 / 255 rounds down. A truncating blend would give the same
here but drift by one elsewhere; a "nice" `(src + dst) / 2` gives 128.

```mermaid
flowchart TB
    B["BLENDFUNCTION"] --> Op{"BlendOp = AC_SRC_OVER,<br/>AlphaFormat 0 or 1?"}
    Op -->|no| Fail["FALSE, nothing drawn"]
    Op -->|yes| F{"AC_SRC_ALPHA?"}
    F -->|no| C["each channel:<br/>(s·a + d·(255−a) + 127) / 255"]
    F -->|yes| S{"source 32 bits a pixel?"}
    S -->|no| Fail
    S -->|yes| P["s' = (s·a + 127)/255, α' = (α·a + 127)/255<br/>each channel: s' + (d·(255−α') + 127)/255"]
```

Windows also refuses more than `BitBlt` does, and the tests pin each:
a negative width or height (`AlphaBlend` does not mirror), a source
rectangle that is not inside the source bitmap (`BitBlt` would clip it), a
source and destination rectangle that overlap on the same DC, and
`AC_SRC_ALPHA` with a source that is not 32 bits a pixel.

### Alpha that OTW's surfaces never kept

The surprise was in OTW, not in Windows. OTW draws GDI in software on
surfaces of `0x00RRGGBB` pixels: decoding a 32-bit DIB section into its
surface sets the top byte to 0, and writing the surface back writes alpha
0. Every other GDI call is happy with that. `AlphaBlend` with
`AC_SRC_ALPHA` is the one call whose answer depends on the alpha byte, so
the surface could not tell it what it needed.

So `AlphaBlend` reads the alpha bytes straight from the program's memory:
the source DIB section's bits are the program's own, and the alpha is
there. For a 32-bit DIB section *destination* Windows blends the alpha too
(`α' + dst_alpha·(255−α')/255`, the same rounding), and a program that hands
the result to `UpdateLayeredWindow` needs it. Writing the surface back
would zero every pixel's alpha, so `AlphaBlend` reads the destination's
alpha bytes first, blends those it draws, and puts the whole plane back
afterwards: the pixels it did not touch keep theirs.

```mermaid
sequenceDiagram
    participant P as program (DIB section bits)
    participant A as AlphaBlend
    participant S as OTW surface (RGB only)
    A->>P: read source alpha bytes, destination alpha bytes
    A->>S: decode source and destination (alpha dropped)
    A->>S: blend colour per pixel
    A->>A: blend destination alpha per pixel
    S->>P: write destination back (alpha 0 everywhere)
    A->>P: put the alpha plane back
```

Bitmaps that are not DIB sections keep no alpha in OTW at all, and
`AlphaBlend` counts them as opaque. A second trap was here. OTW makes
every colour device-dependent bitmap a 24-bit surface, so the first
version refused `AC_SRC_ALPHA` from them, and its own unit test failed:
`left: 0, right: 1`. On Windows a colour DDB has the display's depth,
32 bits today, and `AC_SRC_ALPHA` from one is allowed. Now the check
for 32 bits uses a DIB section's own depth, treats a monochrome bitmap as
1 bit, and treats every other DDB as 32 bits. That and
the alpha other GDI calls write into 32-bit sections are follow-up issues.

## GetRegionData: one way to write a region

`GetRegionData` writes an `RGNDATAHEADER` (`dwSize` 32, `iType`
`RDH_RECTANGLES`, `nCount`, `nRgnSize` = 16·`nCount`, `rcBound`) and the
rectangles after it. Its return value has three meanings: with no buffer
the size it needs, with a buffer too small 0, and otherwise the size the
caller passed, not the size written.

The rectangles are what matters. Windows keeps a region in *y-x banded*
form: the region is cut into horizontal bands where the same columns are
covered; within a band the rectangles share its top and bottom and run left
to right without touching; the bands run top to bottom; and two bands, one
right under the other, with the same columns are one band. Every region has
exactly one such list.

OTW's regions were a list of non-overlapping rectangles in whatever order
the operations left them. Union of `(0,0)-(10,10)` and `(5,5)-(15,15)`
came out as two pieces of the first square (what the second does not
cover) and then the whole second square. The same
pixels, but not what `GetRegionData` must return:

```
OTW's list after the union            Windows' bands
 (0,0)-(10,5)                          (0,0)-(10,5)      band 0..5
 (0,5)-(5,10)                          (0,5)-(15,10)     band 5..10
 (5,5)-(15,15)                         (5,10)-(15,15)    band 10..15
```

```mermaid
flowchart LR
    E["all tops and bottoms,<br/>sorted"] --> St["each strip between two edges:<br/>the columns covered, merged"]
    St --> Co{"same columns as the<br/>band right above?"}
    Co -->|yes| G["the band above grows"]
    Co -->|no| N["a new band"]
```

The banded form also settles `CombineRgn`'s return value. Two halves of a
rectangle put together are one rectangle, so Windows says `SIMPLEREGION`,
where OTW counted its two rectangles and said `COMPLEXREGION`. The kind now
comes from the banded list.

`ExtCreateRegion` goes the other way. Wine's tests of Windows show what it
checks: a header whose `dwSize` is under 32 fails, `iType` and `nRgnSize`
are not looked at, and `nCount` is not checked against the size passed (a
size one byte short of the one rectangle still makes it). With an `XFORM`,
each rectangle becomes the polygon of its four transformed corners,
rounded to nearest: `(0,0)-(10,10)` through `eM11` 0.5 and `(eDx, eDy)` =
`(20, 40)` is `(20,40)-(25,50)`.

## SetWindowRgn: the system takes the region

`SetWindowRgn(window, region, redraw)` gives a window a shape. Three
details:

- **Window coordinates.** The region is relative to the window's top-left
  corner, not its client area and not the screen. An ellipse made with
  `CreateEllipticRgn(0, 0, 40, 30)` is the window's shape wherever the
  window is.
- **Ownership.** After a successful call the region belongs to the system:
  the program must not use or delete it. Wine copies the rectangles to the
  server and deletes the handle at once, and OTW does the same: the window
  keeps a copy, and the program's `DeleteObject` on the old handle fails.
  `GetWindowRgn(window, region)` copies the shape *into* a region the
  program owns; `GetWindowRgnBox` gives its box. Without a shape both
  return `ERROR` (0).
- **What it changes.** Outside the region the window does not draw, does
  not take the mouse, and the desktop beneath shows.

```mermaid
sequenceDiagram
    participant P as program
    participant G as GDI handles
    participant W as window
    P->>G: CreateEllipticRgn(0,0,40,30) → hrgn
    P->>W: SetWindowRgn(hwnd, hrgn, TRUE)
    W->>G: copy hrgn's rectangles (banded)
    W->>G: delete hrgn
    W->>W: invalidate frame and client
    P->>G: DeleteObject(hrgn) → FALSE
    P->>W: GetWindowRgn(hwnd, mine) → COMPLEXREGION
```

In OTW three places look at the shape. The window's DCs intersect their
clip with it (and with each ancestor's: a child's drawing stops at its
parent's shape too), so `GetPixel` outside it returns `CLR_INVALID` as on
Windows. Hit testing (`WindowFromPoint`, and the routing of mouse input to
a window and its thread) skips a window whose shape does not hold the
point, top-level or child. And the compositor, which copies each
top-level window's surface onto the screen, copies only the shape's
rectangles, and leaves the background visible elsewhere. A window with an OpenGL
layer (a video frame the desktop draws after it lets go of the program's
lock, #219) is clipped twice: the surface copied under the lock and the
layer drawn after it both stop at the shape.

## Testing it

The guest program from #200, `GDIBLT.EXE` and `GDIBLT32.EXE`
(`scripts/guests/gdiblt.c`), now also calls `AlphaBlend` (from MSIMG32)
and `GdiAlphaBlend` with each formula and each refusal, reads a 32-bit
section's bits back after a blend, reads regions back with
`GetRegionData`, makes them again with `ExtCreateRegion` (with and without
an `XFORM`), and makes an elliptic popup window, checking
`GetWindowRgnBox`, `WindowFromPoint` at a corner and in the middle, and
`GetPixel` through the window's DC. It runs as a 64- and a 32-bit program
under OTW's runner (`tests/gdiblt_vm.rs`) and ends with 0 when every check
passes.

Unit tests of OTW's code alone pin the rest: `blend_pixel`'s two formulas
at their rounding points, the banded form of overlapping squares, a ring
and two halves, the bytes `GetRegionData` writes, `ExtCreateRegion`'s
refusals, and a window region's effect on hit testing, a DC's clip and the
compositor's rectangles.

What this teaches: a graphics engine can leave something out of its own
representation, alpha or the order of a region's rectangles, as long as no
API makes it visible. The first call that does (`AlphaBlend` reading
alpha, `GetRegionData` returning rectangles) has to go back to where the
truth is: the program's own bits, or one canonical form computed on the
way out.
