//! The COMBOBOX class and its ComboLBox and Edit parts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Combo box ────────────────────────────────────────────────────────────

/// A font's cell height (tmHeight): a TrueType font's, else its raster
/// face's.
pub(super) fn font_cell_height(shared: &crate::win32::SharedState, font: u32) -> i32 {
    crate::win32::ttfont::handle_font(shared, font).map_or_else(|| shared.gdi.font(font).face().height, |truetype| truetype.text_metrics().height)
}

/// The frame round a combo box's field: its window is the field and
/// three pixels above and below (2 x SM_CYFIXEDFRAME, as WinForms'
/// `GetComboHeight` adds it up after user32).
pub(super) const COMBO_FIELD_FRAME: i32 = 6;

/// A combo box's field height (CB_GETITEMHEIGHT -1): the one
/// CB_SETITEMHEIGHT -1 set, else its font's cell and two pixels, as
/// Windows makes it (#569): 15 for MS Sans Serif or Tahoma 8 (a 21-pixel
/// combo), 17 for Segoe UI 9, 18 for the System font a combo never sent
/// WM_SETFONT draws in. `hwnd` 0 or a window not made yet: the System
/// font's.
pub fn combo_field_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    // (A ComboBoxEx32's field is its ComboBox's, #2362.)
    let hwnd = match super::combo_ex_inner::inner_of(ctx, hwnd) {
        0 => hwnd,
        inner => inner,
    };
    let shared = ctx.shared.borrow();
    match shared.gui.window(hwnd).map(|w| w.control.field_height) {
        Some(set) if set > 0 => set,
        _ => font_cell_height(&shared, control_font(&shared, hwnd)) + 2,
    }
}

/// A drop-down combo box's closed height: its field and frame (#569).
pub fn combo_closed_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    combo_field_height(ctx, hwnd) + COMBO_FIELD_FRAME
}

/// A drop-down combo box closes to its field again: after its font or
/// field height changed, as Windows' combo resizes itself then.
pub(super) fn fit_combo_to_field(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some((width, height, style)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height, w.style)) else { return };
    if style & 3 >= 2 && height != combo_closed_height(ctx, hwnd) {
        // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE: the new height comes
        // from the combo's own (`closed_combo_height`). Its list's room
        // stays what it was last sized with (#861).
        let room = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.control.drop_height);
        user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, width, height, 0x2 | 0x4 | 0x10);
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.control.drop_height = room;
        }
    }
}

pub(super) const COMBO_LIST_ID: u32 = 1000;
const COMBO_EDIT_ID: u32 = 1001;
const ES_AUTOHSCROLL: u32 = 0x80;
const ES_NOHIDESEL: u32 = 0x100;
/// (The edit of a combo box: Windows' has it, 0x200.)
const ES_COMBOBOX: u32 = 0x200;
pub(super) const CBS_AUTOHSCROLL: u32 = 0x40;
pub(super) const CBN_SETFOCUS: u32 = 3;
pub(super) const CBN_KILLFOCUS: u32 = 4;
pub(super) const CBN_EDITUPDATE: u32 = 6;
pub(super) const CBN_SELENDCANCEL: u32 = 10;
/// What Windows' combo sends its list as the list starts and stops
/// following the pointer (0x01AE, 0x01AF: no names in its headers).
pub(super) const LBCB_STARTTRACK: u32 = 0x01AE;
pub(super) const LBCB_ENDTRACK: u32 = 0x01AF;
pub(super) const LBS_NOTIFY: u32 = 0x1;
pub(super) const LBS_SORT: u32 = 0x2;
pub(super) const LBS_HASSTRINGS: u32 = 0x40;
pub(super) const LBS_COMBOBOX: u32 = 0x8000;
pub(super) const CBS_SIMPLE: u32 = 1;
pub(super) const CBS_NOINTEGRALHEIGHT: u32 = 0x400;
pub(super) const LBS_NOINTEGRALHEIGHT: u32 = 0x100;
pub(super) const LBN_SELCANCEL: u32 = 3;
pub(super) const CBS_SORT: u32 = 0x100;
pub(super) const CBS_HASSTRINGS: u32 = 0x200;
pub(super) const CBN_DBLCLK: u32 = 2;

/// The combo box a ComboLBox or an Edit belongs to (0: a window of its
/// own), #861.
pub(super) fn combo_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.control.combo_of)
}

/// The window that holds `hwnd`'s items and selection: a combo box's
/// list window (#861), a list box itself.
pub fn list_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(hwnd, |w| if w.control.combo_list != 0 { w.control.combo_list } else { hwnd })
}

/// A combo box's edit control (0: none, a CBS_DROPDOWNLIST's field is
/// its own), #861.
pub(super) fn edit_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.control.combo_edit)
}

/// Whether `other` is a child window of `hwnd`.
fn is_own_child(ctx: &ApiContext, hwnd: u32, other: u32) -> bool {
    other != 0 && ctx.shared.borrow().gui.window(other).is_some_and(|w| w.parent == hwnd && w.style & WS_CHILD != 0)
}

/// Whether a combo box's list is dropped (CB_GETDROPPEDSTATE).
pub(super) fn combo_dropped(ctx: &ApiContext, hwnd: u32) -> bool {
    hwnd != 0 && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.dropped)
}

/// The combo box's own procedure for `hwnd`: what its edit calls with
/// the combo's keys.
pub(super) fn combo_own_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    if ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.is_control("ComboBoxEx32")) {
        combo_ex_proc(ctx, memory, hwnd, msg, wparam, lparam)
    } else {
        combo_proc(ctx, memory, hwnd, msg, wparam, lparam)
    }
}

/// A message with the text `units` as its lParam to a combo box's list
/// or edit (WM_SETTEXT, LB_FINDSTRING), whole (#677).
fn part_send_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, units: &[u16]) -> u32 {
    let ansi = crate::win32::unicode::ansi_per_unit(units);
    let buffer = user::scratch(ctx, ansi.len() as u32 + 1);
    if buffer == 0 {
        return 0;
    }
    let _ = write_cstr(memory, buffer, &ansi);
    let result = crate::win32::unicode::with_text(ctx, &ansi, units, || part_send(ctx, memory, hwnd, msg, wparam, buffer));
    user::free_scratch(ctx, buffer);
    result
}

/// The text of a combo box's field: its edit's (asked with WM_GETTEXT,
/// as Windows' combo asks), a CBS_DROPDOWNLIST's own.
pub(super) fn combo_field_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> (Vec<u8>, Vec<u16>) {
    let edit = edit_of(ctx, hwnd);
    if edit == 0 {
        return ctx.shared.borrow().gui.window(hwnd).map(|w| (w.text.clone(), edit_units(w))).unwrap_or_default();
    }
    let length = part_send(ctx, memory, edit, WM_GETTEXTLENGTH, 0, 0);
    let buffer = user::scratch(ctx, length + 1);
    if buffer != 0 {
        part_send(ctx, memory, edit, WM_GETTEXT, length + 1, buffer);
        user::free_scratch(ctx, buffer);
    }
    ctx.shared.borrow().gui.window(edit).map(|w| (w.text.clone(), edit_units(w))).unwrap_or_default()
}

/// The text of a combo box's field as it stands (no message sent).
pub fn combo_text(ctx: &ApiContext, hwnd: u32) -> Vec<u8> {
    let shared = ctx.shared.borrow();
    let Some(w) = shared.gui.window(hwnd) else { return Vec::new() };
    match shared.gui.window(w.control.combo_edit) {
        Some(edit) if w.control.combo_edit != 0 => edit.text.clone(),
        _ => w.text.clone(),
    }
}

/// Where a combo box's edit is in it, as Windows puts it (#861, the
/// MIRROR guest's "combo boxes", run 50367855888): 3,3 to 130,21 of a
/// drop-down combo 150 x 24 (left of the button), to 147,21 of a
/// CBS_SIMPLE one; 3,3 to 100,28 of one 120 wide in Arial -20 (31 high).
fn combo_edit_rect(ctx: &ApiContext, hwnd: u32) -> Option<Rect> {
    let (style, width) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.width))?;
    let closed = combo_closed_height(ctx, hwnd);
    let button = if style & 3 == CBS_SIMPLE { 0 } else { user::SCROLL_SIZE };
    Some(Rect::new(3, 3, (width - 3 - button).max(3), (closed - 3).max(3)))
}

/// A message to a combo box's list or edit, sent (so a program that
/// subclassed it sees it, as on Windows, #861). (A window with no
/// procedure, of a test with no window classes: its control's own.)
fn part_send(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let Some((proc_va, edit)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.wndproc, w.class.eq_ignore_ascii_case("Edit"))) else { return 0 };
    if proc_va != 0 {
        send(ctx, memory, hwnd, msg, wparam, lparam)
    } else if edit {
        edit_proc(ctx, memory, hwnd, msg, wparam, lparam)
    } else {
        listbox_proc(ctx, memory, hwnd, msg, wparam, lparam)
    }
}

