//! The Print dialog (#2643): one window for PrintDlg and PrintDlgEx, at
//! the places Windows' older dialog has its controls (96 DPI, measured:
//! `testdata/prndlg2643-windows.txt`, case `old-cancel`). For PrintDlg the
//! ids are that dialog's, which a hook looks for; for PrintDlgEx those of
//! its General page, where the pages are one list ("1-3, 7") and the
//! current page may be chosen.
//!
//! The one printer there is is chosen already. Properties asks for its
//! paper and orientation (`pagesetup::ask_page`). Copies are the driver's
//! with PD_USEDEVMODECOPIESANDCOLLATE, and this driver makes one at a
//! time, so that field is then off, as on Windows with such a printer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemoryAt;
use crate::win32::finddlg::{item, set_hook, set_shown};
use crate::win32::fontdlg_build::{build, Control};
use crate::win32::gdi::printer::{self, Page};
use crate::win32::printdlg::*;
use crate::win32::x64::as_call;
use crate::win32::{controls, fontdlg, user, ApiContext, GuestMemory};

const EM_SETSEL: u32 = 0xB1;
const EM_LIMITTEXT: u32 = 0xC5;
const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;
const EN_CHANGE: u32 = 0x300;
const WM_NCDESTROY: u32 = 0x82;
const WM_COMMAND: u32 = 0x111;

pub const CMB4: u32 = 0x473;
pub const PSH_HELP: u32 = 0x40E;
/// The title of the dialog and its messages.
const TITLE: &str = "Print";

/// The ids that differ between the two dialogs.
#[derive(Clone, Copy, Debug)]
pub struct Ids {
    pub all: u32,
    pub selection: u32,
    pub current: u32,
    pub pages: u32,
    /// The first page, or PrintDlgEx's list of pages.
    pub from: u32,
    pub to: u32,
    pub copies: u32,
    pub collate: u32,
    pub file: u32,
    pub properties: u32,
}

/// PrintDlg's.
pub const OLD: Ids = Ids { all: 0x420, selection: 0x421, current: 0, pages: 0x422, from: 0x480, to: 0x481, copies: 0x482, collate: 0x411, file: 0x410, properties: 0x401 };
/// PrintDlgEx's.
pub const EX: Ids = Ids { all: 0x420, selection: 0x421, current: 0x422, pages: 0x423, from: 0x480, to: 0, copies: 0x481, collate: 0x410, file: 0x3EA, properties: 0x3F2 };

pub const CLIENT: (i32, i32) = (432, 302);

/// The part both dialogs have: the printer.
const PRINTER: [Control; 11] = [
    (0x433, "Button", "Printer", 0x5002_0007, (12, 7, 408, 137)),
    (0x445, "Static", "&Name:", 0x5002_0000, (24, 33, 54, 13)),
    (CMB4, "ComboBox", "", 0x5003_0303, (78, 29, 228, 121)),
    (0x447, "Static", "Status:", 0x5002_0080, (24, 59, 54, 16)),
    (0x44B, "Static", "Ready", 0x5002_008C, (78, 59, 336, 16)),
    (0x446, "Static", "Type:", 0x5002_0080, (24, 78, 54, 16)),
    (0x44A, "Static", printer::NAME, 0x5002_008C, (78, 78, 336, 16)),
    (0x449, "Static", "Where:", 0x5002_0080, (24, 98, 54, 16)),
    (0x44D, "Static", printer::PORT, 0x5002_008C, (78, 98, 336, 16)),
    (0x448, "Static", "Paper:", 0x5002_0080, (24, 117, 54, 16)),
    (PAPER, "Static", "", 0x5002_008C, (78, 117, 234, 16)),
];
const PAPER: u32 = 0x44C;

