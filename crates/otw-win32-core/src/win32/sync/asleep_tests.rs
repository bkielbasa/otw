//! A thread asleep in a wait (#1570): its registers where Windows has
//! them, and a context set while it waits taken up as its wait ends,
//! replaying `ctx1108.c` round 1570 (testdata/ctx1108-windows.txt for
//! x64, ctx1108-x86-windows.txt for x86, Windows Server 2025). Another
//! process's waiting thread is in `remote_thread_tests`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::{FullRegisters, GuestMemory, Registers, Resume};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;

const KEPT64: &str = include_str!("../testdata/ctx1108-windows.txt");
const KEPT32: &str = include_str!("../testdata/ctx1108-x86-windows.txt");

/// A thread's memory, as its runner gives it: its registers at the
/// call's thunk (the return address at its stack pointer), whether other
/// threads run meanwhile (on CPUs of their own), another thread of the
/// process off the CPU (taking turns) with its registers where its call
/// returns, and what the call asked to go on from.
pub(super) struct Waiter<'a> {
    pub(super) m: &'a mut Views,
    pub(super) at_thunk: FullRegisters,
    pub(super) others: bool,
    pub(super) off_cpu: Option<(u32, FullRegisters)>,
    pub(super) resumed: Option<FullRegisters>,
}

impl<'a> Waiter<'a> {
    pub(super) fn new(m: &'a mut Views, at_thunk: FullRegisters, others: bool) -> Waiter<'a> {
        Waiter { m, at_thunk, others, off_cpu: None, resumed: None }
    }
}

impl GuestMemory for Waiter<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.m.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.m.current_thread()
    }
    fn is_worker(&self) -> bool {
        self.others
    }
    fn others_running(&self) -> bool {
        self.others
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.at_thunk.clone())
    }
    fn registers(&mut self) -> Option<Registers> {
        let g = |slot: usize| self.at_thunk.gpr[slot] as u32;
        Some(Registers { eax: g(0), ecx: g(1), edx: g(2), ebx: g(3), esp: g(4), ebp: g(5), esi: g(6), edi: g(7) })
    }
    fn thread_registers(&mut self, id: u32) -> Option<FullRegisters> {
        self.off_cpu.as_ref().filter(|(t, _)| *t == id).map(|(_, r)| r.clone())
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed = Some(registers);
    }
    fn request_resume(&mut self, r: Resume) {
        // (A 32-bit thread's, as the runner takes them up.)
        let mut full = FullRegisters { rip: u64::from(r.eip), eflags: u64::from(r.eflags.unwrap_or(0)), ..FullRegisters::default() };
        full.gpr[4] = u64::from(r.esp);
        full.gpr[5] = u64::from(r.ebp);
        if let Some([eax, ebx, ecx, edx, esi, edi]) = r.regs {
            for (slot, value) in [(0, eax), (3, ebx), (1, ecx), (2, edx), (6, esi), (7, edi)] {
                full.gpr[slot] = u64::from(value);
            }
        }
        self.resumed = Some(full);
    }
}

/// A process (`wide`: 64-bit) with NTDLL's exports written, as it starts.
pub(super) fn process(wide: bool, m: &mut Views) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
    ctx.shared.borrow_mut().x64 = wide;
    crate::win32::nt::ntdll_exports(&ctx, m);
    ctx
}

/// The NTDLL or win32u function whose system call stub `pc` is in, named
/// as `ctx1108.c` names the PC's module and function ("pc ntdll
/// NtWaitForSingleObject", "pc win32u NtUserGetMessage"), or "other".
pub(super) fn stub_of(ctx: &ApiContext, pc: u64) -> String {
    let mut win32u = crate::win32::nt::win32u::WIN32U_EXPORTS.iter().map(|&(name, _)| name);
    if let Some(name) = win32u.find(|name| crate::win32::nt::win32u::win32u_stub_return(ctx, name).is_some_and(|(at, _)| u64::from(at) == pc)) {
        return format!("win32u {name}");
    }
    let services = ctx.shared.borrow().nt.services.clone();
    let image = u64::from(crate::kernel::memory::NTDLL_HANDLE)..u64::from(crate::kernel::memory::NTDLL_HANDLE) + u64::from(crate::kernel::memory::NTDLL_SIZE);
    if !image.contains(&pc) {
        return "other".into();
    }
    services
        .iter()
        .find(|name| crate::win32::nt::service_stub_return(ctx, name).is_some_and(|(at, _)| u64::from(at) == pc))
        .map_or("ntdll".into(), |name| format!("ntdll {name}"))
}

/// The kept line's PC: its module and function, the offset left out (a
/// stub of OTW's has its own length).
pub(super) fn kept_pc(file: &str, start: &str) -> String {
    let line = file.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no {start:?} line"));
    let pc = line.split(" pc ").nth(1).unwrap();
    pc.split('+').next().unwrap().to_string()
}

