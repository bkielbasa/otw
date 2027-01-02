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
use crate::win32::filedlg_kept::{self, Client};
use crate::win32::filedlg_place;
use crate::win32::unicode;
use crate::win32::user::{self, CreateParams, WS_CHILD, WS_VISIBLE};
use crate::win32::x64::{View, OPENFILENAME};
#[cfg(test)]
use crate::win32::read_cstr;
use crate::win32::{read_cstr_at, ApiContext, GuestMemory};

// ── Windows' control ids (dlgs.h) ────────────────────────────────────────

/// The File name edit of an old-style dialog (edt1). An Explorer-style
/// one has none: its File name is cmb13 (`FILE_COMBO_ID`), and a program
/// that says edt1 to CDM_SETCONTROLTEXT or CDM_HIDECONTROL means that.
pub const FILE_EDIT_ID: u32 = 0x480;
/// File name in an Explorer-style dialog (cmb13): a ComboBoxEx32 whose
/// edit control is typed in (`name_edit`) and whose list holds the files
/// chosen lately (#2316). Windows has no edt1 there (filedlg2253.c,
/// #2253): a hook that measures the dialog's rows takes cmb13's place.
pub const FILE_COMBO_ID: u32 = 0x47C;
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
/// FlagsEx: no bar of places.
pub const OFN_EX_NOPLACESBAR: u32 = 0x1;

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
pub const CDERR_DIALOGFAILURE: u32 = 0xFFFF;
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
const WS_GROUP: u32 = 0x0002_0000;
const CBN_SELCHANGE: u32 = 1;
const CBN_DROPDOWN: u32 = 7;
const CB_SETITEMHEIGHT: u32 = 0x0153;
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
    /// CDN_FILEOK. Whole: a 64-bit program's may be above 4 GiB (#2143).
    pub ofn: u64,
    /// lpfnHook as the subsystem calls it (a 64-bit program's above 4 GiB
    /// through a thunk, `x64::code`), hInstance as the subsystem knows
    /// the module (`images::internal_address`), lpTemplateName whole (an
    /// ID under 0x10000, else a name anywhere); with
    /// OFN_ENABLETEMPLATEHANDLE `template` is the template, hInstance
    /// whole (#2161).
    pub hook: u32,
    pub instance: u32,
    pub template: u64,
    /// FlagsEx (OFN_EX_*), which only the whole OPENFILENAME has.
    pub flags_ex: u32,
    /// The OPENFILENAME is the short one (Windows NT 4's: lStructSize 76,
    /// or 136 for a 64-bit program), without pvReserved, dwReserved and
    /// FlagsEx.
    pub short: bool,
}

impl Request {
    /// The Explorer-style dialog without the bar of places (#2359), a
    /// smaller dialog: asked for with OFN_EX_NOPLACESBAR, and what a
    /// program that gives the short OPENFILENAME with a hook or a
    /// template gets.
    pub fn small(&self) -> bool {
        self.explorer() && (self.flags_ex & OFN_EX_NOPLACESBAR != 0 || self.short && !shows_item(self.flags))
    }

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

/// What an item dialog's program asked of it that an OPENFILENAME has no
/// field for: the GUID it keeps its state under
/// (IFileDialog::SetClientGuid), the folder it must open in (SetFolder),
/// and the one it opens in when it has kept none (SetDefaultFolder).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemAsk {
    pub client: Option<[u8; 16]>,
    pub folder: Option<String>,
    pub default_folder: Option<String>,
}

/// Listeners for the dialogs to come, by their OPENFILENAME.
#[derive(Debug, Default)]
struct Listeners(std::collections::HashMap<u64, (Listener, u32, ItemAsk)>);

/// Have `listener` (with `key`) hear the dialog the OPENFILENAME at `ofn`
/// is shown for, the next GetOpenFileName / GetSaveFileName of it.
pub fn listen(ctx: &ApiContext, ofn: u32, listener: Listener, key: u32) {
    listen_as(ctx, ofn, listener, key, ItemAsk::default());
}

/// [`listen`], for an item dialog that was asked `ask`.
pub fn listen_as(ctx: &ApiContext, ofn: u32, listener: Listener, key: u32, ask: ItemAsk) {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Listeners>().0.insert(u64::from(ofn), (listener, key, ask));
}

/// No one to hear the dialog of `ofn` any more (it was not shown).
pub fn unlisten(ctx: &ApiContext, ofn: u32) {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Listeners>().0.remove(&u64::from(ofn));
}

/// A dialog's state while it is up.
#[derive(Clone, Debug, Default)]
struct State {
    /// The folder listed, as `C:\a\b` (`C:\` for the root), or one of the
    /// places that are no folders of the disk (`shell`).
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
    /// Whether the program set `default_ext` while the dialog was up: the
    /// name no longer follows the type (`extension`).
    own_extension: bool,
    /// The list's entries, as its items are: (name, a folder).
    entries: Vec<(String, bool)>,
    /// Where each entry leads: its whole path, or a place (an old-style
    /// template's list has none: its files are in the folder).
    targets: Vec<String>,
    /// The Look in combo's folders, as its items are.
    look_in: Vec<String>,
    chosen: Option<Choice>,
    flags: u32,
    save: bool,
    wide: bool,
    ofn: u64,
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
    /// Whose folder a file chosen here is kept as (`filedlg_kept`); None
    /// for an old-style dialog, which keeps none.
    kept: Option<Client>,
    /// An item dialog (the shell's): its place is kept as it closes.
    item: bool,
    /// The owner the dialog was placed by (0: none).
    placed_by: u32,
    /// The least a dialog that can be sized is sized to (its
    /// ptMinTrackSize), and the most ((0, 0): the system's).
    track: ((i32, i32), (i32, i32)),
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
    get_file_name_at(ctx, memory, u64::from(ofn), save, wide)
}

/// [`get_file_name`] of an OPENFILENAME at a whole address: a 64-bit
/// program's, and the strings and buffers it points to, may be above
/// 4 GiB (#2143). Its fields are read in the process's layout (152
/// bytes, pointers 8 bytes each, in a 64-bit one).
pub fn get_file_name_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, ofn: u64, save: bool, wide: bool) -> u32 {
    set_extended_error(ctx, 0);
    let view = View::new_at(memory, &OPENFILENAME, ofn);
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
    let request = read_request_at(ctx, memory, ofn, save, wide);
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

/// [`read_text_at`] below 4 GiB (the tests' buffers).
#[cfg(test)]
fn read_text(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    read_text_at(memory, u64::from(va), wide)
}

/// A string field of an OPENFILENAME: ANSI through the code page, or
/// UTF-16 whole, at a whole address (#2143).
fn read_text_at(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    if va == 0 {
        String::new()
    } else if wide {
        String::from_utf16_lossy(&unicode::read_wstr_at(memory, va))
    } else {
        unicode::ansi_to_string(&read_cstr_at(memory, va))
    }
}

/// A path field of an OPENFILENAME: UTF-16 whole, or an A caller's as
/// its A file functions take it (`crt::read_path`: the code page for the
/// program's call, UTF-8 for OTW's own, #706). At a whole address (#2143).
fn read_path_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    if va == 0 {
        String::new()
    } else if wide {
        String::from_utf16_lossy(&unicode::read_wstr_at(memory, va))
    } else {
        String::from_utf8_lossy(&crate::win32::crt::read_path_at(ctx, memory, va)).into_owned()
    }
}

