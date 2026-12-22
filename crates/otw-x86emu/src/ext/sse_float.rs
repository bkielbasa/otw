//! SSE/SSE2 floating point on single and double lanes, under MXCSR:
//! rounding, DAZ (denormal operands read as zeros, no DE), FTZ (tiny
//! results written as zeros when underflow is masked, UE and PE set),
//! the exception flags. A NaN operand gives the first operand's NaN if
//! it is one, else the second's, quieted; an invalid operation the
//! negative default QNaN.

use super::softfloat::{self as sf, flag, Exact, Kind, Num, Order};

/// One instruction's floating-point environment and the exceptions its
/// lanes found: before computing (IE, DE, ZE) and after (OE, UE, PE).
pub(super) struct Mx {
    pub rc: sf::Round,
    daz: bool,
    ftz: bool,
    /// The masked exceptions (MXCSR bits 7-12 moved to 0-5).
    pub masks: u8,
    pub pre: u8,
    pub post: u8,
}

pub(super) const QNAN32: u32 = 0xFFC0_0000;
pub(super) const QNAN64: u64 = 0xFFF8_0000_0000_0000;

/// A single or double lane.
pub(super) trait Lane: Copy {
    const FORMAT: sf::Format;
    const DEFAULT_NAN: Self;
    const ONES: Self;
    const ZERO: Self;
    fn unpack(self) -> Num;
    fn pack(r: &sf::Rounded) -> Self;
    fn special(n: Num) -> Self;
    fn quiet(self) -> Self;
}

impl Lane for u32 {
    const FORMAT: sf::Format = sf::F32;
    const DEFAULT_NAN: u32 = QNAN32;
    const ONES: u32 = u32::MAX;
    const ZERO: u32 = 0;
    #[inline(always)]
    fn unpack(self) -> Num {
        sf::unpack32(self)
    }
    #[inline(always)]
    fn pack(r: &sf::Rounded) -> u32 {
        sf::pack32(r)
    }
    #[inline(always)]
    fn special(n: Num) -> u32 {
        sf::special32(n)
    }
    #[inline(always)]
    fn quiet(self) -> u32 {
        self | 0x0040_0000
    }
}

impl Lane for u64 {
    const FORMAT: sf::Format = sf::F64;
    const DEFAULT_NAN: u64 = QNAN64;
    const ONES: u64 = u64::MAX;
    const ZERO: u64 = 0;
    #[inline(always)]
    fn unpack(self) -> Num {
        sf::unpack64(self)
    }
    #[inline(always)]
    fn pack(r: &sf::Rounded) -> u64 {
        sf::pack64(r)
    }
    #[inline(always)]
    fn special(n: Num) -> u64 {
        sf::special64(n)
    }
    #[inline(always)]
    fn quiet(self) -> u64 {
        self | 0x0008_0000_0000_0000
    }
}

impl Mx {
    pub fn new(mxcsr: u32) -> Mx {
        Mx {
            rc: sf::Round::from_bits(mxcsr >> 13),
            daz: mxcsr & super::mxcsr::DAZ != 0,
            ftz: mxcsr & super::mxcsr::FZ != 0,
            masks: ((mxcsr >> 7) & 0x3F) as u8,
            pre: 0,
            post: 0,
        }
    }

    /// An operand that is a number (not a NaN): a denormal is a zero
    /// under DAZ, else DE.
    #[inline(always)]
    pub fn number(&mut self, n: Num) -> Num {
        if n.denormal {
            if self.daz {
                return Num::zero(n.sign);
            }
            self.pre |= flag::DE;
        }
        n
    }

    /// The operand as DAZ reads it, without DE (conversions to integers).
    #[inline(always)]
    pub fn quiet_number(&self, n: Num) -> Num {
        if n.denormal && self.daz {
            Num::zero(n.sign)
        } else {
            n
        }
    }

