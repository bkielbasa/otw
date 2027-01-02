//! Architecture-independent bare-metal Win32 process runner.
//!
//! Programs run natively in user mode in an address space of their own;
//! their imports are thunks that trap into OTW's Win32 subsystem
//! (`otw_vm::win32`), which reaches the program's memory and calls back
//! into it through `NativeMemory`. CPU-specific register layout, thunk
//! encoding, thread-block setup, callback framing, and fault decoding live
//! behind [`ArchProcess`] (`crate::process::Arch`).

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use otw_vm::kernel::eh;
use otw_vm::kernel::iat::{IatEntry, THUNK_BASE, THUNK_STRIDE};
use otw_vm::kernel::image::{Image, EXCEPTION_DISPATCHER, KERNEL_DLL, THREAD_RETURN};
use otw_vm::kernel::layout::{self, SENTINEL_BASE, TIB_BASE};
use otw_vm::kernel::memory::{self, ApiOutcome, FullRegisters, GuestMemory, Registers, Resume, ThreadRun};
use otw_vm::kernel::pe::{ImportName, PeImage};
use otw_vm::kernel::stack::FirstStack;
use otw_vm::kernel::syscall::{Args, SystemCalls};
use otw_vm::kernel::thunk::{self, Width};
use otw_vm::vm::Vm;
use otw_vm::win32::{kobj, SharedState};

use crate::paging::AddressSpace;
use crate::process::Arch;
use crate::user::UserRegs;
use crate::{apic, log};

mod diagnostics;
mod lockless;
mod threads;
mod guest_memory;
mod demand_zero;
mod ending;
mod launch;
mod runtime;

pub(crate) use self::demand_zero::commit_charge;
pub use self::{diagnostics::*, ending::*};
use self::launch::*;

pub(crate) const PAGE: u64 = 4096;
const TEB64_SIZE: u64 = 0x3000;
const TIB_SIZE: u64 = 0x1000;
/// Where callbacks return.
pub(crate) const CALLBACK_RETURN: u64 = SENTINEL_BASE as u64;

/// What a synchronous user-mode exit asks [`Runner::execute`] to do next
/// (once the process lock is held again).
pub(crate) enum UserStep {
    /// Handled in-place (demand-paged fault-in, copy-on-write, DEP execute
    /// grant, UMIP emulation, direct NTDLL service routing, or SEH frame
    /// delivery); resume user mode.
    Resume,
    /// The program called an import: its thunk's system call instruction
    /// is at `at`.
    SystemCall { at: u64 },
    /// A guest callback returned (`CALLBACK_RETURN`), producing `value`.
    CallbackReturn(u64),
    /// The process ended (`runner.end(...)` was called).
    Ended,
}

/// Architecture-specific user-mode ABI, thunks, thread block, callback
/// framing, and fault handling for [`Runner`].
pub(crate) trait ArchProcess {
    const IS_ARM64: bool;

    fn supports_image(image: &PeImage) -> Result<(), &'static str>;
    /// False: no memory for them.
    fn write_thunks_and_sentinel(runner: &Runner) -> bool;
    fn init_peb64(runner: &Runner, peb: u64);

    fn set_thread_block(root: u64, x64: bool, tib: u64);
    fn clear_thread_block();

    fn init_thread_regs(
        runner: &Runner,
        x64: bool,
        tib: u64,
        top: u64,
        entry: u64,
        param: Option<u64>,
        return_thunk: u64,
    ) -> UserRegs;
    fn dll_init_caller(runner: &Runner, tib: u64, sp: u64) -> UserRegs;

    /// Enter user mode without the process lock, handling timer yields and
    /// lockless fast-path calls. Returns `true` when user mode stopped only
    /// due to timer/wake preemption.
    fn step_unlocked(runner: &Runner, regs: &mut UserRegs) -> bool;

    /// Handle a synchronous user-mode exit with the process lock held.
    fn step_sync(runner: &Runner, regs: &mut UserRegs) -> UserStep;
    fn exit_doing(regs: &UserRegs) -> &'static &'static str;

    fn stack_pointer(regs: &UserRegs) -> u64;
    fn set_pc(regs: &mut UserRegs, pc: u64);
    fn return_value(regs: &UserRegs) -> u64;
    fn read_return_address(runner: &Runner, regs: &UserRegs, x64: bool) -> Option<u64>;
    fn read_arg(runner: &Runner, regs: &UserRegs, x64: bool, index: usize) -> Option<u64>;
    fn complete_call(regs: &mut UserRegs, x64: bool, return_address: u64, outcome: &ApiOutcome);
    /// x86 code runs with the trap flag on: the CPU (the interpreter)
    /// makes no step of a thunk's `int 0x80`, so the kernel raises it
    /// where the call returned ([`Self::raise_step`], #2301).
    fn stepping(regs: &UserRegs) -> bool;
    /// EXCEPTION_SINGLE_STEP at the program counter.
    fn raise_step(runner: &Runner, regs: &mut UserRegs) -> UserStep;

    fn setup_callback(
        runner: &Runner,
        caller: &UserRegs,
        function: u64,
        args: &[u64],
        ebp: Option<u64>,
        ecx: Option<u64>,
    ) -> Box<UserRegs>;
    fn longjmp_resume(regs: &UserRegs) -> Resume;

    fn xmm(regs: &UserRegs, index: usize) -> u64;
    fn set_xmm0(regs: &mut UserRegs, bits: u64);
    /// A call's arguments with floating-point ones among them
    /// (`GuestMemory::call_guest_float`): the ones `setup_callback` places,
    /// and the vector register each float goes in besides.
    fn float_args(runner: &Runner, args: &[u64], floats: &[bool]) -> (Vec<u64>, Vec<(usize, u64)>);
    /// Vector register `index`'s low 64 bits set to `bits` (the rest 0).
    fn set_vector(regs: &mut UserRegs, index: usize, bits: u64);
    /// Where a call's floating-point result is, as a double's bits (or a
    /// float's in the low 32): XMM0 (D0); a 32-bit x86 call's, ST0
    /// rounded to a double (the callee pushed it on the x87 stack; the
    /// caller's registers, its x87 stack among them, are put back after).
    fn float_result(regs: &UserRegs, x64: bool) -> u64;
    /// A callback `caller`'s call made returned with `callback`: what of
    /// its registers is the thread's and stays (ARM64's FPCR and FPSR,
    /// #2426).
    fn callback_left(_caller: &mut UserRegs, _callback: &UserRegs) {}
    fn to_registers(regs: &UserRegs) -> Registers;
    fn to_full_registers(regs: &UserRegs) -> FullRegisters;
    fn from_full_registers(regs: &mut UserRegs, full: &FullRegisters, teb: u64, with_pc: bool);
    fn resume_from_full(regs: &UserRegs, full: &FullRegisters) -> Resume;
    fn apply_resume(regs: &mut UserRegs, teb: u64, resume: Resume, full: Option<Box<FullRegisters>>);
}

/// The programs running (for the status report): their runners.
static RUNNERS: otw_vm::platform::sync::Mutex<Vec<usize>> = otw_vm::platform::sync::Mutex::new(Vec::new());

/// How a program run ended.
pub enum Ended {
    Exited(u32),
    /// An exception nobody handled ended it: shown already ("has stopped
    /// working", #28).
    Crashed(u32),
    /// Another process (Task Manager, TerminateProcess) ended it.
    Terminated(u32),
    Failed(String),
    /// It cannot run: a DLL it needs is missing, or lacks a function it
    /// calls. Windows says so (a message box) and the process ends with
    /// the status for it.
    Missing(otw_vm::win32::dlls::Missing),
}

/// Why a run of program code stopped.
enum Stop {
    /// The process ended (or failed).
    Ended,
    /// A callback returned (`int 0x81`), or was left to unwind to an outer
    /// level (exception handling).
    Returned(u64),
    /// The thread waits (its call is made again when it runs next).
    Suspended,
    /// The thread ended.
    ThreadExited(u32),
}

/// What a thread asked for in its last system call.
#[derive(Clone, Copy)]
enum Signal {
    Suspend,
    Exit(u32),
}

/// A thread that is not running.
struct Thread {
    id: u32,
    regs: Box<UserRegs>,
    tib: u64,
    levels: Vec<u64>,
}

