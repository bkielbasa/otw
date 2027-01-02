//! The LISTBOX class.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

// ── List box ─────────────────────────────────────────────────────────────

pub(super) const LB_ITEM_HEIGHT: i32 = 14;
pub(super) const LBS_OWNERDRAWFIXED: u32 = 0x10;
pub(super) const LBS_OWNERDRAWVARIABLE: u32 = 0x20;
const LBS_MULTICOLUMN: u32 = 0x0200;
pub(super) const LBS_DISABLENOSCROLL: u32 = 0x1000;
pub(super) const LBS_NODATA: u32 = 0x2000;
/// What LB_SETCOUNT sets for a list that is not one without data (#1943).
const ERROR_SETCOUNT_ON_BAD_LB: u32 = 1433;
pub(super) const ODT_LISTBOX: u32 = 2;
pub(super) const ODT_COMBOBOX: u32 = 3;
pub(super) const ODA_DRAWENTIRE: u32 = 1;
const ODA_FOCUS: u32 = 4;
pub(super) const ODS_SELECTED: u32 = 0x1;
pub(super) const ODS_FOCUS: u32 = 0x10;

/// A list box's item height: what LB_SETITEMHEIGHT gave, else the font's
/// (a list box with no font is in the System font, 16 pixels, #549).
fn lb_item_height(window: &crate::win32::GuestWindow) -> i32 {
    if window.control.item_height > 0 {
        window.control.item_height
    } else if window.font == 0 {
        LB_ITEM_HEIGHT.max(gfx::system_face().height)
    } else {
        LB_ITEM_HEIGHT
    }
}

/// Whether a list box's items each have their own height
/// (LBS_OWNERDRAWVARIABLE, #997).
fn lb_variable(window: &crate::win32::GuestWindow) -> bool {
    window.style & LBS_OWNERDRAWVARIABLE != 0
}

/// The height of a list box's item `index`: its own in a variable
/// owner-drawn list (#997), else the list's.
fn lb_row_height(window: &crate::win32::GuestWindow, index: i32) -> i32 {
    let own = if lb_variable(window) && index >= 0 { window.control.row_heights.get(index as usize).copied().unwrap_or(0) } else { 0 };
    if own > 0 { own } else { lb_item_height(window) }
}

/// Where item `index`'s row starts in a list box's client area: under
/// the rows from its top item (above them for an item above it,
/// negative). Windows (#997, user940.c `994`, run 50504955567): a
/// variable list's rows 10, 16, 16, 22 and 28 high are at 0, 10, 26, 42
/// and 64; scrolled to item 3, item 1 is at -32.
fn lb_row_top(window: &crate::win32::GuestWindow, index: i32) -> i32 {
    let top = window.control.top;
    if !lb_variable(window) {
        return (index - top) * lb_item_height(window);
    }
    if index >= top {
        (top..index).map(|i| lb_row_height(window, i)).sum()
    } else {
        -(index..top).map(|i| lb_row_height(window, i)).sum::<i32>()
    }
}

/// How many rows a list box shows whole from its top item (at least
/// one).
pub(super) fn lb_rows_shown(window: &crate::win32::GuestWindow) -> i32 {
    let (_, ch) = client_size(window);
    if !lb_variable(window) {
        return (ch / lb_item_height(window).max(1)).max(1);
    }
    let mut bottom = 0;
    let mut rows = 0;
    for index in window.control.top.max(0)..window.control.items.len() as i32 {
        bottom += lb_row_height(window, index);
        if bottom > ch {
            break;
        }
        rows += 1;
    }
    rows.max(1)
}

/// The top item a list box may scroll to and still be full: the count
/// less the rows that fit, a variable list's first item from which the
/// rest fit (#997: items 3 and 4, 22 and 28 high, fill a list 50 high).
fn lb_last_top(window: &crate::win32::GuestWindow) -> i32 {
    let count = window.control.items.len() as i32;
    let (_, ch) = client_size(window);
    if !lb_variable(window) {
        return (count - (ch / lb_item_height(window)).max(1)).max(0);
    }
    let mut room = ch;
    let mut first = count;
    while first > 0 && room - lb_row_height(window, first - 1) >= 0 {
        room -= lb_row_height(window, first - 1);
        first -= 1;
    }
    first.min(count - 1).max(0)
}

/// A variable list's item `index` added `height` high (none: the
/// list's), its later rows moved down a place.
pub(super) fn lb_insert_row(window: &mut crate::win32::GuestWindow, index: usize, height: i32) {
    if !lb_variable(window) {
        return;
    }
    let heights = &mut window.control.row_heights;
    if heights.len() < index {
        heights.resize(index, 0);
    }
    heights.insert(index, height);
}

/// LB_ITEMFROMPOINT's item under `y` of the client area (-1: under the
/// last item, 0 above the first): Windows' walk down the rows from the
/// top item, a variable list's by each row's height.
pub(super) fn lb_item_from_point(window: &crate::win32::GuestWindow, y: i32) -> i32 {
    let count = window.control.items.len() as i32;
    if count == 0 {
        return -1;
    }
    let mut index = window.control.top;
    if lb_variable(window) {
        let mut pos = 0;
        if y >= 0 {
            while index < count {
                pos += lb_row_height(window, index);
                if pos > y {
                    break;
                }
                index += 1;
            }
        } else {
            while index > 0 {
                index -= 1;
                pos -= lb_row_height(window, index);
                if pos <= y {
                    break;
                }
            }
        }
    } else {
        index += y.div_euclid(lb_item_height(window).max(1));
    }
    if index < 0 {
        0
    } else if index >= count {
        -1
    } else {
        index
    }
}

/// WM_MEASUREITEM for a variable owner-drawn list's new item `index`:
/// the list's parent is asked (ODT_LISTBOX, the list's id), a combo
/// box's list's the combo's parent (ODT_COMBOBOX, the combo's id, its
/// width), with the height of the font's row whatever the others were
/// given (#997, run 50504955567); the height it leaves.
fn lb_measure(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: i32, data: u64) -> i32 {
    let Some((combo, parent, id, width, height)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.control.combo_of, w.parent, w.id, client_size(w).0, lb_item_height(w))) else { return 0 };
    if combo != 0 {
        let font_row = combo_font_row_height(ctx, combo);
        return combo_measure(ctx, memory, combo, index, font_row, data);
    }
    let at = user::scratch(ctx, 32);
    if at == 0 || parent == 0 {
        user::free_scratch(ctx, at);
        return height;
    }
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MEASUREITEMSTRUCT, at);
    for (field, value) in [ODT_LISTBOX, id, index as u32, width as u32, height as u32].into_iter().enumerate() {
        view.set(memory, field, value);
    }
    // (itemData pointer-sized, whole, #2082.)
    view.set_wide(memory, 5, data);
    send(ctx, memory, parent, WM_MEASUREITEM, id, at);
    let answered = view.get32(memory, 4) as i32;
    user::free_scratch(ctx, at);
    answered
}

