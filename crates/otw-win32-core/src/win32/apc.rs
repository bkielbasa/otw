//! Asynchronous procedure calls of waitable timers: a timer set with a
//! completion routine (`SetWaitableTimer(timer, due, period, routine,
//! argument, resume)`) queues a call of the routine to the thread that set
//! it each time it comes due. The thread makes the call only when it waits
//! alertably (`SleepEx(.., TRUE)`, `WaitForSingleObjectEx(.., TRUE)`,
//! `WaitForMultipleObjectsEx(.., TRUE)`, `MsgWaitForMultipleObjectsEx(..,
//! MWMO_ALERTABLE)`); the wait then ends with `WAIT_IO_COMPLETION`.
//!
//! Mozilla's NSIS WebBrowser plug-in (Firefox's stub installer) runs the
//! whole installation from such timers while its page is shown: each
//! routine runs a part of the NSIS script (start the download, look at
//! its progress, start the full installer, ...).
//!
//! As on Windows, a call not yet made is not queued again: a periodic
//! timer whose thread did not wait alertably for several periods calls its
//! routine once, then goes on from the next period.
//!
//! `QueueUserAPC(routine, thread, data)` queues a call of its own to a
//! thread, `routine(data)`, made the same way: on the thread's next
//! alertable wait, in the order they were queued, before the timers' due
//! calls (#309).
//!
//! As Windows delivers user APCs on the way out of the wait, so does OTW
//! (#314): the wait ends with `WAIT_IO_COMPLETION` and, once the call that
//! waited is done ([`deliver`], from the subsystem's entry point), the
//! thread goes on in the first routine as its own code (`own_code::enter`),
//! with a built-in return address (`OTW_ApcReturn`) that makes the next
//! call, or returns to the wait's caller with the wait's result and its
//! registers as they were when it called (its stack arguments removed, in
//! a 32-bit process). Made from inside the wait (a nested call into the
//! program), a routine that waited for a thread below it on the host
//! stack could not come off the CPU (#231, #245). Where the runner cannot
//! say where the thread is, the calls are made from inside the wait as
//! before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet, VecDeque};

use crate::kernel::memory::{FullRegisters, Resume};
use crate::win32::{own_code, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// The return address of a routine made on the way out of a wait.
pub const APC_RETURN: &str = "OTW_ApcReturn";

/// `WAIT_IO_COMPLETION`: an alertable wait ended to make calls.
pub const WAIT_IO_COMPLETION: u32 = 0xC0;

/// The timer a completion routine belongs to: the routine is the timer
/// object's, not its handle's (#330). A timer the process keeps to itself
/// has one handle, its number; a shared one (`kobj`: named, inherited,
/// or duplicated, #306) is known by its object, whichever handle set it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TimerKey {
    /// This process's own timer, by its one handle.
    Own(u32),
    /// A shared timer, by its `kobj` object.
    Shared(u64),
}

/// A timer's completion routine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerApc {
    /// The thread that set the timer, which makes the calls.
    pub thread: u32,
    pub routine: u64,
    pub argument: u64,
    /// When the next call is due (VM ticks, milliseconds).
    pub next: u64,
    /// Milliseconds between calls; 0 for one call.
    pub period: u64,
    /// A shared timer's setting this routine came with (`kobj`'s
    /// `timer_setting`): setting or cancelling the timer again, through
    /// any handle in any process, ends it, as on Windows a timer has one
    /// routine. 0 for a timer of the process's own.
    pub setting: u64,
}

/// A call to make now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Due {
    pub routine: u64,
    pub argument: u64,
    /// Queued by QueueUserAPC: `routine(argument)`, a PAPCFUNC (a timer's
    /// routine also gets the time).
    pub queued: bool,
    /// Queued by NtQueueApcThread: its second and third arguments
    /// (`routine(argument, second, third)`).
    pub native: Option<[u64; 2]>,
    /// An I/O completion routine's fourth argument (WinSock's dwFlags,
    /// #1530): `routine(argument, second, third, fourth)`.
    pub fourth: Option<u64>,
}

/// A call QueueUserAPC queued to a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Queued {
    thread: u32,
    routine: u64,
    argument: u64,
    native: Option<[u64; 2]>,
    fourth: Option<u64>,
}

/// The timers of a process that have completion routines, and the calls
/// queued to its threads.
#[derive(Debug, Default)]
pub struct Apcs {
    timers: HashMap<TimerKey, TimerApc>,
    queued: VecDeque<Queued>,
    /// Threads whose alertable wait ended for calls to make on its way out,
    /// and the last error the call sets after them, if it does.
    alerted: HashMap<u32, Option<u32>>,
    /// Threads whose running call ends in a special call (`make_now`).
    specials: HashMap<u32, Special>,
    /// The waits whose calls a thread is making, innermost last (a routine
    /// may wait alertably itself).
    delivering: HashMap<u32, Vec<Delivery>>,
    /// Threads NtAlertThread alerted, not yet taken by an alertable wait
    /// or NtTestAlert (#1412).
    alerts: HashSet<u32>,
}

/// An alertable wait whose calls are being made on its way out.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Delivery {
    /// The calls due then are made (one due meanwhile waits for the next
    /// alertable wait).
    now: u64,
    /// The stack pointer at the wait's call (its return address there):
    /// the routines run below it.
    sp: u64,
    /// The registers its caller gets back.
    back: Back,
    /// The last error the call sets once they are made (#2493).
    error: Option<u32>,
    /// A special call (`make_now`) still to make: only that one, the
    /// thread's others wait for its next alertable wait.
    special: Option<Special>,
}

