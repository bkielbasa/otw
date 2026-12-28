//! WSAProviderConfigChange (#2265), as `ws2265.c pcc-*` saw it on Windows
//! Server 2025 and 2022, 32-bit and 64-bit alike:
//!
//! - With the handle at the pointer NULL: 0 and a new handle there (of
//!   type 3, not signaled), an OVERLAPPED given left alone.
//! - With that handle and an OVERLAPPED: WSA_IO_PENDING until the
//!   machine's providers change. CancelIo ends it with STATUS_CANCELLED,
//!   the handle closed with STATUS_OPLOCK_HANDLE_CLOSED; its event is set.
//! - No pointer WSAEFAULT, another handle WSA_INVALID_HANDLE.
//!
//! OTW's providers never change, so nothing else ends a wait. Without an
//! OVERLAPPED the call blocks, as Microsoft documents (not measured).
//!
//! Not done: the completion routine of a wait cancelled is not called.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::*;

const WSA_INVALID_HANDLE: u32 = 6;
const WSA_IO_PENDING: u32 = 997;
const STATUS_CANCELLED: u64 = 0xC000_0120;
const STATUS_OPLOCK_HANDLE_CLOSED: u64 = 0xC000_014B;
const FILE_TYPE_PIPE: u64 = 3;

/// The handles given out, each with the OVERLAPPEDs that wait on it.
#[derive(Default)]
struct Watches(BTreeMap<u32, Vec<u64>>);

fn is_watch(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().ext.find::<Watches>().is_some_and(|watches| watches.0.contains_key(&handle))
}

/// WSAProviderConfigChange(&handle, overlapped, routine); `None` for
/// another call.
pub(super) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    if name != "WSAProviderConfigChange" {
        return None;
    }
    // (Both pointers whole: a 64-bit program's may be above 4 GiB.)
    let (handle_at, overlapped) = (whole_arg(ctx, args, 0), whole_arg(ctx, args, 1));
    let code = change(ctx, memory, handle_at, overlapped);
    if code != 0 {
        set_last_error(ctx, code);
    }
    Some(ApiOutcome::new(if code == 0 { 0 } else { SOCKET_ERROR }, count))
}

fn change(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle_at: u64, overlapped: u64) -> u32 {
    if !started(ctx) {
        return WSANOTINITIALISED;
    }
    let Some(handle) = (handle_at != 0).then(|| memory.read_ptr_at(handle_at)).flatten() else {
        return WSAEFAULT;
    };
    if handle == 0 {
        let mut shared = ctx.shared.borrow_mut();
        let Some(made) = shared.pinned_stand_in("provider changes") else { return WSAENOBUFS };
        shared.ext.get_mut::<Watches>().0.insert(made, Vec::new());
        drop(shared);
        let _ = memory.write_ptr_at(handle_at, u64::from(made));
        return 0;
    }
    let Some(handle) = u32::try_from(handle).ok().filter(|&handle| is_watch(ctx, handle)) else {
        return WSA_INVALID_HANDLE;
    };
    if overlapped != 0 {
        crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
        ctx.shared.borrow_mut().ext.get_mut::<Watches>().0.entry(handle).or_default().push(overlapped);
        return WSA_IO_PENDING;
    }
    // Until the process ends, or another thread closes the handle.
    loop {
        let seen = asleep::seen();
        if memory.stopping() {
            return WSAEINTR;
        }
        if !is_watch(ctx, handle) {
            return WSA_INVALID_HANDLE;
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) || crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        asleep::sleep(ctx, memory, seen, None);
    }
}

/// CancelIo or CancelIoEx of one of the handles: whether a wait (the one
/// of `overlapped`, if given) ended; `None` for any other handle.
pub(super) fn cancel(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: Option<u64>) -> Option<bool> {
    is_watch(ctx, handle).then(|| end(ctx, memory, handle, overlapped, STATUS_CANCELLED))
}

fn end(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: Option<u64>, status: u64) -> bool {
    let ended: Vec<u64> = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(waits) = shared.ext.get_mut::<Watches>().0.get_mut(&handle) else { return false };
        let (ended, left) = waits.drain(..).partition(|&wait| overlapped.is_none_or(|o| o == wait));
        *waits = left;
        ended
    };
    for &wait in &ended {
        crate::win32::kernel32::end_handle_io(ctx, memory, handle, wait, status, 0, false, false);
    }
    !ended.is_empty()
}

/// KERNEL32's calls of one of the handles; `None`: not this module's.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let handle = args.first().and_then(|&handle| u32::try_from(handle).ok()).filter(|&handle| is_watch(ctx, handle))?;
    match name {
        "CloseHandle" => {
            end(ctx, memory, handle, None, STATUS_OPLOCK_HANDLE_CLOSED);
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.ext.get_mut::<Watches>().0.remove(&handle);
                shared.stand_ins.remove(&handle);
                shared.pinned.remove(&handle);
            }
            crate::win32::kernel32::forget_handle_port(ctx, handle);
            crate::win32::sync::forget_file_handle(ctx, handle);
            crate::win32::handle_values::closed(ctx, handle);
            asleep::tell();
            Some(ApiOutcome::wide(1, 1))
        }
        "GetFileType" => Some(ApiOutcome::wide(FILE_TYPE_PIPE, 1)),
        "GetHandleInformation" => {
            if let Some(&flags) = args.get(1).filter(|&&flags| flags != 0) {
                let _ = memory.write_u32_at(flags, 0);
            }
            Some(ApiOutcome::wide(1, 2))
        }
        _ => None,
    }
}

/// What a wait on one of the handles waits for: itself, unset.
pub(super) fn file_object(ctx: &ApiContext, handle: u32) -> Option<(u32, bool)> {
    is_watch(ctx, handle).then_some((handle, false))
}

/// The process ends (`Dll::reset_for_process`).
pub(super) fn reset(shared: &mut SharedState) {
    shared.ext.reset::<Watches>();
}

#[cfg(test)]
#[path = "config_change_tests.rs"]
mod tests;
