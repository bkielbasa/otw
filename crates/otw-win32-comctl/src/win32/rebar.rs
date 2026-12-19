//! The rebar control (`ReBarWindow32`): bands holding child windows (a
//! toolbar, an address box) laid out in rows along the top of the
//! parent. Bands are added and changed with `REBARBANDINFO`, read in the
//! process's layout. A band's header (its gripper, image and label, as
//! Wine's rebar.c measures them) comes before its child (#731). Each
//! band's background is its colour (clrBack, the bar's RB_SETBKCOLOR by
//! default) or its bitmap (hbmBack), its label in clrFore (#779). Bands
//! go in rows (RBBS_BREAK, or when the next does not fit), all as tall
//! as the tallest unless RBS_VARHEIGHT; RBS_BANDBORDERS leaves 2 pixels
//! between bands and rows and draws etched lines there (#790).
//!
//! The layout is Wine's REBAR_Layout: each band keeps the width it was
//! last given (cxEffective) and its rectangle until the next layout, so
//! that a drag by a band's gripper (moving it within its row or to
//! another, RBN_BEGINDRAG, RBN_ENDDRAG, RBN_LAYOUTCHANGED), a click on
//! its header (maximized or minimized, RBS_DBLCLKTOGGLE: a double click)
//! and RB_MAXIMIZEBAND / RB_MINIMIZEBAND change only the bands' widths,
//! as on Windows (#791). The bar follows CCS_NORESIZE,
//! CCS_NOPARENTALIGN, CCS_NODIVIDER, CCS_TOP / CCS_BOTTOM / CCS_NOMOVEY
//! and CCS_VERT (the layout done with the coordinates swapped), tells
//! its parent RBN_HEIGHTCHANGE when its height changes, and RB_SIZETORECT
//! and RBS_AUTOSIZE (RBN_AUTOSIZE) break rows and grow
//! RBBS_VARIABLEHEIGHT bands to fill a height (#792).
//!
//! Each layout tells the parent RBN_CHILDSIZE for every band's child
//! (which may change where it goes; a combo box keeps its height) and
//! RBN_AUTOBREAK before a band goes to a new row because it does not fit
//! (the parent may keep it in its row). A chevron is drawn hot under the
//! pointer and pushed while RBN_CHEVRONPUSHED is handled, the theme's
//! RP_CHEVRON in a themed bar, which also draws its top edge (#800).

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
/// NMREBAR: the NMHDR (padded as a structure), dwMask, uBand, fStyle, wID, lParam.
const NMREBAR: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::D, F::D, F::D, F::P]);
/// NMREBARCHEVRON: the NMHDR, uBand, wID, lParam, rc, lParamNM.
const NMREBARCHEVRON: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::D, F::P, F::A(4), F::P]);
/// NMRBAUTOSIZE: the NMHDR, fChanged, rcTarget, rcActual.
const NMRBAUTOSIZE: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::A(4), F::A(4)]);
/// NMREBARCHILDSIZE: the NMHDR, uBand, wID, rcChild, rcBand.
const NMREBARCHILDSIZE: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::D, F::A(4), F::A(4)]);
/// NMREBARAUTOBREAK: the NMHDR, uBand, wID, lParam, uMsg, fStyleCurrent,
/// fAutoBreak.
const NMREBARAUTOBREAK: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::D, F::P, F::D, F::D, F::D]);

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
/// Hidden in a CCS_VERT bar.
const RBBS_NOVERT: u32 = 0x10;
/// The band's bitmap is tiled from the band's corner, not the bar's, so
/// it stays put when the band moves or is resized.
const RBBS_FIXEDBMP: u32 = 0x20;
/// The band's child grows to fill a taller row (cyChild, cyMaxChild,
/// cyIntegral).
const RBBS_VARIABLEHEIGHT: u32 = 0x40;
/// An edge above and below the child: the band is 2 x 2 higher than it.
const RBBS_CHILDEDGE: u32 = 0x4;
const RBBS_GRIPPERALWAYS: u32 = 0x80;
const RBBS_NOGRIPPER: u32 = 0x100;
/// A chevron when the band is narrower than cxIdeal.
const RBBS_USECHEVRON: u32 = 0x200;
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
const COLOR_WINDOWFRAME: u32 = 6;

// The header's parts (Wine's rebar.c, measured on Windows): space before
// the gripper, its width, space after it (or before an image or label
// without one), after the image, after the label.
const PRE_GRIPPER: i32 = 2;
const GRIPPER_WIDTH: i32 = 3;
/// A vertical gripper's height in a CCS_VERT bar (RBS_VERTICALGRIPPER).
const GRIPPER_HEIGHT: i32 = 16;
const ALWAYS_SPACE: i32 = 4;
const POST_IMAGE: i32 = 2;
const POST_TEXT: i32 = 4;
/// The space after a band's child (Wine's REBAR_POST_CHILD): a band is
/// at least its child's cxMinChild, its header and this wide.
const POST_CHILD: i32 = 4;
/// The chevron's width (Wine's CHEVRON_WIDTH).
const CHEVRON_WIDTH: i32 = 10;
/// How wide the chevron is where it is placed and hit (Windows').
const CHEVRON_PLACE: i32 = 12;
/// How far the bar is moved down from the top without CCS_NODIVIDER
/// (Wine's REBAR_DIVIDER).
const DIVIDER: i32 = 2;
/// SM_CXEDGE: WS_BORDER's etched frame.
const EDGE: i32 = 2;
/// SM_CXDRAG, SM_CYDRAG: how far the pointer goes before a drag starts.
const DRAG_DISTANCE: i32 = 4;

/// Space around a band's child.
const BORDER: i32 = 2;

/// The bar's styles: rows of their own heights; etched lines between
/// bands and rows; the bands' order kept while dragging; laid out again
/// to its own height when it is sized (RBN_AUTOSIZE); a CCS_VERT bar's
/// gripper upright; a double click on a header toggles it.
const RBS_VARHEIGHT: u32 = 0x200;
const RBS_BANDBORDERS: u32 = 0x400;
const RBS_FIXEDORDER: u32 = 0x800;
const RBS_AUTOSIZE: u32 = 0x2000;
const RBS_VERTICALGRIPPER: u32 = 0x4000;
const RBS_DBLCLKTOGGLE: u32 = 0x8000;
/// The common control styles: where the bar goes in its parent.
const CCS_LAYOUT_MASK: u32 = 0x3;
const CCS_NOMOVEY: u32 = 0x2;
const CCS_BOTTOM: u32 = 0x3;
const CCS_NORESIZE: u32 = 0x4;
const CCS_NOPARENTALIGN: u32 = 0x8;
const CCS_NODIVIDER: u32 = 0x40;
const CCS_VERT: u32 = 0x80;
const WS_BORDER: u32 = 0x0080_0000;
/// The space a separator takes between bands and between rows (Wine's
/// SEP_WIDTH_SIZE).
const SEP_WIDTH_SIZE: i32 = 2;
const COLOR_BTNSHADOW: u32 = 16;
const COLOR_BTNHIGHLIGHT: u32 = 20;

/// RBN_* notifications (RBN_FIRST is -831).
pub const RBN_HEIGHTCHANGE: u32 = -831i32 as u32;
pub const RBN_LAYOUTCHANGED: u32 = -833i32 as u32;
pub const RBN_AUTOSIZE: u32 = -834i32 as u32;
pub const RBN_BEGINDRAG: u32 = -835i32 as u32;
pub const RBN_ENDDRAG: u32 = -836i32 as u32;
pub const RBN_CHILDSIZE: u32 = -839i32 as u32;
pub const RBN_CHEVRONPUSHED: u32 = -841i32 as u32;
pub const RBN_MINMAX: u32 = -852i32 as u32;
pub const RBN_AUTOBREAK: u32 = -853i32 as u32;
/// NMREBAR's dwMask: which of wID, fStyle and lParam it holds.
const RBNM_ID: u32 = 1;
const RBNM_STYLE: u32 = 2;
const RBNM_LPARAM: u32 = 4;
/// RB_HITTEST's answers.
pub const RBHT_NOWHERE: u32 = 1;
pub const RBHT_CAPTION: u32 = 2;
pub const RBHT_CLIENT: u32 = 3;
pub const RBHT_GRABBER: u32 = 4;
pub const RBHT_CHEVRON: u32 = 8;
// RBHT_SPLITTER (0x10) is never answered: Microsoft's RBHITTESTINFO page
// says only "the point was in the rebar band's splitter", no rebar style
// or band style documented for comctl32 6 gives a band a splitter, and
// Wine's rebar.c has none to follow (#800). The theme's RP_SPLITTER parts
// are drawn by nothing here either.

const WM_NOTIFY: u32 = 0x004E;
const WM_SETCURSOR: u32 = 0x0020;
const WM_NCPAINT: u32 = 0x0085;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Clone, Debug, Default)]
pub struct Band {
    style: u32,
    /// The fields the program has given (fMask's bits): NMREBAR tells
    /// only those.
    mask: u32,
    child: u32,
    min_cx: i32,
    min_cy: i32,
    /// RBBS_VARIABLEHEIGHT's child height, its most and its step.
    cy_child: i32,
    cy_max: i32,
    cy_integral: i32,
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
    // As the last layout (or drag) left it (Wine's REBAR_BAND):
    /// The width it has now (cxEffective).
    effective: i32,
    /// Its row.
    row: usize,
    /// Its rectangle, the coordinates swapped in a CCS_VERT bar.
    rect: Rect,
    /// Its header, its smallest width (cxMinBand) and height (cyMinBand).
    measured: Header,
    min_band: i32,
    min_height: i32,
    /// Its row's height before it (cyRowSoFar, for RB_SIZETORECT).
    row_so_far: i32,
    /// The last layout started a row with it because it did not fit
    /// (an automatic break, RBN_AUTOBREAK).
    auto_break: bool,
}

impl Band {
    fn new() -> Self {
        Self { image: -1, fore: CLR_NONE, back: CLR_NONE, cy_max: i32::MAX, ..Self::default() }
    }

    /// Its child's height: cyChild for RBBS_VARIABLEHEIGHT, else
    /// cyMinChild.
    fn child_height(&self) -> i32 {
        if self.style & RBBS_VARIABLEHEIGHT != 0 { self.cy_child } else { self.min_cy }
    }
}

/// A band being dragged by its gripper or caption (Wine's iGrabbedBand,
/// dragStart, ihitoffset), in the bar's coordinates swapped for CCS_VERT.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    band: usize,
    start: (i32, i32),
    /// Where the pointer was from the band's left plus PRE_GRIPPER.
    offset: i32,
    /// RBN_BEGINDRAG sent (or RB_BEGINDRAG's, which sends none).
    began: bool,
    /// Started by the mouse (else RB_BEGINDRAG: no RBN_ENDDRAG).
    mouse: bool,
}

#[derive(Clone, Debug)]
pub struct Rebar {
    bands: Vec<Band>,
    /// RB_SETBARINFO's image list.
    image_list: u32,
    /// Its images' size.
    image_size: (i32, i32),
    /// The labels' font: WM_SETFONT's, else the GUI face (#750); a
    /// themed bar's is the GUI face whatever WM_SETFONT gave (`given`).
    font: LabelFont,
    /// WM_SETFONT's font.
    given: LabelFont,
    /// The bar draws themed (comctl32 version 6): `relabel`.
    themed: bool,
    /// RB_SETBKCOLOR's and RB_SETTEXTCOLOR's colours, which bands added
    /// after take (CLR_NONE: the system's).
    back: u32,
    text: u32,
    /// The window's style (RBS_*), taken again each time the bar is used.
    style: u32,
    /// The size the last layout gave the bands (calcSize, swapped for
    /// CCS_VERT) and its rows.
    calc: (i32, i32),
    rows: usize,
    /// RB_SETPARENT's window, which gets the notifications (0: the
    /// parent).
    notify: u32,
    drag: Option<Drag>,
    /// The bar is sizing itself: its WM_SIZE is not laid out again.
    resizing: bool,
    /// The band whose chevron is hot (the pointer over it, Wine's
    /// DRAW_CHEVRONHOT) and the one whose chevron is pushed while its
    /// RBN_CHEVRONPUSHED is handled (DRAW_CHEVRONPUSHED).
    chevron_hot: Option<usize>,
    chevron_pushed: Option<usize>,
    /// The message the bar is handling: NMREBARAUTOBREAK's uMsg.
    message: u32,
}

impl Default for Rebar {
    fn default() -> Self {
        Self {
            bands: Vec::new(),
            image_list: 0,
            image_size: (0, 0),
            font: LabelFont::default(),
            given: LabelFont::default(),
            themed: false,
            back: CLR_NONE,
            text: CLR_NONE,
            style: 0,
            calc: (0, 0),
            rows: 0,
            notify: 0,
            drag: None,
            resizing: false,
            chevron_hot: None,
            chevron_pushed: None,
            message: 0,
        }
    }
}

impl Rebar {
    /// A new band (Wine's REBAR_InsertBandT): its colours the bar's, or
    /// the system's button text and face.
    fn new_band(&self) -> Band {
        let or_system = |colour: u32, index: u32| if colour == CLR_NONE { rgb_to_colorref(sys_color(index)) } else { colour };
        Band { fore: or_system(self.text, COLOR_BTNTEXT), back: or_system(self.back, COLOR_BTNFACE), ..Band::new() }
    }

    fn vertical(&self) -> bool {
        self.style & CCS_VERT != 0
    }

    /// Whether band `i` is shown (Wine's HIDDENBAND): not RBBS_HIDDEN,
    /// nor RBBS_NOVERT in a CCS_VERT bar.
    fn shown(&self, band: &Band) -> bool {
        band.style & RBBS_HIDDEN == 0 && !(self.vertical() && band.style & RBBS_NOVERT != 0)
    }

    fn visible(&self) -> Vec<usize> {
        (0..self.bands.len()).filter(|&i| self.shown(&self.bands[i])).collect()
    }

    /// The visible bands of band `index`'s row, in order.
    fn row_of(&self, index: usize) -> Vec<usize> {
        let row = self.bands[index].row;
        self.visible().into_iter().filter(|&i| self.bands[i].row == row).collect()
    }

    /// A rectangle in the bar's window from the layout's (swapped back
    /// for CCS_VERT).
    fn to_window(&self, r: Rect) -> Rect {
        if self.vertical() { Rect::new(r.top, r.left, r.bottom, r.right) } else { r }
    }

    /// A client point in the layout's coordinates.
    fn to_layout(&self, (x, y): (i32, i32)) -> (i32, i32) {
        if self.vertical() { (y, x) } else { (x, y) }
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
    let (width, height) = ctx.shared.borrow().gui.window(hwnd).map(user::client_size).unwrap_or((0, 0));
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    let themed = ctx.shared.borrow().uxtheme.window_themed(hwnd);
    let placed = placed(&rebar);
    let parts = {
        let shared = ctx.shared.borrow();
        let mut parts = background(&rebar, &placed, (width, height), themed, &|bitmap| shared.gdi.bitmap_surface(bitmap).map(bitmap_fill));
        parts.extend(separators(&rebar, &placed, rebar.calc.0, themed).into_iter().map(|(r, c)| (r, Fill::Solid(c), (0, 0))));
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
            // (Mirrored in a mirrored window, #821.)
            let (ox, oy) = (p.ox, p.oy);
            let places: Vec<crate::win32::gfx::Rect> = parts.iter().map(|part| p.device(part.0)).collect();
            let mut target = crate::win32::gfx::Target { surface: &mut *p.surface, clip: &p.clip };
            for ((_, fill, origin), place) in parts.iter().zip(places) {
                target.fill_rect(place, fill, crate::win32::gfx::R2_COPYPEN, (origin.0 + ox, origin.1 + oy), mono);
            }
        });
    }
}

/// What a band's header holds (Wine's REBAR_ValidateBand): a gripper
/// unless RBBS_NOGRIPPER when it can be moved (more than one band that
/// is not RBBS_FIXEDSIZE) or RBBS_GRIPPERALWAYS; its image; its label
/// unless RBBS_HIDETITLE. The child starts after it. In a CCS_VERT bar
/// the header runs down the band: the image's and the label's heights
/// count, and RBS_VERTICALGRIPPER's gripper is 16 pixels tall.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Header {
    gripper: bool,
    image: bool,
    text: bool,
    /// cxHeader.
    width: i32,
    /// The height the header needs (across the band).
    height: i32,
}

