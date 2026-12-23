//! A 32-bit process's NTDLL exception calls replayed against what
//! Windows printed for `rtl1445.c` (`testdata/rtl1445-windows.txt`,
//! Server 2025 under WOW64, the same on 2022; #1445): RtlRaiseException,
//! NtRaiseException, RtlCaptureContext, NtContinue, RtlUnwind, an
//! exception raised in a handler and a frame handler's wrong answers. The
//! thread here has the probe's raw frames (h1 outermost, each a
//! registration record of its own on the stack), a vectored handler, a
//! vectored continue handler and the unhandled-exception filter
//! (EXCEPTION_EXECUTE_HANDLER), and prints what each sees as the probe
//! does.
//!
//! After the filter's EXCEPTION_EXECUTE_HANDLER the frames are unwound
//! from the thread's start frame (their `h1: code 0xC0000027 flags 0x2
//! ... addr ntdll.dll` lines, #1561). An address is shown by the module
//! it is in (NTDLL's or KERNELBASE's image, #1564): RaiseException's is
//! KERNELBASE's, an exception NTDLL raises and an unwind's record of
//! NTDLL's are at NTDLL's with NTDLL's context. Left out of the
//! comparison, each said where: the rounds after the first of a handler
//! answering wrongly while unwinding.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::eh;
use crate::kernel::memory::{FullRegisters, Registers, Resume};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const WINDOWS: &str = include_str!("testdata/rtl1445-windows.txt");
const CODE: u32 = 0xE000_1445;
const TIB: u32 = 0x7FFD_E000;
const TOP: u32 = 0x0E00_0000;
const BOTTOM: u32 = TOP - 0x10_0000;
const DISPATCHER: u32 = 0x7000_0000;
const VEH: u64 = 0x0041_5000;
const VCH: u64 = 0x0041_6000;
const UEF: u64 = 0x0041_7000;
/// The frames' registration records (h1 outermost) and handlers.
const FRAMES: [u32; 4] = [0, TOP - 0x100, TOP - 0x200, TOP - 0x300];
const HANDLERS: [u32; 6] = [0, 0x0040_1810, 0x0040_1820, 0x0040_1830, 0x0040_1840, 0x0040_1850];
/// The thread's stack pointer at the call (its return address there).
const ESP: u32 = TOP - 0x1000;
/// The probe's naked function making the call: RtlRaiseException's
/// return address is CALLER+0x11, RtlUnwind's CALLER+0x1C.
const CALLER: u32 = 0x0040_2000;
/// Where RaiseException is called from, and from a handler.
const RAISE_SITE: u32 = 0x0040_2400;
const NESTED_SITE: u32 = 0x0040_2500;
/// Where a context NtContinue or NtRaiseException is given goes on.
const LANDING: u32 = 0x0040_2800;
const RECORD: u32 = ESP + 0x200;
const OTHER: u32 = ESP + 0x300;
const CONTEXT: u32 = ESP + 0x400;
/// A real code address given as a record's ExceptionAddress (`r`).
const REAL: u32 = 0x0040_3000;
/// The system DLLs' images, where the probe's module names come from.
const NTDLL: u32 = crate::kernel::memory::NTDLL_HANDLE;
const KERNELBASE: u32 = crate::kernel::memory::KERNELBASE_HANDLE32;
const SYSTEM_IMAGE: u32 = crate::kernel::memory::SYSTEM_IMAGE32_SIZE;

#[derive(Default)]
struct Thread {
    bytes: std::collections::BTreeMap<u32, u8>,
    regs: Registers,
    eflags: u64,
    resume: Option<Resume>,
    handlers: eh::Vectored,
    name: String,
    lines: Vec<String>,
    veh_cont: bool,
    answer_exc: [i32; 6],
    answer_unw: [i32; 6],
    answer_code: u32,
    nest_in: usize,
    nested_raised: bool,
    given_rec: u32,
    given_addr: u32,
    given_chain: u32,
    first_seen: u32,
    expect_eip: u32,
    expect_esp: u32,
    esp_before: u32,
    /// Round 5's cases (`show5`, `frame5`, `veh5`).
    round5: bool,
    /// The code round 5's vectored handler continues.
    veh_code: u32,
    /// The EBP of the probe's naked function raising.
    r5_ebp: u32,
    first_esp5: u32,
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        // (Nothing is mapped under 64 KiB.)
        if va < 0x1_0000 {
            return None;
        }
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        if va < 0x1_0000 {
            return None;
        }
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn current_tib(&self) -> u32 {
        TIB
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(self.regs)
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(FullRegisters { eflags: self.eflags, ..Default::default() })
    }
    fn exception_dispatcher(&self) -> Option<u32> {
        Some(DISPATCHER)
    }
    fn resume_pending(&self) -> bool {
        self.resume.is_some()
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resume = Some(resume);
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let (who, record, context) = match func {
            VEH | VCH | UEF => {
                let pointers = args[0] as u32;
                let who = match func {
                    VEH => "veh".to_string(),
                    VCH => "vch".to_string(),
                    _ => "uef".to_string(),
                };
                (who, self.read_u32(pointers).unwrap(), self.read_u32(pointers + 4).unwrap())
            }
            _ => {
                // (Record 2's handler may be a stub in the heap.)
                let id = if func == u64::from(HEAP_HANDLER) { Some(2) } else { HANDLERS.iter().position(|&h| u64::from(h) == func) };
                let id = id.unwrap_or_else(|| panic!("{func:#x}"));
                (format!("h{id}"), args[0] as u32, args[2] as u32)
            }
        };
        self.show(&who, record, context);
        let flags = self.read_u32(record + 4).unwrap();
        let answer = match func {
            VEH if self.round5 => if self.read_u32(record).unwrap() == self.veh_code { -1 } else { 0 },
            VEH => if self.veh_cont { -1 } else { 0 },
            VCH => 0,
            UEF => 1,
            _ => {
                let id = who[1..].parse::<usize>().unwrap();
                self.frame_answer(id, record, flags)
            }
        };
        Some(answer as u32 as u64)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(func.into(), &wide).map(|v| v as u32)
    }
}

/// A value as the kept lines show it: an address of the process's as
/// `ptr`.
fn value(v: u32) -> String {
    if (0x1_0000..0x7000_0000).contains(&v) {
        "ptr".to_string()
    } else {
        format!("0x{v:X}")
    }
}

impl Thread {
    fn new(name: &str) -> Self {
        let mut t = Thread {
            name: name.to_string(),
            handlers: eh::Vectored { exception: vec![VEH], continue_: vec![VCH], filter: UEF, ..Default::default() },
            answer_exc: [-1; 6],
            answer_unw: [-1; 6],
            eflags: 0x202,
            ..Default::default()
        };
        t.regs.esp = ESP;
        for (at, value) in [(TIB, u32::MAX), (TIB + 4, TOP), (TIB + 8, BOTTOM)] {
            t.write_u32(at, value).unwrap();
        }
        t
    }

    /// The probe's frames 1 to `n` on the chain, `n` its head.
    fn frames(&mut self, n: usize) {
        let mut next = u32::MAX;
        for id in 1..=n {
            self.write_u32(FRAMES[id], next).unwrap();
            self.write_u32(FRAMES[id] + 4, HANDLERS[id]).unwrap();
            next = FRAMES[id];
        }
        self.write_u32(TIB, next).unwrap();
    }

    fn head(&mut self) -> String {
        let head = self.read_u32(TIB).unwrap();
        match FRAMES.iter().position(|&f| f == head && f != 0) {
            Some(id) => format!("h{id}"),
            None if head == u32::MAX => "end".to_string(),
            None => "other".to_string(),
        }
    }

    fn place(&self, a: u32) -> String {
        if a == 0 {
            "0".to_string()
        } else if self.given_addr != 0 && a == self.given_addr {
            "given".to_string()
        } else if (CALLER..CALLER + 0x40).contains(&a) {
            format!("caller+0x{:X}", a - CALLER)
        } else if (NTDLL..NTDLL + SYSTEM_IMAGE).contains(&a) {
            "ntdll.dll".to_string()
        } else if (KERNELBASE..KERNELBASE + SYSTEM_IMAGE).contains(&a) {
            "KERNELBASE.dll".to_string()
        } else {
            format!("0x{a:X}")
        }
    }

