//! CreateErrorInfo's object (sa1609.c round ei): one object with
//! ICreateErrorInfo first (also its IUnknown) and IErrorInfo second,
//! one count of references for both, ISupportErrorInfo not; the fields
//! not set are NULL strings, 0 and GUID_NULL; a NULL out pointer
//! E_INVALIDARG. SetErrorInfo and GetErrorInfo keep each thread's error
//! object (`nt6::com`); GetRecordInfoFromTypeInfo and
//! GetRecordInfoFromGuids have no records to give.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::abi::Mem;
use super::value::*;

/// ICreateErrorInfo's methods, in vtable order.
const CREATE_METHODS: [&str; 8] = [
    "OA_CreateErrorInfo_QueryInterface",
    "OA_CreateErrorInfo_AddRef",
    "OA_CreateErrorInfo_Release",
    "OA_CreateErrorInfo_SetGUID",
    "OA_CreateErrorInfo_SetSource",
    "OA_CreateErrorInfo_SetDescription",
    "OA_CreateErrorInfo_SetHelpFile",
    "OA_CreateErrorInfo_SetHelpContext",
];

/// IErrorInfo's methods, in vtable order.
const INFO_METHODS: [&str; 8] = [
    "OA_ErrorInfo_QueryInterface",
    "OA_ErrorInfo_AddRef",
    "OA_ErrorInfo_Release",
    "OA_ErrorInfo_GetGUID",
    "OA_ErrorInfo_GetSource",
    "OA_ErrorInfo_GetDescription",
    "OA_ErrorInfo_GetHelpFile",
    "OA_ErrorInfo_GetHelpContext",
];

/// IID_IUnknown, IID_ICreateErrorInfo {22F03340-547D-101B-8E65-08002B2BD119}
/// and IID_IErrorInfo {1CF2B120-547D-101B-8E65-08002B2BD119}.
const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_ICREATEERRORINFO: [u8; 16] = [0x40, 0x33, 0xF0, 0x22, 0x7D, 0x54, 0x1B, 0x10, 0x8E, 0x65, 0x08, 0x00, 0x2B, 0x2B, 0xD1, 0x19];
const IID_IERRORINFO: [u8; 16] = [0x20, 0xB1, 0xF2, 0x1C, 0x7D, 0x54, 0x1B, 0x10, 0x8E, 0x65, 0x08, 0x00, 0x2B, 0x2B, 0xD1, 0x19];

/// What an error object holds.
#[derive(Clone, Debug, Default)]
pub struct Record {
    pub refs: u32,
    pub guid: [u8; 16],
    pub source: Option<Vec<u16>>,
    pub description: Option<Vec<u16>>,
    pub help_file: Option<Vec<u16>>,
    pub help_context: u32,
}

/// The process's error objects, by address.
#[derive(Default)]
pub struct State {
    pub objects: HashMap<u64, Record>,
}

/// The methods' names, for the process's entry points.
pub fn methods() -> impl Iterator<Item = &'static str> {
    CREATE_METHODS.into_iter().chain(INFO_METHODS)
}

/// A method's signature (`this` first).
pub fn signature(name: &str) -> Option<&'static str> {
    let method = name.strip_prefix("OA_CreateErrorInfo_").or_else(|| name.strip_prefix("OA_ErrorInfo_"))?;
    Some(match method {
        "QueryInterface" => "ppp",
        "AddRef" | "Release" => "p",
        "SetHelpContext" => "pu",
        "SetGUID" | "SetSource" | "SetDescription" | "SetHelpFile" | "GetGUID" | "GetSource" | "GetDescription" | "GetHelpFile" | "GetHelpContext" => "pp",
        _ => return None,
    })
}

/// The object an interface pointer of one belongs to.
fn object_of(mem: &mut Mem, this: u64, second: bool) -> Option<u64> {
    let object = if second { this.checked_sub(u64::from(mem.ptr))? } else { this };
    mem.ctx.shared.borrow().ext.find::<State>()?.objects.contains_key(&object).then_some(object)
}

fn with<T>(mem: &mut Mem, object: u64, f: impl FnOnce(&mut Record) -> T) -> Option<T> {
    let mut shared = mem.ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().objects.get_mut(&object).map(f)
}

/// CreateErrorInfo(&out): a new object, one reference, its
/// ICreateErrorInfo given.
pub fn create(mem: &mut Mem, out: u64) -> u32 {
    if out == 0 {
        return E_INVALIDARG;
    }
    let ptr = u64::from(mem.ptr);
    let object = mem.alloc((2 * ptr) as u32);
    if object == 0 {
        return E_OUTOFMEMORY;
    }
    crate::win32::set_vtable(mem.ctx, &mut *mem.memory, object as u32, &CREATE_METHODS);
    crate::win32::set_vtable(mem.ctx, &mut *mem.memory, (object + ptr) as u32, &INFO_METHODS);
    mem.ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(object, Record { refs: 1, ..Record::default() });
    mem.put_ptr(out, object);
    S_OK
}

