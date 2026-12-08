//! Expressions: names, literals, operators with HLSL's conversions,
//! swizzles, indexing, constructors, casts and calls (user functions,
//! intrinsics in `intrinsics`, object methods).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::gen::{err, At, Gen, Val, R, TRUE};
use super::parse::Expr;
use super::types::{numeric, Ty, B, BOOL};
use crate::win32::d3d11::dxbc::op;

/// The kind two operands meet at: float over uint over int (bools count
/// as int).
pub(super) fn common_base(a: B, b: B) -> B {
    if a == B::Float || b == B::Float {
        B::Float
    } else if a == B::Uint || b == B::Uint {
        B::Uint
    } else {
        B::Int
    }
}

/// The shape two operands meet at, with components of `b`.
pub(super) fn common_shape(a: &Ty, c: &Ty, b: B) -> R<Ty> {
    Ok(match (a, c) {
        (Ty::Scalar(_), Ty::Scalar(_)) => Ty::Scalar(b),
        (Ty::Scalar(_), other) | (other, Ty::Scalar(_)) => other.with_base(b),
        (Ty::Vector(_, n), Ty::Vector(_, m)) => Ty::Vector(b, (*n).min(*m)),
        (Ty::Matrix(_, r, k), Ty::Matrix(_, r2, k2)) => Ty::Matrix(b, (*r).min(*r2), (*k).min(*k2)),
        (Ty::Vector(_, n), Ty::Matrix(_, r, k)) | (Ty::Matrix(_, r, k), Ty::Vector(_, n)) if (*r == 1 || *k == 1) => {
            Ty::Vector(b, (*n).min((*r).max(*k)))
        }
        _ => return err(format!("no operator for {} and {}", a.name(), c.name())),
    })
}

fn swizzle_letters(name: &str) -> Option<Vec<u8>> {
    if name.is_empty() || name.len() > 4 {
        return None;
    }
    let xyzw = name.chars().map(|c| "xyzw".find(c).map(|i| i as u8)).collect::<Option<Vec<u8>>>();
    xyzw.or_else(|| name.chars().map(|c| "rgba".find(c).map(|i| i as u8)).collect())
}

/// `_m01_m12` (from zero) or `_12_23` (from one): (row, column) pairs.
fn matrix_swizzle(name: &str) -> Option<Vec<(u8, u8)>> {
    let mut out = Vec::new();
    for part in name.split('_').skip(1) {
        let b = part.as_bytes();
        let (r, c) = match b {
            [b'm', r, c] => (r.checked_sub(b'0')?, c.checked_sub(b'0')?),
            [r, c] => (r.checked_sub(b'1')?, c.checked_sub(b'1')?),
            _ => return None,
        };
        if r > 3 || c > 3 {
            return None;
        }
        out.push((r, c));
    }
    if !name.starts_with('_') || out.is_empty() || out.len() > 4 {
        return None;
    }
    Some(out)
}

