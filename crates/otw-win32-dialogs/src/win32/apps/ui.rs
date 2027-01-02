//! What OTW's own programs (Notepad, Calculator) share: calling Windows'
//! functions as a program does, text in the process's memory, their small
//! dialogs, and the questions they ask the user.
//!
//! The questions go through [`ask`]: in a unit test the test answers them
//! (a script of answers, and a record of what was asked), so every
//! outcome of "Save changes?" and of the file dialogs is tested without a
//! person.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::user::{self, CreateParams};
use crate::win32::{controls, ApiContext, GuestMemory};

pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_TABSTOP: u32 = 0x0001_0000;
pub const WS_GROUP: u32 = 0x0002_0000;
pub const WS_EX_CLIENTEDGE: u32 = 0x200;

/// Call `function` of `dll` as a program does.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, function: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(function.into()), args, 0).map(|o| o.value).unwrap_or(0)
}

pub fn user32(ctx: &ApiContext, memory: &mut dyn GuestMemory, function: &str, args: &[u32]) -> u32 {
    call(ctx, memory, "USER32.dll", function, args)
}

pub fn gdi32(ctx: &ApiContext, memory: &mut dyn GuestMemory, function: &str, args: &[u32]) -> u32 {
    call(ctx, memory, "GDI32.dll", function, args)
}

/// `text` as UTF-16 with its terminator in the process's memory: free it
/// with [`user::free_scratch`].
pub fn wide(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let va = user::scratch(ctx, bytes.len() as u32);
    let _ = memory.write_bytes(va, &bytes);
    va
}

/// Call `function` with `text` (UTF-16) at `at` of its arguments.
pub fn call_with_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, function: &str, args: &[u32], at: usize, text: &str) -> u32 {
    let va = wide(ctx, memory, text);
    let mut args = args.to_vec();
    args[at] = va;
    let value = call(ctx, memory, dll, function, &args);
    user::free_scratch(ctx, va);
    value
}

/// A RECT in the process's memory: free it with [`user::free_scratch`].
pub fn rect(ctx: &ApiContext, memory: &mut dyn GuestMemory, (left, top, right, bottom): (i32, i32, i32, i32)) -> u32 {
    let va = user::scratch(ctx, 16);
    for (i, v) in [left, top, right, bottom].iter().enumerate() {
        let _ = memory.write_u32(va + 4 * i as u32, *v as u32);
    }
    va
}

/// Fill a rectangle of `hdc` with `colour` (a COLORREF).
pub fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, at: (i32, i32, i32, i32), colour: u32) {
    let brush = gdi32(ctx, memory, "CreateSolidBrush", &[colour]);
    let va = rect(ctx, memory, at);
    user32(ctx, memory, "FillRect", &[hdc, va, brush]);
    user::free_scratch(ctx, va);
    gdi32(ctx, memory, "DeleteObject", &[brush]);
}

/// Draw `text` in a rectangle of `hdc` (DrawTextW's `format`), in the
/// font and colours the DC has.
pub fn draw_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, text: &str, at: (i32, i32, i32, i32), format: u32) {
    let va = rect(ctx, memory, at);
    call_with_text(ctx, memory, "USER32.dll", "DrawTextW", &[hdc, 0, u32::MAX, va, format], 1, text);
    user::free_scratch(ctx, va);
}

/// A font: `face` at `height` pixels (a character's), of `weight`.
pub fn font(ctx: &ApiContext, memory: &mut dyn GuestMemory, face: &str, height: i32, weight: u32) -> u32 {
    font_styled(ctx, memory, face, height, weight, false)
}

/// [`font`], italic or not.
pub fn font_styled(ctx: &ApiContext, memory: &mut dyn GuestMemory, face: &str, height: i32, weight: u32, italic: bool) -> u32 {
    call_with_text(ctx, memory, "GDI32.dll", "CreateFontW", &[(-height) as u32, 0, 0, 0, weight, u32::from(italic), 0, 0, 1, 0, 0, 0, 0, 0], 13, face)
}

/// A window's title.
pub fn set_title(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, title: &str) {
    call_with_text(ctx, memory, "USER32.dll", "SetWindowTextW", &[hwnd, 0], 1, title);
}

