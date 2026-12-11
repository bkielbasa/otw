//! HLSL's intrinsic functions and the methods of textures, each as the
//! instructions fxc gives them (or close sequences: the polynomial
//! arc tangent and arc cosine, pow through log and exp).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::expr::{common_base, common_shape};
use super::gen::{err, At, Gen, Val, R, TRUE};
use super::parse::Expr;
use super::types::{TexInfo, Ty, B, BOOL, FLOAT};
use crate::win32::d3d11::dxbc::{file, op, Operand};

const PI: f32 = core::f32::consts::PI;
const HALF_PI: f32 = core::f32::consts::FRAC_PI_2;

impl Gen {
    /// A value as floats (its shape kept).
    fn floats(&mut self, v: &Val) -> R<Val> {
        self.convert(v, B::Float)
    }

    /// Arguments brought to one float shape (the widest: a scalar spread,
    /// vectors cut to the shortest).
    fn float_args(&mut self, args: &[Val]) -> R<(Ty, Vec<Val>)> {
        let mut ty = args[0].ty.with_base(B::Float);
        for a in &args[1..] {
            ty = common_shape(&ty, &a.ty, B::Float)?;
        }
        let mut out = Vec::new();
        for a in args {
            out.push(self.coerce(a, &ty)?);
        }
        Ok((ty, out))
    }

    fn f1(&mut self, opcode: u16, v: &Val) -> R<Val> {
        let v = self.floats(v)?;
        self.map(&v, &mut |g, p| g.op(opcode, p.ty.clone(), &[&p]))
    }

    fn fmul(&mut self, a: &Val, b: &Val) -> R<Val> {
        self.binary("*", a, b)
    }

    fn fadd(&mut self, a: &Val, b: &Val) -> R<Val> {
        self.binary("+", a, b)
    }

    fn fsub(&mut self, a: &Val, b: &Val) -> R<Val> {
        self.binary("-", a, b)
    }

    /// a * b + c (float scalars or vectors of one shape, or scalars spread).
    fn fmad(&mut self, a: &Val, b: &Val, c: &Val) -> R<Val> {
        let (ty, v) = self.float_args(&[a.clone(), b.clone(), c.clone()])?;
        if v.iter().all(|x| x.as_imm().is_some()) {
            let p = self.fmul(&v[0], &v[1])?;
            return self.fadd(&p, &v[2]);
        }
        self.map2(&v[0], &v[1], &mut |_, p, _| Ok(p)).ok();
        if !ty.is_vector_like() {
            let p = self.fmul(&v[0], &v[1])?;
            return self.fadd(&p, &v[2]);
        }
        self.op(op::MAD, ty, &[&v[0], &v[1], &v[2]])
    }

    fn fmin(&mut self, a: &Val, b: &Val) -> R<Val> {
        let (ty, v) = self.float_args(&[a.clone(), b.clone()])?;
        self.map2(&v[0], &v[1], &mut |g, p, q| g.op(op::MIN, p.ty.clone(), &[&p, &q])).map(|r| r.retyped(ty.clone()))
    }

    fn fmax(&mut self, a: &Val, b: &Val) -> R<Val> {
        let (ty, v) = self.float_args(&[a.clone(), b.clone()])?;
        self.map2(&v[0], &v[1], &mut |g, p, q| g.op(op::MAX, p.ty.clone(), &[&p, &q])).map(|r| r.retyped(ty.clone()))
    }

    /// A float dot product of two vectors of `n` components.
    fn dot(&mut self, a: &Val, b: &Val) -> R<Val> {
        let base = common_base(a.ty.base().unwrap_or(B::Float), b.ty.base().unwrap_or(B::Float));
        let n = a.ty.comps().min(b.ty.comps()).max(1);
        let x = self.coerce(a, &Ty::vec(base, n))?;
        let y = self.coerce(b, &Ty::vec(base, n))?;
        if base != B::Float {
            let mut sum = Val::imm(Ty::Scalar(base), [0; 4]);
            for c in 0..n {
                let p = self.component(&x, c)?;
                let q = self.component(&y, c)?;
                let m = self.binary("*", &p, &q)?;
                sum = self.binary("+", &sum, &m)?;
            }
            return Ok(sum);
        }
        let opcode = match n {
            1 => return self.fmul(&x, &y),
            2 => op::DP2,
            3 => op::DP3,
            _ => op::DP4,
        };
        let t = self.tmp(&FLOAT);
        let d = self.dst(&t)?;
        let sx = self.src(&x)?;
        let sy = self.src(&y)?;
        self.emit(opcode, &[d, sx, sy]);
        Ok(t)
    }

    /// Write `v` (a scalar) into component `c` of `t` through an
    /// instruction (`dp*` results).
    fn dot_into(&mut self, t: &Val, c: u8, a: &Val, b: &Val) -> R<()> {
        let d = self.dot(a, b)?;
        let to = self.component(t, c)?;
        self.store(&to, &d)
    }

