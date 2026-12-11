---
title: "Black is see-through on glass: Firefox's popup corners, the alpha nobody kept, and a desktop that blends only where asked"
date: 2026-12-11
issue: [288]
tags: [firefox, graphics, d3d11, user32, gdi, performance]
description: "Firefox's menus and panels came with black corners and a black frame where Windows shows what is behind them. The pixels were transparent all along: a DirectComposition picture with alpha 0, over a popup painted black on a sheet of DWM glass. OTW dropped the alpha on the way to the window and copied every window opaque."
---

After #266, Firefox's popups (the ≡ app menu, the "Update available"
panel, the arrow panels) showed their contents under OTW. But each came
in a black box:

> Screenshot (VM, 1920 × 1080, before): the app menu open under the ≡
> button. Its items are there, but the menu sits in a black rectangle: a
> band about 10 pixels wide on its left and along its top, and the
> rounded corners filled black, where on Windows the page behind the
> menu shows, darkened a little by the menu's shadow.

On Windows those pixels are transparent. On OTW they were black. Not a
wrong colour, but a lost channel.

## Which path a popup takes

Windows has three ways for a window to show what is behind it, and
programs use all of them:

| asked with | what is see-through |
|---|---|
| `WS_EX_LAYERED` + `SetLayeredWindowAttributes(LWA_ALPHA)` | the whole window, at one alpha |
| `WS_EX_LAYERED` + `SetLayeredWindowAttributes(LWA_COLORKEY)` | every pixel of one colour |
| `WS_EX_LAYERED` + `UpdateLayeredWindow(ULW_ALPHA, AC_SRC_ALPHA)` | per pixel: a premultiplied 32-bit picture |
| `DwmExtendFrameIntoClientArea` with margins of −1 | per pixel: the client area becomes a "sheet of glass", composed with the alpha of its own pixels |

Older Firefox made transparent popups `WS_EX_LAYERED` and pushed each
frame with `UpdateLayeredWindow`. Firefox today does not. A trace of
every one of these calls on the VM (`OTW_TRACE_EMBED`), from start-up to
the app menu open, has six lines (class, style, extended style):

```
DwmExtendFrameIntoClientArea 0x101004 margins [0, 0, 0, 0]     MozillaDialogClass   2880080  100
DwmExtendFrameIntoClientArea 0x101008 margins [0, 0, 0, 0]     MozillaWindowClass   2cf0000  100
DwmExtendFrameIntoClientArea 0x101008 margins [0, 0, 0, 0]     MozillaWindowClass   2cf0000  100
DwmExtendFrameIntoClientArea 0x10100e margins [-1, -1, -1, -1] MozillaDropShadowWindowClass 82000000 88
DwmExtendFrameIntoClientArea 0x101010 margins [-1, -1, -1, -1] MozillaDropShadowWindowClass 82000000 88
DwmExtendFrameIntoClientArea 0x101012 margins [-1, -1, -1, -1] MozillaDropShadowWindowClass 82000000 80
```

There are no `SetLayeredWindowAttributes` or `UpdateLayeredWindow` calls,
and no popup is `WS_EX_LAYERED` (`0x88` is `WS_EX_TOPMOST |
WS_EX_TOOLWINDOW`). The main window asks for no glass (margins 0); every
popup (`WS_POPUP | WS_CLIPCHILDREN`) asks for a full sheet. `nsWindow::UpdateOpaqueRegionInternal` does this for every window in
`TransparencyMode::Transparent`: with no opaque region, margins of
`{-1, -1, -1, -1}`. Then:

1. the popup's `WM_PAINT` fills the client area **black** with GDI
   (`ComputeAndClearTranslucentRegion`). GDI writes alpha 0, and on glass
   a pixel is composed premultiplied with its own alpha: black with alpha
   0 adds nothing to what is behind. Black *is* transparent there;