/// An item of a menu: `MF_*` flags, its command (or its submenu) and its
/// text.
pub fn menu_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, menu: u32, flags: u32, id: u32, text: &str) {
    call_with_text(ctx, memory, "USER32.dll", "AppendMenuW", &[menu, flags, id, 0], 3, text);
}

pub const MF_GRAYED: u32 = 0x1;
pub const MF_CHECKED: u32 = 0x8;
pub const MF_POPUP: u32 = 0x10;
pub const MF_SEPARATOR: u32 = 0x800;

/// A menu bar from `menus`: each a title and its items (id 0: a
/// separator). The bar's handle.
pub fn menu_bar(ctx: &ApiContext, memory: &mut dyn GuestMemory, menus: &[(&str, &[(u32, &str)])]) -> u32 {
    let bar = user32(ctx, memory, "CreateMenu", &[]);
    for (title, items) in menus {
        let popup = user32(ctx, memory, "CreatePopupMenu", &[]);
        for &(id, text) in items.iter() {
            if id == 0 {
                user32(ctx, memory, "AppendMenuW", &[popup, MF_SEPARATOR, 0, 0]);
            } else {
                menu_item(ctx, memory, popup, 0, id, text);
            }
        }
        menu_item(ctx, memory, bar, MF_POPUP, popup, title);
    }
    bar
}

/// Tick or untick, and enable or grey, a menu's command.
pub fn menu_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, menu: u32, id: u32, checked: bool, enabled: bool) {
    user32(ctx, memory, "CheckMenuItem", &[menu, id, if checked { MF_CHECKED } else { 0 }]);
    user32(ctx, memory, "EnableMenuItem", &[menu, id, if enabled { 0 } else { MF_GRAYED }]);
}

/// Register a window class of OTW's own programs: `proc` is one of
/// `BUILTIN_PROCS`. Once a process.
pub fn register_class(ctx: &ApiContext, name: &str, proc: &str, background: u32) {
    let wndproc = ctx.builtin_proc(proc);
    user::ensure_builtin_classes(ctx);
    let mut shared = ctx.shared.borrow_mut();
    if shared.gui.classes.iter().any(|class| class.name.eq_ignore_ascii_case(name)) {
        return;
    }
    let atom = 0xC000 + shared.gui.classes.len() as u32;
    // CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS.
    shared.gui.classes.push(crate::win32::GuestClass { name: name.into(), wndproc, style: 0x000B, atom, background, ..Default::default() });
}

/// A window's title or a control's text: its ANSI form and the UTF-16
/// whole.
pub fn titled(text: &str) -> (Vec<u8>, Option<Vec<u16>>) {
    let units: Vec<u16> = text.encode_utf16().collect();
    (crate::win32::unicode::ansi_per_unit(&units), Some(units))
}

/// A child control of `parent`.
pub fn child(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, class: &str, text: &str, style: u32, (x, y, width, height): (i32, i32, i32, i32), id: u32) -> u32 {
    let (title, title_wide) = titled(text);
    user::create_window(
        ctx,
        memory,
        CreateParams {
            ex_style: if class == "Edit" { WS_EX_CLIENTEDGE } else { 0 },
            class: class.into(),
            title,
            title_wide,
            style: WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            width,
            height,
            parent,
            menu: id,
            wide: true,
            ..CreateParams::default()
        },
    )
}

/// An Edit control's text.
pub fn edit_text(ctx: &ApiContext, edit: u32) -> Vec<u16> {
    ctx.shared.borrow().gui.window(edit).map(controls::edit_units).unwrap_or_default()
}

// ── The small dialogs ────────────────────────────────────────────────────

/// A field of a [`form`]: its label and what it holds as the form opens.
pub struct Field<'a> {
    pub label: &'a str,
    pub text: &'a str,
}

