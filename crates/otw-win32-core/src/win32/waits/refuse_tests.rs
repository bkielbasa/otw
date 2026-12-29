//! The thread pool on a handle it cannot wait on (#1382), replayed against
//! what Windows printed for `wait1382.c` (`testdata/wait1382-windows.txt`:
//! Server 2025 and 2022, the 64-bit lines; the 32-bit ones are the same but
//! for flags 1 and a status not sign-extended): RegisterWaitForSingleObject
//! and SetThreadpoolWait raise STATUS_THREADPOOL_HANDLE_EXCEPTION in the
//! caller before they return; unhandled, it ends the process with that
//! code; a vectored handler that continues it lets the call return.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::{FullRegisters, Registers};
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::own_code::testing::Noting;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, ImportName, Resume};

const WINDOWS: &str = include_str!("../testdata/wait1382-windows.txt");
const SENTINEL: u32 = 0xBEEF;
const OUT: u32 = 0x6200;
const TEXT: u32 = 0x6800;
/// The vectored handler, the unhandled-exception filter, the callbacks.
const VEH: u64 = 0x0040_7000;
const UEF: u64 = 0x0040_7100;
const CALLBACK: u64 = 0x0040_1270;
const SP: u32 = 0x6ad0_ff38;
/// Where the caller goes on after its call.
const BACK: u64 = 0x0040_2345;
const EXCEPTION: u32 = 0xC000_070A;

/// The program's thread: Noting's registers, the vectored handler
/// answering `answer` (0: on to the next; -1: go on at the context).
struct Thread {
    inner: Noting,
    answer: u64,
    /// The record's flags as each handler saw them (the process's exit
    /// unwind changes them afterwards, #1573).
    flags: Vec<u32>,
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, data)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.inner.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.inner.current_thread()
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.inner.calls.push((func as u32, args.to_vec()));
        let wide = self.inner.ptr_size() == 8;
        let record = args.first().and_then(|&pointers| if wide { self.inner.read_u64(pointers as u32) } else { self.inner.read_u32(pointers as u32).map(u64::from) }).unwrap_or(0) as u32;
        let flags = self.inner.read_u32(record + 4).unwrap_or(0);
        self.flags.push(flags);
        Some(if func == VEH { self.answer } else { 0 })
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(func.into(), args)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(func.into(), &wide).map(|v| v as u32)
    }
    fn create_thread(&mut self, entry: u32, param: u32, stack_size: u32) -> Option<u32> {
        self.inner.create_thread(entry, param, stack_size)
    }
    fn registers(&mut self) -> Option<Registers> {
        self.inner.registers()
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        self.inner.full_registers()
    }
    fn request_resume(&mut self, resume: Resume) {
        self.inner.request_resume(resume)
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.inner.request_resume_full(registers)
    }
}

struct Probe {
    ctx: ApiContext,
    m: Thread,
    wide: bool,
}

