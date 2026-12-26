//! The access an opened event, mutex, semaphore or waitable timer handle
//! has, and what the calls on it need (#2332): the MSYS2 runtime opens
//! its events with SYNCHRONIZE alone, and OTW gave such a handle every
//! right (`sync::access` kept a duplicate's access only).
//!
//! As measured on Windows (`scripts/windows-oracle/objacc2332.c`, Server
//! 2025 and 2022, x64 and x86 alike; kept as
//! `testdata/objacc2332-windows.txt`):
//!
//! - The rights of an event, a semaphore and a timer are 0x1F0003
//!   (QUERY_STATE 1, MODIFY_STATE 2 and the standard ones), a mutex's
//!   0x1F0001. GENERIC_READ is 0x20001, GENERIC_WRITE 0x20002 (a mutex:
//!   0x20000), GENERIC_EXECUTE 0x120000, GENERIC_ALL every right.
//! - OpenEvent, OpenMutex, OpenSemaphore, OpenWaitableTimer and the
//!   NtOpen calls grant what was asked; MAXIMUM_ALLOWED every right.
//!   Asked for nothing, or for a bit the kind has not:
//!   ERROR_ACCESS_DENIED (STATUS_ACCESS_DENIED); ACCESS_SYSTEM_SECURITY:
//!   ERROR_PRIVILEGE_NOT_HELD (1314, STATUS_PRIVILEGE_NOT_HELD). A name
//!   that is not there or is another kind's fails before that (2, 6).
//! - A Create call of a name that is there opens it with every right.
//! - DuplicateHandle grants what was asked whatever the source had,
//!   drops the bits the kind has not, MAXIMUM_ALLOWED and 0 give
//!   nothing (`sync::access`); ACCESS_SYSTEM_SECURITY is 1314.
//! - A wait needs SYNCHRONIZE (`sync::refuse`); SetEvent, ResetEvent,
//!   PulseEvent, ReleaseSemaphore, SetWaitableTimer and
//!   CancelWaitableTimer the kind's MODIFY_STATE (2); NtQueryEvent and
//!   NtQueryTimer QUERY_STATE (1); ReleaseMutex no right. Else
//!   ERROR_ACCESS_DENIED, STATUS_ACCESS_DENIED from NTDLL's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::sync::ObjectKind;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_PRIVILEGE_NOT_HELD: u32 = 1314;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_PRIVILEGE_NOT_HELD: u32 = 0xC000_0061;
const ACCESS_SYSTEM_SECURITY: u32 = 0x0100_0000;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_EXECUTE: u32 = 0x2000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_READ: u32 = 0x8000_0000;
const QUERY_STATE: u32 = 0x1;
const MODIFY_STATE: u32 = 0x2;
const DUPLICATE_SAME_ACCESS: u32 = 0x2;

/// Every right of an object of `kind` (EVENT_ALL_ACCESS,
/// MUTEX_ALL_ACCESS, SEMAPHORE_ALL_ACCESS, TIMER_ALL_ACCESS).
pub fn every(kind: ObjectKind) -> u32 {
    if kind == ObjectKind::Mutex { 0x001F_0001 } else { 0x001F_0003 }
}

/// What an Open call asking for `desired` grants on an object of `kind`,
/// or its error.
pub fn on_open(kind: ObjectKind, desired: u32) -> Result<u32, u32> {
    if desired & ACCESS_SYSTEM_SECURITY != 0 {
        return Err(ERROR_PRIVILEGE_NOT_HELD);
    }
    let every = every(kind);
    let generic = GENERIC_READ | GENERIC_WRITE | GENERIC_EXECUTE | GENERIC_ALL;
    let plain = desired & !(generic | MAXIMUM_ALLOWED);
    if plain & !every != 0 {
        return Err(ERROR_ACCESS_DENIED);
    }
    let mut granted = plain;
    for (bit, rights) in [(GENERIC_READ, 0x0002_0001), (GENERIC_WRITE, 0x0002_0002), (GENERIC_EXECUTE, 0x0012_0000), (GENERIC_ALL | MAXIMUM_ALLOWED, every)] {
        if desired & bit != 0 {
            granted |= rights & every;
        }
    }
    if granted == 0 { Err(ERROR_ACCESS_DENIED) } else { Ok(granted) }
}