    /// The probe's `show5` (round 5).
    fn show5(&mut self, who: &str, r: u32, c: u32) {
        let rd = |t: &mut Thread, va: u32| t.read_u32(va).unwrap();
        let (code, flags, address) = (rd(self, r), rd(self, r + 4), rd(self, r + 12));
        let (eip, esp, ebp) = (rd(self, c + eh::CTX_EIP), rd(self, c + eh::CTX_ESP), rd(self, c + eh::CTX_EBP));
        let relative = |v: u32, to: u32| v as i64 - to as i64;
        let mut line = format!("{} {who}: code 0x{code:08X} flags 0x{flags:X} addr {} eip {}", self.name, self.place(address), self.place(eip));
        line += &format!(" same {} esp {:+} ebp {:+}", u8::from(address == eip), relative(esp, self.esp_before), relative(ebp, self.esp_before));
        if self.first_esp5 != 0 {
            line += &format!(" esp-first {:+}", relative(esp, self.first_esp5));
        }
        let at = rd(self, ebp);
        if at == self.r5_ebp {
            line += " [ebp] callers";
        } else {
            line += &format!(" [ebp] {}", self.place(at));
        }
        let back = rd(self, ebp + 4);
        line += &format!(" [ebp+4] {}", self.place(back));
        self.lines.push(line);
        if code == CODE && self.first_esp5 == 0 {
            self.first_esp5 = esp;
        }
    }

    /// The probe's `show`.
    fn show(&mut self, who: &str, r: u32, c: u32) {
        if self.round5 {
            return self.show5(who, r, c);
        }
        let rd = |t: &mut Thread, va: u32| t.read_u32(va).unwrap();
        let (code, flags, chain, address, n) = (rd(self, r), rd(self, r + 4), rd(self, r + 8), rd(self, r + 12), rd(self, r + 16));
        let mut line = format!("{} {who}: code 0x{code:08X} flags 0x{flags:X} n {n}", self.name);
        for i in 0..n.min(3) {
            line += &format!(" p{i} 0x{:X}", rd(self, r + 20 + 4 * i));
        }
        line += &format!(" addr {}", self.place(address));
        line += &match chain {
            0 => " chain 0".to_string(),
            c if c == self.given_chain => " chain given".to_string(),
            c if c == self.first_seen => " chain first".to_string(),
            c => format!(" chain {}", value(c)),
        };
        if chain > 0x1_0000 {
            if let Some(bytes) = self.read_bytes(chain, 8) {
                let word = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
                line += &format!(" 0x{:08X}/0x{:X}", word(0), word(4));
            }
        }
        line += if r == self.given_rec { " rec same" } else { " rec other" };
        let (eip, esp) = (rd(self, c + eh::CTX_EIP), rd(self, c + eh::CTX_ESP));
        if self.expect_eip != 0 && eip == self.expect_eip {
            line += " eip ok";
        } else {
            line += &format!(" eip {}", self.place(eip));
        }
        let expected = if self.expect_esp != 0 { self.expect_esp } else { self.esp_before };
        if expected != 0 {
            line += &match esp.cmp(&expected) {
                core::cmp::Ordering::Equal => " esp ok".to_string(),
                core::cmp::Ordering::Less => " esp below".to_string(),
                core::cmp::Ordering::Greater => format!(" esp +{}", esp - expected),
            };
        }
        self.lines.push(line);
        if self.first_seen == 0 {
            self.first_seen = r;
        }
    }

    /// The probe's `frame_handler`'s answer; frame 2 raising in its
    /// first call when it is to nest.
    fn frame_answer(&mut self, id: usize, record: u32, flags: u32) -> i32 {
        if flags & 6 != 0 {
            let a = self.answer_unw[id];
            return if a < 0 { 1 } else { a };
        }
        if self.nest_in == id && !self.nested_raised {
            self.nested_raised = true;
            self.lines.push(format!("{} h{id} raises", self.name));
            self.raise_nested();
            self.lines.push(format!("{} h{id} nested returned", self.name));
            return 1;
        }
        let code = self.read_u32(record).unwrap();
        let a = if self.answer_code != 0 && code != self.answer_code { -1 } else { self.answer_exc[id] };
        if a >= 0 {
            a
        } else if flags & 1 != 0 || self.round5 {
            1
        } else {
            0
        }
    }

    /// RaiseException(CODE + 1) in a handler: a dispatch of its own,
    /// nested in the one running the handler, until it goes on after the
    /// call.
    fn raise_nested(&mut self) {
        let saved = self.regs.esp;
        self.regs.esp = saved - 0x400;
        self.write_u32(self.regs.esp, NESTED_SITE).unwrap();
        let mut outcome = eh::raise_from_kernelbase(self, CODE + 1, 0, &[], KERNELBASE);
        let ended = self.run(&mut outcome);
        assert!(matches!(ended, Ended::At(r) if r.eip == NESTED_SITE && r.esp == saved - 0x400 + 20), "{ended:?}");
        self.regs.esp = saved;
    }

    /// The thread in the dispatcher (each entry with the record and
    /// context on its stack) until it goes on elsewhere or the process
    /// ends.
    fn run(&mut self, outcome: &mut ApiOutcome) -> Ended {
        for _ in 0..1000 {
            if let Some(code) = outcome.exit_code {
                return Ended::Exit(code);
            }
            let Some(mut resume) = self.resume.take() else { return Ended::Returned(outcome.value) };
            // The system DLLs' code a context of theirs goes on at
            // (`kernel::memory::RAISE_RETURN32`): KERNELBASE's `leave; ret
            // 0x10`, NTDLL's `ret`.
            let code = crate::kernel::memory::RAISE_RETURN32;
            if resume.eip == KERNELBASE + code {
                let ebp = resume.ebp;
                resume.ebp = self.read_u32(ebp).unwrap();
                resume.eip = self.read_u32(ebp + 4).unwrap();
                resume.esp = ebp + 8 + 16;
            } else if resume.eip == NTDLL + code {
                resume.eip = self.read_u32(resume.esp).unwrap();
                resume.esp += 4;
            }
            if resume.eip != DISPATCHER {
                return Ended::At(resume);
            }
            self.regs.esp = resume.esp;
            let (record, context) = (self.read_u32(resume.esp + 4).unwrap(), self.read_u32(resume.esp + 8).unwrap());
            let handlers = self.handlers.clone();
            *outcome = eh::dispatcher_with(self, record, context, &handlers);
        }
        panic!("the dispatch goes on and on");
    }

    fn exit_line(&mut self, code: u32) {
        self.lines.push(format!("{} exit: 0x{code:X}", self.name));
    }

    fn end_lines(&mut self) {
        let name = self.name.clone();
        self.lines.push(format!("{name} end"));
        self.lines.push(format!("{name} exit: 0x0"));
    }
}

#[derive(Debug)]
enum Ended {
    Exit(u32),
    Returned(u32),
    At(Resume),
}

/// Windows' lines of a case.
fn windows(name: &str) -> Vec<String> {
    let prefix = format!("{name} ");
    WINDOWS.lines().filter(|l| l.starts_with(&prefix)).map(str::to_string).collect()
}

/// Ours against Windows', line for line (an NTDLL-raised exception's
/// context too, #1564).
fn compare(ours: &[String], theirs: &[String]) {
    assert_eq!(ours, theirs);
}

fn record_bytes(flags: u32, address: u32, chain: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; eh::RECORD_SIZE as usize];
    for (at, v) in [(0usize, CODE), (4, flags), (8, chain), (12, address), (16, 2), (20, 0x11), (24, 0x22)] {
        bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    bytes
}

// ── RtlRaiseException ──────────────────────────────────────────────────

