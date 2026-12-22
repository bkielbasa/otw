//! Accesses at the end of the canonical lower half in 64-bit mode
//! (#1335): the CPUs check every byte of an access, so one that starts
//! canonical and runs past 2^47 is `#GP`, or `#SS` when its segment is
//! SS (a base of RSP or RBP; ES, CS, SS and DS prefixes do not count in
//! 64-bit mode, FS and GS do), and one that ends at 2^47 - 1 is not. The
//! x87's m80 and images are pieces, each checked on its own. Measured on
//! Windows x64 (`fpu1321.c` round 1335, `testdata/canon1335-*.txt`) and
//! replayed here; the rest by hand with the top page mapped, which
//! Windows never does.

use super::pure::{machine, CODE, DATA, STACK_TOP};
use super::{TestMemory, R, W};
use crate::long::canonical_span;
use crate::{reg, Access, Cpu, Exit, Fault, Mode, Seg};

/// 2^47: the first non-canonical address.
const TOP: u64 = 1 << 47;
/// The GS base of the replay (the probe printed Windows').
const GS: u64 = 0xE4_8382_5000;

const MOV_RAX_M: &[u8] = &[0x48, 0x8B, 0x01];
const MOV_RAX_BP: &[u8] = &[0x48, 0x8B, 0x45, 0x00];
const FLD_M80: &[u8] = &[0xDB, 0x29];
const FSTP_M80: &[u8] = &[0xD9, 0xE8, 0xDB, 0x39];
const FXSAVE: &[u8] = &[0x0F, 0xAE, 0x01];
const FNSTENV: &[u8] = &[0xD9, 0x31];
const FLDENV: &[u8] = &[0xD9, 0x21];
const FNSAVE: &[u8] = &[0xDD, 0x31];
const FRSTOR: &[u8] = &[0xDD, 0x21];
const MASKMOVDQU: &[u8] = &[0x66, 0x0F, 0xF7, 0xC1];
const SS_MASKMOVDQU: &[u8] = &[0x36, 0x66, 0x0F, 0xF7, 0xC1];
/// movdq2q mm0, xmm0; movdq2q mm1, xmm1; maskmovq mm0, mm1.
const MASKMOVQ: &[u8] = &[0xF2, 0x0F, 0xD6, 0xC0, 0xF2, 0x0F, 0xD6, 0xC9, 0x0F, 0xF7, 0xC1];

