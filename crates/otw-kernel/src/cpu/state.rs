//! What a process's threads share, one run's state and its view of the address space.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What the threads of a process share, each on its CPU: the address
/// space, the subsystem lock, the threads' TEBs and TLS templates, and
/// whether the process is ending.
pub(crate) struct ProcessShared {
    pub(super) lock: Arc<BigLock>,
    pub(super) space: Arc<AddressSpace>,
    /// Each thread's TEB (TIB).
    pub(super) tibs: Mutex<Vec<(u32, u32)>>,
    /// The stacks made for threads: (thread, base, size). An ended
    /// thread's goes back when the next thread is made
    /// ([`ended_stacks`](Self::ended_stacks)).
    pub(super) stacks: Mutex<Vec<(u32, u32, u32)>>,
    next_thread: AtomicU32,
    /// The first thread's id (thread ids are system-wide: the subsystem
    /// gives them out, `SystemCalls::first_thread_id`).
    pub(super) first_thread: AtomicU32,
    /// Static thread-local storage templates (`__declspec(thread)`), one
    /// per module with a TLS directory, in index order.
    pub(super) tls_templates: Mutex<crate::tls_templates::Templates>,
    /// The process ends (ExitProcess on some thread, or its first thread
    /// finished): threads on CPUs of their own stop.
    pub(super) ending: AtomicBool,
    /// The exit code a thread other than the first asked for.
    pub(super) exit_request: Mutex<Option<u32>>,
    /// The host threads of threads on CPUs of their own.
    pub(super) workers: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// Threads get CPUs (and host threads) of their own.
    pub(super) parallel: bool,
    /// Threads started on CPUs of their own that have not ended (counted
    /// from when they are started, before their CPU exists).
    pub(super) live_workers: AtomicU32,
    /// With DEP: the code OTW put in the process (the import thunks and the
    /// machine code bound to imports, the return sentinels), and memory
    /// that is never code (the first thread's stack), as [start, end).
    pub(super) code: Mutex<Vec<(u64, u64)>>,
    pub(super) data: Mutex<Vec<(u64, u64)>>,
    /// OTW_LAST_CALLS=N: each thread's last N calls, for the log when the
    /// process ends in a fault (#124).
    pub(super) recent: Mutex<Option<super::recent::Recent>>,
    /// OTW_STALL_DUMP: the stall watchdog asks the CPU for its view of
    /// the threads at its next API call.
    pub(super) dump_due: AtomicBool,
    /// The imports that are calls answered without the lock (#2372).
    pub(super) lockless: super::lockless::Table,
    /// How many arguments each import takes, asked once (#2860).
    pub(super) arg_counts: crate::arg_counts::ArgCounts,
    /// The parts of the subsystem each import's calls need not ask
    /// (#2888).
    pub(super) routes: crate::routes::Routes,
    /// Keeps KUSER_SHARED_DATA's clock fields current (#2922).
    pub(super) shared_clock: Arc<crate::shared_clock::SharedClock>,
}

impl ProcessShared {
    pub(super) fn new(parallel: bool) -> Arc<Self> {
        Arc::new(Self {
            lock: BigLock::new(),
            space: AddressSpace::new(),
            tibs: Mutex::new(Vec::new()),
            stacks: Mutex::new(Vec::new()),
            next_thread: AtomicU32::new(2),
            first_thread: AtomicU32::new(1),
            tls_templates: Mutex::new(crate::tls_templates::Templates::new()),
            ending: AtomicBool::new(false),
            exit_request: Mutex::new(None),
            workers: Mutex::new(Vec::new()),
            parallel,
            live_workers: AtomicU32::new(0),
            code: Mutex::new(Vec::new()),
            data: Mutex::new(Vec::new()),
            recent: Mutex::new(super::recent::Recent::from_env()),
            dump_due: AtomicBool::new(false),
            lockless: super::lockless::Table::default(),
            arg_counts: crate::arg_counts::ArgCounts::new(),
            routes: crate::routes::Routes::new(),
            shared_clock: crate::shared_clock::SharedClock::new(),
        })
    }

    pub(super) fn tibs(&self) -> std::sync::MutexGuard<'_, Vec<(u32, u32)>> {
        self.tibs.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Thread `id` has the stack of `size` bytes at `base`.
    pub(super) fn has_stack(&self, id: u32, base: u32, size: u32) {
        self.stacks.lock().unwrap_or_else(|p| p.into_inner()).push((id, base, size));
    }

