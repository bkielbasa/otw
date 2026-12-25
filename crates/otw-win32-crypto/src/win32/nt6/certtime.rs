//! CRYPT32's CertVerifyTimeValidity (#2152): where a time is against a
//! certificate's validity, as Windows answers it (`fib2152.c certtime`,
//! Server 2025 and 2022): -1 before NotBefore, 0 from NotBefore to
//! NotAfter (both inclusive), 1 after NotAfter; bounds the wrong way round
//! answer -1 for a time between them (NotBefore is looked at first). No
//! time: now.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// CERT_INFO's NotBefore and NotAfter: after the version, the serial
/// number (a CRYPT_INTEGER_BLOB), the signature algorithm (a pointer
/// and a CRYPT_OBJID_BLOB) and the issuer (a CERT_NAME_BLOB).
pub fn validity_offsets(wide: bool) -> (u64, u64) {
    if wide { (0x40, 0x48) } else { (0x20, 0x28) }
}

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "CertVerifyTimeValidity").then_some(2)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let (time, info) = (a.first().copied().unwrap_or(0), a.get(1).copied().unwrap_or(0));
    let (before_at, after_at) = validity_offsets(memory.ptr_size() == 8);
    let now = if time == 0 { now(ctx, memory) } else { memory.read_u64_at(time).unwrap_or(0) };
    let not_before = memory.read_u64_at(info + before_at).unwrap_or(0);
    let not_after = memory.read_u64_at(info + after_at).unwrap_or(0);
    Some(u64::from(validity(now, not_before, not_after) as u32))
}

/// -1, 0 or 1: `time` before, within or after the bounds (FILETIMEs).
pub fn validity(time: u64, not_before: u64, not_after: u64) -> i32 {
    if time < not_before {
        -1
    } else if time > not_after {
        1
    } else {
        0
    }
}

/// The system time as a FILETIME, as GetSystemTimeAsFileTime gives it.
fn now(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(8) else { return 0 };
    let import = crate::kernel::pe::ImportName::ByName("GetSystemTimeAsFileTime".into());
    let _ = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &import, &[at], 0);
    let value = memory.read_u64(at).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(at);
    value
}

#[cfg(test)]
#[path = "certtime_tests.rs"]
mod tests;