/// A call made where the thread is, on the way out of the system call it
/// is in (#2260, #2615).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Special {
    /// `routine(args)` still to make, then `after` (`*(at) = ptr`) before
    /// the system call returns.
    Due { routine: u64, args: Vec<u64>, after: Option<(u64, u64)> },
    Made { after: Option<(u64, u64)> },
}

/// How a wait returns to its caller.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Back {
    /// A 64-bit or ARM64 thread's registers.
    Full(FullRegisters),
    /// A 32-bit thread's.
    Narrow(Resume),
}

impl Apcs {
    /// QueueUserAPC: `routine(argument)` on `thread`'s next alertable wait.
    pub fn queue(&mut self, thread: u32, routine: u64, argument: u64) {
        self.queued.push_back(Queued { thread, routine, argument, native: None, fourth: None });
    }

    /// NtQueueApcThread: `routine(first, second, third)` on `thread`'s next
    /// alertable wait, in turn with QueueUserAPC's.
    pub fn queue_native(&mut self, thread: u32, routine: u64, [first, second, third]: [u64; 3]) {
        self.queued.push_back(Queued { thread, routine, argument: first, native: Some([second, third]), fourth: None });
    }

    /// An I/O completion routine (#1530): `routine(args...)` on `thread`'s
    /// next alertable wait, in turn with QueueUserAPC's: ReadFileEx's
    /// three arguments, WinSock's four.
    pub fn queue_routine(&mut self, thread: u32, routine: u64, args: &[u64]) {
        let arg = |i: usize| args.get(i).copied().unwrap_or(0);
        let fourth = (args.len() > 3).then(|| arg(3));
        self.queued.push_back(Queued { thread, routine, argument: arg(0), native: Some([arg(1), arg(2)]), fourth });
    }

    /// The calls queued to `thread`, in order: each routine and its
    /// arguments (what a test looks at before an alertable wait makes them).
    pub fn queued_to(&self, thread: u32) -> Vec<(u64, Vec<u64>)> {
        let calls = self.queued.iter().filter(|call| call.thread == thread);
        calls
            .map(|call| {
                let due = Due { routine: call.routine, argument: call.argument, queued: true, native: call.native, fourth: call.fourth };
                (call.routine, arguments(&due))
            })
            .collect()
    }

    /// The thread ended: the calls queued to it are never made.
    pub fn forget_thread(&mut self, thread: u32) {
        self.queued.retain(|call| call.thread != thread);
        self.alerted.remove(&thread);
        self.specials.remove(&thread);
        self.delivering.remove(&thread);
        self.alerts.remove(&thread);
    }

    /// NtAlertThread: kept until the thread's next alertable wait or
    /// NtTestAlert (one, however often alerted).
    pub fn alert(&mut self, thread: u32) {
        self.alerts.insert(thread);
    }

    /// Whether `thread` was alerted, the alert taken.
    pub fn take_alert(&mut self, thread: u32) -> bool {
        self.alerts.remove(&thread)
    }

    /// `SetWaitableTimer` with a routine (by `thread`, due in `delay` ms
    /// from `now`), or without one (`routine` 0: no more calls); a shared
    /// timer's `setting` after this set (0 for one of the process's own).
    #[allow(clippy::too_many_arguments)]
    pub fn set(&mut self, timer: TimerKey, setting: u64, thread: u32, routine: u64, argument: u64, now: u64, delay: u64, period: u64) {
        if routine == 0 {
            self.timers.remove(&timer);
            return;
        }
        self.timers.insert(timer, TimerApc { thread, routine, argument, next: now + delay, period, setting });
    }

    /// `CancelWaitableTimer`: no more calls.
    pub fn cancel(&mut self, timer: TimerKey) {
        self.timers.remove(&timer);
    }

    /// The process's own timer `from` became shared (`to`, at `setting`):
    /// its routine goes with it.
    pub fn rekey(&mut self, from: TimerKey, to: TimerKey, setting: u64) {
        if let Some(mut apc) = self.timers.remove(&from) {
            apc.setting = setting;
            self.timers.insert(to, apc);
        }
    }

    /// Whether any routine belongs to a shared timer.
    pub fn any_shared(&self) -> bool {
        self.timers.keys().any(|key| matches!(key, TimerKey::Shared(_)))
    }

    /// Forget the routines whose timers are gone or were set again
    /// elsewhere (`live(timer, setting)` says which are still theirs): a
    /// closed timer makes no more calls.
    pub fn forget_closed(&mut self, live: impl Fn(TimerKey, u64) -> bool) {
        self.timers.retain(|&timer, apc| live(timer, apc.setting));
    }

    /// The next call `thread` has to make, if it is due at `now`, taken
    /// (the timer's next one set, if periodic). The earliest due first.
    pub fn take_due(&mut self, thread: u32, now: u64) -> Option<Due> {
        // Queued calls first, in the order they were queued.
        if let Some(index) = self.queued.iter().position(|call| call.thread == thread) {
            let call = self.queued.remove(index)?;
            return Some(Due { routine: call.routine, argument: call.argument, queued: true, native: call.native, fourth: call.fourth });
        }
        let (&timer, _) = self
            .timers
            .iter()
            .filter(|(_, apc)| apc.thread == thread && apc.next <= now)
            .min_by_key(|(timer, apc)| (apc.next, **timer))?;
        let apc = self.timers.get_mut(&timer)?;
        let due = Due { routine: apc.routine, argument: apc.argument, queued: false, native: None, fourth: None };
        if apc.period == 0 {
            self.timers.remove(&timer);
        } else {
            // Missed periods are not made up for.
            let missed = (now - apc.next) / apc.period;
            apc.next += (missed + 1) * apc.period;
        }
        Some(due)
    }

