---
title: "Black wizard pictures and \"Browse?\": the three small gaps behind Firefox's setup wizard"
date: 2026-12-01
issue: [81]
tags: [installer, nsis, firefox, oleaut32, gdi, unicode]
description: "Three small gaps behind Firefox's setup wizard: a missing OleLoadPicturePath that blackened its pictures, an ellipsis with no ANSI byte, and PE32+ icons."
---

OTW reimplements the Win32 API so that unmodified Windows programs run on
its own kernel. Firefox's full installer (an NSIS installer) already
installed and uninstalled cleanly, but its wizard looked wrong: the large
picture on the welcome and finish pages and the small one in the page
header were solid black, the folder page's button read "Browse?" instead
of "Browse…", and the desktop shortcut it made showed a generic program
icon instead of Firefox's. Three unrelated causes, none of them where the
symptom pointed.

## The black pictures: not LoadImage after all

NSIS's Modern UI shows these pictures in `SS_BITMAP` static controls. The
classic recipe is `LoadImage(NULL, path, IMAGE_BITMAP, w, h,
LR_LOADFROMFILE)` followed by `STM_SETIMAGE`, and OTW implements both, with
unit tests. So the first guess, "LoadImage from a file is broken", was
wrong, and a trace showed it:

```
LoadImageW(0, "...\modern-wizard.bmp", IMAGE_BITMAP, 191, 314, LR_LOADFROMFILE) = 0x20018
SendMessageW(static, STM_SETIMAGE, IMAGE_BITMAP, 0x20018) = 0
...
CreateCompatibleDC(screen DC)                    = 0x20028
CreateCompatibleBitmap(screen DC, 191, 314)      = 0x2002c
GetObjectW(0x00000000, 24, buf)                  = 0
GetDIBits(dc, 0x00000000, 0, 0, NULL, bmi, 0)    = 0
StretchDIBits(dc, 0, 0, 191, 314, 0, 0, 0, 0, NULL, bmi, 0, SRCCOPY)
SendMessageW(static, STM_SETIMAGE, IMAGE_BITMAP, 0x2002c) = 0x20018
```

The picture was loaded and shown correctly, and then *replaced*. Mozilla's
installer scripts redraw the picture to fit the control at the display's
scale, with a macro called `SetStretchedImageOLE`:

1. `OleLoadPicturePath(path, …, IID_IPicture, &picture)`;
2. `IPicture::get_Handle` for its `HBITMAP`;
3. `GetObject` for its size, `GetDIBits` for its pixels;
4. `StretchDIBits` into a new bitmap the size of the control;
5. `STM_SETIMAGE` with that bitmap.

The NSIS System plugin resolves `oleaut32::OleLoadPicturePath` with
`GetProcAddress` at run time. OTW's OLEAUT32 had no such export, so the
call quietly did nothing, the picture handle stayed 0, and every later step
worked on nothing: `GetObject(0)` and `GetDIBits(0)` failed, `StretchDIBits`
had no bits, and the fresh `CreateCompatibleBitmap` went to the control
still black. The header picture went through the same macro on every page.

```mermaid
sequenceDiagram
    participant M as SetStretchedImageOLE (NSIS System plugin)
    participant OA as OTW's OLEAUT32
    participant G as OTW's GDI
    participant S as SS_BITMAP static
    Note over S: already shows modern-wizard.bmp<br/>(LoadImage + STM_SETIMAGE: correct)
    M->>OA: GetProcAddress(oleaut32, "OleLoadPicturePath")
    OA-->>M: NULL before the fix: the call quietly does nothing
    Note over M: IPicture stays 0, so its HBITMAP is 0
    M->>G: CreateCompatibleBitmap(screen DC, 191, 314)
    G-->>M: 0x2002c, black
    M->>G: GetObject(0)
    G-->>M: 0 (fails)
    M->>G: GetDIBits(dc, 0, ...)
    G-->>M: 0 (fails)
    M->>G: StretchDIBits(... NULL bits ...)
    Note over G: nothing to draw
    M->>S: STM_SETIMAGE(0x2002c)
    S-->>M: old bitmap 0x20018
    Note over S: the correct picture replaced by a black one
```

After the fix the same sequence runs on a real picture:

```mermaid
sequenceDiagram
    participant M as SetStretchedImageOLE
    participant OA as OTW's OLEAUT32
    participant G as OTW's GDI
    participant S as SS_BITMAP static
    M->>OA: OleLoadPicturePath(path, IID_IPicture)
    OA-->>M: IPicture over a decoded BMP or JPEG
    M->>OA: IPicture::get_Handle
    OA-->>M: HBITMAP
    M->>G: GetObject(HBITMAP): its size
    M->>G: GetDIBits: its pixels
    M->>G: StretchDIBits into a bitmap the size of the control
    M->>S: STM_SETIMAGE(new bitmap)
    Note over S: the picture, scaled to the control
```

The fix is a small Rust-backed `IPicture`: `OleLoadPicturePath` decodes a
BMP or JPEG file into a GDI bitmap and hands out an object whose
`get_Handle`, `get_Type` (`PICTYPE_BITMAP`), `get_Width`/`get_Height` (in
HIMETRIC, 0.01 mm: 2540/96 per pixel at 96 DPI) and `Release` (which frees
the bitmap it owns) work. The unit test replays Mozilla's sequence:
load, `GetObject`, `GetDIBits` with a NULL buffer to fill the header, again
for the pixels, `StretchDIBits` into a 4x2 bitmap, and checks the pixels.

The lesson: when a picture is black, check whether it was ever *drawn*
black, or drawn right and replaced. An API trace with results
(`OTW_TRACE_API` + `OTW_TRACE_RESULTS`) and a search for the handle that
ended up in the control found the real path in one run.

## "Browse?": a code page with a hole where the ellipsis was

On Windows 9x, Microsoft's Layer for Unicode turned W calls into A calls,
and OTW does the same: W functions convert their strings to the ANSI code
page and call the A function. That code page is Windows-1252, where U+2026
(…) is byte 0x85. But OTW had already given 0x80–0x8B to symbols programs
use as button labels (▼ ▲ ✕ ➕ …), which its built-in bitmap font draws at
those byte positions, so U+2026 had no byte and became `?`.

Windows-1252 leaves five bytes undefined (0x81, 0x8D, 0x8F, 0x90, 0x9D).
The ellipsis now lives at 0x8D, in both directions of the conversion, and
every face of the built-in font gets a glyph there made of three of its
own full stops, so it matches the face's weight and size. TrueType text
goes through the same conversion back to U+2026 and draws the font's own
ellipsis.

```mermaid
flowchart LR
    W["W call: 'Browse' + U+2026"] --> C{"to the ANSI code page"}
    C -- "before: 0x85 taken by OTW's symbols,<br/>no byte for U+2026" --> Q["'?': Browse?"]
    C -- "after: 0x8D, undefined in Windows-1252" --> B["0x8D"]
    B --> F1["built-in bitmap font:<br/>three of the face's own full stops"]
    B --> F2["TrueType: back to U+2026,<br/>the font's own ellipsis"]
```

## The shortcut icon: PE32+ and a forgotten IconLocation

The desktop drew a shortcut with its target's icon, read from the
program's `RT_GROUP_ICON`/`RT_ICON` resources. That reader checked the
optional header's magic for `0x10B` (PE32) and gave up on anything else,
and `firefox.exe` is a 64-bit program (`0x20B`, PE32+, whose data
directories start 16 bytes later). It now goes through the resource
reader the kernel already used for manifests, which handles both.

Shortcuts also lost their `IconLocation`: `IShellLink::SetIconLocation`
was accepted and dropped, and the `.lnk` writer never wrote the
`HasIconLocation` string or the header's icon index. Both are kept now, and
the desktop draws the icon the location names (the n-th icon group of that
file, or with a negative index the group with that resource id, as
`ExtractIcon` counts), falling back to the target's.

## A bonus: KUSER_SHARED_DATA in the test runner

Driving the wizard headlessly (OTW's Unicorn-based runner, with scripted
clicks and screenshots) crashed one page later, reading `0x7FFE002E`.
That is `KUSER_SHARED_DATA`, the page of system facts at `0x7FFE0000` every
Windows process can read. The bare-metal kernel maps it; the test runner
did not. It does now, so headless runs see the same memory as real ones.

## What it teaches

- A symptom in one API (a black `SS_BITMAP`) can come from a missing
  function in a completely different DLL that a script resolves at run
  time: nothing fails loudly, a handle just stays 0.
- A code page shared with private symbols has to leave room for the
  characters real programs use; the undefined bytes of Windows-1252 are
  a good place for them.
- Anything that parses PE headers by hand should handle PE32+ from day one.
