//! x86 CPU backend backed by Unicorn.
//!
//! The loader maps the PE into flat guest memory and patches every IAT slot
//! with a synthetic thunk. Each thunk is executable guest memory containing a
//! `ret`, but a code hook intercepts it before the instruction runs. The hook
//! reads `stdcall` arguments from the guest stack, invokes the Rust API layer,
//! writes EAX, pops the return address and arguments, and resumes at the
//! original return address.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{cell::RefCell, collections::VecDeque, fmt, rc::Rc};

use unicorn_engine::{
    uc_error,
    unicorn_const::{Arch, HookType, MemType, Mode, SECOND_SCALE},
    RegisterX86 as Reg, Unicorn,
};

use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    Arc, Mutex,
};

pub use super::layout::{SENTINEL_BASE, STACK_BASE, STACK_SIZE, STACK_TOP, TIB_BASE};
use super::{
    iat::THUNK_BASE,
    lock::BigLock,
    space::{AddressSpace, Cursor},
    image::{Image, EXCEPTION_DISPATCHER, KERNEL_DLL, THREAD_RETURN},
    memory::{self, GuestMemory, ThreadRun, HEAP_BASE, HEAP_SIZE},
    syscall::SystemCalls,
};




/// The range of a 64-bit process's memory pool (see `AddressSpace`).
const POOL_START: u64 = memory::POOL_BASE as u64;
const POOL_END: u64 = memory::NTDLL_HANDLE as u64;
/// The bottom of a 64-bit program's first stack.
const X64_STACK_LOW: u32 = 0x0001_0000;
pub const TIB_SIZE: u32 = 0x1000;
/// A 64-bit thread's TEB (0x1838 bytes) and its process's PEB after it.
pub const TEB64_SIZE: u32 = 0x3000;

/// Minimal global descriptor table. Selector `0x08` points at the TIB page.
const GDT_BASE: u32 = 0x7FFE_C000;
const GDT_SIZE: u32 = 0x1000;
const CODE_SELECTOR: u32 = 0x08;
const DATA_SELECTOR: u32 = 0x10;
const FS_SELECTOR: u32 = 0x18;
const GS_SELECTOR: u32 = 0x20;

/// KERNEL32's `cs: call far [bffbc004]` VMM gates. Unicorn cannot transfer into
/// a real Windows 95 VxD, so these are emulated as synthetic VxD services.
const VXD_GATES: [u32; 5] = [
    0xbff7_10c3,
    0xbff7_13db,
    0xbff7_13e7,
    0xbff7_13f3,
    0xbff9_931f,
];

const PAGE_SIZE: u32 = 0x1000;
/// Top-level emulation runs until EIP reaches this address; a program that
/// yields jumps here, which ends the run like the sentinel ends callbacks.
const YIELD_ADDRESS: u32 = SENTINEL_BASE + 0x100;
/// A thread given the CPU by another runs until EIP reaches this address:
/// it waits again or has ended.
const THREAD_STOP: u32 = SENTINEL_BASE + 0x200;
/// Synthetic Win95 loader state. Real KERNEL32 receives these pointers in a
/// private initialisation block from the Win95 loader; the PE entry point is
/// not a normal DllMain. Providing the same globals lets genuine KERNEL32 code
/// (called through genuine DLL IATs) run without inventing substitute APIs.
const WIN95_STATE_BASE: u32 = 0x7FFE_7000;
const WIN95_STATE_SIZE: u32 = 0x4000;
/// KERNEL32's private 16-bit thunk allocator keeps its free list at FS:[0x10].
/// Each free block is eight bytes: the first dword links to the next block and
/// both dwords are overwritten while the block is allocated.
const LOCAL_HANDLE_LIST_BASE: u32 = WIN95_STATE_BASE + 0x1000;
const LOCAL_HANDLE_COUNT: usize = 512;
/// Zero means "no limit": an interactive guest stays in its message loop until
/// it calls ExitProcess (or a host event stops emulation).
const MAX_INSTRUCTIONS: usize = 0;
/// Zero means "no timeout" for the same reason.
const TIMEOUT_SECONDS: u64 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunResult {
    pub exit_code: u32,
    pub api_calls: usize,
}

#[derive(Debug)]
pub enum RunError {
    Unicorn(&'static str, uc_error),
    Guest(String),
    NoExit,
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Unicorn(operation, error) => {
                write!(f, "CPU backend failed while {operation}: {error:?}")
            }
            RunError::Guest(message) => write!(f, "guest execution error: {message}"),
            RunError::NoExit => write!(f, "guest stopped without calling ExitProcess"),
        }
    }
}

impl std::error::Error for RunError {}

/// What the threads of a process share, each on its CPU: the address
/// space, the subsystem lock, the threads' TEBs and TLS templates, and
/// whether the process is ending.
pub(crate) struct ProcessShared {
    lock: Arc<BigLock>,
    space: Arc<AddressSpace>,
    /// Each thread's TEB (TIB).
    tibs: Mutex<Vec<(u32, u32)>>,
    next_thread: AtomicU32,
    /// The first thread's id (thread ids are system-wide: the subsystem
    /// gives them out, `SystemCalls::first_thread_id`).
    first_thread: AtomicU32,
    /// Static thread-local storage templates (`__declspec(thread)`), one
    /// per module with a TLS directory, in index order.
    tls_templates: Mutex<Vec<Vec<u8>>>,
    /// The process ends (ExitProcess on some thread, or its first thread
    /// finished): threads on CPUs of their own stop.
    ending: AtomicBool,
    /// The exit code a thread other than the first asked for.
    exit_request: Mutex<Option<u32>>,
    /// The CPUs of threads running on host threads of their own (raw
    /// engine handles, to stop them), and the host threads.
    engines: Mutex<Vec<usize>>,
    workers: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// Threads get CPUs (and host threads) of their own.
    parallel: bool,
    /// Threads started on CPUs of their own that have not ended (counted
    /// from when they are started, before their CPU exists).
    live_workers: AtomicU32,
    /// With DEP: the code OTW put in the process (the import thunks and the
    /// machine code bound to imports, the return sentinels), and memory
    /// that is never code (the first thread's stack), as [start, end).
    code: Mutex<Vec<(u64, u64)>>,
    data: Mutex<Vec<(u64, u64)>>,
    /// OTW_LAST_CALLS=N: each thread's last N calls, for the log when the
    /// process ends in a fault (#124).
    recent: Mutex<Option<super::recent::Recent>>,
    /// OTW_STALL_DUMP: the stall watchdog asks the CPU for its view of
    /// the threads at its next API call.
    dump_due: AtomicBool,
}

impl ProcessShared {
    fn new(parallel: bool) -> Arc<Self> {
        Arc::new(Self {
            lock: BigLock::new(),
            space: AddressSpace::new(),
            tibs: Mutex::new(Vec::new()),
            next_thread: AtomicU32::new(2),
            first_thread: AtomicU32::new(1),
            tls_templates: Mutex::new(Vec::new()),
            ending: AtomicBool::new(false),
            exit_request: Mutex::new(None),
            engines: Mutex::new(Vec::new()),
            workers: Mutex::new(Vec::new()),
            parallel,
            live_workers: AtomicU32::new(0),
            code: Mutex::new(Vec::new()),
            data: Mutex::new(Vec::new()),
            recent: Mutex::new(super::recent::Recent::from_env()),
            dump_due: AtomicBool::new(false),
        })
    }

    fn tibs(&self) -> std::sync::MutexGuard<'_, Vec<(u32, u32)>> {
        self.tibs.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn templates(&self) -> Vec<Vec<u8>> {
        self.tls_templates.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn first_thread(&self) -> u32 {
        self.first_thread.load(Ordering::SeqCst)
    }

    /// An id for a new thread: the subsystem's, else the next of this
    /// process's own count.
    fn new_thread_id(&self, subsystem: Option<&Rc<dyn SystemCalls>>) -> u32 {
        let local = self.next_thread.fetch_add(1, Ordering::SeqCst);
        subsystem.map_or(local, |calls| calls.new_thread_id(local))
    }

    fn tib_of(&self, id: u32) -> Option<u32> {
        self.tibs().iter().find(|(t, _)| *t == id).map(|(_, b)| *b)
    }

    /// End the process: stop the other CPUs and wait for their host
    /// threads (without the lock, which they need to finish).
    fn end(&self) {
        self.ending.store(true, Ordering::SeqCst);
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        for &engine in self.engines.lock().unwrap_or_else(|p| p.into_inner()).iter() {
            // SAFETY: an engine removes itself from the list before it is
            // closed, under this mutex; uc_emu_stop may be called from
            // another thread.
            unsafe { uc_emu_stop(engine as *mut std::ffi::c_void) };
        }
        let workers: Vec<_> = std::mem::take(&mut *self.workers.lock().unwrap_or_else(|p| p.into_inner()));
        super::lock::unlocked(|| {
            for worker in workers {
                let _ = worker.join();
            }
        });
    }
}

struct RunState<'a> {
    /// What the process's threads share.
    process: Arc<ProcessShared>,
    /// This CPU's place in the address space's change log.
    cursor: Option<Cursor>,
    /// The address space's change count when this CPU last applied the
    /// changes (`sync_space`): while it is the same, the CPU's mappings
    /// are the process's.
    space_seen: std::cell::Cell<usize>,
    /// This CPU runs one thread on a host thread of its own.
    worker: bool,
    /// How to make a CPU for another thread.
    recipe: Option<Rc<Recipe>>,
    /// This CPU's flags for address-space barriers.
    flags: Arc<super::space::CpuFlags>,
    exit_code: Option<u32>,
    api_calls: usize,
    error: Option<String>,
    /// Called by message APIs so the host window system can pump its event
    /// queue into the guest message queue. The flag allows a short wait.
    pump: Option<Box<dyn FnMut(bool) + 'a>>,
    /// Depth of synchronous Rust-to-guest callbacks currently running.
    callback_depth: usize,
    /// ESP of the code that started each nested callback level, innermost
    /// last. Code running at a level has its stack below that value.
    levels: Vec<u32>,
    /// A pending exception-handling transfer of control.
    resume: Option<memory::Resume>,
    /// All registers to set with `resume` (64-bit exception handling).
    resume_full: Option<memory::FullRegisters>,
    /// A CPU fault that stopped emulation and has yet to be raised as an
    /// exception in the guest.
    fault: Option<Fault>,
    /// Where this CPU's TLB hook leaves a denied fetch (DEP), and who says
    /// what is code.
    denied_fetch: Option<Arc<AtomicU64>>,
    subsystem: Option<Rc<dyn SystemCalls>>,
    /// Guest address of the Rust-backed user-mode exception dispatcher.
    dispatcher: u32,
    /// The process may give up the CPU while it waits for messages
    /// (several programs share the desktop).
    can_yield: bool,
    /// A message wait asked to yield; the thunk hook rewinds the call.
    yielding: bool,
    /// Emulation stopped at a message wait and resumes there.
    yielded: bool,
    /// The API thunk to call again when a yielded program resumes.
    yield_eip: u32,
    /// Threads that are off the CPU.
    threads: Vec<ThreadSlot>,
    /// Threads on the CPU, the first thread first: each runs nested inside
    /// a wait of the one before it.
    running: Vec<u32>,
    /// The registers of the threads under the running one (`running`
    /// less its last), each kept where it let the next one run: in one of
    /// its calls (#508: a crash dump shows them).
    beneath: Vec<(u32, unicorn_engine::Context, bool)>,
    /// The running thread was stopped in its own code (its time slice
    /// ran out, #1107), not in a call: where its registers say it is.
    own_code: bool,
    /// The running thread is to come off the CPU after its current call.
    thread_signal: Option<ThreadSignal>,
    /// The host stack the running thread's calls are on (#489), with its
    /// link to the thread that gave it the CPU. None: the host thread's
    /// own stack (the first thread; a thread on a CPU of its own).
    strand: Option<(super::strand::Handle, Rc<StrandLink>)>,
    /// Blocks for Unicorn's levels of a stack that gave the CPU to
    /// another, to use again.
    spare_levels: Vec<EngineLevels>,
    /// The thunk start routines return to.
    thread_return: u32,
    /// A 64-bit process: the x64 calling convention, GS-based TEBs.
    x64: bool,
    /// A 32-bit process whose image is large address aware: 4 GiB, as
    /// under WOW64 (#250).
    large_address_aware: bool,
    /// Memory mapped with `map_shared`: its bytes, size and low alias, by
    /// address.
    shared_buffers: std::collections::HashMap<u64, (u64, Option<u32>)>,
    /// Views of sections, by address: the section's memory and the size.
    section_views: std::collections::HashMap<u32, u64>,
}

impl<'a> RunState<'a> {
    fn new(process: Arc<ProcessShared>) -> Self {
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
        }
    }
}

fn space_generation(state: &Rc<RefCell<RunState<'_>>>) -> u64 {
    state.borrow().process.space.generation()
}

