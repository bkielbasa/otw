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
    for (x64, call, name) in [
        (false, "NtContinue", "ntcontinue"),
        (true, "NtContinue", "ntcontinue"),
        (true, "ZwContinue", "ntcontinue"),
        (true, "RtlRestoreContext", "restore"),
    ] {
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
fn nt_continue_refuses_null_and_unreadable_contexts_with_access_violation() {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};

    struct Mapped {
        bytes: std::collections::BTreeMap<u64, u8>,
        resumed: Option<FullRegisters>,
    }
    impl GuestMemory for Mapped {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.read_bytes_at(u64::from(va), len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.write_bytes_at(u64::from(va), bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes_at(u64::from(va), &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
            (0..len as u64).map(|i| self.bytes.get(&(va + i)).copied()).collect()
        }
        fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u64, b);
            }
            Some(())
        }
        fn resume_pending(&self) -> bool {
            self.resumed.is_some()
        }
        fn request_resume_full(&mut self, registers: FullRegisters) {
            self.resumed = Some(registers);
        }
    }

    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut t = Mapped { bytes: Default::default(), resumed: None };
    // Map a valid CONTEXT at 0x2000 in the low 4 GiB, while 0x9_0000_2000 is unmapped.
    let mut valid = FullRegisters::default();
    valid.rip = ELSEWHERE.into();
    valid.gpr[4] = 0x8_0000;
    t.write_bytes_at(0x2000, &context64::encode(&valid)).unwrap();

    for name in ["NtContinue", "ZwContinue"] {
        for bad in [0u64, 0xDEAD_0000, 0x9_0000_2000] {
            let outcome = SystemCalls::call(&ctx, &mut t, "ntdll.dll", &ImportName::ByName(name.into()), &Args::new(vec![bad, 0], true), 0)
                .unwrap_or_else(|| panic!("{name} not handled"));
            assert_eq!((outcome.value, outcome.wide, outcome.arg_count), (STATUS_ACCESS_VIOLATION, Some(u64::from(STATUS_ACCESS_VIOLATION)), 2), "{name}({bad:#x})");
            assert!(!t.resume_pending(), "{name}({bad:#x}) must not resume");
        }
    }
}

