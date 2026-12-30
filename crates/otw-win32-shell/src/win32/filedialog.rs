//! The common item dialogs (`CLSID_FileOpenDialog`, `CLSID_FileSaveDialog`):
//! the COM file dialogs of Windows Vista and later, `IFileOpenDialog` and
//! `IFileSaveDialog`, with the shell items (`IShellItem`,
//! `IShellItemArray`) they take folders as and hand their results back in.
//!
//! Programs such as Notepad++ open and save files only through them. The
//! dialog itself is the classic one (`GetOpenFileNameW`,
//! `GetSaveFileNameW`): `Show` fills an `OPENFILENAMEW` from what the
//! program set (file types, name, folder, title, default extension) and
//! keeps what the user chose.
//!
//! While it is up, the program's `IFileDialogEvents` sinks hear what
//! happens in it as on Windows (#749): OnFolderChanging and
//! OnFolderChange, OnSelectionChange, OnTypeChange, OnOverwrite and
//! OnShareViolation (their answers taken), and OnFileOk when the user
//! chose, `GetResult` already the choice: an answer other than S_OK keeps
//! the dialog up for another. The dialog answers for its live state
//! meanwhile (`GetFileName`, `SetFileName`, `GetFolder`,
//! `GetCurrentSelection`, `Close`, and its window through `IOleWindow`).
//!
//! Every object is one guest interface pointer whose vtable holds
//! Rust-backed methods; its state lives on the host, keyed by that address.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{
        nt6::typeinfo::{read_ptr, wide_at, write_ptr},
        unicode, ApiContext, ApiOutcome, GuestMemory,
    },
};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_FAIL: u32 = 0x8000_4005;
const E_UNEXPECTED: u32 = 0x8000_FFFF;
const E_INVALIDARG: u32 = 0x8007_0057;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
/// HRESULT_FROM_WIN32(ERROR_CANCELLED): the user closed the dialog.
pub const CANCELLED: u32 = 0x8007_04C7;
/// HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND).
const FILE_NOT_FOUND: u32 = 0x8007_0002;
/// MK_E_NOOBJECT: a drive's root has no parent item.
const NO_OBJECT: u32 = 0x8004_01E5;

