//! What DLLs are told as a process and its threads end (#2620), against
//! what Windows printed (`testdata/exit2620-windows.txt`, the probe
//! `scripts/windows-oracle/exit2620.c`): each kept line is played again
//! through the calls the probe makes, in a 64-bit and in a 32-bit process.
//! Then what Windows leaves to chance, and what OTW does of its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::kernel::memory::ThreadRun;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::LoadedModule;

const WINDOWS: &str = include_str!("testdata/exit2620-windows.txt");

const SELF: u64 = u64::MAX;
const ANSWER: u32 = 0x12_0000;
const TEXT: u32 = 0x12_1000;
const SECTION: u32 = 0x12_2000;
const LOCK: u32 = 0x12_2100;
const TABLE: u32 = 0x12_2200;

/// The DLLs: where each is, its DllMain at +0x10, its TLS callback +0x20.
const ONE: u32 = 0x1000_0000;
const TWO: u32 = 0x1100_0000;
const THREE: u32 = 0x1200_0000;
const LATE: u32 = 0x1300_0000;
const MAIN: u32 = 0x10;
const TLS: u32 = 0x20;
/// The program's own functions.
const AT_EXIT: u32 = 0x40_1000;
const EXITS: u32 = 0x40_2000;
const WORK: u32 = 0x40_3000;

/// Thread ids nobody else's test has: the list of suspended threads is
/// the whole system's.
static NEXT: AtomicU32 = AtomicU32::new(0x2620_0000);

fn id() -> u32 {
    NEXT.fetch_add(4, Ordering::Relaxed)
}

/// The probe's process: its memory, its threads one at a time, and its
/// DLLs' code.
struct Process {
    memory: Sparse,
    ctx: ApiContext,
    wide: bool,
    /// What the DLL `three` (or `late`) does as it is told what.
    acts: Option<(u32, u32, &'static str)>,
    first: u32,
    thread: u32,
    /// The last thread made.
    made: u32,
    /// Calls into the program under way.
    depth: u32,
    /// The running thread ends as its call returns, with this code.
    leaves: Option<u32>,
    /// The first thread's wait runs this one.
    waiting: Option<u32>,
    /// The next wait takes the running thread off the CPU.
    comes_off: bool,
    ended: Option<u32>,
    lines: Vec<String>,
    mutex: u64,
    worker: u64,
    work: u64,
}

impl GuestMemory for Process {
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
        self.memory.ptr_size()
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        if self.stopping() {
            return None;
        }
        self.depth += 1;
        let value = self.code(func, args);
        self.depth -= 1;
        (!self.stopping()).then_some(value)
    }
    fn callback_levels(&self) -> Vec<u64> {
        vec![0; self.depth as usize]
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let args: Vec<u64> = args.iter().map(|&arg| arg.into()).collect();
        self.call_guest_wide(func, &args).map(|value| value as u32)
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn create_thread(&mut self, _entry: u32, _param: u32, _stack: u32) -> Option<u32> {
        self.made = id();
        Some(self.made)
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.waiting.into_iter().collect()
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        self.waiting = None;
        let before = core::mem::replace(&mut self.thread, id);
        self.begins();
        self.say("the other thread returns");
        self.kernel("ExitThread", &[11]);
        self.thread = before;
        self.leaves.take().map(ThreadRun::Exited)
    }
    fn suspend_thread(&mut self) -> bool {
        core::mem::take(&mut self.comes_off)
    }
    fn end_thread(&mut self, code: u32) -> bool {
        if self.thread == self.first || self.depth > 0 {
            return false;
        }
        self.leaves = Some(code);
        true
    }
    fn end_process(&mut self, code: u32) -> bool {
        self.ended.get_or_insert(code);
        true
    }
    fn stopping(&self) -> bool {
        self.ended.is_some() || sync::leaving(self)
    }
}

impl Process {
    fn new(wide: bool, acts: Option<(u32, u32, &'static str)>) -> Self {
        let ctx = ApiContext::default();
        let first = id();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.main_thread = first;
        }
        let mut process = Process {
            memory: Sparse::new(if wide { 8 } else { 4 }),
            ctx,
            wide,
            acts,
            first,
            thread: first,
            made: 0,
            depth: 0,
            leaves: None,
            waiting: None,
            comes_off: false,
            ended: None,
            lines: Vec::new(),
            mutex: 0,
            worker: 0,
            work: 0,
        };
        for (base, name, tls) in [(ONE, "one.dll", true), (TWO, "two.dll", true), (THREE, "three.dll", false)] {
            process.load(base, name, tls);
        }
        process.lines.clear();
        process
    }

