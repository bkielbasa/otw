//! KERNEL32's serial-port (Comm) functions. OTW has no serial ports: each
//! fails as Windows' do for a handle that is none (#1999; measured,
//! `scripts/windows-oracle/comm1999.c`, notes/comm1999.md): FALSE, with
//! ERROR_INVALID_FUNCTION for a console, NUL or a pipe,
//! ERROR_INVALID_PARAMETER for a disk file and ERROR_INVALID_HANDLE for
//! no handle; GetCommState clears the DCB it was given. The MSYS2 runtime
//! asks GetCommState of each standard handle that is a character device,
//! to tell a serial line from a console.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// A DCB's size.
const DCB_SIZE: usize = 28;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SetCommBreak" | "ClearCommBreak" => 1,
        "GetCommState" | "SetCommState" | "GetCommTimeouts" | "SetCommTimeouts" | "GetCommModemStatus" | "GetCommMask" | "SetCommMask"
        | "GetCommProperties" | "PurgeComm" | "EscapeCommFunction" | "TransmitCommChar" => 2,
        "ClearCommError" | "SetupComm" => 3,
        _ => return None,
    })
}

/// The error a Comm function fails with for a handle of GetFileType's
/// `kind`.
pub fn error_for(kind: u32) -> u32 {
    match kind {
        0 => 6,  // FILE_TYPE_UNKNOWN: no handle
        1 => 87, // FILE_TYPE_DISK
        _ => 1,  // a character device or a pipe
    }
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    // (`ipc`'s for a pipe, KERNEL32's for the rest; no file or no handle: 0.)
    let kind = match crate::win32::no_handle::file_like(ctx, crate::win32::x64::whole_arg(ctx, args, 0)) {
        Some(handle) => crate::win32::ntnative::kernel(ctx, memory, "GetFileType", &[handle]),
        None => 0,
    };
    if name == "GetCommState" {
        let dcb = crate::win32::x64::whole_arg(ctx, args, 1);
        if dcb != 0 {
            let _ = memory.write_bytes_at(dcb, &[0; DCB_SIZE]);
        }
    }
    ctx.shared.borrow_mut().last_error = error_for(kind);
    Some(ApiOutcome::new(0, count))
}

#[cfg(test)]
#[path = "comm_tests.rs"]
mod tests;
