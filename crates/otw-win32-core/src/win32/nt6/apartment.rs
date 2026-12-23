//! Calls into another apartment (#1622), as measured on Windows
//! (`scripts/windows-oracle/com1622.c`, `testdata/com1622-windows.txt`):
//! a call through a proxy of an object of a single-threaded apartment runs
//! on the apartment's thread, when that thread next dispatches the message
//! COM posted for it: WM_USER to its message-only window of class
//! `OleMainThreadWndClass` ("OLEChannelWnd", the `wait` lines: the call has
//! not run when GetMessage returns the message, it has once
//! DispatchMessage has). The caller waits until then. Waiting in a
//! single-threaded apartment of its own, it carries out meanwhile what
//! other threads send to its windows and the calls made into its own
//! apartment (a call back into it runs on its thread), but not the messages
//! posted to it (the `pump` lines); in the multithreaded apartment it does
//! neither. A call into an apartment whose thread has ended fails with
//! RPC_E_SERVER_DIED_DNE.
//!
//! A call into the multithreaded apartment runs on one of Windows' own
//! threads of that apartment; OTW runs it on the caller's thread (#1669).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::{ApiContext, GuestMemory};

pub const RPC_E_SERVER_DIED_DNE: u64 = 0x8001_0012;
const E_FAIL: u64 = 0x8000_4005;

/// The multithreaded apartment, as `objctx::apartment` names it.
pub const MTA: u32 = 0;

/// The channel window's class, title and message.
pub const CHANNEL_CLASS: &str = "OleMainThreadWndClass";
const CHANNEL_TITLE: &[u8] = b"OLEChannelWnd";
pub const WM_USER: u32 = 0x0400;
/// Its window procedure (an entry point of OLE32's).
pub const CHANNEL_PROC: &str = "OleChannel_WndProc";

/// A call handed to another apartment's thread.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    id: u64,
    from: u32,
    to: u32,
    function: u64,
    args: Vec<u64>,
    floats: Vec<bool>,
    /// Its thread has begun it.
    taken: bool,
    /// What it returned, once done.
    result: Option<u64>,
}

/// The calls between the process's apartments, and each single-threaded
/// apartment's channel window.
#[derive(Debug, Default)]
pub struct Channel {
    calls: Vec<Call>,
    next: u64,
    windows: BTreeMap<u32, u32>,
}

/// How a call into another apartment ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// It ran: what it returned.
    Done(u64),
    /// The apartment's thread is gone.
    Died,
    /// The caller came off the CPU waiting: the call is made again when it
    /// is back, and finds this one on its way.
    Again,
}

pub fn arg_count(name: &str) -> Option<usize> {
    (name == CHANNEL_PROC).then_some(4)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if name != CHANNEL_PROC {
        return None;
    }
    let (hwnd, msg, wparam, lparam) = (a[0] as u32, a[1] as u32, a[2] as u32, a[3] as u32);
    if msg == WM_USER {
        run_incoming(ctx, memory);
        return Some(0);
    }
    Some(u64::from(crate::win32::user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)))
}

/// The wake-up key of a thread waiting for a call it made into another
/// apartment (above every user-mode address).
fn wake_key(thread: u32) -> u32 {
    0xFFFD_0000 | (thread & 0xFFFF)
}

/// The calling thread's apartment (a thread outside any counts as in the
/// multithreaded one, as it is once one exists).
pub fn here(ctx: &ApiContext, memory: &dyn GuestMemory) -> u32 {
    super::objctx::apartment(ctx, memory.current_thread()).unwrap_or(MTA)
}

