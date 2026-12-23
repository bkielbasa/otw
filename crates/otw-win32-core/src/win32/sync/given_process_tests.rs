//! A handle to a process that another process gave this one (#1403):
//! DuplicateHandle into it (the giver's GetCurrentProcess), out of
//! another process, inherited, or a copy of one of these made again. On
//! Windows a wait on it times out (WAIT_TIMEOUT) while the process runs
//! and is over (WAIT_OBJECT_0) once it ends, for good, and
//! GetExitCodeProcess says STILL_ACTIVE until then
//! (`testdata/xproc1380-windows.txt`, the `process | push ...` lines:
//! `wait 0x102` while the parent runs). The processes here are states in
//! the harness (`spawn::prepare`); a process ends as its runner ends it
//! (`spawn::ended_pid`: ExitProcess, a return from its entry, a crash) or
//! as another's TerminateProcess does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::run_tests::{Flat, Threads};
use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::{kobj, LaunchOptions};

const OUT: u32 = 0x2000;
const CODE: u32 = 0x2100;
const HANDLES: u32 = 0x2200;
const ME: u64 = u64::MAX;
const PROCESS_ALL_ACCESS: u64 = 0x001F_FFFF;
const DUPLICATE_SAME_ACCESS: u64 = 2;

struct Proc {
    ctx: ApiContext,
    m: Views,
    /// What started it (kept while it lives).
    _child: Option<crate::win32::spawn::Child>,
}

impl Proc {
    /// A first program, nobody's child.
    fn first() -> Proc {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.pid = pid;
        }
        Proc { ctx, m: Views::new(8), _child: None }
    }

    /// A program this one starts (inheriting its inheritable handles when
    /// `inherit`).
    fn start(&self, inherit: bool) -> Proc {
        let options = LaunchOptions { inherit, ..Default::default() };
        let mut child = crate::win32::spawn::prepare(&self.ctx, b"C:\\CHILD.EXE", b"CHILD.EXE", b"", options, true);
        let ctx = ApiContext { shared: child.state(), ..Default::default() };
        ctx.shared.borrow_mut().x64 = true;
        Proc { ctx, m: Views::new(8), _child: Some(child) }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn kernel32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "kernel32.dll", &import, &Args::from_wide(args, true), 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    /// OpenProcess(PROCESS_ALL_ACCESS) of `other`.
    fn open(&mut self, other: &Proc) -> u64 {
        let handle = self.kernel32("OpenProcess", &[PROCESS_ALL_ACCESS, 0, u64::from(other.pid())]).0;
        assert_ne!(handle, 0);
        handle
    }

    /// DuplicateHandle(from, handle, to, ..., DUPLICATE_SAME_ACCESS, with
    /// `inherit` and `close_source`): the copy.
    fn dup(&mut self, from: u64, handle: u64, to: u64, inherit: bool) -> u64 {
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        let (done, error) = self.kernel32("DuplicateHandle", &[from, handle, to, u64::from(OUT), 0, u64::from(inherit), DUPLICATE_SAME_ACCESS]);
        assert_ne!(done, 0, "DuplicateHandle: error {error}");
        let copy = self.m.read_u64(OUT).unwrap();
        assert_ne!(copy, 0);
        copy
    }

    /// This process's handle to itself put into `to` (DuplicateHandle of
    /// GetCurrentProcess into it): the handle there.
    fn give_self_to(&mut self, to: &Proc) -> u64 {
        let there = self.open(to);
        let given = self.dup(ME, ME, there, false);
        self.kernel32("CloseHandle", &[there]);
        given
    }

    /// WaitForSingleObject(handle, 0).
    fn poll(&mut self, handle: u64) -> u32 {
        self.kernel32("WaitForSingleObject", &[handle, 0]).0 as u32
    }

    /// WaitForMultipleObjects(handles, all, 0).
    fn poll_all(&mut self, handles: &[u64], all: bool) -> u32 {
        for (index, &handle) in handles.iter().enumerate() {
            self.m.write_u64(HANDLES + index as u32 * 8, handle).unwrap();
        }
        self.kernel32("WaitForMultipleObjects", &[handles.len() as u64, u64::from(HANDLES), u64::from(all), 0]).0 as u32
    }

    /// GetExitCodeProcess(handle).
    fn exit_code(&mut self, handle: u64) -> u32 {
        self.m.write_u32(CODE, 0xDEAD).unwrap();
        let (done, error) = self.kernel32("GetExitCodeProcess", &[handle, u64::from(CODE)]);
        assert_ne!(done, 0, "GetExitCodeProcess: error {error}");
        self.m.read_u32(CODE).unwrap()
    }

    /// A handle `handle` names a running process: not signalled,
    /// STILL_ACTIVE.
    fn sees_running(&mut self, handle: u64) {
        assert_eq!(self.poll(handle), WAIT_TIMEOUT, "a wait on a process that runs times out");
        assert_eq!(self.exit_code(handle), STILL_ACTIVE);
    }

    /// A handle `handle` names a process that ended with `code`.
    fn sees_ended(&mut self, handle: u64, code: u32) {
        assert_eq!(self.poll(handle), WAIT_OBJECT_0, "a wait on a process that ended is over");
        assert_eq!(self.exit_code(handle), code);
        assert_eq!(self.poll(handle), WAIT_OBJECT_0, "and stays so");
    }
}