pub const CLSID_FILE_OPEN_DIALOG: [u8; 16] = [0x9C, 0x5A, 0x1C, 0xDC, 0x8A, 0xE8, 0xDE, 0x4D, 0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7];
pub const CLSID_FILE_SAVE_DIALOG: [u8; 16] = [0xF3, 0xE2, 0xB4, 0xC0, 0x21, 0xBA, 0x73, 0x47, 0x8D, 0xBA, 0x33, 0x5E, 0xC9, 0x46, 0xEB, 0x8B];
const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IMODAL_WINDOW: [u8; 16] = [0x57, 0x16, 0xDB, 0xB4, 0xD7, 0x70, 0x5E, 0x48, 0x8E, 0x3E, 0x6F, 0xCB, 0x5A, 0x5C, 0x18, 0x02];
const IID_IFILE_DIALOG: [u8; 16] = [0x36, 0x51, 0xF8, 0x42, 0x7E, 0xDB, 0x9C, 0x43, 0x85, 0xF1, 0xE4, 0x07, 0x5D, 0x13, 0x5F, 0xC8];
const IID_IFILE_OPEN_DIALOG: [u8; 16] = [0x88, 0x72, 0x7C, 0xD5, 0xAD, 0xD4, 0x68, 0x47, 0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60];
const IID_IFILE_SAVE_DIALOG: [u8; 16] = [0x23, 0xCD, 0xBC, 0x84, 0xDE, 0x5F, 0xDB, 0x4C, 0xAE, 0xA4, 0xAF, 0x64, 0xB8, 0x3D, 0x78, 0xAB];
const IID_IFILE_DIALOG_CUSTOMIZE: [u8; 16] = [0x1A, 0xD2, 0xFD, 0xE6, 0x3F, 0x16, 0x75, 0x49, 0x9C, 0x8C, 0xA6, 0x9F, 0x1B, 0xA3, 0x70, 0x34];
const IID_ISHELL_ITEM: [u8; 16] = [0x1E, 0x6D, 0x82, 0x43, 0x18, 0xE7, 0xEE, 0x42, 0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE];
const IID_ISHELL_ITEM_ARRAY: [u8; 16] = [0x6D, 0xA7, 0x3E, 0xB6, 0x85, 0x1F, 0x6F, 0x45, 0xA1, 0x9C, 0x48, 0x15, 0x9E, 0xFA, 0x85, 0x8B];
const IID_IOLE_WINDOW: [u8; 16] = [0x14, 0x01, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

// FILEOPENDIALOGOPTIONS that have the same bit in OPENFILENAME.Flags:
// overwrite prompt, no change of directory, no validation, several
// files (FOS_ALLOWMULTISELECT), path and file must exist, create prompt,
// share aware, no read-only return, no test file, show hidden.
const SHARED_OPTIONS: u32 = 0x2 | 0x8 | 0x100 | 0x200 | 0x800 | 0x1000 | 0x2000 | 0x4000 | 0x8000 | 0x1_0000 | 0x1000_0000;
const OFN_EXPLORER: u32 = 0x8_0000;
/// The item dialogs have no "Open as read-only" box.
const OFN_HIDEREADONLY: u32 = 0x4;
const FOS_ALLOWMULTISELECT: u32 = 0x200;
/// The options a new dialog has (as on Windows).
const SAVE_OPTIONS: u32 = 0x2 | 0x8 | 0x800 | 0x8000;
const OPEN_OPTIONS: u32 = 0x8 | 0x800 | 0x1000;

/// `SIGDN_FILESYSPATH`: a shell item's name that is its whole path (the
/// names of the other forms: `shellfolder::name_of_form`).
#[cfg(test)]
const SIGDN_FILESYSPATH: u32 = 0x8005_8000;

const SFGAO_FOLDER: u32 = 0x2000_0000;
const SFGAO_FILESYSTEM: u32 = 0x4000_0000;
const SFGAO_STREAM: u32 = 0x0040_0000;

/// IFileDialog's methods, in vtable order (IUnknown, IModalWindow, then
/// IFileDialog).
const DIALOG_METHODS: &[&str] = &[
    "FileDialog_QueryInterface",
    "FileDialog_AddRef",
    "FileDialog_Release",
    "FileDialog_Show",
    "FileDialog_SetFileTypes",
    "FileDialog_SetFileTypeIndex",
    "FileDialog_GetFileTypeIndex",
    "FileDialog_Advise",
    "FileDialog_Unadvise",
    "FileDialog_SetOptions",
    "FileDialog_GetOptions",
    "FileDialog_SetDefaultFolder",
    "FileDialog_SetFolder",
    "FileDialog_GetFolder",
    "FileDialog_GetCurrentSelection",
    "FileDialog_SetFileName",
    "FileDialog_GetFileName",
    "FileDialog_SetTitle",
    "FileDialog_SetOkButtonLabel",
    "FileDialog_SetFileNameLabel",
    "FileDialog_GetResult",
    "FileDialog_AddPlace",
    "FileDialog_SetDefaultExtension",
    "FileDialog_Close",
    "FileDialog_SetClientGuid",
    "FileDialog_ClearClientData",
    "FileDialog_SetFilter",
];
/// IFileOpenDialog's own methods, after IFileDialog's.
const OPEN_METHODS: &[&str] = &["FileDialog_GetResults", "FileDialog_GetSelectedItems"];
/// IFileSaveDialog's own methods, after IFileDialog's.
const SAVE_METHODS: &[&str] = &[
    "FileDialog_SetSaveAsItem",
    "FileDialog_SetProperties",
    "FileDialog_SetCollectedProperties",
    "FileDialog_GetProperties",
    "FileDialog_ApplyProperties",
];
/// IFileDialogCustomize, the dialog's second interface: the controls a
/// program adds (Notepad++'s "append extension" check box). They are kept,
/// not shown; their states read back as set.
const CUSTOMIZE_METHODS: &[&str] = &[
    "FileDialogCustomize_QueryInterface",
    "FileDialogCustomize_AddRef",
    "FileDialogCustomize_Release",
    "FileDialogCustomize_EnableOpenDropDown",
    "FileDialogCustomize_AddMenu",
    "FileDialogCustomize_AddPushButton",
    "FileDialogCustomize_AddComboBox",
    "FileDialogCustomize_AddRadioButtonList",
    "FileDialogCustomize_AddCheckButton",
    "FileDialogCustomize_AddEditBox",
    "FileDialogCustomize_AddSeparator",
    "FileDialogCustomize_AddText",
    "FileDialogCustomize_SetControlLabel",
    "FileDialogCustomize_GetControlState",
    "FileDialogCustomize_SetControlState",
    "FileDialogCustomize_GetEditBoxText",
    "FileDialogCustomize_SetEditBoxText",
    "FileDialogCustomize_GetCheckButtonState",
    "FileDialogCustomize_SetCheckButtonState",
    "FileDialogCustomize_AddControlItem",
    "FileDialogCustomize_RemoveControlItem",
    "FileDialogCustomize_RemoveAllControlItems",
    "FileDialogCustomize_GetControlItemState",
    "FileDialogCustomize_SetControlItemState",
    "FileDialogCustomize_GetSelectedControlItem",
    "FileDialogCustomize_SetSelectedControlItem",
    "FileDialogCustomize_StartVisualGroup",
    "FileDialogCustomize_EndVisualGroup",
    "FileDialogCustomize_MakeProminent",
    "FileDialogCustomize_SetControlItemText",
];
/// IOleWindow, the dialog's third interface: its window while it is up.
const WINDOW_METHODS: &[&str] = &[
    "FileDialogWindow_QueryInterface",
    "FileDialogWindow_AddRef",
    "FileDialogWindow_Release",
    "FileDialogWindow_GetWindow",
    "FileDialogWindow_ContextSensitiveHelp",
];
const ITEM_METHODS: &[&str] = &[
    "ShellItem_QueryInterface",
    "ShellItem_AddRef",
    "ShellItem_Release",
    "ShellItem_BindToHandler",
    "ShellItem_GetParent",
    "ShellItem_GetDisplayName",
    "ShellItem_GetAttributes",
    "ShellItem_Compare",
];
const ARRAY_METHODS: &[&str] = &[
    "ShellItemArray_QueryInterface",
    "ShellItemArray_AddRef",
    "ShellItemArray_Release",
    "ShellItemArray_BindToHandler",
    "ShellItemArray_GetPropertyStore",
    "ShellItemArray_GetPropertyDescriptionList",
    "ShellItemArray_GetAttributes",
    "ShellItemArray_GetCount",
    "ShellItemArray_GetItemAt",
    "ShellItemArray_EnumItems",
];

/// Every method, for the guest-callable entry points.
pub fn methods() -> impl Iterator<Item = &'static &'static str> {
    DIALOG_METHODS
        .iter()
        .chain(OPEN_METHODS)
        .chain(SAVE_METHODS)
        .chain(CUSTOMIZE_METHODS)
        .chain(WINDOW_METHODS)
        .chain(ITEM_METHODS)
        .chain(ARRAY_METHODS)
}

pub fn arg_count(name: &str) -> Option<usize> {
    if !methods().any(|m| *m == name) {
        return None;
    }
    let (interface, method) = name.split_once('_')?;
    if interface == "FileDialogCustomize" {
        return Some(match method {
            "AddRef" | "Release" | "EndVisualGroup" => 1,
            "EnableOpenDropDown" | "AddComboBox" | "AddRadioButtonList" | "AddSeparator" | "RemoveAllControlItems"
            | "MakeProminent" => 2,
            "AddCheckButton" | "AddControlItem" | "GetControlItemState" | "SetControlItemState" | "SetControlItemText" => 4,
            _ => 3,
        });
    }
    Some(match (interface, method) {
        (_, "AddRef" | "Release" | "ClearClientData") => 1,
        (_, "QueryInterface" | "AddPlace" | "SetFileTypes" | "Advise" | "GetDisplayName" | "GetItemAt")
        | ("ShellItem", "GetAttributes")
        | ("FileDialog", "SetCollectedProperties") => 3,
        ("ShellItem", "Compare") => 4,
        ("ShellItemArray", "GetPropertyStore" | "GetPropertyDescriptionList" | "GetAttributes") => 4,
        (_, "BindToHandler" | "ApplyProperties") => 5,
        _ => 2,
    })
}

/// A dialog's settings and, after `Show`, what the user chose.
#[derive(Clone, Debug, Default)]
pub struct Dialog {
    save: bool,
    /// (description, patterns) pairs from `SetFileTypes`.
    types: Vec<(String, String)>,
    /// 1-based, as `SetFileTypeIndex` takes it.
    type_index: u32,
    options: u32,
    file_name: String,
    folder: Option<String>,
    default_folder: Option<String>,
    title: String,
    default_extension: String,
    result: Option<String>,
    /// Every file chosen (several with FOS_ALLOWMULTISELECT): GetResults.
    results: Vec<String>,
    /// Custom controls' states by control ID: check buttons (0 or 1),
    /// selected items, control states.
    checks: Vec<(u32, u32)>,
    selections: Vec<(u32, u32)>,
    states: Vec<(u32, u32)>,
    /// The program's IFileDialogEvents sinks (`Advise`): (cookie, sink),
    /// the sink whole (a 64-bit program's may be above 4 GiB, #1666).
    events: Vec<(u32, u64)>,
    /// The classic dialog's window while `Show` has it up (0: none).
    hwnd: u32,
    /// `Close`'s HRESULT, for `Show` to return.
    closed: Option<u32>,
    /// The GUID given to `SetClientGuid`: what the dialog keeps (the
    /// folder a file was last chosen in) it keeps under it, not under
    /// the program's name.
    client: Option<[u8; 16]>,
}

/// IFileDialogEvents' methods after IUnknown's three: OnFileOk,
/// OnFolderChanging, OnFolderChange, OnSelectionChange,
/// OnShareViolation, OnTypeChange, OnOverwrite.
const ON_FILE_OK: u32 = 3;
const ON_FOLDER_CHANGING: u32 = 4;
const ON_FOLDER_CHANGE: u32 = 5;
const ON_SELECTION_CHANGE: u32 = 6;
const ON_SHARE_VIOLATION: u32 = 7;
const ON_TYPE_CHANGE: u32 = 8;
const ON_OVERWRITE: u32 = 9;

/// The calls of method `slot` of each sink: (function, sink), the sink,
/// its vtable and the method whole.
fn sink_calls(memory: &mut dyn GuestMemory, events: &[(u32, u64)], slot: u32) -> Vec<(u64, u64)> {
    use crate::win32::nt6::typeinfo::read_ptr;
    let ptr = u64::from(memory.ptr_size());
    events
        .iter()
        .filter_map(|&(_, sink)| {
            let vtable = read_ptr(memory, sink);
            let function = if vtable == 0 { 0 } else { read_ptr(memory, vtable + u64::from(slot) * ptr) };
            (function != 0).then_some((function, sink))
        })
        .collect()
}

/// Call method `slot` of each sink with (sink, dialog, `more`...), as
/// Wine's itemdlg.c does: in turn until one fails (E_NOTIMPL aside);
/// the last answer, E_NOTIMPL as S_OK.
fn call_sinks(memory: &mut dyn GuestMemory, events: &[(u32, u64)], slot: u32, dialog: u32, more: &[u32]) -> u32 {
    let mut answer = S_OK;
    for (function, sink) in sink_calls(memory, events, slot) {
        let args: Vec<u64> = [sink, u64::from(dialog)].into_iter().chain(more.iter().map(|&value| u64::from(value))).collect();
        answer = memory.call_guest_at(function, &args).map_or(S_OK, |value| value as u32);
        if answer & 0x8000_0000 != 0 && answer != E_NOTIMPL {
            break;
        }
    }
    if answer == E_NOTIMPL {
        S_OK
    } else {
        answer
    }
}

/// What the classic dialog tells the item dialog `object` while it is up
/// (`filedlg::Event`): its sinks told, their answers as the classic
/// dialog takes them.
fn item_event(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, hwnd: u32, event: &crate::win32::filedlg::Event<'_>) -> u32 {
    use crate::win32::filedlg::Event;
    let mut events = Vec::new();
    with_dialog(ctx, object, |d| {
        d.hwnd = hwnd;
        events = d.events.clone();
    });
    let failed = |answer: u32| answer & 0x8000_0000 != 0;
    match *event {
        Event::FolderChanging(folder) => {
            let item = create_item(ctx, memory, folder);
            let answer = call_sinks(memory, &events, ON_FOLDER_CHANGING, object, &[item]);
            release(ctx, item);
            u32::from(failed(answer))
        }
        Event::FolderChange => {
            call_sinks(memory, &events, ON_FOLDER_CHANGE, object, &[]);
            0
        }
        Event::SelectionChange => {
            call_sinks(memory, &events, ON_SELECTION_CHANGE, object, &[]);
            0
        }
        Event::TypeChange => {
            if let Some(index) = crate::win32::filedlg::type_index(ctx, hwnd).filter(|&i| i != 0) {
                with_dialog(ctx, object, |d| d.type_index = index);
            }
            call_sinks(memory, &events, ON_TYPE_CHANGE, object, &[]);
            0
        }
        Event::FileOk(choice) => {
            // The program takes the result here (Qt reads GetResult in
            // OnFileOk only).
            let path = choice.paths.first().cloned().unwrap_or_default();
            with_dialog(ctx, object, |d| {
                d.file_name = file_part(&path).to_owned();
                d.result = Some(path.clone());
                d.results = choice.paths.clone();
                if let Some(index) = choice.filter_index.filter(|&i| i != 0) {
                    d.type_index = index;
                }
            });
            let answer = call_sinks(memory, &events, ON_FILE_OK, object, &[]);
            if answer != S_OK {
                with_dialog(ctx, object, |d| {
                    d.result = None;
                    d.results.clear();
                });
            }
            u32::from(answer != S_OK)
        }
        Event::Overwrite(path) | Event::ShareViolation(path) => {
            // (FDE_OVERWRITE_RESPONSE / FDE_SHAREVIOLATION_RESPONSE: 0
            // default, 1 accept, 2 refuse; a failure refuses.)
            let slot = if matches!(event, Event::Overwrite(_)) { ON_OVERWRITE } else { ON_SHARE_VIOLATION };
            let item = create_item(ctx, memory, path);
            let response = ctx.shared.borrow_mut().heap.alloc(4).unwrap_or(0);
            let _ = memory.write_u32(response, 0);
            let answer = call_sinks(memory, &events, slot, object, &[item, response]);
            let chosen = memory.read_u32(response).unwrap_or(0);
            ctx.shared.borrow_mut().heap.free(response);
            release(ctx, item);
            if failed(answer) {
                2
            } else {
                chosen.min(2)
            }
        }
    }
}

/// Change the dialog `object`'s state.
fn with_dialog(ctx: &ApiContext, object: u32, change: impl FnOnce(&mut Dialog)) {
    if let Some(Object::Dialog(dialog, _)) = ctx.shared.borrow_mut().ext.get_mut::<Objects>().get_mut(&object) {
        change(dialog);
    }
}

/// Let go of one reference to `object` (gone at none).
fn release(ctx: &ApiContext, object: u32) {
    let left = ctx.shared.borrow_mut().ext.get_mut::<Objects>().get_mut(&object).map(|o| {
        let refs = o.refs();
        *refs = refs.saturating_sub(1);
        *refs
    });
    if left == Some(0) {
        destroy(ctx, object);
    }
}

/// The value kept for control `id`, if any.
fn kept(list: &[(u32, u32)], id: u32) -> Option<u32> {
    list.iter().find(|(i, _)| *i == id).map(|(_, v)| *v)
}

fn keep(list: &mut Vec<(u32, u32)>, id: u32, value: u32) {
    match list.iter_mut().find(|(i, _)| *i == id) {
        Some(entry) => entry.1 = value,
        None => list.push((id, value)),
    }
}

/// The common item dialogs and their shell items, by guest address: the
/// process's (`SharedState::ext`).
pub type Objects = std::collections::HashMap<u32, Object>;

/// The objects, by guest address.
#[derive(Clone, Debug)]
pub enum Object {
    Dialog(Dialog, u32),
    /// A shell item: a file-system path.
    Item(String, u32),
    Items(Vec<String>, u32),
}

impl Object {
    fn refs(&mut self) -> &mut u32 {
        match self {
            Object::Dialog(_, refs) | Object::Item(_, refs) | Object::Items(_, refs) => refs,
        }
    }
}

/// A new object with one reference and a vtable of `names` (and, for a
/// dialog, IFileDialogCustomize's and IOleWindow's after it).
fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, names: &[&str], object: Object) -> Option<u32> {
    let size = memory.ptr_size();
    let dialog = matches!(object, Object::Dialog(..));
    let address = ctx.shared.borrow_mut().heap.alloc(if dialog { 3 * size } else { size })?;
    crate::win32::set_vtable(ctx, memory, address, names);
    if dialog {
        crate::win32::set_vtable(ctx, memory, address + size, CUSTOMIZE_METHODS);
        crate::win32::set_vtable(ctx, memory, address + 2 * size, WINDOW_METHODS);
    }
    ctx.shared.borrow_mut().ext.get_mut::<Objects>().insert(address, object);
    Some(address)
}

