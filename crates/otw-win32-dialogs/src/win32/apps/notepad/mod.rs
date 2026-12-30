//! OTW's Notepad (#2412): a plain text editor of OTW's own, `NOTEPAD.EXE`,
//! which OTW carries out itself. A window with a menu, the text in an Edit
//! control, and a status row (line and column, line ending, encoding).
//!
//! - Files: New, Open, Save, Save As through the common file dialogs; a
//!   file dropped on the window; `notepad FILE` on the command line. A
//!   file is read in the encoding its bytes show (`text::detect`) and
//!   written back in it, with its own line ending, unless the Encoding
//!   menu or Save As's file type chose another.
//! - Editing: the Edit control's, with undo and redo of Notepad's own
//!   (`history`), Find, Replace and Go To Line (`search`), word wrap, the
//!   font's face and size, F5 for the time and date.
//! - Closing with changes asks to save them. The process ends when the
//!   window closes, with exit code 0 (1: the file asked for on the
//!   command line could not be shown or printed), so a program that waits
//!   for its editor goes on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::ui::{self, Answer, Ask};
use crate::win32::user::{self, CreateParams};
use crate::win32::{controls, ApiContext, GuestMemory, GuestMessage};

pub mod command;
pub mod history;
pub mod search;
pub mod text;

#[cfg(test)]
mod tests;

use history::{Change, History};
use search::Query;
use text::{Encoding, Eol, Format};

pub const CLASS: &str = "OTW_Notepad";
const CAPTION: &str = "Notepad";

const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_SETFOCUS: u32 = 0x0007;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_QUERYENDSESSION: u32 = 0x0011;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SETFONT: u32 = 0x0030;
const WM_KEYDOWN: u32 = 0x0100;
const WM_COMMAND: u32 = 0x0111;
const WM_INITMENUPOPUP: u32 = 0x0117;
const WM_DROPFILES: u32 = 0x0233;
const WM_CUT: u32 = 0x0300;
const WM_COPY: u32 = 0x0301;
const WM_PASTE: u32 = 0x0302;
const WM_CLEAR: u32 = 0x0303;

const EM_SETSEL: u32 = 0x00B1;
const EM_LINESCROLL: u32 = 0x00B6;
const EM_SCROLLCARET: u32 = 0x00B7;
const EM_GETLINECOUNT: u32 = 0x00BA;
const EM_LINEINDEX: u32 = 0x00BB;
const EM_LINELENGTH: u32 = 0x00C1;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const EM_LINEFROMCHAR: u32 = 0x00C9;
const EN_CHANGE: u32 = 0x0300;

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_HSCROLL: u32 = 0x0010_0000;
const CW_USEDEFAULT: u32 = 0x8000_0000;

const MB_OK: u32 = 0x0;
const MB_YESNOCANCEL: u32 = 0x3;
const MB_ICONWARNING: u32 = 0x30;
const MB_ICONINFORMATION: u32 = 0x40;
const IDYES: u32 = 6;
const IDNO: u32 = 7;

/// The menu's commands.
pub mod id {
    pub const NEW: u32 = 101;
    pub const OPEN: u32 = 102;
    pub const SAVE: u32 = 103;
    pub const SAVE_AS: u32 = 104;
    pub const PRINT: u32 = 105;
    pub const EXIT: u32 = 106;
    pub const UNDO: u32 = 201;
    pub const REDO: u32 = 202;
    pub const CUT: u32 = 203;
    pub const COPY: u32 = 204;
    pub const PASTE: u32 = 205;
    pub const DELETE: u32 = 206;
    pub const SELECT_ALL: u32 = 207;
    pub const TIME_DATE: u32 = 208;
    pub const FIND: u32 = 301;
    pub const FIND_NEXT: u32 = 302;
    pub const FIND_PREVIOUS: u32 = 303;
    pub const REPLACE: u32 = 304;
    pub const GO_TO: u32 = 305;
    pub const MATCH_CASE: u32 = 306;
    pub const WRAP_AROUND: u32 = 307;
    pub const WORD_WRAP: u32 = 401;
    pub const FONT_MONOSPACE: u32 = 402;
    pub const FONT_PROPORTIONAL: u32 = 403;
    pub const LARGER: u32 = 404;
    pub const SMALLER: u32 = 405;
    pub const SIZE_RESET: u32 = 406;
    pub const FONT: u32 = 407;
    pub const UTF8: u32 = 411;
    pub const UTF8_BOM: u32 = 412;
    pub const UTF16_LE: u32 = 413;
    pub const UTF16_BE: u32 = 414;
    pub const ANSI: u32 = 415;
    pub const EOL_CRLF: u32 = 421;
    pub const EOL_LF: u32 = 422;
    pub const EOL_CR: u32 = 423;
    pub const STATUS_BAR: u32 = 501;
    pub const ABOUT: u32 = 601;
}

/// The menu bar: each menu's title and its commands (0: a separator).
pub const MENUS: &[(&str, &[(u32, &str)])] = &[
    (
        "&File",
        &[(id::NEW, "&New\tCtrl+N"), (id::OPEN, "&Open...\tCtrl+O"), (id::SAVE, "&Save\tCtrl+S"), (id::SAVE_AS, "Save &As...\tCtrl+Shift+S"), (0, ""), (id::PRINT, "&Print...\tCtrl+P"), (0, ""), (id::EXIT, "E&xit")],
    ),
    (
        "&Edit",
        &[
            (id::UNDO, "&Undo\tCtrl+Z"),
            (id::REDO, "&Redo\tCtrl+Y"),
            (0, ""),
            (id::CUT, "Cu&t\tCtrl+X"),
            (id::COPY, "&Copy\tCtrl+C"),
            (id::PASTE, "&Paste\tCtrl+V"),
            (id::DELETE, "De&lete\tDel"),
            (0, ""),
            (id::SELECT_ALL, "Select &All\tCtrl+A"),
            (id::TIME_DATE, "Time and &Date\tF5"),
        ],
    ),
    (
        "&Search",
        &[
            (id::FIND, "&Find...\tCtrl+F"),
            (id::FIND_NEXT, "Find &Next\tF3"),
            (id::FIND_PREVIOUS, "Find &Previous\tShift+F3"),
            (id::REPLACE, "&Replace...\tCtrl+H"),
            (id::GO_TO, "&Go To Line...\tCtrl+G"),
            (0, ""),
            (id::MATCH_CASE, "Match &Case"),
            (id::WRAP_AROUND, "&Wrap Around"),
        ],
    ),
    (
        "F&ormat",
        &[
            (id::WORD_WRAP, "&Word Wrap"),
            (0, ""),
            (id::FONT, "&Font..."),
            (id::FONT_MONOSPACE, "&Monospace Font"),
            (id::FONT_PROPORTIONAL, "&Proportional Font"),
            (id::LARGER, "&Larger Text\tCtrl++"),
            (id::SMALLER, "&Smaller Text\tCtrl+-"),
            (id::SIZE_RESET, "&Usual Size\tCtrl+0"),
        ],
    ),
    (
        "E&ncoding",
        &[
            (id::UTF8, "&UTF-8"),
            (id::UTF8_BOM, "UTF-8 with &BOM"),
            (id::UTF16_LE, "UTF-16 &LE"),
            (id::UTF16_BE, "UTF-16 B&E"),
            (id::ANSI, "&ANSI"),
            (0, ""),
            (id::EOL_CRLF, "&Windows Line Endings (CRLF)"),
            (id::EOL_LF, "U&nix Line Endings (LF)"),
            (id::EOL_CR, "Classic &Mac Line Endings (CR)"),
        ],
    ),
    ("&View", &[(id::STATUS_BAR, "&Status Bar")]),
    ("&Help", &[(id::ABOUT, "&About Notepad")]),
];

