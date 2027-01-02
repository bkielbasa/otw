//! Calls into ARM64 guest code from the system, running a thread's slot and draining the strands.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where an ARM64 callback's frame goes below the stack pointer `sp` it is
/// called at (whole: above 4 GiB too, #2059): a gap and the arguments past
/// the eighth, 16-byte aligned.
pub(super) fn arm64_call_frame(sp: u64, args: usize) -> u64 {
    let stack_bytes = (args.saturating_sub(8) as u64 * 8 + 15) & !15;
    sp.wrapping_sub(0x80 + stack_bytes) & !0xF
}

pub(super) struct HookEntry<'a> {
    pub(super) run: Rc<RefCell<RunState<'a>>>,
    pub(super) _hold: super::lock::Hold,
    pub(super) flags: Arc<super::space::CpuFlags>,
    /// The CPU's engine, stopped on the way out if a stop came meanwhile.
    pub(super) engine: usize,
}

impl<'a> HookEntry<'a> {
    pub(super) fn new(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'a>>>, lock: &Arc<BigLock>) -> Self {
        let flags = state.borrow().flags.clone();
        flags.in_guest.store(false, Ordering::SeqCst);
        sync_space(uc, state);
        let hold = super::lock::Hold::new(lock);
        sync_space(uc, state);
        refresh_shared_clock(state);
        Self { run: state.clone(), _hold: hold, flags, engine: uc.get_handle() as usize }
    }
}

impl Drop for HookEntry<'_> {
    fn drop(&mut self) {
        // Unmaps other threads made while the call had given the lock up
        // are applied before guest code runs on (as `cpu::HookEntry`,
        // #416).
        if behind(&self.run) {
            // SAFETY: the hook's own engine, open while its hook runs; the
            // wrapper made here does not close it (`from_handle`).
            if let Ok(mut uc) = unsafe { Unicorn::from_handle(self.engine as *mut _) } {
                sync_space(&mut uc, &self.run);
            }
        }
        refresh_shared_clock(&self.run);
        self.flags.back_to_guest(self.engine);
    }
}

pub(super) struct Arm64GuestMemory<'u, 'uc, 's, 'a> {
    pub(super) uc: &'u mut Unicorn<'uc, ()>,
    pub(super) run: Option<&'s Rc<RefCell<RunState<'a>>>>,
}

impl Arm64GuestMemory<'_, '_, '_, '_> {
    pub(super) fn find_free(&self, preferred: u32, size: u64) -> Option<u64> {
        const GRANULE: u64 = 0x1_0000;
        const LIMIT: u64 = 0xFFFF_0000;
        let run = self.run?;
        let regions = run.borrow().process.space.ranges();
        let free = |start: u64| {
            start >= GRANULE
                && start + size <= LIMIT
                && regions.iter().all(|&(begin, end)| start + size <= begin || start > end)
        };
        let start = (preferred as u64) & !(PAGE_SIZE as u64 - 1);
        if free(start) {
            return Some(start);
        }
        let scan = |from: u64, to: u64| {
            let mut start = (from + GRANULE - 1) & !(GRANULE - 1);
            while start + size <= to && !free(start) {
                start += GRANULE;
            }
            (start + size <= to && free(start)).then_some(start)
        };
        let pooled = run.borrow().process.space.in_pool(POOL_START, 1);
        if !pooled {
            return scan((preferred as u64).max(0x1000_0000), LIMIT);
        }
        let separate = (memory::SEPARATE_BASE as u64..POOL_START).contains(&(preferred as u64));
        if separate {
            if let Some(start) = scan(preferred as u64, POOL_START) {
                return Some(start);
            }
        }
        scan((preferred as u64).max(POOL_START), LIMIT)
            .or_else(|| scan(POOL_START, LIMIT))
            .or_else(|| scan(0x1000_0000, LIMIT))
    }

    pub(super) fn call_guest_full(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.call_guest_vector(func, args, &[]).map(|(x0, _)| x0)
    }