/// An LBS_OWNERDRAWFIXED list box (not a combo box's list) asks its
/// parent how high its rows are as it is made, and keeps the answer
/// whatever font it is given after. Windows Server 2022 and 2025 (#985;
/// `scripts/windows-oracle/bars985.c`, run 50504366329): WM_MEASUREITEM
/// with wParam the id, CtlType ODT_LISTBOX, CtlID the id, itemID 0 (2022
/// leaves something else there), itemWidth 0, itemHeight the row's
/// height it would have (16, the System font's) and itemData 0, before
/// CreateWindowEx returns; an answer of 18 puts item 1 at 18..36, one
/// left alone keeps 16. (An LBS_OWNERDRAWVARIABLE one asks of each item
/// as it is added instead: not done here.)
fn list_measure_rows(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some((parent, id, height)) = ctx.shared.borrow().gui.window(hwnd).filter(|w| w.style & (LBS_OWNERDRAWFIXED | LBS_OWNERDRAWVARIABLE) == LBS_OWNERDRAWFIXED && w.style & LBS_COMBOBOX == 0 && w.control.combo_of == 0).map(|w| (w.parent, w.id, lb_item_height(w))) else {
        return;
    };
    let at = user::scratch(ctx, 32);
    if at == 0 || parent == 0 {
        user::free_scratch(ctx, at);
        return;
    }
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MEASUREITEMSTRUCT, at);
    for (index, value) in [ODT_LISTBOX, id, 0, 0, height as u32, 0].into_iter().enumerate() {
        view.set(memory, index, value);
    }
    send(ctx, memory, parent, WM_MEASUREITEM, id, at);
    let answered = view.get32(memory, 4) as i32;
    user::free_scratch(ctx, at);
    if (1..=255).contains(&answered) {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.control.item_height = answered;
        }
    }
}

/// A single-column list box's horizontal scroll offset in pixels (#2736).
fn lb_scroll_offset_x(window: &crate::win32::GuestWindow) -> i32 {
    if window.style & LBS_MULTICOLUMN != 0 {
        0
    } else {
        window.control.scroll_x.max(0)
    }
}

/// Record whether a list box was made with horizontal or vertical scroll
/// bars (`LBS_MULTICOLUMN` clears `WS_VSCROLL` at `WM_NCCREATE` and never
/// scrolls vertically: `lbhscroll2736.c`, run 53291358873, #2736).
fn lb_init_scroll_styles(w: &mut crate::win32::GuestWindow) {
    if w.control.scroll_init {
        return;
    }
    let multicol = w.style & LBS_MULTICOLUMN != 0;
    w.control.wants_hscroll = w.style & user::WS_HSCROLL != 0;
    w.control.wants_vscroll = w.style & user::WS_VSCROLL != 0 && !multicol;
    if multicol {
        w.style &= !user::WS_VSCROLL;
    }
    w.control.scroll_init = true;
}

/// Sync a list box's vertical and horizontal scroll bars with its items,
/// horizontal extent (or columns for `LBS_MULTICOLUMN`), and client size
/// (`lbhscroll2736.c`, run 53291358873, #2736). Showing or hiding one bar
/// changes the client size by `SM_CXVSCROLL`/`SM_CYHSCROLL` and may make
/// the other bar needed or unneeded, so loop until the client size settles.
fn lb_char_width(ctx: &ApiContext, hwnd: u32) -> i32 {
    let shared = ctx.shared.borrow();
    font_base_units(&shared, control_font(&shared, hwnd)).0.max(1)
}

pub(super) fn fit_list_scroll_bar(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let col_default = lb_char_width(ctx, hwnd) * 15;
    for _ in 0..3 {
        let Some(before) = ctx.shared.borrow().gui.window(hwnd).map(client_size) else { return };
        let show_v = {
            let mut shared = ctx.shared.borrow_mut();
            let Some(w) = shared.gui.window_mut(hwnd) else { return };
            if w.control.wants_vscroll {
                let last_top = lb_last_top(w);
                if w.control.top > last_top {
                    w.control.top = last_top;
                }
                let (_, ch) = client_size(w);
                let height = lb_item_height(w);
                let count = w.control.items.len() as i32;
                // (A combo's list of no row has no scroll bar, whatever it
                // holds: #938, run 50496517569.)
                let rowless = w.control.combo_of != 0 && ch < height;
                let visible = lb_rows_shown(w);
                let page = visible.min(count.max(1)) as u32;
                let needed = !rowless && count > visible;
                let dis = w.style & LBS_DISABLENOSCROLL != 0;
                w.ensure_scroll_info();
                w.scroll[1] = (0, (count - 1).max(0), w.control.top, page);
                w.scroll_disabled[1] = 0;
                w.nc_dirty = true;
                Some(!rowless && (needed || dis))
            } else {
                None
            }
        };
        if let Some(show) = show_v {
            user::show_scroll_bar(ctx, memory, hwnd, 1, show);
        }

        let show_h = {
            let mut shared = ctx.shared.borrow_mut();
            let Some(w) = shared.gui.window_mut(hwnd) else { return };
            if w.control.wants_hscroll {
                let (cw, ch) = client_size(w);
                let dis = w.style & LBS_DISABLENOSCROLL != 0;
                let (needed, range) = if w.style & LBS_MULTICOLUMN != 0 {
                    let rows = (ch / lb_item_height(w).max(1)).max(1);
                    let count = w.control.items.len() as i32;
                    let cols = if count == 0 { 0 } else { (count + rows - 1) / rows };
                    let col_w = if w.control.column_width > 0 { w.control.column_width } else { col_default };
                    let shown = (cw / col_w.max(1)).max(1);
                    w.control.scroll_x = w.control.scroll_x.clamp(0, (cols - shown).max(0));
                    let page = shown.min(cols.max(1)) as u32;
                    (cols > shown, (0, (cols - 1).max(0), w.control.scroll_x, page))
                } else {
                    let ext = w.control.horizontal_extent;
                    w.control.scroll_x = w.control.scroll_x.clamp(0, (ext - cw).max(0));
                    let page = if ext <= 1 { 1 } else { cw.max(0).min(ext) as u32 };
                    (ext > cw, (0, (ext - 1).max(0), w.control.scroll_x, page))
                };
                w.ensure_scroll_info();
                w.scroll[0] = range;
                w.scroll_disabled[0] = 0;
                w.nc_dirty = true;
                Some(needed || dis)
            } else {
                None
            }
        };
        if let Some(show) = show_h {
            user::show_scroll_bar(ctx, memory, hwnd, 0, show);
        }

        if ctx.shared.borrow().gui.window(hwnd).map(client_size) == Some(before) {
            break;
        }
    }
}

/// Owner-drawn list boxes (LBS_OWNERDRAWFIXED/VARIABLE): the parent draws
/// each item that shows through WM_DRAWITEM, the list only its
/// background. WinForms' `DrawMode.OwnerDrawFixed` list (#171).
pub(super) fn listbox_paint_owner_drawn(ctx: &ApiContext, memory: &mut dyn GuestMemory, window: &crate::win32::GuestWindow, hdc: u32) {
    let (cw, ch) = client_size(window);
    let ox = lb_scroll_offset_x(window);
    let focused = ctx.shared.borrow().gui.focus_hwnd == window.hwnd;
    // (A combo box's list: the combo's parent draws the combo's items,
    // ODT_COMBOBOX, #861.)
    let (to, kind, id, item) = match ctx.shared.borrow().gui.window(window.control.combo_of) {
        Some(combo) if window.control.combo_of != 0 => (combo.parent, ODT_COMBOBOX, combo.id, combo.hwnd),
        _ => (window.parent, ODT_LISTBOX, window.id, window.hwnd),
    };
    // (A list of several selected that has the focus: the caret's focus
    // drawn off (ODA_FOCUS), each item drawn selected or not, then the
    // caret's focus on; Windows, lbkeys1957.c, run 51641431406, #1957.)
    let multi = lb_multi(window);
    if multi && focused {
        focus_item(ctx, memory, window, hdc, lb_caret(window), false);
    }
    for (index, (_, data, _)) in window.control.items.iter().enumerate().skip(window.control.top.max(0) as usize) {
        let y = lb_row_top(window, index as i32);
        let height = lb_row_height(window, index as i32);
        if y >= ch {
            break;
        }
        let state = if multi {
            if window.control.marked.contains(&index) { ODS_SELECTED } else { 0 }
        } else if index as i32 == window.control.selected {
            ODS_SELECTED | if focused { ODS_FOCUS } else { 0 }
        } else {
            0
        };
        send_draw_item_at(
            ctx,
            memory,
            to,
            [kind, id, index as u32, ODA_DRAWENTIRE, state, item, hdc],
            Rect::new(0, y, cw + ox, y + height),
            *data,
        );
    }
    if multi && focused {
        focus_item(ctx, memory, window, hdc, lb_caret(window), true);
    }
}

