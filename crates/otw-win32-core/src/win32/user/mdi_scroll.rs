//! An MDICLIENT's scroll bars (#1555): an MDICLIENT made with WS_HSCROLL
//! or WS_VSCROLL shows them while its children lie outside its client
//! area, and scrolling moves the children.
//!
//! What each part does is Windows' (Server 2022 and 2025, windows-oracle
//! runs 51663057236 and 51664265452 of scripts/windows-oracle/mdi1557.c,
//! rounds s and x, kept as testdata/mdi1557s-windows.txt and
//! mdi1557x-windows.txt and replayed by `mdi_scroll_tests`):
//!
//! - Made with either style, the MDICLIENT is scrollable in both ways;
//!   the styles are taken off at once (no bar shows until it is needed).
//!   Made with neither, it never scrolls and nothing is recalculated.
//! - A child moved or sized (its WM_WINDOWPOSCHANGED with a move, a size
//!   or a show), made or destroyed, and the MDICLIENT sized, post
//!   WM_MDICALCCHILDSCROLL (0x003F) to the MDICLIENT, once until it is
//!   taken; the bars change only then. Hiding a child posts nothing.
//!   Tile and cascade hide both bars first (their values kept) and post
//!   nothing; icon arrange sends it (wParam 1) once the icons are placed,
//!   at the client area's bottom with the horizontal bar's room.
//! - The calculation, in units of 8 pixels: the area is the union of the
//!   client area and the visible children's window rectangles (icons
//!   too). A bar's range runs from the area's left (top) edge, floored,
//!   or 0, to the children's right (bottom) edge rounded up, or the page
//!   less one; the page is the client area's width (height) rounded up;
//!   the position is 0. A bar is needed when a child lies past the client
//!   area by a pixel (an icon on the bottom edge needs none, though its
//!   range is a unit longer than the page). A bar about to be shown takes its room from the other's page
//!   (when the MDICLIENT was made with that bar's style); one about to go
//!   gives none back. Neither needed: both hidden and their values
//!   cleared. A maximized child: both hidden.
//! - WM_HSCROLL and WM_VSCROLL: a line is 3 units, a page the page less
//!   one, SB_THUMBPOSITION goes to its (signed) position, SB_TOP to the
//!   range's start, SB_BOTTOM to its end less the page; the position
//!   stays in the range less the page. The children move by 8 pixels a
//!   unit and get WM_MOVE (as ScrollWindowEx with SW_SCROLLCHILDREN);
//!   nothing is recalculated. SB_THUMBTRACK and SB_ENDSCROLL do nothing.
//!   ScrollChildren(client, WM_HSCROLL or WM_VSCROLL, wParam, lParam) is
//!   the same. Without scroll information (no bar needed) nothing moves:
//!   Server 2022 moves the children then by values it never set.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub const WM_MDICALCCHILDSCROLL: u32 = 0x003F;
/// Pixels a scroll unit.
pub const UNIT: i32 = 8;
/// Units a line.
const LINE: i32 = 3;
const SWP_NOSIZE: u32 = 0x1;
const SWP_NOMOVE: u32 = 0x2;
const SWP_SHOWWINDOW: u32 = 0x40;

/// The process's scrollable MDICLIENT windows.
#[derive(Default)]
pub struct MdiScroll {
    clients: Vec<Bars>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Bars {
    hwnd: u32,
    /// The bars it was made with (WS_HSCROLL, WS_VSCROLL).
    made: u32,
    /// A WM_MDICALCCHILDSCROLL is posted and not yet taken.
    pending: bool,
    /// Nothing is posted (a calculation, tile or cascade under way).
    quiet: u32,
}

fn bars(ctx: &ApiContext, client: u32) -> Option<Bars> {
    ctx.shared.borrow().ext.find::<MdiScroll>()?.clients.iter().find(|b| b.hwnd == client).copied()
}

fn update(ctx: &ApiContext, client: u32, f: impl FnOnce(&mut Bars)) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(b) = shared.ext.get_mut::<MdiScroll>().clients.iter_mut().find(|b| b.hwnd == client) {
        f(b);
    }
}

/// The MDICLIENT `client` is made (its WM_CREATE): it remembers its
/// scroll styles and loses them.
pub(super) fn created(ctx: &ApiContext, client: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let made = shared.gui.window(client).map_or(0, |w| w.style & (WS_HSCROLL | WS_VSCROLL));
    if let Some(w) = shared.gui.window_mut(client) {
        w.style &= !(WS_HSCROLL | WS_VSCROLL);
        w.clear_scroll_info();
    }
    let state = shared.ext.get_mut::<MdiScroll>();
    state.clients.retain(|b| b.hwnd != client);
    if made != 0 {
        state.clients.push(Bars { hwnd: client, made, ..Default::default() });
    }
}

