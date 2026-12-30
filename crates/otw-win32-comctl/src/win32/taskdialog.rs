//! The task dialog (#887): comctl32 version 6's TaskDialog and
//! TaskDialogIndirect.
//!
//! A dialog of OTW's own controls whose procedure is Rust
//! (`OTW_TaskDialogProc`): an icon, the main instruction in a larger
//! font, the content, the expanded information with the button that
//! shows and hides it, a progress bar, radio buttons, command links, a
//! row of buttons (the program's own, then the common ones) with the
//! expander and the verification check box at its left, and a footer
//! with its icon. What it returns and what it tells its callback are
//! Windows' (LABELS6 guest, `scripts/guests/labels.c`, oracle run
//! 50394543470 and the one after it; `scripts/windows-oracle/taskdlg.c`,
//! runs 50480684908 to 50482663237, testdata/taskdialog-windows.txt):
//!
//! - no button named: OK; closing the dialog (its title bar, Escape) is
//!   IDCANCEL with a Cancel button or TDF_ALLOW_DIALOG_CANCELLATION and
//!   nothing without;
//! - TDM_CLICK_BUTTON ends the dialog with the id it is given, a button's
//!   or not, enabled or not, unless the callback answers
//!   TDN_BUTTON_CLICKED with S_FALSE;
//! - the callback hears TDN_DIALOG_CONSTRUCTED, TDN_CREATED, the default
//!   radio button's TDN_RADIO_BUTTON_CLICKED, then what happens
//!   (TDM_CLICK_RADIO_BUTTON's radio button twice), and TDN_DESTROYED
//!   last;
//! - a wrong cbSize or no configuration is E_INVALIDARG, the button 0;
//! - the dialog's messages answer 0, but the progress bar's: the range,
//!   the position and the state answer the ones before.
//!
//! - with TDF_ENABLE_HYPERLINKS the content, the expanded information
//!   and the footer are SysLinks (`syslink`), and a link clicked tells
//!   TDN_HYPERLINK_CLICKED with its href.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    controls,
    gfx::Rect,
    unicode, user, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt,
};

mod layout;
mod build;
mod messages;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod config_tests;
#[cfg(test)]
mod config_high_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod scroll_tests;
#[cfg(test)]
mod messages_tests;
#[cfg(test)]
mod enter_tests;
pub use self::{layout::*, build::*, messages::*};

pub const S_OK: u32 = 0;
pub const E_INVALIDARG: u32 = 0x8007_0057;

const TDF_ENABLE_HYPERLINKS: u32 = 0x1;
const TDF_USE_HICON_MAIN: u32 = 0x2;
const TDF_USE_HICON_FOOTER: u32 = 0x4;
const TDF_ALLOW_DIALOG_CANCELLATION: u32 = 0x8;
pub const TDF_USE_COMMAND_LINKS: u32 = 0x10;
pub const TDF_USE_COMMAND_LINKS_NO_ICON: u32 = 0x20;
pub const TDF_EXPAND_FOOTER_AREA: u32 = 0x40;
pub const TDF_EXPANDED_BY_DEFAULT: u32 = 0x80;
pub const TDF_SHOW_PROGRESS_BAR: u32 = 0x200;
pub const TDF_SHOW_MARQUEE_PROGRESS_BAR: u32 = 0x400;
pub const TDF_CALLBACK_TIMER: u32 = 0x800;
pub const TDF_POSITION_RELATIVE_TO_WINDOW: u32 = 0x1000;
pub const TDF_RTL_LAYOUT: u32 = 0x2000;
pub const TDF_CAN_BE_MINIMIZED: u32 = 0x8000;
const TDF_VERIFICATION_FLAG_CHECKED: u32 = 0x100;
const TDF_NO_DEFAULT_RADIO_BUTTON: u32 = 0x4000;
pub const TDF_SIZE_TO_CONTENT: u32 = 0x0100_0000;

const TDCBF_CANCEL_BUTTON: u32 = 0x8;

pub const TDN_CREATED: u32 = 0;
pub const TDN_NAVIGATED: u32 = 1;
pub const TDN_BUTTON_CLICKED: u32 = 2;
pub const TDN_HYPERLINK_CLICKED: u32 = 3;
pub const TDN_TIMER: u32 = 4;
pub const TDN_DESTROYED: u32 = 5;
pub const TDN_RADIO_BUTTON_CLICKED: u32 = 6;
pub const TDN_DIALOG_CONSTRUCTED: u32 = 7;
pub const TDN_VERIFICATION_CLICKED: u32 = 8;
pub const TDN_HELP: u32 = 9;
pub const TDN_EXPANDO_BUTTON_CLICKED: u32 = 10;

