//! A thread that ends inside a callback (#2655), against what Windows
//! printed (`testdata/leave2655-windows.txt`, the probe
//! `scripts/windows-oracle/leave2655.c`): each kept line is played again
//! through the calls the probe makes, in a 64-bit and in a 32-bit process.
//! [`Process`] does what a runner does with a thread marked in a callback
//! (the runners' own part has its tests beside them).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::kernel::terminate;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{GuestWindow, LoadedModule};

const WINDOWS: &str = include_str!("../testdata/leave2655-windows.txt");

const K32: &str = "KERNEL32.dll";
const U32: &str = "USER32.dll";
const WINMM: &str = "WINMM.dll";
const SELF_PROC: u64 = u64::MAX;
const SELF: u64 = 0xFFFF_FFFE;
const ANSWER: u32 = 0x12_0000;
const MSG: u32 = 0x12_1000;
const ONCE: u32 = 0x12_2000;
const DUE: u32 = 0x12_2100;

/// Built-in worker entries (`workers`).
const TIMER_ENTRY: u32 = 0x7000_0400;
const CALL_ENTRY: u32 = 0x7000_0410;
const WAIT_ENTRY: u32 = 0x7000_0420;
const START_ENTRY: u32 = 0x7000_0430;
const ENTRY_SP: u32 = 0x6ad0_ff38;
const ENTRY_END: u64 = 0x7000_0010;

/// The DLL told of the threads, and the program's functions.
const DLL: u32 = 0x1000_0000;
const DLL_MAIN: u32 = DLL + 0x10;
const PROC: u32 = 0x40_1000;
const ENUM: u32 = 0x40_2000;
const HOOK: u32 = 0x40_3000;
const TIMER: u32 = 0x40_4000;
const APC: u32 = 0x40_5000;
const BEGIN: u32 = 0x40_6000;
const POOL_CB: u32 = 0x40_7000;

const WINDOW: u32 = 0x200;
const WM_USER: u32 = 0x400;

/// Thread ids nobody else's test has: the marks are the whole system's.
static NEXT: AtomicU32 = AtomicU32::new(0x2655_0000);
/// How many each process has: its first thread, a worker for each of the
/// seven ways to leave and one more, or a second sender (`starts` keeps to
/// them). With 0x10 the fourth way's mark was on the first thread of the
/// process of the test that ran beside this one (#2777).
const IDS: u32 = 0x40;

/// The probe's process: its threads run one at a time, the test says which.
struct Process {
    memory: Sparse,
    ctx: ApiContext,
    wide: bool,
    first: u32,
    thread: u32,
    /// The thread that ends inside a callback, and its handle.
    worker: u32,
    handle: u64,
    /// Calls into the program under way.
    depth: usize,
    /// The running thread ends as its call returns, with this code.
    leaves: Option<u32>,
    /// What the callback of an enumeration leaves by.
    way: &'static str,
    /// The first thread's wait runs the worker, which does this.
    waiting: Option<fn(&mut Process)>,
    /// Built-in worker threads started by the thread pool or winmm.
    spawned: Vec<(u32, u32, u32)>,
    full: Option<crate::kernel::memory::FullRegisters>,
    resumed: Option<crate::win32::Resume>,
    resumed_full: Option<crate::kernel::memory::FullRegisters>,
    ready: u64,
    ended: Option<u32>,
    called: u32,
    detached: u32,
    lines: Vec<String>,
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
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let args: Vec<u64> = args.iter().map(|&arg| arg.into()).collect();
        self.call_guest_wide(func, &args).map(|value| value as u32)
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
        vec![0; self.depth]
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn create_thread(&mut self, entry: u32, param: u32, _stack: u32) -> Option<u32> {
        self.worker += 4;
        assert!(self.worker < self.first + IDS, "ids of its own");
        self.spawned.push((self.worker, entry, param));
        Some(self.worker)
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.waiting.iter().map(|_| self.worker).collect()
    }
    fn registers(&mut self) -> Option<crate::kernel::memory::Registers> {
        let full = self.full.as_ref()?;
        Some(crate::kernel::memory::Registers { eax: full.gpr[0] as u32, esp: full.gpr[4] as u32, ..Default::default() })
    }
    fn full_registers(&mut self) -> Option<crate::kernel::memory::FullRegisters> {
        self.full.clone()
    }
    fn request_resume(&mut self, resume: crate::win32::Resume) {
        self.resumed = Some(resume);
    }
    fn request_resume_full(&mut self, registers: crate::kernel::memory::FullRegisters) {
        self.resumed_full = Some(registers);
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        let does = self.waiting.take()?;
        let before = core::mem::replace(&mut self.thread, id);
        does(self);
        let code = self.leaves.take().or_else(|| terminate::code_of(id));
        self.thread = before;
        code.map(ThreadRun::Exited)
    }
    /// (The first thread runs the worker in its wait, if it has one to run.)
    fn suspend_thread(&mut self) -> bool {
        self.thread != self.first || self.waiting.is_none()
    }
    fn end_thread(&mut self, code: u32) -> bool {
        if self.thread == self.first || self.depth > 0 {
            return false;
        }
        self.leaves = Some(code);
        true
    }
    fn stopping(&self) -> bool {
        self.ended.is_some() || leaving(self)
    }
}

