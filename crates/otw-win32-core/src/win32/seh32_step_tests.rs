//! `rtl1445.c` round 3 in a 32-bit process (#1562, #1561), replayed
//! against what Windows printed (`testdata/rtl1445-round3-x86-windows.txt`,
//! Server 2025 under WOW64): EFlags through NtContinue and through a
//! vectored handler's EXCEPTION_CONTINUE_EXECUTION, the trap flag's single
//! steps (set by NtContinue, by a handler going on past a `ud2`, by
//! `popf`), and the frames unwound after the top-level filter's
//! EXCEPTION_EXECUTE_HANDLER.
//!
//! The probe's code buffer runs under `otw-x86emu` (the CPU the aarch64
//! kernel runs x86 programs with; Unicorn and the x86_64 kernel's CPU trap
//! the same way), its stops raised as the kernels raise them
//! (`abi32::exception_for`, `abi32::dispatch_frame`, the trap flag off in
//! the context and the thread) and the resumes applied as the runners
//! apply them (the context's EFlags through `memory::USER_EFLAGS_32`).
//!
//! Left out of the comparison, each said where: the RF flag (0x10000) the
//! CPU sets in a fault's saved flags is in Windows' contexts of the `ud2`,
//! not in OTW's; Windows' contexts are CONTEXT_ALL (`cflags 0x1007F`, Dr6
//! 0), OTW's CONTEXT_FULL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::abi32::{self, Context32, Stop};
use crate::kernel::eh;
use crate::kernel::memory::{self, FullRegisters, Registers, Resume};
use crate::kernel::x86emu::{self, reg, Cpu};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/rtl1445-round3-x86-windows.txt");
const CODE: u32 = 0xE000_1445;
const TIB: u32 = 0x7FFD_E000;
const TOP: u32 = 0x0E00_0000;
const BOTTOM: u32 = TOP - 0x10_0000;
const DISPATCHER: u32 = 0x7000_0000;
const VEH: u64 = 0x0041_5000;
const VCH: u64 = 0x0041_6000;
const UEF: u64 = 0x0041_7000;
/// The two `__try`/`__finally` frames' handlers (MSVC's, as raw frames).
const INNER: u32 = 0x0041_8000;
const OUTER: u32 = 0x0041_8100;
/// The probe's VirtualAlloc'd code buffer and its C function `landing3`.
const CODE3: u32 = 0x0050_0000;
const LANDING3: u32 = 0x0040_1000;
const ESP: u32 = TOP - 0x1000;
const CONTEXT: u32 = ESP + 0x400;

#[derive(Default)]
struct Stepper {
    bytes: std::collections::BTreeMap<u32, u8>,
    regs: Registers,
    eflags: u32,
    resume: Option<Resume>,
    handlers: eh::Vectored,
    name: String,
    lines: Vec<String>,
    steps: u32,
    veh_or: u32,
}

