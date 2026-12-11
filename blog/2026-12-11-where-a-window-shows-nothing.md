---
title: "Where a window shows nothing: clicks through a layered window's holes, a picture over its own window, and glass in bands"
date: 2026-12-11
issue: [337, 338]
tags: [user32, graphics, d3d11, gdi]
description: "After #288 OTW drew see-through windows correctly but still treated them as solid for the mouse, copied a DirectComposition picture opaque over the window it sits on, and ignored DWM margins of their own size. Three rules of the DWM, each with a hand-checked unit test."
---

#288 taught OTW's desktop to compose windows the way the DWM does: a
layered window blended at its alpha or with its colour key, a window with a
sheet of DWM glass composed with its pixels' own alpha. Three of the DWM's
rules for those windows were left for later. Each is small, and each is
the kind that a screenshot does not catch.

## 1. The mouse goes through what is not shown

The documentation of layered windows says it in one sentence:

> Hit testing of a layered window is based on the shape and transparency
> of the window. This means that the areas of the window that are
> color-keyed or whose alpha value is zero will let the mouse messages
> through.

And a layered window that is also `WS_EX_TRANSPARENT` lets all of them
through (an overlay that never takes a click). Glass is different: a
popup's transparent glass corner is still the popup's for the mouse.

OTW decides which window is under the pointer in two places. The programs'
own `WindowFromPoint` and input routing go through `user::top_level_at`,
under the program's lock. The desktop answers "which program is the
pointer over, and what pointer does it ask for" between frames from a
`published::View`, taken while it drew the last frame, without the
program's lock (#270). Both had to learn the rule, and neither can afford
to look at the window's pixels on every mouse move: the pixels are in the
GDI state, the hit test only sees the window list.

So the holes are found when the picture changes, not when the mouse moves:

```mermaid
flowchart LR
  A["SetLayeredWindowAttributes<br/>UpdateLayeredWindow"] --> H
  B["EndPaint / ReleaseDC<br/>of a layered window"] --> H
  H["update_holes: one pass over the surface<br/>key colour or alpha 0 → bit set"] --> W["GuestWindow.holes<br/>(Arc of a bitmap)"]
  W --> T["top_level_at<br/>WindowFromPoint, input routing"]
  W --> V["published::View<br/>(the desktop, between frames)"]
```

A window that is not layered, or layered without a key or per-pixel
alpha, costs nothing: `update_holes` returns before it looks at a pixel,
and the bitmap is shared by the view (an `Arc`), not copied each frame.

| layered window | at a key-coloured or alpha-0 pixel | elsewhere |
|---|---|---|
| `LWA_COLORKEY` | through | hit |
| `ULW_ALPHA` with `AC_SRC_ALPHA` | through | hit (even at alpha 1) |
| `LWA_ALPHA` 0 | through | through |
| `WS_EX_LAYERED \| WS_EX_TRANSPARENT` | through | through |
| `WS_EX_TRANSPARENT` alone, or glass | hit | hit |

## 2. A picture with alpha goes over its own window

Firefox's GPU process draws into a DirectComposition visual on a child
window of the browser's window. The DWM composes that visual *over* the
parent's own pixels, the redirection surface GDI draws into. Where the
picture has alpha 0, the parent's drawing shows. That holds in any
window, not only a see-through one.

OTW after #288 blended the picture only in see-through windows; in an
ordinary window it was still copied, and alpha 0 copied is black. Blending
every frame of Firefox's 1280 × 946 main window would cost what #277 is
trying to save, and Firefox's main window is opaque all over anyway. So
the frame says whether it needs it: when the browser process copies the
GPU process's frame into the window's layer, the same loop notes whether
every pixel's alpha is 255.

```mermaid
sequenceDiagram
  participant G as GPU process
  participant B as browser (show_hosted)
  participant D as desktop
  G->>B: frame, premultiplied, with alpha
  B->>B: copy into the layer, AND of all alphas
  alt every alpha 255
    D->>D: copy the surface around the layer, copy the layer (as before)
  else some alpha below 255
    D->>D: copy the whole surface, blend the layer over it
  end
```

## 3. Glass in bands

`DwmExtendFrameIntoClientArea` with margins of their own size, say
`{0, 0, 40, 0}`, extends the frame 40 pixels into the top of the client
area: the trick behind tabs drawn in the title bar. Only that band is
glass; the rest of the client area is opaque as usual. And on Windows 10
a *framed* window's glass shows the frame's colour under it, not the
windows behind: GDI's black in the band becomes the caption's colour.
A frameless popup's glass still shows what is behind it, which is what
Firefox's menus rely on (#288).

So `Look::Glass` now has the client area, an optional inner rectangle that
is not glass, and an optional backdrop colour. With a backdrop, nothing
behind the window shows, and the desktop does not have to put what is
behind it into the frame first (`Look::shows_behind`).

## Pinned without a VM

No program in OTW's test set does any of this today (Firefox's popups use
a full glass sheet, its main window margins of 0, and the trace from
#288 shows no layered windows), so the rules are pinned by unit tests of
OTW alone, with hand-checked pixels:

- `see_through::tests::a_layered_window_s_holes_are_its_key_and_its_transparent_pixels`
  checks the table above.
- `user::tests::the_mouse_goes_through_a_layered_window_where_it_shows_nothing`:
  a layered window over another, with a magenta key. `top_level_at`,
  `WindowFromPoint` and the desktop's view all go to the window behind at
  a magenta pixel, and again after the program paints a second pixel
  magenta and lets its DC go, and everywhere once it is
  `WS_EX_TRANSPARENT`.
- `user::tests::a_translucent_frame_from_another_process_goes_over_its_opaque_window`:
  white GDI under a frame with a transparent pixel, a half-transparent black
  one and opaque green gives white, `0x7F7F7F` and green. A frame that is
  opaque throughout is still copied.
- `user::tests::positive_dwm_margins_make_bands_of_glass` and
  `see_through::tests::dwm_margins_say_where_the_glass_is`: a popup's top
  band shows what is behind, the rest is black.
  `glass_in_a_framed_window_is_over_the_frame_s_colour`: GDI's black on a
  framed window's glass is the caption colour, not the white behind.

## What it teaches

"Transparent" is not one property. The same pixel with alpha 0 is
see-through for the eye and the mouse in a layered window, see-through for
the eye only on glass, and the parent's own drawing under a child's
visual. Each of those is a different question the system asks, in a
different place, at a different time.