impl Process {
    fn new(wide: bool) -> Self {
        let first = NEXT.fetch_add(IDS, Ordering::Relaxed);
        let entries = [
            (crate::win32::workers::TIMER_THREAD.to_string(), TIMER_ENTRY),
            (crate::win32::workers::POOL_CALL.to_string(), CALL_ENTRY),
            (crate::win32::workers::WAIT_THREAD.to_string(), WAIT_ENTRY),
            ("OTW_ThreadStart".to_string(), START_ENTRY),
        ];
        let ctx = ApiContext { builtin: ::std::rc::Rc::new(entries.into_iter().collect()), ..ApiContext::default() };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.main_thread = first;
            shared.needs_nt = true;
        }
        ctx.modules.borrow_mut().push(LoadedModule { name: "told.dll".into(), image_base: DLL, size: 0x1000, entry: DLL_MAIN, ..Default::default() });
        crate::win32::dll_notices::initialised(&ctx, DLL);
        let memory = Sparse::new(if wide { 8 } else { 4 });
        let mut process = Process {
            memory, ctx, wide, first,
            thread: first, worker: first, handle: 0, depth: 0, leaves: None, way: "ExitThread",
            waiting: None, spawned: Vec::new(), full: None, resumed: None, resumed_full: None, ready: 0,
            ended: None, called: 0, detached: 0, lines: Vec::new(),
        };
        process.starts();
        process.ready = process.call(K32, "CreateEventA", &[0, 0, 0, 0]).0;
        process.detached = 0;
        process
    }

    /// Another worker.
    fn starts(&mut self) {
        self.worker += 4;
        assert!(self.worker < self.first + IDS, "ids of its own");
        self.handle = new_thread_handle(&self.ctx, self.worker).into();
    }

    fn say(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    /// `thread`'s window, its procedure [`PROC`].
    fn window(&mut self, thread: u32) {
        self.ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: WINDOW, thread, wndproc: PROC, ..Default::default() });
    }

    /// A call of the running thread's: its value and the last error, 1234
    /// before.
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        assert!(!self.stopping(), "{name}: none of the program's code runs in a thread that left");
        let (ctx, wide) = (self.ctx.clone(), self.wide);
        ctx.set_thread_error(self, wide, 1234);
        ctx.shared.borrow_mut().last_error = 1234;
        whole_slice(&ctx);
        let outcome = SystemCalls::call(&ctx, self, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0).unwrap_or_else(|| panic!("{name}"));
        if let Some(code) = outcome.exit_code {
            self.ended.get_or_insert(code);
        }
        let error = ctx.shared.borrow().last_error;
        (outcome.wide.unwrap_or(outcome.value.into()), error)
    }

    /// `does` on the worker, until it is gone.
    fn works(&mut self, does: impl FnOnce(&mut Process)) {
        self.thread = self.worker;
        does(self);
        let marked = terminate::code_of(self.thread);
        let code = self.leaves.take().or(marked).expect("the thread left");
        assert_eq!((self.depth, self.ended), (0, None));
        thread_exited(&self.ctx, self.thread, code);
        self.thread = self.first;
    }

    /// `does` on the first thread, which leaves in it: the process's end.
    fn first_leaves(&mut self, does: impl FnOnce(&mut Process)) {
        does(self);
        if self.ended.is_none() {
            let code = terminate::code_of(self.first).expect("the thread left");
            let ctx = self.ctx.clone();
            self.ended = Some(ctx.first_thread_ended(self, code));
        }
        self.say(format!("exit code {:x}", self.ended.unwrap()));
    }

    /// `WHAT: waited ...`, as the first thread finds the worker.
    fn ended_line(&mut self, what: &str) {
        let handle = self.handle;
        let waited = self.call(K32, "WaitForSingleObject", &[handle, 0]).0;
        self.call(K32, "GetExitCodeThread", &[handle, ANSWER.into()]);
        let code = self.read_u32(ANSWER).unwrap();
        let detached = core::mem::take(&mut self.detached);
        self.say(format!("{what}: waited {waited:x}, code {code:x}, detached {detached}"));
    }

    fn enumerates(&mut self) {
        self.call(U32, "EnumWindows", &[ENUM.into(), 0]);
    }

    /// The running thread looks for messages, once.
    fn looks(&mut self) {
        if self.call(U32, "PeekMessageA", &[MSG.into(), 0, 0, 0, 1]).0 != 0 && !self.stopping() {
            self.call(U32, "DispatchMessageA", &[MSG.into()]);
        }
    }

    /// SendMessage of `message` to the window, begun or made again.
    fn sends(&mut self, message: u32) -> (u64, u32) {
        self.call(U32, "SendMessageA", &[WINDOW.into(), message.into(), 0, 0])
    }

    /// `sends`, the window's thread carrying it out meanwhile.
    fn sent(&mut self, message: u32) {
        self.window(self.worker);
        self.sends(message);
        self.works(Process::looks);
        let (value, error) = self.sends(message);
        self.say(format!("sent: {value}, error {error}"));
    }

    fn leave_by(&mut self, way: &str) {
        match way {
            "ExitThread" => self.call(K32, way, &[4]),
            "FreeLibraryAndExitThread" => self.call(K32, way, &[0, 6]),
            "RtlExitUserThread" => self.call("ntdll.dll", way, &[7]),
            "TerminateThread" => self.call(K32, way, &[SELF, 8]),
            "NtTerminateThread" => self.call("ntdll.dll", way, &[0, 9]),
            _ => panic!("{way}"),
        };
    }

    /// The code of the DLL and of the program.
    fn code(&mut self, func: u32, args: &[u64]) -> u64 {
        match func {
            DLL_MAIN => self.detached += u32::from(args[1] == 3),
            ENUM if self.thread == self.first => drop(self.call(K32, "ExitThread", &[10])),
            ENUM => {
                self.called += 1;
                self.leave_by(self.way);
            }
            PROC => match args[1] as u32 - WM_USER {
                0 | 2 => self.leave_by("ExitThread"),
                1 => {
                    self.call(U32, "ReplyMessage", &[77]);
                    self.leave_by("ExitThread");
                }
                4 => {
                    self.sends(WM_USER + 5);
                    assert!(self.stopping(), "the procedure does not run on");
                }
                5 => self.enumerates(),
                7 => drop(self.call(K32, "ExitThread", &[10])),
                other => panic!("message {other}"),
            },
            APC => {
                self.called += 1;
                self.leave_by("ExitThread");
            }
            HOOK | TIMER | BEGIN => self.leave_by("ExitThread"),
            POOL_CB => {
                self.called += 1;
                if self.called == 1 {
                    let pool_tid = self.thread;
                    self.call(K32, "DuplicateHandle", &[SELF_PROC, SELF, SELF_PROC, ANSWER.into(), 0, 0, 2]);
                    self.handle = self.read_ptr(ANSWER).unwrap();
                    let ready = self.ready;
                    self.call(K32, "SetEvent", &[ready]);
                    self.thread = self.first;
                    let waited = self.call(K32, "WaitForSingleObject", &[ready, 0]).0;
                    self.say(format!("called: {waited:x}"));
                    self.thread = pool_tid;
                    self.leave_by("ExitThread");
                }
            }
            _ => panic!("{func:#x}"),
        }
        1
    }

    /// Run the spawned worker thread (`left_pool` in `leave2655.c`).
    fn left_pool(&mut self) {
        let (tid, mut entry, mut param) = *self.spawned.last().expect("a pool or timer thread");
        self.thread = tid;
        if entry == START_ENTRY {
            let (real_start, real_param) = self.ctx.shared.borrow_mut().sync.starts.remove(&param).unwrap();
            let ctx = self.ctx.clone();
            crate::win32::dll_notices::thread_begins(&ctx, self);
            self.detached = 0;
            entry = real_start;
            param = real_param as u32;
        }
        let name = match entry {
            TIMER_ENTRY => crate::win32::workers::TIMER_THREAD,
            CALL_ENTRY => crate::win32::workers::POOL_CALL,
            WAIT_ENTRY => crate::win32::workers::WAIT_THREAD,
            _ => panic!("entry {entry:#x}"),
        };
        self.write_ptr(ENTRY_SP, ENTRY_END).unwrap();
        let mut regs = crate::kernel::memory::FullRegisters::default();
        regs.gpr[4] = ENTRY_SP.into();
        regs.rip = entry.into();
        self.full = Some(regs);
        self.resumed = None;
        self.resumed_full = None;
        self.call(K32, name, &[param.into()]);
        let target = self.resumed_full.as_ref().map(|f| f.rip).or_else(|| self.resumed.as_ref().map(|r| u64::from(r.eip)));
        assert_eq!(target, Some(u64::from(POOL_CB)));
        // The callback runs as the worker thread's own code (`depth == 0`).
        self.code(POOL_CB, &[]);
        if let Some(code) = self.ended {
            self.thread = self.first;
            self.say(format!("exit code {code:x}"));
            return;
        }
        let code = self.leaves.take().or_else(|| terminate::code_of(tid)).expect("the thread left");
        terminate::forget(tid);
        thread_exited(&self.ctx, tid, code);
        self.thread = self.first;
        self.ended_line("its thread");
    }

    /// What the program does in `case`.
    fn plays(&mut self, case: &str) {
        let me = "its thread";
        match case {
            "send" => {
                self.sent(WM_USER);
                self.ended_line(me);
                let still = self.call(U32, "IsWindow", &[WINDOW.into()]).0;
                self.say(format!("a window still: {still}"));
            }
            "send-timeout" => {
                self.window(self.worker);
                let args = [WINDOW.into(), WM_USER.into(), 0, 0, 0, 3_000_000, ANSWER.into()];
                self.call(U32, "SendMessageTimeoutA", &args);
                self.works(Process::looks);
                self.write_u32(ANSWER, 55).unwrap();
                let (value, error) = self.call(U32, "SendMessageTimeoutA", &args);
                let result = self.read_u32(ANSWER).unwrap();
                self.say(format!("sent: {value}, result {result}, error {error}"));
                self.ended_line(me);
            }
            "send-reply" => {
                self.sent(WM_USER + 1);
                self.ended_line(me);
            }
            "send-nested" => {
                self.sent(WM_USER + 4);
                self.ended_line(me);
            }
            "send-queued" => {
                // (The second sender is a thread of its own.)
                let (other, first) = (self.worker + 8, self.first);
                self.window(self.worker);
                self.sends(WM_USER + 2);
                self.thread = other;
                self.sends(WM_USER + 6);
                self.works(Process::looks);
                self.thread = other;
                let (value, error) = self.sends(WM_USER + 6);
                self.say(format!("sent while the other was carried out: {value}, error {error}"));
                self.thread = first;
                self.ended_line(me);
                let (value, error) = self.sends(WM_USER + 2);
                self.say(format!("sent: {value}, error {error}"));
            }
            "hook" => {
                let worker = self.worker;
                let hook = self.call(U32, "SetWindowsHookExA", &[4, HOOK.into(), 0, worker.into()]).0;
                assert_ne!(hook, 0);
                self.sent(WM_USER + 6);
                self.ended_line(me);
                let (value, error) = self.call(U32, "UnhookWindowsHookEx", &[hook]);
                self.say(format!("unhooked {value}, error {error}"));
            }
            "timer" => {
                self.works(|p| {
                    p.call(U32, "SetTimer", &[0, 0, 10, TIMER.into()]);
                    crate::win32::clock::pass(50);
                    p.looks();
                });
                self.ended_line(me);
            }
            "apc" => {
                self.works(|p| {
                    for which in [1, 2] {
                        assert_eq!(p.call(K32, "QueueUserAPC", &[APC.into(), SELF, which]).0, 1);
                    }
                    p.call(K32, "SleepEx", &[0xFFFF_FFFF, 1]);
                });
                self.ended_line(me);
                self.say(format!("called {}", self.called));
            }
            "once" => {
                self.works(|p| {
                    p.call(K32, "InitOnceExecuteOnce", &[ONCE.into(), BEGIN.into(), 0, 0]);
                });
                self.ended_line(me);
                let state = self.read_u32(ONCE).unwrap() & 3;
                self.say(format!("under way: {state}"));
            }
            "mutex" => {
                let mutex = self.call(K32, "CreateMutexA", &[0, 0, 0]).0;
                self.window(self.first);
                self.works(|p| {
                    assert_eq!(p.call(K32, "WaitForSingleObject", &[mutex, 0]).0, 0);
                    p.enumerates();
                });
                self.ended_line(me);
                let waited = self.call(K32, "WaitForSingleObject", &[mutex, 0]).0;
                self.say(format!("the mutex: {waited:x}"));
            }
            "pool-work" => {
                let item = self.call(K32, "CreateThreadpoolWork", &[POOL_CB.into(), 0, 0]).0;
                self.call(K32, "SubmitThreadpoolWork", &[item]);
                self.left_pool();
            }
            "pool-timer" => {
                self.write_u64(DUE, 0).unwrap();
                let item = self.call(K32, "CreateThreadpoolTimer", &[POOL_CB.into(), 0, 0]).0;
                self.call(K32, "SetThreadpoolTimer", &[item, DUE.into(), 0, 0]);
                self.left_pool();
            }
            "queue-timer" => {
                self.call(K32, "CreateTimerQueueTimer", &[DUE.into(), 0, POOL_CB.into(), 0, 0, 0, 0]);
                self.left_pool();
            }
            "registered-wait" => {
                let ev = self.call(K32, "CreateEventA", &[0, 1, 1, 0]).0;
                self.call(K32, "RegisterWaitForSingleObject", &[DUE.into(), ev, POOL_CB.into(), 0, u32::MAX.into(), 8]);
                self.left_pool();
            }
            "media-timer" => {
                self.call(WINMM, "timeSetEvent", &[20, 1, POOL_CB.into(), 0, 1]);
                crate::win32::clock::pass(20);
                self.left_pool();
                if self.ended.is_none() {
                    let spawned_before = self.spawned.len();
                    crate::win32::clock::pass(300);
                    assert_eq!(self.spawned.len(), spawned_before);
                    self.say(format!("called again: {}", u32::from(self.called > 1)));
                }
            }
            "first" => {
                self.window(self.first);
                self.waiting = Some(|p| {
                    p.say("the other thread returns");
                    p.call(K32, "ExitThread", &[11]);
                });
                self.first_leaves(Process::enumerates);
            }
            "first-alone" => {
                self.window(self.first);
                self.first_leaves(Process::enumerates);
            }
            "first-then-worker" => {
                self.window(self.first);
                self.waiting = Some(|p| {
                    p.say("the other thread leaves");
                    // (In a callback of its own.)
                    p.depth += 1;
                    p.call(K32, "ExitThread", &[12]);
                    p.depth -= 1;
                });
                self.first_leaves(Process::enumerates);
            }
            "first-window" => {
                self.window(self.first);
                self.waiting = Some(|p| {
                    let (value, error) = p.sends(WM_USER + 7);
                    p.say(format!("sent to the first thread: {value}, error {error}"));
                    let still = p.call(U32, "IsWindow", &[WINDOW.into()]).0;
                    p.say(format!("a window still: {still}"));
                    p.call(K32, "ExitThread", &[11]);
                });
                self.thread = self.worker;
                self.sends(WM_USER + 7);
                self.thread = self.first;
                self.first_leaves(Process::looks);
            }
            _ => panic!("{case}"),
        }
    }
}