    /// Rounds a result into a lane.
    pub fn out<T: Lane>(&mut self, e: Exact) -> T {
        match e {
            Exact::Invalid => {
                self.pre |= flag::IE;
                T::DEFAULT_NAN
            }
            Exact::DivZero(s) => {
                self.pre |= flag::ZE;
                T::special(Num::inf(s))
            }
            Exact::Zero(s) => T::special(Num::zero(s)),
            Exact::Inf(s) => T::special(Num::inf(s)),
            Exact::Value { sign, exp, sig } => {
                let r = sf::round(T::FORMAT, self.rc, sign, exp, sig);
                let um = self.masks & flag::UE != 0;
                if r.tiny && um && self.ftz {
                    self.post |= flag::UE | flag::PE;
                    return T::special(Num::zero(sign));
                }
                self.post |= r.flags;
                if r.tiny && !um {
                    self.post |= flag::UE;
                }
                T::pack(&r)
            }
        }
    }

    /// A NaN operand's result (`a` first): IE for an SNaN.
    #[inline(always)]
    fn nan<T: Lane>(&mut self, a: T, x: &Num, b: T, y: &Num) -> T {
        if x.kind == Kind::SNaN || y.kind == Kind::SNaN {
            self.pre |= flag::IE;
        }
        if x.is_nan() {
            a.quiet()
        } else {
            b.quiet()
        }
    }

    /// add (`58`), mul (`59`), sub (`5C`), div (`5E`), min (`5D`), max
    /// (`5F`) of one lane.
    pub fn arith<T: Lane>(&mut self, op: u8, a: T, b: T) -> T {
        let (x, y) = (a.unpack(), b.unpack());
        if op == 0x5D || op == 0x5F {
            // A NaN (either kind) or two zeros: the second operand.
            if x.is_nan() || y.is_nan() {
                self.pre |= flag::IE;
                return b;
            }
            let (x, y) = (self.number(x), self.number(y));
            let o = sf::compare(x, y);
            let first = if op == 0x5D { o == Order::Less } else { o == Order::Greater };
            let pick = |n: Num, v: T| if n.kind == Kind::Zero && v.unpack().denormal { T::special(n) } else { v };
            return if first { pick(x, a) } else { pick(y, b) };
        }
        if x.is_nan() || y.is_nan() {
            return self.nan(a, &x, b, &y);
        }
        let (x, y) = (self.number(x), self.number(y));
        let e = match op {
            0x58 => sf::add(x, y, self.rc),
            0x59 => sf::mul(x, y),
            0x5C => sf::add(x, Num { sign: !y.sign, ..y }, self.rc),
            _ => sf::div(x, y),
        };
        self.out(e)
    }

    /// The square root of a lane.
    pub fn sqrt<T: Lane>(&mut self, b: T) -> T {
        let y = b.unpack();
        if y.is_nan() {
            return self.nan(b, &y, b, &y);
        }
        let y = self.number(y);
        self.out(sf::sqrt(y))
    }

    /// `cmpps` predicate `imm` (0-7): all ones or zero.
    pub fn cmp<T: Lane>(&mut self, imm: u8, a: T, b: T) -> bool {
        let (x, y) = (a.unpack(), b.unpack());
        let signaling = matches!(imm & 7, 1 | 2 | 5 | 6);
        if x.is_nan() || y.is_nan() {
            if signaling || x.kind == Kind::SNaN || y.kind == Kind::SNaN {
                self.pre |= flag::IE;
            }
        }
        let o = if x.is_nan() || y.is_nan() { Order::Unordered } else { sf::compare(self.number(x), self.number(y)) };
        match imm & 7 {
            0 => o == Order::Equal,
            1 => o == Order::Less,
            2 => o == Order::Less || o == Order::Equal,
            3 => o == Order::Unordered,
            4 => o != Order::Equal,
            5 => !(o == Order::Less),
            6 => !(o == Order::Less || o == Order::Equal),
            _ => o != Order::Unordered,
        }
    }