/// PrintDlg's other controls.
const OLD_CONTROLS: [Control; 18] = [
    (0x401, "Button", "&Properties...", 0x5003_0000, (318, 28, 90, 23)),
    (0x410, "Button", "Print to fi&le", 0x5003_0003, (318, 117, 96, 20)),
    (0x430, "Button", "Print range", 0x5002_0007, (12, 150, 216, 104)),
    (0x420, "Button", "&All", 0x5003_0009, (24, 172, 96, 20)),
    (0x422, "Button", "Pa&ges", 0x5000_0009, (24, 198, 54, 20)),
    (0x421, "Button", "&Selection", 0x5000_0009, (24, 224, 96, 20)),
    (0x441, "Static", "&from:", 0x5002_0002, (78, 202, 30, 13)),
    (0x480, "Edit", "", 0x5003_2000, (111, 198, 39, 20)),
    (0x442, "Static", "&to:", 0x5002_0002, (153, 202, 24, 13)),
    (0x481, "Edit", "", 0x5003_2000, (180, 198, 39, 20)),
    (0x431, "Button", "Copies", 0x5002_0007, (240, 150, 180, 104)),
    (0x444, "Static", "Number of &copies:", 0x5002_0000, (252, 176, 102, 13)),
    (0x482, "Edit", "", 0x5003_2000, (360, 172, 48, 20)),
    (0x411, "Button", "C&ollate", 0x5003_0003, (252, 211, 96, 20)),
    (1, "Button", "OK", 0x5003_0001, (270, 267, 72, 23)),
    (2, "Button", "Cancel", 0x5001_0000, (348, 267, 72, 23)),
    (PSH_HELP, "Button", "&Help", 0x5001_0000, (12, 267, 72, 23)),
    (0x440, "Static", "", 0x4002_0000, (6, 300, 2, 2)),
];

/// PrintDlgEx's other controls.
const EX_CONTROLS: [Control; 17] = [
    (0x3F2, "Button", "P&roperties...", 0x5003_0000, (318, 28, 90, 23)),
    (0x3EA, "Button", "Print to fi&le", 0x5003_0003, (318, 117, 96, 20)),
    (0x430, "Button", "Print range", 0x5002_0007, (12, 150, 216, 104)),
    (0x420, "Button", "&All", 0x5003_0009, (24, 172, 90, 20)),
    (0x421, "Button", "&Selection", 0x5000_0009, (24, 198, 90, 20)),
    (0x422, "Button", "C&urrent page", 0x5000_0009, (118, 198, 106, 20)),
    (0x423, "Button", "Pa&ges:", 0x5000_0009, (24, 224, 70, 20)),
    (0x480, "Edit", "", 0x5003_0080, (96, 224, 123, 20)),
    (0x431, "Button", "Copies", 0x5002_0007, (240, 150, 180, 104)),
    (0x442, "Static", "Number of &copies:", 0x5002_0000, (252, 176, 102, 13)),
    (0x481, "Edit", "", 0x5003_2000, (360, 172, 48, 20)),
    (0x410, "Button", "C&ollate", 0x5003_0003, (252, 211, 96, 20)),
    (1, "Button", "&Print", 0x5003_0001, (270, 267, 72, 23)),
    (2, "Button", "Cancel", 0x5001_0000, (348, 267, 72, 23)),
    (PSH_HELP, "Button", "&Help", 0x5001_0000, (12, 267, 72, 23)),
    (0x440, "Static", "", 0x4002_0000, (6, 300, 2, 2)),
    (0x441, "Static", "", 0x4002_0000, (6, 300, 2, 2)),
];

/// What is to be printed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    #[default]
    All,
    Selection,
    Current,
    Pages,
}

/// What a caller asks of the dialog.
#[derive(Clone, Debug)]
pub struct Request {
    /// PrintDlgEx's.
    pub ex: bool,
    pub wide: bool,
    pub owner: u32,
    pub flags: u32,
    pub page: Page,
    /// The pages it comes up with, the first and last there are, and how
    /// many ranges the caller has room for.
    pub pages: Vec<(u32, u32)>,
    pub limits: (u32, u32),
    pub most: u32,
    pub copies: u32,
    /// PrintDlg's hook, PrintDlgEx's callback object.
    pub hook: u32,
    pub callback: u64,
    /// The caller's structure (a hook's WM_INITDIALOG has it).
    pub structure: u64,
}

