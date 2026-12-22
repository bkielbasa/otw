//! IEEE binary floating point in software, as x86 does it: single,
//! double and x87 extended formats, the four rounding modes, x87 precision
//! control, tininess detected after rounding, and the six exception flags
//! (the bits of the x87 status word and of MXCSR).
//!
//! Operations work on [`Num`] (an unpacked operand) and give an exact or
//! sticky result ([`Exact`]) that [`round`] turns into a value of the
//! target [`Format`]. NaN operands are the caller's: x87 and SSE choose
//! the NaN they return differently.

/// Exception flags (the low six bits of FSW and MXCSR).
pub mod flag {
    /// Invalid operation.
    pub const IE: u8 = 0x01;
    /// Denormal operand.
    pub const DE: u8 = 0x02;
    /// Division by zero.
    pub const ZE: u8 = 0x04;
    /// Overflow.
    pub const OE: u8 = 0x08;
    /// Underflow.
    pub const UE: u8 = 0x10;
    /// Precision (inexact).
    pub const PE: u8 = 0x20;
    /// The three detected before computing.
    pub const PRE: u8 = IE | DE | ZE;
}

/// A rounding mode, as FCW.RC and MXCSR.RC encode it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Round {
    Nearest = 0,
    Down = 1,
    Up = 2,
    Zero = 3,
}

impl Round {
    #[inline(always)]
    pub fn from_bits(rc: u32) -> Self {
        match rc & 3 {
            0 => Round::Nearest,
            1 => Round::Down,
            2 => Round::Up,
            _ => Round::Zero,
        }
    }
}

/// A target format: significant bits (with the leading one) and the
/// exponent range of normal numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub precision: u32,
    pub emin: i32,
    pub emax: i32,
}

pub const F32: Format = Format { precision: 24, emin: -126, emax: 127 };
pub const F64: Format = Format { precision: 53, emin: -1022, emax: 1023 };
pub const F80: Format = Format { precision: 64, emin: -16382, emax: 16383 };
/// No exponent limits: the x87's result for an unmasked overflow or
/// underflow, before its exponent is scaled by 24576.
pub const UNBOUNDED: Format = Format { precision: 64, emin: -(1 << 24), emax: 1 << 24 };

impl Format {
    /// The x87's format under precision control `pc` (FCW bits 8-9):
    /// the significand cut, the extended exponent range kept.
    pub fn x87(pc: u16) -> Format {
        let precision = match pc & 3 {
            0 => 24,
            2 => 53,
            _ => 64,
        };
        Format { precision, ..F80 }
    }
}

/// An x87 register's bits: the 64-bit significand (explicit integer bit)
/// and sign and exponent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct X80 {
    pub sig: u64,
    pub se: u16,
}

impl X80 {
    pub const fn new(se: u16, sig: u64) -> Self {
        X80 { sig, se }
    }
    /// The real indefinite: the default NaN.
    pub const INDEFINITE: X80 = X80::new(0xFFFF, 0xC000_0000_0000_0000);
    pub const ZERO: X80 = X80::new(0, 0);
    pub const ONE: X80 = X80::new(0x3FFF, 1 << 63);
    #[inline(always)]
    pub fn sign(self) -> bool {
        self.se & 0x8000 != 0
    }
    #[inline(always)]
    pub fn exp(self) -> u16 {
        self.se & 0x7FFF
    }
    pub fn with_sign(self, sign: bool) -> X80 {
        X80 { se: (self.se & 0x7FFF) | (sign as u16) << 15, ..self }
    }
    pub fn to_bytes(self) -> [u8; 10] {
        let mut b = [0u8; 10];
        b[..8].copy_from_slice(&self.sig.to_le_bytes());
        b[8..].copy_from_slice(&self.se.to_le_bytes());
        b
    }
    pub fn from_bytes(b: &[u8]) -> X80 {
        let mut s = [0u8; 8];
        s.copy_from_slice(&b[..8]);
        X80 { sig: u64::from_le_bytes(s), se: u16::from_le_bytes([b[8], b[9]]) }
    }
}

