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
    ttfont::FaceLine,
    user,
    x64::{Layout, View, F},
    ApiContext, GuestMemory,
};

mod paint;
mod layout;
mod bandinfo;
mod notify;
mod drag;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod messages_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod paint_tests;
#[cfg(test)]
mod drag_tests;
use self::{paint::*, layout::*, bandinfo::*, notify::*, drag::*};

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
    /// RBBIM_LPARAM, pointer-sized: a 64-bit program's whole (#2082).
    lparam: u64,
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
    // WM_NOTIFYFORMAT, CCM_SETUNICODEFORMAT, CCM_GETUNICODEFORMAT (#2240).
    if let Some(answer) = crate::win32::controls::format_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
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
    use crate::win32::GuestMemoryAt;
    // The structure lParam points at whole, as the program's SendMessage
    // gives it: a 64-bit program's may be above 4 GiB (#2082). OTW's own
    // are below.
    let whole = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    match msg {
        // RB_INSERTBANDA/W (index, info)
        0x0401 | 0x040A => {
            let mut band = with_rebar(ctx, hwnd, |r| r.new_band());
            apply(memory, &mut band, whole, msg == 0x040A);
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
            apply(memory, &mut band, whole, msg == 0x040B);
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
                fill(memory, &band, whole, msg == 0x041C);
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
                let _ = crate::win32::gdi::write_rect_at(memory, whole, rect);
                1
            }
            None => 0,
        },
        // RB_HITTEST (RBHITTESTINFO*: pt, flags, iBand): the band.
        0x0408 => {
            if whole == 0 {
                return u32::MAX;
            }
            let at = (memory.read_u32_at(whole).unwrap_or(0) as i32, memory.read_u32_at(whole + 4).unwrap_or(0) as i32);
            let (flags, band) = hit_at(ctx, hwnd, at);
            let band = band.map_or(u32::MAX, |b| b as u32);
            let _ = memory.write_u32_at(whole + 8, flags);
            let _ = memory.write_u32_at(whole + 12, band);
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
            let Some(rect) = (whole != 0).then(|| crate::win32::gdi::read_rect_at(memory, whole)).flatten() else { return 0 };
            let height = if with_rebar(ctx, hwnd, |r| r.vertical()) { rect.width() } else { rect.height() };
            if with_rebar(ctx, hwnd, |r| size_to_height(r, height)) {
                layout(ctx, memory, hwnd);
            }
            1
        }
        // RB_PUSHCHEVRON (index, lParamNM).
        0x042B => u32::from(push_chevron(ctx, memory, hwnd, wparam as usize, whole)),
        // RB_SETBARINFO (REBARINFO*: cbSize, fMask, himl): the image list
        // the bands' RBBIM_IMAGE index; RB_GETBARINFO.
        0x0404 => {
            let mask = memory.read_u32_at(whole + 4).unwrap_or(0);
            if mask & RBIM_IMAGELIST != 0 {
                let list = memory.read_ptr_at(whole + 8).unwrap_or(0) as u32;
                let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| (l.width, l.height)).unwrap_or((0, 0));
                with_rebar(ctx, hwnd, |r| (r.image_list, r.image_size) = (list, size));
                layout(ctx, memory, hwnd);
            }
            1
        }
        0x0403 => {
            if memory.read_u32_at(whole + 4).unwrap_or(0) & RBIM_IMAGELIST != 0 {
                let list = with_rebar(ctx, hwnd, |r| r.image_list);
                let _ = memory.write_ptr_at(whole + 8, list as u64);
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
            crate::win32::controls::set_format_target(ctx, hwnd, wparam);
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
            let _ = crate::win32::gdi::write_rect_at(memory, whole, borders);
            1
        }
        0x0400..=0x04FF => 0,
        // WM_CREATE: the labels' font is the bars' own, Segoe UI 9, which
        // WM_GETFONT answers (#985, `commctrl::give_bar_font`).
        // The parent says which notifications it wants (#2240).
        0x0001 => {
            crate::win32::controls::ask_format(ctx, memory, hwnd);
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
        // rebar's parent (RB_SETPARENT's window), W notifications turned
        // into A when the rebar's format is ANSI (#2569).
        user::WM_COMMAND => {
            let (parent, _) = notify_target(ctx, hwnd);
            if parent != 0 { user::send(ctx, memory, parent, msg, wparam, lparam) } else { 0 }
        }
        WM_NOTIFY => {
            let (parent, _) = notify_target(ctx, hwnd);
            crate::win32::forward_notify::forward_notify(ctx, memory, hwnd, parent, wparam, lparam)
        }
        // WM_SETREDRAW is the rebar's own: its WS_VISIBLE stays, where
        // DefWindowProc's takes it (#2303, vis2303.c `controls`).
        user::WM_SETREDRAW => 0,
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
