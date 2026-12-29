//! The shell namespace: the desktop folder (`SHGetDesktopFolder`) and the
//! file-system folders below it, as `IShellFolder` objects, with
//! `IEnumIDList` to list a folder.
//!
//! Item ID lists (PIDLs) for files are one item per path component: a
//! drive item (`C:\`) then folder and file items, each its name: in the
//! code page, and (a name the code page cannot say) in UTF-16 in a
//! `BEEF0004` extension block after it, as Windows keeps a long name
//! ([`name_item`], #703). Items of
//! type 0x1F hold a class ID (a "regitem", such as Internet Explorer's
//! Internet folder); binding to one creates that class and initialises it
//! with its absolute ID list, so namespace extensions supply their own
//! items below it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{com, read_cstr, unicode, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_FAIL: u32 = 0x8000_4005;
const E_INVALIDARG: u32 = 0x8007_0057;
const FILE_NOT_FOUND: u32 = 0x8007_0002;

const IID_IUNKNOWN: [u8; 16] = guid(0);
const IID_ISHELLFOLDER: [u8; 16] = guid(0x0002_14E6);
const IID_IENUMIDLIST: [u8; 16] = guid(0x0002_14F2);
const IID_ISTREAM: [u8; 16] = guid(0xC);
const IID_IPERSISTFOLDER: [u8; 16] = guid(0x0002_14EA);
/// {93F2F68C-1D1B-11D3-A30E-00C04F79ABD1}
const IID_ISHELLFOLDER2: [u8; 16] =
    [0x8C, 0xF6, 0xF2, 0x93, 0x1B, 0x1D, 0xD3, 0x11, 0xA3, 0x0E, 0x00, 0xC0, 0x4F, 0x79, 0xAB, 0xD1];

/// What a folder object asked for as `IShellFolder` or `IShellFolder2`
/// may be given as.
fn is_folder_iid(iid: &[u8; 16]) -> bool {
    *iid == IID_IUNKNOWN || *iid == IID_ISHELLFOLDER || *iid == IID_ISHELLFOLDER2
}

/// The path of My Computer's folder object (CSIDL_DRIVES): not a
/// file-system path; it holds the drives.
const MY_COMPUTER_PATH: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";

/// A folder's path as file-system paths below it start: the desktop's
/// (empty) for My Computer, whose items are the drives as the desktop's.
fn fs_base(base: &str) -> &str {
    if base == MY_COMPUTER_PATH {
        ""
    } else {
        base
    }
}