2. the GPU process's WebRender draws the panel into a
   `DXGI_ALPHA_MODE_PREMULTIPLIED` swap chain, shown through
   DirectComposition on the compositor window, a child of the popup. The
   rounded corners and the margin for the shadow have alpha 0, the shadow
   a little alpha, the menu itself 255;
3. the DWM composes the child's visual over the popup, and the popup over
   whatever is behind it.

```mermaid
flowchart LR
  subgraph GPU["GPU process"]
    WR["WebRender: premultiplied swap chain<br/>corners a=0, shadow a=0x10..0x40, menu a=255"]
    DC["DirectComposition visual tree<br/>(dcomp::compose)"]
  end
  subgraph Browser["browser process"]
    P["popup: WS_POPUP, glass sheet<br/>WM_PAINT: FillRect black (a=0)"]
  end
  D["desktop: what is behind<br/>(the page, other windows)"]
  WR --> DC -->|"frame for the child<br/>of the popup (embed)"| P
  P -->|"composed over"| D
```

## Where the alpha went

OTW had every piece but the channel. `dcomp::compose` blended the visual
tree correctly and produced ARGB, with alpha 0 where nothing was. Then:

- the composed picture was masked to `0x00RRGGBB` before it left the
  GPU process (`p & 0xFF_FFFF`);
- the browser kept it as the popup's *layer* (#266) without alpha;
- the popup's surface, like every window surface, had no alpha byte, so
  the black `FillRect` was just black;
- the desktop copied every window's surface into the frame, then copied
  its layer over it.

Alpha 0 masked to RGB is black; black copied opaque is black.

## The fix: keep the alpha, blend only where asked

