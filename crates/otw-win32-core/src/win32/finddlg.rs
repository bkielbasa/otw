//! COMDLG32's Find and Replace dialogs: FindTextA/W and ReplaceTextA/W
//! (#2643), as Windows' behave (measured:
//! `scripts/windows-oracle/prndlg2643.c`, kept in
//! `testdata/prndlg2643-windows.txt`).
//!
//! They are modeless: the call answers the dialog's window, its owner
//! stays enabled, and what the user asks for goes to the owner as the
//! registered message FINDMSGSTRING, lParam the program's FINDREPLACE,
//! whose Flags and texts are written first. Cancel and the close box send
//! it with FR_DIALOGTERM, the texts and choices as they were last given,
//! and then the dialog is gone.
//!
//! The controls have Windows' ids (dlgs.h): edt1 and edt2 the texts, chx1
//! whole words, chx2 the case, rad1 and rad2 up and down, IDOK the next
//! one, psh1 and psh2 Replace and Replace All, pshHelp.
//!
//! Not as Windows: a program's own template (FR_ENABLETEMPLATE) is not
//! used, the dialog is OTW's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::fontdlg_build::{build, Control};
use crate::win32::x64::{as_call, Layout, View, F};
use crate::win32::{controls, filedlg, unicode, user, ApiContext, GuestMemory};

pub const FR_DOWN: u32 = 0x1;
pub const FR_WHOLEWORD: u32 = 0x2;
pub const FR_MATCHCASE: u32 = 0x4;
pub const FR_FINDNEXT: u32 = 0x8;
pub const FR_REPLACE: u32 = 0x10;
pub const FR_REPLACEALL: u32 = 0x20;
pub const FR_DIALOGTERM: u32 = 0x40;
pub const FR_SHOWHELP: u32 = 0x80;
pub const FR_ENABLEHOOK: u32 = 0x100;
pub const FR_NOUPDOWN: u32 = 0x400;
pub const FR_NOMATCHCASE: u32 = 0x800;
pub const FR_NOWHOLEWORD: u32 = 0x1000;
pub const FR_HIDEUPDOWN: u32 = 0x4000;
pub const FR_HIDEMATCHCASE: u32 = 0x8000;
pub const FR_HIDEWHOLEWORD: u32 = 0x1_0000;

const CDERR_STRUCTSIZE: u32 = 0x0001;
const CDERR_INITIALIZATION: u32 = 0x0002;
const CDERR_NOHOOK: u32 = 0x000B;
const CDERR_DIALOGFAILURE: u32 = 0xFFFF;
const FRERR_BUFFERLENGTHZERO: u32 = 0x4001;

pub const EDT1: u32 = 0x480;
pub const EDT2: u32 = 0x481;
pub const CHX1: u32 = 0x410;
pub const CHX2: u32 = 0x411;
pub const GRP1: u32 = 0x430;
pub const RAD1: u32 = 0x420;
pub const RAD2: u32 = 0x421;
pub const PSH1: u32 = 0x400;
pub const PSH2: u32 = 0x401;
pub const PSH_HELP: u32 = 0x40E;

const FINDMSGSTRING: &str = "commdlg_FindReplace";
const HELPMSGSTRING: &str = "commdlg_help";

const EN_CHANGE: u32 = 0x300;
const EM_SETSEL: u32 = 0xB1;
const EM_LIMITTEXT: u32 = 0xC5;
const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;
const WM_NCDESTROY: u32 = 0x82;
const WM_COMMAND: u32 = 0x111;

/// FINDREPLACE: lStructSize, hwndOwner, hInstance, Flags, lpstrFindWhat,
/// lpstrReplaceWith, wFindWhatLen, wReplaceWithLen, lCustData, lpfnHook,
/// lpTemplateName: 40 bytes, 80 in a 64-bit process.
pub const FINDREPLACE: Layout = Layout::sized(&[F::D, F::P, F::P, F::D, F::P, F::P, F::W, F::W, F::P, F::P, F::P]);