/// What the user chose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub range: Range,
    pub pages: Vec<(u32, u32)>,
    pub copies: u32,
    pub collate: bool,
    pub to_file: bool,
    pub page: Page,
}

/// A dialog up.
#[derive(Clone, Debug)]
struct State {
    request: Request,
    page: Page,
    /// The caller's IPrintDialogCallback (0: none).
    callback: u64,
    chosen: Option<Choice>,
}

/// The Print dialogs up, by window.
#[derive(Debug, Default)]
struct Dialogs(std::collections::HashMap<u32, State>);

fn with_state<R>(ctx: &ApiContext, dialog: u32, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.get_mut(&dialog).map(f)
}

/// Page numbers as typed: numbers and ranges with commas (or semicolons)
/// between them, each inside `limits` and none backwards; None: not so,
/// or more than `most`.
pub fn parse_pages(text: &str, limits: (u32, u32), most: u32) -> Option<Vec<(u32, u32)>> {
    let mut out = Vec::new();
    for part in text.split([',', ';']).map(str::trim).filter(|part| !part.is_empty()) {
        let number = |text: &str| text.trim().parse::<u32>().ok().filter(|n| (limits.0..=limits.1).contains(n));
        let (from, to) = match part.split_once('-') {
            Some((from, to)) => (number(from)?, number(to)?),
            None => (number(part)?, number(part)?),
        };
        if from > to {
            return None;
        }
        out.push((from, to));
    }
    (!out.is_empty() && out.len() <= most as usize).then_some(out)
}

/// [`parse_pages`]'s text for `pages`.
pub fn pages_text(pages: &[(u32, u32)]) -> String {
    pages.iter().map(|&(from, to)| if from == to { from.to_string() } else { format!("{from}-{to}") }).collect::<Vec<_>>().join(", ")
}

pub(super) fn text_of(ctx: &ApiContext, dialog: u32, id: u32) -> String {
    ctx.shared.borrow().gui.window(item(ctx, dialog, id)).map(|w| String::from_utf16_lossy(&controls::edit_units(w))).unwrap_or_default()
}

pub(super) fn set_text(ctx: &ApiContext, dialog: u32, id: u32, text: &str) {
    controls::edit_set_text(ctx, item(ctx, dialog, id), text.encode_utf16().collect());
}

pub(super) fn is_checked(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32) -> bool {
    let hwnd = item(ctx, dialog, id);
    hwnd != 0 && user::send(ctx, memory, hwnd, BM_GETCHECK, 0, 0) == 1
}

pub(super) fn check(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, on: bool) {
    let hwnd = item(ctx, dialog, id);
    if hwnd != 0 {
        user::send(ctx, memory, hwnd, BM_SETCHECK, u32::from(on), 0);
    }
}

/// `hook` as the dialog's procedure, told of it with WM_INITDIALOG
/// (wParam the control `first`, lParam the caller's structure whole).
/// False: it ended the dialog.
pub(super) fn tell_hook(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, hook: u32, wide: bool, first: u32, structure: u64) -> bool {
    if hook != 0 {
        set_hook(ctx, dialog, hook, wide);
        let first = item(ctx, dialog, first);
        let whole = [u64::from(user::WM_INITDIALOG), u64::from(first), structure];
        as_call(ctx, &whole, || user::send(ctx, memory, dialog, user::WM_INITDIALOG, first, structure as u32));
    }
    user::is_window(ctx, dialog)
}

/// The window a dialog of `owner`'s is owned by.
pub(super) fn owner_top(ctx: &ApiContext, owner: u32) -> u32 {
    if owner != 0 {
        user::owner_top(ctx, owner)
    } else {
        ctx.shared.borrow().gui.active_hwnd
    }
}

/// Show `dialog` with the focus in `focus` and wait for its end: true for
/// IDOK. The dialog is still there. (With no one to ask it is as if
/// cancelled.)
pub(super) fn wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, owner_top: u32, focus: u32) -> bool {
    if !user::interactive(ctx, memory) {
        return false;
    }
    let modal_owner = user::ModalOwner::disable(ctx, memory, owner_top);
    user::show_window(ctx, memory, dialog, 5);
    user::set_focus(ctx, memory, item(ctx, dialog, focus));
    controls::run_modal_keep_with(ctx, memory, dialog, modal_owner) == 1
}