/// A thread's registers where its call returns: the return address,
/// the stack past it.
fn returning(wide: bool) -> FullRegisters {
    let mut full = FullRegisters { rip: 0x40_1800, eflags: 0x246, ..FullRegisters::default() };
    full.gpr[4] = 0x2F_FC00 + if wide { 8 } else { 4 };
    full.gpr[3] = 0xDC;
    full
}

#[test]
fn a_thread_in_each_kind_of_wait_is_in_ntdlls_stub_of_it() {
    for wide in [true, false] {
        let kept = if wide { KEPT64 } else { KEPT32 };
        let mut m = Views::new(if wide { 8 } else { 4 });
        let ctx = process(wide, &mut m);
        for (kind, wait) in [
            ("kind event:", Wait { handles: vec![0x40], ..Wait::default() }),
            ("kind multi:", Wait { handles: vec![0x40, 0x44], ..Wait::default() }),
            ("kind alert:", Wait { alertable: true, ..Wait::default() }),
        ] {
            let mut full = returning(wide);
            asleep::shape(&ctx, &wait, &mut full);
            assert_eq!(stub_of(&ctx, full.rip), kept_pc(kept, kind), "{kind} wide {wide}");
            // Its stack pointer at the return address; x64's Rax the
            // service number ("rax 0x4"), x86's Eax 0.
            assert_eq!(full.gpr[4], 0x2F_FC00);
            if wide {
                assert!(full.gpr[0] != 0 && full.gpr[0] < 0x100, "rax {:#x}", full.gpr[0]);
            } else {
                assert!(kept_line(kept, &format!("{kind} flags")).contains(" eax 0 "));
                assert_eq!(full.gpr[0], 0);
            }
            assert_eq!(full.gpr[3], 0xDC, "the other registers as they are");
        }
        // A wait for messages is in win32u's stub of its call (#1602;
        // its USER32 frame: `win32u_waits_tests`); one whose call OTW
        // does not know is left where the call returns.
        let mut full = returning(wide);
        asleep::shape(&ctx, &Wait { messages: true, win32u: Some(asleep::GET_MESSAGE), ..Wait::default() }, &mut full);
        assert_eq!(stub_of(&ctx, full.rip), kept_pc(kept, "kind message:"));
        let mut full = returning(wide);
        asleep::shape(&ctx, &Wait { messages: true, ..Wait::default() }, &mut full);
        assert_eq!(full, returning(wide));
    }
}

#[test]
fn a_moved_thread_goes_on_with_the_waits_status_as_windows_returns_from_the_call() {
    for (wide, kept) in [(true, KEPT64), (false, KEPT32)] {
        let reported = FullRegisters { rip: 0xFFF0_812A, ..returning(wide) };
        let planted = 0x60_0000;
        // CONTROL: the PC set; Rax the status, Rcx an address of no module
        // (the new PC), Rdx 0, the stack pointer and Rbx as they were.
        let set = FullRegisters { rip: planted, ..reported.clone() };
        let got = asleep::landing(&set, &reported, 0, wide, false).unwrap();
        assert_eq!((got.rip, got.gpr[0], got.gpr[1], got.gpr[2], got.gpr[4], got.gpr[3]), (planted, 0, planted, 0, reported.gpr[4], 0xDC));
        assert!(kept.contains("set control: early 0 landed 1 rax 0 rcx other sp-same 1 rbx-same 1"));
        // INTEGER too: Rbx as set; not Rax, Rcx or Rdx.
        let mut set = set.clone();
        set.gpr[0] = 0x55;
        set.gpr[1] = 0x1111;
        set.gpr[3] = 0x3333;
        set.gpr[2] = 0x4444;
        let got = asleep::landing(&set, &reported, 0, wide, false).unwrap();
        assert_eq!((got.gpr[0], got.gpr[1], got.gpr[3], got.gpr[2]), (0, planted, 0x3333, 0));
        assert!(kept.contains("set integer: early 0 landed 1 rax 0 rcx other sp-same 1 rbx-same 1 rbx 0x3333 rdx 0"));
        // An alertable wait its APC ended: 0xC0, Rcx 0.
        let got = asleep::landing(&FullRegisters { rip: planted, ..reported.clone() }, &reported, 0xC0, wide, false).unwrap();
        assert_eq!((got.rip, got.gpr[0], got.gpr[1], got.gpr[2]), (planted, 0xC0, 0, 0));
        assert!(kept.contains("set alert: early 0 landed 1 rax 0xc0 rcx 0 sp-same 1 rbx-same 1"));
        // Set back unchanged, or only Rax: the call returns as it would.
        assert_eq!(asleep::landing(&reported, &reported, 0, wide, false), None);
        let rax_only = FullRegisters { gpr: { let mut g = reported.gpr; g[0] = 0x55; g }, ..reported.clone() };
        assert_eq!(asleep::landing(&rax_only, &reported, 0, wide, false), None);
        assert!(kept.contains("set unchanged: early 0 landed 0 event consumed exit 100"));
        assert!(kept.contains("set rax-only: early 0 landed 0 event consumed exit 100"));
    }
}

