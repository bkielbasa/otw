//! A program's threads: their TLS, thread blocks and registers, and creating and running them.

use super::*;

impl Runner {
    /// Give a thread its copies of the TLS templates; the range they are
    /// in (as reserved).
    pub(super) fn install_tls(&self, teb: u64) -> Option<(u64, u64)> {
        let templates = self.tls.borrow();
        let tls = templates.list();
        if tls.is_empty() {
            return None;
        }
        let width = if self.x64 { 8 } else { 4 };
        let array = (tls.len() as u64 * width + 15) & !15;
        let total = array + tls.iter().map(|t| (t.len() as u64 + 15) & !15).sum::<u64>();
        let block = self.find_free(0x1000_0000, total.max(1))?;
        self.reserve(block, total.max(1));
        let mut cursor = block + array;
        for (index, template) in tls.iter().enumerate() {
            self.write(cursor, template);
            self.write(block + index as u64 * width, &cursor.to_le_bytes()[..width as usize]);
            cursor += (template.len() as u64 + 15) & !15;
        }
        let slot = if self.x64 { teb + 0x58 } else { teb + 0x2C };
        self.write(slot, &block.to_le_bytes()[..width as usize]);
        Some((block, (block + total.max(1) + PAGE - 1) & !(PAGE - 1)))
    }

    /// A thread ended: its stack, thread block and TLS block go back (no
    /// longer reserved, their pages unmapped). They stayed, a megabyte of
    /// address space and the pages it touched for each thread VLC made
    /// (several a second while it plays), and each CreateThread looked
    /// through more of them for a free range (#220).
    pub(super) fn release_thread(&self, id: u32) {
        let Some(ranges) = self.thread_ranges.borrow_mut().remove(&id) else { return };
        for (start, end) in ranges {
            {
                let mut reserved = self.reserved.borrow_mut();
                let Some(at) = reserved.iter().position(|&r| r == (start, end)) else { continue };
                reserved.swap_remove(at);
            }
            self.data.borrow_mut().retain(|&r| r != (start, end));
            self.space.unmap(start, end - start);
        }
    }

    /// A module loaded later has TLS: every thread gets a longer array with
    /// a block for it, or its data in the block of an index given back
    /// (`tls_templates`). Returns its index.
    pub(super) fn add_tls(&self, template: &[u8]) -> Option<u32> {
        use otw_vm::kernel::tls_templates::Added;
        let added = self.tls.borrow_mut().add(template);
        let width = if self.x64 { 8 } else { 4 };
        let tibs = crate::tls_threads::thread_blocks(
            self.running.borrow().iter().map(|&(_, tib)| tib),
            self.waiting.borrow().iter().map(|t| t.tib),
            self.workers.borrow().values().map(|&(_, tib)| tib),
        );
        let pointer = |at: u64| {
            self.read(at, width as usize).map(|b| {
                let mut v = [0u8; 8];
                v[..width as usize].copy_from_slice(&b);
                u64::from_le_bytes(v)
            })
        };
        let index = match added {
            Added::New(index) => u64::from(index),
            Added::Again(index, bytes) => {
                for tib in tibs {
                    let array = pointer(if self.x64 { tib + 0x58 } else { tib + 0x2C })?;
                    let block = if array == 0 { 0 } else { pointer(array + u64::from(index) * width)? };
                    if block != 0 {
                        self.write(block, &bytes);
                    }
                }
                return Some(index);
            }
        };
        for tib in tibs {
            let slot = if self.x64 { tib + 0x58 } else { tib + 0x2C };
            let old = pointer(slot)?;
            let size = (index + 1) * width;
            let total = size + 16 + template.len() as u64;
            let array = self.find_free(0x1000_0000, total)?;
            self.reserve(array, total);
            if old != 0 && index > 0 {
                let previous = self.read(old, (index * width) as usize)?;
                self.write(array, &previous);
            }
            let block = (array + size + 15) & !15;
            self.write(block, template);
            self.write(array + index * width, &block.to_le_bytes()[..width as usize]);
            self.write(slot, &array.to_le_bytes()[..width as usize]);
        }
        Some(index as u32)
    }