/// The status row's height.
pub const STATUS_HEIGHT: i32 = 22;
/// The text's size as Notepad starts (a character's height in pixels),
/// and the sizes Larger and Smaller stay within.
const SIZE: i32 = 15;
const SIZES: (i32, i32) = (8, 72);
/// The Format menu's two faces; Font... chooses any.
const MONOSPACE: &str = "Consolas";
const PROPORTIONAL: &str = "Segoe UI";
/// A file larger than this is not opened (the text is held whole).
const LARGEST: u64 = 256 << 20;

/// A Notepad window.
struct State {
    edit: u32,
    menu: u32,
    /// The file the text is of (None: untitled).
    path: Option<String>,
    format: Format,
    /// The form was changed since the file was read or written.
    reformatted: bool,
    history: History,
    /// The text as of the last change heard, to tell the next one from.
    snapshot: Vec<u16>,
    wrap: bool,
    /// The text's font: its face, weight and whether it is italic (the
    /// Font dialog's, or one of the two faces of the Format menu), and
    /// its size.
    face: String,
    weight: u32,
    italic: bool,
    size: i32,
    font: u32,
    query: Query,
    replace_with: String,
    status: bool,
    /// What the title and the status row last showed for.
    title: String,
    caret: (usize, usize, usize),
}

fn states() -> std::sync::MutexGuard<'static, HashMap<(u32, u32), State>> {
    static STATES: OnceLock<Mutex<HashMap<(u32, u32), State>>> = OnceLock::new();
    STATES.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|p| p.into_inner())
}

/// Something of the window's state (never across a call that sends a
/// message: the state is locked while `f` runs).
fn with<R>(ctx: &ApiContext, frame: u32, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let pid = ctx.shared.borrow().pid;
    states().get_mut(&(pid, frame)).map(f)
}

/// Whether `hwnd` is a Notepad window of this process.
pub fn is_window(ctx: &ApiContext, hwnd: u32) -> bool {
    with(ctx, hwnd, |_| ()).is_some()
}

fn edit_of(ctx: &ApiContext, frame: u32) -> u32 {
    with(ctx, frame, |s| s.edit).unwrap_or(0)
}

/// The text, as the Edit control has it.
pub fn text_of(ctx: &ApiContext, frame: u32) -> Vec<u16> {
    ui::edit_text(ctx, edit_of(ctx, frame))
}

/// The selection: where it was started and where the caret is.
pub fn selection(ctx: &ApiContext, frame: u32) -> (usize, usize) {
    let edit = edit_of(ctx, frame);
    ctx.shared.borrow().gui.window(edit).map_or((0, 0), |w| (w.control.anchor, w.control.caret))
}

/// Whether the text has changes the file does not.
pub fn modified(ctx: &ApiContext, frame: u32) -> bool {
    with(ctx, frame, |s| !s.history.at_saved() || s.reformatted).unwrap_or(false)
}

fn send(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    user::send(ctx, memory, hwnd, msg, wparam, lparam)
}

fn redraw(ctx: &ApiContext, hwnd: u32) {
    user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
}

// ── The window ───────────────────────────────────────────────────────────

/// The Edit control's style: it wraps its lines, or scrolls sideways.
fn edit_style(wrap: bool) -> u32 {
    // ES_MULTILINE | ES_AUTOVSCROLL | ES_NOHIDESEL | ES_WANTRETURN.
    let style = WS_VSCROLL | 0x4 | 0x40 | 0x100 | 0x1000;
    if wrap {
        style
    } else {
        // ES_AUTOHSCROLL.
        style | WS_HSCROLL | 0x80
    }
}

/// Where the Edit control is in a client area `width` by `height`, and
/// where the status row is (None: not shown).
pub fn layout(width: i32, height: i32, status: bool) -> ((i32, i32, i32, i32), Option<(i32, i32, i32, i32)>) {
    let row = if status { STATUS_HEIGHT.min(height.max(0)) } else { 0 };
    let edit = (0, 0, width.max(0), (height - row).max(0));
    (edit, status.then_some((0, height - row, width.max(0), row)))
}

/// The status row's cells in a row `width` wide, left to right: the
/// caret's place, the line ending, the encoding.
pub fn status_cells(width: i32) -> [(i32, i32); 3] {
    const ENCODING: i32 = 130;
    const EOL: i32 = 150;
    let encoding = (width - ENCODING).max(0);
    let eol = (encoding - EOL).max(0);
    [(8, eol), (eol + 8, encoding), (encoding + 8, width)]
}

fn client(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), user::client_size)
}

fn place(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) {
    let Some((edit, status)) = with(ctx, frame, |s| (s.edit, s.status)) else { return };
    let (width, height) = client(ctx, frame);
    let ((x, y, w, h), _) = layout(width, height, status);
    ui::user32(ctx, memory, "MoveWindow", &[edit, x as u32, y as u32, w as u32, h as u32, 1]);
    redraw(ctx, frame);
}

fn make_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, wrap: bool) -> u32 {
    let (width, height) = client(ctx, frame);
    let status = with(ctx, frame, |s| s.status).unwrap_or(true);
    let (at, _) = layout(width, height, status);
    let edit = ui::child(ctx, memory, frame, "Edit", "", edit_style(wrap), at, 1);
    send(ctx, memory, edit, EM_SETLIMITTEXT, 0x7FFF_FFFE, 0);
    edit
}

