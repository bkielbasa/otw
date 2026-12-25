//! Another process's threads (#1108), two processes at a time, replaying
//! what Windows answered (scripts/windows-oracle/ctx1108.c, kept as
//! testdata/ctx1108-windows.txt for x64 and ctx1108-x86-windows.txt for
//! x86, Windows Server 2025): a child created suspended gives its first
//! thread's initial context (the entry point in Rcx or Eax, the PEB in
//! Rdx or Ebx) and starts where SetThreadContext moved it; a thread held
//! suspended in its own code is read and moved; SuspendThread,
//! ResumeThread, NtSuspendProcess and NtResumeProcess count as Windows
//! does; each call needs its right; the WOW64 forms read a 32-bit child.
//!
//! Each target runs on a host thread of its own, doing the jobs it is
//! handed; a thread "in its own code" is a job that holds itself as the
//! runners do when it is suspended (`held`). The test's thread is the
//! asking process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::sync::mpsc::{channel, Receiver, Sender};
use ::std::time::{Duration, Instant};

use super::*;
use crate::kernel::memory::{FullRegisters, GuestMemory};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::kobj;

const KEPT64: &str = include_str!("../testdata/ctx1108-windows.txt");
const KEPT32: &str = include_str!("../testdata/ctx1108-x86-windows.txt");

const IMAGE: u32 = 0x40_0000;
const ENTRY_RVA: u32 = 0x1230;
const ENTRY: u64 = (IMAGE + ENTRY_RVA) as u64;
/// Where SetThreadContext sends a thread: "alt42" and its kin.
const ALT: u64 = (IMAGE + 0x2000) as u64;
const PEB: u32 = 0x7FFD_0000;
const STACK_BASE: u32 = 0x0030_0000;
const STACK_LIMIT: u32 = STACK_BASE - 0x3000;
const BUFFER: u32 = 0x5000;
const PATIENCE: Duration = Duration::from_secs(20);

const CONTEXT_AMD64: u64 = 0x10_0000;
const CONTEXT_I386: u64 = 0x1_0000;
const CONTROL: u64 = 0x1;
const INTEGER: u64 = 0x2;
const SEGMENTS: u64 = 0x4;
const FLOATING_POINT: u64 = 0x8;
const DEBUG_REGISTERS: u64 = 0x10;
const THREAD_ALL_ACCESS: u64 = 0x1F_FFFF;

/// The line of a kept file that starts so.
fn kept(file: &str, start: &str) -> String {
    file.lines().find(|line| line.starts_with(start)).unwrap_or_else(|| panic!("no {start:?} line")).to_string()
}

/// `line` with the value after each of `words` left out (what differs
/// from run to run: where in its stack a thread starts).
pub(super) fn without(line: &str, words: &[&str]) -> String {
    let mut out = Vec::new();
    let mut skip = false;
    for token in line.split(' ') {
        if skip {
            out.push("*");
            skip = false;
            continue;
        }
        skip = words.contains(&token);
        out.push(token);
    }
    out.join(" ")
}

/// A process of the harness: its state, memory and first thread.
struct Proc {
    ctx: ApiContext,
    m: Views,
    wide: bool,
}

fn token() -> crate::win32::security::Token {
    use crate::win32::security::{Sid, Token};
    Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), false, "C:\\Users\\Alice", false)
}

impl Proc {
    /// A new process (`wide`: 64-bit; `suspended`: created suspended),
    /// its image's headers, TEB and PEB in place, which can be asked
    /// unless it is to start (`starting`).
    fn new(wide: bool, suspended: bool) -> Proc {
        let mut ctx = ApiContext::default();
        ctx.image_base = IMAGE;
        // (Where the subsystem's functions get addresses: BaseThreadInitThunk.)
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
        let pid = kobj::with(|k| k.new_pid(0, suspended));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.needs_nt = true;
            shared.pid = pid;
            shared.token = token();
        }
        crate::win32::security::handles::register_process(pid, &token());
        let mut m = Views::new(if wide { 8 } else { 4 });
        m.thread = ctx.first_thread_id();
        m.write_bytes(IMAGE, b"MZ").unwrap();
        m.write_u32(IMAGE + 0x3C, 0x80).unwrap();
        m.write_u32(IMAGE + 0x80 + 0x28, ENTRY_RVA).unwrap();
        let teb = crate::kernel::layout::TIB_BASE;
        if wide {
            m.write_u64(teb + 8, u64::from(STACK_BASE)).unwrap();
            m.write_u64(teb + 0x10, u64::from(STACK_LIMIT)).unwrap();
            m.write_u64(teb + 0x60, u64::from(PEB)).unwrap();
        } else {
            m.write_u32(teb + 4, STACK_BASE).unwrap();
            m.write_u32(teb + 8, STACK_LIMIT).unwrap();
            m.write_u32(teb + 0x30, PEB).unwrap();
        }
        if !suspended {
            crate::win32::remote::open(pid);
        }
        Proc { ctx, m, wide }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    /// `name`: its value and the last error.
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        // (The thread's own last error, as SetLastError leaves it.)
        let import = ImportName::ByName("SetLastError".into());
        SystemCalls::call(&self.ctx, &mut self.m, "kernel32.dll", &import, &Args::from_wide(&[0], self.wide), 0);
        let dll = if name.starts_with("Nt") { "ntdll.dll" } else { "kernel32.dll" };
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = outcome.wide.unwrap_or(u64::from(outcome.value));
        // (A DWORD's -1 as the program sees it.)
        let value = if value == u64::from(u32::MAX) { u64::MAX } else { value };
        (value, self.ctx.shared.borrow().last_error)
    }

    /// The handle CreateProcess gives to the first thread of `child`.
    fn first_thread_handle(&self, child: &Target) -> u64 {
        u64::from(create(&self.ctx, None, Object::Process { pid: child.pid, exit: None, thread: Some(child.thread) }))
    }

    /// A handle to `child` with every right.
    fn process_handle(&self, child: &Target) -> u64 {
        u64::from(create(&self.ctx, None, Object::Process { pid: child.pid, exit: None, thread: None }))
    }

    /// OpenThread of `child`'s first thread with `access`.
    fn open_thread(&mut self, child: &Target, access: u64) -> u64 {
        let handle = self.call("OpenThread", &[access, 0, u64::from(child.thread)]).0;
        assert_ne!(handle, 0, "OpenThread {access:#x}");
        handle
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let pid = self.pid();
        crate::win32::remote::close(pid);
        kobj::with(|k| k.close_all(pid));
    }
}

