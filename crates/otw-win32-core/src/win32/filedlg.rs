//! The common file dialogs: GetOpenFileNameA/W and GetSaveFileNameA/W
//! (and through them the shell's IFileOpenDialog and IFileSaveDialog).
//!
//! The dialog works in Unicode whoever calls it, as Windows' comdlg32
//! does (#714): its title, its File name edit, the folder it shows, its
//! file list and its file types are UTF-16, so a name typed or listed
//! with characters past U+00FF (ż, €, й, an emoji) stays whole. A W caller
//! gets the path back in UTF-16; an A caller in its code page ('?' for a
//! character the code page lacks), never as truncated code units.
//!
//! Paths are UTF-8 inside OTW (#706): the folder listed and the path
//! chosen reach `crt` whole, and an A caller's paths are read and written
//! as its other A functions' are (`crt::read_path`, `crt::path_out`): in
//! the code page for the program's own call, in UTF-8 for OTW's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::controls;
use crate::win32::unicode;
use crate::win32::user::{self, CreateParams, WS_CHILD, WS_VISIBLE};
use crate::win32::x64::{View, OPENFILENAME};
use crate::win32::{read_cstr, write_cstr, ApiContext, GuestMemory};

/// The File name edit (edt1), the file list (lst1), the "Files in" line
/// (stc4), the file types (cmb1) and its label (stc2): Windows' ids.
pub const FILE_EDIT_ID: u32 = 1152;
pub const FILE_LIST_ID: u32 = 1120;
pub const FOLDER_ID: u32 = 1091;
pub const TYPE_ID: u32 = 1136;
const TYPE_LABEL_ID: u32 = 1089;

const WS_TABSTOP: u32 = 0x0001_0000;
const LBN_SELCHANGE: u32 = 1;
const LBN_DBLCLK: u32 = 2;
const CBN_SELCHANGE: u32 = 1;
const CB_SETCURSEL: u32 = 0x014E;
const CB_GETCURSEL: u32 = 0x0147;

/// What a program asks of an Open or Save As dialog (OPENFILENAME), its
/// strings as text: a W caller's whole, an A caller's through the code
/// page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub owner: u32,
    pub save: bool,
    /// Asked by GetOpenFileNameW / GetSaveFileNameW: the dialog's windows
    /// are Unicode ones (IsWindowUnicode).
    pub wide: bool,
    /// lpstrTitle; None: "Open" or "Save As".
    pub caption: Option<String>,
    /// lpstrFilter: (description, patterns) pairs.
    pub filter: Vec<(String, String)>,
    /// nFilterIndex, from 1 (0: the first).
    pub filter_index: u32,
    /// lpstrFile as it comes in: a name, or a path whose folder is shown.
    pub file: String,
    /// lpstrInitialDir.
    pub initial_dir: String,
    /// lpstrDefExt (without the dot).
    pub default_ext: String,
}

/// What the user chose: the whole path, and the file type in effect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub path: String,
    pub filter_index: u32,
}

/// A dialog's state while it is up.
#[derive(Clone, Debug, Default)]
struct State {
    /// The folder listed, as `C:\a\b` (`C:\` for the root).
    folder: String,
    filter: Vec<(String, String)>,
    filter_index: u32,
    /// Patterns the user typed in File name (`*.txt`), over the type's.
    typed_patterns: Option<String>,
    default_ext: String,
    /// The list's entries, as its items are: (name, a folder).
    entries: Vec<(String, bool)>,
    chosen: Option<String>,
}

/// The file dialogs up, by window.
#[derive(Debug, Default)]
struct Dialogs(std::collections::HashMap<u32, State>);

fn with_state<R>(ctx: &ApiContext, dialog: u32, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.get_mut(&dialog).map(f)
}

/// Whether `hwnd` is one of these dialogs.
pub fn is_file_dialog(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.ext.find::<Dialogs>().is_some_and(|d| d.0.contains_key(&hwnd))
}

// ── OPENFILENAME in and out ──────────────────────────────────────────────

/// GetOpenFileNameA/W and GetSaveFileNameA/W: the OPENFILENAME at `ofn`
/// (in the process's layout, its strings ANSI or UTF-16 as `wide` says)
/// shown as a dialog; TRUE and the chosen path written back, or FALSE.
pub fn get_file_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, ofn: u32, save: bool, wide: bool) -> u32 {
    let request = read_request(ctx, memory, ofn, save, wide);
    if std::env::var_os("OTW_TRACE_DIALOGS").is_some() {
        eprintln!("[comdlg] {} {request:?}", if save { "Save As" } else { "Open" });
    }
    let choice = run(ctx, memory, &request);
    if std::env::var_os("OTW_TRACE_DIALOGS").is_some() {
        eprintln!("[comdlg] chosen: {choice:?}");
    }
    match choice {
        Some(choice) => u32::from(write_choice(ctx, memory, ofn, wide, &choice)),
        None => 0,
    }
}

/// A string field of an OPENFILENAME: ANSI through the code page, or
/// UTF-16 whole.
fn read_text(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    if va == 0 {
        String::new()
    } else if wide {
        String::from_utf16_lossy(&unicode::read_wstr(memory, va))
    } else {
        unicode::ansi_to_string(&read_cstr(memory, va))
    }
}

/// A path field of an OPENFILENAME: UTF-16 whole, or an A caller's as
/// its A file functions take it (`crt::read_path`: the code page for the
/// program's call, UTF-8 for OTW's own, #706).
fn read_path_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    if va == 0 {
        String::new()
    } else if wide {
        String::from_utf16_lossy(&unicode::read_wstr(memory, va))
    } else {
        String::from_utf8_lossy(&crate::win32::crt::read_path(ctx, memory, va)).into_owned()
    }
}

