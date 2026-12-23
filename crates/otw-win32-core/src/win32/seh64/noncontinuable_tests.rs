//! A noncontinuable exception a handler continues (#1431), replayed
//! against what Windows printed for `wait1382.c` round 3
//! (`testdata/wait1382-windows.txt`, the `x64 nc` and `x86 nc` lines,
//! Server 2025): a frame's `__except` filter or the unhandled-exception
//! filter answering EXCEPTION_CONTINUE_EXECUTION gets
//! STATUS_NONCONTINUABLE_EXCEPTION raised, again and again, each round
//! further down the stack, until the stack is used up and the process
//! ends; a vectored handler's answer goes on. Both bitnesses: the 64-bit
//! dispatch (`dispatch.rs`) and the 32-bit one (`otw-kernel` `eh.rs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::*;
use super::*;
use crate::kernel::eh;
use crate::kernel::memory::{Registers, Resume};

const WINDOWS: &str = include_str!("../testdata/wait1382-windows.txt");
const CODE: u32 = 0xE000_1431;
const VEH: u64 = 0x0041_5000;
const VCH: u64 = 0x0041_6000;
const UEF: u64 = 0x0041_7000;
const PARAMS: u32 = 0x0060_0000;
const RTL_RECORD: u32 = 0x0060_1000;

/// What each handler saw so far, to print as the probe does.
#[derive(Default)]
struct Seen {
    calls: u32,
    first: u64,
    prev: u64,
    sp: u64,
}

/// The probe's printing: `what #N: code .. flags .. n .. pN .. addr ..
/// chain .. sp ..`, for a handler's first 4 calls.
#[derive(Default)]
struct Printer {
    prefix: String,
    seen: HashMap<&'static str, Seen>,
    first_addr: u64,
    /// Where NTDLL's raise is in OTW (the dispatcher's entry, a thunk).
    ntdll: u64,
    lines: Vec<String>,
}

/// One record as a handler sees it.
struct Record {
    at: u64,
    code: u32,
    flags: u32,
    params: Vec<u64>,
    address: u64,
    chain: u64,
    /// The chained record's code and flags, when it is a real one.
    chained: Option<(u32, u32)>,
}

impl Printer {
    fn new(arch: &str, who: &str, how: &str) -> Self {
        Printer { prefix: format!("{arch} nc {who} {how}"), ..Default::default() }
    }

    fn saw(&mut self, what: &'static str, record: Record, sp: u64) {
        if self.first_addr == 0 {
            self.first_addr = record.address;
        }
        let seen = self.seen.entry(what).or_default();
        seen.calls += 1;
        if seen.calls <= 4 {
            let params: String = record.params.iter().take(4).enumerate().map(|(i, p)| format!(" p{i} 0x{p:X}")).collect();
            let addr = if record.address == self.first_addr {
                "first".to_string()
            } else if record.address == self.ntdll {
                "ntdll.dll".to_string()
            } else {
                format!("0x{:X}", record.address)
            };
            let chain = match record.chain {
                0 => "0".to_string(),
                c => {
                    let name = if c == seen.first { "first" } else if c == seen.prev { "prev" } else { "other" };
                    match record.chained {
                        Some((code, flags)) if c > 0x10000 => format!("{name} 0x{code:08X}/{flags}"),
                        _ => name.to_string(),
                    }
                }
            };
            let delta = if seen.sp != 0 { seen.sp as i64 - sp as i64 } else { 0 };
            self.lines.push(format!(
                "{} {what} #{}: code 0x{:08X} flags {} n {}{params} addr {addr} chain {chain} sp {delta}",
                self.prefix,
                seen.calls,
                record.code,
                record.flags,
                record.params.len()
            ));
        }
        if seen.first == 0 {
            seen.first = record.at;
        }
        seen.prev = record.at;
        seen.sp = sp;
    }