/// What an operand is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Zero,
    Finite,
    Inf,
    QNaN,
    SNaN,
    /// An x87 encoding no CPU since the 387 takes: pseudo-NaN,
    /// pseudo-infinity, unnormal (an invalid operand).
    Unsupported,
}

/// An unpacked operand. A finite one is `sig * 2^(exp - 63)` with bit 63
/// of `sig` set (denormals normalized, `denormal` set). A NaN keeps its
/// significand as an x87 register would (bit 62 the quiet bit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Num {
    pub sign: bool,
    pub kind: Kind,
    pub exp: i32,
    pub sig: u64,
    pub denormal: bool,
}

impl Num {
    pub const fn zero(sign: bool) -> Num {
        Num { sign, kind: Kind::Zero, exp: 0, sig: 0, denormal: false }
    }
    pub const fn inf(sign: bool) -> Num {
        Num { sign, kind: Kind::Inf, exp: 0, sig: 1 << 63, denormal: false }
    }
    pub const fn one(sign: bool) -> Num {
        Num { sign, kind: Kind::Finite, exp: 0, sig: 1 << 63, denormal: false }
    }
    #[inline(always)]
    pub fn is_nan(&self) -> bool {
        matches!(self.kind, Kind::QNaN | Kind::SNaN)
    }
    /// A finite value from an integer (exact).
    pub fn from_int(v: i64) -> Num {
        if v == 0 {
            return Num::zero(false);
        }
        let m = v.unsigned_abs();
        let lz = m.leading_zeros();
        Num { sign: v < 0, kind: Kind::Finite, exp: 63 - lz as i32, sig: m << lz, denormal: false }
    }
    /// A finite value `sig * 2^(exp - 127)`, normalized and cut to 64
    /// bits (exact when the low bits are zero).
    pub fn from_wide(sign: bool, exp: i32, sig: u128) -> Num {
        if sig == 0 {
            return Num::zero(sign);
        }
        let lz = sig.leading_zeros() as i32;
        Num { sign, kind: Kind::Finite, exp: exp - lz, sig: ((sig << lz) >> 64) as u64, denormal: false }
    }
}

/// Unpacks a single.
pub fn unpack32(v: u32) -> Num {
    let sign = v >> 31 != 0;
    let e = ((v >> 23) & 0xFF) as i32;
    let frac = (v & 0x7F_FFFF) as u64;
    match (e, frac) {
        (0, 0) => Num::zero(sign),
        (0, _) => {
            let lz = frac.leading_zeros() as i32;
            Num { sign, kind: Kind::Finite, exp: -126 - (lz - 40), sig: frac << lz, denormal: true }
        }
        (0xFF, 0) => Num::inf(sign),
        (0xFF, _) => nan(sign, 1 << 63 | frac << 40),
        _ => Num { sign, kind: Kind::Finite, exp: e - 127, sig: 1 << 63 | frac << 40, denormal: false },
    }
}

/// Unpacks a double.
pub fn unpack64(v: u64) -> Num {
    let sign = v >> 63 != 0;
    let e = ((v >> 52) & 0x7FF) as i32;
    let frac = v & ((1 << 52) - 1);
    match (e, frac) {
        (0, 0) => Num::zero(sign),
        (0, _) => {
            let lz = frac.leading_zeros() as i32;
            Num { sign, kind: Kind::Finite, exp: -1022 - (lz - 11), sig: frac << lz, denormal: true }
        }
        (0x7FF, 0) => Num::inf(sign),
        (0x7FF, _) => nan(sign, 1 << 63 | frac << 11),
        _ => Num { sign, kind: Kind::Finite, exp: e - 1023, sig: 1 << 63 | frac << 11, denormal: false },
    }
}

