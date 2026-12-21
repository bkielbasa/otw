//! Instruction forms and how a case of one is made: prefixes, ModRM/SIB,
//! displacement and immediate drawn at random; the arithmetic forms.

use std::format;
use std::string::String;
use std::vec::Vec;

use super::{check_forms, random_value, Rng, State, CODE, REGIONS};
use crate::flags::*;

/// ModRM, when the form has one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum M {
    None,
    /// Any ModRM byte.
    Any,
    /// The `reg` field fixed (a group's /n); any r/m.
    Fixed(u8),
    /// A memory operand only (any `reg`).
    Mem,
    /// A memory operand and `reg` fixed.
    MemFixed(u8),
}

/// The immediate after ModRM.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Imm {
    None,
    B,
    W,
    /// 32 bits, 16 with a 66 prefix.
    Z,
    /// `enter`: 16 + 8 bits.
    Enter,
    /// A memory offset: 32 bits, 16 with a 67 prefix.
    Moffs,
}

// Form kinds.
pub(crate) const BRANCH: u32 = 1;
pub(crate) const STRING: u32 = 2;
pub(crate) const NO66: u32 = 4;
pub(crate) const NO67: u32 = 8;
pub(crate) const LOCK: u32 = 0x10;
pub(crate) const RMW: u32 = 0x20;
/// Ends with an exit (int3, int n, ud2, ...).
pub(crate) const TRAP: u32 = 0x40;
/// shld/shrd: with 16-bit operands, counts above 16 are undefined.
pub(crate) const DSHIFT: u32 = 0x80;
/// popf: TF cleared in the value popped (Unicorn would trap).
pub(crate) const POPF: u32 = 0x100;
/// div/idiv: EDX small half the time, so that some do not fault.
pub(crate) const DIV: u32 = 0x200;
/// Not in random sequences (reads flags others leave undefined).
pub(crate) const NOSEQ: u32 = 0x400;
/// Many redundant prefixes (the 15-byte limit).
pub(crate) const FLOOD: u32 = 0x800;

#[derive(Clone)]
pub(crate) struct Form {
    pub name: String,
    pub op: Vec<u8>,
    /// How many consecutive values the last opcode byte takes (`50+r`).
    pub spread: u8,
    pub modrm: M,
    pub imm: Imm,
    /// Flags left undefined: not compared.
    pub undef: u32,
    pub kind: u32,
}

pub(crate) fn f(name: &str, op: &[u8], modrm: M, imm: Imm, undef: u32, kind: u32) -> Form {
    Form { name: String::from(name), op: op.to_vec(), spread: 1, modrm, imm, undef, kind }
}

/// A form whose last opcode byte runs over `spread` values.
pub(crate) fn fs(name: &str, op: &[u8], spread: u8, modrm: M, imm: Imm, undef: u32, kind: u32) -> Form {
    Form { spread, ..f(name, op, modrm, imm, undef, kind) }
}

impl Form {
    pub fn until_end(&self) -> bool {
        self.kind & STRING != 0
    }
    pub fn rmw(&self) -> bool {
        self.kind & RMW != 0
    }
    /// `cmps`: either operand's read may fault first.
    pub fn any_read(&self) -> bool {
        self.kind & STRING != 0 && matches!(self.op[0], 0xA6 | 0xA7)
    }
    /// Fit for random sequences.
    pub fn straight(&self) -> bool {
        self.kind & (BRANCH | STRING | TRAP | POPF | DSHIFT | DIV | NOSEQ | FLOOD) == 0
    }

