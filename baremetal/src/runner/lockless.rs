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
        self.space.read(va, &mut bytes).then_some(bytes)
    }

    fn write_present(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        // Every page writable first: nothing is written unless all is.
        let mut page = va & !(PAGE - 1);
        while page < va + bytes.len() as u64 {
            self.space.translate_writable(page)?;
            page += PAGE;
        }
        let mut done = 0;
        while done < bytes.len() {
            let at = va + done as u64;
            let pointer = self.space.translate_writable(at)?;
            let n = (bytes.len() - done).min(4096 - (at & 0xFFF) as usize);
            unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr().add(done), pointer, n) };
            done += n;
        }
        Some(())
    }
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
        thunk: u64,
        teb: u64,
        args: &[u64],
        stack_ret_sp: Option<u64>,
    ) -> Option<(u64, u64)> {
        let mut out_val = 0;
        let mut ret_addr = 0;
        let outcome = self.try_lockless_call(thunk, teb, args, stack_ret_sp, &mut out_val, &mut ret_addr);
        if crate::profile::on() {
            LOCKLESS[outcome as usize].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
        (outcome == Lockless::Answered).then_some((out_val, ret_addr))
    }

    fn try_lockless_call(
        &self,
        thunk: u64,
        teb: u64,
        args: &[u64],
        stack_ret_sp: Option<u64>,
        out_val: &mut u64,
        ret_addr: &mut u64,
    ) -> Lockless {
        if !self.x64 {
            return Lockless::NotHandled;
        }
        let index = thunk.wrapping_sub(THUNK_BASE as u64) / THUNK_STRIDE as u64;
        if self.entries.get(index as usize).is_none_or(|e| e.thunk_va as u64 != thunk) {
            return Lockless::NoEntry;
        }
        let code = self.lockless.get(index as usize).map_or(otw_vm::win32::lockless::NOT_HANDLED, |c| c.load(core::sync::atomic::Ordering::Acquire));
        let Some(name) = otw_vm::win32::lockless::name_of(code) else { return Lockless::NotHandled };
        // The thread's stack (its TEB's StackLimit..StackBase): the only
        // memory such a call reads or writes (no other thread frees it
        // while this one is in a call).
        let mut word = [0u8; 16];
        if teb == 0 || !self.space.read(teb + 8, &mut word) {
            return Lockless::NoTeb;
        }
        let base = u64::from_le_bytes(word[..8].try_into().unwrap());
        let limit = u64::from_le_bytes(word[8..].try_into().unwrap());
        let mut memory = StackMemory { space: &self.space, low: limit, high: base };
        // The thread's id (its ClientId: `init_teb64`), for `_errno`.
        let mut id = [0u8; 4];
        let thread = if self.space.read(teb + 0x48, &mut id) { u32::from_le_bytes(id) } else { 0 };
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
            otw_vm::win32::lockless::heap_call(name, args, &self.heap, thread, &mut memory)
        } else {
            otw_vm::win32::lockless::call(name, args, &mut memory)
        };
        let Some(value) = value else { return Lockless::Refused };
        *out_val = value;
        *ret_addr = return_address;
        Lockless::Answered
    }
}
