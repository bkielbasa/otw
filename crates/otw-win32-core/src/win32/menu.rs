//! USER32 menus: menu objects, MENU resources, the menu bar and popup menu
//! tracking loop, and keyboard accelerators.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    win32::gdi::sys_color,
    win32::gfx::Rect,
    win32::user::{
        self, ensure_surface, frame_width, has_menu_bar, make_long, send, with_painter,
        Painter, ResName, CAPTION_HEIGHT, WM_COMMAND, WS_CAPTION, WS_POPUP,
    },
    win32::{
        read_cstr, write_cstr, ApiContext, ApiOutcome, GuestMemory, GuestMenu, GuestWindow,
        MenuItem, RawInput,
    },
};

const MF_GRAYED: u32 = 0x1;
const MF_DISABLED: u32 = 0x2;
const MF_BITMAP: u32 = 0x4;
const MF_CHECKED: u32 = 0x8;
const MF_POPUP: u32 = 0x10;
const MF_OWNERDRAW: u32 = 0x100;
const MF_BYPOSITION: u32 = 0x400;
const MF_SEPARATOR: u32 = 0x800;
const MF_HILITE: u32 = 0x80;
/// WM_MENUSELECT's flag for an item of the window menu (the system menu).
const MF_SYSMENU: u32 = 0x2000;

const WM_INITMENU: u32 = 0x0116;
const WM_INITMENUPOPUP: u32 = 0x0117;
const WM_MENUSELECT: u32 = 0x011F;
const WM_ENTERMENULOOP: u32 = 0x0211;
const WM_EXITMENULOOP: u32 = 0x0212;

const ITEM_HEIGHT: i32 = 18;
const SEPARATOR_HEIGHT: i32 = 9;

fn new_menu(ctx: &ApiContext, popup: bool) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.gui.next_menu;
    shared.gui.next_menu += 4;
    shared.gui.menus.insert(
        handle,
        GuestMenu {
            items: Vec::new(),
            popup,
        },
    );
    handle
}

/// Parse a standard MENUITEMTEMPLATE resource into menu objects.
pub fn load_menu_template(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    va: u32,
) -> u32 {
    let version = memory
        .read_bytes(va, 4)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0);
    let header = memory
        .read_bytes(va + 2, 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0) as u32;
    if version == 1 {
        // MENUEX: { version, offset to the items, help ID }.
        let mut cursor = va + 4 + header;
        let root = new_menu(ctx, false);
        parse_items_ex(ctx, memory, &mut cursor, root, 0);
        return root;
    }
    if version != 0 {
        return new_menu(ctx, false);
    }
    let mut cursor = va + 4 + header;
    let root = new_menu(ctx, false);
    parse_items(ctx, memory, &mut cursor, root, 0);
    root
}

/// A MENU or MENUEX resource's item text: UTF-16, kept whole (#771).
fn read_wide(memory: &mut dyn GuestMemory, cursor: &mut u32) -> Vec<u16> {
    let mut text: Vec<u16> = Vec::new();
    for _ in 0..512 {
        let unit = memory
            .read_bytes(*cursor, 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or(0);
        *cursor += 2;
        if unit == 0 {
            break;
        }
        text.push(unit);
    }
    text
}

// ── Item text ────────────────────────────────────────────────────────────
//
// A menu keeps its items' text in UTF-16, as Windows does (#771): whole
// from a resource and from the W functions. The A functions convert at
// their edge: a program's in the code page, OTW's own calls
// (`dispatch_with_memory`) in UTF-8, as the A file functions take paths
// (#706).

/// The text an A function was given, as the menu keeps it.
fn text_from_a(ctx: &ApiContext, memory: &dyn GuestMemory, bytes: &[u8]) -> Vec<u16> {
    if crate::win32::crt::paths_utf8(ctx, memory) {
        String::from_utf8_lossy(bytes).encode_utf16().collect()
    } else {
        crate::win32::unicode::ansi_to_wide(bytes)
    }
}

/// An item's text as an A function gives it: in the code page, best fits
/// for what it lacks (#777).
fn text_to_a(ctx: &ApiContext, memory: &dyn GuestMemory, units: &[u16]) -> Vec<u8> {
    if crate::win32::crt::paths_utf8(ctx, memory) {
        String::from_utf16_lossy(units).into_bytes()
    } else {
        crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, units)
    }
}

/// An item's text split at its first tab: the label, and the
/// accelerator's text after it (drawn right of the labels).
fn split_tab(text: &[u16]) -> (&[u16], Option<&[u16]>) {
    match text.iter().position(|&u| u == u16::from(b'\t')) {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    }
}

/// The character an item's `&` marks (its mnemonic): the one after the
/// first `&` that is not a doubled `&&`, as Windows finds the item a key
/// chooses (Wine's MENU_FindItemByKey).
pub fn mnemonic_of(text: &[u16]) -> Option<u16> {
    let amp = u16::from(b'&');
    let mut at = 0;
    while at + 1 < text.len() {
        if text[at] == amp {
            if text[at + 1] != amp {
                return Some(text[at + 1]);
            }
            at += 2;
        } else {
            at += 1;
        }
    }
    None
}

/// Whether a typed character is a mnemonic's: compared without case.
fn same_key(a: u16, b: u16) -> bool {
    use crate::win32::unicode::case_map;
    a == b || case_map(a, true) == case_map(b, true)
}

/// A label with `&` mnemonics without them (`&&` as one `&`), and which
/// of its code units are underlined.
fn strip_mnemonics(text: &[u16]) -> (Vec<u16>, Vec<usize>) {
    let amp = u16::from(b'&');
    let mut shown = Vec::with_capacity(text.len());
    let mut marked = Vec::new();
    let mut at = 0;
    while at < text.len() {
        if text[at] == amp && at + 1 < text.len() {
            if text[at + 1] != amp {
                marked.push(shown.len());
            }
            shown.push(text[at + 1]);
            at += 2;
        } else {
            shown.push(text[at]);
            at += 1;
        }
    }
    (shown, marked)
}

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
    let face = menu_face();
    items.iter().map(|item| menu_line(shared, face, split_tab(&item.text).0).width + BAR_ITEM_PAD).collect()
}

/// The menu bar items' labels laid out to draw, and their widths.
pub fn bar_lines(shared: &crate::win32::SharedState, items: &[MenuItem]) -> Vec<MenuLine> {
    let face = menu_face();
    items.iter().map(|item| menu_line(shared, face, split_tab(&item.text).0)).collect()
}

/// MENUEX items: { type, state, ID (DWORDs), flags (WORD), text (UTF-16,
/// NUL) } aligned to a DWORD; a popup's help ID and items follow it. Flag
/// 0x80 marks the last item and 0x01 a popup.
fn parse_items_ex(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    cursor: &mut u32,
    menu: u32,
    depth: usize,
) {
    if depth > 8 {
        return;
    }
    let dword = |memory: &mut dyn GuestMemory, at: u32| memory.read_u32(at).unwrap_or(0);
    for _ in 0..256 {
        let kind = dword(memory, *cursor);
        let state = dword(memory, *cursor + 4);
        let id = dword(memory, *cursor + 8);
        let flags = memory
            .read_bytes(*cursor + 12, 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or(0x80);
        *cursor += 14;
        let text = read_wide(memory, cursor);
        *cursor = (*cursor + 3) & !3;
        let mut item = MenuItem {
            flags: (kind | state) & 0xFFFF & !(MF_POPUP | 0x80),
            id,
            text,
            submenu: 0,
        };
        if flags & 0x01 != 0 {
            *cursor += 4; // the popup's help ID
            let sub = new_menu(ctx, true);
            parse_items_ex(ctx, memory, cursor, sub, depth + 1);
            item.flags |= MF_POPUP;
            item.submenu = sub;
        }
        if let Some(m) = ctx.shared.borrow_mut().gui.menus.get_mut(&menu) {
            m.items.push(item);
        }
        if flags & 0x80 != 0 {
            break;
        }
    }
}

fn parse_items(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    cursor: &mut u32,
    menu: u32,
    depth: usize,
) {
    if depth > 8 {
        return;
    }
    for _ in 0..256 {
        let flags = memory
            .read_bytes(*cursor, 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or(0x80) as u32;
        *cursor += 2;
        let mut item = MenuItem {
            flags: flags & !0x80,
            ..MenuItem::default()
        };
        if flags & MF_POPUP == 0 {
            item.id = memory
                .read_bytes(*cursor, 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .unwrap_or(0) as u32;
            *cursor += 2;
        }
        item.text = read_wide(memory, cursor);
        if flags & MF_POPUP == 0 && item.id == 0 && item.text.is_empty() {
            item.flags |= MF_SEPARATOR;
        }
        if flags & MF_POPUP != 0 {
            let sub = new_menu(ctx, true);
            parse_items(ctx, memory, cursor, sub, depth + 1);
            item.submenu = sub;
        }
        ctx.shared
            .borrow_mut()
            .gui
            .menus
            .get_mut(&menu)
            .map(|m| m.items.push(item));
        if flags & 0x80 != 0 {
            break;
        }
    }
}

pub fn load_menu(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name_va: u32,
) -> u32 {
    let name = user::res_name(memory, name_va);
    load_menu_named(ctx, memory, instance, name)
}

/// LoadMenuA and LoadMenuW: the resource's text is UTF-16 either way, and
/// the menu keeps it whole (#771).
fn load_menu_named(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, name: ResName) -> u32 {
    match user::find_resource_any(ctx, memory, instance, &ResName::Id(4), &name) {
        Some((va, _)) => load_menu_template(ctx, memory, va),
        None => 0,
    }
}

/// Locate an item by command id (searching submenus) or by position.
/// Returns (menu handle, index).
///
/// By command, Windows' order (Wine's find_menu_item): the items in
/// turn, a popup's submenu searched where the popup is, before the items
/// after it; a popup whose submenu handle is the id only when no item has
/// it. Notepad++ has File > New and a "＋" on its menu bar with the same
/// command and names a toolbar button's tip by GetMenuString: File's New
/// comes first (#729).
fn locate(ctx: &ApiContext, menu: u32, item: u32, flags: u32) -> Option<(u32, usize)> {
    let shared = ctx.shared.borrow();
    if flags & MF_BYPOSITION != 0 {
        let m = shared.gui.menus.get(&menu)?;
        return ((item as usize) < m.items.len()).then_some((menu, item as usize));
    }
    search_command(&shared.gui, menu, item, 0)
}

fn search_command(gui: &crate::win32::GuiState, menu: u32, id: u32, depth: usize) -> Option<(u32, usize)> {
    if depth > 8 {
        return None;
    }
    let m = gui.menus.get(&menu)?;
    let mut fallback = None;
    for (index, item) in m.items.iter().enumerate() {
        if item.submenu != 0 {
            if let Some(found) = search_command(gui, item.submenu, id, depth + 1) {
                return Some(found);
            }
            if item.submenu == id && id != 0 && fallback.is_none() {
                fallback = Some((menu, index));
            }
        } else if item.flags & MF_POPUP == 0 && item.id == id && item.flags & MF_SEPARATOR == 0 {
            return Some((menu, index));
        }
    }
    fallback
}

/// Show a window's window menu (the system menu) and carry out the chosen
/// command. Items are enabled for the window's state, as in Windows: Restore
/// only when minimized or maximized, Move and Size only when restored, and
/// so on. It opens below the caption icon, or at `at` (screen coordinates).
pub fn track_system_menu(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    at: Option<(i32, i32)>,
) {
    let Some((menu, under)) = prepare_sys_menu(ctx, hwnd) else { return };
    let (x, y) = at.unwrap_or(under);
    // TPM_RETURNCMD | TPM_NONOTIFY: the program sees only WM_SYSCOMMAND.
    let command = track_popup(ctx, memory, menu, 0x100 | 0x80, x, y, hwnd);
    if command != 0 {
        send(ctx, memory, hwnd, user::WM_SYSCOMMAND, command, 0);
    }
}

/// A window's system menu with its items enabled for the window's state
/// (what is not is MFS_GRAYED, MF_GRAYED | MF_DISABLED: WM_MENUSELECT
/// says flags 2083 of a restored window's Restore; #864, run
/// 50333635996), and the point on the screen under the caption's icon
/// where it opens: its left there, a mirrored window's its right.
fn prepare_sys_menu(ctx: &ApiContext, hwnd: u32) -> Option<(u32, (i32, i32))> {
    let menu = sys_menu(ctx, hwnd);
    let mut shared = ctx.shared.borrow_mut();
    let window = shared.gui.window(hwnd).cloned()?;
    let sizable = window.style & user::WS_THICKFRAME != 0;
    let restored = !window.maximized && !window.minimized;
    let enabled = |id: u32| match id {
        0xF120 => !restored,
        0xF010 => restored,
        0xF000 => restored && sizable,
        0xF020 => window.style & user::WS_MINIMIZEBOX != 0 && !window.minimized,
        0xF030 => window.style & user::WS_MAXIMIZEBOX != 0 && !window.maximized,
        _ => true,
    };
    if let Some(menu) = shared.gui.menus.get_mut(&menu) {
        for item in &mut menu.items {
            if item.id != 0 {
                item.flags = if enabled(item.id) {
                    item.flags & !(MF_GRAYED | MF_DISABLED)
                } else {
                    item.flags | MF_GRAYED | MF_DISABLED
                };
            }
        }
    }
    let frame = frame_width(window.style, window.ex_style);
    let (wx, wy) = user::window_screen_origin(&shared.gui, hwnd);
    // (Under the caption icon: at a mirrored window's right, where
    // the popup ends. Windows: a window at 120..420 has its window
    // menu at 227..412; #822, run 50310332519.)
    let x = if user::rtl::mirrored(&window) { wx + window.width - frame } else { wx + frame };
    Some((menu, (x, wy + frame + CAPTION_HEIGHT)))
}

/// Whether a window has a system menu to reach from its menu bar: a
/// caption with WS_SYSMENU.
fn has_sys_menu(window: &GuestWindow) -> bool {
    window.style & WS_CAPTION == WS_CAPTION && window.style & user::WS_SYSMENU != 0
}

/// The caption's icon (where the system menu opens) in the window: a
/// square as high as the caption inside the frame, at a mirrored
/// window's right (#864, run 50333635996: 8 8 30 30 of a window 300
/// wide whose frame is 8 and caption 22, 270 8 292 30 of a mirrored
/// one): a caption button's height, the caption's without its last row.
fn sys_icon_rect(window: &GuestWindow) -> Rect {
    let frame = frame_width(window.style, window.ex_style);
    let side = user::CAPTION_BUTTON.1;
    let left = if user::rtl::mirrored(window) { window.width - frame - side } else { frame };
    Rect::sized(left, frame, side, side)
}

/// The system menu of a window that has one (made if it was not yet),
/// for GetMenuBarInfo(OBJID_SYSMENU).
pub fn ensure_sys_menu(ctx: &ApiContext, hwnd: u32) {
    let has = ctx.shared.borrow().gui.window(hwnd).is_some_and(has_sys_menu);
    if has {
        sys_menu(ctx, hwnd);
    }
}

fn sys_menu(ctx: &ApiContext, hwnd: u32) -> u32 {
    let existing = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).and_then(|w| {
            w.props
                .iter()
                .find(|(k, _)| k == "otw_sysmenu")
                .map(|(_, v)| *v)
        })
    };
    if let Some(menu) = existing {
        return menu;
    }
    let menu = new_menu(ctx, true);
    let items: [(&str, u32); 7] = [
        ("&Restore", 0xF120),
        ("&Move", 0xF010),
        ("&Size", 0xF000),
        ("Mi&nimize", 0xF020),
        ("Ma&ximize", 0xF030),
        ("", 0),
        ("&Close\tAlt+F4", 0xF060),
    ];
    {
        let mut shared = ctx.shared.borrow_mut();
        let m = shared.gui.menus.get_mut(&menu).unwrap();
        for (text, id) in items {
            m.items.push(MenuItem {
                flags: if id == 0 { MF_SEPARATOR } else { 0 },
                id,
                text: text.encode_utf16().collect(),
                submenu: 0,
            });
        }
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.props.push(("otw_sysmenu".into(), menu));
        }
    }
    menu
}

// ── Layout and rendering ─────────────────────────────────────────────────

