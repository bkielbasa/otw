//! Which waits a call that signals an object ends (#2632): the cases of
//! `scripts/windows-oracle/satisfied2632.c` replayed against what Windows
//! answered, as `pulse_tests` does it, no clock: every waiter is off the
//! CPU while the calls are made, and looks only when all of them are
//! done. A thread asleep on a CPU of its own: `asleep_settle_tests`.

use super::super::super::settle;
use super::*;

const WINDOWS: &str = include_str!("../testdata/satisfied2632-windows.txt");
/// Where ReleaseSemaphore puts the count before.
const BEFORE: u32 = 0x80;

impl Round {
    /// The object waited for is `object`, not an event.
    fn on(&mut self, object: Object) {
        self.a = create(&self.ctx, None, Object::Event { manual: true, signaled: false });
        self.b = create(&self.ctx, None, object);
        if self.shared {
            assert!(share(&self.ctx, self.a) && share(&self.ctx, self.b));
        }
    }
    fn semaphore(&mut self, max: u32) {
        self.on(Object::Semaphore { count: 0, max });
    }
    /// One the calling thread has.
    fn mutex(&mut self) {
        self.on(Object::Mutex { owner: 1, count: 1, abandoned: false });
    }
    fn timer(&mut self, manual: bool) {
        self.on(Object::Timer { manual, due: None, period: 0 });
    }

    fn release(&mut self, count: u32) {
        let mut memory = Caller { bytes: vec![0xFF; 0x200], id: 1, ptr: self.ptr };
        let released = dispatch(&self.ctx, &mut memory, "ReleaseSemaphore", &[self.b, count, BEFORE]).unwrap().value;
        self.say(&format!("released {released}"));
        if released != 0 {
            let before = memory.read_u32(BEFORE).unwrap();
            self.say(&format!("from {before}"));
        }
    }
    fn release_mutex(&self) {
        assert_eq!(self.call("ReleaseMutex", &[self.b]), 1);
    }
    fn set_timer(&self, delay: u64) {
        assert!(set_timer(&self.ctx, self.b, delay, 0));
    }

    /// The thread that did all this wants it too, at once.
    fn take(&mut self, handle: u32) {
        let result = self.call("WaitForSingleObject", &[handle, 0]);
        self.say(&format!("took {result}"));
    }

    fn resume(&self, id: u32) {
        let handle = create(&self.ctx, None, Object::Thread { id, exit: None });
        assert_eq!(self.call("ResumeThread", &[handle]), 1);
    }
}

