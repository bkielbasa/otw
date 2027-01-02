//! Tasks: what runs on the CPUs. Each task has a kernel stack of its own;
//! a CPU switches to another task when the one it runs waits (`sleep_us`),
//! gives way (`yield_now`) or ends, and every CPU takes tasks from one
//! queue. A program's threads are tasks; so is the desktop (task 0, the
//! first CPU's start), and each CPU has an idle task that halts it when
//! there is nothing to do.
//!
//! Switches happen only in ordinary kernel code (never inside an interrupt
//! handler): the timer makes a program's code give way by returning to the
//! kernel (see `user`), which then calls `yield_now`.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering};

use crate::apic::{self, MAX_CPUS};
use crate::halted_cpus::{self, Due, HaltedCpus};
use crate::ready_queue::{Rank, ReadyQueue};
use crate::sleep_due::{self, Earliest};
use crate::sync::SpinLock;
use crate::thread_masks::Masks;
use otw_vm::kernel::nesting::{Stack, STACK_SIZE};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Running,
    Ready,
    Sleeping,
    Dead,
    /// Given up in the middle of a program's call (#349): never run
    /// again; freed only once every thread of its process has stopped and
    /// nothing waits on its stack (#364, `free_when_stopped`).
    Abandoned,
}

pub struct Task {
    pub id: u64,
    /// The kernel stack pointer while switched out.
    rsp: u64,
    /// Its kernel stack (none for a CPU's own start), freed with it.
    stack: Option<Stack>,
    state: State,
    /// When a sleeping task is due (0: at once; set by other CPUs too).
    wake_at: AtomicU64,
    start: Option<Box<dyn FnOnce()>>,
    /// The innermost user-mode entry's kernel frame (`user`).
    pub entry_rsp: u64,
    /// The program's address space and thread block while it runs program
    /// code (0: the kernel's).
    pub cr3: u64,
    /// The process's `SharedClock` (`Runner::shared_clock`, 0: none),
    /// kept current on user-mode entry and timer ticks (#2922).
    pub shared_clock: usize,
    #[cfg_attr(target_arch = "aarch64", allow(dead_code))]
    pub fs_base: u64,
    #[cfg_attr(target_arch = "aarch64", allow(dead_code))]
    pub gs_base: u64,
    #[cfg_attr(target_arch = "x86_64", allow(dead_code))]
    pub teb: u64,
    /// 32-bit program code: FS holds a data selector.
    #[cfg_attr(target_arch = "aarch64", allow(dead_code))]
    pub compat: bool,
    /// What kernel work it does, for OTW_PROFILE (`profile::tag`; 0: none).
    pub tag: usize,
    /// The process whose thread it runs (0: the kernel's own work), for
    /// the time each process spends (`load`).
    pub pid: u32,
    /// The program's import it serves (an `IatEntry` of its runner; 0:
    /// none), named when the kernel stops in it (#348).
    pub call: usize,
    /// The runner whose import `call` is (0: none), for ending only that
    /// program when the call cannot have a block it needs (#349).
    pub runner: usize,
    /// Kernel-wide locks it holds now (`note_lock`): a task holding one
    /// cannot be given up (#349).
    pub locks: u32,
    /// It is giving a program up (`contain`).
    pub containing: bool,
    /// It loads the program of its process `pid`, which no other task looks
    /// into yet: it can be given up alone (`runner::contain_loading`,
    /// #2853).
    pub loading: bool,
    /// The program's thread it runs now (its system-wide id; 0: none),
    /// looked at without the process's lock for TerminateThread (#582).
    pub thread: u32,
    /// Its file reads fill pages mapped from the file (`paging_in`,
    /// #1973): the drive reads nothing ahead of them.
    pub paging: bool,
    /// The callback levels it was in at the deepest, and the bytes of its
    /// stack used there (`note_level`, a kernel that checks its heap).
    deepest: (usize, usize),
    /// The desktop's task: woken, it runs before any other (`ready_queue`).
    first: bool,
    /// When it was made ready after a wait or sleep (0: not, or not
    /// measured), for how long woken tasks wait for a CPU (`latency`).
    readied: u64,
}

/// Tasks are handed between CPUs: only one CPU uses one at a time.
#[derive(Clone, Copy)]
struct TaskPtr(*mut Task);
unsafe impl Send for TaskPtr {}

static READY: SpinLock<ReadyQueue<TaskPtr>> = SpinLock::new(ReadyQueue::new());
/// How many tasks `READY` holds, for a timer tick (written with it locked).
static QUEUED: AtomicUsize = AtomicUsize::new(0);
static SLEEPING: SpinLock<Vec<TaskPtr>> = SpinLock::new(Vec::new());
/// When the first of `SLEEPING` is due, for a timer tick (`sleep_due`).
static EARLIEST: Earliest = Earliest::new();