/// The dialog gone, its owner active again.
pub(super) fn close(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, owner_top: u32) {
    if !memory.stopping() {
        user::destroy_window(ctx, memory, dialog);
        if owner_top != 0 && user::is_window(ctx, owner_top) {
            user::activate(ctx, memory, owner_top, 1);
        }
    }
}

/// Show the dialog for `request` and wait for the user: None when it was
/// cancelled.
pub fn ask(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request) -> Option<Choice> {
    let owner = owner_top(ctx, request.owner);
    let dialog = open(ctx, memory, request, owner)?;
    let pressed = wait(ctx, memory, dialog, owner, CMB4);
    close(ctx, memory, dialog, owner);
    let state = ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.remove(&dialog)?;
    release_callback(memory, state.callback);
    state.chosen.filter(|_| pressed)
}

/// Make the dialog, hidden, as it comes up for `request`, and tell the
/// hook or the callback of it.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request, owner: u32) -> Option<u32> {
    let flags = request.flags;
    let ids = if request.ex { EX } else { OLD };
    let mut table = PRINTER.to_vec();
    table.extend_from_slice(if request.ex { &EX_CONTROLS } else { &OLD_CONTROLS });
    let dialog = build(ctx, memory, TITLE, CLIENT, &table, request.wide, owner);
    if dialog == 0 {
        return None;
    }
    let printers = item(ctx, dialog, CMB4);
    fontdlg::fill(ctx, memory, printers, &[(printer::NAME.into(), 0)]);
    fontdlg::select(ctx, memory, printers, Some(0));
    show_paper(ctx, dialog, request.page);

    // The pages. A document of one page has none to choose from.
    let has_pages = flags & PD_NOPAGENUMS == 0 && (request.ex || request.limits.0 != request.limits.1);
    if request.ex {
        set_text(ctx, dialog, ids.from, &pages_text(&request.pages));
    } else {
        for (id, value) in [(ids.from, request.pages.first().map(|p| p.0)), (ids.to, request.pages.first().map(|p| p.1))] {
            user::send(ctx, memory, item(ctx, dialog, id), EM_LIMITTEXT, 5, 0);
            if let Some(value) = value.filter(|_| flags & PD_NOPAGENUMS == 0) {
                set_text(ctx, dialog, id, &value.to_string());
            }
        }
    }
    if !has_pages {
        for id in [ids.pages, ids.from, ids.to] {
            set_shown(ctx, memory, dialog, id, true, false);
        }
    }
    set_shown(ctx, memory, dialog, ids.selection, flags & PD_NOSELECTION != 0, false);
    set_shown(ctx, memory, dialog, ids.current, flags & PD_NOCURRENTPAGE != 0, false);
    let range = match () {
        _ if flags & PD_PAGENUMS != 0 && has_pages => ids.pages,
        _ if flags & PD_SELECTION != 0 && flags & PD_NOSELECTION == 0 => ids.selection,
        _ if flags & PD_CURRENTPAGE != 0 && flags & PD_NOCURRENTPAGE == 0 && request.ex => ids.current,
        _ => ids.all,
    };
    check(ctx, memory, dialog, range, true);

    // The copies.
    let by_driver = flags & PD_USEDEVMODECOPIESANDCOLLATE != 0;
    user::send(ctx, memory, item(ctx, dialog, ids.copies), EM_LIMITTEXT, 4, 0);
    set_text(ctx, dialog, ids.copies, &if by_driver { 1 } else { request.copies.max(1) }.to_string());
    set_shown(ctx, memory, dialog, ids.copies, by_driver, false);
    check(ctx, memory, dialog, ids.collate, flags & PD_COLLATE != 0);
    set_shown(ctx, memory, dialog, ids.collate, false, !request.ex && request.limits.0 == request.limits.1);
    copies_changed(ctx, memory, dialog, ids);

    check(ctx, memory, dialog, ids.file, flags & PD_PRINTTOFILE != 0);
    set_shown(ctx, memory, dialog, ids.file, flags & PD_DISABLEPRINTTOFILE != 0, flags & PD_HIDEPRINTTOFILE != 0);
    set_shown(ctx, memory, dialog, PSH_HELP, false, flags & PD_SHOWHELP == 0);

    let callback = take_callback(ctx, memory, request.callback);
    let state = State { request: request.clone(), page: request.page, callback, chosen: None };
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.insert(dialog, state);
    if callback != 0 {
        // InitDone: the page is ready.
        call(memory, callback, 3, &[]);
    }
    if !tell_hook(ctx, memory, dialog, request.hook, request.wide, CMB4, request.structure) {
        ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.remove(&dialog);
        return None;
    }
    Some(dialog)
}

