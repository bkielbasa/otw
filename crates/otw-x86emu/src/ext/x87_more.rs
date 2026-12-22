//! The rest of the x87: `D9 E0`-`FF` (sign, test, classify, constants,
//! the transcendental and other computing instructions), the
//! environment and save images, BCD, and `fxsave`/`fxrstor`.

use super::softfloat::{self as sf, flag, Exact, Kind, Num, Round, X80};
use super::wide::{self, W};
use super::x87::{nan_operands, x80_of, Out};
use super::{fsw, mxcsr, Fpu};
use crate::decode::Exec;
use crate::memory::Memory;
use crate::state::{Exit, Mode, Size};

/// The constants of `fld1`..`fldz` (D9 E8-EE): sign and exponent, the
/// significand cut to 64 bits, and whether to nearest it rounds up.
const CONSTANTS: [(u16, u64, bool); 7] = [
    (0x3FFF, 1 << 63, false),
    (0x4000, 0xD49A_784B_CD1B_8AFE, false),
    (0x3FFF, 0xB8AA_3B29_5C17_F0BB, true),
    (0x4000, 0xC90F_DAA2_2168_C234, true),
    (0x3FFD, 0x9A20_9A84_FBCF_F798, true),
    (0x3FFE, 0xB172_17F7_D1CF_79AB, true),
    (0, 0, false),
];

/// A constant as `fldXX` loads it under rounding mode `rc` (the CPUs
/// round their 66-bit constants by RC; all but 1 and 0 are irrational).
pub(super) fn constant(index: usize, rc: Round) -> X80 {
    let (se, sig, nearest_up) = CONSTANTS[index];
    if index == 0 || index == 6 {
        return X80::new(se, sig);
    }
    let up = match rc {
        Round::Nearest => nearest_up,
        Round::Up => true,
        _ => false,
    };
    X80::new(se, sig + up as u64)
}

/// Packed BCD (18 digits and a sign byte) as a register.
pub(super) fn from_bcd(b: &[u8; 10]) -> X80 {
    let mut v: i64 = 0;
    for i in (0..9).rev() {
        v = v * 100 + ((b[i] >> 4) as i64) * 10 + (b[i] & 15) as i64;
    }
    let neg = b[9] & 0x80 != 0;
    let n = Num::from_int(v);
    x80_of(Num { sign: neg, ..n })
}

/// A rounded transcendental result (always inexact).
fn wide_out(f: &Fpu, w: W, flags: u8) -> Out {
    if w.m == 0 {
        return Out::of(X80::new((w.neg as u16) << 15, 0), flags);
    }
    f.finish_value(sf::F80, flags | flag::PE, w.neg, w.exp, w.m | 1)
}

fn denormal_flag(a: &Num, b: Option<&Num>) -> u8 {
    if a.denormal || b.is_some_and(|b| b.denormal) {
        flag::DE
    } else {
        0
    }
}

impl Fpu {
    /// Writes ST(0) and pushes a second result (`fptan`, `fsincos`,
    /// `fxtract`): `first` ends up in ST(1), `second` in ST(0).
    fn replace_and_push(&mut self, first: Out, second: Out) {
        let flags = first.flags | second.flags;
        if self.unmasked(flags & flag::PRE) != 0 {
            self.raise(flags & flag::PRE);
            return;
        }
        if !self.empty(7) {
            self.raise(flag::IE);
            self.sw |= fsw::SF;
            self.set_c1(true);
            if self.cw & 1 != 0 {
                self.set_st(0, X80::INDEFINITE);
                self.top = (self.top + 7) & 7;
                self.set_st(0, X80::INDEFINITE);
            }
            return;
        }
        self.raise(flags);
        self.set_c1(first.up || second.up);
        self.set_st(0, first.scaled.unwrap_or(first.value));
        self.top = (self.top + 7) & 7;
        self.set_st(0, second.scaled.unwrap_or(second.value));
    }

    fn set_c2(&mut self, on: bool) {
        self.sw = (self.sw & !fsw::C2) | if on { fsw::C2 } else { 0 };
    }