/// `process` ends itself (ExitProcess, its entry returning, a crash: its
/// runner ends it so).
fn ends(process: &Proc, code: u32) {
    crate::win32::spawn::ended_pid(process.pid(), code, None);
}

#[test]
fn a_process_handle_pushed_into_this_one_is_signalled_once_the_giver_exits() {
    let mut parent = Proc::first();
    let mut child = parent.start(false);
    // The child gives its parent a handle to itself.
    let given = child.give_self_to(&parent);
    parent.sees_running(given);
    ends(&child, 3);
    parent.sees_ended(given, 3);
}

#[test]
fn a_parents_handle_pushed_into_its_child_is_signalled_once_the_parent_is_terminated() {
    // A browser's child watches its parent: the parent gives it a handle
    // to itself, and a third process ends the parent.
    let mut parent = Proc::first();
    let mut child = parent.start(false);
    let mut killer = parent.start(false);
    let given = parent.give_self_to(&child);
    child.sees_running(given);
    let target = killer.open(&parent);
    assert_eq!(killer.kernel32("TerminateProcess", &[target, 9]).0, 1);
    child.sees_ended(given, 9);
}

#[test]
fn a_process_handle_pulled_out_of_another_process_is_signalled_once_that_process_crashes() {
    let mut first = Proc::first();
    let mut holder = first.start(false);
    let mut watched = first.start(false);
    // The holder has a handle to the watched process (given it), which
    // the first pulls out of it.
    let held = watched.give_self_to(&holder);
    let from = first.open(&holder);
    let pulled = first.dup(from, held, ME, false);
    first.sees_running(pulled);
    holder.sees_running(held);
    ends(&watched, 0xC000_0005);
    first.sees_ended(pulled, 0xC000_0005);
    holder.sees_ended(held, 0xC000_0005);
}

#[test]
fn an_inherited_process_handle_is_signalled_once_its_process_ends() {
    let mut parent = Proc::first();
    let mut helper = parent.start(false);
    let given = helper.give_self_to(&parent);
    // Made inheritable, and a child started that inherits it (at the same
    // number).
    let inheritable = parent.dup(ME, given, ME, true);
    let mut child = parent.start(true);
    child.sees_running(inheritable);
    ends(&helper, 4);
    child.sees_ended(inheritable, 4);
    parent.sees_ended(given, 4);
}

#[test]
fn a_received_process_handle_duplicated_again_here_or_into_a_third_process_follows_its_process() {
    let mut parent = Proc::first();
    let mut child = parent.start(false);
    let mut third = parent.start(false);
    let given = child.give_self_to(&parent);
    let again = parent.dup(ME, given, ME, false);
    let into = parent.open(&third);
    let passed = parent.dup(ME, given, into, false);
    // The first handle closed: the copies still name the process.
    assert_eq!(parent.kernel32("CloseHandle", &[given]).0, 1);
    parent.sees_running(again);
    third.sees_running(passed);
    ends(&child, 0);
    parent.sees_ended(again, 0);
    third.sees_ended(passed, 0);
}

#[test]
fn a_process_handle_from_open_process_is_signalled_once_the_process_ends() {
    let first = Proc::first();
    let other = first.start(false);
    let mut watcher = first.start(false);
    let handle = watcher.open(&other);
    watcher.sees_running(handle);
    ends(&other, 12);
    watcher.sees_ended(handle, 12);
}

