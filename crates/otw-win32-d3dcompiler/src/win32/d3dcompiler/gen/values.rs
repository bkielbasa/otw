//! Values as aggregates (parts, elements, stores) and their conversions between component kinds and types.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Gen {
    // ── Aggregates ────────────────────────────────────────────────────

    /// The parts of an aggregate: matrix rows, array elements, struct
    /// fields.
    pub fn parts(&mut self, v: &Val) -> R<Vec<Val>> {
        match (&v.ty, &v.at) {
            (_, At::Parts(p)) => Ok(p.clone()),
            (Ty::Matrix(b, r, c), At::Columns(cols)) => {
                let mut rows = Vec::new();
                for i in 0..*r {
                    let mut comps = Vec::new();
                    for col in cols.iter().take(*c as usize) {
                        comps.push(self.component(col, i)?);
                    }
                    rows.push(if *c == 1 { comps[0].clone() } else { Val { ty: Ty::Vector(*b, *c), at: At::Gather(comps) } });
                }
                Ok(rows)
            }
            (Ty::Matrix(b, r, c), At::Imm(bits)) => {
                // A matrix of one repeated constant.
                Ok((0..*r).map(|_| Val::imm(Ty::vec(*b, *c), *bits)).collect())
            }
            (Ty::Array(_, n), At::Lazy(_)) => (0..*n).map(|i| self.element(v, &Val::uint(i))).collect(),
            (Ty::Array(e, n), At::Imm(bits)) => Ok((0..*n).map(|_| Val::imm((**e).clone(), *bits)).collect()),
            (Ty::Struct(s), At::Imm(bits)) => Ok(s.fields.iter().map(|f| Val::imm(f.ty.clone(), *bits)).collect()),
            (Ty::Struct(st), At::Buf(b)) => {
                let mut out = Vec::new();
                let mut at = 0;
                for f in &st.fields {
                    out.push(self.buf_offset(&f.ty, b, at)?);
                    at += packed_size(&f.ty);
                }
                Ok(out)
            }
            (Ty::Array(e, n), At::Buf(_)) => {
                let _ = e;
                (0..*n).map(|i| self.element(v, &Val::uint(i))).collect()
            }
            (Ty::Matrix(bb, r, c), At::Buf(b)) => {
                // Row by row, as the structure's components are counted.
                let row = Ty::vec(*bb, *c);
                (0..*r).map(|i| self.buf_offset(&row, b, u32::from(i) * packed_size(&row))).collect()
            }
            (_, At::Select(index, choices)) => {
                let mut per: Vec<Vec<Val>> = Vec::new();
                for c in choices.clone() {
                    per.push(self.parts(&c)?);
                }
                let count = per.first().map_or(0, Vec::len);
                Ok((0..count)
                    .map(|k| {
                        let options: Vec<Val> = per.iter().map(|p| p[k].clone()).collect();
                        Val { ty: options[0].ty.clone(), at: At::Select(index.clone(), options) }
                    })
                    .collect())
            }
            _ => err(format!("{} has no parts", v.ty.name())),
        }
    }

    /// Element `index` of an array, row of a matrix or component of a
    /// vector.
    pub fn element(&mut self, v: &Val, index: &Val) -> R<Val> {
        let constant = index.as_imm().map(|b| b[0]);
        match (&v.ty, &v.at) {
            (Ty::Array(e, n), At::Lazy(mem)) => {
                let stride = if mem.packed { cb_size(e, mem.row_major).next_multiple_of(16) } else { 16 * e.regs() };
                if let Some(i) = constant {
                    if i >= *n {
                        return err(format!("array index {i} out of bounds"));
                    }
                    return Ok(self.from_mem(e, Mem { byte: mem.byte + i * stride, ..*mem }));
                }
                if mem.file == file::TEMP {
                    let parts = self.parts(v)?;
                    let index = self.to_index(index)?;
                    return Ok(Val { ty: (**e).clone(), at: At::Select(Box::new(index), parts) });
                }
                // Relative addressing: the register is index * stride
                // (+ the relative index already there).
                let index = self.to_index(index)?;
                let regs = stride / 16;
                let mut offset = if regs == 1 { index } else { self.op2(op::IMUL, UINT, false, &[&index, &Val::uint(regs)])? };
                if let Some(rel) = mem.rel {
                    let previous = Val::reg(UINT, rel.file, rel.index);
                    let previous = self.swizzle(&previous, &[rel.component])?;
                    offset = self.op(op::IADD, UINT, &[&offset, &previous])?;
                }
                let offset = self.materialize(&offset)?;
                let At::Reg(r) = &offset.at else { return err("relative index") };
                let at = if r.file == file::TEMP && r.rel.is_none() {
                    Relative { file: file::TEMP, index: [r.index[0], 0], component: r.swz[0] }
                } else {
                    let t = self.tmp(&UINT);
                    self.store(&t, &offset)?;
                    let At::Reg(tr) = &t.at else { return err("relative index") };
                    Relative { file: file::TEMP, index: [tr.index[0], 0], component: tr.swz[0] }
                };
                let element = self.from_mem(e, Mem { rel: Some(at), ..*mem });
                // `pending`: dims checked by the caller.
                let _ = n;
                Ok(element)
            }
            (Ty::Array(e, n), At::Object(first)) => match constant {
                Some(i) if i < *n => Ok(Val { ty: (**e).clone(), at: At::Object(first + i) }),
                Some(i) => err(format!("array index {i} out of bounds")),
                None => {
                    let index = self.to_index(index)?;
                    let _ = n;
                    Ok(Val { ty: Ty::Array(e.clone(), *n), at: At::ObjectSelect(Box::new(index), *first, *n) }.retyped_element())
                }
            },
            (Ty::Buf(uav, kind), At::Object(slot)) => {
                let f = if *uav { file::UNORDERED_ACCESS_VIEW } else { file::RESOURCE };
                match &**kind {
                    BufKind::Typed(info) => {
                        let coord = self.coerce(index, &Ty::vec(B::Uint, info.load_comps()))?;
                        let coord = self.materialize(&coord)?;
                        let ty = Ty::vec(info.ret, info.comps);
                        Ok(Val { ty, at: At::Buf(Box::new(BufRef { file: f, slot: *slot, addr: Addr::Typed(coord), whole: false })) })
                    }
                    BufKind::Structured(e, _) => {
                        let i = self.to_index(index)?;
                        let addr = Addr::Structured(i, Val::uint(0));
                        Ok(Val { ty: e.clone(), at: At::Buf(Box::new(BufRef { file: f, slot: *slot, addr, whole: false })) })
                    }
                    BufKind::Raw => err("a byte address buffer is read with Load"),
                }
            }
            (Ty::Texture(info), At::Object(slot)) => {
                // texture[coord]: its texel on the first level.
                let info = *info;
                let n = info.load_comps();
                let coord = self.coerce(index, &Ty::vec(B::Int, n))?;
                let coord = if info.has_mips() {
                    let mut comps = self.scalars(&coord)?;
                    comps.push(Val::int(0));
                    self.from_scalars(&Ty::vec(B::Int, n + 1), &comps)?
                } else {
                    coord
                };
                let t = self.tmp(&Ty::Vector(info.ret, 4));
                let d = self.dst(&t)?;
                let c = self.src(&coord)?;
                let resource = dxbc::reg(file::RESOURCE, 1, [*slot, 0, 0], 0xF);
                self.emit(if info.dim == 4 || info.dim == 9 { op::LD_MS } else { op::LD }, &[d, c, resource]);
                let comps: Vec<u8> = (0..info.comps).collect();
                let r = self.swizzle(&t, &comps)?;
                Ok(r.retyped(Ty::vec(info.ret, info.comps)))
            }
            (Ty::Array(e, n), At::Buf(b)) => {
                if let Some(i) = constant {
                    if i >= *n {
                        return err(format!("array index {i} out of bounds"));
                    }
                }
                let mut b = (**b).clone();
                if b.whole {
                    // Group-shared memory: the structure.
                    let i = self.to_index(index)?;
                    if let Addr::Structured(at, _) = &mut b.addr {
                        *at = i;
                    }
                    b.whole = false;
                } else {
                    let i = self.to_index(index)?;
                    let size = Val::uint(packed_size(e));
                    let skip = self.mul_uint(&i, &size)?;
                    match &mut b.addr {
                        Addr::Structured(_, byte) | Addr::Raw(byte) => *byte = self.add_uint(byte, &skip)?,
                        Addr::Typed(_) => return err("an array in a typed buffer"),
                    }
                }
                Ok(Val { ty: (**e).clone(), at: At::Buf(Box::new(b)) })
            }
            (Ty::Matrix(b, _, c), _) => {
                let rows = self.parts(v)?;
                match constant {
                    Some(i) => rows.get(i as usize).cloned().ok_or_else(|| "matrix row out of range".into()),
                    None => {
                        let index = self.to_index(index)?;
                        Ok(Val { ty: Ty::vec(*b, *c), at: At::Select(Box::new(index), rows) })
                    }
                }
            }
            (Ty::Vector(..), _) | (Ty::Scalar(_), _) => {
                let n = if let Ty::Vector(_, n) = v.ty { n } else { 1 };
                match constant {
                    Some(i) => self.component(v, (i as u8).min(n - 1)),
                    None => {
                        let index = self.to_index(index)?;
                        let mut comps = Vec::new();
                        for c in 0..n {
                            comps.push(self.component(v, c)?);
                        }
                        Ok(Val { ty: comps[0].ty.clone(), at: At::Select(Box::new(index), comps) })
                    }
                }
            }
            (Ty::Array(e, _), At::Parts(parts))
                if constant.is_none() && matches!(self.stage, Stage::Geometry | Stage::Hull | Stage::Domain) && vertex_array(parts) =>
            {
                // A primitive's vertices or a patch's control points by
                // an index known when the program runs: v[r0.x + 0][1].
                let index = self.to_index(index)?;
                let At::Reg(r) = &index.at else { return err("relative index") };
                let rel = if r.file == file::TEMP && r.rel.is_none() {
                    Relative { file: file::TEMP, index: [r.index[0], 0], component: r.swz[0] }
                } else {
                    let t = self.tmp(&UINT);
                    self.store(&t, &index)?;
                    let At::Reg(tr) = &t.at else { return err("relative index") };
                    Relative { file: file::TEMP, index: [tr.index[0], 0], component: tr.swz[0] }
                };
                Ok(with_vertex_index(&parts[0], rel).retyped((**e).clone()))
            }
            (_, At::Parts(parts)) | (_, At::Select(_, parts)) if matches!(v.ty, Ty::Array(..)) => {
                let Ty::Array(e, _) = &v.ty else { unreachable!() };
                let all = if let At::Parts(_) = v.at { parts.clone() } else { self.parts(v)? };
                match constant {
                    Some(i) => all.get(i as usize).cloned().ok_or_else(|| "array index out of bounds".into()),
                    None => {
                        let index = self.to_index(index)?;
                        Ok(Val { ty: (**e).clone(), at: At::Select(Box::new(index), all) })
                    }
                }
            }
            _ => err(format!("cannot index a {}", v.ty.name())),
        }
    }

    /// An index as a uint scalar.
    fn to_index(&mut self, index: &Val) -> R<Val> {
        if index.ty.comps() != 1 {
            return err("an index must be a scalar");
        }
        let v = self.convert(index, B::Uint)?;
        self.materialize(&v)
    }

    /// Write `value` into the place `to` (types already matching).
    pub fn store(&mut self, to: &Val, value: &Val) -> R<()> {
        if let At::Buf(b) = &to.at {
            if to.ty.is_vector_like() {
                let b = (**b).clone();
                return self.buf_store(&to.ty, &b, value);
            }
        }
        match &to.at {
            At::Reg(_) => {
                let value = self.materialize(value)?;
                let n = to.ty.comps().max(1);
                let value = self.widen(&value, n)?;
                let At::Reg(r) = &to.at else { unreachable!() };
                let d = self.dst(to)?;
                let mut s = self.src(&value)?;
                // The source's component i goes to the destination's
                // component swz[i].
                let read = s.swizzle;
                let mut swz = [read[0]; 4];
                for i in 0..n as usize {
                    swz[r.swz[i] as usize & 3] = read[i];
                }
                if s.file == file::IMMEDIATE32 {
                    let mut vals = [s.value[0]; 4];
                    for i in 0..n as usize {
                        vals[r.swz[i] as usize & 3] = s.value[i];
                    }
                    s.value = vals;
                } else {
                    s.swizzle = swz;
                }
                // Integer negation and magnitude: through an integer add
                // (mov's modifiers are float ones).
                if s.modifier != 0 && matches!(value.ty.base(), Some(B::Int | B::Uint | B::Bool)) {
                    let zero = Operand { value: [0; 4], ..s };
                    let zero = Operand { file: file::IMMEDIATE32, dims: 0, modifier: 0, relative: [None; 3], ..zero };
                    self.emit(op::IADD, &[d, zero, s]);
                    return Ok(());
                }
                self.emit(op::MOV, &[d, s]);
                Ok(())
            }
            At::Gather(parts) => {
                for (i, p) in parts.clone().iter().enumerate() {
                    let c = self.component(value, (i as u8).min(value.ty.comps().max(1) - 1))?;
                    self.store(p, &c)?;
                }
                Ok(())
            }
            At::Select(index, choices) => {
                let index = (**index).clone();
                for (k, choice) in choices.clone().iter().enumerate() {
                    let hit = self.op(op::IEQ, BOOL, &[&index, &Val::uint(k as u32)])?;
                    let s = self.src(&hit)?;
                    self.emit_full(op::IF, false, true, &[s]);
                    self.store(choice, value)?;
                    self.emit(op::ENDIF, &[]);
                }
                Ok(())
            }
            At::Parts(_) | At::Lazy(_) | At::Columns(_) | At::Buf(_) => {
                let to_parts = self.parts(to)?;
                let from_parts = self.parts(value)?;
                if to_parts.len() != from_parts.len() {
                    return err(format!("cannot assign a {} to a {}", value.ty.name(), to.ty.name()));
                }
                for (t, f) in to_parts.iter().zip(&from_parts) {
                    self.store(t, f)?;
                }
                Ok(())
            }
            _ => err("not an l-value"),
        }
    }

    /// A copy of a value in new temporaries (for values that must not
    /// change under later writes).
    pub fn copy(&mut self, v: &Val) -> R<Val> {
        if matches!(v.at, At::Imm(_) | At::Object(_) | At::ObjectSelect(..)) || v.ty.is_object() {
            return Ok(v.clone());
        }
        let t = self.tmp(&v.ty);
        self.store(&t, v)?;
        Ok(t)
    }

    // ── Conversions ───────────────────────────────────────────────────

    /// The components of a scalar or vector as `b`.
    pub fn convert(&mut self, v: &Val, b: B) -> R<Val> {
        let from = match v.ty.base() {
            Some(f) => f,
            None => return err(format!("cannot convert a {}", v.ty.name())),
        };
        if from == b || (matches!(from, B::Int | B::Uint) && matches!(b, B::Int | B::Uint)) {
            return Ok(v.retyped(v.ty.with_base(b)));
        }
        if !v.ty.is_vector_like() {
            // Matrices and arrays: part by part.
            let parts = self.parts(v)?;
            let mut out = Vec::new();
            for p in parts {
                out.push(self.convert(&p, b)?);
            }
            return Ok(Val { ty: v.ty.with_base(b), at: At::Parts(out) });
        }
        let ty = v.ty.with_base(b);
        if let Some(bits) = v.as_imm() {
            return Ok(Val::imm(ty, bits.map(|x| convert_bits(x, from, b))));
        }
        match (from, b) {
            (_, B::Bool) => {
                let zero = if from == B::Float { Val::float(0.0) } else { Val::uint(0) };
                let opcode = if from == B::Float { op::NE } else { op::INE };
                self.op(opcode, ty, &[v, &zero])
            }
            (B::Bool, B::Float) => {
                let r = self.op(op::AND, ty.clone(), &[v, &Val::uint(0x3F80_0000)])?;
                Ok(r.retyped(ty))
            }
            (B::Bool, _) => self.op(op::AND, ty, &[v, &Val::uint(1)]),
            (B::Float, B::Int) => self.op(op::FTOI, ty, &[v]),
            (B::Float, B::Uint) => self.op(op::FTOU, ty, &[v]),
            (B::Int, B::Float) => self.op(op::ITOF, ty, &[v]),
            (B::Uint, B::Float) => self.op(op::UTOF, ty, &[v]),
            _ => Ok(v.retyped(ty)),
        }
    }

    /// `v` made a value of `ty`: base conversion, a scalar spread, a
    /// vector cut (the implicit conversions and casts of HLSL).
    pub fn coerce(&mut self, v: &Val, ty: &Ty) -> R<Val> {
        if &v.ty == ty {
            return Ok(v.clone());
        }
        match (ty, &v.ty) {
            (Ty::Scalar(b) | Ty::Vector(b, _), Ty::Scalar(_) | Ty::Vector(..)) => {
                let n = ty.comps();
                let have = v.ty.comps();
                let shaped = if have == 1 {
                    self.widen(v, n)?
                } else if have >= n {
                    let comps: Vec<u8> = (0..n).collect();
                    self.swizzle(v, &comps)?
                } else {
                    return err(format!("cannot convert from '{}' to '{}'", v.ty.name(), ty.name()));
                };
                let shaped = if n == 1 { shaped.retyped(Ty::Scalar(shaped.ty.base().unwrap_or(*b))) } else { shaped };
                self.convert(&shaped, *b)
            }
            (Ty::Scalar(_) | Ty::Vector(..), Ty::Matrix(_, r, c)) => {
                // A matrix cut to its first row's components.
                let rows = self.parts(v)?;
                if *r == 1 || *c == 1 {
                    let mut comps = Vec::new();
                    for row in &rows {
                        for k in 0..row.ty.comps().max(1) {
                            comps.push(self.component(row, k)?);
                        }
                    }
                    let n = ty.comps() as usize;
                    comps.truncate(n);
                    let b = v.ty.base().unwrap_or(B::Float);
                    let g = if comps.len() == 1 { comps[0].clone() } else { Val { ty: Ty::vec(b, comps.len() as u8), at: At::Gather(comps) } };
                    return self.coerce(&g, ty);
                }
                let first = rows[0].clone();
                self.coerce(&first, ty)
            }
            (Ty::Matrix(b, r, c), Ty::Scalar(_)) => {
                let s = self.convert(v, *b)?;
                let row = self.widen(&s, *c)?;
                let row = if *c == 1 { s } else { row };
                Ok(Val { ty: ty.clone(), at: At::Parts(vec![row; *r as usize]) })
            }
            (Ty::Matrix(b, r, c), Ty::Matrix(_, vr, vc)) if vr >= r && vc >= c => {
                let rows = self.parts(v)?;
                let mut out = Vec::new();
                for row in rows.iter().take(*r as usize) {
                    let cut = Ty::vec(row.ty.base().unwrap_or(*b), *c);
                    let cut = self.coerce(row, &cut)?;
                    out.push(self.convert(&cut, *b)?);
                }
                Ok(Val { ty: ty.clone(), at: At::Parts(out) })
            }
            (Ty::Matrix(_, r, c), Ty::Vector(_, n)) if u32::from(*r) * u32::from(*c) == u32::from(*n) => {
                let comps: Vec<Val> = (0..*n).map(|k| self.component(v, k)).collect::<R<_>>()?;
                self.from_scalars(ty, &comps)
            }
            (Ty::Struct(_) | Ty::Array(..), Ty::Scalar(_)) => {
                // `(S)0`: every component that value.
                let count = ty.scalar_count();
                let comps: Vec<Val> = (0..count).map(|_| v.clone()).collect();
                self.from_scalars(ty, &comps)
            }
            (Ty::Array(e, n), Ty::Array(ve, vn)) if n == vn && e.scalar_count() == ve.scalar_count() => Ok(v.retyped(ty.clone())),
            (Ty::Struct(a), Ty::Struct(b)) if a.name == b.name => Ok(v.retyped(ty.clone())),
            _ => err(format!("cannot convert from '{}' to '{}'", v.ty.name(), ty.name())),
        }
    }

    /// Every scalar component of a value, in order.
    pub fn scalars(&mut self, v: &Val) -> R<Vec<Val>> {
        if v.ty.is_vector_like() {
            return (0..v.ty.comps()).map(|c| self.component(v, c)).collect();
        }
        let mut out = Vec::new();
        for p in self.parts(v)? {
            out.extend(self.scalars(&p)?);
        }
        Ok(out)
    }

    /// A value of `ty` from scalars in order (constructors, lists).
    pub fn from_scalars(&mut self, ty: &Ty, comps: &[Val]) -> R<Val> {
        let mut at = 0;
        let v = self.build(ty, comps, &mut at)?;
        if at != comps.len() {
            return err(format!("too many components for a {}", ty.name()));
        }
        Ok(v)
    }

    fn build(&mut self, ty: &Ty, comps: &[Val], at: &mut usize) -> R<Val> {
        match ty {
            Ty::Scalar(b) | Ty::Vector(b, _) => {
                let n = ty.comps().max(1) as usize;
                if *at + n > comps.len() {
                    return err(format!("not enough components for a {}", ty.name()));
                }
                let mut picked = Vec::new();
                for c in &comps[*at..*at + n] {
                    let c = self.convert(c, *b)?;
                    picked.push(c.retyped(Ty::Scalar(*b)));
                }
                *at += n;
                if n == 1 {
                    return Ok(picked.remove(0));
                }
                // All from one register in order: a swizzle of it.
                let g = Val { ty: ty.clone(), at: At::Gather(picked) };
                self.simplify_gather(g)
            }
            Ty::Matrix(b, r, c) => {
                let row = Ty::vec(*b, *c);
                let rows = (0..*r).map(|_| self.build(&row, comps, at)).collect::<R<Vec<Val>>>()?;
                Ok(Val { ty: ty.clone(), at: At::Parts(rows) })
            }
            Ty::Array(e, n) => {
                let parts = (0..*n).map(|_| self.build(e, comps, at)).collect::<R<Vec<Val>>>()?;
                Ok(Val { ty: ty.clone(), at: At::Parts(parts) })
            }
            Ty::Struct(s) => {
                let parts = s.fields.iter().map(|f| self.build(&f.ty, comps, at)).collect::<R<Vec<Val>>>()?;
                Ok(Val { ty: ty.clone(), at: At::Parts(parts) })
            }
            _ => err(format!("cannot construct a {}", ty.name())),
        }
    }

    /// A gather of immediates is an immediate; of components of one
    /// register, a swizzle of it.
    fn simplify_gather(&mut self, g: Val) -> R<Val> {
        let At::Gather(parts) = &g.at else { return Ok(g) };
        if let Some(bits) = parts.iter().map(|p| p.as_imm().map(|b| b[0])).collect::<Option<Vec<u32>>>() {
            let mut out = [0u32; 4];
            for (i, b) in bits.iter().enumerate().take(4) {
                out[i] = *b;
            }
            return Ok(Val::imm(g.ty.clone(), out));
        }
        if let At::Reg(first) = &parts[0].at {
            let same = parts.iter().all(|p| match &p.at {
                At::Reg(r) => r.file == first.file && r.index == first.index && r.rel == first.rel && r.modifier == first.modifier,
                _ => false,
            });
            if same {
                let mut r = first.clone();
                for (i, p) in parts.iter().enumerate() {
                    if let At::Reg(pr) = &p.at {
                        r.swz[i] = pr.swz[0];
                    }
                }
                for i in parts.len()..4 {
                    r.swz[i] = r.swz[parts.len() - 1];
                }
                return Ok(Val { ty: g.ty.clone(), at: At::Reg(r) });
            }
        }
        Ok(g)
    }
}