/// The probe's cases: its name, the bytes, the register it sets (the
/// others 0) and its value, XMM1 (the masked moves' mask).
#[rustfmt::skip]
const CASES: &[(&str, &[u8], usize, u64, u128)] = &[
    ("mov rax,[top-8] (ends at the top)", MOV_RAX_M, reg::ECX, TOP - 8, 0),
    ("mov rax,[top-4] (crosses)", MOV_RAX_M, reg::ECX, TOP - 4, 0),
    ("mov rax,[top-1] (crosses)", MOV_RAX_M, reg::ECX, TOP - 1, 0),
    ("mov eax,[top-4] (ends at the top)", &[0x8B, 0x01], reg::ECX, TOP - 4, 0),
    ("mov [top-4],rax (crosses)", &[0x48, 0x89, 0x01], reg::ECX, TOP - 4, 0),
    ("add [top-4],rax (crosses)", &[0x48, 0x01, 0x01], reg::ECX, TOP - 4, 0),
    ("mov rax,[top] (non-canonical)", MOV_RAX_M, reg::ECX, TOP, 0),
    ("mov rax,[rbp=top-4] (SS, crosses)", MOV_RAX_BP, reg::EBP, TOP - 4, 0),
    ("mov [rbp=top-4],rax (SS, crosses)", &[0x48, 0x89, 0x45, 0x00], reg::EBP, TOP - 4, 0),
    ("mov rax,[rbp=top] (SS, non-canonical)", MOV_RAX_BP, reg::EBP, TOP, 0),
    ("mov rax,[rbp=top-8] (SS, ends at the top)", MOV_RAX_BP, reg::EBP, TOP - 8, 0),
    ("mov rax,ds:[rbp=top-4] (DS override, crosses)", &[0x3E, 0x48, 0x8B, 0x45, 0x00], reg::EBP, TOP - 4, 0),
    ("mov rax,ss:[rcx=top-4] (SS override, crosses)", &[0x36, 0x48, 0x8B, 0x01], reg::ECX, TOP - 4, 0),
    ("mov rax,[-4] (wraps at 2^64)", MOV_RAX_M, reg::ECX, 0xFFFF_FFFF_FFFF_FFFC, 0),
    ("mov rax,[-8] (ends at 2^64)", MOV_RAX_M, reg::ECX, 0xFFFF_FFFF_FFFF_FFF8, 0),
    ("mov rax,[-0x1000] (kernel page)", MOV_RAX_M, reg::ECX, 0xFFFF_FFFF_FFFF_F000, 0),
    ("mov rax,[0xFFFF7FFFFFFFFFFC] (starts below the upper half)", MOV_RAX_M, reg::ECX, 0xFFFF_7FFF_FFFF_FFFC, 0),
    ("mov rax,[0xFFFF800000000000] (upper half's first byte)", MOV_RAX_M, reg::ECX, 0xFFFF_8000_0000_0000, 0),
    ("movdqu xmm0,[top-8] (crosses)", &[0xF3, 0x0F, 0x6F, 0x01], reg::ECX, TOP - 8, 0),
    ("movdqu xmm0,[top-16] (ends at the top)", &[0xF3, 0x0F, 0x6F, 0x01], reg::ECX, TOP - 16, 0),
    ("movdqu [top-1],xmm0 (crosses)", &[0xF3, 0x0F, 0x7F, 0x01], reg::ECX, TOP - 1, 0),
    ("fld tbyte [top-8] (crosses)", FLD_M80, reg::ECX, TOP - 8, 0),
    ("fld tbyte [top-10] (ends at the top)", FLD_M80, reg::ECX, TOP - 10, 0),
    ("fxsave [top-0x1F0] (crosses)", FXSAVE, reg::ECX, TOP - 0x1F0, 0),
    ("fxsave [top-0x200] (ends at the top)", FXSAVE, reg::ECX, TOP - 0x200, 0),
    ("fxrstor [top-0x1F0] (crosses)", &[0x0F, 0xAE, 0x09], reg::ECX, TOP - 0x1F0, 0),
    ("fnsave [top-0x60] (crosses)", FNSAVE, reg::ECX, TOP - 0x60, 0),
    ("fnsave [top-0x6C] (ends at the top)", FNSAVE, reg::ECX, TOP - 0x6C, 0),
    ("lodsq rsi=top-4 (crosses)", &[0x48, 0xAD], reg::ESI, TOP - 4, 0),
    ("ss: lodsq rsi=top-4 (crosses)", &[0x36, 0x48, 0xAD], reg::ESI, TOP - 4, 0),
    ("stosq rdi=top-4 (crosses)", &[0x48, 0xAB], reg::EDI, TOP - 4, 0),
    ("push qword [top-4] (crosses)", &[0xFF, 0x31], reg::ECX, TOP - 4, 0),
    ("cmpxchg16b [top-16] (ends at the top)", &[0x48, 0x0F, 0xC7, 0x09], reg::ECX, TOP - 16, 0),
    ("maskmovdqu rdi=top-8 mask byte 0 (in the lower half)", MASKMOVDQU, reg::EDI, TOP - 8, 0x80),
    ("maskmovdqu rdi=top-8 mask byte 7 (the last byte below the top)", MASKMOVDQU, reg::EDI, TOP - 8, 0x80 << 56),
    ("maskmovdqu rdi=top-8 mask byte 15 (non-canonical)", MASKMOVDQU, reg::EDI, TOP - 8, 0x80 << 120),
    ("maskmovdqu rdi=top-8 mask 0", MASKMOVDQU, reg::EDI, TOP - 8, 0),
    ("maskmovdqu rdi=top mask 0", MASKMOVDQU, reg::EDI, TOP, 0),
    ("maskmovdqu rdi=top mask byte 0", MASKMOVDQU, reg::EDI, TOP, 0x80),
    ("ss: maskmovdqu rdi=top-8 mask byte 15", SS_MASKMOVDQU, reg::EDI, TOP - 8, 0x80 << 120),
    ("ss: maskmovdqu rdi=top-8 mask byte 0", SS_MASKMOVDQU, reg::EDI, TOP - 8, 0x80),
    ("ss: maskmovdqu rdi=top mask byte 0", SS_MASKMOVDQU, reg::EDI, TOP, 0x80),
    ("maskmovq rdi=top-4 mask byte 0", MASKMOVQ, reg::EDI, TOP - 4, 0x80),
    ("maskmovq rdi=top-4 mask byte 7 (non-canonical)", MASKMOVQ, reg::EDI, TOP - 4, 0x80 << 56),
    ("maskmovq rdi=top-4 mask 0", MASKMOVQ, reg::EDI, TOP - 4, 0),
    ("mov rax,fs:[rbp=top-4] (FS override, crosses)", &[0x64, 0x48, 0x8B, 0x45, 0x00], reg::EBP, TOP - 4, 0),
    ("mov rax,gs:[rbp=top-4-gs] (GS override, crosses)", &[0x65, 0x48, 0x8B, 0x45, 0x00], reg::EBP, TOP - 4 - GS, 0),
    ("mov rax,[rcx=top-4+rbp=0] (index RBP, crosses)", &[0x48, 0x8B, 0x04, 0x29], reg::ECX, TOP - 4, 0),
    ("mov rax,[rbp=top-4+rcx=0] (base RBP in a SIB, crosses)", &[0x48, 0x8B, 0x44, 0x0D, 0x00], reg::EBP, TOP - 4, 0),
    ("fld tbyte [top-4] (crosses)", FLD_M80, reg::ECX, TOP - 4, 0),
    ("fld tbyte [top-2] (crosses)", FLD_M80, reg::ECX, TOP - 2, 0),
    ("fstp tbyte [top-8] (crosses)", FSTP_M80, reg::ECX, TOP - 8, 0),
    ("fstp tbyte [top-4] (crosses)", FSTP_M80, reg::ECX, TOP - 4, 0),
    ("fbld [top-8] (crosses)", &[0xDF, 0x21], reg::ECX, TOP - 8, 0),
    ("fbstp [top-8] (crosses)", &[0xD9, 0xE8, 0xDF, 0x31], reg::ECX, TOP - 8, 0),
    ("fnstenv [top-4] (crosses)", FNSTENV, reg::ECX, TOP - 4, 0),
    ("fnstenv [top-2] (crosses)", FNSTENV, reg::ECX, TOP - 2, 0),
    ("fnstenv [top-0x10] (crosses)", FNSTENV, reg::ECX, TOP - 0x10, 0),
    ("o16 fnstenv [top-2] (crosses)", &[0x66, 0xD9, 0x31], reg::ECX, TOP - 2, 0),
    ("o16 fnstenv [top-1] (crosses)", &[0x66, 0xD9, 0x31], reg::ECX, TOP - 1, 0),
    ("fldenv [top-4] (crosses)", FLDENV, reg::ECX, TOP - 4, 0),
    ("fldenv [top-2] (crosses)", FLDENV, reg::ECX, TOP - 2, 0),
    ("fldenv [top-0x10] (crosses)", FLDENV, reg::ECX, TOP - 0x10, 0),
    ("fnsave [top-4] (crosses)", FNSAVE, reg::ECX, TOP - 4, 0),
    ("fnsave [top-2] (crosses)", FNSAVE, reg::ECX, TOP - 2, 0),
    ("frstor [top-4] (crosses)", FRSTOR, reg::ECX, TOP - 4, 0),
    ("frstor [top-0x60] (crosses)", FRSTOR, reg::ECX, TOP - 0x60, 0),
    ("fxsave [top-0x10] (crosses)", FXSAVE, reg::ECX, TOP - 0x10, 0),
];

