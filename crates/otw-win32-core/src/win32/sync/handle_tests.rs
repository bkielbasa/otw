//! Tests of CloseHandle, DuplicateHandle and what a closed handle leaves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::run_tests::{Flat, Threads};
use super::thread_tests::{alice, two_processes};
use super::named_tests::{WAIT_ABANDONED, call_with, poll};

// ── CloseHandle (#305) ──

/// `name(args)` by process `ctx`'s thread `thread`, answered as the
/// program's call is (`sync`, then `ipc`, `nt`, KERNEL32): its result,
/// the thread's last error and the memory (0x300 for what it writes).
pub(super) fn program_call(ctx: &ApiContext, thread: u32, name: &str, args: &[u32]) -> (u32, u32, Flat) {
    let mut memory = Flat(vec![0; 0x400], thread, 0);
    ctx.shared.borrow_mut().last_error = 0;
    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    let outcome = dispatch(ctx, &mut memory, name, args)
        .or_else(|| crate::win32::ipc::call(ctx, &mut memory, name, &wide))
        .or_else(|| crate::win32::nt::call(ctx, &mut memory, name, &wide))
        .or_else(|| crate::win32::kernel32::dispatch(ctx, &mut memory, name, args))
        .unwrap_or_else(|| panic!("{name}"));
    let value = outcome.wide.unwrap_or(u64::from(outcome.value)) as u32;
    let error = ctx.shared.borrow().last_error;
    (value, error, memory)
}

pub(super) fn closes(ctx: &ApiContext, thread: u32, handle: u32) -> (u32, u32) {
    let (value, error, _) = program_call(ctx, thread, "CloseHandle", &[handle]);
    (value, error)
}

#[test]
fn a_closed_handle_is_no_longer_valid_and_its_object_is_gone() {
    // #305: CloseHandle of an event, mutex, semaphore, timer, thread
    // or process handle did nothing: each stayed valid (and kept) for
    // the life of the process.
    let ((a, a_main), (b, _, _)) = two_processes(alice());
    let b_pid = b.shared.borrow().pid;
    let event = program_call(&a, a_main, "CreateEventW", &[0, 1, 0, 0]).0;
    let mutex = program_call(&a, a_main, "CreateMutexW", &[0, 0, 0]).0;
    let semaphore = program_call(&a, a_main, "CreateSemaphoreW", &[0, 1, 2, 0]).0;
    let timer = program_call(&a, a_main, "CreateWaitableTimerW", &[0, 1, 0]).0;
    let thread = new_thread_handle(&a, a_main);
    let process = open_process(&a, b_pid);
    for handle in [event, mutex, semaphore, timer, thread, process] {
        assert!(a.shared.borrow().sync.objects.contains_key(&handle), "{handle:#x}");
        assert_eq!(closes(&a, a_main, handle), (1, 0), "{handle:#x}");
        assert!(!a.shared.borrow().sync.objects.contains_key(&handle), "{handle:#x} is gone");
        let (result, error, _) = program_call(&a, a_main, "WaitForSingleObject", &[handle, 0]);
        assert_eq!((result, error), (WAIT_FAILED, ERROR_INVALID_HANDLE), "{handle:#x}: a wait on it");
        assert_eq!(closes(&a, a_main, handle), (0, ERROR_INVALID_HANDLE), "{handle:#x} closed twice");
        let (copied, error, _) = program_call(&a, a_main, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, 0x200, 0, 0, 2]);
        assert_eq!((copied, error), (0, ERROR_INVALID_HANDLE), "{handle:#x}: a copy of it");
    }
    assert!(a.shared.borrow().sync.processes.is_empty());
    let refused = |name: &str, args: &[u32]| {
        let (result, error, _) = program_call(&a, a_main, name, args);
        assert_eq!(error, ERROR_INVALID_HANDLE, "{name}");
        result
    };
    assert_eq!(refused("SetEvent", &[event]), 0);
    assert_eq!(refused("ResetEvent", &[event]), 0);
    assert_eq!(refused("ReleaseMutex", &[mutex]), 0);
    assert_eq!(refused("ReleaseSemaphore", &[semaphore, 1, 0]), 0);
    assert_eq!(refused("GetExitCodeThread", &[thread, 0x300]), 0);
    assert_eq!(refused("GetExitCodeProcess", &[process, 0x300]), 0);
    assert_eq!(refused("ResumeThread", &[thread]), u32::MAX);
    // NtClose of one: STATUS_INVALID_HANDLE.
    assert_eq!(program_call(&a, a_main, "NtClose", &[event]).0, 0xC000_0008);
}