    fn mul(&mut self, a: &Val, b: &Val) -> R<Val> {
        match (&a.ty, &b.ty) {
            (Ty::Scalar(_), _) | (_, Ty::Scalar(_)) => self.binary("*", a, b),
            (Ty::Vector(..), Ty::Vector(..)) => self.dot(a, b),
            (Ty::Vector(_, n), Ty::Matrix(mb, r, c)) => {
                // Row vector times matrix: a sum of rows, or a dot with
                // each column.
                let base = common_base(a.ty.base().unwrap_or(B::Float), *mb);
                let k = (*n).min(*r);
                let v = self.coerce(a, &Ty::vec(base, k))?;
                let out_ty = Ty::vec(base, *c);
                if let (At::Columns(cols), B::Float) = (&b.at, base) {
                    let t = self.tmp(&out_ty);
                    for (j, col) in cols.clone().iter().enumerate() {
                        let col = self.coerce(col, &Ty::vec(B::Float, k))?;
                        self.dot_into(&t, j as u8, &v, &col)?;
                    }
                    return Ok(t);
                }
                let rows = self.parts(b)?;
                let mut sum: Option<Val> = None;
                for i in 0..k {
                    let s = self.component(&v, i)?;
                    let row = self.coerce(&rows[i as usize], &out_ty)?;
                    sum = Some(match sum {
                        None => self.binary("*", &s, &row)?,
                        Some(acc) if base == B::Float => self.fmad(&s, &row, &acc)?,
                        Some(acc) => {
                            let m = self.binary("*", &s, &row)?;
                            self.binary("+", &acc, &m)?
                        }
                    });
                }
                sum.ok_or_else(|| "mul of an empty matrix".into())
            }
            (Ty::Matrix(mb, r, c), Ty::Vector(_, n)) => {
                let base = common_base(*mb, b.ty.base().unwrap_or(B::Float));
                let k = (*n).min(*c);
                let v = self.coerce(b, &Ty::vec(base, k))?;
                let out_ty = Ty::vec(base, *r);
                if let (At::Columns(cols), B::Float) = (&a.at, base) {
                    // A sum of columns.
                    let cols = cols.clone();
                    let mut sum: Option<Val> = None;
                    for j in 0..k {
                        let s = self.component(&v, j)?;
                        let col = self.coerce(&cols[j as usize], &out_ty)?;
                        sum = Some(match sum {
                            None => self.fmul(&col, &s)?,
                            Some(acc) => self.fmad(&col, &s, &acc)?,
                        });
                    }
                    return sum.ok_or_else(|| "mul of an empty matrix".into());
                }
                let rows = self.parts(a)?;
                if base == B::Float {
                    let t = self.tmp(&out_ty);
                    for i in 0..*r {
                        let row = self.coerce(&rows[i as usize], &Ty::vec(B::Float, k))?;
                        self.dot_into(&t, i, &row, &v)?;
                    }
                    return Ok(t);
                }
                let mut comps = Vec::new();
                for i in 0..*r {
                    comps.push(self.dot(&rows[i as usize], &v)?);
                }
                self.from_scalars(&out_ty, &comps)
            }
            (Ty::Matrix(ab, r, k), Ty::Matrix(bb, k2, c)) => {
                let base = common_base(*ab, *bb);
                let k = (*k).min(*k2);
                let rows_a = self.parts(a)?;
                let mut rows = Vec::new();
                for i in 0..*r {
                    let row = self.coerce(&rows_a[i as usize], &Ty::vec(base, k))?;
                    let row = self.materialize(&row)?;
                    let m = Ty::Matrix(base, k, *c);
                    let bm = self.coerce(b, &m)?;
                    rows.push(self.mul(&row, &bm)?);
                }
                Ok(Val { ty: Ty::Matrix(base, *r, *c), at: At::Parts(rows) })
            }
            _ => err(format!("mul of {} and {}", a.ty.name(), b.ty.name())),
        }
    }

    fn transpose(&mut self, m: &Val) -> R<Val> {
        let Ty::Matrix(b, r, c) = m.ty else { return err("transpose of a non-matrix") };
        if let At::Columns(cols) = &m.at {
            return Ok(Val { ty: Ty::Matrix(b, c, r), at: At::Parts(cols.clone()) });
        }
        let rows = self.parts(m)?;
        let mut out = Vec::new();
        for j in 0..c {
            let mut comps = Vec::new();
            for row in &rows {
                comps.push(self.component(row, j)?);
            }
            out.push(if r == 1 { comps.remove(0) } else { Val { ty: Ty::Vector(b, r), at: At::Gather(comps) } });
        }
        Ok(Val { ty: Ty::Matrix(b, c, r), at: At::Parts(out) })
    }

    fn determinant(&mut self, m: &Val) -> R<Val> {
        let Ty::Matrix(_, n, c) = m.ty else { return err("determinant of a non-matrix") };
        if n != c {
            return err("determinant of a non-square matrix");
        }
        let m = self.floats(m)?;
        let rows = self.parts(&m)?;
        let mut e = Vec::new();
        for row in &rows {
            let mut r = Vec::new();
            for k in 0..n {
                r.push(self.component(row, k)?);
            }
            e.push(r);
        }
        self.det(&e)
    }

    fn det(&mut self, e: &[Vec<Val>]) -> R<Val> {
        let n = e.len();
        if n == 1 {
            return Ok(e[0][0].clone());
        }
        if n == 2 {
            let a = self.fmul(&e[0][0], &e[1][1])?;
            let b = self.fmul(&e[0][1], &e[1][0])?;
            return self.fsub(&a, &b);
        }
        let mut sum: Option<Val> = None;
        for j in 0..n {
            let minor: Vec<Vec<Val>> = e[1..].iter().map(|row| row.iter().enumerate().filter(|(k, _)| *k != j).map(|(_, v)| v.clone()).collect()).collect();
            let d = self.det(&minor)?;
            let term = self.fmul(&e[0][j], &d)?;
            sum = Some(match sum {
                None => term,
                Some(acc) if j % 2 == 1 => self.fsub(&acc, &term)?,
                Some(acc) => self.fadd(&acc, &term)?,
            });
        }
        Ok(sum.unwrap_or_else(|| Val::float(0.0)))
    }

