//! What Windows printed for the trapping instructions (trap2301.c),
//! against what the x86_64 kernel makes of its CPU's exceptions and what
//! the interpreter's stops become (the ARM64 kernel's x86 threads). The
//! Unicorn runner's part is in `cpu/trap_step_tests.rs`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::abi32::Stop;
use crate::x86emu::{reg, Access, Cpu, Exit, Fault, Memory, Mode};

/// The trapping instructions by the probe's names, and the EAX each ran
/// with.
pub(crate) const TRAPS: [(&str, &[u8], u64); 7] = [
    ("cc", &[0xCC], 0x10),
    ("cd03", &[0xCD, 0x03], 0x10),
    ("f1", &[0xF1], 0x10),
    ("cd01", &[0xCD, 0x01], 0x10),
    ("cd2c", &[0xCD, 0x2C], 0x10),
    ("cd2d", &[0xCD, 0x2D], 0x10),
    ("cd2d-1", &[0xCD, 0x2D], 1),
];

/// `pushf; or dword [esp], 0x100; popf`, the same bytes in both widths.
pub(crate) const SET_TF: [u8; 9] = [0x9C, 0x81, 0x0C, 0x24, 0, 1, 0, 0, 0x9D];

/// What Windows' handler saw for `name`, each line after its "veh N: ".
pub(crate) fn kept(x64: bool, name: &str) -> Vec<String> {
    let mut here = false;
    let mut lines = Vec::new();
    for line in include_str!("testdata/trap2301-windows.txt").lines() {
        match line {
            "[x86]" => here = !x64,
            "[x64]" => here = x64,
            _ if !here => {}
            _ => lines.extend(line.strip_prefix(name).and_then(|rest| rest.strip_prefix(" veh ")).and_then(|rest| rest.split_once(": ")).map(|(_, seen)| seen.into())),
        }
    }
    lines
}

/// An exception as the probe prints it, with the code at `base`.
pub(crate) fn line(raised: &Raised, base: u64, tf: bool, x64: bool) -> String {
    let from = |at: u64| at as i64 - base as i64;
    let mut line = format!("code {:X} flags 0 addr {:+} pc {:+} params {}", raised.code, from(raised.address), from(raised.pc), raised.params.len());
    for param in &raised.params {
        line += &format!(" p {:X}", if x64 { *param } else { *param & 0xFFFF_FFFF });
    }
    line + if tf { " tf 1" } else { " tf 0" }
}

fn has_tf(eflags: u64) -> bool {
    eflags & u64::from(EFLAGS_TF) != 0
}

const AT: u64 = 0x0040_1000;

/// How an x86_64 CPU delivers each of [`TRAPS`] at [`AT`]: vector, error
/// code and program counter (the gates but 3's closed to programs).
fn delivered(name: &str) -> (u8, u64, u64) {
    match name {
        "cc" => (3, 0, AT + 1),
        "cd03" => (3, 0, AT + 2),
        "f1" => (1, 0, AT + 1),
        "cd01" => (13, 1 << 3 | 2, AT),
        "cd2c" => (13, 0x2C << 3 | 2, AT),
        _ => (13, 0x2D << 3 | 2, AT),
    }
}

#[test]
fn the_kernels_cpu_exceptions_are_what_windows_raises() {
    for x64 in [false, true] {
        for (name, _, ax) in TRAPS {
            let (vector, error, pc) = delivered(name);
            // (What a page fault left in CR2 is not looked at.)
            let trap = cpu_exception(vector, error, 0xDEAD_0000, pc, ax, x64);
            for (section, flags) in [("across", 0x202), ("popf", 0x302)] {
                let seen = match &trap {
                    Trap::Raise(raised) => vec![line(raised, AT, has_tf(context_eflags(raised.code, flags, x64)), x64)],
                    Trap::GoOn(pc) => {
                        assert_eq!((name, x64, *pc), ("cd2d-1", true, AT + 3));
                        Vec::new()
                    }
                };
                let mut windows = kept(x64, &format!("{section} {name}"));
                // (popf's second line, the step after the handler, is the runner's to show.)
                windows.truncate(1);
                if section == "across" || name != "cd2d-1" {
                    assert_eq!(seen, windows, "{section} {name}, x64 {x64}");
                }
            }
        }
    }
}

#[test]
fn the_debuggers_services_are_no_exception_to_an_x64_program_only() {
    for service in 0..8 {
        // (The service is EAX, whatever RAX's upper half.)
        let x64 = software_interrupt(0x2D, AT + 2, 0x7_0000_0000 | service, true);
        let x86 = software_interrupt(0x2D, AT + 2, service, false);
        assert_eq!(x86, Trap::Raise(Raised { code: STATUS_BREAKPOINT, address: AT + 3, pc: AT + 2, params: vec![service] }));
        assert_eq!(x64 == Trap::GoOn(AT + 3), matches!(service, 1 | 3 | 4 | 5), "service {service}");
    }
}