    fn say(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    /// DLL `name` is loaded and told so.
    fn load(&mut self, base: u32, name: &str, tls: bool) {
        self.ctx.modules.borrow_mut().push(LoadedModule {
            name: name.into(),
            image_base: base,
            size: 0x1000,
            entry: base + MAIN,
            tls_callbacks: if tls { vec![base + TLS] } else { Vec::new() },
            thread_local: tls,
            ..Default::default()
        });
        let ctx = self.ctx.clone();
        if attach(&ctx, self, base).is_some() {
            initialised(&ctx, base);
        }
    }

    /// A call of the program's or a DLL's: its value and the last error,
    /// 1234 before.
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        assert_eq!(self.ended, None, "{name}: no code runs once the process has ended");
        let (ctx, wide) = (self.ctx.clone(), self.wide);
        ctx.set_thread_error(self, wide, 1234);
        sync::whole_slice(&ctx);
        let outcome = SystemCalls::call(&ctx, self, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0).unwrap_or_else(|| panic!("{name}"));
        if let Some(code) = outcome.exit_code {
            self.ended.get_or_insert(code);
        }
        let error = ctx.shared.borrow().last_error;
        (outcome.wide.unwrap_or(outcome.value.into()), error)
    }

    fn kernel(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("KERNEL32.dll", name, args)
    }

    /// The code of the DLLs and of the program.
    fn code(&mut self, func: u32, args: &[u64]) -> u64 {
        match func {
            AT_EXIT => {
                self.say("atexit");
                return 0;
            }
            EXITS => return self.kernel("ExitProcess", &[12]).0,
            _ => {}
        }
        let (base, reason) = (args[0] as u32, args[1] as u32);
        let name = self.ctx.modules.borrow().iter().find(|m| m.image_base == base).unwrap().name.trim_end_matches(".dll").to_owned();
        let main = func == base + MAIN;
        assert!(main || func == base + TLS);
        let told = ["PD", "PA", "TA", "TD"][reason as usize];
        let other = if self.thread == self.first { "" } else { "o" };
        self.say(format!("{name}.{}:{told}{}{other}", if main { "main" } else { "tls" }, u32::from(args[2] != 0)));
        if let Some((_, _, what)) = self.acts.filter(|&(of, at, _)| main && of == base && at == reason) {
            self.act(what);
        }
        1
    }

    /// What `exit2620dll.c` does for `what`.
    fn act(&mut self, what: &str) {
        self.say(format!("does {what}"));
        match what {
            "exitprocess" => drop(self.kernel("ExitProcess", &[14])),
            "exitthread" => drop(self.kernel("ExitThread", &[16])),
            // (As `unload` leaves a DLL whose memory it gave back.)
            "two-goes" => self.ctx.modules.borrow_mut().iter_mut().find(|m| m.image_base == TWO).unwrap().going = true,
            "terminate" => drop(self.kernel("TerminateProcess", &[SELF, 15])),
            "thread" => {
                let worker = self.worker;
                let waited = self.kernel("WaitForSingleObject", &[worker, u32::MAX.into()]).0;
                self.kernel("GetExitCodeThread", &[worker, ANSWER.into()]);
                let code = self.read_u32(ANSWER).unwrap();
                self.say(format!("waited {waited:x}, its code {code}"));
            }
            "try" => {
                let section = self.kernel("TryEnterCriticalSection", &[SECTION.into()]).0;
                self.say(format!("section {section}"));
                let lock = self.kernel("TryAcquireSRWLockExclusive", &[LOCK.into()]).0 & 0xFF;
                self.say(format!("srw {lock}"));
            }
            "section" => drop(self.kernel("EnterCriticalSection", &[SECTION.into()])),
            "srw" => drop(self.kernel("AcquireSRWLockExclusive", &[LOCK.into()])),
            "srw-shared" => drop(self.kernel("AcquireSRWLockShared", &[LOCK.into()])),
            "mutex" => {
                let mutex = self.mutex;
                let waited = self.kernel("WaitForSingleObject", &[mutex, u32::MAX.into()]).0;
                self.say(format!("waited {waited:x}"));
            }
            "create" => {
                let (thread, error) = self.kernel("CreateThread", &[0, 0, WORK.into(), 0, 0, 0]);
                self.say(format!("created {thread}, error {error}"));
            }
            "state" => {
                let shutdown = self.call("ntdll.dll", "RtlDllShutdownInProgress", &[]).0;
                self.kernel("GetExitCodeProcess", &[SELF, ANSWER.into()]);
                let code = self.read_u32(ANSWER).unwrap();
                self.say(format!("shutdown {shutdown}, exit code {code}"));
            }
            "item-wait" => {
                let work = self.work;
                self.kernel("WaitForThreadpoolWorkCallbacks", &[work, 0]);
            }
            "file" => {
                let size = ::std::fs::metadata(crate::win32::crt::drive_root().join("s.txt")).unwrap().len();
                self.say(format!("its size {size}"));
            }
            _ => panic!("{what}"),
        }
        if !self.stopping() && self.leaves.is_none() {
            self.say(format!("done {what}"));
        }
    }

