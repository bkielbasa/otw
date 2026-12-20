//! ARM64 (`0xAA64`) CPU backend backed by Unicorn `Arch::ARM64`.
//!
//! Maps ARM64 PE32+ executables and companion DLLs into [`AddressSpace`],
//! installs `svc #0` IAT thunks at `THUNK_BASE` and `svc #1` callback/yield
//! sentinels at `SENTINEL_BASE`, sets `X18` to the thread's 64-bit TEB, and
//! routes system calls, DEP/memory faults, and multi-CPU worker threads
//! through [`SystemCalls`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use unicorn_engine::{
    uc_error,
    unicorn_const::{Arch, HookType, MemType, Mode, SECOND_SCALE},
    RegisterARM64 as Reg, Unicorn,
};

use super::{
    context_arm64,
    cpu::{insn_slice, start_slice, EngineLevels, HostStack, RunError, RunResult, StrandLink, TEB64_SIZE},
    iat::THUNK_BASE,
    image::{Image, EXCEPTION_DISPATCHER, KERNEL_DLL, THREAD_RETURN},
    layout::{SENTINEL_BASE, STACK_BASE, STACK_SIZE, STACK_TOP, TIB_BASE},
    lock::BigLock,
    memory::{self, GuestMemory, ThreadRun, HEAP_BASE, HEAP_SIZE},
    pe::IMAGE_FILE_MACHINE_ARM64,
    space::{AddressSpace, Cursor},
    syscall::SystemCalls,
};

const POOL_START: u64 = memory::POOL_BASE as u64;
const POOL_END: u64 = memory::NTDLL_HANDLE as u64;
const ARM64_STACK_LOW: u32 = 0x0001_0000;
const PAGE_SIZE: u32 = 0x1000;
const YIELD_ADDRESS: u32 = SENTINEL_BASE + 0x100;
const THREAD_STOP: u32 = SENTINEL_BASE + 0x200;
const MAX_INSTRUCTIONS: usize = 0;
const TIMEOUT_SECONDS: u64 = 0;
const MAX_CALLBACK_DEPTH: usize = 48;

/// AArch64 `svc #0` and `svc #1` encodings (little-endian u32).
const INSN_SVC_0: u32 = 0xD400_0001;
const INSN_SVC_1: u32 = 0xD400_0021;
/// AArch64 `CPACR_EL1.FPEN = 0b11` (bits 21:20).
const CPACR_FPEN_ALL: u64 = 3 << 20;
/// Windows `STATUS_STACK_BUFFER_OVERRUN` (`__fastfail` / `brk #0xf003`).
use crate::eh::STATUS_STACK_BUFFER_OVERRUN;
/// Windows `STATUS_ILLEGAL_INSTRUCTION`.
const STATUS_ILLEGAL_INSTRUCTION: u32 = 0xC000_001D;

const X_REGS: [Reg; 31] = [
    Reg::X0, Reg::X1, Reg::X2, Reg::X3, Reg::X4, Reg::X5, Reg::X6, Reg::X7,
    Reg::X8, Reg::X9, Reg::X10, Reg::X11, Reg::X12, Reg::X13, Reg::X14, Reg::X15,
    Reg::X16, Reg::X17, Reg::X18, Reg::X19, Reg::X20, Reg::X21, Reg::X22, Reg::X23,
    Reg::X24, Reg::X25, Reg::X26, Reg::X27, Reg::X28, Reg::X29, Reg::X30,
];

const Q_REGS: [Reg; 32] = [
    Reg::Q0, Reg::Q1, Reg::Q2, Reg::Q3, Reg::Q4, Reg::Q5, Reg::Q6, Reg::Q7,
    Reg::Q8, Reg::Q9, Reg::Q10, Reg::Q11, Reg::Q12, Reg::Q13, Reg::Q14, Reg::Q15,
    Reg::Q16, Reg::Q17, Reg::Q18, Reg::Q19, Reg::Q20, Reg::Q21, Reg::Q22, Reg::Q23,
    Reg::Q24, Reg::Q25, Reg::Q26, Reg::Q27, Reg::Q28, Reg::Q29, Reg::Q30, Reg::Q31,
];

struct ProcessShared {
    lock: Arc<BigLock>,
    space: Arc<AddressSpace>,
    tibs: Mutex<Vec<(u32, u32)>>,
    next_thread: AtomicU32,
    first_thread: AtomicU32,
    tls_templates: Mutex<Vec<Vec<u8>>>,
    ending: AtomicBool,
    exit_request: Mutex<Option<u32>>,
    engines: Mutex<Vec<usize>>,
    workers: Mutex<Vec<std::thread::JoinHandle<()>>>,
    parallel: bool,
    live_workers: AtomicU32,
    code: Mutex<Vec<(u64, u64)>>,
    data: Mutex<Vec<(u64, u64)>>,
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

    fn new_thread_id(&self, subsystem: Option<&Rc<dyn SystemCalls>>) -> u32 {
        let local = self.next_thread.fetch_add(1, Ordering::SeqCst);
        subsystem.map_or(local, |calls| calls.new_thread_id(local))
    }

    fn tib_of(&self, id: u32) -> Option<u32> {
        self.tibs().iter().find(|(t, _)| *t == id).map(|(_, b)| *b)
    }