    /// The handler `what` answers for the scenario `who`.
    fn answer(&self, who: &str, what: &str) -> i32 {
        let calls = self.seen.get(what).map_or(0, |s| s.calls);
        match (who, what) {
            ("veh", "veh") if calls == 1 => -1,
            ("vchc", "vch") | ("uef", "uef") => -1,
            // A frame's filter: EXCEPTION_CONTINUE_EXECUTION makes its
            // handler answer ExceptionContinueExecution (0).
            ("exc" | "vchc", "exc") => 0,
            (_, "exc") => 1,
            _ => 0,
        }
    }

    /// The lines and how the child ended, as the probe prints them.
    fn ended(mut self, exit: Option<u32>) -> Vec<String> {
        match exit {
            None => {
                for end in ["returned", "end", "exit: 0x0"] {
                    self.lines.push(format!("{} {end}", self.prefix));
                }
            }
            Some(code) => self.lines.push(format!("{} exit: 0x{code:X}", self.prefix)),
        }
        self.lines
    }
}

/// Windows' lines of a scenario, without those of the stack overflow at
/// the end of the rounds (OTW ends the process there, `reraise`).
fn windows(arch: &str, who: &str, how: &str) -> Vec<String> {
    let prefix = format!("{arch} nc {who} {how} ");
    let mut overflowed = false;
    WINDOWS
        .lines()
        .filter(|l| l.starts_with(&prefix))
        .filter(|l| {
            // (After the first sight of STATUS_STACK_OVERFLOW: what its
            // handlers saw then, a first call of the filter among them.)
            overflowed |= l.contains("code 0xC00000FD");
            !overflowed || l.contains(" exit: ")
        })
        .map(str::to_string)
        .collect()
}

/// Ours against theirs. Where the rounds ran the stack out, Windows'
/// process ended with STATUS_ACCESS_VIOLATION in most runs, with
/// STATUS_STACK_OVERFLOW or STATUS_NONCONTINUABLE_EXCEPTION in some
/// (where the guard page fell among its handlers' own calls); OTW's
/// always with the first.
fn compare(ours: Vec<String>, theirs: Vec<String>) {
    let (ours_end, theirs_end) = (ours.last().cloned().unwrap(), theirs.last().cloned().unwrap());
    if ours_end.ends_with("exit: 0xC0000005") {
        let code = theirs_end.rsplit(' ').next().unwrap();
        assert!(["0xC0000005", "0xC00000FD", "0xC0000025"].contains(&code), "{theirs_end}");
        assert_eq!(ours[..ours.len() - 1], theirs[..theirs.len() - 1]);
    } else {
        assert_eq!(ours, theirs);
    }
}

// ── 64-bit ──────────────────────────────────────────────────────────────

/// A 64-bit thread: its registers, the TEB's stack limit, and the
/// handlers called nested (bare metal, ARM64's runner) answering as the
/// probe's do.
struct Thread64 {
    bytes: std::collections::BTreeMap<u32, u8>,
    regs: FullRegisters,
    resumed: Option<FullRegisters>,
    who: &'static str,
    printer: Printer,
    /// Every handler call's stack pointer, in order.
    sps: Vec<u64>,
}

const TEB64: u32 = 0x7FE0_0000;
const SP64: u64 = 0x0090_0000;
/// The raising code: in `module_with_a_handler`'s function, past its
/// prologue (its handler at BASE+0x1800 is asked).
const RAISER: u64 = BASE + 0x1050;
const FRAME_HANDLER: u64 = BASE + 0x1800;

impl GuestMemory for Thread64 {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_tib(&self) -> u32 {
        TEB64
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.regs.clone())
    }
    fn set_full_registers(&mut self, registers: &FullRegisters) {
        self.regs = registers.clone();
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed = Some(registers);
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let what = match func {
            VEH => "veh",
            VCH => "vch",
            UEF => "uef",
            FRAME_HANDLER => "exc",
            _ => panic!("{func:#x}"),
        };
        let at = if what == "exc" { args[0] } else { self.read_u64(args[0] as u32).unwrap() };
        let r = at as u32;
        let n = self.read_u32(r + 0x18).unwrap();
        let chain = self.read_u64(r + 8).unwrap();
        let record = Record {
            at,
            code: self.read_u32(r).unwrap(),
            flags: self.read_u32(r + 4).unwrap(),
            params: (0..n).map(|i| self.read_u64(r + 0x20 + 8 * i).unwrap()).collect(),
            address: self.read_u64(r + 0x10).unwrap(),
            chain,
            chained: (chain > 0x10000).then(|| (self.read_u32(chain as u32).unwrap(), self.read_u32(chain as u32 + 4).unwrap())),
        };
        let sp = self.regs.gpr[4];
        self.sps.push(sp);
        self.printer.saw(what, record, sp);
        Some(self.printer.answer(self.who, what) as u32 as u64)
    }
}

