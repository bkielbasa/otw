//! Which waits a pulse of an event ends (#2536): the cases of
//! `scripts/windows-oracle/pulse2536.c` replayed against what Windows
//! answered. No clock: each waiter comes off the CPU in its wait, and one
//! that was released has its result when it makes its call again; one
//! still off the CPU then is Windows' 258 (its time ran out). A thread
//! asleep on a CPU of its own: `asleep_pulse_tests`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::*;
use crate::win32::kobj;

/// Every other call that signals an object (#2632).
#[path = "settle_tests.rs"]
mod signalled;

const WINDOWS: &str = include_str!("../testdata/pulse2536-windows.txt");
/// Where each waiter has its handles.
const HANDLES: u32 = 0x100;

/// The thread `id` making a call, with `ptr`-byte pointers.
struct Caller {
    bytes: Vec<u8>,
    id: u32,
    ptr: u32,
}

impl GuestMemory for Caller {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        self.ptr
    }
    fn current_thread(&self) -> u32 {
        self.id
    }
    fn suspend_thread(&mut self) -> bool {
        true
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    Alertable,
    Messages,
    /// With input there already.
    InputThere,
}
use Kind::*;

/// A thread in a wait: its process, its call, and its result once over.
struct Waiter {
    ctx: ApiContext,
    memory: Caller,
    call: &'static str,
    args: Vec<u32>,
    result: Option<u32>,
}

impl Waiter {
    /// Make the call (again), unless it is over.
    fn runs(&mut self) {
        if self.result.is_none() {
            let value = dispatch(&self.ctx, &mut self.memory, self.call, &self.args).unwrap().value;
            if !self.ctx.shared.borrow().sync.waits.contains_key(&self.memory.id) {
                self.result = Some(value);
            }
        }
    }

    /// The mutex its wait gave it is free again.
    fn lets_go(&mut self) {
        let mutex = if self.call == "WaitForSingleObjectEx" { self.args[0] } else { self.memory.read_u32(HANDLES + self.memory.ptr).unwrap() };
        if self.result.is_some_and(|result| result < 258) && object_kind(&self.ctx, mutex) == Some(ObjectKind::Mutex) {
            assert_eq!(dispatch(&self.ctx, &mut self.memory, "ReleaseMutex", &[mutex]).unwrap().value, 1);
        }
    }
}

/// One round of a case.
struct Round {
    ctx: ApiContext,
    ptr: u32,
    /// Its events are shared with another process.
    shared: bool,
    waiters: Vec<Waiter>,
    /// Another process's thread (`child`).
    child: Option<Waiter>,
    a: u32,
    b: u32,
    answer: String,
    processes: Vec<Ends>,
}

/// A process of a test's, ended with it: one that runs holds a slot in
/// window handles, of which there are few (`Kernel::new_slot`).
struct Ends(ApiContext);

impl Drop for Ends {
    fn drop(&mut self) {
        let pid = self.0.shared.borrow().pid;
        kobj::end(pid, 0);
    }
}

fn process(ptr: u32) -> ApiContext {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(1, false));
    ctx.shared.borrow_mut().x64 = ptr == 8;
    ctx.shared.borrow_mut().pid = pid;
    ctx
}

fn waiter(ctx: &ApiContext, ptr: u32, handles: &[u32], all: bool, kind: Kind) -> Waiter {
    let id = crate::win32::tid::new_thread(ctx.shared.borrow().pid);
    let mut memory = Caller { bytes: vec![0; 0x200], id, ptr };
    for (at, &handle) in (0u32..).zip(handles) {
        memory.write_u32(HANDLES + at * ptr, handle).unwrap();
    }
    let count = handles.len() as u32;
    let (call, args) = match kind {
        Messages | InputThere => {
            if kind == InputThere {
                post(ctx, id);
            }
            ("MsgWaitForMultipleObjectsEx", vec![count, HANDLES, INFINITE, 0x1CFF, u32::from(all) | 4])
        }
        _ if count == 1 && !all => ("WaitForSingleObjectEx", vec![handles[0], INFINITE, u32::from(kind == Alertable)]),
        _ => ("WaitForMultipleObjectsEx", vec![count, HANDLES, u32::from(all), INFINITE, u32::from(kind == Alertable)]),
    };
    let mut waiter = Waiter { ctx: ctx.clone(), memory, call, args, result: None };
    waiter.runs();
    assert_eq!(waiter.result, None, "it waits");
    waiter
}

/// A message posted to thread `id`.
fn post(ctx: &ApiContext, id: u32) {
    ctx.shared.borrow_mut().gui.thread_posted.push_back((id, crate::win32::GuestMessage { hwnd: 0, message: 0x8000, wparam: 0, lparam: 0 }));
}

