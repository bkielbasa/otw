//! Mirrored device contexts (#805): SetLayout(LAYOUT_RTL), and the DCs
//! of WS_EX_LAYOUTRTL windows.
//!
//! As Windows lays a mirrored DC out ("Window layout and mirroring" in
//! Microsoft's Window Features): the origin is at the DC's right edge
//! and x grows to the left. The window-to-viewport mapping is followed
//! by `x' = width - 1 - x`, the width the DC's (its window's client
//! area, its bitmap's); the mapping's origins and extents read back as
//! set, GetMapMode says MM_ANISOTROPIC for MM_TEXT. A rectangle
//! `[left, right)` covers the device's `[width - right, width - left)`,
//! the mirror image of its pixels.
//!
//! Text and bitmaps as Windows draws them (#828: the MIRROR guest on
//! Windows Server 2022, 10.0.20348.6019, and Server 2025,
//! 10.0.26100.34034; GitHub Actions runs 50305170450 and 50309224593 of
//! bkielbasa/otw). They are placed by the mirrored *point*, not by the
//! mirror image of their pixels, which is one further right:
//!
//! - Text is not reflected: its glyphs are drawn left to right, and the
//!   run that an unmirrored DC puts at logical `[l, l + w)` (TA_LEFT at
//!   `l`, TA_RIGHT at `l + w`, TA_CENTER about its middle) is the
//!   device's `[width - 1 - l - w, width - 1 - l)`: it ends at `l`'s
//!   mirrored point, one to the left of the mirror image. An OPAQUE
//!   background is one wider, `[width - 1 - l - w, width - l)`: it
//!   covers the mirrored point too. ETO_OPAQUE's and ETO_CLIPPED's
//!   rectangle is a rectangle: the mirror image.
//! - DrawText (user32) makes up for it: its line is the exact mirror
//!   image of an unmirrored DC's (TextOut one further right), clipped to
//!   its rectangle.
//! - BitBlt, StretchBlt and StretchDIBits cover the mirror image and
//!   reflect the picture. SetDIBitsToDevice covers it and does not
//!   reflect. With LAYOUT_BITMAPORIENTATIONPRESERVED BitBlt and
//!   StretchBlt *from an unmirrored DC* keep the picture as it is, at
//!   `[width - 1 - x - w, width - 1 - x)` (ending at the mirrored point,
//!   like text); the flag changes nothing else: not StretchDIBits, not
//!   SetDIBitsToDevice, not a blit from a mirrored DC, and nothing when
//!   it is the source's.

use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Dc, DcAttrs, DcTarget, DrawCtx, Rect, Region};
use crate::win32::SharedState;

/// SetLayout's LAYOUT_RTL.
pub const LAYOUT_RTL: u32 = 0x1;
/// SetLayout's LAYOUT_BITMAPORIENTATIONPRESERVED.
pub const LAYOUT_BITMAPORIENTATIONPRESERVED: u32 = 0x8;
/// CreateWindowEx's WS_EX_LAYOUTRTL: the window's DCs are mirrored.
pub const WS_EX_LAYOUTRTL: u32 = 0x0040_0000;
/// WS_EX_NOINHERITLAYOUT: its children are not mirrored with it.
pub const WS_EX_NOINHERITLAYOUT: u32 = 0x0010_0000;
/// TA_RIGHT and TA_CENTER, of SetTextAlign's horizontal bits.
const TA_RIGHT: u32 = 2;
const TA_CENTER: u32 = 6;

/// The width a DC is mirrored in: a window DC's client area (a
/// GetWindowDC's whole window), a memory DC's bitmap, the screen.
pub fn width(shared: &SharedState, dc: &Dc) -> i32 {
    match &dc.target {
        DcTarget::Window { hwnd, client, .. } => crate::win32::user::dc_width(&shared.gui, *hwnd, *client).unwrap_or(0),
        DcTarget::Memory => shared.gdi.bitmap_surface(dc.attrs.bitmap).map_or(1, |surface| surface.width),
        DcTarget::Screen => shared.gui.screen.0,
        DcTarget::Info => 0,
    }
}

/// Bring `hdc`'s mirroring width up to date (its window resized, another
/// bitmap selected).
pub fn refresh(shared: &mut SharedState, hdc: u32) {
    let Some(dc) = shared.gdi.dcs.get(&hdc) else { return };
    let width = width(shared, dc);
    if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
        dc.attrs.layout_width = width;
    }
}

