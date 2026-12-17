//! Type libraries (OLEAUT32): `LoadTypeLib`, `LoadTypeLibEx`,
//! `LoadRegTypeLib`, `RegisterTypeLib` and `RegisterTypeLibForUser`.
//!
//! An ActiveX control or automation server describes its interfaces in a
//! type library, kept as resource 1 of type `TYPELIB` in its DLL (or in a
//! `.tlb` file). Its `DllRegisterServer` registers it with
//! `LoadTypeLibEx(path, REGKIND_REGISTER, &lib)` and releases the library
//! it got. VLC's axvlc.dll does exactly that when VLC's installer runs
//! `regsvr32 /s axvlc.dll`; OTW had no `LoadTypeLibEx`, its stub returned
//! 0 (S_OK) with no library written, and axvlc released the stack garbage
//! it was left with: an access violation at axvlc.dll+0x2256 (#591).
//!
//! The library read here is the binary "MSFT" format MIDL writes. What is
//! registered is what Windows' RegisterTypeLib writes under
//! `HKEY_CLASSES_ROOT`:
//! - `TypeLib\{libid}\{major}.{minor}`: its help string (else its name),
//!   `FLAGS`, `HELPDIR`, and `{lcid}\win32` / `win64` naming the file;
//! - `Interface\{iid}` for each dispinterface and each OLE automation
//!   interface: its name, `ProxyStubClsid` and `ProxyStubClsid32` (the
//!   universal marshaler, `PSOAInterface`, or `PSDispatch` for a pure
//!   dispinterface), `TypeLib` with its `Version`.
//!
//! The library object handed back is an `ITypeLib` that answers what the
//! library is (its attributes, how many type descriptions it has and of
//! what kind); describing the types themselves (`GetTypeInfo`) is not
//! there yet (E_NOTIMPL).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{registry, ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
/// The library could not be registered (no right to write the keys).
pub const TYPE_E_REGISTRYACCESS: u64 = 0x8002_801C;
/// The library is not registered (LoadRegTypeLib).
pub const TYPE_E_LIBNOTREGISTERED: u64 = 0x8002_801D;
pub const TYPE_E_ELEMENTNOTFOUND: u64 = 0x8002_802B;
/// The file is no type library.
pub const TYPE_E_INVALIDSTATE: u64 = 0x8002_8029;
pub const TYPE_E_CANTLOADLIBRARY: u64 = 0x8002_9C4A;

const REGKIND_DEFAULT: u64 = 0;
const REGKIND_REGISTER: u64 = 1;

/// TYPEKINDs.
pub const TKIND_INTERFACE: u32 = 3;
pub const TKIND_DISPATCH: u32 = 4;
/// TYPEFLAGs.
pub const TYPEFLAG_FDUAL: u32 = 0x40;
pub const TYPEFLAG_FOLEAUTOMATION: u32 = 0x100;
/// LIBFLAG_FRESTRICTED | LIBFLAG_FCONTROL | LIBFLAG_FHIDDEN: what FLAGS keeps.
const REGISTERED_LIBFLAGS: u32 = 0x7;

/// The universal marshaler (`PSOAInterface`) and the dispinterface one
/// (`PSDispatch`).
pub const PS_OA_INTERFACE: &str = "{00020424-0000-0000-C000-000000000046}";
pub const PS_DISPATCH: &str = "{00020420-0000-0000-C000-000000000046}";

/// {xxxxxxxx-0000-0000-C000-000000000046}
const fn ole_guid(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}
const IID_IUNKNOWN: [u8; 16] = ole_guid(0);
const IID_ITYPELIB: [u8; 16] = ole_guid(0x2_0402);

/// One type description of a library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeInfo {
    /// Its TYPEKIND (`TKIND_DISPATCH`, ...).
    pub kind: u32,
    /// Its TYPEFLAGs.
    pub flags: u32,
    pub name: String,
    pub guid: Option<[u8; 16]>,
}

/// A type library, as its file says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeLib {
    pub libid: [u8; 16],
    pub lcid: u32,
    /// SYS_WIN32 1, SYS_WIN64 3.
    pub syskind: u32,
    pub major: u16,
    pub minor: u16,
    /// LIBFLAGs.
    pub flags: u32,
    pub name: String,
    pub doc: Option<String>,
    pub help_file: Option<String>,
    pub types: Vec<TypeInfo>,
}

