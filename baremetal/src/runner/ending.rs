//! How a process ends: its crash shown, a process given up (contained), its threads stopped and its exit code.

use super::*;

/// A process ended (`exited`: by itself, with that exit code): if an
/// exception nobody handled ended it, say so on the desktop as Windows
/// Error Reporting does (#28). Whether it did. One that exited by itself
/// with another code than the exception's went on after the report and
/// was not ended by it (#1434: DBGSTR.EXE's UnhandledExceptionFilter,
/// then exit 0, was "ended (0x0)" with a crash dialog).
pub(super) fn show_crash(pid: u32, exited: Option<u32>) -> bool {
    let crash = match exited {
        Some(code) => otw_vm::win32::werfault::take_ended_by(pid, code),
        None => otw_vm::win32::werfault::take(pid),
    };
    let Some(crash) = crash else { return false };
    let (title, text) = otw_vm::win32::werfault::dialog(&crash);
    log!("OTW kernel: process {pid:#x}: {}", text.lines().next().unwrap_or(""));
    // WER's DontShowUI, Disabled or the program's WER_FAULT_REPORTING_NO_UI:
    // the report without the dialog (#487).
    if crash.ui {
        crate::desktop::program_crashed(title, text);
    }
    true
}

/// A process ended: its exit code for those who wait for it, its handles
/// closed.
pub(super) fn finish_process(pid: u32, path: &str, ended: &Ended) {
    let code = exit_code(path, ended);
    log!("OTW kernel: process {pid:#x} is gone, its memory freed (at {} ms)", apic::now_us() / 1000);
    kobj::with(|k| {
        k.end(pid, code);
        k.close_all(pid);
    });
    otw_vm::win32::console::process_ended(pid);
    kobj::notify();
    crate::sched::current().pid = 0;
    crate::load::forget(pid);
}

/// Locks of processes other than `runner`'s (the running task's, as
/// `sched::calling` names it) that the running task holds (#365: given up,
/// it would keep them for good). Asked by the panic handler only when the
/// task holds no kernel-wide lock.
pub(crate) fn others_locks_held(runner: usize) -> u32 {
    // SAFETY: the task's runner, which lives while the call is served.
    let runner = unsafe { &*(runner as *const Runner) };
    otw_vm::kernel::lock::others_held(alloc::sync::Arc::as_ptr(&runner.lock))
}

/// End only the program whose call the running task serves: the call
/// cannot go on (`cause`: a block it needed could not be had, or OTW's
/// code serving it panicked, `panic`: `contain::panic_text`), and the
/// panic handler decided so (`otw_vm::kernel::contain`). The task is given up for good, with
/// everything on its stack (the process's lock, its state, borrowed:
/// never looked at again); the rest of the system lets the process go by
/// its process id alone. Never returns.
///
/// `runner` and `call`: the task's (`sched::calling`), which live while the
/// call is served, and stay (nothing below this task is dropped).
pub(crate) fn contain(runner: usize, call: usize, cause: otw_vm::kernel::contain::Cause, panic: &str) -> ! {
    let task = crate::sched::current();
    task.containing = true;
    let pid = task.pid;
    // SAFETY: see above.
    let runner_at = runner;
    let runner = unsafe { &*(runner as *const Runner) };
    let call = unsafe { &*(call as *const IatEntry) };
    let why = otw_vm::kernel::contain::reason(cause, &otw_vm::kernel::iat::call_name(call), panic);
    match cause {
        otw_vm::kernel::contain::Cause::Panic => log!("OTW kernel: BUG: {} (process {pid:#x}) is ended: {why}", runner.name),
        otw_vm::kernel::contain::Cause::NoMemory { .. } => log!("OTW kernel: {} (process {pid:#x}) is ended: {why}", runner.name),
    }
    pin(runner_at, pid);
    let_go(runner_at, pid, cause.exit_code(), Some(&why));
    stop_thread(pid)
}

/// End the program the running task loads (`Task::loading`), which cannot
/// go on, as [`contain`] ends one that runs (#2853: a child's start stopped
/// the kernel). No other task looks into the process yet, so nothing is to
/// be waited for: it ends by its process id, and the task, with what it had
/// loaded, is given up for good. The last resort: a block sized by the
/// program's file that cannot be had ends the start in good order
/// (`StartError::NoMemory`), everything given back. Never returns.
pub(crate) fn contain_loading(cause: otw_vm::kernel::contain::Cause, panic: &str) -> ! {
    let task = crate::sched::current();
    task.containing = true;
    let pid = core::mem::take(&mut task.pid);
    let why = otw_vm::kernel::contain::reason(cause, "its start", panic);
    log!("OTW kernel: process {pid:#x} is ended as it is loaded: {why}");
    crate::desktop::notify(String::from("Application Error"), format!("A program could not be started: {why}."));
    otw_vm::win32::spawn::ended_pid(pid, cause.exit_code(), None);
    crate::load::forget(pid);
    crate::sched::abandon()
}

