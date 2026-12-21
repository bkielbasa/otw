//! Arithmetic and its flags: results and the EFLAGS they set, computed
//! exactly (no lazy flags).
//!
//! Where the manuals leave a flag undefined, the value chosen is noted;
//! the tests do not compare those (`tests::diff` masks them).

use crate::state::flags::*;
use crate::state::Size;

/// ZF, SF and PF of a result.
#[inline(always)]
pub fn szp(r: u64, s: Size) -> u32 {
    let mut f = 0;
    if r & s.mask() == 0 {
        f |= ZF;
    }
    if r & s.sign() != 0 {
        f |= SF;
    }
    if (r as u8).count_ones() & 1 == 0 {
        f |= PF;
    }
    f
}

/// `a + b + c`: the result and its six flags.
#[inline(always)]
pub fn add(a: u64, b: u64, c: u64, s: Size) -> (u64, u32) {
    let full = a as u128 + b as u128 + c as u128;
    let r = full as u64 & s.mask();
    let mut f = szp(r, s);
    if full > s.mask() as u128 {
        f |= CF;
    }
    if (a ^ r) & (b ^ r) & s.sign() != 0 {
        f |= OF;
    }
    if (a ^ b ^ r) & 0x10 != 0 {
        f |= AF;
    }
    (r, f)
}

/// `a - b - c`: the result and its six flags.
#[inline(always)]
pub fn sub(a: u64, b: u64, c: u64, s: Size) -> (u64, u32) {
    let r = a.wrapping_sub(b).wrapping_sub(c) & s.mask();
    let mut f = szp(r, s);
    if b as u128 + c as u128 > a as u128 {
        f |= CF;
    }
    if (a ^ b) & (a ^ r) & s.sign() != 0 {
        f |= OF;
    }
    if (a ^ b ^ r) & 0x10 != 0 {
        f |= AF;
    }
    (r, f)
}

/// A logical result: CF, OF cleared; AF (undefined) cleared.
#[inline(always)]
pub fn logic(r: u64, s: Size) -> (u64, u32) {
    let r = r & s.mask();
    (r, szp(r, s))
}

/// The eight operations of opcodes 00-3F and group 1, by number: add, or,
/// adc, sbb, and, sub, xor, cmp. `cf`: the carry in.
#[inline(always)]
pub fn arith(op: u8, a: u64, b: u64, cf: u64, s: Size) -> (u64, u32) {
    match op {
        0 => add(a, b, 0, s),
        1 => logic(a | b, s),
        2 => add(a, b, cf, s),
        3 => sub(a, b, cf, s),
        4 => logic(a & b, s),
        5 | 7 => sub(a, b, 0, s),
        _ => logic(a ^ b, s),
    }
}

/// `inc` (`dec` when `down`): CF as it was (in `old`).
#[inline(always)]
pub fn inc_dec(a: u64, down: bool, old: u32, s: Size) -> (u64, u32) {
    let (r, f) = if down { sub(a, 1, 0, s) } else { add(a, 1, 0, s) };
    (r, (f & !CF) | (old & CF))
}

/// The shifts and rotates of group 2, by ModRM `reg` (rol, ror, rcl,
/// rcr, shl, shr, sal, sar), of `a` by the masked count `count` (not 0).
/// The new EFLAGS from `old`.
///
/// Undefined and chosen: OF for counts above 1 (computed as for 1); AF
/// of the shifts (cleared); CF of `shl`/`shr` of a byte or word by more
/// than its width (the bit shifted out last, 0 past the width).
pub fn shift(op: u8, a: u64, count: u32, old: u32, s: Size) -> (u64, u32) {
    let bits = s.bits();
    let m = s.mask();
    let msb = |v: u64| (v >> (bits - 1)) & 1;
    match op {
        0 => {
            let n = count % bits;
            let r = if n == 0 { a } else { ((a << n) | (a >> (bits - n))) & m };
            let cf = r & 1;
            let of = msb(r) ^ cf;
            (r, (old & !(CF | OF)) | cf as u32 | (of as u32) << 11)
        }
        1 => {
            let n = count % bits;
            let r = if n == 0 { a } else { ((a >> n) | (a << (bits - n))) & m };
            let cf = msb(r);
            let of = msb(r) ^ ((r >> (bits - 2)) & 1);
            (r, (old & !(CF | OF)) | cf as u32 | (of as u32) << 11)
        }
        2 | 3 => {
            let n = match s {
                Size::B => count % 9,
                Size::W => count % 17,
                _ => count,
            };
            let mut cf = (old & CF) as u64;
            let mut r = a;
            let mut of = msb(a) ^ cf; // rcr: before the rotation
            for _ in 0..n {
                if op == 2 {
                    let out = msb(r);
                    r = ((r << 1) | cf) & m;
                    cf = out;
                } else {
                    let out = r & 1;
                    r = (r >> 1) | (cf << (bits - 1));
                    cf = out;
                }
            }
            if op == 2 {
                of = msb(r) ^ cf;
            }
            (r, (old & !(CF | OF)) | cf as u32 | (of as u32) << 11)
        }
        4 | 6 => {
            let r = if count >= 64 { 0 } else { (a << count) & m };
            let cf = if count <= bits { (a >> (bits - count)) & 1 } else { 0 };
            let of = msb(r) ^ cf;
            (r, (old & !ARITH) | szp(r, s) | cf as u32 | (of as u32) << 11)
        }
        5 => {
            let r = if count >= 64 { 0 } else { a >> count };
            let cf = if count - 1 >= 64 { 0 } else { (a >> (count - 1)) & 1 };
            let of = msb(a);
            (r, (old & !ARITH) | szp(r, s) | cf as u32 | (of as u32) << 11)
        }
        _ => {
            let x = s.sext(a) as i64;
            let r = (x >> count.min(63)) as u64 & m;
            let cf = ((x >> (count - 1).min(63)) & 1) as u32;
            (r, (old & !ARITH) | szp(r, s) | cf)
        }
    }
}