fn set_font(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) {
    let Some((edit, face, weight, italic, size, old)) = with(ctx, frame, |s| (s.edit, s.face.clone(), s.weight, s.italic, s.size, s.font)) else { return };
    let font = ui::font_styled(ctx, memory, &face, size, weight, italic);
    send(ctx, memory, edit, WM_SETFONT, font, 1);
    with(ctx, frame, |s| s.font = font);
    if old != 0 {
        ui::gdi32(ctx, memory, "DeleteObject", &[old]);
    }
}

/// Make a Notepad window and do what `arguments` (the command line after
/// the program's name) ask: the window, or the exit code when there is
/// none to show (the file could not be opened and the user gave up, or
/// it was to be printed).
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, arguments: &str) -> Result<u32, u32> {
    let _utf8 = crate::win32::crt::PathText::utf8(ctx, memory.current_thread());
    // COLOR_BTNFACE + 1: the status row's ground.
    ui::register_class(ctx, CLASS, super::PROC, 16);
    let (screen_w, screen_h) = ctx.shared.borrow().gui.screen;
    let (width, height) = ((screen_w * 3 / 5).clamp(480, 900), (screen_h * 3 / 5).clamp(320, 640));
    let menu = ui::menu_bar(ctx, memory, MENUS);
    let (title, title_wide) = ui::titled(&command::title(None, false));
    let frame = user::create_window(
        ctx,
        memory,
        CreateParams {
            class: CLASS.into(),
            title,
            title_wide,
            style: WS_OVERLAPPEDWINDOW,
            x: CW_USEDEFAULT as i32,
            y: CW_USEDEFAULT as i32,
            width,
            height,
            menu,
            wide: true,
            ..CreateParams::default()
        },
    );
    if frame == 0 {
        return Err(1);
    }
    let pid = ctx.shared.borrow().pid;
    states().insert(
        (pid, frame),
        State {
            edit: 0,
            menu,
            path: None,
            format: Format::default(),
            reformatted: false,
            history: History::new(),
            snapshot: Vec::new(),
            wrap: false,
            face: MONOSPACE.into(),
            weight: 400,
            italic: false,
            size: SIZE,
            font: 0,
            query: Query { wrap: true, ..Query::default() },
            replace_with: String::new(),
            status: true,
            title: command::title(None, false),
            caret: (0, 0, 0),
        },
    );
    let edit = make_edit(ctx, memory, frame, false);
    with(ctx, frame, |s| s.edit = edit);
    set_font(ctx, memory, frame);
    ui::call(ctx, memory, "SHELL32.dll", "DragAcceptFiles", &[frame, 1]);
    let fail =|memory: &mut dyn GuestMemory, code: u32| -> Result<u32, u32> {
        user::destroy_window(ctx, memory, frame);
        Err(code)
    };
    match command::parse(arguments) {
        command::Command::Edit(None) => {}
        command::Command::Edit(Some(name)) => {
            let path = full_path(ctx, &name);
            if exists(ctx, &path) {
                if !load(ctx, memory, frame, &path) {
                    return fail(memory, 1);
                }
            } else {
                let question = format!("Cannot find {path}.\n\nDo you want to create it?");
                match ui::message(ctx, memory, frame, CAPTION, &question, MB_YESNOCANCEL | MB_ICONWARNING) {
                    IDYES => {
                        if let Err(why) = write_file(ctx, &path, &[]) {
                            ui::message(ctx, memory, frame, CAPTION, &format!("Cannot create {path}.\n\n{why}"), MB_OK | MB_ICONWARNING);
                            return fail(memory, 1);
                        }
                        with(ctx, frame, |s| s.path = Some(path.clone()));
                    }
                    IDNO => {}
                    _ => return fail(memory, 0),
                }
            }
        }
        command::Command::Print(name) => {
            let text = format!("Printing is not available in OTW yet, so {} was not printed.", command::file_name(&name));
            ui::message(ctx, memory, frame, CAPTION, &text, MB_OK | MB_ICONINFORMATION);
            return fail(memory, 1);
        }
    }
    sync(ctx, memory, frame);
    user::show_window(ctx, memory, frame, 1);
    ui::user32(ctx, memory, "SetForegroundWindow", &[frame]);
    user::set_focus(ctx, memory, edit);
    Ok(frame)
}

// ── Files ────────────────────────────────────────────────────────────────

/// `name` as a whole path, from the process's current folder.
fn full_path(ctx: &ApiContext, name: &str) -> String {
    let directory = ctx.shared.borrow().current_dir.clone();
    String::from_utf8_lossy(&crate::win32::explorer::full_path(ctx, name.as_bytes(), &directory)).into_owned()
}

fn exists(ctx: &ApiContext, path: &str) -> bool {
    crate::win32::crt::host_path_in(ctx, path.as_bytes()).is_some_and(|host| host.is_file())
}

/// A file's bytes, or why it cannot be read.
fn read_file(ctx: &ApiContext, path: &str) -> Result<Vec<u8>, String> {
    let host = crate::win32::crt::host_path_in(ctx, path.as_bytes()).ok_or_else(|| String::from("Access is denied."))?;
    if host.is_dir() {
        return Err("It is a folder.".into());
    }
    if std::fs::metadata(&host).map(|m| m.len()).unwrap_or(0) > LARGEST {
        return Err("It is too large for Notepad.".into());
    }
    std::fs::read(&host).map_err(|error| error.to_string())
}

/// Write a file, or say why it cannot be written.
fn write_file(ctx: &ApiContext, path: &str, bytes: &[u8]) -> Result<(), String> {
    let host = crate::win32::crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Write).map_err(|code| match code {
        5 => String::from("Access is denied."),
        3 => String::from("The folder is not there."),
        code => format!("Error {code}."),
    })?;
    std::fs::write(&host, bytes).map_err(|error| error.to_string())
}

/// Give the Edit control `units` as a text just read or made: nothing to
/// undo, and it is as saved.
fn set_document(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, units: Vec<u16>, path: Option<String>, format: Format) {
    let edit = edit_of(ctx, frame);
    controls::edit_set_text(ctx, edit, units.clone());
    with(ctx, frame, |s| {
        s.snapshot = units;
        s.path = path;
        s.format = format;
        s.reformatted = false;
        s.history = History::new();
    });
    redraw(ctx, edit);
    sync(ctx, memory, frame);
}

