//! Locked instructions and the memory's lock hooks (#1337): every locked
//! form reads its operand with write intent and writes it between
//! `lock_begin` and `lock_end`, and one whose step another CPU spoiled
//! (`lock_end` false) runs again on what that CPU left.

use std::vec::Vec;

use super::pure::{machine, DATA};
use crate::flags::ZF;
use crate::{reg, Mode};

/// Each lockable form, with EAX (RAX) at DATA, ECX = 3: (name, bytes,
/// operand length, 64-bit mode).
const FORMS: &[(&str, &[u8], usize, bool)] = &[
    ("lock add [eax], ecx", &[0xF0, 0x01, 0x08], 4, false),
    ("lock add [eax], cl", &[0xF0, 0x00, 0x08], 1, false),
    ("lock add [eax], cx", &[0x66, 0xF0, 0x01, 0x08], 2, false),
    ("lock or [eax], ecx", &[0xF0, 0x09, 0x08], 4, false),
    ("lock adc [eax], ecx", &[0xF0, 0x11, 0x08], 4, false),
    ("lock sbb [eax], ecx", &[0xF0, 0x19, 0x08], 4, false),
    ("lock and [eax], ecx", &[0xF0, 0x21, 0x08], 4, false),
    ("lock sub [eax], ecx", &[0xF0, 0x29, 0x08], 4, false),
    ("lock xor [eax], ecx", &[0xF0, 0x31, 0x08], 4, false),
    ("lock add byte [eax], 5", &[0xF0, 0x80, 0x00, 0x05], 1, false),
    ("lock add dword [eax], 5", &[0xF0, 0x81, 0x00, 0x05, 0, 0, 0], 4, false),
    ("lock add dword [eax], 5 (83)", &[0xF0, 0x83, 0x00, 0x05], 4, false),
    ("lock not dword [eax]", &[0xF0, 0xF7, 0x10], 4, false),
    ("lock neg dword [eax]", &[0xF0, 0xF7, 0x18], 4, false),
    ("lock not byte [eax]", &[0xF0, 0xF6, 0x10], 1, false),
    ("lock inc dword [eax]", &[0xF0, 0xFF, 0x00], 4, false),
    ("lock dec dword [eax]", &[0xF0, 0xFF, 0x08], 4, false),
    ("lock inc byte [eax]", &[0xF0, 0xFE, 0x00], 1, false),
    ("xchg [eax], ecx", &[0x87, 0x08], 4, false),
    ("xchg [eax], cl", &[0x86, 0x08], 1, false),
    ("lock xchg [eax], ecx", &[0xF0, 0x87, 0x08], 4, false),
    ("lock xadd [eax], ecx", &[0xF0, 0x0F, 0xC1, 0x08], 4, false),
    ("lock xadd [eax], cl", &[0xF0, 0x0F, 0xC0, 0x08], 1, false),
    ("lock cmpxchg [eax], ecx", &[0xF0, 0x0F, 0xB1, 0x08], 4, false),
    ("lock cmpxchg [eax], cl", &[0xF0, 0x0F, 0xB0, 0x08], 1, false),
    ("lock cmpxchg8b [eax]", &[0xF0, 0x0F, 0xC7, 0x08], 8, false),
    ("lock bts [eax], ecx", &[0xF0, 0x0F, 0xAB, 0x08], 4, false),
    ("lock btr [eax], ecx", &[0xF0, 0x0F, 0xB3, 0x08], 4, false),
    ("lock btc [eax], ecx", &[0xF0, 0x0F, 0xBB, 0x08], 4, false),
    ("lock bts dword [eax], 3", &[0xF0, 0x0F, 0xBA, 0x28, 0x03], 4, false),
    ("lock btr dword [eax], 3", &[0xF0, 0x0F, 0xBA, 0x30, 0x03], 4, false),
    ("lock btc dword [eax], 3", &[0xF0, 0x0F, 0xBA, 0x38, 0x03], 4, false),
    ("lock add [rax], rcx", &[0xF0, 0x48, 0x01, 0x08], 8, true),
    ("lock xadd [rax], rcx", &[0xF0, 0x48, 0x0F, 0xC1, 0x08], 8, true),
    ("lock cmpxchg [rax], rcx", &[0xF0, 0x48, 0x0F, 0xB1, 0x08], 8, true),
    ("xchg [rax], rcx", &[0x48, 0x87, 0x08], 8, true),
    ("lock inc qword [rax]", &[0xF0, 0x48, 0xFF, 0x00], 8, true),
    ("lock cmpxchg16b [rax]", &[0xF0, 0x48, 0x0F, 0xC7, 0x08], 16, true),
];