impl Round {
    fn new(ptr: u32, shared: bool) -> Self {
        let ctx = process(ptr);
        let processes = vec![Ends(ctx.clone())];
        Round { ctx, ptr, shared, waiters: Vec::new(), child: None, a: 0, b: 0, answer: String::new(), processes }
    }

    /// A call by the thread that does everything else.
    fn call(&self, name: &str, args: &[u32]) -> u32 {
        let mut memory = Caller { bytes: vec![0; 0x200], id: 1, ptr: self.ptr };
        dispatch(&self.ctx, &mut memory, name, args).unwrap().value
    }

    fn events(&mut self, manual_a: bool, manual_b: bool) {
        let event = |manual| create(&self.ctx, None, Object::Event { manual, signaled: false });
        (self.a, self.b) = (event(manual_a), event(manual_b));
        if self.shared {
            assert!(share(&self.ctx, self.a) && share(&self.ctx, self.b));
        }
    }

    fn set(&self, event: u32) {
        self.call("SetEvent", &[event]);
    }
    fn reset(&self, event: u32) {
        self.call("ResetEvent", &[event]);
    }
    fn pulse(&self) {
        assert_eq!(self.call("PulseEvent", &[self.b]), 1);
    }

    /// The next waiter comes, for `handles`.
    fn start(&mut self, handles: &[u32], all: bool, kind: Kind) {
        self.waiters.push(waiter(&self.ctx, self.ptr, handles, all, kind));
    }
    fn one(&mut self) {
        self.start(&[self.b], false, Plain);
    }
    fn both(&mut self, all: bool) {
        self.start(&[self.a, self.b], all, Plain);
    }

    /// The first waiter's thread is given a call to make.
    fn queue_call(&self) {
        let id = self.waiters[0].memory.id;
        self.ctx.shared.borrow_mut().sync.apcs.queue_native(id, 0x4000, [0; 3]);
        wake_key(&self.ctx, kobj::KEY_APC | u64::from(id));
    }

    /// Another process's thread waits for its handles to the two events:
    /// `how` as the probe's child.
    fn child(&mut self, how: &str) {
        let theirs = process(self.ptr);
        self.processes.push(Ends(theirs.clone()));
        let (pid, their_pid) = (self.ctx.shared.borrow().pid, theirs.shared.borrow().pid);
        let give = |event| {
            assert!(share(&self.ctx, event));
            kobj::with(|k| k.duplicate(pid, event, their_pid, None)).unwrap()
        };
        let (a, b) = (give(self.a), give(self.b));
        self.child = Some(match how {
            "one" => waiter(&theirs, self.ptr, &[b], false, Plain),
            how => waiter(&theirs, self.ptr, &[a, b], how == "all", Plain),
        });
    }

    fn say(&mut self, what: &str) {
        self.answer += what;
        self.answer.push(' ');
    }

    /// Each waiter goes on if it can, and the states left.
    fn finish(mut self) -> String {
        if let Some(mut child) = self.child.take() {
            child.runs();
            child.lets_go();
            self.say("child");
            self.say(&child.result.unwrap_or(258).to_string());
        }
        for mut waiter in core::mem::take(&mut self.waiters) {
            // (What runs it asks first whether it can go on.)
            let id = waiter.memory.id;
            let goes = can_go(&self.ctx, &mut waiter.memory, id, 0, false);
            waiter.runs();
            assert_eq!(goes, waiter.result.is_some(), "it goes on when its wait is over");
            waiter.lets_go();
            self.say(&waiter.result.unwrap_or(258).to_string());
            // (Out of the way of the states.)
            thread_exited(&self.ctx, id, 0);
        }
        let state = |event| u32::from(self.call("WaitForSingleObject", &[event, 0]) == 0);
        format!("{}| a{} b{}", self.answer, state(self.a), state(self.b))
    }
}