/// `task` is ready: queued for the CPUs. `woken`: its wait or sleep ended
/// (or it is new), so it goes ahead of the tasks that were turned out
/// with work left (`ready_queue`).
fn queue(ready: &mut ReadyQueue<TaskPtr>, task: *mut Task, woken: bool) {
    // SAFETY: a task no CPU runs, the caller's until it is queued.
    let t = unsafe { &mut *task };
    let rank = match (woken, t.first) {
        (false, _) => Rank::Turn,
        (true, true) => Rank::First,
        (true, false) => Rank::Woken,
    };
    if woken && crate::profile::on() {
        t.readied = apic::now_us().max(1);
    }
    ready.push(TaskPtr(task), rank);
    QUEUED.store(ready.len(), Ordering::Relaxed);
}
static CURRENT: [AtomicPtr<Task>; MAX_CPUS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; MAX_CPUS];
static IDLE: [AtomicPtr<Task>; MAX_CPUS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; MAX_CPUS];
/// The task a CPU just switched away from, to queue (or free) once off its
/// stack.
static PREVIOUS: [AtomicPtr<Task>; MAX_CPUS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; MAX_CPUS];
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn cpu() -> usize {
    apic::cpu_index().min(MAX_CPUS - 1)
}

fn new_task(stack: Option<Stack>) -> *mut Task {
    Box::into_raw(Box::new(Task {
        id: NEXT_ID.fetch_add(1, Ordering::SeqCst),
        rsp: 0,
        stack,
        state: State::Running,
        wake_at: AtomicU64::new(0),
        start: None,
        entry_rsp: 0,
        cr3: 0,
        shared_clock: 0,
        fs_base: 0,
        gs_base: 0,
        teb: 0,
        compat: false,
        tag: 0,
        pid: 0,
        call: 0,
        runner: 0,
        locks: 0,
        containing: false,
        loading: false,
        thread: 0,
        paging: false,
        deepest: (0, 0),
        first: false,
        readied: 0,
    }))
}

/// Where task `id` is and what it does, for a report that found a lock
/// held for good (#472): running on a CPU, ready, asleep (or waiting on a
/// word), or not found (ended or given up); its process, the import it
/// serves (an `IatEntry` of its runner, 0: none), its profile tag, the
/// kernel-wide locks it holds, and (switched out) the return addresses
/// into the kernel's image on its kernel stack, as offsets from the
/// image's base.
pub struct Described {
    pub place: alloc::string::String,
    pub pid: u32,
    pub call: usize,
    pub tag: usize,
    pub locks: u32,
    /// The program's thread it runs (0: none, #582).
    pub thread: u32,
    pub stack: Vec<u64>,
}

pub fn describe(id: u64) -> Option<Described> {
    let of = |task: *mut Task, place: alloc::string::String| {
        // SAFETY: a task listed where it was found, read while the list
        // (or, running, its CPU) has it.
        let t = unsafe { &*task };
        Described { place, pid: t.pid, call: t.call, tag: t.tag, locks: t.locks, thread: t.thread, stack: Vec::new() }
    };
    for (index, current) in CURRENT.iter().enumerate() {
        let task = current.load(Ordering::SeqCst);
        if !task.is_null() && unsafe { (*task).id } == id {
            return Some(of(task, alloc::format!("running on CPU {index}")));
        }
    }
    let scan = |task: *mut Task| -> Vec<u64> {
        // SAFETY: switched out and kept so (its list is locked): its
        // stack from its saved pointer up is not changing.
        let t = unsafe { &*task };
        let Some(stack) = t.stack.as_ref() else { return Vec::new() };
        let (low, high) = (stack.low(), stack.high());
        let (base, size) = crate::profile::image_range();
        let mut found = Vec::new();
        let mut at = t.rsp.max(low) & !7;
        while at + 8 <= high && found.len() < 64 {
            let word = unsafe { core::ptr::read(at as *const u64) };
            if word > base && word < base + size {
                found.push(word - base);
            }
            at += 8;
        }
        found
    };
    for task in READY.lock().iter() {
        if unsafe { (*task.0).id } == id {
            let mut d = of(task.0, alloc::string::String::from("ready"));
            d.stack = scan(task.0);
            return Some(d);
        }
    }
    let sleeping = SLEEPING.lock();
    for task in sleeping.iter() {
        if unsafe { (*task.0).id } == id {
            let due = unsafe { (*task.0).wake_at.load(Ordering::SeqCst) };
            let word = WAITERS.lock().iter().find(|(_, t)| t.0 == task.0).map(|(k, _)| *k);
            let left = due.saturating_sub(apic::now_us());
            let place = match word {
                Some(word) => alloc::format!("waiting on the word at {word:#x} (for {} ms more at most)", left / 1000),
                None => alloc::format!("asleep (for {} ms more)", left / 1000),
            };
            let mut d = of(task.0, place);
            d.stack = scan(task.0);
            return Some(d);
        }
    }
    None
}

/// The running task.
pub fn current() -> &'static mut Task {
    unsafe { &mut *CURRENT[cpu()].load(Ordering::SeqCst) }
}

/// The running task's stack (low, high), when it has one of its own (a
/// CPU's start task has not).
pub fn current_stack() -> Option<(u64, u64)> {
    let stack = current().stack.as_ref()?;
    Some((stack.low(), stack.high()))
}

