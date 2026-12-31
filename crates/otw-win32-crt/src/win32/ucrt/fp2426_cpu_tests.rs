//! What an ARM64 program's own arithmetic gives after it called a
//! floating-point control function (#2426), on the runner's processor:
//! the `fpround` lines of testdata/fp2426-windows-arm64.txt, and the
//! exceptions the arithmetic raised as `_statusfp` tells them (the
//! `fpstatus` lines).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fp2385_tests::{after, arguments, hex, lines};
use super::fp2426_tests::{Thread, ARM64};
use crate::win32::ApiContext;
use unicorn_engine::{unicorn_const::{Arch, Mode}, Prot, RegisterARM64 as Reg, Unicorn};

const CODE: u64 = 0x1000;

/// `d2 = d0 / d1; d3 = d0 * d1; d4 = d0 + d1`, one of them run.
const DIVIDE: u32 = 0x1E61_1802;
const MULTIPLY: u32 = 0x1E61_0803;
const ADD: u32 = 0x1E61_2804;

/// A processor as a thread starts.
fn processor() -> Unicorn<'static, ()> {
    let mut cpu = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    cpu.reg_write(Reg::CPACR_EL1, 3 << 20).unwrap();
    cpu.mem_map(CODE, 0x1000, Prot::ALL).unwrap();
    for register in [Reg::FPCR, Reg::FPSR] {
        assert_eq!(cpu.reg_read(register).unwrap(), 0);
    }
    cpu
}

/// `name(args)` called by the program: FPCR and FPSR given and taken
/// back as the kernels do.
fn call(cpu: &mut Unicorn<'static, ()>, name: &str, args: &[u64]) -> u32 {
    let mut thread = Thread::new(cpu.reg_read(Reg::FPCR).unwrap() as u32, cpu.reg_read(Reg::FPSR).unwrap() as u32);
    let value = super::call(&ApiContext::default(), &mut thread, name, args).unwrap().value;
    if thread.set > 0 {
        cpu.reg_write(Reg::FPCR, thread.registers.fpcr.into()).unwrap();
        cpu.reg_write(Reg::FPSR, thread.registers.fpsr.into()).unwrap();
    }
    value
}

fn arithmetic(cpu: &mut Unicorn<'static, ()>, instruction: u32, a: u64, b: u64) -> u64 {
    cpu.mem_write(CODE, &instruction.to_le_bytes()).unwrap();
    cpu.reg_write(Reg::D0, a).unwrap();
    cpu.reg_write(Reg::D1, b).unwrap();
    cpu.emu_start(CODE, CODE + 4, 0, 0).unwrap();
    // (The register the instruction names.)
    cpu.reg_read([Reg::D2, Reg::D3, Reg::D4][(instruction & 0x1F) as usize - 2]).unwrap()
}

#[test]
fn an_arm64_program_s_arithmetic_rounds_and_flushes_as_it_asked() {
    let mut replayed = 0;
    for (_, _, what, answer) in lines(ARM64).into_iter().filter(|line| line.0 == "fpround") {
        let mut cpu = processor();
        let args: Vec<u64> = arguments(what).iter().map(|a| hex(a).into()).collect();
        call(&mut cpu, what.split('(').next().unwrap(), &args);
        let got = if answer.starts_with("1/3") {
            let quotient = |cpu: &mut Unicorn<'static, ()>, one: f64| arithmetic(cpu, DIVIDE, one.to_bits(), 3.0f64.to_bits());
            format!("1/3={:016x} -1/3={:016x}", quotient(&mut cpu, 1.0), quotient(&mut cpu, -1.0))
        } else {
            let half = arithmetic(&mut cpu, DIVIDE, 0x0010_0000_0000_0000, 2.0f64.to_bits());
            let product = arithmetic(&mut cpu, MULTIPLY, 1, 0x43B0_0000_0000_0000);
            format!("min/2={half:016x} denormal*2^60={product:016x}")
        };
        assert_eq!(got, answer, "{what}");
        replayed += 1;
    }
    assert_eq!(replayed, 10);
}

#[test]
fn an_arm64_program_s_arithmetic_raises_what_statusfp_tells() {
    let (one, largest, least) = (1.0f64.to_bits(), f64::MAX.to_bits(), f64::MIN_POSITIVE.to_bits());
    for (_, _, what, answer) in lines(ARM64).into_iter().filter(|line| line.0 == "fpstatus") {
        let (instruction, a, b) = match what.split(" with ").next().unwrap() {
            "inexact" => (DIVIDE, one, 3.0f64.to_bits()),
            "division by zero" => (DIVIDE, one, 0),
            "invalid" => (DIVIDE, 0, 0),
            "overflow" => (MULTIPLY, largest, largest),
            "underflow" => (MULTIPLY, least, least),
            "denormal operand" => (ADD, 1, one),
            _ => continue,
        };
        let mut cpu = processor();
        cpu.reg_write(Reg::FPCR, after(what, "fpcr=").unwrap().into()).unwrap();
        arithmetic(&mut cpu, instruction, a, b);
        assert_eq!(cpu.reg_read(Reg::FPSR).unwrap(), u64::from(after(answer, "fpsr=").unwrap()), "{what}");
        assert_eq!(call(&mut cpu, "_statusfp", &[]), after(answer, "_statusfp=").unwrap(), "{what}");
        assert_eq!(call(&mut cpu, "_clearfp", &[]), after(answer, "_clearfp=").unwrap(), "{what}");
        assert_eq!(call(&mut cpu, "_statusfp", &[]), 0, "{what}");
    }
}