    /// The next call of `thread`'s innermost delivery, taken: its special
    /// one alone, or those due at `now`.
    fn take_next(&mut self, thread: u32, now: u64) -> Option<(u64, Vec<u64>)> {
        if let Some(special) = self.delivering.get_mut(&thread).and_then(|d| d.last_mut()).and_then(|d| d.special.as_mut()) {
            let after = match special {
                Special::Due { after, .. } => *after,
                Special::Made { .. } => return None,
            };
            let Special::Due { routine, args, .. } = std::mem::replace(special, Special::Made { after }) else { unreachable!() };
            return Some((routine, args));
        }
        self.take_due(thread, now).map(|due| (due.routine, arguments(&due)))
    }

    /// When `thread`'s next call is due (a queued call: at once).
    pub fn next_due(&self, thread: u32) -> Option<u64> {
        if self.queued.iter().any(|call| call.thread == thread) {
            return Some(0);
        }
        self.timers.values().filter(|apc| apc.thread == thread).map(|apc| apc.next).min()
    }

    /// Whether `thread` has a call to make at `now`.
    pub fn pending(&self, thread: u32, now: u64) -> bool {
        self.next_due(thread).is_some_and(|next| next <= now)
    }
}

/// The current time as a FILETIME (100 ns since 1601), the value Windows
/// passes the routine.
pub(crate) fn file_time_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000)
        .unwrap_or(0)
}

/// A due call's arguments: a PAPCFUNC's one, whole in a 64-bit process; a
/// timer routine's `(argument, time low, time high)`.
fn arguments(due: &Due) -> Vec<u64> {
    if let Some([second, third]) = due.native {
        return [due.argument, second, third].into_iter().chain(due.fourth).collect();
    }
    if due.queued {
        return vec![due.argument];
    }
    let time = file_time_now();
    vec![due.argument, time & 0xFFFF_FFFF, time >> 32]
}

/// Make the calls `thread` has due from here, the way an alertable wait
/// that ends for them does where the runner cannot say where the thread
/// is: `routine(argument, time low, time high)`. Returns whether any was
/// made.
pub fn run_due(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32) -> bool {
    let mut ran = false;
    // Only the calls due when the wait ended: one made meanwhile waits for
    // the next alertable wait (a routine that waits alertably itself
    // makes them there).
    let now = ctx.shared.borrow().ticks();
    crate::win32::sync::forget_closed_timers(ctx);
    loop {
        // (Not borrowed while the routine runs.)
        let next = ctx.shared.borrow_mut().sync.apcs.take_due(thread, now);
        let Some(due) = next else {
            break;
        };
        if std::env::var_os("OTW_TRACE_THREADS").is_some() {
            eprintln!("[apc] thread {thread} calls {:#x}({:#x}) from inside its wait", due.routine, due.argument);
        }
        let args = arguments(&due);
        if memory.ptr_size() == 8 {
            let _ = memory.call_guest_at(due.routine, &args);
        } else {
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            let _ = memory.call_guest(due.routine as u32, &narrow);
        }
        ran = true;
    }
    ran
}

/// The running thread's alertable wait ended for calls (`Alerted`): to be
/// made on the way out of it ([`deliver`]) where the runner can say where
/// the thread is, else from here.
pub fn alerted(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32) {
    alert_ended(ctx, memory, thread, None);
}

/// `alerted`, for a call that sets the last error to `error` as its wait
/// returned (GetOverlappedResultEx, #2493): after the calls, whatever they
/// left there. (Made from here, they are made before the caller sets it.)
pub fn alerted_with_error(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, error: u32) {
    alert_ended(ctx, memory, thread, Some(error));
}

fn alert_ended(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, error: Option<u32>) {
    if ctx.builtin_proc(APC_RETURN) != 0 && own_code::start(memory).is_some() {
        ctx.shared.borrow_mut().sync.apcs.alerted.insert(thread, error);
    } else {
        run_due(ctx, memory, thread);
    }
}

fn call_here(memory: &mut dyn GuestMemory, routine: u64, args: &[u64], after: Option<(u64, u64)>) {
    if memory.ptr_size() == 8 {
        let _ = memory.call_guest_at(routine, args);
    } else {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let _ = memory.call_guest(routine as u32, &narrow);
    }
    if let Some((at, ptr)) = after {
        let _ = memory.write_ptr_at(at, ptr);
    }
}

/// Run `routine(args)` as the calling thread's own code on the way out of
/// the call it is in, writing `after` (`*(at) = ptr`) once `routine`
/// returns and before the caller gets the call's result (#2260, #2615);
/// else, where the runner cannot say where the thread is, from here.
pub fn call_on_return(ctx: &ApiContext, memory: &mut dyn GuestMemory, routine: u64, args: &[u64], after: Option<(u64, u64)>) {
    if ctx.builtin_proc(APC_RETURN) != 0 && own_code::start(memory).is_some() {
        let thread = memory.current_thread();
        ctx.shared.borrow_mut().sync.apcs.specials.insert(thread, Special::Due { routine, args: args.to_vec(), after });
    } else {
        call_here(memory, routine, args, after);
    }
}

/// A special call of the running thread to itself (QueueUserAPC2, #2260):
/// `routine(argument)` on the way out of the call it is in, which then
/// gives its result; else, where the runner cannot say where the thread
/// is, from here.
pub fn make_now(ctx: &ApiContext, memory: &mut dyn GuestMemory, routine: u64, argument: u64) {
    call_on_return(ctx, memory, routine, &[argument], None);
}

