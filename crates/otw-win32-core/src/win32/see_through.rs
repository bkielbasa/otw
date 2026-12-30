//! Windows that show what is behind them (#288).
//!
//! On Windows the DWM composes every top-level window over the ones behind
//! it, and a window can ask to be partly see-through in three ways:
//!
//! - `WS_EX_LAYERED` with `SetLayeredWindowAttributes`: the whole window at
//!   one alpha (`LWA_ALPHA`), and/or one colour not shown (`LWA_COLORKEY`);
//! - `WS_EX_LAYERED` with `UpdateLayeredWindow`: a picture with an alpha per
//!   pixel, premultiplied (`ULW_ALPHA` with `AC_SRC_ALPHA`), times a constant
//!   alpha, and/or a colour key (`ULW_COLORKEY`);
//! - `DwmExtendFrameIntoClientArea` with negative margins, a "sheet of glass"
//!   over the whole client area: its pixels are composed premultiplied with
//!   the alpha they have. GDI writes alpha 0, so what GDI paints black is
//!   see-through, and a DirectComposition child (Firefox's GPU process's
//!   compositor window, a premultiplied swap chain) is composed over it with
//!   its own alpha. Firefox's popups (menus, panels) are such windows: black
//!   under a WebRender picture whose rounded corners and shadow margin have
//!   alpha 0. `DwmEnableBlurBehindWindow` does the same to the whole window
//!   (Qt Quick's popups, #3020).
//!
//! OTW composes opaque windows by copying them (`gdi::compose_window`); only
//! windows that ask for it are blended here, over what the desktop (or a
//! screenshot) already drew behind them. Their surfaces keep an alpha byte
//! (`Surface::alpha`) where it matters: a glass window's, and a layered
//! window's whose picture has an alpha per pixel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::{Rect, Region, Surface};
use crate::win32::GuestWindow;

/// WS_EX_LAYERED.
pub const WS_EX_LAYERED: u32 = 0x0008_0000;
/// WS_EX_TRANSPARENT: a layered window with it lets all mouse input
/// through.
pub const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
/// SetLayeredWindowAttributes' flags.
pub const LWA_COLORKEY: u32 = 1;
pub const LWA_ALPHA: u32 = 2;
/// UpdateLayeredWindow's flags.
pub const ULW_COLORKEY: u32 = 1;
pub const ULW_ALPHA: u32 = 2;
pub const ULW_OPAQUE: u32 = 4;
/// BLENDFUNCTION's AlphaFormat: the source has an alpha per pixel.
pub const AC_SRC_ALPHA: u8 = 1;

/// What SetLayeredWindowAttributes or UpdateLayeredWindow last asked of a
/// layered window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layering {
    /// The whole window's alpha (LWA_ALPHA's, or ULW_ALPHA's
    /// SourceConstantAlpha): 255 opaque.
    pub alpha: u8,
    /// A colour (0xRRGGBB) not shown: LWA_COLORKEY / ULW_COLORKEY.
    pub key: Option<u32>,
    /// The picture has an alpha per pixel, premultiplied (ULW_ALPHA with
    /// AC_SRC_ALPHA): kept in the window surface's alpha byte.
    pub per_pixel: bool,
    /// The flags as given (for GetLayeredWindowAttributes: LWA_*; 0 for
    /// UpdateLayeredWindow).
    pub flags: u32,
}

impl Layering {
    /// SetLayeredWindowAttributes(key as a COLORREF, alpha, LWA_* flags).
    pub fn attributes(key: u32, alpha: u8, flags: u32) -> Self {
        Self {
            alpha: if flags & LWA_ALPHA != 0 { alpha } else { 255 },
            key: (flags & LWA_COLORKEY != 0).then(|| crate::win32::gfx::colorref_to_rgb(key & 0xFF_FFFF)),
            per_pixel: false,
            flags,
        }
    }

    /// UpdateLayeredWindow(key as a COLORREF, BLENDFUNCTION's
    /// SourceConstantAlpha and AlphaFormat, ULW_* flags).
    pub fn picture(key: u32, constant: u8, format: u8, flags: u32) -> Self {
        if flags & ULW_OPAQUE != 0 {
            return Self { alpha: 255, key: None, per_pixel: false, flags: 0 };
        }
        let alpha = flags & ULW_ALPHA != 0;
        Self {
            alpha: if alpha { constant } else { 255 },
            key: (flags & ULW_COLORKEY != 0).then(|| crate::win32::gfx::colorref_to_rgb(key & 0xFF_FFFF)),
            per_pixel: alpha && format & AC_SRC_ALPHA != 0,
            flags: 0,
        }
    }

    /// Whether it changes anything (else the window is shown opaque).
    fn shows_through(&self) -> bool {
        self.alpha != 255 || self.key.is_some() || self.per_pixel
    }
}