const fn guid(data1: u32) -> [u8; 16] {
    let d = data1.to_le_bytes();
    [d[0], d[1], d[2], d[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}

/// Item types.
pub const ITEM_REGITEM: u8 = 0x1F;
pub const ITEM_DRIVE: u8 = 0x2F;
pub const ITEM_FOLDER: u8 = 0x31;
pub const ITEM_FILE: u8 = 0x32;

/// The shell's own virtual folders.
pub const CLSID_MY_COMPUTER: [u8; 16] =
    [0xE0, 0x4F, 0xD0, 0x20, 0xEA, 0x3A, 0x69, 0x10, 0xA2, 0xD8, 0x08, 0x00, 0x2B, 0x30, 0x30, 0x9D];
const CLSID_NETWORK: [u8; 16] =
    [0x60, 0x2C, 0x8D, 0x20, 0xEA, 0x3A, 0x69, 0x10, 0xA2, 0xD7, 0x08, 0x00, 0x2B, 0x30, 0x30, 0x9D];
const CLSID_RECYCLE_BIN: [u8; 16] =
    [0x40, 0xF0, 0x5F, 0x64, 0x81, 0x50, 0x1B, 0x10, 0x9F, 0x08, 0x00, 0xAA, 0x00, 0x2F, 0x95, 0x4E];

/// A class item: sort order, then the class ID.
pub fn regitem(clsid: &[u8; 16]) -> Vec<u8> {
    let mut data = vec![0x50];
    data.extend_from_slice(clsid);
    item(ITEM_REGITEM, &data)
}

/// The ID lists of the shell's virtual folders (`CSIDL_*`): the desktop is
/// the empty list.
pub fn special_items(csidl: u32) -> Option<Vec<u8>> {
    Some(match csidl & 0xFF {
        0x00 => Vec::new(),
        0x11 => regitem(&CLSID_MY_COMPUTER),
        0x12 | 0x13 => regitem(&CLSID_NETWORK),
        0x0A => regitem(&CLSID_RECYCLE_BIN),
        _ => return None,
    })
}

fn is_my_computer(data: &[u8]) -> bool {
    data.len() >= 17 && data[1..17] == CLSID_MY_COMPUTER
}

const SFGAO_STREAM: u32 = 0x0040_0000;
const SFGAO_BROWSABLE: u32 = 0x0800_0000;
const SFGAO_FILESYSANCESTOR: u32 = 0x1000_0000;
const SFGAO_FOLDER: u32 = 0x2000_0000;
const SFGAO_FILESYSTEM: u32 = 0x4000_0000;
const SFGAO_HASSUBFOLDER: u32 = 0x8000_0000;

pub const METHODS: &[&str] = &[
    "ShellFolder_QueryInterface",
    "ShellFolder_AddRef",
    "ShellFolder_Release",
    "ShellFolder_ParseDisplayName",
    "ShellFolder_EnumObjects",
    "ShellFolder_BindToObject",
    "ShellFolder_BindToStorage",
    "ShellFolder_CompareIDs",
    "ShellFolder_CreateViewObject",
    "ShellFolder_GetAttributesOf",
    "ShellFolder_GetUIObjectOf",
    "ShellFolder_GetDisplayNameOf",
    "ShellFolder_SetNameOf",
    // IShellFolder2's own methods, after IShellFolder's: a program that
    // asks for IShellFolder2 (Double Commander's drive list, #2003) calls
    // them through the same vtable.
    "ShellFolder_GetDefaultSearchGUID",
    "ShellFolder_EnumSearches",
    "ShellFolder_GetDefaultColumn",
    "ShellFolder_GetDefaultColumnState",
    "ShellFolder_GetDetailsEx",
    "ShellFolder_GetDetailsOf",
    "ShellFolder_MapColumnToSCID",
    "EnumIDList_QueryInterface",
    "EnumIDList_AddRef",
    "EnumIDList_Release",
    "EnumIDList_Next",
    "EnumIDList_Skip",
    "EnumIDList_Reset",
    "EnumIDList_Clone",
];

/// A folder object: the file-system path it shows (empty for the desktop).
#[derive(Clone, Debug, Default)]
pub struct Folder {
    path: String,
    refs: u32,
}

impl Folder {
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// An enumeration of a folder's items.
#[derive(Clone, Debug, Default)]
pub struct Enumeration {
    items: Vec<Vec<u8>>,
    next: usize,
    refs: u32,
}

pub fn arg_count(name: &str) -> Option<usize> {
    if !METHODS.contains(&name) {
        return None;
    }
    let (_, method) = name.split_once('_')?;
    Some(match method {
        "AddRef" | "Release" | "Reset" => 1,
        "Skip" | "Clone" | "GetDefaultSearchGUID" | "EnumSearches" => 2,
        "QueryInterface" | "GetDefaultColumnState" | "MapColumnToSCID" => 3,
        "EnumObjects" | "CreateViewObject" | "GetAttributesOf" | "CompareIDs" | "GetDisplayNameOf"
        | "Next" | "GetDefaultColumn" | "GetDetailsEx" | "GetDetailsOf" => 4,
        "BindToObject" | "BindToStorage" => 5,
        "SetNameOf" => 6,
        "ParseDisplayName" | "GetUIObjectOf" => 7,
        _ => return None,
    })
}

// ── Item ID lists ──────────────────────────────────────────────────────────

/// One item: size, type, data.
pub fn item(kind: u8, data: &[u8]) -> Vec<u8> {
    let size = (data.len() + 3) as u16;
    let mut item = size.to_le_bytes().to_vec();
    item.push(kind);
    item.extend_from_slice(data);
    item
}

/// The items of a path, relative to the folder `base` (empty: the desktop).
pub fn path_items(base: &str, path: &str) -> Option<Vec<u8>> {
    let path = path.replace('/', "\\");
    let mut list = Vec::new();
    let rest = if base.is_empty() {
        let bytes = path.as_bytes();
        if bytes.len() < 2 || bytes[1] != b':' {
            return None;
        }
        let drive = format!("{}:\\", (bytes[0] as char).to_ascii_uppercase());
        list.extend(item(ITEM_DRIVE, &[drive.as_bytes(), b"\0"].concat()));
        path[2..].to_owned()
    } else {
        path.clone()
    };
    let mut current = base.trim_end_matches('\\').to_owned();
    if base.is_empty() {
        current = path[..2].to_owned();
    }
    for part in rest.split('\\').filter(|p| !p.is_empty()) {
        current = format!("{current}\\{part}");
        let kind = if is_dir(&current) { ITEM_FOLDER } else { ITEM_FILE };
        list.extend(name_item(kind, part));
    }
    Some(list)
}

/// The signature of the extension block that holds an item's long name
/// in UTF-16 (Windows' `BEEF0004`).
const NAME_BLOCK: u32 = 0xBEEF_0004;

/// A folder or file item named `name`: the name in the code page, then,
/// when that loses characters (any name the code page cannot say:
/// "Żółw ąę.txt" in Windows-1252), the extension block Windows keeps
/// the long name in (#703): its size, version 3, `BEEF0004`, the
/// creation and access times (none), an identifier (0x14), the name in
/// UTF-16 with its NUL, and the block's offset in the item. The block
/// starts at an even offset in the item, as Windows aligns it.
pub fn name_item(kind: u8, name: &str) -> Vec<u8> {
    let ansi = unicode::string_to_ansi(name);
    let mut data = [ansi.as_slice(), b"\0"].concat();
    if unicode::ansi_to_string(&ansi) != name {
        if (3 + data.len()) % 2 == 1 {
            data.push(0);
        }
        let start = (3 + data.len()) as u16;
        let units: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let size = (20 + 2 * units.len()) as u16;
        data.extend(size.to_le_bytes());
        data.extend(3u16.to_le_bytes());
        data.extend(NAME_BLOCK.to_le_bytes());
        data.extend([0; 8]);
        data.extend(0x14u16.to_le_bytes());
        data.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        data.extend(start.to_le_bytes());
    }
    item(kind, &data)
}

fn is_dir(guest: &str) -> bool {
    crate::win32::crt::host_path(guest.as_bytes()).is_some_and(|host| host.is_dir())
}

/// Items of a guest ID list: (type, data).
pub fn read_items(memory: &mut dyn GuestMemory, pidl: u32) -> Vec<(u8, Vec<u8>)> {
    read_items_at(memory, pidl.into())
}

/// [`read_items`] of an ID list at its whole address (a 64-bit program's
/// may be above 4 GiB, #1668).
pub fn read_items_at(memory: &mut dyn GuestMemory, pidl: u64) -> Vec<(u8, Vec<u8>)> {
    let mut items = Vec::new();
    let mut at = pidl;
    if pidl == 0 {
        return items;
    }
    while items.len() < 64 {
        let size = memory.read_bytes_at(at, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0) as u64;
        if size < 3 {
            break;
        }
        let bytes = memory.read_bytes_at(at + 2, size as usize - 2).unwrap_or_default();
        if bytes.is_empty() {
            break;
        }
        items.push((bytes[0], bytes[1..].to_vec()));
        at += size;
    }
    items
}

/// A DWORD of the program's at its whole address.
fn u32_at(memory: &mut dyn GuestMemory, va: u64) -> u32 {
    memory.read_bytes_at(va, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A DWORD written at the program's whole address.
fn put32(memory: &mut dyn GuestMemory, va: u64, value: u32) {
    let _ = memory.write_bytes_at(va, &value.to_le_bytes());
}

/// The program's UTF-16 string at its whole address.
fn wide_arg(memory: &mut dyn GuestMemory, va: u64) -> Vec<u16> {
    match u32::try_from(va) {
        Ok(low) => unicode::read_wstr(memory, low),
        Err(_) => crate::win32::nt6::typeinfo::wide_at(memory, va).encode_utf16().collect(),
    }
}

/// The name a folder, file or drive item holds: its long name in UTF-16
/// when it has a `BEEF0004` block ([`name_item`]), else its name in the
/// code page (#703: was read a byte a character, Latin-1).
fn name_of(data: &[u8]) -> String {
    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    let signature = NAME_BLOCK.to_le_bytes();
    let long = (end + 1..data.len().saturating_sub(4)).find(|&at| data[at..at + 4] == signature).map(|at| {
        let units: Vec<u16> = data[(at + 14).min(data.len())..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|&unit| unit != 0)
            .collect();
        String::from_utf16_lossy(&units)
    });
    long.filter(|name| !name.is_empty()).unwrap_or_else(|| unicode::ansi_to_string(&data[..end]))
}

/// The file-system path an ID list names below `base`, if it is one.
pub fn items_path(base: &str, items: &[(u8, Vec<u8>)]) -> Option<String> {
    let mut path = base.trim_end_matches('\\').to_owned();
    for (kind, data) in items {
        match *kind {
            // Drives are below My Computer.
            ITEM_REGITEM if is_my_computer(data) => {}
            ITEM_DRIVE => path = name_of(data).trim_end_matches('\\').to_owned(),
            ITEM_FOLDER | ITEM_FILE => path = format!("{path}\\{}", name_of(data)),
            _ => return None,
        }
    }
    if path.len() == 2 {
        path.push('\\');
    }
    (!path.is_empty()).then_some(path)
}

/// A new guest ID list holding `bytes` (and the terminator).
pub fn alloc_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
    let block = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32 + 2).unwrap_or(0);
    let _ = memory.write_bytes(block, &[bytes, &[0, 0]].concat());
    block
}

// ── Objects ────────────────────────────────────────────────────────────────

/// A folder object for `path` (empty: the desktop), as `IShellFolder`.
pub fn folder(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str) -> u32 {
    let object = make_object(ctx, memory, "ShellFolder_");
    ctx.shared.borrow_mut().shell_folders.insert(
        object,
        Folder {
            path: path.to_owned(),
            refs: 1,
        },
    );
    object
}

fn make_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, prefix: &str) -> u32 {
    let methods: Vec<&&str> = METHODS.iter().filter(|m| m.starts_with(prefix)).collect();
    let object = ctx.shared.borrow_mut().heap.alloc(4 + methods.len() as u32 * 4).unwrap_or(0);
    let names: Vec<&str> = methods.iter().map(|m| **m).collect();
    crate::win32::set_vtable(ctx, memory, object, &names);
    object
}

/// The desktop folder (one per program).
pub fn desktop(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let existing = ctx.shared.borrow().desktop_folder;
    if existing != 0 {
        if let Some(folder) = ctx.shared.borrow_mut().shell_folders.get_mut(&existing) {
            folder.refs += 1;
        }
        return existing;
    }
    let object = folder(ctx, memory, "");
    ctx.shared.borrow_mut().desktop_folder = object;
    object
}

fn read_guid(memory: &mut dyn GuestMemory, va: u64) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(va, 16).filter(|b| b.len() == 16) {
        guid.copy_from_slice(&bytes);
    }
    guid
}

/// Call method `index` of a COM object: the object, its vtable (of the
/// process's width) and the method at their whole addresses, the
/// arguments whole (a 64-bit namespace extension's may be above 4 GiB,
/// #1653).
fn method(memory: &mut dyn GuestMemory, object: u64, index: u32, args: &[u64]) -> u32 {
    crate::win32::clipboard::com_call_wide(memory, object, index, args).unwrap_or(E_FAIL)
}

/// Bind to the object an ID list (relative to `base`) names.
fn bind(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    base: &str,
    pidl: u64,
    iid: u64,
    out: u64,
) -> u32 {
    use crate::win32::nt6::typeinfo::{read_ptr, write_ptr};
    // (The program's ID list, IID and out pointer whole, #1653, #1668.)
    write_ptr(memory, out, 0);
    let items = read_items_at(memory, pidl);
    let mut wanted = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(iid, 16) {
        wanted.copy_from_slice(&bytes);
    }
    if let Some((ITEM_REGITEM, data)) = items.first().filter(|(_, data)| !is_my_computer(data)) {
        // A namespace extension: create it, initialise it with its ID list,
        // and let it bind the rest.
        let mut clsid = [0u8; 16];
        if data.len() >= 17 {
            clsid.copy_from_slice(&data[1..17]);
        }
        let folder_iid = scratch_guid(ctx, memory, &IID_ISHELLFOLDER);
        // (A pointer's slot: 8 bytes in a 64-bit process, read whole.)
        let slot = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
        let _ = memory.write_bytes(slot, &[0; 8]);
        let status = com::create_instance(ctx, memory, &clsid, 0, u64::from(folder_iid), u64::from(slot));
        let extension = read_ptr(memory, u64::from(slot));
        if status != S_OK || extension == 0 {
            free(ctx, folder_iid);
            free(ctx, slot);
            return status;
        }
        let first = alloc_list(ctx, memory, &item(ITEM_REGITEM, data));
        let persist_iid = scratch_guid(ctx, memory, &IID_IPERSISTFOLDER);
        if method(memory, extension, 0, &[persist_iid.into(), slot.into()]) == S_OK {
            let persist = read_ptr(memory, u64::from(slot));
            method(memory, persist, 3, &[first.into()]); // IPersistFolder::Initialize
            method(memory, persist, 2, &[]);
        }
        let size = 2 + data.len() as u64 + 1;
        let result = if items.len() == 1 {
            method(memory, extension, 0, &[iid, out])
        } else {
            // IShellFolder::BindToObject(rest, bind context, iid, out)
            method(memory, extension, 5, &[pidl + size, 0, iid, out])
        };
        method(memory, extension, 2, &[]);
        free(ctx, folder_iid);
        free(ctx, persist_iid);
        free(ctx, slot);
        return result;
    }
    // My Computer, below the desktop: the folder of the drives (#2003:
    // Double Commander lists its drives by it).
    if base.is_empty() && matches!(items.as_slice(), [(ITEM_REGITEM, data)] if is_my_computer(data)) {
        if !is_folder_iid(&wanted) {
            return E_NOINTERFACE;
        }
        let object = folder(ctx, memory, MY_COMPUTER_PATH);
        write_ptr(memory, out, u64::from(object));
        return S_OK;
    }
    let Some(path) = items_path(fs_base(base), &items) else {
        return E_INVALIDARG;
    };
    // A file is a stream, no folder; a folder no stream (`shl2264.c`).
    let is_file = crate::win32::crt::host_path(path.as_bytes()).is_some_and(|host| host.is_file());
    if wanted == IID_ISTREAM && (is_file || is_dir(&path)) {
        return if is_file { file_stream(ctx, memory, &path, out) } else { E_FAIL };
    }
    if !is_folder_iid(&wanted) {
        return E_NOINTERFACE;
    }
    if !is_dir(&path) {
        return if is_file { E_FAIL } else { FILE_NOT_FOUND };
    }
    let object = folder(ctx, memory, &path);
    write_ptr(memory, out, u64::from(object));
    S_OK
}

/// A stream that reads the file `path`: SHLWAPI's (`otw-win32-com`).
fn file_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, out: u64) -> u32 {
    use crate::win32::nt6::typeinfo::write_ptr;
    // STGM_READ | STGM_SHARE_DENY_NONE.
    const MODE: u32 = 0x40;
    let units: Vec<u16> = path.encode_utf16().collect();
    let block = ctx.shared.borrow().heap.alloc(units.len() as u32 * 2 + 10).unwrap_or(0);
    if block == 0 {
        return E_FAIL;
    }
    let _ = memory.write_bytes(block, &[0; 8]);
    unicode::write_wide(memory, block + 8, &units, true);
    let args = [block + 8, MODE, block].map(u64::from);
    let made = crate::win32::nt6::call(ctx, memory, "SHCreateStreamOnFileW", &args);
    let stream = memory.read_ptr(block).unwrap_or(0);
    free(ctx, block);
    write_ptr(memory, out, stream);
    match made {
        Some(outcome) if outcome.value == S_OK && stream == 0 => E_FAIL,
        Some(outcome) => outcome.value,
        None => E_NOINTERFACE,
    }
}