/// The probe's case `name`, as `satisfied2632.c` has it.
fn case(name: &str, mut r: Round) -> String {
    let (manual, auto) = (true, false);
    match name {
        "auto_set_twice" | "auto_set_twice_three" | "auto_set_twice_one" => {
            r.events(manual, auto);
            let waiters = match name {
                "auto_set_twice_three" => 3,
                "auto_set_twice_one" => 1,
                _ => 2,
            };
            (0..waiters).for_each(|_| r.one());
            r.set(r.b);
            r.set(r.b);
        }
        "auto_set_take" => {
            r.events(manual, auto);
            r.one();
            r.set(r.b);
            r.take(r.b);
        }
        "auto_signal_and_wait" => {
            r.events(manual, auto);
            r.one();
            let mut memory = Caller { bytes: vec![0; 0x200], id: 1, ptr: r.ptr };
            let own = crate::win32::ntfile::call(&r.ctx, &mut memory, "SignalObjectAndWait", &[u64::from(r.b), u64::from(r.b), 0, 0]).unwrap().value;
            r.say(&format!("own {own}"));
        }
        "any_second_then_first" | "any_first_then_second" => {
            r.events(auto, auto);
            r.both(false);
            let (first, then) = if name == "any_first_then_second" { (r.a, r.b) } else { (r.b, r.a) };
            r.set(first);
            r.set(then);
        }
        "any_set_reset" => {
            r.events(manual, manual);
            r.both(false);
            r.set(r.b);
            r.reset(r.b);
        }
        "any_then_next_one" => {
            r.events(auto, auto);
            r.both(false);
            r.one();
            r.set(r.a);
            r.set(r.b);
        }
        "all_never_both" => {
            r.events(manual, manual);
            r.both(true);
            r.set(r.a);
            r.reset(r.a);
            r.set(r.b);
        }
        "all_auto_take" => {
            r.events(auto, auto);
            r.both(true);
            r.set(r.a);
            r.set(r.b);
            r.take(r.a);
            r.take(r.b);
        }
        "all_passed_over" => {
            r.events(manual, auto);
            r.both(true);
            r.one();
            r.set(r.b);
            r.set(r.a);
        }
        "all_waits_first_takes" => {
            r.events(manual, auto);
            r.both(true);
            r.one();
            r.set(r.a);
            r.set(r.b);
            r.reset(r.a);
        }
        "semaphore_take" | "semaphore_two_of_three" | "semaphore_more_than_wait" => {
            r.semaphore(9);
            let (waiters, count) = match name {
                "semaphore_take" => (1, 1),
                "semaphore_two_of_three" => (3, 2),
                _ => (1, 3),
            };
            (0..waiters).for_each(|_| r.one());
            r.release(count);
            r.take(r.b);
        }
        "semaphore_full_twice" => {
            r.semaphore(1);
            r.one();
            r.one();
            (0..4).for_each(|_| r.release(1));
        }
        "mutex_take" | "mutex_two_take" => {
            r.mutex();
            r.one();
            if name == "mutex_two_take" {
                r.one();
            }
            r.release_mutex();
            r.take(r.b);
        }
        "mutex_any_take" => {
            r.mutex();
            r.both(false);
            r.release_mutex();
            r.set(r.a);
            r.take(r.b);
        }
        "mutex_abandoned" => {
            let owner = crate::win32::tid::new_thread(r.ctx.shared.borrow().pid);
            r.on(Object::Mutex { owner, count: 1, abandoned: false });
            r.one();
            r.one();
            thread_exited(&r.ctx, owner, 0);
            r.take(r.b);
        }
        "timer_now_cancel" => {
            r.timer(manual);
            r.one();
            r.set_timer(0);
            assert!(cancel_timer(&r.ctx, r.b));
        }
        "timer_soon_cancel" => {
            r.timer(manual);
            r.one();
            r.set_timer(100);
            assert!(cancel_timer(&r.ctx, r.b));
        }
        "timer_now_later" | "timer_auto_now_later" | "timer_auto_now_twice" | "timer_fired_later" | "timer_auto_fired_later" => {
            r.timer(!name.contains("auto"));
            r.one();
            if name.contains("auto") {
                r.one();
            }
            if name.contains("fired") {
                r.set_timer(20);
                crate::win32::clock::pass(80);
            } else {
                r.set_timer(0);
            }
            r.set_timer(if name == "timer_auto_now_twice" { 0 } else { 60_000 });
        }
        "alertable_called_after" => {
            r.events(manual, manual);
            r.start(&[r.b], false, Alertable);
            r.set(r.b);
            r.reset(r.b);
            r.queue_call();
        }
        "alertable_called_next_one" => {
            r.events(manual, auto);
            r.start(&[r.b], false, Alertable);
            r.one();
            r.queue_call();
            r.set(r.b);
            r.reset(r.b);
        }
        "messages_set_reset" | "messages_all_set_reset" => {
            r.events(manual, manual);
            r.start(&[r.b], name == "messages_all_set_reset", Messages);
            r.set(r.b);
            r.reset(r.b);
            if name == "messages_all_set_reset" {
                post(&r.ctx, r.waiters[0].memory.id);
            }
        }
        "suspended_set_reset" | "suspended_next_one" | "suspended_twice_set" | "suspended_after" | "resumed_order" => {
            r.events(manual, name == "suspended_set_reset");
            r.one();
            if !matches!(name, "suspended_set_reset" | "suspended_after") {
                r.one();
            }
            let id = r.waiters[0].memory.id;
            if name == "suspended_after" {
                r.set(r.b);
            }
            crate::kernel::suspend::suspend(id);
            match name {
                "resumed_order" => {
                    r.resume(id);
                    r.set(r.b);
                    return r.finish();
                }
                "suspended_twice_set" => (0..2).for_each(|_| r.set(r.b)),
                "suspended_after" => r.reset(r.b),
                _ => {
                    r.set(r.b);
                    r.reset(r.b);
                }
            }
            r.resume(id);
        }
        "child_manual_set_reset" | "child_auto_set_reset" | "child_auto_set_twice" | "child_auto_take" | "child_second" => {
            r.events(manual, name == "child_manual_set_reset");
            if name == "child_second" {
                r.one();
            }
            r.child("one");
            if name.starts_with("child_auto_set") {
                r.one();
            }
            r.set(r.b);
            match name {
                "child_auto_set_twice" => r.set(r.b),
                "child_auto_take" => r.take(r.b),
                _ => r.reset(r.b),
            }
        }
        "child_any" => {
            r.events(auto, auto);
            r.child("any");
            r.set(r.b);
            r.set(r.a);
        }
        "child_all" | "child_all_never_both" => {
            r.events(manual, manual);
            r.child("all");
            r.set(r.a);
            if name == "child_all" {
                r.set(r.b);
                r.reset(r.a);
                r.reset(r.b);
            } else {
                r.reset(r.a);
                r.set(r.b);
            }
        }
        "child_semaphore_take" => {
            r.semaphore(9);
            r.child("one");
            r.release(1);
            r.take(r.b);
        }
        "child_mutex_take" => {
            r.mutex();
            r.child("one");
            r.release_mutex();
            r.take(r.b);
        }
        "process_end_then_event" => {
            r.events(auto, auto);
            let child = process(r.ptr);
            let pid = child.shared.borrow().pid;
            let handle = create(&r.ctx, None, Object::Process { pid, exit: None, thread: None });
            r.start(&[r.a, handle], false, Plain);
            kobj::end(pid, 7);
            assert_eq!(r.call("WaitForSingleObject", &[handle, INFINITE]), 0);
            r.set(r.a);
            r.say("child 7");
        }
        "thread_end_then_event" => {
            r.events(auto, auto);
            let id = crate::win32::tid::new_thread(r.ctx.shared.borrow().pid);
            let handle = create(&r.ctx, None, Object::Thread { id, exit: None });
            r.start(&[r.a, handle], false, Plain);
            thread_exited(&r.ctx, id, 0);
            r.set(r.a);
        }
        other => panic!("case {other}"),
    }
    r.finish()
}

