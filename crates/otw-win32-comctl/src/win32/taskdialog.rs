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
    unicode, user, ApiContext, ApiOutcome, GuestMemory,
};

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
    /// icon handle with TDF_USE_HICON_MAIN.
    pub icon: u32,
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
    pub footer_icon: u32,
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
    let value = match name {
        // TaskDialog(owner, instance, title, main instruction, content,
        // common buttons, icon, &button).
        "TaskDialog" => {
            let instance = args[1];
            let config = Config {
                owner: args[0],
                instance,
                common: args[5],
                title: text(ctx, memory, instance, u64::from(args[2])),
                main: text(ctx, memory, instance, u64::from(args[3])),
                content: text(ctx, memory, instance, u64::from(args[4])),
                icon: args[6],
                ..Config::default()
            };
            let (button, _, _) = run(ctx, memory, config);
            if args[7] != 0 {
                let _ = memory.write_u32(args[7], button);
            }
            S_OK
        }
        // TaskDialogIndirect(config, &button, &radio button, &verified).
        "TaskDialogIndirect" => match read_config(ctx, memory, args[0]) {
            Some(config) => {
                let (button, radio, verified) = run(ctx, memory, config);
                // (No radio button chosen: Windows leaves *pnRadioButton
                // as it was, `taskdlg.c` run 50482663237.)
                for (va, value) in [(args[1], button), (args[2], radio), (args[3], u32::from(verified))] {
                    if va != 0 && (va != args[2] || radio != 0) {
                        let _ = memory.write_u32(va, value);
                    }
                }
                S_OK
            }
            None => {
                if args[1] != 0 {
                    let _ = memory.write_u32(args[1], 0);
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
/// `instance` (MAKEINTRESOURCE).
fn text(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, value: u64) -> Vec<u16> {
    match value {
        0 => Vec::new(),
        1..=0xFFFF => {
            let module = if instance != 0 { instance } else { ctx.image_base };
            user::resource_string_units(memory, module, value as u32).unwrap_or_default()
        }
        _ => unicode::read_wstr(memory, value as u32),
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
    let ptr_size = memory.ptr_size();
    if va == 0 || memory.read_u32(va)? != config_size(ptr_size) {
        return None;
    }
    let mut at = va + 4;
    let mut next = |memory: &mut dyn GuestMemory, pointer: bool| -> u64 {
        let value = if pointer { memory.read_ptr(at).unwrap_or(0) } else { u64::from(memory.read_u32(at).unwrap_or(0)) };
        at += if pointer { ptr_size } else { 4 };
        value
    };
    let owner = next(memory, true) as u32;
    let instance = next(memory, true) as u32;
    let flags = next(memory, false) as u32;
    let common = next(memory, false) as u32;
    let title = next(memory, true);
    let icon = next(memory, true) as u32;
    let main = next(memory, true);
    let content = next(memory, true);
    let (button_count, buttons, default_button) = (next(memory, false) as u32, next(memory, true) as u32, next(memory, false) as u32);
    let (radio_count, radios, default_radio) = (next(memory, false) as u32, next(memory, true) as u32, next(memory, false) as u32);
    let verification = next(memory, true);
    let expanded = next(memory, true);
    let (expanded_label, collapsed_label, footer_icon) = (next(memory, true), next(memory, true), next(memory, true) as u32);
    let footer = next(memory, true);
    let callback = next(memory, true);
    let data = next(memory, true);
    let width = next(memory, false) as u32;
    // TASKDIALOG_BUTTON: an id and its text, packed.
    let list = |memory: &mut dyn GuestMemory, count: u32, array: u32| -> Vec<(u32, Vec<u16>)> {
        (0..count.min(64))
            .filter(|_| array != 0)
            .map(|i| {
                let entry = array + i * (4 + ptr_size);
                let (id, label) = (memory.read_u32(entry).unwrap_or(0), memory.read_ptr(entry + 4).unwrap_or(0));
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

/// Where a task dialog's parts go in its client area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub client: (i32, i32),
    pub icon: Option<Rect>,
    pub main: Option<Rect>,
    pub content: Option<Rect>,
    /// The expanded information, while it is shown.
    pub expanded: Option<Rect>,
    pub progress: Option<Rect>,
    pub verification: Option<Rect>,
    pub expander: Option<Rect>,
    pub radios: Vec<Rect>,
    /// The command links.
    pub links: Vec<Rect>,
    /// The buttons of the row.
    pub buttons: Vec<Rect>,
    pub footer_icon: Option<Rect>,
    pub footer: Option<Rect>,
    /// A dialog too high for the work area scrolls (`layout_within`).
    pub scroll: Option<Scroll>,
}

/// How a dialog too high for the work area scrolls (#991).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scroll {
    /// The vertical scroll bar.
    pub bar: Rect,
    /// How high what scrolls is, and how much of it shows (its
    /// SCROLLINFO: max total - 1, page).
    pub total: i32,
    pub page: i32,
    /// Whether the content alone scrolls, in its own panel; else the
    /// whole client area.
    pub content: bool,
}

impl Layout {
    /// Every part from `y` down moved `dy`.
    fn shift_below(&mut self, y: i32, dy: i32) {
        let moved = |r: &mut Rect| {
            if r.top >= y {
                *r = r.offset(0, dy);
            }
        };
        for r in [&mut self.icon, &mut self.main, &mut self.expanded, &mut self.progress, &mut self.verification, &mut self.expander, &mut self.footer_icon, &mut self.footer].into_iter().flatten() {
            moved(r);
        }
        for r in self.radios.iter_mut().chain(&mut self.links).chain(&mut self.buttons) {
            moved(r);
        }
    }
}

/// A scroll bar's width.
const SCROLL_BAR: i32 = 17;
const WM_VSCROLL: u32 = 0x0115;
const SB_THUMBTRACK: u32 = 5;
/// How far a scroll bar's arrow scrolls a dialog.
const SCROLL_LINE: i32 = 10;
/// The lowest panel the content scrolls in; lower, the whole client
/// area scrolls instead (#1010; `taskdlg.c` round 1010, run 50509623542:
/// a panel 40 high on Windows Server 2025 and 2022, none of 39).
const LEAST_PAGE: i32 = 40;

/// What of a dialog is there besides what its configuration says: its
/// icons, and whether its expanded information is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub icon: bool,
    pub footer_icon: bool,
    pub open: bool,
}

/// The margin round the dialog's parts, and between its icon and its
/// texts.
const MARGIN: i32 = 10;
const ICON: i32 = 32;
/// Between the main instruction and the content, and above and below
/// the radio buttons.
const GAP: i32 = 15;
const BUTTON_HEIGHT: i32 = 23;
const BUTTON_GAP: i32 = 6;
/// A button is no narrower, and its label has this much round it.
const BUTTON_WIDTH: i32 = 68;
const BUTTON_PADDING: i32 = 36;
/// Buttons that need widths this close to one another are as wide as
/// the widest of them.
const BUTTON_ALIKE: i32 = 12;
/// Above and below the row of buttons, in its panel (the first pixel is
/// the line between the panels).
const ROW_MARGIN: i32 = 9;
const RADIO_HEIGHT: i32 = 17;
const RADIO_PITCH: i32 = 22;
/// The verification box: this much wider than its label, this high.
const CHECK_PADDING: i32 = 29;
const CHECK_HEIGHT: i32 = 20;
/// The expander: as much wider than the wider of its two labels, this
/// high.
const EXPANDER_HEIGHT: i32 = 21;
const BAR_HEIGHT: i32 = 15;
/// The footer's icon, 2 further in than the texts, and where the
/// footer's text begins beside it.
const FOOTER_ICON: i32 = 16;
const FOOTER_TEXT: i32 = 35;
/// Between what is at the left of the buttons' row and the buttons.
const ROW_GAP: i32 = 22;
/// The client area is this wide at 96 dpi unless the buttons need more
/// or the program asks for a width.
const CLIENT_WIDTH: i32 = 350;

/// The buttons' widths from their labels' (#907, `taskdlg.c`, run
/// 50482663237): a label and 36, 68 at least; then, from the widest
/// down, every button that needs no less than 12 below a width gets
/// that width ("OK" 68 beside "The first" 79: both 79; beside "The
/// firsti" 82: 68 and 82; buttons needing 68, 79 and 91: 68, 91, 91).
pub fn button_widths(labels: &[i32]) -> Vec<i32> {
    let mut widths: Vec<i32> = labels.iter().map(|w| (w + BUTTON_PADDING).max(BUTTON_WIDTH)).collect();
    let mut order: Vec<usize> = (0..widths.len()).collect();
    order.sort_by_key(|&i| core::cmp::Reverse(widths[i]));
    let mut at = 0;
    while at < order.len() {
        let widest = widths[order[at]];
        while at < order.len() && widths[order[at]] >= widest - BUTTON_ALIKE {
            widths[order[at]] = widest;
            at += 1;
        }
    }
    widths
}

/// Lay a dialog out as Windows does at 96 dpi (#907, #906; `taskdlg.c`,
/// runs 50480684908 to 50482663237, testdata/taskdialog-windows.txt):
/// `measure(text, main instruction's font, room)` is a text's size
/// wrapped into `room` pixels.
///
/// - the icon, 32 square, 10 from the left and the top; the texts 10
///   right of it (10 from the left without one) and 10 from the right;
/// - the main instruction 10 from the top, the content 15 below it (15
///   from the top without a main instruction); with an expander that
///   opens here, 10 and, while it is open, the expanded information;
///   the progress bar 15 below, 15 high; the radio buttons 15 below (10
///   below the bar), 10 further in and 10 further from the right, 17
///   high and 22 apart; the command links 15 below, one under another;
///   the panel ends 15 below the last of them (10 below the bar or the
///   links), and no less than 10 below the icon;
/// - the row of buttons 9 below that and 9 above the end of its panel,
///   23 high, at the right, 6 apart (`button_widths`); at the left of
///   the row the verification box, its label and 29 wide, 20 high, 1
///   below the buttons' top, or the expander, 21 high, there; with both
///   the expander at the buttons' top and the box under it, and the
///   panel ends 9 below the box; no row without anything in it;
/// - the footer 11 below the row's panel and 9 above the end, beside
///   its icon (16 square, 12 from the left; the text 35 from it);
/// - with TDF_EXPAND_FOOTER_AREA the expanded information below all
///   that, 11 below and 9 above the end;
/// - the client area 350 wide, cxWidth dialog units of 2 pixels if the
///   program gives one, or what the row needs: 10, the wider of the
///   verification box and the expander, 22, the buttons, 10.
///
/// Without cxWidth, Windows makes a dialog wider (#961; `taskdlg.c`
/// round 959, runs 50496667160 and 50497380981): see `client_width`.
/// A command link is as high as its BCM_GETIDEALSIZE for its width
/// (`controls::command_link_ideal`, its title in the main
/// instruction's font and its note in the content's).
pub fn layout(config: &Config, shown: Shown, measure: &dyn Fn(&[u16], bool, i32) -> (i32, i32)) -> Layout {
    let single = |text: &[u16]| measure(text, false, i32::MAX).0;
    let labels: Vec<i32> = config.row_buttons().iter().map(|(_, label)| single(&label_shown(label))).collect();
    let widths = button_widths(&labels);
    let row: i32 = widths.iter().sum::<i32>() + BUTTON_GAP * (widths.len() as i32 - 1).max(0);
    let check = if config.verification.is_empty() { 0 } else { single(&label_shown(&config.verification)) + CHECK_PADDING };
    let expander = if config.expanded.is_empty() {
        0
    } else {
        let (collapsed, expanded) = config.expander_labels();
        single(&label_shown(&collapsed)).max(single(&label_shown(&expanded))) + CHECK_PADDING
    };
    let wanted = if config.width != 0 { config.width as i32 * 2 } else { CLIENT_WIDTH };
    let least = wanted.max(MARGIN + check.max(expander) + ROW_GAP + row + MARGIN);
    if config.width != 0 {
        return layout_at(config, shown, measure, least);
    }
    let left = if shown.icon { MARGIN + ICON + MARGIN } else { MARGIN };
    let mut width = least;
    if config.flags & TDF_SIZE_TO_CONTENT != 0 {
        let text = measure(&config.main, true, i32::MAX).0.max(single(&config.content));
        width = width.max((text + left + 2 * MARGIN).min(WIDEST_TO_CONTENT));
    }
    if config.links() {
        let widest = config.buttons.iter().map(|(_, label)| {
            let (title, note) = link_parts(label);
            controls::command_link_ideal(&title, &note, controls::command_link_padding(false, !config.links_without_glyph()), i32::MAX, &|t| measure(t, true, i32::MAX).0, &|t| single(t)).0
        });
        width = width.max(widest.max().unwrap_or(0).min(WIDEST_LINKS));
    }
    let high = layout_at(config, shown, measure, width.max(WIDEST_TO_CONTENT)).client.1;
    width = width.max(width_for_height(high));
    if config.links() {
        width = width.min(WIDEST_LINKS).max(least);
    }
    layout_at(config, shown, measure, width)
}

/// The dialog laid out no higher than `tallest` (its client area in the
/// work area; #991, `taskdlg.c` round 991, runs 50504412777 and 50505114731, dialogs 9912
/// to 9918 on work areas 720 and 728 high, client areas 681 and 689):
/// as wide as its whole height asks (`width_for_height`), and then
/// - with content (and expanded information shown in its area, #1010:
///   `content_panel`) higher than what is too much, it alone scrolls: its
///   text broken into 17 less, shown in a panel that much lower than it
///   (at least `LEAST_PAGE`), a scroll bar 17 wide right of it as high as
///   the panel, the parts below moved up;
/// - otherwise the whole client area scrolls, laid out 17 narrower, the
///   scroll bar along its right edge.
pub fn layout_within(config: &Config, shown: Shown, measure: &dyn Fn(&[u16], bool, i32) -> (i32, i32), tallest: i32) -> Layout {
    let plan = layout(config, shown, measure);
    if plan.client.1 <= tallest {
        return plan;
    }
    let width = plan.client.0;
    let too_much = plan.client.1 - tallest;
    if content_panel(config, &plan).is_some_and(|panel| panel.height() > too_much) {
        let mut plan = layout_at_inset(config, shown, measure, width, SCROLL_BAR);
        let panel = content_panel(config, &plan).unwrap_or_default();
        let too_much = plan.client.1 - tallest;
        let page = panel.height() - too_much;
        if page >= LEAST_PAGE {
            plan.shift_below(panel.bottom, -too_much);
            plan.client.1 = tallest;
            plan.scroll = Some(Scroll { bar: Rect::sized(panel.right, panel.top, SCROLL_BAR, page), total: panel.height(), page, content: true });
            return plan;
        }
    }
    let mut plan = layout_at(config, shown, measure, width - SCROLL_BAR);
    let total = plan.client.1;
    plan.client = (width, tallest);
    plan.scroll = Some(Scroll { bar: Rect::sized(width - SCROLL_BAR, 0, SCROLL_BAR, tallest), total, page: tallest, content: false });
    plan
}

/// What scrolls in a panel of its own in a dialog too high for the work
/// area: the content and, shown in the content's area (not
/// TDF_EXPAND_FOOTER_AREA), the expanded information 10 below it, the
/// content's place kept without content (#1010; `taskdlg.c` round 1010,
/// runs 50509448493 and 50509623542, dialogs 10102 to 10104: a line of content and 60 lines
/// of expanded information scroll 925 in a panel at 46; without content
/// 910, the information at 56; in the footer's area the whole client
/// area scrolls).
fn content_panel(config: &Config, plan: &Layout) -> Option<Rect> {
    let expanded = plan.expanded.filter(|_| config.flags & TDF_EXPAND_FOOTER_AREA == 0);
    match (plan.content, expanded) {
        (Some(content), Some(expanded)) => Some(Rect::new(content.left, content.top, content.right, expanded.bottom)),
        (Some(content), None) => Some(content),
        (None, Some(expanded)) => Some(Rect::new(expanded.left, expanded.top - MARGIN, expanded.right, expanded.bottom)),
        (None, None) => None,
    }
}

/// Where a scroll bar's code (SB_*) and thumb take a dialog scrolled
/// `pos` of `total` with `page` showing: an arrow 10, a page the page,
/// SB_TOP and SB_BOTTOM the ends, no further than `total - page` (#991;
/// run 50505114731: 10, then a page and SB_BOTTOM 321 of 900 by 579,
/// 179 of 860 by 681).
pub fn scrolled(pos: i32, code: u32, thumb: i32, total: i32, page: i32) -> i32 {
    let next = match code {
        0 => pos - SCROLL_LINE,
        1 => pos + SCROLL_LINE,
        2 => pos - page,
        3 => pos + page,
        4 | 5 => thumb,
        6 => 0,
        7 => total,
        _ => pos,
    };
    next.clamp(0, (total - page).max(0))
}

/// TDF_SIZE_TO_CONTENT's widest: the text's width, 20 and where it
/// begins (10, 52 beside the icon), no wider than this (#961; `taskdlg.c`
/// round 959, run 50496667160: content 369 wide, 399; 493, 523; 555
/// and more, 556; beside the icon 307, 379).
const WIDEST_TO_CONTENT: i32 = 556;
/// With command links: as wide as the widest link's ideal width (its
/// title or note on a line and what surrounds it: a note 369 wide is
/// 409, without the arrows 383), and as high as the rule of
/// `width_for_height` asks, but no wider than this (run 50496667160).
const WIDEST_LINKS: i32 = 540;

/// The width Windows gives a dialog as high as `height` (#961, #992;
/// `taskdlg.c` round 959, run 50497380981: a dialog laid out first
/// 556 wide, then made as wide as its height there asks, its texts
/// wrapped again in that width): the whole square root of 210 times the
/// height, in steps of 5/3 of a pixel. The widths it gives keep to
/// that lattice (ending in 0, 1 or 3 modulo 5) and every one of the 124
/// distinct heights from 221 to 672 measured is exact, where the closest
/// smooth rule, round(sqrt(576.8 (h - 4)) + 4), was a pixel off for one
/// in four.
pub fn width_for_height(height: i32) -> i32 {
    if height <= 0 {
        return 0;
    }
    let units = (210 * height as u64).isqrt();
    (units * 5 / 3) as i32
}

/// A command link's title and its note: a button's text up to its first
/// line feed, and after it.
pub fn link_parts(label: &[u16]) -> (Vec<u16>, Vec<u16>) {
    match label.iter().position(|&u| u == u16::from(b'\n')) {
        Some(at) => (label[..at].to_vec(), label[at + 1..].to_vec()),
        None => (label.to_vec(), Vec::new()),
    }
}

/// The dialog's parts laid out `client_w` wide.
fn layout_at(config: &Config, shown: Shown, measure: &dyn Fn(&[u16], bool, i32) -> (i32, i32), client_w: i32) -> Layout {
    layout_at_inset(config, shown, measure, client_w, 0)
}

/// The dialog's parts laid out `client_w` wide, the content `inset`
/// narrower (for a scroll bar beside it).
fn layout_at_inset(config: &Config, shown: Shown, measure: &dyn Fn(&[u16], bool, i32) -> (i32, i32), client_w: i32, inset: i32) -> Layout {
    let single = |text: &[u16]| measure(text, false, i32::MAX).0;
    let labels: Vec<i32> = config.row_buttons().iter().map(|(_, label)| single(&label_shown(label))).collect();
    let widths = button_widths(&labels);
    let row: i32 = widths.iter().sum::<i32>() + BUTTON_GAP * (widths.len() as i32 - 1).max(0);
    let check = if config.verification.is_empty() { 0 } else { single(&label_shown(&config.verification)) + CHECK_PADDING };
    let expander = if config.expanded.is_empty() {
        0
    } else {
        let (collapsed, expanded) = config.expander_labels();
        single(&label_shown(&collapsed)).max(single(&label_shown(&expanded))) + CHECK_PADDING
    };
    let below = config.flags & TDF_EXPAND_FOOTER_AREA != 0;
    let left = if shown.icon { MARGIN + ICON + MARGIN } else { MARGIN };
    let room = client_w - left - MARGIN;
    let mut out = Layout { icon: shown.icon.then(|| Rect::sized(MARGIN, MARGIN, ICON, ICON)), ..Layout::default() };
    let block = |text: &[u16], big: bool, x: i32, y: i32| -> Rect {
        let room = client_w - x - MARGIN;
        Rect::sized(x, y, room, if text.is_empty() { 0 } else { measure(text, big, room).1 })
    };
    let mut y = MARGIN;
    if !config.main.is_empty() {
        let rect = block(&config.main, true, left, y);
        y = rect.bottom + GAP;
        out.main = Some(rect);
    } else {
        y += 5;
    }
    // (Without content its place is still there, nothing high.)
    let content = {
        let room = client_w - left - MARGIN - inset;
        Rect::sized(left, y, room, if config.content.is_empty() { 0 } else { measure(&config.content, false, room).1 })
    };
    y = content.bottom;
    out.content = (!config.content.is_empty()).then_some(content);
    if expander > 0 && !below {
        y += MARGIN;
        if shown.open {
            // (In the content's panel, as narrow as the content.)
            let room = client_w - left - MARGIN - inset;
            let rect = Rect::sized(left, y, room, if config.expanded.is_empty() { 0 } else { measure(&config.expanded, false, room).1 });
            y = rect.bottom;
            out.expanded = Some(rect);
        }
    }
    // What the next part is below the last, and the panel's end below
    // the last of all.
    let (mut gap, mut end) = (GAP, GAP);
    if config.bar().is_some() {
        let rect = Rect::sized(left, y + GAP, room, BAR_HEIGHT);
        y = rect.bottom;
        out.progress = Some(rect);
        (gap, end) = (MARGIN, MARGIN);
    }
    if !config.radios.is_empty() {
        y += gap;
        for _ in &config.radios {
            out.radios.push(Rect::sized(left + MARGIN, y, room - 2 * MARGIN, RADIO_HEIGHT));
            y += RADIO_PITCH;
        }
        y -= RADIO_PITCH - RADIO_HEIGHT;
        (gap, end) = (GAP, GAP);
    }
    if config.links() {
        y += gap;
        let padding = controls::command_link_padding(false, !config.links_without_glyph());
        for (_, label) in &config.buttons {
            let (title, note) = link_parts(label);
            let height = controls::command_link_ideal(&title, &note, padding, room, &|t| measure(t, true, i32::MAX).0, &|t| single(t)).1;
            out.links.push(Rect::sized(left, y, room, height));
            y += height;
        }
        end = MARGIN;
    }
    y += end;
    if shown.icon {
        y = y.max(MARGIN + ICON + MARGIN);
    }
    // The row's panel.
    if !widths.is_empty() || check > 0 || expander > 0 {
        let top = y + ROW_MARGIN;
        let mut bottom = if widths.is_empty() { top } else { top + BUTTON_HEIGHT };
        if expander > 0 {
            let rect = Rect::sized(MARGIN, top + i32::from(check == 0), expander, EXPANDER_HEIGHT);
            bottom = bottom.max(rect.bottom);
            out.expander = Some(rect);
        }
        if check > 0 {
            let rect = Rect::sized(MARGIN, out.expander.map_or(top + 1, |e| e.bottom), check, CHECK_HEIGHT);
            bottom = bottom.max(rect.bottom);
            out.verification = Some(rect);
        }
        let mut x = client_w - MARGIN - row;
        for width in widths {
            out.buttons.push(Rect::sized(x, top, width, BUTTON_HEIGHT));
            x += width + BUTTON_GAP;
        }
        y = bottom + ROW_MARGIN;
    }
    if !config.footer.is_empty() {
        let top = y + ROW_MARGIN + 2;
        let rect = block(&config.footer, false, if shown.footer_icon { FOOTER_TEXT } else { MARGIN }, top);
        let mut bottom = rect.bottom;
        if shown.footer_icon {
            let icon = Rect::sized(MARGIN + 2, top, FOOTER_ICON, FOOTER_ICON);
            bottom = bottom.max(icon.bottom);
            out.footer_icon = Some(icon);
        }
        out.footer = Some(rect);
        y = bottom + ROW_MARGIN;
    }
    if expander > 0 && below && shown.open {
        let rect = block(&config.expanded, false, MARGIN, y + ROW_MARGIN + 2);
        y = rect.bottom + ROW_MARGIN;
        out.expanded = Some(rect);
    }
    out.client = (client_w, y);
    out
}

/// A button's label as it is measured: without its mnemonic's mark.
fn label_shown(label: &[u16]) -> Vec<u16> {
    let amp = u16::from(b'&');
    let mut out = Vec::with_capacity(label.len());
    let mut units = label.iter();
    while let Some(&unit) = units.next() {
        if unit == amp {
            out.extend(units.next());
        } else {
            out.push(unit);
        }
    }
    out
}

/// The system icon TD_*_ICON names (IDI_*), if `icon` is one.
fn stock_icon(icon: u32) -> Option<u32> {
    match icon {
        0xFFFF => Some(32515), // TD_WARNING_ICON: IDI_EXCLAMATION
        0xFFFE => Some(32513), // TD_ERROR_ICON: IDI_HAND
        0xFFFD => Some(32516), // TD_INFORMATION_ICON: IDI_ASTERISK
        0xFFFC => Some(32518), // TD_SHIELD_ICON: IDI_SHIELD
        _ => None,
    }
}

/// Where a dialog `size` big goes (#907; `taskdlg.c`, run 50480684908):
/// in the middle of the work area, or of `over` (the owner's window,
/// TDF_POSITION_RELATIVE_TO_WINDOW), then up and left by its frame's
/// left and top (`frame`: Windows centres the window's size and takes
/// the place it finds for the client area's: a 366 x 141 dialog on a
/// 1024 x 720 work area is at 321, 258, its frame 8 and 31), and not
/// left of or above the work area.
pub fn place(work: Rect, over: Option<Rect>, size: (i32, i32), frame: (i32, i32)) -> (i32, i32) {
    let area = over.unwrap_or(work);
    let x = area.left + (area.width() - size.0) / 2 - frame.0;
    let y = area.top + (area.height() - size.1) / 2 - frame.1;
    (x.max(work.left), y.max(work.top))
}

/// The icon `value` names, as pszMainIcon and pszFooterIcon do: an icon
/// handle (`handle`: TDF_USE_HICON_*), a TD_*_ICON, or a resource of
/// the program's; 0 without one.
fn icon_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, config: &Config, value: u32, handle: bool) -> u32 {
    if handle {
        value
    } else if let Some(id) = stock_icon(value) {
        user::load_icon(ctx, memory, 0, id)
    } else if value != 0 && config.instance != 0 {
        user::load_icon(ctx, memory, config.instance, value)
    } else {
        0
    }
}

/// The dialog's styles for a configuration (`taskdlg.c`: 96C00284 and
/// 00010101 shown): DS_SETFOREGROUND | DS_MODALFRAME | DS_3DLOOK,
/// WS_EX_CONTROLPARENT | WS_EX_WINDOWEDGE | WS_EX_DLGMODALFRAME; a close
/// box only where closing cancels, or with the minimize box of
/// TDF_CAN_BE_MINIMIZED (96CA0284); TDF_RTL_LAYOUT is WS_EX_LAYOUTRTL
/// (00410101).
pub fn styles(config: &Config) -> (u32, u32) {
    let minimize = config.flags & TDF_CAN_BE_MINIMIZED != 0;
    let style = user::WS_POPUP
        | user::WS_CAPTION
        | user::WS_CLIPSIBLINGS
        | user::WS_CLIPCHILDREN
        | 0x284
        | if config.cancellable() || minimize { user::WS_SYSMENU } else { 0 }
        | if minimize { user::WS_MINIMIZEBOX } else { 0 };
    let ex_style = user::WS_EX_DLGMODALFRAME | 0x0001_0100 | if config.flags & TDF_RTL_LAYOUT != 0 { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
    (style, ex_style)
}

/// The dialog's title: the program's name without one.
fn title_of(ctx: &ApiContext, config: &Config) -> Vec<u16> {
    if config.title.is_empty() {
        let path = ctx.shared.borrow().program_path.clone();
        let name = path.rsplit(|&c| c == b'\\').next().unwrap_or(&path).to_vec();
        unicode::ansi_to_wide(&name)
    } else {
        config.title.clone()
    }
}

/// Where the dialog's parts go now, and its texts wrapped as they were
/// measured (a static breaks lines at line feeds): content, expanded
/// information, footer, main instruction.
fn plan_of(ctx: &ApiContext, task: &Task) -> (Layout, [Vec<u16>; 4]) {
    let shown_config = as_shown(&task.config);
    let (config, shell, big) = (&shown_config, controls::shell_dialog_font(ctx), task.font);
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(crate::win32::gdi::DcTarget::Memory);
    let font = |main: bool| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = if main { big } else { shell };
        }
    };
    let measure = |text: &[u16], main: bool, room: i32| -> (i32, i32) {
        font(main);
        let extent = |units: &[u16]| controls::label_extent(ctx, hdc, units);
        let wrapped = controls::wrap_text(|units| extent(units).0, text, room);
        let lines: Vec<&[u16]> = wrapped.split(|&u| u == u16::from(b'\n')).collect();
        (lines.iter().map(|l| extent(l).0).max().unwrap_or(0), extent(&[u16::from(b'X')]).1.max(1) * lines.len() as i32)
    };
    let shown = Shown { icon: task.icons.0 != 0, footer_icon: task.icons.1 != 0, open: task.open };
    // (No higher than the work area: #991.)
    let tallest = {
        let (style, ex_style) = styles(config);
        let (_, t, _, b) = user::nc_insets_for(style, ex_style, false);
        ctx.shared.borrow().gui.screen.1 - user::TASKBAR_HEIGHT - t - b
    };
    let plan = layout_within(config, shown, &measure, tallest);
    let wrap = |text: &[u16], main: bool, rect: Option<Rect>| -> Vec<u16> {
        font(main);
        controls::wrap_text(|units| controls::label_extent(ctx, hdc, units).0, text, rect.map_or(i32::MAX, |r| r.width()))
    };
    let texts = [wrap(&config.content, false, plan.content), wrap(&config.expanded, false, plan.expanded), wrap(&config.footer, false, plan.footer), wrap(&config.main, true, plan.main)];
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    (plan, texts)
}

/// Make the controls of the dialog's page as its `Task` says (its
/// configuration, whether it is expanded, what is chosen and turned off,
/// its progress bar's state), the dialog as big as they need and where
/// it is.
fn build(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let Some(mut task) = with_task(ctx, dialog, |t| t.clone()) else { return };
    let (plan, texts) = plan_of(ctx, &task);
    let config = &task.config;
    let (style, ex_style) = ctx.shared.borrow().gui.window(dialog).map_or((0, 0), |w| (w.style, w.ex_style));
    let (l, t, r, b) = user::nc_insets_for(style, ex_style, false);
    // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, dialog, 0, 0, 0, plan.client.0 + l + r, plan.client.1 + t + b, 0x2 | 0x4 | 0x10);
    let named = |units: &[u16]| (unicode::ansi_per_unit(units), Some(units.to_vec()));
    // Scrolled (#991): the whole client area by `lift`, or the content
    // in its panel by `pos`.
    let pos = plan.scroll.map_or(0, |s| task.scroll.clamp(0, (s.total - s.page).max(0)));
    let lift = if plan.scroll.is_some_and(|s| !s.content) { pos } else { 0 };
    let child_at = |memory: &mut dyn GuestMemory, class: &str, label: &[u16], style: u32, rect: Rect, id: u32| -> u32 {
        user::create_window(
            ctx,
            memory,
            user::CreateParams {
                class: class.into(),
                title: named(label).0,
                title_wide: named(label).1,
                wide: true,
                style: user::WS_CHILD | user::WS_VISIBLE | style,
                x: rect.left,
                y: rect.top,
                width: rect.width(),
                height: rect.height(),
                parent: dialog,
                menu: id,
                ..user::CreateParams::default()
            },
        )
    };
    let child = |memory: &mut dyn GuestMemory, class: &str, label: &[u16], style: u32, rect: Rect, id: u32| -> u32 { child_at(memory, class, label, style, rect.offset(0, -lift), id) };
    // SS_ICON; the footer's stretched into its 16 pixels
    // (SS_REALSIZECONTROL).
    for (rect, icon, style) in [(plan.icon, task.icons.0, 0x3), (plan.footer_icon, task.icons.1, 0x43)] {
        if let Some(rect) = rect {
            let control = child(memory, "Static", &[], style, rect, 20);
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
                window.control.check = icon;
            }
        }
    }
    // SS_NOPREFIX: the texts are shown as they are; with
    // TDF_ENABLE_HYPERLINKS the content, expanded information and footer
    // are SysLinks of their markup, LWS_TRANSPARENT (#960; `taskdlg.c`
    // round 959, run 50496667160, dialog 900: 50000001).
    //
    // Tab goes through a SysLink's links (#991; `taskdlg.c` round 991,
    // run 50505114731, dialog 9911: from OK, Cancel, the footer's link,
    // the content's three, OK again): they are tab stops, and the
    // footer's comes after the buttons (`make_element`).
    let hyperlinks = config.flags & TDF_ENABLE_HYPERLINKS != 0;
    let mut elements = [0u32; 4];
    let make_element = |memory: &mut dyn GuestMemory, index: usize| -> u32 {
        let Some(mut rect) = [plan.content, plan.expanded, plan.footer, plan.main][index] else { return 0 };
        let mut text = texts[index].clone();
        // Content (and expanded information) that scrolls in its panel
        // (#991, #1010): drawn `pos` higher, what is outside the panel
        // cut. A Static's lines above the panel are gone (and the line it
        // cuts above it shown whole); a SysLink is drawn from above its
        // window's top.
        let mut link_scroll = 0;
        if let Some(scroll) = plan.scroll.filter(|s| s.content && index < 2) {
            let (top, bottom) = (scroll.bar.top, scroll.bar.bottom);
            let moved = rect.offset(0, -pos);
            let above = (top - moved.top).max(0);
            if hyperlinks {
                link_scroll = above;
                rect = Rect::new(rect.left, moved.top + above, rect.right, moved.bottom.min(bottom));
            } else {
                let lines = text.split(|&u| u == u16::from(b'\n')).count().max(1) as i32;
                let line = (rect.height() / lines).max(1);
                let (skip, cut) = (above / line, above % line);
                if skip > 0 {
                    text = text.split(|&u| u == u16::from(b'\n')).skip(skip as usize).collect::<Vec<_>>().join(&u16::from(b'\n'));
                }
                rect = Rect::new(rect.left, moved.top + above - cut, rect.right, moved.bottom.min(bottom));
            }
            if rect.bottom <= top.max(rect.top) {
                // (All of it outside the panel: nothing high.)
                rect = Rect::new(rect.left, top, rect.right, top);
            }
        }
        if hyperlinks && index < 3 {
            let markup = [&config.content, &config.expanded, &config.footer][index];
            let link = child(memory, "SysLink", markup, crate::win32::syslink::LWS_TRANSPARENT | WS_TABSTOP, rect, 0xFFFF);
            if link_scroll != 0 {
                crate::win32::syslink::scroll_to(ctx, link, link_scroll);
            }
            link
        } else {
            child(memory, "Static", &text, 0x80, rect, 0xFFFF)
        }
    };
    for index in [0, 1, 3] {
        elements[index] = make_element(memory, index);
    }
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(elements[3]) {
        window.font = task.font;
    }
    // PBS_MARQUEE while it is one.
    let bar = plan.progress.map_or(0, |rect| child(memory, "msctls_progress32", &[], if task.progress.marquee { 0x8 } else { 0 }, rect, 0));
    let mut radios = Vec::new();
    for (index, ((id, label), rect)) in config.radios.iter().zip(&plan.radios).enumerate() {
        // BS_AUTORADIOBUTTON | BS_MULTILINE | BS_TOP (Windows' 2409),
        // the first of its group.
        let control = child(memory, "Button", label, 0x2409 | WS_TABSTOP | if index == 0 { WS_GROUP } else { 0 }, *rect, RADIO_FIRST + index as u32);
        radios.push((*id, control));
    }
    let default = config.default_button();
    let mut buttons = Vec::new();
    // The command links: BS_COMMANDLINK | BS_MULTILINE, BS_DEFCOMMANDLINK
    // for the default one (Windows' 200E and 200F).
    // The title is the label, the note BCM_SETNOTE's (#959).
    for (index, ((id, label), rect)) in config.buttons.iter().zip(&plan.links).enumerate() {
        let (title, note) = link_parts(label);
        let control = child(memory, "Button", &title, 0x200E | WS_TABSTOP | u32::from(*id == default) | if index == 0 { WS_GROUP } else { 0 }, *rect, *id);
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
            window.control.button.note = note;
            window.control.button.no_glyph = config.links_without_glyph();
        }
        buttons.push((*id, control));
    }
    for (index, ((id, label), rect)) in config.row_buttons().iter().zip(&plan.buttons).enumerate() {
        // BS_DEFPUSHBUTTON for the default one.
        let control = child(memory, "Button", label, WS_TABSTOP | u32::from(*id == default) | if index == 0 { WS_GROUP } else { 0 }, *rect, *id);
        buttons.push((*id, control));
    }
    let (collapsed, expanded) = config.expander_labels();
    let expander = plan.expander.map_or(0, |rect| child(memory, "Button", if task.open { &expanded } else { &collapsed }, WS_TABSTOP, rect, EXPANDER));
    // BS_AUTOCHECKBOX.
    let verification = plan.verification.map_or(0, |rect| child(memory, "Button", &config.verification, 0x3 | WS_TABSTOP, rect, VERIFICATION));
    elements[2] = make_element(memory, 2);
    // The scroll bar of a dialog too high for the work area (SBS_VERT),
    // the one it had kept while it scrolls.
    let mut scroll_bar = task.scroll_bar;
    match plan.scroll {
        Some(scroll) => {
            if !ctx.shared.borrow().gui.window(scroll_bar).is_some_and(|w| w.parent == dialog) {
                scroll_bar = child_at(memory, "ScrollBar", &[], 0x1, scroll.bar, 0);
            } else {
                // SWP_NOZORDER | SWP_NOACTIVATE.
                user::set_window_pos(ctx, memory, scroll_bar, 0, scroll.bar.left, scroll.bar.top, scroll.bar.width(), scroll.bar.height(), 0x4 | 0x10);
            }
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(scroll_bar) {
                window.scroll[0] = (0, scroll.total - 1, pos, scroll.page as u32);
            }
        }
        None => {
            if scroll_bar != 0 {
                user::destroy_window(ctx, memory, scroll_bar);
            }
            scroll_bar = 0;
        }
    }
    task.scroll = pos;
    task.scroll_bar = scroll_bar;
    for &(id, control) in &radios {
        set_check(ctx, control, id == task.radio);
    }
    set_check(ctx, verification, task.verified);
    for &id in &task.shields {
        if let Some(&(_, control)) = buttons.iter().find(|c| c.0 == id) {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
                window.control.button.shield = true;
            }
        }
    }
    for &(radio, id) in &task.disabled {
        let list = if radio { &radios } else { &buttons };
        if let Some(&(_, control)) = list.iter().find(|c| c.0 == id) {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
                window.disabled = true;
            }
        }
    }
    if bar != 0 {
        // PBM_SETRANGE32, PBM_SETPOS.
        user::send(ctx, memory, bar, 0x406, task.progress.low as u32, task.progress.high as u32);
        user::send(ctx, memory, bar, 0x402, task.progress.pos as u32, 0);
    }
    (task.buttons, task.radios, task.verification, task.expander, task.bar, task.elements, task.plan) = (buttons, radios, verification, expander, bar, elements, plan);
    with_task(ctx, dialog, |t| *t = task);
    controls::use_shell_font(ctx, dialog);
}