fn machine64(code: &[u8]) -> (Cpu, TestMemory) {
    let (mut cpu, mem) = machine(code);
    cpu.mode = Mode::Long64;
    cpu.base[Seg::Gs as usize] = GS;
    (cpu, mem)
}

/// What Windows x64 reports for an exit: the access violation's two
/// parameters. `#GP` is 0 and -1, `#SS` 3 and 0 (the measurement tells
/// them apart), a page fault read (0) or write (1) and its address.
fn windows_report(exit: Exit) -> (u64, u64) {
    match exit {
        Exit::GeneralProtection => (0, u64::MAX),
        Exit::StackFault => (3, 0),
        Exit::PageFault(Fault { address, access }) => ((access == Access::Write) as u64, address),
        other => panic!("not an access violation: {other:?}"),
    }
}

/// Runs a case to its fault: the report and RIP's offset from the code.
fn run_case(code: &[u8], r: usize, value: u64, mask: u128) -> ((u64, u64), u64) {
    let (mut cpu, mut mem) = machine64(code);
    cpu.gpr[r] = value;
    cpu.ext.xmm[1] = mask;
    for _ in 0..4 {
        if let Err(exit) = cpu.step(&mut mem) {
            return (windows_report(exit), cpu.rip - CODE);
        }
    }
    panic!("{code:02X?}: no fault");
}

