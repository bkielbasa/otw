//! `D3DReflect` (#193): ID3D11ShaderReflection over what
//! `d3dcompiler::reflect` reads from a DXBC container, with its parts,
//! ID3D11ShaderReflectionConstantBuffer, ...Variable and ...Type.
//!
//! As on Windows, only the reflection is a COM object; its parts have no
//! IUnknown, are made with it (each once, so a part asked for twice is
//! the same pointer) and go when it is released. A part asked for by an
//! index or name that is not there is an "invalid" one, whose GetDesc
//! fails with E_FAIL and whose children are invalid ones too: programs
//! call `GetConstantBufferByName("x")->GetDesc(&d)` without checking the
//! pointer. The names the descriptions point at are in the program's
//! heap and live as long as the reflection.

use super::*;
use crate::win32::d3dcompiler::reflect::{self, stat, Reflection, VarType};

/// A reflection: what was read, and where its strings and parts are.
#[derive(Debug)]
pub(super) struct Reflected {
    r: Reflection,
    creator: u32,
    buffers: Vec<(String, u32)>,
    /// Every buffer's variables, for GetVariableByName.
    variables: Vec<(String, u32)>,
    binding_names: Vec<u32>,
    input_names: Vec<u32>,
    output_names: Vec<u32>,
    patch_names: Vec<u32>,
    null_buffer: u32,
    null_variable: u32,
    /// The parts (removed with it) and the memory it took.
    parts: Vec<u32>,
    owned: Vec<u32>,
}

#[derive(Debug)]
pub(super) struct BufferPart {
    valid: bool,
    name: u32,
    kind: u32,
    size: u32,
    flags: u32,
    variables: Vec<(String, u32)>,
    null_variable: u32,
}

#[derive(Debug)]
pub(super) struct VariablePart {
    valid: bool,
    name: u32,
    offset: u32,
    size: u32,
    flags: u32,
    default: u32,
    texture: (u32, u32),
    sampler: (u32, u32),
    ty: u32,
    buffer: u32,
    /// In a buffer of interface pointers ($ThisPointer): its slots are
    /// `offset..offset + size`.
    interface: bool,
}

#[derive(Debug)]
pub(super) struct TypePart {
    valid: bool,
    ty: VarType,
    /// Offset in the struct it is a member of (0 at the top).
    offset: u32,
    name: u32,
    /// Members: name, its string, its type part.
    members: Vec<(String, u32, u32)>,
    /// An interface pointer's interface, a class's base class (parts, or
    /// 0) and the interfaces the class implements.
    subtype: u32,
    base: u32,
    interfaces: Vec<u32>,
    null_type: u32,
}

/// Makes a reflection's strings and parts.
struct Builder<'a> {
    ctx: &'a ApiContext,
    strings: HashMap<String, u32>,
    parts: Vec<u32>,
    owned: Vec<u32>,
}

impl Builder<'_> {
    fn bytes(&mut self, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
        let va = self.ctx.shared.borrow_mut().heap.alloc((bytes.len() as u32).max(1)).unwrap_or(0);
        if va != 0 {
            let _ = memory.write_bytes(va, bytes);
            self.owned.push(va);
        }
        va
    }

    fn string(&mut self, memory: &mut dyn GuestMemory, s: &str) -> u32 {
        if let Some(&va) = self.strings.get(s) {
            return va;
        }
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        let va = self.bytes(memory, &bytes);
        self.strings.insert(s.to_owned(), va);
        va
    }

    fn part(&mut self, memory: &mut dyn GuestMemory, object: Object) -> u32 {
        let va = new_object(self.ctx, memory, object);
        self.parts.push(va);
        va
    }

    /// A part made before what it holds is known, filled in later.
    fn fill(&self, va: u32, object: Object) {
        if let Some((o, _)) = self.ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&va) {
            *o = object;
        }
    }

    fn ty(&mut self, memory: &mut dyn GuestMemory, ty: &VarType, offset: u32, null_type: u32) -> u32 {
        let mut members = Vec::new();
        for (name, at, member) in &ty.members {
            let part = self.ty(memory, member, *at, null_type);
            let name_va = self.string(memory, name);
            members.push((name.clone(), name_va, part));
        }
        let name = match &ty.name {
            Some(n) => self.string(memory, n),
            None => 0,
        };
        // Each its own part, as on Windows (a class's interface asked for
        // through two classes is two parts).
        let subtype = ty.subtype.as_ref().map_or(0, |t| self.ty(memory, t, 0, null_type));
        let base = ty.base.as_ref().map_or(0, |t| self.ty(memory, t, 0, null_type));
        let interfaces = ty.interfaces.iter().map(|t| self.ty(memory, t, 0, null_type)).collect();
        let part = TypePart { valid: true, ty: ty.clone(), offset, name, members, subtype, base, interfaces, null_type };
        self.part(memory, Object::ReflectionType(Arc::new(part)))
    }
}

fn null_type_part(null_type: u32) -> TypePart {
    TypePart { valid: false, ty: VarType::default(), offset: 0, name: 0, members: Vec::new(), subtype: 0, base: 0, interfaces: Vec::new(), null_type }
}

fn null_buffer_part(null_variable: u32) -> BufferPart {
    BufferPart { valid: false, name: 0, kind: 0, size: 0, flags: 0, variables: Vec::new(), null_variable }
}

fn null_variable_part(ty: u32, buffer: u32) -> VariablePart {
    VariablePart { valid: false, name: 0, offset: 0, size: 0, flags: 0, default: 0, texture: (0, 0), sampler: (0, 0), ty, buffer, interface: false }
}

