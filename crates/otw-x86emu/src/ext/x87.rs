//! The x87: the register stack, exceptions, and the instructions that
//! load, store, compute and compare (`D8`-`DF`); the rest is in
//! `x87_more`.
//!
//! Stack faults: reading an empty register is IE and SF with C1 clear
//! (masked: the operand is the real indefinite); pushing onto a full
//! stack (ST(7) in use) is IE and SF with C1 set (masked: the
//! indefinite is pushed). An unmasked invalid, denormal or zero-divide
//! leaves the destination and TOP as they were; an unmasked overflow or
//! underflow into a register delivers the result with its exponent
//! scaled by 2^-24576 or 2^24576, into memory stores nothing.

use super::softfloat::{self as sf, flag, Exact, Format, Kind, Num, Order, Rounded, X80, UNBOUNDED};
use super::{fsw, Fpu};
use crate::decode::{Exec, Loc};
use crate::memory::Memory;
use crate::state::{flags as ef, Exit, Seg, Size};

/// A result for a register: the value, the flags, C1, and what an
/// unmasked overflow or underflow delivers instead.
#[derive(Clone, Copy, Debug)]
pub(super) struct Out {
    pub value: X80,
    pub flags: u8,
    pub up: bool,
    pub scaled: Option<X80>,
}

impl Out {
    pub fn of(value: X80, flags: u8) -> Out {
        Out { value, flags, up: false, scaled: None }
    }
}

/// A finite (normal-range), zero or infinite operand as a register; a
/// NaN quieted.
pub(crate) fn x80_of(n: Num) -> X80 {
    match n.kind {
        Kind::Finite => X80::new((n.sign as u16) << 15 | (n.exp + 16383) as u16, n.sig),
        Kind::Unsupported => X80::INDEFINITE,
        _ => sf::special80(n),
    }
}

/// The x87's choice of NaN (or the indefinite for an unsupported
/// operand) when an operand is one: the result and IE.
pub(super) fn nan_operands(a: Num, b: Option<Num>) -> Option<Out> {
    let bk = b.map(|b| b.kind);
    if a.kind == Kind::Unsupported || bk == Some(Kind::Unsupported) {
        return Some(Out::of(X80::INDEFINITE, flag::IE));
    }
    let snan = a.kind == Kind::SNaN || bk == Some(Kind::SNaN);
    let ie = if snan { flag::IE } else { 0 };
    let pick = match b {
        Some(b) if b.is_nan() && a.is_nan() => {
            // A QNaN over an SNaN; else the larger significand; else the
            // positive one.
            if a.kind != b.kind {
                if a.kind == Kind::QNaN {
                    a
                } else {
                    b
                }
            } else if a.sig != b.sig {
                if a.sig > b.sig {
                    a
                } else {
                    b
                }
            } else if !a.sign {
                a
            } else {
                b
            }
        }
        Some(b) if b.is_nan() => b,
        _ if a.is_nan() => a,
        _ => return None,
    };
    Some(Out::of(sf::special80(pick), ie))
}

impl Fpu {
    #[inline(always)]
    pub(super) fn rc(&self) -> sf::Round {
        sf::Round::from_bits((self.cw >> 10) as u32)
    }

    /// The format of arithmetic results (precision control).
    #[inline(always)]
    pub(super) fn format(&self) -> Format {
        Format::x87(self.cw >> 8)
    }

    /// The exceptions of `flags` that are not masked.
    #[inline(always)]
    pub(super) fn unmasked(&self, flags: u8) -> u8 {
        flags & !(self.cw as u8) & 0x3F
    }

    /// Sets exception flags, and ES and B when one is unmasked.
    pub(super) fn raise(&mut self, flags: u8) {
        self.sw |= flags as u16;
        if self.unmasked(flags) != 0 {
            self.sw |= fsw::ES | fsw::B;
        }
    }

