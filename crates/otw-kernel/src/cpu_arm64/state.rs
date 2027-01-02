//! What the threads of one ARM64 process share, each thread's slot, the run's state and keeping the engine's memory in step with the address space.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const X_REGS: [Reg; 31] = [
    Reg::X0, Reg::X1, Reg::X2, Reg::X3, Reg::X4, Reg::X5, Reg::X6, Reg::X7,
    Reg::X8, Reg::X9, Reg::X10, Reg::X11, Reg::X12, Reg::X13, Reg::X14, Reg::X15,
    Reg::X16, Reg::X17, Reg::X18, Reg::X19, Reg::X20, Reg::X21, Reg::X22, Reg::X23,
    Reg::X24, Reg::X25, Reg::X26, Reg::X27, Reg::X28, Reg::X29, Reg::X30,
];

pub(super) const Q_REGS: [Reg; 32] = [
    Reg::Q0, Reg::Q1, Reg::Q2, Reg::Q3, Reg::Q4, Reg::Q5, Reg::Q6, Reg::Q7,
    Reg::Q8, Reg::Q9, Reg::Q10, Reg::Q11, Reg::Q12, Reg::Q13, Reg::Q14, Reg::Q15,
    Reg::Q16, Reg::Q17, Reg::Q18, Reg::Q19, Reg::Q20, Reg::Q21, Reg::Q22, Reg::Q23,
    Reg::Q24, Reg::Q25, Reg::Q26, Reg::Q27, Reg::Q28, Reg::Q29, Reg::Q30, Reg::Q31,
];

pub(super) struct ProcessShared {
    pub(super) lock: Arc<BigLock>,
    pub(super) space: Arc<AddressSpace>,
    pub(super) tibs: Mutex<Vec<(u32, u32)>>,
    /// The stacks made for threads: (thread, base, size). An ended
    /// thread's goes back when the next thread is made
    /// ([`ended_stacks`](Self::ended_stacks)).
    pub(super) stacks: Mutex<Vec<(u32, u32, u32)>>,
    next_thread: AtomicU32,
    pub(super) first_thread: AtomicU32,
    pub(super) tls_templates: Mutex<crate::tls_templates::Templates>,
    pub(super) ending: AtomicBool,
    pub(super) exit_request: Mutex<Option<u32>>,
    pub(super) workers: Mutex<Vec<std::thread::JoinHandle<()>>>,
    pub(super) parallel: bool,
    pub(super) live_workers: AtomicU32,
    pub(super) code: Mutex<Vec<(u64, u64)>>,
    pub(super) data: Mutex<Vec<(u64, u64)>>,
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

    /// The stacks (base, size) of threads that have ended, forgotten
    /// here: to be unmapped (as the x86 runner's, #2587).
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

    pub(super) fn new_thread_id(&self, subsystem: Option<&Rc<dyn SystemCalls>>) -> u32 {
        let local = self.next_thread.fetch_add(1, Ordering::SeqCst);
        subsystem.map_or(local, |calls| calls.new_thread_id(local))
    }

    pub(super) fn tib_of(&self, id: u32) -> Option<u32> {
        self.tibs().iter().find(|(t, _)| *t == id).map(|(_, b)| *b)
    }

    pub(super) fn end(&self) {
        self.ending.store(true, Ordering::SeqCst);
        // With each CPU's own flag (as `cpu::state`'s, #2893).
        self.space.interrupt();
        let workers: Vec<_> = std::mem::take(&mut *self.workers.lock().unwrap_or_else(|p| p.into_inner()));
        super::lock::unlocked(|| {
            for worker in workers {
                let _ = worker.join();
            }
        });
    }
}