/// The measured lines of a file: name, the two parameters, RIP's offset.
fn measured(text: &str) -> std::vec::Vec<(&str, (u64, u64), u64)> {
    text.lines()
        .filter_map(|l| l.split_once(": code c0000005 params 2 info "))
        .map(|(name, rest)| {
            let f: std::vec::Vec<&str> = rest.split(' ').collect();
            let hex = |s: &str| u64::from_str_radix(s, 16).unwrap();
            (name, (hex(f[0]), hex(f[1])), f[3].trim_start_matches('+').parse().unwrap())
        })
        .collect()
}

/// Every case of round 1335, as Windows x64 reported it on an AMD EPYC
/// 7763 and an Intel Xeon 8370C. Where they differ (maskmovdqu with RDI
/// canonical and its 16 bytes not: Intel `#GP` whatever the mask, AMD a
/// page fault at RDI first) OTW is Intel. A page fault's address may be
/// any byte of the operand for fxsave (the CPUs report its last byte).
#[test]
fn windows_x64_replayed() {
    for (file, text) in [("amd", include_str!("testdata/canon1335-amd-windows.txt")), ("intel", include_str!("testdata/canon1335-intel-windows.txt"))] {
        let lines = measured(text);
        assert!(lines.len() >= 45, "{file}: {} lines", lines.len());
        for (name, want, rip) in lines {
            let &(_, code, r, value, mask) = CASES.iter().find(|c| c.0 == name).unwrap_or_else(|| panic!("{name}: no case"));
            let (got, got_rip) = run_case(code, r, value, mask);
            if file == "amd" && name.contains("maskmovdqu rdi=top-8") {
                assert_eq!(want, (1, TOP - 8), "{name}: AMD's page fault at RDI");
                assert_eq!(got, (0, u64::MAX), "{name}: Intel's #GP");
                continue;
            }
            if name.starts_with("fxsave [top-0x200]") {
                assert_eq!(want, (1, TOP - 1), "{name}");
                assert_eq!(got, (1, value), "{name}");
                continue;
            }
            assert_eq!((got, got_rip), (want, rip), "{file}: {name}");
        }
    }
}

/// All bytes canonical, the wrap at 2^64 included; a length that ends at
/// 2^47 - 1 or 2^64 - 1 too.
#[test]
fn canonical_span_covers_the_last_byte() {
    for (at, len, ok) in [
        (TOP - 8, 8, true),
        (TOP - 8, 9, false),
        (TOP - 1, 1, true),
        (TOP - 1, 2, false),
        (TOP, 1, false),
        (0, 512, true),
        (0xFFFF_7FFF_FFFF_FFFF, 1, false),
        (0xFFFF_7FFF_FFFF_FFFC, 8, false),
        (0xFFFF_8000_0000_0000, 512, true),
        (u64::MAX - 7, 8, true),
        (u64::MAX - 3, 8, true),
        (u64::MAX, 16, true),
        (0x1234_5678_0000, 512, true),
    ] {
        assert_eq!(canonical_span(at, len), ok, "{at:#x} + {len}");
    }
}

