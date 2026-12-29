//! `InternetCanonicalizeUrl` and `InternetCombineUrl`, A and W: SHLWAPI's
//! `UrlCanonicalize` and `UrlCombine` with other flags and last errors in
//! place of HRESULTs. Measured (`inet2642.c`, testdata/inet2642-windows.txt,
//! #2642): the flags are SHLWAPI's with URL_WININET_COMPATIBILITY (a file's
//! URL as `file://C:\a`) and with URL_ESCAPE_UNSAFE turned over, as the bit
//! is WinINet's ICU_NO_ENCODE. The buffer is taken as SHLWAPI takes it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fail;
use crate::win32::nt6::url_calls;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// ICU_NO_ENCODE, the bit of URL_ESCAPE_UNSAFE.
const ICU_NO_ENCODE: u32 = 0x2000_0000;
const URL_WININET_COMPATIBILITY: u32 = 0x8000_0000;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_POINTER: u64 = 0x8000_4003;

/// (url, buffer, &length, flags) and (base, relative, buffer, &length,
/// flags), every address whole.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let (shlwapi, flags_at) = match name {
        "InternetCanonicalizeUrlW" => ("UrlCanonicalizeW", 3),
        "InternetCanonicalizeUrlA" => ("UrlCanonicalizeA", 3),
        "InternetCombineUrlW" => ("UrlCombineW", 4),
        "InternetCombineUrlA" => ("UrlCombineA", 4),
        _ => return None,
    };
    let mut args = a.to_vec();
    args[flags_at] = u64::from((a[flags_at] as u32 ^ ICU_NO_ENCODE) | URL_WININET_COMPATIBILITY);
    let mut done = url_calls::call(ctx, memory, shlwapi, &args)?;
    // (UrlCombineW without a buffer works when the length would do; an
    // empty result InternetCombineUrlW does not take so.)
    if name == "InternetCombineUrlW" && done == S_OK && a[2] == 0 && memory.read_u32_at(a[3]) == Some(1) {
        done = E_POINTER;
    }
    Some(match done {
        // (A success leaves no error behind.)
        S_OK | S_FALSE => {
            fail(ctx, 0);
            1
        }
        E_POINTER => fail(ctx, ERROR_INSUFFICIENT_BUFFER),
        _ => fail(ctx, ERROR_INVALID_PARAMETER),
    })
}