/// Unpacks an x87 register. Pseudo-denormals (exponent 0, integer bit
/// set) are denormal operands of exponent -16382.
pub fn unpack80(v: X80) -> Num {
    let sign = v.sign();
    let e = v.exp() as i32;
    let int = v.sig >> 63 != 0;
    match e {
        0 if v.sig == 0 => Num::zero(sign),
        0 => {
            let lz = v.sig.leading_zeros() as i32;
            Num { sign, kind: Kind::Finite, exp: -16382 - lz, sig: v.sig << lz, denormal: true }
        }
        0x7FFF if !int => Num { sign, kind: Kind::Unsupported, exp: 0, sig: v.sig, denormal: false },
        0x7FFF if v.sig << 1 == 0 => Num::inf(sign),
        0x7FFF => nan(sign, v.sig),
        _ if !int => Num { sign, kind: Kind::Unsupported, exp: 0, sig: v.sig, denormal: false },
        _ => Num { sign, kind: Kind::Finite, exp: e - 16383, sig: v.sig, denormal: false },
    }
}

fn nan(sign: bool, sig: u64) -> Num {
    let kind = if sig & (1 << 62) != 0 { Kind::QNaN } else { Kind::SNaN };
    Num { sign, kind, exp: 0, sig, denormal: false }
}

/// A NaN (quieted), a zero or an infinity in x87 format.
pub fn special80(n: Num) -> X80 {
    let s = (n.sign as u16) << 15;
    match n.kind {
        Kind::Zero => X80::new(s, 0),
        Kind::Inf => X80::new(s | 0x7FFF, 1 << 63),
        _ => X80::new(s | 0x7FFF, n.sig | 3 << 62),
    }
}

/// A NaN (quieted, its significand cut), zero or infinity as a single.
pub fn special32(n: Num) -> u32 {
    let s = (n.sign as u32) << 31;
    match n.kind {
        Kind::Zero => s,
        Kind::Inf => s | 0x7F80_0000,
        _ => s | 0x7FC0_0000 | ((n.sig >> 40) as u32 & 0x7F_FFFF),
    }
}

/// The same as a double.
pub fn special64(n: Num) -> u64 {
    let s = (n.sign as u64) << 63;
    match n.kind {
        Kind::Zero => s,
        Kind::Inf => s | 0x7FF0_0000_0000_0000,
        _ => s | 0x7FF8_0000_0000_0000 | ((n.sig >> 11) & ((1 << 52) - 1)),
    }
}

/// The result of an operation before rounding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exact {
    Zero(bool),
    Inf(bool),
    /// An invalid operation (`inf - inf`, `0 * inf`, ...): the default NaN.
    Invalid,
    /// A finite nonzero divided by zero: an infinity and ZE.
    DivZero(bool),
    /// `sig * 2^(exp - 127)`, the lowest bit sticky (set when anything
    /// was cut below it).
    Value { sign: bool, exp: i32, sig: u128 },
}

/// A rounded finite result (or an infinity from an overflow).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rounded {
    pub sign: bool,
    /// The value is `sig * 2^(exp - precision + 1)`; for a normal one bit
    /// `precision - 1` of `sig` is set; a denormal's `exp` is `emin` and
    /// that bit clear; zero is `sig == 0`.
    pub exp: i32,
    pub sig: u64,
    pub precision: u32,
    pub inf: bool,
    /// OE, UE (tiny and inexact), PE.
    pub flags: u8,
    /// Tiny (after rounding): UE when underflow is unmasked even if exact.
    pub tiny: bool,
    /// The magnitude was rounded up (x87's C1).
    pub up: bool,
}

/// `sig >> shift` rounded; whether anything was cut, whether it rounded up.
#[inline(always)]
fn round_shift(sig: u128, shift: i32, rc: Round, sign: bool) -> (u128, bool, bool) {
    let (kept, rem_nonzero, half, above_half) = if shift >= 129 {
        (0, sig != 0, false, false)
    } else if shift == 128 {
        let half = sig >> 127 != 0;
        (0, sig != 0, half, half && sig << 1 != 0)
    } else if shift <= 0 {
        return (sig << (-shift) as u32, false, false);
    } else {
        let s = shift as u32;
        let rem = sig & ((1u128 << s) - 1);
        let h = 1u128 << (s - 1);
        (sig >> s, rem != 0, rem >= h, rem > h)
    };
    let inc = match rc {
        Round::Nearest => above_half || (half && !above_half && rem_nonzero && kept & 1 != 0),
        Round::Zero => false,
        Round::Up => !sign && rem_nonzero,
        Round::Down => sign && rem_nonzero,
    };
    (kept + inc as u128, rem_nonzero, inc)
}