/// The calling thread's channel window, made the first time: what an
/// object of its single-threaded apartment is called through. (Its
/// apartment's objects are marshalled on it, so it is made then.)
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let me = memory.current_thread();
    // (No procedure for it: code run without the process's image.)
    if here(ctx, memory) != me || ctx.builtin_proc(CHANNEL_PROC) == 0 {
        return;
    }
    let existing = ctx.shared.borrow_mut().ext.get_mut::<Channel>().windows.get(&me).copied();
    if existing.is_some_and(|hwnd| crate::win32::user::is_window(ctx, hwnd)) {
        return;
    }
    crate::win32::user::ensure_builtin_classes(ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        if !shared.gui.classes.iter().any(|c| c.name.eq_ignore_ascii_case(CHANNEL_CLASS)) {
            let atom = 0xC000 + shared.gui.classes.len() as u32;
            shared.gui.classes.push(crate::win32::GuestClass {
                name: CHANNEL_CLASS.to_owned(),
                wndproc: ctx.builtin_proc(CHANNEL_PROC),
                atom,
                ..crate::win32::GuestClass::default()
            });
        }
    }
    let hwnd = crate::win32::user::create_window(
        ctx,
        memory,
        crate::win32::user::CreateParams {
            class: CHANNEL_CLASS.to_owned(),
            title: CHANNEL_TITLE.to_vec(),
            style: 0x8000_0000 | 0x0400_0000, // WS_POPUP | WS_CLIPSIBLINGS
            parent: crate::win32::user::HWND_MESSAGE,
            ..Default::default()
        },
    );
    if hwnd != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<Channel>().windows.insert(me, hwnd);
    }
}

/// `function(args)` called in apartment `owner`: at once when it is the
/// caller's (or the multithreaded one), else on the apartment's thread,
/// the caller waiting. `floats` marks the arguments a 64-bit callee takes
/// in XMM registers.
pub fn call_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, function: u64, args: &[u64], floats: &[bool]) -> Ended {
    let me = memory.current_thread();
    if owner == MTA || owner == me || here(ctx, memory) == owner {
        return Ended::Done(direct(memory, function, args, floats));
    }
    // The call made again after the thread came off the CPU: its call is
    // on its way.
    let found = {
        let mut shared = ctx.shared.borrow_mut();
        let channel = shared.ext.get_mut::<Channel>();
        channel.calls.iter().rev().find(|c| c.from == me && c.to == owner && c.function == function && c.args == args).map(|c| c.id)
    };
    let id = match found {
        Some(id) => id,
        None => {
            if crate::win32::sync::thread_ended(ctx, owner) {
                return Ended::Died;
            }
            let (id, window) = {
                let mut shared = ctx.shared.borrow_mut();
                let channel = shared.ext.get_mut::<Channel>();
                channel.next += 1;
                let id = channel.next;
                channel.calls.push(Call { id, from: me, to: owner, function, args: args.to_vec(), floats: floats.to_vec(), taken: false, result: None });
                (id, channel.windows.get(&owner).copied())
            };
            if let Some(hwnd) = window {
                crate::win32::user::post(ctx, hwnd, WM_USER, 0, 0);
            }
            crate::win32::sync::wake(ctx, wake_key(owner), true);
            id
        }
    };
    wait(ctx, memory, id, owner)
}

/// The caller waits for its call `id`: in a single-threaded apartment
/// carrying out meanwhile the messages other threads send it and the calls
/// made into its apartment.
fn wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u64, owner: u32) -> Ended {
    let me = memory.current_thread();
    let pumps = here(ctx, memory) == me;
    loop {
        let state = ctx.shared.borrow().ext.find::<Channel>().and_then(|c| c.calls.iter().find(|c| c.id == id).map(|c| (c.result, c.taken)));
        match state {
            Some((Some(result), _)) => {
                take(ctx, id);
                return Ended::Done(result);
            }
            None => return Ended::Died,
            Some((None, _)) => {}
        }
        if crate::win32::sync::thread_ended(ctx, owner) || memory.stopping() {
            take(ctx, id);
            return Ended::Died;
        }
        if pumps {
            run_incoming(ctx, memory);
            crate::win32::user::deliver_sent(ctx, memory);
            // (What they did may have answered it.)
            let done = ctx.shared.borrow().ext.find::<Channel>().is_some_and(|c| c.calls.iter().any(|c| c.id == id && c.result.is_some()));
            if done {
                continue;
            }
        }
        if crate::win32::sync::nap(ctx, memory, wake_key(me), 20) == crate::win32::sync::Nap::OffCpu {
            return Ended::Again;
        }
    }
}

