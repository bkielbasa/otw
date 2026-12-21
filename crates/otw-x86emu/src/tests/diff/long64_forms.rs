//! The forms run in 64-bit mode: part 1's (but those 64-bit mode does
//! not have), the 64-bit ones, and the opcodes that are `#UD` there.

use std::vec::Vec;

use super::forms::{arithmetic, f, multiply_divide, shifts, Form, Imm, M, LOCK, NOSEQ, RMW, TRAP};
use super::forms_more::{bits, branches, exits, moves, stack, strings};
use super::long64::{check_forms, check_sequences, ALIGN16, REXW};
use crate::flags::*;

/// Opcodes 64-bit mode does not have (and 40-4F: REX there).
fn gone(form: &Form) -> bool {
    crate::long::invalid_in_long(form.op[0]) || form.op[0] & 0xF0 == 0x40
}

fn in_long(forms: Vec<Form>) -> Vec<Form> {
    forms.into_iter().filter(|form| !gone(form)).collect()
}

fn only64() -> Vec<Form> {
    std::vec![
        f("movsxd", &[0x63], M::Any, Imm::None, 0, 0),
        f("cmpxchg16b", &[0x0F, 0xC7], M::MemFixed(1), Imm::None, 0, RMW | LOCK | NOSEQ | REXW | ALIGN16),
    ]
}

/// Each opcode 64-bit mode does not have: `#UD`, as on Unicorn.
fn invalid() -> Vec<Form> {
    let mut v = Vec::new();
    for op in [0x06u8, 0x07, 0x0E, 0x16, 0x17, 0x1E, 0x1F, 0x27, 0x2F, 0x37, 0x3F, 0x60, 0x61, 0x82, 0x9A, 0xCE, 0xD4, 0xD5, 0xD6, 0xEA] {
        let imm = match op {
            0x82 | 0xD4 | 0xD5 => Imm::B,
            0x9A | 0xEA => Imm::Z,
            _ => Imm::None,
        };
        let modrm = if op == 0x82 { M::Any } else { M::None };
        v.push(f(&std::format!("{op:02X} in 64-bit mode"), &[op], modrm, imm, 0, TRAP));
    }
    v
}

#[test]
fn arithmetic_agrees_with_unicorn_in_64_bit_mode() {
    let done = check_forms(&in_long(arithmetic()), 60, 101);
    assert!(done > 1000, "enough cases ran to their end: {done}");
}

#[test]
fn shifts_agree_with_unicorn_in_64_bit_mode() {
    check_forms(&shifts(), 60, 102);
}

#[test]
fn multiply_and_divide_agree_with_unicorn_in_64_bit_mode() {
    check_forms(&multiply_divide(), 120, 103);
}

#[test]
fn bits_and_moves_agree_with_unicorn_in_64_bit_mode() {
    let mut forms = in_long(bits());
    forms.extend(in_long(moves()));
    forms.extend(only64());
    check_forms(&forms, 80, 104);
}

#[test]
fn stack_and_branches_agree_with_unicorn_in_64_bit_mode() {
    let mut forms = in_long(stack());
    forms.extend(branches());
    check_forms(&forms, 100, 105);
}

#[test]
fn strings_agree_with_unicorn_in_64_bit_mode() {
    check_forms(&strings(), 150, 106);
}

#[test]
fn exits_agree_with_unicorn_in_64_bit_mode() {
    let mut forms = in_long(exits());
    forms.extend(invalid());
    check_forms(&forms, 40, 107);
}

#[test]
fn sequences_agree_with_unicorn_in_64_bit_mode() {
    let mut all = in_long(arithmetic());
    all.extend(shifts());
    all.extend(multiply_divide());
    all.extend(in_long(bits()));
    all.extend(in_long(moves()));
    all.extend(in_long(stack()));
    all.extend(only64());
    all.retain(|form| form.undef & !AF == 0);
    check_sequences(&all, 400, 5, 108);
}
