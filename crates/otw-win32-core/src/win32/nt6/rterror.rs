//! The error a thread keeps for the Windows Runtime: RoOriginateError and
//! the functions around it, GetRestrictedErrorInfo and the object it gives
//! (#2683, #2671), as measured on Windows Server 2025 and 2022, x64 and x86
//! (`scripts/windows-oracle/rterr2683.cpp`,
//! `testdata/rterr2683-windows.txt`).
//!
//! It is the same one SetErrorInfo and GetErrorInfo keep (`com`): the
//! object has IErrorInfo and IRestrictedErrorInfo, whichever function asks
//! takes it from the thread, and an object without IRestrictedErrorInfo is
//! let go by GetRestrictedErrorInfo, which then answers S_FALSE. A
//! RoGetActivationFactory or RoActivateInstance that fails leaves nothing
//! and takes nothing.
//!
//! Whether an error originated or transformed is kept is the process's
//! reporting flags' (RoSetErrorReportingFlags): the bit 4 has to be there
//! and 8 not, as from the start. The functions answer TRUE either way.
//!
//! An object is OTW's own with four interfaces, one vtable each; methods
//! find it from whichever they are called on. Its IMarshal is not there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::typeinfo::{call_method, read_ptr, write_ptr};
use super::{com, git};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_UNEXPECTED: u64 = 0x8000_FFFF;
const E_INVALIDARG: u64 = 0x8007_0057;
/// HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND).
const NO_REFERENCE: u64 = 0x8007_0002;

/// {82BA7092-4C88-427D-A7BC-16DD93FEB67E}
const IID_RESTRICTED: [u8; 16] = [0x92, 0x70, 0xBA, 0x82, 0x88, 0x4C, 0x7D, 0x42, 0xA7, 0xBC, 0x16, 0xDD, 0x93, 0xFE, 0xB6, 0x7E];
/// {1CF2B120-547D-101B-8E65-08002B2BD119}
pub const IID_ERROR_INFO: [u8; 16] = [0x20, 0xB1, 0xF2, 0x1C, 0x7D, 0x54, 0x1B, 0x10, 0x8E, 0x65, 0x08, 0x00, 0x2B, 0x2B, 0xD1, 0x19];
/// {04A2DBF3-DF83-116C-0946-0812ABF6E07D}
const IID_LANGUAGE: [u8; 16] = [0xF3, 0xDB, 0xA2, 0x04, 0x83, 0xDF, 0x6C, 0x11, 0x09, 0x46, 0x08, 0x12, 0xAB, 0xF6, 0xE0, 0x7D];
/// {5746E5C4-5B97-424C-B620-2822915734DD}
const IID_LANGUAGE2: [u8; 16] = [0xC4, 0xE5, 0x46, 0x57, 0x97, 0x5B, 0x4C, 0x42, 0xB6, 0x20, 0x28, 0x22, 0x91, 0x57, 0x34, 0xDD];

const RESTRICTED: &[&str] = &["RtError_QueryInterface", "RtError_AddRef", "RtError_Release", "RtError_GetErrorDetails", "RtError_GetReference"];
const ERROR_INFO: &[&str] = &[
    "RtError_QueryInterface",
    "RtError_AddRef",
    "RtError_Release",
    "RtError_GetGUID",
    "RtError_GetSource",
    "RtError_GetDescription",
    "RtError_GetHelpFile",
    "RtError_GetHelpContext",
];
const LANGUAGE: &[&str] = &[
    "RtError_QueryInterface",
    "RtError_AddRef",
    "RtError_Release",
    "RtError_GetLanguageException",
    "RtError_GetPreviousLanguageExceptionErrorInfo",
    "RtError_CapturePropagationContext",
    "RtError_GetPropagationContextHead",
];
const UNKNOWN: &[&str] = &["RtError_QueryInterface", "RtError_AddRef", "RtError_Release"];
/// An object's interfaces, a pointer each, in this order.
const FACES: [&[&str]; 4] = [RESTRICTED, ERROR_INFO, LANGUAGE, UNKNOWN];
const FACE_RESTRICTED: u64 = 0;
const FACE_ERROR_INFO: u64 = 1;
const FACE_LANGUAGE: u64 = 2;
const FACE_UNKNOWN: u64 = 3;
/// The room an object has: FACES' pointers of either width.
const OBJECT: u32 = 32;

