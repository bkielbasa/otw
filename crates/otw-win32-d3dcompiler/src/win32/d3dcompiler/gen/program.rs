//! The whole program: globals and constant buffers, the entry point with its tessellation attributes, inputs, outputs and streams.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::output::{rdef_binding, rdef_variable};
use super::values::with_vertex;
use super::*;

impl Gen {
    // ── Program ───────────────────────────────────────────────────────

    /// Translate a whole program for `entry`.
    pub fn program(&mut self, tree: &[External], entry: &str) -> R<()> {
        let mut globals_cb: Vec<(VarDecl, Ty)> = Vec::new();
        let mut used_cb: Vec<u32> = tree
            .iter()
            .filter_map(|e| match e {
                External::CBuffer(_, Some(slot), _) => Some(*slot),
                _ => None,
            })
            .collect();
        let explicit_t: Vec<u32> = Vec::new();
        let _ = explicit_t;
        let mut next_t = 0u32;
        let mut next_s = 0u32;
        let mut next_u = 0u32;
        for ext in tree {
            match ext {
                External::Struct(name, fields) => {
                    let mut defs = Vec::new();
                    for f in fields {
                        let base = self.resolve(&f.ty)?;
                        let ty = self.with_arrays(base, &f.arrays)?;
                        defs.push(FieldDef {
                            name: f.name.clone(),
                            ty,
                            semantic: f.semantic.clone(),
                            interpolation: interpolation(&f.modifiers),
                            row_major: f.ty.row_major.unwrap_or(false),
                        });
                    }
                    self.structs.insert(name.clone(), Rc::new(StructDef { name: name.clone(), fields: defs }));
                }
                External::Typedef(ty, name, arrays) => {
                    self.typedefs.insert(name.clone(), (ty.clone(), arrays.clone()));
                }
                External::Function(f) => self.functions.push(Rc::new(f.clone())),
                External::CBuffer(cb_name, slot, vars) => {
                    if let Some(s) = slot {
                        self.user_packed_cbuffers.push(*s);
                    }
                    let slot = match slot {
                        Some(s) => *s,
                        None => {
                            let mut s = 0;
                            while used_cb.contains(&s) {
                                s += 1;
                            }
                            used_cb.push(s);
                            s
                        }
                    };
                    let mut at = 0u32;
                    let mut variables = Vec::new();
                    for d in vars {
                        let base = self.resolve(&d.ty)?;
                        let ty = self.with_arrays(base, &d.arrays)?;
                        let row_major = d.ty.row_major.unwrap_or(false);
                        at = match d.binding.packoffset {
                            Some((reg, comp)) => reg * 16 + comp * 4,
                            None => cb_place(at, &ty, row_major),
                        };
                        let mem = Mem { file: file::CONSTANT_BUFFER, slot, byte: at, rel: None, packed: true, row_major };
                        let val = self.from_mem(&ty, mem);
                        self.globals.insert(d.name.clone(), Var { val });
                        let mut variable = rdef_variable(&d.name, &ty, at, row_major);
                        variable.default = self.default_value(d.init.as_ref(), &ty, row_major);
                        variables.push(variable);
                        at += cb_size(&ty, row_major);
                    }
                    self.cbuffers.push((slot, at.div_ceil(16), false));
                    self.rdef_cbuffers.push((slot, reflect::CBuffer { name: cb_name.clone(), kind: 0, size: at.next_multiple_of(16), flags: 0, variables }));
                }
                External::Var(decls) => {
                    for d in decls {
                        let base = self.resolve(&d.ty)?;
                        let ty = self.with_arrays(base, &d.arrays)?;
                        if ty.is_object() {
                            let count = match &ty {
                                Ty::Array(_, n) => *n,
                                _ => 1,
                            };
                            let element = match &ty {
                                Ty::Array(e, _) => (**e).clone(),
                                t => t.clone(),
                            };
                            let slot = match (&element, d.binding.register) {
                                (_, Some((_, n))) => n,
                                (Ty::Texture(_) | Ty::Buf(false, _), None) => next_t,
                                (Ty::Buf(true, _), None) => next_u,
                                _ => next_s,
                            };
                            match &element {
                                Ty::Buf(true, kind) => {
                                    for k in 0..count {
                                        self.uavs.push((slot + k, (**kind).clone()));
                                    }
                                    next_u = next_u.max(slot + count);
                                }
                                Ty::Buf(false, kind) => {
                                    for k in 0..count {
                                        match &**kind {
                                            BufKind::Typed(info) => self.textures.push((slot + k, *info)),
                                            BufKind::Structured(e, _) => self.buffers.push((slot + k, packed_size(e))),
                                            BufKind::Raw => self.buffers.push((slot + k, 0)),
                                        }
                                    }
                                    next_t = next_t.max(slot + count);
                                }
                                Ty::Texture(info) => {
                                    for k in 0..count {
                                        self.textures.push((slot + k, *info));
                                    }
                                    next_t = next_t.max(slot + count);
                                }
                                Ty::Sampler(cmp) => {
                                    for k in 0..count {
                                        self.samplers.push((slot + k, *cmp));
                                    }
                                    next_s = next_s.max(slot + count);
                                }
                                _ => {}
                            }
                            let (bindings, element_cb) = rdef_binding(&d.name, &element, slot, count);
                            // Bound where the program said: user packed.
                            let user_packed = u32::from(d.binding.register.is_some());
                            self.rdef_bindings.extend(bindings.map(|b| reflect::BoundResource { flags: b.flags | user_packed, ..b }));
                            if let Some(cb) = element_cb {
                                self.rdef_cbuffers.push((u32::MAX, cb));
                            }
                            self.globals.insert(d.name.clone(), Var { val: Val { ty, at: At::Object(slot) } });
                            continue;
                        }
                        if d.modifiers.groupshared {
                            // Group-shared memory: g#, structures of the
                            // element's size.
                            let g = self.shared.len() as u32;
                            let (element, count, whole) = match &ty {
                                Ty::Array(e, n) => ((**e).clone(), *n, true),
                                t => (t.clone(), 1, false),
                            };
                            let stride = packed_size(&element);
                            if stride == 0 {
                                return err(format!("groupshared {}", ty.name()));
                            }
                            if stride.saturating_mul(count) > 32768 {
                                return err("X3696: more than 32 KB of group-shared memory");
                            }
                            self.shared.push((stride, count));
                            let b = BufRef { file: file::THREAD_GROUP_SHARED_MEMORY, slot: g, addr: Addr::Structured(Val::uint(0), Val::uint(0)), whole };
                            self.globals.insert(d.name.clone(), Var { val: Val { ty, at: At::Buf(Box::new(b)) } });
                            continue;
                        }
                        if d.modifiers.is_static {
                            let val = self.tmp(&ty);
                            self.globals.insert(d.name.clone(), Var { val: val.clone() });
                            if d.modifiers.is_const {
                                // A constant: folded where it is used when it
                                // is one.
                                if let Some(init) = &d.init {
                                    if ty.is_vector_like() {
                                        if let Ok(v) = self.expr(init) {
                                            if let Ok(v) = self.coerce(&v, &ty) {
                                                if v.as_imm().is_some() {
                                                    self.globals.insert(d.name.clone(), Var { val: v });
                                                    continue;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            self.statics.push((val, d.init.clone()));
                            continue;
                        }
                        if matches!(ty, Ty::String) {
                            continue;
                        }
                        globals_cb.push((d.clone(), ty));
                    }
                }
            }
        }
        // Uniforms outside cbuffers: $Globals.
        if !globals_cb.is_empty() {
            let mut s = 0;
            while used_cb.contains(&s) {
                s += 1;
            }
            let mut at = 0u32;
            let mut end = 0u32;
            let mut variables = Vec::new();
            for (d, ty) in &globals_cb {
                let row_major = d.ty.row_major.unwrap_or(false);
                at = match d.binding.register {
                    Some(('c', n)) => n * 16,
                    _ => match d.binding.packoffset {
                        Some((reg, comp)) => reg * 16 + comp * 4,
                        None => cb_place(at.max(end), ty, row_major),
                    },
                };
                let mem = Mem { file: file::CONSTANT_BUFFER, slot: s, byte: at, rel: None, packed: true, row_major };
                let val = self.from_mem(ty, mem);
                self.globals.insert(d.name.clone(), Var { val });
                let mut variable = rdef_variable(&d.name, ty, at, row_major);
                variable.default = self.default_value(d.init.as_ref(), ty, row_major);
                variables.push(variable);
                at += cb_size(ty, row_major);
                end = end.max(at);
            }
            self.cbuffers.push((s, end.div_ceil(16), false));
            variables.sort_by_key(|v| v.offset);
            self.rdef_cbuffers.push((s, reflect::CBuffer { name: "$Globals".into(), kind: 0, size: end.next_multiple_of(16), flags: 0, variables }));
        }
        let main = self
            .functions
            .iter()
            .find(|f| f.name == entry && f.body.is_some())
            .cloned()
            .ok_or_else(|| format!("error X3501: '{entry}': entrypoint not found"))?;
        self.entry(&main)
    }

    fn entry(&mut self, main: &Rc<Function>) -> R<()> {
        let attribute = |name: &str| main.attributes.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        match self.stage {
            Stage::Compute => {
                let n = attribute("numthreads").ok_or("error X3676: a compute shader needs [numthreads(x, y, z)]")?;
                if n.len() != 3 || n.iter().any(|&k| !(1..=1024).contains(&k)) || n[2] > 64 || n.iter().product::<i64>() > 1024 {
                    return err("X3653: [numthreads] out of range");
                }
                self.thread_group = Some([n[0] as u32, n[1] as u32, n[2] as u32]);
            }
            Stage::Geometry => {
                let n = attribute("maxvertexcount").ok_or("error X3514: a geometry shader needs [maxvertexcount(n)]")?;
                match n.first() {
                    Some(&k) if (1..=1024).contains(&k) => self.gs_max_vertices = k as u32,
                    _ => return err("[maxvertexcount] out of range"),
                }
                if let Some(i) = attribute("instance") {
                    match i.first() {
                        Some(&k) if (1..=32).contains(&k) && self.major >= 5 => self.gs_instances = k as u32,
                        _ => return err("[instance] out of range"),
                    }
                }
            }
            Stage::Hull | Stage::Domain => self.tess_attributes(main)?,
            Stage::Pixel => self.early_depth = attribute("earlydepthstencil").is_some(),
            _ => {}
        }
        self.scopes.push(HashMap::new());
        // Registers taken before the body: the statics'.
        let first_temp = self.next_temp;
        self.entry_body(main)?;
        if self.stage == Stage::Hull {
            // The patch constant function: the fork phase, after the
            // control point phase (main), writing the patch constants
            // to outputs of its own.
            let name = main
                .attribute_words
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("patchconstantfunc"))
                .map(|(_, w)| w.clone())
                .ok_or("error X3526: a hull shader needs [patchconstantfunc(\"name\")]")?;
            let constants = self
                .functions
                .iter()
                .find(|f| f.name == name && f.body.is_some())
                .cloned()
                .ok_or_else(|| format!("error X3526: patch constant function '{name}' not found"))?;
            let special = core::mem::take(&mut self.special_inputs);
            self.tess.control_point_phase = Some((self.program.instructions.len(), special, self.max_temp));
            // The fork phase's temporaries start again after the statics'.
            self.next_temp = first_temp;
            self.max_temp = first_temp;
            self.control_outputs = core::mem::take(&mut self.outputs);
            self.tess.fork = true;
            self.entry_body(&constants)?;
            self.tess.fork = false;
        }
        self.scopes.pop();
        Ok(())
    }

    /// A hull or domain shader's attributes: the domain (both), the
    /// partitioning, output topology, output control points and largest
    /// factor (hull shaders).
    fn tess_attributes(&mut self, main: &Rc<Function>) -> R<()> {
        let word = |name: &str| main.attribute_words.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, w)| w.to_ascii_lowercase());
        let number = |name: &str| main.attributes.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).and_then(|(_, v)| v.first().copied());
        self.tess.domain = match word("domain").as_deref() {
            Some("isoline") => 1,
            Some("tri") => 2,
            Some("quad") => 3,
            Some(other) => return err(format!("X3000: unknown domain '{other}'")),
            None => return err("X3526: a hull or domain shader needs [domain(\"tri\" | \"quad\" | \"isoline\")]"),
        };
        if self.stage == Stage::Domain {
            return Ok(());
        }
        self.tess.partitioning = match word("partitioning").as_deref() {
            Some("integer") => 1,
            Some("pow2") => 2,
            Some("fractional_odd") => 3,
            Some("fractional_even") => 4,
            Some(other) => return err(format!("X3000: unknown partitioning '{other}'")),
            None => return err("X3526: a hull shader needs [partitioning(...)]"),
        };
        self.tess.output_primitive = match word("outputtopology").as_deref() {
            Some("point") => 1,
            Some("line") => 2,
            Some("triangle_cw") => 3,
            Some("triangle_ccw") => 4,
            Some(other) => return err(format!("X3000: unknown output topology '{other}'")),
            None => return err("X3526: a hull shader needs [outputtopology(...)]"),
        };
        self.tess.output_points = match number("outputcontrolpoints") {
            Some(n) if (0..=32).contains(&n) => n as u32,
            Some(_) => return err("X3000: [outputcontrolpoints] out of range (0 to 32)"),
            None => return err("X3526: a hull shader needs [outputcontrolpoints(n)]"),
        };
        let factor = number("maxtessfactor").map(|n| n as f32).or_else(|| word("maxtessfactor").and_then(|w| w.parse::<f32>().ok()));
        if let Some(f) = factor {
            if !(1.0..=64.0).contains(&f) {
                return err("X3000: [maxtessfactor] out of range (1 to 64)");
            }
            self.tess.max_factor = Some(f);
        }
        Ok(())
    }

    /// An entry function's body: its parameters bound to the stage's
    /// inputs (copied into temporaries the program may change), the
    /// statics set, the body, its result and out parameters written to
    /// the outputs, and `ret`.
    fn entry_body(&mut self, main: &Rc<Function>) -> R<()> {
        let mut args = Vec::new();
        let mut outs: Vec<(Val, Option<String>, Ty, u32)> = Vec::new();
        for p in &main.params {
            let base = self.resolve(&p.ty)?;
            let ty = self.with_arrays(base, &p.arrays)?;
            if let Ty::Stream(vertex, kind) = &ty {
                if self.stage != Stage::Geometry {
                    return err("a stream outside a geometry shader");
                }
                let index = self.streams.len() as u32;
                if index > 0 && (self.major < 5 || *kind != 1 || self.streams.iter().any(|s| s.topology != 1)) {
                    return err("X4580: several streams must all be point streams (gs_5_0)");
                }
                let place = self.stream_output(vertex, None, index, 0)?;
                let topology = match kind {
                    1 => 1,
                    2 => 3,
                    _ => 5,
                };
                self.streams.push(OutStream { place, topology });
                args.push(Val { ty: ty.clone(), at: At::Object(index) });
                continue;
            }
            if p.ty.name == "InputPatch" || p.ty.name == "OutputPatch" {
                let Ty::Array(point, n) = &ty else { return err("a patch") };
                let output = p.ty.name == "OutputPatch";
                let source = match (self.stage, output, self.tess.fork) {
                    (Stage::Hull, false, false) => Source::Inputs(file::INPUT),
                    (Stage::Hull, false, true) | (Stage::Domain, true, _) => Source::Inputs(file::INPUT_CONTROL_POINT),
                    (Stage::Hull, true, true) => Source::ControlOutputs,
                    _ => return err(format!("X3000: an {} here", p.ty.name)),
                };
                if source == Source::ControlOutputs {
                    if *n != self.tess.output_points {
                        return err(format!("X3000: OutputPatch of {n} points, [outputcontrolpoints({})]", self.tess.output_points));
                    }
                    self.tess.reads_output_patch = true;
                } else {
                    if self.tess.input_points != 0 && self.tess.input_points != *n {
                        return err(format!("X3000: patches of {} and {n} control points", self.tess.input_points));
                    }
                    self.tess.input_points = *n;
                }
                self.source = source;
                let first = self.input_value(point, p.binding.semantic.as_deref(), 0);
                self.source = Source::Inputs(file::INPUT);
                let first = first?;
                let parts = (0..*n).map(|k| with_vertex(&first, k)).collect();
                args.push(Val { ty: ty.clone(), at: At::Parts(parts) });
                continue;
            }
            if self.stage == Stage::Domain && !p.modifiers.is_out {
                // What is not the domain location or the primitive ID is
                // the patch constants (vpc#).
                let semantic = p.binding.semantic.as_deref().map(|s| split_semantic(s).0.to_ascii_uppercase());
                if !matches!(semantic.as_deref(), Some("SV_DOMAINLOCATION" | "SV_PRIMITIVEID")) {
                    self.source = Source::Patch;
                    let value = self.input_value(&ty, p.binding.semantic.as_deref(), 0);
                    self.source = Source::Inputs(file::INPUT);
                    args.push(value?);
                    continue;
                }
            }
            if self.stage == Stage::Geometry {
                if let Some(primitive) = &p.modifiers.primitive {
                    let (code, vertices) = match primitive.as_str() {
                        "point" => (1, 1),
                        "line" => (2, 2),
                        "triangle" => (3, 3),
                        "lineadj" => (6, 4),
                        _ => (7, 6),
                    };
                    let Ty::Array(vertex, n) = &ty else { return err("a geometry shader's primitive must be an array of vertices") };
                    if *n != vertices {
                        return err(format!("X4510: a {primitive} has {vertices} vertices, not {n}"));
                    }
                    if self.gs_input.is_some() {
                        return err("a geometry shader takes one primitive");
                    }
                    self.gs_input = Some((code, vertices));
                    let first = self.input_value(vertex, p.binding.semantic.as_deref(), interpolation(&p.modifiers))?;
                    let parts = (0..vertices).map(|k| with_vertex(&first, k)).collect();
                    args.push(Val { ty: ty.clone(), at: At::Parts(parts) });
                    continue;
                }
            }
            if p.modifiers.is_out && !p.modifiers.is_in {
                let v = self.tmp(&ty);
                outs.push((v.clone(), p.binding.semantic.clone(), ty, interpolation(&p.modifiers)));
                args.push(v);
                continue;
            }
            if p.modifiers.uniform {
                return err("uniform entry point parameters are not supported");
            }
            let value = self.input_value(&ty, p.binding.semantic.as_deref(), interpolation(&p.modifiers))?;
            let v = self.copy(&value)?;
            if p.modifiers.is_out {
                outs.push((v.clone(), p.binding.semantic.clone(), ty, interpolation(&p.modifiers)));
            }
            args.push(v);
        }
        // Static globals.
        for (val, init) in self.statics.clone() {
            match init {
                Some(e) => {
                    let v = self.expr_for(&e, &val.ty)?;
                    let v = self.coerce(&v, &val.ty)?;
                    self.store(&val, &v)?;
                }
                None => {
                    let zero = self.coerce(&Val::uint(0), &val.ty.with_base(B::Uint))?;
                    let zero = zero.retyped(val.ty.clone());
                    self.store(&val, &zero)?;
                }
            }
        }
        let ret_ty = self.resolve(&main.ret)?;
        let result = self.inline(main, args)?;
        // Outputs.
        if ret_ty != Ty::Void {
            self.output_value(&ret_ty, main.semantic.as_deref(), &result, 0)?;
        }
        for (v, semantic, ty, interp) in outs {
            self.output_value(&ty, semantic.as_deref(), &v, interp)?;
        }
        self.emit(op::RET, &[]);
        Ok(())
    }

    /// The input value of an entry parameter (a struct's fields by their
    /// semantics).
    fn input_value(&mut self, ty: &Ty, semantic: Option<&str>, interp: u32) -> R<Val> {
        if let Ty::Struct(s) = ty {
            let mut parts = Vec::new();
            for (i, f) in s.fields.iter().enumerate() {
                self.align = i == 0;
                parts.push(self.input_value(&f.ty, f.semantic.as_deref(), f.interpolation.max(interp))?);
            }
            return Ok(Val { ty: ty.clone(), at: At::Parts(parts) });
        }
        let semantic = semantic.ok_or_else(|| "error X4502: an input without a semantic".to_string())?;
        let (name, index) = split_semantic(semantic);
        let upper = name.to_ascii_uppercase();
        // System values in registers of their own.
        let special = match (self.stage, upper.as_str()) {
            (Stage::Compute, "SV_DISPATCHTHREADID") => Some((file::INPUT_THREAD_ID, 3)),
            (Stage::Compute, "SV_GROUPID") => Some((file::INPUT_THREAD_GROUP_ID, 3)),
            (Stage::Compute, "SV_GROUPTHREADID") => Some((file::INPUT_THREAD_ID_IN_GROUP, 3)),
            (Stage::Compute, "SV_GROUPINDEX") => Some((file::INPUT_THREAD_ID_IN_GROUP_FLATTENED, 1)),
            (Stage::Geometry | Stage::Hull | Stage::Domain, "SV_PRIMITIVEID") => Some((file::INPUT_PRIMITIVEID, 1)),
            (Stage::Hull, "SV_OUTPUTCONTROLPOINTID") if !self.tess.fork => Some((file::OUTPUT_CONTROL_POINT_ID, 1)),
            (Stage::Geometry, "SV_GSINSTANCEID") => Some((file::INPUT_GS_INSTANCE_ID, 1)),
            (Stage::Compute, _) => return err(format!("X4502: invalid compute shader input semantic '{semantic}'")),
            _ => None,
        };
        if self.stage == Stage::Domain && upper == "SV_DOMAINLOCATION" {
            let most = if self.tess.domain == 2 { 3 } else { 2 };
            if !ty.is_vector_like() || ty.comps() > most || ty.base() != Some(B::Float) {
                return err(format!("'SV_DomainLocation' must be a float{most} in this domain"));
            }
            let m = mask(ty.comps());
            match self.special_inputs.iter_mut().find(|(g, _)| *g == file::INPUT_DOMAIN_POINT) {
                Some((_, have)) => *have |= m,
                None => self.special_inputs.push((file::INPUT_DOMAIN_POINT, m)),
            }
            return Ok(Val::reg(ty.clone(), file::INPUT_DOMAIN_POINT, [0, 0]));
        }
        if let Some((f, most)) = special {
            if !ty.is_vector_like() || ty.comps() > most || !matches!(ty.base(), Some(B::Uint | B::Int)) {
                return err(format!("'{semantic}' must be a uint{}", if most > 1 { format!(" vector of at most {most}") } else { String::new() }));
            }
            let m = if matches!(f, file::INPUT_THREAD_ID_IN_GROUP_FLATTENED | file::INPUT_PRIMITIVEID | file::INPUT_GS_INSTANCE_ID | file::OUTPUT_CONTROL_POINT_ID) {
                1
            } else {
                mask(ty.comps())
            };
            match self.special_inputs.iter_mut().find(|(g, _)| *g == f) {
                Some((_, have)) => *have |= m,
                None => self.special_inputs.push((f, m)),
            }
            return Ok(Val::reg(ty.clone(), f, [0, 0]));
        }
        if !ty.is_vector_like() {
            if let Ty::Matrix(b, r, c) = ty {
                let mut rows = Vec::new();
                for i in 0..*r {
                    let row = Ty::vec(*b, *c);
                    self.align = *r > 1;
                    rows.push(self.input_value(&row, Some(&format!("{name}{}", index + u32::from(i))), interp)?);
                }
                return Ok(Val { ty: ty.clone(), at: At::Parts(rows) });
            }
            if let Ty::Array(e, n) = ty {
                // An array: its elements by consecutive semantic indices
                // (SV_TessFactor[4]).
                let mut elements = Vec::new();
                for i in 0..*n {
                    self.align = true;
                    elements.push(self.input_value(e, Some(&format!("{name}{}", index + i)), interp)?);
                }
                return Ok(Val { ty: ty.clone(), at: At::Parts(elements) });
            }
            return err(format!("an input of type {}", ty.name()));
        }
        let b = ty.base().unwrap_or(B::Float);
        let comps = ty.comps();
        let system_value = match upper.as_str() {
            "SV_POSITION" if self.stage == Stage::Pixel => 1,
            "SV_VERTEXID" => 6,
            "SV_INSTANCEID" => 8,
            "SV_ISFRONTFACE" => 9,
            "SV_PRIMITIVEID" => 7,
            "SV_SAMPLEINDEX" => 10,
            _ => 0,
        };
        match self.source {
            Source::Inputs(_) if matches!(self.stage, Stage::Hull | Stage::Domain) => {
                // A patch's control points: one signature for every
                // phase that reads them.
                let f = if let Source::Inputs(f) = self.source { f } else { file::INPUT };
                let register = match self.inputs.iter_mut().find(|io| io.semantic.eq_ignore_ascii_case(&name) && io.index == index) {
                    Some(io) => {
                        io.comps = io.comps.max(comps);
                        io.mask = mask(io.comps);
                        io.register
                    }
                    None => {
                        let register = self.inputs.len() as u32;
                        self.inputs.push(Io { semantic: name, index, system_value: 0, base: b, comps, register, mask: mask(comps), interpolation: 0, stream: 0 });
                        register
                    }
                };
                return Ok(Val::reg(ty.clone(), f, [register, 0]));
            }
            Source::Patch => {
                let system_value = tess_factor_name(&upper, self.tess.domain, index)?.unwrap_or(0);
                if system_value != 0 && (comps != 1 || b != B::Float) {
                    return err(format!("'{name}' must be a float or an array of them"));
                }
                let align = core::mem::take(&mut self.align) || system_value == TRI_INSIDE;
                let (register, m) = match self.patch.iter().find(|io| io.semantic.eq_ignore_ascii_case(&name) && io.index == index) {
                    Some(io) => (io.register, io.mask),
                    None => {
                        let (register, m) = self.packer.place(comps, align);
                        self.patch.push(Io { semantic: name, index, system_value, base: b, comps, register, mask: m, interpolation: 0, stream: 0 });
                        (register, m)
                    }
                };
                return Ok(masked_reg(ty.clone(), file::INPUT_PATCH_CONSTANT, register, m));
            }
            Source::ControlOutputs => {
                let Some(io) = self.control_outputs.iter().find(|io| io.semantic.eq_ignore_ascii_case(&name) && io.index == index) else {
                    return err(format!("X3000: '{name}{index}' is not an output control point's"));
                };
                return Ok(Val::reg(ty.clone(), file::OUTPUT_CONTROL_POINT, [io.register, 0]));
            }
            Source::Inputs(_) => {}
        }
        let register = self.inputs.len() as u32;
        let interpolation = if self.stage != Stage::Pixel {
            0
        } else if system_value == 1 {
            4
        } else if b != B::Float || system_value != 0 {
            1
        } else if interp != 0 {
            interp
        } else {
            2
        };
        self.inputs.push(Io { semantic: name, index, system_value, base: b, comps, register, mask: mask(comps), interpolation, stream: 0 });
        Ok(Val::reg(ty.clone(), file::INPUT, [register, 0]))
    }

    /// A geometry shader's output vertex on stream `stream`: its outputs
    /// declared (registers from 0 on each stream), as a place to store
    /// into before each emit.
    fn stream_output(&mut self, ty: &Ty, semantic: Option<&str>, stream: u32, interp: u32) -> R<Val> {
        if let Ty::Struct(s) = ty {
            let mut parts = Vec::new();
            for f in &s.fields {
                parts.push(self.stream_output(&f.ty, f.semantic.as_deref(), stream, f.interpolation.max(interp))?);
            }
            return Ok(Val { ty: ty.clone(), at: At::Parts(parts) });
        }
        let semantic = semantic.ok_or_else(|| "error X4503: an output without a semantic".to_string())?;
        let (name, index) = split_semantic(semantic);
        if let Ty::Matrix(b, r, c) = ty {
            let mut rows = Vec::new();
            for i in 0..*r {
                rows.push(self.stream_output(&Ty::vec(*b, *c), Some(&format!("{name}{}", index + u32::from(i))), stream, interp)?);
            }
            return Ok(Val { ty: ty.clone(), at: At::Parts(rows) });
        }
        if !ty.is_vector_like() {
            return err(format!("an output of type {}", ty.name()));
        }
        let system_value = match name.to_ascii_uppercase().as_str() {
            "SV_POSITION" => 1,
            "SV_CLIPDISTANCE" => 2,
            "SV_CULLDISTANCE" => 3,
            "SV_RENDERTARGETARRAYINDEX" => 4,
            "SV_VIEWPORTARRAYINDEX" => 5,
            _ => 0,
        };
        let register = self.outputs.iter().filter(|o| o.stream == stream).count() as u32;
        let b = ty.base().unwrap_or(B::Float);
        self.outputs.push(Io { semantic: name, index, system_value, base: b, comps: ty.comps(), register, mask: mask(ty.comps()), interpolation: interp, stream });
        Ok(Val::reg(ty.clone(), file::OUTPUT, [register, 0]))
    }

    pub(in crate::win32::d3dcompiler) fn stream_place(&self, index: u32) -> R<Val> {
        self.streams.get(index as usize).map(|s| s.place.clone()).ok_or_else(|| "error X3000: not a stream".to_string())
    }

    pub(in crate::win32::d3dcompiler) fn stream_count(&self) -> usize {
        self.streams.len()
    }

    /// Write an entry's result (or out parameter) to its outputs.
    fn output_value(&mut self, ty: &Ty, semantic: Option<&str>, value: &Val, interp: u32) -> R<()> {
        if let Ty::Struct(s) = ty {
            let parts = self.parts(value)?;
            for (i, (f, p)) in s.fields.iter().zip(parts).enumerate() {
                self.align = i == 0;
                self.output_value(&f.ty, f.semantic.as_deref(), &p, f.interpolation.max(interp))?;
            }
            return Ok(());
        }
        let semantic = semantic.ok_or_else(|| "error X4503: an output without a semantic".to_string())?;
        let (name, index) = split_semantic(semantic);
        let upper = name.to_ascii_uppercase();
        if let Ty::Matrix(b, r, c) = ty {
            let rows = self.parts(value)?;
            for i in 0..*r {
                self.align = *r > 1;
                self.output_value(&Ty::vec(*b, *c), Some(&format!("{name}{}", index + u32::from(i))), &rows[i as usize], interp)?;
            }
            return Ok(());
        }
        if let Ty::Array(e, n) = ty {
            // Elements by consecutive semantic indices (SV_TessFactor[4]).
            let elements = self.parts(value)?;
            for i in 0..*n {
                self.align = true;
                self.output_value(e, Some(&format!("{name}{}", index + i)), &elements[i as usize], interp)?;
            }
            return Ok(());
        }
        if !ty.is_vector_like() {
            return err(format!("an output of type {}", ty.name()));
        }
        if self.stage == Stage::Hull && self.tess.fork {
            // A patch constant: a tessellation factor or the program's.
            let b = ty.base().unwrap_or(B::Float);
            let system_value = tess_factor_name(&upper, self.tess.domain, index)?.unwrap_or(0);
            if system_value != 0 && (ty.comps() != 1 || b != B::Float) {
                return err(format!("'{name}' must be a float or an array of them"));
            }
            let align = core::mem::take(&mut self.align) || system_value == TRI_INSIDE;
            let (register, m) = self.packer.place(ty.comps(), align);
            self.outputs.push(Io { semantic: name, index, system_value, base: b, comps: ty.comps(), register, mask: m, interpolation: 0, stream: 0 });
            let to = masked_reg(ty.clone(), file::OUTPUT, register, m);
            return self.store(&to, value);
        }
        let b = ty.base().unwrap_or(B::Float);
        if self.stage == Stage::Pixel && upper == "SV_DEPTH" {
            self.writes_depth = true;
            let to = Val::reg(FLOAT, file::OUTPUT_DEPTH, [0, 0]);
            let v = self.coerce(value, &FLOAT)?;
            return self.store(&to, &v);
        }
        let (system_value, register) = match upper.as_str() {
            "SV_POSITION" => (1, self.outputs.len() as u32),
            "SV_TARGET" | "COLOR" if self.stage == Stage::Pixel => (64, index),
            "SV_CLIPDISTANCE" => (2, self.outputs.len() as u32),
            "SV_CULLDISTANCE" => (3, self.outputs.len() as u32),
            _ => (0, self.outputs.len() as u32),
        };
        let name = if self.stage == Stage::Pixel && upper == "COLOR" { "SV_Target".to_string() } else { name };
        let register = if self.stage == Stage::Pixel && system_value == 64 { register } else { self.outputs.len() as u32 };
        self.outputs.push(Io { semantic: name, index, system_value, base: b, comps: ty.comps(), register, mask: mask(ty.comps()), interpolation: interp, stream: 0 });
        let to = Val::reg(ty.clone(), file::OUTPUT, [register, 0]);
        self.store(&to, value)
    }
}

/// A tessellation factor's system value in a signature (D3D_NAME): quad
/// edges 11 and insides 12, triangle edges 13 and inside 14, an
/// isoline's detail 15 and density 16 (its factors are density, then
/// detail); with how many of them the domain has.
fn tess_factor_name(semantic: &str, domain: u32, index: u32) -> R<Option<u32>> {
    let (name, count) = match (semantic, domain) {
        ("SV_TESSFACTOR", 3) => (11, 4),
        ("SV_INSIDETESSFACTOR", 3) => (12, 2),
        ("SV_TESSFACTOR", 2) => (13, 3),
        ("SV_INSIDETESSFACTOR", 2) => (14, 1),
        ("SV_TESSFACTOR", 1) => (if index == 0 { 16 } else { 15 }, 2),
        ("SV_TESSFACTOR" | "SV_INSIDETESSFACTOR", _) => return err(format!("X4516: {semantic} does not belong to this domain")),
        _ => return Ok(None),
    };
    if index >= count {
        return err(format!("X4516: {semantic}{index}: the domain has {count}"));
    }
    Ok(Some(name))
}

/// A triangle's inside factor (D3D_NAME_FINAL_TRI_INSIDE_TESSFACTOR):
/// placed as if it were an array of one, at .x of a register of its own.
const TRI_INSIDE: u32 = 14;

/// D3D10_SB_INTERPOLATION_MODE asked for by modifiers (0: default).
fn interpolation(m: &Modifiers) -> u32 {
    let has = |w: &str| m.interpolation.iter().any(|x| x == w);
    if has("nointerpolation") {
        1
    } else if has("noperspective") {
        if has("sample") {
            7
        } else if has("centroid") {
            5
        } else {
            4
        }
    } else if has("sample") {
        6
    } else if has("centroid") {
        3
    } else if has("linear") {
        2
    } else {
        0
    }
}
