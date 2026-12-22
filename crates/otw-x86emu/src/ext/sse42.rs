//! SSE4.2's string compares and CRC-32C as pure functions (#1330).
//!
//! `pcmpestri`/`pcmpestrm`/`pcmpistri`/`pcmpistrm` compare the elements
//! of the first operand (`a`, xmm1: a set of characters, ranges, a
//! string or a needle) with those of the second (`b`, xmm2/m128: the
//! string scanned), as imm8 says:
//!
//! - bits 1-0: unsigned bytes, unsigned words, signed bytes, signed
//!   words (16 or 8 elements);
//! - bits 3-2: the aggregation: equal any (`b[j]` is one of `a`), ranges
//!   (`b[j]` lies in one of `a`'s pairs), equal each (`a[i] == b[i]`),
//!   equal ordered (`a` starts at `b[j]`);
//! - bits 5-4: the polarity: as is, negated, as is, negated where `b` is
//!   valid;
//! - bit 6: the index of the most (not least) significant bit, or the
//!   mask as bytes/words (not bits).
//!
//! Elements past an operand's length (explicit: |EAX| and |EDX|, RAX and
//! RDX with REX.W, saturated; implicit: the first zero element) are
//! invalid and compare by the aggregation's fixed rules.

/// The number of elements: 16 bytes or 8 words.
#[inline(always)]
pub(super) fn elements(imm: u8) -> u32 {
    if imm & 1 != 0 {
        8
    } else {
        16
    }
}

/// Element `i` of `v`, signed or not as imm8 says.
#[inline(always)]
fn element(v: u128, i: u32, imm: u8) -> i32 {
    match imm & 3 {
        0 => (v >> (8 * i)) as u8 as i32,
        1 => (v >> (16 * i)) as u16 as i32,
        2 => (v >> (8 * i)) as u8 as i8 as i32,
        _ => (v >> (16 * i)) as u16 as i16 as i32,
    }
}

/// An implicit length: the index of the first zero element, or all.
pub(super) fn implicit_length(v: u128, imm: u8) -> u32 {
    let n = elements(imm);
    (0..n).find(|&i| element(v, i, imm) == 0).unwrap_or(n)
}

/// An explicit length from a (sign-extended) register: its absolute
/// value, at most the number of elements.
pub(super) fn explicit_length(r: i64, imm: u8) -> u32 {
    r.unsigned_abs().min(elements(imm) as u64) as u32
}

/// IntRes2: a bit per element of `b` (equal each: per element pair).
pub(super) fn compare(a: u128, la: u32, b: u128, lb: u32, imm: u8) -> u32 {
    let n = elements(imm);
    let ea = |i: u32| element(a, i, imm);
    let eb = |j: u32| element(b, j, imm);
    let mut r1 = 0u32;
    for j in 0..n {
        let hit = match (imm >> 2) & 3 {
            // Equal any: an invalid element of either matches nothing.
            0 => j < lb && (0..la).any(|i| ea(i) == eb(j)),
            // Ranges: a[2k] <= b[j] <= a[2k + 1], both ends valid.
            1 => j < lb && (0..la / 2).any(|k| ea(2 * k) <= eb(j) && eb(j) <= ea(2 * k + 1)),
            // Equal each: two invalid elements are equal, one is not.
            2 => match (j < la, j < lb) {
                (true, true) => ea(j) == eb(j),
                (false, false) => true,
                _ => false,
            },
            // Equal ordered: past the needle's end matches anything,
            // past the string's (with the needle not ended) nothing.
            _ => (0..n - j).all(|i| match (i < la, j + i < lb) {
                (false, _) => true,
                (true, false) => false,
                (true, true) => ea(i) == eb(j + i),
            }),
        };
        r1 |= (hit as u32) << j;
    }
    let all = (1u32 << n) - 1;
    match (imm >> 4) & 3 {
        1 => r1 ^ all,
        3 => r1 ^ ((1u32 << lb) - 1),
        _ => r1,
    }
}

/// The flags: CF IntRes2 not zero, ZF `b` shorter than the elements, SF
/// `a` shorter, OF IntRes2's bit 0; AF and PF clear.
pub(super) fn flags(res: u32, la: u32, lb: u32, imm: u8) -> u32 {
    use crate::state::flags::*;
    let n = elements(imm);
    let mut f = 0;
    if res != 0 {
        f |= CF;
    }
    if lb < n {
        f |= ZF;
    }
    if la < n {
        f |= SF;
    }
    if res & 1 != 0 {
        f |= OF;
    }
    f
}

/// `pcmp?stri`'s index: of the least (bit 6: most) significant set bit,
/// or the number of elements when none is.
pub(super) fn index(res: u32, imm: u8) -> u32 {
    if res == 0 {
        elements(imm)
    } else if imm & 0x40 != 0 {
        31 - res.leading_zeros()
    } else {
        res.trailing_zeros()
    }
}

/// `pcmp?strm`'s mask: the bits (zero-extended), or (bit 6) each bit as
/// a byte or word of ones.
pub(super) fn mask(res: u32, imm: u8) -> u128 {
    if imm & 0x40 == 0 {
        return res as u128;
    }
    let (n, lane) = if imm & 1 != 0 { (8, 16) } else { (16, 8) };
    let ones = (1u128 << lane) - 1;
    (0..n).filter(|&i| res >> i & 1 != 0).fold(0, |m, i| m | ones << (i * lane))
}

/// CRC-32C (Castagnoli, reflected polynomial 0x82F63B78), a byte at a
/// time, as `crc32` folds them: no inversion before or after.
const CRC32C: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0x82F6_3B78 } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// `crc32`: `crc` with the `bytes` low bytes of `v` folded in, the
/// lowest first.
pub(super) fn crc32c(mut crc: u32, v: u64, bytes: usize) -> u32 {
    for i in 0..bytes {
        let b = (v >> (8 * i)) as u8;
        crc = (crc >> 8) ^ CRC32C[((crc ^ b as u32) & 0xFF) as usize];
    }
    crc
}