/// Every locked form is one read with write intent and one write of its
/// operand, both between the lock hooks: what the kernel's memory makes
/// one atomic step of.
#[test]
fn every_locked_form_reads_and_writes_its_operand_between_the_lock_hooks() {
    for &(name, code, len, long) in FORMS {
        let (mut cpu, mut mem) = machine(code);
        if long {
            cpu.mode = Mode::Long64;
        }
        cpu.gpr[reg::EAX] = DATA;
        cpu.gpr[reg::ECX] = 3;
        cpu.step(&mut mem).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!((mem.locks, mem.locked), (1, 0), "{name}: one lock_begin, ended");
        let expected: Vec<(u64, usize, bool)> = std::vec![(DATA, len, false), (DATA, len, true)];
        assert_eq!(mem.locked_accesses, expected, "{name}");
    }
}

/// A locked instruction another CPU spoiled runs again, from the
/// registers it started with, on the value that CPU stored: no increment
/// is lost and the old value a `xadd` returns is the one it added to.
#[test]
fn a_locked_step_that_did_not_take_place_runs_again_on_what_is_there_now() {
    // lock xadd [eax], ecx
    let (mut cpu, mut mem) = machine(&[0xF0, 0x0F, 0xC1, 0x08]);
    mem.poke(DATA, &5u32.to_le_bytes());
    mem.interfere.push((DATA, 100u32.to_le_bytes().to_vec()));
    cpu.gpr[reg::EAX] = DATA;
    cpu.gpr[reg::ECX] = 3;
    cpu.step(&mut mem).unwrap();
    assert_eq!(mem.locks, 2, "run twice");
    assert_eq!(mem.peek(DATA, 4), 103u32.to_le_bytes(), "added to the other CPU's value");
    assert_eq!(cpu.r32(reg::ECX), 100, "the old value is the one added to");
    assert_eq!(cpu.retired, 1, "one instruction");
    assert_eq!(cpu.rip, 0x1004);

    // lock inc dword [eax], spoiled twice
    let (mut cpu, mut mem) = machine(&[0xF0, 0xFF, 0x00]);
    mem.interfere.push((DATA, 7u32.to_le_bytes().to_vec()));
    mem.interfere.push((DATA, 9u32.to_le_bytes().to_vec()));
    cpu.gpr[reg::EAX] = DATA;
    cpu.step(&mut mem).unwrap();
    assert_eq!((mem.locks, mem.peek(DATA, 4)), (3, 10u32.to_le_bytes().to_vec()));
}

/// A `lock cmpxchg` whose expected value another CPU changed meanwhile
/// fails on the new one: EAX gets it, ZF clear, memory as that CPU left
/// it; `cmpxchg8b` likewise with EDX:EAX.
#[test]
fn a_spoiled_compare_and_exchange_fails_on_the_value_another_cpu_stored() {
    // lock cmpxchg [ebx], ecx
    let (mut cpu, mut mem) = machine(&[0xF0, 0x0F, 0xB1, 0x0B]);
    mem.poke(DATA, &5u32.to_le_bytes());
    mem.interfere.push((DATA, 9u32.to_le_bytes().to_vec()));
    cpu.gpr[reg::EBX] = DATA;
    cpu.gpr[reg::EAX] = 5;
    cpu.gpr[reg::ECX] = 7;
    cpu.step(&mut mem).unwrap();
    assert_eq!((cpu.r32(reg::EAX), cpu.eflags & ZF, mem.peek(DATA, 4)), (9, 0, 9u32.to_le_bytes().to_vec()));

    // lock cmpxchg8b [esi]
    let (mut cpu, mut mem) = machine(&[0xF0, 0x0F, 0xC7, 0x0E]);
    mem.poke(DATA, &0x1_0000_0002u64.to_le_bytes());
    mem.interfere.push((DATA, 0x3_0000_0004u64.to_le_bytes().to_vec()));
    cpu.gpr[reg::ESI] = DATA;
    cpu.gpr[reg::EDX] = 1;
    cpu.gpr[reg::EAX] = 2;
    cpu.gpr[reg::ECX] = 0xAA;
    cpu.gpr[reg::EBX] = 0xBB;
    cpu.step(&mut mem).unwrap();
    assert_eq!((cpu.r32(reg::EDX), cpu.r32(reg::EAX), cpu.eflags & ZF), (3, 4, 0));
    assert_eq!(mem.peek(DATA, 8), 0x3_0000_0004u64.to_le_bytes());
}

/// `mfence` reaches the memory's fence (a store before a later load);
/// `lfence` and `sfence` order nothing x86's loads and stores do not.
#[test]
fn mfence_reaches_the_memory_s_fence_and_lfence_and_sfence_do_not() {
    // mfence; lfence; sfence
    let (mut cpu, mut mem) = machine(&[0x0F, 0xAE, 0xF0, 0x0F, 0xAE, 0xE8, 0x0F, 0xAE, 0xF8]);
    cpu.step(&mut mem).unwrap();
    assert_eq!(mem.fences, 1);
    cpu.step(&mut mem).unwrap();
    cpu.step(&mut mem).unwrap();
    assert_eq!((mem.fences, cpu.rip), (1, 0x1009));
}