/// Find's client area and controls, at Windows' places (96 DPI).
pub const FIND_CLIENT: (i32, i32) = (354, 120);
pub const FIND: [Control; 11] = [
    (0xFFFF, "Static", "Fi&nd what:", 0x5002_0000, (6, 13, 63, 13)),
    (EDT1, "Edit", "", 0x5003_0080, (71, 11, 192, 20)),
    (CHX1, "Button", "&Whole words", 0x5003_0003, (6, 42, 150, 20)),
    (CHX2, "Button", "Match &case", 0x5001_0003, (6, 68, 96, 20)),
    (GRP1, "Button", "Direction", 0x5002_0007, (161, 42, 102, 46)),
    (RAD1, "Button", "&Up", 0x5002_0009, (167, 62, 38, 20)),
    (RAD2, "Button", "&Down", 0x5001_0009, (207, 62, 53, 20)),
    (1, "Button", "&Find Next", 0x5003_0001, (273, 8, 75, 23)),
    (2, "Button", "Cancel", 0x5001_0000, (273, 37, 75, 23)),
    (PSH_HELP, "Button", "&Help", 0x5001_0000, (273, 73, 75, 23)),
    (0x440, "Static", "", 0x4002_0000, (6, 91, 2, 2)),
];

/// Replace's.
pub const REPLACE_CLIENT: (i32, i32) = (345, 153);
pub const REPLACE: [Control; 12] = [
    (0xFFFF, "Static", "Fi&nd what:", 0x5002_0000, (6, 15, 72, 13)),
    (EDT1, "Edit", "", 0x5003_0080, (81, 11, 171, 20)),
    (0xFFFF, "Static", "Re&place with:", 0x5002_0000, (6, 42, 72, 13)),
    (EDT2, "Edit", "", 0x5003_0080, (81, 39, 171, 20)),
    (CHX1, "Button", "&Whole words", 0x5003_0003, (6, 75, 156, 20)),
    (CHX2, "Button", "Match &case", 0x5001_0003, (6, 101, 89, 20)),
    (1, "Button", "&Find Next", 0x5003_0001, (261, 7, 75, 23)),
    (PSH1, "Button", "&Replace", 0x5001_0000, (261, 34, 75, 23)),
    (PSH2, "Button", "Replace &All", 0x5001_0000, (261, 62, 75, 23)),
    (2, "Button", "Cancel", 0x5001_0000, (261, 89, 75, 23)),
    (PSH_HELP, "Button", "&Help", 0x5001_0000, (261, 122, 75, 23)),
    (0x440, "Static", "", 0x4002_0000, (6, 124, 2, 2)),
];

/// A dialog up: whose it is and the FINDREPLACE it works on.
#[derive(Clone, Copy, Debug)]
struct State {
    wide: bool,
    replace: bool,
    owner: u32,
    fr: u64,
}

/// The Find and Replace dialogs up, by window.
#[derive(Debug, Default)]
struct Dialogs(std::collections::HashMap<u32, State>);

fn state(ctx: &ApiContext, dialog: u32) -> Option<State> {
    ctx.shared.borrow().gui.ext.find::<Dialogs>().and_then(|d| d.0.get(&dialog).copied())
}

pub(super) fn item(ctx: &ApiContext, dialog: u32, id: u32) -> u32 {
    controls::dialog_item_of(ctx, dialog, id)
}