pub const TDM_NAVIGATE_PAGE: u32 = 0x465;
pub const TDM_CLICK_BUTTON: u32 = 0x466;
pub const TDM_SET_MARQUEE_PROGRESS_BAR: u32 = 0x467;
pub const TDM_SET_PROGRESS_BAR_STATE: u32 = 0x468;
pub const TDM_SET_PROGRESS_BAR_RANGE: u32 = 0x469;
pub const TDM_SET_PROGRESS_BAR_POS: u32 = 0x46A;
pub const TDM_SET_PROGRESS_BAR_MARQUEE: u32 = 0x46B;
pub const TDM_SET_ELEMENT_TEXT: u32 = 0x46C;
pub const TDM_CLICK_RADIO_BUTTON: u32 = 0x46E;
pub const TDM_ENABLE_BUTTON: u32 = 0x46F;
pub const TDM_ENABLE_RADIO_BUTTON: u32 = 0x470;
pub const TDM_CLICK_VERIFICATION: u32 = 0x471;
pub const TDM_UPDATE_ELEMENT_TEXT: u32 = 0x472;
pub const TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE: u32 = 0x473;
pub const TDM_UPDATE_ICON: u32 = 0x474;
/// OTW's own, posted to the dialog by TDM_NAVIGATE_PAGE: the callback
/// hears TDN_NAVIGATED once the message that navigated has been
/// answered.
const NAVIGATED: u32 = 0x4F7;

const WS_GROUP: u32 = 0x0002_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WM_CLOSE: u32 = 0x0010;
const WM_COMMAND: u32 = 0x0111;
const WM_NOTIFY: u32 = 0x004E;
const WM_TIMER: u32 = 0x0113;
const WM_HELP: u32 = 0x0053;
const IDOK: u32 = 1;
const IDCANCEL: u32 = 2;

/// The radio buttons' and the verification box's control ids (a button's
/// is its own id).
const RADIO_FIRST: u32 = 0x7000;
const VERIFICATION: u32 = 0x7FF0;
const EXPANDER: u32 = 0x7FF1;
/// TDF_CALLBACK_TIMER's timer of the dialog, and how often it is due.
const TIMER: u64 = 0x7FF2;
const TIMER_MS: u32 = 200;

/// The common buttons in the order Windows shows them: TDCBF_* flag, id
/// and label.
const COMMON: [(u32, u32, &str); 6] = [(0x1, 1, "OK"), (0x2, 6, "&Yes"), (0x4, 7, "&No"), (0x10, 4, "&Retry"), (0x8, 2, "Cancel"), (0x20, 8, "&Close")];

/// What a task dialog is asked to show (TASKDIALOGCONFIG, its strings
/// read).
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub owner: u32,
    pub instance: u32,
    pub flags: u32,
    pub common: u32,
    pub title: Vec<u16>,
    /// pszMainIcon as given: TD_*_ICON, a resource of `instance`, or an
    /// icon handle with TDF_USE_HICON_MAIN; whole, a 64-bit program's
    /// resource name may be above 4 GiB (#2170).
    pub icon: u64,
    pub main: Vec<u16>,
    pub content: Vec<u16>,
    pub buttons: Vec<(u32, Vec<u16>)>,
    pub default_button: u32,
    pub radios: Vec<(u32, Vec<u16>)>,
    pub default_radio: u32,
    pub verification: Vec<u16>,
    pub expanded: Vec<u16>,
    /// pszExpandedControlText and pszCollapsedControlText: the
    /// expander's label while the information is shown, and while not.
    pub expanded_label: Vec<u16>,
    pub collapsed_label: Vec<u16>,
    /// pszFooterIcon, as `icon` (an icon handle with
    /// TDF_USE_HICON_FOOTER).
    pub footer_icon: u64,
    pub footer: Vec<u16>,
    pub callback: u64,
    pub data: u64,
    /// cxWidth: the client area's width in dialog units (0: Windows'
    /// own).
    pub width: u32,
}

impl Config {
    /// Every button, the program's own first: (id, label).
    pub fn all_buttons(&self) -> Vec<(u32, Vec<u16>)> {
        let mut all = self.buttons.clone();
        all.extend(COMMON.iter().filter(|(flag, ..)| self.common & flag != 0).map(|&(_, id, label)| (id, label.encode_utf16().collect())));
        if all.is_empty() {
            all.push((IDOK, "OK".encode_utf16().collect()));
        }
        all
    }