    /// Recomputes ES and B from the flags and masks (`fldcw`, `fldenv`,
    /// `frstor`, `fxrstor`).
    pub(super) fn summarize(&mut self) {
        if self.unmasked(self.sw as u8) != 0 {
            self.sw |= fsw::ES | fsw::B;
        } else {
            self.sw &= !(fsw::ES | fsw::B);
        }
    }

    #[inline(always)]
    pub(super) fn set_c1(&mut self, on: bool) {
        self.sw = (self.sw & !fsw::C1) | if on { fsw::C1 } else { 0 };
    }

    /// Sets C3, C2, C0 for an order (C1 cleared).
    pub(super) fn set_order(&mut self, o: Order) {
        let cc = match o {
            Order::Greater => 0,
            Order::Less => fsw::C0,
            Order::Equal => fsw::C3,
            Order::Unordered => fsw::C3 | fsw::C2 | fsw::C0,
        };
        self.sw = (self.sw & !fsw::CC) | cc;
    }

    /// A stack underflow: whether it is masked.
    pub(super) fn underflow(&mut self) -> bool {
        self.raise(flag::IE);
        self.sw |= fsw::SF;
        self.set_c1(false);
        self.cw & 1 != 0
    }

    /// Writes ST(i) (in use from now on).
    #[inline(always)]
    pub(super) fn set_st(&mut self, i: u8, v: X80) {
        let p = self.phys(i);
        self.regs[p] = v;
        self.valid |= 1 << p;
    }

    #[inline(always)]
    pub(super) fn pop(&mut self) {
        self.valid &= !(1 << self.top);
        self.top = (self.top + 1) & 7;
    }

    /// Whether a push has room; if not, the stack overflow (masked: the
    /// push goes on with the indefinite, `Some(false)`; unmasked: `None`).
    pub(super) fn push_check(&mut self) -> Option<bool> {
        if self.empty(7) {
            return Some(true);
        }
        self.raise(flag::IE);
        self.sw |= fsw::SF;
        self.set_c1(true);
        if self.cw & 1 != 0 {
            Some(false)
        } else {
            None
        }
    }

    /// Pushes a computed value (stack overflow checked first).
    pub(super) fn push_out(&mut self, out: Out) {
        match self.push_check() {
            None => {}
            Some(false) => {
                self.top = (self.top + 7) & 7;
                self.set_st(0, X80::INDEFINITE);
            }
            Some(true) => {
                if self.unmasked(out.flags & flag::PRE) != 0 {
                    self.raise(out.flags & flag::PRE);
                    return;
                }
                self.raise(out.flags);
                self.set_c1(out.up);
                self.top = (self.top + 7) & 7;
                self.set_st(0, out.scaled.unwrap_or(out.value));
            }
        }
    }

    /// ST(i) unpacked, or `None` when empty.
    #[inline(always)]
    pub(super) fn operand(&self, i: u8) -> Option<Num> {
        if self.empty(i) {
            None
        } else {
            Some(sf::unpack80(self.st(i)))
        }
    }

    /// Rounds a result for a register.
    pub(super) fn finish(&self, x: Exact, fmt: Format, flags: u8) -> Out {
        match x {
            Exact::Invalid => Out::of(X80::INDEFINITE, flags | flag::IE),
            Exact::DivZero(s) => Out::of(sf::special80(Num::inf(s)), flags | flag::ZE),
            Exact::Zero(s) => Out::of(sf::special80(Num::zero(s)), flags),
            Exact::Inf(s) => Out::of(sf::special80(Num::inf(s)), flags),
            Exact::Value { sign, exp, sig } => self.finish_value(fmt, flags, sign, exp, sig),
        }
    }

