//! The rebar control (`ReBarWindow32`): bands holding child windows (a
//! toolbar, an address box) laid out in one row along the top of the
//! parent. Bands are added and changed with `REBARBANDINFO`, read in the
//! process's layout. A band's header (its gripper, image and label, as
//! Wine's rebar.c measures them) comes before its child (#731). Each
//! band's background is its colour (clrBack, the bar's RB_SETBKCOLOR by
//! default) or its bitmap (hbmBack), its label in clrFore (#779). Bands
//! go in rows (RBBS_BREAK, or when the next does not fit), all as tall
//! as the tallest unless RBS_VARHEIGHT; RBS_BANDBORDERS leaves 2 pixels
//! between bands and rows and draws etched lines there (#790).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    commctrl::{ImageLists, LabelFont},
    gdi::sys_color,
    gfx::{colorref_to_rgb, rgb_to_colorref, Fill, PatternPixel, Rect, Rgb, Surface},
    icon::draw_image,
    ttfont::FaceLine,
    user,
    x64::{Layout, View, F},
    ApiContext, GuestMemory,
};

/// REBARBANDINFO: cbSize, fMask, fStyle, clrFore, clrBack, lpText, cch,
/// iImage, hwndChild, cxMinChild, cyMinChild, cx, hbmBack, wID, cyChild,
/// cyMaxChild, cyIntegral, cxIdeal, lParam, cxHeader.
const REBARBANDINFO: Layout = Layout::sized(&[
    F::D, F::D, F::D, F::D, F::D, F::P, F::D, F::D, F::P, F::D, F::D, F::D, F::P, F::D, F::D, F::D, F::D, F::D,
    F::P, F::D,
]);

const RBBIM_STYLE: u32 = 0x1;
const RBBIM_COLORS: u32 = 0x2;
const RBBIM_BACKGROUND: u32 = 0x80;
const RBBIM_TEXT: u32 = 0x4;
const RBBIM_IMAGE: u32 = 0x8;
const RBBIM_CHILD: u32 = 0x10;
const RBBIM_CHILDSIZE: u32 = 0x20;
const RBBIM_SIZE: u32 = 0x40;
const RBBIM_ID: u32 = 0x100;
const RBBIM_IDEALSIZE: u32 = 0x200;
const RBBIM_LPARAM: u32 = 0x400;
const RBBIM_HEADERSIZE: u32 = 0x800;
/// The band starts a new row.
const RBBS_BREAK: u32 = 0x1;
const RBBS_FIXEDSIZE: u32 = 0x2;
const RBBS_HIDDEN: u32 = 0x8;
/// The band's bitmap is tiled from the band's corner, not the bar's, so
/// it stays put when the band moves or is resized.
const RBBS_FIXEDBMP: u32 = 0x20;
const RBBS_GRIPPERALWAYS: u32 = 0x80;
const RBBS_NOGRIPPER: u32 = 0x100;
const RBBS_HIDETITLE: u32 = 0x400;
/// Set when the program gave the header's width (RBBIM_HEADERSIZE):
/// Windows keeps it then, and RB_GETBANDINFO shows the bit.
const RBBS_FIXEDHEADER: u32 = 0x4000_0000;
/// RBIM_IMAGELIST.
const RBIM_IMAGELIST: u32 = 0x1;
/// No colour given: the system's.
const CLR_NONE: u32 = 0xFFFF_FFFF;
const CLR_DEFAULT: u32 = 0xFF00_0000;
const COLOR_BTNFACE: u32 = 15;
const COLOR_BTNTEXT: u32 = 18;

// The header's parts (Wine's rebar.c, measured on Windows): space before
// the gripper, its width, space after it (or before an image or label
// without one), after the image, after the label.
const PRE_GRIPPER: i32 = 2;
const GRIPPER_WIDTH: i32 = 3;
const ALWAYS_SPACE: i32 = 4;
const POST_IMAGE: i32 = 2;
const POST_TEXT: i32 = 4;

/// Space around a band's child.
const BORDER: i32 = 2;

/// The bar's styles: rows of their own heights; etched lines between
/// bands and rows.
const RBS_VARHEIGHT: u32 = 0x200;
const RBS_BANDBORDERS: u32 = 0x400;
/// The space a separator takes between bands and between rows (Wine's
/// SEP_WIDTH_SIZE).
const SEP_WIDTH_SIZE: i32 = 2;
const COLOR_BTNSHADOW: u32 = 16;
const COLOR_BTNHIGHLIGHT: u32 = 20;

#[derive(Clone, Debug, Default)]
pub struct Band {
    style: u32,
    child: u32,
    min_cx: i32,
    min_cy: i32,
    cx: i32,
    ideal: i32,
    id: u32,
    lparam: u32,
    /// Its label (RBBIM_TEXT), as UTF-16 (a W program's whole, #717).
    text: Vec<u16>,
    /// The label's width in the bar's font.
    text_width: i32,
    /// Its image in the bar's image list (RBBIM_IMAGE), -1 for none.
    image: i32,
    /// The header's width as the program gave it (RBBIM_HEADERSIZE);
    /// used with RBBS_FIXEDHEADER.
    header: i32,
    /// Its label's and background's colours (RBBIM_COLORS, COLORREFs;
    /// CLR_NONE or CLR_DEFAULT: the system's).
    fore: u32,
    back: u32,
    /// Its background bitmap (RBBIM_BACKGROUND), 0 for none.
    bitmap: u32,
}

impl Band {
    fn new() -> Self {
        Self { image: -1, fore: CLR_NONE, back: CLR_NONE, ..Self::default() }
    }
}

#[derive(Clone, Debug)]
pub struct Rebar {
    bands: Vec<Band>,
    /// RB_SETBARINFO's image list.
    image_list: u32,
    /// Its images' size.
    image_size: (i32, i32),
    /// The labels' font (WM_SETFONT's, else the GUI face, #750).
    font: LabelFont,
    /// RB_SETBKCOLOR's and RB_SETTEXTCOLOR's colours, which bands added
    /// after take (CLR_NONE: the system's).
    back: u32,
    text: u32,
    /// The window's style (RBS_*), taken again each time the bar is used.
    style: u32,
}

impl Default for Rebar {
    fn default() -> Self {
        Self { bands: Vec::new(), image_list: 0, image_size: (0, 0), font: LabelFont::default(), back: CLR_NONE, text: CLR_NONE, style: 0 }
    }
}

impl Rebar {
    /// A new band (Wine's REBAR_InsertBandT): its colours the bar's, or
    /// the system's button text and face.
    fn new_band(&self) -> Band {
        let or_system = |colour: u32, index: u32| if colour == CLR_NONE { rgb_to_colorref(sys_color(index)) } else { colour };
        Band { fore: or_system(self.text, COLOR_BTNTEXT), back: or_system(self.back, COLOR_BTNFACE), ..Band::new() }
    }
}

/// A band's background colour (Wine's REBAR_DrawBandBackground): its
/// clrBack, the face for CLR_NONE or CLR_DEFAULT; a themed bar ignores
/// it.
fn back_colour(band: &Band, themed: bool) -> Rgb {
    match band.back {
        _ if themed => sys_color(COLOR_BTNFACE),
        CLR_NONE | CLR_DEFAULT => sys_color(COLOR_BTNFACE),
        colour => colorref_to_rgb(colour),
    }
}

/// A band's label colour (Wine's REBAR_DrawBand): its clrFore, the
/// button text's for CLR_NONE or CLR_DEFAULT.
fn fore_colour(band: &Band) -> Rgb {
    match band.fore {
        CLR_NONE | CLR_DEFAULT => sys_color(COLOR_BTNTEXT),
        colour => colorref_to_rgb(colour),
    }
}

/// A bitmap as a brush's tiles: its colours, a monochrome one's bits in
/// the DC's colours.
fn bitmap_fill(surface: &Surface) -> Fill {
    let mono = surface.is_mono();
    let pixels = surface.pixels.iter().map(|&p| if mono { PatternPixel::Mono(p & 0xFF_FFFF == 0xFF_FFFF) } else { PatternPixel::Color(p & 0xFF_FFFF) }).collect();
    Fill::Pattern { width: surface.width, height: surface.height, pixels }
}

/// What the bar's background is, in its client coordinates (Wine's
/// REBAR_EraseBkGnd): the face over all of it, then each visible band's
/// rectangle in its colour and, with a bitmap, tiled with it from the
/// bar's corner, or the band's with RBBS_FIXEDBMP (a themed bar keeps
/// the bitmap). Each part: its rectangle, its fill, the tiles' origin.
fn background(rebar: &Rebar, placed: &[Placed], size: (i32, i32), themed: bool, bitmaps: &dyn Fn(u32) -> Option<Fill>) -> Vec<(Rect, Fill, (i32, i32))> {
    let mut parts = vec![(Rect::new(0, 0, size.0, size.1), Fill::Solid(sys_color(COLOR_BTNFACE)), (0, 0))];
    for placed in placed {
        let band = &rebar.bands[placed.index];
        let r = placed.rect;
        parts.push((r, Fill::Solid(back_colour(band, themed)), (0, 0)));
        if let Some(fill) = (band.bitmap != 0).then(|| bitmaps(band.bitmap)).flatten() {
            let origin = if band.style & RBBS_FIXEDBMP != 0 { (r.left, r.top) } else { (0, 0) };
            parts.push((r, fill, origin));
        }
    }
    parts
}