    /// `D9 E0`-`FF` but the stack-pointer ones.
    pub(super) fn d9(&mut self, m: u8) {
        match m {
            0xE0 | 0xE1 => {
                if self.empty(0) {
                    self.underflow_into(0, false);
                } else {
                    let v = self.st(0);
                    let v = v.with_sign(m == 0xE0 && !v.sign());
                    self.set_c1(false);
                    self.set_st(0, v);
                }
            }
            0xE4 => {
                if let Some(o) = self.compare(self.operand(0), Some(Num::zero(false)), false) {
                    self.set_order(o);
                }
            }
            0xE5 => {
                let v = self.st(0);
                let c = if self.empty(0) {
                    fsw::C3 | fsw::C0
                } else {
                    let n = sf::unpack80(v);
                    match n.kind {
                        Kind::Unsupported => 0,
                        Kind::QNaN | Kind::SNaN => fsw::C0,
                        Kind::Inf => fsw::C2 | fsw::C0,
                        Kind::Zero => fsw::C3,
                        Kind::Finite if n.denormal => fsw::C3 | fsw::C2,
                        Kind::Finite => fsw::C2,
                    }
                };
                let c1 = if v.sign() { fsw::C1 } else { 0 };
                self.sw = (self.sw & !fsw::CC) | c | c1;
            }
            0xE8..=0xEE => {
                let v = constant((m - 0xE8) as usize, self.rc());
                self.push_out(Out::of(v, 0));
            }
            0xF6 => {
                self.top = (self.top + 7) & 7;
                self.set_c1(false);
            }
            0xF7 => {
                self.top = (self.top + 1) & 7;
                self.set_c1(false);
            }
            0xF1 | 0xF3 | 0xF9 => self.to_st1(m),
            0xF5 | 0xF8 => self.fprem(m == 0xF5),
            0xFD => self.fscale(),
            0xF4 => self.fxtract(),
            0xF2 | 0xFB => self.tan_sincos(m == 0xFB),
            _ => self.unary(m),
        }
    }

    /// f2xm1, fsqrt, frndint, fsin, fcos: ST(0) = f(ST(0)).
    fn unary(&mut self, m: u8) {
        let Some(a) = self.operand(0) else {
            self.underflow_into(0, false);
            return;
        };
        let trig = m == 0xFE || m == 0xFF;
        if let Some(out) = nan_operands(a, None) {
            if trig {
                self.set_c2(false);
            }
            self.deliver(0, out, false);
            return;
        }
        let de = denormal_flag(&a, None);
        let out = match m {
            0xFA => self.finish(sf::sqrt(a), self.format(), de),
            0xFC => match a.kind {
                Kind::Finite => {
                    let (n, inexact) = sf::round_to_integral(a, self.rc());
                    let up = n.kind == Kind::Finite && (n.exp, n.sig) > (a.exp, a.sig);
                    Out { value: x80_of(n), flags: de | if inexact { flag::PE } else { 0 }, up, scaled: None }
                }
                _ => Out::of(x80_of(a), 0),
            },
            0xF0 => match a.kind {
                Kind::Zero => Out::of(x80_of(a), 0),
                Kind::Inf if a.sign => Out::of(x80_of(Num::one(true)), 0),
                Kind::Inf => Out::of(x80_of(a), 0),
                _ if a.exp == 0 && a.sig == 1 << 63 => {
                    // 2^1 - 1 = 1, 2^-1 - 1 = -1/2: exact.
                    let v = if a.sign { X80::new(0xBFFE, 1 << 63) } else { X80::ONE };
                    Out::of(v, 0)
                }
                _ => wide_out(self, exp2m1(&a), de),
            },
            _ => {
                // fsin, fcos.
                if a.kind == Kind::Inf {
                    self.set_c2(false);
                    Out::of(X80::INDEFINITE, flag::IE)
                } else if a.kind == Kind::Finite && a.exp >= 63 {
                    self.set_c2(true);
                    return;
                } else {
                    self.set_c2(false);
                    if a.kind == Kind::Zero {
                        if m == 0xFE {
                            Out::of(x80_of(a), 0)
                        } else {
                            Out::of(X80::ONE, 0)
                        }
                    } else {
                        let (s, c) = wide::sin_cos(&a);
                        wide_out(self, if m == 0xFE { s } else { c }, de)
                    }
                }
            }
        };
        self.deliver(0, out, false);
    }