fn header(rebar: &Rebar, band: &Band) -> Header {
    let movable = rebar.bands.iter().filter(|b| rebar.shown(b) && b.style & RBBS_FIXEDSIZE == 0).count();
    let gripper = band.style & RBBS_NOGRIPPER == 0 && (band.style & RBBS_GRIPPERALWAYS != 0 || (band.style & RBBS_FIXEDSIZE == 0 && movable > 1));
    let image = band.image != -1 && rebar.image_list != 0;
    let text = !band.text.is_empty() && band.style & RBBS_HIDETITLE == 0;
    let vertical = rebar.vertical();
    let mut width = 0;
    let mut height = 0;
    if gripper {
        width += PRE_GRIPPER + if vertical && rebar.style & RBS_VERTICALGRIPPER != 0 { GRIPPER_HEIGHT } else { GRIPPER_WIDTH } + ALWAYS_SPACE;
    }
    if image {
        let (along, across) = if vertical { (rebar.image_size.1, rebar.image_size.0) } else { rebar.image_size };
        width += along + POST_IMAGE;
        height = across + 4;
    }
    if text {
        width += if vertical { rebar.font.height() } else { band.text_width } + POST_TEXT;
        if !vertical {
            height = height.max(rebar.font.height());
        }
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
/// and with RBBS_CHILDEDGE never nearer than the border. Windows Server
/// 2022 and 2025, comctl32 version 5 (#1008; bars985.c, run 50504366329):
/// a band with RBBS_NOGRIPPER, no label and no RBBS_CHILDEDGE has its
/// child at its left edge.
fn lead(band: &Band, header: &Header) -> i32 {
    if band.style & RBBS_CHILDEDGE != 0 { header.width.max(BORDER) } else { header.width }
}

/// The room above and below a band's child: RBBS_CHILDEDGE's edges, 2
/// each, else none (Wine's REBARSPACE). Windows Server 2022 and 2025,
/// comctl32 version 5 (#1008; bars985.c, run 50504366329): children 20
/// high make bands 24 high with RBBS_CHILDEDGE (the child at 2), 20
/// without (at 0).
fn child_space(band: &Band) -> i32 {
    if band.style & RBBS_CHILDEDGE != 0 { 2 * BORDER } else { 0 }
}

/// A laid-out band: its index, rectangle in the bar's window, header,
/// and row.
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
    (band.child_height() + child_space(band)).max(header.height)
}

/// A band's smallest width (Wine's cxMinBand): cxMinChild, the header
/// and the space after the child; a chevron's more with RBBS_USECHEVRON
/// when the child's smallest is below cxIdeal.
fn min_band(band: &Band, header: &Header) -> i32 {
    let chevron = if band.style & RBBS_USECHEVRON != 0 && band.min_cx < band.ideal { CHEVRON_WIDTH } else { 0 };
    band.min_cx + header.width + POST_CHILD + chevron
}

/// Shrink the bands `bands` by `amount`, from the last (Wine's
/// REBAR_ShrinkBandsRTL), no band below its smallest; with `enforce` a
/// band's cx no more than it is left. What could not be taken.
fn shrink_rtl(rebar: &mut Rebar, bands: &[usize], mut amount: i32, enforce: bool) -> i32 {
    for &i in bands.iter().rev() {
        let band = &mut rebar.bands[i];
        let width = (band.effective - amount).max(band.min_band);
        amount -= band.effective - width;
        band.effective = width;
        if enforce && band.cx > band.effective {
            band.cx = band.effective;
        }
        if amount == 0 {
            break;
        }
    }
    amount
}

/// Shrink from the first (Wine's REBAR_ShrinkBandsLTR); with `enforce`
/// each band's cx what it is left.
fn shrink_ltr(rebar: &mut Rebar, bands: &[usize], mut amount: i32, enforce: bool) -> i32 {
    for &i in bands {
        let band = &mut rebar.bands[i];
        let width = (band.effective - amount).max(band.min_band);
        amount -= band.effective - width;
        band.effective = width;
        if enforce {
            band.cx = band.effective;
        }
        if amount == 0 {
            break;
        }
    }
    amount
}

/// Which band of a row takes the space left (Wine's
/// REBAR_FindBandToGrow): the last that is wider than the row's first
/// band at its smallest and not RBBS_FIXEDSIZE, else the last as small
/// as the first can be.
fn band_to_grow(rebar: &Rebar, row: &[usize]) -> usize {
    let first = rebar.bands[row[0]].min_band;
    row.iter()
        .rev()
        .copied()
        .find(|&i| rebar.bands[i].effective > first && rebar.bands[i].style & RBBS_FIXEDSIZE == 0)
        .or_else(|| row.iter().rev().copied().find(|&i| rebar.bands[i].min_band == first))
        .unwrap_or(row[0])
}

/// Each band of a row from the left, as wide as it is now with the
/// space between (Wine's REBAR_SetRowRectsX).
fn set_row_x(rebar: &mut Rebar, row: &[usize]) {
    let sep = sep_width(rebar);
    let mut x = 0;
    for &i in row {
        let band = &mut rebar.bands[i];
        band.rect.left = x;
        band.rect.right = x + band.effective;
        x += band.effective + sep;
    }
}

/// The bands `bands` (one row, or all rows without RBS_VARHEIGHT) as
/// tall as the tallest from `top` (Wine's REBAR_SetBandsHeight); the
/// bottom.
fn set_heights(rebar: &mut Rebar, bands: &[usize], top: i32) -> i32 {
    let sep = sep_width(rebar);
    let mut tallest = 0;
    for &i in bands {
        rebar.bands[i].row_so_far = tallest;
        tallest = tallest.max(rebar.bands[i].min_height);
    }
    let mut row = bands.first().map_or(0, |&i| rebar.bands[i].row);
    let mut y = top;
    for &i in bands {
        let band = &mut rebar.bands[i];
        if band.row != row {
            y += tallest + sep;
            row = band.row;
        }
        band.rect.top = y;
        band.rect.bottom = y + tallest;
    }
    y + tallest
}

/// Lay the visible bands out in a bar `width` wide (Wine's
/// REBAR_Layout, the coordinates swapped for CCS_VERT): a band starts a
/// new row with RBBS_BREAK or when the row's bands at their smallest and
/// it would not fit; each band in its row as wide as its cx (at least
/// its smallest), the bands shrunk from the right when they do not fit
/// and the space left given to one (`band_to_grow`); rows top to
/// bottom, each as tall as its tallest band with RBS_VARHEIGHT, else all
/// as tall as the tallest of all. With RBS_BANDBORDERS 2 pixels between
/// bands and between rows. The bands' height.
#[cfg(test)]
fn relayout(rebar: &mut Rebar, width: i32) -> i32 {
    relayout_keeping(rebar, width, &[])
}

/// `relayout`, the bands `kept` (whose RBN_AUTOBREAK the parent
/// refused) left in their row when they do not fit; each band's
/// `auto_break` says whether it starts a row only because it did not.
fn relayout_keeping(rebar: &mut Rebar, width: i32, kept: &[usize]) -> i32 {
    let sep = sep_width(rebar);
    let visible = rebar.visible();
    for &i in &visible {
        let measured = header(rebar, &rebar.bands[i]);
        let band = &mut rebar.bands[i];
        band.measured = measured;
        band.min_band = min_band(band, &measured);
        band.min_height = band_height(band, &measured);
    }
    // Divide the rows.
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut x_min = 0;
    for &i in &visible {
        let (style, min_band) = (rebar.bands[i].style, rebar.bands[i].min_band);
        let started = rows.last().is_some_and(|row| !row.is_empty());
        let forced = style & RBBS_BREAK != 0;
        let auto = started && !forced && x_min + min_band > width && !kept.contains(&i);
        rebar.bands[i].auto_break = auto;
        if started && (forced || auto) {
            rows.push(Vec::new());
            x_min = 0;
        } else {
            x_min += sep;
        }
        x_min += min_band;
        if rows.is_empty() {
            rows.push(Vec::new());
        }
        rows.last_mut().unwrap().push(i);
    }
    let mut y = 0;
    for (n, row) in rows.iter().enumerate() {
        let mut used = 0;
        for (k, &i) in row.iter().enumerate() {
            let band = &mut rebar.bands[i];
            band.row = n;
            band.effective = band.min_band.max(band.cx);
            used += band.effective + if k > 0 { sep } else { 0 };
        }
        let extra = width - used;
        if extra < 0 {
            shrink_rtl(rebar, row, -extra, false);
        } else if extra > 0 {
            let grow = band_to_grow(rebar, row);
            rebar.bands[grow].effective += extra;
        }
        set_row_x(rebar, row);
        if rebar.style & RBS_VARHEIGHT != 0 {
            if n > 0 {
                y += sep;
            }
            y = set_heights(rebar, row, y);
        }
    }
    if rebar.style & RBS_VARHEIGHT == 0 {
        y = set_heights(rebar, &visible, 0);
    }
    rebar.rows = rows.len();
    y
}

/// The visible bands as the last layout or drag left them.
fn placed(rebar: &Rebar) -> Vec<Placed> {
    rebar.visible().into_iter().map(|i| {
        let band = &rebar.bands[i];
        Placed { index: i, rect: rebar.to_window(band.rect), header: band.measured, row: band.row }
    }).collect()
}

/// The visible bands laid out afresh in a bar `width` wide.
#[cfg(test)]
fn place(rebar: &Rebar, width: i32) -> Vec<Placed> {
    let mut laid = rebar.clone();
    relayout(&mut laid, width);
    placed(&laid)
}

/// The etched lines of a bar with RBS_BANDBORDERS, in its client
/// coordinates (Wine's REBAR_EraseBkGnd, DrawEdge EDGE_ETCHED): below
/// each row across the bar (BF_BOTTOM), and left of each band not at the
/// bar's left edge (BF_RIGHT), the shadow then the highlight. A themed
/// bar's (DrawThemeEdge RP_BAND) is one line, as OTW's theme draws
/// edges. Each: a rectangle and its colour. `width`: the layout's.
fn separators(rebar: &Rebar, placed: &[Placed], width: i32, themed: bool) -> Vec<(Rect, Rgb)> {
    if rebar.style & RBS_BANDBORDERS == 0 {
        return Vec::new();
    }
    let (shadow, light) = (sys_color(COLOR_BTNSHADOW), sys_color(COLOR_BTNHIGHLIGHT));
    let mut lines = Vec::new();
    let mut row = None;
    let mut push = |r: Rect, c: Rgb| lines.push((rebar.to_window(r), c));
    for p in placed {
        // In the layout's coordinates.
        let r = rebar.to_window(p.rect);
        if row != Some(p.row) {
            row = Some(p.row);
            let y = r.bottom + SEP_WIDTH_SIZE;
            if themed {
                push(Rect::new(r.left, y - 1, width, y), crate::win32::uxtheme::look::LINE_HOT);
            } else {
                push(Rect::new(r.left, y - 2, width, y - 1), shadow);
                push(Rect::new(r.left, y - 1, width, y), light);
            }
        }
        if r.left > 0 {
            let x = r.left;
            if themed {
                push(Rect::new(x - 1, r.top, x, r.bottom), crate::win32::uxtheme::look::LINE_HOT);
            } else {
                push(Rect::new(x - 2, r.top, x - 1, r.bottom), shadow);
                push(Rect::new(x - 1, r.top, x, r.bottom), light);
            }
        }
    }
    lines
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

/// Wine's round_child_height: cyChild at least cyMinChild, cyMinChild
/// and whole steps of cyIntegral, at most cyMaxChild.
fn round_child_height(band: &Band, height: i32) -> i32 {
    if band.cy_integral == 0 {
        return height.max(band.min_cy).min(band.cy_max);
    }
    let over = (height - band.min_cy).max(0);
    (band.min_cy + over / band.cy_integral * band.cy_integral).min(band.cy_max)
}

/// Read a REBARBANDINFO's fields its mask names into `band`.
fn apply(memory: &mut dyn GuestMemory, band: &mut Band, info: u32, wide: bool) {
    let v = View::new(memory, &REBARBANDINFO, info);
    let size = v.get32(memory, 0);
    let mask = v.get32(memory, 1);
    band.mask |= mask;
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
        // cyChild, cyMaxChild and cyIntegral (IE 4's fields) for an
        // RBBS_VARIABLEHEIGHT band (Wine's REBAR_CommonSetupBand).
        if size >= REBARBANDINFO.size(memory.ptr_size() == 8) && band.style & RBBS_VARIABLEHEIGHT != 0 {
            band.cy_max = v.get32(memory, 15) as i32;
            band.cy_integral = v.get32(memory, 16) as i32;
            band.cy_child = round_child_height(band, v.get32(memory, 14) as i32);
        } else {
            band.cy_child = band.min_cy;
            band.cy_max = i32::MAX;
            band.cy_integral = 0;
        }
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
    let size = v.get32(memory, 0);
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
    let v6 = size >= REBARBANDINFO.size(memory.ptr_size() == 8);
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
    if mask & RBBIM_CHILDSIZE != 0 && v6 {
        v.set(memory, 14, band.cy_child as u32);
        v.set(memory, 15, band.cy_max as u32);
        v.set(memory, 16, band.cy_integral as u32);
    }
}

/// The bar's height in a bar `width` wide: its rows' and the space
/// between them.
#[cfg(test)]
fn height(rebar: &Rebar, width: i32) -> i32 {
    relayout(&mut rebar.clone(), width)
}

/// The window that gets the bar's notifications (Wine's
/// REBAR_GetNotifyParent): RB_SETPARENT's, else the parent; and the
/// bar's id.
fn notify_target(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    let given = with_rebar(ctx, hwnd, |r| r.notify);
    let (parent, id) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id)).unwrap_or((0, 0));
    (if given != 0 { given } else { parent }, id)
}

/// Send the bar's parent WM_NOTIFY with a structure of `size` bytes, its
/// NMHDR filled and the rest by `fill`; the answer.
fn send_notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, size: u32, fill: impl FnOnce(&mut dyn GuestMemory, u32)) -> u32 {
    send_notify_reading(ctx, memory, hwnd, code, size, fill, |_, _| ()).map_or(0, |(result, ())| result)
}

/// `send_notify`, then `read` the structure as the parent left it
/// (None: nobody to tell).
fn send_notify_reading<R>(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    code: u32,
    size: u32,
    fill: impl FnOnce(&mut dyn GuestMemory, u32),
    read: impl FnOnce(&mut dyn GuestMemory, u32) -> R,
) -> Option<(u32, R)> {
    let (parent, id) = notify_target(ctx, hwnd);
    if parent == 0 {
        return None;
    }
    let block = user::scratch(ctx, size);
    if block == 0 {
        return None;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &crate::win32::x64::NMHDR, block);
    view.set(memory, 0, hwnd);
    view.set(memory, 1, id);
    view.set(memory, 2, code);
    fill(memory, block);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    let read = read(memory, block);
    user::free_scratch(ctx, block);
    Some((result, read))
}

/// An NMREBAR notification about band `band` (None: uBand -1), with
/// the wID, fStyle and lParam the program gave it (Wine's
/// REBAR_Notify_NMREBAR).
fn notify_band(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, band: Option<usize>, code: u32) -> u32 {
    let info = band.and_then(|i| with_rebar(ctx, hwnd, |r| r.bands.get(i).cloned()));
    let size = NMREBAR.size(memory.ptr_size() == 8);
    send_notify(ctx, memory, hwnd, code, size, |memory, block| {
        let v = View::new(memory, &NMREBAR, block);
        let mut mask = 0;
        if let Some(b) = &info {
            if b.mask & RBBIM_ID != 0 {
                mask |= RBNM_ID;
                v.set(memory, 7, b.id);
            }
            if b.mask & RBBIM_LPARAM != 0 {
                mask |= RBNM_LPARAM;
                v.set(memory, 8, b.lparam);
            }
            if b.mask & RBBIM_STYLE != 0 {
                mask |= RBNM_STYLE;
                v.set(memory, 6, b.style);
            }
        }
        v.set(memory, 4, mask);
        v.set(memory, 5, band.map_or(u32::MAX, |i| i as u32));
    })
}

/// A bare NMHDR notification.
fn notify_plain(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) -> u32 {
    let size = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    send_notify(ctx, memory, hwnd, code, size, |_, _| {})
}

/// The size of the area the bar lays itself out in (Wine's
/// REBAR_Layout): its own client area with CCS_NORESIZE or
/// CCS_NOPARENTALIGN (or no parent), else its parent's.
fn layout_area(ctx: &ApiContext, hwnd: u32, style: u32) -> (i32, i32) {
    let shared = ctx.shared.borrow();
    let Some(window) = shared.gui.window(hwnd) else { return (0, 0) };
    let parent = shared.gui.window(window.parent);
    match parent {
        Some(parent) if style & (CCS_NORESIZE | CCS_NOPARENTALIGN) == 0 => user::client_size(parent),
        _ => user::client_size(window),
    }
}

/// Size and place the bar as the layout says (Wine's REBAR_ForceResize):
/// nothing with CCS_NORESIZE; else as tall as its bands (and WS_BORDER's
/// edges); across its parent at its top (2 pixels down without
/// CCS_NODIVIDER), at its bottom (CCS_BOTTOM) or where it is
/// (CCS_NOMOVEY); with CCS_NOPARENTALIGN where and as wide as it is,
/// moved 2 pixels down without CCS_NODIVIDER as Windows does. The
/// coordinates swapped for CCS_VERT.
fn force_resize(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    let style = rebar.style;
    if style & CCS_NORESIZE != 0 {
        return;
    }
    let edge = if style & WS_BORDER != 0 { EDGE } else { 0 };
    let (own, parent) = {
        let shared = ctx.shared.borrow();
        let Some(w) = shared.gui.window(hwnd) else { return };
        let parent = shared.gui.window(w.parent).map(user::client_size).unwrap_or((0, 0));
        (Rect::new(w.x, w.y, w.x + w.width, w.y + w.height), parent)
    };
    let swap = |r: Rect| if rebar.vertical() { Rect::new(r.top, r.left, r.bottom, r.right) } else { r };
    let own = swap(own);
    let parent_height = if rebar.vertical() { parent.0 } else { parent.1 };
    let divider = if style & CCS_NODIVIDER != 0 { 0 } else { DIVIDER };
    let height = rebar.calc.1 + 2 * edge;
    let (x, y, width) = if style & CCS_NOPARENTALIGN == 0 {
        let y = match style & CCS_LAYOUT_MASK {
            CCS_NOMOVEY => own.top,
            CCS_BOTTOM => parent_height - rebar.calc.1 - edge,
            _ => divider - edge,
        };
        (-edge, y, rebar.calc.0 + 2 * edge)
    } else {
        (own.left, own.top + divider, own.width())
    };
    with_rebar(ctx, hwnd, |r| r.resizing = true);
    if rebar.vertical() {
        user::set_window_pos(ctx, memory, hwnd, 0, y, x, height, width, 0x4 | 0x10); // NOZORDER | NOACTIVATE
    } else {
        user::set_window_pos(ctx, memory, hwnd, 0, x, y, width, height, 0x4 | 0x10);
    }
    with_rebar(ctx, hwnd, |r| r.resizing = false);
}

/// Where a band's parts are in the bar's window (Wine's
/// REBAR_CalcHorzBand, REBAR_CalcVertBand): the gripper, the image's
/// rectangle (empty without one), the label's, the child's and the
/// chevron's (RBBS_USECHEVRON, the child narrower than cxIdeal).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Parts {
    gripper: Option<Rect>,
    image: Rect,
    text: Rect,
    child: Rect,
    chevron: Option<Rect>,
}