/// The probe's child `nc WHO HOW` in a 64-bit process: its lines, how it
/// ended, and its handlers' stack pointers.
fn run64(who: &'static str, how: &str) -> (Vec<String>, Vec<u64>) {
    let mut ctx = ApiContext::default();
    ctx.builtin = Rc::new(HashMap::from([("__dynamic_base".to_string(), 0x7F00_0000)]));
    ctx.image_base = BASE as u32;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.nt.vectored = vec![(1, VEH)];
        shared.nt.continue_handlers = vec![(2, VCH)];
        shared.unhandled_filter = UEF;
    }
    let mut t = Thread64 { bytes: Default::default(), regs: FullRegisters::default(), resumed: None, who, printer: Printer::new("x64", who, how), sps: Vec::new() };
    t.printer.ntdll = u64::from(crate::win32::kernel32::import_thunk(&ctx, "ntdll.dll", "RtlRaiseException").unwrap());
    module_with_a_handler(&mut t);
    // The stack: 1 MiB, as the probe's.
    t.write_u64(TEB64 + 0x10, SP64 - 0x10_0000).unwrap();
    t.regs.gpr[4] = SP64;
    t.write_u64(SP64 as u32, RAISER).unwrap();
    for (i, p) in [0x11u64, 0x22].into_iter().enumerate() {
        t.write_u64(PARAMS + 8 * i as u32, p).unwrap();
    }
    let outcome = match how {
        "raise1" => call(&ctx, &mut t, "RaiseException", &[CODE as u64, 1, 2, PARAMS as u64]),
        "raiseff" => call(&ctx, &mut t, "RaiseException", &[CODE as u64, 0xFFFF_FFFF, 2, PARAMS as u64]),
        "raise0" => call(&ctx, &mut t, "RaiseException", &[CODE as u64, 0, 2, PARAMS as u64]),
        "rtl1" | "rtlff" => {
            let mut bytes = crate::kernel::context64::record(CODE, if how == "rtl1" { 1 } else { 0xFF }, 0x5678, &[0x11, 0x22]);
            bytes[8..16].copy_from_slice(&0x9ABCu64.to_le_bytes());
            t.write_bytes(RTL_RECORD, &bytes).unwrap();
            call(&ctx, &mut t, "RtlRaiseException", &[RTL_RECORD as u64])
        }
        _ => panic!("{how}"),
    }
    .unwrap();
    if outcome.exit_code.is_none() {
        let mut resumed = t.resumed.clone().expect("the thread goes on");
        // RaiseException's context is KERNELBASE's `ret` to the call (#1591).
        if resumed.rip == u64::from(crate::kernel::memory::RAISE_SITE64) {
            resumed.rip = t.read_u64(resumed.gpr[4] as u32).unwrap();
            resumed.gpr[4] += 8;
        }
        assert_eq!((resumed.rip, resumed.gpr[4]), (RAISER, SP64 + 8), "the call returns");
    }
    let sps = std::mem::take(&mut t.sps);
    (t.printer.ended(outcome.exit_code), sps)
}

#[test]
fn a_64_bit_frame_or_filter_continuing_a_noncontinuable_exception_gets_status_noncontinuable_exception_raised() {
    for (who, how) in [("exc", "raise1"), ("exc", "raiseff"), ("exc", "rtl1"), ("vchc", "raise1"), ("uef", "raise1"), ("uef", "rtl1"), ("uef", "rtlff"), ("exc", "rtlff")] {
        let (ours, _) = run64(who, how);
        compare(ours, windows("x64", who, how));
    }
}

