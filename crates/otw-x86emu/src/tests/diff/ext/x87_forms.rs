//! The x87 forms against Unicorn.

use std::format;
use std::vec::Vec;

use super::{check_xforms, k, x, Mt, XForm, XM};

/// Arithmetic and compares with memory and register operands.
pub(super) fn arithmetic() -> Vec<XForm> {
    let names = ["fadd", "fmul", "fcom", "fcomp", "fsub", "fsubr", "fdiv", "fdivr"];
    let mut v = Vec::new();
    for (op, mt, what) in [(0xD8, Mt::F32, "m32"), (0xDC, Mt::F64, "m64"), (0xDA, Mt::I32, "m32int"), (0xDE, Mt::I16, "m16int")] {
        for r in 0..8u8 {
            v.push(x(&format!("{} {what}", names[r as usize]), &[op], XM::Mem(r), mt, 0));
        }
    }
    for r in 0..8u8 {
        v.push(x(&format!("{} st,st(i)", names[r as usize]), &[0xD8, 0xC0 | r << 3], XM::Spread, Mt::F32, 0));
        v.push(x(&format!("DC /{r} st(i),st"), &[0xDC, 0xC0 | r << 3], XM::Spread, Mt::F32, 0));
        if r != 3 {
            v.push(x(&format!("DE /{r} st(i),st; pop"), &[0xDE, 0xC0 | r << 3], XM::Spread, Mt::F32, 0));
        }
    }
    v.push(x("fcompp", &[0xDE, 0xD9], XM::None, Mt::F32, 0));
    v.push(x("fucom", &[0xDD, 0xE0], XM::Spread, Mt::F32, 0));
    v.push(x("fucomp", &[0xDD, 0xE8], XM::Spread, Mt::F32, 0));
    v.push(x("fucompp", &[0xDA, 0xE9], XM::None, Mt::F32, 0));
    v.push(x("fcomi", &[0xDB, 0xF0], XM::Spread, Mt::F32, k::FCOMI));
    v.push(x("fucomi", &[0xDB, 0xE8], XM::Spread, Mt::F32, k::FCOMI));
    v.push(x("fcomip", &[0xDF, 0xF0], XM::Spread, Mt::F32, k::FCOMI));
    v.push(x("fucomip", &[0xDF, 0xE8], XM::Spread, Mt::F32, k::FCOMI));
    v.push(x("fsqrt", &[0xD9, 0xFA], XM::None, Mt::F32, k::NO_CC));
    v.push(x("frndint", &[0xD9, 0xFC], XM::None, Mt::F32, 0));
    v.push(x("fscale", &[0xD9, 0xFD], XM::None, Mt::F32, k::FINITE | k::NO_DENORMAL | k::PC64));
    v.push(x("fxtract", &[0xD9, 0xF4], XM::None, Mt::F32, k::PUSH | k::FINITE | k::NO_DENORMAL));
    v.push(x("fprem", &[0xD9, 0xF8], XM::None, Mt::F32, k::FPREM | k::C1));
    v.push(x("fprem1", &[0xD9, 0xF5], XM::None, Mt::F32, k::FPREM | k::C1));
    v
}

/// Loads, stores, moves, the stack.
pub(super) fn moves() -> Vec<XForm> {
    let mut v = std::vec![
        x("fld m32", &[0xD9], XM::Mem(0), Mt::F32, k::PUSH | k::NO_SNAN),
        x("fld m64", &[0xDD], XM::Mem(0), Mt::F64, k::PUSH | k::NO_SNAN),
        x("fld m80", &[0xDB], XM::Mem(5), Mt::F80, k::PUSH | k::NO_DENORMAL),
        x("fild m16", &[0xDF], XM::Mem(0), Mt::I16, k::PUSH),
        x("fild m32", &[0xDB], XM::Mem(0), Mt::I32, k::PUSH),
        x("fild m64", &[0xDF], XM::Mem(5), Mt::I64, k::PUSH),
        x("fbld", &[0xDF], XM::Mem(4), Mt::Bcd, k::PUSH),
        x("fld st(i)", &[0xD9, 0xC0], XM::Spread, Mt::F32, k::PUSH),
        x("fst m32", &[0xD9], XM::Mem(2), Mt::F32, k::NO_SNAN),
        x("fstp m32", &[0xD9], XM::Mem(3), Mt::F32, k::NO_SNAN),
        x("fst m64", &[0xDD], XM::Mem(2), Mt::F64, k::NO_SNAN),
        x("fstp m64", &[0xDD], XM::Mem(3), Mt::F64, k::NO_SNAN),
        x("fstp m80", &[0xDB], XM::Mem(7), Mt::F80, 0),
        x("fist m16", &[0xDF], XM::Mem(2), Mt::I16, 0),
        x("fistp m16", &[0xDF], XM::Mem(3), Mt::I16, 0),
        x("fist m32", &[0xDB], XM::Mem(2), Mt::I32, 0),
        x("fistp m32", &[0xDB], XM::Mem(3), Mt::I32, 0),
        x("fistp m64", &[0xDF], XM::Mem(7), Mt::I64, 0),
        x("fisttp m16", &[0xDF], XM::Mem(1), Mt::I16, k::SMALL_INT),
        x("fisttp m32", &[0xDB], XM::Mem(1), Mt::I32, k::SMALL_INT),
        x("fisttp m64", &[0xDD], XM::Mem(1), Mt::I64, k::BCD),
        x("fbstp", &[0xDF], XM::Mem(6), Mt::Bcd, k::BCD),
        x("fst st(i)", &[0xDD, 0xD0], XM::Spread, Mt::F32, 0),
        x("fstp st(i)", &[0xDD, 0xD8], XM::Spread, Mt::F32, 0),
        x("fstp1", &[0xD9, 0xD8], XM::Spread, Mt::F32, 0),
        x("fstp8", &[0xDF, 0xD0], XM::Spread, Mt::F32, 0),
        x("fstp9", &[0xDF, 0xD8], XM::Spread, Mt::F32, 0),
        x("fxch", &[0xD9, 0xC8], XM::Spread, Mt::F32, 0),
        x("fxch4", &[0xDD, 0xC8], XM::Spread, Mt::F32, 0),
        x("fxch7", &[0xDF, 0xC8], XM::Spread, Mt::F32, 0),
        x("ffree", &[0xDD, 0xC0], XM::Spread, Mt::F32, 0),
        x("ffreep", &[0xDF, 0xC0], XM::Spread, Mt::F32, 0),
        x("fchs", &[0xD9, 0xE0], XM::None, Mt::F32, 0),
        x("fabs", &[0xD9, 0xE1], XM::None, Mt::F32, 0),
        x("ftst", &[0xD9, 0xE4], XM::None, Mt::F32, 0),
        x("fxam", &[0xD9, 0xE5], XM::None, Mt::F32, k::C1),
        x("fnop", &[0xD9, 0xD0], XM::None, Mt::F32, 0),
        x("fdecstp", &[0xD9, 0xF6], XM::None, Mt::F32, k::NO_CC),
        x("fincstp", &[0xD9, 0xF7], XM::None, Mt::F32, k::NO_CC),
    ];
    for (i, name) in ["fld1", "fldl2t", "fldl2e", "fldpi", "fldlg2", "fldln2", "fldz"].iter().enumerate() {
        v.push(x(name, &[0xD9, 0xE8 + i as u8], XM::None, Mt::F32, k::PUSH | k::NEAREST));
    }
    for (op, cc) in [(0xDA, ["fcmovb", "fcmove", "fcmovbe", "fcmovu"]), (0xDB, ["fcmovnb", "fcmovne", "fcmovnbe", "fcmovnu"])] {
        for (r, name) in cc.iter().enumerate() {
            v.push(x(name, &[op, 0xC0 | (r as u8) << 3], XM::Spread, Mt::F32, 0));
        }
    }
    v
}