/// State each thread of a program has (kept by the task running it).
struct PerTask<T: Default>(RefCell<alloc::collections::BTreeMap<u64, T>>);

impl<T: Default> PerTask<T> {
    fn new() -> Self {
        Self(RefCell::new(alloc::collections::BTreeMap::new()))
    }

    fn borrow_mut(&self) -> core::cell::RefMut<'_, T> {
        let id = crate::sched::current_id();
        core::cell::RefMut::map(self.0.borrow_mut(), |m| m.entry(id).or_default())
    }

    fn borrow(&self) -> core::cell::Ref<'_, T> {
        let id = crate::sched::current_id();
        self.0.borrow_mut().entry(id).or_default();
        core::cell::Ref::map(self.0.borrow(), |m| &m[&id])
    }

    fn take(&self) -> T {
        core::mem::take(&mut *self.borrow_mut())
    }

    fn set(&self, value: T) {
        *self.borrow_mut() = value;
    }

    fn forget(&self) {
        self.0.borrow_mut().remove(&crate::sched::current_id());
    }
}

/// The program's memory, threads and state.
pub(crate) struct Runner {
    pub(crate) space: AddressSpace,
    /// The process's subsystem state (checked: never borrowed while its
    /// code runs, when other threads may want it).
    state: Rc<RefCell<SharedState>>,
    pub(crate) x64: bool,
    /// An ARM64 program's process (its code runs natively on the aarch64
    /// kernel; an x86 or x64 one's under the interpreter, #1323, #1338).
    pub(crate) arm64_image: bool,
    /// A 32-bit process whose image is large address aware: 4 GiB, as
    /// under WOW64 (#250).
    pub(crate) large_address_aware: bool,
    pub(crate) entries: Vec<IatEntry>,
    /// For each entry, whether it is a call answered without the lock
    /// (`win32::lockless::code`), as the import resolves (a thunk that
    /// `GetProcAddress` handed out names its function only then): set
    /// under the lock by the entry's first call, read without it.
    lockless: Vec<core::sync::atomic::AtomicU8>,
    /// For each entry, how many arguments its function takes: asked of
    /// the subsystem by name at its first call, under the lock, and kept
    /// (`otw_kernel::arg_counts`, #2860).
    arg_counts: otw_vm::kernel::arg_counts::ArgCounts,
    /// The parts of the subsystem each import's calls need not ask
    /// (`otw_kernel::routes`, #2888).
    routes: otw_vm::kernel::routes::Routes,
    /// The threads waiting for a wake-up on an address (what a wake-up
    /// made without the lock looks at: `win32::lockless::AddressWaiters`).
    address_waiters: alloc::sync::Arc<otw_vm::win32::lockless::AddressWaiters>,
    /// The process's count of vectored exception handlers, that
    /// OutputDebugString without the lock looks at (#263).
    vectored_handlers: alloc::sync::Arc<otw_vm::win32::lockless::VectoredHandlers>,
    /// The process's heap, with its own lock: the C runtime's `malloc` and
    /// `free` made without the process's lock use it (#203).
    heap: otw_vm::win32::GuestHeap,
    /// The program's file name.
    name: String,
    /// Each entry's profile tag (OTW_PROFILE), made when first called.
    tags: RefCell<Vec<usize>>,
    pub(crate) syscalls: Rc<dyn SystemCalls>,
    /// The loaded modules (to name code addresses when a program fails).
    modules: Rc<RefCell<Vec<otw_vm::win32::LoadedModule>>>,
    pub(crate) dispatcher: u64,
    thread_return: u64,
    /// Address ranges the program may use; their pages are made when first
    /// touched.
    reserved: RefCell<Vec<(u64, u64)>>,
    ended: RefCell<Option<Ended>>,
    /// Whether `ended` is set (looked at without the lock).
    ended_flag: core::sync::atomic::AtomicBool,
    /// The exit code `ended` gives (looked at without the lock, #572).
    exit: core::sync::atomic::AtomicU32,
    /// A thread called ExitProcess (or TerminateProcess on the process
    /// itself) and waits for the lock to do it (#583): the watch over
    /// ending processes looks at it as at one exiting, with `exit` the
    /// code it asked for.
    exit_asked: core::sync::atomic::AtomicBool,
    /// The process's id (looked at without the lock, #572).
    pid: u32,
    api_calls: Cell<u64>,
    /// Collect the calls for the status report (OTW_TRACE_STATUS).
    trace_status: bool,
    /// OTW_TEST_NO_MEMORY: the imports (by name, `;` between) whose calls
    /// ask the heap for a block it cannot give (#349).
    no_memory: Option<String>,
    /// OTW_TEST_SPIN: the imports whose calls loop for good in OTW's code
    /// without ever waiting or looking whether the process ends (#572).
    spin_in: Option<String>,
    /// OTW_TEST_PANIC: the imports whose calls panic in the middle of the
    /// call, as a bug in their code would (#365).
    panic_in: Option<String>,
    /// Its threads not stopped yet (#364: the memory of a process given
    /// up goes once none is left).
    threads: otw_vm::kernel::contain::Threads,
    /// Each thread's last call, when it was made, and its calls so far.
    last_call: PerTask<(alloc::collections::VecDeque<String>, u64, u64)>,
    /// Each thread's stack pointer at its last call (OTW_TRACE_STATUS:
    /// the status report shows the stacks of threads blocked long).
    last_rsp: PerTask<u64>,
    /// Calls by name since the last status report.
    counts: RefCell<alloc::collections::BTreeMap<String, u64>>,
    /// Calls by name since the last status report: how many, the time
    /// they took in all and at most (microseconds).
    times: RefCell<alloc::collections::BTreeMap<String, (u64, u64, u64)>>,
    /// Exception handling's request to continue elsewhere.
    resume: PerTask<Option<Resume>>,
    /// (In a box: `system_call`, which takes it, is on the kernel stack
    /// once for every callback level, #2748.)
    resume_full: PerTask<Option<Box<FullRegisters>>>,
    /// The stack pointers below which each running callback's frames lie
    /// (outermost first).
    levels: PerTask<Vec<u64>>,
    /// The running threads (id, TIB), outermost first: a thread runs the
    /// others from inside its waits.
    running: RefCell<Vec<(u32, u64)>>,
    waiting: RefCell<Vec<Thread>>,
    /// How many threads it made (the first is 1).
    next_thread: Cell<u32>,
    /// The first thread's id: thread ids are system-wide, given out by the
    /// subsystem (`SystemCalls::first_thread_id`, #86).
    first_thread: Cell<u32>,
    signal: PerTask<Option<Signal>>,
    /// The subsystem's lock: one thread at a time in the subsystem; program
    /// code runs without it.
    lock: alloc::sync::Arc<otw_vm::kernel::lock::BigLock>,
    /// Threads get tasks of their own (and so other CPUs).
    parallel: bool,
    /// The threads running as tasks of their own: task id → (thread id,
    /// thread block).
    workers: RefCell<alloc::collections::BTreeMap<u64, (u32, u64)>>,
    /// The threads in a call into the subsystem (with its lock, or waiting
    /// in it with the lock given up), and their registers there (#508:
    /// a crash dump's other threads; read only with the lock, which a
    /// thread needs back before its call returns).
    in_call: RefCell<Vec<(u32, *const UserRegs)>>,
    /// Each module's TLS template, copied for every thread.
    tls: RefCell<otw_vm::kernel::tls_templates::Templates>,
    /// Memory shared between mappings (sections, and an image linked
    /// above 4 GiB with its low alias), by address: size, alias, the
    /// memory.
    shared: RefCell<alloc::collections::BTreeMap<u64, (u64, Option<u64>, alloc::sync::Arc<memory::SharedMemory>)>>,
    /// The memory it committed above 4 GiB, with its windows below: made
    /// when first touched, given back when decommitted (#2284).
    committed: demand_zero::Committed,
    /// Pages mapped copy-on-write (DLL images, read-only views of files,
    /// which other processes map too), by address: kept while mapped. Of
    /// pages filled from their file when first touched (#1952), the rights
    /// the subsystem gave the pages not mapped yet.
    shared_pages: RefCell<alloc::collections::BTreeMap<u64, (alloc::sync::Arc<memory::SharedPages>, otw_vm::kernel::lazy_pages::PageRights)>>,
    /// The code the kernel put in the program's memory (import thunks and
    /// the machine code bound to imports): [start, end).
    pub(crate) code: Cell<(u64, u64)>,
    /// Threads' stacks and thread blocks: data, never code.
    data: RefCell<Vec<(u64, u64)>>,
    /// Each thread's stack, thread block and TLS block (as reserved), to
    /// give back when it ends (#220).
    thread_ranges: RefCell<alloc::collections::BTreeMap<u32, Vec<(u64, u64)>>>,
    /// The last ranges unmapped (for when a program touches one).
    unmapped: RefCell<alloc::collections::VecDeque<(u64, u64)>>,
    /// The last calls made (for when a program ends badly).
    /// (Entries, by index: named only when shown.)
    recent: RefCell<alloc::collections::VecDeque<usize>>,
    /// The process's `KUSER_SHARED_DATA` clock updater (#2922).
    pub(crate) shared_clock: otw_vm::kernel::shared_clock::SharedClock,
    /// The program as loaded (its modules' bytes, its imports, its own
    /// handle to the state): the runner's, so that dropping the runner
    /// frees all of it (#370). Last: dropped after everything above, as
    /// when it was the caller's.
    vm: Vm,
}