/// The running thread's call is done, with `outcome`: if it was an
/// alertable wait that ended for calls, the thread goes on in the first of
/// them, on the way out of the wait; in its special call, if it made one.
/// (Not inlined, as `sync::asleep::land`: every call a program makes ends
/// here, and the register sets of the few that have something to do would
/// be on the kernel stack in every callback level, #2748.)
#[inline(never)]
pub fn deliver(ctx: &ApiContext, memory: &mut dyn GuestMemory, outcome: &ApiOutcome) {
    let thread = memory.current_thread();
    let special = ctx.shared.borrow_mut().sync.apcs.specials.remove(&thread);
    if let Some(Special::Due { routine, args, after }) = special {
        let value = outcome.wide.unwrap_or(u64::from(outcome.value));
        if let Some((sp, back)) = way_back(memory, value, outcome.arg_count) {
            let special = Some(Special::Due { routine, args, after });
            ctx.shared.borrow_mut().sync.apcs.delivering.entry(thread).or_default().push(Delivery { now: 0, sp, back, error: None, special });
            next_call(ctx, memory, thread);
        } else {
            call_here(memory, routine, &args, after);
        }
        return;
    }
    let alerted = ctx.shared.borrow_mut().sync.apcs.alerted.remove(&thread);
    let Some(error) = alerted else {
        return;
    };
    let value = outcome.wide.unwrap_or(u64::from(outcome.value));
    let Some((sp, back)) = way_back(memory, value, outcome.arg_count) else {
        run_due(ctx, memory, thread);
        set_error(ctx, memory, error);
        return;
    };
    let now = ctx.shared.borrow().ticks();
    ctx.shared.borrow_mut().sync.apcs.delivering.entry(thread).or_default().push(Delivery { now, sp, back, error, special: None });
    next_call(ctx, memory, thread);
}

/// The running thread's last error becomes `error`, if there is one.
fn set_error(ctx: &ApiContext, memory: &mut dyn GuestMemory, error: Option<u32>) {
    if let Some(error) = error {
        let x64 = memory.ptr_size() == 8;
        ctx.set_thread_error(memory, x64, error);
    }
}

/// `OTW_ApcReturn()`: a routine made on the way out of a wait returned.
pub fn apc_return(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let thread = memory.current_thread();
    next_call(ctx, memory, thread);
}

/// The stack pointer at the wait's call and the registers its caller gets
/// back: as at the call, the wait's result in RAX (EAX, X0), past the
/// return address (and a 32-bit wait's `slots` arguments).
fn way_back(memory: &mut dyn GuestMemory, value: u64, slots: usize) -> Option<(u64, Back)> {
    if memory.is_arm64() {
        let mut full = memory.full_registers()?;
        full.arm64_pc = full.arm64_x[30];
        full.arm64_x[0] = value;
        return Some((full.arm64_sp, Back::Full(full)));
    }
    if memory.ptr_size() == 8 {
        let mut full = memory.full_registers()?;
        let sp = full.gpr[4];
        full.rip = memory.read_u64_at(sp)?;
        full.gpr[4] = sp + 8;
        full.gpr[0] = value;
        return Some((sp, Back::Full(full)));
    }
    let r = memory.registers()?;
    let eip = memory.read_u32(r.esp)?;
    let esp = r.esp + 4 + 4 * slots as u32;
    let resume = Resume { eip, esp, ebp: r.ebp, regs: Some([value as u32, r.ebx, r.ecx, r.edx, r.esi, r.edi]), eflags: None };
    Some((u64::from(r.esp), Back::Narrow(resume)))
}

/// Go on in the thread's next due call of its innermost wait, returning to
/// `OTW_ApcReturn`; with none left, return to the wait's caller.
fn next_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32) {
    let Some(Delivery { now, sp, .. }) = ctx.shared.borrow().sync.apcs.delivering.get(&thread).and_then(|d| d.last()).cloned() else {
        return;
    };
    crate::win32::sync::forget_closed_timers(ctx);
    let back = u64::from(ctx.builtin_proc(APC_RETURN));
    loop {
        let next = ctx.shared.borrow_mut().sync.apcs.take_next(thread, now);
        let Some((routine, args)) = next else { break };
        if std::env::var_os("OTW_TRACE_THREADS").is_some() {
            eprintln!("[apc] thread {thread} goes on in {routine:#x}{args:x?}");
        }
        if own_code::enter(memory, own_code::Start { sp, end: 0 }, routine, &args, back) {
            return;
        }
        // (Not where it can go on: from here.)
        call_here(memory, routine, &args, None);
    }
    let delivery = {
        let mut shared = ctx.shared.borrow_mut();
        let stack = shared.sync.apcs.delivering.get_mut(&thread);
        let delivery = stack.and_then(Vec::pop);
        if shared.sync.apcs.delivering.get(&thread).is_some_and(Vec::is_empty) {
            shared.sync.apcs.delivering.remove(&thread);
        }
        delivery
    };
    if let Some(Special::Made { after: Some((at, ptr)) }) = delivery.as_ref().and_then(|d| d.special.as_ref()) {
        let _ = memory.write_ptr_at(*at, *ptr);
    }
    set_error(ctx, memory, delivery.as_ref().and_then(|d| d.error));
    match delivery.map(|d| d.back) {
        Some(Back::Full(full)) => memory.request_resume_full(full),
        Some(Back::Narrow(resume)) => memory.request_resume(resume),
        None => {}
    }
}