#[test]
fn a_thread_whose_handles_are_all_closed_runs_on_and_keeps_its_exit_code() {
    // `thread_ended`, `thread_exists` and a handle made later learnt a
    // thread's end from its handles; with every handle closed (the
    // usual CloseHandle(CreateThread(..))), it must not be lost.
    let (_, (b, b_main, worker)) = two_processes(alice());
    let handle = b.shared.borrow().sync.objects.iter().find(|(_, o)| matches!(o, Object::Thread { id, .. } if *id == worker)).map(|(&h, _)| h).unwrap();
    assert_eq!(closes(&b, b_main, handle), (1, 0));
    assert!(thread_exists(&b, worker), "it runs on (PostThreadMessage reaches it)");
    assert!(!thread_ended(&b, worker));
    // (SYNCHRONIZE to wait, THREAD_QUERY_LIMITED_INFORMATION for its exit
    // code: without it GetExitCodeThread is refused, as on Windows, #1336.)
    let opened = program_call(&b, b_main, "OpenThread", &[0x10_0800, 0, worker]).0;
    assert_ne!(opened, 0);
    assert_eq!(program_call(&b, b_main, "WaitForSingleObject", &[opened, 0]).0, WAIT_TIMEOUT);
    thread_exited(&b, worker, 5);
    assert!(thread_ended(&b, worker) && !thread_exists(&b, worker));
    assert_eq!(program_call(&b, b_main, "WaitForSingleObject", &[opened, 0]).0, WAIT_OBJECT_0);
    let (result, _, mut memory) = program_call(&b, b_main, "GetExitCodeThread", &[opened, 0x300]);
    assert_eq!((result, memory.read_u32(0x300)), (1, Some(5)));
    assert_eq!(closes(&b, b_main, opened), (1, 0));
    assert!(thread_ended(&b, worker), "known to have ended with no handle left");
    // Ended, with no handle: no thread has that id any more.
    assert_eq!(program_call(&b, b_main, "OpenThread", &[0x10_0000, 0, worker]).0, 0);
}

#[test]
fn closing_a_handle_a_thread_waits_on_keeps_the_object_until_the_wait_ends() {
    // On Windows a wait holds its objects: another thread closing the
    // handle does not end it. Here the waiting thread makes its call
    // again when it runs, with the closed handle's number.
    let ctx = ApiContext::default();
    let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
    let spec = || Wait { handles: vec![event], ..Wait::default() };
    assert!(matches!(wait(&ctx, &mut threads, spec(), INFINITE), Outcome::Suspended));
    assert!(close(&ctx, event), "thread 1 closes it");
    assert!(was_closed(&ctx, event));
    assert!(ctx.shared.borrow().sync.objects.contains_key(&event), "the wait holds it");
    // A new wait on it fails at once.
    let mut other = Flat(vec![0; 0x100], 3, 0);
    assert!(matches!(wait(&ctx, &mut other, spec(), INFINITE), Outcome::Failed));
    assert!(!close(&ctx, event), "closed already");
    // What the subsystem sets for the program (an overlapped
    // operation's event) ends the wait made again.
    signal(&ctx, event);
    assert!(matches!(wait(&ctx, &mut threads, spec(), INFINITE), Outcome::Signaled(0)));
    assert!(!ctx.shared.borrow().sync.objects.contains_key(&event), "gone with the wait");
    assert!(ctx.shared.borrow().sync.zombies.is_empty());
}