/// Each [`Lockless`] outcome's count since the last profile report.
static LOCKLESS: [core::sync::atomic::AtomicU64; 6] = [const { core::sync::atomic::AtomicU64::new(0) }; 6];
/// Of those, `WakeByAddressSingle`/`All`: answered without the lock (no
/// thread waiting on the address's bucket), and gone the usual way
/// (someone to wake), for the profiler.
static LOCKLESS_WAKES: [core::sync::atomic::AtomicU64; 2] = [const { core::sync::atomic::AtomicU64::new(0) }; 2];

/// What the subsystem sees of the program (`GuestMemory`), while it runs a
/// system call made with `regs`.
struct NativeMemory<'a> {
    runner: &'a Runner,
    regs: *mut UserRegs,
}

impl Runner {
    /// An ARM64 process (on the aarch64 kernel; an x86 or x64 one there
    /// runs under the interpreter, #1323, #1338).
    pub(crate) fn arm64(&self) -> bool {
        Arch::IS_ARM64 && self.arm64_image
    }

    /// The code the process's thunks are written in.
    fn thunk_width(&self) -> Width {
        Width::of(self.x64, self.arm64())
    }

    /// Where the import is in the process's table whose thunk's system
    /// call instruction is at `at` (#2530).
    fn import_called_at(&self, at: u64) -> Option<usize> {
        let thunk = self.thunk_width().thunk_of(at);
        let index = (thunk.wrapping_sub(THUNK_BASE as u64) / THUNK_STRIDE as u64) as usize;
        if self.entries.get(index).is_some_and(|e| e.thunk_va as u64 == thunk) {
            return Some(index);
        }
        self.entries.iter().position(|e| e.thunk_va as u64 == thunk)
    }

    /// The process's import thunks (`kernel::thunk`): every page of them is
    /// the same one, which all processes share copy-on-write, so that they
    /// take no memory but in the pages a program detours functions in
    /// (#2530). False: no memory for it.
    pub(crate) fn map_thunks(&self) -> bool {
        let width = self.thunk_width();
        let size = thunk::region_size(self.entries.len() + 1);
        self.reserve(THUNK_BASE as u64, size);
        self.code.set((THUNK_BASE as u64, THUNK_BASE as u64 + size));
        let page = memory::shared_pages(&format!("import thunks {width:?}"), || {
            let mut pages = memory::SharedPages::new(PAGE as usize)?;
            pages.write(0, &width.page());
            Some(pages)
        });
        let Some(page) = page else { return false };
        let Some(frame) = page.filled(0).map(|page| crate::paging::to_physical(page as u64)) else { return false };
        if !self.space.map_copy_on_write(THUNK_BASE as u64, &vec![frame; (size / PAGE) as usize]) {
            return false;
        }
        let mut shared = self.shared_pages.borrow_mut();
        for at in (THUNK_BASE as u64..THUNK_BASE as u64 + size).step_by(PAGE as usize) {
            shared.insert(at, (page.clone(), otw_vm::kernel::lazy_pages::PageRights::new(1)));
        }
        true
    }

    /// An x86 process's import thunks and the callback return: what the
    /// x86_64 kernel's CPU and the aarch64 kernel's interpreter (#1323) run
    /// alike.
    pub(crate) fn write_x86_thunks(&self) -> bool {
        // Where callbacks return.
        self.reserve(CALLBACK_RETURN, PAGE);
        self.write(CALLBACK_RETURN, &otw_vm::kernel::abi32::CALLBACK_RETURN_CODE);
        self.map_thunks()
    }

    pub(crate) fn reserve(&self, start: u64, size: u64) {
        let start = start & !(PAGE - 1);
        let end = (start + size + PAGE - 1) & !(PAGE - 1);
        self.reserved.borrow_mut().push((start, end));
    }

    pub(crate) fn reserved_at(&self, address: u64) -> bool {
        self.reserved.borrow().iter().any(|&(s, e)| address >= s && address < e)
    }

    /// Map `pages`, which other processes map too, copy-on-write at `va`
    /// (a big DLL's image or a program's own, #2853; a view of a file).
    /// False: not all of it is reserved, or no memory.
    fn map_shared_pages(&self, va: u64, pages: &alloc::sync::Arc<memory::SharedPages>) -> bool {
        let size = pages.len() as u64;
        // Only into what the caller reserved.
        if va & (PAGE - 1) != 0 || !self.reserved.borrow().iter().any(|&(s, e)| va >= s && va + size <= e) {
            return false;
        }
        let count = pages.len() / PAGE as usize;
        if pages.is_lazy() {
            // Filled from their file as they are touched (#1952): none
            // mapped now (`Runner::fault_in`).
            self.space.unmap(va, size);
        } else {
            let Some(frames) = (0..count).map(|i| pages.filled(i).map(|page| crate::paging::to_physical(page as u64))).collect::<Option<Vec<u64>>>() else {
                return false;
            };
            if !self.space.map_copy_on_write(va, &frames) {
                return false;
            }
        }
        self.shared_pages.borrow_mut().insert(va, (pages.clone(), otw_vm::kernel::lazy_pages::PageRights::new(count)));
        true
    }

    /// Make the page at `address` if the program may use it.
    pub(crate) fn fault_in(&self, address: u64) -> bool {
        if let Some(mapped) = self.fault_in_shared(address) {
            return mapped;
        }
        // Committed memory made when touched (#2284), before the window
        // below 4 GiB it is seen through is taken for the program's own.
        if let Some(mapped) = self.fault_in_committed(address) {
            return mapped;
        }
        self.reserved_at(address) && !self.space.is_mapped(address) && self.space.map(address & !(PAGE - 1), PAGE)
    }

    /// A page of shared pages filled from their file when first touched
    /// (a big DLL's image, a view of a file: #1952, #1953): filled with
    /// the rest of its run (`memory::FILL_RUN`, read from the file), and
    /// the run's filled pages not mapped yet mapped copy-on-write with
    /// the rights given them. None: `address` is in no such pages; false:
    /// its bytes could not be read (the program's fault).
    fn fault_in_shared(&self, address: u64) -> Option<bool> {
        let (start, pages) = {
            let shared = self.shared_pages.borrow();
            let (&start, (pages, _)) = shared.range(..=address).next_back()?;
            (address < start + pages.len() as u64 && pages.is_lazy()).then(|| (start, pages.clone()))?
        };
        if self.space.is_mapped(address) {
            return Some(true);
        }
        let index = ((address - start) / PAGE) as usize;
        if pages.page(index).is_none() {
            log!("[mem] the page at {address:#x} could not be read from its file");
            return Some(false);
        }
        // Each stretch of pages filled and not mapped, mapped at once.
        let run = pages.run_of(index);
        let mut at = run.start;
        while at < run.end {
            let va = |i: usize| start + i as u64 * PAGE;
            let frames: Vec<u64> = (at..run.end)
                .map_while(|i| pages.filled(i).filter(|_| !self.space.is_mapped(va(i))))
                .map(|page| crate::paging::to_physical(page as u64))
                .collect();
            if frames.is_empty() {
                at += 1;
                continue;
            }
            if !self.space.map_copy_on_write(va(at), &frames) {
                return Some(false);
            }
            // Then the rights the subsystem gave them, a stretch of one
            // at a time (copy-on-write is the rights of ReadWrite).
            let rights: Vec<memory::PageAccess> = {
                let shared = self.shared_pages.borrow();
                let Some((_, rights)) = shared.get(&start) else { return Some(true) };
                (at..at + frames.len()).map(|i| rights.get(i)).collect()
            };
            let mut from = 0;
            while from < rights.len() {
                let same = rights[from..].iter().take_while(|&&r| r == rights[from]).count();
                if rights[from] != memory::PageAccess::ReadWrite {
                    self.space.set_access(va(at + from), same as u64 * PAGE, rights[from]);
                }
                from += same;
            }
            at += frames.len();
        }
        Some(true)
    }