/// Show the file at `path`. False (and a message) when it cannot be read.
pub fn load(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, path: &str) -> bool {
    match read_file(ctx, path) {
        Ok(bytes) => {
            let loaded = text::decode(&bytes, crate::win32::unicode::ACP);
            set_document(ctx, memory, frame, loaded.units, Some(path.to_string()), loaded.format);
            true
        }
        Err(why) => {
            ui::message(ctx, memory, frame, CAPTION, &format!("Cannot open {path}.\n\n{why}"), MB_OK | MB_ICONWARNING);
            false
        }
    }
}

/// Write the text to `path` in `format`. False (and a message) when it
/// cannot be written.
fn store(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, path: &str, format: Format) -> bool {
    let units = text_of(ctx, frame);
    let code_page = crate::win32::unicode::ACP;
    if !text::fits(&units, format.encoding, code_page) {
        let question = "This text has characters the ANSI encoding cannot hold; they would be saved as question marks.\n\nSave it as UTF-8 instead?";
        match ui::message(ctx, memory, frame, CAPTION, question, MB_YESNOCANCEL | MB_ICONWARNING) {
            IDYES => return store(ctx, memory, frame, path, Format { encoding: Encoding::Utf8, bom: false, ..format }),
            IDNO => {}
            _ => return false,
        }
    }
    match write_file(ctx, path, &text::encode(&units, format, code_page)) {
        Ok(()) => {
            with(ctx, frame, |s| {
                s.path = Some(path.to_string());
                s.format = format;
                s.reformatted = false;
                s.history.mark_saved();
            });
            sync(ctx, memory, frame);
            true
        }
        Err(why) => {
            ui::message(ctx, memory, frame, CAPTION, &format!("Cannot save {path}.\n\n{why}"), MB_OK | MB_ICONWARNING);
            false
        }
    }
}

/// The file types of Open.
fn open_filter() -> Vec<(String, String)> {
    vec![("Text documents (*.txt; *.log; *.ini; *.cfg; *.md)".into(), "*.txt;*.log;*.ini;*.cfg;*.md".into()), ("All files (*.*)".into(), "*.*".into())]
}

/// The file types of Save As: the first keeps the encoding the text has;
/// each of the others writes it in the encoding it names.
pub const SAVE_TYPES: [(&str, Option<(Encoding, bool)>); 6] = [
    ("Text document, encoding as it is (*.txt)", None),
    ("Text document, UTF-8 (*.txt)", Some((Encoding::Utf8, false))),
    ("Text document, UTF-8 with BOM (*.txt)", Some((Encoding::Utf8, true))),
    ("Text document, UTF-16 LE (*.txt)", Some((Encoding::Utf16Le, true))),
    ("Text document, UTF-16 BE (*.txt)", Some((Encoding::Utf16Be, true))),
    ("Text document, ANSI (*.txt)", Some((Encoding::Ansi, false))),
];

fn save_filter() -> Vec<(String, String)> {
    SAVE_TYPES.iter().map(|(name, _)| (name.to_string(), String::from("*.txt"))).chain([("All files, encoding as it is (*.*)".to_string(), "*.*".to_string())]).collect()
}

/// Save As: ask where, and in which encoding. False when not saved.
pub fn save_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) -> bool {
    let Some((path, format)) = with(ctx, frame, |s| (s.path.clone(), s.format)) else { return false };
    let name = path.unwrap_or_else(|| String::from("Untitled.txt"));
    let Answer::File(Some((chosen, kind))) = ui::ask(ctx, memory, frame, Ask::Save { name, filter: save_filter() }) else { return false };
    let format = match SAVE_TYPES.get(kind.saturating_sub(1) as usize).and_then(|(_, encoding)| *encoding) {
        Some((encoding, bom)) => Format { encoding, bom, ..format },
        None => format,
    };
    store(ctx, memory, frame, &full_path(ctx, &chosen), format)
}

/// Save: to the text's file, or as Save As when it has none.
pub fn save(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) -> bool {
    match with(ctx, frame, |s| (s.path.clone(), s.format)) {
        Some((Some(path), format)) => store(ctx, memory, frame, &path, format),
        Some((None, _)) => save_as(ctx, memory, frame),
        None => false,
    }
}

/// Before the text goes (New, Open, a file dropped, closing): when it has
/// changes, ask whether to save them. True when it may go: there were
/// none, they were saved, or the user does not want them.
pub fn may_discard(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) -> bool {
    if !modified(ctx, frame) {
        return true;
    }
    let name = with(ctx, frame, |s| s.path.clone()).flatten().map_or_else(|| String::from("Untitled"), |path| command::file_name(&path).to_string());
    match ui::message(ctx, memory, frame, CAPTION, &format!("Do you want to save the changes to {name}?"), MB_YESNOCANCEL | MB_ICONWARNING) {
        IDYES => save(ctx, memory, frame),
        IDNO => true,
        _ => false,
    }
}

// ── Editing ──────────────────────────────────────────────────────────────

/// Put the selection at `anchor`..`caret` and bring the caret into view.
fn select(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, anchor: usize, caret: usize) {
    let edit = edit_of(ctx, frame);
    send(ctx, memory, edit, EM_SETSEL, anchor as u32, caret as u32);
    send(ctx, memory, edit, EM_SCROLLCARET, 0, 0);
}

/// Change the text by `change` in the Edit control, the caret after what
/// came (or, `select_new`, with it selected), the lines shown staying
/// where they are when the caret is still among them.
fn put(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, change: &Change, select_new: bool) {
    let edit = edit_of(ctx, frame);
    let mut units = ui::edit_text(ctx, edit);
    history::apply(&mut units, change);
    let scroll = ctx.shared.borrow().gui.window(edit).map(|w| (w.control.scroll_line, w.control.scroll_x));
    controls::edit_set_text(ctx, edit, units.clone());
    if let (Some((line, x)), Some(w)) = (scroll, ctx.shared.borrow_mut().gui.window_mut(edit)) {
        w.control.scroll_line = line;
        w.control.scroll_x = x;
    }
    with(ctx, frame, |s| s.snapshot = units);
    let end = change.at + change.inserted.len();
    select(ctx, memory, frame, if select_new { change.at } else { end }, end);
    redraw(ctx, edit);
}

/// The user's change `change`, made by Notepad itself (Replace, the time
/// and date): in the text and in the history.
fn edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, change: Change) {
    put(ctx, memory, frame, &change, false);
    with(ctx, frame, |s| {
        s.history.close_step();
        s.history.record(change);
        s.history.close_step();
    });
    sync(ctx, memory, frame);
}