    pub(super) fn finish_value(&self, fmt: Format, flags: u8, sign: bool, exp: i32, sig: u128) -> Out {
        let rc = self.rc();
        let r = sf::round(fmt, rc, sign, exp, sig);
        let mut out = Out { value: sf::pack80(&r), flags: flags | r.flags, up: r.up, scaled: None };
        let over = r.flags & flag::OE != 0 && self.unmasked(flag::OE) != 0;
        let under = r.tiny && self.unmasked(flag::UE) != 0;
        if over || under {
            let u = sf::round(Format { precision: fmt.precision, ..UNBOUNDED }, rc, sign, exp, sig);
            let shift = if over { -24576 } else { 24576 };
            out.scaled = Some(sf::pack80(&Rounded { exp: u.exp + shift, ..u }));
            out.flags = flags | if over { flag::OE } else { flag::UE } | (u.flags & flag::PE);
            out.up = u.up;
        }
        out
    }

    /// Puts a result into ST(dst) (and pops) unless a pre-computation
    /// exception is unmasked.
    pub(super) fn deliver(&mut self, dst: u8, out: Out, pop: bool) {
        let pre = out.flags & flag::PRE;
        if self.unmasked(pre) != 0 {
            self.raise(pre);
            return;
        }
        self.raise(out.flags);
        self.set_c1(out.up);
        self.set_st(dst, out.scaled.unwrap_or(out.value));
        if pop {
            self.pop();
        }
    }

    /// `a op b`: 0 add, 1 mul, 4 sub (`a - b`), 5 subr (`b - a`), 6 div
    /// (`a / b`), 7 divr (`b / a`).
    pub(super) fn binop(&self, kind: u8, a: Num, b: Num) -> Out {
        let (x, y) = if kind == 5 || kind == 7 { (b, a) } else { (a, b) };
        if let Some(out) = nan_operands(x, Some(y)) {
            return out;
        }
        let de = if x.denormal || y.denormal { flag::DE } else { 0 };
        let neg = Num { sign: !y.sign, ..y };
        let e = match kind {
            0 => sf::add(x, y, self.rc()),
            1 => sf::mul(x, y),
            4 | 5 => sf::add(x, neg, self.rc()),
            _ => sf::div(x, y),
        };
        self.finish(e, self.format(), de)
    }

    /// ST(dst) = ST(dst) op ST(other) (and a pop).
    pub(super) fn arith_st(&mut self, kind: u8, dst: u8, other: u8, pop: bool) {
        match (self.operand(dst), self.operand(other)) {
            (Some(a), Some(b)) => {
                let out = self.binop(kind, a, b);
                self.deliver(dst, out, pop);
            }
            _ => self.underflow_into(dst, pop),
        }
    }

    /// A stack underflow whose masked response is the indefinite in
    /// ST(dst) (and a pop).
    pub(super) fn underflow_into(&mut self, dst: u8, pop: bool) {
        if self.underflow() {
            self.set_st(dst, X80::INDEFINITE);
            if pop {
                self.pop();
            }
        }
    }

    /// Compares two operands (`None`: an empty register): the order to
    /// set, or `None` when an unmasked exception stops the instruction.
    /// `quiet`: only SNaNs are invalid (`fucom`).
    pub(super) fn compare(&mut self, a: Option<Num>, b: Option<Num>, quiet: bool) -> Option<Order> {
        let (a, b) = match (a, b) {
            (Some(a), Some(b)) => (a, b),
            _ => {
                return if self.underflow() { Some(Order::Unordered) } else { None };
            }
        };
        let o = sf::compare(a, b);
        let bad = |n: &Num| n.kind == Kind::Unsupported || n.kind == Kind::SNaN || (!quiet && n.kind == Kind::QNaN);
        let mut f = 0;
        if bad(&a) || bad(&b) {
            f |= flag::IE;
        } else if o != Order::Unordered && (a.denormal || b.denormal) {
            f |= flag::DE;
        }
        self.raise(f);
        if self.unmasked(f) != 0 {
            return None;
        }
        self.set_c1(false);
        Some(o)
    }

