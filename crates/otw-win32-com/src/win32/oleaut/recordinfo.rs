//! IRecordInfo over a record's type information (sa1609.c round rc1635,
//! runs 51330809049 and 51331993793): GetRecordInfoFromTypeInfo and
//! GetRecordInfoFromGuids, and the object's methods, as .NET's COM interop
//! and VB6 programs use them to pass user-defined types in VARIANTs and
//! SAFEARRAYs.
//!
//! What Windows does, and so OTW:
//! - one object per record GUID in a process: asked again (from the same
//!   or another ITypeInfo of the type, or by GUIDs) the same object comes
//!   back with one more reference; the process keeps one reference of its
//!   own, the object one of the type information;
//! - RecordInit zeroes the whole record; RecordClear frees the strings,
//!   clears the VARIANTs, releases the interfaces, destroys the arrays and
//!   clears the records inside, setting those fields to 0 and leaving
//!   numbers alone; RecordCopy clears the destination first, then copies
//!   deep; RecordCreate and RecordCreateCopy give task memory, RecordDestroy
//!   clears and frees it; a NULL record is E_INVALIDARG;
//! - GetField copies a field into a cleared VARIANT (a DECIMAL's 16 bytes
//!   over the whole VARIANT, so its type is the DECIMAL's reserved word, 0);
//!   GetFieldNoCopy gives VT_BYREF | the field's type pointing at the
//!   field; field names are matched without regard to case, an unknown
//!   one is TYPE_E_FIELDNOTFOUND;
//! - PutField (INVOKE_PROPERTYPUT, or INVOKE_PROPERTYPUTREF for an
//!   interface) converts the value to the field's type as
//!   VariantChangeType does (DISP_E_OVERFLOW, DISP_E_TYPEMISMATCH leave
//!   the field as it was) and copies it in; a VARIANT field takes a copy
//!   as it is, a record field a record of its own type, an array field an
//!   array of its own type (else E_INVALIDARG); PutFieldNoCopy takes the
//!   value as it is, only of the field's own type (else
//!   DISP_E_TYPEMISMATCH), the old value let go of;
//! - IsMatchingType is TRUE for the same record type only (a program's
//!   own IRecordInfo is not asked).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::rc::Rc;

use super::abi::Mem;
use super::recordtype::{self, Kind, Record};
use super::value::*;
use super::{safearray, variant};

/// TYPE_E_FIELDNOTFOUND, TYPE_E_ELEMENTNOTFOUND.
pub const TYPE_E_FIELDNOTFOUND: u32 = 0x8002_8017;
const INVOKE_PROPERTYPUT: u64 = 4;
const INVOKE_PROPERTYPUTREF: u64 = 8;
/// LOCALE_USER_DEFAULT, the locale PutField converts in.
const LOCALE_USER_DEFAULT: u32 = 0x400;

/// IID_IRecordInfo {0000002F-0000-0000-C000-000000000046}.
const IID_IRECORDINFO: [u8; 16] = [0x2F, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// IRecordInfo's methods, in vtable order.
const METHODS: [&str; 19] = [
    "OA_RecordInfo_QueryInterface",
    "OA_RecordInfo_AddRef",
    "OA_RecordInfo_Release",
    "OA_RecordInfo_RecordInit",
    "OA_RecordInfo_RecordClear",
    "OA_RecordInfo_RecordCopy",
    "OA_RecordInfo_GetGuid",
    "OA_RecordInfo_GetName",
    "OA_RecordInfo_GetSize",
    "OA_RecordInfo_GetTypeInfo",
    "OA_RecordInfo_GetField",
    "OA_RecordInfo_GetFieldNoCopy",
    "OA_RecordInfo_PutField",
    "OA_RecordInfo_PutFieldNoCopy",
    "OA_RecordInfo_GetFieldNames",
    "OA_RecordInfo_IsMatchingType",
    "OA_RecordInfo_RecordCreate",
    "OA_RecordInfo_RecordCreateCopy",
    "OA_RecordInfo_RecordDestroy",
];

struct Object {
    refs: u32,
    record: Rc<Record>,
}

/// The process's IRecordInfo objects, by address, by the ITypeInfo they
/// describe (Windows gives one object per ITypeInfo again) and by record
/// GUID (the first one made, for GetRecordInfoFromGuids of a library no
/// longer registered).
#[derive(Default)]
pub struct State {
    objects: HashMap<u64, Object>,
    by_typeinfo: HashMap<u64, u64>,
    by_guid: HashMap<[u8; 16], u64>,
}

pub fn methods() -> impl Iterator<Item = &'static str> {
    METHODS.into_iter()
}