/// The paper the printer is set to.
fn show_paper(ctx: &ApiContext, dialog: u32, page: Page) {
    let text = format!("{}, {}", page.form(), if page.landscape { "landscape" } else { "portrait" });
    let label = item(ctx, dialog, PAPER);
    let mut shared = ctx.shared.borrow_mut();
    if let Some(w) = shared.gui.window_mut(label) {
        w.text = text.as_bytes().to_vec();
        w.title = text;
    }
    user::invalidate(&mut shared.gui, label, None, true, false);
}

/// More copies than one can be collated.
fn copies_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, ids: Ids) {
    let many = text_of(ctx, dialog, ids.copies).trim().parse::<u32>().is_ok_and(|n| n > 1);
    user::enable_window(ctx, memory, item(ctx, dialog, ids.collate), many);
}

// ── The caller's IPrintDialogCallback ────────────────────────────────────

fn call(memory: &mut dyn GuestMemory, object: u64, method: u32, args: &[u64]) -> Option<u32> {
    crate::win32::clipboard::com_call_wide(memory, object, method, args)
}

/// lpCallback asked for its IPrintDialogCallback, a reference of the
/// dialog's own (0: it has none).
fn take_callback(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> u64 {
    if object == 0 {
        return 0;
    }
    // {5852A2C3-6530-11D1-B6A3-0000F8757BF9}, then the pointer.
    let room = user::scratch(ctx, 24);
    let iid = crate::win32::gpu::guid_bytes("5852A2C3-6530-11D1-B6A3-0000F8757BF9");
    let _ = memory.write_bytes(room, &[&iid[..], &[0; 8]].concat());
    let answer = call(memory, object, 0, &[u64::from(room), u64::from(room + 16)]);
    let found = memory.read_u64_at(u64::from(room + 16)).unwrap_or(0);
    user::free_scratch(ctx, room);
    if answer == Some(0) {
        found
    } else {
        0
    }
}

fn release_callback(memory: &mut dyn GuestMemory, callback: u64) {
    if callback != 0 {
        call(memory, callback, 2, &[]);
    }
}

/// HandleMessage(dialog, message, wParam, lParam, &result): the result
/// when the callback took the message (S_OK).
fn callback_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, callback: u64, args: [u64; 4]) -> Option<u32> {
    let result = user::scratch(ctx, 8);
    let _ = memory.write_bytes(result, &[0; 8]);
    let answer = call(memory, callback, 5, &[args[0], args[1], args[2], args[3], u64::from(result)]);
    let value = memory.read_u32_at(u64::from(result)).unwrap_or(0);
    user::free_scratch(ctx, result);
    (answer == Some(0)).then_some(value)
}

// ── What the user does ───────────────────────────────────────────────────

