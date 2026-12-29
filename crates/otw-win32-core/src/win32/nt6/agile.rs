//! What Windows Runtime programs (C++/WinRT) ask of COM besides their
//! classes (#2588): RoGetAgileReference, the error functions
//! RoOriginateLanguageException, RoTransformError and
//! RoFailFastWithErrorContext, and OLE32's CoAllowSetForegroundWindow, as
//! measured (nana2588.cpp `foreground`, `winrt`, `agile` and `failfast`,
//! Server 2025 and 2022, x64 and x86).
//!
//! An agile reference holds the object for any apartment: IAgileReference's
//! Resolve gives the interface asked, of the object itself where it is
//! agile (IAgileObject) or the caller is in the apartment it came from,
//! else a proxy, through the global interface table (`git`).
//!
//! The error functions say whether the error was taken (TRUE: a failure
//! for RoOriginateLanguageException, two different HRESULTs for
//! RoTransformError). The error's text and exception are not kept: OTW has
//! no GetRestrictedErrorInfo to give them back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::git;
use super::typeinfo::{call_method, write_ptr};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
/// STATUS_STOWED_EXCEPTION, what RoFailFastWithErrorContext ends with.
const STOWED_EXCEPTION: u32 = 0xC000_027B;

/// {C03F6A43-65A4-9818-987E-E0B810D2A6F2}
const IID_AGILE_REFERENCE: [u8; 16] = [0x43, 0x6A, 0x3F, 0xC0, 0xA4, 0x65, 0x18, 0x98, 0x98, 0x7E, 0xE0, 0xB8, 0x10, 0xD2, 0xA6, 0xF2];
/// {94EA2B94-E9CC-49E0-C0FF-EE64CA8F5B90}
const IID_AGILE_OBJECT: [u8; 16] = [0x94, 0x2B, 0xEA, 0x94, 0xCC, 0xE9, 0xE0, 0x49, 0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90];
/// {00000145-0000-0000-C000-000000000046}
const IID_FOREGROUND_TRANSFER: [u8; 16] = [0x45, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

pub const METHODS: &[&str] = &["AgileRef_QueryInterface", "AgileRef_AddRef", "AgileRef_Release", "AgileRef_Resolve"];

/// The object an agile reference holds.
#[derive(Debug, Clone, Copy)]
enum Held {
    /// An agile object, a reference of it.
    Agile(u64),
    /// Another, by its cookie in the global interface table.
    Cookie(u32),
}

/// The process's agile references: their own counts and what they hold.
#[derive(Debug, Default)]
pub struct References(BTreeMap<u64, (u32, Held)>);

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "AgileRef_AddRef" | "AgileRef_Release" | "RoFailFastWithErrorContext" => 1,
        "CoAllowSetForegroundWindow" => 2,
        "AgileRef_QueryInterface" | "AgileRef_Resolve" | "RoOriginateLanguageException" | "RoTransformError" => 3,
        "RoGetAgileReference" => 4,
        _ => return None,
    })
}

/// RoFailFastWithErrorContext(error): the process ends, no handler asked.
pub fn exits(name: &str) -> Option<ApiOutcome> {
    (name == "RoFailFastWithErrorContext").then(|| ApiOutcome { exit_code: Some(STOWED_EXCEPTION), ..ApiOutcome::wide(0, 1) })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let (first, second) = (a[0] as u32, a.get(1).copied().unwrap_or(0));
    Some(match name {
        // (HRESULT, text, the language's exception)
        "RoOriginateLanguageException" => u64::from(first & 0x8000_0000 != 0),
        // (the HRESULT before, the one after, text)
        "RoTransformError" => u64::from(first != second as u32),
        "RoGetAgileReference" => reference(ctx, memory, first, second, a[2], a[3]),
        "CoAllowSetForegroundWindow" => allow_foreground(ctx, memory, a[0], second),
        "AgileRef_QueryInterface" => {
            let iid = git::guid_at(memory, second);
            let own = [super::psreg::IID_IUNKNOWN, IID_AGILE_REFERENCE, IID_AGILE_OBJECT].contains(&iid);
            if own {
                count(ctx, a[0], 1);
            }
            write_ptr(memory, a[2], if own { a[0] } else { 0 });
            if own { S_OK } else { E_NOINTERFACE }
        }
        "AgileRef_AddRef" => count(ctx, a[0], 1).into(),
        "AgileRef_Release" => release(ctx, memory, a[0]).into(),
        "AgileRef_Resolve" => {
            let held = ctx.shared.borrow().ext.find::<References>().and_then(|r| r.0.get(&a[0]).copied());
            match held {
                None => E_INVALIDARG,
                Some((_, Held::Cookie(cookie))) => git::get(ctx, memory, cookie, second, a[2]),
                Some((_, Held::Agile(object))) => {
                    let iid = git::guid_at(memory, second);
                    let (hr, interface) = git::query_direct(ctx, memory, object, &iid);
                    write_ptr(memory, a[2], interface);
                    hr
                }
            }
        }
        // (`exits` has it.)
        _ => return None,
    })
}

