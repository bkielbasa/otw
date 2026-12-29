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
fn handlers_run_with_the_direction_flag_clear_and_the_context_has_it() {
    // cont2348.c, "cc 602 unchanged veh: code 80000003 ... handler-flags
    // 246 context-flags 602".
    let (mut x64, mut lines) = (false, 0);
    for text in include_str!("testdata/cont2348-windows.txt").lines() {
        x64 = (x64 || text == "[x64]") && text != "[x86]";
        let word = |name: &str| text.split(&format!("{name} ")).nth(1).map(|rest| rest.split(' ').next().unwrap()).map(|hex| u64::from_str_radix(hex, 16).unwrap());
        let (Some(code), Some(handlers), Some(context)) = (word("code"), word("handler-flags"), word("context-flags")) else { continue };
        let before = u64::from_str_radix(text.split(' ').nth(1).unwrap(), 16).unwrap();
        let both = u64::from(EFLAGS_TF | EFLAGS_DF);
        assert_eq!(handler_eflags(before) & both, handlers & both, "{text}");
        assert_eq!(context_eflags(code as u32, before, x64), context, "{text}");
        lines += 1;
    }
    assert_eq!(lines, 10);
    assert_eq!(handler_eflags(0x1_0702), 0x202);
}

#[test]
fn a_faults_context_has_rf_set_and_a_traps_not() {
    // cont2348.c (`privileged` and `floating`) and trap2301.c (#2618):
    // every fault's context has RF (0x10000) set; traps (int3, F1, single
    // step, int 2Ch, into) have it clear.
    let mut faults = 0;
    for file in [include_str!("testdata/cont2348-privileged-windows.txt"), include_str!("testdata/cont2348-floating-windows.txt")] {
        let mut x64 = false;
        for text in file.lines() {
            x64 = (x64 || text == "[x64]") && text != "[x86]";
            let word = |name: &str| text.split(&format!("{name} ")).nth(1).map(|rest| rest.split(' ').next().unwrap()).map(|hex| u64::from_str_radix(hex, 16).unwrap());
            let (Some(code), Some(context)) = (word("code"), word("context-flags")) else { continue };
            assert_eq!(context_eflags(code as u32, 0x202, x64), context, "{text}");
            faults += 1;
        }
    }
    assert_eq!(faults, 48 + 28);
    for x64 in [false, true] {
        for fault in [0xC000_0005, 0xC000_001D, 0xC000_0094, 0xC000_0096, 0xC000_008C, 0x8000_0001, 0x8000_0002] {
            assert_ne!(context_eflags(fault, 0x202, x64) & crate::debugregs::EFLAGS_RF, 0, "{fault:#x}, x64 {x64}");
        }
        for trap in [STATUS_BREAKPOINT, STATUS_SINGLE_STEP, STATUS_ASSERTION_FAILURE, 0xC000_0095] {
            assert_eq!(context_eflags(trap, 0x1_0202, x64) & crate::debugregs::EFLAGS_RF, 0, "{trap:#x}, x64 {x64}");
        }
    }
}

/// The general protection faults by the probe's names; EAX is 0.
const FAULTS: [(&str, &[u8]); 25] = [
    ("cli-1", &[0x66, 0xFA]),
    ("cli-2", &[0x66, 0x66, 0xFA]),
    ("wbinvd-2", &[0x66, 0x66, 0x0F, 0x09]),
    ("cli", &[0xFA]),
    ("sti", &[0xFB]),
    ("hlt", &[0xF4]),
    ("in-al-imm", &[0xE4, 0x60]),
    ("in-eax-dx", &[0xED]),
    ("out-dx-al", &[0xEE]),
    ("insb", &[0x6C]),
    ("outsd", &[0x6F]),
    ("four-prefixes-cli", &[0x66, 0x2E, 0xF3, 0x67, 0xFA]),
    ("14-prefixes-cli", &[0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0xFA]),
    ("rex-cli", &[0x48, 0xFA]),
    ("wbinvd", &[0x0F, 0x09]),
    ("rdmsr", &[0x0F, 0x32]),
    ("mov-eax-cr0", &[0x0F, 0x20, 0xC0]),
    ("mov-dr7-eax", &[0x0F, 0x23, 0xF8]),
    ("lgdt", &[0x0F, 0x01, 0x10]),
    ("lmsw", &[0x0F, 0x01, 0xF0]),
    ("invlpg", &[0x0F, 0x01, 0x38]),
    ("swapgs", &[0x0F, 0x01, 0xF8]),
    ("xsetbv", &[0x0F, 0x01, 0xD1]),
    ("ltr", &[0x0F, 0x00, 0xD8]),
    ("mov-ss-0", &[0x8E, 0xD0]),
];