/// The probe's `rtl_F_A_C[_s]`.
fn run_rtl(name: &str) -> Vec<String> {
    let ctx = ApiContext::default();
    let mut t = Thread::new(name);
    let parts: Vec<&str> = name.split('_').collect();
    let flags = u32::from_str_radix(parts[1], 16).unwrap();
    t.given_addr = match parts[2] {
        "g" => 0x5678,
        "r" => REAL,
        _ => 0,
    };
    let mut other = vec![0u8; eh::RECORD_SIZE as usize];
    other[..4].copy_from_slice(&0xE000_0001u32.to_le_bytes());
    if parts[3] == "c" {
        other[8..12].copy_from_slice(&0x9ABCu32.to_le_bytes());
    }
    t.write_bytes(OTHER, &other).unwrap();
    t.given_chain = match parts[3] {
        "g" => 0x9ABC,
        "r" | "c" => OTHER,
        _ => 0,
    };
    t.given_rec = RECORD;
    t.write_bytes(RECORD, &record_bytes(flags, t.given_addr, t.given_chain)).unwrap();
    t.frames(1);
    t.write_u32(ESP, CALLER + 0x11).unwrap();
    t.regs.eax = RECORD;
    t.esp_before = ESP + 8;
    let mut outcome = super::dispatch(&ctx, &mut t, "RtlRaiseException", &[RECORD]).unwrap();
    let eax = match t.run(&mut outcome) {
        Ended::Exit(code) => {
            t.exit_line(code);
            return t.lines;
        }
        Ended::Returned(value) => value,
        Ended::At(resume) => {
            assert_eq!((resume.eip, resume.esp), (CALLER + 0x11, ESP + 8), "it goes on after the call");
            resume.regs.unwrap()[0]
        }
    };
    let (f, a, c) = (t.read_u32(RECORD + 4).unwrap(), t.read_u32(RECORD + 12).unwrap(), t.read_u32(RECORD + 8).unwrap());
    let eax = if eax == eh::STATUS_ACCESS_VIOLATION { "0xC0000005".to_string() } else { value(eax) };
    let line = format!("{name} returned flags 0x{f:X} addr at {} chain {} eax {eax}", t.place(a), value(c));
    t.lines.push(line);
    t.end_lines();
    t.lines
}

const RTL_CASES: [&str; 27] = [
    "rtl_0_0_0", "rtl_1_0_0", "rtl_0_g_0", "rtl_1_g_0", "rtl_0_r_0", "rtl_1_r_0", "rtl_0_0_g", "rtl_1_0_g", "rtl_0_g_g",
    "rtl_1_g_g", "rtl_0_r_g", "rtl_1_r_g", "rtl_0_0_r", "rtl_1_0_r", "rtl_0_g_r", "rtl_1_g_r", "rtl_0_r_r", "rtl_1_r_r",
    "rtl_ff_g_g", "rtl_ff_0_0", "rtl_2_0_0", "rtl_10_0_0", "rtl_80_0_0", "rtl_1_g_g_s", "rtl_0_0_0_s", "rtl_0_0_c", "rtl_1_0_c",
];

#[test]
fn a_32_bit_rtl_raise_exception_dispatches_a_copy_at_its_return_address_or_returns_at_once_for_a_chain_it_cannot_read() {
    for name in RTL_CASES {
        let theirs = windows(name);
        assert!(!theirs.is_empty(), "{name}");
        compare(&run_rtl(name), &theirs);
    }
}

#[test]
fn the_returned_at_once_of_wait1382_was_its_unreadable_exception_record() {
    // `wait1382.c` round 3's 32-bit rtl1/rtlff: flags 1 or 0xFF, address
    // 0x5678, ExceptionRecord 0x9ABC: no handler, the call returns.
    let lines = run_rtl("rtl_1_g_g");
    assert_eq!(lines[0], "rtl_1_g_g returned flags 0x1 addr at caller+0x11 chain 0x9ABC eax 0xC0000005");
    assert!(lines.iter().all(|l| !l.contains(": code")));
}

// ── NtRaiseException ───────────────────────────────────────────────────

fn run_ntraise(name: &str, first: u32) -> Vec<String> {
    let ctx = ApiContext::default();
    let mut t = Thread::new(name);
    t.given_addr = 0x5678;
    t.given_rec = RECORD;
    let flags = if name.ends_with("nc") { 1 } else { 0 };
    t.write_bytes(RECORD, &record_bytes(flags, 0x5678, 0)).unwrap();
    t.frames(1);
    t.veh_cont = name == "ntraise1v";
    // The probe's ntraise1, 1v and 1nc give a context whose Esp is above
    // h1's frame: the copies put under it overwrite h1's record (here
    // with the dispatcher's return address and the record's address, a
    // handler on the stack).
    let over = matches!(name, "ntraise1" | "ntraise1v" | "ntraise1nc");
    let below = if over { FRAMES[1] + 0x40 + 12 + eh::RECORD_SIZE + eh::CONTEXT_SIZE } else { ESP - 0x400 };
    let mut context = vec![0u8; eh::CONTEXT_SIZE as usize];
    for (at, v) in [(0u32, 0x0001_0007u32), (eh::CTX_EAX, 0xA3), (eh::CTX_EIP, LANDING), (eh::CTX_ESP, below)] {
        context[at as usize..at as usize + 4].copy_from_slice(&v.to_le_bytes());
    }
    t.write_bytes(CONTEXT, &context).unwrap();
    t.expect_eip = LANDING;
    t.expect_esp = below;
    t.write_u32(ESP, CALLER).unwrap();
    let mut outcome = super::dispatch(&ctx, &mut t, "NtRaiseException", &[RECORD, CONTEXT, first]).unwrap();
    match t.run(&mut outcome) {
        Ended::Exit(code) => t.exit_line(code),
        Ended::Returned(value) => panic!("returned {value:#x}"),
        Ended::At(resume) => {
            assert_eq!(resume.esp, below);
            // (ntraise1v's context goes on where the probe says nothing.)
            if !over {
                let line = format!("{name} landed eax 0x{:X} esp ok", resume.regs.unwrap()[0]);
                t.lines.push(line);
            }
            t.end_lines();
        }
    }
    t.lines
}

#[test]
fn a_dispatch_meeting_a_registration_record_it_cannot_take_sets_exception_stack_invalid_and_no_filter_is_called() {
    // h1's record overwritten by NtRaiseException's copies: flags 8, the
    // continue handler sees it, no filter, the process ends with the code
    // (#1563); a vectored handler's continue goes on as usual.
    for name in ["ntraise1", "ntraise1v", "ntraise1nc"] {
        compare(&run_ntraise(name, 1), &windows(name));
    }
}

#[test]
fn nt_raise_exception_first_chance_dispatches_copies_of_the_record_and_context_and_goes_on_at_the_context() {
    compare(&run_ntraise("ntraise1f", 1), &windows("ntraise1f"));
}

#[test]
fn nt_raise_exception_without_first_chance_calls_no_handler_and_ends_the_process() {
    for name in ["ntraise0", "ntraise0v"] {
        compare(&run_ntraise(name, 0), &windows(name));
    }
}

// ── RtlCaptureContext, NtContinue ──────────────────────────────────────