/// An owner-drawn list's item `index` drawn ODA_FOCUS, with ODS_FOCUS
/// (`on`) or without, selected or not, when its row shows.
fn focus_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, window: &crate::win32::GuestWindow, hdc: u32, index: i32, on: bool) {
    let (cw, ch) = client_size(window);
    let ox = lb_scroll_offset_x(window);
    if index < window.control.top || index as usize >= window.control.items.len() || lb_row_top(window, index) >= ch {
        return;
    }
    let y = lb_row_top(window, index);
    let selected = if window.control.marked.contains(&(index as usize)) { ODS_SELECTED } else { 0 };
    let data = window.control.items[index as usize].1;
    let state = selected | if on { ODS_FOCUS } else { 0 };
    send_draw_item_at(ctx, memory, window.parent, [ODT_LISTBOX, window.id, index as u32, ODA_FOCUS, state, window.hwnd, hdc], Rect::new(0, y, cw + ox, y + lb_row_height(window, index)), data);
}

pub(super) fn listbox_paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    let (cw, ch) = client_size(&window);
    let ox = lb_scroll_offset_x(&window);
    select_font(ctx, hwnd, hdc);
    let (_, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORLISTBOX, hdc);
    let old_worg = {
        let mut shared = ctx.shared.borrow_mut();
        shared.gdi.dcs.get_mut(&hdc).map(|dc| {
            let old = dc.attrs.window_org;
            dc.attrs.window_org = (old.0 + ox, old.1);
            old
        })
    };
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let face = control_face(ctx, hwnd);
    // (A ComboBoxEx32's list is one: the control draws its rows, #2423.)
    let owner_drawn = window.style & (LBS_OWNERDRAWFIXED | LBS_OWNERDRAWVARIABLE) != 0;
    let height = lb_item_height(&window);
    let multi = lb_multi(&window);
    let truetype = control_truetype(ctx, hwnd);
    // The items a TrueType font draws once the rows are: (top, text,
    // colour); UTF-16, a Unicode program's whole (#677).
    let mut labels: Vec<(i32, i32, Vec<u16>, gfx::Rgb)> = Vec::new();
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let device = dctx.rect(ox, 0, ox + cw, ch);
        target.fill_rect(
            device,
            &fill,
            gfx::R2_COPYPEN,
            dctx.brush_origin(),
            dctx.mono,
        );
        if owner_drawn {
            return;
        }
        for (index, item) in window
            .control
            .items
            .iter()
            .enumerate()
            .skip(window.control.top.max(0) as usize)
        {
            let text = &item.0;
            let y = (index as i32 - window.control.top) * height;
            if y > ch {
                break;
            }
            let (sx, sy) = dctx.pt(ox, y);
            let (tx, ty) = dctx.pt(2, y);
            let caret = index as i32 == window.control.selected;
            let selected = if multi { window.control.marked.contains(&index) } else { caret };
            if selected {
                target.fill_rect(
                    Rect::new(sx, sy, sx + cw, sy + height),
                    &gfx::Fill::Solid(sys_color(13)),
                    gfx::R2_COPYPEN,
                    (0, 0),
                    dctx.mono,
                );
            }
            let color = if selected { sys_color(14) } else { sys_color(8) };
            let left = 2;
            if truetype {
                labels.push((left, y, item_units(item), color));
            } else {
                gfx::draw_text(target, face, tx, ty, text, color, false);
            }
            if caret && (selected || multi) && focused {
                let mut painter = Painter {
                    surface: target.surface,
                    clip: target.clip.clone(),
                    ox: 0,
                    oy: 0,
                    mirror: None,
                    zoom: Default::default(),
                };
                focus_rect(
                    &mut painter,
                    Rect::new(sx, sy, sx + cw, sy + height),
                );
            }
        }
    });
    // An item is TextOut's line; with LBS_USETABSTOPS it is
    // TabbedTextOut's, which is DrawText's (kerned): Windows, #866.
    let tabbed = window.style & 0x80 != 0;
    for (x, y, units, color) in labels {
        if tabbed {
            gdi::draw_text_line(ctx, memory, hdc, x, y, &units, gfx::rgb_to_colorref(color), None);
        } else {
            crate::win32::ttfont::draw_text_at(ctx, memory, hdc, x, y, &units, gfx::rgb_to_colorref(color));
        }
    }
    if owner_drawn {
        listbox_paint_owner_drawn(ctx, memory, &window, hdc);
    }
    if let Some(old) = old_worg {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.window_org = old;
        }
    }
}

/// A list item's text as UTF-16 (#677): what it was given whole, else
/// its ANSI text through the code page.
pub fn item_units(item: &(Vec<u8>, u64, Vec<u16>)) -> Vec<u16> {
    if !item.2.is_empty() && item.2.len() == item.0.len() {
        item.2.clone()
    } else {
        crate::win32::unicode::ansi_to_wide(&item.0)
    }
}

/// A list item made of `units` (the text it was given): its ANSI text, a
/// byte a unit, and the UTF-16 text when that says more (#677).
pub fn list_item(units: Vec<u16>, data: u64) -> (Vec<u8>, u64, Vec<u16>) {
    let ansi = crate::win32::unicode::ansi_per_unit(&units);
    let wide = if crate::win32::unicode::ansi_to_wide(&ansi) == units { Vec::new() } else { units };
    (ansi, data, wide)
}

/// LB_FINDSTRING(EXACT) and its CB_ forms: the first item from after
/// `start` (round to it) that is `text` or starts with it, ignoring the
/// case of ASCII letters; compared as UTF-16, so a Unicode program's
/// Polish items are told apart (#677).
fn find_item(items: &[(Vec<u8>, u64, Vec<u16>)], start: i32, text: &[u16], exact: bool) -> i32 {
    let lower = |units: &[u16]| -> Vec<u16> { units.iter().map(|&u| if u < 0x80 { u16::from((u as u8).to_ascii_lowercase()) } else { u }).collect() };
    let text = lower(text);
    let n = items.len();
    for offset in 0..n {
        let index = ((start + 1).max(0) as usize + offset) % n;
        let item = lower(&item_units(&items[index]));
        if (exact && item == text) || (!exact && item.starts_with(&text)) {
            return index as i32;
        }
    }
    -1
}

/// Shared list operations for LB_* and CB_* messages. `base` maps the
/// message to its list-box equivalent.
pub(super) fn list_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    lb_msg: u32,
    wparam: u32,
    lparam: u32,
    has_strings: bool,
) -> Option<u32> {
    Some(match lb_msg {
        0x0180 | 0x0181 => {
            // (A W caller's text whole, #677.)
            let units = if has_strings { read_text(ctx, memory, lb_msg, wparam, lparam) } else { Vec::new() };
            // (Without LBS_HASSTRINGS the lParam is the item's data,
            // pointer-sized: a 64-bit program's whole, #2082.)
            let data = item_data(ctx, lb_msg, wparam, lparam);
            let item = list_item(units, if has_strings { 0 } else { data });
            // (LBS_SORT: a combo box's list has it for CBS_SORT, #861.)
            let sorted = window_style(ctx, hwnd) & 0x2 != 0 && lb_msg == 0x0180;
            let at = (lb_msg == 0x0181 && wparam as i32 >= 0).then_some(wparam as usize);
            add_item(ctx, memory, hwnd, item, at, sorted, data)? as u32
        }
        // LB_DIR and LB_ADDFILE (#1566).
        0x018D => {
            let path = read_text(ctx, memory, lb_msg, wparam, lparam);
            super::dir_list::list_dir(ctx, memory, hwnd, wparam, &path)
        }
        0x0196 => {
            let name = read_text(ctx, memory, lb_msg, wparam, lparam);
            super::dir_list::add_file(ctx, memory, hwnd, &name)
        }
        _ => return list_message_rest(ctx, memory, hwnd, lb_msg, wparam, lparam, has_strings),
    })
}