/// A KERNEL32 call by `memory`'s thread: its result.
fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let wide = memory.ptr_size() == 8;
    let outcome = SystemCalls::call(ctx, memory, "kernel32.dll", &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn a_thread_of_the_process_off_the_cpu_in_its_wait_is_read_and_moved_as_its_wait_ends() {
    // "own control": a thread of the same process (here taking turns,
    // off the CPU in its wait) is read in its stub, its PC set; it runs
    // there once its wait has taken the event.
    const INFINITE: u64 = 0xFFFF_FFFF;
    const BUFFER: u32 = 0x5000;
    let (debugger, waiter) = (0x5157_0001, 0x5157_0002);
    let mut m = Views::new(8);
    m.thread = debugger;
    let ctx = process(true, &mut m);
    let mut w = Waiter::new(&mut m, FullRegisters::default(), false);
    let event = call(&ctx, &mut w, "CreateEventW", &[0, 0, 1, 0]);
    // The waiting thread's wait, made again once it is run.
    ctx.shared.borrow_mut().sync.waits.insert(waiter, Wait { handles: vec![event as u32], timeout: INFINITE as u32, ..Wait::default() });
    w.off_cpu = Some((waiter, returning(true)));
    w.write_bytes(BUFFER, &[0xCC; 0x4D0]).unwrap();
    w.write_u32(BUFFER + 0x30, 0x10_0003).unwrap();
    assert!(crate::win32::nt6::thread_context(&ctx, &mut w, waiter, u64::from(BUFFER)));
    let pc = w.read_u64(BUFFER + 0xF8).unwrap();
    let sp = w.read_u64(BUFFER + 0x98).unwrap();
    assert_eq!(stub_of(&ctx, pc), kept_pc(KEPT64, "kind event:"));
    assert_eq!(sp, 0x2F_FC00, "at the return address");
    // Its PC set (CONTEXT_CONTROL).
    w.write_u64(BUFFER + 0xF8, 0x60_0000).unwrap();
    w.write_u32(BUFFER + 0x30, 0x10_0001).unwrap();
    assert!(crate::win32::nt6::set_thread_context(&ctx, &mut w, waiter, u64::from(BUFFER)), "{}", kept_line(KEPT64, "own control: suspend"));
    w.write_u32(BUFFER + 0x30, 0x10_0001).unwrap();
    assert!(crate::win32::nt6::thread_context(&ctx, &mut w, waiter, u64::from(BUFFER)));
    assert_eq!(w.read_u64(BUFFER + 0xF8), Some(0x60_0000), "read back as set");
    // Its turn: the wait made again takes the event, and the call goes
    // on where it was moved.
    w.off_cpu = None;
    w.m.thread = waiter;
    w.at_thunk = FullRegisters { rip: 0x7000_0040, ..returning(true) };
    assert_eq!(call(&ctx, &mut w, "WaitForSingleObject", &[event, INFINITE]), 0);
    let landed = w.resumed.take().expect("moved");
    let names = |v: u64| if v == 0 { "0".to_string() } else if v == 0x60_0000 { "other".into() } else { format!("{v:#x}") };
    let line = format!(
        "own control: early 0 landed 1 rax {} rcx {} sp-same {} rbx-same {} rbx * rdx {} event {} exit *",
        names(landed.gpr[0]),
        names(landed.gpr[1]),
        u8::from(landed.gpr[4] == sp),
        u8::from(landed.gpr[3] == 0xDC),
        names(landed.gpr[2]),
        if call(&ctx, &mut w, "WaitForSingleObject", &[event, 0]) == 0x102 { "consumed" } else { "unconsumed" },
    );
    assert_eq!(landed.rip, 0x60_0000);
    assert_eq!(line, super::remote_thread_tests::without(&kept_line(KEPT64, "own control: early"), &["rbx", "exit"]));
    assert_eq!(crate::kernel::suspend::parked(waiter), None, "no longer kept");
    // A later call of the thread returns as it would.
    assert_eq!(call(&ctx, &mut w, "WaitForSingleObject", &[event, 0]), 0x102);
    assert!(w.resumed.is_none());
}

/// The kept line that starts so.
pub(super) fn kept_line(file: &str, start: &str) -> String {
    file.lines().find(|line| line.starts_with(start)).unwrap_or_else(|| panic!("no {start:?} line")).to_string()
}