    /// A call with floating-point arguments in V0-V7 (`floats`, their
    /// bits in each register's low 64) besides the integer ones: X0 and
    /// the low 64 bits of V0 it returned.
    pub(super) fn call_guest_vector(&mut self, func: u64, args: &[u64], floats: &[u64]) -> Option<(u64, u64)> {
        let run = self.run?;
        if floats.len() > 8 {
            return None;
        }
        // A function of 0 is called all the same: an access violation the
        // program's handlers see (#543).
        {
            let state = run.borrow();
            if state.exit_code.is_some()
                || state.error.is_some()
                || state.resume.is_some()
                || state.callback_depth >= MAX_CALLBACK_DEPTH
                // (The thread is on its way out: it runs nothing more.)
                || terminated_here(&state).is_some()
            {
                return None;
            }
        }
        let mut saved = read_full(self.uc);
        // SP whole: the stack may be above 4 GiB (#2059).
        let sp = saved.arm64_sp;
        let stack_slots = args.len().saturating_sub(8);
        let frame = arm64_call_frame(sp, args.len());
        if stack_slots > 0 {
            let mut bytes = vec![0u8; stack_slots * 8];
            for (index, arg) in args.iter().skip(8).enumerate() {
                bytes[index * 8..index * 8 + 8].copy_from_slice(&arg.to_le_bytes());
            }
            self.uc.mem_write(frame, &bytes).ok()?;
        }
        // The caller's frame record under the level's boundary: an
        // exception walk out of the callback goes on at the caller's
        // return address from there (#560). (The callback starts with the
        // caller's other registers, X19-X29 among them, as they are.)
        let record = super::levels::arm64_level_record(sp);
        self.uc.mem_write(record, &super::levels::arm64_level_record_bytes(&saved)).ok()?;
        self.uc.reg_write(Reg::SP, frame).ok()?;
        for (index, arg) in args.iter().take(8).enumerate() {
            self.uc.reg_write(X_REGS[index], *arg).ok()?;
        }
        for (index, bits) in floats.iter().enumerate() {
            let mut value = [0u8; 16];
            value[..8].copy_from_slice(&bits.to_le_bytes());
            self.uc.reg_write_long(Q_REGS[index], &value).ok()?;
        }
        self.uc.reg_write(Reg::X30, SENTINEL_BASE as u64).ok()?;
        {
            let mut state = run.borrow_mut();
            state.callback_depth += 1;
            state.levels.push(sp);
        }
        let result = emulate(self.uc, run, func, SENTINEL_BASE, 0, 0);
        {
            let mut state = run.borrow_mut();
            state.callback_depth -= 1;
            state.levels.pop();
        }
        if terminated_here(&run.borrow()).is_some() {
            // The thread ended in there (#2655): the call that made the
            // callback, its registers back, gets no answer.
            forget_resume(run);
            let teb = current_tib(&run.borrow());
            let _ = write_full(self.uc, &saved, teb);
            return None;
        }
        let x0 = self.uc.reg_read(Reg::X0).unwrap_or(0);
        let d0 = self.uc.reg_read_long(Reg::Q0).ok().and_then(|b| b.get(..8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])))).unwrap_or(0);
        // The program jumped out of this callback (CoreCLR resuming after a
        // catch with its own context restore, #437) and then returned from
        // an outer one: that one returns, with these registers.
        let left = (result.is_ok() && run.borrow().resume.is_none()).then(|| read_full(self.uc)).filter(|now| now.arm64_sp > sp);
        let teb = current_tib(&run.borrow());
        if result.is_ok() && left.is_none() && run.borrow().resume.is_none() {
            let word = |register| self.uc.reg_read(register).unwrap_or(0) as u32;
            super::levels::callback_left_arm64(&mut saved, word(Reg::FPCR), word(Reg::FPSR));
        }
        let _ = write_full(self.uc, &saved, teb);
        if let Some(mut full) = left {
            full.arm64_pc = SENTINEL_BASE as u64;
            let mut state = run.borrow_mut();
            state.resume = Some(memory::Resume { eip: SENTINEL_BASE, esp: full.arm64_sp as u32, ebp: full.arm64_x[29] as u32, regs: None, eflags: None });
            state.resume_full = Some(full);
            return None;
        }
        if let Err(error) = result {
            let mut state = run.borrow_mut();
            if state.error.is_none() && state.exit_code.is_none() {
                state.error = Some(format!("guest callback {func:#010x} failed: {error:?}"));
            }
            return None;
        }
        let state = run.borrow();
        if state.exit_code.is_some() || state.error.is_some() || state.resume.is_some() {
            return None;
        }
        Some((x0, d0))
    }
}