impl GuestMemory for Stepper {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        (va >= 0x1_0000).then(|| (0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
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
        Some(FullRegisters { eflags: self.eflags.into(), ..Default::default() })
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
        let rd = |t: &mut Stepper, va: u32| t.read_u32(va).unwrap();
        let name = self.name.clone();
        if func == u64::from(INNER) || func == u64::from(OUTER) {
            // `__finally` runs on the unwind (AbnormalTermination 1).
            if rd(self, args[0] as u32 + 4) & 6 != 0 {
                let which = if func == u64::from(INNER) { "inner" } else { "outer" };
                self.lines.push(format!("{name} {which} finally abnormal 1"));
            }
            return Some(1);
        }
        let (record, context) = (rd(self, args[0] as u32), rd(self, args[0] as u32 + 4));
        let (code, flags) = (rd(self, record), rd(self, record + 4));
        let off = |a: u32| a.wrapping_sub(CODE3);
        Some(match func {
            VEH if code == 0xC000_001D => {
                let (eip, eflags) = (rd(self, context + eh::CTX_EIP), rd(self, context + eh::CTX_EFLAGS));
                let line = format!("{name} veh: code 0x{code:08X} addr +0x{:X} ip +0x{:X} eflags 0x{eflags:X}", off(rd(self, record + 12)), off(eip));
                self.lines.push(line);
                self.write_u32(context + eh::CTX_EIP, eip + 2).unwrap();
                self.write_u32(context + eh::CTX_EFLAGS, eflags | self.veh_or).unwrap();
                eh::EXCEPTION_CONTINUE_EXECUTION as u32 as u64
            }
            VEH if code == 0x8000_0004 => {
                self.steps += 1;
                let n = self.steps;
                let (eip, eflags) = (rd(self, context + eh::CTX_EIP), rd(self, context + eh::CTX_EFLAGS));
                let line = format!(
                    "{name} step {n}: code 0x{code:08X} flags 0x{flags:X} n {} addr +0x{:X} ip +0x{:X} eflags 0x{eflags:X}",
                    rd(self, record + 16),
                    off(rd(self, record + 12)),
                    off(eip)
                );
                self.lines.push(line);
                assert!(n <= 10, "steps on and on");
                let eflags = if n < 3 { eflags | memory::EFLAGS_TF } else { eflags & !memory::EFLAGS_TF };
                self.write_u32(context + eh::CTX_EFLAGS, eflags).unwrap();
                eh::EXCEPTION_CONTINUE_EXECUTION as u32 as u64
            }
            VEH | VCH | UEF => {
                let who = match func {
                    VEH => "veh",
                    VCH => "vch",
                    _ => "uef",
                };
                self.lines.push(format!("{name} {who}: code 0x{code:08X} flags 0x{flags:X}"));
                if func == UEF { eh::EXCEPTION_EXECUTE_HANDLER as u64 } else { 0 }
            }
            _ => panic!("{func:#x}"),
        })
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(func.into(), &wide).map(|v| v as u32)
    }
}

/// The interpreter's memory: the thread's bytes.
impl x86emu::Memory for Stepper {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), x86emu::Fault> {
        let bytes = GuestMemory::read_bytes(self, address as u32, buf.len()).ok_or(x86emu::Fault { address, access: x86emu::Access::Read })?;
        buf.copy_from_slice(&bytes);
        Ok(())
    }
    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), x86emu::Fault> {
        GuestMemory::write_bytes(self, address as u32, data).ok_or(x86emu::Fault { address, access: x86emu::Access::Write })
    }
    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, x86emu::Fault> {
        x86emu::Memory::read(self, address, buf).map(|()| buf.len())
    }
}

/// The probe's `put_land`: pushf; pop eax; push eax; push eax; mov eax,
/// landing3; jmp eax.
fn land() -> Vec<u8> {
    let mut code = vec![0x9C, 0x58, 0x50, 0x50, 0xB8];
    code.extend_from_slice(&LANDING3.to_le_bytes());
    code.extend_from_slice(&[0xFF, 0xE0]);
    code
}

impl Stepper {
    fn new(name: &str, code: &[u8]) -> Self {
        let mut t = Stepper {
            name: name.to_string(),
            handlers: eh::Vectored { exception: vec![VEH], continue_: vec![VCH], filter: 0, ..Default::default() },
            eflags: 0x202,
            ..Default::default()
        };
        t.regs.esp = ESP;
        for (at, value) in [(TIB, u32::MAX), (TIB + 4, TOP), (TIB + 8, BOTTOM)] {
            t.write_u32(at, value).unwrap();
        }
        t.write_bytes(CODE3, code).unwrap();
        t
    }

    /// The thread's registers as a system call or the dispatcher sees them.
    fn take(&mut self, cpu: &Cpu) {
        let r = |i: usize| cpu.gpr[i] as u32;
        self.regs = Registers {
            eax: r(reg::EAX),
            ebx: r(reg::EBX),
            ecx: r(reg::ECX),
            edx: r(reg::EDX),
            esi: r(reg::ESI),
            edi: r(reg::EDI),
            ebp: r(reg::EBP),
            esp: r(reg::ESP),
        };
        self.eflags = cpu.eflags;
    }

