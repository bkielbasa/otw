//! A menu's lines of text, the menu bar's rows and a popup's items laid out and drawn.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A menu label laid out to draw: in the menu's face, what that lacks in
/// the fonts linked to it (`ttfont::FaceLine`, as a caption's title is,
/// #727), with where its mnemonics' underlines go.
pub struct MenuLine {
    pub line: crate::win32::ttfont::FaceLine,
    /// Each underline's x from the label's start, and its width.
    pub underlines: Vec<(i32, i32)>,
    pub width: i32,
}

/// The face menus are drawn in.
pub fn menu_face() -> &'static crate::win32::gfx::FontFace {
    crate::win32::gfx::pick_face(13, false)
}

/// The face the menu bar is drawn in: the menu font's (#1580; Segoe UI
/// 9's is `menu_face`).
pub fn bar_face(shared: &crate::win32::SharedState) -> &'static crate::win32::gfx::FontFace {
    user::frame_metrics(&shared.gui).menu_face()
}

/// `label` (text with `&` mnemonics) laid out in `face`.
pub fn menu_line(shared: &crate::win32::SharedState, face: &crate::win32::gfx::FontFace, label: &[u16]) -> MenuLine {
    use crate::win32::ttfont::FaceLine;
    let (shown, marked) = strip_mnemonics(label);
    let line = FaceLine::new_in(shared, face, &shown);
    let advances: Vec<i32> = match &line {
        FaceLine::Bytes(bytes) => bytes.iter().map(|&b| face.advance(b)).collect(),
        FaceLine::Mixed(mixed) => mixed.unit_advances(),
    };
    let underlines = marked
        .iter()
        .filter(|&&unit| unit < advances.len())
        .map(|&unit| (advances[..unit].iter().sum(), advances[unit]))
        .collect();
    MenuLine { width: line.width(face), line, underlines }
}

/// Draw a label laid out by `menu_line`, its top-left at (x, y).
pub fn draw_menu_line(p: &mut Painter<'_>, face: &crate::win32::gfx::FontFace, x: i32, y: i32, line: &MenuLine, color: crate::win32::gfx::Rgb) {
    p.line_in(face, x, y, &line.line, color);
    for &(at, width) in &line.underlines {
        p.hline(x + at, x + at + width, y + face.ascent + 1, color);
    }
}

/// What a menu bar's item is wider than its label: 7 pixels each side
/// (#883; Windows: "File", 18 wide in the menu's font, has an item 32
/// wide, "Window" 44 and 58).
///
/// The label's width is DrawText's (#890, run 50469340782,
/// scripts/windows-oracle/labels890.c: with DejaVu Sans 16 as the menu
/// font "AVATAR To office" has a bar item of 142, DT_CALCRECT's 128 and
/// these 14, and 127 pixels of ink, where GetTextExtentPoint32W gives
/// 136; a popup's item draws the same line, from column 35, and is
/// DT_CALCRECT's width and 98 wide, 92 in Segoe UI 9). OTW draws its
/// menus in a bitmap face, whose two lines are one; a menu in a TrueType
/// font is to take DrawText's (`gdi::draw_text_line`).
pub const BAR_ITEM_PAD: i32 = 14;

/// The width of each menu bar item: its label's and a margin.
fn bar_widths(shared: &crate::win32::SharedState, items: &[MenuItem]) -> Vec<i32> {
    let face = bar_face(shared);
    items.iter().map(|item| menu_line(shared, face, split_tab(&item.text).0).width + BAR_ITEM_PAD).collect()
}

/// The menu bar items' labels laid out to draw, and their widths.
pub fn bar_lines(shared: &crate::win32::SharedState, items: &[MenuItem]) -> Vec<MenuLine> {
    let face = bar_face(shared);
    items.iter().map(|item| menu_line(shared, face, split_tab(&item.text).0)).collect()
}

// ── Layout and rendering ─────────────────────────────────────────────────