/// Rounds `sig * 2^(exp - 127)` (`sig` nonzero) to `fmt`.
pub fn round(fmt: Format, rc: Round, sign: bool, exp: i32, sig: u128) -> Rounded {
    debug_assert!(sig != 0);
    let lz = sig.leading_zeros() as i32;
    let sig = sig << lz;
    // Now the value is in [2^exp, 2^(exp + 1)).
    let exp = exp - lz;
    let p = fmt.precision as i32;
    let tiny = exp < fmt.emin && {
        let (m, _, _) = round_shift(sig, 128 - p, rc, sign);
        !(exp == fmt.emin - 1 && m >> p != 0)
    };
    let keep = if exp >= fmt.emin { p } else { p - (fmt.emin - exp) };
    let (mut m, inexact, up) = round_shift(sig, 128 - keep, rc, sign);
    let mut lsb = exp - keep + 1;
    let mut flags = 0;
    if inexact {
        flags |= flag::PE;
        if tiny {
            flags |= flag::UE;
        }
    }
    let mut out = Rounded { sign, exp: fmt.emin, sig: 0, precision: fmt.precision, inf: false, flags, tiny, up };
    if m == 0 {
        return out;
    }
    if m >> p != 0 {
        m >>= 1;
        lsb += 1;
    }
    let lead = 127 - m.leading_zeros() as i32;
    let e = lsb + lead;
    if e > fmt.emax {
        out.flags |= flag::OE | flag::PE;
        let to_inf = match rc {
            Round::Nearest => true,
            Round::Zero => false,
            Round::Up => !sign,
            Round::Down => sign,
        };
        out.up = to_inf;
        if to_inf {
            out.inf = true;
        } else {
            out.exp = fmt.emax;
            out.sig = if p == 64 { u64::MAX } else { (1u64 << p) - 1 };
        }
        return out;
    }
    if e >= fmt.emin {
        out.exp = e;
        out.sig = (m << (p - 1 - lead)) as u64;
    } else {
        out.sig = m as u64;
    }
    out
}

/// A rounded value as an x87 register (`r.precision` up to 64; the
/// exponent range of the extended format).
pub fn pack80(r: &Rounded) -> X80 {
    let s = (r.sign as u16) << 15;
    if r.inf {
        return X80::new(s | 0x7FFF, 1 << 63);
    }
    if r.sig == 0 {
        return X80::new(s, 0);
    }
    let sig = r.sig << (64 - r.precision);
    if sig >> 63 == 0 {
        return X80::new(s, sig);
    }
    X80::new(s | (r.exp + 16383) as u16, sig)
}

/// A rounded value (precision 53) as a double.
pub fn pack64(r: &Rounded) -> u64 {
    let s = (r.sign as u64) << 63;
    if r.inf {
        return s | 0x7FF0_0000_0000_0000;
    }
    if r.sig >> 52 == 0 {
        return s | r.sig;
    }
    s | ((r.exp + 1023) as u64) << 52 | (r.sig & ((1 << 52) - 1))
}

/// A rounded value (precision 24) as a single.
pub fn pack32(r: &Rounded) -> u32 {
    let s = (r.sign as u32) << 31;
    if r.inf {
        return s | 0x7F80_0000;
    }
    if r.sig >> 23 == 0 {
        return s | r.sig as u32;
    }
    s | ((r.exp + 127) as u32) << 23 | (r.sig as u32 & 0x7F_FFFF)
}

/// A finite nonzero operand as `(sign, exp, sig)` of an [`Exact`] value.
#[inline(always)]
fn wide(n: &Num) -> u128 {
    (n.sig as u128) << 64
}

