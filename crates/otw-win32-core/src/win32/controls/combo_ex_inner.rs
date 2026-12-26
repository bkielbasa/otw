//! The ComboBox a ComboBoxEx32 holds (#2343), as measured on Windows
//! Server 2025 and 2022 (`scripts/windows-oracle/filedlg2345.c`, group
//! cbex, kept in `testdata/cbex2345-windows.txt`):
//!
//! * A ComboBoxEx32 has one child, a `ComboBox` with its id, covering it
//!   (0,0, its whole size): CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED |
//!   CBS_NOINTEGRALHEIGHT (style 56000413) whatever the ComboBoxEx32's
//!   own kind. CBEM_GETCOMBOCONTROL answers it, and so does
//!   `GetDlgItem(comboex, id)`.
//! * A CBS_DROPDOWN one's Edit is that ComboBox's child, with the id too
//!   (style 54000000, 54000080 with CBS_AUTOHSCROLL): at 3,5, 22 less
//!   wide than the control, as high as the field the font gives less 2
//!   (14 in MS Shell Dlg 8), its bottom at the field's (3 and the field's
//!   height).
//! * The ids are the one the control was made with: SetWindowLong(GWL_ID)
//!   of the ComboBoxEx32 later changes neither.
//! * The field is as high as the font's cell and two pixels, 16 at
//!   least: 16 in MS Shell Dlg 8 (a control 22 high), 18 in the System
//!   font (24).
//!
//! In OTW the ComboBoxEx32's window is the combo box that works (its
//! list, its field, its painting); the ComboBox inside is there for the
//! program: it lets the pointer through to the control under it, paints
//! nothing, and passes the combo box's messages (CB_*, the text, the
//! font, keys, its Edit's notifications) on to the control. A CBS_SIMPLE
//! ComboBoxEx32 has none (Windows' holds a CBS_SIMPLE ComboBox with its
//! own list and edit).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN |
/// CBS_NOINTEGRALHEIGHT | CBS_OWNERDRAWFIXED | CBS_DROPDOWNLIST.
pub(super) const INNER_STYLE: u32 = 0x5600_0413;
/// The Edit's: WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS.
pub(super) const EDIT_STYLE: u32 = 0x5400_0000;
/// The field's least height: room for a small image.
const LEAST_FIELD: i32 = 16;

fn is_ex(w: &crate::win32::GuestWindow) -> bool {
    w.class.eq_ignore_ascii_case("ComboBoxEx32")
}

/// Whether `hwnd` is a ComboBoxEx32 that holds a ComboBox: one with a
/// drop-down.
pub(super) fn holds_combo(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| is_ex(w) && w.style & 3 != super::combo::CBS_SIMPLE)
}

/// The ComboBoxEx32 `hwnd` is the inner ComboBox of (None: `hwnd` is a
/// combo box of its own).
pub(super) fn holder(ctx: &ApiContext, hwnd: u32) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(hwnd)?;
    let parent = shared.gui.window(window.parent)?;
    (window.class.eq_ignore_ascii_case("ComboBox") && is_ex(parent)).then_some(parent.hwnd)
}

/// The ComboBox inside ComboBoxEx32 `ex` (0: none).
pub fn inner_of(ctx: &ApiContext, ex: u32) -> u32 {
    let shared = ctx.shared.borrow();
    if !shared.gui.window(ex).is_some_and(is_ex) {
        return 0;
    }
    shared.gui.windows.iter().find(|w| w.parent == ex && w.class.eq_ignore_ascii_case("ComboBox")).map_or(0, |w| w.hwnd)
}

/// A ComboBoxEx32's field height from its font's `cell`.
pub(super) fn field_height(cell: i32) -> i32 {
    (cell + 2).max(LEAST_FIELD)
}

/// Where a ComboBoxEx32's Edit is in its ComboBox, the control `width`
/// wide, its field `field` high, the font's own field `own` high, its
/// images taking `shift`.
pub(super) fn edit_rect(width: i32, field: i32, own: i32, shift: i32) -> Rect {
    let left = 3 + shift;
    Rect::new(left, 3 + field - (own - 2), (width - 19).max(left), 3 + field)
}

/// Make the ComboBox inside `ex`, with its id: the window made.
pub(super) fn make(ctx: &ApiContext, memory: &mut dyn GuestMemory, ex: u32) -> u32 {
    let Some((id, width, height, wide)) = ctx.shared.borrow().gui.window(ex).map(|w| (w.id, w.width, w.height, w.wide_created)) else {
        return 0;
    };
    let params = CreateParams { class: "ComboBox".into(), style: INNER_STYLE, x: 0, y: 0, width, height, parent: ex, menu: id, wide, ..Default::default() };
    let registered = ctx.shared.borrow().gui.classes.iter().any(|c| c.name.eq_ignore_ascii_case("ComboBox") && c.wndproc != 0);
    if registered {
        return user::create_window(ctx, memory, params);
    }
    // (A test without the window classes: the window alone.)
    let mut shared = ctx.shared.borrow_mut();
    let hwnd = shared.new_hwnd();
    let window = crate::win32::GuestWindow {
        hwnd,
        metrics: crate::win32::user::frame_metrics(&shared.gui),
        thread: shared.gui.window(ex).map_or(0, |w| w.thread),
        class: params.class,
        style: params.style & !WS_VISIBLE,
        visible: true,
        parent: ex,
        id,
        width,
        height,
        wndproc: ctx.builtin_proc("OTW_ComboBoxProc"),
        wide_created: wide,
        ..Default::default()
    };
    shared.gui.windows.push(window);
    hwnd
}

/// The inner ComboBox covers its ComboBoxEx32 again (after that was
/// sized).
pub(super) fn follow(ctx: &ApiContext, memory: &mut dyn GuestMemory, ex: u32) {
    let inner = inner_of(ctx, ex);
    if inner == 0 {
        return;
    }
    let Some((width, height)) = ctx.shared.borrow().gui.window(ex).map(|w| (w.width, w.height)) else {
        return;
    };
    if ctx.shared.borrow().gui.window(inner).is_some_and(|w| (w.width, w.height) != (width, height)) {
        // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
        user::set_window_pos(ctx, memory, inner, 0, 0, 0, width, height, 0x2 | 0x4 | 0x10);
    }
}

/// The inner ComboBox's procedure: `ex` is the combo box.
pub(super) fn inner_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, ex: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match msg {
        // The pointer goes to the control under it (HTTRANSPARENT).
        0x0084 => user::HTTRANSPARENT as u32,
        // WM_ERASEBKGND: the control under it has painted.
        0x0014 => 1,
        // WM_SETFOCUS: the control's (its edit's).
        0x0007 => {
            user::set_focus(ctx, memory, ex);
            0
        }
        // CB_*, WM_ENABLE, WM_SETTEXT, WM_GETTEXT, WM_GETTEXTLENGTH,
        // WM_SETFONT, WM_GETFONT, WM_KEYDOWN, WM_CHAR, and WM_COMMAND
        // from its Edit: the control's.
        0x0140..=0x0163 | 0x000A | 0x000C..=0x000E | 0x0030 | 0x0031 | WM_KEYDOWN | WM_CHAR | 0x0111 => combo_ex_proc(ctx, memory, ex, msg, wparam, lparam),
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
#[path = "combo_ex_inner_tests.rs"]
mod tests;