/// The signature of the exports and methods here.
pub fn signature(name: &str) -> Option<&'static str> {
    if let Some(method) = name.strip_prefix("OA_RecordInfo_") {
        return Some(match method {
            "QueryInterface" | "RecordCopy" | "GetFieldNames" | "RecordCreateCopy" => "ppp",
            "AddRef" | "Release" | "RecordCreate" => "p",
            "RecordInit" | "RecordClear" | "GetGuid" | "GetName" | "GetSize" | "GetTypeInfo" | "IsMatchingType" | "RecordDestroy" => "pp",
            "GetField" => "pppp",
            "GetFieldNoCopy" => "ppppp",
            "PutField" | "PutFieldNoCopy" => "puppp",
            _ => return None,
        });
    }
    Some(match name {
        "GetRecordInfoFromTypeInfo" => "pp",
        "GetRecordInfoFromGuids" => "puuupp",
        _ => return None,
    })
}

fn record_of(mem: &Mem, object: u64) -> Option<Rc<Record>> {
    mem.ctx.shared.borrow().ext.find::<State>()?.objects.get(&object).map(|o| o.record.clone())
}

/// The record type of one of OTW's IRecordInfo objects.
pub fn record(mem: &Mem, object: u64) -> Option<Rc<Record>> {
    record_of(mem, object)
}

fn add_ref(mem: &mut Mem, object: u64) -> u32 {
    let mut shared = mem.ctx.shared.borrow_mut();
    let Some(o) = shared.ext.get_mut::<State>().objects.get_mut(&object) else { return 0 };
    o.refs += 1;
    o.refs
}

/// What the objects are kept by for the ITypeInfo `ti`: OTW's own
/// ITypeInfo objects by the type they show (GetRefTypeInfo makes a new
/// object each time, where Windows gives the one it has), others by
/// address.
fn ti_key(mem: &mut Mem, ti: u64) -> u64 {
    match crate::win32::nt6::typeinfo::ours(mem.ctx, &mut *mem.memory, ti) {
        Some(desc) => 1 << 63 | u64::from(desc.lib) << 32 | u64::from(desc.index) << 1 | u64::from(desc.view == crate::win32::nt6::typeinfo::View::Interface),
        None => ti,
    }
}

/// The object for `record` (its references taken): the one the process
/// has for its ITypeInfo, else a new one; a reference given to the caller.
fn object_for(mem: &mut Mem, record: Record) -> Result<u64, u32> {
    let key = ti_key(mem, record.typeinfo);
    let known = mem.ctx.shared.borrow().ext.find::<State>().and_then(|s| s.by_typeinfo.get(&key).copied());
    if let Some(object) = known {
        recordtype::forget(mem, &record);
        add_ref(mem, object);
        return Ok(object);
    }
    let object = mem.alloc(mem.ptr);
    if object == 0 {
        recordtype::forget(mem, &record);
        return Err(E_OUTOFMEMORY);
    }
    crate::win32::set_vtable(mem.ctx, &mut *mem.memory, object as u32, &METHODS);
    let (guid, ti) = (record.guid, key);
    let mut shared = mem.ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.objects.insert(object, Object { refs: 2, record: Rc::new(record) });
    state.by_typeinfo.insert(ti, object);
    state.by_guid.entry(guid).or_insert(object);
    Ok(object)
}

/// GetRecordInfoFromTypeInfo(typeinfo, &info).
pub fn from_typeinfo(mem: &mut Mem, ti: u64, out: u64) -> u32 {
    if ti == 0 || out == 0 {
        return E_INVALIDARG;
    }
    match recordtype::describe(mem, ti).and_then(|record| object_for(mem, record)) {
        Ok(object) => {
            mem.put_ptr(out, object);
            S_OK
        }
        Err(hr) => hr,
    }
}