#[test]
fn a_32_bit_rtl_capture_context_describes_the_caller_returned_through_ebp() {
    let ctx = ApiContext::default();
    let mut t = Thread::new("capture");
    // The probe: a frame (saved EBP 0x0BADF00D, return address
    // 0x12345678) at EBP, the context's address pushed and called.
    let ebp = ESP - 0x100;
    t.write_u32(ebp, 0x0BAD_F00D).unwrap();
    t.write_u32(ebp + 4, 0x1234_5678).unwrap();
    t.regs = Registers { eax: 0xA1, ebx: 0xB1, ecx: 0xC1, edx: 0xD1, esi: 0x51, edi: 0xD7, ebp, esp: ebp - 8 };
    t.eflags = 0x216;
    t.write_bytes(CONTEXT, &[0xCC; 0xCC]).unwrap();
    t.write_u32(CONTEXT, 0).unwrap();
    let outcome = super::dispatch(&ctx, &mut t, "RtlCaptureContext", &[CONTEXT]).unwrap();
    assert!(t.resume.is_none() && outcome.exit_code.is_none());
    let r = |t: &mut Thread, at: u32| t.read_u32(CONTEXT + at).unwrap();
    let after = ebp; // the stack pointer once the call returned
    let (eip, cebp, esp) = (r(&mut t, eh::CTX_EIP), r(&mut t, eh::CTX_EBP), r(&mut t, eh::CTX_ESP));
    let lines = vec![
        format!(
            "capture flags 0x{:X} eax 0x{:X} ebx 0x{:X} ecx 0x{:X} edx 0x{:X} esi 0x{:X} edi 0x{:X} ebp 0x{cebp:X}",
            r(&mut t, 0), r(&mut t, eh::CTX_EAX), r(&mut t, eh::CTX_EBX), r(&mut t, eh::CTX_ECX), r(&mut t, eh::CTX_EDX),
            r(&mut t, eh::CTX_ESI), r(&mut t, eh::CTX_EDI)
        ),
        format!(
            "capture eip {} ebp {} esp ebp{:+} after{:+} eflags 0x{:X} cs 0x{:X} ss 0x{:X} ds 0x{:X} es 0x{:X} fs 0x{:X} gs 0x{:X} dr7 0x{:X}",
            if eip == 0x1234_5678 { "[ebp+4]" } else { "other" },
            if cebp == 0x0BAD_F00D { "[ebp]" } else if cebp == ebp { "ebp" } else { "other" },
            esp as i64 - ebp as i64, esp as i64 - after as i64, r(&mut t, eh::CTX_EFLAGS), r(&mut t, 0xBC), r(&mut t, 0xC8),
            r(&mut t, 0x98), r(&mut t, 0x94), r(&mut t, 0x90), r(&mut t, 0x8C), r(&mut t, 0x18)
        ),
        format!("capture after the call: eax {} ecx 0x{:X} edx 0x{:X}", value(outcome.value), t.regs.ecx, t.regs.edx),
        "capture end".to_string(),
        "capture exit: 0x0".to_string(),
    ];
    assert_eq!(lines, windows("capture"));
}

#[test]
fn a_32_bit_rtl_capture_context_with_an_ebp_it_cannot_read_is_an_access_violation() {
    // (The probe's first round, EBP 0xE1: an access violation reading
    // 0xE5.)
    let ctx = ApiContext::default();
    let mut t = Thread::new("capture");
    t.regs.ebp = 0xE1;
    t.write_u32(ESP, CALLER).unwrap();
    let mut outcome = super::dispatch(&ctx, &mut t, "RtlCaptureContext", &[CONTEXT]).unwrap();
    let resume = t.resume.clone().expect("raised");
    assert_eq!(resume.eip, DISPATCHER);
    let record = t.read_u32(resume.esp + 4).unwrap();
    assert_eq!(t.read_bytes(record, 28).unwrap()[..4], eh::STATUS_ACCESS_VIOLATION.to_le_bytes());
    assert_eq!((t.read_u32(record + 16), t.read_u32(record + 20), t.read_u32(record + 24)), (Some(2), Some(0), Some(0xE5)));
    assert!(matches!(t.run(&mut outcome), Ended::Exit(eh::STATUS_ACCESS_VIOLATION)));
}

fn run_ntcontinue(flags: u32) -> Resume {
    let ctx = ApiContext::default();
    let mut t = Thread::new("ntcontinue");
    let mut context = vec![0u8; eh::CONTEXT_SIZE as usize];
    for (at, v) in [
        (0u32, flags),
        (eh::CTX_EAX, 0xA2),
        (eh::CTX_EBX, 0xB2),
        (eh::CTX_ECX, 0xC2),
        (eh::CTX_EDX, 0xD2),
        (eh::CTX_ESI, 0x52),
        (eh::CTX_EDI, 0xD8),
        (eh::CTX_EBP, 0xE2),
        (eh::CTX_EIP, LANDING),
        (eh::CTX_ESP, ESP - 0x200),
        // IF, CF, ZF, DF
        (eh::CTX_EFLAGS, 0x202 | 0x1 | 0x40 | 0x400),
    ] {
        context[at as usize..at as usize + 4].copy_from_slice(&v.to_le_bytes());
    }
    t.write_bytes(CONTEXT, &context).unwrap();
    let outcome = super::dispatch(&ctx, &mut t, "NtContinue", &[CONTEXT, 0]).unwrap();
    assert!(outcome.exit_code.is_none());
    let resume = t.resume.take().expect("it goes on at the context");
    assert_eq!((resume.eip, resume.esp, resume.ebp), (LANDING, ESP - 0x200, 0xE2));
    resume
}

/// The thread's flags once a runner applied `resume` (the probe prints
/// them `& 0xCD5`).
fn landed_flags(t_eflags: u32, resume: &Resume) -> u32 {
    let eflags = resume.eflags.expect("CONTEXT_CONTROL: the flags too");
    crate::kernel::memory::merge_eflags(t_eflags, eflags, crate::kernel::memory::USER_EFLAGS_32) & 0xCD5
}

#[test]
fn nt_continue_goes_on_at_the_context_with_its_integer_registers_when_it_names_them() {
    for (name, flags) in [("ntcontinue", 0x0001_0007), ("ntcontinue_int", 0x0001_0003)] {
        let resume = run_ntcontinue(flags);
        let regs = resume.regs.expect("CONTEXT_INTEGER");
        let ours = format!(
            "{name} landed eax 0x{:X} ebx 0x{:X} ecx 0x{:X} edx 0x{:X} esi 0x{:X} edi 0x{:X} ebp 0xE2 esp ok eflags 0x{:X}",
            regs[0], regs[1], regs[2], regs[3], regs[4], regs[5], landed_flags(0x202, &resume)
        );
        assert_eq!(ours, windows(name)[0]);
    }
    // CONTEXT_CONTROL alone: the instruction, stack and frame pointers and
    // the flags (Windows' other registers are left as they happen to be).
    let resume = run_ntcontinue(0x0001_0001);
    assert!(resume.regs.is_none());
    let theirs = &windows("ntcontinue_ctl")[0];
    assert!(theirs.ends_with(&format!(" ebp 0xE2 esp ok eflags 0x{:X}", landed_flags(0x246, &resume))), "{theirs}");
}

#[test]
fn a_handler_continuing_with_the_flags_it_was_given_leaves_the_thread_s_flags() {
    // RaiseException continued by the vectored handler: the context's
    // EFlags are the thread's at the call, so it goes on with them (the
    // C++ exceptions' and every SEH continue's path, #1562).
    let mut t = Thread::new("rtl_0_0_0");
    t.eflags = 0x0000_0A97;
    t.veh_cont = true;
    t.write_u32(ESP, RAISE_SITE).unwrap();
    let mut outcome = eh::raise_from_kernelbase(&mut t, CODE, 0, &[], KERNELBASE);
    let Ended::At(resume) = t.run(&mut outcome) else { panic!("it goes on") };
    assert_eq!(resume.eip, RAISE_SITE);
    let eflags = resume.eflags.expect("CONTEXT_FULL");
    assert_eq!(crate::kernel::memory::merge_eflags(0x0000_0A97, eflags, crate::kernel::memory::USER_EFLAGS_32), 0x0000_0A97);
}

// ── RtlUnwind ──────────────────────────────────────────────────────────

