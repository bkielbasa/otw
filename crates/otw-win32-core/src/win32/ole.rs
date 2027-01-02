//! OLE32 / OLEAUT32 / WINSPOOL and remaining COMDLG32 / SHELL32 entry points.
//!
//! There is no COM runtime in the VM. OLE initialisation, class-object and
//! drag-and-drop registration succeed so MFC applications start as ordinary
//! OLE servers and containers; embedding, linking, monikers and structured
//! storage report `E_NOTIMPL`, which MFC turns into graceful failures.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_INVALIDARG: u32 = 0x8007_0057;

/// OLE32 functions `nt6::olestg` serves although the leaf lists them.
const OLESTG: &[&str] = &["ReadClassStg", "WriteClassStg", "ReadClassStm", "WriteClassStm", "ReadFmtUserTypeStg", "WriteFmtUserTypeStg"];

fn ole32_args(name: &str) -> Option<usize> {
    Some(match name {
        "IMalloc_AddRef" | "IMalloc_Release" | "IMalloc_HeapMinimize" => 1,
        "IMalloc_Alloc" | "IMalloc_Free" | "IMalloc_GetSize" | "IMalloc_DidAlloc" => 2,
        "IMalloc_QueryInterface" | "IMalloc_Realloc" => 3,
        "Rot_AddRef" | "Rot_Release" => 1,
        "Rot_Revoke" | "Rot_IsRunning" | "Rot_EnumRunning" => 2,
        "Rot_QueryInterface" | "Rot_GetObject" | "Rot_NoteChangeTime" | "Rot_GetTimeOfLastChange" => 3,
        "Rot_Register" => 5,
        "DataObj_AddRef" | "DataObj_Release" | "EnumFmt_AddRef" | "EnumFmt_Release"
        | "EnumFmt_Reset" => 1,
        "DataObj_QueryGetData"
        | "DataObj_DUnadvise"
        | "DataObj_EnumDAdvise"
        | "EnumFmt_Skip"
        | "EnumFmt_Clone" => 2,
        "DataObj_QueryInterface"
        | "DataObj_GetData"
        | "DataObj_GetDataHere"
        | "DataObj_GetCanonicalFormatEtc"
        | "DataObj_EnumFormatEtc"
        | "EnumFmt_QueryInterface" => 3,
        "DataObj_SetData" | "EnumFmt_Next" => 4,
        "DataObj_DAdvise" => 5,
        "OleAdv_AddRef" | "OleAdv_Release" | "OleAdv_SendOnSave" | "OleAdv_SendOnClose" | "DataAdv_AddRef" | "DataAdv_Release" => 1,
        "OleAdv_Unadvise" | "OleAdv_EnumAdvise" | "OleAdv_SendOnRename" | "DataAdv_Unadvise" | "DataAdv_EnumAdvise" => 2,
        "OleAdv_QueryInterface" | "OleAdv_Advise" | "DataAdv_QueryInterface" => 3,
        "DataAdv_SendOnDataChange" => 4,
        "DataAdv_Advise" => 6,
        "CoFreeUnusedLibraries" | "OleFlushClipboard" | "OleUninitialize" | "CoUninitialize" => 0,
        "CoInitializeEx" => 2,
        "CoRevokeClassObject"
        | "CoTaskMemAlloc"
        | "CoTaskMemFree"
        | "CreateDataAdviseHolder"
        | "CreateOleAdviseHolder"
        | "OleDestroyMenuDescriptor"
        | "OleGetClipboard"
        | "OleInitialize"
        | "OleIsCurrentClipboard"
        | "OleRun"
        | "OleSetClipboard"
        | "ReleaseStgMedium"
        | "RevokeDragDrop"
        | "StgIsStorageFile"
        | "StgIsStorageILockBytes"
        | "CoInitialize" => 1,
        "CoDisconnectObject"
        | "CoGetMalloc"
        | "CoLoadLibrary"
        | "CoRegisterMessageFilter"
        | "CreateBindCtx"
        | "GetHGlobalFromILockBytes"
        | "GetHGlobalFromStream"
        | "GetRunningObjectTable"
        | "OleConvertIStorageToOLESTREAM"
        | "OleCreateMenuDescriptor"
        | "OleGetIconOfFile"
        | "ProgIDFromCLSID"
        | "RegisterDragDrop"
        | "StringFromCLSID"
        | "StringFromIID" => 2,
        "CoLockObjectExternal"
        | "CreateILockBytesOnHGlobal"
        | "CreateStreamOnHGlobal"
        | "OleConvertOLESTREAMToIStorage"
        | "OleGetIconOfClass"
        | "OleTranslateAccelerator"
        | "StringFromGUID2" => 3,
        "CreateDataCache"
        | "DoDragDrop"
        | "IsAccelerator"
        | "OleCreateDefaultHandler"
        | "OleDraw"
        | "OleMetafilePictFromIconAndLabel"
        | "StgCreateDocfile"
        | "StgCreateDocfileOnILockBytes"
        | "StgSetTimes" => 4,
        "CoCreateInstance"
        | "CoGetClassObject"
        | "CoRegisterClassObject"
        | "OleSetMenuDescriptor" => 5,
        "StgOpenStorage" | "StgOpenStorageOnILockBytes" => 6,
        "OleCreateLink" => 7,
        _ => return None,
    })
}

/// A BSTR of `bytes` bytes, copied from `source` unless it is NULL: the
/// length before it, two zero bytes after. (`source` whole: a 64-bit
/// program's text may be above 4 GiB, #2246.)
fn alloc_bstr(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, bytes: u32) -> u32 {
    let block = crate::win32::vmem::heap_alloc(ctx, memory, bytes.saturating_add(6)).unwrap_or(0);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_u32(block, bytes);
    if source != 0 {
        let data = memory.read_bytes_at(source, bytes as usize).unwrap_or_default();
        let _ = memory.write_bytes(block + 4, &data);
    } else {
        // (Zeroed in place: no copy of the program's size, #348.)
        let _ = memory.fill_bytes(block + 4, 0, bytes as usize);
    }
    let _ = memory.write_bytes(block + 4 + bytes, &[0, 0]);
    block + 4
}

/// A new BSTR holding `text` (0: out of memory), for SysFreeString to
/// free.
pub fn bstr_from(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let bstr = alloc_bstr(ctx, memory, 0, units.len() as u32);
    if bstr != 0 {
        let _ = memory.write_bytes(bstr, &units);
    }
    bstr
}

/// The references SysAddRefString added to each BSTR (beyond the one its
/// allocation is) and no free took away yet (#1636, #1683).
#[derive(Default)]
pub struct BstrReferences(std::collections::BTreeMap<u64, u32>);

/// SysAddRefString(bstr): one more reference (NULL: none kept).
pub fn bstr_add_ref(ctx: &ApiContext, bstr: u64) {
    if bstr != 0 {
        *ctx.shared.borrow_mut().ext.get_mut::<BstrReferences>().0.entry(bstr).or_insert(0) += 1;
    }
}

/// One reference of `bstr` let go: whether it was the last, the string to
/// be freed now. Every way a BSTR is let go of takes one reference away
/// on Windows, freeing it with the last (sa1609.c round bs1683, run
/// 51372467743: SysFreeString and SysReleaseString alike, a string with
/// two added references freed by the third SysFreeString, one added again
/// after a free kept; VariantClear, SysReAllocString's old string and
/// SafeArrayDestroy's elements too; the string's length and text left as
/// they were).
pub fn bstr_release(ctx: &ApiContext, bstr: u64) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let Some(refs) = shared.ext.find_mut::<BstrReferences>() else { return true };
    match refs.0.get_mut(&bstr) {
        Some(n) if *n > 1 => *n -= 1,
        Some(_) => {
            refs.0.remove(&bstr);
        }
        None => return true,
    }
    false
}

/// SysFreeString(bstr) and the frees like it: one reference let go, the
/// string freed with the last.
pub fn free_bstr(ctx: &ApiContext, bstr: u64) {
    if bstr >= 4 && bstr < 1 << 32 && bstr_release(ctx, bstr) {
        ctx.shared.borrow_mut().heap.free(bstr as u32 - 4);
    }
}

/// The length in characters of a NUL-terminated UTF-16 string.
fn wide_length(memory: &mut dyn GuestMemory, va: u64) -> usize {
    if va == 0 {
        return 0;
    }
    (0..1 << 20).take_while(|i| memory.read_bytes_at(va + 2 * i, 2).is_some_and(|b| b != [0, 0])).count()
}

/// The ordinals of OLEAUT32's string functions, for programs that import
/// them by name (64-bit ones do).
fn oleaut32_ordinal(name: &str) -> Option<u16> {
    Some(match name {
        "SysAllocString" => 2,
        "SysReAllocString" => 3,
        "SysAllocStringLen" => 4,
        "SysReAllocStringLen" => 5,
        "SysFreeString" => 6,
        "SysStringLen" => 7,
        "SysStringByteLen" => 149,
        "SysAllocStringByteLen" => 150,
        "VariantInit" => 8,
        "VariantClear" => 9,
        "GetErrorInfo" => 200,
        "SetErrorInfo" => 201,
        "RegisterActiveObject" => 33,
        "RevokeActiveObject" => 34,
        "GetActiveObject" => 35,
        _ => return None,
    })
}

