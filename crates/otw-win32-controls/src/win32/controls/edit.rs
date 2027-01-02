//! The EDIT class: painting, the caret, editing and its window procedure.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::edit_keys::scrolled_told;
use crate::win32::GuestMemoryAt;

/// The row of `lines` holding byte `index`.
pub(super) fn line_of(lines: &[(usize, usize)], index: usize) -> usize {
    // (An index between two lines, a line break's second character, is
    // of the line it ends: Windows' edit says the place of the "\n" of
    // "ab.\r\ncd!" is the first line's end, #862, run 50366315121. One
    // where a line is broken to the edit's width is the next line's
    // first, #2261.)
    lines.partition_point(|(s, _)| *s <= index).saturating_sub(1)
}

/// Keeps a multiline edit's first shown line in range and its vertical
/// scroll bar (WS_VSCROLL) in step with it. Its horizontal one
/// (WS_HSCROLL) is 0..0 with a page of 1, unavailable, as Windows' is
/// while the widest line fits (#2012, `bars2012.c`): OTW's edit follows
/// the caret and has nothing for that bar to scroll.
pub(super) fn edit_sync_scroll(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(w) = shared.gui.window(hwnd) else {
        return;
    };
    if w.style & 0x4 == 0 {
        return;
    }
    let count = window_edit_lines(&shared, w).len() as i32;
    let visible = (client_size(w).1 / edit_font(&shared, w).height).max(1);
    let Some(w) = shared.gui.window_mut(hwnd) else {
        return;
    };
    w.control.scroll_line = w.control.scroll_line.clamp(0, (count - visible).max(0));
    let bars = [(user::WS_HSCROLL, (0, 0, 0, 1)), (user::WS_VSCROLL, (0, count - 1, w.control.scroll_line, visible as u32))];
    for (index, (style, bar)) in bars.into_iter().enumerate() {
        if w.style & style != 0 {
            w.ensure_scroll_info();
            if w.scroll[index] != bar {
                w.scroll[index] = bar;
                w.nc_dirty = true;
            }
        }
    }
}