#[test]
fn a_shared_object_lives_while_any_process_has_a_handle_and_its_name_goes_with_the_last() {
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let name = "otw-305-named";
    let (ours, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0x100], name);
    let (theirs, _) = call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], name);
    assert!(ours != 0 && theirs != 0);
    assert_eq!(closes(&a, a_main, ours), (1, 0));
    assert_eq!(call_with(&a, a_main, "WaitForSingleObject", &[ours, 0], ""), (WAIT_FAILED, ERROR_INVALID_HANDLE));
    assert_eq!(call_with(&a, a_main, "SetEvent", &[ours], ""), (0, ERROR_INVALID_HANDLE));
    // B's handle still names the event.
    assert_eq!(call_with(&b, b_main, "SetEvent", &[theirs], "").0, 1);
    assert_eq!(poll(&b, b_main, theirs), WAIT_OBJECT_0);
    let (reopened, error) = call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], name);
    assert!(reopened != 0 && error == 0, "the name is there while B has a handle");
    for handle in [theirs, reopened] {
        assert_eq!(closes(&b, b_main, handle), (1, 0));
    }
    // The last handle closed: the name is free, a new event's.
    let (again, error) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0x100], name);
    assert!(again != 0 && error == 0, "made anew, not ERROR_ALREADY_EXISTS");
    assert_eq!(poll(&a, a_main, again), WAIT_TIMEOUT);
}

#[test]
fn a_mutex_whose_owners_handle_is_closed_is_abandoned_when_its_owner_ends() {
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let b_pid = b.shared.borrow().pid;
    let (mutex, _) = call_with(&a, a_main, "CreateMutexW", &[0, 1, 0], "");
    let process = open_process(&a, b_pid);
    let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, mutex, process, 0x200, 0, 0, 2], "");
    assert_ne!(theirs, 0);
    assert_eq!(closes(&a, a_main, mutex), (1, 0));
    assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT, "A's thread still owns it");
    thread_exited(&a, a_main, 0);
    assert_eq!(poll(&b, b_main, theirs), WAIT_ABANDONED);
}

#[test]
fn duplicate_close_source_closes_the_source() {
    let ((a, a_main), _) = two_processes(alice());
    let event = program_call(&a, a_main, "CreateEventW", &[0, 1, 0, 0]).0;
    let thread = new_thread_handle(&a, a_main);
    for handle in [event, thread] {
        let (done, _, mut memory) = program_call(&a, a_main, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, 0x200, 0, 0, 3]);
        let copy = memory.read_u32(0x200).unwrap();
        assert!(done == 1 && copy != 0 && copy != handle, "{handle:#x}");
        assert_eq!(program_call(&a, a_main, "WaitForSingleObject", &[handle, 0]).0, WAIT_FAILED, "{handle:#x} closed");
        assert_eq!(program_call(&a, a_main, "WaitForSingleObject", &[copy, 0]).0, WAIT_TIMEOUT, "{copy:#x} works");
    }
}

#[test]
fn duplicate_close_source_from_another_process_closes_the_handle_there() {
    // #330: DuplicateHandle(B, h, A, ..., DUPLICATE_CLOSE_SOURCE)
    // closed B's handle in `kobj` only; B's own state kept the number,
    // and a wait on it there was taken as signalled.
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let b_pid = b.shared.borrow().pid;
    let process = open_process(&a, b_pid);
    let (event, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0], "");
    let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, event, process, 0x200, 0, 0, 2], "");
    assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT, "B uses its handle");
    // A takes B's handle back, closing it in B.
    let (back, _) = call_with(&a, a_main, "DuplicateHandle", &[process, theirs, u32::MAX, 0x200, 0, 0, 3], "");
    assert!(back != 0 && back != event);
    assert_eq!(call_with(&b, b_main, "WaitForSingleObject", &[theirs, 0], ""), (WAIT_FAILED, ERROR_INVALID_HANDLE));
    assert_eq!(call_with(&b, b_main, "SetEvent", &[theirs], ""), (0, ERROR_INVALID_HANDLE));
    assert_eq!(closes(&b, b_main, theirs), (0, ERROR_INVALID_HANDLE));
    assert!(!b.shared.borrow().sync.shared.contains_key(&theirs));
    // A's handles to the event work on.
    assert_eq!(call_with(&a, a_main, "SetEvent", &[back], "").0, 1);
    assert_eq!(poll(&a, a_main, event), WAIT_OBJECT_0);
}