    pub(super) fn init_teb64(&self, teb: u64, top: u64, bottom: u64, thread: u32) {
        let peb = TIB_BASE as u64 + 0x2000;
        let pid = self.syscalls.process_id() as u64;
        let deallocation = u64::from(layout::TEB64_DEALLOCATION_STACK);
        for (offset, value) in [(0x00u64, u64::MAX), (0x08, top), (0x10, bottom), (deallocation, bottom), (0x30, teb), (0x40, pid), (0x48, thread as u64), (0x60, peb)] {
            self.write(teb + offset, &value.to_le_bytes());
        }
    }

    /// The running task runs this program's code with thread block `tib`.
    pub(super) fn set_thread_block(&self, tib: u64) {
        crate::sched::current().shared_clock = &self.shared_clock as *const _ as usize;
        Arch::set_thread_block(self.space.root, self.x64, tib);
    }

    /// The running thread (a worker's own, or the innermost of the first
    /// CPU's nesting).
    pub(super) fn current_thread(&self) -> u32 {
        if let Some(&(id, _)) = self.workers.borrow().get(&crate::sched::current_id()) {
            return id;
        }
        self.running.borrow().last().map(|&(id, _)| id).unwrap_or(self.first_thread.get())
    }

    /// Thread `id`'s registers off the CPU (#508): waiting to be run again
    /// (in a call, made again then, or not started yet), or in a call on
    /// a CPU of its own or under the running thread. In a call: where it
    /// returns.
    pub(super) fn thread_registers(&self, id: u32) -> Option<FullRegisters> {
        if id == self.current_thread() {
            return None;
        }
        let (mut full, in_call) = if let Some(thread) = self.waiting.borrow().iter().find(|t| t.id == id) {
            let pc = Arch::to_full_registers(&thread.regs);
            let at = if self.arm64() { pc.arm64_pc } else { pc.rip };
            (pc, self.import_called_at(at).is_some())
        } else {
            // On a CPU of its own, stopped by SuspendThread in its own
            // code (#642): the registers it stopped with.
            let Some(&(_, regs)) = self.in_call.borrow().iter().rev().find(|&&(t, _)| t == id) else {
                return otw_vm::kernel::suspend::parked(id).map(|parked| parked.registers);
            };
            // SAFETY: the thread is in its call, which it cannot leave
            // without the lock this thread holds: its registers stay.
            (Arch::to_full_registers(unsafe { &*regs }), true)
        };
        if in_call {
            let x64 = self.x64;
            otw_vm::kernel::memory::at_call_return(&mut full, x64, self.arm64(), &mut |at| {
                if x64 { self.read_u64(at) } else { self.read_u32(at).map(u64::from) }
            });
        }
        Some(full)
    }

    /// Thread `id`'s thread block.
    pub(super) fn thread_teb(&self, id: u32) -> Option<u64> {
        if let Some(thread) = self.waiting.borrow().iter().find(|t| t.id == id) {
            return Some(thread.tib);
        }
        if let Some(&(_, tib)) = self.running.borrow().iter().find(|&&(t, _)| t == id) {
            return Some(tib);
        }
        self.workers.borrow().values().find(|&&(t, _)| t == id).map(|&(_, tib)| tib)
    }

    pub(crate) fn current_tib(&self) -> u64 {
        if let Some(&(_, tib)) = self.workers.borrow().get(&crate::sched::current_id()) {
            return tib;
        }
        self.running.borrow().last().map(|&(_, tib)| tib).unwrap_or(TIB_BASE as u64)
    }

