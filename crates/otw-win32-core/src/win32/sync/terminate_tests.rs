//! Tests of TerminateThread, ExitThread and the first thread's end.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::run_tests::Flat;

/// Threads for TerminateThread (#582): thread `memory.1` makes the
/// calls, `waiting` are off the CPU; `ended`: the code its own end was
/// asked with (none for the first thread, which cannot end alone);
/// `levels`: the callbacks it is in.
struct Terminating {
    memory: Flat,
    waiting: Vec<u32>,
    ended: Option<u32>,
    levels: Vec<u64>,
}
impl GuestMemory for Terminating {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.memory.1
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.waiting.clone()
    }
    fn end_thread(&mut self, code: u32) -> bool {
        if self.memory.1 == 1 || !self.levels.is_empty() {
            return false;
        }
        self.ended = Some(code);
        true
    }
    fn terminate_thread(&mut self, id: u32) -> bool {
        let Some(index) = self.waiting.iter().position(|&t| t == id) else { return false };
        self.waiting.remove(index);
        true
    }
    fn callback_levels(&self) -> Vec<u64> {
        self.levels.clone()
    }
}

fn terminating(thread: u32, waiting: Vec<u32>) -> Terminating {
    Terminating { memory: Flat(vec![0; 0x100], thread, 0), waiting, ended: None, levels: Vec::new() }
}

#[test]
fn terminate_thread_ends_a_thread_off_the_cpu_at_once() {
    // #582: a thread off the CPU (waiting to run again) ends at once:
    // its handle is signalled, GetExitCodeThread gives the code, the
    // mutex it owned is abandoned, and TerminateThread's word to it
    // goes with it.
    let ctx = ApiContext::default();
    let worker = 0x5821_0002;
    let mut memory = terminating(worker, Vec::new());
    let mutex = dispatch(&ctx, &mut memory, "CreateMutexW", &[0, 1, 0]).unwrap().value;
    let handle = new_thread_handle(&ctx, worker);
    let mut memory = terminating(1, vec![worker]);
    assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 3]).unwrap().value, 1);
    assert!(memory.waiting.is_empty(), "never run again");
    assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[handle, 0]).unwrap().value, 0, "signalled");
    assert_eq!(dispatch(&ctx, &mut memory, "GetExitCodeThread", &[handle, 0x80]).unwrap().value, 1);
    assert_eq!(memory.read_u32(0x80), Some(3));
    assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[mutex, 0]).unwrap().value, WAIT_ABANDONED_0);
    assert_eq!(crate::kernel::terminate::code_of(worker), None);
    // Once more, on the thread that ended: nothing to do.
    assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 9]).unwrap().value, 1);
    assert_eq!(memory.read_u32(0x80), Some(3));
}

#[test]
fn terminate_thread_marks_a_thread_running_elsewhere_to_end_where_it_next_looks() {
    // #582: a thread on a CPU of its own (or under this one on the host
    // stack) is marked: it ends where its runner next looks (its call
    // returning, its next one, its own code taken back), and only then
    // is its handle signalled, with the code first given.
    let ctx = ApiContext::default();
    let worker = 0x5821_0003;
    let handle = new_thread_handle(&ctx, worker);
    let mut memory = terminating(1, Vec::new());
    assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 4]).unwrap().value, 1);
    assert_eq!(crate::kernel::terminate::code_of(worker), Some(4));
    assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[handle, 0]).unwrap().value, WAIT_TIMEOUT, "not ended yet");
    assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 5]).unwrap().value, 1);
    assert_eq!(crate::kernel::terminate::code_of(worker), Some(4), "the first code stays");
    // Its runner ends it with the code it was given.
    thread_exited(&ctx, worker, 4);
    assert_eq!(crate::kernel::terminate::code_of(worker), None);
    assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[handle, 0]).unwrap().value, 0);
}