/// lpstrFilter: NUL-terminated strings ending with an empty one, read in
/// (description, patterns) pairs.
fn read_filter(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<(String, String)> {
    let mut strings = Vec::new();
    let mut cursor = va;
    while cursor != 0 && strings.len() < 64 {
        let (text, size) = if wide {
            let units = unicode::read_wstr(memory, cursor);
            (String::from_utf16_lossy(&units), units.len() as u32 * 2 + 2)
        } else {
            let bytes = read_cstr(memory, cursor);
            (unicode::ansi_to_string(&bytes), bytes.len() as u32 + 1)
        };
        if text.is_empty() {
            break;
        }
        strings.push(text);
        cursor += size;
    }
    strings.chunks(2).map(|pair| (pair[0].clone(), pair.get(1).cloned().unwrap_or_default())).collect()
}

/// The request an OPENFILENAME(A or W) makes.
pub fn read_request(ctx: &ApiContext, memory: &mut dyn GuestMemory, ofn: u32, save: bool, wide: bool) -> Request {
    let view = View::new(memory, &OPENFILENAME, ofn);
    let field = |memory: &mut dyn GuestMemory, index: usize| view.get32(memory, index);
    let (owner, filter, filter_index, file, title, initial_dir, default_ext) =
        (field(memory, 1), field(memory, 3), field(memory, 6), field(memory, 7), field(memory, 12), field(memory, 11), field(memory, 16));
    Request {
        owner,
        save,
        wide,
        caption: (title != 0).then(|| read_text(memory, title, wide)).filter(|t| !t.is_empty()),
        filter: if filter != 0 { read_filter(memory, filter, wide) } else { Vec::new() },
        filter_index,
        file: read_path_text(ctx, memory, file, wide),
        initial_dir: read_path_text(ctx, memory, initial_dir, wide),
        default_ext: read_path_text(ctx, memory, default_ext, wide),
    }
}

/// Where in `path` (its units, or bytes) the file name starts and its
/// extension (past the dot; the end if it has none): nFileOffset and
/// nFileExtension.
fn name_offsets<T: Copy + Into<u32>>(path: &[T]) -> (usize, usize) {
    let name = path.iter().rposition(|&c| c.into() == u32::from(b'\\') || c.into() == u32::from(b'/')).map_or(0, |p| p + 1);
    let ext = path.iter().rposition(|&c| c.into() == u32::from(b'.')).filter(|&p| p >= name).map_or(path.len(), |p| p + 1);
    (name, ext)
}

/// Write the user's choice into the OPENFILENAME: lpstrFile (the whole
/// path), lpstrFileTitle (its name), nFileOffset, nFileExtension and
/// nFilterIndex, in characters of the caller's kind (an A caller's path
/// as its A file functions give one, `crt::path_out`). False when
/// lpstrFile is too small (the path is not written).
pub fn write_choice(ctx: &ApiContext, memory: &mut dyn GuestMemory, ofn: u32, wide: bool, choice: &Choice) -> bool {
    let view = View::new(memory, &OPENFILENAME, ofn);
    let (file, max_file, title, max_title) = (view.get32(memory, 7), view.get32(memory, 8), view.get32(memory, 9), view.get32(memory, 10));
    if file == 0 {
        return false;
    }
    let ((name, ext), length) = if wide {
        let units: Vec<u16> = choice.path.encode_utf16().collect();
        if units.len() + 1 > max_file as usize {
            return false;
        }
        unicode::write_wide(memory, file, &units, true);
        if title != 0 && max_title > 0 {
            let (name, _) = name_offsets(&units);
            let name = &units[name..];
            unicode::write_wide(memory, title, &name[..name.len().min(max_title as usize - 1)], true);
        }
        (name_offsets(&units), units.len())
    } else {
        let bytes = crate::win32::crt::path_out(ctx, memory, choice.path.as_bytes());
        if bytes.len() + 1 > max_file as usize {
            return false;
        }
        let _ = write_cstr(memory, file, &bytes);
        if title != 0 && max_title > 0 {
            let (name, _) = name_offsets(&bytes);
            let name = &bytes[name..];
            let _ = write_cstr(memory, title, &name[..name.len().min(max_title as usize - 1)]);
        }
        (name_offsets(&bytes), bytes.len())
    };
    let _ = length;
    view.set(memory, 14, name as u32);
    view.set(memory, 15, ext as u32);
    if choice.filter_index != 0 {
        view.set(memory, 6, choice.filter_index);
    }
    true
}

// ── Paths ────────────────────────────────────────────────────────────────

/// `name` (a name, a relative path, `\x`, `D:\x`) in `folder`, made
/// whole: `X:\a\b`, `.` and `..` gone (never above the drive's root).
pub fn join(folder: &str, name: &str) -> String {
    let name = name.replace('/', "\\");
    let drive_of = |path: &str| -> Option<char> {
        let mut chars = path.chars();
        match (chars.next(), chars.next()) {
            (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => Some(letter.to_ascii_uppercase()),
            _ => None,
        }
    };
    let (drive, rest): (char, String) = match drive_of(&name) {
        Some(letter) => (letter, name[2..].to_string()),
        None => {
            let drive = drive_of(folder).unwrap_or('C');
            if name.starts_with('\\') {
                (drive, name.clone())
            } else {
                let below = folder.get(2..).filter(|_| drive_of(folder).is_some()).unwrap_or(folder);
                (drive, format!("{below}\\{name}"))
            }
        }
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('\\').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            parts.pop();
        } else {
            parts.push(part);
        }
    }
    format!("{drive}:\\{}", parts.join("\\"))
}

/// The folder a path names its file in (None: a bare name).
fn folder_of(path: &str) -> Option<&str> {
    let cut = path.rfind(['\\', '/'])?;
    Some(if cut == 2 && path.as_bytes().get(1) == Some(&b':') { &path[..3] } else { &path[..cut] })
}

/// The last component of a path.
fn file_part(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Whether `name` matches the wildcard `pattern` (`*`, `?`), without
/// case; `*.*` and `*` match every name, a dot or none.
pub fn pattern_matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.trim().chars().flat_map(char::to_lowercase).collect();
    let name: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    if pattern == ['*', '.', '*'] || pattern == ['*'] {
        return true;
    }
    // Greedy match with backtracking to the last star.
    let (mut p, mut n, mut star, mut mark) = (0, 0, None, 0);
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = n;
            p += 1;
        } else if let Some(s) = star {
            p = s + 1;
            mark += 1;
            n = mark;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// The patterns in effect: typed ones, else the chosen type's (`*.*`
/// without a filter).
fn patterns(state: &State) -> Vec<String> {
    let list = state.typed_patterns.clone().unwrap_or_else(|| {
        let index = (state.filter_index.max(1) as usize - 1).min(state.filter.len().saturating_sub(1));
        state.filter.get(index).map(|(_, p)| p.clone()).unwrap_or_else(|| "*.*".into())
    });
    list.split(';').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

/// The host folder behind a guest one.
fn host_folder(ctx: &ApiContext, folder: &str) -> Option<std::path::PathBuf> {
    crate::win32::crt::host_path_in(ctx, folder.as_bytes())
}

/// Whether `path` is a folder.
fn is_folder(ctx: &ApiContext, path: &str) -> bool {
    host_folder(ctx, path).is_some_and(|p| p.is_dir())
}

/// What the list shows for `folder`: `..` (below a drive's root), its
/// folders, then its files that match `patterns`, each kind in name order
/// without case. Names as the drive keeps them, whole (UTF-8 on the host,
/// UTF-16 here).
fn folder_entries(ctx: &ApiContext, folder: &str, patterns: &[String]) -> Vec<(String, bool)> {
    let mut folders = Vec::new();
    let mut files = Vec::new();
    if let Some(Ok(entries)) = host_folder(ctx, folder).map(|p| std::fs::read_dir(p)) {
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(name),
                Ok(kind) if kind.is_file() && patterns.iter().any(|p| pattern_matches(p, &name)) => files.push(name),
                _ => {}
            }
        }
    }
    folders.sort_by_cached_key(|n| sort_key(n));
    files.sort_by_cached_key(|n| sort_key(n));
    let up = (folder.trim_end_matches('\\').len() > 2).then(|| ("..".to_string(), true));
    up.into_iter().chain(folders.into_iter().map(|n| (n, true))).chain(files.into_iter().map(|n| (n, false))).collect()
}

/// A name's place in the list, roughly as Windows sorts names: without
/// case, a letter with a diacritic beside its base letter (Ćma after
/// Cebula, before Dom; not after z, as code points would put it), then
/// by the letters themselves.
fn sort_key(name: &str) -> (String, String) {
    let lower = name.to_lowercase();
    let base = lower
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ą' | 'ă' | 'ā' => 'a',
            'ć' | 'č' | 'ç' => 'c',
            'ď' | 'đ' => 'd',
            'é' | 'è' | 'ê' | 'ë' | 'ę' | 'ě' | 'ē' => 'e',
            'ğ' => 'g',
            'í' | 'ì' | 'î' | 'ï' | 'ı' | 'ī' => 'i',
            'ł' | 'ľ' | 'ĺ' => 'l',
            'ń' | 'ñ' | 'ň' => 'n',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ő' | 'ō' => 'o',
            'ř' | 'ŕ' => 'r',
            'ś' | 'š' | 'ş' | 'ș' => 's',
            'ť' | 'ţ' | 'ț' => 't',
            'ú' | 'ù' | 'û' | 'ü' | 'ů' | 'ű' | 'ū' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            other => other,
        })
        .collect();
    (base, lower)
}