    /// One case: the instruction's bytes in `state.code` and the
    /// registers or memory it needs.
    pub fn generate(&self, rng: &mut Rng, state: &mut State) {
        let has_modrm = self.modrm != M::None;
        let mut code = Vec::new();
        let mut prefixes = Vec::new();
        let o16 = self.kind & NO66 == 0 && rng.chance(20);
        if o16 {
            prefixes.push(0x66);
        }
        let a16 = (has_modrm || self.kind & STRING != 0 || self.imm == Imm::Moffs || self.op == [0xD7] || self.op[0] & 0xFC == 0xE0)
            && self.kind & NO67 == 0
            && rng.chance(12);
        if a16 {
            prefixes.push(0x67);
        }
        if (has_modrm || self.kind & STRING != 0 || self.imm == Imm::Moffs) && rng.chance(15) {
            prefixes.push(rng.pick(&[0x26, 0x2E, 0x36, 0x3E, 0x64, 0x65]));
        }
        let lock = self.kind & LOCK != 0 && rng.chance(30);
        if lock {
            prefixes.push(0xF0);
        }
        if self.kind & STRING != 0 && rng.chance(60) {
            prefixes.push(rng.pick(&[0xF2, 0xF3]));
            let count = rng.below(24) as u32;
            state.regs[1] = if a16 { (state.regs[1] & !0xFFFF) | count } else { count };
        }
        if self.kind & FLOOD != 0 {
            for _ in 0..rng.below(17) {
                prefixes.push(rng.pick(&[0x26, 0x3E, 0x66]));
            }
        }
        // Prefixes in any order.
        for i in (1..prefixes.len()).rev() {
            prefixes.swap(i, rng.below(i as u64 + 1) as usize);
        }
        code.extend_from_slice(&prefixes);
        code.extend_from_slice(&self.op);
        if self.spread > 1 {
            *code.last_mut().unwrap() += rng.below(self.spread as u64) as u8;
        }
        if has_modrm {
            let memory_only = lock || matches!(self.modrm, M::Mem | M::MemFixed(_));
            let mode = if memory_only { rng.below(3) as u8 } else { rng.pick(&[0u8, 0, 1, 1, 2, 3, 3, 3]) };
            let reg = match self.modrm {
                M::Fixed(r) | M::MemFixed(r) => r,
                _ => rng.below(8) as u8,
            };
            let rm = rng.below(8) as u8;
            code.push(mode << 6 | reg << 3 | rm);
            if mode != 3 {
                address_bytes(rng, &mut code, mode, rm, a16);
            }
        }
        let small = self.kind & DSHIFT != 0 && o16;
        match self.imm {
            Imm::None => {}
            Imm::B if small => code.push(rng.below(17) as u8),
            Imm::B => code.push(rng.next() as u8),
            // (Only `ret imm16`: QEMU sign-extends it, CPUs do not.)
            Imm::W => code.extend_from_slice(&(rng.next() as u16 & 0x7FFF).to_le_bytes()),
            Imm::Z if o16 => code.extend_from_slice(&(rng.next() as u16).to_le_bytes()),
            Imm::Z => code.extend_from_slice(&(rng.next() as u32).to_le_bytes()),
            Imm::Enter => {
                code.extend_from_slice(&(rng.below(0x40) as u16).to_le_bytes());
                code.push(rng.pick(&[0u8, 0, 1, 2, 3, 5, 33]));
            }
            Imm::Moffs => {
                let at = random_value(rng);
                if a16 {
                    code.extend_from_slice(&(at as u16).to_le_bytes());
                } else {
                    code.extend_from_slice(&at.to_le_bytes());
                }
            }
        }
        if small {
            state.regs[1] = (state.regs[1] & !0xFF) | rng.below(17) as u32;
        }
        if self.kind & DIV != 0 && rng.chance(50) {
            state.regs[2] = rng.below(4) as u32;
        }
        if self.kind & POPF != 0 {
            let sp = state.regs[4] as u64;
            let (start, len, _) = REGIONS[3];
            if sp >= start && sp + 1 < start + len {
                state.memory[3][(sp + 1 - start) as usize] &= !1;
            }
        }
        state.code_at = if rng.chance(8) {
            // Across the end of the code page into an unmapped one.
            CODE + 0x1000 - 1 - rng.below(code.len() as u64)
        } else {
            super::CODE_AT
        };
        state.code = code;
    }
}

/// SIB and displacement for a memory ModRM: displacements mostly small or
/// pointing into the regions.
fn address_bytes(rng: &mut Rng, code: &mut Vec<u8>, mode: u8, rm: u8, a16: bool) {
    if a16 {
        match mode {
            0 if rm == 6 => code.extend_from_slice(&(random_value(rng) as u16).to_le_bytes()),
            1 => code.push(rng.next() as u8),
            2 => code.extend_from_slice(&(random_value(rng) as u16).to_le_bytes()),
            _ => {}
        }
        return;
    }
    let mut base = rm;
    if rm == 4 {
        let mut sib = rng.next() as u8;
        if rng.chance(40) {
            sib = (sib & 0xC7) | 4 << 3;
        }
        base = sib & 7;
        code.push(sib);
    }
    match mode {
        0 if base == 5 => code.extend_from_slice(&random_value(rng).to_le_bytes()),
        1 => code.push(rng.next() as u8),
        2 => {
            let disp = if rng.chance(70) { (rng.below(0x200) as i32 - 0x100) as u32 } else { random_value(rng) };
            code.extend_from_slice(&disp.to_le_bytes());
        }
        _ => {}
    }
}

