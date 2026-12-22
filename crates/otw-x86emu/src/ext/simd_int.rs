//! The integer MMX/SSE2 operations as pure functions on 64-bit (MMX) or
//! 128-bit (XMM) values: `width` is 64 or 128, lanes in the low bits.

/// `f` over lanes of `lane` bits.
#[inline(always)]
fn map2(a: u128, b: u128, lane: u32, width: u32, f: impl Fn(u64, u64) -> u64) -> u128 {
    let mask = if lane == 64 { u64::MAX } else { (1u64 << lane) - 1 };
    let mut r = 0u128;
    let mut i = 0;
    while i < width {
        let x = (a >> i) as u64 & mask;
        let y = (b >> i) as u64 & mask;
        r |= ((f(x, y) & mask) as u128) << i;
        i += lane;
    }
    r
}

#[inline(always)]
fn sx(v: u64, lane: u32) -> i64 {
    let s = 64 - lane;
    ((v << s) as i64) >> s
}

#[inline(always)]
fn sat_s(v: i64, lane: u32) -> u64 {
    let max = (1i64 << (lane - 1)) - 1;
    v.clamp(-max - 1, max) as u64
}

#[inline(always)]
fn sat_u(v: i64, lane: u32) -> u64 {
    v.clamp(0, (1i64 << lane) - 1) as u64
}

/// Shifts each lane: `kind` 0 right logical, 1 right arithmetic, 2 left.
pub(super) fn shift(a: u128, count: u64, lane: u32, width: u32, kind: u8) -> u128 {
    let zero = map2(a, 0, lane, width, |_, _| 0);
    match kind {
        0 if count >= lane as u64 => zero,
        2 if count >= lane as u64 => zero,
        0 => map2(a, 0, lane, width, |x, _| x >> count),
        2 => map2(a, 0, lane, width, |x, _| x << count),
        _ => {
            let c = count.min(lane as u64 - 1);
            map2(a, 0, lane, width, |x, _| (sx(x, lane) >> c) as u64)
        }
    }
}

/// Narrows the lanes of `a` then of `b`: `from` 16 or 32 bits, `signed`
/// saturation or (bytes from words) unsigned.
pub(super) fn pack(a: u128, b: u128, from: u32, width: u32, signed: bool) -> u128 {
    let to = from / 2;
    let n = width / from;
    let mut r = 0u128;
    for (k, src) in [a, b].into_iter().enumerate() {
        for i in 0..n {
            let v = sx((src >> (i * from)) as u64 & ((1u64 << from) - 1), from);
            let s = if signed { sat_s(v, to) } else { sat_u(v, to) } & ((1u64 << to) - 1);
            r |= (s as u128) << ((k as u32 * n + i) * to);
        }
    }
    r
}

/// Interleaves the low (or `high`) halves' lanes: a0 b0 a1 b1 ...
pub(super) fn unpack(a: u128, b: u128, lane: u32, width: u32, high: bool) -> u128 {
    let n = width / lane / 2;
    let base = if high { n * lane } else { 0 };
    let mask = if lane == 64 { u64::MAX as u128 } else { (1u128 << lane) - 1 };
    let mut r = 0u128;
    for i in 0..n {
        let x = (a >> (base + i * lane)) & mask;
        let y = (b >> (base + i * lane)) & mask;
        r |= x << (2 * i * lane) | y << ((2 * i + 1) * lane);
    }
    r
}

