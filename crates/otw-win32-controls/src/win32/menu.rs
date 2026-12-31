//! USER32 menus: menu objects, MENU resources, the menu bar and popup menu
//! tracking loop, and keyboard accelerators.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    win32::gfx::Rect,
    win32::user::{
        self, ensure_surface, has_menu_bar, make_long, send, with_painter,
        Painter, ResName, WM_COMMAND, WS_CAPTION, WS_POPUP,
    },
    win32::{
        ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt, GuestMenu, GuestWindow,
        MenuItem, RawInput,
    },
};

mod bar_end;
mod destroyed;
mod info;
mod iteminfo;
mod layout;
mod owner_draw;
mod popup_id;
mod sysmenu;
mod tracking;

use self::iteminfo::*;
pub use self::{layout::*, sysmenu::*, tracking::*};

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
/// WM_MENUSELECT's flag for a selection the pointer made.
const MF_MOUSESELECT: u32 = 0x8000;

const WM_INITMENU: u32 = 0x0116;
const WM_INITMENUPOPUP: u32 = 0x0117;
const WM_MENUSELECT: u32 = 0x011F;
const WM_ENTERMENULOOP: u32 = 0x0211;
const WM_EXITMENULOOP: u32 = 0x0212;
/// A popup closed (#1615): wParam its menu, lParam `uninit_lparam`.
const WM_UNINITMENUPOPUP: u32 = 0x0125;

const ITEM_HEIGHT: i32 = 18;
const SEPARATOR_HEIGHT: i32 = 9;

pub(super) fn alloc_menu(gui: &mut crate::win32::GuiState, popup: bool) -> u32 {
    let handle = gui.next_menu;
    gui.next_menu += 4;
    gui.menus.insert(
        handle,
        GuestMenu {
            items: Vec::new(),
            popup,
        },
    );
    handle
}

fn new_menu(ctx: &ApiContext, popup: bool) -> u32 {
    alloc_menu(&mut ctx.shared.borrow_mut().gui, popup)
}

/// Parse a standard MENUITEMTEMPLATE resource into menu objects.
pub fn load_menu_template(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    va: u32,
) -> u32 {
    load_menu_template_at(ctx, memory, u64::from(va))
}