/// MF_MENUBARBREAK and MF_MENUBREAK: the item starts a new row of a
/// menu bar. MF_HELP (MFT_RIGHTJUSTIFY): it and the items after it are
/// at the bar's right.
pub(super) const MF_MENUBARBREAK: u32 = 0x20;
pub(super) const MF_MENUBREAK: u32 = 0x40;
pub(super) const MF_HELP: u32 = 0x4000;

/// A row of a menu bar: SM_CYMENUSIZE. The bar is its rows and a line
/// under them (SM_CYMENU for one row).
pub const BAR_ROW: i32 = user::MENU_BUTTON;

/// Where a menu bar's items are in a bar `width` wide, each given by its
/// width and flags: their rectangles from the bar's top left corner, and
/// the rows they take.
///
/// As Windows lays them out (#897: Server 2022 and 2025, run
/// 50468784227, testdata/wrap897-windows.txt): left to right, an item
/// that would end past the bar's right edge starting the next row (rows
/// of 19, SM_CYMENUSIZE), as does one with MF_MENUBREAK or
/// MF_MENUBARBREAK; the first item with MF_HELP and those after it that
/// are in the last row are moved to the bar's right edge. (With such an
/// item in a row before the last, Windows also moves that item by
/// itself, to no place that makes sense: left of the bar in one
/// measurement. Not followed.)
pub fn bar_layout(items: &[(i32, u32)], width: i32) -> (Vec<Rect>, i32) {
    bar_layout_in_rows(items, width, BAR_ROW)
}

/// [`bar_layout`] in rows `row_height` high (SM_CYMENUSIZE as the
/// window's metrics say, #1538).
pub fn bar_layout_in_rows(items: &[(i32, u32)], width: i32, row_height: i32) -> (Vec<Rect>, i32) {
    let (mut x, mut row) = (0, 0);
    let mut rects = Vec::with_capacity(items.len());
    for (index, &(item, flags)) in items.iter().enumerate() {
        if index > 0 && (flags & (MF_MENUBREAK | MF_MENUBARBREAK) != 0 || x + item > width) {
            x = 0;
            row += 1;
        }
        rects.push(Rect::new(x, row * row_height, x + item, (row + 1) * row_height));
        x += item;
    }
    if let Some(first) = items.iter().position(|item| item.1 & MF_HELP != 0) {
        let last_row = row * row_height;
        let by = width - x;
        for rect in rects.iter_mut().skip(first).filter(|rect| rect.top == last_row && by > 0) {
            *rect = rect.offset(by, 0);
        }
    }
    (rects, if items.is_empty() { 0 } else { row + 1 })
}

/// The menu bar items of `window` in its own coordinates (from its top
/// left corner), and the rows they take; nothing without a menu bar.
/// Right to left in a mirrored window (#811).
pub fn bar_item_rects(shared: &crate::win32::SharedState, window: &crate::win32::GuestWindow) -> (Vec<Rect>, i32) {
    if !has_menu_bar(window) {
        return (Vec::new(), 0);
    }
    let Some(menu) = shared.gui.menus.get(&window.menu) else {
        return (Vec::new(), 0);
    };
    let frame = window.metrics.frame_width(window.style, window.ex_style);
    let top = frame + if window.style & WS_CAPTION == WS_CAPTION { window.metrics.caption_for(window.ex_style) } else { 0 };
    let width = window.width - 2 * frame;
    // (A maximized MDI child's system menu and buttons: their glyphs'
    // widths, #1057.)
    let glyph_width = |item: &MenuItem| user::mdi::bar_glyph(shared, window.hwnd, item).map(user::mdi::glyph_width);
    let items: Vec<(i32, u32)> = bar_widths(shared, &menu.items).into_iter().zip(&menu.items).map(|(width, item)| (glyph_width(item).unwrap_or(width), item.flags)).collect();
    let (rects, rows) = bar_layout_in_rows(&items, width, window.metrics.menu_row());
    let rtl = user::rtl::mirrored(window);
    let placed = rects.into_iter().map(|rect| if rtl { Rect::new(width - rect.right, rect.top, width - rect.left, rect.bottom) } else { rect }.offset(frame, top)).collect();
    (placed, rows)
}