/// The two-operand integer operations of `0F 60`-`FE` (`a` the
/// destination, `b` the source): the result, or `None` when `op` is not
/// one.
pub(super) fn int_op(op: u8, a: u128, b: u128, width: u32) -> Option<u128> {
    let w = width;
    let cnt = b as u64;
    Some(match op {
        0x60 => unpack(a, b, 8, w, false),
        0x61 => unpack(a, b, 16, w, false),
        0x62 => unpack(a, b, 32, w, false),
        0x63 => pack(a, b, 16, w, true),
        0x64 => map2(a, b, 8, w, |x, y| if sx(x, 8) > sx(y, 8) { !0 } else { 0 }),
        0x65 => map2(a, b, 16, w, |x, y| if sx(x, 16) > sx(y, 16) { !0 } else { 0 }),
        0x66 => map2(a, b, 32, w, |x, y| if sx(x, 32) > sx(y, 32) { !0 } else { 0 }),
        0x67 => pack(a, b, 16, w, false),
        0x68 => unpack(a, b, 8, w, true),
        0x69 => unpack(a, b, 16, w, true),
        0x6A => unpack(a, b, 32, w, true),
        0x6B => pack(a, b, 32, w, true),
        0x6C => unpack(a, b, 64, w, false),
        0x6D => unpack(a, b, 64, w, true),
        0x74 => map2(a, b, 8, w, |x, y| if x == y { !0 } else { 0 }),
        0x75 => map2(a, b, 16, w, |x, y| if x == y { !0 } else { 0 }),
        0x76 => map2(a, b, 32, w, |x, y| if x == y { !0 } else { 0 }),
        0xD1 => shift(a, cnt, 16, w, 0),
        0xD2 => shift(a, cnt, 32, w, 0),
        0xD3 => shift(a, cnt, 64, w, 0),
        0xD4 => map2(a, b, 64, w, |x, y| x.wrapping_add(y)),
        0xD5 => map2(a, b, 16, w, |x, y| x.wrapping_mul(y)),
        0xD8 => map2(a, b, 8, w, |x, y| x.saturating_sub(y)),
        0xD9 => map2(a, b, 16, w, |x, y| x.saturating_sub(y)),
        0xDA => map2(a, b, 8, w, |x, y| x.min(y)),
        0xDB => a & b,
        0xDC => map2(a, b, 8, w, |x, y| (x + y).min(0xFF)),
        0xDD => map2(a, b, 16, w, |x, y| (x + y).min(0xFFFF)),
        0xDE => map2(a, b, 8, w, |x, y| x.max(y)),
        0xDF => !a & b,
        0xE0 => map2(a, b, 8, w, |x, y| (x + y + 1) >> 1),
        0xE1 => shift(a, cnt, 16, w, 1),
        0xE2 => shift(a, cnt, 32, w, 1),
        0xE3 => map2(a, b, 16, w, |x, y| (x + y + 1) >> 1),
        0xE4 => map2(a, b, 16, w, |x, y| (x * y) >> 16),
        0xE5 => map2(a, b, 16, w, |x, y| ((sx(x, 16) * sx(y, 16)) >> 16) as u64),
        0xE8 => map2(a, b, 8, w, |x, y| sat_s(sx(x, 8) - sx(y, 8), 8)),
        0xE9 => map2(a, b, 16, w, |x, y| sat_s(sx(x, 16) - sx(y, 16), 16)),
        0xEA => map2(a, b, 16, w, |x, y| if sx(x, 16) < sx(y, 16) { x } else { y }),
        0xEB => a | b,
        0xEC => map2(a, b, 8, w, |x, y| sat_s(sx(x, 8) + sx(y, 8), 8)),
        0xED => map2(a, b, 16, w, |x, y| sat_s(sx(x, 16) + sx(y, 16), 16)),
        0xEE => map2(a, b, 16, w, |x, y| if sx(x, 16) > sx(y, 16) { x } else { y }),
        0xEF => a ^ b,
        0xF1 => shift(a, cnt, 16, w, 2),
        0xF2 => shift(a, cnt, 32, w, 2),
        0xF3 => shift(a, cnt, 64, w, 2),
        0xF4 => map2(a, b, 64, w, |x, y| (x & 0xFFFF_FFFF) * (y & 0xFFFF_FFFF)),
        0xF5 => map2(a, b, 32, w, |x, y| {
            let lo = sx(x & 0xFFFF, 16) * sx(y & 0xFFFF, 16);
            let hi = sx(x >> 16, 16) * sx(y >> 16, 16);
            lo.wrapping_add(hi) as u64
        }),
        0xF6 => map2(a, b, 64, w, |x, y| {
            let mut s = 0u64;
            for i in 0..8 {
                let (p, q) = ((x >> (8 * i)) & 0xFF, (y >> (8 * i)) & 0xFF);
                s += p.abs_diff(q);
            }
            s
        }),
        0xF8 => map2(a, b, 8, w, |x, y| x.wrapping_sub(y)),
        0xF9 => map2(a, b, 16, w, |x, y| x.wrapping_sub(y)),
        0xFA => map2(a, b, 32, w, |x, y| x.wrapping_sub(y)),
        0xFB => map2(a, b, 64, w, |x, y| x.wrapping_sub(y)),
        0xFC => map2(a, b, 8, w, |x, y| x.wrapping_add(y)),
        0xFD => map2(a, b, 16, w, |x, y| x.wrapping_add(y)),
        0xFE => map2(a, b, 32, w, |x, y| x.wrapping_add(y)),
        _ => return None,
    })
}