/// An entry as the list shows it: a folder in brackets.
fn shown(entry: &(String, bool)) -> String {
    if entry.1 {
        format!("[{}]", entry.0)
    } else {
        entry.0.clone()
    }
}

// ── The dialog ───────────────────────────────────────────────────────────

/// Show the dialog for `request` and wait for the user: the chosen path,
/// or None (cancelled, or no one to ask).
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request) -> Option<Choice> {
    if !user::interactive(ctx, memory) {
        return None;
    }
    let owner_top = if request.owner != 0 {
        ctx.shared.borrow().gui.top_level_for(request.owner).unwrap_or(request.owner)
    } else {
        ctx.shared.borrow().gui.active_hwnd
    };
    let (dialog, edit) = open(ctx, memory, request, owner_top)?;
    user::show_window(ctx, memory, dialog, 5);
    user::set_focus(ctx, memory, edit);
    let result = controls::run_modal_keep(ctx, memory, dialog, owner_top);
    let choice = finish(ctx, dialog);
    user::destroy_window(ctx, memory, dialog);
    if owner_top != 0 && user::is_window(ctx, owner_top) {
        user::activate(ctx, memory, owner_top, 1);
    }
    choice.filter(|_| result == 1)
}

/// The text of a window as UTF-16 for `CreateParams`: the ANSI form a
/// unit a byte, and the units.
fn titled(text: &str) -> (Vec<u8>, Option<Vec<u16>>) {
    let units: Vec<u16> = text.encode_utf16().collect();
    (unicode::ansi_per_unit(&units), Some(units))
}