#[cfg(test)]
#[path = "apc_init_tests.rs"]
mod init_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    #[test]
    fn a_call_is_due_only_to_the_thread_that_set_the_timer_and_only_once_due() {
        let mut apcs = Apcs::default();
        apcs.set(TimerKey::Own(0x40), 0, 1, 0x1000, 7, 100, 200, 0);
        assert_eq!(apcs.take_due(1, 299), None);
        assert_eq!(apcs.take_due(2, 300), None);
        assert_eq!(apcs.next_due(1), Some(300));
        assert!(apcs.pending(1, 300));
        assert_eq!(apcs.take_due(1, 300), Some(Due { routine: 0x1000, argument: 7, queued: false, native: None, fourth: None }));
        // A one-shot timer calls once.
        assert_eq!(apcs.take_due(1, 10_000), None);
        assert_eq!(apcs.next_due(1), None);
    }

    #[test]
    fn a_periodic_timer_calls_each_period_without_making_up_missed_ones() {
        let mut apcs = Apcs::default();
        apcs.set(TimerKey::Own(0x40), 0, 1, 0x1000, 0, 0, 250, 250);
        assert!(apcs.take_due(1, 250).is_some());
        assert_eq!(apcs.next_due(1), Some(500));
        // Not waiting alertably for three periods: one call, then the next
        // period after now.
        assert!(apcs.take_due(1, 1_300).is_some());
        assert_eq!(apcs.take_due(1, 1_300), None);
        assert_eq!(apcs.next_due(1), Some(1_500));
    }

    #[test]
    fn cancelling_or_setting_without_a_routine_stops_the_calls() {
        let mut apcs = Apcs::default();
        apcs.set(TimerKey::Own(0x40), 0, 1, 0x1000, 0, 0, 10, 10);
        apcs.cancel(TimerKey::Own(0x40));
        assert_eq!(apcs.take_due(1, 100), None);
        apcs.set(TimerKey::Own(0x44), 0, 1, 0x1000, 0, 0, 10, 10);
        apcs.set(TimerKey::Own(0x44), 0, 1, 0, 0, 0, 10, 10);
        assert_eq!(apcs.take_due(1, 100), None);
    }

    #[test]
    fn a_closed_timer_makes_no_more_calls() {
        let mut apcs = Apcs::default();
        apcs.set(TimerKey::Own(0x40), 0, 1, 0x1000, 0, 0, 10, 10);
        apcs.set(TimerKey::Own(0x44), 0, 1, 0x2000, 0, 0, 10, 10);
        apcs.forget_closed(|timer, _| timer == TimerKey::Own(0x44));
        assert_eq!(apcs.take_due(1, 100).map(|d| d.routine), Some(0x2000));
        assert_eq!(apcs.take_due(1, 100), None);
    }

    /// A 32-bit thread's memory that records the guest calls made.
    #[derive(Default)]
    struct Recording {
        bytes: std::collections::BTreeMap<u32, u8>,
        calls: Vec<(u32, Vec<u32>)>,
        /// A 64-bit thread's: its calls with whole addresses.
        wide: Option<Vec<(u64, Vec<u64>)>>,
    }
    impl GuestMemory for Recording {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            self.calls.push((func, args.to_vec()));
            Some(0)
        }
        fn ptr_size(&self) -> u32 {
            if self.wide.is_some() { 8 } else { 4 }
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.wide.as_mut()?.push((func, args.to_vec()));
            Some(0)
        }
        fn current_thread(&self) -> u32 {
            1
        }
    }

    const ROUTINE: u32 = 0x1004_1622;
    const DUE: u32 = 0x500;

    /// A timer set (as the WebBrowser plug-in's CreateTimer does) with a
    /// completion routine: due `delay_100ns` from now, every `period` ms.
    fn timer_with_routine(ctx: &ApiContext, m: &mut Recording, delay_100ns: i64, period: u32) -> u32 {
        let timer = crate::win32::nt::call(ctx, m, "CreateWaitableTimerW", &[0, 0, 0]).unwrap().value;
        assert_ne!(timer, 0);
        let _ = m.write_bytes(DUE, &(-delay_100ns).to_le_bytes());
        let set = crate::win32::nt::call(ctx, m, "SetWaitableTimer", &[u64::from(timer), u64::from(DUE), u64::from(period), u64::from(ROUTINE), 0x90C, 0]);
        assert_eq!(set.unwrap().value, 1);
        timer
    }

    fn wait(ctx: &ApiContext, m: &mut Recording, name: &str, args: &[u32]) -> u32 {
        crate::win32::sync::dispatch(ctx, m, name, args).unwrap().value
    }

    /// The plug-in's message loop: MsgWaitForMultipleObjectsEx(0, NULL,
    /// 100, QS_ALLINPUT, MWMO_ALERTABLE | MWMO_INPUTAVAILABLE) ends for the
    /// timer's routine, called with its argument.
    #[test]
    fn an_alertable_message_wait_calls_the_due_routine_and_ends_with_io_completion() {
        let ctx = ApiContext::default();
        let mut m = Recording::default();
        timer_with_routine(&ctx, &mut m, 1, 200);
        assert_eq!(wait(&ctx, &mut m, "MsgWaitForMultipleObjectsEx", &[0, 0, 100, 0x4FF, 6]), WAIT_IO_COMPLETION);
        assert_eq!(m.calls.len(), 1);
        assert_eq!(m.calls[0].0, ROUTINE);
        assert_eq!(m.calls[0].1[0], 0x90C);
    }

    #[test]
    fn a_wait_that_is_not_alertable_makes_no_calls() {
        let ctx = ApiContext::default();
        let mut m = Recording::default();
        let timer = timer_with_routine(&ctx, &mut m, 1, 0);
        // Not alertable: it ends for the (signalled) timer itself.
        assert_eq!(wait(&ctx, &mut m, "WaitForSingleObjectEx", &[timer, 100, 0]), 0);
        assert!(m.calls.is_empty());
        // Alertable: the call still due is made now.
        assert_eq!(wait(&ctx, &mut m, "SleepEx", &[0, 1]), WAIT_IO_COMPLETION);
        assert_eq!(m.calls.len(), 1);
        // Nothing more due: SleepEx's time runs out.
        assert_eq!(wait(&ctx, &mut m, "SleepEx", &[0, 1]), 0);
        assert_eq!(m.calls.len(), 1);
    }

    #[test]
    fn cancelled_and_closed_timers_make_no_calls() {
        let ctx = ApiContext::default();
        let mut m = Recording::default();
        let timer = timer_with_routine(&ctx, &mut m, 1, 0);
        assert_eq!(crate::win32::nt::call(&ctx, &mut m, "CancelWaitableTimer", &[u64::from(timer)]).unwrap().value, 1);
        assert_eq!(wait(&ctx, &mut m, "SleepEx", &[0, 1]), 0);
        let timer = timer_with_routine(&ctx, &mut m, 1, 0);
        assert!(crate::win32::sync::close(&ctx, timer));
        assert_eq!(wait(&ctx, &mut m, "SleepEx", &[0, 1]), 0);
        assert!(m.calls.is_empty());
    }

    /// `name(args)` answered as a program's call is (`sync`, `ipc`, `nt`,
    /// KERNEL32).
    fn program(ctx: &ApiContext, m: &mut Recording, name: &str, args: &[u32]) -> u32 {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        let outcome = crate::win32::sync::dispatch(ctx, m, name, args)
            .or_else(|| crate::win32::ipc::call(ctx, m, name, &wide))
            .or_else(|| crate::win32::nt::call(ctx, m, name, &wide))
            .or_else(|| crate::win32::kernel32::dispatch(ctx, m, name, args))
            .unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value)) as u32
    }

    /// A process of its own (its timers may become kernel objects).
    fn process() -> ApiContext {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx
    }

    #[test]
    fn a_routine_runs_while_any_handle_keeps_the_timer() {
        // #330: the routine was kept by the handle SetWaitableTimer was
        // given, so closing that handle dropped it, though a duplicate
        // kept the timer.
        const OUT: u32 = 0x600;
        let ctx = process();
        let mut m = Recording::default();
        let timer = timer_with_routine(&ctx, &mut m, 1, 0);
        assert_eq!(program(&ctx, &mut m, "DuplicateHandle", &[u32::MAX, timer, u32::MAX, OUT, 0, 0, 2]), 1);
        let copy = m.read_u32(OUT).unwrap();
        assert_ne!(copy, timer);
        assert_eq!(program(&ctx, &mut m, "CloseHandle", &[timer]), 1);
        assert_eq!(wait(&ctx, &mut m, "SleepEx", &[0, 1]), WAIT_IO_COMPLETION, "the timer's routine, set through the closed handle");
        assert_eq!(m.calls.len(), 1);
        assert_eq!(m.calls[0].0, ROUTINE);
        // Set through the copy, cancelled through another copy: no call.
        let _ = m.write_bytes(DUE, &(-1i64).to_le_bytes());
        assert_eq!(program(&ctx, &mut m, "SetWaitableTimer", &[copy, DUE, 0, ROUTINE, 0x90C, 0]), 1);
        assert_eq!(program(&ctx, &mut m, "DuplicateHandle", &[u32::MAX, copy, u32::MAX, OUT, 0, 0, 2]), 1);
        let other = m.read_u32(OUT).unwrap();
        assert_eq!(program(&ctx, &mut m, "CancelWaitableTimer", &[other]), 1);
        assert_eq!(wait(&ctx, &mut m, "SleepEx", &[0, 1]), 0);
        // The timer's last handle closed: no call either.
        assert_eq!(program(&ctx, &mut m, "SetWaitableTimer", &[copy, DUE, 0, ROUTINE, 0x90C, 0]), 1);
        assert_eq!(program(&ctx, &mut m, "CloseHandle", &[copy]), 1);
        assert_eq!(program(&ctx, &mut m, "CloseHandle", &[other]), 1);
        assert_eq!(wait(&ctx, &mut m, "SleepEx", &[0, 1]), 0);
        assert_eq!(m.calls.len(), 1);
    }

    #[test]
    fn a_routine_set_before_the_timer_is_shared_goes_with_it() {
        // A timer of the process's own becomes a kernel object when it is
        // first duplicated; its routine is still the timer's.
        let ctx = process();
        let mut m = Recording::default();
        let timer = timer_with_routine(&ctx, &mut m, 1, 0);
        assert!(crate::win32::sync::share(&ctx, timer));
        assert_eq!(wait(&ctx, &mut m, "SleepEx", &[0, 1]), WAIT_IO_COMPLETION);
        assert_eq!(m.calls.len(), 1);
    }

    /// A routine due later ends an alertable wait when it comes due, before
    /// the wait's own timeout.
    #[test]
    fn an_alertable_wait_ends_when_the_routine_comes_due() {
        let ctx = ApiContext::default();
        let mut m = Recording::default();
        timer_with_routine(&ctx, &mut m, 30 * 10_000, 0);
        let began = std::time::Instant::now();
        assert_eq!(wait(&ctx, &mut m, "SleepEx", &[5_000, 1]), WAIT_IO_COMPLETION);
        assert!(began.elapsed() < std::time::Duration::from_secs(2), "{:?}", began.elapsed());
        assert_eq!(m.calls.len(), 1);
    }

    #[test]
    fn a_64_bit_routine_above_4_gib_is_called_at_its_whole_address() {
        // #271: it was called at the low 32 bits of its address.
        const HIGH: u64 = 0x1_2345_6780;
        let ctx = ApiContext::default();
        let mut m = Recording { wide: Some(Vec::new()), ..Recording::default() };
        let timer = crate::win32::nt::call(&ctx, &mut m, "CreateWaitableTimerW", &[0, 0, 0]).unwrap().value;
        let _ = m.write_bytes(DUE, &(-1i64).to_le_bytes());
        let set = crate::win32::nt::call(&ctx, &mut m, "SetWaitableTimer", &[u64::from(timer), u64::from(DUE), 0, HIGH, 0x1_0000_090C, 0]);
        assert_eq!(set.unwrap().value, 1);
        let began = std::time::Instant::now();
        while !run_due(&ctx, &mut m, 1) {
            assert!(began.elapsed() < std::time::Duration::from_secs(5), "the routine never came due");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let calls = m.wide.unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, HIGH);
        assert_eq!(calls[0].1[0], 0x1_0000_090C, "the argument whole too");
        assert!(m.calls.is_empty());
    }

    #[test]
    fn the_earliest_call_is_made_first() {
        let mut apcs = Apcs::default();
        apcs.set(TimerKey::Own(0x40), 0, 1, 0x1000, 1, 0, 300, 0);
        apcs.set(TimerKey::Own(0x44), 0, 1, 0x2000, 2, 0, 100, 0);
        assert_eq!(apcs.take_due(1, 400).map(|d| d.argument), Some(2));
        assert_eq!(apcs.take_due(1, 400).map(|d| d.argument), Some(1));
    }

    // ── On the way out of the wait (#314) ──

    mod on_the_way_out {
        #[allow(unused_imports)]
        use crate::platform as std;
        #[allow(unused_imports)]
        use crate::platform::prelude::*;

        use crate::kernel::pe::ImportName;
        use crate::kernel::syscall::{Args, SystemCalls};
        use crate::win32::apc::{APC_RETURN, WAIT_IO_COMPLETION};
        use crate::win32::own_code::testing::Noting;
        use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

        /// `OTW_ApcReturn`.
        const RETURN: u32 = 0x7000_0430;
        /// Where the program called the wait from, and its stack there.
        const CALLER: u64 = 0x0040_2000;
        const SP: u32 = 0x6ad0_ff38;
        const DATA: u64 = 0x1_0000_0042;
        const HIGH: u64 = 0x1_2345_6780;
        const CURRENT_THREAD: u64 = 0xFFFF_FFFF_FFFF_FFFE;

        fn process(wide: bool) -> (ApiContext, Noting) {
            let ctx = ApiContext { builtin: std::rc::Rc::new([(APC_RETURN.to_string(), RETURN)].into_iter().collect()), ..ApiContext::default() };
            ctx.shared.borrow_mut().x64 = wide;
            let mut memory = Noting::new(wide);
            memory.thread = ctx.new_thread_id(1);
            (ctx, memory)
        }

        /// The program calls `name(args)` through the subsystem's entry point.
        fn program(ctx: &ApiContext, memory: &mut Noting, name: &str, args: &[u64]) -> ApiOutcome {
            let args = if memory.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
            memory.resumed = None;
            memory.resumed_full = None;
            SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"))
        }

        /// The routine the thread went on in returns into `OTW_ApcReturn`.
        fn routine_returns(ctx: &ApiContext, memory: &mut Noting) {
            memory.returned(0);
            program(ctx, memory, APC_RETURN, &[]);
        }

        #[test]
        fn a_64_bit_wait_returns_by_way_of_its_routines_as_the_threads_own_code() {
            // The routines were called from inside SleepEx (a nested call
            // into the program): one that waited for a thread below it on
            // the host stack waited for good.
            let (ctx, mut memory) = process(true);
            memory.at_entry(SP, CALLER);
            let mut at_call = memory.full.clone().unwrap();
            at_call.gpr[3] = 0x5EB; // rbx
            at_call.gpr[5] = 0xBB; // rbp
            at_call.xmm[6] = [6; 16];
            memory.full = Some(at_call.clone());
            assert_eq!(program(&ctx, &mut memory, "QueueUserAPC", &[HIGH, CURRENT_THREAD, DATA]).value, 1);
            assert_eq!(program(&ctx, &mut memory, "QueueUserAPC", &[0x0040_1000, CURRENT_THREAD, 7]).value, 1);
            memory.full = Some(at_call.clone());
            assert_eq!(program(&ctx, &mut memory, "SleepEx", &[0, 1]).value, WAIT_IO_COMPLETION);
            assert!(memory.calls.is_empty(), "nothing called from inside the wait");
            // On in the first routine, below the wait's caller, returning
            // into OTW_ApcReturn.
            let went = memory.resumed_full.clone().expect("the thread goes on");
            assert_eq!((went.rip, went.gpr[1]), (HIGH, DATA));
            assert!(went.gpr[4] < u64::from(SP));
            assert_eq!(memory.read_u64(went.gpr[4] as u32), Some(u64::from(RETURN)));
            assert_eq!(memory.read_u64(SP), Some(CALLER), "the caller's return address is kept");
            routine_returns(&ctx, &mut memory);
            let went = memory.resumed_full.clone().expect("the next routine");
            assert_eq!((went.rip, went.gpr[1]), (0x0040_1000, 7));
            routine_returns(&ctx, &mut memory);
            // Back to the caller: WAIT_IO_COMPLETION, past the return
            // address, its registers as they were.
            let back = memory.resumed_full.clone().expect("the wait returns");
            assert_eq!((back.rip, back.gpr[4], back.gpr[0]), (CALLER, u64::from(SP) + 8, u64::from(WAIT_IO_COMPLETION)));
            assert_eq!((back.gpr[3], back.gpr[5], back.xmm[6]), (0x5EB, 0xBB, [6; 16]));
            // Made once.
            memory.full = Some(at_call);
            assert_eq!(program(&ctx, &mut memory, "SleepEx", &[0, 1]).value, 0);
            assert!(memory.resumed_full.is_none());
        }

        #[test]
        fn a_32_bit_wait_returns_with_its_stack_arguments_removed() {
            let (ctx, mut memory) = process(false);
            memory.at_entry(SP, CALLER);
            let event = program(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]).value;
            assert_ne!(event, 0);
            assert_eq!(program(&ctx, &mut memory, "QueueUserAPC", &[0x0040_1000, 0xFFFF_FFFE, 0xFFFF_FFF0]).value, 1);
            memory.at_entry(SP, CALLER);
            assert_eq!(program(&ctx, &mut memory, "WaitForSingleObjectEx", &[u64::from(event), 0, 1]).value, WAIT_IO_COMPLETION);
            assert!(memory.calls.is_empty());
            let went = memory.resumed.expect("the thread goes on");
            assert_eq!(went.eip, 0x0040_1000);
            assert_eq!((memory.read_u32(went.esp), memory.read_u32(went.esp + 4)), (Some(RETURN), Some(0xFFFF_FFF0)));
            routine_returns(&ctx, &mut memory);
            let back = memory.resumed.expect("the wait returns");
            // ret 12: WaitForSingleObjectEx's three arguments.
            assert_eq!((back.eip, back.esp), (CALLER as u32, SP + 4 + 12));
            assert_eq!(back.regs.map(|r| r[0]), Some(WAIT_IO_COMPLETION));
        }

        #[test]
        fn a_routine_that_waits_alertably_makes_the_calls_due_then_and_returns_to_its_own_caller() {
            let (ctx, mut memory) = process(true);
            memory.at_entry(SP, CALLER);
            program(&ctx, &mut memory, "QueueUserAPC", &[HIGH, CURRENT_THREAD, DATA]);
            program(&ctx, &mut memory, "QueueUserAPC", &[0x0040_1000, CURRENT_THREAD, 7]);
            memory.at_entry(SP, CALLER);
            program(&ctx, &mut memory, "SleepEx", &[0, 1]);
            let first = memory.resumed_full.clone().unwrap();
            assert_eq!(first.rip, HIGH);
            // In it, a call queued and an alertable wait, further down.
            let inner = first.gpr[4] as u32 - 0x100;
            memory.at_entry(inner, 0x0040_3000);
            program(&ctx, &mut memory, "QueueUserAPC", &[0x0040_5000, CURRENT_THREAD, 9]);
            memory.at_entry(inner, 0x0040_3000);
            assert_eq!(program(&ctx, &mut memory, "SleepEx", &[0, 1]).value, WAIT_IO_COMPLETION);
            // That wait makes the calls queued to the thread, in order.
            let went = memory.resumed_full.clone().unwrap();
            assert_eq!((went.rip, went.gpr[1]), (0x0040_1000, 7));
            assert!(went.gpr[4] < u64::from(inner));
            routine_returns(&ctx, &mut memory);
            assert_eq!(memory.resumed_full.clone().unwrap().rip, 0x0040_5000);
            routine_returns(&ctx, &mut memory);
            let back = memory.resumed_full.clone().unwrap();
            assert_eq!((back.rip, back.gpr[4]), (0x0040_3000, u64::from(inner) + 8), "to the routine's own wait");
            // The first routine returns: nothing left; the outer wait returns.
            memory.resumed_full = Some(first);
            routine_returns(&ctx, &mut memory);
            let back = memory.resumed_full.clone().unwrap();
            assert_eq!((back.rip, back.gpr[4]), (CALLER, u64::from(SP) + 8));
        }

        #[test]
        fn an_arm64_wait_returns_to_its_link_register() {
            let (ctx, mut memory) = process(true);
            memory.arm64 = true;
            let mut at_call = crate::kernel::memory::FullRegisters::default();
            at_call.arm64_sp = u64::from(SP);
            at_call.arm64_x[30] = CALLER;
            at_call.arm64_x[19] = 0x5EB;
            memory.full = Some(at_call.clone());
            program(&ctx, &mut memory, "QueueUserAPC", &[HIGH, CURRENT_THREAD, DATA]);
            memory.full = Some(at_call.clone());
            assert_eq!(program(&ctx, &mut memory, "SleepEx", &[0, 1]).value, WAIT_IO_COMPLETION);
            let went = memory.resumed_full.clone().unwrap();
            assert_eq!((went.arm64_pc, went.arm64_x[0], went.arm64_x[30]), (HIGH, DATA, u64::from(RETURN)));
            // The routine returns (X19 kept, X0 its value).
            let mut returned = went.clone();
            returned.arm64_x[0] = 0;
            memory.full = Some(returned);
            program(&ctx, &mut memory, APC_RETURN, &[]);
            let back = memory.resumed_full.clone().unwrap();
            assert_eq!((back.arm64_pc, back.arm64_sp, back.arm64_x[0], back.arm64_x[19]), (CALLER, u64::from(SP), u64::from(WAIT_IO_COMPLETION), 0x5EB));
        }

        #[test]
        fn without_its_return_entry_the_routines_are_called_from_inside_the_wait() {
            let ctx = ApiContext::default();
            let mut memory = Noting::new(true);
            memory.thread = ctx.new_thread_id(1);
            memory.at_entry(SP, CALLER);
            program(&ctx, &mut memory, "QueueUserAPC", &[0x0040_1000, CURRENT_THREAD, 7]);
            assert_eq!(program(&ctx, &mut memory, "SleepEx", &[0, 1]).value, WAIT_IO_COMPLETION);
            assert_eq!(memory.calls, [(0x0040_1000, vec![7])]);
            assert!(memory.resumed_full.is_none());
        }
    }
}