/// Whether an LBS_SORT list puts `new` before `item`: as
/// CompareStringW(NORM_IGNORECASE) orders them ("a" before "B", "É" with
/// "E", #700), but a text that starts with `[` (LB_DIR's `[folder]`) after
/// one that starts with a letter or digit, and the other way round, as
/// Windows Server 2022 and 2025 compare them (#1566, lbdir1566.c rounds
/// 2 to 4, runs 51288190515, 51291839655 and 51292496995).
pub(super) fn sorts_before(new: &[u16], item: &[u16]) -> bool {
    let bracketed = |text: &[u16]| text.first() == Some(&u16::from(b'['));
    let named = |text: &[u16]| text.first().and_then(|&u| char::from_u32(u32::from(u))).is_some_and(char::is_alphanumeric);
    if bracketed(new) && named(item) {
        return false;
    }
    if named(new) && bracketed(item) {
        return true;
    }
    let key = |text: &[u16]| crate::win32::collate::nls::sort_key(text, crate::win32::collate::nls::NORM_IGNORECASE);
    key(new) < key(item)
}

/// An item's data a list box is given as `lparam` (LB_SETITEMDATA,
/// LB_ADDSTRING without LBS_HASSTRINGS): a ULONG_PTR, a 64-bit
/// program's whole (#2082).
pub(super) fn item_data(ctx: &ApiContext, lb_msg: u32, wparam: u32, lparam: u32) -> u64 {
    crate::win32::x64::message_lparam(ctx, lb_msg, wparam, lparam)
}

/// An item's data as the LRESULT of LB_GETITEMDATA: a 64-bit program
/// gets it exactly as it was set, no sign extension added (#2082).
fn data_result(ctx: &ApiContext, memory: &dyn GuestMemory, data: u64) -> u32 {
    if memory.ptr_size() == 8 {
        crate::win32::x64::give_back_exact(ctx, data)
    } else {
        data as u32
    }
}

/// The text at `va` a list box is given (a W caller's whole, #677).
fn read_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, lb_msg: u32, wparam: u32, va: u32) -> Vec<u16> {
    // (Whole: a 64-bit program's text may be above 4 GiB, its low half
    // anything, 0 included, #2076.)
    let va = crate::win32::x64::message_lparam(ctx, lb_msg, wparam, va);
    if va == 0 {
        return Vec::new();
    }
    crate::win32::unicode::text_units(ctx, &crate::win32::read_cstr_at(memory, va))
}

/// Put `item` in the list at `at` (None: at its end, or where it sorts
/// when `sorted`); its index. `lparam`: what a variable owner-drawn
/// list's parent is asked to measure.
pub(super) fn add_item(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    (text, data, wide): (Vec<u8>, u64, Vec<u16>),
    at: Option<usize>,
    sorted: bool,
    lparam: u64,
) -> Option<usize> {
    let mut shared = ctx.shared.borrow_mut();
    let w = shared.gui.window_mut(hwnd)?;
    let index = if let Some(at) = at {
        at.min(w.control.items.len())
    } else if sorted {
        // After the items that sort before it or with it
        // (`sorts_before`), found by halving the list as Windows'
        // list box finds the place (#1566: its order hangs on the
        // items it compares with, as its comparison puts `[x` after
        // `a` but before `!`), on the item's whole UTF-16 text (#677).
        let units = |t: &[u8], wide: &[u16]| if wide.is_empty() { crate::win32::unicode::ansi_to_wide(t) } else { wide.to_vec() };
        let new = units(&text, &wide);
        let (mut low, mut high) = (0, w.control.items.len());
        while low < high {
            let middle = (low + high) / 2;
            let (t, _, u) = &w.control.items[middle];
            if sorts_before(&new, &units(t, u)) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    } else {
        w.control.items.len()
    };
    w.control.items.insert(index, (text, data, wide));
    lb_insert_row(w, index, 0);
    for marked in w.control.marked.iter_mut().filter(|m| **m >= index) {
        *marked += 1;
    }
    let variable = lb_variable(w);
    drop(shared);
    // A variable owner-drawn list asks how high the item is
    // (#997: as it is added, by its place in the list).
    if variable {
        let height = lb_measure(ctx, memory, hwnd, index as i32, lparam);
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            if let Some(row) = w.control.row_heights.get_mut(index) {
                *row = height;
            }
        }
    }
    redraw(ctx, hwnd);
    Some(index)
}

