//! `GuestMemory` over the running program (`NativeMemory`): what the subsystem sees of it during a system call.

use super::*;

impl NativeMemory<'_> {
    fn regs(&self) -> &UserRegs {
        unsafe { &*self.regs }
    }

    /// The program's code called back from this system call: what it
    /// returned, and its floating-point result.
    fn call_back(&mut self, function: u64, args: &[u64], vectors: &[(usize, u64)], ebp: Option<u64>, ecx: Option<u64>) -> Option<(u64, u64)> {
        let (value, left) = self.runner.call_vector(self.regs(), function, args, vectors, ebp, ecx)?;
        // SAFETY: the registers of this system call, which outlive it;
        // the callback, which had its own, is over.
        Arch::callback_left(unsafe { &mut *self.regs }, &left);
        Some((value, Arch::float_result(&left, self.runner.x64)))
    }

    /// Unmap [va, va + size): no longer the program's.
    fn unmap_range(&mut self, va: u64, size: u64) -> bool {
        let (start, end) = (va & !(PAGE - 1), (va + size + PAGE - 1) & !(PAGE - 1));
        {
            let mut unmapped = self.runner.unmapped.borrow_mut();
            if unmapped.len() >= 256 {
                unmapped.pop_front();
            }
            unmapped.push_back((start, end));
        }
        let mut reserved = self.runner.reserved.borrow_mut();
        let mut kept = Vec::new();
        for &(s, e) in reserved.iter() {
            if e <= start || s >= end {
                kept.push((s, e));
                continue;
            }
            if s < start {
                kept.push((s, start));
            }
            if e > end {
                kept.push((end, e));
            }
        }
        *reserved = kept;
        drop(reserved);
        // (What was committed there is charged no longer, #2341.)
        self.runner.uncharge(start, end - start);
        self.runner.space.unmap(start, end - start);
        self.runner.shared_pages.borrow_mut().retain(|&va, (pages, _)| va + pages.len() as u64 <= start || va >= end);
        true
    }
}

