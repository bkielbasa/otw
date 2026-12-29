//! MSDELTA.DLL (#2588): the two functions NanaZip's codecs import, for the
//! deltas inside Windows' own update packages. Three of its DLLs load only
//! where this one is.
//!
//! OTW cannot apply a delta. Both functions refuse with
//! ERROR_CALL_NOT_IMPLEMENTED, which says that of the function and nothing
//! of the data: which errors Windows gives for a bad delta its
//! documentation leaves open, and they are not measured.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome};

pub const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;

/// The parameters of `name` in a 32-bit program (`wide` false), in words,
/// or in a 64-bit one. A DELTA_INPUT { start, size, whether it may be
/// written } is there by value: three words, or in 64 bits its address.
pub fn arg_count(dll: &str, name: &str, wide: bool) -> Option<usize> {
    if !dll.eq_ignore_ascii_case("msdelta.dll") {
        return None;
    }
    let input = if wide { 1 } else { 3 };
    // (DELTA_FLAG_TYPE is 64 bits.)
    let flags = if wide { 1 } else { 2 };
    Some(match name {
        // (delta, &header information)
        "GetDeltaInfoB" => input + 1,
        // (flags, source, delta, target, its size)
        "ApplyDeltaProvidedB" => flags + 2 * input + 2,
        _ => return None,
    })
}

/// FALSE, and why.
pub fn call(ctx: &ApiContext, count: usize) -> ApiOutcome {
    ctx.shared.borrow_mut().last_error = ERROR_CALL_NOT_IMPLEMENTED;
    ApiOutcome::wide(0, count)
}

#[cfg(test)]
#[path = "msdelta_tests.rs"]
mod tests;