    /// The pages of [va, va + size) in shared pages filled when first
    /// touched get `access` when they are mapped (`set_page_access` sets
    /// only pages mapped already).
    pub(crate) fn note_lazy_access(&self, va: u64, size: u64, access: memory::PageAccess) {
        let Ok(mut shared) = self.shared_pages.try_borrow_mut() else { return };
        let end = va.saturating_add(size);
        for (&start, (pages, rights)) in shared.range_mut(..end) {
            if pages.is_lazy() && start + (pages.len() as u64) > va {
                rights.set(start, va, size, access);
            }
        }
    }

    /// Where the program's part of the address space ends.
    fn user_end(&self) -> u64 {
        if self.x64 {
            crate::protection::USER_END
        } else {
            1 << 32
        }
    }

    /// Make every page of a range (before the kernel reads or writes
    /// there): none past the program's address space.
    fn touch(&self, address: u64, size: usize) -> bool {
        memory::range_usable(address, size, self.user_end(), |page| self.space.is_mapped(page) || self.fault_in(page))
    }

    /// The program's memory, read: its pages made first, the buffer
    /// after (a length the program got wrong, gigabytes, fails the read,
    /// not the kernel's heap: #336).
    pub(crate) fn read(&self, address: u64, len: usize) -> Option<Vec<u8>> {
        if !self.touch(address, len) {
            return None;
        }
        // (The pages were there and the buffer may still not be: #2853.)
        let mut bytes = otw_vm::kernel::sized::zeroed(len)?;
        self.space.read(address, &mut bytes).then_some(bytes)
    }

    pub(crate) fn write(&self, address: u64, bytes: &[u8]) -> bool {
        self.touch(address, bytes.len()) && self.space.write(address, bytes)
    }

    /// Fill `bytes` from `address`: `read` without a list on the heap.
    pub(crate) fn read_into(&self, address: u64, bytes: &mut [u8]) -> bool {
        self.touch(address, bytes.len()) && self.space.read(address, bytes)
    }

    // A value read into a list on the heap was one allocation per read,
    // and so per call (its return address, the thread's last error in
    // its TEB, the arguments on the stack) and more inside most: on this
    // kernel each takes the heap's one lock (#394).
    pub(crate) fn read_u64(&self, address: u64) -> Option<u64> {
        let mut bytes = [0u8; 8];
        self.read_into(address, &mut bytes).then(|| u64::from_le_bytes(bytes))
    }

    pub(crate) fn read_u32(&self, address: u64) -> Option<u32> {
        let mut bytes = [0u8; 4];
        self.read_into(address, &mut bytes).then(|| u32::from_le_bytes(bytes))
    }

    /// A free range of `size` bytes: from `preferred` up (the first free
    /// 64 KiB-aligned place), else from the start of the separate window.
    fn find_free(&self, preferred: u64, size: u64) -> Option<u64> {
        let size = (size + PAGE - 1) & !(PAGE - 1);
        // Below the thunks in 32-bit processes; below NTDLL's image in
        // 64-bit ones (which reach the whole low 4 GiB).
        let reserved = self.reserved.borrow();
        let search = |from: u64| {
            if self.x64 {
                memory::first_free(&reserved, from, size, memory::NTDLL_HANDLE as u64)
            } else {
                // A large-address-aware one's upper 2 GiB too (#250).
                memory::first_free32(&reserved, from, size, THUNK_BASE as u64, self.large_address_aware)
            }
        };
        if preferred != 0 {
            let exact = preferred & !(PAGE - 1);
            if search(exact) == Some(exact) {
                return Some(exact);
            }
        }
        let from = if preferred != 0 { (preferred + 0xFFFF) & !0xFFFF } else { memory::SEPARATE_BASE as u64 };
        search(from).or_else(|| search(memory::SEPARATE_BASE as u64))
    }

    /// Whether the process ends or was ended, looked at without its lock
    /// (it may say so a little late: a thread that sees it later comes
    /// back to the kernel at its next call or interrupt).
    pub(crate) fn ending(&self) -> bool {
        let task = crate::sched::current();
        let pid = task.pid;
        self.ended_flag.load(core::sync::atomic::Ordering::Acquire)
            || pid == 0
            || kobj::terminated(pid)
            // TerminateThread on the thread it runs (#582).
            || otw_vm::kernel::terminate::code_of(task.thread).is_some()
            // SuspendThread on it (#642): it stops in the kernel.
            || otw_vm::kernel::suspend::asked(task.thread)
    }

    /// SuspendThread on the running thread, about to run its own code on
    /// a CPU of its own (stopped there by the timer or a wake-up, or as a
    /// call returns; #642): it stops here, its registers left in
    /// `suspend` for GetThreadContext and the crash dump, without the
    /// lock, until it is resumed, ended (TerminateThread) or its process
    /// ends, and goes on from the registers SetThreadContext gave it, if
    /// it did. Threads taking turns on the first CPU are not held here:
    /// the subsystem does not run them while suspended. With the lock.
    fn hold_if_suspended(&self, regs: &mut UserRegs) {
        use otw_vm::kernel::suspend;
        if self.parallel && (suspend::any() || suspend::any_parked()) {
            self.hold_suspended(regs);
        }
    }

    /// [`Self::hold_if_suspended`] when threads are suspended. (Not
    /// inlined: `execute` is on the kernel stack once for every callback
    /// level, and the register sets here would be too, #2748.)
    #[inline(never)]
    fn hold_suspended(&self, regs: &mut UserRegs) {
        use otw_vm::kernel::suspend;
        let Some((id, _)) = self.running_thread() else { return };
        let ending = || self.has_ended() || self.terminated();
        if !suspend::holds(id, ending()) {
            // (Registers it left in a wait of a call that has returned.)
            suspend::unpark(id);
            return;
        }
        suspend::park(id, Arch::to_full_registers(regs), false);
        while suspend::holds(id, ending()) {
            // What other processes ask of its memory meanwhile: a process
            // whose threads are all suspended answers, as on Windows
            // (#1528).
            self.serve_requests(regs);
            otw_vm::kernel::lock::unlocked(|| crate::sched::sleep_us(1000));
        }
        if let Some(full) = suspend::unpark(id) {
            let teb = self.current_tib();
            Arch::from_full_registers(regs, &full, teb, true);
        }
    }

    /// Serve what other processes asked of this one's memory
    /// (ReadProcessMemory, VirtualQueryEx...) from a thread held
    /// suspended, `regs` its own; with the lock (#1528).
    fn serve_requests(&self, regs: &mut UserRegs) {
        self.shared_clock.update(self.syscalls.shared_clock());
        let mut memory = NativeMemory { runner: self, regs: regs as *mut UserRegs };
        self.syscalls.serve_requests(&mut memory);
    }

    /// The program's thread the running task runs now, and whether it is
    /// one on a task of its own (a worker); with the lock (none while its
    /// lists are being changed).
    fn running_thread(&self) -> Option<(u32, bool)> {
        if let Some(&(id, _)) = self.workers.try_borrow().ok()?.get(&crate::sched::current_id()) {
            return Some((id, true));
        }
        Some((self.running.try_borrow().ok()?.last().map(|&(id, _)| id).unwrap_or(self.first_thread.get()), false))
    }