impl GuestMemory for NativeMemory<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.runner.read(va as u64, len)
    }

    fn protection_changed(&mut self, va: u64, size: u64) {
        self.runner.space.forbid_execute(va, size);
    }

    fn set_page_access(&mut self, va: u64, size: u64, access: memory::PageAccess) -> bool {
        // (Pages filled from their file when touched get it when mapped.)
        self.runner.note_lazy_access(va, size, access);
        self.runner.note_committed_access(va, size, access);
        self.runner.space.set_access(va, size, access)
    }

    fn keeps_data_from_running(&mut self) -> Option<bool> {
        Some(self.runner.space.keeps_data_from_running())
    }

    fn set_keep_data_from_running(&mut self, on: bool) -> bool {
        self.runner.space.set_keep_data_from_running(on)
    }

    fn flush_instruction_cache(&mut self, va: u64, size: u64) {
        self.runner.space.flush_instruction_cache(va, size);
    }

    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.runner.write(va as u64, bytes).then_some(())
    }

    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }

    // Read in place (the trait's own read a list on the heap, #394).
    fn read_u32(&mut self, va: u32) -> Option<u32> {
        self.runner.read_u32(va as u64)
    }

    fn read_u64(&mut self, va: u32) -> Option<u64> {
        self.runner.read_u64(va as u64)
    }

    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.runner.read(va, len)
    }

    fn read_bytes_unlocked(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        // The page tables only, as the lockless calls read a stack
        // (`try_lockless_call`): a page not there yet (`touch` brings it
        // in, with the runner's state) is read again with the lock. A
        // page another thread frees meanwhile is not read from a freed
        // frame: a step a page (`lockless::read_unlocked`, #2339).
        if !memory::range_usable(va as u64, len, 1 << 32, |page| self.runner.space.is_mapped(page)) {
            return None;
        }
        let mut bytes = vec![0u8; len];
        lockless::read_unlocked(&self.runner.space, va as u64, &mut bytes).then_some(bytes)
    }

    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.runner.write(va, bytes).then_some(())
    }

    fn compare_exchange_u32(&mut self, va: u32, current: u32, new: u32) -> Option<Result<u32, u32>> {
        self.compare_exchange_u32_at(va as u64, current, new)
    }

    /// At a full 64-bit address too (#1982): a 64-bit program's lock above
    /// 4 GiB, one atomic on the page behind it.
    fn compare_exchange_u32_at(&mut self, va: u64, current: u32, new: u32) -> Option<Result<u32, u32>> {
        if va & 3 != 0 || !self.runner.touch(va, 4) {
            return None;
        }
        let pointer = self.runner.space.translate_for_write(va)? as *mut u32;
        // The program's other threads change it on other CPUs.
        let atomic = unsafe { core::sync::atomic::AtomicU32::from_ptr(pointer) };
        Some(atomic.compare_exchange(current, new, core::sync::atomic::Ordering::SeqCst, core::sync::atomic::Ordering::SeqCst))
    }

    fn ptr_size(&self) -> u32 {
        if self.runner.x64 {
            8
        } else {
            4
        }
    }

    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        // Only where nothing is yet, as on the test runner: VirtualAlloc
        // at an address the program chose must not land on an image or
        // another reservation (the .NET runtime probes near its DLL).
        let start = va as u64 & !(PAGE - 1);
        let end = (va as u64 + size as u64 + PAGE - 1) & !(PAGE - 1);
        let limit = memory::user_end(self.runner.x64, self.runner.large_address_aware);
        let taken = self.runner.reserved.borrow().iter().any(|&(s, e)| start < e && end > s);
        if start == 0 || end > limit || taken {
            return false;
        }
        self.runner.reserve(start, end - start);
        true
    }

    fn unmap(&mut self, va: u32, size: u32) -> bool {
        self.unmap_range(va as u64, size as u64)
    }

    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let Some(start) = self.runner.find_free(preferred as u64, size as u64) else {
            log!("[mem] no room for {size:#x} bytes (asked {preferred:#x})");
            return None;
        };
        self.runner.reserve(start, size as u64);
        Some(start as u32)
    }


    fn map_shared(&mut self, va: u64, size: u64, alias: Option<u32>) -> bool {
        // The program's own memory (a commit above 4 GiB, seen below it
        // too): no page of it is made until touched (#2284).
        let size = (size + PAGE - 1) & !(PAGE - 1);
        self.runner.commit(va, size, alias.map(u64::from))
    }

    fn discard_at(&mut self, va: u64, len: usize) -> bool {
        self.runner.discard(va, len as u64)
    }

    fn page_made(&mut self, va: u64) -> Option<bool> {
        Some(self.runner.page_made(va))
    }

    fn decommit_at(&mut self, va: u64, len: usize) -> bool {
        self.runner.decommit(va, len as u64)
    }

    fn commit_at(&mut self, va: u64, len: u64) -> bool {
        self.runner.commit_again(va, len)
    }

    fn unmap_shared(&mut self, va: u64) -> bool {
        if let Some(gone) = self.runner.release_committed(va) {
            // Unmapped on every CPU, then its frames go back.
            self.unmap_range(va, gone.size);
            if let Some(low) = gone.alias {
                self.unmap_range(low, gone.size);
            }
            self.runner.give_back(gone.frames);
            return true;
        }
        let Some((size, alias, _section)) = self.runner.shared.borrow_mut().remove(&va) else { return false };
        self.unmap_range(va, size);
        if let Some(low) = alias {
            self.unmap_range(low, size);
        }
        true
    }

    fn map_section(&mut self, section: alloc::sync::Arc<memory::SharedMemory>, offset: usize, size: u32, preferred: u32) -> Option<u32> {
        let size = (size as u64 + PAGE - 1) & !(PAGE - 1);
        if offset as u64 + size > section.len() as u64 {
            return None;
        }
        let runner = self.runner;
        let va = runner.find_free(if preferred != 0 { preferred as u64 } else { memory::SEPARATE_BASE as u64 }, size)?;
        let physical = crate::paging::to_physical(section.pointer(offset) as u64);
        if !runner.space.map_frames(va, physical, size) {
            return None;
        }
        runner.reserve(va, size);
        runner.shared.borrow_mut().insert(va, (size, None, section));
        Some(va as u32)
    }

    fn unmap_section(&mut self, va: u32) -> bool {
        let Some((size, _, _section)) = self.runner.shared.borrow_mut().remove(&(va as u64)) else { return false };
        self.unmap_range(va as u64, size);
        true
    }

    fn can_share_pages(&self) -> bool {
        true
    }

    fn map_shared_pages(&mut self, va: u32, pages: &alloc::sync::Arc<memory::SharedPages>) -> bool {
        let va = va as u64;
        let runner = self.runner;
        let size = pages.len() as u64;
        // Only into what the caller reserved.
        if va & (PAGE - 1) != 0 || !runner.reserved.borrow().iter().any(|&(s, e)| va >= s && va + size <= e) {
            return false;
        }
        let count = pages.len() / PAGE as usize;
        if pages.is_lazy() {
            // Filled from their file as they are touched (#1952): none
            // mapped now (`Runner::fault_in`).
            runner.space.unmap(va, size);
        } else {
            let Some(frames) = (0..count).map(|i| pages.filled(i).map(|page| crate::paging::to_physical(page as u64))).collect::<Option<Vec<u64>>>() else {
                return false;
            };
            if !runner.space.map_copy_on_write(va, &frames) {
                return false;
            }
        }
        runner.shared_pages.borrow_mut().insert(va, (pages.clone(), otw_vm::kernel::lazy_pages::PageRights::new(count)));
        true
    }

    fn mapped(&mut self) -> Vec<(u64, u64)> {
        // (first, last) addresses, inclusive.
        self.runner.reserved.borrow().iter().map(|&(s, e)| (s, e - 1)).collect()
    }

    fn add_tls(&mut self, template: &[u8]) -> Option<u32> {
        self.runner.add_tls(template)
    }

    fn remove_tls(&mut self, index: u32) {
        self.runner.tls.borrow_mut().remove(index);
    }

    fn is_arm64(&self) -> bool {
        self.runner.arm64()
    }

    fn xmm(&mut self, index: usize) -> u64 {
        Arch::xmm(self.regs(), index)
    }

    fn set_xmm0(&mut self, bits: u64) {
        let regs = unsafe { &mut *self.regs };
        Arch::set_xmm0(regs, bits);
    }

    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let args: Vec<u64> = args.iter().map(|&a| a as u64).collect();
        self.call_back(func as u64, &args, &[], None, None).map(|(v, _)| v as u32)
    }

    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_back(func as u64, args, &[], None, None).map(|(v, _)| v)
    }

    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.call_back(func, args, &[], None, None).map(|(v, _)| v)
    }

    fn call_guest_float(&mut self, func: u64, args: &[u64], floats: &[bool]) -> Option<(u64, u64)> {
        let (args, vectors) = Arch::float_args(self.runner, args, floats);
        self.call_back(func, &args, &vectors, None, None)
    }

    fn call_guest_ex(&mut self, func: u32, args: &[u32], ebp: Option<u32>, ecx: Option<u32>) -> Option<u32> {
        let args: Vec<u64> = args.iter().map(|&a| a as u64).collect();
        self.call_back(func as u64, &args, &[], ebp.map(u64::from), ecx.map(u64::from)).map(|(v, _)| v as u32)
    }

    fn create_thread(&mut self, entry: u32, param: u32, stack_size: u32) -> Option<u32> {
        self.runner.create_thread(entry as u64, param as u64, stack_size as u64)
    }

    fn current_thread(&self) -> u32 {
        self.runner.current_thread()
    }

    fn current_tib(&self) -> u32 {
        self.runner.current_tib() as u32
    }

    fn is_worker(&self) -> bool {
        self.runner.is_worker()
    }

    fn others_running(&self) -> bool {
        !self.runner.workers.borrow().is_empty()
    }

    fn waiting_threads(&self) -> Vec<u32> {
        self.runner.waiting.borrow().iter().map(|t| t.id).collect()
    }

    fn threads_beneath(&self) -> Vec<u32> {
        // (A thread on a CPU of its own has nothing beneath it: the
        // nesting is the first CPU's.)
        if self.runner.is_worker() {
            return Vec::new();
        }
        let running = self.runner.running.borrow();
        running.split_last().map(|(_, beneath)| beneath.iter().map(|&(id, _)| id).collect()).unwrap_or_default()
    }

    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        self.runner.run_thread(id)
    }

    fn suspend_thread(&mut self) -> bool {
        let runner = self.runner;
        if runner.running.borrow().len() < 2 || !runner.levels.borrow().is_empty() || runner.resume.borrow().is_some() {
            return false;
        }
        runner.signal.set(Some(Signal::Suspend));
        true
    }

    fn end_thread(&mut self, code: u32) -> bool {
        let runner = self.runner;
        if (runner.running.borrow().len() < 2 && !runner.is_worker()) || !runner.levels.borrow().is_empty() {
            return false;
        }
        runner.signal.set(Some(Signal::Exit(code)));
        true
    }

    fn end_process(&mut self, code: u32) -> bool {
        // Ended by another process: with the code that one gave, whatever
        // this one ends with now. Noted here, as `execute` would once the
        // call returns: a call that waits in a loop of its own gives way
        // (`stopping`, #2745).
        if self.runner.terminated() {
            let given = kobj::exit_code(self.runner.pid).unwrap_or(code);
            self.runner.end(Ended::Terminated(given));
            return false;
        }
        self.runner.end(Ended::Exited(code));
        true
    }

    fn registers(&mut self) -> Option<Registers> {
        Some(Arch::to_registers(self.regs()))
    }

    fn thread_registers(&mut self, id: u32) -> Option<FullRegisters> {
        self.runner.thread_registers(id)
    }

    fn thread_teb(&self, id: u32) -> Option<u64> {
        self.runner.thread_teb(id)
    }

    fn kick_thread(&mut self, _id: u32) {
        // A thread in its own code on another CPU comes back to the
        // kernel (`ending`) and stops there (#642).
        self.runner.kick_workers();
    }

    fn request_resume(&mut self, resume: Resume) {
        *self.runner.resume.borrow_mut() = Some(resume);
    }

    fn request_resume_full(&mut self, registers: FullRegisters) {
        *self.runner.resume.borrow_mut() = Some(Arch::resume_from_full(self.regs(), &registers));
        *self.runner.resume_full.borrow_mut() = Some(Box::new(registers));
    }

    fn set_full_registers(&mut self, registers: &FullRegisters) {
        let teb = self.runner.current_tib();
        let regs = unsafe { &mut *self.regs };
        Arch::from_full_registers(regs, registers, teb, false);
    }

    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(Arch::to_full_registers(self.regs()))
    }

    fn callback_levels(&self) -> Vec<u64> {
        self.runner.levels.borrow().clone()
    }

    fn resume_pending(&self) -> bool {
        self.runner.resume.borrow().is_some()
    }

    fn exception_dispatcher(&self) -> Option<u32> {
        (self.runner.dispatcher != 0).then_some(self.runner.dispatcher as u32)
    }

    fn stopping(&self) -> bool {
        // (TerminateThread on the thread: its call goes no further, #582.)
        self.runner.has_ended() || self.runner.terminated_here().is_some()
    }

    fn terminate_thread(&mut self, id: u32) -> bool {
        let runner = self.runner;
        let waiting = {
            let mut waiting = runner.waiting.borrow_mut();
            waiting.iter().position(|t| t.id == id).map(|index| waiting.remove(index))
        };
        if waiting.is_some() {
            // Off the CPU: its registers go, and its stack and thread
            // block.
            runner.release_thread(id);
            return true;
        }
        // On a CPU of its own, maybe in its own code: taken back to the
        // kernel to look (`ending`).
        runner.kick_workers();
        false
    }

    /// The desktop is there: programs show windows and wait for input.
    fn has_host(&self) -> bool {
        true
    }

    fn pump(&mut self, block: bool) {
        crate::desktop::pump(block);
    }

    /// The desktop runs on its own and wakes a program's message waits
    /// when it gives it input (`kobj::wake(pid, KEY_MESSAGES)`): a wait need not
    /// look again every millisecond, taking the lock back each time.
    fn parks_for_messages(&self) -> bool {
        true
    }
}
