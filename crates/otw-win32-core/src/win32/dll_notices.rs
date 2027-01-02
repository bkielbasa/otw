//! What a process's DLLs are told of its threads and of its end (#2620),
//! as measured on Windows Server 2025 and 2022, 32- and 64-bit
//! (`scripts/windows-oracle/exit2620.c`, `testdata/exit2620-windows.txt`):
//!
//! - A thread that begins: DLL_THREAD_ATTACH in the order the DLLs were
//!   mapped; one that ends: DLL_THREAD_DETACH in the reverse of the order
//!   they were initialised. Not the DLLs that asked for none
//!   (DisableThreadLibraryCalls), unless they have thread-local data.
//! - ExitProcess, the C run-time's exit and `_exit`, and the end of the
//!   last thread: the process's other threads are gone at once, whatever
//!   they were doing, then every DLL gets DLL_PROCESS_DETACH, lpReserved
//!   set, in the reverse of the order they were initialised, on the thread
//!   that ends the process. Not a DLL still in its attach or being
//!   unloaded, nor one loaded meanwhile. A DLL loaded in another's attach
//!   counts as initialised after it (#2879, `detach2879.c`). The first
//!   thread, ending last, is
//!   told of as a thread before that, and the TLS callbacks hear nothing
//!   of the process's end then; another thread is not.
//! - A DLL's TLS callbacks come before its DllMain, their Reserved NULL.
//! - TerminateProcess, an exception nobody handled and `abort` tell none.
//!
//! What a DLL finds as it is told of the process's end: the other threads'
//! handles signalled, their mutexes abandoned, their windows gone, no new
//! thread to be had, the pool's callbacks waited for at once. A critical
//! section or SRW lock such a thread held ends the process there and then
//! ([`lock_lost`]), as do ExitProcess and ExitThread; with the first exit
//! code, and no other DLL told. A wait for anything else that never comes
//! never ends, on Windows as here: End task (TerminateProcess from another
//! process) does.
//!
//! On Windows the loader's lock keeps these calls apart, so ExitProcess
//! waits for a DllMain another thread is in, for good if need be. OTW has
//! no such lock: it waits too, but not for good ([`LOADER_ROUNDS`]).
//!
//! The program's own TLS callbacks are not called (#1484), and the threads
//! OTW makes for callbacks are not told of (#2616).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

use crate::win32::{sync, ApiContext, ApiOutcome, GuestMemory};

pub const DLL_PROCESS_DETACH: u32 = 0;
const DLL_PROCESS_ATTACH: u32 = 1;
const DLL_THREAD_ATTACH: u32 = 2;
const DLL_THREAD_DETACH: u32 = 3;

/// How the process ends when a thread that is telling the DLLs of its end
/// ends the process or itself (STATUS_STACK_BUFFER_OVERRUN, a fail-fast).
const FAIL_FAST: u32 = 0xC000_0409;
/// How the process ends when a thread-pool callback calls ExitThread
/// (STATUS_INVALID_THREAD, `leave2655.c`, #2677).
const INVALID_THREAD: u32 = 0xC000_071C;

/// How often, 10 ms apart, ExitProcess looks whether other threads are
/// out of their DllMains before it goes on without them: 5 s.
const LOADER_ROUNDS: u32 = 500;

/// Who is being told what in a process.
#[derive(Clone, Debug, Default)]
pub struct Notices {
    /// How many DLLs were initialised, or began to be.
    initialised: u32,
    /// The DLLs being told of their attach, each with the place in that
    /// order it had as its attach began.
    begun: Vec<(u32, u32)>,
    /// How many there were when the last DLL the process started with was
    /// initialised: those after it were loaded in the next one's attach.
    settled: u32,
    /// The threads in a DllMain or a TLS callback, once for each.
    telling: Vec<u32>,
    /// The threads that were told of as they began.
    entered: BTreeSet<u32>,
    /// The threads whose end the DLLs are being told, and were.
    leaving: BTreeSet<u32>,
    left: BTreeSet<u32>,
    /// The threads OTW made for callbacks that have not ended.
    own: BTreeSet<u32>,
    /// The process's first thread ended.
    first_ended: bool,
    /// The thread that ends the process, and the exit code.
    ender: Option<(u32, u32)>,
    /// How often it looked for threads in a DllMain ([`LOADER_ROUNDS`]).
    looks: u32,
    /// The other threads are gone, and the DLLs are being told.
    alone: bool,
    /// Those threads: stopped where they are, for good.
    stopped: Vec<u32>,
}

