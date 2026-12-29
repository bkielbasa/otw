//! Calls into guest code from system calls: nested levels, callbacks, threads' slots and stacks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A system call at `thunk`, with the stack pointer at `sp`, from a thread
/// that has left its innermost callback level without returning from it
/// (`levels::left_level`: CoreCLR going on after a catch from inside the
/// exception handler OTW called, a `longjmp` out of a window procedure).
/// That level ends (its emulation runs on to the sentinel), and so does
/// every level the thread has left, as for an exception's resume: the
/// call is then made again, with these registers, in the level the thread
/// is in. Left counted inside the level, the thread could never again
/// come off the CPU at its top level (#459), and each level it leaves so
/// would stay on its host stack and in the engine's count of nested runs
/// for as long as the thread lives (CoreCLR leaves one per exception it
/// catches). True when the level ends. `sp` is whole: a 64-bit program's
/// stack may be above 4 GiB (#2059).
pub(super) fn leave_left_levels(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, thunk: u64, sp: u64) -> bool {
    let (boundary, tib, x64) = {
        let s = state.borrow();
        let Some(&boundary) = s.levels.last() else { return false };
        if s.resume.is_some() || sp < boundary {
            return false;
        }
        (boundary, current_tib(&s), s.x64)
    };
    let read = |at: u32, wide: bool| {
        let mut bytes = [0u8; 8];
        let n = if wide { 8 } else { 4 };
        uc.mem_read(u64::from(at), &mut bytes[..n]).ok().map(|_| u64::from_le_bytes(bytes))
    };
    // NT_TIB's StackBase and StackLimit.
    let (Some(base), Some(limit)) = (if x64 { (read(tib + 8, true), read(tib + 0x10, true)) } else { (read(tib + 4, false), read(tib + 8, false)) }) else {
        return false;
    };
    if !super::levels::left_level(Some(boundary), sp, limit, base) {
        return false;
    }
    let resume = if x64 {
        let mut full = read_full(uc);
        full.rip = thunk;
        let resume = memory::Resume { eip: thunk as u32, esp: full.gpr[4] as u32, ebp: full.gpr[5] as u32, regs: None, eflags: None };
        state.borrow_mut().resume_full = Some(full);
        resume
    } else {
        let reg = |register: Reg| uc.reg_read(register).unwrap_or(0) as u32;
        memory::Resume {
            eip: thunk as u32,
            esp: sp as u32,
            ebp: reg(Reg::EBP),
            regs: Some([reg(Reg::EAX), reg(Reg::EBX), reg(Reg::ECX), reg(Reg::EDX), reg(Reg::ESI), reg(Reg::EDI)]),
            eflags: None,
        }
    };
    {
        let mut s = state.borrow_mut();
        if std::env::var_os("OTW_TRACE_THREADS").is_some() || std::env::var_os("OTW_TRACE_EH").is_some() {
            let thread = s.running.last().copied().unwrap_or_else(|| s.process.first_thread());
            eprintln!("[thread] {thread} left its callback levels {:x?} at sp {sp:#x} (#459): they end, the call at {thunk:#x} is made again", s.levels);
        }
        s.resume = Some(resume);
    }
    // Finish just this level, as for a resume that belongs further out.
    let _ = uc.reg_write(Reg::EIP, u64::from(SENTINEL_BASE));
    true
}

/// Whether a resume target lies in the stack region of the innermost
/// running level (the main program when no callback is active).
pub(super) fn resume_belongs_here(state: &RunState<'_>, resume: &memory::Resume) -> bool {
    match state.levels.last() {
        Some(boundary) => resume_sp(state, resume) < *boundary,
        None => true,
    }
}

/// A pending resume's stack pointer: a 64-bit one's whole, from the
/// registers it puts back (`Resume::esp` is its low half; the stack may be
/// above 4 GiB, #2059), a 32-bit one's ESP.
pub(super) fn resume_sp(state: &RunState<'_>, resume: &memory::Resume) -> u64 {
    match &state.resume_full {
        Some(full) if state.x64 => full.gpr[4],
        _ => u64::from(resume.esp),
    }
}

