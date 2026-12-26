//! An owner-drawn drop-down-list combo box's field, drawn by its parent
//! (#2187). As Windows does it (`scripts/windows-oracle/combo2187.c`, run
//! 51801262458, testdata/combo2187-windows.txt; and combo861.c), each
//! time the combo paints, a CBS_DROPDOWNLIST with CBS_OWNERDRAWFIXED or
//! CBS_OWNERDRAWVARIABLE sends its parent WM_DRAWITEM (wParam its id):
//!
//! - ODT_COMBOBOX, the combo's id, itemID the selected item (-1: none),
//!   ODA_DRAWENTIRE, hwndItem the combo box;
//! - itemState ODS_COMBOBOXEDIT, with ODS_FOCUS | ODS_SELECTED while the
//!   combo has the focus, ODS_DISABLED while it is disabled;
//! - rcItem 3, 3 to the button's left (3 + its width) and 3 above the
//!   bottom: the field the parent measured (WM_MEASUREITEM of item -1);
//! - itemData the item's data, whole; with no selection all ones
//!   (CB_ERR as a pointer);
//! - the DC clipped to rcItem, OPAQUE, the colours of the text and
//!   background COLOR_WINDOWTEXT on COLOR_WINDOW, COLOR_HIGHLIGHTTEXT on
//!   COLOR_HIGHLIGHT with the focus, COLOR_WINDOWTEXT on COLOR_BTNFACE
//!   disabled.
//!
//! A CBS_DROPDOWN's (with its edit) sends nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ODT_COMBOBOX: u32 = 3;
const ODA_DRAWENTIRE: u32 = 1;
const ODS_SELECTED: u32 = 0x0001;
const ODS_DISABLED: u32 = 0x0004;
const ODS_FOCUS: u32 = 0x0010;
const ODS_COMBOBOXEDIT: u32 = 0x1000;

/// Whether `window`'s field is its parent's to draw: an owner-drawn
/// CBS_DROPDOWNLIST.
pub(super) fn owner_draws_field(window: &crate::win32::GuestWindow) -> bool {
    window.style & 3 == 3 && window.style & (CBS_OWNERDRAWFIXED | CBS_OWNERDRAWVARIABLE) != 0
}

/// itemState and the DC's text and background colours (system colour
/// indices) for a field with the focus or disabled.
pub(super) fn field_state(focused: bool, disabled: bool) -> (u32, u32, u32) {
    if disabled {
        (ODS_COMBOBOXEDIT | ODS_DISABLED, 8, 15)
    } else if focused {
        (ODS_COMBOBOXEDIT | ODS_FOCUS | ODS_SELECTED, 14, 13)
    } else {
        (ODS_COMBOBOXEDIT, 8, 5)
    }
}

/// The field's rcItem in a combo box `width` wide whose closed part is
/// `height` high.
pub(super) fn field_rect(width: i32, height: i32) -> Rect {
    Rect::new(3, 3, width - 3 - user::SCROLL_SIZE, height - 3)
}

/// WM_DRAWITEM of the field of `hwnd` (`height` its closed height) to
/// its parent, on `hdc`, the DC set up as Windows sets it and restored
/// after.
pub(super) fn draw_owner_field(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, height: i32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    if window.parent == 0 {
        return;
    }
    let (width, _) = client_size(&window);
    // (A ComboBoxEx32's ComboBox has the focus while the control's Edit,
    // its child, has it: cbex2362.c's itemState 1011, #2423.)
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    let focused = focus == hwnd || (focus != 0 && super::combo_ex_inner::holder(ctx, hwnd).is_some_and(|ex| edit_of(ctx, ex) == focus));
    let (state, text, background) = field_state(focused, window.disabled);
    let list = list_of(ctx, hwnd);
    let x64 = ctx.shared.borrow().x64;
    let (item, data) = {
        let shared = ctx.shared.borrow();
        let selected = shared.gui.window(list).map_or(-1, |w| w.control.selected);
        let data = shared.gui.window(list).and_then(|w| usize::try_from(selected).ok().and_then(|at| w.control.items.get(at)).map(|item| item.1));
        match data {
            Some(data) => (selected as u32, data),
            None => (u32::MAX, if x64 { u64::MAX } else { u64::from(u32::MAX) }),
        }
    };
    let rect = field_rect(width, height);
    let gdi_call = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    };
    let saved = gdi_call(memory, "SaveDC", &[hdc]);
    gdi_call(memory, "IntersectClipRect", &[hdc, rect.left as u32, rect.top as u32, rect.right as u32, rect.bottom as u32]);
    {
        let mut shared = ctx.shared.borrow_mut();
        let font = control_font(&shared, hwnd);
        if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = font;
            dc.attrs.bk_mode = 2;
            dc.attrs.text_color = gfx::rgb_to_colorref(sys_color(text));
            dc.attrs.bk_color = gfx::rgb_to_colorref(sys_color(background));
        }
    }
    send_draw_item_at(ctx, memory, window.parent, [ODT_COMBOBOX, window.id, item, ODA_DRAWENTIRE, state, hwnd, hdc], rect, data);
    if saved != 0 {
        gdi_call(memory, "RestoreDC", &[hdc, u32::MAX]);
    }
}