/// SetLayout(hdc, layout): the old layout, GDI_ERROR for no DC.
pub fn set_layout(shared: &mut SharedState, hdc: u32, layout: u32) -> u32 {
    let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else { return u32::MAX };
    let old = std::mem::replace(&mut dc.attrs.layout, layout);
    refresh(shared, hdc);
    old
}

/// GetLayout(hdc): GDI_ERROR for no DC.
pub fn get_layout(shared: &SharedState, hdc: u32) -> u32 {
    shared.gdi.dcs.get(&hdc).map_or(u32::MAX, |dc| dc.attrs.layout)
}

/// A new DC on window `hwnd` (GetDC, BeginPaint): mirrored when the
/// window is WS_EX_LAYOUTRTL.
pub fn window_dc(shared: &mut SharedState, target: DcTarget) -> u32 {
    let hwnd = match &target {
        DcTarget::Window { hwnd, .. } => *hwnd,
        _ => 0,
    };
    let hdc = shared.gdi.new_dc(target);
    if shared.gui.window(hwnd).is_some_and(|window| window.ex_style & WS_EX_LAYOUTRTL != 0) {
        set_layout(shared, hdc, LAYOUT_RTL);
    }
    hdc
}

/// A child's extended style as CreateWindowEx makes it: WS_EX_LAYOUTRTL
/// from a mirrored parent, unless the parent is WS_EX_NOINHERITLAYOUT.
/// Owned and top-level windows inherit nothing.
pub fn inherited_ex_style(ex_style: u32, style: u32, parent_ex_style: Option<u32>) -> u32 {
    const WS_CHILD: u32 = 0x4000_0000;
    match parent_ex_style {
        Some(parent) if style & WS_CHILD != 0 && parent & WS_EX_LAYOUTRTL != 0 && parent & WS_EX_NOINHERITLAYOUT == 0 => ex_style | WS_EX_LAYOUTRTL,
        _ => ex_style,
    }
}

/// SetTextAlign's horizontal alignment as a mirrored DC draws it:
/// TA_LEFT and TA_RIGHT swapped, TA_CENTER kept.
pub fn flip_align(align: u32) -> u32 {
    if align & TA_CENTER == TA_CENTER {
        align
    } else {
        align ^ TA_RIGHT
    }
}

impl DcAttrs {
    /// SetLayout(LAYOUT_RTL).
    pub fn mirrored(&self) -> bool {
        self.layout & LAYOUT_RTL != 0
    }

    /// A device x mirrored in the DC's width, when it is mirrored (its own
    /// inverse).
    pub fn mirror_x(&self, x: i32) -> i32 {
        if self.mirrored() {
            self.layout_width - 1 - x
        } else {
            x
        }
    }

    /// [`mirror_x`](Self::mirror_x) of an unrounded device x.
    pub fn mirror_xf(&self, x: f64) -> f64 {
        if self.mirrored() {
            f64::from(self.layout_width) - 1.0 - x
        } else {
            x
        }
    }

    /// A logical rectangle in device-relative units, normalized: on a
    /// mirrored DC the mirror image of its pixels (`[l, r)` covers
    /// `[width - r, width - l)` in MM_TEXT), its edges a point's
    /// mirrored plus one.
    pub fn rect_to_dp(&self, left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        let (l, t) = self.lp_to_dp(left, top);
        let (r, b) = self.lp_to_dp(right, bottom);
        let rect = Rect::new(l, t, r, b).normalized();
        if self.mirrored() {
            rect.offset(1, 0)
        } else {
            rect
        }
    }

    /// [`rect_to_dp`](Self::rect_to_dp)'s inverse: a device-relative
    /// rectangle in logical units.
    pub fn rect_to_lp(&self, rect: Rect) -> Rect {
        let (l, t) = self.dp_to_lp(rect.left, rect.top);
        let (r, b) = self.dp_to_lp(rect.right, rect.bottom);
        let rect = Rect::new(l, t, r, b).normalized();
        if self.mirrored() {
            rect.offset(1, 0)
        } else {
            rect
        }
    }