/// As [`left_callback`] for a 64-bit callback: every register, the
/// sentinel as the instruction pointer. `rsp` is whole (#2059).
pub(super) fn left_callback64(uc: &Unicorn<'_, ()>, rsp: u64) -> Option<(memory::Resume, Option<memory::FullRegisters>)> {
    let full = read_full(uc);
    (full.gpr[4] > rsp).then(|| {
        let resume = memory::Resume { eip: SENTINEL_BASE, esp: full.gpr[4] as u32, ebp: full.gpr[5] as u32, regs: None, eflags: None };
        (resume, Some(full))
    })
}

pub(super) struct UnicornGuestMemory<'u, 'uc, 's, 'a> {
    pub(super) uc: &'u mut Unicorn<'uc, ()>,
    pub(super) run: Option<&'s Rc<RefCell<RunState<'a>>>>,
}

/// Registers preserved around a synchronous guest callback.
const SAVED_REGISTERS: [Reg; 10] = [
    Reg::EAX,
    Reg::EBX,
    Reg::ECX,
    Reg::EDX,
    Reg::ESI,
    Reg::EDI,
    Reg::EBP,
    Reg::ESP,
    Reg::EIP,
    Reg::EFLAGS,
];

/// Registers preserved around a synchronous guest callback in a 64-bit
/// process.
const SAVED_REGISTERS_64: [Reg; 18] = [
    Reg::RAX,
    Reg::RBX,
    Reg::RCX,
    Reg::RDX,
    Reg::RSI,
    Reg::RDI,
    Reg::RBP,
    Reg::RSP,
    Reg::RIP,
    Reg::EFLAGS,
    Reg::R8,
    Reg::R9,
    Reg::R10,
    Reg::R11,
    Reg::R12,
    Reg::R13,
    Reg::R14,
    Reg::R15,
];

/// Where the program continues when a 32-bit callback that started at
/// stack pointer `esp` stopped at the sentinel with its stack pointer above
/// that: it returned from an outer callback, not this one.
pub(super) fn left_callback(uc: &Unicorn<'_, ()>, esp: u32) -> Option<memory::Resume> {
    let reg = |register: Reg| uc.reg_read(register).unwrap_or(0) as u32;
    let now = reg(Reg::ESP);
    (now > esp).then(|| memory::Resume {
        eip: SENTINEL_BASE,
        esp: now,
        ebp: reg(Reg::EBP),
        regs: Some([reg(Reg::EAX), reg(Reg::EBX), reg(Reg::ECX), reg(Reg::EDX), reg(Reg::ESI), reg(Reg::EDI)]),
        eflags: None,
    })
}

/// Where a 64-bit callback's frame goes below the stack pointer `rsp` it
/// is called at (whole: above 4 GiB too, #2059): a gap, the return address
/// and the home area with the stack arguments, RSP 8 off 16-byte alignment
/// at entry as the x64 convention has it.
pub(super) fn call_frame64(rsp: u64, args: usize) -> u64 {
    let slots = args.max(4) as u64;
    (rsp.wrapping_sub(0x80 + 8 * (slots + 1)) & !0xF).wrapping_sub(8)
}

/// Deepest Rust-to-guest callback nesting. Unicorn itself allows 64 levels.
const MAX_CALLBACK_DEPTH: usize = 48;