/// FindTextA/W and ReplaceTextA/W: the FINDREPLACE at `fr` (whole: a
/// 64-bit program's may be above 4 GiB) shown as a dialog. Its window, or
/// 0 (CommDlgExtendedError says why).
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, fr: u64, replace: bool, wide: bool) -> u32 {
    filedlg::set_extended_error(ctx, 0);
    let fail = |code: u32| {
        filedlg::set_extended_error(ctx, code);
        0
    };
    if fr == 0 {
        return fail(CDERR_INITIALIZATION);
    }
    let view = View::new_at(memory, &FINDREPLACE, fr);
    if view.get32(memory, 0) != FINDREPLACE.size(memory.ptr_size() == 8) {
        return fail(CDERR_STRUCTSIZE);
    }
    let owner = view.get32(memory, 1);
    if !user::is_window(ctx, owner) {
        return fail(CDERR_DIALOGFAILURE);
    }
    let flags = view.get32(memory, 3);
    if flags & FR_ENABLEHOOK != 0 && view.get(memory, 9) == 0 {
        return fail(CDERR_NOHOOK);
    }
    let (what, with) = (view.get(memory, 4), view.get(memory, 5));
    let (what_len, with_len) = (view.get32(memory, 6), view.get32(memory, 7));
    if what == 0 || what_len == 0 || replace && with == 0 {
        return fail(FRERR_BUFFERLENGTHZERO);
    }

    let (title, client, table): (&str, (i32, i32), &[Control]) = if replace { ("Replace", REPLACE_CLIENT, &REPLACE) } else { ("Find", FIND_CLIENT, &FIND) };
    let owner_top = ctx.shared.borrow().gui.top_level_for(owner).unwrap_or(owner);
    let dialog = build(ctx, memory, title, client, table, wide, owner_top);
    if dialog == 0 {
        return fail(CDERR_DIALOGFAILURE);
    }
    put_text(ctx, memory, item(ctx, dialog, EDT1), what, what_len, wide);
    if replace {
        put_text(ctx, memory, item(ctx, dialog, EDT2), with, with_len, wide);
    }
    let checks = [
        (CHX1, FR_WHOLEWORD, flags & FR_NOWHOLEWORD != 0, flags & FR_HIDEWHOLEWORD != 0),
        (CHX2, FR_MATCHCASE, flags & FR_NOMATCHCASE != 0, flags & FR_HIDEMATCHCASE != 0),
    ];
    for (id, flag, off, hidden) in checks {
        user::send(ctx, memory, item(ctx, dialog, id), BM_SETCHECK, u32::from(flags & flag != 0), 0);
        set_shown(ctx, memory, dialog, id, off, hidden);
    }
    if !replace {
        let down = flags & FR_DOWN != 0;
        user::send(ctx, memory, item(ctx, dialog, if down { RAD2 } else { RAD1 }), BM_SETCHECK, 1, 0);
        let (off, hidden) = (flags & FR_NOUPDOWN != 0, flags & FR_HIDEUPDOWN != 0);
        set_shown(ctx, memory, dialog, RAD1, off, hidden);
        set_shown(ctx, memory, dialog, RAD2, off, hidden);
        set_shown(ctx, memory, dialog, GRP1, false, hidden);
    }
    set_shown(ctx, memory, dialog, PSH_HELP, false, flags & FR_SHOWHELP == 0);
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.insert(dialog, State { wide, replace, owner, fr });
    text_changed(ctx, memory, dialog);

    let mut shown = true;
    if flags & FR_ENABLEHOOK != 0 {
        // The hook is the dialog's own procedure, told of it with
        // WM_INITDIALOG (wParam edt1, lParam the FINDREPLACE whole). One
        // that answers 0 shows the dialog itself.
        let hook = view.get_code(ctx, memory, 9);
        set_hook(ctx, dialog, hook, wide);
        let edit = item(ctx, dialog, EDT1);
        let answer = as_call(ctx, &[u64::from(user::WM_INITDIALOG), u64::from(edit), fr], || user::send(ctx, memory, dialog, user::WM_INITDIALOG, edit, fr as u32));
        if !user::is_window(ctx, dialog) {
            return 0;
        }
        shown = answer != 0;
    }
    if shown {
        user::show_window(ctx, memory, dialog, 5);
    }
    let edit = item(ctx, dialog, EDT1);
    user::set_focus(ctx, memory, edit);
    user::send(ctx, memory, edit, EM_SETSEL, 0, u32::MAX);
    dialog
}

/// `hook` as the dialog's own procedure (DWLP_DLGPROC).
pub(super) fn set_hook(ctx: &ApiContext, dialog: u32, hook: u32, wide: bool) {
    if wide {
        unicode::mark_unicode(ctx, hook);
    }
    let mut shared = ctx.shared.borrow_mut();
    let x64 = shared.x64;
    if let Some(w) = shared.gui.window_mut(dialog) {
        w.dlg_proc = hook;
        if !x64 && w.extra.len() >= 8 {
            w.extra[4..8].copy_from_slice(&hook.to_le_bytes());
        }
    }
}

/// A control disabled (`off`), or hidden and disabled.
pub(super) fn set_shown(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, off: bool, hidden: bool) {
    let hwnd = item(ctx, dialog, id);
    // (The Direction box is only hidden, as on Windows.)
    if off || hidden && id != GRP1 {
        user::enable_window(ctx, memory, hwnd, false);
    }
    if hidden {
        user::show_window(ctx, memory, hwnd, 0);
    }
}

/// The program's text in an edit, whose limit is its buffer's.
fn put_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, edit: u32, at: u64, len: u32, wide: bool) {
    let units = if wide { unicode::read_wstr_at(memory, at) } else { unicode::ansi_to_string(&crate::win32::read_cstr_at(memory, at)).encode_utf16().collect() };
    controls::edit_set_text(ctx, edit, units);
    user::send(ctx, memory, edit, EM_LIMITTEXT, len.saturating_sub(1), 0);
}