/// Make a combo box's list or edit: a window of its class, as
/// CreateWindowEx makes it. (With no such class, in a test without the
/// window classes: the window alone, its procedure the control's.)
pub(super) fn make_part(ctx: &ApiContext, memory: &mut dyn GuestMemory, combo: u32, params: CreateParams, proc_name: &str) -> u32 {
    let registered = ctx.shared.borrow().gui.classes.iter().any(|c| c.name.eq_ignore_ascii_case(&params.class) && c.wndproc != 0);
    let hwnd = if registered {
        user::create_window(ctx, memory, params)
    } else {
        let child = params.style & WS_CHILD != 0;
        let hwnd = {
            let mut shared = ctx.shared.borrow_mut();
            let owner = if child { 0 } else { shared.gui.top_level_for(params.parent).unwrap_or(0) };
            let hwnd = shared.new_hwnd();
            let window = crate::win32::GuestWindow {
                hwnd,
                metrics: crate::win32::user::frame_metrics(&shared.gui),
                thread: memory.current_thread(),
                class: params.class.clone(),
                style: params.style & !WS_VISIBLE,
                ex_style: params.ex_style,
                visible: params.style & WS_VISIBLE != 0,
                parent: if child { params.parent } else { 0 },
                owner,
                id: if child { params.menu } else { 0 },
                x: params.x,
                y: params.y,
                width: params.width,
                height: params.height,
                wndproc: ctx.builtin_proc(proc_name),
                wide_created: params.wide,
                ..Default::default()
            };
            shared.gui.windows.push(window);
            if !child {
                user::ensure_surface(&mut shared, hwnd);
            }
            hwnd
        };
        part_send(ctx, memory, hwnd, WM_CREATE, 0, 0);
        hwnd
    };
    let mut shared = ctx.shared.borrow_mut();
    // (The combo's thread has its parts: the pointer a dropped list
    // captures is that thread's.)
    let thread = shared.gui.window(combo).map_or(0, |w| w.thread);
    if let Some(w) = shared.gui.window_mut(hwnd) {
        w.control.combo_of = combo;
        if thread != 0 {
            w.thread = thread;
        }
    }
    hwnd
}

const CB_GETDROPPEDWIDTH: u32 = 0x015F;
const CB_SETDROPPEDWIDTH: u32 = 0x0160;

/// How wide a combo box's list drops: CB_SETDROPPEDWIDTH's width, but no
/// less than the combo (ctl2261.c, #2261: of one 100 wide, 50 and -5 give
/// 100 and 200 gives 200).
fn dropped_width(w: &crate::win32::GuestWindow) -> i32 {
    w.control.dropped_width.max(w.width)
}

/// The rows of `item_height` a combo box's list holds in `room` pixels
/// with its `frame` (both edges).
fn combo_list_rows(room: i32, frame: i32, item_height: i32) -> i32 {
    ((room - frame) / item_height.max(1)).max(0)
}

/// Where a combo box's list window is while it is not dropped, in its
/// parent's coordinates (a CBS_SIMPLE combo's client area, else the
/// screen), as Windows keeps it (#861, the MIRROR guest's "combo boxes",
/// run 50367855888, for a combo made 150 x 120 in the System font): a
/// CBS_SIMPLE one's under the field, 0,24 to 150,108, whole rows in its
/// client edge; a drop-down's at 0,24 of the screen, hidden, 150 x 82,
/// whole rows in its border. The room is what the combo was made or last
/// sized with past its field (`drop_height`): 120 x 100 gives 120 x 66,
/// and 71 (three rows of 23) once the font is Arial -20.
fn combo_list_rect(ctx: &ApiContext, hwnd: u32) -> Option<Rect> {
    let (style, width, room) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.width, w.control.drop_height))?;
    let closed = combo_closed_height(ctx, hwnd);
    let item_height = combo_list_item_height(ctx, hwnd);
    let frame = if style & 3 == CBS_SIMPLE { 4 } else { 2 };
    // (CBS_NOINTEGRALHEIGHT, whatever the rows: a drop-down's the room
    // less one pixel, a CBS_SIMPLE one's all of it; cbex2362.c's
    // ComboBoxes, one made 246 x 241 with a field 24 high has a list 216
    // high, a simple one 120 high with a field of 22 one of 98, #2362.)
    if style & CBS_NOINTEGRALHEIGHT != 0 {
        return Some(Rect::sized(0, closed, width, if style & 3 == CBS_SIMPLE { room } else { (room - 1).max(0) }));
    }
    let rows = combo_list_rows(room, frame, item_height);
    Some(Rect::sized(0, closed, width, if rows > 0 { rows * item_height + frame } else { 0 }))
}

/// A combo box's list window follows its font: the rows are as high as
/// `combo_list_item_height` says.
pub(super) fn sync_combo_list_font(ctx: &ApiContext, hwnd: u32) {
    let list = list_of(ctx, hwnd);
    if list == hwnd {
        return;
    }
    let height = combo_list_item_height(ctx, hwnd);
    let font = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
        w.font = font;
        w.control.item_height = height;
    }
}

/// Put a combo box's list window where `combo_list_rect` says (a
/// dropped list stays).
fn place_combo_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let list = list_of(ctx, hwnd);
    let dropped = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.dropped);
    if list == hwnd || dropped {
        return;
    }
    if let Some(rect) = combo_list_rect(ctx, hwnd) {
        // SWP_NOZORDER | SWP_NOACTIVATE
        user::set_window_pos(ctx, memory, list, 0, rect.left, rect.top, rect.width(), rect.height(), 0x4 | 0x10);
    }
}

/// Put a combo box's edit where `combo_edit_rect` says.
pub(super) fn place_combo_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let edit = edit_of(ctx, hwnd);
    if let (true, Some(rect)) = (edit != 0, combo_edit_rect(ctx, hwnd)) {
        user::set_window_pos(ctx, memory, edit, 0, rect.left, rect.top, rect.width(), rect.height(), 0x4 | 0x10);
    }
}

/// A combo box's windows, made with its first message (#861): its list
/// (class ComboLBox, id 1000), which holds its items and selection. As
/// Windows makes it (the MIRROR guest's "combo boxes", run 50367855888):
/// LBS_COMBOBOX | LBS_NOTIFY | LBS_HASSTRINGS (8041), LBS_SORT (8043)
/// for CBS_SORT; a CBS_SIMPLE combo's a visible child with a client edge
/// (style 54008041, ex style 200), a drop-down's a hidden window of the
/// desktop's with a border (4x808041, ex style WS_EX_TOOLWINDOW), which
/// here is a popup owned by the combo's window (WS_POPUP for Windows'
/// WS_CHILD of the desktop), reported as Windows' (user::desktop_child,
/// #995).
pub(super) fn ensure_combo_parts(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32) {
    if matches!(msg, user::WM_DESTROY | user::WM_NCDESTROY) {
        return;
    }
    let (style, wide) = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(w) = shared.gui.window_mut(hwnd) else { return };
        // A window the combo's procedure runs for is a combo box,
        // whatever its class: WinForms' `WindowsForms10.COMBOBOX.app...`
        // has a managed procedure that passes on to this one through
        // CallWindowProc (#557, #558).
        w.combo = true;
        if w.control.combo_parts {
            return;
        }
        w.control.combo_parts = true;
        (w.style, w.wide_created)
    };
    let simple = style & 3 == CBS_SIMPLE;
    let closed = combo_closed_height(ctx, hwnd);
    if simple {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.control.drop_height = (w.height - closed).max(0);
        }
    }
    let strings = style & 0x30 == 0 || style & CBS_HASSTRINGS != 0;
    let list_style = LBS_COMBOBOX | LBS_NOTIFY | style & 0x30 | if strings { LBS_HASSTRINGS } else { 0 } | if style & CBS_SORT != 0 { LBS_SORT } else { 0 } | if style & CBS_NOINTEGRALHEIGHT != 0 { LBS_NOINTEGRALHEIGHT } else { 0 };
    let rect = combo_list_rect(ctx, hwnd).unwrap_or_default();
    let params = CreateParams {
        class: "ComboLBox".into(),
        style: list_style | user::WS_CLIPSIBLINGS | if simple { WS_CHILD | WS_VISIBLE } else { WS_POPUP | user::WS_BORDER },
        ex_style: if simple { user::WS_EX_CLIENTEDGE } else { user::WS_EX_TOOLWINDOW },
        x: rect.left,
        y: rect.top,
        width: rect.width(),
        height: rect.height(),
        parent: hwnd,
        menu: if simple { COMBO_LIST_ID } else { 0 },
        wide,
        ..Default::default()
    };
    let list = make_part(ctx, memory, hwnd, params, "OTW_ListBoxProc");
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(w) = shared.gui.window_mut(list) {
            w.id = COMBO_LIST_ID;
            w.control.selected = -1;
            // (The combo's WS_VSCROLL is its list's, shown once its
            // items do not fit.)
            w.control.wants_vscroll = style & user::WS_VSCROLL != 0;
        }
        if let Some(w) = shared.gui.window_mut(hwnd) {
            w.control.combo_list = list;
        }
    }
    // Its edit (CBS_SIMPLE, CBS_DROPDOWN), made after its list
    // (a CBS_SIMPLE combo's list is destroyed before its edit, so behind
    // it): class Edit, id
    // 1001, ES_NOHIDESEL and Windows' 0x200 (style 50000300; 50000380
    // with CBS_AUTOHSCROLL), in the combo's font.
    if matches!(style & 3, 1 | 2) {
        let rect = combo_edit_rect(ctx, hwnd).unwrap_or_default();
        let scrolls = if style & CBS_AUTOHSCROLL != 0 { ES_AUTOHSCROLL } else { 0 };
        let params = CreateParams {
            class: "Edit".into(),
            style: WS_CHILD | WS_VISIBLE | ES_NOHIDESEL | ES_COMBOBOX | scrolls,
            x: rect.left,
            y: rect.top,
            width: rect.width(),
            height: rect.height(),
            parent: hwnd,
            menu: COMBO_EDIT_ID,
            wide,
            ..Default::default()
        };
        let edit = make_part(ctx, memory, hwnd, params, "OTW_EditProc");
        let mut shared = ctx.shared.borrow_mut();
        let (font, disabled) = shared.gui.window(hwnd).map_or((0, false), |w| (w.font, w.disabled));
        if let Some(w) = shared.gui.window_mut(edit) {
            (w.font, w.disabled) = (font, disabled);
        }
        if let Some(w) = shared.gui.window_mut(hwnd) {
            w.control.combo_edit = edit;
        }
    }
    sync_combo_list_font(ctx, hwnd);
    // An owner-drawn combo asks its parent how high its field is, and
    // a fixed one how high its rows are (#941).
    if style & (CBS_OWNERDRAWFIXED | CBS_OWNERDRAWVARIABLE) != 0 {
        let field = combo_measure(ctx, memory, hwnd, -1, combo_field_height(ctx, hwnd), 0);
        if field > 0 && field != combo_field_height(ctx, hwnd) {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.field_height = field;
            }
            fit_combo_to_field(ctx, memory, hwnd);
        }
        if style & CBS_OWNERDRAWFIXED != 0 {
            let rows = combo_measure(ctx, memory, hwnd, 0, combo_list_item_height(ctx, hwnd), 0);
            set_combo_rows(ctx, memory, hwnd, rows);
        }
    }
}