/// A binary operation on constants, component by component.
fn fold(op: &str, b: B, x: u32, y: u32) -> Option<u32> {
    let f = |v: u32| f32::from_bits(v);
    let bool_ = |c: bool| if c { TRUE } else { 0 };
    Some(match b {
        B::Float => match op {
            "+" => (f(x) + f(y)).to_bits(),
            "-" => (f(x) - f(y)).to_bits(),
            "*" => (f(x) * f(y)).to_bits(),
            "/" => (f(x) / f(y)).to_bits(),
            "<" => bool_(f(x) < f(y)),
            ">" => bool_(f(x) > f(y)),
            "<=" => bool_(f(x) <= f(y)),
            ">=" => bool_(f(x) >= f(y)),
            "==" => bool_(f(x) == f(y)),
            "!=" => bool_(f(x) != f(y)),
            _ => return None,
        },
        B::Int | B::Bool => {
            let (a, c) = (x as i32, y as i32);
            match op {
                "+" => a.wrapping_add(c) as u32,
                "-" => a.wrapping_sub(c) as u32,
                "*" => a.wrapping_mul(c) as u32,
                "/" if c != 0 => a.wrapping_div(c) as u32,
                "%" if c != 0 => a.wrapping_rem(c) as u32,
                "<<" => (a as u32).wrapping_shl(y & 31),
                ">>" => (a >> (y & 31)) as u32,
                "&" => x & y,
                "|" => x | y,
                "^" => x ^ y,
                "<" => bool_(a < c),
                ">" => bool_(a > c),
                "<=" => bool_(a <= c),
                ">=" => bool_(a >= c),
                "==" => bool_(a == c),
                "!=" => bool_(a != c),
                _ => return None,
            }
        }
        B::Uint => match op {
            "+" => x.wrapping_add(y),
            "-" => x.wrapping_sub(y),
            "*" => x.wrapping_mul(y),
            "/" if y != 0 => x / y,
            "%" if y != 0 => x % y,
            "<<" => x.wrapping_shl(y & 31),
            ">>" => x.wrapping_shr(y & 31),
            "&" => x & y,
            "|" => x | y,
            "^" => x ^ y,
            "<" => bool_(x < y),
            ">" => bool_(x > y),
            "<=" => bool_(x <= y),
            ">=" => bool_(x >= y),
            "==" => bool_(x == y),
            "!=" => bool_(x != y),
            _ => return None,
        },
    })
}

impl Gen {
    pub fn expr(&mut self, e: &Expr) -> R<Val> {
        match e {
            Expr::Int(v, unsigned) => {
                if *unsigned || *v > i64::from(i32::MAX) {
                    Ok(Val::uint(*v as u32))
                } else {
                    Ok(Val::int(*v as i32))
                }
            }
            Expr::Float(v) => Ok(Val::float(*v)),
            Expr::Bool(v) => Ok(Val::imm(BOOL, [if *v { TRUE } else { 0 }; 4])),
            Expr::Name(name) => self.name(name),
            Expr::Field(base, name) => {
                let v = self.expr(base)?;
                self.field(&v, name)
            }
            Expr::Index(base, index) => {
                let v = self.expr(base)?;
                let i = self.expr(index)?;
                self.element(&v, &i)
            }
            Expr::Unary(op, x) => self.unary(op, x),
            Expr::Post(op, x) => {
                let place = self.expr(x)?;
                let old = self.copy(&place)?;
                let one = self.coerce(&Val::int(1), &place.ty.with_base(place.ty.base().unwrap_or(B::Int)))?;
                let new = self.binary(if *op == "++" { "+" } else { "-" }, &place, &one)?;
                let new = self.coerce(&new, &place.ty)?;
                self.store(&place, &new)?;
                Ok(old)
            }
            Expr::Binary(op, a, b) => {
                let x = self.expr(a)?;
                let y = self.expr(b)?;
                self.binary(op, &x, &y)
            }
            Expr::Assign(op, target, value) => {
                let place = self.expr(target)?;
                let v = if *op == "=" { self.expr_for(value, &place.ty.clone())? } else { self.expr(value)? };
                let v = if *op == "=" { v } else { self.binary(op, &place, &v)? };
                let v = self.coerce(&v, &place.ty)?;
                self.store(&place, &v)?;
                Ok(place)
            }
            Expr::Ternary(c, a, b) => {
                let cond = self.expr(c)?;
                let x = self.expr(a)?;
                let y = self.expr(b)?;
                self.select(&cond, &x, &y)
            }
            Expr::Comma(a, b) => {
                self.expr(a)?;
                self.expr(b)
            }
            Expr::Cast(t, x) => {
                let ty = self.resolve(t)?;
                let v = self.expr(x)?;
                self.coerce(&v, &ty)
            }
            Expr::Construct(t, args) => {
                let ty = self.resolve(t)?;
                self.construct(&ty, args)
            }
            Expr::List(_) => err("an initializer list where no type is known"),
            Expr::Call(name, args) => self.call(name, args),
            Expr::Method(object, name, args) => {
                let o = self.expr(object)?;
                self.method(&o, name, args)
            }
        }
    }