/// A small dialog of OTW's own programs over `owner`: `fields` (a label
/// and an edit each) and a column of `buttons` (their ids; 2 cancels, the
/// first is the default). It stays up until a button is pressed: the
/// button's id and the fields' texts (None: cancelled or closed).
pub fn form(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, caption: &str, fields: &[Field<'_>], buttons: &[(u32, &str)]) -> Option<(u32, Vec<String>)> {
    if !user::interactive(ctx, memory) {
        return None;
    }
    let place = form_layout(fields.len(), buttons.len());
    let style = user::WS_POPUP | user::WS_CAPTION | user::WS_SYSMENU | user::WS_DLGFRAME;
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, user::WS_EX_DLGMODALFRAME, false);
    let (width, height) = (place.client.0 + l + r, place.client.1 + t + b);
    let over = user::window_screen_rect(&ctx.shared.borrow().gui, owner);
    let (title, title_wide) = titled(caption);
    let dialog = user::create_window(
        ctx,
        memory,
        CreateParams {
            ex_style: user::WS_EX_DLGMODALFRAME,
            class: "#32770".into(),
            title,
            title_wide,
            style,
            x: over.left + ((over.right - over.left - width) / 2).max(0),
            y: over.top + ((over.bottom - over.top - height) / 3).max(0),
            width,
            height,
            parent: owner,
            wide: true,
            ..CreateParams::default()
        },
    );
    if dialog == 0 {
        return None;
    }
    let extra = if ctx.shared.borrow().x64 { 48 } else { 12 };
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
        window.extra.resize(extra, 0);
        // (Any button ends it with its id, as a message box's.)
        window.props.push(("otw_msgbox".into(), 1));
    }
    let mut edits = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        child(ctx, memory, dialog, "Static", field.label, WS_GROUP, place.labels[index], 100 + index as u32);
        let edit = child(ctx, memory, dialog, "Edit", "", WS_TABSTOP | 0x80, place.edits[index], 200 + index as u32);
        controls::edit_set_text(ctx, edit, field.text.encode_utf16().collect());
        edits.push(edit);
    }
    for (index, &(id, text)) in buttons.iter().enumerate() {
        child(ctx, memory, dialog, "Button", text, WS_TABSTOP | u32::from(index == 0), place.buttons[index], id);
    }
    controls::use_shell_font(ctx, dialog);
    let modal_owner = user::ModalOwner::disable(ctx, memory, owner);
    user::show_window(ctx, memory, dialog, 5);
    if let Some(&first) = edits.first() {
        user::set_focus(ctx, memory, first);
        user::send(ctx, memory, first, 0x00B1, 0, u32::MAX);
    }
    let result = controls::run_modal_keep_with(ctx, memory, dialog, modal_owner);
    let texts = edits.iter().map(|&edit| String::from_utf16_lossy(&edit_text(ctx, edit))).collect();
    user::destroy_window(ctx, memory, dialog);
    if owner != 0 && user::is_window(ctx, owner) {
        user::activate(ctx, memory, owner, 1);
    }
    (result != 2 && result != 0).then_some((result, texts))
}

/// Where a [`form`]'s controls are in its client area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormLayout {
    pub client: (i32, i32),
    pub labels: Vec<(i32, i32, i32, i32)>,
    pub edits: Vec<(i32, i32, i32, i32)>,
    pub buttons: Vec<(i32, i32, i32, i32)>,
}

/// A form of `fields` rows on the left and `buttons` in a column on the
/// right.
pub fn form_layout(fields: usize, buttons: usize) -> FormLayout {
    const MARGIN: i32 = 12;
    const LABEL: i32 = 90;
    const EDIT: i32 = 220;
    const ROW: i32 = 30;
    const BUTTON: (i32, i32) = (96, 24);
    let buttons_x = MARGIN + LABEL + EDIT + MARGIN;
    let rows = fields.max(buttons) as i32;
    FormLayout {
        client: (buttons_x + BUTTON.0 + MARGIN, MARGIN + rows * ROW + MARGIN - (ROW - BUTTON.1)),
        labels: (0..fields as i32).map(|row| (MARGIN, MARGIN + row * ROW + 4, LABEL, 18)).collect(),
        edits: (0..fields as i32).map(|row| (MARGIN + LABEL, MARGIN + row * ROW, EDIT, 22)).collect(),
        buttons: (0..buttons as i32).map(|row| (buttons_x, MARGIN + row * ROW, BUTTON.0, BUTTON.1)).collect(),
    }
}