/// `CoCreateInstance` of one of the dialogs.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, save: bool, iid: &[u8], out: u32) -> u32 {
    let _ = memory.write_ptr(out, 0);
    let names: Vec<&str> = DIALOG_METHODS.iter().chain(if save { SAVE_METHODS } else { OPEN_METHODS }).copied().collect();
    let dialog = Dialog {
        save,
        type_index: 1,
        options: if save { SAVE_OPTIONS } else { OPEN_OPTIONS },
        ..Dialog::default()
    };
    let Some(object) = new_object(ctx, memory, &names, Object::Dialog(dialog, 0)) else {
        return E_OUTOFMEMORY;
    };
    let result = query_interface(ctx, memory, object, iid, out.into());
    if result != S_OK {
        destroy(ctx, object);
    }
    result
}

/// A shell item for `path` (`SHCreateItemFromParsingName`, results).
pub fn create_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str) -> u32 {
    new_object(ctx, memory, ITEM_METHODS, Object::Item(path.to_owned(), 1)).unwrap_or(0)
}

/// An array of the items of `paths`, by its interface `iid`.
pub fn create_array(ctx: &ApiContext, memory: &mut dyn GuestMemory, paths: Vec<String>, iid: &[u8], out: u64) -> u32 {
    let Some(array) = new_object(ctx, memory, ARRAY_METHODS, Object::Items(paths, 0)) else {
        write_ptr(memory, out, 0);
        return E_OUTOFMEMORY;
    };
    let result = query_interface(ctx, memory, array, iid, out);
    if result != S_OK {
        destroy(ctx, array);
    }
    result
}

/// `SHCreateItemFromParsingName(path, bind context, iid, out)`: an item for
/// an existing file or folder.
pub fn item_from_parsing_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, iid: &[u8], out: u64) -> u32 {
    write_ptr(memory, out, 0);
    if iid != IID_ISHELL_ITEM && iid != IID_IUNKNOWN {
        return E_NOINTERFACE;
    }
    let path = path.trim_end_matches('\\');
    let path = if path.len() == 2 && path.ends_with(':') { format!("{path}\\") } else { path.to_owned() };
    if path.is_empty() || !crate::win32::crt::host_path_in(ctx, path.as_bytes()).is_some_and(|p| p.exists()) {
        return FILE_NOT_FOUND;
    }
    let item = create_item(ctx, memory, &path);
    if item == 0 {
        return E_OUTOFMEMORY;
    }
    write_ptr(memory, out, u64::from(item));
    S_OK
}

fn destroy(ctx: &ApiContext, object: u32) {
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<Objects>().remove(&object);
    shared.heap.free(object);
}

fn query_interface(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, iid: &[u8], out: u64) -> u32 {
    let is_dialog = matches!(ctx.shared.borrow().ext.get::<Objects>().get(&object), Some(Object::Dialog(..)));
    let customize = iid == IID_IFILE_DIALOG_CUSTOMIZE && is_dialog;
    let window = iid == IID_IOLE_WINDOW && is_dialog;
    let supported = customize || window || match ctx.shared.borrow().ext.get::<Objects>().get(&object) {
        Some(Object::Dialog(dialog, _)) => {
            iid == IID_IUNKNOWN
                || iid == IID_IMODAL_WINDOW
                || iid == IID_IFILE_DIALOG
                || (dialog.save && iid == IID_IFILE_SAVE_DIALOG)
                || (!dialog.save && iid == IID_IFILE_OPEN_DIALOG)
        }
        Some(Object::Item(..)) => iid == IID_IUNKNOWN || iid == IID_ISHELL_ITEM,
        Some(Object::Items(..)) => iid == IID_IUNKNOWN || iid == IID_ISHELL_ITEM_ARRAY,
        None => false,
    };
    if !supported {
        write_ptr(memory, out, 0);
        return E_NOINTERFACE;
    }
    if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<Objects>().get_mut(&object) {
        *entry.refs() += 1;
    }
    let interface = if customize {
        object + memory.ptr_size()
    } else if window {
        object + 2 * memory.ptr_size()
    } else {
        object
    };
    write_ptr(memory, out, u64::from(interface));
    S_OK
}

fn read_string(memory: &mut dyn GuestMemory, va: u32) -> String {
    if va == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&unicode::read_wstr(memory, va))
}

/// The program's string at its whole address.
fn read_string_at(memory: &mut dyn GuestMemory, va: u64) -> String {
    match u32::try_from(va) {
        Ok(low) => read_string(memory, low),
        Err(_) => wide_at(memory, va),
    }
}

/// A DWORD at the program's whole address.
fn put32(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    let _ = memory.write_bytes_at(at, &value.to_le_bytes());
}

/// A `CoTaskMemAlloc`ed copy of `text`, as the caller frees it.
fn task_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let block = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 2).unwrap_or(0);
    if block != 0 {
        unicode::write_wide(memory, block, &units, true);
    }
    block
}

/// A guest string the caller frees with [`free_all`].
fn temp_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Vec<u32>, text: &str) -> u32 {
    let block = task_string(ctx, memory, text);
    temps.push(block);
    block
}

fn free_all(ctx: &ApiContext, temps: &[u32]) {
    let shared = ctx.shared.borrow_mut();
    for &block in temps.iter().filter(|&&b| b != 0) {
        shared.heap.free(block);
    }
}

/// The path of a shell item the program passes in, if it is one of these.
pub fn item_path(ctx: &ApiContext, item: u32) -> Option<String> {
    match ctx.shared.borrow().ext.get::<Objects>().get(&item) {
        Some(Object::Item(path, _)) => Some(path.clone()),
        _ => None,
    }
}

/// A file's or folder's SFGAO_* attributes, as far as OTW tells them.
fn item_attributes(ctx: &ApiContext, path: &str) -> u32 {
    let folder = crate::win32::crt::host_path_in(ctx, path.as_bytes()).is_some_and(|p| p.is_dir());
    SFGAO_FILESYSTEM | if folder { SFGAO_FOLDER } else { SFGAO_STREAM }
}