pub(super) fn edit_paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    let (cw, ch) = client_size(&window);
    let readonly = window.style & 0x800 != 0;
    let message = if readonly || window.disabled {
        WM_CTLCOLORSTATIC
    } else {
        WM_CTLCOLOREDIT
    };
    select_font(ctx, hwnd, hdc);
    let (text_color, _, mut fill) = control_colors(ctx, memory, hwnd, message, hdc);
    if let Some(color) = rich_background(&window) {
        fill = gfx::Fill::Solid(color);
    }
    // (ES_NOHIDESEL: the selection shown without the focus too.)
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd || window.style & 0x100 != 0;
    let layout = EditLayout::of(&ctx.shared.borrow(), &window);
    let font = &layout.font;
    let display = &layout.display;
    let (selection_start, selection_end) = {
        let (a, b) = (window.control.anchor.min(display.len()), window.control.caret.min(display.len()));
        (a.min(b), a.max(b))
    };
    let text_rgb = if window.disabled { sys_color(17) } else { gfx::colorref_to_rgb(text_color) };
    // The shown lines as runs of one colour: (x, y, UTF-16 units, rgb,
    // selected, width). A tab, whose width is the way to its stop, is one
    // of its own.
    let units = &layout.units;
    #[allow(clippy::type_complexity)]
    let mut runs: Vec<(i32, i32, Vec<u16>, gfx::Rgb, bool, i32)> = Vec::new();
    // Lines drawn as Uniscribe's: (x, y, the line, rgb, the columns the
    // piece is cut to, the selection's background columns).
    #[allow(clippy::type_complexity)]
    let mut shaped: Vec<(i32, i32, Vec<u16>, gfx::Rgb, (i32, i32), Option<(i32, i32)>)> = Vec::new();
    for (row, &(start, end)) in layout.lines.iter().enumerate().skip(layout.scroll_line) {
        let y = layout.y + (row - layout.scroll_line) as i32 * font.height;
        if y > ch {
            break;
        }
        // (The line's characters in the order they show: a
        // right-to-left paragraph's reordered, #862.)
        let cells: Vec<(usize, u16)> = match layout.visual(row) {
            Some(order) => order.into_iter().map(|(at, unit, _)| (at, unit)).collect(),
            None => (start..end).map(|at| (at, units[at])).collect(),
        };
        let is_selected = |at: usize| focused && at >= selection_start && at < selection_end;
        let mut x = layout.line_x(row);
        if layout.row(row).is_some() {
            // Uniscribe's line (#884): drawn whole for each piece of one
            // colour, cut to the piece. The selection's background runs
            // from the caret place before its first character to the one
            // after its last, and a pixel on (Windows: "AVATAR To office"
            // selected from 3 to 16 is highlighted from 37 to 135, the
            // text from 7), inside the formatting rectangle.
            let (from, to) = (selection_start.clamp(start, end), selection_end.clamp(start, end));
            let line = units[start..end].to_vec();
            let (rect_left, rect_right) = (edit_margins(&window).0, cw - edit_margins(&window).1);
            if let (Some(placed), true) = (layout.row(row), focused && from < to) {
                let (left, right) = (x + placed.leading(from - start), x + placed.x(to - start));
                shaped.push((x, y, line.clone(), text_rgb, (0, left), None));
                shaped.push((x, y, line.clone(), sys_color(14), (left, right), Some((left.max(rect_left), (right + 1).min(rect_right + 1)))));
                shaped.push((x, y, line, text_rgb, (right, cw), None));
            } else {
                shaped.push((x, y, line, text_rgb, (0, cw), None));
            }
            continue;
        }
        let (mut index, left) = (0, x);
        while index < cells.len() {
            let selected = is_selected(cells[index].0);
            let (mut stop, mut width, mut text) = (index, 0, Vec::new());
            while stop < cells.len() && is_selected(cells[stop].0) == selected {
                let tab = cells[stop].1 == u16::from(b'\t');
                if tab && stop > index {
                    break;
                }
                width += font.advance_at(units, cells[stop].0, x - left + width);
                text.push(cells[stop].1);
                stop += 1;
                if tab {
                    break;
                }
            }
            runs.push((x, y, text, if selected { sys_color(14) } else { text_rgb }, selected, width));
            x += width;
            index = stop;
        }
    }
    let mut lacking: Vec<(i32, i32, Vec<u16>, gfx::Rgb)> = Vec::new();
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let device = dctx.rect(0, 0, cw, ch);
        target.fill_rect(device, &fill, gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
        if window.control.border {
            // (Its WS_BORDER line, which it draws in its client area:
            // #862.)
            let frame = gfx::Fill::Solid(sys_color(6));
            for (left, top, right, bottom) in [(0, 0, cw, 1), (0, ch - 1, cw, ch), (0, 0, 1, ch), (cw - 1, 0, cw, ch)] {
                target.fill_rect(dctx.rect(left, top, right, bottom), &frame, gfx::R2_COPYPEN, (0, 0), dctx.mono);
            }
        }
        for (_, y, _, _, _, selection) in &shaped {
            if let Some((left, right)) = selection {
                target.fill_rect(dctx.rect(*left, *y, *right, *y + font.height), &gfx::Fill::Solid(sys_color(13)), gfx::R2_COPYPEN, (0, 0), dctx.mono);
            }
        }
        for (x, y, run, rgb, selected, width) in &runs {
            // (In a mirrored window a line ends at the mirrored point, its
            // characters left to right, as ExtTextOut draws it, its
            // selected and unselected pieces in their order: from that
            // point it ran off the edit's right edge, #811.)
            let width = *width;
            let line = runs.iter().filter(|r| r.1 == *y);
            let line_x = line.clone().map(|r| r.0).min().unwrap_or(*x);
            let line_end = line.map(|r| r.0 + r.5).max().unwrap_or(*x + width);
            let (line_left, sy) = dctx.text_left(line_x, *y, 0, line_end - line_x);
            let sx = line_left + (*x - line_x);
            if *selected {
                target.fill_rect(Rect::new(sx, sy, sx + width, sy + font.height), &gfx::Fill::Solid(sys_color(13)), gfx::R2_COPYPEN, (0, 0), dctx.mono);
            }
            if !font.truetype {
                // The bitmap face, a character at a time (tabs to their
                // stops); what the code page lacks from the TrueType font
                // standing in for it, after (#696).
                let mut pen = sx;
                for (index, byte) in crate::win32::unicode::ansi_per_unit(run).into_iter().enumerate() {
                    let unit = run[index];
                    if font.lacks(unit) {
                        if !(0xDC00..0xE000).contains(&unit) {
                            let end = if (0xD800..0xDC00).contains(&unit) { (index + 2).min(run.len()) } else { index + 1 };
                            lacking.push((*x + (pen - sx), *y, run[index..end].to_vec(), *rgb));
                        }
                    } else if byte != b'\t' {
                        gfx::draw_text(target, font.face, pen, sy, &[byte], *rgb, false);
                    }
                    pen += font.unit_advance(run, index);
                }
            }
        }
    });
    for (x, y, piece, rgb) in &lacking {
        crate::win32::ttfont::draw_text_at(ctx, memory, hdc, *x, *y, piece, gfx::rgb_to_colorref(*rgb));
    }
    for (x, y, line, rgb, (left, right), _) in &shaped {
        if left < right {
            gdi::draw_text_line(ctx, memory, hdc, *x, *y, line, gfx::rgb_to_colorref(*rgb), Some(Rect::new(*left, *y, *right, *y + font.height)));
        }
    }
    if font.truetype {
        // The TrueType face as ExtTextOut draws it, each piece of text
        // between tabs where it was measured.
        for (x, y, run, rgb, _, _) in runs.iter().filter(|run| run.2 != [u16::from(b'\t')]) {
            crate::win32::ttfont::draw_text_at(ctx, memory, hdc, *x, *y, run, gfx::rgb_to_colorref(*rgb));
        }
    }
    // (Its caret is the system caret, which the desktop draws and
    // blinks over it, #630: `edit_place_caret`.)
}

pub fn edit_set_text(ctx: &ApiContext, hwnd: u32, units: Vec<u16>) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(w) = shared.gui.window_mut(hwnd) {
        w.control.caret = 0;
        w.control.anchor = 0;
        w.control.scroll_line = 0;
        w.control.scroll_x = 0;
        // (In its style's case, as new text: nothing to undo, not
        // modified, #2261.)
        w.control.edit.undo = None;
        w.control.modified = false;
        let units = edit_cased(w.style, units);
        set_edit_units(w, units);
    }
    drop(shared);
    edit_sync_scroll(ctx, hwnd);
}

/// Scrolls an edit to show its caret: a multiline edit by lines, a
/// single-line one sideways (`EditLayout::scrolled_to`).
pub(super) fn edit_scroll_to_caret(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(w) = shared.gui.window(hwnd) else {
        return;
    };
    if w.style & 0x4 == 0 {
        let layout = EditLayout::of(&shared, w);
        let scrolled = layout.scrolled_to(w.control.caret.min(w.text.len()), w.control.scroll_x.max(0));
        if let Some(w) = shared.gui.window_mut(hwnd) {
            w.control.scroll_x = scrolled;
        }
        return;
    }
    let font = edit_font(&shared, w);
    let (_, ch) = client_size(w);
    let visible = (ch / font.height).max(1);
    let caret = w.control.caret.min(w.text.len());
    let line = line_of(&edit_lines_in(&font, w), caret) as i32;
    let Some(w) = shared.gui.window_mut(hwnd) else {
        return;
    };
    if line < w.control.scroll_line {
        w.control.scroll_line = line;
    } else if line >= w.control.scroll_line + visible {
        w.control.scroll_line = line - visible + 1;
    }
    drop(shared);
    edit_sync_scroll(ctx, hwnd);
}

