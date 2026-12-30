//! SHELL32's ordinal-only exports that Internet Explorer's DLLs import: item
//! ID lists, special folders, shell allocation and the drag-and-drop helpers.
//!
//! The shell namespace is not modelled. Item ID lists are byte strings of
//! `SHITEMID`s (a 16-bit size, then data) ending with a zero size, and those
//! made here hold paths. There is no drag image, so the `DAD_*` functions
//! succeed without drawing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{read_cstr_at, unicode, write_cstr_at, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

const S_OK: u32 = 0;
const E_FAIL: u32 = 0x8000_4005;
const E_NOTIMPL: u32 = 0x8000_4001;

/// A SHELL32 export that has a name as well, imported by its ordinal: the
/// call is the named one's, wherever OTW has it. Qt 6 imports
/// SHDefExtractIconW as #6 for its message boxes' icons (#1916;
/// `qt1916-windows.txt` `ord-*`).
pub fn named_export(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("shell32.dll") {
        return None;
    }
    match ordinal {
        3 => Some("SHDefExtractIconA"),
        6 => Some("SHDefExtractIconW"),
        _ => None,
    }
}

/// The name behind a SHELL32 ordinal.
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("shell32.dll") {
        return None;
    }
    Some(match ordinal {
        2 => "SHChangeNotifyRegister",
        // Named exports with ordinals of their own (`api1906.c` `ord-*`,
        // #1906: qBittorrent imports SHDefExtractIconW by ordinal 6).
        3 => "SHDefExtractIconA",
        4 => "SHChangeNotifyDeregister",
        6 => "SHDefExtractIconW",
        16 => "ILFindLastID",
        17 => "ILRemoveLastID",
        18 => "ILClone",
        19 => "ILCloneFirst",
        21 => "ILIsEqual",
        23 => "ILIsParent",
        24 => "ILFindChild",
        25 => "ILCombine",
        26 => "ILLoadFromStream",
        27 => "ILSaveToStream",
        28 => "SHILCreateFromPath",
        // The path functions (`shellpath`): ANSI on Windows 9x, UTF-16 on
        // NT (IE5's grpconv.exe imports them by ordinal, #388).
        29 => "PathIsRootAW",
        31 => "PathFindExtensionAW",
        32 => "PathAddBackslashAW",
        33 => "PathRemoveBlanksAW",
        34 => "PathFindFileNameAW",
        35 => "PathRemoveFileSpecAW",
        36 => "PathAppendAW",
        37 => "PathCombineAW",
        45 => "PathFileExistsAW",
        52 => "PathGetArgsAW",
        56 => "PathUnquoteSpacesAW",
        57 => "PathGetDriveNumberAW",
        49 => "PathQualifyAW",
        78 => "OleStrToStrN",
        79 => "StrToOleStrN",
        93 => "Win32CreateDirectoryAW",
        94 => "Win32RemoveDirectoryAW",
        163 => "StrToOleStrAW",
        164 => "Win32DeleteFileAW",
        43 => "PathIsExe",
        58 => "ParseField",
        59 => "RestartDialog",
        62 => "PickIconDlg",
        63 => "GetFileNameFromBrowse",
        64 => "DriveType",
        66 => "IsNetDrive",
        67 => "Shell_MergeMenus",
        68 => "SHGetSetSettings",
        71 => "Shell_GetImageLists",
        72 => "Shell_GetCachedImageIndex",
        73 => "SHShellFolderView_Message",
        74 => "SHCreateStdEnumFmtEtc",
        75 => "PathYetAnotherMakeUniqueName",
        77 => "SHMapPIDLToSystemImageListIndex",
        83 => "CIDLData_CreateFromIDArray",
        85 => "OpenRegStream",
        86 => "SHRegisterDragDrop",
        87 => "SHRevokeDragDrop",
        88 => "SHDoDragDrop",
        89 => "SHCloneSpecialIDList",
        90 => "SHFindFiles",
        98 => "SHGetRealIDL",
        100 => "SHRestricted",
        102 => "SHCoCreateInstance",
        103 => "SignalFileOpen",
        119 => "IsLFNDrive",
        121 => "SHFlushClipboard",
        123 => "SHFreeUnusedLibraries",
        129 => "DAD_AutoScroll",
        131 => "DAD_DragEnterEx",
        132 => "DAD_DragLeave",
        134 => "DAD_DragMove",
        136 => "DAD_SetDragImage",
        137 => "DAD_ShowDragImage",
        147 => "SHCLSIDFromString",
        149 => "SHFind_InitMenuPopup",
        151 => "SHLoadOLE",
        152 => "ILGetSize",
        153 => "ILGetNext",
        154 => "ILAppendID",
        155 => "ILFree",
        157 => "ILCreateFromPath",
        162 => "SHSimpleIDListFromPath",
        165 => "SHCreateDirectory",
        171 => "PathCleanupSpec",
        174 => "SHCreateShellFolderViewEx",
        175 => "SHGetSpecialFolderPath",
        176 => "SHSetInstanceExplorer",
        189 => "ILCreateFromPathA",
        // Sublime Text 4 imports it by ordinal (`ord1954.c`, #1954).
        190 => "ILCreateFromPathW",
        195 => "SHFree",
        196 => "SHAlloc",
        _ => return None,
    })
}