/// Make the dialog (not shown yet): its window and its File name edit.
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request, owner_top: u32) -> Option<(u32, u32)> {
    let caption = request.caption.clone().unwrap_or_else(|| if request.save { "Save As" } else { "Open" }.into());
    // The folder shown: the one lpstrFile names, else lpstrInitialDir,
    // else C:\; the name in File name.
    let named = folder_of(&request.file).filter(|f| !f.is_empty()).map(str::to_string);
    let folder = named
        .or_else(|| (!request.initial_dir.is_empty()).then(|| request.initial_dir.clone()))
        .map(|f| join("C:\\", &f))
        .filter(|f| is_folder(ctx, f))
        .unwrap_or_else(|| "C:\\".into());
    let name = file_part(&request.file).to_string();

    let style = user::WS_POPUP | user::WS_CAPTION | user::WS_SYSMENU | user::WS_DLGFRAME;
    let (cw, ch) = (350, 292);
    let (l, t, r, b) = user::nc_insets_for(style, user::WS_EX_DLGMODALFRAME, false);
    let (sw, sh) = ctx.shared.borrow().gui.screen;
    let (w, h) = (cw + l + r, ch + t + b);
    let (title, title_wide) = titled(&caption);
    let dialog = user::create_window(
        ctx,
        memory,
        CreateParams {
            ex_style: user::WS_EX_DLGMODALFRAME,
            class: "#32770".into(),
            title,
            title_wide,
            style,
            x: ((sw - w) / 2).max(0),
            y: ((sh - h) / 2).max(0),
            width: w,
            height: h,
            parent: owner_top,
            wide: request.wide,
            ..CreateParams::default()
        },
    );
    if dialog == 0 {
        return None;
    }
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
        window.extra.resize(12, 0);
    }
    let state = State {
        folder: folder.clone(),
        filter: request.filter.clone(),
        filter_index: request.filter_index.clamp(1, request.filter.len().max(1) as u32),
        default_ext: request.default_ext.trim_start_matches('.').to_string(),
        ..State::default()
    };
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.insert(dialog, state);
    let child = |memory: &mut dyn GuestMemory, class: &str, text: &str, style: u32, (x, y, width, height): (i32, i32, i32, i32), id: u32| {
        let (title, title_wide) = titled(text);
        user::create_window(
            ctx,
            memory,
            CreateParams {
                ex_style: if class == "Edit" || class == "ListBox" { user::WS_EX_CLIENTEDGE } else { 0 },
                class: class.into(),
                title,
                title_wide,
                style: WS_CHILD | WS_VISIBLE | style,
                x,
                y,
                width,
                height,
                parent: dialog,
                menu: id,
                wide: request.wide,
                ..CreateParams::default()
            },
        )
    };
    child(memory, "Static", "File &name:", 0, (12, 12, 236, 16), 0xFFFF);
    let edit = child(memory, "Edit", &name, WS_TABSTOP | 0x80, (12, 30, 236, 22), FILE_EDIT_ID);
    // SS_NOPREFIX | SS_PATHELLIPSIS-ish: a folder's name is no mnemonic.
    child(memory, "Static", &format!("Files in {folder}"), 0x80, (12, 60, 236, 16), FOLDER_ID);
    child(memory, "ListBox", "", WS_TABSTOP | 0x1 | user::WS_VSCROLL, (12, 78, 236, 152), FILE_LIST_ID);
    let label = if request.save { "Save as &type:" } else { "Files of &type:" };
    child(memory, "Static", label, 0, (12, 238, 236, 16), TYPE_LABEL_ID);
    // CBS_DROPDOWNLIST | WS_VSCROLL.
    let types = child(memory, "ComboBox", "", WS_TABSTOP | 0x3 | user::WS_VSCROLL, (12, 256, 236, 160), TYPE_ID);
    child(memory, "Button", if request.save { "&Save" } else { "&Open" }, WS_TABSTOP | 1, (262, 30, 75, 23), 1);
    child(memory, "Button", "Cancel", WS_TABSTOP, (262, 60, 75, 23), 2);
    let index = with_state(ctx, dialog, |s| s.filter_index).unwrap_or(1);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(types) {
        window.control.items = request.filter.iter().map(|(d, _)| controls::list_item(d.encode_utf16().collect(), 0)).collect();
    }
    if !request.filter.is_empty() {
        user::send(ctx, memory, types, CB_SETCURSEL, index - 1, 0);
    }
    fill_list(ctx, dialog);
    controls::use_shell_font(ctx, dialog);
    Some((dialog, edit))
}

/// List the folder the dialog is in, and say which it is.
fn fill_list(ctx: &ApiContext, dialog: u32) {
    let Some((folder, patterns)) = with_state(ctx, dialog, |s| (s.folder.clone(), patterns(s))) else {
        return;
    };
    let entries = folder_entries(ctx, &folder, &patterns);
    let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(list) {
        window.control.items = entries.iter().map(|e| controls::list_item(shown(e).encode_utf16().collect(), u32::from(e.1))).collect();
        window.control.selected = -1;
        window.control.top = 0;
    }
    with_state(ctx, dialog, |s| s.entries = entries);
    let label = controls::dialog_item_of(ctx, dialog, FOLDER_ID);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(label) {
        window.title = format!("Files in {folder}");
    }
    for hwnd in [list, label] {
        user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
    }
}

/// Go into `folder`: list it, File name emptied.
fn enter_folder(ctx: &ApiContext, dialog: u32, folder: String) {
    with_state(ctx, dialog, |s| {
        s.folder = folder;
        s.typed_patterns = None;
    });
    set_file_name(ctx, dialog, "");
    fill_list(ctx, dialog);
}