/// With the top page of the lower half mapped (Windows never maps it):
/// what ends there runs, what runs past faults before anything changes:
/// `#GP`, `#SS` for a stack reference (push, pop, call, ret, enter,
/// leave, a base of RSP or RBP); string instructions per element; the
/// 64-bit moffs and xlat; cmpxchg16b.
#[test]
fn accesses_past_the_end_of_the_lower_half_fault_whole() {
    let top_mapped = |code: &[u8]| {
        let (cpu, mut mem) = machine64(code);
        mem.map(TOP - 0x1000, 0x1000, R | W);
        mem.poke(TOP - 16, &[0x11; 16]);
        (cpu, mem)
    };
    let faults = |code: &[u8], exit: Exit, set: &dyn Fn(&mut Cpu)| {
        let (mut cpu, mut mem) = top_mapped(code);
        set(&mut cpu);
        let before = (cpu.gpr, cpu.eflags, cpu.ext.clone());
        assert_eq!(cpu.step(&mut mem), Err(exit), "{code:02X?}");
        assert_eq!((cpu.rip, cpu.gpr, cpu.eflags, cpu.ext.clone()), (CODE, before.0, before.1, before.2), "{code:02X?}");
        assert_eq!(mem.peek(TOP - 16, 16), [0x11; 16], "{code:02X?}: memory");
    };
    let rsp = |v: u64| move |cpu: &mut Cpu| cpu.gpr[reg::ESP] = v;
    let rcx = |v: u64| move |cpu: &mut Cpu| cpu.gpr[reg::ECX] = v;
    // Integer operands.
    faults(MOV_RAX_M, Exit::GeneralProtection, &rcx(TOP - 4));
    faults(&[0x48, 0x89, 0x01], Exit::GeneralProtection, &rcx(TOP - 1));
    faults(&[0x66, 0x89, 0x01], Exit::GeneralProtection, &rcx(TOP - 1));
    faults(&[0x48, 0x87, 0x01], Exit::GeneralProtection, &rcx(TOP - 4));
    faults(&[0x48, 0x8B, 0x04, 0x24], Exit::StackFault, &rsp(TOP - 4));
    faults(&[0x3E, 0x48, 0x8B, 0x45, 0x00], Exit::StackFault, &|cpu| cpu.gpr[reg::EBP] = TOP - 2);
    faults(&[0x36, 0x48, 0x8B, 0x01], Exit::GeneralProtection, &rcx(TOP - 2));
    faults(&[0x64, 0x48, 0x8B, 0x45, 0x00], Exit::GeneralProtection, &|cpu| cpu.gpr[reg::EBP] = TOP - 2);
    // The stack: push, pop, call, ret, enter, leave.
    faults(&[0x50], Exit::StackFault, &rsp(TOP + 4));
    faults(&[0x58], Exit::StackFault, &rsp(TOP - 4));
    faults(&[0x66, 0x58], Exit::StackFault, &rsp(TOP - 1));
    faults(&[0x9C], Exit::StackFault, &rsp(TOP + 4));
    faults(&[0xE8, 0, 0, 0, 0], Exit::StackFault, &rsp(TOP + 7));
    faults(&[0xC3], Exit::StackFault, &rsp(TOP - 4));
    faults(&[0xC2, 0x10, 0x00], Exit::StackFault, &rsp(TOP - 4));
    faults(&[0xC8, 0, 0, 0], Exit::StackFault, &rsp(TOP + 4));
    faults(&[0xC8, 0x08, 0, 2], Exit::StackFault, &|cpu| {
        cpu.gpr[reg::ESP] = STACK_TOP;
        cpu.gpr[reg::EBP] = TOP + 4;
    });
    faults(&[0xC9], Exit::StackFault, &|cpu| cpu.gpr[reg::EBP] = TOP - 4);
    // Strings, per element; an SS prefix does not make them #SS.
    faults(&[0x48, 0xAD], Exit::GeneralProtection, &|cpu| cpu.gpr[reg::ESI] = TOP - 4);
    faults(&[0x36, 0xAD], Exit::GeneralProtection, &|cpu| cpu.gpr[reg::ESI] = TOP - 2);
    faults(&[0x48, 0xAB], Exit::GeneralProtection, &|cpu| cpu.gpr[reg::EDI] = TOP - 4);
    faults(&[0x48, 0xA5], Exit::GeneralProtection, &|cpu| {
        cpu.gpr[reg::ESI] = DATA;
        cpu.gpr[reg::EDI] = TOP - 4;
    });
    faults(&[0xF3, 0x48, 0xA7], Exit::GeneralProtection, &|cpu| {
        cpu.gpr[reg::ESI] = TOP - 4;
        cpu.gpr[reg::EDI] = DATA;
        cpu.gpr[reg::ECX] = 3;
    });
    // movabs rax, [TOP-4]; xlat at RBX + AL = TOP; cmpxchg16b, 8b.
    let mut movabs = std::vec![0x48, 0xA1];
    movabs.extend_from_slice(&(TOP - 4).to_le_bytes());
    faults(&movabs, Exit::GeneralProtection, &|_| {});
    faults(&[0xD7], Exit::GeneralProtection, &|cpu| {
        cpu.gpr[reg::EBX] = TOP - 1;
        cpu.gpr[reg::EAX] = 1;
    });
    faults(&[0x0F, 0xC7, 0x09], Exit::GeneralProtection, &rcx(TOP - 4));
    // SSE: whole m128, the masked moves whatever their mask.
    faults(&[0xF3, 0x0F, 0x6F, 0x01], Exit::GeneralProtection, &rcx(TOP - 8));
    faults(&[0xF3, 0x0F, 0x7F, 0x04, 0x24], Exit::StackFault, &rsp(TOP - 8));
    for mask in [0, 0x80, 0x80 << 120] {
        faults(MASKMOVDQU, Exit::GeneralProtection, &move |cpu| {
            cpu.gpr[reg::EDI] = TOP - 8;
            cpu.ext.xmm[1] = mask;
        });
        faults(SS_MASKMOVDQU, Exit::GeneralProtection, &move |cpu| {
            cpu.gpr[reg::EDI] = TOP - 8;
            cpu.ext.xmm[1] = mask;
        });
    }
    // x87: the second piece of an m80, the images' later fields.
    faults(FLD_M80, Exit::GeneralProtection, &rcx(TOP - 8));
    faults(&[0xDB, 0x2C, 0x24], Exit::StackFault, &rsp(TOP - 8));
    faults(FNSTENV, Exit::GeneralProtection, &rcx(TOP - 0x10));
    faults(FNSAVE, Exit::GeneralProtection, &rcx(TOP - 0x60));
    faults(FRSTOR, Exit::GeneralProtection, &rcx(TOP - 0x10));
    faults(FXSAVE, Exit::GeneralProtection, &rcx(TOP - 0x10));
}