/// A message to a Print dialog its hook did not take; None: not one's, or
/// nothing of its own.
pub fn message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    let (ex, callback) = with_state(ctx, dialog, |s| (s.request.ex, s.callback))?;
    if callback != 0 && msg != WM_NCDESTROY {
        let (wparam, lparam) = crate::win32::x64::message_params(ctx, dialog, msg, wparam, lparam);
        if let Some(result) = callback_message(ctx, memory, callback, [u64::from(dialog), u64::from(msg), wparam, lparam]) {
            return Some(result);
        }
    }
    if msg != WM_COMMAND {
        return None;
    }
    let ids = if ex { EX } else { OLD };
    match (wparam & 0xFFFF, wparam >> 16) {
        (1, 0) => accept(ctx, memory, dialog, ids),
        (2, 0) => controls::end_dialog_with(ctx, dialog, 2),
        (id, 0) if id == ids.properties => {
            let page = with_state(ctx, dialog, |s| s.page).unwrap_or_default();
            if let Some(page) = crate::win32::pagesetup::ask_page(ctx, memory, dialog, page) {
                with_state(ctx, dialog, |s| s.page = page);
                show_paper(ctx, dialog, page);
            }
        }
        (id, EN_CHANGE) if id == ids.copies => copies_changed(ctx, memory, dialog, ids),
        // A page typed is a page wanted.
        (id, EN_CHANGE) if id == ids.from || id == ids.to => {
            for (button, on) in [(ids.all, false), (ids.selection, false), (ids.current, false), (ids.pages, true)] {
                check(ctx, memory, dialog, button, on);
            }
        }
        (PSH_HELP, 0) => {
            if let Some((owner, structure)) = with_state(ctx, dialog, |s| (s.request.owner, s.request.structure)).filter(|(owner, _)| *owner != 0) {
                help(ctx, memory, dialog, owner, structure);
            }
        }
        _ => {}
    }
    Some(0)
}

/// pshHelp: the owner is sent HELPMSGSTRING, the dialog and the caller's
/// structure.
pub(super) fn help(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, owner: u32, structure: u64) {
    let message = user::register_message(ctx, "commdlg_help");
    as_call(ctx, &[u64::from(message), u64::from(dialog), structure], || user::send(ctx, memory, owner, message, dialog, structure as u32));
}

/// Something typed is wrong: say so, and back to where it was typed.
pub(super) fn complain(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, title: &str, text: &str) {
    // MB_ICONEXCLAMATION.
    controls::message_box_text(ctx, memory, dialog, text, title, 0x30);
    let edit = item(ctx, dialog, id);
    if edit != 0 {
        user::set_focus(ctx, memory, edit);
        user::send(ctx, memory, edit, EM_SETSEL, 0, u32::MAX);
    }
}

/// OK or Print: what the dialog says now, unless its pages or copies are
/// none, which a message says.
fn accept(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, ids: Ids) {
    let Some((limits, most, page)) = with_state(ctx, dialog, |s| (s.request.limits, s.request.most, s.page)) else { return };
    let range = match () {
        _ if is_checked(ctx, memory, dialog, ids.pages) => Range::Pages,
        _ if is_checked(ctx, memory, dialog, ids.selection) => Range::Selection,
        _ if is_checked(ctx, memory, dialog, ids.current) => Range::Current,
        _ => Range::All,
    };
    let mut pages = Vec::new();
    if range == Range::Pages {
        let mut typed = text_of(ctx, dialog, ids.from);
        if ids.to != 0 {
            let to = text_of(ctx, dialog, ids.to);
            if !to.trim().is_empty() {
                typed = format!("{typed}-{to}");
            }
        }
        match parse_pages(&typed, limits, most) {
            Some(parsed) => pages = parsed,
            None => {
                let text = format!("Type pages from {} to {}, the first before the last.", limits.0, limits.1);
                complain(ctx, memory, dialog, ids.from, TITLE, &text);
                return;
            }
        }
    }
    let copies = text_of(ctx, dialog, ids.copies).trim().parse::<u32>().unwrap_or(0);
    if copies == 0 {
        complain(ctx, memory, dialog, ids.copies, TITLE, "Type how many copies to print: 1 or more.");
        return;
    }
    let collate = is_checked(ctx, memory, dialog, ids.collate);
    let to_file = is_checked(ctx, memory, dialog, ids.file);
    with_state(ctx, dialog, |s| s.chosen = Some(Choice { range, pages, copies, collate, to_file, page }));
    controls::end_dialog_with(ctx, dialog, 1);
}