pub(super) struct ThreadSlot {
    pub(super) id: u32,
    pub(super) context: unicorn_engine::Context,
    pub(super) levels: Vec<u64>,
    pub(super) callback_depth: usize,
    pub(super) retry_pc: Option<u32>,
    /// Its host stack (#489), once it has run: its calls in progress are
    /// on it.
    pub(super) host: Option<Box<HostStack>>,
    /// It parked in the middle of a call (`park_thread`), or where its
    /// time slice ran out: it goes on there.
    pub(super) in_place: bool,
    /// Parked so in its own code (its time slice ran out, #1107), not in
    /// a call.
    pub(super) own_code: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ThreadSignal {
    Suspend,
    Exit(u32),
}

pub(super) struct Recipe {
    pub(super) iat: super::iat::Iat,
    pub(super) syscalls: Rc<dyn SystemCalls>,
    pub(super) thunk_end: u32,
}

pub(super) struct RunState<'a> {
    pub(super) process: Arc<ProcessShared>,
    pub(super) cursor: Option<Cursor>,
    /// The address space's change count when this CPU last applied the
    /// changes (`sync_space`, `keep_up`).
    space_seen: std::cell::Cell<usize>,
    pub(super) worker: bool,
    pub(super) recipe: Option<Rc<Recipe>>,
    pub(super) flags: Arc<super::space::CpuFlags>,
    pub(super) exit_code: Option<u32>,
    pub(super) api_calls: usize,
    pub(super) error: Option<String>,
    pub(super) pump: Option<Box<dyn FnMut(bool) + 'a>>,
    pub(super) callback_depth: usize,
    /// SP whole at each callback level: the stack may be above 4 GiB (#2059).
    pub(super) levels: Vec<u64>,
    pub(super) resume: Option<memory::Resume>,
    pub(super) resume_full: Option<memory::FullRegisters>,
    pub(super) fault: Option<Fault>,
    pub(super) denied_fetch: Option<Arc<AtomicU64>>,
    pub(super) subsystem: Option<Rc<dyn SystemCalls>>,
    pub(super) dispatcher: u32,
    pub(super) can_yield: bool,
    pub(super) yielding: bool,
    pub(super) yielded: bool,
    pub(super) yield_pc: u32,
    pub(super) threads: Vec<ThreadSlot>,
    pub(super) running: Vec<u32>,
    /// The registers of the threads under the running one, each kept
    /// where it let the next one run: in one of its calls (#508).
    /// (Third: whether it is in a call, not stopped in its own code.)
    pub(super) beneath: Vec<(u32, unicorn_engine::Context, bool)>,
    /// The running thread was stopped in its own code (its time slice
    /// ran out, #1107), not in a call.
    pub(super) own_code: bool,
    /// The host stack the running thread's calls are on (#489), with its
    /// link to the thread that gave it the CPU. None: the host thread's
    /// own stack (the first thread; a thread on a CPU of its own).
    pub(super) strand: Option<(super::strand::Handle, Rc<StrandLink>)>,
    /// Blocks for Unicorn's levels of a stack that gave the CPU to
    /// another, to use again.
    pub(super) spare_levels: Vec<EngineLevels>,
    pub(super) thread_signal: Option<ThreadSignal>,
    pub(super) thread_return: u32,
    pub(super) shared_buffers: std::collections::HashMap<u64, (u64, Option<u32>)>,
    pub(super) section_views: std::collections::HashMap<u32, u64>,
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
            yield_pc: 0,
            threads: Vec::new(),
            running: Vec::new(),
            beneath: Vec::new(),
            own_code: false,
            strand: None,
            spare_levels: Vec::new(),
            thread_signal: None,
            thread_return: 0,
            shared_buffers: std::collections::HashMap::new(),
            section_views: std::collections::HashMap::new(),
        }
    }
}

pub(super) fn space_generation(state: &Rc<RefCell<RunState<'_>>>) -> u64 {
    state.borrow().process.space.generation()
}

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
        return space.allow_execute(uc, &mut cursor, page, page + PAGE);
    }
    if let Some(&(start, end)) = code.iter().find(|&&(s, e)| address >= s && address < e) {
        return space.allow_execute(uc, &mut cursor, start, end);
    }
    let is_code = |at: u64, memory: &mut Arm64GuestMemory<'_, '_, '_, '_>| -> bool {
        space.contains(at)
            && syscalls.page_executable(memory, at).unwrap_or_else(|| !data.iter().any(|&(s, e)| at >= s && at < e))
    };
    let (start, end) = {
        let mut memory = Arm64GuestMemory { uc, run: Some(state) };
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
    space.allow_execute(uc, &mut cursor, start, end)
}

pub(super) fn map_in(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>, va: u64, size: u64) -> Result<(), uc_error> {
    let (space, mut cursor) = {
        let state = state.borrow();
        (state.process.space.clone(), state.cursor.ok_or(uc_error::ARG)?)
    };
    if space.map(uc, &mut cursor, va, size) { Ok(()) } else { Err(uc_error::MAP) }
}

pub(super) fn unmap_in(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>, va: u64, size: u64) -> bool {
    let (space, mut cursor) = {
        let state = state.borrow();
        let Some(cursor) = state.cursor else { return false };
        (state.process.space.clone(), cursor)
    };
    space.unmap(uc, &mut cursor, va, size)
}

pub(super) fn refresh_shared_clock(state: &RefCell<RunState<'_>>) {
    let Ok(s) = state.try_borrow() else { return };
    let (clock, Some(calls)) = (s.process.shared_clock.clone(), s.subsystem.clone()) else { return };
    drop(s);
    clock.update(calls.shared_clock());
}

pub(super) fn sync_space(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>) {
    let (space, cursor) = {
        let state = state.borrow();
        (state.process.space.clone(), state.cursor)
    };
    if let Some(mut cursor) = cursor {
        let seen = space.changes();
        space.sync(uc, &mut cursor);
        state.borrow().space_seen.set(seen);
    }
}

/// Apply the address-space changes other CPUs made, if this CPU has not
/// (before the subsystem touches the program's memory through it; as
/// `cpu::keep_up`, #414).
pub(super) fn keep_up(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>) {
    if behind(state) {
        sync_space(uc, state);
    }
}

/// Whether other CPUs changed the address space since this one last
/// applied the changes (as `cpu::behind`).
pub(super) fn behind(state: &RefCell<RunState<'_>>) -> bool {
    state.try_borrow().is_ok_and(|state| state.cursor.is_some() && state.process.space.changes() != state.space_seen.get())
}