fn run_unwind(name: &str) -> Vec<String> {
    let ctx = ApiContext::default();
    let mut t = Thread::new(name);
    t.frames(3);
    let mut target = FRAMES[1];
    let mut record = 0;
    match name {
        "unwind_h2" => target = FRAMES[2],
        "unwind_null" => target = 0,
        "unwind_bad" => target = (FRAMES[3] - 0x40) & !3,
        "unwind_ret0" => t.answer_unw[3] = 0,
        "unwind_ret5" => t.answer_unw[3] = 5,
        "unwind_rec" => {
            t.given_addr = 0x5678;
            t.given_rec = RECORD;
            t.write_bytes(RECORD, &record_bytes(0, 0x5678, 0)).unwrap();
            record = RECORD;
        }
        _ => {}
    }
    t.write_u32(ESP, CALLER + 0x1C).unwrap();
    t.esp_before = ESP + 20;
    let mut outcome = super::dispatch(&ctx, &mut t, "RtlUnwind", &[target, LANDING, record, 0x77]).unwrap();
    match t.run(&mut outcome) {
        Ended::Exit(code) => t.exit_line(code),
        Ended::At(resume) => panic!("went on at {:#x}", resume.eip),
        Ended::Returned(value) => {
            let mut line = format!("{name} returned 0x{value:X} head {}", t.head());
            if record != 0 {
                line += &format!(" rec flags 0x{:X}", t.read_u32(record + 4).unwrap());
            }
            t.lines.push(line);
            // (The probe's innermost function and its child each say
            // "end".)
            t.lines.push(format!("{name} end"));
            t.end_lines();
        }
    }
    t.lines
}

#[test]
fn a_32_bit_rtl_unwind_calls_the_handlers_above_the_target_and_returns_the_value() {
    for name in ["unwind_h1", "unwind_h2", "unwind_rec"] {
        compare(&run_unwind(name), &windows(name));
    }
}

#[test]
fn an_exit_unwind_runs_to_the_end_of_the_chain_and_ends_the_process_with_status_unwind() {
    compare(&run_unwind("unwind_null"), &windows("unwind_null"));
}

#[test]
fn an_unwind_to_a_frame_below_the_chain_raises_status_invalid_unwind_target() {
    compare(&run_unwind("unwind_bad"), &windows("unwind_bad"));
}

#[test]
fn a_handler_answering_wrongly_in_an_unwind_gets_status_invalid_disposition_raised() {
    for name in ["unwind_ret0", "unwind_ret5"] {
        let (ours, theirs) = (run_unwind(name), windows(name));
        // The process goes on unwinding from the thread's start frame
        // after the filter, the handler answers wrongly again and again,
        // until the stack is used up (0xC0000005; the kept lines have the
        // first round of it, #1561).
        compare(&ours[..theirs.len() - 1], &theirs[..theirs.len() - 1]);
        assert_eq!(ours.last().unwrap(), &format!("{name} exit: 0xC0000005"));
        assert_eq!(theirs.last().unwrap(), &format!("{name} exit: 0xC0000005"));
        let rounds = ours.iter().filter(|l| l.contains(" uef: ")).count();
        assert!(rounds > 100, "a round each {} bytes down the stack: {rounds}", eh::NONCONTINUABLE_ROUND_32);
    }
}

// ── A handler raising, a handler's answers ─────────────────────────────

fn run_disp(name: &str) -> Vec<String> {
    let mut t = Thread::new(name);
    t.frames(2);
    let mut flags = 0;
    match name {
        "nested" => {
            t.nest_in = 2;
            t.answer_exc[2] = 1;
            t.answer_exc[1] = 0;
        }
        _ => {
            t.answer_code = CODE;
            t.answer_exc[1] = 1;
            t.answer_exc[2] = match name {
                "disp2" => 2,
                "disp3" => 3,
                "disp5" => 5,
                _ => 0,
            };
            if name == "contnc" {
                flags = 1;
            }
        }
    }
    t.write_u32(ESP, RAISE_SITE).unwrap();
    // KERNEL32's RaiseException(code, flags, 0, NULL).
    let ctx = ApiContext::default();
    let mut outcome = crate::win32::kernel32::dispatch(&ctx, &mut t, "RaiseException", &[CODE, flags, 0, 0]).unwrap();
    match t.run(&mut outcome) {
        Ended::Exit(code) => t.exit_line(code),
        Ended::Returned(value) => panic!("returned {value:#x}"),
        Ended::At(resume) => {
            assert_eq!((resume.eip, resume.esp), (RAISE_SITE, ESP + 20), "after the call, its arguments popped");
            t.lines.push(format!("{name} returned"));
            t.end_lines();
        }
    }
    t.lines
}

#[test]
fn an_exception_raised_in_a_handler_is_nested_for_that_frame_and_not_past_it() {
    compare(&run_disp("nested"), &windows("nested"));
}

#[test]
fn a_frame_handler_answering_exception_nested_exception_on_its_own_nests_the_record_past_every_frame() {
    compare(&run_disp("disp2"), &windows("disp2"));
}

#[test]
fn a_frame_handler_answering_collided_unwind_or_nonsense_gets_status_invalid_disposition_raised() {
    for name in ["disp3", "disp5"] {
        compare(&run_disp(name), &windows(name));
    }
}

#[test]
fn a_raw_frame_handler_continuing_a_noncontinuable_exception_gets_status_noncontinuable_exception_raised() {
    compare(&run_disp("contnc"), &windows("contnc"));
}

#[test]
fn the_calls_are_a_32_bit_processs_only() {
    // (A 64-bit process's RtlRaiseException, RtlCaptureContext and
    // RtlUnwind are `seh64`'s.)
    struct Wide;
    impl GuestMemory for Wide {
        fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> {
            Some(vec![0; len])
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            Some(())
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            Some(())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
    }
    let ctx = ApiContext::default();
    for name in ["RtlRaiseException", "NtRaiseException", "NtContinue", "RtlCaptureContext", "RtlUnwind"] {
        assert!(super::arg_count(name).is_some());
        assert!(super::dispatch(&ctx, &mut Wide, name, &[0; 4]).is_none(), "{name}");
    }
}

// ── Round 5: where raised exceptions are, records the dispatch cannot take ──

/// Windows' round 5 lines (`testdata/rtl1445-round5-x86-windows.txt`:
/// Server 2025, SEHOP off, the same on 2022 but for the stack's numbers;
/// #1564, #1563).
const WINDOWS5: &str = include_str!("testdata/rtl1445-round5-x86-windows.txt");

/// A round 5 line with what depends on where the stacks are taken out:
/// RaiseException's Esp (88 or 92 under its frame, by the alignment) as
/// `kb`; an NTDLL context's Esp and the stack address its frame holds as
/// `below` and `stack`, its Ebp as above its Esp; an unwind's record's
/// context (the STATUS_UNWIND lines) without its frame, which OTW does
/// not make NTDLL's.
fn normalize5(line: &str) -> String {
    let words: Vec<&str> = line.split(' ').collect();
    let number = |key: &str| words.iter().position(|w| *w == key).and_then(|i| words.get(i + 1)).and_then(|v| v.parse::<i64>().ok());
    let unwind = line.contains("code 0xC0000027");
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let (key, value) = (words[i], words.get(i + 1).copied().unwrap_or(""));
        match key {
            "esp" if value == "-112" || value == "-116" => out.push("esp kb".to_string()),
            "esp" | "esp-first" if value.starts_with('-') && line.contains("addr ntdll.dll") => out.push(format!("{key} below")),
            "ebp" if unwind => {
                // The frame left out: ebp, [ebp] and [ebp+4].
                break;
            }
            "ebp" if line.contains("addr ntdll.dll") => {
                out.push(format!("ebp esp{:+}", number("ebp").unwrap_or(0) - number("esp").unwrap_or(0)));
            }
            "[ebp]" if value.starts_with("0x") => out.push("[ebp] stack".to_string()),
            _ => {
                out.push(key.to_string());
                i += 1;
                continue;
            }
        }
        i += 2;
    }
    out.join(" ")
}

