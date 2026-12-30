//! Calls answered without the process's lock: their outcomes and the caller's own stack as their memory.

use super::*;

/// How a call that may go without the process's lock went (OTW_PROFILE).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lockless {
    /// Not one such call: the usual way.
    NotHandled,
    /// Its thunk is not where its index says.
    NoEntry,
    /// The thread's TEB could not be read.
    NoTeb,
    /// The return address is not on the thread's stack (as its TEB says).
    OffStack,
    /// The call itself could not (memory off the stack, a bad date, a
    /// thread to wake).
    Refused,
    Answered,
}

/// A thread's own stack, [low, high), as a call made without the process's
/// lock may use it (`Runner::lockless_call`): pages mapped (and, to write,
/// writable) already; nothing else.
struct StackMemory<'a> {
    space: &'a AddressSpace,
    low: u64,
    high: u64,
}

impl StackMemory<'_> {
    fn within(&self, va: u64, len: usize) -> bool {
        va >= self.low && va.checked_add(len as u64).is_some_and(|end| end <= self.high)
    }
}

impl otw_vm::win32::lockless::Memory for StackMemory<'_> {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        if !self.within(va, len) {
            return None;
        }
        self.read_present(va, len)
    }

    fn write(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        if !self.within(va, bytes.len()) {
            return None;
        }
        self.write_present(va, bytes)
    }

    fn read_present(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        // The page tables only (a page not brought in yet, which `touch`
        // would bring in with the runner's state, is not read), and only
        // once they are all there (#336).
        if !memory::range_usable(va, len, crate::protection::USER_END, |page| self.space.is_mapped(page)) {
            return None;
        }
        let mut bytes = vec![0u8; len];
        read_unlocked(self.space, va, &mut bytes).then_some(bytes)
    }

    fn write_present(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        // Every page writable first: nothing is written unless all is
        // (but for a page another thread takes away meanwhile).
        let mut page = va & !(PAGE - 1);
        while page < va + bytes.len() as u64 {
            self.space.translate_writable(page)?;
            page += PAGE;
        }
        write_unlocked(self.space, va, bytes).then_some(())
    }
}

/// This CPU for a reader's step (`otw_kernel::frame_readers`):
/// interrupts off for it, so the step is not stopped or switched away
/// from with its slot held.
struct ThisCpu;

impl otw_vm::kernel::frame_readers::Cpu for ThisCpu {
    fn pin(&self) -> (usize, bool) {
        let interrupts = crate::arch::interrupts_enabled();
        crate::arch::disable_interrupts();
        (crate::apic::cpu_index(), interrupts)
    }

    fn unpin(&self, interrupts_were_on: bool) {
        if interrupts_were_on {
            crate::arch::enable_interrupts();
        }
    }
}

/// Copy out of a process's memory WITHOUT its lock, pages that are
/// mapped only: another thread of the process may unmap and free them
/// on another CPU meanwhile, so each page is looked up and copied in a
/// reader's step, which an unmap waits for before it frees a frame
/// (#2339; the rule: `otw_kernel::frame_readers`). `AddressSpace::read`
/// is for callers that hold the lock.
pub(super) fn read_unlocked(space: &AddressSpace, va: u64, buffer: &mut [u8]) -> bool {
    // SAFETY: `translate` gives the direct map's address of the page's
    // frame, and a frame is freed only after `Frames::retire`
    // (`AddressSpace::changed`).
    unsafe { space.frames().read(&ThisCpu, va, buffer, |at| space.translate(at).map(|pointer| pointer as *const u8)) }
}

/// Copy into a process's memory without its lock, as `read_unlocked`:
/// only pages mapped and writable already (no page made or copied).
fn write_unlocked(space: &AddressSpace, va: u64, bytes: &[u8]) -> bool {
    // SAFETY: as `read_unlocked`.
    unsafe { space.frames().write(&ThisCpu, va, bytes, |at| space.translate_writable(at)) }
}