/// `a + b` (neither a NaN nor unsupported).
pub fn add(a: Num, b: Num, rc: Round) -> Exact {
    use Kind::*;
    match (a.kind, b.kind) {
        (Inf, Inf) if a.sign != b.sign => Exact::Invalid,
        (Inf, _) => Exact::Inf(a.sign),
        (_, Inf) => Exact::Inf(b.sign),
        (Zero, Zero) => Exact::Zero(if a.sign == b.sign { a.sign } else { rc == Round::Down }),
        (Zero, _) => Exact::Value { sign: b.sign, exp: b.exp, sig: wide(&b) },
        (_, Zero) => Exact::Value { sign: a.sign, exp: a.exp, sig: wide(&a) },
        _ => {
            // The bigger one's leading bit at 126 (room for the carry).
            let (x, y) = if (a.exp, a.sig) >= (b.exp, b.sig) { (a, b) } else { (b, a) };
            let hi = (x.sig as u128) << 63;
            let d = (x.exp - y.exp) as u32;
            let lo = (y.sig as u128) << 63;
            let lo = if d == 0 {
                lo
            } else if d < 127 {
                (lo >> d) | ((lo << (128 - d)) != 0) as u128
            } else {
                1
            };
            if x.sign == y.sign {
                Exact::Value { sign: x.sign, exp: x.exp + 1, sig: hi + lo }
            } else {
                let diff = hi - lo;
                if diff == 0 {
                    Exact::Zero(rc == Round::Down)
                } else {
                    Exact::Value { sign: x.sign, exp: x.exp + 1, sig: diff }
                }
            }
        }
    }
}

/// `a * b` (neither a NaN nor unsupported).
pub fn mul(a: Num, b: Num) -> Exact {
    use Kind::*;
    let sign = a.sign != b.sign;
    match (a.kind, b.kind) {
        (Inf, Zero) | (Zero, Inf) => Exact::Invalid,
        (Inf, _) | (_, Inf) => Exact::Inf(sign),
        (Zero, _) | (_, Zero) => Exact::Zero(sign),
        _ => Exact::Value { sign, exp: a.exp + b.exp + 1, sig: a.sig as u128 * b.sig as u128 },
    }
}

/// `a / b` (neither a NaN nor unsupported).
pub fn div(a: Num, b: Num) -> Exact {
    use Kind::*;
    let sign = a.sign != b.sign;
    match (a.kind, b.kind) {
        (Inf, Inf) | (Zero, Zero) => Exact::Invalid,
        (Inf, _) => Exact::Inf(sign),
        (_, Inf) | (Zero, _) => Exact::Zero(sign),
        (_, Zero) => Exact::DivZero(sign),
        _ => {
            let n = (a.sig as u128) << 63;
            let d = b.sig as u128;
            let q1 = n / d;
            let r = n % d;
            let q2 = (r << 64) / d;
            let r2 = (r << 64) % d;
            let sig = q1 << 64 | q2 | (r2 != 0) as u128;
            Exact::Value { sign, exp: a.exp - b.exp, sig }
        }
    }
}

/// The integer square root of `n` and whether it is exact.
pub fn isqrt(n: u128) -> (u128, bool) {
    if n == 0 {
        return (0, true);
    }
    let bits = 128 - n.leading_zeros();
    // Newton's iteration from above.
    let mut x: u128 = 1 << bits.div_ceil(2);
    loop {
        let y = (x + n / x) >> 1;
        if y >= x {
            break;
        }
        x = y;
    }
    (x, x * x == n)
}

/// The square root (`a` neither a NaN nor unsupported).
pub fn sqrt(a: Num) -> Exact {
    match a.kind {
        Kind::Zero => Exact::Zero(a.sign),
        _ if a.sign => Exact::Invalid,
        Kind::Inf => Exact::Inf(false),
        _ => {
            // sig * 2^(exp - 63) = (sig << k) * 2^(exp - 63 - k), the
            // exponent even, the radicand 127 or 128 bits.
            let odd = (a.exp - 63).rem_euclid(2) != 0;
            let k = if odd { 63 } else { 64 };
            let n = (a.sig as u128) << k;
            let (r, exact) = isqrt(n);
            // The next bit: (r + 1/2)^2 <= n, i.e. n - r^2 > r.
            let rem = n - r * r;
            let half = rem > r;
            let sig = r << 64 | (half as u128) << 63 | (!exact) as u128;
            // r * 2^((exp - 63 - k) / 2), r of 64 bits.
            let e = (a.exp - 63 - k) / 2 + 63;
            Exact::Value { sign: false, exp: e, sig }
        }
    }
}