/// [`load_menu_template`] at a whole address: LoadMenuIndirect's template
/// in a 64-bit program's memory may be above 4 GiB (#2028, #2161).
pub fn load_menu_template_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> u32 {
    let version = memory
        .read_bytes_at(va, 4)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0);
    let header = memory
        .read_bytes_at(va + 2, 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0) as u64;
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
fn read_wide(memory: &mut dyn GuestMemory, cursor: &mut u64) -> Vec<u16> {
    let mut text: Vec<u16> = Vec::new();
    for _ in 0..512 {
        let unit = memory
            .read_bytes_at(*cursor, 2)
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

/// MENUEX items: { type, state, ID (DWORDs), flags (WORD), text (UTF-16,
/// NUL) } aligned to a DWORD; a popup's help ID and items follow it. Flag
/// 0x80 marks the last item and 0x01 a popup.
fn parse_items_ex(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    cursor: &mut u64,
    menu: u32,
    depth: usize,
) {
    if depth > 8 {
        return;
    }
    let dword = |memory: &mut dyn GuestMemory, at: u64| memory.read_u32_at(at).unwrap_or(0);
    for _ in 0..256 {
        let kind = dword(memory, *cursor);
        let state = dword(memory, *cursor + 4);
        let id = dword(memory, *cursor + 8);
        let flags = memory
            .read_bytes_at(*cursor + 12, 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or(0x80);
        *cursor += 14;
        let text = read_wide(memory, cursor);
        *cursor = (*cursor + 3) & !3;
        let mut item = MenuItem {
            flags: (kind | state) & 0xFFFF & !(MF_POPUP | 0x80),
            id,
            text,
            ..MenuItem::default()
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
    cursor: &mut u64,
    menu: u32,
    depth: usize,
) {
    if depth > 8 {
        return;
    }
    for _ in 0..256 {
        let flags = memory
            .read_bytes_at(*cursor, 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or(0x80) as u32;
        *cursor += 2;
        let mut item = MenuItem {
            flags: flags & !0x80,
            ..MenuItem::default()
        };
        if flags & MF_POPUP == 0 {
            item.id = memory
                .read_bytes_at(*cursor, 2)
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

/// The menu a window class names, in UTF-16 (or an ordinal).
pub fn load_menu(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name_va: u32,
) -> u32 {
    let name = user::res_name_wide(memory, name_va);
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
/// after it; a popup whose own ID (its submenu's handle, mostly) it is
/// only when no item has it. Notepad++ has File > New and a "＋" on its
/// menu bar with the same command and names a toolbar button's tip by
/// GetMenuString: File's New comes first (#729).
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
            // (By its ID, its menu's handle unless it was given another,
            // `rev2806.c menus`; one of a template has none here.)
            if (item.id == id || item.id == 0 && item.submenu == id) && id != 0 && fallback.is_none() {
                fallback = Some((menu, index));
            }
        } else if item.flags & MF_POPUP == 0 && item.id == id && item.flags & MF_SEPARATOR == 0 {
            return Some((menu, index));
        }
    }
    fallback
}

// ── Accelerators ─────────────────────────────────────────────────────────

fn load_accelerators(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name_va: u64,
) -> u32 {
    let name = user::res_name_at(memory, name_va);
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
    let handle = shared.alloc_user_handle();
    shared.gui.accelerators.insert(handle, entries);
    handle
}

fn translate_accelerator(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    table: u32,
    msg_va: u64,
) -> u32 {
    let message = user::read_message_at(memory, msg_va);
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

/// ModifyMenu's new item for `old`, given `flags`: without MF_POPUP among
/// them, an item that opens a submenu keeps it, as Windows changes only the
/// text, type, state and ID (it sets the item as SetMenuItemInfo does,
/// without MIIM_SUBMENU: Wine's MENU_mnu2mnuii). Notepad++ names its menu
/// bar's entries in its language so,
/// `ModifyMenuW(bar, i, MF_BYPOSITION, 0, name)`: replaced whole, its
/// menus opened nothing (#771). MF_POPUP with a number that is no menu
/// takes the submenu away (`popup_id`, #2720).
fn keep_submenu(old: &MenuItem, mut new: MenuItem, flags: u32) -> MenuItem {
    if flags & MF_POPUP == 0 && old.submenu != 0 {
        new.submenu = old.submenu;
        new.flags |= MF_POPUP;
    }
    new
}

// ── API surface ──────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateMenu" | "CreatePopupMenu" | "GetMenuCheckMarkDimensions" | "EndMenu" => 0,
        "DestroyMenu" | "GetMenu" | "GetMenuItemCount" | "DrawMenuBar" | "IsMenu"
        | "LoadMenuIndirectA" | "LoadMenuIndirectW" => 1,
        "LoadMenuW" | "GetMenuInfo" | "SetMenuInfo" => 2,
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
    // A 64-bit program's pointers whole: above 4 GiB with a low half of 0
    // is no NULL, under 0x10000 no resource ID (#2028).
    let arg = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    match name {
        // EndMenu: the calling thread's menu, if one is up, closes.
        "EndMenu" => {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.menu_end = shared.gui.menu_tracking;
            ok(1)
        }
        "CreateMenu" => ok(new_menu(ctx, false)),
        "CreatePopupMenu" => ok(new_menu(ctx, true)),
        // A 64-bit program's name (an ID only when the whole value is
        // under 0x10000) or template whole, its module as the subsystem
        // knows it (#2161).
        "LoadMenuA" | "LoadMenuW" => {
            let name = if name == "LoadMenuW" { user::res_name_wide_at(memory, arg(1)) } else { user::res_name_at(memory, arg(1)) };
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            ok(load_menu_named(ctx, memory, instance, name))
        }
        "LoadMenuIndirectA" | "LoadMenuIndirectW" => ok(load_menu_template_at(ctx, memory, arg(0))),
        "DestroyMenu" => {
            // (One another menu's item still names is kept for that
            // item, `destroyed`, #2261.)
            let existed = destroyed::destroy(&mut ctx.shared.borrow_mut().gui, args[0]);
            if !existed {
                ctx.shared.borrow_mut().last_error = 1401; // ERROR_INVALID_MENU_HANDLE
            }
            ok(existed as u32)
        }
        "IsMenu" => ok(destroyed::is_menu(&ctx.shared.borrow().gui, args[0]) as u32),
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
        "GetMenuItemCount" => {
            let shared = ctx.shared.borrow();
            let menu = shared.gui.menus.get(&args[0]).filter(|_| destroyed::is_menu(&shared.gui, args[0]));
            ok(menu.map(|m| m.items.len() as u32).unwrap_or(u32::MAX))
        }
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
                ok((count << 8) | (menu_state(item) & 0xFF))
            } else {
                ok(menu_state(item))
            }
        }
        "GetMenuStringA" | "GetMenuStringW" => {
            let Some((menu, index)) = locate(ctx, args[0], args[1], args[4]) else {
                return ok(0);
            };
            let text = ctx.shared.borrow().gui.menus[&menu].items[index]
                .text
                .clone();
            ok(give_text(ctx, memory, &text, arg(2), args[3], name.ends_with('W')).0)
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
                } else if item.submenu != 0 {
                    continue; // (its ID is its menu's handle, mostly)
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
            let (menu, position, flags, id) = if name.starts_with("AppendMenu") {
                (args[0], u32::MAX, args[1] | MF_BYPOSITION, args[2])
            } else {
                (args[0], args[1], args[2], args[3])
            };
            // lpNewItem whole: the text, an MF_BITMAP item's bitmap, an
            // MF_OWNERDRAW one's data (#1557, #2028).
            let whole = arg(if name.starts_with("AppendMenu") { 3 } else { 4 });
            // The item's text: whole from a W function, through the code
            // page from a program's A one (#771).
            let text = if flags & (MF_BITMAP | MF_OWNERDRAW | MF_SEPARATOR) == 0 && whole >= 0x10000 {
                read_text(ctx, memory, whole, name.ends_with('W'))
            } else {
                Vec::new()
            };
            // (MF_POPUP and no menu: a command, #2720; MF_SEPARATOR is
            // disabled, and a menu given itself gets a new empty popup,
            // #2726.)
            let (kept, submenu) = popup_id::popup_or_command(&mut ctx.shared.borrow_mut(), flags, id);
            let disabled = if flags & MF_SEPARATOR != 0 { MF_GRAYED | MF_DISABLED } else { 0 };
            let mut item = MenuItem {
                flags: (kept | disabled) & !(MF_BYPOSITION) & 0xFFFF,
                id,
                text,
                submenu,
                bitmap: if flags & MF_BITMAP != 0 { whole } else { 0 },
                data: if flags & MF_OWNERDRAW != 0 { whole } else { 0 },
                measured: None,
            };
            if name.starts_with("ModifyMenu") {
                let Some((target, index)) = locate(ctx, menu, position, flags) else {
                    return ok(0);
                };
                let mut shared = ctx.shared.borrow_mut();
                item.submenu = popup_id::submenu_for(&mut shared.gui, target, item.submenu);
                let slot = &mut shared.gui.menus.get_mut(&target).unwrap().items[index];
                // (An owner-drawn item keeps its bitmap and text, the
                // others their data: mdi1557 round m.)
                if flags & MF_OWNERDRAW != 0 {
                    item.bitmap = slot.bitmap;
                    item.text = slot.text.clone();
                } else {
                    item.data = slot.data;
                }
                *slot = keep_submenu(slot, item, flags);
                shared.gui.mark_dirty();
                return ok(1);
            }
            let location = if position == u32::MAX {
                None
            } else {
                locate(ctx, menu, position, flags)
            };
            let mut shared = ctx.shared.borrow_mut();
            // (At the end: before the buttons a menu bar ends in,
            // `bar_end`, #2261.)
            let (target, index) = match location {
                Some(found) => found,
                None => (menu, shared.gui.menus.get(&menu).map(|m| bar_end::end_place(m, &item)).unwrap_or(0)),
            };
            if !shared.gui.menus.contains_key(&target) {
                return ok(0);
            }
            item.submenu = popup_id::submenu_for(&mut shared.gui, target, item.submenu);
            let record = shared.gui.menus.get_mut(&target).unwrap();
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
        "GetMenuInfo" | "SetMenuInfo" => ok(info::call(ctx, memory, name, args)),
        "GetMenuCheckMarkDimensions" => {
            // (The menu font's, #1580.)
            let check = user::frame_metrics(&ctx.shared.borrow().gui).menu_check();
            ok(make_long(check, check))
        }
        "TrackPopupMenu" | "TrackPopupMenuEx" => {
            let (menu, flags, x, y, owner) = if name == "TrackPopupMenu" {
                (args[0], args[1], args[2] as i32, args[3] as i32, args[5])
            } else {
                (args[0], args[1], args[2] as i32, args[3] as i32, args[4])
            };
            // (Nothing opens and 0 for a menu that is not there
            // (ERROR_INVALID_MENU_HANDLE), an owner that is not a window
            // (ERROR_INVALID_WINDOW_HANDLE), TrackPopupMenuEx's TPMPARAMS
            // of any size but 20 (ERROR_INVALID_PARAMETER: 0, 1, 4, 16,
            // 19, 21, 24, 40, 0x7FFFFFFF and 0xFFFFFFFF measured), or a
            // menu already up on the thread (ERROR_POPUP_ALREADY_ACTIVE);
            // #1639, #1651, ncmouse1600.c rounds r1639 and r1651, runs
            // 51320944469 and 51331086673.)
            let params = if name == "TrackPopupMenuEx" { arg(5) } else { 0 };
            let error = {
                let shared = ctx.shared.borrow();
                if !shared.gui.menus.contains_key(&menu) {
                    1401
                } else if shared.gui.window(owner).is_none() {
                    1400
                } else if params != 0 && memory.read_u32_at(params) != Some(20) {
                    87
                } else if shared.gui.menu_tracking {
                    1446
                } else {
                    0
                }
            };
            if error != 0 {
                ctx.shared.borrow_mut().last_error = error;
                return ok(0);
            }
            ok(track_popup(ctx, memory, menu, flags, x, y, owner))
        }
        // (The name whole, #2161; LoadAcceleratorsW's is a copy of OTW's.)
        "LoadAcceleratorsA" => {
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            ok(load_accelerators(ctx, memory, instance, arg(1)))
        }
        "DestroyAcceleratorTable" => {
            ctx.shared.borrow_mut().gui.accelerators.remove(&args[0]);
            ok(1)
        }
        "TranslateAcceleratorA" => ok(translate_accelerator(ctx, memory, args[0], args[1], arg(2))),
        "CopyAcceleratorTableA" => {
            let entries = ctx
                .shared
                .borrow()
                .gui
                .accelerators
                .get(&args[0])
                .cloned()
                .unwrap_or_default();
            if arg(1) == 0 {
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
            let _ = memory.write_bytes_at(arg(1), &bytes);
            ok(entries.len().min(args[2] as usize) as u32)
        }
        _ => None,
    }
}

/// USER32's menu implementation registered with the Win32 core (#2821).
pub struct OwnMenuHooks;

pub static MENU_HOOKS: OwnMenuHooks = OwnMenuHooks;

/// Register [`MENU_HOOKS`] with `dlls::registry`.
pub fn register_hooks() {
    crate::win32::dlls::registry::register_menu(&MENU_HOOKS);
}

impl crate::win32::dlls::MenuHooks for OwnMenuHooks {
    fn load_menu(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, name_va: u32) -> u32 {
        load_menu(ctx, memory, instance, name_va)
    }

    fn sync_bar_rows(&self, shared: &mut crate::win32::SharedState, hwnd: u32) -> bool {
        sync_bar_rows(shared, hwnd)
    }

    fn bar_lines(&self, shared: &crate::win32::SharedState, items: &[MenuItem]) -> Vec<MenuLine> {
        bar_lines(shared, items)
    }

    fn bar_item_rects(&self, shared: &crate::win32::SharedState, window: &GuestWindow) -> (Vec<Rect>, i32) {
        bar_item_rects(shared, window)
    }

    fn keeps_capture(&self, ctx: &ApiContext, thread: u32) -> bool {
        keeps_capture(&ctx.shared.borrow().gui, thread)
    }

    fn end_for_cancel(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
        end_for_cancel(ctx, memory, hwnd);
    }

    fn end_for_destroy(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
        end_for_destroy(ctx, memory, hwnd);
    }

    fn end_for_activation(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, top: u32) {
        end_for_activation(ctx, memory, top);
    }

    fn key_menu_from(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, start: KeyStart) {
        key_menu_from(ctx, memory, hwnd, start);
    }

    fn mouse_menu(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, lparam: u32) {
        mouse_menu(ctx, memory, hwnd, lparam);
    }

    fn track_system_menu(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: Option<(i32, i32)>) {
        track_system_menu(ctx, memory, hwnd, at);
    }

    fn sys_menu(&self, ctx: &ApiContext, hwnd: u32) -> u32 {
        sys_menu(ctx, hwnd)
    }

    fn ensure_sys_menu(&self, ctx: &ApiContext, hwnd: u32) {
        ensure_sys_menu(ctx, hwnd);
    }

    fn draw_menu_bar(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
        let _ = dispatch(ctx, memory, "DrawMenuBar", &[hwnd], 1); // guard: own call (a window)
    }

    fn item_rect(&self, shared: &crate::win32::SharedState, hwnd: u32, menu: u32, item: u32) -> Option<Rect> {
        item_rect(shared, hwnd, menu, item)
    }

    fn item_from_point(&self, shared: &crate::win32::SharedState, hwnd: u32, menu: u32, x: i32, y: i32) -> i32 {
        item_from_point(shared, hwnd, menu, x, y)
    }

    fn bar_info(&self, shared: &crate::win32::SharedState, hwnd: u32, object: u32, item: u32) -> Result<BarInfo, u32> {
        bar_info(shared, hwnd, object, item)
    }
}

#[cfg(test)]
mod own_colours_tests;
#[cfg(test)]
mod placing_tests;
#[cfg(test)]
mod tracking_tests;
#[cfg(test)]
mod cancel_tests;
#[cfg(test)]
mod by_command_tests;
#[cfg(test)]
mod unicode_text_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod text_high_tests;
#[cfg(test)]
mod ncmouse_tests;
#[cfg(test)]
mod altkeys2233_tests;
#[cfg(test)]
mod altmenu2286_tests;
#[cfg(test)]
mod popid2720_tests;
#[cfg(test)]
mod classmenu_tests;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod framemetrics_tests;
#[cfg(test)]
mod sessionparams_tests;
#[cfg(test)]
mod modern_api1914_tests;
#[cfg(test)]
mod core_split_tests;