impl Probe {
    fn new(wide: bool) -> Self {
        // (The pool's threads start at built-in entries.)
        use crate::win32::workers::{POOL_CALL, TIMER_THREAD, WAIT_THREAD};
        let entries = [(TIMER_THREAD.to_string(), 0x7000_0400), (POOL_CALL.to_string(), 0x7000_0410), (WAIT_THREAD.to_string(), 0x7000_0420)];
        let ctx = ApiContext { builtin: std::rc::Rc::new(entries.into_iter().collect()), ..ApiContext::default() };
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.pid = pid;
        }
        let mut m = Thread { inner: Noting::new(wide), answer: 0, flags: Vec::new() };
        m.inner.thread = 1;
        let mut p = Probe { ctx, m, wide };
        p.at_call();
        p
    }

    /// The thread making a call, its return address [`BACK`] on top.
    fn at_call(&mut self) {
        self.m.inner.at_entry(SP, BACK);
    }

    fn outcome(&mut self, dll: &str, name: &str, args: &[u64]) -> ApiOutcome {
        self.ctx.shared.borrow_mut().last_error = SENTINEL;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, SENTINEL).unwrap();
        self.at_call();
        let import = ImportName::ByName(name.into());
        SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"))
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let outcome = self.outcome(dll, name, args);
        assert_eq!(outcome.exit_code, None, "{name}");
        if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("KERNEL32.dll", name, args)
    }

    fn me(&self) -> u64 {
        if self.wide { u64::MAX } else { u64::from(u32::MAX) }
    }

    fn out(&mut self) -> u64 {
        if self.wide { self.m.read_u64(OUT).unwrap() } else { u64::from(self.m.read_u32(OUT).unwrap()) }
    }

    fn duplicate(&mut self, object: u64, access: u64) -> u64 {
        let me = self.me();
        assert_eq!(self.k32("DuplicateHandle", &[me, object, me, u64::from(OUT), access, 0, 0]), 1);
        self.out()
    }

    /// The handles of the probe's kinds OTW makes.
    fn make(&mut self, kind: &str) -> u64 {
        let me = self.me();
        match kind {
            "event-set" => self.k32("CreateEventW", &[0, 1, 1, 0]),
            "event-unset" => self.k32("CreateEventW", &[0, 1, 0, 0]),
            "closed" => {
                let event = self.k32("CreateEventW", &[0, 1, 1, 0]);
                self.k32("CloseHandle", &[event]);
                event
            }
            "vdeadbeec" => 0xDEAD_BEEC,
            "event-nosync" => {
                let event = self.k32("CreateEventW", &[0, 1, 1, 0]);
                self.duplicate(event, 2)
            }
            "event-synconly" => {
                let event = self.k32("CreateEventW", &[0, 1, 1, 0]);
                self.duplicate(event, 0x0010_0000)
            }
            "mutex" => self.k32("CreateMutexW", &[0, 0, 0]),
            "mutex-owned" => self.k32("CreateMutexW", &[0, 1, 0]),
            "mutex-synconly" => {
                let mutex = self.k32("CreateMutexW", &[0, 0, 0]);
                self.duplicate(mutex, 0x0010_0000)
            }
            "semaphore0" => self.k32("CreateSemaphoreW", &[0, 0, 1, 0]),
            "process" => {
                assert_eq!(self.k32("DuplicateHandle", &[me, me, me, u64::from(OUT), 0, 0, 2]), 1);
                self.out()
            }
            "filemapping" => self.k32("CreateFileMappingW", &[me, 0, 4, 0, 4096, 0]),
            "regkey" => {
                let units: Vec<u8> = "Software".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                self.m.write_bytes(TEXT, &units).unwrap();
                let error = self.call("ADVAPI32.dll", "RegCreateKeyExW", &[0x8000_0001, u64::from(TEXT), 0, 0, 0, 0xF003F, 0, u64::from(OUT), 0]);
                assert_eq!(error, 0);
                self.out()
            }
            "hkcu" => 0x8000_0001,
            "iocp" => self.k32("CreateIoCompletionPort", &[me, 0, 0, 0]),
            "gdi-stock" => self.call("GDI32.dll", "GetStockObject", &[0]),
            "gdi-brush" => self.call("GDI32.dll", "CreateSolidBrush", &[0x0003_0201]),
            _ => panic!("{kind}"),
        }
    }

    /// The vectored handler and the unhandled-exception filter.
    fn handlers(&mut self) {
        self.k32("AddVectoredExceptionHandler", &[1, VEH]);
        self.k32("SetUnhandledExceptionFilter", &[UEF]);
    }

    /// RegisterWaitForSingleObject(&wait, h, CALLBACK, 0, 0, WT_EXECUTEONLYONCE).
    fn register(&mut self, h: u64) -> ApiOutcome {
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        self.m.inner.calls.clear();
        self.m.flags.clear();
        self.outcome("KERNEL32.dll", "RegisterWaitForSingleObject", &[u64::from(OUT), h, CALLBACK, 0, 0, 8])
    }

    /// The lines the probe's handlers printed, from the calls made to them:
    /// `what` (veh or uef) and the record.
    fn handler_lines(&mut self, scen: &str, kind: &str, h: u64, wait: u64) -> Vec<String> {
        let calls = self.m.inner.calls.clone();
        let mut lines = Vec::new();
        let seen = self.m.flags.clone();
        for ((func, args), seen) in calls.into_iter().zip(seen) {
            let what = match u64::from(func) {
                VEH => "veh",
                UEF => "uef",
                _ => continue,
            };
            let record = self.m.read_u64(args[0] as u32).unwrap() as u32;
            let (code, flags, n) = (self.m.read_u32(record).unwrap(), seen, self.m.read_u32(record + 0x18).unwrap());
            let p: Vec<u64> = (0..n).map(|i| self.m.read_u64(record + 0x20 + 8 * i).unwrap()).collect();
            let name = |v: u64| {
                if v == h {
                    "h".to_string()
                } else if v == wait && v != 0 {
                    "w".to_string()
                } else if v == CALLBACK {
                    "callback".to_string()
                } else {
                    format!("0x{v:X}")
                }
            };
            let params: String = p.iter().enumerate().map(|(i, &v)| format!(" p{i} {}", name(v))).collect();
            lines.push(format!("{scen} {kind} {what}: thread caller code 0x{code:08X} flags {flags} n {n}{params} ret no"));
        }
        lines
    }
}