/// The list operations other than adding an item.
fn list_message_rest(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    lb_msg: u32,
    wparam: u32,
    lparam: u32,
    has_strings: bool,
) -> Option<u32> {
    let err = u32::MAX;
    Some(match lb_msg {
        0x0182 => {
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(hwnd)?;
            if (wparam as usize) < w.control.items.len() {
                w.control.items.remove(wparam as usize);
                w.control.anchor_item = 0;
                if (wparam as usize) < w.control.row_heights.len() {
                    w.control.row_heights.remove(wparam as usize);
                }
                if w.control.selected >= w.control.items.len() as i32 {
                    w.control.selected = -1;
                }
                let gone = wparam as usize;
                w.control.marked.retain(|&m| m != gone);
                for marked in w.control.marked.iter_mut().filter(|m| **m > gone) {
                    *marked -= 1;
                }
                let n = w.control.items.len() as u32;
                drop(shared);
                redraw(ctx, hwnd);
                n
            } else {
                err
            }
        }
        0x0184 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.items.clear();
                w.control.row_heights.clear();
                w.control.selected = -1;
                w.control.anchor_item = 0;
                w.control.caret_item = 0;
                w.control.marked.clear();
                w.control.top = 0;
                w.control.scroll_x = 0;
            }
            redraw(ctx, hwnd);
            0
        }
        // LB_SETCOUNT (#1943, scripts/windows-oracle/lbnodata1943.c, run
        // 51596956624): only a list without data (LBS_NODATA) that is
        // owner-drawn with fixed rows, without LBS_HASSTRINGS and LBS_SORT,
        // takes it: that many items with nothing in them, the selection
        // past the new end gone. Any other list (Total Commander's file
        // panels have LBS_HASSTRINGS too) answers LB_ERR with
        // ERROR_SETCOUNT_ON_BAD_LB and keeps its items; the program then
        // adds them one by one.
        0x01A7 => {
            let style = window_style(ctx, hwnd);
            let wanted = LBS_NODATA | LBS_OWNERDRAWFIXED;
            if style & (wanted | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_SORT) != wanted {
                ctx.shared.borrow_mut().last_error = ERROR_SETCOUNT_ON_BAD_LB;
                return Some(err);
            }
            // (LB_ERRSPACE for a count no list could hold.)
            if wparam > 0x0100_0000 {
                return Some(u32::MAX - 1);
            }
            let count = wparam as usize;
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.items.resize(count, (Vec::new(), 0, Vec::new()));
                w.control.marked.retain(|&m| m < count);
                if w.control.selected >= count as i32 {
                    w.control.selected = -1;
                }
                if w.control.caret_item >= count as i32 {
                    w.control.caret_item = 0;
                }
                if w.control.top >= count as i32 {
                    w.control.top = 0;
                }
            }
            redraw(ctx, hwnd);
            0
        }
        // LB_SETCURSEL: a list of several selected answers LB_ERR and
        // changes nothing (#939, scripts/windows-oracle/user940.c, run
        // 50496517569).
        0x0186 if ctx.shared.borrow().gui.window(hwnd).is_some_and(lb_multi) => err,
        0x0186 => lb_select(ctx, hwnd, wparam as i32)?,
        // LB_SETSEL (select?, index; -1: every item): a list of several
        // selected items marks or unmarks it.
        // (#1957, lbkeys1957.c, run 51652069868: selecting an item takes
        // the caret to it, the focus drawn off where it was; unselecting
        // leaves the caret.)
        0x0185 => {
            let caret = ctx.shared.borrow().gui.window(hwnd).map_or(-1, lb_caret);
            if wparam != 0 && lparam as i32 != -1 && owner_drawn_multi(ctx, hwnd) {
                draw_focus(ctx, memory, hwnd, &[(caret, false)]);
            }
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                let count = w.control.items.len();
                if lb_multi(w) {
                    let range = if lparam as i32 == -1 { 0..count } else { (lparam as usize).min(count)..(lparam as usize + 1).min(count) };
                    if range.is_empty() {
                        return Some(err);
                    }
                    mark_items(w, range, wparam != 0);
                    if lparam as i32 != -1 && wparam != 0 {
                        w.control.selected = lparam as i32;
                        w.control.anchor_item = lparam as i32 + 1;
                    }
                } else {
                    // (A single-selection list: LB_ERR, nothing changes,
                    // #939, run 50496517569.)
                    return Some(err);
                }
            }
            redraw(ctx, hwnd);
            0
        }
        0x0187 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| if lb_multi(w) { u32::from(w.control.marked.contains(&(wparam as usize))) } else { (w.control.selected == wparam as i32) as u32 })?,
        // LB_GETSELITEMS (room, int array): the selected items in order.
        0x0191 => {
            let marked = ctx.shared.borrow().gui.window(hwnd).filter(|w| lb_multi(w)).map(|w| w.control.marked.clone());
            match marked {
                Some(mut marked) => {
                    marked.sort_unstable();
                    marked.truncate(wparam as usize);
                    // (The array whole, #2076.)
                    let array = crate::win32::x64::message_lparam(ctx, lb_msg, wparam, lparam);
                    for (i, &item) in marked.iter().enumerate() {
                        let _ = memory.write_u32_at(array + i as u64 * 4, item as u32);
                    }
                    marked.len() as u32
                }
                None => err,
            }
        }
        // LB_SELITEMRANGE (select?, first | last << 16) and
        // LB_SELITEMRANGEEX (first, last; last before first unmarks).
        0x019B | 0x0183 => {
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(hwnd)?;
            if !lb_multi(w) {
                return Some(err);
            }
            let (select, first, last) = if lb_msg == 0x019B {
                (wparam != 0, lparam & 0xFFFF, lparam >> 16)
            } else {
                (wparam <= lparam, wparam.min(lparam), wparam.max(lparam))
            };
            let count = w.control.items.len();
            mark_items(w, (first as usize).min(count)..(last as usize + 1).min(count), select);
            drop(shared);
            redraw(ctx, hwnd);
            0
        }
        // LB_GETCARETINDEX, LB_SETCARETINDEX (#939: Windows Server 2022
        // and 2025, scripts/windows-oracle/combo861.c, run 50479193008,
        // and user940.c, run 50496517569). A list of several selected
        // moves its caret (LB_GETCURSEL says it too). A single-selection
        // one, a combo box's list too, moves it only while nothing is
        // selected (the combo sends it after LB_SETCURSEL -1 as its edit
        // is typed in, #861); with an item selected, which is the caret,
        // it answers LB_ERR and changes nothing.
        0x019F => ctx.shared.borrow().gui.window(hwnd).map(|w| lb_caret(w) as u32)?,
        // LB_SETANCHORINDEX and LB_GETANCHORINDEX: the item a selection
        // with Shift goes from, -1 for none. A click sets it, the arrows
        // (not in an LBS_MULTIPLESEL list), and LB_SETSEL selecting an
        // item; LB_SETCURSEL, LB_SETCARETINDEX and LB_SELITEMRANGE do
        // not, and an item deleted takes it away. comctl32 6's list does
        // not take -1 (ctl2261.c, #2261).
        0x019C => {
            let mut shared = ctx.shared.borrow_mut();
            let themed = shared.uxtheme.themed;
            let w = shared.gui.window_mut(hwnd)?;
            let index = wparam as i32;
            if index >= w.control.items.len() as i32 || index < if themed { 0 } else { -1 } {
                return Some(err);
            }
            w.control.anchor_item = index + 1;
            w.control.anchor = index.max(0) as usize;
            0
        }
        0x019D => ctx.shared.borrow().gui.window(hwnd).map(|w| (w.control.anchor_item - 1) as u32)?,
        // (#1957, lbkeys1957.c, run 51652069868: a list of several
        // selected scrolls to its new caret, and an owner-drawn one draws
        // the focus off the old item and on the new one at once.)
        0x019E => {
            let (old, old_top, multi) = {
                let mut shared = ctx.shared.borrow_mut();
                let w = shared.gui.window_mut(hwnd)?;
                if wparam as usize >= w.control.items.len() || (!lb_multi(w) && w.control.selected >= 0) {
                    return Some(err);
                }
                let (old, old_top, multi) = (lb_caret(w), w.control.top, lb_multi(w));
                if multi {
                    w.control.selected = wparam as i32;
                    let page = lb_rows_shown(w);
                    if (wparam as i32) < w.control.top {
                        w.control.top = wparam as i32;
                    } else if wparam as i32 >= w.control.top + page {
                        w.control.top = wparam as i32 - page + 1;
                    }
                } else {
                    w.control.caret_item = wparam as i32;
                }
                (old, old_top, multi)
            };
            let top = ctx.shared.borrow().gui.window(hwnd).map_or(old_top, |w| w.control.top);
            if multi && top != old_top {
                fit_list_scroll_bar(ctx, memory, hwnd);
            }
            if multi && top == old_top && owner_drawn_multi(ctx, hwnd) {
                if old != wparam as i32 {
                    draw_focus(ctx, memory, hwnd, &[(old, false), (wparam as i32, true)]);
                }
            } else {
                redraw(ctx, hwnd);
            }
            0
        }
        // LB_GETCURSEL: a list of several selected says its caret.
        0x0188 => ctx.shared.borrow().gui.window(hwnd).map(|w| if lb_multi(w) { lb_caret(w) as u32 } else { w.control.selected as u32 })?,
        0x0189 => {
            let text = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .and_then(|w| w.control.items.get(wparam as usize).cloned());
            match text {
                Some(item) => {
                    let (text, data) = (&item.0, item.1);
                    // (The buffer whole, #2076.)
                    let buffer = crate::win32::x64::message_lparam(ctx, lb_msg, wparam, lparam);
                    if has_strings {
                        let _ = crate::win32::write_cstr_at(memory, buffer, text);
                        // (The UTF-16 text for a W caller, #677.)
                        crate::win32::unicode::wide_reply(ctx, text, &item_units(&item));
                        text.len() as u32
                    } else {
                        // (The item's data, a ULONG_PTR: 8 bytes in a
                        // 64-bit program, #2082.)
                        let size = memory.ptr_size();
                        let _ = memory.write_bytes_at(buffer, &data.to_le_bytes()[..size as usize]);
                        size
                    }
                }
                None => err,
            }
        }
        // LB_GETTEXTLEN; without strings the size of the item's data
        // LB_GETTEXT copies, 4 or 8 (data2082, run 51792404655).
        0x018A => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .and_then(|w| {
                w.control
                    .items
                    .get(wparam as usize)
                    .map(|(t, _, _)| if has_strings { t.len() as u32 } else { memory.ptr_size() })
            })
            .unwrap_or(err),
        0x018B => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.items.len() as u32)?,
        0x018C | 0x018F | 0x01A2 => {
            let text = read_text(ctx, memory, lb_msg, wparam, lparam);
            let items = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| w.control.items.clone())?;
            let found = find_item(&items, wparam as i32, &text, lb_msg == 0x01A2);
            if lb_msg == 0x018C && found >= 0 {
                list_message(ctx, memory, hwnd, 0x0186, found as u32, 0, has_strings);
            }
            if found < 0 {
                err
            } else {
                found as u32
            }
        }
        0x018E => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.top as u32)?,
        // LB_GETHORIZONTALEXTENT, LB_SETHORIZONTALEXTENT and
        // LB_SETCOLUMNWIDTH (#2736, lbhscroll2736.c, run 53291358873).
        0x0193 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.horizontal_extent as u32)?,
        0x0194 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.horizontal_extent = wparam as i32;
            }
            redraw(ctx, hwnd);
            0
        }
        0x0195 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.column_width = (wparam as i32).max(1);
            }
            redraw(ctx, hwnd);
            0
        }
        0x0197 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.top = wparam as i32;
                if w.control.combo_of != 0 {
                    // (A combo box sends it with each selection: its
                    // list scrolls no further than its last rows, #861.)
                    w.control.top = w.control.top.min(lb_last_top(w)).max(0);
                }
            }
            redraw(ctx, hwnd);
            0
        }
        // (LB_GETSELCOUNT of a list of single selection: LB_ERR, #2261.)
        0x0190 => ctx.shared.borrow().gui.window(hwnd).map(|w| if lb_multi(w) { w.control.marked.len() as u32 } else { err })?,
        // LB_GETITEMDATA and LB_SETITEMDATA: the data pointer-sized, a
        // 64-bit program's whole both ways (#2082).
        0x0199 => {
            let data = ctx.shared.borrow().gui.window(hwnd).and_then(|w| w.control.items.get(wparam as usize).map(|(_, d, _)| *d));
            data.map_or(err, |data| data_result(ctx, memory, data))
        }
        0x019A => {
            let data = item_data(ctx, lb_msg, wparam, lparam);
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(hwnd)?;
            match w.control.items.get_mut(wparam as usize) {
                // (Windows answers 1, a combo's CB_SETITEMDATA too:
                // data2082, run 51792404655.)
                Some(item) => {
                    item.1 = data;
                    1
                }
                None => err,
            }
        }
        // LB_GETITEMHEIGHT: a variable list's item's own (LB_ERR past
        // its items), #997.
        0x01A1 => ctx.shared.borrow().gui.window(hwnd).map(|w| if lb_variable(w) && wparam as usize >= w.control.items.len() { err } else { lb_row_height(w, wparam as i32) as u32 })?,
        // LB_GETITEMRECT: the item's row across the client area (#859:
        // 0 0 129 16 for the first of a list 129 wide inside its bar;
        // run 50364178613).
        0x0198 => {
            let rect = {
                let shared = ctx.shared.borrow();
                let w = shared.gui.window(hwnd)?;
                if wparam as usize >= w.control.items.len() {
                    return Some(err);
                }
                let top = lb_row_top(w, wparam as i32);
                let ox = lb_scroll_offset_x(w);
                Rect::new(0, top, client_size(w).0 + ox, top + lb_row_height(w, wparam as i32))
            };
            // (The RECT whole, #2076.)
            let _ = gdi::write_rect_at(memory, crate::win32::x64::message_lparam(ctx, lb_msg, wparam, lparam), rect);
            1
        }
        // LB_SETITEMHEIGHT: (index, height); a fixed-height list's items
        // are all that high.
        0x01A0 => {
            let height = (lparam & 0xFFFF) as i32;
            if !(1..=255).contains(&height) {
                return Some(err);
            }
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                // (A variable list's item alone, #997.)
                if lb_variable(w) {
                    let Some(row) = w.control.row_heights.get_mut(wparam as usize).filter(|_| (wparam as usize) < w.control.items.len()) else {
                        return Some(err);
                    };
                    *row = height;
                } else {
                    w.control.item_height = height;
                }
            }
            redraw(ctx, hwnd);
            0
        }
        // LB_ITEMFROMPOINT: the item under the point of the client area,
        // HIWORD 1 for a point outside it (taken as the nearest point
        // inside) or under the last item (#997, run 50504955567).
        0x01A9 => {
            let shared = ctx.shared.borrow();
            let w = shared.gui.window(hwnd)?;
            let (cw, ch) = client_size(w);
            let (x, y) = (lo(lparam), hi(lparam));
            let outside = x < 0 || y < 0 || x >= cw || y >= ch;
            let index = lb_item_from_point(w, y.clamp(0, (ch - 1).max(0)));
            if outside {
                (index as u32 & 0xFFFF) | 0x1_0000
            } else if index < 0 {
                ((w.control.items.len() as u32).wrapping_sub(1) & 0xFFFF) | 0x1_0000
            } else {
                index as u32
            }
        }
        0x018D => 0,
        _ => return None,
    })
}