pub(super) const CBS_OWNERDRAWFIXED: u32 = 0x10;
pub(super) const CBS_OWNERDRAWVARIABLE: u32 = 0x20;

/// WM_MEASUREITEM to an owner-drawn combo box's parent, as Windows asks
/// it (#941: scripts/windows-oracle/combo861.c, run 50479193008, and
/// user940.c, run 50496517569): CtlType ODT_COMBOBOX, the combo's id,
/// `item` (-1: its field, as it is made; a fixed one's rows then, item
/// 0 here, whatever Windows leaves there; a variable one's each item as
/// it is added) and the height it would have (its field: the font's
/// cell and 2, 18 in the System font; its rows: the font's cell, 16).
/// The height the parent leaves.
pub(super) fn combo_measure(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, item: i32, height: i32, data: u64) -> i32 {
    let Some((parent, id, width)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id, w.width)) else { return height };
    let at = user::scratch(ctx, 32);
    if at == 0 || parent == 0 {
        user::free_scratch(ctx, at);
        return height;
    }
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MEASUREITEMSTRUCT, at);
    for (index, value) in [3, id, item as u32, width as u32, height as u32].into_iter().enumerate() {
        view.set(memory, index, value);
    }
    // (itemData pointer-sized, whole, #2082.)
    view.set_wide(memory, 5, data);
    send(ctx, memory, parent, WM_MEASUREITEM, id, at);
    let answered = view.get32(memory, 4) as i32;
    user::free_scratch(ctx, at);
    answered
}

pub(super) const WM_MEASUREITEM: u32 = 0x002C;

/// A combo box's rows `height` high from now on (CB_SETITEMHEIGHT 0,
/// WM_MEASUREITEM's answer); nothing for none.
fn set_combo_rows(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, height: i32) {
    if !(1..32768).contains(&height) {
        return;
    }
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.control.row_height = height;
    }
    sync_combo_list_font(ctx, hwnd);
    place_combo_list(ctx, memory, hwnd);
}

/// A combo box's kind: CBS_SIMPLE, CBS_DROPDOWN or CBS_DROPDOWNLIST.
fn style_kind(ctx: &ApiContext, hwnd: u32) -> u32 {
    window_style(ctx, hwnd) & 3
}

/// The text of a combo box's selected item (empty: none), whole (#677).
fn combo_selected_units(ctx: &ApiContext, hwnd: u32) -> Vec<u16> {
    let list = list_of(ctx, hwnd);
    let shared = ctx.shared.borrow();
    shared.gui.window(list).and_then(|w| usize::try_from(w.control.selected).ok().and_then(|at| w.control.items.get(at)).map(item_units)).unwrap_or_default()
}

/// The combo box's field shows its selected item (whole, #677).
fn combo_show_selected(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let units = combo_selected_units(ctx, hwnd);
    match edit_of(ctx, hwnd) {
        0 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                set_edit_units(w, units);
            }
        }
        // (WM_SETTEXT to the edit, as Windows' combo sends it.)
        edit => {
            part_send_text(ctx, memory, edit, WM_SETTEXT, 0, &units);
        }
    }
    redraw(ctx, hwnd);
}

/// The combo's list follows its edit's text, typed in (CBN_EDITCHANGE)
/// or as the list drops (`select`), as Windows' combo has it (#861, runs
/// 50367855888 and 50479193008): WM_GETTEXT to the edit; LB_FINDSTRING
/// to the list (not for an empty text), LB_SETCURSEL (the item found as
/// the list drops, else -1), LB_SETCARETINDEX and LB_SETTOPINDEX (0 with
/// no such item); and as the list drops the edit shows the item found,
/// whole and selected ("se" becomes "second").
fn combo_list_follows_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, select: bool) {
    let (list, edit) = (list_of(ctx, hwnd), edit_of(ctx, hwnd));
    if list == hwnd || edit == 0 {
        return;
    }
    let (_, units) = combo_field_text(ctx, memory, hwnd);
    let found = if units.is_empty() { u32::MAX } else { part_send_text(ctx, memory, list, 0x018F, u32::MAX, &units) };
    part_send(ctx, memory, list, 0x0186, if select { found } else { u32::MAX }, 0);
    let shown = if found == u32::MAX { 0 } else { found };
    part_send(ctx, memory, list, 0x019E, shown, 0);
    part_send(ctx, memory, list, 0x0197, shown, 0);
    if select && found != u32::MAX {
        combo_show_selected(ctx, memory, hwnd);
        part_send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
    }
}

/// The focus left the combo box: its parent hears CBN_SELENDCANCEL and
/// CBN_KILLFOCUS, the list stops following the pointer and the edit
/// shows no selection, as Windows' combo does (#861).
fn combo_lost_focus(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let (list, edit) = (list_of(ctx, hwnd), edit_of(ctx, hwnd));
    // (A dropped list closes, with nothing chosen.)
    if combo_dropped(ctx, hwnd) {
        combo_close(ctx, memory, hwnd, false, false);
    } else {
        notify_parent(ctx, memory, hwnd, CBN_SELENDCANCEL);
        if list != hwnd {
            part_send(ctx, memory, list, LBCB_ENDTRACK, 0, 0);
        }
    }
    if edit != 0 {
        part_send(ctx, memory, edit, 0x00B1, 0, 0);
    }
    notify_parent(ctx, memory, hwnd, CBN_KILLFOCUS);
    redraw(ctx, hwnd);
}

/// CB_SETCURSEL: the list selects the item and shows it (LB_SETCURSEL,
/// LB_SETTOPINDEX, then the combo asks what is selected: LB_GETCURSEL,
/// as Windows' combo sends them, #861), and the field shows it.
fn combo_select(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: u32) -> u32 {
    let list = list_of(ctx, hwnd);
    let result = part_send(ctx, memory, list, 0x0186, index, 0);
    if result == u32::MAX && index != u32::MAX {
        // No such item: nothing changes.
        return result;
    }
    if result != u32::MAX {
        part_send(ctx, memory, list, 0x0197, index, 0);
    }
    // What is selected, and its text for the field (LB_GETTEXTLEN,
    // LB_GETTEXT; an owner-drawn combo without strings has none).
    let selected = part_send(ctx, memory, list, 0x0188, 0, 0);
    if selected != u32::MAX && window_style(ctx, list) & LBS_HASSTRINGS != 0 {
        let length = part_send(ctx, memory, list, 0x018A, selected, 0);
        if length != u32::MAX {
            let buffer = user::scratch(ctx, 2 * length + 2);
            if buffer != 0 {
                part_send(ctx, memory, list, 0x0189, selected, buffer);
                user::free_scratch(ctx, buffer);
            }
        }
    }
    combo_show_selected(ctx, memory, hwnd);
    result
}

