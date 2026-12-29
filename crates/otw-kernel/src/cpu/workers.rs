//! Threads on CPUs of their own: parallel CPUs, their workers and what a hook entry holds.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The address DEP stopped a block at `rip` for, given the page its TLB
/// would not let run code: the block's own page (from `rip` itself) or
/// the next page, which a block starting anywhere in its page may run
/// into (Firefox's JIT code ran from 0x...f8a into a page it had just made
/// writable and runnable again). `None` for any other page.
pub(super) fn denied_target(rip: u64, denied_page: u64) -> Option<u64> {
    let page = rip & !0xFFF;
    if denied_page == page {
        Some(rip)
    } else if denied_page == page + 0x1000 {
        Some(denied_page)
    } else {
        None
    }
}

/// Whether threads run on CPUs of their own (OTW_PARALLEL_THREADS=1):
/// then locked instructions are translated as host atomics, for every CPU.
pub(crate) fn parallel_threads() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if PARALLEL_HERE.with(|on| on.get()) {
        return true;
    }
    static PARALLEL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PARALLEL.get_or_init(|| {
        let on = std::env::var_os("OTW_PARALLEL_THREADS").is_some_and(|v| v != "0");
        if on {
            unsafe extern "C" {
                fn otw_set_parallel_cpus(parallel: i32);
            }
            // SAFETY: a plain flag, set before any code is translated.
            unsafe { otw_set_parallel_cpus(1) };
        }
        on
    })
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static PARALLEL_HERE: std::cell::Cell<bool> = std::cell::Cell::new(false);
}

/// Tests: the threads of the processes made on this host thread run on
/// CPUs of their own, as with OTW_PARALLEL_THREADS=1, whatever the
/// environment says (a test run has one for all its tests).
#[cfg(any(test, feature = "testing"))]
pub fn parallel_threads_here() {
    unsafe extern "C" {
        fn otw_set_parallel_cpus(parallel: i32);
    }
    // SAFETY: a flag Unicorn reads when it translates a block; never
    // unset, as the runner leaves it set for every process.
    unsafe { otw_set_parallel_cpus(1) };
    PARALLEL_HERE.with(|on| on.set(true));
}

/// Tests: locked instructions translated as host atomics from here on
/// (`otw_set_parallel_cpus` is one flag for the whole process, read
/// whenever a block is looked up; it is never unset, as the runner
/// leaves it set for every process, `host_atomics`). Tests that hold
/// this take turns.
#[cfg(test)]
pub(crate) struct ParallelCpus(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

#[cfg(test)]
impl ParallelCpus {
    pub(crate) fn hold() -> Self {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        unsafe extern "C" {
            fn otw_set_parallel_cpus(parallel: i32);
        }
        // SAFETY: a flag Unicorn reads when it translates a block.
        unsafe { otw_set_parallel_cpus(1) };
        Self(turn)
    }
}

/// A hook entered from guest code: the CPU is in the system (not running
/// guest code) and holds the lock, and has applied other CPUs' memory
/// changes; on leaving it applies those made meanwhile and goes back to
/// guest code.
pub(super) struct HookEntry<'a> {
    pub(super) run: Rc<RefCell<RunState<'a>>>,
    /// The CPU's address space and its place in it, held here so that
    /// leaving always catches up, whatever has the run state borrowed.
    pub(super) space: Option<(Arc<super::space::AddressSpace>, super::space::Cursor)>,
    pub(super) _hold: super::lock::Hold,
    pub(super) flags: Arc<super::space::CpuFlags>,
    /// The CPU's engine, stopped on the way out if a stop came meanwhile.
    pub(super) engine: usize,
}

impl<'a> HookEntry<'a> {
    pub(super) fn new(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'a>>>, lock: &Arc<BigLock>) -> Self {
        let flags = state.borrow().flags.clone();
        flags.in_guest.store(false, Ordering::SeqCst);
        // Applying the changes needs only the address space, not the lock
        // (an unmap made while this CPU waits for the lock is applied
        // before it touches memory: unmaps are made under the lock).
        sync_space(uc, state);
        let hold = super::lock::Hold::new(lock);
        sync_space(uc, state);
        let space = {
            let state = state.borrow();
            state.cursor.map(|cursor| (state.process.space.clone(), cursor))
        };
        Self { run: state.clone(), space, _hold: hold, flags, engine: uc.get_handle() as usize }
    }
}