/// MF_MENUBARBREAK and MF_MENUBREAK: the item starts a new row of a
/// menu bar. MF_HELP (MFT_RIGHTJUSTIFY): it and the items after it are
/// at the bar's right.
const MF_MENUBARBREAK: u32 = 0x20;
const MF_MENUBREAK: u32 = 0x40;
const MF_HELP: u32 = 0x4000;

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
    let (mut x, mut row) = (0, 0);
    let mut rects = Vec::with_capacity(items.len());
    for (index, &(item, flags)) in items.iter().enumerate() {
        if index > 0 && (flags & (MF_MENUBREAK | MF_MENUBARBREAK) != 0 || x + item > width) {
            x = 0;
            row += 1;
        }
        rects.push(Rect::new(x, row * BAR_ROW, x + item, (row + 1) * BAR_ROW));
        x += item;
    }
    if let Some(first) = items.iter().position(|item| item.1 & MF_HELP != 0) {
        let last_row = row * BAR_ROW;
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
    let frame = frame_width(window.style, window.ex_style);
    let top = frame + if window.style & WS_CAPTION == WS_CAPTION { CAPTION_HEIGHT } else { 0 };
    let width = window.width - 2 * frame;
    let items: Vec<(i32, u32)> = bar_widths(shared, &menu.items).into_iter().zip(&menu.items).map(|(width, item)| (width, item.flags)).collect();
    let (rects, rows) = bar_layout(&items, width);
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
fn bar_rows(shared: &crate::win32::SharedState, hwnd: u32) -> i32 {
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

struct PopupLayout {
    width: i32,
    height: i32,
    rows: Vec<Rect>,
    accel_x: i32,
}

/// A popup's items' labels and accelerator texts laid out to draw.
type PopupLines = Vec<(MenuLine, Option<MenuLine>)>;

fn popup_lines(shared: &crate::win32::SharedState, menu: &GuestMenu) -> PopupLines {
    let face = menu_face();
    menu.items
        .iter()
        .map(|item| {
            let (label, accel) = split_tab(&item.text);
            (menu_line(shared, face, label), accel.map(|accel| menu_line(shared, face, accel)))
        })
        .collect()
}

fn popup_layout(shared: &crate::win32::SharedState, menu: &GuestMenu) -> PopupLayout {
    let mut label_width = 0;
    let mut accel_width = 0;
    for (label, accel) in popup_lines(shared, menu) {
        label_width = label_width.max(label.width);
        if let Some(accel) = accel {
            accel_width = accel_width.max(accel.width);
        }
    }
    let gap = if accel_width > 0 { 24 } else { 0 };
    // (At least 80 wide, its rows with it.)
    let width = (3 + 20 + label_width + gap + accel_width + 20 + 3).max(80);
    let mut y = 3;
    let mut rows = Vec::with_capacity(menu.items.len());
    for item in &menu.items {
        let h = if item.flags & MF_SEPARATOR != 0 {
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

fn draw_popup(p: &mut Painter<'_>, menu: &GuestMenu, lines: &PopupLines, layout: &PopupLayout, hot: i32) {
    use crate::win32::theme;
    let full = Rect::new(0, 0, layout.width, layout.height);
    p.fill(full, sys_color(4));
    p.outline(full, theme::border());
    let face = menu_face();
    for (index, ((item, row), (label, accel))) in menu.items.iter().zip(&layout.rows).zip(lines).enumerate() {
        if item.flags & MF_SEPARATOR != 0 {
            let y = row.top + row.height() / 2;
            p.hline(row.left + 4, row.right - 4, y, theme::border());
            continue;
        }
        let disabled = item.flags & (MF_GRAYED | MF_DISABLED) != 0;
        let highlighted = index as i32 == hot;
        let text_color = sys_color(7);
        if highlighted {
            theme::rounded(p, *row, 2, theme::menu_hot());
        }
        let ty = row.top + 2;
        if item.flags & MF_CHECKED != 0 {
            let cx = row.left + 6;
            let cy = row.top + 5;
            let color = if disabled { theme::text_disabled() } else { text_color };
            for i in 0..3 {
                p.vline(cx + i, cy + 2 + i, cy + 5 + i, color);
            }
            for i in 0..4 {
                p.vline(cx + 3 + i, cy + 3 - i, cy + 6 - i, color);
            }
        }
        {
            let color = if disabled { theme::text_disabled() } else { text_color };
            draw_menu_line(p, face, row.left + 17, ty, label, color);
            if let Some(accel) = accel {
                draw_menu_line(p, face, layout.accel_x - 3, ty, accel, color);
            }
        }
        if item.flags & MF_POPUP != 0 {
            let ax = row.right - 10;
            let ay = row.top + row.height() / 2;
            for i in 0..4 {
                p.vline(ax + i, ay - 3 + i, ay + 4 - i, text_color);
            }
        }
    }
}

struct OpenPopup {
    menu: u32,
    hwnd: u32,
    origin: (i32, i32),
    layout: PopupLayout,
    hot: i32,
}

/// `Tracker::bar_hot` with the system menu selected.
const SYS_HOT: i32 = -2;

struct Tracker {
    owner: u32,
    bar_hwnd: u32,
    bar_menu: u32,
    /// The bar's item selected; -1 none, `SYS_HOT` the system menu.
    bar_hot: i32,
    /// The owner's system menu, part of its menu bar's ring of items
    /// (0: a popup tracked alone, or a window with none).
    sys_menu: u32,
    stack: Vec<OpenPopup>,
    notify: bool,
    /// The popups are mirrored (WS_EX_LAYOUTRTL): the owner is, or
    /// TrackPopupMenu was given TPM_LAYOUTRTL (#821).
    rtl: bool,
}

/// The open popups as the rest of USER sees them (`GuiState::
/// open_menus`): GetMenuItemRect, GetMenuBarInfo and MN_GETHMENU answer
/// from it.
fn publish(ctx: &ApiContext, tracker: &Tracker) {
    ctx.shared.borrow_mut().gui.open_menus = tracker.stack.iter().map(|popup| (popup.menu, popup.hwnd, popup.hot)).collect();
}

/// Where a submenu (`width` wide) of a popup at `left`, `parent` wide,
/// starts: over the parent's last 6 pixels; a mirrored popup's to its
/// left, over its first 3 (#845: on Windows the submenu of a mirrored
/// popup at 147..300 is at 2..150, of an unmirrored one at 300..453 at
/// 447..595, and a menu bar popup's at 128..262 at 256..404; Server
/// 2022 and 2025, runs 50324295889 and 50333635996).
fn submenu_left(mirrored: bool, left: i32, parent: i32, width: i32) -> i32 {
    if mirrored {
        left + 3 - width
    } else {
        left + parent - 6
    }
}

/// The arrow key that opens a submenu (and, on the bar, goes to the
/// next item): Right; Left in a mirrored menu, whose arrow keys are
/// turned round (#845, run 50324295889: in a WS_EX_LAYOUTRTL window
/// Left opens the submenu and Right closes it, and Right on the bar's
/// File goes to the item at its right on the screen).
fn forward_key(mirrored: bool) -> u32 {
    if mirrored {
        0x25
    } else {
        0x27
    }
}

/// MN_GETHMENU (0x01E1) to a popup menu's window: its menu.
pub fn menu_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    const MN_GETHMENU: u32 = 0x01E1;
    if msg == MN_GETHMENU {
        return ctx.shared.borrow().gui.open_menus.iter().find(|m| m.1 == hwnd).map_or(0, |m| m.0);
    }
    user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
}

/// GetMenuItemRect(hwnd, menu, item): a menu bar's item on the screen,
/// or an open popup's (whatever `hwnd`: Windows answers with none and
/// with the owner alike; #844, run 50324295889). None: it fails.
pub fn item_rect(shared: &crate::win32::SharedState, hwnd: u32, menu: u32, item: u32) -> Option<Rect> {
    if shared.gui.window(hwnd).is_some_and(|window| window.menu != 0 && window.menu == menu) {
        return bar_rects(shared, hwnd).get(item as usize).copied();
    }
    let &(_, popup, _) = shared.gui.open_menus.iter().find(|m| m.0 == menu)?;
    let row = popup_rows(shared, popup, menu).get(item as usize).copied()?;
    Some(row)
}

/// MenuItemFromPoint(hwnd, menu, a point on the screen): the item whose
/// rectangle (GetMenuItemRect's) holds the point, or -1. Windows Server
/// 2022 and 2025:
///
/// * a window's menu bar, over every row of a wrapped one; -1 on the
///   frame, right of a row's last item and on the line under the rows
///   (#897's run 50468784227, testdata/wrap897-windows.txt), and -1 for
///   a bar asked of no window or of another (run 50481463548,
///   testdata/track925-windows.txt);
/// * an open popup menu, whatever `hwnd` (its owner, none, the popup's
///   own window, the desktop): its items, the separator and the grayed
///   one too, -1 on its frame; -1 for a popup menu that is not open, for
///   no menu and for what is no menu (the same run).
pub fn item_from_point(shared: &crate::win32::SharedState, hwnd: u32, menu: u32, x: i32, y: i32) -> i32 {
    let rects = if shared.gui.window(hwnd).is_some_and(|window| window.menu != 0 && window.menu == menu) {
        bar_rects(shared, hwnd)
    } else if let Some(&(_, popup, _)) = shared.gui.open_menus.iter().find(|m| m.0 == menu) {
        popup_rows(shared, popup, menu)
    } else {
        return -1;
    };
    rect_at(&rects, x, y)
}

/// The first of `rects` that holds the point, or -1.
fn rect_at(rects: &[Rect], x: i32, y: i32) -> i32 {
    rects.iter().position(|rect| rect.contains(x, y)).map_or(-1, |index| index as i32)
}

/// An open popup's items on the screen (a mirrored popup's from its
/// right).
fn popup_rows(shared: &crate::win32::SharedState, popup: u32, menu: u32) -> Vec<Rect> {
    let Some(window) = shared.gui.window(popup) else { return Vec::new() };
    let Some(record) = shared.gui.menus.get(&menu) else { return Vec::new() };
    let layout = popup_layout(shared, record);
    let mirrored = user::rtl::mirrored(window);
    layout
        .rows
        .iter()
        .map(|row| {
            let (left, right) = if mirrored { (layout.width - row.right, layout.width - row.left) } else { (row.left, row.right) };
            Rect::new(window.x + left, window.y + row.top, window.x + right, window.y + row.bottom)
        })
        .collect()
}

/// What GetMenuBarInfo says (MENUBARINFO).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct BarInfo {
    /// On the screen.
    pub rect: Rect,
    pub menu: u32,
    /// The popup window open from the item asked for.
    pub popup: u32,
    pub bar_focused: bool,
    pub focused: bool,
}

/// GetMenuBarInfo(hwnd, object, item), `item` 0 the whole menu and 1
/// onwards its items (#844: Windows Server 2022 and 2025, run
/// 50324295889):
///
/// * OBJID_MENU: a window's menu bar, from its first item to the client
///   area's other edge, or one item; fBarFocused and fFocused both set
///   while the bar is tracked, hwndMenu the popup open from that item;
/// * OBJID_CLIENT of a popup menu's window: its items' area or one
///   item; fBarFocused set, fFocused for the whole menu and for the
///   item selected;
/// * an item past the last: it fails; OBJID_CLIENT of another window:
///   it fails with ERROR_INVALID_MENU_HANDLE (Err).
///
/// * OBJID_SYSMENU: the caption's icon and the system menu, the same
///   for item 0 and item 1 (#864, run 50333635996); a window with no
///   system menu: it fails.
pub fn bar_info(shared: &crate::win32::SharedState, hwnd: u32, object: u32, item: u32) -> Result<BarInfo, u32> {
    const OBJID_CLIENT: u32 = 0xFFFF_FFFC;
    const OBJID_MENU: u32 = 0xFFFF_FFFD;
    const OBJID_SYSMENU: u32 = 0xFFFF_FFFF;
    const ERROR_INVALID_MENU_HANDLE: u32 = 1401;
    let gui = &shared.gui;
    let whole = |rects: &[Rect]| rects.iter().skip(1).fold(rects[0], |a, r| Rect::new(a.left.min(r.left), a.top.min(r.top), a.right.max(r.right), a.bottom.max(r.bottom)));
    match object {
        OBJID_MENU => {
            let window = gui.window(hwnd).filter(|w| w.menu != 0).ok_or(0u32)?;
            let rects = bar_rects(shared, hwnd);
            if rects.is_empty() || item as usize > rects.len() {
                return Err(0);
            }
            let tracked = gui.menu_bar_hot.filter(|hot| hot.0 == hwnd);
            let rect = if item == 0 {
                // To the client area's other edge.
                let (wx, _) = user::window_screen_origin(gui, hwnd);
                let frame = frame_width(window.style, window.ex_style);
                let all = whole(&rects);
                Rect::new(wx + frame, all.top, wx + window.width - frame, all.bottom)
            } else {
                rects[item as usize - 1]
            };
            let popup = match tracked {
                Some((_, hot)) if item != 0 && hot == item as i32 - 1 => gui.open_menus.first().map_or(0, |m| m.1),
                _ => 0,
            };
            let tracked = tracked.is_some() || (gui.menu_tracking && gui.open_menus.is_empty());
            Ok(BarInfo { rect, menu: window.menu, popup, bar_focused: tracked, focused: tracked })
        }
        OBJID_SYSMENU => {
            let window = gui.window(hwnd).filter(|w| has_sys_menu(w)).ok_or(0u32)?;
            let menu = window.props.iter().find(|(k, _)| k == "otw_sysmenu").map_or(0, |(_, v)| *v);
            if item > 1 {
                return Err(0);
            }
            let (wx, wy) = user::window_screen_origin(gui, hwnd);
            let icon = sys_icon_rect(window);
            let rect = Rect::new(wx + icon.left, wy + icon.top, wx + icon.right, wy + icon.bottom);
            // (Measured with no menu up: nothing focused, no popup.)
            Ok(BarInfo { rect, menu, popup: 0, bar_focused: false, focused: false })
        }
        OBJID_CLIENT => {
            let &(menu, popup, hot) = gui.open_menus.iter().find(|m| m.1 == hwnd).ok_or(ERROR_INVALID_MENU_HANDLE)?;
            let rows = popup_rows(shared, popup, menu);
            if rows.is_empty() || item as usize > rows.len() {
                return Err(0);
            }
            let rect = if item == 0 { whole(&rows) } else { rows[item as usize - 1] };
            Ok(BarInfo { rect, menu, popup: 0, bar_focused: true, focused: item == 0 || hot == item as i32 - 1 })
        }
        _ => Err(0),
    }
}

/// GetMenuBarInfo's MENUBARINFO written: cbSize, rcBar, hMenu,
/// hwndMenu and the two flags' bits, the handles 8 bytes each (and
/// aligned) in a 64-bit process.
pub fn write_bar_info(memory: &mut dyn GuestMemory, va: u32, info: &BarInfo) {
    let _ = crate::win32::gdi::write_rect(memory, va + 4, info.rect);
    let flags = u32::from(info.bar_focused) | u32::from(info.focused) << 1;
    if memory.ptr_size() == 8 {
        for (at, value) in [(24, info.menu), (28, 0), (32, info.popup), (36, 0), (40, flags)] {
            let _ = memory.write_u32(va + at, value);
        }
    } else {
        for (at, value) in [(20, info.menu), (24, info.popup), (28, flags)] {
            let _ = memory.write_u32(va + at, value);
        }
    }
}

fn redraw_popup(ctx: &ApiContext, popup: &OpenPopup) {
    let menu = ctx
        .shared
        .borrow()
        .gui
        .menus
        .get(&popup.menu)
        .cloned()
        .unwrap_or_default();
    let mut shared = ctx.shared.borrow_mut();
    let lines = popup_lines(&shared, &menu);
    // (A mirrored popup's items from its right, #821.)
    let rtl = shared.gui.window(popup.hwnd).is_some_and(user::rtl::mirrored);
    with_painter(&mut shared, popup.hwnd, false, |p| {
        p.mirror = rtl.then_some(popup.layout.width);
        draw_popup(p, &menu, &lines, &popup.layout, popup.hot)
    });
}

fn set_bar_hot(ctx: &ApiContext, tracker: &mut Tracker, index: i32) {
    tracker.bar_hot = index;
    if tracker.bar_hwnd == 0 {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.menu_bar_hot = if index >= 0 {
        Some((tracker.bar_hwnd, index))
    } else {
        None
    };
    user::paint_nc(&mut shared, tracker.bar_hwnd);
}

fn menu_select(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &Tracker,
    menu: u32,
    index: i32,
) {
    if !tracker.notify {
        return;
    }
    let item = ctx
        .shared
        .borrow()
        .gui
        .menus
        .get(&menu)
        .and_then(|m| m.items.get(index.max(0) as usize).cloned());
    match item {
        Some(item) if index >= 0 => {
            let id = if item.flags & MF_POPUP != 0 {
                index as u32
            } else {
                item.id
            };
            let system = if tracker.sys_menu != 0 && menu == tracker.sys_menu { MF_SYSMENU } else { 0 };
            let flags = (item.flags & 0xFFFF) | MF_HILITE | system;
            send(
                ctx,
                memory,
                tracker.owner,
                WM_MENUSELECT,
                make_long(id as i32, flags as i32),
                menu,
            );
        }
        _ => {
            send(
                ctx,
                memory,
                tracker.owner,
                WM_MENUSELECT,
                make_long(0, 0),
                menu,
            );
        }
    }
}

/// Where a menu bar item's popup (`width` wide) starts: at the item's
/// left; in a mirrored window ending at the item's right (#822).
fn bar_popup_left(mirrored: bool, item: Rect, width: i32) -> i32 {
    if mirrored {
        item.right - width
    } else {
        item.left
    }
}

fn open_popup(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &mut Tracker,
    menu: u32,
    x: i32,
    y: i32,
    index: i32,
    avoid: Option<Rect>,
) {
    if tracker.notify {
        send(
            ctx,
            memory,
            tracker.owner,
            WM_INITMENUPOPUP,
            menu,
            make_long(index, i32::from(tracker.sys_menu != 0 && menu == tracker.sys_menu)),
        );
    }
    let menu_record = ctx
        .shared
        .borrow()
        .gui
        .menus
        .get(&menu)
        .cloned()
        .unwrap_or_default();
    let layout = popup_layout(&ctx.shared.borrow(), &menu_record);
    let (sw, sh) = ctx.shared.borrow().gui.screen;
    let mut px = x;
    let mut py = y;
    if px + layout.width > sw {
        px = match avoid {
            Some(rect) if rect.left - layout.width >= 0 && tracker.stack.len() >= 1 => {
                rect.left - layout.width + 3
            }
            _ => (sw - layout.width).max(0),
        };
    }
    if py + layout.height > sh {
        py = match avoid {
            Some(rect) if rect.top - layout.height >= 0 && tracker.stack.is_empty() => {
                rect.top - layout.height
            }
            _ => (sh - layout.height).max(0),
        };
    }
    let hwnd = {
        let mut shared = ctx.shared.borrow_mut();
        let hwnd = shared.new_hwnd();
        shared.gui.windows.push(GuestWindow {
            hwnd,
            class: "#32768".into(),
            x: px,
            y: py,
            width: layout.width,
            height: layout.height,
            style: WS_POPUP,
            ex_style: 0x8 | if tracker.rtl { user::rtl::WS_EX_LAYOUTRTL } else { 0 },
            owner: tracker.owner,
            visible: true,
            wndproc: ctx.builtin_proc("OTW_MenuProc"),
            ..GuestWindow::default()
        });
        ensure_surface(&mut shared, hwnd);
        hwnd
    };
    let popup = OpenPopup {
        menu,
        hwnd,
        origin: (px, py),
        layout,
        hot: -1,
    };
    redraw_popup(ctx, &popup);
    tracker.stack.push(popup);
    publish(ctx, tracker);
}

fn close_to(ctx: &ApiContext, tracker: &mut Tracker, depth: usize) {
    while tracker.stack.len() > depth {
        let popup = tracker.stack.pop().unwrap();
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.retain(|w| w.hwnd != popup.hwnd);
        crate::win32::kobj::remove_window(popup.hwnd);
        shared.gdi.surfaces.remove(&popup.hwnd);
        shared.gui.mark_dirty();
    }
    publish(ctx, tracker);
}

/// The item after (`delta` 1) or before (-1) `current` in a menu bar's
/// ring: its `count` items and, with `sys`, the window's system menu
/// between the last and the first (#864, Windows Server 2022 and 2025,
/// run 50333635996: Right from View opens the system menu, Left from
/// there View again, Left from File the system menu).
fn ring_step(count: i32, sys: bool, current: i32, delta: i32) -> i32 {
    let offset = i32::from(sys);
    let n = count + offset;
    if n == 0 {
        return current;
    }
    let at = match current {
        SYS_HOT => 0,
        c if c < 0 && delta > 0 => offset - 1,
        c if c < 0 => n,
        c => c + offset,
    };
    let next = (at + delta).rem_euclid(n);
    if sys && next == 0 {
        SYS_HOT
    } else {
        next - offset
    }
}

/// The bar's item `index` (or `SYS_HOT`) selected with no popup open,
/// as F10 or Alt alone and the arrow keys then leave it: the owner is
/// told the item (flags 0090 for one with a popup; 0 with flags 2090,
/// MF_SYSMENU | MF_POPUP | MF_HILITE, for the system menu; #864, run
/// 50333635996).
fn select_bar_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker, index: i32) {
    set_bar_hot(ctx, tracker, index);
    if index == SYS_HOT {
        if tracker.notify {
            send(ctx, memory, tracker.owner, WM_MENUSELECT, make_long(0, (MF_SYSMENU | MF_POPUP | MF_HILITE) as i32), tracker.sys_menu);
        }
    } else {
        menu_select(ctx, memory, tracker, tracker.bar_menu, index);
    }
}

/// The system menu opened from the bar's ring: under the caption's
/// icon, where Alt+Space opens it (a mirrored window's ending at the
/// icon's right).
fn open_sys_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker) {
    close_to(ctx, tracker, 0);
    select_bar_item(ctx, memory, tracker, SYS_HOT);
    let Some((menu, (x, y))) = prepare_sys_menu(ctx, tracker.bar_hwnd) else { return };
    tracker.rtl = ctx.shared.borrow().gui.window(tracker.bar_hwnd).is_some_and(user::rtl::mirrored);
    let left = if tracker.rtl {
        let shared = ctx.shared.borrow();
        x - popup_layout(&shared, &shared.gui.menus.get(&menu).cloned().unwrap_or_default()).width
    } else {
        x
    };
    open_popup(ctx, memory, tracker, menu, left, y, 0, None);
}

fn open_bar_item(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &mut Tracker,
    index: i32,
) {
    if index == SYS_HOT {
        return open_sys_item(ctx, memory, tracker);
    }
    close_to(ctx, tracker, 0);
    set_bar_hot(ctx, tracker, index);
    let rects = bar_rects(&ctx.shared.borrow(), tracker.bar_hwnd);
    let item = ctx
        .shared
        .borrow()
        .gui
        .menus
        .get(&tracker.bar_menu)
        .and_then(|m| m.items.get(index as usize).cloned());
    menu_select(ctx, memory, tracker, tracker.bar_menu, index);
    if let (Some(item), Some(rect)) = (item, rects.get(index as usize)) {
        if item.submenu != 0 && item.flags & (MF_GRAYED | MF_DISABLED) == 0 {
            // (A mirrored window's: mirrored, its right edge at the
            // item's. Windows: File at 380..412 opens a popup at
            // 285..412; #822, run 50310332519.)
            tracker.rtl = ctx.shared.borrow().gui.window(tracker.bar_hwnd).is_some_and(user::rtl::mirrored);
            let left = if tracker.rtl {
                let shared = ctx.shared.borrow();
                let width = popup_layout(&shared, &shared.gui.menus.get(&item.submenu).cloned().unwrap_or_default()).width;
                bar_popup_left(true, *rect, width)
            } else {
                rect.left
            };
            open_popup(
                ctx,
                memory,
                tracker,
                item.submenu,
                left,
                // (At the item's bottom: Windows opens the popup of an
                // item at 8 31 40 50 at 8,50, and of one in a third
                // row at 8 69 74 88 at 8,88; #923, run 50468784227.)
                rect.bottom,
                index,
                Some(*rect),
            );
        }
    }
}

/// Item index of the popup at depth `level` under a screen point.
fn popup_hit(tracker: &Tracker, level: usize, x: i32, y: i32) -> Option<i32> {
    let popup = tracker.stack.get(level)?;
    let (lx, ly) = (x - popup.origin.0, y - popup.origin.1);
    if !Rect::new(0, 0, popup.layout.width, popup.layout.height).contains(lx, ly) {
        return None;
    }
    Some(
        popup
            .layout
            .rows
            .iter()
            .position(|r| r.contains(lx, ly))
            .map(|p| p as i32)
            .unwrap_or(-1),
    )
}

fn set_popup_hot(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &mut Tracker,
    level: usize,
    index: i32,
) {
    set_popup_hot_as(ctx, memory, tracker, level, index, true);
}

/// The popup at `level` has item `index` selected (-1: none); with
/// `open` (the pointer's, a mnemonic's) an item with a submenu opens it.
/// The Up and Down keys select such an item without opening it, as on
/// Windows: Right (Left in a mirrored menu) or Enter does (#845, run
/// 50324295889).
fn set_popup_hot_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker, level: usize, index: i32, open: bool) {
    if tracker.stack.get(level).map(|p| p.hot) == Some(index) {
        return;
    }
    close_to(ctx, tracker, level + 1);
    let menu = {
        let popup = &mut tracker.stack[level];
        popup.hot = index;
        popup.menu
    };
    redraw_popup(ctx, &tracker.stack[level]);
    publish(ctx, tracker);
    menu_select(ctx, memory, tracker, menu, index);
    if open {
        open_submenu(ctx, memory, tracker, level);
    }
}

/// The submenu of the item selected in the popup at `level` opened
/// beside it (nothing for an item with none, or a disabled one, or with
/// it open already); whether it is open now.
fn open_submenu(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker, level: usize) -> bool {
    if tracker.stack.len() > level + 1 {
        return true;
    }
    let Some(popup) = tracker.stack.get(level) else { return false };
    let (menu, index) = (popup.menu, popup.hot);
    let row = popup.layout.rows.get(index.max(0) as usize).copied();
    let item = ctx
        .shared
        .borrow()
        .gui
        .menus
        .get(&menu)
        .and_then(|m| m.items.get(index.max(0) as usize).cloned());
    if let (Some(item), Some(row)) = (item, row) {
        if index >= 0 && item.submenu != 0 && item.flags & (MF_GRAYED | MF_DISABLED) == 0 {
            let origin = tracker.stack[level].origin;
            let width = tracker.stack[level].layout.width;
            let avoid = Rect::new(
                origin.0,
                origin.1 + row.top,
                origin.0 + width,
                origin.1 + row.bottom,
            );
            // (A mirrored popup's submenu opens to its left, #845.)
            let left = if tracker.rtl {
                let shared = ctx.shared.borrow();
                let sub = popup_layout(&shared, &shared.gui.menus.get(&item.submenu).cloned().unwrap_or_default()).width;
                submenu_left(true, origin.0, width, sub)
            } else {
                submenu_left(false, origin.0, width, 0)
            };
            open_popup(
                ctx,
                memory,
                tracker,
                item.submenu,
                left,
                origin.1 + row.top - 3,
                index,
                Some(avoid),
            );
            return true;
        }
    }
    false
}

/// The submenu of the item selected in the last popup opened, its first
/// item selected: Right (Left in a mirrored menu) or Enter on it.
/// Whether there was one.
fn enter_submenu(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker) -> bool {
    let Some(level) = tracker.stack.len().checked_sub(1) else { return false };
    let popup = &tracker.stack[level];
    let has = selectable(ctx, popup.menu, popup.hot).is_some_and(|item| item.flags & MF_POPUP != 0);
    if !has || !open_submenu(ctx, memory, tracker, level) {
        return false;
    }
    let sub = tracker.stack[level + 1].menu;
    let hot = step_hot(ctx, sub, -1, 1);
    set_popup_hot_as(ctx, memory, tracker, level + 1, hot, false);
    true
}

fn selectable(ctx: &ApiContext, menu: u32, index: i32) -> Option<MenuItem> {
    let item = ctx
        .shared
        .borrow()
        .gui
        .menus
        .get(&menu)?
        .items
        .get(index.max(0) as usize)
        .cloned()?;
    (index >= 0 && item.flags & (MF_SEPARATOR | MF_GRAYED | MF_DISABLED) == 0).then_some(item)
}

fn step_hot(ctx: &ApiContext, menu: u32, current: i32, delta: i32) -> i32 {
    let items = ctx
        .shared
        .borrow()
        .gui
        .menus
        .get(&menu)
        .map(|m| m.items.clone())
        .unwrap_or_default();
    if items.is_empty() {
        return -1;
    }
    let n = items.len() as i32;
    let mut index = current;
    for _ in 0..n {
        index = if index < 0 && delta < 0 {
            n - 1
        } else {
            (index + delta).rem_euclid(n)
        };
        if items[index as usize].flags & MF_SEPARATOR == 0 {
            return index;
        }
    }
    current
}

/// The first item of `items` whose mnemonic is `key` (any case, any
/// character: "&Żółw" is Alt+Ż's, #771).
fn mnemonic_position(items: &[MenuItem], key: u16) -> Option<i32> {
    items
        .iter()
        .position(|item| mnemonic_of(&item.text).is_some_and(|m| same_key(m, key)))
        .map(|p| p as i32)
}

fn mnemonic_index(ctx: &ApiContext, menu: u32, key: u16) -> Option<i32> {
    let shared = ctx.shared.borrow();
    mnemonic_position(shared.gui.menus.get(&menu).map_or(&[][..], |m| &m.items[..]), key)
}

/// What a character typed in a menu chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyChoice {
    /// The item at this index: carried out (`true`) or only selected.
    Item(i32, bool),
    /// The menu closes.
    Close,
    /// Nothing (Windows beeps).
    Nothing,
}