/// The MDICLIENT is gone.
pub(super) fn forget(ctx: &ApiContext, client: u32) {
    if let Some(state) = ctx.shared.borrow_mut().ext.find_mut::<MdiScroll>() {
        state.clients.retain(|b| b.hwnd != client);
    }
}

/// Something moved: a calculation is posted, unless one is or the
/// MDICLIENT does not scroll.
pub(super) fn post_calc(ctx: &ApiContext, client: u32) {
    let Some(b) = bars(ctx, client) else { return };
    if b.pending || b.quiet > 0 {
        return;
    }
    update(ctx, client, |b| b.pending = true);
    post(ctx, client, WM_MDICALCCHILDSCROLL, 0, 0);
}

/// A child's WM_WINDOWPOSCHANGED with `flags`: moved, sized or shown.
pub(super) fn child_placed(ctx: &ApiContext, client: u32, flags: u32) {
    if flags & (SWP_NOSIZE | SWP_NOMOVE) != (SWP_NOSIZE | SWP_NOMOVE) || flags & SWP_SHOWWINDOW != 0 {
        post_calc(ctx, client);
    }
}

/// Run `f` posting nothing (tile and cascade).
pub(super) fn quietly<R>(ctx: &ApiContext, client: u32, f: impl FnOnce() -> R) -> R {
    update(ctx, client, |b| b.quiet += 1);
    let result = f();
    update(ctx, client, |b| b.quiet -= 1);
    result
}

/// Tile and cascade: both bars hidden, their values kept.
pub(super) fn hide(ctx: &ApiContext, memory: &mut dyn GuestMemory, client: u32) {
    if bars(ctx, client).is_some() {
        show_scroll_bar(ctx, memory, client, 0, false);
        show_scroll_bar(ctx, memory, client, 1, false);
    }
}

/// One bar's values, in units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    pub min: i32,
    pub max: i32,
    pub page: i32,
    /// A child is past the client area's edge (by a pixel: in units the
    /// range can be longer than the page with none, an icon at the bottom
    /// edge, mdi1557 round x).
    pub over: bool,
}

impl Range {
    /// A bar is needed: a child is outside the client area.
    pub fn needed(&self) -> bool {
        self.over
    }
}

/// One axis: the children's edges `spans` (left and right, or top and
/// bottom) in a client area `size` pixels long.
fn axis(spans: impl Iterator<Item = (i32, i32)>, size: i32) -> Range {
    let page = size.div_ceil_signed(UNIT);
    let (mut min, mut max, mut over) = (0, page - 1, false);
    for (low, high) in spans {
        min = min.min(low.div_euclid(UNIT));
        max = max.max(high.div_ceil_signed(UNIT));
        over |= low < 0 || high > size;
    }
    Range { min, max, page, over }
}

trait DivCeil {
    fn div_ceil_signed(self, by: i32) -> i32;
}

impl DivCeil for i32 {
    fn div_ceil_signed(self, by: i32) -> i32 {
        -((-self).div_euclid(by))
    }
}

/// The bars' values for children `rects` (window rectangles in the
/// client area's coordinates) in a client area `width` x `height`.
pub fn ranges(rects: &[Rect], width: i32, height: i32) -> (Range, Range) {
    (axis(rects.iter().map(|r| (r.left, r.right)), width), axis(rects.iter().map(|r| (r.top, r.bottom)), height))
}

/// What the calculation gives: the bars' values and which are needed,
/// for a client area `size` that shows the bars `shown` (horizontal,
/// vertical), of an MDICLIENT made with `made`, bars `bar` thick.
pub fn layout(rects: &[Rect], size: (i32, i32), shown: (bool, bool), made: u32, bar: (i32, i32)) -> (Range, Range) {
    let (mut width, mut height) = size;
    let (mut narrowed, mut lowered) = (false, false);
    loop {
        let (h, v) = ranges(rects, width, height);
        let mut again = false;
        if v.needed() && !shown.1 && made & WS_VSCROLL != 0 && !narrowed {
            width -= bar.0;
            narrowed = true;
            again = true;
        }
        if h.needed() && !shown.0 && made & WS_HSCROLL != 0 && !lowered {
            height -= bar.1;
            lowered = true;
            again = true;
        }
        if !again {
            return (h, v);
        }
    }
}