fn i32_at(bytes: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// Parse a type library in the "MSFT" format (what MIDL writes). None
/// for anything else (the old "SLTG" format included).
pub fn parse(bytes: &[u8]) -> Option<TypeLib> {
    if bytes.get(..8)? != b"MSFT\x02\x00\x01\x00" {
        return None;
    }
    let header = |index: usize| i32_at(bytes, index * 4);
    let (posguid, lcid, varflags, version, flags, count) = (header(2)?, header(3)?, header(5)?, header(6)?, header(7)?, header(8)?);
    let (helpstring, name_offset, helpfile) = (header(9)?, header(14)?, header(15)?);
    if !(0..=0x1_0000).contains(&count) {
        return None;
    }
    // After the 0x54-byte header: the help DLL's string (with that
    // flag), the type descriptions' offsets, then the segment directory
    // (15 segments: offset, length, two reserved).
    let segments = 0x54 + if varflags & 0x100 != 0 { 4 } else { 0 } + 4 * count as usize;
    let segment = |index: usize| i32_at(bytes, segments + index * 16).filter(|&offset| offset >= 0).map(|offset| offset as usize);
    let (type_table, guid_table, name_table, string_table) = (segment(0)?, segment(5)?, segment(7)?, segment(8));
    let guid = |offset: i32| -> Option<[u8; 16]> {
        let at = guid_table + usize::try_from(offset).ok()?;
        bytes.get(at..at + 16)?.try_into().ok()
    };
    // A name: hreftype, next hash, length in its low byte, the bytes.
    let name = |offset: i32| -> Option<String> {
        let at = name_table + usize::try_from(offset).ok()?;
        let length = (i32_at(bytes, at + 8)? & 0xFF) as usize;
        Some(String::from_utf8_lossy(bytes.get(at + 12..at + 12 + length)?).into_owned())
    };
    // A string: a 16-bit length, the bytes.
    let string = |offset: i32| -> Option<String> {
        let at = string_table? + usize::try_from(offset).ok()?;
        let length = u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?) as usize;
        Some(String::from_utf8_lossy(bytes.get(at + 2..at + 2 + length)?).into_owned())
    };
    let mut types = Vec::new();
    // Each type description's base: 0x64 bytes, one after another.
    for index in 0..count as usize {
        let base = type_table + index * 0x64;
        let field = |n: usize| i32_at(bytes, base + n * 4);
        types.push(TypeInfo {
            kind: (field(0)? & 0xF) as u32,
            flags: field(12)? as u32,
            name: name(field(13)?).unwrap_or_default(),
            guid: guid(field(11)?),
        });
    }
    Some(TypeLib {
        libid: guid(posguid)?,
        lcid: lcid as u32,
        syskind: (varflags & 0xF) as u32,
        major: version as u16,
        minor: (version >> 16) as u16,
        flags: flags as u32,
        name: name(name_offset).unwrap_or_default(),
        doc: string(helpstring).filter(|s| !s.is_empty()),
        help_file: string(helpfile).filter(|s| !s.is_empty()),
        types,
    })
}

/// The type library a path names: a `.tlb` file, or resource `TYPELIB`
/// of a program or DLL (`file.dll\2`: its resource 2; else 1).
pub fn load_file(ctx: &ApiContext, path: &str) -> Result<TypeLib, u64> {
    let read = |file: &str| -> Option<Vec<u8>> {
        let host = crate::win32::crt::resolve(ctx, file.as_bytes(), crate::win32::security::FileOp::Read).ok()?;
        std::fs::read(host).ok()
    };
    let (bytes, resource) = match read(path) {
        Some(bytes) => (bytes, 1),
        None => {
            let (file, index) = path.rsplit_once('\\').ok_or(TYPE_E_CANTLOADLIBRARY)?;
            let index: u32 = index.parse().map_err(|_| TYPE_E_CANTLOADLIBRARY)?;
            (read(file).ok_or(TYPE_E_CANTLOADLIBRARY)?, index)
        }
    };
    from_file(&bytes, resource).ok_or(TYPE_E_INVALIDSTATE)
}

/// The library in a file's bytes: the file itself, or a PE file's
/// `TYPELIB` resource `resource`.
pub fn from_file(bytes: &[u8], resource: u32) -> Option<TypeLib> {
    if bytes.starts_with(b"MZ") {
        let image = crate::kernel::pe::PeImage::parse(bytes.to_vec()).ok()?;
        return parse(crate::kernel::resources::find_named(&image, "TYPELIB", Some(resource))?);
    }
    parse(bytes)
}