use crate::win32::unicode::WM_MENUCHAR;

/// The owner's answer to WM_MENUCHAR for a menu of `count` items:
/// MNC_EXECUTE (2) and MNC_SELECT (3) name an item, MNC_CLOSE (1) closes
/// the menu, MNC_IGNORE (0) does nothing.
fn menuchar_choice(answer: u32, count: usize) -> KeyChoice {
    let index = answer & 0xFFFF;
    match answer >> 16 {
        2 | 3 if (index as usize) < count => KeyChoice::Item(index as i32, answer >> 16 == 2),
        1 => KeyChoice::Close,
        _ => KeyChoice::Nothing,
    }
}

/// The item of `menu` a typed character chooses: the one whose mnemonic it
/// is, else the one the owner names when asked by WM_MENUCHAR (the
/// character in the low word, as UTF-16 to a Unicode window and in the
/// code page to an ANSI one; the menu's flags, MF_POPUP or 0 for a menu
/// bar, in the high word), as Windows asks (Wine's MENU_FindItemByKey).
fn item_by_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &Tracker, menu: u32, key: u16) -> KeyChoice {
    if let Some(index) = mnemonic_index(ctx, menu, key) {
        return KeyChoice::Item(index, true);
    }
    if !tracker.notify {
        return KeyChoice::Nothing;
    }
    let popup = menu != tracker.bar_menu;
    let count = ctx.shared.borrow().gui.menus.get(&menu).map_or(0, |m| m.items.len());
    let flags = if popup { MF_POPUP } else { 0 };
    let answer = send(ctx, memory, tracker.owner, WM_MENUCHAR, u32::from(key) | (flags << 16), menu);
    menuchar_choice(answer, count)
}

/// The menu's owner has the mouse while its menu is up (#940, run
/// 50496517569 of scripts/windows-oracle/user940.c): after
/// WM_ENTERMENULOOP, before WM_INITMENUPOPUP, the window that had the
/// capture hears WM_CAPTURECHANGED with the owner in lParam (the owner
/// itself too, if it had it).
fn take_capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32) {
    user::set_capture(ctx, memory, owner);
}

/// The menu closed: the owner is told it lost the mouse
/// (WM_CAPTURECHANGED, lParam 0) before WM_EXITMENULOOP.
fn let_capture_go(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32) {
    if ctx.shared.borrow().gui.capture == owner {
        user::set_capture(ctx, memory, 0);
    }
}

/// Run the modal menu loop. Returns the chosen command id, or 0.
fn run_loop(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &mut Tracker,
    button_down: bool,
) -> u32 {
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.menu_tracking = true;
        shared.gui.menu_end = false;
    }
    // WM_ENTERIDLE(MSGF_MENU, the popup): the menu is up and waits for
    // input. A program finds the popup window by it (the MIRROR guest,
    // #821).
    enter_idle(ctx, memory, tracker);
    let result = if ended(ctx) || !user::interactive(ctx, memory) {
        close_to(ctx, tracker, 0);
        let_capture_go(ctx, memory, tracker.owner);
        0
    } else {
        // Meanwhile the desktop gives this program every click (`published`).
        ctx.shared.borrow().gui.shown.set_in_menu(true);
        let result = menu_loop(ctx, memory, tracker, button_down);
        ctx.shared.borrow().gui.shown.set_in_menu(false);
        result
    };
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.menu_tracking = false;
    shared.gui.menu_end = false;
    shared.gui.open_menus.clear();
    result
}

/// WM_ENTERIDLE(MSGF_MENU) to the menu's owner, with the last popup's
/// window (the owner's own with none open): the menu loop has nothing
/// to do. Windows sends it each time its loop goes idle, so after each
/// input event it took with no more waiting (#844: 13 times for six
/// keys pressed and let go, run 50324295889).
fn enter_idle(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &Tracker) {
    let window = tracker.stack.last().map_or(tracker.owner, |popup| popup.hwnd);
    send(ctx, memory, tracker.owner, user::WM_ENTERIDLE, crate::win32::inputhook::MSGF_MENU, window);
}

/// EndMenu was called (from WM_ENTERIDLE, a timer, a hook): the loop
/// ends, choosing nothing.
fn ended(ctx: &ApiContext) -> bool {
    core::mem::take(&mut ctx.shared.borrow_mut().gui.menu_end)
}

