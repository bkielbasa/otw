//! The ComboBox a ComboBoxEx32 holds (#2343, #2362), as measured on
//! Windows Server 2025 and 2022 (`scripts/windows-oracle/filedlg2345.c`,
//! group cbex, kept in `testdata/cbex2345-windows.txt`; `cbex2362.c`,
//! kept in `testdata/cbex2362-windows.txt` and `cbex2362v6-windows.txt`):
//!
//! * A ComboBoxEx32 has one child, a `ComboBox` with its id, covering it
//!   (0,0, its whole size): CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED |
//!   CBS_NOINTEGRALHEIGHT (style 56000413) for a CBS_DROPDOWN and a
//!   CBS_DROPDOWNLIST control alike, CBS_SIMPLE | ... (56000411, with its
//!   own Edit, id 1001, and list) for a CBS_SIMPLE one. That ComboBox is
//!   the combo box that works: its list (style 8111: owner-drawn, no
//!   strings), the drop-down, the pointer, GetComboBoxInfo. The control
//!   itself answers no GetComboBoxInfo.
//! * A CBS_DROPDOWN control's Edit is that ComboBox's child, with the id
//!   too (style 54000000, 54000080 with CBS_AUTOHSCROLL), a plain Edit
//!   the ComboBox knows nothing of (its hwndItem is none): its
//!   notifications come to the ComboBox as WM_COMMAND, where the control
//!   takes them (a subclass of the ComboBox that swallows them stops
//!   that; one of the control does not).
//! * Version 5.82: the Edit at 3,5, 22 less wide than the control, as
//!   high as the field the font gives less 2 (14 in MS Shell Dlg 8), its
//!   bottom at the field's. Version 6: at 4,5 and 24 less wide, as high
//!   as the font's cell (13), centred in the field (4,7 with the field 20
//!   high). Right of the images with an image list (23 and 24), not with
//!   CBES_EX_NOEDITIMAGEINDENT.
//! * The field and the rows are as high as the font's cell and two
//!   pixels, 16 at least (CB_SETITEMHEIGHT -1 and 0 to the ComboBox each
//!   time the font or the images change): 16 in MS Shell Dlg 8 (a
//!   control 22 high), 18 in the System font (24).
//! * The ids are the one the control was made with: SetWindowLong(GWL_ID)
//!   of the ComboBoxEx32 later changes neither.
//!
//! In OTW the items' texts are kept in the ComboBox's list (which
//! Windows' has not: there the item's data is the control's own record),
//! so the ComboBox and its list draw the items themselves, the images
//! with them, and WM_DRAWITEM comes to the control after that.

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
pub(super) const CBES_EX_NOEDITIMAGEINDENT: u32 = 0x2;
pub(super) const CBES_EX_CASESENSITIVE: u32 = 0x10;

fn is_ex(w: &crate::win32::GuestWindow) -> bool {
    w.class.eq_ignore_ascii_case("ComboBoxEx32")
}

/// The ComboBoxEx32 `hwnd` is the inner ComboBox of (None: `hwnd` is a
/// combo box of its own).
pub(super) fn holder(ctx: &ApiContext, hwnd: u32) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(hwnd)?;
    let parent = shared.gui.window(window.parent)?;
    (window.class.eq_ignore_ascii_case("ComboBox") && is_ex(parent)).then_some(parent.hwnd)
}

/// The ComboBoxEx32 whose Edit `edit` is (None: another edit).
pub(super) fn edit_holder(ctx: &ApiContext, edit: u32) -> Option<u32> {
    let combo = ctx.shared.borrow().gui.window(edit).map(|w| w.parent)?;
    holder(ctx, combo).filter(|&ex| edit_of(ctx, ex) == edit)
}

/// The ComboBox inside ComboBoxEx32 `ex` (0: none).
pub fn inner_of(ctx: &ApiContext, ex: u32) -> u32 {
    let shared = ctx.shared.borrow();
    if !shared.gui.window(ex).is_some_and(is_ex) {
        return 0;
    }
    shared.gui.windows.iter().find(|w| w.parent == ex && w.class.eq_ignore_ascii_case("ComboBox")).map_or(0, |w| w.hwnd)
}

/// Whether the ComboBox `inner` of a ComboBoxEx32 had the focus already
/// (it keeps it while the control's Edit, its child, has it), `now` what
/// it has from here on. A combo box of its own: never.
pub(super) fn has_focus(ctx: &ApiContext, inner: u32, now: bool) -> bool {
    holder(ctx, inner).is_some_and(|ex| super::combo_ex_images::flags(ctx, ex, |f| core::mem::replace(&mut f.focus, now)))
}

