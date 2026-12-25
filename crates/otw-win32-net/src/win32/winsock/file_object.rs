//! A socket's file object (#1552), as `bind1246.c dup1553` saw it on
//! Windows Server 2025 and 2022, 32-bit and 64-bit alike:
//!
//! - A wait on a socket's handle (WaitForSingleObject, WaitForMultipleObjects,
//!   MsgWaitForMultipleObjects) waits on its file object's event, one for
//!   the socket and its copies (DuplicateHandle). A socket made with
//!   overlapped I/O (accepted, `socket`, a listener, UDP, connected or not)
//!   starts unset; one made without starts set and stays so.
//! - An overlapped I/O that pends unsets it; one of those that ends with no
//!   hEvent in its OVERLAPPED sets it (one with an event leaves it unset).
//!   I/O done in the call (with an event or not, blocking recv and send)
//!   leaves it as it was. connect and accept leave it alone. ReadFile and
//!   WriteFile are the I/O manager's: they unset it as they start, done
//!   in the call too, and set it as they end without an hEvent (in the
//!   call too; WriteFile as `ms1665 wf-` saw it, a WSASend done in the
//!   call leaving it alone, #1597). A cancelled I/O ends as any other.
//! - A wait for all of a socket and its copy is ERROR_INVALID_PARAMETER.
//! - NtQueryObject names every socket `\Device\Afd`, its type `File`;
//!   GetFinalPathNameByHandleW and GetFileInformationByHandleEx(FileNameInfo)
//!   fail with ERROR_INVALID_FUNCTION.
//!
//! The core keeps the event (`sync::set_file_signalled`), the object named
//! by the socket's value; its waits ask [`of`] which one a handle is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WSA_IO_PENDING: u32 = 997;

/// The object a wait on `handle` (a socket or a copy) waits for, and
/// whether its event is set while no I/O has said: a socket without
/// overlapped I/O's is.
pub(super) fn of(ctx: &ApiContext, handle: u32) -> Option<(u32, bool)> {
    let socket = file_handle::socket_of(ctx, handle);
    let shared = ctx.shared.borrow();
    let entry = shared.ext.find::<WinSockState>()?.sockets.get(&socket)?;
    Some((socket, entry.synchronous))
}

/// WinSock's `name` of `args` has returned `outcome`: an overlapped call
/// that pends unsets its socket's event.
pub(super) fn after_call(ctx: &ApiContext, name: &str, args: &[u32], outcome: Option<&ApiOutcome>) {
    let Some(outcome) = outcome else { return };
    let failed = match name {
        "WSARecv" | "WSASend" | "WSARecvFrom" | "WSASendTo" | "WSAIoctl" | "WSARecvMsg" | "WSASendMsg" => outcome.value == SOCKET_ERROR,
        "AcceptEx" | "ConnectEx" | "TransmitFile" | "DisconnectEx" => outcome.value == 0,
        _ => return,
    };
    // (Not one of a socket without overlapped I/O, whose WSARecv with an
    // OVERLAPPED ended in the call though it said WSA_IO_PENDING: its
    // handle stays set, #1681.)
    let pending = failed && {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<WinSockState>();
        let synchronous = name == "WSARecv" && state.sockets.get(&args[0]).is_some_and(|entry| entry.synchronous);
        !synchronous && (state.last_error == WSA_IO_PENDING || shared.last_error == WSA_IO_PENDING)
    };
    if pending {
        pended(ctx, args[0]);
    }
}

/// An overlapped I/O of `socket` pends.
pub(super) fn pended(ctx: &ApiContext, socket: u32) {
    crate::win32::sync::set_file_signalled(ctx, socket, false);
}

/// An I/O of `socket` without an hEvent has ended (ReadFile's in the
/// call; the core's `end_handle_io` sets it for those that pended).
pub(super) fn ended(ctx: &ApiContext, socket: u32) {
    crate::win32::sync::set_file_signalled(ctx, socket, true);
}