/// WM_MDICALCCHILDSCROLL (and icon arrange): the bars as the children
/// say.
pub fn calc(ctx: &ApiContext, memory: &mut dyn GuestMemory, client: u32) {
    let Some(b) = bars(ctx, client) else { return };
    update(ctx, client, |b| b.pending = false);
    let (rects, maximized, size, shown) = {
        let shared = ctx.shared.borrow();
        let Some(w) = shared.gui.window(client) else { return };
        let kids: Vec<&GuestWindow> = shared.gui.windows.iter().filter(|k| k.parent == client && k.style & WS_CHILD != 0 && k.ex_style & super::mdi::WS_EX_MDICHILD != 0 && k.visible).collect();
        let rects: Vec<Rect> = kids.iter().map(|k| Rect::sized(k.x, k.y, k.width, k.height)).collect();
        (rects, kids.iter().any(|k| k.maximized), client_size(w), (w.style & WS_HSCROLL != 0, w.style & WS_VSCROLL != 0))
    };
    let thickness = bar_width(ctx, client);
    let (h, v) = layout(&rects, size, shown, b.made, (thickness, thickness));
    let (need_h, need_v) = (!maximized && h.needed(), !maximized && v.needed());
    update(ctx, client, |b| b.quiet += 1);
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(client) {
        if !need_h && !need_v {
            w.clear_scroll_info();
        } else {
            w.scroll[0] = (h.min, h.max, 0, h.page as u32);
            w.scroll[1] = (v.min, v.max, 0, v.page as u32);
            w.scroll_info = true;
        }
        w.nc_dirty = true;
    }
    show_scroll_bar(ctx, memory, client, 0, need_h);
    show_scroll_bar(ctx, memory, client, 1, need_v);
    update(ctx, client, |b| b.quiet -= 1);
}

/// Where a scroll code `wparam` takes a bar at `pos` with `range`.
pub fn scrolled(range: Range, pos: i32, wparam: u32) -> Option<i32> {
    let last = range.max - (range.page - 1).max(0);
    let to = match wparam & 0xFFFF {
        0 => pos - LINE,
        1 => pos + LINE,
        2 => pos - (range.page - 1),
        3 => pos + (range.page - 1),
        4 => (wparam >> 16) as u16 as i16 as i32,
        6 => range.min,
        7 => last,
        _ => return None,
    };
    Some(to.clamp(range.min, last.max(range.min)))
}

/// WM_HSCROLL (`vertical` false) or WM_VSCROLL of the MDICLIENT, and
/// ScrollChildren: the bar's position moved, the children with it.
pub fn scroll(ctx: &ApiContext, memory: &mut dyn GuestMemory, client: u32, vertical: bool, wparam: u32) -> u32 {
    let index = vertical as usize;
    let Some((min, max, pos, page)) = ctx.shared.borrow().gui.window(client).filter(|w| w.scroll_info).map(|w| w.scroll[index]) else { return 0 };
    // (No scroll information: nothing. Server 2022 moves the children
    // then by values it never set, 360726492 pixels for SB_TOP, and 2025
    // otherwise: mdi1557 round s "no bars".)
    if min == 0 && max == 0 && page == 0 {
        return 0;
    }
    let Some(to) = scrolled(Range { min, max, page: page as i32, over: true }, pos, wparam) else { return 0 };
    if to == pos {
        return 0;
    }
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(client) {
        w.scroll[index].2 = to;
        w.nc_dirty = true;
    }
    let by = (pos - to) * UNIT;
    let (dx, dy) = if vertical { (0, by) } else { (by, 0) };
    super::scroll::scroll_window(ctx, client, dx, dy, None);
    // (Each child is told it moved: WM_MOVE with its client area's place.)
    let moved: Vec<(u32, i32, i32)> = {
        let shared = ctx.shared.borrow();
        children(&shared.gui, client)
            .into_iter()
            .filter_map(|c| shared.gui.window(c).map(|w| (c, w, nc_insets(w))))
            .map(|(c, w, (l, t, _, _))| (c, w.x + l, w.y + t))
            .collect()
    };
    for (child, x, y) in moved {
        send(ctx, memory, child, WM_MOVE, 0, make_long(x, y));
    }
    0
}

/// ScrollChildren(hwnd, msg, wParam, lParam).
pub fn scroll_children(ctx: &ApiContext, memory: &mut dyn GuestMemory, client: u32, msg: u32, wparam: u32) {
    if matches!(msg, WM_HSCROLL | WM_VSCROLL) {
        scroll(ctx, memory, client, msg == WM_VSCROLL, wparam);
    }
}