/// What of the dialog a window is, to find it again once the dialog's
/// controls have been made anew.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Button(u32),
    Radio(u32),
    Verification,
    Expander,
}

impl Task {
    fn part_of(&self, hwnd: u32) -> Option<Part> {
        if hwnd == 0 {
            None
        } else if hwnd == self.verification {
            Some(Part::Verification)
        } else if hwnd == self.expander {
            Some(Part::Expander)
        } else if let Some(button) = self.buttons.iter().find(|b| b.1 == hwnd) {
            Some(Part::Button(button.0))
        } else {
            self.radios.iter().find(|r| r.1 == hwnd).map(|r| Part::Radio(r.0))
        }
    }

    fn window_of(&self, part: Part) -> u32 {
        match part {
            Part::Verification => self.verification,
            Part::Expander => self.expander,
            Part::Button(id) => self.buttons.iter().find(|b| b.0 == id).map_or(0, |b| b.1),
            Part::Radio(id) => self.radios.iter().find(|r| r.0 == id).map_or(0, |r| r.1),
        }
    }
}

/// The dialog's controls made anew where they go now, the dialog's top
/// left where it was (as Windows keeps it when its expander is pressed,
/// an element's text is set or its page changes), and the focus on what
/// had it.
fn rebuild(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    let part = with_task(ctx, dialog, |t| t.part_of(focus)).flatten();
    let bar = with_task(ctx, dialog, |t| t.scroll_bar).unwrap_or(0);
    let old = user::children(&ctx.shared.borrow().gui, dialog);
    for control in old.into_iter().filter(|&c| c != bar) {
        user::destroy_window(ctx, memory, control);
    }
    build(ctx, memory, dialog);
    let again = part.and_then(|part| with_task(ctx, dialog, |t| t.window_of(part))).unwrap_or(0);
    if again != 0 {
        user::set_focus(ctx, memory, again);
    }
}