    /// Converts ST(0) for a store to memory: single (`bits` 32) or double
    /// (64). The bits and the flags, or `None` when nothing is stored.
    pub(super) fn store_real(&mut self, bits: u32) -> Option<u64> {
        let Some(n) = self.operand(0) else {
            if !self.underflow() {
                return None;
            }
            return Some(if bits == 32 { 0xFFC0_0000 } else { 0xFFF8_0000_0000_0000 });
        };
        let special = |n: Num| if bits == 32 { sf::special32(n) as u64 } else { sf::special64(n) };
        let (value, flags, up, tiny) = match n.kind {
            Kind::Unsupported => (special(Num { kind: Kind::QNaN, sign: true, sig: 3 << 62, ..n }), flag::IE, false, false),
            Kind::SNaN => (special(n), flag::IE, false, false),
            Kind::QNaN | Kind::Zero | Kind::Inf => (special(n), 0, false, false),
            Kind::Finite => {
                let fmt = if bits == 32 { sf::F32 } else { sf::F64 };
                let r = sf::round(fmt, self.rc(), n.sign, n.exp, (n.sig as u128) << 64);
                let v = if bits == 32 { sf::pack32(&r) as u64 } else { sf::pack64(&r) };
                (v, r.flags, r.up, r.tiny)
            }
        };
        let mut flags = flags;
        if tiny && self.unmasked(flag::UE) != 0 {
            flags |= flag::UE;
        }
        self.raise(flags);
        if self.unmasked(flags & (flag::IE | flag::OE | flag::UE)) != 0 {
            return None;
        }
        self.set_c1(up);
        Some(value)
    }

    /// Converts ST(0) to a signed integer of `bits` bits (`truncate`:
    /// `fisttp`), or `None` when nothing is stored.
    pub(super) fn store_int(&mut self, bits: u32, truncate: bool) -> Option<u64> {
        let indefinite = 1u64 << (bits - 1);
        let Some(n) = self.operand(0) else {
            return if self.underflow() { Some(indefinite) } else { None };
        };
        let rc = if truncate { sf::Round::Zero } else { self.rc() };
        let (v, inexact) = sf::to_int(n, rc, bits);
        let (value, flags) = match v {
            Some(v) => (v as u64, if inexact { flag::PE } else { 0 }),
            None => (indefinite, flag::IE),
        };
        self.raise(flags);
        if self.unmasked(flags & flag::IE) != 0 {
            return None;
        }
        let up = inexact && v.is_some() && {
            let (_, m, _) = sf::to_integer(n, rc);
            let (_, t, _) = sf::to_integer(n, sf::Round::Zero);
            m != t
        };
        self.set_c1(up);
        Some(value & if bits == 64 { u64::MAX } else { (1 << bits) - 1 })
    }

    /// `fld` of a single or double: pushes it (an SNaN is IE, a denormal
    /// DE).
    pub(super) fn load_real(&mut self, n: Num) {
        let out = if n.kind == Kind::SNaN {
            Out::of(sf::special80(n), flag::IE)
        } else {
            Out::of(x80_of(n), if n.denormal { flag::DE } else { 0 })
        };
        self.push_out(out);
    }
}