#[test]
fn a_call_that_signals_an_object_ends_the_waits_it_ends_on_windows() {
    crate::win32::clock::hold_uptime();
    let mut wrong = Vec::new();
    let mut replayed = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let (name, expected) = line.split_once(" = ").unwrap();
        for (ptr, shared) in [(4, false), (8, false), (4, true), (8, true)] {
            let answer = case(name, Round::new(ptr, shared));
            if answer != expected {
                wrong.push(format!("{name}, {ptr}-byte pointers, shared {shared}: {answer}, not {expected}"));
            }
            replayed += 1;
        }
    }
    assert!(wrong.is_empty(), "{} of {replayed}:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(replayed, 49 * 4);
}

/// The state of the round's event `b`: a look takes it.
fn is_set(r: &Round) -> bool {
    r.call("WaitForSingleObject", &[r.b, 0]) == 0
}

/// A thread of the round's process.
fn thread_of(r: &Round) -> u32 {
    crate::win32::tid::new_thread(r.ctx.shared.borrow().pid)
}

/// A wait of thread `id` on the round's event `b` under way, on a CPU: as
/// it is after its first look.
fn under_way(r: &Round, id: u32) -> (Wait, Option<settle::Active>) {
    let mut shared = r.ctx.shared.borrow_mut();
    let pid = shared.pid;
    let mut wait = Wait { handles: vec![r.b], timeout: INFINITE, ..Wait::default() };
    let outer = settle::enter(&mut shared.sync, id, &mut wait);
    assert_eq!(settle::look(&mut shared.sync, &mut wait, id, pid), None);
    (wait, outer)
}

/// Its time runs out, or a call is queued to it, once it was released but
/// before it looked again: it returns released, and once.
#[test]
fn a_released_wait_on_its_way_out_otherwise_returns_released() {
    for (ptr, shared) in [(4, false), (8, false), (4, true), (8, true)] {
        for (what, out) in [("time", Outcome::Timeout), ("a call", Outcome::Alerted), ("a message", Outcome::Signaled(1))] {
            let mut r = Round::new(ptr, shared);
            r.events(true, false);
            let id = thread_of(&r);
            let (_wait, outer) = under_way(&r, id);
            // Another test ending a made-up thread 7 meanwhile is not this one.
            thread_exited(&ApiContext::default(), 7, 0);
            r.set(r.b);
            assert!(matches!(settle::leaves(&r.ctx, id, out, outer), Outcome::Signaled(0)), "{what}, shared {shared}: released");
            assert!(!is_set(&r), "{what}, shared {shared}: it took the event");
            // Not released: it leaves as it would, and what is signalled
            // later is not for it.
            let (_wait, outer) = under_way(&r, id);
            assert!(matches!(settle::leaves(&r.ctx, id, Outcome::Timeout, outer), Outcome::Timeout), "{what}, shared {shared}: not again");
            r.set(r.b);
            assert!(is_set(&r), "{what}, shared {shared}: the next wait's");
        }
    }
}

