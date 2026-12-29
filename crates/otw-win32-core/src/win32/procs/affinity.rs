//! The processors a process's threads may run on (#2588):
//! GetProcessAffinityMask, SetProcessAffinityMask, SetThreadAffinityMask
//! and the processor-group forms, as Windows answers (nana2588.cpp
//! `affinity`, Server 2025 and 2022, x64 and x86):
//!
//! - A process's mask may be any of the system's processors, 0 and any
//!   other bit are ERROR_INVALID_PARAMETER; no process's handle
//!   ERROR_INVALID_HANDLE; without PROCESS_SET_INFORMATION, or once the
//!   process has ended, ERROR_ACCESS_DENIED.
//! - It is every thread's mask from then on, whatever SetThreadAffinityMask
//!   gave them, and that of the processes it starts.
//! - A thread's may be any of its process's: SetThreadAffinityMask
//!   answers the one before. Other bits are ERROR_INVALID_PARAMETER for a
//!   64-bit program; a 32-bit one's are left out, and it is refused when
//!   none is left.
//!
//! `platform::affinity` keeps the threads to their masks, by thread id. A
//! mask of all the processors the process is told of is no restriction.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::platform::affinity as threads;
use crate::win32::{sync, tid, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// A process some of whose threads are kept to some processors.
struct Masks {
    process: u64,
    /// The processors it is told of.
    system: u64,
    /// The threads with a mask of their own.
    threads: BTreeMap<u32, u64>,
}

impl Masks {
    /// What the system keeps a thread to: 0, none.
    fn kept(&self, mask: u64) -> u64 {
        if mask == self.system { 0 } else { mask }
    }
}

static PROCESSES: Mutex<BTreeMap<u32, Masks>> = Mutex::new(BTreeMap::new());

/// (Taken last: `tid`'s callers hold `kobj`'s lock.)
fn processes() -> MutexGuard<'static, BTreeMap<u32, Masks>> {
    PROCESSES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Process `pid`'s mask, if it was given one.
fn given(pid: u32) -> Option<u64> {
    processes().get(&pid).map(|masks| masks.process)
}

/// Thread `id` of process `pid` was made: it has its process's mask.
pub fn thread_made(pid: u32, id: u32) {
    if let Some(masks) = processes().get(&pid) {
        threads::restrict(id, masks.kept(masks.process));
    }
}

pub fn thread_ended(id: u32) {
    threads::restrict(id, 0);
}

/// (Its mask is still told, to who has its handle: until its number is
/// another's, `inherited`.)
pub fn process_ended(pid: u32) {
    if let Some(masks) = processes().get_mut(&pid) {
        masks.threads.clear();
    }
}

/// Process `pid`, started by `parent`, has its parent's mask.
pub fn inherited(parent: u32, pid: u32) {
    let mut processes = processes();
    if let Some((process, system)) = processes.get(&parent).map(|masks| (masks.process, masks.system)) {
        processes.insert(pid, Masks { process, system, threads: BTreeMap::new() });
        drop(processes);
        for id in tid::threads_of(pid) {
            thread_made(pid, id);
        }
    } else {
        processes.remove(&pid);
    }
}

/// The processors of the system, as this process is told.
fn system(ctx: &ApiContext, wide: bool) -> u64 {
    crate::win32::processor_mask(crate::win32::processor_count(ctx, wide))
}

/// Process `pid`'s mask.
pub fn of_process(ctx: &ApiContext, pid: u32, wide: bool) -> u64 {
    given(pid).unwrap_or_else(|| system(ctx, wide))
}

/// The mask of thread `id` of process `pid`.
pub fn of_thread(ctx: &ApiContext, pid: u32, id: u32, wide: bool) -> u64 {
    let own = processes().get(&pid).and_then(|masks| masks.threads.get(&id).copied());
    own.unwrap_or_else(|| of_process(ctx, pid, wide))
}

/// Keep process `pid` to the processors of `mask`.
fn set_process(ctx: &ApiContext, pid: u32, mask: u64, wide: bool) -> Result<(), u32> {
    let system = system(ctx, wide);
    if mask == 0 || mask & !system != 0 || (mask != system && !threads::can_restrict()) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let masks = Masks { process: mask, system, threads: BTreeMap::new() };
    let kept = masks.kept(mask);
    // (The mask first: a thread made meanwhile has it either way.)
    processes().insert(pid, masks);
    for id in tid::threads_of(pid) {
        threads::restrict(id, kept);
    }
    threads::settle();
    Ok(())
}

/// Keep thread `id` of process `pid` to the processors of `mask`: the
/// mask it had.
fn set_thread(ctx: &ApiContext, pid: u32, id: u32, mask: u64, wide: bool) -> Result<u64, u32> {
    let process = of_process(ctx, pid, wide);
    let before = of_thread(ctx, pid, id, wide);
    let system = system(ctx, wide);
    let wanted = if wide { mask } else { mask & process };
    if wanted == 0 || wanted & !process != 0 || (wanted != system && !threads::can_restrict()) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let kept = {
        let mut processes = processes();
        let masks = processes.entry(pid).or_insert_with(|| Masks { process, system, threads: BTreeMap::new() });
        masks.threads.insert(id, wanted);
        masks.kept(wanted)
    };
    threads::restrict(id, kept);
    threads::settle();
    Ok(before)
}

/// The processor the caller runs on (GetCurrentProcessorNumber): one of
/// those it was told of.
pub fn current(ctx: &ApiContext, memory: &dyn GuestMemory) -> u32 {
    let wide = memory.ptr_size() == 8;
    let count = crate::win32::processor_count(ctx, wide);
    if count == 1 { 0 } else { threads::processor() as u32 % count }
}

/// The process a handle names (the pseudo handle: this one).
fn process_of(ctx: &ApiContext, handle: u32) -> Option<u32> {
    if handle == u32::MAX {
        return Some(ctx.shared.borrow().pid);
    }
    sync::process_id(ctx, handle)
}

fn ended(pid: u32) -> bool {
    crate::win32::kobj::with(|k| k.processes.get(&pid).is_some_and(|process| process.exit.is_some()))
}

/// The thread a handle names, and its process.
fn thread_of(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) -> Option<(u32, u32)> {
    Some((sync::thread_process_of(ctx, handle)?, sync::thread_id_of(ctx, memory, handle)?))
}

pub fn arg_count(name: &str) -> Option<usize> {
    match name {
        "GetProcessAffinityMask" => Some(3),
        "SetProcessAffinityMask" | "SetThreadAffinityMask" => Some(2),
        _ => None,
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let wide = memory.ptr_size() == 8;
    let handle = a[0] as u32;
    // (A DWORD_PTR.)
    let mask = if wide { a[1] } else { a[1] & 0xFFFF_FFFF };
    let answer = match name {
        "SetThreadAffinityMask" => match thread_of(ctx, memory, handle) {
            Some((pid, id)) => set_thread(ctx, pid, id, mask, wide),
            None => Err(ERROR_INVALID_HANDLE),
        },
        _ => match process_of(ctx, handle) {
            None => Err(ERROR_INVALID_HANDLE),
            Some(pid) if name == "GetProcessAffinityMask" => {
                let _ = memory.write_ptr_at(a[1], of_process(ctx, pid, wide));
                let _ = memory.write_ptr_at(a[2], system(ctx, wide));
                Ok(1)
            }
            Some(pid) if ended(pid) => Err(ERROR_ACCESS_DENIED),
            Some(pid) => set_process(ctx, pid, mask, wide).map(|()| 1),
        },
    };
    let value = answer.unwrap_or_else(|error| {
        ctx.shared.borrow_mut().last_error = error;
        0
    });
    Some(ApiOutcome::wide(value, count))
}

/// GetThreadGroupAffinity and SetThreadGroupAffinity (thread, new or 0,
/// where the one before goes or 0): GROUP_AFFINITY, the mask and the
/// group, the one there is (0).
pub fn group(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, new: u64, before: u64) -> u64 {
    let wide = memory.ptr_size() == 8;
    let answer = thread_of(ctx, memory, handle).ok_or(ERROR_INVALID_HANDLE).and_then(|(pid, id)| {
        if new == 0 {
            return Ok(of_thread(ctx, pid, id, wide));
        }
        let mask = memory.read_ptr_at(new).unwrap_or(0);
        if memory.read_u16_at(new + u64::from(memory.ptr_size())).unwrap_or(0) != 0 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        set_thread(ctx, pid, id, mask, wide)
    });
    match answer {
        Ok(mask) => {
            if before != 0 {
                let mut bytes = if wide { mask.to_le_bytes().to_vec() } else { (mask as u32).to_le_bytes().to_vec() };
                bytes.resize(bytes.len() + 8, 0);
                let _ = memory.write_bytes_at(before, &bytes);
            }
            1
        }
        Err(error) => {
            ctx.shared.borrow_mut().last_error = error;
            0
        }
    }
}

#[cfg(test)]
#[path = "affinity_tests.rs"]
mod tests;