    /// A thread of the program's is made, and runs from here on.
    fn starts(&mut self, what: &str) {
        self.say(format!("thread {what}"));
        self.worker = self.kernel("CreateThread", &[0, 0, WORK.into(), 0, 0, 0]).0;
        assert_ne!(self.worker, 0);
        self.thread = self.made;
    }

    fn begins(&mut self) {
        let ctx = self.ctx.clone();
        thread_begins(&ctx, self);
    }

    /// The running thread leaves with `code`, and is gone.
    fn returns(&mut self, code: u64) {
        self.kernel("ExitThread", &[code]);
        self.goes();
    }

    fn goes(&mut self) {
        // (Marked inside a callback, it ends out of it: as its runner does.)
        let marked = crate::kernel::terminate::code_of(self.thread);
        if let Some(code) = self.leaves.take().or(marked) {
            let ctx = self.ctx.clone();
            crate::kernel::terminate::forget(self.thread);
            sync::thread_exited(&ctx, self.thread, code);
            self.thread = self.first;
        }
    }

    /// `thread WHAT ended: ...`, as the first thread finds it.
    fn ended_line(&mut self, what: &str) {
        let worker = self.worker;
        let waited = self.kernel("WaitForSingleObject", &[worker, 0]).0;
        self.kernel("GetExitCodeThread", &[worker, ANSWER.into()]);
        let code = self.read_u32(ANSWER).unwrap();
        self.say(format!("thread {what} ended: {waited}, {code:x}"));
    }

    /// A thread that holds a critical section, an SRW lock and a mutex.
    fn held(&mut self) {
        self.kernel("InitializeCriticalSection", &[SECTION.into()]);
        self.starts("holds");
        self.begins();
        self.kernel("EnterCriticalSection", &[SECTION.into()]);
        self.kernel("AcquireSRWLockExclusive", &[LOCK.into()]);
        self.mutex = self.kernel("CreateMutexA", &[0, 1, 0]).0;
        self.thread = self.first;
    }

    fn text(&mut self, at: u32, text: &str) -> u64 {
        self.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
        at.into()
    }