    /// Where the running thread ends now, if TerminateThread was called on
    /// it (#582; with the lock), or ExitThread by it inside a callback
    /// (#2655): as a thread, with its process (the first thread alone on
    /// the CPU, as with ExitThread there), or first out of the callback.
    fn terminated_here(&self) -> Option<otw_vm::kernel::terminate::Ends> {
        if !otw_vm::kernel::terminate::any() {
            return None;
        }
        let (thread, worker) = self.running_thread()?;
        let code = otw_vm::kernel::terminate::code_of(thread)?;
        let beneath = self.running.try_borrow().ok()?.len().saturating_sub(1);
        let levels = self.levels.0.try_borrow().ok()?.get(&crate::sched::current_id()).map_or(0, Vec::len);
        Some(otw_vm::kernel::terminate::ends(code, worker, beneath, levels))
    }

    /// [`terminated_here`], as the stop the running thread makes now. (An
    /// exception of its own on the way to a handler goes nowhere. Inside a
    /// callback the stop ends that level alone: `call_vector` gives the
    /// call that made it no answer, and that call comes here as it returns.)
    fn end_terminated(&self, regs: &mut UserRegs) -> Option<Stop> {
        let ends = self.terminated_here()?;
        self.resume.borrow_mut().take();
        self.resume_full.borrow_mut().take();
        Some(match ends {
            otw_vm::kernel::terminate::Ends::Thread(code) | otw_vm::kernel::terminate::Ends::Level(code) => Stop::ThreadExited(code),
            otw_vm::kernel::terminate::Ends::First(code) => self.first_thread_ends(regs, code),
        })
    }

    /// The first thread ends as a thread, with `code` (#594): the process
    /// goes on while it has other threads (the subsystem runs them, or
    /// waits for them, until none is left), and ends with the last one's
    /// code (unless it ended otherwise meanwhile). With the lock.
    fn first_thread_ends(&self, regs: &mut UserRegs, code: u32) -> Stop {
        let code = {
            let mut memory = NativeMemory { runner: self, regs };
            self.syscalls.first_thread_ended(&mut memory, code)
        };
        self.end(Ended::Exited(code));
        Stop::Ended
    }

    /// Before the lock is taken for a system call (#583): a call that ends
    /// the whole process (ExitProcess, TerminateProcess or
    /// NtTerminateProcess on the process itself, the C runtime's `exit`)
    /// marks it as exiting with its code, so that the watch over ending
    /// processes gives it up if another of its threads keeps its lock in
    /// a call for good (the call waits for that lock: on Windows it would
    /// have ended every other thread first). `at`: the call instruction;
    /// `registers`: its first two arguments in registers (64-bit), `sp`
    /// its stack pointer at the call (32-bit: the arguments above the
    /// return address). Only what never changes while the program runs
    /// (its imports) and the thread's own stack are read.
    pub(crate) fn note_exit_call(&self, at: u64, registers: [u64; 2], sp: u64) {
        let Some(entry) = self.import_called_at(at).and_then(|index| self.entries.get(index)) else { return };
        let Some(name) = entry.name.as_str() else { return };
        let args = if self.x64 {
            registers
        } else {
            let mut words = [0u8; 8];
            // (Without the lock: `lockless::read_unlocked`, #2339.)
            if !lockless::read_unlocked(&self.space, sp + 4, &mut words) {
                return;
            }
            [u32::from_le_bytes(words[..4].try_into().unwrap()) as u64, u32::from_le_bytes(words[4..].try_into().unwrap()) as u64]
        };
        // TerminateThread on another thread of the process, by a handle of
        // its own (#595): the thread is marked now, without the lock, which
        // another thread may keep in a call for good (the watch over
        // ending processes then gives the process up, as for another
        // process's TerminateThread, #582).
        if otw_vm::kernel::terminate::note_terminate_call(self.pid, crate::sched::current().thread, name, args).is_some() {
            return;
        }
        let Some(code) = otw_vm::kernel::terminate::exit_call(name, args) else { return };
        if !self.ended_flag.load(core::sync::atomic::Ordering::Acquire) && !self.exit_asked.swap(true, core::sync::atomic::Ordering::AcqRel) {
            self.exit.store(code, core::sync::atomic::Ordering::Release);
        }
    }

    pub(crate) fn end(&self, how: Ended) {
        let mut ended = self.ended.borrow_mut();
        if ended.is_none() {
            let code = match &how {
                Ended::Exited(code) | Ended::Terminated(code) | Ended::Crashed(code) => *code,
                Ended::Failed(_) => 0xC000_0005,
                Ended::Missing(missing) => missing.status(),
            };
            self.exit.store(code, core::sync::atomic::Ordering::Release);
            *ended = Some(how);
            self.ended_flag.store(true, core::sync::atomic::Ordering::Release);
            drop(ended);
            self.kick_workers();
        }
    }

    /// Make threads running program code on other CPUs come back to the
    /// kernel (and see that the process ends).
    fn kick_workers(&self) {
        if self.workers.borrow().is_empty() {
            return;
        }
        let me = apic::cpu_index();
        for index in (0..apic::cpu_count()).filter(|&i| i != me) {
            apic::wake_cpu(index);
        }
    }

    fn is_worker(&self) -> bool {
        self.workers.borrow().contains_key(&crate::sched::current_id())
    }

    fn has_ended(&self) -> bool {
        self.ended.borrow().is_some()
    }

    pub(crate) fn interrupted(&self) -> bool {
        otw_vm::win32::console::has_pending()
    }