// ── Asking the user ──────────────────────────────────────────────────────

/// What a program asks the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A message box (`MB_*` kind): the button pressed (IDOK 1, IDCANCEL
    /// 2, IDYES 6, IDNO 7).
    Box { caption: String, text: String, kind: u32 },
    /// The Open dialog.
    Open { filter: Vec<(String, String)> },
    /// The Save As dialog, offering `name`.
    Save { name: String, filter: Vec<(String, String)> },
    /// A [`form`].
    Form { caption: String, fields: Vec<(String, String)>, buttons: Vec<(u32, String)> },
    /// The Font dialog (#2466), come up with this font: its face, a
    /// character's height in pixels, its weight, italic or not.
    Font { face: String, height: i32, weight: u32, italic: bool },
}

/// The user's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Button(u32),
    /// A file chosen and the file type's number (from 1); None: cancelled.
    File(Option<(String, u32)>),
    /// A form's button and its fields; None: cancelled.
    Form(Option<(u32, Vec<String>)>),
    /// A font as [`Ask::Font`] names one; None: cancelled.
    Font(Option<(String, i32, u32, bool)>),
}

#[cfg(test)]
std::thread_local! {
    /// A test's answers to the questions to come, and the questions asked.
    pub static SCRIPT: core::cell::RefCell<(std::collections::VecDeque<Answer>, Vec<Ask>)> = const { core::cell::RefCell::new((std::collections::VecDeque::new(), Vec::new())) };
}

/// A test's answer to `ask` (it must have one ready).
#[cfg(test)]
fn scripted(ask: &Ask) -> Option<Answer> {
    Some(SCRIPT.with(|script| {
        let mut script = script.borrow_mut();
        script.1.push(ask.clone());
        script.0.pop_front().unwrap_or_else(|| panic!("a question the test has no answer for: {ask:?}"))
    }))
}

#[cfg(not(test))]
fn scripted(_ask: &Ask) -> Option<Answer> {
    None
}

const OFN_OVERWRITEPROMPT: u32 = 0x2;
const OFN_HIDEREADONLY: u32 = 0x4;
const OFN_PATHMUSTEXIST: u32 = 0x800;
const OFN_FILEMUSTEXIST: u32 = 0x1000;
const OFN_EXPLORER: u32 = 0x8_0000;

/// The Font dialog's request for [`Ask::Font`]: the screen fonts but the
/// `@` ones, come up with the font given, a face that is listed
/// (CF_SCREENFONTS, CF_INITTOLOGFONTSTRUCT, CF_FORCEFONTEXIST,
/// CF_NOVERTFONTS).
pub fn font_request(owner: u32, face: String, height: i32, weight: u32, italic: bool) -> crate::win32::fontdlg::Request {
    let font = crate::win32::fontdlg::Font { height: -height, weight: weight as i32, italic: u8::from(italic), face, ..Default::default() };
    crate::win32::fontdlg::Request { owner, wide: true, flags: 0x0101_0041, font: Some(font), ..Default::default() }
}

/// What the Font dialog chose as [`Answer::Font`] has it; None when it
/// was cancelled or names no face.
pub fn font_choice(choice: Option<crate::win32::fontdlg::Choice>) -> Option<(String, i32, u32, bool)> {
    let font = choice?.font;
    (!font.face.is_empty()).then(|| (font.face, font.height.abs(), font.weight.max(1) as u32, font.italic != 0))
}