/// What GetLayeredWindowAttributes answers of a window with WS_EX_LAYERED
/// (#2393: Windows Server 2025 and 2022, msg2392.c `layered`, run
/// 52407766471). The colour key and the alpha are kept until others are
/// set: a SetLayeredWindowAttributes without LWA_COLORKEY leaves the key,
/// one without LWA_ALPHA the alpha, and a picture leaves both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attributes {
    /// The COLORREF as given, its top byte too.
    pub key: u32,
    pub alpha: u8,
    /// The LWA_* flags last given. None: the window has no attributes,
    /// never given any or given a picture since (UpdateLayeredWindow).
    pub flags: Option<u32>,
}

impl Attributes {
    /// SetLayeredWindowAttributes(key, alpha, LWA_* flags).
    pub fn set(&mut self, key: u32, alpha: u8, flags: u32) {
        if flags & LWA_COLORKEY != 0 {
            self.key = key;
        }
        if flags & LWA_ALPHA != 0 {
            self.alpha = alpha;
        }
        self.flags = Some(flags);
    }

    /// WS_EX_LAYERED cleared: opaque when it is set again.
    pub fn style_cleared(&mut self) {
        (self.alpha, self.flags) = (255, Some(LWA_ALPHA));
    }

    /// WS_EX_LAYERED set on a window `shown` or hidden: no flags on one
    /// that never had the style, nothing on a hidden one.
    pub fn style_set(&mut self, shown: bool) {
        if !shown {
            self.flags = None;
        } else if self.flags.is_none() {
            self.flags = Some(0);
        }
    }
}

/// How a top-level window is composed over what is behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Copied: nothing behind it shows (most windows).
    Opaque,
    /// A layered window (`WS_EX_LAYERED`) as its `Layering` says.
    Layered(Layering),
    /// DWM glass in the client area (`client`, in the window's
    /// coordinates), all of it or (positive margins) the bands around
    /// `inner`: its pixels premultiplied with their own alpha (0 where GDI
    /// drew) over what is behind the window, or for a window with a frame
    /// over the frame's colour (`backdrop`: Windows 10 draws the caption
    /// there, nothing behind shows, #338); the rest opaque.
    Glass { client: Rect, inner: Option<Rect>, backdrop: Option<u32> },
}

impl Look {
    pub fn is_opaque(&self) -> bool {
        matches!(self, Look::Opaque)
    }

    /// Whether what is behind the window shows through it: the desktop
    /// then puts it in first (`gdi::put_behind`).
    pub fn shows_behind(&self) -> bool {
        !matches!(self, Look::Opaque | Look::Glass { backdrop: Some(_), .. })
    }
}

/// DwmExtendFrameIntoClientArea's MARGINS, as the window keeps them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glass {
    /// Negative margins: a sheet of glass over the whole client area.
    Sheet,
    /// Positive margins: glass in bands this wide along the client
    /// area's edges.
    Margins { left: i32, right: i32, top: i32, bottom: i32 },
}

impl Glass {
    /// From MARGINS (cxLeftWidth, cxRightWidth, cyTopHeight,
    /// cyBottomHeight): None for all 0, no glass.
    pub fn from_margins(m: [i32; 4]) -> Option<Self> {
        if m.iter().any(|&v| v < 0) {
            Some(Glass::Sheet)
        } else if m.iter().all(|&v| v == 0) {
            None
        } else {
            Some(Glass::Margins { left: m[0], right: m[1], top: m[2], bottom: m[3] })
        }
    }
}

/// Whether a window has a frame the DWM draws (a caption or a sizing
/// border): its glass is composed over the frame's colour.
fn framed(window: &GuestWindow) -> bool {
    window.style & (crate::win32::user::WS_CAPTION | crate::win32::user::WS_THICKFRAME) != 0
}

/// A window made with WS_EX_LAYERED, or given the style while hidden,
/// before its first SetLayeredWindowAttributes or UpdateLayeredWindow:
/// nothing of it is on the screen, shown, erased and drawn in or not,
/// though the mouse finds it (#2120, scripts/windows-oracle/pop2120.c on
/// Windows Server 2025 and 2022). A WPF menu's popup is shown so (made
/// with the style, which WPF clears and sets again before it shows the
/// window), and gets its picture later.
pub const NOT_YET: Layering = Layering { alpha: 0, key: None, per_pixel: false, flags: 0 };

/// What a window is asked with as WS_EX_LAYERED is set on it while it
/// shows (SetWindowLong), and what is left of a look as the style is
/// cleared: it stays on the screen as it shows, also with the style set
/// again (pop2120.c, `style-later` and `picture-then-style`).
pub const AS_IT_WAS: Layering = Layering { alpha: 255, key: None, per_pixel: false, flags: 0 };

