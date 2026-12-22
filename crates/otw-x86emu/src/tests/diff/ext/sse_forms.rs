//! The MMX, SSE and SSE2 forms against Unicorn.

use std::format;
use std::vec::Vec;

use super::{check_xforms, k, x, Lanes, Mt, XForm, XM};

fn int(mut f: XForm) -> XForm {
    f.lanes = Lanes::Int;
    f
}

fn imm(mut f: XForm) -> XForm {
    f.imm = true;
    f
}

/// The floating-point arithmetic: packed and scalar, singles and doubles.
pub(super) fn float_arith() -> Vec<XForm> {
    let mut v = Vec::new();
    for (op, name) in [(0x58, "add"), (0x59, "mul"), (0x5C, "sub"), (0x5D, "min"), (0x5E, "div"), (0x5F, "max"), (0x51, "sqrt")] {
        // (min/max under DAZ: QEMU returns a denormal operand as it was.)
        let d = if op == 0x5D || op == 0x5F { k::NO_DAZ } else { 0 };
        v.push(x(&format!("{name}ps"), &[0x0F, op], XM::Any, Mt::M128, d));
        v.push(x(&format!("{name}pd"), &[0x66, 0x0F, op], XM::Any, Mt::M128, k::PD | d));
        v.push(x(&format!("{name}ss"), &[0xF3, 0x0F, op], XM::Any, Mt::M32, d));
        v.push(x(&format!("{name}sd"), &[0xF2, 0x0F, op], XM::Any, Mt::M64, k::PD | d));
    }
    v.push(imm(x("cmpps", &[0x0F, 0xC2], XM::Any, Mt::M128, k::IMM8)));
    v.push(imm(x("cmppd", &[0x66, 0x0F, 0xC2], XM::Any, Mt::M128, k::PD | k::IMM8)));
    v.push(imm(x("cmpss", &[0xF3, 0x0F, 0xC2], XM::Any, Mt::M32, k::IMM8)));
    v.push(imm(x("cmpsd", &[0xF2, 0x0F, 0xC2], XM::Any, Mt::M64, k::PD | k::IMM8)));
    v.push(x("rcpps", &[0x0F, 0x53], XM::Any, Mt::M128, k::RCP | k::NEAREST));
    v.push(x("rcpss", &[0xF3, 0x0F, 0x53], XM::Any, Mt::M32, k::RCP | k::NEAREST));
    v.push(x("rsqrtps", &[0x0F, 0x52], XM::Any, Mt::M128, k::RCP | k::NEAREST));
    v.push(x("rsqrtss", &[0xF3, 0x0F, 0x52], XM::Any, Mt::M32, k::RCP | k::NEAREST));
    v.push(x("comiss", &[0x0F, 0x2F], XM::Any, Mt::M32, 0));
    v.push(x("ucomiss", &[0x0F, 0x2E], XM::Any, Mt::M32, 0));
    v.push(x("comisd", &[0x66, 0x0F, 0x2F], XM::Any, Mt::M64, k::PD));
    v.push(x("ucomisd", &[0x66, 0x0F, 0x2E], XM::Any, Mt::M64, k::PD));
    v
}