const STATUS_BUFFER_OVERFLOW: u64 = 0x8000_0005;
const STATUS_INFO_LENGTH_MISMATCH: u64 = 0xC000_0004;
const ERROR_INVALID_FUNCTION: u32 = 1;
const OBJECT_NAME_INFORMATION: u64 = 1;
const OBJECT_TYPE_INFORMATION: u64 = 2;
const FILE_NAME_INFO: u64 = 2;

/// NtQueryObject's name and type, GetFinalPathNameByHandleW and
/// GetFileInformationByHandleEx(FileNameInfo) of a socket or a copy
/// (`registry::handle_call`); `None`: another handle or class.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    of(ctx, arg(0) as u32)?;
    let fail = |count: usize| {
        ctx.shared.borrow_mut().last_error = ERROR_INVALID_FUNCTION;
        Some(ApiOutcome::wide(0, count))
    };
    match name {
        "NtQueryObject" if matches!(arg(1), OBJECT_NAME_INFORMATION | OBJECT_TYPE_INFORMATION) => {
            Some(ApiOutcome::wide(query_object(memory, arg(1) == OBJECT_NAME_INFORMATION, arg(2), arg(3) as u32, arg(4)), 5))
        }
        "GetFinalPathNameByHandleW" => fail(4),
        "GetFileInformationByHandleEx" if arg(1) == FILE_NAME_INFO => fail(4),
        _ => None,
    }
}

/// NtQueryObject(socket, ObjectNameInformation or ObjectTypeInformation,
/// buffer, length, &returned): `\Device\Afd`, a `File`, in an
/// OBJECT_NAME_INFORMATION or OBJECT_TYPE_INFORMATION of the process's
/// layout, the sizes Windows answers (`dup1553 accepted-name`, `-type`,
/// `small-*`, `zero-*`: a 32-bit process's type whole 106 bytes, 112 when
/// refused, a WoW64 process's thunk's). Its status.
/// The buffer and the size's out are whole (#2084).
fn query_object(memory: &mut dyn GuestMemory, name: bool, buffer: u64, length: u32, returned: u64) -> u64 {
    let size = memory.ptr_size();
    let text: Vec<u16> = if name { "\\Device\\Afd" } else { "File" }.encode_utf16().collect();
    // OBJECT_TYPE_INFORMATION: TypeName, then 22 more ULONGs' worth.
    let header = if name { 2 * size } else { 2 * size + 22 * 4 };
    let whole = header + 2 * (text.len() as u32 + 1);
    let x64 = size == 8;
    let (needed, refused) = match (name, x64) {
        (false, true) => (120, 120),
        (false, false) => (whole, 112),
        (true, _) => (whole, whole),
    };
    let fits = length >= needed;
    if returned != 0 {
        let _ = memory.write_u32_at(returned, if fits { needed } else { refused });
    }
    if !fits {
        // (The name's header alone fits: the rest overflows.)
        return if name && length >= header { STATUS_BUFFER_OVERFLOW } else { STATUS_INFO_LENGTH_MISMATCH };
    }
    let _ = memory.write_bytes_at(buffer, &vec![0u8; header as usize]);
    let bytes = 2 * text.len() as u16;
    let _ = memory.write_bytes_at(buffer, &[bytes.to_le_bytes(), (bytes + 2).to_le_bytes()].concat());
    let _ = memory.write_ptr_at(buffer + u64::from(size), buffer + u64::from(header));
    crate::win32::unicode::write_wide_at(memory, buffer + u64::from(header), &text, true);
    0
}

/// `socket` is closed: its object goes.
pub(super) fn closed(ctx: &ApiContext, socket: u32) {
    crate::win32::sync::forget_file_object(ctx, socket);
    super::file_info::closed(ctx, socket); // (#1596)
}

#[cfg(test)]
#[path = "file_object_tests.rs"]
mod tests;