    /// fptan (ST(0) = tan, push 1) and fsincos (ST(0) = sin, push cos).
    fn tan_sincos(&mut self, sincos: bool) {
        let Some(a) = self.operand(0) else {
            if self.underflow() {
                self.set_st(0, X80::INDEFINITE);
                if self.empty(7) {
                    self.top = (self.top + 7) & 7;
                    self.set_st(0, X80::INDEFINITE);
                }
            }
            return;
        };
        if a.kind == Kind::Finite && a.exp >= 63 {
            self.set_c2(true);
            return;
        }
        self.set_c2(false);
        let (first, second) = if let Some(out) = nan_operands(a, None) {
            (out, Out::of(out.value, 0))
        } else if a.kind == Kind::Inf {
            (Out::of(X80::INDEFINITE, flag::IE), Out::of(X80::INDEFINITE, 0))
        } else if a.kind == Kind::Zero {
            // sin 0 or tan 0, then cos 0 or the 1 fptan pushes.
            (Out::of(x80_of(a), 0), Out::of(X80::ONE, 0))
        } else {
            let de = denormal_flag(&a, None);
            let (s, c) = wide::sin_cos(&a);
            if sincos {
                (wide_out(self, s, de), wide_out(self, c, de))
            } else {
                (wide_out(self, s.div(c), de), Out::of(X80::ONE, 0))
            }
        };
        self.replace_and_push(first, second);
    }

    /// fyl2x, fpatan, fyl2xp1: ST(1) = f(ST(1), ST(0)), pop.
    fn to_st1(&mut self, m: u8) {
        let (Some(x), Some(y)) = (self.operand(0), self.operand(1)) else {
            self.underflow_into(1, true);
            return;
        };
        if let Some(out) = nan_operands(y, Some(x)) {
            self.deliver(1, out, true);
            return;
        }
        let de = denormal_flag(&x, Some(&y));
        let out = match m {
            0xF3 => self.fpatan(y, x, de),
            _ => self.ylog(y, x, m == 0xF9, de),
        };
        self.deliver(1, out, true);
    }

    /// y * log2(x), or y * log2(1 + x) (`plus1`).
    fn ylog(&self, y: Num, x: Num, plus1: bool, de: u8) -> Out {
        // log2 of the operand as a special value when it is one.
        let log = if plus1 {
            match x.kind {
                Kind::Zero => Some(x),
                Kind::Inf if !x.sign => Some(Num::inf(false)),
                _ if x.sign && (x.exp > 0 || (x.exp == 0 && x.sig >= 1 << 63)) => {
                    // 1 + x <= 0.
                    return Out::of(X80::INDEFINITE, flag::IE);
                }
                _ => None,
            }
        } else {
            match x.kind {
                _ if x.sign && x.kind != Kind::Zero => return Out::of(X80::INDEFINITE, flag::IE),
                Kind::Zero => Some(Num::inf(true)),
                Kind::Inf => Some(Num::inf(false)),
                _ if x.sig == 1 << 63 => Some(Num::from_int(x.exp as i64)),
                _ => None,
            }
        };
        if let Some(l) = log {
            let zero_divide = x.kind == Kind::Zero && !plus1 && y.kind == Kind::Finite;
            let e = sf::mul(y, l);
            return match e {
                Exact::Inf(s) if zero_divide => Out::of(x80_of(Num::inf(s)), flag::ZE | de),
                _ => self.finish(e, sf::F80, de),
            };
        }
        match y.kind {
            Kind::Inf => {
                // y * a finite nonzero log: negative when exactly one of
                // them is.
                let log_positive = if plus1 { !x.sign } else { x.exp >= 0 };
                Out::of(x80_of(Num::inf(y.sign == log_positive)), de)
            }
            Kind::Zero => {
                let lpos = if plus1 { !x.sign } else { x.exp >= 0 };
                Out::of(x80_of(Num::zero(y.sign != !lpos)), de)
            }
            _ => {
                let l = if plus1 { wide::log2_1p(&x) } else { wide::log2(&x) };
                wide_out(self, W::of(&y).mul(l), de)
            }
        }
    }

    /// atan2(y, x).
    fn fpatan(&self, y: Num, x: Num, de: u8) -> Out {
        use Kind::*;
        let pi = wide::PI;
        let r = match (y.kind, x.kind) {
            (Zero, _) | (Finite, Inf) => {
                if x.sign {
                    pi
                } else {
                    return Out::of(x80_of(Num::zero(y.sign)), de);
                }
            }
            (Inf, Inf) => {
                if x.sign {
                    pi.mul_int(3).ldexp(-2)
                } else {
                    pi.ldexp(-2)
                }
            }
            (Inf, _) | (Finite, Zero) => pi.ldexp(-1),
            _ => {
                let q = wide::atan(W::of(&y).abs().div(W::of(&x).abs()));
                if x.sign {
                    pi.sub(q)
                } else {
                    q
                }
            }
        };
        let r = if y.sign { r.neg() } else { r };
        wide_out(self, r, de)
    }