    /// The runners' resume: the registers given, the context's EFlags
    /// through what a 32-bit program may set.
    fn apply(cpu: &mut Cpu, resume: Resume) {
        if let Some([eax, ebx, ecx, edx, esi, edi]) = resume.regs {
            for (i, v) in [(reg::EAX, eax), (reg::EBX, ebx), (reg::ECX, ecx), (reg::EDX, edx), (reg::ESI, esi), (reg::EDI, edi)] {
                cpu.gpr[i] = v.into();
            }
        }
        if let Some(eflags) = resume.eflags {
            cpu.eflags = memory::merge_eflags(cpu.eflags, eflags, memory::USER_EFLAGS_32);
        }
        cpu.gpr[reg::ESP] = resume.esp.into();
        cpu.gpr[reg::EBP] = resume.ebp.into();
        cpu.rip = resume.eip.into();
    }

    /// A stop of the interpreter raised as the kernels raise it, the
    /// dispatcher run; false when the process ended.
    fn raise(&mut self, cpu: &mut Cpu, vector: u8) -> bool {
        cpu.eflags &= !memory::EFLAGS_TF;
        let (code, params) = abi32::exception_for(vector, 0, 0);
        self.take(cpu);
        let r = self.regs;
        let context = Context32 {
            eax: r.eax,
            ecx: r.ecx,
            edx: r.edx,
            ebx: r.ebx,
            esp: r.esp,
            ebp: r.ebp,
            esi: r.esi,
            edi: r.edi,
            eip: cpu.rip as u32,
            eflags: cpu.eflags,
            cs: abi32::CODE_SELECTOR,
            ss: abi32::DATA_SELECTOR,
        };
        let (base, frame) = abi32::dispatch_frame(code, cpu.rip as u32, &params, &context);
        self.write_bytes(base, &frame).unwrap();
        self.resume = Some(Resume { eip: DISPATCHER, esp: base, ebp: r.ebp, regs: None, eflags: None });
        self.dispatch(cpu)
    }

    /// The thread in the dispatcher until it goes on elsewhere (applied
    /// to `cpu`); false when the process ended.
    fn dispatch(&mut self, cpu: &mut Cpu) -> bool {
        for _ in 0..1000 {
            let resume = self.resume.take().expect("the thread goes on");
            if resume.eip != DISPATCHER {
                Self::apply(cpu, resume);
                return true;
            }
            self.regs.esp = resume.esp;
            let (record, context) = (self.read_u32(resume.esp + 4).unwrap(), self.read_u32(resume.esp + 8).unwrap());
            let handlers = self.handlers.clone();
            let outcome = eh::dispatcher_with(self, record, context, &handlers);
            if let Some(code) = outcome.exit_code {
                self.lines.push(format!("{} exit: 0x{code:X}", self.name));
                return false;
            }
        }
        panic!("the dispatch goes on and on");
    }

    /// The code buffer runs until it jumps to `landing3`, which prints
    /// the flags it was given and ends the process.
    fn run(&mut self, cpu: &mut Cpu) {
        for _ in 0..1000 {
            if cpu.rip == u64::from(LANDING3) {
                let flags = self.read_u32(cpu.gpr[reg::ESP] as u32 + 4).unwrap();
                let line = format!("{} landed eflags 0x{flags:X} steps {}", self.name, self.steps);
                self.lines.push(line);
                self.lines.push(format!("{} exit: 0x0", self.name));
                return;
            }
            match cpu.step(self) {
                Ok(()) => {}
                Err(exit) => match abi32::stop_for(exit) {
                    Stop::Raise { vector, at_int: false } => {
                        if !self.raise(cpu, vector) {
                            return;
                        }
                    }
                    other => panic!("{exit:?}: {other:?}"),
                },
            }
        }
        panic!("the code runs on and on");
    }