pub(super) const LBS_MULTIPLESEL: u32 = 0x8;
pub(super) const LBS_EXTENDEDSEL: u32 = 0x800;

/// A list box whose items are selected several at once
/// (LBS_MULTIPLESEL, LBS_EXTENDEDSEL): `control.marked` holds them.
/// A list box's caret item (LB_GETCARETINDEX): its selected item (a list
/// of several selected: the one it last moved to), else where the caret
/// was left (#939: LB_SETCURSEL -1 leaves it on the item that was
/// selected; LB_SETCARETINDEX moves it while nothing is selected).
pub(super) fn lb_caret(w: &crate::win32::GuestWindow) -> i32 {
    if w.control.selected >= 0 {
        w.control.selected
    } else {
        w.control.caret_item.min(w.control.items.len() as i32 - 1).max(0)
    }
}

/// LB_SETCURSEL's work, also a list of several selected moving to an
/// item with the keys: `index` selected (-1: none; the caret stays where
/// the selection was) and scrolled to. LB_ERR for none or an item that
/// is not there.
pub(super) fn lb_select(ctx: &ApiContext, hwnd: u32, index: i32) -> Option<u32> {
    {
        let mut shared = ctx.shared.borrow_mut();
        let w = shared.gui.window_mut(hwnd)?;
        if index >= w.control.items.len() as i32 {
            return Some(u32::MAX);
        }
        if index < 0 && w.control.selected >= 0 {
            w.control.caret_item = w.control.selected;
        }
        w.control.selected = index;
        if lb_multi(w) {
            w.control.marked = if index >= 0 { vec![index as usize] } else { Vec::new() };
        }
        let visible = lb_rows_shown(w);
        if index >= 0 && index < w.control.top {
            w.control.top = index;
        } else if index >= w.control.top + visible {
            w.control.top = index - visible + 1;
        }
    }
    redraw(ctx, hwnd);
    Some(if index < 0 { u32::MAX } else { index as u32 })
}