/// Opcodes 00-3F's six forms, group 1, inc/dec, not/neg, test, xadd,
/// cmpxchg, the decimal adjustments and the flag instructions.
pub(crate) fn arithmetic() -> Vec<Form> {
    let mut v = Vec::new();
    let names = ["add", "or", "adc", "sbb", "and", "sub", "xor", "cmp"];
    for kind in 0..8u8 {
        let undef = if matches!(kind, 1 | 4 | 6) { AF } else { 0 };
        let writes = if kind != 7 { RMW | LOCK } else { 0 };
        let n = names[kind as usize];
        v.push(f(&format!("{n} Eb,Gb"), &[kind * 8], M::Any, Imm::None, undef, writes));
        v.push(f(&format!("{n} Ev,Gv"), &[kind * 8 + 1], M::Any, Imm::None, undef, writes));
        v.push(f(&format!("{n} Gb,Eb"), &[kind * 8 + 2], M::Any, Imm::None, undef, 0));
        v.push(f(&format!("{n} Gv,Ev"), &[kind * 8 + 3], M::Any, Imm::None, undef, 0));
        v.push(f(&format!("{n} AL,Ib"), &[kind * 8 + 4], M::None, Imm::B, undef, 0));
        v.push(f(&format!("{n} eAX,Iz"), &[kind * 8 + 5], M::None, Imm::Z, undef, 0));
        for (op, imm) in [(0x80, Imm::B), (0x81, Imm::Z), (0x82, Imm::B), (0x83, Imm::B)] {
            let kinds = if op == 0x82 { writes & !LOCK } else { writes };
            v.push(f(&format!("{n} {op:02X} /{kind}"), &[op], M::Fixed(kind), imm, undef, kinds));
        }
    }
    v.push(f("test Eb,Gb", &[0x84], M::Any, Imm::None, AF, 0));
    v.push(f("test Ev,Gv", &[0x85], M::Any, Imm::None, AF, 0));
    v.push(f("test AL,Ib", &[0xA8], M::None, Imm::B, AF, 0));
    v.push(f("test eAX,Iz", &[0xA9], M::None, Imm::Z, AF, 0));
    v.push(fs("inc r", &[0x40], 8, M::None, Imm::None, 0, 0));
    v.push(fs("dec r", &[0x48], 8, M::None, Imm::None, 0, 0));
    for (op, size) in [(0xFE, "b"), (0xFF, "v")] {
        v.push(f(&format!("inc E{size}"), &[op], M::Fixed(0), Imm::None, 0, RMW | LOCK));
        v.push(f(&format!("dec E{size}"), &[op], M::Fixed(1), Imm::None, 0, RMW | LOCK));
    }
    for (op, imm, size) in [(0xF6, Imm::B, "b"), (0xF7, Imm::Z, "v")] {
        v.push(f(&format!("test E{size},I /0"), &[op], M::Fixed(0), imm, AF, 0));
        // (/1, test's alias, and lock neg: QEMU differs from CPUs.)
        v.push(f(&format!("not E{size}"), &[op], M::Fixed(2), Imm::None, 0, RMW | LOCK));
        v.push(f(&format!("neg E{size}"), &[op], M::Fixed(3), Imm::None, 0, RMW));
    }
    v.push(f("xadd Eb,Gb", &[0x0F, 0xC0], M::Any, Imm::None, 0, RMW | LOCK));
    v.push(f("xadd Ev,Gv", &[0x0F, 0xC1], M::Any, Imm::None, 0, RMW | LOCK));
    v.push(f("cmpxchg Eb,Gb", &[0x0F, 0xB0], M::Any, Imm::None, 0, RMW | LOCK));
    v.push(f("cmpxchg Ev,Gv", &[0x0F, 0xB1], M::Any, Imm::None, 0, RMW | LOCK));
    v.push(f("cmpxchg8b", &[0x0F, 0xC7], M::MemFixed(1), Imm::None, 0, RMW | LOCK | NOSEQ));
    v.push(f("daa", &[0x27], M::None, Imm::None, OF, NOSEQ));
    v.push(f("das", &[0x2F], M::None, Imm::None, OF, NOSEQ));
    v.push(f("aaa", &[0x37], M::None, Imm::None, OF | SF | ZF | PF, NOSEQ));
    v.push(f("aas", &[0x3F], M::None, Imm::None, OF | SF | ZF | PF, NOSEQ));
    v.push(f("aam", &[0xD4], M::None, Imm::B, OF | AF | CF, NOSEQ));
    v.push(f("aad", &[0xD5], M::None, Imm::B, OF | AF | CF, NOSEQ));
    v.push(f("salc", &[0xD6], M::None, Imm::None, 0, 0));
    for (op, name) in [(0x98, "cwde"), (0x99, "cdq"), (0xF5, "cmc"), (0xF8, "clc"), (0xF9, "stc"), (0xFC, "cld"), (0xFD, "std"), (0x9E, "sahf"), (0x9F, "lahf")] {
        v.push(f(name, &[op], M::None, Imm::None, 0, 0));
    }
    v
}

