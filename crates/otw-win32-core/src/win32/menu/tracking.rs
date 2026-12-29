//! The menu loop: the bar and the popups open under it, the selection by mouse and keys, and TrackPopupMenu.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuiState;

pub(super) struct OpenPopup {
    pub(super) menu: u32,
    pub(super) hwnd: u32,
    pub(super) origin: (i32, i32),
    pub(super) layout: PopupLayout,
    pub(super) hot: i32,
}

/// `Tracker::bar_hot` with the system menu selected.
pub(super) const SYS_HOT: i32 = -2;

pub(super) struct Tracker {
    pub(super) owner: u32,
    pub(super) bar_hwnd: u32,
    pub(super) bar_menu: u32,
    /// The bar's item selected; -1 none, `SYS_HOT` the system menu.
    pub(super) bar_hot: i32,
    /// The owner's system menu, part of its menu bar's ring of items
    /// (0: a popup tracked alone, or a window with none).
    pub(super) sys_menu: u32,
    pub(super) stack: Vec<OpenPopup>,
    pub(super) notify: bool,
    /// The popups are mirrored (WS_EX_LAYOUTRTL): the owner is, or
    /// TrackPopupMenu was given TPM_LAYOUTRTL (#821).
    pub(super) rtl: bool,
    /// The selection follows the mouse (the last input was the
    /// pointer's): WM_MENUSELECT says MF_MOUSESELECT (#1615, run
    /// 51315190811: "0 8090 bar" for File pressed, "65 8080 file" for
    /// Open under the pointer, "65 80" for it by Down).
    pub(super) mouse: bool,
    /// The bar's popups are down: the arrow keys open the next item's,
    /// across an item that has none (File, Go, the system menu: Right
    /// from Go opens the system menu, #1615, run 51315190811). Escape
    /// closing the bar's popup ends it.
    pub(super) dropped: bool,
}

/// The open popups as the rest of USER sees them (`GuiState::
/// open_menus`): GetMenuItemRect, GetMenuBarInfo and MN_GETHMENU answer
/// from it.
fn publish(ctx: &ApiContext, tracker: &Tracker) {
    ctx.shared.borrow_mut().gui.open_menus = tracker.stack.iter().map(|popup| (popup.menu, popup.hwnd, popup.hot)).collect();
    snapshot(ctx, tracker);
}

/// The loop as DestroyWindow sees it (`GuiState::menu_loop`), kept as
/// its owner, bar item and popups change; nothing once it was ended.
fn snapshot(ctx: &ApiContext, tracker: &Tracker) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(state) = shared.gui.menu_loop.as_mut().filter(|state| !state.closed) {
        *state = loop_state(tracker);
    }
}

fn loop_state(tracker: &Tracker) -> crate::win32::MenuLoop {
    crate::win32::MenuLoop { owner: tracker.owner, bar_hwnd: tracker.bar_hwnd, bar_menu: tracker.bar_menu, bar_hot: tracker.bar_hot, sys_menu: tracker.sys_menu, notify: tracker.notify, closed: false }
}

/// A loop begins: DestroyWindow of its owner ends it from here on.
fn begin_loop(ctx: &ApiContext, tracker: &Tracker) {
    ctx.shared.borrow_mut().gui.menu_loop = Some(loop_state(tracker));
}

/// Its owner was destroyed and the loop ended inside DestroyWindow.
fn closed(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().gui.menu_loop.is_some_and(|state| state.closed)
}

/// DestroyWindow of `hwnd`, before anything else it does (before its
/// parent's WM_PARENTNOTIFY and its hiding): a menu loop whose owner is
/// `hwnd` ends here, the owner told WM_CAPTURECHANGED (lParam 0), then
/// WM_UNINITMENUPOPUP of each popup open, the innermost first (a popup
/// still being opened, in its WM_INITMENUPOPUP, is not one), the closing
/// WM_MENUSELECT and WM_EXITMENULOOP (with TPM_NONOTIFY only the first
/// and the third). A loop whose owner is a window inside `hwnd` ends
/// with nothing sent. The loop, on its next look, sends nothing more and
/// returns. As on Windows Server 2025 and 2022 for a popup tracked, a
/// bar's popups, the bar alone and the system menu, whether the owner
/// is destroyed from a posted message, a timer, WM_ENTERIDLE,
/// WM_MENUSELECT, WM_COMMAND or WM_INITMENUPOPUP (#1651, ncmouse1600.c
/// rounds r1639 and r1651, runs 51320944469 and 51331086673).
pub fn end_for_destroy(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let state = {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        let Some(state) = gui.menu_loop.filter(|state| !state.closed) else { return };
        if state.owner != hwnd && !user::is_descendant(gui, state.owner, hwnd) {
            return;
        }
        if let Some(state) = gui.menu_loop.as_mut() {
            state.closed = true;
        }
        state
    };
    if state.owner != hwnd {
        close_silently(ctx, &mut ended_tracker(ctx, state));
        return;
    }
    end_told(ctx, memory, state);
}

/// DefWindowProc's WM_CANCELMODE for `hwnd`: a menu loop whose owner it
/// is ends inside the call, the owner told what it is told when it is
/// destroyed ([`end_for_destroy`]: WM_CAPTURECHANGED, WM_UNINITMENUPOPUP
/// of each popup open, the innermost first, the closing WM_MENUSELECT,
/// WM_EXITMENULOOP; with TPM_NONOTIFY the first and the third), and the
/// popups' windows are gone when it returns; TrackPopupMenu then returns
/// 0 with TPM_RETURNCMD, 1 without, the last error 0. So for the message
/// posted or sent to the owner, or DefWindowProc called with it, for a
/// popup tracked, its submenu open and a menu bar's popup. Nothing ends
/// the menu when the owner's procedure keeps the message from
/// DefWindowProc, nor does WM_CANCELMODE to the menu's own window, to
/// another window of the thread, to the owner's child or to the thread
/// (#2368, `scripts/windows-oracle/gui2366.c`, part `cancelmenu`, run
/// 51925434994, Server 2025 and 2022). On OTW the message went by, and a
/// program that posts it from each WM_ENTERIDLE until the menu is gone
/// never left the menu.
pub fn end_for_cancel(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let state = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(state) = shared.gui.menu_loop.as_mut().filter(|state| !state.closed && state.owner == hwnd) else { return };
        state.closed = true;
        *state
    };
    end_told(ctx, memory, state);
}

/// The bar's loop running now (a menu bar's, or the window menu's place's
/// in a window without one), not TrackPopupMenu's: its owner.
fn bar_loop_owner(gui: &GuiState) -> Option<u32> {
    gui.menu_loop.filter(|state| !state.closed && state.bar_hwnd != 0).map(|state| state.owner)
}

/// Another top-level window (`top`) is about to be activated: a bar's
/// loop ends first, its owner sent WM_CANCELMODE, as SetForegroundWindow
/// does on Windows (WM_CANCELMODE, WM_CAPTURECHANGED, WM_MENUSELECT's end
/// and WM_EXITMENULOOP before the owner's WM_ACTIVATE; #2286,
/// altmenu2286.c, `testdata/altmenu2286-windows.txt`).
pub fn end_for_activation(ctx: &ApiContext, memory: &mut dyn GuestMemory, top: u32) {
    let owner = {
        let shared = ctx.shared.borrow();
        bar_loop_owner(&shared.gui).filter(|&owner| shared.gui.top_level_for(owner) != Some(top))
    };
    if let Some(owner) = owner {
        send(ctx, memory, owner, user::WM_CANCELMODE, 0, 0);
        // (Kept from DefWindowProc: the loop ends itself, once the
        // activation is told, run 52396861498.)
        let gui = &mut ctx.shared.borrow_mut().gui;
        if bar_loop_owner(gui) == Some(owner) {
            gui.menu_end = true;
        }
    }
}

/// Whether `thread`'s SetCapture and ReleaseCapture do nothing: a bar's
/// loop has the mouse captured for its owner and keeps it, both answering
/// 0 (#2286, altmenu2286.c).
pub fn keeps_capture(gui: &GuiState, thread: u32) -> bool {
    bar_loop_owner(gui).is_some_and(|owner| gui.capture == owner && gui.window(owner).is_some_and(|w| w.thread == 0 || w.thread == thread))
}