    /// The stacks (base, size) of threads that have ended (or were not
    /// made after all), forgotten here: to be unmapped. They stayed, and
    /// with a header's reserve of megabytes a 32-bit program that starts
    /// and ends threads would run out of addresses (#2587).
    pub(super) fn ended_stacks(&self) -> Vec<(u32, u32)> {
        let tibs = self.tibs();
        let mut stacks = self.stacks.lock().unwrap_or_else(|p| p.into_inner());
        let ended = stacks.iter().filter(|s| !tibs.iter().any(|t| t.0 == s.0)).map(|s| (s.1, s.2)).collect();
        stacks.retain(|s| tibs.iter().any(|t| t.0 == s.0));
        ended
    }

    pub(super) fn templates(&self) -> Vec<Vec<u8>> {
        self.tls_templates.lock().unwrap_or_else(|p| p.into_inner()).list().to_vec()
    }

    pub(super) fn first_thread(&self) -> u32 {
        self.first_thread.load(Ordering::SeqCst)
    }

    /// An id for a new thread: the subsystem's, else the next of this
    /// process's own count.
    pub(super) fn new_thread_id(&self, subsystem: Option<&Rc<dyn SystemCalls>>) -> u32 {
        let local = self.next_thread.fetch_add(1, Ordering::SeqCst);
        subsystem.map_or(local, |calls| calls.new_thread_id(local))
    }

    pub(super) fn tib_of(&self, id: u32) -> Option<u32> {
        self.tibs().iter().find(|(t, _)| *t == id).map(|(_, b)| *b)
    }

    /// End the process: stop the other CPUs and wait for their host
    /// threads (without the lock, which they need to finish).
    pub(super) fn end(&self) {
        self.ending.store(true, Ordering::SeqCst);
        // With each CPU's own flag, not by its engine's stop request alone:
        // a CPU between two runs (its thread just let go from a suspension,
        // past its look at `ending`) forgets the request as it starts the
        // next one, and code with no calls in it ran on for good (#2893).
        self.space.interrupt();
        let workers: Vec<_> = std::mem::take(&mut *self.workers.lock().unwrap_or_else(|p| p.into_inner()));
        super::lock::unlocked(|| {
            for worker in workers {
                let _ = worker.join();
            }
        });
    }
}

pub(super) struct RunState<'a> {
    /// What the process's threads share.
    pub(super) process: Arc<ProcessShared>,
    /// This CPU's place in the address space's change log.
    pub(super) cursor: Option<Cursor>,
    /// The address space's change count when this CPU last applied the
    /// changes (`sync_space`): while it is the same, the CPU's mappings
    /// are the process's.
    pub(super) space_seen: std::cell::Cell<usize>,
    /// This CPU runs one thread on a host thread of its own.
    pub(super) worker: bool,
    /// How to make a CPU for another thread.
    pub(super) recipe: Option<Rc<Recipe>>,
    /// This CPU's flags for address-space barriers.
    pub(super) flags: Arc<super::space::CpuFlags>,
    pub(super) exit_code: Option<u32>,
    pub(super) api_calls: usize,
    pub(super) error: Option<String>,
    /// Called by message APIs so the host window system can pump its event
    /// queue into the guest message queue. The flag allows a short wait.
    pub(super) pump: Option<Box<dyn FnMut(bool) + 'a>>,
    /// Depth of synchronous Rust-to-guest callbacks currently running.
    pub(super) callback_depth: usize,
    /// ESP of the code that started each nested callback level, innermost
    /// last. Code running at a level has its stack below that value. RSP
    /// whole in a 64-bit process, whose stack may be above 4 GiB (#2059).
    pub(super) levels: Vec<u64>,
    /// A pending exception-handling transfer of control.
    pub(super) resume: Option<memory::Resume>,
    /// All registers to set with `resume` (64-bit exception handling).
    pub(super) resume_full: Option<memory::FullRegisters>,
    /// A CPU fault that stopped emulation and has yet to be raised as an
    /// exception in the guest.
    pub(super) fault: Option<Fault>,
    /// Where this CPU's TLB hook leaves a denied fetch (DEP), and who says
    /// what is code.
    pub(super) denied_fetch: Option<Arc<AtomicU64>>,
    pub(super) subsystem: Option<Rc<dyn SystemCalls>>,
    /// Guest address of the Rust-backed user-mode exception dispatcher.
    pub(super) dispatcher: u32,
    /// The process may give up the CPU while it waits for messages
    /// (several programs share the desktop).
    pub(super) can_yield: bool,
    /// A message wait asked to yield; the thunk hook rewinds the call.
    pub(super) yielding: bool,
    /// Emulation stopped at a message wait and resumes there.
    pub(super) yielded: bool,
    /// The API thunk to call again when a yielded program resumes.
    pub(super) yield_eip: u32,
    /// Threads that are off the CPU.
    pub(super) threads: Vec<ThreadSlot>,
    /// Threads on the CPU, the first thread first: each runs nested inside
    /// a wait of the one before it.
    pub(super) running: Vec<u32>,
    /// The registers of the threads under the running one (`running`
    /// less its last), each kept where it let the next one run: in one of
    /// its calls (#508: a crash dump shows them).
    pub(super) beneath: Vec<(u32, unicorn_engine::Context, bool)>,
    /// The running thread was stopped in its own code (its time slice
    /// ran out, #1107), not in a call: where its registers say it is.
    pub(super) own_code: bool,
    /// The running thread is to come off the CPU after its current call.
    pub(super) thread_signal: Option<ThreadSignal>,
    /// The host stack the running thread's calls are on (#489), with its
    /// link to the thread that gave it the CPU. None: the host thread's
    /// own stack (the first thread; a thread on a CPU of its own).
    pub(super) strand: Option<(super::strand::Handle, Rc<StrandLink>)>,
    /// Blocks for Unicorn's levels of a stack that gave the CPU to
    /// another, to use again.
    pub(super) spare_levels: Vec<EngineLevels>,
    /// The thunk start routines return to.
    pub(super) thread_return: u32,
    /// A 64-bit process: the x64 calling convention, GS-based TEBs.
    pub(super) x64: bool,
    /// A 32-bit process whose image is large address aware: 4 GiB, as
    /// under WOW64 (#250).
    pub(super) large_address_aware: bool,
    /// Memory mapped with `map_shared`: its bytes, size and low alias, by
    /// address.
    pub(super) shared_buffers: std::collections::HashMap<u64, (u64, Option<u32>)>,
    /// Views of sections, by address: the section's memory and the size.
    pub(super) section_views: std::collections::HashMap<u32, u64>,
    /// A 32-bit CPU that interprets its code (`OTW_X86EMU`, #1323).
    pub(super) interpreter: Option<Rc<super::interpret::Interpreter>>,
    /// This engine's hooks of the debug registers' execute breakpoints
    /// (#1106).
    pub(super) breakpoints: super::hwbreak::Hooks,
    /// The thread went on with the trap flag set, or a service call was
    /// made under it: if a call ends before the engine reports the step,
    /// the step is raised where the call returns (`debug_trap::call_done`,
    /// #2301).
    pub(super) stepping: bool,
    /// The thunk the last `syscall` went to, and `api_calls` then.
    pub(super) service_at: (u64, usize),
}