fn menu_loop(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &mut Tracker,
    mut button_down: bool,
) -> u32 {
    let mut result = 0u32;
    let mut first = true;
    loop {
        // Idle again, with nothing more to take (the first time
        // `run_loop` said so).
        if !core::mem::take(&mut first) && ctx.shared.borrow().gui.input.is_empty() {
            enter_idle(ctx, memory, tracker);
        }
        if ended(ctx) {
            break;
        }
        let Some(event) = user::next_raw_input(ctx, memory) else {
            break;
        };
        if std::env::var_os("OTW_TRACE_MSG").is_some() {
            eprintln!("[menu] event {event:?}");
        }
        // The thread's message filter hooks first (MSGF_MENU, #802): the
        // mouse's to the owner, which has it captured meanwhile.
        if crate::win32::inputhook::filter_raw(ctx, memory, crate::win32::inputhook::MSGF_MENU, tracker.owner, &event) {
            continue;
        }
        match event {
            RawInput::Move { x, y } => {
                let mut handled = false;
                for level in (0..tracker.stack.len()).rev() {
                    if let Some(index) = popup_hit(tracker, level, x, y) {
                        if index >= 0 || level + 1 == tracker.stack.len() {
                            set_popup_hot(ctx, memory, tracker, level, index);
                        }
                        handled = true;
                        break;
                    }
                }
                if !handled && tracker.bar_hwnd != 0 && (button_down || !tracker.stack.is_empty()) {
                    let rects = bar_rects(&ctx.shared.borrow(), tracker.bar_hwnd);
                    if let Some(index) = rects.iter().position(|r| r.contains(x, y)) {
                        if index as i32 != tracker.bar_hot {
                            open_bar_item(ctx, memory, tracker, index as i32);
                        }
                    }
                }
            }
            RawInput::Button {
                x, y, down: true, ..
            } => {
                button_down = true;
                let in_popup =
                    (0..tracker.stack.len()).any(|level| popup_hit(tracker, level, x, y).is_some());
                if in_popup {
                    continue;
                }
                if tracker.bar_hwnd != 0 {
                    let rects = bar_rects(&ctx.shared.borrow(), tracker.bar_hwnd);
                    if let Some(index) = rects.iter().position(|r| r.contains(x, y)) {
                        if index as i32 == tracker.bar_hot && !tracker.stack.is_empty() {
                            break;
                        }
                        open_bar_item(ctx, memory, tracker, index as i32);
                        continue;
                    }
                }
                break;
            }
            RawInput::Button {
                x, y, down: false, ..
            } => {
                button_down = false;
                let mut chosen = None;
                for level in (0..tracker.stack.len()).rev() {
                    if let Some(index) = popup_hit(tracker, level, x, y) {
                        let menu = tracker.stack[level].menu;
                        if let Some(item) = selectable(ctx, menu, index) {
                            if item.flags & MF_POPUP == 0 {
                                chosen = Some(item.id);
                            }
                        }
                        break;
                    }
                }
                if let Some(id) = chosen {
                    result = id;
                    break;
                }
            }
            RawInput::Key { vk, down: true, ch, .. } => {
                let depth = tracker.stack.len();
                match vk {
                    0x1B => {
                        if depth > 1 || (depth == 1 && tracker.bar_hwnd == 0) {
                            close_to(ctx, tracker, depth - 1);
                            if tracker.stack.is_empty() {
                                break;
                            }
                            // (The item it came from is the one selected
                            // again, as on Windows.)
                            let parent = &tracker.stack[depth - 2];
                            let (menu, hot) = (parent.menu, parent.hot);
                            menu_select(ctx, memory, tracker, menu, hot);
                        } else if depth == 1 {
                            close_to(ctx, tracker, 0);
                        } else {
                            break;
                        }
                    }
                    0x12 | 0xA4 | 0xA5 | 0x79 => break,
                    0x26 | 0x28 => {
                        if depth == 0 {
                            if tracker.bar_hot >= 0 || tracker.bar_hot == SYS_HOT {
                                let index = tracker.bar_hot;
                                open_bar_item(ctx, memory, tracker, index);
                                if !tracker.stack.is_empty() {
                                    let menu = tracker.stack[0].menu;
                                    let hot = step_hot(ctx, menu, -1, 1);
                                    set_popup_hot_as(ctx, memory, tracker, 0, hot, false);
                                }
                            }
                        } else {
                            let level = depth - 1;
                            let menu = tracker.stack[level].menu;
                            let hot = step_hot(
                                ctx,
                                menu,
                                tracker.stack[level].hot,
                                if vk == 0x26 { -1 } else { 1 },
                            );
                            set_popup_hot_as(ctx, memory, tracker, level, hot, false);
                        }
                    }
                    0x25 | 0x27 => {
                        // (A mirrored menu's arrow keys are turned
                        // round, #845: from here on Right is the key
                        // that opens a submenu and goes on along the
                        // bar.)
                        let mirrored = if depth > 0 { tracker.rtl } else { ctx.shared.borrow().gui.window(tracker.bar_hwnd).is_some_and(user::rtl::mirrored) };
                        let vk = if vk == forward_key(mirrored) { 0x27 } else { 0x25 };
                        if vk == 0x27 && enter_submenu(ctx, memory, tracker) {
                            // Into the submenu.
                        } else if vk == 0x27 && depth > 1 && tracker.stack[depth - 1].hot < 0 {
                            // One the pointer opened: its first item.
                            let sub = tracker.stack[depth - 1].menu;
                            let hot = step_hot(ctx, sub, -1, 1);
                            set_popup_hot_as(ctx, memory, tracker, depth - 1, hot, false);
                        } else if vk == 0x25 && depth > 1 {
                            // Back to the popup it came from, whose item
                            // is the one selected again.
                            close_to(ctx, tracker, depth - 1);
                            let parent = &tracker.stack[depth - 2];
                            let (menu, hot) = (parent.menu, parent.hot);
                            menu_select(ctx, memory, tracker, menu, hot);
                        } else if tracker.bar_hwnd != 0 {
                            let count = ctx
                                .shared
                                .borrow()
                                .gui
                                .menus
                                .get(&tracker.bar_menu)
                                .map(|m| m.items.len() as i32)
                                .unwrap_or(0);
                            let sys = tracker.sys_menu != 0;
                            if count > 0 || sys {
                                let next = ring_step(count, sys, tracker.bar_hot, if vk == 0x25 { -1 } else { 1 });
                                let reopen = depth > 0;
                                if reopen {
                                    open_bar_item(ctx, memory, tracker, next);
                                    if !tracker.stack.is_empty() {
                                        let menu = tracker.stack[0].menu;
                                        let hot = step_hot(ctx, menu, -1, 1);
                                        set_popup_hot_as(ctx, memory, tracker, 0, hot, false);
                                    }
                                } else {
                                    select_bar_item(ctx, memory, tracker, next);
                                }
                            }
                        }
                    }
                    0x0D => {
                        if depth == 0 {
                            if tracker.bar_hot >= 0 || tracker.bar_hot == SYS_HOT {
                                let index = tracker.bar_hot;
                                open_bar_item(ctx, memory, tracker, index);
                            }
                        } else {
                            let popup = &tracker.stack[depth - 1];
                            if let Some(item) = selectable(ctx, popup.menu, popup.hot) {
                                if item.flags & MF_POPUP == 0 {
                                    result = item.id;
                                    break;
                                }
                                enter_submenu(ctx, memory, tracker);
                            }
                        }
                    }
                    _ => {
                        if let Some(ch) = ch.and_then(|c| u16::try_from(c).ok()).filter(|&c| c >= 0x20) {
                            let menu = if depth == 0 { tracker.bar_menu } else { tracker.stack[depth - 1].menu };
                            match item_by_key(ctx, memory, tracker, menu, ch) {
                                KeyChoice::Item(index, _) if depth == 0 => {
                                    open_bar_item(ctx, memory, tracker, index);
                                    if !tracker.stack.is_empty() {
                                        let menu = tracker.stack[0].menu;
                                        let hot = step_hot(ctx, menu, -1, 1);
                                        set_popup_hot_as(ctx, memory, tracker, 0, hot, false);
                                    }
                                }
                                KeyChoice::Item(index, execute) => {
                                    set_popup_hot(ctx, memory, tracker, depth - 1, index);
                                    if let Some(item) = selectable(ctx, menu, index).filter(|_| execute) {
                                        if item.flags & MF_POPUP == 0 {
                                            result = item.id;
                                            break;
                                        }
                                    }
                                }
                                KeyChoice::Close => break,
                                KeyChoice::Nothing => {}
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    close_to(ctx, tracker, 0);
    set_bar_hot(ctx, tracker, -1);
    let_capture_go(ctx, memory, tracker.owner);
    if tracker.notify {
        send(ctx, memory, tracker.owner, WM_MENUSELECT, 0xFFFF_0000, 0);
        send(ctx, memory, tracker.owner, WM_EXITMENULOOP, 0, 0);
    }
    result
}

/// The system menu a window's menu bar leads to (0: it has none).
fn bar_sys_menu(ctx: &ApiContext, hwnd: u32) -> u32 {
    let has = ctx.shared.borrow().gui.window(hwnd).is_some_and(has_sys_menu);
    if has {
        sys_menu(ctx, hwnd)
    } else {
        0
    }
}

/// DefWindowProc handling of a click on the menu bar.
pub fn track_menu_bar(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    x: i32,
    y: i32,
) {
    let menu = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| w.menu)
        .unwrap_or(0);
    if menu == 0 {
        return;
    }
    let rects = bar_rects(&ctx.shared.borrow(), hwnd);
    let Some(index) = rects.iter().position(|r| r.contains(x, y)) else {
        return;
    };
    send(ctx, memory, hwnd, WM_ENTERMENULOOP, 0, 0);
    send(ctx, memory, hwnd, WM_INITMENU, menu, 0);
    take_capture(ctx, memory, hwnd);
    let mut tracker = Tracker {
        owner: hwnd,
        bar_hwnd: hwnd,
        bar_menu: menu,
        bar_hot: -1,
        sys_menu: bar_sys_menu(ctx, hwnd),
        stack: Vec::new(),
        notify: true,
        rtl: false,
    };
    open_bar_item(ctx, memory, &mut tracker, index as i32);
    let command = run_loop(ctx, memory, &mut tracker, true);
    if command != 0 {
        let command_message = if command >= 0xF000 {
            user::WM_SYSCOMMAND
        } else {
            WM_COMMAND
        };
        user::post(ctx, hwnd, command_message, command, 0);
    }
}

/// Keyboard activation of the menu bar (Alt, F10 or Alt+letter).
pub fn key_menu(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, ch: u32) {
    let menu = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .filter(|w| has_menu_bar(w))
        .map(|w| w.menu)
        .unwrap_or(0);
    if menu == 0 {
        return;
    }
    let mut tracker = Tracker {
        owner: hwnd,
        bar_hwnd: hwnd,
        bar_menu: menu,
        bar_hot: -1,
        sys_menu: bar_sys_menu(ctx, hwnd),
        stack: Vec::new(),
        notify: true,
        rtl: false,
    };
    // The character of Alt+letter: UTF-16 from a Unicode window's
    // WM_SYSCHAR, the code page's from an ANSI one's.
    let start = if ch != 0 {
        let key = crate::win32::unicode::char_unit(ch);
        match item_by_key(ctx, memory, &tracker, menu, key) {
            KeyChoice::Item(index, _) => Some(index),
            _ => return,
        }
    } else {
        None
    };
    send(ctx, memory, hwnd, WM_ENTERMENULOOP, 0, 0);
    send(ctx, memory, hwnd, WM_INITMENU, menu, 0);
    take_capture(ctx, memory, hwnd);
    match start {
        Some(index) => {
            open_bar_item(ctx, memory, &mut tracker, index);
            if !tracker.stack.is_empty() {
                let menu = tracker.stack[0].menu;
                let hot = step_hot(ctx, menu, -1, 1);
                set_popup_hot(ctx, memory, &mut tracker, 0, hot);
            }
        }
        // (The bar alone: its first item selected and no popup; the
        // owner is told, #864.)
        None => select_bar_item(ctx, memory, &mut tracker, 0),
    }
    let command = run_loop(ctx, memory, &mut tracker, false);
    if command != 0 {
        let command_message = if command >= 0xF000 {
            user::WM_SYSCOMMAND
        } else {
            WM_COMMAND
        };
        user::post(ctx, hwnd, command_message, command, 0);
    }
}

/// Where `TrackPopupMenu` puts a menu of `size` asked for at (x, y):
/// aligned to the point as `flags` say (TPM_CENTERALIGN, TPM_RIGHTALIGN;
/// TPM_VCENTERALIGN, TPM_BOTTOMALIGN), and kept on the screen above the
/// taskbar: one that would run past the bottom opens upward from the
/// point, as Windows turns it (a notification-area icon's menu, asked for
/// at the pointer on the taskbar, #556), and never under the taskbar,
/// which is drawn over programs' windows.
fn place_tracked(x: i32, y: i32, (width, height): (i32, i32), (sw, sh): (i32, i32), flags: u32) -> (i32, i32) {
    let px = match flags & 0xC {
        4 => x - width / 2,
        8 => x - width,
        _ => x,
    };
    let py = match flags & 0x30 {
        0x10 => y - height / 2,
        0x20 => y - height,
        _ => y,
    };
    let bottom = sh - user::TASKBAR_HEIGHT;
    let py = if py + height > bottom && y - height >= 0 { y - height } else { py };
    let px = px.min(sw - width).max(0);
    let py = py.min(bottom - height).max(0);
    (px, py)
}

/// TrackPopupMenu's TPM_LAYOUTRTL: the popup mirrored.
const TPM_LAYOUTRTL: u32 = 0x8000;

/// TrackPopupMenu's flags as a mirrored (WS_EX_LAYOUTRTL) owner turns
/// them: TPM_LEFTALIGN and TPM_RIGHTALIGN change places, so the default
/// puts the popup's *right* edge at the point. As Windows Server 2022
/// and 2025 (#821, run 50310332519 of the MIRROR guest): a 164 wide menu
/// tracked at x 300 is at 136..300 for a mirrored owner, at 300..464
/// with TPM_RIGHTALIGN, and at 300..464 for an unmirrored owner, with
/// TPM_LAYOUTRTL too (which mirrors the popup, not its place).
fn tracked_align(flags: u32, owner_mirrored: bool) -> u32 {
    match flags & 0xC {
        0 if owner_mirrored => flags | 0x8,
        8 if owner_mirrored => flags & !0xC,
        _ => flags,
    }
}

fn track_popup(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    menu: u32,
    flags: u32,
    x: i32,
    y: i32,
    owner: u32,
) -> u32 {
    let notify = flags & 0x80 == 0;
    let owner_mirrored = ctx.shared.borrow().gui.window(owner).is_some_and(user::rtl::mirrored);
    let mut tracker = Tracker {
        owner,
        bar_hwnd: 0,
        bar_menu: 0,
        bar_hot: -1,
        sys_menu: 0,
        stack: Vec::new(),
        notify,
        rtl: owner_mirrored || flags & TPM_LAYOUTRTL != 0,
    };
    if notify {
        send(ctx, memory, owner, WM_ENTERMENULOOP, 1, 0);
        send(ctx, memory, owner, WM_INITMENU, menu, 0);
    }
    take_capture(ctx, memory, owner);
    let layout = {
        let shared = ctx.shared.borrow();
        popup_layout(&shared, &shared.gui.menus.get(&menu).cloned().unwrap_or_default())
    };
    let screen = ctx.shared.borrow().gui.screen;
    let (px, py) = place_tracked(x, y, (layout.width, layout.height), screen, tracked_align(flags, owner_mirrored));
    open_popup(ctx, memory, &mut tracker, menu, px, py, 0, None);
    let right_drag = ctx.shared.borrow().gui.keys[0x02] & 0x80 != 0;
    let command = run_loop(ctx, memory, &mut tracker, right_drag);
    if flags & 0x100 != 0 {
        return command;
    }
    if command != 0 {
        user::post(ctx, owner, WM_COMMAND, command, 0);
    }
    (command != 0) as u32
}

// ── Accelerators ─────────────────────────────────────────────────────────

fn load_accelerators(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name_va: u32,
) -> u32 {
    let name = user::res_name(memory, name_va);
    let Some((va, size)) = user::find_resource_any(ctx, memory, instance, &ResName::Id(9), &name)
    else {
        return 0;
    };
    let bytes = memory.read_bytes(va, size as usize).unwrap_or_default();
    let mut entries = Vec::new();
    for chunk in bytes.chunks_exact(8) {
        let flags = u16::from_le_bytes([chunk[0], chunk[1]]) as u32;
        let key = u16::from_le_bytes([chunk[2], chunk[3]]) as u32;
        let cmd = u16::from_le_bytes([chunk[4], chunk[5]]) as u32;
        entries.push((flags & 0x7F, key, cmd));
        if flags & 0x80 != 0 {
            break;
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_handle() | 0x0060_0000;
    shared.gui.accelerators.insert(handle, entries);
    handle
}

fn translate_accelerator(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    table: u32,
    msg_va: u32,
) -> u32 {
    let message = user::read_message(memory, msg_va);
    let entries = ctx
        .shared
        .borrow()
        .gui
        .accelerators
        .get(&table)
        .cloned()
        .unwrap_or_default();
    let (shift, control, alt) = {
        let shared = ctx.shared.borrow();
        (
            shared.gui.keys[0x10] & 0x80 != 0,
            shared.gui.keys[0x11] & 0x80 != 0,
            shared.gui.keys[0x12] & 0x80 != 0,
        )
    };
    for (flags, key, cmd) in entries {
        let virt = flags & 0x1 != 0;
        let matched = match message.message {
            user::WM_KEYDOWN | user::WM_SYSKEYDOWN if virt => {
                key == message.wparam
                    && (flags & 0x4 != 0) == shift
                    && (flags & 0x8 != 0) == control
                    && (flags & 0x10 != 0) == alt
            }
            user::WM_CHAR | user::WM_SYSCHAR if !virt => {
                key == message.wparam
                    && (flags & 0x10 != 0) == (message.message == user::WM_SYSCHAR)
            }
            _ => false,
        };
        if matched {
            let menu = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| w.menu)
                .unwrap_or(0);
            if menu != 0 {
                send(ctx, memory, hwnd, WM_INITMENU, menu, 0);
            }
            send(ctx, memory, hwnd, WM_COMMAND, make_long(cmd as i32, 1), 0);
            return 1;
        }
    }
    0
}

/// ModifyMenu's new item for `old`: without MF_POPUP, an item that opens a
/// submenu keeps it, as Windows changes only the text, type, state and ID
/// (it sets the item as SetMenuItemInfo does, without MIIM_SUBMENU: Wine's
/// MENU_mnu2mnuii). Notepad++ names its menu bar's entries in its
/// language so, `ModifyMenuW(bar, i, MF_BYPOSITION, 0, name)`: replaced
/// whole, its menus opened nothing (#771).
fn keep_submenu(old: &MenuItem, mut new: MenuItem) -> MenuItem {
    if new.flags & MF_POPUP == 0 && old.submenu != 0 {
        new.submenu = old.submenu;
        new.flags |= MF_POPUP;
        new.id = 0;
    }
    new
}

// ── Item text in and out ─────────────────────────────────────────────────

/// A string a menu function was given: UTF-16 from a W function, else as
/// `text_from_a` takes it.
fn read_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<u16> {
    if wide {
        crate::win32::unicode::read_wstr(memory, va)
    } else {
        let bytes = read_cstr(memory, va);
        text_from_a(ctx, memory, &bytes)
    }
}

/// Give an item's text to a buffer of `capacity` characters at `buffer`,
/// as GetMenuString and GetMenuItemInfo do: UTF-16 to a W caller, as
/// `text_to_a` makes it to an A one, cut to the buffer with its NUL. No
/// buffer (or no room): nothing written. Returns the characters written,
/// or the text's length in the caller's characters when nothing was, and
/// whether it was written.
fn give_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16], buffer: u32, capacity: u32, wide: bool) -> (u32, bool) {
    if wide {
        if buffer == 0 || capacity == 0 {
            return (units.len() as u32, false);
        }
        let n = units.len().min(capacity as usize - 1);
        crate::win32::unicode::write_wide(memory, buffer, &units[..n], true);
        (n as u32, true)
    } else {
        let bytes = text_to_a(ctx, memory, units);
        if buffer == 0 || capacity == 0 {
            return (bytes.len() as u32, false);
        }
        let n = bytes.len().min(capacity as usize - 1);
        let _ = write_cstr(memory, buffer, &bytes[..n]);
        (n as u32, true)
    }
}

// ── MENUITEMINFO ─────────────────────────────────────────────────────────

const MIIM_STATE: u32 = 0x1;
const MIIM_ID: u32 = 0x2;
const MIIM_SUBMENU: u32 = 0x4;
const MIIM_CHECKMARKS: u32 = 0x8;
const MIIM_TYPE: u32 = 0x10;
const MIIM_DATA: u32 = 0x20;
const MIIM_STRING: u32 = 0x40;
const MIIM_FTYPE: u32 = 0x100;

/// An item's type flags (MFT_*: bitmap, owner-drawn, separator, breaks,
/// radio check, right-justified) and state flags (MFS_*).
const TYPE_FLAGS: u32 = 0x800 | 0x200 | 0x100 | 0x4 | 0x20 | 0x40 | 0x4000;
const STATE_FLAGS: u32 = 0x3 | 0x8 | 0x80 | 0x1000;

/// MENUITEMINFO field `index` in the process's layout: cbSize, fMask,
/// fType, fState, wID, hSubMenu, hbmpChecked, hbmpUnchecked, dwItemData,
/// dwTypeData, cch, hbmpItem.
fn mii(memory: &mut dyn GuestMemory, info: u32, index: usize) -> u32 {
    crate::win32::x64::View::new(memory, &crate::win32::x64::MENUITEMINFO, info).get32(memory, index)
}

fn set_mii(memory: &mut dyn GuestMemory, info: u32, index: usize, value: u32) {
    crate::win32::x64::View::new(memory, &crate::win32::x64::MENUITEMINFO, info).set(memory, index, value);
}

/// The text a MENUITEMINFO sets: with MIIM_STRING, or MIIM_TYPE of a
/// string item (MFT_STRING).
fn info_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u32, mask: u32, kind: u32, wide: bool) -> Option<Vec<u16>> {
    let string = mask & MIIM_STRING != 0 || (mask & MIIM_TYPE != 0 && kind & (MF_BITMAP | MF_OWNERDRAW | MF_SEPARATOR) == 0);
    let va = mii(memory, info, 9);
    (string && va >= 0x10000).then(|| read_text(ctx, memory, va, wide))
}

/// InsertMenuItem(menu, item, by position, MENUITEMINFO*): an item of the
/// info's type, state, ID or submenu and text, before the item named (at
/// the end when there is none).
fn insert_menu_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let info = args[3];
    let mask = mii(memory, info, 1);
    let kind = if mask & (MIIM_TYPE | MIIM_FTYPE) != 0 { mii(memory, info, 2) } else { 0 };
    let state = if mask & MIIM_STATE != 0 { mii(memory, info, 3) } else { 0 };
    let id = if mask & MIIM_ID != 0 { mii(memory, info, 4) } else { 0 };
    let submenu = if mask & MIIM_SUBMENU != 0 { mii(memory, info, 5) } else { 0 };
    let text = info_text(ctx, memory, info, mask, kind, wide);
    let mut flags = (kind & TYPE_FLAGS) | (state & STATE_FLAGS);
    if submenu != 0 {
        flags |= MF_POPUP;
    }
    if text.is_none() && flags & (MF_BITMAP | MF_OWNERDRAW | MF_SEPARATOR) == 0 {
        flags |= MF_SEPARATOR; // nothing to show: a separator
    }
    let item = MenuItem { flags, id, text: text.unwrap_or_default(), submenu };
    let by = if args[2] != 0 { MF_BYPOSITION } else { 0 };
    let location = locate(ctx, args[0], args[1], by);
    let mut shared = ctx.shared.borrow_mut();
    let (target, index) = location.unwrap_or((args[0], usize::MAX));
    let Some(record) = shared.gui.menus.get_mut(&target) else { return 0 };
    let at = index.min(record.items.len());
    record.items.insert(at, item);
    shared.gui.mark_dirty();
    1
}

/// SetMenuItemInfo(menu, item, by position, MENUITEMINFO*): the item
/// named (by command, in submenus too) takes what the mask says.
fn set_menu_item_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let info = args[3];
    let mask = mii(memory, info, 1);
    let kind = mii(memory, info, 2);
    let state = mii(memory, info, 3);
    let id = mii(memory, info, 4);
    let submenu = mii(memory, info, 5);
    let text = info_text(ctx, memory, info, mask, kind, wide);
    let by = if args[2] != 0 { MF_BYPOSITION } else { 0 };
    let Some((menu, index)) = locate(ctx, args[0], args[1], by) else { return 0 };
    let mut shared = ctx.shared.borrow_mut();
    let Some(item) = shared.gui.menus.get_mut(&menu).and_then(|m| m.items.get_mut(index)) else { return 0 };
    if mask & (MIIM_TYPE | MIIM_FTYPE) != 0 {
        item.flags = (item.flags & !TYPE_FLAGS) | (kind & TYPE_FLAGS);
    }
    if let Some(text) = text {
        item.text = text;
    }
    if mask & MIIM_STATE != 0 {
        item.flags = (item.flags & !STATE_FLAGS) | (state & STATE_FLAGS);
    }
    if mask & MIIM_ID != 0 {
        item.id = id;
    }
    if mask & MIIM_SUBMENU != 0 {
        item.submenu = submenu;
        if submenu != 0 {
            item.flags |= MF_POPUP;
        } else {
            item.flags &= !MF_POPUP;
        }
    }
    // A menu bar's item changed: its frame is drawn again.
    if let Some(owner) = shared.gui.windows.iter().find(|w| w.menu == menu).map(|w| w.hwnd) {
        if let Some(w) = shared.gui.window_mut(owner) {
            w.nc_dirty = true;
        }
    }
    shared.gui.mark_dirty();
    1
}

/// GetMenuItemInfo(menu, item, by position, MENUITEMINFO*): what the mask
/// asks for. The text (MIIM_STRING, or MIIM_TYPE of a string item) goes
/// to dwTypeData, cut to cch characters with its NUL, whole to a W
/// caller and in the code page to an A one; cch becomes the characters
/// given, or the text's length in the caller's characters when there is
/// no buffer (#771).
fn get_menu_item_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let by = if args[2] != 0 { MF_BYPOSITION } else { 0 };
    let item = locate(ctx, args[0], args[1], by).and_then(|(menu, index)| ctx.shared.borrow().gui.menus.get(&menu).and_then(|m| m.items.get(index).cloned()));
    let Some(item) = item else { return 0 };
    let info = args[3];
    let mask = mii(memory, info, 1);
    let kind = item.flags & TYPE_FLAGS;
    let state = item.flags & STATE_FLAGS;
    if mask & (MIIM_TYPE | MIIM_FTYPE) != 0 {
        set_mii(memory, info, 2, kind);
    }
    if mask & MIIM_STATE != 0 {
        set_mii(memory, info, 3, state);
    }
    if mask & MIIM_ID != 0 {
        set_mii(memory, info, 4, item.id);
    }
    if mask & MIIM_SUBMENU != 0 {
        set_mii(memory, info, 5, item.submenu);
    }
    if mask & MIIM_CHECKMARKS != 0 {
        set_mii(memory, info, 6, 0);
        set_mii(memory, info, 7, 0);
    }
    if mask & MIIM_DATA != 0 {
        set_mii(memory, info, 8, 0);
    }
    if mask & (MIIM_TYPE | MIIM_STRING) != 0 {
        if kind & (MF_BITMAP | MF_OWNERDRAW | MF_SEPARATOR) == 0 {
            let (va, capacity) = (mii(memory, info, 9), mii(memory, info, 10));
            let (count, _) = give_text(ctx, memory, &item.text, va, capacity, wide);
            set_mii(memory, info, 10, count);
        } else {
            set_mii(memory, info, 10, 0);
        }
    }
    1
}

// ── API surface ──────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateMenu" | "CreatePopupMenu" | "GetMenuCheckMarkDimensions" | "EndMenu" => 0,
        "DestroyMenu" | "GetMenu" | "GetMenuItemCount" | "DrawMenuBar" | "IsMenu"
        | "LoadMenuIndirectA" | "LoadMenuIndirectW" => 1,
        "LoadMenuW" => 2,
        "AppendMenuW" | "InsertMenuItemA" | "InsertMenuItemW" | "SetMenuItemInfoA" | "SetMenuItemInfoW"
        | "GetMenuItemInfoA" | "GetMenuItemInfoW" => 4,
        "InsertMenuW" | "ModifyMenuW" | "GetMenuStringW" => 5,
        "SetMenu"
        | "GetSubMenu"
        | "GetMenuItemID"
        | "GetSystemMenu"
        | "LoadMenuA"
        | "LoadAcceleratorsA"
        | "DestroyAcceleratorTable" => {
            if name == "DestroyAcceleratorTable" {
                1
            } else {
                2
            }
        }
        "CheckMenuItem"
        | "EnableMenuItem"
        | "GetMenuState"
        | "RemoveMenu"
        | "DeleteMenu"
        | "TranslateAcceleratorA"
        | "CopyAcceleratorTableA"
        | "HiliteMenuItem" => {
            if name == "HiliteMenuItem" {
                4
            } else {
                3
            }
        }
        "AppendMenuA" => 4,
        "InsertMenuA" | "ModifyMenuA" | "GetMenuStringA" | "SetMenuItemBitmaps"
        | "CheckMenuRadioItem" => 5,
        "TrackPopupMenu" => 7,
        "TrackPopupMenuEx" => 6,
        _ => return None,
    })
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
    count: usize,
) -> Option<ApiOutcome> {
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    match name {
        // EndMenu: the calling thread's menu, if one is up, closes.
        "EndMenu" => {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.menu_end = shared.gui.menu_tracking;
            ok(1)
        }
        "CreateMenu" => ok(new_menu(ctx, false)),
        "CreatePopupMenu" => ok(new_menu(ctx, true)),
        "LoadMenuA" => ok(load_menu(ctx, memory, args[0], args[1])),
        "LoadMenuW" => {
            let name = user::res_name_wide(memory, args[1]);
            ok(load_menu_named(ctx, memory, args[0], name))
        }
        "LoadMenuIndirectA" | "LoadMenuIndirectW" => ok(load_menu_template(ctx, memory, args[0])),
        "DestroyMenu" => {
            let mut shared = ctx.shared.borrow_mut();
            fn remove(gui: &mut crate::win32::GuiState, menu: u32, depth: usize) {
                if depth > 8 {
                    return;
                }
                if let Some(record) = gui.menus.remove(&menu) {
                    for item in record.items {
                        if item.submenu != 0 {
                            remove(gui, item.submenu, depth + 1);
                        }
                    }
                }
            }
            let existed = shared.gui.menus.contains_key(&args[0]);
            remove(&mut shared.gui, args[0], 0);
            ok(existed as u32)
        }
        "IsMenu" => ok(ctx.shared.borrow().gui.menus.contains_key(&args[0]) as u32),
        "GetMenu" => ok(ctx
            .shared
            .borrow()
            .gui
            .window(args[0])
            .map(|w| w.menu)
            .unwrap_or(0)),
        "SetMenu" => {
            // The window's frame before it has the menu: the client
            // area moves under the bar (or up where it was), which
            // WM_WINDOWPOSCHANGED then says (0x0037: neither
            // SWP_NOCLIENTSIZE nor SWP_NOCLIENTMOVE; #924, run
            // 50468784227).
            let frame = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(window) = shared.gui.window_mut(args[0]) else {
                    return ok(0);
                };
                let frame = user::nc_insets(window);
                window.menu = args[1];
                frame
            };
            // The client area changed: same as SWP_FRAMECHANGED.
            user::set_window_pos_framed(ctx, memory, args[0], 0, (0, 0, 0, 0), 0x1 | 0x2 | 0x4 | 0x10 | 0x20, Some(frame));
            ok(1)
        }
        "DrawMenuBar" => {
            // The bar is laid out again: changed items that wrap it into
            // more or fewer rows move the client area now (WM_NCCALCSIZE,
            // WM_WINDOWPOSCHANGED with SWP_FRAMECHANGED, WM_SIZE), not
            // when they were changed (#897, run 50468784227).
            let wraps = {
                let shared = ctx.shared.borrow();
                shared.gui.window(args[0]).is_some_and(|window| window.menu_rows != bar_rows(&shared, args[0]))
            };
            if wraps {
                user::set_window_pos(ctx, memory, args[0], 0, 0, 0, 0, 0, 0x1 | 0x2 | 0x4 | 0x10 | 0x20);
            }
            let mut shared = ctx.shared.borrow_mut();
            if let Some(window) = shared.gui.window_mut(args[0]) {
                window.nc_dirty = true;
            }
            shared.gui.mark_dirty();
            ok(1)
        }
        "GetSystemMenu" => {
            if args[1] != 0 {
                return ok(0);
            }
            ok(sys_menu(ctx, args[0]))
        }
        "GetSubMenu" => {
            let shared = ctx.shared.borrow();
            ok(shared
                .gui
                .menus
                .get(&args[0])
                .and_then(|m| m.items.get(args[1] as usize))
                .map(|i| i.submenu)
                .unwrap_or(0))
        }
        "GetMenuItemCount" => ok(ctx
            .shared
            .borrow()
            .gui
            .menus
            .get(&args[0])
            .map(|m| m.items.len() as u32)
            .unwrap_or(u32::MAX)),
        "GetMenuItemID" => {
            let shared = ctx.shared.borrow();
            ok(shared
                .gui
                .menus
                .get(&args[0])
                .and_then(|m| m.items.get(args[1] as usize))
                .map(|i| {
                    if i.flags & MF_POPUP != 0 {
                        u32::MAX
                    } else {
                        i.id
                    }
                })
                .unwrap_or(u32::MAX))
        }
        "GetMenuState" => {
            let Some((menu, index)) = locate(ctx, args[0], args[1], args[2]) else {
                return ok(u32::MAX);
            };
            let shared = ctx.shared.borrow();
            let item = &shared.gui.menus[&menu].items[index];
            if item.flags & MF_POPUP != 0 {
                let count = shared
                    .gui
                    .menus
                    .get(&item.submenu)
                    .map(|m| m.items.len() as u32)
                    .unwrap_or(0);
                ok((count << 8) | (item.flags & 0xFF))
            } else {
                ok(item.flags & 0xFFFF)
            }
        }
        "GetMenuStringA" | "GetMenuStringW" => {
            let Some((menu, index)) = locate(ctx, args[0], args[1], args[4]) else {
                return ok(0);
            };
            let text = ctx.shared.borrow().gui.menus[&menu].items[index]
                .text
                .clone();
            ok(give_text(ctx, memory, &text, args[2], args[3], name.ends_with('W')).0)
        }
        "CheckMenuItem" | "EnableMenuItem" => {
            let Some((menu, index)) = locate(ctx, args[0], args[1], args[2]) else {
                return ok(u32::MAX);
            };
            let mut shared = ctx.shared.borrow_mut();
            let item = &mut shared.gui.menus.get_mut(&menu).unwrap().items[index];
            let previous;
            if name == "CheckMenuItem" {
                previous = item.flags & MF_CHECKED;
                item.flags = (item.flags & !MF_CHECKED) | (args[2] & MF_CHECKED);
            } else {
                previous = item.flags & (MF_GRAYED | MF_DISABLED);
                item.flags = (item.flags & !(MF_GRAYED | MF_DISABLED))
                    | (args[2] & (MF_GRAYED | MF_DISABLED));
            }
            // A changed menu bar item needs its frame redrawn.
            let owner = shared
                .gui
                .windows
                .iter()
                .find(|w| w.menu == menu)
                .map(|w| w.hwnd);
            if let Some(owner) = owner {
                if let Some(w) = shared.gui.window_mut(owner) {
                    w.nc_dirty = true;
                }
            }
            ok(previous)
        }
        "CheckMenuRadioItem" => {
            let (first, last, check, flags) = (args[1], args[2], args[3], args[4]);
            let mut shared = ctx.shared.borrow_mut();
            let Some(menu) = shared.gui.menus.get_mut(&args[0]) else {
                return ok(0);
            };
            for (index, item) in menu.items.iter_mut().enumerate() {
                let key = if flags & MF_BYPOSITION != 0 {
                    index as u32
                } else {
                    item.id
                };
                if key >= first && key <= last {
                    if key == check {
                        item.flags |= MF_CHECKED;
                    } else {
                        item.flags &= !MF_CHECKED;
                    }
                }
            }
            ok(1)
        }
        "HiliteMenuItem" => ok(1),
        "AppendMenuA" | "InsertMenuA" | "ModifyMenuA" | "AppendMenuW" | "InsertMenuW" | "ModifyMenuW" => {
            let (menu, position, flags, id, data) = if name.starts_with("AppendMenu") {
                (args[0], u32::MAX, args[1] | MF_BYPOSITION, args[2], args[3])
            } else {
                (args[0], args[1], args[2], args[3], args[4])
            };
            // The item's text: whole from a W function, through the code
            // page from a program's A one (#771).
            let text = if flags & (MF_BITMAP | MF_OWNERDRAW | MF_SEPARATOR) == 0 && data >= 0x10000 {
                read_text(ctx, memory, data, name.ends_with('W'))
            } else {
                Vec::new()
            };
            let item = MenuItem {
                flags: flags & !(MF_BYPOSITION) & 0xFFFF,
                id: if flags & MF_POPUP != 0 { 0 } else { id },
                text,
                submenu: if flags & MF_POPUP != 0 { id } else { 0 },
            };
            if name.starts_with("ModifyMenu") {
                let Some((target, index)) = locate(ctx, menu, position, flags) else {
                    return ok(0);
                };
                let mut shared = ctx.shared.borrow_mut();
                let slot = &mut shared.gui.menus.get_mut(&target).unwrap().items[index];
                *slot = keep_submenu(slot, item);
                shared.gui.mark_dirty();
                return ok(1);
            }
            let location = if position == u32::MAX {
                None
            } else {
                locate(ctx, menu, position, flags)
            };
            let mut shared = ctx.shared.borrow_mut();
            let (target, index) = match location {
                Some(found) => found,
                None => (
                    menu,
                    shared
                        .gui
                        .menus
                        .get(&menu)
                        .map(|m| m.items.len())
                        .unwrap_or(0),
                ),
            };
            let Some(record) = shared.gui.menus.get_mut(&target) else {
                return ok(0);
            };
            record.items.insert(index.min(record.items.len()), item);
            ok(1)
        }
        "RemoveMenu" | "DeleteMenu" => {
            let Some((menu, index)) = locate(ctx, args[0], args[1], args[2]) else {
                return ok(0);
            };
            let mut shared = ctx.shared.borrow_mut();
            let item = shared.gui.menus.get_mut(&menu).unwrap().items.remove(index);
            if name == "DeleteMenu" && item.submenu != 0 {
                shared.gui.menus.remove(&item.submenu);
            }
            ok(1)
        }
        "InsertMenuItemA" | "InsertMenuItemW" => ok(insert_menu_item(ctx, memory, args, name.ends_with('W'))),
        "SetMenuItemInfoA" | "SetMenuItemInfoW" => ok(set_menu_item_info(ctx, memory, args, name.ends_with('W'))),
        "GetMenuItemInfoA" | "GetMenuItemInfoW" => ok(get_menu_item_info(ctx, memory, args, name.ends_with('W'))),
        "SetMenuItemBitmaps" => ok(1),
        "GetMenuCheckMarkDimensions" => ok(make_long(user::MENU_CHECK, user::MENU_CHECK)),
        "TrackPopupMenu" | "TrackPopupMenuEx" => {
            let (menu, flags, x, y, owner) = if name == "TrackPopupMenu" {
                (args[0], args[1], args[2] as i32, args[3] as i32, args[5])
            } else {
                (args[0], args[1], args[2] as i32, args[3] as i32, args[4])
            };
            ok(track_popup(ctx, memory, menu, flags, x, y, owner))
        }
        "LoadAcceleratorsA" => ok(load_accelerators(ctx, memory, args[0], args[1])),
        "DestroyAcceleratorTable" => {
            ctx.shared.borrow_mut().gui.accelerators.remove(&args[0]);
            ok(1)
        }
        "TranslateAcceleratorA" => ok(translate_accelerator(
            ctx, memory, args[0], args[1], args[2],
        )),
        "CopyAcceleratorTableA" => {
            let entries = ctx
                .shared
                .borrow()
                .gui
                .accelerators
                .get(&args[0])
                .cloned()
                .unwrap_or_default();
            if args[1] == 0 {
                return ok(entries.len() as u32);
            }
            // ACCEL: fVirt (byte, padded), key, cmd: six bytes each.
            let mut bytes = Vec::new();
            for (flags, key, cmd) in entries.iter().take(args[2] as usize) {
                bytes.push(*flags as u8);
                bytes.push(0);
                bytes.extend_from_slice(&(*key as u16).to_le_bytes());
                bytes.extend_from_slice(&(*cmd as u16).to_le_bytes());
            }
            let _ = memory.write_bytes(args[1], &bytes);
            ok(entries.len().min(args[2] as usize) as u32)
        }
        _ => None,
    }
}