fn give_string(mem: &mut Mem, text: Option<Vec<u16>>, out: u64) -> u32 {
    if out == 0 {
        return E_INVALIDARG;
    }
    let at = match text {
        Some(units) => mem.alloc_bstr(&units),
        None => 0,
    };
    mem.put_ptr(out, at);
    S_OK
}

/// A method of the object.
fn method(mem: &mut Mem, name: &str, a: &[u64]) -> Option<u32> {
    let (second, method) = match name.strip_prefix("OA_ErrorInfo_") {
        Some(m) => (true, m),
        None => (false, name.strip_prefix("OA_CreateErrorInfo_")?),
    };
    let ptr = u64::from(mem.ptr);
    let Some(object) = object_of(mem, a[0], second) else {
        return Some(E_INVALIDARG);
    };
    Some(match method {
        "QueryInterface" => {
            let out = a[2];
            if out == 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let iid = mem.read(a[1], 16);
            let interface = if iid == IID_IUNKNOWN || iid == IID_ICREATEERRORINFO {
                object
            } else if iid == IID_IERRORINFO {
                object + ptr
            } else {
                mem.put_ptr(out, 0);
                return Some(E_NOINTERFACE);
            };
            with(mem, object, |r| r.refs += 1);
            mem.put_ptr(out, interface);
            S_OK
        }
        "AddRef" => with(mem, object, |r| {
            r.refs += 1;
            r.refs
        })?,
        "Release" => {
            let refs = with(mem, object, |r| {
                r.refs = r.refs.saturating_sub(1);
                r.refs
            })?;
            if refs == 0 {
                mem.ctx.shared.borrow_mut().ext.get_mut::<State>().objects.remove(&object);
                mem.free(object);
            }
            refs
        }
        "SetGUID" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let bytes = mem.read(a[1], 16);
            with(mem, object, |r| r.guid.copy_from_slice(&bytes))?;
            S_OK
        }
        "SetSource" | "SetDescription" | "SetHelpFile" => {
            let text = mem.wide(a[1]);
            with(mem, object, |r| match method {
                "SetSource" => r.source = text,
                "SetDescription" => r.description = text,
                _ => r.help_file = text,
            })?;
            S_OK
        }
        "SetHelpContext" => {
            with(mem, object, |r| r.help_context = a[1] as u32)?;
            S_OK
        }
        "GetGUID" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let guid = with(mem, object, |r| r.guid)?;
            mem.write(a[1], &guid);
            S_OK
        }
        "GetSource" | "GetDescription" | "GetHelpFile" => {
            let text = with(mem, object, |r| match method {
                "GetSource" => r.source.clone(),
                "GetDescription" => r.description.clone(),
                _ => r.help_file.clone(),
            })?;
            give_string(mem, text, a[1])
        }
        "GetHelpContext" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let context = with(mem, object, |r| r.help_context)?;
            mem.put_u32(a[1], context);
            S_OK
        }
        _ => return None,
    })
}

/// CreateErrorInfo, SetErrorInfo, GetErrorInfo, GetRecordInfoFrom* and
/// the object's methods.
pub fn call(mem: &mut Mem, name: &str, a: &[u64]) -> Option<u64> {
    match name {
        "CreateErrorInfo" => Some(u64::from(create(mem, a[0]))),
        // The thread's error object (`nt6::com`): handed over once.
        "SetErrorInfo" | "GetErrorInfo" => crate::win32::nt6::call(mem.ctx, &mut *mem.memory, name, a).map(|outcome| outcome.wide.unwrap_or(u64::from(outcome.value))),
        // No IRecordInfo from type information here.
        "GetRecordInfoFromTypeInfo" => Some(u64::from(if a[0] == 0 || a[1] == 0 { E_INVALIDARG } else { 0x8000_4001 })),
        "GetRecordInfoFromGuids" => {
            if a[0] == 0 || a[4] == 0 || a[5] == 0 {
                return Some(u64::from(E_INVALIDARG));
            }
            let out = mem.alloc(8);
            let hr = crate::win32::nt6::call(mem.ctx, &mut *mem.memory, "LoadRegTypeLib", &[a[0], a[1], a[2], a[3], out]).map_or(TYPE_E_LIBNOTREGISTERED, |o| o.value);
            let library = mem.ptr_at(out);
            mem.free(out);
            if hr != S_OK {
                return Some(u64::from(hr));
            }
            mem.release(library);
            Some(0x8000_4001)
        }
        _ => method(mem, name, a).map(u64::from),
    }
}