**The channel survives.** A DirectComposition target's picture now goes
out premultiplied with its alpha (`embed::Frame::alpha`, `GlLayer::alpha`).
Pictures that never had a meaningful alpha (a swap chain for a window,
OpenGL's `SwapBuffers`) are marked so and stay as they were.

**Windows say how they are composed.** A window keeps what
`SetLayeredWindowAttributes`/`UpdateLayeredWindow` asked (in effect while
it is `WS_EX_LAYERED`) and whether `DwmExtendFrameIntoClientArea` made its
client area glass. A glass window's surface, and a layered window's whose
picture has per-pixel alpha, keep an alpha byte, which is the redirection
surface the DWM has. OTW's GDI already worked on 32-bit pixels with alpha
for DIB sections (#264): a brush has alpha 0, so the popup's black fill
writes `0x00000000`, exactly what Windows' GDI writes there, and
`UpdateLayeredWindow`'s `BitBlt` from a 32-bit DIB section copies the
picture's alpha along.

**The pixel arithmetic** is the DWM's:

| window | pixel `s` over what is behind `d` |
|---|---|
| layered, `LWA_ALPHA` α | `(s·α + d·(255−α)) / 255` a channel |
| layered, colour key | `d` where `s` is the key |
| layered, per-pixel (`ULW_ALPHA`, constant α) | `s·α/255 + d·(255 − a·α/255)/255` |
| glass (client area only) | `s + d·(255−a)/255`, at most 255 |
| its DirectComposition layer | the same premultiplied *over*, on top |

The glass row is why "black is see-through": GDI's black is `s = 0, a = 0`,
so the result is `d`. A grey GDI pixel on glass is *added* to what is
behind it. That is Windows' behaviour too (the famous unreadable black
text on Vista's glass), and OTW does the same rather than guess.

**The desktop blends only see-through windows.** Most windows are still
copied, rows at a time, as before (#277 is about making that copy cheaper,
not dearer). The desktop draws windows back to front, and two things it
used to leave for the end must be in the frame before a see-through window
can go over them: the background where no window is, and the GL layers of
the windows below (drawn after all windows, outside each program's lock,
#219). When the window about to be composed is see-through, the desktop
draws those first, for that window's rectangle only:

```mermaid
sequenceDiagram
  participant D as desktop draw()
  participant B as browser (lock held)
  D->>B: main window: opaque, copy surface rows
  Note over D: its layer (the page) kept for later
  D->>B: popup: see-through?
  B-->>D: yes (glass)
  D->>D: draw the kept layers now (the page)
  D->>D: background under the popup, where no window is yet
  D->>B: blend popup surface (black, a=0: nothing changes)
  D->>B: blend popup layer over it (menu, shadow, corners)
  D->>D: remaining layers and background at the end, as before
```

A popup of a few hundred pixels a side costs a few hundred thousand
multiply-adds a frame; the 1920 × 1080 main window behind it is still a
row copy.

## On the VM

The same Firefox, profile and page (a WebGL cube behind Firefox's "what's
new" card), the ≡ menu clicked two minutes after start, on the VM at
1920 × 1080: once built from the commit before the fix, once with it.

| pixel (screen) | what is behind | before | after |
|---|---|---|---|
| (1004, 81), the menu's top-left corner | the toolbar | `000000` | `fdf8fa` |
| (1100, 82), the shadow margin over the toolbar | the toolbar | `000000` | `f2e9e9` (toolbar, a little darker) |
| (1286, 84), the top-right corner | the toolbar | `000000` | `fef4f0` |
| (1005, 300), the margin left of the menu | the page's card | `000000` | `f4f4f4` |
| (1009, 300), the menu itself | | `ffffff` | `ffffff` |

> Screenshot (before, 129 s): the menu's items are right, but the menu
> sits in a black rectangle from (1003, 80) to (1288, 754): a black band
> over the toolbar along its top, a black strip down its left side over
> the page, black where its corners are rounded.
>
> Screenshot (after, 128 s): the same menu with rounded corners; the
> toolbar and the ≡ button go on above its top edge, the page's card shows
> up to its left edge, and the band where the shadow is drawn is the
> toolbar a shade darker.

In the screenshots 5 s after the click, the menu was all black in the run
before the fix (every pixel sampled `000000`), and already drawn in the
run with it.

## Pinned without a VM

Everything the VM showed is now a unit test of OTW code alone:

- `see_through::tests`: the arithmetic of each row of the table above
  with hand-checked numbers (white at α 128 over black is `0x808080`; a
  shadow at `a = 0x40` over `0x2060A0` is `0x184878`; GDI's `0x010203` on
  glass over `0x102030` is `0x112233`); glass only inside the client area;
  which calls make a window see-through and which (no `WS_EX_LAYERED`,
  `ULW_OPAQUE`, alpha 255 without a key) do not.
- `a_glass_popup_shows_what_is_behind_its_transparent_corners`: Firefox's
  path end to end inside OTW. `DwmExtendFrameIntoClientArea(-1)`, a black
  `FillRect`, another process's premultiplied frame for a child of the
  popup; composed over the page, the corner is the page, the shadow is
  the page darkened, the menu is the menu. Margins of 0 make it opaque
  again (and the corner black, as before the fix).
- `what_is_behind_a_see_through_window_goes_in_before_it`: the desktop's
  order (`gdi::put_behind`, which the kernel's desktop calls): a window's
  deferred GL layer and the background go into the frame before a glass
  popup over them is blended, and the layer is not drawn a second time.
- `layered_windows_blend_at_their_alpha_key_and_per_pixel_alpha`:
  `SetLayeredWindowAttributes` (alpha and key, read back with
  `GetLayeredWindowAttributes`) and `UpdateLayeredWindow` from a 32-bit
  DIB section with per-pixel alpha, then `ULW_OPAQUE`.

## What it teaches

A transparent pixel has to survive every hop to the screen, and any one
hop that drops the channel turns it black. Here there were four (the
compositor's output, the cross-process frame, the window surface and the
desktop copy), and each was "correct" for opaque windows, which is why
nothing looked wrong until a program asked Windows to see through.
