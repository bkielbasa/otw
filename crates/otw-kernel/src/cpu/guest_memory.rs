//! `GuestMemory` for the Unicorn engine: what system calls do to the program's memory, threads and registers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl GuestMemory for UnicornGuestMemory<'_, '_, '_, '_> {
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
        if on && !space.dep_hooked() {
            // DEP was off when this CPU was made (#132): it gets the TLB
            // fill hook now.
            return match space.hook_data_from_running(self.uc, &mut cursor) {
                Ok(Some(slot)) => {
                    run.borrow_mut().denied_fetch = Some(slot);
                    true
                }
                _ => false,
            };
        }
        space.set_keep_data_from_running(self.uc, &mut cursor, on)
    }

    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.keep_up();
        self.uc.mem_write(va as u64, bytes).ok()
    }

    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.keep_up();
        crate::memory::high_access::note(va);
        crate::cpu::read_guest(self.uc, va, len)
    }

    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.keep_up();
        crate::memory::high_access::note(va);
        self.uc.mem_write(va, bytes).ok()
    }

    fn high_accesses(&self) -> Option<u64> {
        Some(crate::memory::high_access::count())
    }

    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.keep_up();
        self.uc.mem_write(va as u64, &value.to_le_bytes()).ok()
    }

    /// One host atomic on the memory every CPU of the process maps: the
    /// program's other threads may run on CPUs of their own meanwhile
    /// (OTW_PARALLEL_THREADS), changing the value with `lock` instructions
    /// (#395). A read and a write where that cannot be (not aligned).
    fn compare_exchange_u32(&mut self, va: u32, current: u32, new: u32) -> Option<Result<u32, u32>> {
        if let Some(run) = self.run {
            let space = run.borrow().process.space.clone();
            if let Some(outcome) = super::interpret::atomically(|| space.compare_exchange_u32(va as u64, current, new)) {
                return Some(outcome);
            }
        }
        let found = self.read_u32(va)?;
        if found != current {
            return Some(Err(found));
        }
        self.write_u32(va, new)?;
        Some(Ok(found))
    }

    /// The same host atomic at a full 64-bit address (#1982).
    fn compare_exchange_u32_at(&mut self, va: u64, current: u32, new: u32) -> Option<Result<u32, u32>> {
        if let Ok(low) = u32::try_from(va) {
            return self.compare_exchange_u32(low, current, new);
        }
        if let Some(run) = self.run {
            let space = run.borrow().process.space.clone();
            if let Some(outcome) = super::interpret::atomically(|| space.compare_exchange_u32(va, current, new)) {
                return Some(outcome);
            }
        }
        let found = u32::from_le_bytes(self.read_bytes_at(va, 4)?.try_into().ok()?);
        if found != current {
            return Some(Err(found));
        }
        self.write_bytes_at(va, &new.to_le_bytes())?;
        Some(Ok(found))
    }

    /// Run guest code synchronously: push `args` and a sentinel return
    /// address below the current stack, emulate until the callee returns to
    /// the sentinel, then restore every register. This is how SendMessageA,
    /// CreateWindowExA and hooks call guest window procedures.
    fn call_guest_ex(
        &mut self,
        func: u32,
        args: &[u32],
        ebp: Option<u32>,
        ecx: Option<u32>,
    ) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&value| value as u64).collect();
        self.call_guest_full(func.into(), &wide, ebp, ecx).map(|value| value as u32)
    }

    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_full(func.into(), args, None, None)
    }

    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.call_guest_full(func, args, None, None)
    }

    /// x64: each of the first four arguments marked a float in XMM0-XMM3
    /// as well as its integer register (the callee reads the one its
    /// prototype names); the result's floating-point half from XMM0. (The
    /// vector registers are volatile across a call: not restored.) A
    /// 32-bit call has them on the stack like any other value, and its
    /// floating-point result is ST0, which the callee pushed on the x87
    /// stack: read, then popped by putting the stack's top and tags back
    /// as they were, as the caller's FSTP would.
    fn call_guest_float(&mut self, func: u64, args: &[u64], floats: &[bool]) -> Option<(u64, u64)> {
        let x64 = self.run.is_some_and(|run| run.borrow().x64);
        if x64 {
            let registers = [Reg::XMM0, Reg::XMM1, Reg::XMM2, Reg::XMM3];
            for (index, register) in registers.iter().enumerate() {
                if floats.get(index).copied().unwrap_or(false) {
                    let mut value = [0u8; 16];
                    value[..8].copy_from_slice(&args[index].to_le_bytes());
                    self.uc.reg_write_long(*register, &value).ok()?;
                }
            }
            let value = self.call_guest_full(func, args, None, None)?;
            return Some((value, self.xmm(0)));
        }
        let status = self.uc.reg_read(Reg::FPSW).ok()?;
        let tags = self.uc.reg_read(Reg::FPTAG).ok()?;
        let value = self.call_guest_full(func, args, None, None);
        let st0 = self.uc.reg_read_long(Reg::ST0).ok().and_then(|bytes| <[u8; 10]>::try_from(&bytes[..]).ok()).map_or(0, |bytes| memory::f80_to_f64(bytes).to_bits());
        let _ = self.uc.reg_write(Reg::FPSW, status);
        let _ = self.uc.reg_write(Reg::FPTAG, tags);
        Some((value?, st0))
    }


    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let size = (size as u64 + PAGE_SIZE as u64 - 1) & !(PAGE_SIZE as u64 - 1);
        let start = self.find_free(preferred, size)?;
        map_in(self.uc, self.run?, start, size).ok()?;
        Some(start as u32)
    }

    fn add_tls(&mut self, template: &[u8]) -> Option<u32> {
        let run = self.run?;
        let (added, tibs, x64) = {
            let state = run.borrow();
            let added = state.process.tls_templates.lock().unwrap_or_else(|p| p.into_inner()).add(template);
            let tibs = state.process.tibs().clone();
            (added, tibs, state.x64)
        };
        let width = if x64 { 8 } else { 4 };
        let index = match added {
            crate::tls_templates::Added::New(index) => index,
            crate::tls_templates::Added::Again(index, bytes) => {
                for (_, tib) in tibs {
                    let array = self.read_ptr(if x64 { tib + 0x58 } else { tib + 0x2C }).unwrap_or(0) as u32;
                    let block = if array == 0 { 0 } else { self.read_ptr(array + index * width).unwrap_or(0) as u32 };
                    if block != 0 {
                        self.write_bytes(block, &bytes)?;
                    }
                }
                return Some(index);
            }
        };
        for (_, tib) in tibs {
            // A longer array: the old blocks, then the new one.
            let slot = if x64 { tib + 0x58 } else { tib + 0x2C };
            let old = self.read_ptr(slot).unwrap_or(0) as u32;
            let size = (index + 1) * width;
            let array = self.map_region(0x1000_0000, size + template.len() as u32 + 16)?;
            if old != 0 && index > 0 {
                let previous = self.read_bytes(old, (index * width) as usize).unwrap_or_default();
                self.write_bytes(array, &previous)?;
            }
            let block = (array + size + 15) & !15;
            self.write_bytes(block, template)?;
            self.write_ptr(array + index * width, block as u64)?;
            self.write_ptr(slot, array as u64)?;
        }
        Some(index)
    }

    fn remove_tls(&mut self, index: u32) {
        if let Some(run) = self.run {
            run.borrow().process.tls_templates.lock().unwrap_or_else(|p| p.into_inner()).remove(index);
        }
    }

    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        let size = (size as u64 + PAGE_SIZE as u64 - 1) & !(PAGE_SIZE as u64 - 1);
        let start = va as u64 & !(PAGE_SIZE as u64 - 1);
        let Some(run) = self.run else {
            return false;
        };
        let limit = memory::user_end(run.borrow().x64, run.borrow().large_address_aware);
        if start == 0 || start + size > limit || run.borrow().process.space.overlaps(start, size) {
            return false;
        }
        map_in(self.uc, run, start, size).is_ok()
    }

    fn discard_at(&mut self, va: u64, len: usize) -> bool {
        let Some(run) = self.run else {
            return false;
        };
        let space = run.borrow().process.space.clone();
        let given_back = space.discard(va, len as u64);
        if given_back {
            // Code there is gone from this CPU too, as after a write of
            // zeros (`mem_write` drops its translations).
            super::space::remove_translations(self.uc, va, va.saturating_add(len as u64));
        }
        given_back
    }

    fn map_shared(&mut self, va: u64, size: u64, alias: Option<u32>) -> bool {
        let Some(run) = self.run else {
            return false;
        };
        let size = (size + PAGE_SIZE as u64 - 1) & !(PAGE_SIZE as u64 - 1);
        let Some(memory) = memory::SharedMemory::new(size as usize) else {
            return false;
        };
        let (space, cursor) = {
            let state = run.borrow();
            (state.process.space.clone(), state.cursor)
        };
        let Some(mut cursor) = cursor else {
            return false;
        };
        if !space.map_memory(self.uc, &mut cursor, va, size, memory.clone(), 0) {
            return false;
        }
        // The low alias replaces the reserved low range with the same bytes
        // (in the pool too, where mapping it cuts a hole in every CPU's
        // view: once the window below the pool is full of aliases, the
        // next ones are there, and pointers cut to 32 bits must still
        // reach the reservation).
        let alias = alias.filter(|&low| {
            space.unmap(self.uc, &mut cursor, low as u64, size);
            space.map_memory(self.uc, &mut cursor, low as u64, size, memory.clone(), 0)
        });
        run.borrow_mut().shared_buffers.insert(va, (size, alias));
        true
    }

    fn unmap_shared(&mut self, va: u64) -> bool {
        let Some(run) = self.run else {
            return false;
        };
        let Some((size, alias)) = run.borrow_mut().shared_buffers.remove(&va) else {
            return false;
        };
        unmap_in(self.uc, run, va, size);
        if let Some(low) = alias {
            unmap_in(self.uc, run, low as u64, size);
        }
        true
    }

    fn map_section(&mut self, section: std::sync::Arc<memory::SharedMemory>, offset: usize, size: u32, preferred: u32) -> Option<u32> {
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
        let Some(run) = self.run else {
            return false;
        };
        let Some(size) = run.borrow_mut().section_views.remove(&va) else {
            return false;
        };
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

    fn flush_instruction_cache(&mut self, va: u64, size: u64) {
        let end = va.saturating_add(size);
        let Some(run) = self.run else {
            super::space::remove_translations(self.uc, va, end);
            return;
        };
        let (space, cursor) = {
            let state = run.borrow();
            (state.process.space.clone(), state.cursor)
        };
        match cursor {
            Some(mut cursor) => space.flush_code(self.uc, &mut cursor, va, end),
            None => super::space::remove_translations(self.uc, va, end),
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
        let Some(tib) = self.map_region(0x1000_0000, if run.borrow().x64 { TEB64_SIZE } else { PAGE_SIZE }) else {
            self.unmap(stack, stack_size);
            return None;
        };
        let top = stack + stack_size;
        if run.borrow().x64 {
            return self.create_thread64(entry, param, stack, top, tib);
        }
        // Its id now: its thread block names it (NT programs, #112).
        let process = run.borrow().process.clone();
        let subsystem = run.borrow().subsystem.clone();
        let id = process.new_thread_id(subsystem.as_ref());
        process.has_stack(id, stack, stack_size);
        let client_id = subsystem.as_ref().and_then(|calls| super::layout::tib32_client_id(calls.windows_version().0 >= 5, calls.process_id(), id));
        // A copy of the first thread's TIB with its own exception chain,
        // stack bounds and self pointer.
        let first = self.uc.mem_read_as_vec(TIB_BASE as u64, TIB_SIZE as usize).ok()?;
        let page = super::layout::thread_tib32(&first, top, stack, tib, client_id);
        self.uc.mem_write(tib as u64, &page).ok()?;
        let templates = run.borrow().process.templates();
        install_tls(self.uc, run, &templates, tib, false).ok()?;
        // The start routine returns to the thread-end thunk.
        let esp = top - 0x10;
        let thread_return = run.borrow().thread_return;
        let mut frame = thread_return.to_le_bytes().to_vec();
        frame.extend_from_slice(&param.to_le_bytes());
        self.uc.mem_write(esp as u64, &frame).ok()?;
        if process.parallel {
            // A CPU and a host thread of its own (#395), with a GDT of its
            // own whose FS selector is based at the thread's TIB.
            let gdt = self.map_region(0x1000_0000, GDT_SIZE)?;
            self.uc.mem_write(gdt as u64, &gdt32(tib)).ok()?;
            process.tibs().push((id, tib));
            return spawn_worker(run, WorkerStart { id, entry, param, sp: esp, teb: tib, gdt }).then_some(id);
        }
        // Its registers: the running thread's, with the new stack, TIB and
        // start address.
        let mut current = self.uc.context_alloc().ok()?;
        self.uc.context_save(&mut current).ok()?;
        set_fs_base(self.uc, tib).ok()?;
        for (register, value) in [
            (Reg::ESP, esp),
            (Reg::EBP, 0),
            (Reg::EIP, entry),
            (Reg::EAX, 0),
            (Reg::EBX, 0),
            (Reg::ECX, 0),
            (Reg::EDX, 0),
            (Reg::ESI, 0),
            (Reg::EDI, 0),
            (Reg::EFLAGS, 0x202),
        ] {
            self.uc.reg_write(register, value as u64).ok()?;
        }
        start_floating_point(self.uc).ok()?;
        let mut context = self.uc.context_alloc().ok()?;
        self.uc.context_save(&mut context).ok()?;
        let current_tib = {
            let state = run.borrow();
            let id = *state.running.last()?;
            state.process.tib_of(id)?
        };
        let _ = self.uc.mem_write((GDT_BASE + FS_SELECTOR) as u64, &fs_descriptor(current_tib));
        self.uc.context_restore(&current).ok()?;
        process.tibs().push((id, tib));
        let mut state = run.borrow_mut();
        state.threads.push(ThreadSlot {
            id,
            context,
            levels: Vec::new(),
            callback_depth: 0,
            retry_eip: None,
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

    fn ptr_size(&self) -> u32 {
        if self.run.is_some_and(|run| run.borrow().x64) { 8 } else { 4 }
    }

    fn current_tib(&self) -> u32 {
        self.run.map(|run| current_tib(&run.borrow())).unwrap_or(TIB_BASE)
    }

    fn waiting_threads(&self) -> Vec<u32> {
        self.run
            .map(|run| run.borrow().threads.iter().map(|t| t.id).collect())
            .unwrap_or_default()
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
        let Some(run) = self.run else {
            return false;
        };
        let mut state = run.borrow_mut();
        if state.worker || state.running.len() < 2 || !state.levels.is_empty() || state.resume.is_some() {
            if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                eprintln!("[thread] cannot suspend: running {:?}, levels {:?}", state.running, state.levels);
            }
            return false;
        }
        state.thread_signal = Some(ThreadSignal::Suspend);
        true
    }

    fn end_thread(&mut self, code: u32) -> bool {
        let Some(run) = self.run else {
            return false;
        };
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
        let register = [Reg::XMM0, Reg::XMM1, Reg::XMM2, Reg::XMM3][index.min(3)];
        self.uc
            .reg_read_long(register)
            .ok()
            .and_then(|bytes| bytes.get(..8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8]))))
            .unwrap_or(0)
    }

    fn set_xmm0(&mut self, bits: u64) {
        let mut value = self.uc.reg_read_long(Reg::XMM0).map(|b| b.to_vec()).unwrap_or_else(|_| vec![0; 16]);
        value.resize(16, 0);
        value[..8].copy_from_slice(&bits.to_le_bytes());
        value[8..].fill(0);
        let _ = self.uc.reg_write_long(Reg::XMM0, &value);
    }

    fn registers(&mut self) -> Option<memory::Registers> {
        let read = |uc: &Unicorn<'_, ()>, register| uc.reg_read(register).map(|v| v as u32).ok();
        Some(memory::Registers {
            eax: read(self.uc, Reg::EAX)?,
            ebx: read(self.uc, Reg::EBX)?,
            ecx: read(self.uc, Reg::ECX)?,
            edx: read(self.uc, Reg::EDX)?,
            esi: read(self.uc, Reg::ESI)?,
            edi: read(self.uc, Reg::EDI)?,
            ebp: read(self.uc, Reg::EBP)?,
            esp: read(self.uc, Reg::ESP)?,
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
                eip: registers.rip as u32,
                esp: registers.gpr[4] as u32,
                ebp: registers.gpr[5] as u32,
                regs: None,
                eflags: None,
            });
            state.resume_full = Some(registers);
        }
    }

    fn set_full_registers(&mut self, registers: &memory::FullRegisters) {
        let mut registers = registers.clone();
        if engine_x64(self.uc) {
            registers.rip = self.uc.reg_read(Reg::RIP).unwrap_or(0);
            let _ = write_full(self.uc, &registers);
        } else {
            registers.rip = self.uc.reg_read(Reg::EIP).unwrap_or(0);
            let _ = write_full32(self.uc, &registers);
        }
    }

    fn full_registers(&mut self) -> Option<memory::FullRegisters> {
        // (Unicorn's x86 mode has no 64-bit registers: they read 0, each
        // with a warning, #2348.)
        Some(if engine_x64(self.uc) { read_full(self.uc) } else { read_full32(self.uc) })
    }

    fn callback_levels(&self) -> Vec<u64> {
        self.run.map(|run| run.borrow().levels.clone()).unwrap_or_default()
    }

    fn resume_pending(&self) -> bool {
        self.run
            .map(|run| run.borrow().resume.is_some())
            .unwrap_or(false)
    }

    /// A 64-bit process's exception handlers run in guest code: a thread
    /// in one that waits comes off the CPU, rather than run the others
    /// nested over itself until it is done (#478).
    fn handlers_in_guest(&self) -> bool {
        self.run.is_some_and(|run| run.borrow().x64)
    }

    fn exception_dispatcher(&self) -> Option<u32> {
        self.run
            .map(|run| run.borrow().dispatcher)
            .filter(|address| *address != 0)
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
        let Some(run) = self.run else {
            return;
        };
        // Take the pump out while it runs so a re-entrant call cannot alias it.
        let pump = run.borrow_mut().pump.take();
        if let Some(mut pump) = pump {
            pump(block);
            run.borrow_mut().pump = Some(pump);
        } else if block {
            // A thread on a CPU of its own is woken by notified changes.
            let worker = run.borrow().worker;
            memory::idle_wait(std::time::Duration::from_millis(if worker { 50 } else { 10 }));
        }
    }

    fn has_host(&self) -> bool {
        self.run
            .map(|run| run.borrow().pump.is_some())
            .unwrap_or(false)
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
        let (x64, current_id) = {
            let state = run.borrow();
            (state.x64, state.running.last().copied())
        };
        if current_id == Some(id) {
            return None;
        }
        // On a CPU of its own (#642): the registers it stopped with, if it
        // has stopped (SuspendThread).
        let here = {
            let state = run.borrow();
            state.threads.iter().any(|t| t.id == id) || state.beneath.iter().any(|(t, ..)| *t == id)
        };
        if !here {
            return super::suspend::parked(id).map(|parked| parked.registers);
        }
        let mut current = self.uc.context_alloc().ok()?;
        self.uc.context_save(&mut current).ok()?;
        let full = {
            let state = run.borrow();
            // Off the CPU (in a call, to be made again, or not started);
            // or under the running thread, in one of its calls.
            let (context, in_call) = match state.threads.iter().find(|t| t.id == id) {
                Some(slot) => (&slot.context, slot.retry_eip.is_some() || (slot.in_place && !slot.own_code)),
                None => {
                    let (_, context, in_call) = state.beneath.iter().rev().find(|(t, ..)| *t == id)?;
                    (context, *in_call)
                }
            };
            self.uc.context_restore(context).ok()?;
            let full = if x64 { read_full(self.uc) } else { read_full32(self.uc) };
            let _ = self.uc.context_restore(&current);
            (full, in_call)
        };
        let (mut full, in_call) = full;
        if in_call {
            let uc = &*self.uc;
            memory::at_call_return(&mut full, x64, false, &mut |at| {
                let mut bytes = [0u8; 8];
                let length = if x64 { 8 } else { 4 };
                uc.mem_read(at, &mut bytes[..length]).ok()?;
                Some(u64::from_le_bytes(bytes))
            });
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
            // Every CPU of the process looks (`emulate`): the one asked
            // stops.
            process.space.interrupt();
        }
    }

    fn park_in_call(&mut self) {
        let Some(run) = self.run else { return };
        let (id, x64, parallel) = {
            let state = run.borrow();
            (running_thread(&state), state.x64, state.process.parallel)
        };
        // (Taking turns, a thread waiting is off the CPU or under the
        // running one, where `thread_registers` reads it.)
        if !parallel || super::suspend::parked(id).is_some() {
            return;
        }
        let mut full = if x64 { read_full(self.uc) } else { read_full32(self.uc) };
        let uc = &*self.uc;
        memory::at_call_return(&mut full, x64, false, &mut |at| {
            let mut bytes = [0u8; 8];
            let length = if x64 { 8 } else { 4 };
            uc.mem_read(at, &mut bytes[..length]).ok()?;
            Some(u64::from_le_bytes(bytes))
        });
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