/// The methods' names, for the process's entry points.
pub fn methods() -> impl Iterator<Item = &'static str> {
    RESTRICTED.iter().chain(&ERROR_INFO[3..]).chain(&LANGUAGE[3..]).copied()
}

/// RO_ERROR_REPORTING_USESETERRORINFO, what a process starts with, and
/// RO_ERROR_REPORTING_SUPPRESSSETERRORINFO.
const USE_SET_ERROR_INFO: u32 = 4;
const SUPPRESS_SET_ERROR_INFO: u32 = 8;
/// The most characters an error's own text has.
const TEXT: usize = 512;

#[derive(Debug, Default)]
struct Kept {
    refs: u32,
    code: u32,
    /// The text given with it (none: the system's).
    text: Option<String>,
    /// The language's exception object, a reference of it (0: none).
    exception: u64,
    /// The newest context captured, and the one before it (a context's) or
    /// the error it was transformed from: objects like this one, a
    /// reference each (0: none).
    head: u64,
    previous: u64,
}

/// The process's error objects by their addresses, their vtables and the
/// reporting flags.
#[derive(Debug, Default)]
pub struct Errors {
    objects: BTreeMap<u64, Kept>,
    tables: [u64; 4],
    flags: Option<u32>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RoClearError" => 0,
        "GetRestrictedErrorInfo" | "SetRestrictedErrorInfo" | "RoCaptureErrorContext" | "RoGetErrorReportingFlags" | "RoSetErrorReportingFlags" | "RtError_AddRef" | "RtError_Release" => 1,
        "RoOriginateError" | "RoGetMatchingRestrictedErrorInfo" | "RoResolveRestrictedErrorInfoReference" => 2,
        "RoOriginateErrorW" | "RoOriginateLanguageException" | "RoTransformError" | "RtError_QueryInterface" => 3,
        "RoTransformErrorW" => 4,
        "RtError_GetErrorDetails" => 5,
        _ if name.starts_with("RtError_") => 2,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let first = a.first().copied().unwrap_or(0);
    let code = first as u32;
    Some(match name {
        // (HRESULT, text)
        "RoOriginateError" => {
            let text = string(memory, a[1]);
            originate(ctx, memory, code, text, 0)
        }
        // (HRESULT, most characters or 0, text)
        "RoOriginateErrorW" => {
            let text = characters(memory, a[2], a[1] as u32);
            originate(ctx, memory, code, text, 0)
        }
        // (HRESULT, text, the language's exception)
        "RoOriginateLanguageException" => {
            let text = string(memory, a[1]);
            originate(ctx, memory, code, text, a[2])
        }
        // (the HRESULT before, the one after, text)
        "RoTransformError" => {
            let text = string(memory, a[2]);
            transform(ctx, memory, code, a[1] as u32, text)
        }
        // (the HRESULT before, the one after, most characters or 0, text)
        "RoTransformErrorW" => {
            let text = characters(memory, a[3], a[2] as u32);
            transform(ctx, memory, code, a[1] as u32, text)
        }
        // (Windows' faults without a place for the answer, nothing taken.)
        "GetRestrictedErrorInfo" | "RoGetMatchingRestrictedErrorInfo" if a[arg_count(name)? - 1] == 0 => E_POINTER,
        "GetRestrictedErrorInfo" => {
            let info = take(ctx, memory);
            write_ptr(memory, first, info);
            if info != 0 { S_OK } else { S_FALSE }
        }
        "SetRestrictedErrorInfo" => set(ctx, memory, first),
        // (HRESULT, &info): the thread's error if it is of the HRESULT,
        // else one made for it.
        "RoGetMatchingRestrictedErrorInfo" => {
            let mut info = take(ctx, memory);
            if info != 0 && !(failed(code) && code_of(ctx, memory, info) == code) {
                release(ctx, memory, info);
                info = 0;
            }
            if info == 0 && failed(code) && keeps(ctx) {
                info = create(ctx, memory, code, None, 0);
            }
            write_ptr(memory, a[1], info);
            if info != 0 { S_OK } else { E_UNEXPECTED }
        }
        // (HRESULT): the thread's error is of it from now, whatever the
        // flags. (Windows never lets go of the one it replaces.)
        "RoCaptureErrorContext" => {
            let info = take(ctx, memory);
            if info != 0 && failed(code) && code_of(ctx, memory, info) == code {
                keep(ctx, memory, info);
            } else {
                release(ctx, memory, info);
                if failed(code) {
                    let made = create(ctx, memory, code, None, 0);
                    keep(ctx, memory, made);
                }
            }
            if failed(code) { S_OK } else { E_INVALIDARG }
        }
        "RoClearError" => {
            com::replace(ctx, memory, 0);
            0
        }
        "RoGetErrorReportingFlags" => {
            if first == 0 {
                return Some(E_POINTER);
            }
            let _ = memory.write_u32_at(first, flags(ctx));
            S_OK
        }
        "RoSetErrorReportingFlags" => {
            if code > 0xF {
                return Some(E_INVALIDARG);
            }
            ctx.shared.borrow_mut().ext.get_mut::<Errors>().flags = Some(code);
            S_OK
        }
        // (reference, &info): GetReference gives none, so there is none.
        "RoResolveRestrictedErrorInfoReference" => {
            if a[1] != 0 {
                write_ptr(memory, a[1], 0);
            }
            NO_REFERENCE
        }
        _ => return method(ctx, memory, name, a),
    })
}