    fn name(&mut self, name: &str) -> R<Val> {
        match self.lookup_name(name) {
            Some(v) => Ok(v),
            None => err(format!("undeclared identifier '{name}'")),
        }
    }

    fn field(&mut self, v: &Val, name: &str) -> R<Val> {
        match &v.ty {
            Ty::Struct(s) => {
                let index = s.fields.iter().position(|f| f.name == name).ok_or_else(|| format!("error X3018: invalid subscript '{name}'"))?;
                let parts = self.parts(v)?;
                Ok(parts[index].clone())
            }
            Ty::Scalar(_) | Ty::Vector(..) => {
                let comps = swizzle_letters(name).ok_or_else(|| format!("error X3018: invalid subscript '{name}'"))?;
                self.swizzle(v, &comps)
            }
            Ty::Matrix(b, ..) => {
                let pairs = matrix_swizzle(name).ok_or_else(|| format!("error X3018: invalid subscript '{name}'"))?;
                let rows = self.parts(v)?;
                let mut comps = Vec::new();
                for (r, c) in pairs {
                    let row = rows.get(r as usize).cloned().ok_or("matrix subscript out of range")?;
                    comps.push(self.component(&row, c)?);
                }
                if comps.len() == 1 {
                    return Ok(comps.remove(0));
                }
                Ok(Val { ty: Ty::Vector(*b, comps.len() as u8), at: At::Gather(comps) })
            }
            _ => err(format!("error X3018: invalid subscript '{name}'")),
        }
    }

    fn unary(&mut self, op: &str, x: &Expr) -> R<Val> {
        match op {
            "++" | "--" => {
                let place = self.expr(x)?;
                let one = self.coerce(&Val::int(1), &place.ty.with_base(place.ty.base().unwrap_or(B::Int)))?;
                let new = self.binary(if op == "++" { "+" } else { "-" }, &place, &one)?;
                let new = self.coerce(&new, &place.ty)?;
                self.store(&place, &new)?;
                Ok(place)
            }
            "+" => self.expr(x),
            "-" => {
                let v = self.expr(x)?;
                self.negate(&v)
            }
            "!" => {
                let v = self.expr(x)?;
                let b = self.convert(&v, B::Bool)?;
                self.map(&b, &mut |g, p| {
                    if let Some(bits) = p.as_imm() {
                        return Ok(Val::imm(p.ty.clone(), bits.map(|x| !x)));
                    }
                    g.op(op::NOT, p.ty.clone(), &[&p])
                })
            }
            "~" => {
                let v = self.expr(x)?;
                let v = if v.ty.base() == Some(B::Bool) { self.convert(&v, B::Int)? } else { v };
                self.map(&v, &mut |g, p| {
                    if let Some(bits) = p.as_imm() {
                        return Ok(Val::imm(p.ty.clone(), bits.map(|x| !x)));
                    }
                    g.op(op::NOT, p.ty.clone(), &[&p])
                })
            }
            _ => err(format!("unknown operator {op}")),
        }
    }

    /// `f` on a scalar or vector, or on each row or element of an
    /// aggregate.
    pub fn map(&mut self, v: &Val, f: &mut dyn FnMut(&mut Gen, Val) -> R<Val>) -> R<Val> {
        if v.ty.is_vector_like() {
            return f(self, v.clone());
        }
        let parts = self.parts(v)?;
        let mut out = Vec::new();
        for p in parts {
            out.push(self.map(&p, f)?);
        }
        let ty = match (&v.ty, out.first().and_then(|o| o.ty.base())) {
            (t, Some(b)) => t.with_base(b),
            (t, None) => t.clone(),
        };
        Ok(Val { ty, at: At::Parts(out) })
    }

