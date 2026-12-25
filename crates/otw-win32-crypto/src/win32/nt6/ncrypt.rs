//! NCRYPT's NCryptFreeObject and NCryptSignHash (#2152): OTW has no key
//! storage provider, so no handle is one of NCRYPT's: both answer
//! NTE_INVALID_HANDLE, as Windows does for a handle of 0 (`fib2152.c
//! ncrypt free-zero`, `sign-zero`: the result's size left alone). Windows
//! faults on a handle that is no object at all (`free-bogus`); OTW gives
//! the same NTE_INVALID_HANDLE for it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

pub const NTE_INVALID_HANDLE: u32 = 0x8009_0026;

pub const FUNCTIONS: &[&str] = &["NCryptFreeObject", "NCryptSignHash"];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NCryptFreeObject" => 1,
        // (key, padding, hash, its size, signature, its size, &result
        // size, flags).
        "NCryptSignHash" => 8,
        _ => return None,
    })
}

pub fn call(_ctx: &ApiContext, _memory: &mut dyn GuestMemory, name: &str, _a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    Some(u64::from(NTE_INVALID_HANDLE))
}

#[cfg(test)]
#[path = "ncrypt_tests.rs"]
mod tests;
