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
        Painter, ResName, CAPTION_HEIGHT, MENU_HEIGHT, WM_COMMAND, WS_CAPTION, WS_POPUP,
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

/// The width of each menu bar item: its label's and a margin.
fn bar_widths(shared: &crate::win32::SharedState, items: &[MenuItem]) -> Vec<i32> {
    let face = menu_face();
    items.iter().map(|item| menu_line(shared, face, split_tab(&item.text).0).width + 12).collect()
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
    let menu = sys_menu(ctx, hwnd);
    let (x, y) = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(window) = shared.gui.window(hwnd).cloned() else {
            return;
        };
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
                        item.flags & !MF_GRAYED
                    } else {
                        item.flags | MF_GRAYED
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
        at.unwrap_or((x, wy + frame + CAPTION_HEIGHT))
    };
    // TPM_RETURNCMD | TPM_NONOTIFY: the program sees only WM_SYSCOMMAND.
    let command = track_popup(ctx, memory, menu, 0x100 | 0x80, x, y, hwnd);
    if command != 0 {
        send(ctx, memory, hwnd, user::WM_SYSCOMMAND, command, 0);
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

/// Screen rectangles of the menu bar items of `hwnd`.
pub fn bar_rects(shared: &crate::win32::SharedState, hwnd: u32) -> Vec<Rect> {
    let gui = &shared.gui;
    let Some(window) = gui.window(hwnd) else {
        return Vec::new();
    };
    if !has_menu_bar(window) {
        return Vec::new();
    }
    let Some(menu) = gui.menus.get(&window.menu) else {
        return Vec::new();
    };
    let (wx, wy) = user::window_screen_origin(gui, hwnd);
    let frame = frame_width(window.style, window.ex_style);
    let mut y = frame;
    if window.style & WS_CAPTION == WS_CAPTION {
        y += CAPTION_HEIGHT;
    }
    let mut x = frame;
    // (Right to left in a mirrored window, #811.)
    let rtl = user::rtl::mirrored(window);
    let window_width = window.width;
    bar_widths(shared, &menu.items)
        .into_iter()
        .map(|width| {
            let left = if rtl { window_width - x - width } else { x };
            let rect = Rect::new(wx + left, wy + y + 1, wx + left + width, wy + y + MENU_HEIGHT - 1);
            x += width;
            rect
        })
        .collect()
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
    let width = 3 + 20 + label_width + gap + accel_width + 20 + 3;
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
        width: width.max(80),
        height: y + 3,
        rows,
        accel_x: 3 + 20 + label_width + gap,
    }
}