fn parts(rebar: &Rebar, placed: &Placed) -> Parts {
    let band = &rebar.bands[placed.index];
    let r = placed.rect;
    let h = &placed.header;
    let lead = lead(band, h);
    if !rebar.vertical() {
        let (gripper, x) = if h.gripper {
            let g = Rect::new(r.left + PRE_GRIPPER, r.top + 2, r.left + PRE_GRIPPER + GRIPPER_WIDTH, r.bottom - 2);
            (Some(g), g.right + ALWAYS_SPACE)
        } else {
            (None, r.left + if h.image || h.text { ALWAYS_SPACE } else { 0 })
        };
        let (image, text_left) = if h.image {
            (Rect::new(x, r.top, x + rebar.image_size.0, r.top + rebar.image_size.1), x + rebar.image_size.0 + POST_IMAGE)
        } else {
            (Rect::new(x, r.top, x, r.bottom), x)
        };
        let mut text = Rect::new(text_left, r.top + 1, r.left + h.width, r.bottom - 1);
        if h.text {
            text.right = text.left.max(text.right - POST_TEXT);
        }
        let mut child = if band.child != 0 {
            let height = band.child_height();
            let top = r.top + (r.height() - height) / 2;
            // It ends 4 before the band's end (Wine's REBAR_POST_CHILD):
            // Windows Server 2022 and 2025, comctl32 version 5 (#1008;
            // bars985.c, run 50504366329): band 152..380's child ends at
            // 376.
            Rect::new(r.left + lead, top, (r.right - POST_CHILD).max(r.left + lead), top + height)
        } else {
            Rect::new(r.left + h.width, r.top, r.right, r.bottom)
        };
        let mut chevron = None;
        if band.child != 0 && band.style & RBBS_USECHEVRON != 0 && child.width() < band.ideal {
            // The band's last 12 columns, its whole height: Windows
            // Server 2022 and 2025's band 0..150 has its chevron 138..150
            // (RB_HITTEST, RBN_CHEVRONPUSHED's rc 138 0 150 24), mirrored
            // or not (the MIRROR guest's "leftovers", run 50497192720,
            // #845).
            // The child ends 4 before it (#1008: band 0..150's at 134).
            let c = Rect::new(r.right - CHEVRON_PLACE, r.top, r.right, r.bottom);
            child.right = child.right.min(c.left - POST_CHILD).max(child.left);
            chevron = Some(c);
        }
        Parts { gripper, image, text, child, chevron }
    } else {
        let (gripper, y) = if h.gripper {
            let g = if rebar.style & RBS_VERTICALGRIPPER != 0 {
                Rect::new(r.left + 3, r.top + PRE_GRIPPER, r.left + 3 + GRIPPER_WIDTH, r.top + PRE_GRIPPER + GRIPPER_HEIGHT)
            } else {
                Rect::new(r.left + 2, r.top + PRE_GRIPPER, r.right - 2, r.top + PRE_GRIPPER + GRIPPER_WIDTH)
            };
            (Some(g), g.bottom + ALWAYS_SPACE)
        } else {
            (None, r.top + if h.image || h.text { ALWAYS_SPACE } else { 0 })
        };
        let (image, text_top) = if h.image {
            (Rect::new(r.left, y, r.left + rebar.image_size.0, y + rebar.image_size.1), y + rebar.image_size.1 + POST_IMAGE)
        } else {
            (Rect::new(r.left, y, r.right, y), y)
        };
        let text = Rect::new(r.left, text_top, r.right, (r.top + h.width).max(text_top));
        let child = if band.child != 0 {
            let width = band.child_height();
            let left = r.left + (r.width() - width) / 2;
            Rect::new(left, r.top + lead, left + width, (r.bottom - BORDER).max(r.top + lead))
        } else {
            Rect::new(r.left, r.top + h.width, r.right, r.bottom)
        };
        Parts { gripper, image, text, child, chevron: None }
    }
}

