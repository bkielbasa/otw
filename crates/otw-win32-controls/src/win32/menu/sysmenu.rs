//! The window menu (the system menu): its items, its icon's place and tracking it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
pub(super) fn prepare_sys_menu(ctx: &ApiContext, hwnd: u32) -> Option<(u32, (i32, i32))> {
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
            if item.id != 0 && item.submenu == 0 {
                item.flags = if enabled(item.id) {
                    item.flags & !(MF_GRAYED | MF_DISABLED)
                } else {
                    item.flags | MF_GRAYED | MF_DISABLED
                };
            }
        }
    }
    let frame = window.metrics.frame_width(window.style, window.ex_style);
    let (wx, wy) = user::window_screen_origin(&shared.gui, hwnd);
    // (Under the caption icon: at a mirrored window's right, where
    // the popup ends. Windows: a window at 120..420 has its window
    // menu at 227..412; #822, run 50310332519; and from the icon's
    // bottom, 150 of a window at 120 whose frame is 8, #896.)
    let x = if user::rtl::mirrored(&window) { wx + window.width - frame } else { wx + frame };
    Some((menu, (x, wy + sys_icon_rect(&window).bottom)))
}

/// Whether a window has a system menu to reach from its menu bar: a
/// caption with WS_SYSMENU.
pub(super) fn has_sys_menu(window: &GuestWindow) -> bool {
    window.style & WS_CAPTION == WS_CAPTION && window.style & user::WS_SYSMENU != 0
}

/// The caption's icon (where the system menu opens) in the window: a
/// square as high as the caption inside the frame, at a mirrored
/// window's right (#864, run 50333635996: 8 8 30 30 of a window 300
/// wide whose frame is 8 and caption 22, 270 8 292 30 of a mirrored
/// one): a caption button's height, the caption's without its last row.
pub(crate) fn sys_icon_rect(window: &GuestWindow) -> Rect {
    let frame = window.metrics.frame_width(window.style, window.ex_style);
    let side = window.metrics.caption_button.1;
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

/// Whether `menu` is `hwnd`'s window menu.
pub(super) fn is_sys_menu(ctx: &ApiContext, hwnd: u32, menu: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.props.iter().any(|(k, v)| k == "otw_sysmenu" && *v == menu))
}

/// The menu of `hwnd`'s own that stands for its system menu's place in
/// its menu bar, made the first time: one item, a popup of `sys` (the
/// window menu now), MF_HILITE while `hilite` (the place selected). It
/// is WM_MENUSELECT's menu for the place (wParam 0, MF_SYSMENU |
/// MF_POPUP | MF_HILITE) and WM_INITMENU's for a window without a bar;
/// GetSystemMenu goes on naming `sys`. The same menu each time, one per
/// window, as Windows Server 2025 and 2022 (#1640, ncmouse1600.c round
/// r1639, run 51320944469: GetMenuItemCount 1, GetSubMenu(m, 0) the
/// system menu, GetMenuItemID -1, GetMenuState 790).
pub(super) fn sys_place(ctx: &ApiContext, hwnd: u32, sys: u32, hilite: bool) -> u32 {
    let existing = ctx.shared.borrow().gui.window(hwnd).and_then(|w| w.props.iter().find(|(k, _)| k == "otw_sysplace").map(|(_, v)| *v));
    let menu = match existing {
        Some(menu) => menu,
        None => {
            let menu = new_menu(ctx, true);
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.props.push(("otw_sysplace".into(), menu));
            }
            menu
        }
    };
    let flags = MF_POPUP | if hilite { MF_HILITE } else { 0 };
    if let Some(record) = ctx.shared.borrow_mut().gui.menus.get_mut(&menu) {
        record.items = vec![MenuItem { flags, id: 0, text: Vec::new(), submenu: sys, ..Default::default() }];
    }
    menu
}

/// The window menu of `hwnd`, made if it has none yet. An MDI child's
/// closes with Ctrl+F4 and has Next (Ctrl+F6, SC_NEXTWINDOW) after a
/// separator (#1556, mdi1057 round c).
pub fn sys_menu(ctx: &ApiContext, hwnd: u32) -> u32 {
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
    let mdi_child = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & user::WS_CHILD != 0 && w.ex_style & user::mdi::WS_EX_MDICHILD != 0);
    let mut items: Vec<(&str, u32)> = vec![
        ("&Restore", 0xF120),
        ("&Move", 0xF010),
        ("&Size", 0xF000),
        ("Mi&nimize", 0xF020),
        ("Ma&ximize", 0xF030),
        ("", 0),
        ("&Close\tAlt+F4", 0xF060),
    ];
    if mdi_child {
        items[6].0 = "&Close\tCtrl+F4";
        items.extend([("", 0), ("Nex&t\tCtrl+F6", 0xF040)]);
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let m = shared.gui.menus.get_mut(&menu).unwrap();
        for (text, id) in items {
            m.items.push(MenuItem {
                flags: if id == 0 { MF_SEPARATOR } else { 0 },
                id,
                text: text.encode_utf16().collect(),
                submenu: 0,
                ..Default::default()
            });
        }
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.props.push(("otw_sysmenu".into(), menu));
        }
    }
    menu
}