    /// `f` on matching parts of two values of one shape.
    pub fn map2(&mut self, a: &Val, b: &Val, f: &mut dyn FnMut(&mut Gen, Val, Val) -> R<Val>) -> R<Val> {
        if a.ty.is_vector_like() {
            return f(self, a.clone(), b.clone());
        }
        let pa = self.parts(a)?;
        let pb = self.parts(b)?;
        let mut out = Vec::new();
        for (x, y) in pa.into_iter().zip(pb) {
            out.push(self.map2(&x, &y, f)?);
        }
        let ty = match (&a.ty, out.first().and_then(|o| o.ty.base())) {
            (t, Some(base)) => t.with_base(base),
            (t, None) => t.clone(),
        };
        Ok(Val { ty, at: At::Parts(out) })
    }

    /// `-v`.
    pub fn negate(&mut self, v: &Val) -> R<Val> {
        let v = if v.ty.base() == Some(B::Bool) { self.convert(v, B::Int)? } else { v.clone() };
        self.map(&v, &mut |g, p| {
            let b = p.ty.base().unwrap_or(B::Float);
            if let Some(bits) = p.as_imm() {
                return Ok(Val::imm(p.ty.clone(), bits.map(|x| if b == B::Float { x ^ 0x8000_0000 } else { (x as i32).wrapping_neg() as u32 })));
            }
            let p = g.materialize(&p)?;
            match p.at {
                At::Reg(mut r) => {
                    r.modifier ^= 1;
                    Ok(Val { ty: p.ty, at: At::Reg(r) })
                }
                _ => err("negation"),
            }
        })
    }

    /// `|v|` (floats: the modifier; integers: max(v, -v)).
    pub fn absolute(&mut self, v: &Val) -> R<Val> {
        self.map(v, &mut |g, p| {
            let b = p.ty.base().unwrap_or(B::Float);
            if let Some(bits) = p.as_imm() {
                return Ok(Val::imm(p.ty.clone(), bits.map(|x| if b == B::Float { x & 0x7FFF_FFFF } else { (x as i32).unsigned_abs() })));
            }
            if b == B::Float {
                let p = g.materialize(&p)?;
                return match p.at {
                    At::Reg(mut r) => {
                        r.modifier = 2;
                        Ok(Val { ty: p.ty, at: At::Reg(r) })
                    }
                    _ => err("abs"),
                };
            }
            if b == B::Uint {
                return Ok(p);
            }
            let n = g.negate(&p)?;
            g.op(op::IMAX, p.ty.clone(), &[&p, &n])
        })
    }

    /// `a op b` with HLSL's conversions.
    pub fn binary(&mut self, op: &str, a: &Val, b: &Val) -> R<Val> {
        let (ba, bb) = match (a.ty.base(), b.ty.base()) {
            (Some(x), Some(y)) => (x, y),
            _ => return err(format!("no operator {op} for {} and {}", a.ty.name(), b.ty.name())),
        };
        match op {
            "&&" | "||" => {
                let ty = common_shape(&a.ty, &b.ty, B::Bool)?;
                let x = self.coerce(a, &ty)?;
                let y = self.coerce(b, &ty)?;
                let opcode = if op == "&&" { op::AND } else { op::OR };
                return self.map2(&x, &y, &mut |g, p, q| {
                    if let (Some(m), Some(n)) = (p.as_imm(), q.as_imm()) {
                        return Ok(Val::imm(p.ty.clone(), core::array::from_fn(|i| if opcode == op::AND { m[i] & n[i] } else { m[i] | n[i] })));
                    }
                    g.op(opcode, p.ty.clone(), &[&p, &q])
                });
            }
            "<" | ">" | "<=" | ">=" | "==" | "!=" => {
                let base = if ba == B::Bool && bb == B::Bool { B::Int } else { common_base(ba, bb) };
                let ty = common_shape(&a.ty, &b.ty, base)?;
                let x = self.coerce(a, &ty)?;
                let y = self.coerce(b, &ty)?;
                return self.map2(&x, &y, &mut |g, p, q| g.compare(op, base, &p, &q));
            }
            _ => {}
        }
        let base = match op {
            "<<" | ">>" | "&" | "|" | "^" => {
                if ba == B::Float || bb == B::Float {
                    return err(format!("operator {op} on float"));
                }
                if ba == B::Uint {
                    B::Uint
                } else if matches!(op, "<<" | ">>") {
                    B::Int
                } else {
                    common_base(ba, bb)
                }
            }
            _ => common_base(ba, bb),
        };
        let ty = common_shape(&a.ty, &b.ty, base)?;
        let x = self.coerce(a, &ty)?;
        let y = if matches!(op, "<<" | ">>") { self.coerce(b, &ty.with_base(B::Uint))? } else { self.coerce(b, &ty)? };
        self.map2(&x, &y, &mut |g, p, q| g.arith(op, base, &p, &q))
    }