/// Move the visible bands' children where their bands' parts say
/// (Wine's REBAR_MoveChildWindows): RBN_CHILDSIZE first for each, even
/// when it does not move, with the child's rectangle (which the parent
/// may change) and the band's past its header; a combo box (or
/// ComboBoxEx) kept as tall as it is and centred in its rectangle.
fn move_children(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    for placed in placed(&rebar) {
        let band = &rebar.bands[placed.index];
        if band.child != 0 {
            let mut c = parts(&rebar, &placed).child;
            let mut past_header = placed.rect;
            if rebar.vertical() {
                past_header.top += placed.header.width;
            } else {
                past_header.left += placed.header.width;
            }
            let size = NMREBARCHILDSIZE.size(memory.ptr_size() == 8);
            let fill = |memory: &mut dyn GuestMemory, block: u32| {
                let v = View::new(memory, &NMREBARCHILDSIZE, block);
                v.set(memory, 4, placed.index as u32);
                v.set(memory, 5, band.id);
                let _ = crate::win32::gdi::write_rect(memory, v.at(6), c);
                let _ = crate::win32::gdi::write_rect(memory, v.at(7), past_header);
            };
            let read = |memory: &mut dyn GuestMemory, block: u32| {
                let at = View::new(memory, &NMREBARCHILDSIZE, block).at(6);
                crate::win32::gdi::read_rect(memory, at)
            };
            if let Some((_, Some(changed))) = send_notify_reading(ctx, memory, hwnd, RBN_CHILDSIZE, size, fill, read) {
                c = changed;
            }
            let combo = ctx.shared.borrow().gui.window(band.child).map(|w| (w.class.eq_ignore_ascii_case("ComboBox") || w.class.eq_ignore_ascii_case("ComboBoxEx32"), w.height));
            match combo {
                Some((true, height)) => {
                    let top = (c.top + c.bottom - height) / 2;
                    user::set_window_pos(ctx, memory, band.child, 0, c.left, top, c.width().max(0), height, 0x4 | 0x10);
                }
                _ => {
                    user::set_window_pos(ctx, memory, band.child, 0, c.left, c.top, c.width().max(0), c.height().max(0), 0x4 | 0x10);
                }
            }
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// Lay the bands out in the bar's area (Wine's REBAR_Layout), move
/// their children, size the bar (`force_resize`) and, when its height
/// changed, tell its parent RBN_HEIGHTCHANGE (and size it to its height
/// with RBS_AUTOSIZE).
fn layout(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if ctx.shared.borrow().gui.window(hwnd).is_none() {
        return;
    }
    let style = with_rebar(ctx, hwnd, |r| r.style);
    let area = layout_area(ctx, hwnd, style);
    let width = if style & CCS_VERT != 0 { area.1 } else { area.0 };
    // WS_BORDER: an etched frame round the client area (Wine's
    // REBAR_NCCalcSize).
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.nc_override = (style & WS_BORDER != 0).then_some((EDGE, EDGE, EDGE, EDGE));
    }
    let old = with_rebar(ctx, hwnd, |r| r.calc.1);
    let new = lay_out_breaks(ctx, memory, hwnd, width);
    move_children(ctx, memory, hwnd);
    force_resize(ctx, memory, hwnd);
    if old != new {
        notify_plain(ctx, memory, hwnd, RBN_HEIGHTCHANGE);
        if style & RBS_AUTOSIZE != 0 {
            auto_size(ctx, memory, hwnd, false);
        }
    }
}

/// Lay the bands out `width` wide, asking the parent with RBN_AUTOBREAK
/// (comctl32 6) before each break that appears because a band does not
/// fit: one the last layout did not make already. A band whose
/// fAutoBreak the parent clears stays in its row, and the bar is laid
/// out again. The bands' height.
fn lay_out_breaks(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, width: i32) -> i32 {
    let before: Vec<bool> = with_rebar(ctx, hwnd, |r| r.bands.iter().map(|b| b.auto_break).collect());
    let mut asked = Vec::new();
    let mut kept = Vec::new();
    loop {
        let (height, breaks) = with_rebar(ctx, hwnd, |r| {
            let height = if r.bands.is_empty() {
                r.rows = 0;
                r.calc.1
            } else {
                relayout_keeping(r, width, &kept)
            };
            r.calc = (width, height);
            (height, (0..r.bands.len()).filter(|&i| r.bands[i].auto_break).collect::<Vec<usize>>())
        });
        let mut again = false;
        for i in breaks {
            if asked.contains(&i) || before.get(i).copied().unwrap_or(false) {
                continue;
            }
            asked.push(i);
            if !notify_auto_break(ctx, memory, hwnd, i) {
                kept.push(i);
                again = true;
                break;
            }
        }
        if !again {
            return height;
        }
    }
}

/// RBN_AUTOBREAK about band `index`: its wID, lParam and style, the
/// message the bar is handling, fAutoBreak TRUE; whether the parent
/// left it so.
fn notify_auto_break(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> bool {
    let Some((band, message)) = with_rebar(ctx, hwnd, |r| r.bands.get(index).cloned().map(|b| (b, r.message))) else { return true };
    let size = NMREBARAUTOBREAK.size(memory.ptr_size() == 8);
    let fill = |memory: &mut dyn GuestMemory, block: u32| {
        let v = View::new(memory, &NMREBARAUTOBREAK, block);
        v.set(memory, 4, index as u32);
        v.set(memory, 5, band.id);
        v.set(memory, 6, band.lparam);
        v.set(memory, 7, message);
        v.set(memory, 8, band.style);
        v.set(memory, 9, 1);
    };
    let read = |memory: &mut dyn GuestMemory, block: u32| View::new(memory, &NMREBARAUTOBREAK, block).get32(memory, 9) != 0;
    send_notify_reading(ctx, memory, hwnd, RBN_AUTOBREAK, size, fill, read).is_none_or(|(_, allowed)| allowed)
}

/// The bar's client height in the layout's direction.
fn client_height(ctx: &ApiContext, hwnd: u32) -> (Rect, i32) {
    let (w, h) = ctx.shared.borrow().gui.window(hwnd).map(user::client_size).unwrap_or((0, 0));
    let vertical = with_rebar(ctx, hwnd, |r| r.vertical());
    (Rect::new(0, 0, w, h), if vertical { w } else { h })
}

/// Fill a height (Wine's REBAR_SizeToHeight, RB_SIZETORECT and
/// RBS_AUTOSIZE): with room to spare, breaks added from the last band
/// back while a new row's height fits in more than half the room left;
/// then the rows' RBBS_VARIABLEHEIGHT bands grown or shrunk (cyIntegral's
/// steps, up to cyMaxChild) to share what is left. Whether anything
/// changed.
fn size_to_height(rebar: &mut Rebar, height: i32) -> bool {
    let mut extra = height - rebar.calc.1;
    let mut rows = rebar.rows;
    if rows == 0 {
        return false;
    }
    let sep = sep_width(rebar);
    let visible = rebar.visible();
    let mut changed = false;
    if extra > 0 {
        for &i in visible.iter().skip(1).rev() {
            let band = &rebar.bands[i];
            let height = band.rect.height();
            let more = if rebar.style & RBS_VARHEIGHT != 0 { band.row_so_far } else { height } + sep;
            if extra <= more / 2 {
                break;
            }
            if band.style & RBBS_BREAK == 0 {
                let band = &mut rebar.bands[i];
                band.style |= RBBS_BREAK;
                changed = true;
                extra -= more;
                rows += 1;
                if rebar.style & RBS_VARHEIGHT != 0 {
                    band.rect.bottom = band.rect.top + band.min_height;
                }
            }
        }
    }
    // The rows' variable-height bands.
    let grow = |rebar: &mut Rebar, bands: &[usize], extra: i32, changed: &mut bool| -> i32 {
        let old = rebar.bands[bands[0]].rect.height();
        let mut new = 0;
        for &i in bands {
            let band = &mut rebar.bands[i];
            let wanted = round_child_height(band, old - child_space(band) + extra);
            if band.child != 0 && band.style & RBBS_VARIABLEHEIGHT != 0 && wanted != band.cy_child {
                band.cy_child = wanted;
                band.min_height = band_height(band, &band.measured);
                *changed = true;
            }
            new = new.max(band.min_height);
        }
        new - old
    };
    if rebar.style & RBS_VARHEIGHT != 0 {
        let mut k = 0;
        let mut n = 0;
        while k < visible.len() {
            let start = visible[k];
            let mut end = k + 1;
            while end < visible.len() && rebar.bands[visible[end]].row == rebar.bands[start].row && rebar.bands[visible[end]].style & RBBS_BREAK == 0 {
                end += 1;
            }
            let share = extra / (rows as i32 - n).max(1);
            let got = grow(rebar, &visible[k..end], share, &mut changed);
            extra -= got;
            k = end;
            n += 1;
        }
    } else if !visible.is_empty() {
        let share = extra / rebar.rows as i32;
        grow(rebar, &visible, share, &mut changed);
    }
    changed
}

/// RBS_AUTOSIZE (Wine's REBAR_AutoSize): laid out (when asked), sized
/// to its client height, and RBN_AUTOSIZE to the parent with the
/// rectangle wanted and the one it has.
fn auto_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, needs_layout: bool) {
    if needs_layout {
        layout(ctx, memory, hwnd);
    }
    let (target, height) = client_height(ctx, hwnd);
    if with_rebar(ctx, hwnd, |r| size_to_height(r, height)) {
        layout(ctx, memory, hwnd);
    }
    let (actual, _) = client_height(ctx, hwnd);
    let size = NMRBAUTOSIZE.size(memory.ptr_size() == 8);
    send_notify(ctx, memory, hwnd, RBN_AUTOSIZE, size, |memory, block| {
        let v = View::new(memory, &NMRBAUTOSIZE, block);
        v.set(memory, 4, u32::from(target != actual));
        let _ = crate::win32::gdi::write_rect(memory, v.at(5), target);
        let _ = crate::win32::gdi::write_rect(memory, v.at(6), actual);
    });
}

/// What is at a client point (Wine's REBAR_InternalHitTest): the band
/// and its part (RBHT_GRABBER, RBHT_CAPTION for its image or label,
/// RBHT_CLIENT, RBHT_CHEVRON), RBHT_NOWHERE and no band elsewhere.
///
/// A horizontal bar as Windows Server 2022 and 2025 answer, comctl32
/// version 5 (#985; `scripts/windows-oracle/bars985.c`, run 50504366329,
/// and the MIRROR guest's "leftovers", run 50497192720): a band's
/// rectangle counts its right and bottom edges too (band 0..150 of a bar
/// 24 high answers along x 150 and along y 24, and the last band along
/// the column past the bar), the band before winning a shared column;
/// across its whole height the gripper is from its left to the
/// gripper's right edge (0-5, the gripper drawn at 2-4), the caption
/// from there to the header's end, that edge too (6-9 for a header of
/// 9, a band without gripper or label 0 alone), then the child's part,
/// the chevron's 12 columns (138-149, not along the bottom edge) cut
/// out of it.
fn hit_test(rebar: &Rebar, client: (i32, i32), (x, y): (i32, i32)) -> (u32, Option<usize>) {
    if !rebar.vertical() {
        for placed in placed(rebar) {
            let r = placed.rect;
            if !(r.left <= x && x <= r.right && r.top <= y && y <= r.bottom) {
                continue;
            }
            let p = parts(rebar, &placed);
            let flags = if p.gripper.is_some_and(|g| x <= g.right) {
                RBHT_GRABBER
            } else if x <= r.left + placed.header.width {
                RBHT_CAPTION
            } else if p.chevron.is_some_and(|c| c.left <= x && x < c.right && c.top <= y && y < c.bottom) {
                RBHT_CHEVRON
            } else {
                RBHT_CLIENT
            };
            return (flags, Some(placed.index));
        }
        return (RBHT_NOWHERE, None);
    }
    if x < 0 || y < 0 || x >= client.0 || y >= client.1 {
        return (RBHT_NOWHERE, None);
    }
    let inside = |r: &Rect| r.left <= x && x < r.right && r.top <= y && y < r.bottom;
    for placed in placed(rebar) {
        if !inside(&placed.rect) {
            continue;
        }
        let p = parts(rebar, &placed);
        let flags = if p.gripper.as_ref().is_some_and(inside) {
            RBHT_GRABBER
        } else if inside(&p.image) || inside(&p.text) {
            RBHT_CAPTION
        } else if inside(&p.child) {
            RBHT_CLIENT
        } else if p.chevron.as_ref().is_some_and(inside) {
            RBHT_CHEVRON
        } else {
            RBHT_NOWHERE
        };
        return (flags, Some(placed.index));
    }
    (RBHT_NOWHERE, None)
}

fn hit_at(ctx: &ApiContext, hwnd: u32, at: (i32, i32)) -> (u32, Option<usize>) {
    let client = ctx.shared.borrow().gui.window(hwnd).map(user::client_size).unwrap_or((0, 0));
    with_rebar(ctx, hwnd, |r| hit_test(r, client, at))
}

/// Move band `index` to where `offset` falls in the row `row` (Wine's
/// REBAR_MoveBandToRowOffset): before the first band starting past it
/// (`reorder`, a drag within the row) or past half of whose smallest
/// width it is (a band brought from another row); only the row's first
/// band keeps RBBS_BREAK. The band's new index.
fn move_to_offset(rebar: &mut Rebar, index: usize, row: &[usize], offset: i32, reorder: bool) -> usize {
    let sep = sep_width(rebar);
    let first = row[0];
    let set_break = rebar.bands[first].style & RBBS_BREAK != 0;
    let mut x = 0;
    let mut at = row.last().map_or(index, |&last| last + 1);
    for &i in row {
        let band = &rebar.bands[i];
        let past = if reorder { x > offset } else { x + band.min_band / 2 > offset };
        if past {
            at = i;
            break;
        }
        x += band.effective + sep;
    }
    let band = rebar.bands.remove(index);
    if at > index {
        at -= 1;
    }
    rebar.bands.insert(at, band);
    rebar.bands[at].style &= !RBBS_BREAK;
    // Only the row's first band (as the row is now) keeps RBBS_BREAK.
    let first = if index < first { first - 1 } else { first };
    if set_break {
        rebar.bands[at.min(first)].style |= RBBS_BREAK;
    }
    at
}

/// A drag across the bar (Wine's REBAR_HandleLRDrag): the bands before
/// the dragged one shrunk from the right and it widened (dragged left),
/// or it and those after shrunk and the one before widened (dragged
/// right); the first band of a row, or one that cannot be resized so,
/// moves to where the pointer is in its row instead (not with
/// RBS_FIXEDORDER).
fn drag_across(rebar: &mut Rebar, x: i32) {
    let Some(drag) = rebar.drag else { return };
    let index = drag.band;
    let row = rebar.row_of(index);
    let Some(k) = row.iter().position(|&i| i == index) else { return };
    let left = rebar.bands[index].rect.left;
    // (Wine subtracts the offset the other way; this keeps the point
    // grabbed under the pointer.)
    let movement = x - (left + PRE_GRIPPER + drag.offset);
    let mut resized = false;
    if k > 0 {
        if movement < 0 {
            let left_over = shrink_rtl(rebar, &row[..k], -movement, true);
            if left_over < -movement {
                let band = &mut rebar.bands[index];
                band.effective += -movement - left_over;
                band.cx = band.effective;
                resized = true;
            }
        } else if movement > 0 {
            let left_over = shrink_ltr(rebar, &row[k..], movement, true);
            if left_over < movement {
                let band = &mut rebar.bands[row[k - 1]];
                band.effective += movement - left_over;
                band.cx = band.effective;
                resized = true;
            }
        }
    }
    if !resized && movement != 0 && rebar.style & RBS_FIXEDORDER == 0 {
        let at = move_to_offset(rebar, index, &row, left + movement, true);
        if let Some(d) = rebar.drag.as_mut() {
            d.band = at;
        }
    }
    let row = rebar.row_of(rebar.drag.map_or(index, |d| d.band));
    set_row_x(rebar, &row);
}

/// A drag out of the band's row (Wine's REBAR_HandleUDDrag): above the
/// first row, a row of its own at the top; below the last, one at the
/// bottom; over another row, into it where the pointer is. With
/// RBS_FIXEDORDER the bands keep their order: a row's first band joins
/// the row above, its last starts the row below. True when it moved
/// (the bar is laid out again).
fn drag_between_rows(rebar: &mut Rebar, (x, y): (i32, i32)) -> bool {
    let Some(drag) = rebar.drag else { return false };
    let index = drag.band;
    let count = rebar.bands.len();
    if count <= 1 {
        return false;
    }
    if rebar.style & RBS_FIXEDORDER != 0 {
        let row = rebar.row_of(index);
        let band_rect = rebar.bands[index].rect;
        let next = rebar.visible().into_iter().find(|&i| i > index);
        if y < band_rect.top && row.first() == Some(&index) && rebar.bands[index].row > 0 {
            rebar.bands[index].style &= !RBBS_BREAK;
            if let Some(n) = next.filter(|&n| rebar.bands[n].row == rebar.bands[index].row) {
                rebar.bands[n].style |= RBBS_BREAK;
            }
            return true;
        }
        if y >= band_rect.bottom && row.last() == Some(&index) && row.len() > 1 {
            rebar.bands[index].style |= RBBS_BREAK;
            if let Some(n) = next {
                rebar.bands[n].style &= !RBBS_BREAK;
            }
            return true;
        }
        return false;
    }
    let bottom = rebar.bands[count - 1].rect.bottom;
    if y < 0 && index == 0 && rebar.bands[1].style & RBBS_BREAK != 0 {
        return false;
    }
    if y > bottom && index == count - 1 && rebar.bands[index].style & RBBS_BREAK != 0 {
        return false;
    }
    // Its RBBS_BREAK goes to the band after, which starts the row now.
    if rebar.bands[index].style & RBBS_BREAK != 0 && index + 1 < count {
        rebar.bands[index + 1].style |= RBBS_BREAK;
    }
    if y < 0 {
        let mut band = rebar.bands.remove(index);
        band.style &= !RBBS_BREAK;
        rebar.bands[0].style |= RBBS_BREAK;
        rebar.bands.insert(0, band);
        rebar.drag.as_mut().unwrap().band = 0;
    } else if y > bottom {
        let mut band = rebar.bands.remove(index);
        band.style |= RBBS_BREAK;
        rebar.bands.push(band);
        rebar.drag.as_mut().unwrap().band = count - 1;
    } else {
        let mut rows: Vec<Vec<usize>> = Vec::new();
        for i in rebar.visible() {
            match rows.last_mut() {
                Some(row) if rebar.bands[row[0]].row == rebar.bands[i].row => row.push(i),
                _ => rows.push(vec![i]),
            }
        }
        let Some(row) = rows.into_iter().find(|row| rebar.bands[row[0]].rect.bottom > y) else { return false };
        let at = move_to_offset(rebar, index, &row, x - PRE_GRIPPER - drag.offset, false);
        rebar.drag.as_mut().unwrap().band = at;
    }
    true
}

/// RB_MAXIMIZEBAND (Wine's REBAR_MaximizeBand): the band widened to its
/// ideal width (`ideal`, when narrower) or as far as it goes, the bands
/// before it then after it shrunk to make room.
fn maximize(rebar: &mut Rebar, index: usize, ideal: bool) -> bool {
    if index >= rebar.bands.len() || !rebar.shown(&rebar.bands[index]) {
        return false;
    }
    let band = &rebar.bands[index];
    let ideal_width = band.ideal + band.measured.width + POST_CHILD;
    let wanted = if ideal && band.effective < ideal_width { ideal_width } else { rebar.calc.0 };
    let row = rebar.row_of(index);
    let k = row.iter().position(|&i| i == index).unwrap_or(0);
    let wanted_more = wanted - rebar.bands[index].effective;
    let mut extra = wanted_more;
    if extra > 0 {
        extra = shrink_rtl(rebar, &row[..k], extra, true);
    }
    if extra > 0 {
        extra = shrink_ltr(rebar, &row[k + 1..], extra, true);
    }
    let band = &mut rebar.bands[index];
    band.effective += wanted_more - extra;
    band.cx = band.effective;
    set_row_x(rebar, &row);
    true
}

/// RB_MINIMIZEBAND (Wine's REBAR_MinimizeBand): the band at its
/// smallest, the one before it taking the room; a row's first band by
/// maximizing the second.
fn minimize(rebar: &mut Rebar, index: usize) -> bool {
    if index >= rebar.bands.len() || !rebar.shown(&rebar.bands[index]) {
        return false;
    }
    let row = rebar.row_of(index);
    let k = row.iter().position(|&i| i == index).unwrap_or(0);
    if k == 0 {
        if let Some(&next) = row.get(1) {
            maximize(rebar, next, false);
        }
        return true;
    }
    let (spare, smallest) = (rebar.bands[index].effective - rebar.bands[index].min_band, rebar.bands[index].min_band);
    let before = &mut rebar.bands[row[k - 1]];
    before.effective += spare;
    before.cx = before.effective;
    let band = &mut rebar.bands[index];
    band.effective = smallest;
    band.cx = smallest;
    set_row_x(rebar, &row);
    true
}

/// Whether a band is as wide as its row lets it be: the others in it at
/// their smallest.
fn maximized(rebar: &Rebar, index: usize) -> bool {
    rebar.row_of(index).into_iter().filter(|&i| i != index).all(|i| rebar.bands[i].effective <= rebar.bands[i].min_band)
}

/// A click on a band's header, or a double click with RBS_DBLCLKTOGGLE
/// (Microsoft's "Rebar Control Styles"): the band maximized, or
/// minimized when it is already, after RBN_MINMAX (a nonzero answer
/// stops it); RBN_LAYOUTCHANGED after.
fn toggle(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    if with_rebar(ctx, hwnd, |r| r.row_of(index).len()) < 2 {
        return;
    }
    if notify_plain(ctx, memory, hwnd, RBN_MINMAX) != 0 {
        return;
    }
    with_rebar(ctx, hwnd, |r| if maximized(r, index) { minimize(r, index) } else { maximize(r, index, false) });
    move_children(ctx, memory, hwnd);
    notify_plain(ctx, memory, hwnd, RBN_LAYOUTCHANGED);
}

/// Start a drag of band `index` from the client point `at` (Wine's
/// REBAR_LButtonDown; RB_BEGINDRAG with `mouse` false).
fn begin_drag(ctx: &ApiContext, hwnd: u32, index: usize, at: (i32, i32), mouse: bool) {
    ctx.shared.borrow_mut().gui.capture = hwnd;
    with_rebar(ctx, hwnd, |r| {
        let Some(band) = r.bands.get(index) else { return };
        let start = r.to_layout(at);
        let offset = start.0 - (band.rect.left + PRE_GRIPPER);
        r.drag = Some(Drag { band: index, start, offset, began: !mouse, mouse });
    });
}

/// The pointer at client point `at` while dragging (Wine's
/// REBAR_MouseMove): nothing until it is more than SM_CXDRAG from where
/// the drag started; then RBN_BEGINDRAG once (a nonzero answer stops
/// the drag), and the band moved across its row or to another.
fn drag_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: (i32, i32), threshold: bool) {
    let Some(drag) = with_rebar(ctx, hwnd, |r| r.drag) else { return };
    let point = with_rebar(ctx, hwnd, |r| r.to_layout(at));
    if threshold && (point.0 - drag.start.0).abs() <= DRAG_DISTANCE && (point.1 - drag.start.1).abs() <= DRAG_DISTANCE {
        return;
    }
    if !drag.began {
        if notify_band(ctx, memory, hwnd, Some(drag.band), RBN_BEGINDRAG) != 0 {
            with_rebar(ctx, hwnd, |r| r.drag = None);
            release_capture(ctx, memory, hwnd);
            return;
        }
        with_rebar(ctx, hwnd, |r| r.drag.as_mut().unwrap().began = true);
    }
    let rows_changed = with_rebar(ctx, hwnd, |r| {
        let band = r.bands[r.drag.unwrap().band].rect;
        if point.1 < band.top || point.1 > band.bottom {
            drag_between_rows(r, point)
        } else {
            drag_across(r, point.0);
            false
        }
    });
    if rows_changed {
        layout(ctx, memory, hwnd);
    } else {
        move_children(ctx, memory, hwnd);
    }
}

/// The drag ends (Wine's REBAR_LButtonUp): RBN_LAYOUTCHANGED and
/// RBN_ENDDRAG when it began with the mouse and moved; a click that did
/// not move toggles the band (without RBS_DBLCLKTOGGLE).
fn end_drag(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, click: bool) {
    let Some(drag) = with_rebar(ctx, hwnd, |r| r.drag.take()) else { return };
    release_capture(ctx, memory, hwnd);
    if drag.mouse && drag.began {
        notify_plain(ctx, memory, hwnd, RBN_LAYOUTCHANGED);
        notify_band(ctx, memory, hwnd, Some(drag.band), RBN_ENDDRAG);
    } else if drag.mouse && click && with_rebar(ctx, hwnd, |r| r.style & RBS_DBLCLKTOGGLE == 0) {
        toggle(ctx, memory, hwnd, drag.band);
    }
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

fn release_capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let had = {
        let mut shared = ctx.shared.borrow_mut();
        let had = shared.gui.capture == hwnd;
        if had {
            shared.gui.capture = 0;
        }
        had
    };
    if had {
        user::send(ctx, memory, hwnd, WM_CAPTURECHANGED, 0, 0);
    }
}

/// RBN_CHEVRONPUSHED (Wine's REBAR_PushChevron): the band, its wID and
/// lParam, the chevron's rectangle and `lparam`; the chevron drawn
/// pushed (at once) while the parent handles it, as before after.
fn push_chevron(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, lparam: u32) -> bool {
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    let Some(band) = rebar.bands.get(index) else { return false };
    let chevron = placed(&rebar).into_iter().find(|p| p.index == index).and_then(|p| parts(&rebar, &p).chevron).unwrap_or_default();
    let size = NMREBARCHEVRON.size(memory.ptr_size() == 8);
    let (id, band_lparam) = (band.id, band.lparam);
    with_rebar(ctx, hwnd, |r| r.chevron_pushed = Some(index));
    redraw(ctx, hwnd);
    user::update_window(ctx, memory, hwnd);
    send_notify(ctx, memory, hwnd, RBN_CHEVRONPUSHED, size, |memory, block| {
        let v = View::new(memory, &NMREBARCHEVRON, block);
        v.set(memory, 4, index as u32);
        v.set(memory, 5, id);
        v.set(memory, 6, band_lparam);
        let _ = crate::win32::gdi::write_rect(memory, v.at(7), chevron);
        v.set(memory, 8, lparam);
    });
    with_rebar(ctx, hwnd, |r| r.chevron_pushed = None);
    redraw(ctx, hwnd);
    true
}

/// The bar drawn again (its background too).
fn redraw(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// The pointer at client point `at` without a drag (Wine's
/// REBAR_MouseMove): a chevron under it is hot (drawn raised) and the bar
/// watches for the pointer leaving (WM_MOUSELEAVE); the one before is
/// not.
fn hover(ctx: &ApiContext, hwnd: u32, at: (i32, i32)) {
    let (flags, band) = hit_at(ctx, hwnd, at);
    let new = band.filter(|_| flags == RBHT_CHEVRON);
    let old = with_rebar(ctx, hwnd, |r| core::mem::replace(&mut r.chevron_hot, new));
    if new.is_some() {
        ctx.shared.borrow_mut().gui.mouse_leave = hwnd;
    }
    if old != new {
        redraw(ctx, hwnd);
    }
}

/// A band's label as the bar shows it. Version 5 draws every character,
/// an "&" too; version 6 (a themed bar) takes the prefix out as DrawText
/// does and underlines the character after it (`prefixed`).
///
/// Windows, #890 (run 50469340782, DejaVu Sans 16 given with WM_SETFONT,
/// bands of "AVATAR To office" and "AVATAR &To office"). Version 5: the
/// label is in that font and TextOut's line, 135 and 147 pixels of ink
/// where DrawText's kerned line is 127, and the header is
/// GetTextExtentPoint32W's 136 and 150 and 13 with a gripper (149, 163),
/// 8 without (144, 158). Version 6: the label is not in that font
/// (WM_GETFONT still answers it) but in the theme's, Segoe UI 9, and
/// DrawText's line, the same 90 pixels with and without the "&" and an
/// underline under the T; the header is DT_CALCRECT's 90 and 13 or 8
/// (103, 98).
fn shown(themed: bool, text: &[u16]) -> Vec<u16> {
    if themed { crate::win32::commctrl::shown_label(text, false) } else { text.to_vec() }
}

/// How many characters of a themed bar's shown label are before the one
/// its "&" underlines.
fn prefixed(text: &[u16]) -> Option<usize> {
    let amp = u16::from(b'&');
    let (mut i, mut out, mut found) = (0, 0, None);
    while i < text.len() {
        if text[i] == amp {
            i += 1;
            if i < text.len() && text[i] != amp {
                found = Some(out);
            }
        }
        if i < text.len() {
            out += 1;
        }
        i += 1;
    }
    found
}

/// A label's width as the bar draws it.
fn text_width(ctx: &ApiContext, hwnd: u32, text: &[u16]) -> i32 {
    let (font, themed) = with_rebar(ctx, hwnd, |r| (r.font, r.themed));
    font.width(ctx, &shown(themed, text))
}

/// The labels' font and widths, by whether the bar draws themed and by
/// WM_SETFONT's font: taken again when either changed.
fn relabel(ctx: &ApiContext, hwnd: u32) {
    let themed = ctx.shared.borrow().uxtheme.window_themed(hwnd);
    let texts: Vec<Vec<u16>> = with_rebar(ctx, hwnd, |r| {
        r.themed = themed;
        r.font = if themed { LabelFont::default().drawn() } else { r.given };
        r.bands.iter().map(|b| b.text.clone()).collect()
    });
    let widths: Vec<i32> = texts.iter().map(|t| text_width(ctx, hwnd, t)).collect();
    with_rebar(ctx, hwnd, |r| {
        for (band, width) in r.bands.iter_mut().zip(widths) {
            band.text_width = width;
        }
    });
}

/// Where a band's label goes in its text rectangle: DT_CENTER |
/// DT_VCENTER | DT_SINGLELINE.
fn label_origin(font: &LabelFont, text: Rect, width: i32) -> (i32, i32) {
    (text.left + (text.width() - width) / 2, text.top + (text.height() - font.height()) / 2)
}

/// Draw the bands' headers: the gripper (a raised edge), the label
/// centred in its rectangle in the bar's face with what it lacks linked,
/// then the images; WS_BORDER's etched frame.
fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    let placed = placed(&rebar);
    // Each label's line, and where a themed bar's prefix underlines it
    // (from the label's start, and how wide).
    let lines: Vec<(Option<FaceLine>, Option<(i32, i32)>)> = placed
        .iter()
        .map(|p| {
            let text = &rebar.bands[p.index].text;
            if !p.header.text {
                return (None, None);
            }
            let label = shown(rebar.themed, text);
            let underline = prefixed(text).filter(|_| rebar.themed).map(|before| {
                let from = rebar.font.width(ctx, &label[..before]);
                (from, rebar.font.width(ctx, &label[..=before]) - from)
            });
            (rebar.font.line(ctx, &label), underline)
        })
        .collect();
    {
        let mut shared = ctx.shared.borrow_mut();
        let themed = shared.uxtheme.window_themed(hwnd);
        user::with_painter(&mut shared, hwnd, true, |p| draw_headers(p, &rebar, &placed, &lines, themed));
    }
    // Labels in a TrueType font, on the DC.
    if matches!(rebar.font, LabelFont::TrueType { .. }) {
        for placed in placed.iter().filter(|p| p.header.text) {
            let band = &rebar.bands[placed.index];
            let text = parts(&rebar, placed).text;
            let (x, y) = label_origin(&rebar.font, text, band.text_width);
            rebar.font.draw_on_dc(ctx, memory, hdc, x, y, &shown(rebar.themed, &band.text), fore_colour(band), text);
        }
    }
    for placed in placed.iter().filter(|p| p.header.image) {
        let band = &rebar.bands[placed.index];
        let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&rebar.image_list).and_then(|l| l.images.get(band.image.max(0) as usize).cloned());
        if let Some(image) = image {
            let r = parts(&rebar, placed).image;
            draw_image(ctx, memory, hdc, r.left, r.top, &image, None, false);
        }
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
    draw_frame(ctx, hwnd);
}

/// What the bar's frame is (Wine's REBAR_NCPaint), in its window's
/// coordinates: WS_BORDER's etched edge (DrawEdge EDGE_ETCHED, BF_RECT);
/// else a themed bar's top edge (DrawThemeEdge BDR_RAISEDINNER, BF_TOP:
/// one line, as OTW's theme draws edges); else nothing. Without
/// CCS_NODIVIDER the bar sits 2 pixels below where it would (Wine's
/// REBAR_ForceResize): that "two-pixel highlight" of Microsoft's
/// CCS_NODIVIDER is the parent's, outside the bar's window, whose client
/// area is all of it (Wine's test_resize), so the bar draws no divider.
fn frame(style: u32, themed: bool, (w, h): (i32, i32)) -> Vec<(Rect, Rgb)> {
    let (shadow, light) = (sys_color(COLOR_BTNSHADOW), sys_color(COLOR_BTNHIGHLIGHT));
    if style & WS_BORDER != 0 {
        // EDGE_ETCHED: the shadow, then the highlight inside it, on all
        // four sides.
        return vec![
            (Rect::new(0, 0, w - 1, 1), shadow),
            (Rect::new(0, 0, 1, h - 1), shadow),
            (Rect::new(1, 1, w - 2, 2), light),
            (Rect::new(1, 1, 2, h - 2), light),
            (Rect::new(0, h - 1, w, h), light),
            (Rect::new(w - 1, 0, w, h), light),
            (Rect::new(1, h - 2, w - 1, h - 1), shadow),
            (Rect::new(w - 2, 1, w - 1, h - 1), shadow),
        ];
    }
    if themed {
        return vec![(Rect::new(0, 0, w, 1), crate::win32::uxtheme::look::LINE)];
    }
    Vec::new()
}

fn draw_frame(ctx: &ApiContext, hwnd: u32) {
    let Some((style, w, h)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.width, w.height)) else { return };
    let themed = ctx.shared.borrow().uxtheme.window_themed(hwnd);
    let lines = frame(style, themed, (w, h));
    if lines.is_empty() {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, false, |p| {
        for (r, c) in &lines {
            p.fill(*r, *c);
        }
    });
}