/// A themed combo box's states: its CP_BORDER (CBB_NORMAL, CBB_FOCUSED,
/// CBB_DISABLED), its CP_READONLY face and its drop-down button (normal,
/// pressed while the list is down, disabled).
pub fn combo_theme_states(disabled: bool, focused: bool, dropped: bool) -> (i32, i32, i32) {
    if disabled {
        (4, 4, 4)
    } else {
        let pressed = if dropped { 3 } else { 1 };
        (if focused { 3 } else { 1 }, pressed, pressed)
    }
}

pub(super) fn combo_paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    let (cw, ch) = client_size(&window);
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let kind = window.style & 0x3;
    let height = ch.min(combo_closed_height(ctx, hwnd));
    let face = control_face(ctx, hwnd);
    let text = window.text.clone();
    // (Its UTF-16 text for the TrueType font, #677.)
    let units = edit_units(&window);
    let truetype = control_truetype(ctx, hwnd);
    // (An owner-drawn drop-down list's field is its parent's, #2187.)
    // (A ComboBoxEx32's ComboBox is one: the control draws it, #2423.)
    let owner_field = super::combo_field::owner_draws_field(&window);
    // (A combo with an edit draws its frame and button only, #861.)
    let has_edit = window.control.combo_edit != 0;
    let highlighted = kind == 3 && focused && !owner_field && !has_edit;
    // In a themed program the frame is the theme's (CP_BORDER; a drop-down
    // list's whole field the CP_READONLY face) and the button its
    // CP_DROPDOWNBUTTONRIGHT, pressed while the list is down, in the same
    // places as the classic ones (#488). An owner-drawn drop-down list
    // and the ComboBox that holds a CBS_DROPDOWN ComboBoxEx32's Edit have
    // the CP_BORDER too, a CBS_DROPDOWNLIST ComboBoxEx32's the
    // CP_READONLY; a drop-down's border is the focused one while its Edit
    // has the focus, an owner-drawn drop-down list's never (#2465:
    // cbex2465.c, testdata/cbex2465-windows.txt; a ComboBoxEx32's
    // ComboBox with the focus itself, its list down, is taken to be as
    // with the Edit's).
    let ex = super::combo_ex_inner::holder(ctx, hwnd);
    let ex_edit = ex.map_or(0, |ex| edit_of(ctx, ex));
    let bordered = kind != 3 || if ex.is_some() { ex_edit != 0 } else { owner_field };
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    let edit_focused = focus != 0 && kind != 1 && (focus == window.control.combo_edit || focus == ex_edit);
    let border_focused = edit_focused || focused && (kind != 3 || ex_edit != 0);
    let themed = crate::win32::uxtheme::draws_themed(ctx, hwnd);
    let dropped = window.control.dropped;
    let text_x = 4;
    with_client(ctx, hwnd, |p| {
        let field = Rect::new(0, 0, cw, height);
        if themed {
            use crate::win32::uxtheme::{draw, look::Class};
            let (border, readonly, button) = combo_theme_states(window.disabled, border_focused, dropped);
            if bordered {
                draw::part(p, Class::ComboBox, 4, border, field);
            } else {
                draw::part(p, Class::ComboBox, 5, readonly, field);
            }
            if kind != 1 {
                draw::part(p, Class::ComboBox, 6, button, Rect::new(cw - 1 - user::SCROLL_SIZE, 1, cw - 1, height - 1));
            }
        } else {
            p.fill(
                field,
                if window.disabled {
                    sys_color(15)
                } else {
                    sys_color(5)
                },
            );
            p.sunken(field);
        }
        if kind != 1 && !themed {
            // (As wide as a scroll bar is thick: 17, #859.)
            let button = Rect::new(cw - 2 - user::SCROLL_SIZE, 2, cw - 2, height - 2);
            p.fill(button, sys_color(15));
            p.raised_button(button);
            let cx = button.left + button.width() / 2 - 1;
            let cy = button.top + button.height() / 2 - 1;
            for i in 0..4 {
                p.hline(cx - 3 + i, cx + 4 - i, cy + i, 0);
            }
        }
        let inner = Rect::new(3, 3, cw - 3 - user::SCROLL_SIZE, height - 3);
        // The text stays out of the button.
        let narrowed = p.clip.intersect_rect(&p.device(Rect::new(0, 0, inner.right, height)));
        p.clip = narrowed;
        if highlighted {
            p.fill(inner, sys_color(13));
        }
        if truetype || has_edit || owner_field {
            return;
        }
        if highlighted {
            p.text_in(face, text_x, (height - face.height) / 2, &text, sys_color(14));
        } else {
            p.text_in(
                face,
                text_x,
                (height - face.height) / 2,
                &text,
                if window.disabled {
                    sys_color(17)
                } else {
                    sys_color(8)
                },
            );
        }
    });
    if owner_field {
        super::combo_field::draw_owner_field(ctx, memory, hwnd, hdc, height);
    } else if truetype && !has_edit {
        // In the control's TrueType font, left of the button.
        select_font(ctx, hwnd, hdc);
        let color = if highlighted {
            sys_color(14)
        } else if window.disabled {
            sys_color(17)
        } else {
            sys_color(8)
        };
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.text_color = gfx::rgb_to_colorref(color);
        }
        let field = Rect::new(text_x, 0, (cw - 3 - user::SCROLL_SIZE).max(text_x), height);
        if crate::win32::uxtheme::themed(ctx) {
            // comctl32 version 6's combo: DT_SINGLELINE | DT_VCENTER |
            // DT_NOPREFIX.
            control_text(ctx, memory, hdc, field, &units, 0x20 | 0x4 | 0x800);
        } else {
            // user32's: ExtTextOut's line, not kerned (#866).
            let cell = units_extent(ctx, hdc, &units).1;
            crate::win32::ttfont::draw_text_in(ctx, memory, hdc, field.left, (height - cell) / 2, &units, gfx::rgb_to_colorref(color), Some(field));
        }
    }
}

/// The TrueType font a combo box's drop-down list draws its items in
/// (#546): the combo's WM_SETFONT font when it names one; None keeps its
/// raster font's bitmap face (the System font's when it has none, #549).
pub(super) fn combo_list_font(ctx: &ApiContext, hwnd: u32) -> Option<(u32, crate::win32::ttfont::Font)> {
    let shared = ctx.shared.borrow();
    let font = control_font(&shared, hwnd);
    crate::win32::ttfont::handle_font(&shared, font).map(|truetype| (font, truetype))
}

/// The height of a combo box's drop-down rows (CB_GETITEMHEIGHT 0): its
/// TrueType font's cell height (tmHeight), as Windows' list makes them
/// (#546); a raster face's rows are the list box's 14 or the face's
/// height if higher (the System font's 16, #549).
pub(super) fn combo_list_item_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    if let Some(set) = ctx.shared.borrow().gui.window(hwnd).map(|w| w.control.row_height).filter(|&h| h > 0) {
        return set;
    }
    combo_font_row_height(ctx, hwnd)
}

/// A combo box's rows' height by its font alone (what WM_MEASUREITEM
/// offers a variable one's items, #997).
pub(super) fn combo_font_row_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    combo_list_font(ctx, hwnd).map_or_else(|| LB_ITEM_HEIGHT.max(control_face(ctx, hwnd).height), |(_, font)| font.text_metrics().height.max(1))
}

/// How high a combo box's dropped list is, border and all, with `count`
/// items in rows of `item_height`, the combo made or last sized with
/// `room` under its field. Windows (#861, scripts/windows-oracle/
/// combo861.c, run 50479193008, a combo 150 wide in the System font):
/// made 120 high, 3 items drop 50 high and 40 items 82 (the five rows
/// that fit); an empty list drops as high as the room's rows, 82; made
/// 45 high, 3 items drop 18 (one row). With CBS_NOINTEGRALHEIGHT 40
/// items take the whole room, 96. A combo made no higher than its field
/// (24, 30) drops a list of no row, 2 high, whatever it holds (#938).
/// With comctl32 6 (`min_visible`: CB_GETMINVISIBLE, 30 unless
/// CB_SETMINVISIBLE changed it) a list with items drops as many rows as
/// it has, up to that many, whatever the room (#938, user940.c, run
/// 50496517569: made 24, 45 or 120 high, 3 items drop 50 and 40 items
/// 482); an empty one, and one with CBS_NOINTEGRALHEIGHT, as without it.
pub(super) fn combo_drop_height(room: i32, count: i32, item_height: i32, integral: bool, min_visible: Option<i32>) -> i32 {
    if let Some(rows) = min_visible.filter(|_| integral && count > 0) {
        return count.min(rows) * item_height + 2;
    }
    let fit = combo_list_rows(room, 2, item_height);
    if count == 0 {
        return if integral { fit * item_height + 2 } else { room };
    }
    if integral { count.min(fit) * item_height + 2 } else { (count * item_height + 2).min(room) }
}

