//! `rtl1445.c` round 3 in a 64-bit process (#2619, #1562), replayed
//! end-to-end against what Windows Server 2025 printed
//! (`testdata/rtl1445-round3-x64-windows.txt`): EFlags through 64-bit
//! `NtContinue` of a `CONTEXT_CONTROL` context (`r3_fl_*`), through a
//! vectored handler's `EXCEPTION_CONTINUE_EXECUTION` (`r3_veh_fl`), and
//! the trap flag's single steps set by `NtContinue` (`r3_step_ntc`), by a
//! handler going on past `ud2` (`r3_step_ud2`), and by `popfq`
//! (`r3_step_popf`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::abi32::{self, Stop};
use crate::kernel::abi64;
use crate::kernel::memory::{self, FullRegisters};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::kernel::traps;
use crate::kernel::x86emu::{self, reg, Cpu, Mode};
use crate::kernel::x86guest;

const WINDOWS: &str = include_str!("../testdata/rtl1445-round3-x64-windows.txt");
const TIB: u32 = 0x7FFD_E000;
const TOP: u64 = 0x0E00_0000;
const BOTTOM: u64 = TOP - 0x10_0000;
const RSP: u64 = TOP - 0x1000;
const CODE3: u64 = 0x0050_0000;
const LANDING3: u64 = 0x0040_1000;
const VEH: u64 = 0x0041_5000;
const VCH: u64 = 0x0041_6000;
const CONTEXT: u64 = 0x06_0000_0000;

struct Stepper64 {
    low: std::collections::BTreeMap<u32, u8>,
    high: std::collections::BTreeMap<u64, u8>,
    regs: FullRegisters,
    resumed: Option<FullRegisters>,
    name: String,
    lines: Vec<String>,
    steps: u32,
    veh_or: u32,
}