impl<'a> RunState<'a> {
    pub(super) fn new(process: Arc<ProcessShared>) -> Self {
        Self {
            process,
            cursor: None,
            space_seen: std::cell::Cell::new(0),
            worker: false,
            recipe: None,
            flags: Arc::new(super::space::CpuFlags::default()),
            exit_code: None,
            api_calls: 0,
            error: None,
            pump: None,
            callback_depth: 0,
            levels: Vec::new(),
            resume: None,
            resume_full: None,
            fault: None,
            denied_fetch: None,
            subsystem: None,
            dispatcher: 0,
            can_yield: false,
            yielding: false,
            yielded: false,
            yield_eip: 0,
            threads: Vec::new(),
            running: Vec::new(),
            beneath: Vec::new(),
            own_code: false,
            thread_signal: None,
            strand: None,
            spare_levels: Vec::new(),
            thread_return: 0,
            x64: false,
            large_address_aware: false,
            shared_buffers: std::collections::HashMap::new(),
            section_views: std::collections::HashMap::new(),
            interpreter: None,
            breakpoints: Default::default(),
            stepping: false,
            service_at: (0, 0),
        }
    }
}

pub(super) fn space_generation(state: &Rc<RefCell<RunState<'_>>>) -> u64 {
    state.borrow().process.space.generation()
}