    /// A device-relative region (a clip region SelectClipRgn selects) as
    /// a mirrored DC takes it: mirrored in its width, as Windows does.
    pub fn mirror_region(&self, region: &Region) -> Region {
        if !self.mirrored() {
            return region.clone();
        }
        let width = self.layout_width;
        region.rects.iter().fold(Region::empty(), |out, r| out.union_rect(&Rect::new(width - r.right, r.top, width - r.left, r.bottom)))
    }

    /// GetMapMode: MM_ANISOTROPIC for a mirrored DC in MM_TEXT.
    pub fn reported_map_mode(&self) -> u32 {
        if self.mirrored() && self.map_mode == 1 {
            8
        } else {
            self.map_mode
        }
    }

    /// The DC as text is laid out on it, and the reference point `(x, y)`
    /// in it: a mirrored DC's text is drawn left to right, its run
    /// ending (TA_LEFT) or starting (TA_RIGHT) at the mirrored point.
    /// That is the DC unmirrored with TA_LEFT and TA_RIGHT swapped, the
    /// point (and the current position) moved to the mirrored one:
    /// logical `[x, x + w)` covers the device's
    /// `[width - 1 - x - w, width - 1 - x)` in MM_TEXT (#828).
    pub fn text_frame(&self, x: i32, y: i32) -> (DcAttrs, i32, i32) {
        if !self.mirrored() {
            return (self.clone(), x, y);
        }
        let mut frame = self.clone();
        frame.layout &= !LAYOUT_RTL;
        frame.text_align = flip_align(self.text_align);
        frame.pos = self.text_point(self.pos.0, self.pos.1);
        let (x, y) = self.text_point(x, y);
        (frame, x, y)
    }

    /// A point of a mirrored DC as [`text_frame`](Self::text_frame) moves
    /// it: the unmirrored DC's point whose device x is the mirrored
    /// one's (its own inverse).
    pub fn text_point(&self, x: i32, y: i32) -> (i32, i32) {
        if !self.mirrored() {
            return (x, y);
        }
        let mut ltr = self.clone();
        ltr.layout &= !LAYOUT_RTL;
        if ltr.map_mode == 1 && ltr.world == super::IDENTITY {
            // (Exact: x' - org = width - 1 - (x - org).)
            let (dx, _) = ltr.lp_to_dp(x, y);
            return (x + self.layout_width - 1 - 2 * dx, y);
        }
        let (dx, dy) = ltr.lp_to_dp(x, y);
        ltr.dp_to_lp(self.layout_width - 1 - dx, dy)
    }
}

impl DrawCtx {
    /// Where a run of text `width` device units wide starts on the
    /// surface (its left edge) and its reference y, for the reference
    /// point `(x, y)` aligned by `align` (SetTextAlign's bits). On a
    /// mirrored DC (as Windows, #828) TA_LEFT ends the run at the
    /// mirrored point and TA_RIGHT starts it there: one to the left of
    /// the mirror image of the unmirrored run. TA_CENTER: [`centred_left`].
    pub fn text_left(&self, x: i32, y: i32, align: u32, width: i32) -> (i32, i32) {
        let (sx, sy) = self.pt(x, y);
        if self.attrs.mirrored() {
            return (mirrored_run_left(align, sx, width), sy);
        }
        let x = match align & TA_CENTER {
            TA_RIGHT => sx - width,
            TA_CENTER => centred_left(sx, width, opaque_extra(&self.attrs) != 0),
            _ => sx,
        };
        (x, sy)
    }

    /// The surface rectangle a blit's destination (or source) `(x, y)`
    /// and device extent `(w, h)` covers: on a mirrored DC the mirror
    /// image, its picture reflected (a negative width).
    pub fn blit_rect(&self, x: i32, y: i32, w: i32, h: i32) -> Rect {
        let (dx, dy) = self.pt(x, y);
        if !self.attrs.mirrored() {
            return Rect::new(dx, dy, dx + w, dy + h);
        }
        Rect::new(dx + 1, dy, dx + 1 - w, dy + h)
    }

    /// [`blit_rect`](Self::blit_rect) with the picture as it is: what
    /// SetDIBitsToDevice covers (never reflected, whatever the layout).
    pub fn blit_rect_unreflected(&self, x: i32, y: i32, w: i32, h: i32) -> Rect {
        let rect = self.blit_rect(x, y, w, h);
        if self.attrs.mirrored() {
            Rect::new(rect.right, rect.top, rect.left, rect.bottom)
        } else {
            rect
        }
    }