/// [`FAULTS`] of a program of that width, each with what Windows' handler
/// saw, as [`line`] has it for a clear trap flag.
pub(crate) fn protection_faults(x64: bool) -> Vec<(&'static str, &'static [u8], String)> {
    let kept = include_str!("testdata/cont2348-privileged-windows.txt").split(if x64 { "[x64]\n" } else { "[x86]\n" }).nth(1).unwrap();
    let kept: Vec<&str> = kept.split("\n[").next().unwrap().lines().collect();
    let faults: Vec<_> = kept
        .iter()
        .map(|text| {
            let (name, rest) = text.split_once(" veh: ").unwrap();
            let (_, code) = FAULTS.into_iter().find(|(known, _)| *known == name).unwrap();
            (name, code, format!("{} tf 0", rest.split(" handler-flags").next().unwrap()))
        })
        .collect();
    assert_eq!(faults.len(), if x64 { 25 } else { 23 });
    faults
}

#[test]
fn an_instruction_only_a_kernel_may_run_is_a_privileged_instruction() {
    for x64 in [false, true] {
        for (name, code, windows) in protection_faults(x64) {
            let raised = |error, there: usize| {
                let Trap::Raise(raised) = cpu_exception(vector::PROTECTION, error, 0, AT, 0, x64) else { panic!() };
                as_privileged(raised, vector::PROTECTION, error, x64, |at, len| {
                    assert_eq!(at, AT);
                    (len <= there).then(|| [code, &[0x90; 15]].concat()[..len].to_vec())
                })
            };
            assert_eq!(line(&raised(0, 15), AT, false, x64), windows, "{name}, x64 {x64}");
            // Code that cannot be read, or a selector's fault.
            assert_eq!(raised(0, 0).code, 0xC000_0005, "{name}");
            assert_eq!(raised(0x18, 15).code, 0xC000_0005, "{name}");
        }
    }
}

#[test]
fn a_privileged_instruction_at_the_end_of_the_last_page_is_one_too() {
    let raised = Raised { code: 0xC000_0005, address: 0x1FFE, pc: 0x1FFE, params: vec![0, u64::MAX] };
    let privileged = as_privileged(raised.clone(), vector::PROTECTION, 0, false, |_, len| (len <= 2).then(|| vec![0x0F, 0x09]));
    assert_eq!(privileged, Raised { code: STATUS_PRIVILEGED_INSTRUCTION, params: Vec::new(), ..raised.clone() });
    // Another vector's exception is not looked at.
    assert_eq!(as_privileged(raised.clone(), vector::PAGE, 0, false, |_, _| panic!()), raised);
}

#[test]
fn the_interpreters_privileged_instructions_are_too() {
    for x64 in [false, true] {
        // (The interpreter takes any selector for SS, and the CPU it is has
        // no `xsetbv`.)
        for (name, code, windows) in protection_faults(x64).into_iter().filter(|(name, ..)| !matches!(*name, "mov-ss-0" | "xsetbv")) {
            let (trap, _) = interpreted(code, 0, x64);
            let Trap::Raise(raised) = trap else { panic!("{name}") };
            let raised = as_privileged(raised, vector::PROTECTION, 0, x64, |_, len| Some([code, &[0x90; 15]].concat()[..len].to_vec()));
            assert_eq!(line(&raised, AT, false, x64), windows, "{name}, x64 {x64}");
        }
    }
}

