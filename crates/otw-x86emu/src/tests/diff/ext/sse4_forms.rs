//! SSE3, SSSE3, SSE4.1 and SSE4.2 (#1330) against Unicorn, in 32-bit
//! and 64-bit mode (`long64`'s REX prefixes: XMM8-15, REX.W's
//! `pextrq`/`pinsrq`, 64-bit `crc32`; `pcmpestri` with REX.W only on
//! lengths whose upper half is the sign: QEMU 5.0 reads EAX/EDX), but for
//! the SSSE3 forms on MMX registers in 64-bit mode (QEMU 5.0 takes REX.R
//! and REX.B into their register numbers and writes past its MMX
//! registers; `ext_sse4` pins the low three bits).
//!
//! Not compared, besides what `ext` lists: TOP and the tags after the
//! SSSE3 forms on MMX registers (QEMU 5.0 does not enter MMX mode there,
//! the CPUs do); the horizontal sums of one register with itself (QEMU
//! writes the destination while it reads the source): never generated;
//! NaN lanes of the horizontal
//! sums and dot products (two NaNs meet in one addition; QEMU picks by
//! the x87's rule): never generated, `ext_sse4` pins them; explicit
//! string lengths of i32::MIN or i64::MIN (QEMU 5.0's absolute value of
//! them is negative and it reads past its registers: Unicorn crashes):
//! never generated, `ext_sse4` has them; the "equal ordered" string
//! compares (QEMU 5.0 drops the partial match at the operand's end that
//! the CPUs report): never generated, `measured_sse4` replays the CPU's.

use std::format;
use std::vec::Vec;

use super::long64::check_xforms64;
use super::{check_xforms, k, x, Lanes, Mt, XForm, XM};

fn int(mut f: XForm) -> XForm {
    f.lanes = Lanes::Int;
    f
}

fn imm(mut f: XForm) -> XForm {
    f.imm = true;
    f
}

/// SSE3's floating-point forms and moves.
pub(super) fn sse3() -> Vec<XForm> {
    std::vec![
        x("addsubpd", &[0x66, 0x0F, 0xD0], XM::Any, Mt::M128, k::PD),
        x("addsubps", &[0xF2, 0x0F, 0xD0], XM::Any, Mt::M128, 0),
        x("haddpd", &[0x66, 0x0F, 0x7C], XM::Any, Mt::M128, k::PD | k::NO_NAN),
        x("haddps", &[0xF2, 0x0F, 0x7C], XM::Any, Mt::M128, k::NO_NAN),
        x("hsubpd", &[0x66, 0x0F, 0x7D], XM::Any, Mt::M128, k::PD | k::NO_NAN),
        x("hsubps", &[0xF2, 0x0F, 0x7D], XM::Any, Mt::M128, k::NO_NAN),
        x("movsldup", &[0xF3, 0x0F, 0x12], XM::Any, Mt::M128, 0),
        x("movshdup", &[0xF3, 0x0F, 0x16], XM::Any, Mt::M128, 0),
        x("movddup", &[0xF2, 0x0F, 0x12], XM::Any, Mt::M64, k::PD),
        int(x("lddqu", &[0xF2, 0x0F, 0xF0], XM::MemAny, Mt::M128, 0)),
    ]
}

/// SSSE3: each `0F 38` form on MMX and XMM registers, `palignr`.
pub(super) fn ssse3() -> Vec<XForm> {
    let mut v = Vec::new();
    for op in (0x00..=0x0Bu8).chain(0x1C..=0x1E) {
        let distinct = if matches!(op, 0x01..=0x03 | 0x05..=0x07) { k::DISTINCT } else { 0 };
        v.push(int(x(&format!("ssse3 0F 38 {op:02X}"), &[0x0F, 0x38, op], XM::Any, Mt::M64, k::MMX | k::NO_MMX_MODE | distinct)));
        v.push(int(x(&format!("ssse3 66 0F 38 {op:02X}"), &[0x66, 0x0F, 0x38, op], XM::Any, Mt::M128, distinct)));
    }
    v.push(int(imm(x("palignr mm", &[0x0F, 0x3A, 0x0F], XM::Any, Mt::M64, k::MMX | k::NO_MMX_MODE))));
    v.push(int(imm(x("palignr xmm", &[0x66, 0x0F, 0x3A, 0x0F], XM::Any, Mt::M128, 0))));
    v
}