/// What becomes of a call that is to end the process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The thread came off the CPU: the call is made again.
    Again,
    /// The process ends with this code, its DLLs told.
    Told(u32),
    /// The process ends with this code at once: some DLLs, among them the
    /// C run-time's, which writes its streams as it is told, are not told.
    Cut(u32),
}

/// What becomes of a thread that ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    /// The thread came off the CPU: the call is made again.
    Again,
    /// The thread ends.
    Ends,
    /// The process ends with this code at once.
    Process(u32),
}

/// A DLL to be told something.
struct Dll {
    base: u32,
    entry: u32,
    callbacks: Vec<u32>,
}

/// The code the process ends with, once its DLLs are being told so and it
/// has but the one thread.
pub fn shutting_down(ctx: &ApiContext) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let notices = &shared.dll_notices;
    notices.ender.filter(|_| notices.alone).map(|(_, code)| code)
}

/// A thread of OTW's own making, at the built-in `entry(param)`, to call
/// the program back: none as the process ends.
pub fn own_thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, entry: u32, param: u32, stack: u32) -> Option<u32> {
    if shutting_down(ctx).is_some() {
        return None;
    }
    let id = memory.create_thread(entry, param, stack)?;
    ctx.shared.borrow_mut().dll_notices.own.insert(id);
    Some(id)
}

/// Thread `id` ended, however it did.
pub fn thread_ended(ctx: &ApiContext, id: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let first = shared.main_thread == id;
    let notices = &mut shared.dll_notices;
    notices.first_ended |= first;
    // (TerminateThread on it before it got anywhere: another may.)
    notices.ender = notices.ender.filter(|&(ender, _)| ender != id || notices.alone);
    notices.telling.retain(|&other| other != id);
    for threads in [&mut notices.entered, &mut notices.leaving, &mut notices.left, &mut notices.own] {
        threads.remove(&id);
    }
}

/// The process ended: nothing is kept of the threads it stopped.
pub fn process_ended(ctx: &ApiContext) {
    let stopped = std::mem::take(&mut ctx.shared.borrow_mut().dll_notices.stopped);
    for id in stopped {
        crate::kernel::suspend::forget(id);
    }
}

/// The DLL at `base` was told DLL_PROCESS_ATTACH and is there to stay. Its
/// place among the others is the one it had as its attach began: a DLL
/// loaded in there comes after it, and is told of the process's end before
/// it (#2879, `detach2879-windows.txt`, `in-attach`).
pub fn initialised(ctx: &ApiContext, base: u32) {
    let (order, moved) = {
        let notices = &mut ctx.shared.borrow_mut().dll_notices;
        match notices.begun.iter().position(|&(dll, _)| dll == base) {
            Some(at) => (notices.begun.remove(at).1, None),
            // One the process started with, whose attach nobody saw begin:
            // what was initialised since the one before it was loaded in
            // its attach.
            None => {
                let after = notices.settled;
                notices.initialised += 1;
                notices.settled = notices.initialised;
                for (_, order) in notices.begun.iter_mut().filter(|(_, order)| *order > after) {
                    *order += 1;
                }
                (after + 1, Some(after))
            }
        }
    };
    let mut modules = ctx.modules.borrow_mut();
    if let Some(after) = moved {
        for order in modules.iter_mut().filter_map(|m| m.attached.as_mut()).filter(|order| **order > after) {
            *order += 1;
        }
    }
    if let Some(module) = modules.iter_mut().find(|m| m.image_base == base) {
        module.attached = Some(order);
    }
}