#[cfg_attr(target_arch = "x86_64", allow(dead_code))]
pub fn current_teb() -> u64 {
    current().teb
}

#[cfg_attr(target_arch = "x86_64", allow(dead_code))]
pub fn set_current_teb(teb: u64) {
    current().teb = teb;
}

pub fn current_id() -> u64 {
    let task = CURRENT[cpu()].load(Ordering::SeqCst);
    if task.is_null() {
        0
    } else {
        unsafe { (*task).id }
    }
}

/// For a profile sample, from an interrupt: whether this CPU is idle, its
/// task's id, tag and address space.
pub fn sample_current() -> (bool, u64, usize, u64) {
    let index = cpu();
    let task = CURRENT[index].load(Ordering::Relaxed);
    if task.is_null() || task == IDLE[index].load(Ordering::Relaxed) {
        return (true, 0, 0, 0);
    }
    unsafe { (false, (*task).id, (*task).tag, (*task).cr3) }
}

/// For the time each process spends, from a timer interrupt: whether this
/// CPU is idle, and the process its task runs.
pub fn charged() -> (bool, u32) {
    let index = cpu();
    let task = CURRENT[index].load(Ordering::Relaxed);
    if task.is_null() || task == IDLE[index].load(Ordering::Relaxed) {
        return (true, 0);
    }
    (false, unsafe { (*task).pid })
}

/// Tag the running task's kernel work (OTW_PROFILE) until the guard goes.
pub fn tagged(tag: usize) -> Tagged {
    let task = current();
    let previous = core::mem::replace(&mut task.tag, tag);
    Tagged(previous)
}

pub struct Tagged(usize);

/// The running task serves a program's import (`call`: the runner's
/// `IatEntry`) until the guard goes; a call made from a callback inside
/// it is named instead, until it returns.
pub fn calling(call: usize, runner: usize) -> Calling {
    let task = current();
    Calling(core::mem::replace(&mut task.call, call), core::mem::replace(&mut task.runner, runner))
}

pub struct Calling(usize, usize);

impl Drop for Calling {
    fn drop(&mut self) {
        let task = current();
        task.call = self.0;
        task.runner = self.1;
    }
}

/// The running task took (`taken`) or gave up a kernel-wide lock: counted
/// per task, for `contain` (#349). (Before tasks exist: not counted.)
#[inline]
pub fn note_lock(taken: bool) {
    let task = CURRENT[cpu()].load(Ordering::Relaxed);
    if !task.is_null() {
        // SAFETY: the running task, used by this CPU alone; an interrupt
        // handler's holds on top of it are given up before it returns.
        let locks = unsafe { &mut (*task).locks };
        *locks = if taken { locks.wrapping_add(1) } else { locks.wrapping_sub(1) };
    }
}

/// What the panic handler needs of the running task (none: no tasks yet):
/// the import it serves, its runner, its process, the kernel-wide locks
/// it holds, and whether it is giving a program up already.
pub fn stopped_task() -> Option<(usize, usize, u32, u32, bool)> {
    let task = CURRENT[cpu()].load(Ordering::SeqCst);
    if task.is_null() {
        return None;
    }
    // SAFETY: the running task.
    let task = unsafe { &*task };
    Some((task.call, task.runner, task.pid, task.locks, task.containing))
}

/// For an interrupt that came in kernel code with the stack pointer `sp`
/// (#572): the running task's process, the kernel-wide locks it holds,
/// whether it is giving a program up, and whether `sp` is on its own
/// stack (not while a switch runs its code on the next task's stack, nor
/// on a CPU's start). None: no task yet, or the CPU's idle task.
pub fn interrupted(sp: u64) -> Option<(u32, u32, bool, bool)> {
    let index = cpu();
    let task = CURRENT[index].load(Ordering::SeqCst);
    if task.is_null() || task == IDLE[index].load(Ordering::SeqCst) {
        return None;
    }
    // SAFETY: the running task, which this CPU alone uses.
    let task = unsafe { &*task };
    let on_own_stack = task.stack.as_ref().is_some_and(|stack| {
        // (With room left for the way to the stop.)
        sp > stack.low() + 32 * 1024 && sp <= stack.high()
    });
    Some((task.pid, task.locks, task.containing, on_own_stack))
}

/// The import the running task serves (0: none, or no task yet), for the
/// panic handler.
pub fn current_call() -> usize {
    let task = CURRENT[cpu()].load(Ordering::SeqCst);
    if task.is_null() {
        0
    } else {
        unsafe { (*task).call }
    }
}

impl Drop for Tagged {
    fn drop(&mut self) {
        current().tag = self.0;
    }
}

/// This CPU's start becomes a task (the first CPU's: the desktop), and it
/// gets an idle task.
pub fn init_this_cpu(idle_loop_here: bool) {
    let index = cpu();
    let me = new_task(None);
    // (The first CPU's start goes on as the desktop.)
    unsafe { (*me).first = !idle_loop_here };
    CURRENT[index].store(me, Ordering::SeqCst);
    if idle_loop_here {
        IDLE[index].store(me, Ordering::SeqCst);
    } else {
        let idle = spawn_task(Box::new(|| idle_loop()), false);
        IDLE[index].store(idle, Ordering::SeqCst);
    }
}