impl UnicornGuestMemory<'_, '_, '_, '_> {
    /// A free range of `size` bytes from `preferred` up (or from 256 MiB
    /// at 64 KiB granularity), below the address space's limit.
    pub(super) fn find_free(&self, preferred: u32, size: u64) -> Option<u64> {
        const GRANULE: u64 = 0x1_0000;
        let run = self.run?;
        let (x64, large) = (run.borrow().x64, run.borrow().large_address_aware);
        let limit = memory::user_end(x64, large);
        let regions = run.borrow().process.space.ranges();
        let free = |start: u64| {
            start >= GRANULE
                && start + size <= limit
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
        if !pooled && large {
            // A large-address-aware 32-bit process: below the thunks
            // first, then its upper 2 GiB (#250).
            return scan((preferred as u64).max(0x1000_0000), THUNK_BASE as u64)
                .or_else(|| scan((preferred as u64).max(memory::LARGE_ADDRESS_START), limit))
                .or_else(|| scan(memory::LARGE_ADDRESS_START, limit));
        }
        if !pooled {
            return scan((preferred as u64).max(0x1000_0000), limit);
        }
        // A 64-bit process: memory from elsewhere in its window below the
        // pool, the rest in the pool (then anywhere).
        let separate = (memory::SEPARATE_BASE as u64..POOL_START).contains(&(preferred as u64));
        if separate {
            if let Some(start) = scan(preferred as u64, POOL_START) {
                return Some(start);
            }
        }
        scan((preferred as u64).max(POOL_START), limit)
            .or_else(|| scan(POOL_START, limit))
            .or_else(|| scan(0x1000_0000, limit))
    }

    /// Run guest code synchronously: arguments as the process's calling
    /// convention passes them, a sentinel return address, every register
    /// restored afterwards. Returns RAX (EAX in a 32-bit process).
    pub(super) fn call_guest_full(&mut self, func: u64, args: &[u64], ebp: Option<u32>, ecx: Option<u32>) -> Option<u64> {
        let run = self.run?;
        // A function of 0 is called all the same: the fetch from 0 is an
        // access violation in the program's context, which its handlers
        // see, as on Windows (#543). (Skipping the call hid the bug that
        // made it, #482.)
        {
            let state = run.borrow();
            if state.exit_code.is_some()
                || state.error.is_some()
                || state.resume.is_some()
                || state.callback_depth >= MAX_CALLBACK_DEPTH
            {
                return None;
            }
        }
        let x64 = run.borrow().x64;
        let registers: &[Reg] = if x64 { &SAVED_REGISTERS_64 } else { &SAVED_REGISTERS };
        let mut saved = vec![0u64; registers.len()];
        for (slot, register) in registers.iter().enumerate() {
            saved[slot] = self.uc.reg_read(*register).ok()?;
        }
        // RSP whole in a 64-bit process: its stack may be above 4 GiB
        // (#2059); ESP in a 32-bit one.
        let sp = if x64 { saved[7] } else { saved[7] & 0xFFFF_FFFF };
        let esp = sp as u32;
        if x64 {
            // The x64 convention: RCX, RDX, R8, R9, then the stack above a
            // 32-byte home area; RSP is 8 off 16-byte alignment at entry.
            let frame = call_frame64(sp, args.len());
            let slots = args.len().max(4);
            let mut bytes = vec![0u8; 8 * (slots + 1)];
            bytes[..8].copy_from_slice(&(SENTINEL_BASE as u64).to_le_bytes());
            for (index, arg) in args.iter().enumerate().skip(4) {
                bytes[8 + index * 8..16 + index * 8].copy_from_slice(&arg.to_le_bytes());
            }
            self.uc.mem_write(frame, &bytes).ok()?;
            self.uc.reg_write(Reg::RSP, frame).ok()?;
            for (register, arg) in [Reg::RCX, Reg::RDX, Reg::R8, Reg::R9].iter().zip(args) {
                self.uc.reg_write(*register, *arg).ok()?;
            }
        } else {
            // Leave a gap so the interrupted frame's locals are never touched.
            let frame = (esp.wrapping_sub(0x80 + 4 * (args.len() as u32 + 1))) & !0xF;
            let mut bytes = Vec::with_capacity(4 * (args.len() + 1));
            bytes.extend_from_slice(&SENTINEL_BASE.to_le_bytes());
            for arg in args {
                bytes.extend_from_slice(&(*arg as u32).to_le_bytes());
            }
            self.uc.mem_write(frame as u64, &bytes).ok()?;
            self.uc.reg_write(Reg::ESP, frame as u64).ok()?;
        }
        if let Some(ebp) = ebp {
            self.uc.reg_write(Reg::EBP, ebp as u64).ok()?;
        }
        if let Some(ecx) = ecx {
            self.uc.reg_write(Reg::ECX, ecx as u64).ok()?;
        }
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
        let eax = if x64 { self.uc.reg_read(Reg::RAX).unwrap_or(0) } else { self.uc.reg_read(Reg::EAX).unwrap_or(0) & 0xFFFF_FFFF };
        // Did the program leave this level on its own (not for a pending
        // resume, which leaves it at the sentinel too)?
        let left = if result.is_err() || run.borrow().resume.is_some() {
            None
        } else if x64 {
            left_callback64(self.uc, sp)
        } else {
            left_callback(self.uc, esp).map(|resume| (resume, None))
        };
        for (slot, register) in registers.iter().enumerate() {
            let _ = self.uc.reg_write(*register, saved[slot]);
        }
        if let Some((resume, full)) = left {
            // The program jumped out of this callback (a longjmp past it,
            // as MSVC's SE translator guard does; CoreCLR resuming after a
            // catch with its own context restore, #437) and then returned
            // from an outer one: that one returns, with these registers.
            let mut state = run.borrow_mut();
            state.resume = Some(resume);
            state.resume_full = full;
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
            // A pending resume belongs to an outer level: unwind out.
            return None;
        }
        Some(eax)
    }

    /// A thread of a 64-bit process: its TEB through the GS base, the
    /// parameter in RCX, returning to the thread-end thunk.
    pub(super) fn create_thread64(&mut self, entry: u32, param: u32, stack: u32, top: u32, teb: u32) -> Option<u32> {
        let run = self.run?;
        let process = run.borrow().process.clone();
        let subsystem = run.borrow().subsystem.clone();
        let id = process.new_thread_id(subsystem.as_ref());
        process.has_stack(id, stack, top - stack);
        let pid = subsystem.as_ref().map_or(1, |calls| calls.process_id());
        let thread_return = run.borrow().thread_return;
        let mut current = self.uc.context_alloc().ok()?;
        self.uc.context_save(&mut current).ok()?;
        init_teb64(self.uc, teb, top, stack, pid, id).ok()?;
        let templates = process.templates();
        install_tls(self.uc, run, &templates, teb, true).ok()?;
        let rsp = ((top - 0x40) & !0xF) - 8;
        self.uc.mem_write(rsp as u64, &(thread_return as u64).to_le_bytes()).ok()?;
        if process.parallel {
            // A CPU and a host thread of its own.
            self.uc.context_restore(&current).ok()?;
            process.tibs().push((id, teb));
            return spawn_worker(run, WorkerStart { id, entry, param, sp: rsp, teb, gdt: 0 }).then_some(id);
        }
        for register in SAVED_REGISTERS_64 {
            self.uc.reg_write(register, 0).ok()?;
        }
        for (register, value) in [(Reg::RSP, rsp as u64), (Reg::RIP, entry as u64), (Reg::RCX, param as u64), (Reg::EFLAGS, 0x202)] {
            self.uc.reg_write(register, value).ok()?;
        }
        start_floating_point(self.uc).ok()?;
        let mut context = self.uc.context_alloc().ok()?;
        self.uc.context_save(&mut context).ok()?;
        self.uc.context_restore(&current).ok()?;
        process.tibs().push((id, teb));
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
}

impl UnicornGuestMemory<'_, '_, '_, '_> {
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
        let _ = self.uc.mem_write((GDT_BASE + FS_SELECTOR) as u64, &fs_descriptor(tib));
        let _ = self.uc.context_restore(&slot.context);
        let x64 = run.borrow().x64;
        let begin = slot.retry_eip.map(u64::from).unwrap_or_else(|| program_counter(self.uc, x64));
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
                state.threads.push(ThreadSlot { id, context, levels, callback_depth: depth, retry_eip: None, host: Some(host), in_place: true, own_code });
                ThreadRun::Waiting
            }
            Some(ThreadSignal::Suspend) => {
                let retry = run.borrow().yield_eip;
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
                    retry_eip: Some(retry),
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
                    if std::env::var_os("OTW_TRACE_FAULTS").is_some() {
                        let rip = self.uc.pc_read().unwrap_or(0);
                        let mut bytes = [0u8; 16];
                        let _ = self.uc.mem_read(rip, &mut bytes);
                        let reg = |r| self.uc.reg_read(r).unwrap_or(0);
                        let [ax, cx, dx] = if engine_x64(self.uc) { [Reg::RAX, Reg::RCX, Reg::RDX] } else { [Reg::EAX, Reg::ECX, Reg::EDX] };
                        eprintln!(
                            "[eh] thread {id}: {error:?} at {rip:#x}: {bytes:02x?} rax={:#x} rcx={:#x} rdx={:#x} rsp={:#x}, stack: {}",
                            reg(ax), reg(cx), reg(dx), stack_pointer(self.uc), stack_returns(self.uc)
                        );
                    }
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
        let _ = self.uc.mem_write((GDT_BASE + FS_SELECTOR) as u64, &fs_descriptor(outer_tib));
        if let Some(current) = current {
            let _ = self.uc.context_restore(&current);
        }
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

/// A host stack for a thread of the process `run` (#489): on it the
/// thread's code runs from where it is told to go on (`StrandLink::begin`)
/// until it comes off the CPU at its top level (it parks, and is told
/// where to go on when it is next run) or ends (the stack ends).
fn thread_stack(uc: &Unicorn<'_, ()>, run: &Rc<RefCell<RunState<'_>>>) -> Option<Box<HostStack>> {
    let link = Rc::new(StrandLink::default());
    let engine = uc.get_handle() as usize;
    let body = {
        let link = link.clone();
        // SAFETY: only the lifetime changes. The run state (and the
        // engine) outlive every host stack: `drain_strands` ends them
        // before the process goes, and one it cannot end is leaked with
        // this reference, which then keeps the state for good.
        let run: Rc<RefCell<RunState<'static>>> = unsafe { std::mem::transmute(run.clone()) };
        move |me: super::strand::Handle| {
            // SAFETY: the process's engine, open while its threads run; a
            // wrapper made so does not close it.
            let Ok(mut uc) = (unsafe { Unicorn::from_handle(engine as *mut _) }) else {
                link.result.set(Some(Err(uc_error::HANDLE)));
                return;
            };
            while !link.die.get() {
                let result = emulate(&mut uc, &run, link.begin.get(), THREAD_STOP, 0, 0);
                link.result.set(Some(result));
                let again = {
                    let state = run.borrow();
                    matches!(state.thread_signal, Some(ThreadSignal::Suspend)) && state.exit_code.is_none() && state.error.is_none()
                };
                if !again {
                    break;
                }
                me.park();
            }
        }
    };
    // SAFETY: see `run` above.
    unsafe { HostStack::new(link, Box::new(body)) }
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
                let mut memory = UnicornGuestMemory { uc, run: Some(state) };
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

/// A program's memory, read for the subsystem: the buffer is made only if
/// a program may have it (`sized`), and Unicorn checks every page before
/// it copies. A length the program got wrong, gigabytes, fails the read
/// here as on bare metal (`memory::range_usable`), instead of Linux
/// promising the buffer (#348).
pub(crate) fn read_guest(uc: &Unicorn<'_, ()>, va: u64, len: usize) -> Option<Vec<u8>> {
    let mut bytes = super::sized::zeroed(len)?;
    uc.mem_read(va, &mut bytes).ok()?;
    Some(bytes)
}

impl UnicornGuestMemory<'_, '_, '_, '_> {
    /// `bytes` written at `va` for the program, past the CPU's TLB: a
    /// write of watched memory all the same (#2571).
    pub(super) fn write_noted(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.uc.mem_write(va, bytes).ok()?;
        // (A caller changing the CPU's state meanwhile writes the thread's
        // own block, as in `behind`.)
        if let Some(Ok(state)) = self.run.map(|run| run.try_borrow()) {
            state.process.space.note_write(va, bytes.len());
        }
        Some(())
    }

    /// The process's address space and this CPU's place in it.
    pub(super) fn space(&self) -> Option<(Arc<AddressSpace>, crate::space::Cursor)> {
        let state = self.run?.borrow();
        Some((state.process.space.clone(), state.cursor?))
    }

    /// This CPU's mappings brought up to date (`keep_up`).
    pub(super) fn keep_up(&mut self) {
        if let Some(run) = self.run {
            keep_up(self.uc, run);
        }
    }
}
