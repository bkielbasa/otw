//! The MDI "More Windows..." dialog (#1554): with more than nine
//! children the Window menu's last item opens it (DefFrameProc's
//! WM_COMMAND of idFirstChild + 9), a modal dialog that lists the
//! children to activate one.
//!
//! What it does is Windows' (Server 2022 and 2025, windows-oracle run
//! 51663057236 of scripts/windows-oracle/mdi1557.c round w, kept as
//! testdata/mdi1557w-windows.txt and replayed by `mdi_more_tests`):
//!
//! - USER32's dialog template 9: a DLGTEMPLATEEX, WS_POPUP | WS_CAPTION |
//!   WS_SYSMENU | DS_MODALFRAME | DS_SETFONT, 20,20 220 x 140 dialog units
//!   in MS Shell Dlg 8; a list box (id 100, LBS_NOTIFY |
//!   LBS_NOINTEGRALHEIGHT | WS_VSCROLL | WS_BORDER) at 5,5 210 x 110, OK
//!   (id 1, the default button) at 60,120 and Cancel (id 2) at 120,120,
//!   both 40 x 15. Its owner is the frame, which it disables while up.
//!   (Its caption here is OTW's own words.)
//! - The list: the children's titles in the order of their ids, the
//!   hidden and the disabled ones left out, the tenth (index 9)
//!   selected.
//! - OK, Enter or a double click in the list: the child whose id is
//!   idFirstChild + the selected index is activated (WM_MDIACTIVATE to
//!   the MDICLIENT, a maximized state going to it as any activation) once
//!   the dialog is gone. The index counts the left-out children too, as
//!   Windows does: with one skipped before it, the one after is
//!   activated. No selection, Cancel or Escape: nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::controls::{DialogTemplate, TemplateFont, TemplateItem};
use crate::win32::{
    user::{self, activate, destroy_window, interactive, is_window, send, set_focus, show_window},
    ApiContext, GuestMemory,
};

const LB_SETCURSEL: u32 = 0x0186;
const LB_GETCURSEL: u32 = 0x0188;
const LBN_DBLCLK: u32 = 2;
/// The list's id.
pub const LIST: u32 = 100;
/// The index selected when the dialog comes up.
const SELECTED: u32 = 9;
/// The dialog's mark: the MDICLIENT it lists the children of.
const MARK: &str = "otw_mdimore";
/// The caption (OTW's words).
const CAPTION: &str = "Choose a Window";

/// The dialog's template, as USER32's is.
pub fn template() -> DialogTemplate {
    let item = |id: u32, class: &str, style: u32, (x, y, cx, cy): (i32, i32, i32, i32), title: &str| TemplateItem {
        style,
        ex_style: 0,
        x,
        y,
        cx,
        cy,
        id,
        class: class.into(),
        title: title.as_bytes().to_vec(),
        title_wide: Vec::new(),
        extra_va: 0,
    };
    DialogTemplate {
        style: 0x80CC_00C0,
        ex_style: 0,
        x: 20,
        y: 20,
        cx: 220,
        cy: 140,
        class: None,
        title: CAPTION.as_bytes().to_vec(),
        title_wide: Vec::new(),
        font: Some(TemplateFont { point_size: 8, weight: 0, italic: false, charset: 0, face: b"MS Shell Dlg".to_vec() }),
        items: vec![
            item(LIST, "ListBox", 0x50B0_0101, (5, 5, 210, 110), ""),
            item(1, "Button", 0x5001_0001, (60, 120, 40, 15), "OK"),
            item(2, "Button", 0x5001_0000, (120, 120, 40, 15), "Cancel"),
        ],
    }
}

/// The children the list shows, in its order: by id, without the hidden
/// and the disabled ones.
pub fn listed(ctx: &ApiContext, client: u32) -> Vec<u32> {
    let (kids, _) = user::mdi::kids_by_id(ctx, client);
    let shared = ctx.shared.borrow();
    kids.into_iter().filter(|&k| shared.gui.window(k).is_some_and(|w| w.visible && !w.disabled)).collect()
}

/// Make the dialog for the MDICLIENT `client` whose frame is `frame`,
/// its list filled: the dialog (not yet shown), or 0.
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, client: u32) -> u32 {
    let dialog = crate::win32::controls::create_dialog_from(ctx, memory, 0, &template(), frame, 0, 0);
    if dialog == 0 {
        return 0;
    }
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
        w.props.push((MARK.into(), client));
    }
    let list = crate::win32::controls::dialog_item_of(ctx, dialog, LIST);
    let items: Vec<_> = {
        let shared = ctx.shared.borrow();
        listed(ctx, client).into_iter().filter_map(|c| shared.gui.window(c).map(|w| crate::win32::controls::list_item(w.title.encode_utf16().collect(), 0))).collect()
    };
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(list) {
        window.control.items = items;
    }
    send(ctx, memory, list, LB_SETCURSEL, SELECTED, 0);
    dialog
}

/// The MDICLIENT a More Windows dialog lists the children of.
fn client_of(ctx: &ApiContext, dialog: u32) -> Option<u32> {
    ctx.shared.borrow().gui.window(dialog)?.props.iter().find(|(k, _)| k == MARK).map(|(_, v)| *v)
}

/// Whether `hwnd` is a More Windows dialog.
pub fn is_dialog(ctx: &ApiContext, hwnd: u32) -> bool {
    client_of(ctx, hwnd).is_some()
}

/// The dialog's WM_COMMAND: OK and a double click in the list end it
/// with the selected index and one (0: none selected), Cancel with 0.
pub fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) {
    let choose = id == 1 || (id == LIST && code == LBN_DBLCLK);
    if choose {
        let list = crate::win32::controls::dialog_item_of(ctx, dialog, LIST);
        let selected = send(ctx, memory, list, LB_GETCURSEL, 0, 0) as i32;
        crate::win32::controls::end_dialog_with(ctx, dialog, if selected < 0 { 0 } else { selected as u32 + 1 });
    } else if id == 2 {
        crate::win32::controls::end_dialog_with(ctx, dialog, 0);
    }
}

/// What the dialog ended with (`result`, as `command` gives it): the
/// child whose id is idFirstChild + the index activated.
pub fn finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, client: u32, result: u32) {
    if result == 0 {
        return;
    }
    let (kids, first) = user::mdi::kids_by_id(ctx, client);
    let id = first + result - 1;
    let child = {
        let shared = ctx.shared.borrow();
        kids.into_iter().find(|&k| shared.gui.window(k).is_some_and(|w| w.id == id))
    };
    if let Some(child) = child {
        send(ctx, memory, client, user::mdi::WM_MDIACTIVATE, child, 0);
    }
}

/// DefFrameProc's WM_COMMAND of "More Windows...": the dialog, modal,
/// then the child chosen activated. Nobody to choose (no host input):
/// nothing.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, client: u32) {
    if !interactive(ctx, memory) {
        return;
    }
    let dialog = open(ctx, memory, frame, client);
    if dialog == 0 {
        return;
    }
    let modal_owner = crate::win32::user::ModalOwner::disable(ctx, memory, frame);
    show_window(ctx, memory, dialog, 5);
    let first = crate::win32::controls::dialog_item_of(ctx, dialog, LIST);
    set_focus(ctx, memory, first);
    let result = crate::win32::controls::run_modal_keep_with(ctx, memory, dialog, modal_owner);
    destroy_window(ctx, memory, dialog);
    if is_window(ctx, frame) {
        activate(ctx, memory, frame, 1);
    }
    finish(ctx, memory, client, result);
}