fn draw_popup(p: &mut Painter<'_>, menu: &GuestMenu, lines: &PopupLines, layout: &PopupLayout, hot: i32) {
    use crate::win32::theme;
    let full = Rect::new(0, 0, layout.width, layout.height);
    p.fill(full, sys_color(4));
    p.outline(full, theme::BORDER);
    let face = menu_face();
    for (index, ((item, row), (label, accel))) in menu.items.iter().zip(&layout.rows).zip(lines).enumerate() {
        if item.flags & MF_SEPARATOR != 0 {
            let y = row.top + row.height() / 2;
            p.hline(row.left + 4, row.right - 4, y, theme::BORDER);
            continue;
        }
        let disabled = item.flags & (MF_GRAYED | MF_DISABLED) != 0;
        let highlighted = index as i32 == hot;
        let text_color = sys_color(7);
        if highlighted {
            theme::rounded(p, *row, 2, theme::MENU_HOT);
        }
        let ty = row.top + 2;
        if item.flags & MF_CHECKED != 0 {
            let cx = row.left + 6;
            let cy = row.top + 5;
            let color = if disabled { theme::TEXT_DISABLED } else { text_color };
            for i in 0..3 {
                p.vline(cx + i, cy + 2 + i, cy + 5 + i, color);
            }
            for i in 0..4 {
                p.vline(cx + 3 + i, cy + 3 - i, cy + 6 - i, color);
            }
        }
        {
            let color = if disabled { theme::TEXT_DISABLED } else { text_color };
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

struct Tracker {
    owner: u32,
    bar_hwnd: u32,
    bar_menu: u32,
    bar_hot: i32,
    stack: Vec<OpenPopup>,
    notify: bool,
    /// The popups are mirrored (WS_EX_LAYOUTRTL): the owner is, or
    /// TrackPopupMenu was given TPM_LAYOUTRTL (#821).
    rtl: bool,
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
            let flags = (item.flags & 0xFFFF) | MF_HILITE;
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
            make_long(index, 0),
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
}

fn open_bar_item(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &mut Tracker,
    index: i32,
) {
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
                rect.bottom + 1,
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
    if tracker.stack.get(level).map(|p| p.hot) == Some(index) {
        return;
    }
    close_to(ctx, tracker, level + 1);
    let (menu, row) = {
        let popup = &mut tracker.stack[level];
        popup.hot = index;
        (
            popup.menu,
            popup.layout.rows.get(index.max(0) as usize).copied(),
        )
    };
    redraw_popup(ctx, &tracker.stack[level]);
    menu_select(ctx, memory, tracker, menu, index);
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
            open_popup(
                ctx,
                memory,
                tracker,
                item.submenu,
                origin.0 + width - 3,
                origin.1 + row.top - 3,
                index,
                Some(avoid),
            );
        }
    }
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

/// Run the modal menu loop. Returns the chosen command id, or 0.
fn run_loop(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &mut Tracker,
    button_down: bool,
) -> u32 {
    // WM_ENTERIDLE(MSGF_MENU, the popup): the menu is up and waits for
    // input (once here; Windows sends it each time its loop goes idle).
    // A program finds the popup window by it (the MIRROR guest, #821).
    if let Some(popup) = tracker.stack.last().map(|popup| popup.hwnd) {
        send(ctx, memory, tracker.owner, user::WM_ENTERIDLE, crate::win32::inputhook::MSGF_MENU, popup);
    }
    if !user::interactive(ctx, memory) {
        close_to(ctx, tracker, 0);
        return 0;
    }
    // Meanwhile the desktop gives this program every click (`published`).
    ctx.shared.borrow().gui.shown.set_in_menu(true);
    let result = menu_loop(ctx, memory, tracker, button_down);
    ctx.shared.borrow().gui.shown.set_in_menu(false);
    result
}

fn menu_loop(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &mut Tracker,
    mut button_down: bool,
) -> u32 {
    let mut result = 0u32;
    loop {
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
                        } else if depth == 1 {
                            close_to(ctx, tracker, 0);
                        } else {
                            break;
                        }
                    }
                    0x12 | 0xA4 | 0xA5 | 0x79 => break,
                    0x26 | 0x28 => {
                        if depth == 0 {
                            if tracker.bar_hot >= 0 {
                                let index = tracker.bar_hot;
                                open_bar_item(ctx, memory, tracker, index);
                                if !tracker.stack.is_empty() {
                                    let menu = tracker.stack[0].menu;
                                    let hot = step_hot(ctx, menu, -1, 1);
                                    set_popup_hot(ctx, memory, tracker, 0, hot);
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
                            set_popup_hot(ctx, memory, tracker, level, hot);
                        }
                    }
                    0x25 | 0x27 => {
                        let level = depth.saturating_sub(1);
                        let submenu_open = vk == 0x27 && depth > 0 && {
                            let popup = &tracker.stack[level];
                            selectable(ctx, popup.menu, popup.hot)
                                .map(|i| i.flags & MF_POPUP != 0)
                                .unwrap_or(false)
                        };
                        if submenu_open {
                            let menu = tracker.stack[depth - 1 + 0].menu;
                            let _ = menu;
                            if tracker.stack.len() > depth {
                                let sub = tracker.stack[depth].menu;
                                let hot = step_hot(ctx, sub, -1, 1);
                                set_popup_hot(ctx, memory, tracker, depth, hot);
                            }
                        } else if vk == 0x25 && depth > 1 {
                            close_to(ctx, tracker, depth - 1);
                        } else if tracker.bar_hwnd != 0 {
                            let count = ctx
                                .shared
                                .borrow()
                                .gui
                                .menus
                                .get(&tracker.bar_menu)
                                .map(|m| m.items.len() as i32)
                                .unwrap_or(0);
                            if count > 0 {
                                let next = (tracker.bar_hot + if vk == 0x25 { -1 } else { 1 })
                                    .rem_euclid(count);
                                let reopen = depth > 0;
                                if reopen {
                                    open_bar_item(ctx, memory, tracker, next);
                                    if !tracker.stack.is_empty() {
                                        let menu = tracker.stack[0].menu;
                                        let hot = step_hot(ctx, menu, -1, 1);
                                        set_popup_hot(ctx, memory, tracker, 0, hot);
                                    }
                                } else {
                                    set_bar_hot(ctx, tracker, next);
                                }
                            }
                        }
                    }
                    0x0D => {
                        if depth == 0 {
                            if tracker.bar_hot >= 0 {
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
                                        set_popup_hot(ctx, memory, tracker, 0, hot);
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
    if tracker.notify {
        send(ctx, memory, tracker.owner, WM_MENUSELECT, 0xFFFF_0000, 0);
        send(ctx, memory, tracker.owner, WM_EXITMENULOOP, 0, 0);
    }
    result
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
    let mut tracker = Tracker {
        owner: hwnd,
        bar_hwnd: hwnd,
        bar_menu: menu,
        bar_hot: -1,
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
    match start {
        Some(index) => {
            open_bar_item(ctx, memory, &mut tracker, index);
            if !tracker.stack.is_empty() {
                let menu = tracker.stack[0].menu;
                let hot = step_hot(ctx, menu, -1, 1);
                set_popup_hot(ctx, memory, &mut tracker, 0, hot);
            }
        }
        None => set_bar_hot(ctx, &mut tracker, 0),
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
        stack: Vec::new(),
        notify,
        rtl: owner_mirrored || flags & TPM_LAYOUTRTL != 0,
    };
    if notify {
        send(ctx, memory, owner, WM_ENTERMENULOOP, 1, 0);
        send(ctx, memory, owner, WM_INITMENU, menu, 0);
    }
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
        "CreateMenu" | "CreatePopupMenu" | "GetMenuCheckMarkDimensions" => 0,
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
            {
                let mut shared = ctx.shared.borrow_mut();
                let Some(window) = shared.gui.window_mut(args[0]) else {
                    return ok(0);
                };
                window.menu = args[1];
            }
            // The client area changed: same as SWP_FRAMECHANGED.
            user::set_window_pos(
                ctx,
                memory,
                args[0],
                0,
                0,
                0,
                0,
                0,
                0x1 | 0x2 | 0x4 | 0x10 | 0x20,
            );
            ok(1)
        }
        "DrawMenuBar" => {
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
        "GetMenuCheckMarkDimensions" => ok(make_long(13, 13)),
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
        assert_eq!(width, measured + 12, "the bar's item as wide as its label is drawn");
        // A popup: as wide as its widest label, drawn whole.
        let menu = GuestMenu { items: vec![MenuItem { text: units("日本語のテキスト\tCtrl+Ż"), id: 1, ..Default::default() }], popup: true };
        let shared = ctx.shared.borrow();
        let lines = super::popup_lines(&shared, &menu);
        let layout = super::popup_layout(&shared, &menu);
        assert_eq!(layout.width, 3 + 20 + lines[0].0.width + 24 + lines[0].1.as_ref().unwrap().width + 20 + 3);
        assert!(matches!(lines[0].1.as_ref().unwrap().line, FaceLine::Mixed(_)), "the accelerator's Ż linked too");
    }
}