/// A task that runs `start` (queued if `ready`).
fn spawn_task(start: Box<dyn FnOnce()>, ready: bool) -> *mut Task {
    // (Cleared for `report_stack_use` alone.)
    let stack = Stack::new(crate::heap::CHECKS);
    let top = stack.high();
    let task = new_task(Some(stack));
    unsafe {
        (*task).rsp = crate::arch::init_task_stack(top, task as u64);
        (*task).start = Some(start);
        (*task).state = State::Ready;
    }
    if ready {
        queue(&mut READY.lock(), task, true);
    }
    task
}

/// Start `f` as a task of its own; returns its id.
pub fn spawn(f: impl FnOnce() + 'static) -> u64 {
    let task = spawn_task(Box::new(f), true);
    wake_others();
    unsafe { (*task).id }
}

/// Wake the other CPUs (halted ones look for ready tasks).
fn wake_others() {
    let me = cpu();
    for index in (0..apic::cpu_count()).filter(|&i| i != me) {
        apic::wake_cpu(index);
    }
}

#[inline(always)]
pub(crate) fn task_main(task: *mut Task) -> ! {
    finish_switch();
    crate::arch::enable_interrupts();
    let start = unsafe { (*task).start.take() };
    if let Some(start) = start {
        start();
    }
    exit()
}

/// After a switch, on the new stack: queue the task switched away from
/// (or put it to sleep, or free it).
fn finish_switch() {
    let previous = PREVIOUS[cpu()].swap(core::ptr::null_mut(), Ordering::SeqCst);
    if previous.is_null() {
        return;
    }
    // A stack used to its end wrote over the heap's blocks below it: the
    // kernel stops here and says so, not later somewhere else (#2715).
    if unsafe { (*previous).stack.as_ref() }.is_some_and(Stack::used_up) {
        let (id, pid) = unsafe { ((*previous).id, (*previous).pid) };
        crate::fatal(&alloc::format!("task {id} (process {pid:#x}) ran over the end of its kernel stack"));
    }
    let state = unsafe { (*previous).state };
    match state {
        State::Ready => {
            // (Looked at before it is queued: then it is another CPU's.)
            let stays = may_run(previous, cpu());
            queue(&mut READY.lock(), previous, false);
            if !stays {
                wake_halted_cpus(1);
            }
        }
        State::Sleeping => {
            // Woken (or due) while it was still switching away: ready now.
            // (Looked at with the list locked: a wake's own look there came
            // before, and what it wrote is seen here, or comes after and
            // finds the task.)
            let mut sleeping = SLEEPING.lock();
            let due = unsafe { (*previous).wake_at.load(Ordering::SeqCst) };
            if due <= apic::now_us() {
                drop(sleeping);
                forget_waits(&[TaskPtr(previous)]);
                unsafe { (*previous).state = State::Ready };
                queue(&mut READY.lock(), previous, true);
                // The wake found it not asleep yet, and the halted CPU it
                // woke found nothing to run: one must look again now, not
                // at its next timer tick (a lock handed over in that
                // window waited a millisecond: #176).
                wake_halted_cpus(1);
            } else {
                sleeping.push(TaskPtr(previous));
                EARLIEST.add(due);
            }
        }
        State::Dead => {
            let task = unsafe { Box::from_raw(previous) };
            if crate::heap::CHECKS {
                report_stack_use(&task);
            }
            drop(task);
        }
        State::Abandoned => {
            GIVEN_UP.lock().push(TaskPtr(previous));
            free_given_up();
        }
        State::Running => {}
    }
}

/// How much of its stack a task that ended had used, logged by a kernel
/// that checks its heap (#2715), whose stacks start as zeros: one used to
/// its end ran over into the memory below.
fn report_stack_use(task: &Task) {
    let Some(stack) = task.stack.as_ref() else { return };
    let used = stack.used();
    if used >= 32 * 1024 {
        let (levels, at) = task.deepest;
        crate::log!(
            "OTW kernel: [heap] task {} used {} of its stack's {} KiB; {} at its deepest callback, {levels} levels down",
            task.id,
            used >> 10,
            STACK_SIZE >> 10,
            at >> 10
        );
    }
}

/// The running task's stack: where it ends, and its stack pointer (about).
/// None for a CPU's start task, which has no stack of its own.
pub fn stack_now() -> Option<(u64, u64)> {
    let here = 0u8;
    current_stack().map(|(low, _)| (low, core::ptr::addr_of!(here) as u64))
}

/// The running task is about to call its program back, `levels` callbacks
/// deep already (for `report_stack_use`).
pub fn note_level(levels: usize) {
    if crate::heap::CHECKS {
        let here = 0u8;
        let Some((_, high)) = current_stack() else { return };
        let used = high as usize - core::ptr::addr_of!(here) as usize;
        let deepest = &mut current().deepest;
        *deepest = (*deepest).max((levels, used));
    }
}

