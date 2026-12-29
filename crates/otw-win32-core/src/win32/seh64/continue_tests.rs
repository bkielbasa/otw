//! Going on from a context in both widths, against what Windows printed
//! (`cont2348.c`, #2348, #1721): NtContinue and RtlRestoreContext take its
//! debug registers, and a 32-bit RtlUnwind's caller goes on from the
//! context its handlers changed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::debugregs::{self, DebugRegisters};
use crate::kernel::memory::{Registers, Resume};
use crate::win32::seh32;

const WINDOWS: &str = include_str!("../testdata/cont2348-windows.txt");
const FIRST_THREAD: u32 = 0x2348_1000;
const CONTEXT: u32 = 0x2_0000;
const TIB: u32 = 0x7000_0000;
/// The stack: its bounds, its pointer at the call.
const TOP: u32 = 0x0E10_0000;
const BOTTOM: u32 = 0x0E00_0000;
const SP: u32 = 0x0E0F_0000;
/// Two frames' records, the inner first, and the inner's handler.
const FRAMES: [u32; 2] = [SP + 0x100, SP + 0x200];
const HANDLER: u32 = 0x40_1000;
/// Where the call returns, and somewhere else.
const BACK: u32 = 0x40_2000;
const ELSEWHERE: u32 = 0x40_3000;
const DR0: u64 = 0x40_4000;

/// Windows' line for `name` in that width.
fn windows(x64: bool, name: &str) -> &'static str {
    let section = WINDOWS.split(if x64 { "[x64]\n" } else { "[x86]\n" }).nth(1).unwrap().split("\n[").next().unwrap();
    section.lines().find_map(|line| line.strip_prefix(name)).unwrap_or_else(|| panic!("{name}"))
}

/// The hexadecimal number after `name` in `line`.
fn word(line: &str, name: &str) -> u32 {
    let value = line.split(&format!("{name} ")).nth(1).unwrap().split(' ').next().unwrap();
    u32::from_str_radix(value.trim_start_matches('+'), 16).unwrap()
}

struct Thread {
    bytes: std::collections::BTreeMap<u32, u8>,
    x64: bool,
    id: u32,
    /// What the inner frame's handler changes: a word of the context.
    change: Option<(u32, u32)>,
    /// The context's Eax and Ebx as the handler had them.
    seen: Option<(u32, u32)>,
    resume: Option<Resume>,
    went_on: Option<u64>,
    /// The x87 control word it went on with.
    fcw: u16,
}

impl Thread {
    fn new(x64: bool, id: u32) -> Self {
        Thread { bytes: Default::default(), x64, id, change: None, seen: None, resume: None, went_on: None, fcw: 0 }
    }
}

impl GuestMemory for Thread {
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
        if self.x64 { 8 } else { 4 }
    }
    fn current_tib(&self) -> u32 {
        TIB
    }
    fn current_thread(&self) -> u32 {
        self.id
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(Registers { esp: SP, ebx: 0x1111, esi: 0x2222, edi: 0x3333, ..Default::default() })
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(FullRegisters { eflags: 0x202, ..Default::default() })
    }
    fn resume_pending(&self) -> bool {
        self.resume.is_some() || self.went_on.is_some()
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resume = Some(resume);
    }
    fn request_resume_full(&mut self, regs: FullRegisters) {
        self.went_on = Some(regs.rip);
        self.fcw = u16::from_le_bytes([regs.x87[0][0], regs.x87[0][1]]);
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        assert_eq!(func, u64::from(HANDLER));
        let context = args[2] as u32;
        self.seen = Some((self.read_u32(context + eh::CTX_EAX)?, self.read_u32(context + eh::CTX_EBX)?));
        if let Some((offset, value)) = self.change {
            self.write_u32(context + offset, value)?;
        }
        Some(1) // ExceptionContinueSearch
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(func.into(), &wide).map(|v| v as u32)
    }
}

/// The thread's Dr0, Dr6 and Dr7 after `call` was given a context that
/// arms [`DR0`], with CONTEXT_DEBUG_REGISTERS in its flags or not.
fn debug_after(x64: bool, id: u32, call: &str, flag: bool) -> (u64, u64, u64) {
    let mut thread = Thread::new(x64, FIRST_THREAD + id);
    debugregs::set(thread.id, DebugRegisters::default(), true);
    let flags = if flag { 0x17 } else { 0x7 };
    if x64 {
        thread.write_u32(CONTEXT + 0x30, 0x10_0000 | flags).unwrap();
        thread.write_u64(CONTEXT + 0x48, DR0).unwrap();
        thread.write_u64(CONTEXT + 0x70, 1).unwrap();
        thread.write_u64(CONTEXT + 0xF8, ELSEWHERE.into()).unwrap();
    } else {
        thread.write_u32(CONTEXT, 0x1_0000 | flags).unwrap();
        thread.write_u32(CONTEXT + 4, DR0 as u32).unwrap();
        thread.write_u32(CONTEXT + 0x18, 1).unwrap();
        thread.write_u32(CONTEXT + eh::CTX_EIP, ELSEWHERE).unwrap();
    }
    let ctx = ApiContext::default();
    if x64 {
        super::call(&ctx, &mut thread, call, &[CONTEXT.into(), 0]).unwrap();
        assert_eq!(thread.went_on, Some(ELSEWHERE.into()));
    } else {
        seh32::dispatch(&ctx, &mut thread, call, &[CONTEXT, 0]).unwrap();
        assert_eq!(thread.resume.map(|resume| resume.eip), Some(ELSEWHERE));
    }
    let loaded = debugregs::get(thread.id).0.as_loaded(x64);
    debugregs::forget(thread.id);
    (loaded.dr[0], loaded.dr6, loaded.dr7)
}