/// The probe's floating point faults: the control word (MXCSR for `sse-`),
/// what prepares the fault, and the code from the faulting instruction on.
fn floating(name: &str) -> (u32, Vec<u8>, Vec<u8>) {
    // mov dword [esp - 0x20], n; fild dword [esp - 0x20]; fld1
    let scale = |n: i32| [&[0xC7, 0x44, 0x24, 0xE0][..], &n.to_le_bytes(), &[0xDB, 0x44, 0x24, 0xE0, 0xD9, 0xE8]].concat();
    // The same for a and b into xmm0 and xmm1.
    let operands = |a: u32, b: u32| {
        let (store_a, store_b) = ([0xC7, 0x44, 0x24, 0xE0], [0xC7, 0x44, 0x24, 0xE4]);
        let load = [0xF3, 0x0F, 0x10, 0x44, 0x24, 0xE0, 0xF3, 0x0F, 0x10, 0x4C, 0x24, 0xE4];
        [&store_a[..], &a.to_le_bytes(), &store_b, &b.to_le_bytes(), &load].concat()
    };
    let (divide, multiply) = (vec![0xF3, 0x0F, 0x5E, 0xC1], vec![0xF3, 0x0F, 0x59, 0xC1]);
    let one = 1f32.to_bits();
    match name {
        // fld1, fldz: fdivp; fwait
        "x87-zero" => (0x37B, vec![0xD9, 0xE8, 0xD9, 0xEE], vec![0xDE, 0xF9, 0x9B]),
        "x87-invalid" => (0x37E, vec![0xD9, 0xEE, 0xD9, 0xEE], vec![0xDE, 0xF9, 0x9B]),
        // fchs of nothing; a ninth fld1
        "x87-stack-under" => (0x37E, Vec::new(), vec![0xD9, 0xE0, 0x9B]),
        "x87-stack-over" => (0x37E, [0xD9, 0xE8].repeat(8), vec![0xD9, 0xE8, 0x9B]),
        // fld dword; fscale; fidiv dword
        "x87-denormal" => (0x37D, vec![0xC7, 0x44, 0x24, 0xE0, 1, 0, 0, 0], vec![0xD9, 0x44, 0x24, 0xE0, 0x9B]),
        "x87-over" => (0x377, scale(20000), vec![0xD9, 0xFD, 0x9B]),
        "x87-under" => (0x36F, scale(-20000), vec![0xD9, 0xFD, 0x9B]),
        "x87-inexact" => (0x35F, vec![0xC7, 0x44, 0x24, 0xE0, 3, 0, 0, 0, 0xD9, 0xE8], vec![0xDA, 0x74, 0x24, 0xE0, 0x9B]),
        "sse-zero" => (0x1D80, operands(one, 0), divide),
        "sse-invalid" => (0x1F00, operands(0, 0), divide),
        "sse-denormal" => (0x1E80, operands(1, one), multiply),
        "sse-over" => (0x1B80, operands(0x7F00_0000, 0x7F00_0000), multiply),
        "sse-under" => (0x1780, operands(0x0080_0000, 0x0080_0000), multiply),
        "sse-inexact" => (0x0F80, operands(one, 3f32.to_bits()), divide),
        _ => panic!("{name}"),
    }
}