/// `SHBindToObject(folder, pidl, bind context, riid, &object)`, its
/// arguments whole (#2264): what the list names in the folder (NULL: the
/// desktop), an empty list the folder itself.
pub fn bind_object_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    use crate::win32::nt6::typeinfo::write_ptr;
    let &[parent, pidl, context, iid, out] = a else { return E_INVALIDARG };
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    let itself = read_items_at(memory, pidl).is_empty();
    match (parent, itself) {
        (0, true) => {
            let own = u64::from(desktop(ctx, memory));
            let status = folder_call(ctx, memory, own, 0, &[iid, out]);
            folder_call(ctx, memory, own, 2, &[]);
            status
        }
        (0, false) => bind(ctx, memory, "", pidl, iid, out),
        (_, true) => folder_call(ctx, memory, parent, 0, &[iid, out]),
        // IShellFolder::BindToObject
        (_, false) => folder_call(ctx, memory, parent, 5, &[pidl, context, iid, out]),
    }
}

/// Method `index` of a folder: OTW's own at once, a program's by its
/// vtable ([`method`]).
fn folder_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, folder: u64, index: u32, args: &[u64]) -> u32 {
    let own = u32::try_from(folder).is_ok_and(|folder| ctx.shared.borrow().shell_folders.contains_key(&folder));
    let name = METHODS.iter().filter(|name| name.starts_with("ShellFolder_")).nth(index as usize);
    let Some(name) = name.filter(|_| own) else {
        return method(memory, folder, index, args);
    };
    let whole: Vec<u64> = [&[folder], args].concat();
    let narrow: Vec<u32> = whole.iter().map(|&value| value as u32).collect();
    crate::win32::x64::as_call(ctx, &whole, || dispatch(ctx, memory, name, &narrow)).map_or(E_FAIL, |outcome| outcome.value)
}

fn scratch_guid(ctx: &ApiContext, memory: &mut dyn GuestMemory, guid: &[u8; 16]) -> u32 {
    let va = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    let _ = memory.write_bytes(va, guid);
    va
}

fn free(ctx: &ApiContext, va: u32) {
    if va != 0 {
        ctx.shared.borrow_mut().heap.free(va);
    }
}

/// Attributes of the item an ID list names below `base`.
fn attributes(base: &str, items: &[(u8, Vec<u8>)]) -> u32 {
    match items.last() {
        Some((ITEM_REGITEM, _)) => SFGAO_FOLDER | SFGAO_BROWSABLE | SFGAO_HASSUBFOLDER,
        _ => match items_path(base, items) {
            Some(path) if is_dir(&path) => {
                SFGAO_FOLDER | SFGAO_FILESYSTEM | SFGAO_FILESYSANCESTOR | SFGAO_HASSUBFOLDER
            }
            Some(_) => SFGAO_FILESYSTEM | SFGAO_STREAM,
            None => 0,
        },
    }
}