    fn end(&self) {
        self.ending.store(true, Ordering::SeqCst);
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        for &engine in self.engines.lock().unwrap_or_else(|p| p.into_inner()).iter() {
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

struct ThreadSlot {
    id: u32,
    context: unicorn_engine::Context,
    levels: Vec<u32>,
    callback_depth: usize,
    retry_pc: Option<u32>,
    /// Its host stack (#489), once it has run: its calls in progress are
    /// on it.
    host: Option<Box<HostStack>>,
    /// It parked in the middle of a call (`park_thread`), or where its
    /// time slice ran out: it goes on there.
    in_place: bool,
    /// Parked so in its own code (its time slice ran out, #1107), not in
    /// a call.
    own_code: bool,
}

#[derive(Clone, Copy, Debug)]
enum ThreadSignal {
    Suspend,
    Exit(u32),
}

struct Recipe {
    iat: super::iat::Iat,
    syscalls: Rc<dyn SystemCalls>,
    thunk_end: u32,
}

struct RunState<'a> {
    process: Arc<ProcessShared>,
    cursor: Option<Cursor>,
    /// The address space's change count when this CPU last applied the
    /// changes (`sync_space`, `keep_up`).
    space_seen: std::cell::Cell<usize>,
    worker: bool,
    recipe: Option<Rc<Recipe>>,
    flags: Arc<super::space::CpuFlags>,
    exit_code: Option<u32>,
    api_calls: usize,
    error: Option<String>,
    pump: Option<Box<dyn FnMut(bool) + 'a>>,
    callback_depth: usize,
    levels: Vec<u32>,
    resume: Option<memory::Resume>,
    resume_full: Option<memory::FullRegisters>,
    fault: Option<Fault>,
    denied_fetch: Option<Arc<AtomicU64>>,
    subsystem: Option<Rc<dyn SystemCalls>>,
    dispatcher: u32,
    can_yield: bool,
    yielding: bool,
    yielded: bool,
    yield_pc: u32,
    threads: Vec<ThreadSlot>,
    running: Vec<u32>,
    /// The registers of the threads under the running one, each kept
    /// where it let the next one run: in one of its calls (#508).
    /// (Third: whether it is in a call, not stopped in its own code.)
    beneath: Vec<(u32, unicorn_engine::Context, bool)>,
    /// The running thread was stopped in its own code (its time slice
    /// ran out, #1107), not in a call.
    own_code: bool,
    /// The host stack the running thread's calls are on (#489), with its
    /// link to the thread that gave it the CPU. None: the host thread's
    /// own stack (the first thread; a thread on a CPU of its own).
    strand: Option<(super::strand::Handle, Rc<StrandLink>)>,
    /// Blocks for Unicorn's levels of a stack that gave the CPU to
    /// another, to use again.
    spare_levels: Vec<EngineLevels>,
    thread_signal: Option<ThreadSignal>,
    thread_return: u32,
    shared_buffers: std::collections::HashMap<u64, (u64, Option<u32>)>,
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

fn space_generation(state: &Rc<RefCell<RunState<'_>>>) -> u64 {
    state.borrow().process.space.generation()
}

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

fn map_in(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>, va: u64, size: u64) -> Result<(), uc_error> {
    let (space, mut cursor) = {
        let state = state.borrow();
        (state.process.space.clone(), state.cursor.ok_or(uc_error::ARG)?)
    };
    if space.map(uc, &mut cursor, va, size) { Ok(()) } else { Err(uc_error::MAP) }
}

fn unmap_in(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>, va: u64, size: u64) -> bool {
    let (space, mut cursor) = {
        let state = state.borrow();
        let Some(cursor) = state.cursor else { return false };
        (state.process.space.clone(), cursor)
    };
    space.unmap(uc, &mut cursor, va, size)
}

fn sync_space(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>) {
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
fn keep_up(uc: &mut Unicorn<'_, ()>, state: &RefCell<RunState<'_>>) {
    if behind(state) {
        sync_space(uc, state);
    }
}

/// Whether other CPUs changed the address space since this one last
/// applied the changes (as `cpu::behind`).
fn behind(state: &RefCell<RunState<'_>>) -> bool {
    state.try_borrow().is_ok_and(|state| state.cursor.is_some() && state.process.space.changes() != state.space_seen.get())
}

#[derive(Clone, Copy, Debug)]
struct Fault {
    code: u32,
    pc: u64,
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
            code => format!("exception {code:#010x} at {:#010x}", self.pc),
        }
    }
}

fn current_tib(state: &RunState<'_>) -> u32 {
    let id = state.running.last().copied().unwrap_or_else(|| state.process.first_thread());
    state.process.tib_of(id).unwrap_or(TIB_BASE)
}

fn init_teb64(uc: &mut Unicorn<'_, ()>, teb: u32, top: u32, bottom: u32, pid: u32, thread: u32) -> Result<(), RunError> {
    let peb = teb + 0x2000;
    for (offset, value) in [
        (0x00u32, u64::MAX),
        (0x08, top as u64),
        (0x10, bottom as u64),
        (0x30, teb as u64),
        (0x40, pid as u64),
        (0x48, thread as u64),
        (0x60, peb as u64),
        (0x2000 + 0x20, (peb + 0x400) as u64),
    ] {
        uc.mem_write((teb + offset) as u64, &value.to_le_bytes())
            .map_err(|error| RunError::Unicorn("initialising the ARM64 TEB", error))?;
    }
    uc.reg_write(Reg::X18, teb as u64)
        .map_err(|error| RunError::Unicorn("setting X18 to the TEB", error))
}

fn tls_templates(process: &Image, uc: &mut Unicorn<'_, ()>) -> Vec<Vec<u8>> {
    let mut templates = Vec::new();
    for module in &process.modules {
        let memory = &module.memory;
        let read32 = |at: usize| memory.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let Some(pe) = read32(0x3C).map(|v| v as usize) else { continue };
        let directories = pe + 24 + 112;
        let (Some(rva), Some(size)) = (read32(directories + 9 * 8), read32(directories + 9 * 8 + 4)) else { continue };
        if rva == 0 || size == 0 {
            continue;
        }
        let at = rva as usize;
        let field = |index: usize| read32(at + index * 8).unwrap_or(0);
        let (start, end, index_va) = (field(0), field(1), field(2));
        let zero_fill = read32(at + 32).unwrap_or(0);
        let base = module.image.image_base;
        let data = memory.get(start.wrapping_sub(base) as usize..end.wrapping_sub(base) as usize).unwrap_or_default();
        // (SizeOfZeroFill is the file's: no template of gigabytes, #348.)
        let template = crate::sized::tls_template(data, zero_fill);
        let _ = uc.mem_write(index_va as u64, &(templates.len() as u32).to_le_bytes());
        templates.push(template);
    }
    templates
}

fn install_tls<'u, 'a>(
    uc: &mut Unicorn<'u, ()>,
    state: &Rc<RefCell<RunState<'a>>>,
    templates: &[Vec<u8>],
    teb: u32,
) -> Result<(), uc_error> {
    if templates.is_empty() {
        return Ok(());
    }
    let array_size = (templates.len() as u32 * 8 + 15) & !15;
    let total = array_size + templates.iter().map(|t| (t.len() as u32 + 15) & !15).sum::<u32>();
    let mut memory = Arm64GuestMemory { uc, run: Some(state) };
    let block = memory.map_region(0x1000_0000, total.max(1)).ok_or(uc_error::NOMEM)?;
    let mut cursor = block + array_size;
    for (index, template) in templates.iter().enumerate() {
        uc.mem_write(cursor as u64, template)?;
        uc.mem_write((block + index as u32 * 8) as u64, &(cursor as u64).to_le_bytes())?;
        cursor += (template.len() as u32 + 15) & !15;
    }
    uc.mem_write((teb + 0x58) as u64, &(block as u64).to_le_bytes())
}

fn read_full(uc: &Unicorn<'_, ()>) -> memory::FullRegisters {
    let mut full = memory::FullRegisters::default();
    for (slot, register) in X_REGS.iter().enumerate() {
        full.arm64_x[slot] = uc.reg_read(*register).unwrap_or(0);
    }
    full.arm64_sp = uc.reg_read(Reg::SP).unwrap_or(0);
    full.arm64_pc = uc.reg_read(Reg::PC).unwrap_or(0);
    full.cpsr = uc.reg_read(Reg::NZCV).unwrap_or(0) as u32;
    full.fpcr = uc.reg_read(Reg::FPCR).unwrap_or(0) as u32;
    full.fpsr = uc.reg_read(Reg::FPSR).unwrap_or(0) as u32;
    for (slot, register) in Q_REGS.iter().enumerate() {
        if let Ok(bytes) = uc.reg_read_long(*register) {
            let n = bytes.len().min(16);
            full.v[slot][..n].copy_from_slice(&bytes[..n]);
        }
    }
    full
}

fn write_full(uc: &mut Unicorn<'_, ()>, full: &memory::FullRegisters, current_teb: u32) -> Result<(), uc_error> {
    for (slot, register) in X_REGS.iter().enumerate() {
        let value = if slot == 18 { current_teb as u64 } else { full.arm64_x[slot] };
        uc.reg_write(*register, value)?;
    }
    uc.reg_write(Reg::SP, full.arm64_sp)?;
    uc.reg_write(Reg::NZCV, (full.cpsr & 0xF000_0000) as u64)?;
    let _ = uc.reg_write(Reg::FPCR, full.fpcr as u64);
    let _ = uc.reg_write(Reg::FPSR, full.fpsr as u64);
    for (slot, register) in Q_REGS.iter().enumerate() {
        uc.reg_write_long(*register, &full.v[slot])?;
    }
    uc.reg_write(Reg::PC, full.arm64_pc)
}

fn deliver_fault(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) -> bool {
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
        let sp = uc.reg_read(Reg::SP).unwrap_or(0);
        let lr = uc.reg_read(Reg::X30).unwrap_or(0);
        let thread = {
            let s = state.borrow();
            s.running.last().copied().unwrap_or_else(|| s.process.first_thread())
        };
        eprintln!(
            "[eh] {} ({}, thread {thread}, sp {sp:#x}, lr {lr:#x})",
            fault.describe(),
            std::thread::current().name().unwrap_or("main"),
        );
    }
    let mut full = read_full(uc);
    full.arm64_pc = fault.pc;
    let sp = full.arm64_sp as u32;
    let base = sp.wrapping_sub(0x200 + context_arm64::RECORD_SIZE + context_arm64::CONTEXT_SIZE) & !0xF;
    let record = base + 0x30;
    let context = (record + context_arm64::RECORD_SIZE + 15) & !15;
    let params: Vec<u64> = fault.params.iter().take(fault.param_count as usize).copied().collect();
    let delivered = uc
        .mem_write(record as u64, &context_arm64::record(fault.code, 0, fault.pc, &params))
        .and_then(|()| uc.mem_write(context as u64, &context_arm64::encode(&full)))
        .and_then(|()| uc.reg_write(Reg::SP, base as u64))
        .and_then(|()| uc.reg_write(Reg::X0, record as u64))
        .and_then(|()| uc.reg_write(Reg::X1, context as u64))
        .and_then(|()| uc.reg_write(Reg::X30, fault.pc))
        .and_then(|()| uc.reg_write(Reg::PC, dispatcher as u64));
    if dispatcher == 0 || delivered.is_err() {
        state.borrow_mut().error = Some(format!("{} (cannot raise it)", fault.describe()));
        return false;
    }
    true
}

fn denied_target(pc: u64, denied_page: u64) -> Option<u64> {
    let page = pc & !0xFFF;
    if denied_page == page {
        Some(pc)
    } else if denied_page == page + 0x1000 {
        Some(denied_page)
    } else {
        None
    }
}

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
            let _ = uc.reg_write(Reg::PC, THREAD_STOP as u64);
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
    let mut memory = Arm64GuestMemory { uc, run: Some(state) };
    calls.first_thread_ended(&mut memory, code)
}

/// The process ends with `code`, from its first thread (a CPU of its
/// own's: what another thread asked for first stands, #594).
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