/// A method of an error object.
fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    match name {
        "RtError_AddRef" => return Some(count(ctx, memory, a[0], 1).unwrap_or(0).into()),
        "RtError_Release" => return Some(count(ctx, memory, a[0], -1).unwrap_or(0).into()),
        _ => {}
    }
    let Some(object) = base(ctx, a[0]) else { return Some(E_INVALIDARG) };
    if name == "RtError_CapturePropagationContext" {
        capture(ctx, memory, object, a[1]);
        return Some(S_OK);
    }
    // (A method without a place for the answer: Windows' fault.)
    if a[1..arg_count(name)?].contains(&0) {
        return Some(E_POINTER);
    }
    let (code, text, exception, head, previous) = {
        let shared = ctx.shared.borrow();
        let kept = shared.ext.find::<Errors>()?.objects.get(&object)?;
        (kept.code, kept.text.clone(), kept.exception, kept.head, kept.previous)
    };
    let size = u64::from(memory.ptr_size());
    let give = |memory: &mut dyn GuestMemory, object: u64| {
        add_ref(ctx, memory, object);
        write_ptr(memory, a[1], object);
    };
    let language = |object: u64| if object != 0 { object + FACE_LANGUAGE * size } else { 0 };
    match name {
        "RtError_QueryInterface" => {
            let found = face_of(&git::guid_at(memory, a[1])).map(|face| object + face * size);
            if let Some(found) = found {
                add_ref(ctx, memory, found);
            }
            write_ptr(memory, a[2], found.unwrap_or(0));
            return Some(if found.is_some() { S_OK } else { E_NOINTERFACE });
        }
        // (&description, &HRESULT, &the error's own text, &capability's SID)
        "RtError_GetErrorDetails" => {
            let system = system_text(ctx, code);
            let description = crate::win32::ole::bstr_from(ctx, memory, &system);
            let own = crate::win32::ole::bstr_from(ctx, memory, text.as_deref().unwrap_or(&system));
            write_ptr(memory, a[1], description.into());
            let _ = memory.write_u32_at(a[2], code);
            write_ptr(memory, a[3], own.into());
            write_ptr(memory, a[4], 0);
        }
        "RtError_GetDescription" => {
            let system = system_text(ctx, code);
            let description = crate::win32::ole::bstr_from(ctx, memory, &system);
            write_ptr(memory, a[1], description.into());
        }
        "RtError_GetReference" | "RtError_GetSource" | "RtError_GetHelpFile" => write_ptr(memory, a[1], 0),
        "RtError_GetGUID" => drop(memory.write_bytes_at(a[1], &[0; 16])),
        "RtError_GetHelpContext" => drop(memory.write_u32_at(a[1], 0)),
        "RtError_GetLanguageException" => give(memory, exception),
        "RtError_GetPreviousLanguageExceptionErrorInfo" => give(memory, language(previous)),
        "RtError_GetPropagationContextHead" => give(memory, language(head)),
        _ => return None,
    }
    Some(S_OK)
}

fn failed(code: u32) -> bool {
    code & 0x8000_0000 != 0
}

fn flags(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().ext.find::<Errors>().and_then(|errors| errors.flags).unwrap_or(USE_SET_ERROR_INFO)
}

/// Whether the threads keep the errors originated.
fn keeps(ctx: &ApiContext) -> bool {
    flags(ctx) & (USE_SET_ERROR_INFO | SUPPRESS_SET_ERROR_INFO) == USE_SET_ERROR_INFO
}

