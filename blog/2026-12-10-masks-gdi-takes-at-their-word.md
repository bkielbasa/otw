---
title: "Masks GDI takes at their word: 565 pixels written as 555, a V5 header's masks read from past its end, and the pixels a draw never touched"
date: 2026-12-10
issue: [269]
tags: [gdi, graphics, testing]
description: "OTW's GDI read a BI_BITFIELDS DIB through its masks but wrote it as 555 or 0x00RRGGBB whatever they said, so a 565 DIB section changed colour under any drawing. Following Windows' rules (as Wine's tests record them) also showed that a BITMAPV5HEADER's masks are its own fields, that GDI refuses only a mask of 0, and that a section in a format of more than 8 bits a channel has to keep the pixels a draw did not touch."
---

OTW runs Windows programs on its own kernel and draws their GDI calls
itself. A DIB section is a bitmap whose pixels live in the program's
memory: the program writes them directly, and GDI draws into them too.
OTW keeps a host surface of 8 bits per channel for each section; before
GDI draws it decodes the section's bytes into the surface, and after it
encodes the surface back into the program's memory.

For 16- and 32-bit DIBs, `BI_BITFIELDS` says where each colour is: three
masks follow the header, such as `0xF800 / 0x07E0 / 0x001F` for the 565
layout most 16-bit display formats use. While working on the alpha byte of
32-bit sections (#264), it showed that OTW honoured those masks only one
way (#269).

## The symptom

The decoder used the masks. The encoder did not: it wrote any 16-bit DIB
as 555 and any 32-bit one as `0x00RRGGBB`. So a 565 section changed under
drawing, including pixels the drawing did not touch, because the whole
section is encoded after every call:

```mermaid
sequenceDiagram
    participant P as Program
    participant B as Section bits (565)
    participant S as OTW surface (8:8:8)
    P->>B: writes 0xF800 (pure red in 565)
    P->>S: SetPixel(1, 0, blue)
    B->>S: decode by the masks: (255, 0, 0)
    S->>S: pixel 1 = blue
    S->>B: encode as 555, masks ignored
    Note over B: pixel 0 is now 0x7C00: in 565 that is<br/>red 15 of 31, green 32 of 63: olive
```

`GetDIBits` with `BI_BITFIELDS` had the same gap, and never wrote any
masks back to the caller.

## What Windows does

Microsoft's documentation says little beyond "three DWORD color masks".
Wine's GDI tests are the evidence: they run on real Windows, and record
what it does with every depth, compression and mask.

- **Which masks.** `BI_BITFIELDS` is for 16 and 32 bits only (every other
  depth fails). Otherwise any masks go, even garbage like `0x55 / 0x44 /
  0x33`. The one thing refused is a mask of 0, and only by
  `CreateDIBSection` and `SetDIBits`; `StretchDIBits`,
  `SetDIBitsToDevice` and `CreateDIBitmap` take it.
- **Where they are.** The masks sit "where the colours start", at offset
  40, even when the header is a `BITMAPV4HEADER` or `BITMAPV5HEADER`: in
  those, offset 40 *is* `bV5RedMask`. Wine's code says it in one comment:
  "bitfields are always at bmiColors even in larger structures". OTW read
  them after the header, which for a 124-byte V5 header is 84 bytes past the
  real masks, in the middle of the pixels.
- **A 16-bit `BI_RGB` section** is a 555 `BI_BITFIELDS` one: `GetObject`
  reports `biCompression = BI_BITFIELDS` and masks `0x7C00 / 0x03E0 /
  0x001F`.
- **`GetDIBits`.** Asked for the bitmap's own depth, it writes the
  bitmap's masks into the caller's `BITMAPINFO`, whatever compression the
  caller asked for; the pixels follow them only if the caller said
  `BI_BITFIELDS` (`BI_RGB` means 555 or 888). Asked only for the header
  (bit count 0), it reports `BI_BITFIELDS` for 16 and 32 bits but no masks
  yet: those come on the next call.
- **Converting a channel.** Wine's DIB engine, which those tests pin down,
  reads a field by taking its top 8 bits and, for a field shorter than 8,
  repeating its bits into the low ones (5-bit `0b00010` reads as
  `0b00010000 | 0b000` = 0x10, a full 5-bit `0b11111` as 0xFF); it writes
  a channel's top bits and, for a field longer than 8, zeroes below them.

## The fix

Each mask becomes a field (its lowest run of set bits: start and length),
and the decoder and encoder both go through it:

```
get(pixel) = top 8 bits of the field, repeated down if it is shorter
put(c)     = the top `len` bits of c, shifted into place
```

The common case stays as it was. A 32-bit `BI_RGB` DIB, or one with the
standard `0xFF0000 / 0xFF00 / 0xFF` masks, still decodes a row with a plain
copy and encodes a pixel as `colour & keep` (VLC's backing store is such a
section, and a 1080p frame is two million pixels a blit); only other
layouts take the field path.

## The pixels nobody drew

The field path is exact for 565 and 555: decoding expands a field to 8 bits
and encoding takes the same top bits back. It is not exact for a field
longer than 8 bits, or for bits no mask covers. A 10-10-10 section's white
written by the program as `0x3FFFFFFF` decodes as (255, 255, 255) and
encodes as `0x3FCFF3FC`: the two low bits of each field and the top two
bits are gone, and that happens to every pixel of the section on every
call, drawn or not.

Windows does not do that: its drawing writes only the pixels it draws. So
for such formats (16-bit ones, where 555 leaves the top bit, and 32-bit ones
with other masks) OTW now compares each encoded pixel with the one in the
program's memory and keeps the program's when both decode to the same
colour:

```mermaid
flowchart LR
    A[old pixel in the section] --> D1[decode]
    B[surface pixel after drawing] --> E[encode] --> N[new pixel]
    N --> D2[decode]
    D1 --> C{same colour?}
    D2 --> C
    C -- yes --> K[keep the old pixel's bits]
    C -- no --> W[write the new pixel]
```

A pixel drawn in the very colour it already had keeps its old low bits
too; Windows would write zeros there. That is the one difference left, and
only for formats with more than 8 bits a field.

## Checked

Unit tests pin each rule down: the field conversion (565, 10-bit, a mask
of all 32 bits, a mask with a gap), 565 and 555 sections (pixels drawn,
pixels kept, `GetObject`'s masks), a 10-10-10 section, a V5 header's masks
for `CreateDIBSection` and `StretchDIBits`, what `CreateDIBSection`,
`SetDIBits` and `GetDIBits` refuse, `GetDIBits` writing a section's masks
and laying pixels out by them or by the caller's, and a `.bmp` file with
10-10-10 masks. The GDIBLT test program (`scripts/guests/gdiblt.c`, 64- and
32-bit, run by the headless runner) checks the same on OTW's whole GDI
path: SetPixel and GetPixel on 565, 10-10-10 and V5 sections, GetDIBits'
query and masks, SetDIBits and StretchDIBits of 565 DIBs, and what Windows
refuses.

## What it teaches

A format with a description of its own (masks, a colour table, a header
size) has to be read and written through the same description; doing one
side by convention works until a program picks another convention. And
when an emulator keeps a copy of memory the program can also write, "decode,
draw, encode everything" is only correct if the round trip is lossless for
every value the program can store; where it is not, the pixels the drawing
did not touch have to come back as they were.