/// `call`s into a DLL (DllMain, a TLS callback) from here: the process
/// does not end under it, if another thread ends it.
pub fn telling<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: impl FnOnce(&mut dyn GuestMemory) -> R) -> R {
    let me = memory.current_thread();
    ctx.shared.borrow_mut().dll_notices.telling.push(me);
    let result = call(memory);
    let telling = &mut ctx.shared.borrow_mut().dll_notices.telling;
    if let Some(at) = telling.iter().rposition(|&id| id == me) {
        telling.remove(at);
    }
    result
}

/// The DLL at `base`, just loaded, is told DLL_PROCESS_ATTACH: what its
/// DllMain answered (None: it has none, or did not return).
pub fn attach(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) -> Option<u32> {
    let dll = {
        let mut modules = ctx.modules.borrow_mut();
        let module = modules.iter_mut().find(|m| m.image_base == base)?;
        module.attached = Some(0);
        Dll { base, entry: module.entry, callbacks: module.tls_callbacks.clone() }
    };
    begins(ctx, base);
    tell(ctx, memory, &dll, DLL_PROCESS_ATTACH, 0, true)
}

/// The attach of the DLL at `base` begins: its place among the
/// initialised is taken now ([`initialised`]).
fn begins(ctx: &ApiContext, base: u32) {
    let notices = &mut ctx.shared.borrow_mut().dll_notices;
    notices.initialised += 1;
    let order = notices.initialised;
    notices.begun.retain(|&(other, _)| other != base);
    notices.begun.push((base, order));
}

/// Whether the running thread goes on elsewhere, or not at all.
fn gone(memory: &dyn GuestMemory) -> bool {
    memory.stopping() || memory.resume_pending()
}

/// `dll`'s TLS callbacks (if `tls`) and its DllMain are called with
/// `reason`; DllMain's answer.
fn tell(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &Dll, reason: u32, reserved: u32, tls: bool) -> Option<u32> {
    telling(ctx, memory, |memory| {
        for &callback in dll.callbacks.iter().filter(|_| tls) {
            memory.call_guest_wide(callback, &[u64::from(dll.base), u64::from(reason), 0]);
            if gone(memory) {
                return None;
            }
        }
        (dll.entry != 0).then(|| memory.call_guest(dll.entry, &[dll.base, reason, reserved])).flatten()
    })
}

/// The DLLs that hear of threads (`threads`) or of the process's end:
/// those told of their attach that are not on their way out, in the order
/// they were mapped, each with the order it was initialised in (0: it is
/// still in its attach).
fn listening(ctx: &ApiContext, threads: bool) -> Vec<(u32, Dll)> {
    let shared = ctx.shared.borrow();
    let quiet = &shared.sync.quiet_modules;
    ctx.modules
        .borrow()
        .iter()
        .filter(|m| !m.going && (m.entry != 0 || !m.tls_callbacks.is_empty()))
        .filter(|m| !threads || m.thread_local || !quiet.contains(&m.image_base))
        .filter_map(|m| Some((m.attached?, Dll { base: m.image_base, entry: m.entry, callbacks: m.tls_callbacks.clone() })))
        .collect()
}

/// [`listening`], in the reverse of the order they were initialised in,
/// without those still in their attach.
fn leaving(ctx: &ApiContext, threads: bool) -> Vec<Dll> {
    let mut dlls = listening(ctx, threads);
    dlls.retain(|&(order, _)| order != 0);
    dlls.sort_by_key(|&(order, _)| std::cmp::Reverse(order));
    dlls.into_iter().map(|(_, dll)| dll).collect()
}

/// The running thread, one the program made, begins.
pub fn thread_begins(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    ctx.shared.borrow_mut().dll_notices.entered.insert(memory.current_thread());
    for (_, dll) in listening(ctx, true) {
        tell(ctx, memory, &dll, DLL_THREAD_ATTACH, 0, true);
        if gone(memory) {
            return;
        }
    }
}