/// Windows' lines that start with `prefix`.
fn windows(prefix: &str) -> Vec<String> {
    WINDOWS.lines().filter(|l| l.starts_with(prefix)).map(str::to_string).collect()
}

/// A RegisterWaitForSingleObject's wait (a pool object, not the handle):
/// as Windows' `p2 ptr` (round 1, `once0`, names no `w`).
fn as_round_one(line: &str) -> String {
    line.replace(" p2 w ", " p2 ptr ").replace(" p4 callback", "")
}

/// The kinds Windows' pool refused that OTW makes.
const REFUSED: &[&str] = &["closed", "vdeadbeec", "event-nosync", "mutex", "mutex-owned", "mutex-synconly", "filemapping", "regkey", "hkcu", "iocp", "gdi-stock", "gdi-brush"];
/// And those it waited on.
const WAITED: &[&str] = &["event-set", "event-synconly", "semaphore0", "process"];

#[test]
fn registering_a_wait_on_a_handle_the_pool_refuses_raises_in_the_caller_before_it_returns() {
    let mut p = Probe::new(true);
    p.handlers();
    let (mut ours, mut theirs) = (Vec::new(), Vec::new());
    for kind in REFUSED {
        let h = p.make(kind);
        let outcome = p.register(h);
        assert_eq!(outcome.exit_code, Some(EXCEPTION), "{kind}: unhandled, the process ends with the code");
        let wait = p.out();
        assert_ne!(wait, 0, "{kind}: the wait is handed out before the raise ({kind} once0 ... wait yes)");
        // (Round 1 printed four parameters and could not name the wait.)
        let veh = p.handler_lines("once0", kind, h, wait).into_iter().next().expect("the vectored handler saw it");
        ours.push(as_round_one(&veh));
        // (Round 1's line; round 2 printed it again with the fifth.)
        theirs.extend(windows(&format!("once0 {kind} veh: ")).into_iter().take(1));
    }
    assert_eq!(ours, theirs);
    for kind in WAITED {
        let h = p.make(kind);
        let outcome = p.register(h);
        assert_eq!(outcome.exit_code, None, "{kind}");
        assert!(p.handler_lines("once0", kind, h, 0).is_empty(), "{kind}: nothing raised");
        let (value, error) = (outcome.wide.unwrap_or(0), p.ctx.shared.borrow().last_error);
        let wait = if p.out() != 0 { "yes" } else { "no" };
        assert_eq!(vec![format!("once0 {kind} ret: {value} err {error} wait {wait}")], windows(&format!("once0 {kind} ret: ")).into_iter().take(1).collect::<Vec<_>>());
    }
}