/// A CONTEXT in the asker's memory: AMD64's, or x86's (`wide` false;
/// WOW64's too), filled with 0xCC but for its ContextFlags.
struct Context {
    wide: bool,
}

impl Context {
    fn size(&self) -> usize {
        if self.wide { 0x4D0 } else { 0x2CC }
    }

    fn flags_at(&self) -> u32 {
        if self.wide { 0x30 } else { 0 }
    }

    fn fresh(&self, p: &mut Proc, flags: u64) {
        p.m.write_bytes(BUFFER, &vec![0xCC; self.size()]).unwrap();
        p.m.write_u32(BUFFER + self.flags_at(), flags as u32).unwrap();
    }

    fn flags(&self, p: &mut Proc) -> u32 {
        p.m.read_u32(BUFFER + self.flags_at()).unwrap()
    }

    fn word(&self, p: &mut Proc, at: u32) -> u64 {
        if self.wide { p.m.read_u64(BUFFER + at).unwrap() } else { u64::from(p.m.read_u32(BUFFER + at).unwrap()) }
    }

    fn u16(&self, p: &mut Proc, at: u32) -> u64 {
        u64::from(u16::from_le_bytes(p.m.read_bytes(BUFFER + at, 2).unwrap().try_into().unwrap()))
    }

    fn u32(&self, p: &mut Proc, at: u32) -> u64 {
        u64::from(p.m.read_u32(BUFFER + at).unwrap())
    }

    fn set(&self, p: &mut Proc, at: u32, value: u64) {
        if self.wide {
            p.m.write_u64(BUFFER + at, value).unwrap();
        } else {
            p.m.write_u32(BUFFER + at, value as u32).unwrap();
        }
    }

    fn pc_at(&self) -> u32 {
        if self.wide { 0xF8 } else { 0xB8 }
    }

    fn sp_at(&self) -> u32 {
        if self.wide { 0x98 } else { 0xC4 }
    }

    /// Where the entry point is: Rcx, Eax.
    fn entry_at(&self) -> u32 {
        if self.wide { 0x80 } else { 0xB0 }
    }
}

/// What a register holds, named as `ctx1108.c` names it.
struct Names {
    start: u64,
}

impl Names {
    fn of(&self, v: u64) -> String {
        let teb = u64::from(crate::kernel::layout::TIB_BASE);
        match v {
            0 => "0".into(),
            ENTRY => "entry".into(),
            v if v == u64::from(PEB) => "peb".into(),
            v if v == teb => "teb".into(),
            v if v == self.start => "RtlUserThreadStart".into(),
            v if (u64::from(STACK_LIMIT)..=u64::from(STACK_BASE)).contains(&v) => "stack".into(),
            v if (u64::from(IMAGE)..u64::from(IMAGE) + 0x10_0000).contains(&v) => "image".into(),
            v if v < 0x10000 => format!("{v:#x}"),
            _ => "other".into(),
        }
    }
}

type Job = Box<dyn FnOnce(&mut Proc) -> u64 + Send>;

/// A process on a host thread of its own, doing the jobs it is handed.
struct Target {
    jobs: Option<Sender<Job>>,
    done: Receiver<u64>,
    pid: u32,
    thread: u32,
    host: Option<::std::thread::JoinHandle<()>>,
}

impl Target {
    fn new(wide: bool, suspended: bool) -> Target {
        let (jobs, take) = channel::<Job>();
        let (give, done) = channel();
        let (ids, said) = channel();
        let host = ::std::thread::spawn(move || {
            let mut p = Proc::new(wide, suspended);
            ids.send((p.pid(), p.m.thread)).unwrap();
            while let Ok(job) = take.recv() {
                if give.send(job(&mut p)).is_err() {
                    break;
                }
            }
        });
        let (pid, thread) = said.recv().unwrap();
        Target { jobs: Some(jobs), done, pid, thread, host: Some(host) }
    }

    fn start(&self, job: impl FnOnce(&mut Proc) -> u64 + Send + 'static) {
        self.jobs.as_ref().unwrap().send(Box::new(job)).unwrap();
    }

    fn result(&self) -> u64 {
        self.done.recv_timeout(PATIENCE).expect("the target's job ended")
    }

    fn run(&self, job: impl FnOnce(&mut Proc) -> u64 + Send + 'static) -> u64 {
        self.start(job);
        self.result()
    }

    fn still_running(&self) -> bool {
        self.done.recv_timeout(Duration::from_millis(200)).is_err()
    }

    /// The PC its first thread's initial context has (where its threads
    /// start: Windows' RtlUserThreadStart, OTW's BaseThreadInitThunk).
    fn thread_start(&self) -> u64 {
        let start = self.run(|p| initial_registers(&p.ctx, &mut p.m).rip);
        assert!(start != 0 && start != ENTRY, "{start:#x}: not the entry point");
        start
    }

    /// It waits to be resumed, created suspended (`starting`); once
    /// resumed, the job's result is where its first thread's code starts.
    fn wait_to_be_resumed(&self) {
        self.start(|p| {
            assert_eq!(SystemCalls::starting(&p.ctx, &mut p.m), None, "not ended meanwhile");
            SystemCalls::first_entry(&p.ctx, ENTRY)
        });
        let began = Instant::now();
        while !crate::win32::remote::serving(self.pid) {
            assert!(began.elapsed() < PATIENCE, "the suspended process came to be asked");
            ::std::thread::yield_now();
        }
    }

