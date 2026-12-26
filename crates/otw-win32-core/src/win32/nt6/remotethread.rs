//! KERNEL32's CreateRemoteThread and CreateRemoteThreadEx in the calling
//! process (#2197: VS Code's vk_swiftshader.dll imports the second; marl,
//! SwiftShader's scheduler, starts its workers with it in its own process
//! to give each a processor group's affinity).
//!
//! As measured on Windows (`scripts/windows-oracle/vsc2197.c`, section
//! `crt`, Server 2025 and 2022, x86 and x64 alike;
//! `testdata/vsc2197-windows.txt`):
//!
//! - CreateRemoteThreadEx(process, attributes, stack, start, parameter,
//!   flags, attribute list, &id) of the process's own pseudo-handle, or a
//!   handle opened to it (even one with only PROCESS_QUERY_INFORMATION),
//!   starts a thread as CreateThread does: its handle, its id written
//!   when asked for (none asked: fine), CREATE_SUSPENDED honoured, an
//!   attribute list with PROC_THREAD_ATTRIBUTE_GROUP_AFFINITY taken.
//!   CreateRemoteThread is the same without the list.
//! - NULL for the process: ERROR_INVALID_HANDLE; a flag other than
//!   CREATE_SUSPENDED and STACK_SIZE_PARAM_IS_A_RESERVATION:
//!   ERROR_INVALID_PARAMETER.
//!
//! OTW runs no thread of its own in another process: there it stays
//! ERROR_ACCESS_DENIED, as before. The attribute list's affinity is
//! OTW's one processor group anyway.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, own_process, win32};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const CREATE_SUSPENDED: u32 = 0x4;
const STACK_SIZE_PARAM_IS_A_RESERVATION: u32 = 0x1_0000;

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "CreateRemoteThreadEx").then_some(8)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    Some(create(ctx, memory, a, true))
}

/// CreateRemoteThread (`ex` false: its id's pointer the 7th argument) or
/// CreateRemoteThreadEx (the 8th, after the attribute list), its
/// arguments whole.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], ex: bool) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let process = arg(0);
    match own_process(ctx, process) {
        Some(true) if process != 0 => {}
        Some(false) => return fail(ctx, ERROR_ACCESS_DENIED),
        _ => return fail(ctx, ERROR_INVALID_HANDLE),
    }
    // A DWORD: the upper half of a 64-bit program's argument is whatever
    // was in its stack slot, and no part of the flags (#2380).
    let flags = arg(5) as u32;
    if flags & !(CREATE_SUSPENDED | STACK_SIZE_PARAM_IS_A_RESERVATION) != 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let id_at = if ex { arg(7) } else { arg(6) };
    // CreateThread(attributes, stack, start, parameter, flags, &id), the
    // start routine as 64-bit code runs from the subsystem's side and the
    // others whole.
    let start = crate::win32::x64::code(ctx, memory, arg(3));
    let whole = [arg(1), arg(2), u64::from(start), arg(4), u64::from(flags), id_at];
    let narrow = [arg(1) as u32, arg(2) as u32, start, arg(4) as u32, flags, id_at as u32];
    u64::from(crate::win32::x64::with_whole(ctx, &whole, || win32(ctx, memory, "KERNEL32.dll", "CreateThread", &narrow)))
}

#[cfg(test)]
#[path = "remotethread_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "remotethread_high_tests.rs"]
mod high_tests;
