//! The task dialog (#887): comctl32 version 6's TaskDialog and
//! TaskDialogIndirect.
//!
//! A dialog of OTW's own controls whose procedure is Rust
//! (`OTW_TaskDialogProc`): an icon, the main instruction in a larger
//! font, the content, the expanded information (always shown), radio
//! buttons, a row of buttons (the program's own, then the common ones)
//! with the verification check box at its left, and a footer. What it
//! returns and what it tells its callback are Windows' (LABELS6 guest,
//! `scripts/guests/labels.c`, oracle run 50394543470 and the one after
//! it):
//!
//! - no button named: OK; closing the dialog (its title bar, Escape) is
//!   IDCANCEL with a Cancel button or TDF_ALLOW_DIALOG_CANCELLATION and
//!   nothing without;
//! - TDM_CLICK_BUTTON ends the dialog with the id it is given, a button's
//!   or not, unless the callback answers TDN_BUTTON_CLICKED with S_FALSE;
//! - the callback hears TDN_DIALOG_CONSTRUCTED, TDN_CREATED, the default
//!   radio button's TDN_RADIO_BUTTON_CLICKED, then what happens
//!   (TDM_CLICK_RADIO_BUTTON's radio button twice), and TDN_DESTROYED
//!   last;
//! - a wrong cbSize or no configuration is E_INVALIDARG, the button 0.
//!
//! Not here (a follow-up): the expander's button, the progress bar,
//! hyperlinks that can be clicked, TDN_TIMER, command links' look,
//! TDM_NAVIGATE_PAGE.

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
const TDF_ALLOW_DIALOG_CANCELLATION: u32 = 0x8;
const TDF_VERIFICATION_FLAG_CHECKED: u32 = 0x100;
const TDF_NO_DEFAULT_RADIO_BUTTON: u32 = 0x4000;

const TDCBF_CANCEL_BUTTON: u32 = 0x8;

pub const TDN_CREATED: u32 = 0;
pub const TDN_BUTTON_CLICKED: u32 = 2;
pub const TDN_DESTROYED: u32 = 5;
pub const TDN_RADIO_BUTTON_CLICKED: u32 = 6;
pub const TDN_DIALOG_CONSTRUCTED: u32 = 7;
pub const TDN_VERIFICATION_CLICKED: u32 = 8;

pub const TDM_CLICK_BUTTON: u32 = 0x466;
pub const TDM_SET_ELEMENT_TEXT: u32 = 0x46C;
pub const TDM_CLICK_RADIO_BUTTON: u32 = 0x46E;
pub const TDM_ENABLE_BUTTON: u32 = 0x46F;
pub const TDM_ENABLE_RADIO_BUTTON: u32 = 0x470;
pub const TDM_CLICK_VERIFICATION: u32 = 0x471;
pub const TDM_UPDATE_ELEMENT_TEXT: u32 = 0x472;

const WS_GROUP: u32 = 0x0002_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WM_CLOSE: u32 = 0x0010;
const WM_COMMAND: u32 = 0x0111;
const IDOK: u32 = 1;
const IDCANCEL: u32 = 2;

/// The radio buttons' and the verification box's control ids (a button's
/// is its own id).
const RADIO_FIRST: u32 = 0x7000;
const VERIFICATION: u32 = 0x7FF0;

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
    pub footer: Vec<u16>,
    pub callback: u64,
    pub data: u64,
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

