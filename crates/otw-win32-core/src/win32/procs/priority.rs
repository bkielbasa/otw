//! A process's priority class (#1853): GetPriorityClass, SetPriorityClass
//! and the class CreateProcess gives a child, kept in `kobj` for every
//! process. As Windows answers (`api1884.c` round `prio-*`, Server 2025
//! and 2022, x64 and x86 alike):
//!
//! - GetPriorityClass gives the class SetPriorityClass last set (IDLE
//!   0x40, BELOW_NORMAL 0x4000, NORMAL 0x20, ABOVE_NORMAL 0x8000, HIGH
//!   0x80); PROCESS_MODE_BACKGROUND_BEGIN and _END leave it. Of the
//!   pseudo handle this process's, of another process's handle that one's
//!   (also once it has ended); of a thread's handle, an event's or NULL 0
//!   with ERROR_INVALID_HANDLE (a handle without
//!   PROCESS_QUERY_LIMITED_INFORMATION fails earlier, `sync::access`).
//! - A child gets the class its creation flags name; with none, its
//!   parent's if that is IDLE or BELOW_NORMAL (`kobj::Kernel::new_pid`),
//!   else NORMAL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{kobj, ApiContext, ApiOutcome, GuestMemory};

const NORMAL: u32 = 0x20;
/// The classes, as SetPriorityClass and CreateProcess' flags name them.
const CLASSES: [u32; 6] = [0x40, 0x4000, NORMAL, 0x8000, 0x80, 0x100];
const ERROR_INVALID_HANDLE: u32 = 6;

pub fn arg_count(name: &str) -> Option<usize> {
    match name {
        "GetPriorityClass" => Some(1),
        _ => None,
    }
}

/// The process a process handle names (the pseudo handle: this one).
fn process_of(ctx: &ApiContext, handle: u32) -> Option<u32> {
    if handle == u32::MAX {
        return Some(ctx.shared.borrow().pid);
    }
    crate::win32::sync::process_id(ctx, handle)
}

/// Process `pid`'s class.
pub fn of(pid: u32) -> u32 {
    kobj::with(|k| k.priorities.get(&pid).copied()).unwrap_or(NORMAL)
}

/// SetPriorityClass(process, class): a class of [`CLASSES`] is the
/// process's from now on (the background modes and anything else leave
/// it). The call's answer is the caller's.
pub fn set(ctx: &ApiContext, handle: u32, class: u32) {
    if let Some(pid) = process_of(ctx, handle).filter(|_| CLASSES.contains(&class)) {
        kobj::with(|k| k.priorities.insert(pid, class));
    }
}

/// The class CreateProcess' `flags` give child `pid`, if they name one.
pub fn created(pid: u32, flags: u32) {
    if let Some(&class) = CLASSES.iter().find(|&&class| flags & class != 0) {
        kobj::with(|k| k.priorities.insert(pid, class));
    }
}

pub fn call(ctx: &ApiContext, _memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let handle = a.first().copied().unwrap_or(0) as u32;
    let Some(pid) = process_of(ctx, handle) else {
        ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
        return Some(ApiOutcome::wide(0, count));
    };
    Some(ApiOutcome::wide(u64::from(of(pid)), count))
}

#[cfg(test)]
#[path = "priority_tests.rs"]
mod tests;