#[test]
fn terminate_thread_on_itself_ends_the_thread_as_the_call_returns() {
    // #582: TerminateThread(GetCurrentThread(), code) ends the caller as
    // ExitThread would; the first thread alone ends its process with
    // the code (as with ExitThread there); inside a callback the thread
    // is marked, to end once out of it.
    let ctx = ApiContext::default();
    let mut memory = terminating(0x5821_0005, Vec::new());
    let outcome = dispatch(&ctx, &mut memory, "TerminateThread", &[0xFFFF_FFFE, 7]).unwrap();
    assert_eq!((outcome.value, outcome.exit_code, memory.ended), (1, None, Some(7)));
    let mut memory = terminating(1, Vec::new());
    let outcome = dispatch(&ctx, &mut memory, "TerminateThread", &[0xFFFF_FFFE, 0x345]).unwrap();
    assert_eq!(outcome.exit_code, Some(0x345));
    let mut memory = terminating(0x5821_0006, Vec::new());
    memory.levels = vec![0x1000];
    let outcome = dispatch(&ctx, &mut memory, "TerminateThread", &[0xFFFF_FFFE, 8]).unwrap();
    assert_eq!((outcome.value, outcome.exit_code, memory.ended), (1, None, None));
    assert_eq!(crate::kernel::terminate::code_of(0x5821_0006), Some(8));
    crate::kernel::terminate::forget(0x5821_0006);
}

#[test]
fn terminate_thread_refuses_what_is_no_thread() {
    let ctx = ApiContext::default();
    let mut memory = terminating(1, Vec::new());
    let event = dispatch(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]).unwrap().value;
    for handle in [event, 0x1234] {
        assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 1]).unwrap().value, 0);
        assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_HANDLE);
    }
}

#[test]
fn a_thread_off_the_cpu_another_process_ended_is_never_run_again() {
    // #582: TerminateThread from another process (OpenThread) only
    // marks the thread; off the CPU here, the next look for threads to
    // run ends it instead.
    let ctx = ApiContext::default();
    let worker = 0x5821_0007;
    let handle = new_thread_handle(&ctx, worker);
    crate::kernel::terminate::mark(worker, 9);
    let mut memory = terminating(1, vec![worker]);
    assert!(run_ready_threads(&ctx, &mut memory));
    assert!(memory.waiting.is_empty());
    assert_eq!(dispatch(&ctx, &mut memory, "GetExitCodeThread", &[handle, 0x80]).unwrap().value, 1);
    assert_eq!(memory.read_u32(0x80), Some(9));
    assert_eq!(crate::kernel::terminate::code_of(worker), None);
}

#[test]
fn terminate_thread_on_a_started_programs_first_thread_ends_the_program() {
    // #582: the hThread of CreateProcess's PROCESS_INFORMATION, the
    // program's only thread: the program ends with the code, as
    // TerminateProcess ends it.
    let ctx = ApiContext::default();
    let child = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let thread = Some(crate::win32::tid::first_thread(child));
    let handle = create(&ctx, None, Object::Process { pid: child, exit: None, thread });
    let mut memory = terminating(1, Vec::new());
    assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 44]).unwrap().value, 1);
    assert_eq!(crate::win32::kobj::exit_code(child), Some(44));
    assert!(crate::win32::kobj::terminated(child));
}

#[test]
fn terminate_thread_on_a_started_programs_first_thread_leaves_its_other_threads_running() {
    // #594: a started program with other threads goes on when its first
    // thread is ended (PROCESS_INFORMATION.hThread): its first thread is
    // marked, as another process's thread is, and the program is not
    // ended.
    let ctx = ApiContext::default();
    let child = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let first = crate::win32::tid::first_thread(child);
    let other = crate::win32::tid::new_thread(child);
    let handle = create(&ctx, None, Object::Process { pid: child, exit: None, thread: Some(first) });
    let mut memory = terminating(1, Vec::new());
    assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 45]).unwrap().value, 1);
    assert_eq!(crate::kernel::terminate::code_of(first), Some(45));
    assert_eq!(crate::kernel::terminate::code_of(other), None);
    assert_eq!(crate::win32::kobj::exit_code(child), None);
    assert!(!crate::win32::kobj::terminated(child));
    crate::kernel::terminate::forget(first);
    crate::win32::tid::process_ended(child);
}