/// TDF_CALLBACK_TIMER's timer of the dialog, started or taken away, and
/// its count from now.
fn set_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let wanted = with_task(ctx, dialog, |t| t.config.flags & TDF_CALLBACK_TIMER != 0).unwrap_or(false);
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    let now = shared.ticks();
    shared.gui.timers.retain(|t| !(t.hwnd == dialog && t.id == TIMER));
    if wanted {
        shared.gui.timers.push(crate::win32::GuestTimer { hwnd: dialog, thread, id: TIMER, interval: TIMER_MS, proc_va: 0, due: now + u64::from(TIMER_MS) });
    }
    if let Some(task) = shared.gui.ext.get_mut::<TaskDialogs>().0.get_mut(&dialog) {
        task.started = now;
    }
}

/// A task for a configuration as its dialog opens (or its page is
/// shown): nothing chosen yet.
fn task_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, config: Config, font: u32) -> Task {
    let icons = (
        icon_of(ctx, memory, &config, config.icon, config.flags & TDF_USE_HICON_MAIN != 0),
        // (No footer, no icon of it.)
        if config.footer.is_empty() { 0 } else { icon_of(ctx, memory, &config, config.footer_icon, config.flags & TDF_USE_HICON_FOOTER != 0) },
    );
    Task {
        open: config.flags & TDF_EXPANDED_BY_DEFAULT != 0,
        verified: config.flags & TDF_VERIFICATION_FLAG_CHECKED != 0,
        progress: Progress { marquee: config.bar() == Some(true), ..Progress::default() },
        icons,
        font,
        config,
        ..Task::default()
    }
}

/// Make the dialog's windows (not shown yet) and tell its callback it is
/// there; its window, 0 if it could not be made.
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, config: Config) -> u32 {
    let big = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(crate::win32::gdi::LogFont {
        height: -16,
        width: 0,
        escapement: 0,
        weight: 400,
        italic: false,
        underline: false,
        strike: false,
        charset: 1,
        pitch: 0,
        quality: 0,
        face: b"MS Shell Dlg 2".to_vec(),
    }));
    let (style, ex_style) = styles(&config);
    let owner_top = {
        let shared = ctx.shared.borrow();
        if config.owner != 0 { shared.gui.top_level_for(config.owner).unwrap_or(config.owner) } else { 0 }
    };
    let title = title_of(ctx, &config);
    let named = |units: &[u16]| (unicode::ansi_per_unit(units), Some(units.to_vec()));
    // (Its size and its place once its parts are known.)
    let dialog = user::create_window(
        ctx,
        memory,
        user::CreateParams {
            ex_style,
            class: "#32770".into(),
            title: named(&title).0,
            title_wide: named(&title).1,
            wide: true,
            style,
            x: 0,
            y: 0,
            width: CLIENT_WIDTH,
            height: 100,
            parent: owner_top,
            ..user::CreateParams::default()
        },
    );
    if dialog == 0 {
        ctx.shared.borrow_mut().gdi.objects.remove(&big);
        return 0;
    }
    {
        // A dialog whose procedure is OTW's (as `create_dialog_from`
        // makes one): DWLP_MSGRESULT, DWLP_DLGPROC, DWLP_USER.
        let proc_va = ctx.builtin_proc("OTW_TaskDialogProc");
        let mut shared = ctx.shared.borrow_mut();
        let x64 = shared.x64;
        if let Some(window) = shared.gui.window_mut(dialog) {
            window.dlg_proc = proc_va;
            let size = if x64 { 48 } else { 12 };
            if window.extra.len() < size {
                window.extra.resize(size, 0);
            }
            if !x64 {
                window.extra[4..8].copy_from_slice(&proc_va.to_le_bytes());
            }
        }
    }
    let first_radio = config.first_radio();
    let over = (config.flags & TDF_POSITION_RELATIVE_TO_WINDOW != 0 && config.owner != 0).then(|| user::window_screen_rect(&ctx.shared.borrow().gui, config.owner));
    let task = task_for(ctx, memory, config, big);
    ctx.shared.borrow_mut().gui.ext.get_mut::<TaskDialogs>().0.insert(dialog, task);
    build(ctx, memory, dialog);
    let (sw, sh, w, h) = {
        let shared = ctx.shared.borrow();
        let (w, h) = shared.gui.window(dialog).map_or((0, 0), |w| (w.width, w.height));
        (shared.gui.screen.0, shared.gui.screen.1, w, h)
    };
    let (l, t, _, _) = user::nc_insets_for(style, ex_style, false);
    let (x, y) = place(Rect::new(0, 0, sw, sh - user::TASKBAR_HEIGHT), over, (w, h), (l, t));
    // SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, dialog, 0, x, y, 0, 0, 0x1 | 0x4 | 0x10);
    set_timer(ctx, memory, dialog);
    tell(ctx, memory, dialog, TDN_DIALOG_CONSTRUCTED, 0);
    tell(ctx, memory, dialog, TDN_CREATED, 0);
    if first_radio != 0 {
        choose_radio(ctx, dialog, first_radio);
        tell(ctx, memory, dialog, TDN_RADIO_BUTTON_CLICKED, first_radio);
    }
    dialog
}

/// TDM_NAVIGATE_PAGE: the dialog shows another configuration's page, its
/// top left where it was; its callback hears TDN_DIALOG_CONSTRUCTED now
/// and TDN_NAVIGATED once the message has been answered (`taskdlg.c`:
/// "7(0) 0(0) 6(200) 7(0)" as the message answers, then "1(0)"; no
/// TDN_CREATED and no TDN_DESTROYED).
fn navigate(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, config: Config) {
    let Some(font) = with_task(ctx, dialog, |t| t.font) else { return };
    let (style, ex_style) = styles(&config);
    let title = String::from_utf16_lossy(&title_of(ctx, &config));
    let old = user::children(&ctx.shared.borrow().gui, dialog);
    for control in old {
        user::destroy_window(ctx, memory, control);
    }
    let task = task_for(ctx, memory, config, font);
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(window) = shared.gui.window_mut(dialog) {
            (window.style, window.ex_style) = (style | (window.style & user::WS_VISIBLE), ex_style);
            crate::win32::kobj::with(|k| k.set_top_level_title(dialog, &title));
            window.title = title;
            window.nc_dirty = true;
        }
        shared.gui.ext.get_mut::<TaskDialogs>().0.insert(dialog, task);
    }
    build(ctx, memory, dialog);
    set_timer(ctx, memory, dialog);
    tell(ctx, memory, dialog, TDN_DIALOG_CONSTRUCTED, 0);
    let (default, radio) = with_task(ctx, dialog, |t| (t.config.default_button(), t.config.first_radio())).unwrap_or((0, 0));
    choose_radio(ctx, dialog, radio);
    let focus = with_task(ctx, dialog, |t| t.window_of(Part::Button(default))).unwrap_or(0);
    if focus != 0 {
        user::set_focus(ctx, memory, focus);
    }
    user::post(ctx, dialog, NAVIGATED, 0, 0);
}

fn set_check(ctx: &ApiContext, control: u32, checked: bool) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(window) = shared.gui.window_mut(control) {
        window.control.check = (window.control.check & !3) | u32::from(checked);
    }
    user::invalidate(&mut shared.gui, control, None, true, false);
}

fn is_checked(ctx: &ApiContext, control: u32) -> bool {
    ctx.shared.borrow().gui.window(control).is_some_and(|w| w.control.check & 3 == 1)
}

/// Radio button `id` chosen: it alone is marked. False without it.
fn choose_radio(ctx: &ApiContext, hwnd: u32, id: u32) -> bool {
    let Some(radios) = with_task(ctx, hwnd, |t| t.radios.clone()).filter(|r| r.iter().any(|r| r.0 == id)) else { return false };
    for (radio, control) in radios {
        set_check(ctx, control, radio == id);
    }
    with_task(ctx, hwnd, |t| t.radio = id);
    true
}

/// A button pressed (or TDM_CLICK_BUTTON): the callback may keep the
/// dialog open (S_FALSE); else it ends with `id`.
fn click(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, id: u32) {
    if tell(ctx, memory, hwnd, TDN_BUTTON_CLICKED, id) == 1 {
        return;
    }
    controls::end_dialog_with(ctx, hwnd, id);
}

/// The expander pressed: the expanded information shown or hidden, the
/// dialog as big as it now needs; the callback hears
/// TDN_EXPANDO_BUTTON_CLICKED with whether it is shown.
fn expand(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(open) = with_task(ctx, hwnd, |t| {
        t.open = !t.open;
        t.open
    }) else {
        return;
    };
    rebuild(ctx, memory, hwnd);
    tell(ctx, memory, hwnd, TDN_EXPANDO_BUTTON_CLICKED, u32::from(open));
}

/// The progress bar's messages (`taskdlg.c`, dialogs 19 and 20): what
/// each answers.
fn progress(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, task: &Task, msg: u32, wparam: u32, lparam: u32) -> u32 {
    if task.bar == 0 {
        return 0;
    }
    let (bar, mut now) = (task.bar, task.progress);
    let answer = match msg {
        // The range before, MAKELPARAM(low, high); the position stays
        // in the new one.
        TDM_SET_PROGRESS_BAR_RANGE => {
            let before = (now.low as u32 & 0xFFFF) | (now.high as u32 & 0xFFFF) << 16;
            (now.low, now.high) = ((lparam & 0xFFFF) as i32, (lparam >> 16) as i32);
            now.pos = now.pos.clamp(now.low, now.high.max(now.low));
            user::send(ctx, memory, bar, 0x406, now.low as u32, now.high as u32);
            user::send(ctx, memory, bar, 0x402, now.pos as u32, 0);
            before
        }
        // The position before; a marquee's stays.
        TDM_SET_PROGRESS_BAR_POS => {
            let before = now.pos as u32;
            if !now.marquee {
                now.pos = (wparam as i32).clamp(now.low, now.high.max(now.low));
                user::send(ctx, memory, bar, 0x402, now.pos as u32, 0);
            }
            before
        }
        // The state before.
        TDM_SET_PROGRESS_BAR_STATE => {
            let before = now.state;
            now.state = wparam;
            user::send(ctx, memory, bar, 0x410, wparam, 0);
            before
        }
        // PBS_MARQUEE on or off; one turned on starts at the range's
        // low end.
        TDM_SET_MARQUEE_PROGRESS_BAR => {
            now.marquee = wparam != 0;
            if now.marquee {
                now.pos = now.low;
                user::send(ctx, memory, bar, 0x402, now.pos as u32, 0);
            }
            let mut shared = ctx.shared.borrow_mut();
            if let Some(window) = shared.gui.window_mut(bar) {
                window.style = (window.style & !0x8) | if now.marquee { 0x8 } else { 0 };
            }
            user::invalidate(&mut shared.gui, bar, None, true, false);
            0
        }
        // PBM_SETMARQUEE.
        _ => {
            user::send(ctx, memory, bar, 0x40A, wparam, lparam);
            1
        }
    };
    with_task(ctx, hwnd, |t| t.progress = now);
    answer
}

/// The task dialog's dialog procedure.
pub fn task_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let Some(task) = with_task(ctx, hwnd, |t| t.clone()) else { return 0 };
    // What a message of the dialog's own answers (DWLP_MSGRESULT).
    let answer = |value: u32| -> u32 {
        controls::set_msg_result(ctx, hwnd, value);
        1
    };
    match msg {
        WM_COMMAND if wparam >> 16 == 0 => {
            let id = wparam & 0xFFFF;
            if let Some(&(radio, _)) = id.checked_sub(RADIO_FIRST).and_then(|i| task.radios.get(i as usize)) {
                choose_radio(ctx, hwnd, radio);
                tell(ctx, memory, hwnd, TDN_RADIO_BUTTON_CLICKED, radio);
            } else if id == VERIFICATION && task.verification != 0 {
                let checked = is_checked(ctx, task.verification);
                with_task(ctx, hwnd, |t| t.verified = checked);
                tell(ctx, memory, hwnd, TDN_VERIFICATION_CLICKED, u32::from(checked));
            } else if id == EXPANDER && task.expander != 0 {
                expand(ctx, memory, hwnd);
            } else if task.buttons.iter().any(|b| b.0 == id) || id == IDCANCEL && task.config.cancellable() {
                click(ctx, memory, hwnd, id);
            }
            1
        }
        // The scroll bar of a dialog too high for the work area (#991):
        // the dialog made again scrolled (on letting go of the thumb).
        WM_VSCROLL if lparam != 0 && lparam == task.scroll_bar => {
            if let Some(scroll) = task.plan.scroll {
                let code = wparam & 0xFFFF;
                let to = scrolled(task.scroll, code, (wparam >> 16) as i32, scroll.total, scroll.page);
                if to != task.scroll && code != SB_THUMBTRACK {
                    with_task(ctx, hwnd, |t| t.scroll = to);
                    rebuild(ctx, memory, hwnd);
                }
            }
            1
        }
        // A hyperlink clicked (NM_CLICK) or entered (NM_RETURN) in the
        // content, expanded information or footer: TDN_HYPERLINK_CLICKED
        // with its href ("" without one; #960, `taskdlg.c` round 959, run
        // 50496667160, dialog 900: "one", "two", "", "foot").
        WM_NOTIFY if lparam != 0 => {
            let ptr = memory.ptr_size();
            let from = memory.read_u32(lparam).unwrap_or(0);
            let code = memory.read_u32(lparam + 2 * ptr).unwrap_or(0);
            if (code == crate::win32::syslink::NM_CLICK || code == crate::win32::syslink::NM_RETURN) && from != 0 && task.elements[..3].contains(&from) {
                let header = if ptr == 8 { 24 } else { 12 };
                let item = memory.read_u32(lparam + header + 4).unwrap_or(0) as usize;
                let url = crate::win32::syslink::url_of(ctx, from, item).unwrap_or_default();
                let at = user::scratch(ctx, 2 * url.len() as u32 + 2);
                unicode::write_wide(memory, at, &url, true);
                tell_with(ctx, memory, hwnd, TDN_HYPERLINK_CLICKED, 0, at);
                user::free_scratch(ctx, at);
            }
            0
        }
        // Its title bar's close (Escape is IDCANCEL's WM_COMMAND).
        WM_CLOSE => {
            if task.config.cancellable() {
                click(ctx, memory, hwnd, IDCANCEL);
            }
            1
        }
        // TDF_CALLBACK_TIMER: the callback hears how long the dialog has
        // been there, in milliseconds, about every 200 of them
        // (`taskdlg.c`: 250, 407, 610, 813, 1016); S_FALSE starts the
        // count again (then 203, 406).
        WM_TIMER if u64::from(wparam) == TIMER && task.config.flags & TDF_CALLBACK_TIMER != 0 => {
            let now = ctx.shared.borrow().ticks();
            if tell(ctx, memory, hwnd, TDN_TIMER, now.wrapping_sub(task.started) as u32) == 1 {
                let now = ctx.shared.borrow().ticks();
                with_task(ctx, hwnd, |t| t.started = now);
            }
            1
        }
        // F1.
        WM_HELP => {
            tell(ctx, memory, hwnd, TDN_HELP, 0);
            answer(0)
        }
        NAVIGATED => {
            // (Not the default radio button's TDN_RADIO_BUTTON_CLICKED,
            // as a dialog that opens tells after TDN_CREATED: #961;
            // `taskdlg.c` round 959, run 50496667160, dialog 901: 7, 1,
            // the radio button chosen all the same.)
            tell(ctx, memory, hwnd, TDN_NAVIGATED, 0);
            1
        }
        TDM_NAVIGATE_PAGE => {
            if let Some(config) = read_config(ctx, memory, lparam) {
                navigate(ctx, memory, hwnd, config);
            }
            answer(0)
        }
        // (A button turned off is clicked all the same.)
        TDM_CLICK_BUTTON => {
            click(ctx, memory, hwnd, wparam);
            answer(0)
        }
        // (Windows tells of it twice.)
        TDM_CLICK_RADIO_BUTTON => {
            if choose_radio(ctx, hwnd, wparam) {
                tell(ctx, memory, hwnd, TDN_RADIO_BUTTON_CLICKED, wparam);
                tell(ctx, memory, hwnd, TDN_RADIO_BUTTON_CLICKED, wparam);
            }
            answer(0)
        }
        TDM_CLICK_VERIFICATION => {
            if task.verification != 0 {
                set_check(ctx, task.verification, wparam != 0);
                with_task(ctx, hwnd, |t| t.verified = wparam != 0);
                if lparam != 0 {
                    user::set_focus(ctx, memory, task.verification);
                }
                tell(ctx, memory, hwnd, TDN_VERIFICATION_CLICKED, u32::from(wparam != 0));
            }
            answer(0)
        }
        TDM_ENABLE_BUTTON | TDM_ENABLE_RADIO_BUTTON => {
            let radio = msg == TDM_ENABLE_RADIO_BUTTON;
            let list = if radio { &task.radios } else { &task.buttons };
            if let Some(&(_, control)) = list.iter().find(|b| b.0 == wparam) {
                let mut shared = ctx.shared.borrow_mut();
                if let Some(window) = shared.gui.window_mut(control) {
                    window.disabled = lparam == 0;
                }
                user::invalidate(&mut shared.gui, control, None, true, false);
                if let Some(task) = shared.gui.ext.get_mut::<TaskDialogs>().0.get_mut(&hwnd) {
                    task.disabled.retain(|&d| d != (radio, wparam));
                    if lparam == 0 {
                        task.disabled.push((radio, wparam));
                    }
                }
            }
            answer(0)
        }
        TDM_SET_PROGRESS_BAR_RANGE | TDM_SET_PROGRESS_BAR_POS | TDM_SET_PROGRESS_BAR_STATE | TDM_SET_MARQUEE_PROGRESS_BAR | TDM_SET_PROGRESS_BAR_MARQUEE => {
            let value = progress(ctx, memory, hwnd, &task, msg, wparam, lparam);
            answer(value)
        }
        // (TDE_CONTENT, TDE_EXPANDED_INFORMATION, TDE_FOOTER,
        // TDE_MAIN_INSTRUCTION.) TDM_SET_ELEMENT_TEXT lays the dialog out
        // again for the new text, where it is; TDM_UPDATE_ELEMENT_TEXT
        // puts the text in the room the element has.
        TDM_SET_ELEMENT_TEXT | TDM_UPDATE_ELEMENT_TEXT if wparam < 4 => {
            let units = text(ctx, memory, task.config.instance, u64::from(lparam));
            let markup = task.config.flags & TDF_ENABLE_HYPERLINKS != 0 && wparam != 3;
            let changed = with_task(ctx, hwnd, |t| {
                let element = [&mut t.config.content, &mut t.config.expanded, &mut t.config.footer, &mut t.config.main];
                *element.into_iter().nth(wparam as usize).unwrap() = units.clone();
                t.clone()
            });
            let Some(changed) = changed else { return answer(0) };
            let (plan, texts) = plan_of(ctx, &changed);
            if msg == TDM_SET_ELEMENT_TEXT && plan != task.plan {
                rebuild(ctx, memory, hwnd);
            } else {
                let control = task.elements[wparam as usize];
                {
                    let mut shared = ctx.shared.borrow_mut();
                    if let Some(window) = shared.gui.window_mut(control) {
                        window.title = String::from_utf16_lossy(if markup { &units } else { &texts[wparam as usize] });
                    }
                    user::invalidate(&mut shared.gui, control, None, true, false);
                }
                if markup {
                    crate::win32::syslink::reread(ctx, control);
                }
            }
            answer(0)
        }
        // TDIE_ICON_MAIN, TDIE_ICON_FOOTER: the icon as the dialog was
        // given one, a handle if its was.
        TDM_UPDATE_ICON => {
            let main = wparam == 0;
            let flag = if main { TDF_USE_HICON_MAIN } else { TDF_USE_HICON_FOOTER };
            let handle = task.config.flags & flag != 0;
            let icon = if !main && task.config.footer.is_empty() { 0 } else { icon_of(ctx, memory, &task.config, lparam, handle) };
            with_task(ctx, hwnd, |t| {
                if main {
                    (t.config.icon, t.icons.0) = (lparam, icon);
                } else {
                    (t.config.footer_icon, t.icons.1) = (lparam, icon);
                }
            });
            rebuild(ctx, memory, hwnd);
            answer(0)
        }
        // The button's shield (BCM_SETSHIELD, #959), kept for when the
        // dialog's controls are made again; answers 0.
        TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE => {
            if let Some(&(_, control)) = task.buttons.iter().find(|b| b.0 == wparam) {
                user::send(ctx, memory, control, 0x160C, 0, u32::from(lparam != 0));
                with_task(ctx, hwnd, |t| {
                    t.shields.retain(|&id| id != wparam);
                    if lparam != 0 {
                        t.shields.push(wparam);
                    }
                });
            }
            answer(0)
        }
        TDM_SET_ELEMENT_TEXT | TDM_UPDATE_ELEMENT_TEXT => answer(0),
        _ => 0,
    }
}