    /// The destination of BitBlt and StretchBlt from another DC
    /// (`source_mirrored`: that one is mirrored). With
    /// LAYOUT_BITMAPORIENTATIONPRESERVED and an unmirrored source the
    /// picture is kept as it is and ends at the mirrored point, one to
    /// the left of the mirror image; otherwise [`blit_rect`](Self::blit_rect).
    pub fn blit_dest(&self, x: i32, y: i32, w: i32, h: i32, source_mirrored: bool) -> Rect {
        if self.attrs.mirrored() && self.attrs.layout & LAYOUT_BITMAPORIENTATIONPRESERVED != 0 && !source_mirrored {
            let (dx, dy) = self.pt(x, y);
            return Rect::new(dx - w, dy, dx, dy + h);
        }
        self.blit_rect(x, y, w, h)
    }
}

impl DrawCtx {
    /// A StretchBlt rectangle `(x, y)` with device extent `(w, h)` as
    /// the device sees it: where it starts and how far it goes, each
    /// way. A mirrored DC's starts at the mirrored point and goes the
    /// other way along x; with LAYOUT_BITMAPORIENTATIONPRESERVED it is
    /// that turned round, starting at its other end (a destination's:
    /// `destination`; the flag on a source never matters).
    pub fn device_extent(&self, x: i32, y: i32, w: i32, h: i32, destination: bool) -> (i32, i32, i32, i32) {
        let (dx, dy) = self.pt(x, y);
        if !self.attrs.mirrored() {
            (dx, dy, w, h)
        } else if destination && self.attrs.layout & LAYOUT_BITMAPORIENTATIONPRESERVED != 0 {
            (dx - w, dy, w, h)
        } else {
            (dx, dy, -w, h)
        }
    }

    /// StretchDIBits' destination `(x, y)` with device extent `(w, h)`:
    /// a negative height starts one further down, and on an unmirrored
    /// DC a negative width one further right (18, -8 covers 11..19); a
    /// mirrored DC's is its mirror image whatever the width's sign
    /// (18, -8 of a DC 200 wide covers 182..190, unreflected), with
    /// LAYOUT_BITMAPORIENTATIONPRESERVED too. (Windows Server 2022 and
    /// 2025, #842, run 50324295889.)
    pub fn stretch_dib_dest(&self, x: i32, y: i32, w: i32, h: i32) -> Rect {
        let rect = self.blit_rect(x, y, w, h);
        let right = i32::from(!self.attrs.mirrored() && w < 0);
        let down = i32::from(h < 0);
        Rect::new(rect.left + right, rect.top + down, rect.right + right, rect.bottom + down)
    }
}

/// StretchBlt's destination and source on their surfaces, from each
/// one's `device_extent` (x, y, extent along x, along y), as `gfx::blit`
/// takes them: a rectangle whose right is left of its left (or bottom
/// above its top) goes backwards, covers `[right, left)`, and the
/// picture is reflected when exactly one of the two does.
///
/// Windows (Server 2022 and 2025, #842, run 50324295889; the source
/// RGBKCMY?):
///
/// * extents that differ: a positive one covers `[x, x + e)`, a
///   negative one `[x + e + 1, x + 1)`, one further on. To 18, -8 from
///   2, 4 is MMCCKKBB at 11..19; to 10, 8 from 6, -4 is YYMMCCKK
///   (pixels 3..7, reflected);
/// * the same extents both ways (a copy): a negative one covers
///   `[x + e, x)`, and nothing is reflected. To 14, -4 from 6, -4 is
///   BKCM at 10..14.
///
/// The same along y. A mirrored DC's rectangles come here already
/// turned (`device_extent`), which is all its mirroring is: to 18, -8
/// of a mirrored DC 200 wide is BBKKCCMM at 181..189, unreflected, and
/// with LAYOUT_BITMAPORIENTATIONPRESERVED MMCCKKBB at 182..190.
pub fn stretch_rects(dest: (i32, i32, i32, i32), src: (i32, i32, i32, i32)) -> (Rect, Rect) {
    let copy = dest.2 == src.2 && dest.3 == src.3;
    let place = |(x, y, w, h): (i32, i32, i32, i32)| {
        let (x, y) = if copy { (x, y) } else { (x + i32::from(w < 0), y + i32::from(h < 0)) };
        Rect::new(x, y, x + w, y + h)
    };
    (place(dest), place(src))
}