/// The kind of the event, mutex, semaphore or timer behind this
/// process's `handle`; None for any other handle.
fn kind_of(ctx: &ApiContext, handle: u32) -> Option<ObjectKind> {
    let me = ctx.shared.borrow().pid;
    let kind = crate::win32::sync::object_kind(ctx, handle).or_else(|| crate::win32::kobj::with(|k| k.sync_kind(me, handle)))?;
    matches!(kind, ObjectKind::Event | ObjectKind::Mutex | ObjectKind::Semaphore | ObjectKind::Timer).then_some(kind)
}

/// An Open call's kind, whether it is NTDLL's, and which argument its
/// desired access is.
fn open_call(name: &str) -> Option<(ObjectKind, bool, usize)> {
    Some(match name {
        "OpenEventA" | "OpenEventW" => (ObjectKind::Event, false, 0),
        "OpenMutexA" | "OpenMutexW" => (ObjectKind::Mutex, false, 0),
        "OpenSemaphoreA" | "OpenSemaphoreW" => (ObjectKind::Semaphore, false, 0),
        "OpenWaitableTimerA" | "OpenWaitableTimerW" => (ObjectKind::Timer, false, 0),
        "NtOpenEvent" => (ObjectKind::Event, true, 1),
        "NtOpenMutant" => (ObjectKind::Mutex, true, 1),
        "NtOpenSemaphore" => (ObjectKind::Semaphore, true, 1),
        _ => return None,
    })
}

/// The program's Open call `name` returned `outcome`: the handle it made
/// keeps the access asked for, or is closed again when that access is
/// not to be had. The outcome to return, and the last error to set if it
/// changed.
pub fn opened(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64], outcome: ApiOutcome) -> (ApiOutcome, Option<u32>) {
    let Some((kind, native, at)) = open_call(name) else {
        return (outcome, None);
    };
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    // Refused where it was made: the privilege is what was missing.
    let system = arg(at) as u32 & ACCESS_SYSTEM_SECURITY != 0;
    if system && native && outcome.value == STATUS_ACCESS_DENIED {
        let mut refused = outcome;
        refused.value = STATUS_PRIVILEGE_NOT_HELD;
        refused.wide = Some(u64::from(STATUS_PRIVILEGE_NOT_HELD));
        return (refused, None);
    }
    if system && !native && outcome.value == 0 && ctx.shared.borrow().last_error == ERROR_ACCESS_DENIED {
        return (outcome, Some(ERROR_PRIVILEGE_NOT_HELD));
    }
    // OpenEvent of an empty name: ERROR_INVALID_HANDLE (no name at all is
    // ERROR_INVALID_PARAMETER; the other kinds were not measured).
    if kind == ObjectKind::Event && !native && outcome.value == 0 && arg(2) != 0 {
        let units = if name.ends_with('W') { 2 } else { 1 };
        if memory.read_bytes_at(arg(2), units).is_some_and(|text| text.iter().all(|&byte| byte == 0)) {
            return (outcome, Some(ERROR_INVALID_HANDLE));
        }
    }
    let handle = if native {
        if outcome.value != 0 {
            return (outcome, None);
        }
        memory.read_ptr_at(arg(0)).unwrap_or(0) as u32
    } else {
        outcome.value
    };
    if handle == 0 || kind_of(ctx, handle) != Some(kind) {
        return (outcome, None);
    }
    match on_open(kind, arg(at) as u32) {
        Ok(granted) => {
            crate::win32::sync::access::set(ctx, handle, granted);
            (outcome, None)
        }
        Err(code) => {
            crate::win32::ntnative::kernel(ctx, memory, "CloseHandle", &[handle]);
            let mut refused = outcome;
            if native {
                let _ = memory.write_ptr_at(arg(0), 0);
                refused.value = if code == ERROR_PRIVILEGE_NOT_HELD { STATUS_PRIVILEGE_NOT_HELD } else { STATUS_ACCESS_DENIED };
                refused.wide = Some(u64::from(refused.value));
                (refused, None)
            } else {
                refused.value = 0;
                refused.wide = refused.wide.map(|_| 0);
                (refused, Some(code))
            }
        }
    }
}