/// What the dialog returned once it has ended: its radio button and its
/// verification box; its callback hears TDN_DESTROYED.
pub fn finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> (u32, bool) {
    tell(ctx, memory, hwnd, TDN_DESTROYED, 0);
    let task = ctx.shared.borrow_mut().gui.ext.get_mut::<TaskDialogs>().0.remove(&hwnd);
    let Some(task) = task else { return (0, false) };
    ctx.shared.borrow_mut().gdi.objects.remove(&task.font);
    (task.radio, task.verified)
}

/// Show the dialog and wait for it: the button it ended with, its radio
/// button and its verification box. Where nobody can press a button
/// (headless) it is answered with its defaults.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, config: Config) -> (u32, u32, bool) {
    eprintln!("guest TaskDialog: {} — {} — {}", String::from_utf16_lossy(&config.title), String::from_utf16_lossy(&config.main), String::from_utf16_lossy(&config.content));
    if !user::interactive(ctx, memory) {
        return (config.default_button(), config.first_radio(), config.flags & TDF_VERIFICATION_FLAG_CHECKED != 0);
    }
    let (owner, default) = (config.owner, config.default_button());
    let dialog = open(ctx, memory, config);
    if dialog == 0 {
        return (default, 0, false);
    }
    user::show_window(ctx, memory, dialog, 5);
    let focus = with_task(ctx, dialog, |t| t.buttons.iter().find(|b| b.0 == default).map_or(0, |b| b.1)).unwrap_or(0);
    if focus != 0 {
        user::set_focus(ctx, memory, focus);
    }
    let result = controls::run_modal_for(ctx, memory, dialog, owner);
    let (radio, verified) = finish(ctx, memory, dialog);
    (if result == u32::MAX { IDCANCEL } else { result }, radio, verified)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    const CALLBACK: u64 = 0x40_9000;
    const DATA: u64 = 0x1_2345_6789;

    /// A program whose callback records what it is told, (code, wParam),
    /// and answers TDN_BUTTON_CLICKED with S_FALSE `refuse` times.
    struct Program {
        memory: Sparse,
        seen: Vec<(u32, u32)>,
        refuse: u32,
        /// Answer TDN_TIMER with S_FALSE.
        restart: bool,
        /// TDN_HYPERLINK_CLICKED's hrefs.
        hrefs: Vec<String>,
        /// The process, for the dialog's procedure called as a
        /// program's would be (a control's WM_NOTIFY to it).
        ctx: Option<ApiContext>,
    }

    impl GuestMemory for Program {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            let ctx = self.ctx.clone()?;
            if ctx.procs.get(&func).map(String::as_str) != Some("OTW_TaskDialogProc") {
                return None;
            }
            Some(u64::from(task_proc(&ctx, self, args[0] as u32, args[1] as u32, args[2] as u32, args[3] as u32)))
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            if func != CALLBACK {
                return self.call_guest_wide(func as u32, args);
            }
            assert_eq!(args.len(), 5, "callback(hwnd, code, wParam, lParam, data)");
            assert_eq!(args[4], DATA, "lpCallbackData whole");
            self.seen.push((args[1] as u32, args[2] as u32));
            if args[1] as u32 == TDN_HYPERLINK_CLICKED {
                let bytes = self.memory.read_bytes(args[3] as u32, 200).unwrap();
                let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
                self.hrefs.push(String::from_utf16_lossy(&units));
            }
            if args[1] as u32 == TDN_BUTTON_CLICKED && self.refuse > 0 {
                self.refuse -= 1;
                return Some(1);
            }
            if args[1] as u32 == TDN_TIMER && self.restart {
                return Some(1);
            }
            Some(0)
        }
    }

    fn program(ptr_size: u32) -> (ApiContext, Program) {
        // OTW's procedures at addresses of their own, as a process has them.
        let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr_size == 8;
            shared.gui.screen = (1024, 768);
        }
        let program = Program { memory: Sparse::new(ptr_size), seen: Vec::new(), refuse: 0, restart: false, hrefs: Vec::new(), ctx: Some(ctx.clone()) };
        (ctx, program)
    }

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn result(ctx: &ApiContext, dialog: u32) -> Option<u32> {
        ctx.shared.borrow().gui.window(dialog).and_then(|w| w.dlg_result)
    }

    /// The guest's dialog: two buttons of its own, two radio buttons, a
    /// verification box and a callback.
    fn guests() -> Config {
        Config {
            title: units("LabelsTask"),
            main: units("The main instruction"),
            content: units("The content of the dialog."),
            icon: 0xFFFD,
            buttons: vec![(100, units("The first")), (101, units("The second"))],
            default_button: 101,
            radios: vec![(200, units("One")), (201, units("Two"))],
            default_radio: 201,
            verification: units("Do not ask again"),
            callback: CALLBACK,
            data: DATA,
            ..Config::default()
        }
    }

    /// #887, as Windows (LABELS6 guest, run 50394543470): the buttons a
    /// dialog has (its own first, then OK, Yes, No, Retry, Cancel, Close;
    /// OK when none is named), its default button and radio button, and
    /// whether closing it cancels it.
    #[test]
    fn a_task_dialogs_buttons_and_defaults() {
        let ids = |c: &Config| c.all_buttons().iter().map(|b| b.0).collect::<Vec<_>>();
        let none = Config::default();
        assert_eq!(ids(&none), [1], "no button named: OK");
        assert_eq!(none.default_button(), 1);
        assert!(!none.cancellable(), "OK alone: its title bar does not close it");
        let all = Config { common: 0x3F, buttons: vec![(100, units("Mine"))], default_button: 7, ..Config::default() };
        assert_eq!(ids(&all), [100, 1, 6, 7, 4, 2, 8]);
        assert_eq!(all.all_buttons()[2].1, units("&Yes"));
        assert_eq!(all.default_button(), 7);
        assert!(all.cancellable(), "a Cancel button");
        assert_eq!(Config { default_button: 55, ..all.clone() }.default_button(), 100, "a default no button has: the first");
        assert!(Config { flags: TDF_ALLOW_DIALOG_CANCELLATION, ..Config::default() }.cancellable());
        let radios = guests();
        assert_eq!(radios.first_radio(), 201);
        assert_eq!(Config { default_radio: 0, ..radios.clone() }.first_radio(), 200, "the first without a default");
        assert_eq!(Config { flags: TDF_NO_DEFAULT_RADIO_BUTTON, ..radios }.first_radio(), 0);
    }

    /// #887: TASKDIALOGCONFIG is read in the process's layout, packed (96
    /// bytes, or 160 in a 64-bit process), its button arrays too; another
    /// cbSize, or no structure, is refused (TaskDialogIndirect's
    /// E_INVALIDARG, the button 0, as on Windows).
    #[test]
    fn a_task_dialogs_configuration_is_read_packed_in_both_layouts() {
        for ptr in [4u32, 8] {
            let (ctx, mut p) = program(ptr);
            const AT: u32 = 0x2_0000;
            let mut at = AT;
            let string = |p: &mut Program, va: u32, text: &str| -> u64 {
                unicode::write_wide(p, va, &units(text), true);
                u64::from(va)
            };
            let strings = [string(&mut p, 0x3_0000, "Title"), string(&mut p, 0x3_0100, "Main"), string(&mut p, 0x3_0200, "See <a href=\"x\">here</a>."), string(&mut p, 0x3_0300, "Verify"), string(&mut p, 0x3_0400, "Footer")];
            let (label_a, label_b, label_r) = (string(&mut p, 0x3_0500, "First"), string(&mut p, 0x3_0600, "Second"), string(&mut p, 0x3_0700, "Radio"));
            // The arrays: (id, text) packed.
            let stride = 4 + ptr;
            for (i, (id, label)) in [(100u32, label_a), (101, label_b)].into_iter().enumerate() {
                let entry = 0x4_0000 + i as u32 * stride;
                p.write_u32(entry, id).unwrap();
                p.write_bytes(entry + 4, &label.to_le_bytes()[..ptr as usize]).unwrap();
            }
            p.write_u32(0x4_1000, 200).unwrap();
            p.write_bytes(0x4_1004, &label_r.to_le_bytes()[..ptr as usize]).unwrap();
            let mut put = |p: &mut Program, value: u64, pointer: bool| {
                let size = if pointer { ptr } else { 4 };
                p.write_bytes(at, &value.to_le_bytes()[..size as usize]).unwrap();
                at += size;
            };
            let fields: [(u64, bool); 24] = [
                (u64::from(config_size(ptr)), false),
                (0x100, true),
                (0x40_0000, true),
                (u64::from(TDF_ENABLE_HYPERLINKS | TDF_VERIFICATION_FLAG_CHECKED), false),
                (0x9, false),
                (strings[0], true),
                (0xFFFF, true),
                (strings[1], true),
                (strings[2], true),
                (2, false),
                (0x4_0000, true),
                (101, false),
                (1, false),
                (0x4_1000, true),
                (200, false),
                (strings[3], true),
                (0, true),
                (strings[0], true),
                (strings[1], true),
                (0xFFFD, true),
                (strings[4], true),
                (CALLBACK, true),
                (DATA, true),
                (250, false),
            ];
            for (value, pointer) in fields {
                put(&mut p, value, pointer);
            }
            assert_eq!(at - AT, config_size(ptr), "{ptr}: packed");
            let config = read_config(&ctx, &mut p, AT).expect("read");
            assert_eq!((config.owner, config.instance, config.flags, config.common, config.icon), (0x100, 0x40_0000, 0x101, 0x9, 0xFFFF));
            assert_eq!(as_shown(&config).content, units("See here."), "TDF_ENABLE_HYPERLINKS: a link's text plain as it is measured");
            assert_eq!(config.content, units("See <a href=\"x\">here</a>."), "the markup kept, for the SysLink");
            assert_eq!((config.title, config.main, config.verification, config.footer), (units("Title"), units("Main"), units("Verify"), units("Footer")));
            assert_eq!(config.buttons, [(100, units("First")), (101, units("Second"))]);
            assert_eq!((config.default_button, config.default_radio), (101, 200));
            assert_eq!(config.radios, [(200, units("Radio"))]);
            assert_eq!(config.callback, CALLBACK);
            assert_eq!((config.expanded_label, config.collapsed_label, config.footer_icon, config.width), (units("Title"), units("Main"), 0xFFFD, 250));
            assert_eq!(config.data, if ptr == 8 { DATA } else { DATA & 0xFFFF_FFFF }, "{ptr}: lpCallbackData pointer-sized");
            // Another cbSize, and no structure.
            p.write_u32(AT, config_size(ptr) - 4).unwrap();
            assert!(read_config(&ctx, &mut p, AT).is_none());
            assert!(read_config(&ctx, &mut p, 0).is_none());
            p.write_u32(0x5_0000, 77).unwrap();
            let outcome = dispatch(&ctx, &mut p, "TaskDialogIndirect", &[AT, 0x5_0000, 0, 0]).unwrap();
            assert_eq!(outcome.value, E_INVALIDARG);
            assert_eq!(p.memory.read_u32(0x5_0000), Some(0), "the button 0");
            assert_eq!(dispatch(&ctx, &mut p, "TaskDialogIndirect", &[0, 0, 0, 0]).unwrap().value, E_INVALIDARG);
        }
    }

    #[test]
    fn hyperlink_marks_are_taken_out_of_a_text() {
        assert_eq!(without_links(&units("a <a>b</a> c <A HREF=\"http://x\">d</A> < e > <b>")), units("a b c d < e > <b>"));
        assert_eq!(without_links(&units("x <a href")), units("x <a href"), "a mark never closed stays");
    }

    /// A text's size as Windows measured it in the task dialog's fonts
    /// (`taskdlg.c`, run 50482663237: Segoe UI, the main instruction's
    /// lines 21 high, the others' 15; the labels' widths as the run
    /// printed them), wrapped into `room`.
    fn windows_measure(text: &[u16], main: bool, room: i32) -> (i32, i32) {
        let text = String::from_utf16_lossy(text);
        let width = match text.as_str() {
            "The main instruction" => 142,
            "The content of the dialog." | "The footer of the dialog." => 137,
            "OK" | "No" => 16,
            "Yes" => 17,
            "Retry" => 27,
            "Cancel" => 36,
            "Close" => 29,
            "A" => 8,
            "The first" => 43,
            "The firsti" => 46,
            "The firstii" => 49,
            "The firstiii" => 52,
            "The firstiiii" => 55,
            "The firstiiiii" => 58,
            "The second" => 61,
            "The firstiiiiiiiiiiii" => 79,
            "A much longer label of a button" => 169,
            "Do not ask again" => 88,
            "See details" => 55,
            "Hide details" => 62,
            "Open it" => 39,
            "Shut it" => 34,
            "One" | "Two" => 22,
            // The probe's long texts: the content four lines in 330 and
            // in 288 pixels and three in 480, the main instruction two
            // in 330, the expanded information three in 330.
            long if long.starts_with("The content of the dialog, which") => 1100,
            long if long.starts_with("A main instruction that is long") => 600,
            long if long.starts_with("The expanded information") => 900,
            other => other.len() as i32 * 6,
        };
        let lines = if room == i32::MAX { 1 } else { (width + room - 1) / room.max(1) };
        (width.min(room), lines.max(1) * if main { 21 } else { 15 })
    }

    const LONG: &str = "The content of the dialog, which goes on for a while";

    /// #907: the dialog's parts where Windows puts them (`taskdlg.c`,
    /// run 50482663237, testdata/taskdialog-windows.txt; the texts as
    /// wide as Windows measured them): the guest's dialog (dialog 7 of
    /// the run: 350 x 171), with OK added (dialog 8: 426 wide, as the
    /// row needs), and the plain ones.
    #[test]
    fn a_task_dialog_lays_its_parts_out_as_windows_does() {
        let at = |r: Rect| (r.left, r.top, r.width(), r.height());
        let plan = layout(&guests(), Shown { icon: true, ..Shown::default() }, &windows_measure);
        assert_eq!(plan.client, (350, 171));
        assert_eq!(plan.icon.map(at), Some((10, 10, 32, 32)));
        assert_eq!(plan.main.map(at), Some((52, 10, 288, 21)));
        assert_eq!(plan.content.map(at), Some((52, 46, 288, 15)));
        assert_eq!(plan.radios.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(62, 76, 268, 17), (62, 98, 268, 17)]);
        assert_eq!(plan.verification.map(at), Some((10, 140, 117, 20)));
        assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(158, 139, 79, 23), (243, 139, 97, 23)]);
        assert_eq!(plan.footer, None);
        let plan = layout(&Config { common: 0x1, ..guests() }, Shown { icon: true, ..Shown::default() }, &windows_measure);
        assert_eq!(plan.client, (426, 171), "10, the verification box 117, 22, the buttons 267, 10");
        assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(149, 139, 79, 23), (234, 139, 97, 23), (337, 139, 79, 23)]);
        assert_eq!(plan.radios[0].width(), 344);
        // A main instruction alone (dialog 0), with content (1), with a
        // long one over long content (2), and a footer (10).
        let plain = Config { main: units("The main instruction"), ..Config::default() };
        let plan = layout(&plain, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.main.map(at), plan.content), ((350, 102), Some((10, 10, 330, 21)), None));
        assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(272, 70, 68, 23)]);
        let content = Config { content: units("The content of the dialog."), ..plain.clone() };
        let plan = layout(&content, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.content.map(at)), ((350, 117), Some((10, 46, 330, 15))));
        let long = Config { main: units("A main instruction that is long enough"), content: units(LONG), ..Config::default() };
        let plan = layout(&long, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.main.map(at), plan.content.map(at)), ((350, 183), Some((10, 10, 330, 42)), Some((10, 67, 330, 60))));
        assert_eq!(plan.buttons[0].top, 151);
        let plan = layout(&Config { footer: units("The footer of the dialog."), ..content.clone() }, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.footer.map(at), plan.buttons[0].top), ((350, 152), Some((10, 128, 330, 15)), 85));
        // An icon beside long content (dialog 4), and beside content
        // that ends above its end (117: the panel ends 10 below it).
        let plan = layout(&Config { content: units(LONG), ..plain.clone() }, Shown { icon: true, ..Shown::default() }, &windows_measure);
        assert_eq!((plan.client, plan.content.map(at), plan.buttons[0].top), ((350, 162), Some((52, 46, 288, 60)), 130));
        let plan = layout(&Config { content: units("The content of the dialog."), ..Config::default() }, Shown { icon: true, ..Shown::default() }, &windows_measure);
        assert_eq!((plan.client, plan.content.map(at), plan.buttons[0].top), ((350, 93), Some((52, 15, 288, 15)), 61));
        // No main instruction (115), nothing at all (116).
        let plan = layout(&Config { content: units("The content of the dialog."), ..Config::default() }, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.content.map(at)), ((350, 86), Some((10, 15, 330, 15))));
        assert_eq!(layout(&Config::default(), Shown::default(), &windows_measure).client, (350, 71));
        // Radio buttons without content (112), cxWidth 250 (12), the six
        // common buttons (6) and four of the program's own (5).
        let plan = layout(&Config { radios: vec![(200, units("One")), (201, units("Two"))], ..plain.clone() }, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.buttons[0].top), ((350, 156), 124));
        assert_eq!(plan.radios.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(20, 61, 310, 17), (20, 83, 310, 17)]);
        let plan = layout(&Config { width: 250, content: units(LONG), ..plain.clone() }, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.content.map(at), at(plan.buttons[0])), ((500, 147), Some((10, 46, 480, 45)), (422, 115, 68, 23)));
        let plan = layout(&Config { common: 0x3F, content: units("The content of the dialog."), ..plain.clone() }, Shown::default(), &windows_measure);
        assert_eq!(plan.client, (504, 117));
        assert_eq!(plan.buttons.iter().map(|r| (r.left, r.width())).collect::<Vec<_>>(), [(32, 72), (110, 72), (188, 72), (266, 72), (344, 72), (422, 72)]);
        let own = vec![(100, units("A")), (101, units("The first")), (102, units("The second")), (103, units("A much longer label of a button"))];
        let plan = layout(&Config { buttons: own, ..plain }, Shown::default(), &windows_measure);
        assert_eq!(plan.client, (520, 102));
        assert_eq!(plan.buttons.iter().map(|r| (r.left, r.width())).collect::<Vec<_>>(), [(32, 79), (117, 79), (202, 97), (305, 205)]);
    }

    /// #907: the buttons' widths Windows gave labels of these widths
    /// (`taskdlg.c`, runs 50481261240 and 50482663237: dialogs 0, 5, 6,
    /// 8, 100 to 109, 121 and 122).
    #[test]
    fn buttons_nearly_as_wide_as_one_another_are_equally_wide() {
        assert_eq!(button_widths(&[16]), [68], "OK alone");
        assert_eq!(button_widths(&[8, 43, 61, 169]), [79, 79, 97, 205]);
        assert_eq!(button_widths(&[16, 17, 16, 27, 36, 29]), [72; 6]);
        assert_eq!(button_widths(&[43, 61, 16]), [79, 97, 79]);
        assert_eq!(button_widths(&[8, 43]), [79, 79]);
        assert_eq!(button_widths(&[8, 46]), [68, 82]);
        assert_eq!(button_widths(&[8, 64]), [68, 100]);
        assert_eq!(button_widths(&[8, 49, 58, 36]), [72, 94, 94, 72]);
        assert_eq!(button_widths(&[8, 52, 79, 36]), [72, 88, 115, 72]);
        assert_eq!(button_widths(&[43, 55]), [91, 91], "12 apart: alike");
        assert_eq!(button_widths(&[8, 43, 55]), [68, 91, 91], "from the widest down: the first is 23 from it");
    }

    /// #907: where Windows put dialogs on a 1024 x 720 work area, their
    /// frames 8 wide and 31 high at the top (`taskdlg.c`, run
    /// 50480684908): in the middle, up and left by the frame; over its
    /// owner's window (40, 30, 300 x 200) the same, and not left of the
    /// work area.
    #[test]
    fn a_task_dialog_is_placed_as_windows_places_it() {
        let work = Rect::new(0, 0, 1024, 720);
        assert_eq!(place(work, None, (366, 141), (8, 31)), (321, 258));
        assert_eq!(place(work, None, (366, 222), (8, 31)), (321, 218));
        assert_eq!(place(work, None, (536, 141), (8, 31)), (236, 258));
        assert_eq!(place(work, Some(Rect::new(40, 30, 340, 230)), (366, 141), (8, 31)), (0, 28));
    }

    /// #887, the LABELS6 guest's dialog as Windows runs it (run
    /// 50394543470 and the one after it): the callback hears
    /// TDN_DIALOG_CONSTRUCTED, TDN_CREATED and the default radio button;
    /// TDM_CLICK_VERIFICATION and TDM_CLICK_RADIO_BUTTON (told twice)
    /// change what the dialog returns; a callback's S_FALSE to
    /// TDN_BUTTON_CLICKED keeps it open, the next click ends it with the
    /// button's id; TDN_DESTROYED is its last word. Both layouts.
    #[test]
    fn a_task_dialog_tells_its_callback_and_returns_what_was_chosen() {
        for ptr in [4u32, 8] {
            let (ctx, mut p) = program(ptr);
            p.refuse = 1;
            let dialog = open(&ctx, &mut p, guests());
            assert_ne!(dialog, 0);
            assert_eq!(p.seen, [(TDN_DIALOG_CONSTRUCTED, 0), (TDN_CREATED, 0), (TDN_RADIO_BUTTON_CLICKED, 201)]);
            {
                let shared = ctx.shared.borrow();
                let window = shared.gui.window(dialog).unwrap();
                assert_eq!(window.class, "#32770");
                assert_eq!(window.style & user::WS_SYSMENU, 0, "no Cancel button: no close box");
                // Windows' 96C00284 (shown) and 00010101.
                assert_eq!(window.style & 0xFFFF, 0x284, "DS_SETFOREGROUND | DS_MODALFRAME | DS_3DLOOK");
                let wanted = user::WS_POPUP | user::WS_CAPTION | user::WS_CLIPSIBLINGS | user::WS_CLIPCHILDREN;
                assert_eq!(window.style & wanted, wanted);
                assert_eq!(window.ex_style & 0x0001_0101, 0x0001_0101, "WS_EX_CONTROLPARENT | WS_EX_WINDOWEDGE | WS_EX_DLGMODALFRAME");
                let (l, t, r, b) = user::nc_insets_for(window.style, window.ex_style, false);
                assert_eq!((window.x, window.y), place(Rect::new(0, 0, 1024, 768 - user::TASKBAR_HEIGHT), None, (window.width, window.height), (l, t)));
                let _ = (r, b);
                assert_eq!(window.title, "LabelsTask");
                let task = &shared.gui.ext.get::<TaskDialogs>().0[&dialog];
                let style = |hwnd: u32| shared.gui.window(hwnd).unwrap().style;
                assert_eq!(task.buttons.iter().map(|b| b.0).collect::<Vec<_>>(), [100, 101]);
                assert_eq!((style(task.buttons[0].1) & 0xF, style(task.buttons[1].1) & 0xF), (0, 1), "the default button is BS_DEFPUSHBUTTON");
                assert_eq!(shared.gui.window(task.buttons[1].1).unwrap().id, 101, "a button's control id is its id");
                assert_eq!(style(task.radios[0].1) & 0xF, 9, "BS_AUTORADIOBUTTON");
                assert_eq!(shared.gui.window(task.radios[1].1).unwrap().control.check & 3, 1, "the default radio button marked");
                assert_eq!(shared.gui.window(task.radios[0].1).unwrap().control.check & 3, 0);
                assert_ne!(task.verification, 0);
                assert_ne!(task.elements[0], 0, "the content");
                assert_ne!(task.elements[3], 0, "the main instruction");
                assert_eq!((task.elements[1], task.elements[2]), (0, 0), "no expanded information, no footer");
            }
            p.seen.clear();
            task_proc(&ctx, &mut p, dialog, TDM_CLICK_VERIFICATION, 1, 0);
            task_proc(&ctx, &mut p, dialog, TDM_CLICK_RADIO_BUTTON, 200, 0);
            task_proc(&ctx, &mut p, dialog, TDM_CLICK_RADIO_BUTTON, 999, 0);
            task_proc(&ctx, &mut p, dialog, TDM_CLICK_BUTTON, 101, 0);
            assert_eq!(result(&ctx, dialog), None, "refused: still open");
            task_proc(&ctx, &mut p, dialog, TDM_CLICK_BUTTON, 101, 0);
            assert_eq!(result(&ctx, dialog), Some(101));
            assert_eq!(finish(&ctx, &mut p, dialog), (200, true));
            assert_eq!(
                p.seen,
                [(TDN_VERIFICATION_CLICKED, 1), (TDN_RADIO_BUTTON_CLICKED, 200), (TDN_RADIO_BUTTON_CLICKED, 200), (TDN_BUTTON_CLICKED, 101), (TDN_BUTTON_CLICKED, 101), (TDN_DESTROYED, 0)],
                "{ptr}"
            );
            assert!(ctx.shared.borrow().gui.ext.get::<TaskDialogs>().0.is_empty());
        }
    }

    /// #887, as Windows: a dialog left alone returns its default radio
    /// button and TDF_VERIFICATION_FLAG_CHECKED; TDM_CLICK_BUTTON of an
    /// id no button has ends it with that id; a button's WM_COMMAND ends
    /// it, one from no button of its does not; closing it is IDCANCEL
    /// with a Cancel button and nothing without one.
    #[test]
    fn a_task_dialog_ends_with_the_button_pressed() {
        let (ctx, mut p) = program(8);
        let config = Config { flags: TDF_VERIFICATION_FLAG_CHECKED, callback: 0, ..guests() };
        let dialog = open(&ctx, &mut p, config.clone());
        task_proc(&ctx, &mut p, dialog, TDM_CLICK_BUTTON, 555, 0);
        assert_eq!(result(&ctx, dialog), Some(555));
        assert_eq!(finish(&ctx, &mut p, dialog), (201, true));
        assert!(p.seen.is_empty(), "no callback");

        let dialog = open(&ctx, &mut p, config.clone());
        assert_eq!(task_proc(&ctx, &mut p, dialog, WM_COMMAND, 555, 0), 1);
        assert_eq!(task_proc(&ctx, &mut p, dialog, WM_COMMAND, IDCANCEL, 0), 1, "Escape");
        assert_eq!(task_proc(&ctx, &mut p, dialog, WM_CLOSE, 0, 0), 1);
        assert_eq!(result(&ctx, dialog), None, "no Cancel button: it stays");
        // The radio buttons' and the verification box's own clicks.
        let (radio, verification) = with_task(&ctx, dialog, |t| (t.radios[0].1, t.verification)).unwrap();
        task_proc(&ctx, &mut p, dialog, WM_COMMAND, RADIO_FIRST, radio);
        set_check(&ctx, verification, false);
        task_proc(&ctx, &mut p, dialog, WM_COMMAND, VERIFICATION, verification);
        task_proc(&ctx, &mut p, dialog, WM_COMMAND, 100, 0);
        assert_eq!(result(&ctx, dialog), Some(100));
        assert_eq!(finish(&ctx, &mut p, dialog), (200, false));

        let cancel = Config { common: 0x9, ..Config::default() };
        let dialog = open(&ctx, &mut p, cancel);
        assert_ne!(ctx.shared.borrow().gui.window(dialog).unwrap().style & user::WS_SYSMENU, 0, "a close box");
        task_proc(&ctx, &mut p, dialog, WM_CLOSE, 0, 0);
        assert_eq!(result(&ctx, dialog), Some(IDCANCEL));
        assert_eq!(finish(&ctx, &mut p, dialog), (0, false));
    }

    /// #887: TDM_SET_ELEMENT_TEXT changes an element's text,
    /// TDM_ENABLE_BUTTON a button's state.
    #[test]
    fn a_task_dialogs_elements_and_buttons_change() {
        let (ctx, mut p) = program(4);
        let dialog = open(&ctx, &mut p, Config { callback: 0, ..guests() });
        unicode::write_wide(&mut p, 0x2_0000, &units("New content"), true);
        task_proc(&ctx, &mut p, dialog, TDM_SET_ELEMENT_TEXT, 0, 0x2_0000);
        task_proc(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, 100, 0);
        task_proc(&ctx, &mut p, dialog, TDM_ENABLE_RADIO_BUTTON, 201, 0);
        let (content, button, radio) = with_task(&ctx, dialog, |t| (t.elements[0], t.buttons[0].1, t.radios[1].1)).unwrap();
        {
            let shared = ctx.shared.borrow();
            assert_eq!(shared.gui.window(content).unwrap().title, "New content");
            assert!(shared.gui.window(button).unwrap().disabled && shared.gui.window(radio).unwrap().disabled);
        }
        task_proc(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, 100, 1);
        assert!(!ctx.shared.borrow().gui.window(button).unwrap().disabled);
        finish(&ctx, &mut p, dialog);
    }

    const EXPANDED: &str = "The expanded information, which is long too";

    /// #906: the expander, the progress bar, command links and the
    /// footer's icon where Windows puts them (`taskdlg.c`, run
    /// 50482663237, testdata/taskdialog-windows.txt: dialogs 11, 14, 15,
    /// 17 to 20, 119, 120, 123 and 124; the texts as wide as Windows
    /// measured them).
    #[test]
    fn a_task_dialogs_expander_progress_bar_links_and_footer_icon_are_where_windows_puts_them() {
        let at = |r: Rect| (r.left, r.top, r.width(), r.height());
        let open = Shown { open: true, ..Shown::default() };
        let plain = Config { main: units("The main instruction"), content: units("The content of the dialog."), ..Config::default() };
        // 14: expanded information, hidden and shown.
        let expands = Config { expanded: units(EXPANDED), ..plain.clone() };
        let plan = layout(&expands, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.expanded, plan.expander.map(at), at(plan.buttons[0])), ((350, 127), None, Some((10, 96, 91, 21)), (272, 95, 68, 23)));
        let plan = layout(&expands, open, &windows_measure);
        assert_eq!((plan.client, plan.expanded.map(at), plan.expander.map(at), at(plan.buttons[0])), ((350, 172), Some((10, 71, 330, 45)), Some((10, 141, 91, 21)), (272, 140, 68, 23)));
        // 17: its own labels, the wider of them and 29.
        let labelled = Config { collapsed_label: units("Open it"), expanded_label: units("Shut it"), ..expands.clone() };
        assert_eq!(layout(&labelled, Shown::default(), &windows_measure).expander.map(at), Some((10, 96, 68, 21)));
        assert_eq!(labelled.expander_labels(), (units("Open it"), units("Shut it")));
        assert_eq!(expands.expander_labels(), (units("See details"), units("Hide details")));
        // 15: TDF_EXPAND_FOOTER_AREA and a footer; 124: without one.
        let below = Config { flags: TDF_EXPAND_FOOTER_AREA, footer: units("The footer of the dialog."), ..expands.clone() };
        let plan = layout(&below, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.expanded, plan.expander.map(at), plan.footer.map(at), plan.buttons[0].top), ((350, 152), None, Some((10, 86, 91, 21)), Some((10, 128, 330, 15)), 85));
        let plan = layout(&below, open, &windows_measure);
        assert_eq!((plan.client, plan.expanded.map(at), plan.footer.map(at), plan.buttons[0].top), ((350, 217), Some((10, 163, 330, 45)), Some((10, 128, 330, 15)), 85));
        let plan = layout(&Config { footer: Vec::new(), ..below }, open, &windows_measure);
        assert_eq!((plan.client, plan.expanded.map(at), plan.expander.map(at)), ((350, 182), Some((10, 128, 330, 45)), Some((10, 86, 91, 21))));
        // 18: an expander and a verification box, OK and Cancel.
        let both = Config { verification: units("Do not ask again"), common: 0x9, ..expands.clone() };
        let plan = layout(&both, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.expander.map(at), plan.verification.map(at)), ((350, 145), Some((10, 95, 91, 21)), Some((10, 116, 117, 20))));
        assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(190, 95, 72, 23), (268, 95, 72, 23)]);
        let plan = layout(&both, open, &windows_measure);
        assert_eq!((plan.client, plan.expander.map(at), plan.verification.map(at), plan.buttons[0].top), ((350, 190), Some((10, 140, 91, 21)), Some((10, 161, 117, 20)), 140));
        // 123: shown as the dialog opens, above radio buttons.
        let radios = vec![(200, units("One")), (201, units("Two"))];
        let plan = layout(&Config { radios: radios.clone(), ..expands.clone() }, open, &windows_measure);
        assert_eq!((plan.client, plan.expanded.map(at), plan.expander.map(at), plan.buttons[0].top), ((350, 226), Some((10, 71, 330, 45)), Some((10, 195, 91, 21)), 194));
        assert_eq!(plan.radios.iter().map(|r| r.top).collect::<Vec<_>>(), [131, 153]);
        // 19: a progress bar; 20: one without content; 119: above radio
        // buttons.
        let plan = layout(&Config { flags: TDF_SHOW_PROGRESS_BAR, ..plain.clone() }, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.progress.map(at), plan.buttons[0].top), ((350, 142), Some((10, 76, 330, 15)), 110));
        let bare = Config { main: units("The main instruction"), ..Config::default() };
        let plan = layout(&Config { flags: TDF_SHOW_MARQUEE_PROGRESS_BAR, ..bare.clone() }, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.progress.map(at)), ((350, 127), Some((10, 61, 330, 15))));
        let plan = layout(&Config { flags: TDF_SHOW_PROGRESS_BAR, radios: radios.clone(), ..bare.clone() }, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.progress.map(at), plan.buttons[0].top), ((350, 181), Some((10, 61, 330, 15)), 149));
        assert_eq!(plan.radios.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(20, 86, 310, 17), (20, 108, 310, 17)]);
        // 120: an icon, a progress bar, radio buttons, two command links
        // (the first with a note of a line) and Cancel: 289 high, and so
        // 410 wide (`width_for_height`, #961, #992).
        let links = Config {
            flags: TDF_SHOW_PROGRESS_BAR | TDF_USE_COMMAND_LINKS,
            buttons: vec![(100, units("The first\nA note about the first.")), (101, units("The second"))],
            radios,
            common: 0x8,
            ..bare.clone()
        };
        assert!(links.links());
        assert_eq!(links.row_buttons().iter().map(|b| b.0).collect::<Vec<_>>(), [2], "the common buttons alone in the row");
        let plan = layout(&links, Shown { icon: true, ..Shown::default() }, &windows_measure);
        assert_eq!((plan.client, plan.progress.map(at)), ((410, 289), Some((52, 61, 348, 15))));
        assert_eq!(plan.radios.iter().map(|r| r.top).collect::<Vec<_>>(), [86, 108]);
        assert_eq!(plan.links.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(52, 140, 348, 57), (52, 197, 348, 41)]);
        assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(328, 257, 72, 23)]);
        // 23: command links alone: no row of buttons below them.
        let alone = Config { flags: TDF_USE_COMMAND_LINKS_NO_ICON, buttons: vec![(100, units("The second")), (101, units("A third"))], ..plain.clone() };
        let plan = layout(&alone, Shown::default(), &windows_measure);
        assert_eq!((plan.client, plan.buttons.len()), ((350, 168), 0));
        assert_eq!(plan.links.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(10, 76, 330, 41), (10, 117, 330, 41)]);
        // 11: a footer of four lines beside its icon.
        let footed = Config { footer: units(LONG), ..plain };
        let plan = layout(&footed, Shown { footer_icon: true, ..Shown::default() }, &windows_measure);
        assert_eq!((plan.client, plan.footer_icon.map(at), plan.footer.map(at)), ((350, 197), Some((12, 128, 16, 16)), Some((35, 128, 305, 60))));
    }

    /// What a message of the dialog's answers (DWLP_MSGRESULT).
    fn sent(ctx: &ApiContext, p: &mut Program, dialog: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        assert_eq!(task_proc(ctx, p, dialog, msg, wparam, lparam), 1, "{msg:#x} is the dialog's");
        controls::msg_result(ctx, dialog)
    }

    /// #906: the expander shows and hides the expanded information: the
    /// dialog grows and shrinks where it is, its label changes and its
    /// callback hears TDN_EXPANDO_BUTTON_CLICKED with 1 and then 0 (as
    /// `taskdlg.c`'s dialog 14: "10(1) 10(0)"); TDF_EXPANDED_BY_DEFAULT
    /// opens it shown.
    #[test]
    fn a_task_dialogs_expander_shows_and_hides_its_information() {
        let (ctx, mut p) = program(8);
        let config = Config { expanded: units(EXPANDED), ..guests() };
        let dialog = open(&ctx, &mut p, config.clone());
        let state = |ctx: &ApiContext| {
            let shared = ctx.shared.borrow();
            let task = &shared.gui.ext.get::<TaskDialogs>().0[&dialog];
            let window = shared.gui.window(dialog).unwrap();
            (task.elements[1] != 0, shared.gui.window(task.expander).unwrap().title.clone(), (window.x, window.y, window.width), window.height, user::children(&shared.gui, dialog).len())
        };
        let closed = state(&ctx);
        assert_eq!((closed.0, closed.1.as_str()), (false, "See details"));
        user::set_window_pos(&ctx, &mut p, dialog, 0, 40, 50, 0, 0, 0x1 | 0x4 | 0x10);
        p.seen.clear();
        let expander = with_task(&ctx, dialog, |t| t.expander).unwrap();
        user::set_focus(&ctx, &mut p, expander);
        task_proc(&ctx, &mut p, dialog, WM_COMMAND, EXPANDER, expander);
        let shown = state(&ctx);
        assert_eq!((shown.0, shown.1.as_str(), shown.2), (true, "Hide details", (40, 50, closed.2 .2)), "shown, where the dialog was");
        assert!(shown.3 > closed.3, "{} > {}", shown.3, closed.3);
        assert_eq!(shown.4, closed.4 + 1, "the old controls are gone");
        let again = with_task(&ctx, dialog, |t| t.expander).unwrap();
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, again, "the focus stays on the expander");
        // What was chosen is kept.
        let (radio, marked) = with_task(&ctx, dialog, |t| (t.radio, t.radios[1].1)).unwrap();
        assert_eq!((radio, is_checked(&ctx, marked)), (201, true));
        task_proc(&ctx, &mut p, dialog, WM_COMMAND, EXPANDER, again);
        let hidden = state(&ctx);
        assert_eq!((hidden.0, hidden.1.as_str(), hidden.2, hidden.3), (false, "See details", (40, 50, closed.2 .2), closed.3));
        assert_eq!(p.seen, [(TDN_EXPANDO_BUTTON_CLICKED, 1), (TDN_EXPANDO_BUTTON_CLICKED, 0)]);
        finish(&ctx, &mut p, dialog);

        let dialog = open(&ctx, &mut p, Config { flags: TDF_EXPANDED_BY_DEFAULT, collapsed_label: units("More"), expanded_label: units("Less"), ..config });
        let (text, label) = with_task(&ctx, dialog, |t| (t.elements[1], t.expander)).unwrap();
        assert_ne!(text, 0);
        assert_eq!(ctx.shared.borrow().gui.window(label).unwrap().title, "Less");
        finish(&ctx, &mut p, dialog);
    }

    /// #906: the progress bar's messages answer what Windows' do
    /// (`taskdlg.c`, run 50482663237, dialogs 19 and 20): the range, the
    /// position and the state the ones before; a marquee turned on is
    /// PBS_MARQUEE and starts at the range's low end, and its position
    /// is not set.
    #[test]
    fn a_task_dialogs_progress_bar_answers_as_windows_does() {
        let (ctx, mut p) = program(4);
        let dialog = open(&ctx, &mut p, Config { flags: TDF_SHOW_PROGRESS_BAR, callback: 0, ..guests() });
        let bar = with_task(&ctx, dialog, |t| t.bar).unwrap();
        let style = |ctx: &ApiContext| ctx.shared.borrow().gui.window(bar).map(|w| (w.class.clone(), w.style & 0x8));
        assert_eq!(style(&ctx), Some(("msctls_progress32".to_string(), 0)));
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_RANGE, 0, 60 << 16 | 10), 0x0064_0000, "0..100 before");
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 35, 0), 10, "the position came into the range");
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 20, 0), 35);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_STATE, 2, 0), 1, "PBST_NORMAL before PBST_ERROR");
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_STATE, 3, 0), 2);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_MARQUEE_PROGRESS_BAR, 1, 0), 0);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0), 1);
        assert_eq!(style(&ctx).unwrap().1, 0x8, "PBS_MARQUEE");
        assert_eq!(with_task(&ctx, dialog, |t| t.progress), Some(Progress { low: 10, high: 60, pos: 10, state: 3, marquee: true }));
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_MARQUEE_PROGRESS_BAR, 0, 0), 0);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 50, 0), 10);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_RANGE, 0, 200 << 16), 0x003C_000A);
        assert_eq!(style(&ctx).unwrap().1, 0);
        // PBM_GETPOS: the bar itself shows it.
        assert_eq!(user::send(&ctx, &mut p, bar, 0x408, 0, 0), 50);
        finish(&ctx, &mut p, dialog);

        // A marquee from the start: its position is not set, while it
        // is one and after.
        let dialog = open(&ctx, &mut p, Config { flags: TDF_SHOW_MARQUEE_PROGRESS_BAR, callback: 0, ..guests() });
        let bar = with_task(&ctx, dialog, |t| t.bar).unwrap();
        assert_eq!(ctx.shared.borrow().gui.window(bar).unwrap().style & 0x8, 0x8);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 35, 0), 0);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0), 1);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_MARQUEE_PROGRESS_BAR, 0, 0), 0);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 35, 0), 0);
        finish(&ctx, &mut p, dialog);

        // No bar: nothing to answer with.
        let dialog = open(&ctx, &mut p, Config { callback: 0, ..guests() });
        assert_eq!(with_task(&ctx, dialog, |t| t.bar), Some(0));
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 35, 0), 0);
        finish(&ctx, &mut p, dialog);
    }

    /// #906: with TDF_CALLBACK_TIMER the dialog has a timer of 200
    /// milliseconds whose ticks tell the callback TDN_TIMER with the
    /// time since the dialog opened, or since the callback last answered
    /// S_FALSE (`taskdlg.c`, dialog 22); without the flag there is none.
    #[test]
    fn a_task_dialogs_timer_tells_its_callback() {
        let (ctx, mut p) = program(8);
        let timers = |ctx: &ApiContext, dialog: u32| ctx.shared.borrow().gui.timers.iter().filter(|t| t.hwnd == dialog).map(|t| (t.id, t.interval, t.proc_va)).collect::<Vec<_>>();
        let plain = open(&ctx, &mut p, guests());
        assert!(timers(&ctx, plain).is_empty());
        task_proc(&ctx, &mut p, plain, WM_TIMER, TIMER as u32, 0);
        finish(&ctx, &mut p, plain);
        p.seen.clear();
        let dialog = open(&ctx, &mut p, Config { flags: TDF_CALLBACK_TIMER, radios: Vec::new(), ..guests() });
        assert_eq!(timers(&ctx, dialog), [(TIMER, 200, 0)]);
        // The dialog opened a second and a half ago.
        let opened = with_task(&ctx, dialog, |t| {
            t.started = t.started.wrapping_sub(1500);
            t.started
        })
        .unwrap();
        p.seen.clear();
        assert_eq!(task_proc(&ctx, &mut p, dialog, WM_TIMER, TIMER as u32, 0), 1);
        assert_eq!(p.seen.len(), 1);
        assert_eq!(p.seen[0].0, TDN_TIMER);
        assert!((1500..1600).contains(&p.seen[0].1), "{} milliseconds", p.seen[0].1);
        assert_eq!(with_task(&ctx, dialog, |t| t.started), Some(opened), "the count goes on");
        p.restart = true;
        task_proc(&ctx, &mut p, dialog, WM_TIMER, TIMER as u32, 0);
        p.restart = false;
        task_proc(&ctx, &mut p, dialog, WM_TIMER, TIMER as u32, 0);
        assert!(p.seen[2].1 < 100, "S_FALSE began the count again: {}", p.seen[2].1);
        // Another timer's tick is not the dialog's.
        assert_eq!(task_proc(&ctx, &mut p, dialog, WM_TIMER, 5, 0), 0);
        assert_eq!(p.seen.len(), 3);
        finish(&ctx, &mut p, dialog);
    }

    /// #906: TDM_NAVIGATE_PAGE shows another configuration's page in the
    /// dialog, where it is; it answers 0, the callback hears
    /// TDN_DIALOG_CONSTRUCTED before it answers and TDN_NAVIGATED after,
    /// and neither TDN_CREATED nor TDN_DESTROYED (`taskdlg.c`, dialog 26:
    /// "7(0) 0(0) 6(200) 7(0)" as the message answers, "1(0)" later). The
    /// dialog then ends with the new page's buttons, and nothing of the
    /// old page is left chosen.
    #[test]
    fn a_task_dialog_navigates_to_another_page() {
        let (ctx, mut p) = program(8);
        let dialog = open(&ctx, &mut p, Config { default_radio: 200, ..guests() });
        user::set_window_pos(&ctx, &mut p, dialog, 0, 40, 50, 0, 0, 0x1 | 0x4 | 0x10);
        task_proc(&ctx, &mut p, dialog, TDM_CLICK_VERIFICATION, 1, 0);
        task_proc(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, 100, 0);
        // The second page: a title, a main instruction, Close, a
        // verification box, the same callback (the 64-bit layout).
        const AT: u32 = 0x2_0000;
        for (index, text) in ["Page two", "The second page", "Do not ask again"].into_iter().enumerate() {
            unicode::write_wide(&mut p, 0x3_0000 + index as u32 * 0x100, &units(text), true);
        }
        p.write_bytes(AT, &[0; 160]).unwrap();
        p.write_u32(AT, 160).unwrap();
        p.write_u32(AT + 24, 0x20).unwrap();
        for (offset, value) in [(28, 0x3_0000u64), (44, 0x3_0100), (92, 0x3_0200), (140, CALLBACK), (148, DATA)] {
            p.write_bytes(AT + offset, &value.to_le_bytes()).unwrap();
        }
        let before = user::children(&ctx.shared.borrow().gui, dialog);
        p.seen.clear();
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_NAVIGATE_PAGE, 0, AT), 0);
        assert_eq!(p.seen, [(TDN_DIALOG_CONSTRUCTED, 0)]);
        {
            let mut shared = ctx.shared.borrow_mut();
            let posted: Vec<u32> = shared.gui.posted.iter().filter(|m| m.hwnd == dialog).map(|m| m.message).collect();
            assert!(posted.contains(&NAVIGATED), "{posted:x?}");
            shared.gui.posted.clear();
            let window = shared.gui.window(dialog).unwrap();
            assert_eq!((window.x, window.y, window.title.as_str()), (40, 50, "Page two"));
            assert_eq!(window.style & user::WS_SYSMENU, 0, "Close alone does not cancel");
            assert!(before.iter().all(|&old| shared.gui.window(old).is_none()), "the first page's controls are gone");
            let task = &shared.gui.ext.get::<TaskDialogs>().0[&dialog];
            assert_eq!(task.buttons.iter().map(|b| b.0).collect::<Vec<_>>(), [8]);
            assert_eq!((task.radios.len(), task.radio, task.verified, task.disabled.len()), (0, 0, false, 0));
            assert_ne!(task.verification, 0);
        }
        task_proc(&ctx, &mut p, dialog, NAVIGATED, 0, 0);
        task_proc(&ctx, &mut p, dialog, WM_COMMAND, 100, 0);
        assert_eq!(result(&ctx, dialog), None, "no button of this page");
        task_proc(&ctx, &mut p, dialog, WM_COMMAND, 8, 0);
        assert_eq!(result(&ctx, dialog), Some(8));
        assert_eq!(finish(&ctx, &mut p, dialog), (0, false));
        assert_eq!(p.seen, [(TDN_DIALOG_CONSTRUCTED, 0), (TDN_NAVIGATED, 0), (TDN_BUTTON_CLICKED, 8), (TDN_DESTROYED, 0)]);
    }

    /// #906, as `taskdlg.c` measured (run 50482663237): the dialog's
    /// styles with TDF_CAN_BE_MINIMIZED (96CA0284) and TDF_RTL_LAYOUT
    /// (extended 00410101); TDF_POSITION_RELATIVE_TO_WINDOW puts it over
    /// its owner's window; WM_HELP tells the callback TDN_HELP and
    /// answers 0; TDM_ENABLE_BUTTON, TDM_UPDATE_ICON,
    /// TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE and TDM_SET_ELEMENT_TEXT
    /// answer 0, of an element there is not too; a button turned off is
    /// clicked by TDM_CLICK_BUTTON all the same; TDM_SET_ELEMENT_TEXT
    /// with a longer text makes the dialog as high as it needs.
    /// A text's size in the task dialog's fonts as Windows measured the
    /// probe's texts (`taskdlg.c` round 959, run 50496667160: "n" 9
    /// pixels at 16, 7 at 12; the blank 4 and 3; lines 21 and 15),
    /// broken at blanks into `room` as DrawText breaks them.
    fn round959_measure(text: &[u16], main: bool, room: i32) -> (i32, i32) {
        let known = |text: &str| -> Option<i32> {
            Some(match (text, main) {
                ("The main instruction", true) => 142,
                ("The content of the dialog.", false) => 137,
                ("The first", true) => 56,
                ("The second", true) => 78,
                ("OK", false) => 16,
                ("See details", false) => 55,
                ("Hide details", false) => 62,
                _ => return None,
            })
        };
        let width = |piece: &[u16]| -> i32 {
            let piece = String::from_utf16_lossy(piece);
            known(&piece).unwrap_or_else(|| piece.chars().map(|c| match (c, main) { ('n', true) => 9, ('n', false) => 7, (' ', true) => 4, (' ', false) => 3, (_, true) => 9, (_, false) => 7 }).sum())
        };
        let (widest, lines) = controls::wrapped_extent(&width, text, room);
        (widest, lines * if main { 21 } else { 15 })
    }

    /// #961: how wide Windows makes a dialog without cxWidth (`taskdlg.c`
    /// round 959, runs 50496667160 and 50497380981,
    /// testdata/taskdialog-widths-windows.txt): with TDF_SIZE_TO_CONTENT
    /// as its text, with command links as the widest link, and as its
    /// height laid out 556 wide asks (`width_for_height`, #992), its
    /// texts broken again into the width that
    /// gives; replayed for every dialog of the runs.
    #[test]
    fn a_task_dialog_is_as_wide_as_windows_makes_it() {
        let words = |n: usize| -> Vec<u16> { units(&vec!["nnnn"; n].join(" ")) };
        let lines = |n: usize, unit: &str| -> Vec<u16> { units(&vec![unit; n].join("\n")) };
        let named = |n: usize, name: &dyn Fn(usize) -> String, first: u32| -> Vec<(u32, Vec<u16>)> { (0..n).map(|k| (first + k as u32, units(&name(k)))).collect() };
        let config_of = |series: &str, n: usize| -> Option<(Config, Shown)> {
            let mut config = Config { main: units("The main instruction"), ..Config::default() };
            let mut shown = Shown { icon: series.contains("an icon"), ..Shown::default() };
            let radio_names = ["One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten", "Eleven", "Twelve"];
            let link_pair = |first: Vec<u16>| vec![(100, first), (101, units("The second"))];
            match series.trim_end_matches(", an icon").replace(", an icon,", ",").as_str() {
                // Run 50496667160 (dialog 950).
                "content of N words" | "TDF_SIZE_TO_CONTENT, content of N words" => {
                    config.content = words(n);
                    if series.starts_with("TDF_SIZE_TO_CONTENT") {
                        config.flags = TDF_SIZE_TO_CONTENT;
                    }
                }
                "a main instruction of N words" => config.main = words(n),
                "command links, the first with a note of N words" | "command links without icons, the first with a note of N words" => {
                    config.buttons = link_pair([units("The first\n"), words(n)].concat());
                    config.content = units("The content of the dialog.");
                    config.flags = if series.contains("without icons") { TDF_USE_COMMAND_LINKS_NO_ICON } else { TDF_USE_COMMAND_LINKS };
                }
                "command links, the first's title N words" => {
                    config.buttons = link_pair(words(n));
                    config.content = units("The content of the dialog.");
                    config.flags = TDF_USE_COMMAND_LINKS;
                }
                "expanded by default, expanded information of N words" | "expanded by default, N words" => {
                    config.content = units("The content of the dialog.");
                    config.expanded = words(n);
                    config.flags = TDF_EXPANDED_BY_DEFAULT;
                    shown.open = true;
                }
                "N command links, no notes" => {
                    config.buttons = named(n, &|k| format!("Link {}", k & 3), 100);
                    config.flags = TDF_USE_COMMAND_LINKS;
                }
                // Run 50497380981 (part W).
                "N radio buttons" => config.radios = named(n, &|k| if n <= 12 && k < 12 { radio_names[k].to_string() } else { format!("R{k}") }, 200),
                "content of N lines of one letter" => config.content = lines(n, "n"),
                "a main instruction of N lines of one letter" => config.main = lines(n, "n"),
                "N command links" => {
                    config.buttons = named(n, &|k| format!("R{k}"), 100);
                    config.flags = TDF_USE_COMMAND_LINKS;
                }
                "content of N lines of 30 n" => config.content = lines(n, &"n".repeat(30)),
                "content of N lines of 12 n" => config.content = lines(n, &"n".repeat(12)),
                "a footer of N lines of one letter" => config.footer = lines(n, "n"),
                "content of N lines of one letter, no main instruction" => (config.main, config.content) = (Vec::new(), lines(n, "n")),
                "N radio buttons, content of 40 words" => (config.content, config.radios) = (words(40), named(n, &|k| format!("R{k}"), 200)),
                _ => return None,
            }
            Some((config, shown))
        };
        let (mut checked, mut header) = (0, None::<(String, usize)>);
        for line in include_str!("testdata/taskdialog-widths-windows.txt").lines() {
            // "r959 dialog 950, SERIES, N n, the text W wide (flags F):" then " opened: client W x H";
            // "r959 w SERIES, N n: client W x H".
            let (series, n, client) = if let Some(rest) = line.strip_prefix("r959 dialog 950, ") {
                let (series, rest) = rest.split_once(", N ").unwrap();
                header = Some((series.to_string(), rest.split(',').next().unwrap().parse().unwrap()));
                continue;
            } else if let Some(client) = line.strip_prefix(" opened: client ") {
                let Some((series, n)) = header.take() else { continue };
                (series, n, client.to_string())
            } else if let Some(rest) = line.strip_prefix("r959 w ") {
                let (head, client) = rest.split_once(": client ").unwrap();
                let (series, n) = head.rsplit_once(", N ").unwrap();
                (series.to_string(), n.parse().unwrap(), client.to_string())
            } else {
                continue;
            };
            let (w, h) = client.split_once(" x ").unwrap();
            let (w, h): (i32, i32) = (w.parse().unwrap(), h.parse().unwrap());
            // (Windows makes no dialog higher than 681: not here.)
            if h >= 681 {
                continue;
            }
            let Some((config, shown)) = config_of(&series, n) else { panic!("no dialog for {series:?}") };
            let plan = layout(&config, shown, &round959_measure);
            assert_eq!(plan.client, (w, h), "{series}, N {n}");
            checked += 1;
        }
        assert_eq!(checked, 910, "the dialogs replayed");
        // Dialogs 902 and 905 of run 50496667160: a progress bar 10 above
        // command links, the panel's end 10 below them (350 x 194).
        let links = vec![(100, units("The first\nA note about the first.")), (101, units("The second"))];
        let config = Config { flags: TDF_SHOW_PROGRESS_BAR | TDF_USE_COMMAND_LINKS, buttons: links, main: units("The main instruction"), ..Config::default() };
        for icon in [false, true] {
            let plan = layout(&config, Shown { icon, ..Shown::default() }, &round959_measure);
            let left = if icon { 52 } else { 10 };
            assert_eq!((plan.client, plan.progress.map(|r| (r.left, r.top, r.bottom))), ((350, 194), Some((left, 61, 76))));
            assert_eq!(plan.links.iter().map(|r| (r.top, r.height())).collect::<Vec<_>>(), [(86, 57), (143, 41)]);
        }
    }

    /// #992: the width of a height is ⌊5 ⌊√(210 h)⌋ / 3⌋ (`taskdlg.c`
    /// round 991 part T, run 50504412777 on Windows Server 2025 and
    /// 2022: every height from 191 to 681 that lines of the main
    /// instruction (21), of the content (15) and radio buttons (22) make,
    /// 454 of them, each exact; testdata/taskdialog-widths-windows.txt's
    /// `r992 h` lines, replayed through the whole layout).
    #[test]
    fn a_task_dialogs_width_follows_its_height_as_windows_makes_it() {
        // Examples of the rule, and its lattice: 0, 1 or 3 modulo 5.
        assert_eq!([200, 221, 289, 557, 672, 684, 706, 1002].map(width_for_height), [340, 358, 410, 570, 625, 630, 641, 763]);
        assert!((1..2000).all(|h| [0, 1, 3].contains(&(width_for_height(h) % 5))));
        let lines = |n: usize| -> Vec<u16> { units(&vec!["n"; n].join("\n")) };
        let mut checked = 0;
        for line in include_str!("testdata/taskdialog-widths-windows.txt").lines() {
            // "r992 h main M, content N, radios R: client W x H".
            let Some(rest) = line.strip_prefix("r992 h main ") else { continue };
            let numbers: Vec<i32> = rest.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap()).collect();
            let [main, content, radios, w, h] = numbers[..] else { panic!("{line}") };
            if h >= 681 {
                continue;
            }
            let config = Config {
                main: lines(main as usize),
                content: lines(content as usize),
                radios: (0..radios).map(|k| (200 + k as u32, units(&format!("R{k}")))).collect(),
                ..Config::default()
            };
            let plan = layout(&config, Shown::default(), &round959_measure);
            assert_eq!(plan.client, (w, h), "{line}");
            checked += 1;
        }
        assert_eq!(checked, 454, "the dialogs replayed");
    }

    /// #991: no dialog is higher than the work area lets it be
    /// (`taskdlg.c` round 991, runs 50504412777 and 50505114731, dialogs 9912 to 9918:
    /// on Windows Server 2025's work area of 720 a client area of 681, on
    /// Server 2022's of 728, 689), as wide as its whole height asks; the
    /// content alone scrolls when it is higher than what is too much, the
    /// whole client area otherwise.
    #[test]
    fn a_task_dialog_too_high_for_the_work_area_scrolls_as_on_windows() {
        let measure = |text: &[u16], main: bool, room: i32| -> (i32, i32) {
            // ("Cancel" 36 wide, as the dialogs' buttons said.)
            if !main && String::from_utf16_lossy(text) == "Cancel" { (36, 15) } else { round959_measure(text, main, room) }
        };
        let lines = |n: usize| -> Vec<u16> { units(&(0..n).map(|k| if k == 0 { "first" } else if k == n - 1 { "last" } else { "n" }).collect::<Vec<_>>().join("\n")) };
        let radios = |n: u32| -> Vec<(u32, Vec<u16>)> { (0..n).map(|k| (200 + k, units(&format!("R{k}")))).collect() };
        let main = Config { main: units("The main instruction"), ..Config::default() };
        let at = |r: Rect| (r.left, r.top, r.right, r.bottom);
        let scroll = |plan: &Layout| plan.scroll.map(|s| (at(s.bar), s.total, s.page, s.content));
        // 9912: content of 60 lines: it scrolls in a panel 579 high, its
        // text 17 narrower, the scroll bar right of it; 763 wide (1002).
        let tall = Config { content: lines(60), ..main.clone() };
        let plan = layout_within(&tall, Shown::default(), &measure, 681);
        assert_eq!((plan.client, plan.content.map(at), scroll(&plan)), ((763, 681), Some((10, 46, 736, 946)), Some(((736, 46, 753, 625), 900, 579, true))));
        assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(685, 649, 753, 672)]);
        // On Server 2022 (689): the panel and the button 8 lower.
        let plan = layout_within(&tall, Shown::default(), &measure, 689);
        assert_eq!((plan.client, scroll(&plan), plan.buttons[0].top), ((763, 689), Some(((736, 46, 753, 633), 900, 587, true)), 657));
        // 9918: with an icon, the same beside it.
        let plan = layout_within(&tall, Shown { icon: true, ..Shown::default() }, &measure, 681);
        assert_eq!((plan.client, plan.main.map(|r| (r.left, r.top)), plan.content.map(at), scroll(&plan)), ((763, 681), Some((52, 10)), Some((52, 46, 736, 946)), Some(((736, 46, 753, 625), 900, 579, true))));
        // 9913: 34 radio buttons and no content: the whole client area
        // scrolls, laid out 17 narrower, 860 high in all.
        let plan = layout_within(&Config { radios: radios(34), ..main.clone() }, Shown::default(), &measure, 681);
        assert_eq!((plan.client, scroll(&plan)), ((706, 681), Some(((689, 0, 706, 681), 860, 681, false))));
        assert_eq!((at(plan.radios[0]), at(plan.radios[33]), at(plan.buttons[0])), ((20, 61, 669, 78), (20, 787, 669, 804), (611, 828, 679, 851)));
        // 9917: a line of content is less than what is too much: the
        // whole client area scrolls.
        let plan = layout_within(&Config { content: units("first"), radios: radios(34), ..main.clone() }, Shown::default(), &measure, 681);
        assert_eq!((plan.client, scroll(&plan), plan.content.map(at)), ((713, 681), Some(((696, 0, 713, 681), 875, 681, false)), Some((10, 46, 686, 61))));
        assert_eq!((at(plan.radios[0]), at(plan.buttons[0])), ((20, 76, 676, 93), (618, 843, 686, 866)));
        // 9915: content of 30 lines and 20 radio buttons: the content's
        // panel 129 high, the radio buttons (full width) below it.
        let plan = layout_within(&Config { content: lines(30), radios: radios(20), ..main.clone() }, Shown::default(), &measure, 681);
        assert_eq!((plan.client, scroll(&plan), plan.content.map(at)), ((763, 681), Some(((736, 46, 753, 175), 450, 129, true)), Some((10, 46, 736, 496))));
        assert_eq!((at(plan.radios[0]), at(plan.radios[19]), at(plan.buttons[0])), ((20, 190, 743, 207), (20, 608, 743, 625), (685, 649, 753, 672)));
        // 9916: content of 50 lines, a verification box, OK and Cancel
        // and a footer: all below the panel moved up.
        let config = Config { content: lines(50), footer: units("The footer"), verification: units("Verify"), common: 0x1 | TDCBF_CANCEL_BUTTON, ..main.clone() };
        let plan = layout_within(&config, Shown::default(), &measure, 681);
        assert_eq!((plan.client, scroll(&plan), plan.content.map(at)), ((718, 681), Some(((691, 46, 708, 590), 750, 544, true)), Some((10, 46, 691, 796))));
        assert_eq!((plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), plan.footer.map(at)), (vec![(558, 614, 630, 637), (636, 614, 708, 637)], Some((10, 657, 708, 672))));
        // Low enough: nothing scrolls.
        assert_eq!(layout_within(&Config { content: lines(30), ..main.clone() }, Shown::default(), &measure, 681).scroll, None);
        // Round 991's heights (`r992 h`) Windows made 681 high: as wide
        // as the height they would have had asks.
        let mut capped = 0;
        for line in include_str!("testdata/taskdialog-widths-windows.txt").lines() {
            let Some(rest) = line.strip_prefix("r992 h main ") else { continue };
            let numbers: Vec<i32> = rest.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap()).collect();
            let [main, content, radios, w, h] = numbers[..] else { panic!("{line}") };
            if h < 681 {
                continue;
            }
            let lines = |n: i32| -> Vec<u16> { units(&vec!["n"; n as usize].join("\n")) };
            let config = Config { main: lines(main), content: lines(content), radios: (0..radios).map(|k| (200 + k as u32, units(&format!("R{k}")))).collect(), ..Config::default() };
            assert_eq!(layout_within(&config, Shown::default(), &measure, 681).client, (w, h), "{line}");
            capped += 1;
        }
        assert_eq!(capped, 80, "the dialogs replayed");
    }

    /// #991: what the scroll bar's arrows, pages and ends do (run
    /// 50505114731: SB_LINEDOWN 10; SB_PAGEDOWN and SB_BOTTOM to 321 of
    /// max 899 page 579, 179 of 859 by 681, 194 of 874 by 681).
    /// #1010: what scrolls in a panel of its own (`taskdlg.c` round 1010,
    /// runs 50509448493 and 50509623542, testdata/taskdialog1010-windows.txt, Windows
    /// Server 2025's work area): expanded information shown in the
    /// content's area scrolls with the content (dialogs 10102 and 10104,
    /// without content the content's place kept 10 above it); in the
    /// footer's area the whole client area scrolls (10103); and a panel
    /// lower than 40 is none: the whole client area scrolls (the series).
    #[test]
    fn what_scrolls_in_a_too_high_task_dialogs_panel_is_as_on_windows() {
        let measure = |text: &[u16], main: bool, room: i32| -> (i32, i32) { round959_measure(text, main, room) };
        let lines = |n: usize, first: &str, other: &str, last: &str| -> Vec<u16> { units(&(0..n).map(|k| if k == 0 { first } else if k == n - 1 { last } else { other }).collect::<Vec<_>>().join("\n")) };
        let at = |r: Rect| (r.left, r.top, r.right, r.bottom);
        let scroll = |plan: &Layout| plan.scroll.map(|s| (at(s.bar), s.total, s.page, s.content));
        let open = Shown { open: true, ..Shown::default() };
        let expanded = Config { main: units("The main instruction"), content: units("first"), expanded: lines(60, "top", "x", "end"), flags: TDF_EXPANDED_BY_DEFAULT, ..Config::default() };
        // 10102: the panel from the content's top to the information's
        // end, 925 high; the information as narrow as the content.
        let plan = layout_within(&expanded, open, &measure, 681);
        assert_eq!((plan.client, scroll(&plan)), ((773, 681), Some(((746, 46, 763, 625), 925, 579, true))));
        assert_eq!((plan.content.map(at), plan.expanded.map(at), plan.expander.map(|r| r.top), plan.buttons[0].top), (Some((10, 46, 746, 61)), Some((10, 71, 746, 971)), Some(650), 649));
        // 10104: no content: the panel from its place, 10 above the
        // information.
        let plan = layout_within(&Config { content: Vec::new(), ..expanded.clone() }, open, &measure, 681);
        assert_eq!((plan.client, scroll(&plan), plan.expanded.map(at)), ((766, 681), Some(((739, 46, 756, 625), 910, 579, true)), Some((10, 56, 739, 956))));
        // 10103: TDF_EXPAND_FOOTER_AREA: the whole client area, 1037.
        let plan = layout_within(&Config { flags: TDF_EXPANDED_BY_DEFAULT | TDF_EXPAND_FOOTER_AREA, ..expanded.clone() }, open, &measure, 681);
        assert_eq!((plan.client, scroll(&plan)), ((776, 681), Some(((759, 0, 776, 681), 1037, 681, false))));
        assert_eq!((plan.expander.map(|r| r.top), plan.expanded.map(at)), (Some(86), Some((10, 128, 749, 1028))));
        // 10105 and 10106: panels 63 and 41 high; 10107: 19, none.
        let content = Config { main: units("The main instruction"), content: lines(40, "first", "n", "last"), ..Config::default() };
        let radios = |n: u32| -> Vec<(u32, Vec<u16>)> { (0..n).map(|k| (200 + k, units(&format!("R{k}")))).collect() };
        for (count, client, expected) in [(23, 841, ((814, 46, 831, 109), 600, 63, true)), (24, 850, ((823, 46, 840, 87), 600, 41, true)), (25, 856, ((839, 0, 856, 681), 1262, 681, false))] {
            let plan = layout_within(&Config { radios: radios(count), ..content.clone() }, Shown::default(), &measure, 681);
            assert_eq!((plan.client, scroll(&plan)), ((client, 681), Some(expected)), "{count} radio buttons");
        }
        // The series: content of 40 or 4 lines, main instructions of 2 to
        // 23 lines, 24 to 3 radio buttons.
        let mut replayed = 0;
        let text = include_str!("testdata/taskdialog1010-windows.txt");
        let mut rows = text.lines();
        while let Some(line) = rows.next() {
            let Some(rest) = line.strip_prefix("r1010 series: content ") else { continue };
            let numbers = |l: &str| -> Vec<i32> { l.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap()).collect() };
            let [content_lines, main_lines, count, ..] = numbers(rest)[..] else { panic!("{line}") };
            let next = rows.next().unwrap();
            let [w, h, l, t, r, b, _, max, page, ..] = numbers(next)[..] else { panic!("{next}") };
            let config = Config {
                main: lines(main_lines as usize, "m", "m", "m"),
                content: lines(content_lines as usize, "n", "n", "n"),
                radios: radios(count as u32),
                ..Config::default()
            };
            let plan = layout_within(&config, Shown::default(), &measure, 681);
            assert_eq!((plan.client, scroll(&plan)), ((w, h), Some(((l, t, r, b), max + 1, page, page < 681))), "{line}");
            replayed += 1;
        }
        assert_eq!(replayed, 44, "the series replayed");
    }

    /// #1010: content with hyperlinks (a SysLink) scrolled in its panel
    /// moves as Windows' does (`taskdlg.c` round 1010, run 50509448493,
    /// dialog 10101: a SysLink 900 high whose links 0, 29 and 59 are at
    /// 46, 481 and 931, at 36, 471 and 921 after SB_LINEDOWN and at -275,
    /// 160 and 610 after SB_BOTTOM (321), what is outside the panel 46 to
    /// 625 cut; Tab to a link out of sight scrolls nothing): the SysLink
    /// as high as the panel, its text drawn that much higher in it, its
    /// links found where they are drawn.
    #[test]
    fn hyperlink_content_scrolls_in_its_panel_as_on_windows() {
        let (ctx, mut p) = program(8);
        let content = (0..60).map(|k| if k == 0 || k == 29 || k == 59 { format!("<a href=\"l{k}\">link {k}</a>") } else { "n".to_string() }).collect::<Vec<_>>().join("\n");
        let config = Config { flags: TDF_ENABLE_HYPERLINKS, main: units("The main instruction"), content: units(&content), ..Config::default() };
        let dialog = open(&ctx, &mut p, config);
        let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
        let scroll = task.plan.scroll.unwrap();
        assert!(scroll.content);
        let line = task.plan.content.unwrap().height() / 60;
        let (top, bottom) = (scroll.bar.top, scroll.bar.bottom);
        let rows = |ctx: &ApiContext| -> (i32, i32) {
            let element = with_task(ctx, dialog, |t| t.elements[0]).unwrap();
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(element).unwrap();
            (window.y, window.y + window.height)
        };
        assert_eq!(rows(&ctx).0, top);
        assert_eq!(rows(&ctx), (top, bottom), "the SysLink as high as its panel");
        // Which link is at a row of the dialog (the SysLink's top at the
        // panel's).
        let at_row = |ctx: &ApiContext, row: i32| -> Option<usize> {
            let element = with_task(ctx, dialog, |t| t.elements[0]).unwrap();
            crate::win32::syslink::link_at_point(ctx, element, 2, row - top)
        };
        assert_eq!((at_row(&ctx, top), at_row(&ctx, top + 29 * line + 1), at_row(&ctx, top + line + 1)), (Some(0), Some(1), None));
        // SB_LINEDOWN: all 10 higher.
        user::send(&ctx, &mut p, dialog, WM_VSCROLL, 1, task.scroll_bar);
        let bar = with_task(&ctx, dialog, |t| t.scroll_bar).unwrap();
        assert_eq!(at_row(&ctx, top + 29 * line - 10 + 1), Some(1));
        assert_eq!(at_row(&ctx, top + line - 10 - 1), Some(0), "the first link's line cut by the panel's top");
        // SB_BOTTOM: the last link at the panel's end.
        user::send(&ctx, &mut p, dialog, WM_VSCROLL, 7, bar);
        let pos = with_task(&ctx, dialog, |t| t.scroll).unwrap();
        assert_eq!(pos, scroll.total - scroll.page);
        assert_eq!((at_row(&ctx, bottom - 1), at_row(&ctx, top + 29 * line - pos + 1)), (Some(2), Some(1)));
        assert_eq!(rows(&ctx), (top, bottom), "the SysLink kept in its panel");
    }

    /// #1010: expanded information shown in the content's area scrolls
    /// with the content in its panel: the lines above the panel gone,
    /// none drawn below it.
    #[test]
    fn expanded_information_scrolls_with_the_content() {
        let (ctx, mut p) = program(8);
        let expanded = units(&(0..60).map(|k| format!("x{k}")).collect::<Vec<_>>().join("\n"));
        let config = Config { flags: TDF_EXPANDED_BY_DEFAULT, main: units("The main instruction"), content: units("first"), expanded, ..Config::default() };
        let dialog = open(&ctx, &mut p, config);
        let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
        let scroll = task.plan.scroll.unwrap();
        assert!(scroll.content, "the content's panel");
        let (top, bottom) = (scroll.bar.top, scroll.bar.bottom);
        let expanded = task.plan.expanded.unwrap();
        let line = expanded.height() / 60;
        let element = |ctx: &ApiContext, index: usize| -> (String, i32, i32) {
            let hwnd = with_task(ctx, dialog, |t| t.elements[index]).unwrap();
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(hwnd).unwrap();
            (window.title.split('\n').next().unwrap().to_string(), window.y, window.y + window.height)
        };
        assert_eq!(element(&ctx, 1), ("x0".to_string(), expanded.top, bottom), "cut at the panel's end");
        // Scrolled past the content: the content nothing high at the
        // panel's top, the information's lines above it gone.
        let to = expanded.top - top + 3 * line;
        user::send(&ctx, &mut p, dialog, WM_VSCROLL, 4 | ((to as u32) << 16), task.scroll_bar);
        assert_eq!(element(&ctx, 1), ("x3".to_string(), top, bottom));
        let (_, y0, y1) = element(&ctx, 0);
        assert_eq!(y0, y1, "the content out of sight");
    }

    #[test]
    fn a_too_high_task_dialog_scrolls_by_windows_steps() {
        for (total, page, end) in [(900, 579, 321), (860, 681, 179), (875, 681, 194)] {
            assert_eq!(scrolled(0, 1, 0, total, page), 10, "SB_LINEDOWN");
            assert_eq!(scrolled(10, 3, 0, total, page), end, "SB_PAGEDOWN");
            assert_eq!(scrolled(end, 7, 0, total, page), end, "SB_BOTTOM");
            assert_eq!(scrolled(end, 0, 0, total, page), end - 10, "SB_LINEUP");
            assert_eq!(scrolled(end, 2, 0, total, page), (end - page).max(0), "SB_PAGEUP");
            assert_eq!(scrolled(end, 6, 0, total, page), 0, "SB_TOP");
            assert_eq!(scrolled(0, 4, 100, total, page), 100, "SB_THUMBPOSITION");
            assert_eq!(scrolled(0, 0, 0, total, page), 0);
        }
    }

    /// #991: a dialog too high for the work area has a scroll bar
    /// (SBS_VERT, 0x50000001 as Windows' is) with its range, and
    /// scrolled moves what scrolls: the whole client area, or the
    /// content's lines in its panel.
    #[test]
    fn a_too_high_task_dialog_moves_what_scrolls() {
        let (ctx, mut p) = program(8);
        let radios: Vec<(u32, Vec<u16>)> = (0..40).map(|k| (200 + k, units(&format!("R{k}")))).collect();
        let dialog = open(&ctx, &mut p, Config { main: units("The main instruction"), radios, ..Config::default() });
        let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
        let scroll = task.plan.scroll.unwrap();
        let (style, client_h) = {
            let shared = ctx.shared.borrow();
            let bar = shared.gui.window(task.scroll_bar).unwrap();
            let window = shared.gui.window(dialog).unwrap();
            let (_, t, _, b) = user::nc_insets_for(window.style, window.ex_style, false);
            assert_eq!(window.height - t - b, 768 - user::TASKBAR_HEIGHT - t - b, "the dialog as high as the work area");
            assert_eq!((bar.class.as_str(), bar.scroll[0]), ("ScrollBar", (0, scroll.total - 1, 0, scroll.page as u32)));
            (user::full_style(bar), window.height - t - b)
        };
        assert_eq!((style, scroll.page, scroll.content), (0x5000_0001, client_h, false));
        let top = |ctx: &ApiContext, hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| w.y).unwrap();
        let first = with_task(&ctx, dialog, |t| t.radios[0].1).unwrap();
        let before = top(&ctx, first);
        // SB_LINEDOWN from the bar: all 10 higher; the bar kept.
        user::send(&ctx, &mut p, dialog, WM_VSCROLL, 1, task.scroll_bar);
        let (bar, first) = with_task(&ctx, dialog, |t| (t.scroll_bar, t.radios[0].1)).unwrap();
        assert_eq!((bar, top(&ctx, first), with_task(&ctx, dialog, |t| t.scroll).unwrap()), (task.scroll_bar, before - 10, 10));
        assert_eq!(ctx.shared.borrow().gui.window(bar).unwrap().scroll[0].2, 10);
        // SB_THUMBTRACK waits for SB_THUMBPOSITION.
        user::send(&ctx, &mut p, dialog, WM_VSCROLL, 5 | (100 << 16), bar);
        assert_eq!(with_task(&ctx, dialog, |t| t.scroll).unwrap(), 10);
        user::send(&ctx, &mut p, dialog, WM_VSCROLL, 4 | (100 << 16), bar);
        assert_eq!(with_task(&ctx, dialog, |t| t.scroll).unwrap(), 100);

        // Content that scrolls in its panel: the lines above it gone.
        let content = units(&(0..80).map(|k| format!("line {k}")).collect::<Vec<_>>().join("\n"));
        let dialog = open(&ctx, &mut p, Config { main: units("The main instruction"), content, ..Config::default() });
        let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
        let scroll = task.plan.scroll.unwrap();
        assert!(scroll.content);
        let text = |ctx: &ApiContext| {
            let element = with_task(ctx, dialog, |t| t.elements[0]).unwrap();
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(element).unwrap();
            (window.title.split('\n').next().unwrap().to_string(), window.y, window.height)
        };
        let (_, y, height) = text(&ctx);
        assert_eq!(height, scroll.page, "the content as high as its panel");
        let line = task.plan.content.unwrap().height() / 80;
        user::send(&ctx, &mut p, dialog, WM_VSCROLL, 4 | ((line as u32 * 3) << 16), task.scroll_bar);
        assert_eq!(text(&ctx), ("line 3".to_string(), y, scroll.page));
        user::send(&ctx, &mut p, dialog, WM_VSCROLL, 1, task.scroll_bar);
        assert_eq!(text(&ctx), ("line 3".to_string(), y - 10, scroll.page + 10), "a line cut above the panel");
    }

    /// #991: Tab goes through a task dialog's SysLinks' links, in
    /// Windows' order, and Return on one tells TDN_HYPERLINK_CLICKED
    /// (`taskdlg.c` round 991, run 50505114731, dialog 9911: from OK,
    /// Cancel, the footer's link, the content's three links, OK; Shift+Tab
    /// from the content's first link: the footer's, Cancel, OK, the
    /// content's first; Return on the content's links "one", "two", "",
    /// on the footer's "foot").
    #[test]
    fn tab_goes_through_a_task_dialogs_links_as_on_windows() {
        let (ctx, mut p) = program(8);
        let content = "Content with <a href=\"one\">the first link</a> and <A HREF=\"two\">another</A>, and <a>one without a target</a>.";
        let config = Config {
            flags: TDF_ENABLE_HYPERLINKS,
            main: units("The main instruction"),
            content: units(content),
            footer: units("With <a href=\"foot\">a footer link</a>."),
            common: 0x1 | TDCBF_CANCEL_BUTTON,
            callback: CALLBACK,
            data: DATA,
            ..Config::default()
        };
        let dialog = open(&ctx, &mut p, config);
        let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
        let (content, footer) = (task.elements[0], task.elements[2]);
        let ok = task.buttons.iter().find(|b| b.0 == IDOK).unwrap().1;
        let cancel = task.buttons.iter().find(|b| b.0 == IDCANCEL).unwrap().1;
        let name = |hwnd: u32| if hwnd == ok { "OK" } else if hwnd == cancel { "Cancel" } else if hwnd == content { "content" } else if hwnd == footer { "footer" } else { "?" };
        let state = |ctx: &ApiContext| -> (String, Option<usize>) {
            let focus = ctx.shared.borrow().gui.focus_hwnd;
            let link = crate::win32::syslink::focused_link(ctx, focus);
            (name(focus).to_string(), link)
        };
        let key = |ctx: &ApiContext, p: &mut Program, vk: u32, shift: bool| {
            ctx.shared.borrow_mut().gui.keys[0x10] = if shift { 0x80 } else { 0 };
            let focus = ctx.shared.borrow().gui.focus_hwnd;
            // (A 64-bit MSG: hwnd, message, wParam, lParam 8 apart.)
            p.write_bytes(0x5_0000, &[0; 48]).unwrap();
            for (k, value) in [focus, 0x0100, vk, 1].into_iter().enumerate() {
                p.write_u32(0x5_0000 + 8 * k as u32, value).unwrap();
            }
            controls::is_dialog_message_for(ctx, p, dialog, 0x5_0000);
            ctx.shared.borrow_mut().gui.keys[0x10] = 0;
        };
        user::set_focus(&ctx, &mut p, ok);
        let mut seen = vec![state(&ctx)];
        for _ in 0..6 {
            key(&ctx, &mut p, 0x09, false);
            seen.push(state(&ctx));
        }
        let walk = |names: &[(&str, Option<usize>)]| names.iter().map(|&(n, l)| (n.to_string(), l)).collect::<Vec<_>>();
        assert_eq!(seen, walk(&[("OK", None), ("Cancel", None), ("footer", Some(0)), ("content", Some(0)), ("content", Some(1)), ("content", Some(2)), ("OK", None)]));
        // Shift+Tab: in through the content's first link, which goes back
        // out.
        key(&ctx, &mut p, 0x09, true);
        let mut seen = vec![state(&ctx)];
        for _ in 0..4 {
            key(&ctx, &mut p, 0x09, true);
            seen.push(state(&ctx));
        }
        assert_eq!(seen, walk(&[("content", Some(0)), ("footer", Some(0)), ("Cancel", None), ("OK", None), ("content", Some(0))]));
        // What the SysLink answers WM_GETDLGCODE with a key's MSG on each
        // link (round 991's plain dialog: Tab 102 102 100, Shift+Tab 100
        // 102 102, Return 104, a WM_CHAR 102, no MSG 100).
        user::set_focus(&ctx, &mut p, content);
        let code = |ctx: &ApiContext, p: &mut Program, message: u32, vk: u32, shift: bool| -> u32 {
            ctx.shared.borrow_mut().gui.keys[0x10] = if shift { 0x80 } else { 0 };
            p.write_bytes(0x5_0000, &[0; 48]).unwrap();
            for (k, value) in [content, message, vk].into_iter().enumerate() {
                p.write_u32(0x5_0000 + 8 * k as u32, value).unwrap();
            }
            let answer = user::send(ctx, p, content, 0x0087, vk, 0x5_0000);
            ctx.shared.borrow_mut().gui.keys[0x10] = 0;
            answer
        };
        let mut codes = Vec::new();
        for _ in 0..3 {
            codes.push((code(&ctx, &mut p, 0x100, 0x09, false), code(&ctx, &mut p, 0x100, 0x09, true), code(&ctx, &mut p, 0x100, 0x0D, false), code(&ctx, &mut p, 0x102, 0x09, false), user::send(&ctx, &mut p, content, 0x0087, 0, 0)));
            user::send(&ctx, &mut p, content, 0x0100, 0x09, 0);
        }
        assert_eq!(codes, [(0x102, 0x100, 0x104, 0x102, 0x100), (0x102, 0x102, 0x104, 0x102, 0x100), (0x100, 0x102, 0x104, 0x102, 0x100)]);
        // Return on each link: TDN_HYPERLINK_CLICKED, the dialog open.
        for (presses, href) in [(0, "foot"), (1, "one"), (2, "two"), (3, "")] {
            user::set_focus(&ctx, &mut p, cancel);
            for _ in 0..=presses {
                key(&ctx, &mut p, 0x09, false);
            }
            p.seen.clear();
            key(&ctx, &mut p, 0x0D, false);
            assert_eq!((p.seen.as_slice(), p.hrefs.pop().as_deref(), result(&ctx, dialog)), (&[(TDN_HYPERLINK_CLICKED, 0)][..], Some(href), None), "{href}");
        }
    }

    /// #960: with TDF_ENABLE_HYPERLINKS the content and the footer are
    /// SysLinks of their markup (LWS_TRANSPARENT), and a link pressed and
    /// let go tells the callback TDN_HYPERLINK_CLICKED with its href, ""
    /// without one (`taskdlg.c` round 959, run 50496667160, dialog 900).
    #[test]
    fn a_hyperlink_clicked_tells_the_callback_its_href() {
        use crate::win32::syslink::{LM_HITTEST, LWS_TRANSPARENT};
        let (ctx, mut p) = program(8);
        let content = "See <a href=\"one\">the first</a> or <a>the second</a>.";
        let config = Config { flags: TDF_ENABLE_HYPERLINKS, content: units(content), footer: units("A <a href=\"foot\">footer link</a>."), ..guests() };
        let dialog = open(&ctx, &mut p, config);
        let elements = with_task(&ctx, dialog, |t| t.elements).unwrap();
        for (element, markup) in [(elements[0], content), (elements[2], "A <a href=\"foot\">footer link</a>.")] {
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(element).unwrap();
            assert_eq!((window.class.as_str(), window.title.as_str(), user::full_style(window) & LWS_TRANSPARENT), ("SysLink", markup, LWS_TRANSPARENT));
        }
        // Where a link is: LM_HITTEST along its first line.
        let spot = |p: &mut Program, link: u32, item: u32| -> u32 {
            for x in 0..400 {
                p.write_bytes(0x4_0000, &[0; 16 + 4280]).unwrap();
                p.write_u32(0x4_0000, x).unwrap();
                p.write_u32(0x4_0004, 3).unwrap();
                if user::send(&ctx, p, link, LM_HITTEST, 0, 0x4_0000) == 1 && p.read_u32(0x4_000C) == Some(item) {
                    return (3 << 16) | x;
                }
            }
            panic!("no link {item}");
        };
        for (link, item, href) in [(elements[0], 0, "one"), (elements[0], 1, ""), (elements[2], 0, "foot")] {
            let at = spot(&mut p, link, item);
            p.seen.clear();
            user::send(&ctx, &mut p, link, 0x0201, 1, at);
            assert_eq!(p.seen, [], "a press alone tells nothing");
            user::send(&ctx, &mut p, link, 0x0202, 0, at);
            assert_eq!(p.seen, [(TDN_HYPERLINK_CLICKED, 0)]);
            assert_eq!(p.hrefs.pop().as_deref(), Some(href));
        }
        // Let go elsewhere: nothing.
        let (first, second) = (spot(&mut p, elements[0], 0), spot(&mut p, elements[0], 1));
        p.seen.clear();
        user::send(&ctx, &mut p, elements[0], 0x0201, 1, first);
        user::send(&ctx, &mut p, elements[0], 0x0202, 0, second);
        assert_eq!(p.seen, []);
    }

    /// #961: a page navigated to with a default radio button has it
    /// chosen, but its callback is not told so (`taskdlg.c` round 959,
    /// run 50496667160, dialog 901: TDN_DIALOG_CONSTRUCTED, TDN_NAVIGATED
    /// and nothing of the radio button, which the dialog returns).
    #[test]
    fn a_page_navigated_to_does_not_tell_of_its_default_radio_button() {
        let (ctx, mut p) = program(8);
        let dialog = open(&ctx, &mut p, guests());
        let radios = vec![(201, units("One")), (202, units("Two")), (203, units("Three"))];
        p.seen.clear();
        navigate(&ctx, &mut p, dialog, Config { radios, default_radio: 203, callback: CALLBACK, data: DATA, ..Config::default() });
        task_proc(&ctx, &mut p, dialog, NAVIGATED, 0, 0);
        assert_eq!(p.seen, [(TDN_DIALOG_CONSTRUCTED, 0), (TDN_NAVIGATED, 0)]);
        assert_eq!(with_task(&ctx, dialog, |t| t.radio), Some(203));
    }

    /// #961: both progress bar flags make a marquee (dialog 903:
    /// PBS_MARQUEE).
    #[test]
    fn both_progress_bar_flags_make_a_marquee() {
        let both = Config { flags: TDF_SHOW_PROGRESS_BAR | TDF_SHOW_MARQUEE_PROGRESS_BAR, ..Config::default() };
        assert_eq!(both.bar(), Some(true));
        assert_eq!(Config { flags: TDF_SHOW_PROGRESS_BAR, ..Config::default() }.bar(), Some(false));
        assert_eq!(Config { flags: TDF_SHOW_MARQUEE_PROGRESS_BAR, ..Config::default() }.bar(), Some(true));
    }

    #[test]
    fn a_task_dialogs_flags_and_messages_are_windows() {
        assert_eq!(styles(&Config::default()), (0x96C0_0284 & !user::WS_VISIBLE, 0x0001_0101));
        assert_eq!(styles(&Config { common: 0x8, ..Config::default() }).0, 0x96C8_0284 & !user::WS_VISIBLE);
        assert_eq!(styles(&Config { flags: TDF_CAN_BE_MINIMIZED, ..Config::default() }).0, 0x96CA_0284 & !user::WS_VISIBLE);
        assert_eq!(styles(&Config { flags: TDF_RTL_LAYOUT, ..Config::default() }).1, 0x0041_0101);

        let (ctx, mut p) = program(4);
        let owner = user::create_window(&ctx, &mut p, user::CreateParams { class: "Static".into(), style: user::WS_POPUP, x: 400, y: 300, width: 500, height: 400, ..user::CreateParams::default() });
        let dialog = open(&ctx, &mut p, Config { owner, flags: TDF_POSITION_RELATIVE_TO_WINDOW | TDF_USE_HICON_MAIN | TDF_USE_HICON_FOOTER, icon: 0x1234, footer: units("The footer"), footer_icon: 0x5678, ..guests() });
        {
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(dialog).unwrap();
            let (l, t, _, _) = user::nc_insets_for(window.style, window.ex_style, false);
            assert_eq!((window.x, window.y), (400 + (500 - window.width) / 2 - l, 300 + (400 - window.height) / 2 - t));
            let task = &shared.gui.ext.get::<TaskDialogs>().0[&dialog];
            assert_eq!(task.icons, (0x1234, 0x5678), "the icons' handles");
            assert_eq!(task.plan.icon.map(|r| r.width()), Some(32));
            assert!(task.plan.footer_icon.is_some());
        }
        p.seen.clear();
        assert_eq!(sent(&ctx, &mut p, dialog, WM_HELP, 0, 0), 0);
        assert_eq!(p.seen, [(TDN_HELP, 0)]);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, 100, 0), 0);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE, 100, 1), 0);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_UPDATE_ICON, 0, 0), 0);
        assert_eq!(with_task(&ctx, dialog, |t| (t.icons.0, t.plan.icon)), Some((0, None)), "the main icon taken away");
        let button = with_task(&ctx, dialog, |t| t.buttons[0].1).unwrap();
        assert!(ctx.shared.borrow().gui.window(button).unwrap().disabled, "still off in the dialog laid out again");
        let height = |ctx: &ApiContext| ctx.shared.borrow().gui.window(dialog).unwrap().height;
        let before = height(&ctx);
        unicode::write_wide(&mut p, 0x2_0000, &units(&"A much longer content than the dialog had before. ".repeat(6)), true);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_ELEMENT_TEXT, 0, 0x2_0000), 0);
        assert!(height(&ctx) > before, "{} > {before}", height(&ctx));
        let grown = height(&ctx);
        unicode::write_wide(&mut p, 0x2_0000, &units("Short"), true);
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_UPDATE_ELEMENT_TEXT, 0, 0x2_0000), 0);
        assert_eq!(height(&ctx), grown, "TDM_UPDATE_ELEMENT_TEXT keeps the layout");
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_ELEMENT_TEXT, 7, 0x2_0000), 0);
        p.seen.clear();
        assert_eq!(sent(&ctx, &mut p, dialog, TDM_CLICK_BUTTON, 100, 0), 0);
        assert_eq!(p.seen, [(TDN_BUTTON_CLICKED, 100)]);
        assert_eq!(result(&ctx, dialog), Some(100));
        finish(&ctx, &mut p, dialog);
    }

    /// #906: TaskDialogIndirect leaves *pnRadioButton as it was when no
    /// radio button is chosen (`taskdlg.c`, run 50482663237: 77 stays
    /// with no radio buttons and with TDF_NO_DEFAULT_RADIO_BUTTON).
    #[test]
    fn no_radio_button_chosen_is_not_written() {
        let (ctx, mut p) = program(8);
        const AT: u32 = 0x2_0000;
        p.write_bytes(AT, &[0; 160]).unwrap();
        p.write_u32(AT, 160).unwrap();
        for va in [0x5_0000, 0x5_0004, 0x5_0008] {
            p.write_u32(va, 77).unwrap();
        }
        assert_eq!(dispatch(&ctx, &mut p, "TaskDialogIndirect", &[AT, 0x5_0000, 0x5_0004, 0x5_0008]).unwrap().value, S_OK);
        assert_eq!((p.memory.read_u32(0x5_0000), p.memory.read_u32(0x5_0004), p.memory.read_u32(0x5_0008)), (Some(1), Some(77), Some(0)));
    }

    /// #887: where nobody can press a button, a task dialog is answered
    /// with its default button, its default radio button and its
    /// verification flag; TaskDialog writes the button.
    #[test]
    fn a_headless_task_dialog_is_answered_with_its_defaults() {
        let (ctx, mut p) = program(4);
        assert_eq!(run(&ctx, &mut p, Config { flags: TDF_VERIFICATION_FLAG_CHECKED, callback: 0, ..guests() }), (101, 201, true));
        let outcome = dispatch(&ctx, &mut p, "TaskDialog", &[0, 0, 0, 0, 0, 0x6, 0xFFFF, 0x2_0000]).unwrap();
        assert_eq!(outcome.value, S_OK);
        assert_eq!(p.memory.read_u32(0x2_0000), Some(6), "Yes, the first of Yes and No");
    }
}