/// `shld` (`shrd` when `right`) of `dest` with bits of `src` by the
/// masked count `n` (not 0). Undefined and chosen: a word shifted by
/// more than 16 (through dest:src:dest); OF for counts above 1 (the
/// sign's change); AF cleared.
pub fn double_shift(right: bool, dest: u64, src: u64, n: u32, old: u32, s: Size) -> (u64, u32) {
    let bits = s.bits();
    let m = s.mask();
    let (r, cf) = if s == Size::W && n > 16 {
        // Through the 48 bits dest:src:dest.
        let v = (dest as u128) << 32 | (src as u128) << 16 | dest as u128;
        if right {
            ((v >> n) as u64 & m, ((v >> (n - 1)) & 1) as u32)
        } else {
            ((v << n >> 32) as u64 & m, ((v << (n - 1) >> 47) & 1) as u32)
        }
    } else if right {
        let v = (src as u128) << bits | dest as u128;
        ((v >> n) as u64 & m, ((dest >> (n - 1)) & 1) as u32)
    } else {
        let v = (dest as u128) << bits | src as u128;
        ((v << n >> bits) as u64 & m, ((dest >> (bits - n)) & 1) as u32)
    };
    let of = ((r ^ dest) >> (bits - 1)) & 1;
    (r, (old & !ARITH) | szp(r, s) | cf | (of as u32) << 11)
}

/// `daa` (`das` when `down`) on AL with EFLAGS `old`: AL and the flags
/// (OF undefined: cleared).
pub fn decimal_adjust(al: u8, old: u32, down: bool) -> (u8, u32) {
    let old_cf = old & CF != 0;
    let mut al_new = al;
    let mut cf = false;
    let mut af = false;
    if al & 0x0F > 9 || old & AF != 0 {
        let (v, carry) = if down { al.overflowing_sub(6) } else { al.overflowing_add(6) };
        al_new = v;
        cf = old_cf || carry;
        af = true;
    }
    if al > 0x99 || old_cf {
        al_new = if down { al_new.wrapping_sub(0x60) } else { al_new.wrapping_add(0x60) };
        cf = true;
    } else if !down {
        cf = false;
    }
    let mut f = szp(al_new as u64, Size::B);
    if cf {
        f |= CF;
    }
    if af {
        f |= AF;
    }
    (al_new, (old & !ARITH) | f)
}

/// `aaa` (`aas` when `down`) on AX: AX and the flags (OF, SF, ZF, PF
/// undefined: from AL, as `szp`, OF cleared).
pub fn ascii_adjust(ax: u16, old: u32, down: bool) -> (u16, u32) {
    let al = ax as u8;
    let (ax, adjusted) = if al & 0x0F > 9 || old & AF != 0 {
        let ax = if down { ax.wrapping_sub(6).wrapping_sub(0x100) } else { ax.wrapping_add(0x106) };
        (ax, true)
    } else {
        (ax, false)
    };
    let ax = ax & 0xFF0F;
    let mut f = szp(ax as u64 & 0xFF, Size::B);
    if adjusted {
        f |= CF | AF;
    }
    (ax, (old & !ARITH) | f)
}