/// An open task dialog.
#[derive(Clone, Debug, Default)]
pub struct Task {
    pub config: Config,
    /// (id, window) of its buttons and radio buttons.
    pub buttons: Vec<(u32, u32)>,
    pub radios: Vec<(u32, u32)>,
    pub verification: u32,
    /// TDE_*'s windows: content, expanded information, footer, main
    /// instruction.
    pub elements: [u32; 4],
    pub radio: u32,
    pub verified: bool,
    /// The main instruction's font, freed with the dialog.
    font: u32,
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
                for (va, value) in [(args[1], button), (args[2], radio), (args[3], u32::from(verified))] {
                    if va != 0 {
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
    let (_expanded_control, _collapsed_control, _footer_icon) = (next(memory, true), next(memory, true), next(memory, true));
    let footer = next(memory, true);
    let callback = next(memory, true);
    let data = next(memory, true);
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
    let mut config = Config {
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
        footer: text(ctx, memory, instance, footer),
        callback,
        data,
    };
    if flags & TDF_ENABLE_HYPERLINKS != 0 {
        for element in [&mut config.content, &mut config.expanded, &mut config.footer] {
            *element = without_links(element);
        }
    }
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
    let Some((callback, data)) = with_task(ctx, hwnd, |t| (t.config.callback, t.config.data)) else { return S_OK };
    if callback == 0 {
        return S_OK;
    }
    memory.call_guest_at(callback, &[u64::from(hwnd), u64::from(code), u64::from(wparam), 0, data]).unwrap_or(0) as u32
}

/// Where a task dialog's parts go in its client area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub client: (i32, i32),
    pub icon: Option<Rect>,
    pub main: Option<Rect>,
    pub content: Option<Rect>,
    pub expanded: Option<Rect>,
    pub radios: Vec<Rect>,
    pub verification: Option<Rect>,
    pub buttons: Vec<Rect>,
    pub footer: Option<Rect>,
}

const MARGIN: i32 = 10;
const BUTTON_HEIGHT: i32 = 23;
const BUTTON_GAP: i32 = 8;
/// A button is no narrower (Windows' OK alone is 68 wide), and its label
/// has this much round it.
const BUTTON_WIDTH: i32 = 68;
const BUTTON_PADDING: i32 = 26;
const RADIO_HEIGHT: i32 = 17;
/// The client area is this wide (Windows' is 350 at 96 dpi) unless the
/// buttons need more.
const CLIENT_WIDTH: i32 = 350;

/// Lay a dialog out: `measure(text, main instruction's font, room)` is a
/// text's size wrapped into `room` pixels.
pub fn layout(config: &Config, has_icon: bool, measure: &dyn Fn(&[u16], bool, i32) -> (i32, i32)) -> Layout {
    let single = |text: &[u16]| measure(text, false, i32::MAX).0;
    let widths: Vec<i32> = config.all_buttons().iter().map(|(_, label)| (single(label) + BUTTON_PADDING).max(BUTTON_WIDTH)).collect();
    let row: i32 = widths.iter().sum::<i32>() + BUTTON_GAP * (widths.len() as i32 - 1);
    let check = if config.verification.is_empty() { 0 } else { single(&config.verification) + 20 };
    let client_w = CLIENT_WIDTH.max(2 * MARGIN + row + if check > 0 { check + BUTTON_GAP } else { 0 });
    let left = if has_icon { MARGIN + 32 + MARGIN } else { MARGIN };
    let room = client_w - left - MARGIN;
    let mut out = Layout { icon: has_icon.then(|| Rect::sized(MARGIN, MARGIN, 32, 32)), ..Layout::default() };
    let mut y = MARGIN;
    let block = |text: &[u16], big: bool, y: &mut i32, after: i32| -> Option<Rect> {
        if text.is_empty() {
            return None;
        }
        let (_, height) = measure(text, big, room);
        let rect = Rect::sized(left, *y, room, height);
        *y += height + after;
        Some(rect)
    };
    out.main = block(&config.main, true, &mut y, 8);
    out.content = block(&config.content, false, &mut y, 8);
    out.expanded = block(&config.expanded, false, &mut y, 8);
    for _ in &config.radios {
        out.radios.push(Rect::sized(left, y, room, RADIO_HEIGHT));
        y += RADIO_HEIGHT + 4;
    }
    if has_icon {
        y = y.max(MARGIN + 32 + 8);
    }
    y += 6;
    if check > 0 {
        out.verification = Some(Rect::sized(MARGIN, y + (BUTTON_HEIGHT - RADIO_HEIGHT) / 2, check, RADIO_HEIGHT));
    }
    let mut x = client_w - MARGIN - row;
    for width in widths {
        out.buttons.push(Rect::sized(x, y, width, BUTTON_HEIGHT));
        x += width + BUTTON_GAP;
    }
    y += BUTTON_HEIGHT + MARGIN;
    if !config.footer.is_empty() {
        let (_, height) = measure(&config.footer, false, client_w - 2 * MARGIN);
        out.footer = Some(Rect::sized(MARGIN, y, client_w - 2 * MARGIN, height));
        y += height + MARGIN;
    }
    out.client = (client_w, y);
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

/// Make the dialog's windows (not shown yet) and tell its callback it is
/// there; its window, 0 if it could not be made.
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, config: Config) -> u32 {
    let shell = controls::shell_dialog_font(ctx);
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
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(crate::win32::gdi::DcTarget::Memory);
    let measure = |text: &[u16], main: bool, room: i32| -> (i32, i32) {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = if main { big } else { shell };
        }
        let extent = |units: &[u16]| controls::label_extent(ctx, hdc, units);
        let wrapped = controls::wrap_text(|units| extent(units).0, text, room);
        let lines: Vec<&[u16]> = wrapped.split(|&u| u == u16::from(b'\n')).collect();
        (lines.iter().map(|l| extent(l).0).max().unwrap_or(0), extent(&[u16::from(b'X')]).1.max(1) * lines.len() as i32)
    };
    let icon = if config.flags & TDF_USE_HICON_MAIN != 0 {
        config.icon
    } else if let Some(id) = stock_icon(config.icon) {
        user::load_icon(ctx, memory, 0, id)
    } else if config.icon != 0 && config.instance != 0 {
        user::load_icon(ctx, memory, config.instance, config.icon)
    } else {
        0
    };
    let plan = layout(&config, icon != 0, &measure);
    // Each text wrapped as it was measured (a static breaks lines at
    // line feeds).
    let wrap = |text: &[u16], main: bool, rect: Option<Rect>| -> Vec<u16> {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = if main { big } else { shell };
        }
        controls::wrap_text(|units| controls::label_extent(ctx, hdc, units).0, text, rect.map_or(i32::MAX, |r| r.width()))
    };
    let texts = [wrap(&config.content, false, plan.content), wrap(&config.expanded, false, plan.expanded), wrap(&config.footer, false, plan.footer), wrap(&config.main, true, plan.main)];
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);

    let style = user::WS_POPUP | user::WS_CAPTION | user::WS_DLGFRAME | if config.cancellable() { user::WS_SYSMENU } else { 0 };
    let ex_style = user::WS_EX_DLGMODALFRAME | 0x0001_0000;
    let (l, t, r, b) = user::nc_insets_for(style, ex_style, false);
    let (w, h) = (plan.client.0 + l + r, plan.client.1 + t + b);
    let (owner_top, area) = {
        let shared = ctx.shared.borrow();
        let (sw, sh) = shared.gui.screen;
        let top = if config.owner != 0 { shared.gui.top_level_for(config.owner).unwrap_or(config.owner) } else { 0 };
        let on = if top != 0 { top } else { shared.gui.active_hwnd };
        (top, if on != 0 { user::window_screen_rect(&shared.gui, on) } else { Rect::new(0, 0, sw, sh) })
    };
    let (sw, sh) = ctx.shared.borrow().gui.screen;
    let title = if config.title.is_empty() {
        let path = ctx.shared.borrow().program_path.clone();
        let name = path.rsplit(|&c| c == b'\\').next().unwrap_or(&path).to_vec();
        unicode::ansi_to_wide(&name)
    } else {
        config.title.clone()
    };
    let named = |units: &[u16]| (unicode::ansi_per_unit(units), Some(units.to_vec()));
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
            x: (area.left + (area.width() - w) / 2).clamp(0, (sw - w).max(0)),
            y: (area.top + (area.height() - h) / 2).clamp(0, (sh - h).max(0)),
            width: w,
            height: h,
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
    let child = |memory: &mut dyn GuestMemory, class: &str, label: &[u16], style: u32, rect: Rect, id: u32| -> u32 {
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
    if let Some(rect) = plan.icon {
        let control = child(memory, "Static", &[], 0x3, rect, 20); // SS_ICON
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
            window.control.check = icon;
        }
    }
    // SS_NOPREFIX: the texts are shown as they are.
    let mut elements = [0u32; 4];
    for (index, rect) in [plan.content, plan.expanded, plan.footer, plan.main].into_iter().enumerate() {
        if let Some(rect) = rect {
            elements[index] = child(memory, "Static", &texts[index], 0x80, rect, 0xFFFF);
        }
    }
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(elements[3]) {
        window.font = big;
    }
    let first_radio = config.first_radio();
    let mut radios = Vec::new();
    for (index, ((id, label), rect)) in config.radios.iter().zip(&plan.radios).enumerate() {
        // BS_AUTORADIOBUTTON, the first of its group.
        let control = child(memory, "Button", label, 0x9 | WS_TABSTOP | if index == 0 { WS_GROUP } else { 0 }, *rect, RADIO_FIRST + index as u32);
        radios.push((*id, control));
    }
    let default = config.default_button();
    let mut buttons = Vec::new();
    for (index, ((id, label), rect)) in config.all_buttons().iter().zip(&plan.buttons).enumerate() {
        // BS_DEFPUSHBUTTON for the default one.
        let control = child(memory, "Button", label, WS_TABSTOP | u32::from(*id == default) | if index == 0 { WS_GROUP } else { 0 }, *rect, *id);
        buttons.push((*id, control));
    }
    // BS_AUTOCHECKBOX.
    let verification = plan.verification.map_or(0, |rect| child(memory, "Button", &config.verification, 0x3 | WS_TABSTOP, rect, VERIFICATION));
    let verified = config.flags & TDF_VERIFICATION_FLAG_CHECKED != 0;
    let task = Task { config, buttons, radios, verification, elements, radio: 0, verified, font: big };
    ctx.shared.borrow_mut().gui.ext.get_mut::<TaskDialogs>().0.insert(dialog, task);
    set_check(ctx, verification, verified);
    controls::use_shell_font(ctx, dialog);
    tell(ctx, memory, dialog, TDN_DIALOG_CONSTRUCTED, 0);
    tell(ctx, memory, dialog, TDN_CREATED, 0);
    if first_radio != 0 {
        choose_radio(ctx, dialog, first_radio);
        tell(ctx, memory, dialog, TDN_RADIO_BUTTON_CLICKED, first_radio);
    }
    dialog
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