#[test]
fn a_64_bit_vectored_handler_continues_it_and_a_continuable_one_goes_on() {
    for (who, how) in [("veh", "raise1"), ("veh", "rtl1"), ("veh", "rtlff"), ("exc", "raise0"), ("uef", "raise0"), ("none", "raise1"), ("none", "rtl1")] {
        let (ours, _) = run64(who, how);
        compare(ours, windows("x64", who, how));
    }
}

#[test]
fn a_64_bit_programs_rounds_use_its_stack_up_and_end_the_process() {
    // Each round 3312 bytes further down (Windows': 311 to 313 rounds in
    // a stack of 1 MiB), the last above the stack's bottom; then the
    // process ends with STATUS_ACCESS_VIOLATION.
    let (lines, sps) = run64("exc", "raise1");
    assert_eq!(lines.last().unwrap(), "x64 nc exc raise1 exit: 0xC0000005");
    let rounds: Vec<u64> = sps.iter().step_by(2).copied().collect();
    assert!(rounds.windows(2).all(|w| w[0] - w[1] == u64::from(NONCONTINUABLE_ROUND_64)));
    assert!((305..=315).contains(&rounds.len()), "{} rounds", rounds.len());
    assert!(*rounds.last().unwrap() > SP64 - 0x10_0000);
}

// ── 32-bit ──────────────────────────────────────────────────────────────

/// A 32-bit thread: its stack pointer, a TIB with a frame of the
/// program's on the chain (its handler the probe's `__except`), and
/// the handlers called nested.
struct Thread32 {
    bytes: std::collections::BTreeMap<u32, u8>,
    esp: u32,
    resume: Option<Resume>,
    who: &'static str,
    printer: Printer,
    esps: Vec<u32>,
}

const TIB32: u32 = 0x7FFD_E000;
const DISPATCHER: u32 = 0x7000_0000;
const TOP32: u32 = 0x0030_0000;
const BOTTOM32: u32 = TOP32 - 0x10_0000;
const FRAME32: u32 = TOP32 - 0x100;
const EXC32: u64 = 0x0040_1800;
const ESP32: u32 = TOP32 - 0x400;
const RAISER32: u32 = 0x0040_1050;

impl GuestMemory for Thread32 {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn current_tib(&self) -> u32 {
        TIB32
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(Registers { esp: self.esp, ..Default::default() })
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
        let what = match func {
            VEH => "veh",
            VCH => "vch",
            UEF => "uef",
            EXC32 => "exc",
            _ => panic!("{func:#x}"),
        };
        let r = if what == "exc" { args[0] as u32 } else { self.read_u32(args[0] as u32).unwrap() };
        // The probe's `__except`: MSVC's frame handler asks no filter when
        // it is unwound (after the top-level filter, #1561).
        if what == "exc" && self.read_u32(r + 4).unwrap() & 6 != 0 {
            return Some(1);
        }
        let n = self.read_u32(r + 16).unwrap();
        let chain = self.read_u32(r + 8).unwrap();
        let record = Record {
            at: r.into(),
            code: self.read_u32(r).unwrap(),
            flags: self.read_u32(r + 4).unwrap(),
            params: (0..n).map(|i| u64::from(self.read_u32(r + 20 + 4 * i).unwrap())).collect(),
            address: self.read_u32(r + 12).unwrap().into(),
            chain: chain.into(),
            chained: (chain > 0x10000).then(|| (self.read_u32(chain).unwrap(), self.read_u32(chain + 4).unwrap())),
        };
        self.esps.push(self.esp);
        self.printer.saw(what, record, self.esp.into());
        Some(self.printer.answer(self.who, what) as u32 as u64)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(func.into(), &wide).map(|v| v as u32)
    }
}