/// The DLLs are told that the running thread ends.
fn thread_leaves(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let me = memory.current_thread();
    ctx.shared.borrow_mut().dll_notices.leaving.insert(me);
    for dll in leaving(ctx, true) {
        tell(ctx, memory, &dll, DLL_THREAD_DETACH, 0, true);
        if gone(memory) {
            break;
        }
    }
    let notices = &mut ctx.shared.borrow_mut().dll_notices;
    notices.leaving.remove(&me);
    notices.left.insert(me);
}

/// The process's threads other than the running one that have not ended,
/// nor are about to with all told of it.
pub(super) fn others(ctx: &ApiContext, memory: &dyn GuestMemory) -> BTreeSet<u32> {
    let mut threads: BTreeSet<u32> = memory.waiting_threads().into_iter().chain(memory.threads_beneath()).collect();
    let shared = ctx.shared.borrow();
    threads.extend(sync::live_threads(&shared.sync));
    threads.extend(&shared.dll_notices.own);
    if shared.main_thread != 0 {
        threads.insert(shared.main_thread);
    }
    if shared.dll_notices.first_ended {
        threads.remove(&shared.main_thread);
    }
    threads.remove(&memory.current_thread());
    threads.retain(|id| !shared.dll_notices.left.contains(id));
    threads
}

/// The running thread ends with `code` (ExitThread, its start routine
/// returned): the DLLs are told, of the process's end if it is its last.
pub fn thread_ends(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) -> Leave {
    let me = memory.current_thread();
    let (first, told) = {
        let shared = ctx.shared.borrow();
        let notices = &shared.dll_notices;
        if let Some((_, code)) = notices.ender.filter(|&(ender, _)| ender == me) {
            return Leave::Process(code);
        }
        if notices.leaving.contains(&me) {
            return Leave::Process(FAIL_FAST);
        }
        if shared.timer_queues.in_pool_callback(me) {
            return Leave::Process(INVALID_THREAD);
        }
        // (Told: ExitThread made again by a thread that came off the CPU
        // in it.)
        (shared.main_thread == me, notices.left.contains(&me))
    };
    // (Threads kept for the next timer do not keep the process, #3031.)
    if !crate::win32::workers::gone_before(ctx, memory) {
        return Leave::Again;
    }
    if !told && (first || !others(ctx, memory).is_empty()) {
        thread_leaves(ctx, memory);
    }
    // (Looked at again: they ran while the DLLs were told.)
    if gone(memory) || !others(ctx, memory).is_empty() {
        return Leave::Ends;
    }
    match process_ends_as(ctx, memory, code, !first) {
        End::Again => Leave::Again,
        End::Told(_) => Leave::Ends,
        End::Cut(code) => Leave::Process(code),
    }
}

/// The running thread returned from its start routine to where the kernel
/// had it start ([`thread_ends`]): one OTW made for a callback, which the
/// DLLs heard nothing of, just ends.
pub fn thread_returns(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) -> Leave {
    let me = memory.current_thread();
    crate::win32::workers::leave_pool_callback(ctx, me);
    let told = {
        let shared = ctx.shared.borrow();
        shared.main_thread == me || shared.dll_notices.entered.contains(&me)
    };
    if told { thread_ends(ctx, memory, code) } else { Leave::Ends }
}

/// The running thread ends the process with `code` (ExitProcess, `exit`):
/// the other threads are gone and the DLLs are told.
pub fn process_ends(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) -> End {
    process_ends_as(ctx, memory, code, true)
}

