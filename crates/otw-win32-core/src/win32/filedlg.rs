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
//!
//! It does what the OPENFILENAME's flags ask, as Windows (and Wine's
//! dlls/comdlg32/filedlg.c) do (#740): a name that must exist is looked
//! for (OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST), Save As over a file asks
//! first (OFN_OVERWRITEPROMPT), Open of a new one too (OFN_CREATEPROMPT);
//! several files are chosen at once (OFN_ALLOWMULTISELECT: the folder and
//! the names NUL-separated, or space-separated in the old style); the
//! process's current directory follows the choice unless
//! OFN_NOCHANGEDIR; a "Read only" box (unless OFN_HIDEREADONLY); a hook
//! procedure and a template of the program's own (OFN_ENABLEHOOK,
//! OFN_ENABLETEMPLATE(HANDLE)) get WM_INITDIALOG, the CDN_* notifications
//! and answer CDM_* messages; too small an lpstrFile is
//! FNERR_BUFFERTOOSMALL from CommDlgExtendedError, with the size needed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::controls::{self, DialogTemplate};
use crate::win32::unicode;
use crate::win32::user::{self, CreateParams, WS_CHILD, WS_VISIBLE};
use crate::win32::x64::{View, OPENFILENAME};
use crate::win32::{read_cstr, ApiContext, GuestMemory};

// ── Windows' control ids (dlgs.h) ────────────────────────────────────────

/// The File name edit (edt1).
pub const FILE_EDIT_ID: u32 = 0x480;
/// The file list (lst1).
pub const FILE_LIST_ID: u32 = 0x460;
/// An old-style template's folder list (lst2) and the folder's name (stc1).
pub const FOLDER_LIST_ID: u32 = 0x461;
pub const FOLDER_TEXT_ID: u32 = 0x440;
/// The folder combo, "Look in" (cmb2), and its label (stc4).
pub const LOOK_IN_ID: u32 = 0x471;
const LOOK_IN_LABEL_ID: u32 = 0x443;
/// The file types (cmb1) and their label (stc2).
pub const TYPE_ID: u32 = 0x470;
const TYPE_LABEL_ID: u32 = 0x441;
/// File name's label (stc3).
const FILE_LABEL_ID: u32 = 0x442;
/// "Open as read-only" (chx1) and Help (pshHelp).
pub const READ_ONLY_ID: u32 = 0x410;
pub const HELP_ID: u32 = 0x40E;
/// In a program's template: where the standard controls go (stc32).
const STC32: u32 = 0x45F;

// ── OPENFILENAME.Flags ───────────────────────────────────────────────────

pub const OFN_READONLY: u32 = 0x1;
pub const OFN_OVERWRITEPROMPT: u32 = 0x2;
pub const OFN_HIDEREADONLY: u32 = 0x4;
pub const OFN_NOCHANGEDIR: u32 = 0x8;
pub const OFN_SHOWHELP: u32 = 0x10;
pub const OFN_ENABLEHOOK: u32 = 0x20;
pub const OFN_ENABLETEMPLATE: u32 = 0x40;
pub const OFN_ENABLETEMPLATEHANDLE: u32 = 0x80;
pub const OFN_NOVALIDATE: u32 = 0x100;
pub const OFN_ALLOWMULTISELECT: u32 = 0x200;
pub const OFN_EXTENSIONDIFFERENT: u32 = 0x400;
pub const OFN_PATHMUSTEXIST: u32 = 0x800;
pub const OFN_FILEMUSTEXIST: u32 = 0x1000;
pub const OFN_CREATEPROMPT: u32 = 0x2000;
pub const OFN_SHAREAWARE: u32 = 0x4000;
pub const OFN_NOREADONLYRETURN: u32 = 0x8000;
pub const OFN_EXPLORER: u32 = 0x8_0000;
pub const OFN_ENABLESIZING: u32 = 0x80_0000;

// ── Notifications, messages, errors ──────────────────────────────────────

/// CDN_*: WM_NOTIFY codes to a hook's dialog (CDN_FIRST is -601).
pub const CDN_INITDONE: u32 = -601i32 as u32;
pub const CDN_SELCHANGE: u32 = -602i32 as u32;
pub const CDN_FOLDERCHANGE: u32 = -603i32 as u32;
pub const CDN_SHAREVIOLATION: u32 = -604i32 as u32;
pub const CDN_FILEOK: u32 = -606i32 as u32;
pub const CDN_TYPECHANGE: u32 = -607i32 as u32;
/// CDM_*: what a hook asks the dialog (WM_USER + 100 on).
pub const CDM_GETSPEC: u32 = 0x464;
pub const CDM_GETFILEPATH: u32 = 0x465;
pub const CDM_GETFOLDERPATH: u32 = 0x466;
pub const CDM_GETFOLDERIDLIST: u32 = 0x467;
pub const CDM_SETCONTROLTEXT: u32 = 0x468;
pub const CDM_HIDECONTROL: u32 = 0x469;
pub const CDM_SETDEFEXT: u32 = 0x46A;
/// CommDlgExtendedError's codes.
pub const CDERR_STRUCTSIZE: u32 = 0x1;
pub const CDERR_FINDRESFAILURE: u32 = 0x6;
pub const CDERR_LOADRESFAILURE: u32 = 0x7;
pub const FNERR_BUFFERTOOSMALL: u32 = 0x3003;
/// The registered messages an old-style hook gets (commdlg.h).
const FILEOKSTRING: &str = "commdlg_FileNameOK";
const LBSELCHSTRING: &str = "commdlg_LBSelChangedNotify";
const HELPMSGSTRING: &str = "commdlg_help";
const SHAREVISTRING: &str = "commdlg_ShareViolation";
/// A hook's answer to a sharing violation: the warning (and the dialog
/// stays up), or the name taken without it (OFN_SHARENOWARN,
/// OFN_SHAREFALLTHROUGH).
const OFN_SHAREWARN: u32 = 0;

const WS_TABSTOP: u32 = 0x0001_0000;
const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
const WS_POPUP: u32 = 0x8000_0000;
const DS_3DLOOK: u32 = 0x4;
const DS_CONTROL: u32 = 0x400;
const WM_NOTIFY: u32 = 0x004E;
const LBN_SELCHANGE: u32 = 1;
const LBN_DBLCLK: u32 = 2;
const CBN_SELCHANGE: u32 = 1;
const CB_SETCURSEL: u32 = 0x014E;
const CB_GETCURSEL: u32 = 0x0147;
const BM_GETCHECK: u32 = 0x00F0;
const EM_SETSEL: u32 = 0x00B1;
const BM_SETCHECK: u32 = 0x00F1;
const LBS_NOTIFY: u32 = 0x1;
const LBS_EXTENDEDSEL: u32 = 0x800;
/// LBS_OWNERDRAWFIXED | LBS_OWNERDRAWVARIABLE (and CBS_'s, the same bits).
const OWNER_DRAWN: u32 = 0x30;
const MB_OK_WARNING: u32 = 0x30;
const MB_YESNO_WARNING: u32 = 0x34;
const IDYES: u32 = 6;
const SWP_NOSIZE: u32 = 0x1;
const SWP_NOMOVE: u32 = 0x2;
const SWP_NOZORDER: u32 = 0x4;
const SWP_NOACTIVATE: u32 = 0x10;
const HWND_BOTTOM: u32 = 1;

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
    /// lpstrCustomFilter, when it holds patterns: shown before the others
    /// (nFilterIndex 0).
    pub custom_filter: Option<(String, String)>,
    /// nFilterIndex, from 1 (0: the custom filter, else the first).
    pub filter_index: u32,
    /// lpstrFile as it comes in: a name, or a path whose folder is shown.
    pub file: String,
    /// lpstrInitialDir.
    pub initial_dir: String,
    /// lpstrDefExt (without the dot); Some("") adds the file type's.
    pub default_ext: Option<String>,
    /// Flags (OFN_*).
    pub flags: u32,
    /// The OPENFILENAME itself (0: none): a hook's WM_INITDIALOG and
    /// notifications point to it, and the choice is written there before
    /// CDN_FILEOK.
    pub ofn: u32,
    /// lpfnHook, hInstance and lpTemplateName.
    pub hook: u32,
    pub instance: u32,
    pub template: u32,
}

impl Request {
    /// Explorer-style: OFN_EXPLORER, or neither a hook, a template nor
    /// several files asked for (Wine's `is_win16_looks`).
    pub fn explorer(&self) -> bool {
        explorer(self.flags)
    }
}

fn explorer(flags: u32) -> bool {
    flags & OFN_EXPLORER != 0 || flags & (OFN_ALLOWMULTISELECT | OFN_ENABLEHOOK | OFN_ENABLETEMPLATE) == 0
}

/// What the user chose: the whole paths (several, all in one folder,
/// with OFN_ALLOWMULTISELECT), the file type in effect (nFilterIndex;
/// None without types), and the Read only box.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub paths: Vec<String>,
    pub filter_index: Option<u32>,
    pub read_only: bool,
    /// Its extension is not lpstrDefExt (OFN_EXTENSIONDIFFERENT).
    pub extension_different: bool,
    /// The patterns in effect, for lpstrCustomFilter.
    pub patterns: String,
}

impl Choice {
    /// One file chosen, its path.
    pub fn one(path: &str, filter_index: Option<u32>) -> Choice {
        Choice { paths: vec![path.to_string()], filter_index, ..Choice::default() }
    }
}