/// Conversions.
pub(super) fn conversions() -> Vec<XForm> {
    std::vec![
        x("cvtpi2ps", &[0x0F, 0x2A], XM::RegAny, Mt::M64, k::MMX),
        x("cvtpi2pd", &[0x66, 0x0F, 0x2A], XM::RegAny, Mt::M64, k::MMX),
        x("cvtsi2ss", &[0xF3, 0x0F, 0x2A], XM::Any, Mt::M32, 0),
        x("cvtsi2sd", &[0xF2, 0x0F, 0x2A], XM::Any, Mt::M32, k::PD),
        x("cvttps2pi", &[0x0F, 0x2C], XM::Any, Mt::M64, k::MMX),
        x("cvtps2pi", &[0x0F, 0x2D], XM::Any, Mt::M64, k::MMX),
        x("cvttpd2pi", &[0x66, 0x0F, 0x2C], XM::Any, Mt::M128, k::MMX | k::PD),
        x("cvtpd2pi", &[0x66, 0x0F, 0x2D], XM::Any, Mt::M128, k::MMX | k::PD),
        x("cvttss2si", &[0xF3, 0x0F, 0x2C], XM::Any, Mt::M32, 0),
        x("cvtss2si", &[0xF3, 0x0F, 0x2D], XM::Any, Mt::M32, 0),
        x("cvttsd2si", &[0xF2, 0x0F, 0x2C], XM::Any, Mt::M64, k::PD),
        x("cvtsd2si", &[0xF2, 0x0F, 0x2D], XM::Any, Mt::M64, k::PD),
        x("cvtps2pd", &[0x0F, 0x5A], XM::Any, Mt::M64, 0),
        x("cvtpd2ps", &[0x66, 0x0F, 0x5A], XM::Any, Mt::M128, k::PD),
        x("cvtss2sd", &[0xF3, 0x0F, 0x5A], XM::Any, Mt::M32, 0),
        x("cvtsd2ss", &[0xF2, 0x0F, 0x5A], XM::Any, Mt::M64, k::PD),
        int(x("cvtdq2ps", &[0x0F, 0x5B], XM::Any, Mt::M128, 0)),
        x("cvtps2dq", &[0x66, 0x0F, 0x5B], XM::Any, Mt::M128, 0),
        x("cvttps2dq", &[0xF3, 0x0F, 0x5B], XM::Any, Mt::M128, 0),
        x("cvttpd2dq", &[0x66, 0x0F, 0xE6], XM::Any, Mt::M128, k::PD),
        int(x("cvtdq2pd", &[0xF3, 0x0F, 0xE6], XM::Any, Mt::M64, 0)),
        x("cvtpd2dq", &[0xF2, 0x0F, 0xE6], XM::Any, Mt::M128, k::PD),
    ]
}

/// Moves, logic, shuffles of float lanes.
pub(super) fn float_moves() -> Vec<XForm> {
    let mut v = std::vec![
        x("movups", &[0x0F, 0x10], XM::Any, Mt::M128, 0),
        x("movupd", &[0x66, 0x0F, 0x10], XM::Any, Mt::M128, k::PD),
        x("movss", &[0xF3, 0x0F, 0x10], XM::Any, Mt::M32, 0),
        x("movsd", &[0xF2, 0x0F, 0x10], XM::Any, Mt::M64, k::PD),
        x("movups st", &[0x0F, 0x11], XM::Any, Mt::M128, 0),
        x("movupd st", &[0x66, 0x0F, 0x11], XM::Any, Mt::M128, k::PD),
        x("movss st", &[0xF3, 0x0F, 0x11], XM::Any, Mt::M32, 0),
        x("movsd st", &[0xF2, 0x0F, 0x11], XM::Any, Mt::M64, k::PD),
        x("movlps/movhlps", &[0x0F, 0x12], XM::Any, Mt::M64, 0),
        x("movlpd", &[0x66, 0x0F, 0x12], XM::MemAny, Mt::M64, k::PD),
        x("movlps st", &[0x0F, 0x13], XM::MemAny, Mt::M64, 0),
        x("movlpd st", &[0x66, 0x0F, 0x13], XM::MemAny, Mt::M64, k::PD),
        x("movhps/movlhps", &[0x0F, 0x16], XM::Any, Mt::M64, 0),
        x("movhpd", &[0x66, 0x0F, 0x16], XM::MemAny, Mt::M64, k::PD),
        x("movhps st", &[0x0F, 0x17], XM::MemAny, Mt::M64, 0),
        x("movhpd st", &[0x66, 0x0F, 0x17], XM::MemAny, Mt::M64, k::PD),
        x("unpcklps", &[0x0F, 0x14], XM::Any, Mt::M128, 0),
        x("unpcklpd", &[0x66, 0x0F, 0x14], XM::Any, Mt::M128, k::PD),
        x("unpckhps", &[0x0F, 0x15], XM::Any, Mt::M128, 0),
        x("unpckhpd", &[0x66, 0x0F, 0x15], XM::Any, Mt::M128, k::PD),
        x("movaps", &[0x0F, 0x28], XM::Any, Mt::M128, 0),
        x("movapd", &[0x66, 0x0F, 0x28], XM::Any, Mt::M128, k::PD),
        x("movaps st", &[0x0F, 0x29], XM::Any, Mt::M128, 0),
        x("movapd st", &[0x66, 0x0F, 0x29], XM::Any, Mt::M128, k::PD),
        x("movntps", &[0x0F, 0x2B], XM::MemAny, Mt::M128, 0),
        x("movntpd", &[0x66, 0x0F, 0x2B], XM::MemAny, Mt::M128, k::PD),
        x("movmskps", &[0x0F, 0x50], XM::RegAny, Mt::M128, 0),
        x("movmskpd", &[0x66, 0x0F, 0x50], XM::RegAny, Mt::M128, k::PD),
        imm(x("shufps", &[0x0F, 0xC6], XM::Any, Mt::M128, 0)),
        imm(x("shufpd", &[0x66, 0x0F, 0xC6], XM::Any, Mt::M128, k::PD)),
    ];
    for (op, name) in [(0x54, "and"), (0x55, "andn"), (0x56, "or"), (0x57, "xor")] {
        v.push(x(&format!("{name}ps"), &[0x0F, op], XM::Any, Mt::M128, 0));
        v.push(x(&format!("{name}pd"), &[0x66, 0x0F, op], XM::Any, Mt::M128, k::PD));
    }
    v
}