/// The first thread (1) of a process ending as a thread (#594), with
/// `waiting` threads off the CPU, each with the runs it takes before
/// it ends and its exit code; `workers_until`: threads on CPUs of
/// their own run until then; `stop_at`: the process ends otherwise
/// then (ExitProcess elsewhere).
struct Lingering {
    memory: Flat,
    waiting: Vec<(u32, u32, u32)>,
    ran: Vec<u32>,
    workers_until: Option<std::time::Instant>,
    stop_at: Option<std::time::Instant>,
}
impl GuestMemory for Lingering {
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
        1
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.waiting.iter().map(|t| t.0).collect()
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        let index = self.waiting.iter().position(|t| t.0 == id)?;
        self.ran.push(id);
        self.waiting[index].1 -= 1;
        if self.waiting[index].1 > 0 {
            return Some(ThreadRun::Waiting);
        }
        let (_, _, code) = self.waiting.remove(index);
        Some(ThreadRun::Exited(code))
    }
    fn end_thread(&mut self, _code: u32) -> bool {
        false
    }
    fn others_running(&self) -> bool {
        self.workers_until.is_some_and(|until| std::time::Instant::now() < until)
    }
    fn stopping(&self) -> bool {
        self.stop_at.is_some_and(|at| std::time::Instant::now() >= at)
    }
}

fn lingering(waiting: Vec<(u32, u32, u32)>) -> (ApiContext, Lingering) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().main_thread = 1;
    (ctx, Lingering { memory: Flat(vec![0; 0x100], 1, 0), waiting, ran: Vec::new(), workers_until: None, stop_at: None })
}

#[test]
fn the_first_threads_exit_thread_leaves_the_process_to_its_other_threads() {
    // #594: on Windows a process ends when its last thread ends. The
    // first thread's ExitThread(1) ends it as a thread (its handle
    // signalled with 1) and runs the others until none is left: the
    // process ends with the last one's code.
    let (ctx, mut memory) = lingering(vec![(0x5940_0002, 3, 0x58), (0x5940_0003, 5, 0x59)]);
    let first = new_thread_handle(&ctx, 1);
    let outcome = dispatch(&ctx, &mut memory, "ExitThread", &[1]).unwrap();
    assert_eq!(outcome.exit_code, Some(0x59), "the last thread's code");
    assert!(memory.waiting.is_empty(), "every other thread ran to its end");
    assert_eq!(memory.ran.iter().filter(|&&t| t == 0x5940_0003).count(), 5);
    assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[first, 0]).unwrap().value, 0, "the first thread's handle is signalled");
    assert_eq!(dispatch(&ctx, &mut memory, "GetExitCodeThread", &[first, 0x80]).unwrap().value, 1);
    assert_eq!(memory.read_u32(0x80), Some(1));
}

#[test]
fn the_first_thread_alone_ends_its_process_with_its_own_code() {
    let (ctx, mut memory) = lingering(Vec::new());
    assert_eq!(dispatch(&ctx, &mut memory, "ExitThread", &[7]).unwrap().exit_code, Some(7));
    // TerminateThread(GetCurrentThread()) the same (#582).
    let (ctx, mut memory) = lingering(Vec::new());
    assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[0xFFFF_FFFE, 8]).unwrap().exit_code, Some(8));
}

#[test]
fn the_first_threads_terminate_thread_on_itself_leaves_the_process_to_its_others() {
    let (ctx, mut memory) = lingering(vec![(0x5940_0004, 2, 0x5A)]);
    let outcome = dispatch(&ctx, &mut memory, "TerminateThread", &[0xFFFF_FFFE, 2]).unwrap();
    assert_eq!((outcome.value, outcome.exit_code), (1, Some(0x5A)));
    assert!(memory.waiting.is_empty());
}

#[test]
fn the_first_thread_waits_for_threads_on_cpus_of_their_own() {
    // #594: with threads on CPUs of their own the first thread waits
    // (without the lock) until none runs any more.
    let (ctx, mut memory) = lingering(Vec::new());
    let after = std::time::Duration::from_millis(150);
    memory.workers_until = Some(std::time::Instant::now() + after);
    let started = std::time::Instant::now();
    assert_eq!(first_thread_ends(&ctx, &mut memory, 3), 3);
    assert!(started.elapsed() >= after, "it returned before the other threads ended");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn the_first_thread_stops_waiting_for_the_others_when_the_process_ends_otherwise() {
    // #594: another thread's ExitProcess (or the process ended from
    // outside) while the first waits for the last thread: it returns,
    // and the runner ends the process as that asked.
    let (ctx, mut memory) = lingering(vec![(0x5940_0005, u32::MAX, 0)]);
    memory.stop_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
    let started = std::time::Instant::now();
    first_thread_ends(&ctx, &mut memory, 4);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(memory.waiting.len(), 1, "the other thread did not end");
}