/// A key in an LBS_MULTIPLESEL list (#1957; Windows Server 2025 and
/// 2022, x86 and x64, `scripts/windows-oracle/lbkeys1957.c`, run
/// 51641431406): the arrows, Home, End and the page keys move the caret
/// alone (LB_GETCURSEL says it), selecting nothing, the list scrolled to
/// it; the space toggles the caret's item. Each tells the parent
/// LBN_SELCHANGE (LBS_NOTIFY), a move too. Total Commander's file panels
/// are such lists: the arrows move its cursor, the space marks a file.
fn multiple_sel_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, key: u32) -> u32 {
    let Some((old, old_top)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (lb_caret(w), w.control.top)) else { return 0 };
    {
        let mut shared = ctx.shared.borrow_mut();
        let Some(w) = shared.gui.window_mut(hwnd) else { return 0 };
        let count = w.control.items.len() as i32;
        if count == 0 {
            return 0;
        }
        let caret = lb_caret(w);
        let page = lb_rows_shown(w);
        let next = match key {
            0x25 | 0x26 => caret - 1,
            0x27 | 0x28 => caret + 1,
            0x21 => caret - (page - 1).max(1),
            0x22 => caret + (page - 1).max(1),
            0x24 => 0,
            0x23 => count - 1,
            0x20 => {
                let at = caret as usize;
                let marked = w.control.marked.contains(&at);
                mark_items(w, at..at + 1, !marked);
                caret
            }
            _ => return 0,
        }
        .clamp(0, count - 1);
        w.control.selected = next;
        if next < w.control.top {
            w.control.top = next;
        } else if next >= w.control.top + page {
            w.control.top = next - page + 1;
        }
    }
    fit_list_scroll_bar(ctx, memory, hwnd);
    // The caret moved and nothing scrolled: an owner-drawn list draws the
    // focus off the old item and on the new one (ODA_FOCUS) without
    // repainting (Windows: "draw item=0 action=0x4 state=0", "draw item=1
    // action=0x4 state=0x10"); Total Commander erases its cursor so.
    let moved = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.control.top, w.control.selected));
    match moved {
        Some((top, caret)) if key != 0x20 && top == old_top && caret != old && owner_drawn_multi(ctx, hwnd) => draw_focus(ctx, memory, hwnd, &[(old, false), (caret, true)]),
        _ => redraw(ctx, hwnd),
    }
    if window_style(ctx, hwnd) & 0x1 != 0 {
        notify_parent(ctx, memory, hwnd, LBN_SELCHANGE);
    }
    0
}

/// An owner-drawn list of several selected that has the focus: its caret
/// is drawn ODA_FOCUS on and off as it moves.
fn owner_drawn_multi(ctx: &ApiContext, hwnd: u32) -> bool {
    let shared = ctx.shared.borrow();
    shared.gui.focus_hwnd == hwnd && shared.gui.window(hwnd).is_some_and(|w| lb_multi(w) && w.style & (LBS_OWNERDRAWFIXED | LBS_OWNERDRAWVARIABLE) != 0)
}

/// Draw the focus off or on (`(item, on)`) items of a list at once, on its
/// window's DC, as Windows does when its caret moves without a repaint
/// (#1957, lbkeys1957.c, run 51652069868).
fn draw_focus(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, items: &[(i32, bool)]) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else { return };
    if !user::is_visible_chain(&ctx.shared.borrow().gui, hwnd) {
        return;
    }
    let call = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value);
    let dc = call(memory, "GetDC", &[hwnd]);
    if dc == 0 {
        return;
    }
    let ox = lb_scroll_offset_x(&window);
    if ox != 0 {
        if let Some(d) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&dc) {
            d.attrs.window_org.0 += ox;
        }
    }
    for &(item, on) in items {
        focus_item(ctx, memory, &window, dc, item, on);
    }
    call(memory, "ReleaseDC", &[hwnd, dc]);
}

/// (Of a list box's class or a class made from it, as Total Commander's
/// "LCLListBox", #1957; never a combo box's list.)
pub fn lb_multi(w: &crate::win32::GuestWindow) -> bool {
    !is_combo_window(w) && w.control.combo_of == 0 && !w.class.eq_ignore_ascii_case("ComboLBox") && w.style & (LBS_MULTIPLESEL | LBS_EXTENDEDSEL) != 0
}

/// Mark (or unmark) the items in `range` of a list of several selected.
fn mark_items(w: &mut crate::win32::GuestWindow, range: core::ops::Range<usize>, select: bool) {
    for item in range {
        let at = w.control.marked.iter().position(|&m| m == item);
        match (select, at) {
            (true, None) => w.control.marked.push(item),
            (false, Some(at)) => {
                w.control.marked.remove(at);
            }
            _ => {}
        }
    }
}

/// A click on item `index` of a list of several selected, with Ctrl
/// and Shift as `keys` (MK_*) say: LBS_MULTIPLESEL toggles it;
/// LBS_EXTENDEDSEL selects it alone, toggles it with Ctrl, or the items
/// from the anchor to it with Shift.
fn lb_multi_click(w: &mut crate::win32::GuestWindow, index: usize, keys: u32) {
    const MK_SHIFT: u32 = 0x4;
    const MK_CONTROL: u32 = 0x8;
    let anchor = w.control.anchor.min(w.control.items.len().saturating_sub(1));
    if w.style & LBS_EXTENDEDSEL != 0 && keys & MK_SHIFT != 0 {
        if keys & MK_CONTROL == 0 {
            w.control.marked.clear();
        }
        mark_items(w, anchor.min(index)..anchor.max(index) + 1, true);
    } else if w.style & LBS_EXTENDEDSEL != 0 && keys & MK_CONTROL == 0 {
        w.control.marked = vec![index];
        (w.control.anchor, w.control.anchor_item) = (index, index as i32 + 1);
    } else {
        let marked = w.control.marked.contains(&index);
        mark_items(w, index..index + 1, !marked);
        (w.control.anchor, w.control.anchor_item) = (index, index as i32 + 1);
    }
    w.control.selected = index as i32;
}