    /// Whether the program's own buttons are command links
    /// (TDF_USE_COMMAND_LINKS, TDF_USE_COMMAND_LINKS_NO_ICON).
    pub fn links(&self) -> bool {
        self.flags & (TDF_USE_COMMAND_LINKS | TDF_USE_COMMAND_LINKS_NO_ICON) != 0 && !self.buttons.is_empty()
    }

    /// Whether the command links have no arrows
    /// (TDF_USE_COMMAND_LINKS_NO_ICON alone).
    pub fn links_without_glyph(&self) -> bool {
        self.flags & (TDF_USE_COMMAND_LINKS | TDF_USE_COMMAND_LINKS_NO_ICON) == TDF_USE_COMMAND_LINKS_NO_ICON
    }

    /// The buttons of the row at the dialog's foot: all of them, or the
    /// common ones under command links.
    pub fn row_buttons(&self) -> Vec<(u32, Vec<u16>)> {
        let all = self.all_buttons();
        if self.links() {
            all[self.buttons.len()..].to_vec()
        } else {
            all
        }
    }

    /// The expander's labels, while the information is hidden and while
    /// it is shown: Windows' own without any, and one given for both
    /// when the other is not.
    pub fn expander_labels(&self) -> (Vec<u16>, Vec<u16>) {
        let own = |text: &str| -> Vec<u16> { text.encode_utf16().collect() };
        match (self.collapsed_label.is_empty(), self.expanded_label.is_empty()) {
            (true, true) => (own("See details"), own("Hide details")),
            (true, false) => (self.expanded_label.clone(), self.expanded_label.clone()),
            (false, true) => (self.collapsed_label.clone(), self.collapsed_label.clone()),
            (false, false) => (self.collapsed_label.clone(), self.expanded_label.clone()),
        }
    }

    /// Whether the dialog has a progress bar, and whether that is a
    /// marquee as the dialog opens.
    pub fn bar(&self) -> Option<bool> {
        // (Both flags: a marquee, #961; `taskdlg.c` round 959, run
        // 50496667160, dialog 903: PBS_MARQUEE.)
        (self.flags & (TDF_SHOW_PROGRESS_BAR | TDF_SHOW_MARQUEE_PROGRESS_BAR) != 0).then_some(self.flags & TDF_SHOW_MARQUEE_PROGRESS_BAR != 0)
    }

    /// The button Enter presses: nDefaultButton when it names one, else
    /// the first.
    pub fn default_button(&self) -> u32 {
        let all = self.all_buttons();
        all.iter().map(|b| b.0).find(|&id| id == self.default_button).unwrap_or(all[0].0)
    }

    /// The radio button chosen as the dialog opens (0: none).
    pub fn first_radio(&self) -> u32 {
        if self.flags & TDF_NO_DEFAULT_RADIO_BUTTON != 0 {
            return 0;
        }
        self.radios.iter().map(|r| r.0).find(|&id| id == self.default_radio).or(self.radios.first().map(|r| r.0)).unwrap_or(0)
    }

    /// Whether closing the dialog cancels it.
    pub fn cancellable(&self) -> bool {
        self.flags & TDF_ALLOW_DIALOG_CANCELLATION != 0 || self.common & TDCBF_CANCEL_BUTTON != 0 || self.buttons.iter().any(|b| b.0 == IDCANCEL)
    }
}

/// A task dialog's progress bar as its messages left it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub low: i32,
    pub high: i32,
    pub pos: i32,
    /// PBST_NORMAL, PBST_ERROR, PBST_PAUSED.
    pub state: u32,
    pub marquee: bool,
}

impl Default for Progress {
    fn default() -> Self {
        Progress { low: 0, high: 100, pos: 0, state: 1, marquee: false }
    }
}