/// What an item dialog (the shell's IFileOpenDialog and
/// IFileSaveDialog, which run this dialog) is told while it is up, to
/// call its IFileDialogEvents (#749).
#[derive(Debug)]
pub enum Event<'a> {
    /// The dialog is about to show this folder: an answer other than 0
    /// keeps the folder it has (OnFolderChanging failing).
    FolderChanging(&'a str),
    /// It shows another folder (and first as it comes up).
    FolderChange,
    SelectionChange,
    /// Another file type is chosen (and first as it comes up, when there
    /// are types).
    TypeChange,
    /// The files are chosen (lpstrFile written): an answer other than 0
    /// keeps the dialog up, nothing chosen (OnFileOk not S_OK).
    FileOk(&'a Choice),
    /// Save As over this file (OFN_OVERWRITEPROMPT): 0 asks as usual, 1
    /// replaces it without asking, 2 keeps the dialog up
    /// (FDE_OVERWRITE_RESPONSE).
    Overwrite(&'a str),
    /// This file is open elsewhere without sharing (no OFN_SHAREAWARE):
    /// 0 says so and the dialog stays, 1 takes it, 2 keeps the dialog up
    /// without a word (FDE_SHAREVIOLATION_RESPONSE).
    ShareViolation(&'a str),
}

/// Who hears a dialog's [`Event`]s: called with the key it was given
/// ([`listen`]), the dialog's window and the event; its answer as each
/// event says.
pub type Listener = fn(&ApiContext, &mut dyn GuestMemory, u32, u32, &Event<'_>) -> u32;

/// Listeners for the dialogs to come, by their OPENFILENAME.
#[derive(Debug, Default)]
struct Listeners(std::collections::HashMap<u32, (Listener, u32)>);

/// Have `listener` (with `key`) hear the dialog the OPENFILENAME at `ofn`
/// is shown for, the next GetOpenFileName / GetSaveFileName of it.
pub fn listen(ctx: &ApiContext, ofn: u32, listener: Listener, key: u32) {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Listeners>().0.insert(ofn, (listener, key));
}

/// No one to hear the dialog of `ofn` any more (it was not shown).
pub fn unlisten(ctx: &ApiContext, ofn: u32) {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Listeners>().0.remove(&ofn);
}

/// A dialog's state while it is up.
#[derive(Clone, Debug, Default)]
struct State {
    /// The folder listed, as `C:\a\b` (`C:\` for the root).
    folder: String,
    /// The types listed: the custom filter (if any), then lpstrFilter's.
    filter: Vec<(String, String)>,
    /// Whether the first type is lpstrCustomFilter's.
    custom_filter: bool,
    /// The type chosen, from 1 in `filter`.
    filter_index: u32,
    /// Patterns the user typed in File name (`*.txt`), over the type's.
    typed_patterns: Option<String>,
    default_ext: Option<String>,
    /// The list's entries, as its items are: (name, a folder).
    entries: Vec<(String, bool)>,
    /// The Look in combo's folders, as its items are.
    look_in: Vec<String>,
    chosen: Option<Choice>,
    flags: u32,
    save: bool,
    wide: bool,
    ofn: u32,
    owner: u32,
    caption: String,
    /// The program's dialog inside this one (Explorer-style hook or
    /// template).
    custom: u32,
    /// An old-style hook: this dialog's own dialog procedure.
    old_hook: u32,
    /// The dialog's size as its controls were last placed for
    /// (OFN_ENABLESIZING).
    size: (i32, i32),
    /// An old-style template's dialog (Windows 3.1's): files in lst1,
    /// folders and drives in lst2, drives in cmb2, the folder in stc1.
    split: bool,
    /// lst2's folders (and drives), as its items are.
    folders: Vec<String>,
    /// Who hears what happens (an item dialog, #749).
    listener: Option<(Listener, u32)>,
}

/// The file dialogs up, by window.
#[derive(Debug, Default)]
struct Dialogs(std::collections::HashMap<u32, State>);

fn with_state<R>(ctx: &ApiContext, dialog: u32, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.get_mut(&dialog).map(f)
}

fn state(ctx: &ApiContext, dialog: u32) -> Option<State> {
    with_state(ctx, dialog, |s| s.clone())
}

/// Whether `hwnd` is one of these dialogs.
pub fn is_file_dialog(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.ext.find::<Dialogs>().is_some_and(|d| d.0.contains_key(&hwnd))
}

/// The process's CommDlgExtendedError.
#[derive(Debug, Default)]
struct ExtendedError(u32);

/// CommDlgExtendedError: why the last common dialog call failed (0: it
/// did not, or the user cancelled).
pub fn extended_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().ext.find::<ExtendedError>().map_or(0, |e| e.0)
}

pub fn set_extended_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().ext.get_mut::<ExtendedError>().0 = code;
}

// ── OPENFILENAME in and out ──────────────────────────────────────────────

/// GetOpenFileNameA/W and GetSaveFileNameA/W: the OPENFILENAME at `ofn`
/// (in the process's layout, its strings ANSI or UTF-16 as `wide` says)
/// shown as a dialog; TRUE and the chosen path written back, or FALSE
/// (CommDlgExtendedError says why, 0 when the user cancelled).
pub fn get_file_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, ofn: u32, save: bool, wide: bool) -> u32 {
    set_extended_error(ctx, 0);
    let view = View::new(memory, &OPENFILENAME, ofn);
    // OPENFILENAME_SIZE_VERSION_400 or the whole structure.
    let sizes = if memory.ptr_size() == 8 { [136, 152] } else { [76, 88] };
    if !sizes.contains(&view.get32(memory, 0)) {
        set_extended_error(ctx, CDERR_STRUCTSIZE);
        return 0;
    }
    // OFN_FILEMUSTEXIST implies OFN_PATHMUSTEXIST, and says so.
    let flags = view.get32(memory, 13);
    if flags & OFN_FILEMUSTEXIST != 0 {
        view.set(memory, 13, flags | OFN_PATHMUSTEXIST);
    }
    let request = read_request(ctx, memory, ofn, save, wide);
    if std::env::var_os("OTW_TRACE_DIALOGS").is_some() {
        eprintln!("[comdlg] {} flags={:#x} {request:?}", if save { "Save As" } else { "Open" }, request.flags);
    }
    let current = ctx.shared.borrow().current_dir.clone();
    let choice = run(ctx, memory, &request);
    if std::env::var_os("OTW_TRACE_DIALOGS").is_some() {
        eprintln!("[comdlg] chosen: {choice:?} (error {:#x})", extended_error(ctx));
    }
    if request.flags & OFN_NOCHANGEDIR != 0 {
        ctx.shared.borrow_mut().current_dir = current;
    }
    u32::from(choice.is_some())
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

/// NUL-terminated strings one after another, up to an empty one (or
/// `most` of them).
fn read_strings(memory: &mut dyn GuestMemory, va: u32, wide: bool, most: usize) -> Vec<String> {
    let mut strings = Vec::new();
    let mut cursor = va;
    while cursor != 0 && strings.len() < most {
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
    strings
}

/// lpstrFilter: NUL-terminated strings ending with an empty one, read in
/// (description, patterns) pairs.
fn read_filter(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<(String, String)> {
    let strings = read_strings(memory, va, wide, 64);
    strings.chunks(2).map(|pair| (pair[0].clone(), pair.get(1).cloned().unwrap_or_default())).collect()
}

/// lpstrCustomFilter: a description (perhaps empty) and patterns.
fn read_custom_filter(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Option<(String, String)> {
    if va == 0 {
        return None;
    }
    let description = read_text(memory, va, wide);
    let skip = if wide { description.encode_utf16().count() as u32 * 2 + 2 } else { unicode::string_to_ansi(&description).len() as u32 + 1 };
    let patterns = read_text(memory, va + skip, wide);
    (!patterns.is_empty()).then_some((description, patterns))
}

/// The request an OPENFILENAME(A or W) makes.
pub fn read_request(ctx: &ApiContext, memory: &mut dyn GuestMemory, ofn: u32, save: bool, wide: bool) -> Request {
    let view = View::new(memory, &OPENFILENAME, ofn);
    let field = |memory: &mut dyn GuestMemory, index: usize| view.get32(memory, index);
    let (owner, instance, filter, custom, filter_index, file) =
        (field(memory, 1), field(memory, 2), field(memory, 3), field(memory, 4), field(memory, 6), field(memory, 7));
    let (initial_dir, title, flags, default_ext, hook, template) =
        (field(memory, 11), field(memory, 12), field(memory, 13), field(memory, 16), field(memory, 18), field(memory, 19));
    Request {
        owner,
        save,
        wide,
        caption: (title != 0).then(|| read_text(memory, title, wide)).filter(|t| !t.is_empty()),
        filter: if filter != 0 { read_filter(memory, filter, wide) } else { Vec::new() },
        custom_filter: read_custom_filter(memory, custom, wide),
        filter_index,
        file: read_path_text(ctx, memory, file, wide),
        initial_dir: read_path_text(ctx, memory, initial_dir, wide),
        default_ext: (default_ext != 0).then(|| read_path_text(ctx, memory, default_ext, wide)),
        flags,
        ofn,
        hook,
        instance,
        template,
    }
}

/// Where in `path` (its units, or bytes) the file name starts and its
/// extension (past the dot; 0 if it has none): nFileOffset and
/// nFileExtension.
fn name_offsets<T: Copy + Into<u32>>(path: &[T]) -> (usize, usize) {
    let name = path.iter().rposition(|&c| c.into() == u32::from(b'\\') || c.into() == u32::from(b'/')).map_or(0, |p| p + 1);
    let ext = path.iter().rposition(|&c| c.into() == u32::from(b'.')).filter(|&p| p >= name).map_or(0, |p| p + 1);
    (name, ext)
}

/// lpstrFile's text for `choice` (its NULs included): one path; or,
/// several files, the folder then the names, NUL-separated (Explorer)
/// or space-separated (the old style), with nFileOffset after the
/// folder.
fn file_text(choice: &Choice, flags: u32) -> String {
    let multi = flags & OFN_ALLOWMULTISELECT != 0;
    match choice.paths.as_slice() {
        [one] => format!("{one}\0{}", if multi { "\0" } else { "" }),
        paths => {
            let folder = paths.first().and_then(|p| folder_of(p)).unwrap_or("C:\\");
            let names: Vec<&str> = paths.iter().map(|p| file_part(p)).collect();
            if explorer(flags) {
                format!("{folder}\0{}\0\0", names.join("\0"))
            } else {
                format!("{folder} {}\0", names.join(" "))
            }
        }
    }
}

/// Write the user's choice into the OPENFILENAME: lpstrFile (one whole
/// path, or a folder and names), lpstrFileTitle (the name), nFileOffset,
/// nFileExtension, nFilterIndex, lpstrCustomFilter's patterns and the
/// OFN_READONLY and OFN_EXTENSIONDIFFERENT flags, in characters of the
/// caller's kind (an A caller's paths as its A file functions give them,
/// `crt::path_out`, #706; the offsets in its bytes). Err with the size lpstrFile needs (in its characters)
/// when it is too small: nothing else is written.
pub fn write_choice(ctx: &ApiContext, memory: &mut dyn GuestMemory, ofn: u32, wide: bool, choice: &Choice) -> Result<(), u32> {
    let view = View::new(memory, &OPENFILENAME, ofn);
    let (file, max_file, title, max_title) = (view.get32(memory, 7), view.get32(memory, 8), view.get32(memory, 9), view.get32(memory, 10));
    let flags = view.get32(memory, 13);
    // Several files in the old style: a name (or folder) with a space is
    // given as its 8.3 name, as Windows gives it, so that spaces only
    // separate the names (#748).
    let short;
    let choice = if choice.paths.len() > 1 && !explorer(flags) {
        short = Choice { paths: choice.paths.iter().map(|p| short_path(ctx, p)).collect(), ..choice.clone() };
        &short
    } else {
        choice
    };
    let text = file_text(choice, flags);
    let several = choice.paths.len() > 1;
    // (Offsets of the folder's end, or the one path's name and
    // extension.)
    let folder_len = |units: usize| if several { (units + 1, 0) } else { (0, 0) };
    let (name, ext) = if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        if units.len() > max_file as usize {
            return Err(units.len() as u32);
        }
        if file != 0 {
            unicode::write_wide(memory, file, &units, false);
        }
        let path: Vec<u16> = choice.paths.first().map(|p| p.encode_utf16().collect()).unwrap_or_default();
        if title != 0 && max_title > 0 && !several {
            let name = &path[name_offsets(&path).0..];
            unicode::write_wide(memory, title, &name[..name.len().min(max_title as usize - 1)], true);
        }
        if several {
            folder_len(folder_of(&choice.paths[0]).unwrap_or("").encode_utf16().count())
        } else {
            name_offsets(&path)
        }
    } else {
        let bytes = crate::win32::crt::path_out(ctx, memory, text.as_bytes());
        if bytes.len() > max_file as usize {
            return Err(bytes.len() as u32);
        }
        if file != 0 {
            let _ = memory.write_bytes(file, &bytes);
        }
        let path = choice.paths.first().map(|p| crate::win32::crt::path_out(ctx, memory, p.as_bytes())).unwrap_or_default();
        if title != 0 && max_title > 0 && !several {
            let name = &path[name_offsets(&path).0..];
            let _ = crate::win32::write_cstr(memory, title, &name[..name.len().min(max_title as usize - 1)]);
        }
        if several {
            folder_len(crate::win32::crt::path_out(ctx, memory, folder_of(&choice.paths[0]).unwrap_or("").as_bytes()).len())
        } else {
            name_offsets(&path)
        }
    };
    view.set(memory, 14, name as u32);
    view.set(memory, 15, ext as u32);
    if let Some(index) = choice.filter_index {
        view.set(memory, 6, index);
    }
    let mut flags = flags & !(OFN_READONLY | OFN_EXTENSIONDIFFERENT);
    if choice.read_only {
        flags |= OFN_READONLY;
    }
    if choice.extension_different {
        flags |= OFN_EXTENSIONDIFFERENT;
    }
    view.set(memory, 13, flags);
    // The patterns in effect, after the custom filter's description.
    let (custom, max_custom) = (view.get32(memory, 4), view.get32(memory, 5));
    if custom != 0 && !choice.patterns.is_empty() {
        let description = read_text(memory, custom, wide);
        if wide {
            let units: Vec<u16> = description.encode_utf16().chain([0]).chain(choice.patterns.encode_utf16()).chain([0]).collect();
            if units.len() <= max_custom as usize {
                unicode::write_wide(memory, custom, &units, false);
            }
        } else {
            let bytes = [unicode::string_to_cp(&description), vec![0], unicode::string_to_cp(&choice.patterns), vec![0]].concat();
            if bytes.len() <= max_custom as usize {
                let _ = memory.write_bytes(custom, &bytes);
            }
        }
    }
    Ok(())
}

/// lpstrFile too small: the size it needs in its first two bytes, as
/// Windows leaves it with FNERR_BUFFERTOOSMALL.
fn write_needed(memory: &mut dyn GuestMemory, ofn: u32, needed: u32) {
    let file = View::new(memory, &OPENFILENAME, ofn).get32(memory, 7);
    if file != 0 {
        let _ = memory.write_bytes(file, &(needed.min(0xFFFF) as u16).to_le_bytes());
    }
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

/// `path` with each component that has a space in it as its 8.3 name
/// (`C:\Moje pliki\a b.txt` is `C:\MOJEPL~1\AB~1.TXT`); one the drive
/// does not have stays.
fn short_path(ctx: &ApiContext, path: &str) -> String {
    let Some((drive, rest)) = path.split_once(':') else {
        return path.to_string();
    };
    let mut folder = format!("{drive}:\\");
    let mut shown = format!("{drive}:");
    for part in rest.split('\\').filter(|p| !p.is_empty()) {
        let short = if part.contains(' ') { short_alias(ctx, &folder, part) } else { None };
        shown = format!("{shown}\\{}", short.as_deref().unwrap_or(part));
        folder = join(&folder, part);
    }
    if shown.len() == 2 {
        shown.push('\\');
    }
    shown
}

/// The 8.3 name of `name` in `folder`: the one its drive keeps (FAT's),
/// else the one NTFS would give it among the folder's names
/// (`otw_fs::filesystem::short_names`, which `crt` finds files by
/// too); None for a name that is one itself, or not there.
fn short_alias(ctx: &ApiContext, folder: &str, name: &str) -> Option<String> {
    let entries: Vec<_> = std::fs::read_dir(host_folder(ctx, folder)?).ok()?.filter_map(Result::ok).collect();
    let names: Vec<String> = entries.iter().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let index = names.iter().position(|n| otw_fs::filesystem::same_name(n, name))?;
    #[cfg(not(feature = "std"))]
    if !entries[index].short_name().is_empty() {
        return Some(entries[index].short_name().to_string());
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    otw_fs::filesystem::short_names(&refs).swap_remove(index)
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

/// A name's extension, without the dot (None: it has none).
fn extension_of(name: &str) -> Option<&str> {
    let name = file_part(name);
    name.rfind('.').map(|dot| &name[dot + 1..])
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

/// The chosen type's patterns, as `*.txt;*.log` (`*.*` without types).
fn type_patterns(state: &State) -> String {
    let index = (state.filter_index.max(1) as usize - 1).min(state.filter.len().saturating_sub(1));
    state.filter.get(index).map(|(_, p)| p.clone()).unwrap_or_else(|| "*.*".into())
}

/// The patterns in effect: typed ones, else the chosen type's.
fn patterns(state: &State) -> Vec<String> {
    let list = state.typed_patterns.clone().unwrap_or_else(|| type_patterns(state));
    list.split(';').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

/// The extension a name typed without one is given, as Wine's comdlg32
/// gives it: with lpstrDefExt set, the chosen type's first pattern's
/// (`*.abc;*.def` gives `abc`; one with a wildcard after the dot none),
/// else lpstrDefExt itself; None without lpstrDefExt.
fn extension_to_add(state: &State) -> Option<String> {
    let default = state.default_ext.as_ref()?;
    let patterns = type_patterns(state);
    let first = patterns.split(';').next().unwrap_or("");
    let from_type = first.find('.').map(|dot| &first[dot + 1..]).filter(|e| !e.is_empty() && !e.contains(['*', '?']));
    let ext = from_type.unwrap_or(default.as_str());
    (!ext.is_empty()).then(|| ext.to_string())
}

/// nFilterIndex for the type chosen: from 1 in lpstrFilter, 0 for the
/// custom filter; None without types.
fn filter_index_out(state: &State) -> Option<u32> {
    if state.filter.is_empty() {
        None
    } else if state.custom_filter {
        Some(state.filter_index - 1)
    } else {
        Some(state.filter_index)
    }
}

/// The host folder behind a guest one.
fn host_folder(ctx: &ApiContext, folder: &str) -> Option<std::path::PathBuf> {
    crate::win32::crt::host_path_in(ctx, folder.as_bytes())
}

/// Whether `path` is a folder.
fn is_folder(ctx: &ApiContext, path: &str) -> bool {
    host_folder(ctx, path).is_some_and(|p| p.is_dir())
}

/// Whether `path` is there (a file or a folder).
fn exists(ctx: &ApiContext, path: &str) -> bool {
    host_folder(ctx, path).is_some_and(|p| p.exists())
}

/// What the list shows for `folder`: `..` (below a drive's root), its
/// folders, then its files that match `patterns`, each kind in name order
/// without case. Names as the drive keeps them, whole (UTF-8 on the host,
/// UTF-16 here).
fn folder_entries(ctx: &ApiContext, folder: &str, patterns: &[String]) -> Vec<(String, bool)> {
    let mut folders = Vec::new();
    let mut files = Vec::new();
    if let Some(Ok(entries)) = host_folder(ctx, folder).map(std::fs::read_dir) {
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            // (What a link of a drive that shows a host folder leads to.)
            match crate::win32::crt::entry_metadata(&entry) {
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

/// The Look in combo for `folder`: each drive's root, and under the
/// folder's own drive the folders down to it, indented by depth:
/// (shown text, path), and which is the folder.
fn look_in_entries(ctx: &ApiContext, folder: &str) -> (Vec<(String, String)>, usize) {
    let drive = folder.chars().next().map_or('C', |c| c.to_ascii_uppercase());
    let mut entries = Vec::new();
    let mut current = 0;
    for letter in 'A'..='Z' {
        let root = format!("{letter}:\\");
        if letter != drive && !is_folder(ctx, &root) {
            continue;
        }
        entries.push((root.clone(), root.clone()));
        if letter == drive {
            current = entries.len() - 1;
            let mut path = root.trim_end_matches('\\').to_string();
            for (depth, part) in folder[3.min(folder.len())..].split('\\').filter(|p| !p.is_empty()).enumerate() {
                path = format!("{path}\\{part}");
                entries.push((format!("{}{part}", "   ".repeat(depth + 1)), path.clone()));
                current = entries.len() - 1;
            }
        }
    }
    (entries, current)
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

/// The names File name holds: each in quotes when there are quotes
/// (`"a.txt" "b.txt"`), else the text itself.
fn typed_names(text: &str) -> Vec<String> {
    if !text.contains('"') {
        return vec![text.trim().to_string()];
    }
    text.split('"').skip(1).step_by(2).map(str::to_string).filter(|n| !n.trim().is_empty()).collect()
}

// ── The dialog ───────────────────────────────────────────────────────────

/// Show the dialog for `request` and wait for the user: the chosen path,
/// or None (cancelled, no one to ask, or it failed: CommDlgExtendedError
/// says why).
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
    announce(ctx, memory, dialog);
    // File name has the focus, its text selected (typing replaces it),
    // also when a listener named the file as the dialog came up.
    user::set_focus(ctx, memory, edit);
    user::send(ctx, memory, edit, EM_SETSEL, 0, u32::MAX);
    let result = controls::run_modal_keep(ctx, memory, dialog, owner_top);
    let choice = finish(ctx, dialog);
    user::destroy_window(ctx, memory, dialog);
    if owner_top != 0 && user::is_window(ctx, owner_top) {
        user::activate(ctx, memory, owner_top, 1);
    }
    choice.filter(|_| result == 1)
}

/// The dialog is up: its listener hears of its folder (OnFolderChanging,
/// OnFolderChange) and, when it has types, of its type (OnTypeChange),
/// as Windows' item dialogs tell their events as they come up.
pub fn announce(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let Some((folder, types)) = with_state(ctx, dialog, |s| (s.folder.clone(), !s.filter.is_empty())) else {
        return;
    };
    tell(ctx, memory, dialog, &Event::FolderChanging(&folder));
    tell(ctx, memory, dialog, &Event::FolderChange);
    if types {
        tell(ctx, memory, dialog, &Event::TypeChange);
    }
}

/// The text of a window as UTF-16 for `CreateParams`: the ANSI form a
/// unit a byte, and the units.
fn titled(text: &str) -> (Vec<u8>, Option<Vec<u16>>) {
    let units: Vec<u16> = text.encode_utf16().collect();
    (unicode::ansi_per_unit(&units), Some(units))
}

/// The folder a dialog opens in: the one lpstrFile names, else
/// lpstrInitialDir, else the current directory, else C:\.
fn first_folder(ctx: &ApiContext, request: &Request) -> String {
    let current = String::from_utf8_lossy(&ctx.shared.borrow().current_dir).into_owned();
    let base = if current.len() >= 2 && current.as_bytes()[1] == b':' { current.clone() } else { "C:\\".into() };
    let named = folder_of(&request.file).filter(|f| !f.is_empty()).map(str::to_string);
    [named, (!request.initial_dir.is_empty()).then(|| request.initial_dir.clone()), Some(current)]
        .into_iter()
        .flatten()
        .filter(|f| !f.is_empty())
        .map(|f| join(&base, &f))
        .find(|f| is_folder(ctx, f))
        .unwrap_or_else(|| "C:\\".into())
}

/// Make the dialog (not shown yet): its window and its File name edit.
/// With a hook or template of the program's (Explorer-style), its
/// dialog goes inside and gets WM_INITDIALOG, then CDN_INITDONE,
/// CDN_FOLDERCHANGE and CDN_SELCHANGE; an old-style template (Windows
/// 3.1's look) is the whole dialog, its standard controls found by
/// their ids; an old-style hook is the dialog's own procedure and gets
/// WM_INITDIALOG. None when the template cannot be found
/// (CommDlgExtendedError says so).
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request, owner_top: u32) -> Option<(u32, u32)> {
    let caption = request.caption.clone().unwrap_or_else(|| if request.save { "Save As" } else { "Open" }.into());
    let folder = first_folder(ctx, request);
    let name = file_part(&request.file).to_string();
    let flags = request.flags;
    let split = !request.explorer() && flags & (OFN_ENABLETEMPLATE | OFN_ENABLETEMPLATEHANDLE) != 0;
    let listener = (request.ofn != 0).then(|| ctx.shared.borrow_mut().gui.ext.get_mut::<Listeners>().0.remove(&request.ofn)).flatten();

    let (filter, custom_filter) = match &request.custom_filter {
        Some(custom) => ([vec![custom.clone()], request.filter.clone()].concat(), true),
        None => (request.filter.clone(), false),
    };
    // nFilterIndex 0 is the custom filter (or the first type).
    let index = if custom_filter { request.filter_index + 1 } else { request.filter_index };
    let state = State {
        folder: folder.clone(),
        filter_index: index.clamp(1, filter.len().max(1) as u32),
        filter,
        custom_filter,
        default_ext: request.default_ext.as_ref().map(|e| e.trim_start_matches('.').to_string()),
        flags,
        save: request.save,
        wide: request.wide,
        ofn: request.ofn,
        owner: request.owner,
        caption: caption.clone(),
        // A pattern in lpstrFile ("*.txt", Windows 95 Notepad's) lists
        // what it matches, as Wine's FILEDLG95_FILETYPE_Init does.
        typed_patterns: name.contains(['*', '?']).then(|| name.clone()),
        split,
        listener,
        ..State::default()
    };
    let types_shown: Vec<String> = state.filter.iter().map(|(d, _)| d.clone()).collect();
    let index = state.filter_index;
    // An old-style template shows the type's patterns in File name when
    // no name is given (Wine's FD31_WMInitDialog).
    let name = if split && name.is_empty() { type_patterns(&state) } else { name };

    let dialog = if split {
        match template_dialog(ctx, memory, request, owner_top, &caption) {
            Ok(dialog) => dialog,
            Err(code) => {
                set_extended_error(ctx, code);
                return None;
            }
        }
    } else {
        standard_dialog(ctx, memory, request, owner_top, &caption)
    };
    if dialog == 0 {
        return None;
    }
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.insert(dialog, state);
    let edit = controls::dialog_item_of(ctx, dialog, FILE_EDIT_ID);
    set_file_name(ctx, dialog, &name);
    let check = controls::dialog_item_of(ctx, dialog, READ_ONLY_ID);
    if check != 0 {
        user::send(ctx, memory, check, BM_SETCHECK, u32::from(flags & OFN_READONLY != 0), 0);
    }
    if split {
        // The template's Read only box and Help as the flags have them.
        if flags & OFN_HIDEREADONLY != 0 && check != 0 {
            user::show_window(ctx, memory, check, 0);
        }
        let help = controls::dialog_item_of(ctx, dialog, HELP_ID);
        if flags & OFN_SHOWHELP == 0 && help != 0 {
            user::show_window(ctx, memory, help, 0);
        }
    }
    let types = controls::dialog_item_of(ctx, dialog, TYPE_ID);
    // (A combo box's items are its list window's, #861.)
    let types_list = controls::list_of(ctx, types);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(types_list) {
        window.control.items = types_shown.iter().map(|d| controls::list_item(d.encode_utf16().collect(), 0)).collect();
    }
    if !types_shown.is_empty() && types != 0 {
        user::send(ctx, memory, types, CB_SETCURSEL, index - 1, 0);
    }
    fill_list(ctx, memory, dialog);
    if !split {
        controls::use_shell_font(ctx, dialog);
    }

    if request.explorer() && flags & (OFN_ENABLEHOOK | OFN_ENABLETEMPLATE | OFN_ENABLETEMPLATEHANDLE) != 0 {
        match custom_dialog(ctx, memory, request, dialog) {
            Ok(custom) => {
                with_state(ctx, dialog, |s| s.custom = custom);
            }
            Err(code) => {
                set_extended_error(ctx, code);
                ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.remove(&dialog);
                user::destroy_window(ctx, memory, dialog);
                return None;
            }
        }
        let (_, _, w, h) = place(ctx, dialog);
        with_state(ctx, dialog, |s| s.size = (w, h));
        notify(ctx, memory, dialog, CDN_INITDONE);
        notify(ctx, memory, dialog, CDN_FOLDERCHANGE);
        notify(ctx, memory, dialog, CDN_SELCHANGE);
    } else if flags & OFN_ENABLEHOOK != 0 && request.hook != 0 {
        // Old style: the hook is the dialog's own procedure, told of it
        // with WM_INITDIALOG (lParam the OPENFILENAME).
        if request.wide {
            unicode::mark_unicode(ctx, request.hook);
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            let x64 = shared.x64;
            if let Some(w) = shared.gui.window_mut(dialog) {
                w.dlg_proc = request.hook;
                if !x64 {
                    w.extra[4..8].copy_from_slice(&request.hook.to_le_bytes());
                }
            }
        }
        with_state(ctx, dialog, |s| s.old_hook = request.hook);
        user::send(ctx, memory, dialog, user::WM_INITDIALOG, edit, request.ofn);
    }
    if !user::is_window(ctx, dialog) {
        return None;
    }
    Some((dialog, edit))
}

/// OTW's own dialog: Look in, the list (folders and files), File name,
/// the types, Open and Cancel, Read only and Help.
fn standard_dialog(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request, owner_top: u32, caption: &str) -> u32 {
    let flags = request.flags;
    // Rows: Look in; the list; File name and Open; the type and Cancel;
    // Read only and Help when either is shown.
    let third_row = flags & OFN_HIDEREADONLY == 0 || flags & OFN_SHOWHELP != 0;
    // OFN_ENABLESIZING (an Explorer-style dialog's): a sizing border.
    let sizing = if request.explorer() && flags & OFN_ENABLESIZING != 0 { user::WS_THICKFRAME } else { 0 };
    let style = user::WS_POPUP | user::WS_CAPTION | user::WS_SYSMENU | user::WS_DLGFRAME | sizing;
    let (cw, ch) = (346, if third_row { 290 } else { 264 });
    let (l, t, r, b) = user::nc_insets_for(style, user::WS_EX_DLGMODALFRAME, false);
    let (sw, sh) = ctx.shared.borrow().gui.screen;
    let (w, h) = (cw + l + r, ch + t + b);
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
        return 0;
    }
    // DLGWINDOWEXTRA: DWLP_MSGRESULT, DWLP_DLGPROC, DWLP_USER.
    let extra = if ctx.shared.borrow().x64 { 48 } else { 12 };
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
        window.extra.resize(extra, 0);
    }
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
    child(memory, "Static", "Look &in:", 0, (8, 12, 58, 16), LOOK_IN_LABEL_ID);
    // CBS_DROPDOWNLIST | WS_VSCROLL.
    child(memory, "ComboBox", "", WS_TABSTOP | 0x3 | user::WS_VSCROLL, (70, 8, 268, 220), LOOK_IN_ID);
    let several = if flags & OFN_ALLOWMULTISELECT != 0 { LBS_EXTENDEDSEL } else { 0 };
    child(memory, "ListBox", "", WS_TABSTOP | LBS_NOTIFY | several | user::WS_VSCROLL, (8, 36, 330, 156), FILE_LIST_ID);
    child(memory, "Static", "File &name:", 0, (8, 204, 86, 16), FILE_LABEL_ID);
    child(memory, "Edit", "", WS_TABSTOP | 0x80, (98, 200, 158, 22), FILE_EDIT_ID);
    child(memory, "Button", if request.save { "&Save" } else { "&Open" }, WS_TABSTOP | 1, (263, 199, 75, 23), 1);
    let label = if request.save { "Save as &type:" } else { "Files of &type:" };
    child(memory, "Static", label, 0, (8, 234, 86, 16), TYPE_LABEL_ID);
    child(memory, "ComboBox", "", WS_TABSTOP | 0x3 | user::WS_VSCROLL, (98, 230, 158, 160), TYPE_ID);
    child(memory, "Button", "Cancel", WS_TABSTOP, (263, 229, 75, 23), 2);
    if flags & OFN_HIDEREADONLY == 0 {
        // BS_AUTOCHECKBOX, ticked with OFN_READONLY.
        child(memory, "Button", "Open as &read-only", WS_TABSTOP | 0x3, (98, 260, 158, 18), READ_ONLY_ID);
    }
    if flags & OFN_SHOWHELP != 0 {
        child(memory, "Button", "&Help", WS_TABSTOP, (263, 259, 75, 23), HELP_ID);
    }
    dialog
}

/// The program's template (OFN_ENABLETEMPLATE: lpTemplateName in
/// hInstance; OFN_ENABLETEMPLATEHANDLE: hInstance is the template), None
/// without either; Err with CommDlgExtendedError's code.
fn program_template(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request) -> Result<Option<DialogTemplate>, u32> {
    let flags = request.flags;
    if flags & OFN_ENABLETEMPLATEHANDLE != 0 {
        return controls::parse_template(memory, request.instance).map(Some).ok_or(CDERR_LOADRESFAILURE);
    }
    if flags & OFN_ENABLETEMPLATE == 0 {
        return Ok(None);
    }
    let name = if request.template < 0x10000 {
        user::ResName::Id(request.template)
    } else if request.wide {
        let text = String::from_utf16_lossy(&unicode::read_wstr(memory, request.template));
        match text.strip_prefix('#').and_then(|id| id.parse().ok()) {
            Some(id) => user::ResName::Id(id),
            None => user::ResName::Name(text.to_ascii_uppercase()),
        }
    } else {
        user::res_name(memory, request.template)
    };
    let (va, _) = user::find_resource_any(ctx, memory, request.instance, &user::ResName::Id(5), &name).ok_or(CDERR_FINDRESFAILURE)?;
    controls::parse_template(memory, va).map(Some).ok_or(CDERR_LOADRESFAILURE)
}

/// An old-style template's dialog (OFN_ENABLETEMPLATE without
/// OFN_EXPLORER, Windows 3.1's look): the whole dialog, made from the
/// program's template, its standard controls found by their ids (lst1
/// the files, lst2 the folders, cmb1 the types, cmb2 the drives, edt1
/// File name, stc1 the folder) as Wine's filedlg31.c finds them. The
/// lists and the drives Windows draws itself (owner-drawn in the
/// template) show their text here; lst1 takes several files with
/// OFN_ALLOWMULTISELECT.
fn template_dialog(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request, owner_top: u32, caption: &str) -> Result<u32, u32> {
    let mut template = program_template(ctx, memory, request)?.ok_or(CDERR_FINDRESFAILURE)?;
    for item in &mut template.items {
        match item.id {
            FILE_LIST_ID | FOLDER_LIST_ID => {
                item.style = (item.style & !OWNER_DRAWN) | LBS_NOTIFY;
                if item.id == FILE_LIST_ID && request.flags & OFN_ALLOWMULTISELECT != 0 {
                    item.style |= LBS_EXTENDEDSEL;
                }
            }
            LOOK_IN_ID => item.style &= !OWNER_DRAWN,
            _ => {}
        }
    }
    template.style = (template.style | WS_POPUP) & !(WS_CHILD | WS_VISIBLE);
    let (title, title_wide) = titled(caption);
    template.title = title;
    template.title_wide = title_wide.unwrap_or_default();
    let dialog = controls::create_dialog_from(ctx, memory, request.instance, &template, owner_top, 0, request.ofn);
    if dialog != 0 && request.wide {
        // (Made with no procedure of the program's yet: a W caller's
        // windows are Unicode ones.)
        let mut shared = ctx.shared.borrow_mut();
        let windows: Vec<u32> = std::iter::once(dialog).chain(user::children(&shared.gui, dialog)).collect();
        for hwnd in windows {
            if let Some(w) = shared.gui.window_mut(hwnd) {
                w.wide_created = true;
            }
        }
    }
    Ok(dialog)
}

/// The program's dialog inside an Explorer-style one: from its template
/// (`program_template`) or an empty one for a hook alone, the hook its
/// procedure, WM_INITDIALOG's lParam the OPENFILENAME; its controls
/// placed as Windows places them (`arrange`). Err with
/// CommDlgExtendedError's code.
fn custom_dialog(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request, dialog: u32) -> Result<u32, u32> {
    let flags = request.flags;
    let hook = if flags & OFN_ENABLEHOOK != 0 { request.hook } else { 0 };
    if hook != 0 && request.wide {
        unicode::mark_unicode(ctx, hook);
    }
    let given = flags & (OFN_ENABLETEMPLATE | OFN_ENABLETEMPLATEHANDLE) != 0;
    let mut template = program_template(ctx, memory, request)?.unwrap_or(DialogTemplate {
        style: WS_CHILD | WS_CLIPSIBLINGS | DS_CONTROL | DS_3DLOOK,
        ex_style: 0,
        x: 0,
        y: 0,
        cx: 0,
        cy: 0,
        class: None,
        title: Vec::new(),
        title_wide: Vec::new(),
        font: None,
        items: Vec::new(),
    });
    // A child of the dialog, shown once its controls are placed.
    // Below the standard controls, it does not paint over them
    // (IrfanView's covers the whole dialog, #740).
    template.style = (template.style | WS_CHILD | WS_CLIPSIBLINGS) & !(WS_POPUP | WS_VISIBLE | user::WS_CAPTION);
    let custom = controls::create_dialog_from(ctx, memory, request.instance, &template, dialog, hook, request.ofn);
    if custom == 0 {
        return Ok(0);
    }
    arrange(ctx, memory, dialog, custom, given);
    user::show_window(ctx, memory, custom, 5);
    Ok(custom)
}

/// A window's place in its parent's client area and its size.
fn place(ctx: &ApiContext, hwnd: u32) -> (i32, i32, i32, i32) {
    ctx.shared.borrow().gui.window(hwnd).map_or((0, 0, 0, 0), |w| (w.x, w.y, w.width, w.height))
}

fn client(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), user::client_size)
}

fn move_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32) {
    user::set_window_pos(ctx, memory, hwnd, 0, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
}

/// Place the program's dialog's controls and the standard ones as
/// Windows does (Wine's `ArrangeCtrlPositions`): without an stc32
/// control in the template, its controls go below the standard ones and
/// the dialog grows by its height; with one, the standard controls go
/// where stc32 is, the template's controls right of it and below it
/// move out by as much as the standard controls need, and the dialog
/// takes the template's size grown by that. A template's dialog then
/// covers the whole dialog, under the standard controls; a hook's empty
/// one stays empty.
fn arrange(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, custom: u32, template: bool) {
    let (pw, ph) = client(ctx, dialog);
    let stc32 = controls::dialog_item_of(ctx, custom, STC32);
    let (sx, sy, sw, sh) = if stc32 != 0 { place(ctx, stc32) } else { (0, 0, 0, 0) };
    if stc32 != 0 {
        user::set_window_pos(ctx, memory, stc32, 0, 0, 0, pw, ph, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    let theirs = user::children(&ctx.shared.borrow().gui, custom);
    for control in theirs.into_iter().filter(|&c| c != stc32) {
        let (mut x, mut y, _, _) = place(ctx, control);
        if stc32 != 0 && x > sx + sw {
            x += pw - (sx + sw);
        }
        if y >= sy + sh {
            y += ph - sh;
        }
        move_to(ctx, memory, control, x, y);
    }
    let ours = user::children(&ctx.shared.borrow().gui, dialog);
    for control in ours.into_iter().filter(|&c| c != custom) {
        let (x, y, _, _) = place(ctx, control);
        move_to(ctx, memory, control, x + sx, y + sy);
    }
    let (cw, ch) = client(ctx, custom);
    let (grow_x, grow_y) = if stc32 != 0 {
        (if pw > sw { cw - sw } else { cw - pw }, if ph > sh { ch - sh } else { ch - ph })
    } else {
        (0, ch)
    };
    let (_, _, w, h) = place(ctx, dialog);
    let (w, h) = (w + grow_x.max(0), h + grow_y.max(0));
    let (screen_w, screen_h) = ctx.shared.borrow().gui.screen;
    user::set_window_pos(ctx, memory, dialog, 0, ((screen_w - w) / 2).max(0), ((screen_h - h) / 2).max(0), w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    let (pw, ph) = client(ctx, dialog);
    let (cw, ch) = if template { (pw, ph) } else { (place(ctx, custom).2, place(ctx, custom).3) };
    user::set_window_pos(ctx, memory, custom, HWND_BOTTOM, 0, 0, cw, ch, SWP_NOACTIVATE);
}

/// WM_SIZE of an OFN_ENABLESIZING dialog (Wine's FILEDLG95_OnWMSize):
/// the list grows by as much as the dialog did; controls below it move
/// down (File name and the types widen, the buttons move right too),
/// controls right of it move right; a template's controls likewise; the
/// template's dialog then covers the whole dialog again. IrfanView sets
/// its Open dialog's size from its last use as it starts.
pub fn resized(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, wparam: u32) {
    let Some((flags, custom, (old_w, old_h))) = with_state(ctx, dialog, |s| (s.flags, s.custom, s.size)) else {
        return;
    };
    if wparam != 0 || flags & OFN_ENABLESIZING == 0 || (old_w, old_h) == (0, 0) {
        return;
    }
    let (_, _, w, h) = place(ctx, dialog);
    let (dx, dy) = (w - old_w, h - old_h);
    if (dx, dy) == (0, 0) {
        return;
    }
    with_state(ctx, dialog, |s| s.size = (w, h));
    let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    let (lx, ly, lw, lh) = place(ctx, list);
    let (view_right, view_bottom) = (lx + lw, ly + lh);
    let resize = |ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32, w: i32, h: i32| {
        user::set_window_pos(ctx, memory, hwnd, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    };
    resize(ctx, memory, list, lx, ly, lw + dx, lh + dy);
    let ours = user::children(&ctx.shared.borrow().gui, dialog);
    for control in ours {
        if control == list || control == custom {
            continue;
        }
        let id = ctx.shared.borrow().gui.window(control).map_or(0, |w| w.id);
        let (x, y, cw, ch) = place(ctx, control);
        if y > view_bottom {
            match id {
                FILE_EDIT_ID | TYPE_ID => resize(ctx, memory, control, x, y + dy, cw + dx, ch),
                1 | 2 | HELP_ID => move_to(ctx, memory, control, x + dx, y + dy),
                _ => move_to(ctx, memory, control, x, y + dy),
            }
        } else if x > view_right {
            move_to(ctx, memory, control, x + dx, y);
        }
    }
    if custom != 0 && flags & (OFN_ENABLETEMPLATE | OFN_ENABLETEMPLATEHANDLE) != 0 {
        let theirs = user::children(&ctx.shared.borrow().gui, custom);
        for control in theirs {
            let (x, y, _, _) = place(ctx, control);
            if y > view_bottom {
                move_to(ctx, memory, control, x, y + dy);
            } else if x > view_right {
                move_to(ctx, memory, control, x + dx, y);
            }
        }
        let (pw, ph) = client(ctx, dialog);
        user::set_window_pos(ctx, memory, custom, 0, 0, 0, pw, ph, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    user::invalidate(&mut ctx.shared.borrow_mut().gui, dialog, None, true, true);
}

/// Tell the program's dialog (an Explorer-style hook's) of `code`
/// (CDN_*) with WM_NOTIFY and an OFNOTIFY pointing to the OPENFILENAME:
/// its answer (DWL_MSGRESULT), 0 without one.
/// The listener (an item dialog's) told of the folder, the selection
/// or the type as well.
fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, code: u32) -> u32 {
    match code {
        CDN_FOLDERCHANGE => tell(ctx, memory, dialog, &Event::FolderChange),
        CDN_SELCHANGE => tell(ctx, memory, dialog, &Event::SelectionChange),
        CDN_TYPECHANGE => tell(ctx, memory, dialog, &Event::TypeChange),
        _ => 0,
    };
    notify_file(ctx, memory, dialog, code, None)
}

/// [`notify`]'s WM_NOTIFY, OFNOTIFY.pszFile `file` (in the dialog's
/// kind of text) if given: CDN_SHAREVIOLATION's file.
fn notify_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, code: u32, file: Option<&str>) -> u32 {
    let Some((custom, ofn, wide)) = with_state(ctx, dialog, |s| (s.custom, s.ofn, s.wide)) else {
        return 0;
    };
    if custom == 0 {
        return 0;
    }
    // OFNOTIFY: NMHDR (hwndFrom, idFrom, code), lpOFN, pszFile.
    let ptr = memory.ptr_size();
    let (size, ofn_at) = if ptr == 8 { (40, 24) } else { (20, 12) };
    let text: Vec<u8> = match file {
        Some(file) if wide => file.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect(),
        Some(file) => [crate::win32::crt::path_out(ctx, memory, file.as_bytes()), vec![0]].concat(),
        None => Vec::new(),
    };
    let block = user::scratch(ctx, size + text.len() as u32);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    let _ = memory.write_ptr(block, u64::from(dialog));
    let _ = memory.write_u32(block + 2 * ptr, code);
    let _ = memory.write_ptr(block + ofn_at, u64::from(ofn));
    if !text.is_empty() {
        let _ = memory.write_bytes(block + size, &text);
        let _ = memory.write_ptr(block + ofn_at + ptr, u64::from(block + size));
    }
    let answer = user::send(ctx, memory, custom, WM_NOTIFY, 0, block);
    user::free_scratch(ctx, block);
    answer
}

/// Tell the dialog's listener (an item dialog's, #749) of `event`: its
/// answer, 0 without one.
fn tell(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, event: &Event<'_>) -> u32 {
    let Some(Some((listener, key))) = with_state(ctx, dialog, |s| s.listener) else {
        return 0;
    };
    listener(ctx, memory, key, dialog, event)
}

/// The id of a registered message (RegisterWindowMessage).
fn registered(ctx: &ApiContext, name: &str) -> u32 {
    user::register_message(ctx, name)
}

/// List the folder the dialog is in, and show it in Look in.
fn fill_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let Some((folder, patterns, split)) = with_state(ctx, dialog, |s| (s.folder.clone(), patterns(s), s.split)) else {
        return;
    };
    let entries = folder_entries(ctx, &folder, &patterns);
    if split {
        fill_split(ctx, memory, dialog, &folder, entries);
        return;
    }
    let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(list) {
        window.control.items = entries.iter().map(|e| controls::list_item(shown(e).encode_utf16().collect(), u32::from(e.1))).collect();
        window.control.selected = -1;
        window.control.marked.clear();
        window.control.top = 0;
    }
    with_state(ctx, dialog, |s| s.entries = entries);
    let (look_in, current) = look_in_entries(ctx, &folder);
    let combo = controls::dialog_item_of(ctx, dialog, LOOK_IN_ID);
    let combo_list = controls::list_of(ctx, combo);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(combo_list) {
        window.control.items = look_in.iter().map(|(text, _)| controls::list_item(text.encode_utf16().collect(), 0)).collect();
    }
    with_state(ctx, dialog, |s| s.look_in = look_in.into_iter().map(|(_, path)| path).collect());
    user::send(ctx, memory, combo, CB_SETCURSEL, current as u32, 0);
    for hwnd in [list, combo] {
        user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
    }
}

/// An old-style template's lists (Windows 3.1's, as DlgDirList fills
/// them): lst1 the files, lst2 the folders (`[..]`, `[name]`) then the
/// drives (`[-c-]`), cmb2 the drives (`c:`), stc1 the folder in small
/// letters.
fn fill_split(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, folder: &str, entries: Vec<(String, bool)>) {
    let (folders, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|e| e.1);
    let drives: Vec<char> = look_in_entries(ctx, folder).0.into_iter().filter(|(_, path)| path.len() == 3).filter_map(|(_, path)| path.chars().next()).collect();
    let mut folder_items: Vec<(String, String)> = folders.iter().map(|(name, _)| (format!("[{name}]"), join(folder, name))).collect();
    folder_items.extend(drives.iter().map(|d| (format!("[-{}-]", d.to_ascii_lowercase()), format!("{d}:\\"))));
    let set_items = |hwnd: u32, items: Vec<String>| {
        let holder = controls::list_of(ctx, hwnd);
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(holder) {
            window.control.items = items.iter().map(|t| controls::list_item(t.encode_utf16().collect(), 0)).collect();
            window.control.selected = -1;
            window.control.marked.clear();
            window.control.top = 0;
        }
        user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
    };
    let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    set_items(list, files.iter().map(|(name, _)| name.clone()).collect());
    let folder_list = controls::dialog_item_of(ctx, dialog, FOLDER_LIST_ID);
    set_items(folder_list, folder_items.iter().map(|(text, _)| text.clone()).collect());
    let combo = controls::dialog_item_of(ctx, dialog, LOOK_IN_ID);
    set_items(combo, drives.iter().map(|d| format!("{}:", d.to_ascii_lowercase())).collect());
    let current = folder.chars().next().map(|c| c.to_ascii_uppercase());
    if let Some(index) = drives.iter().position(|&d| Some(d) == current) {
        user::send(ctx, memory, combo, CB_SETCURSEL, index as u32, 0);
    }
    with_state(ctx, dialog, |s| {
        s.entries = files;
        s.folders = folder_items.into_iter().map(|(_, path)| path).collect();
        s.look_in = drives.iter().map(|d| format!("{d}:\\")).collect();
    });
    if controls::dialog_item_of(ctx, dialog, FOLDER_TEXT_ID) != 0 {
        let units: Vec<u8> = folder.to_lowercase().encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let block = user::scratch(ctx, units.len() as u32);
        if block != 0 {
            let _ = memory.write_bytes(block, &units);
            let name = crate::kernel::pe::ImportName::ByName("SetDlgItemTextW".into());
            let _ = crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &name, &[dialog, FOLDER_TEXT_ID, block], 0);
            user::free_scratch(ctx, block);
        }
    }
}

/// Go into `folder`: list it, File name emptied (an old-style
/// template's showing the type's patterns), the hook told. The listener
/// may keep the dialog where it is (OnFolderChanging).
fn enter_folder(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, folder: String) {
    if tell(ctx, memory, dialog, &Event::FolderChanging(&folder)) != 0 {
        return;
    }
    let name = with_state(ctx, dialog, |s| {
        s.folder = folder;
        s.typed_patterns = None;
        if s.split {
            type_patterns(s)
        } else {
            String::new()
        }
    })
    .unwrap_or_default();
    set_file_name(ctx, dialog, &name);
    fill_list(ctx, memory, dialog);
    notify(ctx, memory, dialog, CDN_FOLDERCHANGE);
}

/// The folder a dialog shows.
pub fn folder(ctx: &ApiContext, dialog: u32) -> Option<String> {
    with_state(ctx, dialog, |s| s.folder.clone())
}

/// The file type a dialog has chosen (nFilterIndex: from 1, 0 the custom
/// filter); None without types.
pub fn type_index(ctx: &ApiContext, dialog: u32) -> Option<u32> {
    with_state(ctx, dialog, |s| filter_index_out(s)).flatten()
}

/// What File name holds, as text.
pub fn file_name(ctx: &ApiContext, dialog: u32) -> String {
    let edit = controls::dialog_item_of(ctx, dialog, FILE_EDIT_ID);
    ctx.shared.borrow().gui.window(edit).map(|w| String::from_utf16_lossy(&controls::edit_units(w))).unwrap_or_default()
}

/// Put `text` in File name (IFileDialog::SetFileName while it is up).
/// File name says `text` while the dialog is up, all of it selected (as
/// SetWindowText on the item dialog's File name combo box selects it):
/// IFileDialog::SetFileName from an event sink. Typing replaces it.
pub fn name_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, text: &str) {
    set_file_name(ctx, dialog, text);
    let edit = controls::dialog_item_of(ctx, dialog, FILE_EDIT_ID);
    user::send(ctx, memory, edit, EM_SETSEL, 0, u32::MAX);
}

pub fn set_file_name(ctx: &ApiContext, dialog: u32, text: &str) {
    let edit = controls::dialog_item_of(ctx, dialog, FILE_EDIT_ID);
    controls::edit_set_text(ctx, edit, text.encode_utf16().collect());
    user::invalidate(&mut ctx.shared.borrow_mut().gui, edit, None, true, false);
}

/// The entry selected (the caret's, in a list of several) in the list.
fn selected_entry(ctx: &ApiContext, dialog: u32) -> Option<(String, bool)> {
    let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    let selected = ctx.shared.borrow().gui.window(list).map(|w| w.control.selected)?;
    let index = usize::try_from(selected).ok()?;
    with_state(ctx, dialog, |s| s.entries.get(index).cloned()).flatten()
}

/// The files selected in the list, in its order.
fn selected_files(ctx: &ApiContext, dialog: u32) -> Vec<String> {
    let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    let marked = ctx
        .shared
        .borrow()
        .gui
        .window(list)
        .map(|w| if controls::lb_multi(w) { w.control.marked.clone() } else { usize::try_from(w.control.selected).into_iter().collect() })
        .unwrap_or_default();
    let mut marked = marked;
    marked.sort_unstable();
    let entries = with_state(ctx, dialog, |s| s.entries.clone()).unwrap_or_default();
    marked.into_iter().filter_map(|i| entries.get(i)).filter(|e| !e.1).map(|e| e.0.clone()).collect()
}

/// The list's selection changed: the file (or the files, each in quotes)
/// go into File name, and the hook is told.
fn selection_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    match selected_files(ctx, dialog).as_slice() {
        [] => {}
        [one] => set_file_name(ctx, dialog, one),
        several => set_file_name(ctx, dialog, &several.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(" ")),
    }
    let Some((old_hook, ofn)) = with_state(ctx, dialog, |s| (s.old_hook, s.ofn)) else {
        return;
    };
    if old_hook != 0 {
        // LBSELCHSTRING: (the list's id, its item | CD_LBSELCHANGE << 16).
        let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
        let index = ctx.shared.borrow().gui.window(list).map_or(0, |w| w.control.selected.max(0) as u32);
        let message = registered(ctx, LBSELCHSTRING);
        let _ = unicode::call_proc(ctx, memory, old_hook, dialog, message, FILE_LIST_ID, index & 0xFFFF);
        let _ = ofn;
    } else {
        notify(ctx, memory, dialog, CDN_SELCHANGE);
    }
}

/// A WM_COMMAND to the dialog from one of its controls.
pub fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) {
    match (id, code) {
        (1, _) => accept(ctx, memory, dialog),
        (2, _) => controls::end_dialog_with(ctx, dialog, 2),
        (FILE_LIST_ID, LBN_SELCHANGE) => selection_changed(ctx, memory, dialog),
        (FILE_LIST_ID, LBN_DBLCLK) => match selected_entry(ctx, dialog) {
            Some((name, true)) => {
                let folder = with_state(ctx, dialog, |s| s.folder.clone()).unwrap_or_default();
                enter_folder(ctx, memory, dialog, join(&folder, &name));
            }
            Some((name, false)) => {
                set_file_name(ctx, dialog, &name);
                accept(ctx, memory, dialog);
            }
            None => {}
        },
        // An old-style template's folders and drives.
        (FOLDER_LIST_ID, LBN_DBLCLK) => {
            let list = controls::dialog_item_of(ctx, dialog, FOLDER_LIST_ID);
            let selected = ctx.shared.borrow().gui.window(list).map_or(-1, |w| w.control.selected);
            let target = usize::try_from(selected).ok().and_then(|i| with_state(ctx, dialog, |s| s.folders.get(i).cloned()).flatten());
            if let Some(folder) = target {
                enter_folder(ctx, memory, dialog, folder);
            }
        }
        (TYPE_ID, CBN_SELCHANGE) => {
            let types = controls::dialog_item_of(ctx, dialog, TYPE_ID);
            let index = user::send(ctx, memory, types, CB_GETCURSEL, 0, 0);
            if index != u32::MAX {
                let (ofn, out) = with_state(ctx, dialog, |s| {
                    s.filter_index = index + 1;
                    s.typed_patterns = None;
                    (s.ofn, filter_index_out(s))
                })
                .unwrap_or((0, None));
                fill_list(ctx, memory, dialog);
                // The hook reads the new type in nFilterIndex.
                if let (true, Some(out)) = (ofn != 0, out) {
                    View::new(memory, &OPENFILENAME, ofn).set(memory, 6, out);
                }
                notify(ctx, memory, dialog, CDN_TYPECHANGE);
            }
        }
        (LOOK_IN_ID, CBN_SELCHANGE) => {
            let combo = controls::dialog_item_of(ctx, dialog, LOOK_IN_ID);
            let index = user::send(ctx, memory, combo, CB_GETCURSEL, 0, 0);
            let target = with_state(ctx, dialog, |s| s.look_in.get(index as usize).cloned()).flatten();
            if let Some(folder) = target {
                enter_folder(ctx, memory, dialog, folder);
            }
        }
        (HELP_ID, _) => {
            // HELPMSGSTRING to the owner (lParam the OPENFILENAME).
            if let Some((owner, ofn)) = with_state(ctx, dialog, |s| (s.owner, s.ofn)) {
                if owner != 0 {
                    let message = registered(ctx, HELPMSGSTRING);
                    user::send(ctx, memory, owner, message, dialog, ofn);
                }
            }
        }
        _ => {}
    }
}

/// A message box over the dialog, with its caption: the button chosen.
/// File name has the focus again after it, its text selected (to type
/// another name over it).
fn ask(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, text: &str, kind: u32) -> u32 {
    let (caption, wide) = with_state(ctx, dialog, |s| (s.caption.clone(), s.wide)).unwrap_or_default();
    let text: Vec<u16> = text.encode_utf16().collect();
    let caption: Vec<u16> = caption.encode_utf16().collect();
    let answer = controls::message_box_wide(ctx, memory, dialog, &text, &caption, kind, wide);
    let edit = controls::dialog_item_of(ctx, dialog, FILE_EDIT_ID);
    if edit != 0 && user::is_window(ctx, dialog) {
        user::set_focus(ctx, memory, edit);
        user::send(ctx, memory, edit, EM_SETSEL, 0, u32::MAX);
    }
    answer
}

/// Open / Save, or Enter: what File name says is chosen; a folder is
/// gone into, wildcards list what they match, nothing typed opens the
/// selected folder. The flags are honoured as Windows does: a missing
/// folder (OFN_PATHMUSTEXIST) or file (OFN_FILEMUSTEXIST, Open) is said
/// and the dialog stays; Save As over a file (OFN_OVERWRITEPROMPT) and
/// Open of a new one (OFN_CREATEPROMPT) ask first; several names in
/// quotes are several files (OFN_ALLOWMULTISELECT).
pub fn accept(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let typed = file_name(ctx, dialog);
    let Some(state) = state(ctx, dialog) else {
        return;
    };
    let (folder, flags, save) = (state.folder.clone(), state.flags, state.save);
    let validate = flags & OFN_NOVALIDATE == 0;
    let mut typed = typed.trim().to_string();
    if typed.is_empty() {
        if let Some((name, true)) = selected_entry(ctx, dialog) {
            enter_folder(ctx, memory, dialog, join(&folder, &name));
        }
        return;
    }
    let names = typed_names(&typed);
    if flags & OFN_ALLOWMULTISELECT != 0 && names.len() > 1 {
        let paths: Vec<String> = names.iter().map(|n| join(&folder, n)).collect();
        if validate && !save && flags & OFN_FILEMUSTEXIST != 0 {
            if let Some(missing) = paths.iter().find(|p| !exists(ctx, p)) {
                let text = format!("{}\nFile not found.\nCheck the file name and try again.", file_part(missing));
                ask(ctx, memory, dialog, &text, MB_OK_WARNING);
                return;
            }
        }
        if !paths.iter().all(|p| may_take(ctx, memory, dialog, &state, p)) {
            return;
        }
        conclude(ctx, memory, dialog, paths, false);
        return;
    }
    if let Some(one) = names.into_iter().next() {
        typed = one;
    }
    let typed = typed.trim_matches('"').trim();
    if typed.contains(['*', '?']) {
        let (place, patterns) = match folder_of(typed) {
            Some(place) => (Some(join(&folder, place)), file_part(typed).to_string()),
            None => (None, typed.to_string()),
        };
        with_state(ctx, dialog, |s| {
            if let Some(place) = place.clone() {
                s.folder = place;
            }
            s.typed_patterns = Some(patterns);
        });
        fill_list(ctx, memory, dialog);
        if place.is_some_and(|p| p != folder) {
            notify(ctx, memory, dialog, CDN_FOLDERCHANGE);
        }
        return;
    }
    let mut path = join(&folder, typed);
    if is_folder(ctx, &path) {
        enter_folder(ctx, memory, dialog, path);
        return;
    }
    if validate && flags & OFN_PATHMUSTEXIST != 0 && !folder_of(&path).is_some_and(|f| is_folder(ctx, f)) {
        let text = format!("{typed}\nPath does not exist.\nCheck the path and try again.");
        ask(ctx, memory, dialog, &text, MB_OK_WARNING);
        return;
    }
    // A name without an extension gets the type's or lpstrDefExt's (an
    // Open of a file there without it keeps none).
    let mut extension_different = false;
    if extension_of(&path).is_none() {
        if let Some(ext) = extension_to_add(&state) {
            let with = format!("{path}.{ext}");
            if save || exists(ctx, &with) || !exists(ctx, &path) {
                path = with;
            }
        }
    }
    if let Some(default) = state.default_ext.as_ref().filter(|d| !d.is_empty()) {
        extension_different = !extension_of(&path).is_some_and(|e| e.eq_ignore_ascii_case(default));
    }
    let name = file_part(&path).to_string();
    if validate && !save && flags & OFN_FILEMUSTEXIST != 0 && !exists(ctx, &path) {
        let text = format!("{name}\nFile not found.\nCheck the file name and try again.");
        ask(ctx, memory, dialog, &text, MB_OK_WARNING);
        return;
    }
    if !may_take(ctx, memory, dialog, &state, &path) {
        return;
    }
    // (An item dialog's listener may answer for the user: OnOverwrite.)
    if save && flags & OFN_OVERWRITEPROMPT != 0 && exists(ctx, &path) {
        match tell(ctx, memory, dialog, &Event::Overwrite(&path)) {
            1 => {}
            2 => return,
            _ => {
                let text = format!("{name} already exists.\nDo you want to replace it?");
                if ask(ctx, memory, dialog, &text, MB_YESNO_WARNING) != IDYES {
                    return;
                }
            }
        }
    }
    if !save && flags & OFN_CREATEPROMPT != 0 && !exists(ctx, &path) {
        let text = format!("{name}\nThis file does not exist.\nDo you want to create it?");
        if ask(ctx, memory, dialog, &text, MB_YESNO_WARNING) != IDYES {
            return;
        }
    }
    conclude(ctx, memory, dialog, vec![path], extension_different);
}

/// Whether the host file behind `path` is read-only.
fn read_only(ctx: &ApiContext, path: &str) -> bool {
    host_folder(ctx, path).and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| !m.is_dir() && m.permissions().readonly())
}

/// Whether `path` is a file open elsewhere that an open of it (for
/// reading, and writing too to save over it) would be refused: a
/// sharing violation.
fn in_use(ctx: &ApiContext, path: &str, save: bool) -> bool {
    use crate::win32::shares::{FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
    let Some(host) = host_folder(ctx, path).filter(|p| p.is_file()) else {
        return false;
    };
    let uses = FILE_SHARE_READ | if save { FILE_SHARE_WRITE } else { 0 };
    crate::win32::shares::with(|s| s.check(&host.to_string_lossy(), uses, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)).is_err()
}

/// Whether `path` may be chosen, as Windows has it (#748): with
/// OFN_NOREADONLYRETURN not a read-only file ("This file is set to
/// read-only."); without OFN_SHAREAWARE not a file open elsewhere
/// without sharing ("This file is in use."), unless the hook takes it
/// (CDN_SHAREVIOLATION, or SHAREVISTRING to an old-style hook,
/// answering OFN_SHARENOWARN or OFN_SHAREFALLTHROUGH) or the listener
/// does (OnShareViolation: FDESVR_ACCEPT; FDESVR_REFUSE keeps the
/// dialog up without a word). Else the dialog stays up.
fn may_take(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, state: &State, path: &str) -> bool {
    let name = file_part(path);
    if state.flags & OFN_NOREADONLYRETURN != 0 && read_only(ctx, path) {
        let text = format!("{name}\nThis file is set to read-only.\nTry again with a different file name.");
        ask(ctx, memory, dialog, &text, MB_OK_WARNING);
        return false;
    }
    if state.flags & OFN_SHAREAWARE != 0 || !in_use(ctx, path, state.save) {
        return true;
    }
    let answer = if state.listener.is_some() {
        match tell(ctx, memory, dialog, &Event::ShareViolation(path)) {
            2 => return false,
            answer => answer,
        }
    } else if state.custom != 0 {
        notify_file(ctx, memory, dialog, CDN_SHAREVIOLATION, Some(path))
    } else if state.old_hook != 0 {
        // (lpstrFile names the file.)
        if state.ofn != 0 {
            let _ = write_choice(ctx, memory, state.ofn, state.wide, &Choice::one(path, None));
        }
        let message = registered(ctx, SHAREVISTRING);
        unicode::call_proc(ctx, memory, state.old_hook, dialog, message, 0, state.ofn).unwrap_or(0)
    } else {
        OFN_SHAREWARN
    };
    if answer != OFN_SHAREWARN {
        return true;
    }
    let text = format!("{name}\nThis file is in use.\nEnter a new name or close the file that's open in another program.");
    ask(ctx, memory, dialog, &text, MB_OK_WARNING);
    false
}

/// The files are chosen: written into the OPENFILENAME (too small an
/// lpstrFile ends the dialog with FNERR_BUFFERTOOSMALL), the hook asked
/// (CDN_FILEOK, FILEOKSTRING: an answer other than 0 keeps the dialog
/// up), the current directory moved to their folder, and the dialog
/// ends.
fn conclude(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, paths: Vec<String>, extension_different: bool) {
    let Some(state) = state(ctx, dialog) else {
        return;
    };
    let check = controls::dialog_item_of(ctx, dialog, READ_ONLY_ID);
    let read_only = check != 0 && user::send(ctx, memory, check, BM_GETCHECK, 0, 0) & 3 == 1;
    let choice = Choice {
        paths,
        filter_index: filter_index_out(&state),
        read_only,
        extension_different,
        patterns: state.typed_patterns.clone().unwrap_or_else(|| type_patterns(&state)),
    };
    if state.ofn != 0 {
        if let Err(needed) = write_choice(ctx, memory, state.ofn, state.wide, &choice) {
            write_needed(memory, state.ofn, needed);
            set_extended_error(ctx, FNERR_BUFFERTOOSMALL);
            controls::end_dialog_with(ctx, dialog, 0);
            return;
        }
    }
    // An item dialog's OnFileOk, while the dialog is up (#749).
    if tell(ctx, memory, dialog, &Event::FileOk(&choice)) != 0 {
        return;
    }
    if state.custom != 0 && notify(ctx, memory, dialog, CDN_FILEOK) != 0 {
        return;
    }
    let file_ok = registered(ctx, FILEOKSTRING);
    if state.custom != 0 && state.flags & OFN_ENABLEHOOK != 0 && user::send(ctx, memory, state.custom, file_ok, 0, state.ofn) != 0 {
        return;
    }
    if state.old_hook != 0 && unicode::call_proc(ctx, memory, state.old_hook, dialog, file_ok, 0, state.ofn).unwrap_or(0) != 0 {
        return;
    }
    if let Some(folder) = choice.paths.first().and_then(|p| folder_of(p)) {
        ctx.shared.borrow_mut().current_dir = folder.as_bytes().to_vec();
    }
    with_state(ctx, dialog, |s| s.chosen = Some(choice));
    controls::end_dialog_with(ctx, dialog, 1);
}

/// A CDM_* message to the dialog (from the program's hook): its answer,
/// None for another message. Text goes in the dialog's kind (UTF-16 for
/// a W caller, the code page for an A caller), up to `wparam`
/// characters; the answer is the size it needs with its NUL.
pub fn custom_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    if !(CDM_GETSPEC..=CDM_SETDEFEXT).contains(&msg) {
        return None;
    }
    let state = state(ctx, dialog)?;
    let put = |memory: &mut dyn GuestMemory, text: &str| put_text(memory, state.wide, text, wparam, lparam);
    Some(match msg {
        CDM_GETSPEC => put(memory, &file_name(ctx, dialog)),
        CDM_GETFILEPATH if explorer(state.flags) => {
            let typed = file_name(ctx, dialog);
            let typed = typed.trim().trim_matches('"');
            let path = if typed.is_empty() { state.folder.clone() } else { join(&state.folder, typed) };
            put(memory, &path)
        }
        CDM_GETFOLDERPATH => put(memory, &state.folder),
        // The folder's item ID list (the shell's, as SHGetPathFromIDList
        // reads it), copied when it fits in `wparam` bytes: its size.
        CDM_GETFOLDERIDLIST => {
            let list = [crate::win32::shellfolder::path_items("", &state.folder).unwrap_or_default(), vec![0, 0]].concat();
            if lparam != 0 && list.len() as u32 <= wparam {
                let _ = memory.write_bytes(lparam, &list);
            }
            list.len() as u32
        }
        CDM_SETCONTROLTEXT => {
            let name = crate::kernel::pe::ImportName::ByName(if state.wide { "SetDlgItemTextW" } else { "SetDlgItemTextA" }.into());
            let _ = crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &name, &[dialog, wparam, lparam], 0);
            1
        }
        CDM_HIDECONTROL if explorer(state.flags) => {
            let control = controls::dialog_item_of(ctx, dialog, wparam);
            if control != 0 {
                user::show_window(ctx, memory, control, 0);
            }
            1
        }
        CDM_SETDEFEXT => {
            let ext = read_text(memory, lparam, state.wide);
            with_state(ctx, dialog, |s| s.default_ext = Some(ext.trim_start_matches('.').to_string()));
            1
        }
        // An old-style dialog has no file path to give nor controls to
        // hide.
        CDM_HIDECONTROL => 0,
        _ => u32::MAX,
    })
}

/// `text` into a buffer of `size` characters at `va` (as much as fits,
/// NUL-terminated): its size with the NUL.
fn put_text(memory: &mut dyn GuestMemory, wide: bool, text: &str, size: u32, va: u32) -> u32 {
    if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        if va != 0 && size > 0 {
            unicode::write_wide(memory, va, &units[..units.len().min(size as usize - 1)], true);
        }
        units.len() as u32 + 1
    } else {
        let bytes = unicode::string_to_cp(text);
        if va != 0 && size > 0 {
            let _ = memory.write_bytes(va, &[&bytes[..bytes.len().min(size as usize - 1)], b"\0"].concat());
        }
        bytes.len() as u32 + 1
    }
}

/// The dialog's outcome, its state let go: what was chosen, if anything.
pub fn finish(ctx: &ApiContext, dialog: u32) -> Option<Choice> {
    let state = ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.remove(&dialog)?;
    state.chosen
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
        // No extension: nFileExtension is 0, as Windows (and Wine) give it.
        assert_eq!(name_offsets(b"C:\\a\\name"), (5, 0));
        assert_eq!(name_offsets(b"C:\\a.d\\name"), (7, 0), "a dot in a folder is no extension");
    }

    /// File name's text as names: quoted ones each (several files), else
    /// the whole text.
    #[test]
    fn quoted_names_are_several_files() {
        assert_eq!(typed_names("\"a b.txt\" \"Żaba.txt\""), ["a b.txt", "Żaba.txt"]);
        assert_eq!(typed_names("plain name.txt"), ["plain name.txt"]);
        assert_eq!(typed_names("\"one.txt\""), ["one.txt"]);
    }

    /// The extension a name typed without one gets (Wine's rules): the
    /// type's first pattern's when lpstrDefExt is set at all, else
    /// lpstrDefExt; a type of wildcards gives lpstrDefExt; nothing without
    /// lpstrDefExt.
    #[test]
    fn a_name_without_an_extension_gets_the_types_or_lpstrdefexts() {
        let state = |patterns: &str, default: Option<&str>| State {
            filter: vec![("x".into(), patterns.into())],
            filter_index: 1,
            default_ext: default.map(str::to_string),
            ..State::default()
        };
        assert_eq!(extension_to_add(&state("*.abc;*.def", Some("txt"))).as_deref(), Some("abc"));
        assert_eq!(extension_to_add(&state("*.abc", Some(""))).as_deref(), Some("abc"), "an empty lpstrDefExt takes the type's");
        assert_eq!(extension_to_add(&state("*.*", Some("txt"))).as_deref(), Some("txt"));
        assert_eq!(extension_to_add(&state("*.a?c", Some("txt"))).as_deref(), Some("txt"));
        assert_eq!(extension_to_add(&state("*.*", Some(""))), None);
        assert_eq!(extension_to_add(&state("*.abc", None)), None, "no lpstrDefExt, no extension");
    }

    /// lpstrFile for several files: the folder, then the names, each
    /// NUL-terminated, then another NUL (Explorer-style); or the folder
    /// and the names separated by spaces (the old style). One file is its
    /// path, with a second NUL when several could have been chosen.
    #[test]
    fn several_files_are_the_folder_and_their_names() {
        let several = Choice { paths: vec!["C:\\Dokumenty\\a.txt".into(), "C:\\Dokumenty\\Żaba.txt".into()], ..Choice::default() };
        assert_eq!(file_text(&several, OFN_ALLOWMULTISELECT | OFN_EXPLORER), "C:\\Dokumenty\0a.txt\0Żaba.txt\0\0");
        assert_eq!(file_text(&several, OFN_ALLOWMULTISELECT), "C:\\Dokumenty a.txt Żaba.txt\0");
        let root = Choice { paths: vec!["C:\\a.txt".into(), "C:\\b.txt".into()], ..Choice::default() };
        assert_eq!(file_text(&root, OFN_ALLOWMULTISELECT | OFN_EXPLORER), "C:\\\0a.txt\0b.txt\0\0", "a drive's root keeps its backslash");
        let one = Choice::one("C:\\a.txt", None);
        assert_eq!(file_text(&one, OFN_ALLOWMULTISELECT | OFN_EXPLORER), "C:\\a.txt\0\0");
        assert_eq!(file_text(&one, OFN_EXPLORER), "C:\\a.txt\0");
    }

    /// The Look in combo: the drive's root and the folders down to the
    /// one shown, indented, that one current.
    #[test]
    fn look_in_shows_the_folders_down_to_the_current_one() {
        let (ctx, _drive) = context();
        let (entries, current) = look_in_entries(&ctx, "C:\\Dokumenty\\Żółw");
        let c: Vec<(String, String)> = entries.into_iter().filter(|(_, p)| p.starts_with("C:")).collect();
        assert_eq!(
            c,
            [
                ("C:\\".to_string(), "C:\\".to_string()),
                ("   Dokumenty".into(), "C:\\Dokumenty".into()),
                ("      Żółw".into(), "C:\\Dokumenty\\Żółw".into())
            ]
        );
        let (entries, current_root) = look_in_entries(&ctx, "C:\\");
        assert_eq!(entries[current_root].1, "C:\\");
        let _ = current;
    }

    /// What a hook procedure of the test's does (it stands for the
    /// program's): told each call, its answer.
    type Hook = Box<dyn FnMut(&mut Memory, [u32; 4]) -> u32>;

    /// A hook procedure's address, called through `Memory::call_guest_ex`.
    const HOOK: u32 = 0x5000_0000;

    /// Memory anywhere, made as it is written, of a 32- or 64-bit process;
    /// a call of HOOK goes to `hook`.
    struct Memory {
        bytes: std::collections::BTreeMap<u32, u8>,
        ptr: u32,
        hook: Option<Hook>,
    }

    impl Memory {
        fn new(ptr: u32) -> Self {
            Memory { bytes: Default::default(), ptr, hook: None }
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
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            if func != HOOK || args.len() < 4 {
                return None;
            }
            let mut hook = self.hook.take()?;
            let answer = hook(self, [args[0], args[1], args[2], args[3]]);
            self.hook = Some(hook);
            Some(answer)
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
        ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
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
    const TEMPLATE: u32 = 0x4_0000;
    const BUFFER: u32 = 0x4_8000;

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

    fn set_flags(memory: &mut Memory, flags: u32) {
        View::new(memory, &OPENFILENAME, OFN).set(memory, 13, flags);
    }

    fn field(memory: &mut Memory, index: usize) -> u32 {
        View::new(memory, &OPENFILENAME, OFN).get32(memory, index)
    }

    fn read_back(memory: &mut Memory, va: u32, wide: bool) -> String {
        read_text(memory, va, wide)
    }

    /// Keys the keyboard gives: each character a unit, `\n` Enter; a
    /// script step keeps the dialog waiting for them.
    fn keys(ctx: &ApiContext, text: &str) {
        let mut shared = ctx.shared.borrow_mut();
        for unit in text.encode_utf16() {
            let (vk, ch) = if unit == u16::from(b'\n') { (0x0D, 13) } else { (0, u32::from(unit)) };
            shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: true, ch: Some(ch), origin: None, given: None });
            shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: false, ch: None, origin: None, given: None });
        }
        shared.gui.script = Some(["t 30"].map(String::from).into());
    }

    /// Typed keys, then Enter.
    fn type_and_enter(ctx: &ApiContext, text: &str) {
        keys(ctx, &format!("{text}\n"));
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
                let path = read_back(&mut memory, FILE, wide);
                let title = read_back(&mut memory, TITLE, wide);
                let offsets = (field(&mut memory, 14), field(&mut memory, 15));
                if wide {
                    assert_eq!(path, "C:\\Dokumenty\\€żй😀.txt", "ptr {ptr}");
                    assert_eq!(title, "€żй😀.txt");
                    assert_eq!(offsets, (13, 19), "UTF-16 units: the emoji is two");
                } else {
                    // Through the code page: ż as its best fit z (#707),
                    // what it lacks (й, each half of the emoji) '?', never
                    // a unit's low byte (й's 0x39 '9').
                    let bytes = memory.read_bytes(FILE, 23).unwrap();
                    assert_eq!(bytes, [unicode::string_to_cp("C:\\Dokumenty\\€żй😀.txt"), vec![0]].concat(), "ptr {ptr}");
                    assert_eq!(&bytes[14..18], b"z???", "ptr {ptr}");
                    assert_eq!(offsets, (13, 19));
                }
                assert_eq!(extended_error(&ctx), 0);
            }
        }
    }

    /// The dialog is a Unicode window for a W caller (IsWindowUnicode),
    /// its title and file types whole; it lists the folder lpstrFile
    /// names (its Polish names whole, folders first, `..` above them,
    /// the files of the type chosen) and shows it in Look in; File name
    /// holds the name.
    /// Windows 95 Notepad's Open (#740): lpstrFile "*.txt", no initial
    /// folder, the current one "C:\\Dokumenty": the list is that folder's
    /// files the pattern matches, File name keeps the pattern, and the
    /// pattern typed again (Enter) only lists anew.
    #[test]
    fn a_pattern_in_lpstr_file_filters_the_current_folder() {
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().current_dir = b"C:\\Dokumenty".to_vec();
        let mut memory = Memory::new(4);
        let request = Request {
            filter: vec![("Text Documents".into(), "*.txt".into()), ("All Files (*.*)".into(), "*.*".into())],
            custom_filter: Some((String::new(), "*.txt".into())),
            filter_index: 1,
            file: "*.bmp".into(),
            ..Request::default()
        };
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        let items = || -> Vec<String> {
            let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
            let window = ctx.shared.borrow().gui.window(list).cloned().unwrap();
            window.control.items.iter().map(|item| String::from_utf16_lossy(&controls::item_units(item))).collect()
        };
        assert_eq!(file_name(&ctx, dialog), "*.bmp");
        assert_eq!(items(), ["[..]", "[Żółw]", "obraz.bmp"]);
        set_file_name(&ctx, dialog, "*.txt");
        accept(&ctx, &mut memory, dialog);
        assert!(with_state(&ctx, dialog, |s| s.chosen.is_none()).unwrap(), "a pattern chooses nothing");
        assert_eq!(items(), ["[..]", "[Żółw]", "notatki.TXT", "Żaba.txt", "Zażółć gęślą.txt"]);
    }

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
            let list = controls::list_of(&ctx, controls::dialog_item_of(&ctx, dialog, id));
            window(list).control.items.iter().map(|item| String::from_utf16_lossy(&controls::item_units(item))).collect()
        };
        let look_in = || {
            let combo = window(controls::list_of(&ctx, controls::dialog_item_of(&ctx, dialog, LOOK_IN_ID)));
            String::from_utf16_lossy(&controls::item_units(&combo.control.items[combo.control.selected as usize])).trim().to_string()
        };
        assert_eq!(items(FILE_LIST_ID), ["[..]", "[Żółw]", "notatki.TXT", "Żaba.txt", "Zażółć gęślą.txt"], "Ż beside Z, not after it");
        assert_eq!(items(TYPE_ID), ["Pliki tekstowe — ż", "Wszystkie"]);
        assert_eq!(look_in(), "Dokumenty");
        // Read only is shown without OFN_HIDEREADONLY.
        assert_ne!(controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID), 0);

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
        accept(&ctx, &mut memory, dialog);
        assert_eq!(look_in(), "Żółw");
        assert_eq!(items(FILE_LIST_ID), ["[..]"]);
        assert_eq!(file_name(&ctx, dialog), "");
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
            w.control.selected = 0;
        }
        command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_DBLCLK);
        assert_eq!(look_in(), "Dokumenty");

        // Look in goes to a folder above.
        let combo = controls::dialog_item_of(&ctx, dialog, LOOK_IN_ID);
        let root = with_state(&ctx, dialog, |s| s.look_in.iter().position(|p| p == "C:\\")).flatten().unwrap();
        user::send(&ctx, &mut memory, combo, CB_SETCURSEL, root as u32, 0);
        command(&ctx, &mut memory, dialog, LOOK_IN_ID, CBN_SELCHANGE);
        assert_eq!(items(FILE_LIST_ID), ["[Dokumenty]"]);
        set_file_name(&ctx, dialog, "Dokumenty");
        accept(&ctx, &mut memory, dialog);

        // Wildcards list what they match.
        set_file_name(&ctx, dialog, "ż*");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(items(FILE_LIST_ID), ["[..]", "[Żółw]", "Żaba.txt"]);

        // A name is chosen, with the type in effect.
        set_file_name(&ctx, dialog, "Nowy plik — ł");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(window(dialog).dlg_result, Some(1));
        assert_eq!(
            finish(&ctx, dialog),
            Some(Choice { patterns: "ż*".into(), ..Choice::one("C:\\Dokumenty\\Nowy plik — ł", Some(2)) }),
            "no lpstrDefExt"
        );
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
            assert_eq!((request.filter_index, request.default_ext.as_deref(), request.wide), (2, Some("txt"), false));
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
            let _ = crate::win32::write_cstr(&mut memory, FILE, "C:\\Żółw\\漢字.txt".as_bytes());
            let thread = memory.current_thread();
            let path = "C:\\Dokumenty\\Zażółć 🐢.txt";
            {
                let _utf8 = crate::win32::crt::PathText::utf8(&ctx, thread);
                assert_eq!(read_request(&ctx, &mut memory, OFN, false, false).file, "C:\\Żółw\\漢字.txt");
                assert_eq!(write_choice(&ctx, &mut memory, OFN, false, &Choice::one(path, Some(1))), Ok(()));
                assert_eq!(read_cstr(&mut memory, FILE), path.as_bytes());
                let name = path.len() - "Zażółć 🐢.txt".len();
                assert_eq!((view.get32(&mut memory, 14), view.get32(&mut memory, 15)), (name as u32, path.len() as u32 - 3), "offsets in its bytes");
            }
            assert_eq!(write_choice(&ctx, &mut memory, OFN, false, &Choice::one(path, Some(1))), Ok(()));
            assert_eq!(read_cstr(&mut memory, FILE), unicode::string_to_cp(path), "the program's call: the code page");
        }
    }

    /// #706 with #740: several files chosen by OTW's own A call come back
    /// as the folder and the names in UTF-8, nFileOffset past the folder
    /// in its bytes; the program's own call has them in the code page,
    /// the offset in its bytes; a W call in UTF-16 units.
    #[test]
    fn several_files_chosen_by_an_a_call_of_otws_own_are_utf8() {
        let ctx = ApiContext::default();
        let choice = Choice { paths: vec!["C:\\Żółw\\a ę.txt".into(), "C:\\Żółw\\漢字.txt".into()], filter_index: Some(1), ..Choice::default() };
        for ptr in [4, 8] {
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, false, "", "", 1);
            set_flags(&mut memory, OFN_ALLOWMULTISELECT | OFN_EXPLORER);
            let view = View::new(&memory, &OPENFILENAME, OFN);
            let thread = memory.current_thread();
            {
                let _utf8 = crate::win32::crt::PathText::utf8(&ctx, thread);
                assert_eq!(write_choice(&ctx, &mut memory, OFN, false, &choice), Ok(()));
                let expected = "C:\\Żółw\0a ę.txt\0漢字.txt\0\0";
                assert_eq!(memory.read_bytes(FILE, expected.len()).unwrap(), expected.as_bytes());
                assert_eq!(view.get32(&mut memory, 14), "C:\\Żółw".len() as u32 + 1);
            }
            assert_eq!(write_choice(&ctx, &mut memory, OFN, false, &choice), Ok(()));
            let expected = unicode::string_to_cp("C:\\Żółw\0a ę.txt\0漢字.txt\0\0");
            assert_eq!(memory.read_bytes(FILE, expected.len()).unwrap(), expected);
            assert_eq!(view.get32(&mut memory, 14), unicode::string_to_cp("C:\\Żółw").len() as u32 + 1);
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, true, "", "", 1);
            set_flags(&mut memory, OFN_ALLOWMULTISELECT | OFN_EXPLORER);
            assert_eq!(write_choice(&ctx, &mut memory, OFN, true, &choice), Ok(()));
            assert_eq!(view.get32(&mut memory, 14), "C:\\Żółw".encode_utf16().count() as u32 + 1);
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
            accept(&ctx, &mut memory, dialog);
            assert_eq!(finish(&ctx, dialog).map(|c| c.paths), Some(vec!["C:\\Dokumenty\\Zażółć 漢字.txt".to_string()]), "wide {wide}");

            let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
            let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
            let at = with_state(&ctx, dialog, |s| s.entries.iter().position(|(n, _)| n == "Zażółć gęślą.txt")).flatten().unwrap();
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
                w.control.selected = at as i32;
            }
            command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_DBLCLK);
            assert_eq!(finish(&ctx, dialog).map(|c| c.paths), Some(vec!["C:\\Dokumenty\\Zażółć gęślą.txt".to_string()]), "wide {wide}");
        }
    }

    /// #706: nFileOffset and nFileExtension count characters of the W
    /// path (an emoji two), not its UTF-8 bytes.
    #[test]
    fn a_file_dialog_names_offsets_are_in_utf16_units() {
        let path = crate::win32::crt::path_wide("C:\\Zażółć 🐢\\漢字.txt".as_bytes());
        assert_eq!(name_offsets(&path), (13, 16));
        // No extension: 0, as Wine gives it (#740).
        assert_eq!(name_offsets(&crate::win32::crt::path_wide(b"C:\\a.b\\name")), (7, 0));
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

    /// lpstrFile too small: Err with the size it needs (in its
    /// characters, a second NUL for several), nothing written.
    #[test]
    fn a_path_longer_than_lpstr_file_is_not_written() {
        let ctx = ApiContext::default();
        for wide in [true, false] {
            let mut memory = Memory::new(4);
            ofn(&mut memory, wide, "", "", 1);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 8, 10);
            assert_eq!(write_choice(&ctx, &mut memory, OFN, wide, &Choice::one("C:\\Dokumenty\\x.txt", Some(1))), Err(19));
            assert_eq!(read_back(&mut memory, FILE, wide), "");
            set_flags(&mut memory, OFN_ALLOWMULTISELECT | OFN_EXPLORER);
            assert_eq!(write_choice(&ctx, &mut memory, OFN, wide, &Choice::one("C:\\Dokumenty\\x.txt", Some(1))), Err(20));
        }
    }

    /// GetSaveFileName with too small an lpstrFile: FALSE,
    /// CommDlgExtendedError FNERR_BUFFERTOOSMALL and the size needed in
    /// lpstrFile's first two bytes (Wine's tests, MSDN). A struct of
    /// another size: CDERR_STRUCTSIZE, no dialog.
    #[test]
    fn too_small_an_lpstr_file_says_the_size_it_needs() {
        for wide in [true, false] {
            let (ctx, _drive) = context();
            let mut memory = Memory::new(4);
            ofn(&mut memory, wide, "", "C:\\Dokumenty", 1);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 8, 8);
            type_and_enter(&ctx, "długa nazwa");
            assert_eq!(get_file_name(&ctx, &mut memory, OFN, true, wide), 0);
            assert_eq!(extended_error(&ctx), FNERR_BUFFERTOOSMALL);
            // "C:\Dokumenty\długa nazwa.txt" and its NUL.
            assert_eq!(memory.read_bytes(FILE, 2).unwrap(), [29, 0], "wide {wide}");

            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 0, 60);
            assert_eq!(get_file_name(&ctx, &mut memory, OFN, true, wide), 0);
            assert_eq!(extended_error(&ctx), CDERR_STRUCTSIZE);
        }
    }

    /// OFN_FILEMUSTEXIST: an Open of a name that is not there says "File
    /// not found" and the dialog stays; then a name that is. The flag
    /// sets OFN_PATHMUSTEXIST too (Windows writes it back).
    #[test]
    fn a_file_that_must_exist_is_looked_for() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        ofn(&mut memory, true, "", "C:\\Dokumenty", 2);
        set_flags(&mut memory, OFN_FILEMUSTEXIST | OFN_EXPLORER);
        // The name, Enter; Enter on the box; another name, Enter.
        keys(&ctx, "brak.bmp\n\nobraz.bmp\n");
        assert_eq!(get_file_name(&ctx, &mut memory, OFN, false, true), 1);
        assert_eq!(read_back(&mut memory, FILE, true), "C:\\Dokumenty\\obraz.bmp");
        assert_eq!(field(&mut memory, 13) & OFN_PATHMUSTEXIST, OFN_PATHMUSTEXIST);
    }

    /// The same checks without typing: a missing file or folder keeps the
    /// dialog up (a message box said why), OFN_NOVALIDATE takes any name,
    /// a typed name without an extension finds the file with the type's
    /// extension, OFN_CREATEPROMPT asks (no one to ask: Yes).
    #[test]
    fn missing_files_and_folders_keep_the_dialog_up() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        let request = |flags: u32| Request {
            wide: true,
            filter: vec![("Tekst".into(), "*.txt".into())],
            filter_index: 1,
            file: "C:\\Dokumenty\\".into(),
            default_ext: Some("txt".into()),
            flags,
            ..Request::default()
        };
        let try_name = |memory: &mut Memory, flags: u32, name: &str| -> Option<String> {
            let (dialog, _) = open(&ctx, memory, &request(flags), 0).unwrap();
            set_file_name(&ctx, dialog, name);
            accept(&ctx, memory, dialog);
            let chosen = finish(&ctx, dialog);
            user::destroy_window(&ctx, memory, dialog);
            chosen.map(|c| c.paths.join("|"))
        };
        let path = |c: Option<String>| c;
        let must = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER;
        assert_eq!(path(try_name(&mut memory, must, "brak")), None);
        assert_eq!(path(try_name(&mut memory, must, "Żaba")).as_deref(), Some("C:\\Dokumenty\\Żaba.txt"), "found with the type's extension");
        assert_eq!(path(try_name(&mut memory, must, "nie ma\\x.txt")), None, "no such folder");
        assert_eq!(path(try_name(&mut memory, OFN_PATHMUSTEXIST | OFN_EXPLORER, "nowy")).as_deref(), Some("C:\\Dokumenty\\nowy.txt"));
        assert_eq!(path(try_name(&mut memory, must | OFN_NOVALIDATE, "brak")).as_deref(), Some("C:\\Dokumenty\\brak.txt"));
        assert_eq!(path(try_name(&mut memory, OFN_CREATEPROMPT | OFN_EXPLORER, "nowy")).as_deref(), Some("C:\\Dokumenty\\nowy.txt"));
    }

    /// OFN_OVERWRITEPROMPT: Save As over a file there asks "… already
    /// exists. Do you want to replace it?"; No keeps the dialog up (File
    /// name selected, to type another over it), Yes chooses it.
    /// OFN_CREATEPROMPT on Open asks before a new name.
    #[test]
    fn save_as_over_a_file_asks_to_replace_it() {
        for (save, flags, name, other) in [(true, OFN_OVERWRITEPROMPT, "Żaba.txt", "nowy.txt"), (false, OFN_CREATEPROMPT, "nowy.txt", "Żaba.txt")] {
            for yes in [false, true] {
                let (ctx, _drive) = context();
                let mut memory = Memory::new(4);
                ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
                set_flags(&mut memory, flags | OFN_EXPLORER);
                // The name, Enter; Yes (Enter), or No ('n') and another
                // name (no question for it).
                keys(&ctx, &if yes { format!("{name}\n\n") } else { format!("{name}\nn{other}\n") });
                assert_eq!(get_file_name(&ctx, &mut memory, OFN, save, true), 1, "{name}");
                let chosen = if yes { name } else { other };
                assert_eq!(read_back(&mut memory, FILE, true), format!("C:\\Dokumenty\\{chosen}"), "yes {yes}");
            }
        }
    }

    /// The current directory moves to the chosen file's folder, unless
    /// OFN_NOCHANGEDIR; a dialog with no lpstrFile folder nor
    /// lpstrInitialDir opens in the current directory.
    #[test]
    fn the_current_directory_follows_the_choice_unless_nochangedir() {
        for (flags, after) in [(OFN_EXPLORER, "C:\\Dokumenty"), (OFN_EXPLORER | OFN_NOCHANGEDIR, "C:\\")] {
            let (ctx, _drive) = context();
            let mut memory = Memory::new(4);
            ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
            set_flags(&mut memory, flags);
            type_and_enter(&ctx, "x");
            assert_eq!(get_file_name(&ctx, &mut memory, OFN, true, true), 1);
            assert_eq!(ctx.shared.borrow().current_dir, after.as_bytes());
        }
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().current_dir = "C:\\Dokumenty\\Żółw".as_bytes().to_vec();
        assert_eq!(first_folder(&ctx, &Request::default()), "C:\\Dokumenty\\Żółw");
        assert_eq!(first_folder(&ctx, &Request { initial_dir: "..".into(), ..Request::default() }), "C:\\Dokumenty");
    }

    /// The "Open as read-only" box: there unless OFN_HIDEREADONLY, ticked
    /// by OFN_READONLY, its state OFN_READONLY on return.
    #[test]
    fn the_read_only_box_is_returned_in_the_flags() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
        set_flags(&mut memory, OFN_READONLY | OFN_EXPLORER);
        let request = read_request(&ctx, &mut memory, OFN, false, true);
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        let check = controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID);
        assert_eq!(user::send(&ctx, &mut memory, check, BM_GETCHECK, 0, 0), 1, "ticked by OFN_READONLY");
        set_file_name(&ctx, dialog, "Żaba.txt");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(field(&mut memory, 13) & OFN_READONLY, OFN_READONLY);
        finish(&ctx, dialog);

        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        let check = controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID);
        user::send(&ctx, &mut memory, check, BM_SETCHECK, 0, 0);
        set_file_name(&ctx, dialog, "Żaba.txt");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(field(&mut memory, 13) & OFN_READONLY, 0, "unticked: cleared");
        finish(&ctx, dialog);

        let hidden = Request { flags: OFN_HIDEREADONLY | OFN_EXPLORER, ..request };
        let (dialog, _) = open(&ctx, &mut memory, &hidden, 0).unwrap();
        assert_eq!(controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID), 0);
    }

    /// Several files chosen in the list (OFN_ALLOWMULTISELECT, a list of
    /// several selected): File name holds them in quotes; lpstrFile gets
    /// the folder and the names, NUL-separated with OFN_EXPLORER (and
    /// nFileOffset just past the folder), space-separated without. 32 and
    /// 64-bit, W and A.
    #[test]
    fn several_files_chosen_come_back_as_the_folder_and_their_names() {
        for ptr in [4, 8] {
            for wide in [true, false] {
                for explorer in [true, false] {
                    let (ctx, _drive) = context();
                    let mut memory = Memory::new(ptr);
                    ofn(&mut memory, wide, "", "C:\\Dokumenty", 2);
                    set_flags(&mut memory, OFN_ALLOWMULTISELECT | OFN_HIDEREADONLY | if explorer { OFN_EXPLORER } else { 0 });
                    let request = read_request(&ctx, &mut memory, OFN, false, wide);
                    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
                    let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
                    assert!(controls::lb_multi(&ctx.shared.borrow().gui.window(list).cloned().unwrap()));
                    // [..] [Żółw] notatki.TXT obraz.bmp Żaba.txt Zażółć gęślą.txt:
                    // obraz.bmp and Żaba.txt.
                    user::send(&ctx, &mut memory, list, 0x0185, 1, 3);
                    user::send(&ctx, &mut memory, list, 0x0185, 1, 4);
                    command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_SELCHANGE);
                    assert_eq!(file_name(&ctx, dialog), "\"obraz.bmp\" \"Żaba.txt\"");
                    accept(&ctx, &mut memory, dialog);
                    assert_eq!(finish(&ctx, dialog).map(|c| c.paths.len()), Some(2));
                    let bytes = memory.read_bytes(FILE, 80).unwrap();
                    let text = if wide {
                        String::from_utf16_lossy(&bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
                    } else {
                        unicode::ansi_to_string(&bytes)
                    };
                    let expected = if explorer { "C:\\Dokumenty\0obraz.bmp\0Żaba.txt\0\0" } else { "C:\\Dokumenty obraz.bmp Żaba.txt\0" };
                    let expected = if wide { expected.to_string() } else { unicode::ansi_to_string(&unicode::string_to_cp(expected)) };
                    let got: String = text.chars().take(expected.chars().count()).collect();
                    assert_eq!(got, expected, "ptr {ptr} wide {wide} explorer {explorer}");
                    assert_eq!((field(&mut memory, 14), field(&mut memory, 15)), (13, 0));
                }
            }
        }
    }

    /// Names typed in quotes are several files too; with OFN_FILEMUSTEXIST
    /// each must be there.
    #[test]
    fn several_names_typed_in_quotes_are_several_files() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        let request = Request {
            wide: true,
            file: "C:\\Dokumenty\\".into(),
            flags: OFN_ALLOWMULTISELECT | OFN_EXPLORER | OFN_FILEMUSTEXIST,
            ..Request::default()
        };
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        set_file_name(&ctx, dialog, "\"obraz.bmp\" \"brak.txt\"");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, None, "brak.txt is not there");
        set_file_name(&ctx, dialog, "\"obraz.bmp\" \"Żaba.txt\"");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\obraz.bmp", "C:\\Dokumenty\\Żaba.txt"]);
    }

    /// lpstrCustomFilter's patterns are the first type (nFilterIndex 0),
    /// and get the patterns in effect back.
    #[test]
    fn the_custom_filter_is_the_first_type() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        ofn(&mut memory, true, "", "C:\\Dokumenty", 0);
        memory.write_bytes(BUFFER, &[encoded("Moje", true), encoded("*.bmp", true), vec![0; 40]].concat());
        let view = View::new(&memory, &OPENFILENAME, OFN);
        view.set(&mut memory, 4, BUFFER);
        view.set(&mut memory, 5, 40);
        set_flags(&mut memory, OFN_EXPLORER);
        let request = read_request(&ctx, &mut memory, OFN, false, true);
        assert_eq!(request.custom_filter, Some(("Moje".into(), "*.bmp".into())));
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
        let names: Vec<String> = ctx.shared.borrow().gui.window(list).unwrap().control.items.iter().map(|i| String::from_utf16_lossy(&controls::item_units(i))).collect();
        assert_eq!(names, ["[..]", "[Żółw]", "obraz.bmp"]);
        set_file_name(&ctx, dialog, "*.txt");
        accept(&ctx, &mut memory, dialog);
        set_file_name(&ctx, dialog, "Żaba.txt");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(field(&mut memory, 6), 0, "the custom filter");
        assert_eq!(read_back(&mut memory, BUFFER + 10, true), "*.txt", "the patterns in effect");
    }

    /// A hook's calls, as (message, WM_NOTIFY's code or 0).
    fn notifications(calls: &std::rc::Rc<std::cell::RefCell<Vec<(u32, u32)>>>) -> Vec<(u32, u32)> {
        calls.borrow().clone()
    }

    /// The code of a WM_NOTIFY's NMHDR.
    fn notify_code(memory: &mut Memory, lparam: u32) -> u32 {
        let ptr = memory.ptr;
        memory.read_u32(lparam + 2 * ptr).unwrap()
    }

    /// OFN_ENABLEHOOK (Explorer-style): the hook is the procedure of a
    /// dialog inside the file dialog: WM_INITDIALOG with the
    /// OPENFILENAME, then CDN_INITDONE, CDN_FOLDERCHANGE, CDN_SELCHANGE;
    /// CDN_TYPECHANGE (nFilterIndex already the new type), CDN_SELCHANGE,
    /// CDN_FOLDERCHANGE as the user goes; CDN_FILEOK with lpstrFile
    /// already written, refused once (DWL_MSGRESULT 1) and the dialog
    /// stays; then FILEOKSTRING. The hook asks CDM_GETFILEPATH,
    /// CDM_GETFOLDERPATH and CDM_GETSPEC of the dialog (its parent). 32
    /// and 64-bit.
    #[test]
    fn a_hook_gets_the_notifications_and_asks_the_dialog() {
        for ptr in [4, 8] {
            let (ctx, _drive) = context();
            ctx.shared.borrow_mut().x64 = ptr == 8;
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
            set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
            let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let refuse = std::rc::Rc::new(std::cell::Cell::new(true));
            let file_ok = user::register_message(&ctx, FILEOKSTRING);
            {
                let (ctx, calls, asked, refuse) = (ctx.clone(), calls.clone(), asked.clone(), refuse.clone());
                memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                    let code = if msg == WM_NOTIFY { notify_code(memory, lparam) } else { 0 };
                    if msg == user::WM_INITDIALOG {
                        assert_eq!(lparam, OFN, "WM_INITDIALOG's lParam is the OPENFILENAME");
                    }
                    if msg == WM_NOTIFY || msg == user::WM_INITDIALOG || msg == file_ok {
                        calls.borrow_mut().push((msg, code));
                    }
                    let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap();
                    if msg == WM_NOTIFY {
                        let ofn_at = if memory.ptr == 8 { 24 } else { 12 };
                        assert_eq!(memory.read_u32(lparam + ofn_at), Some(OFN), "OFNOTIFY.lpOFN");
                        assert_eq!(memory.read_u32(lparam), Some(parent), "hwndFrom is the file dialog");
                    }
                    if code == CDN_SELCHANGE || code == CDN_FILEOK {
                        let mut answer = |message: u32| {
                            let size = custom_message(&ctx, memory, parent, message, 100, BUFFER).unwrap();
                            let text = read_text(memory, BUFFER, true);
                            assert_eq!(text.encode_utf16().count() as u32 + 1, size);
                            text
                        };
                        let got = (answer(CDM_GETFILEPATH), answer(CDM_GETFOLDERPATH), answer(CDM_GETSPEC));
                        asked.borrow_mut().push(got);
                    }
                    if code == CDN_TYPECHANGE {
                        assert_eq!(View::new(memory, &OPENFILENAME, OFN).get32(memory, 6), 2, "nFilterIndex is the new type");
                    }
                    if code == CDN_FILEOK {
                        assert_eq!(read_text(memory, FILE, true), "C:\\Dokumenty\\Żaba.txt", "lpstrFile written before CDN_FILEOK");
                        if refuse.replace(false) {
                            controls::set_msg_result(&ctx, hwnd, 1);
                            return 1;
                        }
                    }
                    0
                }));
            }
            let request = read_request(&ctx, &mut memory, OFN, false, true);
            let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
            assert_eq!(
                notifications(&calls),
                [(user::WM_INITDIALOG, 0), (WM_NOTIFY, CDN_INITDONE), (WM_NOTIFY, CDN_FOLDERCHANGE), (WM_NOTIFY, CDN_SELCHANGE)],
                "ptr {ptr}"
            );
            assert_eq!(asked.borrow()[0], ("C:\\Dokumenty".into(), "C:\\Dokumenty".into(), String::new()));
            calls.borrow_mut().clear();

            let types = controls::dialog_item_of(&ctx, dialog, TYPE_ID);
            user::send(&ctx, &mut memory, types, CB_SETCURSEL, 1, 0);
            command(&ctx, &mut memory, dialog, TYPE_ID, CBN_SELCHANGE);
            let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
            user::send(&ctx, &mut memory, list, 0x0186, 4, 0);
            command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_SELCHANGE);
            assert_eq!(asked.borrow()[1], ("C:\\Dokumenty\\Żaba.txt".into(), "C:\\Dokumenty".into(), "Żaba.txt".into()));
            accept(&ctx, &mut memory, dialog);
            assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, None, "CDN_FILEOK refused it");
            accept(&ctx, &mut memory, dialog);
            assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, Some(1));
            assert_eq!(
                notifications(&calls),
                [(WM_NOTIFY, CDN_TYPECHANGE), (WM_NOTIFY, CDN_SELCHANGE), (WM_NOTIFY, CDN_FILEOK), (WM_NOTIFY, CDN_FILEOK), (file_ok, 0)]
            );
        }
    }

    /// CDM_SETCONTROLTEXT sets a control's text (File name's too),
    /// CDM_HIDECONTROL hides one, CDM_SETDEFEXT the default extension;
    /// CDM_GETFILEPATH and CDM_HIDECONTROL fail in an old-style dialog.
    /// Text goes in the dialog's kind: the code page for an A caller.
    #[test]
    fn a_hook_changes_the_dialogs_controls() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        let request = Request { wide: false, file: "C:\\Dokumenty\\".into(), flags: OFN_EXPLORER, ..Request::default() };
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        memory.write_bytes(BUFFER, &encoded("Plik:", false));
        assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_SETCONTROLTEXT, FILE_LABEL_ID, BUFFER), Some(1));
        let label = controls::dialog_item_of(&ctx, dialog, FILE_LABEL_ID);
        assert_eq!(ctx.shared.borrow().gui.window(label).unwrap().title, "Plik:");
        memory.write_bytes(BUFFER, &encoded("caf\u{e9}", false));
        custom_message(&ctx, &mut memory, dialog, CDM_SETCONTROLTEXT, FILE_EDIT_ID, BUFFER);
        assert_eq!(file_name(&ctx, dialog), "café");
        assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_GETSPEC, 3, BUFFER), Some(5), "the size it needs");
        assert_eq!(memory.read_bytes(BUFFER, 3).unwrap(), b"ca\0", "as much as fits");
        assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_HIDECONTROL, TYPE_ID, 0), Some(1));
        let types = controls::dialog_item_of(&ctx, dialog, TYPE_ID);
        assert!(!ctx.shared.borrow().gui.window(types).unwrap().visible);
        memory.write_bytes(BUFFER, &encoded("log", false));
        custom_message(&ctx, &mut memory, dialog, CDM_SETDEFEXT, 0, BUFFER);
        set_file_name(&ctx, dialog, "dziennik");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\dziennik.log"]);

        let old = Request { flags: OFN_ENABLEHOOK, ..request };
        let (dialog, _) = open(&ctx, &mut memory, &old, 0).unwrap();
        assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_GETFILEPATH, 100, BUFFER), Some(u32::MAX));
        assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_HIDECONTROL, TYPE_ID, 0), Some(0));
        assert_eq!(custom_message(&ctx, &mut memory, dialog, WM_NOTIFY, 0, 0), None);
    }

    /// An old-style hook (OFN_ENABLEHOOK without OFN_EXPLORER) is the
    /// dialog's own procedure: WM_INITDIALOG with the OPENFILENAME, every
    /// message first (answering IDOK itself keeps the dialog from
    /// acting), LBSELCHSTRING as the list's selection changes, and
    /// FILEOKSTRING before the dialog closes (an answer other than 0
    /// keeps it up).
    #[test]
    fn an_old_style_hook_is_the_dialogs_own_procedure() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        ofn(&mut memory, false, "", "C:\\Dokumenty", 2);
        set_flags(&mut memory, OFN_ENABLEHOOK | OFN_HIDEREADONLY);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let file_ok = user::register_message(&ctx, FILEOKSTRING);
        let sel_change = user::register_message(&ctx, LBSELCHSTRING);
        let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let refuse = std::rc::Rc::new(std::cell::Cell::new(2u32));
        {
            let (calls, refuse) = (calls.clone(), refuse.clone());
            memory.hook = Some(Box::new(move |_memory: &mut Memory, [_hwnd, msg, wparam, lparam]| {
                if [user::WM_INITDIALOG, file_ok, sel_change].contains(&msg) || (msg == 0x0111 && wparam & 0xFFFF == 1) {
                    calls.borrow_mut().push((msg, lparam));
                }
                match msg {
                    // The first OK the hook takes itself.
                    0x0111 if wparam & 0xFFFF == 1 && refuse.get() == 2 => {
                        refuse.set(1);
                        1
                    }
                    m if m == file_ok && refuse.replace(0) == 1 => 1,
                    _ => 0,
                }
            }));
        }
        let request = read_request(&ctx, &mut memory, OFN, false, false);
        assert!(!request.explorer());
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_proc, HOOK);
        let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
        user::send(&ctx, &mut memory, list, 0x0186, 3, 0);
        user::send(&ctx, &mut memory, dialog, 0x0111, (LBN_SELCHANGE << 16) | FILE_LIST_ID, list);
        for _ in 0..3 {
            user::send(&ctx, &mut memory, dialog, 0x0111, 1, 0);
        }
        assert_eq!(
            *calls.borrow(),
            [(user::WM_INITDIALOG, OFN), (sel_change, 3), (0x0111, 0), (0x0111, 0), (file_ok, OFN), (0x0111, 0), (file_ok, OFN)]
        );
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, Some(1));
        assert_eq!(read_back(&mut memory, FILE, false), "C:\\Dokumenty\\obraz.bmp");
    }

    /// A DLGTEMPLATE at TEMPLATE: WS_CHILD | DS_CONTROL, `size` in dialog
    /// units, a static control (id 0x500) at (x, y), and stc32 at
    /// `stc32` (x, y, cx, cy) if given.
    fn template(memory: &mut Memory, size: (i16, i16), x: i16, y: i16, stc32: Option<(i16, i16, i16, i16)>) {
        let mut bytes = Vec::new();
        let count = 1 + u16::from(stc32.is_some());
        bytes.extend((WS_CHILD | DS_CONTROL).to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        bytes.extend(count.to_le_bytes());
        for v in [0, 0, size.0, size.1] {
            bytes.extend(v.to_le_bytes());
        }
        bytes.extend([0u8; 6]); // menu, class, title
        let mut item = |bytes: &mut Vec<u8>, (x, y, cx, cy): (i16, i16, i16, i16), id: u16| {
            while bytes.len() % 4 != 0 {
                bytes.push(0);
            }
            bytes.extend((WS_CHILD | WS_VISIBLE).to_le_bytes());
            bytes.extend(0u32.to_le_bytes());
            for v in [x, y, cx, cy] {
                bytes.extend(v.to_le_bytes());
            }
            bytes.extend(id.to_le_bytes());
            bytes.extend([0xFF, 0xFF, 0x82, 0x00]); // Static
            bytes.extend([b'P', 0, b'p', 0, 0, 0]);
            bytes.extend([0, 0]);
        };
        item(&mut bytes, (x, y, 40, 10), 0x500);
        if let Some(rect) = stc32 {
            item(&mut bytes, rect, STC32 as u16);
        }
        memory.write_bytes(TEMPLATE, &bytes);
    }

    /// OFN_ENABLETEMPLATEHANDLE: the program's template is a dialog
    /// inside the file dialog, its controls placed as Windows places
    /// them. Without stc32 they go below the standard controls and the
    /// dialog grows by the template's height; with stc32 the standard
    /// controls go where it is and the template's controls right of it
    /// move right by as much as they need. Its dialog covers the whole
    /// file dialog, under the standard controls.
    #[test]
    fn a_template_goes_below_the_standard_controls_or_around_stc32() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        let px = controls::dialog_units_to_pixels;
        let request = Request {
            wide: true,
            file: "C:\\Dokumenty\\".into(),
            flags: OFN_EXPLORER | OFN_ENABLETEMPLATEHANDLE | OFN_HIDEREADONLY,
            instance: TEMPLATE,
            ..Request::default()
        };
        let plain = open(&ctx, &mut memory, &Request { flags: OFN_EXPLORER | OFN_HIDEREADONLY, ..request.clone() }, 0).unwrap().0;
        let (plain_w, plain_h) = client(&ctx, plain);
        let plain_edit = place(&ctx, controls::dialog_item_of(&ctx, plain, FILE_EDIT_ID));

        template(&mut memory, (100, 40), 10, 5, None);
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        let custom = with_state(&ctx, dialog, |s| s.custom).unwrap();
        let (_, template_h) = px(100, 40);
        assert_eq!(client(&ctx, dialog), (plain_w, plain_h + template_h), "taller by the template");
        let ours = place(&ctx, controls::dialog_item_of(&ctx, custom, 0x500));
        let (x, y) = px(10, 5);
        assert_eq!((ours.0, ours.1), (x, y + plain_h), "below the standard controls");
        assert_eq!(place(&ctx, controls::dialog_item_of(&ctx, dialog, FILE_EDIT_ID)), plain_edit, "the standard controls stay");
        assert_eq!(client(&ctx, custom), client(&ctx, dialog), "the template's dialog covers it");
        assert_eq!(user::children(&ctx.shared.borrow().gui, dialog).first(), Some(&custom), "under the standard controls");
        assert!(ctx.shared.borrow().gui.window(custom).unwrap().visible);

        // stc32 at (8, 4), 20 x 10 units; the static right of it.
        template(&mut memory, (300, 200), 40, 5, Some((8, 4, 20, 10)));
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        let custom = with_state(&ctx, dialog, |s| s.custom).unwrap();
        let (sx, sy) = px(8, 4);
        let (sw, sh) = px(20, 10);
        let (tw, th) = px(300, 200);
        let edit = place(&ctx, controls::dialog_item_of(&ctx, dialog, FILE_EDIT_ID));
        assert_eq!((edit.0, edit.1), (plain_edit.0 + sx, plain_edit.1 + sy), "the standard controls where stc32 is");
        let ours = place(&ctx, controls::dialog_item_of(&ctx, custom, 0x500));
        let (x, _) = px(40, 5);
        assert_eq!(ours.0, x + plain_w - (sx + sw), "right of the standard controls");
        assert_eq!(client(&ctx, dialog), (plain_w + tw - sw, plain_h + th - sh));
    }

    /// OFN_ENABLESIZING (IrfanView's Open, which sets the dialog's size
    /// from its last use): a sizing border; made larger, the list grows
    /// with it, the controls below move down (File name widening, the
    /// buttons moving right too), the template's controls below move
    /// down, and the template's dialog covers the whole dialog again.
    #[test]
    fn a_sizable_dialog_places_its_controls_for_its_new_size() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        template(&mut memory, (100, 40), 10, 5, None);
        let request = Request {
            wide: true,
            file: "C:\\Dokumenty\\".into(),
            flags: OFN_EXPLORER | OFN_ENABLETEMPLATEHANDLE | OFN_HIDEREADONLY | OFN_ENABLESIZING,
            instance: TEMPLATE,
            ..Request::default()
        };
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        assert_ne!(ctx.shared.borrow().gui.window(dialog).unwrap().style & user::WS_THICKFRAME, 0);
        let custom = with_state(&ctx, dialog, |s| s.custom).unwrap();
        let item = |id: u32| place(&ctx, controls::dialog_item_of(&ctx, dialog, id));
        let (list, edit, ok) = (item(FILE_LIST_ID), item(FILE_EDIT_ID), item(1));
        let ours = place(&ctx, controls::dialog_item_of(&ctx, custom, 0x500));
        let (x, y, w, h) = place(&ctx, dialog);
        user::set_window_pos(&ctx, &mut memory, dialog, 0, x, y, w + 100, h + 60, SWP_NOZORDER | SWP_NOACTIVATE);
        assert_eq!(item(FILE_LIST_ID), (list.0, list.1, list.2 + 100, list.3 + 60), "the list grows");
        assert_eq!(item(FILE_EDIT_ID), (edit.0, edit.1 + 60, edit.2 + 100, edit.3), "File name widens");
        assert_eq!(item(1), (ok.0 + 100, ok.1 + 60, ok.2, ok.3), "Open moves out of the way");
        let moved = place(&ctx, controls::dialog_item_of(&ctx, custom, 0x500));
        assert_eq!((moved.0, moved.1), (ours.0, ours.1 + 60), "the template's control below moves down");
        assert_eq!(client(&ctx, custom), client(&ctx, dialog), "the template's dialog covers it");
        // The same size again: nothing moves.
        user::set_window_pos(&ctx, &mut memory, dialog, 0, x, y, w + 100, h + 60, SWP_NOZORDER | SWP_NOACTIVATE);
        assert_eq!(item(1), (ok.0 + 100, ok.1 + 60, ok.2, ok.3));
    }

    /// A template OFN_ENABLETEMPLATE names that the module does not have:
    /// FALSE, CDERR_FINDRESFAILURE.
    #[test]
    fn a_missing_template_fails_the_call() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        let request = Request { flags: OFN_EXPLORER | OFN_ENABLETEMPLATE, template: 1234, instance: 0x40_0000, ..Request::default() };
        assert_eq!(open(&ctx, &mut memory, &request, 0), None);
        assert_eq!(extended_error(&ctx), CDERR_FINDRESFAILURE);
    }

    /// Whether the dialog is still up (no EndDialog yet).
    fn still_up(ctx: &ApiContext, dialog: u32) -> bool {
        ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result.is_none()
    }

    /// #748: OFN_NOREADONLYRETURN refuses a read-only file ("This file is
    /// set to read-only.") and the dialog stays up, Open and Save As;
    /// without it the file is chosen.
    #[test]
    fn a_read_only_file_is_refused_with_noreadonlyreturn() {
        let (ctx, drive) = context();
        let mut memory = Memory::new(4);
        let file = drive.join("Dokumenty").join("Żaba.txt");
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions).unwrap();
        assert!(read_only(&ctx, "C:\\Dokumenty\\Żaba.txt"));
        assert!(!read_only(&ctx, "C:\\Dokumenty\\obraz.bmp"));
        for save in [false, true] {
            for (flags, chosen) in [(OFN_NOREADONLYRETURN, false), (0, true)] {
                let request = Request { wide: true, save, file: "C:\\Dokumenty\\".into(), flags: flags | OFN_EXPLORER, ..Request::default() };
                let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
                set_file_name(&ctx, dialog, "Żaba.txt");
                accept(&ctx, &mut memory, dialog);
                assert_eq!(!still_up(&ctx, dialog), chosen, "save {save} flags {flags:#x}");
                // Another file is taken.
                if !chosen {
                    set_file_name(&ctx, dialog, "obraz.bmp");
                    accept(&ctx, &mut memory, dialog);
                    assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\obraz.bmp"]);
                }
            }
        }
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&file, permissions).unwrap();
    }

    /// #748: a file another handle has open without sharing (a sharing
    /// violation) is "in use" and the dialog stays up, unless
    /// OFN_SHAREAWARE; an Explorer-style hook is asked first
    /// (CDN_SHAREVIOLATION, OFNOTIFY.pszFile the file) and takes it with
    /// OFN_SHARENOWARN; an old-style hook gets SHAREVISTRING, lpstrFile
    /// the file, and takes it with OFN_SHAREFALLTHROUGH.
    #[test]
    fn a_file_open_elsewhere_is_in_use_unless_shareaware() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        let host = host_folder(&ctx, "C:\\Dokumenty\\Żaba.txt").unwrap().to_string_lossy().into_owned();
        // Another process has it open, sharing nothing.
        let owner = (0x7_1748, 0x44);
        crate::win32::shares::with(|s| s.open(&host, owner, crate::win32::shares::FILE_SHARE_READ, 0)).unwrap();
        assert!(in_use(&ctx, "C:\\Dokumenty\\Żaba.txt", false));
        assert!(!in_use(&ctx, "C:\\Dokumenty\\obraz.bmp", false));
        for (flags, chosen) in [(0, false), (OFN_SHAREAWARE, true)] {
            let request = Request { wide: true, file: "C:\\Dokumenty\\".into(), flags: flags | OFN_EXPLORER, ..Request::default() };
            let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
            set_file_name(&ctx, dialog, "Żaba.txt");
            accept(&ctx, &mut memory, dialog);
            assert_eq!(!still_up(&ctx, dialog), chosen, "flags {flags:#x}");
        }

        // An Explorer-style hook: refuses (OFN_SHAREWARN) once, then
        // takes it (OFN_SHARENOWARN).
        ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
        set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        {
            let (ctx, seen) = (ctx.clone(), seen.clone());
            memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                if msg != WM_NOTIFY || notify_code(memory, lparam) != CDN_SHAREVIOLATION {
                    return 0;
                }
                let file = memory.read_u32(lparam + 16).unwrap();
                seen.borrow_mut().push(read_text(memory, file, true));
                let answer = if seen.borrow().len() == 1 { OFN_SHAREWARN } else { 1 };
                controls::set_msg_result(&ctx, hwnd, answer);
                1
            }));
        }
        let request = read_request(&ctx, &mut memory, OFN, false, true);
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        set_file_name(&ctx, dialog, "Żaba.txt");
        accept(&ctx, &mut memory, dialog);
        assert!(still_up(&ctx, dialog), "OFN_SHAREWARN: the warning, the dialog stays");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\Żaba.txt"], "OFN_SHARENOWARN takes it");
        assert_eq!(*seen.borrow(), ["C:\\Dokumenty\\Żaba.txt", "C:\\Dokumenty\\Żaba.txt"]);

        // An old-style hook: SHAREVISTRING, lpstrFile the file.
        ofn(&mut memory, false, "", "C:\\Dokumenty", 1);
        set_flags(&mut memory, OFN_ENABLEHOOK | OFN_HIDEREADONLY);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let share = user::register_message(&ctx, SHAREVISTRING);
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        {
            let heard = heard.clone();
            memory.hook = Some(Box::new(move |memory: &mut Memory, [_hwnd, msg, _wparam, lparam]| {
                if msg != share {
                    return 0;
                }
                heard.borrow_mut().push((lparam, read_text(memory, FILE, false)));
                2
            }));
        }
        let request = read_request(&ctx, &mut memory, OFN, false, false);
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        set_file_name(&ctx, dialog, "Żaba.txt");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\Żaba.txt"], "OFN_SHAREFALLTHROUGH takes it");
        let named = unicode::ansi_to_string(&crate::win32::crt::path_out(&ctx, &memory, "C:\\Dokumenty\\Żaba.txt".as_bytes()));
        assert_eq!(*heard.borrow(), [(OFN, named)]);
        crate::win32::shares::with(|s| s.release(owner.0, None));
    }

    /// #748: CDM_GETFOLDERIDLIST gives the folder's item ID list (the
    /// shell's, which SHGetPathFromIDList reads back), its size, copied
    /// only when it fits.
    #[test]
    fn a_hook_gets_the_folders_item_id_list() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        let request = Request { wide: true, file: "C:\\Dokumenty\\Żółw\\".into(), flags: OFN_EXPLORER, ..Request::default() };
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        let size = custom_message(&ctx, &mut memory, dialog, CDM_GETFOLDERIDLIST, 0, BUFFER).unwrap();
        assert!(size > 2);
        assert_eq!(memory.read_bytes(BUFFER, 4).unwrap(), [0; 4], "too small: nothing copied");
        assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_GETFOLDERIDLIST, size, BUFFER), Some(size));
        assert_eq!(crate::win32::shellfolder::pidl_path(&mut memory, BUFFER).as_deref(), Some("C:\\Dokumenty\\Żółw"));
    }

    /// An old-style DLGTEMPLATE at TEMPLATE (a popup, Windows 3.1's
    /// controls by their ids): edt1, lst1 and lst2 owner-drawn as
    /// Windows' own, stc1, cmb1, cmb2, OK, Cancel, chx1, and a static of
    /// the program's (0x500).
    fn old_template(memory: &mut Memory) {
        let items: [(u16, u16, u32, (i16, i16, i16, i16)); 10] = [
            (0x81, FILE_EDIT_ID as u16, WS_TABSTOP, (6, 16, 90, 12)),
            (0x83, FILE_LIST_ID as u16, LBS_NOTIFY | 0x10 | 0x40 | user::WS_VSCROLL, (6, 32, 90, 68)),
            (0x82, FOLDER_TEXT_ID as u16, 0, (110, 18, 92, 9)),
            (0x83, FOLDER_LIST_ID as u16, LBS_NOTIFY | 0x10 | 0x40 | user::WS_VSCROLL, (110, 32, 92, 68)),
            (0x85, TYPE_ID as u16, 0x3 | user::WS_VSCROLL, (6, 114, 90, 36)),
            (0x85, LOOK_IN_ID as u16, 0x3 | 0x10 | 0x200 | user::WS_VSCROLL, (110, 114, 92, 68)),
            (0x80, 1, WS_TABSTOP | 1, (208, 6, 50, 14)),
            (0x80, 2, WS_TABSTOP, (208, 24, 50, 14)),
            (0x80, READ_ONLY_ID as u16, 0x3, (208, 68, 50, 12)),
            (0x82, 0x500, 0, (6, 140, 60, 10)),
        ];
        let mut bytes = Vec::new();
        bytes.extend((WS_POPUP | user::WS_CAPTION | user::WS_SYSMENU).to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        bytes.extend((items.len() as u16).to_le_bytes());
        for v in [0i16, 0, 264, 160] {
            bytes.extend(v.to_le_bytes());
        }
        bytes.extend([0u8; 6]); // menu, class, title
        for (class, id, style, (x, y, cx, cy)) in items {
            while bytes.len() % 4 != 0 {
                bytes.push(0);
            }
            bytes.extend((WS_CHILD | WS_VISIBLE | style).to_le_bytes());
            bytes.extend(0u32.to_le_bytes());
            for v in [x, y, cx, cy] {
                bytes.extend(v.to_le_bytes());
            }
            bytes.extend(id.to_le_bytes());
            bytes.extend([0xFF, 0xFF]);
            bytes.extend(class.to_le_bytes());
            bytes.extend([0, 0, 0, 0]); // no text, no creation data
        }
        memory.write_bytes(TEMPLATE, &bytes);
    }

    /// The items of the list or combo `id` of `dialog`.
    fn items_of(ctx: &ApiContext, dialog: u32, id: u32) -> Vec<String> {
        let list = controls::list_of(ctx, controls::dialog_item_of(ctx, dialog, id));
        ctx.shared.borrow().gui.window(list).unwrap().control.items.iter().map(|i| String::from_utf16_lossy(&controls::item_units(i))).collect()
    }

    /// #748: an old-style template (OFN_ENABLETEMPLATEHANDLE and a hook
    /// without OFN_EXPLORER) is the whole dialog, as on Windows 3.1 and in Wine's
    /// filedlg31.c: its controls found by their ids, lst1 the files, lst2
    /// the folders and drives, cmb2 the drives, stc1 the folder, edt1 the
    /// type's patterns; owner-drawn lists show their text; a folder
    /// double-clicked in lst2 is gone into; a file picked in lst1 is
    /// chosen. The old-style hook is its procedure as before.
    #[test]
    fn an_old_style_template_is_the_whole_dialog() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        old_template(&mut memory);
        ofn(&mut memory, true, "", "C:\\Dokumenty", 2);
        // (A template handle is old style with a hook, as in Wine's
        // is_win16_looks.)
        set_flags(&mut memory, OFN_ENABLETEMPLATEHANDLE | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 2, TEMPLATE);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let inits = std::rc::Rc::new(std::cell::Cell::new(0));
        {
            let inits = inits.clone();
            memory.hook = Some(Box::new(move |_memory: &mut Memory, [_hwnd, msg, _wparam, lparam]| {
                if msg == user::WM_INITDIALOG && lparam == OFN {
                    inits.set(inits.get() + 1);
                }
                0
            }));
        }
        let request = read_request(&ctx, &mut memory, OFN, false, true);
        assert!(!request.explorer());
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        assert_ne!(controls::dialog_item_of(&ctx, dialog, 0x500), 0, "the template's own static is the dialog's");
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_proc, HOOK, "the hook is its procedure");
        assert_eq!(inits.get(), 1, "WM_INITDIALOG once, with the OPENFILENAME");
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().title, "Open");
        assert_eq!(items_of(&ctx, dialog, FILE_LIST_ID), ["notatki.TXT", "obraz.bmp", "Żaba.txt", "Zażółć gęślą.txt"]);
        let folders = items_of(&ctx, dialog, FOLDER_LIST_ID);
        assert_eq!(folders[..3], ["[..]", "[Żółw]", "[-c-]"]);
        assert!(items_of(&ctx, dialog, LOOK_IN_ID).contains(&"c:".to_string()));
        assert_eq!(items_of(&ctx, dialog, TYPE_ID), ["Pliki tekstowe — ż", "Wszystkie pliki"]);
        assert_eq!(file_name(&ctx, dialog), "*.*", "File name shows the type's patterns");
        let text = controls::dialog_item_of(&ctx, dialog, FOLDER_TEXT_ID);
        assert_eq!(ctx.shared.borrow().gui.window(text).unwrap().title, "c:\\dokumenty");
        let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
        assert_eq!(ctx.shared.borrow().gui.window(list).unwrap().style & OWNER_DRAWN, 0, "drawn as text");
        let check = controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID);
        assert!(!ctx.shared.borrow().gui.window(check).unwrap().visible, "OFN_HIDEREADONLY hides chx1");

        // Into [Żółw] and back up.
        let folder_list = controls::dialog_item_of(&ctx, dialog, FOLDER_LIST_ID);
        user::send(&ctx, &mut memory, folder_list, 0x0186, 1, 0);
        command(&ctx, &mut memory, dialog, FOLDER_LIST_ID, LBN_DBLCLK);
        assert_eq!(folder(&ctx, dialog).as_deref(), Some("C:\\Dokumenty\\Żółw"));
        assert!(items_of(&ctx, dialog, FILE_LIST_ID).is_empty());
        user::send(&ctx, &mut memory, folder_list, 0x0186, 0, 0);
        command(&ctx, &mut memory, dialog, FOLDER_LIST_ID, LBN_DBLCLK);
        assert_eq!(folder(&ctx, dialog).as_deref(), Some("C:\\Dokumenty"));

        // Żaba.txt picked in lst1.
        user::send(&ctx, &mut memory, list, 0x0186, 2, 0);
        command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_SELCHANGE);
        assert_eq!(file_name(&ctx, dialog), "Żaba.txt");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\Żaba.txt"]);
        assert_eq!(read_back(&mut memory, FILE, true), "C:\\Dokumenty\\Żaba.txt");
    }

    /// #748: several files in the old style come back space-separated
    /// with a name (or folder) that has a space as its 8.3 name, as
    /// Windows gives them; the program opens them by those names.
    #[test]
    fn several_files_in_the_old_style_have_8_3_names_for_names_with_spaces() {
        let (ctx, drive) = context();
        std::fs::create_dir_all(drive.join("Moje pliki")).unwrap();
        for name in ["a b.txt", "c.txt"] {
            std::fs::write(drive.join("Moje pliki").join(name), b"x").unwrap();
        }
        for (wide, folder, names, expected) in [
            (true, "C:\\Dokumenty", ["obraz.bmp", "Zażółć gęślą.txt"], "C:\\Dokumenty obraz.bmp ZAZOLC~1.TXT"),
            (false, "C:\\Moje pliki", ["a b.txt", "c.txt"], "C:\\MOJEPL~1 AB~1.TXT c.txt"),
        ] {
            let mut memory = Memory::new(4);
            ofn(&mut memory, wide, "", folder, 2);
            set_flags(&mut memory, OFN_ALLOWMULTISELECT | OFN_HIDEREADONLY);
            let request = read_request(&ctx, &mut memory, OFN, false, wide);
            let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
            set_file_name(&ctx, dialog, &names.map(|n| format!("\"{n}\"")).join(" "));
            accept(&ctx, &mut memory, dialog);
            assert_eq!(finish(&ctx, dialog).map(|c| c.paths.len()), Some(2), "the choice keeps the long names");
            assert_eq!(read_back(&mut memory, FILE, wide), expected);
            assert_eq!(field(&mut memory, 14) as usize, expected.find(' ').unwrap() + 1, "nFileOffset past the short folder");
            // Each name, short, is the file.
            let mut parts = expected.split(' ');
            let short_folder = parts.next().unwrap();
            for (part, long) in parts.zip(names) {
                let host = crate::win32::crt::host_path_in(&ctx, format!("{short_folder}\\{part}").as_bytes()).unwrap();
                assert_eq!(host.file_name().unwrap().to_string_lossy(), long);
                assert!(host.is_file());
            }
        }
    }

    thread_local! {
        /// What the test's listener heard, and how it answers.
        static HEARD: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
        static ANSWERS: std::cell::RefCell<Vec<(&'static str, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// A listener (an item dialog's) that notes each event, answering as
    /// ANSWERS says for its kind (once each), else 0.
    fn listener(_ctx: &ApiContext, _memory: &mut dyn GuestMemory, key: u32, _dialog: u32, event: &Event<'_>) -> u32 {
        let (kind, said) = match event {
            Event::FolderChanging(folder) => ("FolderChanging", format!("FolderChanging {folder}")),
            Event::FolderChange => ("FolderChange", "FolderChange".to_string()),
            Event::SelectionChange => ("SelectionChange", "SelectionChange".to_string()),
            Event::TypeChange => ("TypeChange", "TypeChange".to_string()),
            Event::FileOk(choice) => ("FileOk", format!("FileOk {}", choice.paths.join("|"))),
            Event::Overwrite(path) => ("Overwrite", format!("Overwrite {path}")),
            Event::ShareViolation(path) => ("ShareViolation", format!("ShareViolation {path}")),
        };
        HEARD.with(|h| h.borrow_mut().push(format!("{key} {said}")));
        ANSWERS.with(|a| {
            let mut answers = a.borrow_mut();
            answers.iter().position(|(k, _)| *k == kind).map_or(0, |i| answers.remove(i).1)
        })
    }

    fn heard() -> Vec<String> {
        HEARD.with(|h| std::mem::take(&mut *h.borrow_mut()))
    }

    /// #749: the item dialog's listener hears the dialog while it is up:
    /// its folder and type as it comes up, a type chosen, a selection, a
    /// folder it may refuse to go into (OnFolderChanging), and the files
    /// chosen, refusing them once (OnFileOk not S_OK): the dialog stays up
    /// for another choice.
    #[test]
    fn an_item_dialogs_listener_hears_the_dialog_while_it_is_up() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
        set_flags(&mut memory, OFN_EXPLORER | OFN_HIDEREADONLY);
        heard();
        listen(&ctx, OFN, listener, 7);
        let request = read_request(&ctx, &mut memory, OFN, false, true);
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        announce(&ctx, &mut memory, dialog);
        assert_eq!(heard(), ["7 FolderChanging C:\\Dokumenty", "7 FolderChange", "7 TypeChange"]);

        let types = controls::dialog_item_of(&ctx, dialog, TYPE_ID);
        user::send(&ctx, &mut memory, types, CB_SETCURSEL, 1, 0);
        command(&ctx, &mut memory, dialog, TYPE_ID, CBN_SELCHANGE);
        assert_eq!(type_index(&ctx, dialog), Some(2));
        let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
        user::send(&ctx, &mut memory, list, 0x0186, 4, 0);
        command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_SELCHANGE);
        assert_eq!(heard(), ["7 TypeChange", "7 SelectionChange"]);

        // Into Żółw: refused once, then gone into.
        ANSWERS.with(|a| a.borrow_mut().push(("FolderChanging", 1)));
        set_file_name(&ctx, dialog, "Żółw");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(folder(&ctx, dialog).as_deref(), Some("C:\\Dokumenty"), "OnFolderChanging refused it");
        set_file_name(&ctx, dialog, "Żółw");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(folder(&ctx, dialog).as_deref(), Some("C:\\Dokumenty\\Żółw"));
        set_file_name(&ctx, dialog, "..");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(
            heard(),
            [
                "7 FolderChanging C:\\Dokumenty\\Żółw",
                "7 FolderChanging C:\\Dokumenty\\Żółw",
                "7 FolderChange",
                "7 FolderChanging C:\\Dokumenty",
                "7 FolderChange"
            ]
        );

        // OnFileOk refuses once: the dialog stays up, lpstrFile already
        // written; then it is chosen.
        ANSWERS.with(|a| a.borrow_mut().push(("FileOk", 1)));
        set_file_name(&ctx, dialog, "Żaba.txt");
        accept(&ctx, &mut memory, dialog);
        assert!(still_up(&ctx, dialog), "OnFileOk refused it");
        assert_eq!(read_back(&mut memory, FILE, true), "C:\\Dokumenty\\Żaba.txt");
        set_file_name(&ctx, dialog, "obraz.bmp");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\obraz.bmp"]);
        assert_eq!(heard(), ["7 FileOk C:\\Dokumenty\\Żaba.txt", "7 FileOk C:\\Dokumenty\\obraz.bmp"]);
    }

    /// #749: a name a sink gives while the dialog is up (Notepad++'s
    /// OnTypeChange calls SetFileName as Save As comes up) is all
    /// selected, so the name typed next replaces it rather than going in
    /// front of it ("C:\\TEMP\\x.txtnew 2.txt").
    #[test]
    fn a_name_given_while_the_dialog_is_up_is_selected() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
        set_flags(&mut memory, OFN_EXPLORER | OFN_HIDEREADONLY);
        let request = read_request(&ctx, &mut memory, OFN, true, true);
        let (dialog, edit) = open(&ctx, &mut memory, &request, 0).unwrap();
        name_file(&ctx, &mut memory, dialog, "new 2.txt");
        let selection = user::send(&ctx, &mut memory, edit, 0x00B0, 0, 0);
        assert_eq!((selection & 0xFFFF, selection >> 16), (0, 9), "all of it selected");
    }

    /// #749: Save As over a file asks the listener first (OnOverwrite):
    /// FDEOR_REFUSE keeps the dialog up, FDEOR_ACCEPT takes it without
    /// asking, FDEOR_DEFAULT asks as usual; a file in use asks it too
    /// (OnShareViolation): FDESVR_REFUSE keeps the dialog up without a
    /// word, FDESVR_ACCEPT takes it.
    #[test]
    fn an_item_dialogs_listener_answers_for_overwriting_and_sharing() {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        let host = host_folder(&ctx, "C:\\Dokumenty\\notatki.TXT").unwrap().to_string_lossy().into_owned();
        let owner = (0x7_1749, 0x48);
        crate::win32::shares::with(|s| s.open(&host, owner, crate::win32::shares::FILE_SHARE_READ, 0)).unwrap();
        for (kind, answer, name, up) in [
            ("Overwrite", 2, "Żaba.txt", true),
            ("Overwrite", 1, "Żaba.txt", false),
            ("Overwrite", 0, "Żaba.txt", false),
            ("ShareViolation", 2, "notatki.TXT", true),
            ("ShareViolation", 1, "notatki.TXT", false),
        ] {
            ofn(&mut memory, true, "", "C:\\Dokumenty", 2);
            set_flags(&mut memory, OFN_EXPLORER | OFN_HIDEREADONLY | OFN_OVERWRITEPROMPT);
            heard();
            listen(&ctx, OFN, listener, 9);
            ANSWERS.with(|a| *a.borrow_mut() = vec![(kind, answer)]);
            let request = read_request(&ctx, &mut memory, OFN, kind == "Overwrite", true);
            let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
            set_file_name(&ctx, dialog, name);
            accept(&ctx, &mut memory, dialog);
            assert_eq!(still_up(&ctx, dialog), up, "{kind} {answer}");
            let path = format!("C:\\Dokumenty\\{name}");
            let mut expected = vec![format!("9 {kind} {path}")];
            if !up {
                expected.push(format!("9 FileOk {path}"));
            }
            assert_eq!(heard(), expected, "{kind} {answer}");
            finish(&ctx, dialog);
        }
        crate::win32::shares::with(|s| s.release(owner.0, None));
    }

    /// #893: what FILEDLG.EXE and FILEDLG32.EXE (scripts/guests/filedlg.c)
    /// printed for their `multi`, `idlist`, `reject`, `small` and `old`
    /// cases, the lines Windows gives too: hooks that drive the dialog
    /// themselves (CDM_SETCONTROLTEXT or SetDlgItemText of File name as
    /// the dialog comes up, then OK), in a folder C:\FDTEST of a.txt,
    /// b.txt and c.log, 32 and 64-bit. (Its other cases: `template` is
    /// a_template_goes_below_the_standard_controls_or_around_stc32,
    /// `readonly` a_read_only_file_is_refused_with_noreadonlyreturn,
    /// `share` and `shareaware`
    /// a_file_open_elsewhere_is_in_use_unless_shareaware, `old31`
    /// an_old_style_template_is_the_whole_dialog and
    /// several_files_in_the_old_style_have_8_3_names_for_names_with_spaces,
    /// `item` an_item_dialogs_listener_hears_the_dialog_while_it_is_up and
    /// the shell crate's file dialog tests.)
    #[test]
    fn hooks_that_drive_the_dialogs_get_what_the_filedlg_guest_got() {
        for ptr in [4, 8] {
            let (ctx, drive) = context();
            ctx.shared.borrow_mut().x64 = ptr == 8;
            std::fs::create_dir_all(drive.join("FDTEST")).unwrap();
            for name in ["a.txt", "b.txt", "c.log"] {
                std::fs::write(drive.join("FDTEST").join(name), b"").unwrap();
            }
            let said = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
            let ofn_at = if ptr == 8 { 24 } else { 12 };
            // "a|b|": a NUL-separated list up to its empty string.
            fn list(memory: &mut Memory, va: u32, wide: bool) -> String {
                read_strings(memory, va, wide, 8).iter().map(|s| format!("{s}|")).collect()
            }

            // multi: GetOpenFileNameW, Explorer-style, several files.
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, true, "", "C:\\FDTEST", 1);
            set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
            {
                let (ctx, said) = (ctx.clone(), said.clone());
                memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                    let say = |line: String| said.borrow_mut().push(line);
                    let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap();
                    if msg == user::WM_INITDIALOG {
                        say(format!("multi init-lparam-is-ofn {}", u32::from(lparam == OFN)));
                    }
                    if msg != WM_NOTIFY {
                        return 0;
                    }
                    match notify_code(memory, lparam) {
                        CDN_INITDONE => {
                            let from_parent = memory.read_u32(lparam) == Some(parent) && memory.read_u32(lparam + ofn_at) == Some(OFN);
                            say(format!("multi initdone-from-parent {}", u32::from(from_parent)));
                            let size = custom_message(&ctx, memory, parent, CDM_GETFOLDERPATH, 260, BUFFER).unwrap();
                            say(format!("multi folder-size {size:x}"));
                            say(format!("multi folder {}", read_text(memory, BUFFER, true)));
                            let size = custom_message(&ctx, memory, parent, CDM_GETFOLDERIDLIST, 0, 0).unwrap();
                            let copied = custom_message(&ctx, memory, parent, CDM_GETFOLDERIDLIST, 512, BUFFER).unwrap();
                            say(format!("idlist same-size {}", u32::from(size > 2 && size == copied)));
                            say(format!("idlist path {}", crate::win32::shellfolder::pidl_path(memory, BUFFER).unwrap_or_default()));
                            custom_message(&ctx, memory, parent, CDM_HIDECONTROL, TYPE_ID, 0);
                            let types = controls::dialog_item_of(&ctx, parent, TYPE_ID);
                            say(format!("multi types-visible {}", u32::from(ctx.shared.borrow().gui.window(types).unwrap().visible)));
                            memory.write_bytes(BUFFER, &encoded("\"a.txt\" \"b.txt\"", true));
                            custom_message(&ctx, memory, parent, CDM_SETCONTROLTEXT, FILE_EDIT_ID, BUFFER);
                        }
                        CDN_FOLDERCHANGE => say("multi folderchange 1".into()),
                        CDN_SELCHANGE => say("multi selchange 1".into()),
                        CDN_FILEOK => {
                            custom_message(&ctx, memory, parent, CDM_GETSPEC, 260, BUFFER);
                            say(format!("multi fileok-spec {}", read_text(memory, BUFFER, true)));
                            say(format!("multi fileok-file {}", list(memory, FILE, true)));
                        }
                        _ => {}
                    }
                    0
                }));
            }
            // (The guest posts IDOK from its hook; here Enter is typed.)
            type_and_enter(&ctx, "");
            let chosen = get_file_name(&ctx, &mut memory, OFN, false, true);
            let mut lines = std::mem::take(&mut *said.borrow_mut());
            lines.push(format!("multi result {chosen}"));
            lines.push(format!("multi file {}", list(&mut memory, FILE, true)));
            lines.push(format!("multi offset {:x}", field(&mut memory, 14)));
            lines.push(format!("multi pathmustexist {}", u32::from(field(&mut memory, 13) & OFN_PATHMUSTEXIST != 0)));
            lines.push(format!("multi cwd {}", String::from_utf8_lossy(&ctx.shared.borrow().current_dir)));
            assert_eq!(
                lines,
                [
                    "multi init-lparam-is-ofn 1",
                    "multi initdone-from-parent 1",
                    "multi folder-size a",
                    "multi folder C:\\FDTEST",
                    "idlist same-size 1",
                    "idlist path C:\\FDTEST",
                    "multi types-visible 0",
                    "multi folderchange 1",
                    "multi selchange 1",
                    "multi fileok-spec \"a.txt\" \"b.txt\"",
                    "multi fileok-file C:\\FDTEST|a.txt|b.txt|",
                    "multi result 1",
                    "multi file C:\\FDTEST|a.txt|b.txt|",
                    "multi offset a",
                    "multi pathmustexist 1",
                    "multi cwd C:\\FDTEST",
                ],
                "ptr {ptr}"
            );

            // reject: CDN_FILEOK refused once; OFN_NOCHANGEDIR.
            ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, true, "", "C:\\FDTEST", 1);
            set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
            let file_oks = std::rc::Rc::new(std::cell::Cell::new(0u32));
            {
                let (ctx, said, file_oks) = (ctx.clone(), said.clone(), file_oks.clone());
                memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                    if msg != WM_NOTIFY {
                        return 0;
                    }
                    let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap();
                    let code = notify_code(memory, lparam);
                    if code == CDN_INITDONE {
                        memory.write_bytes(BUFFER, &encoded("a", true));
                        custom_message(&ctx, memory, parent, CDM_SETCONTROLTEXT, FILE_EDIT_ID, BUFFER);
                    }
                    if code == CDN_FILEOK {
                        file_oks.set(file_oks.get() + 1);
                        if file_oks.get() == 1 {
                            said.borrow_mut().push("reject refused 1".into());
                            controls::set_msg_result(&ctx, hwnd, 1);
                            return 1;
                        }
                    }
                    0
                }));
            }
            keys(&ctx, "\n\n");
            let chosen = get_file_name(&ctx, &mut memory, OFN, false, true);
            let mut lines = std::mem::take(&mut *said.borrow_mut());
            lines.push(format!("reject result {chosen}"));
            lines.push(format!("reject fileoks {}", file_oks.get()));
            lines.push(format!("reject file {}", read_back(&mut memory, FILE, true)));
            lines.push(format!("reject offsets {:x}", field(&mut memory, 14) << 8 | field(&mut memory, 15)));
            lines.push(format!("reject cwd {}", String::from_utf8_lossy(&ctx.shared.borrow().current_dir)));
            assert_eq!(
                lines,
                ["reject refused 1", "reject result 1", "reject fileoks 2", "reject file C:\\FDTEST\\a.txt", "reject offsets a0c", "reject cwd C:\\"],
                "ptr {ptr}"
            );

            // small: GetSaveFileNameA with an lpstrFile of 8.
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, false, "", "C:\\FDTEST", 0);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 8, 8);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 16, 0);
            set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
            {
                let ctx = ctx.clone();
                memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                    if msg == WM_NOTIFY && notify_code(memory, lparam) == CDN_INITDONE {
                        let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap();
                        memory.write_bytes(BUFFER, &encoded("long_name.txt", false));
                        custom_message(&ctx, memory, parent, CDM_SETCONTROLTEXT, FILE_EDIT_ID, BUFFER);
                    }
                    0
                }));
            }
            type_and_enter(&ctx, "");
            let chosen = get_file_name(&ctx, &mut memory, OFN, true, false);
            let needed = u16::from_le_bytes(memory.read_bytes(FILE, 2).unwrap().try_into().unwrap());
            assert_eq!(
                [format!("small result {chosen}"), format!("small error {:x}", extended_error(&ctx)), format!("small needed {needed:x}")],
                ["small result 0", "small error 3003", "small needed 18"],
                "ptr {ptr}"
            );

            // old: GetOpenFileNameA, old style, its hook the procedure.
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, false, "", "C:\\FDTEST", 2);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 16, 0);
            set_flags(&mut memory, OFN_ENABLEHOOK | OFN_ALLOWMULTISELECT | OFN_HIDEREADONLY);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
            let file_ok = user::register_message(&ctx, FILEOKSTRING);
            {
                let (ctx, said) = (ctx.clone(), said.clone());
                memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                    if msg == user::WM_INITDIALOG {
                        said.borrow_mut().push(format!("old init-lparam-is-ofn {}", u32::from(lparam == OFN)));
                        let path = custom_message(&ctx, memory, hwnd, CDM_GETFILEPATH, 0, 0).unwrap();
                        said.borrow_mut().push(format!("old getfilepath {path:x}"));
                        set_file_name(&ctx, hwnd, "\"a.txt\" \"c.log\"");
                        return 1;
                    }
                    if msg == file_ok {
                        said.borrow_mut().push(format!("old fileokstring {}", u32::from(lparam == OFN)));
                    }
                    0
                }));
            }
            type_and_enter(&ctx, "");
            let chosen = get_file_name(&ctx, &mut memory, OFN, false, false);
            let mut lines = std::mem::take(&mut *said.borrow_mut());
            lines.push(format!("old result {chosen}"));
            lines.push(format!("old file {}", read_back(&mut memory, FILE, false)));
            lines.push(format!("old offset {:x}", field(&mut memory, 14)));
            assert_eq!(
                lines,
                ["old init-lparam-is-ofn 1", "old getfilepath ffffffff", "old fileokstring 1", "old result 1", "old file C:\\FDTEST a.txt c.log", "old offset a"],
                "ptr {ptr}"
            );
        }
    }
}