/// A reference's count changed by `by`: the count now.
fn count(ctx: &ApiContext, this: u64, by: i32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let Some((refs, _)) = shared.ext.get_mut::<References>().0.get_mut(&this) else { return 0 };
    *refs = refs.saturating_add_signed(by);
    *refs
}

fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64) -> u32 {
    let left = count(ctx, this, -1);
    if left == 0 {
        let gone = ctx.shared.borrow_mut().ext.get_mut::<References>().0.remove(&this);
        if let Some((_, held)) = gone {
            ctx.shared.borrow_mut().heap.free(this as u32);
            match held {
                Held::Agile(object) => drop(call_method(memory, object, 2, &[])),
                Held::Cookie(cookie) => drop(git::revoke(ctx, memory, cookie)),
            }
        }
    }
    left
}

/// RoGetAgileReference(AGILEREFERENCE_DEFAULT or _DELAYEDMARSHAL, riid,
/// object, &reference): an object without `riid` gets none.
fn reference(ctx: &ApiContext, memory: &mut dyn GuestMemory, option: u32, riid: u64, object: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    if option > 1 || riid == 0 || object == 0 {
        return E_INVALIDARG;
    }
    let iid = git::guid_at(memory, riid);
    let (hr, interface) = git::query_direct(ctx, memory, object, &iid);
    if interface == 0 {
        return if hr == S_OK { E_NOINTERFACE } else { hr };
    }
    let (_, agile) = git::query_direct(ctx, memory, object, &IID_AGILE_OBJECT);
    let held = if agile != 0 {
        let _ = call_method(memory, interface, 2, &[]);
        Held::Agile(agile)
    } else {
        // (The table's own reference; the cookie where the caller waits
        // for the pointer.)
        let hr = git::register(ctx, memory, interface, riid, out);
        let cookie = memory.read_u32_at(out).unwrap_or(0);
        write_ptr(memory, out, 0);
        let _ = call_method(memory, interface, 2, &[]);
        if hr != S_OK {
            return hr;
        }
        Held::Cookie(cookie)
    };
    let Some(this) = ctx.shared.borrow_mut().heap.alloc(memory.ptr_size().max(8)) else { return E_OUTOFMEMORY };
    crate::win32::set_vtable(ctx, memory, this, METHODS);
    ctx.shared.borrow_mut().ext.get_mut::<References>().0.insert(this.into(), (1, held));
    write_ptr(memory, out, this.into());
    S_OK
}

/// CoAllowSetForegroundWindow(object, NULL): the object's process may take
/// the foreground, as its IForegroundTransfer (its proxy's) arranges; an
/// object of the program's own has none.
fn allow_foreground(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, reserved: u64) -> u64 {
    if object == 0 || reserved != 0 {
        return E_INVALIDARG;
    }
    let (hr, transfer) = git::query_direct(ctx, memory, object, &IID_FOREGROUND_TRANSFER);
    if transfer == 0 {
        return if hr == S_OK { E_NOINTERFACE } else { hr };
    }
    // AllowForegroundTransfer(reserved).
    let answer = call_method(memory, transfer, 3, &[0]).map_or(E_NOINTERFACE, |hr| hr & 0xFFFF_FFFF);
    let _ = call_method(memory, transfer, 2, &[]);
    answer
}

#[cfg(test)]
#[path = "agile_tests.rs"]
mod tests;