/// An open task dialog.
#[derive(Clone, Debug, Default)]
pub struct Task {
    pub config: Config,
    /// (id, window) of its buttons (command links too) and radio buttons.
    pub buttons: Vec<(u32, u32)>,
    pub radios: Vec<(u32, u32)>,
    pub verification: u32,
    /// The button that shows and hides the expanded information, and
    /// whether it is shown.
    pub expander: u32,
    pub open: bool,
    /// The progress bar's window and what it shows.
    pub bar: u32,
    pub progress: Progress,
    /// TDE_*'s windows: content, expanded information, footer, main
    /// instruction.
    pub elements: [u32; 4],
    pub radio: u32,
    pub verified: bool,
    /// The buttons and radio buttons (true) TDM_ENABLE_* turned off.
    pub disabled: Vec<(bool, u32)>,
    /// The buttons TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE gave the
    /// shield.
    pub shields: Vec<u32>,
    /// Where its parts are.
    pub plan: Layout,
    /// The main and the footer's icon (0: none).
    pub icons: (u32, u32),
    /// When TDF_CALLBACK_TIMER's count began (the process's ticks).
    pub started: u64,
    /// The main instruction's font, freed with the dialog.
    font: u32,
    /// How far a dialog too high for the work area is scrolled, and its
    /// scroll bar (#991).
    pub scroll: i32,
    pub scroll_bar: u32,
}

/// The open task dialogs by window (`GuiState::ext`).
#[derive(Debug, Default)]
pub struct TaskDialogs(pub std::collections::HashMap<u32, Task>);

fn with_task<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Task) -> R) -> Option<R> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<TaskDialogs>().0.get_mut(&hwnd).map(f)
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "TaskDialog" => 8,
        "TaskDialogIndirect" | "OTW_TaskDialogProc" => 4,
        _ => return None,
    })
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // A 64-bit program's strings, structure and outs whole (they may be
    // above 4 GiB), its module as the subsystem knows it (#2170).
    let whole = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    let value = match name {
        // TaskDialog(owner, instance, title, main instruction, content,
        // common buttons, icon, &button).
        "TaskDialog" => {
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, whole(1));
            let config = Config {
                owner: args[0],
                instance,
                common: args[5],
                title: text(ctx, memory, instance, whole(2)),
                main: text(ctx, memory, instance, whole(3)),
                content: text(ctx, memory, instance, whole(4)),
                icon: whole(6),
                ..Config::default()
            };
            let (button, _, _) = run(ctx, memory, config);
            let out = whole(7);
            if out != 0 {
                let _ = memory.write_u32_at(out, button);
            }
            S_OK
        }
        // TaskDialogIndirect(config, &button, &radio button, &verified).
        "TaskDialogIndirect" => match read_config_at(ctx, memory, whole(0)) {
            Some(config) => {
                let (button, radio, verified) = run(ctx, memory, config);
                // (No radio button chosen: Windows leaves *pnRadioButton
                // as it was, `taskdlg.c` run 50482663237.)
                for (index, value) in [(1, button), (2, radio), (3, u32::from(verified))] {
                    let out = whole(index);
                    if out != 0 && (index != 2 || radio != 0) {
                        let _ = memory.write_u32_at(out, value);
                    }
                }
                S_OK
            }
            None => {
                let out = whole(1);
                if out != 0 {
                    let _ = memory.write_u32_at(out, 0);
                }
                E_INVALIDARG
            }
        },
        "OTW_TaskDialogProc" => task_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// A string a task dialog is given: text, or a string resource of
/// `instance` (MAKEINTRESOURCE). `value` whole: a 64-bit program's text
/// may be above 4 GiB, its low half under 0x10000 no ID (#2170).
fn text(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, value: u64) -> Vec<u16> {
    match value {
        0 => Vec::new(),
        1..=0xFFFF => {
            let module = if instance != 0 { instance } else { ctx.image_base };
            user::resource_string_units(memory, module, value as u32).unwrap_or_default()
        }
        _ => unicode::read_wstr_at(memory, value),
    }
}

/// TASKDIALOGCONFIG's size: 24 fields of 4 bytes, or 8 of 4 and 16
/// pointers, packed (the structure has no padding).
pub fn config_size(ptr_size: u32) -> u32 {
    if ptr_size == 8 {
        160
    } else {
        96
    }
}

