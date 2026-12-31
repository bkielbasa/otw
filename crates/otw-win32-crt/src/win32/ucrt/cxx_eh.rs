//! The exception handlers and C++'s `throw` as ucrtbase.dll exports them
//! (#2585, #2588), to 64-bit programs from `seh64` and to 32-bit ones from
//! `cxx`. They are MSVCRT.DLL's code too, but not through MSVCRT's
//! entry: a runtime ends the program each its own way (`terminate` with
//! no handler set: 0xC0000409 in the UCRT, 3 in MSVCRT; eh2551.cpp).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{cxx, seh64};

/// What 64-bit ucrtbase.dll exports of them. (`__C_specific_handler` is
/// what every `__try` of a 64-bit program needs.)
fn in_64_bit(name: &str) -> bool {
    matches!(
        name,
        "_CxxThrowException" | "__CxxFrameHandler" | "__CxxFrameHandler2" | "__CxxFrameHandler3" | "__CxxFrameHandler4"
            | "__uncaught_exception" | "__uncaught_exceptions" | "__C_specific_handler"
    )
}

/// The arguments of ucrtbase.dll's `name` in a 64-bit program.
pub fn arg_count64(name: &str) -> Option<usize> {
    if in_64_bit(name) {
        return seh64::cxx_arg_count(name).or_else(|| seh64::arg_count(name));
    }
    super::arg_count(name)
}

/// ucrtbase.dll's `name` called by a 64-bit program.
pub fn call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    if in_64_bit(name) {
        return if name == "__C_specific_handler" { seh64::call(ctx, memory, name, a) } else { seh64::cxx_call(ctx, memory, name, a) };
    }
    super::call(ctx, memory, name, a)
}

/// The arguments of ucrtbase.dll's `name` in a 32-bit program, for the
/// ones `cxx` has.
pub(super) fn arg_count32(name: &str) -> Option<usize> {
    cxx::arg_count(name)
}

pub(super) fn call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, slots: &[u32]) -> Option<ApiOutcome> {
    cxx::call(ctx, memory, name, slots)
}