/// [`read_strings_at`] below 4 GiB (the tests' buffers).
#[cfg(test)]
fn read_strings(memory: &mut dyn GuestMemory, va: u32, wide: bool, most: usize) -> Vec<String> {
    read_strings_at(memory, u64::from(va), wide, most)
}

/// NUL-terminated strings one after another, up to an empty one (or
/// `most` of them), at a whole address (#2143).
fn read_strings_at(memory: &mut dyn GuestMemory, va: u64, wide: bool, most: usize) -> Vec<String> {
    let mut strings = Vec::new();
    let mut cursor = va;
    while cursor != 0 && strings.len() < most {
        let (text, size) = if wide {
            let units = unicode::read_wstr_at(memory, cursor);
            (String::from_utf16_lossy(&units), units.len() as u64 * 2 + 2)
        } else {
            let bytes = read_cstr_at(memory, cursor);
            (unicode::ansi_to_string(&bytes), bytes.len() as u64 + 1)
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
fn read_filter(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<(String, String)> {
    let strings = read_strings_at(memory, va, wide, 64);
    strings.chunks(2).map(|pair| (pair[0].clone(), pair.get(1).cloned().unwrap_or_default())).collect()
}

/// lpstrCustomFilter: a description (perhaps empty) and patterns.
fn read_custom_filter(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<(String, String)> {
    if va == 0 {
        return None;
    }
    let description = read_text_at(memory, va, wide);
    let skip = if wide { description.encode_utf16().count() as u64 * 2 + 2 } else { unicode::string_to_ansi(&description).len() as u64 + 1 };
    let patterns = read_text_at(memory, va + skip, wide);
    (!patterns.is_empty()).then_some((description, patterns))
}

/// The request an OPENFILENAME(A or W) makes.
pub fn read_request(ctx: &ApiContext, memory: &mut dyn GuestMemory, ofn: u32, save: bool, wide: bool) -> Request {
    read_request_at(ctx, memory, u64::from(ofn), save, wide)
}

/// [`read_request`] of an OPENFILENAME at a whole address, its pointers
/// whole (#2143): the strings read where they are, the hook a thunk
/// when it is above 4 GiB, hInstance the module as the subsystem knows
/// it (a 64-bit program's image at its high view, #1470).
pub fn read_request_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, ofn: u64, save: bool, wide: bool) -> Request {
    let view = View::new_at(memory, &OPENFILENAME, ofn);
    let field = |memory: &mut dyn GuestMemory, index: usize| view.get32(memory, index);
    let whole = |memory: &mut dyn GuestMemory, index: usize| view.get(memory, index);
    let (owner, filter_index, flags) = (field(memory, 1), field(memory, 6), field(memory, 13));
    // lStructSize: the whole structure or the short one.
    let size = field(memory, 0);
    let (short_size, whole_size) = if memory.ptr_size() == 8 { (136, 152) } else { (76, 88) };
    let whole_instance = view.get(memory, 2);
    let instance = crate::win32::vmem::images::internal_address(ctx, memory, whole_instance);
    let (filter, custom, file) = (whole(memory, 3), whole(memory, 4), whole(memory, 7));
    let (initial_dir, title, default_ext) = (whole(memory, 11), whole(memory, 12), whole(memory, 16));
    // With OFN_ENABLETEMPLATEHANDLE, hInstance is the template itself,
    // whole: a 64-bit program's may be in its memory above 4 GiB (#2161).
    let template = if flags & OFN_ENABLETEMPLATEHANDLE != 0 { whole_instance } else { whole(memory, 19) };
    // (Only a hook asked for is made a thunk.)
    let hook = if flags & OFN_ENABLEHOOK != 0 { view.get_code(ctx, memory, 18) } else { field(memory, 18) };
    Request {
        owner,
        save,
        wide,
        caption: (title != 0).then(|| read_text_at(memory, title, wide)).filter(|t| !t.is_empty()),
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
        flags_ex: if size == whole_size { field(memory, 22) } else { 0 },
        short: size == short_size,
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
    write_choice_at(ctx, memory, u64::from(ofn), wide, choice)
}

/// [`write_choice`] into an OPENFILENAME at a whole address, through its
/// whole pointers (lpstrFile, lpstrFileTitle, lpstrCustomFilter, #2143).
pub fn write_choice_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, ofn: u64, wide: bool, choice: &Choice) -> Result<(), u32> {
    let view = View::new_at(memory, &OPENFILENAME, ofn);
    let (file, max_file, title, max_title) = (view.get(memory, 7), view.get32(memory, 8), view.get(memory, 9), view.get32(memory, 10));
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
            unicode::write_wide_at(memory, file, &units, false);
        }
        let path: Vec<u16> = choice.paths.first().map(|p| p.encode_utf16().collect()).unwrap_or_default();
        if title != 0 && max_title > 0 && !several {
            let name = &path[name_offsets(&path).0..];
            unicode::write_wide_at(memory, title, &name[..name.len().min(max_title as usize - 1)], true);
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
            let _ = memory.write_bytes_at(file, &bytes);
        }
        let path = choice.paths.first().map(|p| crate::win32::crt::path_out(ctx, memory, p.as_bytes())).unwrap_or_default();
        if title != 0 && max_title > 0 && !several {
            let name = &path[name_offsets(&path).0..];
            let _ = crate::win32::write_cstr_at(memory, title, &name[..name.len().min(max_title as usize - 1)]);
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
    let (custom, max_custom) = (view.get(memory, 4), view.get32(memory, 5));
    if custom != 0 && !choice.patterns.is_empty() {
        let description = read_text_at(memory, custom, wide);
        if wide {
            let units: Vec<u16> = description.encode_utf16().chain([0]).chain(choice.patterns.encode_utf16()).chain([0]).collect();
            if units.len() <= max_custom as usize {
                unicode::write_wide_at(memory, custom, &units, false);
            }
        } else {
            let bytes = [unicode::string_to_cp(&description), vec![0], unicode::string_to_cp(&choice.patterns), vec![0]].concat();
            if bytes.len() <= max_custom as usize {
                let _ = memory.write_bytes_at(custom, &bytes);
            }
        }
    }
    Ok(())
}

/// lpstrFile too small: the size it needs in its first two bytes, as
/// Windows leaves it with FNERR_BUFFERTOOSMALL.
fn write_needed(memory: &mut dyn GuestMemory, ofn: u64, needed: u32) {
    let file = View::new_at(memory, &OPENFILENAME, ofn).get(memory, 7);
    if file != 0 {
        let _ = memory.write_bytes_at(file, &(needed.min(0xFFFF) as u16).to_le_bytes());
    }
}

/// Send `msg` with an lParam OTW holds whole (the OPENFILENAME): a 64-bit
/// program's procedure gets it whole (`x64::message_params` finds the
/// message relayed), a 32-bit one's as it is (#2143).
fn send_whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u64) -> u32 {
    crate::win32::x64::as_call(ctx, &[u64::from(msg), u64::from(wparam), lparam], || user::send(ctx, memory, hwnd, msg, wparam, lparam as u32))
}

/// Call an old-style hook (the dialog's own procedure) with an lParam OTW
/// holds whole, as [`send_whole`] sends one.
fn call_hook_whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, hook: u32, dialog: u32, msg: u32, wparam: u32, lparam: u64) -> Option<u32> {
    crate::win32::x64::as_call(ctx, &[u64::from(msg), u64::from(wparam), lparam], || unicode::call_proc(ctx, memory, hook, dialog, msg, wparam, lparam as u32))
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
    let index = names.iter().position(|n| crate::filesystem::same_name(n, name))?;
    #[cfg(not(feature = "std"))]
    if !entries[index].short_name().is_empty() {
        return Some(entries[index].short_name().to_string());
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    crate::filesystem::short_names(&refs).swap_remove(index)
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
    let ext = extension::of_patterns(&patterns).unwrap_or(default.as_str());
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

/// What the list shows for `folder`: its folders, then its files that
/// match `patterns`, each kind in name order without case. Names as the
/// drive keeps them, whole (UTF-8 on the host, UTF-16 here). No `..`:
/// Windows' list has none (filedlg2408.c), Up and Backspace go up.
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
    folders.into_iter().map(|n| (n, true)).chain(files.into_iter().map(|n| (n, false))).collect()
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
    if filedlg_place::owner_gone(ctx, request.owner) {
        set_extended_error(ctx, CDERR_DIALOGFAILURE);
        return None;
    }
    if !user::interactive(ctx, memory) {
        return None;
    }
    let owner_top = if request.owner != 0 {
        user::owner_top(ctx, request.owner)
    } else {
        ctx.shared.borrow().gui.active_hwnd
    };
    let (dialog, edit) = open(ctx, memory, request, owner_top)?;
    let modal_owner = user::ModalOwner::disable(ctx, memory, owner_top);
    user::show_window(ctx, memory, dialog, 5);
    announce(ctx, memory, dialog);
    // File name has the focus, its text selected (typing replaces it),
    // also when a listener named the file as the dialog came up.
    user::set_focus(ctx, memory, edit);
    user::send(ctx, memory, edit, EM_SETSEL, 0, u32::MAX);
    let result = controls::run_modal_keep_with(ctx, memory, dialog, modal_owner);
    let choice = finish(ctx, dialog);
    if !memory.stopping() {
        user::destroy_window(ctx, memory, dialog);
        if owner_top != 0 && user::is_window(ctx, owner_top) {
            user::activate(ctx, memory, owner_top, 1);
        }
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
    tell(ctx, memory, dialog, &Event::FolderChanging(&outward(ctx, &folder)));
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

/// What a program's Explorer-style dialogs with a hook or template were
/// given as lpstrInitialDir so far (the process's): none yet, the first
/// one, or more than one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum InitialDirs {
    #[default]
    None,
    First(String),
    Several,
}

/// Whether a hooked dialog given `initial_dir` opens in the folder a
/// file was last chosen in instead (filedlg2314.c, rounds h, i and c):
/// it does when the program gives the lpstrInitialDir it gave first once
/// more, until it gives another one; from then on every lpstrInitialDir
/// is taken as it is. (So a program that names its documents' folder
/// each time follows the user, one that names a folder per file does
/// not.)
fn follows_last(ctx: &ApiContext, initial_dir: &str) -> bool {
    let given = initial_dir.trim_end_matches('\\').to_lowercase();
    let mut shared = ctx.shared.borrow_mut();
    let dirs = shared.ext.get_mut::<InitialDirs>();
    match dirs {
        InitialDirs::None => {
            *dirs = InitialDirs::First(given);
            false
        }
        InitialDirs::First(first) if *first == given => true,
        InitialDirs::First(_) => {
            *dirs = InitialDirs::Several;
            false
        }
        InitialDirs::Several => false,
    }
}

/// The folder a dialog opens in, the first of these that is a folder
/// (as measured on Windows, `filedlg2314.c`):
///
/// * an item dialog (`ask`): the one given to SetFolder, the one a file
///   was last chosen in (by the program, or under its client GUID), the
///   one given to SetDefaultFolder, the user's Documents;
/// * an Explorer-style GetOpenFileName / GetSaveFileName dialog: the one
///   lpstrFile names; lpstrInitialDir (with a hook or template: the last
///   one instead when `follows_last`); the one a file was last chosen
///   in; the current directory when it holds a file of the type shown;
///   Documents;
/// * an old-style dialog (`kept` None): the one lpstrFile names,
///   lpstrInitialDir;
///
/// then the current directory, else C:\.
fn first_folder(ctx: &ApiContext, request: &Request, patterns: &[String], ask: Option<&ItemAsk>, kept: Option<&Client>) -> String {
    let current = String::from_utf8_lossy(&ctx.shared.borrow().current_dir).into_owned();
    let base = if current.len() >= 2 && current.as_bytes()[1] == b':' { current.clone() } else { "C:\\".into() };
    let named = folder_of(&request.file).filter(|f| !f.is_empty()).map(str::to_string);
    let given = (!request.initial_dir.is_empty()).then(|| request.initial_dir.clone());
    let last = kept.and_then(|client| filedlg_kept::folder(ctx, client));
    let documents = unicode::special_folder(ctx, 0x05);
    let candidates = match (ask, kept) {
        (Some(ask), _) => vec![ask.folder.clone(), given, last, ask.default_folder.clone(), documents],
        (None, Some(client)) => {
            let here = Some(current.clone()).filter(|c| folder_entries(ctx, &join(&base, c), patterns).iter().any(|entry| !entry.1));
            let follows = named.is_none() && *client == Client::Hooked && given.as_ref().is_some_and(|g| follows_last(ctx, g)) && last.is_some();
            let given = given.filter(|_| !follows);
            vec![named, given, last, here, documents]
        }
        (None, None) => vec![named, given],
    };
    candidates
        .into_iter()
        .chain([Some(current)])
        .flatten()
        .filter(|f| !f.is_empty())
        .map(|f| join(&base, &f))
        .find(|f| is_folder(ctx, f))
        .unwrap_or_else(|| "C:\\".into())
}

/// Whether GetOpenFileName / GetSaveFileName with `flags` show the item
/// dialog (625 x 480, sizable, its place kept): Explorer-style with no
/// hook and no template asked for; OFN_ENABLEHOOK with no hook named is
/// the Explorer-style dialog still (filedlg2345.c, group look, #2346).
fn shows_item(flags: u32) -> bool {
    explorer(flags) && flags & (OFN_ENABLEHOOK | OFN_ENABLETEMPLATE | OFN_ENABLETEMPLATEHANDLE) == 0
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
    bars::sweep(ctx, memory);
    let flags = request.flags;
    let split = !request.explorer() && flags & (OFN_ENABLETEMPLATE | OFN_ENABLETEMPLATEHANDLE) != 0;
    let heard = (request.ofn != 0).then(|| ctx.shared.borrow_mut().gui.ext.get_mut::<Listeners>().0.remove(&request.ofn)).flatten();
    let (listener, ask) = match heard {
        Some((listener, key, ask)) => (Some((listener, key)), Some(ask)),
        None => (None, None),
    };
    // An item dialog (the shell's, heard by a listener, and
    // GetOpenFileName's without a hook or template, #2346) can be sized
    // and comes up at its own size (`filedlg_place`).
    let heard = listener.is_some() && request.explorer();
    let ask = ask.filter(|_| heard);
    // (OFN_EX_NOPLACESBAR is the small Explorer-style dialog also with
    // no hook, sizable as an item dialog is: filedlg2345.c, round p2.)
    let small = !heard && request.small();
    let item = heard || shows_item(flags) && !small;
    // Whose folder it opens in and keeps (`filedlg_kept`).
    let kept = request.explorer().then(|| match &ask {
        Some(ask) => ask.client.map_or(Client::Program, Client::Guid),
        None if flags & (OFN_ENABLEHOOK | OFN_ENABLETEMPLATE | OFN_ENABLETEMPLATEHANDLE) != 0 => Client::Hooked,
        None => Client::Program,
    });
    // An item dialog's File name may hold a whole path (SetFileName):
    // the dialog opens where it would without it, and the path is what
    // is chosen.
    let name = if heard { request.file.clone() } else { file_part(&request.file).to_string() };
    let flags = if item || small && shows_item(flags) { flags | OFN_ENABLESIZING } else { flags };
    // Whose client area the dialog comes up at: the owner the program
    // named, none when it named none.
    let placed_by = if request.owner != 0 { owner_top } else { 0 };

    let (filter, custom_filter) = match &request.custom_filter {
        Some(custom) => ([vec![custom.clone()], request.filter.clone()].concat(), true),
        None => (request.filter.clone(), false),
    };
    // nFilterIndex 0 is the custom filter (or the first type).
    let index = if custom_filter { request.filter_index + 1 } else { request.filter_index };
    let mut state = State {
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
        kept: kept.clone(),
        item,
        placed_by,
        ..State::default()
    };
    state.folder = first_folder(ctx, request, &patterns(&state), ask.as_ref(), kept.as_ref());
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
        standard_dialog(ctx, memory, request, owner_top, &caption, flags, small)
    };
    if dialog == 0 {
        return None;
    }
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.insert(dialog, state);
    let edit = name_edit(ctx, dialog);
    set_file_name(ctx, dialog, &name);
    let check = controls::dialog_item_of(ctx, dialog, READ_ONLY_ID);
    if check != 0 {
        // (An Explorer-style dialog's box is there, hidden, also with
        // OFN_HIDEREADONLY: not ticked then, as when it was not there.)
        let ticked = flags & OFN_READONLY != 0 && (split || flags & OFN_HIDEREADONLY == 0);
        user::send(ctx, memory, check, BM_SETCHECK, u32::from(ticked), 0);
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
        // (cmb13's Edit takes its place for that font, 14 high, #2343.)
        match controls::dialog_item_of(ctx, dialog, FILE_COMBO_ID) {
            0 => {}
            combo => {
                user::send(ctx, memory, combo, user::WM_SIZE, 0, 0);
            }
        }
        bars::shown(ctx, memory, dialog);
    }

    let custom = request.explorer() && flags & (OFN_ENABLEHOOK | OFN_ENABLETEMPLATE | OFN_ENABLETEMPLATEHANDLE) != 0;
    // An Explorer-style hook sees the dialog at its first place from
    // WM_INITDIALOG on; a kept one comes after CDN_INITDONE (#2471).
    let first = custom.then(|| filedlg_place::settle_first(ctx, memory, dialog, placed_by)).flatten();
    if custom {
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
    }
    if !split && user::is_window(ctx, dialog) {
        // Its size from here on is what `resized` places the controls
        // by (a hook's WM_INITDIALOG that made the dialog larger before
        // this left them where they were, as on Windows); then its
        // place (a custom one's is settled already), and an item
        // dialog's size.
        let (_, _, w, h) = place(ctx, dialog);
        // What it can be sized to (`min_max`): an item dialog between
        // its least size and the work area; an Explorer-style one no
        // smaller than it comes up.
        let track = if item {
            let shared = ctx.shared.borrow();
            let work = user::work_area(&shared.gui);
            (filedlg_place::item_least(request.save, user::frame_metrics(&shared.gui).dpi), (work.width(), work.height()))
        } else if flags & OFN_ENABLESIZING != 0 {
            ((w, h), (0, 0))
        } else {
            Default::default()
        };
        with_state(ctx, dialog, |s| (s.size, s.track) = ((w, h), track));
        let left = kept.as_ref().filter(|_| item).and_then(|client| filedlg_kept::places(ctx, client).of(request.save));
        let kind = match (item, request.explorer()) {
            (true, _) => filedlg_place::Kind::Item(left),
            (false, true) => filedlg_place::Kind::Explorer,
            (false, false) => filedlg_place::Kind::OldStyle,
        };
        // (A sizable Explorer-style one comes up as the last one closed.)
        if custom {
            filedlg_place::settle_grown(ctx, memory, dialog, placed_by, first);
        } else if item || !sized::settle(ctx, memory, dialog, placed_by, request.explorer() && flags & OFN_ENABLESIZING != 0) {
            filedlg_place::settle(ctx, memory, dialog, placed_by, kind);
        }
    }
    if custom {
        notify(ctx, memory, dialog, CDN_INITDONE);
        sized::settle(ctx, memory, dialog, placed_by, flags & OFN_ENABLESIZING != 0);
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
        send_whole(ctx, memory, dialog, user::WM_INITDIALOG, edit, request.ofn);
    }
    if !user::is_window(ctx, dialog) {
        return None;
    }
    Some((dialog, edit))
}

/// OTW's own dialog: Look in, the list (folders and files), File name,
/// the types, Open and Cancel, Read only and Help.
fn standard_dialog(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request, owner_top: u32, caption: &str, flags: u32, small: bool) -> u32 {
    // Rows: Look in; the list; File name and Open; the type and Cancel;
    // Read only and Help when either is shown. An Explorer-style Save As
    // has the Read only box but never shows it, whatever
    // OFN_HIDEREADONLY says (filedlg2253.c, #2253): a hook that adds a
    // row of its own below the types has the place free.
    let read_only_shown = flags & OFN_HIDEREADONLY == 0 && !(request.save && request.explorer());
    // OFN_ENABLESIZING (an Explorer-style dialog's): a sizing border.
    let sizing = if request.explorer() && flags & OFN_ENABLESIZING != 0 { user::WS_THICKFRAME } else { 0 };
    let style = user::WS_POPUP | user::WS_CAPTION | user::WS_SYSMENU | user::WS_DLGFRAME | sizing;
    // Windows' places at 96 DPI (`filedlg_small`): the dialog with the
    // bar of places, or the smaller one without it (#2359).
    let help = flags & OFN_SHOWHELP != 0;
    let at = if small { layout::small(read_only_shown, help, request.short) } else { layout::wide(read_only_shown, help) };
    let (cw, ch) = at.client;
    // (With the short OPENFILENAME File name is edt1.)
    let file_combo = request.explorer() && !(small && request.short);
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, user::WS_EX_DLGMODALFRAME, false);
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
            // (Its place comes once it is whole: `filedlg_place::settle`.)
            x: 0,
            y: 0,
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
    // (SS_NOTIFY, WS_GROUP, and SS_RIGHT with the bar of places: the
    // labels' styles there.)
    child(memory, "Static", if request.save { "Save &in:" } else { "Look &in:" }, WS_GROUP | 0x100 | at.look_label_right, at.look_label, LOOK_IN_LABEL_ID);
    // CBS_DROPDOWNLIST | CBS_HASSTRINGS | WS_VSCROLL; its field 16 high,
    // so the combo is 22 (Windows' draws a folder's icon in it).
    let look_in = child(memory, "ComboBox", "", WS_TABSTOP | 0x203 | user::WS_VSCROLL, at.look_in, LOOK_IN_ID);
    user::send(ctx, memory, look_in, CB_SETITEMHEIGHT, u32::MAX, 16);
    // Right of Look in the toolbar, left of the list the bar of places
    // (`filedlg_bars`).
    if request.explorer() {
        bars::make(ctx, memory, dialog, request.wide, at.toolbar, at.bar_of_places);
    }
    let several = if flags & OFN_ALLOWMULTISELECT != 0 { LBS_EXTENDEDSEL } else { 0 };
    let list_at = at.list;
    let list = child(memory, "ListBox", "", WS_TABSTOP | LBS_NOTIFY | several | user::WS_VSCROLL, list_at, FILE_LIST_ID);
    // An Explorer-style dialog shows its folder in a list view over
    // lst1, which is there hidden, as on Windows (`filedlg_view`).
    if request.explorer() {
        user::show_window(ctx, memory, list, 0);
        view::make(ctx, memory, dialog, request.wide, list_at, several != 0);
    }
    child(memory, "Static", "File &name:", WS_GROUP | 0x100, at.file_label, FILE_LABEL_ID);
    if file_combo {
        // cmb13: a ComboBoxEx32 (CBS_DROPDOWN | CBS_AUTOHSCROLL) whose
        // edit is File name and whose list, filled as it drops, is the
        // files chosen lately (`fill_recent`); 22 high as Windows'.
        let name = child(memory, "ComboBoxEx32", "", WS_TABSTOP | 0x42, at.file, FILE_COMBO_ID);
        user::send(ctx, memory, name, CB_SETITEMHEIGHT, u32::MAX, 16);
    } else {
        child(memory, "Edit", "", WS_TABSTOP | 0x80, (at.file.0, at.file.1, at.file.2, at.edit_height), FILE_EDIT_ID);
    }
    let label = if request.save { "Save as &type:" } else { "Files of &type:" };
    child(memory, "Static", label, WS_GROUP | 0x100, at.type_label, TYPE_LABEL_ID);
    child(memory, "ComboBox", "", WS_TABSTOP | 0x203 | user::WS_VSCROLL, at.types, TYPE_ID);
    // The Read only box (BS_AUTOCHECKBOX, ticked with OFN_READONLY) and
    // Help are always there, hidden when not shown, as on Windows; an
    // old-style hook's dialog has them only when asked for.
    if request.explorer() || flags & OFN_HIDEREADONLY == 0 {
        let check = child(memory, "Button", "Open as &read-only", WS_TABSTOP | 0x3, at.read_only, READ_ONLY_ID);
        if !read_only_shown {
            user::show_window(ctx, memory, check, 0);
        }
    }
    child(memory, "Button", if request.save { "&Save" } else { "&Open" }, at.button_group | WS_TABSTOP | 1, at.open, 1);
    child(memory, "Button", "Cancel", at.button_group | WS_TABSTOP, at.cancel, 2);
    if request.explorer() || help {
        let button = child(memory, "Button", "&Help", at.button_group | WS_TABSTOP, at.help, HELP_ID);
        if !help {
            user::show_window(ctx, memory, button, 0);
        }
    }
    // A dialog that can be sized has a size grip in its corner.
    if sizing != 0 {
        bars::make_grip(ctx, memory, dialog, request.wide);
    }
    dialog
}

/// The program's template (OFN_ENABLETEMPLATE: lpTemplateName in
/// hInstance; OFN_ENABLETEMPLATEHANDLE: hInstance is the template), None
/// without either; Err with CommDlgExtendedError's code.
fn program_template(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request) -> Result<Option<DialogTemplate>, u32> {
    let flags = request.flags;
    if flags & OFN_ENABLETEMPLATEHANDLE != 0 {
        // (The template whole, `read_request_at`.)
        return controls::parse_template_at(memory, request.template).map(Some).ok_or(CDERR_LOADRESFAILURE);
    }
    if flags & OFN_ENABLETEMPLATE == 0 {
        return Ok(None);
    }
    // (A name whole: a 64-bit program's may be above 4 GiB, #2143.)
    let name = if request.template < 0x10000 {
        user::ResName::Id(request.template as u32)
    } else if request.wide {
        let text = String::from_utf16_lossy(&unicode::read_wstr_at(memory, request.template));
        match text.strip_prefix('#').and_then(|id| id.parse().ok()) {
            Some(id) => user::ResName::Id(id),
            None => user::ResName::Name(text.to_ascii_uppercase()),
        }
    } else {
        user::res_name_at(memory, request.template)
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
    let dialog = create_dialog_whole(ctx, memory, request, &template, owner_top, 0);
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
    let custom = create_dialog_whole(ctx, memory, request, &template, dialog, hook);
    if custom == 0 {
        return Ok(0);
    }
    arrange(ctx, memory, dialog, custom, given);
    user::show_window(ctx, memory, custom, 5);
    Ok(custom)
}

/// A dialog from `template` whose WM_INITDIALOG's lParam is the
/// OPENFILENAME, whole for a 64-bit program's procedure (#2143: the
/// dialog sends WM_INITDIALOG with its parameters whole, #2379).
fn create_dialog_whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request, template: &DialogTemplate, owner: u32, hook: u32) -> u32 {
    crate::win32::x64::as_call(ctx, &[request.ofn], || controls::create_dialog_from_whole(ctx, memory, request.instance, template, owner, hook, request.ofn))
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
    // (Where it comes up: `filedlg_place::settle`, once it is whole.)
    user::set_window_pos(ctx, memory, dialog, 0, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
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
    // What grows is the folder view; lst1 under it, hidden, stays as it
    // is (filedlg2345.c, round b3). An old-style dialog's list is lst1.
    let list = match view::list_of(ctx, dialog) {
        0 => controls::dialog_item_of(ctx, dialog, FILE_LIST_ID),
        view => view,
    };
    let lst1 = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    let (lx, ly, lw, lh) = place(ctx, list);
    let (view_right, view_bottom) = (lx + lw, ly + lh);
    let resize = |ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32, w: i32, h: i32| {
        user::set_window_pos(ctx, memory, hwnd, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    };
    resize(ctx, memory, list, lx, ly, lw + dx, lh + dy);
    let ours = user::children(&ctx.shared.borrow().gui, dialog);
    for control in ours {
        if control == list || control == lst1 || control == custom || bars::sized(ctx, memory, control, (dx, dy)) {
            continue;
        }
        let id = ctx.shared.borrow().gui.window(control).map_or(0, |w| w.id);
        let (x, y, cw, ch) = place(ctx, control);
        if y > view_bottom {
            match id {
                // (A combo box's height here is its field's and its
                // list's room: sized to the field alone its list would
                // drop with no row.)
                FILE_EDIT_ID | FILE_COMBO_ID | TYPE_ID => {
                    let room = ctx.shared.borrow().gui.window(control).map_or(0, |w| w.control.drop_height);
                    resize(ctx, memory, control, x, y + dy, cw + dx, ch + room);
                }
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
    // (lpOFN whole: a 64-bit program's may be above 4 GiB, #2143.)
    let _ = memory.write_ptr(block + ofn_at, ofn);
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
    let Some((folder, patterns, split, old)) = with_state(ctx, dialog, |s| (s.folder.clone(), patterns(s), s.split, !explorer(s.flags))) else {
        return;
    };
    // (An old-style dialog's list has `[..]` below a drive's root, as
    // DlgDirList lists it: the way up there.)
    let up = (old && folder.trim_end_matches('\\').len() > 2).then(|| ("..".to_string(), true));
    // (A place lists what it holds, each entry leading somewhere.)
    let (entries, targets): (Vec<(String, bool)>, Vec<String>) = match shell::entries(ctx, &folder, &patterns).filter(|_| !split) {
        Some(held) => held.into_iter().map(|entry| ((entry.name, entry.folder), entry.target)).unzip(),
        None => {
            let entries: Vec<(String, bool)> = up.into_iter().chain(folder_entries(ctx, &folder, &patterns)).collect();
            let targets = entries.iter().map(|entry| join(&folder, &entry.0)).collect();
            (entries, targets)
        }
    };
    if split {
        fill_split(ctx, memory, dialog, &folder, entries);
        return;
    }
    let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(list) {
        window.control.items = entries.iter().map(|e| controls::list_item(shown(e).encode_utf16().collect(), u64::from(e.1))).collect();
        window.control.selected = -1;
        window.control.marked.clear();
        window.control.top = 0;
    }
    with_state(ctx, dialog, |s| (s.entries, s.targets) = (entries, targets));
    view::fill(ctx, memory, dialog);
    seen::mark(ctx, &folder);
    let (look_in, current) = look::entries(ctx, dialog, &folder);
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
    let drives = look::drives(ctx, folder);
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
    if tell(ctx, memory, dialog, &Event::FolderChanging(&outward(ctx, &folder))) != 0 {
        return;
    }
    let (name, before) = with_state(ctx, dialog, |s| {
        let before = core::mem::replace(&mut s.folder, folder);
        s.typed_patterns = None;
        (if s.split { type_patterns(s) } else { String::new() }, before)
    })
    .unwrap_or_default();
    set_file_name(ctx, dialog, &name);
    fill_list(ctx, memory, dialog);
    // (Back goes to the folder left; the buttons follow the folder.)
    bars::left(ctx, dialog, &before);
    bars::shown(ctx, memory, dialog);
    notify(ctx, memory, dialog, CDN_FOLDERCHANGE);
}

/// The folder a dialog shows: a place that is no folder of the disk by
/// the name Windows gives it (`::{GUID}`).
pub fn folder(ctx: &ApiContext, dialog: u32) -> Option<String> {
    with_state(ctx, dialog, |s| s.folder.clone()).map(|folder| outward(ctx, &folder))
}

/// A dialog's folder as others are told it: the Desktop place is the
/// user's Desktop folder, as Windows names it.
fn outward(ctx: &ApiContext, folder: &str) -> String {
    match folder {
        shell::DESKTOP => shell::disk(ctx, folder).unwrap_or_else(|| folder.to_string()),
        folder => folder.to_string(),
    }
}

/// The file type a dialog has chosen (nFilterIndex: from 1, 0 the custom
/// filter); None without types.
pub fn type_index(ctx: &ApiContext, dialog: u32) -> Option<u32> {
    with_state(ctx, dialog, |s| filter_index_out(s)).flatten()
}

/// A dialog's File name, the edit control typed in: the one of cmb13 (a
/// ComboBoxEx32) in an Explorer-style dialog, edt1 in an old-style one
/// (a template's too).
pub fn name_edit(ctx: &ApiContext, dialog: u32) -> u32 {
    match controls::dialog_item_of(ctx, dialog, FILE_COMBO_ID) {
        0 => controls::dialog_item_of(ctx, dialog, FILE_EDIT_ID),
        combo => ctx.shared.borrow().gui.window(combo).map(|w| w.control.combo_edit).filter(|&edit| edit != 0).unwrap_or(combo),
    }
}

/// File name's list drops (CBN_DROPDOWN of cmb13): it is filled then,
/// with the files chosen lately that the type shown lists, whole paths,
/// the latest first, 20 at most (filedlg2314.c, groups names and
/// names2; until it drops the list is empty).
fn fill_recent(ctx: &ApiContext, dialog: u32) {
    let combo = controls::dialog_item_of(ctx, dialog, FILE_COMBO_ID);
    let Some(patterns) = with_state(ctx, dialog, |s| patterns(s)) else {
        return;
    };
    let names = recent_of(&filedlg_kept::names(ctx), &patterns);
    // (A combo box's items are its list window's, #861. Not through
    // CB_RESETCONTENT, which empties the field too.)
    let list = controls::list_of(ctx, combo);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(list) {
        window.control.items = names.iter().map(|name| controls::list_item(name.encode_utf16().collect(), 0)).collect();
        window.control.selected = -1;
    }
}

/// Of the files chosen lately (`names`, the latest first), those whose
/// name one of `patterns` matches: 20 at most.
fn recent_of(names: &[String], patterns: &[String]) -> Vec<String> {
    names.iter().filter(|path| patterns.iter().any(|pattern| pattern_matches(pattern, file_part(path)))).take(RECENT_SHOWN).cloned().collect()
}

/// How many files File name's list shows at most.
const RECENT_SHOWN: usize = 20;

/// The control a hook means by `id` in CDM_SETCONTROLTEXT and
/// CDM_HIDECONTROL: File name for edt1 where the dialog has cmb13.
fn named_control(ctx: &ApiContext, dialog: u32, id: u32) -> u32 {
    if id == FILE_EDIT_ID && controls::dialog_item_of(ctx, dialog, FILE_EDIT_ID) == 0 && controls::dialog_item_of(ctx, dialog, FILE_COMBO_ID) != 0 {
        FILE_COMBO_ID
    } else {
        id
    }
}

/// What File name holds, as text.
pub fn file_name(ctx: &ApiContext, dialog: u32) -> String {
    let edit = name_edit(ctx, dialog);
    ctx.shared.borrow().gui.window(edit).map(|w| String::from_utf16_lossy(&controls::edit_units(w))).unwrap_or_default()
}

/// Put `text` in File name (IFileDialog::SetFileName while it is up).
/// File name says `text` while the dialog is up, all of it selected (as
/// SetWindowText on the item dialog's File name combo box selects it):
/// IFileDialog::SetFileName from an event sink. Typing replaces it.
pub fn name_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, text: &str) {
    set_file_name(ctx, dialog, text);
    let edit = name_edit(ctx, dialog);
    user::send(ctx, memory, edit, EM_SETSEL, 0, u32::MAX);
}

pub fn set_file_name(ctx: &ApiContext, dialog: u32, text: &str) {
    let edit = name_edit(ctx, dialog);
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

/// Where the entry selected leads (its whole path, or a place), and
/// whether it is gone into.
fn selected_target(ctx: &ApiContext, dialog: u32) -> Option<(String, bool)> {
    let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    let selected = ctx.shared.borrow().gui.window(list).map(|w| w.control.selected)?;
    let index = usize::try_from(selected).ok()?;
    with_state(ctx, dialog, |s| {
        let (name, is_folder) = s.entries.get(index)?.clone();
        Some((s.targets.get(index).cloned().unwrap_or_else(|| join(&s.folder, &name)), is_folder))
    })
    .flatten()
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
    let Some(old_hook) = with_state(ctx, dialog, |s| s.old_hook) else {
        return;
    };
    if old_hook != 0 {
        // LBSELCHSTRING: (the list's id, its item | CD_LBSELCHANGE << 16).
        let list = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
        let index = ctx.shared.borrow().gui.window(list).map_or(0, |w| w.control.selected.max(0) as u32);
        let message = registered(ctx, LBSELCHSTRING);
        let _ = unicode::call_proc(ctx, memory, old_hook, dialog, message, FILE_LIST_ID, index & 0xFFFF);
    } else {
        notify(ctx, memory, dialog, CDN_SELCHANGE);
    }
}

/// A WM_COMMAND to the dialog from one of its controls.
pub fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) {
    match (id, code) {
        (1, _) => accept(ctx, memory, dialog),
        (2, _) => controls::end_dialog_with(ctx, dialog, 2),
        (FILE_COMBO_ID, CBN_DROPDOWN) => fill_recent(ctx, dialog),
        (FILE_LIST_ID, LBN_SELCHANGE) => selection_changed(ctx, memory, dialog),
        (FILE_LIST_ID, LBN_DBLCLK) => match (selected_entry(ctx, dialog), selected_target(ctx, dialog)) {
            (Some((_, true)), Some((target, _))) => enter_folder(ctx, memory, dialog, target),
            (Some((name, false)), _) => {
                set_file_name(ctx, dialog, &name);
                accept(ctx, memory, dialog);
            }
            _ => {}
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
                let (ofn, out, before) = with_state(ctx, dialog, |s| {
                    let before = type_patterns(s);
                    s.filter_index = index + 1;
                    s.typed_patterns = None;
                    (s.ofn, filter_index_out(s), before)
                })
                .unwrap_or_default();
                extension::type_chosen(ctx, dialog, &before);
                fill_list(ctx, memory, dialog);
                // The hook reads the new type in nFilterIndex.
                if let (true, Some(out)) = (ofn != 0, out) {
                    View::new_at(memory, &OPENFILENAME, ofn).set(memory, 6, out);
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
                    send_whole(ctx, memory, owner, message, dialog, ofn);
                }
            }
        }
        // The toolbar's buttons and the places (`filedlg_bars`).
        _ => {
            bars::command(ctx, memory, dialog, id);
        }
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
    let edit = name_edit(ctx, dialog);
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
    let (flags, save) = (state.flags, state.save);
    let validate = flags & OFN_NOVALIDATE == 0;
    let mut typed = typed.trim().to_string();
    if typed.is_empty() {
        if let Some((target, true)) = selected_target(ctx, dialog) {
            enter_folder(ctx, memory, dialog, target);
        }
        return;
    }
    // What is typed is in the folder shown. A place that is no folder of
    // the disk holds no names: only a whole path says something there.
    let whole = typed.trim_start_matches('"').as_bytes().get(1) == Some(&b':');
    let folder = match shell::disk(ctx, &state.folder) {
        Some(folder) => folder,
        None if whole => "C:\\".to_string(),
        None => return,
    };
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
    // Open of a file there without it keeps none); so does a name whose
    // extension nobody knows in the item Save As dialog (#2953).
    let mut extension_different = false;
    if extension::lacks(ctx, &state, &path) {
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
///
/// The item Save As dialog does not look: a file the program holds open,
/// however it shares it, only gets the question whether to replace it
/// (lo2953.c, group open). LibreOffice keeps its document open, and Save
/// As over it said the file was in use (#2953).
fn may_take(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, state: &State, path: &str) -> bool {
    let name = file_part(path);
    if state.flags & OFN_NOREADONLYRETURN != 0 && read_only(ctx, path) {
        let text = format!("{name}\nThis file is set to read-only.\nTry again with a different file name.");
        ask(ctx, memory, dialog, &text, MB_OK_WARNING);
        return false;
    }
    if state.flags & OFN_SHAREAWARE != 0 || extension::item_save(state) || !in_use(ctx, path, state.save) {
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
            let _ = write_choice_at(ctx, memory, state.ofn, state.wide, &Choice::one(path, None));
        }
        let message = registered(ctx, SHAREVISTRING);
        call_hook_whole(ctx, memory, state.old_hook, dialog, message, 0, state.ofn).unwrap_or(0)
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
        if let Err(needed) = write_choice_at(ctx, memory, state.ofn, state.wide, &choice) {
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
    if state.custom != 0 && state.flags & OFN_ENABLEHOOK != 0 && send_whole(ctx, memory, state.custom, file_ok, 0, state.ofn) != 0 {
        return;
    }
    if state.old_hook != 0 && call_hook_whole(ctx, memory, state.old_hook, dialog, file_ok, 0, state.ofn).unwrap_or(0) != 0 {
        return;
    }
    if let Some(folder) = choice.paths.first().and_then(|p| folder_of(p)) {
        ctx.shared.borrow_mut().current_dir = folder.as_bytes().to_vec();
        // The next dialog that names no folder opens here.
        if let Some(client) = &state.kept {
            filedlg_kept::keep_folder(ctx, client, folder);
        }
    }
    // And File name's list has the files chosen (`fill_recent`).
    if state.kept.is_some() {
        filedlg_kept::keep_names(ctx, &choice.paths);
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
    // (A 64-bit hook's buffer whole, as its SendMessage gave it, #2143.)
    let lparam = crate::win32::x64::message_params(ctx, dialog, msg, wparam, lparam).1;
    let put = |memory: &mut dyn GuestMemory, text: &str| put_text(memory, state.wide, text, wparam, lparam);
    Some(match msg {
        CDM_GETSPEC => put(memory, &file_name(ctx, dialog)),
        CDM_GETFILEPATH if explorer(state.flags) => {
            let typed = file_name(ctx, dialog);
            let typed = typed.trim().trim_matches('"');
            // (In This PC: the drive selected, whatever is typed; in
            // Home, Libraries and Network -1, typed or not, as
            // CDM_GETFOLDERPATH there: filedlg2408.c, group lookin.)
            match (shell::disk(ctx, &state.folder), selected_target(ctx, dialog)) {
                (Some(folder), _) => put(memory, &if typed.is_empty() { folder } else { join(&folder, typed) }),
                (None, Some((drive, _))) if state.folder == shell::THIS_PC => put(memory, &drive),
                (None, _) => u32::MAX,
            }
        }
        // -1 in a place that is no folder of the disk (filedlg2361.c,
        // group places); the Desktop place is the user's Desktop folder.
        CDM_GETFOLDERPATH => match shell::disk(ctx, &state.folder) {
            Some(folder) => put(memory, &folder),
            None => u32::MAX,
        },
        // The folder's item ID list (the shell's, as SHGetPathFromIDList
        // reads it), copied when it fits in `wparam` bytes: its size.
        CDM_GETFOLDERIDLIST => {
            let list = shell::id_list(&state.folder);
            if lparam != 0 && list.len() as u32 <= wparam {
                let _ = memory.write_bytes_at(lparam, &list);
            }
            list.len() as u32
        }
        CDM_SETCONTROLTEXT => {
            let name = crate::kernel::pe::ImportName::ByName(if state.wide { "SetDlgItemTextW" } else { "SetDlgItemTextA" }.into());
            let id = named_control(ctx, dialog, wparam);
            let whole = [u64::from(dialog), u64::from(id), lparam];
            let _ = crate::win32::x64::as_call(ctx, &whole, || {
                crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &name, &[dialog, id, lparam as u32], 0)
            });
            1
        }
        CDM_HIDECONTROL if explorer(state.flags) => {
            let control = controls::dialog_item_of(ctx, dialog, named_control(ctx, dialog, wparam));
            if control != 0 {
                user::show_window(ctx, memory, control, 0);
            }
            1
        }
        CDM_SETDEFEXT => {
            let ext = read_text_at(memory, lparam, state.wide);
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
fn put_text(memory: &mut dyn GuestMemory, wide: bool, text: &str, size: u32, va: u64) -> u32 {
    if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        if va != 0 && size > 0 {
            unicode::write_wide_at(memory, va, &units[..units.len().min(size as usize - 1)], true);
        }
        units.len() as u32 + 1
    } else {
        let bytes = unicode::string_to_cp(text);
        if va != 0 && size > 0 {
            let _ = memory.write_bytes_at(va, &[&bytes[..bytes.len().min(size as usize - 1)], b"\0"].concat());
        }
        bytes.len() as u32 + 1
    }
}

/// WM_GETMINMAXINFO of a file dialog that can be sized: its track sizes
/// (`State::track`) into the MINMAXINFO at `info` (ptMinTrackSize at 24,
/// ptMaxTrackSize at 32, in both layouts).
pub fn min_max(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, info: u64) {
    let Some((least, most)) = with_state(ctx, dialog, |s| s.track).filter(|(least, _)| *least != (0, 0)) else {
        return;
    };
    let _ = memory.write_bytes_at(info + 24, &[least.0.to_le_bytes(), least.1.to_le_bytes()].concat());
    if most != (0, 0) {
        let _ = memory.write_bytes_at(info + 32, &[most.0.to_le_bytes(), most.1.to_le_bytes()].concat());
    }
}

/// The dialog's outcome, its state let go: what was chosen, if anything.
/// An item dialog's place is kept for the next one, chosen or cancelled
/// (`filedlg_kept::Places`).
pub fn finish(ctx: &ApiContext, dialog: u32) -> Option<Choice> {
    let state = ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.remove(&dialog)?;
    bars::forget(ctx, dialog);
    view::forget(ctx, dialog);
    look::forget(ctx, dialog);
    // (An Explorer-style dialog that is no item dialog leaves its place
    // and size to the program's next sizable one, `filedlg_sized`.)
    if explorer(state.flags) && !state.item && !state.split {
        sized::closed(ctx, dialog, state.placed_by);
    }
    if let (true, Some(client)) = (state.item, &state.kept) {
        let rect = place(ctx, dialog);
        if rect.2 > 0 && rect.3 > 0 {
            let owner = filedlg_place::owner_at(ctx, state.placed_by);
            let dpi = user::frame_metrics(&ctx.shared.borrow().gui).dpi;
            filedlg_kept::keep_place(ctx, client, state.save, filedlg_kept::Place { rect, owner }, filedlg_place::item_least(false, dpi).1);
        }
    }
    state.chosen
}

/// A WM_NOTIFY to the dialog from one of its controls (its lParam
/// whole): what the bars and the folder view tell it. None for one that
/// is not the dialog's to answer.
pub fn notified(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, header: u64) -> Option<u32> {
    if header == 0 || state(ctx, dialog).is_none() {
        return None;
    }
    view::notified(ctx, memory, dialog, header)
}

/// The bar of places, the toolbar and the size grip (#2345).
#[path = "filedlg_bars.rs"]
pub mod bars;

/// Where the standard controls are, with the bar of places and
/// without it (#2359).
#[path = "filedlg_small.rs"]
mod layout;

/// The places that are no folders of the disk (#2361).
#[path = "filedlg_shell.rs"]
pub mod shell;

/// The folder view: the list view, its views' menu, a name typed in it,
/// the bars' tooltips (#2361).
#[path = "filedlg_view.rs"]
pub mod view;

/// Look in's rows (#2408).
#[path = "filedlg_look.rs"]
pub mod look;

/// The size and place a dialog leaves to the next (#2360).
#[path = "filedlg_sized.rs"]
pub mod sized;

/// A name typed in the list that is there already (#2408).
#[path = "filedlg_rename.rs"]
mod naming;

/// The folders the user's dialogs have shown (#2408).
#[path = "filedlg_seen.rs"]
mod seen;

/// The extension of the name in the item Save As dialog (#2953).
#[path = "filedlg_ext.rs"]
pub mod extension;

#[cfg(test)]
#[path = "filedlg_ext_tests.rs"]
mod ext_tests;

#[cfg(test)]
#[path = "filedlg_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "filedlg_high_tests.rs"]
mod high_tests;

#[cfg(test)]
#[path = "filedlg_item_tests.rs"]
mod item_tests;

#[cfg(test)]
#[path = "filedlg_folder_tests.rs"]
mod folder_tests;

#[cfg(test)]
#[path = "filedlg_placed_tests.rs"]
mod placed_tests;

#[cfg(test)]
#[path = "filedlg_owner_tests.rs"]
mod owner_tests;

#[cfg(test)]
#[path = "filedlg_modal_xproc_tests.rs"]
mod modal_xproc_tests;

#[cfg(test)]
#[path = "filedlg_layout_tests.rs"]
mod layout_tests;

#[cfg(test)]
#[path = "filedlg_combo_tests.rs"]
mod combo_tests;

#[cfg(test)]
#[path = "filedlg_look_tests.rs"]
mod look_tests;

#[cfg(test)]
#[path = "filedlg_listview_tests.rs"]
mod listview_tests;

#[cfg(test)]
#[path = "filedlg_toolbar_tests.rs"]
mod toolbar_tests;