pub(super) fn edit_hit(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> usize {
    let shared = ctx.shared.borrow();
    let Some(w) = shared.gui.window(hwnd) else {
        return 0;
    };
    EditLayout::of(&shared, w).hit(x, y).0
}

fn edit_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    // A Unicode edit's buffer holds WCHARs (#678), an ANSI one's bytes.
    let (wide, text) = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| {
            if w.wide_created {
                let units = edit_units(w);
                let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).chain([0, 0]).collect();
                (true, bytes)
            } else {
                (false, w.text.clone())
            }
        })
        .unwrap_or_default();
    let existing = ctx.shared.borrow().gui.window(hwnd).and_then(|w| {
        w.props
            .iter()
            .find(|(k, _)| k == "otw_edithandle")
            .map(|(_, v)| *v)
    });
    let needed = text.len() as u32 + if wide { 0 } else { 1 };
    // As on Windows, a moveable local block (LMEM_MOVEABLE): the program
    // LocalLocks it for the text, and may LocalReAlloc it (#661).
    let heap = ctx.shared.borrow().heap.same();
    let handle = match existing {
        Some(handle) if heap.global_data(handle).is_some_and(|(_, size)| size >= needed) => handle,
        other => {
            if let Some(old) = other {
                heap.global_free(old);
            }
            let handle = crate::win32::kernel32::global_alloc(ctx, memory, false, 0x42, needed.max(256) * 2);
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.props.retain(|(k, _)| k != "otw_edithandle");
                w.props.push(("otw_edithandle".into(), handle));
            }
            handle
        }
    };
    if let Some((data, _)) = heap.global_data(handle) {
        if wide {
            let _ = memory.write_bytes(data, &text);
        } else {
            let _ = write_cstr(memory, data, &text);
        }
    }
    handle
}

/// The built-in EDIT's window procedure. Like Windows' it owns the
/// system caret while it has the focus (#621): at its insertion point
/// (the moving end of a selection), its font's height, and given up when
/// the focus goes; it draws no caret of its own, the desktop draws and
/// blinks the system one (#630), so GetCaretPos and GetGUIThreadInfo answer for it
/// (clipboard history's panel opens by it, a magnifier follows it).
pub(super) fn edit_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    // A combo box's edit hands the combo's keys to it (F4, Up, Down;
    // Enter and Escape for its dropped list or a ComboBoxEx): the combo's
    // own procedure, as Windows' edit calls it (#861).
    // Windows (#861, run 50479193008): Enter and Escape come to the
    // combo as the edit gets their WM_CHAR (a ComboBoxEx has the edit's
    // key itself).
    // (A ComboBoxEx32's Edit is a plain one in its ComboBox; the control
    // has its keys, #2362.)
    let combo = match combo_of(ctx, hwnd) {
        _ if !matches!(msg, WM_KEYDOWN | WM_CHAR) => 0,
        0 => super::combo_ex_inner::edit_holder(ctx, hwnd).unwrap_or(0),
        combo => combo,
    };
    if combo != 0 {
        let extended = ctx.shared.borrow().gui.window(combo).is_some_and(|w| w.is_control("ComboBoxEx32"));
        match (msg, wparam) {
            (WM_KEYDOWN, 0x73 | 0x26 | 0x28) => return combo_own_proc(ctx, memory, combo, msg, wparam, lparam),
            (WM_KEYDOWN, 0x0D | 0x1B) if extended => return combo_ex_proc(ctx, memory, combo, msg, wparam, lparam),
            (WM_CHAR, 0x0D | 0x1B) if !extended => return combo_proc(ctx, memory, combo, WM_KEYDOWN, wparam, lparam),
            _ => {}
        }
    }
    let result = edit_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    match msg {
        WM_KILLFOCUS => {
            user::destroy_caret(ctx, hwnd);
        }
        // What moves nothing.
        WM_PAINT | WM_ERASEBKGND | WM_GETTEXT | WM_GETTEXTLENGTH | WM_NCHITTEST | WM_GETDLGCODE | WM_GETFONT => {}
        WM_MOUSEMOVE if ctx.shared.borrow().gui.capture != hwnd => {}
        _ => edit_place_caret(ctx, hwnd),
    }
    result
}

/// Put the system caret where a focused edit control's insertion point
/// shows (client coordinates), creating it for the control if another
/// window had it.
pub(super) fn edit_place_caret(ctx: &ApiContext, hwnd: u32) {
    let place = {
        let shared = ctx.shared.borrow();
        if shared.gui.focus_hwnd != hwnd {
            return;
        }
        let Some(w) = shared.gui.window(hwnd) else { return };
        let layout = EditLayout::of(&shared, w);
        let (mut x, y) = layout.caret_position(w);
        if !layout.multiline && layout.row(0).is_some() {
            // (A single-line edit keeps its caret 3 inside its
            // formatting rectangle's right edge: Windows, #884, run
            // 50471923468: a right-aligned line that ends at the edge,
            // 293, has the caret after it at 290; in a rectangle to 83
            // the places 81, 82 and 83 have it at 80.)
            x = x.min(client_size(w).0 - edit_margins(w).1 - 3);
        }
        (x, y, layout.font.height)
    };
    let (x, y, height) = place;
    let new = ctx.shared.borrow().gui.caret.0 != hwnd || ctx.shared.borrow().gui.caret.4 != height;
    if new {
        user::create_caret(ctx, hwnd, 0, 1, height);
        user::set_caret_pos(ctx, x, y);
        user::show_caret(ctx, hwnd, true);
    } else {
        user::set_caret_pos(ctx, x, y);
    }
}