impl Arm64GuestMemory<'_, '_, '_, '_> {
    /// This CPU's mappings brought up to date (`keep_up`).
    pub(super) fn keep_up(&mut self) {
        if let Some(run) = self.run {
            keep_up(self.uc, run);
        }
    }
}

impl Arm64GuestMemory<'_, '_, '_, '_> {
    /// Give the thread of `slot`, which is off the CPU, the CPU until it
    /// waits again or ends. It runs on its own host stack (#489): its
    /// guest code and the calls it makes, callbacks included, are not on
    /// this one, so when it waits (wherever: at its top level, or parked
    /// in the middle of a call) this stack goes on.
    pub(super) fn run_slot(&mut self, mut slot: ThreadSlot) -> Option<ThreadRun> {
        let run = self.run?;
        let id = slot.id;
        let Some((mut current, mut host, mine)) = self.before_run(&mut slot) else {
            run.borrow_mut().threads.push(slot);
            return None;
        };
        if self.uc.context_save(&mut current).is_err() {
            slot.host = Some(host);
            let mut state = run.borrow_mut();
            state.spare_levels.push(mine);
            state.threads.push(slot);
            return None;
        }
        let (outer_levels, outer_depth, outer_tib, outer_strand, lock) = {
            let mut state = run.borrow_mut();
            let outer_id = *state.running.last().unwrap_or(&1);
            let outer_tib = state.process.tib_of(outer_id).unwrap_or(TIB_BASE);
            let levels = std::mem::replace(&mut state.levels, std::mem::take(&mut slot.levels));
            let depth = std::mem::replace(&mut state.callback_depth, slot.callback_depth);
            state.running.push(id);
            // Kept where the thread's registers can be read meanwhile.
            // (Third: whether it is in a call, which the registers of a
            // thread read meanwhile are put back to the return of.)
            let outer_own_code = std::mem::replace(&mut state.own_code, false);
            state.beneath.push((outer_id, current, !outer_own_code));
            state.own_code = slot.own_code;
            let outer_strand = state.strand.replace((host.strand.handle(), host.link.clone()));
            (levels, depth, outer_tib, outer_strand, state.process.lock.clone())
        };
        let tib = run.borrow().process.tib_of(id).unwrap_or(TIB_BASE);
        let _ = self.uc.context_restore(&slot.context);
        let _ = self.uc.reg_write(Reg::X18, tib as u64);
        let begin = slot.retry_pc.map(u64::from).unwrap_or_else(|| self.uc.reg_read(Reg::PC).unwrap_or(0));
        host.link.begin.set(begin);
        // This thread's call goes on with its own state when the other
        // parks in the middle of one of its own (which sets the
        // process's to its own and has no call's end to put it back).
        let call = lock.call_state();
        host.run(self.uc, &mine, insn_slice());
        lock.put_call_state(call);
        let in_place = host.link.in_place.replace(false);
        let result = host.link.result.take().unwrap_or(Ok(()));
        {
            let mut state = run.borrow_mut();
            state.strand = outer_strand;
            state.spare_levels.push(mine);
        }
        let signal = if in_place { None } else { run.borrow_mut().thread_signal.take() };
        let outcome = match signal {
            _ if in_place => {
                // In the middle of a call: its registers, its callback
                // levels and its host stack wait as they are.
                let Ok(mut context) = self.uc.context_alloc() else {
                    let current = run.borrow_mut().beneath.pop().map(|(_, c, _)| c)?;
                    let _ = self.uc.context_restore(&current);
                    return None;
                };
                let _ = self.uc.context_save(&mut context);
                let mut state = run.borrow_mut();
                let levels = std::mem::take(&mut state.levels);
                let depth = state.callback_depth;
                let own_code = std::mem::replace(&mut state.own_code, false);
                state.threads.push(ThreadSlot { id, context, levels, callback_depth: depth, retry_pc: None, host: Some(host), in_place: true, own_code });
                ThreadRun::Waiting
            }
            Some(ThreadSignal::Suspend) => {
                let retry = run.borrow().yield_pc;
                let Ok(mut context) = self.uc.context_alloc() else {
                    let current = run.borrow_mut().beneath.pop().map(|(_, c, _)| c)?;
                    let _ = self.uc.context_restore(&current);
                    return None;
                };
                let _ = self.uc.context_save(&mut context);
                let mut state = run.borrow_mut();
                let levels = std::mem::take(&mut state.levels);
                let depth = state.callback_depth;
                state.threads.push(ThreadSlot {
                    id,
                    context,
                    levels,
                    callback_depth: depth,
                    retry_pc: Some(retry),
                    // (Its stack ended if its process is ending.)
                    host: (!host.strand.done()).then_some(host),
                    in_place: false,
                    own_code: false,
                });
                ThreadRun::Waiting
            }
            Some(ThreadSignal::Exit(code)) => ThreadRun::Exited(code),
            None => {
                let mut state = run.borrow_mut();
                if let Err(error) = result {
                    if state.error.is_none() && state.exit_code.is_none() {
                        state.error = Some(format!("thread {id} failed: {error:?}"));
                    }
                }
                ThreadRun::Exited(0)
            }
        };
        let current = {
            let mut state = run.borrow_mut();
            state.levels = outer_levels;
            state.callback_depth = outer_depth;
            state.running.pop();
            if matches!(outcome, ThreadRun::Exited(_)) {
                state.process.tibs().retain(|(t, _)| *t != id);
            }
            let beneath = state.beneath.pop();
            state.own_code = beneath.as_ref().is_some_and(|(_, _, in_call)| !in_call);
            beneath.map(|(_, context, _)| context)
        };
        if let Some(current) = current {
            let _ = self.uc.context_restore(&current);
        }
        let _ = self.uc.reg_write(Reg::X18, outer_tib as u64);
        Some(outcome)
    }