fn take(ctx: &ApiContext, id: u64) {
    ctx.shared.borrow_mut().ext.get_mut::<Channel>().calls.retain(|c| c.id != id);
}

fn direct(memory: &mut dyn GuestMemory, function: u64, args: &[u64], floats: &[bool]) -> u64 {
    let result = if floats.iter().any(|&f| f) && !memory.is_arm64() {
        memory.call_guest_float(function, args, floats).map(|(value, _)| value)
    } else {
        memory.call_guest_at(function, args)
    };
    result.unwrap_or(E_FAIL)
}

/// The calls made into the calling thread's apartment, carried out one
/// after another (the channel window's WM_USER, a wait of the thread's).
/// Whether any was.
pub fn run_incoming(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let me = memory.current_thread();
    let mut any = false;
    loop {
        let next = {
            let mut shared = ctx.shared.borrow_mut();
            let channel = shared.ext.get_mut::<Channel>();
            channel.calls.iter_mut().find(|c| c.to == me && !c.taken).map(|c| {
                c.taken = true;
                (c.id, c.from, c.function, c.args.clone(), c.floats.clone())
            })
        };
        let Some((id, from, function, args, floats)) = next else { return any };
        any = true;
        let result = direct(memory, function, &args, &floats);
        if let Some(call) = ctx.shared.borrow_mut().ext.get_mut::<Channel>().calls.iter_mut().find(|c| c.id == id) {
            call.result = Some(result);
        }
        crate::win32::sync::wake(ctx, wake_key(from), true);
    }
}

/// CoWaitForMultipleHandles(flags, timeout, count, handles, &index) of a
/// single-threaded apartment whose objects other apartments call: the
/// wait in short pieces, the calls made into the apartment carried out
/// between them (COWAIT_WAITALL 1, COWAIT_ALERTABLE 2; RPC_S_CALLPENDING
/// when the time is up).
pub fn co_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, timeout: u32, count: u32, handles: u32, out: u32) -> u64 {
    const RPC_S_CALLPENDING: u64 = 0x8001_0115;
    let start = ctx.shared.borrow().ticks();
    loop {
        run_incoming(ctx, memory);
        let waited = ctx.shared.borrow().ticks().saturating_sub(start);
        let left = if timeout == u32::MAX { u32::MAX } else { timeout.saturating_sub(u32::try_from(waited).unwrap_or(u32::MAX)) };
        let piece = left.min(10);
        let alertable = u32::from(flags & 2 != 0);
        let result = if count == 0 {
            match super::win32(ctx, memory, "KERNEL32.dll", "SleepEx", &[piece, alertable]) {
                0 => 0x102,
                other => other,
            }
        } else {
            super::win32(ctx, memory, "KERNEL32.dll", "WaitForMultipleObjectsEx", &[count, handles, flags & 1, piece, alertable])
        };
        match result {
            0x102 if left > piece => continue,
            0x102 => return RPC_S_CALLPENDING,
            u32::MAX => return 0x8007_0006,
            index => {
                let _ = memory.write_u32(out, index);
                return 0;
            }
        }
    }
}

/// Whether calls wait for the calling thread's apartment (a wait of its
/// that carries them out looks).
pub fn incoming(ctx: &ApiContext, thread: u32) -> bool {
    ctx.shared.borrow().ext.find::<Channel>().is_some_and(|c| c.calls.iter().any(|c| c.to == thread && !c.taken))
}

/// The channel window of `thread`'s apartment, if it has one.
pub fn window_of(ctx: &ApiContext, thread: u32) -> Option<u32> {
    ctx.shared.borrow().ext.find::<Channel>().and_then(|c| c.windows.get(&thread).copied())
}