impl Runner {
    /// A 64-bit program's call that needs nothing of the process
    /// (`win32::lockless`: a clock, random bytes), answered without the
    /// process's lock: returns `(value, return_address)` if handled. Only
    /// what never changes while the program runs (its imports, whether it
    /// is 64-bit) and the thread's own stack are touched: no RefCell of
    /// the process, no page made or copied.
    pub(crate) fn lockless_call(
        &self,
        // The thunk's system call instruction.
        at: u64,
        teb: u64,
        args: &[u64],
        stack_ret_sp: Option<u64>,
    ) -> Option<(u64, u64)> {
        let mut out_val = 0;
        let mut ret_addr = 0;
        let outcome = self.try_lockless_call(at, teb, args, stack_ret_sp, &mut out_val, &mut ret_addr);
        if crate::profile::on() {
            LOCKLESS[outcome as usize].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
        (outcome == Lockless::Answered).then_some((out_val, ret_addr))
    }

    fn try_lockless_call(
        &self,
        at: u64,
        teb: u64,
        args: &[u64],
        stack_ret_sp: Option<u64>,
        out_val: &mut u64,
        ret_addr: &mut u64,
    ) -> Lockless {
        if !self.x64 {
            return Lockless::NotHandled;
        }
        let Some(index) = self.import_called_at(at) else { return Lockless::NoEntry };
        let code = self.lockless.get(index).map_or(otw_vm::win32::lockless::NOT_HANDLED, |c| c.load(core::sync::atomic::Ordering::Acquire));
        let Some(name) = otw_vm::win32::lockless::name_of(code) else { return Lockless::NotHandled };
        // The thread's stack (its TEB's StackLimit..StackBase): the only
        // memory such a call reads or writes (no other thread frees it
        // while this one is in a call).
        // Read in one step with the thread's id (its ClientId at 0x48:
        // `init_teb64`), for `_errno`.
        let mut block = [0u8; 0x44];
        if teb == 0 || !read_unlocked(&self.space, teb + 8, &mut block) {
            return Lockless::NoTeb;
        }
        let base = u64::from_le_bytes(block[..8].try_into().unwrap());
        let limit = u64::from_le_bytes(block[8..16].try_into().unwrap());
        let mut memory = StackMemory { space: &self.space, low: limit, high: base };
        let thread = u32::from_le_bytes(block[0x40..].try_into().unwrap());
        let return_address = match stack_ret_sp {
            Some(esp) => {
                let Some(addr) = otw_vm::win32::lockless::Memory::read(&mut memory, esp, 8)
                    .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                else {
                    return Lockless::OffStack;
                };
                addr
            }
            None => 0,
        };
        // A call taking more than the registers hold (MultiByteToWideChar's
        // six): on x64 the rest are on the stack above the return address
        // and the four slots of home space.
        let mut all = [0u64; 8];
        let wanted = otw_vm::win32::lockless::arg_count(name);
        let args = if wanted <= args.len() {
            args
        } else {
            let Some(sp) = stack_ret_sp else { return Lockless::NotHandled };
            let Some(bytes) = otw_vm::win32::lockless::Memory::read(&mut memory, sp + 0x28, (wanted - 4) * 8) else {
                return Lockless::OffStack;
            };
            all[..4].copy_from_slice(&args[..4]);
            for (slot, word) in all[4..wanted].iter_mut().zip(bytes.chunks_exact(8)) {
                *slot = u64::from_le_bytes(word.try_into().unwrap());
            }
            &all[..wanted]
        };
        let value = if name.starts_with("WakeByAddress") {
            // (Threads that come off the CPU to wait, without tasks of
            // their own, are not all counted as waiting: the usual way.)
            if !self.parallel {
                return Lockless::NotHandled;
            }
            let value = otw_vm::win32::lockless::wake_by_address(name, args, &self.address_waiters);
            if crate::profile::on() {
                LOCKLESS_WAKES[usize::from(value.is_none())].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            }
            value
        } else if name.starts_with("OutputDebugString") {
            otw_vm::win32::lockless::debug_string(name, args, &self.vectored_handlers, &mut memory)
        } else if otw_vm::win32::lockless::heap_function(name) {
            // (An x86 program's small blocks are the pool's, #3028.)
            let pool_teb = u32::try_from(teb).ok().filter(|_| !self.arm64());
            otw_vm::win32::lockless::heap_call_of(name, args, &self.heap, thread, pool_teb, &mut memory)
        } else {
            otw_vm::win32::lockless::call(name, args, &mut memory)
        };
        let Some(value) = value else { return Lockless::Refused };
        *out_val = value;
        *ret_addr = return_address;
        Lockless::Answered
    }
}