/// Lay a window's menu bar out for its width and keep the rows it takes
/// beyond the first, which its client area starts under (#897). Done
/// when the window is made or sized, its frame changes (SetMenu) and at
/// DrawMenuBar, as on Windows: items added to a bar wrap it, and move
/// the client area, only then. Whether the rows changed.
pub fn sync_bar_rows(shared: &mut crate::win32::SharedState, hwnd: u32) -> bool {
    let rows = bar_rows(shared, hwnd);
    let Some(window) = shared.gui.window_mut(hwnd) else { return false };
    core::mem::replace(&mut window.menu_rows, rows) != rows
}

/// The rows `hwnd`'s menu bar would take beyond the first, laid out now.
pub(super) fn bar_rows(shared: &crate::win32::SharedState, hwnd: u32) -> i32 {
    shared.gui.window(hwnd).map_or(0, |window| (bar_item_rects(shared, window).1 - 1).max(0))
}

/// Screen rectangles of the menu bar items of `hwnd`.
pub fn bar_rects(shared: &crate::win32::SharedState, hwnd: u32) -> Vec<Rect> {
    let gui = &shared.gui;
    let Some(window) = gui.window(hwnd) else {
        return Vec::new();
    };
    let (wx, wy) = user::window_screen_origin(gui, hwnd);
    // (A row of the bar but its bottom line: 31..50 under a caption that
    // ends at 31 on Windows, #883.)
    bar_item_rects(shared, window).0.into_iter().map(|rect| rect.offset(wx, wy)).collect()
}

#[derive(Default)]
pub(super) struct PopupLayout {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) rows: Vec<Rect>,
    accel_x: i32,
}

/// A popup's items' labels and accelerator texts laid out to draw.
type PopupLines = Vec<(MenuLine, Option<MenuLine>)>;

pub(super) fn popup_lines(shared: &crate::win32::SharedState, menu: &GuestMenu) -> PopupLines {
    let face = menu_face();
    menu.items
        .iter()
        .map(|item| {
            let (label, accel) = split_tab(&item.text);
            (menu_line(shared, face, label), accel.map(|accel| menu_line(shared, face, accel)))
        })
        .collect()
}

pub(super) fn popup_layout(shared: &crate::win32::SharedState, menu: &GuestMenu) -> PopupLayout {
    let mut label_width = 0;
    let mut accel_width = 0;
    // (The rows the program draws, as wide as it said and no wider for
    // the menu's own margins, #2814.)
    let programs = menu.items.iter().filter_map(owner_draw::row_size).map(|(width, _)| width).max();
    for (item, (label, accel)) in menu.items.iter().zip(popup_lines(shared, menu)) {
        if owner_draw::is_programs(item) {
            continue;
        }
        label_width = label_width.max(label.width + owner_draw::bitmap_room(item).map_or(0, |(width, _)| width));
        if let Some(accel) = accel {
            accel_width = accel_width.max(accel.width);
        }
    }
    let gap = if accel_width > 0 { 24 } else { 0 };
    let width = match programs {
        Some(width) if menu.items.iter().all(owner_draw::is_programs) => 3 + width + 3,
        // (At least 80 wide, its rows with it.)
        programs => (3 + 20 + label_width + gap + accel_width + 20 + 3).max(80).max(programs.unwrap_or(0) + 6),
    };
    let mut y = 3;
    let mut rows = Vec::with_capacity(menu.items.len());
    for item in &menu.items {
        let h = if let Some((_, height)) = owner_draw::row_size(item) {
            height
        } else if let Some((_, height)) = owner_draw::bitmap_room(item) {
            height.max(ITEM_HEIGHT)
        } else if item.flags & MF_SEPARATOR != 0 {
            SEPARATOR_HEIGHT
        } else {
            ITEM_HEIGHT
        };
        rows.push(Rect::new(3, y, width - 3, y + h));
        y += h;
    }
    PopupLayout {
        width,
        height: y + 3,
        rows,
        accel_x: 3 + 20 + label_width + gap,
    }
}

