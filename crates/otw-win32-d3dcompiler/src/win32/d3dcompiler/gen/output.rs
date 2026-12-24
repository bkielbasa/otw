//! The bytecode written: the shader's declarations, hull phases, default values and the RDEF reflection data.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Gen {
    // ── Output ────────────────────────────────────────────────────────

    /// The bytecode of the program generated.
    pub fn finish(mut self) -> R<Vec<u8>> {
        if self.stage != Stage::Hull && self.flags & optimize::SKIP_OPTIMIZATION == 0 {
            self.max_temp = optimize::optimize(&mut self.program, self.max_temp);
        }
        self.program.temp_count = self.max_temp;
        // Whether constant buffers are indexed at run time.
        for o in &self.program.operands {
            if o.file == file::CONSTANT_BUFFER && o.relative[1].is_some() {
                for cb in self.cbuffers.iter_mut().filter(|c| c.0 == o.index[0]) {
                    cb.2 = true;
                }
            }
        }
        let mut w = Writer::default();
        match self.stage {
            Stage::Hull => {
                if self.tess.input_points == 0 {
                    return err("X3000: a hull shader needs an InputPatch<point type, count>");
                }
                w.phase(op::HS_DECLS);
                w.tess_declaration(op::DCL_INPUT_CONTROL_POINT_COUNT, self.tess.input_points);
                w.tess_declaration(op::DCL_OUTPUT_CONTROL_POINT_COUNT, self.tess.output_points);
                w.tess_declaration(op::DCL_TESS_DOMAIN, self.tess.domain);
                w.tess_declaration(op::DCL_TESS_PARTITIONING, self.tess.partitioning);
                w.tess_declaration(op::DCL_TESS_OUTPUT_PRIMITIVE, self.tess.output_primitive);
                if let Some(f) = self.tess.max_factor {
                    w.max_tess_factor(f);
                }
            }
            Stage::Domain => {
                if self.tess.input_points == 0 {
                    return err("X3000: a domain shader needs an OutputPatch<point type, count>");
                }
                w.tess_declaration(op::DCL_INPUT_CONTROL_POINT_COUNT, self.tess.input_points);
                w.tess_declaration(op::DCL_TESS_DOMAIN, self.tess.domain);
            }
            _ => {}
        }
        // refactoringAllowed, and forceEarlyDepthStencil.
        w.global_flags(1 | if self.early_depth { 4 } else { 0 });
        self.cbuffers.sort_by_key(|c| c.0);
        self.cbuffers.dedup_by_key(|c| c.0);
        for (slot, size, dynamic) in &self.cbuffers {
            w.constant_buffer(*slot, (*size).max(1), *dynamic);
        }
        self.samplers.sort_by_key(|s| s.0);
        self.samplers.dedup_by_key(|s| s.0);
        for (slot, cmp) in &self.samplers {
            w.sampler(*slot, *cmp);
        }
        let ret_of = |b: B| match b {
            B::Float => 5,
            B::Int => 3,
            B::Uint | B::Bool => 4,
        };
        self.textures.sort_by_key(|t| t.0);
        self.textures.dedup_by_key(|t| t.0);
        for (slot, info) in &self.textures {
            w.resource(*slot, info.dim, ret_of(info.ret));
        }
        self.buffers.sort_by_key(|t| t.0);
        self.buffers.dedup_by_key(|t| t.0);
        for (slot, stride) in &self.buffers {
            w.resource_buffer(*slot, *stride);
        }
        self.uavs.sort_by_key(|u| u.0);
        self.uavs.dedup_by_key(|u| u.0);
        for (slot, kind) in &self.uavs {
            match kind {
                BufKind::Typed(info) => w.uav_typed(*slot, info.dim, ret_of(info.ret)),
                BufKind::Structured(ty, counter) => w.uav_structured(*slot, packed_size(ty), *counter != Counter::None),
                BufKind::Raw => w.uav_raw(*slot),
            }
        }
        for (g, (stride, count)) in self.shared.iter().enumerate() {
            w.shared_structured(g as u32, *stride, *count);
        }
        if let Some(size) = self.thread_group {
            w.thread_group(size);
        }
        if self.stage == Stage::Hull {
            self.hull_phases(&mut w);
        } else {
            self.stage_declarations(&mut w)?;
        }
        let component = |b: B| match b {
            B::Float => 3,
            B::Int => 2,
            B::Uint | B::Bool => 1,
        };
        let element = |io: &Io, output: bool| Element {
            name: io.semantic.clone(),
            index: io.index,
            system_value: if io.system_value == 64 { 0 } else { io.system_value },
            component_type: component(io.base),
            register: io.register,
            mask: io.mask,
            rw_mask: if output { !io.mask & 0xF } else { io.mask },
        };
        let isgn: Vec<Element> = self.inputs.iter().map(|io| element(io, false)).collect();
        // A hull shader's outputs are its control points', its patch
        // constants (PCSG) the fork phase's; a domain shader reads them.
        let (control, patch): (&[Io], Option<Vec<Element>>) = match self.stage {
            Stage::Hull => (&self.control_outputs, Some(self.outputs.iter().map(|io| element(io, true)).collect())),
            Stage::Domain => (&self.outputs, Some(self.patch.iter().map(|io| element(io, false)).collect())),
            _ => (&self.outputs, None),
        };
        let mut osgn: Vec<Element> = control.iter().map(|io| element(io, true)).collect();
        if self.writes_depth {
            osgn.push(Element { name: "SV_Depth".into(), index: 0, system_value: 0, component_type: 3, register: u32::MAX, mask: 1, rw_mask: 0xE });
        }
        let kind = match self.stage {
            Stage::Pixel => 0,
            Stage::Vertex => 1,
            Stage::Geometry => 2,
            Stage::Hull => 3,
            Stage::Domain => 4,
            Stage::Compute => 5,
        };
        let minor = 0;
        let code = w.program(kind, self.major, minor);
        let tag = if self.major >= 5 { *b"SHEX" } else { *b"SHDR" };
        let outputs = if self.stage == Stage::Geometry && self.major >= 5 {
            let streams: Vec<u32> = self.outputs.iter().map(|o| o.stream).collect();
            (*b"OSG5", dxbc::signature5(&osgn, &streams))
        } else {
            (*b"OSGN", dxbc::signature(&osgn))
        };
        let rdef = self.rdef(kind, minor);
        let mut chunks = vec![(*b"RDEF", rdef), (*b"ISGN", dxbc::signature(&isgn)), outputs];
        if let Some(mut patch) = patch {
            // By register, then component, as fxc lists packed elements.
            patch.sort_by_key(|e| (e.register, e.mask.trailing_zeros()));
            chunks.push((*b"PCSG", dxbc::signature(&patch)));
        }
        let stats: Vec<u8> = reflect::stat::count(&code).iter().flat_map(|w| w.to_le_bytes()).collect();
        chunks.push((tag, code));
        let requires = self.requires();
        if requires != 0 {
            chunks.push((*b"SFI0", requires.to_le_bytes().to_vec()));
        }
        chunks.push((*b"STAT", stats));
        Ok(dxbc::container(&chunks))
    }

    /// What the program needs of the device (SFI0, D3D_SHADER_REQUIRES_*):
    /// early depth stencil (2), UAVs outside the pixel and compute stages
    /// (4), UAVs past the first eight (8).
    fn requires(&self) -> u64 {
        let mut flags = 0;
        if self.early_depth {
            flags |= 2;
        }
        if !self.uavs.is_empty() && !matches!(self.stage, Stage::Pixel | Stage::Compute) {
            flags |= 4;
        }
        if self.uavs.iter().any(|u| u.0 >= 8) {
            flags |= 8;
        }
        flags
    }

    /// A constant buffer variable's default value (its initializer, as
    /// RDEF holds it: the variable's bytes, each component where the
    /// buffer's packing puts it), or None without one or when it is not
    /// a constant. Nothing the evaluation emits is kept.
    pub(super) fn default_value(&mut self, init: Option<&Expr>, ty: &Ty, row_major: bool) -> Option<Vec<u8>> {
        let init = init?;
        let (instructions, operands, next, max) = (self.program.instructions.len(), self.program.operands.len(), self.next_temp, self.max_temp);
        let indexable = self.indexable.len();
        let value = self.expr_for(init, ty).and_then(|v| self.coerce(&v, ty));
        let mut bytes = vec![0u8; cb_size(ty, row_major) as usize];
        let placed = value.ok().is_some_and(|v| self.place_default(&v, ty, row_major, 0, &mut bytes).is_some());
        self.program.instructions.truncate(instructions);
        self.program.operands.truncate(operands);
        self.indexable.truncate(indexable);
        (self.next_temp, self.max_temp) = (next, max);
        placed.then_some(bytes)
    }

    /// The components of the constant `v` (of `ty`) into `out` from byte
    /// `at`, by a constant buffer's packing.
    fn place_default(&mut self, v: &Val, ty: &Ty, row_major: bool, at: u32, out: &mut [u8]) -> Option<()> {
        let mut put = |byte: u32, bits: u32| -> Option<()> {
            out.get_mut(byte as usize..byte as usize + 4)?.copy_from_slice(&bits.to_le_bytes());
            Some(())
        };
        match ty {
            Ty::Scalar(_) | Ty::Vector(..) => {
                let bits = self.materialize(v).ok()?.as_imm()?;
                for c in 0..ty.comps().max(1) {
                    put(at + 4 * u32::from(c), bits[c as usize])?;
                }
                Some(())
            }
            Ty::Matrix(_, r, c) => {
                // As fxc (and vkd3d-shader after it) place a default:
                // value k of the initializer in reading order goes to
                // row k % rows, column k / rows, so a column-major matrix
                // takes its values register by register.
                let (r, c) = (u32::from(*r), u32::from(*c));
                let rows = self.parts(v).ok()?;
                for i in 0..r {
                    let bits = self.materialize(rows.get(i as usize)?).ok()?.as_imm()?;
                    for j in 0..c {
                        let k = i * c + j;
                        let (row, column) = (k % r, k / r);
                        let byte = if row_major { at + 16 * row + 4 * column } else { at + 16 * column + 4 * row };
                        put(byte, bits[j as usize])?;
                    }
                }
                Some(())
            }
            Ty::Array(e, n) => {
                let elements = self.parts(v).ok()?;
                let stride = cb_size(e, row_major).next_multiple_of(16);
                for k in 0..*n {
                    self.place_default(elements.get(k as usize)?, e, row_major, at + k * stride, out)?;
                }
                Some(())
            }
            Ty::Struct(s) => {
                let fields = self.parts(v).ok()?;
                let mut offset = at;
                for (f, value) in s.fields.iter().zip(&fields) {
                    let rm = row_major || f.row_major;
                    offset = cb_place(offset, &f.ty, rm);
                    self.place_default(value, &f.ty, rm, offset, out)?;
                    offset += cb_size(&f.ty, rm);
                }
                Some(())
            }
            _ => None,
        }
    }

    /// A hull shader's phases: the control point phase (main) with its
    /// inputs v[n][r], outputs and instructions, then the patch constant
    /// function split into fork and join phases as fxc splits it
    /// (`phases`), each with the control points it reads as vicp (and
    /// vocp), the patch constants it writes as outputs (the tessellation
    /// factors with their names) and, for a join phase, those it reads
    /// as vpc.
    fn hull_phases(&self, w: &mut Writer) {
        let (end, control_special, control_temps) =
            self.tess.control_point_phase.clone().unwrap_or((self.program.instructions.len(), Vec::new(), self.max_temp));
        let n = self.tess.input_points;
        w.phase(op::HS_CONTROL_POINT_PHASE);
        for (f, m) in &control_special {
            w.input_special(*f, *m);
        }
        for io in &self.inputs {
            w.input_points(file::INPUT, n, io.register, io.mask);
        }
        for io in &self.control_outputs {
            let sv = (1..=3).contains(&io.system_value).then_some(io.system_value);
            w.output(io.register, io.mask, sv);
        }
        w.temps(control_temps);
        // The indexable temporaries this phase uses.
        let used = |x: usize| self.program.instructions[..end].iter().any(|i| {
            self.program.operands[i.first as usize..(i.first + u32::from(i.count)) as usize]
                .iter()
                .any(|o| o.file == file::INDEXABLE_TEMP && o.index[0] == x as u32)
        });
        for (x, size) in self.indexable.iter().enumerate() {
            if used(x) {
                w.indexable_temp(x as u32, *size);
            }
        }
        self.instructions(w, 0, end);
        // The patch constant function, without its ret.
        let mut code: Vec<phases::Code> = self.program.instructions[end..]
            .iter()
            .map(|i| (*i, self.program.operands[i.first as usize..(i.first + u32::from(i.count)) as usize].to_vec()))
            .collect();
        if code.last().is_some_and(|(i, _)| i.opcode == op::RET) {
            code.pop();
        }
        let outputs: Vec<phases::Output> = self
            .outputs
            .iter()
            .map(|io| phases::Output { register: io.register, mask: io.mask, semantic: io.semantic.clone(), index: io.index })
            .collect();
        for phase in phases::split(&code, &outputs) {
            w.phase(if phase.join { op::HS_JOIN_PHASE } else { op::HS_FORK_PHASE });
            if phase.instances > 1 {
                w.phase_instances(phase.join, phase.instances);
            }
            let operands = || phase.code.iter().flat_map(|(_, ops)| ops.iter());
            let reads = |f: u8, register: u32, dim: usize| operands().any(|o| o.file == f && (o.index[dim] == register || o.relative[dim].is_some()));
            for (f, m) in &self.special_inputs {
                if operands().any(|o| o.file == *f) {
                    w.input_special(*f, *m);
                }
            }
            if operands().any(|o| o.file == file::INPUT_FORK_INSTANCE_ID) {
                w.input_special(file::INPUT_FORK_INSTANCE_ID, 1);
            }
            for io in &self.inputs {
                if reads(file::INPUT_CONTROL_POINT, io.register, 1) {
                    w.input_points(file::INPUT_CONTROL_POINT, n, io.register, io.mask);
                }
            }
            if self.tess.reads_output_patch {
                for io in &self.control_outputs {
                    if reads(file::OUTPUT_CONTROL_POINT, io.register, 1) {
                        w.input_points(file::OUTPUT_CONTROL_POINT, self.tess.output_points, io.register, io.mask);
                    }
                }
            }
            // A join phase reads what the fork phases wrote.
            let mut vpc: Vec<u32> = operands().filter(|o| o.file == file::INPUT_PATCH_CONSTANT).map(|o| o.index[0]).collect();
            vpc.sort_unstable();
            vpc.dedup();
            for r in vpc {
                // The components read.
                let m = operands()
                    .filter(|o| o.file == file::INPUT_PATCH_CONSTANT && o.index[0] == r)
                    .flat_map(|o| o.swizzle.iter())
                    .fold(0u8, |m, &c| m | (1 << (c & 3)));
                w.input_patch(r, m, None);
            }
            for &j in &phase.outputs {
                let io = &self.outputs[j];
                let sv = (io.system_value != 0).then(|| tess_factor_declared(io.system_value, io.index));
                w.output(io.register, io.mask, sv);
            }
            if let Some((first, count, m)) = phase.index_range {
                w.index_range(file::OUTPUT, first, m, count);
            }
            let mut temps = 0;
            for o in operands() {
                if o.file == file::TEMP {
                    temps = temps.max(o.index[0] + 1);
                }
                for r in o.relative.iter().flatten() {
                    if r.file == file::TEMP {
                        temps = temps.max(r.index[0] + 1);
                    }
                }
            }
            w.temps(temps);
            for (x, size) in self.indexable.iter().enumerate() {
                if operands().any(|o| o.file == file::INDEXABLE_TEMP && o.index[0] == x as u32) {
                    w.indexable_temp(x as u32, *size);
                }
            }
            for (inst, ops) in &phase.code {
                w.instruction(inst, ops);
            }
            w.instruction(
                &Instruction { opcode: op::RET, saturate: false, nonzero: false, return_type: 0, offset: [0; 3], first: 0, count: 0, target: 0 },
                &[],
            );
        }
    }

    fn temporaries(&self, w: &mut Writer, count: u32) {
        w.temps(count);
        for (x, size) in self.indexable.iter().enumerate() {
            w.indexable_temp(x as u32, *size);
        }
    }

    fn instructions(&self, w: &mut Writer, from: usize, to: usize) {
        for inst in &self.program.instructions[from..to] {
            let ops = &self.program.operands[inst.first as usize..(inst.first + u32::from(inst.count)) as usize];
            w.instruction(inst, ops);
        }
    }

    /// The other stages' input and output declarations, temporaries and
    /// instructions.
    fn stage_declarations(&self, w: &mut Writer) -> R<()> {
        for (f, m) in &self.special_inputs {
            w.input_special(*f, *m);
        }
        if let Some((primitive, _)) = self.gs_input {
            w.gs_input_primitive(primitive);
        }
        for io in &self.inputs {
            let m = io.mask;
            if let Some((_, vertices)) = self.gs_input {
                w.input_gs(vertices, io.register, m);
            } else if self.stage == Stage::Domain {
                w.input_points(file::INPUT_CONTROL_POINT, self.tess.input_points, io.register, m);
            } else if self.stage == Stage::Pixel {
                let sv = (io.system_value != 0).then_some(io.system_value);
                w.input_ps(io.register, m, io.interpolation, sv);
            } else {
                let sv = (io.system_value != 0).then_some(io.system_value);
                w.input(io.register, m, sv);
            }
        }
        for io in &self.patch {
            let sv = (io.system_value != 0).then(|| tess_factor_declared(io.system_value, io.index));
            w.input_patch(io.register, io.mask, sv);
        }
        if self.stage == Stage::Geometry {
            if self.streams.is_empty() {
                return err("X4577: a geometry shader needs an output stream");
            }
            if self.gs_input.is_none() {
                return err("X4576: a geometry shader needs a primitive input (point, line, triangle, ...)");
            }
            if self.gs_instances > 0 {
                w.gs_instances(self.gs_instances);
            }
            for (k, s) in self.streams.iter().enumerate() {
                if self.major >= 5 {
                    w.stream(k as u32);
                }
                if k == 0 || self.major >= 5 {
                    w.gs_output_topology(s.topology);
                }
                for io in self.outputs.iter().filter(|o| o.stream == k as u32) {
                    let sv = (1..=5).contains(&io.system_value).then_some(io.system_value);
                    w.output(io.register, io.mask, sv);
                }
            }
            w.gs_max_vertices(self.gs_max_vertices);
        } else {
            for io in &self.outputs {
                let sv = match io.system_value {
                    1..=3 => Some(io.system_value),
                    _ => None,
                };
                w.output(io.register, io.mask, sv);
            }
        }
        if self.writes_depth {
            w.output_depth();
        }
        self.temporaries(w, self.max_temp);
        self.instructions(w, 0, self.program.instructions.len());
        Ok(())
    }

    /// The RDEF chunk: the constant buffers (their variables marked used
    /// when the program reads one of their registers) and the bindings,
    /// samplers first, then shader resources, UAVs and constant buffers,
    /// as fxc orders them.
    fn rdef(&self, program_type: u32, minor: u32) -> Vec<u8> {
        let mut cbuffers = Vec::new();
        let mut bindings = self.rdef_bindings.clone();
        for (slot, cb) in &self.rdef_cbuffers {
            let mut cb = cb.clone();
            if *slot != u32::MAX {
                let reads: Vec<&Operand> =
                    self.program.operands.iter().filter(|o| o.file == file::CONSTANT_BUFFER && o.index[0] == *slot).collect();
                for v in &mut cb.variables {
                    let (first, last) = (v.offset / 16, (v.offset + v.size.max(1) - 1) / 16);
                    if reads.iter().any(|o| o.relative[1].is_some() || (first..=last).contains(&o.index[1])) {
                        v.flags |= 2;
                    }
                }
                let flags = u32::from(self.user_packed_cbuffers.contains(slot));
                bindings.push(reflect::BoundResource { name: cb.name.clone(), bind_point: *slot, bind_count: 1, flags, ..Default::default() });
            } else {
                // A structured buffer's element: used.
                for v in &mut cb.variables {
                    v.flags |= 2;
                }
            }
            cbuffers.push(cb);
        }
        let order = |t: u32| match t {
            3 => 0,
            0 | 1 => 3,
            2 | 5 | 7 => 1,
            _ => 2,
        };
        bindings.sort_by_key(|b| order(b.input_type));
        let r = reflect::Reflection { creator: CREATOR.into(), flags: self.flags, cbuffers, bindings, ..Default::default() };
        reflect::rdef(&r, self.major, minor, program_type)
    }
}

