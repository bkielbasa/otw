//! What a wait refuses (#1373), as measured on Windows
//! (`scripts/windows-oracle/wait1373.c`, Server 2025 and 2022, 64-bit
//! and 32-bit alike; kept as `testdata/wait1373-windows.txt`):
//!
//! - A value that is no handle (NULL, a closed handle, a made-up value, a
//!   predefined registry key, a GDI object, a window, a module or a heap
//!   passed as a handle): WAIT_FAILED with ERROR_INVALID_HANDLE
//!   (STATUS_INVALID_HANDLE from the Nt calls), from WaitForSingleObject(Ex),
//!   WaitForMultipleObjects (any or all, wherever it stands among the
//!   handles, a signalled one before it or not), MsgWaitForMultipleObjects
//!   and SignalObjectAndWait, which then signals nothing.
//! - A handle without SYNCHRONIZE (an event duplicated with
//!   EVENT_MODIFY_STATE only), and a handle of a kind that cannot be
//!   waited on (a file mapping, an open registry key, a token, a window
//!   station, a desktop): WAIT_FAILED with ERROR_ACCESS_DENIED
//!   (STATUS_ACCESS_DENIED).
//! - A completion port can be waited on alone or among others for any
//!   (not signalled while empty) but not for all: ERROR_INVALID_HANDLE.
//! - WaitForMultipleObjects of 0 or more than 64 handles, and a wait for
//!   all with a handle twice (or two handles to one object):
//!   ERROR_INVALID_PARAMETER. MsgWaitForMultipleObjects takes 0 to 63.
//! - A file and an ended thread are signalled; a console's input (with
//!   nothing typed) and output, an empty job and an empty completion port
//!   are not. A pipe's end is as its I/O left it (`ipc::file_event`).
//!
//! OTW numbers its objects in many tables; a value none of them has and
//! that is no stand-in OTW handed out (`no_handle::known`, #1383: 0x1234,
//! a module, a heap) is no handle. A stand-in (a handle with no object
//! behind it, `SharedState::stand_ins`) keeps the old answer: signalled.
//! The low two bits of a handle are the program's (`no_handle::untag`):
//! the waits take the handle they name.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ERROR_ACCESS_DENIED: u32 = 5;
pub(super) const ERROR_INVALID_PARAMETER: u32 = 87;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;

/// Why a wait refuses a handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No handle: ERROR_INVALID_HANDLE.
    NoHandle,
    /// No SYNCHRONIZE, or a kind that cannot be waited on:
    /// ERROR_ACCESS_DENIED.
    Denied,
}

impl Refusal {
    /// Its Win32 error.
    pub fn error(self) -> u32 {
        match self {
            Refusal::NoHandle => ERROR_INVALID_HANDLE,
            Refusal::Denied => ERROR_ACCESS_DENIED,
        }
    }
}

/// The NTSTATUS of a failed wait whose last error is `error`.
pub fn wait_status(error: u32) -> u32 {
    if error == ERROR_ACCESS_DENIED {
        STATUS_ACCESS_DENIED
    } else {
        STATUS_INVALID_HANDLE
    }
}

/// The lowest value above OTW's handles (window stations' and desktops'
/// are the highest it numbers, below 0x0F00_0000); above it are only the
/// pseudo and standard values (0xFFFF_FFF0 up) and the predefined
/// registry keys (0x8000_0000 up).
const ABOVE_HANDLES: u32 = 0x1000_0000;

/// Whether this process's `handle` is a completion port.
pub fn is_port(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().nt.ports.contains_key(&handle)
}