/// A combo box's CB_GETMINVISIBLE: with comctl32 6 (a themed program)
/// the rows its list drops at most, 30 unless CB_SETMINVISIBLE said
/// otherwise; None without it (comctl32 5's combo answers 0, #938).
fn combo_min_visible(ctx: &ApiContext, hwnd: u32) -> Option<i32> {
    if !crate::win32::uxtheme::themed(ctx) {
        return None;
    }
    let set = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.control.min_visible);
    Some(if set > 0 { set } else { 30 })
}

/// Drop a combo box's list (CB_SHOWDROPDOWN TRUE, F4, or `pressed`: a
/// press on its button), as Windows does (#861: the MIRROR guest's
/// "combo boxes", run 50367855888, and scripts/windows-oracle/
/// combo861.c, run 50479193008): the combo's parent hears CBN_DROPDOWN;
/// the list selects the item the edit's text starts, which the edit
/// then shows whole (a CBS_DROPDOWNLIST's scrolls to its selection), is
/// asked LB_GETITEMHEIGHT and LB_GETCOUNT, put under the field (over
/// it, with no room left on the screen below) above every window, and
/// shown without being activated (WM_SHOWWINDOW). Then it is told to
/// follow the pointer (0x01AE) and has the mouse capture; after a press
/// the combo has the capture until the button is let go or moves into
/// the list. The focus stays where it is, and nothing waits here: the
/// list's procedure takes the pointer from the program's message loop,
/// and the combo the keys.
fn combo_drop(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, pressed: bool) {
    let list = list_of(ctx, hwnd);
    let Some((style, dropped)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.control.dropped)) else {
        return;
    };
    // (A CBS_SIMPLE combo's list is always there.)
    if list == hwnd || style & 3 == CBS_SIMPLE || dropped {
        return;
    }
    notify_parent(ctx, memory, hwnd, CBN_DROPDOWN);
    if !user::is_window(ctx, hwnd) || !user::is_window(ctx, list) {
        return;
    }
    if edit_of(ctx, hwnd) != 0 {
        combo_list_follows_edit(ctx, memory, hwnd, true);
    } else {
        let selected = part_send(ctx, memory, list, 0x0188, 0, 0) as i32;
        part_send(ctx, memory, list, 0x0197, selected.max(0) as u32, 0);
    }
    // (A variable one's: its first item's, #997: five items, the first
    // 10 high, drop 52 high whatever the others.)
    let item_height = match part_send(ctx, memory, list, 0x01A1, 0, 0) as i32 {
        h if h > 0 => h,
        _ => combo_list_item_height(ctx, hwnd),
    };
    let count = part_send(ctx, memory, list, 0x018B, 0, 0) as i32;
    // (Its size now: the VCL gives its combo boxes the height of the rows
    // to drop as it hears CBN_DROPDOWN, #2798.)
    let (width, room) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| (dropped_width(w), w.control.drop_height));
    let height = combo_drop_height(room, count, item_height, style & CBS_NOINTEGRALHEIGHT == 0, combo_min_visible(ctx, hwnd));
    let closed = combo_closed_height(ctx, hwnd);
    let (sx, sy) = user::window_screen_origin(&ctx.shared.borrow().gui, hwnd);
    let screen = ctx.shared.borrow().gui.screen.1 as i32;
    // (Windows, a combo at 718 of a screen 768 high: the list's bottom
    // is the combo's top; a list too high for either side starts at
    // the top of the screen: 642 high under a combo at 250, #938.)
    let top = if sy + closed + height > screen { (sy - height).max(0) } else { sy + closed };
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(w) = shared.gui.window_mut(hwnd) {
            w.control.dropped = true;
            w.control.pressed = pressed;
        }
        // The list keeps the selection it drops with, for a drop that
        // is cancelled.
        if let Some(w) = shared.gui.window_mut(list) {
            w.control.dropped = true;
            w.control.pressed = false;
            w.control.drop_selected = w.control.selected;
        }
    }
    // HWND_TOPMOST (its ex style is 88 once dropped), SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, list, 0xFFFF_FFFF, sx, top, width, height, 0x10);
    fit_list_scroll_bar(ctx, memory, list);
    // (The top row it scrolled to holds for the rows it has now.)
    let shown = ctx.shared.borrow().gui.window(list).map_or(0, |w| w.control.top);
    list_message(ctx, memory, list, 0x0197, shown as u32, 0, true);
    // SW_SHOWNA
    user::show_window(ctx, memory, list, 8);
    if pressed {
        ctx.shared.borrow_mut().gui.capture = hwnd;
    } else {
        part_send(ctx, memory, list, LBCB_STARTTRACK, 0, 0);
    }
    redraw(ctx, list);
    redraw(ctx, hwnd);
}

/// Close a combo box's dropped list, with the item it shows chosen
/// (`accept`: a release on an item, Enter, F4, the capture taken from
/// the list) or not (CB_SHOWDROPDOWN FALSE, a press outside it, Escape,
/// the focus gone). As Windows closes it (#861, runs 50367855888 and
/// 50479193008): the combo's parent hears CBN_SELENDOK (9) or
/// CBN_SELENDCANCEL (10); the list is told to stop following the pointer
/// (0x01AF: cancelled, wParam 0, it has the selection it dropped with
/// again), loses the capture (WM_CAPTURECHANGED) and is hidden
/// (WM_SHOWWINDOW); the edit shows the selected item, selected whole;
/// the parent hears CBN_CLOSEUP (8), and then CBN_SELCHANGE (1) when the
/// list chose (`chose`: a release on an item) or the item is another
/// than the last the parent heard of.
fn combo_close(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, accept: bool, chose: bool) {
    let list = list_of(ctx, hwnd);
    {
        let mut shared = ctx.shared.borrow_mut();
        match shared.gui.window_mut(hwnd) {
            Some(w) if w.control.dropped => {
                w.control.dropped = false;
                w.control.pressed = false;
            }
            _ => return,
        }
    }
    let before = ctx.shared.borrow().gui.window(list).map_or(-1, |w| w.control.drop_selected);
    notify_parent(ctx, memory, hwnd, if accept { CBN_SELENDOK } else { CBN_SELENDCANCEL });
    part_send(ctx, memory, list, LBCB_ENDTRACK, u32::from(accept), 0);
    let captured = {
        let mut shared = ctx.shared.borrow_mut();
        let captured = shared.gui.capture;
        if captured == list || captured == hwnd {
            shared.gui.capture = 0;
        }
        captured
    };
    if captured == list {
        part_send(ctx, memory, list, user::WM_CAPTURECHANGED, 0, 0);
    }
    user::show_window(ctx, memory, list, 0);
    if !user::is_window(ctx, hwnd) {
        return;
    }
    let selected = ctx.shared.borrow().gui.window(list).map_or(-1, |w| w.control.selected);
    let edit = edit_of(ctx, hwnd);
    // (An edit whose text is no item's keeps it.)
    if edit == 0 || selected >= 0 {
        combo_show_selected(ctx, memory, hwnd);
        if edit != 0 {
            part_send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
        }
    }
    notify_parent(ctx, memory, hwnd, CBN_CLOSEUP);
    if accept && selected >= 0 && (chose || selected != before) {
        notify_parent(ctx, memory, hwnd, CBN_SELCHANGE);
        // (And the edit shows the item again, after the parent heard.)
        if edit != 0 && user::is_window(ctx, edit) {
            combo_show_selected(ctx, memory, hwnd);
            part_send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
        }
    }
    redraw(ctx, hwnd);
}

/// The item of a list box under `y` of its client area (-1: none).
pub(super) fn lb_row_at(window: &crate::win32::GuestWindow, y: i32) -> i32 {
    if y < 0 { -1 } else { lb_item_from_point(window, y) }
}