    fn compare(&mut self, op: &str, base: B, a: &Val, b: &Val) -> R<Val> {
        let ty = a.ty.with_base(B::Bool);
        if let (Some(x), Some(y)) = (a.as_imm(), b.as_imm()) {
            let mut out = [0u32; 4];
            for i in 0..4 {
                out[i] = fold(op, base, x[i], y[i]).unwrap_or(0);
            }
            return Ok(Val::imm(ty, out));
        }
        let (lt, ge, eq, ne) = match base {
            B::Float => (op::LT, op::GE, op::EQ, op::NE),
            B::Uint => (op::ULT, op::UGE, op::IEQ, op::INE),
            _ => (op::ILT, op::IGE, op::IEQ, op::INE),
        };
        match op {
            "<" => self.op(lt, ty, &[a, b]),
            ">" => self.op(lt, ty, &[b, a]),
            "<=" => self.op(ge, ty, &[b, a]),
            ">=" => self.op(ge, ty, &[a, b]),
            "==" => self.op(eq, ty, &[a, b]),
            _ => self.op(ne, ty, &[a, b]),
        }
    }

    /// Arithmetic on two scalars or vectors of one type.
    pub fn arith(&mut self, op: &str, base: B, a: &Val, b: &Val) -> R<Val> {
        let ty = a.ty.clone();
        if let (Some(x), Some(y)) = (a.as_imm(), b.as_imm()) {
            let mut out = [0u32; 4];
            let mut ok = true;
            for i in 0..4 {
                match fold(op, base, x[i], y[i]) {
                    Some(v) => out[i] = v,
                    None => ok = false,
                }
            }
            if ok {
                return Ok(Val::imm(ty, out));
            }
        }
        let float = base == B::Float;
        match op {
            "+" => self.op(if float { op::ADD } else { op::IADD }, ty, &[a, b]),
            "-" => {
                let nb = self.negate(b)?;
                self.op(if float { op::ADD } else { op::IADD }, ty, &[a, &nb])
            }
            "*" => {
                if float {
                    self.op(op::MUL, ty, &[a, b])
                } else {
                    self.op2(op::IMUL, ty, false, &[a, b])
                }
            }
            "/" => match base {
                B::Float => self.op(op::DIV, ty, &[a, b]),
                B::Uint => self.op2(op::UDIV, ty, true, &[a, b]),
                _ => self.signed_div(a, b, true),
            },
            "%" => match base {
                B::Float => {
                    // x - y * trunc(x / y)
                    let q = self.op(op::DIV, ty.clone(), &[a, b])?;
                    let t = self.op(op::ROUND_Z, ty.clone(), &[&q])?;
                    let nt = self.negate(&t)?;
                    self.op(op::MAD, ty, &[&nt, b, a])
                }
                B::Uint => self.op2(op::UDIV, ty, false, &[a, b]),
                _ => self.signed_div(a, b, false),
            },
            "<<" => self.op(op::ISHL, ty, &[a, b]),
            ">>" => self.op(if base == B::Uint { op::USHR } else { op::ISHR }, ty, &[a, b]),
            "&" => self.op(op::AND, ty, &[a, b]),
            "|" => self.op(op::OR, ty, &[a, b]),
            "^" => self.op(op::XOR, ty, &[a, b]),
            _ => err(format!("unknown operator {op}")),
        }
    }