/// What ends at 2^47 - 1 runs: loads, stores, the stack, strings, m128,
/// m80, the images, a masked move at the last bytes.
#[test]
fn accesses_that_end_at_the_last_canonical_byte_run() {
    let run = |code: &[u8], set: &dyn Fn(&mut Cpu)| {
        let (mut cpu, mut mem) = machine64(code);
        mem.map(TOP - 0x1000, 0x1000, R | W);
        mem.poke(TOP - 16, &[0x22; 16]);
        set(&mut cpu);
        while cpu.rip < CODE + code.len() as u64 {
            cpu.step(&mut mem).unwrap_or_else(|e| panic!("{code:02X?}: {e:?}"));
        }
        (cpu, mem)
    };
    let (cpu, _) = run(MOV_RAX_M, &|cpu| cpu.gpr[reg::ECX] = TOP - 8);
    assert_eq!(cpu.gpr[reg::EAX], 0x2222_2222_2222_2222);
    let (_, mem) = run(&[0x48, 0x89, 0x01], &|cpu| {
        cpu.gpr[reg::ECX] = TOP - 8;
        cpu.gpr[reg::EAX] = 0x0102_0304_0506_0708;
    });
    assert_eq!(mem.peek(TOP - 8, 8), 0x0102_0304_0506_0708u64.to_le_bytes());
    // push at RSP = 2^47 (the slot ends at the top), pop it back.
    let (cpu, mem) = run(&[0x51, 0x5A], &|cpu| {
        cpu.gpr[reg::ESP] = TOP;
        cpu.gpr[reg::ECX] = 7;
    });
    assert_eq!((cpu.gpr[reg::EDX], cpu.gpr[reg::ESP]), (7, TOP));
    assert_eq!(mem.peek(TOP - 8, 8), 7u64.to_le_bytes());
    let (cpu, _) = run(&[0x48, 0xAD], &|cpu| cpu.gpr[reg::ESI] = TOP - 8);
    assert_eq!(cpu.gpr[reg::ESI], TOP);
    let (cpu, _) = run(&[0xF3, 0x0F, 0x6F, 0x01], &|cpu| cpu.gpr[reg::ECX] = TOP - 16);
    assert_eq!(cpu.ext.xmm[0], u128::from_le_bytes([0x22; 16]));
    let (_, mem) = run(&[0xD9, 0xE8, 0xDB, 0x39], &|cpu| cpu.gpr[reg::ECX] = TOP - 10);
    assert_eq!(mem.peek(TOP - 10, 10), [0, 0, 0, 0, 0, 0, 0, 0x80, 0xFF, 0x3F]);
    let (_, mem) = run(FNSTENV, &|cpu| cpu.gpr[reg::ECX] = TOP - 28);
    assert_eq!(mem.peek(TOP - 28, 2), [0x7F, 0x03]);
    // maskmovdqu: bytes 14 and 15 at RDI = 2^47 - 16.
    let (_, mem) = run(MASKMOVDQU, &|cpu| {
        cpu.gpr[reg::EDI] = TOP - 16;
        cpu.ext.xmm[0] = u128::MAX;
        cpu.ext.xmm[1] = 0x8080 << 112;
    });
    assert_eq!(mem.peek(TOP - 2, 2), [0xFF, 0xFF]);
    assert_eq!(mem.peek(TOP - 3, 1), [0x22]);
}