/// The last component of a path.
fn file_part(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// The folder holding `path`, or None for a drive's root.
fn parent_of(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('\\');
    let cut = trimmed.rfind('\\')?;
    let parent = &trimmed[..cut];
    Some(if parent.len() == 2 && parent.ends_with(':') { format!("{parent}\\") } else { parent.to_owned() })
}

/// The `lpstrFilter` block for the file types: description and patterns,
/// each NUL-terminated, then an empty string.
pub fn filter_block(types: &[(String, String)]) -> Vec<u16> {
    let mut units = Vec::new();
    for (name, patterns) in types {
        units.extend(name.encode_utf16());
        units.push(0);
        units.extend(patterns.encode_utf16());
        units.push(0);
    }
    units.push(0);
    units
}

/// The `OPENFILENAME.Flags` for dialog options.
pub fn ofn_flags(options: u32) -> u32 {
    (options & SHARED_OPTIONS) | OFN_EXPLORER | OFN_HIDEREADONLY
}

/// The paths lpstrFile holds after the dialog: one path; or, several
/// files chosen, the folder then the names, each NUL-terminated, then an
/// empty string.
pub fn chosen_paths(units: &[u16]) -> Vec<String> {
    let strings: Vec<String> = units.split(|&u| u == 0).take_while(|s| !s.is_empty()).map(String::from_utf16_lossy).collect();
    match strings.as_slice() {
        [] => Vec::new(),
        [one] => vec![one.clone()],
        [folder, names @ ..] => names
            .iter()
            .map(|name| if folder.ends_with('\\') { format!("{folder}{name}") } else { format!("{folder}\\{name}") })
            .collect(),
    }
}

/// `IModalWindow::Show`: run the classic dialog and keep the result.
fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, owner: u32) -> u32 {
    let Some(Object::Dialog(dialog, _)) = ctx.shared.borrow().ext.get::<Objects>().get(&object).cloned() else {
        return E_UNEXPECTED;
    };
    // An owner window that is gone: nothing comes up (#2472).
    if crate::win32::filedlg_place::owner_gone(ctx, owner) {
        return E_INVALIDARG;
    }
    let layout = crate::win32::x64::OPENFILENAME;
    let size = layout.size(memory.ptr_size() == 8);
    let mut temps = Vec::new();
    let Some(ofn) = ctx.shared.borrow_mut().heap.alloc(size) else {
        return E_OUTOFMEMORY;
    };
    temps.push(ofn);
    let _ = memory.write_bytes(ofn, &vec![0; size as usize]);
    // Room for many names when several may be chosen.
    let multi = dialog.options & FOS_ALLOWMULTISELECT != 0;
    let file_chars: u32 = if multi { 32_768 } else { 1024 };
    let file = ctx.shared.borrow_mut().heap.alloc(file_chars * 2).unwrap_or(0);
    temps.push(file);
    let initial: Vec<u16> = dialog.file_name.encode_utf16().take(file_chars as usize - 1).collect();
    unicode::write_wide(memory, file, &initial, true);
    let view = crate::win32::x64::View::new(memory, &layout, ofn);
    view.set(memory, 0, size);
    view.set(memory, 1, owner);
    if !dialog.types.is_empty() {
        let units = filter_block(&dialog.types);
        let filter = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2).unwrap_or(0);
        temps.push(filter);
        unicode::write_wide(memory, filter, &units, false);
        view.set(memory, 3, filter);
        view.set(memory, 6, dialog.type_index.max(1));
    }
    view.set(memory, 7, file);
    view.set(memory, 8, file_chars);
    if !dialog.title.is_empty() {
        let va = temp_string(ctx, memory, &mut temps, &dialog.title);
        view.set(memory, 12, va);
    }
    view.set(memory, 13, ofn_flags(dialog.options));
    if !dialog.default_extension.is_empty() {
        let va = temp_string(ctx, memory, &mut temps, &dialog.default_extension);
        view.set(memory, 16, va);
    }
    let name = ImportName::ByName(if dialog.save { "GetSaveFileNameW" } else { "GetOpenFileNameW" }.into());
    // The sinks hear the dialog while it is up. Where it opens (#2314):
    // in the folder given to SetFolder, else where a file was last
    // chosen (by the program, or under its client GUID), else in the
    // one given to SetDefaultFolder, else in Documents.
    let ask = crate::win32::filedlg::ItemAsk { client: dialog.client, folder: dialog.folder.clone(), default_folder: dialog.default_folder.clone() };
    crate::win32::filedlg::listen_as(ctx, ofn, item_event, object, ask);
    with_dialog(ctx, object, |d| d.closed = None);
    let chosen = crate::win32::dispatch_with_memory(ctx, memory, "COMDLG32.dll", &name, &[ofn], 0).map(|o| o.value).unwrap_or(0);
    crate::win32::filedlg::unlisten(ctx, ofn);
    let mut closed = None;
    with_dialog(ctx, object, |d| {
        d.hwnd = 0;
        closed = d.closed.take();
    });
    let result = if chosen != 0 {
        let units: Vec<u16> = memory
            .read_bytes(file, file_chars as usize * 2)
            .unwrap_or_default()
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        // (Without several, only the one path: the buffer's rest is old.)
        let paths = if multi { chosen_paths(&units) } else { vec![read_string(memory, file)] };
        let path = paths.first().cloned().unwrap_or_default();
        let type_index = view.get32(memory, 6);
        if let Some(Object::Dialog(dialog, _)) = ctx.shared.borrow_mut().ext.get_mut::<Objects>().get_mut(&object) {
            dialog.file_name = file_part(&path).to_owned();
            dialog.result = Some(path);
            dialog.results = paths;
            if type_index != 0 {
                dialog.type_index = type_index;
            }
        }
        S_OK
    } else {
        CANCELLED
    };
    free_all(ctx, &temps);
    // Closed by the program (IFileDialog::Close): its HRESULT.
    closed.filter(|_| result != S_OK).unwrap_or(result)
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    // The program's pointers whole: its out pointers, strings, IIDs and
    // sinks may be above 4 GiB in a 64-bit process (#1666, #1667).
    let w = crate::win32::x64::whole_args(ctx, &args[..count]);
    let (interface, method) = name.split_once('_')?;
    let object = match interface {
        "FileDialogCustomize" => args[0].wrapping_sub(memory.ptr_size()),
        "FileDialogWindow" => args[0].wrapping_sub(2 * memory.ptr_size()),
        _ => args[0],
    };
    let Some(state) = ctx.shared.borrow().ext.get::<Objects>().get(&object).cloned() else {
        return ok(E_FAIL);
    };
    let ptr_size = memory.ptr_size();
    match method {
        "QueryInterface" => {
            let iid = memory.read_bytes_at(w[1], 16).unwrap_or_default();
            return ok(query_interface(ctx, memory, object, &iid, w[2]));
        }
        "AddRef" | "Release" => {
            let mut shared = ctx.shared.borrow_mut();
            let entry = shared.ext.get_mut::<Objects>().get_mut(&object).expect("checked above");
            let refs = entry.refs();
            *refs = if method == "AddRef" { *refs + 1 } else { refs.saturating_sub(1) };
            let left = *refs;
            drop(shared);
            if left == 0 {
                destroy(ctx, object);
            }
            return ok(left);
        }
        _ => {}
    }
    let edit = |change: &dyn Fn(&mut Dialog)| {
        if let Some(Object::Dialog(dialog, _)) = ctx.shared.borrow_mut().ext.get_mut::<Objects>().get_mut(&object) {
            change(dialog);
        }
    };
    if interface == "FileDialogWindow" {
        let Object::Dialog(dialog, _) = state else {
            return ok(E_FAIL);
        };
        return match method {
            "GetWindow" => {
                write_ptr(memory, w[1], u64::from(dialog.hwnd));
                ok(if dialog.hwnd != 0 { S_OK } else { E_FAIL })
            }
            _ => ok(S_OK),
        };
    }
    if interface == "FileDialogCustomize" {
        let Object::Dialog(dialog, _) = state else {
            return ok(E_FAIL);
        };
        return match method {
            "GetCheckButtonState" | "GetControlState" | "GetSelectedControlItem" => {
                let value = match method {
                    "GetCheckButtonState" => kept(&dialog.checks, args[1]).unwrap_or(0),
                    "GetControlState" => kept(&dialog.states, args[1]).unwrap_or(3), // enabled, visible
                    _ => match kept(&dialog.selections, args[1]) {
                        Some(item) => item,
                        None => return ok(E_FAIL),
                    },
                };
                put32(memory, w[2], value);
                ok(S_OK)
            }
            "AddCheckButton" | "SetCheckButtonState" | "SetControlState" | "SetSelectedControlItem" => {
                let (id, value) = (args[1], if method == "AddCheckButton" { args[3] } else { args[2] });
                edit(&|d| match method {
                    "AddCheckButton" | "SetCheckButtonState" => keep(&mut d.checks, id, u32::from(value != 0)),
                    "SetControlState" => keep(&mut d.states, id, value),
                    _ => keep(&mut d.selections, id, value),
                });
                ok(S_OK)
            }
            "GetEditBoxText" => {
                let block = task_string(ctx, memory, "");
                write_ptr(memory, w[2], u64::from(block));
                ok(S_OK)
            }
            "GetControlItemState" => {
                put32(memory, w[3], 3);
                ok(S_OK)
            }
            _ => ok(S_OK),
        };
    }
    match state {
        Object::Dialog(dialog, _) => match method {
            "Show" => ok(show(ctx, memory, object, args[1])),
            "SetFileTypes" => {
                // (count, COMDLG_FILTERSPEC array: name, patterns)
                let types: Vec<(String, String)> = (0..args[1].min(256))
                    .map(|i| {
                        let spec = w[2] + u64::from(i * 2 * ptr_size);
                        let name = read_ptr(memory, spec);
                        let patterns = read_ptr(memory, spec + u64::from(ptr_size));
                        (read_string_at(memory, name), read_string_at(memory, patterns))
                    })
                    .collect();
                edit(&|d| d.types = types.clone());
                ok(S_OK)
            }
            "SetFileTypeIndex" => {
                let index = args[1].max(1);
                edit(&|d| d.type_index = index);
                ok(S_OK)
            }
            "GetFileTypeIndex" => {
                let live = (dialog.hwnd != 0).then(|| crate::win32::filedlg::type_index(ctx, dialog.hwnd)).flatten().filter(|&i| i != 0);
                put32(memory, w[1], live.unwrap_or(dialog.type_index));
                ok(S_OK)
            }
            "Advise" => {
                let cookie = dialog.events.iter().map(|&(c, _)| c).max().unwrap_or(0) + 1;
                let sink = w[1];
                edit(&|d| d.events.push((cookie, sink)));
                put32(memory, w[2], cookie);
                ok(S_OK)
            }
            "Unadvise" => {
                let cookie = args[1];
                edit(&|d| d.events.retain(|&(c, _)| c != cookie));
                ok(S_OK)
            }
            "SetOptions" => {
                let options = args[1];
                edit(&|d| d.options = options);
                ok(S_OK)
            }
            "GetOptions" => {
                put32(memory, w[1], dialog.options);
                ok(S_OK)
            }
            "SetFolder" | "SetDefaultFolder" => {
                let path = item_path(ctx, args[1]);
                if method == "SetFolder" {
                    edit(&|d| d.folder = path.clone());
                } else {
                    edit(&|d| d.default_folder = path.clone());
                }
                ok(S_OK)
            }
            "GetFolder" => {
                let live = (dialog.hwnd != 0).then(|| crate::win32::filedlg::folder(ctx, dialog.hwnd)).flatten();
                let folder = live
                    .or_else(|| dialog.result.as_deref().and_then(parent_of))
                    .or(dialog.folder.clone())
                    .or(dialog.default_folder.clone());
                match folder {
                    Some(folder) => {
                        let item = create_item(ctx, memory, &folder);
                        write_ptr(memory, w[1], u64::from(item));
                        ok(S_OK)
                    }
                    None => {
                        write_ptr(memory, w[1], 0);
                        ok(E_FAIL)
                    }
                }
            }
            // While the dialog is up, what File name holds in its folder.
            "GetCurrentSelection" if dialog.hwnd != 0 => {
                let name = crate::win32::filedlg::file_name(ctx, dialog.hwnd);
                let name = name.trim().trim_matches('"');
                match crate::win32::filedlg::folder(ctx, dialog.hwnd).filter(|_| !name.is_empty()) {
                    Some(folder) => {
                        let item = create_item(ctx, memory, &crate::win32::filedlg::join(&folder, name));
                        write_ptr(memory, w[1], u64::from(item));
                        ok(S_OK)
                    }
                    None => {
                        write_ptr(memory, w[1], 0);
                        ok(E_FAIL)
                    }
                }
            }
            "GetResult" | "GetCurrentSelection" => match dialog.result {
                Some(path) => {
                    let item = create_item(ctx, memory, &path);
                    write_ptr(memory, w[1], u64::from(item));
                    ok(S_OK)
                }
                None => {
                    write_ptr(memory, w[1], 0);
                    ok(if method == "GetResult" { E_UNEXPECTED } else { E_FAIL })
                }
            },
            "GetResults" | "GetSelectedItems" => match dialog.result {
                Some(path) => {
                    let paths = if dialog.results.is_empty() { vec![path] } else { dialog.results.clone() };
                    let array = new_object(ctx, memory, ARRAY_METHODS, Object::Items(paths, 1)).unwrap_or(0);
                    write_ptr(memory, w[1], u64::from(array));
                    ok(S_OK)
                }
                None => {
                    write_ptr(memory, w[1], 0);
                    ok(E_UNEXPECTED)
                }
            },
            "SetFileName" | "SetTitle" | "SetDefaultExtension" => {
                let text = read_string_at(memory, w[1]);
                if method == "SetFileName" && dialog.hwnd != 0 {
                    crate::win32::filedlg::name_file(ctx, memory, dialog.hwnd, &text);
                }
                if method == "SetDefaultExtension" && dialog.hwnd != 0 {
                    crate::win32::filedlg::extension::set_default(ctx, dialog.hwnd, &text);
                }
                match method {
                    "SetFileName" => edit(&|d| d.file_name = text.clone()),
                    "SetTitle" => edit(&|d| d.title = text.clone()),
                    _ => edit(&|d| d.default_extension = text.trim_start_matches('.').to_owned()),
                }
                ok(S_OK)
            }
            "GetFileName" => {
                let live = (dialog.hwnd != 0).then(|| crate::win32::filedlg::file_name(ctx, dialog.hwnd));
                let block = task_string(ctx, memory, live.as_deref().unwrap_or(&dialog.file_name));
                write_ptr(memory, w[1], u64::from(block));
                ok(S_OK)
            }
            // Close while it is up: the dialog ends, Show returning `hr`.
            "Close" => {
                if dialog.hwnd != 0 {
                    let hr = args[1];
                    edit(&|d| d.closed = Some(hr));
                    crate::win32::controls::end_dialog_with(ctx, dialog.hwnd, 2);
                }
                ok(S_OK)
            }
            "SetClientGuid" => {
                let guid: Option<[u8; 16]> = memory.read_bytes_at(w[1], 16).and_then(|bytes| bytes.try_into().ok());
                match guid {
                    Some(guid) => {
                        edit(&|d| d.client = Some(guid));
                        ok(S_OK)
                    }
                    None => ok(E_INVALIDARG),
                }
            }
            // What the dialogs of its client GUID kept is gone (without
            // one, nothing is). Windows answers E_FAIL either way
            // (filedlg2314.c, rounds f19, k11 and again-3).
            "ClearClientData" => {
                if let Some(guid) = dialog.client {
                    crate::win32::filedlg_kept::clear(ctx, &crate::win32::filedlg_kept::Client::Guid(guid));
                }
                ok(E_FAIL)
            }
            "SetOkButtonLabel" | "SetFileNameLabel" | "AddPlace" | "SetFilter" | "SetSaveAsItem" | "SetProperties" | "SetCollectedProperties"
            | "ApplyProperties" => ok(S_OK),
            "GetProperties" => {
                write_ptr(memory, w[1], 0);
                ok(E_NOTIMPL)
            }
            _ => None,
        },
        Object::Item(path, _) => match method {
            "GetDisplayName" => {
                // (Each form as the shell names it: the path for parsing,
                // the name in its folder whole for parsing in it, any other
                // without the extension Windows hides, #2067.)
                let is_dir = crate::win32::crt::host_path_in(ctx, path.as_bytes()).is_some_and(|p| p.is_dir());
                let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
                let text = crate::win32::shellfolder::name_of_form(&path, args[1], is_dir, &hkcu);
                let block = task_string(ctx, memory, &text);
                write_ptr(memory, w[2], u64::from(block));
                ok(S_OK)
            }
            "GetParent" => match parent_of(&path) {
                Some(parent) => {
                    let item = create_item(ctx, memory, &parent);
                    write_ptr(memory, w[1], u64::from(item));
                    ok(S_OK)
                }
                None => {
                    write_ptr(memory, w[1], 0);
                    ok(NO_OBJECT)
                }
            },
            "GetAttributes" => {
                let wanted = item_attributes(ctx, &path) & args[1];
                put32(memory, w[2], wanted);
                ok(if wanted == args[1] { S_OK } else { S_FALSE })
            }
            "Compare" => {
                let same = item_path(ctx, args[1]).is_some_and(|other| other.eq_ignore_ascii_case(&path));
                put32(memory, w[3], u32::from(!same));
                ok(if same { S_OK } else { S_FALSE })
            }
            "BindToHandler" => {
                write_ptr(memory, w[4], 0);
                ok(E_NOTIMPL)
            }
            _ => None,
        },
        Object::Items(paths, _) => match method {
            "GetCount" => {
                put32(memory, w[1], paths.len() as u32);
                ok(S_OK)
            }
            "GetItemAt" => match paths.get(args[1] as usize) {
                Some(path) => {
                    let item = create_item(ctx, memory, path);
                    write_ptr(memory, w[2], u64::from(item));
                    ok(S_OK)
                }
                // (Measured, `lo2712.c`.)
                None => {
                    write_ptr(memory, w[2], 0);
                    ok(E_FAIL)
                }
            },
            "BindToHandler" | "GetPropertyStore" | "GetPropertyDescriptionList" | "EnumItems" => {
                write_ptr(memory, w[count - 1], 0);
                ok(E_NOTIMPL)
            }
            // (how, mask, &attributes): those every item has, or with
            // SIATTRIBFLAGS_OR (2) those any has.
            "GetAttributes" => {
                let of = paths.iter().map(|path| item_attributes(ctx, path));
                let all = if args[1] == 2 { of.reduce(|a, b| a | b) } else { of.reduce(|a, b| a & b) };
                let wanted = all.unwrap_or(0) & args[2];
                put32(memory, w[3], wanted);
                ok(if wanted == args[2] { S_OK } else { S_FALSE })
            }
            _ => None,
        },
    }
}