/// OLEAUT32's exports that OTW has by name only (the type library
/// functions, `nt6::typelib`; OleLoadPicturePath), by their ordinals in
/// Windows' oleaut32.dll. Programs import them by ordinal too: LibreOffice's
/// spsupp_x86.dll and spsupp_x64.dll import LoadTypeLib as #161 (#681).
pub fn oleaut32_ordinal_name(ordinal: u16) -> Option<&'static str> {
    Some(match ordinal {
        161 => "LoadTypeLib",
        162 => "LoadRegTypeLib",
        163 => "RegisterTypeLib",
        164 => "QueryPathOfRegTypeLib",
        183 => "LoadTypeLibEx",
        186 => "UnRegisterTypeLib",
        424 => "OleLoadPicturePath",
        442 => "RegisterTypeLibForUser",
        443 => "UnRegisterTypeLibForUser",
        _ => return None,
    })
}

/// The import as OTW looks it up: one of OLEAUT32's imported by an
/// ordinal [`oleaut32_ordinal_name`] knows becomes the import of its name
/// (in 32- and 64-bit processes alike), as does one of SHELL32's named
/// exports imported by its ordinal ([`crate::win32::shell::named_export`]);
/// any other, as it is.
pub fn import_as_named<'a>(dll: &str, name: &'a ImportName) -> &'a ImportName {
    if let ImportName::Ordinal(ordinal) = name {
        if let Some(named) = crate::win32::shell::named_export(dll, *ordinal) {
            return ImportName::named(named);
        }
        // UxTheme's named functions uxtheme.lib imports by ordinal (#2069).
        if let Some(named) = crate::win32::dlls::registry::named_ordinal(dll, *ordinal) {
            return ImportName::named(named);
        }
    }
    // NTDLL's Zw names are its Nt functions (#2255).
    if let Some(nt) = crate::win32::zwnames::nt_import(name) {
        return nt;
    }
    match name {
        ImportName::Ordinal(ordinal) if dll.eq_ignore_ascii_case("oleaut32.dll") => {
            match oleaut32_ordinal_name(*ordinal) {
                Some(named) => ImportName::named(named),
                None => name,
            }
        }
        // SHELL32's named exports that have ordinals of their own
        // (`api1906.c` `ord-*`): qBittorrent 5.3.1 imports
        // SHDefExtractIconW as ordinal 6 (#1906).
        ImportName::Ordinal(3) if dll.eq_ignore_ascii_case("shell32.dll") => ImportName::named("SHDefExtractIconA"),
        ImportName::Ordinal(6) if dll.eq_ignore_ascii_case("shell32.dll") => ImportName::named("SHDefExtractIconW"),
        // SHLWAPI's ParseURL, which programs import by ordinal (#2477).
        ImportName::Ordinal(1) if dll.eq_ignore_ascii_case("shlwapi.dll") => ImportName::named("ParseURLA"),
        ImportName::Ordinal(2) if dll.eq_ignore_ascii_case("shlwapi.dll") => ImportName::named("ParseURLW"),
        _ => name,
    }
}

/// [`import_as_named`] for a program of one width: the graphics DLLs' and
/// WINSPOOL's functions too, whose ordinals may differ between the 32-bit
/// (`pe32`) and the 64-bit DLL (#2714).
pub fn import_of_width<'a>(dll: &str, name: &'a ImportName, pe32: bool) -> &'a ImportName {
    if let ImportName::Ordinal(ordinal) = name {
        if let Some(named) = crate::win32::system_exports::named_at(dll, *ordinal, pe32) {
            return ImportName::named(named);
        }
    }
    import_as_named(dll, name)
}

fn oleaut32_args(ordinal: u16) -> Option<usize> {
    Some(match ordinal {
        2 | 6 | 7 | 8 | 9 | 16 | 17 | 18 | 21 | 22 | 24 | 37 | 38 | 39 | 149 => 1,
        3 | 4 | 10 | 11 | 23 | 27 | 34 | 36 | 40 | 150 | 200 | 201 => 2,
        5 | 15 | 19 | 20 | 25 | 26 | 31 | 35 => 3,
        12 | 29 | 32 | 33 => 4,
        28 => 5,
        283..=285 => 3,
        286 => 2,
        30 => 8,
        _ => return None,
    })
}

/// The process-wide task allocator object: one vtable pointer followed by
/// the vtable of Rust-backed IMalloc methods.
fn malloc_object(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let existing = ctx.shared.borrow().imalloc;
    if existing != 0 {
        return existing;
    }
    let block = ctx
        .shared
        .borrow_mut()
        .heap
        .alloc(4 + 4 * crate::win32::BUILTIN_COM.len() as u32)
        .unwrap_or(0);
    if block == 0 {
        return 0;
    }
    crate::win32::set_vtable(ctx, memory, block, crate::win32::BUILTIN_COM);
    ctx.shared.borrow_mut().imalloc = block;
    block
}

/// Build a COM object whose vtable is every BUILTIN_COM method with the
/// given prefix, followed by `extra` bytes of instance data (at
/// [`instance`]; vtable entries are pointers, 64-bit in a 64-bit process).
pub(crate) fn com_object(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    prefix: &str,
    extra: u32,
) -> u32 {
    com_object_of(ctx, memory, crate::win32::BUILTIN_COM, prefix, extra)
}

/// [`com_object`] with the methods named `prefix*` in `table` (another
/// leaf's list, named in [`crate::win32::entry_points`] too).
pub(crate) fn com_object_of(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    table: &[&str],
    prefix: &str,
    extra: u32,
) -> u32 {
    let methods: Vec<&str> = table
        .iter()
        .copied()
        .filter(|name| name.starts_with(prefix))
        .collect();
    let size = memory.ptr_size();
    let block = ctx
        .shared
        .borrow_mut()
        .heap
        .alloc(size + extra + size * methods.len() as u32)
        .unwrap_or(0);
    if block == 0 {
        return 0;
    }
    let vtable = block + size + extra;
    let _ = memory.write_ptr(block, u64::from(vtable));
    for (index, name) in methods.iter().enumerate() {
        let _ = memory.write_ptr(vtable + index as u32 * size, u64::from(ctx.builtin_proc(name)));
    }
    block
}

/// Where a [`com_object`]'s instance data starts: after its vtable
/// pointer.
fn instance(memory: &dyn GuestMemory, object: u32) -> u32 {
    object + memory.ptr_size()
}

/// IOleAdviseHolder and IDataAdviseHolder (CreateOleAdviseHolder,
/// CreateDataAdviseHolder): the sinks an OLE object or a data object
/// tells of a change. VLC's ActiveX control makes one of each and calls
/// them as it goes away (`_p_advise_holder->SendOnClose()`): without them
/// it read a null pointer when released (#603).
#[derive(Default)]
struct AdviseHolders {
    /// The last cookie handed out.
    last: u32,
    /// By holder: its connections.
    holders: std::collections::HashMap<u32, Vec<Connection>>,
}

/// One sink: its cookie, and for a data holder the FORMATETC asked for
/// (its bytes, the target device left out) and the ADVF flags.
struct Connection {
    cookie: u32,
    /// The program's IAdviseSink, whole (a 64-bit program's may be above
    /// 4 GiB, #1652).
    sink: u64,
    format: Vec<u8>,
    advf: u32,
}

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const OLE_E_NOCONNECTION: u32 = 0x8004_0004;
const OLE_E_ADVISENOTSUPPORTED: u32 = 0x8004_0003;
const ADVF_NODATA: u32 = 1;
const ADVF_ONLYONCE: u32 = 4;
const ADVF_PRIMEFIRST: u32 = 2;
// IAdviseSink: OnDataChange, OnViewChange, OnRename, OnSave, OnClose.
const SINK_ON_DATA_CHANGE: u32 = 3;
const SINK_ON_RENAME: u32 = 5;
const SINK_ON_SAVE: u32 = 6;
const SINK_ON_CLOSE: u32 = 7;