/// What File name holds, as text.
pub fn file_name(ctx: &ApiContext, dialog: u32) -> String {
    let edit = controls::dialog_item_of(ctx, dialog, FILE_EDIT_ID);
    ctx.shared.borrow().gui.window(edit).map(|w| String::from_utf16_lossy(&controls::edit_units(w))).unwrap_or_default()
}

fn set_file_name(ctx: &ApiContext, dialog: u32, text: &str) {
    let edit = controls::dialog_item_of(ctx, dialog, FILE_EDIT_ID);
    controls::edit_set_text(ctx, edit, text.encode_utf16().collect());
    user::invalidate(&mut ctx.shared.borrow_mut().gui, edit, None, true, false);
}

/// The entry selected in the list.
fn selected_entry(ctx: &ApiContext, dialog: u32) -> Option<(String, bool)> {
    let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    let selected = ctx.shared.borrow().gui.window(list).map(|w| w.control.selected)?;
    let index = usize::try_from(selected).ok()?;
    with_state(ctx, dialog, |s| s.entries.get(index).cloned()).flatten()
}

/// A WM_COMMAND to the dialog from one of its controls.
pub fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) {
    match (id, code) {
        (1, _) => accept(ctx, dialog),
        (2, _) => controls::end_dialog_with(ctx, dialog, 2),
        (FILE_LIST_ID, LBN_SELCHANGE) => {
            if let Some((name, false)) = selected_entry(ctx, dialog) {
                set_file_name(ctx, dialog, &name);
            }
        }
        (FILE_LIST_ID, LBN_DBLCLK) => match selected_entry(ctx, dialog) {
            Some((name, true)) => {
                let folder = with_state(ctx, dialog, |s| s.folder.clone()).unwrap_or_default();
                enter_folder(ctx, dialog, join(&folder, &name));
            }
            Some((name, false)) => {
                set_file_name(ctx, dialog, &name);
                accept(ctx, dialog);
            }
            None => {}
        },
        (TYPE_ID, CBN_SELCHANGE) => {
            let types = controls::dialog_item_of(ctx, dialog, TYPE_ID);
            let index = user::send(ctx, memory, types, CB_GETCURSEL, 0, 0);
            if index != u32::MAX {
                with_state(ctx, dialog, |s| {
                    s.filter_index = index + 1;
                    s.typed_patterns = None;
                });
                fill_list(ctx, dialog);
            }
        }
        _ => {}
    }
}

/// Open / Save, or Enter: what File name says is chosen; a folder is
/// gone into, wildcards list what they match, nothing typed opens the
/// selected folder.
pub fn accept(ctx: &ApiContext, dialog: u32) {
    let typed = file_name(ctx, dialog);
    let typed = typed.trim().trim_matches('"').trim();
    let Some(folder) = with_state(ctx, dialog, |s| s.folder.clone()) else {
        return;
    };
    if typed.is_empty() {
        if let Some((name, true)) = selected_entry(ctx, dialog) {
            enter_folder(ctx, dialog, join(&folder, &name));
        }
        return;
    }
    if typed.contains(['*', '?']) {
        let (place, patterns) = match folder_of(typed) {
            Some(place) => (Some(join(&folder, place)), file_part(typed).to_string()),
            None => (None, typed.to_string()),
        };
        with_state(ctx, dialog, |s| {
            if let Some(place) = place {
                s.folder = place;
            }
            s.typed_patterns = Some(patterns);
        });
        fill_list(ctx, dialog);
        return;
    }
    let mut path = join(&folder, typed);
    if is_folder(ctx, &path) {
        enter_folder(ctx, dialog, path);
        return;
    }
    let default_ext = with_state(ctx, dialog, |s| s.default_ext.clone()).unwrap_or_default();
    if !default_ext.is_empty() && !file_part(&path).contains('.') {
        path = format!("{path}.{default_ext}");
    }
    with_state(ctx, dialog, |s| s.chosen = Some(path));
    controls::end_dialog_with(ctx, dialog, 1);
}