/// ExitProcess(`code`), and what the C run-time's `exit`, `_exit` and
/// MSVCRT's `abort` do once they are done themselves: the DLLs are told,
/// then what OTW keeps in memory for the process is written. The answer of
/// the call, which has `count` arguments and does not return.
pub fn exit_process(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, count: usize) -> ApiOutcome {
    use crate::win32::{clipboard, crt_base, dlls, mapped_file, registry, security::object_acl};
    // OLE's clipboard window goes with the process, rendering what it
    // still promised (#669): with the program's threads and DLLs there.
    clipboard::process_exiting(ctx, memory);
    let (code, told) = match process_ends(ctx, memory, code) {
        End::Again => return ApiOutcome::new(0, count),
        End::Told(code) => (code, true),
        End::Cut(code) => (code, false),
    };
    if told {
        // MSVCRT, told after the DLLs that use it, runs the functions its
        // `_onexit` was given (#2656).
        dlls::registry::crt().msvcrt_process_ends(ctx, memory);
    }
    // What views of files wrote is the files' (#1369).
    mapped_file::process_exiting(ctx, memory);
    registry::flush();
    object_acl::flush();
    if told {
        // (The C run-time's stream buffers: written as its DLL is told the
        // process ends, #999, after those that use it.)
        dlls::registry::crt().flush_streams(ctx, memory);
        crt_base::flush_stderr();
    }
    ApiOutcome { exit_code: Some(code), ..ApiOutcome::new(code, count) }
}

fn process_ends_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, tls: bool) -> End {
    if gone(memory) {
        return End::Cut(code);
    }
    let me = memory.current_thread();
    if ctx.shared.borrow().dll_notices.leaving.contains(&me) {
        return End::Cut(FAIL_FAST);
    }
    loop {
        let (ender, first, looks) = {
            let notices = &mut ctx.shared.borrow_mut().dll_notices;
            let (ender, first) = *notices.ender.get_or_insert((me, code));
            // (ExitProcess from a DLL that is being told.)
            if ender == me && notices.alone {
                return End::Cut(first);
            }
            // A DLL another thread is in is done with it first: with its
            // attach, or what it writes as a thread ends. (Another thread
            // that ends the process already has this one stopped.)
            if ender == me && (notices.looks >= LOADER_ROUNDS || notices.telling.iter().all(|&id| id == me)) {
                break;
            }
            notices.looks += u32::from(ender == me);
            (ender, first, notices.looks)
        };
        if sync::ending(ctx, memory) {
            return End::Cut(first);
        }
        if ender == me && looks == LOADER_ROUNDS {
            eprintln!("[exit] another thread stays in a DllMain: the process ends without it");
        }
        if !sync::pause(ctx, memory, 10) {
            if ender == me {
                ctx.shared.borrow_mut().dll_notices.ender = None;
            }
            return End::Again;
        }
    }
    stop_others(ctx, memory, code);
    for dll in leaving(ctx, false) {
        // (One that went since the list was made is not called: its
        // memory may be gone, #2879.)
        if !ctx.modules.borrow().iter().any(|m| m.image_base == dll.base && !m.going) {
            continue;
        }
        tell(ctx, memory, &dll, DLL_PROCESS_DETACH, 1, tls);
        if gone(memory) {
            return End::Cut(code);
        }
    }
    End::Told(code)
}

/// The process's other threads are gone, as Windows ends them before it
/// tells the DLLs: each stops where it is, as one SuspendThread stopped
/// does (`suspend`), and runs none of the program's code again; to the
/// thread that goes on it has ended with `code`. (Marked as TerminateThread
/// marks one, it would run on until the callbacks it is in return.)
fn stop_others(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) {
    let others = others(ctx, memory);
    let pid = {
        let mut shared = ctx.shared.borrow_mut();
        shared.dll_notices.alone = true;
        shared.pid
    };
    for &id in &others {
        crate::kernel::suspend::suspend(id);
        ctx.shared.borrow_mut().dll_notices.stopped.push(id);
        crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_THREAD | u64::from(id));
        memory.kick_thread(id);
    }
    for id in others {
        sync::seen_ended(ctx, id, code);
        crate::win32::user::thread_ended(ctx, id);
    }
}

/// The running thread is to wait for a critical section or an SRW lock
/// another holds: as the process ends, one that is gone. The process then
/// ends as this call returns, as on Windows; true if so.
pub fn lock_lost(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let Some(code) = shutting_down(ctx) else { return false };
    memory.end_process(code)
}

#[cfg(test)]
#[path = "dll_notices_tests.rs"]
mod tests;