/// An x87 image or m80 whose first piece is canonical page-faults there
/// first (as on Windows, where the page below 2^47 is never mapped), and
/// a store that faults writes nothing; with a mapped page the later
/// piece is `#GP`. A masked move with no mask byte set at a canonical,
/// unmapped address does nothing.
#[test]
fn x87_pieces_page_fault_before_a_later_gp() {
    // fld1, then the instruction with RCX = `at`; the top page mapped
    // with `perms` (or not).
    let step = |code: &[u8], at: u64, perms: u8| {
        let mut all = std::vec![0xD9, 0xE8];
        all.extend_from_slice(code);
        let (mut cpu, mut mem) = machine64(&all);
        if perms != 0 {
            mem.map(TOP - 0x1000, 0x1000, perms);
            mem.poke(TOP - 0x10, &[0x33; 0x10]);
        }
        cpu.gpr[reg::ECX] = at;
        cpu.step(&mut mem).unwrap();
        let result = cpu.step(&mut mem);
        if perms != 0 {
            assert_eq!(mem.peek(TOP - 0x10, 0x10), [0x33; 0x10], "{code:02X?} at {at:#x}: nothing written");
        }
        result
    };
    let pf = |address, access| Err(Exit::PageFault(Fault { address, access }));
    let gp = Err(Exit::GeneralProtection);
    // fstp tbyte: 8 + 2 bytes.
    assert_eq!(step(&[0xDB, 0x39], TOP - 8, 0), pf(TOP - 8, Access::Write));
    assert_eq!(step(&[0xDB, 0x39], TOP - 8, R), pf(TOP - 8, Access::Write), "read-only: the store's fault");
    assert_eq!(step(&[0xDB, 0x39], TOP - 8, R | W), gp);
    assert_eq!(step(&[0xDB, 0x39], TOP - 7, 0), gp);
    assert_eq!(step(FLD_M80, TOP - 8, R), gp);
    assert_eq!(step(FLD_M80, TOP - 9, 0), pf(TOP - 9, Access::Read));
    // fnstenv, fldenv: 4-byte fields (2 with 66).
    assert_eq!(step(FNSTENV, TOP - 4, 0), pf(TOP - 4, Access::Write));
    assert_eq!(step(FNSTENV, TOP - 3, 0), gp);
    assert_eq!(step(FNSTENV, TOP - 0x10, R | W), gp);
    assert_eq!(step(FLDENV, TOP - 0x10, R), gp);
    assert_eq!(step(&[0x66, 0xD9, 0x31], TOP - 2, 0), pf(TOP - 2, Access::Write));
    assert_eq!(step(&[0x66, 0xD9, 0x21], TOP - 1, 0), gp);
    // frstor, fnsave: the environment, then each register as 8 + 2.
    assert_eq!(step(FRSTOR, TOP - 36, 0), pf(TOP - 36, Access::Read));
    assert_eq!(step(FRSTOR, TOP - 36, R), gp);
    assert_eq!(step(FRSTOR, TOP - 32, R), gp);
    assert_eq!(step(FNSAVE, TOP - 38, R | W), gp);
    let (mut cpu, mut mem) = machine64(MASKMOVDQU);
    cpu.gpr[reg::EDI] = 0x5000_0000;
    assert_eq!(cpu.step(&mut mem), Ok(()), "no mask byte: nothing accessed");
}