/// Draw the bar's background on `hdc` (WM_ERASEBKGND), or on the bar
/// itself when the DC is not one GDI knows.
fn erase(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    let (width, height) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height)).unwrap_or((0, 0));
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    let themed = ctx.shared.borrow().uxtheme.window_themed(hwnd);
    let placed = place(&rebar, width);
    let parts = {
        let shared = ctx.shared.borrow();
        let mut parts = background(&rebar, &placed, (width, height), themed, &|bitmap| shared.gdi.bitmap_surface(bitmap).map(bitmap_fill));
        parts.extend(separators(&rebar, &placed, width, themed).into_iter().map(|(r, c)| (r, Fill::Solid(c), (0, 0))));
        parts
    };
    let drawn = crate::win32::gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        for (rect, fill, origin) in &parts {
            let (ox, oy) = dctx.pt(origin.0, origin.1);
            target.fill_rect(dctx.rect(rect.left, rect.top, rect.right, rect.bottom), fill, crate::win32::gfx::R2_COPYPEN, (ox, oy), dctx.mono);
        }
    });
    if drawn.is_none() {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            let mono = crate::win32::gfx::MonoColors { foreground: 0, background: 0xFF_FFFF };
            let mut target = crate::win32::gfx::Target { surface: &mut *p.surface, clip: &p.clip };
            for (rect, fill, origin) in &parts {
                target.fill_rect(rect.offset(p.ox, p.oy), fill, crate::win32::gfx::R2_COPYPEN, (origin.0 + p.ox, origin.1 + p.oy), mono);
            }
        });
    }
}

/// What a band's header holds (Wine's REBAR_ValidateBand, a horizontal
/// bar): a gripper unless RBBS_NOGRIPPER when it can be moved (more than
/// one band that is not RBBS_FIXEDSIZE) or RBBS_GRIPPERALWAYS; its image;
/// its label unless RBBS_HIDETITLE. The child starts after it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Header {
    gripper: bool,
    image: bool,
    text: bool,
    /// cxHeader.
    width: i32,
    /// The height the header needs.
    height: i32,
}

fn header(rebar: &Rebar, band: &Band) -> Header {
    let movable = rebar.bands.iter().filter(|b| visible(b) && b.style & RBBS_FIXEDSIZE == 0).count();
    let gripper = band.style & RBBS_NOGRIPPER == 0 && (band.style & RBBS_GRIPPERALWAYS != 0 || (band.style & RBBS_FIXEDSIZE == 0 && movable > 1));
    let image = band.image != -1 && rebar.image_list != 0;
    let text = !band.text.is_empty() && band.style & RBBS_HIDETITLE == 0;
    let mut width = 0;
    let mut height = 0;
    if gripper {
        width += PRE_GRIPPER + GRIPPER_WIDTH + ALWAYS_SPACE;
    }
    if image {
        width += rebar.image_size.0 + POST_IMAGE;
        height = rebar.image_size.1 + 4;
    }
    if text {
        width += band.text_width + POST_TEXT;
        height = height.max(rebar.font.height());
    }
    if (image || text) && !gripper {
        width += ALWAYS_SPACE;
    }
    if band.style & RBBS_FIXEDHEADER != 0 {
        width = band.header;
    }
    Header { gripper, image, text, width, height }
}

/// How far a band's child is from the band's left edge: past the header,
/// and never nearer than the border.
fn lead(header: &Header) -> i32 {
    header.width.max(BORDER)
}

/// A laid-out band: its index, rectangle, header, and row.
struct Placed {
    index: usize,
    rect: Rect,
    header: Header,
    row: usize,
}

/// The space between bands and rows: 2 pixels with RBS_BANDBORDERS.
fn sep_width(rebar: &Rebar) -> i32 {
    if rebar.style & RBS_BANDBORDERS != 0 { SEP_WIDTH_SIZE } else { 0 }
}

/// A band's height: its child's with the border, or its header's.
fn band_height(band: &Band, header: &Header) -> i32 {
    (band.min_cy + 2 * BORDER).max(header.height)
}

/// The visible bands in a bar `width` wide (Wine's REBAR_Layout): a band
/// starts a new row with RBBS_BREAK or when the row's bands at their
/// smallest and it would not fit; in a row left to right, the last
/// taking the rest of the width; rows top to bottom, each as tall as its
/// tallest band with RBS_VARHEIGHT, else all as tall as the tallest of
/// all. With RBS_BANDBORDERS 2 pixels between bands and between rows.
fn place(rebar: &Rebar, width: i32) -> Vec<Placed> {
    let sep = sep_width(rebar);
    // Divide the rows: (index, header, wanted width) per band.
    let mut rows: Vec<Vec<(usize, Header, i32)>> = Vec::new();
    let mut x_min = 0;
    for index in (0..rebar.bands.len()).filter(|&i| visible(&rebar.bands[i])) {
        let band = &rebar.bands[index];
        let header = header(rebar, band);
        let smallest = band.min_cx + lead(&header) + BORDER;
        let wanted = band.cx.max(band.ideal).max(band.min_cx) + lead(&header) + BORDER;
        if rows.last().is_some_and(|row| !row.is_empty()) && (band.style & RBBS_BREAK != 0 || x_min + smallest > width) {
            rows.push(Vec::new());
            x_min = 0;
        } else {
            x_min += sep;
        }
        x_min += smallest;
        if rows.is_empty() {
            rows.push(Vec::new());
        }
        rows.last_mut().unwrap().push((index, header, wanted));
    }
    let row_height = |row: &[(usize, Header, i32)]| row.iter().map(|(i, h, _)| band_height(&rebar.bands[*i], h)).max().unwrap_or(0);
    let tallest = rows.iter().map(|row| row_height(row)).max().unwrap_or(0);
    let mut placed = Vec::new();
    let mut top = 0;
    for (n, row) in rows.iter().enumerate() {
        let height = if rebar.style & RBS_VARHEIGHT != 0 { row_height(row) } else { tallest };
        let mut left = 0;
        for (k, &(index, header, wanted)) in row.iter().enumerate() {
            let band_width = if k + 1 == row.len() { (width - left).max(wanted.min(width - left)) } else { wanted };
            placed.push(Placed { index, rect: Rect::new(left, top, left + band_width, top + height), header, row: n });
            left += band_width + sep;
        }
        top += height + sep;
    }
    placed
}

/// The etched lines of a bar with RBS_BANDBORDERS, in its client
/// coordinates (Wine's REBAR_EraseBkGnd, DrawEdge EDGE_ETCHED): below
/// each row across the bar (BF_BOTTOM), and left of each band not at the
/// bar's left edge (BF_RIGHT), the shadow then the highlight. A themed
/// bar's (DrawThemeEdge RP_BAND) is one line, as OTW's theme draws
/// edges. Each: a rectangle and its colour.
fn separators(rebar: &Rebar, placed: &[Placed], width: i32, themed: bool) -> Vec<(Rect, Rgb)> {
    if rebar.style & RBS_BANDBORDERS == 0 {
        return Vec::new();
    }
    let (shadow, light) = (sys_color(COLOR_BTNSHADOW), sys_color(COLOR_BTNHIGHLIGHT));
    let mut lines = Vec::new();
    let mut row = None;
    for p in placed {
        let r = p.rect;
        if row != Some(p.row) {
            row = Some(p.row);
            let y = r.bottom + SEP_WIDTH_SIZE;
            if themed {
                lines.push((Rect::new(r.left, y - 1, width, y), crate::win32::uxtheme::look::LINE_HOT));
            } else {
                lines.push((Rect::new(r.left, y - 2, width, y - 1), shadow));
                lines.push((Rect::new(r.left, y - 1, width, y), light));
            }
        }
        if r.left > 0 {
            let x = r.left;
            if themed {
                lines.push((Rect::new(x - 1, r.top, x, r.bottom), crate::win32::uxtheme::look::LINE_HOT));
            } else {
                lines.push((Rect::new(x - 2, r.top, x - 1, r.bottom), shadow));
                lines.push((Rect::new(x - 1, r.top, x, r.bottom), light));
            }
        }
    }
    lines
}

fn window_width(ctx: &ApiContext, hwnd: u32) -> i32 {
    ctx.shared.borrow().gui.window(hwnd).map(|w| w.width).unwrap_or(0)
}

/// The bar's state, its style (RBS_BANDBORDERS, RBS_VARHEIGHT) the
/// window's as it is now.
fn with_rebar<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Rebar) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    let style = shared.gui.window(hwnd).map(|w| w.style);
    let rebar = shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().rebars.entry(hwnd).or_default();
    if let Some(style) = style {
        rebar.style = style;
    }
    f(rebar)
}