    /// Its first thread has come into a wait (the probe's Sleep(500) after
    /// starting it, #2133): asked before, GetThreadContext's question
    /// waited for the child's start too (filling NTDLL's exports, opening
    /// its event), and under load that took longer than the asker waits
    /// for a process that does not answer.
    fn wait_until_asleep(&self) {
        let key = crate::win32::kobj::KEY_THREAD | u64::from(self.thread);
        let began = Instant::now();
        loop {
            // (Out of time only if it had not come in by the deadline.)
            let late = began.elapsed() >= PATIENCE;
            if crate::win32::kobj::waited_for(self.pid, key) {
                return;
            }
            assert!(!late, "the child's thread came into its wait");
            ::std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Its first thread runs its own code from `registers`, held there
    /// whenever it is suspended, as the runners hold such a thread
    /// (serving what is asked of the process meanwhile); the job's
    /// result is the PC it went on from once resumed.
    fn run_held(&self, registers: FullRegisters) {
        self.start(move |p| {
            let id = p.m.thread;
            let began = Instant::now();
            while !crate::kernel::suspend::asked(id) {
                assert!(began.elapsed() < PATIENCE, "asked to stop");
                ::std::thread::sleep(Duration::from_millis(1));
            }
            crate::kernel::suspend::park(id, registers.clone(), false);
            while crate::kernel::suspend::holds(id, false) {
                SystemCalls::serve_requests(&p.ctx, &mut p.m);
                ::std::thread::sleep(Duration::from_millis(1));
            }
            crate::kernel::suspend::unpark(id).unwrap_or(registers).rip
        });
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        self.jobs.take();
        // (A test that failed leaves its target waiting: it is let go.)
        crate::kernel::suspend::forget(self.thread);
        kobj::with(|k| {
            if let Some(process) = k.processes.get_mut(&self.pid) {
                process.suspended = false;
            }
        });
        kobj::notify();
        if let Some(host) = self.host.take() {
            if !::std::thread::panicking() {
                let _ = host.join();
            }
        }
    }
}

/// x64's "initial:" lines of the context `c` holds.
fn initial_lines64(p: &mut Proc, c: &Context, names: &Names, what: &str) -> [String; 2] {
    let w = |p: &mut Proc, at: u32| names.of(c.word(p, at));
    let sp = c.word(p, 0x98);
    let first = format!(
        "{what}: flags {:#x} pc {} sp {} base-sp {:#x} sp&15 {} rax {} rbx {} rcx {} rdx {} rsi {} rdi {} rbp {} r8 {} r9 {} r10 {} r11 {} r12 {} r15 {}",
        c.flags(p), w(p, 0xF8), names.of(sp), u64::from(STACK_BASE) - sp, sp & 15, w(p, 0x78), w(p, 0x90), w(p, 0x80), w(p, 0x88), w(p, 0xA8), w(p, 0xB0), w(p, 0xA0), w(p, 0xB8), w(p, 0xC0), w(p, 0xC8), w(p, 0xD0), w(p, 0xD8), w(p, 0xF0)
    );
    let second = format!(
        "{what}: cs {:#x} ds {:#x} es {:#x} fs {:#x} gs {:#x} ss {:#x} eflags {:#x} mxcsr {:#x} fltcw {:#x} fltmx {:#x} dr0 {:x} dr6 {:x} dr7 {:x}",
        c.u16(p, 0x38), c.u16(p, 0x3A), c.u16(p, 0x3C), c.u16(p, 0x3E), c.u16(p, 0x40), c.u16(p, 0x42), c.u32(p, 0x44), c.u32(p, 0x34), c.u16(p, 0x100), c.u32(p, 0x118), c.word(p, 0x48), c.word(p, 0x68), c.word(p, 0x70)
    );
    [first, second]
}

/// x86's (and WOW64's) registers of the context `c` holds, as the
/// "initial:" and "wow64 get ALL" lines name them.
fn registers32(p: &mut Proc, c: &Context, names: &Names) -> String {
    let w = |p: &mut Proc, at: u32| names.of(c.word(p, at));
    let sp = c.word(p, 0xC4);
    format!(
        "pc {} sp {} base-sp {:#x} sp&15 {} eax {} ebx {} ecx {} edx {} esi {} edi {} ebp {}",
        w(p, 0xB8), names.of(sp), u64::from(STACK_BASE) - sp, sp & 15, w(p, 0xB0), w(p, 0xA4), w(p, 0xAC), w(p, 0xA8), w(p, 0xA0), w(p, 0x9C), w(p, 0xB4)
    )
}

fn segments32(p: &mut Proc, c: &Context) -> String {
    format!(
        "cs {:#x} ds {:#x} es {:#x} fs {:#x} gs {:#x} ss {:#x} eflags {:#x}",
        c.u32(p, 0xBC), c.u32(p, 0x98), c.u32(p, 0x94), c.u32(p, 0x90), c.u32(p, 0x8C), c.u32(p, 0xC8), c.u32(p, 0xC0)
    )
}

/// GetThreadContext of each ContextFlags part alone and of none, as the
/// "get NAME" lines say: its flags and where the PC and stack pointer
/// are named.
fn parts_lines(p: &mut Proc, c: &Context, names: &Names, handle: u64, kind: u64) -> Vec<String> {
    let all = if c.wide { 0x1F } else { 0x3F };
    let full = if c.wide { 0xB } else { 0x7 };
    let mut lines = Vec::new();
    for (name, flags) in [("CONTROL", CONTROL), ("INTEGER", INTEGER), ("SEGMENTS", SEGMENTS), ("FLOATING_POINT", FLOATING_POINT), ("DEBUG_REGISTERS", DEBUG_REGISTERS), ("FULL", full), ("ALL", all)] {
        c.fresh(p, kind | flags);
        let got = p.call("GetThreadContext", &[handle, u64::from(BUFFER)]).0;
        let (pc, sp) = (c.word(p, c.pc_at()), c.word(p, c.sp_at()));
        lines.push(format!("get {name} -> {got} flags {:#x} pc {} sp {}", c.flags(p), names.of(pc), names.of(sp)));
    }
    c.fresh(p, kind);
    let (got, error) = p.call("GetThreadContext", &[handle, u64::from(BUFFER)]);
    lines.push(format!("get 0 -> {got} error {error} flags {:#x}", c.flags(p)));
    lines
}

fn kept_parts(file: &str) -> Vec<String> {
    let mut lines: Vec<String> = ["CONTROL", "INTEGER", "SEGMENTS", "FLOATING_POINT", "DEBUG_REGISTERS", "FULL", "ALL"].iter().map(|n| kept(file, &format!("get {n} -> 1 flags"))).collect();
    lines.push(kept(file, "get 0 ->"));
    lines
}

#[test]
fn a_64_bit_child_created_suspended_gives_its_initial_context_and_starts_where_rcx_says() {
    let child = Target::new(true, true);
    let names = Names { start: child.thread_start() };
    child.wait_to_be_resumed();
    let mut a = Proc::new(true, false);
    let thread = a.first_thread_handle(&child);
    let c = Context { wide: true };
    c.fresh(&mut a, CONTEXT_AMD64 | 0x1F);
    assert_eq!(a.call("GetThreadContext", &[thread, u64::from(BUFFER)]), (1, 0), "{}", kept(KEPT64, "get ALL -> 1 error 0"));
    let [first, second] = initial_lines64(&mut a, &c, &names, "initial");
    assert_eq!(without(&first, &["base-sp"]), without(&kept(KEPT64, "initial: flags"), &["base-sp"]));
    assert_eq!(second, kept(KEPT64, "initial: cs"));
    assert_eq!(parts_lines(&mut a, &c, &names, thread, CONTEXT_AMD64), kept_parts(KEPT64));
    // Its count: the wait to be resumed counts 1.
    let suspend = a.call("SuspendThread", &[thread]).0;
    assert_eq!(format!("created suspended: suspend -> {suspend}"), kept(KEPT64, "created suspended: suspend"));
    let resume = a.call("ResumeThread", &[thread]).0;
    assert_eq!(format!("created suspended: resume -> {resume}"), kept(KEPT64, "created suspended: resume"));
    // A launcher's pattern: the entry point changed (CONTEXT_INTEGER).
    c.fresh(&mut a, CONTEXT_AMD64 | 0xB);
    a.call("GetThreadContext", &[thread, u64::from(BUFFER)]);
    c.set(&mut a, c.entry_at(), ALT);
    a.m.write_u32(BUFFER + 0x30, (CONTEXT_AMD64 | INTEGER) as u32).unwrap();
    let (set, error) = a.call("SetThreadContext", &[thread, u64::from(BUFFER)]);
    assert_eq!(format!("set INTEGER entry -> {set} error {error}"), kept(KEPT64, "set INTEGER entry"));
    c.fresh(&mut a, CONTEXT_AMD64 | 0xB);
    a.call("GetThreadContext", &[thread, u64::from(BUFFER)]);
    let read_back = format!("read back: pc {} rcx is alt {}", names.of(c.word(&mut a, 0xF8)), u8::from(c.word(&mut a, 0x80) == ALT));
    assert_eq!(read_back, kept(KEPT64, "read back"));
    assert!(child.still_running(), "it ran before it was resumed");
    let resume = a.call("ResumeThread", &[thread]).0;
    assert_eq!(format!("resume -> {resume}"), kept(KEPT64, "resume -> 1 exit 42").replace(" exit 42", ""));
    assert_eq!(child.result(), ALT, "it starts at the entry point Rcx was given");
}

#[test]
fn a_64_bit_child_whose_pc_was_moved_before_it_ran_starts_there() {
    let child = Target::new(true, true);
    child.wait_to_be_resumed();
    let mut a = Proc::new(true, false);
    let thread = a.first_thread_handle(&child);
    let c = Context { wide: true };
    c.fresh(&mut a, CONTEXT_AMD64 | CONTROL);
    a.call("GetThreadContext", &[thread, u64::from(BUFFER)]);
    c.set(&mut a, 0xF8, ALT + 0x10);
    let set = a.call("SetThreadContext", &[thread, u64::from(BUFFER)]).0;
    assert_eq!(format!("set CONTROL pc -> {set}"), kept(KEPT64, "set CONTROL pc"));
    assert_eq!(a.call("ResumeThread", &[thread]).0, 1);
    assert_eq!(child.result(), ALT + 0x10);
}

#[test]
fn a_32_bit_child_created_suspended_gives_its_initial_context_and_starts_where_eax_says() {
    let child = Target::new(false, true);
    let names = Names { start: child.thread_start() };
    child.wait_to_be_resumed();
    let mut a = Proc::new(false, false);
    let thread = a.first_thread_handle(&child);
    let c = Context { wide: false };
    c.fresh(&mut a, CONTEXT_I386 | 0x3F);
    assert_eq!(a.call("GetThreadContext", &[thread, u64::from(BUFFER)]), (1, 0));
    let first = format!("initial: flags {:#x} {}", c.flags(&mut a), registers32(&mut a, &c, &names));
    // (Where in its stack it starts differs from run to run.)
    assert_eq!(without(&first, &["base-sp", "sp&15"]), without(&kept(KEPT32, "initial: flags"), &["base-sp", "sp&15"]));
    let second = format!(
        "initial: {} fcw {:#x} ftag {:#x} extmx {:#x} dr0 {:x} dr6 {:x} dr7 {:x}",
        segments32(&mut a, &c), c.u32(&mut a, 0x1C), c.u32(&mut a, 0x24), c.u32(&mut a, 0xCC + 24), c.u32(&mut a, 4), c.u32(&mut a, 0x14), c.u32(&mut a, 0x18)
    );
    assert_eq!(second, kept(KEPT32, "initial: cs"));
    assert_eq!(parts_lines(&mut a, &c, &names, thread, CONTEXT_I386), kept_parts(KEPT32));
    assert_eq!(a.call("SuspendThread", &[thread]).0, 1, "{}", kept(KEPT32, "created suspended: suspend"));
    assert_eq!(a.call("ResumeThread", &[thread]).0, 2, "{}", kept(KEPT32, "created suspended: resume"));
    // CONTEXT_FULL with Eax changed ("set FULL entry -> 1", exit 44).
    c.fresh(&mut a, CONTEXT_I386 | 0x7);
    a.call("GetThreadContext", &[thread, u64::from(BUFFER)]);
    c.set(&mut a, c.entry_at(), ALT);
    let set = a.call("SetThreadContext", &[thread, u64::from(BUFFER)]).0;
    assert_eq!(format!("set FULL entry -> {set}"), kept(KEPT32, "set FULL entry"));
    assert_eq!(a.call("ResumeThread", &[thread]).0, 1);
    assert_eq!(child.result(), ALT, "it starts at the entry point Eax was given");
}

#[test]
fn a_64_bit_parent_reads_and_moves_a_32_bit_child_through_the_wow64_calls() {
    let child = Target::new(false, true);
    let names = Names { start: child.thread_start() };
    child.wait_to_be_resumed();
    let mut a = Proc::new(true, false);
    let thread = a.first_thread_handle(&child);
    let c = Context { wide: false };
    c.fresh(&mut a, CONTEXT_I386 | 0x3F);
    let (got, error) = a.call("Wow64GetThreadContext", &[thread, u64::from(BUFFER)]);
    let line = format!("wow64 get ALL -> {got} error {error} flags {:#x} {}", c.flags(&mut a), registers32(&mut a, &c, &names));
    // (ctx1108.c's WOW64 line does not print sp&15.)
    let line = without(&line, &["base-sp"]).replace(" sp&15 4", "").replace(" sp&15 8", "").replace(" sp&15 12", "").replace(" sp&15 0", "");
    assert_eq!(line, without(&kept(KEPT64, "wow64 get ALL"), &["base-sp"]));
    let segments = format!("wow64: {} fcw {:#x} extmx {:#x}", segments32(&mut a, &c), c.u32(&mut a, 0x1C), c.u32(&mut a, 0xCC + 24));
    assert!(kept(KEPT64, "wow64: cs").starts_with(&segments), "{segments}");
    c.fresh(&mut a, CONTEXT_I386 | CONTROL);
    let got = a.call("Wow64GetThreadContext", &[thread, u64::from(BUFFER)]).0;
    let line = format!("wow64 get CONTROL -> {got} flags {:#x} eax untouched {}", c.flags(&mut a), u8::from(c.u32(&mut a, 0xB0) == 0xCCCC_CCCC));
    assert_eq!(line, kept(KEPT64, "wow64 get CONTROL"));
    assert_eq!(a.call("Wow64SuspendThread", &[thread]).0, 1, "{}", kept(KEPT64, "wow64 created suspended: suspend"));
    assert_eq!(a.call("ResumeThread", &[thread]).0, 2, "{}", kept(KEPT64, "wow64 created suspended: resume"));
    c.fresh(&mut a, CONTEXT_I386 | 0x7);
    a.call("Wow64GetThreadContext", &[thread, u64::from(BUFFER)]);
    c.set(&mut a, c.entry_at(), ALT);
    a.m.write_u32(BUFFER, (CONTEXT_I386 | INTEGER) as u32).unwrap();
    let set = a.call("Wow64SetThreadContext", &[thread, u64::from(BUFFER)]).0;
    assert_eq!(format!("wow64 set INTEGER entry -> {set}"), kept(KEPT64, "wow64 set INTEGER entry"));
    assert_eq!(a.call("ResumeThread", &[thread]).0, 1);
    assert_eq!(child.result(), ALT);
}

#[test]
fn the_wow64_calls_refuse_a_64_bit_processs_thread_and_wow64_suspend_thread_suspends_it() {
    let child = Target::new(true, true);
    child.wait_to_be_resumed();
    let mut a = Proc::new(true, false);
    let thread = a.first_thread_handle(&child);
    let c = Context { wide: false };
    c.fresh(&mut a, CONTEXT_I386 | 0x7);
    let (got, error) = a.call("Wow64GetThreadContext", &[thread, u64::from(BUFFER)]);
    assert_eq!(format!("wow64 get of a 64-bit thread -> {got} error {error} flags {:#x}", c.flags(&mut a)), kept(KEPT64, "wow64 get of a 64-bit thread"));
    let (set, error) = a.call("Wow64SetThreadContext", &[thread, u64::from(BUFFER)]);
    assert_eq!(format!("wow64 set of a 64-bit thread -> {set} error {error}"), kept(KEPT64, "wow64 set of a 64-bit thread"));
    let (suspend, error) = a.call("Wow64SuspendThread", &[thread]);
    assert_eq!(format!("wow64 suspend of a 64-bit thread -> {suspend} error {error}"), kept(KEPT64, "wow64 suspend of a 64-bit thread"));
    assert_eq!(a.call("ResumeThread", &[thread]).0, 2, "{}", kept(KEPT64, "then resume -> 2"));
    assert_eq!(a.call("ResumeThread", &[thread]).0, 1);
    assert_eq!(child.result(), ENTRY, "it starts at its entry point");
}

/// A thread of a running child, in its own code: its registers there.
fn spinning(wide: bool) -> FullRegisters {
    let mut registers = FullRegisters { rip: u64::from(IMAGE) + 0x1500, eflags: 0x246, ..FullRegisters::default() };
    registers.gpr[4] = u64::from(STACK_BASE) - 0x100;
    if !wide {
        registers.gpr[0] = 7;
    }
    registers
}

/// A running child's thread suspended in its own code, read, resumed,
/// read while it runs, and moved, by a parent of the child's kind.
fn a_running_thread_is_suspended_read_and_moved(wide: bool) {
    let kept_file = if wide { KEPT64 } else { KEPT32 };
    let (kind, all) = if wide { (CONTEXT_AMD64, 0x1F) } else { (CONTEXT_I386, 0x3F) };
    let child = Target::new(wide, false);
    let mut a = Proc::new(wide, false);
    let thread = a.open_thread(&child, THREAD_ALL_ACCESS);
    let names = Names { start: 1 };
    let c = Context { wide };
    child.run_held(spinning(wide));
    let first = a.call("SuspendThread", &[thread]).0;
    let again = a.call("SuspendThread", &[thread]).0;
    assert!(child.still_running(), "it stops while suspended");
    assert_eq!(format!("spin: suspend -> {first}, again -> {again}, frozen 1"), kept(kept_file, "spin: suspend"));
    c.fresh(&mut a, kind | all);
    let got = a.call("GetThreadContext", &[thread, u64::from(BUFFER)]).0;
    let (pc, sp) = (c.word(&mut a, c.pc_at()), c.word(&mut a, c.sp_at()));
    assert_eq!(format!("spin: get -> {got} flags {:#x} pc {} sp {}", c.flags(&mut a), names.of(pc), names.of(sp)), kept(kept_file, "spin: get"));
    let resume = a.call("ResumeThread", &[thread]).0;
    assert!(child.still_running(), "still suspended once");
    assert_eq!(format!("spin: resume -> {resume}, frozen 1"), kept(kept_file, "spin: resume -> 2"));
    let resume = a.call("ResumeThread", &[thread]).0;
    assert_eq!(child.result(), spinning(wide).rip, "it went on from where it was");
    assert_eq!(format!("spin: resume -> {resume}, frozen 0"), kept(kept_file, "spin: resume -> 1"));
    assert_eq!(a.call("ResumeThread", &[thread]).0, 0, "{}", kept(kept_file, "spin: resume not suspended"));
    // Running, not suspended: stopped for the read, and goes on.
    child.run_held(spinning(wide));
    c.fresh(&mut a, kind | CONTROL);
    let got = a.call("GetThreadContext", &[thread, u64::from(BUFFER)]).0;
    assert_eq!(format!("spin running: get -> {got} pc {}", names.of(c.word(&mut a, c.pc_at()))), kept(kept_file, "spin running: get"));
    assert_eq!(child.result(), spinning(wide).rip, "it went on after the read");
    assert!(!crate::kernel::suspend::asked(child.thread));
    // Moved while suspended: it goes on there.
    child.run_held(spinning(wide));
    assert_eq!(a.call("SuspendThread", &[thread]).0, 0);
    c.fresh(&mut a, kind | CONTROL);
    a.call("GetThreadContext", &[thread, u64::from(BUFFER)]);
    c.set(&mut a, c.pc_at(), ALT);
    let set = a.call("SetThreadContext", &[thread, u64::from(BUFFER)]).0;
    assert_eq!(format!("spin: set CONTROL pc -> {set}"), kept(kept_file, "spin: set CONTROL pc"));
    assert_eq!(a.call("ResumeThread", &[thread]).0, 1);
    assert_eq!(child.result(), ALT, "it went on where SetThreadContext put it");
}

#[test]
fn a_64_bit_childs_running_thread_is_suspended_read_and_moved() {
    a_running_thread_is_suspended_read_and_moved(true);
}

#[test]
fn a_32_bit_childs_running_thread_is_suspended_read_and_moved() {
    a_running_thread_is_suspended_read_and_moved(false);
}

#[test]
fn nt_suspend_process_and_nt_resume_process_count_on_each_thread() {
    let child = Target::new(true, false);
    let mut a = Proc::new(true, false);
    let thread = a.open_thread(&child, THREAD_ALL_ACCESS);
    let process = a.process_handle(&child);
    let frozen = || u8::from(crate::kernel::suspend::asked(child.thread));
    let nt = |a: &mut Proc, name: &str| a.call(name, &[process]).0;
    let mut lines = Vec::new();
    let status = nt(&mut a, "NtSuspendProcess");
    lines.push(format!("NtSuspendProcess -> {status:#x} frozen {}", frozen()));
    lines.push(format!("after NtSuspendProcess: suspend -> {}", a.call("SuspendThread", &[thread]).0));
    lines.push(format!("after NtSuspendProcess: resume -> {} frozen {}", a.call("ResumeThread", &[thread]).0, frozen()));
    lines.push(format!("NtSuspendProcess again -> {:#x}", nt(&mut a, "NtSuspendProcess")));
    lines.push(format!("NtResumeProcess -> {:#x} frozen {}", nt(&mut a, "NtResumeProcess"), frozen()));
    lines.push(format!("NtResumeProcess -> {:#x} frozen {}", nt(&mut a, "NtResumeProcess"), frozen()));
    lines.push(format!("NtResumeProcess not suspended -> {:#x}", nt(&mut a, "NtResumeProcess")));
    lines.push(format!("then suspend -> {}", a.call("SuspendThread", &[thread]).0));
    lines.push(format!("NtResumeProcess of a suspended thread -> {:#x} frozen {}", nt(&mut a, "NtResumeProcess"), frozen()));
    lines.push(format!("then resume -> {}", a.call("ResumeThread", &[thread]).0));
    let kept_lines: Vec<String> = KEPT64.lines().skip_while(|l| !l.starts_with("NtSuspendProcess ->")).take(lines.len()).map(str::to_string).collect();
    assert_eq!(lines, kept_lines);
    // Of its own process: not done so.
    assert_eq!(a.call("NtSuspendProcess", &[u64::from(u32::MAX)]).0, 0xC000_0002);
}

#[test]
fn a_child_created_suspended_counts_nt_suspend_process_and_nt_resume_process_starts_it() {
    let child = Target::new(true, true);
    child.wait_to_be_resumed();
    let mut a = Proc::new(true, false);
    let thread = a.first_thread_handle(&child);
    let process = a.process_handle(&child);
    assert_eq!(a.call("NtSuspendProcess", &[process]).0, 0);
    assert_eq!(a.call("SuspendThread", &[thread]).0, 2);
    assert_eq!(a.call("ResumeThread", &[thread]).0, 3);
    assert_eq!(a.call("NtResumeProcess", &[process]).0, 0);
    assert!(child.still_running(), "still suspended once");
    assert_eq!(a.call("NtResumeProcess", &[process]).0, 0);
    assert_eq!(child.result(), ENTRY);
}

#[test]
fn each_call_on_another_processs_thread_needs_its_right() {
    const RIGHTS: &[(&str, u64)] = &[
        ("QUERY_INFORMATION", 0x40),
        ("QUERY_LIMITED", 0x800),
        ("GET_CONTEXT", 0x8),
        ("SET_CONTEXT", 0x10),
        ("SUSPEND_RESUME", 0x2),
        ("GET_CONTEXT|SUSPEND_RESUME", 0xA),
        ("SET_INFORMATION", 0x20),
    ];
    let child = Target::new(true, false);
    let mut a = Proc::new(true, false);
    let full = a.open_thread(&child, THREAD_ALL_ACCESS);
    child.run_held(spinning(true));
    assert_eq!(a.call("SuspendThread", &[full]).0, 0);
    // Its CONTROL part, to set again; the context each call reads.
    const SAVED: u32 = 0x8000;
    let c = Context { wide: true };
    c.fresh(&mut a, CONTEXT_AMD64 | CONTROL);
    assert_eq!(a.call("GetThreadContext", &[full, u64::from(BUFFER)]).0, 1);
    let saved = a.m.read_bytes(BUFFER, c.size()).unwrap();
    a.m.write_bytes(SAVED, &saved).unwrap();
    for &(name, access) in RIGHTS {
        let h = a.open_thread(&child, access);
        c.fresh(&mut a, CONTEXT_AMD64 | CONTROL);
        let (got, eg) = a.call("GetThreadContext", &[h, u64::from(BUFFER)]);
        let (set, es) = a.call("SetThreadContext", &[h, u64::from(SAVED)]);
        let (s, ss) = a.call("SuspendThread", &[h]);
        let (r, rs) = a.call("ResumeThread", &[h]);
        let line = format!("access {name}: open 1 get {got}/{eg} set {set}/{es} suspend {}/{ss} resume {}/{rs}", s as i64, r as i64);
        assert_eq!(line, kept(KEPT64, &format!("access {name}:")));
    }
    assert_eq!(a.call("ResumeThread", &[full]).0, 1);
    assert_eq!(child.result(), spinning(true).rip);
}

// ── A thread asleep in a wait (#1570: ctx1108.c round 1570) ──

/// Where SetThreadContext moves a waiting thread: code of no module (the
/// probe's planted stub).
const PLANTED: u64 = 0x60_0000;
/// Where the waiting thread's call returns.
const RETURN: u64 = (IMAGE + 0x1800) as u64;
/// Its stack pointer at the call's thunk: at the return address.
const WAIT_SP: u64 = (STACK_BASE - 0x400) as u64;
const NAME: u32 = 0x6000;

fn put_name(m: &mut Views, name: &str) {
    let bytes: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes(NAME, &bytes).unwrap();
}

/// The child's first thread waits on the event named `name`
/// (WaitForSingleObject, INFINITE), at the call's thunk with the return
/// address at its stack pointer and Rbx 0xDC, its CPU of its own; the
/// job's result is 100 + the call's (the probe's exit code), and
/// `landed` gets the registers it went on from if it was moved.
fn wait_on(child: &Target, wide: bool, name: &'static str, landed: ::std::sync::Arc<::std::sync::Mutex<Option<FullRegisters>>>) {
    child.start(move |p| {
        crate::win32::nt::ntdll_exports(&p.ctx, &mut p.m);
        put_name(&mut p.m, name);
        let event = p.call("OpenEventW", &[0x10_0002, 0, u64::from(NAME)]).0;
        assert_ne!(event, 0, "the event {name}");
        let mut at = FullRegisters { rip: 0x7000_0040, eflags: 0x246, ..FullRegisters::default() };
        at.gpr[4] = WAIT_SP;
        at.gpr[3] = 0xDC;
        if wide {
            p.m.write_u64(WAIT_SP as u32, RETURN).unwrap();
        } else {
            p.m.write_u32(WAIT_SP as u32, RETURN as u32).unwrap();
        }
        let mut w = super::asleep_tests::Waiter::new(&mut p.m, at, true);
        let import = ImportName::ByName("WaitForSingleObject".into());
        let outcome = SystemCalls::call(&p.ctx, &mut w, "kernel32.dll", &import, &Args::from_wide(&[event, 0xFFFF_FFFF], wide), 0).unwrap();
        *landed.lock().unwrap() = w.resumed.take();
        100 + u64::from(outcome.value)
    });
}

/// How the round sets the waiting thread's context.
#[derive(Clone, Copy, PartialEq, Debug)]
enum How {
    Control,
    Integer,
    SuspendedSignal,
    Unchanged,
    RaxOnly,
}

/// A child's thread waiting on an event, suspended, read, its context
/// set as `how` says, resumed, the event set: the round's lines for
/// `tag`.
fn a_waiting_thread_is_set(wide: bool, how: How, tag: &str) {
    let kept_file = if wide { KEPT64 } else { KEPT32 };
    // CONTEXT's Rax, Rcx, Rdx and Rbx (x86: Eax, Ecx, Edx, Ebx).
    let (kind, rax_at, rcx_at, rdx_at, rbx_at) = if wide { (CONTEXT_AMD64, 0x78, 0x80, 0x88, 0x90) } else { (CONTEXT_I386, 0xB0, 0xAC, 0xA8, 0xA4) };
    let name: &'static str = Box::leak(format!("Local\\ctx1570-{tag}-{wide}").into_boxed_str());
    let child = Target::new(wide, false);
    let mut a = Proc::new(wide, false);
    crate::win32::nt::ntdll_exports(&a.ctx, &mut a.m);
    put_name(&mut a.m, name);
    let event = a.call("CreateEventW", &[0, 0, 0, u64::from(NAME)]).0;
    let thread = a.open_thread(&child, THREAD_ALL_ACCESS);
    let landed = ::std::sync::Arc::new(::std::sync::Mutex::new(None));
    wait_on(&child, wide, name, landed.clone());
    child.wait_until_asleep();
    let c = Context { wide };
    let suspend = a.call("SuspendThread", &[thread]).0;
    c.fresh(&mut a, kind | CONTROL | INTEGER);
    let (got, error) = a.call("GetThreadContext", &[thread, u64::from(BUFFER)]);
    assert_eq!(got, 1, "error {error}, parked {:?}", crate::kernel::suspend::parked(child.thread));
    let (pc, sp) = (c.word(&mut a, c.pc_at()), c.word(&mut a, c.sp_at()));
    if how == How::Control {
        let line = format!("kind event: suspend -> {suspend} get -> 1 pc {}", super::asleep_tests::stub_of(&a.ctx, pc));
        assert_eq!(line, format!("kind event: suspend -> 0 get -> 1 pc {}", super::asleep_tests::kept_pc(kept_file, "kind event:")));
        assert_eq!(sp, WAIT_SP, "at the return address (KERNELBASE's on Windows, the program's here)");
    }
    let flags = match how {
        How::Control | How::SuspendedSignal => CONTROL,
        How::Integer | How::Unchanged => CONTROL | INTEGER,
        How::RaxOnly => INTEGER,
    };
    if !matches!(how, How::Unchanged | How::RaxOnly) {
        c.set(&mut a, c.pc_at(), PLANTED);
    }
    if matches!(how, How::Integer | How::RaxOnly) {
        c.set(&mut a, rax_at, 0x55);
    }
    if how == How::Integer {
        c.set(&mut a, rcx_at, 0x1111);
        c.set(&mut a, rbx_at, 0x3333);
        c.set(&mut a, rdx_at, 0x4444);
    }
    let rbx = c.word(&mut a, rbx_at);
    a.m.write_u32(BUFFER + c.flags_at(), (kind | flags) as u32).unwrap();
    let (set, error) = a.call("SetThreadContext", &[thread, u64::from(BUFFER)]);
    let mut first = format!("{tag}: suspend -> {suspend} set -> {set} error {}", if set == 1 { 0 } else { error });
    if how == How::SuspendedSignal {
        // Set while it is suspended: its wait takes nothing yet.
        a.call("SetEvent", &[event]);
        first += &format!(" landed while suspended {}", u8::from(!child.still_running()));
    }
    let resume = a.call("ResumeThread", &[thread]).0;
    first += &format!(" resume -> {resume}");
    assert_eq!(first, kept(kept_file, &format!("{tag}: suspend")));
    // Not moved at once: it waits on until the event comes.
    let early = if how == How::SuspendedSignal {
        0
    } else {
        let early = !child.still_running();
        a.call("SetEvent", &[event]);
        u8::from(early)
    };
    let exit = child.result();
    let landed = landed.lock().unwrap().take();
    let consumed = if a.call("WaitForSingleObject", &[event, 0]).0 == 0x102 { "consumed" } else { "unconsumed" };
    let names = Names { start: 1 };
    let (line, kept_line) = match &landed {
        Some(r) => (
            format!(
                "{tag}: early {early} landed 1 rax {} rcx {} sp-same {} rbx-same {} rbx * rdx {} event {consumed} exit *",
                names.of(r.gpr[0]),
                names.of(r.gpr[1]),
                u8::from(r.gpr[4] == sp),
                u8::from(r.gpr[3] == rbx),
                names.of(r.gpr[2])
            ),
            without(&kept(kept_file, &format!("{tag}: early")), &["rbx", "exit"]),
        ),
        None => (format!("{tag}: early {early} landed 0 event {consumed} exit {exit}"), kept(kept_file, &format!("{tag}: early"))),
    };
    assert_eq!(line, kept_line, "{how:?} wide {wide}");
    if let Some(r) = landed {
        assert_eq!(r.rip, PLANTED, "it went on where SetThreadContext put it");
    }
}

fn each_way_a_waiting_thread_is_set(wide: bool) {
    for (how, tag) in [
        (How::Control, "set control"),
        (How::Integer, "set integer"),
        (How::SuspendedSignal, "set suspended-signal"),
        (How::Unchanged, "set unchanged"),
        (How::RaxOnly, "set rax-only"),
    ] {
        a_waiting_thread_is_set(wide, how, tag);
    }
}

#[test]
fn a_64_bit_childs_thread_asleep_in_a_wait_is_read_in_ntdll_and_moved_as_its_wait_ends() {
    each_way_a_waiting_thread_is_set(true);
}

#[test]
fn a_32_bit_childs_thread_asleep_in_a_wait_is_read_in_ntdll_and_moved_as_its_wait_ends() {
    each_way_a_waiting_thread_is_set(false);
}