pub fn arg_count(name: &str) -> Option<usize> {
    if let Some(count) = crate::win32::shellpath::arg_count(name) {
        return Some(count);
    }
    Some(match name {
        "DAD_DragLeave" | "SHFlushClipboard" | "SHFreeUnusedLibraries" => 0,
        "PathIsExe" | "DriveType" | "IsNetDrive" | "SignalFileOpen" | "IsLFNDrive"
        | "SHSetInstanceExplorer" | "ILCreateFromPathA" | "SHRevokeDragDrop" => 1,
        "SHRegisterDragDrop" | "SHAppBarMessage" | "SHGetPathFromIDListA" | "SHGetPathFromIDList" => 2,
        "SHGetSetSettings" | "SHGetRealIDL" | "ILAppendID" | "SHILCreateFromPath" | "SHCreateDirectoryExW"
        | "SHCreateDirectoryExA" => 3,
        "ParseField" | "CIDLData_CreateFromIDArray" | "SHBindToParent" | "SHFind_InitMenuPopup" | "ShellAboutW" => 4,
        "SHGetDataFromIDListA" | "SHGetFolderPathA" => 5,
        "SHChangeNotifyRegister" => 6,
        "SHChangeNotifyDeregister" | "ILFindLastID" | "ILRemoveLastID" | "ILClone"
        | "ILCloneFirst" | "SHRestricted" | "SHLoadOLE" | "ILGetSize" | "ILGetNext" | "ILFree"
        | "ILCreateFromPath" | "ILCreateFromPathW" | "SHSimpleIDListFromPath" | "SHFree" | "SHAlloc"
        | "DAD_ShowDragImage" | "SHLoadInProc" => 1,
        "ILIsEqual" | "ILFindChild" | "ILCombine" | "ILLoadFromStream" | "ILSaveToStream"
        | "Shell_GetImageLists" | "SHFindFiles" | "SHCLSIDFromString" | "SHCreateDirectory"
        | "PathCleanupSpec" | "SHCreateShellFolderViewEx" | "DAD_SetDragImage"
        // DAD_DragMove(POINT) passes the point by value.
        | "DAD_DragMove" => 2,
        "ILIsParent" | "RestartDialog" | "Shell_GetCachedImageIndex"
        | "SHShellFolderView_Message" | "SHCreateStdEnumFmtEtc"
        | "SHMapPIDLToSystemImageListIndex" | "SHCloneSpecialIDList" | "DAD_AutoScroll"
        | "DAD_DragEnterEx" => 3,
        "PickIconDlg" | "PathYetAnotherMakeUniqueName" | "OpenRegStream"
        | "SHGetSpecialFolderPath" | "SHGetSpecialFolderPathA" => 4,
        "SHDoDragDrop" | "SHCoCreateInstance" => 5,
        "Shell_MergeMenus" => 6,
        "GetFileNameFromBrowse" => 7,
        _ => return None,
    })
}

// The program's ID lists, strings and outs are at their whole addresses
// (a 64-bit program's may be above 4 GiB, #2028); the lists made here are
// OTW's, below 4 GiB.

fn u16_at(memory: &mut dyn GuestMemory, va: u64) -> u16 {
    memory
        .read_bytes_at(va, 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0)
}

/// The items of an ID list, as (address, size).
fn items(memory: &mut dyn GuestMemory, pidl: u64) -> Vec<(u64, u32)> {
    let mut list = Vec::new();
    if pidl == 0 {
        return list;
    }
    let mut at = pidl;
    loop {
        let size = u16_at(memory, at) as u32;
        if size == 0 || list.len() > 256 {
            break;
        }
        list.push((at, size));
        at += u64::from(size);
    }
    list
}

/// Bytes of an ID list without its terminator.
fn bytes_of(memory: &mut dyn GuestMemory, pidl: u64) -> Vec<u8> {
    let size: u32 = items(memory, pidl).iter().map(|(_, size)| size).sum();
    if size == 0 {
        Vec::new()
    } else {
        memory.read_bytes_at(pidl, size as usize).unwrap_or_default()
    }
}

/// A new ID list (terminated) holding `bytes`.
fn alloc_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
    let block = ctx
        .shared
        .borrow_mut()
        .heap
        .alloc(bytes.len() as u32 + 2)
        .unwrap_or(0);
    if block != 0 {
        let mut data = bytes.to_vec();
        data.extend_from_slice(&[0, 0]);
        let _ = memory.write_bytes(block, &data);
    }
    block
}