#[cfg(test)]
mod placing {
    use super::place_tracked;

    #[test]
    fn a_tracked_menu_keeps_to_its_point_and_stays_above_the_taskbar() {
        let screen = (1920, 1080);
        // Anywhere with room: at the point, or aligned to it.
        assert_eq!(place_tracked(500, 400, (120, 60), screen, 0), (500, 400));
        // #821, as Windows (run 50310332519 of the MIRROR guest): a
        // mirrored owner turns TPM_LEFTALIGN and TPM_RIGHTALIGN round; a
        // 164 wide menu tracked at 300 is at 136..300, with
        // TPM_RIGHTALIGN at 300..464; TPM_LAYOUTRTL moves nothing.
        use super::{bar_popup_left, tracked_align};
        assert_eq!(place_tracked(300, 200, (164, 60), screen, tracked_align(0, true)), (136, 200));
        assert_eq!(place_tracked(300, 200, (164, 60), screen, tracked_align(0x8, true)), (300, 200));
        assert_eq!(place_tracked(300, 200, (164, 60), screen, tracked_align(0x8000, false)), (300, 200));
        assert_eq!(tracked_align(0x4 | 0x100, true), 0x4 | 0x100, "TPM_CENTERALIGN stays");
        // #822: a mirrored window's menu bar popup ends at its item's
        // right (File at 380..412: 285..412), its window menu at the
        // client area's right.
        let item = crate::win32::gfx::Rect::new(380, 150, 412, 169);
        assert_eq!(bar_popup_left(true, item, 127), 285);
        assert_eq!(bar_popup_left(false, item, 127), 380);
        assert_eq!(place_tracked(500, 400, (120, 60), screen, 0x8 | 0x20), (380, 340));
        assert_eq!(place_tracked(500, 400, (120, 60), screen, 0x4 | 0x10), (440, 370));
        // At a notification-area icon (the pointer on the taskbar): above
        // the taskbar, not under it, whatever the program's flags.
        for flags in [0, 0x2, 0x20 | 0x2] {
            let (x, y) = place_tracked(1768, 1066, (120, 50), screen, flags);
            assert!(y + 50 <= 1080 - 28, "{flags:#x}: {y}");
            assert_eq!(x, 1768.min(1920 - 120));
        }
        // Running past the bottom of the work area: turned upward.
        assert_eq!(place_tracked(300, 1000, (100, 200), screen, 0), (300, 800));
        // Too tall for either way: as low as it goes, never off the top.
        assert_eq!(place_tracked(300, 100, (100, 1000), screen, 0), (300, 52));
        assert_eq!(place_tracked(300, 100, (100, 2000), screen, 0).1, 0);
    }
}

#[cfg(test)]
mod tracking {
    use super::*;
    use crate::win32::{ApiContext, GuestMenu, MenuItem};

    fn text(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// A popup menu 0x500 (One, a submenu 0x501, Three) open in a window
    /// at 300,200 (mirrored with `rtl`), its second item selected.
    fn with_popup(rtl: bool) -> (ApiContext, i32, i32) {
        let ctx = ApiContext::default();
        let (width, height) = {
            let mut shared = ctx.shared.borrow_mut();
            let items = vec![
                MenuItem { id: 601, text: text("One"), ..Default::default() },
                MenuItem { flags: MF_POPUP, text: text("Two"), submenu: 0x501, ..Default::default() },
                MenuItem { id: 603, text: text("Three"), ..Default::default() },
            ];
            shared.gui.menus.insert(0x500, GuestMenu { items, popup: true });
            let layout = popup_layout(&shared, &shared.gui.menus[&0x500].clone());
            let ex_style = if rtl { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
            shared.gui.windows.push(GuestWindow { hwnd: 0x90, class: "#32768".into(), x: 300, y: 200, width: layout.width, height: layout.height, style: WS_POPUP, ex_style, visible: true, ..Default::default() });
            shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "Owner".into(), width: 400, height: 300, visible: true, ..Default::default() });
            shared.gui.open_menus = vec![(0x500, 0x90, 1)];
            shared.gui.menu_tracking = true;
            (layout.width, layout.height)
        };
        (ctx, width, height)
    }

    /// #844 (Windows Server 2022 and 2025, run 50324295889): an open
    /// popup's items are told by GetMenuItemRect on the screen, with no
    /// window or the owner alike (there 3,3 to 150,25 and so on of a
    /// popup 153 wide with rows 22 high); a menu not open: it fails.
    #[test]
    fn get_menu_item_rect_tells_an_open_popups_items() {
        for rtl in [false, true] {
            let (ctx, width, _) = with_popup(rtl);
            let shared = ctx.shared.borrow();
            let first = item_rect(&shared, 0, 0x500, 0).unwrap();
            assert_eq!(first, Rect::new(303, 203, 300 + width - 3, 203 + ITEM_HEIGHT), "rtl {rtl}");
            assert_eq!(item_rect(&shared, 0x10, 0x500, 2).unwrap(), Rect::new(303, 203 + 2 * ITEM_HEIGHT, 300 + width - 3, 203 + 3 * ITEM_HEIGHT));
            assert_eq!(item_rect(&shared, 0, 0x500, 3), None, "past the last");
            assert_eq!(item_rect(&shared, 0, 0x501, 0), None, "a menu that is not open");
        }
    }

    /// #844: GetMenuBarInfo(the popup's window, OBJID_CLIENT, 0) is the
    /// items' area, its menu, fBarFocused and fFocused; of an item (from
    /// 1) its rectangle, fFocused for the one selected; past the last
    /// it fails; OBJID_CLIENT of a window that is no menu fails with
    /// ERROR_INVALID_MENU_HANDLE (1401).
    #[test]
    fn get_menu_bar_info_tells_a_popup() {
        const OBJID_CLIENT: u32 = 0xFFFF_FFFC;
        let (ctx, width, height) = with_popup(false);
        let shared = ctx.shared.borrow();
        let whole = bar_info(&shared, 0x90, OBJID_CLIENT, 0).unwrap();
        assert_eq!(whole, BarInfo { rect: Rect::new(303, 203, 300 + width - 3, 200 + height - 3), menu: 0x500, popup: 0, bar_focused: true, focused: true });
        let third = bar_info(&shared, 0x90, OBJID_CLIENT, 3).unwrap();
        assert_eq!((third.rect, third.focused), (item_rect(&shared, 0, 0x500, 2).unwrap(), false));
        assert!(bar_info(&shared, 0x90, OBJID_CLIENT, 2).unwrap().focused, "the item selected");
        assert_eq!(bar_info(&shared, 0x90, OBJID_CLIENT, 4), Err(0));
        assert_eq!(bar_info(&shared, 0x10, OBJID_CLIENT, 0), Err(1401));
        assert_eq!(bar_info(&shared, 0x10, 0xFFFF_FFFD, 0), Err(0), "a window with no menu bar");
    }

    /// MENUBARINFO in each layout: the handles at 20 and 24, or 8 bytes
    /// each at 24 and 32, then the flags' two bits.
    #[test]
    fn menubarinfo_is_written_in_the_process_layout() {
        let info = BarInfo { rect: Rect::new(1, 2, 3, 4), menu: 0x500, popup: 0x90, bar_focused: true, focused: false };
        let mut narrow = crate::win32::nt6::testing::Sparse::new(4);
        write_bar_info(&mut narrow, 0x3000, &info);
        let word = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| crate::kernel::memory::GuestMemory::read_u32(m, 0x3000 + at).unwrap_or(0);
        assert_eq!([word(&mut narrow, 4), word(&mut narrow, 16), word(&mut narrow, 20), word(&mut narrow, 24), word(&mut narrow, 28)], [1, 4, 0x500, 0x90, 1]);
        let mut wide = crate::win32::nt6::testing::Sparse::new(8);
        write_bar_info(&mut wide, 0x3000, &info);
        assert_eq!([word(&mut wide, 16), word(&mut wide, 24), word(&mut wide, 32), word(&mut wide, 40)], [4, 0x500, 0x90, 1]);
    }

    /// MN_GETHMENU to a popup menu's window is its menu.
    #[test]
    fn mn_gethmenu_is_the_popups_menu() {
        let (ctx, ..) = with_popup(false);
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        assert_eq!(menu_proc(&ctx, &mut memory, 0x90, 0x01E1, 0, 0), 0x500);
        assert_eq!(menu_proc(&ctx, &mut memory, 0x10, 0x01E1, 0, 0), 0);
    }

    /// #845 (run 50324295889): a submenu opens over its popup's last
    /// pixels, a mirrored popup's to its left; and a mirrored menu's
    /// Left is the key that opens it.
    #[test]
    fn a_mirrored_popups_submenu_is_at_its_left_and_left_opens_it() {
        assert_eq!(submenu_left(false, 300, 153, 148), 447);
        assert_eq!(submenu_left(true, 147, 153, 148), 2, "147..300's submenu at 2..150");
        assert_eq!((forward_key(false), forward_key(true)), (0x27, 0x25));
    }