/// `pshufw`/`pshufd`/`pshuflw`/`pshufhw`: lanes of `lane` bits of `src`
/// picked by 2-bit fields of `imm`, for the four lanes from `first`.
pub(super) fn shuffle4(src: u128, imm: u8, lane: u32, first: u32) -> u128 {
    let mask = (1u128 << lane) - 1;
    let mut r = src;
    for i in 0..4 {
        let pick = ((imm >> (2 * i)) & 3) as u32;
        let v = (src >> ((first + pick) * lane)) & mask;
        let at = (first + i as u32) * lane;
        r = (r & !(mask << at)) | v << at;
    }
    r
}

/// The top bits of each byte (`pmovmskb`).
pub(super) fn byte_mask(v: u128, width: u32) -> u32 {
    let mut m = 0;
    for i in 0..width / 8 {
        m |= (((v >> (8 * i + 7)) & 1) as u32) << i;
    }
    m
}

/// Adjacent pairs of lanes through `f`: those of `a` into the low half,
/// those of `b` into the high (`phaddw` .. `phsubsw`).
fn horizontal(a: u128, b: u128, lane: u32, width: u32, f: impl Fn(u64, u64) -> u64) -> u128 {
    let mask = (1u128 << lane) - 1;
    let half = width / lane / 2;
    let mut r = 0u128;
    for i in 0..2 * half {
        let (src, k) = if i < half { (a, i) } else { (b, i - half) };
        let x = (src >> (2 * k * lane)) & mask;
        let y = (src >> ((2 * k + 1) * lane)) & mask;
        r |= (f(x as u64, y as u64) as u128 & mask) << (i * lane);
    }
    r
}

/// `pshufb`: each byte of `b` picks a byte of `a` (its low 4 bits, 3 for
/// MMX), or zero when its top bit is set.
pub(super) fn pshufb(a: u128, b: u128, width: u32) -> u128 {
    let n = width / 8;
    let mut r = 0u128;
    for i in 0..n {
        let c = (b >> (8 * i)) as u8;
        if c & 0x80 == 0 {
            let v = (a >> (8 * (c as u32 & (n - 1)))) as u8;
            r |= (v as u128) << (8 * i);
        }
    }
    r
}

/// `palignr`: `a` (high) and `b` (low) together, shifted right by `imm`
/// bytes; the low `width` bits.
pub(super) fn palignr(a: u128, b: u128, imm: u8, width: u32) -> u128 {
    let n = width / 8;
    let mut r = 0u128;
    for i in 0..n {
        let at = i + imm as u32;
        let v = if at < n {
            (b >> (8 * at)) as u8
        } else if at < 2 * n {
            (a >> (8 * (at - n))) as u8
        } else {
            0
        };
        r |= (v as u128) << (8 * i);
    }
    r
}