/// The tracker of a loop ended from outside it: its popups as published.
fn ended_tracker(ctx: &ApiContext, state: crate::win32::MenuLoop) -> Tracker {
    let stack = ctx.shared.borrow().gui.open_menus.iter().map(|&(menu, hwnd, hot)| OpenPopup { menu, hwnd, origin: (0, 0), layout: PopupLayout::default(), hot }).collect();
    Tracker { owner: state.owner, bar_hwnd: state.bar_hwnd, bar_menu: state.bar_menu, bar_hot: state.bar_hot, sys_menu: state.sys_menu, stack, notify: state.notify, rtl: false, mouse: false, dropped: false }
}

/// A loop ended from outside it (marked closed already), its owner told.
fn end_told(ctx: &ApiContext, memory: &mut dyn GuestMemory, state: crate::win32::MenuLoop) {
    let mut tracker = ended_tracker(ctx, state);
    let_capture_go(ctx, memory, tracker.owner);
    close_to(ctx, memory, &mut tracker, 0);
    set_bar_hot(ctx, &mut tracker, -1);
    // (Past the thread's message filter hooks first, as the loop's own,
    // #1696, ncmouse1600.c round r1696, run 51351884421.)
    select_sent(ctx, memory, tracker.owner, 0xFFFF_0000, 0);
    if tracker.notify {
        send(ctx, memory, tracker.owner, WM_EXITMENULOOP, u32::from(tracker.bar_hwnd == 0), 0);
    }
}

/// The popups' windows gone with nothing sent (a loop already ended).
fn close_silently(ctx: &ApiContext, tracker: &mut Tracker) {
    let mut shared = ctx.shared.borrow_mut();
    for popup in tracker.stack.drain(..) {
        shared.gui.windows.retain(|w| w.hwnd != popup.hwnd);
        crate::win32::kobj::remove_window(popup.hwnd);
        shared.gdi.surfaces.remove(&popup.hwnd);
    }
    shared.gui.open_menus.clear();
    if shared.gui.menu_bar_hot.is_some_and(|(hwnd, _)| hwnd == tracker.bar_hwnd) {
        shared.gui.menu_bar_hot = None;
    }
    shared.gui.mark_dirty();
}

/// Where a submenu (`width` wide) of a popup at `left`, `parent` wide,
/// starts: over the parent's last 6 pixels; a mirrored popup's to its
/// left, over its first 3 (#845: on Windows the submenu of a mirrored
/// popup at 147..300 is at 2..150, of an unmirrored one at 300..453 at
/// 447..595, and a menu bar popup's at 128..262 at 256..404; Server
/// 2022 and 2025, runs 50324295889 and 50333635996).
pub(super) fn submenu_left(mirrored: bool, left: i32, parent: i32, width: i32) -> i32 {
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
pub(super) fn forward_key(mirrored: bool) -> u32 {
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
pub(super) fn rect_at(rects: &[Rect], x: i32, y: i32) -> i32 {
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
                let frame = window.metrics.frame_width(window.style, window.ex_style);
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
/// aligned) in a 64-bit process, at its whole address (#2080).
pub fn write_bar_info(memory: &mut dyn GuestMemory, va: u64, info: &BarInfo) {
    use crate::win32::GuestMemoryAt;
    let _ = crate::win32::gdi::write_rect_at(memory, va + 4, info.rect);
    let flags = u32::from(info.bar_focused) | u32::from(info.focused) << 1;
    if memory.ptr_size() == 8 {
        for (at, value) in [(24, info.menu), (28, 0), (32, info.popup), (36, 0), (40, flags)] {
            let _ = memory.write_u32_at(va + at, value);
        }
    } else {
        for (at, value) in [(20, info.menu), (24, info.popup), (28, flags)] {
            let _ = memory.write_u32_at(va + at, value);
        }
    }
}

/// Draw `popup`, the rows its program draws by the owner's hand
/// (`owner_draw`): all of it, or in a menu the program draws any of, with
/// `changed`, those two items' rows (the one left, the one selected).
fn redraw_popup(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, popup: &OpenPopup, changed: Option<[i32; 2]>) {
    let menu = ctx
        .shared
        .borrow()
        .gui
        .menus
        .get(&popup.menu)
        .cloned()
        .unwrap_or_default();
    let classic = owner_draw::is_classic(&menu);
    let changed = changed.filter(|_| classic);
    {
        let mut shared = ctx.shared.borrow_mut();
        let lines = popup_lines(&shared, &menu);
        // (A mirrored popup's items from its right, #821.)
        let rtl = shared.gui.window(popup.hwnd).is_some_and(user::rtl::mirrored);
        with_painter(&mut shared, popup.hwnd, false, |p| {
            p.mirror = rtl.then_some(popup.layout.width);
            draw_popup_rows(p, &menu, &lines, &popup.layout, popup.hot, changed)
        });
    }
    if classic {
        owner_draw::draw(ctx, memory, owner, popup.menu, popup.hwnd, &popup.layout.rows, popup.hot, changed);
    }
}

fn set_bar_hot(ctx: &ApiContext, tracker: &mut Tracker, index: i32) {
    let was_sys = tracker.bar_hot == SYS_HOT;
    tracker.bar_hot = index;
    snapshot(ctx, tracker);
    if tracker.bar_hwnd == 0 {
        return;
    }
    if was_sys && index != SYS_HOT {
        sys_place(ctx, tracker.bar_hwnd, tracker.sys_menu, false);
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.menu_bar_hot = if index >= 0 {
        Some((tracker.bar_hwnd, index))
    } else {
        None
    };
    user::paint_nc(&mut shared, tracker.bar_hwnd);
}

/// WM_MENUSELECT's MF_MOUSESELECT for a selection the pointer made.
fn mouse_select(tracker: &Tracker) -> u32 {
    if tracker.mouse {
        MF_MOUSESELECT
    } else {
        0
    }
}

fn menu_select(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &Tracker,
    menu: u32,
    index: i32,
) {
    // (Also with TPM_NONOTIFY: "c9 80 ctx" for Alpha by Down, #1639,
    // ncmouse1600.c round r1639, run 51320944469.)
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
            let flags = (item.flags & 0xFFFF) | MF_HILITE | system | mouse_select(tracker);
            select_sent(ctx, memory, tracker.owner, make_long(id as i32, flags as i32), menu);
        }
        _ => {
            select_sent(ctx, memory, tracker.owner, make_long(0, 0), menu);
        }
    }
}

/// Where a menu bar item's popup (`width` wide) starts: at the item's
/// left; in a mirrored window ending at the item's right (#822).
pub(super) fn bar_popup_left(mirrored: bool, item: Rect, width: i32) -> i32 {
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
    // Where a popup of a size goes: known once WM_INITMENUPOPUP and
    // WM_MEASUREITEM were answered.
    place: &dyn Fn((i32, i32)) -> (i32, i32),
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
            make_long(index, i32::from(is_sys_popup(tracker, menu))),
        );
        // (Its owner destroyed meanwhile: the loop ended without it,
        // #1651.)
        if closed(ctx) {
            return;
        }
    }
    owner_draw::measure(ctx, memory, tracker.owner, menu);
    if closed(ctx) {
        return;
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
    let (mut px, mut py) = place((layout.width, layout.height));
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
            // (The border is not of its client area, where a program
            // draws its items, #2814.)
            nc_override: Some((owner_draw::BORDER, owner_draw::BORDER, owner_draw::BORDER, owner_draw::BORDER)),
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
    tracker.stack.push(popup);
    // (Known before its program draws in it: DestroyWindow of the owner
    // there takes it away.)
    publish(ctx, tracker);
    if let Some(popup) = tracker.stack.last() {
        redraw_popup(ctx, memory, tracker.owner, popup, None);
    }
}

/// `menu` is the system menu opened from the bar's ring, as
/// WM_INITMENUPOPUP's high word and WM_UNINITMENUPOPUP's lParam say. Not
/// the system menu given to TrackPopupMenu: high word 0, lParam 0 (#1651,
/// ncmouse1600.c round r1651, run 51331086673).
fn is_sys_popup(tracker: &Tracker, menu: u32) -> bool {
    tracker.bar_hwnd != 0 && tracker.sys_menu != 0 && menu == tracker.sys_menu
}

/// WM_UNINITMENUPOPUP's lParam for `menu`: MF_SYSMENU in the high word
/// for the system menu (0x20000000), else 0.
pub(super) fn uninit_lparam(tracker: &Tracker, menu: u32) -> u32 {
    if is_sys_popup(tracker, menu) {
        MF_SYSMENU << 16
    } else {
        0
    }
}

/// The popups above `depth` closed, the innermost first, the owner told
/// of each as it goes (WM_UNINITMENUPOPUP, the popup's menu; #1615:
/// Windows tells a submenu, then the popup it came from, for Escape,
/// Alt, an item chosen, a click elsewhere, a move along the bar;
/// ncmouse1600.c round r1615, run 51314453484).
fn close_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker, depth: usize) {
    while tracker.stack.len() > depth {
        let popup = tracker.stack.pop().unwrap();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.retain(|w| w.hwnd != popup.hwnd);
            crate::win32::kobj::remove_window(popup.hwnd);
            shared.gdi.surfaces.remove(&popup.hwnd);
            shared.gui.mark_dirty();
        }
        publish(ctx, tracker);
        if tracker.notify {
            let lparam = uninit_lparam(tracker, popup.menu);
            send(ctx, memory, tracker.owner, WM_UNINITMENUPOPUP, popup.menu, lparam);
        }
    }
    publish(ctx, tracker);
}