/// A method of an advise holder: `method` without its prefix, `args[0]`
/// the holder (OTW's), the arguments whole: a 64-bit program's sinks, data
/// objects, monikers, IIDs and out pointers may be above 4 GiB (#1652).
fn advise_holder(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, args: &[u64]) -> u32 {
    use crate::win32::clipboard::com_call_wide;
    use crate::win32::nt6::typeinfo::write_ptr;
    let this = args[0] as u32;
    let count = instance(memory, this);
    let sinks = |ctx: &ApiContext| -> Vec<u64> {
        ctx.shared.borrow_mut().ext.get_mut::<AdviseHolders>().holders.get(&this).map_or_else(Vec::new, |c| c.iter().map(|c| c.sink).collect())
    };
    match method {
        "QueryInterface" => {
            // IUnknown, or the holder's own interface: IOleAdviseHolder
            // {00000111-...}, IDataAdviseHolder {00000110-...}.
            let iid = memory.read_bytes_at(args[1], 16).unwrap_or_default();
            let own = memory.read_u32(count + 4).unwrap_or(0x111) as u16;
            let mut wanted = IID_IUNKNOWN;
            wanted[0..2].copy_from_slice(&own.to_le_bytes());
            let found = iid == IID_IUNKNOWN || iid == wanted;
            if args[2] != 0 {
                write_ptr(memory, args[2], if found { u64::from(this) } else { 0 }); // guard: values (`args` are whole here)
            }
            if found {
                let refs = memory.read_u32(count).unwrap_or(0) + 1;
                let _ = memory.write_u32(count, refs);
                S_OK
            } else {
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            let refs = memory.read_u32(count).unwrap_or(0) + 1;
            let _ = memory.write_u32(count, refs);
            refs
        }
        "Release" => {
            let refs = memory.read_u32(count).unwrap_or(1).saturating_sub(1);
            let _ = memory.write_u32(count, refs);
            if refs == 0 {
                // Gone: the sinks it held let go of.
                let connections = ctx.shared.borrow_mut().ext.get_mut::<AdviseHolders>().holders.remove(&this).unwrap_or_default();
                for connection in connections {
                    com_call_wide(memory, connection.sink, 2, &[]);
                }
                ctx.shared.borrow_mut().heap.free(this);
            }
            refs
        }
        "Advise" => {
            // IOleAdviseHolder::Advise(sink, cookie);
            // IDataAdviseHolder::Advise(data object, FORMATETC, advf, sink, cookie).
            let data = args.len() == 6;
            let (sink, cookie_out) = if data { (args[4], args[5]) } else { (args[1], args[2]) };
            let write_cookie = |memory: &mut dyn GuestMemory, cookie: u32| {
                if cookie_out != 0 {
                    let _ = memory.write_bytes_at(cookie_out, &cookie.to_le_bytes());
                }
            };
            write_cookie(memory, 0);
            if sink == 0 || (data && args[2] == 0) {
                return E_INVALIDARG;
            }
            let layout = crate::win32::clipboard::OleLayout::of(memory);
            let mut format = if data { memory.read_bytes_at(args[2], layout.formatetc_size() as usize).unwrap_or_default() } else { Vec::new() };
            if data && format.len() == layout.formatetc_size() as usize {
                // Its target device is the caller's: not kept.
                let at = if layout.x64 { 8 } else { 4 };
                format[at..at + memory.ptr_size() as usize].fill(0);
            }
            let advf = if data { args[3] as u32 } else { 0 };
            com_call_wide(memory, sink, 1, &[]);
            let cookie = {
                let mut shared = ctx.shared.borrow_mut();
                let holders = shared.ext.get_mut::<AdviseHolders>();
                holders.last += 1;
                let cookie = holders.last;
                holders.holders.entry(this).or_default().push(Connection { cookie, sink, format, advf });
                cookie
            };
            write_cookie(memory, cookie);
            // ADVF_PRIMEFIRST: told at once.
            if data && advf & ADVF_PRIMEFIRST != 0 {
                send_data_change(ctx, memory, this, args[1], Some(cookie));
            }
            S_OK
        }
        "Unadvise" => {
            let removed = {
                let mut shared = ctx.shared.borrow_mut();
                let connections = shared.ext.get_mut::<AdviseHolders>().holders.entry(this).or_default();
                connections.iter().position(|c| u64::from(c.cookie) == args[1]).map(|at| connections.remove(at))
            };
            match removed {
                Some(connection) => {
                    com_call_wide(memory, connection.sink, 2, &[]);
                    S_OK
                }
                None => OLE_E_NOCONNECTION,
            }
        }
        "EnumAdvise" => {
            if args[1] != 0 {
                write_ptr(memory, args[1], 0); // guard: values (`args` are whole here)
            }
            E_NOTIMPL
        }
        "SendOnRename" | "SendOnSave" | "SendOnClose" => {
            // (OnRename's moniker whole.)
            let (index, extra) = match method {
                "SendOnRename" => (SINK_ON_RENAME, vec![args[1]]),
                "SendOnSave" => (SINK_ON_SAVE, vec![]),
                _ => (SINK_ON_CLOSE, vec![]),
            };
            for sink in sinks(ctx) {
                com_call_wide(memory, sink, index, &extra);
            }
            S_OK
        }
        "SendOnDataChange" => {
            if args[1] == 0 {
                return E_INVALIDARG;
            }
            send_data_change(ctx, memory, this, args[1], None);
            S_OK
        }
        _ => OLE_E_ADVISENOTSUPPORTED,
    }
}

/// IDataAdviseHolder: each sink (or the one `only`) told of the data
/// object's change: OnDataChange(FORMATETC, STGMEDIUM), the medium the
/// data object's GetData gives unless the sink asked for none
/// (ADVF_NODATA). ADVF_ONLYONCE: told once, then let go of.
/// The data object and the sinks whole (#1652).
fn send_data_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, data_object: u64, only: Option<u32>) {
    use crate::win32::clipboard::com_call;
    let connections: Vec<(u32, u64, Vec<u8>, u32)> = ctx
        .shared
        .borrow_mut()
        .ext
        .get_mut::<AdviseHolders>()
        .holders
        .get(&this)
        .map_or_else(Vec::new, |c| c.iter().filter(|c| only.map_or(true, |cookie| cookie == c.cookie)).map(|c| (c.cookie, c.sink, c.format.clone(), c.advf)).collect());
    let medium_size = 3 * memory.ptr_size();
    for (cookie, sink, format, advf) in connections {
        let block = ctx.shared.borrow_mut().heap.alloc(format.len() as u32 + medium_size).unwrap_or(0);
        if block == 0 {
            return;
        }
        let medium = block + format.len() as u32;
        let _ = memory.write_bytes(block, &format);
        let _ = memory.write_bytes(medium, &vec![0; medium_size as usize]);
        let got = advf & ADVF_NODATA == 0
            && com_call(memory, data_object, 3, &[block, medium]).is_some_and(|hr| hr == S_OK);
        com_call(memory, sink, SINK_ON_DATA_CHANGE, &[block, medium]);
        if got {
            crate::win32::clipboard::release_medium(ctx, memory, medium);
        }
        ctx.shared.borrow_mut().heap.free(block);
        if advf & ADVF_ONLYONCE != 0 {
            advise_holder(ctx, memory, "Unadvise", &[u64::from(this), u64::from(cookie)]);
        }
    }
}

/// The IDataObject handed out by OleGetClipboard (one per process).
fn data_object(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let existing = ctx.shared.borrow().clipboard_object;
    if existing != 0 {
        return existing;
    }
    let object = com_object(ctx, memory, "DataObj_", 0);
    ctx.shared.borrow_mut().clipboard_object = object;
    object
}

/// An IEnumFORMATETC over `formats`: instance data is the cursor, count
/// and the format list.
pub(crate) fn format_enumerator(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    formats: &[u32],
    index: u32,
) -> u32 {
    let formats = &formats[..formats.len().min(32)];
    let object = com_object(ctx, memory, "EnumFmt_", 8 + 4 * 32);
    if object == 0 {
        return 0;
    }
    let data = instance(memory, object);
    let _ = memory.write_u32(data, index);
    let _ = memory.write_u32(data + 4, formats.len() as u32);
    for (i, cf) in formats.iter().enumerate() {
        let _ = memory.write_u32(data + 8 + i as u32 * 4, *cf);
    }
    object
}