impl Val {
    /// An object array indexed at run time, typed as its element.
    fn retyped_element(self) -> Val {
        match &self.ty {
            Ty::Array(e, _) => Val { ty: (**e).clone(), at: self.at },
            _ => self,
        }
    }
}

/// A geometry shader's input value (registers v[0][r]) as vertex
/// `vertex`'s (v[vertex][r]).
pub(super) fn with_vertex(v: &Val, vertex: u32) -> Val {
    let at = match &v.at {
        At::Reg(r) if is_vertex_file(r.file) => {
            let mut r = r.clone();
            r.index[1] = vertex;
            At::Reg(r)
        }
        At::Parts(p) => At::Parts(p.iter().map(|x| with_vertex(x, vertex)).collect()),
        At::Columns(p) => At::Columns(p.iter().map(|x| with_vertex(x, vertex)).collect()),
        At::Gather(p) => At::Gather(p.iter().map(|x| with_vertex(x, vertex)).collect()),
        other => other.clone(),
    };
    Val { ty: v.ty.clone(), at }
}

/// Register files indexed by vertex or control point first.
fn is_vertex_file(f: u8) -> bool {
    matches!(f, file::INPUT | file::INPUT_CONTROL_POINT | file::OUTPUT_CONTROL_POINT)
}

/// A vertex's value (vertex 0's registers) as the vertex a register
/// holds the index of.
fn with_vertex_index(v: &Val, rel: Relative) -> Val {
    let at = match &v.at {
        At::Reg(r) if is_vertex_file(r.file) => {
            let mut r = r.clone();
            r.index[1] = 0;
            r.vrel = Some(rel);
            At::Reg(r)
        }
        At::Parts(p) => At::Parts(p.iter().map(|x| with_vertex_index(x, rel)).collect()),
        At::Columns(p) => At::Columns(p.iter().map(|x| with_vertex_index(x, rel)).collect()),
        At::Gather(p) => At::Gather(p.iter().map(|x| with_vertex_index(x, rel)).collect()),
        other => other.clone(),
    };
    Val { ty: v.ty.clone(), at }
}