pub(super) fn listbox_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    // (An owner-drawn list, LBS_OWNERDRAWFIXED or LBS_OWNERDRAWVARIABLE,
    // keeps strings only with LBS_HASSTRINGS: a variable one without it
    // took its items' data for text pointers, #2082; its combo box's
    // list already so.)
    let has_strings = window_style(ctx, hwnd) & 0x30 == 0 || window_style(ctx, hwnd) & 0x40 != 0;
    if let Some(result) = list_message(ctx, memory, hwnd, msg, wparam, lparam, has_strings) {
        // Items added, removed or made taller, the list scrolled, or its
        // horizontal extent / column width changed: the bars show while
        // the content does not fit.
        if matches!(msg, 0x0180 | 0x0181 | 0x0182 | 0x0184 | 0x0186 | 0x018D | 0x0194 | 0x0195 | 0x0196 | 0x0197 | 0x01A0 | 0x01A7) {
            fit_list_scroll_bar(ctx, memory, hwnd);
        }
        return result;
    }
    match msg {
        user::WM_NCCREATE => {
            let result = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                lb_init_scroll_styles(w);
            }
            result
        }
        WM_CREATE => {
            // A new list has no selection (LB_GETCURSEL is LB_ERR), and
            // its scroll bars show once its items or extent need them.
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.selected = -1;
                lb_init_scroll_styles(w);
            }
            list_measure_rows(ctx, memory, hwnd);
            fit_list_scroll_bar(ctx, memory, hwnd);
            0
        }
        user::WM_SIZE => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.top = w.control.top.clamp(0, lb_last_top(w));
            }
            fit_list_scroll_bar(ctx, memory, hwnd);
            redraw(ctx, hwnd);
            0
        }
        user::WM_HSCROLL => {
            let char_w = lb_char_width(ctx, hwnd);
            let changed = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(hwnd).filter(|w| w.control.wants_hscroll) else {
                    return 0;
                };
                let (cw, ch) = client_size(w);
                let (max_pos, line_step, page_step) = if w.style & LBS_MULTICOLUMN != 0 {
                    let rows = (ch / lb_item_height(w).max(1)).max(1);
                    let count = w.control.items.len() as i32;
                    let cols = if count == 0 { 0 } else { (count + rows - 1) / rows };
                    let col_w = if w.control.column_width > 0 { w.control.column_width } else { char_w * 15 };
                    let shown = (cw / col_w.max(1)).max(1);
                    ((cols - shown).max(0), 1, (shown - 1).max(1))
                } else {
                    let ext = w.control.horizontal_extent;
                    ((ext - cw).max(0), char_w, ((cw / 3) * 2).max(1))
                };
                let pos = w.control.scroll_x;
                let track = w.scroll_track[0].unwrap_or((wparam >> 16) as u16 as i16 as i32);
                let next = match wparam & 0xFFFF {
                    0 => pos - line_step,
                    1 => pos + line_step,
                    2 => pos - page_step,
                    3 => pos + page_step,
                    4 | 5 => track,
                    6 => 0,
                    7 => max_pos,
                    _ => pos,
                }
                .clamp(0, max_pos);
                let changed = next != pos;
                w.control.scroll_x = next;
                changed
            };
            if changed {
                fit_list_scroll_bar(ctx, memory, hwnd);
                redraw(ctx, hwnd);
            }
            0
        }
        // WM_PAINT with a DC (#1925): the list paints into that DC, and an
        // owner-drawn one gives it to WM_DRAWITEM, with the DC's clip
        // (Windows, notes/zorder1957.md). Total Commander's panels skip
        // an item whose row is outside GetClipBox of the DC they are
        // given; the window's own DC there was clipped away (#1957). A
        // hidden list draws nothing, as Windows' hidden drop-down list.
        WM_PAINT if wparam != 0 => {
            if user::is_visible_chain(&ctx.shared.borrow().gui, hwnd) {
                listbox_paint(ctx, memory, hwnd, wparam);
            }
            0
        }
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            listbox_paint(ctx, memory, hwnd, hdc);
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        // (A combo box's list never takes the activation, #861; nor
        // the wheel, which its combo hands it while it is dropped, #941.)
        user::WM_MOUSEACTIVATE if combo_of(ctx, hwnd) != 0 => 3, // MA_NOACTIVATE
        0x020A if combo_of(ctx, hwnd) != 0 => 0,
        // The wheel over a list box: the lines the wheel setting says a
        // notch (three), never more than the rows shown, #1539.
        0x020A if window_style(ctx, hwnd) & 0x0200 == 0 => {
            let delta = (wparam >> 16) as i16 as i32;
            let page = ctx.shared.borrow().gui.window(hwnd).map_or(1, lb_rows_shown);
            let step = user::wheel_lines(ctx, hwnd, delta, page);
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.top = (w.control.top - step).min(lb_last_top(w)).max(0);
            }
            fit_list_scroll_bar(ctx, memory, hwnd);
            redraw(ctx, hwnd);
            0
        }
        // What Windows' combo sends its list (#861, runs 50367855888 and
        // 50479193008). 0x01AE: follow the pointer, which the list
        // captures (wParam: its button is down). 0x01AF: stop; a drop
        // that was cancelled (wParam 0) has the selection it dropped
        // with again: LB_SETCURSEL 2 sent to a dropped list, or the
        // pointer over another item, then CB_SHOWDROPDOWN FALSE, leaves
        // CB_GETCURSEL what it was.
        LBCB_STARTTRACK if combo_of(ctx, hwnd) != 0 => {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.capture = hwnd;
            if let Some(w) = shared.gui.window_mut(hwnd) {
                w.control.pressed = wparam != 0;
            }
            0
        }
        LBCB_ENDTRACK if combo_of(ctx, hwnd) != 0 => {
            {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(hwnd) else { return 0 };
                w.control.pressed = false;
                if std::mem::take(&mut w.control.dropped) && wparam == 0 {
                    w.control.selected = w.control.drop_selected;
                }
            }
            redraw(ctx, hwnd);
            0
        }
        user::WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | user::WM_LBUTTONUP if combo_dropped(ctx, combo_of(ctx, hwnd)) => {
            combo_list_tracks(ctx, memory, hwnd, combo_of(ctx, hwnd), msg, lparam)
        }
        // The capture taken from a dropped list: it tells the combo
        // (LBN_SELCANCEL), which closes it with its item chosen.
        user::WM_CAPTURECHANGED if combo_dropped(ctx, combo_of(ctx, hwnd)) => {
            let combo = combo_of(ctx, hwnd);
            if ctx.shared.borrow().gui.capture != hwnd {
                send(ctx, memory, combo, WM_COMMAND, make_long(COMBO_LIST_ID as i32, LBN_SELCANCEL as i32), hwnd);
            }
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // (A combo box's list leaves the focus with the combo box:
            // its edit, when it has one, #861.)
            let takes = match combo_of(ctx, hwnd) {
                0 => hwnd,
                combo => match edit_of(ctx, combo) {
                    0 => combo,
                    edit => edit,
                },
            };
            if ctx.shared.borrow().gui.focus_hwnd != takes {
                set_focus(ctx, memory, takes);
            }
            let index = {
                let shared = ctx.shared.borrow();
                let w = shared.gui.window(hwnd);
                w.map(|w| lb_item_from_point(w, hi(lparam))).unwrap_or(-1)
            };
            let count = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| w.control.items.len() as i32)
                .unwrap_or(0);
            if index >= 0 && index < count {
                let multi = {
                    let mut shared = ctx.shared.borrow_mut();
                    match shared.gui.window_mut(hwnd).filter(|w| lb_multi(w)) {
                        Some(w) => {
                            lb_multi_click(w, index as usize, wparam);
                            true
                        }
                        None => false,
                    }
                };
                if multi {
                    redraw(ctx, hwnd);
                } else {
                    list_message(ctx, memory, hwnd, 0x0186, index as u32, 0, true);
                    list_message(ctx, memory, hwnd, 0x019C, index as u32, 0, true);
                }
                if window_style(ctx, hwnd) & 0x1 != 0 {
                    notify_parent(ctx, memory, hwnd, LBN_SELCHANGE);
                    if msg == WM_LBUTTONDBLCLK {
                        notify_parent(ctx, memory, hwnd, LBN_DBLCLK);
                    }
                }
            }
            0
        }
        // (Typing over a combo box's list is the combo's.)
        WM_CHAR => {
            if combo_of(ctx, hwnd) == 0 {
                let (unit, now) = (edit_layout::char_unit(ctx, hwnd, wparam), ctx.shared.borrow().ticks());
                list_keys::list_char(ctx, memory, hwnd, unit, now);
            }
            0
        }
        WM_KEYDOWN => {
            let selected = ctx.shared.borrow().gui.window(hwnd).map_or(-1, |w| w.control.selected);
            if window_style(ctx, hwnd) & (LBS_MULTIPLESEL | LBS_EXTENDEDSEL) == LBS_MULTIPLESEL && ctx.shared.borrow().gui.window(hwnd).is_some_and(lb_multi) {
                return multiple_sel_key(ctx, memory, hwnd, wparam);
            }
            // (A list of several selected says LBN_SELCHANGE at its ends
            // too, #2953.)
            let (next, multi) = match ctx.shared.borrow().gui.window(hwnd).map(|w| (list_keys::key_target(w, wparam), lb_multi(w))) {
                Some((Some(next), multi)) => (next, multi),
                _ => return 0,
            };
            if next != selected || multi {
                lb_select(ctx, hwnd, next);
                list_message(ctx, memory, hwnd, 0x019C, next as u32, 0, true);
                if window_style(ctx, hwnd) & 0x1 != 0 {
                    notify_parent(ctx, memory, hwnd, LBN_SELCHANGE);
                }
            }
            0
        }
        // (LBN_SETFOCUS and LBN_KILLFOCUS, with LBS_NOTIFY; a combo box's
        // list has no parent to tell.)
        WM_SETFOCUS | WM_KILLFOCUS => {
            if window_style(ctx, hwnd) & 0x1 != 0 && combo_of(ctx, hwnd) == 0 {
                notify_parent(ctx, memory, hwnd, if msg == WM_SETFOCUS { LBN_SETFOCUS } else { LBN_KILLFOCUS });
            }
            redraw(ctx, hwnd);
            0
        }
        WM_GETDLGCODE => 0x1 | 0x80,
        // WM_SETREDRAW is the list box's own: its WS_VISIBLE stays, where
        // DefWindowProc's takes it (#2303, vis2303.c `controls`).
        crate::win32::user::WM_SETREDRAW => 0,
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
#[path = "list_box_hscroll_tests.rs"]
mod hscroll_tests;