/// Parse `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`.
pub fn parse_guid(text: &str) -> Option<[u8; 16]> {
    let text = text.trim().trim_start_matches('{').trim_end_matches('}');
    let parts: Vec<&str> = text.split('-').collect();
    if parts.len() != 5 || parts[3].len() != 4 || parts[4].len() != 12 {
        return None;
    }
    let mut guid = [0u8; 16];
    guid[..4].copy_from_slice(&u32::from_str_radix(parts[0], 16).ok()?.to_le_bytes());
    guid[4..6].copy_from_slice(&u16::from_str_radix(parts[1], 16).ok()?.to_le_bytes());
    guid[6..8].copy_from_slice(&u16::from_str_radix(parts[2], 16).ok()?.to_le_bytes());
    let tail = format!("{}{}", parts[3], parts[4]);
    for (index, byte) in guid[8..].iter_mut().enumerate() {
        *byte = u8::from_str_radix(tail.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(guid)
}

/// Format a GUID as the registry writes it.
pub fn guid_text(guid: &[u8]) -> String {
    let d1 = u32::from_le_bytes([guid[0], guid[1], guid[2], guid[3]]);
    let d2 = u16::from_le_bytes([guid[4], guid[5]]);
    let d3 = u16::from_le_bytes([guid[6], guid[7]]);
    let tail: String = guid[8..16].iter().map(|b| format!("{b:02X}")).collect();
    format!("{{{d1:08X}-{d2:04X}-{d3:04X}-{}-{}}}", &tail[..4], &tail[4..])
}

/// Read a string that is ANSI on Windows 95 but may be UTF-16 (the `AW`
/// exports take either; UTF-16 shows as a second byte of zero).
fn read_aw(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    let probe = memory.read_bytes_at(va, 2).unwrap_or_default();
    if probe.len() == 2 && probe[0] != 0 && probe[1] == 0 {
        let mut out = Vec::new();
        let mut at = va;
        while let Some(unit) = memory.read_bytes_at(at, 2) {
            if unit == [0, 0] || out.len() > 4096 {
                break;
            }
            out.push(unit[0]);
            at += 2;
        }
        out
    } else {
        read_cstr_at(memory, va)
    }
}

/// A string an `AW` export takes ([`read_aw`]) as text: UTF-16 as it
/// is, ANSI through the code page (#703: a path's non-ASCII letters
/// were lost either way).
fn text_aw(memory: &mut dyn GuestMemory, va: u64) -> String {
    let probe = memory.read_bytes_at(va, 2).unwrap_or_default();
    if probe.len() == 2 && probe[0] != 0 && probe[1] == 0 {
        String::from_utf16_lossy(&unicode::read_wstr_at(memory, va))
    } else {
        unicode::ansi_to_string(&read_cstr_at(memory, va))
    }
}

const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_BAD_PATHNAME: u32 = 161;
const ERROR_FILENAME_EXCED_RANGE: u32 = 206;
const BACKSLASH: u16 = b'\\' as u16;

/// SHCreateDirectoryEx (and SHCreateDirectory, the same without the
/// security): makes the folder and every folder missing above it, and
/// answers a Win32 error code it also leaves as the last error. As
/// Windows does (`shdir1863.c`, runs 51522508017 and 51522886957):
/// 0 for a new folder; ERROR_ALREADY_EXISTS for a folder or a file that
/// is there; ERROR_BAD_PATHNAME for an empty or relative path (`C:x` and
/// `\x` are not relative); ERROR_FILENAME_EXCED_RANGE for a path of 248
/// characters or more (MAX_PATH - 12), with ERROR_PATH_NOT_FOUND as the
/// last error past MAX_PATH; ERROR_ACCESS_DENIED for a drive's root; and
/// otherwise what CreateDirectory left: ERROR_PATH_NOT_FOUND through a
/// file or on no drive. Only backslashes divide the folders it makes.
fn create_directory_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16]) -> u32 {
    let (code, last_error) = create_directory_ex_code(ctx, memory, path);
    ctx.shared.borrow_mut().last_error = last_error;
    code
}

fn create_directory_ex_code(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16]) -> (u32, u32) {
    let colon = path.get(1) == Some(&(b':' as u16));
    if path.is_empty() || !(colon || path[0] == BACKSLASH) {
        return (ERROR_BAD_PATHNAME, ERROR_BAD_PATHNAME);
    }
    if path.len() >= 248 {
        let last = if path.len() < 260 { ERROR_FILENAME_EXCED_RANGE } else { ERROR_PATH_NOT_FOUND };
        return (ERROR_FILENAME_EXCED_RANGE, last);
    }
    // A drive's root (`C:\`, or `C:` when C's current folder is its root).
    if colon && path[2..].iter().all(|&unit| unit == BACKSLASH) {
        let ascii: Vec<u8> = path.iter().map(|&unit| if unit < 0x80 { unit as u8 } else { b'_' }).collect();
        let full = crate::win32::crt::absolute(ctx, &ascii);
        if full.len() <= 3 && full.get(1) == Some(&b':') {
            return (ERROR_ACCESS_DENIED, ERROR_ACCESS_DENIED);
        }
    }
    let code = create_tree(ctx, memory, path, 0);
    (code, code)
}