/// The probe's round 5 cases, raising with KERNEL32's RaiseException
/// from the naked function (its return address caller+0x22, its EBP).
fn run5(name: &str) -> Vec<String> {
    let ctx = ApiContext::default();
    let mut t = Thread::new(name);
    t.round5 = true;
    let mut flags = 0;
    // Record 2 of the chain cases: h3 -> record 2 -> h1.
    let mut second = None;
    match name {
        "r5_kb" => {
            t.frames(1);
            t.veh_code = CODE;
        }
        "r5_disp5" | "r5_disp5v" | "r5_contnc" | "r5_contncv" => {
            t.frames(2);
            t.answer_code = CODE;
            t.answer_exc[1] = 1;
            t.answer_exc[2] = if name.starts_with("r5_disp5") { 5 } else { 0 };
            flags = u32::from(name.starts_with("r5_contnc"));
            t.veh_code = match name {
                "r5_disp5v" => eh::STATUS_INVALID_DISPOSITION,
                "r5_contncv" => eh::STATUS_NONCONTINUABLE_EXCEPTION,
                _ => 0,
            };
        }
        "r5_ok" => second = Some((FRAMES[2], HANDLERS[2])),
        "r5_heap" => {
            t.lines.push(format!("{name} record above the stack"));
            second = Some((TOP + 0x10_0000, HANDLERS[2]));
        }
        "r5_mis" => second = Some((FRAMES[2] + 1, HANDLERS[2])),
        "r5_hstack" => second = Some((FRAMES[2], ESP - 0x800)),
        // (Its DEP on: the probe is NX_COMPAT.)
        "r5_hheap" => {
            second = Some((FRAMES[2], HEAP_HANDLER));
            ctx.shared.borrow_mut().nt6.dep = Some(crate::win32::nt6::win10::Dep { enabled: true, atl_thunks_off: true, permanent: true });
            t.handlers.check = super::handler_check(&ctx);
        }
        _ => panic!("{name}"),
    }
    if let Some((record2, handler)) = second {
        t.answer_exc = [1; 6];
        for (frame, next, handler) in [(FRAMES[1], u32::MAX, HANDLERS[1]), (record2, FRAMES[1], handler), (FRAMES[3], record2, HANDLERS[3])] {
            t.write_u32(frame, next).unwrap();
            t.write_u32(frame + 4, handler).unwrap();
        }
        t.write_u32(TIB, FRAMES[3]).unwrap();
    }
    t.write_u32(ESP, CALLER + 0x22).unwrap();
    t.r5_ebp = ESP + 0x40;
    t.regs.ebp = t.r5_ebp;
    // (The stack pointer before the arguments were pushed.)
    t.esp_before = ESP + 20;
    let mut outcome = crate::win32::kernel32::dispatch(&ctx, &mut t, "RaiseException", &[CODE, flags, 0, 0]).unwrap();
    match t.run(&mut outcome) {
        Ended::Exit(code) => t.exit_line(code),
        Ended::Returned(value) => panic!("returned {value:#x}"),
        Ended::At(resume) => {
            assert_eq!(resume.eip, CALLER + 0x22);
            let line = format!(
                "{name} returned esp {:+} ebp {}",
                resume.esp as i64 - t.esp_before as i64,
                if resume.ebp == t.r5_ebp { "ok" } else { "other" }
            );
            t.lines.push(line);
            t.end_lines();
        }
    }
    t.lines
}

fn windows5(name: &str) -> Vec<String> {
    let prefix = format!("{name} ");
    WINDOWS5.lines().filter(|l| l.starts_with(&prefix)).map(str::to_string).collect()
}

fn compare5(name: &str) {
    let theirs: Vec<String> = windows5(name).iter().map(|l| normalize5(l)).collect();
    assert!(!theirs.is_empty(), "{name}");
    let ours: Vec<String> = run5(name).iter().map(|l| normalize5(l)).collect();
    assert_eq!(ours, theirs, "{name}");
}

#[test]
fn a_32_bit_raise_exception_is_at_kernelbases_address_in_a_frame_returning_to_the_call() {
    // r5_kb: address and Eip in KERNELBASE, Ebp 24 under the stack pointer
    // the call was made at holding the caller's EBP, [Ebp+4] the call's
    // return address; continued, the call returns with its stack and EBP.
    compare5("r5_kb");
}

#[test]
fn an_exception_ntdll_raises_has_ntdlls_address_and_context_and_continued_goes_on_with_the_dispatch() {
    // r5_disp5, r5_contnc: STATUS_INVALID_DISPOSITION and
    // STATUS_NONCONTINUABLE_EXCEPTION at NTDLL's address, NTDLL's context
    // (Eip there, Esp below, a frame 136 above returning into NTDLL);
    // r5_disp5v, r5_contncv: the vectored handler continuing it, the walk
    // goes on with h1 for the exception, then the filter (#1564).
    for name in ["r5_disp5", "r5_disp5v", "r5_contnc", "r5_contncv"] {
        compare5(name);
    }
}

#[test]
fn a_record_off_the_stack_misaligned_or_with_its_handler_on_the_stack_stops_the_walk() {
    // Without SEHOP (Windows' with it: notes, #1563): h3, then record 2
    // stops the walk with EXCEPTION_STACK_INVALID, no filter, no unwind.
    // r5_hheap: a handler outside every image with DEP on (the probe's
    // VirtualAlloc'd memory, here the heap: `vmem::program_data` tells
    // both from OTW's own code), the same when the walk reaches it (#1593).
    for name in ["r5_ok", "r5_heap", "r5_mis", "r5_hstack", "r5_hheap"] {
        compare5(name);
    }
}

// ── Round 6: the handlers a dispatch and RtlUnwind take (#1592, #1593) ──

/// Windows' round 6 lines (`testdata/rtl1445-round6-x86-windows.txt`):
/// each line `OS VARIANT CASE ...`, OS `s2025` (Server 2025) or `w11arm`
/// (Windows 11 on ARM64, the x86 build emulated), VARIANT the build:
/// `x86` (/SAFESEH:NO, NX_COMPAT), `nosehop` (the same without SEHOP),
/// `nonx` (not NX_COMPAT: DEP off by default under Windows 11's OptIn, on
/// under Server's OptOut), `safeseh` (a SafeSEH table without the probe's
/// handlers), `noseh` (IMAGE_DLLCHARACTERISTICS_NO_SEH).
const WINDOWS6: &str = include_str!("testdata/rtl1445-round6-x86-windows.txt");
/// More of them (`testdata/rtl1445-round7-x86-windows.txt`, run
/// 51360992826): the `x86` build with its load configuration's directory
/// entry zeroed, `nolc`, and so and marked NO_SEH too, `nolcnoseh`: the
/// header fields lld-link gives a 32-bit image without a C runtime
/// (DllCharacteristics 0x8540, no load configuration), as the guests
/// NULLCB32.EXE and DBGSTR32.EXE were linked (#1593).
const WINDOWS7: &str = include_str!("testdata/rtl1445-round7-x86-windows.txt");

/// The probe's image, where its handlers are.
const IMAGE6: u32 = 0x0040_0000;
/// A handler in the heap: a stub of the probe's outside every image.
const HEAP_HANDLER: u32 = crate::kernel::memory::HEAP_BASE + 0x2_0000;

/// What a round 6 line says, as (who, code, flags), "returned ..." or
/// "exit ...": what the dispatch called, in order, and how it ended.
fn brief6(line: &str) -> Option<String> {
    let words: Vec<&str> = line.split(' ').collect();
    let at = |key: &str| words.iter().position(|w| *w == key).and_then(|i| words.get(i + 1)).copied();
    if let (Some(code), Some(flags)) = (at("code"), at("flags")) {
        return Some(format!("{} {code}/{flags}", words.get(1)?.trim_end_matches(':')));
    }
    match *words.get(1)? {
        "exit:" | "returned" => Some(words[1..].join(" ")),
        _ => None,
    }
}

/// Windows' lines of `case` on `os` for `variant`, in brief.
fn windows6(os: &str, variant: &str, case: &str) -> Vec<String> {
    let prefix = format!("{os} {variant} {case} ");
    let lines: Vec<String> = WINDOWS6.lines().chain(WINDOWS7.lines()).filter_map(|l| l.strip_prefix(&prefix)).filter_map(|l| brief6(&format!("{case} {l}"))).collect();
    assert!(!lines.is_empty(), "{prefix}");
    lines
}

