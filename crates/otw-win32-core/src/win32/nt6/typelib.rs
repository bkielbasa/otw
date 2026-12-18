//! Type libraries (OLEAUT32): `LoadTypeLib`, `LoadTypeLibEx`,
//! `LoadRegTypeLib`, `QueryPathOfRegTypeLib`, `RegisterTypeLib`,
//! `RegisterTypeLibForUser`, `UnRegisterTypeLib` and
//! `UnRegisterTypeLibForUser`. Programs import them by name or by their
//! ordinals (`ole::oleaut32_ordinal_name`).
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
//! - `TypeLib\{libid}\{major}.{minor}` (in hexadecimal, as Windows writes
//!   it: 1.10 is `1.a`): its help string (else its name), `FLAGS`,
//!   `HELPDIR`, and `{lcid}\win32` / `win64` naming the file;
//! - `Interface\{iid}` for each dispinterface and each OLE automation
//!   interface: its name, `ProxyStubClsid` and `ProxyStubClsid32` (the
//!   universal marshaler, `PSOAInterface`, or `PSDispatch` for a pure
//!   dispinterface), `TypeLib` with its `Version`.
//!
//! The library object handed back is an `ITypeLib`: what the library is
//! (its attributes, documentation, names), and each type description as
//! an `ITypeInfo` (`GetTypeInfo`, `GetTypeInfoOfGuid`: `typeinfo`, #603).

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

/// TYPEKINDs (the rest below).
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

/// VARTYPEs a type description names.
pub mod vt {
    pub const EMPTY: u16 = 0;
    pub const I2: u16 = 2;
    pub const I4: u16 = 3;
    pub const R4: u16 = 4;
    pub const R8: u16 = 5;
    pub const CY: u16 = 6;
    pub const DATE: u16 = 7;
    pub const BSTR: u16 = 8;
    pub const DISPATCH: u16 = 9;
    pub const ERROR: u16 = 10;
    pub const BOOL: u16 = 11;
    pub const VARIANT: u16 = 12;
    pub const UNKNOWN: u16 = 13;
    pub const I1: u16 = 16;
    pub const UI1: u16 = 17;
    pub const UI2: u16 = 18;
    pub const UI4: u16 = 19;
    pub const I8: u16 = 20;
    pub const UI8: u16 = 21;
    pub const INT: u16 = 22;
    pub const UINT: u16 = 23;
    pub const VOID: u16 = 24;
    pub const HRESULT: u16 = 25;
    pub const PTR: u16 = 26;
    pub const SAFEARRAY: u16 = 27;
    pub const CARRAY: u16 = 28;
    pub const USERDEFINED: u16 = 29;
    pub const LPSTR: u16 = 30;
    pub const LPWSTR: u16 = 31;
    pub const BYREF: u16 = 0x4000;
}

/// A TYPEDESC: a VARTYPE, what a pointer or safe array holds, or another
/// type of the library (its HREFTYPE).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeDesc {
    Base(u16),
    Ptr(Box<TypeDesc>),
    SafeArray(Box<TypeDesc>),
    /// A C array; its bounds are not kept.
    CArray,
    UserDefined(u32),
}

impl TypeDesc {
    pub fn vt(&self) -> u16 {
        match self {
            TypeDesc::Base(vt) => *vt,
            TypeDesc::Ptr(_) => vt::PTR,
            TypeDesc::SafeArray(_) => vt::SAFEARRAY,
            TypeDesc::CArray => vt::CARRAY,
            TypeDesc::UserDefined(_) => vt::USERDEFINED,
        }
    }
}

/// A constant (an enum's value, a parameter's default): its VARTYPE and
/// value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Int(u16, i64),
    Text(String),
}

/// A parameter: its name, type, PARAMFLAGs and default value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: Option<String>,
    pub desc: TypeDesc,
    pub flags: u16,
    pub default: Option<Value>,
}

/// PARAMFLAGs.
pub const PARAMFLAG_FIN: u16 = 1;
pub const PARAMFLAG_FOUT: u16 = 2;
pub const PARAMFLAG_FOPT: u16 = 0x10;
pub const PARAMFLAG_FRETVAL: u16 = 8;
pub const PARAMFLAG_FHASDEFAULT: u16 = 0x20;

/// FUNCKINDs, INVOKEKINDs.
pub const FUNC_VIRTUAL: u32 = 0;
pub const FUNC_PUREVIRTUAL: u32 = 1;
pub const FUNC_DISPATCH: u32 = 4;
pub const INVOKE_FUNC: u32 = 1;
pub const INVOKE_PROPERTYGET: u32 = 2;
pub const INVOKE_PROPERTYPUT: u32 = 4;
pub const INVOKE_PROPERTYPUTREF: u32 = 8;

/// A function (a method, a property's get or put) of a type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Func {
    pub memid: i32,
    pub name: String,
    /// FUNCKIND, INVOKEKIND, CALLCONV.
    pub kind: u32,
    pub invoke: u32,
    pub callconv: u32,
    /// Its place in the vtable, in bytes of the library's pointer size.
    pub vtable: u16,
    /// FUNCFLAGs.
    pub flags: u16,
    pub ret: TypeDesc,
    pub params: Vec<Param>,
    pub optional: i16,
    pub doc: Option<String>,
    pub help_context: u32,
}

/// VARKINDs.
pub const VAR_PERINSTANCE: u32 = 0;
pub const VAR_CONST: u32 = 2;

/// A variable: a structure's field or an enum's constant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Var {
    pub memid: i32,
    pub name: String,
    pub kind: u32,
    pub flags: u16,
    pub desc: TypeDesc,
    /// Its offset in the structure (oInst), or the constant.
    pub offset: u32,
    pub value: Option<Value>,
    pub doc: Option<String>,
}

/// One type description of a library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeInfo {
    /// Its TYPEKIND (`TKIND_DISPATCH`, ...).
    pub kind: u32,
    /// Its TYPEFLAGs.
    pub flags: u32,
    pub name: String,
    pub guid: Option<[u8; 16]>,
    pub major: u16,
    pub minor: u16,
    /// cbAlignment, cbSizeInstance, cbSizeVft (bytes of the library's
    /// pointer size).
    pub alignment: u16,
    pub size: u32,
    pub vft: u16,
    /// The types it implements or inherits (HREFTYPE, IMPLTYPEFLAGs).
    pub impls: Vec<(u32, u32)>,
    /// What an alias (TKIND_ALIAS) stands for.
    pub alias: Option<TypeDesc>,
    pub funcs: Vec<Func>,
    pub vars: Vec<Var>,
    pub doc: Option<String>,
    pub help_context: u32,
}