impl GuestMemory for Stepper64 {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        (va >= 0x1_0000).then(|| (0..len as u32).map(|i| self.low.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        if va < 0x1_0000 {
            return None;
        }
        for (i, &b) in bytes.iter().enumerate() {
            self.low.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        if let Ok(low) = u32::try_from(va) {
            return self.read_bytes(low, len);
        }
        Some((0..len as u64).map(|i| self.high.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        if let Ok(low) = u32::try_from(va) {
            return self.write_bytes(low, bytes);
        }
        for (i, &b) in bytes.iter().enumerate() {
            self.high.insert(va + i as u64, b);
        }
        Some(())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_tib(&self) -> u32 {
        TIB
    }
    fn current_thread(&self) -> u32 {
        0x2619_1445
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
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed = Some(registers);
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let pointers = args[0];
        let (record, context) = (self.read_u64_at(pointers)?, self.read_u64_at(pointers + 8)?);
        let (code, flags) = (self.read_u32_at(record)?, self.read_u32_at(record + 4)?);
        let off = |a: u64| a.wrapping_sub(CODE3);
        let name = self.name.clone();
        Some(match func {
            VEH if code == 0xC000_001D => {
                let (rip, eflags) = (self.read_u64_at(context + 0xF8)?, self.read_u32_at(context + 0x44)?);
                let addr = self.read_u64_at(record + 0x10)?;
                self.lines.push(format!("{name} veh: code 0x{code:08X} addr +0x{:X} ip +0x{:X} eflags 0x{eflags:X}", off(addr), off(rip)));
                self.write_u64_at(context + 0xF8, rip + 2)?;
                self.write_u32_at(context + 0x44, eflags | self.veh_or)?;
                eh::EXCEPTION_CONTINUE_EXECUTION as u32 as u64
            }
            VEH if code == 0x8000_0004 => {
                self.steps += 1;
                let n = self.steps;
                let (rip, eflags) = (self.read_u64_at(context + 0xF8)?, self.read_u32_at(context + 0x44)?);
                let (cflags, dr6) = (self.read_u32_at(context + 0x30)?, self.read_u64_at(context + 0x68)?);
                let (params, addr) = (self.read_u32_at(record + 0x18)?, self.read_u64_at(record + 0x10)?);
                self.lines.push(format!(
                    "{name} step {n}: code 0x{code:08X} flags 0x{flags:X} n {params} addr +0x{:X} ip +0x{:X} eflags 0x{eflags:X} cflags 0x{cflags:X} dr6 0x{dr6:X}",
                    off(addr),
                    off(rip)
                ));
                assert!(n <= 10, "steps on and on");
                let eflags = if n < 3 { eflags | memory::EFLAGS_TF } else { eflags & !memory::EFLAGS_TF };
                self.write_u32_at(context + 0x44, eflags)?;
                eh::EXCEPTION_CONTINUE_EXECUTION as u32 as u64
            }
            VEH | VCH => {
                let who = if func == VEH { "veh" } else { "vch" };
                self.lines.push(format!("{name} {who}: code 0x{code:08X} flags 0x{flags:X}"));
                0
            }
            _ => panic!("{func:#x}"),
        })
    }
}

impl x86emu::Memory for Stepper64 {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), x86emu::Fault> {
        let bytes = GuestMemory::read_bytes_at(self, address, buf.len()).ok_or(x86emu::Fault { address, access: x86emu::Access::Read })?;
        buf.copy_from_slice(&bytes);
        Ok(())
    }
    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), x86emu::Fault> {
        GuestMemory::write_bytes_at(self, address, data).ok_or(x86emu::Fault { address, access: x86emu::Access::Write })
    }
    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, x86emu::Fault> {
        x86emu::Memory::read(self, address, buf).map(|()| buf.len())
    }
}

/// The x64 probe's `put_land`: pushfq; pop rax; mov rcx, rax; mov rax,
/// landing3; jmp rax.
fn land64() -> Vec<u8> {
    let mut code = vec![0x9C, 0x58, 0x48, 0x89, 0xC1, 0x48, 0xB8];
    code.extend_from_slice(&LANDING3.to_le_bytes());
    code.extend_from_slice(&[0xFF, 0xE0]);
    code
}

fn cpu64(eflags: u32) -> Cpu {
    let mut cpu = Cpu::new();
    cpu.mode = Mode::Long64;
    cpu.gpr[reg::ESP] = RSP;
    cpu.eflags = eflags;
    cpu
}

impl Stepper64 {
    fn new(name: &str, code: &[u8]) -> (ApiContext, Self) {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.nt.vectored = vec![(1, VEH)];
            shared.nt.continue_handlers = vec![(1, VCH)];
        }
        let mut t = Stepper64 {
            low: Default::default(),
            high: Default::default(),
            regs: FullRegisters { eflags: 0x202, ..Default::default() },
            resumed: None,
            name: name.to_string(),
            lines: Vec::new(),
            steps: 0,
            veh_or: 0,
        };
        t.regs.gpr[4] = RSP;
        t.write_u64(TIB + 8, TOP).unwrap();
        t.write_u64(TIB + 0x10, BOTTOM).unwrap();
        t.write_bytes_at(CODE3, code).unwrap();
        (ctx, t)
    }

    fn nt_continue(&mut self, ctx: &ApiContext, cpu: &mut Cpu, eflags: u32) {
        self.regs = x86guest::cpu_registers(cpu);
        let mut context = vec![0u8; context64::CONTEXT_SIZE as usize];
        context[0x30..0x34].copy_from_slice(&0x0010_0001u32.to_le_bytes());
        context[0x44..0x48].copy_from_slice(&eflags.to_le_bytes());
        context[0x98..0xA0].copy_from_slice(&(RSP - 0x1008).to_le_bytes());
        context[0xF8..0x100].copy_from_slice(&CODE3.to_le_bytes());
        self.write_bytes_at(CONTEXT, &context).unwrap();
        let outcome = SystemCalls::call(ctx, self, "ntdll.dll", &ImportName::ByName("NtContinue".into()), &Args::new(vec![CONTEXT, 0], true), 0)
            .expect("64-bit NtContinue is handled");
        assert!(outcome.exit_code.is_none());
        let resumed = self.resumed.take().expect("it goes on at the context");
        x86guest::set_cpu_registers(cpu, &resumed, true);
    }

    fn raise(&mut self, ctx: &ApiContext, cpu: &mut Cpu, vector: u8) -> bool {
        let stopped_with = u64::from(cpu.eflags);
        cpu.eflags = traps::handler_eflags(stopped_with) as u32;
        let (code, params) = abi32::exception_for(vector, 0, 0);
        let params: Vec<u64> = params.into_iter().map(u64::from).collect();
        let mut full = x86guest::cpu_registers(cpu);
        full.eflags = traps::context_eflags(code, stopped_with, true);
        let (rsp, record, context, frame) = abi64::dispatch_frame(code, cpu.rip, &params, &full);
        self.write_bytes_at(rsp, &frame).unwrap();
        self.regs = full;
        self.regs.gpr[4] = rsp;
        let outcome = call(ctx, self, "OTW_DispatchException64", &[record, context]).unwrap();
        if let Some(exit) = outcome.exit_code {
            self.lines.push(format!("{} exit: 0x{exit:X}", self.name));
            return false;
        }
        let resumed = self.resumed.take().expect("it goes on");
        x86guest::set_cpu_registers(cpu, &resumed, true);
        true
    }

    fn run(&mut self, ctx: &ApiContext, cpu: &mut Cpu) {
        for _ in 0..1000 {
            if cpu.rip == LANDING3 {
                let flags = cpu.gpr[reg::ECX] as u32;
                self.lines.push(format!("{} landed eflags 0x{flags:X} steps {}", self.name, self.steps));
                self.lines.push(format!("{} exit: 0x0", self.name));
                return;
            }
            match cpu.step(self) {
                Ok(()) => {}
                Err(exit) => match abi64::stop_for(exit) {
                    Stop::Raise(vector) => {
                        if !self.raise(ctx, cpu, vector) {
                            return;
                        }
                    }
                    other => panic!("{exit:?}: {other:?}"),
                },
            }
        }
        panic!("the code runs on and on");
    }
}

fn windows(name: &str) -> Vec<String> {
    let prefix = format!("{name} ");
    WINDOWS.lines().filter(|l| l.starts_with(&prefix)).map(String::from).collect()
}

fn flags_before(name: &str) -> u32 {
    let first = windows(name).into_iter().find(|l| l.contains(" eflags ")).unwrap();
    let hex = first.rsplit("eflags 0x").next().unwrap().split(' ').next().unwrap();
    u32::from_str_radix(hex, 16).unwrap() & !0x1_0000
}

#[test]
fn nt_continue_sets_the_flags_a_64_bit_program_may_set() {
    let cases = ["ed7", "40202", "200202", "4202", "3202", "10202", "20202", "180202", "3", "0", "fffffeff"];
    for hex in cases {
        let name = format!("r3_fl_{hex}");
        let (ctx, mut t) = Stepper64::new(&name, &land64());
        let mut cpu = cpu64(0x202);
        t.nt_continue(&ctx, &mut cpu, u32::from_str_radix(hex, 16).unwrap());
        t.run(&ctx, &mut cpu);
        assert_eq!(t.lines, windows(&name), "{name}");
    }
}

#[test]
fn the_trap_flag_from_a_64_bit_nt_continue_steps_one_instruction_at_a_time() {
    let name = "r3_step_ntc";
    // nop; mov eax, 1; add eax, eax; nop; LAND
    let mut code = vec![0x90, 0xB8, 1, 0, 0, 0, 0x01, 0xC0, 0x90];
    code.extend(land64());
    let (ctx, mut t) = Stepper64::new(name, &code);
    let mut cpu = cpu64(0x202);
    t.nt_continue(&ctx, &mut cpu, 0x302);
    t.run(&ctx, &mut cpu);
    assert_eq!(t.lines, windows(name));
}

#[test]
fn a_64_bit_handler_and_popfq_step_and_set_flags_as_windows_does() {
    for (name, veh_or, code_head) in [
        ("r3_veh_fl", 0xCD5 | 0x4_0000, vec![0x0F, 0x0B]),
        ("r3_step_ud2", memory::EFLAGS_TF, vec![0x0F, 0x0B, 0x90, 0x90, 0x90, 0x90]),
        // pushfq; or dword [rsp], 0x100; popfq; nop x4
        ("r3_step_popf", 0, vec![0x9C, 0x81, 0x0C, 0x24, 0x00, 0x01, 0x00, 0x00, 0x9D, 0x90, 0x90, 0x90, 0x90]),
    ] {
        let mut code = code_head;
        code.extend(land64());
        let (ctx, mut t) = Stepper64::new(name, &code);
        t.veh_or = veh_or;
        let mut cpu = cpu64(flags_before(name));
        cpu.rip = CODE3;
        t.run(&ctx, &mut cpu);
        assert_eq!(t.lines, windows(name), "{name}");
    }
}