    /// What the program does in `case`.
    fn plays(&mut self, case: &str) {
        match case {
            "exitprocess" => drop(self.kernel("ExitProcess", &[5])),
            "worker" => {
                self.starts("ends");
                self.begins();
                self.kernel("ExitProcess", &[6]);
            }
            "native" => drop(self.call("ntdll.dll", "RtlExitUserProcess", &[7])),
            "exitthread" => drop(self.kernel("ExitThread", &[10])),
            "exitthread-later" => {
                self.starts("goes on");
                self.waiting = Some(self.thread);
                self.thread = self.first;
                self.kernel("ExitThread", &[10]);
            }
            "callback" => drop(self.call_guest_wide(EXITS, &[])),
            "terminate" => drop(self.kernel("TerminateProcess", &[SELF, 17])),
            "ucrt-exit" | "ucrt-_exit" | "ucrt-quick_exit" => {
                self.call("ucrtbase.dll", "_crt_atexit", &[AT_EXIT.into()]);
                self.call("ucrtbase.dll", &case[5..], &[19]);
            }
            "msvcrt-_exit" => drop(self.call("msvcrt.dll", "_exit", &[19])),
            "msvcrt-abort" => drop(self.call("msvcrt.dll", "abort", &[])),
            "attach-exits" => {
                // (Its case has no `three`.)
                self.ctx.modules.borrow_mut().retain(|m| m.image_base != THREE);
                self.load(LATE, "late.dll", false);
            }
            "free-exits" => {
                // (As `unload` tells a DLL.)
                let ctx = self.ctx.clone();
                ctx.modules.borrow_mut().iter_mut().find(|m| m.image_base == THREE).unwrap().going = true;
                telling(&ctx, self, |memory| memory.call_guest(THREE + MAIN, &[THREE, 0, 0]));
            }
            "threads" => {
                self.starts("returns");
                self.begins();
                self.returns(3);
                self.ended_line("returns");
            }
            "threads-quiet" => {
                self.load(LATE, "late.dll", false);
                self.lines.clear();
                for (dll, tls) in [(LATE, false), (TWO, true)] {
                    assert_eq!(self.kernel("DisableThreadLibraryCalls", &[dll.into()]), (1, 1234), "{tls}");
                }
                self.plays("threads");
                self.plays("exitprocess");
            }
            "threads-terminated" => {
                self.starts("waits");
                self.begins();
                self.thread = self.first;
                let worker = self.worker;
                let terminated = self.kernel("TerminateThread", &[worker, 9]).0;
                self.say(format!("terminated {terminated}"));
                let ctx = self.ctx.clone();
                sync::thread_exited(&ctx, self.made, 9);
                self.plays("exitprocess");
            }
            "in-exits" | "in-leaves" => {
                self.starts("returns");
                self.begins();
                self.goes();
            }
            "out-exits" | "out-leaves" => {
                self.starts("returns");
                self.begins();
                self.returns(3);
            }
            "out-state" => self.plays("threads"),
            "loading" => {
                self.starts("loads");
                let (ctx, worker) = (self.ctx.clone(), self.thread);
                self.ctx.modules.borrow_mut().push(LoadedModule {
                    name: "late.dll".into(),
                    image_base: LATE,
                    size: 0x1000,
                    entry: LATE + MAIN,
                    attached: Some(0),
                    ..Default::default()
                });
                begins(&ctx, LATE);
                telling(&ctx, self, |memory| {
                    // (`memory` is this process: the first thread runs
                    // while `late` is in its DllMain.)
                    assert_eq!(memory.current_thread(), worker);
                });
                ctx.shared.borrow_mut().dll_notices.telling.push(worker);
                self.lines.clear();
                self.thread = self.first;
                self.comes_off = true;
                self.kernel("ExitProcess", &[5]);
                assert_eq!((self.ended, self.lines.len()), (None, 0), "it waits for the DllMain");
                assert!(!crate::kernel::suspend::asked(worker));
                ctx.shared.borrow_mut().dll_notices.telling.clear();
                initialised(&ctx, LATE);
                self.kernel("ExitProcess", &[5]);
            }
            "busy-item-wait" => {
                self.work = self.kernel("CreateThreadpoolWork", &[WORK.into(), 0, 0]).0;
                let work = self.work;
                self.kernel("SubmitThreadpoolWork", &[work]);
                self.plays("exitprocess");
            }
            "stream" => {
                let (name, mode, text) = (self.text(TEXT, "C:\\s.txt"), self.text(TEXT + 0x100, "w"), self.text(TEXT + 0x200, "kept"));
                let file = self.call("ucrtbase.dll", "fopen", &[name, mode]).0;
                assert_ne!(file, 0);
                self.call("ucrtbase.dll", "fputs", &[text, file]);
                self.plays("exitprocess");
                assert_eq!(::std::fs::read(crate::win32::crt::drive_root().join("s.txt")).unwrap(), b"kept", "written once they were told");
            }
            "onexit-table" => {
                let width = self.ptr_size();
                let block = self.call("msvcrt.dll", "malloc", &[u64::from(2 * width)]).0;
                self.write_ptr(TABLE, block).unwrap();
                self.write_ptr(TABLE + 8, block).unwrap();
                for i in 0..5 {
                    let function = u64::from(if i & 1 == 0 { AT_EXIT } else { EXITS });
                    let given = self.call("msvcrt.dll", "__dllonexit", &[function, TABLE.into(), u64::from(TABLE + 8)]).0;
                    let (begin, end) = (self.read_ptr(TABLE).unwrap() as u32, self.read_ptr(TABLE + 8).unwrap() as u32);
                    let last = self.read_ptr(end - width).unwrap();
                    let room = self.ctx.shared.borrow().heap.size_of(begin).unwrap();
                    self.say(format!(
                        "added {}, {} in it, last is it {}, room for them {}",
                        u32::from(given == function),
                        (end - begin) / width,
                        u32::from(last == function),
                        u32::from(room >= end - begin)
                    ));
                }
                let begin = self.read_ptr(TABLE).unwrap() as u32;
                let there = (self.read_ptr(begin), self.read_ptr(begin + width)) == (Some(AT_EXIT.into()), Some(EXITS.into()));
                self.say(format!("the first is there {}", u32::from(there)));
            }
            _ => {
                assert!(case.starts_with("detach-"), "{case}");
                self.held();
                self.plays("exitprocess");
            }
        }
    }
}

/// What `three` or `late` does in `case`.
fn acts(case: &'static str) -> Option<(u32, u32, &'static str)> {
    Some(match case {
        "attach-exits" => (LATE, DLL_PROCESS_ATTACH, "exitprocess"),
        "free-exits" => (THREE, DLL_PROCESS_DETACH, "exitprocess"),
        "in-exits" => (THREE, DLL_THREAD_ATTACH, "exitprocess"),
        "in-leaves" => (THREE, DLL_THREAD_ATTACH, "exitthread"),
        "out-exits" => (THREE, DLL_THREAD_DETACH, "exitprocess"),
        "out-leaves" => (THREE, DLL_THREAD_DETACH, "exitthread"),
        "out-state" => (THREE, DLL_THREAD_DETACH, "state"),
        "busy-item-wait" => (THREE, DLL_PROCESS_DETACH, "item-wait"),
        "stream" => (THREE, DLL_PROCESS_DETACH, "file"),
        _ => (THREE, DLL_PROCESS_DETACH, case.strip_prefix("detach-")?),
    })
}

fn replay(wide: bool) {
    let mut cases = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let (case, lines) = line.split_once(": ").unwrap();
        let _drive = crate::win32::crt::TestDir::drive(&format!("exit2620-{case}-{}", if wide { 64 } else { 32 }));
        let mut process = Process::new(wide, acts(case));
        process.plays(case);
        if let Some(code) = process.ended {
            process.say(format!("exit code {code:x}"));
            process_ended(&process.ctx);
        }
        assert_eq!(process.lines.join(" | "), lines, "{case}, 64-bit {wide}");
        cases += 1;
    }
    assert_eq!(cases, 37);
}