    /// The probe's `continue3`: NtContinue of a CONTEXT_CONTROL context at
    /// the code buffer with `eflags`.
    fn nt_continue(&mut self, cpu: &mut Cpu, eflags: u32) {
        let mut context = vec![0u8; eh::CONTEXT_SIZE as usize];
        for (at, v) in [(0u32, 0x0001_0001u32), (eh::CTX_EIP, CODE3), (eh::CTX_ESP, ESP - 0x1008), (eh::CTX_EFLAGS, eflags)] {
            context[at as usize..at as usize + 4].copy_from_slice(&v.to_le_bytes());
        }
        self.write_bytes(CONTEXT, &context).unwrap();
        self.take(cpu);
        let outcome = super::dispatch(&ApiContext::default(), self, "NtContinue", &[CONTEXT, 0]).unwrap();
        assert!(outcome.exit_code.is_none());
        let resume = self.resume.take().expect("it goes on at the context");
        Self::apply(cpu, resume);
    }
}

/// A thread at the probe's call: EFlags `eflags`, the stack at ESP.
fn cpu(eflags: u32) -> Cpu {
    let mut cpu = Cpu::new();
    cpu.gpr[reg::ESP] = ESP.into();
    cpu.eflags = eflags;
    cpu
}

/// Windows' lines of a case, what is left out (see the module) taken off.
fn windows(name: &str) -> Vec<String> {
    let prefix = format!("{name} ");
    WINDOWS
        .lines()
        .filter(|l| l.starts_with(&prefix))
        .map(|l| {
            let l = l.split(" cflags ").next().unwrap().to_string();
            match l.split_once(" eflags 0x") {
                Some((head, hex)) if l.contains(" veh: ") => {
                    format!("{head} eflags 0x{:X}", u32::from_str_radix(hex, 16).unwrap() & !0x1_0000)
                }
                _ => l,
            }
        })
        .collect()
}

/// The thread's flags where the probe's case began on Windows (what its
/// C code left in them; RF aside).
fn flags_before(name: &str) -> u32 {
    let first = windows(name).into_iter().find(|l| l.contains(" eflags ")).unwrap();
    let hex = first.rsplit("eflags 0x").next().unwrap();
    u32::from_str_radix(hex, 16).unwrap()
}

#[test]
fn nt_continue_sets_the_flags_a_32_bit_program_may_set() {
    let cases = ["ed7", "40202", "200202", "4202", "3202", "10202", "20202", "180202", "3", "0", "fffffeff"];
    for hex in cases {
        let name = format!("r3_fl_{hex}");
        let mut t = Stepper::new(&name, &land());
        let mut cpu = cpu(0x202);
        t.nt_continue(&mut cpu, u32::from_str_radix(hex, 16).unwrap());
        t.run(&mut cpu);
        assert_eq!(t.lines, windows(&name), "{name}");
    }
}

#[test]
fn a_handler_continuing_sets_the_flags_of_its_context() {
    let name = "r3_veh_fl";
    let mut code = vec![0x0F, 0x0B];
    code.extend(land());
    let mut t = Stepper::new(name, &code);
    t.veh_or = 0xCD5 | 0x40000;
    let mut cpu = cpu(flags_before(name));
    cpu.rip = CODE3.into();
    t.run(&mut cpu);
    assert_eq!(t.lines, windows(name));
}

#[test]
fn the_trap_flag_from_nt_continue_steps_one_instruction_at_a_time() {
    let name = "r3_step_ntc";
    // nop; mov eax, 1; add eax, eax; nop; LAND
    let mut code = vec![0x90, 0xB8, 1, 0, 0, 0, 0x01, 0xC0, 0x90];
    code.extend(land());
    let mut t = Stepper::new(name, &code);
    let mut cpu = cpu(0x202);
    t.nt_continue(&mut cpu, 0x302);
    t.run(&mut cpu);
    // Each step after the instruction, the context's trap flag off; a
    // handler setting it again steps the next one; clearing it runs on.
    assert_eq!(t.lines, windows(name));
}

#[test]
fn the_trap_flag_from_a_handler_going_on_past_an_instruction_steps_the_next() {
    let name = "r3_step_ud2";
    let mut code = vec![0x0F, 0x0B, 0x90, 0x90, 0x90, 0x90];
    code.extend(land());
    let mut t = Stepper::new(name, &code);
    t.veh_or = memory::EFLAGS_TF;
    let mut cpu = cpu(flags_before(name));
    cpu.rip = CODE3.into();
    t.run(&mut cpu);
    assert_eq!(t.lines, windows(name));
}