impl Drop for HookEntry<'_> {
    fn drop(&mut self) {
        // A call that gave the lock up in the middle (a wait, a sleep,
        // slow work) let other threads unmap memory meanwhile, and nobody
        // stopped this CPU for it (it was not running guest code then):
        // back in guest code with its old mappings, it would read and
        // write memory the program has freed, or what was there before
        // the address was given out again (#416: 32-bit Firefox's main
        // thread read a pointer to nowhere). Still under the lock, which
        // every unmap is made under. Always, and without the run state:
        // a hook leaving with the state borrowed (`behind` cannot look
        // then) must not run guest code on old mappings (#522); with
        // nothing new, `sync` only compares two positions.
        if let Some((space, mut cursor)) = self.space.take() {
            // SAFETY: the hook's own engine, open while its hook runs; the
            // wrapper made here does not close it (`from_handle`).
            if let Ok(mut uc) = unsafe { Unicorn::from_handle(self.engine as *mut _) } {
                let seen = space.changes();
                space.sync(&mut uc, &mut cursor);
                if let Ok(state) = self.run.try_borrow() {
                    state.space_seen.set(seen);
                }
            }
        }
        self.flags.back_to_guest(self.engine);
    }
}

/// Moves a value of the single-threaded subsystem world to a new host
/// thread, which touches it only under the process's lock.
struct SendBox<T>(T);
// SAFETY: see above; the value is only used (and dropped) with the lock.
unsafe impl<T> Send for SendBox<T> {}

impl<T> SendBox<T> {
    pub(super) fn into_inner(self) -> T {
        self.0
    }
}

/// Where a thread on a CPU of its own starts.
#[derive(Clone, Copy)]
pub(super) struct WorkerStart {
    pub(super) id: u32,
    pub(super) entry: u32,
    /// In RCX for a 64-bit thread; a 32-bit one has it on its stack.
    pub(super) param: u32,
    /// The stack pointer, a return address to the thread-end thunk at it.
    pub(super) sp: u32,
    /// The thread block: GS base (64-bit), FS base (32-bit).
    pub(super) teb: u32,
    /// A 32-bit thread's GDT (`gdt32`, FS based at `teb`).
    pub(super) gdt: u32,
}

/// Start a thread on a CPU and host thread of its own.
pub(super) fn spawn_worker(run: &Rc<RefCell<RunState<'_>>>, start: WorkerStart) -> bool {
    let id = start.id;
    let (process, recipe, dispatcher, thread_return) = {
        let state = run.borrow();
        let Some(recipe) = state.recipe.clone() else { return false };
        (state.process.clone(), recipe, state.dispatcher, state.thread_return)
    };
    let name = format!("{} t{id}", std::thread::current().name().unwrap_or("main"));
    let boxed = SendBox(recipe);
    let worker_process = process.clone();
    process.live_workers.fetch_add(1, Ordering::SeqCst);
    let spawned = std::thread::Builder::new().name(name).stack_size(64 << 20).spawn(move || {
        let recipe = boxed.into_inner();
        run_worker(worker_process, recipe, start, [dispatcher, thread_return]);
    });
    match spawned {
        Ok(handle) => {
            process.workers.lock().unwrap_or_else(|p| p.into_inner()).push(handle);
            true
        }
        Err(_) => {
            process.live_workers.fetch_sub(1, Ordering::SeqCst);
            false
        }
    }
}