/// The arrow of an item with a submenu, at the right of its `row`.
pub(super) fn draw_arrow(p: &mut Painter<'_>, row: Rect, color: crate::win32::gfx::Rgb) {
    let ax = row.right - 10;
    let ay = row.top + row.height() / 2;
    for i in 0..4 {
        p.vline(ax + i, ay - 3 + i, ay + 4 - i, color);
    }
}

/// All of a popup (the tests' whole menu).
#[cfg(test)]
pub(super) fn draw_popup(p: &mut Painter<'_>, menu: &GuestMenu, lines: &PopupLines, layout: &PopupLayout, hot: i32) {
    draw_popup_rows(p, menu, lines, layout, hot, None);
}

/// All of a popup, or with `changed` those two rows again, whose
/// selection changed. A row the program draws (`owner_draw`) is left
/// alone; the menu it is in is the classic one, light whatever the look
/// (#2814).
pub(super) fn draw_popup_rows(p: &mut Painter<'_>, menu: &GuestMenu, lines: &PopupLines, layout: &PopupLayout, hot: i32, changed: Option<[i32; 2]>) {
    use crate::win32::{gdi::sys_color, theme};
    let full = Rect::new(0, 0, layout.width, layout.height);
    let classic = owner_draw::is_classic(menu);
    let (ground, menu_text) = if classic { (sys_color(owner_draw::GROUND), sys_color(owner_draw::TEXT)) } else { theme::own_menu() };
    // COLOR_BTNSHADOW, COLOR_GRAYTEXT.
    let (line, text_disabled) = if classic { (sys_color(16), sys_color(17)) } else { (theme::border(), theme::text_disabled()) };
    if changed.is_none() {
        p.fill(full, ground);
        p.outline(full, line);
    }
    let face = menu_face();
    for (index, ((item, row), (label, accel))) in menu.items.iter().zip(&layout.rows).zip(lines).enumerate() {
        if owner_draw::is_programs(item) || changed.is_some_and(|changed| !changed.contains(&(index as i32))) {
            continue;
        }
        if changed.is_some() {
            p.fill(*row, ground);
        }
        if item.flags & MF_SEPARATOR != 0 {
            let y = row.top + row.height() / 2;
            p.hline(row.left + 4, row.right - 4, y, line);
            continue;
        }
        let disabled = item.flags & (MF_GRAYED | MF_DISABLED) != 0;
        let highlighted = index as i32 == hot;
        let text_color = match highlighted {
            true if classic => {
                p.fill(*row, sys_color(owner_draw::HOT));
                sys_color(owner_draw::HOT_TEXT)
            }
            true => {
                theme::rounded(p, *row, 2, theme::menu_hot());
                menu_text
            }
            false => menu_text,
        };
        // (Centred in a row a bitmap of the program's makes higher, and
        // right of that.)
        let room = owner_draw::bitmap_room(item).map_or(0, |(width, _)| width);
        let ty = row.top + 2 + (row.height() - ITEM_HEIGHT) / 2;
        if item.flags & MF_CHECKED != 0 {
            let cx = row.left + 6;
            let cy = ty + 3;
            let color = if disabled { text_disabled } else { text_color };
            for i in 0..3 {
                p.vline(cx + i, cy + 2 + i, cy + 5 + i, color);
            }
            for i in 0..4 {
                p.vline(cx + 3 + i, cy + 3 - i, cy + 6 - i, color);
            }
        }
        {
            let color = if disabled { text_disabled } else { text_color };
            draw_menu_line(p, face, row.left + 17 + room, ty, label, color);
            if let Some(accel) = accel {
                draw_menu_line(p, face, layout.accel_x - 3, ty, accel, color);
            }
        }
        if item.flags & MF_POPUP != 0 {
            draw_arrow(p, *row, text_color);
        }
    }
}