/// StretchDIBits' source in the DIB's rows from the top, as `gfx::blit`
/// takes it (a negative extent goes backwards from its start): `x` and
/// `y` are (start, extent), the DIB `height` rows. ySrc counts from the
/// DIB's bottom whether it is bottom-up or top-down (of one 8 high,
/// from 2 for 1 is row 5), and a negative extent starts one further on
/// along x and y alike (from 6 for -4 is rows or pixels 3..7,
/// reflected). Windows, #842, run 50324295889.
pub fn dib_source(height: i32, x: (i32, i32), y: (i32, i32)) -> (i32, i32) {
    (x.0 + i32::from(x.1 < 0), height - y.0 - y.1 + i32::from(y.1 < 0))
}

/// The device left of a run `width` wide on a mirrored DC whose reference
/// point's mirrored device x is `sx`: TA_LEFT's run is `[sx - width, sx)`,
/// TA_RIGHT's `[sx, sx + width)`, TA_CENTER's starts `width / 2` before
/// the point (Windows: widths 11, 15, 37 and 10, 14, 26, 28, 34 at
/// logical 100 of 200 start at 94, 92, 81 and 94, 92, 86, 85, 82).
pub fn mirrored_run_left(align: u32, sx: i32, width: i32) -> i32 {
    match align & TA_CENTER {
        TA_RIGHT => sx,
        TA_CENTER => sx - width / 2,
        _ => sx - width,
    }
}

/// How far along the baseline (logical units) a TrueType run `total`
/// long starts from its reference point: TA_RIGHT its length, TA_CENTER
/// half of it; where the run is drawn upright to the pixel, a logical
/// unit `scale` device pixels along it, half its device length rounded
/// up, so it starts as TA_LEFT's would that many whole pixels left
/// (#1386: Windows puts DejaVu Sans' space of 5 at device 397 to 402
/// for x 400, "Hello", 51 wide under a world scale of 1.25, at 374), but
/// rounded down where the DC is `mirrored` (as [`centred_left`]).
pub fn run_shift(align: u32, total: f32, scale: Option<f32>, mirrored: bool) -> f32 {
    match (align & TA_CENTER, scale) {
        (TA_RIGHT, _) => -total,
        (TA_CENTER, Some(s)) if s > 0.0 && mirrored => -(total * s / 2.0 + 1e-3).floor() / s,
        (TA_CENTER, Some(s)) if s > 0.0 => -(total * s / 2.0 - 1e-3).ceil() / s,
        (TA_CENTER, _) => -total / 2.0,
        _ => 0.0,
    }
}

/// The device left of a run `width` wide centred on device x `sx`: half
/// its width before it, rounded up; rounded down where the DC is mirrored
/// or its mapping or world transform flips x or y (`flipped`, as
/// [`opaque_extra`]'s column at the right). Windows (cell1360.c, #1386):
/// a space of 5 at x 400 covers 397 to 402 in MM_TEXT, 398 to 403 on a
/// mirrored DC, under mappings of -1 by 1 and 1 by -1 and world
/// transforms of (-1, 1), (1, -1) and (-1, -1); MS Sans Serif's 'f', 3
/// wide, 398 to 401 and 399 to 402; DejaVu Sans' "Hello", 37 wide, 381
/// to 418 and 382 to 419.
pub fn centred_left(sx: i32, width: i32, flipped: bool) -> i32 {
    sx - (width + i32::from(!flipped)).div_euclid(2)
}

/// Whether a mirrored DC's TrueType text is drawn mirrored too: in
/// GM_ADVANCED the mirror is the DC's flip of x, as a world transform of
/// (-1, 1) is (`ttfont::device_flip`), and the font is the unfitted one
/// such a flip makes (`ttfont::device_stretched`). The run is laid out as
/// on the unmirrored DC (`DcAttrs::text_frame`: from the mirrored point,
/// TA_LEFT and TA_RIGHT swapped, a right-to-left paragraph's order) and
/// then mirrored about that point, so it runs the other way from it than
/// GM_COMPATIBLE's, its glyphs mirror images. Windows (cell1360.c, #1390):
/// DejaVu Sans' "Hello" 40 long, unfitted, from device x 400 to 440 with
/// TA_LEFT where GM_COMPATIBLE's 36 end at 400; TA_UPDATECP's position
/// 40 to the logical left; " f" with the 'f' at the right, "f " at the
/// left, its oblique leaning back.
pub fn mirrors_text(attrs: &DcAttrs) -> bool {
    attrs.advanced && attrs.mirrored()
}