/// A new ID3D11ShaderReflection of `r` (one reference).
pub(super) fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, r: Reflection) -> u32 {
    let mut b = Builder { ctx, strings: HashMap::new(), parts: Vec::new(), owned: Vec::new() };
    // The invalid parts, each its own children.
    let null_type = b.part(memory, Object::ReflectionType(Arc::new(null_type_part(0))));
    let null_buffer = b.part(memory, Object::ReflectionBuffer(Arc::new(null_buffer_part(0))));
    let null_variable = b.part(memory, Object::ReflectionVariable(Arc::new(null_variable_part(0, 0))));
    b.fill(null_type, Object::ReflectionType(Arc::new(null_type_part(null_type))));
    b.fill(null_variable, Object::ReflectionVariable(Arc::new(null_variable_part(null_type, null_buffer))));
    b.fill(null_buffer, Object::ReflectionBuffer(Arc::new(null_buffer_part(null_variable))));
    let mut buffers = Vec::new();
    let mut all_variables = Vec::new();
    for cb in &r.cbuffers {
        let buffer = b.part(memory, Object::ReflectionBuffer(Arc::new(null_buffer_part(null_variable))));
        let mut variables = Vec::new();
        for v in &cb.variables {
            let ty = b.ty(memory, &v.ty, 0, null_type);
            let name = b.string(memory, &v.name);
            let default = match &v.default {
                Some(d) => b.bytes(memory, d),
                None => 0,
            };
            let part = VariablePart {
                valid: true,
                name,
                offset: v.offset,
                size: v.size,
                flags: v.flags,
                default,
                texture: v.texture,
                sampler: v.sampler,
                ty,
                buffer,
                interface: cb.kind == 2,
            };
            let va = b.part(memory, Object::ReflectionVariable(Arc::new(part)));
            variables.push((v.name.clone(), va));
        }
        all_variables.extend(variables.iter().cloned());
        let name = b.string(memory, &cb.name);
        b.fill(
            buffer,
            Object::ReflectionBuffer(Arc::new(BufferPart { valid: true, name, kind: cb.kind, size: cb.size, flags: cb.flags, variables, null_variable })),
        );
        buffers.push((cb.name.clone(), buffer));
    }
    let creator = b.string(memory, &r.creator);
    let binding_names = r.bindings.iter().map(|x| b.string(memory, &x.name)).collect();
    let input_names = r.inputs.iter().map(|x| b.string(memory, &x.name)).collect();
    let output_names = r.outputs.iter().map(|x| b.string(memory, &x.name)).collect();
    let patch_names = r.patch.iter().map(|x| b.string(memory, &x.name)).collect();
    let reflected = Reflected {
        r,
        creator,
        buffers,
        variables: all_variables,
        binding_names,
        input_names,
        output_names,
        patch_names,
        null_buffer,
        null_variable,
        parts: b.parts,
        owned: b.owned,
    };
    new_object(ctx, memory, Object::ShaderReflection(Arc::new(reflected)))
}

/// What a released reflection leaves: its parts (to remove) and the
/// memory to free.
pub(super) fn leftovers(r: &Reflected) -> (Vec<u32>, Vec<u32>) {
    (r.parts.clone(), r.owned.clone())
}

/// D3DReflect(code, size, iid, &reflection): the code, the IID and the
/// out at whole addresses (a 64-bit program's may be above 4 GiB, #2028).
pub(super) fn d3d_reflect(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u64, size: u32, iid: u64, out: u64) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    put_ptr_at(memory, out, 0);
    let bytes = bytes_at(memory, code, size as usize);
    let r = match reflect::reflect(&bytes) {
        Ok(r) => r,
        Err(e) => {
            if trace() {
                eprintln!("[d3d] D3DReflect: {e}");
            }
            return E_INVALIDARG;
        }
    };
    let va = create(ctx, memory, r);
    let hr = query_at(ctx, memory, va, iid, out);
    release(ctx, va);
    hr
}

/// A structure being written with the program's pointer size.
struct Desc {
    b: Vec<u8>,
    ptr: u32,
}

impl Desc {
    fn new(memory: &dyn GuestMemory) -> Desc {
        Desc { b: Vec::new(), ptr: ptr(memory) }
    }