/// Ask the user over `owner` and wait for the answer.
pub fn ask(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, ask: Ask) -> Answer {
    if let Some(answer) = scripted(&ask) {
        return answer;
    }
    match ask {
        Ask::Box { caption, text, kind } => Answer::Button(controls::message_box_text(ctx, memory, owner, &text, &caption, kind)),
        Ask::Open { filter } => {
            let request = crate::win32::filedlg::Request {
                owner,
                wide: true,
                filter,
                filter_index: 1,
                flags: OFN_EXPLORER | OFN_HIDEREADONLY | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST,
                ..Default::default()
            };
            let choice = crate::win32::filedlg::run(ctx, memory, &request);
            Answer::File(choice.and_then(|c| Some((c.paths.first()?.clone(), c.filter_index.unwrap_or(1)))))
        }
        Ask::Save { name, filter } => {
            let request = crate::win32::filedlg::Request {
                owner,
                save: true,
                wide: true,
                filter,
                filter_index: 1,
                file: name,
                default_ext: Some("txt".into()),
                flags: OFN_EXPLORER | OFN_HIDEREADONLY | OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT,
                ..Default::default()
            };
            let choice = crate::win32::filedlg::run(ctx, memory, &request);
            Answer::File(choice.and_then(|c| Some((c.paths.first()?.clone(), c.filter_index.unwrap_or(1)))))
        }
        Ask::Form { caption, fields, buttons } => {
            let fields: Vec<Field<'_>> = fields.iter().map(|(label, text)| Field { label, text }).collect();
            let buttons: Vec<(u32, &str)> = buttons.iter().map(|(id, text)| (*id, text.as_str())).collect();
            Answer::Form(form(ctx, memory, owner, &caption, &fields, &buttons))
        }
        Ask::Font { face, height, weight, italic } => Answer::Font(font_choice(crate::win32::fontdlg::run(ctx, memory, &font_request(owner, face, height, weight, italic)))),
    }
}

/// A message box: the button pressed.
pub fn message(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, caption: &str, text: &str, kind: u32) -> u32 {
    match ask(ctx, memory, owner, Ask::Box { caption: caption.into(), text: text.into(), kind }) {
        Answer::Button(button) => button,
        _ => 2,
    }
}

/// The clock's local time: year, month, day, hour, minute.
pub fn local_time(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> (u16, u16, u16, u16, u16) {
    let va = user::scratch(ctx, 16);
    call(ctx, memory, "KERNEL32.dll", "GetLocalTime", &[va]);
    let word = |memory: &mut dyn GuestMemory, index: u32| memory.read_u32(va + 2 * index).unwrap_or(0) as u16;
    let time = (word(memory, 0), word(memory, 1), word(memory, 3), word(memory, 4), word(memory, 5));
    user::free_scratch(ctx, va);
    time
}

/// Text on the clipboard (CF_UNICODETEXT), for this window.
pub fn copy_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, text: &str) {
    if user32(ctx, memory, "OpenClipboard", &[hwnd]) == 0 {
        return;
    }
    user32(ctx, memory, "EmptyClipboard", &[]);
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    // GMEM_MOVEABLE.
    let handle = call(ctx, memory, "KERNEL32.dll", "GlobalAlloc", &[2, bytes.len() as u32]);
    let va = call(ctx, memory, "KERNEL32.dll", "GlobalLock", &[handle]);
    if va != 0 {
        let _ = memory.write_bytes(va, &bytes);
        call(ctx, memory, "KERNEL32.dll", "GlobalUnlock", &[handle]);
        user32(ctx, memory, "SetClipboardData", &[13, handle]);
    }
    user32(ctx, memory, "CloseClipboard", &[]);
}

/// The clipboard's text (CF_UNICODETEXT), if it has any.
pub fn pasted_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Option<String> {
    if user32(ctx, memory, "OpenClipboard", &[hwnd]) == 0 {
        return None;
    }
    let handle = user32(ctx, memory, "GetClipboardData", &[13]);
    let mut text = None;
    if handle != 0 {
        let va = call(ctx, memory, "KERNEL32.dll", "GlobalLock", &[handle]);
        if va != 0 {
            let mut units = Vec::new();
            while units.len() < 1 << 16 {
                let Some(pair) = memory.read_bytes(va + 2 * units.len() as u32, 2) else { break };
                let unit = u16::from_le_bytes([pair[0], pair[1]]);
                if unit == 0 {
                    break;
                }
                units.push(unit);
            }
            call(ctx, memory, "KERNEL32.dll", "GlobalUnlock", &[handle]);
            text = Some(String::from_utf16_lossy(&units));
        }
    }
    user32(ctx, memory, "CloseClipboard", &[]);
    text
}
