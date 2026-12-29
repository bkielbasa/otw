//! KERNEL32's and KERNELBASE's functions that say which package a program
//! runs from (GetCurrentPackageFullName and its kin, #108, #2738). OTW
//! runs no packaged apps, so every program gets what one with no package
//! gets on Windows.
//!
//! As measured (`scripts/windows-oracle/appdata2738.cpp`, section `flat`,
//! Server 2025 and 2022, x86 and x64 alike;
//! `testdata/appdata2738-windows.txt`): the error is the return value, the
//! last error, the length, the count and the buffer stay as they were.
//!
//! - No length, or a length that is not 0 without a buffer:
//!   ERROR_INVALID_PARAMETER. No count, any flags and any path type are
//!   fine.
//! - Else APPMODEL_ERROR_NO_PACKAGE, or APPMODEL_ERROR_NO_APPLICATION for
//!   the application's user model ID.
//! - The functions given a token refuse NULL with ERROR_INVALID_PARAMETER,
//!   what is no token with ERROR_INVALID_HANDLE, and take the pseudo
//!   tokens.
//! - GetCurrentPackageInfo3 says the same as HRESULTs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{smallapi::is_token, ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_HANDLE: u64 = 6;
const ERROR_INVALID_PARAMETER: u64 = 87;
/// The process has no package identity.
pub const APPMODEL_ERROR_NO_PACKAGE: u64 = 15700;
/// The process has no application identity.
pub const APPMODEL_ERROR_NO_APPLICATION: u64 = 15703;

/// Where a function takes its token (if it takes one), its length and its
/// buffer, and how many arguments it has.
struct Shape {
    token: Option<usize>,
    length: usize,
    count: usize,
}

fn shape(name: &str) -> Option<Shape> {
    let (token, length, count) = match name {
        // (&length, buffer)
        "GetCurrentPackageId" | "GetCurrentPackageFullName" | "GetCurrentPackageFamilyName" | "GetCurrentPackagePath"
        | "GetCurrentApplicationUserModelId" => (None, 0, 2),
        // (path type, &length, buffer)
        "GetCurrentPackagePath2" => (None, 1, 3),
        // (flags, &length, buffer, &count)
        "GetCurrentPackageInfo" => (None, 1, 4),
        // (flags, path type, &length, buffer, &count)
        "GetCurrentPackageInfo2" | "GetCurrentPackageInfo3" => (None, 2, 5),
        // (token, &length, buffer)
        "GetPackageFullNameFromToken" | "GetPackageFamilyNameFromToken" | "GetApplicationUserModelIdFromToken" => (Some(0), 1, 3),
        _ => return None,
    };
    Some(Shape { token, length, count })
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(shape(name)?.count)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let shape = shape(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    // (The pointers whole: a 64-bit program's length at an address whose
    // low half is 0 is no NULL, #2028.)
    let (length, buffer) = (arg(shape.length), arg(shape.length + 1));
    let error = if length == 0 || (buffer == 0 && memory.read_u32_at(length).unwrap_or(0) != 0) || shape.token.is_some_and(|at| arg(at) == 0) {
        ERROR_INVALID_PARAMETER
    } else if shape.token.is_some_and(|at| !is_token(ctx, arg(at) as u32)) {
        ERROR_INVALID_HANDLE
    } else if name.contains("ApplicationUserModelId") {
        APPMODEL_ERROR_NO_APPLICATION
    } else {
        APPMODEL_ERROR_NO_PACKAGE
    };
    Some(if name == "GetCurrentPackageInfo3" { 0x8007_0000 | error } else { error })
}

#[cfg(test)]
#[path = "appmodel_tests.rs"]
mod tests;