/// A message sent to `hwnd`, a window of a ComboBoxEx32's (a ComboBox or
/// an Edit made without its class, in a process that has none
/// registered, is called as it is).
pub(super) fn tell(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let bare = ctx.shared.borrow().gui.window(hwnd).filter(|w| w.wndproc == 0).map(|w| w.class.eq_ignore_ascii_case("Edit"));
    match bare {
        Some(true) => edit_proc(ctx, memory, hwnd, msg, wparam, lparam),
        Some(false) => combo_proc(ctx, memory, hwnd, msg, wparam, lparam),
        None => send(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// A ComboBoxEx32's field height from its font's `cell`.
pub(super) fn field_height(cell: i32) -> i32 {
    (cell + 2).max(LEAST_FIELD)
}

/// Where a ComboBoxEx32's Edit is in its ComboBox, the control `width`
/// wide, its field `field` high, the font's cell `cell` high, its images
/// taking `shift`; `v6`: comctl32 version 6's place.
pub(super) fn edit_rect(width: i32, field: i32, cell: i32, shift: i32, v6: bool) -> Rect {
    if v6 {
        let (left, top) = (4 + shift, 3 + (field - cell + 1).max(0) / 2);
        return Rect::new(left, top, (width - 20).max(left), top + cell);
    }
    let left = 3 + shift;
    Rect::new(left, 3 + field - (field_height(cell) - 2), (width - 19).max(left), 3 + field)
}

fn font_cell(ctx: &ApiContext, ex: u32) -> i32 {
    let shared = ctx.shared.borrow();
    super::combo::font_cell_height(&shared, control_font(&shared, ex))
}

/// Make what a ComboBoxEx32 holds, with its first message: its ComboBox
/// and, a CBS_DROPDOWN one, its Edit in that.
pub(super) fn ensure(ctx: &ApiContext, memory: &mut dyn GuestMemory, ex: u32, msg: u32) {
    if matches!(msg, user::WM_DESTROY | user::WM_NCDESTROY) {
        return;
    }
    let (style, id, wide) = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(w) = shared.gui.window_mut(ex) else { return };
        if w.control.combo_parts {
            return;
        }
        w.control.combo_parts = true;
        (w.style, w.id, w.wide_created)
    };
    let inner = make(ctx, memory, ex);
    if inner == 0 {
        return;
    }
    let list = list_of(ctx, inner);
    {
        let mut shared = ctx.shared.borrow_mut();
        // (The control's WS_VSCROLL is its list's.)
        if let Some(w) = shared.gui.window_mut(list).filter(|_| list != inner) {
            w.control.wants_vscroll = style & user::WS_VSCROLL != 0;
        }
        // (The list's room is what the ComboBox made of the control's
        // height when it was made, 246 x 241 gives a list 216 high.)
        let room = shared.gui.window(inner).map_or(0, |w| w.control.drop_height);
        if let Some(w) = shared.gui.window_mut(ex) {
            w.control.combo_list = if list != inner { list } else { 0 };
            w.control.drop_height = room;
        }
    }
    if style & 3 == 2 {
        let scrolls = if style & super::combo::CBS_AUTOHSCROLL != 0 { 0x80 } else { 0 };
        let params = CreateParams { class: "Edit".into(), style: EDIT_STYLE | scrolls, parent: inner, menu: id, wide, ..Default::default() };
        let edit = super::combo::make_part(ctx, memory, ex, params, "OTW_EditProc");
        let mut shared = ctx.shared.borrow_mut();
        let (font, disabled) = shared.gui.window(ex).map_or((0, false), |w| (w.font, w.disabled));
        if let Some(w) = shared.gui.window_mut(edit) {
            // (A plain Edit: no combo box's.)
            (w.font, w.disabled, w.control.combo_of) = (font, disabled, 0);
        }
        if let Some(w) = shared.gui.window_mut(ex) {
            w.control.combo_edit = edit;
        }
    }
    layout(ctx, memory, ex);
}

/// Make the ComboBox inside `ex`, with its id: the window made.
fn make(ctx: &ApiContext, memory: &mut dyn GuestMemory, ex: u32) -> u32 {
    let Some((style, id, width, height, room, wide)) = ctx.shared.borrow().gui.window(ex).map(|w| (w.style, w.id, w.width, w.height, w.control.drop_height, w.wide_created)) else {
        return 0;
    };
    let simple = style & 3 == super::combo::CBS_SIMPLE;
    let style = if simple { INNER_STYLE & !3 | 1 } else { INNER_STYLE };
    let params = CreateParams { class: "ComboBox".into(), style, x: 0, y: 0, width, height: if simple { height } else { height + room }, parent: ex, menu: id, wide, ..Default::default() };
    let registered = ctx.shared.borrow().gui.classes.iter().any(|c| c.name.eq_ignore_ascii_case("ComboBox") && c.wndproc != 0);
    if registered {
        return user::create_window(ctx, memory, params);
    }
    // (A test without the window classes: the window alone.)
    let hwnd = {
        let mut shared = ctx.shared.borrow_mut();
        let hwnd = shared.new_hwnd();
        let mut window = crate::win32::GuestWindow {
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
        window.control.drop_height = room;
        shared.gui.windows.push(window);
        hwnd
    };
    super::combo::ensure_combo_parts(ctx, memory, hwnd, 0);
    hwnd
}

/// The inner ComboBox covers its ComboBoxEx32 again and has its font
/// (after that was sized or given one), and the control is as high as
/// its ComboBox's field.
pub(super) fn follow(ctx: &ApiContext, memory: &mut dyn GuestMemory, ex: u32) {
    let inner = inner_of(ctx, ex);
    if inner == 0 {
        return;
    }
    let Some((style, width, height, room, font)) = ctx.shared.borrow().gui.window(ex).map(|w| (w.style, w.width, w.height, w.control.drop_height, w.font)) else {
        return;
    };
    let simple = style & 3 == super::combo::CBS_SIMPLE;
    let (list, edit) = (list_of(ctx, inner), edit_of(ctx, ex));
    let stale = {
        let mut shared = ctx.shared.borrow_mut();
        let stale = shared.gui.window(inner).is_some_and(|w| w.font != font);
        for part in [inner, list, edit] {
            if let Some(w) = shared.gui.window_mut(part).filter(|_| part != 0 && font != 0) {
                w.font = font;
            }
        }
        stale
    };
    if stale {
        super::combo::sync_combo_list_font(ctx, inner);
    }
    let differs = ctx.shared.borrow().gui.window(inner).is_some_and(|w| if simple { (w.width, w.height) != (width, height) } else { w.width != width || w.control.drop_height != room });
    if differs {
        // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
        user::set_window_pos(ctx, memory, inner, 0, 0, 0, width, if simple { height } else { height + room }, 0x2 | 0x4 | 0x10);
    }
    if !simple {
        super::combo::fit_combo_to_field(ctx, memory, ex);
    }
}

/// Put the control's Edit where `edit_rect` says.
pub(super) fn place_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, ex: u32) {
    let (inner, edit) = (inner_of(ctx, ex), edit_of(ctx, ex));
    if inner == 0 || edit == 0 {
        return;
    }
    let width = ctx.shared.borrow().gui.window(ex).map_or(0, |w| w.width);
    let shift = super::combo_ex_images::field_shift(ctx, ex);
    let rect = edit_rect(width, combo_field_height(ctx, inner), font_cell(ctx, ex), shift, crate::win32::uxtheme::themed(ctx));
    // SWP_NOZORDER | SWP_NOACTIVATE
    user::set_window_pos(ctx, memory, edit, 0, rect.left, rect.top, rect.width(), rect.height(), 0x4 | 0x10);
}

/// The control's field and rows as high as its font and images make
/// them (CB_SETITEMHEIGHT -1 and 0 to its ComboBox, as Windows' control
/// sends them), the control as high as that field, its Edit in place.
pub(super) fn layout(ctx: &ApiContext, memory: &mut dyn GuestMemory, ex: u32) {
    let inner = inner_of(ctx, ex);
    if inner == 0 {
        return;
    }
    follow(ctx, memory, ex);
    let field = field_height(font_cell(ctx, ex));
    let images = super::combo_ex_images::image_list(ctx, ex);
    let rows = field.max(super::combo_ex_images::image_size(ctx, memory, images).1);
    tell(ctx, memory, inner, 0x0153, u32::MAX, field as u32);
    tell(ctx, memory, inner, 0x0153, 0, rows as u32);
    follow(ctx, memory, ex);
    place_edit(ctx, memory, ex);
}

/// The items of the ComboBox `inner` of a ComboBoxEx32 that CB_DELETESTRING
/// `index` (or CB_RESETCONTENT: `all`) is about to take: the control and
/// each one's place and lParam, the last first.
pub(super) fn going(ctx: &ApiContext, inner: u32, all: bool, index: u32) -> Option<(u32, Vec<(usize, u64)>)> {
    let ex = holder(ctx, inner)?;
    let shared = ctx.shared.borrow();
    let items = &shared.gui.window(list_of_window(&shared, inner))?.control.items;
    let gone = if all { items.iter().enumerate().rev().map(|(at, item)| (at, item.1)).collect() } else { items.get(index as usize).map(|item| (index as usize, item.1)).into_iter().collect() };
    Some((ex, gone))
}

fn list_of_window(shared: &crate::win32::SharedState, hwnd: u32) -> u32 {
    shared.gui.window(hwnd).map_or(0, |w| w.control.combo_list)
}

/// Those items are gone: their images with them, and the control's
/// parent hears CBEN_DELETEITEM of each.
pub(super) fn gone(ctx: &ApiContext, memory: &mut dyn GuestMemory, (ex, items): (u32, Vec<(usize, u64)>)) {
    for (at, data) in items {
        super::combo_ex_images::remove(ctx, ex, at);
        super::combo_ex_images::notify_deleted(ctx, memory, ex, at as i32, data);
    }
}

#[cfg(test)]
#[path = "combo_ex_inner_tests.rs"]
mod tests;
