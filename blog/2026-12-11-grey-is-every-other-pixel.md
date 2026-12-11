---
title: "Grey is every other pixel: what GrayString really draws, and what a metafile sees of it"
date: 2026-12-11
issue: [359, 356]
tags: [gdi, user32, graphics, memory, testing]
description: "GrayString does not draw text in a grey colour. It draws the text into a 1-bit bitmap, ANDs it with a checkerboard and blits that through DSPDxax, so a metafile ends up with a single BITBLT. Also: a virtual list view now keeps a count instead of a row per item."
---

Since #301, OTW records USER32's drawing calls on a metafile DC
(`CreateEnhMetaFile`) as the GDI32 calls Windows makes for them:
`DrawText` becomes `EXTTEXTOUTW` records, `DrawEdge` becomes `FillRect`
strips, and so on. Three calls were still missing: `GrayString`,
`TabbedTextOut` and `DrawFrameControl`. They drew straight onto OTW's own
surfaces, and a metafile DC has no surface, so on a metafile they drew
nothing (#359).

Two of them were simple. The third turned out to be wrong on ordinary DCs
too.

## TabbedTextOut and DrawFrameControl: the pieces they are made of

`TabbedTextOut` cuts its string at the tabs and draws each run at the next
tab stop. Windows draws each run with its own `ExtTextOut`. OTW already
works out the runs for `GetTabbedTextExtent`, so on a metafile DC each
non-empty run is now one `EXTTEXTOUTW` record at `x + stop`.

`DrawFrameControl` is a face, two bevel frames and maybe a glyph (an arrow,
a check mark, a close cross). OTW painted those rectangles straight onto
the surface. The drawing is now split in two. `frame_fills` works out the
list of `(rectangle, colour)` fills in logical coordinates, and that list
is then either painted directly or turned into `FillRect` calls on the
metafile DC. A system colour uses its `COLOR_*+1` brush, any other colour a
solid brush that is created and then deleted. Both paths read the same
list, so they cannot drift apart.

## GrayString: not a colour

OTW used to treat `GrayString` as "draw the text in `COLOR_GRAYTEXT`". That
is not what Windows does. Wine's `TEXT_GrayString` and the documentation
agree on what really happens:

```mermaid
sequenceDiagram
    participant P as Program
    participant U as GrayString (USER32)
    participant M as memory DC (1 bpp)
    participant D as target DC
    P->>U: GrayString(hdc, hbr, proc, "Ab", ...)
    U->>M: CreateCompatibleDC, CreateBitmap(cx, cy, 1, 1)
    U->>M: PatBlt PATCOPY with BLACK_BRUSH
    U->>M: text white on black (TextOut, or proc(memdc))
    U->>M: select 0x55/0xAA brush, PatBlt 0x000A0329 (DPa)
    Note over M: text bits ANDed with a checkerboard
    U->>D: select hbr, text black, bk white
    U->>D: BitBlt(memdc, 0x00E20746 = DSPDxax)
    Note over D: where S=1 the brush colour, where S=0 D unchanged
```

`DSPDxax` is `((D xor P) and S) xor D`. Where the source bit is 1 the
result is `P`, the brush colour. Where it is 0 the result is `D`, so the
destination is left alone. Before the blit, the monochrome source goes
through the usual mono-to-colour rule: 1 bits become the destination's
background colour (white) and 0 bits its text colour (black). That is why
`GrayString` sets those two colours around the blit. So greyed text is
every other pixel of the text in the brush colour, not a solid grey:

```
before (solid COLOR_GRAYTEXT)      after (Windows: checkerboard of the brush)
  . # # # .                          . # . # .
  # . . . #                          # . . . .
  # # # # #                          . # . # .
  # . . . #                          # . . . #
```

With no brush, the text is greyed with "the same brush that was used to
draw window text", so OTW uses `COLOR_WINDOWTEXT`'s system brush.

OTW now draws `GrayString` through exactly those GDI calls on every DC. The
unit test `gray_string_greys_the_text_with_every_other_pixel` draws "WWW"
with a red brush on a white canvas. It checks that every pixel is red or
white, and that no two red pixels touch horizontally or vertically.

### What the metafile sees

Only calls made on the metafile DC are recorded. The memory DC is a normal
DC, so its `PatBlt`s and `TextOut` leave no trace in the file. What the file
gets is the result:

| record | meaning |
| --- | --- |
| `CREATEBRUSHINDIRECT`, `SELECTOBJECT` | the greying brush |
| `SETTEXTCOLOR 0`, `SETBKCOLOR FFFFFF` | mono expansion colours |
| `BITBLT` rop `00E20746`, with a 1-bit DIB | the finished, dithered text mask |
| `SETTEXTCOLOR`, `SETBKCOLOR`, `SELECTOBJECT` | put back |

That is one `BITBLT` carrying the dithered mask, and no text record at all
(`gray_string_records_its_bitmap_blitted_onto_the_brush`).

## The check: played equals drawn

As in #301, the main test draws one scene twice. The scene has a
`GrayString`, a `TabbedTextOut` with a 16-unit tab stop, a scroll arrow, a
checked check box and a caption close button. It goes once onto a 40 x 40
canvas and once into a metafile, which is then played onto a second canvas.
The two must match pixel for pixel, and they do.

The first run of that test failed with 750 differing pixels, and the
*direct* canvas was the one at fault: its top rows held what looked like
metafile bytes. Both test canvases put their DIB bits at a fixed address,
and the heap blocks that `PlayEnhMetaFile` takes for the records' DIBs had
come to overlap it. This metafile, at 7 KB, was bigger than the earlier
tests' files. The fix was in the test, not in OTW: read the direct
canvas's pixels before anything else allocates.

## And one from the allocation audit: a list of 100 million rows

#350 audited allocations whose size a program picks. One of them was
`LVM_SETITEMCOUNT` on an `LVS_OWNERDATA` (virtual) list view. OTW built one
48-byte `ListItem` per row, so 100 million rows meant about 4.8 GB.
Windows keeps none of that: the owner supplies each row's text when asked
(`LVN_GETDISPINFO`), and the control stores only selection and focus.
`set_owner_item` in Wine says it directly: "a virtual listview only stores
selection and focus".

```mermaid
flowchart LR
    A["LVM_SETITEMCOUNT n"] --> B{LVS_OWNERDATA?}
    B -- no --> C["Vec&lt;ListItem&gt;: one per row (room only)"]
    B -- yes --> D["count = n<br/>BTreeMap row → state<br/>(only rows with a state)"]
    D --> E["paint: rows top..top+page<br/>asked of the owner"]
```

OTW's list view rows are now a `Rows` type. A list that keeps its items has
the `Vec` as before. A virtual list has a count plus a sparse map from row
to state. The list follows Windows' behaviour for virtual lists:
`LVM_SETITEM` with anything other than `LVIF_STATE` fails,
`LVM_SETITEMTEXT` fails, `LVM_INSERTITEM` appends and returns the new last
index, and `LVM_DELETEITEM` moves the states below the deleted row up by
one. `LVM_SETITEMSTATE(-1)` clears the rows that have a state and reports
it once with `iItem = -1`. Painting copies only the rows on screen.
`a_virtual_list_of_100_million_rows_keeps_only_its_count_and_states`
selects row 99,999,998 of a hundred million and checks that the list holds
just that one state.

## What it teaches

- "Grey" in classic USER32 is a raster operation, not a colour. When a call
  is described in terms of other GDI calls, building it from those calls
  gives the right pixels and the right metafile at once.
- A virtual control's memory should depend on what the user has touched,
  not on what the program says it has.