/// The compiler's name in RDEF (D3D11_SHADER_DESC::Creator).
pub(super) const CREATOR: &str = "OTW HLSL compiler";

/// D3D_SHADER_VARIABLE_TYPE of a component kind.
fn rdef_kind(b: B) -> u16 {
    match b {
        B::Bool => 1,
        B::Int => 2,
        B::Float => 3,
        B::Uint => 19,
    }
}

/// D3D_RESOURCE_RETURN_TYPE of a component kind.
fn rdef_return(b: B) -> u32 {
    match b {
        B::Float => 5,
        B::Int => 3,
        B::Uint | B::Bool => 4,
    }
}

/// A type as RDEF describes it (D3D11_SHADER_TYPE_DESC), its members
/// placed by a constant buffer's packing, or `tight` as in a structured
/// buffer (four bytes a component).
fn rdef_type(ty: &Ty, row_major: bool, tight: bool) -> reflect::VarType {
    use reflect::VarType;
    match ty {
        Ty::Scalar(b) => VarType { class: 0, kind: rdef_kind(*b), rows: 1, columns: 1, name: Some(ty.name()), ..VarType::default() },
        Ty::Vector(b, n) => VarType { class: 1, kind: rdef_kind(*b), rows: 1, columns: u16::from(*n), name: Some(ty.name()), ..VarType::default() },
        Ty::Matrix(b, r, c) => VarType {
            class: if row_major { 2 } else { 3 },
            kind: rdef_kind(*b),
            rows: u16::from(*r),
            columns: u16::from(*c),
            name: Some(ty.name()),
            ..VarType::default()
        },
        Ty::Array(e, n) => {
            let mut t = rdef_type(e, row_major, tight);
            t.elements = if t.elements == 0 { *n as u16 } else { t.elements.saturating_mul(*n as u16) };
            t
        }
        Ty::Struct(s) => {
            let mut at = 0;
            let mut members = Vec::new();
            for f in &s.fields {
                let rm = row_major || f.row_major;
                if tight {
                    members.push((f.name.clone(), at, rdef_type(&f.ty, rm, true)));
                    at += packed_size(&f.ty);
                } else {
                    at = cb_place(at, &f.ty, rm);
                    members.push((f.name.clone(), at, rdef_type(&f.ty, rm, false)));
                    at += cb_size(&f.ty, rm);
                }
            }
            VarType { class: 5, kind: 0, rows: 1, columns: ty.scalar_count() as u16, members, name: Some(s.name.clone()), ..VarType::default() }
        }
        _ => VarType { class: 4, name: Some(ty.name()), ..VarType::default() },
    }
}