/// Whether array parts are one value per vertex (`with_vertex` of the
/// first), registers of a vertex-indexed file.
fn vertex_array(parts: &[Val]) -> bool {
    fn has_vertex_register(v: &Val) -> bool {
        match &v.at {
            At::Reg(r) => is_vertex_file(r.file) && r.vrel.is_none(),
            At::Parts(p) | At::Columns(p) | At::Gather(p) => p.iter().any(has_vertex_register),
            _ => false,
        }
    }
    !parts.is_empty() && has_vertex_register(&parts[0]) && parts.iter().enumerate().all(|(k, p)| *p == with_vertex(&parts[0], k as u32))
}

/// A value's bits as another component kind (constants).
pub(super) fn convert_bits(x: u32, from: B, to: B) -> u32 {
    match (from, to) {
        (_, B::Bool) => {
            let zero = if from == B::Float { f32::from_bits(x) == 0.0 } else { x == 0 };
            if zero {
                0
            } else {
                TRUE
            }
        }
        (B::Bool, B::Float) => {
            if x != 0 {
                1f32.to_bits()
            } else {
                0
            }
        }
        (B::Bool, _) => u32::from(x != 0),
        (B::Float, B::Int) => {
            let f = f32::from_bits(x);
            if f.is_nan() {
                0
            } else {
                (f as i32) as u32
            }
        }
        (B::Float, B::Uint) => {
            let f = f32::from_bits(x);
            if f.is_nan() {
                0
            } else {
                f as u32
            }
        }
        (B::Int, B::Float) => (x as i32 as f32).to_bits(),
        (B::Uint, B::Float) => (x as f32).to_bits(),
        _ => x,
    }
}