/// DEP: code was to run at `address`, where it may not yet. Let it, in
/// the whole run of pages around it that are code, if it is code: OTW's
/// own (thunks, bound machine code, sentinels), or what the subsystem
/// says is (an image's code sections, memory the program made
/// executable); memory the subsystem does not describe is code too but
/// for the first thread's stack. False for data: an access violation.
pub(super) fn allow_code(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, syscalls: &dyn SystemCalls, address: u64) -> bool {
    const PAGE: u64 = PAGE_SIZE as u64;
    const MOST: u64 = 256 << 20;
    let (space, cursor, code, data) = {
        let run = state.borrow();
        let Some(cursor) = run.cursor else { return false };
        let code = run.process.code.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let data = run.process.data.lock().unwrap_or_else(|p| p.into_inner()).clone();
        (run.process.space.clone(), cursor, code, data)
    };
    let mut cursor = cursor;
    let page = address & !(PAGE - 1);
    if space.may_execute(page) {
        // Another CPU let it run meanwhile.
        return space.allow_execute(uc, &mut cursor, page, page + PAGE);
    }
    if let Some(&(start, end)) = code.iter().find(|&&(s, e)| address >= s && address < e) {
        return space.allow_execute(uc, &mut cursor, start, end);
    }
    let is_code = |at: u64, memory: &mut UnicornGuestMemory<'_, '_, '_, '_>| -> bool {
        space.contains(at)
            && syscalls.page_executable(memory, at).unwrap_or_else(|| !data.iter().any(|&(s, e)| at >= s && at < e))
    };
    let (start, end) = {
        let mut memory = UnicornGuestMemory { uc, run: Some(state) };
        if !is_code(page, &mut memory) {
            return false;
        }
        let mut start = page;
        while start >= PAGE && page - start < MOST && is_code(start - PAGE, &mut memory) {
            start -= PAGE;
        }
        let mut end = page + PAGE;
        while end - page < MOST && is_code(end, &mut memory) {
            end += PAGE;
        }
        (start, end)
    };
    if std::env::var_os("OTW_TRACE_DEP").is_some() {
        eprintln!("[dep] code may run in {start:#x}..{end:#x}");
    }
    space.allow_execute(uc, &mut cursor, start, end)
}

/// Map `size` fresh bytes at `va` in this CPU and the process's address
/// space.
pub(super) fn map_in(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>, va: u64, size: u64) -> Result<(), uc_error> {
    let (space, mut cursor) = {
        let state = state.borrow();
        (state.process.space.clone(), state.cursor.ok_or(uc_error::ARG)?)
    };
    if space.map(uc, &mut cursor, va, size) { Ok(()) } else { Err(uc_error::MAP) }
}

/// Unmap `[va, va + size)` in this CPU and the address space.
pub(super) fn unmap_in(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>, va: u64, size: u64) -> bool {
    let (space, mut cursor) = {
        let state = state.borrow();
        let Some(cursor) = state.cursor else { return false };
        (state.process.space.clone(), cursor)
    };
    space.unmap(uc, &mut cursor, va, size)
}

/// Refresh KUSER_SHARED_DATA's clock fields from the subsystem; caller holds `process.lock`.
pub(super) fn refresh_shared_clock(state: &RefCell<RunState<'_>>) {
    let Ok(s) = state.try_borrow() else { return };
    let (clock, Some(calls)) = (s.process.shared_clock.clone(), s.subsystem.clone()) else { return };
    drop(s);
    clock.update(calls.shared_clock());
}

/// Apply the address-space changes other CPUs made.
pub(super) fn sync_space(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>) {
    let (space, cursor) = {
        let state = state.borrow();
        (state.process.space.clone(), state.cursor)
    };
    if let Some(mut cursor) = cursor {
        // Counted first: what comes after the count is applied next time.
        let seen = space.changes();
        space.sync(uc, &mut cursor);
        state.borrow().space_seen.set(seen);
    }
}

/// Apply the address-space changes other CPUs made, if there are any this
/// CPU has not: before the subsystem reads or writes the program's memory
/// through it. A call that gave the process's lock up in the middle (a
/// sleep, slow work, a wait that did not keep up) comes back to memory
/// other threads mapped meanwhile; through this CPU's old mappings a
/// 32-bit Firefox thread finishing the IPC thread's pipe read wrote the
/// message to nowhere, and the IPC thread read the buffer's old bytes
/// ("failed to read handle payload", #414).
pub(super) fn keep_up(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>) {
    if behind(state) {
        sync_space(uc, state);
    }
}

/// Whether other CPUs changed the address space since this one last
/// applied the changes (one atomic load). (A caller changing the CPU's
/// state meanwhile: it is left as it is.)
pub(super) fn behind(state: &RefCell<RunState<'_>>) -> bool {
    state.try_borrow().is_ok_and(|state| state.cursor.is_some() && state.process.space.changes() != state.space_seen.get())
}

/// A thread off the CPU.
pub(super) struct ThreadSlot {
    pub(super) id: u32,
    pub(super) context: unicorn_engine::Context,
    /// Its callback levels (empty: it stopped at its own top level).
    pub(super) levels: Vec<u64>,
    pub(super) callback_depth: usize,
    /// The API thunk to call again when it next runs.
    pub(super) retry_eip: Option<u32>,
    /// Its host stack (#489), once it has run: its calls in progress are
    /// on it.
    pub(super) host: Option<Box<HostStack>>,
    /// It parked in the middle of a call (`park_thread`: inside a
    /// callback, where the call cannot be made again): it goes on there.
    pub(super) in_place: bool,
    /// Parked so in its own code (its time slice ran out, #1107), not in
    /// a call.
    pub(super) own_code: bool,
}