#[test]
fn unhandled_the_vectored_handler_then_the_filter_see_it_and_the_process_ends_with_it() {
    for kind in ["closed", "mutex", "event-nosync"] {
        let mut p = Probe::new(true);
        p.handlers();
        let h = p.make(kind);
        let outcome = p.register(h);
        let wait = p.out();
        let mut ours = p.handler_lines("plain", kind, h, wait);
        // (Windows' wait there is a pool object, not the handle given.)
        for line in &mut ours {
            *line = line.replace(" p2 w ", " p2 ptr ");
        }
        ours.push(format!("plain {kind} exit: 0x{:X}", outcome.exit_code.unwrap_or(0)));
        let theirs: Vec<String> = windows(&format!("plain {kind} ")).into_iter().filter(|l| !l.contains(" ret: ") && !l.contains(" slept: ") && !l.ends_with(" end")).collect();
        assert_eq!(ours, theirs);
    }
}

#[test]
fn continued_by_a_vectored_handler_the_call_returns_true_with_a_wait_that_never_calls() {
    let mut p = Probe::new(true);
    p.handlers();
    p.m.answer = u64::MAX; // EXCEPTION_CONTINUE_EXECUTION
    let h = p.make("mutex");
    let outcome = p.register(h);
    assert_eq!(outcome.exit_code, None, "continued");
    let pointers = p.m.inner.calls.iter().find(|(f, _)| u64::from(*f) == VEH).expect("the handler ran").1[0] as u32;
    assert!(p.m.inner.calls.iter().all(|(f, _)| u64::from(*f) != UEF), "a handler continued it: no filter");
    // The thread goes on after the call, with TRUE (`vehcont mutex ret: 1`).
    let resumed = p.m.inner.resumed_full.clone().expect("the thread goes on at the context");
    let context = p.m.read_u64(pointers + 8).unwrap() as u32;
    assert_eq!((resumed.rip, resumed.gpr[0], resumed.gpr[4]), (BACK, 1, u64::from(SP) + 8));
    assert_eq!(p.m.read_u64(context + 0x78), Some(1), "CONTEXT.Rax");
    assert_eq!(windows("vehcont mutex ret: "), ["vehcont mutex ret: 1 err 48879 wait yes"]);
    // The wait it handed out is one: UnregisterWaitEx ends it, TRUE.
    let wait = p.out();
    assert_ne!(wait, 0);
    assert_eq!(p.k32("UnregisterWaitEx", &[wait, 0]), 1);
    assert_eq!(windows("vehcont mutex unregisterex: "), ["vehcont mutex unregisterex: ret 1 err 48879"]);
}

#[test]
fn set_threadpool_wait_raises_for_its_wait_and_leaves_it_unset() {
    let mut p = Probe::new(true);
    p.handlers();
    for kind in ["closed", "mutex", "event-nosync"] {
        let wait = p.k32("CreateThreadpoolWait", &[CALLBACK, 0, 0]);
        assert_ne!(wait, 0);
        let h = p.make(kind);
        p.m.inner.calls.clear();
        p.m.flags.clear();
        let outcome = p.outcome("KERNEL32.dll", "SetThreadpoolWait", &[wait, h, 0]);
        let mut ours = p.handler_lines("tpplain", kind, h, wait);
        ours.push(format!("tpplain {kind} exit: 0x{:X}", outcome.exit_code.unwrap_or(0)));
        let theirs: Vec<String> = windows(&format!("tpplain {kind} ")).into_iter().collect();
        assert_eq!(ours, theirs);
    }
    // A handle the pool waits on: no exception.
    let wait = p.k32("CreateThreadpoolWait", &[CALLBACK, 0, 0]);
    let h = p.make("event-set");
    p.m.inner.calls.clear();
    p.m.flags.clear();
    let outcome = p.outcome("KERNEL32.dll", "SetThreadpoolWait", &[wait, h, 0]);
    assert_eq!(outcome.exit_code, None);
    assert!(p.handler_lines("tp", "event-set", h, wait).is_empty());
}

#[test]
fn a_32_bit_program_gets_the_same_exception_and_ends_with_it() {
    let mut p = Probe::new(false);
    for kind in ["closed", "mutex", "event-nosync", "filemapping", "iocp"] {
        let h = p.make(kind);
        assert_eq!(p.register(h).exit_code, Some(EXCEPTION), "{kind}");
        assert!(!windows(&format!("once0 {kind} veh: ")).is_empty());
    }
    for kind in WAITED {
        let h = p.make(kind);
        assert_eq!(p.register(h).exit_code, None, "{kind}");
        assert_eq!(p.out() != 0, true);
    }
}