/// GetRecordInfoFromGuids(&libid, major, minor, lcid, &guid, &info): the
/// type of that GUID in the library LoadRegTypeLib finds; for a library
/// not found, the record the process already has for the GUID (Windows
/// answers it even after its library is unregistered, and for any
/// version or locale).
pub fn from_guids(mem: &mut Mem, a: &[u64]) -> u32 {
    let (libid, guid, out) = (a[0], a[4], a[5]);
    if libid == 0 || guid == 0 || out == 0 {
        return E_INVALIDARG;
    }
    let slot = mem.alloc(8);
    let hr = crate::win32::nt6::call(mem.ctx, &mut *mem.memory, "LoadRegTypeLib", &[a[0], a[1], a[2], a[3], slot]).map_or(TYPE_E_LIBNOTREGISTERED, |o| o.value);
    let library = mem.ptr_at(slot);
    if hr != S_OK {
        mem.free(slot);
        let mut key = [0u8; 16];
        key.copy_from_slice(&mem.read(guid, 16));
        let known = mem.ctx.shared.borrow().ext.find::<State>().and_then(|s| s.by_guid.get(&key).copied());
        let Some(object) = known else { return hr };
        add_ref(mem, object);
        mem.put_ptr(out, object);
        return S_OK;
    }
    mem.put_ptr(slot, 0);
    let hr = crate::win32::nt6::call(mem.ctx, &mut *mem.memory, "TypeLib_GetTypeInfoOfGuid", &[library, guid, slot]).map_or(E_INVALIDARG, |o| o.value);
    let ti = mem.ptr_at(slot);
    mem.free(slot);
    mem.release(library);
    if hr != S_OK {
        return hr;
    }
    let hr = from_typeinfo(mem, ti, out);
    recordtype::release(mem, ti);
    hr
}

// ── Records in guest memory ──────────────────────────────────────────

/// The fields of `record` at `at` let go of: strings freed, VARIANTs
/// cleared, interfaces released, arrays destroyed (those fields 0), the
/// records inside cleared.
pub fn clear(mem: &mut Mem, record: &Record, at: u64) {
    for field in &record.fields {
        let place = at + u64::from(field.offset);
        match &field.kind {
            Kind::Plain => {}
            Kind::Bstr => {
                let s = mem.ptr_at(place);
                mem.free_bstr(s);
                mem.put_ptr(place, 0);
            }
            Kind::Variant => {
                variant::clear(mem, place);
            }
            Kind::Interface => {
                let object = mem.ptr_at(place);
                mem.release(object);
                mem.put_ptr(place, 0);
            }
            Kind::Array => {
                let sa = mem.ptr_at(place);
                safearray::destroy(mem, sa);
                mem.put_ptr(place, 0);
            }
            Kind::Record(inner) => clear(mem, inner, place),
        }
    }
}

fn copy_bstr(mem: &mut Mem, s: u64) -> u64 {
    match mem.bstr(s) {
        Some(units) => mem.alloc_bstr(&units),
        None => 0,
    }
}

fn copy_array(mem: &mut Mem, sa: u64) -> u64 {
    if sa == 0 {
        return 0;
    }
    let out = mem.alloc(8);
    safearray::copy(mem, sa, out);
    let copied = mem.ptr_at(out);
    mem.free(out);
    copied
}

/// `record` at `from` copied deep over `to` (whose fields hold nothing).
fn copy_into(mem: &mut Mem, record: &Record, from: u64, to: u64) {
    let bytes = mem.read(from, record.size as usize);
    mem.write(to, &bytes);
    copy_fixups(mem, record, from, to);
}

fn copy_fixups(mem: &mut Mem, record: &Record, from: u64, to: u64) {
    for field in &record.fields {
        let (src, dst) = (from + u64::from(field.offset), to + u64::from(field.offset));
        match &field.kind {
            Kind::Plain => {}
            Kind::Bstr => {
                let s = mem.ptr_at(src);
                let copied = copy_bstr(mem, s);
                mem.put_ptr(dst, copied);
            }
            Kind::Variant => {
                mem.put_u16(dst, VT_EMPTY);
                variant::copy(mem, dst, src);
            }
            Kind::Interface => {
                let object = mem.ptr_at(src);
                mem.add_ref(object);
            }
            Kind::Array => {
                let sa = mem.ptr_at(src);
                let copied = copy_array(mem, sa);
                mem.put_ptr(dst, copied);
            }
            Kind::Record(inner) => copy_fixups(mem, inner, src, dst),
        }
    }
}

/// RecordCopy: `to` cleared, then `from` copied into it.
pub fn copy(mem: &mut Mem, record: &Record, from: u64, to: u64) {
    clear(mem, record, to);
    copy_into(mem, record, from, to);
}