/// The two-operand `0F 38` operations (`a` the destination, `b` the
/// source): SSSE3's on MMX (`width` 64) and XMM, SSE4.1's and `pcmpgtq`
/// (XMM only: the caller checks). `None` when `op` is not one.
pub(super) fn int_op38(op: u8, a: u128, b: u128, width: u32) -> Option<u128> {
    let w = width;
    Some(match op {
        0x00 => pshufb(a, b, w),
        0x01 => horizontal(a, b, 16, w, |x, y| x.wrapping_add(y)),
        0x02 => horizontal(a, b, 32, w, |x, y| x.wrapping_add(y)),
        0x03 => horizontal(a, b, 16, w, |x, y| sat_s(sx(x, 16) + sx(y, 16), 16)),
        0x04 => map2(a, b, 16, w, |x, y| {
            let p = |i: u32| ((x >> (8 * i)) & 0xFF) as i64 * sx((y >> (8 * i)) & 0xFF, 8);
            sat_s(p(0) + p(1), 16)
        }),
        0x05 => horizontal(a, b, 16, w, |x, y| x.wrapping_sub(y)),
        0x06 => horizontal(a, b, 32, w, |x, y| x.wrapping_sub(y)),
        0x07 => horizontal(a, b, 16, w, |x, y| sat_s(sx(x, 16) - sx(y, 16), 16)),
        0x08..=0x0A => {
            let lane = 8 << (op - 0x08);
            map2(a, b, lane, w, |x, y| match sx(y, lane) {
                s if s < 0 => x.wrapping_neg(),
                0 => 0,
                _ => x,
            })
        }
        0x0B => map2(a, b, 16, w, |x, y| ((((sx(x, 16) * sx(y, 16)) >> 14) + 1) >> 1) as u64),
        0x1C..=0x1E => {
            let lane = 8 << (op - 0x1C);
            map2(a, b, lane, w, |_, y| sx(y, lane).unsigned_abs())
        }
        0x28 => map2(a, b, 64, w, |x, y| (x as u32 as i32 as i64).wrapping_mul(y as u32 as i32 as i64) as u64),
        0x29 => map2(a, b, 64, w, |x, y| if x == y { !0 } else { 0 }),
        0x2B => pack(a, b, 32, w, false),
        0x37 => map2(a, b, 64, w, |x, y| if (x as i64) > (y as i64) { !0 } else { 0 }),
        0x38 => map2(a, b, 8, w, |x, y| if sx(x, 8) < sx(y, 8) { x } else { y }),
        0x39 => map2(a, b, 32, w, |x, y| if sx(x, 32) < sx(y, 32) { x } else { y }),
        0x3A => map2(a, b, 16, w, |x, y| x.min(y)),
        0x3B => map2(a, b, 32, w, |x, y| x.min(y)),
        0x3C => map2(a, b, 8, w, |x, y| if sx(x, 8) > sx(y, 8) { x } else { y }),
        0x3D => map2(a, b, 32, w, |x, y| if sx(x, 32) > sx(y, 32) { x } else { y }),
        0x3E => map2(a, b, 16, w, |x, y| x.max(y)),
        0x3F => map2(a, b, 32, w, |x, y| x.max(y)),
        0x40 => map2(a, b, 32, w, |x, y| x.wrapping_mul(y)),
        _ => return None,
    })
}

/// `pmovsx*`/`pmovzx*`: the low lanes of `from` bits of `src` widened to
/// `to` bits, sign- or zero-extended.
pub(super) fn widen(src: u128, from: u32, to: u32, signed: bool) -> u128 {
    let mask = (1u64 << from) - 1;
    let lane = if to == 64 { u64::MAX } else { (1u64 << to) - 1 };
    let mut r = 0u128;
    for i in 0..128 / to {
        let v = (src >> (i * from)) as u64 & mask;
        let v = if signed { sx(v, from) as u64 } else { v };
        r |= ((v & lane) as u128) << (i * to);
    }
    r
}

/// Lanes of `lane` bits from `b` where `pick` says, else from `a`.
pub(super) fn blend(a: u128, b: u128, lane: u32, pick: impl Fn(u32) -> bool) -> u128 {
    let mask = if lane == 64 { u64::MAX as u128 } else { (1u128 << lane) - 1 };
    let mut r = 0u128;
    for i in 0..128 / lane {
        let src = if pick(i) { b } else { a };
        r |= src & (mask << (i * lane));
    }
    r
}

/// `phminposuw`: the least unsigned word (the first of equal ones) and
/// its index above it; the rest zero.
pub(super) fn phminposuw(b: u128) -> u128 {
    let mut best = (0xFFFFu128 + 1, 0u128);
    for i in 0..8 {
        let v = (b >> (16 * i)) & 0xFFFF;
        if v < best.0 {
            best = (v, i);
        }
    }
    best.0 | best.1 << 16
}

/// `mpsadbw`: eight sums of absolute differences between four bytes of
/// `b` (the block `imm` bits 1-0 pick) and four of `a` from byte `i`
/// (from the block bit 2 picks).
pub(super) fn mpsadbw(a: u128, b: u128, imm: u8) -> u128 {
    let byte = |v: u128, i: u32| (v >> (8 * i)) as u8;
    let (oa, ob) = (4 * ((imm as u32 >> 2) & 1), 4 * (imm as u32 & 3));
    let mut r = 0u128;
    for i in 0..8 {
        let s: u32 = (0..4).map(|k| byte(a, oa + i + k).abs_diff(byte(b, ob + k)) as u32).sum();
        r |= (s as u128) << (16 * i);
    }
    r
}