    /// What giving a thread the CPU needs that the host may not give: a
    /// place for this thread's registers, the other's host stack (made
    /// when it first runs) and a block for this stack's engine levels.
    fn before_run(&mut self, slot: &mut ThreadSlot) -> Option<(unicorn_engine::Context, Box<HostStack>, EngineLevels)> {
        let run = self.run?;
        let current = self.uc.context_alloc().ok()?;
        let spare = run.borrow_mut().spare_levels.pop();
        let mine = match spare {
            Some(levels) => levels,
            None => EngineLevels::new()?,
        };
        let host = match slot.host.take() {
            Some(host) => host,
            None => match thread_stack(self.uc, run) {
                Some(host) => host,
                None => {
                    run.borrow_mut().spare_levels.push(mine);
                    return None;
                }
            },
        };
        Some((current, host, mine))
    }
}

/// The process ends (or is dropped): end the host stacks of its threads
/// that are off the CPU (#489). One at its top level, or never run, has
/// nothing of the thread's on it and just ends. One parked in the middle
/// of a call is given the CPU a last time: its process is ending, so its
/// wait gives way, its callbacks return and its calls end (`stopping`),
/// as those of a thread run nested used to at a process's end; every
/// frame on it is left in the ordinary way, with what it holds. Called
/// with the process's lock held, on the first thread's stack.
pub(super) fn drain_strands(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) {
    {
        let mut s = state.borrow_mut();
        if s.strand.is_some() || !s.threads.iter().any(|t| t.host.is_some()) {
            return;
        }
        // (A process dropped while it runs: it ends now.)
        if s.exit_code.is_none() && s.error.is_none() {
            s.exit_code = Some(0);
        }
        // An exception on its way out belongs to a thread that ends.
        s.resume = None;
        s.resume_full = None;
    }
    // (A thread parked again each time it is run would never end: leaked
    // after a few rounds, with a word.)
    for _ in 0..4 {
        let slots: Vec<ThreadSlot> = {
            let mut s = state.borrow_mut();
            let (with, without): (Vec<_>, Vec<_>) = std::mem::take(&mut s.threads).into_iter().partition(|t| t.host.is_some());
            s.threads = without;
            with
        };
        if slots.is_empty() {
            return;
        }
        for mut slot in slots {
            if slot.in_place {
                let mut memory = Arm64GuestMemory { uc, run: Some(state) };
                memory.run_slot(slot);
                let mut s = state.borrow_mut();
                s.thread_signal = None;
                s.resume = None;
                s.resume_full = None;
            } else if let Some(mut host) = slot.host.take() {
                host.end();
            }
        }
    }
    let left: Vec<u32> = state.borrow().threads.iter().filter(|t| t.host.is_some()).map(|t| t.id).collect();
    if !left.is_empty() {
        eprintln!("[thread] the host stacks of threads {left:?} did not end with their process: leaked");
    }
}