    /// Another process (or the desktop, at log off) ended this one.
    fn terminated(&self) -> bool {
        // Its state is the subsystem's: only with the lock.
        if !self.lock.held() {
            static SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, core::sync::atomic::Ordering::Relaxed) {
                log!("OTW kernel: [lock] a process's state looked at without its lock");
            }
            return false;
        }
        self.state.try_borrow().is_ok_and(|state| kobj::terminated(state.pid))
    }

    fn fail(&self, why: String) -> Stop {
        self.end(Ended::Failed(why));
        Stop::Ended
    }

    pub(crate) fn fail_step(&self, why: String) -> UserStep {
        self.end(Ended::Failed(why));
        UserStep::Ended
    }

    /// Run program code from `regs` until the process ends, a callback
    /// returns, or the thread waits or ends.
    fn execute(&self, regs: &mut UserRegs) -> Stop {
        loop {
            // SuspendThread on this thread (#642): it stops before its
            // code runs on (from where the timer stopped it, or where a
            // call returns).
            self.hold_if_suspended(regs);
            if self.has_ended() {
                return Stop::Ended;
            }
            // TerminateThread on this thread (#582): no more of its code
            // runs (a call it was in has returned).
            if let Some(stop) = self.end_terminated(regs) {
                return stop;
            }
            // Program code runs without the subsystem's lock.
            let depth = self.lock.release_all();
            if depth == 0 {
                static SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
                if !SAID.swap(true, core::sync::atomic::Ordering::Relaxed) {
                    log!("OTW kernel: [lock] program code entered without the lock, in {:?}", crate::profile::name(crate::sched::current().tag));
                }
            }
            let preempted = Arch::step_unlocked(self, regs);
            // Nothing of the process's own (its state, its RefCells: not
            // thread-safe) is touched before the lock is taken again:
            // another thread of the process may be in the subsystem, in
            // the middle of a `borrow_mut`.
            {
                let _tag = crate::profile::on().then(|| crate::sched::tagged(crate::profile::tag("[lock]")));
                self.lock.reacquire(depth);
            }
            if crate::profile::on() {
                self.lock.note_doing(Arch::exit_doing(regs));
            }
            // Ended from outside (TerminateProcess, its user logging off):
            // no more of its code runs.
            if self.terminated() {
                let code = kobj::exit_code(self.state.try_borrow().map_or(0, |s| s.pid)).unwrap_or(0);
                self.end(Ended::Terminated(code));
                return Stop::Ended;
            }
            // TerminateThread on this thread (#582): it ends where it was,
            // in its own code or on its way into a call.
            if let Some(stop) = self.end_terminated(regs) {
                return stop;
            }
            if otw_vm::win32::console::has_pending() {
                let mut memory = NativeMemory { runner: self, regs };
                if let Some(code) = self.syscalls.interrupted(&mut memory) {
                    if !self.has_ended() {
                        self.end(Ended::Exited(code));
                    }
                }
                if self.has_ended() {
                    return Stop::Ended;
                }
            }
            if preempted {
                // (Or the program is ending.)
                continue;
            }
            let stop = match Arch::step_sync(self, regs) {
                UserStep::Resume => None,
                UserStep::SystemCall { at } => {
                    let me = (self.current_thread(), regs as *const UserRegs);
                    self.in_call.borrow_mut().push(me);
                    let stop = self.system_call(regs, at);
                    self.in_call.borrow_mut().retain(|&(_, at)| at != me.1);
                    stop
                }
                UserStep::CallbackReturn(value) => Some(Stop::Returned(value)),
                UserStep::Ended => Some(Stop::Ended),
            };
            if let Some(stop) = stop {
                return stop;
            }
        }
    }

    /// The program's read or write of `address` faulted on a page it may
    /// not touch: a guard page is taken as Windows takes it (the
    /// subsystem decides, `SystemCalls::guard_page`, #2073). Some(0): the
    /// stack grew, the access is made again; Some(code): the exception to
    /// raise instead of the access violation. None: not a guard page.
    pub(crate) fn guard_page(&self, regs: &mut UserRegs, address: u64) -> Option<u32> {
        let mut memory = NativeMemory { runner: self, regs };
        self.syscalls.guard_page(&mut memory, address)
    }

    /// Code was to run in a page that keeps data from running (DEP): let
    /// it if the page is code (the kernel's thunks, an image's code
    /// section, memory the program made executable), as the subsystem
    /// knows; false if it is data (an access violation).
    pub(crate) fn may_run(&self, regs: &mut UserRegs, address: u64) -> bool {
        if !self.space.keeps_data_from_running() {
            // DEP was turned off while the program ran
            // (SetProcessDEPPolicy): its pages keep their no-execute bit
            // until code runs there.
            return self.space.may_execute(address) || self.space.allow_execute(address);
        }
        if self.space.may_execute(address) {
            // Another CPU let it meanwhile.
            return true;
        }
        let (start, end) = self.code.get();
        let allowed = if (address >= start && address < end) || address & !(PAGE - 1) == CALLBACK_RETURN {
            true
        } else {
            let answer = {
                let mut memory = NativeMemory { runner: self, regs };
                self.syscalls.page_executable(&mut memory, address)
            };
            // What the subsystem does not describe runs, but stacks and
            // thread blocks.
            answer.unwrap_or_else(|| !self.data.borrow().iter().any(|&(s, e)| address >= s && address < e))
        };
        if !allowed {
            log!("OTW kernel: {}", otw_vm::kernel::pe::dep_violation(&self.name, address));
            return false;
        }
        self.space.allow_execute(address)
    }

    /// Log module-symbolised stack frames, unmapped/shared address info,
    /// and pointed-to ASCII strings when a user-mode fault occurs.
    pub(crate) fn log_fault_context(&self, at: u64, address: u64, sp: u64, named_regs: &[(&str, u64)]) {
        let gone: Vec<(u64, u64)> =
            self.unmapped.borrow().iter().copied().filter(|&(s, e)| address >= s && address < e).collect();
        let shared: Vec<(u64, u64, Option<u64>)> = self
            .shared
            .borrow()
            .iter()
            .filter(|(&va, &(size, alias, _))| {
                (address >= va && address < va + size) || alias.is_some_and(|l| address >= l && address < l + size)
            })
            .map(|(&va, &(size, alias, _))| (va, size, alias))
            .collect();
        log!("[eh] {address:#x}: reserved {}, unmapped earlier {gone:x?}, shared {shared:x?}", self.reserved_at(address));
        let stack: Vec<u64> = (0..24).filter_map(|i| self.read_u64(sp + i * 8)).filter(|&v| v >= 0x1_0000).collect();
        let modules = self.modules.borrow();
        let name = |v: u64| -> String {
            modules
                .iter()
                .find(|m| v >= m.image_base as u64 && v < m.image_base as u64 + m.size as u64)
                .map(|m| alloc::format!("{}+{:#x}", m.name, v - m.image_base as u64))
                .unwrap_or_else(|| alloc::format!("{v:#x}"))
        };
        let named: Vec<String> = stack.iter().map(|&v| name(v)).collect();
        log!("[eh] at {}; stack {}", name(at), named.join(" "));
        drop(modules);
        for &(reg_name, v) in named_regs {
            if let Some(bytes) = self.read(v, 96) {
                let text: String = bytes
                    .iter()
                    .take_while(|&&b| b != 0)
                    .map(|&b| if (32..127).contains(&b) { b as char } else { '.' })
                    .collect();
                log!("[eh] {reg_name} -> {text:?}");
            }
        }
    }

    /// The last `n` calls made, by name, oldest first.
    fn recent_calls(&self, n: usize) -> Vec<String> {
        let recent = self.recent.borrow();
        let skip = recent.len().saturating_sub(n);
        recent.iter().skip(skip).map(|&i| self.syscalls.describe(&self.entries[i].dll, &self.entries[i].name)).collect()
    }

    /// The program called an import, with the system call instruction at
    /// `at`: run it in the subsystem. A call made again starts there too:
    /// a detour at the function's start has run by then (#2530).
    fn system_call(&self, regs: &mut UserRegs, at: u64) -> Option<Stop> {
        let Some(entry) = self.import_called_at(at).and_then(|index| self.entries.get(index)) else {
            return Some(self.fail(format!("a system call from {at:#x}, not an import")));
        };
        self.api_calls.set(self.api_calls.get() + 1);
        // Named if the kernel stops while it serves the call (#348).
        let _call = crate::sched::calling(entry as *const IatEntry as usize, self as *const Runner as usize);
        let index = (entry as *const IatEntry as usize - self.entries.as_ptr() as usize) / core::mem::size_of::<IatEntry>();
        if let Some(code) = self.lockless.get(index).filter(|c| c.load(core::sync::atomic::Ordering::Relaxed) == otw_vm::win32::lockless::UNKNOWN) {
            // (Its next calls go without the lock, if it is one of those.)
            code.store(otw_vm::win32::lockless::code(&self.syscalls.describe(&entry.dll, &entry.name)), core::sync::atomic::Ordering::Release);
        }
        let _tag = crate::profile::on().then(|| {
            let mut tags = self.tags.borrow_mut();
            if tags[index] == 0 {
                tags[index] = crate::profile::tag(&self.syscalls.describe(&entry.dll, &entry.name));
            }
            // What the lock's holder does, for a thread waiting long for it.
            self.lock.note_doing(unsafe { &*(tags[index] as *const &'static str) });
            crate::sched::tagged(tags[index])
        });
        {
            let mut recent = self.recent.borrow_mut();
            if recent.len() >= 40 {
                recent.pop_front();
            }
            if self.trace_status {
                let described = self.syscalls.describe(&entry.dll, &entry.name);
                let short: String = described.rsplit('!').next().unwrap_or("").into();
                *self.counts.borrow_mut().entry(short.clone()).or_default() += 1;
                let mut last = self.last_call.borrow_mut();
                if last.0.back() != Some(&short) {
                    if last.0.len() >= 8 {
                        last.0.pop_front();
                    }
                    last.0.push_back(short);
                }
                last.1 = crate::apic::now_us();
                last.2 += 1;
                self.last_rsp.set(Arch::stack_pointer(regs));
            }
            recent.push_back(index);
        }
        // A thread that has left a callback without returning from it
        // (#459): the levels it left end first, and the call is made again
        // where the thread is.
        if self.leave_left_levels(regs, at) {
            return Some(Stop::Returned(0));
        }
        let x64 = self.x64;
        let Some(return_address) = Arch::read_return_address(self, regs, x64) else {
            return Some(self.fail(format!("no return address for {}", entry.dll)));
        };
        let kernel_entry = entry.dll == KERNEL_DLL;
        if kernel_entry && entry.name.as_str() == Some(THREAD_RETURN) {
            // A thread returned from its start routine.
            let code = Arch::return_value(regs) as u32;
            let ended = self.syscalls.thread_returned(&mut NativeMemory { runner: self, regs }, code);
            if let Some(code) = ended {
                self.end(Ended::Exited(code));
            }
            if self.has_ended() {
                return Some(Stop::Ended);
            }
            if self.running.borrow().len() > 1 || self.is_worker() {
                return Some(Stop::ThreadExited(code));
            }
            // The first thread: the process goes on while it has others
            // (#594).
            return Some(self.first_thread_ends(regs, code));
        }
        let arg_count = if kernel_entry {
            Some(2)
        } else {
            self.arg_counts.of(index, self.entries.len(), || {
                if x64 {
                    self.syscalls.arg_count64(&entry.dll, &entry.name)
                } else {
                    self.syscalls.arg_count(&entry.dll, &entry.name)
                }
            })
        };
        let Some(arg_count) = arg_count else {
            // A function OTW lacks: a 64-bit program goes on when the
            // subsystem stubs it (OTW_STUB_MISSING, which this kernel
            // sets: `otw_vm::win32::stubs` records it, logs it the first
            // time and chooses a value that fails the function's way).
            let stubbed = if x64 {
                let syscalls = self.syscalls.clone();
                let mut memory = NativeMemory { runner: self, regs };
                syscalls.missing(&mut memory, &entry.dll, &entry.name)
            } else {
                None
            };
            if let Some(value) = stubbed {
                Arch::complete_call(regs, true, return_address, &ApiOutcome::wide(value, 0));
                return None;
            }
            // Windows would not have started it: the entry point is not
            // there. The program ends, saying which.
            let described = self.syscalls.describe(&entry.dll, &entry.name);
            let (dll, name) = described.split_once('!').unwrap_or((entry.dll.as_str(), described.as_str()));
            let missing = otw_vm::win32::dlls::Missing::EntryPoint { dll: String::from(dll), name: String::from(name) };
            self.end(Ended::Missing(missing));
            return Some(Stop::Ended);
        };
        // On the stack (a call with more spills to the heap): every
        // system call reads its arguments, and a list on the heap for each
        // was calls to the kernel heap's one lock (#390).
        let mut inline = [0u64; Args::INLINE];
        let mut spilled: Vec<u64> = Vec::new();
        let args: &mut [u64] = if arg_count <= Args::INLINE {
            &mut inline[..arg_count]
        } else {
            spilled.resize(arg_count, 0);
            &mut spilled
        };
        for (i, slot) in args.iter_mut().enumerate() {
            match Arch::read_arg(self, regs, x64, i) {
                Some(v) => *slot = v,
                None => return Some(self.fail(format!("cannot read argument {i} of {}", entry.dll))),
            }
        }
        let args: &[u64] = args;
        let named = |list: &Option<String>| list.as_deref().zip(entry.name.as_str()).is_some_and(|(list, name)| otw_vm::kernel::contain::names_in(list, &self.name, name));
        if named(&self.no_memory) {
            // OTW_TEST_NO_MEMORY: a block the heap cannot give, asked for
            // in the middle of the call (the process's state borrowed), as
            // a program's numbers once did (#336): only the program ends.
            let _state = self.state.borrow_mut();
            let block: Vec<u8> = Vec::with_capacity(1 << 40);
            core::hint::black_box(&block);
        }
        if named(&self.panic_in) {
            // OTW_TEST_PANIC: a bug in the call's code, the process's
            // state borrowed (#365): only the program ends.
            let _state = self.state.borrow_mut();
            otw_vm::kernel::contain::panic_on_purpose();
        }
        if named(&self.spin_in) {
            // OTW_TEST_SPIN: a call that loops for good without ever
            // waiting or looking whether its process ends, the process's
            // state borrowed and the heap taken again and again (#572):
            // ended from outside, the process is given up and this thread
            // stops where the timer finds it.
            log!("OTW kernel: OTW_TEST_SPIN: {} loops for good in {}", self.name, otw_vm::kernel::iat::call_name(entry));
            let _state = self.state.borrow_mut();
            otw_vm::kernel::contain::spin_on_purpose();
        }
        let first_args = [0, 1, 2, 3].map(|i| args.get(i).copied().unwrap_or(0));
        let started = self.trace_status.then(crate::apic::now_us);
        let outcome = {
            let mut memory = NativeMemory { runner: self, regs };
            if kernel_entry && x64 {
                // The 64-bit dispatcher is the subsystem's (it unwinds
                // through the modules' function tables).
                let name = ImportName::ByName(String::from("OTW_DispatchException64"));
                self.syscalls.call(&mut memory, "KERNEL32.dll", &name, &Args::from_wide(args, true), return_address as u32)
            } else if kernel_entry {
                // With the process's vectored handlers and top-level filter.
                let handlers = self.syscalls.exception_handlers();
                let syscalls = &self.syscalls;
                let (record, context) = (args[0], args[1]);
                Some(eh::dispatcher_reporting(&mut memory, record as u32, context as u32, &handlers, &mut |memory| {
                    syscalls.unhandled_exception(memory, record, context)
                }))
            } else {
                let call_args = Args::from_wide(args, x64).routed(self.routes.of(index, self.entries.len()));
                let outcome = self.syscalls.call(&mut memory, &entry.dll, &entry.name, &call_args, return_address as u32);
                self.routes.keep(index, call_args.route());
                outcome
            }
        };
        self.shared_clock.update(self.syscalls.shared_clock());
        if let Some(started) = started {
            let took = crate::apic::now_us() - started;
            let described = self.syscalls.describe(&entry.dll, &entry.name);
            let short: String = described.rsplit('!').next().unwrap_or("").into();
            let mut times = self.times.borrow_mut();
            let t = times.entry(short).or_default();
            t.0 += 1;
            t.1 += took;
            t.2 = t.2.max(took);
        }
        if self.has_ended() {
            return Some(Stop::Ended);
        }
        // The thread waits, or ends.
        match self.signal.take() {
            Some(Signal::Suspend) => {
                // Make the same call again when it next runs.
                Arch::set_pc(regs, at);
                return Some(Stop::Suspended);
            }
            Some(Signal::Exit(code)) => return Some(Stop::ThreadExited(code)),
            None => {}
        }
        // TerminateThread on this thread while it was in the call (#582),
        // or ExitThread by it inside a callback (#2655): nothing of the
        // call's comes back to its code.
        if let Some(stop) = self.end_terminated(regs) {
            return Some(stop);
        }
        // Exception handling continues elsewhere: here, or in an outer
        // level (this callback ends).
        let pending = *self.resume.borrow();
        if let Some(resume) = pending {
            let here = self.levels.borrow().last().is_none_or(|&boundary| (resume.esp as u64) < boundary);
            if !here {
                return Some(Stop::Returned(0));
            }
            self.resume.borrow_mut().take();
            let full = self.resume_full.borrow_mut().take();
            Arch::apply_resume(regs, self.current_tib(), resume, full);
            return None;
        }
        let Some(outcome) = outcome else {
            return Some(self.fail(format!("{} failed", self.syscalls.describe(&entry.dll, &entry.name))));
        };
        if let Some(code) = outcome.exit_code {
            self.end(Ended::Exited(code));
            return Some(Stop::Ended);
        }
        if outcome.value == 0 && outcome.wide.unwrap_or(0) == 0 {
            if let Some(name) = entry.name.as_str() {
                if matches!(name, "VirtualAlloc" | "VirtualAllocEx" | "HeapAlloc" | "HeapReAlloc" | "malloc" | "calloc" | "realloc" | "_aligned_malloc" | "VirtualAlloc2" | "MapViewOfFile" | "MapViewOfFileEx" | "CreateFileMappingW") {
                    log!("[mem] {name} failed: {first_args:x?}");
                }
            }
        }
        Arch::complete_call(regs, x64, return_address, &outcome);
        // A program stepping over the call with the trap flag (#2301).
        if Arch::stepping(regs) && matches!(Arch::raise_step(self, regs), UserStep::Ended) {
            return Some(Stop::Ended);
        }
        None
    }

    /// A system call at `at` from a thread whose stack pointer is at or above
    /// its innermost callback level's boundary, on its own stack
    /// (`levels::left_level`): it has left that level without returning
    /// (CoreCLR going on after a catch from inside the exception handler
    /// this kernel called, a `longjmp` out of a window procedure). The
    /// resume this sets has the call made again, with these registers, in
    /// the level the thread is in; true when the level ends (as for a
    /// resume that belongs further out). Left counted inside the level,
    /// the thread could never come off the CPU (#459).
    fn leave_left_levels(&self, regs: &UserRegs, at: u64) -> bool {
        let sp = Arch::stack_pointer(regs);
        let Some(boundary) = self.levels.borrow().last().copied() else { return false };
        if sp < boundary || self.resume.borrow().is_some() {
            return false;
        }
        // NT_TIB's StackBase and StackLimit.
        let tib = self.current_tib();
        let bounds = if self.x64 {
            self.read_u64(tib + 8).zip(self.read_u64(tib + 0x10))
        } else {
            self.read_u32(tib + 4).map(u64::from).zip(self.read_u32(tib + 8).map(u64::from))
        };
        let Some((base, limit)) = bounds else { return false };
        if !otw_vm::kernel::levels::left_level(Some(boundary), sp, limit, base) {
            return false;
        }
        if self.x64 {
            self.resume_from(regs, at);
        } else {
            let mut resume = Arch::longjmp_resume(regs);
            resume.eip = at as u32;
            *self.resume.borrow_mut() = Some(resume);
        }
        true
    }

    /// Exception handling's request to go on, for a 64-bit thread: with
    /// `regs`, at `at`. (Not inlined: the register sets would be in the
    /// frame of every callback, #2748.)
    #[cold]
    #[inline(never)]
    fn resume_from(&self, regs: &UserRegs, at: u64) {
        let mut full = Box::new(Arch::to_full_registers(regs));
        full.rip = at;
        full.arm64_pc = at;
        *self.resume.borrow_mut() = Some(Arch::resume_from_full(regs, &full));
        *self.resume_full.borrow_mut() = Some(full);
    }

    /// Call program code at `function` with `args` (from a system call
    /// made with `caller`), returning what it returns.
    fn call(&self, caller: &UserRegs, function: u64, args: &[u64], ebp: Option<u64>, ecx: Option<u64>) -> Option<u64> {
        self.call_vector(caller, function, args, &[], ebp, ecx).map(|(value, _)| value)
    }

    /// A call with floating-point arguments besides (vector register,
    /// bits): what it returned, and the registers it returned with (its
    /// floating-point result among them, `ArchProcess::float_result`).
    fn call_vector(&self, caller: &UserRegs, function: u64, args: &[u64], vectors: &[(usize, u64)], ebp: Option<u64>, ecx: Option<u64>) -> Option<(u64, Box<UserRegs>)> {
        // (No more than the kernel stack holds, #2715; and a thread on its
        // way out runs nothing more, #2655.)
        let depth = self.levels.borrow().len();
        crate::sched::note_level(depth);
        if !otw_vm::kernel::nesting::one_more(depth, crate::sched::stack_now()) || self.terminated_here().is_some() {
            return None;
        }
        // The level is the caller's stack pointer (its return address, for
        // unwinding through the callback); the callback runs below it.
        let boundary = Arch::stack_pointer(caller);
        let mut regs = Arch::setup_callback(self, caller, function, args, ebp, ecx);
        for &(index, bits) in vectors {
            Arch::set_vector(&mut regs, index, bits);
        }
        self.levels.borrow_mut().push(boundary);
        let stop = self.execute(&mut regs);
        self.levels.borrow_mut().pop();
        match stop {
            // The program jumped out of this callback (a longjmp past it, as
            // MSVC's SE translator guard does; CoreCLR resuming after a catch
            // with its own context restore, #437) and then returned from an
            // outer one: that one returns, with these registers (every one
            // of them in a 64-bit process).
            Stop::Returned(_) if Arch::stack_pointer(&regs) > boundary && self.resume.borrow().is_none() => {
                if self.x64 {
                    // (On at the sentinel, which ends the outer level.)
                    self.resume_from(&regs, CALLBACK_RETURN);
                } else {
                    *self.resume.borrow_mut() = Some(Arch::longjmp_resume(&regs));
                }
                None
            }
            Stop::Returned(value) => Some((value, regs)),
            _ => None,
        }
    }
}

/// A thread of a program on a task of its own.
fn worker_main(runner: usize, id: u32, mut regs: Box<UserRegs>, tib: u64) {
    let runner = unsafe { &*(runner as *const Runner) };
    let hold = otw_vm::kernel::lock::Hold::new(&runner.lock);
    // Its time is the process's.
    crate::sched::current().pid = runner.state.borrow().pid;
    crate::sched::current().thread = id;
    crate::sched::settle();
    runner.set_thread_block(tib);
    // Created suspended: it waits to be resumed (or ended, #582), its
    // registers at its start kept for GetThreadContext and
    // SetThreadContext (#642).
    let suspended = runner.syscalls.thread_suspended(id);
    if suspended {
        otw_vm::kernel::suspend::park(id, Arch::to_full_registers(&regs), false);
    }
    while runner.syscalls.thread_suspended(id) && !runner.has_ended() && otw_vm::kernel::terminate::code_of(id).is_none() {
        // (What other processes ask of its memory meanwhile, #1528.)
        runner.serve_requests(&mut regs);
        otw_vm::kernel::lock::unlocked(|| crate::sched::sleep_us(1000));
    }
    if let Some(full) = suspended.then(|| otw_vm::kernel::suspend::unpark(id)).flatten() {
        Arch::from_full_registers(&mut regs, &full, tib, true);
    }
    if otw_vm::platform::env::var_os("OTW_TRACE_THREADS").is_some() || id <= 6 {
        log!("OTW kernel: thread {id} starts on CPU {}", apic::cpu_index());
    }
    let stop = if runner.has_ended() { Stop::Ended } else { runner.execute(&mut regs) };
    // (Its TerminateThread mark, if any, is done with: #582.)
    otw_vm::kernel::terminate::forget(id);
    if !runner.has_ended() {
        let code = if let Stop::ThreadExited(code) = stop { code } else { 0 };
        let mut memory = NativeMemory { runner, regs: &mut *regs };
        runner.syscalls.thread_exited(&mut memory, id, code);
    }
    runner.levels.forget();
    runner.resume.forget();
    runner.resume_full.forget();
    runner.signal.forget();
    runner.workers.borrow_mut().remove(&crate::sched::current_id());
    Arch::clear_thread_block();
    if !runner.has_ended() {
        runner.release_thread(id);
    }
    // Counted as stopped while it holds the lock: a process that ends as
    // processes do drops its runner once its first thread has the lock
    // again, so nothing of the runner is touched after `drop(hold)`...
    let last = runner.threads.stopped();
    let at = runner as *const Runner as usize;
    drop(hold);
    // ...unless this was the last thread of a process given up (it held
    // the lock when another thread failed outside it): its memory goes
    // now (#364).
    if last {
        let pid = ABANDONED.lock().iter().find(|g| g.runner == at).map(|g| g.pid);
        if let Some(pid) = pid {
            free_gone(pid);
        }
    }
}

/// Each module's static TLS template (its TLS directory's data and zero
/// fill); writes the module's index variable.
fn tls_templates(image: &Image, runner: &Runner) -> Vec<Vec<u8>> {
    otw_vm::kernel::tls_templates::of_modules(&image.modules, |at, index| {
        runner.write(at, &index.to_le_bytes());
    })
}

/// Load the program at `path` (`C:\\…`) from drive C: and run it to the
/// end (a program the desktop starts).
/// `token`: who it runs as, when not the logged-on user unelevated (the
/// user agreed to elevate it).
pub fn run(path: &str, command_line: &str, token: Option<otw_vm::win32::security::Token>) -> Ended {
    run_started(path, command_line, token, Default::default())
}

/// [`run`], its STARTUPINFO saying `start` (a program the shell starts
/// from a shortcut: its show command and path, #1845).
pub fn run_started(path: &str, command_line: &str, token: Option<otw_vm::win32::security::Token>, start: otw_vm::shell::launch::StartInfo) -> Ended {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    if let Some(token) = token {
        shared.borrow_mut().token = token;
    }
    start.give(&mut shared.borrow_mut());
    // Every program the desktop starts shares the session's clipboard.
    shared.borrow_mut().clipboard.system = otw_vm::win32::clipboard::session();
    let pid = kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    KernelLauncher::install(&shared);
    // (Handed over: once it runs, its runner holds the state, #370.)
    let (ended, _) = run_process(shared, path, command_line, b"");
    finish_process(pid, path, &ended);
    match ended {
        Ended::Exited(code) if show_crash(pid, Some(code)) => Ended::Crashed(code),
        ended => ended,
    }
}