/// A themed bar's gripper is the theme's (Wine's REBAR_DrawGripper:
/// DrawThemeBackground RP_GRIPPER), else a raised edge; a chevron's
/// arrow (Wine's REBAR_DrawFlatChevron).
fn draw_headers(p: &mut user::Painter<'_>, rebar: &Rebar, placed: &[Placed], lines: &[(Option<FaceLine>, Option<(i32, i32)>)], themed: bool) {
    use crate::win32::uxtheme::look;
    for (placed, (line, underline)) in placed.iter().zip(lines) {
        let parts = parts(rebar, placed);
        let (gripper, text) = (parts.gripper, parts.text);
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
        if let Some(c) = parts.chevron {
            draw_chevron(p, c, chevron_state(rebar, placed.index), themed);
        }
        if let (Some(line), LabelFont::Face(face)) = (line, &rebar.font) {
            // DT_CENTER | DT_VCENTER | DT_SINGLELINE, cut at the rectangle.
            let (x, y) = label_origin(&rebar.font, text, line.width(face));
            let saved = p.clip.clone();
            p.clip = saved.intersect_rect(&p.device(text));
            let colour = fore_colour(&rebar.bands[placed.index]);
            p.line_in(face, x, y, line, colour);
            // A themed bar's prefix: a line under the character.
            if let Some((from, width)) = underline {
                p.hline(x + from, x + from + width, y + face.ascent + 1, colour);
            }
            p.clip = saved;
        }
    }
}

/// A chevron's state, as the theme's RP_CHEVRON numbers them:
/// CHEVS_NORMAL, CHEVS_HOT (the pointer over it), CHEVS_PRESSED (its
/// RBN_CHEVRONPUSHED being handled).
fn chevron_state(rebar: &Rebar, index: usize) -> i32 {
    if rebar.chevron_pushed == Some(index) {
        3
    } else if rebar.chevron_hot == Some(index) {
        2
    } else {
        1
    }
}

/// Draw a chevron (Wine's REBAR_DrawChevron): a themed bar's is the
/// theme's RP_CHEVRON in its state; else the arrow (REBAR_DrawFlatChevron),
/// on a raised edge when hot, on a sunken one and a pixel down and right
/// when pushed (DrawEdge BDR_RAISEDINNER, BDR_SUNKENOUTER, BF_MIDDLE).
fn draw_chevron(p: &mut user::Painter<'_>, c: Rect, state: i32, themed: bool) {
    use crate::win32::uxtheme::look;
    if let Some(chevron_look) = themed.then(|| look::look(look::Class::Rebar, 4, state)).flatten() {
        crate::win32::uxtheme::draw::draw(p, &chevron_look, c);
        return;
    }
    let (shadow, light) = (sys_color(COLOR_BTNSHADOW), sys_color(COLOR_BTNHIGHLIGHT));
    let (top_left, bottom_right) = match state {
        3 => (shadow, light),
        2 => (light, shadow),
        _ => (0, 0),
    };
    if state != 1 {
        p.fill(c, sys_color(COLOR_BTNFACE));
        p.hline(c.left, c.right - 1, c.top, top_left);
        p.vline(c.left, c.top, c.bottom - 1, top_left);
        p.hline(c.left, c.right, c.bottom - 1, bottom_right);
        p.vline(c.right - 1, c.top, c.bottom, bottom_right);
    }
    let colour = sys_color(COLOR_WINDOWFRAME);
    let nudge = i32::from(state == 3);
    let (x, y) = (c.left + 2 + nudge, c.top + 10 + nudge);
    p.hline(x, x + 5, y, colour);
    p.hline(x + 1, x + 4, y + 1, colour);
    p.hline(x + 2, x + 3, y + 2, colour);
}

/// A mouse message's client point.
fn point(lparam: u32) -> (i32, i32) {
    ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32)
}

/// RB_BEGINDRAG's and RB_DRAGMOVE's point: the one given, or where the
/// pointer is for (DWORD)-1.
fn drag_point(ctx: &ApiContext, hwnd: u32, lparam: u32) -> (i32, i32) {
    if lparam == u32::MAX {
        let shared = ctx.shared.borrow();
        let (sx, sy) = shared.gui.cursor;
        let (ox, oy) = user::client_screen_origin(&shared.gui, hwnd);
        (sx - ox, sy - oy)
    } else {
        point(lparam)
    }
}

/// The rebar's window procedure; the message is kept while it is
/// handled (NMREBARAUTOBREAK's uMsg).
pub fn rebar_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let known = |ctx: &ApiContext| ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().rebars.contains_key(&hwnd);
    if msg == user::WM_DESTROY || !(known(ctx) || (0x0400..=0x04FF).contains(&msg)) {
        return handle(ctx, memory, hwnd, msg, wparam, lparam);
    }
    // (Themed or not is the window's to change: SetWindowTheme.)
    let themed = ctx.shared.borrow().uxtheme.window_themed(hwnd);
    if with_rebar(ctx, hwnd, |r| r.themed) != themed {
        relabel(ctx, hwnd);
        if with_rebar(ctx, hwnd, |r| !r.bands.is_empty()) {
            layout(ctx, memory, hwnd);
        }
    }
    let outer = with_rebar(ctx, hwnd, |r| core::mem::replace(&mut r.message, msg));
    let result = handle(ctx, memory, hwnd, msg, wparam, lparam);
    if known(ctx) {
        with_rebar(ctx, hwnd, |r| r.message = outer);
    }
    result
}