/// Give process `pid` up (`contain`, `watch_ending`), its runner at
/// `runner_at`: its lock is abandoned, so its threads stop where they
/// next come for it (in the kernel already, or back from program code:
/// woken on their CPUs), and those running OTW's code where the timer
/// finds them holding nothing others need (#572); the desktop and status
/// reports, looking, get nothing. Its runner stays until the last of its
/// threads has stopped (`free_gone`). Done by the watch with the list of
/// runners held, so that a process ending meanwhile cannot drop its
/// runner unseen (`run_process` looks under the same lock).
fn pin(runner_at: usize, pid: u32) {
    // SAFETY: the caller's (a runner listed, or the running task's).
    let runner = unsafe { &*(runner_at as *const Runner) };
    runner.ended_flag.store(true, core::sync::atomic::Ordering::Release);
    // (Listed first: a thread that finds the lock abandoned looks here.)
    ABANDONED.lock().push(Gone { pid, runner: runner_at, stopped: Vec::new() });
    GIVEN_UP.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
    if !STOPPING.add(pid, runner_at) {
        log!("OTW kernel: process {pid:#x}'s threads stop only where they come for its lock: {} processes stop already", otw_vm::kernel::contain::STOPPING_SLOTS);
    }
    runner.lock.abandon();
    let me = apic::cpu_index();
    for index in (0..apic::cpu_count()).filter(|&i| i != me) {
        apic::wake_cpu(index);
    }
}

/// The rest of giving process `pid` up (after `pin`): the rest of the
/// system lets it go by its process id alone, with exit code `code`
/// (`why`: for the desktop's notice, if there is one).
fn let_go(runner_at: usize, pid: u32, code: u32, why: Option<&str>) {
    // SAFETY: pinned: the runner lives until its threads have stopped.
    let runner = unsafe { &*(runner_at as *const Runner) };
    RUNNERS.lock().unwrap().retain(|&r| r != runner_at);
    crate::desktop::program_gone(&runner.lock, &runner.name, why);
    otw_vm::win32::spawn::ended_pid(pid, code, None);
    crate::load::forget(pid);
    // Its threads asleep come back, to stop at the lock (#364).
    crate::sched::wake_process(pid);
    // Its memory goes once the last of its threads has stopped (#364):
    // until then they may run in it.
    if runner.threads.give_up() {
        free_gone(pid);
    }
}

/// The processes given up whose threads stop where the timer finds them
/// in OTW's code (#572).
static STOPPING: otw_vm::kernel::contain::Stopping = otw_vm::kernel::contain::Stopping::new();

/// From an interrupt that came while the running task ran the kernel's
/// own code, with the stack pointer `sp` and interrupts on or not there:
/// whether the task stops instead of going on (#572), a thread of a
/// process given up looping inside one of OTW's calls that never waits
/// nor looks whether its process ends. The interrupt then returns into
/// [`stop_interrupted`], and the task is marked as giving its process up
/// (`Task::containing`). Looks at nothing that takes a lock.
pub(crate) fn stops_where_interrupted(sp: u64, interrupts_on: bool) -> bool {
    if !STOPPING.any() {
        return false;
    }
    let Some((pid, locks_held, containing, on_own_stack)) = crate::sched::interrupted(sp) else { return false };
    let interrupted = otw_vm::kernel::contain::Interrupted {
        pid,
        stopping: STOPPING.runner_of(pid).is_some(),
        on_own_stack,
        locks_held,
        heap_busy: crate::heap_busy(),
        interrupts_on,
        containing,
    };
    let stops = otw_vm::kernel::contain::stops_where_interrupted(&interrupted);
    if stops {
        // On its way to the stop: never stopped again there (the next
        // tick would find it in `stop_interrupted` and start it anew).
        crate::sched::current().containing = true;
    }
    stops
}