/// The keys and values RegisterTypeLib writes for `lib` kept in `path`
/// (help files in `help_dir`; None: the library's file's folder), below
/// `HKEY_CLASSES_ROOT`: (key, value name, string).
pub fn registration(lib: &TypeLib, path: &str, help_dir: Option<&str>) -> Vec<(String, String, String)> {
    let libid = crate::win32::shell::guid_text(&lib.libid);
    let version = format!("{}.{}", lib.major, lib.minor);
    let key = format!("TypeLib\\{libid}\\{version}");
    let platform = if lib.syskind == 3 { "win64" } else { "win32" };
    let folder = |file: &str| file.rsplit_once('\\').map_or(String::new(), |(dir, _)| dir.to_string());
    let help = help_dir.map(str::to_string).or_else(|| lib.help_file.as_deref().filter(|f| f.contains('\\')).map(folder)).unwrap_or_else(|| folder(path));
    let mut out = vec![
        (key.clone(), String::new(), lib.doc.clone().unwrap_or_else(|| lib.name.clone())),
        (format!("{key}\\FLAGS"), String::new(), (lib.flags & REGISTERED_LIBFLAGS).to_string()),
        (format!("{key}\\HELPDIR"), String::new(), help),
        (format!("{key}\\{:x}\\{platform}", lib.lcid), String::new(), path.to_string()),
    ];
    for info in &lib.types {
        let marshaler = match info.kind {
            TKIND_DISPATCH if info.flags & TYPEFLAG_FDUAL == 0 => PS_DISPATCH,
            TKIND_DISPATCH => PS_OA_INTERFACE,
            TKIND_INTERFACE if info.flags & TYPEFLAG_FOLEAUTOMATION != 0 => PS_OA_INTERFACE,
            _ => continue,
        };
        let Some(guid) = info.guid else { continue };
        let interface = format!("Interface\\{}", crate::win32::shell::guid_text(&guid));
        out.extend([
            (interface.clone(), String::new(), info.name.clone()),
            (format!("{interface}\\ProxyStubClsid"), String::new(), marshaler.to_string()),
            (format!("{interface}\\ProxyStubClsid32"), String::new(), marshaler.to_string()),
            (format!("{interface}\\TypeLib"), String::new(), libid.clone()),
            (format!("{interface}\\TypeLib"), "Version".to_string(), version.clone()),
        ]);
    }
    out
}

/// RegisterTypeLib: `lib`'s keys, where `token` may write them (the
/// machine's classes for an administrator; `for_user`: the user's own).
/// TYPE_E_REGISTRYACCESS when it may not.
pub fn register(token: &crate::win32::security::Token, lib: &TypeLib, path: &str, help_dir: Option<&str>, for_user: bool) -> Result<(), u64> {
    let entries = registration(lib, path, help_dir);
    let root = if for_user { format!("{}\\Software\\Classes", token.hkcu().join("\\")) } else { "HKEY_CLASSES_ROOT".to_string() };
    let mut targets = Vec::new();
    for (key, value, data) in entries {
        let target = registry::write_path(token, &format!("{root}\\{key}")).map_err(|_| TYPE_E_REGISTRYACCESS)?;
        targets.push((target, value, data));
    }
    for (target, value, data) in targets {
        registry::set_string(&target, &value, data.as_bytes());
    }
    registry::flush();
    Ok(())
}

/// The file a registered library is kept in (LoadRegTypeLib): its
/// version's folder for `lcid`, else the neutral language's; the
/// platform's own first.
pub fn registered_path(token: &crate::win32::security::Token, libid: &[u8; 16], major: u16, minor: u16, lcid: u32, x64: bool) -> Option<String> {
    // HKEY_CLASSES_ROOT as it reads: the user's classes, then the machine's.
    let classes = [format!("{}\\Software\\Classes", token.hkcu().join("\\")), "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes".to_string()];
    let key = format!("TypeLib\\{}\\{major}.{minor}", crate::win32::shell::guid_text(libid));
    let platforms: &[&str] = if x64 { &["win64", "win32"] } else { &["win32"] };
    for root in &classes {
        for language in [lcid, lcid & 0x3FF, 0] {
            for platform in platforms {
                if let Some((1 | 2, data)) = registry::query(&format!("{root}\\{key}\\{language:x}\\{platform}"), "") {
                    let text = String::from_utf8_lossy(&data).trim_end_matches('\0').to_string();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
        }
    }
    None
}

/// The library object's methods, in `ITypeLib`'s vtable order.
pub const METHODS: &[&str] = &[
    "TypeLib_QueryInterface",
    "TypeLib_AddRef",
    "TypeLib_Release",
    "TypeLib_GetTypeInfoCount",
    "TypeLib_GetTypeInfo",
    "TypeLib_GetTypeInfoType",
    "TypeLib_GetTypeInfoOfGuid",
    "TypeLib_GetLibAttr",
    "TypeLib_GetTypeComp",
    "TypeLib_GetDocumentation",
    "TypeLib_IsName",
    "TypeLib_FindName",
    "TypeLib_ReleaseTLibAttr",
];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "LoadTypeLib" => 2,
        "LoadTypeLibEx" | "RegisterTypeLib" | "RegisterTypeLibForUser" => 3,
        "LoadRegTypeLib" => 5,
        "TypeLib_QueryInterface" | "TypeLib_GetTypeInfo" | "TypeLib_GetTypeInfoType" | "TypeLib_GetTypeInfoOfGuid" => 3,
        "TypeLib_GetLibAttr" | "TypeLib_GetTypeComp" | "TypeLib_ReleaseTLibAttr" => 2,
        "TypeLib_GetDocumentation" => 6,
        "TypeLib_IsName" => 4,
        "TypeLib_FindName" => 6,
        "TypeLib_AddRef" | "TypeLib_Release" | "TypeLib_GetTypeInfoCount" => 1,
        _ => return None,
    })
}