/// SuspendThread on the thread this CPU runs, in its own code on a CPU of
/// its own (#642), as `cpu::hold_if_suspended`: it stops here until it is
/// resumed, its registers left in `suspend`, and goes on from those
/// SetThreadContext gave it. Whether it stopped.
fn hold_if_suspended(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) -> bool {
    if !super::suspend::any() && !super::suspend::any_parked() {
        return false;
    }
    let (id, process, worker) = {
        let s = state.borrow();
        (running_thread(&s), s.process.clone(), s.worker)
    };
    if !process.parallel {
        return false;
    }
    let ending = || process.ending.load(Ordering::SeqCst) || (!worker && process.exit_request.lock().is_ok_and(|r| r.is_some()));
    if !super::suspend::holds(id, ending()) {
        super::suspend::unpark(id);
        return false;
    }
    super::suspend::park(id, read_full(uc), false);
    while super::suspend::holds(id, ending()) {
        memory::idle_wait(std::time::Duration::from_millis(1));
    }
    if let Some(full) = super::suspend::unpark(id) {
        // (X18 stays the thread's TEB.)
        let teb = process.tib_of(id).unwrap_or(uc.reg_read(Reg::X18).unwrap_or(0) as u32);
        let _ = write_full(uc, &full, teb);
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
    let lock = state.borrow().process.lock.clone();
    let flags = state.borrow().flags.clone();
    sync_space(uc, state);
    let run = |uc: &mut Unicorn<'_, ()>, from: u64| {
        let mut depth = lock.release_all();
        let mut pc = from;
        let mut last_grant: Option<(u64, u64)> = None;
        let result = loop {
            flags.in_guest.store(true, Ordering::SeqCst);
            sync_space(uc, state);
            if let Some(slot) = state.borrow().denied_fetch.as_ref() {
                slot.store(super::space::NO_FETCH, Ordering::SeqCst);
            }
            let result = flags.run_guest(uc, pc, until as u64, timeout, count).unwrap_or_else(|| {
                let _ = uc.reg_write(Reg::PC, pc);
                Ok(())
            });
            flags.in_guest.store(false, Ordering::SeqCst);

            let denied_page = state
                .borrow()
                .denied_fetch
                .as_ref()
                .map(|slot| slot.swap(super::space::NO_FETCH, Ordering::SeqCst))
                .filter(|&page| page != super::space::NO_FETCH);
            let target = (result == Err(uc_error::EXCEPTION))
                .then(|| {
                    let cur_pc = uc.reg_read(Reg::PC).unwrap_or(0);
                    denied_target(cur_pc, denied_page?).map(|target| (cur_pc, target))
                })
                .flatten();
            if let Some((cur_pc, target)) = target {
                lock.reacquire(depth);
                let again = last_grant == Some((target, space_generation(state)));
                let syscalls = state.borrow().subsystem.clone();
                let allowed = !again && syscalls.is_some_and(|calls| allow_code(uc, state, &*calls, target));
                depth = lock.release_all();
                if allowed {
                    last_grant = Some((target, space_generation(state)));
                    pc = cur_pc;
                    continue;
                }
                state.borrow_mut().fault = Some(Fault {
                    code: crate::eh::STATUS_ACCESS_VIOLATION,
                    pc: cur_pc,
                    params: [8, target],
                    param_count: 2,
                });
            }
            last_grant = None;
            let (stopped, interrupted) = flags.take_stops(uc);
            // Or stopped because its time slice ran out (#1107).
            let sliced = flags.take_slice(uc);
            if (stopped || interrupted || sliced) && result.is_ok() {
                let (worker, process) = {
                    let s = state.borrow();
                    (s.worker, s.process.clone())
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
                let cur_pc = uc.reg_read(Reg::PC).unwrap_or(until as u64);
                let done = {
                    let s = state.borrow();
                    cur_pc == until as u64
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
                        let mut memory = Arm64GuestMemory { uc, run: Some(state) };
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
                        let mut memory = Arm64GuestMemory { uc, run: Some(state) };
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
                pc = uc.reg_read(Reg::PC).unwrap_or(until as u64);
                continue;
            }
            break result;
        };
        lock.reacquire(depth);
        result
    };
    let mut result = run(uc, begin);
    while result.is_err() && deliver_fault(uc, state) {
        let next_pc = uc.reg_read(Reg::PC).unwrap_or(0);
        result = run(uc, next_pc);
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

fn apply_resume_full(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, resume: &memory::Resume) -> Result<(), uc_error> {
    let (full, teb) = {
        let mut s = state.borrow_mut();
        (s.resume_full.take(), current_tib(&s))
    };
    match full {
        Some(full) => write_full(uc, &full, teb),
        None => {
            if let Some([eax, ebx, ecx, edx, esi, edi]) = resume.regs {
                for (register, value) in [
                    (Reg::X0, eax),
                    (Reg::X19, ebx),
                    (Reg::X1, ecx),
                    (Reg::X2, edx),
                    (Reg::X20, esi),
                    (Reg::X21, edi),
                ] {
                    uc.reg_write(register, value as u64)?;
                }
            }
            uc.reg_write(Reg::X18, teb as u64)?;
            uc.reg_write(Reg::SP, resume.esp as u64)?;
            uc.reg_write(Reg::X29, resume.ebp as u64)?;
            uc.reg_write(Reg::PC, resume.eip as u64)
        }
    }
}

/// As the x86 runner's `leave_left_levels` (#459): a system call at
/// `thunk` from a thread whose stack pointer `sp` is at or above its innermost
/// callback level's boundary, on its own stack, has left that level
/// without returning (CoreCLR going on after a catch). The level ends, and
/// every level it left; the call is made again, with these registers, in
/// the level the thread is in. True when the level ends.
fn leave_left_levels(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, thunk: u64, sp: u64) -> bool {
    let (boundary, teb) = {
        let s = state.borrow();
        let Some(&boundary) = s.levels.last() else { return false };
        if s.resume.is_some() || sp < u64::from(boundary) {
            return false;
        }
        (boundary, current_tib(&s))
    };
    let read = |at: u32| {
        let mut bytes = [0u8; 8];
        uc.mem_read(u64::from(at), &mut bytes).ok().map(|_| u64::from_le_bytes(bytes))
    };
    // NT_TIB's StackBase and StackLimit.
    let (Some(base), Some(limit)) = (read(teb + 8), read(teb + 0x10)) else {
        return false;
    };
    if !super::levels::left_level(Some(u64::from(boundary)), sp, limit, base) {
        return false;
    }
    let mut full = read_full(uc);
    full.arm64_pc = thunk;
    let mut s = state.borrow_mut();
    if std::env::var_os("OTW_TRACE_THREADS").is_some() || std::env::var_os("OTW_TRACE_EH").is_some() {
        let thread = s.running.last().copied().unwrap_or_else(|| s.process.first_thread());
        eprintln!("[thread] {thread} left its callback levels {:x?} at sp {sp:#x} (#459): they end, the call at {thunk:#x} is made again", s.levels);
    }
    s.resume = Some(memory::Resume { eip: thunk as u32, esp: sp as u32, ebp: full.arm64_x[29] as u32, regs: None });
    s.resume_full = Some(full);
    drop(s);
    // Finish just this level, as for a resume that belongs further out.
    let _ = uc.reg_write(Reg::PC, u64::from(SENTINEL_BASE));
    true
}

fn resume_belongs_here(state: &RunState<'_>, resume: &memory::Resume) -> bool {
    match state.levels.last() {
        Some(boundary) => resume.esp < *boundary,
        None => true,
    }
}

fn parallel_threads() -> bool {
    static ENABLE: std::sync::Once = std::sync::Once::new();
    let on = std::env::var_os("OTW_PARALLEL_THREADS").is_some_and(|v| v != "0");
    if on {
        ENABLE.call_once(|| {
            unsafe extern "C" {
                fn otw_set_parallel_cpus(parallel: i32);
            }
            unsafe { otw_set_parallel_cpus(1) };
        });
    }
    on
}

struct HookEntry<'a> {
    run: Rc<RefCell<RunState<'a>>>,
    _hold: super::lock::Hold,
    flags: Arc<super::space::CpuFlags>,
    /// The CPU's engine, stopped on the way out if a stop came meanwhile.
    engine: usize,
}

impl<'a> HookEntry<'a> {
    fn new(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'a>>>, lock: &Arc<BigLock>) -> Self {
        let flags = state.borrow().flags.clone();
        flags.in_guest.store(false, Ordering::SeqCst);
        sync_space(uc, state);
        let hold = super::lock::Hold::new(lock);
        sync_space(uc, state);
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
        self.flags.back_to_guest(self.engine);
    }
}

struct Arm64GuestMemory<'u, 'uc, 's, 'a> {
    uc: &'u mut Unicorn<'uc, ()>,
    run: Option<&'s Rc<RefCell<RunState<'a>>>>,
}

impl Arm64GuestMemory<'_, '_, '_, '_> {
    fn find_free(&self, preferred: u32, size: u64) -> Option<u64> {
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

    fn call_guest_full(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.call_guest_vector(func, args, &[]).map(|(x0, _)| x0)
    }

    /// A call with floating-point arguments in V0-V7 (`floats`, their
    /// bits in each register's low 64) besides the integer ones: X0 and
    /// the low 64 bits of V0 it returned.
    fn call_guest_vector(&mut self, func: u64, args: &[u64], floats: &[u64]) -> Option<(u64, u64)> {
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
            {
                return None;
            }
        }
        let saved = read_full(self.uc);
        let sp = saved.arm64_sp as u32;
        let stack_slots = args.len().saturating_sub(8) as u32;
        let stack_bytes = (stack_slots * 8 + 15) & !15;
        let frame = sp.wrapping_sub(0x80 + stack_bytes) & !0xF;
        if stack_slots > 0 {
            let mut bytes = vec![0u8; stack_slots as usize * 8];
            for (index, arg) in args.iter().skip(8).enumerate() {
                bytes[index * 8..index * 8 + 8].copy_from_slice(&arg.to_le_bytes());
            }
            self.uc.mem_write(frame as u64, &bytes).ok()?;
        }
        // The caller's frame record under the level's boundary: an
        // exception walk out of the callback goes on at the caller's
        // return address from there (#560). (The callback starts with the
        // caller's other registers, X19-X29 among them, as they are.)
        let record = super::levels::arm64_level_record(u64::from(sp));
        self.uc.mem_write(record, &super::levels::arm64_level_record_bytes(&saved)).ok()?;
        self.uc.reg_write(Reg::SP, frame as u64).ok()?;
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
        let x0 = self.uc.reg_read(Reg::X0).unwrap_or(0);
        let d0 = self.uc.reg_read_long(Reg::Q0).ok().and_then(|b| b.get(..8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])))).unwrap_or(0);
        // The program jumped out of this callback (CoreCLR resuming after a
        // catch with its own context restore, #437) and then returned from
        // an outer one: that one returns, with these registers.
        let left = (result.is_ok() && run.borrow().resume.is_none()).then(|| read_full(self.uc)).filter(|now| now.arm64_sp > sp as u64);
        let teb = current_tib(&run.borrow());
        let _ = write_full(self.uc, &saved, teb);
        if let Some(mut full) = left {
            full.arm64_pc = SENTINEL_BASE as u64;
            let mut state = run.borrow_mut();
            state.resume = Some(memory::Resume { eip: SENTINEL_BASE, esp: full.arm64_sp as u32, ebp: full.arm64_x[29] as u32, regs: None });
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
    fn keep_up(&mut self) {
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
        run.borrow_mut().shared_buffers.insert(va, (size, alias));
        true
    }

    fn unmap_shared(&mut self, va: u64) -> bool {
        let Some(run) = self.run else { return false };
        let Some((size, alias)) = run.borrow_mut().shared_buffers.remove(&va) else { return false };
        unmap_in(self.uc, run, va, size);
        if let Some(low) = alias {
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
        let stack_size = align_up(stack_size.clamp(0x1_0000, 0x100_0000), PAGE_SIZE);
        let stack = self.map_region(0x1000_0000, stack_size)?;
        let teb = self.map_region(0x1000_0000, TEB64_SIZE)?;
        let top = stack + stack_size;
        let process = run.borrow().process.clone();
        let subsystem = run.borrow().subsystem.clone();
        let id = process.new_thread_id(subsystem.as_ref());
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

    fn callback_levels(&self) -> Vec<u32> {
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
    state.borrow_mut().error = Some(message);
    let _ = uc.emu_stop();
}

struct SendBox<T>(T);
unsafe impl<T> Send for SendBox<T> {}

impl<T> SendBox<T> {
    fn into_inner(self) -> T {
        self.0
    }
}

fn spawn_worker(run: &Rc<RefCell<RunState<'_>>>, id: u32, entry: u32, param: u32, sp: u32, teb: u32) -> bool {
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
        run_worker(worker_process, recipe, [id, entry, param, sp, teb, dispatcher, thread_return]);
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

fn run_worker(process: Arc<ProcessShared>, recipe: Rc<Recipe>, [id, entry, param, sp, teb, dispatcher, thread_return]: [u32; 7]) {
    let made = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN)
        .map_err(|error| RunError::Unicorn("creating an ARM64 worker CPU", error))
        .and_then(|mut uc| {
            uc.reg_write(Reg::CPACR_EL1, CPACR_FPEN_ALL)
                .map_err(|error| RunError::Unicorn("enabling ARM64 FP/NEON", error))?;
            let slot = process
                .space
                .install_dep(&mut uc)
                .map_err(|error| RunError::Unicorn("keeping data from running", error))?;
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
            s.dispatcher = dispatcher;
            s.thread_return = thread_return;
            s.running = vec![id];
            s.recipe = Some(recipe.clone());
        }
        install_hooks(&mut uc, &state, &recipe.iat, recipe.syscalls.clone(), recipe.thunk_end)?;
        for (register, value) in [
            (Reg::X18, teb as u64),
            (Reg::SP, sp as u64),
            (Reg::X0, param as u64),
            (Reg::X29, 0),
            (Reg::X30, thread_return as u64),
        ] {
            uc.reg_write(register, value)
                .map_err(|error| RunError::Unicorn("initialising an ARM64 thread", error))?;
        }
        let handle = uc.get_handle() as usize;
        process.engines.lock().unwrap_or_else(|p| p.into_inner()).push(handle);
        // Created suspended: its registers at its start kept for
        // GetThreadContext and SetThreadContext (#642).
        let suspended = recipe.syscalls.thread_suspended(id);
        if suspended {
            let mut full = read_full(&uc);
            full.arm64_pc = entry.into();
            super::suspend::park(id, full, false);
        }
        while recipe.syscalls.thread_suspended(id) && !process.ending.load(Ordering::SeqCst) && super::terminate::code_of(id).is_none() {
            memory::idle_wait(std::time::Duration::from_millis(5));
        }
        let mut begin: u64 = entry.into();
        if let Some(full) = suspended.then(|| super::suspend::unpark(id)).flatten() {
            let teb = process.tib_of(id).unwrap_or(0);
            let _ = write_full(&mut uc, &full, teb);
            begin = full.arm64_pc;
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
            eprintln!("[thread] {id} failed: {error}");
        }
        if let Some(code) = exit_code.or(failed.map(|_| 0xC000_0005)) {
            process.exit_request.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert(code);
            process.ending.store(true, Ordering::SeqCst);
            process.space.interrupt();
        }
        {
            let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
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

fn dispatch_thunk<'a>(
    uc: &mut Unicorn<'_, ()>,
    thunk_state: &Rc<RefCell<RunState<'a>>>,
    thunk_iat: &super::iat::Iat,
    thunk_calls: &Rc<dyn SystemCalls>,
    thunk_va: u32,
    last_pump: &mut std::time::Instant,
    trace_api: bool,
    trace_filter: &Option<Vec<String>>,
    trace_results: bool,
) {
    let Some(entry) = thunk_iat.entry_for_thunk(thunk_va) else {
        abort(thunk_state, uc, format!("unknown ARM64 IAT thunk {thunk_va:#010x}"));
        return;
    };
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
    // TerminateThread on this thread (#582): it ends here, before the call.
    if end_terminated(uc, thunk_state) {
        return;
    }
    if last_pump.elapsed() >= std::time::Duration::from_millis(30) {
        *last_pump = std::time::Instant::now();
        let pump = thunk_state.borrow_mut().pump.take();
        if let Some(mut pump) = pump {
            pump(false);
            thunk_state.borrow_mut().pump = Some(pump);
        }
    }
    let sp = match uc.reg_read(Reg::SP) {
        Ok(value) => value,
        Err(error) => {
            abort(thunk_state, uc, format!("could not read SP: {error:?}"));
            return;
        }
    };
    let return_address = match uc.reg_read(Reg::X30) {
        Ok(value) => value,
        Err(error) => {
            abort(thunk_state, uc, format!("could not read X30 (LR): {error:?}"));
            return;
        }
    };

    // A thread that has left a callback without returning from it (#459):
    // the levels it left end first, and the call is made again where the
    // thread is.
    if leave_left_levels(uc, thunk_state, u64::from(thunk_va), sp) {
        return;
    }
    let kernel_entry = entry.dll == KERNEL_DLL;
    if kernel_entry && entry.name.as_str() == Some(THREAD_RETURN) {
        let code = uc.reg_read(Reg::X0).unwrap_or(0) as u32;
        let mut state = thunk_state.borrow_mut();
        if state.running.len() > 1 || state.worker {
            state.thread_signal = Some(ThreadSignal::Exit(code));
            drop(state);
            let _ = uc.reg_write(Reg::PC, THREAD_STOP as u64);
        } else {
            // The first thread: the process goes on while it has others
            // (#594).
            drop(state);
            let code = first_thread_ends(uc, thunk_state, code);
            end_process(thunk_state, code);
            let _ = uc.emu_stop();
        }
        return;
    }

    let arg_count = if kernel_entry {
        Some(2)
    } else {
        thunk_calls.arg_count64(&entry.dll, &entry.name)
    };
    let Some(arg_count) = arg_count else {
        let stubbed = {
            let mut memory = Arm64GuestMemory { uc, run: Some(thunk_state) };
            thunk_calls.missing(&mut memory, &entry.dll, &entry.name)
        };
        if let Some(value) = stubbed {
            let _ = uc.reg_write(Reg::X0, value);
            let _ = uc.reg_write(Reg::PC, return_address);
            return;
        }
        abort(
            thunk_state,
            uc,
            format!("unimplemented import {}", thunk_calls.describe(&entry.dll, &entry.name)),
        );
        return;
    };

    let mut wide_args: Vec<u64> = Vec::with_capacity(arg_count);
    for index in 0..arg_count {
        let value = if index < 8 {
            match uc.reg_read(X_REGS[index]) {
                Ok(v) => v,
                Err(error) => {
                    abort(thunk_state, uc, format!("could not read X{index}: {error:?}"));
                    return;
                }
            }
        } else {
            let arg_va = sp.wrapping_add(((index - 8) * 8) as u64);
            let mut bytes = [0u8; 8];
            uc.mem_read(arg_va, &mut bytes)
                .map(|()| u64::from_le_bytes(bytes))
                .unwrap_or(0)
        };
        wide_args.push(value);
    }

    let traced = trace_api
        && trace_filter.as_ref().is_none_or(|names| {
            let described = thunk_calls.describe(&entry.dll, &entry.name);
            let name = described.rsplit('!').next().unwrap_or("");
            names.iter().any(|n| name == n)
        });
    if traced {
        let thread = {
            let s = thunk_state.borrow();
            s.running.last().copied().unwrap_or_else(|| s.process.first_thread())
        };
        eprintln!(
            "api {} sp={sp:#010x} lr={return_address:#010x} args={wide_args:08x?} t={thread}",
            thunk_calls.describe(&entry.dll, &entry.name),
        );
    }

    // A block this call cannot have ends only a nested process (#366).
    let lock = thunk_state.borrow().process.lock.clone();
    let _serving = super::contain::host::serving(thunk_calls.process_id(), &lock, &entry.dll, &entry.name);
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
        let mut memory = Arm64GuestMemory { uc, run: Some(thunk_state) };
        let call_args = super::syscall::Args::new(wide_args, true);
        if kernel_entry {
            let name = super::pe::ImportName::ByName("OTW_DispatchException64".into());
            thunk_calls.call(&mut memory, "KERNEL32.dll", &name, &call_args, return_address as u32)
        } else {
            thunk_calls.call(&mut memory, &entry.dll, &entry.name, &call_args, return_address as u32)
        }
    };

    {
        let state = thunk_state.borrow();
        if state.exit_code.is_some() || state.error.is_some() {
            drop(state);
            let _ = uc.emu_stop();
            return;
        }
    }
    // TerminateThread on this thread while it was in the call (a wait it
    // was in ended for it, #582): it ends as the call returns.
    let signalled = thunk_state.borrow().thread_signal.is_some();
    if !signalled && end_terminated(uc, thunk_state) {
        return;
    }
    {
        let state = thunk_state.borrow();
        if let Some(signal) = state.thread_signal {
            drop(state);
            if matches!(signal, ThreadSignal::Suspend) {
                thunk_state.borrow_mut().yield_pc = thunk_va;
            }
            let _ = uc.reg_write(Reg::PC, THREAD_STOP as u64);
            return;
        }
    }
    {
        let mut state = thunk_state.borrow_mut();
        if state.yielding {
            state.yielding = false;
            state.yielded = true;
            state.yield_pc = thunk_va;
            drop(state);
            let _ = uc.reg_write(Reg::PC, YIELD_ADDRESS as u64);
            return;
        }
    }
    {
        let mut state = thunk_state.borrow_mut();
        if let Some(resume) = state.resume {
            if resume_belongs_here(&state, &resume) {
                state.resume = None;
                state.api_calls += 1;
                drop(state);
                if let Err(error) = apply_resume_full(uc, thunk_state, &resume) {
                    abort(thunk_state, uc, format!("could not resume after exception: {error:?}"));
                }
            } else {
                drop(state);
                let _ = uc.reg_write(Reg::PC, SENTINEL_BASE as u64);
            }
            return;
        }
    }

    let Some(outcome) = outcome else {
        abort(
            thunk_state,
            uc,
            format!("API dispatch failed for {}!{}", entry.dll, entry.name.display()),
        );
        return;
    };
    if trace_results && (traced || !trace_api) {
        eprintln!(
            "ret {} = {:#x}",
            thunk_calls.describe(&entry.dll, &entry.name),
            outcome.wide.unwrap_or(outcome.value as u64),
        );
    }

    if let Some(exit_code) = outcome.exit_code {
        let _ = uc.reg_write(Reg::X0, outcome.value as u64);
        thunk_state.borrow_mut().api_calls += 1;
        end_process(thunk_state, exit_code);
        let _ = uc.emu_stop();
        return;
    }

    let value = outcome.wide.unwrap_or_else(|| super::syscall::widen(outcome.value));
    if let Err(error) = uc.reg_write(Reg::X0, value).and_then(|()| uc.reg_write(Reg::PC, return_address)) {
        abort(thunk_state, uc, format!("could not restore ARM64 registers: {error:?}"));
        return;
    }
    thunk_state.borrow_mut().api_calls += 1;
    // SuspendThread on this thread while it was in the call (#642): it
    // stops as the call returns to its code.
    if hold_if_suspended(uc, thunk_state) {
        end_terminated(uc, thunk_state);
    }
}

fn install_hooks<'a>(
    uc: &mut Unicorn<'a, ()>,
    state: &Rc<RefCell<RunState<'a>>>,
    iat: &super::iat::Iat,
    syscalls: Rc<dyn SystemCalls>,
    thunk_end: u32,
) -> Result<(Rc<RefCell<VecDeque<String>>>, bool), RunError> {
    let trace_filter: Option<Vec<String>> = std::env::var("OTW_TRACE_API")
        .ok()
        .filter(|v| v != "1")
        .map(|v| v.split(',').map(|n| n.trim().to_string()).collect());
    let trace_api = std::env::var_os("OTW_TRACE_API").is_some();
    let trace_results = std::env::var_os("OTW_TRACE_RESULTS").is_some();
    let trace_code = std::env::var_os("OTW_TRACE_CODE").is_some();
    let code_trace = Rc::new(RefCell::new(VecDeque::<String>::new()));

    if trace_code {
        let trace = code_trace.clone();
        uc.add_code_hook(0, u32::MAX as u64, move |uc, address, size| {
            let x0 = uc.reg_read(Reg::X0).unwrap_or(0);
            let x1 = uc.reg_read(Reg::X1).unwrap_or(0);
            let lr = uc.reg_read(Reg::X30).unwrap_or(0);
            let sp = uc.reg_read(Reg::SP).unwrap_or(0);
            let bytes = uc
                .mem_read_as_vec(address, size as usize)
                .ok()
                .map(|b| b.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            let mut trace = trace.borrow_mut();
            if trace.len() >= 4096 {
                trace.pop_front();
            }
            trace.push_back(format!(
                "pc={address:#010x} bytes={bytes:<12} x0={x0:#x} x1={x1:#x} lr={lr:#x} sp={sp:#x}"
            ));
        })
        .map_err(|error| RunError::Unicorn("installing ARM64 instruction trace hook", error))?;
    }

    let invalid_state = state.clone();
    let invalid_lock = state.borrow().process.lock.clone();
    let invalid_trace = code_trace.clone();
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
            let space = invalid_state.borrow().process.space.clone();
            if matches!(access, MemType::READ_UNMAPPED | MemType::WRITE_UNMAPPED | MemType::FETCH_UNMAPPED)
                && space.contains(address)
            {
                return true;
            }
            if trace_code {
                eprintln!("last instructions before invalid memory access {access:?} at {address:#010x}, size {size}:");
                for line in invalid_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            let kind = match access {
                MemType::WRITE_UNMAPPED | MemType::WRITE_PROT => 1,
                MemType::FETCH_UNMAPPED | MemType::FETCH_PROT => 8,
                _ => 0,
            };
            let pc = uc.reg_read(Reg::PC).unwrap_or(0);
            invalid_state.borrow_mut().fault = Some(Fault {
                code: crate::eh::STATUS_ACCESS_VIOLATION,
                pc,
                params: [kind, address],
                param_count: 2,
            });
            false
        },
    )
    .map_err(|error| RunError::Unicorn("installing ARM64 memory-fault hook", error))?;

    let intr_state = state.clone();
    let intr_lock = state.borrow().process.lock.clone();
    let intr_iat = iat.clone();
    let intr_calls = syscalls;
    let mut last_pump = std::time::Instant::now();
    uc.add_intr_hook(move |uc, intno| {
        let _entry = HookEntry::new(uc, &intr_state, &intr_lock);
        let pc = uc.reg_read(Reg::PC).unwrap_or(0);
        match intno {
            // EXCP_SWI: AArch64 `svc #imm16` (Unicorn sets PC = svc_addr + 4).
            2 => {
                let svc_addr = pc.wrapping_sub(4);
                let insn = read_guest_u32(uc, svc_addr as u32).unwrap_or(0);
                if svc_addr == SENTINEL_BASE as u64
                    || svc_addr == YIELD_ADDRESS as u64
                    || svc_addr == THREAD_STOP as u64
                {
                    let _ = uc.emu_stop();
                    return;
                }
                if (insn & 0xFFE0_001F) == INSN_SVC_0 {
                    let imm16 = (insn >> 5) & 0xFFFF;
                    if imm16 == 1 {
                        let _ = uc.reg_write(Reg::X0, 0xC000_001C);
                        return;
                    }
                    if imm16 == 0 && (THUNK_BASE as u64..thunk_end as u64).contains(&svc_addr) {
                        dispatch_thunk(
                            uc,
                            &intr_state,
                            &intr_iat,
                            &intr_calls,
                            svc_addr as u32,
                            &mut last_pump,
                            trace_api,
                            &trace_filter,
                            trace_results,
                        );
                        return;
                    }
                    let service = if imm16 == 0 {
                        uc.reg_read(Reg::X8).unwrap_or(u64::MAX) as u32
                    } else {
                        imm16
                    };
                    match intr_calls.service_thunk(service) {
                        Some(thunk) => {
                            let _ = uc.reg_write(Reg::PC, thunk);
                        }
                        None => {
                            let _ = uc.reg_write(Reg::X0, 0xC000_001C);
                        }
                    }
                    return;
                }
            }
            // EXCP_BKPT: AArch64 `brk #imm16` (Unicorn keeps PC = brk_addr).
            7 => {
                let insn = read_guest_u32(uc, pc as u32).unwrap_or(0);
                let imm16 = (insn >> 5) & 0xFFFF;
                if (insn & 0xFFE0_001F) == 0xD420_0000 && imm16 == crate::eh::FAST_FAIL_BRK_ARM64 {
                    // `__fastfail` (#436): ends the process at once, no handler asked.
                    let code = uc.reg_read(Reg::X0).unwrap_or(0);
                    eprintln!("[process] {}", crate::eh::fast_fail_message(code, pc));
                    intr_state.borrow_mut().exit_code.get_or_insert(STATUS_STACK_BUFFER_OVERRUN);
                    let _ = uc.emu_stop();
                    return;
                }
                intr_state.borrow_mut().fault = Some(Fault {
                    code: 0x8000_0003,
                    pc,
                    params: [0, 0],
                    param_count: 0,
                });
                if deliver_fault(uc, &intr_state) {
                    return;
                }
            }
            // EXCP_UDEF: undefined / illegal instruction.
            1 => {
                intr_state.borrow_mut().fault = Some(Fault {
                    code: STATUS_ILLEGAL_INSTRUCTION,
                    pc,
                    params: [0, 0],
                    param_count: 0,
                });
                if deliver_fault(uc, &intr_state) {
                    return;
                }
            }
            _ => {}
        }
        if intr_state.borrow().error.is_none() {
            abort(&intr_state, uc, format!("unhandled ARM64 CPU interrupt {intno} at {pc:#010x}"));
        } else {
            let _ = uc.emu_stop();
        }
    })
    .map_err(|error| RunError::Unicorn("installing ARM64 interrupt hook", error))?;

    Ok((code_trace, trace_code))
}

pub struct Process<'a> {
    uc: Unicorn<'a, ()>,
    state: Rc<RefCell<RunState<'a>>>,
    code_trace: Rc<RefCell<VecDeque<String>>>,
    trace_code: bool,
    entry: u32,
    started: bool,
}

impl Drop for Process<'_> {
    fn drop(&mut self) {
        let process = self.state.borrow().process.clone();
        // Threads still parked on host stacks of their own (a process
        // dropped while it runs) leave them first (#489).
        {
            let _hold = super::lock::Hold::new(&process.lock);
            drain_strands(&mut self.uc, &self.state);
        }
        let subsystem = self.state.borrow().subsystem.clone();
        if let Some(subsystem) = subsystem {
            // With the lock: the other threads still run (#936).
            super::syscall::tell_ended(&process.lock, &*subsystem);
        }
        process.end();
        let _hold = super::lock::Hold::new(&process.lock);
        if let Some(cursor) = self.state.borrow().cursor {
            process.space.detach(cursor);
        }
    }
}

impl<'a> Process<'a> {
    pub fn new(
        image: &Image,
        syscalls: Rc<dyn SystemCalls>,
        pump: Option<Box<dyn FnMut(bool) + 'a>>,
        can_yield: bool,
    ) -> Result<Self, RunError> {
        let process = build(image, syscalls, pump)?;
        process.state.borrow_mut().can_yield = can_yield;
        Ok(process)
    }

    pub fn resume(&mut self) -> Result<Option<RunResult>, RunError> {
        let lock = self.state.borrow().process.lock.clone();
        let _hold = super::lock::Hold::new(&lock);
        if !self.started {
            if let Some(exit_code) = self.state.borrow().exit_code {
                return Ok(Some(RunResult { exit_code, api_calls: 0 }));
            }
        }
        let begin = if self.started {
            let pc = self.uc.reg_read(Reg::PC).unwrap_or(0);
            if pc == u64::from(YIELD_ADDRESS) {
                u64::from(self.state.borrow().yield_pc)
            } else {
                pc
            }
        } else {
            self.started = true;
            u64::from(self.entry)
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
        loop {
            let resume = {
                let mut run = state.borrow_mut();
                if run.error.is_some() || run.exit_code.is_some() || run.yielded {
                    None
                } else {
                    run.resume.take()
                }
            };
            let Some(resume) = resume else { break };
            if let Err(error) = apply_resume_full(uc, &state, &resume) {
                return Err(RunError::Unicorn("resuming after an ARM64 exception", error));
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
                eprintln!("last instructions before ARM64 guest emulation error:");
                for line in self.code_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            return Err(RunError::Unicorn("emulating ARM64 guest code", error));
        }

        let exit_code = if let Some(exit_code) = state.exit_code {
            exit_code
        } else {
            let pc = uc.reg_read(Reg::PC).unwrap_or(0);
            eprintln!("ARM64 guest stopped without calling ExitProcess (pc={pc:#010x})");
            return Err(RunError::NoExit);
        };
        Ok(Some(RunResult {
            exit_code,
            api_calls: state.api_calls,
        }))
    }
}

pub fn run_arm64<'a>(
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

fn build<'a>(
    process: &Image,
    syscalls: Rc<dyn SystemCalls>,
    pump: Option<Box<dyn FnMut(bool) + 'a>>,
) -> Result<Process<'a>, RunError> {
    let image = process.main();
    let iat = &process.iat;

    let parallel = parallel_threads();
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN)
        .map_err(|error| RunError::Unicorn("creating the ARM64 CPU", error))?;
    uc.reg_write(Reg::CPACR_EL1, CPACR_FPEN_ALL)
        .map_err(|error| RunError::Unicorn("enabling ARM64 FP/NEON", error))?;
    // Threads that take turns on this CPU do so after a time slice too,
    // not only where they make calls (#1107).
    start_slice(&uc, if parallel { 0 } else { insn_slice() });

    let process_shared = ProcessShared::new(parallel);
    let _hold = super::lock::Hold::new(&process_shared.lock);
    let state = Rc::new(RefCell::new(RunState::new(process_shared.clone())));

    let dep = std::env::var("OTW_DEP").unwrap_or_default();
    if super::pe::dep_for(&dep, true, image.dll_characteristics()) {
        process_shared.space.keep_data_from_running();
    }
    state.borrow_mut().denied_fetch = process_shared
        .space
        .install_dep(&mut uc)
        .map_err(|error| RunError::Unicorn("keeping data from running", error))?;
    state.borrow_mut().subsystem = Some(syscalls.clone());
    let first_thread = syscalls.first_thread_id();
    process_shared.first_thread.store(first_thread, Ordering::SeqCst);
    super::space::register_process(syscalls.process_id(), &process_shared.space);
    {
        let cursor = process_shared.space.attach(&mut uc);
        process_shared.space.register(cursor, uc.get_handle() as usize, state.borrow().flags.clone());
        state.borrow_mut().cursor = Some(cursor);
        process_shared.space.set_pool(&mut uc, POOL_START, POOL_END);
    }

    for module in &process.modules {
        let image_start = align_down(module.image.image_base, PAGE_SIZE);
        let image_end = align_up(module.image.image_base.wrapping_add(module.memory.len() as u32), PAGE_SIZE);
        map_in(&mut uc, &state, image_start as u64, (image_end - image_start) as u64)
            .map_err(|error| RunError::Unicorn("mapping ARM64 guest image", error))?;
        uc.mem_write(module.image.image_base as u64, &module.memory)
            .map_err(|error| RunError::Unicorn("writing ARM64 guest image", error))?;
    }

    map_in(&mut uc, &state, SENTINEL_BASE as u64, PAGE_SIZE as u64)
        .map_err(|error| RunError::Unicorn("mapping ARM64 sentinel page", error))?;
    for sentinel in [SENTINEL_BASE, YIELD_ADDRESS, THREAD_STOP] {
        uc.mem_write(sentinel as u64, &INSN_SVC_1.to_le_bytes())
            .map_err(|error| RunError::Unicorn("writing ARM64 sentinel", error))?;
    }

    map_in(&mut uc, &state, ARM64_STACK_LOW as u64, (STACK_BASE + STACK_SIZE - ARM64_STACK_LOW) as u64)
        .map_err(|error| RunError::Unicorn("mapping ARM64 guest stack", error))?;
    process_shared
        .data
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push((ARM64_STACK_LOW as u64, (STACK_BASE + STACK_SIZE) as u64));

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
                .map_err(|error| RunError::Unicorn("mapping ARM64 guest heap", error))?;
        }
        cursor = cursor.max(end);
    }
    map_in(&mut uc, &state, memory::HEAP64_EXTRA_BASE as u64, memory::HEAP64_EXTRA_SIZE as u64)
        .map_err(|error| RunError::Unicorn("mapping ARM64 64-bit heap", error))?;

    for (base, size, headers) in memory::system_images64_for(IMAGE_FILE_MACHINE_ARM64) {
        map_in(&mut uc, &state, base as u64, size as u64)
            .and_then(|()| uc.mem_write(base as u64, &headers))
            .map_err(|error| RunError::Unicorn("mapping ARM64 NTDLL and KERNEL32 headers", error))?;
    }

    {
        let (major, minor, build) = syscalls.windows_version();
        map_in(&mut uc, &state, memory::SHARED_USER_DATA as u64, PAGE_SIZE as u64)
            .and_then(|()| uc.mem_write(memory::SHARED_USER_DATA as u64, &memory::shared_user_data_for(crate::pe::IMAGE_FILE_MACHINE_ARM64, major, minor, build)))
            .map_err(|error| RunError::Unicorn("mapping ARM64 KUSER_SHARED_DATA", error))?;
    }

    map_in(&mut uc, &state, TIB_BASE as u64, TEB64_SIZE as u64)
        .map_err(|error| RunError::Unicorn("mapping ARM64 TEB", error))?;
    init_teb64(&mut uc, TIB_BASE, STACK_TOP, ARM64_STACK_LOW, syscalls.process_id(), first_thread)?;

    let thunk_end = align_up(THUNK_BASE.wrapping_add((iat.thunk_count() as u32 + 1) * 4), PAGE_SIZE);
    let thunk_size = thunk_end - THUNK_BASE;
    map_in(&mut uc, &state, THUNK_BASE as u64, thunk_size as u64)
        .map_err(|error| RunError::Unicorn("mapping ARM64 IAT thunks", error))?;
    let mut thunk_bytes = Vec::with_capacity(thunk_size as usize);
    for _ in 0..(thunk_size / 4) {
        thunk_bytes.extend_from_slice(&INSN_SVC_0.to_le_bytes());
    }
    uc.mem_write(THUNK_BASE as u64, &thunk_bytes)
        .map_err(|error| RunError::Unicorn("writing ARM64 IAT thunks", error))?;
    {
        let mut ranges = process_shared.code.lock().unwrap_or_else(|p| p.into_inner());
        ranges.push((THUNK_BASE as u64, thunk_end as u64));
        ranges.push((SENTINEL_BASE as u64, (SENTINEL_BASE + PAGE_SIZE) as u64));
        ranges.push((
            memory::NTDLL_HANDLE as u64,
            (memory::KERNEL32_HANDLE64 + memory::KERNEL32_SIZE64) as u64,
        ));
        if process_shared.space.keeps_data_from_running() {
            if let Some(mut cur) = state.borrow().cursor {
                for &(start, end) in ranges.iter() {
                    process_shared.space.allow_execute(&mut uc, &mut cur, start, end);
                }
            }
        }
    }

    let thread_return = process.entry_point(KERNEL_DLL, THREAD_RETURN).unwrap_or(0);
    let initial_sp = STACK_TOP & !0xF;
    uc.reg_write(Reg::SP, initial_sp as u64)
        .map_err(|error| RunError::Unicorn("initialising ARM64 SP", error))?;
    uc.reg_write(Reg::X29, 0)
        .map_err(|error| RunError::Unicorn("initialising ARM64 FP", error))?;
    uc.reg_write(Reg::X30, thread_return as u64)
        .map_err(|error| RunError::Unicorn("initialising ARM64 LR", error))?;

    {
        let mut initial_state = state.borrow_mut();
        initial_state.pump = pump;
        initial_state.dispatcher = process.entry_point(KERNEL_DLL, EXCEPTION_DISPATCHER).unwrap_or(0);
        initial_state.thread_return = thread_return;
        initial_state.running = vec![first_thread];
    }

    let templates = tls_templates(process, &mut uc);
    *process_shared.tls_templates.lock().unwrap_or_else(|p| p.into_inner()) = templates.clone();
    install_tls(&mut uc, &state, &templates, TIB_BASE)
        .map_err(|error| RunError::Unicorn("setting up ARM64 thread-local storage", error))?;
    process_shared.tibs().push((first_thread, TIB_BASE));

    let (code_trace, trace_code) = install_hooks(&mut uc, &state, iat, syscalls.clone(), thunk_end)?;
    state.borrow_mut().recipe = Some(Rc::new(Recipe {
        iat: iat.clone(),
        syscalls: syscalls.clone(),
        thunk_end,
    }));

    {
        let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
        if let Some(code) = syscalls.starting(&mut memory) {
            state.borrow_mut().exit_code = Some(code);
        }
    }

    for module in crate::loader::init_order(&process.modules)
        .into_iter()
        .map(|index| &process.modules[index])
    {
        if module.image.entry_rva == 0 || state.borrow().exit_code.is_some() {
            continue;
        }
        const SYSTEM_DLLS: &[&str] = &[
            "kernel32.dll",
            "user32.dll",
            "gdi32.dll",
            "advapi32.dll",
            "comctl32.dll",
            "shell32.dll",
            "comdlg32.dll",
        ];
        if SYSTEM_DLLS.iter().any(|name| module.name.eq_ignore_ascii_case(name)) {
            continue;
        }
        let frame = (STACK_TOP - 0x40) & !0xF;
        uc.reg_write(Reg::SP, frame as u64)
            .and_then(|()| uc.reg_write(Reg::X0, module.image.image_base as u64))
            .and_then(|()| uc.reg_write(Reg::X1, 1))
            .and_then(|()| uc.reg_write(Reg::X2, 0))
            .and_then(|()| uc.reg_write(Reg::X29, 0))
            .and_then(|()| uc.reg_write(Reg::X30, SENTINEL_BASE as u64))
            .and_then(|()| uc.reg_write(Reg::X18, TIB_BASE as u64))
            .map_err(|error| RunError::Unicorn("building ARM64 DllMain frame", error))?;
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
            return Err(RunError::Unicorn("running ARM64 DllMain", error));
        }
        if let Some(error) = &state.borrow().error {
            return Err(RunError::Guest(error.clone()));
        }
    }

    let _ = uc.reg_write(Reg::SP, initial_sp as u64);
    let _ = uc.reg_write(Reg::X29, 0);
    let _ = uc.reg_write(Reg::X30, thread_return as u64);
    let _ = uc.reg_write(Reg::X18, TIB_BASE as u64);
    // As on Windows, the first thread starts in
    // kernel32!BaseThreadInitThunk(TRUE, entry point, PEB) (#140): its
    // ARM64 code calls the entry point and ends the thread with what it
    // returns.
    let mut entry = image.entry_va();
    let thunk = {
        let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
        syscalls.thread_start(&mut memory)
    };
    if let Some(thunk) = thunk {
        // The PEB, from the TEB (X18 + 0x60).
        let peb = uc.mem_read_as_vec(TIB_BASE as u64 + 0x60, 8).ok().map(|b| u64::from_le_bytes(b[..8].try_into().unwrap_or_default()));
        let first = super::syscall::first_thread_arm64(initial_sp as u64, entry as u64, peb.unwrap_or(0));
        let [x0, x1, x2] = first.registers;
        for (register, value) in [(Reg::SP, first.sp), (Reg::X0, x0), (Reg::X1, x1), (Reg::X2, x2)] {
            uc.reg_write(register, value).map_err(|error| RunError::Unicorn("initialising the first ARM64 thread", error))?;
        }
        entry = thunk as u32;
    }
    uc.reg_write(Reg::PC, entry as u64)
        .map_err(|error| RunError::Unicorn("setting ARM64 entry PC", error))?;

    Ok(Process {
        uc,
        state,
        code_trace,
        trace_code,
        entry,
        started: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #610: AAPCS64 for a call OTW makes with `double` and `float`
    /// arguments: the floats in V0, V1 in their order, the integers in X0,
    /// X1 in theirs, the `double` result back from V0.
    #[test]
    fn a_call_passes_floats_in_vector_registers_apart_from_integers() {
        const CODE: u64 = 0x0040_0000;
        const STACK: u64 = 0x0050_0000;
        let process = ProcessShared::new(false);
        let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
        uc.reg_write(Reg::CPACR_EL1, CPACR_FPEN_ALL).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        let cursor = process.space.attach(&mut uc);
        state.borrow_mut().cursor = Some(cursor);
        let flags = state.borrow().flags.clone();
        process.space.register(cursor, uc.get_handle() as usize, flags);
        map_in(&mut uc, &state, CODE, 0x1000).unwrap();
        map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
        // double f(void *this, double by, long n, float plus): by * n +
        // plus, X0 = this. scvtf d2, x1; fmul d0, d0, d2; fcvt d1, s1;
        // fadd d0, d0, d1; ret
        let code: Vec<u8> = [0x9E62_0022u32, 0x1E62_0800, 0x1E22_C021, 0x1E61_2800, 0xD65F_03C0].iter().flat_map(|w| w.to_le_bytes()).collect();
        uc.mem_write(CODE, &code).unwrap();
        uc.reg_write(Reg::SP, STACK + 0x8000).unwrap();
        uc.reg_write(Reg::X19, 0x5555).unwrap();
        let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
        let args = [0x1234, 2.5f64.to_bits(), 3, u64::from(0.5f32.to_bits())];
        assert_eq!(memory.call_guest_float(CODE, &args, &[false, true, false, true]), Some((0x1234, 8.0f64.to_bits())));
        assert_eq!((uc.reg_read(Reg::SP).unwrap(), uc.reg_read(Reg::X19).unwrap()), (STACK + 0x8000, 0x5555));
        process.space.detach(cursor);
    }

    /// #331: with CPUs in parallel (`OTW_PARALLEL_THREADS`), a 64-bit
    /// exclusive pair (`ldaxr`/`stlxr`, every Rust atomic on a usize) is a
    /// host 64-bit compare-and-swap. Unicorn's MSVC build (Windows hosts)
    /// left CONFIG_ATOMIC64 undefined, so the store asked QEMU for an
    /// exclusive step (EXCP_ATOMIC) that Unicorn never takes: the CPU loop
    /// ran the same store again for ever. Here the engine's timeout turns
    /// that hang into a failure.
    #[test]
    fn a_64_bit_exclusive_store_on_parallel_cpus_completes() {
        let parallel = crate::cpu::ParallelCpus::hold();
        let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
        uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        uc.mem_map(0x10000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        // retry: ldaxr x1, [x0]; add x1, x1, #1; stlxr w2, x1, [x0]; cbnz w2, retry
        let code: Vec<u8> = [0xC85FFC01u32, 0x91000421, 0xC802FC01, 0x35FFFFA2]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        uc.mem_write(0x1000, &code).unwrap();
        uc.mem_write(0x10000, &41u64.to_le_bytes()).unwrap();
        uc.reg_write(Reg::X0, 0x10000).unwrap();
        uc.reg_write(Reg::X2, 7).unwrap();
        let end = 0x1000 + code.len() as u64;
        let ran = uc.emu_start(0x1000, end, 5 * SECOND_SCALE, 0);
        drop(parallel);
        ran.unwrap();
        assert_eq!(uc.reg_read(Reg::PC).unwrap(), end, "the exclusive store never completed");
        let mut stored = [0u8; 8];
        uc.mem_read(0x10000, &mut stored).unwrap();
        assert_eq!(u64::from_le_bytes(stored), 42);
        assert_eq!(uc.reg_read(Reg::X2).unwrap(), 0, "stlxr's status: stored");
    }

    /// #297: on an ARM64 Windows host Unicorn registers a vectored
    /// exception handler (it commits the code buffer's pages as they are
    /// first written) through a closure of ARM64 code that
    /// `otw_arm64_seh_closure` writes; the x64 closure upstream wrote there
    /// crashed at the first fault. Run as ARM64 guest code, the closure
    /// keeps x0 (the exception pointers), loads the engine into x1 and
    /// jumps to the handler without touching the link register, so the
    /// handler returns straight to Windows' dispatcher.
    #[test]
    fn the_windows_arm64_code_buffer_handler_closure_tail_calls_the_handler() {
        unsafe extern "C" {
            fn otw_arm64_seh_closure(out: *mut u8, uc: *mut std::ffi::c_void, handler: *mut std::ffi::c_void);
        }
        const ENGINE: u64 = 0x1122_3344_5566_7788;
        const HANDLER: u64 = 0x2000;
        let mut closure = [0u8; 32];
        // SAFETY: 32 writable bytes; the pointers are only stored.
        unsafe {
            otw_arm64_seh_closure(
                closure.as_mut_ptr(),
                ENGINE as usize as *mut std::ffi::c_void,
                HANDLER as usize as *mut std::ffi::c_void,
            )
        };
        assert_eq!(&closure[16..24], &ENGINE.to_le_bytes(), "the engine, as a literal");
        assert_eq!(&closure[24..32], &HANDLER.to_le_bytes(), "the handler, as a literal");

        let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
        uc.mem_map(0x1000, 0x2000, unicorn_engine::Prot::ALL).unwrap();
        uc.mem_write(0x1000, &closure).unwrap();
        uc.reg_write(Reg::X0, 0xE0E0).unwrap();
        uc.reg_write(Reg::X30, 0x3000).unwrap();
        uc.emu_start(0x1000, HANDLER, 5 * SECOND_SCALE, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::PC).unwrap(), HANDLER, "jumped to the handler");
        assert_eq!(uc.reg_read(Reg::X0).unwrap(), 0xE0E0, "first argument kept");
        assert_eq!(uc.reg_read(Reg::X1).unwrap(), ENGINE, "second argument: the engine");
        assert_eq!(uc.reg_read(Reg::X30).unwrap(), 0x3000, "a tail call: the return address is the caller's");
    }

    /// #456, as `cpu::tests` for x86: with a write hook installed, a stop
    /// asked for during a store is seen at the next access, not right
    /// after the store. Leaving there put the PC back to the store, which
    /// ran again: a post-indexed `str w1, [x0], #4` stored twice and its
    /// base moved on once.
    #[test]
    fn with_a_write_hook_a_stop_at_a_store_runs_the_instruction_once() {
        let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
        uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        uc.mem_map(0x10000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        let writes = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = writes.clone();
        uc.add_mem_hook(HookType::MEM_WRITE, 0x10000, 0x10003, move |uc, _, _, _, _| {
            seen.set(seen.get() + 1);
            if seen.get() == 1 {
                uc.emu_stop().unwrap();
            }
            true
        })
        .unwrap();
        // str w1, [x0], #4; ldr w2, [x0]; movz x3, #1
        let code: Vec<u8> = [0xB8004401u32, 0xB9400002, 0xD2800023]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        uc.mem_write(0x1000, &code).unwrap();
        uc.reg_write(Reg::X0, 0x10000).unwrap();
        uc.reg_write(Reg::X1, 7).unwrap();
        let end = 0x1000 + code.len() as u64;
        uc.emu_start(0x1000, end, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::PC).unwrap(), 0x1004, "stopped at the next access, after the store");
        assert_eq!(uc.reg_read(Reg::X0).unwrap(), 0x10004);
        uc.emu_start(0x1004, end, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::PC).unwrap(), end);
        assert_eq!(writes.get(), 1, "the store ran once");
        assert_eq!(uc.reg_read(Reg::X0).unwrap(), 0x10004);
        assert_eq!(uc.reg_read(Reg::X3).unwrap(), 1);
        let mut word = [0u8; 4];
        uc.mem_read(0x10000, &mut word).unwrap();
        assert_eq!(u32::from_le_bytes(word), 7);
    }

    /// #147, as for x86 (`cpu::tests`): with OTW's fault hook over the
    /// whole address space, a loop's stores to a page without code take
    /// Unicorn's fast path after the first.
    #[test]
    fn stores_to_a_page_without_code_take_the_fast_path() {
        unsafe extern "C" {
            fn otw_slow_writes(uc: *mut std::ffi::c_void) -> u64;
        }
        let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
        uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        uc.mem_map(0x10000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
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
        // movz x1, #1, lsl 16; movz x2, #0x86a0; movk x2, #1, lsl 16;
        // again: str x2, [x1]; subs x2, x2, #1; b.ne again
        let code: Vec<u8> = [0xD2A00021u32, 0xD290D402, 0xF2A00022, 0xF9000022, 0xF1000442, 0x54FFFFC1]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        uc.mem_write(0x1000, &code).unwrap();
        uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
        let mut stored = [0u8; 8];
        uc.mem_read(0x10000, &mut stored).unwrap();
        assert_eq!(u64::from_le_bytes(stored), 1);
        // SAFETY: the handle is a live engine.
        let slow = unsafe { otw_slow_writes(uc.get_handle() as *mut std::ffi::c_void) };
        assert!(slow <= 2, "{slow} of 100000 stores took the slow path");
    }

    /// Two blocks that branch to each other, as `cpu::tests::two_blocks`
    /// for x86: block A (0x1000) `add x0, x0, #1; b B`, block B (0x1008)
    /// `add x1, x1, #1`, then `cmp x1, x2; b.ne A` (`n`: Some(N), ending at
    /// `LOOP_END`) or `b A` (None: for ever). Chained, an AArch64 block
    /// jumps to the next without writing the PC: after a stop the CPU loop
    /// has to set it from the block whose start saw the request.
    fn two_blocks(n: Option<u64>) -> Unicorn<'static, ()> {
        let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
        uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        uc.add_mem_hook(
            HookType::MEM_READ_UNMAPPED | HookType::MEM_WRITE_UNMAPPED | HookType::MEM_FETCH_UNMAPPED,
            0,
            u64::MAX,
            |_, _, _, _, _| false,
        )
        .unwrap();
        let mut words = vec![0x91000400u32, 0x14000001, 0x91000421];
        match n {
            Some(n) => {
                words.extend([0xEB02003F, 0x54FFFF81]);
                uc.reg_write(Reg::X2, n).unwrap();
            }
            None => words.push(0x17FFFFFD),
        }
        let code: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        uc.mem_write(0x1000, &code).unwrap();
        uc
    }

    const BLOCK_A: u64 = 0x1000;
    const BLOCK_B: u64 = 0x1008;
    const LOOP_END: u64 = 0x1014;

    fn assert_stopped_at_a_block_start(uc: &Unicorn<'_, ()>) -> u64 {
        let pc = uc.reg_read(Reg::PC).unwrap();
        let (x0, x1) = (uc.reg_read(Reg::X0).unwrap(), uc.reg_read(Reg::X1).unwrap());
        match pc {
            BLOCK_A => assert_eq!(x0, x1, "stopped at A"),
            BLOCK_B => assert_eq!(x0, x1 + 1, "stopped at B"),
            LOOP_END => assert_eq!(x0, x1, "ended"),
            _ => panic!("stopped at {pc:#x}, not at a block's start"),
        }
        pc
    }

    /// #1107, as `cpu::tests` for x86: AArch64 code that never makes a
    /// call is stopped when its time slice runs out, at the start of a
    /// block, at the same instruction every run, and stopped and gone on
    /// with it does the same work.
    #[test]
    fn a_time_slice_stops_code_that_makes_no_calls_at_the_same_place_every_run() {
        unsafe extern "C" {
            fn otw_slice_take(uc: *mut std::ffi::c_void) -> bool;
        }
        // SAFETY: an open engine, out of its run.
        let taken = |uc: &Unicorn<'_, ()>| unsafe { otw_slice_take(uc.get_handle() as *mut std::ffi::c_void) };
        const SLICE: u64 = 150_001;
        let run = || {
            let mut uc = two_blocks(None);
            start_slice(&uc, SLICE as u32);
            let mut stops = Vec::new();
            let mut pc = BLOCK_A;
            for _ in 0..3 {
                uc.emu_start(pc, 0, 60 * SECOND_SCALE, 0).unwrap();
                assert!(taken(&uc), "stopped by its slice");
                assert!(!taken(&uc), "taken once");
                pc = assert_stopped_at_a_block_start(&uc);
                stops.push((pc, uc.reg_read(Reg::X0).unwrap(), uc.reg_read(Reg::X1).unwrap()));
            }
            stops
        };
        let stops = run();
        // Two instructions a block: the block that does not fit in what
        // is left of a slice (one instruction) is not begun.
        let instructions: Vec<u64> = stops.iter().map(|(_, x0, x1)| (x0 + x1) * 2).collect();
        assert_eq!(instructions, [SLICE - 1, 2 * (SLICE - 1), 3 * (SLICE - 1)]);
        assert_eq!(run(), stops, "the same places every run");

        let mut uc = two_blocks(Some(400_000));
        start_slice(&uc, 0xFFFF);
        let (mut pc, mut slices) = (BLOCK_A, 0);
        loop {
            uc.emu_start(pc, LOOP_END, 60 * SECOND_SCALE, 0).unwrap();
            pc = assert_stopped_at_a_block_start(&uc);
            if !taken(&uc) {
                break;
            }
            slices += 1;
        }
        assert_eq!(pc, LOOP_END);
        assert_eq!((uc.reg_read(Reg::X0).unwrap(), uc.reg_read(Reg::X1).unwrap()), (400_000, 400_000));
        // Five instructions a round: 2 million, 65535 a slice.
        assert_eq!(slices, 30);
    }

    /// #163: another host thread's `uc_emu_stop` ends chained blocks at the
    /// start of the next block, the PC there; resumed from it, every
    /// instruction runs exactly once.
    ///
    /// #433, as `cpu::tests` for x86: the loop has no end of its own until
    /// `STOPS` stops have ended runs; only then is its limit set, a little
    /// further on. A loop of a fixed length could end before a stopper
    /// thread starved of CPUs sent its first stop.
    #[test]
    fn another_threads_stops_end_chained_blocks_at_a_block_start() {
        use crate::platform::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        const STOPS: u32 = 3;
        const ROUNDS_AFTER: u64 = 1_000_000;
        const NO_END: u64 = 1 << 32;
        let mut uc = two_blocks(Some(NO_END));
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
        let (mut pc, mut stops, mut limit) = (BLOCK_A, 0, NO_END);
        loop {
            uc.emu_start(pc, LOOP_END, 0, 0).unwrap();
            pc = assert_stopped_at_a_block_start(&uc);
            if pc == LOOP_END {
                break;
            }
            stops += 1;
            if stops == STOPS {
                limit = uc.reg_read(Reg::X1).unwrap() + ROUNDS_AFTER;
                uc.reg_write(Reg::X2, limit).unwrap();
            }
        }
        done.store(true, Ordering::Relaxed);
        stopper.join().unwrap();
        assert!(stops >= STOPS, "{NO_END} rounds ran with {stops} stops: another thread's stops were lost");
        assert_eq!(uc.reg_read(Reg::X0).unwrap(), limit);
        assert_eq!(uc.reg_read(Reg::X1).unwrap(), limit);
    }

    /// #163: a block hook that asks to stop stops before the block's first
    /// instruction; one that moves the PC (as OTW's API thunks return)
    /// skips the block.
    #[test]
    fn block_hooks_stopping_or_moving_the_pc() {
        const N: u64 = 1000;
        let mut uc = two_blocks(Some(N));
        let calls = Rc::new(std::cell::Cell::new(0u64));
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
        assert_eq!(uc.reg_read(Reg::X0).unwrap(), N);
        assert_eq!(calls.get(), 2 * N + stops);

        // 0x1800: movz x3, #1; 0x1900: movz x4, #2
        let mut uc = two_blocks(None);
        uc.mem_write(0x1800, &0xD2800023u32.to_le_bytes()).unwrap();
        uc.mem_write(0x1900, &0xD2800044u32.to_le_bytes()).unwrap();
        // Once: were the PC put back to the block, it would run.
        let moved = std::cell::Cell::new(false);
        uc.add_block_hook(0x1800, 0x1800, move |uc, _, _| {
            if !moved.replace(true) {
                uc.reg_write(Reg::PC, 0x1900).unwrap();
            }
        })
        .unwrap();
        uc.emu_start(0x1800, 0x1904, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::X3).unwrap(), 0);
        assert_eq!(uc.reg_read(Reg::X4).unwrap(), 2);
        assert_eq!(uc.reg_read(Reg::PC).unwrap(), 0x1904);
    }

    /// #163: `uc_emu_start`'s timeout ends a branch to itself and chained
    /// blocks that loop for ever at a block's start; resumed, they go on.
    /// A stop lost between the timeout's thread and the CPU (on an ARM64
    /// host, without the barriers in `cpu_exit` and `cpu_handle_interrupt`
    /// about one run in forty) shows as a run far longer than its timeout:
    /// a rescuer thread stops the engine every 2 s so the test fails
    /// instead of hanging.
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
        // 0x1800: b .
        uc.mem_write(0x1800, &0x14000000u32.to_le_bytes()).unwrap();
        timed(&mut uc, 0x1800, 0x1804);
        assert_eq!(uc.reg_read(Reg::PC).unwrap(), 0x1800);

        let mut pc = BLOCK_A;
        for _ in 0..100 {
            timed(&mut uc, pc, LOOP_END);
            pc = assert_stopped_at_a_block_start(&uc);
            assert_ne!(pc, LOOP_END);
        }
        drop(done);
        rescuer.join().unwrap();
        assert!(uc.reg_read(Reg::X0).unwrap() > 1000, "the loop did not go on");
    }

    #[test]
    fn unicorn_arm64_svc_brk_neon_and_nested_emulation_work() {
        let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
        uc.mem_map(0x1000, 0x3000, unicorn_engine::Prot::ALL).unwrap();
        // 0x1000: fmov d0, #2.0 (0x1E601000); svc #0 (0xD4000001); mov x0, #42 (0xD2800540); brk #0xf003 (0xD43E0060)
        let code: [u8; 16] = [
            0x00, 0x10, 0x60, 0x1E,
            0x01, 0x00, 0x00, 0xD4,
            0x40, 0x05, 0x80, 0xD2,
            0x60, 0x00, 0x3E, 0xD4,
        ];
        uc.mem_write(0x1000, &code).unwrap();
        // Inner callback at 0x2000: mov x1, #99 (0xD2800C61); ret (0xD65F03C0)
        let inner: [u8; 8] = [0x61, 0x0C, 0x80, 0xD2, 0xC0, 0x03, 0x5F, 0xD6];
        uc.mem_write(0x2000, &inner).unwrap();
        uc.mem_write(0x3000, &INSN_SVC_1.to_le_bytes()).unwrap();

        let events = Rc::new(RefCell::new(Vec::<(u32, u64)>::new()));
        let seen = events.clone();
        uc.add_intr_hook(move |uc, intno| {
            let pc = uc.reg_read(Reg::PC).unwrap();
            seen.borrow_mut().push((intno, pc));
            if intno == 2 {
                // Nested emulation inside SVC hook + TB flush.
                let saved_pc = pc;
                let _ = uc.ctl_flush_tb();
                let _ = uc.reg_write(Reg::X30, 0x3000);
                uc.emu_start(0x2000, 0x3000, 0, 0).unwrap();
                let _ = uc.reg_write(Reg::PC, saved_pc);
            } else if intno == 7 {
                let _ = uc.emu_stop();
            }
        })
        .unwrap();

        uc.emu_start(0x1000, 0x1010, 0, 0).unwrap();
        let recorded = events.borrow().clone();
        // SVC #0 at 0x1004 reports intno=2 with PC=0x1008; BRK #0xf003 at 0x100C reports intno=7 with PC=0x100C.
        assert_eq!(recorded, vec![(2, 0x1008), (7, 0x100C)]);
        assert_eq!(uc.reg_read(Reg::X0).unwrap(), 42);
        assert_eq!(uc.reg_read(Reg::X1).unwrap(), 99);
        let q0 = uc.reg_read_long(Reg::Q0).unwrap();
        assert_eq!(f64::from_bits(u64::from_le_bytes(q0[..8].try_into().unwrap())), 2.0);
    }

    /// #368, as `cpu::tests` for x86: a stop asked for (and every retry of
    /// `interrupt` over) between the run loop's check and Unicorn's start
    /// still stops the engine before it runs a `b .`.
    #[test]
    fn a_stop_asked_for_between_the_check_and_the_start_is_not_lost() {
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
        uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        uc.mem_write(0x1000, &0x1400_0000u32.to_le_bytes()).unwrap(); // b .
        let space = AddressSpace::new();
        let flags = Arc::new(super::super::space::CpuFlags::default());
        let cursor = space.attach(&mut uc);
        let handle = uc.get_handle() as usize;
        space.register(cursor, handle, flags.clone());
        let stall_space = space.clone();
        *flags.stall.lock().unwrap() = Some(Box::new(move || {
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
        assert_eq!(result, Some(Ok(())));
        assert_eq!(uc.reg_read(Reg::PC).unwrap(), 0x1000);
        assert!(flags.interrupt.load(Ordering::SeqCst) && flags.stop.load(Ordering::SeqCst));
        space.detach(cursor);
    }
}