    /// Bools (0 or ~0) of `x` that are not 0.
    fn nonzero(&mut self, v: &Val) -> R<Val> {
        self.convert(v, B::Bool)
    }

    /// The bool components of a vector, and-ed or or-ed together.
    fn fold_bools(&mut self, v: &Val, all: bool) -> R<Val> {
        let comps = self.scalars(v)?;
        let mut acc = comps[0].clone();
        for c in &comps[1..] {
            acc = self.binary(if all { "&&" } else { "||" }, &acc, c)?;
        }
        Ok(acc.retyped(BOOL))
    }

    fn atan_poly(&mut self, a: &Val) -> R<Val> {
        // Minimax polynomial on [0, 1] (as fxc's).
        let s = self.fmul(a, a)?;
        let mut p = self.fmad(&s, &Val::float(0.020_835_1), &Val::float(-0.085_133))?;
        p = self.fmad(&s, &p, &Val::float(0.180_141))?;
        p = self.fmad(&s, &p, &Val::float(-0.330_299_5))?;
        p = self.fmad(&s, &p, &Val::float(0.999_866))?;
        self.fmul(&p, a)
    }

    fn atan(&mut self, x: &Val) -> R<Val> {
        let ax = self.absolute(x)?;
        let one = Val::float(1.0);
        let lo = self.fmin(&ax, &one)?;
        let hi = self.fmax(&ax, &one)?;
        let a = self.binary("/", &lo, &hi)?;
        let r = self.atan_poly(&a)?;
        let big = self.binary(">", &ax, &one)?;
        let flipped = self.fsub(&Val::float(HALF_PI), &r)?;
        let r = self.select(&big, &flipped, &r)?;
        let neg = self.binary("<", x, &Val::float(0.0))?;
        let nr = self.negate(&r)?;
        self.select(&neg, &nr, &r)
    }

    fn atan2(&mut self, y: &Val, x: &Val) -> R<Val> {
        let (_, v) = self.float_args(&[y.clone(), x.clone()])?;
        let (y, x) = (&v[0], &v[1]);
        let ax = self.absolute(x)?;
        let ay = self.absolute(y)?;
        let lo = self.fmin(&ax, &ay)?;
        let hi = self.fmax(&ax, &ay)?;
        let a = self.binary("/", &lo, &hi)?;
        let r = self.atan_poly(&a)?;
        let steep = self.binary(">", &ay, &ax)?;
        let flipped = self.fsub(&Val::float(HALF_PI), &r)?;
        let r = self.select(&steep, &flipped, &r)?;
        let left = self.binary("<", x, &Val::float(0.0))?;
        let mirrored = self.fsub(&Val::float(PI), &r)?;
        let r = self.select(&left, &mirrored, &r)?;
        let down = self.binary("<", y, &Val::float(0.0))?;
        let nr = self.negate(&r)?;
        self.select(&down, &nr, &r)
    }

    fn acos(&mut self, x: &Val) -> R<Val> {
        let ax = self.absolute(x)?;
        let mut p = self.fmad(&ax, &Val::float(-0.018_729_3), &Val::float(0.074_261))?;
        p = self.fmad(&p, &ax, &Val::float(-0.212_114_4))?;
        p = self.fmad(&p, &ax, &Val::float(1.570_728_8))?;
        let one_minus = self.fsub(&Val::float(1.0), &ax)?;
        let root = self.f1(op::SQRT, &one_minus)?;
        let r = self.fmul(&p, &root)?;
        let neg = self.binary("<", x, &Val::float(0.0))?;
        let mirrored = self.fsub(&Val::float(PI), &r)?;
        self.select(&neg, &mirrored, &r)
    }

    fn exp_e(&mut self, x: &Val) -> R<Val> {
        let s = self.fmul(x, &Val::float(core::f32::consts::LOG2_E))?;
        self.f1(op::EXP, &s)
    }