#[cfg(test)]
#[path = "filedialog_owner_tests.rs"]
mod owner_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn every_method_has_an_argument_count() {
        for name in methods() {
            assert!(arg_count(name).is_some(), "{name}");
        }
        // IUnknown + IModalWindow + IFileDialog.
        assert_eq!(DIALOG_METHODS.len(), 27);
        assert_eq!(arg_count("FileDialog_Show"), Some(2));
        assert_eq!(arg_count("FileDialog_SetFileTypes"), Some(3));
        assert_eq!(arg_count("FileDialog_AddPlace"), Some(3));
        assert_eq!(arg_count("FileDialog_ApplyProperties"), Some(5));
        assert_eq!(arg_count("ShellItem_GetDisplayName"), Some(3));
        assert_eq!(arg_count("ShellItem_Compare"), Some(4));
        assert_eq!(arg_count("ShellItemArray_GetItemAt"), Some(3));
        assert_eq!(arg_count("ShellItemArray_GetAttributes"), Some(4));
        assert_eq!(arg_count("Other_Show"), None);
        // IUnknown + IFileDialogCustomize.
        assert_eq!(CUSTOMIZE_METHODS.len(), 30);
        assert_eq!(arg_count("FileDialogCustomize_AddCheckButton"), Some(4));
        assert_eq!(arg_count("FileDialogCustomize_GetCheckButtonState"), Some(3));
        assert_eq!(arg_count("FileDialogCustomize_EndVisualGroup"), Some(1));
        assert_eq!(arg_count("FileDialogCustomize_SetControlItemText"), Some(4));
    }

    #[test]
    fn file_types_become_an_open_file_name_filter() {
        let types = vec![("Text".to_owned(), "*.txt".to_owned()), ("All".to_owned(), "*.*".to_owned())];
        let text = String::from_utf16_lossy(&filter_block(&types));
        assert_eq!(text, "Text\0*.txt\0All\0*.*\0\0");
    }

    #[test]
    fn options_carry_over_to_open_file_name_flags() {
        // Overwrite prompt, no change of directory, path must exist, plus
        // the Explorer-style dialog; picking folders (0x20) has no flag.
        assert_eq!(ofn_flags(0x2 | 0x8 | 0x800 | 0x20), 0x2 | 0x8 | 0x800 | OFN_EXPLORER | OFN_HIDEREADONLY);
        // #740: several files, file must exist, no validation, create
        // prompt carry over too.
        assert_eq!(ofn_flags(0x200 | 0x1000 | 0x100 | 0x2000), 0x200 | 0x1000 | 0x100 | 0x2000 | OFN_EXPLORER | OFN_HIDEREADONLY);
    }

    /// What lpstrFile holds after the classic dialog: one path, or the
    /// folder and several names (a drive's root keeps its backslash).
    #[test]
    fn several_chosen_files_are_their_folder_joined_with_each_name() {
        let units = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0, 0]).collect() };
        assert_eq!(chosen_paths(&units("C:\\Docs\\a.txt")), ["C:\\Docs\\a.txt"]);
        assert_eq!(chosen_paths(&units("C:\\Docs\0a.txt\0Żaba.txt")), ["C:\\Docs\\a.txt", "C:\\Docs\\Żaba.txt"]);
        assert_eq!(chosen_paths(&units("C:\\\0a.txt\0b.txt")), ["C:\\a.txt", "C:\\b.txt"]);
        assert_eq!(chosen_paths(&[0, 0]), Vec::<String>::new());
    }

    /// GetResults gives every file chosen, GetResult the first.
    #[test]
    fn get_results_gives_every_file_chosen() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        assert_eq!(create(&ctx, &mut memory, false, &IID_IFILE_OPEN_DIALOG, OUT), S_OK);
        let dialog = memory.read_u32(OUT).unwrap();
        if let Some(Object::Dialog(d, _)) = ctx.shared.borrow_mut().ext.get_mut::<Objects>().get_mut(&dialog) {
            d.result = Some("C:\\Docs\\a.txt".into());
            d.results = vec!["C:\\Docs\\a.txt".into(), "C:\\Docs\\b.txt".into()];
        }
        assert_eq!(call(&ctx, &mut memory, "FileDialog_GetResults", &[dialog, OUT]), S_OK);
        let array = memory.read_u32(OUT).unwrap();
        call(&ctx, &mut memory, "ShellItemArray_GetCount", &[array, OUT]);
        assert_eq!(memory.read_u32(OUT), Some(2));
        call(&ctx, &mut memory, "ShellItemArray_GetItemAt", &[array, 1, OUT]);
        let item = memory.read_u32(OUT).unwrap();
        call(&ctx, &mut memory, "ShellItem_GetDisplayName", &[item, SIGDN_FILESYSPATH, OUT]);
        let text = memory.read_u32(OUT).unwrap();
        assert_eq!(read_string(&mut memory, text), "C:\\Docs\\b.txt");
    }

    /// Guest memory anywhere in the address space.
    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    const IID: u32 = 0x0010_0000;
    const OUT: u32 = 0x0010_0100;
    const TEXT: u32 = 0x0010_0200;

    fn call(ctx: &ApiContext, memory: &mut Sparse, method: &str, args: &[u32]) -> u32 {
        dispatch(ctx, memory, method, args).expect(method).value
    }

    fn save_dialog(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        assert_eq!(create(ctx, memory, true, &IID_IFILE_SAVE_DIALOG, OUT), S_OK);
        memory.read_u32(OUT).unwrap()
    }

    #[test]
    fn a_save_dialog_answers_for_its_interfaces() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let dialog = save_dialog(&ctx, &mut memory);
        for (iid, expected) in [
            (IID_IFILE_DIALOG, S_OK),
            (IID_IMODAL_WINDOW, S_OK),
            (IID_IFILE_OPEN_DIALOG, E_NOINTERFACE),
            (IID_IFILE_DIALOG_CUSTOMIZE, S_OK),
        ] {
            let _ = memory.write_bytes(IID, &iid);
            assert_eq!(call(&ctx, &mut memory, "FileDialog_QueryInterface", &[dialog, IID, OUT]), expected);
        }
        // IFileDialogCustomize is the object's second interface pointer.
        assert_eq!(memory.read_u32(OUT), Some(dialog + 4));
        // Options start as Windows has them for a save dialog.
        call(&ctx, &mut memory, "FileDialog_GetOptions", &[dialog, OUT]);
        assert_eq!(memory.read_u32(OUT), Some(SAVE_OPTIONS));
    }

    #[test]
    fn advised_sinks_are_told_when_the_user_chose_a_file() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let dialog = save_dialog(&ctx, &mut memory);
        // Two sinks, each an object whose vtable's fourth entry is OnFileOk.
        const SINKS: [u32; 2] = [0x7000, 0x7100];
        for (i, &sink) in SINKS.iter().enumerate() {
            let vtable = sink + 0x40;
            memory.write_u32(sink, vtable).unwrap();
            memory.write_u32(vtable + 12, 0x9000 + i as u32).unwrap();
            call(&ctx, &mut memory, "FileDialog_Advise", &[dialog, sink, OUT]);
            assert_eq!(memory.read_u32(OUT), Some(i as u32 + 1), "cookies count from 1");
        }
        let events = |ctx: &ApiContext| match ctx.shared.borrow().ext.get::<Objects>().get(&dialog) {
            Some(Object::Dialog(d, _)) => d.events.clone(),
            _ => panic!("no dialog"),
        };
        assert_eq!(sink_calls(&mut memory, &events(&ctx), ON_FILE_OK), vec![(0x9000, 0x7000), (0x9001, 0x7100)]);
        // Unadvised, a sink hears no more.
        call(&ctx, &mut memory, "FileDialog_Unadvise", &[dialog, 1]);
        assert_eq!(sink_calls(&mut memory, &events(&ctx), ON_FILE_OK), vec![(0x9001, 0x7100)]);
    }

    #[test]
    fn custom_controls_keep_their_state() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let customize = save_dialog(&ctx, &mut memory) + 4;
        call(&ctx, &mut memory, "FileDialogCustomize_AddCheckButton", &[customize, 5, TEXT, 1]);
        call(&ctx, &mut memory, "FileDialogCustomize_GetCheckButtonState", &[customize, 5, OUT]);
        assert_eq!(memory.read_u32(OUT), Some(1));
        call(&ctx, &mut memory, "FileDialogCustomize_SetCheckButtonState", &[customize, 5, 0]);
        call(&ctx, &mut memory, "FileDialogCustomize_GetCheckButtonState", &[customize, 5, OUT]);
        assert_eq!(memory.read_u32(OUT), Some(0));
    }

    /// SetClientGuid: what the dialog keeps is the GUID's (#2314), read
    /// whole where a 64-bit program has it; ClearClientData forgets the
    /// folder kept under it and answers E_FAIL, as Windows does
    /// (filedlg2314.c); without a GUID it forgets nothing.
    #[test]
    fn a_client_guid_names_what_the_dialog_keeps() {
        use crate::win32::filedlg_kept::{clear, folder, keep_folder, Client};
        let _drive = crate::win32::crt::TestDir::drive("filedialog-guid");
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let dialog = save_dialog(&ctx, &mut memory);
        let guid: [u8; 16] = [0x14, 0x23, 0x1F, 0x6C, 1, 0, 0x5A, 0x4E, 0x91, 0x10, 0x23, 0x14, 0, 0, 0, 1];
        let _ = memory.write_bytes(IID, &guid);
        keep_folder(&ctx, &Client::Program, "C:\\Program");
        keep_folder(&ctx, &Client::Guid(guid), "C:\\Guid");
        assert_eq!(call(&ctx, &mut memory, "FileDialog_ClearClientData", &[dialog]), E_FAIL);
        assert_eq!(folder(&ctx, &Client::Program).as_deref(), Some("C:\\Program"), "no GUID: nothing forgotten");
        assert_eq!(call(&ctx, &mut memory, "FileDialog_SetClientGuid", &[dialog, IID]), S_OK);
        let kept = match ctx.shared.borrow().ext.get::<Objects>().get(&dialog) {
            Some(Object::Dialog(d, _)) => d.client,
            _ => panic!("no dialog"),
        };
        assert_eq!(kept, Some(guid));
        assert_eq!(call(&ctx, &mut memory, "FileDialog_ClearClientData", &[dialog]), E_FAIL);
        assert_eq!(folder(&ctx, &Client::Guid(guid)), None, "the GUID's folder is forgotten");
        assert_eq!(folder(&ctx, &Client::Program).as_deref(), Some("C:\\Program"));
        clear(&ctx, &Client::Program);
    }

    #[test]
    fn nothing_is_chosen_before_the_dialog_is_shown() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let dialog = save_dialog(&ctx, &mut memory);
        unicode::write_wide(&mut memory, TEXT, &"new 1.txt".encode_utf16().collect::<Vec<_>>(), true);
        call(&ctx, &mut memory, "FileDialog_SetFileName", &[dialog, TEXT]);
        call(&ctx, &mut memory, "FileDialog_GetFileName", &[dialog, OUT]);
        let name = memory.read_u32(OUT).unwrap();
        assert_eq!(read_string(&mut memory, name), "new 1.txt");
        assert_eq!(call(&ctx, &mut memory, "FileDialog_GetResult", &[dialog, OUT]), E_UNEXPECTED);
        assert_eq!(memory.read_u32(OUT), Some(0));
    }

    #[test]
    fn a_shell_item_names_its_path() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let item = create_item(&ctx, &mut memory, "C:\\Docs\\hello.txt");
        // (Shown without the extension Windows hides of a `.txt`, for
        // parsing with it; a `.dll` keeps it, #2067.)
        for (sigdn, expected) in [
            (SIGDN_FILESYSPATH, "C:\\Docs\\hello.txt"),
            (0x8002_8000, "C:\\Docs\\hello.txt"),
            (0x8003_C000, "C:\\Docs\\hello.txt"),
            (0x8006_8000, "file:///C:/Docs/hello.txt"),
            (0, "hello"),
            (0x8001_8001, "hello.txt"),
            (0x8001_C001, "hello.txt"),
            (0x8003_1001, "hello"),
            (0x8008_0001, "hello"),
            (0x8009_4001, "hello"),
        ] {
            call(&ctx, &mut memory, "ShellItem_GetDisplayName", &[item, sigdn, OUT]);
            let text = memory.read_u32(OUT).unwrap();
            assert_eq!(read_string(&mut memory, text), expected, "{sigdn:08x}");
        }
        let dll = create_item(&ctx, &mut memory, "C:\\Docs\\hello.dll");
        call(&ctx, &mut memory, "ShellItem_GetDisplayName", &[dll, 0, OUT]);
        let text = memory.read_u32(OUT).unwrap();
        assert_eq!(read_string(&mut memory, text), "hello.dll");
        call(&ctx, &mut memory, "ShellItem_GetParent", &[item, OUT]);
        let parent = memory.read_u32(OUT).unwrap();
        call(&ctx, &mut memory, "ShellItem_GetDisplayName", &[parent, SIGDN_FILESYSPATH, OUT]);
        let text = memory.read_u32(OUT).unwrap();
        assert_eq!(read_string(&mut memory, text), "C:\\Docs");
        assert_eq!(call(&ctx, &mut memory, "ShellItem_Release", &[item]), 0);
        assert!(!ctx.shared.borrow().ext.get::<Objects>().contains_key(&item));
    }

    /// #706, #798: what Notepad++ reads from its Save and Open dialogs
    /// (IFileDialog::GetResult, then IShellItem::GetDisplayName) is the
    /// path whole, in UTF-16, whatever its language: Polish and Japanese
    /// the code page lacks, Arabic, a character outside the BMP.
    #[test]
    fn a_shell_item_names_a_path_in_any_language_whole() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        for name in ["Zażółć 漢字.txt", "سلام.txt", "😀 Żółw.txt"] {
            let path = format!("C:\\TEMP\\Żółw 漢字\\{name}");
            let item = create_item(&ctx, &mut memory, &path);
            for (sigdn, expected) in [(SIGDN_FILESYSPATH, path.as_str()), (0, name.trim_end_matches(".txt")), (0x8001_8001, name)] {
                assert_eq!(call(&ctx, &mut memory, "ShellItem_GetDisplayName", &[item, sigdn, OUT]), 0, "{name}");
                let text = memory.read_u32(OUT).unwrap();
                assert_eq!(read_string(&mut memory, text), expected);
            }
            call(&ctx, &mut memory, "ShellItem_GetParent", &[item, OUT]);
            let parent = memory.read_u32(OUT).unwrap();
            call(&ctx, &mut memory, "ShellItem_GetDisplayName", &[parent, SIGDN_FILESYSPATH, OUT]);
            let text = memory.read_u32(OUT).unwrap();
            assert_eq!(read_string(&mut memory, text), "C:\\TEMP\\Żółw 漢字");
        }
        assert_eq!(file_part("C:\\TEMP\\سلام.txt"), "سلام.txt");
        assert_eq!(parent_of("C:\\TEMP\\Zażółć 漢字.txt").as_deref(), Some("C:\\TEMP"));
    }

    #[test]
    fn paths_split_into_folder_and_name() {
        assert_eq!(file_part("C:\\Users\\a.txt"), "a.txt");
        assert_eq!(parent_of("C:\\Users\\a.txt").as_deref(), Some("C:\\Users"));
        assert_eq!(parent_of("C:\\a.txt").as_deref(), Some("C:\\"));
        assert_eq!(parent_of("C:\\"), None);
    }

    /// What a sink's methods do (each stands for the program's): told
    /// (method slot, its arguments), its answer.
    type Method = Box<dyn FnMut(&mut Guest, u32, &[u32]) -> u32>;

    /// Sparse memory whose calls of FUNCTIONS + slot go to `method`.
    #[derive(Default)]
    struct Guest {
        memory: Sparse,
        method: Option<Method>,
    }

    const FUNCTIONS: u32 = 0x9000;
    const SINK: u32 = 0x7000;

    impl GuestMemory for Guest {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            let mut method = self.method.take()?;
            let answer = method(self, (func - FUNCTIONS) / 4, args);
            self.method = Some(method);
            Some(answer)
        }
    }

    /// An open dialog with one sink advised: its IFileDialogEvents
    /// methods FUNCTIONS + 4 * slot.
    fn advised(ctx: &ApiContext, memory: &mut Guest) -> u32 {
        assert_eq!(create(ctx, memory, false, &IID_IFILE_OPEN_DIALOG, OUT), S_OK);
        let dialog = memory.read_u32(OUT).unwrap();
        let vtable = SINK + 0x40;
        memory.write_u32(SINK, vtable).unwrap();
        for slot in 0..10 {
            memory.write_u32(vtable + 4 * slot, FUNCTIONS + 4 * slot).unwrap();
        }
        assert_eq!(dispatch(ctx, memory, "FileDialog_Advise", &[dialog, SINK, OUT]).unwrap().value, S_OK);
        dialog
    }

    /// #749: OnFileOk is called while the dialog is up, GetResult already
    /// the choice; S_FALSE refuses it (the classic dialog stays up, the
    /// result gone again), S_OK takes it. The dialog's window is there
    /// through IOleWindow meanwhile.
    #[test]
    fn on_file_ok_answering_s_false_keeps_the_dialog_up() {
        use crate::win32::filedlg::{Choice, Event};
        let ctx = ApiContext::default();
        let mut memory = Guest::default();
        let dialog = advised(&ctx, &mut memory);
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let answers = std::rc::Rc::new(std::cell::RefCell::new(vec![S_FALSE, S_OK]));
        {
            let (ctx, seen, answers) = (ctx.clone(), seen.clone(), answers.clone());
            memory.method = Some(Box::new(move |memory: &mut Guest, slot, args| {
                assert_eq!(slot, ON_FILE_OK);
                assert_eq!(args[..2], [SINK, dialog]);
                // GetResult, and the window through IOleWindow.
                assert_eq!(dispatch(&ctx, memory, "FileDialog_GetResult", &[dialog, OUT]).unwrap().value, S_OK);
                let item = memory.read_u32(OUT).unwrap();
                dispatch(&ctx, memory, "ShellItem_GetDisplayName", &[item, SIGDN_FILESYSPATH, OUT]);
                let text = memory.read_u32(OUT).unwrap();
                let path = read_string(memory, text);
                let _ = memory.write_bytes(IID, &IID_IOLE_WINDOW);
                assert_eq!(dispatch(&ctx, memory, "FileDialog_QueryInterface", &[dialog, IID, OUT]).unwrap().value, S_OK);
                let window = memory.read_u32(OUT).unwrap();
                assert_eq!(window, dialog + 8, "IOleWindow is the third interface");
                dispatch(&ctx, memory, "FileDialogWindow_GetWindow", &[window, OUT]);
                seen.borrow_mut().push((path, memory.read_u32(OUT).unwrap()));
                answers.borrow_mut().remove(0)
            }));
        }
        let first = Choice::one("C:\\Docs\\a.txt", Some(1));
        assert_eq!(item_event(&ctx, &mut memory, dialog, 0x1234, &Event::FileOk(&first)), 1, "S_FALSE keeps it up");
        assert_eq!(call(&ctx, &mut memory.memory, "FileDialog_GetResult", &[dialog, OUT]), E_UNEXPECTED, "refused: no result");
        let second = Choice::one("C:\\Docs\\b.txt", Some(2));
        assert_eq!(item_event(&ctx, &mut memory, dialog, 0x1234, &Event::FileOk(&second)), 0, "S_OK takes it");
        assert_eq!(*seen.borrow(), [("C:\\Docs\\a.txt".to_string(), 0x1234), ("C:\\Docs\\b.txt".to_string(), 0x1234)]);
        call(&ctx, &mut memory.memory, "FileDialog_GetFileTypeIndex", &[dialog, OUT]);
        assert_eq!(memory.read_u32(OUT), Some(2));
    }

    /// #749: the other events go to their methods, (sink, dialog, ...):
    /// OnFolderChanging with the folder's item (a failure keeps the
    /// folder), OnFolderChange, OnSelectionChange, OnTypeChange,
    /// OnOverwrite and OnShareViolation with the file's item and the
    /// response to set (a failure refuses; E_NOTIMPL is S_OK).
    #[test]
    fn the_sinks_hear_each_event_and_answer_for_the_dialog() {
        use crate::win32::filedlg::Event;
        let ctx = ApiContext::default();
        let mut memory = Guest::default();
        let dialog = advised(&ctx, &mut memory);
        let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let answer = std::rc::Rc::new(std::cell::Cell::new((S_OK, 0u32)));
        {
            let (ctx, calls, answer) = (ctx.clone(), calls.clone(), answer.clone());
            memory.method = Some(Box::new(move |memory: &mut Guest, slot, args| {
                let mut said = format!("{slot}");
                if args.len() > 2 {
                    dispatch(&ctx, memory, "ShellItem_GetDisplayName", &[args[2], SIGDN_FILESYSPATH, OUT]);
                    let text = memory.read_u32(OUT).unwrap();
                    said = format!("{slot} {}", read_string(memory, text));
                }
                let (hr, response) = answer.get();
                if args.len() > 3 {
                    assert_eq!(memory.read_u32(args[3]), Some(0), "FDEOR_DEFAULT to start with");
                    memory.write_u32(args[3], response).unwrap();
                }
                calls.borrow_mut().push(said);
                hr
            }));
        }
        let mut event = |memory: &mut Guest, hr: u32, response: u32, event: &Event<'_>| {
            answer.set((hr, response));
            item_event(&ctx, memory, dialog, 0x1234, event)
        };
        assert_eq!(event(&mut memory, S_OK, 0, &Event::FolderChanging("C:\\Docs")), 0);
        assert_eq!(event(&mut memory, E_FAIL, 0, &Event::FolderChanging("C:\\Docs")), 1, "a failure keeps the folder");
        assert_eq!(event(&mut memory, E_NOTIMPL, 0, &Event::FolderChanging("C:\\Docs")), 0, "E_NOTIMPL is S_OK");
        event(&mut memory, S_OK, 0, &Event::FolderChange);
        event(&mut memory, S_OK, 0, &Event::SelectionChange);
        event(&mut memory, S_OK, 0, &Event::TypeChange);
        assert_eq!(event(&mut memory, S_OK, 1, &Event::Overwrite("C:\\Docs\\a.txt")), 1, "FDEOR_ACCEPT");
        assert_eq!(event(&mut memory, S_OK, 2, &Event::Overwrite("C:\\Docs\\a.txt")), 2, "FDEOR_REFUSE");
        assert_eq!(event(&mut memory, E_FAIL, 0, &Event::Overwrite("C:\\Docs\\a.txt")), 2, "a failure refuses");
        assert_eq!(event(&mut memory, S_OK, 0, &Event::ShareViolation("C:\\Docs\\b.txt")), 0, "FDESVR_DEFAULT");
        assert_eq!(
            *calls.borrow(),
            ["4 C:\\Docs", "4 C:\\Docs", "4 C:\\Docs", "5", "6", "8", "9 C:\\Docs\\a.txt", "9 C:\\Docs\\a.txt", "9 C:\\Docs\\a.txt", "7 C:\\Docs\\b.txt"]
        );
        // The items handed to the sinks are let go again.
        assert_eq!(ctx.shared.borrow().ext.get::<Objects>().values().filter(|o| matches!(o, Object::Item(..))).count(), 0);
    }

    /// FOS_SHAREAWARE and FOS_NOREADONLYRETURN carry over to the classic
    /// dialog's flags (#748).
    #[test]
    fn sharing_and_read_only_options_carry_over() {
        assert_eq!(ofn_flags(0x4000 | 0x8000), 0x4000 | 0x8000 | OFN_EXPLORER | OFN_HIDEREADONLY);
    }

    /// A 64-bit program's event sink, IID, strings and out pointers on its
    /// heap above 4 GiB (#1666, #1667): Advise keeps the whole sink and
    /// the events call it whole; QueryInterface, SetFileTypes, GetOptions,
    /// GetResult and the item's GetDisplayName read and write whole.
    #[test]
    fn a_64_bit_programs_sink_and_out_pointers_above_4_gib_are_used_whole() {
        use crate::win32::filedlg::{Choice, Event};
        use crate::win32::nt6::testing::High;
        const SINK: u64 = 0x2_0000_1000;
        const ON_OK: u64 = 0x3_0000_0030;
        const IID_AT: u64 = 0x2_0000_2000;
        const SPEC: u64 = 0x2_0000_2100;
        const TEXT: u64 = 0x2_0000_2200;
        const OUT: u64 = 0x2_0000_3000;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        assert_eq!(create(&ctx, &mut m, true, &IID_IFILE_DIALOG, 0x500), S_OK);
        let dialog = read_ptr(&mut m, 0x500);
        let call = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || dispatch(&ctx, m, name, &narrow)).unwrap().value
        };
        let _ = m.write_bytes_at(IID_AT, &IID_IFILE_DIALOG_CUSTOMIZE);
        assert_eq!(call(&mut m, "FileDialog_QueryInterface", &[dialog, IID_AT, OUT]), S_OK);
        assert_eq!(read_ptr(&mut m, OUT), dialog + 8);
        // One COMDLG_FILTERSPEC { name, patterns }, its strings high too.
        let units: Vec<u8> = "Text\0*.txt\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes_at(TEXT, &units);
        let _ = m.write_bytes_at(SPEC, &TEXT.to_le_bytes());
        let _ = m.write_bytes_at(SPEC + 8, &(TEXT + 10).to_le_bytes());
        assert_eq!(call(&mut m, "FileDialog_SetFileTypes", &[dialog, 1, SPEC]), S_OK);
        match ctx.shared.borrow().ext.get::<Objects>().get(&(dialog as u32)) {
            Some(Object::Dialog(d, _)) => assert_eq!(d.types, [("Text".to_owned(), "*.txt".to_owned())]),
            _ => panic!("no dialog"),
        }
        m.object(SINK, 0x2_0000_1100, &[0x3_0000_0000, 0x3_0000_0010, 0x3_0000_0020, ON_OK]);
        assert_eq!(call(&mut m, "FileDialog_Advise", &[dialog, SINK, OUT]), S_OK);
        assert_eq!(m.read_bytes_at(OUT, 4), Some(vec![1, 0, 0, 0]), "the cookie at the whole address");
        assert_eq!(call(&mut m, "FileDialog_GetOptions", &[dialog, OUT + 8]), S_OK);
        assert_eq!(m.read_bytes_at(OUT + 8, 4), Some(SAVE_OPTIONS.to_le_bytes().to_vec()));
        let choice = Choice::one("C:\\Docs\\a.txt", Some(1));
        assert_eq!(item_event(&ctx, &mut m, dialog as u32, 0x1234, &Event::FileOk(&choice)), 0);
        assert_eq!(m.take_calls(), [(ON_OK, vec![SINK, dialog])], "OnFileOk of the whole sink");
        assert_eq!(call(&mut m, "FileDialog_GetResult", &[dialog, OUT + 16]), S_OK);
        let item = read_ptr(&mut m, OUT + 16);
        assert_ne!(item, 0);
        assert_eq!(call(&mut m, "ShellItem_GetDisplayName", &[item, SIGDN_FILESYSPATH.into(), OUT + 24]), S_OK);
        let text = read_ptr(&mut m, OUT + 24);
        assert_eq!(read_string_at(&mut m, text), "C:\\Docs\\a.txt");
        assert_eq!(m.read_bytes(OUT as u32, 32), Some(vec![0; 32]), "nothing at the low halves");
    }
}