#[test]
fn dlls_are_told_as_on_windows_in_a_64_bit_process() {
    replay(true);
}

#[test]
fn dlls_are_told_as_on_windows_in_a_32_bit_process() {
    replay(false);
}

/// The threads an ExitProcess stops run none of their code while the DLLs
/// are told, and nothing is kept of them afterwards.
#[test]
fn the_other_threads_stay_stopped_until_the_process_has_ended() {
    let mut process = Process::new(true, None);
    process.held();
    let worker = process.made;
    process.kernel("ExitProcess", &[5]);
    assert!(crate::kernel::suspend::asked(worker));
    assert!(!crate::kernel::suspend::asked(process.first));
    process.ctx.ended();
    assert!(!crate::kernel::suspend::asked(worker));
}

/// A DllMain that never ends keeps ExitProcess on Windows for good; here
/// it goes on without that DLL once it has looked often enough.
#[test]
fn a_dllmain_that_never_ends_is_not_waited_for_for_good() {
    let mut process = Process::new(false, None);
    process.starts("loads");
    let worker = process.thread;
    process.thread = process.first;
    process.lines.clear();
    {
        let mut shared = process.ctx.shared.borrow_mut();
        shared.dll_notices.telling.push(worker);
        shared.dll_notices.looks = LOADER_ROUNDS;
    }
    process.kernel("ExitProcess", &[5]);
    assert_eq!((process.ended, process.lines.len()), (Some(5), 5));
    process_ended(&process.ctx);
}