/// Tasks given up (`abandon`), switched away from for good.
static GIVEN_UP: SpinLock<Vec<TaskPtr>> = SpinLock::new(Vec::new());
/// Given-up tasks to free once they are switched away from: every thread
/// of their process has stopped (#364).
static TO_FREE: SpinLock<Vec<u64>> = SpinLock::new(Vec::new());

/// Free the given-up tasks `tasks` (by id) and their stacks once each is
/// switched away from (#364): every thread of their process has stopped,
/// so nothing of the process runs on them or looks into them again. A
/// task something still waits on (a word on its stack, or the task itself
/// still listed as waiting) is kept for good instead.
pub fn free_when_stopped(tasks: &[u64]) {
    TO_FREE.lock().extend_from_slice(tasks);
}

/// Free what `free_when_stopped` named and is switched away from (on
/// another task's stack: a task cannot free its own).
fn free_given_up() {
    let freed: Vec<TaskPtr> = {
        let mut to_free = TO_FREE.lock();
        if to_free.is_empty() {
            return;
        }
        let mut given_up = GIVEN_UP.lock();
        let ready: Vec<TaskPtr> = given_up.iter().copied().filter(|t| to_free.contains(&unsafe { (*t.0).id })).collect();
        if ready.is_empty() {
            return;
        }
        // (A task without a stack of its own is a CPU's start: kept.)
        let stacks: Vec<(u64, core::ops::Range<usize>)> = ready
            .iter()
            .filter_map(|t| unsafe { (*t.0).stack.as_ref().map(|s| ((*t.0).id, s.low() as usize..s.high() as usize)) })
            .collect();
        let waits: Vec<(usize, u64)> = WAITERS.lock().iter().map(|&(word, t)| (word, unsafe { (*t.0).id })).collect();
        let (free, kept) = otw_vm::kernel::contain::stacks_to_free(&stacks, &waits);
        for id in &kept {
            crate::log!("OTW kernel: the stack of given-up task {id} is kept: something waits on it");
        }
        // Done with: freed now, or kept for good.
        let done = |id: u64| free.contains(&id) || kept.contains(&id) || ready.iter().any(|t| unsafe { (*t.0).id == id && (*t.0).stack.is_none() });
        to_free.retain(|&id| !done(id));
        given_up.retain(|t| !done(unsafe { (*t.0).id }));
        ready.into_iter().filter(|t| free.contains(&unsafe { (*t.0).id })).collect()
    };
    let count = freed.len();
    for task in freed {
        drop(unsafe { Box::from_raw(task.0) });
    }
    if count > 0 {
        crate::log!("OTW kernel: freed {count} given-up tasks and their stacks ({} KiB; heap: {} KiB free)", count * STACK_SIZE / 1024, crate::memory().1 >> 10);
    }
}

/// Wake every task of process `pid` asleep (#364): the process was given
/// up, and a thread of it waiting for something only the given-up thread
/// would have done must come back to stop where it takes the process's
/// lock again. (A wait may end early: its callers look again.)
pub fn wake_process(pid: u32) {
    let mut woken = 0;
    for task in SLEEPING.lock().iter() {
        if unsafe { (*task.0).pid } == pid {
            unsafe { (*task.0).wake_at.store(0, Ordering::SeqCst) };
            woken += 1;
        }
    }
    if woken > 0 {
        wake_sleepers();
        wake_halted_cpus(woken);
    }
}

/// Switch to `next`, leaving the current task in `state`.
fn switch_to(next: *mut Task, state: State) {
    let index = cpu();
    let me = CURRENT[index].load(Ordering::SeqCst);
    if me == next {
        unsafe { (*me).state = State::Running };
        return;
    }
    let idle = IDLE[index].load(Ordering::SeqCst);
    unsafe {
        (*me).state = if me == idle && state != State::Dead { State::Running } else { state };
        // The idle task is never queued: each CPU switches back to its own.
        let queue_me = me != idle;
        PREVIOUS[index].store(if queue_me { me } else { core::ptr::null_mut() }, Ordering::SeqCst);
        (*next).state = State::Running;
        let readied = core::mem::take(&mut (*next).readied);
        if readied != 0 {
            crate::latency::WOKEN_RUN.add(apic::now_us().saturating_sub(readied));
        }
        CURRENT[index].store(next, Ordering::SeqCst);
        crate::arch::disable_interrupts();
        // The next task's address space (the kernel's for a task without a
        // program): a CPU must not stay in a program's tables, which go
        // when the program ends.
        let wanted = if (*next).cr3 != 0 { (*next).cr3 } else { crate::paging::page_table_root() };
        crate::paging::activate_root(wanted);
        crate::arch::otw_switch(&mut (*me).rsp, (*next).rsp);
    }
    // Back on this task (possibly on another CPU).
    finish_switch();
    crate::arch::enable_interrupts();
}

/// The CPUs each program's thread may run on (#2588), and how many have a
/// mask at all: mostly none, and then nothing is looked up.
static MASKS: SpinLock<Masks> = SpinLock::new(Masks::new());
static MASKED: AtomicUsize = AtomicUsize::new(0);