/// Group 2 (by 1, CL, an immediate) and the double shifts.
pub(crate) fn shifts() -> Vec<Form> {
    let mut v = Vec::new();
    let names = ["rol", "ror", "rcl", "rcr", "shl", "shr", "sal", "sar"];
    for r in 0..8u8 {
        let rotate = r < 4;
        for (op, imm, by) in [(0xD0, Imm::None, "1"), (0xD1, Imm::None, "1"), (0xD2, Imm::None, "CL"), (0xD3, Imm::None, "CL"), (0xC0, Imm::B, "Ib"), (0xC1, Imm::B, "Ib")] {
            let by_one = op == 0xD0 || op == 0xD1;
            let undef = match (rotate, by_one) {
                (true, true) => 0,
                (true, false) => OF,
                (false, true) => AF,
                (false, false) => OF | AF,
            };
            v.push(f(&format!("{} {op:02X} by {by}", names[r as usize]), &[op], M::Fixed(r), imm, undef, RMW));
        }
    }
    v.push(f("shld Ib", &[0x0F, 0xA4], M::Any, Imm::B, OF | AF, RMW | DSHIFT));
    v.push(f("shld CL", &[0x0F, 0xA5], M::Any, Imm::None, OF | AF, RMW | DSHIFT));
    v.push(f("shrd Ib", &[0x0F, 0xAC], M::Any, Imm::B, OF | AF, RMW | DSHIFT));
    v.push(f("shrd CL", &[0x0F, 0xAD], M::Any, Imm::None, OF | AF, RMW | DSHIFT));
    v
}

/// mul, imul (one, two, three operands), div, idiv.
pub(crate) fn multiply_divide() -> Vec<Form> {
    let product = SF | ZF | AF | PF;
    let mut v = Vec::new();
    for (op, size) in [(0xF6, "b"), (0xF7, "v")] {
        v.push(f(&format!("mul E{size}"), &[op], M::Fixed(4), Imm::None, product, 0));
        v.push(f(&format!("imul E{size}"), &[op], M::Fixed(5), Imm::None, product, 0));
        v.push(f(&format!("div E{size}"), &[op], M::Fixed(6), Imm::None, ARITH, DIV));
        v.push(f(&format!("idiv E{size}"), &[op], M::Fixed(7), Imm::None, ARITH, DIV));
    }
    v.push(f("imul Gv,Ev,Iz", &[0x69], M::Any, Imm::Z, product, 0));
    v.push(f("imul Gv,Ev,Ib", &[0x6B], M::Any, Imm::B, product, 0));
    v.push(f("imul Gv,Ev", &[0x0F, 0xAF], M::Any, Imm::None, product, 0));
    v
}

#[test]
fn arithmetic_agrees_with_unicorn() {
    let done = check_forms(&arithmetic(), 60, 1);
    assert!(done > 1000, "enough cases ran to their end: {done}");
}

#[test]
fn shifts_agree_with_unicorn() {
    check_forms(&shifts(), 60, 2);
}

#[test]
fn multiply_and_divide_agree_with_unicorn() {
    check_forms(&multiply_divide(), 120, 3);
}