/// A thread that ends the process while another does so already waits to
/// be stopped, and changes nothing.
#[test]
fn the_first_to_end_the_process_ends_it() {
    let mut process = Process::new(true, None);
    process.starts("ends");
    process.begins();
    process.lines.clear();
    process.ctx.shared.borrow_mut().dll_notices.ender = Some((process.first, 5));
    process.comes_off = true;
    process.kernel("ExitProcess", &[6]);
    assert_eq!((process.ended, process.lines.len()), (None, 0));
    process.thread = process.first;
    process.kernel("ExitProcess", &[5]);
    assert_eq!((process.ended, process.lines.len()), (Some(5), 5));
    process_ended(&process.ctx);
}

/// Two threads that leave at the same time, the process's last: whichever
/// is done later ends the process, and the DLLs are told.
#[test]
fn the_last_of_two_threads_leaving_at_once_tells_of_the_processs_end() {
    let mut process = Process::new(true, None);
    let ctx = process.ctx.clone();
    process.starts("goes on");
    let worker = process.thread;
    process.begins();
    sync::thread_exited(&ctx, process.first, 0);
    process.starts("goes on");
    process.begins();
    // The other is being told of its end meanwhile, then has been.
    ctx.shared.borrow_mut().dll_notices.leaving.insert(worker);
    assert_eq!(others(&ctx, &process).into_iter().collect::<Vec<_>>(), [worker]);
    ctx.shared.borrow_mut().dll_notices.leaving.clear();
    ctx.shared.borrow_mut().dll_notices.left.insert(worker);
    process.lines.clear();
    assert_eq!(thread_ends(&ctx, &mut process, 3), Leave::Ends);
    assert_eq!(process.lines, ["three.main:PD1o", "two.tls:PD0o", "two.main:PD1o", "one.tls:PD0o", "one.main:PD1o"]);
}

/// A 32-bit program told Windows 95 has its threads return to the
/// kernel's own thunk, not through ExitThread; a thread OTW made for a
/// callback does too, and no DLL hears of that one.
#[test]
fn a_thread_that_returns_to_the_kernel_is_told_of_and_otws_own_is_not() {
    let mut process = Process::new(false, None);
    let ctx = process.ctx.clone();
    process.starts("returns");
    process.begins();
    process.lines.clear();
    assert_eq!(ctx.thread_returned(&mut process, 3), None);
    assert_eq!(process.lines.len(), 5);
    assert_eq!(process.lines[0], "three.main:TD0o");
    process.leaves = Some(3);
    process.goes();
    let own = own_thread(&ctx, &mut process, WORK, 0, 0x1_0000).unwrap();
    process.thread = own;
    process.lines.clear();
    assert_eq!(ctx.thread_returned(&mut process, 0), None);
    assert!(process.lines.is_empty());
    // It counts as a thread of the process while it is there.
    process.thread = process.first;
    assert!(others(&ctx, &process).contains(&own));
    // The first thread's return ends the process.
    sync::thread_exited(&ctx, own, 0);
    assert_eq!(ctx.thread_returned(&mut process, 9), None);
    assert_eq!(process.lines.len(), 8, "{:?}", process.lines);
    assert_eq!(process.lines[7], "one.main:PD1");
}

/// A DLL that went while the others were being told of the process's end
/// is not called: its memory may be gone (#2879).
#[test]
fn a_dll_that_went_while_the_others_were_told_is_not_called() {
    for wide in [true, false] {
        let mut process = Process::new(wide, Some((THREE, 0, "two-goes")));
        process.kernel("ExitProcess", &[5]);
        assert_eq!(process.ended, Some(5));
        assert_eq!(process.lines, ["three.main:PD1", "does two-goes", "done two-goes", "one.tls:PD0", "one.main:PD1"], "{wide}");
        process_ended(&process.ctx);
    }
}

/// The DLLs the program was started with that the loader did not
/// initialise (a Windows 95 system DLL's private entry point) hear
/// nothing, nor does one loaded as the process ends.
#[test]
fn a_dll_that_was_not_initialised_is_told_nothing() {
    let mut process = Process::new(true, None);
    process.ctx.modules.borrow_mut().iter_mut().find(|m| m.image_base == TWO).unwrap().attached = None;
    process.starts("returns");
    process.begins();
    process.returns(3);
    process.kernel("ExitProcess", &[5]);
    assert!(!process.lines.iter().any(|line| line.starts_with("two")), "{:?}", process.lines);
    assert!(process.lines.iter().any(|line| line == "one.main:PD1"));
}
