//! `GuestMemory` for an ARM64 process: memory, threads and registers as the system calls see them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl GuestMemory for Arm64GuestMemory<'_, '_, '_, '_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.keep_up();
        crate::cpu::read_guest(self.uc, va as u64, len)
    }

    fn protection_changed(&mut self, va: u64, size: u64) {
        let Some(run) = self.run else { return };
        let (space, cursor) = {
            let state = run.borrow();
            (state.process.space.clone(), state.cursor)
        };
        if let Some(mut cursor) = cursor {
            if space.keeps_data_from_running() {
                space.forbid_execute(self.uc, &mut cursor, va, size);
            }
        }
        space.keep_written(va, size);
    }

    fn set_page_access(&mut self, va: u64, size: u64, access: crate::memory::PageAccess) -> bool {
        let Some(run) = self.run else { return false };
        let (space, cursor) = {
            let state = run.borrow();
            (state.process.space.clone(), state.cursor)
        };
        let Some(mut cursor) = cursor else { return false };
        space.set_access(self.uc, &mut cursor, va, size, access)
    }

    fn keeps_data_from_running(&mut self) -> Option<bool> {
        let run = self.run?;
        let space = run.borrow().process.space.clone();
        Some(space.keeps_data_from_running())
    }

    fn set_keep_data_from_running(&mut self, on: bool) -> bool {
        let Some(run) = self.run else { return false };
        let (space, cursor) = {
            let state = run.borrow();
            (state.process.space.clone(), state.cursor)
        };
        let Some(mut cursor) = cursor else { return false };
        space.set_keep_data_from_running(self.uc, &mut cursor, on)
    }

    fn flush_instruction_cache(&mut self, _va: u64, _size: u64) {
        let _ = self.uc.ctl_flush_tb();
    }

    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.keep_up();
        self.write_noted(va as u64, bytes)
    }

    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.keep_up();
        crate::memory::high_access::note(va);
        crate::cpu::read_guest(self.uc, va, len)
    }

    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.keep_up();
        crate::memory::high_access::note(va);
        self.write_noted(va, bytes)
    }

    fn high_accesses(&self) -> Option<u64> {
        Some(crate::memory::high_access::count())
    }

    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.keep_up();
        self.write_noted(va as u64, &value.to_le_bytes())
    }

    fn is_arm64(&self) -> bool {
        true
    }

    fn ptr_size(&self) -> u32 {
        8
    }

    fn call_guest_ex(
        &mut self,
        func: u32,
        args: &[u32],
        _ebp: Option<u32>,
        _ecx: Option<u32>,
    ) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&value| value as u64).collect();
        self.call_guest_full(func.into(), &wide).map(|value| value as u32)
    }

    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_full(func.into(), args)
    }

    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.call_guest_full(func, args)
    }

    /// AAPCS64: the floating-point arguments in V0-V7 in their order, the
    /// others in X0-X7 (then the stack) in theirs.
    fn call_guest_float(&mut self, func: u64, args: &[u64], floats: &[bool]) -> Option<(u64, u64)> {
        let (integers, vectors) = memory::split_arm64_args(args, floats);
        self.call_guest_vector(func, &integers, &vectors)
    }

    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let size = (size as u64 + PAGE_SIZE as u64 - 1) & !(PAGE_SIZE as u64 - 1);
        let start = self.find_free(preferred, size)?;
        map_in(self.uc, self.run?, start, size).ok()?;
        Some(start as u32)
    }

    fn add_tls(&mut self, template: &[u8]) -> Option<u32> {
        let run = self.run?;
        let (index, tibs) = {
            let state = run.borrow();
            let mut templates = state.process.tls_templates.lock().unwrap_or_else(|p| p.into_inner());
            templates.push(template.to_vec());
            let count = templates.len() as u32;
            drop(templates);
            let tibs = state.process.tibs().clone();
            (count - 1, tibs)
        };
        for (_, tib) in tibs {
            let slot = tib + 0x58;
            let old = self.read_ptr(slot).unwrap_or(0) as u32;
            let size = (index + 1) * 8;
            let array = self.map_region(0x1000_0000, size + template.len() as u32 + 16)?;
            if old != 0 && index > 0 {
                let previous = self.read_bytes(old, (index * 8) as usize).unwrap_or_default();
                self.write_bytes(array, &previous)?;
            }
            let block = (array + size + 15) & !15;
            self.write_bytes(block, template)?;
            self.write_ptr(array + index * 8, block as u64)?;
            self.write_ptr(slot, array as u64)?;
        }
        Some(index)
    }

    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        const LIMIT: u64 = 0xFFFF_0000;
        let size = (size as u64 + PAGE_SIZE as u64 - 1) & !(PAGE_SIZE as u64 - 1);
        let start = va as u64 & !(PAGE_SIZE as u64 - 1);
        let Some(run) = self.run else { return false };
        if start == 0 || start + size > LIMIT || run.borrow().process.space.overlaps(start, size) {
            return false;
        }
        map_in(self.uc, run, start, size).is_ok()
    }

    fn discard_at(&mut self, va: u64, len: usize) -> bool {
        let Some(run) = self.run else { return false };
        let space = run.borrow().process.space.clone();
        let given_back = space.discard(va, len as u64);
        if given_back {
            // (Its translations go, as after a write of zeros.)
            crate::space::remove_translations(self.uc, va, va.saturating_add(len as u64));
        }
        if let (true, Some((space, mut cursor))) = (given_back, self.space()) {
            space.lose_written(self.uc, &mut cursor, va, len as u64);
        }
        given_back
    }

    fn watch_writes(&mut self, va: u64, size: u64) -> bool {
        self.space().is_some_and(|(space, mut cursor)| space.watch_writes(self.uc, &mut cursor, va, size))
    }

    fn end_watch(&mut self, va: u64) {
        if let Some((space, _)) = self.space() {
            space.end_watch(va);
        }
    }

    fn written_pages(&mut self, va: u64, size: u64, most: usize, reset: bool) -> Vec<u64> {
        self.space().map_or_else(Vec::new, |(space, mut cursor)| space.written_pages(self.uc, &mut cursor, va, size, most, reset))
    }

    fn map_shared(&mut self, va: u64, size: u64, alias: Option<u32>) -> bool {
        let Some(run) = self.run else { return false };
        let size = (size + PAGE_SIZE as u64 - 1) & !(PAGE_SIZE as u64 - 1);
        let Some(memory) = memory::SharedMemory::new(size as usize) else { return false };
        let (space, cursor) = {
            let state = run.borrow();
            (state.process.space.clone(), state.cursor)
        };
        let Some(mut cursor) = cursor else { return false };
        if !space.map_memory(self.uc, &mut cursor, va, size, memory.clone(), 0) {
            return false;
        }
        let alias = alias.filter(|&low| {
            space.unmap(self.uc, &mut cursor, low as u64, size);
            space.map_memory(self.uc, &mut cursor, low as u64, size, memory.clone(), 0)
        });
        if let Some(low) = alias {
            space.watch_alias(low as u64, size, va);
        }
        run.borrow_mut().shared_buffers.insert(va, (size, alias));
        true
    }

    fn unmap_shared(&mut self, va: u64) -> bool {
        let Some(run) = self.run else { return false };
        let Some((size, alias)) = run.borrow_mut().shared_buffers.remove(&va) else { return false };
        unmap_in(self.uc, run, va, size);
        if let Some(low) = alias {
            run.borrow().process.space.end_watch_alias(low as u64);
            unmap_in(self.uc, run, low as u64, size);
        }
        true
    }

    fn map_section(&mut self, section: Arc<memory::SharedMemory>, offset: usize, size: u32, preferred: u32) -> Option<u32> {
        let run = self.run?;
        let size = (size as u64 + PAGE_SIZE as u64 - 1) & !(PAGE_SIZE as u64 - 1);
        if offset as u64 + size > section.len() as u64 {
            return None;
        }
        let va = self.find_free(preferred, size)?;
        let (space, cursor) = {
            let state = run.borrow();
            (state.process.space.clone(), state.cursor)
        };
        let mut cursor = cursor?;
        if !space.map_memory(self.uc, &mut cursor, va, size, section, offset) {
            return None;
        }
        run.borrow_mut().section_views.insert(va as u32, size);
        Some(va as u32)
    }

    fn unmap_section(&mut self, va: u32) -> bool {
        let Some(run) = self.run else { return false };
        let Some(size) = run.borrow_mut().section_views.remove(&va) else { return false };
        unmap_in(self.uc, run, va as u64, size)
    }

    fn unmap(&mut self, va: u32, size: u32) -> bool {
        let size = (size as u64 + PAGE_SIZE as u64 - 1) & !(PAGE_SIZE as u64 - 1);
        match self.run {
            Some(run) => unmap_in(self.uc, run, va as u64, size),
            None => false,
        }
    }

    fn mapped(&mut self) -> Vec<(u64, u64)> {
        match self.run {
            Some(run) => run.borrow().process.space.ranges(),
            None => Vec::new(),
        }
    }

    fn create_thread(&mut self, entry: u32, param: u32, stack_size: u32) -> Option<u32> {
        let run = self.run?;
        let ended = run.borrow().process.ended_stacks();
        for (base, size) in ended {
            self.unmap(base, size);
        }
        let stack_size = stack_size.max(0x1_0000).checked_next_multiple_of(PAGE_SIZE)?;
        let stack = self.map_region(0x1000_0000, stack_size)?;
        let Some(teb) = self.map_region(0x1000_0000, TEB64_SIZE) else {
            self.unmap(stack, stack_size);
            return None;
        };
        let top = stack + stack_size;
        let process = run.borrow().process.clone();
        let subsystem = run.borrow().subsystem.clone();
        let id = process.new_thread_id(subsystem.as_ref());
        process.has_stack(id, stack, stack_size);
        let pid = subsystem.as_ref().map_or(1, |calls| calls.process_id());
        let thread_return = run.borrow().thread_return;
        let mut current = self.uc.context_alloc().ok()?;
        self.uc.context_save(&mut current).ok()?;
        init_teb64(self.uc, teb, top, stack, pid, id).ok()?;
        let templates = process.templates();
        install_tls(self.uc, run, &templates, teb).ok()?;
        let sp = (top - 0x40) & !0xF;
        if process.parallel {
            self.uc.context_restore(&current).ok()?;
            process.tibs().push((id, teb));
            return spawn_worker(run, id, entry, param, sp, teb).then_some(id);
        }
        for (index, register) in X_REGS.iter().enumerate() {
            let value = match index {
                0 => param as u64,
                18 => teb as u64,
                30 => thread_return as u64,
                _ => 0,
            };
            self.uc.reg_write(*register, value).ok()?;
        }
        self.uc.reg_write(Reg::SP, sp as u64).ok()?;
        self.uc.reg_write(Reg::PC, entry as u64).ok()?;
        self.uc.reg_write(Reg::NZCV, 0).ok()?;
        let mut context = self.uc.context_alloc().ok()?;
        self.uc.context_save(&mut context).ok()?;
        self.uc.context_restore(&current).ok()?;
        process.tibs().push((id, teb));
        run.borrow_mut().threads.push(ThreadSlot {
            id,
            context,
            levels: Vec::new(),
            callback_depth: 0,
            retry_pc: None,
            host: None,
            in_place: false,
            own_code: false,
        });
        Some(id)
    }

    fn current_thread(&self) -> u32 {
        self.run
            .map(|run| {
                let state = run.borrow();
                state.running.last().copied().unwrap_or_else(|| state.process.first_thread())
            })
            .unwrap_or(1)
    }

    fn current_tib(&self) -> u32 {
        self.run.map(|run| current_tib(&run.borrow())).unwrap_or(TIB_BASE)
    }

    fn waiting_threads(&self) -> Vec<u32> {
        self.run.map(|run| run.borrow().threads.iter().map(|t| t.id).collect()).unwrap_or_default()
    }

    fn threads_beneath(&self) -> Vec<u32> {
        self.run
            .map(|run| {
                let state = run.borrow();
                state.running.split_last().map(|(_, beneath)| beneath.to_vec()).unwrap_or_default()
            })
            .unwrap_or_default()
    }

    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        let run = self.run?;
        let slot = {
            let mut state = run.borrow_mut();
            if state.exit_code.is_some() || state.error.is_some() || state.resume.is_some() {
                return None;
            }
            let index = state.threads.iter().position(|t| t.id == id)?;
            state.threads.remove(index)
        };
        self.run_slot(slot)
    }

    fn park_thread(&mut self) -> bool {
        let Some(run) = self.run else {
            return false;
        };
        let (handle, link, lock) = {
            let state = run.borrow();
            let Some((handle, link)) = state.strand.clone() else {
                return false;
            };
            // A process that ends, or an exception on its way to a
            // handler further out, parks nothing: its calls give way.
            if state.worker || state.exit_code.is_some() || state.error.is_some() || state.resume.is_some() || state.thread_signal.is_some() {
                return false;
            }
            (handle, link, state.process.lock.clone())
        };
        // The call's own state (its thread, last error, service flag)
        // comes back with the CPU: other threads' calls set the
        // process's to theirs meanwhile, as while a thread on a CPU of
        // its own waits without the lock.
        let call = lock.call_state();
        link.in_place.set(true);
        handle.park();
        lock.put_call_state(call);
        true
    }

    fn suspend_thread(&mut self) -> bool {
        let Some(run) = self.run else { return false };
        let mut state = run.borrow_mut();
        if state.worker || state.running.len() < 2 || !state.levels.is_empty() || state.resume.is_some() {
            return false;
        }
        state.thread_signal = Some(ThreadSignal::Suspend);
        true
    }

    fn end_thread(&mut self, code: u32) -> bool {
        let Some(run) = self.run else { return false };
        let mut state = run.borrow_mut();
        if (!state.worker && state.running.len() < 2) || !state.levels.is_empty() {
            return false;
        }
        state.thread_signal = Some(ThreadSignal::Exit(code));
        true
    }

    fn end_process(&mut self, code: u32) -> bool {
        // As ExitProcess(code) on the running thread (#770): `stopping`
        // from now on, no callback runs, and the call's thunk stops the
        // run as it returns (a thread on a CPU of its own asks the rest
        // of the process to end as its run ends).
        let Some(run) = self.run else {
            return false;
        };
        end_process(run, code);
        true
    }

    fn is_worker(&self) -> bool {
        self.run.is_some_and(|run| run.borrow().worker)
    }

    fn sync_memory(&mut self) {
        if let Some(run) = self.run {
            sync_space(self.uc, run);
        }
    }

    fn others_running(&self) -> bool {
        self.run.is_some_and(|run| {
            let state = run.borrow();
            state.worker || state.process.live_workers.load(Ordering::SeqCst) > 0
        })
    }

    fn xmm(&mut self, index: usize) -> u64 {
        let register = Q_REGS[index.min(7)];
        self.uc
            .reg_read_long(register)
            .ok()
            .and_then(|bytes| bytes.get(..8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8]))))
            .unwrap_or(0)
    }

    fn set_xmm0(&mut self, bits: u64) {
        let mut value = self
            .uc
            .reg_read_long(Reg::Q0)
            .map(|b| b.to_vec())
            .unwrap_or_else(|_| vec![0; 16]);
        value.resize(16, 0);
        value[..8].copy_from_slice(&bits.to_le_bytes());
        let _ = self.uc.reg_write_long(Reg::Q0, &value);
    }

    fn registers(&mut self) -> Option<memory::Registers> {
        let read = |uc: &Unicorn<'_, ()>, register| uc.reg_read(register).map(|v| v as u32).ok();
        Some(memory::Registers {
            eax: read(self.uc, Reg::X0)?,
            ebx: read(self.uc, Reg::X19)?,
            ecx: read(self.uc, Reg::X1)?,
            edx: read(self.uc, Reg::X2)?,
            esi: read(self.uc, Reg::X20)?,
            edi: read(self.uc, Reg::X21)?,
            ebp: read(self.uc, Reg::X29)?,
            esp: read(self.uc, Reg::SP)?,
        })
    }

    fn request_resume(&mut self, resume: memory::Resume) {
        if let Some(run) = self.run {
            run.borrow_mut().resume = Some(resume);
        }
    }

    fn request_resume_full(&mut self, registers: memory::FullRegisters) {
        if let Some(run) = self.run {
            let mut state = run.borrow_mut();
            state.resume = Some(memory::Resume {
                eip: registers.arm64_pc as u32,
                esp: registers.arm64_sp as u32,
                ebp: registers.arm64_x[29] as u32,
                regs: None,
                eflags: None,
            });
            state.resume_full = Some(registers);
        }
    }

    fn set_full_registers(&mut self, registers: &memory::FullRegisters) {
        let pc = self.uc.reg_read(Reg::PC).unwrap_or(0);
        let teb = self.run.map(|r| current_tib(&r.borrow())).unwrap_or(TIB_BASE);
        let mut registers = registers.clone();
        registers.arm64_pc = pc;
        let _ = write_full(self.uc, &registers, teb);
    }

    fn full_registers(&mut self) -> Option<memory::FullRegisters> {
        Some(read_full(self.uc))
    }

    fn callback_levels(&self) -> Vec<u64> {
        self.run.map(|run| run.borrow().levels.clone()).unwrap_or_default()
    }

    fn resume_pending(&self) -> bool {
        self.run.map(|run| run.borrow().resume.is_some()).unwrap_or(false)
    }

    fn exception_dispatcher(&self) -> Option<u32> {
        self.run.map(|run| run.borrow().dispatcher).filter(|&address| address != 0)
    }

    fn can_yield(&self) -> bool {
        self.run
            .map(|run| {
                let state = run.borrow();
                state.can_yield
                    && state.levels.is_empty()
                    && state.running.len() == 1
                    && state.resume.is_none()
                    && state.exit_code.is_none()
                    && state.error.is_none()
            })
            .unwrap_or(false)
    }

    fn yield_now(&mut self) -> bool {
        if !self.can_yield() {
            return false;
        }
        if let Some(run) = self.run {
            run.borrow_mut().yielding = true;
        }
        true
    }

    fn pump(&mut self, block: bool) {
        let Some(run) = self.run else { return };
        let pump = run.borrow_mut().pump.take();
        if let Some(mut pump) = pump {
            pump(block);
            run.borrow_mut().pump = Some(pump);
        } else if block {
            let worker = run.borrow().worker;
            memory::idle_wait(std::time::Duration::from_millis(if worker { 50 } else { 10 }));
        }
    }

    fn has_host(&self) -> bool {
        self.run.map(|run| run.borrow().pump.is_some()).unwrap_or(false)
    }

    fn stopping(&self) -> bool {
        self.run
            .map(|run| {
                let state = run.borrow();
                state.exit_code.is_some()
                    || state.error.is_some()
                    || state.resume.is_some()
                    || (state.worker && state.process.ending.load(Ordering::SeqCst))
                    || (!state.worker && state.process.exit_request.lock().is_ok_and(|r| r.is_some()))
                    // TerminateThread on it (#582): its call goes no further.
                    || terminated_here(&state).is_some()
            })
            .unwrap_or(false)
    }

    fn thread_registers(&mut self, id: u32) -> Option<memory::FullRegisters> {
        let run = self.run?;
        if run.borrow().running.last() == Some(&id) {
            return None;
        }
        // On a CPU of its own (#642): the registers it stopped with.
        let here = {
            let state = run.borrow();
            state.threads.iter().any(|t| t.id == id) || state.beneath.iter().any(|(t, ..)| *t == id)
        };
        if !here {
            return super::suspend::parked(id).map(|parked| parked.registers);
        }
        let mut current = self.uc.context_alloc().ok()?;
        self.uc.context_save(&mut current).ok()?;
        let (mut full, in_call) = {
            let state = run.borrow();
            let (context, in_call) = match state.threads.iter().find(|t| t.id == id) {
                Some(slot) => (&slot.context, slot.retry_pc.is_some() || (slot.in_place && !slot.own_code)),
                None => {
                    let (_, context, in_call) = state.beneath.iter().rev().find(|(t, ..)| *t == id)?;
                    (context, *in_call)
                }
            };
            self.uc.context_restore(context).ok()?;
            let full = read_full(self.uc);
            let _ = self.uc.context_restore(&current);
            (full, in_call)
        };
        if in_call {
            memory::at_call_return(&mut full, true, true, &mut |_| None);
        }
        Some(full)
    }

    fn thread_teb(&self, id: u32) -> Option<u64> {
        self.run?.borrow().process.tib_of(id).map(u64::from)
    }

    fn kick_thread(&mut self, _id: u32) {
        let Some(run) = self.run else { return };
        let process = run.borrow().process.clone();
        if process.parallel {
            process.space.interrupt();
        }
    }

    fn park_in_call(&mut self) {
        let Some(run) = self.run else { return };
        let (id, parallel) = {
            let state = run.borrow();
            (running_thread(&state), state.process.parallel)
        };
        if !parallel || super::suspend::parked(id).is_some() {
            return;
        }
        let mut full = read_full(self.uc);
        memory::at_call_return(&mut full, true, true, &mut |_| None);
        super::suspend::park(id, full, true);
    }

    fn terminate_thread(&mut self, id: u32) -> bool {
        let Some(run) = self.run else {
            return false;
        };
        let mut state = run.borrow_mut();
        if let Some(index) = state.threads.iter().position(|t| t.id == id) {
            if state.threads[index].in_place {
                // Off the CPU in the middle of a call, with the call's
                // frames on its host stack (#489): it is run once more,
                // and ends as its call returns (`stopping`).
                return false;
            }
            // Off the CPU: its registers and thread block go now, and
            // its host stack, which has nothing of it on it.
            let mut slot = state.threads.remove(index);
            state.process.tibs().retain(|(t, _)| *t != id);
            drop(state);
            if let Some(mut host) = slot.host.take() {
                host.end();
            }
            return true;
        }
        let process = state.process.clone();
        drop(state);
        if process.parallel {
            // On a CPU of its own, maybe in its own code: taken back to
            // look (`emulate`).
            process.space.interrupt();
        }
        false
    }
}