fn face_of(iid: &[u8; 16]) -> Option<u64> {
    Some(match *iid {
        IID_RESTRICTED => FACE_RESTRICTED,
        IID_ERROR_INFO => FACE_ERROR_INFO,
        IID_LANGUAGE | IID_LANGUAGE2 => FACE_LANGUAGE,
        super::psreg::IID_IUNKNOWN => FACE_UNKNOWN,
        _ => return None,
    })
}

/// The first `TEXT` characters of an HSTRING (none: None).
fn string(memory: &mut dyn GuestMemory, string: u64) -> Option<String> {
    if string == 0 {
        return None;
    }
    let units: Vec<u16> = crate::win32::nt::hstring_text(memory, string).encode_utf16().take(TEXT).collect();
    Some(String::from_utf16_lossy(&units))
}

/// The text at `at`, `most` characters of it at the most (0: up to its
/// end), never more than `TEXT`.
fn characters(memory: &mut dyn GuestMemory, at: u64, most: u32) -> Option<String> {
    if at == 0 {
        return None;
    }
    let most = if most == 0 { TEXT } else { (most as usize).min(TEXT) };
    let units: Vec<u16> = (0..most as u64).map_while(|i| memory.read_u16_at(at + 2 * i).filter(|&unit| unit != 0)).collect();
    Some(String::from_utf16_lossy(&units))
}

/// What FormatMessage says of `code`, its line break with it.
fn system_text(ctx: &ApiContext, code: u32) -> String {
    crate::win32::sysmsg::message(ctx, code, 0).unwrap_or_else(|_| format!("There is no text for the error 0x{code:08X}.\r\n"))
}

/// The error object an interface is of.
fn base(ctx: &ApiContext, this: u64) -> Option<u64> {
    let shared = ctx.shared.borrow();
    let (&object, _) = shared.ext.find::<Errors>()?.objects.range(..=this).next_back()?;
    (this - object < u64::from(OBJECT)).then_some(object)
}

/// A new error object, its IRestrictedErrorInfo (0: no memory).
fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, text: Option<String>, exception: u64) -> u64 {
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(OBJECT) else { return 0 };
    let object = u64::from(at);
    let size = memory.ptr_size();
    for (face, methods) in FACES.iter().enumerate() {
        let slot = at + size * face as u32;
        // (A vtable each the first time, for every object of the process.)
        let table = ctx.shared.borrow_mut().ext.get_mut::<Errors>().tables[face];
        if table != 0 {
            write_ptr(memory, slot.into(), table);
        } else {
            crate::win32::set_vtable(ctx, memory, slot, methods);
            let table = read_ptr(memory, slot.into());
            ctx.shared.borrow_mut().ext.get_mut::<Errors>().tables[face] = table;
        }
    }
    if exception != 0 {
        add_ref(ctx, memory, exception);
    }
    let kept = Kept { refs: 1, code, text, exception, ..Default::default() };
    ctx.shared.borrow_mut().ext.get_mut::<Errors>().objects.insert(object, kept);
    object
}

/// An error object's count changed by `by`: the count now (None: `this` is
/// not one of OTW's). The last reference lets go of what it holds.
pub fn count(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, by: i32) -> Option<u32> {
    let object = base(ctx, this)?;
    let gone = {
        let mut shared = ctx.shared.borrow_mut();
        let objects = &mut shared.ext.get_mut::<Errors>().objects;
        let kept = objects.get_mut(&object)?;
        kept.refs = kept.refs.saturating_add_signed(by);
        if kept.refs != 0 {
            return Some(kept.refs);
        }
        let gone = objects.remove(&object)?;
        shared.heap.free(object as u32);
        gone
    };
    for held in [gone.exception, gone.head, gone.previous] {
        release(ctx, memory, held);
    }
    Some(0)
}

/// One reference more of an object, OTW's or a program's (0: none).
fn add_ref(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    com::reference(ctx, memory, object, 1);
}

/// One reference let go of an object, OTW's or a program's (0: none).
fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    com::reference(ctx, memory, object, -1);
}