#[test]
fn a_real_protection_or_page_fault_is_not_taken_for_an_interrupt() {
    let raised = |vector, error| match cpu_exception(vector, error, 0x1234, AT, 0, true) {
        Trap::Raise(raised) => raised,
        other => panic!("{other:?}"),
    };
    // `cli` (error 0), a bad selector's (its low bits not the gate's).
    for error in [0, 0x18, 0x2D << 3 | 4] {
        assert_eq!(raised(vector::PROTECTION, error), Raised { code: 0xC000_0005, address: AT, pc: AT, params: vec![0, u64::MAX] });
    }
    // A write's page fault has the same bit in its error code.
    assert_eq!(raised(vector::PAGE, 2), Raised { code: 0xC000_0005, address: AT, pc: AT, params: vec![1, 0x1234] });
}

#[test]
fn a_32_bit_programs_addresses_stay_in_32_bits() {
    let Trap::Raise(raised) = software_interrupt(3, 0, 0, false) else { panic!() };
    assert_eq!((raised.address, raised.pc), (0xFFFF_FFFF, 0xFFFF_FFFF));
}

/// The code's page and the stack's, for the interpreter.
struct Flat(Vec<u8>);

impl Memory for Flat {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let at = (address - AT) as usize;
        buf.copy_from_slice(&self.0[at..at + buf.len()]);
        Ok(())
    }

    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        let at = (address - AT) as usize;
        self.0[at..at + data.len()].copy_from_slice(data);
        Ok(())
    }

    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        self.read(address, buf).map(|()| buf.len()).map_err(|_: Fault| Fault { address, access: Access::Execute })
    }
}

/// The interpreter at `code` (at [`AT`]) until it stops, and what the
/// ARM64 kernel makes of that; the thread's flags then.
fn interpreted(code: &[u8], ax: u64, x64: bool) -> (Trap, u64) {
    let mut memory = Flat(vec![0x90; 0x2000]);
    memory.0[..code.len()].copy_from_slice(code);
    let mut cpu = Cpu::new();
    if x64 {
        cpu.mode = Mode::Long64;
    }
    cpu.rip = AT;
    cpu.gpr[reg::ESP] = AT + 0x1800;
    cpu.gpr[reg::EAX] = ax;
    let exit: Exit = (0..20).find_map(|_| cpu.step(&mut memory).err()).expect("it stops");
    let stop = if x64 { crate::abi64::stop_for(exit) } else { crate::abi32::stop_for(exit) };
    let trap = match stop {
        Stop::Software(n) => software_interrupt(n, cpu.rip, cpu.gpr[reg::EAX], x64),
        Stop::Raise(vector) => cpu_exception(vector, 0, 0, cpu.rip, 0, x64),
        other => panic!("{other:?}"),
    };
    (trap, cpu.eflags.into())
}

#[test]
fn the_interpreters_traps_are_what_windows_raises() {
    for x64 in [false, true] {
        for (name, code, ax) in TRAPS {
            for (section, before) in [("across", &[][..]), ("popf", &SET_TF[..])] {
                let base = AT + before.len() as u64;
                let (trap, eflags) = interpreted(&[before, code].concat(), ax, x64);
                let seen = match trap {
                    Trap::Raise(raised) => vec![line(&raised, base, has_tf(context_eflags(raised.code, eflags, x64)), x64)],
                    Trap::GoOn(pc) => {
                        assert_eq!((name, x64, pc), ("cd2d-1", true, base + 3));
                        Vec::new()
                    }
                };
                let mut windows = kept(x64, &format!("{section} {name}"));
                windows.truncate(1);
                if section == "across" || name != "cd2d-1" {
                    assert_eq!(seen, windows, "{section} {name}, x64 {x64}");
                }
            }
        }
    }
}

#[test]
fn the_interpreters_step_after_popf_is_after_the_next_instruction() {
    // An operand that ends in the bytes of `int 1` is no `int 1`.
    for (name, code) in [("popf nops", &[0x90][..]), ("popf mov", &[0xB8, 0, 0, 0xCD, 0x01])] {
        for x64 in [false, true] {
            let (trap, eflags) = interpreted(&[&SET_TF[..], code].concat(), 0, x64);
            let Trap::Raise(raised) = trap else { panic!("{name}") };
            let seen = line(&raised, AT + SET_TF.len() as u64, has_tf(context_eflags(raised.code, eflags, x64)), x64);
            assert_eq!(Some(&seen), kept(x64, name).first(), "{name}, x64 {x64}");
        }
    }
}