/// Whether `task` may run on CPU `index`. (Takes `MASKS` alone, also with
/// `READY` held.)
fn may_run(task: *mut Task, index: usize) -> bool {
    MASKED.load(Ordering::SeqCst) == 0 || MASKS.lock().allow(unsafe { (*task).thread }, index)
}

/// The program's thread `thread` runs on the CPUs of `mask` from now on
/// (0: on any). Running on another now, it moves at its next timer tick;
/// the caller itself with [`settle`].
pub fn restrict(thread: u32, mask: u64) {
    if mask == 0 && MASKED.load(Ordering::SeqCst) == 0 {
        return;
    }
    let mut masks = MASKS.lock();
    // (Counted before the lock goes: a CPU that sees the count waits for
    // the mask.)
    MASKED.store(masks.set(thread, mask), Ordering::SeqCst);
    drop(masks);
    // It may be waiting for a CPU it may use only now.
    wake_others();
}

/// Go on on a CPU the running task may use.
pub fn settle() {
    while !may_run(current(), cpu()) {
        yield_now();
    }
}

fn next_ready() -> Option<*mut Task> {
    let index = cpu();
    let mut ready = READY.lock();
    let next = ready.take(|t| may_run(t.0, index)).map(|t| t.0);
    QUEUED.store(ready.len(), Ordering::Relaxed);
    next
}

/// Let another ready task run (if there is one); this one stays ready.
pub fn yield_now() {
    // Of sleepers found due this CPU runs one: halted CPUs take the rest
    // now, not at their next timer ticks.
    let woken = wake_sleepers();
    if woken > 1 {
        wake_halted_cpus(woken - 1);
    }
    let index = cpu();
    if let Some(next) = next_ready() {
        switch_to(next, State::Ready);
    } else if !may_run(CURRENT[index].load(Ordering::SeqCst), index) {
        // Not to stay here: this CPU has nothing else to do.
        switch_to(IDLE[index].load(Ordering::SeqCst), State::Ready);
    } else {
        core::hint::spin_loop();
    }
}

/// From a timer interrupt: advance the running process's `KUSER_SHARED_DATA`
/// clock fields without blocking (#2922).
pub fn tick_shared_clock() {
    let index = cpu();
    let task = CURRENT[index].load(Ordering::SeqCst);
    if task.is_null() || task == IDLE[index].load(Ordering::SeqCst) {
        return;
    }
    // SAFETY: the running task on this CPU; `shared_clock` points to its
    // `Runner::shared_clock`, cleared before `Runner` is dropped.
    let ptr = unsafe { (*task).shared_clock };
    if ptr != 0 {
        unsafe { &*(ptr as *const otw_vm::kernel::shared_clock::SharedClock) }
            .try_update(crate::system::shared_clock_now());
    }
}

/// Before entering a program's code: refresh its `KUSER_SHARED_DATA` clock
/// fields (#2922).
pub fn refresh_shared_clock() {
    let task = CURRENT[cpu()].load(Ordering::Relaxed);
    if task.is_null() {
        return;
    }
    // SAFETY: the running task on this CPU; `shared_clock` points to its
    // live `Runner::shared_clock`.
    let ptr = unsafe { (*task).shared_clock };
    if ptr != 0 {
        unsafe { &*(ptr as *const otw_vm::kernel::shared_clock::SharedClock) }
            .update(crate::system::shared_clock_now());
    }
}

/// Whether tasks are waiting for this CPU (or the one it runs must leave
/// it).
pub fn others_ready() -> bool {
    let index = cpu();
    READY.lock().iter().any(|t| may_run(t.0, index)) || !may_run(CURRENT[index].load(Ordering::SeqCst), index)
}

/// From a timer interrupt that came in a program's code: whether the CPU
/// leaves it for the scheduler (`yield_now`). A task waits for the CPU,
/// or a sleeper is due (its time is up, or an interrupt handler woke it)
/// and no idle CPU is there to look (#3008: with every CPU in program
/// code nobody did, and the sleeper slept on). Takes no lock while no
/// thread is kept to some CPUs: every CPU asks a thousand times a second.
pub fn tick_gives_way() -> bool {
    let queued = if MASKED.load(Ordering::Relaxed) == 0 { QUEUED.load(Ordering::Relaxed) > 0 } else { others_ready() };
    sleep_due::tick_gives_way(queued, HALTED.any(), || DUE.claim(), &EARLIEST, apic::now_us())
}

/// Sleep for `us` microseconds, letting other tasks run.
pub fn sleep_us(us: u64) {
    let index = cpu();
    let me = CURRENT[index].load(Ordering::SeqCst);
    if me.is_null() || me == IDLE[index].load(Ordering::SeqCst) {
        crate::apic::delay_us(us);
        return;
    }
    unsafe { (*me).wake_at.store(apic::now_us().saturating_add(us), Ordering::SeqCst) };
    let next = next_ready().unwrap_or(IDLE[index].load(Ordering::SeqCst));
    switch_to(next, State::Sleeping);
}