/// Read a REBARBANDINFO's fields its mask names into `band`.
fn apply(memory: &mut dyn GuestMemory, band: &mut Band, info: u32, wide: bool) {
    let v = View::new(memory, &REBARBANDINFO, info);
    let mask = v.get32(memory, 1);
    if mask & RBBIM_TEXT != 0 {
        let at = v.get32(memory, 5);
        band.text = if at < 0x10000 {
            Vec::new()
        } else if wide {
            crate::win32::unicode::read_wstr(memory, at)
        } else {
            crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr(memory, at))
        };
    }
    if mask & RBBIM_STYLE != 0 {
        band.style = (band.style & RBBS_FIXEDHEADER) | (v.get32(memory, 2) & !RBBS_FIXEDHEADER);
    }
    if mask & RBBIM_IMAGE != 0 {
        band.image = v.get32(memory, 7) as i32;
    }
    if mask & RBBIM_COLORS != 0 {
        band.fore = v.get32(memory, 3);
        band.back = v.get32(memory, 4);
    }
    if mask & RBBIM_BACKGROUND != 0 {
        band.bitmap = v.get32(memory, 12);
    }
    if mask & RBBIM_HEADERSIZE != 0 {
        band.header = v.get32(memory, 19) as i32;
        band.style |= RBBS_FIXEDHEADER;
    }
    if mask & RBBIM_CHILD != 0 {
        band.child = v.get32(memory, 8);
    }
    if mask & RBBIM_CHILDSIZE != 0 {
        band.min_cx = v.get32(memory, 9) as i32;
        band.min_cy = v.get32(memory, 10) as i32;
    }
    if mask & RBBIM_SIZE != 0 {
        band.cx = v.get32(memory, 11) as i32;
    }
    if mask & RBBIM_ID != 0 {
        band.id = v.get32(memory, 13);
    }
    if mask & RBBIM_IDEALSIZE != 0 {
        band.ideal = v.get32(memory, 17) as i32;
    }
    if mask & RBBIM_LPARAM != 0 {
        band.lparam = v.get32(memory, 18);
    }
}

/// Fill a REBARBANDINFO from `band`, as its mask asks.
fn fill(memory: &mut dyn GuestMemory, band: &Band, info: u32, wide: bool) {
    let v = View::new(memory, &REBARBANDINFO, info);
    let mask = v.get32(memory, 1);
    // The label into lpText's cch characters: UTF-16 for W, the code
    // page's for A.
    let (at, capacity) = (v.get32(memory, 5), v.get32(memory, 6) as usize);
    if mask & RBBIM_TEXT != 0 && at != 0 && capacity > 0 {
        if wide {
            let count = band.text.len().min(capacity - 1);
            crate::win32::unicode::write_wide(memory, at, &band.text[..count], true);
        } else {
            let mut bytes = crate::win32::unicode::wide_to_ansi(&band.text);
            bytes.truncate(capacity - 1);
            bytes.push(0);
            let _ = memory.write_bytes(at, &bytes);
        }
    }
    // clrBack's CLR_DEFAULT reads back as the face (Wine's
    // REBAR_GetBandInfoT).
    let back = if band.back == CLR_DEFAULT { rgb_to_colorref(sys_color(COLOR_BTNFACE)) } else { band.back };
    for (bit, index, value) in [
        (RBBIM_STYLE, 2, band.style),
        (RBBIM_COLORS, 3, band.fore),
        (RBBIM_COLORS, 4, back),
        (RBBIM_BACKGROUND, 12, band.bitmap),
        (RBBIM_IMAGE, 7, band.image as u32),
        (RBBIM_CHILD, 8, band.child),
        (RBBIM_CHILDSIZE, 9, band.min_cx as u32),
        (RBBIM_CHILDSIZE, 10, band.min_cy as u32),
        (RBBIM_SIZE, 11, band.cx as u32),
        (RBBIM_ID, 13, band.id),
        (RBBIM_IDEALSIZE, 17, band.ideal as u32),
        (RBBIM_LPARAM, 18, band.lparam),
        (RBBIM_HEADERSIZE, 19, band.header as u32),
    ] {
        if mask & bit != 0 {
            v.set(memory, index, value);
        }
    }
}

fn visible(band: &Band) -> bool {
    band.style & RBBS_HIDDEN == 0
}

/// The bar's height in a bar `width` wide: its rows' and the space
/// between them.
fn height(rebar: &Rebar, width: i32) -> i32 {
    place(rebar, width).iter().map(|p| p.rect.bottom).max().unwrap_or(0)
}