/// Control: words, environment, save images.
pub(super) fn control() -> Vec<XForm> {
    std::vec![
        x("fldcw", &[0xD9], XM::Mem(5), Mt::I16, 0),
        x("fnstcw", &[0xD9], XM::Mem(7), Mt::I16, 0),
        x("fnstsw m16", &[0xDD], XM::Mem(7), Mt::I16, 0),
        x("fnstsw ax", &[0xDF, 0xE0], XM::None, Mt::F32, 0),
        x("fnclex", &[0xDB, 0xE2], XM::None, Mt::F32, 0),
        x("fninit", &[0xDB, 0xE3], XM::None, Mt::F32, 0),
        x("fnstenv", &[0xD9], XM::Mem(6), Mt::Image(28), k::IMAGE),
        x("fldenv", &[0xD9], XM::Mem(4), Mt::Image(28), k::IMAGE),
        x("fnsave", &[0xDD], XM::Mem(6), Mt::Image(108), k::IMAGE),
        x("frstor", &[0xDD], XM::Mem(4), Mt::Image(108), k::IMAGE),
        x("fxsave", &[0x0F, 0xAE], XM::Mem(0), Mt::Image(512), k::IMAGE),
        x("fxrstor", &[0x0F, 0xAE], XM::Mem(1), Mt::Image(512), k::IMAGE),
        x("ldmxcsr", &[0x0F, 0xAE], XM::Mem(2), Mt::M32, k::MXCSR),
        x("stmxcsr", &[0x0F, 0xAE], XM::Mem(3), Mt::M32, 0),
    ]
}

/// The transcendental instructions (QEMU: host doubles, so compared to
/// 2^-48), on arguments where they are defined.
pub(super) fn transcendental() -> Vec<XForm> {
    std::vec![
        x("fsin", &[0xD9, 0xFE], XM::None, Mt::F32, k::APPROX | k::MODERATE | k::DOUBLES),
        x("fcos", &[0xD9, 0xFF], XM::None, Mt::F32, k::APPROX | k::MODERATE | k::DOUBLES),
        x("fsincos", &[0xD9, 0xFB], XM::None, Mt::F32, k::APPROX | k::MODERATE | k::DOUBLES | k::PUSH),
        x("fptan", &[0xD9, 0xF2], XM::None, Mt::F32, k::APPROX | k::MODERATE | k::DOUBLES | k::PUSH),
        x("fpatan", &[0xD9, 0xF3], XM::None, Mt::F32, k::APPROX | k::MODERATE | k::DOUBLES),
        x("fyl2x", &[0xD9, 0xF1], XM::None, Mt::F32, k::APPROX | k::MODERATE | k::DOUBLES | k::POSITIVE),
        x("fyl2xp1", &[0xD9, 0xF9], XM::None, Mt::F32, k::APPROX | k::UNIT),
        x("f2xm1", &[0xD9, 0xF0], XM::None, Mt::F32, k::APPROX | k::UNIT),
    ]
}

#[test]
fn x87_arithmetic_agrees_with_unicorn() {
    let done = check_xforms(&arithmetic(), 40, 101);
    assert!(done > 2000, "enough cases ran to their end: {done}");
}

#[test]
fn x87_moves_agree_with_unicorn() {
    check_xforms(&moves(), 40, 102);
}

#[test]
fn x87_control_agrees_with_unicorn() {
    check_xforms(&control(), 60, 103);
}

#[test]
fn x87_transcendental_within_tolerance_of_unicorn() {
    check_xforms(&transcendental(), 60, 104);
}