/// A STRRET of `text`: its type, then the union, which holds a pointer
/// (`pOleStr`) and so starts at 8 in a 64-bit program (#663: there the
/// text lost its first four characters). Text the code page can say is
/// a STRRET_CSTR; other text (#703) a STRRET_WSTR, UTF-16 the caller
/// frees with CoTaskMemFree, as Windows' file folders give names.
fn write_strret(ctx: &ApiContext, memory: &mut dyn GuestMemory, strret: u64, text: &str) {
    const STRRET_WSTR: u32 = 0;
    const STRRET_CSTR: u32 = 2;
    // (At its whole address: a 64-bit program's may be above 4 GiB, #1668.)
    let union = strret + u64::from(memory.ptr_size());
    if let Some(ansi) = unicode::string_to_cp_exact(text) {
        let bytes: Vec<u8> = ansi.into_iter().take(259).collect();
        put32(memory, strret, STRRET_CSTR);
        let _ = memory.write_bytes_at(union, &[bytes.as_slice(), &[0]].concat());
        return;
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let block = ctx.shared.borrow_mut().heap.alloc(2 * units.len() as u32 + 2).unwrap_or(0);
    unicode::write_wide(memory, block, &units, true);
    put32(memory, strret, STRRET_WSTR);
    crate::win32::nt6::typeinfo::write_ptr(memory, union, u64::from(block));
}

/// The items of a folder, sorted, as ID lists of one item.
fn list_folder(path: &str) -> Vec<Vec<u8>> {
    if fs_base(path).is_empty() {
        return vec![item(ITEM_DRIVE, b"C:\\\0")];
    }
    let Some(host) = crate::win32::crt::host_path(path.as_bytes()) else {
        return Vec::new();
    };
    let mut entries: Vec<(bool, String)> = std::fs::read_dir(host)
        .map(|dir| {
            dir.flatten()
                .map(|entry| (entry.path().is_dir(), entry.file_name().to_string_lossy().into_owned()))
                .collect()
        })
        .unwrap_or_default();
    // Folders first, then by name as Explorer sorts them (#697).
    entries.sort_by_cached_key(|(dir, name)| (!*dir, crate::win32::collate::sort_key(name)));
    entries
        .into_iter()
        .map(|(dir, name)| name_item(if dir { ITEM_FOLDER } else { ITEM_FILE }, &name))
        .collect()
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let (interface, method_name) = name.split_once('_')?;
    let this = args[0];
    // The program's pointers whole: its ID lists, strings, IIDs and out
    // pointers may be above 4 GiB in a 64-bit process (#1668).
    let w = crate::win32::x64::whole_args(ctx, &args[..count]);
    let value = if interface == "EnumIDList" {
        enumeration(ctx, memory, method_name, &args[..count], &w)
    } else {
        let Some(base) = ctx.shared.borrow().shell_folders.get(&this).map(|f| f.path.clone()) else {
            return Some(ApiOutcome::new(E_FAIL, count));
        };
        folder_method(ctx, memory, &base, method_name, &args[..count], &w)
    };
    Some(ApiOutcome::new(value, count))
}

/// `args` the call's arguments as they are, `w` the same whole.
fn folder_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: &str, method_name: &str, args: &[u32], w: &[u64]) -> u32 {
    use crate::win32::nt6::typeinfo::{read_ptr, write_ptr};
    let this = args[0];
    // (My Computer's items are the drives, named as the desktop's.)
    let folder_path = base;
    let base = fs_base(base);
    match method_name {
        "QueryInterface" => {
            let iid = read_guid(memory, w[1]);
            if is_folder_iid(&iid) {
                if let Some(folder) = ctx.shared.borrow_mut().shell_folders.get_mut(&this) {
                    folder.refs += 1;
                }
                write_ptr(memory, w[2], u64::from(this));
                S_OK
            } else {
                write_ptr(memory, w[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            let folder = shared.shell_folders.get_mut(&this).expect("checked");
            folder.refs += 1;
            folder.refs
        }
        "Release" => {
            let mut shared = ctx.shared.borrow_mut();
            let desktop = shared.desktop_folder == this;
            let folder = shared.shell_folders.get_mut(&this).expect("checked");
            folder.refs = folder.refs.saturating_sub(1);
            let refs = folder.refs;
            if refs == 0 && !desktop {
                shared.shell_folders.remove(&this);
                shared.heap.free(this);
            }
            refs
        }
        "ParseDisplayName" => {
            // (window, bind context, name, &eaten, &pidl, &attributes)
            let mut text = String::from_utf16_lossy(&wide_arg(memory, w[3]));
            if let Some(rest) = text.strip_prefix("file:") {
                text = rest.trim_start_matches('/').replace('/', "\\").replace('|', ":");
            }
            write_ptr(memory, w[5], 0);
            let full = if base.is_empty() {
                text.clone()
            } else {
                format!("{}\\{text}", base.trim_end_matches('\\'))
            };
            let exists = crate::win32::crt::host_path(full.as_bytes()).is_some_and(|host| host.exists());
            let Some(list) = path_items(base, &text).filter(|_| exists) else {
                return if exists { E_INVALIDARG } else { FILE_NOT_FOUND };
            };
            let pidl = alloc_list(ctx, memory, &list);
            write_ptr(memory, w[5], u64::from(pidl));
            if w[4] != 0 {
                let eaten = wide_arg(memory, w[3]).len() as u32;
                put32(memory, w[4], eaten);
            }
            if w[6] != 0 {
                let wanted = u32_at(memory, w[6]);
                let items = read_items(memory, pidl);
                put32(memory, w[6], wanted & attributes(base, &items));
            }
            S_OK
        }
        "EnumObjects" => {
            // (window, flags, &enumerator)
            const SHCONTF_FOLDERS: u32 = 0x20;
            const SHCONTF_NONFOLDERS: u32 = 0x40;
            let items: Vec<Vec<u8>> = list_folder(folder_path)
                .into_iter()
                .filter(|item| {
                    let folder = item[2] == ITEM_FOLDER || item[2] == ITEM_DRIVE;
                    (folder && args[2] & SHCONTF_FOLDERS != 0) || (!folder && args[2] & SHCONTF_NONFOLDERS != 0)
                })
                .collect();
            let object = make_object(ctx, memory, "EnumIDList_");
            ctx.shared
                .borrow_mut()
                .shell_enumerations
                .insert(object, Enumeration { items, next: 0, refs: 1 });
            write_ptr(memory, w[3], u64::from(object));
            S_OK
        }
        // (The ID list, IID and out pointer whole, #1653.)
        "BindToObject" => bind(ctx, memory, folder_path, w[1], w[3], w[4]),
        "BindToStorage" | "CreateViewObject" => {
            let out = if method_name == "BindToStorage" { w[4] } else { w[3] };
            write_ptr(memory, out, 0);
            E_NOTIMPL
        }
        "CompareIDs" => {
            let left = read_items_at(memory, w[2]);
            let right = read_items_at(memory, w[3]);
            let key = |items: &[(u8, Vec<u8>)]| {
                items_path(base, items).map(|p| p.to_ascii_lowercase()).unwrap_or_else(|| format!("{items:?}"))
            };
            match key(&left).cmp(&key(&right)) {
                std::cmp::Ordering::Less => 0xFFFF,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            }
        }
        "GetAttributesOf" => {
            // (count, pidls, &attributes in/out)
            // (The array holds pointers of the process's width, #1668.)
            let mut combined = u32::MAX;
            let ptr = u64::from(memory.ptr_size());
            for index in 0..u64::from(args[1].min(256)) {
                let pidl = read_ptr(memory, w[2] + index * ptr);
                let items = read_items_at(memory, pidl);
                combined &= attributes(base, &items);
            }
            let wanted = u32_at(memory, w[3]);
            put32(memory, w[3], wanted & combined);
            S_OK
        }
        "GetUIObjectOf" => {
            write_ptr(memory, w[6], 0);
            E_NOTIMPL
        }
        "GetDisplayNameOf" => {
            // (pidl, flags, STRRET*)
            let items = read_items_at(memory, w[1]);
            if folder_path.is_empty() {
                let name = match items.as_slice() {
                    [] => Some("Desktop"),
                    [(ITEM_REGITEM, data)] if is_my_computer(data) => Some("My Computer"),
                    _ => None,
                };
                if let Some(name) = name {
                    write_strret(ctx, memory, w[3], name);
                    return S_OK;
                }
            }
            let Some(path) = items_path(base, &items) else {
                return E_INVALIDARG;
            };
            // (For parsing the path or the name whole, any other form the
            // name shown, #2067.)
            let is_dir = matches!(items.last(), Some((ITEM_FOLDER | ITEM_DRIVE, _)));
            let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
            let text = name_of_form(&path, args[2] & 0xFFFF, is_dir, &hkcu);
            write_strret(ctx, memory, w[3], &text);
            S_OK
        }
        "SetNameOf" => {
            // (window, pidl, name, flags, &new pidl): a pointer out.
            if w[5] != 0 {
                write_ptr(memory, w[5], 0);
            }
            E_NOTIMPL
        }
        // IShellFolder2: no searches and no detail columns; a caller
        // falls back on GetDisplayNameOf (Double Commander's item names).
        "EnumSearches" => {
            write_ptr(memory, w[1], 0);
            E_NOTIMPL
        }
        _ => E_NOTIMPL,
    }
}

/// `args` the call's arguments as they are, `w` the same whole.
fn enumeration(ctx: &ApiContext, memory: &mut dyn GuestMemory, method_name: &str, args: &[u32], w: &[u64]) -> u32 {
    use crate::win32::nt6::typeinfo::write_ptr;
    let this = args[0];
    if !ctx.shared.borrow().shell_enumerations.contains_key(&this) {
        return E_FAIL;
    }
    match method_name {
        "QueryInterface" => {
            let iid = read_guid(memory, w[1]);
            if iid == IID_IUNKNOWN || iid == IID_IENUMIDLIST {
                ctx.shared.borrow_mut().shell_enumerations.get_mut(&this).unwrap().refs += 1;
                write_ptr(memory, w[2], u64::from(this));
                S_OK
            } else {
                write_ptr(memory, w[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            let e = shared.shell_enumerations.get_mut(&this).unwrap();
            e.refs += 1;
            e.refs
        }
        "Release" => {
            let mut shared = ctx.shared.borrow_mut();
            let e = shared.shell_enumerations.get_mut(&this).unwrap();
            e.refs = e.refs.saturating_sub(1);
            let refs = e.refs;
            if refs == 0 {
                shared.shell_enumerations.remove(&this);
                shared.heap.free(this);
            }
            refs
        }
        "Next" => {
            // (count, pidls out, &fetched)
            let mut fetched = 0;
            while fetched < args[1] {
                let next = {
                    let mut shared = ctx.shared.borrow_mut();
                    let e = shared.shell_enumerations.get_mut(&this).unwrap();
                    let item = e.items.get(e.next).cloned();
                    if item.is_some() {
                        e.next += 1;
                    }
                    item
                };
                let Some(item) = next else { break };
                let pidl = alloc_list(ctx, memory, &item);
                // (An array of pointers of the process's width, whole, #1668.)
                let at = w[2] + u64::from(fetched * memory.ptr_size());
                write_ptr(memory, at, u64::from(pidl));
                fetched += 1;
            }
            if w[3] != 0 {
                put32(memory, w[3], fetched);
            }
            if fetched == args[1] {
                S_OK
            } else {
                S_FALSE
            }
        }
        "Skip" => {
            let mut shared = ctx.shared.borrow_mut();
            let e = shared.shell_enumerations.get_mut(&this).unwrap();
            e.next = (e.next + args[1] as usize).min(e.items.len());
            if e.next < e.items.len() {
                S_OK
            } else {
                S_FALSE
            }
        }
        "Reset" => {
            ctx.shared.borrow_mut().shell_enumerations.get_mut(&this).unwrap().next = 0;
            S_OK
        }
        "Clone" => {
            let copy = ctx.shared.borrow().shell_enumerations[&this].clone();
            let object = make_object(ctx, memory, "EnumIDList_");
            ctx.shared
                .borrow_mut()
                .shell_enumerations
                .insert(object, Enumeration { refs: 1, ..copy });
            write_ptr(memory, w[1], u64::from(object));
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

/// The path an ID list (relative to the desktop) names, for
/// `SHGetPathFromIDList`: Unicode, which the W function gives as it is
/// and the A one in the code page (#703).
pub fn pidl_path(memory: &mut dyn GuestMemory, pidl: u32) -> Option<String> {
    pidl_path_at(memory, pidl.into())
}

/// [`pidl_path`] of an ID list at its whole address (a 64-bit program's
/// may be above 4 GiB, #2080).
pub fn pidl_path_at(memory: &mut dyn GuestMemory, pidl: u64) -> Option<String> {
    let items = read_items_at(memory, pidl);
    if pidl != 0 && items.is_empty() {
        // The desktop.
        return Some("C:\\WINDOWS\\Desktop".to_owned());
    }
    items_path("", &items)
}

/// The name the shell shows a path by for the user `hkcu` (`SHGetFileInfo`'s
/// `SHGFI_DISPLAYNAME`, `GetDisplayNameOf` in the forms not for parsing,
/// a shell item's `SIGDN_NORMALDISPLAY`): a drive's root its volume label
/// and letter (`OTW (C:)`, `Local Disk (C:)` for a drive without a label),
/// anything else its last name as [`shown_name`] gives it (a file without
/// the extension Windows hides, #2067; `is_dir` a folder). WinSCP shows
/// its drives by it, without the `(C:)` (#1879).
///
/// [`shown_name`]: crate::win32::shfileinfo::shown_name
pub fn display_name(path: &str, is_dir: bool, hkcu: &str) -> String {
    let name = parsing_name(path);
    if is_drive_name(last_name(path)) {
        return name;
    }
    crate::win32::shfileinfo::shown_name(&name, is_dir, hkcu)
}

/// A path's last name (`a.txt` of `C:\x\a.txt`, `C:` of `C:\`).
fn last_name(path: &str) -> &str {
    path.trim_end_matches('\\').rsplit('\\').next().unwrap_or("")
}

fn is_drive_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic()
}

/// The name a path has in its folder whole, as `GetDisplayNameOf` gives
/// it with `SHGDN_INFOLDER | SHGDN_FORPARSING` (a file's with its
/// extension, `names2067`); a drive's root as [`display_name`].
pub fn parsing_name(path: &str) -> String {
    let name = last_name(path);
    if is_drive_name(name) {
        let letter = name.as_bytes()[0].to_ascii_uppercase();
        let (_, label) = crate::win32::crt::drive_file_system(letter);
        let label = if label.is_empty() { "Local Disk".to_owned() } else { label };
        return format!("{label} ({}:)", letter as char);
    }
    name.to_owned()
}

/// The name of `path` (`is_dir` a folder) in form `form` for the user
/// `hkcu`: a SIGDN (its low word the SHGDN flags it is made of) or the
/// SHGDN flags themselves, as Windows gave each of them for the same files
/// through SHGetNameFromIDList, IShellItem::GetDisplayName and
/// IShellFolder::GetDisplayNameOf (`names2067`, the three alike, the SIGDN
/// by its flags whatever its high word): SHGDN_FORPARSING without
/// SHGDN_INFOLDER the whole path (SIGDN_FILESYSPATH, the desktop-absolute
/// forms), with it the name in its folder whole
/// (SIGDN_PARENTRELATIVEPARSING, ...FORADDRESSBAR); every other form
/// (SHGDN_NORMAL, _INFOLDER, _FOREDITING, _FORADDRESSBAR;
/// SIGDN_NORMALDISPLAY, ...PARENTRELATIVE, ...EDITING, ...FORUI) its
/// [`display_name`], without the extension Windows hides. SIGDN_URL is
/// `file:///` and the path, as the file dialogs' items give it.
pub fn name_of_form(path: &str, form: u32, is_dir: bool, hkcu: &str) -> String {
    const SIGDN_URL: u32 = 0x8006_8000;
    const SHGDN_INFOLDER: u32 = 0x1;
    const SHGDN_FORPARSING: u32 = 0x8000;
    if form == SIGDN_URL {
        return format!("file:///{}", path.replace('\\', "/"));
    }
    match (form & SHGDN_FORPARSING != 0, form & SHGDN_INFOLDER != 0) {
        (true, false) => path.to_owned(),
        (true, true) => parsing_name(path),
        (false, _) => display_name(path, is_dir, hkcu),
    }
}

/// `SHGetNameFromIDList(pidl, sigdn, &name)`: the [`name_of_form`] of the
/// item an ID list (relative to the desktop) names, in UTF-16 the caller
/// frees with CoTaskMemFree. A list that names no file-system item:
/// E_INVALIDARG, the name null.
pub fn name_from_id_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, pidl: u64, sigdn: u32, out: u64) -> u32 {
    use crate::win32::nt6::typeinfo::write_ptr;
    if out == 0 {
        return E_INVALIDARG;
    }
    // (The ID list whole: a 64-bit program's may be above 4 GiB, #2028.)
    let Some(path) = (pidl != 0).then(|| pidl_path_at(memory, pidl)).flatten() else {
        write_ptr(memory, out, 0);
        return E_INVALIDARG;
    };
    let is_dir = matches!(read_items_at(memory, pidl).last(), Some((ITEM_FOLDER | ITEM_DRIVE, _)));
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let text = name_of_form(&path, sigdn, is_dir, &hkcu);
    let units: Vec<u16> = text.encode_utf16().collect();
    let block = ctx.shared.borrow_mut().heap.alloc(2 * units.len() as u32 + 2).unwrap_or(0);
    unicode::write_wide(memory, block, &units, true);
    write_ptr(memory, out, u64::from(block));
    if block == 0 {
        0x8007_000E // E_OUTOFMEMORY
    } else {
        S_OK
    }
}

/// The clipboard format of Explorer's list of the items it drags or puts
/// on the clipboard (`CFSTR_SHELLIDLIST`): a CIDA.
pub const SHELL_IDLIST: &str = "Shell IDList Array";

/// The folder a path is in (`C:\` for `C:\a.txt`), None for a drive.
fn parent_path(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches('\\');
    let cut = trimmed.rfind('\\')?;
    Some(if cut == 2 && trimmed.as_bytes().get(1) == Some(&b':') { &trimmed[..3] } else { &trimmed[..cut] })
}

/// A CIDA of file-system paths, as Explorer's data object carries it in
/// `Shell IDList Array`: the count, then the offsets (from the start) of
/// the parent folder's absolute ID list and of each item's ID list
/// relative to it, then the lists, each ending in its two zero bytes.
/// The parent is the folder the items share, else the desktop (an empty
/// list) with each item's absolute list. None when a path is not a
/// file-system one.
pub fn cida(paths: &[&str]) -> Option<Vec<u8>> {
    if paths.is_empty() {
        return None;
    }
    let paths: Vec<String> = paths.iter().map(|p| p.replace('/', "\\")).collect();
    let first = parent_path(&paths[0]);
    let shared = first.filter(|parent| paths.iter().all(|p| parent_path(p).is_some_and(|q| q.eq_ignore_ascii_case(parent))));
    let parent = match shared {
        Some(parent) => path_items("", parent)?,
        None => Vec::new(),
    };
    let mut lists = vec![parent];
    for path in &paths {
        lists.push(match shared {
            Some(parent) => path_items(parent, path[parent.len()..].trim_start_matches('\\'))?,
            None => path_items("", path)?,
        });
    }
    let header = 4 + 4 * lists.len();
    let mut out = (paths.len() as u32).to_le_bytes().to_vec();
    let mut at = header;
    for list in &lists {
        out.extend((at as u32).to_le_bytes());
        at += list.len() + 2;
    }
    for list in &lists {
        out.extend_from_slice(list);
        out.extend([0, 0]);
    }
    Some(out)
}

/// The items of the ID list at `at` in `bytes`.
fn items_at(bytes: &[u8], mut at: usize) -> Vec<(u8, Vec<u8>)> {
    let mut items = Vec::new();
    while items.len() < 64 {
        let Some(size) = bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize) else { break };
        if size < 3 || at + size > bytes.len() {
            break;
        }
        items.push((bytes[at + 2], bytes[at + 3..at + size].to_vec()));
        at += size;
    }
    items
}

/// The file-system paths a CIDA (`Shell IDList Array`) names, each its
/// parent's list and its own together; those that are not file-system
/// items left out.
pub fn cida_paths(bytes: &[u8]) -> Vec<String> {
    let read = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let Some(count) = read(0).filter(|&c| c > 0 && c < 0x10000) else { return Vec::new() };
    let Some(parent) = read(4) else { return Vec::new() };
    let parent = items_at(bytes, parent);
    (0..count)
        .filter_map(|index| {
            let mut items = parent.clone();
            items.extend(items_at(bytes, read(8 + 4 * index)?));
            items_path("", &items).filter(|path| path.contains(':'))
        })
        .collect()
}

/// `SHBindToParent(pidl, riid, &folder, &last)`: the folder object of the
/// folder an ID list's last item is in (the desktop for one item), and
/// where that last item starts in the list.
pub fn bind_to_parent(ctx: &ApiContext, memory: &mut dyn GuestMemory, pidl: u32, iid: u32, out: u32, last: u32) -> u32 {
    bind_to_parent_at(ctx, memory, pidl.into(), iid.into(), out.into(), last.into())
}

/// [`bind_to_parent`] with each pointer whole (a 64-bit program's may be
/// above 4 GiB, #1668).
pub fn bind_to_parent_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, pidl: u64, iid: u64, out: u64, last: u64) -> u32 {
    use crate::win32::nt6::typeinfo::write_ptr;
    if out != 0 {
        write_ptr(memory, out, 0);
    }
    if pidl == 0 || out == 0 {
        return E_INVALIDARG;
    }
    let items = read_items_at(memory, pidl);
    let parent_size: u32 = items.iter().take(items.len().saturating_sub(1)).map(|(_, data)| data.len() as u32 + 3).sum();
    let wanted = read_guid(memory, iid);
    let status = if parent_size == 0 {
        if !is_folder_iid(&wanted) {
            return E_NOINTERFACE;
        }
        let object = desktop(ctx, memory);
        write_ptr(memory, out, u64::from(object));
        S_OK
    } else {
        let bytes = memory.read_bytes_at(pidl, parent_size as usize).unwrap_or_default();
        let parent = alloc_list(ctx, memory, &bytes);
        let status = bind(ctx, memory, "", parent.into(), iid, out);
        free(ctx, parent);
        status
    };
    if status == S_OK && last != 0 {
        write_ptr(memory, last, pidl + u64::from(parent_size));
    }
    status
}

/// An ANSI string argument.
pub fn ansi_arg(memory: &mut dyn GuestMemory, va: u32) -> String {
    read_cstr(memory, va).iter().map(|&b| b as char).collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// #663: Explorer's `Shell IDList Array` for files of one folder: the
    /// count, the offsets of the folder's absolute list and of each
    /// file's list relative to it, then the lists (as Windows lays out a
    /// CIDA), and the paths read back from it.
    #[test]
    fn a_cida_holds_the_parent_folders_list_and_each_items_relative_one() {
        let list = cida(&["C:\\Temp\\a.txt", "C:\\TEMP\\b.txt"]).unwrap();
        // (Whether Temp is a folder item depends on the drive the tests see.)
        let parent = path_items("", "C:\\Temp").unwrap();
        assert_eq!(&parent[..7], &item(ITEM_DRIVE, b"C:\\\0")[..]);
        assert_eq!(&parent[10..], b"Temp\0");
        let (a, b) = (item(ITEM_FILE, b"a.txt\0"), item(ITEM_FILE, b"b.txt\0"));
        let at0 = 16u32;
        let at1 = at0 + parent.len() as u32 + 2;
        let at2 = at1 + a.len() as u32 + 2;
        let mut expected = [2u32, at0, at1, at2].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        for list in [&parent, &a, &b] {
            expected.extend_from_slice(list);
            expected.extend([0, 0]);
        }
        assert_eq!(list, expected);
        assert_eq!(cida_paths(&list), ["C:\\Temp\\a.txt", "C:\\Temp\\b.txt"]);
        // In a drive's root: the drive is the parent.
        let root = cida(&["C:\\a.txt"]).unwrap();
        assert_eq!(&root[12..12 + 7], &item(ITEM_DRIVE, b"C:\\\0")[..]);
        assert_eq!(cida_paths(&root), ["C:\\a.txt"]);
        // Items of different folders: the desktop (empty) and each one's
        // absolute list.
        let mixed = cida(&["C:\\Temp\\a.txt", "C:\\b.txt"]).unwrap();
        assert_eq!(&mixed[16..18], &[0, 0], "the desktop's empty list");
        assert_eq!(cida_paths(&mixed), ["C:\\Temp\\a.txt", "C:\\b.txt"]);
        // Not a file-system path, nothing; damaged bytes, no paths.
        assert_eq!(cida(&["\\\\server\\x"]), None);
        assert_eq!(cida(&[]), None);
        assert!(cida_paths(&[1, 0, 0, 0, 200, 0, 0, 0]).is_empty());
        assert!(cida_paths(&expected[..10]).is_empty());
    }

    /// #663: a STRRET's text follows its type at 4 in a 32-bit program, at
    /// 8 (the union's alignment, a pointer's) in a 64-bit one.
    #[test]
    fn a_strrets_text_is_where_the_programs_union_is() {
        use crate::win32::nt6::testing::Sparse;
        for (size, at) in [(4u32, 0x104u32), (8, 0x108)] {
            let mut memory = Sparse::new(size);
            write_strret(&ApiContext::default(), &mut memory, 0x100, "C:\\a.txt");
            assert_eq!(memory.read_u32(0x100), Some(2), "STRRET_CSTR");
            assert_eq!(memory.read_bytes(at, 9).unwrap(), b"C:\\a.txt\0", "{size}-byte pointers");
        }
    }

    /// #663: `SHBindToParent` of a drive's list gives the desktop folder
    /// and the list itself as the last item.
    #[test]
    fn bind_to_parent_of_one_item_is_the_desktop() {
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let list = path_items("", "C:\\").unwrap();
        memory.write_bytes(0x1000, &[list.as_slice(), &[0, 0]].concat()).unwrap();
        memory.write_bytes(0x2000, &IID_ISHELLFOLDER).unwrap();
        memory.write_bytes(0x2100, &IID_IENUMIDLIST).unwrap();
        assert_eq!(bind_to_parent(&ctx, &mut memory, 0x1000, 0x2000, 0x3000, 0x3010), S_OK);
        let folder = memory.read_u32(0x3000).unwrap();
        assert_eq!(ctx.shared.borrow().shell_folders.get(&folder).map(|f| f.path.clone()), Some(String::new()), "the desktop");
        assert_eq!(memory.read_u32(0x3010), Some(0x1000));
        assert_eq!(bind_to_parent(&ctx, &mut memory, 0x1000, 0x2100, 0x3000, 0x3010), E_NOINTERFACE);
        assert_eq!(bind_to_parent(&ctx, &mut memory, 0, 0x2000, 0x3000, 0x3010), E_INVALIDARG);
        assert_eq!(memory.read_u32(0x3000), Some(0), "no folder");
    }

    /// #703: an item keeps a name the code page cannot say in UTF-16, in
    /// Windows' `BEEF0004` block after its ANSI name, and is read back
    /// whole; a name the code page says (ASCII, "café") has no block.
    #[test]
    fn an_items_name_round_trips_for_all_of_unicode() {
        for name in ["Żółw ąę.txt", "Zażółć gęślą.txt", "日本語", "😀 emoji.txt", "Ελληνικά", "café.txt", "a.txt", "x"] {
            let item = name_item(ITEM_FILE, name);
            assert_eq!(u16::from_le_bytes([item[0], item[1]]) as usize, item.len(), "{name}: the item's size");
            let data = &item[3..];
            assert_eq!(name_of(data), name, "read back");
            let simple = name.chars().all(|c| unicode::ansi_to_string(&unicode::string_to_ansi(&c.to_string())) == c.to_string());
            let at = data.windows(4).position(|w| w == NAME_BLOCK.to_le_bytes());
            assert_eq!(at.is_none(), simple, "{name}: a block only for what the code page lacks");
            if let Some(at) = at {
                // The block: size, version, signature ...; even in the item;
                // its last word its offset in the item.
                let start = 3 + at - 4;
                assert_eq!(start % 2, 0, "{name}: aligned");
                assert_eq!(u16::from_le_bytes([item[start], item[start + 1]]) as usize, item.len() - start, "{name}: the block's size");
                assert_eq!(u16::from_le_bytes([item[start + 2], item[start + 3]]), 3, "version 3");
                let end = item.len();
                assert_eq!(u16::from_le_bytes([item[end - 2], item[end - 1]]) as usize, start, "{name}: the block's offset");
                // The ANSI name before it: '?' for what the code page lacks.
                assert_eq!(&data[..data.iter().position(|&b| b == 0).unwrap()], unicode::string_to_ansi(name).as_slice());
            }
        }
        // Whole paths, and the CIDA the shell drags and copies.
        let path = "C:\\Żółw\\Zażółć ąę.txt";
        let list = path_items("", path).unwrap();
        assert_eq!(items_path("", &items_at(&list, 0)).as_deref(), Some(path));
        let list = cida(&["C:\\Temp\\Żółw ąę.txt", "C:\\Temp\\日本.txt"]).unwrap();
        assert_eq!(cida_paths(&list), ["C:\\Temp\\Żółw ąę.txt", "C:\\Temp\\日本.txt"]);
        // An item made elsewhere with only an ANSI name: through the code page.
        assert_eq!(name_of(&[b'c', b'a', b'f', 0xE9, 0]), "café");
    }

    /// #703: SHGetPathFromIDListW gives the whole Unicode path,
    /// SHGetPathFromIDListA it in the code page ('?' for what it lacks);
    /// ILCreateFromPathW and ILCreateFromPathA make the lists.
    #[test]
    fn shgetpathfromidlist_gives_unicode_paths_whole() {
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let path = "C:\\Temp\\Żółw ąę.txt";
        unicode::write_wide(&mut memory, 0x1000, &path.encode_utf16().collect::<Vec<_>>(), true);
        let pidl = crate::win32::shell::dispatch(&ctx, &mut memory, "ILCreateFromPathW", &[0x1000]).unwrap().value;
        assert_ne!(pidl, 0);
        assert_eq!(pidl_path(&mut memory, pidl).as_deref(), Some(path));
        let wide = crate::win32::unicode::dispatch(&ctx, &mut memory, "shell32.dll", "SHGetPathFromIDListW", &[pidl, 0x2000], 0);
        assert_eq!(wide.map(|o| o.value), Some(1));
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0x2000)), path);
        assert_eq!(crate::win32::shell::dispatch(&ctx, &mut memory, "SHGetPathFromIDListA", &[pidl, 0x3000]).unwrap().value, 1);
        assert_eq!(read_cstr(&mut memory, 0x3000), unicode::string_to_cp(path));
        assert_eq!(read_cstr(&mut memory, 0x3000), b"C:\\Temp\\Z\xF3lw ae.txt", "best fits (#707)");
        // An ANSI path's code-page letters ("café", 0xE9) are kept.
        memory.write_bytes(0x4000, b"C:\\caf\xE9.txt\0").unwrap();
        let pidl = crate::win32::shell::dispatch(&ctx, &mut memory, "ILCreateFromPathA", &[0x4000]).unwrap().value;
        assert_eq!(pidl_path(&mut memory, pidl).as_deref(), Some("C:\\café.txt"));
    }

    /// #703: GetDisplayNameOf names a Unicode item in a STRRET_WSTR (the
    /// code page cannot hold it), its path for parsing, its name in its
    /// folder; an ASCII one stays a STRRET_CSTR.
    #[test]
    fn get_display_name_of_a_unicode_item_is_a_wide_strret() {
        use crate::win32::nt6::testing::Sparse;
        for ptr in [4u32, 8] {
            let ctx = ApiContext::default();
            let mut memory = Sparse::new(ptr);
            let desktop = desktop(&ctx, &mut memory);
            let list = path_items("", "C:\\Temp\\Żółw ąę.txt").unwrap();
            memory.write_bytes(0x1000, &[list.as_slice(), &[0, 0]].concat()).unwrap();
            // (In the folder shown without the `.txt` Windows hides, #2067.)
            for (flags, expected) in [(0x8000, "C:\\Temp\\Żółw ąę.txt"), (0x8001, "Żółw ąę.txt"), (0x1, "Żółw ąę"), (0x1001, "Żółw ąę"), (0, "Żółw ąę")] {
                let outcome = dispatch(&ctx, &mut memory, "ShellFolder_GetDisplayNameOf", &[desktop, 0x1000, flags, 0x2000]).unwrap();
                assert_eq!(outcome.value, S_OK);
                assert_eq!(memory.read_u32(0x2000), Some(0), "STRRET_WSTR");
                let text = memory.read_u32(0x2000 + ptr).unwrap();
                assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, text)), expected, "{ptr}-byte pointers, flags {flags:#x}");
            }
            let list = path_items("", "C:\\a.txt").unwrap();
            memory.write_bytes(0x1000, &[list.as_slice(), &[0, 0]].concat()).unwrap();
            dispatch(&ctx, &mut memory, "ShellFolder_GetDisplayNameOf", &[desktop, 0x1000, 0x8000, 0x2000]).unwrap();
            assert_eq!(memory.read_u32(0x2000), Some(2), "STRRET_CSTR");
        }
    }

    /// IDLIST.EXE and IDLIST32.EXE's shell checks (idlist.c until #1048
    /// `test`, #663 and #703), without the programs, for "a.txt" and for a
    /// name the code page cannot say: ILCreateFromPathW's list resolves
    /// with SHGetPathFromIDListW; SHBindToParent gives the file's folder
    /// and the list's last item, which that folder names by its path (for
    /// parsing) and by its name (in the folder); a drive's parent is the
    /// desktop and its last item the list itself; another interface is
    /// E_NOINTERFACE; SHParseDisplayName's and
    /// IShellFolder::ParseDisplayName's lists resolve to the same path.
    /// With 4- and 8-byte pointers.
    #[test]
    fn idlist_guest_checks_lists_resolve_through_their_parent_folder() {
        use crate::win32::nt6::testing::Sparse;
        const NAME: u32 = 0x1000;
        const IID: u32 = 0x2000;
        const OUT: u32 = 0x3000;
        const LAST: u32 = 0x3010;
        const STRRET: u32 = 0x4000;
        const TEXT: u32 = 0x5000;
        // What a STRRET says, wide or in the code page.
        fn strret(memory: &mut Sparse, ptr: u32) -> String {
            match memory.read_u32(STRRET) {
                Some(0) => {
                    let text = memory.read_u32(STRRET + ptr).unwrap();
                    String::from_utf16_lossy(&unicode::read_wstr(memory, text))
                }
                Some(2) => unicode::ansi_to_string(&read_cstr(memory, STRRET + ptr)),
                other => panic!("STRRET type {other:?}"),
            }
        }
        for ptr in [4u32, 8] {
            let drive = crate::win32::crt::TestDir::drive(&format!("idlist-{ptr}"));
            ::std::fs::create_dir_all(drive.join("OTW/IDLTEST")).unwrap();
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = ptr == 8;
            let mut memory = Sparse::new(ptr);
            memory.write_bytes(IID, &IID_ISHELLFOLDER).unwrap();
            memory.write_bytes(IID + 0x100, &guid(0x122)).unwrap(); // IID_IDropTarget
            let path_of = |memory: &mut Sparse, pidl: u32| {
                let wide = crate::win32::unicode::dispatch(&ctx, memory, "shell32.dll", "SHGetPathFromIDListW", &[pidl, TEXT], 0);
                assert_eq!(wide.map(|o| o.value), Some(1));
                String::from_utf16_lossy(&unicode::read_wstr(memory, TEXT))
            };
            for name in ["a.txt", "Żółw ąę.txt"] {
                ::std::fs::write(drive.join("OTW/IDLTEST").join(name), b"x").unwrap();
                let path = format!("C:\\OTW\\IDLTEST\\{name}");
                unicode::write_wide(&mut memory, NAME, &path.encode_utf16().collect::<Vec<_>>(), true);
                let full = crate::win32::shell::dispatch(&ctx, &mut memory, "ILCreateFromPathW", &[NAME]).unwrap().value;
                assert_ne!(full, 0, "ILCreateFromPathW");
                assert_eq!(path_of(&mut memory, full), path, "{ptr}-byte pointers");
                // SHBindToParent of a file: its folder, and the last item.
                assert_eq!(bind_to_parent(&ctx, &mut memory, full, IID, OUT, LAST), S_OK, "SHBindToParent of a file");
                let (folder, last) = (memory.read_u32(OUT).unwrap(), memory.read_u32(LAST).unwrap());
                assert!(folder != 0 && last > full, "{folder:#x} {last:#x}");
                assert_eq!(ctx.shared.borrow().shell_folders.get(&folder).map(|f| f.path.to_ascii_uppercase()), Some("C:\\OTW\\IDLTEST".to_string()));
                let size = memory.read_bytes(last, 2).map(|b| u32::from(u16::from_le_bytes([b[0], b[1]]))).unwrap();
                assert_eq!(memory.read_bytes(last + size, 2).unwrap(), [0, 0], "the last item is the list's last");
                // The parent folder names it: its path for parsing
                // (SHGDN_FORPARSING), its name in the folder for parsing
                // whole, shown (SHGDN_INFOLDER) without its `.txt` (#2067).
                assert_eq!(dispatch(&ctx, &mut memory, "ShellFolder_GetDisplayNameOf", &[folder, last, 0x8000, STRRET]).unwrap().value, S_OK);
                assert!(strret(&mut memory, ptr).eq_ignore_ascii_case(&path), "{:?}", strret(&mut memory, ptr));
                assert_eq!(dispatch(&ctx, &mut memory, "ShellFolder_GetDisplayNameOf", &[folder, last, 0x8001, STRRET]).unwrap().value, S_OK);
                assert_eq!(strret(&mut memory, ptr), name);
                assert_eq!(dispatch(&ctx, &mut memory, "ShellFolder_GetDisplayNameOf", &[folder, last, 1, STRRET]).unwrap().value, S_OK);
                assert_eq!(strret(&mut memory, ptr), name.trim_end_matches(".txt"));
                // Another interface of the parent.
                assert_eq!(bind_to_parent(&ctx, &mut memory, full, IID + 0x100, OUT, LAST), E_NOINTERFACE, "SHBindToParent for another interface");
                // SHParseDisplayName and the desktop's ParseDisplayName.
                assert_eq!(memory.write_ptr(OUT, 0), Some(()));
                let parsed = crate::win32::modern::dispatch(&ctx, &mut memory, "SHParseDisplayName", &[NAME, 0, OUT, 0, 0]).unwrap().value;
                assert_eq!(parsed, S_OK, "SHParseDisplayName");
                let parsed = memory.read_u32(OUT).unwrap();
                assert_eq!(path_of(&mut memory, parsed), path, "SHParseDisplayName's list");
                let desktop = desktop(&ctx, &mut memory);
                assert_eq!(dispatch(&ctx, &mut memory, "ShellFolder_ParseDisplayName", &[desktop, 0, 0, NAME, 0, OUT, 0]).unwrap().value, S_OK);
                let parsed = memory.read_u32(OUT).unwrap();
                assert_eq!(path_of(&mut memory, parsed), path, "ParseDisplayName's list");
            }
            // A drive: the desktop is its parent, the list its last item.
            unicode::write_wide(&mut memory, NAME, &"C:\\".encode_utf16().collect::<Vec<_>>(), true);
            let list = crate::win32::shell::dispatch(&ctx, &mut memory, "ILCreateFromPathW", &[NAME]).unwrap().value;
            assert_eq!(bind_to_parent(&ctx, &mut memory, list, IID, OUT, LAST), S_OK);
            let folder = memory.read_u32(OUT).unwrap();
            assert_eq!(ctx.shared.borrow().shell_folders.get(&folder).map(|f| f.path.clone()), Some(String::new()), "the desktop");
            assert_eq!(memory.read_u32(LAST), Some(list));
        }
    }

    #[test]
    fn paths_and_items_round_trip() {
        let list = path_items("", "C:\\").unwrap();
        assert_eq!(list, item(ITEM_DRIVE, b"C:\\\0"));
        let mut bytes = list.clone();
        bytes.extend(item(ITEM_FILE, b"TEST.HTM\0"));
        let mut items = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let size = u16::from_le_bytes([bytes[at], bytes[at + 1]]) as usize;
            items.push((bytes[at + 2], bytes[at + 3..at + size].to_vec()));
            at += size;
        }
        assert_eq!(items_path("", &items).as_deref(), Some("C:\\TEST.HTM"));
        assert_eq!(items_path("", &items[..1]).as_deref(), Some("C:\\"));
        assert_eq!(items_path("C:\\WINDOWS", &items[1..]).as_deref(), Some("C:\\WINDOWS\\TEST.HTM"));
    }

    /// A 64-bit program's namespace extension, its class factory and its
    /// IPersistFolder on its heap above 4 GiB, the IID and out pointer
    /// asked with up there too (#1653): the extension comes back whole in
    /// a pointer-sized slot, and each of its methods is called through
    /// its whole vtable with the whole pointers.
    #[test]
    fn a_64_bit_namespace_extension_above_4_gib_is_bound_through_whole_pointers() {
        use crate::win32::nt6::testing::High;
        const CLSID_AT: u64 = 0x2_0000_1000;
        const IID_AT: u64 = 0x2_0000_1010;
        const FACTORY: u64 = 0x2_0000_5000;
        const EXTENSION: u64 = 0x2_0000_6000;
        const PERSIST: u64 = 0x2_0000_6800;
        const OUT: u64 = 0x2_0000_9000;
        let factory: Vec<u64> = (0..4).map(|i| 0x3_0000_0000 + 0x10 * i).collect();
        let extension: Vec<u64> = (0..8).map(|i| 0x3_0000_1000 + 0x10 * i).collect();
        let persist: Vec<u64> = (0..4).map(|i| 0x3_0000_2000 + 0x10 * i).collect();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut memory = High::new();
        memory.object(FACTORY, 0x2_0000_7000, &factory);
        memory.object(EXTENSION, 0x2_0000_7100, &extension);
        memory.object(PERSIST, 0x2_0000_7200, &persist);
        // The factory's QueryInterface gives itself, its CreateInstance
        // the extension; the extension's QueryInterface its IPersistFolder.
        memory.answers.push((factory[0], 2, FACTORY));
        memory.answers.push((factory[3], 3, EXTENSION));
        memory.answers.push((extension[0], 2, PERSIST));
        let clsid = [0x48u8; 16];
        let _ = memory.write_bytes_at(CLSID_AT, &clsid);
        let _ = memory.write_bytes_at(IID_AT, &IID_ISHELLFOLDER);
        // CoRegisterClassObject(clsid, factory, CLSCTX_INPROC_SERVER,
        // REGCLS_MULTIPLEUSE, &cookie), as the program calls it.
        let wide = [CLSID_AT, FACTORY, 1, 1, 0x2_0000_8000];
        let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
        let registered = crate::win32::x64::with_whole(&ctx, &wide, || com::dispatch(&ctx, &mut memory, "CoRegisterClassObject", &narrow)).unwrap().value;
        assert_eq!(registered, S_OK);
        let pidl = alloc_list(&ctx, &mut memory, &item(ITEM_REGITEM, &[&[0x50u8][..], &clsid].concat()));
        memory.take_calls();
        assert_eq!(bind(&ctx, &mut memory, "", pidl.into(), IID_AT, OUT), S_OK);
        assert_eq!(crate::win32::nt6::typeinfo::read_ptr(&mut memory, OUT), PERSIST, "what the extension's QueryInterface wrote, whole");
        let calls: Vec<(u64, Vec<u64>)> = memory.take_calls().into_iter().filter(|(at, _)| factory.contains(at) || extension.contains(at) || persist.contains(at)).collect();
        let methods: Vec<u64> = calls.iter().map(|(at, _)| *at).collect();
        // The factory asked and let go of; the extension's IPersistFolder
        // initialised and let go of; the extension asked for the program's
        // interface, at its out pointer, and let go of.
        assert_eq!(methods, [factory[0], factory[3], factory[2], extension[0], persist[3], persist[2], extension[0], extension[2]], "{calls:x?}");
        assert_eq!(calls[1].1[0], FACTORY);
        assert!(calls[3..].iter().all(|(at, args)| args[0] == if persist.contains(at) { PERSIST } else { EXTENSION }), "{calls:x?}");
        assert_eq!(calls[6].1, [EXTENSION, IID_AT, OUT]);
    }

    /// A 64-bit program's ID lists, IID, STRRET, arrays and out pointers
    /// on its heap above 4 GiB (#1668): read and written whole, the ID list
    /// arrays with 8-byte pointers.
    #[test]
    fn a_64_bit_programs_id_lists_and_outs_above_4_gib_are_used_whole() {
        use crate::win32::nt6::testing::High;
        use crate::win32::nt6::typeinfo::read_ptr;
        const PIDL: u64 = 0x2_0000_1000;
        const ARRAY: u64 = 0x2_0000_2000;
        const STRRET: u64 = 0x2_0000_3000;
        const OUT: u64 = 0x2_0000_4000;
        const IID_AT: u64 = 0x2_0000_5000;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        let desk = u64::from(desktop(&ctx, &mut m));
        let call = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || dispatch(&ctx, m, name, &narrow)).unwrap().value
        };
        let _ = m.write_bytes_at(IID_AT, &IID_ISHELLFOLDER);
        assert_eq!(call(&mut m, "ShellFolder_QueryInterface", &[desk, IID_AT, OUT]), S_OK);
        assert_eq!(read_ptr(&mut m, OUT), desk);
        // EnumObjects(window, SHCONTF_FOLDERS, &enumerator); Next(2, array,
        // &fetched): the desktop's one drive.
        assert_eq!(call(&mut m, "ShellFolder_EnumObjects", &[desk, 0, 0x20, OUT + 8]), S_OK);
        let enumerator = read_ptr(&mut m, OUT + 8);
        assert_ne!(enumerator, 0);
        let _ = m.write_bytes_at(ARRAY, &[0xAA; 16]);
        assert_eq!(call(&mut m, "EnumIDList_Next", &[enumerator, 2, ARRAY, OUT + 16]), S_FALSE);
        assert_eq!(m.read_bytes_at(OUT + 16, 4), Some(vec![1, 0, 0, 0]));
        let first = read_ptr(&mut m, ARRAY);
        assert!(first != 0 && first < 1 << 32, "a whole 8-byte pointer: {first:#x}");
        assert_eq!(m.read_bytes_at(ARRAY + 8, 8), Some(vec![0xAA; 8]), "only one written");
        assert_eq!(call(&mut m, "EnumIDList_Clone", &[enumerator, OUT + 24]), S_OK);
        assert_ne!(read_ptr(&mut m, OUT + 24), 0);
        // The drive's ID list above 4 GiB: named into a STRRET up there.
        let list = [item(ITEM_DRIVE, b"C:\\\0"), vec![0, 0]].concat();
        let _ = m.write_bytes_at(PIDL, &list);
        assert_eq!(call(&mut m, "ShellFolder_GetDisplayNameOf", &[desk, PIDL, 0x8000, STRRET]), S_OK);
        assert_eq!(m.read_bytes_at(STRRET, 4), Some(vec![2, 0, 0, 0]), "STRRET_CSTR");
        assert_eq!(m.read_bytes_at(STRRET + 8, 4), Some(b"C:\\\0".to_vec()));
        // GetAttributesOf(1, array of one 8-byte pointer, &attributes).
        let _ = m.write_bytes_at(ARRAY + 0x100, &PIDL.to_le_bytes());
        let _ = m.write_bytes_at(OUT + 32, &u32::MAX.to_le_bytes());
        assert_eq!(call(&mut m, "ShellFolder_GetAttributesOf", &[desk, 1, ARRAY + 0x100, OUT + 32]), S_OK);
        let wanted = attributes("", &read_items_at(&mut m, PIDL));
        assert_eq!(m.read_bytes_at(OUT + 32, 4), Some(wanted.to_le_bytes().to_vec()));
        // SHBindToParent of one item: the desktop, the item where it is.
        assert_eq!(bind_to_parent_at(&ctx, &mut m, PIDL, IID_AT, OUT + 40, OUT + 48), S_OK);
        assert_eq!((read_ptr(&mut m, OUT + 40), read_ptr(&mut m, OUT + 48)), (desk, PIDL));
        assert_eq!(m.read_bytes(OUT as u32, 56), Some(vec![0; 56]), "nothing at the low halves");
    }
}

#[cfg(test)]
#[path = "shellfolder_folder2_tests.rs"]
mod folder2_tests;