/// How the probe's image is built: its SafeSEH table (None: none),
/// IMAGE_DLLCHARACTERISTICS_NO_SEH and whether it has a load
/// configuration at all (its data directory entry; MSVC's C runtime gives
/// one, an image linked without a C runtime has none).
#[derive(Clone, Copy)]
struct Image6 {
    table: Option<&'static [u32]>,
    no_seh: bool,
    config: bool,
}

const PLAIN: Image6 = Image6 { table: None, no_seh: false, config: true };

/// The probe's image at IMAGE6 (a PE32's headers, a load configuration
/// with the SafeSEH table, if any) and its module.
fn image6(ctx: &ApiContext, t: &mut Thread, image: Image6) {
    let optional = IMAGE6 + 0x98;
    t.write_bytes(IMAGE6, b"MZ").unwrap();
    t.write_u32(IMAGE6 + 0x3C, 0x80).unwrap();
    t.write_bytes(IMAGE6 + 0x80, b"PE\0\0\x4C\x01").unwrap();
    t.write_bytes(optional, &0x10Bu16.to_le_bytes()).unwrap();
    let characteristics: u16 = 0x0100 | if image.no_seh { 0x0400 } else { 0 };
    t.write_bytes(optional + 70, &characteristics.to_le_bytes()).unwrap();
    t.write_u32(optional + 92, 16).unwrap();
    // The load configuration (Size 0x48 and up: its SafeSEH fields), or
    // its directory entry zeroed.
    if image.config {
        t.write_u32(optional + 96 + 10 * 8, 0x2000).unwrap();
        t.write_u32(optional + 96 + 10 * 8 + 4, 0x48).unwrap();
    }
    t.write_u32(IMAGE6 + 0x2000, 0x48).unwrap();
    if let Some(table) = image.table {
        t.write_u32(IMAGE6 + 0x2040, IMAGE6 + 0x2100).unwrap();
        t.write_u32(IMAGE6 + 0x2044, table.len() as u32).unwrap();
        for (i, &rva) in table.iter().enumerate() {
            t.write_u32(IMAGE6 + 0x2100 + 4 * i as u32, rva).unwrap();
        }
    }
    ctx.modules.borrow_mut().push(crate::win32::LoadedModule {
        name: "rtl1445.exe".into(),
        image_base: IMAGE6,
        size: 0x1_0000,
        ..Default::default()
    });
}

/// The probe's round 6 case `name` in a process whose DEP is `dep`, its
/// image built as `image`: frames h3 (head) and h1 (outermost), between
/// them record 2 (or two records, 2 and 4, ascending or descending), all
/// searching on; RaiseException from the naked function, or RtlUnwind to
/// h1 from h3 (`r6_uw_*`).
fn run6(name: &str, dep: bool, image: Image6) -> Vec<String> {
    let ctx = ApiContext::default();
    let mut t = Thread::new(name);
    t.round5 = true;
    image6(&ctx, &mut t, image);
    ctx.shared.borrow_mut().nt6.dep = Some(crate::win32::nt6::win10::Dep { enabled: dep, atl_thunks_off: dep, permanent: true });
    t.handlers.check = super::handler_check(&ctx);
    t.answer_exc = [1; 6];
    let case = name.trim_start_matches("r6_").trim_start_matches("uw_");
    let (low, high) = (TOP - 0x280, TOP - 0x240);
    // The records between h3 and h1, head first.
    let between: Vec<(u32, u32)> = match case {
        "asc" => vec![(low, HANDLERS[2]), (high, HANDLERS[4])],
        "desc" => vec![(high, HANDLERS[4]), (low, HANDLERS[2])],
        "heap" => vec![(TOP + 0x10_0000, HANDLERS[2])],
        "mis" => vec![(FRAMES[2] + 1, HANDLERS[2])],
        "hstack" => vec![(FRAMES[2], ESP - 0x800)],
        "hheap" | "hrw" | "hheap_off" | "hrw_off" => vec![(FRAMES[2], HEAP_HANDLER)],
        _ => vec![(FRAMES[2], HANDLERS[2])],
    };
    let mut next = u32::MAX;
    for (frame, handler) in core::iter::once((FRAMES[1], HANDLERS[1])).chain(between.into_iter().rev()).chain(core::iter::once((FRAMES[3], HANDLERS[3]))) {
        t.write_u32(frame, next).unwrap();
        t.write_u32(frame + 4, handler).unwrap();
        next = frame;
    }
    t.write_u32(TIB, next).unwrap();
    t.r5_ebp = ESP + 0x40;
    t.regs.ebp = t.r5_ebp;
    let mut outcome = if name.starts_with("r6_uw_") {
        t.write_u32(ESP, CALLER + 0x1C).unwrap();
        t.esp_before = ESP + 20;
        super::dispatch(&ctx, &mut t, "RtlUnwind", &[FRAMES[1], LANDING, 0, 0x77]).unwrap()
    } else {
        t.write_u32(ESP, CALLER + 0x22).unwrap();
        t.r5_ebp = ESP + 0x40;
        t.regs.ebp = t.r5_ebp;
        t.esp_before = ESP + 20;
        crate::win32::kernel32::dispatch(&ctx, &mut t, "RaiseException", &[CODE, 0, 0, 0]).unwrap()
    };
    match t.run(&mut outcome) {
        Ended::Exit(code) => t.exit_line(code),
        Ended::Returned(value) => {
            let line = format!("{name} returned 0x{value:X} head {}", t.head());
            t.lines.push(line);
            t.end_lines();
        }
        Ended::At(resume) => panic!("went on at {:#x}", resume.eip),
    }
    t.lines.iter().filter_map(|l| brief6(l)).collect()
}

/// Ours against Windows' `variant` on `os`, case by case. (Windows 11 on
/// ARM64 unwinds after the filter with the exception's own record, not
/// STATUS_UNWIND as Server and OTW do: the unwinding calls are left out of
/// its comparisons.)
fn compare6(os: &str, variant: &str, dep: bool, image: Image6, cases: &[&str]) {
    let kept = |lines: Vec<String>| -> Vec<String> { lines.into_iter().filter(|l| os != "w11arm" || !l.ends_with("/0x2")).collect() };
    for case in cases {
        assert_eq!(kept(run6(case, dep, image)), kept(windows6(os, variant, case)), "{os} {variant} {case}");
    }
}

#[test]
fn a_32_bit_dispatch_calls_the_frames_of_a_chain_in_any_order_as_windows_without_sehop_does() {
    // Windows with SEHOP (Server's default) refuses a descending chain and
    // one that does not end at NTDLL's final record before any frame is
    // called (`s2025 x86 r6_desc`, `r6_end`); without SEHOP, and on
    // Windows 11 (whose chain has the final record but whose dispatch did
    // not refuse either), every frame is called: OTW does that (#1592).
    let cases = ["r6_ok", "r6_asc", "r6_desc"];
    compare6("s2025", "nosehop", true, PLAIN, &cases);
    compare6("w11arm", "x86", true, PLAIN, &cases);
    assert_eq!(windows6("s2025", "x86", "r6_desc"), ["veh 0xE0001445/0x0", "vch 0xE0001445/0x8", "exit: 0xE0001445"]);
    assert_eq!(windows6("w11arm", "x86", "r6_end"), windows6("s2025", "nosehop", "r6_end"));
}

#[test]
fn a_frame_handler_outside_every_image_is_called_only_with_dep_off() {
    // DEP on (NX_COMPAT, or Server's OptOut): h3, then record 2's handler
    // outside every image (VirtualAlloc'd PAGE_EXECUTE_READWRITE memory,
    // or the heap) stops the walk with EXCEPTION_STACK_INVALID, as a record
    // the dispatch cannot take; SetProcessDEPPolicy(0) fails for an
    // NX_COMPAT image. DEP off (an image not NX_COMPAT under Windows 11's
    // OptIn, or after SetProcessDEPPolicy(0)): it is called (#1593).
    let on = ["r6_hheap", "r6_hrw", "r6_hheap_off", "r6_hrw_off"];
    compare6("s2025", "nosehop", true, PLAIN, &on);
    compare6("s2025", "x86", true, PLAIN, &on);
    compare6("s2025", "nonx", true, PLAIN, &["r6_hheap", "r6_hrw"]);
    compare6("s2025", "nonx", false, PLAIN, &["r6_hheap_off", "r6_hrw_off"]);
    compare6("w11arm", "nonx", false, PLAIN, &on);
    compare6("w11arm", "x86", true, PLAIN, &on);
}