/// CapturePropagationContext(exception): a context of the error in front
/// of those it has.
fn capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, exception: u64) {
    let Some((code, text)) = ctx.shared.borrow().ext.find::<Errors>().and_then(|errors| errors.objects.get(&object)).map(|kept| (kept.code, kept.text.clone())) else { return };
    let context = create(ctx, memory, code, text, exception);
    if context == 0 {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    let objects = &mut shared.ext.get_mut::<Errors>().objects;
    let before = objects.get_mut(&object).map_or(0, |kept| std::mem::replace(&mut kept.head, context));
    if let Some(kept) = objects.get_mut(&context) {
        kept.previous = before;
    }
}

/// The IRestrictedErrorInfo of an object, a reference of it (0: it has
/// none).
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> u64 {
    match (base(ctx, object), face_of(iid)) {
        (Some(own), Some(face)) => {
            add_ref(ctx, memory, own);
            own + face * u64::from(memory.ptr_size())
        }
        _ => git::query_direct(ctx, memory, object, iid).1,
    }
}

/// The running thread's error taken from it, its IRestrictedErrorInfo (0:
/// none, or an object without the interface, let go).
fn take(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let object = com::take(ctx, memory);
    if object == 0 {
        return 0;
    }
    let info = query(ctx, memory, object, &IID_RESTRICTED);
    release(ctx, memory, object);
    info
}

/// The running thread's error from now: `info`, whose reference goes with
/// it, as its IErrorInfo. Whether it has the interface.
fn keep(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u64) -> bool {
    let object = if info != 0 { query(ctx, memory, info, &IID_ERROR_INFO) } else { 0 };
    release(ctx, memory, info);
    if object != 0 {
        com::replace(ctx, memory, object);
    }
    object != 0
}

/// SetRestrictedErrorInfo(info): an object without the interfaces is an
/// error of its own.
fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u64) -> u64 {
    if info == 0 {
        com::replace(ctx, memory, 0);
        return S_OK;
    }
    let restricted = query(ctx, memory, info, &IID_RESTRICTED);
    if restricted != 0 && keep(ctx, memory, restricted) {
        return S_OK;
    }
    originate(ctx, memory, E_INVALIDARG as u32, Some("The object is not an error.".into()), 0);
    E_INVALIDARG
}

/// The HRESULT an IRestrictedErrorInfo is of, OTW's or a program's own.
fn code_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u64) -> u32 {
    if let Some(own) = base(ctx, info) {
        return ctx.shared.borrow().ext.find::<Errors>().and_then(|errors| errors.objects.get(&own)).map_or(0, |kept| kept.code);
    }
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(OBJECT) else { return 0 };
    let at = u64::from(scratch);
    let _ = memory.write_bytes_at(at, &[0; OBJECT as usize]);
    let answer = call_method(memory, info, 3, &[at, at + 8, at + 16, at + 24]);
    let code = memory.read_u32_at(at + 8).unwrap_or(0);
    for text in [at, at + 16, at + 24] {
        let bstr = read_ptr(memory, text);
        crate::win32::ole::free_bstr(ctx, bstr);
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    if answer.is_some_and(|hr| !failed(hr as u32)) { code } else { 0 }
}

/// RoOriginateError and its kind: whether `code` is a failure.
fn originate(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, text: Option<String>, exception: u64) -> u64 {
    if !failed(code) {
        return 0;
    }
    if keeps(ctx) {
        let made = create(ctx, memory, code, text, exception);
        keep(ctx, memory, made);
    }
    1
}

/// RoTransformError: whether it is another HRESULT, one of the two a
/// failure. To a success, the thread's error is gone, whatever the flags;
/// to a failure, the new one has it as its previous one if it was of
/// `before`.
fn transform(ctx: &ApiContext, memory: &mut dyn GuestMemory, before: u32, after: u32, text: Option<String>) -> u64 {
    if before == after || !(failed(before) || failed(after)) {
        return 0;
    }
    if !failed(after) {
        com::replace(ctx, memory, 0);
        return 1;
    }
    if !keeps(ctx) {
        return 1;
    }
    let mut previous = take(ctx, memory);
    if base(ctx, previous).is_none() || code_of(ctx, memory, previous) != before {
        release(ctx, memory, previous);
        previous = 0;
    }
    let made = create(ctx, memory, after, text, 0);
    match ctx.shared.borrow_mut().ext.get_mut::<Errors>().objects.get_mut(&made) {
        Some(kept) => kept.previous = previous,
        None => return 1,
    }
    keep(ctx, memory, made);
    1
}

#[cfg(test)]
#[path = "rterror_tests.rs"]
mod tests;