/// A call on an event's or a timer's handle and the right it needs.
struct Needs {
    name: &'static str,
    kind: ObjectKind,
    right: u32,
    /// What it returns refused: 0, or the status of an NTDLL call.
    refused: u32,
    args: usize,
}

const fn win32(name: &'static str, kind: ObjectKind, right: u32, args: usize) -> Needs {
    Needs { name, kind, right, refused: 0, args }
}

const fn native(name: &'static str, kind: ObjectKind, right: u32, args: usize) -> Needs {
    Needs { name, kind, right, refused: STATUS_ACCESS_DENIED, args }
}

/// (SetEvent, ReleaseSemaphore and NtQueryEvent are checked where they
/// are made, #1380, #2210.)
const CALLS: &[Needs] = &[
    win32("ResetEvent", ObjectKind::Event, MODIFY_STATE, 1),
    win32("PulseEvent", ObjectKind::Event, MODIFY_STATE, 1),
    native("NtSetEvent", ObjectKind::Event, MODIFY_STATE, 2),
    native("NtResetEvent", ObjectKind::Event, MODIFY_STATE, 2),
    native("NtPulseEvent", ObjectKind::Event, MODIFY_STATE, 2),
    native("NtClearEvent", ObjectKind::Event, MODIFY_STATE, 1),
    win32("SetWaitableTimer", ObjectKind::Timer, MODIFY_STATE, 6),
    win32("SetWaitableTimerEx", ObjectKind::Timer, MODIFY_STATE, 7),
    win32("CancelWaitableTimer", ObjectKind::Timer, MODIFY_STATE, 1),
    native("NtSetTimer", ObjectKind::Timer, MODIFY_STATE, 7),
    native("NtCancelTimer", ObjectKind::Timer, MODIFY_STATE, 2),
    native("NtQueryTimer", ObjectKind::Timer, QUERY_STATE, 5),
];

/// What a call is refused with before it is made.
pub struct Refused {
    pub value: u32,
    pub args: usize,
    /// The last error to set (None: an NTDLL call's status is `value`).
    pub error: Option<u32>,
}

/// Whether the program's call `name` is refused for want of a right on
/// its handle (`CALLS`), or a DuplicateHandle of one of these objects for
/// asking ACCESS_SYSTEM_SECURITY.
pub fn refused(ctx: &ApiContext, name: &str, args: &[u64]) -> Option<Refused> {
    let handle_at = |i: usize| crate::win32::no_handle::narrow(args.get(i).copied().unwrap_or(0));
    if name == "DuplicateHandle" {
        let (desired, options) = (args.get(4).copied().unwrap_or(0) as u32, args.get(6).copied().unwrap_or(0) as u32);
        let own_source = args.first().is_some_and(|&source| source as u32 == u32::MAX);
        let asks = options & DUPLICATE_SAME_ACCESS == 0 && desired & ACCESS_SYSTEM_SECURITY != 0;
        return (asks && own_source && kind_of(ctx, handle_at(1)?).is_some()).then_some(Refused { value: 0, args: 7, error: Some(ERROR_PRIVILEGE_NOT_HELD) });
    }
    let call = CALLS.iter().find(|call| call.name == name)?;
    let handle = handle_at(0)?;
    if kind_of(ctx, handle) != Some(call.kind) || !crate::win32::sync::access::denies(ctx, handle, call.right) {
        return None;
    }
    Some(Refused { value: call.refused, args: call.args, error: (call.refused == 0).then_some(ERROR_ACCESS_DENIED) })
}

#[cfg(all(test, feature = "std"))]
#[path = "objaccess_tests.rs"]
mod tests;