/// The Edit control said its text changed (typing, cut, paste, delete):
/// find what changed and remember it for Undo. Line endings pasted as a
/// lone LF or CR become CR LF, as every line of the text has.
fn changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) {
    let units = text_of(ctx, frame);
    let Some(change) = with(ctx, frame, |s| history::diff(&s.snapshot, &units)).flatten() else { return };
    let fixed = text::with_eol(&change.inserted, Eol::CrLf);
    if fixed != change.inserted {
        let repair = Change { at: change.at, removed: change.inserted.clone(), inserted: fixed.clone() };
        put(ctx, memory, frame, &repair, false);
        with(ctx, frame, |s| s.history.record(Change { inserted: fixed, ..change }));
    } else {
        with(ctx, frame, |s| {
            s.history.record(change);
            s.snapshot = units;
        });
    }
    sync(ctx, memory, frame);
}

fn undo(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, again: bool) {
    let change = with(ctx, frame, |s| if again { s.history.redo() } else { s.history.undo() }).flatten();
    if let Some(change) = change {
        put(ctx, memory, frame, &change, false);
        sync(ctx, memory, frame);
    }
}

/// Put `text` where the selection is.
pub fn insert(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, text: &str) {
    let units = text_of(ctx, frame);
    let (anchor, caret) = selection(ctx, frame);
    let (start, end) = (anchor.min(caret).min(units.len()), anchor.max(caret).min(units.len()));
    edit(ctx, memory, frame, Change { at: start, removed: units[start..end].to_vec(), inserted: text.encode_utf16().collect() });
}

/// Find the next (or the previous) occurrence of what was last looked
/// for and select it. False (and a message) when there is none.
pub fn find_next(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, backward: bool) -> bool {
    let Some(query) = with(ctx, frame, |s| s.query.clone()) else { return false };
    if query.text.is_empty() {
        return find_dialog(ctx, memory, frame);
    }
    let units = text_of(ctx, frame);
    match search::find(&units, selection(ctx, frame), &query, backward) {
        Some((start, end)) => {
            select(ctx, memory, frame, start, end);
            true
        }
        None => {
            not_found(ctx, memory, frame, &query);
            false
        }
    }
}

fn not_found(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, query: &Query) {
    let text = format!("Cannot find \"{}\".", String::from_utf16_lossy(&query.text));
    ui::message(ctx, memory, frame, CAPTION, &text, MB_OK | MB_ICONINFORMATION);
}

/// What Find and Replace start with: the selection when it is within one
/// line, else what was looked for last.
fn find_what(ctx: &ApiContext, frame: u32) -> String {
    let units = text_of(ctx, frame);
    let (anchor, caret) = selection(ctx, frame);
    let chosen = units.get(anchor.min(caret)..anchor.max(caret)).unwrap_or(&[]);
    if !chosen.is_empty() && !chosen.contains(&0x0A) && !chosen.contains(&0x0D) {
        return String::from_utf16_lossy(chosen);
    }
    with(ctx, frame, |s| String::from_utf16_lossy(&s.query.text)).unwrap_or_default()
}

/// Find: ask what for, then find it.
pub fn find_dialog(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) -> bool {
    let ask = Ask::Form { caption: "Find".into(), fields: vec![("Find what:".into(), find_what(ctx, frame))], buttons: vec![(1, "Find Next".into()), (2, "Cancel".into())] };
    let Answer::Form(Some((_, fields))) = ui::ask(ctx, memory, frame, ask) else { return false };
    let what: Vec<u16> = fields.first().map(|text| text.encode_utf16().collect()).unwrap_or_default();
    if what.is_empty() {
        return false;
    }
    with(ctx, frame, |s| s.query.text = what);
    find_next(ctx, memory, frame, false)
}

const REPLACE_ONE: u32 = 3;
const REPLACE_ALL: u32 = 4;

/// Replace: ask what with what, and do what the button says, until the
/// dialog is closed: Find Next; Replace (the selection when it is an
/// occurrence, then find the next); Replace All.
pub fn replace_dialog(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) {
    let mut what = find_what(ctx, frame);
    let mut with_text = with(ctx, frame, |s| s.replace_with.clone()).unwrap_or_default();
    loop {
        let ask = Ask::Form {
            caption: "Replace".into(),
            fields: vec![("Find what:".into(), what.clone()), ("Replace with:".into(), with_text.clone())],
            buttons: vec![(1, "Find Next".into()), (REPLACE_ONE, "Replace".into()), (REPLACE_ALL, "Replace All".into()), (2, "Close".into())],
        };
        let Answer::Form(Some((button, fields))) = ui::ask(ctx, memory, frame, ask) else { return };
        what = fields.first().cloned().unwrap_or_default();
        with_text = fields.get(1).cloned().unwrap_or_default();
        if what.is_empty() {
            return;
        }
        with(ctx, frame, |s| {
            s.query.text = what.encode_utf16().collect();
            s.replace_with = with_text.clone();
        });
        let found = match button {
            REPLACE_ALL => {
                let count = replace_all(ctx, memory, frame);
                ui::message(ctx, memory, frame, CAPTION, &format!("Replaced {count} occurrence{}.", if count == 1 { "" } else { "s" }), MB_OK | MB_ICONINFORMATION);
                return;
            }
            REPLACE_ONE => {
                replace_selected(ctx, memory, frame);
                find_next(ctx, memory, frame, false)
            }
            _ => find_next(ctx, memory, frame, false),
        };
        if !found {
            return;
        }
    }
}

/// Replace the selection when it is an occurrence of what is looked for.
pub fn replace_selected(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) -> bool {
    let Some((query, with_text)) = with(ctx, frame, |s| (s.query.clone(), s.replace_with.clone())) else { return false };
    let units = text_of(ctx, frame);
    let chosen = selection(ctx, frame);
    if !search::selected_is_match(&units, chosen, &query) {
        return false;
    }
    insert(ctx, memory, frame, &with_text);
    true
}

/// Replace every occurrence: how many were replaced (one step to undo).
pub fn replace_all(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) -> usize {
    let Some((query, with_text)) = with(ctx, frame, |s| (s.query.clone(), s.replace_with.clone())) else { return 0 };
    let units = text_of(ctx, frame);
    let (replaced, count) = search::replace_all(&units, &query, &with_text.encode_utf16().collect::<Vec<u16>>());
    if let Some(change) = history::diff(&units, &replaced) {
        edit(ctx, memory, frame, change);
    }
    count
}

