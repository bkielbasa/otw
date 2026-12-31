//! Menu hooks registered with the Win32 core (#2821): how `user` and
//! `xp_user` lay out menu bars, draw menu-bar labels, load class menus,
//! and coordinate menu tracking loops without naming `win32::menu`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::OnceLock;

use crate::win32::gfx::{FontFace, Rect, Rgb};
use crate::win32::user::Painter;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt, GuestWindow, MenuItem, SharedState};

/// A menu label laid out to draw: in the menu's face, what that lacks in
/// the fonts linked to it (`ttfont::FaceLine`), with where its mnemonics'
/// underlines go.
pub struct MenuLine {
    pub line: crate::win32::ttfont::FaceLine,
    /// Each underline's x from the label's start, and its width.
    pub underlines: Vec<(i32, i32)>,
    pub width: i32,
}

/// What a menu bar's item is wider than its label: 7 pixels each side
/// (#883).
pub const BAR_ITEM_PAD: i32 = 14;

/// Draw a label laid out into a [`MenuLine`], its top-left at `(x, y)`.
pub fn draw_menu_line(p: &mut Painter<'_>, face: &FontFace, x: i32, y: i32, line: &MenuLine, color: Rgb) {
    p.line_in(face, x, y, &line.line, color);
    for &(at, width) in &line.underlines {
        p.hline(x + at, x + at + width, y + face.ascent + 1, color);
    }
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

/// GetMenuBarInfo's MENUBARINFO written: cbSize, rcBar, hMenu,
/// hwndMenu and the two flags' bits, the handles 8 bytes each (and
/// aligned) in a 64-bit process, at its whole address (#2080).
pub fn write_bar_info(memory: &mut dyn GuestMemory, va: u64, info: &BarInfo) {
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

/// Hooks the menu implementation registers with the Win32 core (#2821).
/// Every method has a safe empty default (`NoMenuHooks`) when no menu
/// leaf is registered.
pub trait MenuHooks: Sync {
    /// Load the menu a window class names, in UTF-16 (or an ordinal).
    fn load_menu(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _instance: u32, _name_va: u32) -> u32 {
        0
    }

    /// Lay a window's menu bar out for its width and keep the rows it
    /// takes beyond the first.
    fn sync_bar_rows(&self, _shared: &mut SharedState, _hwnd: u32) -> bool {
        false
    }

    /// Lay out a menu bar's labels for painting.
    fn bar_lines(&self, _shared: &SharedState, _items: &[MenuItem]) -> Vec<MenuLine> {
        Vec::new()
    }

    /// The menu bar items of `window` in its own coordinates, and the
    /// rows they take.
    fn bar_item_rects(&self, _shared: &SharedState, _window: &GuestWindow) -> (Vec<Rect>, i32) {
        (Vec::new(), 0)
    }

    /// Whether `thread`'s SetCapture and ReleaseCapture do nothing while
    /// a menu bar loop holds capture (#2286).
    fn keeps_capture(&self, _ctx: &ApiContext, _thread: u32) -> bool {
        false
    }

    /// DefWindowProc's WM_CANCELMODE for `hwnd`.
    fn end_for_cancel(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _hwnd: u32) {}

    /// DestroyWindow of `hwnd`, before anything else it does.
    fn end_for_destroy(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _hwnd: u32) {}

    /// Another top-level window (`top`) is about to be activated.
    fn end_for_activation(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _top: u32) {}

    /// Keyboard activation of the menu bar (Alt, F10 or Alt+letter).
    fn key_menu(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, ch: u32) {
        self.key_menu_from(ctx, memory, hwnd, KeyStart::Char(ch));
    }

    /// Keyboard menu loop of `hwnd`, started at `start`.
    fn key_menu_from(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _hwnd: u32, _start: KeyStart) {}

    /// DefWindowProc's SC_MOUSEMENU.
    fn mouse_menu(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _hwnd: u32, _lparam: u32) {}

    /// Show a window's system menu and carry out the chosen command.
    fn track_system_menu(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _hwnd: u32, _at: Option<(i32, i32)>) {}

    /// The window menu of `hwnd`, made if it has none yet.
    fn sys_menu(&self, _ctx: &ApiContext, _hwnd: u32) -> u32 {
        0
    }

    /// Ensure `hwnd`'s system menu exists if it has one (GetMenuBarInfo).
    fn ensure_sys_menu(&self, _ctx: &ApiContext, _hwnd: u32) {}

    /// DrawMenuBar(hwnd).
    fn draw_menu_bar(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _hwnd: u32) {}

    /// GetMenuItemRect(hwnd, menu, item).
    fn item_rect(&self, _shared: &SharedState, _hwnd: u32, _menu: u32, _item: u32) -> Option<Rect> {
        None
    }

    /// MenuItemFromPoint(hwnd, menu, x, y).
    fn item_from_point(&self, _shared: &SharedState, _hwnd: u32, _menu: u32, _x: i32, _y: i32) -> i32 {
        -1
    }

    /// GetMenuBarInfo(hwnd, object, item).
    fn bar_info(&self, _shared: &SharedState, _hwnd: u32, _object: u32, _item: u32) -> Result<BarInfo, u32> {
        Err(0)
    }
}

/// Safe empty fallback when no [`MenuHooks`] implementation is registered.
pub struct NoMenuHooks;

impl MenuHooks for NoMenuHooks {}

static MENU: OnceLock<&'static dyn MenuHooks> = OnceLock::new();

/// Register the system's [`MenuHooks`] implementation, once.
pub fn register_menu(hooks: &'static dyn MenuHooks) {
    let _ = MENU.set(hooks);
}

/// The registered [`MenuHooks`], or [`NoMenuHooks`] when unregistered.
pub fn menu() -> &'static dyn MenuHooks {
    MENU.get().copied().unwrap_or(&NoMenuHooks)
}