/// CreateThreadpoolIo without a file or a callback raises too, as
/// `tpio2705.c` saw it (#2705).
#[test]
fn an_io_object_without_a_file_or_a_callback_raises_in_the_caller() {
    let lines = include_str!("../testdata/tpio2705-windows.txt");
    for wide in [false, true] {
        let mut p = Probe::new(wide);
        p.handlers();
        for (case, file, callback) in [("make-null", 0, CALLBACK), ("null-callback", 0x44, 0)] {
            p.m.flags.clear();
            let outcome = p.outcome("KERNEL32.dll", "CreateThreadpoolIo", &[file, callback, 0, 0]);
            assert_eq!(outcome.exit_code, Some(0xC000_000D), "{case}: unhandled, the process ends with it");
            // (A 32-bit process's handlers are not called through here.)
            assert_eq!(p.m.flags.first(), wide.then_some(&0x80), "{case}");
            assert!(lines.contains(&format!("{case} raises 0xc000000d flags=80 parameters=0")));
        }
    }
}

/// A NULL pool, group or timer and a reserved argument raise too, and
/// SetThreadpoolWaitEx refuses the handles SetThreadpoolWait does, as
/// `pool2834.c` saw it (#2834).
#[test]
fn a_null_pool_group_or_timer_and_a_reserved_argument_raise_in_the_caller() {
    let lines = include_str!("../testdata/pool2834-windows.txt");
    for wide in [false, true] {
        let mut p = Probe::new(wide);
        p.handlers();
        let wait = p.k32("CreateThreadpoolWait", &[CALLBACK, 0, 0]);
        let cases: [(&str, &str, [u64; 4], u32); 9] = [
            ("make-reserved", "CreateThreadpool", [1, 0, 0, 0], 0xC000_000D),
            ("min-null", "SetThreadpoolThreadMinimum", [0, 1, 0, 0], 0xC000_000D),
            ("max-null", "SetThreadpoolThreadMaximum", [0, 1, 0, 0], 0xC000_000D),
            ("close-null", "CloseThreadpool", [0; 4], 0xC000_000D),
            ("group-close-null", "CloseThreadpoolCleanupGroup", [0; 4], 0xC000_000D),
            ("group-members-null", "CloseThreadpoolCleanupGroupMembers", [0; 4], 0xC000_000D),
            ("timerex-null", "SetThreadpoolTimerEx", [0; 4], 0xC000_000D),
            ("wait-reserved", "SetThreadpoolWaitEx", [wait, 0, 0, 1], 0xC000_000D),
            ("wait-invalid", "SetThreadpoolWaitEx", [wait, 0x7770, 0, 0], EXCEPTION),
        ];
        for (case, function, args, code) in cases {
            p.m.flags.clear();
            let count = SystemCalls::arg_count(&p.ctx, "KERNEL32.dll", &ImportName::ByName(function.into())).unwrap();
            let outcome = p.outcome("KERNEL32.dll", function, &args[..count]);
            assert_eq!(outcome.exit_code, Some(code), "{case}: unhandled, the process ends with it");
            let (flags, parameters) = if code == EXCEPTION { (0x81, 5) } else { (0x80, 0) };
            assert_eq!(p.m.flags.first(), wide.then_some(&flags), "{case}");
            assert!(lines.contains(&format!("{case} raises {code:#x} flags={flags:x} parameters={parameters}")), "{case}");
        }
    }
}

#[test]
fn the_records_parameters_are_the_reason_the_handle_the_wait_0_and_the_callback() {
    let raised = super::HandleException { status: 0xC000_00F1, handle: 0x44, wait: 0x100, callback: 0x0040_1000 };
    assert_eq!(raised.params(false), [0xC000_00F1, 0x44, 0x100, 0, 0x0040_1000]);
    assert_eq!(raised.params(true), [0xFFFF_FFFF_C000_00F1, 0x44, 0x100, 0, 0x0040_1000]);
}