/// Put the caret at the start of line `line` (from 1). False (and a
/// message) when the text has fewer lines.
pub fn go_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, line: usize) -> bool {
    let units = text_of(ctx, frame);
    match text::line_start(&units, line) {
        Some(at) => {
            select(ctx, memory, frame, at, at);
            true
        }
        None => {
            let text = format!("There is no line {line}: the text has {} line{}.", text::line_count(&units), if text::line_count(&units) == 1 { "" } else { "s" });
            ui::message(ctx, memory, frame, CAPTION, &text, MB_OK | MB_ICONINFORMATION);
            false
        }
    }
}

fn go_to_dialog(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) {
    let (line, _) = text::line_column(&text_of(ctx, frame), selection(ctx, frame).1);
    let ask = Ask::Form { caption: "Go To Line".into(), fields: vec![("Line number:".into(), line.to_string())], buttons: vec![(1, "Go To".into()), (2, "Cancel".into())] };
    let Answer::Form(Some((_, fields))) = ui::ask(ctx, memory, frame, ask) else { return };
    match fields.first().and_then(|text| text.trim().parse::<usize>().ok()) {
        Some(line) => {
            go_to(ctx, memory, frame, line);
        }
        None => {
            ui::message(ctx, memory, frame, CAPTION, "Type the number of a line.", MB_OK | MB_ICONINFORMATION);
        }
    }
}

/// Word wrap on or off: the Edit control is made anew in the other style
/// (as Windows' Notepad does), the text, the selection and the history
/// staying.
fn set_wrap(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, wrap: bool) {
    let old = edit_of(ctx, frame);
    let units = ui::edit_text(ctx, old);
    let (anchor, caret) = selection(ctx, frame);
    let edit = make_edit(ctx, memory, frame, wrap);
    controls::edit_set_text(ctx, edit, units);
    with(ctx, frame, |s| {
        s.edit = edit;
        s.wrap = wrap;
    });
    user::destroy_window(ctx, memory, old);
    set_font(ctx, memory, frame);
    select(ctx, memory, frame, anchor, caret);
    user::set_focus(ctx, memory, edit);
    place(ctx, memory, frame);
}

/// Move the caret a page up or down (the Edit control has no Page Up and
/// Page Down of its own), with `extend` keeping the selection's start.
fn page(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, down: bool, extend: bool) {
    let Some((edit, size)) = with(ctx, frame, |s| (s.edit, s.size)) else { return };
    let rows = (client(ctx, edit).1 / (size + size / 4 + 1) - 1).max(1);
    let (anchor, caret) = selection(ctx, frame);
    let line = send(ctx, memory, edit, EM_LINEFROMCHAR, caret as u32, 0) as i32;
    let column = caret as i32 - send(ctx, memory, edit, EM_LINEINDEX, line as u32, 0) as i32;
    let count = send(ctx, memory, edit, EM_GETLINECOUNT, 0, 0) as i32;
    let target = (if down { line + rows } else { line - rows }).clamp(0, (count - 1).max(0));
    let start = send(ctx, memory, edit, EM_LINEINDEX, target as u32, 0);
    let length = send(ctx, memory, edit, EM_LINELENGTH, start, 0) as i32;
    let to = start as usize + column.clamp(0, length) as usize;
    send(ctx, memory, edit, EM_LINESCROLL, 0, (target - line) as u32);
    select(ctx, memory, frame, if extend { anchor } else { to }, to);
}

// ── The title, the status row, the menu ──────────────────────────────────

/// Bring the title and the status row up to date with the text.
fn sync(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) {
    let changed = modified(ctx, frame);
    let Some((title, old)) = with(ctx, frame, |s| (command::title(s.path.as_deref(), changed), s.title.clone())) else { return };
    if title != old {
        ui::set_title(ctx, memory, frame, &title);
        with(ctx, frame, |s| s.title = title);
    }
    redraw(ctx, frame);
}

/// The status row's texts: the caret's line and column, the line ending,
/// the encoding.
pub fn status(ctx: &ApiContext, frame: u32) -> [String; 3] {
    let (line, column) = text::line_column(&text_of(ctx, frame), selection(ctx, frame).1);
    let format = with(ctx, frame, |s| s.format).unwrap_or_default();
    [format!("Ln {line}, Col {column}"), format.eol.label().to_string(), format.encoding_label().to_string()]
}

/// After a message: the status row is drawn again when the caret moved.
fn caret_moved(ctx: &ApiContext, frame: u32) {
    let (anchor, caret) = selection(ctx, frame);
    let length = ctx.shared.borrow().gui.window(edit_of(ctx, frame)).map_or(0, |w| w.text.len());
    let now = (anchor, caret, length);
    if with(ctx, frame, |s| core::mem::replace(&mut s.caret, now) != now).unwrap_or(false) {
        redraw(ctx, frame);
    }
}

fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, hdc: u32) {
    let (width, height) = client(ctx, frame);
    let Some(status_on) = with(ctx, frame, |s| s.status) else { return };
    let (_, Some((x, y, w, h))) = layout(width, height, status_on) else { return };
    let colour = |memory: &mut dyn GuestMemory, index: u32| ui::user32(ctx, memory, "GetSysColor", &[index]);
    let (face, shadow, ink) = (colour(memory, 15), colour(memory, 16), colour(memory, 18));
    ui::fill(ctx, memory, hdc, (x, y, x + w, y + h), face);
    ui::fill(ctx, memory, hdc, (x, y, x + w, y + 1), shadow);
    let font = controls::shell_dialog_font(ctx);
    let old = ui::gdi32(ctx, memory, "SelectObject", &[hdc, font]);
    ui::gdi32(ctx, memory, "SetBkMode", &[hdc, 1]);
    ui::gdi32(ctx, memory, "SetTextColor", &[hdc, ink]);
    for (text, (left, right)) in status(ctx, frame).iter().zip(status_cells(w)) {
        // DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX.
        ui::draw_text(ctx, memory, hdc, text, (x + left, y + 1, x + right, y + h), 0x20 | 0x4 | 0x800);
    }
    ui::gdi32(ctx, memory, "SelectObject", &[hdc, old]);
}