/// The pointer in a combo box's dropped list (#861, scripts/
/// windows-oracle/combo861.c, run 50479193008): the item under it is the
/// selection as it moves or is pressed there, and a CBS_DROPDOWNLIST's
/// field shows it, with nobody told; a press in the list and a release
/// on an item chooses it (LBN_SELCHANGE to the combo, which closes the
/// list); a release with no press in the list before it is nothing (the
/// press that dropped the list, let go on the combo's button); a press
/// on the list's scroll bar scrolls it; a press anywhere else closes the
/// list with nothing chosen, and goes no further.
pub(super) fn combo_list_tracks(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, combo: u32, msg: u32, lparam: u32) -> u32 {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else { return 0 };
    let (x, y) = (lo(lparam), hi(lparam));
    let (cw, ch) = client_size(&window);
    let (left, top, _, _) = user::nc_insets(&window);
    let inside = (0..cw).contains(&x) && (0..ch).contains(&y);
    let in_window = (0..window.width).contains(&(x + left)) && (0..window.height).contains(&(y + top));
    let row = if inside { lb_row_at(&window, y) } else { -1 };
    let press = matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK);
    match msg {
        user::WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if inside => {
            if press {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.capture = hwnd;
                if let Some(w) = shared.gui.window_mut(hwnd) {
                    w.control.pressed = true;
                }
            }
            if row >= 0 && row != window.control.selected {
                list_message(ctx, memory, hwnd, 0x0186, row as u32, 0, true);
                if edit_of(ctx, combo) == 0 {
                    combo_show_selected(ctx, memory, combo);
                }
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if in_window => {
            if user::nc_hit_test(&window, x + left, y + top) == user::HTVSCROLL {
                let (sx, sy) = user::window_screen_origin(&ctx.shared.borrow().gui, hwnd);
                def_window_proc(ctx, memory, hwnd, user::WM_NCLBUTTONDOWN, user::HTVSCROLL as u32, make_long(sx + x + left, sy + y + top));
                if combo_dropped(ctx, combo) {
                    ctx.shared.borrow_mut().gui.capture = hwnd;
                }
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => combo_close(ctx, memory, combo, false, false),
        user::WM_LBUTTONUP => {
            let pressed = ctx.shared.borrow_mut().gui.window_mut(hwnd).is_some_and(|w| std::mem::take(&mut w.control.pressed));
            if pressed && row >= 0 {
                // (The list lets the mouse go, then tells the combo.)
                let mut shared = ctx.shared.borrow_mut();
                if shared.gui.capture == hwnd {
                    shared.gui.capture = 0;
                }
                drop(shared);
                send(ctx, memory, combo, WM_COMMAND, make_long(COMBO_LIST_ID as i32, LBN_SELCHANGE as i32), hwnd);
            }
        }
        _ => {}
    }
    0
}



/// A key or a character moved the selection to item `next`.
///
/// Windows (#861, run 50479193008): the parent hears CBN_SELCHANGE of a
/// dropped list's item, which a cancelled drop then keeps; with the list
/// closed, CBN_SELENDOK first (and the list 0x01AF). The edit shows the
/// item after the parent heard of it (GetWindowText in CBN_SELCHANGE is
/// the old text; a CBS_DROPDOWNLIST's is the item's).
fn combo_go(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, next: i32) {
    let (list, edit, dropped) = (list_of(ctx, hwnd), edit_of(ctx, hwnd), combo_dropped(ctx, hwnd));
    part_send(ctx, memory, list, 0x0186, next as u32, 0);
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
        w.control.drop_selected = w.control.selected;
    }
    if edit == 0 {
        combo_show_selected(ctx, memory, hwnd);
    }
    if !dropped {
        notify_parent(ctx, memory, hwnd, CBN_SELENDOK);
        part_send(ctx, memory, list, LBCB_ENDTRACK, 1, 0);
    }
    notify_parent(ctx, memory, hwnd, CBN_SELCHANGE);
    if edit != 0 && user::is_window(ctx, edit) {
        combo_show_selected(ctx, memory, hwnd);
        part_send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
    }
}

/// The character `unit` typed in a drop-down list at `now` (milliseconds):
/// the parent hears of an item found, the one selected too.
pub(super) fn combo_char(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, unit: u16, now: u64) {
    if let Some(item) = list_keys::typed_item(ctx, list_of(ctx, hwnd), unit, now) {
        combo_go(ctx, memory, hwnd, item);
    }
}

pub(super) fn combo_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    ensure_combo_parts(ctx, memory, hwnd, msg);
    // (A ComboBoxEx32's Edit is this ComboBox's child and tells it what
    // happens to it; the control takes that here, #2362.)
    if msg == WM_COMMAND {
        if let Some(ex) = super::combo_ex_inner::edit_holder(ctx, lparam) {
            super::combo_ex::edit_says(ctx, memory, ex, wparam >> 16);
            return 0;
        }
    }
    // Its items and selection are its list window's (#861): CB_* go on
    // to it as LB_*, sent, as Windows' combo sends them (a program that
    // subclassed the list sees them).
    let list = list_of(ctx, hwnd);
    let edit = edit_of(ctx, hwnd);
    let dropped = combo_dropped(ctx, hwnd);
    let pressed = dropped && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.pressed);
    // Map CB_* to LB_* equivalents.
    let mapped = match msg {
        0x0143 => Some(0x0180),
        0x014A => Some(0x0181),
        0x0144 => Some(0x0182),
        0x014B => Some(0x0184),
        0x014E => Some(0x0186),
        0x0147 => Some(0x0188),
        0x0148 => Some(0x0189),
        0x0149 => Some(0x018A),
        0x0146 => Some(0x018B),
        0x014D => Some(0x018C),
        0x014C => Some(0x018F),
        0x0158 => Some(0x01A2),
        0x0150 => Some(0x0199),
        0x0151 => Some(0x019A),
        // CB_DIR: its list's LB_DIR (#1566).
        0x0145 => Some(0x018D),
        _ => None,
    };
    if let Some(lb) = mapped {
        if list == hwnd {
            return u32::MAX;
        }
        if lb == 0x0186 {
            return combo_select(ctx, memory, hwnd, wparam);
        }
        // (A ComboBoxEx32's ComboBox has no strings to find: CB_ERR to
        // CB_FINDSTRING, CB_FINDSTRINGEXACT, CB_SELECTSTRING, #2362.)
        // (Nor texts of its own: CB_GETLBTEXT and CB_GETLBTEXTLEN are
        // the item's text and its length, as the control answers them;
        // cbex2423.c, #2423.)
        if let Some(ex) = super::combo_ex_inner::holder(ctx, hwnd) {
            match lb {
                0x018C | 0x018F | 0x01A2 => return u32::MAX,
                0x0189 | 0x018A => return super::combo_ex::item_text(ctx, memory, ex, lb == 0x0189, wparam, crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1),
                // (Its items going: WM_DELETEITEM of each to the control.)
                0x0182 | 0x0184 => super::combo_ex_draw::deleting(ctx, memory, hwnd, lb == 0x0184, wparam),
                _ => {}
            }
        }
        // (Its parameters whole beside the LB_* message, where the list
        // finds its lParam by its place, #2365.)
        let whole = [u64::from(lb), crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).0, crate::win32::x64::message_lparam(ctx, msg, wparam, lparam)];
        let result = crate::win32::x64::with_whole(ctx, &whole, || part_send(ctx, memory, list, lb, wparam, lparam));
        // (An item added to a variable owner-drawn combo: its list asks
        // the combo's parent how high it is, #941, #997.)
        match lb {
            // CB_RESETCONTENT: the field is empty too.
            0x0184 => combo_show_selected(ctx, memory, hwnd),
            // CB_SELECTSTRING: the field shows the item found.
            0x018C if result != u32::MAX => combo_show_selected(ctx, memory, hwnd),
            _ => {}
        }
        return result;
    }
    match msg {
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            combo_paint(ctx, memory, hwnd, hdc);
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // (The focus is its edit's, when it has one.)
            set_focus(ctx, memory, if edit != 0 { edit } else { hwnd });
            // A drop-down combo box with an edit field (CBS_DROPDOWN) drops
            // its list from the button only: the field takes typing.
            let width = ctx.shared.borrow().gui.window(hwnd).map(|w| client_size(w).0).unwrap_or(0);
            let x = (lparam & 0xFFFF) as i16 as i32;
            let on_field = window_style(ctx, hwnd) & 0x3 == 2 && x < width - 2 - user::SCROLL_SIZE;
            if dropped {
                // (A press the dropped list did not take: Windows closes
                // the list with CBN_SELENDOK.)
                combo_close(ctx, memory, hwnd, true, false);
            } else if window_style(ctx, hwnd) & 0x3 != 1 && !on_field {
                combo_drop(ctx, memory, hwnd, true);
            }
            redraw(ctx, hwnd);
            0
        }
        // The press that dropped the list (#861, run 50479193008): the
        // combo has the capture while the button is down. Moved into
        // the list, it lets the capture go and gives the list the press
        // (WM_LBUTTONDOWN), which follows the pointer from there; let go
        // on the combo, the list is told to follow the pointer (0x01AE)
        // and stays dropped; the capture taken away closes the list.
        WM_MOUSEMOVE | WM_LBUTTONUP | user::WM_CAPTURECHANGED if pressed => {
            let over_list = msg == WM_MOUSEMOVE && {
                let shared = ctx.shared.borrow();
                let (sx, sy) = user::window_screen_origin(&shared.gui, hwnd);
                let (cl, ct, _, _) = shared.gui.window(hwnd).map(user::nc_insets).unwrap_or_default();
                let (px, py) = (sx + cl + lo(lparam), sy + ct + hi(lparam));
                user::window_screen_rect(&shared.gui, list).contains(px, py)
            };
            if msg == WM_MOUSEMOVE && !over_list {
                return 0;
            }
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.pressed = false;
            }
            // (The capture was taken already: whoever has it now keeps
            // it, the combo too when SetCapture named it again, #940.)
            if msg == user::WM_CAPTURECHANGED {
                let now = ctx.shared.borrow().gui.capture;
                combo_close(ctx, memory, hwnd, false, false);
                if now != 0 && user::is_window(ctx, now) {
                    ctx.shared.borrow_mut().gui.capture = now;
                }
                return 0;
            }
            // (Let go on the combo, the list follows the edit again.)
            if msg == WM_LBUTTONUP {
                combo_list_follows_edit(ctx, memory, hwnd, true);
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
                    w.control.drop_selected = w.control.selected;
                }
            }
            let held = {
                let mut shared = ctx.shared.borrow_mut();
                let held = shared.gui.capture == hwnd;
                if held {
                    shared.gui.capture = 0;
                }
                held
            };
            if held {
                send(ctx, memory, hwnd, user::WM_CAPTURECHANGED, 0, 0);
            }
            if !combo_dropped(ctx, hwnd) {
                return 0;
            }
            if msg == WM_LBUTTONUP {
                part_send(ctx, memory, list, LBCB_STARTTRACK, 0, 0);
            } else {
                let (px, py) = {
                    let shared = ctx.shared.borrow();
                    let (sx, sy) = user::window_screen_origin(&shared.gui, hwnd);
                    let (cl, ct, _, _) = shared.gui.window(hwnd).map(user::nc_insets).unwrap_or_default();
                    let (lx, ly) = user::window_screen_origin(&shared.gui, list);
                    let (ll, lt, _, _) = shared.gui.window(list).map(user::nc_insets).unwrap_or_default();
                    (sx + cl + lo(lparam) - lx - ll, sy + ct + hi(lparam) - ly - lt)
                };
                part_send(ctx, memory, list, WM_LBUTTONDOWN, 1, make_long(px, py));
            }
            0
        }
        // Typing is its edit's (#861); a drop-down list goes to the item
        // that begins with what is typed (#2953).
        WM_CHAR => {
            if edit != 0 {
                part_send(ctx, memory, edit, msg, wparam, lparam);
            } else {
                let (unit, now) = (edit_layout::char_unit(ctx, hwnd, wparam), ctx.shared.borrow().ticks());
                combo_char(ctx, memory, hwnd, unit, now);
            }
            0
        }
        WM_KEYDOWN => {
            match wparam {
                // F4 drops the list, and closes it with its item chosen
                // as Enter does; Escape closes it with none.
                0x73 if !dropped => combo_drop(ctx, memory, hwnd, false),
                0x73 | 0x0D if dropped => combo_close(ctx, memory, hwnd, true, false),
                0x1B if dropped => combo_close(ctx, memory, hwnd, false, false),
                0x26 | 0x28 => {
                    let (selected, count) = ctx
                        .shared
                        .borrow()
                        .gui
                        .window(list)
                        .map(|w| (w.control.selected, w.control.items.len() as i32))
                        .unwrap_or((-1, 0));
                    let next = (selected + if wparam == 0x26 { -1 } else { 1 }).clamp(0, count - 1);
                    if next != selected && count > 0 {
                        combo_go(ctx, memory, hwnd, next);
                    }
                }
                // (With an edit field the other keys are the edit's.)
                _ if edit == 0 => {
                    let (selected, next) = ctx.shared.borrow().gui.window(list).map_or((-1, None), |w| (w.control.selected, list_keys::key_target(w, wparam)));
                    if let Some(next) = next.filter(|&next| next != selected) {
                        combo_go(ctx, memory, hwnd, next);
                    }
                }
                _ => {}
            }
            0
        }
        // Its text is its edit's: WM_SETTEXT, WM_GETTEXT and
        // WM_GETTEXTLENGTH go on to it, as Windows' combo sends them
        // (#861); CB_GETEDITSEL, CB_LIMITTEXT and CB_SETEDITSEL as
        // EM_GETSEL, EM_LIMITTEXT and EM_SETSEL.
        WM_SETTEXT | WM_GETTEXT | WM_GETTEXTLENGTH if edit != 0 => part_send(ctx, memory, edit, msg, wparam, lparam),
        0x0140 if edit != 0 => part_send(ctx, memory, edit, 0x00B0, wparam, lparam),
        0x0141 if edit != 0 => {
            part_send(ctx, memory, edit, 0x00C5, wparam, 0);
            1
        }
        0x0142 if edit != 0 => {
            let end = |value: u32| if value == 0xFFFF { u32::MAX } else { value };
            part_send(ctx, memory, edit, 0x00B1, end(lparam & 0xFFFF), end(lparam >> 16));
            1
        }
        // Its edit and list ask their colours of the combo's parent.
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            if parent != 0 { send(ctx, memory, parent, msg, wparam, lparam) } else { def_window_proc(ctx, memory, hwnd, msg, wparam, lparam) }
        }
        // Its edit says what happens to it: the focus (the text is
        // selected whole, CBN_SETFOCUS; gone, `combo_lost_focus`), and
        // typing (CBN_EDITUPDATE, CBN_EDITCHANGE, and the list follows).
        WM_COMMAND if lparam == edit && edit != 0 => {
            match wparam >> 16 {
                // (Its themed border shows the focus: painted again.)
                EN_SETFOCUS => {
                    part_send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
                    notify_parent(ctx, memory, hwnd, CBN_SETFOCUS);
                    redraw(ctx, hwnd);
                }
                EN_KILLFOCUS => {
                    combo_lost_focus(ctx, memory, hwnd);
                    redraw(ctx, hwnd);
                }
                EN_UPDATE => notify_parent(ctx, memory, hwnd, CBN_EDITUPDATE),
                EN_CHANGE => {
                    notify_parent(ctx, memory, hwnd, CBN_EDITCHANGE);
                    combo_list_follows_edit(ctx, memory, hwnd, false);
                }
                _ => {}
            }
            0
        }
        // (A ComboBoxEx32's ComboBox, a drop-down list with no strings:
        // CB_ERR, nothing set; cbex2362.c, #2362.)
        WM_SETTEXT if super::combo_ex_inner::holder(ctx, hwnd).is_some() => u32::MAX,
        // (Its text is its selected item's data, the control's record's
        // address, a pointer's bytes: cbex2423.c, #2423. A buffer with
        // room for it gets it whole; a smaller one what fits, where
        // Windows' two kinds of ComboBox differ.)
        WM_GETTEXT | WM_GETTEXTLENGTH if super::combo_ex_inner::holder(ctx, hwnd).is_some() => {
            let data = ctx.shared.borrow().gui.window(list).and_then(|w| usize::try_from(w.control.selected).ok().and_then(|at| w.control.items.get(at)).map(|item| item.1));
            let (size, buffer) = (memory.ptr_size(), crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1);
            match data {
                Some(data) if msg == WM_GETTEXT => {
                    let fits = size.min(wparam);
                    let _ = memory.write_bytes_at(buffer, &data.to_le_bytes()[..fits as usize]);
                    fits
                }
                Some(_) => size,
                None => {
                    if msg == WM_GETTEXT && wparam != 0 {
                        let _ = crate::win32::write_cstr_at(memory, buffer, &[]);
                    }
                    0
                }
            }
        }
        // (And every WM_CTLCOLOR* it is sent goes on to the control.)
        0x0132..=0x0138 if super::combo_ex_inner::holder(ctx, hwnd).is_some() => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            send(ctx, memory, parent, msg, wparam, lparam)
        }
        // (Its list's WM_DELETEITEM: the control hears it as the
        // ComboBox's.)
        super::combo_ex_draw::WM_DELETEITEM if super::combo_ex_inner::holder(ctx, hwnd).is_some() => {
            super::combo_ex_draw::pass_delete(ctx, memory, hwnd, crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1)
        }
        0x0141 if super::combo_ex_inner::holder(ctx, hwnd).is_some() => u32::MAX,
        WM_SETTEXT => {
            // (A W caller's text whole, #677; at its whole address, #2076.)
            let units = crate::win32::unicode::text_units(ctx, &crate::win32::read_cstr_at(memory, crate::win32::x64::message_lparam(ctx, msg, wparam, lparam)));
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                set_edit_units(w, units);
            }
            redraw(ctx, hwnd);
            1
        }
        WM_GETTEXT => {
            let (text, units) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| (w.text.clone(), edit_units(w)))
                .unwrap_or_default();
            if wparam == 0 {
                return 0;
            }
            let (mut text, mut units) = (text, units);
            text.truncate(wparam as usize - 1);
            units.truncate(text.len());
            let _ = crate::win32::write_cstr_at(memory, crate::win32::x64::message_lparam(ctx, msg, wparam, lparam), &text);
            // (The UTF-16 text for a W caller, #677.)
            crate::win32::unicode::wide_reply(ctx, &text, &units);
            text.len() as u32
        }
        WM_GETTEXTLENGTH => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.text.len() as u32)
            .unwrap_or(0),
        0x0140 => 0,
        // CB_SETITEMHEIGHT -1: the field's height; the combo closes to it
        // (#569).
        0x0153 if wparam as i32 == -1 => {
            let height = lparam as i32;
            if !(1..32768).contains(&height) {
                return u32::MAX; // CB_ERR
            }
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.field_height = height;
            }
            fit_combo_to_field(ctx, memory, hwnd);
            // (A CBS_SIMPLE one keeps its size: its edit is as high as
            // the field, its list has what is under it; cbex2362.c's
            // simple ComboBox, its field set 16 high: the edit 240 x 16,
            // the list from 22 down, #2362.)
            if window_style(ctx, hwnd) & 3 == CBS_SIMPLE {
                let closed = combo_closed_height(ctx, hwnd);
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.drop_height = (w.height - closed).max(0);
                }
                place_combo_edit(ctx, memory, hwnd);
                place_combo_list(ctx, memory, hwnd);
            }
            0
        }
        WM_SETFONT => {
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            // (The list gets the font too, and both find their places
            // again: #861.)
            combo_close(ctx, memory, hwnd, false, false);
            if edit != 0 {
                part_send(ctx, memory, edit, WM_SETFONT, wparam, lparam);
            }
            if list != hwnd {
                part_send(ctx, memory, list, WM_SETFONT, wparam, lparam);
            }
            sync_combo_list_font(ctx, hwnd);
            fit_combo_to_field(ctx, memory, hwnd);
            place_combo_edit(ctx, memory, hwnd);
            place_combo_list(ctx, memory, hwnd);
            0
        }
        user::WM_SIZE => {
            combo_close(ctx, memory, hwnd, false, false);
            // A CBS_SIMPLE combo's list has what is under the field.
            if window_style(ctx, hwnd) & 3 == CBS_SIMPLE {
                let closed = combo_closed_height(ctx, hwnd);
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.drop_height = (w.height - closed).max(0);
                }
            }
            place_combo_edit(ctx, memory, hwnd);
            place_combo_list(ctx, memory, hwnd);
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // Its edit and list are enabled and disabled with it.
        WM_ENABLE => {
            if edit != 0 {
                user::enable_window(ctx, memory, edit, wparam != 0);
            }
            if list != hwnd {
                user::enable_window(ctx, memory, list, wparam != 0);
            }
            redraw(ctx, hwnd);
            0
        }
        // A CBS_SIMPLE combo's list (its child) chose an item: the field
        // shows it, and the combo's parent hears of it.
        WM_COMMAND if lparam == list && list != hwnd => {
            match wparam >> 16 {
                // (A dropped list chose its item, or lost the mouse:
                // the combo closes it, the item chosen.)
                LBN_SELCHANGE | LBN_SELCANCEL if dropped => combo_close(ctx, memory, hwnd, true, true),
                LBN_SELCHANGE => {
                    combo_show_selected(ctx, memory, hwnd);
                    notify_parent(ctx, memory, hwnd, CBN_SELCHANGE);
                }
                LBN_DBLCLK => notify_parent(ctx, memory, hwnd, CBN_DBLCLK),
                _ => {}
            }
            0
        }
        // Its list goes with it (a drop-down's is no child of its).
        user::WM_NCDESTROY => {
            if list != hwnd {
                user::destroy_window(ctx, memory, list);
            }
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // CB_SETITEMHEIGHT of a variable one's item (#997: returns 0).
        0x0153 if window_style(ctx, hwnd) & CBS_OWNERDRAWVARIABLE != 0 && list != hwnd => part_send(ctx, memory, list, 0x01A0, wparam, lparam),
        // CB_SETITEMHEIGHT of the rows (#941).
        0x0153 => {
            set_combo_rows(ctx, memory, hwnd, lparam as i32);
            1
        }
        0x0141 | 0x0142 | 0x0155 => 1,
        // The wheel (#941, user940.c, run 50496517569): over a closed
        // combo it is the Down or Up key (an item a notch), sent to its
        // edit or itself; a dropped one hands it to its list, which does
        // nothing with it.
        0x020A if style_kind(ctx, hwnd) != CBS_SIMPLE => {
            if dropped {
                if list != hwnd {
                    part_send(ctx, memory, list, 0x020A, wparam, lparam);
                }
                return 0;
            }
            let delta = (wparam >> 16) as u16 as i16 as i32;
            let notches = if delta == 0 { 0 } else { (delta.abs() / 120).max(1) };
            let key = if delta < 0 { 0x28 } else { 0x26 };
            for _ in 0..notches {
                send(ctx, memory, if edit != 0 { edit } else { hwnd }, WM_KEYDOWN, key, 0);
            }
            0
        }
        // CB_GETITEMHEIGHT: the list's rows (#546); -1, the field's (#569).
        // A variable one's, each item's (#997: LB_ERR past its items).
        0x0154 if wparam as i32 == -1 => combo_field_height(ctx, hwnd) as u32,
        0x0154 if window_style(ctx, hwnd) & CBS_OWNERDRAWVARIABLE != 0 && list != hwnd => part_send(ctx, memory, list, 0x01A1, wparam, 0),
        0x0154 => combo_list_item_height(ctx, hwnd) as u32,
        // CB_SHOWDROPDOWN, CB_GETDROPPEDSTATE.
        0x014F => {
            if wparam != 0 {
                combo_drop(ctx, memory, hwnd, false);
            } else {
                combo_close(ctx, memory, hwnd, false, false);
            }
            1
        }
        0x0157 => u32::from(dropped),
        // CB_GETDROPPEDCONTROLRECT: the combo as high as it was made
        // (its field and the room under it); with comctl32 6 and items,
        // its field and the list it drops (#938, run 50496517569).
        0x0152 => {
            // (The RECT whole, before the list is asked, Round 20 of #2028.)
            let out = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            let mut rect = user::window_screen_rect(&ctx.shared.borrow().gui, hwnd);
            let (style, room) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| (w.style, w.control.drop_height));
            let count = if list != hwnd { part_send(ctx, memory, list, 0x018B, 0, 0) as i32 } else { 0 };
            let integral = style & CBS_NOINTEGRALHEIGHT == 0;
            rect.bottom += match combo_min_visible(ctx, hwnd) {
                Some(_) if integral && count > 0 && style & 3 != CBS_SIMPLE => combo_drop_height(room, count, combo_list_item_height(ctx, hwnd), integral, combo_min_visible(ctx, hwnd)),
                _ => room,
            };
            let _ = gdi::write_rect_at(memory, out, rect);
            1
        }
        // CB_SETMINVISIBLE, CB_GETMINVISIBLE: comctl32 6's (#938); its
        // version 5 answers 0 and keeps nothing.
        0x1701 => match combo_min_visible(ctx, hwnd) {
            Some(_) if wparam as i32 > 0 => {
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.min_visible = wparam as i32;
                }
                1
            }
            _ => 0,
        },
        0x1702 => combo_min_visible(ctx, hwnd).map_or(0, |rows| rows as u32),
        // The focus is its edit's; a CBS_DROPDOWNLIST keeps it, and its
        // parent hears CBN_SETFOCUS and, when it goes, CBN_SELENDCANCEL
        // and CBN_KILLFOCUS (#861).
        // (A ComboBoxEx32's ComboBox, whose child the control's Edit is:
        // the focus gone to that child it still has, and getting it back
        // tells nobody, #2362.)
        WM_SETFOCUS => {
            if edit != 0 {
                set_focus(ctx, memory, edit);
            } else if !super::combo_ex_inner::has_focus(ctx, hwnd, true) {
                notify_parent(ctx, memory, hwnd, CBN_SETFOCUS);
            }
            redraw(ctx, hwnd);
            0
        }
        WM_KILLFOCUS => {
            if edit == 0 && !is_own_child(ctx, hwnd, wparam) {
                super::combo_ex_inner::has_focus(ctx, hwnd, false);
                combo_lost_focus(ctx, memory, hwnd);
            }
            redraw(ctx, hwnd);
            0
        }
        // (Enter and Escape are a dropped list's, not the dialog's.)
        WM_GETDLGCODE => 0x1 | 0x80 | if dropped && matches!(wparam, 0x0D | 0x1B) { 0x4 } else { 0 },
        // WM_SETREDRAW is the combo box's own (ComboBoxEx32's too): its
        // WS_VISIBLE stays, where DefWindowProc's takes it (#2303,
        // vis2303.c `controls`).
        crate::win32::user::WM_SETREDRAW => 0,
        // CB_GETDROPPEDWIDTH and CB_SETDROPPEDWIDTH: the width asked for,
        // or the combo's when that is more; 0 leaves it, a CBS_SIMPLE
        // combo has none (CB_ERR).
        CB_GETDROPPEDWIDTH | CB_SETDROPPEDWIDTH => {
            if msg == CB_SETDROPPEDWIDTH && wparam != 0 {
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.dropped_width = wparam as i32;
                }
            }
            let shared = ctx.shared.borrow();
            shared.gui.window(hwnd).filter(|w| w.style & 3 != CBS_SIMPLE).map_or(u32::MAX, |w| dropped_width(w) as u32)
        }
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
