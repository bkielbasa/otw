//! The other forms: bits, moves, the stack, branches, strings, exits;
//! random sequences of them.

use std::format;
use std::vec::Vec;

use super::forms::{arithmetic, f, fs, multiply_divide, shifts, Form, Imm, M, BRANCH, FLOOD, LOCK, NO66, POPF, RMW, STRING, TRAP};
use super::{check_forms, check_sequences};
use crate::flags::*;

pub(crate) fn bits() -> Vec<Form> {
    let bt = OF | SF | AF | PF;
    let mut v = std::vec![
        f("bt Ev,Gv", &[0x0F, 0xA3], M::Any, Imm::None, bt, 0),
        f("bts Ev,Gv", &[0x0F, 0xAB], M::Any, Imm::None, bt, RMW | LOCK),
        f("btr Ev,Gv", &[0x0F, 0xB3], M::Any, Imm::None, bt, RMW | LOCK),
        f("btc Ev,Gv", &[0x0F, 0xBB], M::Any, Imm::None, bt, RMW | LOCK),
        f("bt Ev,Ib", &[0x0F, 0xBA], M::Fixed(4), Imm::B, bt, 0),
        f("bts Ev,Ib", &[0x0F, 0xBA], M::Fixed(5), Imm::B, bt, RMW | LOCK),
        f("btr Ev,Ib", &[0x0F, 0xBA], M::Fixed(6), Imm::B, bt, RMW | LOCK),
        f("btc Ev,Ib", &[0x0F, 0xBA], M::Fixed(7), Imm::B, bt, RMW | LOCK),
        f("bsf", &[0x0F, 0xBC], M::Any, Imm::None, CF | OF | SF | AF | PF, 0),
        f("bsr", &[0x0F, 0xBD], M::Any, Imm::None, CF | OF | SF | AF | PF, 0),
        f("rep bsf", &[0xF3, 0x0F, 0xBC], M::Any, Imm::None, CF | OF | SF | AF | PF, 0),
        f("popcnt", &[0xF3, 0x0F, 0xB8], M::Any, Imm::None, 0, 0),
        fs("bswap", &[0x0F, 0xC8], 8, M::None, Imm::None, 0, NO66),
        fs("setcc", &[0x0F, 0x90], 16, M::Any, Imm::None, 0, 0),
        fs("cmovcc", &[0x0F, 0x40], 16, M::Any, Imm::None, 0, 0),
    ];
    v.push(f("arpl", &[0x63], M::Any, Imm::None, 0, RMW));
    v
}

pub(crate) fn moves() -> Vec<Form> {
    std::vec![
        f("mov Eb,Gb", &[0x88], M::Any, Imm::None, 0, 0),
        f("mov Ev,Gv", &[0x89], M::Any, Imm::None, 0, 0),
        f("mov Gb,Eb", &[0x8A], M::Any, Imm::None, 0, 0),
        f("mov Gv,Ev", &[0x8B], M::Any, Imm::None, 0, 0),
        f("mov Eb,Ib", &[0xC6], M::Fixed(0), Imm::B, 0, 0),
        f("mov Ev,Iz", &[0xC7], M::Fixed(0), Imm::Z, 0, 0),
        fs("mov r8,Ib", &[0xB0], 8, M::None, Imm::B, 0, 0),
        fs("mov r,Iz", &[0xB8], 8, M::None, Imm::Z, 0, 0),
        fs("mov moffs", &[0xA0], 4, M::None, Imm::Moffs, 0, 0),
        f("lea", &[0x8D], M::Mem, Imm::None, 0, 0),
        f("movzx Gv,Eb", &[0x0F, 0xB6], M::Any, Imm::None, 0, 0),
        f("movzx Gv,Ew", &[0x0F, 0xB7], M::Any, Imm::None, 0, 0),
        f("movsx Gv,Eb", &[0x0F, 0xBE], M::Any, Imm::None, 0, 0),
        f("movsx Gv,Ew", &[0x0F, 0xBF], M::Any, Imm::None, 0, 0),
        f("xchg Eb,Gb", &[0x86], M::Any, Imm::None, 0, RMW | LOCK),
        f("xchg Ev,Gv", &[0x87], M::Any, Imm::None, 0, RMW | LOCK),
        fs("xchg eAX,r", &[0x90], 8, M::None, Imm::None, 0, 0),
        f("pause", &[0xF3, 0x90], M::None, Imm::None, 0, 0),
        f("mov Ev,Sw", &[0x8C], M::Any, Imm::None, 0, 0),
        f("xlat", &[0xD7], M::None, Imm::None, 0, 0),
        f("nop Ev", &[0x0F, 0x1F], M::Any, Imm::None, 0, 0),
        f("prefetch hint", &[0x0F, 0x18], M::Mem, Imm::None, 0, 0),
        f("lfence", &[0x0F, 0xAE, 0xE8], M::None, Imm::None, 0, NO66),
        f("mfence", &[0x0F, 0xAE, 0xF0], M::None, Imm::None, 0, NO66),
        f("sfence", &[0x0F, 0xAE, 0xF8], M::None, Imm::None, 0, NO66),
    ]
}