/// Make `path`, first its parent (up to its last backslash but one at its
/// end) when CreateDirectory finds no path to it.
fn create_tree(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16], depth: usize) -> u32 {
    let code = create_one(ctx, memory, path);
    if code != ERROR_PATH_NOT_FOUND || depth > 128 {
        return code;
    }
    let mut end = path.len();
    while end > 0 && path[end - 1] == BACKSLASH {
        end -= 1;
    }
    let Some(cut) = path[..end].iter().rposition(|&unit| unit == BACKSLASH) else {
        return code;
    };
    let parent = &path[..cut];
    // No parent to make above a root (`C:`, `\`, `\\?\C:`).
    if parent.is_empty() || parent.last() == Some(&(b':' as u16)) || parent.iter().all(|&unit| unit == BACKSLASH || unit == b'?' as u16) {
        return code;
    }
    match create_tree(ctx, memory, parent, depth + 1) {
        0 | 183 => create_one(ctx, memory, path),
        failed => failed,
    }
}

/// CreateDirectoryW of one path: 0 or its last error.
fn create_one(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16]) -> u32 {
    let Some(va) = ctx.shared.borrow().heap.alloc((path.len() as u32 + 1) * 2) else {
        return 8; // ERROR_NOT_ENOUGH_MEMORY
    };
    unicode::write_wide(memory, va, path, true);
    let call = ImportName::ByName("CreateDirectoryW".into());
    let made = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &call, &[va, 0], 0).map_or(0, |outcome| outcome.value);
    ctx.shared.borrow().heap.free(va);
    if made != 0 { 0 } else { ctx.shared.borrow().last_error }
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    if crate::win32::shellpath::arg_count(name).is_some() {
        return crate::win32::shellpath::call(ctx, memory, name, args);
    }
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // The program's lists, strings and outs whole; a pointer into its own
    // list given back whole (`x64::give_back`).
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let value = match name {
        "SHAlloc" => crate::win32::vmem::heap_alloc(ctx, memory, args[0]).unwrap_or(0),
        "SHFree" | "ILFree" => {
            // (A block above 4 GiB is no block of OTW's heap: the one at
            // its low half stays, #2028.)
            match u32::try_from(w(0)) {
                Ok(block) if block != 0 => {
                    ctx.shared.borrow_mut().heap.free(block);
                }
                _ => {}
            }
            0
        }
        "ILGetSize" => {
            let size: u32 = items(memory, w(0)).iter().map(|(_, size)| size).sum();
            if w(0) == 0 {
                0
            } else {
                size + 2
            }
        }
        "ILGetNext" => match items(memory, w(0)).first() {
            Some((at, size)) => crate::win32::x64::give_back(ctx, at + u64::from(*size)),
            None => 0,
        },
        "ILFindLastID" => crate::win32::x64::give_back(ctx, items(memory, w(0)).last().map(|(at, _)| *at).unwrap_or(w(0))),
        "ILRemoveLastID" => match items(memory, w(0)).last() {
            Some((at, _)) => {
                let _ = memory.write_bytes_at(*at, &[0, 0]);
                1
            }
            None => 0,
        },
        "ILClone" => {
            if w(0) == 0 {
                0
            } else {
                let bytes = bytes_of(memory, w(0));
                alloc_list(ctx, memory, &bytes)
            }
        }
        "ILCloneFirst" => match items(memory, w(0)).first() {
            Some(&(at, size)) => {
                let bytes = memory.read_bytes_at(at, size as usize).unwrap_or_default();
                alloc_list(ctx, memory, &bytes)
            }
            None if w(0) != 0 => alloc_list(ctx, memory, &[]),
            None => 0,
        },
        "ILCombine" => {
            if w(0) == 0 && w(1) == 0 {
                0
            } else {
                let mut bytes = bytes_of(memory, w(0));
                bytes.extend(bytes_of(memory, w(1)));
                alloc_list(ctx, memory, &bytes)
            }
        }
        // (pidl, riid, &folder, &last): the folder the last item is in.
        // (Each pointer whole, #1668.)
        "SHBindToParent" => {
            let mut w = crate::win32::x64::whole_args(ctx, &args[..4.min(args.len())]);
            w.resize(4, 0);
            crate::win32::shellfolder::bind_to_parent_at(ctx, memory, w[0], w[1], w[2], w[3])
        }
        "ILIsEqual" => u32::from(bytes_of(memory, w(0)) == bytes_of(memory, w(1))),
        "ILIsParent" => {
            // (parent, child, immediate)
            let parent = items(memory, w(0));
            let child = items(memory, w(1));
            let prefix = bytes_of(memory, w(0));
            let whole = bytes_of(memory, w(1));
            let is_prefix = child.len() > parent.len() && whole.starts_with(&prefix);
            u32::from(is_prefix && (args[2] == 0 || child.len() == parent.len() + 1))
        }
        "ILFindChild" => {
            let prefix = bytes_of(memory, w(0));
            let whole = bytes_of(memory, w(1));
            if whole.starts_with(&prefix) {
                crate::win32::x64::give_back(ctx, w(1) + prefix.len() as u64)
            } else {
                0
            }
        }
        "ILLoadFromStream" | "ILSaveToStream" => E_NOTIMPL,
        "ILCreateFromPath" | "SHSimpleIDListFromPath" | "ILCreateFromPathA" => {
            let path = text_aw(memory, w(0));
            unicode::make_pidl(ctx, memory, &path)
        }
        "ILCreateFromPathW" => {
            let path = String::from_utf16_lossy(&unicode::read_wstr_at(memory, w(0)));
            unicode::make_pidl(ctx, memory, &path)
        }
        "SHCloneSpecialIDList" => match unicode::special_folder(ctx, args[1]) {
            Some(path) => unicode::make_pidl(ctx, memory, &path),
            None => 0,
        },
        // SHGetSpecialFolderPath(owner, buffer, csidl, create): ANSI on
        // Windows 95; SHGetFolderPathA(owner, csidl, token, flags, buffer):
        // S_OK or E_FAIL. The folder in the code page, a character it
        // lacks as its best fit (a user's "Bartłomiej" as "Bartlomiej" in
        // 1252), as Windows gives it (#716).
        "SHGetSpecialFolderPath" | "SHGetSpecialFolderPathA" | "SHGetFolderPathA" => {
            let folder_path = name == "SHGetFolderPathA";
            let (csidl, out) = if folder_path { (args[1], w(4)) } else { (args[2], w(1)) };
            match unicode::special_folder(ctx, csidl) {
                Some(path) => {
                    if let Ok(host) = crate::win32::crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Write) {
                        let _ = std::fs::create_dir_all(host);
                    }
                    let path = crate::win32::crt::path_out(ctx, memory, path.as_bytes());
                    let _ = write_cstr_at(memory, out, &path);
                    if folder_path { S_OK } else { 1 }
                }
                None if folder_path => E_FAIL,
                None => 0,
            }
        }
        // (hwnd, path[, security]): Unicode on NT; ordinal 165 is ANSI on
        // Windows 95, which `text_aw` tells apart.
        "SHCreateDirectory" | "SHCreateDirectoryExW" | "SHCreateDirectoryExA" => {
            let path: Vec<u16> = match name {
                "SHCreateDirectoryExW" => unicode::read_wstr_at(memory, w(1)),
                "SHCreateDirectoryExA" => unicode::ansi_to_wide(&read_cstr_at(memory, w(1))),
                _ => text_aw(memory, w(1)).encode_utf16().collect(),
            };
            create_directory_ex(ctx, memory, &path)
        }
        "SHCLSIDFromString" => {
            let text = String::from_utf8_lossy(&read_aw(memory, w(0))).into_owned();
            match parse_guid(&text) {
                Some(guid) => {
                    let _ = memory.write_bytes_at(w(1), &guid);
                    S_OK
                }
                None => 0x8004_01F3, // CO_E_CLASSSTRING
            }
        }
        "SHCoCreateInstance" => {
            // (clsid text, &clsid, outer, iid, out): the out a pointer (8
            // bytes in a 64-bit program; 4 were written), and
            // CoCreateInstance given the program's pointers whole.
            let mut clsid = w(1);
            if clsid == 0 {
                let text = String::from_utf8_lossy(&read_aw(memory, w(0))).into_owned();
                let Some(guid) = parse_guid(&text) else {
                    let _ = memory.write_ptr_at(w(4), 0);
                    return Some(ApiOutcome::new(0x8004_01F3, count));
                };
                clsid = u64::from(ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0));
                let _ = memory.write_bytes_at(clsid, &guid);
            }
            let whole = [clsid, w(2), 1, w(3), w(4)];
            let narrow = whole.map(|value| value as u32);
            crate::win32::x64::with_whole(ctx, &whole, || {
                crate::win32::dispatch_with_memory(ctx, memory, "OLE32.dll", &ImportName::ByName("CoCreateInstance".into()), &narrow, 0)
            })
            .map(|outcome| outcome.value)
            .unwrap_or(E_FAIL)
        }
        "SHRestricted" => 0,
        "SHILCreateFromPath" => {
            // (path, &pidl, &attributes): the list's pointer, 8 bytes in a
            // 64-bit program (4 were written).
            let path = text_aw(memory, w(0));
            let pidl = unicode::make_pidl(ctx, memory, &path);
            let _ = memory.write_ptr_at(w(1), u64::from(pidl));
            S_OK
        }
        // The export without a suffix is the ANSI one, the same address
        // (sgp2015.c, #2015: Total Commander 64-bit imports it).
        "SHGetPathFromIDListA" | "SHGetPathFromIDList" => match crate::win32::shellfolder::pidl_path_at(memory, w(0)) {
            Some(path) => {
                // (In the code page, a best fit or '?' for what it lacks, #703, #707.)
                let path = crate::win32::crt::path_out(ctx, memory, path.as_bytes());
                let _ = write_cstr_at(memory, w(1), &path);
                1
            }
            // A list with no path (My Computer) leaves an empty string.
            None => {
                let _ = memory.write_bytes_at(w(1), &[0]);
                0
            }
        },
        "SHGetRealIDL" => {
            // (folder, pidl, &real): the same list, its pointer 8 bytes
            // in a 64-bit program (4 were written).
            let bytes = bytes_of(memory, w(1));
            let copy = alloc_list(ctx, memory, &bytes);
            let _ = memory.write_ptr_at(w(2), u64::from(copy));
            S_OK
        }
        "ILAppendID" => {
            // (pidl, item, append at end): a new list; the old one is
            // freed (OTW's, below 4 GiB, only).
            let (pidl, item_at) = (w(0), w(1));
            let mut bytes = bytes_of(memory, pidl);
            let size = u16_at(memory, item_at) as usize;
            let item = memory.read_bytes_at(item_at, size).unwrap_or_default();
            if args[2] != 0 {
                bytes.extend(item);
            } else {
                bytes.splice(0..0, item);
            }
            if let Some(own) = u32::try_from(pidl).ok().filter(|&own| own != 0) {
                ctx.shared.borrow_mut().heap.free(own);
            }
            alloc_list(ctx, memory, &bytes)
        }
        "PathIsExe" => {
            let path = read_aw(memory, w(0)).to_ascii_lowercase();
            u32::from([".exe", ".com", ".bat", ".pif", ".cmd"].iter().any(|e| path.ends_with(e.as_bytes())))
        }
        "ParseField" => 0,
        // Drive 2 (C:) is the only drive: fixed, local, long names.
        "DriveType" => {
            if args[0] == 2 {
                3
            } else {
                1
            }
        }
        "IsNetDrive" => 0,
        "IsLFNDrive" => 1,
        "SHGetSetSettings" => {
            // (SHELLSTATE*, mask, set): default settings. The structure
            // grew over Windows versions; its first word (the flag bits)
            // is common to all. fShowExtensions (its second bit) is the
            // user's "Hide extensions" setting (`names2067`: 0 while
            // HideFileExt was 1, #2067).
            if args[2] == 0 && w(0) != 0 {
                let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
                let flags = if crate::win32::shfileinfo::user_shows_extensions(&hkcu) { 0x2 } else { 0 };
                let _ = memory.write_u32_at(w(0), flags);
            }
            0
        }
        // (folder, count, lists, &data object): the out a pointer (8
        // bytes in a 64-bit program; 4 were written).
        "CIDLData_CreateFromIDArray" => {
            let _ = memory.write_ptr_at(w(3), 0);
            E_NOTIMPL
        }
        "SHChangeNotifyRegister" => 1,
        // As RegisterDragDrop and RevokeDragDrop (shell32 calls them).
        // (The target whole: a 64-bit program's may be above 4 GiB.)
        "SHRegisterDragDrop" => crate::win32::dragdrop::register(ctx, memory, args[0], crate::win32::x64::whole_args(ctx, &args[..2])[1]),
        "SHRevokeDragDrop" => crate::win32::dragdrop::revoke(ctx, memory, args[0]),
        "SignalFileOpen" => 1,
        "SHFlushClipboard" | "SHFreeUnusedLibraries" | "SHSetInstanceExplorer"
        | "SHFind_InitMenuPopup" => 0,
        // (App bars and the work area they leave, #1540.)
        "SHAppBarMessage" => crate::win32::user::sh_app_bar_message(ctx, memory, args[0], w(1)),
        "ShellAboutW" => 1,
        "SHGetDataFromIDListA" => E_NOTIMPL,
        "SHLoadOLE" | "SHLoadInProc" => S_OK,
        "SHChangeNotifyDeregister" => 1,
        "Shell_GetImageLists" => {
            for out in [w(0), w(1)] {
                if out != 0 {
                    let _ = memory.write_ptr_at(out, 0);
                }
            }
            0
        }
        "Shell_GetCachedImageIndex" => 0,
        "SHMapPIDLToSystemImageListIndex" => {
            if w(2) != 0 {
                let _ = memory.write_u32_at(w(2), 0);
            }
            0
        }
        "SHShellFolderView_Message" | "Shell_MergeMenus" | "PathCleanupSpec" => 0,
        // (count, formats, &enumerator) and (view, &view): the outs are
        // pointers (8 bytes in a 64-bit program; 4 were written).
        "SHCreateStdEnumFmtEtc" => {
            let _ = memory.write_ptr_at(w(2), 0);
            E_NOTIMPL
        }
        "SHCreateShellFolderViewEx" => {
            let _ = memory.write_ptr_at(w(1), 0);
            E_NOTIMPL
        }
        "OpenRegStream" => 0,
        "RestartDialog" => 7, // IDNO
        "PickIconDlg" | "GetFileNameFromBrowse" | "PathYetAnotherMakeUniqueName" | "SHFindFiles" => 0,
        // SHDoDragDrop(window, data, source, allowed, &effect): DoDragDrop,
        // with the shell's own drop source when none is given.
        // (The objects and &effect whole: a 64-bit program's may be above
        // 4 GiB, #1652.)
        "SHDoDragDrop" => {
            let w = crate::win32::x64::whole_args(ctx, &args[..5]);
            crate::win32::dragdrop::do_drag_drop(ctx, memory, w[1], (w[2] != 0).then_some(w[2]), args[3], w[4])
        }
        "DAD_AutoScroll" => 0,
        "DAD_DragEnterEx" | "DAD_DragLeave" | "DAD_DragMove" | "DAD_SetDragImage"
        | "DAD_ShowDragImage" => 1,
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_item_list_exports_by_ordinal_are_windows_ones() {
        // `ord1954.c` (#1954): SHELL32's ordinals 189, 190, 195 and 196
        // and their names, on Windows Server 2025 and 2022 alike.
        let windows = include_str!("testdata/ord1954-windows.txt");
        for ordinal in [189u16, 190, 195, 196] {
            let line = windows.lines().find(|l| l.starts_with(&format!("ord-{ordinal} name="))).unwrap();
            assert_eq!(ordinal_name("shell32.dll", ordinal), line.split_once("name=").map(|(_, n)| n), "{line}");
        }
        // Imported by ordinal 190 (Sublime Text), it is ILCreateFromPathW
        // in a 64-bit process: a stub before.
        use crate::kernel::pe::ImportName;
        let import = ImportName::Ordinal(190);
        assert_eq!(crate::win32::arg_count("SHELL32.dll", &import), Some(1));
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        assert_eq!(crate::win32::x64::arg_count(&ctx, "SHELL32.dll", &import), Some(1));
    }

    #[test]
    fn named_exports_have_their_windows_ordinals() {
        // `api1906.c` `ord-*` (#1906): SHELL32's ordinals 2 to 6, the
        // export table's own names; 5 has none.
        let windows = include_str!("testdata/api1906-windows.txt");
        for line in windows.lines().filter(|l| l.starts_with("ord-") && l.contains(" name=")) {
            let (ordinal, name) = line["ord-".len()..].split_once(" name=").unwrap();
            assert_eq!(ordinal_name("shell32.dll", ordinal.parse().unwrap()), Some(name), "{line}");
        }
        assert!(windows.contains("ord-6-is-SHDefExtractIconW=1"));
        assert_eq!(ordinal_name("SHELL32.DLL", 6), Some("SHDefExtractIconW"));
        assert_eq!(ordinal_name("shell32.dll", 5), None);
        // Imported by ordinal, they are their names' imports, in 32- and
        // 64-bit processes alike (qBittorrent's #6 got a stub, #1906).
        use crate::kernel::pe::ImportName;
        for (ordinal, name) in [(3, "SHDefExtractIconA"), (6, "SHDefExtractIconW")] {
            let import = ImportName::Ordinal(ordinal);
            assert_eq!(crate::win32::ole::import_as_named("SHELL32.dll", &import).as_str(), Some(name));
            assert_eq!(crate::win32::arg_count("SHELL32.dll", &import), Some(6), "#{ordinal} for 32-bit callers");
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            assert_eq!(crate::win32::x64::arg_count(&ctx, "SHELL32.dll", &import), Some(6), "#{ordinal} for 64-bit callers");
        }
    }

    #[test]
    fn guids_parse_and_format() {
        let text = "{25336920-03F9-11CF-8FD0-00AA00686F13}";
        let guid = parse_guid(text).unwrap();
        assert_eq!(guid[..4], [0x20, 0x69, 0x33, 0x25]);
        assert_eq!(guid[8], 0x8F);
        assert_eq!(guid_text(&guid), text);
    }

    #[test]
    fn special_folders_reach_an_a_caller_in_the_code_page() {
        // #716: a user's "Łukasz Żółw" folder is "Lukasz Zólw" to an A
        // caller (Windows' best fits), whole to a W one; SHGetFolderPathA
        // answers S_OK, or E_FAIL for no such folder.
        use crate::win32::nt6::testing::Sparse;
        use crate::win32::security::{Sid, Token};
        let _drive = crate::win32::crt::TestDir::drive("shfolder-a");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = Token::user("Łukasz Żółw", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\Łukasz Żółw", false);
        let mut memory = Sparse::new(4);
        let documents = b"C:\\Users\\Lukasz Z\xf3lw\\Documents".to_vec();
        assert_eq!(dispatch(&ctx, &mut memory, "SHGetFolderPathA", &[0, 5, 0, 0, 0x2000]).map(|o| o.value), Some(S_OK));
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x2000), documents);
        assert_eq!(dispatch(&ctx, &mut memory, "SHGetSpecialFolderPathA", &[0, 0x3000, 5, 0]).map(|o| o.value), Some(1));
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x3000), documents);
        assert_eq!(dispatch(&ctx, &mut memory, "SHGetFolderPathA", &[0, 0xFE, 0, 0, 0x2000]).map(|o| o.value), Some(E_FAIL));
        let wide = unicode::dispatch(&ctx, &mut memory, "shell32.dll", "SHGetFolderPathW", &[0, 5, 0, 0, 0x4000], 0).map(|o| o.value);
        assert_eq!(wide, Some(S_OK));
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0x4000)), "C:\\Users\\Łukasz Żółw\\Documents");
    }

    #[test]
    fn qts_message_box_icon_comes_through_shell32_ordinal_6() {
        // Qt 6.11 (KeePassXC 2.8, OBS Studio 33) asks SHGetStockIconInfo
        // (SIID_WARNING, SHGSI_ICONLOCATION) where the icon is, then
        // SHDefExtractIconW, which it imports as SHELL32 #6, for it at 32
        // pixels. #6 was a stub that said S_OK and left the icon unwritten:
        // Qt read stack garbage as the HICON ("failed to GetIconInfo()").
        // Windows: #3 is SHDefExtractIconA, #6 SHDefExtractIconW
        // (`qt1916-windows.txt`, round 2), both also named.
        let windows = include_str!("testdata/qt1916-windows.txt");
        let mut named = 0;
        for (ordinal, name) in windows.lines().filter_map(|l| l.strip_prefix("ord-")?.split_once(' ')) {
            if !matches!(name, "none" | "unnamed-here") {
                let ordinal: u16 = ordinal.parse().unwrap();
                let otw = named_export("SHELL32.dll", ordinal).or_else(|| ordinal_name("SHELL32.dll", ordinal));
                assert_eq!(otw, Some(name), "#{ordinal}");
                named += 1;
            }
        }
        assert_eq!(named, 4);
        assert_eq!(crate::win32::ole::import_as_named("shell32.dll", &ImportName::Ordinal(6)).as_str(), Some("SHDefExtractIconW"));
        for ptr in [8, 4] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = ptr == 8;
            let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
            let call = |memory: &mut crate::win32::nt6::testing::Sparse, dll: &str, import: &ImportName, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, dll, import, args, 0).expect("handled").value;
            let info = 0x5000;
            memory.write_u32(info, if ptr == 8 { 0x218 } else { 0x214 }).unwrap();
            assert_eq!(call(&mut memory, "SHELL32.dll", ImportName::named("SHGetStockIconInfo"), &[78, 0, info]), S_OK);
            let rest = if ptr == 8 { 16 } else { 8 };
            assert_eq!(memory.read_u32(info + if ptr == 8 { 8 } else { 4 }), Some(0), "no icon asked for");
            let index = memory.read_u32(info + rest + 4).unwrap();
            let icon = 0x6000;
            memory.write_u32(icon, 0x1234).unwrap();
            memory.write_u32(icon + 4, 0).unwrap();
            assert_eq!(call(&mut memory, "SHELL32.dll", &ImportName::Ordinal(6), &[info + rest + 8, index, 0, icon, 0, 32]), S_OK, "ptr={ptr}");
            // An icon GetIconInfo knows (its image), not the 0x1234 left.
            let is_icon = |handle: Option<u32>| handle.is_some_and(|h| ctx.shared.borrow().gui.icons.contains_key(&h));
            assert!(is_icon(memory.read_u32(icon)), "ptr={ptr}: {:?}", memory.read_u32(icon));
            // #3, from the location as ANSI.
            memory.write_bytes(0x7000, b"imageres.dll\0").unwrap();
            memory.write_u32(icon, 0x1234).unwrap();
            assert_eq!(call(&mut memory, "SHELL32.dll", &ImportName::Ordinal(3), &[0x7000, index, 0, icon, 0, 32]), S_OK);
            assert!(is_icon(memory.read_u32(icon)), "ptr={ptr}: #3");
        }
    }
}

#[cfg(test)]
#[path = "shell_dir_tests.rs"]
mod dir_tests;

#[cfg(test)]
#[path = "shell_plain_tests.rs"]
mod plain_tests;

#[cfg(test)]
mod high_tests;