/// The TASKDIALOGCONFIG at `va` in the process's layout; None without
/// one or with another cbSize.
pub fn read_config(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> Option<Config> {
    read_config_at(ctx, memory, u64::from(va))
}

/// [`read_config`] of a TASKDIALOGCONFIG at its whole address: a 64-bit
/// program's (packed, 160 bytes), its strings and its button arrays may
/// be above 4 GiB, and its module's high view is the one the subsystem
/// knows at its low address (#2170).
pub fn read_config_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> Option<Config> {
    let ptr_size = memory.ptr_size();
    if va == 0 || memory.read_u32_at(va)? != config_size(ptr_size) {
        return None;
    }
    let mut at = va + 4;
    let mut next = |memory: &mut dyn GuestMemory, pointer: bool| -> u64 {
        let value = if pointer { memory.read_ptr_at(at).unwrap_or(0) } else { u64::from(memory.read_u32_at(at).unwrap_or(0)) };
        at += u64::from(if pointer { ptr_size } else { 4 });
        value
    };
    let owner = next(memory, true) as u32;
    let instance = next(memory, true);
    let instance = crate::win32::vmem::images::internal_address(ctx, memory, instance);
    let flags = next(memory, false) as u32;
    let common = next(memory, false) as u32;
    let title = next(memory, true);
    let icon = next(memory, true);
    let main = next(memory, true);
    let content = next(memory, true);
    let (button_count, buttons, default_button) = (next(memory, false) as u32, next(memory, true), next(memory, false) as u32);
    let (radio_count, radios, default_radio) = (next(memory, false) as u32, next(memory, true), next(memory, false) as u32);
    let verification = next(memory, true);
    let expanded = next(memory, true);
    let (expanded_label, collapsed_label, footer_icon) = (next(memory, true), next(memory, true), next(memory, true));
    let footer = next(memory, true);
    let callback = next(memory, true);
    let data = next(memory, true);
    let width = next(memory, false) as u32;
    // TASKDIALOG_BUTTON: an id and its text, packed.
    let list = |memory: &mut dyn GuestMemory, count: u32, array: u64| -> Vec<(u32, Vec<u16>)> {
        (0..count.min(64))
            .filter(|_| array != 0)
            .map(|i| {
                let entry = array + u64::from(i * (4 + ptr_size));
                let (id, label) = (memory.read_u32_at(entry).unwrap_or(0), memory.read_ptr_at(entry + 4).unwrap_or(0));
                (id, text(ctx, memory, instance, label))
            })
            .collect()
    };
    let (buttons, radios) = (list(memory, button_count, buttons), list(memory, radio_count, radios));
    let config = Config {
        owner,
        instance,
        flags,
        common,
        title: text(ctx, memory, instance, title),
        icon,
        main: text(ctx, memory, instance, main),
        content: text(ctx, memory, instance, content),
        buttons,
        default_button,
        radios,
        default_radio,
        verification: text(ctx, memory, instance, verification),
        expanded: text(ctx, memory, instance, expanded),
        expanded_label: text(ctx, memory, instance, expanded_label),
        collapsed_label: text(ctx, memory, instance, collapsed_label),
        footer_icon,
        footer: text(ctx, memory, instance, footer),
        callback,
        data,
        width,
    };
    Some(config)
}

/// Text with its `<a ...>` and `</a>` marks taken out: a hyperlink's text
/// plain.
pub fn without_links(text: &[u16]) -> Vec<u16> {
    let (open, close, slash, a) = (u16::from(b'<'), u16::from(b'>'), u16::from(b'/'), [u16::from(b'a'), u16::from(b'A')]);
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let tag = text[i] == open
            && match text.get(i + 1) {
                Some(&u) if a.contains(&u) => text.get(i + 2).is_some_and(|&n| n == close || n == u16::from(b' ')),
                Some(&u) if u == slash => text.get(i + 2).is_some_and(|u| a.contains(u)) && text.get(i + 3) == Some(&close),
                _ => false,
            };
        match (tag, text[i..].iter().position(|&u| u == close)) {
            (true, Some(end)) => i += end + 1,
            _ => {
                out.push(text[i]);
                i += 1;
            }
        }
    }
    out
}

/// Tell the dialog's callback; its answer (S_OK without one).
fn tell(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, wparam: u32) -> u32 {
    tell_with(ctx, memory, hwnd, code, wparam, 0)
}

fn tell_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, wparam: u32, lparam: u32) -> u32 {
    let Some((callback, data)) = with_task(ctx, hwnd, |t| (t.config.callback, t.config.data)) else { return S_OK };
    if callback == 0 {
        return S_OK;
    }
    memory.call_guest_at(callback, &[u64::from(hwnd), u64::from(code), u64::from(wparam), u64::from(lparam), data]).unwrap_or(0) as u32
}

/// The configuration as it is shown and measured: with
/// TDF_ENABLE_HYPERLINKS, the content, expanded information and footer
/// without their `<a>` marks.
fn as_shown(config: &Config) -> Config {
    let mut shown = config.clone();
    if config.flags & TDF_ENABLE_HYPERLINKS != 0 {
        for element in [&mut shown.content, &mut shown.expanded, &mut shown.footer] {
            *element = without_links(element);
        }
    }
    shown
}