fn edit_window_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    let style = window_style(ctx, hwnd);
    let multiline = style & 0x4 != 0;
    let readonly = style & 0x800 != 0;
    match msg {
        // WM_PAINT with a DC in wParam: drawn into that DC, the window
        // left invalid, as Windows' edit does (#1878: winscp1878.c's
        // `wmpaint-dc` lines). The Delphi VCL paints a double-buffered
        // control so, into its memory DC, which it then copies to the
        // window it has validated: WinSCP's Port number field, drawn into
        // the window instead and cut to its empty update region, showed
        // nothing.
        WM_PAINT if wparam != 0 => {
            edit_paint(ctx, memory, hwnd, wparam);
            0
        }
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            edit_paint(ctx, memory, hwnd, hdc);
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        // CreateWindowEx's text, for a window of a class of the program's
        // that hands its messages on to the edit's procedure (Delphi's
        // TNewEdit, #2717); one of the class "Edit" has it already.
        user::WM_NCCREATE => {
            let result = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            let given = ctx.shared.borrow().gui.window(hwnd).filter(|w| !w.class.eq_ignore_ascii_case("edit")).map(|w| w.title.encode_utf16().collect());
            match given {
                Some(units) => edit_set_text(ctx, hwnd, units),
                // (Its bars' ranges, before anything is painted.)
                None => edit_sync_scroll(ctx, hwnd),
            }
            result
        }
        WM_SETTEXT => {
            // (A W caller's text whole, #668; at its whole address, a
            // 64-bit program's may be above 4 GiB, #2076.)
            let text = crate::kernel::memory::read_long_cstr_at(memory, crate::win32::x64::message_lparam(ctx, msg, wparam, lparam));
            let units = edit_text_units(ctx, hwnd, &text);
            edit_set_text(ctx, hwnd, units);
            redraw(ctx, hwnd);
            // (A combo box's edit set so tells nobody: the combo's parent
            // gets no CBN_EDITCHANGE, Windows, #861; nor does a multiline
            // edit, #2261.)
            if combo_of(ctx, hwnd) == 0 && !multiline {
                notify_parent(ctx, memory, hwnd, EN_UPDATE);
                notify_parent(ctx, memory, hwnd, EN_CHANGE);
            }
            1
        }
        // (A single-line edit made with text tells its parent of it, as
        // Windows' does, #2261, #2242.)
        user::WM_CREATE => {
            let result = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            let given = ctx.shared.borrow().gui.window(hwnd).filter(|w| !w.text.is_empty()).map(edit_units);
            if let Some(units) = given {
                edit_set_text(ctx, hwnd, units);
                if !multiline && combo_of(ctx, hwnd) == 0 {
                    notify_parent(ctx, memory, hwnd, EN_UPDATE);
                    notify_parent(ctx, memory, hwnd, EN_CHANGE);
                }
            }
            result
        }
        WM_GETTEXT => {
            let (text, units) = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).map(|w| edit_given(&shared, w)).unwrap_or_default()
            };
            if wparam == 0 {
                return 0;
            }
            let (mut text, mut units) = (text, units);
            text.truncate(wparam as usize - 1);
            units.truncate(text.len());
            let _ = crate::win32::write_cstr_at(memory, crate::win32::x64::message_lparam(ctx, msg, wparam, lparam), &text);
            // (The UTF-16 text for a W caller, #668.)
            crate::win32::unicode::wide_reply(ctx, &text, &units);
            text.len() as u32
        }
        WM_GETTEXTLENGTH => {
            let shared = ctx.shared.borrow();
            shared.gui.window(hwnd).map_or(0, |w| edit_given(&shared, w).0.len() as u32)
        }
        // (The focus leaves the selection as it was: what selects an
        // edit's whole text is the dialog whose focus moves to it,
        // `dialog_focus`, #2261.)
        WM_SETFOCUS => {
            redraw(ctx, hwnd);
            notify_parent(ctx, memory, hwnd, EN_SETFOCUS);
            1
        }
        WM_KILLFOCUS => {
            redraw(ctx, hwnd);
            notify_parent(ctx, memory, hwnd, EN_KILLFOCUS);
            1
        }
        // A double click selects the word it is on, the spaces after it
        // too (#2261).
        WM_LBUTTONDBLCLK if style & 0x20 == 0 => {
            let index = edit_hit(ctx, hwnd, lo(lparam), hi(lparam));
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                (w.control.anchor, w.control.caret) = edit_keys::word_around(&edit_units(w), index);
            }
            redraw(ctx, hwnd);
            1
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            set_focus(ctx, memory, hwnd);
            let index = edit_hit(ctx, hwnd, lo(lparam), hi(lparam));
            let shift = ctx.shared.borrow().gui.keys[0x10] & 0x80 != 0;
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.caret = index;
                w.control.edit.line_end = None;
                if !shift {
                    w.control.anchor = index;
                }
            }
            ctx.shared.borrow_mut().gui.capture = hwnd;
            redraw(ctx, hwnd);
            1
        }
        WM_MOUSEMOVE => {
            if ctx.shared.borrow().gui.capture == hwnd && wparam & 1 != 0 {
                let index = edit_hit(ctx, hwnd, lo(lparam), hi(lparam));
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.caret = index;
                }
                redraw(ctx, hwnd);
            }
            0
        }
        WM_LBUTTONUP => {
            if ctx.shared.borrow().gui.capture == hwnd {
                ctx.shared.borrow_mut().gui.capture = 0;
            }
            1
        }
        // A key held while the program was busy: the character typed (or
        // Backspace deleting) as many times as the count says, each telling
        // the parent (windows-oracle altmenu2286.c, #2287).
        WM_CHAR if lparam & 0xFFFF > 1 && (wparam >= 0x20 || matches!(wparam, 0x08 | 0x09 | 0x0D)) => {
            for _ in 0..lparam & 0xFFFF {
                if ctx.shared.borrow().gui.window(hwnd).is_none() {
                    break;
                }
                edit_proc(ctx, memory, hwnd, msg, wparam, lparam & 0xFFFF_0000 | 1);
            }
            1
        }
        WM_CHAR => {
            if readonly && wparam != 0x03 && wparam != 0x01 {
                return 1;
            }
            let ch = char_unit(ctx, hwnd, wparam);
            // (An ANSI control's text in the code page typed in, #696.)
            edit_take_code_page(ctx, hwnd, crate::win32::unicode::input_code_page(ctx));
            match ch {
                0x08 => {
                    let empty_selection = ctx
                        .shared
                        .borrow()
                        .gui
                        .window(hwnd)
                        .map(|w| w.control.caret == w.control.anchor)
                        .unwrap_or(true);
                    if empty_selection {
                        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                            let caret = w.control.caret.min(w.text.len());
                            let back = if caret >= 2 && (&w.text[caret - 2..caret] == b"\r\n" || pair_at(&edit_units(w), caret - 2)) {
                                2
                            } else {
                                1
                            };
                            w.control.anchor = caret.saturating_sub(back);
                        }
                    }
                    edit_change(ctx, memory, hwnd, &[], Change::Deleted);
                }
                // (Ctrl+Enter's 0x0A too, which a dialog does not keep.)
                0x0D | 0x0A => {
                    if multiline
                        && (style & 0x1000 != 0
                            || ch == 0x0A
                            || ctx
                                .shared
                                .borrow()
                                .gui
                                .window(hwnd)
                                .map(|w| w.parent)
                                .map(|p| !is_dialog(ctx, p))
                                .unwrap_or(true))
                    {
                        edit_change(ctx, memory, hwnd, &[0x0D, 0x0A], Change::Typed);
                    }
                }
                0x09 => {
                    if multiline {
                        edit_change(ctx, memory, hwnd, &[0x09], Change::Typed);
                    }
                }
                // Ctrl+Z.
                0x1A => {
                    edit_undo(ctx, memory, hwnd);
                }
                0x03 => {
                    edit_proc(ctx, memory, hwnd, 0x0301, 0, 0);
                }
                0x16 => {
                    edit_proc(ctx, memory, hwnd, 0x0302, 0, 0);
                }
                0x18 => {
                    edit_proc(ctx, memory, hwnd, 0x0300, 0, 0);
                }
                // Ctrl+A selects all: comctl32 6's edit only, by this
                // character alone, Ctrl held or not (a WM_KEYDOWN 'A' with
                // Ctrl held does nothing); user32's (no manifest) takes
                // neither. Measured, single line, multiline and a combo
                // box's (windows-oracle ctrla2136.c, run 51767539770,
                // #2136).
                0x01 if crate::win32::uxtheme::themed(ctx) => {
                    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                        w.control.anchor = 0;
                        w.control.caret = w.text.len();
                    }
                    redraw(ctx, hwnd);
                }
                // (ES_NUMBER takes digits alone from the keyboard; what is
                // pasted or put there by the program it takes whole.)
                c if c >= 0x20 && (style & 0x2000 == 0 || (0x30..0x3A).contains(&c)) => edit_change(ctx, memory, hwnd, &[c], Change::Typed),
                _ => {}
            }
            1
        }
        // Alt+Backspace.
        user::WM_SYSKEYDOWN if wparam == 0x08 && !multiline => {
            edit_undo(ctx, memory, hwnd);
            1
        }
        WM_KEYDOWN => {
            let (shift, control) = {
                let shared = ctx.shared.borrow();
                (
                    shared.gui.keys[0x10] & 0x80 != 0,
                    shared.gui.keys[0x11] & 0x80 != 0,
                )
            };
            match wparam {
                0x21..=0x28 => edit_keys::edit_move(ctx, memory, hwnd, wparam, shift, control),
                // Shift+Insert pastes, Ctrl+Insert copies.
                0x2D if shift && !control => {
                    edit_proc(ctx, memory, hwnd, 0x0302, 0, 0);
                }
                0x2D if control && !shift => {
                    edit_proc(ctx, memory, hwnd, 0x0301, 0, 0);
                }
                0x2E if !readonly => edit_keys::edit_delete(ctx, memory, hwnd, shift, control),
                _ => {}
            }
            1
        }
        WM_GETDLGCODE => {
            // DLGC_WANTARROWS | DLGC_HASSETSEL | DLGC_WANTCHARS.
            let mut code = 0x1 | 0x8 | 0x80;
            // DLGC_WANTALLKEYS, but for Enter only with ES_WANTRETURN:
            // without it Enter in a dialog presses the default button
            // (Windows' edit hands it on to the dialog). Escape is the
            // dialog's too (Windows' edit closes it, WM_CLOSE: IDCANCEL).
            if multiline && (wparam != 0x0D || style & 0x1000 != 0) && wparam != 0x1B {
                code |= 0x4;
            }
            // (Enter and Escape are a dropped combo box's, #861.)
            if matches!(wparam, 0x0D | 0x1B) && combo_dropped(ctx, combo_of(ctx, hwnd)) {
                code |= 0x4;
            }
            code
        }
        0x00B0 => {
            // EM_GETSEL
            let (a, b) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| (w.control.anchor, w.control.caret))
                .unwrap_or((0, 0));
            let (start, end) = (a.min(b) as u32, a.max(b) as u32);
            // (The DWORDs whole as the sender gave them, #2076.)
            let (first, last) = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam);
            if first != 0 {
                let _ = memory.write_u32_at(first, start);
            }
            if last != 0 {
                let _ = memory.write_u32_at(last, end);
            }
            // MAKELONG of the two cut to 16 bits each, a LONG: a 64-bit
            // program gets it sign-extended (MAKELONG(2, 40000) as
            // 0xFFFFFFFF9C400002), as measured on Windows (edit1606.c
            // rounds g1608 and h1608, runs 51329378021 and 51331665017,
            // #1608).
            let answer = make_long(start as i32, end as i32);
            if ctx.shared.borrow().x64 {
                crate::win32::x64::give_back_exact(ctx, answer as i32 as i64 as u64);
            }
            answer
        }
        0x00B1 => {
            // EM_SETSEL, as on Windows (edit1606.c, run 51319473936,
            // #1606): a start of -1 (the low 32 bits, also in a 64-bit
            // process) leaves no selection, the caret where it is;
            // other positions are unsigned, cut at the text's end (-2,
            // -100 and 0x80000000 the end); the selection from the
            // lower to the higher, the caret at the end asked in a
            // multiline edit and at the higher in a single-line one.
            // Answers 1 either way.
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                let len = w.text.len();
                w.control.edit.line_end = None;
                if wparam as i32 == -1 {
                    w.control.anchor = w.control.caret.min(len);
                    w.control.caret = w.control.anchor;
                } else {
                    let start = (wparam as usize).min(len);
                    let end = (lparam as usize).min(len);
                    let (anchor, caret) = if multiline || start <= end { (start, end) } else { (end, start) };
                    w.control.anchor = anchor;
                    w.control.caret = caret;
                }
            }
            // (A single-line edit scrolls its caret into view, #965; a
            // multiline one stays until EM_SCROLLCARET, #1606.)
            if !multiline {
                edit_scroll_to_caret(ctx, hwnd);
            }
            redraw(ctx, hwnd);
            1
        }
        0x00B7 => {
            // EM_SCROLLCARET (a multiline edit without ES_AUTOVSCROLL
            // keeps its lines where they are, Windows, #1606).
            if !multiline || style & 0x40 != 0 {
                scrolled_told(ctx, memory, hwnd, || edit_scroll_to_caret(ctx, hwnd));
            }
            redraw(ctx, hwnd);
            u32::from(multiline)
        }
        0x00B8 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.modified as u32)
            .unwrap_or(0),
        0x00B9 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.modified = wparam != 0;
            }
            1
        }
        0x00BA => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| window_edit_lines(&ctx.shared.borrow(), w).len() as u32)
            .unwrap_or(1),
        // (EM_LINEINDEX: a single-line edit's is 0, whatever the line.)
        0x00BB if !multiline => 0,
        0x00BB => {
            let shared = ctx.shared.borrow();
            let Some(w) = shared.gui.window(hwnd) else {
                return 0;
            };
            let lines = window_edit_lines(&shared, w);
            let line = if wparam as i32 == -1 {
                line_of(&lines, w.control.caret.min(w.text.len()))
            } else {
                wparam as usize
            };
            lines.get(line).map(|(s, _)| *s as u32).unwrap_or(u32::MAX)
        }
        // EM_SETHANDLE: the whole text in the buffer (a document, often
        // far longer than a page).
        // (Only a multiline edit's text is in a buffer; with none it is
        // empty.)
        0x00BC if !multiline => 0,
        0x00BC if wparam == 0 => {
            edit_set_text(ctx, hwnd, Vec::new());
            redraw(ctx, hwnd);
            1
        }
        0x00BC => {
            // (The buffer is an HLOCAL, often LMEM_MOVEABLE: its text is
            // where the handle says, #661.) A Unicode edit's buffer holds
            // WCHARs (#678).
            let buffer = ctx.shared.borrow().heap.global_data(wparam).map_or(wparam, |(data, _)| data);
            let wide = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.wide_created);
            let units = if wide {
                crate::win32::unicode::read_long_wstr(memory, buffer)
            } else {
                edit_text_units(ctx, hwnd, &crate::kernel::memory::read_long_cstr(memory, buffer))
            };
            edit_set_text(ctx, hwnd, units);
            redraw(ctx, hwnd);
            1
        }
        0x00BD => edit_handle(ctx, memory, hwnd),
        // EM_LINELENGTH: the line's a character is in (past the text the
        // last one's); of -1, how much of the selection's lines is not
        // selected. A single line's is the whole text's (#2261).
        0x00C1 => {
            let shared = ctx.shared.borrow();
            let Some(w) = shared.gui.window(hwnd) else {
                return 0;
            };
            let lines = window_edit_lines(&shared, w);
            if multiline && wparam as i32 == -1 {
                let (start, end) = edit_selection(w);
                let (first, last) = (lines[line_of(&lines, start)], lines[line_of(&lines, end)]);
                return (start - first.0 + last.1.saturating_sub(end)) as u32;
            }
            let (start, end) = lines[line_of(&lines, wparam as usize)];
            (end - start) as u32
        }
        0x00C2 => {
            // (Whole, #2076.)
            let text = crate::kernel::memory::read_long_cstr_at(memory, crate::win32::x64::message_lparam(ctx, msg, wparam, lparam));
            let units = edit_text_units(ctx, hwnd, &text);
            edit_change(ctx, memory, hwnd, &units, if wparam != 0 { Change::Replaced } else { Change::ReplacedForGood });
            1
        }
        0x00C4 => {
            let (start, end) = {
                let shared = ctx.shared.borrow();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                // (Any line of a single-line edit's is its text.)
                window_edit_lines(&shared, w)
                    .get(if multiline { wparam as usize } else { 0 })
                    .copied()
                    .unwrap_or((0, 0))
            };
            // (The buffer whole, #2076.)
            let buffer = crate::win32::x64::message_lparam(ctx, msg, wparam, lparam);
            let max = memory
                .read_bytes_at(buffer, 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .unwrap_or(0) as usize;
            let (text, units) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| (w.text[start..end].to_vec(), edit_units(w)[start..end].to_vec()))
                .unwrap_or_default();
            let length = text.len().min(max);
            let _ = memory.write_bytes_at(buffer, &text[..length]);
            crate::win32::unicode::wide_reply(ctx, &text[..length], &units[..length]);
            length as u32
        }
        0x00C5 => {
            edit_set_limit(ctx, hwnd, wparam);
            1
        }
        // EM_CANUNDO, EM_UNDO and WM_UNDO, EM_EMPTYUNDOBUFFER.
        0x00C6 => ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| u32::from(w.control.edit.undo.is_some())),
        0x00C7 | 0x0304 => edit_undo(ctx, memory, hwnd),
        0x00CD => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.edit.undo = None;
            }
            1
        }
        // EM_FMTLINES: a multiline edit's soft line breaks in the text it
        // gives, or not; answers which.
        0x00C8 if multiline => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.edit.soft_breaks = wparam != 0;
            }
            u32::from(wparam != 0)
        }
        0x00C8 => 0,
        // EM_SCROLL: MAKELONG(the lines it went, TRUE), or 0.
        0x00B5 => edit_keys::edit_scroll(ctx, memory, hwnd, wparam),
        0x00C9 => {
            let shared = ctx.shared.borrow();
            let Some(w) = shared.gui.window(hwnd) else {
                return 0;
            };
            // (EM_LINEFROMCHAR of -1: the line the selection starts in;
            // comctl32 6's edit, the caret's.)
            let index = if wparam as i32 == -1 && shared.uxtheme.themed {
                w.control.caret
            } else if wparam as i32 == -1 {
                edit_selection(w).0
            } else {
                wparam as usize
            };
            line_of(&window_edit_lines(&shared, w), index.min(w.text.len())) as u32
        }
        // EM_SETTABSTOPS: the stops in dialog units, one for all of them
        // or each; none, the usual ones.
        0x00CB if multiline => {
            let at = crate::win32::x64::message_lparam(ctx, msg, wparam, lparam);
            let bytes = if wparam == 0 { Some(Vec::new()) } else { memory.read_bytes_at(at, (wparam as usize).min(1024) * 4) };
            let Some(bytes) = bytes else { return 0 };
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.edit.tabs = bytes.chunks_exact(4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            }
            1
        }
        0x00CB => 0,
        0x00CC => {
            // (The character of the sender's form, as a WM_CHAR's.)
            let unit = if wparam == 0 { 0 } else { char_unit(ctx, hwnd, wparam) };
            edit_set_password(ctx, hwnd, unit);
            1
        }
        0x00D2 => {
            let shared = ctx.shared.borrow();
            shared.gui.window(hwnd).and_then(|w| edit_password(&shared, w)).map_or(0, u32::from)
        }
        // EM_SETMARGINS: EC_LEFTMARGIN, EC_RIGHTMARGIN, the widths in
        // lParam; EC_USEFONTINFO (as a width, or as wParam) the font's.
        0x00D3 => {
            {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                // (#862, Windows Server 2022 and 2025, run 50366315121:
                // a raster font's EC_USEFONTINFO margin is none, a
                // TrueType one's `font_margins`; EC_USEFONTINFO as wParam
                // is both flags, the widths still lParam's: with 0 there
                // Arial's 4 and 4 become 0 and 0.)
                let current = edit_set_margins(w);
                let default = font_margins(&edit_font(&shared, w), edit_room(w), current).unwrap_or((0, 0));
                let (flags, left, right) = (wparam, lparam & 0xFFFF, lparam >> 16);
                let side = |flag: u32, value: u32, current: i32, default: i32| match (flags & flag != 0, value) {
                    (false, _) => current,
                    (true, 0xFFFF) => default,
                    (true, value) => value as i32,
                };
                let margins = (side(1, left, current.0, default.0), side(2, right, current.1, default.1));
                if let Some(w) = shared.gui.window_mut(hwnd) {
                    w.control.margins = Some(margins);
                    // (A rectangle EM_SETRECT set moves in by what the
                    // margins grew: Windows, #1878.)
                    if let Some(rect) = w.control.format_rect.as_mut() {
                        rect.left += margins.0 - current.0;
                        rect.right -= margins.1 - current.1;
                    }
                }
            }
            edit_sync_scroll(ctx, hwnd);
            redraw(ctx, hwnd);
            0
        }
        // EM_GETMARGINS: MAKELONG(left, right).
        0x00D4 => ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| {
            let (left, right) = edit_set_margins(w);
            make_long(left, right)
        }),
        // EM_POSFROMCHAR: the character's top-left in the client area,
        // or -1 past the last character.
        0x00D6 => {
            let shared = ctx.shared.borrow();
            let Some(w) = shared.gui.window(hwnd) else {
                return u32::MAX;
            };
            if wparam as usize >= w.text.len() {
                return u32::MAX;
            }
            let layout = EditLayout::of(&shared, w);
            let (x, y) = layout.position(wparam as usize);
            // (A single-line edit's says y 0, whatever its formatting
            // rectangle's top: Windows, #844, run 50324295889.)
            make_long(x, if layout.multiline { y } else { 0 })
        }
        // EM_CHARFROMPOS: the character nearest a client point and its
        // line, MAKELONG(character, line).
        0x00D7 => {
            let shared = ctx.shared.borrow();
            let Some(w) = shared.gui.window(hwnd) else {
                return 0;
            };
            let (index, line) = EditLayout::of(&shared, w).hit(lparam as u16 as i16 as i32, (lparam >> 16) as u16 as i16 as i32);
            make_long(index as i32, line as i32)
        }
        // EM_SETRECT, EM_SETRECTNP (no redraw): a multiline edit's
        // formatting rectangle, which a single-line edit ignores. As
        // Windows (#1878: scripts/windows-oracle/winscp1878.c, Server 2025
        // and 2022): the rectangle given, its border's inset in from the
        // sides, and from the top and bottom when it is a line and the two
        // insets high; the margins not applied (EM_SETMARGINS later moves
        // it in by what they grow); NULL, and the next WM_SIZE, give back
        // the client area's; one relative to the current (wParam 1)
        // changes nothing there. Delphi's TUpDownEdit (WinSCP's Port
        // number field) ends its right-aligned text left of its arrows so.
        0x00B3 | 0x00B4 => {
            // (The RECT whole, #2082.)
            let given = crate::win32::x64::message_lparam(ctx, msg, wparam, lparam);
            {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                if w.style & 0x4 == 0 || wparam != 0 {
                    return 0;
                }
                let inset = edit_inset(w);
                let height = edit_font(&shared, w).height;
                let rect = gdi::read_rect_at(memory, given);
                let rect = rect.map(|r| {
                    let down = if r.bottom - r.top >= height + 2 * inset { inset } else { 0 };
                    Rect::new(r.left + inset, r.top + down, r.right - inset, r.bottom - down)
                });
                if let Some(w) = shared.gui.window_mut(hwnd) {
                    w.control.format_rect = rect;
                }
            }
            edit_sync_scroll(ctx, hwnd);
            if msg == 0x00B3 {
                redraw(ctx, hwnd);
            }
            0
        }
        // EM_GETRECT: the formatting rectangle, inside the margins.
        0x00B2 => {
            let rect = {
                let shared = ctx.shared.borrow();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                let layout = EditLayout::of(&shared, w);
                let ch = client_size(w).1;
                let (left, right) = edit_rect_x(w);
                if let Some(rect) = w.control.format_rect.filter(|_| layout.multiline) {
                    // (The RECT whole, #2082.)
                    let _ = gdi::write_rect_at(memory, crate::win32::x64::message_lparam(ctx, msg, wparam, lparam), rect);
                    return 0;
                }
                // (A multiline one's ends with its last whole line; a
                // single-line one's with its line, or the client area.)
                let lines = if layout.multiline { ((ch - 2 * layout.y) / layout.font.height.max(1)).max(1) } else { 1 };
                Rect::new(left, layout.y, right, (layout.y + lines * layout.font.height).min((ch - layout.y).max(layout.y)))
            };
            let _ = gdi::write_rect_at(memory, crate::win32::x64::message_lparam(ctx, msg, wparam, lparam), rect);
            0
        }
        0x00CE => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.scroll_line as u32)
            .unwrap_or(0),
        0x00CF => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                if wparam != 0 {
                    w.style |= 0x800;
                } else {
                    w.style &= !0x800;
                }
            }
            redraw(ctx, hwnd);
            1
        }
        0x00D5 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map_or(0, edit_limit),
        // EM_LINESCROLL.
        0x00B6 if !multiline => 0,
        0x00B6 => {
            edit_keys::edit_scroll_lines(ctx, memory, hwnd, lparam as i32);
            1
        }
        // WM_VSCROLL from the control's scroll bar, WM_MOUSEWHEEL.
        user::WM_VSCROLL | 0x020A if multiline => {
            let (line, visible) = {
                let shared = ctx.shared.borrow();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                let visible = (client_size(w).1 / edit_font(&shared, w).height).max(1);
                (w.control.scroll_line, visible)
            };
            let by = match wparam & 0xFFFF {
                _ if msg == 0x020A => -user::wheel_lines(ctx, hwnd, (wparam >> 16) as i16 as i32, visible),
                4 | 5 => (wparam >> 16) as i32 - line,
                6 => -line,
                7 => i32::MAX / 2 - line,
                code => edit_keys::scroll_step(code, visible).unwrap_or(0),
            };
            edit_keys::edit_scroll_lines(ctx, memory, hwnd, by)
        }
        0x0300 | 0x0301 => {
            // WM_CUT / WM_COPY (never from password fields).
            let selected = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).map(|w| {
                    let len = w.text.len();
                    let (a, b) = (w.control.anchor.min(len), w.control.caret.min(len));
                    edit_units(w)[a.min(b)..a.max(b)].to_vec()
                })
            };
            let password = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).is_some_and(|w| edit_password(&shared, w).is_some())
            };
            // (A read-only edit's text is not cut, nor copied by WM_CUT:
            // #2261.)
            let refused = password || (msg == 0x0300 && readonly);
            if let Some(selected) = selected.filter(|s| !s.is_empty() && !refused) {
                // CF_UNICODETEXT and its ANSI form (#668).
                crate::win32::clipboard::set_unicode_text(ctx, memory, hwnd, &selected);
                if msg == 0x0300 {
                    edit_change(ctx, memory, hwnd, &[], Change::Deleted);
                }
            }
            0
        }
        0x0302 => {
            // WM_PASTE: single-line fields take only the first line.
            if readonly {
                return 1;
            }
            // CF_UNICODETEXT: what the code page lacks too (#668).
            if let Some(mut text) = crate::win32::clipboard::get_unicode_text(ctx, memory) {
                // The text up to its terminating zero (the block holds it,
                // and whatever the heap rounded it up with).
                if let Some(end) = text.iter().position(|&u| u == 0) {
                    text.truncate(end);
                }
                if !multiline {
                    if let Some(end) = text.iter().position(|&u| u == 0x0D || u == 0x0A) {
                        text.truncate(end);
                    }
                }
                // (comctl32 6's edit with ES_NUMBER does not take a text
                // with other characters from the clipboard.)
                if style & 0x2000 != 0 && crate::win32::uxtheme::themed(ctx) && !text.iter().all(|u| (0x30..0x3A).contains(u)) {
                    return 1;
                }
                edit_change(ctx, memory, hwnd, &text, Change::Pasted);
            }
            1
        }
        0x0303 => {
            if !readonly {
                edit_change(ctx, memory, hwnd, &[], Change::Deleted);
            }
            0
        }
        // WM_SETFONT: a TrueType font's margins (`font_margins`), as
        // Windows sets them with a new font; a raster font leaves the
        // margins as they are (#862, run 50366315121: Arial -24's 7 and
        // 7 stay when the System font is set after it).
        WM_SETFONT => {
            {
                let mut shared = ctx.shared.borrow_mut();
                let margins = shared.gui.window(hwnd).and_then(|w| font_margins(&EditFont::of(&shared, wparam), edit_room(w), edit_set_margins(w)));
                if let Some(w) = shared.gui.window_mut(hwnd) {
                    w.font = wparam;
                    if margins.is_some() {
                        w.control.margins = margins;
                    }
                }
            }
            edit_sync_scroll(ctx, hwnd);
            redraw(ctx, hwnd);
            0
        }
        WM_ENABLE => {
            redraw(ctx, hwnd);
            0
        }
        // (A client area that has a width is the one an empty one's
        // formatting rectangle keeps, #1000; signed LOWORD so a negative
        // width from a subclassed WM_NCCALCSIZE is not taken as > 0, #2951.)
        user::WM_SIZE => {
            let width = lo(lparam);
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                if width > 0 {
                    w.control.format_width = Some(width);
                }
                // (EM_SETRECT's rectangle gives way to the client area's.)
                w.control.format_rect = None;
            }
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        crate::win32::kbdapi::WM_INPUTLANGCHANGE => {
            // (An ANSI control's text in the new input code page, #696.)
            edit_take_code_page(ctx, hwnd, crate::win32::unicode::input_code_page(ctx));
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

fn is_dialog(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| w.class == "#32770")
        .unwrap_or(false)
}