/// Where a task the timer stopped in OTW's code goes
/// ([`stops_where_interrupted`]): on its own stack below the frames of
/// the code it was running, which never runs on (nothing of it is
/// dropped: what it held was its process's alone, as for `contain`).
pub(crate) extern "C" fn stop_interrupted() -> ! {
    let task = crate::sched::current();
    let pid = task.pid;
    let call = if task.call == 0 { String::from("OTW's code") } else { otw_vm::kernel::iat::call_name(unsafe { &*(task.call as *const IatEntry) }) };
    // (A task of a program holds only its own process's lock on bare
    // metal: programs started by a call run as tasks of their own.)
    if let Some(runner) = STOPPING.runner_of(pid) {
        let others = others_locks_held(runner);
        if others != 0 {
            log!("OTW kernel: BUG: a thread of process {pid:#x} stopped holding {others} other processes' locks");
        }
    }
    log!("OTW kernel: a thread of process {pid:#x} (task {}) stops in {call}: the process was ended", task.id);
    stop_thread(pid)
}

/// Every so often, a look at the processes that end (another process or
/// End task ended them, their user logged off, or they exit) but still
/// keep their lock busy after [`otw_vm::kernel::contain::ENDING_GRACE_US`]
/// (#572): a thread looping inside one of OTW's calls that never waits
/// nor looks whether its process ends (`sync::ending`) never comes back
/// for its lock, and the process never went (its CPU, its memory, its
/// entry in Task Manager). Such a process is given up as `contain` gives
/// one up, and the looping thread stops where the timer next finds it.
pub fn start_watch() {
    crate::sched::spawn(|| {
        // Ended from outside, and exiting of themselves.
        let mut ended = otw_vm::kernel::contain::Ending::new(otw_vm::kernel::contain::ENDING_GRACE_US);
        let mut exiting = otw_vm::kernel::contain::Ending::new(otw_vm::kernel::contain::EXITING_GRACE_US);
        // Whose lock a thread TerminateThread ended keeps in a call (#582):
        // a call may hold it a while as it ends, so only far longer counts.
        let mut stuck = otw_vm::kernel::contain::Ending::new(otw_vm::kernel::contain::EXITING_GRACE_US);
        loop {
            crate::sched::sleep_us(50_000);
            watch_ending(&mut ended, &mut exiting, &mut stuck);
        }
    });
}

fn watch_ending(ended: &mut otw_vm::kernel::contain::Ending, exiting: &mut otw_vm::kernel::contain::Ending, stuck: &mut otw_vm::kernel::contain::Ending) {
    // Seen without their locks (the process table looked at with the list
    // of runners given back): whether each exits (or a thread of it asked
    // to, #583), and the code TerminateThread gave the thread that holds
    // its lock, if it did (#582).
    let listed: Vec<(u32, bool, Option<u32>)> = {
        let runners = RUNNERS.lock().unwrap();
        runners
            .iter()
            .map(|&r| unsafe { &*(r as *const Runner) })
            .filter(|r| r.pid != 0 && !r.lock.abandoned())
            .map(|r| {
                let flagged = r.ended_flag.load(core::sync::atomic::Ordering::Acquire) || r.exit_asked.load(core::sync::atomic::Ordering::Acquire);
                (r.pid, flagged, holder_terminated(r))
            })
            .collect()
    };
    let (mut seen_ended, mut seen_exiting, mut seen_stuck) = (Vec::new(), Vec::new(), Vec::new());
    for (pid, flagged, terminated) in listed {
        if kobj::terminated(pid) {
            seen_ended.push(pid);
        } else if flagged {
            seen_exiting.push(pid);
        } else if terminated.is_some() {
            seen_stuck.push(pid);
        }
    }
    let now = apic::now_us();
    let mut overdue = ended.overdue(now, &seen_ended);
    overdue.extend(exiting.overdue(now, &seen_exiting));
    overdue.extend(stuck.overdue(now, &seen_stuck));
    for pid in overdue {
        let runners = RUNNERS.lock().unwrap();
        let Some(&runner_at) = runners.iter().find(|&&r| unsafe { &*(r as *const Runner) }.pid == pid) else { continue };
        let runner = unsafe { &*(runner_at as *const Runner) };
        let holder = match otw_vm::kernel::lock::Hold::look_within(&runner.lock, core::time::Duration::from_millis(50)) {
            // It gives its lock up: it ends the usual way.
            otw_vm::kernel::lock::Seen::Got(_) | otw_vm::kernel::lock::Seen::Gone => {
                ended.forget(pid);
                exiting.forget(pid);
                stuck.forget(pid);
                continue;
            }
            otw_vm::kernel::lock::Seen::Busy => runner.lock.holder(),
        };
        let call = holder.and_then(|h| crate::sched::describe(h.as_u64())).filter(|d| d.call != 0).map(|d| otw_vm::kernel::iat::call_name(unsafe { &*(d.call as *const IatEntry) }));
        let terminated = kobj::terminated(pid);
        let exits = runner.ended_flag.load(core::sync::atomic::Ordering::Acquire) || runner.exit_asked.load(core::sync::atomic::Ordering::Acquire);
        // A thread TerminateThread ended that keeps its process's lock in
        // a call for good (#582): the process, whose state the call has
        // in hand, cannot go on without it; it ends with the thread's code.
        let thread_code = (!terminated && !exits).then(|| holder_terminated(runner)).flatten();
        let code = kobj::exit_code(pid).or(thread_code).unwrap_or(runner.exit.load(core::sync::atomic::Ordering::Acquire));
        let how = if terminated {
            "it was ended"
        } else if thread_code.is_some() {
            "a thread of it was ended (TerminateThread)"
        } else {
            "it exits"
        };
        let why = alloc::format!("{how}, but kept its lock in {} for good", call.as_deref().unwrap_or("OTW's code"));
        let since = ended.since(pid).or_else(|| exiting.since(pid)).map_or(0, |since| apic::now_us().saturating_sub(since) / 1000);
        log!("OTW kernel: {} (process {pid:#x}) is given up {since} ms after it began to end: {why} (its lock is {})", runner.name, runner.lock.holder_said());
        pin(runner_at, pid);
        drop(runners);
        // Ended by the user or another program: it ends as asked, with no
        // notice. Exiting of itself, it did not end as it should have.
        let_go(runner_at, pid, code, (!terminated).then_some(why.as_str()));
        ended.forget(pid);
        exiting.forget(pid);
        stuck.forget(pid);
    }
}