/// The life of a thread on a CPU of its own.
fn run_worker(process: Arc<ProcessShared>, recipe: Rc<Recipe>, start: WorkerStart, [dispatcher, thread_return]: [u32; 2]) {
    let WorkerStart { id, entry, .. } = start;
    let x64 = recipe.x64;
    // The CPU is made without the lock (it needs only the address space).
    let made = thread_cpu(x64)
        .and_then(|mut uc| {
            let slot = process.space.install_dep(&mut uc).map_err(|error| RunError::Unicorn("keeping data from running", error))?;
            Ok((uc, slot))
        })
        .map(|(mut uc, slot)| {
            let cursor = process.space.attach(&mut uc);
            (uc, (cursor, slot))
        });
    // (On the processors it may run on, #2588.)
    let _here = crate::platform::affinity::enter(id);
    let hold = super::lock::Hold::new(&process.lock);
    let outcome = (|| -> Result<(), RunError> {
        let (mut uc, (cursor, denied_fetch)) = made?;
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        process.space.register(cursor, uc.get_handle() as usize, state.borrow().flags.clone());
        {
            let mut s = state.borrow_mut();
            s.cursor = Some(cursor);
            s.denied_fetch = denied_fetch;
            s.subsystem = Some(recipe.syscalls.clone());
            s.worker = true;
            s.x64 = x64;
            s.large_address_aware = recipe.large_address_aware;
            s.dispatcher = dispatcher;
            s.thread_return = thread_return;
            s.running = vec![id];
            s.recipe = Some(recipe.clone());
        }
        install_hooks(&mut uc, &state, &recipe.iat, recipe.syscalls.clone(), recipe.thunk_end)?;
        start_registers(&mut uc, x64, start).map_err(|error| RunError::Unicorn("initialising a thread", error))?;
        let handle = uc.get_handle() as usize;
        process.engines.lock().unwrap_or_else(|p| p.into_inner()).push(handle);
        // A thread created suspended waits to be resumed, its registers
        // at its start kept for GetThreadContext and SetThreadContext
        // (#642).
        let suspended = recipe.syscalls.thread_suspended(id);
        if suspended {
            let mut full = if x64 { read_full(&uc) } else { read_full32(&uc) };
            full.rip = entry.into();
            super::suspend::park(id, full, false);
        }
        while recipe.syscalls.thread_suspended(id) && !process.ending.load(Ordering::SeqCst) && super::terminate::code_of(id).is_none() {
            // (What other processes ask of its memory meanwhile, #1528.)
            super::emulate::serve_while_held(&mut uc, &state);
            memory::idle_wait(std::time::Duration::from_millis(5));
        }
        let mut begin: u64 = entry.into();
        if let Some(full) = suspended.then(|| super::suspend::unpark(id)).flatten() {
            let _ = if x64 { write_full(&mut uc, &full) } else { write_full32(&mut uc, &full) };
            begin = full.rip;
        }
        let result = if process.ending.load(Ordering::SeqCst) {
            Ok(())
        } else if let Some(code) = super::terminate::code_of(id) {
            // Ended by TerminateThread before it ran (#582).
            state.borrow_mut().thread_signal = Some(ThreadSignal::Exit(code));
            Ok(())
        } else {
            emulate(&mut uc, &state, begin, THREAD_STOP, 0, 0)
        };
        let signal = state.borrow_mut().thread_signal.take();
        let (exit_code, error) = {
            let s = state.borrow();
            (s.exit_code, s.error.clone())
        };
        let code = match signal {
            Some(ThreadSignal::Exit(code)) => code,
            _ => 0,
        };
        let failed = error.or_else(|| match (&result, signal, exit_code) {
            (Err(error), None, None) if !process.ending.load(Ordering::SeqCst) => Some(format!("{error:?}")),
            _ => None,
        });
        if let Some(error) = &failed {
            // A thread's unhandled fault ends its process.
            eprintln!("[thread] {id} failed: {error}");
        }
        if let Some(code) = exit_code.or(failed.map(|_| 0xC000_0005)) {
            // ExitProcess on this thread (or its fault): the process ends.
            process.exit_request.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert(code);
            process.ending.store(true, Ordering::SeqCst);
            process.space.interrupt();
        }
        {
            let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
            recipe.syscalls.thread_exited(&mut memory, id, code);
        }
        process.engines.lock().unwrap_or_else(|p| p.into_inner()).retain(|&e| e != handle);
        process.space.detach(cursor);
        process.tibs().retain(|(t, _)| *t != id);
        drop(state);
        drop(uc);
        Ok(())
    })();
    if let Err(error) = outcome {
        eprintln!("[thread] {id} could not run: {error}");
    }
    drop(recipe);
    process.live_workers.fetch_sub(1, Ordering::SeqCst);
    drop(hold);
}

/// A CPU for a thread of a 64-bit (`x64`) or 32-bit process, made as the
/// first thread's (CPUID as it shows it).
pub(super) fn thread_cpu<'a>(x64: bool) -> Result<Unicorn<'a, ()>, RunError> {
    let mut uc = Unicorn::new(Arch::X86, if x64 { Mode::MODE_64 } else { Mode::MODE_32 }).map_err(|error| RunError::Unicorn("creating a CPU", error))?;
    hide_sse42(&mut uc, x64).map_err(|error| RunError::Unicorn("hooking CPUID", error))?;
    Ok(uc)
}

/// A thread's registers on a CPU of its own, before its start routine
/// runs: a 64-bit one's TEB through the GS base and its parameter in RCX;
/// a 32-bit one's TIB through FS from its own GDT (its parameter is on
/// its stack); the x87 state a Windows thread starts with.
pub(super) fn start_registers(uc: &mut Unicorn<'_, ()>, x64: bool, start: WorkerStart) -> Result<(), uc_error> {
    if x64 {
        for (register, value) in [(Reg::GS_BASE, start.teb as u64), (Reg::RSP, start.sp as u64), (Reg::RCX, start.param as u64)] {
            uc.reg_write(register, value)?;
        }
    } else {
        load_segments32(uc, start.gdt)?;
        for (register, value) in [(Reg::ESP, start.sp), (Reg::EBP, 0)] {
            uc.reg_write(register, value as u64)?;
        }
    }
    uc.reg_write(Reg::EFLAGS, 0x202)?;
    uc.reg_write(Reg::FPTAG, 0xFFFF)?;
    uc.reg_write(Reg::MXCSR, 0x1F80)?;
    uc.reg_write(Reg::FPCW, 0x027F)
}