impl<M: Memory> Exec<'_, M> {
    /// `D8`-`DF`: an x87 instruction. A fault leaves the FPU as it was.
    pub(crate) fn x87(&mut self, op: u8) -> Result<(), Exit> {
        let saved = self.cpu.ext.fpu.clone();
        let result = self.x87_op(op);
        if result.is_err() {
            self.cpu.ext.fpu = saved;
        }
        result
    }

    fn x87_op(&mut self, op: u8) -> Result<(), Exit> {
        match self.modrm()? {
            Loc::Mem(at) => self.x87_mem(op, self.reg_field(), at),
            Loc::Reg(i) => {
                let m = self.i.modrm;
                if !x87_reg_valid(op, m) {
                    return Err(Exit::InvalidOpcode);
                }
                let nowait = (op == 0xDB && (0xE0..=0xE4).contains(&m)) || (op == 0xDF && m == 0xE0);
                if !nowait {
                    self.fwait()?;
                    self.note_x87(op, None);
                }
                self.x87_reg(op, self.reg_field(), i & 7, m)
            }
        }
    }

    /// Records the last x87 instruction (FOP, FIP, FCS, FDP, FDS).
    fn note_x87(&mut self, op: u8, operand: Option<u64>) {
        let f = &mut self.cpu.ext.fpu;
        f.fop = ((op as u16 & 7) << 8) | self.i.modrm as u16;
        f.fip = self.i.start;
        f.fcs = self.cpu.selector[Seg::Cs as usize];
        if operand.is_some() {
            f.fdp = self.i.ea;
            f.fds = self.cpu.selector[self.i.seg.unwrap_or(Seg::Ds) as usize];
        }
    }

    /// An m80 operand (in pieces: `x87_pieces`).
    fn load_bytes<const N: usize>(&mut self, at: u64) -> Result<[u8; N], Exit> {
        let mut b = [0u8; N];
        self.x87_read(at, &mut b, 0, 1)?;
        Ok(b)
    }

    fn x87_mem(&mut self, op: u8, r: u8, at: u64) -> Result<(), Exit> {
        if matches!((op, r), (0xD9, 1) | (0xDB, 4) | (0xDB, 6) | (0xDD, 5)) {
            return Err(Exit::InvalidOpcode);
        }
        let control = matches!((op, r), (0xD9, 4..=7) | (0xDD, 4 | 6 | 7));
        let nowait = matches!((op, r), (0xD9, 6 | 7) | (0xDD, 6 | 7));
        if !nowait {
            self.fwait()?;
        }
        if !control {
            self.note_x87(op, Some(at));
        }
        match op {
            0xD8 | 0xDA | 0xDC | 0xDE => {
                let b = match op {
                    0xD8 => sf::unpack32(self.load(at, Size::D)? as u32),
                    0xDC => sf::unpack64(self.load(at, Size::Q)?),
                    0xDA => Num::from_int(self.load(at, Size::D)? as i32 as i64),
                    _ => Num::from_int(self.load(at, Size::W)? as i16 as i64),
                };
                let f = &mut self.cpu.ext.fpu;
                if r == 2 || r == 3 {
                    if let Some(o) = f.compare(f.operand(0), Some(b), false) {
                        f.set_order(o);
                        if r == 3 {
                            f.pop();
                        }
                    }
                } else if let Some(a) = f.operand(0) {
                    let out = f.binop(r, a, b);
                    f.deliver(0, out, false);
                } else {
                    f.underflow_into(0, false);
                }
                Ok(())
            }
            0xD9 => match r {
                0 => {
                    let v = sf::unpack32(self.load(at, Size::D)? as u32);
                    self.cpu.ext.fpu.load_real(v);
                    Ok(())
                }
                2 | 3 => self.fst_real(at, 32, r == 3),
                4 => self.fldenv(at).map(|_| ()),
                5 => {
                    let cw = self.load(at, Size::W)? as u16;
                    let f = &mut self.cpu.ext.fpu;
                    f.cw = cw;
                    f.summarize();
                    Ok(())
                }
                6 => self.fnstenv(at),
                _ => {
                    let cw = self.cpu.ext.fpu.cw;
                    self.store(at, Size::W, cw as u64)
                }
            },
            0xDB => match r {
                0 => {
                    let v = self.load(at, Size::D)? as i32 as i64;
                    self.cpu.ext.fpu.push_out(Out::of(x80_of(Num::from_int(v)), 0));
                    Ok(())
                }
                1..=3 => self.fist(at, 32, r == 1, r != 2),
                5 => {
                    let b = self.load_bytes::<10>(at)?;
                    self.cpu.ext.fpu.push_out(Out::of(X80::from_bytes(&b), 0));
                    Ok(())
                }
                _ => {
                    let f = &mut self.cpu.ext.fpu;
                    let v = if f.empty(0) {
                        if !f.underflow() {
                            return Ok(());
                        }
                        X80::INDEFINITE
                    } else {
                        f.st(0)
                    };
                    self.x87_write(at, &v.to_bytes(), 0, 1)?;
                    self.cpu.ext.fpu.pop();
                    Ok(())
                }
            },
            0xDD => match r {
                0 => {
                    let v = sf::unpack64(self.load(at, Size::Q)?);
                    self.cpu.ext.fpu.load_real(v);
                    Ok(())
                }
                1 => self.fist(at, 64, true, true),
                2 | 3 => self.fst_real(at, 64, r == 3),
                4 => self.frstor(at),
                6 => self.fnsave(at),
                _ => {
                    let sw = self.cpu.ext.fpu.status();
                    self.store(at, Size::W, sw as u64)
                }
            },
            _ => match r {
                0 | 5 => {
                    let v = if r == 0 { self.load(at, Size::W)? as i16 as i64 } else { self.load(at, Size::Q)? as i64 };
                    self.cpu.ext.fpu.push_out(Out::of(x80_of(Num::from_int(v)), 0));
                    Ok(())
                }
                1..=3 => self.fist(at, 16, r == 1, r != 2),
                4 => {
                    let b = self.load_bytes::<10>(at)?;
                    let v = super::x87_more::from_bcd(&b);
                    self.cpu.ext.fpu.push_out(Out::of(v, 0));
                    Ok(())
                }
                6 => self.fbstp(at),
                _ => self.fist(at, 64, false, true),
            },
        }
    }

    /// `fst`/`fstp` to a single or double.
    fn fst_real(&mut self, at: u64, bits: u32, pop: bool) -> Result<(), Exit> {
        let Some(v) = self.cpu.ext.fpu.store_real(bits) else {
            return Ok(());
        };
        let size = if bits == 32 { Size::D } else { Size::Q };
        self.store(at, size, v)?;
        if pop {
            self.cpu.ext.fpu.pop();
        }
        Ok(())
    }

    /// `fist`, `fistp`, `fisttp`.
    fn fist(&mut self, at: u64, bits: u32, truncate: bool, pop: bool) -> Result<(), Exit> {
        let Some(v) = self.cpu.ext.fpu.store_int(bits, truncate) else {
            return Ok(());
        };
        let size = match bits {
            16 => Size::W,
            32 => Size::D,
            _ => Size::Q,
        };
        self.store(at, size, v)?;
        if pop {
            self.cpu.ext.fpu.pop();
        }
        Ok(())
    }

    fn x87_reg(&mut self, op: u8, r: u8, i: u8, m: u8) -> Result<(), Exit> {
        let f = &mut self.cpu.ext.fpu;
        match (op, r) {
            (0xD8, 2 | 3) | (0xDC, 2 | 3) | (0xDE, 2) | (0xDD, 4 | 5) => {
                // fcom, fcomp (and their aliases), fucom, fucomp.
                let quiet = op == 0xDD;
                if let Some(o) = f.compare(f.operand(0), f.operand(i), quiet) {
                    f.set_order(o);
                    if r & 1 == 1 || op == 0xDE {
                        f.pop();
                    }
                }
            }
            (0xDE, 3) | (0xDA, 5) => {
                // fcompp, fucompp.
                if let Some(o) = f.compare(f.operand(0), f.operand(1), op == 0xDA) {
                    f.set_order(o);
                    f.pop();
                    f.pop();
                }
            }
            (0xD8, _) => f.arith_st(r, 0, i, false),
            (0xDC, _) | (0xDE, _) => {
                let kind = if r >= 4 { r ^ 1 } else { r };
                f.arith_st(kind, i, 0, op == 0xDE);
            }
            (0xD9, 0) => {
                // fld st(i): read before the push.
                let v = f.operand(i);
                match v {
                    Some(_) => {
                        let v = f.st(i);
                        f.push_out(Out::of(v, 0));
                    }
                    None => {
                        if f.underflow() {
                            f.push_out(Out::of(X80::INDEFINITE, 0));
                        }
                    }
                }
            }
            (0xD9, 1) | (0xDD, 1) | (0xDF, 1) => f.fxch(i),
            (0xD9, 2) => {}
            (0xD9, 3) | (0xDD, 2 | 3) | (0xDF, 2 | 3) => {
                // fst/fstp st(i) (D9 D8 and DF D0/D8: fstp aliases).
                let pop = !(op == 0xDD && r == 2);
                if f.empty(0) {
                    if f.underflow() {
                        f.set_st(i, X80::INDEFINITE);
                        if pop {
                            f.pop();
                        }
                    }
                } else {
                    let v = f.st(0);
                    f.set_c1(false);
                    f.set_st(i, v);
                    if pop {
                        f.pop();
                    }
                }
            }
            (0xD9, _) => return self.x87_d9(m),
            (0xDA, _) | (0xDB, 0..=3) => {
                let cc = [2u8, 4, 6, 10][r as usize] + (op == 0xDB) as u8;
                let take = self.cpu.condition(cc);
                let f = &mut self.cpu.ext.fpu;
                if f.empty(i) || f.empty(0) {
                    if f.underflow() && take {
                        f.set_st(0, X80::INDEFINITE);
                    }
                } else {
                    f.set_c1(false);
                    if take {
                        let v = f.st(i);
                        f.set_st(0, v);
                    }
                }
            }
            (0xDB, 4) => match m {
                0xE2 => f.sw &= !(0x80FF),
                0xE3 => {
                    *f = Fpu::default();
                }
                // fneni, fndisi, fnsetpm: no-ops.
                _ => {}
            },
            (0xDB, 5 | 6) | (0xDF, 5 | 6) => {
                // fucomi, fcomi, fucomip, fcomip.
                let quiet = r == 5;
                if let Some(o) = f.compare(f.operand(0), f.operand(i), quiet) {
                    if op == 0xDF {
                        f.pop();
                    }
                    let fl = match o {
                        Order::Greater => 0,
                        Order::Less => ef::CF,
                        Order::Equal => ef::ZF,
                        Order::Unordered => ef::ZF | ef::PF | ef::CF,
                    };
                    self.set_arith(fl);
                }
            }
            (0xDD, 0) | (0xDF, 0) => {
                // ffree, ffreep.
                let p = f.phys(i);
                f.valid &= !(1 << p);
                if op == 0xDF {
                    f.pop();
                }
            }
            (0xDF, 4) => {
                let sw = f.status();
                self.set_reg(0, Size::W, sw as u64);
            }
            _ => return Err(Exit::InvalidOpcode),
        }
        Ok(())
    }
}

impl Fpu {
    /// `fxch st(i)`.
    fn fxch(&mut self, i: u8) {
        if self.empty(0) || self.empty(i) {
            if !self.underflow() {
                return;
            }
            for j in [0, i] {
                if self.empty(j) {
                    self.set_st(j, X80::INDEFINITE);
                }
            }
        } else {
            self.set_c1(false);
        }
        let (a, b) = (self.st(0), self.st(i));
        self.set_st(0, b);
        self.set_st(i, a);
    }
}

/// Whether a register form (ModRM `m` of 0xC0 and up) is an instruction.
fn x87_reg_valid(op: u8, m: u8) -> bool {
    match op {
        0xD9 => !matches!(m, 0xD1..=0xD7 | 0xE2 | 0xE3 | 0xE6 | 0xE7 | 0xEF),
        0xDA => m < 0xE0 || m == 0xE9,
        0xDB => m < 0xE5 || (0xE8..0xF8).contains(&m),
        0xDD => m < 0xF0,
        0xDE => !matches!(m, 0xD8 | 0xDA..=0xDF),
        0xDF => m < 0xE1 || (0xE8..0xF8).contains(&m),
        _ => true,
    }
}