#[test]
fn nt_continue_reads_a_context_above_4_gib_whole_and_exports_both_names() {
    use crate::kernel::{memory::{system_images64, NTDLL_HANDLE}, pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::nt6::testing::High;

    struct HighThread {
        m: High,
        tid: u32,
        resumed: Option<FullRegisters>,
    }
    impl GuestMemory for HighThread {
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
            8
        }
        fn current_thread(&self) -> u32 {
            self.tid
        }
        fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
            self.m.read_bytes_at(va, len)
        }
        fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
            self.m.write_bytes_at(va, bytes)
        }
        fn resume_pending(&self) -> bool {
            self.resumed.is_some()
        }
        fn request_resume_full(&mut self, registers: FullRegisters) {
            self.resumed = Some(registers);
        }
    }

    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
    let mut m = High::new();
    for (base, _, headers) in system_images64() {
        m.write_bytes(base, &headers).unwrap();
    }
    crate::win32::nt::ntdll_exports(&ctx, &mut m);

    let nt_addr = crate::win32::module::proc_address(&ctx, &mut m, NTDLL_HANDLE, &ImportName::ByName("NtContinue".into()), 0);
    let zw_addr = crate::win32::module::proc_address(&ctx, &mut m, NTDLL_HANDLE, &ImportName::ByName("ZwContinue".into()), 0);
    assert!(nt_addr.is_some_and(|at| (NTDLL_HANDLE..NTDLL_HANDLE + 0x1_0000).contains(&at)), "{nt_addr:x?}");
    assert_eq!(nt_addr, zw_addr, "NtContinue and ZwContinue share one NTDLL stub");

    // A CONTEXT at 0x6_0000_0000 (low 32 bits 0), arming a high Dr0 and setting 64-bit registers.
    const HIGH_CTX: u64 = 0x6_0000_0000;
    const HIGH_SP: u64 = 0x6_0000_2000;
    const HIGH_PC: u64 = 0x7FF6_0000_1234;
    const HIGH_DR0: u64 = 0x7FF6_0000_4000;
    for (index, name) in ["NtContinue", "ZwContinue"].into_iter().enumerate() {
        let tid = FIRST_THREAD + 0x400 + index as u32;
        let mut t = HighThread { m: High::new(), tid, resumed: None };
        debugregs::set(tid, DebugRegisters::default(), true);
        let mut regs = FullRegisters::default();
        regs.rip = HIGH_PC;
        regs.eflags = 0xFFFF_FEFF; // lands as USER_EFLAGS_64 | 0x202 = 0x200ED7
        for (slot, value) in regs.gpr.iter_mut().enumerate() {
            *value = 0x5_0000_0000 + slot as u64 * 0x111;
        }
        regs.gpr[4] = HIGH_SP;
        regs.xmm[7] = [7; 16];
        let mut bytes = context64::encode(&regs);
        bytes[0x30..0x34].copy_from_slice(&0x10_001Fu32.to_le_bytes());
        bytes[0x48..0x50].copy_from_slice(&HIGH_DR0.to_le_bytes());
        bytes[0x70..0x78].copy_from_slice(&1u64.to_le_bytes());
        t.write_bytes_at(HIGH_CTX, &bytes).unwrap();

        let outcome = SystemCalls::call(&ctx, &mut t, "ntdll.dll", &ImportName::ByName(name.into()), &Args::new(vec![HIGH_CTX, 0], true), 0)
            .unwrap_or_else(|| panic!("{name} not handled"));
        assert_eq!((outcome.value, outcome.arg_count), (0, 2));
        let resumed = t.resumed.expect("resumed full");
        assert_eq!((resumed.rip, resumed.gpr[4], resumed.eflags), (HIGH_PC, HIGH_SP, 0x20_0ED7), "{name}");
        assert_eq!((resumed.gpr[0], resumed.gpr[15], resumed.xmm[7]), (0x5_0000_0000, 0x5_0000_0000 + 15 * 0x111, [7; 16]), "{name}");
        let loaded = debugregs::get(tid).0.as_loaded(true);
        debugregs::forget(tid);
        assert_eq!((loaded.dr[0], loaded.dr7), (HIGH_DR0, 0x401), "{name}");
        let written_low: Vec<u32> = (0..0x1_0000u32).filter(|a| t.m.low.memory.0.contains_key(a)).collect();
        assert!(written_low.is_empty(), "{name} touched low memory: {written_low:x?}");
    }
}

