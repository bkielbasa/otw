//! The layout (Wine's REBAR_Layout): bands' headers, rows, widths and heights, their children moved, the bar sized.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What a band's header holds (Wine's REBAR_ValidateBand): a gripper
/// unless RBBS_NOGRIPPER when it can be moved (more than one band that
/// is not RBBS_FIXEDSIZE) or RBBS_GRIPPERALWAYS; its image; its label
/// unless RBBS_HIDETITLE. The child starts after it. In a CCS_VERT bar
/// the header runs down the band: the image's and the label's heights
/// count, and RBS_VERTICALGRIPPER's gripper is 16 pixels tall.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Header {
    pub(super) gripper: bool,
    pub(super) image: bool,
    pub(super) text: bool,
    /// cxHeader.
    pub(super) width: i32,
    /// The height the header needs (across the band).
    pub(super) height: i32,
}

pub(super) fn header(rebar: &Rebar, band: &Band) -> Header {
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
pub(super) struct Placed {
    pub(super) index: usize,
    pub(super) rect: Rect,
    pub(super) header: Header,
    pub(super) row: usize,
}

/// The space between bands and rows: 2 pixels with RBS_BANDBORDERS.
pub(super) fn sep_width(rebar: &Rebar) -> i32 {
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
pub(super) fn shrink_rtl(rebar: &mut Rebar, bands: &[usize], mut amount: i32, enforce: bool) -> i32 {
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
pub(super) fn shrink_ltr(rebar: &mut Rebar, bands: &[usize], mut amount: i32, enforce: bool) -> i32 {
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
pub(super) fn set_row_x(rebar: &mut Rebar, row: &[usize]) {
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
pub(super) fn relayout(rebar: &mut Rebar, width: i32) -> i32 {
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
pub(super) fn placed(rebar: &Rebar) -> Vec<Placed> {
    rebar.visible().into_iter().map(|i| {
        let band = &rebar.bands[i];
        Placed { index: i, rect: rebar.to_window(band.rect), header: band.measured, row: band.row }
    }).collect()
}

/// The visible bands laid out afresh in a bar `width` wide.
#[cfg(test)]
pub(super) fn place(rebar: &Rebar, width: i32) -> Vec<Placed> {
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
pub(super) fn separators(rebar: &Rebar, placed: &[Placed], width: i32, themed: bool) -> Vec<(Rect, Rgb)> {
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
pub(super) struct Parts {
    pub(super) gripper: Option<Rect>,
    pub(super) image: Rect,
    pub(super) text: Rect,
    pub(super) child: Rect,
    pub(super) chevron: Option<Rect>,
}

pub(super) fn parts(rebar: &Rebar, placed: &Placed) -> Parts {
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
pub(super) fn move_children(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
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
pub(super) fn layout(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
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
        v.set_wide(memory, 6, band.lparam);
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
pub(super) fn size_to_height(rebar: &mut Rebar, height: i32) -> bool {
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
pub(super) fn auto_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, needs_layout: bool) {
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
