//! A DLL nothing holds any more is unloaded (#2599), as measured on
//! Windows Server 2025 and 2022, 32- and 64-bit
//! (`scripts/windows-oracle/unload2599.c`, `testdata/unload2599-windows.txt`):
//!
//! - It is told DLL_PROCESS_DETACH with a NULL lpReserved on the thread
//!   that freed it: its TLS callbacks, then DllMain, whose answer counts
//!   for nothing. Then each DLL it imports or forwards to, in the order of
//!   its imports, is unloaded in the same way if only it held it, memory
//!   and all; its own memory goes last. DLLs that import each other are
//!   told together, the last loaded first.
//! - While it is told, GetModuleHandle, GetModuleFileName and
//!   GetProcAddress still know it; the list of the process's modules does
//!   not. Loading it there fails (ERROR_NOT_ENOUGH_MEMORY), freeing it
//!   there is TRUE and does nothing. Afterwards they all answer
//!   ERROR_MOD_NOT_FOUND, FreeLibrary FALSE, and the next LoadLibrary maps
//!   the file as it is then.
//! - One whose DllMain refuses DLL_PROCESS_ATTACH is told the detach all
//!   the same, DllMain before the TLS callbacks.
//! - A window class it registered and a window of it stay.
//!
//! What is OTW's own goes with it: its TLS index, its function table, what
//! was noted of its pages, its loader entry.
//!
//! Its memory is given back unless something may still run there: a
//! thread with a return address into it on its stack (or whose stack
//! cannot be looked at now), one not started yet, a window, a timer or a
//! thread-pool callback with a procedure in it. A worker thread of a
//! plug-in that has just said it is done has a few instructions of the
//! plug-in left to run; Windows wins that race nearly always, a scheduler
//! of another kind would lose it. Such a DLL is unloaded in every other
//! way, and its memory follows with a later LoadLibrary or FreeLibrary
//! ([`settle`]).
//!
//! Once the DLLs are being told of the process's end, FreeLibrary is TRUE
//! and unloads nothing, and no memory of a DLL is given back (#2879,
//! `scripts/windows-oracle/detach2879.c`, `testdata/detach2879-windows.txt`).
//!
//! Never unloaded: what the process started with and what those need,
//! pinned DLLs, COMCTL32 from a file (OTW's own controls gave way to it)
//! and native DLL overrides (`native_dlls`), which stand in for OTW's own
//! DLLs, which stay as they are.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemoryAt;
use crate::win32::{kernel32, modrefs, ApiContext, GuestMemory};

const DLL_PROCESS_DETACH: u32 = 0;

/// The DLLs of a process that were unloaded.
#[derive(Clone, Debug, Default)]
pub struct Unloaded {
    /// Unloaded, their memory still there.
    waiting: Vec<u32>,
    /// Where the others were: base and size.
    were: Vec<(u32, u32)>,
}

/// Whether `handle` is a loaded module's (one being unloaded too).
pub(crate) fn is_module(ctx: &ApiContext, handle: u32) -> bool {
    handle != 0
        && (handle == ctx.image_base
            || kernel32::process_module_name(ctx, handle).is_some()
            || ctx.modules.borrow().iter().any(|m| m.image_base == handle && !(m.going && m.name.is_empty())))
}

/// Whether `address` is in a DLL that was unloaded, and in no module
/// since: a handle or an address the program kept.
pub fn was_unloaded(ctx: &ApiContext, address: u32) -> bool {
    let shared = ctx.shared.borrow();
    let modules = ctx.modules.borrow();
    if let Some(module) = modules.iter().find(|m| m.contains(address)) {
        return shared.unloaded.waiting.contains(&module.image_base);
    }
    shared.unloaded.were.iter().any(|&(base, size)| address >= base && address - base < size)
}

/// FreeLibrary of `handle`: false when it is no loaded module's.
/// `leaving`: the thread ends right after (FreeLibraryAndExitThread) and
/// does not return into the DLL.
pub fn free(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, leaving: bool) -> bool {
    settle(ctx, memory);
    if !is_module(ctx, handle) {
        return false;
    }
    // As the process ends nothing is unloaded any more: TRUE, and the DLL
    // stays as it is, to be told of the end in its turn if it was not yet
    // (#2879, `detach2879-windows.txt`). A destructor that frees a plug-in
    // there took the plug-in's memory away, and the DLLs it was loaded
    // for, before they were told.
    if crate::win32::dll_notices::shutting_down(ctx).is_some() {
        return true;
    }
    if modrefs::less(ctx, handle) {
        if ctx.modules.borrow().iter().any(|m| m.image_base == handle) {
            unload(ctx, memory, handle, leaving, false);
        }
        crate::win32::procs::refresh_modules(ctx, memory);
    }
    true
}

