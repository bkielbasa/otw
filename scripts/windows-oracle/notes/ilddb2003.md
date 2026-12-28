---
program: ilddb2003.c
issues: [2003]
prints: "(#2003) What image lists of ILC_COLORDDB, ILC_COLOR32, ILC_COLOR24 and ILC_COLOR keep and draw of a bitmap only part of which has alpha (a glyph drawn from a 32-bit list beside columns filled by GDI, alpha 0), a bitmap compatible with the screen and a DIB section, by ImageList_Add and ImageList_AddMasked, with comctl32 5 and 6."
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/ilddb2003v6-windows.txt
---

# ilddb2003: `ilddb2003.c`

`cl /nologo /W3 ilddb2003.c comctl32.lib gdi32.lib user32.lib` for x64,
plain (comctl32 5) and with `/DIL_V6` (a common controls 6 manifest),
workflow `ilddb2003.yml`, Server 2025 and Server 2022 in a matrix, from the
throwaway branch `ci-2003`.

Lazarus's TBitBtn paints a button's glyph and caption into one bitmap
compatible with the screen, adds it by ImageList_AddMasked (the key is the
button's face) to an ILC_COLORDDB | ILC_MASK list and hands that to the
button with BCM_SETIMAGELIST.

## Runs

- 52373661551 (2026-12-28): Server 2025 and 2022 printed the same.

## What it showed (comctl32 6)

- ILC_COLORDDB copies the bitmap, a 32-bit one's top byte with it, and
  never blends by it: GDI's black at alpha 0 beside a glyph with alpha is
  drawn black, a pixel of alpha 0x80 whole. With ILC_MASK the pixels of
  the key's colour are see-through.
- ILC_COLOR32 goes by the alpha as soon as any is set (GDI's pixels are
  gone), ILC_COLOR24 and ILC_COLOR blend over white (GDI's pixels are
  white): il2105's rules, also for a bitmap that is no DIB section.
- A bitmap with no alpha set is copied by all of them.
- The key is compared with the whole pixel: 0x01F0F0F0 is not the key
  0xF0F0F0. OTW compares the colours alone.
- It makes no difference whether the bitmap is a DIB section.
- comctl32 5's ILC_COLOR32 list copies the alpha out with ILD_TRANSPARENT
  too (the sources with the glyph are others there).