/// The object: its vtable, its reference count, how many type
/// descriptions, its TLIBATTR (32 bytes), then each description's kind.
fn layout(memory: &dyn GuestMemory) -> (u32, u32, u32, u32) {
    let size = memory.ptr_size();
    (size, size + 4, size + 8, size + 40)
}

fn write_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    let bytes = value.to_le_bytes();
    let size = memory.ptr_size() as usize;
    let _ = memory.write_bytes_at(at, &bytes[..size]);
}

fn read_u32(memory: &mut dyn GuestMemory, at: u32) -> u32 {
    memory.read_u32(at).unwrap_or(0)
}

/// TLIBATTR: guid, lcid, syskind, major, minor, flags.
fn lib_attr(lib: &TypeLib) -> [u8; 32] {
    let mut attr = [0u8; 32];
    attr[..16].copy_from_slice(&lib.libid);
    attr[16..20].copy_from_slice(&lib.lcid.to_le_bytes());
    attr[20..24].copy_from_slice(&lib.syskind.to_le_bytes());
    attr[24..26].copy_from_slice(&lib.major.to_le_bytes());
    attr[26..28].copy_from_slice(&lib.minor.to_le_bytes());
    attr[28..30].copy_from_slice(&(lib.flags as u16).to_le_bytes());
    attr
}

/// A new `ITypeLib` for `lib`, counted once. 0: out of memory.
pub fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, lib: &TypeLib) -> u32 {
    let (refs, count, attr, kinds) = layout(memory);
    let object = super::alloc(ctx, kinds + 4 * lib.types.len() as u32);
    if object == 0 {
        return 0;
    }
    crate::win32::set_vtable(ctx, memory, object, METHODS);
    let _ = memory.write_u32(object + refs, 1);
    let _ = memory.write_u32(object + count, lib.types.len() as u32);
    let _ = memory.write_bytes(object + attr, &lib_attr(lib));
    for (index, info) in lib.types.iter().enumerate() {
        let _ = memory.write_u32(object + kinds + 4 * index as u32, info.kind);
    }
    object
}

fn wide_arg(memory: &mut dyn GuestMemory, va: u64) -> String {
    super::read_text(memory, va as u32, true)
}

/// Whether `path` is a full path (`C:\...`, `\\server\...`), which
/// REGKIND_DEFAULT does not register, as Windows.
fn full_path(path: &str) -> bool {
    path.starts_with("\\\\") || path.as_bytes().get(1) == Some(&b':')
}

fn load(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, regkind: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    let lib = match load_file(ctx, path) {
        Ok(lib) => lib,
        Err(code) => return code,
    };
    let register = regkind == REGKIND_REGISTER || (regkind == REGKIND_DEFAULT && !full_path(path));
    if register {
        let full = String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, path.as_bytes())).into_owned();
        let token = ctx.shared.borrow().token.clone();
        if let Err(code) = register_traced(&token, &lib, &full, None, false) {
            return code;
        }
    }
    let object = new_object(ctx, memory, &lib);
    if object == 0 {
        return E_OUTOFMEMORY;
    }
    write_ptr(memory, out, u64::from(object));
    S_OK
}

fn register_traced(token: &crate::win32::security::Token, lib: &TypeLib, path: &str, help_dir: Option<&str>, for_user: bool) -> Result<(), u64> {
    let result = register(token, lib, path, help_dir, for_user);
    if std::env::var_os("OTW_TRACE_COM").is_some() {
        eprintln!("[com] RegisterTypeLib {} {} {}.{} ({} types): {result:x?}", path, lib.name, lib.major, lib.minor, lib.types.len());
    }
    result
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        // (path, &lib)
        "LoadTypeLib" => {
            let path = wide_arg(memory, a[0]);
            load(ctx, memory, &path, REGKIND_DEFAULT, a[1])
        }
        // (path, regkind, &lib)
        "LoadTypeLibEx" => {
            let path = wide_arg(memory, a[0]);
            load(ctx, memory, &path, a[1], a[2])
        }
        // (&libid, major, minor, lcid, &lib)
        "LoadRegTypeLib" => {
            if a[4] == 0 || a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, a[4], 0);
            let Some(libid) = memory.read_bytes_at(a[0], 16).and_then(|b| <[u8; 16]>::try_from(b).ok()) else { return Some(E_INVALIDARG) };
            let token = ctx.shared.borrow().token.clone();
            let x64 = memory.ptr_size() == 8;
            let Some(path) = registered_path(&token, &libid, a[1] as u16, a[2] as u16, a[3] as u32, x64) else {
                return Some(TYPE_E_LIBNOTREGISTERED);
            };
            load(ctx, memory, &path, 2, a[4])
        }
        // (lib, path, help dir): the library is read again from `path`,
        // the file it is registered as.
        "RegisterTypeLib" | "RegisterTypeLibForUser" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let path = wide_arg(memory, a[1]);
            let help = (a[2] != 0).then(|| wide_arg(memory, a[2]));
            let lib = match load_file(ctx, &path) {
                Ok(lib) => lib,
                Err(code) => return Some(code),
            };
            let token = ctx.shared.borrow().token.clone();
            match register_traced(&token, &lib, &path, help.as_deref(), name == "RegisterTypeLibForUser") {
                Ok(()) => S_OK,
                Err(code) => code,
            }
        }
        _ => return method(ctx, memory, name, a),
    })
}

fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let method = name.strip_prefix("TypeLib_")?;
    let this = a[0] as u32;
    let (refs, count, attr, kinds) = layout(memory);
    Some(match method {
        "QueryInterface" => {
            if a[2] == 0 {
                return Some(E_POINTER);
            }
            let iid = memory.read_bytes_at(a[1], 16).unwrap_or_default();
            if iid == IID_IUNKNOWN || iid == IID_ITYPELIB {
                let n = read_u32(memory, this + refs) + 1;
                let _ = memory.write_u32(this + refs, n);
                write_ptr(memory, a[2], u64::from(this));
                S_OK
            } else {
                write_ptr(memory, a[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            let n = read_u32(memory, this + refs) + 1;
            let _ = memory.write_u32(this + refs, n);
            u64::from(n)
        }
        "Release" => {
            let n = read_u32(memory, this + refs).saturating_sub(1);
            let _ = memory.write_u32(this + refs, n);
            if n == 0 {
                ctx.shared.borrow_mut().heap.free(this);
            }
            u64::from(n)
        }
        "GetTypeInfoCount" => u64::from(read_u32(memory, this + count)),
        // (index, &kind)
        "GetTypeInfoType" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            let index = a[1] as u32;
            if index >= read_u32(memory, this + count) {
                return Some(TYPE_E_ELEMENTNOTFOUND);
            }
            let kind = read_u32(memory, this + kinds + 4 * index);
            let _ = memory.write_bytes_at(a[2], &kind.to_le_bytes());
            S_OK
        }
        // (&attr): a copy the caller gives back with ReleaseTLibAttr.
        "GetLibAttr" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let copy = super::alloc(ctx, 32);
            if copy == 0 {
                return Some(E_OUTOFMEMORY);
            }
            let bytes = memory.read_bytes(this + attr, 32).unwrap_or_default();
            let _ = memory.write_bytes(copy, &bytes);
            write_ptr(memory, a[1], u64::from(copy));
            S_OK
        }
        "ReleaseTLibAttr" => {
            if a[1] != 0 {
                ctx.shared.borrow_mut().heap.free(a[1] as u32);
            }
            0
        }
        "GetTypeInfo" | "GetTypeInfoOfGuid" | "GetTypeComp" => {
            // (..., &out): made null, as a failing call leaves it.
            let out = if method == "GetTypeComp" { a[1] } else { a[2] };
            if out != 0 {
                write_ptr(memory, out, 0);
            }
            E_NOTIMPL
        }
        _ => E_NOTIMPL,
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{wide, x64, Sparse};
    use super::*;

    /// A small MSFT type library as MIDL lays one out: a dual interface,
    /// a pure dispinterface, a custom interface that is no OLE
    /// automation one, an enum and a coclass, with a help string.
    pub fn sample(syskind: u32) -> Vec<u8> {
        let types: [(u32, u32, &str, Option<u8>); 5] = [
            (TKIND_DISPATCH, 0x1140, "IThing", Some(1)),
            (TKIND_DISPATCH, 0x1000, "DThingEvents", Some(2)),
            (TKIND_INTERFACE, 0, "IPrivate", Some(3)),
            (0, 0, "ThingMode", None),
            (5, 0x22, "Thing", Some(4)),
        ];
        let mut header = vec![0u8; 0x54];
        let set = |h: &mut Vec<u8>, index: usize, value: i32| h[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        header[..8].copy_from_slice(b"MSFT\x02\x00\x01\x00");
        set(&mut header, 2, 0); // the libid: the first GUID
        set(&mut header, 3, 0x409);
        set(&mut header, 5, syskind as i32);
        set(&mut header, 6, 0x0002_0001); // 1.2
        set(&mut header, 7, 0x2 | 0x8); // FCONTROL | FHASDISKIMAGE
        set(&mut header, 8, types.len() as i32);
        set(&mut header, 9, 0); // help string
        set(&mut header, 14, 0); // the library's name: the first name
        set(&mut header, 15, -1); // no help file
        let mut file = header;
        file.extend(vec![0u8; 4 * types.len()]);
        let directory = file.len();
        file.extend(vec![0u8; 15 * 16]);
        let place = |file: &mut Vec<u8>, index: usize, data: &[u8]| {
            let at = file.len();
            file.extend_from_slice(data);
            file[directory + index * 16..directory + index * 16 + 4].copy_from_slice(&(at as i32).to_le_bytes());
            file[directory + index * 16 + 4..directory + index * 16 + 8].copy_from_slice(&(data.len() as i32).to_le_bytes());
        };
        // GUIDs (24 bytes each): the libid, then one per type.
        let mut guids = Vec::new();
        for first in 0..5u8 {
            let mut entry = vec![first + 0xA0; 16];
            entry.extend([0u8; 8]);
            guids.extend(entry);
        }
        // Names: the library's, then the types'.
        let mut names = Vec::new();
        let mut name_offsets = Vec::new();
        for name in ["THINGLIB"].iter().chain(types.iter().map(|t| &t.2)) {
            name_offsets.push(names.len() as i32);
            names.extend([0xFF; 8]);
            names.extend((name.len() as i32).to_le_bytes());
            names.extend(name.as_bytes());
            while names.len() % 4 != 0 {
                names.push(0x57);
            }
        }
        let mut strings = Vec::new();
        strings.extend((15u16).to_le_bytes());
        strings.extend(b"Things, typed.!");
        let mut infos = Vec::new();
        for (index, (kind, flags, _, guid)) in types.iter().enumerate() {
            let mut base = vec![0u8; 0x64];
            base[0..4].copy_from_slice(&(*kind as i32 | 0x10 << 4).to_le_bytes());
            base[44..48].copy_from_slice(&guid.map_or(-1, |g| g as i32 * 24).to_le_bytes());
            base[48..52].copy_from_slice(&(*flags as i32).to_le_bytes());
            base[52..56].copy_from_slice(&name_offsets[index + 1].to_le_bytes());
            infos.extend(base);
        }
        place(&mut file, 0, &infos);
        place(&mut file, 5, &guids);
        place(&mut file, 7, &names);
        place(&mut file, 8, &strings);
        file
    }

    fn guid(first: u8) -> [u8; 16] {
        [first; 16]
    }

    #[test]
    fn a_type_library_is_read_from_its_msft_file() {
        let lib = parse(&sample(3)).expect("a library");
        assert_eq!(lib.libid, guid(0xA0));
        assert_eq!((lib.major, lib.minor, lib.lcid, lib.syskind, lib.flags), (1, 2, 0x409, 3, 0xA));
        assert_eq!(lib.name, "THINGLIB");
        assert_eq!(lib.doc.as_deref(), Some("Things, typed.!"));
        assert_eq!(lib.help_file, None);
        let kinds: Vec<(u32, &str, Option<[u8; 16]>)> = lib.types.iter().map(|t| (t.kind, t.name.as_str(), t.guid)).collect();
        assert_eq!(
            kinds,
            [(4, "IThing", Some(guid(0xA1))), (4, "DThingEvents", Some(guid(0xA2))), (3, "IPrivate", Some(guid(0xA3))), (0, "ThingMode", None), (5, "Thing", Some(guid(0xA4)))]
        );
        assert_eq!(parse(b"SLTG...."), None);
        assert_eq!(parse(&sample(3)[..0x40]), None, "cut short");
    }

    #[test]
    fn a_dll_keeps_its_type_library_as_its_typelib_resource() {
        use crate::kernel::resources::testing::image_with_types;
        let dll = image_with_types(true, &["TYPELIB"], &[(0x8000_0000, 1, sample(3)), (0x8000_0000, 2, sample(1))]);
        assert_eq!(from_file(&dll, 1).map(|l| l.syskind), Some(3));
        assert_eq!(from_file(&dll, 2).map(|l| l.syskind), Some(1));
        assert_eq!(from_file(&dll, 3), None);
        assert_eq!(from_file(&sample(1), 1).map(|l| l.name), Some("THINGLIB".into()), "a .tlb file");
    }

    #[test]
    fn registration_writes_what_windows_register_type_lib_writes() {
        let lib = parse(&sample(3)).unwrap();
        let path = "C:\\Program Files\\Thing\\thing.dll";
        let entries = registration(&lib, path, None);
        let get = |key: &str, value: &str| entries.iter().find(|(k, v, _)| k == key && v == value).map(|(_, _, d)| d.as_str());
        let libid = "{A0A0A0A0-A0A0-A0A0-A0A0-A0A0A0A0A0A0}";
        let tlb = format!("TypeLib\\{libid}\\1.2");
        assert_eq!(get(&tlb, ""), Some("Things, typed.!"), "the help string names it");
        assert_eq!(get(&format!("{tlb}\\FLAGS"), ""), Some("2"), "FCONTROL; FHASDISKIMAGE is not kept");
        assert_eq!(get(&format!("{tlb}\\HELPDIR"), ""), Some("C:\\Program Files\\Thing"));
        assert_eq!(get(&format!("{tlb}\\409\\win64"), ""), Some(path));
        // The dual interface: the universal marshaler; the pure
        // dispinterface: PSDispatch; the custom one and the rest: none.
        let dual = "Interface\\{A1A1A1A1-A1A1-A1A1-A1A1-A1A1A1A1A1A1}";
        assert_eq!(get(dual, ""), Some("IThing"));
        assert_eq!(get(&format!("{dual}\\ProxyStubClsid32"), ""), Some(PS_OA_INTERFACE));
        assert_eq!(get(&format!("{dual}\\ProxyStubClsid"), ""), Some(PS_OA_INTERFACE));
        assert_eq!(get(&format!("{dual}\\TypeLib"), ""), Some(libid));
        assert_eq!(get(&format!("{dual}\\TypeLib"), "Version"), Some("1.2"));
        let events = "Interface\\{A2A2A2A2-A2A2-A2A2-A2A2-A2A2A2A2A2A2}";
        assert_eq!(get(&format!("{events}\\ProxyStubClsid32"), ""), Some(PS_DISPATCH));
        assert!(!entries.iter().any(|(k, _, _)| k.contains("A3A3A3A3") || k.contains("A4A4A4A4")), "no others");
        // A 32-bit library, help files in a folder given.
        let lib32 = parse(&sample(1)).unwrap();
        let entries = registration(&lib32, "C:\\x.tlb", Some("C:\\Help"));
        assert!(entries.iter().any(|(k, _, d)| k.ends_with("\\409\\win32") && d == "C:\\x.tlb"));
        assert!(entries.iter().any(|(k, _, d)| k.ends_with("\\HELPDIR") && d == "C:\\Help"));
    }

    const PATH: u64 = 0x1000;
    const OUT: u64 = 0x2000;

    fn drive_with_dll(tag: &str) -> std::path::PathBuf {
        let root = crate::win32::crt::TestDir::drive(&format!("typelib-{tag}")).kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        std::fs::create_dir_all(root.join("Thing")).unwrap();
        let dll = crate::kernel::resources::testing::image_with_types(true, &["TYPELIB"], &[(0x8000_0000, 1, sample(3))]);
        std::fs::write(root.join("Thing").join("thing.dll"), dll).unwrap();
        root
    }

    /// The process runs as an administrator, elevated or not.
    fn admin(ctx: &ApiContext, elevated: bool) {
        use crate::win32::security::{Sid, Token};
        ctx.shared.borrow_mut().token = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\U", elevated);
    }

    fn load_ex(ctx: &ApiContext, memory: &mut Sparse, path: &str, regkind: u64) -> u64 {
        memory.write_bytes(PATH as u32, &wide(path)).unwrap();
        memory.write_bytes(OUT as u32, &[0x30, 0x14, 0, 0xC, 0, 0, 0, 0]).unwrap();
        super::super::testing::call(ctx, memory, "LoadTypeLibEx", &[PATH, regkind, OUT])
    }

    #[test]
    fn load_type_lib_ex_registers_the_library_of_a_dll_and_hands_back_one_to_release() {
        // VLC's axvlc.dll's DllRegisterServer (#591): LoadTypeLibEx(its
        // own path, REGKIND_REGISTER, &lib), then lib->Release().
        let root = drive_with_dll("register");
        let (ctx, mut memory) = x64();
        admin(&ctx, true);
        assert_eq!(load_ex(&ctx, &mut memory, "C:\\Thing\\thing.dll", REGKIND_REGISTER), S_OK);
        let object = memory.read_u64(OUT as u32).unwrap();
        assert!(object != 0 && object != 0xC001430, "a library, not what was there");
        let classes = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
        let tlb = format!("{classes}\\TypeLib\\{{A0A0A0A0-A0A0-A0A0-A0A0-A0A0A0A0A0A0}}\\1.2\\409\\win64");
        assert_eq!(registry::query(&tlb, "").map(|(_, d)| String::from_utf8_lossy(&d).trim_end_matches('\0').to_string()).as_deref(), Some("C:\\Thing\\thing.dll"));
        assert!(registry::key_exists(&format!("{classes}\\Interface\\{{A1A1A1A1-A1A1-A1A1-A1A1-A1A1A1A1A1A1}}\\ProxyStubClsid32")));
        // The object: ITypeLib, what the library is, released at 0.
        let call = |memory: &mut Sparse, name: &str, args: &[u64]| super::super::testing::call(&ctx, memory, name, args);
        assert_eq!(call(&mut memory, "TypeLib_GetTypeInfoCount", &[object]), 5);
        assert_eq!(call(&mut memory, "TypeLib_GetTypeInfoType", &[object, 1, OUT + 8]), S_OK);
        assert_eq!(memory.read_u32(OUT as u32 + 8), Some(TKIND_DISPATCH));
        assert_eq!(call(&mut memory, "TypeLib_GetTypeInfoType", &[object, 5, OUT + 8]), TYPE_E_ELEMENTNOTFOUND);
        assert_eq!(call(&mut memory, "TypeLib_GetLibAttr", &[object, OUT + 16]), S_OK);
        let attr = memory.read_u64(OUT as u32 + 16).unwrap() as u32;
        assert_eq!(memory.read_bytes(attr, 16).unwrap(), guid(0xA0));
        assert_eq!(memory.read_u32(attr + 20), Some(3), "SYS_WIN64");
        assert_eq!(memory.read_bytes(attr + 24, 4).unwrap(), [1, 0, 2, 0]);
        call(&mut memory, "TypeLib_ReleaseTLibAttr", &[object, u64::from(attr)]);
        memory.write_bytes(0x3000, &IID_ITYPELIB).unwrap();
        assert_eq!(call(&mut memory, "TypeLib_QueryInterface", &[object, 0x3000, OUT + 24]), S_OK);
        assert_eq!(memory.read_u64(OUT as u32 + 24), Some(object));
        memory.write_bytes(0x3000, &ole_guid(0x2_0400)).unwrap();
        assert_eq!(call(&mut memory, "TypeLib_QueryInterface", &[object, 0x3000, OUT + 24]), E_NOINTERFACE);
        assert_eq!(call(&mut memory, "TypeLib_GetTypeInfo", &[object, 0, OUT + 24]), E_NOTIMPL);
        assert_eq!(memory.read_u64(OUT as u32 + 24), Some(0));
        assert_eq!(call(&mut memory, "TypeLib_Release", &[object]), 1);
        assert_eq!(call(&mut memory, "TypeLib_Release", &[object]), 0);
        // Registered: LoadRegTypeLib finds it by its libid and version.
        memory.write_bytes(0x3000, &guid(0xA0)).unwrap();
        assert_eq!(call(&mut memory, "LoadRegTypeLib", &[0x3000, 1, 2, 0x409, OUT]), S_OK);
        assert!(memory.read_u64(OUT as u32).unwrap() != 0);
        assert_eq!(call(&mut memory, "LoadRegTypeLib", &[0x3000, 9, 0, 0x409, OUT]), TYPE_E_LIBNOTREGISTERED);
        assert_eq!(memory.read_u64(OUT as u32), Some(0));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_library_is_registered_only_where_the_caller_may_write() {
        let root = drive_with_dll("rights");
        let (ctx, mut memory) = x64();
        // Not elevated: the machine's classes are not writable.
        admin(&ctx, false);
        assert_eq!(load_ex(&ctx, &mut memory, "C:\\Thing\\thing.dll", REGKIND_REGISTER), TYPE_E_REGISTRYACCESS);
        assert_eq!(memory.read_u64(OUT as u32), Some(0), "no library");
        // REGKIND_NONE: loaded, nothing registered; REGKIND_DEFAULT with
        // a full path: the same.
        assert_eq!(load_ex(&ctx, &mut memory, "C:\\Thing\\thing.dll", 2), S_OK);
        assert_eq!(load_ex(&ctx, &mut memory, "C:\\Thing\\thing.dll", REGKIND_DEFAULT), S_OK);
        assert!(!registry::key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\TypeLib\\{A0A0A0A0-A0A0-A0A0-A0A0-A0A0A0A0A0A0}"));
        // RegisterTypeLibForUser: the user's own classes.
        let object = memory.read_u64(OUT as u32).unwrap();
        assert_eq!(super::super::testing::call(&ctx, &mut memory, "RegisterTypeLibForUser", &[object, PATH, 0]), S_OK);
        let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
        assert!(registry::key_exists(&format!("{hkcu}\\Software\\Classes\\TypeLib\\{{A0A0A0A0-A0A0-A0A0-A0A0-A0A0A0A0A0A0}}\\1.2")));
        // Files that are not there, or hold no library.
        assert_eq!(load_ex(&ctx, &mut memory, "C:\\Thing\\none.dll", 2), TYPE_E_CANTLOADLIBRARY);
        std::fs::write(root.join("WINDOWS").join("plain.dll"), crate::kernel::resources::testing::image_with(true, &[])).unwrap();
        assert_eq!(load_ex(&ctx, &mut memory, "C:\\WINDOWS\\plain.dll", 2), TYPE_E_INVALIDSTATE);
        let _ = std::fs::remove_dir_all(root);
    }
}