    pub fn intrinsic(&mut self, name: &str, args: &[Expr]) -> R<Option<Val>> {
        if let Some(v) = self.compute_intrinsic(name, args)? {
            return Ok(Some(v));
        }
        // Out parameters: modf, sincos, frexp.
        let mut v = Vec::new();
        for a in args {
            v.push(self.expr(a)?);
        }
        let n = v.len();
        let want = |k: usize| if n == k { Ok(()) } else { err(format!("'{name}': {k} arguments expected")) };
        let r = match name {
            "abs" => {
                want(1)?;
                let a = self.absolute(&v[0])?;
                self.map(&a, &mut |g, p| g.materialize_value(&p))?
            }
            "saturate" => {
                want(1)?;
                let x = self.floats(&v[0])?;
                self.map(&x, &mut |g, p| g.op_sat(op::MOV, true, p.ty.clone(), &[&p]))?
            }
            "sqrt" => self.f1(op::SQRT, &v[0])?,
            "rsqrt" => self.f1(op::RSQ, &v[0])?,
            "exp2" => self.f1(op::EXP, &v[0])?,
            "log2" => self.f1(op::LOG, &v[0])?,
            "frac" => self.f1(op::FRC, &v[0])?,
            "floor" => self.f1(op::ROUND_NI, &v[0])?,
            "ceil" => self.f1(op::ROUND_PI, &v[0])?,
            "round" => self.f1(op::ROUND_NE, &v[0])?,
            "trunc" => self.f1(op::ROUND_Z, &v[0])?,
            "ddx" | "ddx_coarse" | "ddx_fine" => self.f1(op::DERIV_RTX, &v[0])?,
            "ddy" | "ddy_coarse" | "ddy_fine" => self.f1(op::DERIV_RTY, &v[0])?,
            "fwidth" => {
                let x = self.f1(op::DERIV_RTX, &v[0])?;
                let y = self.f1(op::DERIV_RTY, &v[0])?;
                let ax = self.absolute(&x)?;
                let ay = self.absolute(&y)?;
                self.fadd(&ax, &ay)?
            }
            "rcp" => {
                let x = self.floats(&v[0])?;
                let one = self.coerce(&Val::float(1.0), &x.ty)?;
                self.binary("/", &one, &x)?
            }
            "exp" => self.exp_e(&v[0])?,
            "log" => {
                let l = self.f1(op::LOG, &v[0])?;
                self.fmul(&l, &Val::float(core::f32::consts::LN_2))?
            }
            "log10" => {
                let l = self.f1(op::LOG, &v[0])?;
                self.fmul(&l, &Val::float(core::f32::consts::LOG10_2))?
            }
            "pow" => {
                want(2)?;
                let (_, a) = self.float_args(&v)?;
                let l = self.f1(op::LOG, &a[0])?;
                let m = self.fmul(&l, &a[1])?;
                self.f1(op::EXP, &m)?
            }
            "sin" | "cos" => {
                let x = self.floats(&v[0])?;
                let sine = name == "sin";
                self.map(&x, &mut |g, p| {
                    let t = g.tmp(&p.ty);
                    let d = g.dst(&t)?;
                    let s = g.src(&p)?;
                    let null = Operand { file: file::NULL, mask: 0, ..d };
                    let null = Operand { dims: 0, index: [0; 3], ..null };
                    if sine {
                        g.emit(op::SINCOS, &[d, null, s]);
                    } else {
                        g.emit(op::SINCOS, &[null, d, s]);
                    }
                    Ok(t)
                })?
            }
            "tan" => {
                let s = self.intrinsic_vals("sin", &v)?;
                let c = self.intrinsic_vals("cos", &v)?;
                self.binary("/", &s, &c)?
            }
            "sincos" => {
                want(3)?;
                let s = self.intrinsic_vals("sin", &v[..1])?;
                let c = self.intrinsic_vals("cos", &v[..1])?;
                let s = self.coerce(&s, &v[1].ty)?;
                self.store(&v[1], &s)?;
                let c = self.coerce(&c, &v[2].ty)?;
                self.store(&v[2], &c)?;
                Val::void()
            }
            "asin" => {
                let x = self.floats(&v[0])?;
                let a = self.acos(&x)?;
                self.fsub(&Val::float(HALF_PI), &a)?
            }
            "acos" => {
                let x = self.floats(&v[0])?;
                self.acos(&x)?
            }
            "atan" => {
                let x = self.floats(&v[0])?;
                self.atan(&x)?
            }
            "atan2" => {
                want(2)?;
                self.atan2(&v[0], &v[1])?
            }
            "sinh" | "cosh" | "tanh" => {
                let x = self.floats(&v[0])?;
                let e = self.exp_e(&x)?;
                let nx = self.negate(&x)?;
                let ne = self.exp_e(&nx)?;
                let minus = self.fsub(&e, &ne)?;
                let plus = self.fadd(&e, &ne)?;
                match name {
                    "sinh" => self.fmul(&minus, &Val::float(0.5))?,
                    "cosh" => self.fmul(&plus, &Val::float(0.5))?,
                    _ => self.binary("/", &minus, &plus)?,
                }
            }
            "radians" => {
                let x = self.floats(&v[0])?;
                self.fmul(&x, &Val::float(PI / 180.0))?
            }
            "degrees" => {
                let x = self.floats(&v[0])?;
                self.fmul(&x, &Val::float(180.0 / PI))?
            }
            "min" | "max" => {
                want(2)?;
                let base = common_base(v[0].ty.base().unwrap_or(B::Float), v[1].ty.base().unwrap_or(B::Float));
                let ty = common_shape(&v[0].ty, &v[1].ty, base)?;
                let a = self.coerce(&v[0], &ty)?;
                let b = self.coerce(&v[1], &ty)?;
                let opcode = match (name, base) {
                    ("min", B::Float) => op::MIN,
                    ("max", B::Float) => op::MAX,
                    ("min", B::Uint) => op::UMIN,
                    ("max", B::Uint) => op::UMAX,
                    ("min", _) => op::IMIN,
                    _ => op::IMAX,
                };
                self.map2(&a, &b, &mut |g, p, q| {
                    let p = g.materialize_value(&p)?;
                    let q = g.materialize_value(&q)?;
                    g.op(opcode, p.ty.clone(), &[&p, &q])
                })?
            }
            "clamp" => {
                want(3)?;
                let base = common_base(
                    common_base(v[0].ty.base().unwrap_or(B::Float), v[1].ty.base().unwrap_or(B::Float)),
                    v[2].ty.base().unwrap_or(B::Float),
                );
                let ty = common_shape(&common_shape(&v[0].ty, &v[1].ty, base)?, &v[2].ty, base)?;
                let x = self.coerce(&v[0], &ty)?;
                let lo = self.coerce(&v[1], &ty)?;
                let hi = self.coerce(&v[2], &ty)?;
                let (mx, mn) = match base {
                    B::Float => (op::MAX, op::MIN),
                    B::Uint => (op::UMAX, op::UMIN),
                    _ => (op::IMAX, op::IMIN),
                };
                let up = self.map2(&x, &lo, &mut |g, p, q| g.op(mx, p.ty.clone(), &[&p, &q]))?;
                self.map2(&up, &hi, &mut |g, p, q| g.op(mn, p.ty.clone(), &[&p, &q]))?
            }
            "lerp" => {
                want(3)?;
                let (_, a) = self.float_args(&v)?;
                let d = self.fsub(&a[1], &a[0])?;
                self.fmad(&a[2], &d, &a[0])?
            }
            "mad" => {
                want(3)?;
                let base = v[0].ty.base().unwrap_or(B::Float);
                if base == B::Float {
                    self.fmad(&v[0], &v[1], &v[2])?
                } else {
                    let m = self.binary("*", &v[0], &v[1])?;
                    self.binary("+", &m, &v[2])?
                }
            }
            "step" => {
                want(2)?;
                let (_, a) = self.float_args(&v)?;
                let ge = self.binary(">=", &a[1], &a[0])?;
                self.convert(&ge, B::Float)?
            }
            "smoothstep" => {
                want(3)?;
                let (_, a) = self.float_args(&v)?;
                let num = self.fsub(&a[2], &a[0])?;
                let den = self.fsub(&a[1], &a[0])?;
                let t = self.binary("/", &num, &den)?;
                let t = self.map(&t, &mut |g, p| g.op_sat(op::MOV, true, p.ty.clone(), &[&p]))?;
                let k = self.fmad(&t, &Val::float(-2.0), &Val::float(3.0))?;
                let t2 = self.fmul(&t, &t)?;
                self.fmul(&t2, &k)?
            }
            "dot" => {
                want(2)?;
                self.dot(&v[0], &v[1])?
            }
            "cross" => {
                want(2)?;
                let (_, a) = self.float_args(&v)?;
                let a0 = self.swizzle(&a[0], &[1, 2, 0])?;
                let b0 = self.swizzle(&a[1], &[2, 0, 1])?;
                let a1 = self.swizzle(&a[0], &[2, 0, 1])?;
                let b1 = self.swizzle(&a[1], &[1, 2, 0])?;
                let m = self.fmul(&a1, &b1)?;
                let nm = self.negate(&m)?;
                self.fmad(&a0, &b0, &nm)?
            }
            "length" => {
                let x = self.floats(&v[0])?;
                if x.ty.comps() == 1 {
                    self.absolute(&x)?
                } else {
                    let d = self.dot(&x, &x)?;
                    self.f1(op::SQRT, &d)?
                }
            }
            "distance" => {
                want(2)?;
                let (_, a) = self.float_args(&v)?;
                let d = self.fsub(&a[0], &a[1])?;
                let dd = self.dot(&d, &d)?;
                self.f1(op::SQRT, &dd)?
            }
            "normalize" => {
                let x = self.floats(&v[0])?;
                let d = self.dot(&x, &x)?;
                let r = self.f1(op::RSQ, &d)?;
                self.fmul(&x, &r)?
            }
            "reflect" => {
                want(2)?;
                let (_, a) = self.float_args(&v)?;
                let d = self.dot(&a[1], &a[0])?;
                let d2 = self.fmul(&d, &Val::float(-2.0))?;
                self.fmad(&d2, &a[1], &a[0])?
            }
            "refract" => {
                want(3)?;
                let i = self.floats(&v[0])?;
                let nrm = self.coerce(&v[1], &i.ty)?;
                let eta = self.coerce(&v[2], &FLOAT)?;
                let d = self.dot(&nrm, &i)?;
                let dd = self.fmul(&d, &d)?;
                let one_minus = self.fsub(&Val::float(1.0), &dd)?;
                let e2 = self.fmul(&eta, &eta)?;
                let t = self.fmul(&e2, &one_minus)?;
                let k = self.fsub(&Val::float(1.0), &t)?;
                let root = self.f1(op::SQRT, &k)?;
                let ed = self.fmul(&eta, &d)?;
                let s = self.fadd(&ed, &root)?;
                let a = self.fmul(&eta, &i)?;
                let b = self.fmul(&s, &nrm)?;
                let r = self.fsub(&a, &b)?;
                let negative = self.binary("<", &k, &Val::float(0.0))?;
                let zero = self.coerce(&Val::float(0.0), &r.ty)?;
                self.select(&negative, &zero, &r)?
            }
            "faceforward" => {
                want(3)?;
                let (_, a) = self.float_args(&v)?;
                let d = self.dot(&a[2], &a[1])?;
                let neg = self.binary("<", &d, &Val::float(0.0))?;
                let nn = self.negate(&a[0])?;
                self.select(&neg, &a[0], &nn)?
            }
            "mul" => {
                want(2)?;
                self.mul(&v[0], &v[1])?
            }
            "transpose" => self.transpose(&v[0])?,
            "determinant" => self.determinant(&v[0])?,
            "all" | "any" => {
                let b = self.nonzero(&v[0])?;
                self.fold_bools(&b, name == "all")?
            }
            "isnan" => {
                let x = self.floats(&v[0])?;
                self.map(&x, &mut |g, p| g.op(op::NE, p.ty.with_base(B::Bool), &[&p, &p]))?
            }
            "isinf" => {
                let x = self.floats(&v[0])?;
                let a = self.absolute(&x)?;
                self.map(&a, &mut |g, p| g.op(op::EQ, p.ty.with_base(B::Bool), &[&p, &Val::float(f32::INFINITY)]))?
            }
            "isfinite" => {
                let x = self.floats(&v[0])?;
                let a = self.absolute(&x)?;
                self.map(&a, &mut |g, p| g.op(op::LT, p.ty.with_base(B::Bool), &[&p, &Val::float(f32::INFINITY)]))?
            }
            "sign" => {
                let x = v[0].clone();
                let b = x.ty.base().unwrap_or(B::Float);
                let zero = self.coerce(&Val::int(0), &x.ty.with_base(b))?;
                let pos = self.binary("<", &zero, &x)?;
                let neg = self.binary("<", &x, &zero)?;
                // (x > 0) - (x < 0), with true as -1: neg - pos.
                let pos = pos.retyped(pos.ty.with_base(B::Int));
                let neg = neg.retyped(neg.ty.with_base(B::Int));
                self.binary("-", &neg, &pos)?
            }
            "asfloat" | "asint" | "asuint" => {
                let b = match name {
                    "asfloat" => B::Float,
                    "asint" => B::Int,
                    _ => B::Uint,
                };
                let x = if v[0].ty.base() == Some(B::Bool) { self.convert(&v[0], B::Uint)? } else { v[0].clone() };
                let m = self.map(&x, &mut |g, p| g.materialize_value(&p))?;
                m.retyped(x.ty.with_base(b))
            }
            "fmod" => {
                want(2)?;
                let (_, a) = self.float_args(&v)?;
                self.binary("%", &a[0], &a[1])?
            }
            "ldexp" => {
                want(2)?;
                let (_, a) = self.float_args(&v)?;
                let e = self.f1(op::EXP, &a[1])?;
                self.fmul(&a[0], &e)?
            }
            "modf" => {
                want(2)?;
                let x = self.floats(&v[0])?;
                let ip = self.f1(op::ROUND_Z, &x)?;
                let ipc = self.coerce(&ip, &v[1].ty)?;
                self.store(&v[1], &ipc)?;
                self.fsub(&x, &ip)?
            }
            "clip" => {
                let x = self.floats(&v[0])?;
                let zero = self.coerce(&Val::float(0.0), &x.ty)?;
                let lt = self.binary("<", &x, &zero)?;
                let any = self.fold_bools(&lt, false)?;
                let s = self.src(&any)?;
                self.emit_full(op::DISCARD, false, true, &[s]);
                Val::void()
            }
            "countbits" | "reversebits" | "firstbitlow" | "firstbithigh" => {
                let x = self.convert(&v[0], B::Uint)?;
                let signed = v[0].ty.base() == Some(B::Int);
                self.map(&x, &mut |g, p| match name {
                    "countbits" => g.op(op::COUNTBITS, p.ty.clone(), &[&p]),
                    "reversebits" => g.op(op::BFREV, p.ty.clone(), &[&p]),
                    "firstbitlow" => g.op(op::FIRSTBIT_LO, p.ty.clone(), &[&p]),
                    _ => {
                        // firstbit_hi counts from the top: 31 - it (-1 kept).
                        let h = g.op(if signed { op::FIRSTBIT_SHI } else { op::FIRSTBIT_HI }, p.ty.clone(), &[&p])?;
                        let none = g.op(op::IEQ, p.ty.with_base(B::Bool), &[&h, &Val::uint(TRUE)])?;
                        let nh = g.negate(&h)?;
                        let from_bottom = g.op(op::IADD, p.ty.clone(), &[&Val::uint(31), &nh])?;
                        g.op(op::MOVC, p.ty.clone(), &[&none, &h, &from_bottom])
                    }
                })?
            }
            "f32tof16" => {
                let x = self.floats(&v[0])?;
                let r = self.map(&x, &mut |g, p| g.op(op::F32TOF16, p.ty.with_base(B::Uint), &[&p]))?;
                r.retyped(x.ty.with_base(B::Uint))
            }
            "f16tof32" => {
                let x = self.convert(&v[0], B::Uint)?;
                let r = self.map(&x, &mut |g, p| g.op(op::F16TOF32, p.ty.with_base(B::Float), &[&p]))?;
                r.retyped(x.ty.with_base(B::Float))
            }
            _ => return Ok(None),
        };
        Ok(Some(r))
    }

