//! What another process asks of a program's memory is answered while all
//! the program's threads are held suspended, one of them stopped in its
//! own code, or asleep inside a callback (#1545). The programs are a few
//! instructions each, run on the emulated CPU, 32-bit, 64-bit and ARM64,
//! with their threads taking turns and on CPUs of their own.
//!
//! No clock: a request nobody serves fails (`remote::ask` gives up), and
//! the asker's second wake, the one 20 ms later that hides a first one
//! that reached nobody, is off.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::sync::mpsc::{channel, Receiver};
use ::std::time::Duration;

use super::*;
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::{testing::pe_for_machine, ImportName};
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{kobj, remote, spawn, sync, tid};

/// Such programs ended by another process (#2745).
#[path = "vm_ended_tests.rs"]
mod ended;

const I386: u16 = 0x14C;
const AMD64: u16 = 0x8664;
const ARM64: u16 = 0xAA64;

const BASE: u32 = 0x40_0000;
/// Where a program's parts are, in the page `program` adds to its image.
const ENTRY: u32 = 0x2000;
const ROUTINE: u32 = 0x2100;
const COUNT: u32 = 0x2200;
const DATA: u32 = 0x2210;

const IMPORTS: [&str; 5] = ["ExitProcess", "CreateThread", "QueueUserAPC", "SleepEx", "Sleep"];
const EXIT_PROCESS: usize = 0;
const CREATE_THREAD: usize = 1;
const QUEUE_USER_APC: usize = 2;
const SLEEP_EX: usize = 3;
const SLEEP: usize = 4;

const CREATE_SUSPENDED: i32 = 4;
const CURRENT_THREAD: i32 = -2;
const INFINITE: i32 = -1;

/// How often a test looks for something the target is about to do.
const LOOKS: u32 = 5000;
/// Long enough that a target that never ends fails the test, not hangs it.
const LOST: Duration = Duration::from_secs(60);

/// x86 code at `at`, in the width of `machine`.
struct Code {
    wide: bool,
    at: u32,
    slots: u32,
    bytes: Vec<u8>,
}

impl Code {
    fn new(machine: u16, at: u32, slots: u32) -> Self {
        let mut code = Self { wide: machine == AMD64, at, slots, bytes: Vec::new() };
        if code.wide {
            // sub rsp, 38h: room for six arguments, the stack aligned.
            code.bytes.extend([0x48, 0x83, 0xEC, 0x38]);
        }
        code
    }

    /// The displacement of `rva` from the end of an instruction whose
    /// last four bytes it is.
    fn relative(&mut self, rva: u32) {
        let end = self.at + self.bytes.len() as u32 + 4;
        self.bytes.extend(rva.wrapping_sub(end).to_le_bytes());
    }

    fn call(&mut self, import: usize, args: &[i32]) {
        if self.wide {
            for (index, arg) in args.iter().enumerate() {
                match index {
                    0 => self.bytes.extend([0x48, 0xC7, 0xC1]), // mov rcx, arg
                    1 => self.bytes.extend([0x48, 0xC7, 0xC2]), // mov rdx, arg
                    2 => self.bytes.extend([0x49, 0xC7, 0xC0]), // mov r8, arg
                    3 => self.bytes.extend([0x49, 0xC7, 0xC1]), // mov r9, arg
                    _ => self.bytes.extend([0x48, 0xC7, 0x44, 0x24, 8 * index as u8]), // mov qword [rsp+8*index], arg
                }
                self.bytes.extend(arg.to_le_bytes());
            }
            self.bytes.extend([0xFF, 0x15]); // call [rip+slot]
            self.relative(self.slots + 8 * import as u32);
        } else {
            for arg in args.iter().rev() {
                self.bytes.push(0x68); // push arg
                self.bytes.extend(arg.to_le_bytes());
            }
            self.bytes.extend([0xFF, 0x15]); // call [slot]
            self.bytes.extend((BASE + self.slots + 4 * import as u32).to_le_bytes());
        }
    }

    /// lock inc dword [COUNT]
    fn count(&mut self) {
        self.bytes.extend([0xF0, 0xFF, 0x05]);
        if self.wide {
            self.relative(COUNT);
        } else {
            self.bytes.extend((BASE + COUNT).to_le_bytes());
        }
    }

    /// Count for good, with no call: the code from here on.
    fn count_for_good(&mut self) {
        let from = self.bytes.len();
        self.count();
        self.bytes.push(0xEB); // jmp from
        self.bytes.push((from as i32 - self.bytes.len() as i32 - 1) as u8);
    }
}

