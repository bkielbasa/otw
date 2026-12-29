//! The shell link object (`CLSID_ShellLink`): installers create Start Menu
//! and desktop shortcuts with `CoCreateInstance`, fill in an `IShellLinkA`
//! or `IShellLinkW`, and save it through `IPersistFile`. The object writes
//! the same `.LNK` files the shell reads.
//!
//! One guest block holds four interface pointers, each a vtable of
//! Rust-backed methods (IPropertyStore's are in `store`); the link itself lives on the host, keyed by the
//! block address.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    crt,
    lnk::{self, ShellLink},
    nt6::{classobj::Class, typeinfo::write_ptr},
    read_cstr, unicode, ApiContext, ApiOutcome, GuestMemory,
};

mod store;

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_FAIL: u32 = 0x8000_4005;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const STG_E_FILENOTFOUND: u32 = 0x8003_0002;

pub const CLSID_SHELL_LINK: [u8; 16] = guid(0x0002_1401);
const IID_IUNKNOWN: [u8; 16] = guid(0);
const IID_IPERSIST: [u8; 16] = guid(0x0000_010C);
const IID_IPERSIST_FILE: [u8; 16] = guid(0x0000_010B);
const IID_ISHELL_LINK_A: [u8; 16] = guid(0x0002_14EE);
const IID_ISHELL_LINK_W: [u8; 16] = guid(0x0002_14F9);
/// `{886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99}`.
const IID_IPROPERTY_STORE: [u8; 16] = [0xEB, 0x8E, 0x6D, 0x88, 0xF2, 0x8C, 0x46, 0x44, 0x8D, 0x02, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99];