    fn intrinsic_vals(&mut self, name: &str, v: &[Val]) -> R<Val> {
        let x = self.floats(&v[0])?;
        let sine = name == "sin";
        self.map(&x, &mut |g, p| {
            let t = g.tmp(&p.ty);
            let d = g.dst(&t)?;
            let s = g.src(&p)?;
            let null = Operand { file: file::NULL, mask: 0, dims: 0, index: [0; 3], ..d };
            if sine {
                g.emit(op::SINCOS, &[d, null, s]);
            } else {
                g.emit(op::SINCOS, &[null, d, s]);
            }
            Ok(t)
        })
    }

    /// A value in a register of its own when it has a modifier (for
    /// results that must not carry one).
    pub fn materialize_value(&mut self, v: &Val) -> R<Val> {
        if let At::Reg(r) = &v.at {
            if r.modifier != 0 {
                let t = self.tmp(&v.ty);
                self.store(&t, v)?;
                return Ok(t);
            }
        }
        self.materialize(v)
    }

    // ── Objects ───────────────────────────────────────────────────────

    pub fn method(&mut self, object: &Val, name: &str, args: &[Expr]) -> R<Val> {
        match (&object.ty, &object.at) {
            (Ty::Buf(uav, kind), At::Object(slot)) => {
                let (uav, kind, slot) = (*uav, (**kind).clone(), *slot);
                return self.buffer_method(uav, &kind, slot, name, args);
            }
            (Ty::Stream(..), At::Object(index)) => {
                let index = *index;
                return self.stream_method(index, name, args);
            }
            _ => {}
        }
        let Ty::Texture(info) = object.ty else {
            return err(format!("'{name}' on a {}", object.ty.name()));
        };
        match &object.at {
            At::Object(slot) => {
                let slot = *slot;
                self.texture_method(info, slot, None, name, args)
            }
            At::ObjectSelect(index, first, count) => {
                // An index known only when the program runs: each texture
                // in turn.
                let (index, first, count) = ((**index).clone(), *first, *count);
                let mut result: Option<Val> = None;
                for k in 0..count {
                    let hit = self.op(op::IEQ, BOOL, &[&index, &Val::uint(k)])?;
                    let s = self.src(&hit)?;
                    self.emit_full(op::IF, false, true, &[s]);
                    let v = self.texture_method(info, first + k, Some((&index, k)), name, args)?;
                    if v.ty != Ty::Void {
                        let r = match &result {
                            Some(r) => r.clone(),
                            None => {
                                let r = self.tmp(&v.ty);
                                result = Some(r.clone());
                                r
                            }
                        };
                        self.store(&r, &v)?;
                    }
                    self.emit(op::ENDIF, &[]);
                }
                Ok(result.unwrap_or_else(Val::void))
            }
            _ => err("a texture that is not one"),
        }
    }