    /// The menu's owner: what it is told while the menu is up. At each
    /// WM_ENTERIDLE(MSGF_MENU): the popups open and the last
    /// WM_MENUSELECT's item and menu.
    struct Owner<'a> {
        ctx: &'a ApiContext,
        memory: crate::win32::nt6::testing::Sparse,
        selected: (u32, u32),
        idles: Vec<(Vec<u32>, (u32, u32))>,
        /// The last WM_MENUSELECT's flags, and at each idle those and
        /// the popup windows' left, right and top.
        flags: u32,
        seen: Vec<(u32, Vec<(i32, i32, i32)>)>,
        /// EndMenu at this idle.
        end_at: Option<usize>,
        /// The input to come, an event at each idle (as a person's:
        /// the menu is idle between them).
        pending: std::collections::VecDeque<RawInput>,
    }

    impl GuestMemory for Owner<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest(&mut self, _func: u32, args: &[u32]) -> Option<u32> {
            match args[1] {
                WM_MENUSELECT => {
                    self.selected = (args[2] & 0xFFFF, args[3]);
                    self.flags = args[2] >> 16;
                }
                user::WM_ENTERIDLE => {
                    assert_eq!(args[2], crate::win32::inputhook::MSGF_MENU);
                    let open = self.ctx.shared.borrow().gui.open_menus.iter().map(|m| m.0).collect();
                    self.idles.push((open, self.selected));
                    let places = self.ctx.shared.borrow().gui.windows.iter().filter(|w| w.class == "#32768").map(|w| (w.x, w.x + w.width, w.y)).collect();
                    self.seen.push((self.flags, places));
                    if let Some(event) = self.pending.pop_front() {
                        self.ctx.shared.borrow_mut().gui.push_input(event);
                    }
                    if self.end_at == Some(self.idles.len()) {
                        let ctx = self.ctx;
                        dispatch(ctx, self, "EndMenu", &[], 0);
                    }
                }
                _ => {}
            }
            Some(0)
        }
    }

    /// The popup 0x500 (601, a submenu 0x501 of 611 and 612, 603)
    /// tracked at 300,200 by an owner (mirrored with `rtl`) with these
    /// keys pressed and let go; what the owner saw at each idle, the popup
    /// windows left open and the input left.
    fn tracked(rtl: bool, keys: &[u32], end_at: Option<usize>) -> (Vec<(Vec<u32>, (u32, u32))>, Vec<(i32, i32)>, usize) {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            let item = |id: u32, label: &str| MenuItem { id, text: text(label), ..Default::default() };
            shared.gui.menus.insert(0x500, GuestMenu { items: vec![item(601, "One"), MenuItem { flags: MF_POPUP, text: text("Two"), submenu: 0x501, ..Default::default() }, item(603, "Three")], popup: true });
            shared.gui.menus.insert(0x501, GuestMenu { items: vec![item(611, "First"), item(612, "Second")], popup: true });
            let ex_style = if rtl { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
            shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "Owner".into(), width: 400, height: 300, style: WS_POPUP, ex_style, wndproc: 0x7000_0000, visible: true, ..Default::default() });
        }
        let pending = keys.iter().flat_map(|&vk| [true, false].map(|down| RawInput::Key { vk, down, ch: None, origin: None, given: None })).collect();
        let mut owner = Owner { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), selected: (0, 0), idles: Vec::new(), flags: 0, seen: Vec::new(), end_at, pending };
        let spans = |ctx: &ApiContext| ctx.shared.borrow().gui.windows.iter().filter(|w| w.class == "#32768").map(|w| (w.x, w.x + w.width)).collect::<Vec<_>>();
        track_popup(&ctx, &mut owner, 0x500, 0x100, 300, 200, 0x10);
        let left = ctx.shared.borrow().gui.input.len() + owner.pending.len();
        (owner.idles, spans(&ctx), left)
    }

    /// #844, #845 (Windows Server 2022 and 2025, run 50324295889): Down
    /// selects an item, on one with a submenu without opening it; Right
    /// opens it with its first item selected; Left closes it; Enter
    /// opens it; Escape closes it, and each time the item it came from
    /// is the one selected again. WM_ENTERIDLE comes when the menu
    /// opens and after each event taken: 13 times for six keys pressed
    /// and let go.
    #[test]
    fn keys_walk_a_popup_and_its_submenu_and_the_owner_idles_after_each() {
        let (idles, _, left) = tracked(false, &[0x28, 0x28, 0x27, 0x25, 0x0D, 0x1B, 0x1B], None);
        assert_eq!(left, 1, "the last Escape's release is not the menu's");
        assert_eq!(idles.len(), 13);
        let after = |key: usize| idles[2 * key + 1].clone();
        assert_eq!(idles[0], (vec![0x500], (0, 0)), "opened");
        assert_eq!(after(0), (vec![0x500], (601, 0x500)), "Down");
        assert_eq!(after(1), (vec![0x500], (1, 0x500)), "Down: the submenu's item, not opened");
        assert_eq!(after(2), (vec![0x500, 0x501], (611, 0x501)), "Right");
        assert_eq!(after(3), (vec![0x500], (1, 0x500)), "Left");
        assert_eq!(after(4), (vec![0x500, 0x501], (611, 0x501)), "Enter");
        assert_eq!(after(5), (vec![0x500], (1, 0x500)), "Escape");
    }

    /// #845 (run 50324295889): in a mirrored window's menu Right does
    /// nothing on the submenu's item and Left opens it, to the popup's
    /// left; then Right closes it. EndMenu from WM_ENTERIDLE ends the
    /// menu there.
    #[test]
    fn a_mirrored_menus_arrow_keys_are_turned_round() {
        let (idles, popups, left) = tracked(true, &[0x28, 0x28, 0x27, 0x25, 0x27, 0x28], Some(8));
        let after = |key: usize| idles[2 * key + 1].clone();
        assert_eq!(after(2), (vec![0x500], (1, 0x500)), "Right: nothing");
        assert_eq!(after(3), (vec![0x500, 0x501], (611, 0x501)), "Left opens it");
        assert_eq!(idles.len(), 8, "EndMenu at the eighth");
        assert_eq!(left, 5, "the rest of the keys were not the menu's");
        assert_eq!(popups, [], "closed");
        // Where the submenu opened: its right edge over the popup's
        // first 3 pixels.
        let (ctx, ..) = with_popup(true);
        let shared = ctx.shared.borrow();
        let parent = shared.gui.window(0x90).unwrap();
        let sub = popup_layout(&shared, &GuestMenu { items: vec![MenuItem { id: 1, text: text("First"), ..Default::default() }], popup: true }).width;
        assert_eq!(submenu_left(true, parent.x, parent.width, sub) + sub, parent.x + 3);
    }

    const BAR: u32 = 0x600;
    const FILE: u32 = 0x601;
    const RECENT: u32 = 0x602;
    const EDIT: u32 = 0x603;
    const VIEW: u32 = 0x604;

    /// A framed window at 120,120, 300 x 200 (mirrored with `rtl`) with
    /// a menu bar: File (701, a submenu Recent of 711), Edit (703), View
    /// (704), as the MIRROR guest's.
    fn framed(rtl: bool) -> ApiContext {
        let ctx = ApiContext::default();
        let mut shared = ctx.shared.borrow_mut();
        let item = |id: u32, label: &str| MenuItem { id, text: text(label), ..Default::default() };
        let sub = |label: &str, submenu: u32| MenuItem { flags: MF_POPUP, text: text(label), submenu, ..Default::default() };
        shared.gui.menus.insert(BAR, GuestMenu { items: vec![sub("&File", FILE), sub("&Edit", EDIT), sub("&View", VIEW)], popup: false });
        shared.gui.menus.insert(FILE, GuestMenu { items: vec![item(701, "Open"), sub("Recent", RECENT)], popup: true });
        shared.gui.menus.insert(RECENT, GuestMenu { items: vec![item(711, "One")], popup: true });
        shared.gui.menus.insert(EDIT, GuestMenu { items: vec![item(703, "Copy")], popup: true });
        shared.gui.menus.insert(VIEW, GuestMenu { items: vec![item(704, "Zoom")], popup: true });
        let ex_style = if rtl { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "Frame".into(), x: 120, y: 120, width: 300, height: 200, style: 0x00CF_0000, ex_style, menu: BAR, wndproc: 0x7000_0000, visible: true, ..Default::default() });
        drop(shared);
        ctx
    }

    /// What the owner saw after each key: the menus open, the item
    /// selected, its menu and the flags; and the popups' places then.
    type Walk = Vec<(Vec<u32>, u32, u32, u32)>;

    /// The framed window's menu bar entered with SC_KEYMENU and `ch`
    /// ('f': File opened; 0: the bar alone), then these keys. The first
    /// entry is the menu as it opened. Also the system menu's handle.
    fn bar_walk(rtl: bool, ch: u32, keys: &[u32]) -> (Walk, Vec<Vec<(i32, i32, i32)>>, u32) {
        walk_bar(framed(rtl), ch, keys)
    }

    /// The same of a window made already.
    fn walk_bar(ctx: ApiContext, ch: u32, keys: &[u32]) -> (Walk, Vec<Vec<(i32, i32, i32)>>, u32) {
        let pending = keys.iter().flat_map(|&vk| [true, false].map(|down| RawInput::Key { vk, down, ch: None, origin: None, given: None })).collect();
        let mut owner = Owner { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), selected: (0, 0), idles: Vec::new(), flags: 0, seen: Vec::new(), end_at: Some(2 * keys.len() + 1), pending };
        key_menu(&ctx, &mut owner, 0x10, ch);
        let at = |i: usize| (owner.idles[i].0.clone(), owner.idles[i].1 .0, owner.idles[i].1 .1, owner.seen[i].0);
        let walk = core::iter::once(0).chain((0..keys.len()).map(|key| 2 * key + 1)).map(at).collect();
        let places = core::iter::once(0).chain((0..keys.len()).map(|key| 2 * key + 1)).map(|i| owner.seen[i].1.clone()).collect();
        (walk, places, sys_menu(&ctx, 0x10))
    }

    const RIGHT: u32 = 0x27;
    const LEFT: u32 = 0x25;
    const DOWN: u32 = 0x28;
    /// SC_RESTORE, the system menu's first item: greyed in a restored
    /// window, so WM_MENUSELECT's flags are MF_SYSMENU | MF_HILITE |
    /// MF_GRAYED | MF_DISABLED.
    const RESTORE: u32 = 61728;

    /// #864 (Windows Server 2022 and 2025, run 50333635996, "File
    /// opened (SC_KEYMENU, f); Right, Right, Right, Left" and "File
    /// opened; Down (to Recent), Right, Right, Left, Left, Left"): the
    /// system menu is in the menu bar's ring, after its last item and
    /// before its first, and opens under the caption's icon with its
    /// first item selected (61728, flags 2083).
    #[test]
    fn the_system_menu_is_in_the_menu_bars_ring() {
        let (walk, places, sys) = bar_walk(false, 'f' as u32, &[RIGHT, RIGHT, RIGHT, LEFT]);
        assert_eq!(walk[0], (vec![FILE], 701, FILE, 0x80), "opened");
        assert_eq!(walk[1], (vec![EDIT], 703, EDIT, 0x80));
        assert_eq!(walk[2], (vec![VIEW], 704, VIEW, 0x80));
        assert_eq!(walk[3], (vec![sys], RESTORE, sys, 0x2083), "Right from the last item: the system menu");
        assert_eq!(walk[4], (vec![VIEW], 704, VIEW, 0x80), "and Left from there the last item again");
        // Under the caption's icon: the window's left frame (4), below
        // its caption (Windows: 128, top 150 with a frame of 8 and a
        // caption of 22).
        assert_eq!((places[3][0].0, places[3][0].2), (120 + 4, 120 + 4 + CAPTION_HEIGHT));
        let (walk, ..) = bar_walk(false, 'f' as u32, &[DOWN, RIGHT, RIGHT, LEFT, LEFT, LEFT]);
        assert_eq!(walk[1], (vec![FILE], 1, FILE, 0x90), "Down: Recent");
        assert_eq!(walk[2], (vec![FILE, RECENT], 711, RECENT, 0x80), "Right: its submenu");
        assert_eq!(walk[3], (vec![EDIT], 703, EDIT, 0x80));
        assert_eq!(walk[4], (vec![FILE], 701, FILE, 0x80));
        assert_eq!(walk[5], (vec![sys], RESTORE, sys, 0x2083), "Left from the first item");
        assert_eq!(walk[6], (vec![VIEW], 704, VIEW, 0x80));
    }

    /// The same in a WS_EX_LAYOUTRTL window (run 50333635996), whose
    /// keys are turned round: Right from File is the system menu (at
    /// the window's right, ending at the icon's right: 227..412 of a
    /// window 120..420 there), then View, then Edit.
    #[test]
    fn a_mirrored_bars_ring_goes_the_other_way() {
        let (walk, places, sys) = bar_walk(true, 'f' as u32, &[RIGHT, RIGHT, RIGHT, LEFT]);
        assert_eq!(walk[0], (vec![FILE], 701, FILE, 0x80));
        assert_eq!(walk[1], (vec![sys], RESTORE, sys, 0x2083));
        assert_eq!(walk[2], (vec![VIEW], 704, VIEW, 0x80));
        assert_eq!(walk[3], (vec![EDIT], 703, EDIT, 0x80));
        assert_eq!(walk[4], (vec![VIEW], 704, VIEW, 0x80));
        assert_eq!((places[1][0].1, places[1][0].2), (420 - 4, 120 + 4 + CAPTION_HEIGHT), "its right edge inside the frame");
        let (walk, ..) = bar_walk(true, 'f' as u32, &[DOWN, RIGHT, RIGHT, LEFT, LEFT, LEFT]);
        assert_eq!(walk[1], (vec![FILE], 1, FILE, 0x90));
        assert_eq!(walk[2], (vec![sys], RESTORE, sys, 0x2083), "Right does not open Recent there");
        assert_eq!(walk[3], (vec![VIEW], 704, VIEW, 0x80));
        assert_eq!(walk[4], (vec![sys], RESTORE, sys, 0x2083));
        assert_eq!(walk[5], (vec![FILE], 701, FILE, 0x80));
        assert_eq!(walk[6], (vec![EDIT], 703, EDIT, 0x80));
    }

    /// #864 (run 50333635996, "the bar alone (SC_KEYMENU, 0); Right,
    /// Left, Left, Down"): F10 or Alt alone selects the bar's first item
    /// with no popup (flags 0090) and tells the owner; Right and Left
    /// move along the bar, to the system menu at its ends (item 0,
    /// flags 2090); Down opens what is selected.
    #[test]
    fn the_bar_alone_is_selected_and_walked_without_a_popup() {
        let (walk, _, sys) = bar_walk(false, 0, &[RIGHT, LEFT, LEFT, DOWN]);
        assert_eq!(walk[0], (vec![], 0, BAR, 0x90), "opened");
        assert_eq!(walk[1], (vec![], 1, BAR, 0x90));
        assert_eq!(walk[2], (vec![], 0, BAR, 0x90));
        assert_eq!(walk[3], (vec![], 0, sys, 0x2090), "the system menu, not opened");
        assert_eq!(walk[4], (vec![sys], RESTORE, sys, 0x2083), "Down opens it");
        let (walk, _, sys) = bar_walk(true, 0, &[RIGHT, LEFT, LEFT, DOWN]);
        assert_eq!(walk[0], (vec![], 0, BAR, 0x90));
        assert_eq!(walk[1], (vec![], 0, sys, 0x2090));
        assert_eq!(walk[2], (vec![], 0, BAR, 0x90));
        assert_eq!(walk[3], (vec![], 1, BAR, 0x90));
        assert_eq!(walk[4], (vec![EDIT], 703, EDIT, 0x80));
    }

    /// #897 (Windows Server 2022 and 2025, windows-oracle run
    /// 50468784227 of scripts/windows-oracle/wrap897.c, kept as
    /// testdata/wrap897-windows.txt): every menu bar Windows laid out
    /// there, laid out here from its items' widths. A bar of 9 in
    /// windows from 400 wide (two rows) to 136 (five), under four
    /// frames; a bar of 6 with MF_MENUBREAK or MF_MENUBARBREAK on its
    /// fourth (a row from there on) and with MF_HELP on its last or
    /// its fourth (from there on at the bar's right, those in the last
    /// row). An item goes to the next row when it would end past the
    /// bar's right edge; rows are 19 high; the client area starts a
    /// pixel under the last.
    #[test]
    fn a_menu_bar_wraps_where_windows_wraps_it() {
        const ORACLE: &str = include_str!("testdata/wrap897-windows.txt");
        let section: Vec<&str> = ORACLE.lines().skip_while(|l| !l.starts_with("a menu bar that wraps")).take_while(|l| !l.starts_with("a list view")).collect();
        let numbers = |text: &str| text.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|word| word.parse::<i32>().ok()).collect::<Vec<i32>>();
        let (mut flags, mut laid_out, mut wrapped) = ((usize::MAX, 0), 0, 0);
        for line in section {
            match line.trim() {
                "the fourth of 6 with MF_MENUBREAK" => flags = (3, MF_MENUBREAK),
                "the fourth of 6 with MF_MENUBARBREAK" => flags = (3, MF_MENUBARBREAK),
                "the last of 6 with MF_HELP (right-justified)" => flags = (5, MF_HELP),
                "the fourth of 6 with MF_HELP" => flags = (3, MF_HELP),
                "other frames, each 150 wide with the bar of 9:" => flags = (usize::MAX, 0),
                _ => {}
            }
            let Some((head, items)) = line.split_once("; items 0: ") else { continue };
            // "window W x H, client W x H at X,Y; the bar L T R B".
            let head = numbers(head.split_once(": window ").unwrap().1);
            let (width, client_top) = (head[0], head[5]);
            // Each item: its index (but the first's) and its rectangle.
            let items = numbers(&format!("0: {items}"));
            let windows: Vec<Rect> = items.chunks_exact(5).map(|item| Rect::new(item[1], item[2], item[3], item[4])).collect();
            let (frame, top) = (windows[0].left, windows[0].top);
            let given: Vec<(i32, u32)> = windows.iter().enumerate().map(|(index, rect)| (rect.width(), if index == flags.0 { flags.1 } else { 0 })).collect();
            let (rects, rows) = bar_layout(&given, width - 2 * frame);
            for (index, (rect, windows)) in rects.iter().zip(&windows).enumerate() {
                // (An MF_HELP item in a row before the last, in the
                // window 130 wide: Windows puts it left of the bar.)
                if windows.left < frame {
                    assert_eq!((index, flags, width), (3, (3, MF_HELP), 136), "{line}");
                    continue;
                }
                assert_eq!(rect.offset(frame, top), *windows, "item {index} of {line}");
            }
            assert_eq!(rows, (windows.iter().map(|r| r.bottom).max().unwrap() - top) / BAR_ROW, "{line}");
            // The client area under the rows the window was last laid
            // out for (an item appended or removed: not before
            // DrawMenuBar; WS_EX_CLIENTEDGE: its edge under them).
            let stale = line.contains("the bar -300");
            if !stale {
                assert_eq!(client_top, top + rows * BAR_ROW + 1 + if line.contains("WS_EX_CLIENTEDGE") { 2 } else { 0 }, "{line}");
            }
            laid_out += 1;
            wrapped += usize::from(rows > 1);
        }
        assert!(laid_out >= 30 && wrapped >= 25, "{laid_out} bars, {wrapped} wrapped");
        // No items, and one wider than the bar: a row of its own.
        assert_eq!(bar_layout(&[], 100), (vec![], 0));
        assert_eq!(bar_layout(&[(150, 0), (150, 0)], 100), (vec![Rect::new(0, 0, 150, 19), Rect::new(0, 19, 150, 38)], 2));
        assert_eq!(bar_layout(&[(50, 0), (50, 0)], 100).1, 1, "as wide as the bar: it fits");
    }

    /// #897: a window whose menu bar is too narrow for its items. Its
    /// third item is in a second row, 19 under the first; the window's
    /// client area is 19 lower and that much less high; GetMenuItemRect
    /// and GetMenuBarInfo say the rows (the bar: from the first row's
    /// top to the last's bottom, as wide as the window inside its
    /// frame); the keys go through the items in their order, row after
    /// row, then the system menu; a popup opens under its item's row.
    /// The rows are laid out when the window is (`sync_bar_rows`).
    #[test]
    fn a_window_too_narrow_for_its_menu_bar_has_it_in_rows() {
        const OBJID_MENU: u32 = 0xFFFF_FFFD;
        let narrow = |rtl: bool| {
            let ctx = framed(rtl);
            let one_row = bar_rects(&ctx.shared.borrow(), 0x10);
            assert!(one_row.iter().all(|r| r.top == one_row[0].top));
            // As wide as File and Edit and all of View but a pixel.
            let width = 2 * 4 + one_row.iter().map(Rect::width).sum::<i32>() - 1;
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.window_mut(0x10).unwrap().width = width;
                assert!(sync_bar_rows(&mut shared, 0x10), "the rows changed");
                assert!(!sync_bar_rows(&mut shared, 0x10));
            }
            (ctx, one_row, width)
        };
        let (ctx, one_row, width) = narrow(false);
        let top = 120 + 4 + CAPTION_HEIGHT;
        {
            let shared = ctx.shared.borrow();
            let rects = bar_rects(&shared, 0x10);
            assert_eq!(rects[..2], one_row[..2], "File and Edit where they were");
            assert_eq!(rects[2], Rect::sized(120 + 4, top + 19, one_row[2].width(), 19), "View under File");
            let window = shared.gui.window(0x10).unwrap();
            assert_eq!(window.menu_rows, 1, "a row beyond the first");
            assert_eq!(user::nc_insets(window), (4, 4 + CAPTION_HEIGHT + user::MENU_HEIGHT + 19, 4, 4));
            assert_eq!(user::client_size(window), (width - 8, 200 - 8 - CAPTION_HEIGHT - user::MENU_HEIGHT - 19));
            assert_eq!(item_rect(&shared, 0x10, BAR, 2), Some(rects[2]), "GetMenuItemRect");
            let whole = bar_info(&shared, 0x10, OBJID_MENU, 0).unwrap();
            assert_eq!(whole.rect, Rect::new(120 + 4, top, 120 + width - 4, top + 2 * 19), "GetMenuBarInfo: both rows");
            assert_eq!(bar_info(&shared, 0x10, OBJID_MENU, 3).unwrap().rect, rects[2]);
        }
        // The keys: File, Edit, View (in the second row), the system
        // menu, File; and back.
        let (walk, _, sys) = walk_bar(ctx, 0, &[RIGHT, RIGHT, RIGHT, RIGHT, LEFT, LEFT]);
        let seen: Vec<(u32, u32)> = walk.iter().map(|step| (step.1, step.2)).collect();
        assert_eq!(seen, [(0, BAR), (1, BAR), (2, BAR), (0, sys), (0, BAR), (0, sys), (2, BAR)]);
        // View's popup: under the second row, at View's left.
        let (ctx, ..) = narrow(false);
        let (walk, places, _) = walk_bar(ctx, 'v' as u32, &[]);
        assert_eq!(walk[0], (vec![VIEW], 704, VIEW, 0x80));
        assert_eq!((places[0][0].0, places[0][0].2), (120 + 4, top + 2 * 19));
        // A mirrored window's rows run from its right.
        let (ctx, one_row, width) = narrow(true);
        let shared = ctx.shared.borrow();
        let rects = bar_rects(&shared, 0x10);
        assert_eq!(rects[0].right, 120 + width - 4, "File at the right");
        assert_eq!(rects[1].right, rects[0].left);
        assert_eq!(rects[2], Rect::sized(120 + width - 4 - one_row[2].width(), top + 19, one_row[2].width(), 19), "View under File");
    }

    /// #922: MenuItemFromPoint is the item whose rectangle holds the
    /// point. Every run Windows printed (Server 2022 and 2025; a menu
    /// bar of three rows in run 50468784227, an open popup with a
    /// separator and a grayed item in run 50481905052), answered from the
    /// items' rectangles it printed with them: -1 on the frame, right of
    /// a row's last item, on the line under the bar's rows and on a
    /// popup's edge of 3.
    #[test]
    fn menu_item_from_point_is_the_item_whose_rectangle_holds_the_point() {
        let numbers = |text: &str| text.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|word| word.parse::<i32>().ok()).collect::<Vec<i32>>();
        // "… items 0: L T R B 1: L T R B …".
        let items = |line: &str| numbers(&format!("0: {}", line.split_once("items 0: ").unwrap().1)).chunks_exact(5).map(|item| Rect::new(item[1], item[2], item[3], item[4])).collect::<Vec<Rect>>();
        // "… along y = 40: 0..8=-1 8..40=0 …": each run's points.
        let replay = |rects: &[Rect], line: &str| {
            let (head, runs) = line.rsplit_once(": ").unwrap();
            let (horizontal, at) = (head.contains("along y = "), *numbers(head.rsplit_once("= ").unwrap().1).first().unwrap());
            let mut points = 0;
            for run in runs.split(' ') {
                let (range, item) = run.split_once('=').unwrap();
                let (from, to) = range.split_once("..").unwrap();
                for along in from.parse::<i32>().unwrap()..to.parse::<i32>().unwrap() {
                    let (x, y) = if horizontal { (along, at) } else { (at, along) };
                    assert_eq!(rect_at(rects, x, y), item.parse::<i32>().unwrap(), "{x},{y} of {line}");
                    points += 1;
                }
            }
            points
        };
        // The bar: the window's first lines (its rectangles and the
        // runs are from the window's corner).
        let bar: Vec<&str> = include_str!("testdata/wrap897-windows.txt").lines().take(20).collect();
        let rects = items(bar.iter().find(|line| line.trim_start().starts_with("as made:")).unwrap());
        let runs: Vec<&&str> = bar.iter().filter(|line| line.trim_start().starts_with("MenuItemFromPoint along")).collect();
        assert_eq!(runs.len(), 5);
        assert_eq!(runs.iter().map(|line| replay(&rects, line)).sum::<usize>(), 5 * 200);
        // The popup, asked of its owner, of no window, of its own window
        // and of the desktop: the same.
        let popup: Vec<&str> = include_str!("testdata/track925-windows.txt").lines().skip_while(|line| line.trim() != "open:").take_while(|line| !line.contains("TrackPopupMenu gave")).collect();
        let rects = items(popup.iter().find(|line| line.contains("the popup's window")).unwrap());
        assert_eq!(rects.len(), 5);
        let runs: Vec<&&str> = popup.iter().filter(|line| line.contains(", popup) along")).collect();
        assert_eq!(runs.len(), 15);
        assert!(["(owner, popup)", "(0, popup)", "(the popup's window, popup)", "(the desktop, popup)"].iter().all(|who| runs.iter().any(|line| line.contains(who))));
        assert!(runs.iter().map(|line| replay(&rects, line)).sum::<usize>() > 1500);
        // What is not there: -1 everywhere.
        let none: Vec<&str> = include_str!("testdata/track925-windows.txt").lines().skip_while(|line| !line.starts_with("MenuItemFromPoint over a popup")).filter(|line| line.contains("=-1") && !line.contains("=0")).collect();
        for who in ["(owner, popup) along y = 310", "(0, the bar)", "(the desktop, the bar)", "(owner, 0)", "(owner, a submenu not open)", "(owner, another popup menu, not open)", "(owner, not a menu)", "(owner, popup) over the owner's bar"] {
            assert!(none.iter().any(|line| line.contains(who)), "{who}");
        }
    }

    /// #922: the same of OTW's own menus. A window's bar is asked of
    /// that window only; an open popup of any; a menu that is not open,
    /// no menu and what is no menu are -1. Through USER32, a point is
    /// two arguments (one in a 64-bit program, split by `x64`).
    #[test]
    fn menu_item_from_point_tells_a_bar_and_an_open_popup() {
        let ctx = framed(false);
        {
            let shared = ctx.shared.borrow();
            let rects = bar_rects(&shared, 0x10);
            for (index, rect) in rects.iter().enumerate() {
                assert_eq!(item_from_point(&shared, 0x10, BAR, rect.left, rect.top), index as i32);
                assert_eq!(item_from_point(&shared, 0x10, BAR, rect.right - 1, rect.bottom - 1), index as i32);
                assert_eq!(item_from_point(&shared, 0x10, BAR, rect.left, rect.bottom), -1, "the line under the row");
                assert_eq!(item_from_point(&shared, 0, BAR, rect.left, rect.top), -1, "of no window");
                assert_eq!(item_from_point(&shared, 0x77, BAR, rect.left, rect.top), -1, "of another window");
                assert_eq!(item_from_point(&shared, 0x10, 0, rect.left, rect.top), -1, "no menu");
                assert_eq!(item_from_point(&shared, 0x10, FILE, rect.left, rect.top), -1, "a popup that is not open");
            }
            assert_eq!(item_from_point(&shared, 0x10, BAR, rects[0].left - 1, rects[0].top), -1, "the frame");
            assert_eq!(item_from_point(&shared, 0x10, BAR, rects[2].right, rects[2].top), -1, "right of the last item");
        }
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let rect = bar_rects(&ctx.shared.borrow(), 0x10)[1];
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, x: i32, y: i32| crate::win32::xp_user::dispatch(&ctx, memory, "MenuItemFromPoint", &[0x10, BAR, x as u32, y as u32]).unwrap();
        let answer = call(&mut memory, rect.left + 1, rect.top + 1);
        assert_eq!((answer.value, answer.arg_count), (1, 4));
        assert_eq!(call(&mut memory, rect.left + 1, rect.top - 1).value, u32::MAX);
        // An open popup: its rows, whatever the window; its edge: -1.
        let (ctx, ..) = with_popup(false);
        let shared = ctx.shared.borrow();
        for item in 0..3 {
            let row = item_rect(&shared, 0, 0x500, item).unwrap();
            for hwnd in [0x10, 0, 0x90, 0x77] {
                assert_eq!(item_from_point(&shared, hwnd, 0x500, row.left, row.top), item as i32);
                assert_eq!(item_from_point(&shared, hwnd, 0x500, row.right - 1, row.bottom - 1), item as i32);
                assert_eq!(item_from_point(&shared, hwnd, 0x500, row.left - 1, row.top), -1, "the popup's edge");
            }
        }
        assert_eq!(item_from_point(&shared, 0x10, 0x500, 300, 200), -1, "its corner");
        assert_eq!(item_from_point(&shared, 0x10, 0x501, 310, 210), -1, "a submenu that is not open");
        assert_eq!(item_from_point(&shared, 0x10, 0x12345, 310, 210), -1, "no menu");
    }

    /// The ring itself; a window with no system menu goes round its
    /// bar's items alone.
    #[test]
    fn the_ring_steps_through_the_system_menu_when_there_is_one() {
        assert_eq!([ring_step(3, true, 2, 1), ring_step(3, true, SYS_HOT, 1), ring_step(3, true, 0, -1), ring_step(3, true, SYS_HOT, -1)], [SYS_HOT, 0, SYS_HOT, 2]);
        assert_eq!([ring_step(3, false, 2, 1), ring_step(3, false, 0, -1), ring_step(3, false, 1, 1)], [0, 2, 2]);
        assert_eq!([ring_step(3, true, -1, 1), ring_step(3, true, -1, -1)], [0, 2], "from none: the first, the last");
        assert_eq!(ring_step(0, false, -1, 1), -1);
    }

    /// #864 (run 50333635996): GetMenuBarInfo(OBJID_SYSMENU) is the
    /// caption's icon, a square as high as the caption inside the frame
    /// (8 8 30 30 from the window's corner there, 270 8 292 30 in a
    /// mirrored window 300 wide), for item 0 and item 1 alike, and the
    /// system menu; nothing focused, no popup.
    #[test]
    fn get_menu_bar_info_tells_the_system_menus_icon() {
        const OBJID_SYSMENU: u32 = 0xFFFF_FFFF;
        let side = user::CAPTION_BUTTON.1;
        assert_eq!(side, 22, "30 - 8 on Windows");
        for (rtl, left) in [(false, 120 + 4), (true, 420 - 4 - side)] {
            let ctx = framed(rtl);
            ensure_sys_menu(&ctx, 0x10);
            let sys = sys_menu(&ctx, 0x10);
            let shared = ctx.shared.borrow();
            let want = BarInfo { rect: Rect::sized(left, 124, side, side), menu: sys, popup: 0, bar_focused: false, focused: false };
            assert_eq!(bar_info(&shared, 0x10, OBJID_SYSMENU, 0), Ok(want), "rtl {rtl}");
            assert_eq!(bar_info(&shared, 0x10, OBJID_SYSMENU, 1), Ok(want));
        }
        let (ctx, ..) = with_popup(false);
        assert_eq!(bar_info(&ctx.shared.borrow(), 0x10, OBJID_SYSMENU, 0), Err(0), "a window with no caption");
    }

    /// EndMenu ends a menu that is up, and is nothing with none.
    #[test]
    fn end_menu_marks_the_loop_to_end() {
        let (ctx, ..) = with_popup(false);
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        assert_eq!(dispatch(&ctx, &mut memory, "EndMenu", &[], 0).unwrap().value, 1);
        assert!(ended(&ctx), "the loop ends");
        assert!(!ended(&ctx), "once");
        ctx.shared.borrow_mut().gui.menu_tracking = false;
        dispatch(&ctx, &mut memory, "EndMenu", &[], 0);
        assert!(!ended(&ctx), "no menu is up");
    }
    /// The MIRROR guest's `frame_checks` (#822; Windows Server 2022 and
    /// 2025, run 50310332519): "a mirrored window's menu bar runs from
    /// its right" (GetMenuItemRect: File in the window's right half,
    /// Edit ending where File starts) and "its popup ends at its item's
    /// right edge"; an unmirrored window's runs from its left.
    #[test]
    fn a_mirrored_windows_menu_bar_runs_from_its_right() {
        const FRAMED: u32 = 0x00CF_0000; // WS_OVERLAPPEDWINDOW
        let bar = |rtl: bool| {
            let ctx = ApiContext::default();
            let mut shared = ctx.shared.borrow_mut();
            let items = vec![MenuItem { flags: MF_POPUP, text: text("&File"), submenu: 0x601, ..Default::default() }, MenuItem { flags: MF_POPUP, text: text("&Edit"), submenu: 0x602, ..Default::default() }];
            shared.gui.menus.insert(0x600, GuestMenu { items, popup: false });
            let ex_style = if rtl { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
            shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "MirrorCtl".into(), x: 120, y: 120, width: 300, height: 200, style: FRAMED, ex_style, menu: 0x600, visible: true, ..Default::default() });
            (item_rect(&shared, 0x10, 0x600, 0).unwrap(), item_rect(&shared, 0x10, 0x600, 1).unwrap())
        };
        let (first, second) = bar(true);
        assert!(first.right > 120 + 150 && first.right <= 420, "File at the window's right: {first:?}");
        assert_eq!(second.right, first.left, "Edit to its left");
        assert_eq!(bar_popup_left(true, first, 127) + 127, first.right, "File's popup ends at its right edge");
        let (plain_first, plain_second) = bar(false);
        assert!(plain_first.left >= 120 && plain_first.right < 120 + 150, "{plain_first:?}");
        assert_eq!(plain_second.left, plain_first.right);
        assert_eq!((first.width(), second.width()), (plain_first.width(), plain_second.width()));
        assert_eq!(first.left - 120, 420 - plain_first.right, "the mirror image in the window");
    }
}