/// `{xxxxxxxx-0000-0000-C000-000000000046}`, the form of every OLE and
/// shell GUID used here.
const fn guid(data1: u32) -> [u8; 16] {
    let d = data1.to_le_bytes();
    [d[0], d[1], d[2], d[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}

/// Interface pointers within the object: IShellLinkW, IPersistFile,
/// IShellLinkA, IPropertyStore.
const INTERFACES: [(&str, u32); 4] = [("ShellLinkW_", 0), ("PersistFile_", 4), ("ShellLinkA_", 8), ("LinkStore_", 12)];
const OBJECT_SIZE: u32 = 16;

/// An interface's offset in the object: interface pointers are 8 bytes in
/// a 64-bit process.
fn scaled(ctx: &ApiContext, offset: u32) -> u32 {
    offset * crate::win32::ptr_size(ctx) / 4
}

/// The methods, in vtable order per interface.
pub const SHELL_LINK_METHODS: &[&str] = &[
    "ShellLinkW_QueryInterface",
    "ShellLinkW_AddRef",
    "ShellLinkW_Release",
    "ShellLinkW_GetPath",
    "ShellLinkW_GetIDList",
    "ShellLinkW_SetIDList",
    "ShellLinkW_GetDescription",
    "ShellLinkW_SetDescription",
    "ShellLinkW_GetWorkingDirectory",
    "ShellLinkW_SetWorkingDirectory",
    "ShellLinkW_GetArguments",
    "ShellLinkW_SetArguments",
    "ShellLinkW_GetHotkey",
    "ShellLinkW_SetHotkey",
    "ShellLinkW_GetShowCmd",
    "ShellLinkW_SetShowCmd",
    "ShellLinkW_GetIconLocation",
    "ShellLinkW_SetIconLocation",
    "ShellLinkW_SetRelativePath",
    "ShellLinkW_Resolve",
    "ShellLinkW_SetPath",
    "PersistFile_QueryInterface",
    "PersistFile_AddRef",
    "PersistFile_Release",
    "PersistFile_GetClassID",
    "PersistFile_IsDirty",
    "PersistFile_Load",
    "PersistFile_Save",
    "PersistFile_SaveCompleted",
    "PersistFile_GetCurFile",
    "ShellLinkA_QueryInterface",
    "ShellLinkA_AddRef",
    "ShellLinkA_Release",
    "ShellLinkA_GetPath",
    "ShellLinkA_GetIDList",
    "ShellLinkA_SetIDList",
    "ShellLinkA_GetDescription",
    "ShellLinkA_SetDescription",
    "ShellLinkA_GetWorkingDirectory",
    "ShellLinkA_SetWorkingDirectory",
    "ShellLinkA_GetArguments",
    "ShellLinkA_SetArguments",
    "ShellLinkA_GetHotkey",
    "ShellLinkA_SetHotkey",
    "ShellLinkA_GetShowCmd",
    "ShellLinkA_SetShowCmd",
    "ShellLinkA_GetIconLocation",
    "ShellLinkA_SetIconLocation",
    "ShellLinkA_SetRelativePath",
    "ShellLinkA_Resolve",
    "ShellLinkA_SetPath",
    "LinkStore_QueryInterface",
    "LinkStore_AddRef",
    "LinkStore_Release",
    "LinkStore_GetCount",
    "LinkStore_GetAt",
    "LinkStore_GetValue",
    "LinkStore_SetValue",
    "LinkStore_Commit",
];

/// The links being edited (CLSID_ShellLink), by guest address: the
/// process's (`SharedState::ext`).
pub type ShellLinks = std::collections::HashMap<u32, LinkObject>;

/// A link being edited.
#[derive(Clone, Debug, Default)]
pub struct LinkObject {
    link: ShellLink,
    refs: u32,
    dirty: bool,
    /// Loaded without write access (STGM_READ): its properties stay.
    read_only: bool,
    /// The file it was last saved to or loaded from.
    path: Option<String>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    let (_, method) = name.split_once('_')?;
    if !SHELL_LINK_METHODS.contains(&name) {
        return None;
    }
    if name.starts_with("LinkStore_") {
        if let Some(count) = store::arg_count(method) {
            return Some(count);
        }
    }
    Some(match method {
        "AddRef" | "Release" | "IsDirty" => 1,
        "GetIDList" | "SetIDList" | "SetDescription" | "SetWorkingDirectory" | "SetArguments" | "GetHotkey"
        | "SetHotkey" | "GetShowCmd" | "SetShowCmd" | "SetPath" | "GetClassID" | "SaveCompleted" | "GetCurFile" => 2,
        "QueryInterface" | "GetDescription" | "GetWorkingDirectory" | "GetArguments" | "SetIconLocation"
        | "SetRelativePath" | "Resolve" | "Load" | "Save" => 3,
        "GetIconLocation" => 4,
        "GetPath" => 5,
        _ => return None,
    })
}

/// Create a shell link object and return the interface `iid` asks for.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8], out: u32) -> u32 {
    let vtables: u32 = SHELL_LINK_METHODS.len() as u32 * 4;
    let Some(object) = ctx.shared.borrow_mut().heap.alloc(2 * OBJECT_SIZE + vtables) else {
        return E_OUTOFMEMORY;
    };
    for (prefix, offset) in INTERFACES {
        let names: Vec<&str> = SHELL_LINK_METHODS.iter().copied().filter(|name| name.starts_with(prefix)).collect();
        crate::win32::set_vtable(ctx, memory, object + scaled(ctx, offset), &names);
    }
    ctx.shared.borrow_mut().ext.get_mut::<ShellLinks>().insert(object, LinkObject::default());
    let result = query_interface(ctx, memory, object, iid, out.into());
    if result != S_OK {
        ctx.shared.borrow_mut().ext.get_mut::<ShellLinks>().remove(&object);
        ctx.shared.borrow_mut().heap.free(object);
    }
    result
}

fn query_interface(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, iid: &[u8], out: u64) -> u32 {
    let offset = match iid {
        _ if iid == IID_IUNKNOWN || iid == IID_ISHELL_LINK_W => 0,
        _ if iid == IID_IPERSIST_FILE || iid == IID_IPERSIST => 4,
        _ if iid == IID_ISHELL_LINK_A => 8,
        _ if iid == IID_IPROPERTY_STORE => 12,
        _ => {
            write_ptr(memory, out, 0);
            return E_NOINTERFACE;
        }
    };
    if let Some(link) = ctx.shared.borrow_mut().ext.get_mut::<ShellLinks>().get_mut(&object) {
        link.refs += 1;
    }
    write_ptr(memory, out, u64::from(object + scaled(ctx, offset)));
    S_OK
}

/// Read a string in the interface's character set, at its whole address
/// (a 64-bit program's may be above 4 GiB, #1667).
fn string(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if let Ok(va) = u32::try_from(va) {
        // (UTF-16 whole; an A caller's text through the code page, #706.)
        return if wide { String::from_utf16_lossy(&unicode::read_wstr(memory, va)) } else { unicode::ansi_to_string(&read_cstr(memory, va)) };
    }
    if wide {
        return crate::win32::nt6::typeinfo::wide_at(memory, va);
    }
    let mut bytes = Vec::new();
    while bytes.len() < 4096 {
        match memory.read_bytes_at(va + bytes.len() as u64, 1).and_then(|b| b.first().copied()) {
            Some(0) | None => break,
            Some(byte) => bytes.push(byte),
        }
    }
    unicode::ansi_to_string(&bytes)
}

/// Write `text` to a buffer of `capacity` characters, truncated, with a
/// NUL, at its whole address.
fn put(memory: &mut dyn GuestMemory, va: u64, capacity: u32, text: &str, wide: bool) {
    if va == 0 || capacity == 0 {
        return;
    }
    let bytes = if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        let count = units.len().min(capacity as usize - 1);
        units[..count].iter().chain(&[0]).flat_map(|unit| unit.to_le_bytes()).collect()
    } else {
        let bytes = unicode::string_to_cp(text);
        let count = bytes.len().min(capacity as usize - 1);
        [&bytes[..count], b"\0"].concat()
    };
    let _ = memory.write_bytes_at(va, &bytes);
}