/// A program with the `parts` (RVA, bytes) in a page of its own, starting
/// at `ENTRY`.
fn program(machine: u16, parts: impl FnOnce(u32) -> Vec<(u32, Vec<u8>)>) -> Vec<u8> {
    let mut file = pe_for_machine(machine, machine != I386, false, &[("KERNEL32.dll", &IMPORTS)], &[]);
    let slots = PeImage::parse(file.clone()).unwrap().imports[0].first_thunk_rva;
    const OPTIONAL: usize = 0x58;
    let mut put = |at: usize, value: u32| file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    let section = OPTIONAL + if machine == I386 { 0xE0 } else { 0xF0 };
    put(OPTIONAL + 16, ENTRY);
    put(OPTIONAL + 56, 0x3000); // SizeOfImage
    put(section + 8, 0x2000); // VirtualSize
    put(section + 16, 0x2000); // SizeOfRawData
    file.resize(0x200 + 0x2000, 0);
    for (rva, bytes) in parts(slots).into_iter().chain([(DATA, b"before!!".to_vec())]) {
        let at = 0x200 + (rva - 0x1000) as usize;
        file[at..at + bytes.len()].copy_from_slice(&bytes);
    }
    file
}

/// Its first thread makes a second one suspended, and counts for good.
fn counts(machine: u16) -> Vec<u8> {
    if machine == ARM64 {
        let to_count = COUNT - ENTRY;
        let words = [
            0x1000_0000 | (to_count >> 2) << 5, // adr x0, COUNT
            0xB940_0001,                        // ldr w1, [x0]
            0x1100_0421,                        // add w1, w1, #1
            0xB900_0001,                        // str w1, [x0]
            0x17FF_FFFD,                        // b (the ldr)
        ];
        return program(machine, |_| vec![(ENTRY, words.iter().flat_map(|w: &u32| w.to_le_bytes()).collect())]);
    }
    program(machine, |slots| {
        let mut main = Code::new(machine, ENTRY, slots);
        main.call(CREATE_THREAD, &[0, 0, (BASE + ROUTINE) as i32, 0, CREATE_SUSPENDED, 0]);
        main.count_for_good();
        let mut never = Code::new(machine, ROUTINE, slots);
        never.call(EXIT_PROCESS, &[1]);
        vec![(ENTRY, main.bytes), (ROUTINE, never.bytes)]
    })
}

/// Two threads that each sleep for good inside an APC, itself run by a
/// sleep: the deepest that a wait gets on a host stack.
fn sleeps_in_callbacks(machine: u16) -> Vec<u8> {
    program(machine, |slots| {
        let mut main = Code::new(machine, ENTRY, slots);
        main.call(CREATE_THREAD, &[0, 0, 0, 0, 0, 0]);
        let both = ENTRY + main.bytes.len() as u32;
        // (The second thread starts here, its stack one `sub` less deep.)
        let mut rest = Code::new(machine, both, slots);
        rest.call(QUEUE_USER_APC, &[(BASE + ROUTINE) as i32, CURRENT_THREAD, 0]);
        rest.call(SLEEP_EX, &[INFINITE, 1]);
        rest.call(EXIT_PROCESS, &[1]);
        let mut start = Code::new(machine, ENTRY, slots);
        start.call(CREATE_THREAD, &[0, 0, (BASE + both) as i32, 0, 0, 0]);
        assert_eq!(start.bytes.len(), main.bytes.len());
        start.bytes.extend(rest.bytes);
        let mut apc = Code::new(machine, ROUTINE, slots);
        apc.count();
        apc.call(SLEEP, &[INFINITE]);
        apc.call(EXIT_PROCESS, &[1]);
        vec![(ENTRY, start.bytes), (ROUTINE, apc.bytes)]
    })
}

/// A program running as a process of its own on a host thread of its own.
struct Target {
    pid: u32,
    first: u32,
    ended: Receiver<Result<u32, String>>,
}

impl Target {
    fn start(file: Vec<u8>, parallel: bool, suspended: bool) -> Self {
        let pid = kobj::with(|k| k.new_pid(0, suspended));
        Self::run(file, parallel, pid)
    }