    /// Signed division or remainder through udiv on magnitudes.
    fn signed_div(&mut self, a: &Val, b: &Val, quotient: bool) -> R<Val> {
        let ty = a.ty.clone();
        let ua = self.absolute(a)?;
        let ub = self.absolute(b)?;
        let ua = self.materialize_int(&ua)?;
        let ub = self.materialize_int(&ub)?;
        let r = self.op2(op::UDIV, ty.with_base(B::Uint), quotient, &[&ua, &ub])?;
        let negative = if quotient {
            let x = self.op(op::XOR, ty.with_base(B::Int), &[a, b])?;
            self.op(op::ILT, ty.with_base(B::Bool), &[&x, &Val::int(0)])?
        } else {
            self.op(op::ILT, ty.with_base(B::Bool), &[a, &Val::int(0)])?
        };
        let n = self.op(op::INEG, ty.clone(), &[&r])?;
        self.op(op::MOVC, ty, &[&negative, &n, &r])
    }

    /// An integer value with no modifier (for instructions that take
    /// none, as udiv).
    fn materialize_int(&mut self, v: &Val) -> R<Val> {
        if let At::Reg(r) = &v.at {
            if r.modifier != 0 {
                return self.op(op::IADD, v.ty.clone(), &[&Val::int(0), v]);
            }
        }
        self.materialize(v)
    }

    /// `c ? a : b`, component by component.
    pub fn select(&mut self, c: &Val, a: &Val, b: &Val) -> R<Val> {
        let cond = self.convert(c, B::Bool)?;
        if let Some(bits) = cond.as_imm() {
            if cond.ty.comps() == 1 {
                let pick = if bits[0] != 0 { a } else { b };
                if a.ty.is_vector_like() && b.ty.is_vector_like() {
                    let base = common_base(a.ty.base().unwrap_or(B::Float), b.ty.base().unwrap_or(B::Float));
                    let ty = common_shape(&a.ty, &b.ty, base)?;
                    return self.coerce(pick, &ty);
                }
                return Ok(pick.clone());
            }
        }
        if !(a.ty.is_vector_like() && b.ty.is_vector_like()) {
            if a.ty != b.ty {
                let b = self.coerce(b, &a.ty)?;
                return self.select(c, a, &b);
            }
            let cs = cond.clone();
            return self.map2(a, b, &mut |g, p, q| {
                let c = g.widen(&cs, p.ty.comps())?;
                let p = g.materialize_value(&p)?;
                let q = g.materialize_value(&q)?;
                g.op(op::MOVC, p.ty.clone(), &[&c, &p, &q])
            });
        }
        let base = common_base(a.ty.base().unwrap_or(B::Float), b.ty.base().unwrap_or(B::Float));
        let mut ty = common_shape(&a.ty, &b.ty, base)?;
        if cond.ty.comps() > 1 && ty.comps() == 1 {
            ty = Ty::Vector(base, cond.ty.comps());
        }
        let x = self.coerce(a, &ty)?;
        let y = self.coerce(b, &ty)?;
        let c = if cond.ty.comps() == 1 { self.widen(&cond, ty.comps())? } else { cond };
        // movc moves bits: values with a modifier are made first.
        let x = self.materialize_value(&x)?;
        let y = self.materialize_value(&y)?;
        self.op(op::MOVC, ty, &[&c, &x, &y])
    }

    /// A constructor: `float4(a.xy, b, c)`.
    pub fn construct(&mut self, ty: &Ty, args: &[Expr]) -> R<Val> {
        let mut comps = Vec::new();
        for a in args {
            let v = self.expr(a)?;
            comps.extend(self.scalars(&v)?);
        }
        if comps.len() == 1 && ty.scalar_count() > 1 {
            let c = comps[0].clone();
            comps = vec![c; ty.scalar_count() as usize];
        }
        self.from_scalars(ty, &comps)
    }

    fn call(&mut self, name: &str, args: &[Expr]) -> R<Val> {
        if let Some(v) = self.call_user(name, args)? {
            return Ok(v);
        }
        if let Some(ty) = numeric(name) {
            return self.construct(&ty, args);
        }
        if let Some(v) = self.intrinsic(name, args)? {
            return Ok(v);
        }
        err(format!("error X3004: undeclared identifier '{name}'"))
    }
}