/// A DWORD written at the program's whole address.
fn put32(memory: &mut dyn GuestMemory, va: u64, value: u32) {
    let _ = memory.write_bytes_at(va, &value.to_le_bytes());
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    // The program's IIDs, strings, buffers and out pointers whole: a
    // 64-bit program's may be above 4 GiB (#1667).
    let w = crate::win32::x64::whole_args(ctx, &args[..count]);
    let (prefix, method) = name.split_once('_')?;
    let offset = INTERFACES.iter().find(|(p, _)| p.trim_end_matches('_') == prefix)?.1;
    let object = args[0].wrapping_sub(scaled(ctx, offset));
    if !ctx.shared.borrow().ext.get::<ShellLinks>().contains_key(&object) {
        return ok(E_FAIL);
    }
    let wide = prefix != "ShellLinkA";
    let get = |ctx: &ApiContext| ctx.shared.borrow().ext.get::<ShellLinks>()[&object].link.clone();
    let edit = |ctx: &ApiContext, change: &dyn Fn(&mut ShellLink)| {
        let mut shared = ctx.shared.borrow_mut();
        let entry = shared.ext.get_mut::<ShellLinks>().get_mut(&object).expect("checked above");
        change(&mut entry.link);
        entry.dirty = true;
    };
    match method {
        "QueryInterface" => {
            let iid = memory.read_bytes_at(w[1], 16).unwrap_or_default();
            ok(query_interface(ctx, memory, object, &iid, w[2]))
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            let entry = shared.ext.get_mut::<ShellLinks>().get_mut(&object).expect("checked above");
            entry.refs += 1;
            ok(entry.refs)
        }
        "Release" => {
            let mut shared = ctx.shared.borrow_mut();
            let entry = shared.ext.get_mut::<ShellLinks>().get_mut(&object).expect("checked above");
            entry.refs = entry.refs.saturating_sub(1);
            let refs = entry.refs;
            if refs == 0 {
                shared.ext.get_mut::<ShellLinks>().remove(&object);
                shared.heap.free(object);
            }
            ok(refs)
        }
        _ if prefix == "LinkStore" => store::call(ctx, memory, object, method, &w).map(|result| ApiOutcome::new(result, count)),
        // IShellLink
        "GetPath" => {
            let link = get(ctx);
            put(memory, w[1], args[2], &link.target, wide);
            if w[3] != 0 {
                // WIN32_FIND_DATA: zeroed, which callers accept.
                let size = if wide { 592 } else { 320 };
                let _ = memory.write_bytes_at(w[3], &vec![0u8; size]);
            }
            ok(if link.target.is_empty() { S_FALSE } else { S_OK })
        }
        "GetIDList" => {
            write_ptr(memory, w[1], 0);
            ok(E_FAIL)
        }
        "SetIDList" | "SetHotkey" | "SetRelativePath" | "Resolve" => ok(S_OK),
        "GetHotkey" => {
            let _ = memory.write_bytes_at(w[1], &[0, 0]);
            ok(S_OK)
        }
        // The show command its target starts with (#1829): SW_SHOWNORMAL,
        // SW_SHOWMAXIMIZED or SW_SHOWMINNOACTIVE, kept in the file.
        "SetShowCmd" => {
            let show = args[1];
            edit(ctx, &|link| link.show_command = if matches!(show, 3 | 7) { show } else { 0 });
            ok(S_OK)
        }
        "GetShowCmd" => {
            put32(memory, w[1], get(ctx).show());
            ok(S_OK)
        }
        "GetDescription" | "GetWorkingDirectory" | "GetArguments" => {
            let link = get(ctx);
            let text = match method {
                "GetDescription" => link.description,
                "GetWorkingDirectory" => link.working_dir,
                _ => link.arguments,
            };
            put(memory, w[1], args[2], &text, wide);
            ok(S_OK)
        }
        "SetPath" | "SetDescription" | "SetWorkingDirectory" | "SetArguments" => {
            let text = string(memory, w[1], wide);
            edit(ctx, &|link| match method {
                "SetPath" => link.target = text.clone(),
                "SetDescription" => link.description = text.clone(),
                "SetWorkingDirectory" => link.working_dir = text.clone(),
                _ => link.arguments = text.clone(),
            });
            ok(S_OK)
        }
        // The file and index of the shortcut's icon: the desktop shows it
        // (with none, the target's).
        "GetIconLocation" => {
            let link = get(ctx);
            put(memory, w[1], args[2], &link.icon_location, wide);
            if w[3] != 0 {
                put32(memory, w[3], link.icon_index as u32);
            }
            ok(S_OK)
        }
        "SetIconLocation" => {
            let path = string(memory, w[1], wide);
            let index = args[2] as i32;
            edit(ctx, &|link| {
                link.icon_location = path.clone();
                link.icon_index = index;
            });
            ok(S_OK)
        }
        // IPersistFile
        "GetClassID" => {
            let _ = memory.write_bytes_at(w[1], &CLSID_SHELL_LINK);
            ok(S_OK)
        }
        "IsDirty" => ok(if ctx.shared.borrow().ext.get::<ShellLinks>()[&object].dirty { S_OK } else { S_FALSE }),
        "Load" => {
            let path = string(memory, w[1], true);
            // (The mode's STGM_READ is 0.)
            let read_only = args[2] & 3 == 0;
            let link = crt::host_path_in(ctx, path.as_bytes()).and_then(|p| std::fs::read(p).ok()).and_then(|b| lnk::read(&b));
            match link {
                Some(link) => {
                    let mut shared = ctx.shared.borrow_mut();
                    let entry = shared.ext.get_mut::<ShellLinks>().get_mut(&object).expect("checked above");
                    entry.link = link;
                    entry.dirty = false;
                    entry.read_only = read_only;
                    entry.path = Some(path);
                    ok(S_OK)
                }
                None => ok(STG_E_FILENOTFOUND),
            }
        }
        "Save" => {
            let path = string(memory, w[1], true);
            let bytes = lnk::write(&get(ctx));
            let target = crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Write);
            if target.is_err() {
                return ok(0x8007_0005); // E_ACCESSDENIED
            }
            let saved = target.is_ok_and(|p| std::fs::write(p, bytes).is_ok());
            if saved {
                if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<ShellLinks>().get_mut(&object) {
                    entry.dirty = false;
                    entry.path = Some(path);
                }
            }
            ok(if saved { S_OK } else { E_FAIL })
        }
        "SaveCompleted" => ok(S_OK),
        "GetCurFile" => {
            // (&LPOLESTR): the caller frees the copy with CoTaskMemFree.
            let path = ctx.shared.borrow().ext.get::<ShellLinks>()[&object].path.clone();
            let Some(path) = path else {
                write_ptr(memory, w[1], 0);
                return ok(S_FALSE);
            };
            let units: Vec<u16> = path.encode_utf16().collect();
            let Some(copy) = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 2) else {
                write_ptr(memory, w[1], 0);
                return ok(E_OUTOFMEMORY);
            };
            unicode::write_wide(memory, copy, &units, true);
            write_ptr(memory, w[1], u64::from(copy));
            ok(S_OK)
        }
        _ => None,
    }
}