pub fn arg_count(dll: &str, name: &ImportName) -> Option<usize> {
    // On the stack: looked at on every system call (#390).
    let dll = crate::win32::AsciiLower::new(dll);
    // The leaves' COM objects' methods and functions first (sound's, the
    // shell's, ...): each family's names are its own.
    if let ImportName::ByName(name) = name {
        // The class and CompObj functions of any storage or stream, the
        // program's own too (`nt6::olestg`, #1624), before the leaf's.
        if dll.as_str() == "ole32.dll" && OLESTG.contains(&name.as_str()) {
            return None;
        }
        if let Some(count) = crate::win32::dlls::registry::ole_arg_count(dll.as_str(), name) {
            return Some(count);
        }
    }
    match (dll.as_str(), name) {
        ("ole32.dll", ImportName::ByName(name)) => crate::win32::shellfolder::arg_count(name)
            .or_else(|| crate::win32::dragdrop::data_arg_count(name))
            .or_else(|| crate::win32::dragdrop::helper_arg_count(name))
            .or_else(|| crate::win32::com::arg_count(name))
            .or_else(|| ole32_args(name)),
        ("oleaut32.dll", ImportName::Ordinal(ordinal)) => oleaut32_args(*ordinal),
        ("oleaut32.dll", ImportName::ByName(name)) => oleaut32_ordinal(name).and_then(oleaut32_args),
        ("winspool.drv", ImportName::ByName(name)) => match name.as_str() {
            "ClosePrinter" => Some(1),
            "GetDefaultPrinterA" => Some(2),
            "EnumPrintersA" => Some(7),
            "OpenPrinterA" => Some(3),
            "DocumentPropertiesA" | "GetJobA" => Some(6),
            "GetPrinterA" | "DeviceCapabilitiesA" => Some(5),
            _ => None,
        },
        ("comdlg32.dll", ImportName::ByName(name)) => match name.as_str() {
            "ChooseColorA" => Some(1),
            _ => None,
        },
        _ => None,
    }
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &ImportName,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(dll, name)?;
    if args.len() < count {
        return None;
    }
    if let ImportName::ByName(text) = name {
        if let Some(ordinal) = oleaut32_ordinal(text).filter(|_| dll.eq_ignore_ascii_case("oleaut32.dll")) {
            return dispatch(ctx, memory, dll, &ImportName::Ordinal(ordinal), args);
        }
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    // The arguments whole: a 64-bit program's objects and out pointers may
    // be above 4 GiB (#1652, #1653). (Its DWORDs are `args`'.)
    let w = crate::win32::x64::whole_args(ctx, &args[..count]);
    // A pointer-sized result (an interface pointer, a handle) and a 32-bit
    // one, at the out pointer's whole address.
    fn out(memory: &mut dyn GuestMemory, va: impl Into<u64>, value: u32) {
        let va = va.into();
        if va != 0 {
            crate::win32::nt6::typeinfo::write_ptr(memory, va, u64::from(value));
        }
    }
    fn out32(memory: &mut dyn GuestMemory, va: impl Into<u64>, value: u32) {
        let va = va.into();
        if va != 0 {
            let _ = memory.write_bytes_at(va, &value.to_le_bytes());
        }
    }
    match name {
        ImportName::Ordinal(ordinal) => match ordinal {
            // GetErrorInfo(reserved, &info) and SetErrorInfo(reserved,
            // info): the thread's error object (`nt6::com`, #2683, #2721).
            200 | 201 => {
                let named = if *ordinal == 200 { "GetErrorInfo" } else { "SetErrorInfo" };
                crate::win32::nt6::call(ctx, memory, named, &w).map(|outcome| ApiOutcome::new(outcome.value, count))
            }
            // RegisterActiveObject(object, clsid, flags, &cookie),
            // RevokeActiveObject(cookie, reserved), GetActiveObject(clsid,
            // reserved, &object): the running object table's (#1794).
            33 => ok(crate::win32::nt6::rot::register_active(ctx, memory, w[0], w[1], u64::from(args[2]), w[3]) as u32),
            34 => ok(crate::win32::nt6::rot::revoke_active(ctx, memory, args[0]) as u32),
            // (0 when the thread came off the CPU: the call is made again.)
            35 => ok(crate::win32::nt6::rot::get_active(ctx, memory, w[0], w[2]).unwrap_or(0) as u32),
            // DispGetParam, DispGetIDsOfNames, DispInvoke,
            // CreateDispTypeInfo, CreateStdDispatch: through the type
            // description (`nt6::typeinfo`, #603, #624).
            28..=32 => {
                let named = match ordinal {
                    28 => "DispGetParam",
                    29 => "DispGetIDsOfNames",
                    30 => "DispInvoke",
                    31 => "CreateDispTypeInfo",
                    _ => "CreateStdDispatch",
                };
                let wide: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
                crate::win32::nt6::call(ctx, memory, named, &wide).map(|outcome| ApiOutcome::new(outcome.value, count))
            }
            // BSTR_UserSize, BSTR_UserMarshal, BSTR_UserUnmarshal (flags,
            // size or buffer, &BSTR), BSTR_UserFree: what proxy/stub DLLs
            // import to marshal strings; nothing is marshalled (`rpcrt4`).
            283..=285 => ok(args[1]),
            286 => ok(0),
            2 | 4 => {
                // SysAllocString(Len): length-prefixed wide string.
                let length = if *ordinal == 4 { args[1] } else { wide_length(memory, w[0]) as u32 };
                ok(alloc_bstr(ctx, memory, w[0], length.saturating_mul(2)))
            }
            // SysFreeString: one reference let go (#1683).
            6 => {
                free_bstr(ctx, w[0]);
                ok(0)
            }
            // SysStringLen, SysStringByteLen
            7 | 149 => {
                let bytes = if w[0] == 0 { 0 } else { memory.read_u32_at(w[0].wrapping_sub(4)).unwrap_or(0) };
                ok(if *ordinal == 7 { bytes / 2 } else { bytes })
            }
            // SysAllocStringByteLen(bytes or NULL, length in bytes)
            150 => ok(alloc_bstr(ctx, memory, w[0], args[1])),
            // SysReAllocString(&bstr, text), SysReAllocStringLen(&bstr,
            // text, length): a new string in place of the old.
            3 | 5 => {
                let length = if *ordinal == 5 { args[2] } else { wide_length(memory, w[1]) as u32 };
                let new = alloc_bstr(ctx, memory, w[1], length.saturating_mul(2));
                if new == 0 {
                    return ok(0);
                }
                // (The BSTR's pointer of the process's width, at the whole
                // address: a 64-bit program's may be above 4 GiB, #1653.)
                let old = crate::win32::nt6::typeinfo::read_ptr(memory, w[0]);
                free_bstr(ctx, old);
                crate::win32::nt6::typeinfo::write_ptr(memory, w[0], u64::from(new));
                ok(1)
            }
            8 => {
                let _ = memory.write_bytes_at(w[0], &[0u8; 16]);
                ok(0)
            }
            // VariantClear: what the VARIANT holds let go of (a BSTR freed,
            // an interface released through its whole vtable and Release,
            // #1653), then VT_EMPTY; the VARIANT at its whole address.
            9 => {
                let kind = memory.read_bytes_at(w[0], 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
                let value = crate::win32::nt6::typeinfo::read_ptr(memory, w[0] + 8);
                match kind {
                    8 => free_bstr(ctx, value),
                    9 | 13 if value != 0 => {
                        let _ = crate::win32::clipboard::com_call_wide(memory, value, 2, &[]);
                    }
                    _ => {}
                }
                let _ = memory.write_bytes_at(w[0], &[0u8; 2]);
                ok(S_OK)
            }
            _ => ok(E_NOTIMPL),
        },
        ImportName::ByName(name) => {
            let lower = dll.to_ascii_lowercase();
            // The leaves' COM objects' methods (`registry::ole_arg_count`).
            if let Some(outcome) = crate::win32::dlls::registry::ole_call(ctx, &mut *memory, &lower, name, args, count) {
                return outcome;
            }
            if lower == "ole32.dll" && crate::win32::shellfolder::arg_count(name).is_some() {
                return crate::win32::shellfolder::dispatch(ctx, memory, name, args);
            }
            if lower == "ole32.dll" && crate::win32::com::arg_count(name).is_some() {
                return crate::win32::com::dispatch(ctx, memory, name, args);
            }
            if lower == "winspool.drv" {
                // The printer (#644).
                return ok(crate::win32::gdi::printer::winspool(ctx, memory, name, args).unwrap_or(0));
            }
            if lower == "comdlg32.dll" {
                return ok(0);
            }
            match name.as_str() {
                "IMalloc_QueryInterface" => {
                    out(memory, w[2], args[0]);
                    ok(S_OK)
                }
                "IMalloc_AddRef" | "IMalloc_Release" => ok(1),
                "IMalloc_HeapMinimize" => ok(0),
                "IMalloc_Alloc" => ok(crate::win32::vmem::heap_alloc(ctx, memory, args[1]).unwrap_or(0)),
                // (A block of OTW's heap is below 4 GiB: a pointer above
                // is none, though its low half may be one, #2028.)
                "IMalloc_Free" => {
                    if let Ok(block @ 1..) = u32::try_from(w[1]) {
                        ctx.shared.borrow_mut().heap.free(block);
                    }
                    ok(0)
                }
                "IMalloc_GetSize" => ok(u32::try_from(w[1]).ok().and_then(|block| ctx.shared.borrow().heap.size_of(block)).unwrap_or(u32::MAX)),
                "IMalloc_DidAlloc" => ok(u32::try_from(w[1]).ok().and_then(|block| ctx.shared.borrow().heap.size_of(block)).is_some() as u32),
                "IMalloc_Realloc" => {
                    // (realloc's own whole arguments: a pointer above
                    // 4 GiB is none of the heap's blocks there, #2028.)
                    let Ok(block) = u32::try_from(w[1]) else {
                        return ok(0);
                    };
                    if block == 0 {
                        return ok(crate::win32::vmem::heap_alloc(ctx, memory, args[2]).unwrap_or(0));
                    }
                    if args[2] == 0 {
                        ctx.shared.borrow_mut().heap.free(block);
                        return ok(0);
                    }
                    let old_size = ctx.shared.borrow().heap.size_of(block).unwrap_or(0);
                    if ctx.shared.borrow().heap.resize_in_place(block, args[2]) {
                        return ok(block);
                    }
                    let address = crate::win32::vmem::heap_alloc(ctx, memory, args[2]).unwrap_or(0);
                    if address != 0 {
                        if let Some(bytes) = memory.read_bytes(block, old_size.min(args[2]) as usize) {
                            let _ = memory.write_bytes(address, &bytes);
                        }
                        ctx.shared.borrow_mut().heap.free(block);
                    }
                    ok(address)
                }
                "Rot_QueryInterface" => {
                    // Every interface request is answered by the object itself.
                    out(memory, w[2], args[0]);
                    ok(S_OK)
                }
                "Rot_AddRef" | "Rot_Release" => ok(1),
                // The session's table (`nt6::rot`, #1794).
                _ if name.starts_with("Rot_") => ok(crate::win32::nt6::rot::method(ctx, memory, name, &w).unwrap_or(u64::from(E_NOTIMPL)) as u32),
                "GetRunningObjectTable" => {
                    let existing = ctx.shared.borrow().rot;
                    let object = if existing != 0 {
                        existing
                    } else {
                        com_object(ctx, memory, "Rot_", 0)
                    };
                    ctx.shared.borrow_mut().rot = object;
                    out(memory, w[1], object);
                    ok(if object == 0 { E_OUTOFMEMORY } else { S_OK })
                }
                "OleSetClipboard" => {
                    crate::win32::clipboard::ole_set(ctx, memory, w[0]);
                    ok(S_OK)
                }
                "OleGetClipboard" => {
                    let object = data_object(ctx, memory);
                    out(memory, w[0], object);
                    ok(if object == 0 { E_OUTOFMEMORY } else { S_OK })
                }
                "OleIsCurrentClipboard" => {
                    // (Not if another process changed it since.)
                    crate::win32::clipboard::sync(ctx, memory);
                    let source = ctx.shared.borrow().clipboard.ole_source;
                    ok(if w[0] != 0 && w[0] == source {
                        S_OK
                    } else {
                        S_FALSE
                    })
                }
                "OleFlushClipboard" => {
                    // What is still promised is rendered, the object let go.
                    crate::win32::clipboard::ole_flush(ctx, memory);
                    ok(S_OK)
                }
                "ReleaseStgMedium" => {
                    crate::win32::clipboard::release_medium(ctx, memory, w[0]);
                    ok(0)
                }
                // Itself, and nothing it is not: CoMarshalInterface asks
                // for IMarshal, and took the clipboard's data object at
                // its word (LibreOffice hands it to another thread for
                // each paste, #2953).
                "DataObj_QueryInterface" | "EnumFmt_QueryInterface" => {
                    // IDataObject, IEnumFORMATETC.
                    let mut own = IID_IUNKNOWN;
                    own[0..2].copy_from_slice(&if name == "DataObj_QueryInterface" { [0x0E, 1] } else { [0x03, 1] });
                    let iid = memory.read_bytes_at(w[1], 16).unwrap_or_default();
                    let found = iid == IID_IUNKNOWN || iid == own;
                    out(memory, w[2], if found { args[0] } else { 0 });
                    ok(if found { S_OK } else { E_NOINTERFACE })
                }
                "DataObj_AddRef" | "DataObj_Release" | "EnumFmt_AddRef" | "EnumFmt_Release" => {
                    ok(1)
                }
                "DataObj_GetData" | "DataObj_QueryGetData" => {
                    let layout = crate::win32::clipboard::OleLayout::of(memory);
                    let (cf, tymed) = layout.read_formatetc_at(memory, w[1]);
                    let want = crate::win32::clipboard::tymed_of(cf);
                    let query = name == "DataObj_QueryGetData";
                    if !crate::win32::clipboard::is_available(ctx, memory, cf) {
                        // (QueryGetData: DV_E_CLIPFORMAT; GetData:
                        // DV_E_FORMATETC, as Windows answers, #658.)
                        return ok(if query { 0x8004_006A } else { 0x8004_0064 });
                    }
                    // QueryGetData asks only for the format: a metafile
                    // asked for in global memory is "there" though
                    // GetData refuses that medium (DV_E_TYMED), as on
                    // Windows (#658).
                    if query {
                        return ok(S_OK);
                    }
                    if tymed & want == 0 {
                        return ok(0x8004_0069); // DV_E_TYMED
                    }
                    match crate::win32::clipboard::render(ctx, memory, cf) {
                        Some(handle) => {
                            layout.write_medium_at(memory, w[2], want, handle);
                            ok(S_OK)
                        }
                        None => ok(0x8004_0064),
                    }
                }
                "DataObj_GetCanonicalFormatEtc" => {
                    if w[2] != 0 {
                        let size = crate::win32::clipboard::OleLayout::of(memory).formatetc_size();
                        if let Some(bytes) = memory.read_bytes_at(w[1], size as usize) {
                            let _ = memory.write_bytes_at(w[2], &bytes);
                            // No target device.
                            let device = w[2] + u64::from(memory.ptr_size());
                            crate::win32::nt6::typeinfo::write_ptr(memory, device, 0);
                        }
                    }
                    ok(0x0004_0130) // DATA_S_SAMEFORMATETC
                }
                "DataObj_GetDataHere" | "DataObj_SetData" => ok(E_NOTIMPL),
                "DataObj_DAdvise" | "DataObj_DUnadvise" | "DataObj_EnumDAdvise" => ok(0x8004_0003),
                "DataObj_EnumFormatEtc" => {
                    if args[1] != 1 {
                        out(memory, w[2], 0);
                        return ok(E_NOTIMPL);
                    }
                    let formats = crate::win32::clipboard::available_formats(ctx, memory);
                    let object = format_enumerator(ctx, memory, &formats, 0);
                    out(memory, w[2], object);
                    ok(if object == 0 { E_OUTOFMEMORY } else { S_OK })
                }
                "EnumFmt_Next" => {
                    let layout = crate::win32::clipboard::OleLayout::of(memory);
                    let data = instance(memory, args[0]);
                    let (index, count) = (
                        memory.read_u32(data).unwrap_or(0),
                        memory.read_u32(data + 4).unwrap_or(0),
                    );
                    let mut fetched = 0;
                    while fetched < args[1] && index + fetched < count {
                        let cf = memory
                            .read_u32(data + 8 + (index + fetched) * 4)
                            .unwrap_or(0);
                        let tymed = crate::win32::clipboard::tymed_of(cf);
                        let entry = layout.formatetc(cf, tymed);
                        let _ = memory.write_bytes_at(w[2] + u64::from(fetched * layout.formatetc_size()), &entry);
                        fetched += 1;
                    }
                    let _ = memory.write_u32(data, index + fetched);
                    out32(memory, w[3], fetched);
                    ok(if fetched == args[1] { S_OK } else { S_FALSE })
                }
                "EnumFmt_Skip" => {
                    let data = instance(memory, args[0]);
                    let (index, count) = (
                        memory.read_u32(data).unwrap_or(0),
                        memory.read_u32(data + 4).unwrap_or(0),
                    );
                    let next = (index + args[1]).min(count);
                    let _ = memory.write_u32(data, next);
                    ok(if index + args[1] <= count {
                        S_OK
                    } else {
                        S_FALSE
                    })
                }
                "EnumFmt_Reset" => {
                    let data = instance(memory, args[0]);
                    let _ = memory.write_u32(data, 0);
                    ok(S_OK)
                }
                "EnumFmt_Clone" => {
                    let data = instance(memory, args[0]);
                    let (index, count) = (
                        memory.read_u32(data).unwrap_or(0),
                        memory.read_u32(data + 4).unwrap_or(0),
                    );
                    let formats: Vec<u32> = (0..count)
                        .map(|i| memory.read_u32(data + 8 + i * 4).unwrap_or(0))
                        .collect();
                    let object = format_enumerator(ctx, memory, &formats, index);
                    out(memory, w[1], object);
                    ok(if object == 0 { E_OUTOFMEMORY } else { S_OK })
                }
                "CreateOleAdviseHolder" | "CreateDataAdviseHolder" => {
                    let prefix = if name == "CreateOleAdviseHolder" { "OleAdv_" } else { "DataAdv_" };
                    // Instance data: its references, and which interface
                    // it is (IOleAdviseHolder 0x111, IDataAdviseHolder 0x110).
                    let object = if w[0] == 0 { 0 } else { com_object(ctx, memory, prefix, 8) };
                    if object != 0 {
                        let _ = memory.write_u32(instance(memory, object), 1);
                        let _ = memory.write_u32(instance(memory, object) + 4, if prefix == "OleAdv_" { 0x111 } else { 0x110 });
                        ctx.shared.borrow_mut().ext.get_mut::<AdviseHolders>().holders.insert(object, Vec::new());
                    }
                    out(memory, w[0], object);
                    ok(if w[0] == 0 { E_INVALIDARG } else if object == 0 { E_OUTOFMEMORY } else { S_OK })
                }
                _ if name.starts_with("OleAdv_") || name.starts_with("DataAdv_") => {
                    ok(advise_holder(ctx, memory, name.split_once('_').map_or("", |(_, method)| method), &w))
                }
                "CoGetMalloc" => {
                    let object = malloc_object(ctx, memory);
                    out(memory, w[1], object);
                    ok(if object == 0 { E_OUTOFMEMORY } else { S_OK })
                }
                // The thread's apartment: multithreaded for
                // CoInitializeEx(COINIT_MULTITHREADED), else single; S_OK,
                // S_FALSE, RPC_E_CHANGED_MODE or E_INVALIDARG as on
                // Windows (`nt6::apartment::co_initialize`, #1738). Each
                // that did not fail undone by a CoUninitialize (#1674).
                "CoInitialize" | "CoInitializeEx" => {
                    let thread = memory.current_thread();
                    // (The flags a DWORD, the reserved pointer whole.)
                    let flags = if name == "CoInitializeEx" { u64::from(args[1]) } else { 2 };
                    ok(crate::win32::nt6::apartment::co_initialize(ctx, thread, w[0], flags) as u32)
                }
                "OleInitialize" => {
                    let thread = memory.current_thread();
                    let hr = crate::win32::nt6::apartment::ole_initialize(ctx, thread, w[0]);
                    if hr & 0x8000_0000 == 0 {
                        crate::win32::clipboard::ole_initialized(ctx);
                    }
                    ok(hr as u32)
                }
                // One OleInitialize undone (none left: nothing).
                "OleUninitialize" => {
                    if crate::win32::nt6::apartment::ole_uninitialized(ctx, memory.current_thread()) {
                        crate::win32::clipboard::ole_uninitialized(ctx, memory);
                        crate::win32::nt6::apartment::uninitialize(ctx, memory);
                    }
                    ok(0)
                }
                // The last one of the thread's ends its apartment (#1674).
                "CoUninitialize" => {
                    crate::win32::nt6::apartment::uninitialize(ctx, memory);
                    ok(0)
                }
                "CoFreeUnusedLibraries" => ok(0),
                "CoRegisterMessageFilter" => {
                    out(memory, w[1], 0);
                    ok(S_OK)
                }
                "CoRegisterClassObject" => {
                    let mut shared = ctx.shared.borrow_mut();
                    let cookie = shared.alloc_handle();
                    drop(shared);
                    out32(memory, w[4], cookie);
                    ok(S_OK)
                }
                // (The object whole: a 64-bit program's may be above 4 GiB,
                // #1673.)
                "CoDisconnectObject" => {
                    let object = crate::win32::x64::whole_args(ctx, &args[..1])[0];
                    ok(crate::win32::nt6::marshal::disconnect_object(ctx, memory, object) as u32)
                }
                "CoRevokeClassObject"
                | "CoLockObjectExternal"
                | "OleSetMenuDescriptor" => ok(S_OK),
                // RegisterDragDrop(window, drop target): kept (and held)
                // for the drops on the window; once per window.
                "RegisterDragDrop" => {
                    // (The target whole: a 64-bit program's may be above 4 GiB.)
                    let target = crate::win32::x64::whole_args(ctx, &args[..2])[1];
                    ok(crate::win32::dragdrop::register(ctx, memory, args[0], target))
                }
                "RevokeDragDrop" => ok(crate::win32::dragdrop::revoke(ctx, memory, args[0])),
                // DoDragDrop(data, source, allowed effects, &effect): the
                // drag's modal loop (`dragdrop`).
                // (The data object, the source and &effect whole: a 64-bit
                // program's may be above 4 GiB, #1652.)
                "DoDragDrop" => ok(crate::win32::dragdrop::do_drag_drop(ctx, memory, w[0], Some(w[1]), args[2], w[3])),
                _ if name.starts_with("DropData_") => ok(crate::win32::dragdrop::data_method(ctx, memory, &name[9..], &args[..count])),
                _ if name.starts_with("DragSrcHelper_") || name.starts_with("DropTgtHelper_") => ok(crate::win32::dragdrop::helper_method(ctx, memory, name, &args[..count])),
                "IsAccelerator" => ok(0),
                "OleTranslateAccelerator" => ok(S_FALSE),
                "OleCreateMenuDescriptor" => {
                    let mut shared = ctx.shared.borrow_mut();
                    ok(shared.alloc_handle())
                }
                "OleDestroyMenuDescriptor" => ok(0),
                "CoTaskMemAlloc" => ok(crate::win32::vmem::heap_alloc(ctx, memory, args[0]).unwrap_or(0)),
                "CoTaskMemFree" => {
                    // (The heap's blocks are all below 4 GiB: one above is
                    // none of them, though its low half may be one, #2028.)
                    if args[0] != 0 && w[0] <= u64::from(u32::MAX) {
                        ctx.shared.borrow_mut().heap.free(args[0]); // guard: values (below 4 GiB, checked)
                    }
                    ok(0)
                }
                "CreateBindCtx"
                | "CreateStreamOnHGlobal"
                | "CreateILockBytesOnHGlobal"
                | "CoGetClassObject"
                | "CoCreateInstance" => {
                    let out_index = match name.as_str() {
                        "OleGetClipboard" => 0,
                        "CoGetMalloc" | "CreateBindCtx" | "GetRunningObjectTable" => 1,
                        "CreateStreamOnHGlobal"
                        | "CreateILockBytesOnHGlobal" => 2,
                        _ => 4,
                    };
                    out(memory, w[out_index], 0);
                    ok(E_NOTIMPL)
                }
                "StgIsStorageFile" | "StgIsStorageILockBytes" => ok(S_FALSE),
                "StringFromGUID2" => {
                    // (The GUID and the buffer whole, #2028.)
                    let guid = memory
                        .read_bytes_at(w[0], 16)
                        .unwrap_or_else(|| vec![0; 16]);
                    let d1 = u32::from_le_bytes([guid[0], guid[1], guid[2], guid[3]]);
                    let d2 = u16::from_le_bytes([guid[4], guid[5]]);
                    let d3 = u16::from_le_bytes([guid[6], guid[7]]);
                    let text = format!(
                        "{{{d1:08X}-{d2:04X}-{d3:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
                        guid[8], guid[9], guid[10], guid[11], guid[12], guid[13], guid[14], guid[15]
                    );
                    if (args[2] as usize) < text.len() + 1 {
                        return ok(0);
                    }
                    let wide: Vec<u8> = text
                        .bytes()
                        .chain(std::iter::once(0))
                        .flat_map(|b| [b, 0])
                        .collect();
                    let _ = memory.write_bytes_at(w[1], &wide);
                    ok(text.len() as u32 + 1)
                }
                _ => {
                    // Output parameters of the remaining calls are cleared
                    // where their position is unambiguous.
                    ok(E_NOTIMPL)
                }
            }
        }
    }
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn string_functions_by_name_match_their_ordinals() {
        let by_name = |name: &str| arg_count("OLEAUT32.dll", &ImportName::ByName(name.into()));
        assert_eq!(by_name("SysAllocString"), Some(1));
        assert_eq!(by_name("SysAllocStringLen"), Some(2));
        assert_eq!(by_name("SysFreeString"), Some(1));
        assert_eq!(by_name("SysStringLen"), Some(1));
        assert_eq!(by_name("VariantChangeType"), None);
        assert_eq!(arg_count("OLE32.dll", &ImportName::ByName("SysAllocString".into())), None);
    }

    /// OLEAUT32's ordinals in Windows' oleaut32.dll (and Wine's
    /// oleaut32.spec) for the functions OTW has by name (#681).
    #[test]
    fn oleaut32_functions_imported_by_ordinal_are_their_named_functions() {
        for (ordinal, name, args) in [
            (161, "LoadTypeLib", 2),
            (162, "LoadRegTypeLib", 5),
            (163, "RegisterTypeLib", 3),
            (164, "QueryPathOfRegTypeLib", 5),
            (183, "LoadTypeLibEx", 3),
            (186, "UnRegisterTypeLib", 5),
            (442, "RegisterTypeLibForUser", 3),
            (443, "UnRegisterTypeLibForUser", 5),
        ] {
            assert_eq!(oleaut32_ordinal_name(ordinal), Some(name));
            // None of them is one of the ordinals handled here by number.
            assert_eq!(oleaut32_args(ordinal), None, "#{ordinal}");
            let import = ImportName::Ordinal(ordinal);
            assert_eq!(import_as_named("OLEAUT32.dll", &import), &ImportName::ByName(name.into()));
            assert_eq!(import_as_named("oleaut32.dll", &import).as_str(), Some(name));
            // In a 32-bit process and a 64-bit one.
            assert_eq!(crate::win32::arg_count("OLEAUT32.dll", &import), Some(args), "#{ordinal} for 32-bit callers");
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            assert_eq!(crate::win32::x64::arg_count(&ctx, "OLEAUT32.dll", &import), Some(args), "#{ordinal} for 64-bit callers");
        }
        assert_eq!(oleaut32_ordinal_name(424), Some("OleLoadPicturePath"));
        // Another DLL's ordinal, or one of OLEAUT32's handled by number: as
        // they are.
        assert_eq!(import_as_named("ole32.dll", &ImportName::Ordinal(161)), &ImportName::Ordinal(161));
        assert_eq!(import_as_named("OLEAUT32.dll", &ImportName::Ordinal(2)), &ImportName::Ordinal(2));
        assert_eq!(import_as_named("OLEAUT32.dll", &ImportName::ByName("LoadTypeLib".into())).as_str(), Some("LoadTypeLib"));
    }

    /// Memory anywhere, made as it is written.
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

    /// VLC's ActiveX control's OLE object makes an advise holder and, as
    /// it goes away, tells its sinks it closed (`SendOnClose`): with no
    /// holder it read a null pointer (#603).
    #[test]
    fn advise_holders_keep_their_sinks_and_tell_them() {
        use crate::win32::nt6::testing::{Calls, Sparse as Memory};
        let ctx = ApiContext::default();
        let mut m = Calls::new(Memory::new(8));
        let call = |m: &mut Calls, name: &str, args: &[u32]| {
            dispatch(&ctx, m, "ole32.dll", &ImportName::ByName(name.into()), args).unwrap().value
        };
        // An IAdviseSink at 0x2000 (methods at 0x9000, 0x9010, ...) and an
        // IDataObject at 0x3000 (methods at 0xA000, ...).
        for (object, table, code) in [(0x2000u32, 0x2100u32, 0x9000u64), (0x3000, 0x3100, 0xA000)] {
            m.write_ptr(object, u64::from(table)).unwrap();
            for i in 0..12 {
                m.write_ptr(table + 8 * i, code + 0x10 * u64::from(i)).unwrap();
            }
        }
        assert_eq!(call(&mut m, "CreateOleAdviseHolder", &[0]), E_INVALIDARG);
        assert_eq!(call(&mut m, "CreateOleAdviseHolder", &[0x100]), S_OK);
        let holder = m.read_ptr(0x100).unwrap() as u32;
        assert_ne!(holder, 0);
        assert_eq!(call(&mut m, "OleAdv_Advise", &[holder, 0x2000, 0x110]), S_OK);
        assert_eq!(m.read_u32(0x110), Some(1), "its cookie");
        assert_eq!(m.calls, [(0x9010, vec![0x2000])], "the sink AddRef'd");
        m.calls.clear();
        assert_eq!(call(&mut m, "OleAdv_SendOnClose", &[holder]), S_OK);
        assert_eq!(call(&mut m, "OleAdv_SendOnSave", &[holder]), S_OK);
        assert_eq!(call(&mut m, "OleAdv_SendOnRename", &[holder, 0x4444]), S_OK);
        assert_eq!(m.calls, [(0x9070, vec![0x2000]), (0x9060, vec![0x2000]), (0x9050, vec![0x2000, 0x4444])], "OnClose, OnSave, OnRename");
        m.calls.clear();
        // Its interfaces: IUnknown and IOleAdviseHolder, not IDataAdviseHolder.
        let mut iid = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
        for (first, found) in [(0x000, true), (0x111, true), (0x110, false)] {
            iid[0..2].copy_from_slice(&(first as u16).to_le_bytes());
            m.write_bytes(0x200, &iid).unwrap();
            assert_eq!(call(&mut m, "OleAdv_QueryInterface", &[holder, 0x200, 0x210]) == S_OK, found, "{first:#x}");
            assert_eq!(m.read_ptr(0x210), Some(if found { u64::from(holder) } else { 0 }));
        }
        assert_eq!(call(&mut m, "OleAdv_Release", &[holder]), 2);
        assert_eq!(call(&mut m, "OleAdv_Unadvise", &[holder, 7]), OLE_E_NOCONNECTION);
        assert_eq!(call(&mut m, "OleAdv_Unadvise", &[holder, 1]), S_OK);
        assert_eq!(m.calls, [(0x9020, vec![0x2000])], "the sink released");
        assert_eq!(call(&mut m, "OleAdv_SendOnClose", &[holder]), S_OK);
        assert_eq!(m.calls.len(), 1, "no sink left to tell");
        // Released with a sink still there: the sink let go of.
        call(&mut m, "OleAdv_Advise", &[holder, 0x2000, 0x110]);
        m.calls.clear();
        assert_eq!(call(&mut m, "OleAdv_Release", &[holder]), 1);
        assert!(m.calls.is_empty(), "still held");
        assert_eq!(call(&mut m, "OleAdv_Release", &[holder]), 0);
        assert_eq!(m.calls, [(0x9020, vec![0x2000])]);
        assert!(!ctx.shared.borrow_mut().ext.get_mut::<AdviseHolders>().holders.contains_key(&holder));

        // A data advise holder: a FORMATETC (CF_TEXT, a target device,
        // DVASPECT_CONTENT, -1, TYMED_HGLOBAL) per sink.
        assert_eq!(call(&mut m, "CreateDataAdviseHolder", &[0x100]), S_OK);
        let holder = m.read_ptr(0x100).unwrap() as u32;
        let mut format = vec![1u8, 0, 0, 0, 0, 0, 0, 0];
        format.extend_from_slice(&0x5555u64.to_le_bytes());
        format.extend_from_slice(&[1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0, 0, 0, 0, 0]);
        m.write_bytes(0x400, &format).unwrap();
        m.calls.clear();
        assert_eq!(call(&mut m, "DataAdv_Advise", &[holder, 0x3000, 0, 0, 0x2000, 0x110]), E_INVALIDARG, "no FORMATETC");
        assert_eq!(call(&mut m, "DataAdv_Advise", &[holder, 0x3000, 0x400, 0, 0x2000, 0x110]), S_OK);
        assert_eq!(call(&mut m, "DataAdv_Advise", &[holder, 0x3000, 0x400, ADVF_NODATA | ADVF_ONLYONCE, 0x2000, 0x110]), S_OK);
        m.calls.clear();
        assert_eq!(call(&mut m, "DataAdv_SendOnDataChange", &[holder, 0x3000, 0, 0]), S_OK);
        let calls: Vec<u64> = m.calls.iter().map(|(at, _)| *at).collect();
        // The first: GetData, then OnDataChange with what it gave; the
        // second (ADVF_NODATA, ADVF_ONLYONCE): told with no data, then
        // let go of.
        assert_eq!(calls, [0xA030, 0x9030, 0x9030, 0x9020]);
        let (sent, medium) = (m.calls[1].1[1] as u32, m.calls[1].1[2]);
        assert_eq!((m.calls[0].1.clone(), m.calls[1].1[0]), (vec![0x3000, u64::from(sent), medium], 0x2000));
        let mut kept = format.clone();
        kept[8..16].fill(0);
        assert_eq!(m.read_bytes(sent, 32).unwrap(), kept, "the format asked for, without the caller's target device");
        m.calls.clear();
        assert_eq!(call(&mut m, "DataAdv_SendOnDataChange", &[holder, 0x3000, 0, 0]), S_OK);
        assert_eq!(m.calls.len(), 2, "only the first sink is left");
        // ADVF_PRIMEFIRST: told when it connects.
        m.calls.clear();
        assert_eq!(call(&mut m, "DataAdv_Advise", &[holder, 0x3000, 0x400, ADVF_PRIMEFIRST | ADVF_NODATA, 0x2000, 0x110]), S_OK);
        assert_eq!(m.calls.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [0x9010, 0x9030]);
    }

    #[test]
    fn variant_init_and_clear_by_name() {
        // A 64-bit program imports them by name (AXHOST.EXE, mingw's
        // oleaut32: "missing implementations: OLEAUT32.dll!VariantClear,
        // VariantInit"); VariantClear frees the BSTR it holds.
        let by_name = |name: &str| arg_count("OLEAUT32.dll", &ImportName::ByName(name.into()));
        assert_eq!((by_name("VariantInit"), by_name("VariantClear")), (Some(1), Some(1)));
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let _ = m.write_bytes(0x20, b"h\0i\0\0\0");
        let bstr = dispatch(&ctx, &mut m, "OLEAUT32.dll", &ImportName::ByName("SysAllocString".into()), &[0x20]).unwrap().value;
        let _ = m.write_bytes(0x100, &[0xAA; 16]);
        assert_eq!(dispatch(&ctx, &mut m, "OLEAUT32.dll", &ImportName::ByName("VariantInit".into()), &[0x100]).unwrap().value, 0);
        assert_eq!(m.read_bytes(0x100, 2).unwrap(), [0, 0]);
        let _ = m.write_bytes(0x100, &8u16.to_le_bytes());
        let _ = m.write_u32(0x108, bstr);
        assert_eq!(dispatch(&ctx, &mut m, "OLEAUT32.dll", &ImportName::ByName("VariantClear".into()), &[0x100]).unwrap().value, 0);
        assert_eq!(m.read_bytes(0x100, 2).unwrap(), [0, 0], "VT_EMPTY");
        assert!(!ctx.shared.borrow().heap.blocks().iter().any(|&(at, _)| at == bstr - 4), "the string freed");
    }

    #[test]
    fn byte_length_strings() {
        assert_eq!(oleaut32_args(150), Some(2));
        assert_eq!(oleaut32_args(5), Some(3));
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let _ = m.write_bytes(0x10, &[7, 0x7A, 1, 2]);
        let bstr = alloc_bstr(&ctx, &mut m, 0x10, 4);
        assert_ne!(bstr, 0);
        assert_eq!(m.read_u32(bstr - 4), Some(4));
        assert_eq!(m.read_bytes(bstr, 6), Some(vec![7, 0x7A, 1, 2, 0, 0]));
        let _ = m.write_bytes(0x80, &[b'a', 0, b'b', 0, 0, 0]);
        assert_eq!(wide_length(&mut m, 0x80), 2);
        assert_eq!(wide_length(&mut m, 0), 0);
    }
    #[test]
    fn a_window_takes_one_drop_target_and_a_drag_ends_cancelled() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, ..Default::default() });
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, "ole32.dll", &ImportName::ByName(name.into()), args).unwrap().value;
        assert_eq!(call(&mut m, "RegisterDragDrop", &[0x10, 0x5000]), S_OK);
        assert_eq!(call(&mut m, "RegisterDragDrop", &[0x10, 0x5000]), 0x8004_0101, "DRAGDROP_E_ALREADYREGISTERED");
        assert_eq!(call(&mut m, "RegisterDragDrop", &[0x20, 0x5000]), 0x8004_0102, "no such window");
        assert_eq!(call(&mut m, "RegisterDragDrop", &[0x10, 0]), 0x8007_0057);
        assert_eq!(ctx.shared.borrow().clipboard.drop_targets.get(&0x10), Some(&0x5000));
        assert_eq!(call(&mut m, "RevokeDragDrop", &[0x10]), S_OK);
        assert_eq!(call(&mut m, "RevokeDragDrop", &[0x10]), 0x8004_0100, "DRAGDROP_E_NOTREGISTERED");
        // No drag loop: the drag ends as one the user cancelled.
        m.write_u32(0x100, 7);
        assert_eq!(call(&mut m, "DoDragDrop", &[0x6000, 0x7000, 3, 0x100]), 0x0004_0101);
        assert_eq!(m.read_u32(0x100), Some(0), "DROPEFFECT_NONE");
    }

    /// A 64-bit program's call of `name` with arguments `wide` (each one
    /// whole, as the 64-bit call hands them over).
    fn call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, wide: &[u64]) -> u32 {
        let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
        crate::win32::x64::with_whole(ctx, wide, || dispatch(ctx, memory, "ole32.dll", &ImportName::ByName(name.into()), &narrow)).unwrap().value
    }

    /// A 64-bit program's advise sinks, data object, moniker, FORMATETC
    /// and out pointers on its heap above 4 GiB (#1652): the holders keep
    /// the sinks whole and call them, and the data object, through their
    /// whole vtables and methods; the holder and the cookies are written
    /// at the whole out pointers.
    #[test]
    fn a_64_bit_program_s_advise_sinks_above_4_gib_are_kept_and_called_whole() {
        use crate::win32::nt6::testing::High;
        const SINK: u64 = 0x2_0000_2000;
        const DATA: u64 = 0x2_0000_3000;
        const FORMAT: u64 = 0x2_0000_4000;
        const OUT: u64 = 0x2_0000_5000;
        const COOKIE: u64 = 0x2_0000_5010;
        const MONIKER: u64 = 0x2_0000_6000;
        // IAdviseSink's methods and IDataObject's, above 4 GiB too.
        let sink: Vec<u64> = (0..8).map(|i| 0x3_0000_0000 + 0x10 * i).collect();
        let data: Vec<u64> = (0..12).map(|i| 0x3_0000_1000 + 0x10 * i).collect();
        let ctx = ApiContext::default();
        let mut m = High::new();
        m.object(SINK, 0x2_0000_2100, &sink);
        m.object(DATA, 0x2_0000_3100, &data);
        let read_u32 = |m: &mut High, at: u64| m.read_bytes_at(at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));

        // IOleAdviseHolder: Advise(sink, &cookie), SendOnRename(moniker),
        // SendOnClose, Unadvise(cookie).
        assert_eq!(call64(&ctx, &mut m, "CreateOleAdviseHolder", &[OUT]), S_OK);
        let holder = crate::win32::nt6::typeinfo::read_ptr(&mut m, OUT);
        assert!(holder != 0 && holder < 1 << 32, "OTW's own, written whole: {holder:#x}");
        assert_eq!(m.read_u32(OUT as u32), Some(0), "nothing at the low half of the out pointer");
        let _ = m.write_bytes_at(COOKIE, &[0xAA; 4]);
        assert_eq!(call64(&ctx, &mut m, "OleAdv_Advise", &[holder, SINK, COOKIE]), S_OK);
        let cookie = read_u32(&mut m, COOKIE).unwrap();
        assert_ne!(cookie, 0);
        assert_eq!(m.take_calls(), [(sink[1], vec![SINK])], "AddRef");
        assert_eq!(call64(&ctx, &mut m, "OleAdv_SendOnRename", &[holder, MONIKER]), S_OK);
        assert_eq!(call64(&ctx, &mut m, "OleAdv_SendOnClose", &[holder]), S_OK);
        assert_eq!(m.take_calls(), [(sink[5], vec![SINK, MONIKER]), (sink[7], vec![SINK])], "OnRename, OnClose");
        assert_eq!(call64(&ctx, &mut m, "OleAdv_Unadvise", &[holder, u64::from(cookie)]), S_OK);
        assert_eq!(m.take_calls(), [(sink[2], vec![SINK])], "Release");

        // IDataAdviseHolder: Advise(data object, FORMATETC, advf, sink,
        // &cookie), SendOnDataChange(data object, 0, 0).
        assert_eq!(call64(&ctx, &mut m, "CreateDataAdviseHolder", &[OUT]), S_OK);
        let holder = crate::win32::nt6::typeinfo::read_ptr(&mut m, OUT);
        let _ = m.write_bytes_at(FORMAT, &crate::win32::clipboard::OleLayout { x64: true }.formatetc(1, 1));
        assert_eq!(call64(&ctx, &mut m, "DataAdv_Advise", &[holder, DATA, FORMAT, 0, SINK, COOKIE]), S_OK);
        let cookie = read_u32(&mut m, COOKIE).unwrap();
        assert_eq!(m.take_calls(), [(sink[1], vec![SINK])], "AddRef");
        assert_eq!(call64(&ctx, &mut m, "DataAdv_SendOnDataChange", &[holder, DATA, 0, 0]), S_OK);
        let calls = m.take_calls();
        assert_eq!((calls.len(), calls[0].0, calls[0].1[0], calls[1].0, calls[1].1[0]), (2, data[3], DATA, sink[3], SINK), "GetData, OnDataChange: {calls:x?}");
        assert_eq!(m.read_bytes_at(calls[1].1[1], 2), Some(vec![1, 0]), "the format asked for");
        assert_eq!(call64(&ctx, &mut m, "DataAdv_Unadvise", &[holder, u64::from(cookie)]), S_OK);
        assert_eq!(m.take_calls(), [(sink[2], vec![SINK])], "Release");
    }

    /// OLE32's own objects handed to a 64-bit program at its out pointers
    /// above 4 GiB, and OLEAUT32's VARIANT and BSTR functions given its
    /// pointers up there (#1653): each written (and read) whole, nothing
    /// at the low halves; VariantClear releases the program's object
    /// through its whole vtable.
    #[test]
    fn a_64_bit_program_s_out_pointers_above_4_gib_get_ole32_s_objects_whole() {
        use crate::win32::nt6::typeinfo::read_ptr;
        use crate::win32::nt6::testing::High;
        const OUT: u64 = 0x2_0000_5000;
        const IID_AT: u64 = 0x2_0000_4000;
        const VARIANT: u64 = 0x2_0000_6000;
        const OBJECT: u64 = 0x2_0000_7000;
        let ctx = ApiContext::default();
        let mut m = High::new();
        let low_half_untouched = |m: &mut High, at: u64| assert_eq!(m.read_bytes(at as u32, 8), Some(vec![0; 8]), "{at:#x}'s low half");
        // CoGetMalloc(1, &malloc), then its QueryInterface(iid, &out).
        assert_eq!(call64(&ctx, &mut m, "CoGetMalloc", &[1, OUT]), S_OK);
        let malloc = read_ptr(&mut m, OUT);
        assert!(malloc != 0 && malloc < 1 << 32, "{malloc:#x}");
        let _ = m.write_bytes_at(IID_AT, &IID_IUNKNOWN);
        assert_eq!(call64(&ctx, &mut m, "IMalloc_QueryInterface", &[malloc, IID_AT, OUT + 8]), S_OK);
        assert_eq!(read_ptr(&mut m, OUT + 8), malloc);
        // GetRunningObjectTable(0, &table); a moniker's Hash(&dword).
        assert_eq!(call64(&ctx, &mut m, "GetRunningObjectTable", &[0, OUT + 16]), S_OK);
        assert_ne!(read_ptr(&mut m, OUT + 16), 0);
        let _ = m.write_bytes(0x100, b"a\0\0\0");
        // (The monikers are `nt6::moniker`'s; "a" hashes to 'A'.)
        let nt6 = |m: &mut High, name: &str, wide: &[u64]| crate::win32::nt6::call(&ctx, m, name, wide).unwrap().wide.unwrap();
        assert_eq!(nt6(&mut m, "CreateFileMoniker", &[0x100, OUT + 24]), u64::from(S_OK));
        let moniker = read_ptr(&mut m, OUT + 24);
        assert_ne!(moniker, 0);
        assert_eq!(nt6(&mut m, "Mk_Hash", &[moniker, OUT + 32]), u64::from(S_OK));
        assert_eq!(m.read_bytes_at(OUT + 32, 4), Some(0x41u32.to_le_bytes().to_vec()));
        for at in [OUT, OUT + 8, OUT + 16, OUT + 24, OUT + 32] {
            low_half_untouched(&mut m, at);
        }

        // VariantClear of a VT_UNKNOWN holding the program's object:
        // Release through its whole vtable and method, VT_EMPTY written at
        // the VARIANT's whole address.
        let methods: Vec<u64> = (0..3).map(|i| 0x3_0000_0000 + 0x10 * i).collect();
        m.object(OBJECT, 0x2_0000_7100, &methods);
        let _ = m.write_bytes_at(VARIANT, &13u16.to_le_bytes());
        let _ = m.write_bytes_at(VARIANT + 8, &OBJECT.to_le_bytes());
        let oleaut = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || dispatch(&ctx, m, "OLEAUT32.dll", &ImportName::ByName(name.into()), &narrow)).unwrap().value
        };
        assert_eq!(oleaut(&mut m, "VariantClear", &[VARIANT]), S_OK);
        assert_eq!(m.take_calls(), [(methods[2], vec![OBJECT])], "Release");
        assert_eq!(m.read_bytes_at(VARIANT, 2), Some(vec![0, 0]), "VT_EMPTY");
        // SysReAllocString(&bstr, text): the new string's pointer, 8 bytes,
        // at the whole address.
        let _ = m.write_bytes(0x200, b"h\0i\0\0\0");
        let _ = m.write_bytes_at(OUT + 40, &[0; 8]);
        assert_eq!(oleaut(&mut m, "SysReAllocString", &[OUT + 40, 0x200]), 1);
        let bstr = read_ptr(&mut m, OUT + 40);
        assert!(bstr != 0 && bstr < 1 << 32);
        assert_eq!(m.read_bytes(bstr as u32, 6), Some(b"h\0i\0\0\0".to_vec()));
        low_half_untouched(&mut m, OUT + 40);
    }
}
