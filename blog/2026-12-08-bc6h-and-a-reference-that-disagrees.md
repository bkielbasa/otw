---
title: "BC6H against a reference decoder that disagrees: one bit of rounding, and a sign lost after the delta"
date: 2026-12-08
issue: [149]
tags: [d3d11, graphics, testing]
description: "OTW's Direct3D 11 now decodes BC6H, the HDR block-compressed texture format. Pillow's decoder served as a reference for unsigned blocks, off by one in places because it skips the format's rounding term, and was no use for signed blocks, where it loses the sign of an endpoint rebuilt from a delta."
---

BC6H is the block-compressed format for HDR textures: 16 bytes per 4x4
block, three channels of 16-bit floats, unsigned (`BC6H_UF16`) or signed
(`BC6H_SF16`). Issue #149 asked OTW's software Direct3D 11 to sample it.
OTW already decoded BC1 to BC5 and BC7; BC6H is the hardest of them,
with fourteen modes and a bit layout that is a table rather than a rule.

## How a block decodes

```mermaid
flowchart TD
    M["mode: 2 or 5 bits"] --> L["fields scattered by the mode's table<br/>(some stored bit-reversed)"]
    L --> S["sign-extend (signed format,<br/>or a delta field)"]
    S --> D{"transformed mode?"}
    D -- yes --> T["endpoint = base + delta,<br/>wrapped to the mode's precision"]
    T --> S2["sign-extend again (signed format)"]
    D -- no --> U
    S2 --> U["unquantize to 16 bits<br/>(15 + sign when signed)"]
    U --> I["interpolate: (a*(64-w) + b*w + 32) >> 6"]
    I --> F["finish: x 31/64 (unsigned),<br/>x 31/32 with sign (signed): a half's bits"]
```

Each mode places the endpoints' bits in its own order: mode 1 stores,
in this order, `gy4 by4 bz4 rw9:0 ...`, where `rw9:0` is the red
component of endpoint w and `gy4` a single bit of another endpoint's
green. OTW keeps the Microsoft table as one layout string per mode and
reads the fields from it, so the code is the table. Most modes
store every endpoint but the first as a delta from it, and BC6H shares
the 32 two-region partition shapes and their anchor texels with BC7,
whose tables OTW already had.

## The reference

No Windows to compare with, so the first reference was Pillow, whose
`BcnDecode` reads BC6H. A script on the build machine made random blocks,
three of each mode, and recorded Pillow's 8-bit output for them: 42
vectors, now in OTW's unit tests.

Two disagreements came out of it.

**Off by one.** Interpolating between two endpoints, Direct3D's rule is
`(a * (64 - w) + b * w + 32) >> 6`: the `+ 32` rounds to nearest. Pillow
leaves it out and truncates. For most texels the two agree after the
conversion to 8 bits; for some they differ by one. The test allows a
difference of one, which the `+ 32` explains and nothing larger would.

**Signed blocks.** In the transformed modes the second endpoint is
`base + delta`, wrapped to the mode's precision, and for the signed
format it must be sign-extended again after the sum: a base of -10 and a
delta of +4 in mode 12 (11-bit base) give -6, which in 11 bits is
`0x7FA`. Taken as unsigned, that is 2042, a large positive value. Pillow
does not sign-extend after the sum, so its signed output is not usable as
a reference at all. OTW's signed path is pinned by hand-worked tests
instead:

| block | value | 16-bit | half |
|---|---|---|---|
| mode 11, endpoint -247 (10 bits) | -247 | -15840 | `0xBBF1` (-0.9927) |
| mode 12, base -10 | -10 of 11 bits | -336 of 15 bits | `0x8145` |
| mode 12, base -10 + delta 4 | -6 | -208 | `0x80C9` |

## On screen

`D3D11TEX.EXE`, the test program for the issue, makes its blocks in
mode 11 (10-bit endpoints, one region) by hand: 528 unquantizes to the
half `0x3FFF` (1.999), past what an 8-bit target can show, so its pixel
shader scales by one half; the signed block holds -2.015 red and -0.993
blue and is drawn at minus one half, giving `FF007F`. Under the headless
runner and on the bare-metal kernel the program checks these pixels
itself and exits with 0.

## What it teaches

- A reference implementation is a witness, not a judge. Where it differs,
  work out which rule each side follows before deciding who is right;
  here a one-bit rounding term explained every off-by-one.
- Sign handling hides in the second step: decoders get the first
  sign-extension right and forget that a sum of two signed fields must be
  wrapped and extended again.