/// The shell's objects and dialogs (#401): shell links, the common item
/// dialogs, the WebBrowser control, application associations and the
/// color dialog, registered with the core: their COM methods through
/// OLE32's table, their classes for CoCreateInstance and OleCreate.
pub struct Shell;

/// What `leaves` registers.
pub static DLL: Shell = Shell;

/// The color dialog's state, while it is open (`commdlg`).
type ColorDialog = Option<crate::win32::commdlg::ColorDialogState>;

impl crate::win32::dlls::Dll for Shell {
    fn name(&self) -> &'static str {
        "shell"
    }

    fn order(&self) -> u8 {
        100
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        use crate::win32::{appassoc, filedialog, progressdlg, taskbar, webbrowser};
        let names = SHELL_LINK_METHODS.iter().chain(filedialog::methods()).chain(webbrowser::methods()).copied().chain(appassoc::methods()).chain(taskbar::methods()).chain(crate::win32::assocapi::methods()).chain(progressdlg::methods());
        entries.extend(names.map(|name| ("OLE32.dll".to_owned(), name.to_owned())));
    }

    fn ole_arg_count(&self, dll: &str, name: &str) -> Option<usize> {
        use crate::win32::{appassoc, filedialog, progressdlg, taskbar, webbrowser};
        match dll {
            "ole32.dll" => arg_count(name)
                .or_else(|| progressdlg::arg_count(name))
                .or_else(|| filedialog::arg_count(name))
                .or_else(|| webbrowser::arg_count(name))
                .or_else(|| appassoc::arg_count(name))
                .or_else(|| taskbar::arg_count(name))
                .or_else(|| crate::win32::assocapi::arg_count(dll, name)),
            "comdlg32.dll" if name == "ChooseColorA" => Some(1),
            // AssocQueryString, SHAssocEnumHandlers, SHOpenWithDialog (#2440).
            _ => crate::win32::assocapi::arg_count(dll, name),
        }
    }

    fn ole_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], count: usize) -> crate::win32::dlls::Answer<ApiOutcome> {
        use crate::win32::{appassoc, commdlg, filedialog, progressdlg, taskbar, webbrowser};
        match dll {
            "ole32.dll" if progressdlg::arg_count(name).is_some() => Some(progressdlg::dispatch(ctx, memory, name, args)),
            "ole32.dll" if taskbar::arg_count(name).is_some() => Some(taskbar::dispatch(ctx, memory, name, args)),
            "ole32.dll" if arg_count(name).is_some() => Some(dispatch(ctx, memory, name, args)),
            "ole32.dll" if filedialog::arg_count(name).is_some() => Some(filedialog::dispatch(ctx, memory, name, args)),
            "ole32.dll" if webbrowser::arg_count(name).is_some() => Some(webbrowser::dispatch(ctx, memory, name, args)),
            "ole32.dll" if appassoc::arg_count(name).is_some() => Some(appassoc::dispatch(ctx, memory, name, args)),
            // (The CHOOSECOLOR whole, #2143.)
            "comdlg32.dll" if name == "ChooseColorA" => {
                Some(Some(ApiOutcome::new(commdlg::choose_color(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0)), count)))
            }
            _ if crate::win32::assocapi::arg_count(dll, name).is_some() => Some(crate::win32::assocapi::dispatch(ctx, memory, dll, name, args)),
            _ => None,
        }
    }

    fn classes(&self) -> Vec<Class> {
        use crate::win32::{appassoc, com::guid, filedialog, taskbar, webbrowser};
        vec![
            Class::new(webbrowser::CLSID_WEB_BROWSER, "ieframe.dll"),
            Class::new(webbrowser::CLSID_WEB_BROWSER_V1, "ieframe.dll"),
            Class::new(guid(appassoc::CLSID), "windows.storage.dll"),
            Class::new(guid(appassoc::CLSID_UI), "sud.dll"),
            Class::new(guid(taskbar::CLSID), "explorerframe.dll"),
            Class::new(guid(crate::win32::progressdlg::CLSID), "shell32.dll"),
            Class::new(CLSID_SHELL_LINK, "windows.storage.dll"),
            Class::new(filedialog::CLSID_FILE_OPEN_DIALOG, "comdlg32.dll"),
            Class::new(filedialog::CLSID_FILE_SAVE_DIALOG, "comdlg32.dll"),
        ]
    }

    fn has_objects(&self, ctx: &ApiContext, dll: &str) -> bool {
        use crate::win32::{filedialog::Objects, webbrowser::Browsers};
        let shared = ctx.shared.borrow();
        match dll {
            "comdlg32.dll" => shared.ext.find::<Objects>().is_some_and(|objects| !objects.is_empty()),
            "ieframe.dll" => shared.ext.find::<Browsers>().is_some_and(|browsers| !browsers.is_empty()),
            _ => false,
        }
    }

    fn create_instance(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], outer: u64, iid: u32, out: u32) -> Option<u32> {
        use crate::win32::{appassoc, filedialog, webbrowser};
        let iid_bytes = |memory: &mut dyn GuestMemory| memory.read_bytes(iid, 16).unwrap_or_default();
        // The WebBrowser control may be aggregated; the others not.
        if webbrowser::is_web_browser(clsid) {
            let iid = iid_bytes(memory);
            return Some(webbrowser::create(ctx, memory, outer, &iid, 0, out));
        }
        let save = clsid == filedialog::CLSID_FILE_SAVE_DIALOG.as_slice();
        let known = appassoc::is_class(clsid)
            || crate::win32::taskbar::is_class(clsid)
            || crate::win32::progressdlg::is_class(clsid)
            || clsid == CLSID_SHELL_LINK.as_slice()
            || save
            || clsid == filedialog::CLSID_FILE_OPEN_DIALOG.as_slice();
        if !known {
            return None;
        }
        if outer != 0 {
            if out != 0 {
                let _ = memory.write_ptr(out, 0);
            }
            return Some(0x8004_0110); // CLASS_E_NOAGGREGATION
        }
        let iid = iid_bytes(memory);
        if appassoc::is_class(clsid) {
            return Some(appassoc::create(ctx, memory, clsid, &iid, out));
        }
        if crate::win32::taskbar::is_class(clsid) {
            return Some(crate::win32::taskbar::create(ctx, memory, &iid, out));
        }
        if crate::win32::progressdlg::is_class(clsid) {
            return Some(crate::win32::progressdlg::create(ctx, memory, &iid, out));
        }
        if clsid == CLSID_SHELL_LINK.as_slice() {
            return Some(create(ctx, memory, &iid, out));
        }
        Some(filedialog::create(ctx, memory, save, &iid, out))
    }

    fn ole_create(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], iid: u32, site: u64, out: u32) -> Option<u32> {
        // The WebBrowser control is OTW's own.
        if !crate::win32::webbrowser::is_web_browser(clsid) {
            return None;
        }
        let iid = memory.read_bytes(iid, 16).unwrap_or_default();
        Some(crate::win32::webbrowser::create(ctx, memory, 0, &iid, site, out))
    }

    fn named32_arg_count(&self, _dll: &str, name: &str) -> crate::win32::dlls::Answer<usize> {
        match name {
            "SHCreateItemFromParsingName" => Some(Some(4)),
            "SHGetIDListFromObject" => Some(Some(2)),
            "SHCreateShellItemArrayFromShellItem" => Some(Some(3)),
            _ => None,
        }
    }

    fn named32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, _dll: &str, name: &str, args: &[u32], _caller: u32) -> crate::win32::dlls::Answer<ApiOutcome> {
        // (A 64-bit program's pointers whole: above 4 GiB too.)
        let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
        if name == "SHGetIDListFromObject" {
            return Some(Some(ApiOutcome::new(crate::win32::itemlist::from_object(ctx, memory, w(0), w(1)), 2)));
        }
        if name == "SHCreateShellItemArrayFromShellItem" {
            return Some(Some(ApiOutcome::new(crate::win32::itemarray::from_item(ctx, memory, w(0), w(1), w(2)), 3)));
        }
        // (path, bind context, iid, out): a file-system shell item.
        if name != "SHCreateItemFromParsingName" {
            return None;
        }
        let path = String::from_utf16_lossy(&unicode::read_wstr_at(memory, w(0)));
        let iid = memory.read_bytes_at(w(2), 16).unwrap_or_default();
        Some(Some(ApiOutcome::new(crate::win32::filedialog::item_from_parsing_name(ctx, memory, &path, &iid, w(3)), 4)))
    }

    fn window_proc(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, proc_name: &str, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
        (proc_name == "OTW_ColorPanelProc").then(|| crate::win32::commdlg::color_panel_proc(ctx, memory, hwnd, msg, wparam, lparam))
    }

    fn dialog_command(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) -> bool {
        if !crate::win32::commdlg::is_color_dialog(ctx, dialog) {
            return crate::win32::progressdlg::command(ctx, dialog, id);
        }
        crate::win32::commdlg::color_command(ctx, memory, dialog, id, code);
        true
    }

    fn reset_for_process(&self, shared: &mut crate::win32::SharedState) {
        shared.ext.reset::<ColorDialog>();
        shared.ext.reset::<crate::win32::progressdlg::Dialogs>();
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_shells_objects_reach_it_through_the_dll_registry() {
        // The shell's objects register with the core (#401): a shell
        // link made by CoCreateInstance (OLE32's), its methods through
        // OLE32's table and the process image, the link in the leaf's
        // state; ChooseColorA and SHCreateItemFromParsingName by name.
        use crate::kernel::pe::ImportName;
        use crate::win32::nt6::testing::{call32, x86};
        let (ctx, mut m) = x86();
        // CoCreateInstance(CLSID_ShellLink, NULL, context, IID_IUnknown, &out).
        let _ = m.write_bytes(0x200, &CLSID_SHELL_LINK);
        let _ = m.write_bytes(0x300, &guid(0));
        assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CoCreateInstance", &[0x200, 0, 1, 0x300, 0x400]), 0);
        let object = m.read_u32(0x400).unwrap_or(0);
        assert_ne!(object, 0);
        assert_eq!(ctx.shared.borrow().ext.find::<ShellLinks>().map(|links| links.len()), Some(1), "the link, in the leaf's state");
        assert_eq!(crate::win32::arg_count("ole32.dll", &ImportName::ByName("ShellLinkW_Release".into())), Some(1));
        assert_eq!(crate::win32::arg_count("comdlg32.dll", &ImportName::ByName("ChooseColorA".into())), Some(1));
        assert_eq!(crate::win32::arg_count("SHELL32.dll", &ImportName::ByName("SHCreateItemFromParsingName".into())), Some(4));
        let entries = crate::win32::entry_points();
        for name in ["ShellLinkW_GetPath", "FileDialog_Release"] {
            assert!(entries.contains(&("OLE32.dll".to_owned(), name.to_owned())), "{name}");
        }
        // Not a color dialog: not the leaf's command.
        assert!(!crate::win32::dlls::registry::dialog_command(&ctx, &mut crate::kernel::memory::AsDyn(&mut m), 0x1234, 1, 0));
    }

    #[test]
    fn every_method_has_an_argument_count() {
        for name in SHELL_LINK_METHODS {
            assert!(arg_count(name).is_some(), "{name}");
        }
        assert_eq!(SHELL_LINK_METHODS.iter().filter(|n| n.starts_with("ShellLinkW_")).count(), 21);
        assert_eq!(SHELL_LINK_METHODS.iter().filter(|n| n.starts_with("PersistFile_")).count(), 9);
        assert_eq!(SHELL_LINK_METHODS.iter().filter(|n| n.starts_with("ShellLinkA_")).count(), 21);
    }

    #[test]
    fn the_icon_location_set_is_kept_and_saved() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let out = 0x7000;
        assert_eq!(create(&ctx, &mut memory, &IID_ISHELL_LINK_W, out), S_OK);
        let this = memory.read_u32(out).unwrap();
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        let path = 0x7100;
        memory.write_bytes(path, &crate::win32::nt6::testing::wide("C:\\Firefox\\firefox.exe"));
        assert_eq!(call(&mut memory, "ShellLinkW_SetPath", &[this, path]), S_OK);
        assert_eq!(call(&mut memory, "ShellLinkW_SetIconLocation", &[this, path, 1]), S_OK);
        let (buffer, index) = (0x7400, 0x7800);
        assert_eq!(call(&mut memory, "ShellLinkW_GetIconLocation", &[this, buffer, 260, index]), S_OK);
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, buffer)), "C:\\Firefox\\firefox.exe");
        assert_eq!(memory.read_u32(index), Some(1));
        // What Save writes: the location in the link.
        let object = this.wrapping_sub(scaled(&ctx, 0));
        let link = ctx.shared.borrow().ext.get::<ShellLinks>()[&object].link.clone();
        let saved = lnk::read(&lnk::write(&link)).unwrap();
        assert_eq!((saved.icon_location.as_str(), saved.icon_index), ("C:\\Firefox\\firefox.exe", 1));
    }

    /// #1829: SetShowCmd is kept and saved (the shortcut's target starts
    /// so); GetShowCmd says it, SW_SHOWNORMAL for any other.
    #[test]
    fn the_show_command_set_is_kept_and_saved() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let out = 0x7000;
        assert_eq!(create(&ctx, &mut memory, &IID_ISHELL_LINK_W, out), S_OK);
        let this = memory.read_u32(out).unwrap();
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        let object = this.wrapping_sub(scaled(&ctx, 0));
        memory.write_bytes(0x7100, &crate::win32::nt6::testing::wide("C:\\Apps\\a.exe"));
        assert_eq!(call(&mut memory, "ShellLinkW_SetPath", &[this, 0x7100]), S_OK);
        for (set, got) in [(3, 3), (7, 7), (1, 1), (5, 1)] {
            assert_eq!(call(&mut memory, "ShellLinkW_SetShowCmd", &[this, set]), S_OK);
            assert_eq!(call(&mut memory, "ShellLinkW_GetShowCmd", &[this, 0x7400]), S_OK);
            assert_eq!(memory.read_u32(0x7400), Some(got), "set {set}");
            let link = ctx.shared.borrow().ext.get::<ShellLinks>()[&object].link.clone();
            assert_eq!(lnk::read(&lnk::write(&link)).unwrap().show(), got);
        }
    }

    #[test]
    fn a_link_saved_through_ipersistfile_is_a_file_with_its_target_and_arguments() {
        // IrfanView's setup makes its Start Menu and desktop shortcuts so
        // (IShellLinkW, then its IPersistFile's Save with a W path): the
        // .lnk is on the drive under the name given, whole, and names the
        // program and its arguments; loaded again it gives them back.
        let drive = crate::win32::crt::TestDir::drive("shelllink-save").kept();
        let menu = "WINDOWS/Start Menu/Programs/IrfanView";
        std::fs::create_dir_all(drive.join(menu)).unwrap();
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let wide = crate::win32::nt6::testing::wide;
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        let (out, text, iid, buffer) = (0x7000, 0x7100, 0x7600, 0x7800);
        assert_eq!(create(&ctx, &mut memory, &IID_ISHELL_LINK_W, out), S_OK);
        let this = memory.read_u32(out).unwrap();
        memory.write_bytes(text, &wide("C:\\Program Files (x86)\\IrfanView\\i_view32.exe"));
        assert_eq!(call(&mut memory, "ShellLinkW_SetPath", &[this, text]), S_OK);
        memory.write_bytes(text, &wide("/thumbs"));
        assert_eq!(call(&mut memory, "ShellLinkW_SetArguments", &[this, text]), S_OK);
        memory.write_bytes(iid, &IID_IPERSIST_FILE);
        assert_eq!(call(&mut memory, "ShellLinkW_QueryInterface", &[this, iid, out]), S_OK);
        let file = memory.read_u32(out).unwrap();
        assert_ne!(file, this, "IPersistFile is an interface of its own");
        assert_eq!(call(&mut memory, "PersistFile_IsDirty", &[file]), S_OK);
        for name in ["IrfanView - Thumbnails.lnk", "Żółw 漢字.lnk"] {
            memory.write_bytes(text, &wide(&format!("C:\\WINDOWS\\Start Menu\\Programs\\IrfanView\\{name}")));
            assert_eq!(call(&mut memory, "PersistFile_Save", &[file, text, 1]), S_OK, "{name}");
            let saved = lnk::read(&std::fs::read(drive.join(menu).join(name)).unwrap()).unwrap();
            assert_eq!((saved.target.as_str(), saved.arguments.as_str()), ("C:\\Program Files (x86)\\IrfanView\\i_view32.exe", "/thumbs"), "{name}");
        }
        assert_eq!(call(&mut memory, "PersistFile_IsDirty", &[file]), S_FALSE, "saved");
        // A folder that is not there: no file, and the call says so.
        memory.write_bytes(text, &wide("C:\\WINDOWS\\Nowhere\\x.lnk"));
        assert_ne!(call(&mut memory, "PersistFile_Save", &[file, text, 1]), S_OK);
        // Another link object loads the file: the same target and arguments.
        assert_eq!(create(&ctx, &mut memory, &IID_IPERSIST_FILE, out), S_OK);
        let second = memory.read_u32(out).unwrap();
        memory.write_bytes(text, &wide("C:\\WINDOWS\\Start Menu\\Programs\\IrfanView\\IrfanView - Thumbnails.lnk"));
        assert_eq!(call(&mut memory, "PersistFile_Load", &[second, text, 0]), S_OK);
        memory.write_bytes(iid, &IID_ISHELL_LINK_W);
        assert_eq!(call(&mut memory, "PersistFile_QueryInterface", &[second, iid, out]), S_OK);
        let link = memory.read_u32(out).unwrap();
        assert_eq!(call(&mut memory, "ShellLinkW_GetPath", &[link, buffer, 260, 0, 0]), S_OK);
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, buffer)), "C:\\Program Files (x86)\\IrfanView\\i_view32.exe");
        assert_eq!(call(&mut memory, "ShellLinkW_GetArguments", &[link, buffer, 260]), S_OK);
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, buffer)), "/thumbs");
    }

    /// A 64-bit installer's strings, buffers, IIDs and out pointers on its
    /// heap above 4 GiB (#1667): read and written at their whole addresses.
    #[test]
    fn a_64_bit_programs_strings_and_outs_above_4_gib_are_used_whole() {
        use crate::win32::nt6::testing::High;
        use crate::win32::nt6::typeinfo::read_ptr;
        const TEXT: u64 = 0x2_0000_1000;
        const ANSI: u64 = 0x2_0000_1800;
        const BUFFER: u64 = 0x2_0000_2000;
        const IID_AT: u64 = 0x2_0000_3000;
        const OUT: u64 = 0x2_0000_4000;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        assert_eq!(create(&ctx, &mut m, &IID_ISHELL_LINK_W, 0x500), S_OK);
        let link = read_ptr(&mut m, 0x500);
        let call = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || dispatch(&ctx, m, name, &narrow)).unwrap().value
        };
        let _ = m.write_bytes_at(TEXT, &"C:\\Apps\\a.exe\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
        assert_eq!(call(&mut m, "ShellLinkW_SetPath", &[link, TEXT]), S_OK);
        assert_eq!(call(&mut m, "ShellLinkW_GetPath", &[link, BUFFER, 260, 0, 0]), S_OK);
        assert_eq!(crate::win32::nt6::typeinfo::wide_at(&mut m, BUFFER), "C:\\Apps\\a.exe");
        assert_eq!(call(&mut m, "ShellLinkW_GetShowCmd", &[link, OUT]), S_OK);
        assert_eq!(m.read_bytes_at(OUT, 4), Some(vec![1, 0, 0, 0]));
        let _ = m.write_bytes_at(IID_AT, &IID_ISHELL_LINK_A);
        assert_eq!(call(&mut m, "ShellLinkW_QueryInterface", &[link, IID_AT, OUT + 8]), S_OK);
        let ansi = read_ptr(&mut m, OUT + 8);
        assert_eq!(ansi, link + 16, "IShellLinkA, the third interface");
        let _ = m.write_bytes_at(ANSI, b"/x\0");
        assert_eq!(call(&mut m, "ShellLinkA_SetArguments", &[ansi, ANSI]), S_OK);
        assert_eq!(call(&mut m, "ShellLinkA_GetArguments", &[ansi, BUFFER + 0x400, 16]), S_OK);
        assert_eq!(m.read_bytes_at(BUFFER + 0x400, 3), Some(b"/x\0".to_vec()));
        assert_eq!(m.read_bytes(OUT as u32, 16), Some(vec![0; 16]), "nothing at the low halves");
    }
}