/// Tasks blocked in `wait_on`, by the address of the word they wait on.
static WAITERS: SpinLock<Vec<(usize, TaskPtr)>> = SpinLock::new(Vec::new());
/// CPUs halted for want of work (`halted_cpus`: why no wake is lost).
static HALTED: HaltedCpus = HaltedCpus::new();
/// A `Waker`'s task was made due and may still be among the sleepers.
static DUE: Due = Due::new();
/// What is kept by CPU has room for every one that starts.
const _: () = assert!(halted_cpus::MAX >= MAX_CPUS && crate::cpu_acks::MAX >= MAX_CPUS);

/// Block while `word` holds `expected`, until `wake(word)` or `timeout_us`
/// passes. May return early.
pub fn wait_on(word: &core::sync::atomic::AtomicU32, expected: u32, timeout_us: u64) {
    let index = cpu();
    let me = CURRENT[index].load(Ordering::SeqCst);
    let key = word as *const _ as usize;
    if me.is_null() || me == IDLE[index].load(Ordering::SeqCst) {
        // Not a task that can sleep: look again and again, a while.
        let start = apic::now_us();
        while word.load(Ordering::SeqCst) == expected && apic::now_us() - start < timeout_us.min(1000) {
            core::hint::spin_loop();
        }
        return;
    }
    {
        let mut waiters = WAITERS.lock();
        if word.load(Ordering::SeqCst) != expected {
            return;
        }
        unsafe { (*me).wake_at.store(apic::now_us().saturating_add(timeout_us), Ordering::SeqCst) };
        waiters.push((key, TaskPtr(me)));
    }
    let next = next_ready().unwrap_or(IDLE[index].load(Ordering::SeqCst));
    switch_to(next, State::Sleeping);
    // Woken, or the time is up: no longer waiting.
    let mut waiters = WAITERS.lock();
    if let Some(i) = waiters.iter().position(|(_, t)| t.0 == me) {
        waiters.remove(i);
    }
}

/// Wake one task blocked on `word` (the one waiting longest), or all.
/// (Tasks whose wait timed out are no longer listed: the wake goes to
/// one still waiting.)
pub fn wake(word: &core::sync::atomic::AtomicU32, all: bool) {
    let key = word as *const _ as usize;
    let mut woke = 0usize;
    {
        let mut waiters = WAITERS.lock();
        if waiters.is_empty() {
            return;
        }
        waiters.retain(|&(k, t)| {
            if k == key && (all || woke == 0) {
                unsafe { (*t.0).wake_at.store(0, Ordering::SeqCst) };
                woke += 1;
                false
            } else {
                true
            }
        });
    }
    if woke > 0 {
        wake_sleepers();
        // A halted CPU for each task woken (the draw's helpers, #164),
        // rather than one now and the rest at their next timer tick.
        wake_halted_cpus(woke);
    }
}

/// One task an interrupt handler wakes (#1768: the network task, woken by
/// its card). Without a lock: the handler may have interrupted a holder
/// of the scheduler's locks on its own CPU. The wake makes the sleeping
/// task due at once; whichever CPU next looks at the sleepers (the one
/// the interrupt brought out of its halt, any idle CPU at its next timer
/// tick, any task switch) runs it.
pub struct Waker {
    task: AtomicPtr<Task>,
    pending: core::sync::atomic::AtomicBool,
}

impl Waker {
    pub const fn new() -> Self {
        Self { task: AtomicPtr::new(core::ptr::null_mut()), pending: core::sync::atomic::AtomicBool::new(false) }
    }

    /// From an interrupt handler: the task sleeping in `sleep` wakes (or,
    /// running now, does not sleep next time).
    pub fn wake(&self) {
        self.pending.store(true, Ordering::SeqCst);
        let task = self.task.load(Ordering::SeqCst);
        if !task.is_null() {
            // SAFETY: the task that sleeps here is one that never ends
            // (`sleep`'s rule).
            unsafe { (*task).wake_at.store(0, Ordering::SeqCst) };
            // A CPU on its way to halt looks at the sleepers once more.
            DUE.mark();
        }
    }

    /// Sleep up to `us` microseconds unless woken since the last sleep;
    /// whether woken. Only ever called by one task, which never ends.
    pub fn sleep(&self, us: u64) -> bool {
        let index = cpu();
        let me = CURRENT[index].load(Ordering::SeqCst);
        if me.is_null() || me == IDLE[index].load(Ordering::SeqCst) {
            sleep_us(us);
            return self.pending.swap(false, Ordering::SeqCst);
        }
        self.task.store(me, Ordering::SeqCst);
        // The deadline first, then the look: a wake after the look comes
        // after the deadline too, and its "at once" stays.
        unsafe { (*me).wake_at.store(apic::now_us().saturating_add(us), Ordering::SeqCst) };
        if !self.pending.load(Ordering::SeqCst) {
            let next = next_ready().unwrap_or(IDLE[index].load(Ordering::SeqCst));
            switch_to(next, State::Sleeping);
        }
        // (Not asleep here any more: a wake now must not cut short a sleep
        // of the task's elsewhere, a USB port's reset time.)
        self.task.store(core::ptr::null_mut(), Ordering::SeqCst);
        self.pending.swap(false, Ordering::SeqCst)
    }
}