    /// The sampler slot of an argument; a sampler array indexed like the
    /// texture (`samplers[i]` with `textures[i]`) follows its choice.
    fn sampler_slot(&mut self, e: &Expr, chosen: Option<(&Val, u32)>) -> R<u32> {
        let v = self.expr(e)?;
        match (&v.at, chosen) {
            (At::Object(s), _) => Ok(*s),
            (At::ObjectSelect(index, first, _), Some((i, k))) if **index == *i => Ok(first + k),
            _ => err("a sampler indexed differently from its texture"),
        }
    }

    fn texture_method(&mut self, info: TexInfo, slot: u32, chosen: Option<(&Val, u32)>, name: &str, args: &[Expr]) -> R<Val> {
        let ret_ty = Ty::vec(info.ret, info.comps);
        let full = Ty::Vector(info.ret, 4);
        let resource = Operand {
            file: file::RESOURCE,
            mask: 0xF,
            swizzle: [0, 1, 2, 3],
            modifier: 0,
            dims: 1,
            index: [slot, 0, 0],
            relative: [None; 3],
            value: [0; 4],
        };
        let sampler_operand = |s: u32| Operand { file: file::SAMPLER, mask: 0, index: [s, 0, 0], ..resource };
        let coord_ty = Ty::vec(B::Float, info.coord_comps());
        // A constant texel offset as the last argument.
        let offset_of = |g: &mut Gen, e: Option<&Expr>| -> R<[i8; 3]> {
            let Some(e) = e else { return Ok([0; 3]) };
            let v = g.expr(e)?;
            let bits = v.as_imm().ok_or("a texel offset must be a constant")?;
            let n = v.ty.comps() as usize;
            let mut o = [0i8; 3];
            for (i, x) in o.iter_mut().enumerate().take(n.min(3)) {
                *x = bits[i] as i32 as i8;
            }
            Ok(o)
        };
        let sample = |g: &mut Gen, opcode: u16, extra: &[Val], args_used: usize, scalar: bool| -> R<Val> {
            let s = g.sampler_slot(&args[0], chosen)?;
            let c = g.expr(&args[1])?;
            let c = g.coerce(&c, &coord_ty)?;
            let offset = offset_of(g, args.get(args_used))?;
            let t = g.tmp(if scalar { &FLOAT } else { &full });
            let d = g.dst(&t)?;
            let mut ops = vec![d, g.src(&c)?, resource, sampler_operand(s)];
            for x in extra {
                ops.push(g.src(x)?);
            }
            let at = g.emit(opcode, &ops);
            g.program.instructions[at].offset = offset;
            if scalar {
                return Ok(t);
            }
            let comps: Vec<u8> = (0..info.comps).collect();
            let r = g.swizzle(&t, &comps)?;
            Ok(r.retyped(ret_ty.clone()))
        };
        match name {
            "Sample" => sample(self, op::SAMPLE, &[], 2, false),
            "SampleLevel" | "SampleBias" => {
                let x = self.expr(&args[2])?;
                let x = self.coerce(&x, &FLOAT)?;
                sample(self, if name == "SampleLevel" { op::SAMPLE_L } else { op::SAMPLE_B }, &[x], 3, false)
            }
            "SampleGrad" => {
                let dx = self.expr(&args[2])?;
                let dx = self.coerce(&dx, &coord_ty)?;
                let dy = self.expr(&args[3])?;
                let dy = self.coerce(&dy, &coord_ty)?;
                sample(self, op::SAMPLE_D, &[dx, dy], 4, false)
            }
            "SampleCmp" | "SampleCmpLevelZero" => {
                let r = self.expr(&args[2])?;
                let r = self.coerce(&r, &FLOAT)?;
                sample(self, if name == "SampleCmp" { op::SAMPLE_C } else { op::SAMPLE_C_LZ }, &[r], 3, true)
            }
            "Load" => {
                let a = self.expr(&args[0])?;
                let n = info.load_comps() + u8::from(info.has_mips());
                let a = self.coerce(&a, &Ty::vec(B::Int, n))?;
                let offset = offset_of(self, args.get(if info.dim == 4 || info.dim == 9 { 2 } else { 1 }))?;
                let t = self.tmp(&full);
                let d = self.dst(&t)?;
                let src = self.src(&a)?;
                let at = if info.dim == 4 || info.dim == 9 {
                    let sample = self.expr(&args[1])?;
                    let sample = self.coerce(&sample, &Ty::Scalar(B::Int))?;
                    let so = self.src(&sample)?;
                    self.emit(op::LD_MS, &[d, src, resource, so])
                } else {
                    self.emit(op::LD, &[d, src, resource])
                };
                self.program.instructions[at].offset = offset;
                let comps: Vec<u8> = (0..info.comps).collect();
                let r = self.swizzle(&t, &comps)?;
                Ok(r.retyped(ret_ty))
            }
            "GetDimensions" => {
                // ([mip,] width[, height][, depth or elements][, levels]).
                let mut outs: Vec<Val> = Vec::new();
                for a in args {
                    outs.push(self.expr(a)?);
                }
                let dims = match info.dim {
                    1 | 2 => 1,
                    3 | 4 | 7 => 2,
                    _ => 3,
                };
                let dims = if info.dim == 6 { 2 } else { dims };
                let with_mip = outs.len() == dims + 2 && info.has_mips();
                let mip = if with_mip { outs.remove(0) } else { Val::uint(0) };
                let t = self.tmp(&Ty::Vector(B::Uint, 4));
                let d = self.dst(&t)?;
                if info.dim == 1 {
                    self.emit(op::BUFINFO, &[d, resource]);
                } else {
                    let m = self.convert(&mip, B::Uint)?;
                    let m = self.src(&m)?;
                    let at = self.emit(op::RESINFO, &[d, m, resource]);
                    self.program.instructions[at].return_type = 2;
                }
                // Width, height, depth/elements as asked, levels in .w.
                for (k, out) in outs.iter().enumerate() {
                    let c = if with_mip && k == outs.len() - 1 || (!with_mip && k == dims && info.has_mips() && outs.len() > dims) {
                        3
                    } else {
                        k as u8
                    };
                    let comp = self.component(&t, c)?;
                    let v = self.coerce(&comp, &out.ty)?;
                    self.store(out, &v)?;
                }
                Ok(Val::void())
            }
            "CalculateLevelOfDetail" | "CalculateLevelOfDetailUnclamped" => {
                let s = self.sampler_slot(&args[0], chosen)?;
                let c = self.expr(&args[1])?;
                let c = self.coerce(&c, &coord_ty)?;
                let t = self.tmp(&Ty::Vector(B::Float, 4));
                let d = self.dst(&t)?;
                let src = self.src(&c)?;
                self.emit(op::LOD, &[d, src, resource, sampler_operand(s)]);
                self.component(&t, if name == "CalculateLevelOfDetail" { 0 } else { 1 })
            }
            "Gather" | "GatherRed" | "GatherGreen" | "GatherBlue" | "GatherAlpha" | "GatherCmp" | "GatherCmpRed" => {
                // (sampler, coord[, reference][, offset]): the channel by
                // the sampler's swizzle; an offset known only when the
                // program runs by the _po forms.
                let compare = name.starts_with("GatherCmp");
                let channel = match name {
                    "GatherGreen" => 1,
                    "GatherBlue" => 2,
                    "GatherAlpha" => 3,
                    _ => 0,
                };
                let s = self.sampler_slot(&args[0], chosen)?;
                let c = self.expr(args.get(1).ok_or("Gather needs a coordinate")?)?;
                let c = self.coerce(&c, &coord_ty)?;
                let c = self.src(&c)?;
                let reference = if compare {
                    let r = self.expr(args.get(2).ok_or("GatherCmp needs a reference")?)?;
                    let r = self.coerce(&r, &FLOAT)?;
                    Some(self.src(&r)?)
                } else {
                    None
                };
                let offset_arg = args.get(if compare { 3 } else { 2 });
                let offset_val = match offset_arg {
                    Some(e) => Some(self.expr(e)?),
                    None => None,
                };
                let t = self.tmp(&full);
                let d = self.dst(&t)?;
                let sampler = Operand { file: file::SAMPLER, mask: 0xF, index: [s, 0, 0], swizzle: [channel; 4], ..resource };
                let at = match offset_val {
                    Some(o) if o.as_imm().is_none() => {
                        let o = self.coerce(&o, &Ty::Vector(B::Int, 2))?;
                        let o = self.src(&o)?;
                        let mut ops = vec![d, c, o, resource, sampler];
                        ops.extend(reference);
                        self.emit(if compare { op::GATHER4_PO_C } else { op::GATHER4_PO }, &ops)
                    }
                    other => {
                        let mut ops = vec![d, c, resource, sampler];
                        ops.extend(reference);
                        let at = self.emit(if compare { op::GATHER4_C } else { op::GATHER4 }, &ops);
                        if let Some(o) = other {
                            let bits = o.as_imm().unwrap_or_default();
                            self.program.instructions[at].offset = [bits[0] as i32 as i8, bits[1.min(o.ty.comps().max(1) as usize - 1)] as i32 as i8, 0];
                        }
                        at
                    }
                };
                let _ = at;
                Ok(t.retyped(Ty::Vector(info.ret, 4)))
            }
            _ => err(format!("'{name}' is not a texture method")),
        }
    }
}