fn handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match msg {
        // RB_INSERTBANDA/W (index, info)
        0x0401 | 0x040A => {
            let mut band = with_rebar(ctx, hwnd, |r| r.new_band());
            apply(memory, &mut band, lparam, msg == 0x040A);
            band.text_width = text_width(ctx, hwnd, &band.text);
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
            band.text_width = text_width(ctx, hwnd, &band.text);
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
        0x040D => with_rebar(ctx, hwnd, |r| if r.visible().is_empty() { 0 } else { r.rows as u32 }),
        // RB_GETROWHEIGHT (index): the height of the band's row.
        0x040E => with_rebar(ctx, hwnd, |r| match r.bands.get(wparam as usize) {
            Some(b) if r.shown(b) => b.rect.height() as u32,
            _ => 0,
        }),
        // RB_GETBARHEIGHT
        0x041B => with_rebar(ctx, hwnd, |r| r.calc.1 as u32),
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
        // RB_GETRECT (index, RECT*): the band as laid out (swapped in a
        // CCS_VERT bar, as Windows gives it).
        0x0409 => match with_rebar(ctx, hwnd, |r| r.bands.get(wparam as usize).filter(|b| r.shown(b)).map(|b| b.rect)) {
            Some(rect) => {
                let _ = crate::win32::gdi::write_rect(memory, lparam, rect);
                1
            }
            None => 0,
        },
        // RB_HITTEST (RBHITTESTINFO*: pt, flags, iBand): the band.
        0x0408 => {
            if lparam == 0 {
                return u32::MAX;
            }
            let at = (memory.read_u32(lparam).unwrap_or(0) as i32, memory.read_u32(lparam + 4).unwrap_or(0) as i32);
            let (flags, band) = hit_at(ctx, hwnd, at);
            let band = band.map_or(u32::MAX, |b| b as u32);
            let _ = memory.write_u32(lparam + 8, flags);
            let _ = memory.write_u32(lparam + 12, band);
            band
        }
        // RB_MAXIMIZEBAND (index, ideal), RB_MINIMIZEBAND (index).
        0x041F | 0x041E => {
            let done = with_rebar(ctx, hwnd, |r| if msg == 0x041F { maximize(r, wparam as usize, lparam != 0) } else { minimize(r, wparam as usize) });
            if done {
                move_children(ctx, memory, hwnd);
            }
            u32::from(done)
        }
        // RB_MOVEBAND (from, to): the order changed, laid out by the
        // next change (Wine's REBAR_MoveBand, as Windows).
        0x0427 => with_rebar(ctx, hwnd, |r| {
            let (from, to) = (wparam as usize, lparam as usize);
            if from >= r.bands.len() || to >= r.bands.len() {
                return 0;
            }
            let band = r.bands.remove(from);
            r.bands.insert(to, band);
            1
        }),
        // RB_BEGINDRAG (index, point or -1), RB_DRAGMOVE (point or -1),
        // RB_ENDDRAG: a drag as by the mouse, without RBN_BEGINDRAG and
        // RBN_ENDDRAG.
        0x0418 => {
            if (wparam as usize) < with_rebar(ctx, hwnd, |r| r.bands.len()) {
                let at = drag_point(ctx, hwnd, lparam);
                begin_drag(ctx, hwnd, wparam as usize, at, false);
            }
            0
        }
        0x0419 => {
            let at = drag_point(ctx, hwnd, lparam);
            drag_to(ctx, memory, hwnd, at, false);
            0
        }
        0x041A => {
            end_drag(ctx, memory, hwnd, false);
            0
        }
        // RB_SIZETORECT (RECT*): rows broken and bands grown to its height.
        0x0417 => {
            let Some(rect) = (lparam != 0).then(|| crate::win32::gdi::read_rect(memory, lparam)).flatten() else { return 0 };
            let height = if with_rebar(ctx, hwnd, |r| r.vertical()) { rect.width() } else { rect.height() };
            if with_rebar(ctx, hwnd, |r| size_to_height(r, height)) {
                layout(ctx, memory, hwnd);
            }
            1
        }
        // RB_PUSHCHEVRON (index, lParamNM).
        0x042B => u32::from(push_chevron(ctx, memory, hwnd, wparam as usize, lparam)),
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
        // RB_SETPARENT: the window the notifications go to; the old one.
        0x0407 => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            with_rebar(ctx, hwnd, |r| {
                let old = if r.notify != 0 { r.notify } else { parent };
                r.notify = wparam;
                old
            })
        }
        // RB_GETBANDBORDERS (index, RECT*): the header's width on the
        // left; with RBS_BANDBORDERS cxHeader + 4 on the left, 1 above
        // and below, as Windows (Wine's REBAR_GetBandBorders).
        0x0422 => {
            let borders = with_rebar(ctx, hwnd, |r| {
                r.bands.get(wparam as usize).map(|b| {
                    let header = header(r, b);
                    // Without RBS_BANDBORDERS the header's width and 0
                    // (#1008; bars985.c, run 50504366329: "borders 9 0 0
                    // 0" for a gripper and RBBS_CHILDEDGE).
                    if r.style & RBS_BANDBORDERS != 0 { Rect::new(header.width + 4, 1, 0, 1) } else { Rect::new(header.width, 0, 0, 0) }
                })
            });
            let Some(borders) = borders else { return 0 };
            let _ = crate::win32::gdi::write_rect(memory, lparam, borders);
            1
        }
        0x0400..=0x04FF => 0,
        // WM_CREATE: the labels' font is the bars' own, Segoe UI 9, which
        // WM_GETFONT answers (#985, `commctrl::give_bar_font`).
        0x0001 => {
            let font = crate::win32::commctrl::give_bar_font(ctx, hwnd);
            let font = LabelFont::of(ctx, font);
            with_rebar(ctx, hwnd, |r| r.given = font);
            relabel(ctx, hwnd);
            0
        }
        // WM_SETFONT (REBAR_SetFont, #750): the bands' labels measured
        // again in the font (0: the default), the headers and the bar's
        // height following; WM_GETFONT gives it back (DefWindowProc).
        user::WM_SETFONT => {
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            let font = LabelFont::of(ctx, wparam);
            with_rebar(ctx, hwnd, |r| r.given = font);
            relabel(ctx, hwnd);
            layout(ctx, memory, hwnd);
            0
        }
        // WM_SIZE (Wine's REBAR_Size): laid out again (RBS_AUTOSIZE: and
        // sized to its height), unless the bar sized itself.
        user::WM_SIZE => {
            if with_rebar(ctx, hwnd, |r| r.resizing) {
                return 0;
            }
            if with_rebar(ctx, hwnd, |r| r.style & RBS_AUTOSIZE != 0) {
                auto_size(ctx, memory, hwnd, true);
            } else {
                layout(ctx, memory, hwnd);
            }
            0
        }
        // A new style (RBS_BANDBORDERS, RBS_VARHEIGHT, CCS_VERT): laid
        // out again.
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
        WM_NCPAINT => {
            draw_frame(ctx, hwnd);
            0
        }
        // WM_ERASEBKGND: the bands' colours and bitmaps on the DC given,
        // so a transparent toolbar's DC (its origin moved under the band,
        // #769) gets the part under it (#779).
        user::WM_ERASEBKGND => {
            erase(ctx, memory, hwnd, wparam);
            1
        }
        // WM_LBUTTONDOWN (Wine's REBAR_LButtonDown): a chevron pushed; a
        // gripper or caption grabbed. WM_LBUTTONDBLCLK on a header: with
        // RBS_DBLCLKTOGGLE the band toggled, else a click as any other.
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let at = point(lparam);
            let (flags, band) = hit_at(ctx, hwnd, at);
            let Some(band) = band else { return 0 };
            match flags {
                RBHT_CHEVRON => {
                    push_chevron(ctx, memory, hwnd, band, 0);
                }
                RBHT_GRABBER | RBHT_CAPTION => {
                    if msg == WM_LBUTTONDBLCLK && with_rebar(ctx, hwnd, |r| r.style & RBS_DBLCLKTOGGLE != 0) {
                        toggle(ctx, memory, hwnd, band);
                    } else {
                        begin_drag(ctx, hwnd, band, at, true);
                    }
                }
                _ => {}
            }
            0
        }
        WM_MOUSEMOVE => {
            if with_rebar(ctx, hwnd, |r| r.drag.is_some()) {
                drag_to(ctx, memory, hwnd, point(lparam), true);
            } else {
                hover(ctx, hwnd, point(lparam));
            }
            0
        }
        // WM_MOUSELEAVE (Wine's REBAR_MouseLeave): no chevron hot.
        WM_MOUSELEAVE => {
            if with_rebar(ctx, hwnd, |r| r.chevron_hot.take()).is_some() {
                redraw(ctx, hwnd);
            }
            0
        }
        WM_LBUTTONUP => {
            end_drag(ctx, memory, hwnd, true);
            0
        }
        // Capture taken away: the drag ends where it is.
        WM_CAPTURECHANGED => {
            if ctx.shared.borrow().gui.capture != hwnd && with_rebar(ctx, hwnd, |r| r.drag.is_some()) {
                end_drag(ctx, memory, hwnd, false);
            }
            0
        }
        // WM_SETCURSOR (Wine's REBAR_SetCursor): the sizing arrow over a
        // gripper (up and down in a CCS_VERT bar's flat gripper); the
        // arrow elsewhere but over a band's child.
        WM_SETCURSOR if wparam == hwnd && lparam & 0xFFFF == 1 => {
            let at = {
                let shared = ctx.shared.borrow();
                let (sx, sy) = shared.gui.cursor;
                let (ox, oy) = user::client_screen_origin(&shared.gui, hwnd);
                (sx - ox, sy - oy)
            };
            let (flags, _) = hit_at(ctx, hwnd, at);
            let style = with_rebar(ctx, hwnd, |r| r.style);
            let id = match flags {
                RBHT_GRABBER if style & CCS_VERT != 0 && style & RBS_VERTICALGRIPPER == 0 => crate::win32::cursor::IDC_SIZENS,
                RBHT_GRABBER => crate::win32::cursor::IDC_SIZEWE,
                RBHT_CLIENT => return user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
                _ => crate::win32::cursor::IDC_ARROW,
            };
            if let Some(shape) = crate::win32::cursor::Shape::from_id(id) {
                ctx.shared.borrow().gui.shown.set_cursor_handle(shape.handle());
                return 1;
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // Notifications and commands from the bands' children go to the
        // rebar's parent (RB_SETPARENT's window).
        user::WM_COMMAND | WM_NOTIFY => {
            let (parent, _) = notify_target(ctx, hwnd);
            if parent != 0 { user::send(ctx, memory, parent, msg, wparam, lparam) } else { 0 }
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// A fixed band holding `child`, its colour `back`, for other modules'
/// tests (a toolbar in a band, #779).
#[cfg(test)]
pub(crate) fn test_band(ctx: &ApiContext, hwnd: u32, child: u32, min: (i32, i32), back: Rgb) {
    let width = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| user::client_size(w).0);
    with_rebar(ctx, hwnd, |r| {
        let band = Band { child, min_cx: min.0, min_cy: min.1, cy_child: min.1, style: RBBS_FIXEDSIZE, back: rgb_to_colorref(back), ..r.new_band() };
        r.bands.push(band);
        let height = relayout(r, width);
        r.calc = (width, height);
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

    /// RB_INSERTBANDW of a band: (style, label, child, cxMinChild,
    /// cyMinChild); RBBS_CHILDEDGE besides `style` (#1008: `add`).
    fn insert(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, style: u32, text: &str, child: u32, min: (u32, u32)) {
        let style = RBBS_CHILDEDGE | style;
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
        LabelFont::default().width(ctx, &text.encode_utf16().collect::<Vec<u16>>())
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
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 0), (4 + abc + 4, RBBS_CHILDEDGE), "a lone band: no gripper");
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
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 0), (50, RBBS_FIXEDHEADER | RBBS_CHILDEDGE));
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
        assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.width)), Some((header, 400 - header - POST_CHILD)));
        rebar_proc(&ctx, &mut memory, hwnd, 0x0422, 0, 0x2_5000);
        assert_eq!(memory.read_u32(0x2_5000), Some(header as u32), "RB_GETBANDBORDERS");
        rebar_proc(&ctx, &mut memory, hwnd, 0x0409, 0, 0x2_5000);
        assert_eq!((memory.read_u32(0x2_5008), memory.read_u32(0x2_500C)), (Some(400), Some(26)), "RB_GETRECT");
        let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
        let placed = place(&rebar, 400);
        let Parts { gripper, text, .. } = parts(&rebar, &placed[0]);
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
            rebar.bands.push(Band { text_width: LabelFont::default().width(&ctx, &units), text: units, min_cy: 22, min_cx: 50, style: RBBS_CHILDEDGE, ..Band::new() });
        }
        let placed = place(&rebar, 400);
        let face = crate::win32::gfx::pick_face(13, false);
        let lines: Vec<(Option<FaceLine>, Option<(i32, i32)>)> = placed.iter().map(|p| (p.header.text.then(|| FaceLine::new(&ctx, face, &rebar.bands[p.index].text)), None)).collect();
        let (w, h) = (400, 26);
        let mut surface = Surface::new(w, h, 32);
        surface.pixels = vec![sys_color(15); (w * h) as usize];
        let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None };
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

    /// #890 (Windows, run 50469340782; `shown`): comctl32 version 5's
    /// band label is TextOut's line in WM_SETFONT's font with its "&"
    /// drawn, and the header is that line's extent and 13 with a gripper,
    /// 8 without. In DejaVu Sans 16 "AVATAR To office" is 136 wide
    /// (DrawText's kerned line would be 128) and "AVATAR &To office" 150:
    /// headers of 149 and 163, 144 and 158, as on Windows.
    #[test]
    fn an_unthemed_rebars_label_is_text_outs_line_in_its_font_with_the_prefix_drawn() {
        let (ctx, mut memory, hwnd) = bar();
        let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"DejaVu Sans".to_vec() };
        let font = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        rebar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, font, 1);
        // (OTW's advances of the font are not Windows' to the pixel: the
        // headers are told by the extents here.)
        let extent = |text: &str| crate::win32::ttfont::font_text_width(&ctx, font, &text.encode_utf16().collect::<Vec<u16>>());
        let bands = [(0, "AVATAR To office", 13), (0, "AVATAR &To office", 13), (RBBS_NOGRIPPER, "AVATAR To office", 8), (RBBS_NOGRIPPER, "AVATAR &To office", 8)];
        for (style, text, _) in bands {
            insert(&ctx, &mut memory, hwnd, style, text, 0, (10, 10));
        }
        for (band, (style, text, pad)) in bands.into_iter().enumerate() {
            assert_eq!(header_of(&ctx, &mut memory, hwnd, band as u32).0, extent(text) + pad, "{text:?} {style:#x}");
        }
        assert!(extent("AVATAR &To office") > extent("AVATAR To office"), "the prefix is a character");
        let units: Vec<u16> = "AVATAR To office".encode_utf16().collect();
        assert!(crate::win32::gdi::font_draw_text_width(&ctx, font, &units).unwrap() < extent("AVATAR To office"), "DrawText's line is narrower");
    }

    /// #890 (Windows, run 50469340782; `shown`): comctl32 version 6's
    /// band label is not in WM_SETFONT's font (WM_GETFONT still answers
    /// it) but in the GUI font, with the prefix taken out and the
    /// character after it underlined: "AVATAR To office" and "AVATAR &To
    /// office" have one header, the label's width and 13 with a gripper,
    /// 8 without. SetWindowTheme(hwnd, "", "") makes it version 5's.
    #[test]
    fn a_themed_rebars_label_is_in_the_gui_font_with_its_prefix_underlined() {
        let (ctx, mut memory, hwnd) = bar();
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let lf = crate::win32::gdi::LogFont { height: -30, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"MS Sans Serif".to_vec() };
        let big = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
        rebar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, big, 1);
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0), big, "WM_GETFONT");
        let plain = width_of(&ctx, "AVATAR To office");
        let bands = [(0, "AVATAR To office", 13), (0, "AVATAR &To office", 13), (RBBS_NOGRIPPER, "AVATAR &To office", 8)];
        for (style, text, _) in bands {
            insert(&ctx, &mut memory, hwnd, style, text, 0, (10, 10));
        }
        for (band, (style, text, pad)) in bands.into_iter().enumerate() {
            assert_eq!(header_of(&ctx, &mut memory, hwnd, band as u32).0, plain + pad, "{text:?} {style:#x}");
        }
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041B, 0, 0) as i32, LabelFont::default().height().max(10 + 2 * BORDER), "the bar is a line of the GUI font tall");
        // The underlined character: the T, 7 characters in; "&&" is an
        // "&" and underlines nothing.
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(prefixed(&units("AVATAR &To office")), Some(7));
        assert_eq!(shown(true, &units("AVATAR &To office")), units("AVATAR To office"));
        assert_eq!(prefixed(&units("AVATAR To office")), None);
        assert_eq!((prefixed(&units("a && b")), shown(true, &units("a && b"))), (None, units("a & b")));
        assert_eq!(shown(false, &units("a &b")), units("a &b"));
        // Themed off: version 5's label again, in the font given.
        ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(hwnd);
        let face = ctx.shared.borrow().gdi.font(big).face();
        let wide = FaceLine::new(&ctx, face, &units("AVATAR &To office")).width(face);
        assert_eq!(header_of(&ctx, &mut memory, hwnd, 1).0, wide + 13);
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
            rebar.bands.push(Band { text_width: LabelFont::default().width(&ctx, &units), text: units, min_cy: 22, min_cx: 50, fore, style: RBBS_FIXEDSIZE, ..Band::new() });
        }
        let placed = place(&rebar, 400);
        let face = crate::win32::gfx::pick_face(13, false);
        let lines: Vec<(Option<FaceLine>, Option<(i32, i32)>)> = placed.iter().map(|p| (Some(FaceLine::new(&ctx, face, &rebar.bands[p.index].text)), None)).collect();
        let (w, h) = (400, 26);
        let mut surface = Surface::new(w, h, 32);
        surface.pixels = vec![sys_color(15); (w * h) as usize];
        let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None };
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
            rebar.bands.push(Band { min_cx, min_cy, style: band_style | RBBS_FIXEDSIZE | RBBS_CHILDEDGE, ..Band::new() });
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
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = 0x5000_0000 | CCS_NODIVIDER | RBS_BANDBORDERS | RBS_VARHEIGHT;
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
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = 0x5000_0000 | CCS_NODIVIDER;
        rebar_proc(&ctx, &mut memory, hwnd, user::WM_STYLECHANGED, (-16i32) as u32, 0);
        rebar_proc(&ctx, &mut memory, hwnd, 0x0409, 1, 0x2_5000);
        assert_eq!(crate::win32::gdi::read_rect(&mut memory, 0x2_5000).map(|r| r.left), Some(104));
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041B, 0, 0), 34 + 34, "rows of the tallest's height, none between");
        rebar_proc(&ctx, &mut memory, hwnd, 0x0422, 0, 0x2_5000);
        assert_eq!(memory.read_u32(0x2_5000), Some(0), "RB_GETBANDBORDERS: no header, 0 (#1008)");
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
            let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None };
            draw_headers(&mut p, &rebar, &placed, &[(None, None), (None, None)], themed);
            let count = |c: u32| (0..10).flat_map(|x| (0..h).map(move |y| (x, y))).filter(|&(x, y)| surface.pixels[(y * w + x) as usize] & 0xFF_FFFF == c).count();
            (count(sys_color(20)), count(crate::win32::uxtheme::look::LINE_HOT))
        };
        let (light, dots) = draw(false);
        assert!(light > 10 && dots == 0, "the raised edge: {light} {dots}");
        let (light, dots) = draw(true);
        assert!(light == 0 && dots > 8, "the theme's dots: {light} {dots}");
    }

    // ── #791, #792: dragging, toggling, hit tests; CCS_* and sizing ─────

    const PARENT_PROC: u32 = 0x40_9000;
    const WS_CHILD_VISIBLE: u32 = 0x5000_0000;

    /// A program whose window (0x800, its client 400 x 300 at the
    /// screen's corner) holds the rebar (0x801) and records the rebar's
    /// notifications: (code, uBand of NMREBAR or NMREBARCHEVRON, else
    /// -1); RBN_CHEVRONPUSHED's rectangle and RBN_AUTOSIZE's
    /// (fChanged, rcTarget, rcActual). It answers `answers`' codes.
    /// #800: RBN_CHILDSIZE's (uBand, wID, rcChild, rcBand), its rcChild
    /// changed to `child_rect` when given; RBN_AUTOBREAK's (uBand, wID,
    /// uMsg, fStyleCurrent, fAutoBreak), fAutoBreak cleared for the wIDs
    /// in `refuse`; whose chevron the bar drew pushed during
    /// RBN_CHEVRONPUSHED (read from `shared`).
    struct Recorder {
        memory: crate::win32::nt6::testing::Sparse,
        seen: Vec<(u32, i32)>,
        chevron: Option<Rect>,
        autosize: Option<(u32, Rect, Rect)>,
        answers: Vec<(u32, u32)>,
        child_sizes: Vec<(u32, u32, Rect, Rect)>,
        child_rect: Option<Rect>,
        breaks: Vec<(u32, u32, u32, u32, u32)>,
        refuse: Vec<u32>,
        shared: Option<std::rc::Rc<core::cell::RefCell<crate::win32::SharedState>>>,
        pushed: Option<Option<usize>>,
    }

    impl Recorder {
        fn codes(&self) -> Vec<u32> {
            self.seen.iter().map(|s| s.0).collect()
        }
    }

    impl GuestMemory for Recorder {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            assert_eq!(func, PARENT_PROC);
            let (msg, lparam) = (args[1], args[3]);
            if msg != WM_NOTIFY {
                return Some(0);
            }
            let code = View::new(&self.memory, &crate::win32::x64::NMHDR, lparam).get32(self, 2);
            let band = match code {
                RBN_BEGINDRAG | RBN_ENDDRAG => View::new(&self.memory, &NMREBAR, lparam).get32(self, 5) as i32,
                RBN_CHEVRONPUSHED => {
                    let v = View::new(&self.memory, &NMREBARCHEVRON, lparam);
                    self.chevron = crate::win32::gdi::read_rect(self, v.at(7));
                    if let Some(shared) = &self.shared {
                        self.pushed = shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().rebars.get(&0x801).map(|r| r.chevron_pushed);
                    }
                    v.get32(self, 4) as i32
                }
                RBN_CHILDSIZE => {
                    let v = View::new(&self.memory, &NMREBARCHILDSIZE, lparam);
                    let (band, id) = (v.get32(self, 4), v.get32(self, 5));
                    let (child, rect) = (crate::win32::gdi::read_rect(self, v.at(6)).unwrap(), crate::win32::gdi::read_rect(self, v.at(7)).unwrap());
                    self.child_sizes.push((band, id, child, rect));
                    if let Some(new) = self.child_rect {
                        let _ = crate::win32::gdi::write_rect(self, v.at(6), new);
                    }
                    // Kept out of `seen`, which the drag tests compare whole.
                    return Some(0);
                }
                RBN_AUTOBREAK => {
                    let v = View::new(&self.memory, &NMREBARAUTOBREAK, lparam);
                    let values = (v.get32(self, 4), v.get32(self, 5), v.get32(self, 7), v.get32(self, 8), v.get32(self, 9));
                    self.breaks.push(values);
                    if self.refuse.contains(&values.1) {
                        v.set(self, 9, 0);
                    }
                    return Some(0);
                }
                RBN_AUTOSIZE => {
                    let v = View::new(&self.memory, &NMRBAUTOSIZE, lparam);
                    let changed = v.get32(self, 4);
                    let (target, actual) = (crate::win32::gdi::read_rect(self, v.at(5)).unwrap(), crate::win32::gdi::read_rect(self, v.at(6)).unwrap());
                    self.autosize = Some((changed, target, actual));
                    -1
                }
                _ => -1,
            };
            self.seen.push((code, band));
            Some(self.answers.iter().find(|a| a.0 == code).map_or(0, |a| a.1))
        }
    }

    /// A rebar of style `style` (and WS_CHILD | WS_VISIBLE) at (x, y),
    /// `size` big, in a parent whose client is 400 x 300.
    fn recorded(style: u32, at: (i32, i32), size: (i32, i32)) -> (ApiContext, Recorder, u32) {
        let ctx = ApiContext::default();
        let (parent, hwnd) = (0x800, 0x801);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: WS_CHILD_VISIBLE | style, x: at.0, y: at.1, width: size.0, height: size.1, visible: true, class: "ReBarWindow32".into(), ..Default::default() });
        }
        let memory = Recorder {
            memory: crate::win32::nt6::testing::Sparse::new(4),
            seen: Vec::new(),
            chevron: None,
            autosize: None,
            answers: Vec::new(),
            child_sizes: Vec::new(),
            child_rect: None,
            breaks: Vec::new(),
            refuse: Vec::new(),
            shared: Some(ctx.shared.clone()),
            pushed: None,
        };
        (ctx, memory, hwnd)
    }

    /// RB_INSERTBANDW of a band: its style, label, child, cxMinChild and
    /// cyMinChild, cx, cxIdeal, wID; the full REBARBANDINFO.
    #[allow(clippy::too_many_arguments)]
    /// RB_INSERTBANDW of a band with RBBS_CHILDEDGE and `style`, as most
    /// programs make them (#1008: without it a band is only as high as
    /// its child; `add_styled` for that).
    fn add(ctx: &ApiContext, p: &mut Recorder, hwnd: u32, style: u32, text: &str, child: u32, min: (u32, u32), cx: u32, ideal: u32, id: u32) {
        add_styled(ctx, p, hwnd, RBBS_CHILDEDGE | style, text, child, min, cx, ideal, id);
    }

    /// RB_INSERTBANDW of a band of `style` alone.
    fn add_styled(ctx: &ApiContext, p: &mut Recorder, hwnd: u32, style: u32, text: &str, child: u32, min: (u32, u32), cx: u32, ideal: u32, id: u32) {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide(p, 0x2_2000, &units, true);
        let info = 0x2_1000;
        let _ = p.write_bytes(info, &[0u8; 0x80]);
        let v = View::new(p, &REBARBANDINFO, info);
        let mut mask = RBBIM_STYLE | RBBIM_CHILDSIZE | RBBIM_SIZE | RBBIM_IDEALSIZE | RBBIM_ID;
        if !text.is_empty() {
            mask |= RBBIM_TEXT;
        }
        if child != 0 {
            mask |= RBBIM_CHILD;
        }
        for (field, value) in [(0, REBARBANDINFO.size(false)), (1, mask), (2, style), (5, 0x2_2000), (8, child), (9, min.0), (10, min.1), (11, cx), (13, id), (14, min.1), (17, ideal)] {
            v.set(p, field, value);
        }
        assert_eq!(rebar_proc(ctx, p, hwnd, 0x040A, u32::MAX, info), 1);
    }

    /// Three movable bands without labels, cxMinChild 50 (63 with the
    /// gripper's header and the 4 after the child), the first `cx` wide.
    fn three(style: u32, cx: u32) -> (ApiContext, Recorder, u32) {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | style, (0, 0), (400, 30));
        for (i, (cx, band_style)) in [(cx, 0), (0, 0), (0, 0)].into_iter().enumerate() {
            add(&ctx, &mut p, hwnd, band_style, "", 0, (50, 20), cx, 0, 0x41 + i as u32);
        }
        p.seen.clear();
        (ctx, p, hwnd)
    }

    fn mouse(ctx: &ApiContext, p: &mut Recorder, hwnd: u32, msg: u32, (x, y): (i32, i32)) {
        rebar_proc(ctx, p, hwnd, msg, 0, ((y as u32) << 16) | (x as u32 & 0xFFFF));
    }

    /// The bands' (left, right) and wIDs in order.
    fn spans(ctx: &ApiContext, hwnd: u32) -> Vec<(i32, i32, u32)> {
        with_rebar(ctx, hwnd, |r| r.visible().into_iter().map(|i| (r.bands[i].rect.left, r.bands[i].rect.right, r.bands[i].id)).collect())
    }

    fn window_rect(ctx: &ApiContext, hwnd: u32) -> Rect {
        ctx.shared.borrow().gui.window(hwnd).map(|w| Rect::new(w.x, w.y, w.x + w.width, w.y + w.height)).unwrap()
    }

    /// #791, as Wine's REBAR_Layout: each band of a row as wide as its cx
    /// (at least its smallest); the space left goes to the last band
    /// wider than the row's first at its smallest that is not fixed, else
    /// to the last as small; too wide, the bands are shrunk from the
    /// right.
    #[test]
    fn a_rows_bands_take_their_widths_as_windows_lays_them_out() {
        let (ctx, _, hwnd) = three(0, 0);
        assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 126, 0x42), (126, 400, 0x43)], "the last takes the rest");
        let (ctx, _, hwnd) = three(0, 100);
        assert_eq!(spans(&ctx, hwnd), [(0, 274, 0x41), (274, 337, 0x42), (337, 400, 0x43)], "the first, wider than the smallest, takes it");
        let mut rebar = bands(0, &[]);
        for _ in 0..3 {
            rebar.bands.push(Band { min_cx: 50, min_cy: 20, cx: 300, ..Band::new() });
        }
        let widths: Vec<i32> = place(&rebar, 400).iter().map(|p| p.rect.width()).collect();
        assert_eq!(widths, [274, 63, 63], "shrunk from the right");
    }

    /// #791, as Wine's REBAR_LButtonDown, REBAR_MouseMove,
    /// REBAR_HandleLRDrag and REBAR_LButtonUp: a band's gripper dragged
    /// left widens it and shrinks the band before it; dragged right the
    /// band before it widens. Nothing moves until the pointer is more
    /// than SM_CXDRAG away; RBN_BEGINDRAG first (its band), then
    /// RBN_LAYOUTCHANGED and RBN_ENDDRAG when it is let go. The child
    /// follows its band.
    #[test]
    fn a_band_dragged_by_its_gripper_resizes_its_row() {
        let (ctx, mut p, hwnd) = three(0, 200);
        assert_eq!(spans(&ctx, hwnd), [(0, 274, 0x41), (274, 337, 0x42), (337, 400, 0x43)]);
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (277, 10));
        assert_eq!(ctx.shared.borrow().gui.capture, hwnd, "the mouse captured");
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (273, 12));
        assert!(p.seen.is_empty() && spans(&ctx, hwnd)[1].0 == 274, "within SM_CXDRAG: nothing");
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (227, 10));
        assert_eq!(p.seen, [(RBN_BEGINDRAG, 1)]);
        assert_eq!(spans(&ctx, hwnd), [(0, 224, 0x41), (224, 337, 0x42), (337, 400, 0x43)], "dragged left");
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (297, 10));
        assert_eq!(spans(&ctx, hwnd), [(0, 274, 0x41), (274, 337, 0x42), (337, 400, 0x43)], "dragged right: the band before widens");
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (297, 10));
        assert_eq!(p.seen, [(RBN_BEGINDRAG, 1), (RBN_LAYOUTCHANGED, -1), (RBN_ENDDRAG, 1)]);
        assert_eq!(ctx.shared.borrow().gui.capture, 0, "let go");
        // RBN_BEGINDRAG answered nonzero: no drag.
        p.seen.clear();
        p.answers.push((RBN_BEGINDRAG, 1));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (277, 10));
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (227, 10));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (227, 10));
        assert_eq!(p.seen, [(RBN_BEGINDRAG, 1)]);
        assert_eq!(spans(&ctx, hwnd)[1].0, 274, "refused");
    }

    /// #791: a band's child moves with its band when it is dragged.
    #[test]
    fn a_dragged_bands_child_follows_it() {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
        let child = 0x900;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
        add(&ctx, &mut p, hwnd, 0, "", 0, (50, 20), 200, 0, 1);
        add(&ctx, &mut p, hwnd, 0, "", child, (50, 20), 0, 0, 2);
        let x = |ctx: &ApiContext| ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.width)).unwrap();
        assert_eq!(x(&ctx), (337 + 9, 400 - 337 - 9 - POST_CHILD));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (340, 10));
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (240, 10));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (240, 10));
        assert_eq!(x(&ctx), (237 + 9, 400 - 237 - 9 - POST_CHILD));
    }

    /// #791, as Wine's REBAR_HandleUDDrag: a band dragged out of its row
    /// into another goes in it where the pointer is, its RBBS_BREAK
    /// gone; below the last row it starts a row of its own at the end,
    /// above the first at the start. The bar's height follows
    /// (RBN_HEIGHTCHANGE).
    #[test]
    fn a_band_dragged_to_another_row_moves_there() {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
        for (id, style) in [(0x41, 0), (0x42, 0), (0x43, RBBS_BREAK)] {
            add(&ctx, &mut p, hwnd, style, "", 0, (50, 20), 0, 0, id);
        }
        p.seen.clear();
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 2, "two rows");
        assert_eq!(window_rect(&ctx, hwnd).height(), 48);
        // The third band's gripper, up into the first row past the second.
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (3, 30));
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (300, 10));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (300, 10));
        assert_eq!(p.seen, [(RBN_BEGINDRAG, 2), (RBN_HEIGHTCHANGE, -1), (RBN_LAYOUTCHANGED, -1), (RBN_ENDDRAG, 2)]);
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 1, "one row");
        assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 126, 0x42), (126, 400, 0x43)]);
        assert_eq!(window_rect(&ctx, hwnd).height(), 24, "the bar as tall as the row");
        // The first band below the row: a row of its own, last.
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (3, 10));
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (3, 40));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (3, 40));
        let ids: Vec<u32> = with_rebar(&ctx, hwnd, |r| r.bands.iter().map(|b| b.id).collect());
        assert_eq!(ids, [0x42, 0x43, 0x41]);
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 2);
        assert_eq!(with_rebar(&ctx, hwnd, |r| r.bands[2].style & RBBS_BREAK), RBBS_BREAK);
        // And above the first row: a row of its own, first.
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (3, 30));
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (3, -10));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (3, -10));
        let bands: Vec<(u32, u32)> = with_rebar(&ctx, hwnd, |r| r.bands.iter().map(|b| (b.id, b.style & RBBS_BREAK)).collect());
        assert_eq!(bands, [(0x41, 0), (0x42, RBBS_BREAK), (0x43, 0)]);
    }

    /// #791: dragging a row's first band moves it to where the pointer
    /// is in the row (Wine's REBAR_MoveBandToRowOffset), but not with
    /// RBS_FIXEDORDER (Microsoft's "Rebar Control Styles").
    #[test]
    fn a_rows_first_band_moves_along_it_unless_the_order_is_fixed() {
        for (style, wanted) in [(0, [0x42, 0x43, 0x41]), (RBS_FIXEDORDER, [0x41, 0x42, 0x43])] {
            let (ctx, mut p, hwnd) = three(style, 0);
            mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (3, 10));
            mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (200, 10));
            mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (200, 10));
            assert_eq!(spans(&ctx, hwnd).iter().map(|s| s.2).collect::<Vec<_>>(), wanted, "{style:#x}");
        }
    }

    /// #791: RB_BEGINDRAG, RB_DRAGMOVE and RB_ENDDRAG drag a band as the
    /// mouse does but send neither RBN_BEGINDRAG nor RBN_ENDDRAG
    /// (Microsoft's RB_BEGINDRAG); (DWORD)-1 is where the pointer is.
    #[test]
    fn rb_begindrag_drags_a_band_without_notifications() {
        let (ctx, mut p, hwnd) = three(0, 200);
        rebar_proc(&ctx, &mut p, hwnd, 0x0418, 1, (10 << 16) | 277);
        rebar_proc(&ctx, &mut p, hwnd, 0x0419, 0, (10 << 16) | 227);
        assert_eq!(spans(&ctx, hwnd)[1].0, 224);
        ctx.shared.borrow_mut().gui.cursor = (247, 10);
        rebar_proc(&ctx, &mut p, hwnd, 0x0419, 0, u32::MAX);
        assert_eq!(spans(&ctx, hwnd)[1].0, 244, "the pointer's place");
        rebar_proc(&ctx, &mut p, hwnd, 0x041A, 0, 0);
        assert!(p.seen.is_empty(), "{:?}", p.seen);
        assert!(with_rebar(&ctx, hwnd, |r| r.drag.is_none()));
    }

    /// #791, as Wine's REBAR_MaximizeBand and REBAR_MinimizeBand:
    /// RB_MAXIMIZEBAND widens a band as far as its row lets it (the bands
    /// before, then after, at their smallest), or to its ideal width
    /// (lParam); RB_MINIMIZEBAND makes it its smallest, the band before
    /// it taking the room, a row's first band by maximizing the second.
    #[test]
    fn rb_maximizeband_and_rb_minimizeband_resize_a_band() {
        let (ctx, mut p, hwnd) = three(0, 0);
        with_rebar(&ctx, hwnd, |r| r.bands[2].ideal = 100);
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x041F, 0, 0), 1);
        assert_eq!(spans(&ctx, hwnd), [(0, 274, 0x41), (274, 337, 0x42), (337, 400, 0x43)]);
        rebar_proc(&ctx, &mut p, hwnd, 0x041E, 0, 0);
        assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 337, 0x42), (337, 400, 0x43)], "the first by maximizing the second");
        rebar_proc(&ctx, &mut p, hwnd, 0x041F, 2, 1);
        assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 287, 0x42), (287, 400, 0x43)], "its ideal: 100 + the header + 4");
        rebar_proc(&ctx, &mut p, hwnd, 0x041E, 2, 0);
        assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 337, 0x42), (337, 400, 0x43)]);
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x041F, 9, 0), 0, "no such band");
    }

    /// #791: a click on a band's header that does not move maximizes the
    /// band, a second minimizes it (Microsoft's "Rebar Control
    /// Styles"), each after RBN_MINMAX (a nonzero answer stops it) and
    /// followed by RBN_LAYOUTCHANGED; with RBS_DBLCLKTOGGLE a click does
    /// nothing and a double click toggles.
    #[test]
    fn a_click_on_a_bands_header_maximizes_and_minimizes_it() {
        let (ctx, mut p, hwnd) = three(0, 0);
        let click = |p: &mut Recorder, msg: u32| {
            mouse(&ctx, p, hwnd, msg, (66, 10));
            mouse(&ctx, p, hwnd, WM_LBUTTONUP, (66, 10));
        };
        click(&mut p, WM_LBUTTONDOWN);
        assert_eq!(p.seen, [(RBN_MINMAX, -1), (RBN_LAYOUTCHANGED, -1)]);
        assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 337, 0x42), (337, 400, 0x43)], "maximized");
        click(&mut p, WM_LBUTTONDOWN);
        assert_eq!(spans(&ctx, hwnd), [(0, 274, 0x41), (274, 337, 0x42), (337, 400, 0x43)], "minimized: the band before takes the room");
        p.seen.clear();
        p.answers.push((RBN_MINMAX, 1));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (277, 10));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (277, 10));
        assert_eq!(p.seen, [(RBN_MINMAX, -1)]);
        assert_eq!(spans(&ctx, hwnd)[1], (274, 337, 0x42), "refused");
        // RBS_DBLCLKTOGGLE: the double click.
        let (ctx, mut p, hwnd) = three(RBS_DBLCLKTOGGLE, 0);
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (66, 10));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (66, 10));
        assert!(p.seen.is_empty() && spans(&ctx, hwnd)[1] == (63, 126, 0x42), "a click: nothing");
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDBLCLK, (66, 10));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (66, 10));
        assert_eq!(p.seen, [(RBN_MINMAX, -1), (RBN_LAYOUTCHANGED, -1)]);
        assert_eq!(spans(&ctx, hwnd)[1], (63, 337, 0x42), "a double click: maximized");
    }

    /// #791, as Wine's REBAR_InternalHitTest and REBAR_PushChevron:
    /// RB_HITTEST finds a band's gripper (RBHT_GRABBER), its label
    /// (RBHT_CAPTION), its child (RBHT_CLIENT) and the chevron an
    /// RBBS_USECHEVRON band narrower than cxIdeal has (RBHT_CHEVRON);
    /// nothing elsewhere (RBHT_NOWHERE, -1). A click on the chevron sends
    /// RBN_CHEVRONPUSHED with the band and the chevron's rectangle.
    #[test]
    fn rb_hittest_finds_a_bands_parts_and_its_chevron_is_pushed() {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
        let child = 0x900;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
        add(&ctx, &mut p, hwnd, 0, "Aa", 0, (0, 20), 300, 0, 1);
        add(&ctx, &mut p, hwnd, RBBS_USECHEVRON, "", child, (50, 20), 0, 300, 2);
        assert_eq!(spans(&ctx, hwnd), [(0, 300, 1), (300, 400, 2)]);
        let hit = |p: &mut Recorder, x: i32, y: i32| {
            let _ = p.write_u32(0x2_7000, x as u32);
            let _ = p.write_u32(0x2_7004, y as u32);
            let band = rebar_proc(&ctx, p, hwnd, 0x0408, 0, 0x2_7000) as i32;
            (p.read_u32(0x2_7008).unwrap(), p.read_u32(0x2_700C).unwrap() as i32, band)
        };
        let label = 9 + width_of(&ctx, "Aa");
        assert_eq!(hit(&mut p, 3, 10), (RBHT_GRABBER, 0, 0));
        assert_eq!(hit(&mut p, 12, 10), (RBHT_CAPTION, 0, 0));
        assert_eq!(hit(&mut p, label + 10, 10), (RBHT_CLIENT, 0, 0), "past the header");
        assert_eq!(hit(&mut p, 350, 12), (RBHT_CLIENT, 1, 1));
        // The child from 309, cut 4 before the chevron (#1008): the
        // band's last 12 columns, its whole height (Windows').
        assert_eq!(hit(&mut p, 392, 12), (RBHT_CHEVRON, 1, 1));
        assert_eq!(hit(&mut p, 399, 1), (RBHT_CHEVRON, 1, 1));
        assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.width)), Some((309, 388 - 4 - 309)));
        assert_eq!(hit(&mut p, 500, 10), (RBHT_NOWHERE, -1, -1), "outside");
        assert_eq!(hit(&mut p, 10, 27), (RBHT_NOWHERE, -1, -1), "below the bar's 24 pixels");
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (392, 12));
        assert_eq!(p.seen.last(), Some(&(RBN_CHEVRONPUSHED, 1)));
        assert_eq!(p.chevron, Some(Rect::new(388, 0, 400, 24)));
        // Wide enough for its ideal size: no chevron.
        with_rebar(&ctx, hwnd, |r| r.bands[1].ideal = 50);
        rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
        assert_eq!(hit(&mut p, 392, 12).0, RBHT_CLIENT);
    }

    /// #985: RB_HITTEST along every row of a bar as Windows Server 2025
    /// answers it, comctl32 version 5 (`scripts/windows-oracle/bars985.c`,
    /// run 50504366329, kept as `testdata/bars985-windows.txt`; Server
    /// 2022 the same): the MIRROR guest's "leftovers" bar (380 x 26, two
    /// bands 150 wide with RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, children
    /// 40 x 20 at least, the first RBBS_USECHEVRON and 300 ideally: "0:4,0
    /// 6:2,0 10:3,0 138:8,0 150:3,0 151:1,-1 152:4,1 158:2,1 162:3,1"),
    /// without RBS_BANDBORDERS, with the label "Ab" (in the bar's own
    /// font, Segoe UI 9: 15 wide) with and without a gripper. The bar is
    /// made through WM_CREATE, which gives it that font.
    #[test]
    fn rb_hittest_answers_along_the_bands_as_windows_does() {
        const ORACLE: &str = include_str!("testdata/bars985-windows.txt");
        let cases: [(&str, u32, u32, &str); 6] = [
            ("RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE", RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, ""),
            ("RBS_BANDBORDERS, RBBS_GRIPPERALWAYS", RBS_BANDBORDERS, RBBS_GRIPPERALWAYS, ""),
            ("RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE", 0, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, ""),
            ("RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, text \"Ab\"", RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, "Ab"),
            ("RBS_BANDBORDERS, RBBS_NOGRIPPER | RBBS_CHILDEDGE, text \"Ab\"", RBS_BANDBORDERS, RBBS_NOGRIPPER | RBBS_CHILDEDGE, "Ab"),
            ("RBS_BANDBORDERS, RBBS_NOGRIPPER", RBS_BANDBORDERS, RBBS_NOGRIPPER, ""),
        ];
        let mut checked = 0;
        for (name, bar_style, band_style, text) in cases {
            let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE | bar_style, (10, 190), (380, 26));
            rebar_proc(&ctx, &mut p, hwnd, 0x0001, 0, 0);
            let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
            assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x0031, 0, 0), segoe, "WM_GETFONT: the bars' font");
            if !text.is_empty() && !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), segoe).is_some_and(|f| f.face.win_family == "Selawik") {
                eprintln!("skipping {name}: Segoe UI is not Selawik here");
                continue;
            }
            for i in 0..2u32 {
                ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x900 + i, parent: hwnd, style: 0x4000_0000, width: 60, height: 20, visible: true, class: "Button".into(), ..Default::default() });
                add_styled(&ctx, &mut p, hwnd, band_style | if i == 0 { RBBS_USECHEVRON } else { 0 }, text, 0x900 + i, (40, 20), 150, if i == 0 { 300 } else { 0 }, 7 + i);
            }
            let head = format!("  rebar, {name}:");
            // #1008: each band's rectangle (RB_GETRECT), RB_GETBANDBORDERS
            // and its child's rectangle: "band 0 rect 0 0 150 24 borders
            // 13 1 0 1 child 9 2 134 22; band 1 ...; client 380 x 26".
            let summary = ORACLE.lines().find_map(|l| l.strip_prefix(&head)).unwrap();
            let numbers: Vec<i32> = summary.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect();
            for i in 0..2usize {
                let w = &numbers[i * 13..i * 13 + 13];
                assert_eq!(w[0] as usize, i);
                assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x0409, i as u32, 0x2_5000), 1, "RB_GETRECT");
                let band = crate::win32::gdi::read_rect(&mut p, 0x2_5000).unwrap();
                rebar_proc(&ctx, &mut p, hwnd, 0x0422, i as u32, 0x2_5000);
                let borders = crate::win32::gdi::read_rect(&mut p, 0x2_5000).unwrap();
                let child = ctx.shared.borrow().gui.window(0x900 + i as u32).map(|c| Rect::new(c.x, c.y, c.x + c.width, c.y + c.height)).unwrap();
                assert_eq!(
                    (band, borders, child),
                    (Rect::new(w[1], w[2], w[3], w[4]), Rect::new(w[5], w[6], w[7], w[8]), Rect::new(w[9], w[10], w[11], w[12])),
                    "{name}: band {i}'s rectangle, borders and child"
                );
            }
            let lines: Vec<&str> = ORACLE.lines().skip_while(|l| !l.starts_with(&head)).skip(1).take_while(|l| l.starts_with("    RB_HITTEST")).collect();
            assert_eq!(lines.len(), 11, "{name}");
            for line in lines {
                let rest = line.trim_start().strip_prefix("RB_HITTEST along x at y ").unwrap();
                let (y, windows) = rest.split_once(" (x:flags,band):").unwrap();
                let y: i32 = y.parse().unwrap();
                let mut ours = String::new();
                let mut last = (u32::MAX, i32::MIN);
                for x in -2..382 {
                    let (flags, band) = hit_at(&ctx, hwnd, (x, y));
                    let now = (flags, band.map_or(-1, |b| b as i32));
                    if now != last {
                        ours += &format!(" {x}:{:x},{}", now.0, now.1);
                        last = now;
                    }
                }
                assert_eq!(ours, windows, "{name}, y {y}");
                checked += 1;
            }
        }
        assert!(checked >= 44, "{checked}");
    }

    /// #791, as Wine's REBAR_SetCursor: over a gripper the sizing arrow
    /// (left and right; up and down in a CCS_VERT bar), elsewhere the
    /// arrow.
    #[test]
    fn the_pointer_over_a_gripper_is_the_sizing_arrow() {
        use crate::win32::cursor::{Shape, IDC_ARROW, IDC_SIZENS, IDC_SIZEWE};
        let cursor_at = |style: u32, at: (i32, i32)| {
            let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | style, (0, 0), (400, 30));
            for id in 0..2 {
                add(&ctx, &mut p, hwnd, 0, "", 0, (50, 20), 0, 0, id);
            }
            ctx.shared.borrow_mut().gui.cursor = at;
            assert_eq!(rebar_proc(&ctx, &mut p, hwnd, WM_SETCURSOR, hwnd, 1), 1);
            let handle = ctx.shared.borrow().gui.shown.cursor_handle();
            handle
        };
        let shape = |id: u32| Shape::from_id(id).unwrap().handle();
        assert_eq!(cursor_at(0, (3, 10)), shape(IDC_SIZEWE));
        assert_eq!(cursor_at(0, (7, 10)), shape(IDC_ARROW), "between the gripper and the child");
        assert_eq!(cursor_at(CCS_VERT, (10, 3)), shape(IDC_SIZENS));
    }

    /// #792, as Wine's REBAR_ForceResize: a bar sizes itself across its
    /// parent at its top, 2 pixels down without CCS_NODIVIDER; at its
    /// bottom with CCS_BOTTOM; where it is with CCS_NOMOVEY; with
    /// CCS_NOPARENTALIGN as wide as it is, where it is (2 pixels down
    /// without CCS_NODIVIDER); with CCS_NORESIZE not at all, its bands
    /// laid out in its own width. WS_BORDER adds an etched edge round it.
    #[test]
    fn a_rebar_places_itself_as_its_common_control_styles_say() {
        let placed = |style: u32| {
            let (ctx, mut p, hwnd) = recorded(style, (10, 50), (200, 30));
            add(&ctx, &mut p, hwnd, 0, "", 0, (50, 20), 0, 0, 1);
            let band = rebar_proc(&ctx, &mut p, hwnd, 0x0409, 0, 0x2_5000);
            assert_eq!(band, 1);
            (window_rect(&ctx, hwnd), crate::win32::gdi::read_rect(&mut p, 0x2_5000).unwrap().right)
        };
        assert_eq!(placed(0), (Rect::new(0, 2, 400, 26), 400), "CCS_TOP: the divider's 2 pixels above");
        assert_eq!(placed(CCS_NODIVIDER), (Rect::new(0, 0, 400, 24), 400));
        assert_eq!(placed(CCS_NODIVIDER | CCS_BOTTOM), (Rect::new(0, 276, 400, 300), 400));
        assert_eq!(placed(CCS_NODIVIDER | CCS_NOMOVEY), (Rect::new(0, 50, 400, 74), 400));
        assert_eq!(placed(CCS_NODIVIDER | CCS_NOPARENTALIGN), (Rect::new(10, 50, 210, 74), 200));
        assert_eq!(placed(CCS_NOPARENTALIGN), (Rect::new(10, 52, 210, 76), 200), "moved down by the divider");
        assert_eq!(placed(CCS_NODIVIDER | CCS_NORESIZE), (Rect::new(10, 50, 210, 80), 200), "its own size");
        assert_eq!(placed(CCS_NODIVIDER | WS_BORDER), (Rect::new(-2, -2, 402, 26), 400), "the edges outside the client");
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | WS_BORDER, (0, 0), (400, 30));
        add(&ctx, &mut p, hwnd, 0, "", 0, (50, 20), 0, 0, 1);
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(user::client_size), Some((400, 24)));
    }

    /// #792, as Wine's REBAR_Layout: RBN_HEIGHTCHANGE when the bar's
    /// height changes (its first band, a band that wraps to a new row),
    /// not when it stays.
    /// Notepad++'s toolbar is a band's child: what it asks its parent (the
    /// rebar) with WM_NOTIFY, its tooltip's TTN_GETDISPINFOW among it
    /// (#729), the rebar passes on to its own parent as it came, and
    /// gives the answer back.
    #[test]
    fn a_bands_childs_notification_goes_on_to_the_rebars_parent() {
        const TTN_GETDISPINFOW: u32 = -530i32 as u32;
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
        crate::win32::x64::write_struct(&mut p, &crate::win32::x64::NMHDR, 0x2_6000, &[0x900, 41001, TTN_GETDISPINFOW]);
        p.answers.push((TTN_GETDISPINFOW, 7));
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, WM_NOTIFY, 41001, 0x2_6000), 7, "the parent's answer");
        assert_eq!(p.seen, [(TTN_GETDISPINFOW, -1)], "told once, the structure as the child filled it");
    }

    #[test]
    fn a_rebar_tells_its_parent_when_its_height_changes() {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
        add(&ctx, &mut p, hwnd, RBBS_FIXEDSIZE, "", 0, (150, 20), 0, 0, 1);
        assert_eq!(p.codes(), [RBN_HEIGHTCHANGE]);
        add(&ctx, &mut p, hwnd, RBBS_FIXEDSIZE, "", 0, (150, 20), 0, 0, 2);
        assert_eq!(p.codes(), [RBN_HEIGHTCHANGE], "it fits beside");
        add(&ctx, &mut p, hwnd, RBBS_FIXEDSIZE, "", 0, (150, 20), 0, 0, 3);
        assert_eq!(p.codes(), [RBN_HEIGHTCHANGE, RBN_HEIGHTCHANGE], "wrapped");
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x041B, 0, 0), 48, "RB_GETBARHEIGHT");
    }

    /// #792, as Wine's REBAR_SizeToHeight: RB_SIZETORECT breaks rows from
    /// the last band back to fill a taller rectangle; an
    /// RBBS_VARIABLEHEIGHT band's child grows in cyIntegral's steps up to
    /// cyMaxChild.
    #[test]
    fn rb_sizetorect_breaks_rows_and_grows_variable_height_bands() {
        let (ctx, mut p, hwnd) = three(0, 0);
        let _ = crate::win32::gdi::write_rect(&mut p, 0x2_5000, Rect::new(0, 0, 400, 72));
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x0417, 0, 0x2_5000), 1);
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 3, "three rows");
        assert_eq!(window_rect(&ctx, hwnd).height(), 72);
        assert_eq!(p.codes(), [RBN_HEIGHTCHANGE]);
        // A variable-height band: 20, then steps of 10 up to 60.
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | RBS_VARHEIGHT, (0, 0), (400, 30));
        let child = 0x900;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
        add(&ctx, &mut p, hwnd, RBBS_VARIABLEHEIGHT, "", child, (50, 20), 0, 0, 1);
        let v = View::new(&p, &REBARBANDINFO, 0x2_1000);
        for (field, value) in [(1, RBBIM_CHILDSIZE), (9, 50), (10, 20), (14, 20), (15, 60), (16, 10)] {
            v.set(&mut p, field, value);
        }
        rebar_proc(&ctx, &mut p, hwnd, 0x040B, 0, 0x2_1000);
        assert_eq!(window_rect(&ctx, hwnd).height(), 24);
        let _ = crate::win32::gdi::write_rect(&mut p, 0x2_5000, Rect::new(0, 0, 400, 50));
        rebar_proc(&ctx, &mut p, hwnd, 0x0417, 0, 0x2_5000);
        assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| w.height), Some(40), "20 and two steps of 10");
        assert_eq!(window_rect(&ctx, hwnd).height(), 44);
        let _ = crate::win32::gdi::write_rect(&mut p, 0x2_5000, Rect::new(0, 0, 400, 200));
        rebar_proc(&ctx, &mut p, hwnd, 0x0417, 0, 0x2_5000);
        assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| w.height), Some(60), "at most cyMaxChild");
        v.set(&mut p, 1, RBBIM_CHILDSIZE);
        rebar_proc(&ctx, &mut p, hwnd, 0x041C, 0, 0x2_1000);
        assert_eq!((v.get32(&mut p, 14), v.get32(&mut p, 15), v.get32(&mut p, 16)), (60, 60, 10), "RB_GETBANDINFO's cyChild, cyMaxChild, cyIntegral");
    }

    /// #792: an RBS_AUTOSIZE bar sized (WM_SIZE) lays its bands out to
    /// fill its height and tells its parent RBN_AUTOSIZE with the
    /// rectangle it was given and the one it has.
    #[test]
    fn an_autosize_rebar_fills_its_height_when_sized() {
        let (ctx, mut p, hwnd) = three(CCS_NORESIZE | RBS_AUTOSIZE, 0);
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().height = 72;
        p.seen.clear();
        rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, (72 << 16) | 400);
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 3, "three rows");
        assert!(p.codes().contains(&RBN_AUTOSIZE), "{:?}", p.codes());
        assert_eq!(p.autosize.map(|a| (a.1, a.2)), Some((Rect::new(0, 0, 400, 72), Rect::new(0, 0, 400, 72))));
    }

    /// #792, as Wine's REBAR_CalcVertBand: a CCS_VERT bar lays its bands
    /// out top to bottom down its parent's height, as wide as their
    /// height across; a band's child centred across it below the header;
    /// RBBS_NOVERT bands hidden there. RB_GETRECT gives the layout's
    /// coordinates, swapped, as Windows.
    #[test]
    fn a_vertical_rebar_lays_its_bands_out_top_to_bottom() {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | CCS_VERT, (0, 0), (30, 300));
        let child = 0x900;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
        add(&ctx, &mut p, hwnd, 0, "", child, (50, 20), 0, 0, 1);
        add(&ctx, &mut p, hwnd, 0, "", 0, (50, 20), 0, 0, 2);
        add(&ctx, &mut p, hwnd, RBBS_NOVERT, "", 0, (50, 20), 0, 0, 3);
        assert_eq!(window_rect(&ctx, hwnd), Rect::new(0, 0, 24, 300), "down the parent's height");
        let placed: Vec<Rect> = with_rebar(&ctx, hwnd, |r| placed(r).iter().map(|p| p.rect).collect());
        assert_eq!(placed, [Rect::new(0, 0, 24, 63), Rect::new(0, 63, 24, 300)], "the RBBS_NOVERT band hidden");
        rebar_proc(&ctx, &mut p, hwnd, 0x0409, 1, 0x2_5000);
        assert_eq!(crate::win32::gdi::read_rect(&mut p, 0x2_5000), Some(Rect::new(63, 0, 300, 24)), "RB_GETRECT swapped");
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x0409, 2, 0x2_5000), 0, "hidden");
        assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.y, w.width, w.height)), Some((2, 9, 20, 63 - 9 - BORDER)));
        let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
        let first = &placed_of(&rebar)[0];
        assert_eq!(parts(&rebar, first).gripper, Some(Rect::new(2, 2, 22, 5)), "a flat gripper at its top");
        // Dragged down its column.
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (10, 66));
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (10, 116));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (10, 116));
        let moved: Vec<Rect> = with_rebar(&ctx, hwnd, |r| placed_of(r).iter().map(|p| p.rect).collect());
        assert_eq!(moved, [Rect::new(0, 0, 24, 113), Rect::new(0, 113, 24, 300)]);
    }

    fn placed_of(rebar: &Rebar) -> Vec<Placed> {
        placed(rebar)
    }

    // ── #800: RBN_CHILDSIZE, RBN_AUTOBREAK, the chevron's states, the frame ──

    fn child_window(ctx: &ApiContext, hwnd: u32, class: &str, height: i32) {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, parent: 0x800, style: 0x4000_0000, width: 10, height, visible: true, class: class.into(), ..Default::default() });
    }

    fn window_of(ctx: &ApiContext, hwnd: u32) -> (i32, i32, i32, i32) {
        ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width, w.height)).unwrap()
    }

    /// #800, as Wine's REBAR_MoveChildWindows: each layout tells the
    /// parent RBN_CHILDSIZE for every band's child, even when nothing
    /// moved: uBand, wID, the child's rectangle and the band's past its
    /// header. The child goes where the parent leaves rcChild.
    #[test]
    fn a_bands_child_goes_where_rbn_childsize_leaves_it() {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
        let child = 0x900;
        child_window(&ctx, child, "Static", 10);
        add(&ctx, &mut p, hwnd, 0, "Aa", 0, (0, 20), 150, 0, 1);
        add(&ctx, &mut p, hwnd, 0, "", child, (50, 20), 0, 0, 7);
        let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
        let band = &placed(&rebar)[1];
        let c = parts(&rebar, band).child;
        let past = Rect::new(band.rect.left + band.header.width, band.rect.top, band.rect.right, band.rect.bottom);
        assert!(band.header.width > 0);
        assert_eq!(p.child_sizes.last(), Some(&(1, 7, c, past)));
        assert_eq!(window_of(&ctx, child), (c.left, c.top, c.width(), c.height()));
        let sent = p.child_sizes.len();
        rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
        assert_eq!(p.child_sizes.len(), sent + 1, "again though nothing moved");
        p.child_rect = Some(Rect::new(200, 4, 300, 18));
        rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
        assert_eq!(window_of(&ctx, child), (200, 4, 100, 14), "the parent's rectangle");
        // A bar without children tells nothing.
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
        add(&ctx, &mut p, hwnd, 0, "Aa", 0, (0, 20), 150, 0, 1);
        assert!(p.child_sizes.is_empty());
        // A CCS_VERT bar's band past its header is below it.
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | CCS_VERT, (0, 0), (30, 300));
        child_window(&ctx, child, "Static", 10);
        add(&ctx, &mut p, hwnd, 0, "Aa", child, (20, 50), 0, 0, 3);
        let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
        let band = &placed(&rebar)[0];
        let (_, _, _, rect) = p.child_sizes.last().copied().unwrap();
        assert_eq!(rect, Rect::new(band.rect.left, band.rect.top + band.header.width, band.rect.right, band.rect.bottom));
    }

    /// #800, as Wine's REBAR_MoveChildWindows: a combo box (or
    /// ComboBoxEx) in a band keeps its own height, centred in the child's
    /// rectangle.
    #[test]
    fn a_combo_box_in_a_band_keeps_its_height_centred() {
        for class in ["ComboBox", "ComboBoxEx32"] {
            let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
            let child = 0x900;
            child_window(&ctx, child, class, 21);
            add(&ctx, &mut p, hwnd, 0, "", child, (100, 40), 0, 0, 1);
            let (_, _, c, _) = p.child_sizes.last().copied().unwrap();
            assert_eq!(c.height(), 40);
            assert_eq!(window_of(&ctx, child), (c.left, (c.top + c.bottom - 21) / 2, c.width(), 21), "{class}");
        }
    }

    /// #800: RBN_AUTOBREAK (comctl32 6) before a break appears because a
    /// band does not fit: uBand, wID, the message that laid the bar out,
    /// the band's style, fAutoBreak TRUE. Not again while the break
    /// stays, nor for RBBS_BREAK; again when it comes back. Cleared by
    /// the parent, the band stays in its row.
    #[test]
    fn a_break_that_appears_is_told_with_rbn_autobreak() {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
        add(&ctx, &mut p, hwnd, 0, "", 0, (200, 20), 0, 0, 1);
        add(&ctx, &mut p, hwnd, 0, "", 0, (250, 20), 0, 0, 2);
        assert_eq!(p.breaks, [(1, 2, 0x040A, RBBS_CHILDEDGE, 1)], "RB_INSERTBANDW broke the row");
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 2);
        rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
        assert_eq!(p.breaks.len(), 1, "the break is there already");
        // Wide enough: one row; narrow again: the break comes back.
        ctx.shared.borrow_mut().gui.window_mut(0x800).unwrap().width = 600;
        rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 1);
        ctx.shared.borrow_mut().gui.window_mut(0x800).unwrap().width = 400;
        rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
        assert_eq!(p.breaks.last(), Some(&(1, 2, user::WM_SIZE, RBBS_CHILDEDGE, 1)));
        // Refused: the third band stays in the second row, shrunk.
        p.refuse = vec![3];
        add(&ctx, &mut p, hwnd, 0, "", 0, (200, 20), 0, 0, 3);
        assert_eq!(p.breaks.last(), Some(&(2, 3, 0x040A, RBBS_CHILDEDGE, 1)));
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 2);
        assert_eq!(with_rebar(&ctx, hwnd, |r| (r.bands[1].row, r.bands[2].row)), (1, 1));
        // RBBS_BREAK's row is the program's: nothing asked.
        let asked = p.breaks.len();
        add(&ctx, &mut p, hwnd, RBBS_BREAK, "", 0, (20, 20), 0, 0, 4);
        assert_eq!(p.breaks.len(), asked + 1, "only the third band, refused again");
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 3);
    }

    /// #800, as Wine's REBAR_MouseMove, REBAR_MouseLeave and
    /// REBAR_PushChevron: the chevron under the pointer is hot and the bar
    /// watches for the pointer leaving; elsewhere, or once it left, none
    /// is. Pressed, it is drawn pushed while RBN_CHEVRONPUSHED is handled
    /// and not after.
    #[test]
    fn a_chevron_is_hot_under_the_pointer_and_pushed_while_handled() {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
        let child = 0x900;
        child_window(&ctx, child, "Static", 10);
        add(&ctx, &mut p, hwnd, 0, "Aa", 0, (0, 20), 300, 0, 1);
        add(&ctx, &mut p, hwnd, RBBS_USECHEVRON, "", child, (50, 20), 0, 300, 2);
        let hot = |ctx: &ApiContext| with_rebar(ctx, hwnd, |r| r.chevron_hot);
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (392, 12));
        assert_eq!(hot(&ctx), Some(1));
        assert_eq!(ctx.shared.borrow().gui.mouse_leave, hwnd, "WM_MOUSELEAVE wanted");
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (350, 12));
        assert_eq!(hot(&ctx), None, "over the child");
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (392, 12));
        rebar_proc(&ctx, &mut p, hwnd, WM_MOUSELEAVE, 0, 0);
        assert_eq!(hot(&ctx), None, "the pointer left");
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (392, 12));
        assert_eq!(p.seen.last(), Some(&(RBN_CHEVRONPUSHED, 1)));
        assert_eq!(p.pushed, Some(Some(1)), "pushed while the parent handles it");
        assert_eq!(with_rebar(&ctx, hwnd, |r| r.chevron_pushed), None, "and not after");
        // RB_PUSHCHEVRON too.
        p.pushed = None;
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x042B, 1, 0), 1);
        assert_eq!(p.pushed, Some(Some(1)));
    }

    /// #800, as Wine's REBAR_DrawChevron: unthemed, the arrow alone;
    /// hot, on a raised edge (highlight above and left, shadow below and
    /// right); pushed, on a sunken one and a pixel down and right. Themed,
    /// the theme's RP_CHEVRON in its state.
    #[test]
    fn a_chevron_is_drawn_in_its_state() {
        use crate::win32::gfx::Region;
        let back = 0x12_3456;
        let draw = |state: i32, themed: bool| {
            let (w, h) = (10, 24);
            let mut surface = Surface::new(w, h, 32);
            surface.pixels = vec![back; (w * h) as usize];
            let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None };
            draw_chevron(&mut p, Rect::new(0, 0, 10, 20), state, themed);
            surface.pixels.iter().map(|p| p & 0xFF_FFFF).collect::<Vec<u32>>()
        };
        let at = |px: &[u32], x: usize, y: usize| px[y * 10 + x];
        let (frame, face) = (sys_color(COLOR_WINDOWFRAME) & 0xFF_FFFF, sys_color(COLOR_BTNFACE) & 0xFF_FFFF);
        let (shadow, light) = (sys_color(COLOR_BTNSHADOW) & 0xFF_FFFF, sys_color(COLOR_BTNHIGHLIGHT) & 0xFF_FFFF);
        let normal = draw(1, false);
        assert_eq!([at(&normal, 0, 0), at(&normal, 2, 10), at(&normal, 6, 10), at(&normal, 4, 12)], [back, frame, frame, frame]);
        let hot = draw(2, false);
        assert_eq!([at(&hot, 0, 0), at(&hot, 9, 19), at(&hot, 1, 1), at(&hot, 2, 10)], [light, shadow, face, frame]);
        let pushed = draw(3, false);
        assert_eq!([at(&pushed, 0, 0), at(&pushed, 9, 19), at(&pushed, 2, 10), at(&pushed, 3, 11), at(&pushed, 5, 13)], [shadow, light, face, frame, frame]);
        let themed: Vec<u32> = (1..=3).map(|state| at(&draw(state, true), 5, 3)).collect();
        assert_eq!(themed[0], back, "normal: the arrow only");
        assert!(themed[1] != back && themed[2] != back && themed[1] != themed[2], "hot and pressed faces: {themed:x?}");
    }

    /// #800, as Wine's REBAR_NCPaint: WS_BORDER's etched frame; without
    /// it a themed bar's top edge (DrawThemeEdge BF_TOP); an unthemed bar
    /// draws nothing, CCS_NODIVIDER or not (its divider's 2 pixels are
    /// above its window).
    #[test]
    fn a_rebars_frame_is_its_border_or_its_themed_top_edge() {
        let (shadow, light) = (sys_color(COLOR_BTNSHADOW), sys_color(COLOR_BTNHIGHLIGHT));
        let border = frame(WS_BORDER, true, (100, 30));
        assert!(border.contains(&(Rect::new(0, 0, 99, 1), shadow)) && border.contains(&(Rect::new(0, 29, 100, 30), light)), "{border:?}");
        assert_eq!(frame(0, true, (100, 30)), [(Rect::new(0, 0, 100, 1), crate::win32::uxtheme::look::LINE)]);
        assert!(frame(0, false, (100, 30)).is_empty() && frame(CCS_NODIVIDER, false, (100, 30)).is_empty());
    }
}
