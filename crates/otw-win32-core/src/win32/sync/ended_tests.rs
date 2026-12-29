//! A process another ends while its thread is anywhere on its way into a
//! sleep ends at once, whatever the thread sleeps in (#2745): with its
//! threads taking turns and on CPUs of their own. No clock: the thread
//! takes no slow look, so one that sleeps on fails the test's bounded wait
//! for it, and its sleeps that ran out are counted. The end comes from
//! inside the wait, each time it asks whether to stop and just before it
//! sleeps, as another process makes it meanwhile.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::run_tests::Flat;
use super::*;
use crate::win32::kobj;
use core::cell::Cell;
use std::time::Duration;

/// Another thread of the process, off the CPU where they take turns.
const OTHER: u32 = 6;
const CODE: u32 = 0x2745;
const LOST: Duration = Duration::from_secs(20);

/// The waiting thread's memory: it ends the process at the `at`-th
/// question whether to stop, or, not asked that often, as it goes to
/// sleep.
struct Ends {
    memory: Flat,
    pid: u32,
    parallel: bool,
    at: u32,
    asked: Cell<u32>,
    done: Cell<bool>,
    ended: Option<u32>,
}

impl Ends {
    fn end(&self) {
        if !self.done.replace(true) {
            assert!(crate::win32::procs::terminate(self.pid, CODE));
        }
    }
}

impl GuestMemory for Ends {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn current_thread(&self) -> u32 {
        self.memory.1
    }
    fn is_worker(&self) -> bool {
        self.parallel
    }
    fn others_running(&self) -> bool {
        self.parallel
    }
    fn parks_for_messages(&self) -> bool {
        self.parallel
    }
    fn waiting_threads(&self) -> Vec<u32> {
        if self.parallel { Vec::new() } else { vec![OTHER] }
    }
    fn sync_memory(&mut self) {
        self.end();
    }
    fn end_process(&mut self, code: u32) -> bool {
        self.ended.get_or_insert(code);
        true
    }
    fn stopping(&self) -> bool {
        if self.asked.replace(self.asked.get() + 1) == self.at {
            self.end();
        }
        self.ended.is_some()
    }
}

type Sleep = fn(&ApiContext, &mut Ends);

fn event(ctx: &ApiContext, memory: &mut Ends) -> u32 {
    dispatch(ctx, memory, "CreateEventW", &[0, 1, 0, 0]).unwrap().value
}

/// Each way a thread sleeps for good.
const SLEEPS: [(&str, Sleep); 8] = [
    ("Sleep", |ctx, memory| {
        dispatch(ctx, memory, "Sleep", &[INFINITE]).unwrap();
    }),
    ("an alertable sleep", |ctx, memory| {
        wait(ctx, memory, Wait { alertable: true, ..Wait::default() }, INFINITE);
    }),
    ("an event of its own", |ctx, memory| {
        let handle = event(ctx, memory);
        wait(ctx, memory, Wait { handles: vec![handle], ..Wait::default() }, INFINITE);
    }),
    ("an event or messages", |ctx, memory| {
        let handle = event(ctx, memory);
        wait(ctx, memory, Wait { handles: vec![handle], messages: true, ..Wait::default() }, INFINITE);
    }),
    ("GetMessage", |ctx, memory| {
        crate::win32::user::fetch_message(ctx, memory, 0, 0, 0, true, true);
    }),
    ("a critical section whose owner is gone", |ctx, memory| {
        // (LibreOffice's last thread as it closed, #2802.)
        const SECTION: u32 = 0x100;
        memory.write_u32(SECTION + crate::win32::native::CS_OWNER, OTHER).unwrap();
        assert_eq!(enter_section(ctx, memory, SECTION.into(), true), 0);
    }),
    ("a wait it is suspended in", |ctx, memory| {
        let thread = memory.current_thread();
        crate::kernel::suspend::suspend(thread);
        let handle = event(ctx, memory);
        wait(ctx, memory, Wait { handles: vec![handle], ..Wait::default() }, INFINITE);
        crate::kernel::suspend::forget(thread);
    }),
    ("a call's own loop", |ctx, memory| {
        // (As a blocking `recv`'s: it asks only whether to stop.)
        for _ in 0..100 {
            if memory.stopping() {
                return;
            }
            wait_in_place(ctx, memory, &[], None, None, None);
        }
        panic!("the loop goes round for good");
    }),
];

/// What the thread that sleeps in `sleep` made of its process's end at the
/// `at`-th question: the code it ends with, and its sleeps that ran out.
fn ended_at(sleep: Sleep, parallel: bool, at: u32) -> (Option<u32>, u32) {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    let thread = crate::win32::tid::next_id();
    ctx.shared.borrow_mut().pid = pid;
    ctx.shared.borrow_mut().main_thread = thread;
    let mut memory = Ends { memory: Flat(vec![0; 0x1000], thread, 0), pid, parallel, at: u32::MAX, asked: Cell::new(0), done: Cell::new(false), ended: None };
    if !parallel {
        // Its other thread sleeps too, and never goes on.
        let handle = event(&ctx, &mut memory);
        ctx.shared.borrow_mut().sync.waits.insert(OTHER, Wait { handles: vec![handle], timeout: INFINITE, ..Wait::default() });
    }
    (memory.at, memory.asked) = (at, Cell::new(0));
    let before = kobj::parks_of_this_thread().1;
    sleep(&ctx, &mut memory);
    assert!(memory.done.get());
    (memory.ended, kobj::parks_of_this_thread().1 - before)
}

#[test]
fn a_process_ended_anywhere_on_its_threads_way_to_sleep_ends_at_once() {
    for (what, sleep) in SLEEPS {
        for parallel in [false, true] {
            let (say, said) = ::std::sync::mpsc::channel();
            ::std::thread::spawn(move || {
                idle::no_slow_look_on_this_thread();
                for at in 0..8 {
                    let _ = say.send((at, ended_at(sleep, parallel, at)));
                }
            });
            for at in 0..8 {
                let (_, (ended, ran_out)) = said.recv_timeout(LOST).unwrap_or_else(|_| panic!("{what}, on CPUs of their own {parallel}, ended at question {at}: it sleeps on"));
                assert_eq!((ended, ran_out), (Some(CODE), 0), "{what}, on CPUs of their own {parallel}, ended at question {at}");
            }
        }
    }
}

#[test]
fn the_c_runtimes_read_of_a_pipe_ends_with_its_process() {
    // The pipe's writer lives on, so nothing else ends the read.
    let (say, said) = ::std::sync::mpsc::channel();
    ::std::thread::spawn(move || {
        let ctx = ApiContext::default();
        let (pid, writer) = kobj::with(|k| (k.new_pid(0, false), k.new_pid(0, false)));
        ctx.shared.borrow_mut().pid = pid;
        let end = kobj::with(|k| {
            let pipe = k.new_pipe("");
            k.create(writer, kobj::Object::PipeEnd { pipe, side: 1 }).unwrap();
            k.create(pid, kobj::Object::PipeEnd { pipe, side: 0 }).unwrap()
        });
        // (Its handles are closed after: `console::host` ends one so.)
        kobj::with(|k| {
            k.processes.get_mut(&pid).unwrap().terminated = true;
            k.end(pid, CODE);
        });
        let read = crate::win32::ipc::pipe_read(&ctx, &mut Flat(vec![0; 0x100], 1, 0), end, 4);
        kobj::with(|k| {
            k.close_all(pid);
            k.close_all(writer);
        });
        let _ = say.send(read);
    });
    assert_eq!(said.recv_timeout(LOST).expect("the read ends"), Some(Err(109)));
}