/// DEP: code was to run at `address`, where it may not yet. Let it, in
/// the whole run of pages around it that are code, if it is code: OTW's
/// own (thunks, bound machine code, sentinels), or what the subsystem
/// says is (an image's code sections, memory the program made
/// executable); memory the subsystem does not describe is code too but
/// for the first thread's stack. False for data: an access violation.
fn allow_code(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, syscalls: &dyn SystemCalls, address: u64) -> bool {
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
fn map_in(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>, va: u64, size: u64) -> Result<(), uc_error> {
    let (space, mut cursor) = {
        let state = state.borrow();
        (state.process.space.clone(), state.cursor.ok_or(uc_error::ARG)?)
    };
    if space.map(uc, &mut cursor, va, size) { Ok(()) } else { Err(uc_error::MAP) }
}

/// Unmap `[va, va + size)` in this CPU and the address space.
fn unmap_in(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>, va: u64, size: u64) -> bool {
    let (space, mut cursor) = {
        let state = state.borrow();
        let Some(cursor) = state.cursor else { return false };
        (state.process.space.clone(), cursor)
    };
    space.unmap(uc, &mut cursor, va, size)
}

/// Apply the address-space changes other CPUs made.
fn sync_space(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>) {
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
fn keep_up(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>) {
    if behind(state) {
        sync_space(uc, state);
    }
}

/// Whether other CPUs changed the address space since this one last
/// applied the changes (one atomic load). (A caller changing the CPU's
/// state meanwhile: it is left as it is.)
fn behind(state: &RefCell<RunState<'_>>) -> bool {
    state.try_borrow().is_ok_and(|state| state.cursor.is_some() && state.process.space.changes() != state.space_seen.get())
}

/// A thread off the CPU.
struct ThreadSlot {
    id: u32,
    context: unicorn_engine::Context,
    /// Its callback levels (empty: it stopped at its own top level).
    levels: Vec<u32>,
    callback_depth: usize,
    /// The API thunk to call again when it next runs.
    retry_eip: Option<u32>,
    /// Its host stack (#489), once it has run: its calls in progress are
    /// on it.
    host: Option<Box<HostStack>>,
    /// It parked in the middle of a call (`park_thread`: inside a
    /// callback, where the call cannot be made again): it goes on there.
    in_place: bool,
    /// Parked so in its own code (its time slice ran out, #1107), not in
    /// a call.
    own_code: bool,
}

/// What Unicorn keeps per host stack (`otw_strand` in the vendored
/// `uc.c`, #489): the levels of `uc_emu_start` in progress on it.
pub(crate) struct EngineLevels(*mut std::ffi::c_void);

unsafe extern "C" {
    fn otw_strand_new() -> *mut std::ffi::c_void;
    fn otw_strand_free(strand: *mut std::ffi::c_void);
    fn otw_strand_switch(uc: *mut std::ffi::c_void, from: *mut std::ffi::c_void, to: *const std::ffi::c_void);
}

impl EngineLevels {
    pub(crate) fn new() -> Option<Self> {
        // SAFETY: allocates; freed in `drop`.
        let levels = unsafe { otw_strand_new() };
        (!levels.is_null()).then_some(Self(levels))
    }

    /// The engine's levels go to `from` (the stack that ran) and those of
    /// `to` (the stack about to run) take their place.
    pub(crate) fn switch<D>(uc: &Unicorn<'_, D>, from: &Self, to: &Self) {
        // SAFETY: the engine is open; both blocks are `otw_strand_new`'s.
        unsafe { otw_strand_switch(uc.get_handle() as *mut std::ffi::c_void, from.0, to.0) };
    }
}

impl Drop for EngineLevels {
    fn drop(&mut self) {
        // SAFETY: `otw_strand_new`'s, freed once.
        unsafe { otw_strand_free(self.0) };
    }
}

/// What the thread on a host stack and the thread that gives it the CPU
/// tell each other.
#[derive(Default)]
pub(crate) struct StrandLink {
    /// Where the thread's code goes on (its top level).
    pub(crate) begin: std::cell::Cell<u64>,
    /// How the thread's top-level run ended.
    pub(crate) result: std::cell::Cell<Option<Result<(), uc_error>>>,
    /// The thread parked in the middle of a call.
    pub(crate) in_place: std::cell::Cell<bool>,
    /// The thread is not to run again: its stack ends.
    pub(crate) die: std::cell::Cell<bool>,
}

/// A guest thread's host stack (#489, `strand`) and what goes with the
/// calls in progress on it while the thread is off the CPU.
pub(crate) struct HostStack {
    pub(crate) strand: super::strand::Strand,
    pub(crate) link: Rc<StrandLink>,
    /// Unicorn's levels.
    pub(crate) levels: EngineLevels,
    /// The call it serves (for a panic's report, `contain`).
    serving: super::contain::host::KeptServing,
    /// The call states its calls saved on giving the lock up.
    kept: super::lock::Kept,
}

impl HostStack {
    /// A stack on which `body` runs when the thread first gets the CPU.
    ///
    /// # Safety
    /// As [`super::strand::Strand::new`]: what `body` borrows lives until
    /// the stack is done.
    pub(crate) unsafe fn new(link: Rc<StrandLink>, body: Box<dyn FnOnce(super::strand::Handle)>) -> Option<Box<Self>> {
        let levels = EngineLevels::new()?;
        // SAFETY: the caller's.
        let strand = unsafe { super::strand::Strand::new(super::strand::STACK_SIZE, body) }?;
        Some(Box::new(Self { strand, link, levels, serving: Default::default(), kept: Default::default() }))
    }

    /// Give the thread on this stack the CPU until it parks or its stack
    /// ends: the engine's levels, the call served and the kept call
    /// states change hands with the stack, both ways. `mine` holds the resumer's levels meanwhile.
    pub(crate) fn run<D>(&mut self, uc: &Unicorn<'_, D>, mine: &EngineLevels, slice: u32) {
        EngineLevels::switch(uc, mine, &self.levels);
        // Each turn is a time slice of its own (#1107).
        start_slice(uc, slice);
        let serving = super::contain::host::exchange_serving(std::mem::take(&mut self.serving));
        let mark = super::lock::kept_mark();
        super::lock::put_kept(std::mem::take(&mut self.kept));
        self.strand.resume();
        self.kept = super::lock::take_kept(mark);
        self.serving = super::contain::host::exchange_serving(serving);
        EngineLevels::switch(uc, &self.levels, mine);
        start_slice(uc, slice);
    }

    /// End a stack whose thread is at its top level (it waits there to be
    /// told where to go on) or has never run: nothing of the thread's is
    /// on it. Whether it ended.
    pub(crate) fn end(&mut self) -> bool {
        if self.strand.done() {
            return true;
        }
        self.link.die.set(true);
        self.strand.resume()
    }
}

/// How long a thread runs its own code before the others have a turn
/// (#1107), in guest instructions: four million, or OTW_SLICE_INSNS (0:
/// no slices; a thread that makes no calls then keeps the CPU, as
/// before). Counted in instructions, not time: the same program changes
/// threads at the same places every run. Threads that make calls change
/// places there after `OTW_SLICE_MS` as well.
pub(crate) fn insn_slice() -> u32 {
    static SLICE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *SLICE.get_or_init(|| std::env::var("OTW_SLICE_INSNS").ok().and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(4_000_000))
}

/// Start a time slice of `instructions` on the engine (#1107): the
/// thread it is about to run has a whole one. 0: none.
pub(crate) fn start_slice<D>(uc: &Unicorn<'_, D>, instructions: u32) {
    unsafe extern "C" {
        fn otw_slice_set(uc: *mut std::ffi::c_void, instructions: u32);
    }
    // SAFETY: an open engine.
    unsafe { otw_slice_set(uc.get_handle() as *mut std::ffi::c_void, instructions) };
}

#[derive(Clone, Copy, Debug)]
enum ThreadSignal {
    Suspend,
    Exit(u32),
}

/// The FS descriptor: a data segment based at a TIB.
fn fs_descriptor(base: u32) -> [u8; 8] {
    let limit = TIB_SIZE - 1;
    [
        limit as u8,
        (limit >> 8) as u8,
        base as u8,
        (base >> 8) as u8,
        (base >> 16) as u8,
        0x92, // present, DPL 0, data segment, read/write
        0x40, // 32-bit segment, byte granularity
        (base >> 24) as u8,
    ]
}

/// A 32-bit process's global descriptor table, with FS based at `tib`:
/// flat 32-bit code and data selectors, the TIB selector, and a selector
/// based at the synthetic Win95 state page for GS. Each CPU running a
/// thread of its own has its own copy (#395), as each Windows CPU has its
/// own GDT: FS is per thread, the table's memory is the process's.
fn gdt32(tib: u32) -> [u8; 40] {
    let mut gdt = [0u8; 40];
    gdt[8..16].copy_from_slice(&[0xFF, 0xFF, 0, 0, 0, 0x9A, 0xCF, 0]);
    gdt[16..24].copy_from_slice(&[0xFF, 0xFF, 0, 0, 0, 0x92, 0xCF, 0]);
    gdt[24..32].copy_from_slice(&fs_descriptor(tib));
    let gs_base = WIN95_STATE_BASE;
    let gs_limit = WIN95_STATE_SIZE - 1;
    gdt[32..40].copy_from_slice(&[
        gs_limit as u8,
        (gs_limit >> 8) as u8,
        gs_base as u8,
        (gs_base >> 8) as u8,
        (gs_base >> 16) as u8,
        0x92,
        0xC0, // 32-bit segment, 4 KiB granularity
        (gs_base >> 24) as u8,
    ]);
    gdt
}

/// Point a 32-bit CPU at the GDT at `gdt` (`gdt32`) and load its
/// selectors (Unicorn ignores FS_BASE writes in 32-bit mode: the FS base
/// comes from the table).
fn load_segments32(uc: &mut Unicorn<'_, ()>, gdt: u32) -> Result<(), uc_error> {
    let mut gdtr = [0u8; 24];
    gdtr[8..16].copy_from_slice(&(gdt as u64).to_le_bytes());
    gdtr[16..20].copy_from_slice(&39u32.to_le_bytes());
    uc.reg_write_long(Reg::GDTR, &gdtr)?;
    for (register, selector) in [
        (Reg::CS, CODE_SELECTOR),
        (Reg::DS, DATA_SELECTOR),
        (Reg::ES, DATA_SELECTOR),
        (Reg::SS, DATA_SELECTOR),
        (Reg::FS, FS_SELECTOR),
        (Reg::GS, DATA_SELECTOR),
    ] {
        uc.reg_write(register, selector as u64)?;
    }
    Ok(())
}

/// Point FS at another TIB.
fn set_fs_base(uc: &mut Unicorn<'_, ()>, base: u32) -> Result<(), uc_error> {
    uc.mem_write((GDT_BASE + FS_SELECTOR) as u64, &fs_descriptor(base))?;
    uc.reg_write(Reg::FS, FS_SELECTOR as u64)
}

/// A hardware fault to deliver as a Win32 exception.
#[derive(Clone, Copy, Debug)]
struct Fault {
    code: u32,
    /// The faulting instruction: its full address, above 4 GiB too in a
    /// 64-bit program (#565).
    pc: u64,
    /// ExceptionInformation: for access violations, 0 = read / 1 = write
    /// and the inaccessible address.
    params: [u64; 2],
    param_count: u32,
}

impl Fault {
    fn describe(&self) -> String {
        match self.code {
            crate::eh::STATUS_ACCESS_VIOLATION => format!(
                "access violation {} {:#010x} at {:#010x}",
                match self.params[0] {
                    1 => "writing",
                    8 => "executing",
                    _ => "reading",
                },
                self.params[1],
                self.pc
            ),
            crate::eh::STATUS_INTEGER_DIVIDE_BY_ZERO => {
                format!("integer divide by zero at {:#010x}", self.pc)
            }
            code => format!("exception {code:#010x} at {:#010x}", self.pc),
        }
    }
}

/// Where a fault is: the full RIP in a 64-bit engine, EIP in a 32-bit one.
/// Reading EIP in a 64-bit engine gives RIP's low 32 bits, so code above
/// 4 GiB (JIT code, images based high) faulted "at" an alias (#565).
fn fault_pc(uc: &Unicorn<'_, ()>) -> u64 {
    uc.pc_read().unwrap_or(0)
}

/// A 64-bit fault's frame below the faulting one: the return address (the
/// faulting instruction), the EXCEPTION_RECORD and the CONTEXT, all with
/// the fault's full address, and where each is.
struct FaultFrame64 {
    base: u64,
    record: u64,
    context: u64,
    writes: Vec<(u64, Vec<u8>)>,
}

fn fault_frame64(fault: &Fault, mut full: memory::FullRegisters) -> FaultFrame64 {
    use crate::context64;
    full.rip = fault.pc;
    let rsp = full.gpr[4];
    let base = rsp.wrapping_sub((0x200 + context64::RECORD_SIZE + context64::CONTEXT_SIZE) as u64) & !0xF;
    let record = base + 0x30;
    let context = (record + context64::RECORD_SIZE as u64 + 15) & !15;
    let params: Vec<u64> = fault.params.iter().take(fault.param_count as usize).copied().collect();
    let writes = vec![
        (record, context64::record(fault.code, 0, fault.pc, &params)),
        (context, context64::encode(&full)),
        (base, fault.pc.to_le_bytes().to_vec()),
    ];
    FaultFrame64 { base, record, context, writes }
}

/// A 64-bit thread environment block at `teb`, made current through the GS
/// base: stack bounds, the self pointer, the client id and an (empty) PEB.
fn init_teb64(uc: &mut Unicorn<'_, ()>, teb: u32, top: u32, bottom: u32, pid: u32, thread: u32) -> Result<(), RunError> {
    let peb = teb + 0x2000;
    for (offset, value) in [
        (0x00u32, u64::MAX),       // ExceptionList (unused on x64)
        (0x08, top as u64),        // StackBase
        (0x10, bottom as u64),     // StackLimit
        (0x30, teb as u64),        // Self
        (0x40, pid as u64),        // ClientId.UniqueProcess
        (0x48, thread as u64),     // ClientId.UniqueThread
        (0x60, peb as u64),        // ProcessEnvironmentBlock
        // PEB.ProcessParameters: an all-zero RTL_USER_PROCESS_PARAMETERS in
        // the PEB's unused tail (runtime libraries read its flags).
        (0x2000 + 0x20, (peb + 0x400) as u64),
    ] {
        uc.mem_write((teb + offset) as u64, &value.to_le_bytes())
            .map_err(|error| RunError::Unicorn("initialising the TEB", error))?;
    }
    uc.reg_write(Reg::GS_BASE, teb as u64)
        .map_err(|error| RunError::Unicorn("setting the GS base", error))
}

/// The static TLS template of each module with a TLS directory, and its
/// index written to the module's index variable.
fn tls_templates(process: &Image, uc: &mut Unicorn<'_, ()>) -> Vec<Vec<u8>> {
    let mut templates = Vec::new();
    for module in &process.modules {
        let memory = &module.memory;
        let read32 = |at: usize| memory.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let Some(pe) = read32(0x3C).map(|v| v as usize) else { continue };
        let x64 = module.image.is64;
        let directories = pe + 24 + if x64 { 112 } else { 96 };
        let (Some(rva), Some(size)) = (read32(directories + 9 * 8), read32(directories + 9 * 8 + 4)) else { continue };
        if rva == 0 || size == 0 {
            continue;
        }
        let at = rva as usize;
        // IMAGE_TLS_DIRECTORY: start, end, index address, callbacks (VAs,
        // pointer-sized), zero fill.
        let width = if x64 { 8 } else { 4 };
        let field = |index: usize| read32(at + index * width).unwrap_or(0);
        let (start, end, index_va) = (field(0), field(1), field(2));
        let zero_fill = read32(at + 4 * width).unwrap_or(0);
        let base = module.image.image_base;
        let data = memory.get(start.wrapping_sub(base) as usize..end.wrapping_sub(base) as usize).unwrap_or_default();
        // (SizeOfZeroFill is the file's: no template of gigabytes, #348.)
        let template = crate::sized::tls_template(data, zero_fill);
        let _ = uc.mem_write(index_va as u64, &(templates.len() as u32).to_le_bytes());
        templates.push(template);
    }
    templates
}

/// Give a thread its copies of the TLS templates: the TEB's
/// ThreadLocalStoragePointer (x64 TEB+0x58, x86 TIB+0x2C) points to an
/// array of one block per module.
fn install_tls<'u, 'a>(uc: &mut Unicorn<'u, ()>, state: &Rc<RefCell<RunState<'a>>>, templates: &[Vec<u8>], teb: u32, x64: bool) -> Result<(), uc_error> {
    if templates.is_empty() {
        return Ok(());
    }
    let width = if x64 { 8 } else { 4 };
    let array_size = (templates.len() as u32 * width + 15) & !15;
    let total = array_size + templates.iter().map(|t| (t.len() as u32 + 15) & !15).sum::<u32>();
    let mut memory = UnicornGuestMemory { uc, run: Some(state) };
    let block = memory.map_region(0x1000_0000, total.max(1)).ok_or(uc_error::NOMEM)?;
    let mut cursor = block + array_size;
    for (index, template) in templates.iter().enumerate() {
        uc.mem_write(cursor as u64, template)?;
        uc.mem_write((block + index as u32 * width) as u64, &(cursor as u64).to_le_bytes()[..width as usize])?;
        cursor += (template.len() as u32 + 15) & !15;
    }
    let slot = if x64 { teb + 0x58 } else { teb + 0x2C };
    uc.mem_write(slot as u64, &(block as u64).to_le_bytes()[..width as usize])
}

/// CPUID as the emulated processor answers it, without SSE4.2. The
/// emulator's PCMPESTRI gets "equal ordered" searches wrong, and runtime
/// libraries (the C++ library's string search among them) use it only when
/// CPUID reports SSE4.2. Answers come from a scratch engine of the same
/// model, cached. `x64`: the engine runs 64-bit code (a 32-bit engine
/// ignores writes to RAX..RDX, so its answer goes to EAX..EDX, #172).
fn hide_sse42(uc: &mut Unicorn<'_, ()>, x64: bool) -> Result<(), uc_error> {
    use std::{collections::HashMap, ffi::c_void};
    use unicorn_engine::RegisterX86;

    type Engine = *mut c_void;
    unsafe extern "C" {
        fn uc_hook_add(uc: Engine, hook: *mut usize, kind: i32, callback: *mut c_void, data: *mut c_void, begin: u64, end: u64, ...) -> i32;
        fn uc_reg_read(uc: Engine, reg: i32, value: *mut c_void) -> i32;
        fn uc_reg_write(uc: Engine, reg: i32, value: *const c_void) -> i32;
    }
    thread_local! {
        static ANSWERS: RefCell<HashMap<(u32, u32), [u32; 4]>> = RefCell::new(HashMap::new());
    }

    fn native(leaf: u32, subleaf: u32) -> [u32; 4] {
        let run = || -> Result<[u32; 4], uc_error> {
            let mut scratch = Unicorn::new(Arch::X86, Mode::MODE_64)?;
            scratch.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL)?;
            scratch.mem_write(0x1000, &[0x0F, 0xA2])?;
            scratch.reg_write(RegisterX86::RAX, leaf as u64)?;
            scratch.reg_write(RegisterX86::RCX, subleaf as u64)?;
            scratch.emu_start(0x1000, 0x1002, 0, 1)?;
            Ok([RegisterX86::RAX, RegisterX86::RBX, RegisterX86::RCX, RegisterX86::RDX]
                .map(|reg| scratch.reg_read(reg).unwrap_or(0) as u32))
        };
        run().unwrap_or([0; 4])
    }

    /// `data` is null for a 64-bit engine.
    extern "C" fn on_cpuid(uc: Engine, data: *mut c_void) -> i32 {
        let read = |reg: RegisterX86| {
            let mut value = 0u64;
            unsafe { uc_reg_read(uc, reg as i32, &mut value as *mut u64 as *mut c_void) };
            value as u32
        };
        let (leaf, subleaf) = (read(RegisterX86::EAX), read(RegisterX86::ECX));
        let mut answer = ANSWERS.with(|answers| *answers.borrow_mut().entry((leaf, subleaf)).or_insert_with(|| native(leaf, subleaf)));
        if leaf == 1 {
            answer[2] &= !(1 << 20); // SSE4.2
        }
        let registers = if data.is_null() {
            [RegisterX86::RAX, RegisterX86::RBX, RegisterX86::RCX, RegisterX86::RDX]
        } else {
            [RegisterX86::EAX, RegisterX86::EBX, RegisterX86::ECX, RegisterX86::EDX]
        };
        for (reg, value) in registers.into_iter().zip(answer) {
            let value = value as u64;
            unsafe { uc_reg_write(uc, reg as i32, &value as *const u64 as *const c_void) };
        }
        1 // the hook answered; skip the instruction
    }

    const UC_HOOK_INSN: i32 = 1 << 1;
    const UC_X86_INS_CPUID: i32 = 113;
    let mut hook = 0usize;
    let status = unsafe {
        uc_hook_add(uc.get_handle() as Engine, &mut hook, UC_HOOK_INSN, on_cpuid as *mut c_void, if x64 { std::ptr::null_mut() } else { 1 as *mut c_void }, 1, 0, UC_X86_INS_CPUID)
    };
    if status == 0 { Ok(()) } else { Err(uc_error::HOOK) }
}

/// The running thread's TIB.
fn current_tib(state: &RunState<'_>) -> u32 {
    let id = state.running.last().copied().unwrap_or_else(|| state.process.first_thread());
    state.process.tib_of(id).unwrap_or(TIB_BASE)
}

/// Raise the pending fault in the guest, as Windows does: push an
/// EXCEPTION_RECORD and CONTEXT for the faulting instruction onto the
/// thread's stack and continue in the exception dispatcher, which walks the
/// SEH chain. Returns false when there is nothing to deliver.
fn deliver_fault(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) -> bool {
    use crate::eh::*;
    let (fault, dispatcher) = {
        let mut run = state.borrow_mut();
        if run.error.is_some() || run.exit_code.is_some() {
            return false;
        }
        match run.fault.take() {
            Some(fault) => (fault, run.dispatcher),
            None => return false,
        }
    };
    {
        let rsp = stack_pointer(uc);
        let mut ret = [0u8; 8];
        let _ = uc.mem_read(rsp, &mut ret[..if state.borrow().x64 { 8 } else { 4 }]);
        let thread = { let s = state.borrow(); s.running.last().copied().unwrap_or_else(|| s.process.first_thread()) };
        eprintln!(
            "[eh] {} ({}, thread {thread}, rsp {rsp:#x}, [rsp] {:#x})",
            fault.describe(),
            std::thread::current().name().unwrap_or("main"),
            u64::from_le_bytes(ret)
        );
    }
    if state.borrow().x64 {
        // x64: the record and context below the faulting frame; the
        // dispatcher gets them in RCX and RDX.
        let frame = fault_frame64(&fault, read_full(uc));
        let delivered = frame
            .writes
            .iter()
            .try_for_each(|(at, bytes)| uc.mem_write(*at, bytes))
            .and_then(|()| uc.reg_write(Reg::RSP, frame.base))
            .and_then(|()| uc.reg_write(Reg::RCX, frame.record))
            .and_then(|()| uc.reg_write(Reg::RDX, frame.context))
            .and_then(|()| uc.reg_write(Reg::RIP, dispatcher as u64));
        if dispatcher == 0 || delivered.is_err() {
            state.borrow_mut().error = Some(format!("{} (cannot raise it)", fault.describe()));
            return false;
        }
        return true;
    }
    let read = |uc: &Unicorn<'_, ()>, register| uc.reg_read(register).unwrap_or(0) as u32;
    let esp = read(uc, Reg::ESP);
    if std::env::var_os("OTW_TRACE_FAULTS").is_some() {
        let mut words = [0u8; 32];
        let _ = uc.mem_read(esp as u64, &mut words);
        let stack: Vec<String> = words.chunks(4).map(|w| format!("{:08x}", u32::from_le_bytes([w[0], w[1], w[2], w[3]]))).collect();
        eprintln!(
            "[eh] eax={:08x} ebx={:08x} ecx={:08x} edx={:08x} esi={:08x} edi={:08x} ebp={:08x} esp={esp:08x} stack {}",
            read(uc, Reg::EAX), read(uc, Reg::EBX), read(uc, Reg::ECX), read(uc, Reg::EDX),
            read(uc, Reg::ESI), read(uc, Reg::EDI), read(uc, Reg::EBP), stack.join(" ")
        );
    }
    // Below the faulting frame: return address, &record, &context, record, context.
    let base = esp.wrapping_sub(0x40 + 12 + RECORD_SIZE + CONTEXT_SIZE) & !0xF;
    // The faulting thread's own stack (its TIB holds the bounds).
    let (stack_base, stack_top) = {
        let tib = current_tib(&state.borrow());
        let mut bounds = [0u8; 8];
        let _ = uc.mem_read(tib as u64 + 4, &mut bounds);
        let top = u32::from_le_bytes([bounds[0], bounds[1], bounds[2], bounds[3]]);
        let bottom = u32::from_le_bytes([bounds[4], bounds[5], bounds[6], bounds[7]]);
        (bottom, top)
    };
    if dispatcher == 0 || !(stack_base + 0x1000..stack_top).contains(&base) {
        state.borrow_mut().error = Some(format!(
            "{} (cannot raise it: stack overflow)",
            fault.describe()
        ));
        return false;
    }
    let (record, context) = (base + 12, base + 12 + RECORD_SIZE);
    let mut frame = vec![0u8; (12 + RECORD_SIZE + CONTEXT_SIZE) as usize];
    let mut put = |offset: u32, value: u32| {
        frame[offset as usize..offset as usize + 4].copy_from_slice(&value.to_le_bytes());
    };
    put(0, fault.pc as u32);
    put(4, record);
    put(8, context);
    put(12, fault.code);
    put(12 + 12, fault.pc as u32);
    put(12 + 16, fault.param_count);
    put(12 + 20, fault.params[0] as u32);
    put(12 + 24, fault.params[1] as u32);
    let c = 12 + RECORD_SIZE;
    put(c, 0x0001_0007); // CONTEXT_FULL
    for (offset, register) in [
        (CTX_EDI, Reg::EDI),
        (CTX_ESI, Reg::ESI),
        (CTX_EBX, Reg::EBX),
        (CTX_EDX, Reg::EDX),
        (CTX_ECX, Reg::ECX),
        (CTX_EAX, Reg::EAX),
        (CTX_EBP, Reg::EBP),
        (CTX_EFLAGS, Reg::EFLAGS),
        (CTX_ESP, Reg::ESP),
    ] {
        put(c + offset, read(uc, register));
    }
    put(c + CTX_EIP, fault.pc as u32);
    put(c + 0xBC, CODE_SELECTOR);
    put(c + 0xC8, DATA_SELECTOR);
    let delivered = uc
        .mem_write(base as u64, &frame)
        .and_then(|()| uc.reg_write(Reg::ESP, base as u64))
        .and_then(|()| uc.reg_write(Reg::EIP, dispatcher as u64));
    if delivered.is_err() {
        state.borrow_mut().error = Some(format!("{} (cannot raise it)", fault.describe()));
        return false;
    }
    true
}

/// Run one emulation level, raising CPU faults as guest exceptions and
/// continuing in the dispatcher until the level ends.
/// Where the running thread ends now, if TerminateThread was called on
/// it (#582): as a thread, with its process (the first thread alone on
/// the CPU), or later (inside a callback).
fn terminated_here(state: &RunState<'_>) -> Option<super::terminate::Ends> {
    if !super::terminate::any() {
        return None;
    }
    let id = state.running.last().copied().unwrap_or_else(|| state.process.first_thread());
    let code = super::terminate::code_of(id)?;
    Some(super::terminate::ends(code, state.worker, state.running.len().saturating_sub(1), state.levels.len()))
}

/// At a call's thunk: the running thread, if TerminateThread was called on
/// it, ends here (#582), as one whose start routine returned (or its
/// process, as one that called ExitProcess). Whether it does.
fn end_terminated(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) -> bool {
    let ends = terminated_here(&state.borrow());
    match ends {
        Some(super::terminate::Ends::Thread(code)) => {
            state.borrow_mut().thread_signal = Some(ThreadSignal::Exit(code));
            let _ = uc.reg_write(Reg::EIP, THREAD_STOP as u64);
            true
        }
        Some(super::terminate::Ends::First(code)) => {
            let code = first_thread_ends(uc, state, code);
            end_process(state, code);
            let _ = uc.emu_stop();
            true
        }
        Some(super::terminate::Ends::Later) | None => false,
    }
}

/// The first thread ends as a thread, with `code` (#594): the process
/// goes on while it has other threads (the subsystem runs them, or waits
/// for them, until none is left). With the lock. The process's exit
/// code: the last thread's.
fn first_thread_ends(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, code: u32) -> u32 {
    let calls = state.borrow().subsystem.clone();
    let Some(calls) = calls else { return code };
    let mut memory = UnicornGuestMemory { uc, run: Some(state) };
    calls.first_thread_ended(&mut memory, code)
}

/// The process ends with `code`, from its first thread (a CPU of its
/// own's: what another thread asked for first stands, ExitProcess on a
/// thread run nested in the first one's wait or on a CPU of its own
/// while the first waited for the last thread, #594).
fn end_process(state: &Rc<RefCell<RunState<'_>>>, code: u32) {
    let mut s = state.borrow_mut();
    let request = if s.worker { None } else { *s.process.exit_request.lock().unwrap_or_else(|p| p.into_inner()) };
    let code = s.exit_code.or(request).unwrap_or(code);
    s.exit_code = Some(code);
}

/// The thread this CPU runs now.
fn running_thread(state: &RunState<'_>) -> u32 {
    state.running.last().copied().unwrap_or_else(|| state.process.first_thread())
}

/// SuspendThread on the thread this CPU runs, which is in its own code
/// (stopped there, or about to go back to it as a call returns), on a CPU
/// of its own (#642): it stops here until it is resumed, its registers
/// left in `suspend` for GetThreadContext and the crash dump, and goes on
/// from those SetThreadContext gave it, if it did. Its process ending or
/// TerminateThread on it end the stop too (the caller looks at those
/// next). Threads taking turns on one CPU are not held here: they are
/// not run while suspended (the subsystem's scheduler) and stop in their
/// waits. Whether it stopped.
fn hold_if_suspended(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) -> bool {
    if !super::suspend::any() && !super::suspend::any_parked() {
        return false;
    }
    let (id, x64, process, worker) = {
        let s = state.borrow();
        (running_thread(&s), s.x64, s.process.clone(), s.worker)
    };
    if !process.parallel {
        return false;
    }
    let ending = || process.ending.load(Ordering::SeqCst) || (!worker && process.exit_request.lock().is_ok_and(|r| r.is_some()));
    if !super::suspend::holds(id, ending()) {
        // (Registers it left in a wait of a call that has returned.)
        super::suspend::unpark(id);
        return false;
    }
    let full = if x64 { read_full(uc) } else { read_full32(uc) };
    super::suspend::park(id, full, false);
    while super::suspend::holds(id, ending()) {
        // (Without the lock, if this thread has it: at a call's return.)
        memory::idle_wait(std::time::Duration::from_millis(1));
    }
    if let Some(full) = super::suspend::unpark(id) {
        let _ = if x64 { write_full(uc, &full) } else { write_full32(uc, &full) };
    }
    true
}

fn emulate(
    uc: &mut Unicorn<'_, ()>,
    state: &Rc<RefCell<RunState<'_>>>,
    begin: u64,
    until: u32,
    timeout: u64,
    count: usize,
) -> Result<(), uc_error> {
    // Guest code runs without the subsystem lock (other threads of the
    // process may be in the system meanwhile).
    let lock = state.borrow().process.lock.clone();
    let flags = state.borrow().flags.clone();
    sync_space(uc, state);
    let run = |uc: &mut Unicorn<'_, ()>, from: u64| {
        let mut depth = lock.release_all();
        let mut pc = from;
        // The page last let run, and the rights' generation after: denied
        // there again with nothing changed since, it is not DEP's doing.
        let mut last_grant: Option<(u64, u64)> = None;
        let result = loop {
            flags.in_guest.store(true, Ordering::SeqCst);
            // Changes made before this CPU counted as running guest code.
            sync_space(uc, state);
            if let Some(slot) = state.borrow().denied_fetch.as_ref() {
                slot.store(super::space::NO_FETCH, Ordering::SeqCst);
            }
            let result = flags.run_guest(uc, pc, until as u64, timeout, count).unwrap_or_else(|| {
                let reg = if state.borrow().x64 { Reg::RIP } else { Reg::EIP };
                let _ = uc.reg_write(reg, pc);
                Ok(())
            });
            flags.in_guest.store(false, Ordering::SeqCst);
            // DEP stopped code: run it if it is code, else an access
            // violation (execute).
            // DEP: the TLB would not let a block be fetched (nothing of it
            // ran). Let code run there if it is code and start the block
            // again, else an access violation (execute).
            let denied_page = state.borrow().denied_fetch.as_ref().map(|slot| slot.swap(super::space::NO_FETCH, Ordering::SeqCst)).filter(|&page| page != super::space::NO_FETCH);
            // The block that could not be fetched starts at the restored
            // instruction pointer; the page denied is its first or, for a
            // block that runs on into the next page (wherever in its page
            // it starts), that next one. Anything else is not DEP's (a
            // denied fetch may have been a mere probe).
            let target = (result == Err(uc_error::EXCEPTION)).then(|| {
                let x64 = state.borrow().x64;
                let rip = uc.reg_read(if x64 { Reg::RIP } else { Reg::EIP }).unwrap_or(0);
                denied_target(rip, denied_page?).map(|target| (rip, target))
            }).flatten();
            if std::env::var_os("OTW_TRACE_DEP").is_some() && result.is_err() {
                let rip = program_counter(uc, state.borrow().x64);
                eprintln!("[dep] stopped: {result:?}, denied {denied_page:x?}, rip {rip:#x}, eip {:#x}, target {target:x?}", uc.reg_read(Reg::EIP).unwrap_or(0));
            }
            if let Some((rip, target)) = target {
                lock.reacquire(depth);
                let again = last_grant == Some((target, space_generation(state)));
                let syscalls = state.borrow().subsystem.clone();
                let allowed = !again && syscalls.is_some_and(|calls| allow_code(uc, state, &*calls, target));
                depth = lock.release_all();
                if allowed {
                    last_grant = Some((target, space_generation(state)));
                    pc = rip;
                    continue;
                }
                if std::env::var_os("OTW_TRACE_FAULTS").is_some() || std::env::var_os("OTW_TRACE_DEP").is_some() {
                    eprintln!("[dep] code was to run in data at {target:#x}");
                }
                state.borrow_mut().fault = Some(Fault {
                    code: crate::eh::STATUS_ACCESS_VIOLATION,
                    pc: rip,
                    params: [8, target],
                    param_count: 2,
                });
            }
            last_grant = None;
            // Stopped to apply another CPU's unmap or service an external event: go on if not ended.
            let (stopped, interrupted) = flags.take_stops(uc);
            // Or stopped because its time slice ran out (#1107).
            let sliced = flags.take_slice(uc);
            if (stopped || interrupted || sliced) && result.is_ok() {
                let (worker, process, x64) = {
                    let s = state.borrow();
                    (s.worker, s.process.clone(), s.x64)
                };
                if worker && process.ending.load(Ordering::SeqCst) {
                    break result;
                }
                if !worker {
                    if let Some(code) = *process.exit_request.lock().unwrap_or_else(|p| p.into_inner()) {
                        lock.reacquire(depth);
                        state.borrow_mut().exit_code = Some(code);
                        depth = lock.release_all();
                        break result;
                    }
                }
                // SuspendThread on a thread running its own code on a CPU
                // of its own (#642): it stops where it was stopped.
                hold_if_suspended(uc, state);
                // TerminateThread on a thread running its own code on a CPU
                // of its own (#582): it ends where it was stopped.
                let ends = terminated_here(&state.borrow());
                match ends {
                    Some(super::terminate::Ends::Thread(code)) => state.borrow_mut().thread_signal = Some(ThreadSignal::Exit(code)),
                    Some(super::terminate::Ends::First(code)) => {
                        // (The process goes on while it has other
                        // threads, #594: with the lock.)
                        lock.reacquire(depth);
                        let code = first_thread_ends(uc, state, code);
                        end_process(state, code);
                        depth = lock.release_all();
                    }
                    Some(super::terminate::Ends::Later) | None => {}
                }
                let rip = program_counter(uc, x64);
                let done = {
                    let s = state.borrow();
                    rip == until as u64
                        || s.exit_code.is_some()
                        || s.error.is_some()
                        || s.thread_signal.is_some()
                        || s.fault.is_some()
                        || s.resume.is_some()
                };
                if done {
                    if interrupted && state.borrow().exit_code.is_none() {
                        flags.interrupt.store(true, Ordering::SeqCst);
                        flags.stop.store(true, Ordering::SeqCst);
                    }
                    break result;
                }
                if interrupted {
                    lock.reacquire(depth);
                    let syscalls = state.borrow().subsystem.clone();
                    if let Some(calls) = syscalls {
                        let mut memory = UnicornGuestMemory { uc, run: Some(state) };
                        if let Some(code) = calls.interrupted(&mut memory) {
                            if worker {
                                process.exit_request.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert(code);
                                process.ending.store(true, Ordering::SeqCst);
                                process.space.interrupt();
                                depth = lock.release_all();
                                break result;
                            } else if state.borrow().exit_code.is_none() {
                                state.borrow_mut().exit_code = Some(code);
                            }
                        }
                    }
                    let stop_now = {
                        let s = state.borrow();
                        s.exit_code.is_some() || s.error.is_some() || (worker && process.ending.load(Ordering::SeqCst))
                    };
                    depth = lock.release_all();
                    if stop_now {
                        break result;
                    }
                }
                if sliced {
                    // The other threads have their turns (#1107): this
                    // one goes on from here afterwards, unless the
                    // process ended or the thread was ended meanwhile.
                    lock.reacquire(depth);
                    let syscalls = state.borrow().subsystem.clone();
                    if let Some(calls) = syscalls {
                        state.borrow_mut().own_code = true;
                        let mut memory = UnicornGuestMemory { uc, run: Some(state) };
                        calls.slice_ended(&mut memory);
                        state.borrow_mut().own_code = false;
                    }
                    let stop_now = {
                        let s = state.borrow();
                        s.exit_code.is_some() || s.error.is_some() || s.thread_signal.is_some() || s.resume.is_some()
                    };
                    depth = lock.release_all();
                    if stop_now {
                        break result;
                    }
                }
                pc = program_counter(uc, x64);
                continue;
            }
            break result;
        };
        lock.reacquire(depth);
        result
    };
    let mut result = run(uc, begin);
    while result.is_err() && deliver_fault(uc, state) {
        let pc = program_counter(uc, state.borrow().x64);
        result = run(uc, pc);
    }
    if result.is_err() {
        let mut run = state.borrow_mut();
        if let Some(fault) = run.fault.take() {
            if run.error.is_none() && run.exit_code.is_none() {
                run.error = Some(format!("invalid memory access: {}", fault.describe()));
            }
        }
    }
    result
}

/// Where the CPU is: all of RIP in a 64-bit process (code may run above
/// 4 GiB: a program mapped at its preferred base there, #129), EIP else.
fn program_counter(uc: &Unicorn<'_, ()>, x64: bool) -> u64 {
    uc.reg_read(if x64 { Reg::RIP } else { Reg::EIP }).unwrap_or(0)
}

/// Whether the engine runs 64-bit code (Unicorn's own mode).
fn engine_x64(uc: &Unicorn<'_, ()>) -> bool {
    uc.ctl_get_mode().is_ok_and(|mode| mode == Mode::MODE_64)
}

/// Where the stack is: RSP in a 64-bit engine, ESP in a 32-bit one.
/// Unicorn has no RSP in 32-bit mode: a read gives 0 and prints a
/// deprecation warning ("register accessing on id 44") on every call, a
/// million lines in a 32-bit Firefox run (#361).
fn stack_pointer(uc: &Unicorn<'_, ()>) -> u64 {
    uc.reg_read(if engine_x64(uc) { Reg::RSP } else { Reg::ESP }).unwrap_or(0)
}

/// Write a resume target into the CPU registers.
const FULL_GPRS: [Reg; 16] = [
    Reg::RAX, Reg::RCX, Reg::RDX, Reg::RBX, Reg::RSP, Reg::RBP, Reg::RSI, Reg::RDI,
    Reg::R8, Reg::R9, Reg::R10, Reg::R11, Reg::R12, Reg::R13, Reg::R14, Reg::R15,
];
const XMMS: [Reg; 16] = [
    Reg::XMM0, Reg::XMM1, Reg::XMM2, Reg::XMM3, Reg::XMM4, Reg::XMM5, Reg::XMM6, Reg::XMM7,
    Reg::XMM8, Reg::XMM9, Reg::XMM10, Reg::XMM11, Reg::XMM12, Reg::XMM13, Reg::XMM14, Reg::XMM15,
];

fn read_full(uc: &Unicorn<'_, ()>) -> memory::FullRegisters {
    let mut full = memory::FullRegisters::default();
    for (slot, register) in FULL_GPRS.iter().enumerate() {
        full.gpr[slot] = uc.reg_read(*register).unwrap_or(0);
    }
    full.rip = uc.reg_read(Reg::RIP).unwrap_or(0);
    full.eflags = uc.reg_read(Reg::EFLAGS).unwrap_or(0x202);
    full.mxcsr = uc.reg_read(Reg::MXCSR).unwrap_or(0x1F80) as u32;
    for (slot, register) in XMMS.iter().enumerate() {
        if let Ok(bytes) = uc.reg_read_long(*register) {
            let n = bytes.len().min(16);
            full.xmm[slot][..n].copy_from_slice(&bytes[..n]);
        }
    }
    full
}

/// A 32-bit thread's registers in [`memory::FullRegisters`]' places
/// (CONTEXT order, EIP as RIP): Unicorn's x86 mode has no 64-bit
/// registers to read (#508).
fn read_full32(uc: &Unicorn<'_, ()>) -> memory::FullRegisters {
    let mut full = memory::FullRegisters::default();
    for (slot, register) in [Reg::EAX, Reg::ECX, Reg::EDX, Reg::EBX, Reg::ESP, Reg::EBP, Reg::ESI, Reg::EDI].into_iter().enumerate() {
        full.gpr[slot] = uc.reg_read(register).unwrap_or(0) & 0xFFFF_FFFF;
    }
    full.rip = uc.reg_read(Reg::EIP).unwrap_or(0) & 0xFFFF_FFFF;
    full.eflags = uc.reg_read(Reg::EFLAGS).unwrap_or(0x202) & 0xFFFF_FFFF;
    full
}

/// [`write_full`] for a 32-bit thread (#642: SetThreadContext): the
/// registers [`read_full32`] reads.
fn write_full32(uc: &mut Unicorn<'_, ()>, full: &memory::FullRegisters) -> Result<(), uc_error> {
    for (slot, register) in [Reg::EAX, Reg::ECX, Reg::EDX, Reg::EBX, Reg::ESP, Reg::EBP, Reg::ESI, Reg::EDI].into_iter().enumerate() {
        uc.reg_write(register, full.gpr[slot] & 0xFFFF_FFFF)?;
    }
    uc.reg_write(Reg::EFLAGS, (full.eflags & 0xFFFF_FFFF) | 0x2)?;
    uc.reg_write(Reg::EIP, full.rip & 0xFFFF_FFFF)
}

fn write_full(uc: &mut Unicorn<'_, ()>, full: &memory::FullRegisters) -> Result<(), uc_error> {
    for (slot, register) in FULL_GPRS.iter().enumerate() {
        uc.reg_write(*register, full.gpr[slot])?;
    }
    uc.reg_write(Reg::EFLAGS, full.eflags | 0x2)?;
    let _ = uc.reg_write(Reg::MXCSR, full.mxcsr as u64);
    for (slot, register) in XMMS.iter().enumerate() {
        uc.reg_write_long(*register, &full.xmm[slot])?;
    }
    uc.reg_write(Reg::RIP, full.rip)
}