/// The probe's child `nc WHO HOW` in a 32-bit process: RaiseException,
/// then the thread in the dispatcher (each entry with the record and
/// context on its stack, as `eh::raise_at` leaves them) until it goes on
/// at a context or the process ends.
fn run32(who: &'static str, how: &str) -> (Vec<String>, Vec<u32>) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.nt.vectored = vec![(1, VEH)];
        shared.nt.continue_handlers = vec![(2, VCH)];
        shared.unhandled_filter = UEF;
    }
    let mut t = Thread32 { bytes: Default::default(), esp: ESP32, resume: None, who, printer: Printer::new("x86", who, how), esps: Vec::new() };
    // (NTDLL's raises are at an address in its image, #1564.)
    t.printer.ntdll = eh::NTDLL_RAISE_SITE32.into();
    for (at, value) in [(TIB32, FRAME32), (TIB32 + 4, TOP32), (TIB32 + 8, BOTTOM32), (FRAME32, u32::MAX), (FRAME32 + 4, EXC32 as u32)] {
        t.write_u32(at, value).unwrap();
    }
    t.write_u32(ESP32, RAISER32).unwrap();
    for (i, p) in [0x11u32, 0x22].into_iter().enumerate() {
        t.write_u32(PARAMS + 4 * i as u32, p).unwrap();
    }
    let flags = match how {
        "raise1" => 1,
        "raiseff" => 0xFFFF_FFFF,
        "raise0" => 0,
        _ => panic!("{how}"),
    };
    let mut outcome = crate::win32::kernel32::dispatch(&ctx, &mut t, "RaiseException", &[CODE, flags, 2, PARAMS]).unwrap();
    let handlers = crate::win32::nt::exception_handlers(&ctx);
    for _ in 0..10_000 {
        if outcome.exit_code.is_some() {
            break;
        }
        let mut resume = t.resume.take().expect("the thread goes on");
        // RaiseException's context goes on in KERNELBASE (#1564): its
        // `leave; ret 0x10` there.
        if resume.eip == crate::kernel::memory::KERNELBASE_HANDLE32 + crate::kernel::memory::RAISE_RETURN32 {
            resume.eip = t.read_u32(resume.ebp + 4).unwrap();
            resume.esp = resume.ebp + 8 + 16;
        }
        if resume.eip != DISPATCHER {
            assert_eq!((resume.eip, resume.esp), (RAISER32, ESP32 + 4 + 16), "the call returns");
            break;
        }
        // (A fresh entry of the dispatcher's each round: no nesting.)
        t.esp = resume.esp;
        let (record, context) = (t.read_u32(t.esp + 4).unwrap(), t.read_u32(t.esp + 8).unwrap());
        outcome = eh::dispatcher_with(&mut t, record, context, &handlers);
    }
    let esps = std::mem::take(&mut t.esps);
    (t.printer.ended(outcome.exit_code), esps)
}

#[test]
fn a_32_bit_frame_or_filter_continuing_a_noncontinuable_exception_gets_it_raised_each_chaining_the_last() {
    for (who, how) in [("exc", "raise1"), ("exc", "raiseff"), ("vchc", "raise1"), ("uef", "raise1"), ("uef", "raiseff")] {
        let (ours, _) = run32(who, how);
        compare(ours, windows("x86", who, how));
    }
}

#[test]
fn a_32_bit_vectored_handler_continues_it_and_a_continuable_one_goes_on() {
    for (who, how) in [("veh", "raise1"), ("veh", "raiseff"), ("exc", "raise0"), ("uef", "raise0"), ("none", "raise1")] {
        let (ours, _) = run32(who, how);
        compare(ours, windows("x86", who, how));
    }
}

#[test]
fn a_32_bit_programs_rounds_use_its_stack_up_and_end_the_process() {
    // 1368 bytes a round (Windows': 756 rounds in its 1 MiB), the last
    // above the stack's bottom; then STATUS_ACCESS_VIOLATION.
    let (lines, esps) = run32("uef", "raise1");
    assert_eq!(lines.last().unwrap(), "x86 nc uef raise1 exit: 0xC0000005");
    let rounds: Vec<u32> = esps.iter().step_by(3).copied().collect();
    assert!(rounds.windows(2).skip(1).all(|w| w[0] - w[1] == eh::NONCONTINUABLE_ROUND_32));
    assert!((740..=770).contains(&rounds.len()), "{} rounds", rounds.len());
    assert!(*rounds.last().unwrap() > BOTTOM32);
}
