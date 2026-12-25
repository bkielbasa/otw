//! The provider side of event tracing: ADVAPI32's EventRegister,
//! EventUnregister, EventSetInformation, EventWrite, EventWriteTransfer
//! and EventEnabled, and NTDLL's EtwEvent* names of the same functions
//! (Windows 11's uxtheme and comctl32 import those, #2198).
//!
//! As measured on Windows (windows-oracle `nat2198.c`, run 51809518242,
//! Server 2025 and 2022, x86 and x64 alike; replayed by `etw_tests`):
//!
//! - ADVAPI32's Event* and NTDLL's EtwEvent* are one function each (the
//!   same address).
//! - EventRegister(provider, callback, context, &handle): 0 and a new
//!   handle each time (a second registration of the same provider gets
//!   another), the last error left as it was; no provider or no place
//!   for the handle ERROR_INVALID_PARAMETER.
//! - EventUnregister: 0 for a registered handle, once; again, 0 or one
//!   never given ERROR_INVALID_HANDLE.
//! - EventWriteTransfer: 0 for a registered handle (nobody listens, so
//!   nothing is written); 0, an unregistered or a made-up handle
//!   ERROR_INVALID_HANDLE.
//! - EventSetInformation(handle, class, information, size):
//!   ERROR_INVALID_HANDLE for a handle not registered; for a registered
//!   one 0 for EventProviderBinaryTrackInfo (0) and
//!   EventProviderSetTraits (2), ERROR_NOT_SUPPORTED for a class
//!   EVENT_INFO_CLASS has not got (99).
//! - EventEnabled: FALSE (no session listens), the handle registered or
//!   not.
//!
//! EventWrite is EventWriteTransfer without the activity ids (as its
//! documentation says) and answers as it does. The classes of
//! EVENT_INFO_CLASS not measured (1, 3) are taken as the documented
//! classes they are.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_HANDLE: u64 = 6;
const ERROR_NOT_SUPPORTED: u64 = 50;
const ERROR_INVALID_PARAMETER: u64 = 87;
/// EVENT_INFO_CLASS's MaxEventInfo: the classes below it are known.
const MAX_EVENT_INFO: u64 = 4;

/// The function an ADVAPI32 or NTDLL name is: ADVAPI32's name.
fn function(name: &str) -> Option<&'static str> {
    Some(match name.strip_prefix("Etw").unwrap_or(name) {
        "EventRegister" => "EventRegister",
        "EventUnregister" => "EventUnregister",
        "EventSetInformation" => "EventSetInformation",
        "EventWriteTransfer" => "EventWriteTransfer",
        "EventWrite" => "EventWrite",
        "EventEnabled" => "EventEnabled",
        _ => return None,
    })
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match function(name)? {
        "EventUnregister" => 1,
        "EventEnabled" => 2,
        "EventRegister" | "EventSetInformation" | "EventWrite" => 4,
        _ => 6,
    })
}

/// A process's registered providers.
#[derive(Default)]
struct Providers {
    handles: BTreeSet<u64>,
    made: u64,
}

fn registered(ctx: &ApiContext, handle: u64) -> bool {
    handle != 0 && ctx.shared.borrow().ext.find::<Providers>().is_some_and(|p| p.handles.contains(&handle))
}

/// `call` of a 64-bit program's whole arguments, a 32-bit one's widened
/// (the REGHANDLE whole).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match function(name)? {
        "EventRegister" => {
            if arg(0) == 0 || arg(3) == 0 {
                ERROR_INVALID_PARAMETER
            } else {
                let handle = {
                    let mut shared = ctx.shared.borrow_mut();
                    let providers = shared.ext.get_mut::<Providers>();
                    let handle = 0x4554_5700 + 0x10 * providers.made;
                    providers.made += 1;
                    providers.handles.insert(handle);
                    handle
                };
                let _ = memory.write_u64_at(arg(3), handle);
                0
            }
        }
        "EventUnregister" => {
            let mut shared = ctx.shared.borrow_mut();
            let removed = shared.ext.find_mut::<Providers>().is_some_and(|providers| providers.handles.remove(&arg(0)));
            if removed { 0 } else { ERROR_INVALID_HANDLE }
        }
        "EventSetInformation" if !registered(ctx, arg(0)) => ERROR_INVALID_HANDLE,
        // (The class is an int: a register's upper half is not its.)
        "EventSetInformation" if u64::from(arg(1) as u32) >= MAX_EVENT_INFO => ERROR_NOT_SUPPORTED,
        "EventSetInformation" => 0,
        "EventEnabled" => 0,
        // EventWrite, EventWriteTransfer: nobody listens.
        _ if registered(ctx, arg(0)) => 0,
        _ => ERROR_INVALID_HANDLE,
    };
    Some(ApiOutcome::wide(value, count))
}