/// How `window` is composed.
pub fn look(window: &GuestWindow) -> Look {
    if window.ex_style & WS_EX_LAYERED != 0 {
        match window.layering {
            None => return Look::Layered(NOT_YET),
            Some(layering) if layering.shows_through() => return Look::Layered(layering),
            Some(_) => {}
        }
    }
    if let Some(glass) = if window.blur_behind { Some(Glass::Sheet) } else { window.glass } {
        let (l, t, r, b) = crate::win32::user::nc_insets(window);
        let client = Rect::new(l, t, (window.width - r).max(l), (window.height - b).max(t));
        let inner = match glass {
            Glass::Sheet => None,
            Glass::Margins { left, right, top, bottom } => Some(Rect::new(client.left + left, client.top + top, client.right - right, client.bottom - bottom)),
        };
        let backdrop = framed(window).then(|| crate::win32::theme::caption(true));
        return Look::Glass { client, inner, backdrop };
    }
    Look::Opaque
}

/// DwmEnableBlurBehindWindow switched on or off for top-level window
/// `hwnd`. On, the whole window is composed with its pixels' alpha,
/// whatever blur region was given (GDI's have none: added to what is
/// behind); off, it is opaque again. Qt and GLFW make a window
/// see-through so, with an empty region (#3020, `dcomp3020.c` on Windows
/// Server 2025 and 2022). Windows also blurs and dims what is behind the
/// region; OTW does not.
pub fn blur_behind(shared: &mut crate::win32::SharedState, hwnd: u32, enable: bool) {
    let Some(window) = shared.gui.window_mut(hwnd) else { return };
    if window.blur_behind == enable {
        return;
    }
    window.blur_behind = enable;
    crate::win32::user::sync_surface_alpha(shared, hwnd);
    shared.gui.mark_dirty();
}

/// Whether `window`'s surface keeps an alpha byte: a glass window's, or a
/// layered window's whose picture has an alpha per pixel.
pub fn wants_alpha(window: &GuestWindow) -> bool {
    match look(window) {
        Look::Glass { .. } => true,
        Look::Layered(layering) => layering.per_pixel,
        Look::Opaque => false,
    }
}

/// Make `surface` keep an alpha byte (`alpha`) or not; a surface that
/// stops keeping it has its pixels' top byte cleared, as window surfaces
/// have it. Returns whether it changed.
pub fn set_surface_alpha(surface: &mut Surface, alpha: bool) -> bool {
    if surface.alpha == alpha || surface.is_mono() {
        return false;
    }
    surface.alpha = alpha;
    if !alpha {
        for p in &mut surface.pixels {
            *p &= 0xFF_FFFF;
        }
    }
    true
}

/// The pixels of a layered window's picture the mouse goes through
/// (#337): those of its colour key, and those with alpha 0 in a picture
/// with an alpha per pixel. "Hit testing of a layered window is based on
/// the shape and transparency of the window": a click there goes to the
/// window behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holes {
    width: i32,
    height: i32,
    bits: Vec<u64>,
}

impl Holes {
    /// Whether (x, y), in the window's coordinates, is a hole.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return false;
        }
        let at = (y * self.width + x) as usize;
        self.bits[at / 64] & (1 << (at % 64)) != 0
    }
}

/// The holes `layering` makes in `surface` (a layered window's): None
/// when it makes none (no key, no alpha per pixel, or none of its pixels
/// is see-through).
pub fn holes_of(layering: &Layering, surface: &Surface) -> Option<Holes> {
    if layering.key.is_none() && !(layering.per_pixel && surface.alpha) {
        return None;
    }
    let mut bits = vec![0u64; surface.pixels.len().div_ceil(64)];
    let mut any = false;
    for (at, &p) in surface.pixels.iter().enumerate() {
        let hole = layering.key == Some(p & 0xFF_FFFF) || (layering.per_pixel && surface.alpha && p >> 24 == 0);
        if hole {
            bits[at / 64] |= 1 << (at % 64);
            any = true;
        }
    }
    any.then_some(Holes { width: surface.width, height: surface.height, bits })
}

/// Whether the mouse goes through top-level window `window` at (x, y), in
/// its coordinates (#337): a layered window that is WS_EX_TRANSPARENT,
/// has an alpha of 0, or has a hole there (its key colour, or alpha 0 per
/// pixel). Other windows (glass included) are hit everywhere.
pub fn lets_mouse_through(window: &GuestWindow, x: i32, y: i32) -> bool {
    mouse_through(window).at(x, y)
}

/// Where the mouse goes through a top-level window (#337), as kept by
/// the desktop's view of a program between frames (`published::View`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Through {
    /// Nowhere: it is hit everywhere (most windows).
    Nowhere,
    /// Everywhere (WS_EX_LAYERED | WS_EX_TRANSPARENT, or alpha 0).
    Everywhere,
    /// At its holes.
    Holes(std::sync::Arc<Holes>),
}