    /// fprem (truncating) and fprem1 (`nearest`): ST(0) = remainder of
    /// ST(0) / ST(1); C0, C3, C1 the quotient's low bits; C2 an
    /// incomplete reduction (the exponents 64 or more apart: reduced by
    /// 32 to 63).
    fn fprem(&mut self, nearest: bool) {
        let (Some(a), Some(b)) = (self.operand(0), self.operand(1)) else {
            self.underflow_into(0, false);
            return;
        };
        if let Some(out) = nan_operands(a, Some(b)) {
            self.deliver(0, out, false);
            return;
        }
        if a.kind == Kind::Inf || b.kind == Kind::Zero {
            self.deliver(0, Out::of(X80::INDEFINITE, flag::IE), false);
            return;
        }
        let de = denormal_flag(&a, Some(&b));
        let mut q: u128 = 0;
        let mut partial = false;
        let out = if a.kind == Kind::Zero || b.kind == Kind::Inf {
            Out::of(self.st(0), de)
        } else {
            let d = a.exp - b.exp;
            if d < -1 || (d == -1 && !nearest) {
                Out::of(self.st(0), de)
            } else {
                let (n, den, s) = if d >= 64 {
                    partial = true;
                    let k = 32 + d % 32;
                    ((a.sig as u128) << k, b.sig as u128, a.exp - k)
                } else {
                    let s = a.exp.min(b.exp);
                    ((a.sig as u128) << (a.exp - s), (b.sig as u128) << (b.exp - s), s)
                };
                q = n / den;
                let mut r = n % den;
                let mut sign = a.sign;
                if nearest && !partial && (2 * r > den || (2 * r == den && q & 1 == 1)) {
                    q += 1;
                    r = den - r;
                    sign = !sign;
                }
                if r == 0 {
                    Out::of(x80_of(Num::zero(a.sign)), de)
                } else {
                    self.finish(Exact::Value { sign, exp: s + 64, sig: r }, sf::F80, de)
                }
            }
        };
        if self.unmasked(out.flags & flag::PRE) != 0 {
            self.raise(out.flags & flag::PRE);
            return;
        }
        let mut cc = 0;
        if partial {
            cc |= fsw::C2;
        } else {
            if q & 4 != 0 {
                cc |= fsw::C0;
            }
            if q & 2 != 0 {
                cc |= fsw::C3;
            }
            if q & 1 != 0 {
                cc |= fsw::C1;
            }
        }
        self.raise(out.flags);
        self.set_st(0, out.scaled.unwrap_or(out.value));
        self.sw = (self.sw & !fsw::CC) | cc;
    }

    /// ST(0) = ST(0) * 2^trunc(ST(1)).
    fn fscale(&mut self) {
        let (Some(a), Some(b)) = (self.operand(0), self.operand(1)) else {
            self.underflow_into(0, false);
            return;
        };
        if let Some(out) = nan_operands(a, Some(b)) {
            self.deliver(0, out, false);
            return;
        }
        let de = denormal_flag(&a, Some(&b));
        let out = match (a.kind, b.kind) {
            (Kind::Inf, Kind::Inf) if b.sign => Out::of(X80::INDEFINITE, flag::IE),
            (Kind::Zero, Kind::Inf) if !b.sign => Out::of(X80::INDEFINITE, flag::IE),
            (_, Kind::Inf) if b.sign => Out::of(x80_of(Num::zero(a.sign)), de),
            (Kind::Zero | Kind::Inf, _) => Out::of(x80_of(a), de),
            (_, Kind::Inf) => Out::of(x80_of(Num::inf(a.sign)), de),
            _ => {
                let k: i64 = if b.kind == Kind::Zero || b.exp < 0 {
                    0
                } else if b.exp >= 20 {
                    1 << 20
                } else {
                    (b.sig >> (63 - b.exp)) as i64
                };
                let k = if b.sign { -k } else { k };
                self.finish_value(sf::F80, de, a.sign, a.exp + k as i32, (a.sig as u128) << 64)
            }
        };
        self.deliver(0, out, false);
    }