/// Lay the bands out left to right, the last taking the rest of the width;
/// size the bar to its parent's width and the bands' height.
fn layout(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    let (parent, x, y) = {
        let shared = ctx.shared.borrow();
        match shared.gui.window(hwnd) {
            Some(w) => (w.parent, w.x, w.y),
            None => return,
        }
    };
    let width = ctx.shared.borrow().gui.window(parent).map(|w| user::client_size(w).0).unwrap_or(0);
    let placed = place(&rebar, width);
    let bar_height = placed.iter().map(|p| p.rect.bottom).max().unwrap_or(0);
    user::set_window_pos(ctx, memory, hwnd, 0, x, y, width, bar_height, 0x4 | 0x10); // NOZORDER | NOACTIVATE
    for placed in placed {
        let band = &rebar.bands[placed.index];
        if band.child != 0 {
            let lead = lead(&placed.header);
            user::set_window_pos(
                ctx,
                memory,
                band.child,
                0,
                placed.rect.left + lead,
                // Centred in its band (Wine's REBAR_CalcHorzBand).
                placed.rect.top + (placed.rect.height() - band.min_cy) / 2,
                (placed.rect.width() - lead - BORDER).max(0),
                band.min_cy,
                0x4 | 0x10,
            );
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// A label's width as drawn in `font`.
fn text_width(ctx: &ApiContext, font: &LabelFont, text: &[u16]) -> i32 {
    font.width(ctx, text)
}

/// Where a band's label goes in its text rectangle: DT_CENTER |
/// DT_VCENTER | DT_SINGLELINE.
fn label_origin(font: &LabelFont, text: Rect, width: i32) -> (i32, i32) {
    (text.left + (text.width() - width) / 2, text.top + (text.height() - font.height()) / 2)
}

/// Where a band's header parts go (Wine's REBAR_CalcHorzBand): the
/// gripper, the image's left, and the label's rectangle.
fn header_parts(rebar: &Rebar, placed: &Placed) -> (Option<Rect>, i32, Rect) {
    let r = placed.rect;
    let h = &placed.header;
    let (gripper, mut x) = if h.gripper {
        let g = Rect::new(r.left + PRE_GRIPPER, r.top + 2, r.left + PRE_GRIPPER + GRIPPER_WIDTH, r.bottom - 2);
        (Some(g), g.right + ALWAYS_SPACE)
    } else {
        (None, r.left + if h.image || h.text { ALWAYS_SPACE } else { 0 })
    };
    let image_x = x;
    if h.image {
        x += rebar.image_size.0 + POST_IMAGE;
    }
    let text = Rect::new(x, r.top + 1, (r.left + h.width - POST_TEXT).max(x), r.bottom - 1);
    (gripper, image_x, text)
}

/// Draw the bands' headers: the gripper (a raised edge), the label
/// centred in its rectangle in the bar's face with what it lacks linked,
/// then the images.
fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    let width = ctx.shared.borrow().gui.window(hwnd).map(|w| w.width).unwrap_or(0);
    let placed = place(&rebar, width);
    let lines: Vec<Option<FaceLine>> = placed.iter().map(|p| if p.header.text { rebar.font.line(ctx, &rebar.bands[p.index].text) } else { None }).collect();
    {
        let mut shared = ctx.shared.borrow_mut();
        let themed = shared.uxtheme.window_themed(hwnd);
        user::with_painter(&mut shared, hwnd, true, |p| draw_headers(p, &rebar, &placed, &lines, themed));
    }
    // Labels in a TrueType font, on the DC.
    if matches!(rebar.font, LabelFont::TrueType { .. }) {
        for placed in placed.iter().filter(|p| p.header.text) {
            let band = &rebar.bands[placed.index];
            let (_, _, text) = header_parts(&rebar, placed);
            let (x, y) = label_origin(&rebar.font, text, band.text_width);
            rebar.font.draw_on_dc(ctx, memory, hdc, x, y, &band.text, fore_colour(band), text);
        }
    }
    for placed in placed.iter().filter(|p| p.header.image) {
        let band = &rebar.bands[placed.index];
        let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&rebar.image_list).and_then(|l| l.images.get(band.image.max(0) as usize).cloned());
        if let Some(image) = image {
            let (_, x, _) = header_parts(&rebar, placed);
            draw_image(ctx, memory, hdc, x, placed.rect.top, &image, None, false);
        }
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// A themed bar's gripper is the theme's (Wine's REBAR_DrawGripper:
/// DrawThemeBackground RP_GRIPPER), else a raised edge.
fn draw_headers(p: &mut user::Painter<'_>, rebar: &Rebar, placed: &[Placed], lines: &[Option<FaceLine>], themed: bool) {
    use crate::win32::uxtheme::look;
    for (placed, line) in placed.iter().zip(lines) {
        let (gripper, _, text) = header_parts(rebar, placed);
        // RP_GRIPPER.
        if let Some((g, gripper_look)) = gripper.zip(themed.then(|| look::look(look::Class::Rebar, 1, 0)).flatten()) {
            crate::win32::uxtheme::draw::draw(p, &gripper_look, g);
        } else if let Some(g) = gripper {
            // DrawEdge(BDR_RAISEDINNER, BF_RECT | BF_MIDDLE).
            p.fill(g, sys_color(15));
            p.hline(g.left, g.right - 1, g.top, sys_color(20));
            p.vline(g.left, g.top, g.bottom - 1, sys_color(20));
            p.hline(g.left, g.right, g.bottom - 1, sys_color(16));
            p.vline(g.right - 1, g.top, g.bottom, sys_color(16));
        }
        if let (Some(line), LabelFont::Face(face)) = (line, &rebar.font) {
            // DT_CENTER | DT_VCENTER | DT_SINGLELINE, cut at the rectangle.
            let (x, y) = label_origin(&rebar.font, text, line.width(face));
            let saved = p.clip.clone();
            p.clip = saved.intersect_rect(&text.offset(p.ox, p.oy));
            p.line_in(face, x, y, line, fore_colour(&rebar.bands[placed.index]));
            p.clip = saved;
        }
    }
}

pub fn rebar_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match msg {
        // RB_INSERTBANDA/W (index, info)
        0x0401 | 0x040A => {
            let mut band = with_rebar(ctx, hwnd, |r| r.new_band());
            apply(memory, &mut band, lparam, msg == 0x040A);
            band.text_width = text_width(ctx, &with_rebar(ctx, hwnd, |r| r.font), &band.text);
            if band.child != 0 {
                if let Some(child) = ctx.shared.borrow_mut().gui.window_mut(band.child) {
                    child.parent = hwnd;
                }
            }
            with_rebar(ctx, hwnd, |r| {
                let at = if wparam as i32 == -1 { r.bands.len() } else { (wparam as usize).min(r.bands.len()) };
                r.bands.insert(at, band);
            });
            layout(ctx, memory, hwnd);
            1
        }
        // RB_DELETEBAND
        0x0402 => {
            let removed = with_rebar(ctx, hwnd, |r| ((wparam as usize) < r.bands.len()).then(|| r.bands.remove(wparam as usize)).is_some());
            layout(ctx, memory, hwnd);
            u32::from(removed)
        }
        // RB_SETBANDINFOA/W (index, info)
        0x0406 | 0x040B => {
            let band = with_rebar(ctx, hwnd, |r| r.bands.get(wparam as usize).cloned());
            let Some(mut band) = band else { return 0 };
            apply(memory, &mut band, lparam, msg == 0x040B);
            band.text_width = text_width(ctx, &with_rebar(ctx, hwnd, |r| r.font), &band.text);
            with_rebar(ctx, hwnd, |r| r.bands[wparam as usize] = band);
            layout(ctx, memory, hwnd);
            1
        }
        // RB_GETBANDINFOW/A
        0x041C | 0x041D => match with_rebar(ctx, hwnd, |r| r.bands.get(wparam as usize).cloned()) {
            Some(mut band) => {
                // cxHeader as laid out, unless the program gave it.
                if band.style & RBBS_FIXEDHEADER == 0 {
                    band.header = with_rebar(ctx, hwnd, |r| header(r, &band).width);
                }
                fill(memory, &band, lparam, msg == 0x041C);
                1
            }
            None => 0,
        },
        // RB_GETBANDCOUNT
        0x040C => with_rebar(ctx, hwnd, |r| r.bands.len() as u32),
        // RB_GETROWCOUNT
        0x040D => {
            let width = window_width(ctx, hwnd);
            with_rebar(ctx, hwnd, |r| place(r, width).last().map_or(0, |p| p.row as u32 + 1))
        }
        // RB_GETROWHEIGHT (index): the height of the band's row.
        0x040E => {
            let width = window_width(ctx, hwnd);
            with_rebar(ctx, hwnd, |r| place(r, width).iter().find(|p| p.index == wparam as usize).map_or(0, |p| p.rect.height() as u32))
        }
        // RB_GETBARHEIGHT
        0x041B => {
            let width = window_width(ctx, hwnd);
            with_rebar(ctx, hwnd, |r| height(r, width) as u32)
        }
        // RB_IDTOINDEX
        0x0410 => with_rebar(ctx, hwnd, |r| r.bands.iter().position(|b| b.id == wparam).map(|i| i as u32).unwrap_or(u32::MAX)),
        // RB_SHOWBAND (index, show)
        0x0423 => {
            let changed = with_rebar(ctx, hwnd, |r| match r.bands.get_mut(wparam as usize) {
                Some(band) => {
                    if lparam != 0 {
                        band.style &= !RBBS_HIDDEN;
                    } else {
                        band.style |= RBBS_HIDDEN;
                    }
                    Some(band.child)
                }
                None => None,
            });
            match changed {
                Some(child) => {
                    if child != 0 {
                        user::show_window(ctx, memory, child, if lparam != 0 { 5 } else { 0 });
                    }
                    layout(ctx, memory, hwnd);
                    1
                }
                None => 0,
            }
        }
        // RB_GETRECT (index, RECT*): the band as laid out.
        0x0409 => {
            let (rebar, width) = (with_rebar(ctx, hwnd, |r| r.clone()), ctx.shared.borrow().gui.window(hwnd).map(|w| w.width).unwrap_or(0));
            match place(&rebar, width).into_iter().find(|p| p.index == wparam as usize) {
                Some(placed) => {
                    let _ = crate::win32::gdi::write_rect(memory, lparam, placed.rect);
                    1
                }
                None => 0,
            }
        }
        // RB_SETBARINFO (REBARINFO*: cbSize, fMask, himl): the image list
        // the bands' RBBIM_IMAGE index; RB_GETBARINFO.
        0x0404 => {
            let mask = memory.read_u32(lparam + 4).unwrap_or(0);
            if mask & RBIM_IMAGELIST != 0 {
                let list = memory.read_ptr(lparam + 8).unwrap_or(0) as u32;
                let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| (l.width, l.height)).unwrap_or((0, 0));
                with_rebar(ctx, hwnd, |r| (r.image_list, r.image_size) = (list, size));
                layout(ctx, memory, hwnd);
            }
            1
        }
        0x0403 => {
            if memory.read_u32(lparam + 4).unwrap_or(0) & RBIM_IMAGELIST != 0 {
                let list = with_rebar(ctx, hwnd, |r| r.image_list);
                let _ = memory.write_ptr(lparam + 8, list as u64);
            }
            1
        }
        // RB_SETBKCOLOR, RB_SETTEXTCOLOR: the colours of bands added
        // after; the old one back (Wine's REBAR_SetBkColor).
        0x0413 => with_rebar(ctx, hwnd, |r| core::mem::replace(&mut r.back, lparam)),
        0x0415 => with_rebar(ctx, hwnd, |r| core::mem::replace(&mut r.text, lparam)),
        // RB_GETBKCOLOR (CLR_DEFAULT as the face), RB_GETTEXTCOLOR.
        0x0414 => match with_rebar(ctx, hwnd, |r| r.back) {
            CLR_DEFAULT => rgb_to_colorref(sys_color(COLOR_BTNFACE)),
            colour => colour,
        },
        0x0416 => with_rebar(ctx, hwnd, |r| r.text),
        // RB_MAXIMIZEBAND, RB_MINIMIZEBAND, RB_SETPARENT, ...
        0x041E | 0x041F | 0x0407 => 1,
        // RB_GETBANDBORDERS (index, RECT*): the space around the child,
        // the header's on the left; with RBS_BANDBORDERS cxHeader + 4 on
        // the left, 1 above and below, as Windows (Wine's
        // REBAR_GetBandBorders).
        0x0422 => {
            let borders = with_rebar(ctx, hwnd, |r| {
                r.bands.get(wparam as usize).map(|b| {
                    let header = header(r, b);
                    if r.style & RBS_BANDBORDERS != 0 { Rect::new(header.width + 4, 1, 0, 1) } else { Rect::new(lead(&header), BORDER, BORDER, BORDER) }
                })
            });
            let Some(borders) = borders else { return 0 };
            let _ = crate::win32::gdi::write_rect(memory, lparam, borders);
            1
        }
        0x0400..=0x04FF => 0,
        // WM_SETFONT (REBAR_SetFont, #750): the bands' labels measured
        // again in the font (0: the default), the headers and the bar's
        // height following; WM_GETFONT gives it back (DefWindowProc).
        user::WM_SETFONT => {
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            let font = LabelFont::of(ctx, wparam);
            let texts: Vec<Vec<u16>> = with_rebar(ctx, hwnd, |r| {
                r.font = font;
                r.bands.iter().map(|b| b.text.clone()).collect()
            });
            let widths: Vec<i32> = texts.iter().map(|t| text_width(ctx, &font, t)).collect();
            with_rebar(ctx, hwnd, |r| {
                for (band, width) in r.bands.iter_mut().zip(widths) {
                    band.text_width = width;
                }
            });
            layout(ctx, memory, hwnd);
            0
        }
        user::WM_SIZE => {
            layout(ctx, memory, hwnd);
            0
        }
        // A new style (RBS_BANDBORDERS, RBS_VARHEIGHT): laid out again.
        user::WM_STYLECHANGED => {
            layout(ctx, memory, hwnd);
            0
        }
        user::WM_DESTROY => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().rebars.remove(&hwnd);
            0
        }
        user::WM_PAINT => {
            paint(ctx, memory, hwnd);
            0
        }
        // WM_ERASEBKGND: the bands' colours and bitmaps on the DC given,
        // so a transparent toolbar's DC (its origin moved under the band,
        // #769) gets the part under it (#779).
        user::WM_ERASEBKGND => {
            erase(ctx, memory, hwnd, wparam);
            1
        }
        // Notifications and commands from the bands' children go to the
        // rebar's parent.
        user::WM_COMMAND | 0x004E => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
            if parent != 0 { user::send(ctx, memory, parent, msg, wparam, lparam) } else { 0 }
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// A fixed band holding `child`, its colour `back`, for other modules'
/// tests (a toolbar in a band, #779).
#[cfg(test)]
pub(crate) fn test_band(ctx: &ApiContext, hwnd: u32, child: u32, min: (i32, i32), back: Rgb) {
    with_rebar(ctx, hwnd, |r| {
        let band = Band { child, min_cx: min.0, min_cy: min.1, style: RBBS_FIXEDSIZE, back: rgb_to_colorref(back), ..r.new_band() };
        r.bands.push(band);
    });
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// #717: a band's label (RBBIM_TEXT) kept as UTF-16: RB_GETBANDINFOW
    /// gives a W program's text back whole, RB_GETBANDINFOA in the code
    /// page's form, cut to cch. REBARBANDINFO in the process's layout.
    #[test]
    fn a_bands_label_comes_back_whole() {
        use crate::win32::unicode;
        for ptr in [4u32, 8] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
            let hwnd = 0x600;
            let units: Vec<u16> = "Zażółć 😀 漢字".encode_utf16().collect();
            unicode::write_wide(&mut memory, 0x2_2000, &units, true);
            let info = 0x2_1000;
            let v = View::new(&memory, &REBARBANDINFO, info);
            for (field, value) in [(0, REBARBANDINFO.size(ptr == 8)), (1, RBBIM_TEXT | RBBIM_ID), (5, 0x2_2000), (13, 7)] {
                v.set(&mut memory, field, value);
            }
            assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x040A, u32::MAX, info), 1, "RB_INSERTBANDW");
            for (field, value) in [(1, RBBIM_TEXT), (5, 0x2_3000), (6, 64)] {
                v.set(&mut memory, field, value);
            }
            assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041C, 0, info), 1, "RB_GETBANDINFOW");
            assert_eq!(unicode::read_wstr(&mut memory, 0x2_3000), units, "{ptr}");
            rebar_proc(&ctx, &mut memory, hwnd, 0x041D, 0, info);
            assert_eq!(crate::win32::read_cstr(&mut memory, 0x2_3000), unicode::wide_to_ansi(&units));
            v.set(&mut memory, 6, 4);
            rebar_proc(&ctx, &mut memory, hwnd, 0x041C, 0, info);
            assert_eq!(unicode::read_wstr(&mut memory, 0x2_3000), units[..3], "cut to cch");
        }
    }

    // ── #731: headers ────────────────────────────────────────────────

    /// A rebar 400 wide in a parent 400 wide.
    fn bar() -> (ApiContext, crate::win32::nt6::testing::Sparse, u32) {
        let ctx = ApiContext::default();
        let memory = crate::win32::nt6::testing::Sparse::new(4);
        let (parent, hwnd) = (0x800, 0x801);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 400, height: 300, visible: true, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, class: "ReBarWindow32".into(), width: 400, height: 30, visible: true, ..Default::default() });
        }
        (ctx, memory, hwnd)
    }

    /// RB_INSERTBANDW of a band: (style, label, child, cxMinChild, cyMinChild).
    fn insert(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, style: u32, text: &str, child: u32, min: (u32, u32)) {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide(memory, 0x2_2000, &units, true);
        let info = 0x2_1000;
        let _ = memory.write_bytes(info, &[0u8; 0x80]);
        let v = View::new(memory, &REBARBANDINFO, info);
        let mut mask = RBBIM_STYLE | RBBIM_CHILDSIZE;
        if !text.is_empty() {
            mask |= RBBIM_TEXT;
        }
        if child != 0 {
            mask |= RBBIM_CHILD;
        }
        for (field, value) in [(0, REBARBANDINFO.size(false)), (1, mask), (2, style), (5, 0x2_2000), (8, child), (9, min.0), (10, min.1)] {
            v.set(memory, field, value);
        }
        assert_eq!(rebar_proc(ctx, memory, hwnd, 0x040A, u32::MAX, info), 1);
    }

    /// cxHeader as RB_GETBANDINFOW gives it, and the style.
    fn header_of(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, band: u32) -> (i32, u32) {
        let info = 0x2_4000;
        let v = View::new(memory, &REBARBANDINFO, info);
        v.set(memory, 0, REBARBANDINFO.size(false));
        v.set(memory, 1, RBBIM_HEADERSIZE | RBBIM_STYLE);
        rebar_proc(ctx, memory, hwnd, 0x041C, band, info);
        (v.get32(memory, 19) as i32, v.get32(memory, 2))
    }

    fn width_of(ctx: &ApiContext, text: &str) -> i32 {
        text_width(ctx, &LabelFont::default(), &text.encode_utf16().collect::<Vec<u16>>())
    }

    /// #731: a band's header (Wine's test_bandinfo): a lone band's label
    /// with 4 pixels before and after it; with a second band both get a
    /// gripper (2 + 3 + 4 pixels); RBBS_NOGRIPPER and RBBS_HIDETITLE
    /// take theirs out; RBBIM_HEADERSIZE fixes the width and shows as
    /// style 0x40000000.
    #[test]
    fn a_bands_header_holds_its_gripper_and_label() {
        let (ctx, mut memory, hwnd) = bar();
        let abc = width_of(&ctx, "ABC");
        insert(&ctx, &mut memory, hwnd, 0, "ABC", 0, (15, 20));
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 0), (4 + abc + 4, 0), "a lone band: no gripper");
        insert(&ctx, &mut memory, hwnd, 0, "", 0, (0, 0));
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 0).0, 9 + abc + 4, "a gripper once there are two");
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 1).0, 9, "a gripper alone");
        let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
        let mut band = rebar.bands[0].clone();
        band.style = RBBS_NOGRIPPER;
        assert_eq!(header(&rebar, &band).width, 4 + abc + 4);
        band.style = RBBS_HIDETITLE;
        assert_eq!(header(&rebar, &band), Header { gripper: true, image: false, text: false, width: 9, height: 0 });
        band.style = RBBS_FIXEDSIZE;
        assert!(!header(&rebar, &band).gripper, "a fixed band cannot be moved");
        // RB_SETBARINFO's image list: a band's RBBIM_IMAGE in its header,
        // 2 pixels after it.
        let list = crate::win32::commctrl::add_image_list(&ctx, crate::win32::commctrl::ImageList::new(16, 16, 0, 1, 1));
        for (at, value) in [(0x2_6000, 12), (0x2_6004, RBIM_IMAGELIST), (0x2_6008, list)] {
            let _ = memory.write_u32(at, value);
        }
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0404, 0, 0x2_6000), 1, "RB_SETBARINFO");
        let _ = memory.write_u32(0x2_6008, 0);
        rebar_proc(&ctx, &mut memory, hwnd, 0x0403, 0, 0x2_6000);
        assert_eq!(memory.read_u32(0x2_6008), Some(list), "RB_GETBARINFO");
        let info = 0x2_1000;
        let v = View::new(&memory, &REBARBANDINFO, info);
        v.set(&mut memory, 1, RBBIM_IMAGE);
        v.set(&mut memory, 7, 0);
        rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 1, info);
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 1).0, 9 + 16 + 2);
        // RBBIM_HEADERSIZE.
        let info = 0x2_1000;
        let v = View::new(&memory, &REBARBANDINFO, info);
        v.set(&mut memory, 1, RBBIM_HEADERSIZE);
        v.set(&mut memory, 19, 50);
        rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 0, info);
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 0), (50, RBBS_FIXEDHEADER));
    }

    /// #731: the child is placed after the header, RB_GETBANDBORDERS
    /// gives the header's width on the left; a band without a header
    /// keeps its child at the border as before. RB_GETRECT follows the
    /// layout; the bar is as tall as a label when its band is.
    #[test]
    fn a_bands_child_starts_after_its_header() {
        let (ctx, mut memory, hwnd) = bar();
        let child = 0x900;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, width: 10, height: 10, visible: true, ..Default::default() });
        insert(&ctx, &mut memory, hwnd, 0, "", child, (100, 22));
        assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.y)), Some((BORDER, BORDER)), "no header: as before");
        let label = "Address";
        let info = 0x2_1000;
        crate::win32::unicode::write_wide(&mut memory, 0x2_2000, &label.encode_utf16().collect::<Vec<u16>>(), true);
        let v = View::new(&memory, &REBARBANDINFO, info);
        v.set(&mut memory, 1, RBBIM_TEXT);
        v.set(&mut memory, 5, 0x2_2000);
        rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 0, info);
        let header = 4 + width_of(&ctx, label) + 4;
        assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.width)), Some((header, 400 - header - BORDER)));
        rebar_proc(&ctx, &mut memory, hwnd, 0x0422, 0, 0x2_5000);
        assert_eq!(memory.read_u32(0x2_5000), Some(header as u32), "RB_GETBANDBORDERS");
        rebar_proc(&ctx, &mut memory, hwnd, 0x0409, 0, 0x2_5000);
        assert_eq!((memory.read_u32(0x2_5008), memory.read_u32(0x2_500C)), (Some(400), Some(26)), "RB_GETRECT");
        let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
        let placed = place(&rebar, 400);
        let (gripper, _, text) = header_parts(&rebar, &placed[0]);
        assert_eq!((gripper, text), (None, Rect::new(4, 1, header - 4, 25)));
    }

    /// #731: the header is drawn: a gripper as a raised edge, the label
    /// in button text centred in its rectangle, nothing of it on the
    /// child's side.
    #[test]
    fn a_bands_header_is_drawn() {
        use crate::win32::gfx::{Region, Surface};
        let ctx = ApiContext::default();
        let mut rebar = Rebar::default();
        for text in ["Zażółć 😀 漢字", ""] {
            let units: Vec<u16> = text.encode_utf16().collect();
            rebar.bands.push(Band { text_width: text_width(&ctx, &LabelFont::default(), &units), text: units, min_cy: 22, min_cx: 50, ..Band::new() });
        }
        let placed = place(&rebar, 400);
        let face = crate::win32::gfx::pick_face(13, false);
        let lines: Vec<Option<FaceLine>> = placed.iter().map(|p| p.header.text.then(|| FaceLine::new(&ctx, face, &rebar.bands[p.index].text))).collect();
        let (w, h) = (400, 26);
        let mut surface = Surface::new(w, h, 32);
        surface.pixels = vec![sys_color(15); (w * h) as usize];
        let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0 };
        draw_headers(&mut p, &rebar, &placed, &lines, false);
        let at = |x: i32, y: i32| surface.pixels[(y * w + x) as usize] & 0xFFFFFF;
        assert_eq!((at(2, 2), at(4, 23)), (sys_color(20) & 0xFFFFFF, sys_color(16) & 0xFFFFFF), "the first gripper's edges");
        let second = placed[1].rect.left;
        assert_eq!(at(second + 2, 5), sys_color(20) & 0xFFFFFF, "the second's");
        let header = placed[0].header.width;
        let text = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| at(x, y) == sys_color(18) & 0xFFFFFF).collect::<Vec<_>>();
        assert!(text.len() > 20, "the label drawn");
        assert!(text.iter().all(|&(x, _)| x >= 9 && x < header - 4), "inside its rectangle");
    }

    /// #750: WM_SETFONT gives the bar a font (REBAR_SetFont): WM_GETFONT
    /// gives it back, the bands' labels are measured again in it, the
    /// headers widen and the bar is as tall as a line of it; WM_SETFONT(0)
    /// goes back to the GUI face.
    #[test]
    fn a_rebar_measures_its_labels_in_the_font_wm_setfont_gives() {
        let (ctx, mut memory, hwnd) = bar();
        insert(&ctx, &mut memory, hwnd, 0, "Address", 0, (100, 10));
        let small = header_of(&ctx, &mut memory, hwnd, 0).0;
        assert_eq!(small, 4 + width_of(&ctx, "Address") + 4);
        let lf = crate::win32::gdi::LogFont { height: -30, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"MS Sans Serif".to_vec() };
        let big = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
        rebar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, big, 1);
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0), big, "WM_GETFONT");
        let face = ctx.shared.borrow().gdi.font(big).face();
        let wide = FaceLine::new(&ctx, face, &"Address".encode_utf16().collect::<Vec<u16>>()).width(face);
        assert!(wide > small - 8);
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 0).0, 4 + wide + 4);
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041B, 0, 0) as i32, face.height.max(10 + 2 * BORDER), "RB_GETBARHEIGHT");
        rebar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, 0, 1);
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 0).0, small, "the default again");
        // A band added after WM_SETFONT is measured in the font.
        rebar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, big, 1);
        insert(&ctx, &mut memory, hwnd, RBBS_NOGRIPPER, "Address", 0, (10, 10));
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 1).0, 4 + wide + 4);
    }

    // ── #779: colours and bitmaps ────────────────────────────────────

    /// RB_GETBANDINFOW's clrFore, clrBack and hbmBack for band `band`.
    fn colours_of(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, band: u32) -> (u32, u32, u32) {
        let info = 0x2_4000;
        let v = View::new(memory, &REBARBANDINFO, info);
        v.set(memory, 0, REBARBANDINFO.size(false));
        v.set(memory, 1, RBBIM_COLORS | RBBIM_BACKGROUND);
        assert_eq!(rebar_proc(ctx, memory, hwnd, 0x041C, band, info), 1);
        (v.get32(memory, 3), v.get32(memory, 4), v.get32(memory, 12))
    }

    /// #779, as Wine's REBAR_InsertBandT, REBAR_SetBkColor and
    /// REBAR_GetBandInfoT: a band takes the bar's RB_SETBKCOLOR and
    /// RB_SETTEXTCOLOR colours when added (the button face and text
    /// before any); each answers the old colour, RB_GETBKCOLOR and
    /// RB_GETTEXTCOLOR the new; RBBIM_COLORS and RBBIM_BACKGROUND set and
    /// read a band's, CLR_DEFAULT's background reading back as the face.
    #[test]
    fn a_bands_colours_come_from_the_bar_and_read_back() {
        let (ctx, mut memory, hwnd) = bar();
        let (face, text) = (rgb_to_colorref(sys_color(15)), rgb_to_colorref(sys_color(18)));
        assert_eq!((rebar_proc(&ctx, &mut memory, hwnd, 0x0414, 0, 0), rebar_proc(&ctx, &mut memory, hwnd, 0x0416, 0, 0)), (CLR_NONE, CLR_NONE));
        insert(&ctx, &mut memory, hwnd, 0, "A", 0, (10, 10));
        assert_eq!(colours_of(&ctx, &mut memory, hwnd, 0), (text, face, 0), "the system's");
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0413, 0, 0x336699), CLR_NONE, "RB_SETBKCOLOR");
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0415, 0, 0x0000C0), CLR_NONE, "RB_SETTEXTCOLOR");
        assert_eq!((rebar_proc(&ctx, &mut memory, hwnd, 0x0414, 0, 0), rebar_proc(&ctx, &mut memory, hwnd, 0x0416, 0, 0)), (0x336699, 0x0000C0));
        insert(&ctx, &mut memory, hwnd, 0, "B", 0, (10, 10));
        assert_eq!(colours_of(&ctx, &mut memory, hwnd, 1), (0x0000C0, 0x336699, 0), "the bar's");
        assert_eq!(colours_of(&ctx, &mut memory, hwnd, 0), (text, face, 0), "the first as it was");
        let info = 0x2_1000;
        let v = View::new(&memory, &REBARBANDINFO, info);
        for (field, value) in [(1, RBBIM_COLORS | RBBIM_BACKGROUND), (3, CLR_DEFAULT), (4, CLR_DEFAULT), (12, 0x1234)] {
            v.set(&mut memory, field, value);
        }
        rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 1, info);
        assert_eq!(colours_of(&ctx, &mut memory, hwnd, 1), (CLR_DEFAULT, face, 0x1234));
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0413, 0, CLR_DEFAULT), 0x336699);
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0414, 0, 0), face, "CLR_DEFAULT as the face");
    }

    /// #779, as Wine's REBAR_EraseBkGnd: the face, then each band's
    /// rectangle in its colour (the face for CLR_NONE and CLR_DEFAULT,
    /// and in a themed bar), then its bitmap tiled from the bar's corner,
    /// or the band's with RBBS_FIXEDBMP, themed too.
    #[test]
    fn a_bars_background_is_its_bands_colours_and_bitmaps() {
        let mut rebar = Rebar::default();
        for (back, bitmap, style) in [(rgb_to_colorref(0x336699), 0, 0), (CLR_DEFAULT, 7, 0), (CLR_NONE, 7, RBBS_FIXEDBMP)] {
            rebar.bands.push(Band { back, bitmap, style: style | RBBS_FIXEDSIZE, min_cx: 50, min_cy: 20, ..Band::new() });
        }
        let placed = place(&rebar, 400);
        let tiles = |b: u32| (b == 7).then(|| Fill::Solid(0x00FF00));
        let solid = |f: &Fill| match f {
            Fill::Solid(c) => *c,
            _ => panic!("solid"),
        };
        for themed in [false, true] {
            let parts = background(&rebar, &placed, (400, 24), themed, &tiles);
            let summary: Vec<(Rect, u32, (i32, i32))> = parts.iter().map(|(r, f, o)| (*r, solid(f), *o)).collect();
            let (r0, r1, r2) = (placed[0].rect, placed[1].rect, placed[2].rect);
            assert_eq!(r2.right, 400, "the last to the end");
            let first = if themed { sys_color(15) } else { 0x336699 };
            assert_eq!(
                summary,
                [
                    (Rect::new(0, 0, 400, 24), sys_color(15), (0, 0)),
                    (r0, first, (0, 0)),
                    (r1, sys_color(15), (0, 0)),
                    (r1, 0x00FF00, (0, 0)),
                    (r2, sys_color(15), (0, 0)),
                    (r2, 0x00FF00, (r2.left, r2.top)),
                ],
                "themed {themed}"
            );
        }
        // A bitmap GDI does not know: no tiles.
        let parts = background(&rebar, &placed, (400, 24), false, &|_| None);
        assert_eq!(parts.len(), 4);
    }

    /// #779: WM_ERASEBKGND draws the bands on the DC it is given, its
    /// origin moved as a transparent toolbar's in a band is (#769): the
    /// toolbar gets its band's colour, and the band's bitmap tiled from
    /// the band's corner (RBBS_FIXEDBMP), only where the toolbar is; the
    /// band's label in its clrFore.
    #[test]
    fn a_toolbar_in_a_band_gets_the_bands_colour_and_bitmap() {
        use crate::win32::gdi::{Bitmap, DcTarget, GdiObject};
        let (ctx, mut memory, hwnd) = bar();
        let child = 0x900;
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = 0x5000_0000;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
        insert(&ctx, &mut memory, hwnd, RBBS_FIXEDSIZE, "", 0, (100, 22));
        insert(&ctx, &mut memory, hwnd, RBBS_FIXEDSIZE | RBBS_FIXEDBMP, "", child, (100, 22));
        // A 2 x 1 bitmap: red, blue.
        let mut surface = Surface::new(2, 1, 24);
        surface.pixels = vec![0xFF0000, 0x0000FF];
        let bitmap = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
        let info = 0x2_1000;
        let v = View::new(&memory, &REBARBANDINFO, info);
        for (field, value) in [(1, RBBIM_COLORS), (3, CLR_DEFAULT), (4, rgb_to_colorref(0x00AA00))] {
            v.set(&mut memory, field, value);
        }
        rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 0, info);
        let (x, y, width) = ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.y, w.width)).unwrap();
        assert!(x > 100 && width > 100, "the child in the second band: {x} {width}");
        user::ensure_surface(&mut ctx.shared.borrow_mut(), 0x800);
        let erase = |memory: &mut crate::win32::nt6::testing::Sparse| {
            let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Window { hwnd: child, client: true, paint: None });
            ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc).unwrap().attrs.window_org = (x, y);
            assert_eq!(rebar_proc(&ctx, memory, hwnd, user::WM_ERASEBKGND, hdc, 0), 1);
            ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
            ctx.shared.borrow().gdi.surfaces[&0x800].clone()
        };
        // Its colour: the bar's (the face) here; band 0's green not on it.
        let s = erase(&mut memory);
        let at = |s: &Surface, px: i32, py: i32| s.get(px, py).unwrap() & 0xFF_FFFF;
        assert_eq!(at(&s, x + 5, y + 5), sys_color(15));
        assert_ne!(at(&s, 10, 10), 0x00AA00, "nothing outside the child");
        // Its bitmap, from the band's corner.
        v.set(&mut memory, 1, RBBIM_BACKGROUND);
        v.set(&mut memory, 12, bitmap);
        rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 1, info);
        let band = with_rebar(&ctx, hwnd, |r| place(r, 400)[1].rect);
        let s = erase(&mut memory);
        for dx in 0..4 {
            let px = x + 5 + dx;
            let wanted = if (px - band.left) % 2 == 0 { 0xFF0000 } else { 0x0000FF };
            assert_eq!(at(&s, px, y + 3), wanted, "{px}");
        }
        // Without RBBS_FIXEDBMP, from the bar's.
        v.set(&mut memory, 1, RBBIM_STYLE);
        v.set(&mut memory, 2, RBBS_FIXEDSIZE);
        rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 1, info);
        let s = erase(&mut memory);
        assert_eq!(at(&s, x + 5, y + 3), if (x + 5) % 2 == 0 { 0xFF0000 } else { 0x0000FF });
    }

    /// #779: a band's label is drawn in its clrFore (CLR_DEFAULT: the
    /// button text).
    #[test]
    fn a_bands_label_is_drawn_in_its_colour() {
        use crate::win32::gfx::Region;
        let ctx = ApiContext::default();
        let mut rebar = Rebar::default();
        for fore in [rgb_to_colorref(0xC00000), CLR_DEFAULT] {
            let units: Vec<u16> = "Label".encode_utf16().collect();
            rebar.bands.push(Band { text_width: text_width(&ctx, &LabelFont::default(), &units), text: units, min_cy: 22, min_cx: 50, fore, style: RBBS_FIXEDSIZE, ..Band::new() });
        }
        let placed = place(&rebar, 400);
        let face = crate::win32::gfx::pick_face(13, false);
        let lines: Vec<Option<FaceLine>> = placed.iter().map(|p| Some(FaceLine::new(&ctx, face, &rebar.bands[p.index].text))).collect();
        let (w, h) = (400, 26);
        let mut surface = Surface::new(w, h, 32);
        surface.pixels = vec![sys_color(15); (w * h) as usize];
        let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0 };
        draw_headers(&mut p, &rebar, &placed, &lines, false);
        let count = |r: Rect, c: u32| (r.left..r.right).flat_map(|x| (0..h).map(move |y| (x, y))).filter(|&(x, y)| surface.pixels[(y * w + x) as usize] & 0xFFFFFF == c).count();
        assert!(count(placed[0].rect, 0xC00000) > 20, "the first in its colour");
        assert!(count(placed[1].rect, sys_color(18) & 0xFFFFFF) > 20 && count(placed[1].rect, 0xC00000) == 0, "the second in the button text");
    }

    // ── #790: rows and band borders ──────────────────────────────────

    /// Fixed bands (no grippers) of the given minimum sizes and styles.
    fn bands(style: u32, sizes: &[(i32, i32, u32)]) -> Rebar {
        let mut rebar = Rebar { style, ..Rebar::default() };
        for &(min_cx, min_cy, band_style) in sizes {
            rebar.bands.push(Band { min_cx, min_cy, style: band_style | RBBS_FIXEDSIZE, ..Band::new() });
        }
        rebar
    }

    fn rects(rebar: &Rebar, width: i32) -> Vec<(usize, Rect)> {
        place(rebar, width).iter().map(|p| (p.row, p.rect)).collect()
    }

    /// #790, as Wine's REBAR_Layout: RBBS_BREAK starts a new row; with
    /// RBS_BANDBORDERS 2 pixels between bands and between rows; the last
    /// band of each row to the bar's end; rows all as tall as the
    /// tallest band, each its own with RBS_VARHEIGHT.
    #[test]
    fn bands_go_in_rows_with_space_for_their_borders() {
        let sizes = [(100, 20, 0), (100, 20, 0), (50, 10, RBBS_BREAK)];
        // 100 + the border either side.
        let w = 104;
        assert_eq!(rects(&bands(0, &sizes), 400), [(0, Rect::new(0, 0, w, 24)), (0, Rect::new(w, 0, 400, 24)), (1, Rect::new(0, 24, 400, 48))], "no borders");
        let bordered = bands(RBS_BANDBORDERS, &sizes);
        assert_eq!(rects(&bordered, 400), [(0, Rect::new(0, 0, w, 24)), (0, Rect::new(w + 2, 0, 400, 24)), (1, Rect::new(0, 26, 400, 50))]);
        assert_eq!(height(&bordered, 400), 50);
        let varying = bands(RBS_BANDBORDERS | RBS_VARHEIGHT, &sizes);
        assert_eq!(rects(&varying, 400)[2], (1, Rect::new(0, 26, 400, 40)), "its own height");
        assert_eq!(height(&varying, 400), 40);
        // A hidden band breaks nothing.
        let mut hidden = bands(0, &[(100, 20, 0), (50, 10, RBBS_BREAK | RBBS_HIDDEN), (50, 10, 0)]);
        assert_eq!(place(&hidden, 400).iter().map(|p| p.row).collect::<Vec<_>>(), [0, 0]);
        hidden.bands[1].style &= !RBBS_HIDDEN;
        assert_eq!(place(&hidden, 400).iter().map(|p| p.row).collect::<Vec<_>>(), [0, 1, 1]);
    }

    /// #790: a band that does not fit beside the row's bands at their
    /// smallest (cxMinChild, the header and the border, the 2 pixels
    /// between with RBS_BANDBORDERS) starts a new row (Wine's soft
    /// break).
    #[test]
    fn a_band_that_does_not_fit_goes_to_the_next_row() {
        let rows = |style: u32, width: i32| place(&bands(style, &[(150, 20, 0), (150, 20, 0), (150, 20, 0)]), width).iter().map(|p| p.row).collect::<Vec<_>>();
        assert_eq!(rows(0, 462), [0, 0, 0], "154 x 3 fits");
        assert_eq!(rows(0, 461), [0, 0, 1]);
        // 2 + 154 + 2 + 154, then 154: Wine counts the 2 before the
        // first row's first band, not before the band it checks.
        assert_eq!(rows(RBS_BANDBORDERS, 466), [0, 0, 0]);
        assert_eq!(rows(RBS_BANDBORDERS, 465), [0, 0, 1]);
        assert_eq!(rows(0, 200), [0, 1, 2], "one a row");
    }

    /// #790, as Wine's REBAR_EraseBkGnd: with RBS_BANDBORDERS an etched
    /// line (DrawEdge EDGE_ETCHED: the shadow, then the highlight) below
    /// each row across the bar and left of each band not at the left
    /// edge, in the 2 pixels the layout leaves; themed, one line in the
    /// theme's; none without the style.
    #[test]
    fn a_bar_with_band_borders_draws_etched_lines_between_bands_and_rows() {
        let sizes = [(100, 20, 0), (100, 20, 0), (50, 10, RBBS_BREAK)];
        let rebar = bands(RBS_BANDBORDERS, &sizes);
        let placed = place(&rebar, 400);
        let (shadow, light, line) = (sys_color(16), sys_color(20), crate::win32::uxtheme::look::LINE_HOT);
        assert_eq!(
            separators(&rebar, &placed, 400, false),
            [
                (Rect::new(0, 24, 400, 25), shadow),
                (Rect::new(0, 25, 400, 26), light),
                (Rect::new(104, 0, 105, 24), shadow),
                (Rect::new(105, 0, 106, 24), light),
                (Rect::new(0, 50, 400, 51), shadow),
                (Rect::new(0, 51, 400, 52), light),
            ]
        );
        assert_eq!(separators(&rebar, &placed, 400, true), [(Rect::new(0, 25, 400, 26), line), (Rect::new(105, 0, 106, 24), line), (Rect::new(0, 51, 400, 52), line)], "themed");
        let plain = bands(0, &sizes);
        assert!(separators(&plain, &place(&plain, 400), 400, false).is_empty(), "no RBS_BANDBORDERS");
    }

    /// #790 through the messages: a bar with RBS_BANDBORDERS lays its
    /// bands out in two rows (RB_GETROWCOUNT, RB_GETROWHEIGHT,
    /// RB_GETBARHEIGHT, RB_GETRECT, the child centred in its row), its
    /// WM_ERASEBKGND draws the lines between them, and RB_GETBANDBORDERS
    /// gives Windows' cxHeader + 4, 1, 0, 1. Taking the style off
    /// (WM_STYLECHANGED) lays it out again without them.
    #[test]
    fn a_rebar_with_band_borders_draws_them_between_its_rows_and_bands() {
        use crate::win32::gdi::DcTarget;
        let (ctx, mut memory, hwnd) = bar();
        let child = 0x900;
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = 0x5000_0000 | RBS_BANDBORDERS | RBS_VARHEIGHT;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
        insert(&ctx, &mut memory, hwnd, RBBS_FIXEDSIZE, "", 0, (100, 20));
        insert(&ctx, &mut memory, hwnd, RBBS_FIXEDSIZE, "", 0, (100, 20));
        insert(&ctx, &mut memory, hwnd, RBBS_FIXEDSIZE | RBBS_BREAK, "", child, (50, 30));
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x040D, 0, 0), 2, "RB_GETROWCOUNT");
        assert_eq!((rebar_proc(&ctx, &mut memory, hwnd, 0x040E, 0, 0), rebar_proc(&ctx, &mut memory, hwnd, 0x040E, 2, 0)), (24, 34), "RB_GETROWHEIGHT");
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041B, 0, 0), 24 + 2 + 34, "RB_GETBARHEIGHT");
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(|w| w.height), Some(60), "the bar sized to its rows");
        rebar_proc(&ctx, &mut memory, hwnd, 0x0409, 1, 0x2_5000);
        assert_eq!(crate::win32::gdi::read_rect(&mut memory, 0x2_5000), Some(Rect::new(106, 0, 400, 24)), "RB_GETRECT");
        assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.y, w.height)), Some((BORDER, 26 + 2, 30)), "the child in the second row");
        rebar_proc(&ctx, &mut memory, hwnd, 0x0422, 0, 0x2_5000);
        assert_eq!(crate::win32::gdi::read_rect(&mut memory, 0x2_5000), Some(Rect::new(4, 1, 0, 1)), "RB_GETBANDBORDERS");
        user::ensure_surface(&mut ctx.shared.borrow_mut(), 0x800);
        let erase = |memory: &mut crate::win32::nt6::testing::Sparse| {
            let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Window { hwnd, client: true, paint: None });
            assert_eq!(rebar_proc(&ctx, memory, hwnd, user::WM_ERASEBKGND, hdc, 0), 1);
            ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
            ctx.shared.borrow().gdi.surfaces[&0x800].clone()
        };
        let s = erase(&mut memory);
        let at = |s: &Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
        let (face, shadow, light) = (sys_color(15), sys_color(16), sys_color(20));
        assert_eq!([at(&s, 103, 10), at(&s, 104, 10), at(&s, 105, 10), at(&s, 106, 10)], [face, shadow, light, face], "between the first row's bands");
        assert_eq!([at(&s, 50, 23), at(&s, 50, 24), at(&s, 300, 25), at(&s, 50, 26)], [face, shadow, light, face], "below the first row");
        assert_eq!(at(&s, 1, 40), face, "nothing left of the second row");
        // Without the style: laid out again, the bands side by side.
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = 0x5000_0000;
        rebar_proc(&ctx, &mut memory, hwnd, user::WM_STYLECHANGED, (-16i32) as u32, 0);
        rebar_proc(&ctx, &mut memory, hwnd, 0x0409, 1, 0x2_5000);
        assert_eq!(crate::win32::gdi::read_rect(&mut memory, 0x2_5000).map(|r| r.left), Some(104));
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041B, 0, 0), 34 + 34, "rows of the tallest's height, none between");
        rebar_proc(&ctx, &mut memory, hwnd, 0x0422, 0, 0x2_5000);
        assert_eq!(memory.read_u32(0x2_5000), Some(BORDER as u32), "RB_GETBANDBORDERS' left as before");
        let s = erase(&mut memory);
        assert_eq!([at(&s, 104, 10), at(&s, 105, 10), at(&s, 50, 24), at(&s, 50, 25)], [face; 4], "no lines");
    }

    /// #790, as Wine's REBAR_DrawGripper: a themed bar's gripper is the
    /// theme's (RP_GRIPPER: dots), not the raised edge.
    #[test]
    fn a_themed_bars_gripper_is_the_themes() {
        use crate::win32::gfx::Region;
        let mut rebar = Rebar::default();
        for _ in 0..2 {
            rebar.bands.push(Band { min_cy: 22, min_cx: 50, ..Band::new() });
        }
        let placed = place(&rebar, 400);
        assert!(placed[0].header.gripper);
        let (w, h) = (400, 26);
        let draw = |themed: bool| {
            let mut surface = Surface::new(w, h, 32);
            surface.pixels = vec![sys_color(15); (w * h) as usize];
            let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0 };
            draw_headers(&mut p, &rebar, &placed, &[None, None], themed);
            let count = |c: u32| (0..10).flat_map(|x| (0..h).map(move |y| (x, y))).filter(|&(x, y)| surface.pixels[(y * w + x) as usize] & 0xFF_FFFF == c).count();
            (count(sys_color(20)), count(crate::win32::uxtheme::look::LINE_HOT))
        };
        let (light, dots) = draw(false);
        assert!(light > 10 && dots == 0, "the raised edge: {light} {dots}");
        let (light, dots) = draw(true);
        assert!(light == 0 && dots > 8, "the theme's dots: {light} {dots}");
    }
}
