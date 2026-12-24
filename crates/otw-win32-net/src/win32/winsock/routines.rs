//! The completion routines of WSARecv, WSASend, WSARecvFrom, WSASendTo,
//! WSARecvMsg, WSASendMsg and WSAIoctl (#1530), queued through the core's
//! `io_routines` (where what they are given and when they run is said),
//! as `bind1246.c apc1530` saw them on Windows Server 2025 and 2022:
//!
//! - Given an OVERLAPPED and a routine, the call is made as without the
//!   routine, its hEvent left alone (neither unset nor set); a receive
//!   done in the call answers 0 and the byte count, one that pends
//!   SOCKET_ERROR and WSA_IO_PENDING; a datagram's send (WSASendTo,
//!   WSASendMsg) answers SOCKET_ERROR and WSA_IO_PENDING though it was
//!   done, the byte count untouched. One that fails at once (a reset
//!   connection: WSAECONNRESET) queues nothing.
//! - Of a socket bound to a completion port or the pool: SOCKET_ERROR,
//!   WSAEINVAL, Internal STATUS_PENDING, no packet, no routine.
//! - Of a socket without overlapped I/O the call waits as before, then
//!   its routine is queued, the OVERLAPPED saying the bytes (in a 64-bit
//!   process; a 32-bit one's routine got 0 bytes and another OVERLAPPED).
//! - WSAIoctl answers at once, its OVERLAPPED's Internal and InternalHigh
//!   0, its routine queued with 0 bytes.
//! - Without an OVERLAPPED the routine is not used.
//!
//! And WSACreateEvent, WSASetEvent, WSAResetEvent, WSACloseEvent and
//! WSAWaitForMultipleEvents, KERNEL32's events and
//! WaitForMultipleObjectsEx under WinSock's names (its fAlertable wait
//! returns WSA_WAIT_IO_COMPLETION, 0xC0, for the routines).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::io_routines;

const WSA_IO_PENDING: u32 = 997;
const STATUS_PENDING: u64 = 0x103;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WSACreateEvent" => 0,
        "WSASetEvent" | "WSAResetEvent" | "WSACloseEvent" => 1,
        "WSAWaitForMultipleEvents" => 5,
        _ => return None,
    })
}

/// The places of the OVERLAPPED, the routine and the byte count of the
/// calls that take a routine.
fn slots(name: &str) -> Option<(usize, usize, usize)> {
    Some(match name {
        "WSARecv" | "WSASend" => (5, 6, 3),
        "WSARecvFrom" | "WSASendTo" => (7, 8, 3),
        "WSAIoctl" => (7, 8, 6),
        "WSARecvMsg" => (3, 4, 2),
        "WSASendMsg" => (4, 5, 3),
        _ => return None,
    })
}

fn kernel32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// The WinSock events, and the calls above with a routine; `None` for the
/// rest (and for those without a routine or an OVERLAPPED: as before).
pub(super) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    let value = match name {
        "WSACreateEvent" => kernel32(ctx, memory, "CreateEventW", &[0, 1, 0, 0]),
        "WSASetEvent" => kernel32(ctx, memory, "SetEvent", &[args[0]]),
        "WSAResetEvent" => kernel32(ctx, memory, "ResetEvent", &[args[0]]),
        "WSACloseEvent" => kernel32(ctx, memory, "CloseHandle", &[args[0]]),
        // (count, events, all, timeout, alertable).
        "WSAWaitForMultipleEvents" => kernel32(ctx, memory, "WaitForMultipleObjectsEx", &args[..5]),
        _ => return with_routine(ctx, memory, name, args, count),
    };
    // (WSAWaitForMultipleEvents fails with WSA_WAIT_FAILED, the others
    // with 0: WinSock's last error is KERNEL32's.)
    let failed = if name == "WSAWaitForMultipleEvents" { value == u32::MAX } else { value == 0 };
    if failed {
        let error = ctx.shared.borrow().last_error;
        set_last_error(ctx, error);
    }
    Some(ApiOutcome::new(value, count))
}

fn with_routine(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    let (at, routine_at, count_at) = slots(name)?;
    // (The OVERLAPPED, the routine and the count whole: a 64-bit
    // program's may be above 4 GiB, #1979.)
    let (socket, overlapped, routine) = (args[0], whole_arg(ctx, args, at), whole_arg(ctx, args, routine_at));
    if overlapped == 0 || routine == 0 {
        return None;
    }
    let synchronous = ctx.shared.borrow().ext.get::<WinSockState>().sockets.get(&socket).map(|entry| entry.synchronous)?;
    let ioctl = name == "WSAIoctl";
    if !ioctl && !synchronous && crate::win32::kernel32::handle_port_bound(ctx, socket) {
        let _ = memory.write_ptr_at(overlapped, STATUS_PENDING);
        set_last_error(ctx, WSAEINVAL);
        return Some(ApiOutcome::new(SOCKET_ERROR, count));
    }
    let counted = whole_arg(ctx, args, count_at);
    let datagram_send = matches!(name, "WSASendTo" | "WSASendMsg");
    let kept = if datagram_send && counted != 0 { memory.read_u32_at(counted) } else { None };
    // Its hEvent the program's throughout (#1584).
    crate::win32::kernel32::quiet_event(ctx, overlapped, true);
    let event = 0;
    // The call as without the routine.
    let mut plain = args.to_vec();
    plain[routine_at] = 0;
    // (Its whole arguments too, the routine none.)
    let mut whole = crate::win32::x64::whole_args(ctx, args);
    whole[routine_at] = 0;
    let outcome = crate::win32::x64::as_call(ctx, &whole, || super::super::dispatch(ctx, memory, &ImportName::ByName(name.into()), &plain))?;
    let error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
    if outcome.value != 0 && error != WSA_IO_PENDING {
        crate::win32::kernel32::quiet_event(ctx, overlapped, false);
        return Some(outcome);
    }
    if synchronous || ioctl {
        // Done in the call: the OVERLAPPED says so (WSAIoctl's 0 bytes).
        let bytes = if ioctl || counted == 0 { 0 } else { memory.read_u32_at(counted).unwrap_or(0) };
        let size = u64::from(memory.ptr_size());
        let _ = memory.write_ptr_at(overlapped, 0);
        let _ = memory.write_ptr_at(overlapped + size, u64::from(bytes));
    }
    let now = !(datagram_send && outcome.value == 0);
    io_routines::watch(ctx, memory, socket, overlapped, routine, event, io_routines::Kind::Socket(super::wsa_error), now);
    if datagram_send && outcome.value == 0 {
        if let Some(kept) = kept {
            let _ = memory.write_u32_at(counted, kept);
        }
        set_last_error(ctx, WSA_IO_PENDING);
        return Some(ApiOutcome::new(SOCKET_ERROR, count));
    }
    Some(outcome)
}

#[cfg(test)]
#[path = "routines_tests.rs"]
mod tests;