    /// ST(1) = the exponent, ST(0) = the significand (exponent 0).
    fn fxtract(&mut self) {
        let Some(a) = self.operand(0) else {
            if self.underflow() {
                self.set_st(0, X80::INDEFINITE);
                if self.empty(7) {
                    self.top = (self.top + 7) & 7;
                    self.set_st(0, X80::INDEFINITE);
                }
            }
            return;
        };
        let (first, second) = if let Some(out) = nan_operands(a, None) {
            (out, Out::of(out.value, 0))
        } else {
            match a.kind {
                Kind::Zero => (Out::of(x80_of(Num::inf(true)), flag::ZE), Out::of(x80_of(a), 0)),
                Kind::Inf => (Out::of(x80_of(Num::inf(false)), 0), Out::of(x80_of(a), 0)),
                _ => {
                    let e = x80_of(Num::from_int(a.exp as i64));
                    let s = X80::new((a.sign as u16) << 15 | 0x3FFF, a.sig);
                    (Out::of(e, denormal_flag(&a, None)), Out::of(s, 0))
                }
            }
        };
        self.replace_and_push(first, second);
    }
}

/// 2^x - 1 (any finite x: beyond |x| <= 1, where the CPUs' result is
/// undefined, 2^i (2^f - 1 + 1) - 1).
fn exp2m1(a: &Num) -> W {
    if a.exp < 0 || (a.exp == 0 && a.sig == 1 << 63) {
        return wide::exp2m1(a);
    }
    let i = if a.exp >= 20 { 1i64 << 20 } else { (a.sig >> (63 - a.exp)) as i64 };
    let i = if a.sign { -i } else { i };
    let w = W::of(a);
    let f = w.sub(W::from_int(i));
    let fnum = Num::from_wide(f.neg, f.exp, f.m);
    let p = wide::exp2m1(&fnum).add(W::ONE).ldexp(i as i32);
    p.sub(W::ONE)
}