/// The dialog's outcome, its state let go: the path chosen, if one was.
pub fn finish(ctx: &ApiContext, dialog: u32) -> Option<Choice> {
    let state = ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.remove(&dialog)?;
    let filter_index = if state.filter.is_empty() { 0 } else { state.filter_index };
    state.chosen.map(|path| Choice { path, filter_index })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn names_join_their_folder_whole() {
        assert_eq!(join("C:\\", "a.txt"), "C:\\a.txt");
        assert_eq!(join("C:\\Users\\admin", "Zażółć 😀.txt"), "C:\\Users\\admin\\Zażółć 😀.txt");
        assert_eq!(join("C:\\Users\\admin", "..\\x"), "C:\\Users\\x");
        assert_eq!(join("C:\\Users", "..\\..\\.."), "C:\\");
        assert_eq!(join("C:\\Users", "\\WINDOWS"), "C:\\WINDOWS");
        assert_eq!(join("C:\\Users", "d:/x/./y"), "D:\\x\\y");
        assert_eq!(join("D:\\a", "b"), "D:\\a\\b");
    }

    #[test]
    fn wildcards_match_without_case_and_beyond_ascii() {
        assert!(pattern_matches("*.txt", "Zażółć.TXT"));
        assert!(pattern_matches("*.*", "README"));
        assert!(pattern_matches("*", "a.b"));
        assert!(pattern_matches("Ż*.txt", "żółw.txt"));
        assert!(pattern_matches("a?c.*", "abc.d"));
        assert!(!pattern_matches("*.txt", "a.txt.bak"));
        assert!(!pattern_matches("*.bmp", "a.txt"));
    }

    #[test]
    fn names_sort_with_their_letters_beside_the_base_letters() {
        let mut names = vec!["zwykły", "Ćma", "Dom", "cebula", "Łódź", "Lato", "ala", "Ąb"];
        names.sort_by_cached_key(|n| sort_key(n));
        assert_eq!(names, ["Ąb", "ala", "cebula", "Ćma", "Dom", "Lato", "Łódź", "zwykły"]);
    }

    #[test]
    fn offsets_count_characters_of_the_callers_kind() {
        let units: Vec<u16> = "C:\\Zażółć 😀.txt".encode_utf16().collect();
        // The emoji is two units: the extension starts after it.
        assert_eq!(name_offsets(&units), (3, 13));
        assert_eq!(name_offsets(b"C:\\a\\name"), (5, 9));
        assert_eq!(name_offsets(b"C:\\a.d\\name"), (7, 11), "a dot in a folder is no extension");
    }

    /// Memory anywhere, made as it is written, of a 32- or 64-bit process.
    struct Memory {
        bytes: std::collections::BTreeMap<u32, u8>,
        ptr: u32,
    }

    impl Memory {
        fn new(ptr: u32) -> Self {
            Memory { bytes: Default::default(), ptr }
        }
    }

    impl GuestMemory for Memory {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            self.ptr
        }
    }

    /// The built-in window procedures and classes, a screen, and drive
    /// C: a folder of the test's own.
    fn context() -> (ApiContext, crate::win32::crt::TestDir) {
        let drive = crate::win32::crt::TestDir::drive("filedlg");
        let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        std::fs::create_dir_all(drive.join("Dokumenty/Żółw")).unwrap();
        for name in ["Zażółć gęślą.txt", "notatki.TXT", "obraz.bmp", "Żaba.txt"] {
            std::fs::write(drive.join("Dokumenty").join(name), b"x").unwrap();
        }
        (ctx, drive)
    }

    const OFN: u32 = 0x1_0000;
    const FILE: u32 = 0x2_0000;
    const TITLE: u32 = 0x2_1000;
    const STRINGS: u32 = 0x3_0000;

    /// Text in the caller's form: UTF-16 or the code page, NUL-ended.
    fn encoded(text: &str, wide: bool) -> Vec<u8> {
        if wide {
            text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
        } else {
            [unicode::string_to_ansi(text), vec![0]].concat()
        }
    }

    /// An OPENFILENAME(A or W) at OFN: a filter of text files and all
    /// files, the type `index`, lpstrFile holding `file` (room for 260
    /// characters), lpstrFileTitle (room for 64), `folder` as
    /// lpstrInitialDir, "txt" as lpstrDefExt.
    fn ofn(memory: &mut Memory, wide: bool, file: &str, folder: &str, index: u32) {
        let view = View::new(memory, &OPENFILENAME, OFN);
        let size = OPENFILENAME.size(memory.ptr == 8);
        memory.write_bytes(OFN, &vec![0; size as usize]);
        view.set(memory, 0, size);
        let mut at = STRINGS;
        let mut put = |memory: &mut Memory, bytes: Vec<u8>| {
            let va = at;
            memory.write_bytes(va, &bytes);
            at += bytes.len() as u32 + 16;
            va
        };
        let filter: Vec<u8> = ["Pliki tekstowe — ż", "*.txt", "Wszystkie pliki", "*.*", ""].iter().flat_map(|t| encoded(t, wide)).collect();
        let filter = put(memory, filter);
        view.set(memory, 3, filter);
        view.set(memory, 6, index);
        memory.write_bytes(FILE, &encoded(file, wide));
        view.set(memory, 7, FILE);
        view.set(memory, 8, 260);
        view.set(memory, 9, TITLE);
        view.set(memory, 10, 64);
        let folder = put(memory, encoded(folder, wide));
        view.set(memory, 11, folder);
        let ext = put(memory, encoded("txt", wide));
        view.set(memory, 16, ext);
    }

    fn read_back(memory: &mut Memory, va: u32, wide: bool) -> String {
        read_text(memory, va, wide)
    }

    /// Typed keys (each character a unit, as the keyboard gives them),
    /// then Enter; a script step keeps the dialog waiting for them.
    fn type_and_enter(ctx: &ApiContext, text: &str) {
        let mut shared = ctx.shared.borrow_mut();
        for unit in text.encode_utf16() {
            shared.gui.input.push_back(crate::win32::RawInput::Key { vk: 0, down: true, ch: Some(u32::from(unit)) });
            shared.gui.input.push_back(crate::win32::RawInput::Key { vk: 0, down: false, ch: None });
        }
        shared.gui.input.push_back(crate::win32::RawInput::Key { vk: 0x0D, down: true, ch: Some(13) });
        shared.gui.input.push_back(crate::win32::RawInput::Key { vk: 0x0D, down: false, ch: None });
        shared.gui.script = Some(["t 30"].map(String::from).into());
    }

    /// #714: characters past U+00FF typed into File name (€, ż, й, an
    /// emoji's surrogate pair) come back whole from GetSaveFileNameW, in
    /// the folder lpstrInitialDir names, with lpstrDefExt, its offsets in
    /// UTF-16 units; GetSaveFileNameA gets them in the code page (€ is
    /// 0x80, what it lacks '?'), its offsets in bytes. 32 and 64-bit.
    #[test]
    fn a_typed_name_comes_back_whole_to_a_w_caller_and_in_the_code_page_to_an_a_caller() {
        for ptr in [4, 8] {
            for wide in [true, false] {
                let (ctx, _drive) = context();
                let mut memory = Memory::new(ptr);
                ofn(&mut memory, wide, "", "C:\\Dokumenty", 1);
                type_and_enter(&ctx, "€żй😀");
                assert_eq!(get_file_name(&ctx, &mut memory, OFN, true, wide), 1, "ptr {ptr} wide {wide}");
                let view = View::new(&memory, &OPENFILENAME, OFN);
                let path = read_back(&mut memory, FILE, wide);
                let title = read_back(&mut memory, TITLE, wide);
                let offsets = (view.get32(&mut memory, 14), view.get32(&mut memory, 15));
                if wide {
                    assert_eq!(path, "C:\\Dokumenty\\€żй😀.txt", "ptr {ptr}");
                    assert_eq!(title, "€żй😀.txt");
                    assert_eq!(offsets, (13, 19), "UTF-16 units: the emoji is two");
                } else {
                    // Through the code page: what it lacks (ż, й, each
                    // half of the emoji) is '?', never a unit's low byte
                    // (ż's 0x7C '|', й's 0x39 '9').
                    let bytes = memory.read_bytes(FILE, 23).unwrap();
                    assert_eq!(bytes, [unicode::string_to_ansi("C:\\Dokumenty\\€żй😀.txt"), vec![0]].concat(), "ptr {ptr}");
                    assert_eq!(&bytes[14..18], b"????", "ptr {ptr}");
                    assert_eq!(offsets, (13, 19));
                }
            }
        }
    }

    /// The dialog is a Unicode window for a W caller (IsWindowUnicode),
    /// its title and file types whole; it lists the folder lpstrFile
    /// names (its Polish names whole, folders first, `..` above them,
    /// the files of the type chosen); File name holds the name.
    #[test]
    fn the_dialog_lists_a_folders_unicode_names_and_shows_its_types() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        let request = Request {
            wide: true,
            caption: Some("Zapisz jako — ż".into()),
            filter: vec![("Pliki tekstowe — ż".into(), "*.txt".into()), ("Wszystkie".into(), "*.*".into())],
            filter_index: 1,
            file: "C:\\Dokumenty\\Zażółć 😀.txt".into(),
            save: true,
            ..Request::default()
        };
        let (dialog, edit) = open(&ctx, &mut memory, &request, 0).unwrap();
        let window = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
        assert_eq!(window(dialog).title, "Zapisz jako — ż");
        assert!(crate::win32::misc::is_window_unicode(&ctx, dialog));
        assert!(crate::win32::misc::is_window_unicode(&ctx, edit));
        assert_eq!(file_name(&ctx, dialog), "Zażółć 😀.txt");
        let items = |id: u32| -> Vec<String> {
            let list = controls::dialog_item_of(&ctx, dialog, id);
            window(list).control.items.iter().map(|item| String::from_utf16_lossy(&controls::item_units(item))).collect()
        };
        assert_eq!(items(FILE_LIST_ID), ["[..]", "[Żółw]", "notatki.TXT", "Żaba.txt", "Zażółć gęślą.txt"], "Ż beside Z, not after it");
        assert_eq!(items(TYPE_ID), ["Pliki tekstowe — ż", "Wszystkie"]);
        assert_eq!(window(controls::dialog_item_of(&ctx, dialog, FOLDER_ID)).title, "Files in C:\\Dokumenty");

        // Another type lists every file; choosing one puts its name in
        // File name.
        let types = controls::dialog_item_of(&ctx, dialog, TYPE_ID);
        user::send(&ctx, &mut memory, types, CB_SETCURSEL, 1, 0);
        command(&ctx, &mut memory, dialog, TYPE_ID, CBN_SELCHANGE);
        assert_eq!(items(FILE_LIST_ID), ["[..]", "[Żółw]", "notatki.TXT", "obraz.bmp", "Żaba.txt", "Zażółć gęślą.txt"]);
        let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
            w.control.selected = 5;
        }
        command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_SELCHANGE);
        assert_eq!(file_name(&ctx, dialog), "Zażółć gęślą.txt");

        // A folder's name typed goes into it; `..` back up.
        set_file_name(&ctx, dialog, "Żółw");
        accept(&ctx, dialog);
        assert_eq!(window(controls::dialog_item_of(&ctx, dialog, FOLDER_ID)).title, "Files in C:\\Dokumenty\\Żółw");
        assert_eq!(items(FILE_LIST_ID), ["[..]"]);
        assert_eq!(file_name(&ctx, dialog), "");
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
            w.control.selected = 0;
        }
        command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_DBLCLK);
        assert_eq!(window(controls::dialog_item_of(&ctx, dialog, FOLDER_ID)).title, "Files in C:\\Dokumenty");

        // Wildcards list what they match.
        set_file_name(&ctx, dialog, "ż*");
        accept(&ctx, dialog);
        assert_eq!(items(FILE_LIST_ID), ["[..]", "[Żółw]", "Żaba.txt"]);

        // A name is chosen, with the type in effect.
        set_file_name(&ctx, dialog, "Nowy plik — ł");
        accept(&ctx, dialog);
        assert_eq!(window(dialog).dlg_result, Some(1));
        assert_eq!(finish(&ctx, dialog), Some(Choice { path: "C:\\Dokumenty\\Nowy plik — ł".into(), filter_index: 2 }), "no lpstrDefExt");
        assert!(!is_file_dialog(&ctx, dialog));
    }

    /// An A caller's strings come through the code page: its title,
    /// filter and the name lpstrFile holds; the dialog's windows are
    /// ANSI ones.
    #[test]
    fn an_a_callers_request_is_read_through_the_code_page() {
        let ctx = ApiContext::default();
        for ptr in [4, 8] {
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, false, "C:\\Dokumenty\\caf\u{e9}.txt", "C:\\", 2);
            let request = read_request(&ctx, &mut memory, OFN, false, false);
            assert_eq!(request.file, "C:\\Dokumenty\\café.txt");
            assert_eq!(request.filter, [("Pliki tekstowe — ?".to_string(), "*.txt".to_string()), ("Wszystkie pliki".into(), "*.*".into())]);
            assert_eq!((request.filter_index, request.default_ext.as_str(), request.wide), (2, "txt", false));
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, true, "C:\\Dokumenty\\Zażółć 😀.txt", "C:\\", 1);
            let request = read_request(&ctx, &mut memory, OFN, true, true);
            assert_eq!(request.file, "C:\\Dokumenty\\Zażółć 😀.txt");
            assert_eq!(request.filter[0].0, "Pliki tekstowe — ż");
        }
    }

    /// #706: GetOpenFileNameA called by OTW's own code (its paths UTF-8,
    /// as a W function's reach their A code) takes lpstrFile in UTF-8
    /// and gives the path back in UTF-8, whole, its offsets in its bytes;
    /// the program's own call keeps the code page.
    #[test]
    fn an_a_call_of_otws_own_takes_and_gives_its_paths_in_utf8() {
        let ctx = ApiContext::default();
        for ptr in [4, 8] {
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, false, "", "", 1);
            let view = View::new(&memory, &OPENFILENAME, OFN);
            let _ = write_cstr(&mut memory, FILE, "C:\\Żółw\\漢字.txt".as_bytes());
            let thread = memory.current_thread();
            let path = "C:\\Dokumenty\\Zażółć 🐢.txt";
            {
                let _utf8 = crate::win32::crt::PathText::utf8(&ctx, thread);
                assert_eq!(read_request(&ctx, &mut memory, OFN, false, false).file, "C:\\Żółw\\漢字.txt");
                assert!(write_choice(&ctx, &mut memory, OFN, false, &Choice { path: path.into(), filter_index: 1 }));
                assert_eq!(read_cstr(&mut memory, FILE), path.as_bytes());
                let name = path.len() - "Zażółć 🐢.txt".len();
                assert_eq!((view.get32(&mut memory, 14), view.get32(&mut memory, 15)), (name as u32, path.len() as u32 - 3), "offsets in its bytes");
            }
            assert!(write_choice(&ctx, &mut memory, OFN, false, &Choice { path: path.into(), filter_index: 1 }));
            assert_eq!(read_cstr(&mut memory, FILE), unicode::string_to_ansi(path), "the program's call: the code page");
        }
    }

    /// #706 (#714): a name typed with characters past the code page is the
    /// dialog's answer whole, not its '?'s or its low bytes; a name picked
    /// from the list is the file's own, whole, whoever asked.
    #[test]
    fn the_file_dialog_answers_the_name_typed_or_picked_whole() {
        for wide in [true, false] {
            let (ctx, _drive) = context();
            let mut memory = Memory::new(4);
            let request = Request {
                wide,
                filter: vec![("Wszystkie".into(), "*.*".into())],
                filter_index: 1,
                initial_dir: "C:\\Dokumenty".into(),
                ..Request::default()
            };
            let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
            set_file_name(&ctx, dialog, "Zażółć 漢字.txt");
            accept(&ctx, dialog);
            assert_eq!(finish(&ctx, dialog).map(|c| c.path), Some("C:\\Dokumenty\\Zażółć 漢字.txt".into()), "wide {wide}");

            let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
            let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
            let at = with_state(&ctx, dialog, |s| s.entries.iter().position(|(n, _)| n == "Zażółć gęślą.txt")).flatten().unwrap();
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
                w.control.selected = at as i32;
            }
            command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_DBLCLK);
            assert_eq!(finish(&ctx, dialog).map(|c| c.path), Some("C:\\Dokumenty\\Zażółć gęślą.txt".into()), "wide {wide}");
        }
    }

    /// #706: nFileOffset and nFileExtension count characters of the W
    /// path (an emoji two), not its UTF-8 bytes.
    #[test]
    fn a_file_dialog_names_offsets_are_in_utf16_units() {
        let path = crate::win32::crt::path_wide("C:\\Zażółć 🐢\\漢字.txt".as_bytes());
        assert_eq!(name_offsets(&path), (13, 16));
        assert_eq!(name_offsets(&crate::win32::crt::path_wide(b"C:\\a.b\\name")), (7, 11));
    }

    /// #706: the folder lpstrInitialDir names is found in any case of its
    /// letters, Polish ones too (as kernel32 finds a path), and listed
    /// with its names whole.
    #[test]
    fn a_folder_named_in_other_capitals_is_listed() {
        let (ctx, drive) = context();
        std::fs::write(drive.join("Dokumenty/Żółw/Ślimak.txt"), b"x").unwrap();
        let mut memory = Memory::new(4);
        let request = Request { wide: true, initial_dir: "C:\\DOKUMENTY\\ŻÓŁW".into(), ..Request::default() };
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
        let items: Vec<String> = ctx.shared.borrow().gui.window(list).unwrap().control.items.iter().map(|item| String::from_utf16_lossy(&controls::item_units(item))).collect();
        assert_eq!(items, ["[..]", "Ślimak.txt"]);
    }

    /// lpstrFile too small: FALSE, nothing written.
    #[test]
    fn a_path_longer_than_lpstr_file_is_not_written() {
        let ctx = ApiContext::default();
        let mut memory = Memory::new(4);
        ofn(&mut memory, true, "", "", 1);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 8, 10);
        assert!(!write_choice(&ctx, &mut memory, OFN, true, &Choice { path: "C:\\Dokumenty\\x.txt".into(), filter_index: 1 }));
        assert_eq!(read_back(&mut memory, FILE, true), "");
    }
}