/// The probe's case `name`, as `pulse2536.c` has it.
fn case(name: &str, mut r: Round) -> String {
    let (manual, auto) = (true, false);
    match name {
        "manual_none" | "auto_none" => {
            r.events(manual, name == "manual_none");
            r.pulse();
            r.one();
        }
        "manual_three" | "auto_three" | "auto_three_twice" | "auto_set_pulse" => {
            r.events(manual, name == "manual_three");
            (0..3).for_each(|_| r.one());
            if name == "auto_set_pulse" {
                r.set(r.b);
            }
            r.pulse();
            if name == "auto_three_twice" {
                r.pulse();
            }
        }
        "auto_one_twice_later" => {
            r.events(manual, auto);
            r.one();
            r.pulse();
            r.pulse();
            r.one();
        }
        "manual_set_pulse" => {
            r.events(manual, manual);
            r.one();
            r.set(r.b);
            r.pulse();
        }
        "manual_set_reset" | "auto_set_reset" => {
            r.events(manual, name == "manual_set_reset");
            r.one();
            r.one();
            r.set(r.b);
            r.reset(r.b);
        }
        "pulse_of_set" => {
            r.events(manual, manual);
            r.set(r.b);
            r.pulse();
            r.one();
        }
        "any" | "any_set_then_pulse" | "any_pulse_then_set" => {
            r.events(name == "any", manual);
            r.both(false);
            if name == "any_set_then_pulse" {
                r.set(r.a);
            }
            r.pulse();
            if name == "any_pulse_then_set" {
                r.set(r.a);
            }
        }
        "any_over_next_one" => {
            r.events(manual, auto);
            r.both(false);
            r.one();
            r.set(r.a);
            r.pulse();
        }
        "all_other_unset" | "all_other_set_after" => {
            r.events(manual, manual);
            r.both(true);
            r.pulse();
            if name == "all_other_set_after" {
                r.set(r.a);
            }
        }
        "all_other_set" | "all_other_set_pause" | "all_other_auto_taken" | "all_other_auto_pause" | "all_other_reset_after" | "all_two_one_auto" => {
            r.events(!matches!(name, "all_other_auto_taken" | "all_other_auto_pause" | "all_two_one_auto"), name != "all_other_auto_pause");
            r.both(true);
            if name == "all_two_one_auto" {
                r.both(true);
            }
            r.set(r.a);
            r.pulse();
            if name == "all_other_reset_after" {
                r.reset(r.a);
            }
        }
        "all_not_ready_next_one" | "all_ready_next_one" => {
            r.events(manual, auto);
            if name == "all_ready_next_one" {
                r.set(r.a);
            }
            r.both(true);
            r.one();
            r.pulse();
        }
        "all_other_set_long_before" | "all_pulsed_first" | "all_ten_pulses" | "all_alertable" => {
            r.events(manual, manual);
            r.set(r.a);
            let handles = if name == "all_pulsed_first" { [r.b, r.a] } else { [r.a, r.b] };
            r.start(&handles, true, if name == "all_alertable" { Alertable } else { Plain });
            (0..if name == "all_ten_pulses" { 10 } else { 1 }).for_each(|_| r.pulse());
        }
        "all_other_free_mutex" => {
            let mutex = create(&r.ctx, None, Object::Mutex { owner: 0, count: 0, abandoned: false });
            r.events(manual, manual);
            r.start(&[mutex, r.b], true, Plain);
            r.pulse();
        }
        "all_of_only_one" => {
            r.events(manual, manual);
            r.start(&[r.b], true, Plain);
            r.pulse();
        }
        "all_set_for_compare" => {
            r.events(manual, auto);
            r.set(r.a);
            r.both(true);
            r.set(r.b);
        }
        "messages_any" | "messages_all_none" | "messages_all_there" | "messages_all_after" => {
            r.events(manual, manual);
            r.start(&[r.b], name != "messages_any", if name == "messages_all_there" { InputThere } else { Messages });
            r.pulse();
            if name == "messages_all_after" {
                post(&r.ctx, r.waiters[0].memory.id);
            }
        }
        "alertable" | "alertable_called_after" => {
            r.events(manual, manual);
            r.start(&[r.b], false, Alertable);
            r.pulse();
            if name == "alertable_called_after" {
                r.queue_call();
            }
        }
        "alertable_called_next_one" => {
            r.events(manual, auto);
            r.start(&[r.b], false, Alertable);
            r.one();
            r.queue_call();
            r.pulse();
        }
        "suspended" | "suspended_next_one" | "suspended_after" => {
            r.events(manual, name != "suspended_next_one");
            r.one();
            let id = r.waiters[0].memory.id;
            if name == "suspended_next_one" {
                r.one();
            }
            if name == "suspended_after" {
                r.pulse();
            }
            crate::kernel::suspend::suspend(id);
            if name != "suspended_after" {
                r.pulse();
            }
            crate::kernel::suspend::resume(id);
        }
        "nt_previous" => {
            r.events(manual, manual);
            let pulse = |r: &Round| {
                let mut memory = Caller { bytes: vec![0xFF; 0x200], id: 1, ptr: r.ptr };
                assert_eq!(crate::win32::ntobject::call(&r.ctx, &mut memory, "NtPulseEvent", &[u64::from(r.b), 0x80]).unwrap().value, 0);
                memory.read_u32(0x80).unwrap()
            };
            let unset = pulse(&r);
            r.set(r.b);
            let set = pulse(&r);
            r.one();
            let waited = pulse(&r);
            let mut memory = Caller { bytes: vec![], id: 1, ptr: r.ptr };
            let null = crate::win32::ntobject::call(&r.ctx, &mut memory, "NtPulseEvent", &[u64::from(r.b), 0]).unwrap().value;
            r.say(&format!("unset {unset} set {set} waited {waited} null {null:x}"));
        }
        "child_manual" | "child_auto" | "child_auto_first" | "child_auto_second" => {
            r.events(manual, name == "child_manual");
            if name == "child_auto_second" {
                r.one();
            }
            r.child("one");
            if matches!(name, "child_manual" | "child_auto_first") {
                r.one();
            }
            r.pulse();
        }
        "child_any" => {
            r.events(manual, manual);
            r.child("any");
            r.pulse();
        }
        "child_all_set" | "child_all_reset_after" | "child_all_set_after" => {
            r.events(name != "child_all_set", manual);
            r.child("all");
            if name != "child_all_set_after" {
                r.set(r.a);
            }
            r.pulse();
            match name {
                "child_all_reset_after" => r.reset(r.a),
                "child_all_set_after" => r.set(r.a),
                _ => {}
            }
        }
        other => panic!("case {other}"),
    }
    r.finish()
}