    fn u32(mut self, v: u32) -> Desc {
        self.b.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn ptr(mut self, v: u32) -> Desc {
        while self.b.len() % self.ptr as usize != 0 {
            self.b.push(0);
        }
        self.b.extend_from_slice(&u64::from(v).to_le_bytes()[..self.ptr as usize]);
        self
    }

    fn u8(mut self, v: u8) -> Desc {
        self.b.push(v);
        self
    }

    fn align4(mut self) -> Desc {
        while self.b.len() % 4 != 0 {
            self.b.push(0);
        }
        self
    }

    fn write(self, memory: &mut dyn GuestMemory, at: u32) -> u64 {
        if at == 0 {
            return E_INVALIDARG;
        }
        let _ = memory.write_bytes(at, &self.b);
        S_OK
    }
}

fn arg(a: &[u64], i: usize) -> u32 {
    a.get(i).copied().unwrap_or(0) as u32
}

/// D3D_NAME of a signature element as GetXParameterDesc reports it:
/// outputs of a pixel shader by their names (stored as 0).
fn system_value(e: &crate::win32::d3d11::dxbc::SignatureElement) -> u32 {
    if e.system_value != 0 {
        return e.system_value;
    }
    match e.name.to_ascii_uppercase().as_str() {
        "SV_TARGET" => 64,
        "SV_DEPTH" => 65,
        "SV_COVERAGE" => 66,
        "SV_DEPTHGREATEREQUAL" => 67,
        "SV_DEPTHLESSEQUAL" => 68,
        _ => 0,
    }
}

fn find(list: &[(String, u32)], name: &str) -> Option<u32> {
    list.iter().find(|(n, _)| n == name).map(|(_, va)| *va)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, method: &str, this: u32, a: &[u64]) -> u64 {
    let Some(o) = object(ctx, this) else { return E_FAIL };
    match (kind, o) {
        (Kind::ShaderReflection, Object::ShaderReflection(x)) => shader(memory, &x, method, a),
        (Kind::ReflectionBuffer, Object::ReflectionBuffer(p)) => match method {
            "GetDesc" if !p.valid => E_FAIL,
            "GetDesc" => Desc::new(memory).ptr(p.name).u32(p.kind).u32(p.variables.len() as u32).u32(p.size).u32(p.flags).write(memory, arg(a, 1)),
            "GetVariableByIndex" => u64::from(p.variables.get(arg(a, 1) as usize).map_or(p.null_variable, |v| v.1)),
            "GetVariableByName" => {
                let name = cstr(memory, arg(a, 1));
                u64::from(find(&p.variables, &name).unwrap_or(p.null_variable))
            }
            _ => E_NOTIMPL,
        },
        (Kind::ReflectionVariable, Object::ReflectionVariable(p)) => match method {
            "GetDesc" if !p.valid => E_FAIL,
            "GetDesc" => Desc::new(memory)
                .ptr(p.name)
                .u32(p.offset)
                .u32(p.size)
                .u32(p.flags)
                .ptr(p.default)
                .u32(p.texture.0)
                .u32(p.texture.1)
                .u32(p.sampler.0)
                .u32(p.sampler.1)
                .write(memory, arg(a, 1)),
            "GetType" => u64::from(p.ty),
            "GetBuffer" => u64::from(p.buffer),
            // An interface pointer's slots (an array's elements each
            // have one); u32::MAX past them or for anything else, as on
            // Windows.
            "GetInterfaceSlot" => {
                let i = arg(a, 1);
                u64::from(if p.valid && p.interface && i < p.size { p.offset + i } else { u32::MAX })
            }
            _ => E_NOTIMPL,
        },
        (Kind::ReflectionType, Object::ReflectionType(p)) => {
            let other = |ctx: &ApiContext, va: u32| match object(ctx, va) {
                Some(Object::ReflectionType(q)) => Some(q),
                _ => None,
            };
            match method {
                "GetDesc" if !p.valid => E_FAIL,
                "GetDesc" => {
                    let t = &p.ty;
                    Desc::new(memory)
                        .u32(u32::from(t.class))
                        .u32(u32::from(t.kind))
                        .u32(u32::from(t.rows))
                        .u32(u32::from(t.columns))
                        .u32(u32::from(t.elements))
                        .u32(t.members.len() as u32)
                        .u32(p.offset)
                        .ptr(p.name)
                        .write(memory, arg(a, 1))
                }
                "GetMemberTypeByIndex" => u64::from(p.members.get(arg(a, 1) as usize).map_or(p.null_type, |m| m.2)),
                "GetMemberTypeByName" => {
                    let name = cstr(memory, arg(a, 1));
                    u64::from(p.members.iter().find(|m| m.0 == name).map_or(p.null_type, |m| m.2))
                }
                "GetMemberTypeName" => u64::from(p.members.get(arg(a, 1) as usize).map_or(0, |m| m.1)),
                "IsEqual" | "IsOfType" => match other(ctx, arg(a, 1)) {
                    Some(q) if p.valid && q.valid && q.ty == p.ty => S_OK,
                    _ => S_FALSE,
                },
                // NULL without one.
                "GetSubType" => u64::from(p.subtype),
                "GetBaseClass" => u64::from(p.base),
                "GetNumInterfaces" => p.interfaces.len() as u64,
                // An invalid part past the end.
                "GetInterfaceByIndex" => u64::from(p.interfaces.get(arg(a, 1) as usize).copied().unwrap_or(p.null_type)),
                // S_OK when this class or a base class of it implements
                // the interface (an interface class, not a pointer to
                // one), as on Windows.
                "ImplementsInterface" => match other(ctx, arg(a, 1)) {
                    Some(q) if p.valid && q.valid && q.ty.class == 6 && implements(&p.ty, &q.ty) => S_OK,
                    _ => S_FALSE,
                },
                _ => E_NOTIMPL,
            }
        }
        _ => E_FAIL,
    }
}

/// Whether the class `t` (or a base class of it) implements `interface`.
fn implements(t: &VarType, interface: &VarType) -> bool {
    t.interfaces.iter().any(|i| i == interface) || t.base.as_deref().is_some_and(|b| implements(b, interface))
}

fn shader(memory: &mut dyn GuestMemory, x: &Reflected, method: &str, a: &[u64]) -> u64 {
    let r = &x.r;
    let signature = |memory: &mut dyn GuestMemory, list: &[crate::win32::d3d11::dxbc::SignatureElement], names: &[u32]| {
        let Some(e) = list.get(arg(a, 1) as usize) else { return E_INVALIDARG };
        Desc::new(memory)
            .ptr(names[arg(a, 1) as usize])
            .u32(e.semantic_index)
            .u32(e.register)
            .u32(system_value(e))
            .u32(e.component_type)
            .u8(e.mask)
            .u8(e.used_mask)
            .align4()
            .u32(e.stream)
            .u32(0)
            .write(memory, arg(a, 2))
    };
    let binding = |memory: &mut dyn GuestMemory, index: Option<usize>, at: u32| {
        let Some(i) = index.filter(|&i| i < r.bindings.len()) else { return E_INVALIDARG };
        let b = &r.bindings[i];
        Desc::new(memory)
            .ptr(x.binding_names[i])
            .u32(b.input_type)
            .u32(b.bind_point)
            .u32(b.bind_count)
            .u32(b.flags)
            .u32(b.return_type)
            .u32(b.dimension)
            .u32(b.samples)
            .write(memory, at)
    };
    match method {
        "GetDesc" => {
            let input_primitive = if r.stage == crate::win32::d3d11::dxbc::Stage::Geometry { r.gs_input_primitive } else { r.stat(23) };
            let mut d = Desc::new(memory).u32(r.version_token()).ptr(x.creator).u32(r.flags);
            for v in [
                r.cbuffers.len() as u32,
                r.bindings.len() as u32,
                r.inputs.len() as u32,
                r.outputs.len() as u32,
                r.stat(stat::INSTRUCTIONS),
                r.stat(stat::TEMP_REGISTERS),
                r.stat(stat::TEMP_ARRAYS),
                r.stat(stat::DEFS),
                r.stat(stat::DCLS),
                r.stat(stat::TEXTURE_NORMAL),
                r.stat(stat::TEXTURE_LOAD),
                r.stat(stat::TEXTURE_COMP),
                r.stat(stat::TEXTURE_BIAS),
                r.stat(stat::TEXTURE_GRADIENT),
                r.stat(stat::FLOAT),
                r.stat(stat::INT),
                r.stat(stat::UINT),
                r.stat(stat::STATIC_FLOW),
                r.stat(stat::DYNAMIC_FLOW),
                r.stat(stat::MACRO),
                r.stat(stat::ARRAY),
                r.stat(stat::CUT),
                r.stat(stat::EMIT),
                r.gs_output_topology,
                r.gs_max_output_vertices,
                input_primitive,
                r.patch.len() as u32,
                r.gs_instances,
                r.control_points,
                r.hs_output_primitive,
                r.hs_partitioning,
                r.tessellator_domain,
                r.stat(stat::BARRIER),
                r.stat(stat::INTERLOCKED),
                r.stat(stat::TEXTURE_STORE),
            ] {
                d = d.u32(v);
            }
            d.write(memory, arg(a, 1))
        }
        "GetConstantBufferByIndex" => u64::from(x.buffers.get(arg(a, 1) as usize).map_or(x.null_buffer, |b| b.1)),
        "GetConstantBufferByName" => {
            let name = cstr(memory, arg(a, 1));
            u64::from(find(&x.buffers, &name).unwrap_or(x.null_buffer))
        }
        "GetVariableByName" => {
            let name = cstr(memory, arg(a, 1));
            u64::from(find(&x.variables, &name).unwrap_or(x.null_variable))
        }
        "GetResourceBindingDesc" => binding(memory, Some(arg(a, 1) as usize), arg(a, 2)),
        "GetResourceBindingDescByName" => {
            let name = cstr(memory, arg(a, 1));
            binding(memory, r.bindings.iter().position(|b| b.name == name), arg(a, 2))
        }
        "GetInputParameterDesc" => signature(memory, &r.inputs, &x.input_names),
        "GetOutputParameterDesc" => signature(memory, &r.outputs, &x.output_names),
        "GetPatchConstantParameterDesc" => signature(memory, &r.patch, &x.patch_names),
        "GetMovInstructionCount" => u64::from(r.stat(stat::MOV)),
        "GetMovcInstructionCount" => u64::from(r.stat(stat::MOVC)),
        "GetConversionInstructionCount" => u64::from(r.stat(stat::CONVERSION)),
        "GetBitwiseInstructionCount" => u64::from(r.stat(stat::BITWISE)),
        // A UINT64: the whole of it in the result.
        "GetRequiresFlags" => r.requires,
        "GetGSInputPrimitive" => u64::from(r.gs_input_primitive),
        "IsSampleFrequencyShader" => u64::from(r.stat(stat::SAMPLE_FREQUENCY) != 0),
        "GetNumInterfaceSlots" => u64::from(r.interface_slots),
        "GetMinFeatureLevel" => {
            let level = match r.version {
                (5, _) => 0xB000,
                (4, 1) => 0xA100,
                _ => 0xA000,
            };
            let at = arg(a, 1);
            if at == 0 {
                return E_INVALIDARG;
            }
            let _ = memory.write_u32(at, level);
            S_OK
        }
        "GetThreadGroupSize" => {
            for (k, v) in r.thread_group.iter().enumerate() {
                let at = arg(a, 1 + k);
                if at != 0 {
                    let _ = memory.write_u32(at, *v);
                }
            }
            u64::from(r.thread_group.iter().product::<u32>())
        }
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::nt6::testing::{x64, x86, Sparse};

    const CS_IMAGE: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/cs_image.dxbc");
    const VS_TRANSFORM: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/vs_transform.dxbc");
    const PS_RESOURCES: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/ps_resources.dxbc");

    fn hr(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        let out = super::super::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}"));
        out.wide.unwrap_or(u64::from(out.value))
    }

    /// D3DReflect of `code` with d3dcompiler_47's IID: the reflection.
    fn reflect(ctx: &ApiContext, m: &mut Sparse, code: &[u8]) -> u32 {
        let _ = m.write_bytes(0x10000, code);
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11SHADERREFLECTION));
        assert_eq!(hr(ctx, m, "D3DReflect", &[0x10000, code.len() as u64, 0x9000, 0x9100]), S_OK);
        get_ptr(m, 0x9100)
    }

    fn method(ctx: &ApiContext, m: &mut Sparse, kind: &str, name: &str, args: &[u64]) -> u64 {
        hr(ctx, m, &format!("D3D_{kind}_{name}"), args)
    }

    fn name(m: &mut Sparse, at: u32) -> String {
        cstr(m, at)
    }

    fn u32s(m: &mut Sparse, at: u32, n: usize) -> Vec<u32> {
        (0..n).map(|i| u32_at(m, at + 4 * i as u32)).collect()
    }

    #[test]
    fn the_shader_desc_counts_and_names_as_windows_lays_them_out() {
        let (ctx, mut m) = x64();
        let r = u64::from(reflect(&ctx, &mut m, VS_TRANSFORM));
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetDesc", &[r, 0x8000]), S_OK);
        // Version (vs_4_0), the creator at 8, then Flags, ConstantBuffers,
        // BoundResources, InputParameters, OutputParameters,
        // InstructionCount.
        assert_eq!(u32_at(&mut m, 0x8000), 0x10040);
        let creator = get_ptr(&mut m, 0x8008);
        assert_eq!(name(&mut m, creator), "vkd3d-shader 2.0");
        assert_eq!(u32s(&mut m, 0x8010, 6), [0, 1, 1, 2, 2, 37]);
        let mut level = 0;
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetMinFeatureLevel", &[r, 0x8200]), S_OK);
        level += u32_at(&mut m, 0x8200);
        assert_eq!(level, 0xA000);
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetMovInstructionCount", &[r]), 5);
    }

    #[test]
    fn constant_buffers_variables_and_types_by_index_and_name() {
        let (ctx, mut m) = x64();
        let r = u64::from(reflect(&ctx, &mut m, VS_TRANSFORM));
        let _ = m.write_bytes(0x9200, b"Transform\0");
        let cb = method(&ctx, &mut m, "ShaderReflection", "GetConstantBufferByName", &[r, 0x9200]);
        assert_eq!(cb, method(&ctx, &mut m, "ShaderReflection", "GetConstantBufferByIndex", &[r, 0]), "one part per buffer");
        assert_eq!(method(&ctx, &mut m, "ReflectionBuffer", "GetDesc", &[cb, 0x8000]), S_OK);
        let n = get_ptr(&mut m, 0x8000);
        assert_eq!(name(&mut m, n), "Transform");
        // Type, Variables, Size, uFlags after the name.
        assert_eq!(u32s(&mut m, 0x8008, 4), [0, 2, 80, 0]);
        let _ = m.write_bytes(0x9200, b"tint\0");
        let tint = method(&ctx, &mut m, "ReflectionBuffer", "GetVariableByName", &[cb, 0x9200]);
        assert_eq!(tint, method(&ctx, &mut m, "ShaderReflection", "GetVariableByName", &[r, 0x9200]));
        assert_eq!(method(&ctx, &mut m, "ReflectionVariable", "GetDesc", &[tint, 0x8000]), S_OK);
        let n = get_ptr(&mut m, 0x8000);
        assert_eq!(name(&mut m, n), "tint");
        // StartOffset, Size, uFlags; DefaultValue at 24; StartTexture...
        assert_eq!(u32s(&mut m, 0x8008, 3), [64, 16, 2]);
        assert_eq!(m.read_u64(0x8018).unwrap(), 0);
        assert_eq!(method(&ctx, &mut m, "ReflectionVariable", "GetBuffer", &[tint]), cb);
        let matrix = method(&ctx, &mut m, "ReflectionBuffer", "GetVariableByIndex", &[cb, 0]);
        let ty = method(&ctx, &mut m, "ReflectionVariable", "GetType", &[matrix]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "GetDesc", &[ty, 0x8000]), S_OK);
        // float4x4 by columns: class 3, float, 4 x 4, no elements, no
        // members, offset 0; no name (model 4).
        assert_eq!(u32s(&mut m, 0x8000, 7), [3, 3, 4, 4, 0, 0, 0]);
        assert_eq!(m.read_u64(0x8020).unwrap(), 0);
        let tint_ty = method(&ctx, &mut m, "ReflectionVariable", "GetType", &[tint]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "IsEqual", &[ty, tint_ty]), S_FALSE);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "IsEqual", &[ty, ty]), S_OK);
    }

    #[test]
    fn what_is_not_there_is_an_invalid_part_whose_desc_fails() {
        let (ctx, mut m) = x64();
        let r = u64::from(reflect(&ctx, &mut m, VS_TRANSFORM));
        let _ = m.write_bytes(0x9200, b"Nope\0");
        let cb = method(&ctx, &mut m, "ShaderReflection", "GetConstantBufferByName", &[r, 0x9200]);
        assert_ne!(cb, 0);
        assert_eq!(method(&ctx, &mut m, "ReflectionBuffer", "GetDesc", &[cb, 0x8000]), E_FAIL);
        assert_eq!(cb, method(&ctx, &mut m, "ShaderReflection", "GetConstantBufferByIndex", &[r, 7]));
        let v = method(&ctx, &mut m, "ReflectionBuffer", "GetVariableByIndex", &[cb, 0]);
        assert_eq!(method(&ctx, &mut m, "ReflectionVariable", "GetDesc", &[v, 0x8000]), E_FAIL);
        let t = method(&ctx, &mut m, "ReflectionVariable", "GetType", &[v]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "GetDesc", &[t, 0x8000]), E_FAIL);
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetResourceBindingDesc", &[r, 5, 0x8000]), E_INVALIDARG);
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetInputParameterDesc", &[r, 9, 0x8000]), E_INVALIDARG);
    }

    #[test]
    fn bindings_and_signatures() {
        let (ctx, mut m) = x64();
        let r = u64::from(reflect(&ctx, &mut m, PS_RESOURCES));
        let _ = m.write_bytes(0x9200, b"t0\0");
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetResourceBindingDescByName", &[r, 0x9200, 0x8000]), S_OK);
        let n = get_ptr(&mut m, 0x8000);
        assert_eq!(name(&mut m, n), "t0");
        // Type (texture), BindPoint, BindCount, uFlags, ReturnType
        // (float), Dimension (2D), NumSamples.
        assert_eq!(u32s(&mut m, 0x8008, 7), [2, 0, 1, 13, 5, 4, u32::MAX]);
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetResourceBindingDesc", &[r, 1, 0x8000]), S_OK);
        assert_eq!(u32s(&mut m, 0x8008, 2), [3, 1], "sc: a sampler at s1");
        // The input SV_Position (D3D_NAME_POSITION) and the output
        // SV_Target (stored as 0, reported as D3D_NAME_TARGET).
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetInputParameterDesc", &[r, 0, 0x8000]), S_OK);
        let n = get_ptr(&mut m, 0x8000);
        assert_eq!(name(&mut m, n), "SV_Position");
        assert_eq!(u32s(&mut m, 0x8008, 4), [0, 0, 1, 3]);
        assert_eq!(bytes(&mut m, 0x8018, 1)[0], 0xF);
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetOutputParameterDesc", &[r, 0, 0x8000]), S_OK);
        assert_eq!(u32_at(&mut m, 0x8010), 64);
    }

    #[test]
    fn a_compute_shaders_thread_group_and_structured_element() {
        let (ctx, mut m) = x64();
        let r = u64::from(reflect(&ctx, &mut m, CS_IMAGE));
        let _ = m.write_bytes(0x8300, &[0; 12]);
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetThreadGroupSize", &[r, 0x8300, 0x8304, 0x8308]), 64);
        assert_eq!(u32s(&mut m, 0x8300, 3), [8, 8, 1]);
        let _ = m.write_bytes(0x9200, b"counts\0");
        let cb = method(&ctx, &mut m, "ShaderReflection", "GetConstantBufferByName", &[r, 0x9200]);
        assert_eq!(method(&ctx, &mut m, "ReflectionBuffer", "GetDesc", &[cb, 0x8000]), S_OK);
        assert_eq!(u32s(&mut m, 0x8008, 3), [3, 1, 4], "D3D_CT_RESOURCE_BIND_INFO, one variable, 4 bytes");
        let element = method(&ctx, &mut m, "ReflectionBuffer", "GetVariableByIndex", &[cb, 0]);
        let ty = method(&ctx, &mut m, "ReflectionVariable", "GetType", &[element]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "GetDesc", &[ty, 0x8000]), S_OK);
        let n = get_ptr(&mut m, 0x8020);
        assert_eq!(name(&mut m, n), "uint");
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetMinFeatureLevel", &[r, 0x8200]), S_OK);
        assert_eq!(u32_at(&mut m, 0x8200), 0xB000);
    }

    #[test]
    fn struct_members_by_index_and_name() {
        use crate::win32::d3dcompiler::reflect::{CBuffer, Variable};
        let (ctx, mut m) = x64();
        let float = VarType { class: 0, kind: 3, rows: 1, columns: 1, name: Some("float".into()), ..VarType::default() };
        let s = VarType {
            class: 5,
            columns: 2,
            members: vec![("a".into(), 0, float.clone()), ("b".into(), 4, float)],
            name: Some("S".into()),
            ..VarType::default()
        };
        let r = Reflection {
            cbuffers: vec![CBuffer { name: "C".into(), size: 16, variables: vec![Variable { name: "s".into(), size: 8, ty: s, ..Variable::default() }], ..CBuffer::default() }],
            ..Reflection::default()
        };
        let r = u64::from(create(&ctx, &mut m, r));
        let _ = m.write_bytes(0x9200, b"s\0");
        let v = method(&ctx, &mut m, "ShaderReflection", "GetVariableByName", &[r, 0x9200]);
        let ty = method(&ctx, &mut m, "ReflectionVariable", "GetType", &[v]);
        let n = method(&ctx, &mut m, "ReflectionType", "GetMemberTypeName", &[ty, 1]) as u32;
        assert_eq!(name(&mut m, n), "b");
        let _ = m.write_bytes(0x9200, b"b\0");
        let b = method(&ctx, &mut m, "ReflectionType", "GetMemberTypeByName", &[ty, 0x9200]);
        assert_eq!(b, method(&ctx, &mut m, "ReflectionType", "GetMemberTypeByIndex", &[ty, 1]));
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "GetDesc", &[b, 0x8000]), S_OK);
        // The member's offset in the struct.
        assert_eq!(u32_at(&mut m, 0x8018), 4);
        let a = method(&ctx, &mut m, "ReflectionType", "GetMemberTypeByIndex", &[ty, 0]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "IsEqual", &[a, b]), S_OK);
    }

    #[test]
    fn a_shader_otw_compiled_reflects_its_bindings() {
        let (ctx, mut m) = x64();
        let source = "Texture2D t : register(t3); SamplerState s : register(s1); RWBuffer<uint> u : register(u2);
            cbuffer C : register(b0) { float4 tint; };
            [numthreads(8, 1, 1)] void main(uint3 id : SV_DispatchThreadID) { u[id.x] = (uint)(t.SampleLevel(s, tint.xy, 0).x * tint.z); }";
        let code = crate::win32::d3dcompiler::compile(source, &[], "main", "cs_5_0", 0).unwrap();
        let r = u64::from(reflect(&ctx, &mut m, &code));
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetDesc", &[r, 0x8000]), S_OK);
        let creator = get_ptr(&mut m, 0x8008);
        assert_eq!(name(&mut m, creator), "OTW HLSL compiler");
        // ConstantBuffers, BoundResources.
        assert_eq!(u32s(&mut m, 0x8014, 2), [1, 4]);
        for (n, ty, point) in [("t", 2, 3), ("s", 3, 1), ("u", 4, 2), ("C", 0, 0)] {
            let _ = m.write_bytes(0x9200, format!("{n}\0").as_bytes());
            assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetResourceBindingDescByName", &[r, 0x9200, 0x8000]), S_OK, "{n}");
            assert_eq!(u32s(&mut m, 0x8008, 2), [ty, point], "{n}");
        }
        let _ = m.write_bytes(0x9200, b"tint\0");
        let tint = method(&ctx, &mut m, "ShaderReflection", "GetVariableByName", &[r, 0x9200]);
        assert_eq!(method(&ctx, &mut m, "ReflectionVariable", "GetDesc", &[tint, 0x8000]), S_OK);
        assert_eq!(u32s(&mut m, 0x8008, 3), [0, 16, 2]);
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetThreadGroupSize", &[r, 0, 0, 0]), 8);
    }

    #[test]
    fn bitwise_counts_and_requirements_from_stat_and_sfi0() {
        let (ctx, mut m) = x64();
        // vkd3d's ps_int: two xors (shifts and countbits are not bitwise).
        let r = u64::from(reflect(&ctx, &mut m, include_bytes!("../../../../../otw-shader/src/dxbc/testdata/ps_int.dxbc")));
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetBitwiseInstructionCount", &[r]), 2);
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetRequiresFlags", &[r]), 0);
        // OTW's own: a vertex shader writing a UAV past the first eight
        // needs UAVs at every stage (4) and 64 UAVs (8).
        let source = "RWBuffer<uint> hits : register(u9); float4 main(uint id : SV_VertexID) : SV_Position { hits[id] = id & 1; return 0; }";
        let code = crate::win32::d3dcompiler::compile(source, &[], "main", "vs_5_0", 0).unwrap();
        let r = u64::from(reflect(&ctx, &mut m, &code));
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetRequiresFlags", &[r]), 12);
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetBitwiseInstructionCount", &[r]), 1);
    }

    /// What scripts/windows-oracle/reflect.cpp prints of a shader, made
    /// the same way through OTW's D3DReflect: the same calls in the same
    /// order (#418).
    fn reflect_cpp(code: &[u8]) -> String {
        use core::fmt::Write;
        let (ctx, mut m) = x64();
        let r = u64::from(reflect(&ctx, &mut m, code));
        let mut o = String::new();
        let mut seen: Vec<u64> = Vec::new();
        let ctx = &ctx;
        let m = &mut m;
        let s = |m: &mut Sparse, at: u32| -> String {
            let va = get_ptr(m, at);
            if va == 0 { "(no name)".into() } else { name(m, va) }
        };
        // GetDesc of a type part into 0xA000: (class, kind, rows,
        // columns, elements, members, offset, name), or None.
        let desc = |m: &mut Sparse, t: u64| -> Option<([u32; 7], String)> {
            if t == 0 || method(ctx, m, "ReflectionType", "GetDesc", &[t, 0xA000]) != S_OK {
                return None;
            }
            let v = u32s(m, 0xA000, 7);
            Some(([v[0], v[1], v[2], v[3], v[4], v[5], v[6]], s(m, 0xA020)))
        };
        let type_name = |m: &mut Sparse, t: u64| -> String {
            if t == 0 {
                return "(null)".into();
            }
            desc(m, t).map_or("(invalid)".into(), |d| d.1)
        };
        fn ty(o: &mut String, seen: &mut Vec<u64>, m: &mut Sparse, t: u64, depth: usize, f: &dyn Fn(&mut Sparse, u64, &str, &[u64]) -> u64, desc: &dyn Fn(&mut Sparse, u64) -> Option<([u32; 7], String)>, type_name: &dyn Fn(&mut Sparse, u64) -> String) {
            let pad = " ".repeat(depth * 2);
            let Some((d, n)) = desc(m, t) else {
                let _ = writeln!(o, "{pad}type: GetDesc 0x{:08x}", E_FAIL as u32);
                return;
            };
            if !seen.contains(&t) {
                seen.push(t);
            }
            let _ = writeln!(o, "{pad}type {n}: class {} kind {} rows {} columns {} elements {} members {} offset {}", d[0], d[1], d[2], d[3], d[4], d[5], d[6]);
            let count = f(m, t, "GetNumInterfaces", &[]);
            let _ = write!(o, "{pad}  interfaces {count}:");
            for i in 0..count {
                let it = f(m, t, "GetInterfaceByIndex", &[i]);
                let _ = write!(o, " {}", type_name(m, it));
            }
            let past = f(m, t, "GetInterfaceByIndex", &[count]);
            let _ = writeln!(o, "\n{pad}  interface[{count}] (past the end): {}", type_name(m, past));
            let base = f(m, t, "GetBaseClass", &[]);
            let _ = writeln!(o, "{pad}  base class: {}", type_name(m, base));
            let sub = f(m, t, "GetSubType", &[]);
            let _ = writeln!(o, "{pad}  subtype: {}", type_name(m, sub));
            for i in 0..u64::from(d[5]) {
                let member = f(m, t, "GetMemberTypeName", &[i]);
                let member = if member == 0 { "(null)".into() } else { name(m, member as u32) };
                let _ = writeln!(o, "{pad}  member {i} {member}:");
                let mt = f(m, t, "GetMemberTypeByIndex", &[i]);
                ty(o, seen, m, mt, depth + 2, f, desc, type_name);
            }
            if base != 0 && depth < 8 {
                let _ = writeln!(o, "{pad}  base class in full:");
                ty(o, seen, m, base, depth + 2, f, desc, type_name);
            }
            for i in 0..count {
                if depth >= 8 {
                    break;
                }
                let _ = writeln!(o, "{pad}  interface {i} in full:");
                let it = f(m, t, "GetInterfaceByIndex", &[i]);
                ty(o, seen, m, it, depth + 2, f, desc, type_name);
            }
        }
        let f = |m: &mut Sparse, t: u64, name: &str, args: &[u64]| {
            let mut all = vec![t];
            all.extend_from_slice(args);
            method(ctx, m, "ReflectionType", name, &all)
        };
        let _ = writeln!(o, "D3DReflect 0x00000000");
        assert_eq!(method(ctx, m, "ShaderReflection", "GetDesc", &[r, 0x8000]), S_OK);
        let v = u32s(m, 0x8010, 7);
        let (version, creator) = (u32_at(m, 0x8000), s(m, 0x8008));
        let _ = writeln!(
            o,
            "version 0x{version:x} creator \"{creator}\" flags 0x{:x} cbuffers {} bound {} inputs {} outputs {} instructions {} temps {}",
            v[0], v[1], v[2], v[3], v[4], v[5], v[6]
        );
        let _ = writeln!(o, "interface slots {}", method(ctx, m, "ShaderReflection", "GetNumInterfaceSlots", &[r]));
        for i in 0..u64::from(v[2]) {
            method(ctx, m, "ShaderReflection", "GetResourceBindingDesc", &[r, i, 0x8000]);
            let b = u32s(m, 0x8008, 7);
            let n = s(m, 0x8000);
            let _ = writeln!(o, "binding {i} {n}: type {} point {} count {} flags 0x{:x} return {} dimension {} samples {}", b[0], b[1], b[2], b[3], b[4], b[5], b[6]);
        }
        for i in 0..u64::from(v[1]) {
            let cb = method(ctx, m, "ShaderReflection", "GetConstantBufferByIndex", &[r, i]);
            method(ctx, m, "ReflectionBuffer", "GetDesc", &[cb, 0x8000]);
            let b = u32s(m, 0x8008, 4);
            let n = s(m, 0x8000);
            let _ = writeln!(o, "cbuffer {i} {n}: type {} variables {} size {} flags 0x{:x}", b[0], b[1], b[2], b[3]);
            for k in 0..u64::from(b[1]) {
                let var = method(ctx, m, "ReflectionBuffer", "GetVariableByIndex", &[cb, k]);
                method(ctx, m, "ReflectionVariable", "GetDesc", &[var, 0x8000]);
                let d = u32s(m, 0x8008, 3);
                let t = u32s(m, 0x8020, 4);
                let n = s(m, 0x8000);
                let default = if m.read_u64(0x8018).unwrap() != 0 { "yes" } else { "no" };
                let _ = writeln!(
                    o,
                    "  variable {k} {n}: offset {} size {} flags 0x{:x} default {default} texture {}+{} sampler {}+{}",
                    d[0], d[1], d[2], t[0] as i32, t[1], t[2] as i32, t[3]
                );
                let slot = |m: &mut Sparse, i: u64| method(ctx, m, "ReflectionVariable", "GetInterfaceSlot", &[var, i]) as u32 as i32;
                let (s0, s1, s2) = (slot(m, 0), slot(m, 1), slot(m, 2));
                let _ = writeln!(o, "    interface slot(0) {s0} slot(1) {s1} slot(2) {s2}");
                let t = method(ctx, m, "ReflectionVariable", "GetType", &[var]);
                ty(&mut o, &mut seen, m, t, 2, &f, &desc, &type_name);
            }
        }
        let _ = writeln!(o, "implements (row type implements column interface):");
        for &a in &seen {
            for &b in &seen {
                let (da, db) = (desc(m, a).unwrap(), desc(m, b).unwrap());
                if db.0[0] != 6 && db.0[0] != 7 {
                    continue;
                }
                let h = method(ctx, m, "ReflectionType", "ImplementsInterface", &[a, b]);
                let of = method(ctx, m, "ReflectionType", "IsOfType", &[a, b]);
                let _ = writeln!(o, "  {} / {}: implements 0x{h:08x} of type 0x{of:08x}", da.1, db.1);
            }
        }
        o
    }

    #[test]
    fn d3dreflect_of_fxcs_interfaces_and_classes_says_what_windows_says() {
        // fxc's output of our own HLSL and what D3DReflect said of it, both
        // on Windows (scripts/windows-oracle, testdata/fxc): interface
        // pointers in $ThisPointer with their slots, classes with their
        // interfaces and base classes, ImplementsInterface.
        for (name, code, windows) in [
            ("iface_light", &include_bytes!("../../../../../otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/iface_light.dxbc")[..], include_str!("../../../../../otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/iface_light.reflect.txt")),
            ("iface_array", &include_bytes!("../../../../../otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/iface_array.dxbc")[..], include_str!("../../../../../otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/iface_array.reflect.txt")),
            ("iface_multi", &include_bytes!("../../../../../otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/iface_multi.dxbc")[..], include_str!("../../../../../otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/iface_multi.reflect.txt")),
            ("iface_unused", &include_bytes!("../../../../../otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/iface_unused.dxbc")[..], include_str!("../../../../../otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/iface_unused.reflect.txt")),
        ] {
            let ours = reflect_cpp(code);
            if ours != windows {
                let first = ours.lines().zip(windows.lines()).position(|(a, b)| a != b).unwrap_or(0);
                panic!("{name}: line {}: ours {:?}, Windows {:?}\n{ours}", first + 1, ours.lines().nth(first), windows.lines().nth(first));
            }
        }
    }

    #[test]
    fn an_interface_variables_slots_and_a_classs_interfaces() {
        let (ctx, mut m) = x64();
        let code = include_bytes!("../../../../../otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/iface_array.dxbc");
        let r = u64::from(reflect(&ctx, &mut m, code));
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetNumInterfaceSlots", &[r]), 4);
        // ILight g_lights[3] takes slots 0 to 2, IMaterial g_material 3.
        let _ = m.write_bytes(0x9200, b"g_lights\0");
        let lights = method(&ctx, &mut m, "ShaderReflection", "GetVariableByName", &[r, 0x9200]);
        let slots: Vec<u64> = (0..4).map(|i| method(&ctx, &mut m, "ReflectionVariable", "GetInterfaceSlot", &[lights, i])).collect();
        assert_eq!(slots, [0, 1, 2, u64::from(u32::MAX)]);
        // Its type: an interface pointer (class 7, kind 37) whose subtype
        // is the interface class (6) ILight.
        let ty = method(&ctx, &mut m, "ReflectionVariable", "GetType", &[lights]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "GetDesc", &[ty, 0x8000]), S_OK);
        assert_eq!(u32s(&mut m, 0x8000, 5), [7, 37, 1, 4, 3]);
        let sub = method(&ctx, &mut m, "ReflectionType", "GetSubType", &[ty]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "GetDesc", &[sub, 0x8000]), S_OK);
        assert_eq!(u32_at(&mut m, 0x8000), 6);
        // Spot derives from Directional, which implements ILight: Spot
        // lists no interface of its own but implements ILight.
        let _ = m.write_bytes(0x9200, b"g_spot\0");
        let spot = method(&ctx, &mut m, "ShaderReflection", "GetVariableByName", &[r, 0x9200]);
        let spot = method(&ctx, &mut m, "ReflectionVariable", "GetType", &[spot]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "GetNumInterfaces", &[spot]), 0);
        let base = method(&ctx, &mut m, "ReflectionType", "GetBaseClass", &[spot]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "GetNumInterfaces", &[base]), 1);
        let ilight = method(&ctx, &mut m, "ReflectionType", "GetInterfaceByIndex", &[base, 0]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "ImplementsInterface", &[spot, ilight]), S_OK);
        // Not the pointer type, and an interface does not implement itself.
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "ImplementsInterface", &[spot, ty]), S_FALSE);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "ImplementsInterface", &[ilight, ilight]), S_FALSE);
        // A plain variable has no slot, a type no base class or subtype.
        let _ = m.write_bytes(0x9200, b"g_dir\0");
        let dir = method(&ctx, &mut m, "ShaderReflection", "GetVariableByName", &[r, 0x9200]);
        assert_eq!(method(&ctx, &mut m, "ReflectionVariable", "GetInterfaceSlot", &[dir, 0]), u64::from(u32::MAX));
        let dir = method(&ctx, &mut m, "ReflectionVariable", "GetType", &[dir]);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "GetBaseClass", &[dir]), 0);
        assert_eq!(method(&ctx, &mut m, "ReflectionType", "GetSubType", &[dir]), 0);
    }

    #[test]
    fn releasing_the_reflection_takes_its_parts() {
        let (ctx, mut m) = x64();
        let before = ctx.shared.borrow().ext.get::<State>().objects.len();
        let r = reflect(&ctx, &mut m, CS_IMAGE);
        assert!(ctx.shared.borrow().ext.get::<State>().objects.len() > before + 1);
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "Release", &[u64::from(r)]), 0);
        assert_eq!(ctx.shared.borrow().ext.get::<State>().objects.len(), before);
    }

    #[test]
    fn other_iids_and_broken_code_are_refused() {
        let (ctx, mut m) = x64();
        let _ = m.write_bytes(0x10000, VS_TRANSFORM);
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D10BLOB));
        assert_eq!(hr(&ctx, &mut m, "D3DReflect", &[0x10000, VS_TRANSFORM.len() as u64, 0x9000, 0x9100]), E_NOINTERFACE);
        assert_eq!(get_ptr(&mut m, 0x9100), 0);
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11SHADERREFLECTION_43));
        assert_eq!(hr(&ctx, &mut m, "D3DReflect", &[0x10000, VS_TRANSFORM.len() as u64, 0x9000, 0x9100]), S_OK);
        let _ = m.write_bytes(0x10000, b"DXBC nonsense");
        assert_eq!(hr(&ctx, &mut m, "D3DReflect", &[0x10000, 13, 0x9000, 0x9100]), E_INVALIDARG);
    }

    #[test]
    fn a_32_bit_programs_descs_have_4_byte_pointers() {
        let (ctx, mut m) = x86();
        let r = u64::from(reflect(&ctx, &mut m, VS_TRANSFORM));
        // The vtable has 4-byte entries; parts have none of IUnknown's.
        assert_eq!(method(&ctx, &mut m, "ShaderReflection", "GetDesc", &[r, 0x8000]), S_OK);
        let creator = u32_at(&mut m, 0x8004);
        assert_eq!(name(&mut m, creator), "vkd3d-shader 2.0");
        assert_eq!(u32s(&mut m, 0x8008, 2), [0, 1]);
        let cb = method(&ctx, &mut m, "ShaderReflection", "GetConstantBufferByIndex", &[r, 0]);
        let tint = method(&ctx, &mut m, "ReflectionBuffer", "GetVariableByIndex", &[cb, 1]);
        assert_eq!(method(&ctx, &mut m, "ReflectionVariable", "GetDesc", &[tint, 0x8000]), S_OK);
        // Name, StartOffset, Size, uFlags, DefaultValue, StartTexture.
        assert_eq!(u32s(&mut m, 0x8004, 5), [64, 16, 2, 0, u32::MAX]);
        let table = get_ptr(&mut m, cb as u32);
        let first = u32_at(&mut m, table);
        assert_eq!(first, ctx.builtin_proc("D3D_ReflectionBuffer_GetDesc"));
    }
}