/// Tasks made due without the scheduler's locks (`Waker::wake`) are ready
/// now: the next switch on any CPU may run them. Not from an interrupt
/// handler (it takes the locks).
pub fn ready_the_due() {
    wake_sleepers();
}

/// Tasks woken by time: no longer waiting on a word (a wake must go to
/// one still waiting).
fn forget_waits(tasks: &[TaskPtr]) {
    let mut waiters = WAITERS.lock();
    if waiters.is_empty() {
        return;
    }
    waiters.retain(|(_, t)| !tasks.iter().any(|w| w.0 == t.0));
}

/// Tasks became ready: halted CPUs (up to `tasks` of them) should take
/// them now rather than at their next timer interrupt. (After the tasks
/// are in the queue: `halted_cpus`.)
fn wake_halted_cpus(tasks: usize) {
    // (With threads kept to some CPUs, all of them: which ones may run
    // the tasks each finds out by looking.)
    let tasks = if MASKED.load(Ordering::SeqCst) == 0 { tasks } else { MAX_CPUS };
    HALTED.wake(cpu(), tasks, apic::wake_cpu);
}

/// A sleeping task was made due without the scheduler's locks
/// (`Waker::wake`, #2272): another halted CPU, if there is one, is woken
/// to run it now rather than at its next timer interrupt, if `wakes` says
/// so, told whether this CPU is itself halted. Takes no lock (an interrupt
/// handler may call it; `wakes` says when sending from one is safe).
pub fn wake_halted(wakes: impl FnOnce(bool) -> bool) {
    let me = cpu();
    if wakes(HALTED.contains(me)) {
        HALTED.wake(me, 1, apic::wake_cpu);
    }
}

/// Give the running task up for good (#349): it never runs again, and
/// nothing below it is dropped. It and its stack are freed only when
/// `free_when_stopped` names it (#364: every thread of its process has
/// stopped), else kept (anything there may be pointed at still).
pub fn abandon() -> ! {
    let index = cpu();
    let next = next_ready().unwrap_or(IDLE[index].load(Ordering::SeqCst));
    switch_to(next, State::Abandoned);
    unreachable!("an abandoned task ran again")
}

/// End the running task.
pub fn exit() -> ! {
    let index = cpu();
    let next = next_ready().unwrap_or(IDLE[index].load(Ordering::SeqCst));
    switch_to(next, State::Dead);
    unreachable!("a dead task ran again")
}

/// Every sleeper due is ready when this returns, also one another CPU was
/// just taking off the list: the list stays locked until they are in the
/// queue. (Else a waker that found its task gone from the list could send
/// its wake before the task was in the queue, and the CPU it woke would
/// find nothing and halt again.)
///
/// How many it made ready. They go ahead of the tasks turned out with work
/// left (`ready_queue`); and the earliest time among those still asleep is
/// left for the timer ticks (`sleep_due`), written last: a tick that reads
/// a time not yet passed finds the due ones in the queue.
fn wake_sleepers() -> usize {
    DUE.take();
    let now = apic::now_us();
    let mut sleeping = SLEEPING.lock();
    if sleeping.is_empty() {
        EARLIEST.set(None);
        return 0;
    }
    let mut woken = Vec::new();
    let mut earliest = None;
    sleeping.retain(|t| {
        let at = unsafe { (*t.0).wake_at.load(Ordering::SeqCst) };
        let due = at <= now;
        if due {
            woken.push(*t);
            // (Woken by time, not by an event: how late.)
            if at != 0 {
                crate::latency::SLEEP_LATE.add(now - at);
            }
        } else {
            earliest = Some(earliest.map_or(at, |e: u64| e.min(at)));
        }
        !due
    });
    if !woken.is_empty() {
        forget_waits(&woken);
        let mut ready = READY.lock();
        for t in &woken {
            unsafe { (*t.0).state = State::Ready };
            queue(&mut ready, t.0, true);
        }
    }
    EARLIEST.set(earliest);
    woken.len()
}

/// What a CPU does when no task wants it: wake sleepers, run what is
/// ready, else halt until the next interrupt (the timer, 1000 times a
/// second, or another CPU).
pub fn idle_loop() -> ! {
    let me = cpu();
    loop {
        wake_sleepers();
        match next_ready() {
            Some(next) => switch_to(next, State::Running),
            None => {
                // Halted (until an interrupt), and known to be: a CPU that
                // readies a task wakes it. Interrupts stay off from the last
                // look at the queue to the halt, so a wake is not missed.
                crate::arch::disable_interrupts();
                HALTED.halt(
                    me,
                    || others_ready() || DUE.pending(),
                    |work| {
                        if work {
                            crate::arch::enable_interrupts();
                        } else {
                            crate::arch::wait_for_interrupt();
                        }
                    },
                );
            }
        }
    }
}