/// A menu is about to show: its commands ticked and greyed as things are.
fn sync_menu(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) {
    let Some((menu, can_undo, can_redo, wrap, face, status, format, match_case, wrap_around)) =
        with(ctx, frame, |s| (s.menu, s.history.can_undo(), s.history.can_redo(), s.wrap, s.face.clone(), s.status, s.format, s.query.match_case, s.query.wrap))
    else {
        return;
    };
    let (anchor, caret) = selection(ctx, frame);
    let chosen = anchor != caret;
    let mut item = |id: u32, checked: bool, enabled: bool| ui::menu_state(ctx, memory, menu, id, checked, enabled);
    item(id::UNDO, false, can_undo);
    item(id::REDO, false, can_redo);
    item(id::CUT, false, chosen);
    item(id::COPY, false, chosen);
    item(id::DELETE, false, chosen);
    item(id::MATCH_CASE, match_case, true);
    item(id::WRAP_AROUND, wrap_around, true);
    item(id::WORD_WRAP, wrap, true);
    item(id::FONT_MONOSPACE, face == MONOSPACE, true);
    item(id::FONT_PROPORTIONAL, face == PROPORTIONAL, true);
    item(id::STATUS_BAR, status, true);
    for (id, encoding, bom) in [(id::UTF8, Encoding::Utf8, false), (id::UTF8_BOM, Encoding::Utf8, true), (id::UTF16_LE, Encoding::Utf16Le, true), (id::UTF16_BE, Encoding::Utf16Be, true), (id::ANSI, Encoding::Ansi, false)] {
        let same_mark = format.bom == bom || matches!(encoding, Encoding::Ansi | Encoding::Utf16Le | Encoding::Utf16Be);
        item(id, format.encoding == encoding && same_mark, true);
    }
    for (id, eol) in [(id::EOL_CRLF, Eol::CrLf), (id::EOL_LF, Eol::Lf), (id::EOL_CR, Eol::Cr)] {
        item(id, format.eol == eol, true);
    }
}

/// The form the file is written in, changed by the Encoding menu.
fn reformat(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, change: impl FnOnce(&mut Format)) {
    with(ctx, frame, |s| {
        let before = s.format;
        change(&mut s.format);
        s.reformatted |= s.format != before;
    });
    sync(ctx, memory, frame);
}

// ── Commands and keys ────────────────────────────────────────────────────

/// Carry out a command of the menu.
pub fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, id: u32) {
    let edit_window = edit_of(ctx, frame);
    match id {
        id::NEW => {
            if may_discard(ctx, memory, frame) {
                set_document(ctx, memory, frame, Vec::new(), None, Format::default());
            }
        }
        id::OPEN => {
            if may_discard(ctx, memory, frame) {
                if let Answer::File(Some((path, _))) = ui::ask(ctx, memory, frame, Ask::Open { filter: open_filter() }) {
                    load(ctx, memory, frame, &full_path(ctx, &path));
                }
            }
        }
        id::SAVE => {
            save(ctx, memory, frame);
        }
        id::SAVE_AS => {
            save_as(ctx, memory, frame);
        }
        id::PRINT => {
            ui::message(ctx, memory, frame, CAPTION, "Printing is not available in OTW yet.", MB_OK | MB_ICONINFORMATION);
        }
        id::EXIT => {
            send(ctx, memory, frame, WM_CLOSE, 0, 0);
        }
        id::UNDO => undo(ctx, memory, frame, false),
        id::REDO => undo(ctx, memory, frame, true),
        id::CUT => {
            send(ctx, memory, edit_window, WM_CUT, 0, 0);
        }
        id::COPY => {
            send(ctx, memory, edit_window, WM_COPY, 0, 0);
        }
        id::PASTE => {
            send(ctx, memory, edit_window, WM_PASTE, 0, 0);
        }
        id::DELETE => {
            send(ctx, memory, edit_window, WM_CLEAR, 0, 0);
        }
        id::SELECT_ALL => {
            let end = text_of(ctx, frame).len();
            send(ctx, memory, edit_window, EM_SETSEL, 0, end as u32);
            redraw(ctx, frame);
        }
        id::TIME_DATE => {
            let (year, month, day, hour, minute) = ui::local_time(ctx, memory);
            insert(ctx, memory, frame, &text::time_date(year, month, day, hour, minute));
        }
        id::FIND => {
            find_dialog(ctx, memory, frame);
        }
        id::FIND_NEXT => {
            find_next(ctx, memory, frame, false);
        }
        id::FIND_PREVIOUS => {
            find_next(ctx, memory, frame, true);
        }
        id::REPLACE => replace_dialog(ctx, memory, frame),
        id::GO_TO => go_to_dialog(ctx, memory, frame),
        id::MATCH_CASE => {
            with(ctx, frame, |s| s.query.match_case = !s.query.match_case);
        }
        id::WRAP_AROUND => {
            with(ctx, frame, |s| s.query.wrap = !s.query.wrap);
        }
        id::WORD_WRAP => {
            let wrap = with(ctx, frame, |s| !s.wrap).unwrap_or(false);
            set_wrap(ctx, memory, frame, wrap);
        }
        // Format > Font: the common Font dialog, come up with the font the
        // text has; what it gives is the text's font from now on.
        id::FONT => {
            let Some(ask) = with(ctx, frame, |s| Ask::Font { face: s.face.clone(), height: s.size, weight: s.weight, italic: s.italic }) else { return };
            if let Answer::Font(Some((face, height, weight, italic))) = ui::ask(ctx, memory, frame, ask) {
                with(ctx, frame, |s| (s.face, s.size, s.weight, s.italic) = (face, height.clamp(SIZES.0, SIZES.1), weight, italic));
                set_font(ctx, memory, frame);
            }
        }
        id::FONT_MONOSPACE | id::FONT_PROPORTIONAL | id::LARGER | id::SMALLER | id::SIZE_RESET => {
            with(ctx, frame, |s| match id {
                id::FONT_MONOSPACE => (s.face, s.weight, s.italic) = (MONOSPACE.into(), 400, false),
                id::FONT_PROPORTIONAL => (s.face, s.weight, s.italic) = (PROPORTIONAL.into(), 400, false),
                id::LARGER => s.size = (s.size + (s.size / 8).max(1)).min(SIZES.1),
                id::SMALLER => s.size = (s.size - (s.size / 8).max(1)).max(SIZES.0),
                _ => s.size = SIZE,
            });
            set_font(ctx, memory, frame);
        }
        id::UTF8 => reformat(ctx, memory, frame, |f| (f.encoding, f.bom) = (Encoding::Utf8, false)),
        id::UTF8_BOM => reformat(ctx, memory, frame, |f| (f.encoding, f.bom) = (Encoding::Utf8, true)),
        id::UTF16_LE => reformat(ctx, memory, frame, |f| (f.encoding, f.bom) = (Encoding::Utf16Le, true)),
        id::UTF16_BE => reformat(ctx, memory, frame, |f| (f.encoding, f.bom) = (Encoding::Utf16Be, true)),
        id::ANSI => reformat(ctx, memory, frame, |f| (f.encoding, f.bom) = (Encoding::Ansi, false)),
        id::EOL_CRLF => reformat(ctx, memory, frame, |f| f.eol = Eol::CrLf),
        id::EOL_LF => reformat(ctx, memory, frame, |f| f.eol = Eol::Lf),
        id::EOL_CR => reformat(ctx, memory, frame, |f| f.eol = Eol::Cr),
        id::STATUS_BAR => {
            with(ctx, frame, |s| s.status = !s.status);
            place(ctx, memory, frame);
        }
        id::ABOUT => {
            ui::message(ctx, memory, frame, "About Notepad", "Notepad\n\nOTW's plain text editor.", MB_OK | MB_ICONINFORMATION);
        }
        _ => {}
    }
}