impl<M: Memory> Exec<'_, M> {
    /// `D9` register forms from `E0`.
    pub(super) fn x87_d9(&mut self, m: u8) -> Result<(), Exit> {
        self.cpu.ext.fpu.d9(m);
        Ok(())
    }

    /// The environment image (14 bytes with a 16-bit operand size, else 28).
    fn env_image(&self, buf: &mut [u8]) -> usize {
        let f = &self.cpu.ext.fpu;
        let (cw, sw, tw) = (f.cw, f.status(), f.tag_word());
        if self.i.opsize == Size::W {
            let words = [cw, sw, tw, f.fip as u16, f.fcs, f.fdp as u16, f.fds];
            for (i, w) in words.iter().enumerate() {
                buf[2 * i..2 * i + 2].copy_from_slice(&w.to_le_bytes());
            }
            14
        } else {
            let dwords = [
                0xFFFF_0000 | cw as u32,
                0xFFFF_0000 | sw as u32,
                0xFFFF_0000 | tw as u32,
                f.fip as u32,
                f.fcs as u32 | ((f.fop as u32 & 0x7FF) << 16),
                f.fdp as u32,
                0xFFFF_0000 | f.fds as u32,
            ];
            for (i, d) in dwords.iter().enumerate() {
                buf[4 * i..4 * i + 4].copy_from_slice(&d.to_le_bytes());
            }
            28
        }
    }

    /// Loads an environment image; its length.
    fn load_env(&mut self, buf: &[u8]) -> usize {
        let w = |i: usize| u16::from_le_bytes([buf[i], buf[i + 1]]);
        let d = |i: usize| u32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]);
        let f = &mut self.cpu.ext.fpu;
        let len = if self.i.opsize == Size::W {
            f.cw = w(0);
            f.set_status(w(2));
            f.set_tag_word(w(4));
            f.fip = w(6) as u64;
            f.fcs = w(8);
            f.fdp = w(10) as u64;
            f.fds = w(12);
            14
        } else {
            f.cw = w(0);
            f.set_status(w(4));
            f.set_tag_word(w(8));
            f.fip = d(12) as u64;
            f.fcs = w(16);
            f.fop = w(18) & 0x7FF;
            f.fdp = d(20) as u64;
            f.fds = w(24);
            28
        };
        f.summarize();
        len
    }

    pub(super) fn fnstenv(&mut self, at: u64) -> Result<(), Exit> {
        let mut buf = [0u8; 28];
        let n = self.env_image(&mut buf);
        self.x87_write(at, &buf[..n], n, n / 7)?;
        // Every exception masked: nothing is pending any more, ES and B
        // clear (measured: fnsave after fnstenv with a zero divide
        // pending stores FSW 0x3804, the flag kept, ES and B not).
        let f = &mut self.cpu.ext.fpu;
        f.cw |= 0x3F;
        f.summarize();
        Ok(())
    }

    pub(super) fn fldenv(&mut self, at: u64) -> Result<(), Exit> {
        let mut buf = [0u8; 28];
        let n = if self.i.opsize == Size::W { 14 } else { 28 };
        self.x87_read(at, &mut buf[..n], n, n / 7)?;
        self.load_env(&buf);
        Ok(())
    }

    pub(super) fn fnsave(&mut self, at: u64) -> Result<(), Exit> {
        let mut buf = [0u8; 108];
        let n = self.env_image(&mut buf);
        let f = &self.cpu.ext.fpu;
        for i in 0..8u8 {
            let at = n + 10 * i as usize;
            buf[at..at + 10].copy_from_slice(&f.st(i).to_bytes());
        }
        self.x87_write(at, &buf[..n + 80], n, n / 7)?;
        self.cpu.ext.fpu = Fpu::default();
        Ok(())
    }

    pub(super) fn frstor(&mut self, at: u64) -> Result<(), Exit> {
        let mut buf = [0u8; 108];
        let n = if self.i.opsize == Size::W { 14 } else { 28 };
        self.x87_read(at, &mut buf[..n + 80], n, n / 7)?;
        self.load_env(&buf);
        let f = &mut self.cpu.ext.fpu;
        for i in 0..8u8 {
            let at = n + 10 * i as usize;
            let p = f.phys(i);
            f.regs[p] = X80::from_bytes(&buf[at..at + 10]);
        }
        Ok(())
    }

    /// `fbstp m80`: ST(0) rounded to an integer, as packed BCD; pop.
    pub(super) fn fbstp(&mut self, at: u64) -> Result<(), Exit> {
        const INDEFINITE: [u8; 10] = [0, 0, 0, 0, 0, 0, 0, 0xC0, 0xFF, 0xFF];
        let f = &mut self.cpu.ext.fpu;
        let bytes = match f.operand(0) {
            None => {
                if !f.underflow() {
                    return Ok(());
                }
                INDEFINITE
            }
            Some(n) => {
                let fits = matches!(n.kind, Kind::Finite | Kind::Zero);
                let (sign, m, inexact) = if fits { sf::to_integer(n, f.rc()) } else { (false, u128::MAX, false) };
                if m >= 1_000_000_000_000_000_000 {
                    f.raise(flag::IE);
                    if f.unmasked(flag::IE) != 0 {
                        return Ok(());
                    }
                    INDEFINITE
                } else {
                    f.raise(if inexact { flag::PE } else { 0 });
                    let (_, t, _) = sf::to_integer(n, Round::Zero);
                    f.set_c1(m != t);
                    let mut b = [0u8; 10];
                    let mut v = m as u64;
                    for byte in b.iter_mut().take(9) {
                        let lo = (v % 10) as u8;
                        v /= 10;
                        let hi = (v % 10) as u8;
                        v /= 10;
                        *byte = hi << 4 | lo;
                    }
                    b[9] = if sign { 0x80 } else { 0 };
                    b
                }
            }
        };
        self.x87_write(at, &bytes, 0, 1)?;
        self.cpu.ext.fpu.pop();
        Ok(())
    }

    /// Whether `fxsave`/`fxrstor` use the 64-bit image (`fxsave64`, REX.W
    /// in 64-bit mode): FIP at 8 and FDP at 16 as 64 bits, no selectors.
    /// Without REX.W the image is the 32-bit one in 64-bit mode too (the
    /// low halves, FCS and FDS; a 32-bit FIP/FDP loaded zero-extends).
    /// Measured on Windows x64 (`fpu1321.c`, round 1331). The other images
    /// (fnstenv, fnsave) ignore REX.W.
    fn image64(&self) -> bool {
        self.i.long && self.i.rex & 8 != 0
    }

    /// `fxsave`: the FPU, MXCSR and XMM registers in a 512-byte image
    /// (16-byte aligned, else `#GP`). Bytes it does not define (the
    /// registers' padding, 288 on in 32-bit mode, 416 on in 64-bit mode)
    /// are left as they were.
    pub(super) fn fxsave(&mut self, at: u64) -> Result<(), Exit> {
        if at & 15 != 0 {
            return Err(Exit::GeneralProtection);
        }
        let mut buf = [0u8; 512];
        self.ext_read_for_write(at, &mut buf)?;
        let f = &self.cpu.ext.fpu;
        buf[0..2].copy_from_slice(&f.cw.to_le_bytes());
        buf[2..4].copy_from_slice(&f.status().to_le_bytes());
        buf[4] = f.valid;
        buf[5] = 0;
        buf[6..8].copy_from_slice(&(f.fop & 0x7FF).to_le_bytes());
        if self.image64() {
            buf[8..16].copy_from_slice(&f.fip.to_le_bytes());
            buf[16..24].copy_from_slice(&f.fdp.to_le_bytes());
        } else {
            buf[8..12].copy_from_slice(&(f.fip as u32).to_le_bytes());
            buf[12..14].copy_from_slice(&f.fcs.to_le_bytes());
            buf[14..16].fill(0);
            buf[16..20].copy_from_slice(&(f.fdp as u32).to_le_bytes());
            buf[20..22].copy_from_slice(&f.fds.to_le_bytes());
            buf[22..24].fill(0);
        }
        buf[24..28].copy_from_slice(&self.cpu.ext.mxcsr.to_le_bytes());
        buf[28..32].copy_from_slice(&mxcsr::WRITABLE.to_le_bytes());
        for i in 0..8u8 {
            let o = 32 + 16 * i as usize;
            buf[o..o + 10].copy_from_slice(&f.st(i).to_bytes());
        }
        let n = if self.cpu.mode == Mode::Long64 { 16 } else { 8 };
        for i in 0..n {
            let o = 160 + 16 * i;
            buf[o..o + 16].copy_from_slice(&self.cpu.ext.xmm[i].to_le_bytes());
        }
        self.ext_write(at, &buf)?;
        Ok(())
    }

    /// `fxrstor`: the image back (MXCSR with a reserved bit set: `#GP`).
    pub(super) fn fxrstor(&mut self, at: u64) -> Result<(), Exit> {
        if at & 15 != 0 {
            return Err(Exit::GeneralProtection);
        }
        let mut buf = [0u8; 512];
        self.ext_read(at, &mut buf)?;
        let w = |i: usize| u16::from_le_bytes([buf[i], buf[i + 1]]);
        let d = |i: usize| u32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]);
        let q = |i: usize| u64::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3], buf[i + 4], buf[i + 5], buf[i + 6], buf[i + 7]]);
        let mx = d(24);
        if mx & !mxcsr::WRITABLE != 0 {
            return Err(Exit::GeneralProtection);
        }
        let image64 = self.image64();
        let f = &mut self.cpu.ext.fpu;
        f.cw = w(0);
        f.set_status(w(2));
        f.valid = buf[4];
        f.fop = w(6) & 0x7FF;
        if image64 {
            // Canonical: sign-extended from bit 47, as the CPUs keep
            // them (measured: bits 63-48 of the image are not kept; the
            // selectors are not in this image and stay).
            let canon = |v: u64| ((v as i64) << 16 >> 16) as u64;
            f.fip = canon(q(8));
            f.fdp = canon(q(16));
        } else {
            f.fip = d(8) as u64;
            f.fcs = w(12);
            f.fdp = d(16) as u64;
            f.fds = w(20);
        }
        for i in 0..8u8 {
            let o = 32 + 16 * i as usize;
            let p = f.phys(i);
            f.regs[p] = X80::from_bytes(&buf[o..o + 10]);
        }
        f.summarize();
        self.cpu.ext.mxcsr = mx;
        let n = if self.cpu.mode == Mode::Long64 { 16 } else { 8 };
        for i in 0..n {
            let o = 160 + 16 * i;
            let mut b = [0u8; 16];
            b.copy_from_slice(&buf[o..o + 16]);
            self.cpu.ext.xmm[i] = u128::from_le_bytes(b);
        }
        Ok(())
    }
}