/// A new record in task memory (zeroed), or 0.
fn create(mem: &mut Mem, record: &Record) -> u64 {
    mem.alloc(record.size.max(1))
}

fn find_field<'r>(mem: &mut Mem, record: &'r Record, name: u64) -> Option<&'r recordtype::Field> {
    let wanted = String::from_utf16_lossy(&mem.wide(name)?).to_lowercase();
    record.fields.iter().find(|f| String::from_utf16_lossy(&f.name).to_lowercase() == wanted)
}

/// The IRecordInfo of a record inside another (its own object, one
/// reference given).
fn inner_info(mem: &mut Mem, inner: &Record) -> u64 {
    match recordtype::describe(mem, inner.typeinfo).and_then(|r| object_for(mem, r)) {
        Ok(object) => object,
        Err(_) => 0,
    }
}

/// GetField(record, name, &variant).
fn get_field(mem: &mut Mem, record: &Record, at: u64, name: u64, var: u64, nocopy: bool) -> u32 {
    if at == 0 || name == 0 || var == 0 {
        return E_INVALIDARG;
    }
    let Some(field) = find_field(mem, record, name) else { return TYPE_E_FIELDNOTFOUND };
    let field = field.clone();
    let hr = variant::clear(mem, var);
    if hr != S_OK {
        return hr;
    }
    let place = at + u64::from(field.offset);
    let p = u64::from(mem.ptr);
    if nocopy {
        let vt = if field.kind == Kind::Variant { VT_VARIANT } else { field.vt };
        mem.put_u16(var, VT_BYREF | vt);
        mem.put_ptr(var + 8, place);
        if let Kind::Record(inner) = &field.kind {
            // The record's own IRecordInfo beside it, as a VT_RECORD has.
            let info = inner_info(mem, inner);
            method(mem, "OA_RecordInfo_Release", &[info]);
            mem.put_ptr(var + 8 + p, info);
        }
        return S_OK;
    }
    match &field.kind {
        Kind::Plain if field.vt == VT_DECIMAL => {
            // The 16 bytes over the whole VARIANT: its type the DECIMAL's
            // reserved word.
            let bytes = mem.read(place, 16);
            mem.write(var, &bytes);
        }
        Kind::Plain => {
            let size = element_size(field.vt, mem.ptr).max(1) as usize;
            let bytes = mem.read(place, size);
            mem.put_u16(var, field.vt);
            mem.write(var + 8, &bytes);
        }
        Kind::Bstr => {
            let s = mem.ptr_at(place);
            let copied = copy_bstr(mem, s);
            mem.put_u16(var, VT_BSTR);
            mem.put_ptr(var + 8, copied);
        }
        Kind::Variant => return variant::copy(mem, var, place),
        Kind::Interface => {
            let object = mem.ptr_at(place);
            mem.add_ref(object);
            mem.put_u16(var, field.vt);
            mem.put_ptr(var + 8, object);
        }
        Kind::Array => {
            let sa = mem.ptr_at(place);
            let copied = copy_array(mem, sa);
            mem.put_u16(var, field.vt);
            mem.put_ptr(var + 8, copied);
        }
        Kind::Record(inner) => {
            let info = inner_info(mem, inner);
            let new = create(mem, inner);
            if new == 0 {
                return E_OUTOFMEMORY;
            }
            copy_into(mem, inner, place, new);
            mem.put_u16(var, VT_RECORD);
            mem.put_ptr(var + 8, new);
            mem.put_ptr(var + 8 + p, info);
        }
    }
    S_OK
}

/// Whether `info` is an IRecordInfo of record type `record`.
fn same_type(mem: &Mem, info: u64, record: &Record) -> bool {
    record_of(mem, info).is_some_and(|r| r.guid == record.guid)
}