#[test]
fn an_image_marked_no_seh_or_with_a_safeseh_table_has_only_its_listed_handlers_called() {
    // The probe's handlers are not in its SafeSEH table, or its image says
    // it has none: the first frame's stops the walk, nothing is called;
    // RtlUnwind meets it first: STATUS_BAD_STACK (#1593).
    let cases = ["r6_ok", "r6_asc", "r6_hheap", "r6_uw_ok", "r6_uw_heap", "r6_uw_mis"];
    let listed: &'static [u32] = &[0x1000, 0x1900];
    compare6("s2025", "safeseh", true, Image6 { table: Some(listed), no_seh: false, config: true }, &cases);
    compare6("s2025", "noseh", true, Image6 { table: None, no_seh: true, config: true }, &cases);
    compare6("w11arm", "safeseh", true, Image6 { table: Some(listed), no_seh: false, config: true }, &cases);
    // Listed, they are called as without a table.
    let all: &'static [u32] = &[0x1810, 0x1820, 0x1830, 0x1840];
    compare6("s2025", "nosehop", true, Image6 { table: Some(all), no_seh: false, config: true }, &["r6_ok", "r6_asc"]);
}

#[test]
fn an_image_without_a_load_configuration_has_every_handler_called_unless_marked_no_seh() {
    // No load configuration at all (its directory entry zeroed): every
    // frame is called as with one that has no SafeSEH table; marked
    // IMAGE_DLLCHARACTERISTICS_NO_SEH as well (what lld-link's default
    // /SAFESEH gives an image without a C runtime): none, the walk stops at
    // the first frame (run 51360992826, #1593).
    let none = Image6 { table: None, no_seh: false, config: false };
    let no_seh = Image6 { table: None, no_seh: true, config: false };
    for os in ["s2025", "w11arm"] {
        compare6(os, "nolc", true, none, &["r6_ok", "r6_hheap"]);
        compare6(os, "nolcnoseh", true, no_seh, &["r6_ok", "r6_hheap"]);
    }
    assert_eq!(windows6("s2025", "nolcnoseh", "r6_ok"), ["veh 0xE0001445/0x0", "vch 0xE0001445/0x8", "exit: 0xE0001445"]);
}

/// A 32-bit image at IMAGE6 with the headers lld-link gave the guests
/// NULLCB32.EXE and DBGSTR32.EXE (no C runtime, so no load configuration:
/// 16 data directories, the load configuration's zero), DllCharacteristics
/// `characteristics`, `size` bytes long.
fn guest_image(ctx: &ApiContext, t: &mut Thread, characteristics: u16, size: u32) {
    let optional = IMAGE6 + 0x98;
    t.write_bytes(IMAGE6, b"MZ").unwrap();
    t.write_u32(IMAGE6 + 0x3C, 0x80).unwrap();
    t.write_bytes(IMAGE6 + 0x80, b"PE\0\0\x4C\x01").unwrap();
    t.write_bytes(optional, &0x10Bu16.to_le_bytes()).unwrap();
    t.write_bytes(optional + 70, &characteristics.to_le_bytes()).unwrap();
    t.write_u32(optional + 92, 16).unwrap();
    ctx.modules.borrow_mut().clear();
    ctx.modules.borrow_mut().push(crate::win32::LoadedModule {
        name: "guest.exe".into(),
        image_base: IMAGE6,
        size,
        ..Default::default()
    });
}

#[test]
fn a_guest_linked_by_lld_without_a_c_runtime_has_its_handler_refused_only_while_marked_no_seh() {
    // NULLCB32.EXE's and DBGSTR32.EXE's __try frames name msvcrt's
    // `_except_handler3` through the import thunk lld-link put in their
    // .text (`jmp [IAT]` at RVA 0x1992 and 0x27E7). Linked with lld-link's
    // default /SAFESEH and no `_load_config_used`, their DllCharacteristics
    // were 0x8540 (NO_SEH): on Server 2025 and Windows 11 they ended with
    // the fault (0xC0000005, 0xC0000094), no frame called, and so did
    // OTW's dispatch; with NO_SEH cleared (0x8140, /safeseh:no) Windows
    // called their handlers (run 51360992826, #1593).
    let ctx = ApiContext::default();
    let mut t = Thread::new("guest");
    ctx.shared.borrow_mut().nt6.dep = Some(crate::win32::nt6::win10::Dep { enabled: true, atl_thunks_off: true, permanent: true });
    for (size, thunk) in [(0x5000, 0x1992), (0x6000, 0x27E7)] {
        guest_image(&ctx, &mut t, 0x8540, size);
        assert!(!super::takes_handler(&ctx, &mut t, IMAGE6 + thunk), "{thunk:#x} NO_SEH");
        guest_image(&ctx, &mut t, 0x8140, size);
        assert!(super::takes_handler(&ctx, &mut t, IMAGE6 + thunk), "{thunk:#x}");
    }
}

#[test]
fn rtl_unwind_meeting_a_record_it_cannot_take_raises_status_bad_stack() {
    // h3 unwound, then record 2: in the heap above the target,
    // STATUS_INVALID_UNWIND_TARGET; misaligned, its handler on the stack
    // or (DEP on) outside every image, STATUS_BAD_STACK (0xC0000028); each
    // raised noncontinuable, the record still on the chain, so its own
    // dispatch stops there (flags 9) and the process ends with it (#1593).
    let cases = ["r6_uw_ok", "r6_uw_heap", "r6_uw_mis", "r6_uw_hstack", "r6_uw_hheap"];
    compare6("s2025", "nosehop", true, PLAIN, &cases);
    compare6("s2025", "x86", true, PLAIN, &cases);
    compare6("w11arm", "x86", true, PLAIN, &cases);
    // DEP off: the handler is taken.
    compare6("w11arm", "nonx", false, PLAIN, &cases);
}

#[test]
fn a_handler_in_an_image_is_taken_unless_its_image_refuses_it() {
    let ctx = ApiContext::default();
    let mut t = Thread::new("image");
    ctx.shared.borrow_mut().nt6.dep = Some(crate::win32::nt6::win10::Dep { enabled: true, atl_thunks_off: true, permanent: true });
    image6(&ctx, &mut t, PLAIN);
    assert!(super::takes_handler(&ctx, &mut t, IMAGE6 + 0x1810));
    // OTW's own code (an import's thunk, msvcrt's `_except_handler3`).
    assert!(super::takes_handler(&ctx, &mut t, crate::kernel::iat::THUNK_BASE + 0x40));
    assert!(!super::takes_handler(&ctx, &mut t, HEAP_HANDLER));
    // A load configuration too short for the SafeSEH fields (Size 0x40):
    // no table.
    t.write_u32(IMAGE6 + 0x2040, IMAGE6 + 0x2100).unwrap();
    t.write_u32(IMAGE6 + 0x2044, 0).unwrap();
    t.write_u32(IMAGE6 + 0x2000, 0x40).unwrap();
    assert!(super::takes_handler(&ctx, &mut t, IMAGE6 + 0x1810));
    // With them: an empty table takes nothing.
    t.write_u32(IMAGE6 + 0x2000, 0x48).unwrap();
    assert!(!super::takes_handler(&ctx, &mut t, IMAGE6 + 0x1810));
    // DEP off: a handler outside every image is taken.
    ctx.shared.borrow_mut().nt6.dep = Some(crate::win32::nt6::win10::Dep { enabled: false, atl_thunks_off: false, permanent: false });
    assert!(super::takes_handler(&ctx, &mut t, HEAP_HANDLER));
}