/// The exit code TerminateThread gave the thread whose task holds
/// `runner`'s lock, if it did (#582): a thread ended that way but still
/// in a call. Looked at without the lock.
fn holder_terminated(runner: &Runner) -> Option<u32> {
    if !otw_vm::kernel::terminate::any() {
        return None;
    }
    let holder = runner.lock.holder()?;
    let thread = crate::sched::describe(holder.as_u64())?.thread;
    (thread != 0).then(|| otw_vm::kernel::terminate::code_of(thread)).flatten()
}

/// A process given up (`contain`): its threads that have stopped so far,
/// and its runner (on its first thread's stack; 0 once its memory went).
pub(super) struct Gone {
    pub(super) pid: u32,
    pub(super) runner: usize,
    /// The tasks given up so far (their stacks go with its memory).
    stopped: Vec<u64>,
}

/// The processes given up (`contain`): a task of one of them that finds
/// its lock abandoned is given up too.
pub(super) static ABANDONED: crate::sync::SpinLock<Vec<Gone>> = crate::sync::SpinLock::new(Vec::new());
/// How many processes were given up (`ABANDONED`'s length, never less):
/// while none was, a wait's end looks no further (`after_wait`).
static GIVEN_UP: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// The running task is back from a wait (a `Condvar`'s, the library's
/// locks of the wait given back): a thread of a process given up stops
/// here for good (#371). Woken when its process was given up
/// (`sched::wake_process`), a thread in a wait with no time limit would
/// otherwise wait again for what only the given-up thread would have
/// done, never reaching its process's lock to stop there; the process's
/// memory would never go (`contain::Threads`).
pub(crate) fn after_wait() {
    if GIVEN_UP.load(core::sync::atomic::Ordering::SeqCst) == 0 {
        return;
    }
    let (pid, locks_held, containing, id) = match crate::sched::stopped_task() {
        Some((_, _, pid, locks, containing)) if pid != 0 => (pid, locks, containing, crate::sched::current_id()),
        _ => return,
    };
    let given_up = ABANDONED.lock().iter().any(|g| g.pid == pid);
    let woken = otw_vm::kernel::contain::Woken { pid, given_up, locks_held, interrupts_on: crate::arch::interrupts_enabled(), containing };
    if otw_vm::kernel::contain::stops_after_wake(&woken) {
        log!("OTW kernel: a thread of process {pid:#x} (task {id}) stops after its wait: the process was ended");
        stop_thread(pid);
    }
}

/// The running task, a thread of process `pid` that was given up, stops
/// for good (#349); the last of its threads to stop frees the process's
/// memory (#364).
pub(super) fn stop_thread(pid: u32) -> ! {
    let task = crate::sched::current();
    // Off the program's tables before it counts as stopped: once the last
    // has, no CPU has them.
    Arch::clear_thread_block();
    let id = task.id;
    task.pid = 0;
    task.call = 0;
    task.runner = 0;
    // (TerminateThread's mark on its thread, if any, goes with it: #582.)
    otw_vm::kernel::terminate::forget(core::mem::take(&mut task.thread));
    let runner = {
        let mut gone = ABANDONED.lock();
        let Some(gone) = gone.iter_mut().find(|g| g.pid == pid) else { crate::fatal("a thread of a process given up that was never given up") };
        gone.stopped.push(id);
        gone.runner
    };
    // SAFETY: the runner lives (on its first thread's stack) until the
    // last thread has stopped: this one has not yet.
    if runner != 0 && unsafe { &*(runner as *const Runner) }.threads.stopped() {
        free_gone(pid);
    }
    crate::sched::abandon()
}