/// SSE4.1's integer forms, blends, extracts and inserts; `pcmpgtq`.
pub(super) fn sse41_integer() -> Vec<XForm> {
    let mut v = Vec::new();
    for op in [0x10u8, 0x14, 0x15, 0x17, 0x28, 0x29, 0x2B, 0x37, 0x38, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41] {
        v.push(int(x(&format!("66 0F 38 {op:02X}"), &[0x66, 0x0F, 0x38, op], XM::Any, Mt::M128, 0)));
    }
    for (op, mem) in [(0x20u8, Mt::M64), (0x21, Mt::M32), (0x22, Mt::I16), (0x23, Mt::M64), (0x24, Mt::M32), (0x25, Mt::M64)] {
        v.push(int(x(&format!("pmovsx 66 0F 38 {op:02X}"), &[0x66, 0x0F, 0x38, op], XM::Any, mem, 0)));
        v.push(int(x(&format!("pmovzx 66 0F 38 {:02X}", op + 0x10), &[0x66, 0x0F, 0x38, op + 0x10], XM::Any, mem, 0)));
    }
    v.push(int(x("movntdqa", &[0x66, 0x0F, 0x38, 0x2A], XM::MemAny, Mt::M128, 0)));
    for (name, op, mem) in [
        ("blendps", 0x0Cu8, Mt::M128),
        ("blendpd", 0x0D, Mt::M128),
        ("pblendw", 0x0E, Mt::M128),
        ("pextrb", 0x14, Mt::I16),
        ("pextrw", 0x15, Mt::I16),
        ("pextrd", 0x16, Mt::M32),
        ("extractps", 0x17, Mt::M32),
        ("pinsrb", 0x20, Mt::I16),
        ("insertps", 0x21, Mt::M32),
        ("pinsrd", 0x22, Mt::M32),
        ("mpsadbw", 0x42, Mt::M128),
    ] {
        v.push(int(imm(x(name, &[0x66, 0x0F, 0x3A, op], XM::Any, mem, 0))));
    }
    v
}

/// SSE4.1's rounds and dot products.
pub(super) fn sse41_float() -> Vec<XForm> {
    std::vec![
        imm(x("roundps", &[0x66, 0x0F, 0x3A, 0x08], XM::Any, Mt::M128, 0)),
        imm(x("roundpd", &[0x66, 0x0F, 0x3A, 0x09], XM::Any, Mt::M128, k::PD)),
        imm(x("roundss", &[0x66, 0x0F, 0x3A, 0x0A], XM::Any, Mt::M32, 0)),
        imm(x("roundsd", &[0x66, 0x0F, 0x3A, 0x0B], XM::Any, Mt::M64, k::PD)),
        imm(x("dpps", &[0x66, 0x0F, 0x3A, 0x40], XM::Any, Mt::M128, k::NO_NAN)),
        imm(x("dppd", &[0x66, 0x0F, 0x3A, 0x41], XM::Any, Mt::M128, k::PD | k::NO_NAN)),
    ]
}

/// SSE4.2's string compares and `crc32` (`popcnt` is with the integer
/// forms).
pub(super) fn sse42() -> Vec<XForm> {
    let mut v = Vec::new();
    for (name, op) in [("pcmpestrm", 0x60u8), ("pcmpestri", 0x61), ("pcmpistrm", 0x62), ("pcmpistri", 0x63)] {
        v.push(int(imm(x(name, &[0x66, 0x0F, 0x3A, op], XM::Any, Mt::M128, k::STRINGS))));
    }
    v.push(int(x("crc32 r/m8", &[0xF2, 0x0F, 0x38, 0xF0], XM::Any, Mt::I16, 0)));
    v.push(int(x("crc32 r/m32", &[0xF2, 0x0F, 0x38, 0xF1], XM::Any, Mt::M32, 0)));
    v.push(int(x("crc32 r/m16", &[0x66, 0xF2, 0x0F, 0x38, 0xF1], XM::Any, Mt::I16, 0)));
    v
}

#[test]
fn sse3_agrees_with_unicorn() {
    let done = check_xforms(&sse3(), 60, 401);
    assert!(done > 400, "enough cases ran to their end: {done}");
    check_xforms64(&sse3(), 30, 411);
}

#[test]
fn ssse3_agrees_with_unicorn() {
    check_xforms(&ssse3(), 40, 402);
    // (Not the MMX forms: with REX.R or REX.B QEMU 5.0 takes MMX register
    // 8-15 past its x87 registers, into the XMM registers and MXCSR.)
    let xmm: Vec<XForm> = ssse3().into_iter().filter(|f| f.kind & k::MMX == 0).collect();
    check_xforms64(&xmm, 20, 412);
}

#[test]
fn sse41_integer_agrees_with_unicorn() {
    check_xforms(&sse41_integer(), 40, 403);
    check_xforms64(&sse41_integer(), 25, 413);
}

#[test]
fn sse41_rounds_and_dot_products_agree_with_unicorn() {
    check_xforms(&sse41_float(), 80, 404);
    check_xforms64(&sse41_float(), 30, 414);
}

/// Every imm8 of the four string compares comes up (600 cases each).
#[test]
fn sse42_agrees_with_unicorn() {
    let done = check_xforms(&sse42(), 600, 405);
    assert!(done > 3000, "enough cases ran to their end: {done}");
    check_xforms64(&sse42(), 200, 415);
}