impl Through {
    pub fn at(&self, x: i32, y: i32) -> bool {
        match self {
            Through::Nowhere => false,
            Through::Everywhere => true,
            Through::Holes(holes) => holes.contains(x, y),
        }
    }
}

/// Where the mouse goes through `window`.
pub fn mouse_through(window: &GuestWindow) -> Through {
    if window.ex_style & WS_EX_LAYERED == 0 {
        return Through::Nowhere;
    }
    if window.ex_style & WS_EX_TRANSPARENT != 0 {
        return Through::Everywhere;
    }
    match (window.layering, &window.holes) {
        (Some(layering), _) if layering.alpha == 0 => Through::Everywhere,
        (Some(_), Some(holes)) => Through::Holes(holes.clone()),
        _ => Through::Nowhere,
    }
}

/// Find the holes of window `hwnd`'s top-level window again from its
/// surface (#337): after UpdateLayeredWindow or SetLayeredWindowAttributes,
/// and after the program painted it (EndPaint, ReleaseDC). Costs a pass
/// over the surface only for a layered window with a key or an alpha per
/// pixel.
pub fn update_holes(shared: &mut crate::win32::SharedState, hwnd: u32) {
    let Some(top) = shared.gui.top_level_for(hwnd) else { return };
    let Some(window) = shared.gui.window(top) else { return };
    let holes = match (window.ex_style & WS_EX_LAYERED != 0, window.layering, shared.gdi.surfaces.get(&top)) {
        (true, Some(layering), Some(surface)) => holes_of(&layering, surface).map(std::sync::Arc::new),
        _ => None,
    };
    if let Some(window) = shared.gui.window_mut(top) {
        if window.holes.is_some() || holes.is_some() {
            window.holes = holes;
        }
    }
}