/// The DLL at `base` refused DLL_PROCESS_ATTACH: unloaded, unless another
/// DLL needs it.
pub fn refused(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) {
    if modrefs::refused(ctx, base) {
        unload(ctx, memory, base, false, true);
    }
}

/// Nothing holds the DLL at `base`: it and those that go with it are told
/// so, what only they needed is unloaded, then they are gone.
fn unload(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32, leaving: bool, refused: bool) {
    let group = modrefs::going(ctx, base, memory.current_thread());
    for module in ctx.modules.borrow_mut().iter_mut().filter(|m| group.contains(&m.image_base)) {
        module.going = true;
    }
    crate::win32::procs::refresh_modules(ctx, memory);
    for &module in &group {
        crate::win32::dll_notices::telling(ctx, memory, |memory| tell(ctx, memory, module, refused && module == base));
        // (The process, or this thread, was ended in there.)
        if memory.stopping() {
            return;
        }
    }
    for &module in &group {
        while let Some((needed, gone)) = modrefs::take_need(ctx, module) {
            if gone {
                unload(ctx, memory, needed, leaving, false);
                if memory.stopping() {
                    return;
                }
            }
        }
    }
    let running = Running::now(ctx, memory, leaving);
    for &module in &group {
        modrefs::gone(ctx, module);
        ctx.shared.borrow_mut().sync.quiet_modules.remove(&module);
        crate::win32::ntdll_more::forget_module(ctx, memory, module);
        if running.may_be_in(ctx, memory, module) {
            // What lies there still, and no more: found by no name, with
            // nothing to call.
            for m in ctx.modules.borrow_mut().iter_mut().filter(|m| m.image_base == module) {
                let (tls_index, size) = (m.tls_index, m.size);
                *m = crate::win32::LoadedModule { image_base: module, size, tls_index, going: true, ..Default::default() };
            }
            ctx.shared.borrow_mut().unloaded.waiting.push(module);
        } else {
            give_back(ctx, memory, module);
        }
    }
}

/// The TLS callbacks and DllMain of the DLL at `base` get
/// DLL_PROCESS_DETACH; DllMain first in a DLL that refused to be loaded.
fn tell(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32, main_first: bool) {
    let found = ctx.modules.borrow().iter().find(|m| m.image_base == base).map(|m| (m.entry, m.tls_callbacks.clone()));
    let Some((entry, callbacks)) = found else { return };
    let main = |memory: &mut dyn GuestMemory| {
        if entry != 0 && !memory.stopping() {
            memory.call_guest(entry, &[base, DLL_PROCESS_DETACH, 0]);
        }
    };
    if main_first {
        main(memory);
    }
    for callback in callbacks {
        if !memory.stopping() {
            memory.call_guest_wide(callback, &[u64::from(base), u64::from(DLL_PROCESS_DETACH), 0]);
        }
    }
    if !main_first {
        main(memory);
    }
}

/// The memory of the unloaded DLL at `base`, and what OTW kept of it.
fn give_back(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) {
    let module = {
        let mut modules = ctx.modules.borrow_mut();
        let Some(at) = modules.iter().position(|m| m.image_base == base) else { return };
        modules.remove(at)
    };
    if let Some(index) = module.tls_index {
        memory.remove_tls(index);
    }
    let end = base.saturating_add(module.size);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.seh.forget_module(base);
        shared.nt.delay_imports.remove(&base);
        shared.resource_sizes.retain(|&at, _| at < base || at >= end);
        shared.unloaded.were.retain(|&(at, _)| at != base);
        shared.unloaded.were.push((base, module.size));
    }
    crate::win32::vmem::images::note_unloaded(ctx, memory, base, module.size);
    memory.unmap(base, module.size);
}

/// What waited for a thread or a hook to be done with a DLL is done where
/// it can be: before each LoadLibrary and FreeLibrary.
pub fn settle(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    modrefs::hooks_gone(ctx, memory);
    let waiting = ctx.shared.borrow().unloaded.waiting.clone();
    // (Nor as the process ends: no memory of a DLL goes then, #2879.)
    if waiting.is_empty() || crate::win32::dll_notices::shutting_down(ctx).is_some() {
        return;
    }
    let running = Running::now(ctx, memory, false);
    for base in waiting {
        if !running.may_be_in(ctx, memory, base) {
            ctx.shared.borrow_mut().unloaded.waiting.retain(|&other| other != base);
            give_back(ctx, memory, base);
        }
    }
}