/// PutField(flags, record, name, &variant) and PutFieldNoCopy.
fn put_field(mem: &mut Mem, record: &Record, flags: u64, at: u64, name: u64, var: u64, nocopy: bool) -> u32 {
    if at == 0 || name == 0 || var == 0 || flags != INVOKE_PROPERTYPUT && flags != INVOKE_PROPERTYPUTREF {
        return E_INVALIDARG;
    }
    let Some(field) = find_field(mem, record, name) else { return TYPE_E_FIELDNOTFOUND };
    let field = field.clone();
    if flags == INVOKE_PROPERTYPUTREF && field.kind != Kind::Interface {
        return E_INVALIDARG;
    }
    let place = at + u64::from(field.offset);
    let p = u64::from(mem.ptr);
    let vt = mem.u16(var);
    match &field.kind {
        Kind::Variant => {
            if nocopy {
                variant::clear(mem, place);
                let bytes = mem.read(var, variant_size(mem.ptr) as usize);
                mem.write(place, &bytes);
                return S_OK;
            }
            // A copy of what the VARIANT holds, as it is.
            let size = variant_size(mem.ptr);
            let tmp = mem.alloc(size);
            let hr = variant::copy(mem, tmp, var);
            if hr == S_OK {
                variant::clear(mem, place);
                let bytes = mem.read(tmp, size as usize);
                mem.write(place, &bytes);
            }
            mem.free(tmp);
            hr
        }
        Kind::Record(inner) => {
            let info = mem.ptr_at(var + 8 + p);
            let from = mem.ptr_at(var + 8);
            if vt != VT_RECORD || from == 0 || !same_type(mem, info, inner) {
                return E_INVALIDARG;
            }
            copy(mem, inner, from, place);
            S_OK
        }
        Kind::Array if !nocopy => {
            if vt != field.vt {
                return E_INVALIDARG;
            }
            let sa = mem.ptr_at(var + 8);
            let copied = copy_array(mem, sa);
            let old = mem.ptr_at(place);
            safearray::destroy(mem, old);
            mem.put_ptr(place, copied);
            S_OK
        }
        _ if nocopy => {
            if vt != field.vt {
                return DISP_E_TYPEMISMATCH;
            }
            let value = mem.read(var + 8, field_size(mem, &field));
            clear_field(mem, &field, place);
            if field.vt == VT_DECIMAL {
                let bytes = mem.read(var, 16);
                mem.write(place, &bytes);
                mem.put_u16(place, 0);
            } else {
                mem.write(place, &value);
            }
            S_OK
        }
        _ => {
            // Converted as VariantChangeType does, then moved in.
            let size = variant_size(mem.ptr);
            let tmp = mem.alloc(size);
            let hr = variant::change_type(mem, tmp, var, LOCALE_USER_DEFAULT, 0, field.vt);
            if hr == S_OK {
                clear_field(mem, &field, place);
                if field.vt == VT_DECIMAL {
                    let bytes = mem.read(tmp, 16);
                    mem.write(place, &bytes);
                    mem.put_u16(place, 0);
                } else {
                    let n = field_size(mem, &field);
                    let bytes = mem.read(tmp + 8, n);
                    mem.write(place, &bytes);
                }
            } else {
                variant::clear(mem, tmp);
            }
            mem.free(tmp);
            hr
        }
    }
}

/// The bytes a field of a VARIANT's type takes.
fn field_size(mem: &Mem, field: &recordtype::Field) -> usize {
    match field.kind {
        Kind::Plain => element_size(field.vt, mem.ptr).max(1) as usize,
        _ => mem.ptr as usize,
    }
}

/// One field's value let go of.
fn clear_field(mem: &mut Mem, field: &recordtype::Field, place: u64) {
    let one = Record { guid: [0; 16], name: Vec::new(), size: 0, fields: vec![recordtype::Field { offset: 0, ..field.clone() }], typeinfo: 0 };
    clear(mem, &one, place);
}

/// GetFieldNames(&count, names).
fn field_names(mem: &mut Mem, record: &Record, count: u64, names: u64) -> u32 {
    if count == 0 {
        return E_INVALIDARG;
    }
    let total = record.fields.len() as u32;
    if names == 0 {
        mem.put_u32(count, total);
        return S_OK;
    }
    let n = mem.u32(count).min(total);
    let p = u64::from(mem.ptr);
    for (i, field) in record.fields.iter().take(n as usize).enumerate() {
        let s = mem.alloc_bstr(&field.name);
        mem.put_ptr(names + i as u64 * p, s);
    }
    mem.put_u32(count, n);
    S_OK
}