#[test]
fn a_handle_to_a_process_that_ended_before_it_was_given_is_signalled_at_once() {
    // The process is gone by then (its handles closed, its runner let it
    // go): the handle keeps its end and exit code.
    let mut first = Proc::first();
    let mut holder = first.start(false);
    let mut watched = first.start(false);
    let held = watched.give_self_to(&holder);
    ends(&watched, 21);
    let from = first.open(&holder);
    let pulled = first.dup(from, held, ME, false);
    assert_eq!(holder.kernel32("CloseHandle", &[held]).0, 1);
    first.sees_ended(pulled, 21);
}

#[test]
fn wait_for_multiple_objects_on_a_given_process_handle_and_an_event() {
    let mut parent = Proc::first();
    let mut child = parent.start(false);
    let given = child.give_self_to(&parent);
    let unset = parent.kernel32("CreateEventW", &[0, 1, 0, 0]).0;
    let set = parent.kernel32("CreateEventW", &[0, 1, 1, 0]).0;
    assert_eq!(parent.poll_all(&[unset, given], false), WAIT_TIMEOUT);
    assert_eq!(parent.poll_all(&[set, given], true), WAIT_TIMEOUT, "all: the process still runs");
    assert_eq!(parent.poll_all(&[given, set], false), 1, "any: the event");
    ends(&child, 0);
    assert_eq!(parent.poll_all(&[unset, given], false), 1, "any: the process");
    assert_eq!(parent.poll_all(&[set, given], true), WAIT_OBJECT_0, "all");
}

#[test]
fn a_waiter_in_a_third_process_is_woken_when_the_process_ends() {
    // The end wakes the threads waiting on any handle to the process, in
    // any process, by the handle (no polling).
    let mut first = Proc::first();
    let mut watched = first.start(false);
    let mut waiter = first.start(false);
    let handle = watched.give_self_to(&waiter);
    // A wait starts: its keys are the handles it waits on.
    assert_eq!(waiter.poll(handle), WAIT_TIMEOUT);
    let keys = [kobj::KEY_HANDLE | handle];
    let _interest = kobj::interest(waiter.pid(), &keys);
    assert!(!kobj::park(std::time::Duration::from_millis(1)), "nothing woke it while the process runs");
    let terminator = first.open(&watched);
    assert_eq!(first.kernel32("TerminateProcess", &[terminator, 5]).0, 1);
    assert!(kobj::park(std::time::Duration::from_secs(10)), "the end woke it");
    waiter.sees_ended(handle, 5);
}

#[test]
fn a_thread_off_the_cpu_waiting_on_a_given_process_handle_goes_on_when_it_ends() {
    // As one waiting for a program its process started
    // (`wake_tests`), with a handle another process gave.
    let parent = Proc::first();
    let mut child = parent.start(false);
    let given = child.give_self_to(&parent) as u32;
    let ctx = &parent.ctx;
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
    let spec = Wait { handles: vec![given], ..Wait::default() };
    assert!(matches!(wait(ctx, &mut threads, spec, INFINITE), Outcome::Suspended));
    threads.memory.1 = 1;
    assert!(!run_ready_threads(ctx, &mut threads), "not while it runs");
    ends(&child, 0);
    assert!(run_ready_threads(ctx, &mut threads));
    assert!(!ctx.shared.borrow().sync.waits.contains_key(&2));
}

#[test]
fn kernel_process_handles_are_signalled_by_their_process_and_woken_by_its_end() {
    // The kernel objects alone: `sync_signaled` of a process handle, and
    // `end` waking each process's handle to it.
    kobj::with(|k| {
        let watched = k.new_pid(0, false);
        let (a, b) = (k.new_pid(0, false), k.new_pid(0, false));
        let in_a = k.process_handle(a, watched).unwrap();
        let in_b = k.duplicate(a, in_a, b, None).unwrap();
        assert!(k.waitable(a, in_a));
        assert_eq!(k.sync_signaled(a, in_a, 0), Some(false));
        let _ = k.take_woken();
        assert!(k.end(watched, 1));
        let woken = k.take_woken();
        assert!(woken.contains(&(a, kobj::KEY_HANDLE | u64::from(in_a))), "{woken:?}");
        assert!(woken.contains(&(b, kobj::KEY_HANDLE | u64::from(in_b))), "{woken:?}");
        assert_eq!(k.sync_signaled(b, in_b, 0), Some(true));
    });
}