/// The bar's popup closed with the loop going on (Escape, or the keys
/// or the pointer moving along the bar): the owner is told its bar item
/// is the one selected again, after WM_UNINITMENUPOPUP (#1615: "0 90
/// bar" for File, "0 2090" for the system menu's place; run
/// 51314453484). Nothing without a popup open.
fn close_bar_popup(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker) {
    if tracker.stack.is_empty() {
        return;
    }
    close_to(ctx, memory, tracker, 0);
    let hot = tracker.bar_hot;
    if hot == SYS_HOT {
        select_bar_item(ctx, memory, tracker, SYS_HOT);
    } else if hot >= 0 {
        menu_select(ctx, memory, tracker, tracker.bar_menu, hot);
    }
}

/// The item after (`delta` 1) or before (-1) `current` in a menu bar's
/// ring: its `count` items and, with `sys`, the window's system menu
/// between the last and the first (#864, Windows Server 2022 and 2025,
/// run 50333635996: Right from View opens the system menu, Left from
/// there View again, Left from File the system menu).
pub(super) fn ring_step(count: i32, sys: bool, current: i32, delta: i32) -> i32 {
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

/// WM_NEXTMENU: the menu an arrow key at an end of the ring leaves.
/// The system menu when it is selected; the bar from its first item with
/// Left and its last with Right (#1556: Windows asks there and nowhere
/// else, mdi1057 round c).
pub(super) fn ring_edge(tracker: &Tracker, count: i32, forward: bool) -> Option<u32> {
    if tracker.bar_hot == SYS_HOT {
        return (tracker.sys_menu != 0).then_some(tracker.sys_menu);
    }
    let end = if forward { count - 1 } else { 0 };
    (count > 0 && tracker.bar_hot == end && tracker.bar_menu != 0).then_some(tracker.bar_menu)
}

/// The bar's items the arrow keys go through: all but a maximized MDI
/// child's buttons at its end (#1556: Right from the last menu goes to
/// the system menu, mdi1057 round c).
pub(super) fn ring_count(ctx: &ApiContext, tracker: &Tracker) -> i32 {
    let shared = ctx.shared.borrow();
    let Some(menu) = shared.gui.menus.get(&tracker.bar_menu) else { return 0 };
    let buttons = menu.items.iter().rev().take_while(|item| matches!(user::mdi::bar_glyph(&shared, tracker.bar_hwnd, item), Some(user::mdi::BarGlyph::Button(_)))).count();
    (menu.items.len() - buttons) as i32
}

/// MDINEXTMENU: hmenuIn, hmenuNext, hwndNext.
const MDINEXTMENU: crate::win32::x64::Layout = crate::win32::x64::Layout::new(&[crate::win32::x64::F::P, crate::win32::x64::F::P, crate::win32::x64::F::P]);

/// Ask the owner where the arrow key `vk` goes on from `menu_in`
/// (WM_NEXTMENU with an MDINEXTMENU): the menu and the window that owns
/// it, if it names both.
fn next_menu(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &Tracker, vk: u32, menu_in: u32) -> Option<(u32, u32)> {
    if !tracker.notify {
        return None;
    }
    let block = user::scratch(ctx, 32);
    if block == 0 {
        return None;
    }
    crate::win32::x64::write_struct(memory, &MDINEXTMENU, block, &[menu_in, 0, 0]);
    send(ctx, memory, tracker.owner, user::mdi::WM_NEXTMENU, vk, block);
    let view = crate::win32::x64::View::new(memory, &MDINEXTMENU, block);
    let (menu, hwnd) = (view.get32(memory, 1), view.get32(memory, 2));
    user::free_scratch(ctx, block);
    let known = ctx.shared.borrow().gui.menus.contains_key(&menu) && ctx.shared.borrow().gui.window(hwnd).is_some();
    (menu != 0 && hwnd != 0 && known).then_some((menu, hwnd))
}

/// The keys go on in `hwnd`'s `menu` (WM_NEXTMENU's answer): it is the
/// owner from here on; its system menu is selected, or its bar's first
/// item (Right) or last (Left), opened when a popup was (`reopen`).
fn switch_owner(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker, menu: u32, hwnd: u32, forward: bool, reopen: bool) {
    close_to(ctx, memory, tracker, 0);
    set_bar_hot(ctx, tracker, -1);
    let system = is_sys_menu(ctx, hwnd, menu);
    tracker.owner = hwnd;
    tracker.bar_hwnd = hwnd;
    let target = if system {
        tracker.sys_menu = menu;
        tracker.bar_menu = ctx.shared.borrow().gui.window(hwnd).filter(|w| has_menu_bar(w)).map_or(0, |w| w.menu);
        SYS_HOT
    } else {
        tracker.bar_menu = menu;
        tracker.sys_menu = bar_sys_menu(ctx, hwnd);
        let count = ctx.shared.borrow().gui.menus.get(&menu).map_or(0, |m| m.items.len() as i32);
        if forward { 0 } else { count - 1 }
    };
    snapshot(ctx, tracker);
    take_capture(ctx, memory, hwnd);
    if reopen {
        open_bar_item(ctx, memory, tracker, target);
        if !tracker.stack.is_empty() {
            let menu = tracker.stack[0].menu;
            let hot = step_hot(ctx, menu, -1, 1);
            set_popup_hot_as(ctx, memory, tracker, 0, hot, false);
        }
    } else {
        select_bar_item(ctx, memory, tracker, target);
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
        // (The place's own menu, not the system menu, #1640.)
        let place = sys_place(ctx, tracker.bar_hwnd, tracker.sys_menu, true);
        if tracker.notify {
            select_sent(ctx, memory, tracker.owner, make_long(0, (MF_SYSMENU | MF_POPUP | MF_HILITE | mouse_select(tracker)) as i32), place);
        }
    } else {
        menu_select(ctx, memory, tracker, tracker.bar_menu, index);
    }
}

/// The system menu opened from the bar's ring: under the caption's
/// icon, where Alt+Space opens it (a mirrored window's ending at the
/// icon's right).
fn open_sys_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker) {
    // (Selected already, with nothing open: the owner is not told again,
    // #2286, altmenu2286.c, "over A dE".)
    if tracker.bar_hot != SYS_HOT || !tracker.stack.is_empty() {
        close_bar_popup(ctx, memory, tracker);
        select_bar_item(ctx, memory, tracker, SYS_HOT);
    }
    let Some((menu, (x, y))) = prepare_sys_menu(ctx, tracker.bar_hwnd) else { return };
    tracker.rtl = ctx.shared.borrow().gui.window(tracker.bar_hwnd).is_some_and(user::rtl::mirrored);
    let rtl = tracker.rtl;
    open_popup(ctx, memory, tracker, menu, &|(width, _)| (if rtl { x - width } else { x }, y), 0, None);
    tracker.dropped = true;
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
    // (Told of the item once: Down on the one selected opens it without
    // another WM_MENUSELECT, #2286, altmenu2286.c, "bar A dE".)
    let selected = tracker.bar_hot == index && tracker.stack.is_empty();
    close_bar_popup(ctx, memory, tracker);
    set_bar_hot(ctx, tracker, index);
    let rects = bar_rects(&ctx.shared.borrow(), tracker.bar_hwnd);
    let item = ctx
        .shared
        .borrow()
        .gui
        .menus
        .get(&tracker.bar_menu)
        .and_then(|m| m.items.get(index as usize).cloned());
    if !selected {
        menu_select(ctx, memory, tracker, tracker.bar_menu, index);
    }
    if let (Some(item), Some(rect)) = (item, rects.get(index as usize)) {
        // (A maximized MDI child's system menu in its frame's bar: its
        // items enabled for the child, Restore among them, #1556.)
        let merged = user::mdi::merged_child(&ctx.shared.borrow(), tracker.bar_hwnd);
        if let Some(child) = merged.filter(|&child| item.submenu != 0 && is_sys_menu(ctx, child, item.submenu)) {
            prepare_sys_menu(ctx, child);
        }
        if item.submenu != 0 && item.flags & (MF_GRAYED | MF_DISABLED) == 0 {
            // (A mirrored window's: mirrored, its right edge at the
            // item's. Windows: File at 380..412 opens a popup at
            // 285..412; #822, run 50310332519.)
            tracker.rtl = ctx.shared.borrow().gui.window(tracker.bar_hwnd).is_some_and(user::rtl::mirrored);
            let rtl = tracker.rtl;
            open_popup(
                ctx,
                memory,
                tracker,
                item.submenu,
                // (At the item's bottom: Windows opens the popup of an
                // item at 8 31 40 50 at 8,50, and of one in a third
                // row at 8 69 74 88 at 8,88; #923, run 50468784227.)
                &|(width, _)| (bar_popup_left(rtl, *rect, width), rect.bottom),
                index,
                Some(*rect),
            );
            tracker.dropped = true;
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
    close_to(ctx, memory, tracker, level + 1);
    let (menu, left) = {
        let popup = &mut tracker.stack[level];
        (popup.menu, core::mem::replace(&mut popup.hot, index))
    };
    redraw_popup(ctx, memory, tracker.owner, &tracker.stack[level], Some([left, index]));
    if closed(ctx) {
        return;
    }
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
            let rtl = tracker.rtl;
            open_popup(
                ctx,
                memory,
                tracker,
                item.submenu,
                &|(sub, _)| (submenu_left(rtl, origin.0, width, sub), origin.1 + row.top - 3),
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
pub(super) fn mnemonic_position(items: &[MenuItem], key: u16) -> Option<i32> {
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
pub(super) enum KeyChoice {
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
pub(super) fn menuchar_choice(answer: u32, count: usize) -> KeyChoice {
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
/// code page to an ANSI one; the menu's flags, MF_POPUP, 0 for a menu bar
/// or MF_SYSMENU for the window menu's place in a window without one
/// ([`ring_menu`]), in the high word), as Windows asks (Wine's
/// MENU_FindItemByKey; #2286, altmenu2286.c).
pub(super) fn item_by_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &Tracker, menu: u32, key: u16) -> KeyChoice {
    if let Some(index) = mnemonic_index(ctx, menu, key) {
        return KeyChoice::Item(index, true);
    }
    if !tracker.notify {
        return KeyChoice::Nothing;
    }
    let count = ctx.shared.borrow().gui.menus.get(&menu).map_or(0, |m| m.items.len());
    let flags = match menu {
        menu if menu == tracker.bar_menu => 0,
        _ if tracker.bar_hwnd != 0 && tracker.bar_menu == 0 && tracker.stack.is_empty() => MF_SYSMENU,
        // (The window menu itself, open: "over A dfE".)
        menu if is_sys_popup(tracker, menu) => MF_SYSMENU | MF_POPUP,
        _ => MF_POPUP,
    };
    let answer = send(ctx, memory, tracker.owner, WM_MENUCHAR, u32::from(key) | (flags << 16), menu);
    menuchar_choice(answer, count)
}

/// The menu a letter is looked for in with no popup open: the bar, or in a
/// window without one the menu that stands for its window menu's place
/// ([`sys_place`]: one item without a mnemonic, so the owner is asked).
fn ring_menu(ctx: &ApiContext, tracker: &Tracker) -> u32 {
    if tracker.bar_menu != 0 || tracker.sys_menu == 0 {
        return tracker.bar_menu;
    }
    sys_place(ctx, tracker.bar_hwnd, tracker.sys_menu, tracker.bar_hot == SYS_HOT)
}

/// The one character `vk` types in the program's layout with the keys held
/// now; None for none (an arrow, a dead key).
fn layout_character(ctx: &ApiContext, vk: u32) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let hkl = match shared.gui.keyboard_layout {
        0 => crate::win32::kbdlayout::current(),
        hkl => hkl,
    };
    let scan = crate::win32::xp_user::scan_of(vk) & 0xFF;
    let (units, typed) = crate::win32::kbdapi::translate(hkl, vk, scan, &shared.gui.keys, &mut 0);
    units.first().filter(|_| typed == 1).map(|&unit| u32::from(unit))
}

/// What the owner of a bar's loop hears before its other windows'
/// activation or its program's loss of the foreground, both of which its
/// thread's message loop carries out once the menu loop is over: a click
/// on another program's window or on the taskbar, Alt+Tab. WM_CANCELMODE,
/// which DefWindowProc ends the loop for; one that keeps it from
/// DefWindowProc loses the loop all the same, so the window is not left
/// taking no keys (#2286). Whether there was one of these to give way to.
fn foreground_leaves(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &Tracker) -> bool {
    let thread = memory.current_thread();
    if tracker.bar_hwnd == 0 || !user::activation_change_waits_for(&ctx.shared.borrow().gui, thread) {
        return false;
    }
    send(ctx, memory, tracker.owner, user::WM_CANCELMODE, 0, 0);
    true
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

/// What carrying out an item by Enter or its letter comes to.
enum Executed {
    /// It has a submenu to open.
    Opens,
    /// Its command, 0 among them.
    Chosen(u32),
    /// It is disabled: the menu ends with nothing chosen.
    Ends,
}

/// Item `index` of `menu` carried out. (#2720, popid2720.c, run
/// 52464505930: a disabled command's letter closes the popup, or the bar's
/// loop, without selecting it, and Enter on one in the bar does too.)
fn executed(ctx: &ApiContext, menu: u32, index: i32) -> Executed {
    let popup = ctx.shared.borrow().gui.menus.get(&menu).and_then(|m| m.items.get(index.max(0) as usize)).is_none_or(|i| i.flags & MF_POPUP != 0);
    match selectable(ctx, menu, index) {
        _ if popup => Executed::Opens,
        Some(item) => Executed::Chosen(item.id),
        None => Executed::Ends,
    }
}

/// Run the modal menu loop. Returns the chosen command id (0 is one, as on
/// Windows: "null" of popid2720.c, #2720), if one was, and whether it was
/// chosen in the system menu.
fn run_loop(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &mut Tracker,
    button_down: bool,
) -> (Option<u32>, bool) {
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.menu_tracking = true;
        shared.gui.menu_end = false;
    }
    // (A program its parent lent the script to takes it up here, #142.)
    let _ = user::interactive(ctx, memory);
    // (`menu_loop` tells the desktop when every click is this program's.)
    let result = menu_loop(ctx, memory, tracker, button_down);
    ctx.shared.borrow().gui.shown.set_in_menu(false);
    // (Its owner destroyed meanwhile: nothing chosen, #1651.)
    let result = if closed(ctx) { (None, false) } else { result };
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.menu_tracking = false;
    shared.gui.menu_end = false;
    shared.gui.open_menus.clear();
    shared.gui.menu_loop = None;
    result
}

/// WM_ENTERIDLE(MSGF_MENU) to the menu's owner, with the last popup's
/// window (0 with none open): the menu loop has nothing to do. Windows
/// sends it each time its loop goes idle after taking something, so
/// after each input event it took with no more waiting (#844: 13 times
/// for six keys pressed and let go, run 50324295889; `next_event`).
fn enter_idle(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &Tracker) {
    // (With no popup open, the bar's item alone selected: 0, as on
    // Windows, #1664, run 51338294033: "WM_ENTERIDLE 2 0" after F10.)
    let window = tracker.stack.last().map_or(0, |popup| popup.hwnd);
    send(ctx, memory, tracker.owner, user::WM_ENTERIDLE, crate::win32::inputhook::MSGF_MENU, window);
}

/// EndMenu was called (from WM_ENTERIDLE, a timer, a hook): the loop
/// ends, choosing nothing; so too once DestroyWindow of its owner ended
/// it (#1651).
pub(super) fn ended(ctx: &ApiContext) -> bool {
    core::mem::take(&mut ctx.shared.borrow_mut().gui.menu_end) || closed(ctx)
}

/// One round of the menu loop's wait, as on Windows (#1664, ncmouse1600.c
/// round r1664, run 51337067752, for a popup tracked, the bar and the
/// system menu alike): what other threads sent is carried out; a message
/// posted to the thread or one of its windows goes to the message filter
/// hooks (MSGF_MENU) and to its window; a key posted to one of its
/// windows is the loop's input as a typed one is (the hooks first); then
/// the input; with none, a window to paint, then a timer due (its
/// TIMERPROC called); with nothing at all WM_ENTERIDLE, if one is due
/// (`idle_due`: once the menu is up, and after each input event or
/// posted message taken or anything a hook took, not after a paint, a
/// timer or a sent message; run 51338294033 for the hooks),
/// else the wait. None: something was done, look again; Some(None): the
/// loop is to end (no host and no more script); else the input taken,
/// past the hooks.
fn next_event(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &Tracker, idle_due: &mut bool) -> Option<Option<RawInput>> {
    use crate::win32::inputhook::{filter_message, filter_raw, MSGF_MENU};
    // (A message a hook took is followed by WM_ENTERIDLE as a posted one
    // is, a paint or a timer dispatched is not: run 51338294033.)
    let rearm = |handed: user::HandedOut, idle_due: &mut bool| {
        if matches!(handed, user::HandedOut::Posted | user::HandedOut::Filtered) {
            *idle_due = true;
        }
    };
    if let Some(handed) = user::hand_out_posted(ctx, memory, MSGF_MENU) {
        rearm(handed, idle_due);
        return None;
    }
    if let Some(key) = user::take_posted_key(ctx, memory.current_thread()) {
        *idle_due = true;
        if filter_message(ctx, memory, MSGF_MENU, key) {
            return None;
        }
        return Some(Some(RawInput::Key { vk: key.wparam & 0xFF, down: key.message & 1 == 0, ch: None, origin: None, given: None }));
    }
    if let Some(event) = user::take_raw(ctx, memory) {
        *idle_due = true;
        // The thread's message filter hooks first (MSGF_MENU, #802): the
        // mouse's to the owner, which has it captured meanwhile.
        if filter_raw(ctx, memory, MSGF_MENU, tracker.owner, &event) {
            return None;
        }
        return Some(Some(event));
    }
    if let Some(handed) = user::hand_out_generated(ctx, memory, MSGF_MENU) {
        rearm(handed, idle_due);
        return None;
    }
    if core::mem::take(idle_due) {
        enter_idle(ctx, memory, tracker);
        return None;
    }
    if user::wait_raw(ctx, memory, None) {
        return None;
    }
    Some(None)
}

fn menu_loop(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    tracker: &mut Tracker,
    mut button_down: bool,
) -> (Option<u32>, bool) {
    let mut result = None;
    // (WM_ENTERIDLE is due once the menu is up, and again after each
    // input event or posted message taken, #1664.)
    let mut idle_due = true;
    loop {
        // (EndMenu, or the owner destroyed meanwhile: the loop ends,
        // nothing chosen, #1639.)
        if memory.stopping() || ended(ctx) || ctx.shared.borrow().gui.window(tracker.owner).is_none() {
            break;
        }
        if foreground_leaves(ctx, memory, tracker) {
            break;
        }
        // While a menu is open (or a button held in the loop) the desktop
        // gives this program every click (`published`). With only the bar
        // or the window menu's place selected nothing is on show to click
        // away: a click on another window or the taskbar is theirs, as on
        // Windows, and their activation ends the loop (#2286).
        ctx.shared.borrow().gui.shown.set_in_menu(button_down || !tracker.stack.is_empty());
        let Some(event) = next_event(ctx, memory, tracker, &mut idle_due) else {
            continue;
        };
        let Some(event) = event else {
            break;
        };
        if std::env::var_os("OTW_TRACE_MSG").is_some() {
            eprintln!("[menu] event {event:?}");
        }
        match event {
            RawInput::Move { .. } | RawInput::Button { .. } => tracker.mouse = true,
            RawInput::Key { .. } => tracker.mouse = false,
            _ => {}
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
                // (The caption's icon pressed again as a double-click
                // while its system menu is up: the loop ends and
                // SC_CLOSE is posted, lParam 0, ncmouse1600.c, #1600.)
                if tracker.bar_hot == SYS_HOT && icon_double_click(ctx, tracker.owner, x, y) {
                    user::post(ctx, tracker.owner, user::WM_SYSCOMMAND, user::SC_CLOSE, 0);
                    break;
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
                // (Off the menu: it ends, and the press goes on to where
                // it was, as on Windows: the client area hears
                // WM_LBUTTONDOWN, a caption WM_NCLBUTTONDOWN and its
                // WM_SYSCOMMAND, #1615, run 51315190811.)
                let mut shared = ctx.shared.borrow_mut();
                if shared.gui.input.is_empty() {
                    shared.gui.input_since = Some(std::time::Instant::now());
                }
                shared.gui.input.push_front(event);
                break;
            }
            RawInput::Button {
                x, y, button, down: false,
            } => {
                let held = core::mem::replace(&mut button_down, false);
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
                // (A command of the bar's own, a maximized MDI child's
                // button among them: let go on it, it is chosen, #1556.)
                if chosen.is_none() && tracker.stack.is_empty() && tracker.bar_hwnd != 0 && tracker.bar_hot >= 0 {
                    let on_it = bar_rects(&ctx.shared.borrow(), tracker.bar_hwnd).get(tracker.bar_hot as usize).is_some_and(|r| r.contains(x, y));
                    if let Some(item) = selectable(ctx, tracker.bar_menu, tracker.bar_hot).filter(|item| on_it && item.submenu == 0 && item.flags & MF_POPUP == 0) {
                        chosen = Some(item.id);
                    }
                }
                if chosen.is_some() {
                    result = chosen;
                    break;
                }
                // (The bar's loop followed a held button and it is let go
                // off the menu, the bar and the caption's icon: it ends,
                // choosing nothing, the release taken; #1617, run
                // 51315190811: SC_MOUSEMENU at a bar item sent from
                // WM_LBUTTONDOWN in the client area, let go there.)
                let in_popup = (0..tracker.stack.len()).any(|level| popup_hit(tracker, level, x, y).is_some());
                if held && button == 0 && tracker.bar_hwnd != 0 && !in_popup && !on_bar(ctx, tracker.bar_hwnd, x, y) {
                    break;
                }
            }
            RawInput::Key { vk, down: true, ch, given, .. } => {
                let depth = tracker.stack.len();
                // (A key a program typed names no character: the layout's.)
                let ch = ch.or_else(|| given.and_then(|_| layout_character(ctx, vk)));
                match vk {
                    0x1B => {
                        if depth > 1 {
                            close_to(ctx, memory, tracker, depth - 1);
                            // (The item it came from is the one selected
                            // again, as on Windows.)
                            let parent = &tracker.stack[depth - 2];
                            let (menu, hot) = (parent.menu, parent.hot);
                            menu_select(ctx, memory, tracker, menu, hot);
                        } else if depth == 1 && tracker.bar_hwnd != 0 {
                            close_bar_popup(ctx, memory, tracker);
                            tracker.dropped = false;
                        } else {
                            // (A tracked popup's own: closed at the end,
                            // after the capture goes, #1615.)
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
                            close_to(ctx, memory, tracker, depth - 1);
                            let parent = &tracker.stack[depth - 2];
                            let (menu, hot) = (parent.menu, parent.hot);
                            menu_select(ctx, memory, tracker, menu, hot);
                        } else if tracker.bar_hwnd != 0 {
                            let count = ring_count(ctx, tracker);
                            let sys = tracker.sys_menu != 0;
                            // (At an end of the ring the owner is asked
                            // first where the keys go on, #1556.)
                            let edge = ring_edge(tracker, count, vk == 0x27);
                            if let Some((menu, hwnd)) = edge.and_then(|menu_in| next_menu(ctx, memory, tracker, vk, menu_in)) {
                                switch_owner(ctx, memory, tracker, menu, hwnd, vk == 0x27, depth > 0);
                            } else if count > 0 {
                                // (The window menu's place alone, no bar:
                                // the arrow keys leave it as it is, open or
                                // not, #2286, altmenu2286.c, "over A l",
                                // "over A dl".)
                                let next = ring_step(count, sys, tracker.bar_hot, if vk == 0x25 { -1 } else { 1 });
                                let reopen = depth > 0 || tracker.dropped;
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
                                // (A command of the bar's own: chosen, a
                                // disabled one ends it, popid2720.c, "fre",
                                // "Clew", "grayed frew".)
                                if index != SYS_HOT {
                                    match executed(ctx, tracker.bar_menu, index) {
                                        Executed::Opens => {}
                                        Executed::Chosen(id) => {
                                            result = Some(id);
                                            break;
                                        }
                                        Executed::Ends => break,
                                    }
                                }
                                open_bar_item(ctx, memory, tracker, index);
                                // ("over A eE".)
                                if index == SYS_HOT {
                                    select_first(ctx, memory, tracker);
                                }
                            }
                        } else {
                            let popup = &tracker.stack[depth - 1];
                            if let Some(item) = selectable(ctx, popup.menu, popup.hot) {
                                if item.flags & MF_POPUP == 0 {
                                    result = Some(item.id);
                                    break;
                                }
                                enter_submenu(ctx, memory, tracker);
                            }
                        }
                    }
                    // Space with nothing open: the window menu, from the bar
                    // too (#2286, altmenu2286.c, "over A sE", "bar A sE").
                    0x20 if depth == 0 && tracker.sys_menu != 0 => {
                        open_sys_item(ctx, memory, tracker);
                        select_first(ctx, memory, tracker);
                    }
                    // Tab ends the loop ("over A t"); in an open menu it is
                    // a letter the owner is asked about ("over A dtE").
                    0x09 if depth == 0 && tracker.bar_hwnd != 0 => break,
                    _ => {
                        let ch = if vk == 0x09 && tracker.bar_hwnd != 0 { Some(9) } else { ch };
                        if let Some(ch) = ch.and_then(|c| u16::try_from(c).ok()).filter(|&c| c >= 0x20 || c == 9) {
                            let menu = if depth == 0 { ring_menu(ctx, tracker) } else { tracker.stack[depth - 1].menu };
                            match item_by_key(ctx, memory, tracker, menu, ch) {
                                // (The one item of a window without a bar:
                                // the window menu.)
                                KeyChoice::Item(_, execute) if depth == 0 && tracker.bar_menu == 0 => {
                                    if execute {
                                        open_sys_item(ctx, memory, tracker);
                                        select_first(ctx, memory, tracker);
                                    }
                                }
                                KeyChoice::Item(index, _) if depth == 0 => {
                                    // (popid2720.c, "frb", "Clbw".)
                                    let done = executed(ctx, tracker.bar_menu, index);
                                    if matches!(done, Executed::Ends) {
                                        break;
                                    }
                                    open_bar_item(ctx, memory, tracker, index);
                                    if let Executed::Chosen(id) = done {
                                        result = Some(id);
                                        break;
                                    }
                                    if !tracker.stack.is_empty() {
                                        let menu = tracker.stack[0].menu;
                                        let hot = step_hot(ctx, menu, -1, 1);
                                        set_popup_hot_as(ctx, memory, tracker, 0, hot, false);
                                    }
                                }
                                KeyChoice::Item(index, execute) => {
                                    let done = if execute { executed(ctx, menu, index) } else { Executed::Opens };
                                    if matches!(done, Executed::Ends) {
                                        break;
                                    }
                                    set_popup_hot(ctx, memory, tracker, depth - 1, index);
                                    if let Executed::Chosen(id) = done {
                                        result = Some(id);
                                        break;
                                    }
                                }
                                KeyChoice::Close => break,
                                // (No menu's letter with nothing open, and
                                // the owner names no item: the loop ends,
                                // "over A f", "bar A f".)
                                KeyChoice::Nothing if depth == 0 => break,
                                KeyChoice::Nothing => {}
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let chose_sys = result.is_some() && tracker.bar_hot == SYS_HOT;
    loop_end(ctx, memory, tracker);
    (result, chose_sys)
}

/// The popups closed, the capture let go, the closing WM_MENUSELECT and
/// WM_EXITMENULOOP. (WM_MENUSELECT's end also with TPM_NONOTIFY;
/// WM_EXITMENULOOP's wParam 1 for TrackPopupMenu's, #1615, run
/// 51314453484.)
fn loop_end(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker) {
    // (Ended inside DestroyWindow of its owner already: nothing more,
    // #1651. From here on a DestroyWindow ends it no more.)
    if closed(ctx) {
        close_silently(ctx, tracker);
        return;
    }
    ctx.shared.borrow_mut().gui.menu_loop = None;
    close_all(ctx, memory, tracker);
    set_bar_hot(ctx, tracker, -1);
    select_sent(ctx, memory, tracker.owner, 0xFFFF_0000, 0);
    if tracker.notify {
        send(ctx, memory, tracker.owner, WM_EXITMENULOOP, u32::from(tracker.bar_hwnd == 0), 0);
    }
}

/// WM_MENUSELECT to the menu's owner from its loop, past the thread's
/// message filter hooks first (MSGF_MENU): one that takes it (answers
/// nonzero) keeps it from the owner, as on Windows (#1664, ncmouse1600.c
/// round r1664, run 51338294033: a selection by Up and the loop's closing
/// one, each shown to the hook and not sent once it took it).
fn select_sent(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, wparam: u32, lparam: u32) {
    let message = crate::win32::GuestMessage { hwnd: owner, message: WM_MENUSELECT, wparam, lparam };
    if crate::win32::inputhook::filter_message(ctx, memory, crate::win32::inputhook::MSGF_MENU, message) {
        return;
    }
    send(ctx, memory, owner, WM_MENUSELECT, wparam, lparam);
}

/// The loop's end: every popup closed and the owner's capture let go.
/// A bar's popups all close first; TrackPopupMenu's own popup only after
/// the capture went, its submenus before (#1615, Windows: "UNINIT
/// ctxsub, CAPTURECHANGED, UNINIT ctx", run 51314453484).
fn close_all(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker) {
    close_to(ctx, memory, tracker, usize::from(tracker.bar_hwnd == 0));
    let_capture_go(ctx, memory, tracker.owner);
    close_to(ctx, memory, tracker, 0);
}

/// Whether a press at `x`, `y` (screen) is on `hwnd`'s caption icon and
/// makes a double-click with the press that opened its system menu (the
/// rule the input's WM_NCLBUTTONDBLCLK follows: the same window, within
/// 4 pixels and 500 ms).
fn icon_double_click(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> bool {
    let shared = ctx.shared.borrow();
    let Some(window) = shared.gui.window(hwnd).filter(|w| has_sys_menu(w)) else { return false };
    let (wx, wy) = user::window_screen_origin(&shared.gui, hwnd);
    let on_icon = sys_icon_rect(window).offset(wx, wy).contains(x, y);
    let (last, message, lx, ly, time) = shared.gui.last_click;
    on_icon && last == hwnd && message == user::WM_NCLBUTTONDOWN && (x - lx).abs() <= 4 && (y - ly).abs() <= 4 && shared.ticks().saturating_sub(time) <= 500
}

/// Whether a screen point is on `hwnd`'s menu bar or caption icon.
fn on_bar(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> bool {
    let shared = ctx.shared.borrow();
    let (wx, wy) = user::window_screen_origin(&shared.gui, hwnd);
    shared.gui.window(hwnd).is_some_and(|w| matches!(user::nc_hit_test(w, x - wx, y - wy), user::HTMENU | user::HTSYSMENU))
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
        mouse: true,
        dropped: false,
    };
    begin_loop(ctx, &tracker);
    open_bar_item(ctx, memory, &mut tracker, index as i32);
    let (command, chose_sys) = run_loop(ctx, memory, &mut tracker, true);
    post_command(ctx, &tracker, command, chose_sys);
}

/// Keyboard activation of the menu bar (Alt, F10 or Alt+letter).
pub fn key_menu(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, ch: u32) {
    key_menu_from(ctx, memory, hwnd, KeyStart::Char(ch));
}

/// Where the keyboard's menu loop starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStart {
    /// Alt+letter's character (0: the bar alone, Alt or F10).
    Char(u32),
    /// The bar's item, opened with its first item selected (Alt+- of a
    /// maximized MDI child: its system menu in the frame's bar, #1556).
    Item(i32),
    /// The window's system menu opened in its bar's ring, or alone for a
    /// window without a bar (Alt+Space of an MDI frame, Alt+- of an MDI
    /// child, #1556), so that WM_NEXTMENU leads on from it.
    System,
}

/// The keyboard's menu loop of `hwnd`, started at `start`.
pub fn key_menu_from(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, start: KeyStart) {
    menu_loop_from(ctx, memory, hwnd, start, false);
}

/// DefWindowProc's SC_MOUSEMENU | HTSYSMENU (a press on the caption's
/// icon, #1600): the window's system menu opened in its bar's ring (the
/// window told WM_ENTERMENULOOP, WM_INITMENU of its bar, then the system
/// menu's WM_INITMENUPOPUP), tracked by the mouse with no item selected,
/// as on Windows (ncmouse1600.c, run 51300657435).
pub fn mouse_system_menu(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    menu_loop_from(ctx, memory, hwnd, KeyStart::System, true);
}

/// DefWindowProc's SC_MOUSEMENU, whatever its low bits (F090, F093,
/// F095), as Windows answers it (#1617, ncmouse1600.c round r1615, run
/// 51315190811). With the left button up: WM_ENTERMENULOOP,
/// WM_EXITMENULOOP, the closing WM_MENUSELECT and WM_EXITMENULOOP again,
/// nothing opened, wherever the pointer is. With it held: lParam's point
/// (not the pointer's) on a bar item tracks the bar from it; on the
/// caption's icon the system menu; elsewhere (lParam 0 among them) the
/// loop begins and ends at once with nothing open (WM_ENTERMENULOOP,
/// WM_INITMENU of the bar, WM_CAPTURECHANGED, WM_MENUSELECT's end,
/// WM_EXITMENULOOP), leaving the release to the window.
pub fn mouse_menu(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, lparam: u32) {
    let held = crate::win32::keystate::button_held(&ctx.shared.borrow().gui, 0x01);
    if !held {
        send(ctx, memory, hwnd, WM_ENTERMENULOOP, 0, 0);
        send(ctx, memory, hwnd, WM_EXITMENULOOP, 0, 0);
        // (Past the thread's message filter hooks first, MSGF_MENU,
        // #1696, ncmouse1600.c round r1696, run 51351884421.)
        select_sent(ctx, memory, hwnd, 0xFFFF_0000, 0);
        send(ctx, memory, hwnd, WM_EXITMENULOOP, 0, 0);
        return;
    }
    let (x, y) = (lparam as u16 as i16 as i32, (lparam >> 16) as u16 as i16 as i32);
    let part = if lparam == 0 {
        user::HTNOWHERE
    } else {
        let shared = ctx.shared.borrow();
        let (wx, wy) = user::window_screen_origin(&shared.gui, hwnd);
        shared.gui.window(hwnd).map_or(user::HTNOWHERE, |w| user::nc_hit_test(w, x - wx, y - wy))
    };
    let on_item = part == user::HTMENU && bar_rects(&ctx.shared.borrow(), hwnd).iter().any(|r| r.contains(x, y));
    if on_item {
        return track_menu_bar(ctx, memory, hwnd, x, y);
    }
    if part == user::HTSYSMENU {
        return mouse_system_menu(ctx, memory, hwnd);
    }
    let menu = ctx.shared.borrow().gui.window(hwnd).filter(|w| has_menu_bar(w)).map_or(0, |w| w.menu);
    // (A window without a bar: the menu holding its system menu, as
    // `menu_loop_from` tells it, #1640.)
    let menu = match (menu, bar_sys_menu(ctx, hwnd)) {
        (0, 0) => 0,
        (0, sys) => sys_place(ctx, hwnd, sys, false),
        (menu, _) => menu,
    };
    send(ctx, memory, hwnd, WM_ENTERMENULOOP, 0, 0);
    send(ctx, memory, hwnd, WM_INITMENU, menu, 0);
    take_capture(ctx, memory, hwnd);
    let_capture_go(ctx, memory, hwnd);
    send(ctx, memory, hwnd, WM_MENUSELECT, 0xFFFF_0000, 0);
    send(ctx, memory, hwnd, WM_EXITMENULOOP, 0, 0);
}

/// The first item of the popup just opened from the bar selected.
fn select_first(ctx: &ApiContext, memory: &mut dyn GuestMemory, tracker: &mut Tracker) {
    if let Some(popup) = tracker.stack.first() {
        let hot = step_hot(ctx, popup.menu, -1, 1);
        set_popup_hot_as(ctx, memory, tracker, 0, hot, false);
    }
}

/// The loop of `hwnd`'s menu bar and window menu, begun at `start`. A
/// window without a menu bar (or with one without an item) has one all the
/// same as long as it has WS_SYSMENU, a caption or not: its window menu's
/// place is the one item, selected and not opened by Alt or F10; a letter
/// is asked about (WM_MENUCHAR) and the loop over at once unless the owner
/// names the item. Without WS_SYSMENU there is none (nothing sent), for
/// Alt+Space neither. Measured on Windows Server 2025 and 2022 (#2286,
/// altkeys2233.c and altmenu2286.c, the runs in their notes).
fn menu_loop_from(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, start: KeyStart, mouse: bool) {
    let menu = {
        let shared = ctx.shared.borrow();
        let menu = shared.gui.window(hwnd).filter(|w| has_menu_bar(w)).map_or(0, |w| w.menu);
        if shared.gui.menus.get(&menu).is_some_and(|m| m.items.is_empty()) { 0 } else { menu }
    };
    let sys_menu = if menu == 0 || start == KeyStart::System {
        let has = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & user::WS_SYSMENU != 0);
        if has { super::sys_menu(ctx, hwnd) } else { 0 }
    } else {
        bar_sys_menu(ctx, hwnd)
    };
    if menu == 0 && sys_menu == 0 {
        return;
    }
    let mut tracker = Tracker {
        owner: hwnd,
        bar_hwnd: hwnd,
        bar_menu: menu,
        bar_hot: -1,
        sys_menu,
        stack: Vec::new(),
        notify: true,
        rtl: false,
        mouse,
        dropped: false,
    };
    begin_loop(ctx, &tracker);
    send(ctx, memory, hwnd, WM_ENTERMENULOOP, 0, 0);
    // (A window without a bar is told the menu of its own that holds
    // its system menu, #1640, run 51320944469.)
    let init = if menu != 0 { menu } else { sys_place(ctx, hwnd, sys_menu, false) };
    send(ctx, memory, hwnd, WM_INITMENU, init, 0);
    take_capture(ctx, memory, hwnd);
    // The first item of the ring: the bar's, or the window menu's place.
    let first = if menu == 0 { SYS_HOT } else { 0 };
    // (The item, and whether it opens.)
    let (index, open) = match start {
        // The character of Alt+letter: UTF-16 from a Unicode window's
        // WM_SYSCHAR, the code page's from an ANSI one's. The owner is
        // asked inside the loop; no item, and it ends (altmenu2286.c,
        // "over F", "bar F").
        KeyStart::Char(ch) if ch != 0 => {
            let key = crate::win32::unicode::char_unit(ch);
            let asked = ring_menu(ctx, &tracker);
            match item_by_key(ctx, memory, &tracker, asked, key) {
                KeyChoice::Item(_, execute) if menu == 0 => (first, execute),
                KeyChoice::Item(index, _) => (index, true),
                _ => return loop_end(ctx, memory, &mut tracker),
            }
        }
        // (The bar alone: its first item selected and no popup; the
        // owner is told, #864.)
        KeyStart::Char(_) => (first, false),
        KeyStart::Item(index) => (index, true),
        KeyStart::System => (SYS_HOT, true),
    };
    if open {
        // (Alt+letter of a command of the bar's own chooses it, with no
        // loop run; a disabled one's ends it untold: popid2720.c, "bar
        // number 10 B", "A", "grayed Bw", #2720.)
        let done = if matches!(start, KeyStart::Char(_)) && index != SYS_HOT { executed(ctx, menu, index) } else { Executed::Opens };
        if matches!(done, Executed::Ends) {
            return loop_end(ctx, memory, &mut tracker);
        }
        open_bar_item(ctx, memory, &mut tracker, index);
        if let Executed::Chosen(id) = done {
            // (Its owner destroyed as it was told: nothing chosen, #1651.)
            let command = (!closed(ctx)).then_some(id);
            loop_end(ctx, memory, &mut tracker);
            return post_command(ctx, &tracker, command, false);
        }
        if !tracker.stack.is_empty() && !mouse {
            let menu = tracker.stack[0].menu;
            let hot = step_hot(ctx, menu, -1, 1);
            set_popup_hot(ctx, memory, &mut tracker, 0, hot);
        }
    } else {
        select_bar_item(ctx, memory, &mut tracker, index);
    }
    let (command, chose_sys) = run_loop(ctx, memory, &mut tracker, mouse);
    post_command(ctx, &tracker, command, chose_sys);
}

/// The command chosen, posted to the window the menu is the owner's of
/// when it ended: WM_SYSCOMMAND for an id of SC_SIZE and on, but
/// WM_COMMAND for one in an MDI frame's bar that is not its own system
/// menu's (a maximized child's menu and buttons: DefFrameProc hands them
/// to the child, #1556, mdi1057 round c).
fn post_command(ctx: &ApiContext, tracker: &Tracker, command: Option<u32>, chose_sys: bool) {
    let Some(command) = command else { return };
    let merged = user::mdi::merged_child(&ctx.shared.borrow(), tracker.owner).is_some();
    let message = if command >= 0xF000 && !(merged && !chose_sys) { user::WM_SYSCOMMAND } else { WM_COMMAND };
    user::post(ctx, tracker.owner, message, command, 0);
}

/// Where `TrackPopupMenu` puts a menu of `size` asked for at (x, y), the
/// work area `work` on a screen `sw` x `sh`: aligned to the point as
/// `flags` say (TPM_CENTERALIGN, TPM_RIGHTALIGN; TPM_VCENTERALIGN,
/// TPM_BOTTOMALIGN), and kept inside the work area when the point is in
/// it, else inside the screen; one that would run past the bottom opens
/// upward from the point, one past an edge is moved in. As Windows Server
/// 2022 and 2025 (scripts/windows-oracle/spi1590.c round `wa`, run
/// 51343604689, #1540): with the work area 0 0 1024 500 a menu 182 high
/// asked for at y 400 opens upward, at 560 (below the work area)
/// downward, at 640 upward again; asked for at x 824 with the work
/// area's right edge at 924 it is moved left to 804. (A point on OTW's
/// taskbar keeps the menu above it, #556: a notification-area icon's
/// menu; the taskbar is drawn over programs' windows.)
pub(super) fn place_tracked(x: i32, y: i32, (width, height): (i32, i32), (work, (sw, sh)): (Rect, (i32, i32)), flags: u32) -> (i32, i32) {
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
    let area = if work.contains(x, y) {
        work
    } else if y >= sh - user::taskbar_height() {
        Rect::new(0, 0, sw, sh - user::taskbar_height())
    } else {
        Rect::new(0, 0, sw, sh)
    };
    let py = if py + height > area.bottom && y - height >= area.top { y - height } else { py };
    let px = px.min(area.right - width).max(area.left);
    let py = py.min(area.bottom - height).max(area.top);
    (px, py)
}

/// TrackPopupMenu's TPM_LAYOUTRTL: the popup mirrored.
pub(super) const TPM_LAYOUTRTL: u32 = 0x8000;

/// TrackPopupMenu's flags as a mirrored (WS_EX_LAYOUTRTL) owner turns
/// them: TPM_LEFTALIGN and TPM_RIGHTALIGN change places, so the default
/// puts the popup's *right* edge at the point. As Windows Server 2022
/// and 2025 (#821, run 50310332519 of the MIRROR guest): a 164 wide menu
/// tracked at x 300 is at 136..300 for a mirrored owner, at 300..464
/// with TPM_RIGHTALIGN, and at 300..464 for an unmirrored owner, with
/// TPM_LAYOUTRTL too (which mirrors the popup, not its place).
pub(super) fn tracked_align(flags: u32, owner_mirrored: bool) -> u32 {
    match flags & 0xC {
        0 if owner_mirrored => flags | 0x8,
        8 if owner_mirrored => flags & !0xC,
        _ => flags,
    }
}

pub(super) fn track_popup(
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
        // (The owner's window menu tracked alone, as Alt+Space does:
        // its WM_MENUSELECTs say MF_SYSMENU.)
        sys_menu: if is_sys_menu(ctx, owner, menu) { menu } else { 0 },
        stack: Vec::new(),
        notify,
        rtl: owner_mirrored || flags & TPM_LAYOUTRTL != 0,
        mouse: false,
        dropped: false,
    };
    begin_loop(ctx, &tracker);
    if notify {
        send(ctx, memory, owner, WM_ENTERMENULOOP, 1, 0);
        send(ctx, memory, owner, WM_INITMENU, menu, 0);
    }
    take_capture(ctx, memory, owner);
    let screen = (user::work_area(&ctx.shared.borrow().gui), ctx.shared.borrow().gui.screen);
    open_popup(ctx, memory, &mut tracker, menu, &|size| place_tracked(x, y, size, screen, tracked_align(flags, owner_mirrored)), 0, None);
    // (Its owner destroyed in WM_INITMENUPOPUP: the loop ended inside
    // DestroyWindow with no popup to tell of, and 0 whatever the flags;
    // #1651, ncmouse1600.c round r1651, run 51331086673.)
    if closed(ctx) {
        ctx.shared.borrow_mut().gui.menu_loop = None;
        ctx.shared.borrow_mut().last_error = 0;
        return 0;
    }
    // (A menu still empty after WM_INITMENUPOPUP: no loop; the capture
    // goes, WM_EXITMENULOOP, then WM_UNINITMENUPOPUP, no closing
    // WM_MENUSELECT, and 0 whatever the flags; #1639, ncmouse1600.c
    // round r1639, run 51320944469.)
    if ctx.shared.borrow().gui.menus.get(&menu).is_none_or(|m| m.items.is_empty()) {
        ctx.shared.borrow_mut().gui.menu_loop = None;
        let_capture_go(ctx, memory, owner);
        if notify {
            send(ctx, memory, owner, WM_EXITMENULOOP, 1, 0);
        }
        close_to(ctx, memory, &mut tracker, 0);
        return 0;
    }
    let right_drag = crate::win32::keystate::button_held(&ctx.shared.borrow().gui, 0x02);
    let (command, _) = run_loop(ctx, memory, &mut tracker, right_drag);
    tracked_result(ctx, owner, flags, command)
}

/// What TrackPopupMenu answers once its loop ran: with TPM_RETURNCMD the
/// command chosen or 0; without it 1 however the menu ended (an item
/// chosen, whose WM_COMMAND is posted, TPM_NONOTIFY too; Escape, a click
/// elsewhere or on the bar, a grayed item, EndMenu, the owner destroyed
/// meanwhile), the last error 0 either way. As Windows Server 2025 and
/// 2022 (#1639, ncmouse1600.c rounds r1615 and r1639, runs 51315190811
/// and 51320944469).
fn tracked_result(ctx: &ApiContext, owner: u32, flags: u32, command: Option<u32>) -> u32 {
    ctx.shared.borrow_mut().last_error = 0;
    if flags & 0x100 != 0 {
        return command.unwrap_or(0);
    }
    if let Some(command) = command {
        user::post(ctx, owner, WM_COMMAND, command, 0);
    }
    1
}