#[cfg(test)]
mod by_command {
    use crate::kernel::memory::GuestMemory;
    use crate::win32::{ApiContext, GuestMenu, MenuItem};

    /// #729: by command, items are searched in order, a popup's submenu
    /// where the popup is (Wine's find_menu_item): Notepad++'s menu bar
    /// has File > "&New\tCtrl+N" and, at its end, a "＋" with the same
    /// command; GetMenuString gives File's. A popup whose submenu handle is
    /// the id counts only when no item has it.
    #[test]
    fn a_command_is_found_depth_first_in_order() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        const BAR: u32 = 0x6000;
        const FILE: u32 = 0x6004;
        const NEW: u32 = 41001;
        {
            let mut shared = ctx.shared.borrow_mut();
            let item = |flags: u32, id: u32, text: &str, submenu: u32| MenuItem { flags, id, text: text.encode_utf16().collect(), submenu };
            shared.gui.menus.insert(FILE, GuestMenu { items: vec![item(0, NEW, "&New\tCtrl+N", 0), item(0, 41002, "&Open", 0)], popup: true });
            shared.gui.menus.insert(BAR, GuestMenu { items: vec![item(super::MF_POPUP, FILE, "&File", FILE), item(0, NEW, "+", 0), item(0, FILE, "same as a handle", 0)], popup: false });
        }
        let text = |memory: &mut crate::win32::nt6::testing::Sparse, id: u32| {
            let n = crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &crate::kernel::pe::ImportName::ByName("GetMenuStringA".into()), &[BAR, id, 0x100, 64, 0], 0).map_or(0, |o| o.value);
            String::from_utf8_lossy(&memory.read_bytes(0x100, n as usize).unwrap_or_default()).into_owned()
        };
        assert_eq!(text(&mut memory, NEW), "&New\tCtrl+N", "File's, before the bar's own");
        assert_eq!(text(&mut memory, 41002), "&Open");
        assert_eq!(text(&mut memory, FILE), "same as a handle", "an item's id before a popup's handle");
    }
}

#[cfg(test)]
mod unicode_text {
    //! #771: a menu keeps its items' text in UTF-16, whole from a MENU or
    //! MENUEX resource and from the W functions; the A functions convert
    //! at their edge (a program's in the code page, OTW's own in UTF-8).
    use crate::kernel::memory::GuestMemory;
    use crate::kernel::pe::ImportName;
    use crate::win32::nt6::testing::Sparse;
    use crate::win32::unicode::{read_wstr, write_wide};
    use crate::win32::{ApiContext, GuestMenu, MenuItem};

    const BASE: u32 = 0x40_0000;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn push_text(data: &mut Vec<u8>, text: &str) {
        for unit in units(text).into_iter().chain([0]) {
            data.extend(unit.to_le_bytes());
        }
    }

    /// A MENU template: "&Plik" { "&Żółw\tCtrl+Ż" (101), "日本語 😀" (102) },
    /// "&Ędycja" { "Emoji 😀 ✓" (201) }.
    fn menu_template() -> Vec<u8> {
        let mut data = vec![0, 0, 0, 0];
        let item = |data: &mut Vec<u8>, flags: u16, id: Option<u16>, text: &str| {
            data.extend(flags.to_le_bytes());
            if let Some(id) = id {
                data.extend(id.to_le_bytes());
            }
            push_text(data, text);
        };
        item(&mut data, 0x10, None, "&Plik");
        item(&mut data, 0, Some(101), "&Żółw\tCtrl+Ż");
        item(&mut data, 0x80, Some(102), "日本語 😀");
        item(&mut data, 0x10 | 0x80, None, "&Ędycja");
        item(&mut data, 0x80, Some(201), "Emoji 😀 ✓");
        data
    }

    /// A MENUEX template: "&Żółw" { "漢字 😀" (301) }.
    fn menuex_template() -> Vec<u8> {
        let mut data = Vec::new();
        data.extend(1u16.to_le_bytes());
        data.extend(4u16.to_le_bytes());
        data.extend(0u32.to_le_bytes());
        let item = |data: &mut Vec<u8>, id: u32, flags: u16, text: &str| {
            data.extend(0u32.to_le_bytes());
            data.extend(0u32.to_le_bytes());
            data.extend(id.to_le_bytes());
            data.extend(flags.to_le_bytes());
            push_text(data, text);
            while data.len() % 4 != 0 {
                data.push(0);
            }
        };
        item(&mut data, 0, 0x01 | 0x80, "&Żółw");
        data.extend(0u32.to_le_bytes()); // the popup's help ID
        item(&mut data, 301, 0x80, "漢字 😀");
        data
    }