fn apply_resume_full(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, resume: &memory::Resume) -> Result<(), uc_error> {
    let full = state.borrow_mut().resume_full.take();
    match full {
        Some(full) => write_full(uc, &full),
        None => apply_resume(uc, resume),
    }
}

fn apply_resume(uc: &mut Unicorn<'_, ()>, resume: &memory::Resume) -> Result<(), uc_error> {
    if let Some([eax, ebx, ecx, edx, esi, edi]) = resume.regs {
        for (register, value) in [
            (Reg::EAX, eax),
            (Reg::EBX, ebx),
            (Reg::ECX, ecx),
            (Reg::EDX, edx),
            (Reg::ESI, esi),
            (Reg::EDI, edi),
        ] {
            uc.reg_write(register, value as u64)?;
        }
    }
    uc.reg_write(Reg::ESP, resume.esp as u64)?;
    uc.reg_write(Reg::EBP, resume.ebp as u64)?;
    uc.reg_write(Reg::EIP, resume.eip as u64)
}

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
/// catches). True when the level ends.
fn leave_left_levels(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, thunk: u64, sp: u32) -> bool {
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
    if !super::levels::left_level(Some(u64::from(boundary)), u64::from(sp), limit, base) {
        return false;
    }
    let resume = if x64 {
        let mut full = read_full(uc);
        full.rip = thunk;
        let resume = memory::Resume { eip: thunk as u32, esp: full.gpr[4] as u32, ebp: full.gpr[5] as u32, regs: None };
        state.borrow_mut().resume_full = Some(full);
        resume
    } else {
        let reg = |register: Reg| uc.reg_read(register).unwrap_or(0) as u32;
        memory::Resume {
            eip: thunk as u32,
            esp: sp,
            ebp: reg(Reg::EBP),
            regs: Some([reg(Reg::EAX), reg(Reg::EBX), reg(Reg::ECX), reg(Reg::EDX), reg(Reg::ESI), reg(Reg::EDI)]),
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
fn resume_belongs_here(state: &RunState<'_>, resume: &memory::Resume) -> bool {
    match state.levels.last() {
        Some(boundary) => resume.esp < *boundary,
        None => true,
    }
}

/// As [`left_callback`] for a 64-bit callback: every register, the
/// sentinel as the instruction pointer.
fn left_callback64(uc: &Unicorn<'_, ()>, rsp: u32) -> Option<(memory::Resume, Option<memory::FullRegisters>)> {
    let full = read_full(uc);
    (full.gpr[4] > rsp as u64).then(|| {
        let resume = memory::Resume { eip: SENTINEL_BASE, esp: full.gpr[4] as u32, ebp: full.gpr[5] as u32, regs: None };
        (resume, Some(full))
    })
}

struct UnicornGuestMemory<'u, 'uc, 's, 'a> {
    uc: &'u mut Unicorn<'uc, ()>,
    run: Option<&'s Rc<RefCell<RunState<'a>>>>,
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
fn left_callback(uc: &Unicorn<'_, ()>, esp: u32) -> Option<memory::Resume> {
    let reg = |register: Reg| uc.reg_read(register).unwrap_or(0) as u32;
    let now = reg(Reg::ESP);
    (now > esp).then(|| memory::Resume {
        eip: SENTINEL_BASE,
        esp: now,
        ebp: reg(Reg::EBP),
        regs: Some([reg(Reg::EAX), reg(Reg::EBX), reg(Reg::ECX), reg(Reg::EDX), reg(Reg::ESI), reg(Reg::EDI)]),
    })
}

/// Deepest Rust-to-guest callback nesting. Unicorn itself allows 64 levels.
const MAX_CALLBACK_DEPTH: usize = 48;

impl UnicornGuestMemory<'_, '_, '_, '_> {
    /// A free range of `size` bytes from `preferred` up (or from 256 MiB
    /// at 64 KiB granularity), below the address space's limit.
    fn find_free(&self, preferred: u32, size: u64) -> Option<u64> {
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
    fn call_guest_full(&mut self, func: u64, args: &[u64], ebp: Option<u32>, ecx: Option<u32>) -> Option<u64> {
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
        let esp = saved[7] as u32;
        if x64 {
            // The x64 convention: RCX, RDX, R8, R9, then the stack above a
            // 32-byte home area; RSP is 8 off 16-byte alignment at entry.
            let slots = args.len().max(4) as u32;
            let frame = ((esp.wrapping_sub(0x80 + 8 * (slots + 1))) & !0xF).wrapping_sub(8);
            let mut bytes = vec![0u8; 8 * (slots as usize + 1)];
            bytes[..8].copy_from_slice(&(SENTINEL_BASE as u64).to_le_bytes());
            for (index, arg) in args.iter().enumerate().skip(4) {
                bytes[8 + index * 8..16 + index * 8].copy_from_slice(&arg.to_le_bytes());
            }
            self.uc.mem_write(frame as u64, &bytes).ok()?;
            self.uc.reg_write(Reg::RSP, frame as u64).ok()?;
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
            state.levels.push(esp);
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
            left_callback64(self.uc, esp)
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
    fn create_thread64(&mut self, entry: u32, param: u32, stack: u32, top: u32, teb: u32) -> Option<u32> {
        let run = self.run?;
        let process = run.borrow().process.clone();
        let subsystem = run.borrow().subsystem.clone();
        let id = process.new_thread_id(subsystem.as_ref());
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
    fn run_slot(&mut self, mut slot: ThreadSlot) -> Option<ThreadRun> {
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
fn drain_strands(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) {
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
    /// This CPU's mappings brought up to date (`keep_up`).
    fn keep_up(&mut self) {
        if let Some(run) = self.run {
            keep_up(self.uc, run);
        }
    }
}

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
        crate::cpu::read_guest(self.uc, va, len)
    }

    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.keep_up();
        self.uc.mem_write(va, bytes).ok()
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
            if let Some(outcome) = space.compare_exchange_u32(va as u64, current, new) {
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
        let (index, tibs, x64) = {
            let state = run.borrow();
            let mut templates = state.process.tls_templates.lock().unwrap_or_else(|p| p.into_inner());
            templates.push(template.to_vec());
            let count = templates.len() as u32;
            drop(templates);
            let tibs = state.process.tibs().clone();
            (count - 1, tibs, state.x64)
        };
        let width = if x64 { 8 } else { 4 };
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
        let stack_size = align_up(stack_size.clamp(0x1_0000, 0x100_0000), PAGE_SIZE);
        let stack = self.map_region(0x1000_0000, stack_size)?;
        let tib = self.map_region(0x1000_0000, if run.borrow().x64 { TEB64_SIZE } else { PAGE_SIZE })?;
        let top = stack + stack_size;
        if run.borrow().x64 {
            return self.create_thread64(entry, param, stack, top, tib);
        }
        // Its id now: its thread block names it (NT programs, #112).
        let process = run.borrow().process.clone();
        let subsystem = run.borrow().subsystem.clone();
        let id = process.new_thread_id(subsystem.as_ref());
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
            });
            state.resume_full = Some(registers);
        }
    }

    fn set_full_registers(&mut self, registers: &memory::FullRegisters) {
        let rip = self.uc.reg_read(Reg::RIP).unwrap_or(0);
        let mut registers = registers.clone();
        registers.rip = rip;
        let _ = write_full(self.uc, &registers);
    }

    fn full_registers(&mut self) -> Option<memory::FullRegisters> {
        Some(read_full(self.uc))
    }

    fn callback_levels(&self) -> Vec<u32> {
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

fn align_down(value: u32, alignment: u32) -> u32 {
    value & !(alignment - 1)
}

fn align_up(value: u32, alignment: u32) -> u32 {
    align_down(value.wrapping_add(alignment - 1), alignment)
}

fn read_guest_u32(uc: &Unicorn<'_, ()>, va: u32) -> Result<u32, uc_error> {
    let mut bytes = [0u8; 4];
    uc.mem_read(va as u64, &mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn abort(state: &Rc<RefCell<RunState<'_>>>, uc: &mut Unicorn<'_, ()>, message: String) {
    {
        let state = state.borrow();
        let recent = state.process.recent.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(recent) = recent.as_ref() {
            let thread = state.running.last().copied().unwrap_or_else(|| state.process.first_thread());
            eprintln!("[calls] {message}; the last calls:\n{}", recent.report(thread));
        }
    }
    state.borrow_mut().error = Some(message);
    let _ = uc.emu_stop();
}

/// Initialise the Win95 globals that the real loader passes to KERNEL32's
/// private boot entry point. The values are synthetic, but every API called
/// by the guest remains genuine KERNEL32 machine code.
fn init_win95_state<'a>(process: &Image, uc: &mut Unicorn<'a, ()>, state: &Rc<RefCell<RunState<'a>>>) -> Result<(), RunError> {
    map_in(uc, state, WIN95_STATE_BASE as u64, WIN95_STATE_SIZE as u64)
        .map_err(|error| RunError::Unicorn("mapping Win95 loader state", error))?;
    let state = vec![0u8; WIN95_STATE_SIZE as usize];
    uc.mem_write(WIN95_STATE_BASE as u64, &state)
        .map_err(|error| RunError::Unicorn("clearing Win95 loader state", error))?;
    // The PEB NT programs find at FS:[0x30] (+0x3000): its ProcessParameters
    // an all-zero RTL_USER_PROCESS_PARAMETERS in the block's tail (the UCRT
    // reads its flags as a program ends).
    uc.mem_write((WIN95_STATE_BASE + 0x3000 + 0x10) as u64, &(WIN95_STATE_BASE + 0x3600).to_le_bytes())
        .map_err(|error| RunError::Unicorn("initialising the PEB", error))?;

    // Build a cyclic free list for KERNEL32's private thunk allocator. Genuine
    // code allocates four blocks, writes encoded handles into them and frees
    // them again; a real Win95 thread receives this list from the loader.
    for index in 0..LOCAL_HANDLE_COUNT {
        let block = LOCAL_HANDLE_LIST_BASE + (index * 8) as u32;
        let next = if index + 1 == LOCAL_HANDLE_COUNT {
            LOCAL_HANDLE_LIST_BASE
        } else {
            block + 8
        };
        uc.mem_write(block as u64, &next.to_le_bytes())
            .map_err(|error| RunError::Unicorn("writing synthetic thunk free list", error))?;
    }

    // bffbc27c points at a holder whose first dword is the process database
    // pointer; bff7a84f (used by GetModuleHandle-style paths) dereferences it
    // and walks the module list. A zeroed PDB makes the walk return "not
    // found" instead of faulting.
    let pdb = WIN95_STATE_BASE;
    let pdb_holder = WIN95_STATE_BASE + 0x100;
    let module_holder = WIN95_STATE_BASE + 0x200;
    let thunk_table = WIN95_STATE_BASE + 0x300;
    let command_line_fallback = WIN95_STATE_BASE + 0x400;
    let heap_holder = WIN95_STATE_BASE + 0x500;
    let system_directory = WIN95_STATE_BASE + 0x600;
    let module_database = WIN95_STATE_BASE + 0x800;
    let resource_table = WIN95_STATE_BASE + 0xa00;
    let vmm_list = WIN95_STATE_BASE + 0xc00;
    let command_line = process.command_line_va;
    // Private KERNEL32 module helpers dereference the PDB's first field before
    // decrementing a refcount at PDB+0x10. A self-reference keeps that walk in
    // synthetic state instead of faulting at address zero.
    uc.mem_write(pdb as u64, &pdb.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic PDB self-reference", error))?;
    // Private process-snapshot helpers copy PDB+0x60 into their output record
    // and then dereference it at +0x28. Self-reference keeps that walk inside
    // synthetic state.
    uc.mem_write((pdb + 0x60) as u64, &pdb.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic PDB snapshot pointer", error))?;
    // GetCommandLineA reads PDB+0xbc, falling back to *(PDB+0x40)+8.
    uc.mem_write((pdb + 0xbc) as u64, &command_line.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic command line pointer", error))?;
    uc.mem_write((pdb + 0x40) as u64, &command_line_fallback.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic command line holder", error))?;
    uc.mem_write(
        (command_line_fallback + 8) as u64,
        &command_line.to_le_bytes(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic command line fallback", error))?;
    // GlobalAlloc/LocalAlloc read the process heap descriptor from PDB+0x18.
    uc.mem_write((pdb + 0x18) as u64, &heap_holder.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic heap pointer", error))?;
    uc.mem_write(pdb_holder as u64, &pdb.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic PDB pointer", error))?;
    uc.mem_write(module_holder as u64, &pdb.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic module pointer", error))?;
    // bffbc294 is the synthetic module database consulted by private KERNEL32
    // query helpers. The real one carries the 16-bit module signature 'HI' at
    // offset 0x72; without it KERNEL32 treats the pointer as invalid.
    uc.mem_write((module_database + 0x72) as u64, b"HI".as_slice())
        .map_err(|error| RunError::Unicorn("writing synthetic module signature", error))?;
    // bff78120 passes module_database+0x4c as a refcounted handle to
    // bff74340, which decrements [handle+0x10].
    uc.mem_write(
        (module_database + 0x4c) as u64,
        &module_database.to_le_bytes(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic module handle", error))?;
    // Make bff7435b accept the synthetic module immediately, avoiding its
    // private VMM service 0x2a001d path.
    uc.mem_write((module_database + 0x08) as u64, &pdb.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic module owner", error))?;
    // The private allocator treats +0x08 as a list head and +0x10 as the next
    // block pointer. A self-terminating list makes the walk return failure
    // instead of dereferencing an uninitialised pointer.
    uc.mem_write(
        (module_database + 0x10) as u64,
        &(module_database + 0x0c).to_le_bytes(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic module list end", error))?;
    // Setting flag bit 0 skips the refcounted handle release at bff7811b;
    // leaving bit 0x40 clear avoids the private VMM allocation service.
    uc.mem_write((module_database + 0x70) as u64, &0x49u32.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic module flags", error))?;

    // bffbc1e0 is the resource table consulted when KERNEL32 resolves a
    // resource in its own module. A synthetic empty table makes the lookup
    // return "not found" instead of dereferencing the uninitialised pointer.
    uc.mem_write(
        resource_table as u64,
        &(resource_table + 0x10).to_le_bytes(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic resource table", error))?;
    uc.mem_write(
        (resource_table + 0x14) as u64,
        &(resource_table + 0x100).to_le_bytes(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic resource base", error))?;

    // bffbf77c heads a VMM-maintained list of system objects. An empty list
    // makes private KERNEL32 state snapshots skip the optional object walk.
    uc.mem_write(vmm_list as u64, &(vmm_list + 0x04).to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic VMM list", error))?;
    uc.mem_write((vmm_list + 0x04) as u64, &(vmm_list + 0x08).to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic VMM list node", error))?;

    // Private KERNEL32 registry helpers read the system directory string from
    // bffbfb10 and call lstrlenA on it; the real loader fills this during boot.
    uc.mem_write(system_directory as u64, b"C:\\WINDOWS\\SYSTEM\0".as_slice())
        .map_err(|error| RunError::Unicorn("writing synthetic system directory", error))?;

    // KERNEL32's generated 16/32-bit thunks index this table with a small
    // selector number (typically 0x38). Keep every entry mapped and valid.
    let table = vec![WIN95_STATE_BASE; 0x100];
    uc.mem_write(
        thunk_table as u64,
        &table
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic thunk table", error))?;

    let modules = &process.modules;
    let module = modules
        .iter()
        .find(|module| module.name.eq_ignore_ascii_case("kernel32.dll"));
    let Some(module) = module else {
        return Ok(());
    };
    for (rva, value) in [
        // KERNEL32's own module handle and its synthetic resource table.
        (0x4c016, module.image.image_base),
        (0x4c1e0, resource_table),
        (0x4f77c, vmm_list),
        (0x4c278, pdb_holder),
        (0x4c27c, pdb_holder),
        (0x4c280, module_holder),
        (0x4c44c, thunk_table),
        (0x4fb10, system_directory),
        (0x4c294, module_database),
    ] {
        let va = module.image.image_base.wrapping_add(rva);
        uc.mem_write(va as u64, &value.to_le_bytes())
            .map_err(|error| RunError::Unicorn("writing Win95 KERNEL32 globals", error))?;
    }

    // USER32's private flat-thunk patcher copies a template into its .data
    // section and reads the selector table pointer from [thunk - 0x3a]. The
    // real loader fills that slot; point it at the synthetic table so the
    // generated thunk can index it without touching unmapped low memory.
    if let Some(user32) = modules
        .iter()
        .find(|module| module.name.eq_ignore_ascii_case("user32.dll"))
    {
        for rva in [0x701c, 0x7090] {
            let slot = user32.image.image_base.wrapping_add(rva);
            uc.mem_write(slot as u64, &thunk_table.to_le_bytes())
                .map_err(|error| RunError::Unicorn("writing USER32 thunk table pointer", error))?;
        }
    }
    if let Some(gdi32) = modules
        .iter()
        .find(|module| module.name.eq_ignore_ascii_case("gdi32.dll"))
    {
        let slot = gdi32.image.image_base.wrapping_add(0x1b01c);
        uc.mem_write(slot as u64, &thunk_table.to_le_bytes())
            .map_err(|error| RunError::Unicorn("writing GDI32 thunk table pointer", error))?;
    }
    Ok(())
}

/// Run a program to completion.
pub fn run<'a>(
    image: &Image,
    syscalls: Rc<dyn SystemCalls>,
    pump: Option<Box<dyn FnMut(bool) + 'a>>,
) -> Result<RunResult, RunError> {
    let mut process = Process::new(image, syscalls, pump, false)?;
    loop {
        if let Some(result) = process.resume()? {
            return Ok(result);
        }
    }
}

/// A loaded program with its own CPU. [`Process::resume`] runs it until it
/// exits or, when yielding is enabled, until it waits for messages with
/// nothing to do; the next `resume` continues where it stopped.
pub struct Process<'a>(ProcessBackend<'a>);

enum ProcessBackend<'a> {
    X86(X86Process<'a>),
    Arm64(super::cpu_arm64::Process<'a>),
}

struct X86Process<'a> {
    uc: Unicorn<'a, ()>,
    state: Rc<RefCell<RunState<'a>>>,
    code_trace: Rc<RefCell<VecDeque<String>>>,
    trace_code: bool,
    entry: u64,
    started: bool,
}

impl Drop for X86Process<'_> {
    fn drop(&mut self) {
        let process = self.state.borrow().process.clone();
        // Threads still parked on host stacks of their own (a process
        // dropped while it runs) leave them first (#489).
        {
            let _hold = super::lock::Hold::new(&process.lock);
            drain_strands(&mut self.uc, &self.state);
        }
        // The subsystem tells what it noticed (`SystemCalls::ended`).
        let subsystem = self.state.borrow().subsystem.clone();
        if let Some(subsystem) = subsystem {
            // With the lock: the other threads still run (#936).
            super::syscall::tell_ended(&process.lock, &*subsystem);
        }
        // The other threads stop; the space forgets this CPU; the host
        // thread gives up the process's lock.
        process.end();
        let _hold = super::lock::Hold::new(&process.lock);
        if let Some(cursor) = self.state.borrow().cursor {
            process.space.detach(cursor);
        }
    }
}

impl<'a> Process<'a> {
    /// Map the program, install the API hooks and run DLL initialisation.
    pub fn new(
        image: &Image,
        syscalls: Rc<dyn SystemCalls>,
        pump: Option<Box<dyn FnMut(bool) + 'a>>,
        can_yield: bool,
    ) -> Result<Self, RunError> {
        if image.main().is_arm64() {
            return super::cpu_arm64::Process::new(image, syscalls, pump, can_yield)
                .map(|p| Self(ProcessBackend::Arm64(p)));
        }
        let process = build(image, syscalls, pump)?;
        process.state.borrow_mut().can_yield = can_yield;
        Ok(Self(ProcessBackend::X86(process)))
    }

    /// Run until the program exits (`Some`) or yields (`None`).
    pub fn resume(&mut self) -> Result<Option<RunResult>, RunError> {
        match &mut self.0 {
            ProcessBackend::X86(process) => process.resume(),
            ProcessBackend::Arm64(process) => process.resume(),
        }
    }
}

impl<'a> X86Process<'a> {
    fn resume(&mut self) -> Result<Option<RunResult>, RunError> {
        // In the system for this process (the lock is given up while its
        // guest code runs).
        let lock = self.state.borrow().process.lock.clone();
        let _hold = super::lock::Hold::new(&lock);
        if !self.started {
            if let Some(exit_code) = self.state.borrow().exit_code {
                return Ok(Some(RunResult { exit_code, api_calls: 0 }));
            }
        }
        let begin = if self.started {
            let pc = program_counter(&self.uc, self.state.borrow().x64);
            if pc == YIELD_ADDRESS as u64 {
                self.state.borrow().yield_eip.into()
            } else {
                pc
            }
        } else {
            self.started = true;
            self.entry
        };
        self.state.borrow_mut().yielded = false;
        let state = self.state.clone();
        let uc = &mut self.uc;
        let mut emulation = emulate(
            uc,
            &state,
            begin,
            YIELD_ADDRESS,
            TIMEOUT_SECONDS * SECOND_SCALE,
            MAX_INSTRUCTIONS,
        );
        // An exception handled in the main program's frames stops emulation
        // from inside a callback; continue at the handler's target.
        loop {
            let resume = {
                let mut run = state.borrow_mut();
                if run.error.is_some() || run.exit_code.is_some() || run.yielded {
                    None
                } else {
                    run.resume.take()
                }
            };
            let Some(resume) = resume else {
                break;
            };
            if let Err(error) = apply_resume_full(uc, &state, &resume) {
                return Err(RunError::Unicorn("resuming after an exception", error));
            }
            emulation = emulate(
                uc,
                &state,
                resume.eip.into(),
                YIELD_ADDRESS,
                TIMEOUT_SECONDS * SECOND_SCALE,
                MAX_INSTRUCTIONS,
            );
        }

        // The process ends unless it only yielded: its threads' host
        // stacks end with it, here, while everything they use is whole.
        let ended = {
            let state = state.borrow();
            state.error.is_some() || state.exit_code.is_some() || !state.yielded
        };
        if ended {
            drain_strands(uc, &state);
        }
        let state = state.borrow();
        if let Some(error) = &state.error {
            return Err(RunError::Guest(error.clone()));
        }
        if state.yielded && state.exit_code.is_none() {
            return Ok(None);
        }
        if let Err(error) = emulation {
            if self.trace_code {
                eprintln!("last instructions before guest emulation error:");
                for line in self.code_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            if std::env::var_os("OTW_TRACE_FAULTS").is_some() {
                let rip = self.uc.pc_read().unwrap_or(0);
                let mut bytes = [0u8; 16];
                let _ = self.uc.mem_read(rip, &mut bytes);
                eprintln!("[eh] {error:?} at {rip:#x}: {bytes:02x?}");
            }
            return Err(RunError::Unicorn("emulating guest code", error));
        }

        let exit_code = if let Some(exit_code) = state.exit_code {
            exit_code
        } else {
            let eip = uc.reg_read(Reg::EIP).unwrap_or(0);
            if self.trace_code {
                eprintln!("last instructions before guest returned without ExitProcess (eip={eip:#010x}):");
                for line in self.code_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            eprintln!("guest stopped without calling ExitProcess (eip={eip:#010x})");
            return Err(RunError::NoExit);
        };
        Ok(Some(RunResult {
            exit_code,
            api_calls: state.api_calls,
        }))
    }
}

/// The address DEP stopped a block at `rip` for, given the page its TLB
/// would not let run code: the block's own page (from `rip` itself) or
/// the next page, which a block starting anywhere in its page may run
/// into (Firefox's JIT code ran from 0x...f8a into a page it had just made
/// writable and runnable again). `None` for any other page.
fn denied_target(rip: u64, denied_page: u64) -> Option<u64> {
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
fn parallel_threads() -> bool {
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

/// Tests: locked instructions translated as host atomics while the guard
/// lives (`otw_set_parallel_cpus` is one flag for the whole process, read
/// whenever a block is looked up: tests that set it take turns).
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

#[cfg(test)]
impl Drop for ParallelCpus {
    fn drop(&mut self) {
        unsafe extern "C" {
            fn otw_set_parallel_cpus(parallel: i32);
        }
        // SAFETY: as in `hold`.
        unsafe { otw_set_parallel_cpus(0) };
    }
}

/// A hook entered from guest code: the CPU is in the system (not running
/// guest code) and holds the lock, and has applied other CPUs' memory
/// changes; on leaving it applies those made meanwhile and goes back to
/// guest code.
struct HookEntry<'a> {
    run: Rc<RefCell<RunState<'a>>>,
    /// The CPU's address space and its place in it, held here so that
    /// leaving always catches up, whatever has the run state borrowed.
    space: Option<(Arc<super::space::AddressSpace>, super::space::Cursor)>,
    _hold: super::lock::Hold,
    flags: Arc<super::space::CpuFlags>,
    /// The CPU's engine, stopped on the way out if a stop came meanwhile.
    engine: usize,
}

impl<'a> HookEntry<'a> {
    fn new(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'a>>>, lock: &Arc<BigLock>) -> Self {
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
    fn into_inner(self) -> T {
        self.0
    }
}

/// Where a thread on a CPU of its own starts.
#[derive(Clone, Copy)]
struct WorkerStart {
    id: u32,
    entry: u32,
    /// In RCX for a 64-bit thread; a 32-bit one has it on its stack.
    param: u32,
    /// The stack pointer, a return address to the thread-end thunk at it.
    sp: u32,
    /// The thread block: GS base (64-bit), FS base (32-bit).
    teb: u32,
    /// A 32-bit thread's GDT (`gdt32`, FS based at `teb`).
    gdt: u32,
}

/// Start a thread on a CPU and host thread of its own.
fn spawn_worker(run: &Rc<RefCell<RunState<'_>>>, start: WorkerStart) -> bool {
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
fn thread_cpu<'a>(x64: bool) -> Result<Unicorn<'a, ()>, RunError> {
    let mut uc = Unicorn::new(Arch::X86, if x64 { Mode::MODE_64 } else { Mode::MODE_32 }).map_err(|error| RunError::Unicorn("creating a CPU", error))?;
    hide_sse42(&mut uc, x64).map_err(|error| RunError::Unicorn("hooking CPUID", error))?;
    Ok(uc)
}

/// A thread's registers on a CPU of its own, before its start routine
/// runs: a 64-bit one's TEB through the GS base and its parameter in RCX;
/// a 32-bit one's TIB through FS from its own GDT (its parameter is on
/// its stack); the x87 state a Windows thread starts with.
fn start_registers(uc: &mut Unicorn<'_, ()>, x64: bool, start: WorkerStart) -> Result<(), uc_error> {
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
    uc.reg_write(Reg::FPCW, 0x027F)
}

/// What a new CPU for a thread of the process needs.
struct Recipe {
    iat: super::iat::Iat,
    syscalls: Rc<dyn SystemCalls>,
    thunk_end: u32,
    /// A 64-bit process; a 32-bit one's is large address aware.
    x64: bool,
    large_address_aware: bool,
}

/// Install the hooks through which the system runs: calls through the
/// import thunks, faults, interrupts, and the debugging traces.
fn install_hooks<'a>(
    uc: &mut Unicorn<'a, ()>,
    state: &Rc<RefCell<RunState<'a>>>,
    iat: &super::iat::Iat,
    syscalls: Rc<dyn SystemCalls>,
    thunk_end: u32,
) -> Result<(Rc<RefCell<VecDeque<String>>>, bool), RunError> {
    let thunk_lock = state.borrow().process.lock.clone();
    let thunk_state = state.clone();
    let thunk_iat = iat.clone();
    let thunk_calls = syscalls.clone();
    {
        // `syscall` (NTDLL's stubs, and a sandbox's copies of them): on to
        // the thunk of the function its service number names, with RCX
        // back from R10, as though the stub had called it. The helper adds
        // the instruction's length to RIP after the hook.
        let service_state = state.clone();
        let service_lock = state.borrow().process.lock.clone();
        uc.add_insn_sys_hook(unicorn_engine::X86Insn::SYSCALL, 1, 0, move |uc| {
            let service = uc.reg_read(unicorn_engine::RegisterX86::RAX).unwrap_or(u64::MAX) as u32;
            let thunk = {
                let _entry = HookEntry::new(uc, &service_state, &service_lock);
                syscalls.service_thunk(service)
            };
            match thunk {
                Some(thunk) => {
                    let r10 = uc.reg_read(unicorn_engine::RegisterX86::R10).unwrap_or(0);
                    let _ = uc.reg_write(unicorn_engine::RegisterX86::RCX, r10);
                    let _ = uc.reg_write(unicorn_engine::RegisterX86::RIP, thunk.wrapping_sub(2));
                }
                None => {
                    // STATUS_INVALID_SYSTEM_SERVICE, as Windows answers.
                    let _ = uc.reg_write(unicorn_engine::RegisterX86::RAX, 0xC000_001C);
                }
            }
        })
        .map_err(|error| RunError::Unicorn("installing the syscall hook", error))?;
    }
    // OTW_TRACE_API=1 traces every call; a comma-separated list of names
    // traces only those functions.
    let trace_filter: Option<Vec<String>> = std::env::var("OTW_TRACE_API")
        .ok()
        .filter(|v| v != "1")
        .map(|v| v.split(',').map(|n| n.trim().to_string()).collect());
    let trace_api = std::env::var_os("OTW_TRACE_API").is_some();
    // OTW_STACK_AT=Name,...: a rough backtrace at each call of those.
    let stack_at = std::env::var("OTW_STACK_AT").ok();
    let trace_results = std::env::var_os("OTW_TRACE_RESULTS").is_some();
    let trace_code = std::env::var_os("OTW_TRACE_CODE").is_some();
    let code_trace = Rc::new(RefCell::new(VecDeque::<String>::new()));
    // OTW_TRACE_PC=addr,addr,...: show the registers whenever those
    // instructions run (a debugging breakpoint that does not stop).
    if let Ok(list) = std::env::var("OTW_TRACE_PC") {
        let trace_state = state.clone();
        for address in list.split(',').filter_map(|a| u64::from_str_radix(a.trim().trim_start_matches("0x"), 16).ok()) {
            let trace_state = trace_state.clone();
            let _ = uc.add_code_hook(address, address, move |uc, at, _| {
                let read = |r| uc.reg_read(r).unwrap_or(0);
                let thread = trace_state.borrow().running.last().copied().unwrap_or(0);
                let mut ret = [0u8; 8];
                let _ = uc.mem_read(read(Reg::RSP), &mut ret);
                eprintln!(
                    "[pc] {at:#x} thread {thread} rcx={:#x} rdx={:#x} r8={:#x} r9={:#x} rsp={:#x} ret={:#x}",
                    read(Reg::RCX), read(Reg::RDX), read(Reg::R8), read(Reg::R9), read(Reg::RSP), u64::from_le_bytes(ret)
                );
            });
        }
    }
    if trace_code {
        let trace = code_trace.clone();
        uc.add_code_hook(
            0,
            u32::MAX as u64,
            move |uc, address, size| {
                let registers = [
                    Reg::EAX,
                    Reg::EBX,
                    Reg::ECX,
                    Reg::EDX,
                    Reg::ESI,
                    Reg::EDI,
                    Reg::EBP,
                    Reg::ESP,
                ];
                let mut values = [0u64; 8];
                for (slot, register) in registers.iter().enumerate() {
                    values[slot] = uc.reg_read(*register).unwrap_or(0);
                }
                let bytes = uc
                    .mem_read_as_vec(address, size as usize)
                    .ok()
                    .map(|bytes| {
                        bytes
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                let mut trace = trace.borrow_mut();
                // A repeated string instruction keeps one line.
                let prefix = format!("eip={address:#010x} ");
                if trace.back().is_some_and(|last| last.starts_with(&prefix)) {
                    trace.pop_back();
                }
                if trace.len() >= 4096 {
                    trace.pop_front();
                }
                trace.push_back(format!(
                    "eip={address:#010x} bytes={bytes:<24} eax={:08x} ebx={:08x} ecx={:08x} edx={:08x} esi={:08x} edi={:08x} ebp={:08x} esp={:08x}",
                    values[0],
                    values[1],
                    values[2],
                    values[3],
                    values[4],
                    values[5],
                    values[6],
                    values[7],
                ));
            },
        )
        .map_err(|error| RunError::Unicorn("installing instruction trace hook", error))?;
    }
    let mut last_pump = std::time::Instant::now();
    uc.add_code_hook(
        THUNK_BASE as u64,
        (thunk_end - 1) as u64,
        move |uc, address, _size| {
            let Some(entry) = thunk_iat.entry_for_thunk(address as u32) else {
                return;
            };
            let _entry = HookEntry::new(uc, &thunk_state, &thunk_lock);
            // The process is ending (another thread ended it).
            {
                let process = thunk_state.borrow().process.clone();
                let worker = thunk_state.borrow().worker;
                if worker && process.ending.load(Ordering::SeqCst) {
                    let _ = uc.emu_stop();
                    return;
                }
                let request = *process.exit_request.lock().unwrap_or_else(|p| p.into_inner());
                if let (false, Some(code)) = (worker, request) {
                    thunk_state.borrow_mut().exit_code = Some(code);
                    let _ = uc.emu_stop();
                    return;
                }
            }
            // TerminateThread on this thread (#582): it ends here, before
            // the call.
            if end_terminated(uc, &thunk_state) {
                return;
            }
            // A program busy for a while (an installer extracting files on a
            // worker thread, a long wait on other threads) still lets the
            // host window redraw and take input every few frames.
            if last_pump.elapsed() >= std::time::Duration::from_millis(30) {
                last_pump = std::time::Instant::now();
                let pump = thunk_state.borrow_mut().pump.take();
                if let Some(mut pump) = pump {
                    pump(false);
                    thunk_state.borrow_mut().pump = Some(pump);
                }
            }
            let esp = match uc.reg_read(Reg::ESP) {
                Ok(value) => value as u32,
                Err(error) => {
                    abort(&thunk_state, uc, format!("could not read ESP: {error:?}"));
                    return;
                }
            };
            let return_address = match read_guest_u32(uc, esp) {
                Ok(value) => value,
                Err(error) => {
                    abort(
                        &thunk_state,
                        uc,
                        format!("could not read return address at {esp:#010x}: {error:?}"),
                    );
                    return;
                }
            };

            // A thread that has left a callback without returning from it
            // (#459): the levels it left end first, and the call is made
            // again where the thread is.
            if leave_left_levels(uc, &thunk_state, address, esp) {
                return;
            }
            let kernel_entry = entry.dll == KERNEL_DLL;
            if kernel_entry && entry.name.as_str() == Some(THREAD_RETURN) {
                // A thread's start routine returned: the thread ends.
                let code = uc.reg_read(Reg::EAX).unwrap_or(0) as u32;
                let mut state = thunk_state.borrow_mut();
                if state.running.len() > 1 || state.worker {
                    state.thread_signal = Some(ThreadSignal::Exit(code));
                    drop(state);
                    let _ = uc.reg_write(Reg::EIP, THREAD_STOP as u64);
                } else {
                    // The first thread: the process goes on while it has
                    // others (#594).
                    drop(state);
                    let code = first_thread_ends(uc, &thunk_state, code);
                    end_process(&thunk_state, code);
                    let _ = uc.emu_stop();
                }
                return;
            }
            let x64 = thunk_state.borrow().x64;
            let arg_count = if kernel_entry {
                Some(2)
            } else if x64 {
                thunk_calls.arg_count64(&entry.dll, &entry.name)
            } else {
                thunk_calls.arg_count(&entry.dll, &entry.name)
            };
            let Some(arg_count) = arg_count else {
                // A 64-bit program may go on past a function OTW lacks when
                // the subsystem stubs it (OTW_STUB_MISSING: `win32::stubs`,
                // which records it and chooses what it returns).
                let stubbed = if x64 {
                    let mut memory = UnicornGuestMemory { uc, run: Some(&thunk_state) };
                    thunk_calls.missing(&mut memory, &entry.dll, &entry.name)
                } else {
                    None
                };
                if let Some(value) = stubbed {
                    let mut bytes = [0u8; 8];
                    let _ = uc.mem_read(esp as u64, &mut bytes);
                    let _ = uc.reg_write(Reg::RAX, value);
                    let _ = uc.reg_write(Reg::RSP, esp as u64 + 8);
                    let _ = uc.reg_write(Reg::RIP, u64::from_le_bytes(bytes));
                    return;
                }
                abort(
                    &thunk_state,
                    uc,
                    format!(
                        "unimplemented import {}",
                        thunk_calls.describe(&entry.dll, &entry.name)
                    ),
                );
                return;
            };

            // x64: the first four arguments in RCX, RDX, R8 and R9, the rest
            // on the stack above the return address and the 32-byte home
            // area. 32-bit: all on the stack.
            let mut wide_args: Vec<u64> = Vec::with_capacity(arg_count);
            for index in 0..arg_count {
                let value = if x64 && index < 4 {
                    let register = [Reg::RCX, Reg::RDX, Reg::R8, Reg::R9][index];
                    uc.reg_read(register).map_err(|error| (esp, error))
                } else if x64 {
                    let arg_va = esp.wrapping_add(8 + index as u32 * 8);
                    let mut bytes = [0u8; 8];
                    uc.mem_read(arg_va as u64, &mut bytes).map(|()| u64::from_le_bytes(bytes)).map_err(|error| (arg_va, error))
                } else {
                    let arg_va = esp.wrapping_add(4 + index as u32 * 4);
                    read_guest_u32(uc, arg_va).map(u64::from).map_err(|error| (arg_va, error))
                };
                match value {
                    Ok(value) => wide_args.push(value),
                    Err((arg_va, error)) => {
                        abort(
                            &thunk_state,
                            uc,
                            format!("could not read argument {index} at {arg_va:#010x}: {error:?}"),
                        );
                        return;
                    }
                }
            }
            let args: Vec<u32> = wide_args.iter().map(|&value| value as u32).collect();

            if stack_at.as_deref().is_some_and(|names| names.split(',').any(|n| thunk_calls.describe(&entry.dll, &entry.name).ends_with(&format!("!{n}")))) {
                eprintln!("[stack] {}: {}", thunk_calls.describe(&entry.dll, &entry.name), stack_returns(uc));
            }
            let traced = trace_api
                && trace_filter.as_ref().is_none_or(|names| {
                    let described = thunk_calls.describe(&entry.dll, &entry.name);
                    let name = described.rsplit('!').next().unwrap_or("");
                    names.iter().any(|n| name == n)
                });
            if traced {
                let thread = { let s = thunk_state.borrow(); s.running.last().copied().unwrap_or_else(|| s.process.first_thread()) };
                eprintln!(
                    "api {} esp={esp:#010x} ret={return_address:#010x} args={:08x?} t={thread}",
                    thunk_calls.describe(&entry.dll, &entry.name),
                    args
                );
            }

            if thunk_state.borrow().process.dump_due.swap(false, Ordering::SeqCst) {
                let s = thunk_state.borrow();
                eprintln!(
                    "[stall] cpu at {}: running {:?} levels {:x?} callback_depth {} off-cpu {:?} stack {}",
                    thunk_calls.describe(&entry.dll, &entry.name),
                    s.running,
                    s.levels,
                    s.callback_depth,
                    s.threads.iter().map(|t| t.id).collect::<Vec<_>>(),
                    stack_returns(uc)
                );
            }
            // OTW_LAST_CALLS: the call goes on this thread's list.
            let recorded = {
                let state = thunk_state.borrow();
                let mut recent = state.process.recent.lock().unwrap_or_else(|p| p.into_inner());
                recent.as_mut().map(|recent| {
                    let thread = state.running.last().copied().unwrap_or_else(|| state.process.first_thread());
                    let shown = &wide_args[..wide_args.len().min(4)];
                    let what = format!("{}({shown:x?}) from {return_address:#x}", thunk_calls.describe(&entry.dll, &entry.name));
                    (thread, recent.begin(thread, what))
                })
            };
            let stats_started = api_stats::enabled().then(std::time::Instant::now);
            // A block this call cannot have ends only a nested process (#366).
            let _serving = super::contain::host::serving(thunk_calls.process_id(), &thunk_lock, &entry.dll, &entry.name);
            if super::contain::host::test_no_memory(&entry.name) {
                let _state = thunk_state.borrow_mut();
                super::contain::host::ask_too_much();
            }
            if super::contain::host::test_panic(&entry.name) {
                // A bug in the call's code (#365), the process's state borrowed.
                let _state = thunk_state.borrow_mut();
                super::contain::panic_on_purpose();
            }
            let outcome = {
                let mut memory = UnicornGuestMemory {
                    uc,
                    run: Some(&thunk_state),
                };
                if kernel_entry && x64 {
                    // The 64-bit exception dispatcher is the subsystem's
                    // (it unwinds through the modules' function tables).
                    let call_args = super::syscall::Args::new(wide_args.clone(), true);
                    let name = super::pe::ImportName::ByName("OTW_DispatchException64".into());
                    thunk_calls.call(&mut memory, "KERNEL32.dll", &name, &call_args, return_address)
                } else if kernel_entry {
                    // The exception dispatcher: (record, context) on the stack.
                    let (record, context) = (args[0], args[1]);
                    Some(super::eh::dispatcher_reporting(&mut memory, record, context, &thunk_calls.exception_handlers(), &mut |memory| {
                        thunk_calls.unhandled_exception(memory, record as u64, context as u64)
                    }))
                } else {
                    let call_args = super::syscall::Args::new(wide_args.clone(), x64);
                    thunk_calls.call(&mut memory, &entry.dll, &entry.name, &call_args, return_address)
                }
            };
            if let Some(started) = stats_started {
                api_stats::record(&thunk_calls.describe(&entry.dll, &entry.name), started.elapsed());
            }
            if let Some((thread, number)) = recorded {
                let state = thunk_state.borrow();
                let ended = match (&outcome, state.thread_signal) {
                    (_, Some(ThreadSignal::Suspend)) => super::recent::Ended::OffCpu,
                    (Some(outcome), _) => super::recent::Ended::Returned(outcome.wide.unwrap_or(outcome.value as u64)),
                    (None, _) => super::recent::Ended::Running,
                };
                let mut recent = state.process.recent.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(recent) = recent.as_mut() {
                    recent.end(thread, number, ended);
                }
            }
            // A nested guest callback may have exited the process or faulted.
            {
                let state = thunk_state.borrow();
                if state.exit_code.is_some() || state.error.is_some() {
                    drop(state);
                    let _ = uc.emu_stop();
                    return;
                }
            }
            // TerminateThread on this thread while it was in the call (a
            // wait it was in ended for it, #582): it ends as the call
            // returns.
            let signalled = thunk_state.borrow().thread_signal.is_some();
            if !signalled && end_terminated(uc, &thunk_state) {
                return;
            }
            // The thread comes off the CPU: stop its run here (to make the
            // same call again when it next runs, or for good).
            {
                let state = thunk_state.borrow();
                if let Some(signal) = state.thread_signal {
                    drop(state);
                    if matches!(signal, ThreadSignal::Suspend) {
                        thunk_state.borrow_mut().yield_eip = address as u32;
                    }
                    let _ = uc.reg_write(Reg::EIP, THREAD_STOP as u64);
                    return;
                }
            }
            // A message wait yielded the CPU to other programs: stop here
            // and run the same API call again when resumed.
            {
                let mut state = thunk_state.borrow_mut();
                if state.yielding {
                    state.yielding = false;
                    state.yielded = true;
                    state.yield_eip = address as u32;
                    drop(state);
                    // emu_stop is ignored after an EIP write; reaching the
                    // run's end address stops it instead.
                    let _ = uc.reg_write(Reg::EIP, YIELD_ADDRESS as u64);
                    return;
                }
            }
            // Exception handling found a handler: continue there if its
            // frame is on this level's stack, otherwise leave this level.
            {
                let mut state = thunk_state.borrow_mut();
                if let Some(resume) = state.resume {
                    if std::env::var_os("OTW_TRACE_EH").is_some() {
                        eprintln!(
                            "[eh] cpu: resume esp={:#x} at {} levels={:x?} -> {}",
                            resume.esp,
                            entry.name.display(),
                            state.levels,
                            if resume_belongs_here(&state, &resume) {
                                "apply"
                            } else {
                                "unwind"
                            }
                        );
                    }
                    if resume_belongs_here(&state, &resume) {
                        state.resume = None;
                        state.api_calls += 1;
                        drop(state);
                        if let Err(error) = apply_resume_full(uc, &thunk_state, &resume) {
                            abort(
                                &thunk_state,
                                uc,
                                format!("could not resume after exception: {error:?}"),
                            );
                        }
                    } else {
                        // Finish just this callback level: every nested
                        // emulation runs until the sentinel, whereas
                        // emu_stop would also stop the outer levels.
                        drop(state);
                        let _ = uc.reg_write(Reg::EIP, SENTINEL_BASE as u64);
                    }
                    return;
                }
            }
            let Some(outcome) = outcome else {
                abort(
                    &thunk_state,
                    uc,
                    format!(
                        "API dispatch failed for {}!{}",
                        entry.dll,
                        entry.name.display()
                    ),
                );
                return;
            };
            if trace_results && (traced || !trace_api) {
                eprintln!(
                    "ret {} = {:#x} (ebx={:x} esi={:x} edi={:x} ebp={:x})",
                    thunk_calls.describe(&entry.dll, &entry.name),
                    outcome.value,
                    uc.reg_read(Reg::EBX).unwrap_or(0),
                    uc.reg_read(Reg::ESI).unwrap_or(0),
                    uc.reg_read(Reg::EDI).unwrap_or(0),
                    uc.reg_read(Reg::EBP).unwrap_or(0)
                );
            }

            if let Some(exit_code) = outcome.exit_code {
                if let Err(error) = uc.reg_write(if x64 { Reg::RAX } else { Reg::EAX }, outcome.value as u64) {
                    abort(&thunk_state, uc, format!("could not write EAX: {error:?}"));
                    return;
                }
                thunk_state.borrow_mut().api_calls += 1;
                end_process(&thunk_state, exit_code);
                let _ = uc.emu_stop();
                return;
            }

            // stdcall pops the arguments; in x64 the caller does.
            let register_writes = if x64 {
                let value = outcome.wide.unwrap_or_else(|| super::syscall::widen(outcome.value));
                let return_address = {
                    let mut bytes = [0u8; 8];
                    let _ = uc.mem_read(esp as u64, &mut bytes);
                    u64::from_le_bytes(bytes)
                };
                uc.reg_write(Reg::RAX, value)
                    .and_then(|()| uc.reg_write(Reg::RSP, esp as u64 + 8))
                    .and_then(|()| uc.reg_write(Reg::RIP, return_address))
            } else {
                let restored_esp = esp.wrapping_add(4 + outcome.arg_count as u32 * 4);
                // A 64-bit result comes back in EDX:EAX.
                let high = outcome.wide.map_or(Ok(()), |wide| uc.reg_write(Reg::EDX, wide >> 32));
                high.and_then(|()| uc.reg_write(Reg::EAX, outcome.value as u64))
                    .and_then(|()| uc.reg_write(Reg::ESP, restored_esp as u64))
                    .and_then(|()| uc.reg_write(Reg::EIP, return_address as u64))
            };
            if let Err(error) = register_writes {
                abort(
                    &thunk_state,
                    uc,
                    format!("could not restore guest registers: {error:?}"),
                );
                return;
            }

            thunk_state.borrow_mut().api_calls += 1;
            // SuspendThread on this thread while it was in the call (#642):
            // it stops as the call returns to its code (TerminateThread
            // meanwhile ends it there).
            if hold_if_suspended(uc, &thunk_state) {
                end_terminated(uc, &thunk_state);
            }
        },
    )
    .map_err(|error| RunError::Unicorn("installing IAT hook", error))?;

    // KERNEL32's private registry/environment helpers enter protected-mode VxD
    // services through a far call through bffbc004. There is no real VMM in the
    // guest, so supply the small set of results those helpers need. The far
    // call is skipped; its net stack effect is zero because the VxD returns to
    // the following instruction.
    for &gate in &VXD_GATES {
        uc.add_code_hook(gate as u64, gate as u64, move |uc, address, size| {
            let service = uc.reg_read(Reg::EAX).unwrap_or(0) as u32;
            let esp = uc.reg_read(Reg::ESP).unwrap_or(0) as u32;
            let mut result = 0u32;

            if gate == 0xbff7_13db {
                // This wrapper's `pop [esp]` replaced the service number with
                // the original return address and consumed one stack slot.
                // Returning directly here avoids the wrapper's later lookups
                // into the real VMM's VM database, which the VM does not have.
                if service == 0x0001_0011 {
                    // VMM registry open: bff82d64 passes the output handle
                    // pointer as the third argument after the shuffle.
                    if let Ok(handle_ptr) = read_guest_u32(uc, esp.wrapping_add(12)) {
                        let _ = uc.mem_write(handle_ptr as u64, &1u32.to_le_bytes());
                    }
                } else if service == 0x0001_001a {
                    // VMM registry query: report "value not present".
                    result = 1;
                }
                if let Ok(return_address) = read_guest_u32(uc, esp) {
                    let _ = uc.reg_write(Reg::EAX, result as u64);
                    let _ = uc.reg_write(Reg::ESP, esp.wrapping_add(4) as u64);
                    let _ = uc.reg_write(Reg::EIP, return_address as u64);
                    return;
                }
            } else if service == 0x0001_001a {
                result = 1;
            }

            let _ = uc.reg_write(Reg::EAX, result as u64);
            let _ = uc.reg_write(Reg::EIP, address + size as u64);
        })
        .map_err(|error| RunError::Unicorn("installing VxD gate hook", error))?;
    }

    let invalid_state = state.clone();
    let invalid_lock = state.borrow().process.lock.clone();
    let invalid_trace = code_trace.clone();
    // Debugging: OTW_WATCH=address reports every write to that dword.
    if let Some(watch) = std::env::var("OTW_WATCH")
        .ok()
        .and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok())
    {
        uc.add_mem_hook(HookType::MEM_WRITE, watch as u64, watch as u64 + 3, move |uc, _, address, size, value| {
            let eip = uc.reg_read(Reg::EIP).unwrap_or(0);
            eprintln!("[watch] write {value:#x} ({size} bytes) at {address:#x} from eip={eip:#x}");
            true
        })
        .map_err(|error| RunError::Unicorn("installing the write watch", error))?;
    }
    uc.add_mem_hook(
        HookType::MEM_READ_UNMAPPED
            | HookType::MEM_WRITE_UNMAPPED
            | HookType::MEM_FETCH_UNMAPPED
            | HookType::MEM_READ_PROT
            | HookType::MEM_WRITE_PROT
            | HookType::MEM_FETCH_PROT,
        0,
        u64::MAX,
        move |uc, access, address, size, _value| {
            let _entry = HookEntry::new(uc, &invalid_state, &invalid_lock);
            // Memory another thread mapped, not yet here: now mapped, go on.
            let space = invalid_state.borrow().process.space.clone();
            if matches!(access, MemType::READ_UNMAPPED | MemType::WRITE_UNMAPPED | MemType::FETCH_UNMAPPED) && space.contains(address) {
                return true;
            }

            if trace_code {
                eprintln!("last instructions before invalid memory access {access:?} at {address:#010x}, size {size}:");
                for line in invalid_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            // Stop this emulation level with an error; `emulate` raises
            // the fault in the guest as an access violation.
            // Read 0, write 1, execute 8 (DEP).
            let kind = match access {
                MemType::WRITE_UNMAPPED | MemType::WRITE_PROT => 1,
                // An instruction fetch: execute, as the CPU's page fault
                // reports it with no-execute on (bare metal; Windows).
                MemType::FETCH_PROT | MemType::FETCH_UNMAPPED => 8,
                _ => 0,
            };
            let pc = fault_pc(uc);
            invalid_state.borrow_mut().fault = Some(Fault {
                code: crate::eh::STATUS_ACCESS_VIOLATION,
                pc,
                params: [kind, address],
                param_count: 2,
            });
            false
        },
    )
    .map_err(|error| RunError::Unicorn("installing memory-fault hook", error))?;

    // CPU exceptions. #DE is raised in the guest; anything else (int3,
    // stray software interrupts) is a fatal VM error.
    let intr_state = state.clone();
    let intr_lock = state.borrow().process.lock.clone();
    uc.add_intr_hook(move |uc, intno| {
        let _entry = HookEntry::new(uc, &intr_state, &intr_lock);
        let pc = fault_pc(uc);
        if intno == 0 {
            intr_state.borrow_mut().fault = Some(Fault {
                code: crate::eh::STATUS_INTEGER_DIVIDE_BY_ZERO,
                pc,
                params: [0, 0],
                param_count: 0,
            });
            if deliver_fault(uc, &intr_state) {
                return;
            }
        }
        if intno == crate::eh::FAST_FAIL_VECTOR as u32 && intr_state.borrow().error.is_none() {
            // `__fastfail(code)` (#436): the process ends at once with
            // STATUS_STACK_BUFFER_OVERRUN, no handler asked. The exit code
            // ends it as ExitProcess does, its other threads included.
            let x64 = intr_state.borrow().x64;
            let code = uc.reg_read(if x64 { Reg::RCX } else { Reg::ECX }).unwrap_or(0);
            let at = program_counter(uc, x64).wrapping_sub(2);
            eprintln!("[process] {}", crate::eh::fast_fail_message(code, at));
            intr_state.borrow_mut().exit_code.get_or_insert(crate::eh::STATUS_STACK_BUFFER_OVERRUN);
            let _ = uc.emu_stop();
            return;
        }
        if intr_state.borrow().error.is_none() {
            if std::env::var_os("OTW_TRACE_FAULTS").is_some() {
                // Where it came from: the stack's words that look like
                // return addresses into mapped code.
                let returns = stack_returns(uc);
                eprintln!("[eh] int {intno} at {pc:#x} ({}), stack: {}", std::thread::current().name().unwrap_or("main"), returns);
                // A crash reason a register may point at (text).
                let registers = if intr_state.borrow().x64 { [Reg::R8, Reg::RAX, Reg::RCX, Reg::RDX] } else { [Reg::EAX, Reg::ECX, Reg::EDX, Reg::ESI] };
                for reg in registers {
                    let at = uc.reg_read(reg).unwrap_or(0);
                    let mut text = vec![0u8; 300];
                    if at == 0 || uc.mem_read(at, &mut text).is_err() {
                        continue;
                    }
                    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
                    if end >= 8 && text[..end].iter().all(|&b| (0x20..0x7F).contains(&b) || b == b'\n') {
                        eprintln!("[eh]   {reg:?} -> {:?}", String::from_utf8_lossy(&text[..end]));
                    }
                }
            }
            abort(
                &intr_state,
                uc,
                format!("unhandled CPU interrupt {intno} at {pc:#010x}"),
            );
        } else {
            let _ = uc.emu_stop();
        }
    })
    .map_err(|error| RunError::Unicorn("installing interrupt hook", error))?;
    Ok((code_trace, trace_code))
}

fn build<'a>(
    process: &Image,
    syscalls: Rc<dyn SystemCalls>,
    pump: Option<Box<dyn FnMut(bool) + 'a>>,
) -> Result<X86Process<'a>, RunError> {
    let image = process.main();
    let iat = &process.iat;

    let x64 = image.is64;
    let mut uc = Unicorn::new(Arch::X86, if x64 { Mode::MODE_64 } else { Mode::MODE_32 })
        .map_err(|error| RunError::Unicorn("creating the CPU", error))?;
    hide_sse42(&mut uc, x64).map_err(|error| RunError::Unicorn("hooking CPUID", error))?;
    // OTW_PARALLEL_THREADS=1: a program's threads each get a CPU and a
    // host thread of their own (otherwise they take turns on one); a
    // 32-bit program's too since #395, as on bare metal (#373).
    let parallel = parallel_threads();
    // Threads that take turns on this CPU do so after a time slice too,
    // not only where they make calls (#1107).
    start_slice(&uc, if parallel { 0 } else { insn_slice() });
    let process_shared = ProcessShared::new(parallel);
    stall_watchdog(&process_shared);
    // Loading holds the subsystem lock (except while guest code runs).
    let _hold = super::lock::Hold::new(&process_shared.lock);
    let state = Rc::new(RefCell::new(RunState::new(process_shared.clone())));
    // Data must not run as code (DEP), as Windows decides by default.
    let dep = std::env::var("OTW_DEP").unwrap_or_default();
    if super::pe::dep_for(&dep, x64, image.dll_characteristics()) {
        process_shared.space.keep_data_from_running();
    }
    state.borrow_mut().denied_fetch = process_shared.space.install_dep(&mut uc).map_err(|error| RunError::Unicorn("keeping data from running", error))?;
    state.borrow_mut().subsystem = Some(syscalls.clone());
    // The first thread's id, system-wide (#86).
    let first_thread = syscalls.first_thread_id();
    process_shared.first_thread.store(first_thread, Ordering::SeqCst);
    super::space::register_process(syscalls.process_id(), &process_shared.space);
    {
        let cursor = process_shared.space.attach(&mut uc);
        process_shared.space.register(cursor, uc.get_handle() as usize, state.borrow().flags.clone());
        state.borrow_mut().cursor = Some(cursor);
        state.borrow_mut().x64 = x64;
        state.borrow_mut().large_address_aware = !x64 && image.large_address_aware();
        if x64 {
            // A 64-bit process's memory below 4 GiB is one range of host
            // memory every CPU maps once (allocating is then bookkeeping).
            process_shared.space.set_pool(&mut uc, POOL_START, POOL_END);
        }
    }

    for module in &process.modules {
        if let Some(high) = module.image.high_base() {
            // Linked without relocations above 4 GiB (#129): the same
            // memory at its preferred base, where it runs, and at the low
            // address that base cut to 32 bits gives, where OTW (which
            // reads guest memory through 32-bit addresses) finds it.
            let low = module.image.image_base as u64;
            let size = align_up(module.memory.len() as u32, PAGE_SIZE) as u64;
            let memory = memory::SharedMemory::new(size as usize).ok_or(RunError::Unicorn("mapping guest image", uc_error::NOMEM))?;
            // SAFETY: the new memory is `size` bytes, at least the image's.
            unsafe { std::ptr::copy_nonoverlapping(module.memory.as_ptr(), memory.pointer(0), module.memory.len()) };
            let (space, mut cursor) = {
                let state = state.borrow();
                (state.process.space.clone(), state.cursor.ok_or(RunError::Unicorn("mapping guest image", uc_error::ARG))?)
            };
            if !space.map_memory(&mut uc, &mut cursor, low, size, memory.clone(), 0) || !space.map_memory(&mut uc, &mut cursor, high, size, memory, 0) {
                return Err(RunError::Unicorn("mapping guest image above 4 GiB", uc_error::MAP));
            }
            continue;
        }
        let image_start = align_down(module.image.image_base, PAGE_SIZE);
        let image_end = align_up(
            module
                .image
                .image_base
                .wrapping_add(module.memory.len() as u32),
            PAGE_SIZE,
        );
        map_in(&mut uc, &state, image_start as u64,
            (image_end - image_start) as u64)
        .map_err(|error| RunError::Unicorn("mapping guest image", error))?;
        uc.mem_write(module.image.image_base as u64, &module.memory)
            .map_err(|error| RunError::Unicorn("writing guest image", error))?;
    }

    map_in(&mut uc, &state, SENTINEL_BASE as u64, PAGE_SIZE as u64)
        .map_err(|error| RunError::Unicorn("mapping DllMain sentinel", error))?;
    uc.mem_write(SENTINEL_BASE as u64, &[0xC3])
        .map_err(|error| RunError::Unicorn("writing DllMain sentinel", error))?;
    uc.mem_write(YIELD_ADDRESS as u64, &[0xC3])
        .map_err(|error| RunError::Unicorn("writing yield address", error))?;
    uc.mem_write(THREAD_STOP as u64, &[0xC3])
        .map_err(|error| RunError::Unicorn("writing thread stop address", error))?;

    // A 64-bit program's first thread gets nearly 2 MiB of stack (current
    // programs check for at least 1 MiB), from 64 KiB up.
    let stack_low = if x64 { X64_STACK_LOW } else { STACK_BASE };
    map_in(&mut uc, &state, stack_low as u64, (STACK_BASE + STACK_SIZE - stack_low) as u64)
        .map_err(|error| RunError::Unicorn("mapping guest stack", error))?;
    process_shared.data.lock().unwrap_or_else(|p| p.into_inner()).push((stack_low as u64, (STACK_BASE + STACK_SIZE) as u64));

    // The heap's range, except where a program image already lies in it.
    let mut images: Vec<(u32, u32)> = process
        .modules
        .iter()
        .map(|module| {
            let start = align_down(module.image.image_base, PAGE_SIZE);
            (start, align_up(module.image.image_base + module.memory.len() as u32, PAGE_SIZE))
        })
        .filter(|&(start, end)| start < HEAP_BASE + HEAP_SIZE && end > HEAP_BASE)
        .collect();
    images.sort();
    let mut cursor = HEAP_BASE;
    for (start, end) in images.into_iter().chain([(HEAP_BASE + HEAP_SIZE, HEAP_BASE + HEAP_SIZE)]) {
        if start > cursor {
            map_in(&mut uc, &state, cursor as u64, (start - cursor) as u64)
                .map_err(|error| RunError::Unicorn("mapping guest heap", error))?;
        }
        cursor = cursor.max(end);
    }
    if x64 {
        map_in(&mut uc, &state, memory::HEAP64_EXTRA_BASE as u64, memory::HEAP64_EXTRA_SIZE as u64)
            .map_err(|error| RunError::Unicorn("mapping the 64-bit heap", error))?;
        // NTDLL's and KERNEL32's headers; the rest of their images is for
        // the subsystem's exports and their stubs (see
        // `win32::nt::ntdll_exports`).
        for (base, size, headers) in memory::system_images64() {
            map_in(&mut uc, &state, base as u64, size as u64)
                .and_then(|()| uc.mem_write(base as u64, &headers))
                .map_err(|error| RunError::Unicorn("mapping NTDLL's and KERNEL32's headers", error))?;
        }
    } else {
        // A 32-bit process's NTDLL, KERNEL32 and KERNELBASE: headers at
        // their handles.
        for (base, size, headers) in memory::system_images32_for(image.large_address_aware()) {
            map_in(&mut uc, &state, base as u64, size as u64)
                .and_then(|()| uc.mem_write(base as u64, &headers))
                .map_err(|error| RunError::Unicorn("mapping NTDLL's and KERNEL32's headers", error))?;
        }
    }
    // KUSER_SHARED_DATA, as the bare-metal kernel maps it, with the
    // Windows version the program is told.
    {
        let (major, minor, build) = syscalls.windows_version();
        map_in(&mut uc, &state, memory::SHARED_USER_DATA as u64, PAGE_SIZE as u64)
            .and_then(|()| uc.mem_write(memory::SHARED_USER_DATA as u64, &memory::shared_user_data(major, minor, build)))
            .map_err(|error| RunError::Unicorn("mapping KUSER_SHARED_DATA", error))?;
    }

    map_in(&mut uc, &state, TIB_BASE as u64, if x64 { TEB64_SIZE } else { TIB_SIZE } as u64)
        .map_err(|error| RunError::Unicorn("mapping guest TIB", error))?;
    if x64 {
        init_teb64(&mut uc, TIB_BASE, STACK_TOP, X64_STACK_LOW, syscalls.process_id(), first_thread)?;
    } else {
        // Win95 TIB: a terminated SEH chain, stack bounds and a pointer to the TIB
        // itself. MFC's CRT and SEH prologues consult all four during startup.
        // KERNEL32's private state helpers compare FS:[0] with -1 and skip the
        // registration-record walk only when the chain head is the real terminator.
        let tib_init = [
            (0u32, u32::MAX),
            (4, super::layout::STACK_END),
            (8, STACK_BASE),
            // Win95 KERNEL32's private 16-bit thunk allocator pops blocks from
            // FS:[0x10]. It expects a linked list of mapped free blocks, not zero.
            (0x10, LOCAL_HANDLE_LIST_BASE),
            (0x18, TIB_BASE),
            // FS:[0x30] (NT's PEB): a zeroed block. MSHTML's allocator reads
            // flags from it; KERNEL32's own code must not find the PDB there.
            (0x30, WIN95_STATE_BASE + 0x3000),
            // Win95 heap helpers load GS from FS:[0x0c] and test flag bits at
            // GS:[0x16]. Point GS at the synthetic state page, whose flags stay
            // zero so the simple (non-thunking) allocation path is used.
            (0x0c, GS_SELECTOR),
        ];
        // NT's ClientId at 0x20/0x24 for a program told it runs on NT (#112).
        let nt = syscalls.windows_version().0 >= 5;
        let client_id = super::layout::tib32_client_id(nt, syscalls.process_id(), first_thread).into_iter().flatten().map(|(offset, value)| (offset as u32, value));
        for (offset, value) in tib_init.into_iter().chain(client_id) {
            uc.mem_write((TIB_BASE + offset) as u64, &value.to_le_bytes())
                .map_err(|error| RunError::Unicorn("initialising guest TIB", error))?;
        }

        // Unicorn 2.1.5 ignores FS_BASE writes in 32-bit mode, so install a small
        // GDT and load FS with a selector whose descriptor bases it at TIB_BASE.
        map_in(&mut uc, &state, GDT_BASE as u64, GDT_SIZE as u64)
            .map_err(|error| RunError::Unicorn("mapping guest GDT", error))?;
        uc.mem_write(GDT_BASE as u64, &gdt32(TIB_BASE))
            .map_err(|error| RunError::Unicorn("writing guest GDT", error))?;
        load_segments32(&mut uc, GDT_BASE).map_err(|error| RunError::Unicorn("initialising guest segment selectors", error))?;
    }

    let thunk_end = align_up(
        THUNK_BASE.wrapping_add((iat.thunk_count() as u32 + 1) * 4),
        PAGE_SIZE,
    );
    let thunk_size = thunk_end - THUNK_BASE;
    map_in(&mut uc, &state, THUNK_BASE as u64, thunk_size as u64)
        .map_err(|error| RunError::Unicorn("mapping IAT thunks", error))?;
    uc.mem_write(THUNK_BASE as u64, &vec![0xC3; thunk_size as usize])
        .map_err(|error| RunError::Unicorn("writing IAT thunks", error))?;
    {
        // Leaf functions the subsystem has machine code for are bound to
        // that code, after the thunks (outside the range calls are caught in).
        let mut code = Vec::new();
        let mut bindings = Vec::new();
        let mut placed: std::collections::HashMap<&'static [u8], u32> = std::collections::HashMap::new();
        for entry in iat.entries.iter().filter(|entry| entry.slot_va != 0) {
            let Some(native) = syscalls.native(x64, &entry.dll, &entry.name) else {
                continue;
            };
            // Code with a slow path is placed once for each import (it
            // jumps to that import's thunk).
            let place = |code: &mut Vec<u8>| {
                let at = thunk_end + code.len() as u32;
                code.extend_from_slice(&super::syscall::placed(native, at as u64, entry.thunk_va as u64));
                code.resize((code.len() + 15) & !15, 0xCC);
                at
            };
            let at = if native.slow { place(&mut code) } else { *placed.entry(native.code).or_insert_with(|| place(&mut code)) };
            syscalls.native_placed(native, at as u64);
            bindings.push((entry.slot_va, at));
        }
        {
            let mut ranges = process_shared.code.lock().unwrap_or_else(|p| p.into_inner());
            ranges.push((THUNK_BASE as u64, thunk_end as u64 + align_up(code.len() as u32, PAGE_SIZE) as u64));
            ranges.push((SENTINEL_BASE as u64, (SENTINEL_BASE + PAGE_SIZE) as u64));
            // OTW's own code may always run (the thunks' hook and the
            // sentinels redirect execution, which must not stop there).
            if process_shared.space.keeps_data_from_running() {
                if let Some(mut cursor) = state.borrow().cursor {
                    for &(start, end) in ranges.iter() {
                        process_shared.space.allow_execute(&mut uc, &mut cursor, start, end);
                    }
                }
            }
        }
        if !code.is_empty() {
            map_in(&mut uc, &state, thunk_end as u64, align_up(code.len() as u32, PAGE_SIZE) as u64)
                .and_then(|()| uc.mem_write(thunk_end as u64, &code))
                .map_err(|error| RunError::Unicorn("writing native leaf functions", error))?;
            let slot_size = if x64 { 8 } else { 4 };
            for (slot, at) in bindings {
                uc.mem_write(slot as u64, &(at as u64).to_le_bytes()[..slot_size])
                    .map_err(|error| RunError::Unicorn("binding native leaf functions", error))?;
            }
        }
    }

    if !x64 {
        init_win95_state(process, &mut uc, &state)?;
    }

    let thread_return = process.entry_point(KERNEL_DLL, THREAD_RETURN).unwrap_or(0);
    let initial_sp = if x64 {
        // As if called: the entry point returns to the thread-end thunk,
        // with the stack 16-byte aligned before the call.
        let sp = (STACK_TOP & !0xF) - 8;
        uc.mem_write(sp as u64, &(thread_return as u64).to_le_bytes())
            .map_err(|error| RunError::Unicorn("initialising the stack", error))?;
        sp
    } else {
        STACK_TOP
    };
    uc.reg_write(Reg::ESP, initial_sp as u64)
        .map_err(|error| RunError::Unicorn("initialising ESP", error))?;
    uc.reg_write(Reg::EBP, 0)
        .map_err(|error| RunError::Unicorn("initialising EBP", error))?;
    // The x87 state a Windows process starts with: every exception masked,
    // 53-bit precision, round to nearest. C runtimes check these masks and
    // raise floating-point exceptions for any that are clear.
    uc.reg_write(Reg::FPCW, 0x027F)
        .map_err(|error| RunError::Unicorn("initialising the FPU control word", error))?;

    {
        let mut initial_state = state.borrow_mut();
        initial_state.pump = pump;
        initial_state.dispatcher = process
            .entry_point(KERNEL_DLL, EXCEPTION_DISPATCHER)
            .unwrap_or(0);
        initial_state.thread_return = thread_return;
        initial_state.running = vec![first_thread];
    }
    let templates = tls_templates(process, &mut uc);
    *process_shared.tls_templates.lock().unwrap_or_else(|p| p.into_inner()) = templates.clone();
    install_tls(&mut uc, &state, &templates, TIB_BASE, x64)
        .map_err(|error| RunError::Unicorn("setting up thread-local storage", error))?;
    process_shared.tibs().push((first_thread, TIB_BASE));

    let (code_trace, trace_code) = install_hooks(&mut uc, &state, iat, syscalls.clone(), thunk_end)?;
    let large_address_aware = state.borrow().large_address_aware;
    state.borrow_mut().recipe = Some(Rc::new(Recipe { iat: iat.clone(), syscalls: syscalls.clone(), thunk_end, x64, large_address_aware }));
    {
        // Created suspended: it waits here, loaded, to be resumed.
        let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
        if let Some(code) = syscalls.starting(&mut memory) {
            // Ended before it ran (its creator gave up on it): none of
            // its code runs.
            state.borrow_mut().exit_code = Some(code);
        }
    }

    // Real MFC DLLs initialise their global state in DllMain. Call it with
    // DLL_PROCESS_ATTACH before handing control to the executable. DllMain is
    // stdcall(HMODULE, DWORD, LPVOID); returning lands on the sentinel `ret`.
    for module in crate::loader::init_order(&process.modules).into_iter().map(|index| &process.modules[index]) {
        if module.image.entry_rva == 0 || state.borrow().exit_code.is_some() {
            continue;
        }
        // Win95 system DLL PE entry points are not ordinary DllMains: KERNEL32
        // in particular expects a private loader initialisation block. Calling
        // them with documented DllMain arguments leaves internal tables null
        // and faults. Their exports are still genuine; only these loader-
        // private hooks are skipped.
        const SYSTEM_DLLS: &[&str] = &[
            "kernel32.dll",
            "user32.dll",
            "gdi32.dll",
            "advapi32.dll",
            "comctl32.dll",
            "shell32.dll",
            "comdlg32.dll",
        ];
        if SYSTEM_DLLS
            .iter()
            .any(|name| module.name.eq_ignore_ascii_case(name))
        {
            continue;
        }
        let frame = STACK_TOP - if x64 { 0x48 } else { 0x40 };
        let writes = if x64 {
            // x64: the arguments in RCX, RDX, R8; a 64-bit return address
            // with the callee's shadow space above it.
            uc.mem_write(frame as u64, &(SENTINEL_BASE as u64).to_le_bytes())
                .and_then(|()| uc.reg_write(Reg::RCX, module.image.image_base as u64))
                .and_then(|()| uc.reg_write(Reg::RDX, 1))
                .and_then(|()| uc.reg_write(Reg::R8, 0))
        } else {
            uc.mem_write(frame as u64, &SENTINEL_BASE.to_le_bytes())
                .and_then(|()| uc.mem_write((frame + 4) as u64, &module.image.image_base.to_le_bytes()))
                .and_then(|()| uc.mem_write((frame + 8) as u64, &1u32.to_le_bytes()))
                .and_then(|()| uc.mem_write((frame + 12) as u64, &0u32.to_le_bytes()))
        };
        if let Err(error) = writes {
            return Err(RunError::Unicorn("building DllMain frame", error));
        }
        if let Err(error) = uc.reg_write(Reg::ESP, frame as u64) {
            return Err(RunError::Unicorn("setting DllMain stack", error));
        }
        if let Err(error) = emulate(
            &mut uc,
            &state,
            module.image.entry_va().into(),
            SENTINEL_BASE,
            TIMEOUT_SECONDS * SECOND_SCALE,
            MAX_INSTRUCTIONS,
        ) {
            if let Some(error) = &state.borrow().error {
                return Err(RunError::Guest(error.clone()));
            }
            if trace_code {
                eprintln!("last instructions before DllMain emulation error:");
                for line in code_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            return Err(RunError::Unicorn("running DllMain", error));
        }
        if let Some(error) = &state.borrow().error {
            return Err(RunError::Guest(error.clone()));
        }
    }

    let _ = uc.reg_write(Reg::ESP, STACK_TOP as u64);
    let _ = uc.reg_write(Reg::EBP, 0);
    // As on Windows, the first thread starts in
    // kernel32!BaseThreadInitThunk(TRUE, entry point, PEB) when the
    // subsystem has it (#115): it calls the entry point and ends the
    // thread with what it returns.
    // (A program mapped at its preferred base above 4 GiB starts there.)
    let mut entry = image.start_va();
    let thunk = {
        let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
        syscalls.thread_start(&mut memory)
    };
    if let Some(thunk) = thunk {
        // The PEB, from the thread block (GS:[0x60], FS:[0x30]).
        let peb = if x64 {
            uc.mem_read_as_vec(TIB_BASE as u64 + 0x60, 8).ok().map(|b| u64::from_le_bytes(b[..8].try_into().unwrap_or_default()))
        } else {
            uc.mem_read_as_vec(TIB_BASE as u64 + 0x30, 4).ok().map(|b| u32::from_le_bytes(b[..4].try_into().unwrap_or_default()) as u64)
        };
        let first = super::syscall::first_thread(x64, STACK_TOP as u64, thread_return as u64, entry, peb.unwrap_or(0));
        for (va, bytes) in &first.stack {
            uc.mem_write(*va, bytes).map_err(|error| RunError::Unicorn("initialising the stack", error))?;
        }
        let [rcx, rdx, r8] = first.registers;
        let registers = if x64 { [(Reg::RCX, rcx), (Reg::RDX, rdx), (Reg::R8, r8)] } else { [(Reg::ECX, rcx), (Reg::EDX, rdx), (Reg::EAX, 0)] };
        for (register, value) in [(Reg::ESP, first.sp)].into_iter().chain(registers) {
            uc.reg_write(register, value).map_err(|error| RunError::Unicorn("initialising the first thread", error))?;
        }
        entry = thunk as u64;
    }
    if let Err(error) = uc.reg_write(if x64 { Reg::RIP } else { Reg::EIP }, entry) {
        return Err(RunError::Unicorn("resetting entry EIP", error));
    }
    Ok(X86Process {
        uc,
        state,
        code_trace,
        trace_code,
        entry,
        started: false,
    })
}

/// OTW_STATS=1: how long API calls take, by function (including the guest
/// code they call back and their waits), printed now and then.
mod api_stats {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use std::{cell::RefCell, collections::HashMap, time::{Duration, Instant}};

    thread_local! {
        static STATS: RefCell<(HashMap<String, (u64, Duration)>, Option<Instant>, Option<Instant>)> =
            RefCell::new((HashMap::new(), None, None));
    }

    pub fn enabled() -> bool {
        thread_local! {
            static ON: bool = std::env::var_os("OTW_STATS").is_some();
        }
        ON.with(|on| *on)
    }

    pub fn record(name: &str, took: Duration) {
        STATS.with(|stats| {
            let mut stats = stats.borrow_mut();
            let entry = stats.0.entry(name.to_string()).or_default();
            entry.0 += 1;
            entry.1 += took;
            let begun = *stats.2.get_or_insert_with(Instant::now);
            let last = *stats.1.get_or_insert_with(Instant::now);
            if last.elapsed() >= Duration::from_secs(15) {
                stats.1 = Some(Instant::now());
                let mut rows: Vec<(&String, &(u64, Duration))> = stats.0.iter().collect();
                if std::env::var_os("OTW_STATS_BY_COUNT").is_some() {
                    rows.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
                } else {
                    rows.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
                }
                let calls: u64 = stats.0.values().map(|v| v.0).sum();
                eprintln!(
                    "[stats] {} after {:.0?}: {calls} calls",
                    std::thread::current().name().unwrap_or("main"),
                    begun.elapsed()
                );
                for (name, (count, total)) in rows.into_iter().take(20) {
                    eprintln!("[stats]   {name:<36} {count:>9} calls {total:>10.2?}");
                }
            }
        });
    }
}

/// The words on the stack that look like return addresses into mapped
/// code (a rough backtrace for diagnostics).
/// OTW_STALL_DUMP=N: every N seconds (three times), the process's last
/// calls (OTW_LAST_CALLS) and, at its next API call, the CPU's view of
/// its threads, for a run that stalls (#231).
fn stall_watchdog(process: &Arc<ProcessShared>) {
    let Some(every) = std::env::var("OTW_STALL_DUMP").ok().and_then(|v| v.trim().parse::<u64>().ok()) else { return };
    let weak = Arc::downgrade(process);
    let pid = std::process::id();
    let _ = std::thread::Builder::new().name("otw-stall".into()).spawn(move || {
        for round in 1..=3u64 {
            std::thread::sleep(std::time::Duration::from_secs(every));
            let Some(process) = weak.upgrade() else { return };
            let report = process.recent.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|r| r.report(process.first_thread())).unwrap_or_default();
            eprintln!("[stall] host process {pid} after {} s, first thread {}:\n{report}", every * round, process.first_thread());
            // Every CPU's exit state as Unicorn sees it (#345): a stop
            // that was asked for and never taken shows here.
            unsafe extern "C" {
                fn otw_dump_exit_states();
            }
            // SAFETY: reads the open engines under Unicorn's own lock.
            unsafe { otw_dump_exit_states() };
            process.dump_due.store(true, Ordering::SeqCst);
        }
    });
}

fn stack_returns(uc: &Unicorn<'_, ()>) -> String {
    let rsp = stack_pointer(uc);
    // Up to 4 KiB of it, read a page at a time: a read that runs past the
    // stack's top fails whole, and the frames near the top matter most.
    let mut stack = Vec::new();
    let mut at = rsp;
    while stack.len() < 0x1000 {
        let mut chunk = vec![0u8; (0x1000 - (at & 0xfff)) as usize];
        if uc.mem_read(at, &mut chunk).is_err() {
            break;
        }
        at += chunk.len() as u64;
        stack.extend_from_slice(&chunk);
    }
    let regions: Vec<(u64, u64)> = uc.mem_regions().map(|r| r.iter().map(|r| (r.begin, r.end)).collect()).unwrap_or_default();
    let mut returns = Vec::new();
    let width = if engine_x64(uc) { 8 } else { 4 };
    for word in stack.chunks_exact(width) {
        let mut bytes = [0u8; 8];
        bytes[..width].copy_from_slice(word);
        let value = u64::from_le_bytes(bytes);
        if value > 0x40_0000 && value < 0x1_0000_0000 && regions.iter().any(|&(b, e)| value >= b && value <= e) {
            let mut before = [0u8; 6];
            // A call ends just before a return address: call rel32,
            // call [rip+disp32] or [reg+disp32], call [reg+disp8] (a
            // virtual call), call reg.
            if uc.mem_read(value - 6, &mut before).is_ok()
                && (before[1] == 0xE8 || before[0] == 0xFF || (before[3] == 0xFF && before[4] & 0x38 == 0x10) || before[4] == 0xFF)
            {
                returns.push(format!("{value:#x}"));
            }
        }
        if returns.len() >= 32 {
            break;
        }
    }
    returns.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #331, as `cpu_arm64::tests` for ARM64: with CPUs in parallel, a
    /// 64-bit `lock cmpxchg` and `lock xadd` are host 64-bit atomics. On
    /// Unicorn's MSVC build (no CONFIG_ATOMIC64) they asked for an
    /// exclusive step Unicorn never takes and ran again for ever.
    #[test]
    fn locked_64_bit_instructions_on_parallel_cpus_complete() {
        let parallel = ParallelCpus::hold();
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        uc.mem_map(0x10000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        // mov rax, rdx; lock cmpxchg [rdi], rcx; lock xadd [rdi], rsi
        let code = [0x48, 0x89, 0xD0, 0xF0, 0x48, 0x0F, 0xB1, 0x0F, 0xF0, 0x48, 0x0F, 0xC1, 0x37];
        uc.mem_write(0x1000, &code).unwrap();
        uc.mem_write(0x10000, &0x1_0000_000Au64.to_le_bytes()).unwrap();
        uc.reg_write(Reg::RDI, 0x10000).unwrap();
        uc.reg_write(Reg::RDX, 0x1_0000_000A).unwrap();
        uc.reg_write(Reg::RCX, 0x2_0000_0014).unwrap();
        uc.reg_write(Reg::RSI, 3).unwrap();
        let end = 0x1000 + code.len() as u64;
        let ran = uc.emu_start(0x1000, end, 5 * SECOND_SCALE, 0);
        drop(parallel);
        ran.unwrap();
        assert_eq!(uc.reg_read(Reg::RIP).unwrap(), end, "a locked instruction never completed");
        let mut stored = [0u8; 8];
        uc.mem_read(0x10000, &mut stored).unwrap();
        assert_eq!(u64::from_le_bytes(stored), 0x2_0000_0017);
        assert_eq!(uc.reg_read(Reg::RSI).unwrap(), 0x2_0000_0014, "xadd's old value");
    }

    /// #395: a 32-bit program's threads on CPUs of their own, as the
    /// runner makes them (`thread_cpu`, `start_registers`, a GDT each from
    /// `gdt32`) over one address space. They must run at the same time: the
    /// first sets a flag and spins for the second's answer without any
    /// system call (taking turns, it would spin in vain), each finds its own
    /// TIB through FS, and their `lock inc`s on one counter are not lost.
    /// #454: each waits for the other with no bound on its spins, so how
    /// fast the host runs them does not matter; the run's 60 s time limit
    /// is the deadline, and a thread that stops short says after how long
    /// and whether its time limit stopped it.
    #[test]
    fn two_32_bit_threads_on_cpus_of_their_own_run_at_once() {
        const CODE: u32 = 0x10000;
        const DATA: u32 = 0x11000;
        const TIBS: [u32; 2] = [0x12000, 0x13000];
        const GDTS: [u32; 2] = [0x14000, 0x15000];
        const ROUNDS: u32 = 100_000;
        const UC_QUERY_TIMEOUT: i32 = 4;
        unsafe extern "C" {
            fn uc_query(uc: *mut std::ffi::c_void, kind: i32, result: *mut usize) -> i32;
        }
        let parallel = ParallelCpus::hold();
        let space = crate::space::AddressSpace::new();
        let mut setup = thread_cpu(false).unwrap();
        let mut cursor = space.attach(&mut setup);
        assert!(space.map(&mut setup, &mut cursor, CODE as u64, 0x8000));
        let rounds = ROUNDS.to_le_bytes();
        // mov eax, fs:[0x18]; mov [esi], eax (its TIB's self pointer);
        // mov dword [ebx+4], 1 (the flag); until the answer: cmp dword
        // [ebx+16], 1; je; pause; jmp; then `lock inc dword [ebx]` ROUNDS
        // times.
        let mut first = vec![0x64, 0xA1, 0x18, 0, 0, 0, 0x89, 0x06, 0xC7, 0x43, 0x04, 1, 0, 0, 0];
        first.extend_from_slice(&[0x83, 0x7B, 0x10, 0x01, 0x74, 0x04, 0xF3, 0x90, 0xEB, 0xF6, 0xB9]);
        first.extend_from_slice(&rounds);
        first.extend_from_slice(&[0xF0, 0xFF, 0x03, 0xE2, 0xFB]);
        // The second: its TIB, then waits for the flag (cmp dword [ebx+4],
        // 1) and answers (mov dword [ebx+16], 1), then the same increments.
        let mut second = vec![0x64, 0xA1, 0x18, 0, 0, 0, 0x89, 0x06];
        second.extend_from_slice(&[0x83, 0x7B, 0x04, 0x01, 0x74, 0x04, 0xF3, 0x90, 0xEB, 0xF6, 0xC7, 0x43, 0x10, 1, 0, 0, 0, 0xB9]);
        second.extend_from_slice(&rounds);
        second.extend_from_slice(&[0xF0, 0xFF, 0x03, 0xE2, 0xFB]);
        let programs = [(CODE, first), (CODE + 0x100, second)];
        for (index, (at, code)) in programs.iter().enumerate() {
            setup.mem_write(*at as u64, code).unwrap();
            setup.mem_write(TIBS[index] as u64 + 0x18, &TIBS[index].to_le_bytes()).unwrap();
            setup.mem_write(GDTS[index] as u64, &gdt32(TIBS[index])).unwrap();
        }
        let ends: Vec<u64> = programs.iter().map(|(at, code)| *at as u64 + code.len() as u64).collect();
        let together = Arc::new(std::sync::Barrier::new(2));
        let threads: Vec<_> = (0..2usize)
            .map(|index| {
                let (space, together) = (space.clone(), together.clone());
                let (begin, end) = (programs[index].0 as u64, ends[index]);
                std::thread::spawn(move || {
                    let mut uc = thread_cpu(false).unwrap();
                    let _cursor = space.attach(&mut uc);
                    let start = WorkerStart { id: index as u32 + 2, entry: begin as u32, param: 0, sp: 0x17000 - 0x800 * index as u32, teb: TIBS[index], gdt: GDTS[index] };
                    start_registers(&mut uc, false, start).unwrap();
                    uc.reg_write(Reg::EBX, DATA as u64).unwrap();
                    uc.reg_write(Reg::ESI, (DATA + 0x100 + 4 * index as u32) as u64).unwrap();
                    together.wait();
                    let started = std::time::Instant::now();
                    let ran = uc.emu_start(begin, end, 60 * SECOND_SCALE, 0);
                    let took = started.elapsed();
                    let mut timed_out = 0usize;
                    // SAFETY: the engine is open; uc_query only reads a field.
                    unsafe { uc_query(uc.get_handle() as *mut std::ffi::c_void, UC_QUERY_TIMEOUT, &mut timed_out) };
                    (ran, uc.reg_read(Reg::EIP).unwrap(), took, timed_out)
                })
            })
            .collect();
        let outcomes: Vec<_> = threads.into_iter().map(|thread| thread.join().unwrap()).collect();
        drop(parallel);
        // Taking turns, the first spins until its run's time limit stops
        // it, short of its end.
        for (index, (ran, eip, took, timed_out)) in outcomes.into_iter().enumerate() {
            ran.unwrap();
            assert_eq!(eip, ends[index], "thread {index} stopped short after {took:?} (by its time limit: {timed_out}): the threads took turns");
        }
        let word = |at: u32| {
            let mut bytes = [0u8; 4];
            setup.mem_read(at as u64, &mut bytes).unwrap();
            u32::from_le_bytes(bytes)
        };
        assert_eq!([word(DATA + 0x100), word(DATA + 0x104)], TIBS, "each thread's FS is its own TIB");
        assert_eq!(word(DATA), 2 * ROUNDS, "`lock inc` lost increments");
    }

    /// #454: every engine, as it starts, ran QEMU's `init_get_clock`,
    /// which set the process-wide `use_rt_clock` to 0 and then, once
    /// `clock_gettime(CLOCK_MONOTONIC)` had answered, back to 1. Another
    /// engine's timeout thread that read the clock in between got the
    /// time of day (`gettimeofday`, decades) instead of the monotonic
    /// clock (since boot): its run looked out of time at once and was
    /// stopped. The flag never reads 0 now while engines start.
    #[cfg(unix)]
    #[test]
    fn starting_an_engine_never_unsets_the_clock_other_engines_read() {
        unsafe extern "C" {
            fn init_get_clock();
            static use_rt_clock: i32;
        }
        // SAFETY: what every engine's start calls; sets one int.
        unsafe { init_get_clock() };
        let done = Arc::new(AtomicBool::new(false));
        let reader = {
            let done = done.clone();
            std::thread::spawn(move || {
                let mut unset = 0u64;
                while !done.load(Ordering::Relaxed) {
                    // SAFETY: an int other threads store whole.
                    if unsafe { core::ptr::read_volatile(&raw const use_rt_clock) } == 0 {
                        unset += 1;
                    }
                }
                unset
            })
        };
        for _ in 0..200_000 {
            // SAFETY: as above.
            unsafe { init_get_clock() };
        }
        done.store(true, Ordering::Relaxed);
        assert_eq!(reader.join().unwrap(), 0, "a reader saw the monotonic clock switched off while an engine started");
    }

    /// #454, the symptom: a run with a 60 s time limit, stopped by its
    /// timeout thread within milliseconds while other engines started
    /// (two_32_bit_threads_on_cpus_of_their_own_run_at_once under the
    /// whole test suite: "thread 0 did not finish" after 1 ms). Here
    /// `jmp $` runs while another thread starts engines, then stops it.
    #[test]
    fn engines_starting_meanwhile_do_not_time_a_run_out() {
        use core::ffi::c_void;
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut c_void) -> i32;
            fn uc_query(uc: *mut c_void, kind: i32, result: *mut usize) -> i32;
        }
        const UC_QUERY_TIMEOUT: i32 = 4;
        let mut uc = engine32(false);
        uc.mem_write(0x2000, &[0xEB, 0xFE]).unwrap(); // jmp $
        let engine = uc.get_handle() as usize;
        let ended = Arc::new(AtomicBool::new(false));
        let starter = {
            let ended = ended.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(20));
                for _ in 0..300 {
                    let mut other = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
                    other.reg_write(Reg::EAX, 0).unwrap();
                }
                // Again until it ends: a stop before the run began is
                // cleared as it begins.
                while !ended.load(Ordering::SeqCst) {
                    // SAFETY: the engine lives until the thread is joined.
                    unsafe { uc_emu_stop(engine as *mut c_void) };
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            })
        };
        let started = std::time::Instant::now();
        let result = uc.emu_start(0x2000, 0x2002, 60 * SECOND_SCALE, 0);
        let took = started.elapsed();
        ended.store(true, Ordering::SeqCst);
        starter.join().unwrap();
        assert_eq!(result, Ok(()));
        let mut timed_out = 0usize;
        // SAFETY: the engine is open.
        assert_eq!(unsafe { uc_query(engine as *mut c_void, UC_QUERY_TIMEOUT, &mut timed_out) }, 0);
        assert_eq!(timed_out, 0, "a 60 s time limit ended the run after {took:?}");
    }

    /// #414: a 32-bit process has no pool every CPU maps once: each CPU
    /// maps what the others allocate as it catches up. A thread in a call
    /// that gave the lock up (a sleep, a wait) and came back had not: it
    /// finished the IPC thread's pipe read into a buffer that thread had
    /// just allocated, the write found no memory there, and 32-bit
    /// Firefox's IPC thread parsed the buffer's old bytes ("failed to
    /// read handle payload", an assertion's int3). The subsystem's reads
    /// and writes through a CPU now catch it up first, unmaps included.
    #[test]
    fn a_cpu_back_in_a_call_reaches_memory_another_cpu_mapped_meanwhile() {
        const BUFFER: u64 = 0x4281_1000;
        let process = ProcessShared::new(true);
        let mut ipc = thread_cpu(false).unwrap();
        let mut other = thread_cpu(false).unwrap();
        let ipc_state = RefCell::new(RunState::new(process.clone()));
        let other_state = Rc::new(RefCell::new(RunState::new(process.clone())));
        ipc_state.borrow_mut().cursor = Some(process.space.attach(&mut ipc));
        other_state.borrow_mut().cursor = Some(process.space.attach(&mut other));
        // The other thread entered its call up to date.
        sync_space(&mut other, &other_state);
        // The IPC thread allocates its read buffer meanwhile.
        map_in(&mut ipc, &ipc_state, BUFFER, 0x1000).unwrap();
        // The other thread, back in its call, finishes the read.
        let mut memory = UnicornGuestMemory { uc: &mut other, run: Some(&other_state) };
        assert_eq!(memory.write_bytes(BUFFER as u32 + 0x10, b"message"), Some(()), "the message reaches the buffer");
        assert_eq!(ipc.mem_read_as_vec(BUFFER + 0x10, 7).unwrap(), b"message", "the IPC thread reads it there");
        assert_eq!(memory.read_bytes(BUFFER as u32 + 0x10, 7).as_deref(), Some(&b"message"[..]));
        // Freed meanwhile: gone for the other CPU too, not its old bytes.
        assert!(unmap_in(&mut ipc, &ipc_state, BUFFER, 0x1000));
        let mut memory = UnicornGuestMemory { uc: &mut other, run: Some(&other_state) };
        assert_eq!(memory.read_bytes(BUFFER as u32 + 0x10, 7), None);
        assert_eq!(memory.write_u32(BUFFER as u32, 1), None);
    }

    /// #416: a call that gives the process's lock up in the middle (a
    /// wait, a sleep, slow work) lets the other threads unmap memory
    /// meanwhile, and nobody stops this CPU for it: it is not running
    /// guest code then. Back in guest code with its old mappings it read
    /// what the address held before it was freed and given out again, and
    /// 32-bit Firefox's main thread went on with a pointer to nowhere
    /// (access violation reading 0x48400000). Leaving the call
    /// (`HookEntry`'s drop) applies the changes first.
    #[test]
    fn a_cpu_leaving_a_call_does_not_run_on_with_memory_freed_meanwhile() {
        const CODE: u64 = 0x0040_0000;
        const BUFFER: u64 = 0x4840_0000;
        let process = ProcessShared::new(true);
        let lock = process.lock.clone();
        let mut main = thread_cpu(false).unwrap();
        let mut other = thread_cpu(false).unwrap();
        let main_state = Rc::new(RefCell::new(RunState::new(process.clone())));
        let other_state = RefCell::new(RunState::new(process.clone()));
        let cursor = process.space.attach(&mut main);
        main_state.borrow_mut().cursor = Some(cursor);
        other_state.borrow_mut().cursor = Some(process.space.attach(&mut other));
        let flags = main_state.borrow().flags.clone();
        process.space.register(cursor, main.get_handle() as usize, flags);
        // The call (nop, hooked), then the program reads the buffer twice:
        // mov eax, [BUFFER]; mov ebx, [BUFFER + 4]
        map_in(&mut main, &main_state, CODE, 0x1000).unwrap();
        map_in(&mut main, &main_state, BUFFER, 0x1000).unwrap();
        let code = [0x90, 0xA1, 0x00, 0x00, 0x40, 0x48, 0x8B, 0x1D, 0x04, 0x00, 0x40, 0x48];
        main.mem_write(CODE, &code).unwrap();
        main.mem_write(BUFFER, &[0x11; 8]).unwrap();
        let hook_state = main_state.clone();
        main.add_code_hook(CODE, CODE, move |uc, _, _| {
            let _entry = HookEntry::new(uc, &hook_state, &lock);
            // The call waits without the lock; another thread frees the
            // buffer and gets the same address for memory of its own.
            let depth = lock.release_all();
            sync_space(&mut other, &other_state);
            assert!(unmap_in(&mut other, &other_state, BUFFER, 0x1000));
            map_in(&mut other, &other_state, BUFFER, 0x1000).unwrap();
            other.mem_write(BUFFER, &[0x22; 8]).unwrap();
            lock.reacquire(depth);
        })
        .unwrap();
        main.emu_start(CODE, CODE + code.len() as u64, 0, 0).unwrap();
        assert_eq!(main.reg_read(Reg::EAX).unwrap(), 0x2222_2222, "the program reads the memory there now, not the freed memory");
        assert_eq!(main.reg_read(Reg::EBX).unwrap(), 0x2222_2222);
    }

    /// #522: leaving a call catches up even when the hook's code still
    /// has the CPU's run state borrowed (`behind` cannot look then, and
    /// used to answer "not behind"): the program reads the memory there
    /// now, not what the address held before another thread freed it.
    #[test]
    fn a_cpu_leaving_a_call_with_its_state_borrowed_still_catches_up() {
        const CODE: u64 = 0x0040_0000;
        const BUFFER: u64 = 0x4840_0000;
        let process = ProcessShared::new(true);
        let lock = process.lock.clone();
        let mut main = thread_cpu(false).unwrap();
        let mut other = thread_cpu(false).unwrap();
        let main_state = Rc::new(RefCell::new(RunState::new(process.clone())));
        let other_state = RefCell::new(RunState::new(process.clone()));
        let cursor = process.space.attach(&mut main);
        main_state.borrow_mut().cursor = Some(cursor);
        other_state.borrow_mut().cursor = Some(process.space.attach(&mut other));
        let flags = main_state.borrow().flags.clone();
        process.space.register(cursor, main.get_handle() as usize, flags);
        map_in(&mut main, &main_state, CODE, 0x1000).unwrap();
        map_in(&mut main, &main_state, BUFFER, 0x1000).unwrap();
        // nop (the call); mov eax, [BUFFER]
        let code = [0x90, 0xA1, 0x00, 0x00, 0x40, 0x48];
        main.mem_write(CODE, &code).unwrap();
        main.mem_write(BUFFER, &[0x11; 4]).unwrap();
        let hook_state = main_state.clone();
        main.add_code_hook(CODE, CODE, move |uc, _, _| {
            let entry = HookEntry::new(uc, &hook_state, &lock);
            let depth = lock.release_all();
            sync_space(&mut other, &other_state);
            assert!(unmap_in(&mut other, &other_state, BUFFER, 0x1000));
            map_in(&mut other, &other_state, BUFFER, 0x1000).unwrap();
            other.mem_write(BUFFER, &[0x22; 4]).unwrap();
            lock.reacquire(depth);
            let busy = hook_state.borrow_mut();
            assert!(!behind(&hook_state), "behind cannot tell while the state is borrowed");
            drop(entry);
            drop(busy);
        })
        .unwrap();
        main.emu_start(CODE, CODE + code.len() as u64, 0, 0).unwrap();
        assert_eq!(main.reg_read(Reg::EAX).unwrap(), 0x2222_2222, "the program reads the memory there now");
    }

    /// A CPU whose outer level runs an "API call" (a nop, hooked) that
    /// runs guest code nested and then returns to its caller, as
    /// DispatchMessageW runs a window procedure; the program goes on with
    /// `mov eax, 1` up to the outer level's end. `during` runs in the
    /// nested level's first instruction, `after` once the nested level
    /// has ended. The outer level's result, EAX and EIP.
    fn outer_level_after_a_nested_one(
        during: impl Fn(&mut Unicorn<'_, ()>, &super::super::space::CpuFlags) + 'static,
        after: impl Fn(&mut Unicorn<'_, ()>, &super::super::space::CpuFlags) + 'static,
    ) -> (Result<(), uc_error>, u64, u64) {
        const CODE: u64 = 0x0040_0000;
        const CALLBACK: u64 = 0x0040_0100;
        let process = ProcessShared::new(true);
        let lock = process.lock.clone();
        let mut uc = thread_cpu(false).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        let cursor = process.space.attach(&mut uc);
        state.borrow_mut().cursor = Some(cursor);
        let flags = state.borrow().flags.clone();
        process.space.register(cursor, uc.get_handle() as usize, flags.clone());
        map_in(&mut uc, &state, CODE, 0x1000).unwrap();
        // nop (the call); mov eax, 1
        uc.mem_write(CODE, &[0x90, 0xB8, 0x01, 0x00, 0x00, 0x00]).unwrap();
        // The window procedure: mov ebx, 2; nop (the level's end).
        uc.mem_write(CALLBACK, &[0xBB, 0x02, 0x00, 0x00, 0x00, 0x90]).unwrap();
        let (hook_state, hook_flags) = (state.clone(), flags.clone());
        uc.add_code_hook(CODE, CODE, move |uc, _, _| {
            let _entry = HookEntry::new(uc, &hook_state, &lock);
            hook_state.borrow_mut().levels.push(0);
            let nested = emulate(uc, &hook_state, CALLBACK, CALLBACK as u32 + 5, 0, 0);
            hook_state.borrow_mut().levels.pop();
            assert_eq!(nested, Ok(()));
            after(uc, &hook_flags);
            // The call returns to its caller.
            uc.reg_write(Reg::EIP, CODE + 1).unwrap();
        })
        .unwrap();
        let during_flags = flags.clone();
        uc.add_code_hook(CALLBACK, CALLBACK, move |uc, _, _| during(uc, &during_flags)).unwrap();
        uc.reg_write(Reg::EAX, 0).unwrap();
        let result = emulate(&mut uc, &state, CODE, CODE as u32 + 6, 0, 0);
        let (eax, eip) = (uc.reg_read(Reg::EAX).unwrap(), uc.reg_read(Reg::EIP).unwrap());
        process.space.detach(cursor);
        (result, eax, eip)
    }

    /// #423: another thread's stop (an unmap's barrier) that reaches a
    /// nested level as it ends (a window procedure DispatchMessageW ran)
    /// ends just that level: the level takes the flag, and Unicorn's stop
    /// request with it. It used to stay set, and the outer level stopped
    /// as soon as the call returned, with no flag to say why, and ended
    /// as though the guest had: 32-bit Firefox's main thread, "guest
    /// stopped without calling ExitProcess" right after DispatchMessageW
    /// or PeekMessageW.
    #[test]
    fn a_stop_that_ends_a_nested_level_does_not_end_the_outer_one() {
        let (result, eax, eip) = outer_level_after_a_nested_one(
            |uc, flags| {
                flags.request_stop(uc.get_handle() as usize);
                // The level reached its end as the stop came.
                uc.reg_write(Reg::EIP, 0x0040_0105).unwrap();
            },
            |_, _| {},
        );
        assert_eq!(result, Ok(()));
        assert_eq!((eax, eip), (1, 0x0040_0006), "the outer level runs on to its end");
    }

    /// #423: a stop asked for (flag, then engine) once the nested level
    /// has ended is the outer level's to take: it stops, sees the flag
    /// and goes on, as for any stop (no end without a reason).
    #[test]
    fn a_stop_asked_for_after_a_nested_level_ended_is_the_outer_levels() {
        let (result, eax, eip) = outer_level_after_a_nested_one(|_, _| {}, |uc, flags| flags.request_stop(uc.get_handle() as usize));
        assert_eq!(result, Ok(()));
        assert_eq!((eax, eip), (1, 0x0040_0006), "the outer level runs on to its end");
    }

    /// #423: a CPU takes a stop with its engine's stop request: none is
    /// left to stop code the engine runs on with in the same
    /// `uc_emu_start` (an outer level, back from a hook).
    #[test]
    fn taking_a_stop_takes_the_engines_stop_request_with_it() {
        let mut uc = engine32(false);
        // 0x1000: nop (hooked); mov eax, 1
        uc.mem_write(0x1000, &[0x90, 0xB8, 0x01, 0x00, 0x00, 0x00]).unwrap();
        let flags = Arc::new(super::super::space::CpuFlags::default());
        let hook_flags = flags.clone();
        uc.add_code_hook(0x1000, 0x1000, move |uc, _, _| {
            hook_flags.request_stop(uc.get_handle() as usize);
            assert_eq!(hook_flags.take_stops(uc), (true, false));
            assert_eq!(hook_flags.take_stops(uc), (false, false), "taken once");
            uc.reg_write(Reg::EIP, 0x1001).unwrap();
        })
        .unwrap();
        uc.emu_start(0x1000, 0x1006, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 1, "no stop left once taken");
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1006);
    }

    /// #610: a call OTW makes into 64-bit code with `double` and `float`
    /// arguments (ITypeInfo::Invoke of VLC's IVLCInput::put_rate): each in
    /// the XMM register of its position, the integers in theirs, and a
    /// `double` result back from XMM0.
    #[test]
    fn a_64_bit_call_passes_floats_in_xmm_registers_and_takes_xmm0_back() {
        const CODE: u64 = 0x0040_0000;
        const STACK: u64 = 0x0050_0000;
        let process = ProcessShared::new(false);
        let mut uc = thread_cpu(true).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        state.borrow_mut().x64 = true;
        let cursor = process.space.attach(&mut uc);
        state.borrow_mut().cursor = Some(cursor);
        let flags = state.borrow().flags.clone();
        process.space.register(cursor, uc.get_handle() as usize, flags);
        map_in(&mut uc, &state, CODE, 0x1000).unwrap();
        map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
        // double f(void *this, double by, long n, float plus): by * n +
        // plus; RAX = this. cvtsi2sd xmm0, r8d; mulsd xmm0, xmm1;
        // cvtss2sd xmm3, xmm3; addsd xmm0, xmm3; mov rax, rcx; ret
        let code = [0xF2, 0x41, 0x0F, 0x2A, 0xC0, 0xF2, 0x0F, 0x59, 0xC1, 0xF3, 0x0F, 0x5A, 0xDB, 0xF2, 0x0F, 0x58, 0xC3, 0x48, 0x89, 0xC8, 0xC3];
        uc.mem_write(CODE, &code).unwrap();
        uc.reg_write(Reg::RSP, STACK + 0x8000).unwrap();
        uc.reg_write(Reg::RBX, 0x5555).unwrap();
        let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
        let args = [0x1234, 2.5f64.to_bits(), 3, u64::from(0.5f32.to_bits())];
        assert_eq!(memory.call_guest_float(CODE, &args, &[false, true, false, true]), Some((0x1234, 8.0f64.to_bits())));
        // The caller's registers as they were.
        assert_eq!((uc.reg_read(Reg::RSP).unwrap(), uc.reg_read(Reg::RBX).unwrap()), (STACK + 0x8000, 0x5555));
        process.space.detach(cursor);
    }

    /// #623: a call OTW makes into 32-bit code that returns a `double`
    /// (ITypeInfo::Invoke of an automation method without an HRESULT):
    /// the arguments on the stack, the result on the x87 stack, read from
    /// ST0 and popped, so that nine calls in a row (past the stack's eight
    /// registers) each give it back.
    #[test]
    fn a_32_bit_call_gives_back_st0_and_leaves_the_x87_stack_as_it_was() {
        const CODE: u64 = 0x0040_0000;
        const STACK: u64 = 0x0050_0000;
        let process = ProcessShared::new(false);
        let mut uc = thread_cpu(false).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        let cursor = process.space.attach(&mut uc);
        state.borrow_mut().cursor = Some(cursor);
        let flags = state.borrow().flags.clone();
        process.space.register(cursor, uc.get_handle() as usize, flags);
        map_in(&mut uc, &state, CODE, 0x1000).unwrap();
        map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
        // double __stdcall f(void *this, double by, long n, float plus):
        // by * n + plus, EAX = this. fld qword [esp+8]; fild dword
        // [esp+16]; fmulp; fadd dword [esp+20]; mov eax, [esp+4]; ret 20
        let code = [0xDD, 0x44, 0x24, 0x08, 0xDB, 0x44, 0x24, 0x10, 0xDE, 0xC9, 0xD8, 0x44, 0x24, 0x14, 0x8B, 0x44, 0x24, 0x04, 0xC2, 0x14, 0x00];
        uc.mem_write(CODE, &code).unwrap();
        uc.reg_write(Reg::ESP, STACK + 0x8000).unwrap();
        uc.reg_write(Reg::EBX, 0x5555).unwrap();
        // The x87 stack empty, as FNINIT leaves it (a program's start).
        uc.reg_write(Reg::FPTAG, 0xFFFF).unwrap();
        let before = (uc.reg_read(Reg::FPSW).unwrap(), uc.reg_read(Reg::FPTAG).unwrap());
        let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
        let by = 2.5f64.to_bits();
        for n in 1..=9u64 {
            let args = [0x1234, by & 0xFFFF_FFFF, by >> 32, n, u64::from(0.5f32.to_bits())];
            let expected = 2.5 * n as f64 + 0.5;
            assert_eq!(memory.call_guest_float(CODE, &args, &[]), Some((0x1234, expected.to_bits())), "call {n}");
        }
        // The caller's registers and x87 stack as they were: its top
        // where it was, every register empty again.
        assert_eq!((uc.reg_read(Reg::ESP).unwrap(), uc.reg_read(Reg::EBX).unwrap()), (STACK + 0x8000, 0x5555));
        assert_eq!((uc.reg_read(Reg::FPSW).unwrap() & 0x3800, uc.reg_read(Reg::FPTAG).unwrap()), (before.0 & 0x3800, before.1));
        process.space.detach(cursor);
    }

    #[test]
    fn a_read_of_gigabytes_fails_under_the_runner_as_on_bare_metal() {
        // #336/#348: a length a program got wrong (Paint's 8,570,923,464
        // bytes) fails the read, with no buffer that big made; a read
        // past the memory mapped fails too; one within it is read.
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        uc.mem_map(0x1000, 0x2000, unicorn_engine::Prot::ALL).unwrap();
        uc.mem_write(0x1FFE, &[1, 2, 3, 4]).unwrap();
        assert_eq!(read_guest(&uc, 0x1FFE, 4), Some(vec![1, 2, 3, 4]));
        assert_eq!(read_guest(&uc, 0x1000, 8_570_923_464), None);
        assert_eq!(read_guest(&uc, 0x1000, 0x7000_0000), None);
        assert_eq!(read_guest(&uc, 0x2FFF, 2), None);
        assert_eq!(read_guest(&uc, 0x2000, 0), Some(vec![]));
    }

    #[test]
    fn the_stack_and_code_are_read_from_the_registers_of_the_engines_mode() {
        // #361: a 32-bit engine has no RSP or RIP. Reading them gave 0 (a
        // fault reported "rsp 0x0") and printed Unicorn's deprecation
        // warning on every call; ESP and EIP hold the values.
        let mut uc = engine32(false);
        uc.reg_write(Reg::EIP, 0x1004).unwrap();
        assert!(!engine_x64(&uc));
        assert_eq!(uc.reg_read(Reg::RSP).unwrap_or(0), 0, "the register the old code read");
        assert_eq!(stack_pointer(&uc), 0x30000);
        assert_eq!(uc.pc_read().unwrap(), 0x1004);
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        uc.reg_write(Reg::RSP, 0x1_2345_6780).unwrap();
        uc.reg_write(Reg::RIP, 0x1_4000_1000).unwrap();
        assert!(engine_x64(&uc));
        assert_eq!(stack_pointer(&uc), 0x1_2345_6780);
        assert_eq!(uc.pc_read().unwrap(), 0x1_4000_1000);
    }

    #[test]
    fn a_32_bit_stack_is_read_as_32_bit_return_addresses() {
        // A call rel32 at 0x400100 returns to 0x400105. On a 32-bit stack
        // its return addresses are 4 bytes each: read as 8-byte words, two
        // of them side by side made one value above 4 GiB, and none showed.
        let mut uc = engine32(false);
        uc.mem_map(0x40_0000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        uc.mem_write(0x40_0100, &[0xE8, 0, 0, 0, 0]).unwrap();
        uc.mem_write(0x2FF00, &[0x05, 0x01, 0x40, 0x00, 0x05, 0x01, 0x40, 0x00]).unwrap();
        uc.reg_write(Reg::ESP, 0x2FF00).unwrap();
        assert_eq!(stack_returns(&uc), "0x400105 0x400105");
    }

    #[test]
    fn dep_stops_a_block_for_its_own_page_or_the_next() {
        assert_eq!(denied_target(0x8013_f490, 0x8013_f000), Some(0x8013_f490));
        // A block that starts 0x76 bytes before its page's end and runs
        // into the next page (Firefox's JIT code).
        assert_eq!(denied_target(0x8013_ff8a, 0x8014_0000), Some(0x8014_0000));
        assert_eq!(denied_target(0x8013_f010, 0x8014_0000), Some(0x8014_0000));
        // Another page: a probe, not the block's.
        assert_eq!(denied_target(0x8013_f010, 0x8013_e000), None);
        assert_eq!(denied_target(0x8013_f010, 0x8015_0000), None);
    }

    /// How many guest stores took Unicorn's slow path for a page not
    /// marked dirty in the TLB (`notdirty_write`, OTW's counter).
    fn slow_writes(uc: &Unicorn<'_, ()>) -> u64 {
        unsafe extern "C" {
            fn otw_slow_writes(uc: *mut std::ffi::c_void) -> u64;
        }
        // SAFETY: the handle is a live engine.
        unsafe { otw_slow_writes(uc.get_handle() as *mut std::ffi::c_void) }
    }

    #[test]
    fn a_32_bit_program_sees_cmov_and_sse2_in_cpuid() {
        // xul.dll (32-bit Firefox) asserts CPUID.1:EDX has CMOV before it
        // does anything else (#172), and needs SSE2.
        let mut uc = engine32(false);
        super::hide_sse42(&mut uc, false).unwrap();
        // mov eax, 1; xor ecx, ecx; cpuid
        uc.mem_write(0x1000, &[0xB8, 1, 0, 0, 0, 0x31, 0xC9, 0x0F, 0xA2]).unwrap();
        uc.emu_start(0x1000, 0x1009, 0, 0).unwrap();
        let (ecx, edx) = (uc.reg_read(Reg::ECX).unwrap() as u32, uc.reg_read(Reg::EDX).unwrap() as u32);
        assert_ne!(edx & (1 << 15), 0, "CMOV: edx {edx:#x}");
        assert_ne!(edx & (1 << 26), 0, "SSE2: edx {edx:#x}");
        assert_eq!(ecx & (1 << 20), 0, "SSE4.2 hidden: ecx {ecx:#x}");
    }

    /// A 32-bit engine set up as OTW runs a program: memory mapped for
    /// every use (DEP off), the fault hook over the whole address space;
    /// `dep`: DEP's TLB fill hook too. Code at 0x1000 and 0x2000, data at
    /// 0x10000, the stack below 0x30000.
    fn engine32(dep: bool) -> Unicorn<'static, ()> {
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        uc.mem_map(0x1000, 0x2000, unicorn_engine::Prot::ALL).unwrap();
        uc.mem_map(0x10000, 0x10000, unicorn_engine::Prot::ALL).unwrap();
        uc.mem_map(0x2F000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        uc.reg_write(Reg::ESP, 0x30000).unwrap();
        uc.add_mem_hook(
            HookType::MEM_READ_UNMAPPED
                | HookType::MEM_WRITE_UNMAPPED
                | HookType::MEM_FETCH_UNMAPPED
                | HookType::MEM_READ_PROT
                | HookType::MEM_WRITE_PROT
                | HookType::MEM_FETCH_PROT,
            0,
            u64::MAX,
            |_, _, _, _, _| false,
        )
        .unwrap();
        if dep {
            uc.ctl_set_tlb_type(unicorn_engine::TlbType::VIRTUAL).unwrap();
            uc.add_tlb_hook(0, u64::MAX, |_, address, _| Some(unicorn_engine::TlbEntry { paddr: address, perms: unicorn_engine::Prot::ALL }))
                .unwrap();
        }
        uc
    }

    /// #565: a fault in 64-bit code above 4 GiB (SpiderMonkey's JIT code,
    /// an image based high) is raised at its full address: the record's
    /// ExceptionAddress, the context's Rip and the return address. They
    /// were RIP's low 32 bits, an alias of the code or nothing.
    #[test]
    fn a_64_bit_fault_above_4_gib_is_raised_at_its_full_address() {
        let fault = Fault { code: crate::eh::STATUS_ACCESS_VIOLATION, pc: 0x348_c1de_16c1, params: [0, 0xb4c_0000_02bf], param_count: 2 };
        let mut full = memory::FullRegisters::default();
        full.gpr[4] = 0x7_0000_1000;
        let frame = fault_frame64(&fault, full);
        assert!(frame.base < 0x7_0000_1000 && frame.base > 0x6_ffff_0000, "below the faulting frame, not cut to 32 bits: {:#x}", frame.base);
        let find = |at: u64| frame.writes.iter().find(|(where_, _)| *where_ == at).map(|(_, bytes)| bytes.clone()).unwrap();
        let record = find(frame.record);
        let word = |bytes: &[u8], at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        assert_eq!(u32::from_le_bytes(record[0..4].try_into().unwrap()), 0xC000_0005);
        assert_eq!(word(&record, 0x10), 0x348_c1de_16c1, "ExceptionAddress");
        assert_eq!(u32::from_le_bytes(record[0x18..0x1C].try_into().unwrap()), 2);
        assert_eq!(word(&record, 0x20), 0);
        assert_eq!(word(&record, 0x28), 0xb4c_0000_02bf, "ExceptionInformation[1]");
        assert_eq!(crate::context64::decode(&find(frame.context)).rip, 0x348_c1de_16c1, "CONTEXT.Rip");
        assert_eq!(crate::context64::decode(&find(frame.context)).gpr[4], 0x7_0000_1000, "CONTEXT.Rsp");
        assert_eq!(find(frame.base), 0x348_c1de_16c1u64.to_le_bytes(), "the return address");
    }

    /// #565: the hooks see where a fault is from RIP, all 64 bits of it,
    /// for an access violation and a divide error in code above 4 GiB.
    #[test]
    fn a_fault_in_code_above_4_gib_is_seen_at_its_full_address() {
        let code_at = 0x348_c1de_1000u64;
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        uc.mem_map(code_at, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        // mov rax, [rbx]  (RBX unmapped); then xor edx, edx; div rcx (RCX 0).
        let code = [0x48, 0x8B, 0x03, 0x31, 0xD2, 0x48, 0xF7, 0xF1];
        uc.mem_write(code_at, &code).unwrap();
        uc.reg_write(Reg::RBX, 0xb4c_0000_02bf).unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let noted = seen.clone();
        uc.add_mem_hook(HookType::MEM_READ_UNMAPPED, 0, u64::MAX, move |uc, _, _, _, _| {
            noted.borrow_mut().push(fault_pc(uc));
            false
        })
        .unwrap();
        assert!(uc.emu_start(code_at, code_at + code.len() as u64, 0, 0).is_err());
        let noted = seen.clone();
        uc.add_intr_hook(move |uc, _| {
            noted.borrow_mut().push(fault_pc(uc));
            let _ = uc.emu_stop();
        })
        .unwrap();
        uc.reg_write(Reg::RCX, 0).unwrap();
        let _ = uc.emu_start(code_at + 3, code_at + code.len() as u64, 0, 0);
        assert_eq!(*seen.borrow(), [code_at, code_at + 5]);
    }

    /// #284: each divide error reaches the interrupt hook as interrupt 0.
    /// Unicorn's hook stood in for QEMU's delivery of the exception without
    /// resetting what that resets (`old_exception`), so a program whose
    /// handler mended one division by zero had its next one come as a
    /// double fault (8) and the one after as a triple fault, the CPU halted.
    #[test]
    fn every_divide_error_is_interrupt_0() {
        let mut uc = engine32(false);
        // Three times: xor edx, edx; div ecx (ECX 0: a fault); xor ecx, ecx.
        let code = [0x31, 0xD2, 0xF7, 0xF1, 0x31, 0xC9].repeat(3);
        uc.mem_write(0x1000, &code).unwrap();
        uc.reg_write(Reg::EAX, 42).unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let noted = seen.clone();
        uc.add_intr_hook(move |uc, intno| {
            noted.borrow_mut().push(intno);
            // The handler mends the divisor; the division runs again.
            let _ = uc.reg_write(Reg::ECX, 1);
        })
        .unwrap();
        uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
        assert_eq!(*seen.borrow(), [0, 0, 0]);
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 42);
    }

    /// #147: a program's stores to a page that holds no code take the fast
    /// path after the first. Unicorn kept every such store on its slow path
    /// (a helper call, a region lookup, a page lock) once any memory hook
    /// was installed, and for every page code may run in: OTW has a fault
    /// hook over the whole address space and, DEP off, maps memory for
    /// every use. 7-Zip's LZMA decoder in Firefox's installer crawled so.
    #[test]
    fn stores_to_a_page_without_code_take_the_fast_path() {
        for dep in [false, true] {
            let mut uc = engine32(dep);
            // mov ecx, 100000; again: mov [0x10000], ecx; loop again
            let code = [0xB9, 0xA0, 0x86, 0x01, 0x00, 0x89, 0x0D, 0x00, 0x00, 0x01, 0x00, 0xE2, 0xF8];
            uc.mem_write(0x1000, &code).unwrap();
            uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
            let mut stored = [0u8; 4];
            uc.mem_read(0x10000, &mut stored).unwrap();
            assert_eq!(u32::from_le_bytes(stored), 1);
            let slow = slow_writes(&uc);
            assert!(slow <= 2, "{slow} of 100000 stores took the slow path (DEP's TLB hook: {dep})");
        }
    }

    /// Code written on a page, run, and written again runs as last
    /// written: a page that holds translated code keeps its stores on the
    /// slow path, also after stores made it dirty before the code there
    /// was translated, and after stores to data beside the code
    /// (self-modifying code, unpackers).
    #[test]
    fn code_rewritten_after_it_ran_runs_as_rewritten() {
        for dep in [false, true] {
            let mut uc = engine32(dep);
            // 0x1000: mov eax, 0; ret
            uc.mem_write(0x1000, &[0xB8, 0, 0, 0, 0, 0xC3]).unwrap();
            // 0x2000: mov byte [0x1001], cl; call 0x1000; mov ebx, eax;
            //         mov [0x1800], eax (data beside the code: the page
            //         still holds it and must not become dirty);
            //         mov byte [0x1001], 7; call 0x1000
            let mut code = vec![0x88, 0x0D, 0x01, 0x10, 0x00, 0x00];
            code.push(0xE8);
            code.extend((0x1000i32 - 0x200B).to_le_bytes());
            code.extend([0x89, 0xC3]);
            code.extend([0xA3, 0x00, 0x18, 0x00, 0x00]);
            code.extend([0xC6, 0x05, 0x01, 0x10, 0x00, 0x00, 0x07]);
            code.push(0xE8);
            code.extend((0x1000i32 - 0x201E).to_le_bytes());
            uc.mem_write(0x2000, &code).unwrap();
            uc.reg_write(Reg::ECX, 5).unwrap();
            uc.emu_start(0x2000, 0x2000 + code.len() as u64, 0, 0).unwrap();
            assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 5, "DEP's TLB hook: {dep}");
            assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7, "DEP's TLB hook: {dep}");
            // Again with another first value: the code there was
            // translated and rewritten before.
            uc.reg_write(Reg::ECX, 9).unwrap();
            uc.reg_write(Reg::ESP, 0x30000).unwrap();
            uc.emu_start(0x2000, 0x2000 + code.len() as u64, 0, 0).unwrap();
            assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 9, "DEP's TLB hook: {dep}");
            assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7, "DEP's TLB hook: {dep}");
        }
    }

    /// A fault hook that handles an access (maps the memory, as OTW's does
    /// for memory another thread mapped) and asks to stop: emulation stops
    /// at that instruction, the code after it does not run. Unicorn checked
    /// after every access; since #147 the access's slow path, where the
    /// hooks run, checks.
    #[test]
    fn a_hook_stopping_on_an_access_stops_there() {
        let mut uc = engine32(false);
        uc.add_mem_hook(HookType::MEM_READ_UNMAPPED, 0x50000, 0x50FFF, |uc, _, _, _, _| {
            uc.mem_map(0x50000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
            uc.emu_stop().unwrap();
            true
        })
        .unwrap();
        // mov eax, [0x50000]; mov ebx, 1; mov ecx, 2
        let code = [0xA1, 0x00, 0x00, 0x05, 0x00, 0xBB, 0x01, 0x00, 0x00, 0x00, 0xB9, 0x02, 0x00, 0x00, 0x00];
        uc.mem_write(0x1000, &code).unwrap();
        uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 0);
        assert_eq!(uc.reg_read(Reg::ECX).unwrap(), 0);
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1000);
    }

    /// #455: a stop asked for before an instruction's store, seen on the
    /// store's slow path, leaves before the store, as a fault there would:
    /// the instruction then runs once. Unicorn stored and only then left,
    /// with the PC put back to the instruction, which ran again: an
    /// `add [m], r` added twice. 32-bit Firefox's Snappy compressor added
    /// its input's base to a match candidate twice and read 0x95bf0763.
    ///
    /// The stop comes from a hook on `out` (I/O hooks do not look for
    /// exits after them); the `add` after it loads on the fast path and
    /// stores on the slow one (its data shares a page with translated
    /// code). As OTW does, the CPU is started again where it stopped until
    /// it reaches the end.
    #[test]
    fn a_stop_seen_at_a_store_leaves_before_it_and_the_instruction_runs_once() {
        let mut uc = engine32(false);
        uc.add_insn_out_hook(|uc, _, _, _| {
            uc.emu_stop().unwrap();
        })
        .unwrap();
        let code = [
            0xE6, 0x80, // out 0x80, al
            0x83, 0x05, 0x00, 0x18, 0x00, 0x00, 0x05, // add dword [0x1800], 5
            0xBE, 0x01, 0x00, 0x00, 0x00, // mov esi, 1
        ];
        uc.mem_write(0x1000, &code).unwrap();
        let end = 0x1000 + code.len() as u64;
        let mut starts = 0;
        let mut pc = 0x1000;
        while pc != end && starts < 10 {
            uc.emu_start(pc, end, 0, 0).unwrap();
            pc = uc.reg_read(Reg::EIP).unwrap();
            starts += 1;
        }
        assert_eq!(pc, end);
        assert!(starts > 1, "the hook's stop stopped the CPU");
        let mut word = [0u8; 4];
        uc.mem_read(0x1800, &mut word).unwrap();
        assert_eq!(u32::from_le_bytes(word), 5, "the add ran once");
        assert_eq!(uc.reg_read(Reg::ESI).unwrap(), 1);
    }

    /// #455: a store to memory nobody maps (the fault hook says no) stops
    /// at the store, as a fault: nothing after it runs, the PC is the
    /// store's. Unicorn refuses such a store by asking for an exit and
    /// returning without storing; once stores looked for exits only before
    /// they stored, the rest of the block ran on, and a SEH filter that
    /// repaired the faulting write (eh_vm's check 256) saw the fault come
    /// back unrepaired.
    #[test]
    fn a_store_to_unmapped_memory_stops_at_the_store() {
        let mut uc = engine32(false);
        let code = [
            0xC7, 0x05, 0x00, 0x00, 0x05, 0x00, 0x05, 0x00, 0x00, 0x00, // mov dword [0x50000], 5
            0xBB, 0x01, 0x00, 0x00, 0x00, // mov ebx, 1
            0x83, 0x05, 0x00, 0x00, 0x01, 0x00, 0x01, // add dword [0x10000], 1
        ];
        uc.mem_write(0x1000, &code).unwrap();
        let result = uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0);
        assert_eq!(result, Err(unicorn_engine::uc_error::WRITE_UNMAPPED));
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1000);
        assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 0);
        let mut word = [0u8; 4];
        uc.mem_read(0x10000, &mut word).unwrap();
        assert_eq!(u32::from_le_bytes(word), 0);
    }

    /// #456: with an access hook installed (`OTW_WATCH`), Unicorn looks
    /// for an exit after every guest load and store in the translated
    /// code too. After a store, leaving put the PC back to the start of the
    /// instruction, which ran again: here a write hook's own stop, in OTW
    /// another thread's stop for an unmap, made `add [m], 5` add 10. The
    /// look is now before a store, so the stop is seen at the next access
    /// (the load after the add), before that instruction takes effect.
    #[test]
    fn with_a_write_hook_a_stop_at_a_store_runs_the_instruction_once() {
        let mut uc = engine32(false);
        let writes = Rc::new(std::cell::Cell::new(0));
        let seen = writes.clone();
        uc.add_mem_hook(HookType::MEM_WRITE, 0x10000, 0x10003, move |uc, _, _, _, _| {
            seen.set(seen.get() + 1);
            if seen.get() == 1 {
                uc.emu_stop().unwrap();
            }
            true
        })
        .unwrap();
        let code = [
            0x83, 0x05, 0x00, 0x00, 0x01, 0x00, 0x05, // add dword [0x10000], 5
            0x8B, 0x0D, 0x04, 0x00, 0x01, 0x00, // mov ecx, [0x10004]
            0xBE, 0x01, 0x00, 0x00, 0x00, // mov esi, 1
        ];
        uc.mem_write(0x1000, &code).unwrap();
        let end = 0x1000 + code.len() as u64;
        uc.emu_start(0x1000, end, 0, 0).unwrap();
        let mut word = [0u8; 4];
        uc.mem_read(0x10000, &mut word).unwrap();
        assert_eq!(u32::from_le_bytes(word), 5);
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1007, "stopped at the next access, after the add");
        uc.emu_start(0x1007, end, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), end);
        uc.mem_read(0x10000, &mut word).unwrap();
        assert_eq!(u32::from_le_bytes(word), 5, "the add ran once");
        assert_eq!(writes.get(), 1);
        assert_eq!(uc.reg_read(Reg::ESI).unwrap(), 1);
    }

    /// Another host thread's stop (OTW's barrier, a process ending) ends a
    /// loop of loads and stores that never leaves the guest: the CPU sees
    /// it at the next block.
    #[test]
    fn another_threads_stop_ends_a_busy_loop() {
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        let mut uc = engine32(false);
        // again: mov eax, [0x10000]; inc eax; mov [0x10000], eax; jmp again
        let code = [0xA1, 0x00, 0x00, 0x01, 0x00, 0x40, 0xA3, 0x00, 0x00, 0x01, 0x00, 0xEB, 0xF3];
        uc.mem_write(0x1000, &code).unwrap();
        let handle = uc.get_handle() as usize;
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            // SAFETY: the engine lives until the thread is joined.
            unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
        });
        uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
        stopper.join().unwrap();
        let mut count = [0u8; 4];
        uc.mem_read(0x10000, &mut count).unwrap();
        assert!(u32::from_le_bytes(count) > 1000);
    }

    /// #363: Ctrl+C (`AddressSpace::interrupt`) that comes while the CPU
    /// is in a hook, as in the API call that printed "READY" just before
    /// the program's `jmp $`, finds it out of guest code and stops no
    /// engine. Leaving the hook for guest code stops it then, though the
    /// hook moved the PC (the call returning), so the run loop services
    /// the interrupt; the guest spun on for good before.
    #[test]
    fn an_interrupt_during_a_hook_stops_the_cpu_when_it_goes_back_to_guest_code() {
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        let mut uc = engine32(false);
        // 0x1000: the "API thunk" (nop); 0x1100: jmp $, making no more calls.
        uc.mem_write(0x1000, &[0x90]).unwrap();
        uc.mem_write(0x1100, &[0xEB, 0xFE]).unwrap();
        let space = AddressSpace::new();
        let flags = Arc::new(super::super::space::CpuFlags::default());
        let cursor = space.attach(&mut uc);
        let handle = uc.get_handle() as usize;
        space.register(cursor, handle, flags.clone());
        let (hook_flags, hook_space) = (flags.clone(), space.clone());
        uc.add_code_hook(0x1000, 0x1000, move |uc, _, _| {
            // In the system, as `HookEntry::new` leaves it.
            hook_flags.in_guest.store(false, Ordering::SeqCst);
            hook_space.interrupt();
            // The call returns to its caller...
            uc.reg_write(Reg::EIP, 0x1100).unwrap();
            // ...and the CPU goes back to guest code (`HookEntry::drop`).
            hook_flags.back_to_guest(uc.get_handle() as usize);
        })
        .unwrap();
        // Were the stop lost, the loop would spin: a watchdog ends it.
        let lost = Arc::new(AtomicBool::new(false));
        let (ended, ended_rx) = std::sync::mpsc::channel::<()>();
        let watchdog_lost = lost.clone();
        let watchdog = std::thread::spawn(move || {
            if ended_rx.recv_timeout(std::time::Duration::from_secs(10)).is_err() {
                watchdog_lost.store(true, Ordering::SeqCst);
                // SAFETY: the engine lives until the thread is joined.
                unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
            }
        });
        flags.in_guest.store(true, Ordering::SeqCst);
        uc.emu_start(0x1000, 0x2000, 0, 0).unwrap();
        flags.in_guest.store(false, Ordering::SeqCst);
        ended.send(()).unwrap();
        watchdog.join().unwrap();
        assert!(!lost.load(Ordering::SeqCst), "the interrupt was lost: the guest spun until the watchdog stopped it");
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1100, "stopped where the call returned to");
        assert!(flags.interrupt.load(Ordering::SeqCst) && flags.stop.load(Ordering::SeqCst), "left for the run loop to service");
        space.detach(cursor);
    }

    /// #368: a stop asked for after the run loop looked for one and before
    /// Unicorn started (the CPU's host thread off its CPU there, longer
    /// than `interrupt` goes on calling `uc_emu_stop`) is still a stop:
    /// the engine runs none of the `jmp $` and returns, the flags left for
    /// the run loop. Unicorn clears its own stop request as it starts, so
    /// it used to be lost and the guest spun until the watchdog ended it.
    #[test]
    fn a_stop_asked_for_between_the_check_and_the_start_is_not_lost() {
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        let mut uc = engine32(false);
        uc.mem_write(0x1000, &[0xEB, 0xFE]).unwrap(); // jmp $
        let space = AddressSpace::new();
        let flags = Arc::new(super::super::space::CpuFlags::default());
        let cursor = space.attach(&mut uc);
        let handle = uc.get_handle() as usize;
        space.register(cursor, handle, flags.clone());
        let stall_space = space.clone();
        *flags.stall.lock().unwrap() = Some(Box::new(move || {
            // Another thread interrupts the process, and is done with it
            // (all its retries too), before this CPU gets to start.
            std::thread::spawn(move || stall_space.interrupt()).join().unwrap();
        }));
        let (ended, ended_rx) = std::sync::mpsc::channel::<()>();
        let lost = Arc::new(AtomicBool::new(false));
        let watchdog_lost = lost.clone();
        let watchdog = std::thread::spawn(move || {
            if ended_rx.recv_timeout(std::time::Duration::from_secs(5)).is_err() {
                watchdog_lost.store(true, Ordering::SeqCst);
                // SAFETY: the engine lives until the thread is joined.
                unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
            }
        });
        flags.in_guest.store(true, Ordering::SeqCst);
        let result = flags.run_guest(&mut uc, 0x1000, 0x2000, 0, 0);
        flags.in_guest.store(false, Ordering::SeqCst);
        let _ = ended.send(()); // (the watchdog is gone if it fired)
        watchdog.join().unwrap();
        assert!(!lost.load(Ordering::SeqCst), "the stop was lost: the guest spun until the watchdog stopped it");
        assert_eq!(result, Some(Ok(())), "the engine was started, and stopped");
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1000, "stopped where it was to start");
        assert!(flags.interrupt.load(Ordering::SeqCst) && flags.stop.load(Ordering::SeqCst), "left for the run loop to service");
        space.detach(cursor);
    }

    /// A stop asked for before the run loop looks: nothing runs.
    #[test]
    fn a_stop_asked_for_before_the_check_starts_nothing() {
        let mut uc = engine32(false);
        uc.mem_write(0x1000, &[0xEB, 0xFE]).unwrap(); // jmp $
        let flags = super::super::space::CpuFlags::default();
        flags.stop.store(true, Ordering::SeqCst);
        assert_eq!(flags.run_guest(&mut uc, 0x1000, 0x2000, 0, 0), None);
    }

    /// The engine watches the stop flag only while `run_guest` runs it: a
    /// run started otherwise afterwards is not stopped by a flag still
    /// set (or by one whose CPU is gone).
    #[test]
    fn the_engine_watches_the_stop_flag_only_during_run_guest() {
        let mut uc = engine32(false);
        // 0x1000: mov eax, 7
        uc.mem_write(0x1000, &[0xB8, 0x07, 0x00, 0x00, 0x00]).unwrap();
        let flags = super::super::space::CpuFlags::default();
        assert_eq!(flags.run_guest(&mut uc, 0x1000, 0x1005, 0, 0), Some(Ok(())));
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7);
        flags.stop.store(true, Ordering::SeqCst);
        uc.reg_write(Reg::EAX, 0).unwrap();
        uc.emu_start(0x1000, 0x1005, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7, "ran: the flag is not watched");
    }

    /// Back to guest code with no stop asked for: the CPU runs on.
    #[test]
    fn going_back_to_guest_code_with_no_stop_asked_for_runs_on() {
        let mut uc = engine32(false);
        // 0x1000: nop; mov eax, 7
        uc.mem_write(0x1000, &[0x90, 0xB8, 0x07, 0x00, 0x00, 0x00]).unwrap();
        let flags = Arc::new(super::super::space::CpuFlags::default());
        let hook_flags = flags.clone();
        uc.add_code_hook(0x1000, 0x1000, move |uc, _, _| {
            hook_flags.in_guest.store(false, Ordering::SeqCst);
            hook_flags.back_to_guest(uc.get_handle() as usize);
        })
        .unwrap();
        uc.emu_start(0x1000, 0x1006, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7);
        assert!(flags.in_guest.load(Ordering::SeqCst));
    }

    /// Data next to code on one page (as in a packed program's single
    /// section): the loop storing there sees its stores.
    #[test]
    fn a_loop_storing_into_its_own_page_sees_its_stores() {
        let mut uc = engine32(false);
        // mov ecx, 1000; again: mov [0x1800], ecx; loop again;
        // mov eax, [0x1800]
        let code = [0xB9, 0xE8, 0x03, 0x00, 0x00, 0x89, 0x0D, 0x00, 0x18, 0x00, 0x00, 0xE2, 0xF8, 0xA1, 0x00, 0x18, 0x00, 0x00];
        uc.mem_write(0x1000, &code).unwrap();
        uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 1);
    }

    /// A callback the system made at stack pointer `started` (its frame
    /// below that, the sentinel as its return address) that stops at the
    /// sentinel: with the stack pointer still at or below `started` it
    /// returned; above it, the program left it by a jump and has now
    /// returned from an outer callback, which goes on with every register
    /// as it is. CoreCLR does that after each `catch`: it restores the
    /// catching frame's registers itself from inside the handler
    /// RtlUnwindEx called, and the stale inner level then resumed at
    /// 0xBAD0 (a .NET 8 program whose finally blocks throw, #437); 32-bit
    /// programs do it with `longjmp`.
    #[test]
    fn a_callback_ending_above_where_it_started_is_an_outer_ones_return() {
        let started = 0x0080_0000u32;
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let registers = [(Reg::RBX, 0x1111_2222_3333_4444u64), (Reg::RBP, 0x0080_0400), (Reg::R12, 0xCCCC), (Reg::R15, 0xFFFF_0000_0000_000F), (Reg::RAX, 7)];
        for (register, value) in registers {
            uc.reg_write(register, value).unwrap();
        }
        // Returned from its own frame: at most back where it started.
        for rsp in [started - 0x88 + 8, started] {
            uc.reg_write(Reg::RSP, u64::from(rsp)).unwrap();
            assert!(left_callback64(&uc, started).is_none(), "rsp {rsp:#x}");
        }
        // In an outer frame: that callback returns, with these registers.
        uc.reg_write(Reg::RSP, u64::from(started) + 0x230).unwrap();
        let (resume, full) = left_callback64(&uc, started).expect("left");
        assert_eq!(resume, memory::Resume { eip: SENTINEL_BASE, esp: started + 0x230, ebp: 0x0080_0400, regs: None });
        let full = full.expect("a 64-bit thread's every register");
        assert_eq!((full.gpr[3], full.gpr[4], full.gpr[5], full.gpr[12], full.gpr[15], full.gpr[0]), (0x1111_2222_3333_4444, u64::from(started) + 0x230, 0x0080_0400, 0xCCCC, 0xFFFF_0000_0000_000F, 7));

        // A 32-bit callback: the registers a longjmp restores.
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        for (register, value) in [(Reg::EAX, 1u64), (Reg::EBX, 2), (Reg::ECX, 3), (Reg::EDX, 4), (Reg::ESI, 5), (Reg::EDI, 6), (Reg::EBP, 0x0080_0100)] {
            uc.reg_write(register, value).unwrap();
        }
        uc.reg_write(Reg::ESP, u64::from(started)).unwrap();
        assert!(left_callback(&uc, started).is_none());
        uc.reg_write(Reg::ESP, u64::from(started) + 0x40).unwrap();
        assert_eq!(left_callback(&uc, started), Some(memory::Resume { eip: SENTINEL_BASE, esp: started + 0x40, ebp: 0x0080_0100, regs: Some([1, 2, 3, 4, 5, 6]) }));
    }

    /// An engine with code at 0x1000: `add rax, 1` four times, `nop`
    /// (hooked, at `HOOKED`), `add rax, 1` eight times; and at 0x2000 code
    /// the hook runs nested: 64 times `add rbx, 1`, a block of its own each
    /// (`jmp` to the next).
    fn engine() -> Unicorn<'static, ()> {
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        uc.mem_map(0x1000, 0x2000, unicorn_engine::Prot::ALL).unwrap();
        let add = [0x48, 0x83, 0xC0, 0x01];
        let mut outer = add.repeat(4);
        outer.push(0x90);
        outer.extend(add.repeat(8));
        uc.mem_write(0x1000, &outer).unwrap();
        let mut inner = Vec::new();
        for _ in 0..64 {
            inner.extend([0x48, 0x83, 0xC3, 0x01, 0xEB, 0x00]);
        }
        uc.mem_write(0x2000, &inner).unwrap();
        uc
    }

    const HOOKED: u64 = 0x1000 + 4 * 4;
    const OUTER_END: u64 = HOOKED + 1 + 8 * 4;
    const INNER_END: u64 = 0x2000 + 64 * 6;

    /// A hook that runs guest code nested (as API calls run callbacks and
    /// other threads) whose translations replace the outer ones (the
    /// translation buffer was flushed meanwhile): the outer code goes on
    /// correctly, its instruction's hook not run again.
    #[test]
    fn hooks_survive_nested_code_flushing_translations() {
        let mut uc = engine();
        let calls = Rc::new(std::cell::Cell::new(0));
        let seen = calls.clone();
        uc.add_code_hook(HOOKED, HOOKED, move |uc, _, _| {
            seen.set(seen.get() + 1);
            // As a thread switch does: the registers saved, other code
            // run, the registers back.
            let mut saved = uc.context_alloc().unwrap();
            uc.context_save(&mut saved).unwrap();
            uc.ctl_flush_tb().unwrap();
            uc.emu_start(0x2000, INNER_END, 0, 0).unwrap();
            let rbx = uc.reg_read(Reg::RBX).unwrap();
            uc.context_restore(&saved).unwrap();
            uc.reg_write(Reg::RBX, rbx).unwrap();
        })
        .unwrap();
        uc.emu_start(0x1000, OUTER_END, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::RBX).unwrap(), 64);
        assert_eq!(uc.reg_read(Reg::RAX).unwrap(), 12);
        assert_eq!(calls.get(), 1);
        // The instruction's hooks run again the next time it runs.
        uc.emu_start(0x1000, OUTER_END, 0, 0).unwrap();
        assert_eq!(calls.get(), 2);
        assert_eq!(uc.reg_read(Reg::RAX).unwrap(), 24);
    }

    unsafe extern "C" {
        fn otw_nested_level(uc: *mut std::ffi::c_void) -> i32;
    }

    fn nested_level(uc: &Unicorn<'_, ()>) -> i32 {
        // SAFETY: an open engine.
        unsafe { otw_nested_level(uc.get_handle() as *mut std::ffi::c_void) }
    }

    /// Where the code at 0x2000 is hooked to park the host stack it runs
    /// on (`parking_hook`).
    const PARKS: u64 = 0x2000 + 20 * 6;

    /// The host stack the code at 0x2000 runs on now.
    type Running = Rc<std::cell::Cell<Option<crate::strand::Handle>>>;

    /// Hook `PARKS`: the stack that runs (`Running`) parks there, in the
    /// middle of its run, each time `parks` says so.
    fn parking_hook(uc: &mut Unicorn<'static, ()>, parks: Rc<std::cell::Cell<bool>>) -> Running {
        let running = Running::default();
        let on = running.clone();
        uc.add_code_hook(PARKS, PARKS, move |_, _, _| {
            if parks.replace(false) {
                on.get().expect("a stack runs").park();
            }
        })
        .unwrap();
        running
    }

    /// A host stack that runs the code at 0x2000 on the engine `uc`, with
    /// the registers as they are when it is first run.
    fn inner_stack(uc: &Unicorn<'static, ()>) -> Box<HostStack> {
        let link = Rc::new(StrandLink::default());
        let engine = uc.get_handle() as usize;
        let result = link.clone();
        let body = move |_: crate::strand::Handle| {
            // SAFETY: the test's engine, open until the stack is done.
            let mut uc = unsafe { Unicorn::<()>::from_handle(engine as *mut _) }.unwrap();
            result.result.set(Some(uc.emu_start(0x2000, INNER_END, 0, 0)));
        };
        // SAFETY: the engine outlives the stack (each test ends it).
        unsafe { HostStack::new(link, Box::new(body)) }.unwrap()
    }

    /// #489: a thread's run on a host stack of its own, parked in the
    /// middle (inside a hook, as a thread waits in an API call), while
    /// the run that gave it the CPU, itself inside a hook, goes on and
    /// ends: each stack finds its own levels of `uc_emu_start`. The
    /// parked run is then gone on with from outside any run, and ends.
    #[test]
    fn a_run_parked_on_a_stack_of_its_own_lets_the_one_under_it_go_on_and_end() {
        let mut uc = engine();
        let running = parking_hook(&mut uc, Rc::new(std::cell::Cell::new(true)));
        let host = inner_stack(&uc);
        running.set(Some(host.strand.handle()));
        let stack = Rc::new(RefCell::new(Some(host)));
        let mine = Rc::new(EngineLevels::new().unwrap());
        let parked: Rc<RefCell<Option<unicorn_engine::Context>>> = Rc::default();
        let (in_hook, levels, at_park) = (stack.clone(), mine.clone(), parked.clone());
        uc.add_code_hook(HOOKED, HOOKED, move |uc, _, _| {
            // As a thread switch does: this thread's registers saved,
            // the other's run, its registers kept, these back.
            let mut saved = uc.context_alloc().unwrap();
            uc.context_save(&mut saved).unwrap();
            assert_eq!(nested_level(uc), 1);
            in_hook.borrow_mut().as_mut().unwrap().run(uc, &levels, 0);
            assert_eq!(nested_level(uc), 1, "this stack's levels are back");
            let mut other = uc.context_alloc().unwrap();
            uc.context_save(&mut other).unwrap();
            *at_park.borrow_mut() = Some(other);
            uc.context_restore(&saved).unwrap();
        })
        .unwrap();
        uc.emu_start(0x1000, OUTER_END, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::RAX).unwrap(), 12, "the outer run went on to its end");
        assert_eq!(uc.reg_read(Reg::RIP).unwrap(), OUTER_END);
        assert_eq!(nested_level(&uc), 0);
        let mut host = stack.borrow_mut().take().unwrap();
        assert!(host.strand.parked());
        // Translations made anew meanwhile: the parked hook's return
        // finds its block gone and goes on from the instruction.
        uc.ctl_flush_tb().unwrap();
        uc.context_restore(parked.borrow().as_ref().unwrap()).unwrap();
        host.run(&uc, &mine, 0);
        assert!(host.strand.done());
        assert_eq!(host.link.result.take(), Some(Ok(())));
        assert_eq!(uc.reg_read(Reg::RBX).unwrap(), 64, "the parked run went on to its end, each instruction once");
        assert_eq!(nested_level(&uc), 0);
    }

    /// The same with stacks parked in any order: two threads' runs, each
    /// parked in its hook, go on in the order they parked (first parked,
    /// first to go on: not the order nested runs end in).
    #[test]
    fn runs_parked_on_stacks_of_their_own_go_on_in_any_order() {
        let mut uc = engine();
        let parks = Rc::new(std::cell::Cell::new(true));
        let running = parking_hook(&mut uc, parks.clone());
        let (mut first, mut second) = (inner_stack(&uc), inner_stack(&uc));
        let mine = EngineLevels::new().unwrap();
        let mut contexts = Vec::new();
        for stack in [&mut first, &mut second] {
            uc.reg_write(Reg::RBX, 0).unwrap();
            parks.set(true);
            running.set(Some(stack.strand.handle()));
            stack.run(&uc, &mine, 0);
            assert!(stack.strand.parked());
            let mut context = uc.context_alloc().unwrap();
            uc.context_save(&mut context).unwrap();
            assert_eq!(uc.reg_read(Reg::RBX).unwrap(), 20);
            contexts.push(context);
        }
        for (stack, context) in [&mut first, &mut second].into_iter().zip(&contexts) {
            uc.context_restore(context).unwrap();
            running.set(Some(stack.strand.handle()));
            stack.run(&uc, &mine, 0);
            assert!(stack.strand.done());
            assert_eq!(stack.link.result.take(), Some(Ok(())));
            assert_eq!(uc.reg_read(Reg::RBX).unwrap(), 64);
        }
        assert_eq!(nested_level(&uc), 0);
    }

    /// The same where the hook moves the instruction pointer on (as an
    /// API call returns): the code goes on there.
    #[test]
    fn hooks_moving_on_survive_nested_code_flushing_translations() {
        let mut uc = engine();
        uc.add_code_hook(HOOKED, HOOKED, move |uc, _, _| {
            uc.ctl_flush_tb().unwrap();
            uc.emu_start(0x2000, INNER_END, 0, 0).unwrap();
            // Skip the nop and the first two additions.
            uc.reg_write(Reg::RIP, HOOKED + 1 + 2 * 4).unwrap();
        })
        .unwrap();
        uc.emu_start(0x1000, OUTER_END, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::RBX).unwrap(), 64);
        assert_eq!(uc.reg_read(Reg::RAX).unwrap(), 10);
    }

    /// Whether the run that just ended was stopped by its time slice.
    fn slice_taken(uc: &Unicorn<'_, ()>) -> bool {
        unsafe extern "C" {
            fn otw_slice_take(uc: *mut std::ffi::c_void) -> bool;
        }
        // SAFETY: an open engine, out of its run.
        unsafe { otw_slice_take(uc.get_handle() as *mut std::ffi::c_void) }
    }

    /// #1107: code that never makes a call (two blocks jumping to each
    /// other for ever, chained) is stopped when its time slice runs out,
    /// at the start of a block, and goes on from there for another; and
    /// at the same instruction every time it is run.
    #[test]
    fn a_time_slice_stops_code_that_makes_no_calls_at_the_same_place_every_run() {
        const SLICE: u64 = 150_001;
        let run = || {
            let mut uc = two_blocks(None);
            start_slice(&uc, SLICE as u32);
            let mut stops = Vec::new();
            let mut pc = 0x1000;
            for _ in 0..3 {
                uc.emu_start(pc, 0, 60 * SECOND_SCALE, 0).unwrap();
                assert!(slice_taken(&uc), "stopped by its slice");
                assert!(!slice_taken(&uc), "taken once");
                pc = uc.reg_read(Reg::EIP).unwrap();
                let (eax, ebx) = (uc.reg_read(Reg::EAX).unwrap(), uc.reg_read(Reg::EBX).unwrap());
                // At the start of a block, none of it run.
                assert!((pc == 0x1000 && eax == ebx) || (pc == 0x1005 && eax == ebx + 1), "{pc:#x}: {eax} {ebx}");
                stops.push((pc, eax, ebx));
            }
            stops
        };
        let stops = run();
        // Two instructions a block: the last block of a slice that does
        // not fit (one instruction is left) is not begun.
        let instructions: Vec<u64> = stops.iter().map(|(_, eax, ebx)| (eax + ebx) * 2).collect();
        assert_eq!(instructions, [SLICE - 1, 2 * (SLICE - 1), 3 * (SLICE - 1)]);
        assert_eq!(run(), stops, "the same places every run");
    }

    /// With no slice set, code runs to its end however long it is; and
    /// with one, stopped and gone on with, it does the same work.
    #[test]
    fn code_stopped_by_its_time_slices_does_the_same_work() {
        let mut uc = two_blocks(Some(400_000));
        uc.emu_start(0x1000, LOOP_END, 60 * SECOND_SCALE, 0).unwrap();
        assert!(!slice_taken(&uc));
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), LOOP_END);
        assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 400_000);
        let mut uc = two_blocks(Some(400_000));
        start_slice(&uc, 0xFFFF);
        let mut pc = 0x1000;
        let mut slices = 0;
        loop {
            uc.emu_start(pc, LOOP_END, 60 * SECOND_SCALE, 0).unwrap();
            pc = uc.reg_read(Reg::EIP).unwrap();
            if !slice_taken(&uc) {
                break;
            }
            slices += 1;
        }
        assert_eq!(pc, LOOP_END);
        assert_eq!((uc.reg_read(Reg::EAX).unwrap(), uc.reg_read(Reg::EBX).unwrap()), (400_000, 400_000));
        // Five instructions a round: 2 million, 65535 a slice.
        assert_eq!(slices, 30);
    }

    /// Two blocks that jump to each other: block A (0x1000) `add eax, 1;
    /// jmp B`, block B (0x1005) `add ebx, 1`, then `cmp ebx, ecx; jne A`
    /// (`n`: Some(N), the limit in ecx, ending at `LOOP_END`) or `jmp A`
    /// (None: for ever). Translated, A and B are chained: the CPU runs
    /// them without going back to its loop, and sees an exit request only
    /// in the check at the start of each block. Stopped at A, eax == ebx;
    /// at B, eax == ebx + 1.
    fn two_blocks(n: Option<u32>) -> Unicorn<'static, ()> {
        let mut uc = engine32(false);
        let mut code = vec![0x83, 0xC0, 0x01, 0xEB, 0x00, 0x83, 0xC3, 0x01];
        match n {
            Some(n) => {
                code.extend([0x39, 0xCB, 0x75, 0xF4]);
                uc.reg_write(Reg::ECX, n.into()).unwrap();
            }
            None => code.extend([0xEB, 0xF6]),
        }
        uc.mem_write(0x1000, &code).unwrap();
        uc
    }

    const BLOCK_A: u64 = 0x1000;
    const BLOCK_B: u64 = 0x1005;
    const LOOP_END: u64 = 0x100C;

    /// Where a stop left the two blocks: at the start of one of them, with
    /// the counters as that block's start has them.
    fn assert_stopped_at_a_block_start(uc: &Unicorn<'_, ()>) -> u64 {
        let pc = uc.reg_read(Reg::EIP).unwrap();
        let (eax, ebx) = (uc.reg_read(Reg::EAX).unwrap(), uc.reg_read(Reg::EBX).unwrap());
        match pc {
            BLOCK_A => assert_eq!(eax, ebx, "stopped at A"),
            BLOCK_B => assert_eq!(eax, ebx + 1, "stopped at B"),
            LOOP_END => assert_eq!(eax, ebx, "ended"),
            _ => panic!("stopped at {pc:#x}, not at a block's start"),
        }
        pc
    }

    /// #163: another host thread's `uc_emu_stop` (OTW stops a CPU so to
    /// apply another thread's `VirtualFree`, or to end a process) ends
    /// chained blocks at the start of the next block, with the PC there:
    /// emulation resumed from it runs every instruction exactly once.
    /// Unicorn called a helper at every block's start for this; the check
    /// is inline now and the CPU loop sets the PC.
    ///
    /// #433: the loop has no end of its own until `STOPS` stops have ended
    /// runs; only then is its limit set, a little further on. The loop had
    /// a fixed length (20M rounds, about 40 ms), and on CI's 4-CPU Intel
    /// Mac, busy with the other tests, the stopper thread often did not
    /// get a CPU once before it ended: the test failed with no stop sent,
    /// let alone lost (and a stop sent between runs is ignored). Now a
    /// loop that ends without the stops ran 2^32 rounds, thousands of
    /// stops of which none ended a run.
    #[test]
    fn another_threads_stops_end_chained_blocks_at_a_block_start() {
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        const STOPS: u32 = 3;
        const ROUNDS_AFTER: u64 = 1_000_000;
        let mut uc = two_blocks(Some(u32::MAX));
        let handle = uc.get_handle() as usize;
        let done = Arc::new(AtomicBool::new(false));
        let finished = done.clone();
        let stopper = std::thread::spawn(move || {
            while !finished.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_micros(500));
                // SAFETY: the engine lives until the thread is joined.
                unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
            }
        });
        let (mut pc, mut stops) = (BLOCK_A, 0);
        let mut limit = u64::from(u32::MAX);
        loop {
            uc.emu_start(pc, LOOP_END, 0, 0).unwrap();
            pc = assert_stopped_at_a_block_start(&uc);
            if pc == LOOP_END {
                break;
            }
            stops += 1;
            if stops == STOPS {
                limit = uc.reg_read(Reg::EBX).unwrap() + ROUNDS_AFTER;
                uc.reg_write(Reg::ECX, limit).unwrap();
            }
        }
        done.store(true, Ordering::Relaxed);
        stopper.join().unwrap();
        assert!(stops >= STOPS, "{} rounds ran with {stops} stops: another thread's stops were lost", u32::MAX);
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), limit);
        assert_eq!(uc.reg_read(Reg::EBX).unwrap(), limit);
    }

    /// #163: a block hook that asks to stop stops before the block's first
    /// instruction, the PC at the block; resumed, the loop ends as if never
    /// stopped.
    #[test]
    fn a_block_hook_stopping_stops_at_the_blocks_start() {
        const N: u32 = 1000;
        let mut uc = two_blocks(Some(N));
        let calls = Rc::new(std::cell::Cell::new(0u32));
        let stopped_at = Rc::new(std::cell::Cell::new(0u64));
        let (seen, at) = (calls.clone(), stopped_at.clone());
        uc.add_block_hook(BLOCK_A, BLOCK_B, move |uc, address, _| {
            seen.set(seen.get() + 1);
            if seen.get() % 333 == 0 {
                at.set(address);
                uc.emu_stop().unwrap();
            }
        })
        .unwrap();
        let (mut pc, mut stops) = (BLOCK_A, 0);
        loop {
            uc.emu_start(pc, LOOP_END, 0, 0).unwrap();
            pc = assert_stopped_at_a_block_start(&uc);
            if pc == LOOP_END {
                break;
            }
            assert_eq!(pc, stopped_at.get());
            stops += 1;
        }
        assert_eq!(stops, 6);
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), N as u64);
        assert_eq!(uc.reg_read(Reg::EBX).unwrap(), N as u64);
        // Every block's hook ran once, and once more for each stop.
        assert_eq!(calls.get(), 2 * N + stops);
    }

    /// #163: a block hook that moves the PC elsewhere (as OTW's API thunks
    /// return to the caller): the block does not run, the code at the new
    /// PC does (the PC the hook set is kept, not reset to the block).
    #[test]
    fn a_block_hook_moving_the_pc_runs_the_code_there() {
        let mut uc = engine32(false);
        // 0x1000: mov ecx, 1; 0x1100: mov edx, 2
        uc.mem_write(0x1000, &[0xB9, 0x01, 0x00, 0x00, 0x00]).unwrap();
        uc.mem_write(0x1100, &[0xBA, 0x02, 0x00, 0x00, 0x00]).unwrap();
        // Once: were the PC put back to the block, it would run.
        let moved = std::cell::Cell::new(false);
        uc.add_block_hook(0x1000, 0x1000, move |uc, _, _| {
            if !moved.replace(true) {
                uc.reg_write(Reg::EIP, 0x1100).unwrap();
            }
        })
        .unwrap();
        uc.emu_start(0x1000, 0x1105, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::ECX).unwrap(), 0);
        assert_eq!(uc.reg_read(Reg::EDX).unwrap(), 2);
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1105);
    }

    /// #163: `uc_emu_start`'s timeout (its own thread calls `uc_emu_stop`)
    /// ends a block that jumps to itself, and chained blocks that loop for
    /// ever, at a block's start; resumed with another timeout, they go on
    /// from there. A lost stop shows as a run far longer than its timeout
    /// (a rescuer thread stops the engine every 2 s, so the test fails
    /// instead of hanging); see `cpu_arm64::tests` for the ARM64 host case.
    #[test]
    fn a_timeout_ends_endless_chained_blocks() {
        use crate::platform::time::{Duration, Instant};
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        let mut uc = two_blocks(None);
        let handle = uc.get_handle() as usize;
        // (The rescuer waits for the test's end, not 2 s more after it:
        // its sleep was 2 s of the test's time, #937.)
        let (done, finished) = std::sync::mpsc::channel::<()>();
        let rescuer = std::thread::spawn(move || {
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = finished.recv_timeout(Duration::from_secs(2)) {
                // SAFETY: the engine lives until the thread is joined.
                unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
            }
        });
        let timed = |uc: &mut Unicorn<'static, ()>, pc: u64, end: u64| {
            let started = Instant::now();
            uc.emu_start(pc, end, 2_000, 0).unwrap();
            let took = started.elapsed();
            assert!(took < Duration::from_millis(500), "a 2 ms timeout ended the run after {took:?}: its stop was lost");
        };
        // 0x2000: again: jmp again
        uc.mem_write(0x2000, &[0xEB, 0xFE]).unwrap();
        timed(&mut uc, 0x2000, 0x2002);
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x2000);

        let mut pc = BLOCK_A;
        for _ in 0..100 {
            timed(&mut uc, pc, LOOP_END);
            pc = assert_stopped_at_a_block_start(&uc);
            assert_ne!(pc, LOOP_END);
        }
        drop(done);
        rescuer.join().unwrap();
        assert!(uc.reg_read(Reg::EAX).unwrap() > 1000, "the loop did not go on");
    }

    /// #410: `uc_emu_start` starts its timeout's thread before it clears
    /// the CPU's exit request of earlier runs. A thread that starts the run
    /// and is then off its CPU for longer than the timeout (a loaded host)
    /// gets there after the timeout's `uc_emu_stop`: the clearing wiped
    /// that stop's exit request, and `jmp $` ran until someone else
    /// stopped it. The engine now looks at the stop request after the
    /// clearing. `otw_before_start` holds the run where the clearing is
    /// until the timeout has fired.
    #[test]
    fn a_timeout_that_fires_before_the_run_begins_is_not_lost() {
        use core::ffi::c_void;
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut c_void) -> i32;
            fn uc_query(uc: *mut c_void, kind: i32, result: *mut usize) -> i32;
            fn otw_before_start(uc: *mut c_void, f: Option<extern "C" fn(*mut c_void)>, data: *mut c_void);
        }
        const UC_QUERY_TIMEOUT: i32 = 4;
        /// Waits (at most 5 s) until the timeout's thread has stopped the run.
        extern "C" fn until_timed_out(uc: *mut c_void) {
            let started = std::time::Instant::now();
            let mut timed_out = 0usize;
            // SAFETY: the engine is open; uc_query only reads a field.
            while unsafe { uc_query(uc, UC_QUERY_TIMEOUT, &mut timed_out) } == 0
                && timed_out == 0
                && started.elapsed() < std::time::Duration::from_secs(5)
            {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        let mut uc = engine32(false);
        uc.mem_write(0x2000, &[0xEB, 0xFE]).unwrap(); // jmp $
        let handle = uc.get_handle() as *mut c_void;
        // SAFETY: the engine outlives the callback, which is removed below.
        unsafe { otw_before_start(handle, Some(until_timed_out), handle) };
        let (ended, ended_rx) = std::sync::mpsc::channel::<()>();
        let engine = handle as usize;
        let lost = Arc::new(AtomicBool::new(false));
        let watchdog_lost = lost.clone();
        let watchdog = std::thread::spawn(move || {
            if ended_rx.recv_timeout(std::time::Duration::from_secs(10)).is_err() {
                watchdog_lost.store(true, Ordering::SeqCst);
                // SAFETY: the engine lives until the thread is joined.
                unsafe { uc_emu_stop(engine as *mut c_void) };
            }
        });
        let result = uc.emu_start(0x2000, 0x2002, 2_000, 0);
        let _ = ended.send(());
        watchdog.join().unwrap();
        unsafe { otw_before_start(handle, None, core::ptr::null_mut()) };
        assert!(!lost.load(Ordering::SeqCst), "the timeout's stop was lost: jmp $ ran until the watchdog stopped it");
        assert_eq!(result, Ok(()));
        let mut timed_out = 0usize;
        // SAFETY: the engine is open.
        assert_eq!(unsafe { uc_query(handle, UC_QUERY_TIMEOUT, &mut timed_out) }, 0);
        assert_eq!(timed_out, 1, "ended by its timeout");
        assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x2000);
    }

    /// #424: another thread's `uc_emu_stop` (an unmap's barrier) asks for
    /// the stop first and requests the exit after it. A CPU that reached an
    /// API thunk in between skipped the thunk's hook (a stop was asked
    /// for) and, with no exit requested yet, ran the thunk's own `ret`:
    /// the call did nothing and returned with its arguments still on the
    /// stack. 32-bit Firefox's `readLock` then popped its caller's EBP as
    /// the return address and ran its stack. The CPU now leaves before the
    /// instruction whose hooks it skips, and makes the call when it goes
    /// on. `otw_ask_stop_only` stands in for the stopping thread caught
    /// between its two stores.
    #[test]
    fn a_stop_asked_for_as_a_call_is_reached_does_not_skip_the_call() {
        unsafe extern "C" {
            fn otw_ask_stop_only(uc: *mut std::ffi::c_void);
        }
        const THUNK: u64 = 0x2000;
        const SLOT: u64 = 0x10010;
        let mut uc = engine32(false);
        let code = [
            0xA3, 0x00, 0x00, 0x01, 0x00, // mov [0x10000], eax (the stop comes here)
            0x6A, 0x55, // push 0x55 (the argument)
            0xFF, 0x15, 0x10, 0x00, 0x01, 0x00, // call [SLOT]
            0x89, 0xE3, // mov ebx, esp
        ];
        let end = 0x1000 + code.len() as u64;
        uc.mem_write(0x1000, &code).unwrap();
        uc.mem_write(SLOT, &(THUNK as u32).to_le_bytes()).unwrap();
        uc.mem_write(THUNK, &[0xC3]).unwrap(); // a thunk: `ret`, as OTW's
        let asked = Rc::new(std::cell::Cell::new(false));
        let ask = asked.clone();
        uc.add_mem_hook(HookType::MEM_WRITE, 0x10000, 0x10003, move |uc, _, _, _, _| {
            if !ask.replace(true) {
                // SAFETY: the hook's own engine, open.
                unsafe { otw_ask_stop_only(uc.get_handle() as *mut _) };
            }
            true
        })
        .unwrap();
        // The call, as the thunk hook makes it: stdcall, one argument.
        let calls = Rc::new(std::cell::Cell::new(0));
        let counted = calls.clone();
        uc.add_code_hook(THUNK, THUNK, move |uc, _, _| {
            counted.set(counted.get() + 1);
            let esp = uc.reg_read(Reg::ESP).unwrap();
            let mut back = [0u8; 4];
            uc.mem_read(esp, &mut back).unwrap();
            uc.reg_write(Reg::EAX, 0x1234).unwrap();
            uc.reg_write(Reg::ESP, esp + 8).unwrap();
            uc.reg_write(Reg::EIP, u32::from_le_bytes(back) as u64).unwrap();
        })
        .unwrap();
        let mut pc = 0x1000;
        // A stopped run goes on where it stopped, as `emulate` does.
        for _ in 0..4 {
            uc.emu_start(pc, end, 0, 0).unwrap();
            pc = uc.reg_read(Reg::EIP).unwrap();
            if pc == end {
                break;
            }
        }
        assert!(asked.get());
        assert_eq!(pc, end);
        assert_eq!(calls.get(), 1, "the call was made once (its hook skipped, the thunk's `ret` ran instead)");
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 0x1234);
        assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 0x30000, "the call popped its argument");
    }

    /// A stop asked for while no run is going (it has nothing to stop)
    /// does not end the next run: `uc_emu_start` clears it before it
    /// looks at the stop request (#410).
    #[test]
    fn a_stop_asked_for_between_runs_does_not_end_the_next_one() {
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        let mut uc = engine32(false);
        // 0x1000: mov eax, 7
        uc.mem_write(0x1000, &[0xB8, 0x07, 0x00, 0x00, 0x00]).unwrap();
        uc.emu_start(0x1000, 0x1005, 0, 0).unwrap();
        uc.reg_write(Reg::EAX, 0).unwrap();
        // SAFETY: the engine is open.
        unsafe { uc_emu_stop(uc.get_handle() as *mut std::ffi::c_void) };
        uc.emu_start(0x1000, 0x1005, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7, "the stale stop ended the run");
    }
}