#[test]
fn a_pulse_ends_the_waits_it_ends_on_windows() {
    let mut replayed = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let (name, expected) = line.split_once(" = ").unwrap();
        for (ptr, shared) in [(4, false), (8, false), (4, true), (8, true)] {
            assert_eq!(case(name, Round::new(ptr, shared)), expected, "{name}, {ptr}-byte pointers, shared {shared}");
            replayed += 1;
        }
    }
    assert_eq!(replayed, 51 * 4);
}

/// Another process's waits, as many pulses as waiters: each ends one, and
/// none is left for a wait that comes later.
#[test]
fn pulses_for_another_process_are_neither_lost_nor_doubled() {
    for ptr in [4, 8] {
        let mut r = Round::new(ptr, true);
        r.events(true, false);
        let theirs = process(ptr);
        r.processes.push(Ends(theirs.clone()));
        let (pid, their_pid) = (r.ctx.shared.borrow().pid, theirs.shared.borrow().pid);
        let b = kobj::with(|k| k.duplicate(pid, r.b, their_pid, None)).unwrap();
        let wait = || waiter(&theirs, ptr, &[b], false, Plain);
        let over = |waiters: &mut [Waiter]| {
            waiters.iter_mut().for_each(Waiter::runs);
            waiters.iter().filter(|waiter| waiter.result == Some(0)).count()
        };
        r.pulse();
        let mut waiters = vec![wait(), wait(), wait()];
        assert_eq!(over(&mut waiters), 0, "made before they waited");
        r.pulse();
        r.pulse();
        waiters.push(wait());
        assert_eq!(over(&mut waiters[3..]), 0, "made before it waited");
        assert_eq!(over(&mut waiters), 2, "one each");
        assert_eq!(over(&mut waiters), 2, "and no more");
        // More pulses than waiters: the rest are lost.
        (0..200).for_each(|_| r.pulse());
        assert_eq!(over(&mut waiters), 4);
        assert_eq!(over(&mut [wait()]), 0);
    }
}

/// A thread that ended, or went on to another wait, has no pulse of the
/// one before.
#[test]
fn a_pulse_is_for_the_wait_it_ended_only() {
    let mut r = Round::new(8, false);
    r.events(true, true);
    r.one();
    r.pulse();
    // (Moved on without making its call again.)
    let (a, b) = (r.a, r.b);
    let waiter = &mut r.waiters[0];
    waiter.args[0] = a;
    waiter.runs();
    assert_eq!(waiter.result, None, "nobody pulsed what it waits for now");
    waiter.args[0] = b;
    waiter.runs();
    assert_eq!(waiter.result, None);
    r.pulse();
    assert_eq!(r.finish(), "0 | a0 b0");
}

/// A program that never pulses: its waits look for no pulse.
#[test]
fn a_process_that_never_pulsed_has_nothing_to_look_for() {
    let mut r = Round::new(8, false);
    r.events(true, false);
    r.one();
    r.set(r.b);
    r.waiters[0].runs();
    assert_eq!(r.waiters[0].result, Some(0));
    assert!(!r.ctx.shared.borrow().sync.pulsed);
    // A pulse with nobody waiting leaves it so.
    r.pulse();
    assert!(!r.ctx.shared.borrow().sync.pulsed);
}