#[test]
fn nt_continue_takes_only_the_parts_context_flags_name() {
    struct Current {
        bytes: std::collections::BTreeMap<u32, u8>,
        arm64: bool,
        id: u32,
        now: FullRegisters,
        resumed: Option<FullRegisters>,
    }
    impl GuestMemory for Current {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            (va != 0).then(|| (0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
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
        fn is_arm64(&self) -> bool {
            self.arm64
        }
        fn current_thread(&self) -> u32 {
            self.id
        }
        fn full_registers(&mut self) -> Option<FullRegisters> {
            Some(self.now.clone())
        }
        fn resume_pending(&self) -> bool {
            self.resumed.is_some()
        }
        fn request_resume_full(&mut self, regs: FullRegisters) {
            self.resumed = Some(regs);
        }
    }

    let ctx = ApiContext::default();
    let tid = FIRST_THREAD + 0x450;
    let mut base = FullRegisters { rip: 0x7000_0010, eflags: 0x202, mxcsr: 0x1F80, ..Default::default() };
    for (slot, value) in base.gpr.iter_mut().enumerate() {
        *value = 0xAA00 + slot as u64;
    }
    base.gpr[4] = SP.into();
    base.xmm[3] = [0x33; 16];
    base.x87[0][0..2].copy_from_slice(&0x037Fu16.to_le_bytes());

    let given_ctx = || {
        let mut given = FullRegisters { rip: ELSEWHERE.into(), eflags: 0xED7 | 0x4_0000, mxcsr: 0x9FC0, ..Default::default() };
        for (slot, value) in given.gpr.iter_mut().enumerate() {
            *value = 0xBB00 + slot as u64;
        }
        given.gpr[4] = (SP - 0x400).into();
        given.xmm[3] = [0x99; 16];
        given.x87[0][0..2].copy_from_slice(&0x027Fu16.to_le_bytes());
        given
    };

    // 1. x64 CONTEXT_CONTROL alone (0x10_0001): Rip, Rsp and EFlags change; integer and FP stay.
    let mut t = Current { bytes: Default::default(), arm64: false, id: tid, now: base.clone(), resumed: None };
    let mut bytes = context64::encode(&given_ctx());
    bytes[0x30..0x34].copy_from_slice(&0x10_0001u32.to_le_bytes());
    t.write_bytes(CONTEXT, &bytes).unwrap();
    super::call(&ctx, &mut t, "NtContinue", &[CONTEXT.into(), 0]).unwrap();
    let r = t.resumed.unwrap();
    assert_eq!((r.rip, r.gpr[4], r.eflags), (ELSEWHERE.into(), (SP - 0x400).into(), 0xED7));
    assert_eq!((r.gpr[0], r.gpr[5], r.gpr[15]), (base.gpr[0], base.gpr[5], base.gpr[15]), "integer registers untouched");
    assert_eq!((r.mxcsr, r.xmm[3], &r.x87[0][0..2]), (base.mxcsr, base.xmm[3], &base.x87[0][0..2]), "FP untouched");

    // 2. x64 CONTEXT_CONTROL | CONTEXT_INTEGER (0x10_0003): integer changes too, FP stays.
    let mut t = Current { bytes: Default::default(), arm64: false, id: tid, now: base.clone(), resumed: None };
    bytes[0x30..0x34].copy_from_slice(&0x10_0003u32.to_le_bytes());
    t.write_bytes(CONTEXT, &bytes).unwrap();
    super::call(&ctx, &mut t, "NtContinue", &[CONTEXT.into(), 0]).unwrap();
    let r = t.resumed.unwrap();
    assert_eq!((r.rip, r.gpr[0], r.gpr[5], r.gpr[15]), (ELSEWHERE.into(), 0xBB00, 0xBB05, 0xBB0F));
    assert_eq!((r.mxcsr, r.xmm[3], &r.x87[0][0..2]), (base.mxcsr, base.xmm[3], &base.x87[0][0..2]), "FP still untouched");

    // 3. x64 CONTEXT_DEBUG_REGISTERS alone (0x10_0010): sets debug registers and returns to caller with RAX 0.
    let mut t = Current { bytes: Default::default(), arm64: false, id: tid, now: base.clone(), resumed: None };
    t.write_u64(SP, BACK.into()).unwrap();
    debugregs::set(tid, DebugRegisters::default(), true);
    let mut dbg_only = vec![0u8; context64::CONTEXT_SIZE as usize];
    dbg_only[0x30..0x34].copy_from_slice(&0x10_0010u32.to_le_bytes());
    dbg_only[0x48..0x50].copy_from_slice(&DR0.to_le_bytes());
    dbg_only[0x70..0x78].copy_from_slice(&1u64.to_le_bytes());
    t.write_bytes(CONTEXT, &dbg_only).unwrap();
    super::call(&ctx, &mut t, "NtContinue", &[CONTEXT.into(), 0]).unwrap();
    let r = t.resumed.unwrap();
    assert_eq!((r.rip, r.gpr[4], r.gpr[0], r.gpr[3]), (BACK.into(), u64::from(SP) + 8, 0, base.gpr[3]));
    assert_eq!(debugregs::get(tid).0.dr[0], DR0);
    debugregs::forget(tid);

    // 4. ARM64 CONTEXT_CONTROL alone (0x0040_0001) vs CONTEXT_FULL (0x0040_0007).
    let mut arm_base = FullRegisters { cpsr: 0x2000_0000, arm64_sp: SP.into(), arm64_pc: 0x7000_0010, fpcr: 0x11, fpsr: 0x22, ..Default::default() };
    arm_base.arm64_x[0] = 0xAA00;
    arm_base.arm64_x[19] = 0xAA19;
    arm_base.arm64_x[29] = 0xAA29;
    arm_base.arm64_x[30] = BACK.into();
    arm_base.v[8] = [0x44; 16];

    let mut arm_given = FullRegisters { cpsr: 0x6000_0000, arm64_sp: (SP - 0x400).into(), arm64_pc: ELSEWHERE.into(), fpcr: 0x33, fpsr: 0x44, ..Default::default() };
    arm_given.arm64_x[0] = 0xBB00;
    arm_given.arm64_x[19] = 0xBB19;
    arm_given.arm64_x[29] = 0xBB29;
    arm_given.arm64_x[30] = 0xBB30;
    arm_given.v[8] = [0x88; 16];
    let mut arm_bytes = context_arm64::encode(&arm_given);

    let mut t = Current { bytes: Default::default(), arm64: true, id: tid, now: arm_base.clone(), resumed: None };
    arm_bytes[0..4].copy_from_slice(&0x0040_0001u32.to_le_bytes());
    t.write_bytes(CONTEXT, &arm_bytes).unwrap();
    super::call(&ctx, &mut t, "NtContinue", &[CONTEXT.into(), 0]).unwrap();
    let r = t.resumed.unwrap();
    assert_eq!((r.arm64_pc, r.arm64_sp, r.arm64_x[29], r.arm64_x[30], r.cpsr), (ELSEWHERE.into(), (SP - 0x400).into(), 0xBB29, 0xBB30, 0x6000_0000));
    assert_eq!((r.arm64_x[0], r.arm64_x[19], r.v[8], r.fpcr), (0xAA00, 0xAA19, [0x44; 16], 0x11), "ARM64 integer and NEON untouched");

    let mut t = Current { bytes: Default::default(), arm64: true, id: tid, now: arm_base, resumed: None };
    arm_bytes[0..4].copy_from_slice(&context_arm64::CONTEXT_FULL.to_le_bytes());
    t.write_bytes(CONTEXT, &arm_bytes).unwrap();
    super::call(&ctx, &mut t, "ZwContinue", &[CONTEXT.into(), 0]).unwrap();
    let r = t.resumed.unwrap();
    assert_eq!((r.arm64_pc, r.arm64_x[0], r.arm64_x[19], r.v[8], r.fpcr, r.fpsr), (ELSEWHERE.into(), 0xBB00, 0xBB19, [0x88; 16], 0x33, 0x44));
}

#[test]
fn nt_continue_from_a_handler_in_guest_code_drops_its_dispatch() {
    struct InGuestThread {
        bytes: std::collections::BTreeMap<u32, u8>,
        regs: FullRegisters,
        resumed: Option<FullRegisters>,
    }
    impl GuestMemory for InGuestThread {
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
        fn current_thread(&self) -> u32 {
            0x2619
        }
        fn handlers_in_guest(&self) -> bool {
            true
        }
        fn full_registers(&mut self) -> Option<FullRegisters> {
            Some(self.regs.clone())
        }
        fn set_full_registers(&mut self, registers: &FullRegisters) {
            self.regs = registers.clone();
        }
        fn resume_pending(&self) -> bool {
            self.resumed.is_some()
        }
        fn request_resume_full(&mut self, regs: FullRegisters) {
            self.resumed = Some(regs);
        }
    }

    let mut ctx = ApiContext::default();
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
    ctx.shared.borrow_mut().nt.vectored = vec![(1, 0x5000)];
    let mut t = InGuestThread { bytes: Default::default(), regs: FullRegisters::default(), resumed: None };
    t.regs.gpr[4] = SP.into();
    t.write_u64(SP, BACK.into()).unwrap();

    // RaiseException dispatches into the vectored handler in guest code.
    super::call(&ctx, &mut t, "RaiseException", &[0xE000_2619, 0, 0, 0]).unwrap();
    let handler_entry = t.resumed.take().expect("entered handler in guest code");
    assert_eq!(handler_entry.rip, 0x5000);
    assert_eq!(ctx.shared.borrow().seh.in_guest.len(), 1);

    // Inside the handler, call NtContinue(e->ContextRecord, FALSE): the InGuest frame under context.Rsp goes.
    let pointers = handler_entry.gpr[1] as u32;
    let context = t.read_u64(pointers + 8).unwrap();
    t.regs = handler_entry;
    super::call(&ctx, &mut t, "NtContinue", &[context, 0]).unwrap();
    assert!(ctx.shared.borrow().seh.in_guest.is_empty(), "left dispatch forgotten");
    assert_eq!(t.resumed.unwrap().gpr[4], SP.into());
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