/// TYPEKINDs.
pub const TKIND_ENUM: u32 = 0;
pub const TKIND_RECORD: u32 = 1;
pub const TKIND_MODULE: u32 = 2;
pub const TKIND_COCLASS: u32 = 5;
pub const TKIND_ALIAS: u32 = 6;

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
    pub help_context: u32,
    pub types: Vec<TypeInfo>,
    /// Types of other libraries it names: an HREFTYPE (its import
    /// record's offset, low bit set) and the type's GUID.
    pub imports: Vec<(u32, Option<[u8; 16]>)>,
    /// Where each imported type is (by its HREFTYPE): the library it is
    /// in, and its index there when it is named by index, not GUID.
    pub import_libs: Vec<(u32, ImportLib)>,
}

/// A library another one imports types from (its import file record):
/// as LoadRegTypeLib finds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportLib {
    pub libid: [u8; 16],
    pub lcid: u32,
    pub major: u16,
    pub minor: u16,
    pub index: Option<u32>,
}

impl TypeLib {
    /// The size of a pointer where the library was made for (SYS_WIN64: 8).
    pub fn ptr_size(&self) -> u32 {
        if self.syskind == 3 { 8 } else { 4 }
    }
}

fn i32_at(bytes: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn i16_at(bytes: &[u8], at: usize) -> Option<i16> {
    Some(i16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

/// What reading a library needs: its bytes and segments.
struct Reader<'a> {
    bytes: &'a [u8],
    guids: usize,
    names: usize,
    strings: Option<usize>,
    typedescs: Option<(usize, usize)>,
    custom: Option<usize>,
}

impl Reader<'_> {
    fn guid(&self, offset: i32) -> Option<[u8; 16]> {
        let at = self.guids + usize::try_from(offset).ok()?;
        self.bytes.get(at..at + 16)?.try_into().ok()
    }

    /// A name: hreftype, next hash, length in its low byte, the bytes.
    fn name(&self, offset: i32) -> Option<String> {
        let at = self.names + usize::try_from(offset).ok()?;
        let length = (i32_at(self.bytes, at + 8)? & 0xFF) as usize;
        Some(String::from_utf8_lossy(self.bytes.get(at + 12..at + 12 + length)?).into_owned())
    }

    /// A string: a 16-bit length, the bytes.
    fn string(&self, offset: i32) -> Option<String> {
        let at = self.strings? + usize::try_from(offset).ok()?;
        let length = u16::from_le_bytes(self.bytes.get(at..at + 2)?.try_into().ok()?) as usize;
        Some(String::from_utf8_lossy(self.bytes.get(at + 2..at + 2 + length)?).into_owned()).filter(|s| !s.is_empty())
    }

    /// A type: negative, a VARTYPE in its low bits; else the offset of
    /// an entry of the type descriptions (8 bytes: VARTYPE, flags, then
    /// what it points to or names).
    fn desc(&self, value: i32, depth: u32) -> TypeDesc {
        if value < 0 {
            return TypeDesc::Base((value & 0xFFF) as u16);
        }
        let Some((table, length)) = self.typedescs.filter(|_| depth < 16) else { return TypeDesc::Base(vt::EMPTY) };
        let at = table + value as usize;
        if value as usize + 8 > length {
            return TypeDesc::Base(vt::EMPTY);
        }
        let word = |n: usize| i16_at(self.bytes, at + n * 2).unwrap_or(0);
        let inner = || {
            if word(3) < 0 {
                TypeDesc::Base((word(2) as u16) & 0xFFF)
            } else {
                self.desc(i32_at(self.bytes, at + 4).unwrap_or(-1) & 0x7FFF_FFFF, depth + 1)
            }
        };
        match word(0) as u16 & 0xFFF {
            vt::PTR => TypeDesc::Ptr(Box::new(inner())),
            vt::SAFEARRAY => TypeDesc::SafeArray(Box::new(inner())),
            vt::CARRAY => TypeDesc::CArray,
            vt::USERDEFINED => TypeDesc::UserDefined(i32_at(self.bytes, at + 4).unwrap_or(-1) as u32),
            other => TypeDesc::Base(other),
        }
    }

    /// A constant: packed into the value itself (negative: its VARTYPE in
    /// bits 26-30, the value in the 26 below), else in the custom data
    /// segment (a VARTYPE, then the value; a string with its length).
    fn value(&self, value: i32) -> Option<Value> {
        if value < 0 {
            let kind = ((value as u32 & 0x7C00_0000) >> 26) as u16;
            return Some(Value::Int(kind, i64::from(value & 0x03FF_FFFF)));
        }
        let at = self.custom? + value as usize;
        let kind = i16_at(self.bytes, at)? as u16;
        let int = |n: usize| -> Option<i64> {
            let raw = self.bytes.get(at + 2..at + 2 + n)?;
            let mut wide = [0u8; 8];
            wide[..n].copy_from_slice(raw);
            Some(i64::from_le_bytes(wide))
        };
        Some(match kind {
            vt::BSTR | vt::LPSTR | vt::LPWSTR => {
                let length = i32_at(self.bytes, at + 2)?;
                if length < 0 {
                    return Some(Value::Text(String::new()));
                }
                Value::Text(String::from_utf8_lossy(self.bytes.get(at + 6..at + 6 + length as usize)?).into_owned())
            }
            vt::I1 => Value::Int(kind, int(1)? as i8 as i64),
            vt::UI1 => Value::Int(kind, int(1)?),
            vt::I2 | vt::BOOL => Value::Int(kind, int(2)? as i16 as i64),
            vt::UI2 => Value::Int(kind, int(2)?),
            vt::I8 | vt::UI8 | vt::R8 | vt::CY | vt::DATE => Value::Int(kind, int(8)?),
            vt::I4 | vt::INT | vt::ERROR | vt::HRESULT => Value::Int(kind, int(4)? as i32 as i64),
            _ => Value::Int(kind, int(4)?),
        })
    }
}

/// The functions and variables of a type: at `offset` the size of the
/// records, the records (functions first), then the member ids, the
/// names and the records' offsets, one each.
fn members(reader: &Reader, offset: usize, funcs: usize, vars: usize) -> Option<(Vec<Func>, Vec<Var>)> {
    let bytes = reader.bytes;
    let length = usize::try_from(i32_at(bytes, offset)?).ok()?;
    let records = offset + 4;
    let tail = records + length;
    let count = funcs + vars;
    let memid = |index: usize| i32_at(bytes, tail + index * 4);
    let name = |index: usize| i32_at(bytes, tail + (count + index) * 4);
    let record = |index: usize| i32_at(bytes, tail + (2 * count + index) * 4).and_then(|r| usize::try_from(r).ok()).map(|r| records + r);
    let mut out = Vec::new();
    let mut at = records;
    for index in 0..funcs {
        // Info (the record's size in its low word), the return type,
        // FUNCFLAGs, the vtable offset, FUNCDESC's size, FKCCIC (kind,
        // invoke kind, defaults, calling convention), the parameters
        // (all, optional), then optional fields as the size allows, the
        // defaults (with FKCCIC 0x1000) and the parameters' records
        // (type, name, PARAMFLAGs) at the end.
        let size = (i32_at(bytes, at)? & 0xFFFF) as usize;
        let (ret, flags, vtable, fkccic) = (i32_at(bytes, at + 4)?, i32_at(bytes, at + 8)?, i16_at(bytes, at + 12)?, i32_at(bytes, at + 16)?);
        let (nargs, optional) = (i16_at(bytes, at + 20)?.max(0) as usize, i16_at(bytes, at + 22)?);
        let has_defaults = fkccic & 0x1000 != 0;
        let fixed = size.checked_sub(nargs * 12 + if has_defaults { nargs * 4 } else { 0 })?;
        let field = |offset: usize| (fixed > offset).then(|| i32_at(bytes, at + offset)).flatten();
        let params_at = at + size - nargs * 12;
        let defaults_at = params_at - nargs * 4;
        let mut params = Vec::new();
        for n in 0..nargs {
            let entry = params_at + n * 12;
            let (desc, name_offset, pflags) = (i32_at(bytes, entry)?, i32_at(bytes, entry + 4)?, i32_at(bytes, entry + 8)? as u16);
            let default = (has_defaults && pflags & PARAMFLAG_FHASDEFAULT != 0).then(|| i32_at(bytes, defaults_at + n * 4).and_then(|v| reader.value(v))).flatten();
            params.push(Param { name: reader.name(name_offset), desc: reader.desc(desc, 0), flags: pflags, default });
        }
        let invoke = (fkccic >> 3 & 0xF) as u32;
        // A property's put shares its get's name, which the file may
        // give once.
        let name = reader.name(name(index)?).or_else(|| out.last().filter(|_| invoke != INVOKE_FUNC).map(|f: &Func| f.name.clone())).unwrap_or_default();
        out.push(Func {
            memid: memid(index)?,
            name,
            kind: (fkccic & 7) as u32,
            invoke,
            callconv: (fkccic >> 8 & 0xF) as u32,
            vtable: (vtable as u16) & !1,
            flags: flags as u16,
            ret: reader.desc(ret, 0),
            params,
            optional,
            help_context: field(24).unwrap_or(0) as u32,
            doc: field(28).and_then(|o| reader.string(o)),
        });
        at += size;
    }
    let mut vars_out = Vec::new();
    for index in funcs..count {
        // Info (size in its low byte), type, VARFLAGs, VARKIND, VARDESC's
        // size, the offset or constant, then optional fields.
        let at = record(index)?;
        let size = (i32_at(bytes, at)? & 0xFF) as usize;
        let (desc, flags, kind, value) = (i32_at(bytes, at + 4)?, i32_at(bytes, at + 8)?, i16_at(bytes, at + 12)?, i32_at(bytes, at + 16)?);
        let kind = kind as u32;
        vars_out.push(Var {
            memid: memid(index)?,
            name: reader.name(name(index)?).unwrap_or_default(),
            kind,
            flags: flags as u16,
            desc: reader.desc(desc, 0),
            offset: if kind == VAR_CONST { 0 } else { value as u32 },
            value: if kind == VAR_CONST { reader.value(value) } else { None },
            doc: (size > 24).then(|| i32_at(bytes, at + 24)).flatten().and_then(|o| reader.string(o)),
        });
    }
    Some((out, vars_out))
}

/// Parse a type library in the "MSFT" format (what MIDL and WIDL write).
/// None for anything else (the old "SLTG" format included).
pub fn parse(bytes: &[u8]) -> Option<TypeLib> {
    if bytes.get(..8)? != b"MSFT\x02\x00\x01\x00" {
        return None;
    }
    let header = |index: usize| i32_at(bytes, index * 4);
    let (posguid, lcid, varflags, version, flags, count) = (header(2)?, header(3)?, header(5)?, header(6)?, header(7)?, header(8)?);
    let (helpstring, help_context, name_offset, helpfile) = (header(9)?, header(11)?, header(14)?, header(15)?);
    if !(0..=0x1_0000).contains(&count) {
        return None;
    }
    // After the 0x54-byte header: the help DLL's string (with that
    // flag), the type descriptions' offsets, then the segment directory
    // (15 segments: offset, length, two reserved).
    let segments = 0x54 + if varflags & 0x100 != 0 { 4 } else { 0 } + 4 * count as usize;
    let segment = |index: usize| i32_at(bytes, segments + index * 16).filter(|&offset| offset >= 0).map(|offset| offset as usize);
    let length = |index: usize| i32_at(bytes, segments + index * 16 + 4).map_or(0, |n| n.max(0) as usize);
    let reader = Reader {
        bytes,
        guids: segment(5)?,
        names: segment(7)?,
        strings: segment(8),
        typedescs: segment(9).map(|at| (at, length(9))),
        custom: segment(11),
    };
    let type_table = segment(0)?;
    // Import records (12 bytes): flags (bit 16: the type is named by
    // its GUID), the library's record, the GUID's offset.
    let imports = segment(1)
        .map(|at| {
            (0..length(1) / 12)
                .map(|n| {
                    let entry = at + n * 12;
                    let by_guid = i32_at(bytes, entry).is_some_and(|f| f & 0x1_0000 != 0);
                    ((n * 12) as u32 | 1, by_guid.then(|| i32_at(bytes, entry + 8).and_then(|g| reader.guid(g))).flatten())
                })
                .collect()
        })
        .unwrap_or_default();
    // The libraries they are in: each import's file record (segment 2:
    // the library's GUID, LCID, version, then its file name).
    let import_libs = match (segment(1), segment(2)) {
        (Some(at), Some(files)) => (0..length(1) / 12)
            .filter_map(|n| {
                let entry = at + n * 12;
                let flags = i32_at(bytes, entry)?;
                let file = files + usize::try_from(i32_at(bytes, entry + 4)?).ok()?;
                let version = i32_at(bytes, file + 8)? as u32;
                let lib = ImportLib {
                    libid: reader.guid(i32_at(bytes, file)?)?,
                    lcid: i32_at(bytes, file + 4)? as u32,
                    major: version as u16,
                    minor: (version >> 16) as u16,
                    index: (flags & 0x1_0000 == 0).then(|| i32_at(bytes, entry + 8).map(|i| i as u32)).flatten(),
                };
                Some(((n * 12) as u32 | 1, lib))
            })
            .collect(),
        _ => Vec::new(),
    };
    let references = segment(3);
    let mut types = Vec::new();
    // Each type description's base: 0x64 bytes, one after another.
    for index in 0..count as usize {
        let base = type_table + index * 0x64;
        let field = |n: usize| i32_at(bytes, base + n * 4);
        let kind = (field(0)? & 0xF) as u32;
        let elements = field(6)? as u32;
        let (funcs, vars) = ((elements & 0xFFFF) as usize, (elements >> 16) as usize);
        let (funcs, vars) = if funcs + vars > 0 {
            usize::try_from(field(1)?).ok().and_then(|offset| members(&reader, offset, funcs, vars)).unwrap_or_default()
        } else {
            Default::default()
        };
        let implemented = field(21)?;
        let impl_count = i16_at(bytes, base + 0x4C)?.max(0) as usize;
        // A coclass's interfaces: a chain of records (HREFTYPE, flags,
        // custom data, next); another type's base: one HREFTYPE.
        let impls = match kind {
            TKIND_COCLASS => {
                let mut list = Vec::new();
                let mut next = implemented;
                while next >= 0 && list.len() < impl_count.max(1).min(256) {
                    let Some(at) = references.map(|r| r + next as usize) else { break };
                    list.push((i32_at(bytes, at)? as u32, i32_at(bytes, at + 4)? as u32));
                    next = i32_at(bytes, at + 12)?;
                }
                list
            }
            TKIND_INTERFACE | TKIND_DISPATCH if implemented != -1 => vec![(implemented as u32, 0)],
            _ => Vec::new(),
        };
        let version = field(14)? as u32;
        types.push(TypeInfo {
            kind,
            flags: field(12)? as u32,
            name: reader.name(field(13)?).unwrap_or_default(),
            guid: reader.guid(field(11)?),
            major: version as u16,
            minor: (version >> 16) as u16,
            alignment: ((field(0)? >> 11) & 0x1F) as u16,
            size: field(20)? as u32,
            vft: i16_at(bytes, base + 0x4E)? as u16,
            impls,
            alias: (kind == TKIND_ALIAS).then(|| reader.desc(implemented, 0)),
            funcs,
            vars,
            doc: reader.string(field(15)?),
            help_context: field(17)? as u32,
        });
    }
    Some(TypeLib {
        libid: reader.guid(posguid)?,
        lcid: lcid as u32,
        syskind: (varflags & 0xF) as u32,
        major: version as u16,
        minor: (version >> 16) as u16,
        flags: flags as u32,
        name: reader.name(name_offset).unwrap_or_default(),
        doc: reader.string(helpstring),
        help_file: reader.string(helpfile),
        help_context: help_context as u32,
        types,
        imports,
        import_libs,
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
    let version = version_key(lib.major, lib.minor);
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

/// The name of a library version's key: `major.minor` in hexadecimal, as
/// Windows' RegisterTypeLib writes it (Wine's `%x.%x`).
fn version_key(major: u16, minor: u16) -> String {
    format!("{major:x}.{minor:x}")
}

/// The registered version of `libid` that LoadRegTypeLib and
/// QueryPathOfRegTypeLib take for `major`.`minor`, as Windows (and Wine's
/// `find_typelib_key`) picks it among the library's version keys:
/// `major`.`minor` itself if it is there, else the highest minor of
/// `major` above `minor`; for 0xFFFF.0xFFFF the newest version
/// registered. A minor of 0xFFFF with a major of its own matches only
/// itself.
fn registered_version(token: &crate::win32::security::Token, libid: &[u8; 16], major: u16, minor: u16) -> Option<(u16, u16)> {
    let libid_text = crate::win32::shell::guid_text(libid);
    let versions = classes_roots(token)
        .iter()
        .flat_map(|root| registry::subkeys(&format!("{root}\\TypeLib\\{libid_text}")))
        .filter_map(|name| parse_version(&name))
        .collect::<Vec<_>>();
    pick_version(&versions, major, minor)
}

/// A version key's name (`1.a`) as major and minor.
fn parse_version(name: &str) -> Option<(u16, u16)> {
    let (major, minor) = name.split_once('.')?;
    Some((u16::from_str_radix(major, 16).ok()?, u16::from_str_radix(minor, 16).ok()?))
}

/// The version of `versions` that `major`.`minor` asks for (see
/// `registered_version`).
fn pick_version(versions: &[(u16, u16)], major: u16, minor: u16) -> Option<(u16, u16)> {
    if major == 0xFFFF && minor == 0xFFFF {
        return versions.iter().copied().max();
    }
    if versions.contains(&(major, minor)) {
        return Some((major, minor));
    }
    if minor == 0xFFFF {
        return None;
    }
    versions.iter().copied().filter(|&(v_major, v_minor)| v_major == major && v_minor >= minor).max()
}

/// HKEY_CLASSES_ROOT as it reads: the user's classes, then the machine's.
fn classes_roots(token: &crate::win32::security::Token) -> [String; 2] {
    [format!("{}\\Software\\Classes", token.hkcu().join("\\")), "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes".to_string()]
}

/// The file a registered library is kept in (LoadRegTypeLib,
/// QueryPathOfRegTypeLib): the version `registered_version` picks, its
/// folder for `lcid`, else the neutral language's; the platform's own
/// first.
pub fn registered_path(token: &crate::win32::security::Token, libid: &[u8; 16], major: u16, minor: u16, lcid: u32, x64: bool) -> Option<String> {
    let (major, minor) = registered_version(token, libid, major, minor)?;
    // The process's own platform, then the other one, as Windows'
    // QueryPathOfRegTypeLib.
    let platforms: &[&str] = if x64 { &["win64", "win32"] } else { &["win32", "win64"] };
    platforms.iter().find_map(|platform| registered_for(token, libid, major, minor, lcid, platform))
}

/// The file a library is registered as for one platform (`win32`,
/// `win64`): its version's folder for `lcid`, its primary language's,
/// else the neutral one's.
fn registered_for(token: &crate::win32::security::Token, libid: &[u8; 16], major: u16, minor: u16, lcid: u32, platform: &str) -> Option<String> {
    let classes = classes_roots(token);
    let key = format!("TypeLib\\{}\\{}", crate::win32::shell::guid_text(libid), version_key(major, minor));
    for root in &classes {
        // LOCALE_USER_DEFAULT (0x400) and LOCALE_SYSTEM_DEFAULT (0x800)
        // are the user's language, as ConvertDefaultLocale gives it (English,
        // 0x409): VLC's ActiveX control asks with LOCALE_USER_DEFAULT for
        // the library it registered as 409.
        let lcid = if matches!(lcid, 0x400 | 0x800) { 0x409 } else { lcid };
        for language in [lcid, lcid & 0x3FF, 0] {
            if let Some((1 | 2, data)) = registry::query(&format!("{root}\\{key}\\{language:x}\\{platform}"), "") {
                let text = String::from_utf8_lossy(&data).trim_end_matches('\0').to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    None
}

/// Delete the key at `path` if nothing is under it (RegDeleteKey).
fn delete_if_empty(path: &str) {
    if registry::key_exists(path) && registry::subkeys(path).is_empty() {
        registry::delete_key(path);
    }
}

/// UnRegisterTypeLib(ForUser): what RegisterTypeLib wrote for the library
/// `libid` `major`.`minor` of `lcid` and `syskind`, taken away as Windows
/// does: the library's interfaces (read from its registered file), its
/// language's file, and then, when no other language or platform is left,
/// the version's FLAGS and HELPDIR, the version and the library's key.
pub fn unregister(ctx: &ApiContext, token: &crate::win32::security::Token, libid: &[u8; 16], major: u16, minor: u16, lcid: u32, syskind: u32, for_user: bool) -> u64 {
    let platform = match syskind {
        0 => "win16",
        1 => "win32",
        3 => "win64",
        _ => return E_INVALIDARG,
    };
    let Some(path) = registered_for(token, libid, major, minor, lcid, platform) else {
        // Windows' answer for a library that is not registered.
        return TYPE_E_REGISTRYACCESS;
    };
    let root = if for_user { format!("{}\\Software\\Classes", token.hkcu().join("\\")) } else { "HKEY_CLASSES_ROOT".to_string() };
    let libid_text = crate::win32::shell::guid_text(libid);
    let Ok(library) = registry::write_path(token, &format!("{root}\\TypeLib\\{libid_text}")) else {
        return TYPE_E_REGISTRYACCESS;
    };
    let version = format!("{library}\\{}", version_key(major, minor));
    if !registry::key_exists(&version) {
        return TYPE_E_REGISTRYACCESS;
    }
    let Ok(lib) = load_file(ctx, &path) else {
        return TYPE_E_INVALIDSTATE;
    };
    for info in &lib.types {
        let automation = info.kind == TKIND_DISPATCH || (info.kind == TKIND_INTERFACE && info.flags & TYPEFLAG_FOLEAUTOMATION != 0);
        let Some(guid) = info.guid.filter(|_| automation) else { continue };
        let Ok(interface) = registry::write_path(token, &format!("{root}\\Interface\\{}", crate::win32::shell::guid_text(&guid))) else { continue };
        for sub in ["ProxyStubClsid", "ProxyStubClsid32", "TypeLib"] {
            delete_if_empty(&format!("{interface}\\{sub}"));
        }
        delete_if_empty(&interface);
    }
    let language = format!("{version}\\{lcid:x}");
    delete_if_empty(&format!("{language}\\{platform}"));
    delete_if_empty(&language);
    let others = registry::subkeys(&version).iter().any(|k| !k.eq_ignore_ascii_case("FLAGS") && !k.eq_ignore_ascii_case("HELPDIR"));
    if !others {
        delete_if_empty(&format!("{version}\\FLAGS"));
        delete_if_empty(&format!("{version}\\HELPDIR"));
        delete_if_empty(&version);
        delete_if_empty(&library);
    }
    registry::flush();
    S_OK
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
    if let Some(count) = super::typeinfo::arg_count(name).or_else(|| super::typecomp::arg_count(name)) {
        return Some(count);
    }
    Some(match name {
        "LoadTypeLib" => 2,
        "LoadTypeLibEx" | "RegisterTypeLib" | "RegisterTypeLibForUser" => 3,
        "LoadRegTypeLib" | "QueryPathOfRegTypeLib" | "UnRegisterTypeLib" | "UnRegisterTypeLibForUser" => 5,
        "TypeLib_QueryInterface" | "TypeLib_GetTypeInfo" | "TypeLib_GetTypeInfoType" | "TypeLib_GetTypeInfoOfGuid" => 3,
        "TypeLib_GetLibAttr" | "TypeLib_GetTypeComp" | "TypeLib_ReleaseTLibAttr" => 2,
        "TypeLib_GetDocumentation" => 6,
        "TypeLib_IsName" => 4,
        "TypeLib_FindName" => 6,
        "TypeLib_AddRef" | "TypeLib_Release" | "TypeLib_GetTypeInfoCount" => 1,
        _ => return None,
    })
}

/// The object: its vtable, its reference count, the library's number
/// (`typeinfo::library`), how many type descriptions, its TLIBATTR (32
/// bytes), then each description's kind.
fn layout(memory: &dyn GuestMemory) -> (u32, u32, u32, u32, u32) {
    let size = memory.ptr_size();
    (size, size + 4, size + 8, size + 12, size + 44)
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

/// A new `ITypeLib` for library `index` (`typeinfo::add_library`),
/// counted once. 0: out of memory.
pub fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: u32) -> u32 {
    let Some(lib) = super::typeinfo::library(ctx, index) else { return 0 };
    let (refs, number, count, attr, kinds) = layout(memory);
    let object = super::alloc(ctx, kinds + 4 * lib.types.len() as u32);
    if object == 0 {
        return 0;
    }
    crate::win32::set_vtable(ctx, memory, object, METHODS);
    let _ = memory.write_u32(object + refs, 1);
    let _ = memory.write_u32(object + number, index);
    let _ = memory.write_u32(object + count, lib.types.len() as u32);
    let _ = memory.write_bytes(object + attr, &lib_attr(&lib));
    for (n, info) in lib.types.iter().enumerate() {
        let _ = memory.write_u32(object + kinds + 4 * n as u32, info.kind);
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
    let index = super::typeinfo::add_library(ctx, lib);
    let object = new_object(ctx, memory, index);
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
        // (&libid, major, minor, lcid, &path): the file as a BSTR.
        "QueryPathOfRegTypeLib" => {
            if a[4] == 0 || a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            let Some(libid) = memory.read_bytes_at(a[0], 16).and_then(|b| <[u8; 16]>::try_from(b).ok()) else { return Some(E_INVALIDARG) };
            let token = ctx.shared.borrow().token.clone();
            let x64 = memory.ptr_size() == 8;
            let Some(path) = registered_path(&token, &libid, a[1] as u16, a[2] as u16, a[3] as u32, x64) else {
                return Some(TYPE_E_LIBNOTREGISTERED);
            };
            let bstr = crate::win32::ole::bstr_from(ctx, memory, &path);
            if bstr == 0 {
                return Some(E_OUTOFMEMORY);
            }
            write_ptr(memory, a[4], u64::from(bstr));
            S_OK
        }
        // (&libid, major, minor, lcid, syskind)
        "UnRegisterTypeLib" | "UnRegisterTypeLibForUser" => {
            let Some(libid) = memory.read_bytes_at(a[0], 16).and_then(|b| <[u8; 16]>::try_from(b).ok()).filter(|_| a[0] != 0) else {
                return Some(E_INVALIDARG);
            };
            let token = ctx.shared.borrow().token.clone();
            let result = unregister(ctx, &token, &libid, a[1] as u16, a[2] as u16, a[3] as u32, a[4] as u32, name == "UnRegisterTypeLibForUser");
            if std::env::var_os("OTW_TRACE_COM").is_some() {
                eprintln!("[com] {name} {} {}.{}: {result:#x}", crate::win32::shell::guid_text(&libid), a[1] as u16, a[2] as u16);
            }
            result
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
        _ => return method(ctx, memory, name, a).or_else(|| super::typeinfo::call(ctx, memory, name, a)).or_else(|| super::typecomp::call(ctx, memory, name, a)),
    })
}

fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let method = name.strip_prefix("TypeLib_")?;
    let this = a[0] as u32;
    let (refs, number, count, attr, kinds) = layout(memory);
    let index = read_u32(memory, this + number);
    let library = super::typeinfo::library(ctx, index);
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
        // (index, &typeinfo), (&guid, &typeinfo)
        "GetTypeInfo" | "GetTypeInfoOfGuid" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, a[2], 0);
            let Some(library) = library else { return Some(TYPE_E_ELEMENTNOTFOUND) };
            let wanted = if method == "GetTypeInfo" {
                Some(a[1] as u32).filter(|&n| (n as usize) < library.types.len())
            } else {
                let guid = memory.read_bytes_at(a[1], 16).unwrap_or_default();
                library.types.iter().position(|t| t.guid.is_some_and(|g| g[..] == guid[..])).map(|n| n as u32)
            };
            let Some(type_index) = wanted else { return Some(TYPE_E_ELEMENTNOTFOUND) };
            let object = super::typeinfo::new_object(ctx, memory, super::typeinfo::Desc { lib: index, index: type_index, view: super::typeinfo::View::Stored });
            if object == 0 {
                return Some(E_OUTOFMEMORY);
            }
            write_ptr(memory, a[2], u64::from(object));
            S_OK
        }
        // (index or -1 for the library, &name, &doc, &help context,
        // &help file)
        "GetDocumentation" => {
            let Some(library) = library else { return Some(TYPE_E_ELEMENTNOTFOUND) };
            let which = a[1] as i32;
            let (name, doc, help) = if which == -1 {
                (library.name.clone(), library.doc.clone(), library.help_context)
            } else if let Some(info) = usize::try_from(which).ok().and_then(|n| library.types.get(n)) {
                (info.name.clone(), info.doc.clone(), info.help_context)
            } else {
                return Some(TYPE_E_ELEMENTNOTFOUND);
            };
            for (at, text) in [(a[2], Some(name)), (a[3], doc), (a[5], library.help_file.clone())] {
                if at != 0 {
                    let bstr = text.map_or(0, |t| bstr_of(ctx, memory, &t));
                    write_ptr(memory, at, u64::from(bstr));
                }
            }
            if a[4] != 0 {
                let _ = memory.write_bytes_at(a[4], &help.to_le_bytes());
            }
            S_OK
        }
        // (name buffer, hash, &found): a type's or member's name, case
        // ignored; the buffer is given the library's case.
        "IsName" => {
            let Some(library) = library else { return Some(E_INVALIDARG) };
            let wanted = wide_arg(memory, a[1]);
            let found = names(&library).find(|n| n.eq_ignore_ascii_case(&wanted));
            if let Some(name) = &found {
                let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
                let _ = memory.write_bytes_at(a[1], &units);
            }
            if a[3] != 0 {
                let _ = memory.write_bytes_at(a[3], &u32::from(found.is_some()).to_le_bytes());
            }
            S_OK
        }
        // (name, hash, typeinfos, memids, &count): the types that have a
        // member (or are) of that name, up to the count asked for.
        "FindName" => {
            let Some(library) = library else { return Some(E_INVALIDARG) };
            let wanted = wide_arg(memory, a[1]);
            let max = memory.read_bytes_at(a[5], 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
            let mut found = 0u16;
            for (n, info) in library.types.iter().enumerate() {
                if found >= max {
                    break;
                }
                let memid = if info.name.eq_ignore_ascii_case(&wanted) {
                    Some(-1)
                } else {
                    info.funcs.iter().map(|f| (&f.name, f.memid)).chain(info.vars.iter().map(|v| (&v.name, v.memid))).find(|(name, _)| name.eq_ignore_ascii_case(&wanted)).map(|(_, m)| m)
                };
                let Some(memid) = memid else { continue };
                let object = super::typeinfo::new_object(ctx, memory, super::typeinfo::Desc { lib: index, index: n as u32, view: super::typeinfo::View::Stored });
                let size = u64::from(memory.ptr_size());
                write_ptr(memory, a[3] + u64::from(found) * size, u64::from(object));
                let _ = memory.write_bytes_at(a[4] + 4 * u64::from(found), &memid.to_le_bytes());
                found += 1;
            }
            let _ = memory.write_bytes_at(a[5], &found.to_le_bytes());
            S_OK
        }
        // (&comp): the library's type names bound (`typecomp`).
        "GetTypeComp" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let comp = super::typecomp::new_object(ctx, memory, None, index);
            write_ptr(memory, a[1], u64::from(comp));
            if comp == 0 { E_OUTOFMEMORY } else { S_OK }
        }
        _ => E_NOTIMPL,
    })
}

/// Every name a library has: its types' and their members'.
fn names(lib: &TypeLib) -> impl Iterator<Item = &String> {
    lib.types.iter().flat_map(|t| core::iter::once(&t.name).chain(t.funcs.iter().map(|f| &f.name)).chain(t.vars.iter().map(|v| &v.name)))
}

fn bstr_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let block = super::alloc(ctx, units.len() as u32 + 6);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_u32(block, units.len() as u32);
    let _ = memory.write_bytes(block + 4, &units);
    let _ = memory.write_bytes(block + 4 + units.len() as u32, &[0, 0]);
    block + 4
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
        drive_with_library(tag, 3)
    }

    /// A drive with C:\Thing\thing.dll, whose type library is for
    /// `syskind` (1: SYS_WIN32, 3: SYS_WIN64).
    fn drive_with_library(tag: &str, syskind: u32) -> std::path::PathBuf {
        let root = crate::win32::crt::TestDir::drive(&format!("typelib-{tag}")).kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        std::fs::create_dir_all(root.join("Thing")).unwrap();
        let dll = crate::kernel::resources::testing::image_with_types(syskind == 3, &["TYPELIB"], &[(0x8000_0000, 1, sample(syskind))]);
        std::fs::write(root.join("Thing").join("thing.dll"), dll).unwrap();
        root
    }

    /// A program's call of OLEAUT32's export `ordinal`, imported by
    /// ordinal, through the system call interface as its import makes it
    /// (a 32-bit one's arguments on its stack): its result.
    fn by_ordinal(ctx: &ApiContext, memory: &mut Sparse, ordinal: u16, args: &[u64]) -> u64 {
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        let import = ImportName::Ordinal(ordinal);
        let x64 = memory.ptr_size() == 8;
        let count = SystemCalls::arg_count(ctx, "OLEAUT32.dll", &import).unwrap_or_else(|| panic!("#{ordinal}: no implementation"));
        assert_eq!(count, args.len(), "#{ordinal}'s arguments");
        let call = if x64 {
            SystemCalls::call(ctx, memory, "OLEAUT32.dll", &import, &Args::new(args.to_vec(), true), 0)
        } else {
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            SystemCalls::call(ctx, memory, "OLEAUT32.dll", &import, &Args::narrow(&narrow), 0)
        };
        let outcome = call.unwrap_or_else(|| panic!("#{ordinal}: not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value)) & 0xFFFF_FFFF
    }

    fn value(path: &str) -> Option<String> {
        registry::query(path, "").map(|(_, d)| String::from_utf8_lossy(&d).trim_end_matches('\0').to_string())
    }

    /// LibreOffice's spsupp_x86.dll and spsupp_x64.dll (#681): their
    /// DllRegisterServer (ATL's) imports LoadTypeLib (#161) and
    /// RegisterTypeLib (#163) by ordinal, and DllUnregisterServer
    /// UnRegisterTypeLib (#186); in a 32-bit process and a 64-bit one alike.
    #[test]
    fn type_library_functions_imported_by_ordinal_register_and_unregister_a_library() {
        for (syskind, platform) in [(1, "win32"), (3, "win64")] {
            let root = drive_with_library(&format!("ordinal-{platform}"), syskind);
            let (ctx, mut memory) = if syskind == 3 { x64() } else { super::super::testing::x86() };
            admin(&ctx, true);
            memory.write_bytes(PATH as u32, &wide("C:\\Thing\\thing.dll")).unwrap();
            // LoadTypeLib(full path, &lib): loaded, not registered yet.
            assert_eq!(by_ordinal(&ctx, &mut memory, 161, &[PATH, OUT]), S_OK, "{platform}");
            let lib = if syskind == 3 { memory.read_u64(OUT as u32).unwrap() } else { u64::from(memory.read_u32(OUT as u32).unwrap()) };
            assert_ne!(lib, 0);
            let classes = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
            let version = format!("{classes}\\TypeLib\\{{A0A0A0A0-A0A0-A0A0-A0A0-A0A0A0A0A0A0}}\\1.2");
            assert!(!registry::key_exists(&version));
            // RegisterTypeLib(lib, path, NULL).
            assert_eq!(by_ordinal(&ctx, &mut memory, 163, &[lib, PATH, 0]), S_OK);
            assert_eq!(value(&format!("{version}\\409\\{platform}")).as_deref(), Some("C:\\Thing\\thing.dll"));
            let dual = format!("{classes}\\Interface\\{{A1A1A1A1-A1A1-A1A1-A1A1-A1A1A1A1A1A1}}");
            assert!(registry::key_exists(&format!("{dual}\\ProxyStubClsid32")));
            // QueryPathOfRegTypeLib(&libid, 1, 2, lcid, &path): a BSTR.
            memory.write_bytes(0x3000, &guid(0xA0)).unwrap();
            assert_eq!(by_ordinal(&ctx, &mut memory, 164, &[0x3000, 1, 2, 0x409, OUT + 8]), S_OK);
            let bstr = memory.read_u32(OUT as u32 + 8).unwrap();
            assert_eq!(super::super::testing::read_wide(&mut memory, bstr), "C:\\Thing\\thing.dll");
            assert_eq!(memory.read_u32(bstr - 4), Some(2 * 18), "its length in bytes before it");
            assert_eq!(by_ordinal(&ctx, &mut memory, 164, &[0x3000, 1, 3, 0x409, OUT + 8]), TYPE_E_LIBNOTREGISTERED);
            // LoadRegTypeLib (#162) and LoadTypeLibEx (#183).
            assert_eq!(by_ordinal(&ctx, &mut memory, 162, &[0x3000, 1, 2, 0x409, OUT]), S_OK);
            assert_eq!(by_ordinal(&ctx, &mut memory, 183, &[PATH, 2, OUT]), S_OK);
            // UnRegisterTypeLib(&libid, 1, 2, lcid, syskind): all of it gone.
            assert_eq!(by_ordinal(&ctx, &mut memory, 186, &[0x3000, 1, 2, 0x409, u64::from(syskind)]), S_OK);
            assert!(!registry::key_exists(&dual), "{platform}: the interface");
            assert!(!registry::key_exists(&format!("{classes}\\TypeLib\\{{A0A0A0A0-A0A0-A0A0-A0A0-A0A0A0A0A0A0}}")), "{platform}: the library");
            // Not registered any more.
            assert_eq!(by_ordinal(&ctx, &mut memory, 186, &[0x3000, 1, 2, 0x409, u64::from(syskind)]), TYPE_E_REGISTRYACCESS);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn unregistering_one_platform_keeps_the_others_and_the_language_neutral_keys_with_them() {
        let root = drive_with_dll("unregister-keep");
        let (ctx, mut memory) = x64();
        admin(&ctx, true);
        assert_eq!(load_ex(&ctx, &mut memory, "C:\\Thing\\thing.dll", REGKIND_REGISTER), S_OK);
        let classes = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
        let version = format!("{classes}\\TypeLib\\{{A0A0A0A0-A0A0-A0A0-A0A0-A0A0A0A0A0A0}}\\1.2");
        // The same library also registered for 32-bit programs.
        registry::set_string(&format!("{version}\\409\\win32"), "", b"C:\\Thing\\thing32.dll");
        memory.write_bytes(0x3000, &guid(0xA0)).unwrap();
        let call = |memory: &mut Sparse, name: &str, args: &[u64]| super::super::testing::call(&ctx, memory, name, args);
        // SYS_MAC: no such platform.
        assert_eq!(call(&mut memory, "UnRegisterTypeLib", &[0x3000, 1, 2, 0x409, 2]), E_INVALIDARG);
        assert_eq!(call(&mut memory, "UnRegisterTypeLib", &[0x3000, 1, 2, 0x409, 3]), S_OK);
        assert!(!registry::key_exists(&format!("{version}\\409\\win64")));
        assert_eq!(value(&format!("{version}\\409\\win32")).as_deref(), Some("C:\\Thing\\thing32.dll"), "the other platform's");
        assert!(registry::key_exists(&format!("{version}\\FLAGS")) && registry::key_exists(&format!("{version}\\HELPDIR")));
        // Its interfaces went with it, as Windows does.
        assert!(!registry::key_exists(&format!("{classes}\\Interface\\{{A1A1A1A1-A1A1-A1A1-A1A1-A1A1A1A1A1A1}}")));
        // Not elevated: the machine's classes may not be changed.
        admin(&ctx, false);
        assert_eq!(call(&mut memory, "UnRegisterTypeLib", &[0x3000, 1, 2, 0x409, 1]), TYPE_E_REGISTRYACCESS);
        assert!(registry::key_exists(&format!("{version}\\409\\win32")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_version_asked_for_is_matched_as_windows_find_typelib_key_does() {
        let versions = [(1, 1), (1, 2), (2, 5), (0x10, 0)];
        // 1.0: the highest minor of major 1.
        assert_eq!(pick_version(&versions, 1, 0), Some((1, 2)));
        assert_eq!(pick_version(&versions, 1, 1), Some((1, 1)), "the very version");
        assert_eq!(pick_version(&versions, 1, 3), None, "no minor high enough");
        assert_eq!(pick_version(&versions, 3, 0), None, "no such major");
        assert_eq!(pick_version(&versions, 2, 0), Some((2, 5)));
        // 0xFFFF.0xFFFF: the newest registered.
        assert_eq!(pick_version(&versions, 0xFFFF, 0xFFFF), Some((0x10, 0)));
        assert_eq!(pick_version(&[], 0xFFFF, 0xFFFF), None);
        // A minor of 0xFFFF with a major of its own: only itself.
        assert_eq!(pick_version(&versions, 1, 0xFFFF), None);
        // Version keys are hexadecimal.
        assert_eq!(parse_version("1.a"), Some((1, 10)));
        assert_eq!(parse_version("10.0"), Some((0x10, 0)));
        assert_eq!(parse_version("FLAGS"), None);
        assert_eq!(version_key(1, 10), "1.a");
    }

    /// LoadRegTypeLib(&libid, 1, 0, …) of a library registered as 1.2 and
    /// 1.a (#688): Windows hands back 1.a, the highest minor of major 1;
    /// 2.0 is not registered; 0xFFFF.0xFFFF is the newest.
    #[test]
    fn load_reg_type_lib_takes_the_newest_registered_minor_of_the_major_asked_for() {
        let root = drive_with_library("minor", 1);
        let (ctx, mut memory) = super::super::testing::x86();
        admin(&ctx, true);
        let library = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\TypeLib\\{B0B0B0B0-B0B0-B0B0-B0B0-B0B0B0B0B0B0}";
        registry::set_string(&format!("{library}\\1.2\\0\\win32"), "", b"C:\\Thing\\old.dll");
        registry::set_string(&format!("{library}\\1.a\\0\\win32"), "", b"C:\\Thing\\thing.dll");
        registry::set_string(&format!("{library}\\3.0\\0\\win32"), "", b"C:\\Thing\\three.dll");
        memory.write_bytes(0x3000, &guid(0xB0)).unwrap();
        let call = |memory: &mut Sparse, name: &str, args: &[u64]| super::super::testing::call(&ctx, memory, name, args);
        let path = |memory: &mut Sparse, major: u64, minor: u64| -> Option<String> {
            if call(memory, "QueryPathOfRegTypeLib", &[0x3000, major, minor, 0x409, OUT + 8]) != S_OK {
                return None;
            }
            let bstr = memory.read_u32(OUT as u32 + 8).unwrap();
            Some(super::super::testing::read_wide(memory, bstr))
        };
        assert_eq!(path(&mut memory, 1, 0).as_deref(), Some("C:\\Thing\\thing.dll"), "1.a, not 1.2");
        assert_eq!(path(&mut memory, 1, 2).as_deref(), Some("C:\\Thing\\old.dll"), "1.2 itself");
        assert_eq!(path(&mut memory, 1, 0xB), None, "no 1.b or above");
        assert_eq!(path(&mut memory, 2, 0), None, "no 2.x");
        assert_eq!(path(&mut memory, 0xFFFF, 0xFFFF).as_deref(), Some("C:\\Thing\\three.dll"), "the newest");
        assert_eq!(call(&mut memory, "LoadRegTypeLib", &[0x3000, 1, 0, 0x409, OUT]), S_OK);
        assert_ne!(memory.read_u32(OUT as u32), Some(0));
        assert_eq!(call(&mut memory, "LoadRegTypeLib", &[0x3000, 2, 0, 0x409, OUT]), TYPE_E_LIBNOTREGISTERED);
        let _ = std::fs::remove_dir_all(root);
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
        assert_eq!(call(&mut memory, "TypeLib_GetTypeInfo", &[object, 0, OUT + 24]), S_OK);
        assert!(memory.read_u64(OUT as u32 + 24).unwrap() != 0, "IThing's description");
        assert_eq!(call(&mut memory, "TypeLib_GetTypeInfo", &[object, 5, OUT + 24]), TYPE_E_ELEMENTNOTFOUND);
        assert_eq!(memory.read_u64(OUT as u32 + 24), Some(0));
        assert_eq!(call(&mut memory, "TypeLib_Release", &[object]), 1);
        assert_eq!(call(&mut memory, "TypeLib_Release", &[object]), 0);
        // Registered: LoadRegTypeLib finds it by its libid and version.
        memory.write_bytes(0x3000, &guid(0xA0)).unwrap();
        assert_eq!(call(&mut memory, "LoadRegTypeLib", &[0x3000, 1, 2, 0x409, OUT]), S_OK);
        assert!(memory.read_u64(OUT as u32).unwrap() != 0);
        // As VLC's ActiveX control asks for its own (#603): LOCALE_USER_DEFAULT
        // and LOCALE_SYSTEM_DEFAULT are the user's English.
        for lcid in [0x400, 0x800] {
            assert_eq!(call(&mut memory, "LoadRegTypeLib", &[0x3000, 1, 2, lcid, OUT]), S_OK, "{lcid:#x}");
        }
        assert_eq!(call(&mut memory, "LoadRegTypeLib", &[0x3000, 1, 2, 0x407, OUT]), TYPE_E_LIBNOTREGISTERED, "German");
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