/// What a key pressed does in Notepad, beyond what the Edit control does
/// with it: the command (`id`), or a page up or down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Command(u32),
    /// Page Down (true) or Page Up; with Shift, selecting.
    Page(bool, bool),
}

/// The shortcut a key is, with Ctrl and Shift as they are held.
pub fn shortcut(key: u32, control: bool, shift: bool) -> Option<Key> {
    Some(Key::Command(match (key, control, shift) {
        (0x4E, true, false) => id::NEW,
        (0x4F, true, false) => id::OPEN,
        (0x53, true, false) => id::SAVE,
        (0x53, true, true) => id::SAVE_AS,
        (0x50, true, false) => id::PRINT,
        (0x5A, true, false) => id::UNDO,
        (0x59, true, false) | (0x5A, true, true) => id::REDO,
        (0x41, true, false) => id::SELECT_ALL,
        (0x46, true, false) => id::FIND,
        (0x48, true, false) => id::REPLACE,
        (0x47, true, false) => id::GO_TO,
        (0x72, false, false) => id::FIND_NEXT,
        (0x72, false, true) => id::FIND_PREVIOUS,
        (0x74, false, false) => id::TIME_DATE,
        // Ctrl with + (the main keys' and the number pad's), - and 0.
        (0xBB | 0x6B, true, _) => id::LARGER,
        (0xBD | 0x6D, true, _) => id::SMALLER,
        (0x30 | 0x60, true, false) => id::SIZE_RESET,
        (0x21, false, _) => return Some(Key::Page(false, shift)),
        (0x22, false, _) => return Some(Key::Page(true, shift)),
        _ => return None,
    }))
}

/// A message of the program's loop before it is translated and
/// dispatched: a shortcut is carried out here (true: the message is
/// done with).
pub fn pretranslate(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, message: &GuestMessage) -> bool {
    if message.message != WM_KEYDOWN || !(message.hwnd == frame || message.hwnd == edit_of(ctx, frame)) {
        return false;
    }
    let (control, shift, alt) = {
        let shared = ctx.shared.borrow();
        (shared.gui.keys[0x11] & 0x80 != 0, shared.gui.keys[0x10] & 0x80 != 0, shared.gui.keys[0x12] & 0x80 != 0)
    };
    // (AltGr, Ctrl+Alt, types characters: ą is AltGr+A.)
    if alt {
        return false;
    }
    match shortcut(message.wparam, control, shift) {
        Some(Key::Command(id)) => command(ctx, memory, frame, id),
        Some(Key::Page(down, extend)) => page(ctx, memory, frame, down, extend),
        None => return false,
    }
    true
}

/// A Notepad window's procedure.
pub fn window_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let _utf8 = crate::win32::crt::PathText::utf8(ctx, memory.current_thread());
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            paint(ctx, memory, hwnd, hdc);
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_SIZE => {
            place(ctx, memory, hwnd);
            0
        }
        WM_SETFOCUS => {
            let edit = edit_of(ctx, hwnd);
            if edit != 0 {
                user::set_focus(ctx, memory, edit);
            }
            0
        }
        WM_INITMENUPOPUP => {
            sync_menu(ctx, memory, hwnd);
            0
        }
        WM_COMMAND => {
            if lparam != 0 && lparam == edit_of(ctx, hwnd) {
                if wparam >> 16 == EN_CHANGE {
                    changed(ctx, memory, hwnd);
                }
            } else {
                command(ctx, memory, hwnd, wparam & 0xFFFF);
            }
            0
        }
        WM_DROPFILES => {
            let buffer = user::scratch(ctx, 1040);
            let length = ui::call(ctx, memory, "SHELL32.dll", "DragQueryFileW", &[wparam, 0, buffer, 520]);
            let bytes = memory.read_bytes(buffer, 2 * length as usize).unwrap_or_default();
            user::free_scratch(ctx, buffer);
            ui::call(ctx, memory, "SHELL32.dll", "DragFinish", &[wparam]);
            let units: Vec<u16> = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
            let path = String::from_utf16_lossy(&units);
            if !path.is_empty() && may_discard(ctx, memory, hwnd) {
                load(ctx, memory, hwnd, &path);
            }
            0
        }
        WM_QUERYENDSESSION => u32::from(may_discard(ctx, memory, hwnd)),
        WM_CLOSE => {
            if may_discard(ctx, memory, hwnd) {
                user::destroy_window(ctx, memory, hwnd);
            }
            0
        }
        WM_DESTROY => {
            let pid = ctx.shared.borrow().pid;
            if let Some(state) = states().remove(&(pid, hwnd)) {
                if state.font != 0 {
                    ui::gdi32(ctx, memory, "DeleteObject", &[state.font]);
                }
            }
            ui::user32(ctx, memory, "PostQuitMessage", &[0]);
            0
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// `NOTEPAD.EXE`'s program: the window until it closes; the exit code.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let line = crate::win32::command_line_text(ctx, memory);
    let frame = match open(ctx, memory, command::arguments(&line)) {
        Ok(frame) => frame,
        Err(code) => return code,
    };
    let msg = user::scratch(ctx, 48);
    loop {
        let got = ui::user32(ctx, memory, "GetMessageW", &[msg, 0, 0, 0]);
        if got == 0 || got == u32::MAX {
            break;
        }
        let message = user::read_message(memory, msg);
        if !pretranslate(ctx, memory, frame, &message) {
            ui::user32(ctx, memory, "TranslateMessage", &[msg]);
            ui::user32(ctx, memory, "DispatchMessageW", &[msg]);
        }
        if is_window(ctx, frame) {
            caret_moved(ctx, frame);
        }
    }
    user::free_scratch(ctx, msg);
    0
}