/// The task dialog's dialog procedure.
pub fn task_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let Some(task) = with_task(ctx, hwnd, |t| t.clone()) else { return 0 };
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
            } else if task.buttons.iter().any(|b| b.0 == id) || id == IDCANCEL && task.config.cancellable() {
                click(ctx, memory, hwnd, id);
            }
            1
        }
        // Its title bar's close (Escape is IDCANCEL's WM_COMMAND).
        WM_CLOSE => {
            if task.config.cancellable() {
                click(ctx, memory, hwnd, IDCANCEL);
            }
            1
        }
        TDM_CLICK_BUTTON => {
            click(ctx, memory, hwnd, wparam);
            1
        }
        // (Windows tells of it twice.)
        TDM_CLICK_RADIO_BUTTON => {
            if choose_radio(ctx, hwnd, wparam) {
                tell(ctx, memory, hwnd, TDN_RADIO_BUTTON_CLICKED, wparam);
                tell(ctx, memory, hwnd, TDN_RADIO_BUTTON_CLICKED, wparam);
            }
            1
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
            1
        }
        TDM_ENABLE_BUTTON | TDM_ENABLE_RADIO_BUTTON => {
            let list = if msg == TDM_ENABLE_BUTTON { &task.buttons } else { &task.radios };
            if let Some(&(_, control)) = list.iter().find(|b| b.0 == wparam) {
                let mut shared = ctx.shared.borrow_mut();
                if let Some(window) = shared.gui.window_mut(control) {
                    window.disabled = lparam == 0;
                }
                user::invalidate(&mut shared.gui, control, None, true, false);
            }
            1
        }
        // (TDE_CONTENT, TDE_EXPANDED_INFORMATION, TDE_FOOTER,
        // TDE_MAIN_INSTRUCTION; the text in the room the element has.)
        TDM_SET_ELEMENT_TEXT | TDM_UPDATE_ELEMENT_TEXT => {
            let control = task.elements.get(wparam as usize).copied().unwrap_or(0);
            let units = text(ctx, memory, task.config.instance, u64::from(lparam));
            let mut shared = ctx.shared.borrow_mut();
            if let Some(window) = shared.gui.window_mut(control) {
                window.title = String::from_utf16_lossy(&units);
            }
            user::invalidate(&mut shared.gui, control, None, true, false);
            1
        }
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
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            assert_eq!(func, CALLBACK);
            assert_eq!(args.len(), 5, "callback(hwnd, code, wParam, lParam, data)");
            assert_eq!(args[4], DATA, "lpCallbackData whole");
            self.seen.push((args[1] as u32, args[2] as u32));
            if args[1] as u32 == TDN_BUTTON_CLICKED && self.refuse > 0 {
                self.refuse -= 1;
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
        (ctx, Program { memory: Sparse::new(ptr_size), seen: Vec::new(), refuse: 0 })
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
                (0, true),
                (0, true),
                (0, true),
                (strings[4], true),
                (CALLBACK, true),
                (DATA, true),
                (0, false),
            ];
            for (value, pointer) in fields {
                put(&mut p, value, pointer);
            }
            assert_eq!(at - AT, config_size(ptr), "{ptr}: packed");
            let config = read_config(&ctx, &mut p, AT).expect("read");
            assert_eq!((config.owner, config.instance, config.flags, config.common, config.icon), (0x100, 0x40_0000, 0x101, 0x9, 0xFFFF));
            assert_eq!((config.title, config.main, config.verification, config.footer), (units("Title"), units("Main"), units("Verify"), units("Footer")));
            assert_eq!(config.content, units("See here."), "TDF_ENABLE_HYPERLINKS: a link's text plain");
            assert_eq!(config.buttons, [(100, units("First")), (101, units("Second"))]);
            assert_eq!((config.default_button, config.default_radio), (101, 200));
            assert_eq!(config.radios, [(200, units("Radio"))]);
            assert_eq!(config.callback, CALLBACK);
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

    /// #887: the dialog's parts: the main instruction above the content,
    /// both right of the icon; the radio buttons under them; the buttons
    /// in a row at the right, each as wide as its label needs and no
    /// narrower than 68, the verification box at the row's left; the
    /// footer below; the client area 350 wide unless the buttons need
    /// more.
    #[test]
    fn a_task_dialog_lays_its_parts_out() {
        // Every character 6 wide, a line 13 high (16 in the main
        // instruction's font), wrapped at `room`.
        let measure = |text: &[u16], main: bool, room: i32| -> (i32, i32) {
            let width = text.len() as i32 * 6;
            let lines = if room == i32::MAX { 1 } else { (width + room - 1) / room.max(1) };
            (width.min(room), lines.max(1) * if main { 16 } else { 13 })
        };
        let plan = layout(&guests(), true, &measure);
        assert_eq!(plan.client.0, CLIENT_WIDTH);
        assert_eq!(plan.icon, Some(Rect::sized(10, 10, 32, 32)));
        let (main, content) = (plan.main.unwrap(), plan.content.unwrap());
        assert_eq!((main.left, main.top, main.right, main.height()), (52, 10, 340, 16));
        assert_eq!((content.left, content.top, content.height()), (52, main.bottom + 8, 13));
        assert_eq!(plan.radios.len(), 2);
        assert_eq!((plan.radios[0].top, plan.radios[1].top), (content.bottom + 8, content.bottom + 8 + RADIO_HEIGHT + 4));
        // "The first" 54 and 26: 80; "The second" 60 and 26: 86.
        let widths: Vec<i32> = plan.buttons.iter().map(|b| b.width()).collect();
        assert_eq!(widths, [80, 86]);
        assert_eq!(plan.buttons[1].right, plan.client.0 - MARGIN);
        assert_eq!(plan.buttons[1].left - plan.buttons[0].right, BUTTON_GAP);
        assert!(plan.buttons[0].top >= plan.radios[1].bottom && plan.buttons[0].height() == BUTTON_HEIGHT);
        let check = plan.verification.unwrap();
        assert_eq!((check.left, check.width()), (MARGIN, "Do not ask again".len() as i32 * 6 + 20));
        assert!(check.right < plan.buttons[0].left);
        assert_eq!(plan.client.1, plan.buttons[0].bottom + MARGIN);
        assert_eq!(plan.footer, None);
        // A short label: 68; a footer under the buttons; no icon: the
        // texts at the margin, long content on more lines.
        let plain = Config { content: units(&"word ".repeat(40)), footer: units("Footer"), ..Config::default() };
        let plan = layout(&plain, false, &measure);
        assert_eq!(plan.buttons.iter().map(|b| b.width()).collect::<Vec<_>>(), [BUTTON_WIDTH]);
        let content = plan.content.unwrap();
        assert_eq!((content.left, content.width()), (MARGIN, CLIENT_WIDTH - 2 * MARGIN));
        assert_eq!(content.height(), 13 * ((200 * 6 + 329) / 330));
        let footer = plan.footer.unwrap();
        assert_eq!(footer.top, plan.buttons[0].bottom + MARGIN);
        assert_eq!(plan.client.1, footer.bottom + MARGIN);
        // Many buttons widen the dialog.
        let many = Config { common: 0x3F, buttons: vec![(100, units("A long label of its own"))], ..Config::default() };
        let plan = layout(&many, false, &measure);
        assert!(plan.client.0 > CLIENT_WIDTH);
        assert_eq!(plan.buttons[0].left, MARGIN);
        assert_eq!(plan.buttons.last().unwrap().right, plan.client.0 - MARGIN);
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