/// An edit's text into the program's buffer of `len` characters.
fn take_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, edit: u32, at: u64, len: u32, wide: bool) {
    let mut units = ctx.shared.borrow().gui.window(edit).map(controls::edit_units).unwrap_or_default();
    let room = (len as usize).saturating_sub(1);
    if at == 0 || len == 0 {
        return;
    }
    if wide {
        units.truncate(room);
        units.push(0);
        let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        let _ = memory.write_bytes_at(at, &bytes);
    } else {
        let mut bytes = unicode::string_to_ansi(&String::from_utf16_lossy(&units));
        bytes.truncate(room);
        bytes.push(0);
        let _ = memory.write_bytes_at(at, &bytes);
    }
}

/// With no text to look for there is nothing to press but Cancel.
fn text_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let some = ctx.shared.borrow().gui.window(item(ctx, dialog, EDT1)).is_some_and(|w| !w.text.is_empty());
    for id in [1, PSH1, PSH2] {
        let button = item(ctx, dialog, id);
        if button != 0 {
            user::enable_window(ctx, memory, button, some);
        }
    }
}

/// A message to one of these dialogs its hook did not take; None: not
/// one's, or nothing of its own.
pub fn message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, msg: u32, wparam: u32) -> Option<u32> {
    if !matches!(msg, WM_COMMAND | WM_NCDESTROY) {
        return None;
    }
    let State { replace, .. } = state(ctx, dialog)?;
    if msg == WM_NCDESTROY {
        ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.remove(&dialog);
        return None;
    }
    match (wparam & 0xFFFF, wparam >> 16) {
        (1, 0) => tell(ctx, memory, dialog, FR_FINDNEXT),
        (PSH1, 0) if replace => tell(ctx, memory, dialog, FR_REPLACE),
        (PSH2, 0) if replace => tell(ctx, memory, dialog, FR_REPLACEALL),
        (2, 0) => {
            tell(ctx, memory, dialog, FR_DIALOGTERM);
            if user::is_window(ctx, dialog) {
                user::destroy_window(ctx, memory, dialog);
            }
        }
        (EDT1, EN_CHANGE) => text_changed(ctx, memory, dialog),
        (PSH_HELP, 0) => {
            if let Some(State { owner, fr, .. }) = state(ctx, dialog) {
                let message = user::register_message(ctx, HELPMSGSTRING);
                as_call(ctx, &[u64::from(message), u64::from(dialog), fr], || user::send(ctx, memory, owner, message, dialog, fr as u32));
            }
        }
        _ => {}
    }
    Some(0)
}

/// Tell the owner `action`: the FINDREPLACE's Flags and texts as the
/// dialog has them now, then FINDMSGSTRING.
fn tell(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, action: u32) {
    let Some(State { wide, replace, owner, fr }) = state(ctx, dialog) else { return };
    let checked = |memory: &mut dyn GuestMemory, id: u32| user::send(ctx, memory, item(ctx, dialog, id), BM_GETCHECK, 0, 0) == 1;
    let view = View::new_at(memory, &FINDREPLACE, fr);
    let mut flags = view.get32(memory, 3) & !(FR_FINDNEXT | FR_REPLACE | FR_REPLACEALL | FR_DIALOGTERM);
    // (Cancel gives back nothing typed or checked since.)
    if action != FR_DIALOGTERM {
        // (Replace has no direction: FR_DOWN stays as it was.)
        for (id, flag) in [(CHX1, FR_WHOLEWORD), (CHX2, FR_MATCHCASE), (RAD2, FR_DOWN)] {
            if id != RAD2 || !replace {
                flags = if checked(memory, id) { flags | flag } else { flags & !flag };
            }
        }
        let (what, what_len) = (view.get(memory, 4), view.get32(memory, 6));
        take_text(ctx, memory, item(ctx, dialog, EDT1), what, what_len, wide);
        if replace {
            let (with, with_len) = (view.get(memory, 5), view.get32(memory, 7));
            take_text(ctx, memory, item(ctx, dialog, EDT2), with, with_len, wide);
        }
    }
    view.set(memory, 3, flags | action);
    let message = user::register_message(ctx, FINDMSGSTRING);
    as_call(ctx, &[u64::from(message), 0, fr], || user::send(ctx, memory, owner, message, 0, fr as u32));
}

#[cfg(test)]
#[path = "finddlg_tests.rs"]
mod tests;