    /// `comis*` (`signaling`) and `ucomis*`: the order.
    pub fn comi<T: Lane>(&mut self, a: T, b: T, signaling: bool) -> Order {
        let (x, y) = (a.unpack(), b.unpack());
        if x.is_nan() || y.is_nan() {
            if signaling || x.kind == Kind::SNaN || y.kind == Kind::SNaN {
                self.pre |= flag::IE;
            }
            return Order::Unordered;
        }
        sf::compare(self.number(x), self.number(y))
    }

    /// A float lane converted to another format.
    pub fn convert<S: Lane, T: Lane>(&mut self, a: S) -> T {
        let x = a.unpack();
        if x.is_nan() {
            if x.kind == Kind::SNaN {
                self.pre |= flag::IE;
            }
            return T::special(x);
        }
        let x = self.number(x);
        self.out(sf::exact_of(x))
    }

    /// A float lane to a signed integer of `bits` (32 or 64), rounded
    /// by MXCSR or truncated: out of range or a NaN is the integer
    /// indefinite and IE.
    pub fn to_int<S: Lane>(&mut self, a: S, bits: u32, truncate: bool) -> u64 {
        let x = self.quiet_number(a.unpack());
        let rc = if truncate { sf::Round::Zero } else { self.rc };
        let (v, inexact) = sf::to_int(x, rc, bits);
        match v {
            Some(v) => {
                if inexact {
                    self.post |= flag::PE;
                }
                v as u64 & if bits == 64 { u64::MAX } else { 0xFFFF_FFFF }
            }
            None => {
                self.pre |= flag::IE;
                1u64 << (bits - 1)
            }
        }
    }

    /// `roundps`..`roundsd` (#1330): a lane rounded to an integral value
    /// by `rc`. IE only for an SNaN (a NaN comes back quieted), PE unless
    /// `no_pe` (imm8 bit 3); no DE (DAZ reads a denormal as a zero).
    pub fn integral<T: Lane>(&mut self, a: T, rc: sf::Round, no_pe: bool) -> T {
        let x = a.unpack();
        if x.is_nan() {
            if x.kind == Kind::SNaN {
                self.pre |= flag::IE;
            }
            return a.quiet();
        }
        let (n, inexact) = sf::round_to_integral(self.quiet_number(x), rc);
        if inexact && !no_pe {
            self.post |= flag::PE;
        }
        self.out(sf::exact_of(n))
    }

    /// A signed integer to a float lane.
    pub fn from_int<T: Lane>(&mut self, v: i64) -> T {
        let n = Num::from_int(v);
        self.out(sf::exact_of(n))
    }

    /// `rcpps`/`rsqrtps` (`sqrt`): 1/x or 1/sqrt(x) correctly rounded
    /// (within the CPUs' 1.5 * 2^-12); no flags; denormal operands and
    /// tiny results are zeros, as on the CPUs.
    pub fn reciprocal(&mut self, a: u32, sqrt: bool) -> u32 {
        let x = a.unpack();
        match x.kind {
            Kind::QNaN | Kind::SNaN => a.quiet(),
            Kind::Inf if sqrt && x.sign => QNAN32,
            Kind::Inf => (x.sign as u32) << 31,
            Kind::Zero => (x.sign as u32) << 31 | 0x7F80_0000,
            _ if x.denormal => (x.sign as u32) << 31 | 0x7F80_0000,
            _ if sqrt && x.sign => QNAN32,
            _ => {
                let one = Num::one(false);
                let e = if sqrt {
                    // 1 / (sqrt(x) rounded to a single).
                    let s = match sf::sqrt(x) {
                        Exact::Value { sign, exp, sig } => sf::pack32(&sf::round(sf::F32, sf::Round::Nearest, sign, exp, sig)),
                        _ => return 0,
                    };
                    sf::div(one, sf::unpack32(s))
                } else {
                    sf::div(one, x)
                };
                let Exact::Value { sign, exp, sig } = e else { return 0 };
                let r = sf::round(sf::F32, sf::Round::Nearest, sign, exp, sig);
                if r.sig >> 23 == 0 {
                    return (sign as u32) << 31;
                }
                sf::pack32(&r)
            }
        }
    }
}