#[test]
fn a_handle_another_process_took_back_is_closed_though_never_used() {
    // #335: B had not used its handle yet (not taken into its state),
    // so nothing told it the handle was gone: the number counted as
    // one B never had, and a wait on it as signalled.
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let process = open_process(&a, b.shared.borrow().pid);
    let (event, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0], "");
    let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, event, process, 0x200, 0, 0, 2], "");
    let (back, _) = call_with(&a, a_main, "DuplicateHandle", &[process, theirs, u32::MAX, 0x200, 0, 0, 3], "");
    assert_ne!(back, 0);
    // Taken back, it is no longer B's to pass on either.
    let (again, error) = call_with(&a, a_main, "DuplicateHandle", &[process, theirs, u32::MAX, 0x200, 0, 0, 2], "");
    assert_eq!((again, error), (0, ERROR_INVALID_HANDLE));
    assert_eq!(call_with(&b, b_main, "WaitForSingleObject", &[theirs, 0], ""), (WAIT_FAILED, ERROR_INVALID_HANDLE));
    assert_eq!(closes(&b, b_main, theirs), (0, ERROR_INVALID_HANDLE));
    let b_pid = b.shared.borrow().pid;
    assert!(crate::win32::kobj::with(|k| k.get(b_pid, theirs).is_none()), "gone from the kernel objects too");
}

#[test]
fn a_wait_under_way_on_a_handle_another_process_took_back_goes_on() {
    // #335: on Windows a wait holds its object; B's wait, made again
    // after A took B's handle back, took the object's absence as
    // signalled.
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let process = open_process(&a, b.shared.borrow().pid);
    let (event, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0], "");
    let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, event, process, 0x200, 0, 0, 2], "");
    assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT);
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &b, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
    let spec = || Wait { handles: vec![theirs], ..Wait::default() };
    assert!(matches!(wait(&b, &mut threads, spec(), INFINITE), Outcome::Suspended));
    let (back, _) = call_with(&a, a_main, "DuplicateHandle", &[process, theirs, u32::MAX, 0x200, 0, 0, 3], "");
    assert_ne!(back, 0);
    // Made again, not yet set: it goes on waiting.
    assert!(matches!(wait(&b, &mut threads, spec(), INFINITE), Outcome::Suspended));
    // A new use in B fails, but the wait under way holds the event.
    assert_eq!(call_with(&b, b_main, "SetEvent", &[theirs], ""), (0, ERROR_INVALID_HANDLE));
    assert_eq!(call_with(&a, a_main, "SetEvent", &[back], "").0, 1);
    assert!(matches!(wait(&b, &mut threads, spec(), INFINITE), Outcome::Signaled(0)));
    // The wait over, B's handle is gone.
    let b_pid = b.shared.borrow().pid;
    assert!(crate::win32::kobj::with(|k| k.get(b_pid, theirs).is_none()));
    assert!(b.shared.borrow().sync.zombies.is_empty());
}

#[test]
fn a_timers_routine_lives_with_the_timer_in_any_process_until_it_is_set_again() {
    // #330: the routine is the timer's: closing the handle it was set
    // through leaves it while another handle (here another process's)
    // keeps the timer; setting the timer again anywhere replaces it.
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let b_pid = b.shared.borrow().pid;
    let process = open_process(&a, b_pid);
    let timer = program_call(&a, a_main, "CreateWaitableTimerW", &[0, 0, 0]).0;
    let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, timer, process, 0x200, 0, 0, 2], "");
    assert_ne!(theirs, 0);
    // (Due at once: a due time of 0 at 0x300.)
    assert_eq!(program_call(&a, a_main, "SetWaitableTimer", &[timer, 0x300, 0, 0x1234, 7, 0]).0, 1);
    let routine_due = |ctx: &ApiContext, thread: u32| {
        forget_closed_timers(ctx);
        ctx.shared.borrow().sync.apcs.next_due(thread).is_some()
    };
    assert!(routine_due(&a, a_main));
    assert_eq!(closes(&a, a_main, timer), (1, 0));
    assert!(routine_due(&a, a_main), "B's handle keeps the timer, and with it A's routine");
    // B sets it again without a routine: A's is gone, as a timer has
    // one routine.
    assert_eq!(program_call(&b, b_main, "SetWaitableTimer", &[theirs, 0x300, 0, 0, 0, 0]).0, 1);
    assert!(!routine_due(&a, a_main));
    assert!(!routine_due(&b, b_main));
    // B's own routine goes with the timer's last handle.
    assert_eq!(program_call(&b, b_main, "SetWaitableTimer", &[theirs, 0x300, 0, 0x1234, 7, 0]).0, 1);
    assert!(routine_due(&b, b_main));
    assert_eq!(closes(&b, b_main, theirs), (1, 0));
    assert!(!routine_due(&b, b_main));
}