    /// `file` as the process `pid`, made for it.
    fn run(file: Vec<u8>, parallel: bool, pid: u32) -> Self {
        let first = tid::first_thread(pid);
        let (end, ended) = channel();
        ::std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || {
                sync::idle::no_slow_look_on_this_thread();
                if parallel {
                    crate::kernel::cpu::parallel_threads_here();
                }
                let shared = Rc::new(RefCell::new(SharedState::default()));
                shared.borrow_mut().pid = pid;
                let run = || {
                    let image = PeImage::parse(file).map_err(|e| e.to_string())?;
                    let vm = Vm::with_modules_shared(vec![("ASKED.EXE".to_owned(), image)], shared.clone(), "ASKED.EXE".to_owned()).map_err(|e| e.to_string())?;
                    vm.run_owned(spawn::Leftovers::Leave).map(|result| result.exit_code).map_err(|e| e.to_string())
                };
                let result = run();
                spawn::ended(&shared, *result.as_ref().unwrap_or(&u32::MAX));
                let _ = end.send(result);
            })
            .unwrap();
        Self { pid, first, ended }
    }

    /// Wait until the first thread is stopped, held suspended, or is not.
    fn first_thread_is(&self, what: &str, stopped: bool) {
        let deadline = ::std::time::Instant::now() + LOST;
        while crate::kernel::suspend::parked(self.first).is_some() != stopped {
            assert!(::std::time::Instant::now() < deadline, "{what}");
            ::std::thread::yield_now();
        }
    }

    fn exit_code(&self) -> u32 {
        self.ended.recv_timeout(LOST).expect("the target ended").expect("the target ran")
    }
}

/// The process that asks: 64-bit, with handles to a target.
struct Asker {
    ctx: ApiContext,
    memory: Sparse,
    process: u64,
    thread: u64,
}

const BUFFER: u32 = 0x3000;
const DONE: u32 = 0x4000;

impl Asker {
    fn of(target: &Target) -> Self {
        remote::only_first_wake_on_this_thread();
        crate::leaves::register();
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.pid = kobj::with(|k| k.new_pid(0, false));
        }
        let mut asker = Self { ctx, memory: Sparse::new(8), process: 0, thread: 0 };
        asker.process = asker.call("OpenProcess", &[0x1F_FFFF, 0, u64::from(target.pid)]);
        asker.thread = asker.call("OpenThread", &[0x1F_FFFF, 0, u64::from(target.first)]);
        assert!(asker.process != 0 && asker.thread != 0);
        asker
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, "kernel32.dll", &ImportName::ByName(name.into()), &Args::from_wide(args, true), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn read(&mut self, rva: u32, len: usize) -> Vec<u8> {
        self.memory.write_bytes(BUFFER, &vec![0; len]).unwrap();
        self.memory.write_bytes(DONE, &[0; 8]).unwrap();
        let read = self.call("ReadProcessMemory", &[self.process, u64::from(BASE + rva), u64::from(BUFFER), len as u64, u64::from(DONE)]);
        assert_eq!(read, 1, "the target answered (error {})", self.ctx.shared.borrow().last_error);
        self.memory.read_bytes(BUFFER, len).unwrap()
    }

    fn write(&mut self, rva: u32, bytes: &[u8]) {
        self.memory.write_bytes(BUFFER, bytes).unwrap();
        self.memory.write_bytes(DONE, &[0; 8]).unwrap();
        let written = self.call("WriteProcessMemory", &[self.process, u64::from(BASE + rva), u64::from(BUFFER), bytes.len() as u64, u64::from(DONE)]);
        assert_eq!(written, 1, "the target answered (error {})", self.ctx.shared.borrow().last_error);
    }

    fn count(&mut self) -> u32 {
        u32::from_le_bytes(self.read(COUNT, 4).try_into().unwrap())
    }

    fn reads_and_writes(&mut self) {
        assert_eq!(self.read(DATA, 8), b"before!!");
        self.write(DATA, b"written!");
        assert_eq!(self.read(DATA, 8), b"written!");
        self.write(DATA, b"before!!");
    }

    fn suspend(&mut self) {
        assert_eq!(self.call("SuspendThread", &[self.thread]), 0);
    }

    /// SuspendThread, and `target`'s first thread has stopped. SuspendThread
    /// returns at once, and until the thread has stopped another one of the
    /// target may answer while it runs on (GetThreadContext waits for this,
    /// as on Windows).
    fn stop(&mut self, target: &Target) {
        self.suspend();
        self.sees_stopped(target);
    }

    fn sees_stopped(&self, target: &Target) {
        target.first_thread_is("the suspended thread stopped", true);
    }

    fn resume(&mut self) {
        assert_eq!(self.call("ResumeThread", &[self.thread]), 1);
    }

    /// `target`'s first thread, held, is resumed until it has counted past
    /// `held_at`, and held again (only so does it answer).
    fn runs_on(&mut self, target: &Target, held_at: u32) {
        let mut looks = 0;
        loop {
            self.resume();
            // (Suspended again before it left its stop, it runs nothing.)
            target.first_thread_is("the resumed thread left its stop", false);
            ::std::thread::yield_now();
            self.stop(target);
            if self.count() > held_at {
                break;
            }
            looks += 1;
            assert!(looks < LOOKS, "the resumed thread runs on");
        }
    }