    /// A call as OTW's own code makes it (A text in UTF-8), or as the
    /// program's (A text in the code page).
    fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32], program: bool) -> u32 {
        let name = ImportName::ByName(name.into());
        if program {
            let _code_page = crate::win32::crt::PathText::code_page(ctx, memory.current_thread());
            crate::win32::dispatch_forwarded(ctx, memory, "USER32.dll", &name, args, 0).unwrap().value
        } else {
            crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &name, args, 0).unwrap().value
        }
    }

    fn string_w(ctx: &ApiContext, memory: &mut Sparse, menu: u32, item: u32, flags: u32) -> (u32, Vec<u16>) {
        let _ = memory.write_bytes(0x19000, &[0; 256]);
        let n = call(ctx, memory, "GetMenuStringW", &[menu, item, 0x19000, 100, flags], true);
        (n, read_wstr(memory, 0x19000))
    }

    fn string_a(ctx: &ApiContext, memory: &mut Sparse, menu: u32, item: u32, flags: u32) -> (u32, Vec<u8>) {
        let _ = memory.write_bytes(0x19000, &[0; 256]);
        let n = call(ctx, memory, "GetMenuStringA", &[menu, item, 0x19000, 100, flags], true);
        (n, crate::win32::read_cstr(memory, 0x19000))
    }

    #[test]
    fn a_menu_resource_is_loaded_whole_by_load_menu_w_and_a() {
        for ptr_size in [4, 8] {
            for loader in ["LoadMenuW", "LoadMenuA", "LoadMenuW by name"] {
                let ctx = ApiContext::default();
                let mut memory = Sparse::new(ptr_size);
                crate::win32::user::resource_module(&mut memory, BASE, 4, 100, &menu_template());
                let menu = if loader == "LoadMenuW by name" {
                    write_wide(&mut memory, 0x18000, &units("#100"), true);
                    call(&ctx, &mut memory, "LoadMenuW", &[BASE, 0x18000], true)
                } else {
                    call(&ctx, &mut memory, loader, &[BASE, 100], true)
                };
                assert_ne!(menu, 0, "{loader} {ptr_size}");
                let context = format!("{loader} {ptr_size}");
                // GetMenuStringW: whole, the length in UTF-16 units (the
                // emoji is two).
                assert_eq!(string_w(&ctx, &mut memory, menu, 101, 0), (12, units("&Żółw\tCtrl+Ż")), "{context}");
                assert_eq!(string_w(&ctx, &mut memory, menu, 102, 0), (6, units("日本語 😀")), "{context}");
                assert_eq!(string_w(&ctx, &mut memory, menu, 201, 0), (10, units("Emoji 😀 ✓")), "{context}");
                assert_eq!(string_w(&ctx, &mut memory, menu, 1, 0x400), (7, units("&Ędycja")), "{context}: a popup by position");
                // GetMenuStringA of the program: the code page's form
                // (best fits, '?' for the rest, #777), its length in bytes.
                assert_eq!(string_a(&ctx, &mut memory, menu, 101, 0), (12, b"&Z\xF3lw\tCtrl+Z".to_vec()), "{context}");
                assert_eq!(string_a(&ctx, &mut memory, menu, 102, 0).1, b"??? ??", "{context}: one '?' a UTF-16 unit");
                // No buffer: the length, in each side's characters.
                assert_eq!(call(&ctx, &mut memory, "GetMenuStringW", &[menu, 102, 0, 0, 0], true), 6, "{context}");
                assert_eq!(call(&ctx, &mut memory, "GetMenuStringA", &[menu, 102, 0, 0, 0], true), 6, "{context}");
                // Cut to the buffer, with its NUL.
                let _ = memory.write_bytes(0x19000, &[0xFF; 16]);
                assert_eq!(call(&ctx, &mut memory, "GetMenuStringW", &[menu, 101, 0x19000, 4, 0], true), 3, "{context}");
                assert_eq!(memory.read_bytes(0x19000, 8).unwrap(), [b'&', 0, 0x7B, 0x01, 0xF3, 0, 0, 0], "{context}");
            }
        }
    }

    #[test]
    fn a_menuex_template_is_loaded_whole_by_load_menu_indirect() {
        for name in ["LoadMenuIndirectW", "LoadMenuIndirectA"] {
            let ctx = ApiContext::default();
            let mut memory = Sparse::new(4);
            let _ = memory.write_bytes(0x18000, &menuex_template());
            let menu = call(&ctx, &mut memory, name, &[0x18000], true);
            assert_eq!(string_w(&ctx, &mut memory, menu, 0, 0x400), (5, units("&Żółw")), "{name}");
            assert_eq!(string_w(&ctx, &mut memory, menu, 301, 0), (5, units("漢字 😀")), "{name}");
        }
    }

    #[test]
    fn the_w_functions_keep_text_whole_and_the_a_ones_convert_at_their_edge() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let menu = call(&ctx, &mut memory, "CreatePopupMenu", &[], true);
        write_wide(&mut memory, 0x18000, &units("Zażółć 😀"), true);
        assert_eq!(call(&ctx, &mut memory, "AppendMenuW", &[menu, 0, 1, 0x18000], true), 1);
        write_wide(&mut memory, 0x18100, &units("日本語"), true);
        assert_eq!(call(&ctx, &mut memory, "InsertMenuW", &[menu, 0, 0x400, 2, 0x18100], true), 1);
        // A program's A text is in the code page (0xE9: é).
        let _ = memory.write_bytes(0x18200, b"caf\xE9\0");
        assert_eq!(call(&ctx, &mut memory, "AppendMenuA", &[menu, 0, 3, 0x18200], true), 1);
        // OTW's own A text is UTF-8.
        let _ = memory.write_bytes(0x18300, "Żółw\0".as_bytes());
        assert_eq!(call(&ctx, &mut memory, "AppendMenuA", &[menu, 0, 4, 0x18300], false), 1);
        assert_eq!(string_w(&ctx, &mut memory, menu, 1, 0).1, units("Zażółć 😀"));
        assert_eq!(string_w(&ctx, &mut memory, menu, 0, 0x400).1, units("日本語"), "inserted first");
        assert_eq!(string_w(&ctx, &mut memory, menu, 3, 0).1, units("café"));
        assert_eq!(string_w(&ctx, &mut memory, menu, 4, 0).1, units("Żółw"));
        // OTW's own GetMenuStringA: UTF-8, its length in bytes.
        let _ = memory.write_bytes(0x19000, &[0; 32]);
        assert_eq!(call(&ctx, &mut memory, "GetMenuStringA", &[menu, 4, 0x19000, 32, 0], false), "Żółw".len() as u32);
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x19000), "Żółw".as_bytes());
        // ModifyMenuW: whole.
        write_wide(&mut memory, 0x18400, &units("Ędycja ✓"), true);
        assert_eq!(call(&ctx, &mut memory, "ModifyMenuW", &[menu, 3, 0, 3, 0x18400], true), 1);
        assert_eq!(string_w(&ctx, &mut memory, menu, 3, 0).1, units("Ędycja ✓"));
        // ModifyMenuW of a popup's item without MF_POPUP (Notepad++ naming
        // its menu bar in its language): the text changes, the submenu
        // stays.
        let bar = call(&ctx, &mut memory, "CreateMenu", &[], true);
        write_wide(&mut memory, 0x18500, &units("&File"), true);
        assert_eq!(call(&ctx, &mut memory, "AppendMenuW", &[bar, super::MF_POPUP, menu, 0x18500], true), 1);
        write_wide(&mut memory, 0x18600, &units("ファイル(&F)"), true);
        assert_eq!(call(&ctx, &mut memory, "ModifyMenuW", &[bar, 0, 0x400, 0, 0x18600], true), 1);
        assert_eq!(string_w(&ctx, &mut memory, bar, 0, 0x400).1, units("ファイル(&F)"));
        assert_eq!(call(&ctx, &mut memory, "GetSubMenu", &[bar, 0], true), menu, "the submenu kept");
        assert_eq!(call(&ctx, &mut memory, "GetMenuState", &[bar, 0, 0x400], true) & super::MF_POPUP, super::MF_POPUP);
        assert_eq!(string_w(&ctx, &mut memory, bar, 3, 0).1, units("Ędycja ✓"), "its items found through it");
    }

    #[test]
    fn menu_item_info_sets_and_gives_text_whole_with_cch_in_each_sides_units() {
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            let mut memory = Sparse::new(ptr_size);
            let bar = call(&ctx, &mut memory, "CreateMenu", &[], true);
            let file = call(&ctx, &mut memory, "CreatePopupMenu", &[], true);
            const INFO: u32 = 0x17000;
            let fill = |memory: &mut Sparse, mask: u32, id: u32, submenu: u32, text: u32, cch: u32| {
                let _ = memory.write_bytes(INFO, &[0; 80]);
                for (index, value) in [(0, if ptr_size == 8 { 80 } else { 48 }), (1, mask), (4, id), (5, submenu), (9, text), (10, cch)] {
                    super::set_mii(memory, INFO, index, value);
                }
            };
            // InsertMenuItemW: a popup "&Plik ✓" on the bar, "Zażółć 😀" in it.
            write_wide(&mut memory, 0x18000, &units("&Plik ✓"), true);
            fill(&mut memory, super::MIIM_STRING | super::MIIM_SUBMENU, 0, file, 0x18000, 0);
            assert_eq!(call(&ctx, &mut memory, "InsertMenuItemW", &[bar, 0, 1, INFO], true), 1);
            write_wide(&mut memory, 0x18100, &units("Zażółć 😀"), true);
            fill(&mut memory, super::MIIM_STRING | super::MIIM_ID, 7, 0, 0x18100, 0);
            assert_eq!(call(&ctx, &mut memory, "InsertMenuItemW", &[file, 0, 1, INFO], true), 1);
            // GetMenuItemInfoW by command through the bar (in its popup):
            // no buffer, the length in units; a buffer, whole; a short one,
            // cut with its NUL, cch the units given.
            fill(&mut memory, super::MIIM_STRING, 0, 0, 0, 0);
            assert_eq!(call(&ctx, &mut memory, "GetMenuItemInfoW", &[bar, 7, 0, INFO], true), 1);
            assert_eq!(super::mii(&mut memory, INFO, 10), 9, "{ptr_size}");
            fill(&mut memory, super::MIIM_STRING, 0, 0, 0x19000, 10);
            assert_eq!(call(&ctx, &mut memory, "GetMenuItemInfoW", &[bar, 7, 0, INFO], true), 1);
            assert_eq!((super::mii(&mut memory, INFO, 10), read_wstr(&mut memory, 0x19000)), (9, units("Zażółć 😀")), "{ptr_size}");
            fill(&mut memory, super::MIIM_STRING, 0, 0, 0x19100, 4);
            call(&ctx, &mut memory, "GetMenuItemInfoW", &[bar, 7, 0, INFO], true);
            assert_eq!((super::mii(&mut memory, INFO, 10), read_wstr(&mut memory, 0x19100)), (3, units("Zaż")), "{ptr_size}");
            // GetMenuItemInfoA of the program: the code page's form, best
            // fits (#777).
            fill(&mut memory, super::MIIM_STRING, 0, 0, 0x19200, 32);
            call(&ctx, &mut memory, "GetMenuItemInfoA", &[bar, 7, 0, INFO], true);
            assert_eq!(crate::win32::read_cstr(&mut memory, 0x19200), b"Zaz\xF3lc ??", "{ptr_size}");
            assert_eq!(super::mii(&mut memory, INFO, 10), 9);
            // SetMenuItemInfoW by command, in the popup: whole.
            write_wide(&mut memory, 0x18200, &units("漢字 ✓"), true);
            fill(&mut memory, super::MIIM_STRING, 0, 0, 0x18200, 0);
            assert_eq!(call(&ctx, &mut memory, "SetMenuItemInfoW", &[bar, 7, 0, INFO], true), 1);
            assert_eq!(string_w(&ctx, &mut memory, file, 7, 0).1, units("漢字 ✓"));
            // The bar's popup by position.
            assert_eq!(string_w(&ctx, &mut memory, bar, 0, 0x400).1, units("&Plik ✓"));
            assert_eq!(super::locate(&ctx, bar, 0, 0x400).map(|(m, i)| ctx.shared.borrow().gui.menus[&m].items[i].submenu), Some(file));
        }
    }

    #[test]
    fn a_mnemonic_is_any_character_matched_without_case() {
        let item = |text: &str| MenuItem { text: units(text), ..MenuItem::default() };
        let items = [item("&Plik"), item("&&Nie && to"), item("&Żółw"), item("日本語(&J)"), item("&Ędycja")];
        assert_eq!(super::mnemonic_of(&units("&&a &b")), Some(u16::from(b'b')), "a doubled & is no mnemonic");
        assert_eq!(super::mnemonic_of(&units("koniec&")), None);
        let key = |c: char| c as u16;
        assert_eq!(super::mnemonic_position(&items, key('p')), Some(0));
        assert_eq!(super::mnemonic_position(&items, key('ż')), Some(2), "a Polish key, lower case");
        assert_eq!(super::mnemonic_position(&items, key('Ż')), Some(2));
        assert_eq!(super::mnemonic_position(&items, key('ę')), Some(4));
        assert_eq!(super::mnemonic_position(&items, key('j')), Some(3));
        assert_eq!(super::mnemonic_position(&items, key('n')), None, "&&N is no mnemonic");
        // Stripped for drawing: && as &, the mnemonics' units marked.
        assert_eq!(super::strip_mnemonics(&units("&&a &Żółw")), (units("&a Żółw"), vec![3]));
    }

    #[test]
    fn wm_menuchar_answers_choose_close_or_ignore() {
        use super::KeyChoice::*;
        assert_eq!(super::menuchar_choice(0x0002_0001, 3), Item(1, true), "MNC_EXECUTE");
        assert_eq!(super::menuchar_choice(0x0003_0002, 3), Item(2, false), "MNC_SELECT");
        assert_eq!(super::menuchar_choice(0x0002_0005, 3), Nothing, "past the items");
        assert_eq!(super::menuchar_choice(0x0001_0000, 3), Close, "MNC_CLOSE");
        assert_eq!(super::menuchar_choice(0, 3), Nothing, "MNC_IGNORE");
        // The character to an ANSI window in the code page (its best fit,
        // else '?', #707), to a Unicode one as UTF-16; the flags kept.
        use crate::win32::unicode::menuchar_wparam;
        assert_eq!(menuchar_wparam(0x0010_00E9, false), 0x0010_00E9, "é: in the code page");
        assert_eq!(menuchar_wparam(0x0010_017B, false), 0x0010_005A, "Ż: its best fit Z");
        assert_eq!(menuchar_wparam(0x0010_65E5, false), 0x0010_003F, "日: '?'");
        assert_eq!(menuchar_wparam(0x0010_017B, true), 0x0010_017B);
    }

    /// The menu bar and a popup draw a label past the code page with its
    /// own glyphs (the face's, the rest linked), measured as drawn, its
    /// mnemonic underlined under its character; the code page's labels as
    /// before.
    #[test]
    fn menu_labels_past_the_code_page_are_drawn_with_their_own_glyphs() {
        use crate::win32::ttfont::FaceLine;
        let db = crate::win32::fonts::db();
        if !["DejaVu Sans", "Droid Sans Fallback", "Noto Emoji"].iter().all(|f| db.family_index(f).is_some()) {
            eprintln!("skipping: the fonts folder lacks OTW's linked fonts");
            return;
        }
        let ctx = ApiContext::default();
        let face = super::menu_face();
        {
            let shared = ctx.shared.borrow();
            let plain = super::menu_line(&shared, face, &units("Zapisz &jako"));
            assert!(matches!(plain.line, FaceLine::Bytes(_)));
            assert_eq!(plain.underlines, vec![(face.text_width(b"Zapisz "), face.advance(b'j'))]);
            assert_eq!(plain.width, face.text_width(b"Zapisz jako"));
            let polish = super::menu_line(&shared, face, &units("Plik &Żółw 日本語 😀"));
            let FaceLine::Mixed(mixed) = &polish.line else { panic!("linked") };
            assert_eq!(mixed.units, units("Plik Żółw 日本語 😀").len(), "whole");
            let advances = mixed.unit_advances();
            assert_eq!(polish.underlines, vec![(advances[..5].iter().sum(), advances[5])], "under Ż");
            assert_eq!(polish.width, mixed.width());
        }
        // The bar: a window with a menu bar of one label.
        let shot = |label: &str| {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.menus.insert(0x6000, GuestMenu { items: vec![MenuItem { flags: 0, id: 1, text: units(label), submenu: 0 }], popup: false });
            shared.gui.windows.retain(|w| w.hwnd != 0x20);
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, menu: 0x6000, style: crate::win32::user::WS_CAPTION | crate::win32::user::WS_VISIBLE, visible: true, width: 300, height: 100, ..Default::default() });
            crate::win32::user::paint_nc(&mut shared, 0x20);
            let rects = super::bar_rects(&shared, 0x20);
            let surface = shared.gdi.surfaces.get(&0x20).unwrap();
            let pixels: Vec<u32> = (0..60).flat_map(|y| (0..300).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y).unwrap_or(0)).collect();
            (pixels, rects[0].width())
        };
        let name = "&Żółw 漢字";
        let (whole, width) = shot(name);
        let (code_page, _) = shot(&crate::win32::unicode::ansi_to_string(&crate::win32::unicode::wide_to_ansi(&units(name))));
        assert_ne!(whole, code_page, "drawn with its own glyphs, not '?'");
        let measured = super::menu_line(&ctx.shared.borrow(), face, &units(name)).width;
        assert_eq!(width, measured + super::BAR_ITEM_PAD, "the bar's item as wide as its label is drawn");
        // A popup: as wide as its widest label, drawn whole.
        let menu = GuestMenu { items: vec![MenuItem { text: units("日本語のテキスト\tCtrl+Ż"), id: 1, ..Default::default() }], popup: true };
        let shared = ctx.shared.borrow();
        let lines = super::popup_lines(&shared, &menu);
        let layout = super::popup_layout(&shared, &menu);
        assert_eq!(layout.width, 3 + 20 + lines[0].0.width + 24 + lines[0].1.as_ref().unwrap().width + 20 + 3);
        assert!(matches!(lines[0].1.as_ref().unwrap().line, FaceLine::Mixed(_)), "the accelerator's Ż linked too");
    }

    /// PSHEET.EXE's MENU resource 200 (scripts/guests/psheet.rc): "&Żółw"
    /// { "&Zażółć\tCtrl+Ż" (2001), "日本語(&J)" (2002), a separator,
    /// "Emoji 😀 ✓" (2003) }, "&Plik ✓" { "&Koniec" (2010) }.
    fn psheet_menu() -> Vec<u8> {
        let mut data = vec![0, 0, 0, 0];
        let item = |data: &mut Vec<u8>, flags: u16, id: Option<u16>, text: &str| {
            data.extend(flags.to_le_bytes());
            if let Some(id) = id {
                data.extend(id.to_le_bytes());
            }
            push_text(data, text);
        };
        item(&mut data, 0x10, None, "&Żółw");
        item(&mut data, 0, Some(2001), "&Zażółć\tCtrl+Ż");
        item(&mut data, 0, Some(2002), "日本語(&J)");
        item(&mut data, 0, Some(0), "");
        item(&mut data, 0x80, Some(2003), "Emoji 😀 ✓");
        item(&mut data, 0x10 | 0x80, None, "&Plik ✓");
        item(&mut data, 0x80, Some(2010), "&Koniec");
        data
    }

    /// Its MENUEX resource 201: "&Kanji 漢字" { "漢字 😀" (2101) }.
    fn psheet_menuex() -> Vec<u8> {
        let mut data = Vec::new();
        data.extend(1u16.to_le_bytes());
        data.extend(4u16.to_le_bytes());
        data.extend(0u32.to_le_bytes());
        let item = |data: &mut Vec<u8>, id: u32, flags: u16, text: &str| {
            data.extend(0u32.to_le_bytes());
            data.extend(0u32.to_le_bytes());
            data.extend(id.to_le_bytes());
            data.extend(flags.to_le_bytes());
            push_text(data, text);
            while data.len() % 4 != 0 {
                data.push(0);
            }
        };
        item(&mut data, 0, 0x01 | 0x80, "&Kanji 漢字");
        data.extend(0u32.to_le_bytes());
        item(&mut data, 2101, 0x80, "漢字 😀");
        data
    }

    /// The window whose menu it is: its procedure writes down each
    /// WM_MENUCHAR's wParam and answers as PSHEET's does: from the bar
    /// (flags 0) MNC_EXECUTE of item 1, from a popup MNC_EXECUTE of item 0.
    struct Owner(Sparse, Vec<u32>);

    const OWNER_PROC: u32 = 0x40_3000;

    impl Owner {
        fn asked(&mut self, msg: u32, wparam: u32) -> u32 {
            if msg != crate::win32::unicode::WM_MENUCHAR {
                return 0;
            }
            self.1.push(wparam);
            if wparam >> 16 == 0 {
                2 << 16 | 1
            } else {
                2 << 16
            }
        }
    }

    impl GuestMemory for Owner {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.0.ptr_size()
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            assert_eq!(func, OWNER_PROC);
            Some(self.asked(args[1], args[2]))
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            assert_eq!(func, u64::from(OWNER_PROC));
            Some(u64::from(self.asked(args[1] as u32, args[2] as u32)))
        }
    }

    /// What PSHEET.EXE and PSHEET32.EXE (scripts/guests/psheet.c, #771)
    /// print of their menus, line by line as on Windows (the comments
    /// quote them: "menu WHAT N same" is GetMenuStringW's or
    /// GetMenuItemInfoW's length N and the text whole; "menua" the A
    /// function's, in the code page): resource 200 by LoadMenuW and
    /// LoadMenuA, 201 (MENUEX) by LoadMenuIndirectW, items added and
    /// changed by the W functions. Then the keys the real-program test
    /// typed in its menu bar: Alt+Ż opens "&Żółw", J chooses "日本語(&J)"
    /// ("command 2002"); Alt+Ł is no item's: WM_MENUCHAR with Ł as UTF-16
    /// and flags 0 ("menuchar 0142 0"), answered with "&Plik ✓"; X there
    /// none's: WM_MENUCHAR with MF_POPUP ("menuchar 0078 16"), answered
    /// with "&Koniec" ("command 2010"). Both layouts.
    #[test]
    fn psheets_menus_keep_their_text_whole_and_take_unicode_keys() {
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            let mut memory = Sparse::new(ptr_size);
            crate::win32::user::resource_module(&mut memory, BASE, 4, 200, &psheet_menu());
            let bar = call(&ctx, &mut memory, "LoadMenuW", &[BASE, 200], true);
            assert_ne!(bar, 0, "{ptr_size}");
            let first = call(&ctx, &mut memory, "GetSubMenu", &[bar, 0], true);
            let text = |memory: &mut Sparse, address: u32, text: &str| {
                write_wide(memory, address, &units(text), true);
                address
            };
            let same = |n: u32, text: &str| (n, units(text));
            // "menu bar0 5 same", "menu bar1 7 same", "menu 2001 14 same",
            // "menu 2002 7 same", "menu 2003 10 same".
            assert_eq!(string_w(&ctx, &mut memory, bar, 0, 0x400), same(5, "&Żółw"), "{ptr_size}");
            assert_eq!(string_w(&ctx, &mut memory, bar, 1, 0x400), same(7, "&Plik ✓"), "{ptr_size}");
            assert_eq!(string_w(&ctx, &mut memory, bar, 2001, 0), same(14, "&Zażółć\tCtrl+Ż"), "{ptr_size}");
            assert_eq!(string_w(&ctx, &mut memory, bar, 2002, 0), same(7, "日本語(&J)"), "{ptr_size}");
            assert_eq!(string_w(&ctx, &mut memory, first, 2003, 0), same(10, "Emoji 😀 ✓"), "{ptr_size}");
            // "menua 2002 7 ???(&J)", "menulength 10".
            assert_eq!(string_a(&ctx, &mut memory, bar, 2002, 0), (7, b"???(&J)".to_vec()), "{ptr_size}");
            assert_eq!(call(&ctx, &mut memory, "GetMenuStringW", &[bar, 2003, 0, 0, 0], true), 10, "{ptr_size}");
            // "menu loadmenua 14 same".
            let by_a = call(&ctx, &mut memory, "LoadMenuA", &[BASE, 200], true);
            assert_eq!(string_w(&ctx, &mut memory, by_a, 2001, 0), same(14, "&Zażółć\tCtrl+Ż"), "{ptr_size}");
            // "menu menuex 9 same", "menu menuex2101 5 same".
            let _ = memory.write_bytes(0x1A000, &psheet_menuex());
            let ex = call(&ctx, &mut memory, "LoadMenuIndirectW", &[0x1A000], true);
            assert_eq!(string_w(&ctx, &mut memory, ex, 0, 0x400), same(9, "&Kanji 漢字"), "{ptr_size}");
            assert_eq!(string_w(&ctx, &mut memory, ex, 2101, 0), same(5, "漢字 😀"), "{ptr_size}");
            // "menu append 12 same", "menu insert 12 same", "menu modify
            // 13 same".
            let at = text(&mut memory, 0x18000, "Dodany ąę 😀");
            assert_eq!(call(&ctx, &mut memory, "AppendMenuW", &[first, 0, 2004, at], true), 1);
            assert_eq!(string_w(&ctx, &mut memory, first, 2004, 0), same(12, "Dodany ąę 😀"), "{ptr_size}");
            let at = text(&mut memory, 0x18100, "Wstawiony 漢字");
            assert_eq!(call(&ctx, &mut memory, "InsertMenuW", &[first, 0, 0x400, 2005, at], true), 1);
            assert_eq!(string_w(&ctx, &mut memory, first, 0, 0x400), same(12, "Wstawiony 漢字"), "{ptr_size}");
            let at = text(&mut memory, 0x18200, "Zmieniony ✓ ż");
            assert_eq!(call(&ctx, &mut memory, "ModifyMenuW", &[bar, 2003, 0, 2003, at], true), 1);
            assert_eq!(string_w(&ctx, &mut memory, first, 2003, 0), same(13, "Zmieniony ✓ ż"), "{ptr_size}");
            // "menu insertitem 11 same", "menu setitem 12 same".
            const INFO: u32 = 0x17000;
            let fill = |memory: &mut Sparse, mask: u32, id: u32, text: u32, cch: u32| {
                let _ = memory.write_bytes(INFO, &[0; 80]);
                for (index, value) in [(0, if ptr_size == 8 { 80 } else { 48 }), (1, mask), (4, id), (9, text), (10, cch)] {
                    super::set_mii(memory, INFO, index, value);
                }
            };
            let at = text(&mut memory, 0x18300, "Nowy ółę 日本");
            fill(&mut memory, super::MIIM_ID | super::MIIM_STRING, 2006, at, 0);
            assert_eq!(call(&ctx, &mut memory, "InsertMenuItemW", &[first, 2004, 0, INFO], true), 1);
            assert_eq!(string_w(&ctx, &mut memory, first, 2006, 0), same(11, "Nowy ółę 日本"), "{ptr_size}");
            let at = text(&mut memory, 0x18400, "Ustawiony 😀");
            fill(&mut memory, super::MIIM_STRING, 0, at, 0);
            assert_eq!(call(&ctx, &mut memory, "SetMenuItemInfoW", &[bar, 2006, 0, INFO], true), 1);
            assert_eq!(string_w(&ctx, &mut memory, first, 2006, 0), same(12, "Ustawiony 😀"), "{ptr_size}");
            // "menuinfolength 12", "menu menuinfo 12 same", "menua
            // menuinfo 12 Ustawiony ??".
            fill(&mut memory, super::MIIM_STRING, 0, 0, 0);
            assert_eq!(call(&ctx, &mut memory, "GetMenuItemInfoW", &[bar, 2006, 0, INFO], true), 1);
            assert_eq!(super::mii(&mut memory, INFO, 10), 12, "{ptr_size}");
            fill(&mut memory, super::MIIM_STRING, 0, 0x19000, 64);
            assert_eq!(call(&ctx, &mut memory, "GetMenuItemInfoW", &[bar, 2006, 0, INFO], true), 1);
            assert_eq!((super::mii(&mut memory, INFO, 10), read_wstr(&mut memory, 0x19000)), same(12, "Ustawiony 😀"), "{ptr_size}");
            fill(&mut memory, super::MIIM_STRING, 0, 0x19200, 64);
            assert_eq!(call(&ctx, &mut memory, "GetMenuItemInfoA", &[bar, 2006, 0, INFO], true), 1);
            assert_eq!((super::mii(&mut memory, INFO, 10), crate::win32::read_cstr(&mut memory, 0x19200)), (12, b"Ustawiony ??".to_vec()), "{ptr_size}");

            // The keys, in the menu bar of a Unicode window.
            let plik = call(&ctx, &mut memory, "GetSubMenu", &[bar, 1], true);
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: OWNER_PROC, menu: bar, visible: true, width: 300, height: 100, ..Default::default() });
                shared.gui.unicode_procs.insert(OWNER_PROC);
            }
            let tracker = super::Tracker { owner: 0x20, bar_hwnd: 0x20, bar_menu: bar, bar_hot: -1, stack: Vec::new(), notify: true, rtl: false, sys_menu: 0 };
            let mut owner = Owner(memory, Vec::new());
            let id_at = |menu: u32, index: i32| ctx.shared.borrow().gui.menus[&menu].items[index as usize].id;
            use super::KeyChoice::Item;
            // Alt+Ż: "&Żółw"; J: "command 2002"; neither asks the owner.
            assert_eq!(super::item_by_key(&ctx, &mut owner, &tracker, bar, 'ż' as u16), Item(0, true), "{ptr_size}");
            let Item(index, true) = super::item_by_key(&ctx, &mut owner, &tracker, first, 'j' as u16) else { panic!("{ptr_size}: J chooses an item") };
            assert_eq!(id_at(first, index), 2002, "{ptr_size}");
            assert_eq!(owner.1, [], "{ptr_size}: mnemonics are the menu's own");
            // Alt+Ł: "menuchar 0142 0", answered with item 1, "&Plik ✓".
            assert_eq!(super::item_by_key(&ctx, &mut owner, &tracker, bar, 'ł' as u16), Item(1, true), "{ptr_size}");
            // X in it: "menuchar 0078 16", answered with item 0:
            // "command 2010".
            assert_eq!(super::item_by_key(&ctx, &mut owner, &tracker, plik, 'x' as u16), Item(0, true), "{ptr_size}");
            assert_eq!(owner.1, [0x0142, 16 << 16 | 0x78], "{ptr_size}: the WM_MENUCHARs' wParams");
            assert_eq!(id_at(plik, 0), 2010, "{ptr_size}");
        }
    }
}