/// The integer forms, MMX (no prefix) and SSE2 (66).
pub(super) fn integer() -> Vec<XForm> {
    let ops: Vec<u8> = (0x60..=0x6B).chain(0x74..=0x76).chain(0xD1..=0xD5).chain(0xD8..=0xE5).chain(0xE8..=0xEF).chain(0xF1..=0xF6).chain(0xF8..=0xFE).collect();
    let mut v = Vec::new();
    for op in ops {
        v.push(int(x(&format!("mmx 0F {op:02X}"), &[0x0F, op], XM::Any, Mt::M64, k::MMX)));
        v.push(int(x(&format!("sse2 66 0F {op:02X}"), &[0x66, 0x0F, op], XM::Any, Mt::M128, 0)));
    }
    v.push(int(x("punpcklqdq", &[0x66, 0x0F, 0x6C], XM::Any, Mt::M128, 0)));
    v.push(int(x("punpckhqdq", &[0x66, 0x0F, 0x6D], XM::Any, Mt::M128, 0)));
    v
}

/// Integer moves, shuffles, inserts, masks, shifts by immediates.
pub(super) fn integer_moves() -> Vec<XForm> {
    let mut v = std::vec![
        int(x("movd mm,r/m32", &[0x0F, 0x6E], XM::Any, Mt::M32, k::MMX)),
        int(x("movd xmm,r/m32", &[0x66, 0x0F, 0x6E], XM::Any, Mt::M32, 0)),
        int(x("movd r/m32,mm", &[0x0F, 0x7E], XM::Any, Mt::M32, k::MMX)),
        int(x("movd r/m32,xmm", &[0x66, 0x0F, 0x7E], XM::Any, Mt::M32, 0)),
        int(x("movq xmm,xmm/m64", &[0xF3, 0x0F, 0x7E], XM::Any, Mt::M64, 0)),
        int(x("movq mm,mm/m64", &[0x0F, 0x6F], XM::Any, Mt::M64, k::MMX)),
        int(x("movdqa", &[0x66, 0x0F, 0x6F], XM::Any, Mt::M128, 0)),
        int(x("movdqu", &[0xF3, 0x0F, 0x6F], XM::Any, Mt::M128, 0)),
        int(x("movq mm/m64,mm", &[0x0F, 0x7F], XM::Any, Mt::M64, k::MMX)),
        int(x("movdqa st", &[0x66, 0x0F, 0x7F], XM::Any, Mt::M128, 0)),
        int(x("movdqu st", &[0xF3, 0x0F, 0x7F], XM::Any, Mt::M128, 0)),
        int(x("movq xmm/m64,xmm", &[0x66, 0x0F, 0xD6], XM::Any, Mt::M64, 0)),
        int(x("movq2dq", &[0xF3, 0x0F, 0xD6], XM::RegAny, Mt::M64, k::MMX)),
        int(x("movdq2q", &[0xF2, 0x0F, 0xD6], XM::RegAny, Mt::M64, k::MMX)),
        int(x("movntq", &[0x0F, 0xE7], XM::MemAny, Mt::M64, k::MMX)),
        int(x("movntdq", &[0x66, 0x0F, 0xE7], XM::MemAny, Mt::M128, 0)),
        int(x("movnti", &[0x0F, 0xC3], XM::MemAny, Mt::M32, 0)),
        int(imm(x("pshufw", &[0x0F, 0x70], XM::Any, Mt::M64, k::MMX))),
        int(imm(x("pshufd", &[0x66, 0x0F, 0x70], XM::Any, Mt::M128, 0))),
        int(imm(x("pshufhw", &[0xF3, 0x0F, 0x70], XM::Any, Mt::M128, 0))),
        int(imm(x("pshuflw", &[0xF2, 0x0F, 0x70], XM::Any, Mt::M128, 0))),
        int(imm(x("pinsrw mm", &[0x0F, 0xC4], XM::Any, Mt::I16, k::MMX))),
        int(imm(x("pinsrw xmm", &[0x66, 0x0F, 0xC4], XM::Any, Mt::I16, 0))),
        int(imm(x("pextrw mm", &[0x0F, 0xC5], XM::RegAny, Mt::M64, k::MMX))),
        int(imm(x("pextrw xmm", &[0x66, 0x0F, 0xC5], XM::RegAny, Mt::M128, 0))),
        int(x("pmovmskb mm", &[0x0F, 0xD7], XM::RegAny, Mt::M64, k::MMX)),
        int(x("pmovmskb xmm", &[0x66, 0x0F, 0xD7], XM::RegAny, Mt::M128, 0)),
        int(x("maskmovq", &[0x0F, 0xF7], XM::RegAny, Mt::M64, k::MMX | k::EDI_DATA)),
        int(x("maskmovdqu", &[0x66, 0x0F, 0xF7], XM::RegAny, Mt::M128, k::EDI_DATA)),
        int(x("emms", &[0x0F, 0x77], XM::None, Mt::M64, k::MMX)),
    ];
    for (op, rs) in [(0x71u8, &[2u8, 4, 6][..]), (0x72, &[2, 4, 6]), (0x73, &[2, 6])] {
        for &r in rs {
            v.push(int(imm(x(&format!("mmx 0F {op:02X} /{r}"), &[0x0F, op], XM::Reg(r), Mt::M64, k::MMX))));
            v.push(int(imm(x(&format!("sse2 0F {op:02X} /{r}"), &[0x66, 0x0F, op], XM::Reg(r), Mt::M128, 0))));
        }
    }
    v.push(int(imm(x("psrldq", &[0x66, 0x0F, 0x73], XM::Reg(3), Mt::M128, 0))));
    v.push(int(imm(x("pslldq", &[0x66, 0x0F, 0x73], XM::Reg(7), Mt::M128, 0))));
    v
}

#[test]
fn sse_float_arithmetic_agrees_with_unicorn() {
    let done = check_xforms(&float_arith(), 40, 201);
    assert!(done > 800, "enough cases ran to their end: {done}");
}

#[test]
fn sse_conversions_agree_with_unicorn() {
    check_xforms(&conversions(), 50, 202);
}

#[test]
fn sse_float_moves_agree_with_unicorn() {
    check_xforms(&float_moves(), 30, 203);
}

#[test]
fn mmx_and_sse2_integer_agree_with_unicorn() {
    check_xforms(&integer(), 25, 204);
}

#[test]
fn mmx_and_sse2_integer_moves_agree_with_unicorn() {
    check_xforms(&integer_moves(), 30, 205);
}