/// Every thread of process `pid`, given up, has stopped (#364): its
/// address space goes, its sections, its runner with everything it holds
/// (#370: the loaded program, the per-thread maps, its Win32 state), and
/// (once each is switched away from) its given-up tasks with their stacks.
/// What the rest of the system kept of it went when it was given up
/// (`spawn::ended_pid`): what is freed here was the process's alone.
pub(super) fn free_gone(pid: u32) {
    STOPPING.remove(pid);
    let (runner, tasks) = {
        let mut gone = ABANDONED.lock();
        let Some(gone) = gone.iter_mut().find(|g| g.pid == pid) else { return };
        (core::mem::replace(&mut gone.runner, 0), core::mem::take(&mut gone.stopped))
    };
    if runner == 0 {
        return;
    }
    let runner_at = runner;
    // SAFETY: as in `stop_thread`; no thread of the process runs, and none
    // was left on its tables.
    let runner = unsafe { &*(runner as *const Runner) };
    let frames = unsafe { runner.space.release() };
    // The sections it mapped (shared with others: those keep theirs);
    // one borrowed on a given-up stack stays.
    let mut sections = 0;
    if let Ok(mut shared) = runner.shared.try_borrow_mut() {
        sections += shared.len();
        shared.clear();
    }
    if let Ok(mut shared) = runner.shared_pages.try_borrow_mut() {
        sections += shared.len();
        shared.clear();
    }
    log!(
        "OTW kernel: process {pid:#x}'s memory is freed: {} KiB of pages and tables, {sections} sections; {} given-up threads (heap: {} KiB free)",
        frames * 4,
        tasks.len(),
        crate::memory().1 >> 10
    );
    // The runner lives on its first thread's stack, which is never
    // unwound (#370): it is dropped in its place, as unwinding would
    // have, and nothing looks at it again (it left `RUNNERS`, the
    // desktop and this list when the process was given up; its threads
    // have stopped). Its space, emptied above, gives back its root.
    let state = Rc::downgrade(&runner.state);
    let before = crate::memory().1;
    // SAFETY: see above; `runner` is not used after this.
    unsafe { core::ptr::drop_in_place(runner_at as *mut Runner) };
    // A handle to the state still held on a stopped thread's stack (a
    // call in the middle of a service keeps one) would keep it: emptied.
    // SAFETY: every thread of the process has stopped.
    let left = unsafe { otw_vm::win32::spawn::free_left(&state) };
    log!(
        "OTW kernel: process {pid:#x}'s runner and Win32 state are freed ({left:?}): {} KiB (heap: {} KiB free)",
        crate::memory().1.saturating_sub(before) >> 10,
        crate::memory().1 >> 10
    );
    crate::sched::free_when_stopped(&tasks);
}

/// A thread found its process's lock abandoned (`BigLock::abandon`): one
/// of the process's goes no further. Anything else (the desktop, another
/// program) must never wait for a lock that can be abandoned: the kernel
/// stops, saying so.
pub(crate) fn on_abandoned_lock() {
    let task = crate::sched::current();
    let pid = task.pid;
    if pid != 0 && ABANDONED.lock().iter().any(|g| g.pid == pid) {
        log!("OTW kernel: a thread of process {pid:#x} (task {}) stops: the process was ended", task.id);
        stop_thread(pid);
    }
    crate::fatal(&format!("task {} (process {pid:#x}) waited for the lock of a process that was ended", task.id))
}

/// The exit code of a process that ended so; for one that could not start
/// because a DLL it needs is missing, the message Windows shows.
pub(super) fn exit_code(path: &str, ended: &Ended) -> u32 {
    match ended {
        Ended::Exited(code) | Ended::Terminated(code) | Ended::Crashed(code) => *code,
        Ended::Failed(_) => 0xC000_0005,
        Ended::Missing(missing) => {
            let program = path.rsplit('\\').next().unwrap_or(path);
            log!("OTW kernel: {program}: {missing}");
            crate::desktop::notify(missing.caption(program), missing.text());
            missing.status()
        }
    }
}