/// What a wait says to `handle` (None: it waits on it).
pub fn refusal(ctx: &ApiContext, handle: u32) -> Option<Refusal> {
    if handle >= 0xFFFF_FFF0 {
        // The pseudo handles (#1363) and the standard values: as before;
        // -3 to -9 and -13 are no handle (#1383).
        return crate::win32::no_handle::is_no_handle(ctx, handle).then_some(Refusal::NoHandle);
    }
    adopt(ctx, handle);
    let pid = ctx.shared.borrow().pid;
    let sync_object = {
        let shared = ctx.shared.borrow();
        shared.sync.objects.contains_key(&handle) || shared.sync.shared.contains_key(&handle)
    };
    if sync_object && !was_closed(ctx, handle) {
        return access::denies(ctx, handle, access::SYNCHRONIZE).then_some(Refusal::Denied);
    }
    if crate::win32::no_handle::is_no_handle(ctx, handle) {
        return Some(Refusal::NoHandle);
    }
    use crate::win32::kobj::Object as K;
    let kernel = crate::win32::kobj::with(|k| match k.get(pid, handle) {
        None => None,
        Some(K::Section { .. } | K::ReservedSection { .. } | K::FileMapping { .. } | K::Token { .. } | K::ProcessToken { .. }) => Some(Some(Refusal::Denied)),
        Some(_) => Some(None),
    });
    if let Some(answer) = kernel {
        // (A shared event's without SYNCHRONIZE is `sync_object`'s.)
        return answer.or_else(|| access::denies(ctx, handle, access::SYNCHRONIZE).then_some(Refusal::Denied));
    }
    {
        let shared = ctx.shared.borrow();
        if shared.files.contains_key(&handle) {
            return None;
        }
        if shared.file_mappings.contains_key(&handle) {
            return Some(Refusal::Denied);
        }
    }
    if crate::win32::dlls::registry::console().input_of(pid, handle).is_some() || crate::win32::dlls::registry::console().is_screen(pid, handle) {
        return None;
    }
    if crate::win32::registry::handle_path(handle).is_some() {
        // An open key cannot be waited on; a predefined one is no handle.
        return Some(if handle >= 0x8000_0000 { Refusal::NoHandle } else { Refusal::Denied });
    }
    if crate::win32::sandbox::desktop::is_object(pid, handle) {
        return Some(Refusal::Denied);
    }
    {
        let shared = ctx.shared.borrow();
        if shared.gdi.objects.contains_key(&handle) || shared.gdi.dcs.contains_key(&handle) {
            return Some(Refusal::NoHandle);
        }
    }
    if crate::win32::kobj::window_process(handle).is_some() || handle >= ABOVE_HANDLES {
        return Some(Refusal::NoHandle);
    }
    // (What is left is a handle OTW knows: `no_handle::is_no_handle` took
    // the rest. A stand-in counts as signalled.)
    None
}

/// The first of `handles` a wait refuses, as Windows looks at them: in
/// order; a completion port in a wait for all is no handle there.
pub fn first_refusal(ctx: &ApiContext, handles: &[u32], all: bool) -> Option<Refusal> {
    handles.iter().find_map(|&h| refusal(ctx, h).or_else(|| (all && is_port(ctx, h)).then_some(Refusal::NoHandle)))
}

/// Whether a wait for all names one object twice: the same handle, or
/// two handles to one shared object.
pub fn names_twice(ctx: &ApiContext, handles: &[u32]) -> bool {
    let mut seen: Vec<(u64, u32)> = Vec::with_capacity(handles.len());
    for &h in handles {
        // (A shared object by its kernel object, else by the handle.)
        adopt(ctx, h);
        let owner = ctx.shared.borrow().sync.shared.get(&h).copied();
        // (A socket and its copy are one file object, #1552.)
        let file = || ctx.shared.borrow().stand_ins.contains_key(&h).then(|| crate::win32::dlls::registry::file_object(ctx, h)).flatten();
        let key = match owner.and_then(|owner| crate::win32::kobj::with(|k| k.object_id(owner, h))) {
            Some(id) => (id, 1),
            None => match file() {
                Some((object, _)) => (u64::from(object), 2),
                None => (u64::from(h), 0),
            },
        };
        if seen.contains(&key) {
            return true;
        }
        seen.push(key);
    }
    false
}

/// What SignalObjectAndWait would signal at `handle`: an event, a mutex or
/// a semaphore (one shared with other processes too); else None (and a
/// timer: it cannot be signalled so).
pub fn signal_kind(ctx: &ApiContext, handle: u32) -> Option<ObjectKind> {
    adopt(ctx, handle);
    // (A completion port is an event inside OTW, not to be set so.)
    if was_closed(ctx, handle) || is_port(ctx, handle) {
        return None;
    }
    object_kind(ctx, handle).filter(|kind| matches!(kind, ObjectKind::Event | ObjectKind::Mutex | ObjectKind::Semaphore))
}

/// Whether `handle` is never signalled for a wait as OTW keeps it: a
/// console's output, a job (OTW has no end-of-job time limit).
pub fn never_signalled(ctx: &ApiContext, handle: u32) -> bool {
    let pid = {
        let shared = ctx.shared.borrow();
        // (The synchronisation objects first, without another lock: VLC's
        // threads wait thousands of times a second.)
        // (A completion port is an event of its own, set while packets
        // wait: `nt`.)
        if shared.sync.objects.contains_key(&handle) || shared.sync.shared.contains_key(&handle) || handle >= 0xFFFF_FFFE {
            return false;
        }
        shared.pid
    };
    if crate::win32::kobj::with(|k| matches!(k.get(pid, handle), Some(crate::win32::kobj::Object::Job { .. }))) {
        return true;
    }
    crate::win32::dlls::registry::console().is_screen(pid, handle)
}