#[test]
fn a_context_gone_on_from_gives_the_thread_its_debug_registers() {
    for (x64, call, name) in [(false, "NtContinue", "ntcontinue"), (true, "RtlRestoreContext", "restore")] {
        for (flag, line) in [(true, format!("{name} get")), (false, format!("{name} no-flag get"))] {
            let line = windows(x64, &line);
            let (dr0, dr6, dr7) = debug_after(x64, 2 * u32::from(x64) + u32::from(flag), call, flag);
            // ("+2" is the probe's instruction, here DR0.)
            assert_eq!(dr0, if line.contains("dr0 +2 ") { DR0 } else { 0 }, "{call}, flag {flag}");
            // (Dr6's bits that read 1 are the CPU's.)
            assert_eq!((dr6 & 0xF, dr7), (u64::from(word(line, "dr6") & 0xF), word(line, "dr7").into()), "{call}, flag {flag}");
        }
    }
}

#[test]
fn rtl_restore_context_takes_the_x87_only_with_the_floating_point_flag() {
    // A context of the control and integer registers, its FltSave never
    // set: with a record or without, the thread's x87 stays (0, none
    // given, in this memory).
    const RECORD: u32 = 0x3_0000;
    for record in [0, RECORD] {
        for (flags, fcw) in [(0x10_0003, 0), (0x10_000F, 0xCCCC)] {
            let mut thread = Thread::new(true, FIRST_THREAD + 0x300);
            thread.write_bytes(CONTEXT + 0x100, &[0xCC; 0x1A0]).unwrap();
            thread.write_u32(CONTEXT + 0x30, flags).unwrap();
            thread.write_u64(CONTEXT + 0xF8, ELSEWHERE.into()).unwrap();
            thread.write_u32(RECORD, 0xE000_2618).unwrap();
            super::call(&ApiContext::default(), &mut thread, "RtlRestoreContext", &[CONTEXT.into(), record.into()]).unwrap();
            assert_eq!((thread.went_on, thread.fcw), (Some(ELSEWHERE.into()), fcw), "flags {flags:#x}, record {record:#x}");
        }
    }
}

/// RtlUnwind to the outer frame, the inner's handler changing a word of
/// its context: where the thread goes on (None: the call returned).
fn unwind(id: u32, change: Option<(u32, u32)>) -> (Option<Resume>, u32) {
    let mut thread = Thread::new(false, FIRST_THREAD + 0x100 + id);
    thread.change = change;
    for (at, value) in [
        (TIB, FRAMES[0]),
        (TIB + 4, TOP),
        (TIB + 8, BOTTOM),
        (FRAMES[0], FRAMES[1]),
        (FRAMES[0] + 4, HANDLER),
        (FRAMES[1], u32::MAX),
        (FRAMES[1] + 4, HANDLER),
        (SP, BACK),
    ] {
        thread.write_u32(at, value).unwrap();
    }
    let outcome = seh32::dispatch(&ApiContext::default(), &mut thread, "RtlUnwind", &[FRAMES[1], 0, 0, 0x77]).unwrap();
    let line = windows(false, "eax handler:");
    assert_eq!(thread.seen, Some((word(line, " eax"), word(line, " ebx"))), "the context the handler is given");
    (thread.resume, outcome.value)
}

#[test]
fn a_32_bit_rtl_unwinds_caller_goes_on_from_the_context_a_handler_changed() {
    assert_eq!(unwind(0, None), (None, 0x77));
    let cases = [("eax", eh::CTX_EAX), ("ebx", eh::CTX_EBX), ("ecx", eh::CTX_ECX), ("edx", eh::CTX_EDX), ("esi", eh::CTX_ESI), ("edi", eh::CTX_EDI)];
    for (index, (name, offset)) in cases.into_iter().enumerate() {
        let line = windows(false, &format!("{name} after:"));
        let resume = unwind(1, Some((offset, word(line, &format!(" {name}"))))).0.unwrap();
        let expected = cases.map(|(name, _)| word(line, &format!(" {name}")));
        assert_eq!((resume.regs, resume.eip, resume.esp), (Some(expected), BACK, SP + 20), "{index} {name}");
    }
    assert_eq!(word(windows(false, "eip after:"), "elsewhere"), 1);
    assert_eq!(unwind(2, Some((eh::CTX_EIP, ELSEWHERE))).0.map(|resume| resume.eip), Some(ELSEWHERE));
    assert_eq!(word(windows(false, "eflags after:"), " cf"), 1);
    assert_eq!(unwind(3, Some((eh::CTX_EFLAGS, 0x203))).0.and_then(|resume| resume.eflags), Some(0x203));
}