#[test]
fn each_unmasked_floating_point_fault_has_its_own_code() {
    for x64 in [false, true] {
        let kept = include_str!("testdata/cont2348-floating-windows.txt").split(if x64 { "[x64]\n" } else { "[x86]\n" }).nth(1).unwrap();
        let kept: Vec<&str> = kept.split("\n[").next().unwrap().lines().collect();
        assert_eq!(kept.len(), 14);
        for text in kept {
            let (before, windows) = text.split_once(" veh: ").unwrap();
            let windows = format!("{} tf 0", windows.split(" handler-flags").next().unwrap());
            let words: Vec<&str> = before.split(' ').collect();
            let (fsw, mxcsr, name) = (words[1], words[3], words[4]);
            let (fsw, mxcsr) = (u16::from_str_radix(fsw, 16).unwrap(), u32::from_str_radix(mxcsr, 16).unwrap());
            let (control, setup, code) = floating(name);
            let x87 = name.starts_with("x87");
            let from = |vector: u8, pc: u64, full: FullRegisters| {
                let Trap::Raise(raised) = cpu_exception(vector, 0, 0, pc, 0, x64) else { panic!() };
                as_floating_point(raised, vector, x64, || full)
            };

            // The kernel's CPU: from the words Windows' context has.
            let mut full = FullRegisters { mxcsr, ..FullRegisters::default() };
            full.x87[0][..2].copy_from_slice(&(if x87 { control as u16 } else { 0x37F }).to_le_bytes());
            full.x87[0][2..4].copy_from_slice(&fsw.to_le_bytes());
            let (vector, waits) = if x87 { (vector::FLOATING_POINT, code.len() as u64 - 1) } else { (vector::SIMD, 0) };
            assert_eq!(line(&from(vector, AT + waits, full), AT, false, x64), windows, "{name}, x64 {x64}");

            // The interpreter: from the code itself.
            // mov dword [esp - 0x10], control; fninit; fldcw or ldmxcsr
            let load: &[u8] = if x87 { &[0xDB, 0xE3, 0xD9, 0x6C, 0x24, 0xF0] } else { &[0x0F, 0xAE, 0x54, 0x24, 0xF0] };
            let setup = [&[0xC7, 0x44, 0x24, 0xF0][..], &control.to_le_bytes(), load, &setup].concat();
            let mut memory = Flat(vec![0x90; 0x2000]);
            let whole = [&setup[..], &code].concat();
            memory.0[..whole.len()].copy_from_slice(&whole);
            let mut cpu = Cpu::new();
            if x64 {
                cpu.mode = Mode::Long64;
            }
            cpu.rip = AT;
            cpu.gpr[reg::ESP] = AT + 0x1800;
            let exit = (0..20).find_map(|_| cpu.step(&mut memory).err()).expect("it stops");
            assert_eq!(crate::abi32::stop_for(exit), Stop::Raise(vector), "{name}, x64 {x64}");
            let raised = from(vector, cpu.rip, crate::x86guest::cpu_registers(&cpu));
            // (It sets SSE's inexact flag too with an overflow or underflow
            // that is not masked, #2706.)
            let seen = line(&raised, AT + setup.len() as u64, false, x64).replace(" 1BA8 ", " 1B88 ").replace(" 17B0 ", " 1790 ");
            assert_eq!(seen, windows, "{name}, x64 {x64}, interpreter");
        }
    }
}

#[test]
fn a_masked_floating_point_flag_is_not_the_fault() {
    // Inexact and invalid before, both masked; then overflow.
    let mut full = FullRegisters { mxcsr: 0x1B80 | 0x29, ..FullRegisters::default() };
    full.x87[0][..4].copy_from_slice(&[0x77, 0x03, 0xA9, 0xB8]);
    let raised = Raised { code: 0xC000_0090, address: AT, pc: AT, params: Vec::new() };
    for (vector, params) in [(vector::FLOATING_POINT, vec![0]), (vector::SIMD, vec![0, 0x1BA9])] {
        let seen = as_floating_point(raised.clone(), vector, true, || full.clone());
        assert_eq!(seen, Raised { code: 0xC000_0091, params, ..raised.clone() });
    }
    assert_eq!(as_floating_point(raised.clone(), vector::PAGE, true, || panic!()), raised);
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
        other => panic!("{code:02x?}: {other:?}"),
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