    /// TerminateProcess: the target ends with `code`.
    fn end(mut self, target: &Target, code: u32) {
        assert_eq!(self.call("TerminateProcess", &[self.process, u64::from(code)]), 1);
        assert_eq!(target.exit_code(), code);
    }
}

impl Drop for Asker {
    fn drop(&mut self) {
        let pid = self.ctx.shared.borrow().pid;
        remote::close(pid);
        kobj::with(|k| k.close_all(pid));
    }
}

fn a_held_program_answers(machine: u16, parallel: bool) {
    let target = Target::start(counts(machine), parallel, false);
    let mut asker = Asker::of(&target);
    // Held until it is seen in its loop: it makes no call there, so only
    // a thread that is held can answer.
    let mut looks = 0;
    loop {
        asker.stop(&target);
        if asker.count() > 0 {
            break;
        }
        asker.resume();
        looks += 1;
        assert!(looks < LOOKS, "the target came to its loop");
    }
    let threads = if machine == ARM64 { 1 } else { 2 };
    assert_eq!(tid::threads_of(target.pid).len(), threads);
    asker.reads_and_writes();
    let held_at = asker.count();
    asker.reads_and_writes();
    assert_eq!(asker.count(), held_at, "a suspended thread does not run");
    // It goes on once resumed, from where it was.
    asker.runs_on(&target, held_at);
    // Ended by another while it is held.
    asker.end(&target, 0x1545);
}

#[test]
fn a_program_held_in_its_own_code_beside_a_thread_made_suspended_answers() {
    for machine in [I386, AMD64, ARM64] {
        a_held_program_answers(machine, false);
    }
}

#[test]
fn a_program_held_on_cpus_of_its_threads_own_answers() {
    for machine in [I386, AMD64, ARM64] {
        a_held_program_answers(machine, true);
    }
}

/// Suspended by another process before it had a CPU to be interrupted: its
/// first thread is held before it counts, though its code makes no call,
/// and goes on once resumed (#2794).
#[test]
fn a_program_suspended_while_it_starts_is_held_before_its_code_runs() {
    for (machine, parallel) in [(ARM64, true), (ARM64, false), (AMD64, true), (I386, true)] {
        let pid = kobj::with(|k| k.new_pid(0, false));
        assert_eq!(crate::kernel::suspend::suspend(tid::first_thread(pid)), Some(0));
        let target = Target::run(counts(machine), parallel, pid);
        let mut asker = Asker::of(&target);
        asker.sees_stopped(&target);
        assert_eq!(asker.count(), 0, "it has run none of its code");
        asker.runs_on(&target, 0);
        asker.end(&target, 0x2794);
    }
}

#[test]
fn a_program_whose_threads_all_sleep_inside_callbacks_answers_at_the_first_wake() {
    for (machine, parallel) in [(I386, false), (AMD64, false), (I386, true), (AMD64, true)] {
        let target = Target::start(sleeps_in_callbacks(machine), parallel, false);
        let mut asker = Asker::of(&target);
        let mut looks = 0;
        while asker.count() < 2 {
            looks += 1;
            assert!(looks < LOOKS, "both threads came to their callbacks");
            ::std::thread::yield_now();
        }
        for _ in 0..50 {
            asker.reads_and_writes();
        }
        asker.end(&target, 0x1545);
    }
}

#[test]
fn a_program_created_suspended_answers_and_runs_with_what_was_written() {
    for machine in [I386, AMD64] {
        let file = program(machine, |slots| {
            let mut main = Code::new(machine, ENTRY, slots);
            main.call(EXIT_PROCESS, &[5]);
            vec![(ENTRY, main.bytes)]
        });
        // The 5: after `push`, or after `sub rsp` and `mov rcx`.
        let code_at = ENTRY + if machine == I386 { 1 } else { 7 };
        let target = Target::start(file, false, true);
        while !remote::serving(target.pid) {
            assert!(target.ended.try_recv().is_err(), "it waits to be resumed");
            ::std::thread::yield_now();
        }
        let mut asker = Asker::of(&target);
        asker.reads_and_writes();
        assert_eq!(asker.read(code_at, 4), 5u32.to_le_bytes());
        asker.write(code_at, &9u32.to_le_bytes());
        asker.resume();
        assert_eq!(target.exit_code(), 9);
    }
}