fn replay(wide: bool) {
    let mut cases = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let (case, lines) = line.split_once(": ").unwrap();
        if case == "ways" {
            continue;
        }
        // Not as on Windows: OTW begins one again that nobody is left to
        // finish, rather than wait for good (`once.rs`, `can_finish`).
        let lines = lines.trim_end_matches(" | InitOnceExecuteOnce does not return");
        let mut process = Process::new(wide);
        process.plays(case);
        assert_eq!(process.lines.join(" | "), lines, "{case}, 64-bit {wide}");
        cases += 1;
    }
    assert_eq!(cases, 19);
}

#[test]
fn a_thread_leaves_a_callback_as_on_windows_in_a_64_bit_process() {
    replay(true);
}

#[test]
fn a_thread_leaves_a_callback_as_on_windows_in_a_32_bit_process() {
    replay(false);
}

/// The first thread's own code stays with its handle, and it waits for the
/// others as itself: no longer on its way out.
#[test]
fn the_first_thread_out_of_its_callback_ends_as_a_thread() {
    let mut process = Process::new(true);
    process.window(process.first);
    let first = new_thread_handle(&process.ctx, process.first);
    process.waiting = Some(|p| {
        assert_eq!(terminate::code_of(p.first), None);
        p.call(K32, "ExitThread", &[11]);
    });
    process.first_leaves(Process::enumerates);
    assert_eq!(process.ended.take(), Some(11));
    process.call(K32, "GetExitCodeThread", &[first.into(), ANSWER.into()]);
    assert_eq!(process.read_u32(ANSWER), Some(10));
}

/// ExitThread made for a thread already on its way out (a DllMain that
/// FreeLibraryAndExitThread called left first): the first code stays and no
/// DLL hears of the end twice.
#[test]
fn a_thread_leaves_once() {
    let mut process = Process::new(true);
    process.thread = process.worker;
    process.depth = 1;
    process.call(K32, "ExitThread", &[4]);
    let ctx = process.ctx.clone();
    let outcome = dispatch(&ctx, &mut process, "ExitThread", &[9]).unwrap();
    assert_eq!((outcome.exit_code, process.detached), (None, 1));
    assert_eq!(terminate::code_of(process.worker), Some(4));
    terminate::forget(process.worker);
}