pub(crate) fn stack() -> Vec<Form> {
    std::vec![
        fs("push r", &[0x50], 8, M::None, Imm::None, 0, 0),
        fs("pop r", &[0x58], 8, M::None, Imm::None, 0, 0),
        f("push Iz", &[0x68], M::None, Imm::Z, 0, 0),
        f("push Ib", &[0x6A], M::None, Imm::B, 0, 0),
        f("pop Ev", &[0x8F], M::Fixed(0), Imm::None, 0, 0),
        f("push Ev", &[0xFF], M::Fixed(6), Imm::None, 0, 0),
        f("pusha", &[0x60], M::None, Imm::None, 0, 0),
        f("popa", &[0x61], M::None, Imm::None, 0, 0),
        f("pushf", &[0x9C], M::None, Imm::None, 0, 0),
        f("popf", &[0x9D], M::None, Imm::None, 0, POPF),
        f("enter", &[0xC8], M::None, Imm::Enter, 0, 0),
        f("leave", &[0xC9], M::None, Imm::None, 0, 0),
        f("push es", &[0x06], M::None, Imm::None, 0, 0),
        f("push cs", &[0x0E], M::None, Imm::None, 0, 0),
        f("push ss", &[0x16], M::None, Imm::None, 0, 0),
        f("push ds", &[0x1E], M::None, Imm::None, 0, 0),
        f("push fs", &[0x0F, 0xA0], M::None, Imm::None, 0, 0),
        f("push gs", &[0x0F, 0xA8], M::None, Imm::None, 0, 0),
    ]
}

pub(crate) fn branches() -> Vec<Form> {
    std::vec![
        fs("jcc rel8", &[0x70], 16, M::None, Imm::B, 0, BRANCH),
        fs("jcc rel", &[0x0F, 0x80], 16, M::None, Imm::Z, 0, BRANCH),
        f("jmp rel8", &[0xEB], M::None, Imm::B, 0, BRANCH),
        f("jmp rel", &[0xE9], M::None, Imm::Z, 0, BRANCH),
        f("call rel", &[0xE8], M::None, Imm::Z, 0, BRANCH),
        f("ret", &[0xC3], M::None, Imm::None, 0, BRANCH),
        f("ret Iw", &[0xC2], M::None, Imm::W, 0, BRANCH),
        f("call Ev", &[0xFF], M::Fixed(2), Imm::None, 0, BRANCH),
        f("jmp Ev", &[0xFF], M::Fixed(4), Imm::None, 0, BRANCH),
        fs("loopne/loope/loop/jecxz", &[0xE0], 4, M::None, Imm::B, 0, BRANCH),
    ]
}

pub(crate) fn strings() -> Vec<Form> {
    let mut v = Vec::new();
    for (op, name) in [(0xA4, "movs"), (0xA6, "cmps"), (0xAA, "stos"), (0xAC, "lods"), (0xAE, "scas")] {
        v.push(f(&format!("{name}b"), &[op], M::None, Imm::None, 0, STRING));
        v.push(f(&format!("{name}d"), &[op + 1], M::None, Imm::None, 0, STRING));
    }
    v
}

pub(crate) fn exits() -> Vec<Form> {
    std::vec![
        f("int3", &[0xCC], M::None, Imm::None, 0, TRAP),
        f("int n", &[0xCD], M::None, Imm::B, 0, TRAP),
        f("into", &[0xCE], M::None, Imm::None, 0, TRAP),
        f("bound", &[0x62], M::Mem, Imm::None, 0, TRAP),
        f("ud2", &[0x0F, 0x0B], M::None, Imm::None, 0, TRAP),
        f("FE /2..7", &[0xFE], M::Fixed(5), Imm::None, 0, TRAP),
        f("C6 /3", &[0xC6], M::Fixed(3), Imm::B, 0, TRAP),
        f("0F A6", &[0x0F, 0xA6], M::None, Imm::None, 0, TRAP),
        f("lea reg", &[0x8D], M::Fixed(0), Imm::None, 0, TRAP),
        f("prefixes", &[0x90], M::None, Imm::None, 0, TRAP | FLOOD),
    ]
}

#[test]
fn bit_instructions_agree_with_unicorn() {
    check_forms(&bits(), 80, 4);
}

#[test]
fn moves_agree_with_unicorn() {
    check_forms(&moves(), 60, 5);
}

#[test]
fn stack_instructions_agree_with_unicorn() {
    check_forms(&stack(), 80, 6);
}

#[test]
fn branches_agree_with_unicorn() {
    check_forms(&branches(), 120, 7);
}

#[test]
fn string_instructions_agree_with_unicorn() {
    check_forms(&strings(), 150, 8);
}

#[test]
fn exits_agree_with_unicorn() {
    check_forms(&exits(), 60, 9);
}

/// Short random sequences: flags and registers flowing from one
/// instruction into the next.
#[test]
fn sequences_agree_with_unicorn() {
    let mut all = arithmetic();
    all.extend(shifts());
    all.extend(multiply_divide());
    all.extend(bits());
    all.extend(moves());
    all.extend(stack());
    // A flag undefined in one is read by the next: only fully defined.
    all.retain(|form| form.undef & !AF == 0);
    check_sequences(&all, 400, 5, 10);
}