#[test]
fn the_trap_flag_set_by_popf_steps_the_instruction_after_the_next() {
    let name = "r3_step_popf";
    // pushf; or dword [esp], 0x100; popf; nop x4; LAND
    let mut code = vec![0x9C, 0x81, 0x0C, 0x24, 0x00, 0x01, 0x00, 0x00, 0x9D, 0x90, 0x90, 0x90, 0x90];
    code.extend(land());
    let mut t = Stepper::new(name, &code);
    let mut cpu = cpu(flags_before(name));
    cpu.rip = CODE3.into();
    t.run(&mut cpu);
    assert_eq!(t.lines, windows(name));
}

/// The same round in a 64-bit process (`rtl1445-round3-x64-windows.txt`,
/// Server 2025, the same on 2022): NtContinue sets the arithmetic flags,
/// TF, DF and ID, not NT or AC either; IF stays. As the x64 runners take a
/// context's flags: the interpreter's (`x86guest::set_cpu_registers`,
/// the x86_64 kernel's the same mask) and Unicorn's (merged into the
/// thread's, which have IF).
#[test]
fn a_64_bit_context_sets_the_flags_an_x64_program_may_set() {
    let windows64 = include_str!("testdata/rtl1445-round3-x64-windows.txt");
    let mut seen = 0;
    for line in windows64.lines().filter(|l| l.starts_with("r3_fl_") && l.contains(" landed ")) {
        let hex = line["r3_fl_".len()..].split(' ').next().unwrap();
        let given = u32::from_str_radix(hex, 16).unwrap();
        let landed = u32::from_str_radix(line.split("eflags 0x").nth(1).unwrap().split(' ').next().unwrap(), 16).unwrap();
        let mut cpu = Cpu::new();
        cpu.mode = x86emu::Mode::Long64;
        let full = FullRegisters { eflags: given.into(), ..Default::default() };
        crate::kernel::x86guest::set_cpu_registers(&mut cpu, &full, true);
        assert_eq!(cpu.eflags, landed, "{line}");
        assert_eq!(memory::merge_eflags(0x202, given, memory::USER_EFLAGS_64), landed, "{line}");
        seen += 1;
    }
    assert_eq!(seen, 11);
    // A handler's continue of a context with AC added: AC dropped too.
    let veh = windows64.lines().find(|l| l.starts_with("r3_veh_fl landed")).unwrap();
    assert_eq!(veh, format!("r3_veh_fl landed eflags 0x{:X} steps 0", memory::merge_eflags(0x202, 0x202 | 0xCD5 | 0x40000, memory::USER_EFLAGS_64)));
}

/// The probe's `r3_uef`/`r3_uef_default`: RaiseException in two nested
/// `__try`/`__finally` (raw frames here, h_inner the chain's head).
fn run_uef(name: &str, filter: u64) -> Vec<String> {
    let mut t = Stepper::new(name, &[]);
    t.handlers.filter = filter;
    let (inner, outer) = (TOP - 0x200, TOP - 0x100);
    for (frame, next, handler) in [(outer, u32::MAX, OUTER), (inner, outer, INNER)] {
        t.write_u32(frame, next).unwrap();
        t.write_u32(frame + 4, handler).unwrap();
    }
    t.write_u32(TIB, inner).unwrap();
    t.write_u32(ESP, 0x0040_2400).unwrap();
    eh::raise(&mut t, CODE + 2, 0, &[], 4);
    let mut cpu = cpu(0x202);
    assert!(!t.dispatch(&mut cpu), "the process ends");
    t.lines
}

#[test]
fn after_the_top_level_filter_the_frames_are_unwound_before_the_process_ends() {
    assert_eq!(run_uef("r3_uef", UEF), windows("r3_uef"));
    // No filter set: kernel32's own (no error box) decides the same.
    assert_eq!(run_uef("r3_uef_default", 0), windows("r3_uef_default"));
}
