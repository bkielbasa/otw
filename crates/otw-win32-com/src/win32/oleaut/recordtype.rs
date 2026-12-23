//! A record's description as GetRecordInfoFromTypeInfo reads it from its
//! ITypeInfo (sa1609.c round rc1635): the record's GUID, name and size,
//! and each field's name, offset and kind. The type information is asked
//! through its methods (GetTypeAttr, GetVarDesc, GetDocumentation,
//! GetRefTypeInfo), OTW's own ITypeInfo directly, a program's through its
//! vtable; the structures they hand out are read at the process's
//! pointer width.
//!
//! As on Windows: a TKIND_RECORD with a GUID is described, an alias of
//! one as the record it names; any other kind, or a record without a
//! GUID, is E_INVALIDARG; a field of a pointer type TYPE_E_UNSUPFORMAT.
//! An enum's field is its 4 bytes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::abi::Mem;
use super::value::*;
use crate::win32::nt6::typeinfo;

/// TYPE_E_UNSUPFORMAT: a field of a type a record cannot hold (a pointer).
pub const TYPE_E_UNSUPFORMAT: u32 = 0x8002_8019;
const E_NOTIMPL: u32 = 0x8000_4001;

const TKIND_ENUM: u32 = 0;
const TKIND_RECORD: u32 = 1;
const TKIND_ALIAS: u32 = 6;
const VAR_PERINSTANCE: u32 = 0;
const MEMBERID_NIL: u64 = 0xFFFF_FFFF;
/// TYPEDESC VARTYPEs a field may have beyond a VARIANT's.
const VT_HRESULT: u16 = 25;
const VT_PTR: u16 = 26;
const VT_SAFEARRAY: u16 = 27;
const VT_CARRAY: u16 = 28;
const VT_USERDEFINED: u16 = 29;
const VT_LPSTR: u16 = 30;
const VT_LPWSTR: u16 = 31;

/// What a field holds, for clearing and copying it.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Bytes copied as they are (numbers, an enum's value).
    Plain,
    Bstr,
    Variant,
    /// An IUnknown or IDispatch pointer.
    Interface,
    /// A SAFEARRAY pointer.
    Array,
    /// A record inside the record.
    Record(Box<Record>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: Vec<u16>,
    pub offset: u32,
    /// Its VARTYPE as a VARIANT holds it (VT_RECORD for a record, VT_I4
    /// for an enum, VT_ARRAY | element type for a safe array).
    pub vt: u16,
    pub kind: Kind,
}

/// A record type.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub guid: [u8; 16],
    pub name: Vec<u16>,
    pub size: u32,
    pub fields: Vec<Field>,
    /// The ITypeInfo it was read from (one reference kept by its
    /// IRecordInfo).
    pub typeinfo: u64,
}

/// One of the type information's methods: `slot` in ITypeInfo's vtable,
/// `name` OTW's own.
fn ti_call(mem: &mut Mem, ti: u64, slot: u32, name: &str, args: &[u64]) -> u32 {
    if typeinfo::ours(mem.ctx, &mut *mem.memory, ti).is_some() {
        let mut all = vec![ti];
        all.extend_from_slice(args);
        return typeinfo::call(mem.ctx, &mut *mem.memory, name, &all).map_or(E_NOTIMPL, |v| v as u32);
    }
    typeinfo::call_method(&mut *mem.memory, ti, slot, args).map_or(E_NOTIMPL, |v| v as u32)
}

/// A pointer out of a method into a slot of our own: the method's answer
/// and the pointer.
fn ask_ptr(mem: &mut Mem, ti: u64, slot: u32, name: &str, before: &[u64]) -> (u32, u64) {
    let out = mem.alloc(8);
    let mut args = before.to_vec();
    args.push(out);
    let hr = ti_call(mem, ti, slot, name, &args);
    let value = mem.ptr_at(out);
    mem.free(out);
    (hr, if hr == S_OK { value } else { 0 })
}

pub fn add_ref(mem: &mut Mem, ti: u64) {
    ti_call(mem, ti, 1, "TypeInfo_AddRef", &[]);
}

pub fn release(mem: &mut Mem, ti: u64) {
    ti_call(mem, ti, 2, "TypeInfo_Release", &[]);
}

/// What TYPEATTR says of a type.
struct Attr {
    guid: [u8; 16],
    size: u32,
    kind: u32,
    vars: u16,
    /// An alias's TYPEDESC: its VARTYPE and HREFTYPE.
    alias: (u16, u32),
}

fn attr(mem: &mut Mem, ti: u64) -> Result<Attr, u32> {
    let (hr, at) = ask_ptr(mem, ti, 3, "TypeInfo_GetTypeAttr", &[]);
    if hr != S_OK || at == 0 {
        return Err(if hr == S_OK { E_INVALIDARG } else { hr });
    }
    let p = u64::from(mem.ptr);
    let mut guid = [0u8; 16];
    guid.copy_from_slice(&mem.read(at, 16));
    let attr = Attr {
        guid,
        size: mem.u32(at + 32 + p),
        kind: mem.u32(at + 36 + p),
        vars: mem.u16(at + 42 + p),
        alias: (mem.u16(at + 56 + 2 * p), mem.u32(at + 56 + p)),
    };
    ti_call(mem, ti, 19, "TypeInfo_ReleaseTypeAttr", &[at]);
    Ok(attr)
}