/// `(s * a + d * (255 - a)) / 255` a channel, rounded: a pixel `src` at
/// constant alpha `a` over `dst` (LWA_ALPHA).
#[inline]
pub fn mix(dst: u32, src: u32, a: u32) -> u32 {
    let channel = |shift: u32| {
        let s = (src >> shift) & 0xFF;
        let d = (dst >> shift) & 0xFF;
        ((s * a + d * (255 - a) + 127) / 255) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// A premultiplied pixel `src` (0xAARRGGBB) over `dst` (0RGB), its colour
/// and alpha first scaled by `constant` (a layered window's
/// SourceConstantAlpha): `s + d * (255 - a) / 255` a channel, at most 255
/// (a pixel whose colour is above its alpha, as GDI's on glass: alpha 0,
/// so added to what is behind).
#[inline]
pub fn over(dst: u32, src: u32, constant: u32) -> u32 {
    let scale = |v: u32| if constant == 255 { v } else { (v * constant + 127) / 255 };
    let a = scale(src >> 24);
    let channel = |shift: u32| {
        let s = scale((src >> shift) & 0xFF);
        let d = (dst >> shift) & 0xFF;
        (s + (d * (255 - a) + 127) / 255).min(255) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// One pixel of a window that `look` says is see-through, at (`x`, `y`) of
/// the window, over `dst`.
#[inline]
fn pixel(look: &Look, dst: u32, src: u32, x: i32, y: i32) -> u32 {
    match look {
        Look::Opaque => src & 0xFF_FFFF,
        Look::Layered(l) => {
            if l.key == Some(src & 0xFF_FFFF) {
                return dst;
            }
            if l.per_pixel {
                over(dst, src, u32::from(l.alpha))
            } else {
                mix(dst, src, u32::from(l.alpha))
            }
        }
        Look::Glass { client, inner, backdrop } => {
            let inside = |r: &Rect| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
            if inside(client) && !inner.as_ref().is_some_and(inside) {
                over(backdrop.unwrap_or(dst), src, 255)
            } else {
                src & 0xFF_FFFF
            }
        }
    }
}

/// Compose `region` (in its coordinates) of a see-through window's
/// `surface` at (`x`, `y`) of `frame`, over what `frame` has there.
pub fn blend_surface(frame: &mut Surface, surface: &Surface, x: i32, y: i32, region: &Region, look: &Look) {
    let screen = frame.bounds();
    // The part of a glass window that is not glass is copied: all of a
    // browser's page, whose glass is a band at the top (#2995).
    let mut blended = region.clone();
    if let Look::Glass { client, inner, .. } = look {
        let mut glass = Region::from_rect(*client);
        if let Some(inner) = inner {
            glass = glass.subtract_rect(inner);
        }
        blended = region.intersect(&glass);
        for rect in region.subtract(&glass).rects {
            let to = rect.offset(x, y).intersect(&screen);
            let n = to.width().max(0) as usize;
            for dy in to.top..to.bottom {
                let source = ((dy - y) * surface.width + to.left - x) as usize;
                let target = (dy * frame.width + to.left) as usize;
                for (d, s) in frame.pixels[target..target + n].iter_mut().zip(&surface.pixels[source..source + n]) {
                    *d = s & 0xFF_FFFF;
                }
            }
        }
    }
    for rect in &blended.rects {
        let to = rect.offset(x, y).intersect(&screen);
        if to.is_empty() {
            continue;
        }
        for dy in to.top..to.bottom {
            let sy = dy - y;
            let source = (sy * surface.width) as usize;
            let target = (dy * frame.width) as usize;
            for dx in to.left..to.right {
                let sx = dx - x;
                let at = target + dx as usize;
                frame.pixels[at] = pixel(look, frame.pixels[at], surface.pixels[source + sx as usize], sx, sy);
            }
        }
    }
}

/// Compose a frame drawn over a see-through window (its GL or
/// DirectComposition layer): `pixels`, `width` x `height`, at (`x`, `y`) of
/// `frame`, inside `clip` (in `frame`'s coordinates). With `alpha` its
/// pixels are premultiplied with their own alpha; else opaque (a layered
/// window's constant alpha and key still apply).
#[allow(clippy::too_many_arguments)]
pub fn blend_frame(frame: &mut Surface, clip: &Region, x: i32, y: i32, width: i32, height: i32, pixels: &[u32], alpha: bool, look: &Look) {
    if pixels.len() < (width.max(0) as usize) * (height.max(0) as usize) {
        return;
    }
    let region = clip.intersect_rect(&Rect::new(x, y, x + width, y + height).intersect(&frame.bounds()));
    let constant = match look {
        Look::Layered(l) => u32::from(l.alpha),
        _ => 255,
    };
    let key = match look {
        Look::Layered(l) => l.key,
        _ => None,
    };
    for rect in &region.rects {
        for dy in rect.top..rect.bottom {
            let from = ((dy - y) * width) as usize;
            let target = (dy * frame.width) as usize;
            for dx in rect.left..rect.right {
                let src = pixels[from + (dx - x) as usize];
                let at = target + dx as usize;
                let dst = frame.pixels[at];
                frame.pixels[at] = if key == Some(src & 0xFF_FFFF) {
                    dst
                } else if alpha {
                    over(dst, src, constant)
                } else if constant != 255 {
                    mix(dst, src, constant)
                } else {
                    src & 0xFF_FFFF
                };
            }
        }
    }
}

#[cfg(test)]
#[path = "see_through_blur_tests.rs"]
mod blur_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn window(ex_style: u32) -> GuestWindow {
        // A WS_POPUP window: no frame, the client area is all of it.
        GuestWindow { hwnd: 0x10, style: 0x8000_0000, ex_style, width: 4, height: 2, visible: true, ..Default::default() }
    }

    #[test]
    fn mixing_at_a_constant_alpha_is_rounded_per_channel() {
        // White at alpha 128 over black: 128.5 rounds to 128.
        assert_eq!(mix(0x000000, 0xFFFFFF, 128), 0x808080);
        assert_eq!(mix(0x102030, 0xFFFFFF, 0), 0x102030, "alpha 0: what is behind");
        assert_eq!(mix(0x102030, 0x405060, 255), 0x405060, "alpha 255: the window");
        // (0x40 * 64 + 0x10 * 191 + 127) / 255 = 28 = 0x1C
        assert_eq!(mix(0x100000, 0x400000, 64), 0x1C0000);
    }

    #[test]
    fn a_premultiplied_pixel_goes_over_what_is_behind() {
        // Transparent: what is behind.
        assert_eq!(over(0x336699, 0x0000_0000, 255), 0x336699);
        // Opaque: the pixel.
        assert_eq!(over(0x336699, 0xFF12_3456, 255), 0x123456);
        // Half-transparent red (premultiplied 0x80 red, alpha 0x80) over
        // white: 0x80 + 255 * 127 / 255 = 0xFF red, 127 = 0x7F green/blue.
        assert_eq!(over(0xFFFFFF, 0x8080_0000, 255), 0xFF7F7F);
        // GDI's colour on glass has alpha 0: added, at most 255.
        assert_eq!(over(0x102030, 0x0001_0203, 255), 0x112233);
        assert_eq!(over(0xF0F0F0, 0x0020_2020, 255), 0xFFFFFF);
        // A constant alpha of 128 halves an opaque premultiplied pixel:
        // 0xFF -> 128 of colour, and behind at (255 - 128) / 255.
        assert_eq!(over(0x000000, 0xFFFF_FFFF, 128), 0x808080);
        assert_eq!(over(0xFE0000, 0xFF00_0000, 128), 0x7F0000);
    }

    #[test]
    fn a_window_shows_through_only_when_asked() {
        let mut w = window(0);
        assert_eq!(look(&w), Look::Opaque);
        // Attributes without WS_EX_LAYERED: not in effect.
        w.layering = Some(Layering::attributes(0, 128, LWA_ALPHA));
        assert_eq!(look(&w), Look::Opaque);
        w.ex_style = WS_EX_LAYERED;
        assert_eq!(look(&w), Look::Layered(Layering { alpha: 128, key: None, per_pixel: false, flags: LWA_ALPHA }));
        assert!(!wants_alpha(&w), "a constant alpha needs no alpha byte");
        // An alpha of 255 and no key: opaque after all.
        w.layering = Some(Layering::attributes(0x00FF00FF, 7, 0));
        assert_eq!(look(&w), Look::Opaque);
        // A colour key, as a COLORREF (0x00BBGGRR): magenta.
        w.layering = Some(Layering::attributes(0x00FF00FF, 7, LWA_COLORKEY));
        assert_eq!(look(&w), Look::Layered(Layering { alpha: 255, key: Some(0xFF00FF), per_pixel: false, flags: LWA_COLORKEY }));
        // UpdateLayeredWindow with a per-pixel alpha.
        w.layering = Some(Layering::picture(0, 255, AC_SRC_ALPHA, ULW_ALPHA));
        assert!(wants_alpha(&w));
        // ULW_OPAQUE: opaque.
        w.layering = Some(Layering::picture(0, 10, AC_SRC_ALPHA, ULW_OPAQUE));
        assert_eq!(look(&w), Look::Opaque);
        // Glass: its client area (all of a popup).
        let mut g = window(0);
        g.glass = Some(Glass::Sheet);
        assert_eq!(look(&g), Look::Glass { client: Rect::new(0, 0, 4, 2), inner: None, backdrop: None });
        assert!(wants_alpha(&g));
    }

    #[test]
    fn glass_lets_black_gdi_pixels_through_and_keeps_the_frame_opaque() {
        // A captioned window of 4x2 whose client area is the right 2x1
        // (insets as if): glass there only.
        let look = Look::Glass { client: Rect::new(2, 1, 4, 2), inner: None, backdrop: None };
        let mut surface = Surface::with_alpha(4, 2);
        // GDI drew black (alpha 0) everywhere, but a red at (3, 1), and a
        // premultiplied half-transparent blue at (2, 1).
        surface.pixels.fill(0);
        surface.pixels[7] = 0x0040_0000;
        surface.pixels[6] = 0x8000_0080;
        let mut frame = Surface::new(6, 3, 24);
        frame.pixels.fill(0x00_20_20_20);
        blend_surface(&mut frame, &surface, 1, 1, &Region::from_rect(surface.bounds()), &look);
        let row = |y: usize| frame.pixels[y * 6..y * 6 + 6].to_vec();
        assert_eq!(row(0), [0x202020; 6], "outside the window");
        // The frame part (row 0 of the window, and the left half of row 1)
        // is opaque black.
        assert_eq!(row(1), [0x202020, 0, 0, 0, 0, 0x202020]);
        // (2, 1): 0x80 blue + 0x20 * 127 / 255 = 0x10 a channel; (3, 1):
        // 0x40 red added to 0x20.
        assert_eq!(row(2), [0x202020, 0, 0, 0x101090, 0x602020, 0x202020]);
    }

    #[test]
    fn a_layered_window_mixes_at_its_alpha_and_hides_its_key() {
        let look = Look::Layered(Layering::attributes(0x00FF00FF, 0x80, LWA_ALPHA | LWA_COLORKEY));
        let mut surface = Surface::new(2, 1, 24);
        surface.pixels = vec![0xFF00FF, 0xFFFFFF];
        let mut frame = Surface::new(2, 1, 24);
        frame.pixels = vec![0x000010, 0x000000];
        blend_surface(&mut frame, &surface, 0, 0, &Region::from_rect(surface.bounds()), &look);
        assert_eq!(frame.pixels, [0x000010, 0x808080], "the key not shown, white at half");
    }

    #[test]
    fn a_layered_picture_with_alpha_per_pixel_is_premultiplied() {
        // UpdateLayeredWindow(ULW_ALPHA, AC_SRC_ALPHA, constant 255): an
        // opaque green, a transparent pixel, and a quarter-opaque white.
        let look = Look::Layered(Layering::picture(0, 255, AC_SRC_ALPHA, ULW_ALPHA));
        let mut surface = Surface::with_alpha(3, 1);
        surface.pixels = vec![0xFF00_FF00, 0x0000_0000, 0x4040_4040];
        let mut frame = Surface::new(3, 1, 24);
        frame.pixels = vec![0x800000, 0x800000, 0x800000];
        blend_surface(&mut frame, &surface, 0, 0, &Region::from_rect(surface.bounds()), &look);
        // 0x40 + 0x80 * 191 / 255 = 0x40 + 96 = 0xA0 red; 0x40 green/blue.
        assert_eq!(frame.pixels, [0x00FF00, 0x800000, 0xA04040]);
    }

    #[test]
    fn a_premultiplied_layer_goes_over_its_glass_window() {
        // Firefox's popup: the window black (alpha 0), a 3x1 WebRender
        // frame over it with a transparent corner, a shadow at 1/4 and
        // the menu's opaque grey.
        let look = Look::Glass { client: Rect::new(0, 0, 3, 1), inner: None, backdrop: None };
        let mut frame = Surface::new(3, 1, 24);
        frame.pixels = vec![0x2060A0; 3];
        let mut surface = Surface::with_alpha(3, 1);
        surface.pixels.fill(0);
        blend_surface(&mut frame, &surface, 0, 0, &Region::from_rect(surface.bounds()), &look);
        assert_eq!(frame.pixels, [0x2060A0; 3], "black glass: what is behind");
        let layer = [0x0000_0000, 0x4000_0000, 0xFFF0_F0F0];
        blend_frame(&mut frame, &Region::from_rect(Rect::new(0, 0, 3, 1)), 0, 0, 3, 1, &layer, true, &look);
        // The shadow: 0x20/0x60/0xA0 at 191/255: 0x18, 0x48, 0x78.
        assert_eq!(frame.pixels, [0x2060A0, 0x184878, 0xF0F0F0]);
        // An opaque layer (no alpha) on a window at half alpha: mixed.
        let mut frame = Surface::new(1, 1, 24);
        let half = Look::Layered(Layering::attributes(0, 128, LWA_ALPHA));
        blend_frame(&mut frame, &Region::from_rect(Rect::new(0, 0, 1, 1)), 0, 0, 1, 1, &[0x00FF_FFFF], false, &half);
        assert_eq!(frame.pixels, [0x808080]);
    }

    #[test]
    fn dwm_margins_say_where_the_glass_is() {
        // MARGINS: cxLeftWidth, cxRightWidth, cyTopHeight, cyBottomHeight.
        assert_eq!(Glass::from_margins([-1, -1, -1, -1]), Some(Glass::Sheet));
        assert_eq!(Glass::from_margins([0, 0, -1, 0]), Some(Glass::Sheet), "any negative one");
        assert_eq!(Glass::from_margins([0; 4]), None);
        assert_eq!(Glass::from_margins([1, 2, 3, 4]), Some(Glass::Margins { left: 1, right: 2, top: 3, bottom: 4 }));
        // A popup (no frame) with a band of 1 at its top: glass there, over
        // what is behind; the rest of its client area opaque.
        let mut w = window(0);
        w.width = 4;
        w.height = 3;
        w.glass = Glass::from_margins([0, 0, 1, 0]);
        let look = look(&w);
        assert_eq!(look, Look::Glass { client: Rect::new(0, 0, 4, 3), inner: Some(Rect::new(0, 1, 4, 3)), backdrop: None });
        assert!(look.shows_behind());
        let mut surface = Surface::with_alpha(4, 3);
        surface.pixels.fill(0x0012_3456); // GDI's: alpha 0
        let mut frame = Surface::new(4, 3, 24);
        frame.pixels.fill(0x10_1010);
        blend_surface(&mut frame, &surface, 0, 0, &Region::from_rect(surface.bounds()), &look);
        assert_eq!(frame.pixels[..4], [0x22_4466; 4], "the band: GDI's colour added to what is behind");
        assert_eq!(frame.pixels[4..], [0x12_3456; 8], "below it: opaque");
    }

    #[test]
    fn a_glass_window_s_pixels_are_what_each_alone_is_wherever_the_glass_is() {
        // (#2995: what is not glass is copied by rows.) Glass in bands, one
        // margin or all, an inner part turned inside out by margins wider
        // than the client area, a sheet; partly off the screen.
        let mut surface = Surface::with_alpha(12, 10);
        for (i, p) in surface.pixels.iter_mut().enumerate() {
            *p = (i as u32 + 1).wrapping_mul(0x9E37_79B1);
        }
        let client = Rect::new(1, 2, 11, 9);
        let inners = [None, Some(Rect::new(1, 5, 11, 9)), Some(Rect::new(3, 4, 8, 7)), Some(Rect::new(9, 4, 4, 7)), Some(client)];
        for inner in inners {
            for backdrop in [None, Some(0x1B_1B1F)] {
                let look = Look::Glass { client, inner, backdrop };
                for (x, y) in [(0, 0), (-4, 3), (6, -5)] {
                    let mut frame = Surface::new(14, 12, 24);
                    frame.pixels.fill(0x40_6080);
                    let region = Region { rects: vec![Rect::new(0, 0, 12, 4), Rect::new(2, 4, 12, 10)] };
                    blend_surface(&mut frame, &surface, x, y, &region, &look);
                    for (i, &got) in frame.pixels.iter().enumerate() {
                        let (sx, sy) = (i as i32 % 14 - x, i as i32 / 14 - y);
                        let want = if region.contains(sx, sy) { pixel(&look, 0x40_6080, surface.pixels[(sy * 12 + sx) as usize], sx, sy) } else { 0x40_6080 };
                        assert_eq!(got, want, "{look:?} at ({x}, {y}): ({sx}, {sy})");
                    }
                }
            }
        }
    }

    #[test]
    fn glass_in_a_framed_window_is_over_the_frame_s_colour() {
        // Windows 10 draws the caption's colour under a framed window's
        // glass: nothing behind the window shows (#338).
        let mut w = window(0);
        w.style = crate::win32::user::WS_CAPTION;
        w.width = 40;
        w.height = 40;
        w.glass = Some(Glass::Sheet);
        let Look::Glass { backdrop, .. } = look(&w) else { panic!("glass") };
        assert_eq!(backdrop, Some(crate::win32::theme::caption(true)));
        assert!(!look(&w).shows_behind(), "the desktop need not put in what is behind");
        let look = Look::Glass { client: Rect::new(0, 0, 2, 1), inner: None, backdrop: Some(0x1B_1B1F) };
        let mut surface = Surface::with_alpha(2, 1);
        surface.pixels = vec![0, 0xFF20_2020];
        let mut frame = Surface::new(2, 1, 24);
        frame.pixels.fill(0xFF_FFFF);
        blend_surface(&mut frame, &surface, 0, 0, &Region::from_rect(surface.bounds()), &look);
        assert_eq!(frame.pixels, [0x1B_1B1F, 0x20_2020], "GDI's black: the caption's colour, not the white behind");
    }

    #[test]
    fn a_layered_window_s_holes_are_its_key_and_its_transparent_pixels() {
        // #337: the mouse goes through where a layered window shows
        // nothing.
        let mut surface = Surface::with_alpha(3, 1);
        surface.pixels = vec![0xFF00_FF00, 0x0000_0000, 0x80FF_00FF];
        // Per-pixel alpha: (1, 0) is a hole; the half-transparent (2, 0) is not.
        let holes = holes_of(&Layering::picture(0, 255, AC_SRC_ALPHA, ULW_ALPHA), &surface).unwrap();
        assert_eq!((0..3).map(|x| holes.contains(x, 0)).collect::<Vec<_>>(), [false, true, false]);
        assert!(!holes.contains(3, 0) && !holes.contains(-1, 0), "outside it: not a hole");
        // A key (magenta, COLORREF 0x00FF00FF): (2, 0).
        let holes = holes_of(&Layering::attributes(0x00FF_00FF, 0, LWA_COLORKEY), &surface).unwrap();
        assert_eq!((0..3).map(|x| holes.contains(x, 0)).collect::<Vec<_>>(), [false, false, true]);
        // A constant alpha makes none; neither does a key no pixel has.
        assert_eq!(holes_of(&Layering::attributes(0, 128, LWA_ALPHA), &surface), None);
        assert_eq!(holes_of(&Layering::attributes(0x0000_00FF, 0, LWA_COLORKEY), &surface), None);
        // Where a window lets the mouse through.
        let mut w = window(WS_EX_LAYERED);
        assert_eq!(mouse_through(&w), Through::Nowhere, "layered, nothing asked yet");
        w.layering = Some(Layering::attributes(0x00FF_00FF, 0, LWA_COLORKEY));
        w.holes = holes_of(&w.layering.unwrap(), &surface).map(std::sync::Arc::new);
        assert!(lets_mouse_through(&w, 2, 0) && !lets_mouse_through(&w, 0, 0));
        w.layering = Some(Layering::attributes(0, 0, LWA_ALPHA));
        assert_eq!(mouse_through(&w), Through::Everywhere, "alpha 0");
        w.layering = Some(Layering::attributes(0, 255, LWA_ALPHA));
        w.holes = None;
        w.ex_style |= WS_EX_TRANSPARENT;
        assert_eq!(mouse_through(&w), Through::Everywhere, "WS_EX_TRANSPARENT");
        w.ex_style = WS_EX_TRANSPARENT;
        assert_eq!(mouse_through(&w), Through::Nowhere, "not layered: WS_EX_TRANSPARENT alone does not");
        let mut g = window(0);
        g.glass = Some(Glass::Sheet);
        assert_eq!(mouse_through(&g), Through::Nowhere, "glass is hit everywhere");
    }

    #[test]
    fn a_surface_that_stops_keeping_alpha_drops_it() {
        let mut surface = Surface::new(2, 1, 24);
        assert!(set_surface_alpha(&mut surface, true));
        surface.pixels = vec![0x8012_3456, 0xFF00_0000];
        assert!(!set_surface_alpha(&mut surface, true), "no change");
        assert!(set_surface_alpha(&mut surface, false));
        assert_eq!(surface.pixels, [0x12_3456, 0]);
    }
}