/// Whether GM_COMPATIBLE lays a TrueType run out upright and unmirrored
/// on a DC whose mapping flips x or y, as it would be on the DC scaling
/// alike without the flip: from the device point the text is drawn at,
/// rightwards and down the page (TA_RIGHT ending there), the font the
/// fitted one, lpDx and SetTextCharacterExtra rightwards too; only the
/// OPAQUE background is a column wider at the right (`opaque_extra`).
/// Windows (cell1360.c, #1387): DejaVu Sans' "Hello" at -16 under a
/// mapping of -1 by 1 or 1 by -1 inks 401..436 by 403..415 and fills
/// 400..438 by 400..419, MM_TEXT's picture with its background one wider.
/// (A font made on a scaled device whose x is not flipped is drawn so
/// already, `ttfont::layout_linked`'s `on_device`.)
pub fn flips_upright(attrs: &DcAttrs, scaled: bool) -> bool {
    let [xx, yx, xy, yy] = crate::win32::gdipath::linear(attrs);
    !attrs.advanced && yx == 0.0 && xy == 0.0 && (xx < 0.0 || (yy < 0.0 && !scaled))
}

/// How much wider an OPAQUE background is than its run on a mirrored DC,
/// or one whose mapping or world transform flips x or y (once, both
/// flipped): one device unit at the right (it covers the mirrored point
/// too). Windows (cell1360.c, #1360): mirrored, under a mapping of -1 by
/// 1 or 1 by -1, MM_LOMETRIC, world transforms of (-1, 1), (1, -1) and
/// (-1, -1), raster and TrueType text alike.
pub fn opaque_extra(attrs: &DcAttrs) -> i32 {
    let [xx, _, _, yy] = crate::win32::gdipath::linear(attrs);
    i32::from(attrs.mirrored() || xx < 0.0 || yy < 0.0)
}

/// Where in a text's visual `order` (each character's logical index) its
/// logically first and last characters are drawn: what an OPAQUE
/// background is widened for (`overhangs`). (`gdi::rtlrun::rewrite`.)
pub fn logical_ends(order: &[(usize, u16)]) -> Option<(usize, usize)> {
    let last = order.iter().map(|o| o.0).max()?;
    Some((order.iter().position(|o| o.0 == 0)?, order.iter().position(|o| o.0 == last)?))
}

/// The glyphs `logical_ends`' code units are drawn by, a glyph starting
/// at each of `starts` (`ttfont::Linked::starts`).
pub fn glyph_ends((first, last): (usize, usize), starts: &[usize]) -> (usize, usize) {
    let glyph = |unit: usize| starts.iter().rposition(|&s| s <= unit).unwrap_or(0);
    (glyph(first), glyph(last))
}

/// Which of a run's `n` glyphs widen its OPAQUE background (`gdi::
/// background`) where their ink passes its ends: at its left, the
/// logically first character's, at its right the logically last's, as
/// laid out left to right before any mirror. Only those: Windows
/// (cell1360.c round 1407, #1407) widens "jf" for the 'j' at the left
/// and the oblique 'f' at the right; on a mirrored DC, whose right-to-left
/// paragraph draws "f " as " f", not for the 'f' (in GM_ADVANCED, where
/// it is mirrored to the run's left, nor there), nor " j" for its 'j'
/// drawn first; mirrored, the sides swap with the glyphs.
pub fn overhangs(attrs: &DcAttrs, n: usize) -> (usize, usize) {
    attrs.logical_ends.unwrap_or((0, n.saturating_sub(1)))
}

/// How far (logical units) DrawText moves its line on a mirrored DC so
/// that it is the exact mirror image of an unmirrored DC's: TextOut alone
/// puts it one to the left.
pub fn draw_text_shift(attrs: &DcAttrs) -> i32 {
    -i32::from(attrs.mirrored())
}

#[cfg(test)]
mod tests;