/// A wait made in a callback inside another wait of the same thread (a
/// completion routine, a window procedure) leaves that one's result.
#[test]
fn a_released_wait_keeps_its_result_through_a_wait_inside_it() {
    for shared in [false, true] {
        let mut r = Round::new(8, shared);
        r.events(true, false);
        let id = thread_of(&r);
        let (wait, before) = under_way(&r, id);
        r.set(r.b);
        let (_inner, outer) = under_way(&r, id);
        assert!(before.is_none() && outer.is_some());
        assert!(matches!(settle::leaves(&r.ctx, id, Outcome::Timeout, outer), Outcome::Timeout), "shared {shared}");
        assert_eq!(settle::ended(&r.ctx, id, &wait), Some((0, false)), "shared {shared}");
        assert!(matches!(settle::leaves(&r.ctx, id, Outcome::Timeout, before), Outcome::Signaled(0)), "shared {shared}");
    }
}

/// Nothing is given to a thread that is gone: the next waiter has it.
#[test]
fn a_thread_that_ended_in_its_wait_takes_nothing() {
    for (ptr, shared) in [(4, false), (8, false), (4, true), (8, true)] {
        let mut r = Round::new(ptr, shared);
        r.events(true, false);
        // One off the CPU, one that never comes back to its wait.
        r.one();
        let gone = r.waiters.remove(0);
        let stopped = thread_of(&r);
        let _stopped = under_way(&r, stopped);
        r.one();
        thread_exited(&r.ctx, gone.memory.id, 0);
        thread_exited(&r.ctx, stopped, 0);
        r.set(r.b);
        assert_eq!(r.finish(), "0 | a0 b0", "{ptr}-byte pointers, shared {shared}");
    }
    // Nor to a process that is.
    let mut r = Round::new(8, true);
    r.events(true, false);
    r.child("one");
    r.one();
    let child = r.child.take().unwrap();
    kobj::end(child.ctx.shared.borrow().pid, 0);
    r.set(r.b);
    assert_eq!(r.finish(), "0 | a0 b0");
}

/// An event shared (DuplicateHandle to another process) while threads wait
/// for it: their waits are ended as before, by any process.
#[test]
fn waits_under_way_on_an_object_that_is_shared_now_are_still_ended() {
    for ptr in [4, 8] {
        let mut r = Round::new(ptr, false);
        r.events(true, false);
        r.one();
        let id = thread_of(&r);
        let on_a_cpu = under_way(&r, id);
        r.one();
        assert!(share(&r.ctx, r.b));
        (0..3).for_each(|_| r.set(r.b));
        assert_eq!(settle::ended(&r.ctx, id, &on_a_cpu.0), Some((0, false)), "{ptr}-byte pointers");
        assert_eq!(r.finish(), "0 0 | a0 b0", "{ptr}-byte pointers");
    }
}

/// A completion port's event says that packets are there: which waiter
/// has one is found as it looks.
#[test]
fn a_waiter_on_a_completion_port_looks_for_itself() {
    let mut r = Round::new(8, false);
    r.events(true, true);
    r.ctx.shared.borrow_mut().nt.ports.insert(r.b, Default::default());
    r.one();
    r.set(r.b);
    assert!(!r.ctx.shared.borrow().sync.settled);
    r.reset(r.b);
    r.ctx.shared.borrow_mut().nt.ports.remove(&r.b);
    assert_eq!(r.finish(), "258 | a0 b0");
}

/// SetEvent with nobody waiting for that event has nothing to go through,
/// while others wait for others; and every wait that is over is counted
/// off.
#[test]
fn an_object_nobody_waits_on_has_no_waits_to_end() {
    let mut r = Round::new(8, false);
    r.events(true, false);
    let id = thread_of(&r);
    let (_wait, outer) = under_way(&r, id);
    assert!(settle::under_way(&r.ctx, r.a).is_empty());
    assert_eq!(settle::under_way(&r.ctx, r.b).len(), 1);
    r.set(r.a);
    assert!(!r.ctx.shared.borrow().sync.settled, "no wait was ended");
    settle::leaves(&r.ctx, id, Outcome::Timeout, outer);
    assert!(settle::under_way(&r.ctx, r.b).is_empty());
    r.set(r.b);
    assert!(!r.ctx.shared.borrow().sync.settled);
}