/// A method of an IRecordInfo object.
fn method(mem: &mut Mem, name: &str, a: &[u64]) -> Option<u64> {
    let method = name.strip_prefix("OA_RecordInfo_")?;
    let this = a[0];
    let Some(record) = record_of(mem, this) else {
        return Some(u64::from(E_INVALIDARG));
    };
    let ok = |hr: u32| Some(u64::from(hr));
    match method {
        "QueryInterface" => {
            if a[2] == 0 {
                return ok(E_POINTER);
            }
            let iid = mem.read(a[1], 16);
            if a[1] != 0 && (iid == IID_IUNKNOWN || iid == IID_IRECORDINFO) {
                add_ref(mem, this);
                mem.put_ptr(a[2], this);
                return ok(S_OK);
            }
            mem.put_ptr(a[2], 0);
            ok(E_NOINTERFACE)
        }
        "AddRef" => Some(u64::from(add_ref(mem, this))),
        "Release" => {
            let refs = {
                let mut shared = mem.ctx.shared.borrow_mut();
                let state = shared.ext.get_mut::<State>();
                let o = state.objects.get_mut(&this)?;
                o.refs = o.refs.saturating_sub(1);
                let refs = o.refs;
                if refs == 0 {
                    state.objects.remove(&this);
                    if state.by_guid.get(&record.guid) == Some(&this) {
                        state.by_guid.remove(&record.guid);
                    }
                    state.by_typeinfo.retain(|_, &mut object| object != this);
                }
                refs
            };
            if refs == 0 {
                recordtype::forget(mem, &record);
                mem.free(this);
            }
            Some(u64::from(refs))
        }
        "RecordInit" => {
            if a[1] == 0 {
                return ok(E_INVALIDARG);
            }
            mem.write(a[1], &vec![0; record.size as usize]);
            ok(S_OK)
        }
        "RecordClear" | "RecordDestroy" => {
            if a[1] == 0 {
                return ok(E_INVALIDARG);
            }
            clear(mem, &record, a[1]);
            if method == "RecordDestroy" {
                mem.free(a[1]);
            }
            ok(S_OK)
        }
        "RecordCopy" => {
            if a[1] == 0 || a[2] == 0 {
                return ok(E_INVALIDARG);
            }
            copy(mem, &record, a[1], a[2]);
            ok(S_OK)
        }
        "GetGuid" => {
            if a[1] == 0 {
                return ok(E_INVALIDARG);
            }
            mem.write(a[1], &record.guid);
            ok(S_OK)
        }
        "GetName" => {
            if a[1] == 0 {
                return ok(E_INVALIDARG);
            }
            let s = mem.alloc_bstr(&record.name);
            mem.put_ptr(a[1], s);
            ok(S_OK)
        }
        "GetSize" => {
            if a[1] == 0 {
                return ok(E_INVALIDARG);
            }
            mem.put_u32(a[1], record.size);
            ok(S_OK)
        }
        "GetTypeInfo" => {
            if a[1] == 0 {
                return ok(E_INVALIDARG);
            }
            recordtype::add_ref(mem, record.typeinfo);
            mem.put_ptr(a[1], record.typeinfo);
            ok(S_OK)
        }
        "GetField" | "GetFieldNoCopy" => ok(get_field(mem, &record, a[1], a[2], a[3], method == "GetFieldNoCopy")),
        "PutField" | "PutFieldNoCopy" => ok(put_field(mem, &record, a[1], a[2], a[3], a[4], method == "PutFieldNoCopy")),
        "GetFieldNames" => ok(field_names(mem, &record, a[1], a[2])),
        "IsMatchingType" => Some(u64::from(same_type(mem, a[1], &record))),
        "RecordCreate" => Some(create(mem, &record)),
        "RecordCreateCopy" => {
            if a[1] == 0 || a[2] == 0 {
                return ok(E_INVALIDARG);
            }
            let new = create(mem, &record);
            if new == 0 {
                return ok(E_OUTOFMEMORY);
            }
            copy_into(mem, &record, a[1], new);
            mem.put_ptr(a[2], new);
            ok(S_OK)
        }
        _ => None,
    }
}

/// GetRecordInfoFromTypeInfo, GetRecordInfoFromGuids and the objects'
/// methods.
pub fn call(mem: &mut Mem, name: &str, a: &[u64]) -> Option<u64> {
    match name {
        "GetRecordInfoFromTypeInfo" => Some(u64::from(from_typeinfo(mem, a[0], a[1]))),
        "GetRecordInfoFromGuids" => Some(u64::from(from_guids(mem, a))),
        _ => method(mem, name, a),
    }
}

#[cfg(test)]
#[path = "recordinfo_tests.rs"]
mod tests;