/// Where the process's threads and what OTW calls for it may run.
struct Running {
    /// The functions OTW is to call, and where the threads are.
    at: Vec<u64>,
    /// What lies on the threads' stacks: return addresses among it.
    stacks: Vec<u64>,
    /// A thread could not be looked at (it runs on a CPU of its own): it
    /// may be anywhere.
    unseen: bool,
}

impl Running {
    fn now(ctx: &ApiContext, memory: &mut dyn GuestMemory, leaving: bool) -> Self {
        let mut running = Self { at: crate::win32::workers::callbacks(ctx, memory), stacks: Vec::new(), unseen: false };
        let (pid, mut threads) = {
            let shared = ctx.shared.borrow();
            let gui = &shared.gui;
            running.at.extend(gui.windows.iter().filter_map(|w| gui.wndproc_for(w.hwnd)).map(u64::from));
            running.at.extend(gui.timers.iter().map(|timer| u64::from(timer.proc_va)));
            running.at.extend(shared.sync.starts.values().map(|&(start, _)| u64::from(start)));
            (shared.pid, shared.sync.tebs.iter().map(|(&id, &teb)| (id, u64::from(teb))).collect::<std::collections::BTreeMap<u32, u64>>())
        };
        for id in crate::win32::tid::threads_of(pid) {
            if let Some(teb) = memory.thread_teb(id) {
                threads.insert(id, teb);
            }
        }
        let current = memory.current_thread();
        threads.remove(&current);
        if !leaving {
            let sp = memory.registers().map(|registers| u64::from(registers.esp));
            let teb = u64::from(memory.current_tib());
            if let Some(sp) = sp.filter(|_| teb != 0) {
                running.look_at(memory, teb, sp);
            }
        }
        for (id, teb) in threads {
            if running.unseen {
                break;
            }
            let Some(registers) = memory.thread_registers(id) else {
                running.unseen = true;
                break;
            };
            let (pc, sp) = if memory.is_arm64() {
                running.at.push(registers.arm64_x[30]);
                (registers.arm64_pc, registers.arm64_sp)
            } else {
                (registers.rip, registers.gpr[4])
            };
            running.at.push(pc);
            running.look_at(memory, teb, sp);
        }
        running
    }

    /// The stack of the thread with TEB `teb`, from its stack pointer up.
    fn look_at(&mut self, memory: &mut dyn GuestMemory, teb: u64, sp: u64) {
        let width = u64::from(memory.ptr_size());
        // NT_TIB's StackBase and StackLimit.
        let base = memory.read_ptr_at(teb + width).unwrap_or(0);
        let limit = memory.read_ptr_at(teb + 2 * width).unwrap_or(0);
        // (No stack: a thread that ends, or has not begun.)
        if base == 0 {
            return;
        }
        let from = sp & !(width - 1);
        // (On a stack of the program's own making, a fiber's.)
        if from < limit || from > base {
            self.unseen = true;
            return;
        }
        match memory.read_bytes_at(from, (base - from) as usize) {
            Some(bytes) => self.stacks.extend(bytes.chunks_exact(width as usize).map(|value| {
                let mut whole = [0u8; 8];
                whole[..value.len()].copy_from_slice(value);
                u64::from_le_bytes(whole)
            })),
            None => self.unseen = true,
        }
    }

    /// Whether any of it is in the module at `base`: a function OTW calls,
    /// a thread, or a return address on a stack. (Another address of the
    /// module on a stack, its handle or a function the program looked up,
    /// is a variable of a program that has done with it.)
    fn may_be_in(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) -> bool {
        let Some(size) = ctx.modules.borrow().iter().find(|m| m.image_base == base).map(|m| m.size) else { return false };
        let inside = |&&at: &&u64| at >= u64::from(base) && at < u64::from(base) + u64::from(size);
        self.unseen || self.at.iter().any(|at| inside(&at)) || self.stacks.iter().filter(inside).any(|&at| follows_call(memory, at))
    }
}

/// Whether the instruction before `at` is a call.
fn follows_call(memory: &mut dyn GuestMemory, at: u64) -> bool {
    if memory.is_arm64() {
        let Some(before) = at.checked_sub(4).filter(|at| at % 4 == 0).and_then(|at| memory.read_u32_at(at)) else { return false };
        // BL, or BLR.
        return before >> 26 == 0b10_0101 || before & 0xFFFF_FC1F == 0xD63F_0000;
    }
    let Some(before) = at.checked_sub(7).and_then(|at| memory.read_bytes_at(at, 7)) else { return false };
    // CALL rel32, or CALL r/m (FF /2) with each length of its operand.
    before[2] == 0xE8 || [2, 3, 4, 6, 7].iter().any(|&length| before[7 - length] == 0xFF && before[8 - length] >> 3 & 7 == 2)
}

#[cfg(test)]
#[path = "unload_tests.rs"]
mod tests;