pub(super) fn rdef_variable(name: &str, ty: &Ty, offset: u32, row_major: bool) -> reflect::Variable {
    reflect::Variable { name: name.to_owned(), offset, size: cb_size(ty, row_major), ty: rdef_type(ty, row_major, false), ..Default::default() }
}

/// D3D_SRV_DIMENSION of a D3D10_SB_RESOURCE_DIMENSION.
fn rdef_dimension(dim: u32) -> u32 {
    match dim {
        1 => 1,
        2 => 2,
        3 => 4,
        4 => 6,
        5 => 8,
        6 => 9,
        7 => 3,
        8 => 5,
        9 => 7,
        10 => 10,
        _ => 0,
    }
}

/// The binding of a resource object `count` wide at `slot`, and for a
/// structured buffer the description of its element (a buffer of
/// D3D_CT_RESOURCE_BIND_INFO named after it, one variable `$Element`).
pub(super) fn rdef_binding(name: &str, ty: &Ty, slot: u32, count: u32) -> (Option<reflect::BoundResource>, Option<reflect::CBuffer>) {
    let base = reflect::BoundResource { name: name.to_owned(), bind_point: slot, bind_count: count, ..Default::default() };
    let typed = |input_type: u32, info: &TexInfo| reflect::BoundResource {
        input_type,
        return_type: rdef_return(info.ret),
        dimension: rdef_dimension(info.dim),
        samples: if matches!(info.dim, 4 | 9) { 0 } else { u32::MAX },
        flags: (u32::from(info.comps.clamp(1, 4)) - 1) << 2,
        ..base.clone()
    };
    let element = |e: &Ty| reflect::CBuffer {
        name: name.to_owned(),
        kind: 3,
        size: packed_size(e),
        flags: 0,
        variables: vec![reflect::Variable { name: "$Element".into(), size: packed_size(e), ty: rdef_type(e, false, true), ..Default::default() }],
    };
    match ty {
        Ty::Texture(info) => (Some(typed(2, info)), None),
        Ty::Sampler(cmp) => (Some(reflect::BoundResource { input_type: 3, flags: if *cmp { 2 } else { 0 }, ..base.clone() }), None),
        Ty::Buf(uav, kind) => match &**kind {
            BufKind::Typed(info) => (Some(typed(if *uav { 4 } else { 2 }, info)), None),
            BufKind::Structured(e, counter) => {
                let input_type = match (uav, counter) {
                    (false, _) => 5,
                    (true, Counter::None) => 6,
                    (true, Counter::Append) => 9,
                    (true, Counter::Consume) => 10,
                };
                let b = reflect::BoundResource { input_type, return_type: 6, dimension: 1, samples: packed_size(e), ..base.clone() };
                (Some(b), Some(element(e)))
            }
            BufKind::Raw => (Some(reflect::BoundResource { input_type: if *uav { 8 } else { 7 }, return_type: 6, dimension: 11, samples: 0, ..base.clone() }), None),
        },
        _ => (None, None),
    }
}

/// A tessellation factor's name in a declaration (D3D10_SB_NAME).
pub(super) fn tess_factor_declared(name: u32, index: u32) -> u32 {
    match name {
        11 => 11 + index.min(3),
        12 => 15 + index.min(1),
        13 => 17 + index.min(2),
        14 => 20,
        15 => 21,
        _ => 22,
    }
}