/// The name GetDocumentation gives member `memid` (MEMBERID_NIL: the type).
fn name_of(mem: &mut Mem, ti: u64, memid: u64) -> Vec<u16> {
    let out = mem.alloc(8);
    let hr = ti_call(mem, ti, 12, "TypeInfo_GetDocumentation", &[memid, out, 0, 0, 0]);
    let bstr = if hr == S_OK { mem.ptr_at(out) } else { 0 };
    mem.free(out);
    let name = mem.bstr(bstr).unwrap_or_default();
    mem.free_bstr(bstr);
    name
}

/// The type `href` names, described (a record) or what a field of it is.
fn user_defined(mem: &mut Mem, ti: u64, href: u32, depth: u32) -> Result<(u16, Kind), u32> {
    let (hr, other) = ask_ptr(mem, ti, 14, "TypeInfo_GetRefTypeInfo", &[u64::from(href)]);
    if hr != S_OK || other == 0 {
        return Err(if hr == S_OK { E_INVALIDARG } else { hr });
    }
    let found = attr(mem, other).and_then(|a| match a.kind {
        TKIND_ENUM => Ok((VT_I4, Kind::Plain)),
        TKIND_RECORD => describe_record(mem, other, a, depth + 1).map(|r| (VT_RECORD, Kind::Record(Box::new(r)))),
        TKIND_ALIAS => field_kind(mem, other, a.alias.0, a.alias.1, 0, depth + 1),
        _ => Err(TYPE_E_UNSUPFORMAT),
    });
    if !matches!(found, Ok((_, Kind::Record(_)))) {
        release(mem, other);
    }
    found
}

/// A field of TYPEDESC VARTYPE `vt` (`href` a user-defined type's,
/// `element` a safe array's element type): its VARIANT type and kind.
fn field_kind(mem: &mut Mem, ti: u64, vt: u16, href: u32, element: u16, depth: u32) -> Result<(u16, Kind), u32> {
    if depth > 16 {
        return Err(TYPE_E_UNSUPFORMAT);
    }
    Ok(match vt {
        VT_BSTR => (vt, Kind::Bstr),
        VT_VARIANT => (vt, Kind::Variant),
        VT_UNKNOWN | VT_DISPATCH => (vt, Kind::Interface),
        VT_SAFEARRAY => (VT_ARRAY | element, Kind::Array),
        VT_USERDEFINED => return user_defined(mem, ti, href, depth),
        VT_HRESULT => (VT_ERROR, Kind::Plain),
        VT_PTR | VT_CARRAY | VT_LPSTR | VT_LPWSTR => return Err(TYPE_E_UNSUPFORMAT),
        _ if element_size(vt, mem.ptr) != 0 => (vt, Kind::Plain),
        _ => return Err(TYPE_E_UNSUPFORMAT),
    })
}

/// The fields of record `ti` (its TYPEATTR `a`).
fn describe_record(mem: &mut Mem, ti: u64, a: Attr, depth: u32) -> Result<Record, u32> {
    let p = u64::from(mem.ptr);
    let mut fields = Vec::new();
    for index in 0..a.vars {
        let (hr, vd) = ask_ptr(mem, ti, 6, "TypeInfo_GetVarDesc", &[u64::from(index)]);
        if hr != S_OK || vd == 0 {
            release_fields(mem, &fields);
            return Err(if hr == S_OK { E_INVALIDARG } else { hr });
        }
        let memid = mem.u32(vd);
        let offset = mem.u32(vd + 2 * p);
        let union = mem.ptr_at(vd + 3 * p);
        let vt = mem.u16(vd + 4 * p);
        let kind = mem.u32(vd + 7 * p + 4);
        let element = if vt == VT_SAFEARRAY && union != 0 { mem.u16(union + p) } else { 0 };
        ti_call(mem, ti, 21, "TypeInfo_ReleaseVarDesc", &[vd]);
        if kind != VAR_PERINSTANCE {
            continue;
        }
        match field_kind(mem, ti, vt, union as u32, element, depth) {
            Ok((vt, kind)) => {
                let name = name_of(mem, ti, u64::from(memid));
                fields.push(Field { name, offset, vt, kind });
            }
            Err(hr) => {
                release_fields(mem, &fields);
                return Err(hr);
            }
        }
    }
    let name = name_of(mem, ti, MEMBERID_NIL);
    Ok(Record { guid: a.guid, name, size: a.size, fields, typeinfo: ti })
}

/// The type information records inside `fields` keep, let go of.
fn release_fields(mem: &mut Mem, fields: &[Field]) {
    for field in fields {
        if let Kind::Record(inner) = &field.kind {
            release_fields(mem, &inner.fields);
            release(mem, inner.typeinfo);
        }
    }
}

/// Record `ti` described for GetRecordInfoFromTypeInfo; one reference to
/// it (and to each record type inside) taken. An alias stands for the
/// record it names.
pub fn describe(mem: &mut Mem, ti: u64) -> Result<Record, u32> {
    let a = attr(mem, ti)?;
    match a.kind {
        TKIND_RECORD if a.guid != [0; 16] => {
            let record = describe_record(mem, ti, a, 0)?;
            add_ref(mem, ti);
            Ok(record)
        }
        TKIND_ALIAS if a.alias.0 == VT_USERDEFINED => {
            let (hr, other) = ask_ptr(mem, ti, 14, "TypeInfo_GetRefTypeInfo", &[u64::from(a.alias.1)]);
            if hr != S_OK || other == 0 {
                return Err(E_INVALIDARG);
            }
            let found = describe(mem, other);
            release(mem, other);
            found
        }
        _ => Err(E_INVALIDARG),
    }
}

/// The references `record` keeps, let go of (its IRecordInfo's last
/// Release).
pub fn forget(mem: &mut Mem, record: &Record) {
    release_fields(mem, &record.fields);
    release(mem, record.typeinfo);
}