/// How two operands compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Less,
    Equal,
    Greater,
    Unordered,
}

/// Compares two operands (unordered when either is a NaN or unsupported).
pub fn compare(a: Num, b: Num) -> Order {
    use Kind::*;
    if matches!(a.kind, QNaN | SNaN | Unsupported) || matches!(b.kind, QNaN | SNaN | Unsupported) {
        return Order::Unordered;
    }
    let key = |n: &Num| -> (i32, i32, u64) {
        match n.kind {
            Zero => (0, 0, 0),
            Inf => (2, 0, 0),
            _ => (1, n.exp, n.sig),
        }
    };
    let (az, bz) = (a.kind == Zero, b.kind == Zero);
    if az && bz {
        return Order::Equal;
    }
    let (sa, sb) = (a.sign && !az, b.sign && !bz);
    if sa != sb {
        return if sa { Order::Less } else { Order::Greater };
    }
    let o = key(&a).cmp(&key(&b));
    let o = if sa { o.reverse() } else { o };
    match o {
        core::cmp::Ordering::Less => Order::Less,
        core::cmp::Ordering::Equal => Order::Equal,
        core::cmp::Ordering::Greater => Order::Greater,
    }
}

/// A finite or zero operand rounded to an integer value: `(sign,
/// magnitude)` with the magnitude saturated at 2^64 - 1 (beyond is the
/// caller's overflow), whether it was inexact, whether it rounded up.
pub fn to_integer(a: Num, rc: Round) -> (bool, u128, bool) {
    match a.kind {
        Kind::Zero => (a.sign, 0, false),
        _ if a.exp >= 64 => (a.sign, u128::MAX, false),
        _ => {
            let shift = 63 - a.exp;
            let (m, inexact, _) = round_shift(a.sig as u128, shift, rc, a.sign);
            (a.sign, m, inexact)
        }
    }
}

/// Rounds a finite operand to an integer and checks it fits `bits` bits
/// signed: the value, or `None` (an invalid operation), and PE.
pub fn to_int(a: Num, rc: Round, bits: u32) -> (Option<i64>, bool) {
    match a.kind {
        Kind::Zero => (Some(0), false),
        Kind::Finite => {
            let (sign, m, inexact) = to_integer(a, rc);
            let limit = 1u128 << (bits - 1);
            if (!sign && m >= limit) || (sign && m > limit) {
                return (None, inexact);
            }
            let v = if sign { (m as i128).wrapping_neg() as i64 } else { m as i64 };
            (Some(v), inexact)
        }
        _ => (None, false),
    }
}

/// Rounds a finite operand to an integral value (`frndint`, `roundss`):
/// the value as an operand (exact) and PE.
pub fn round_to_integral(a: Num, rc: Round) -> (Num, bool) {
    if a.kind != Kind::Finite || a.exp >= 63 {
        return (a, false);
    }
    let (sign, m, inexact) = to_integer(a, rc);
    let mut n = Num::from_wide(sign, 127, m);
    n.sign = sign;
    (n, inexact)
}

/// A number's value converted to a narrower format through [`round`]:
/// the [`Exact`] form of a finite or zero operand, exact.
pub fn exact_of(a: Num) -> Exact {
    match a.kind {
        Kind::Zero => Exact::Zero(a.sign),
        Kind::Inf => Exact::Inf(a.sign),
        Kind::Finite => Exact::Value { sign: a.sign, exp: a.exp, sig: wide(&a) },
        _ => Exact::Invalid,
    }
}
