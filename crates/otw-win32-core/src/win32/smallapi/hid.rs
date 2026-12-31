//! HID.DLL (#2946): what PPSSPP imports to look for game controllers
//! among the HID devices. OTW lists none (SETUPAPI's set for the class is
//! empty), so only `HidD_GetHidGuid` is called there; the others answer as
//! Windows does for a handle that is no HID device's
//! (`scripts/windows-oracle/hid2946.c`, Server 2025 and 2022, x64 and x86
//! alike; `testdata/hid2946-windows.txt`):
//!
//! - a BOOLEAN function fails and writes nothing, whatever its other
//!   arguments, with the last error telling what the handle is: a file or
//!   a folder ERROR_INVALID_PARAMETER, NUL or a pipe
//!   ERROR_INVALID_FUNCTION, anything else (no handle, an event, a thread)
//!   ERROR_INVALID_HANDLE;
//! - `HidP_GetCaps` of memory that is no preparsed data (NULL too) is
//!   HIDP_STATUS_INVALID_PREPARSED_DATA, and `HidD_FreePreparsedData` of
//!   it FALSE; both leave the last error. Memory that cannot be read is an
//!   access violation, NULL too for `HidD_FreePreparsedData` and
//!   `HidD_GetHidGuid`.
//!
//! A console was not measured: it is answered as NUL is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{no_handle, ApiContext, ApiOutcome, GuestMemory};

const ERROR_INVALID_FUNCTION: u32 = 1;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const INVALID_PREPARSED_DATA: u32 = 0xC011_0001;
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;

/// The HID devices' interface class, {4D1E55B2-F16F-11CF-88CB-001111000030}.
const HID_INTERFACE_CLASS: [u8; 16] = [0xB2, 0x55, 0x1E, 0x4D, 0x6F, 0xF1, 0xCF, 0x11, 0x88, 0xCB, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30];

/// How a call ends.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum End {
    /// It gives this value and leaves the last error.
    Value(u32),
    /// FALSE, with this last error.
    Fails(u32),
    /// An access violation reading (0) or writing (1) this address.
    Faults(u64, u64),
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "HidD_GetHidGuid" | "HidD_FreePreparsedData" => 1,
        "HidD_GetAttributes" | "HidD_GetPreparsedData" | "HidP_GetCaps" => 2,
        "HidD_SetOutputReport" => 3,
        _ => return None,
    })
}

/// Whether the memory at `at` can be read (the lowest 64 KiB never can).
fn readable(memory: &mut dyn GuestMemory, at: u64) -> bool {
    at >= 0x1_0000 && memory.read_bytes_at(at, 8).is_some()
}

/// The last error of a HID function given `handle`, which is no HID
/// device's.
fn refusal(ctx: &ApiContext, handle: u64) -> u32 {
    let Some(handle) = no_handle::narrow(handle) else { return ERROR_INVALID_HANDLE };
    let handle = no_handle::untag(ctx, handle);
    if no_handle::is_closed_std(ctx, handle) || no_handle::is_no_handle(ctx, handle) || no_handle::is_no_file(ctx, handle) {
        return ERROR_INVALID_HANDLE;
    }
    let pid = ctx.shared.borrow().pid;
    let no_file_system = crate::win32::crt::is_null_handle(ctx, handle)
        || crate::win32::dlls::registry::console().input_of(pid, handle).is_some()
        || crate::win32::dlls::registry::console().is_screen(pid, handle)
        || crate::win32::console_base::std_handle_index(handle).is_some()
        || crate::win32::ipc::is_pipe_end(ctx, handle)
        || {
            let shared = ctx.shared.borrow();
            shared.nt6.pipe_fs.contains(&handle) || matches!(shared.stand_ins.get(&handle).copied(), Some("socket" | "afd"))
        };
    if no_file_system {
        ERROR_INVALID_FUNCTION
    } else {
        ERROR_INVALID_PARAMETER
    }
}

/// What a call of `name` with `args` (whole) comes to.
pub(super) fn end(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<End> {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    Some(match name {
        // (&GUID), void.
        "HidD_GetHidGuid" => {
            if arg(0) < 0x1_0000 || memory.write_bytes_at(arg(0), &HID_INTERFACE_CLASS).is_none() {
                End::Faults(1, arg(0))
            } else {
                End::Value(0)
            }
        }
        // (handle, &attributes), (handle, &data), (handle, report, length).
        "HidD_GetAttributes" | "HidD_GetPreparsedData" | "HidD_SetOutputReport" => End::Fails(refusal(ctx, arg(0))),
        // (data)
        "HidD_FreePreparsedData" => {
            if readable(memory, arg(0)) {
                End::Value(0)
            } else {
                End::Faults(0, arg(0))
            }
        }
        // (data, &capabilities), an NTSTATUS.
        "HidP_GetCaps" => {
            if arg(0) == 0 || readable(memory, arg(0)) {
                End::Value(INVALID_PREPARSED_DATA)
            } else {
                End::Faults(0, arg(0))
            }
        }
        _ => return None,
    })
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let whole: Vec<u64> = (0..count).map(|i| crate::win32::x64::whole_arg(ctx, args, i)).collect();
    let value = match end(ctx, memory, name, &whole)? {
        End::Value(value) => value,
        End::Fails(error) => {
            ctx.shared.borrow_mut().last_error = error;
            0
        }
        End::Faults(write, at) => {
            return Some(if memory.ptr_size() == 8 {
                crate::win32::seh64::raise_from_call(ctx, memory, STATUS_ACCESS_VIOLATION, 0, &[write, at], 0, count)
            } else {
                crate::kernel::eh::raise(memory, STATUS_ACCESS_VIOLATION, 0, &[write as u32, at as u32], count)
            });
        }
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
#[path = "hid_tests.rs"]
mod tests;
