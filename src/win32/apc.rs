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

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, VecDeque};

use crate::win32::{ApiContext, GuestMemory};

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
}

/// A call QueueUserAPC queued to a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Queued {
    thread: u32,
    routine: u64,
    argument: u64,
}

/// The timers of a process that have completion routines, and the calls
/// queued to its threads.
#[derive(Debug, Default)]
pub struct Apcs {
    timers: HashMap<TimerKey, TimerApc>,
    queued: VecDeque<Queued>,
}

impl Apcs {
    /// QueueUserAPC: `routine(argument)` on `thread`'s next alertable wait.
    pub fn queue(&mut self, thread: u32, routine: u64, argument: u64) {
        self.queued.push_back(Queued { thread, routine, argument });
    }

    /// The thread ended: the calls queued to it are never made.
    pub fn forget_thread(&mut self, thread: u32) {
        self.queued.retain(|call| call.thread != thread);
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
            return Some(Due { routine: call.routine, argument: call.argument, queued: true });
        }
        let (&timer, _) = self
            .timers
            .iter()
            .filter(|(_, apc)| apc.thread == thread && apc.next <= now)
            .min_by_key(|(timer, apc)| (apc.next, **timer))?;
        let apc = self.timers.get_mut(&timer)?;
        let due = Due { routine: apc.routine, argument: apc.argument, queued: false };
        if apc.period == 0 {
            self.timers.remove(&timer);
        } else {
            // Missed periods are not made up for.
            let missed = (now - apc.next) / apc.period;
            apc.next += (missed + 1) * apc.period;
        }
        Some(due)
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

/// Make the calls `thread` has due, the way an alertable wait that ends
/// for them does: `routine(argument, time low, time high)`. Returns
/// whether any was made.
pub fn run_due<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, thread: u32) -> bool {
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
        let time = file_time_now();
        if std::env::var_os("OTW_TRACE_THREADS").is_some() {
            eprintln!("[apc] thread {thread} calls {:#x}({:#x})", due.routine, due.argument);
        }
        if due.queued {
            // A PAPCFUNC: its one argument, whole in a 64-bit process.
            if memory.ptr_size() == 8 {
                let _ = memory.call_guest_at(due.routine, &[due.argument]);
            } else {
                let _ = memory.call_guest(due.routine as u32, &[due.argument as u32]);
            }
        } else if memory.ptr_size() == 8 {
            let _ = memory.call_guest_at(due.routine, &[due.argument, time & 0xFFFF_FFFF, time >> 32]);
        } else {
            let _ = memory.call_guest(due.routine as u32, &[due.argument as u32, time as u32, (time >> 32) as u32]);
        }
        ran = true;
    }
    ran
}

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
        assert_eq!(apcs.take_due(1, 300), Some(Due { routine: 0x1000, argument: 7, queued: false }));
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
}