    pub(super) fn create_thread(&self, entry: u64, param: u64, stack_size: u64) -> Option<u32> {
        // (Addresses only: its pages are made when touched, `fault_in`,
        // however much the program's header reserves, #2587.)
        let stack_size = stack_size.max(0x1_0000).next_multiple_of(PAGE);
        let stack = self.find_free(0x1000_0000, stack_size)?;
        self.reserve(stack, stack_size);
        let tib_size = if self.x64 { TEB64_SIZE } else { PAGE };
        let Some(tib) = self.find_free(0x1000_0000, tib_size) else {
            self.reserved.borrow_mut().retain(|&r| r != (stack, stack + stack_size));
            return None;
        };
        self.reserve(tib, tib_size);
        {
            let mut data = self.data.borrow_mut();
            data.push((stack, stack + stack_size));
            data.push((tib, tib + tib_size));
        }
        let top = stack + stack_size;
        let local = self.next_thread.get();
        self.next_thread.set(local + 1);
        let id = self.syscalls.new_thread_id(local);
        if self.x64 {
            self.init_teb64(tib, top, stack, id);
        } else {
            // A copy of the first thread's TIB with its own exception
            // chain, stack bounds, self pointer and (NT programs, #112)
            // ClientId naming it.
            let first = self.read(TIB_BASE as u64, PAGE as usize)?;
            let client_id = layout::tib32_client_id(self.syscalls.windows_version().0 >= 5, self.syscalls.process_id(), id);
            self.write(tib, &layout::thread_tib32(&first, top as u32, stack as u32, tib as u32, client_id));
        }
        let regs = Box::new(Arch::init_thread_regs(self, self.x64, tib, top, entry, Some(param), self.thread_return));
        let mut ranges = alloc::vec![(stack, stack + stack_size), (tib, tib + tib_size)];
        ranges.extend(self.install_tls(tib));
        self.thread_ranges.borrow_mut().insert(id, ranges);
        if self.parallel {
            // A task of its own, on whichever CPU is free.
            let runner = self as *const Runner as usize;
            // (Its process from the start: a thread that finds the lock
            // of its process abandoned is given up by it, #349.)
            let pid = crate::sched::current().pid;
            // (Counted before it can run, #364.)
            self.threads.started();
            let task = crate::sched::spawn(move || {
                crate::sched::current().pid = pid;
                worker_main(runner, id, regs, tib)
            });
            self.workers.borrow_mut().insert(task, (id, tib));
            return Some(id);
        }
        self.waiting.borrow_mut().push(Thread { id, regs, tib, levels: Vec::new() });
        Some(id)
    }

    /// Run a waiting thread until it waits again or ends.
    pub(super) fn run_thread(&self, id: u32) -> Option<ThreadRun> {
        if self.has_ended() || self.resume.borrow().is_some() {
            return None;
        }
        let mut thread = {
            let mut waiting = self.waiting.borrow_mut();
            let index = waiting.iter().position(|t| t.id == id)?;
            waiting.remove(index)
        };
        let outer_levels = core::mem::replace(&mut *self.levels.borrow_mut(), core::mem::take(&mut thread.levels));
        let outer_tib = self.running.borrow().last().map(|&(_, tib)| tib).unwrap_or(TIB_BASE as u64);
        self.running.borrow_mut().push((id, thread.tib));
        self.set_thread_block(thread.tib);
        let outer_thread = core::mem::replace(&mut crate::sched::current().thread, id);
        let stop = self.execute(&mut thread.regs);
        crate::sched::current().thread = outer_thread;
        self.set_thread_block(outer_tib);
        self.running.borrow_mut().pop();
        let levels = core::mem::replace(&mut *self.levels.borrow_mut(), outer_levels);
        match stop {
            Stop::Suspended => {
                thread.levels = levels;
                self.waiting.borrow_mut().push(thread);
                Some(ThreadRun::Waiting)
            }
            Stop::ThreadExited(code) => Some(ThreadRun::Exited(code)),
            Stop::Ended | Stop::Returned(_) => Some(ThreadRun::Exited(0)),
        }
    }
}
