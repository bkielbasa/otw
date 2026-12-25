//! ID3D11Device: format support, textures, views, shaders and every other object it creates.

use super::*;

// ── The device ──────────────────────────────────────────────────────────

/// D3D11_FORMAT_SUPPORT bits OTW gives a format.
fn format_support(format: u32) -> u32 {
    // The YUV formats: 2D textures the CPU fills and the video processor
    // reads and writes (#391); no decoder writes them, no shader samples
    // them.
    if super::super::video::is_yuv(format) {
        return 0x20 | 0x20000 | 0x1000_0000 | 0x2000_0000;
    }
    if !format::is_known(format) {
        return 0;
    }
    if bc::is_compressed(format) {
        // TEXTURE2D, 3D, CUBE, SHADER_LOAD, SHADER_SAMPLE, MIP,
        // CPU_LOCKABLE: sampled, never rendered to.
        return 0x20 | 0x40 | 0x80 | 0x100 | 0x200 | 0x1000 | 0x20000;
    }
    let depth = matches!(format, format::D32_FLOAT | format::D24_UNORM_S8_UINT | format::D16_UNORM);
    if depth {
        return 0x20 | 0x10000; // TEXTURE2D, DEPTH_STENCIL
    }
    let mut bits = 0x1 | 0x2 | 0x10 | 0x20 | 0x40 | 0x80 | 0x100 | 0x200 | 0x1000 | 0x2000 | 0x4000 | 0x20000;
    if !format::is_integer(format) {
        bits |= 0x8000 | 0x400; // BLENDABLE, SAMPLE_COMPARISON
    }
    if matches!(format, format::R16_UINT | format::R32_UINT) {
        bits |= 0x4; // IA_INDEX_BUFFER
    }
    if matches!(format, format::R8G8B8A8_UNORM | format::B8G8R8A8_UNORM | format::R8G8B8A8_UNORM_SRGB | format::B8G8R8A8_UNORM_SRGB | format::R10G10B10A2_UNORM | format::R16G16B16A16_FLOAT) {
        bits |= 0x80000; // DISPLAY
    }
    if super::super::video::supported(format) {
        bits |= 0x1000_0000 | 0x2000_0000; // VIDEO_PROCESSOR_OUTPUT, _INPUT
    }
    bits
}

// The descriptions, data and outs here are at whole addresses: a 64-bit
// program's may be above 4 GiB with a low half of 0 (#2028).

fn create_texture(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, desc_at: u64, init: u64, out: u64) -> u64 {
    // TEXTURE1D_DESC 28 bytes, TEXTURE2D_DESC 44, TEXTURE3D_DESC 36.
    let size = match kind {
        Kind::Texture1D => 28,
        Kind::Texture2D => 44,
        _ => 36,
    };
    let mut desc = bytes_at(memory, desc_at, size);
    let (width, height, depth, mips, array, format, rest) = match kind {
        Kind::Texture1D => (le32(&desc, 0), 1, 1, le32(&desc, 4), le32(&desc, 8), le32(&desc, 12), 16),
        Kind::Texture2D => (le32(&desc, 0), le32(&desc, 4), 1, le32(&desc, 8), le32(&desc, 12), le32(&desc, 16), 28),
        _ => (le32(&desc, 0), le32(&desc, 4), le32(&desc, 8), le32(&desc, 12), 1, le32(&desc, 16), 20),
    };
    // (3D textures are 2048 a side in D3D11.)
    let largest = if kind == Kind::Texture3D { 2048 } else { 16384 };
    // The YUV formats are 2D, one level, with even sides (#391).
    let yuv = super::super::video::is_yuv(format);
    let yuv_ok = !yuv || (kind == Kind::Texture2D && super::super::video::fits(format, width, height));
    let mips = if yuv { 1 } else { mips };
    if !(format::is_known(format) || yuv) || !yuv_ok || width == 0 || width > largest || height > largest || depth > 2048 || array > 2048 {
        if trace() {
            eprintln!("[d3d] Create{kind:?}: format {format}, {width}x{height}x{depth} [{array}]: refused");
        }
        put_ptr_at(memory, out, 0);
        return E_INVALIDARG;
    }
    if Texture::bytes_of(format, width, height, depth, array, mips) > pipeline::TEXTURE_LARGEST {
        put_ptr_at(memory, out, 0);
        return E_OUTOFMEMORY;
    }
    if out == 0 {
        return S_FALSE;
    }
    let mut texture = Texture::new(format, width, height, depth, array, mips);
    // The description handed back has the mip count filled in.
    let mips_at = match kind {
        Kind::Texture1D => 4,
        Kind::Texture2D => 8,
        _ => 12,
    };
    desc[mips_at..mips_at + 4].copy_from_slice(&texture.mips.to_le_bytes());
    if init != 0 {
        for slice in 0..texture.array {
            for mip in 0..texture.mips {
                let index = texture.subresource(mip, slice);
                if let Some((from, pitch, slice_pitch)) = initial_data(memory, init, index as u32) {
                    if from != 0 {
                        upload(memory, &mut texture, index, mip, from, pitch, slice_pitch);
                    }
                }
            }
        }
    }
    let samples = if kind == Kind::Texture2D { le32(&desc, 20).max(1) } else { 1 };
    let resource = Resource {
        data: Data::Texture(texture),
        dimension: match kind {
            Kind::Texture1D => 2,
            Kind::Texture2D => 3,
            _ => 4,
        },
        usage: le32(&desc, rest),
        bind: le32(&desc, rest + 4),
        cpu_access: le32(&desc, rest + 8),
        misc: le32(&desc, rest + 12),
        stride: 0,
        samples,
        filled: 0,
        counter: 0,
    };
    let id = new_resource(ctx, resource);
    let va = new_object(ctx, memory, Object::Resource { kind, id, desc });
    put_ptr_at(memory, out, va);
    S_OK
}

/// A view description, or the whole resource's.
/// A view description's size, as GetDesc writes it back: Format,
/// ViewDimension (a DSV's Flags) and the largest member of the union
/// after them. An RTV's and a UAV's are 20 bytes; writing 24 overran
/// ANGLE's D3D11_RENDER_TARGET_VIEW_DESC on the stack, and its stack
/// cookie check ended Firefox (#192).
fn view_desc_size(kind: Kind) -> usize {
    match kind {
        // Flags and a three-UINT union (Texture2DArray).
        Kind::DepthStencilView => 24,
        // A four-UINT union (TextureCubeArray).
        Kind::ShaderResourceView => 24,
        // A three-UINT union (Texture2DArray, Texture3D, Buffer).
        _ => 20,
    }
}

fn create_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, resource_va: u32, desc_at: u64, out: u64) -> u64 {
    let Some(Object::Resource { id, kind: resource_kind, .. }) = object(ctx, resource_va) else {
        put_ptr_at(memory, out, 0);
        return E_INVALIDARG;
    };
    let (texture_format, array, mips, buffer_len) = {
        let shared = ctx.shared.borrow();
        match shared.ext.get::<State>().resources.get(&id).map(|r| &r.data) {
            Some(Data::Texture(t)) => (t.format, t.array, t.mips, 0),
            Some(Data::Buffer(b)) => (0, 1, 1, b.len() as u32),
            None => return E_INVALIDARG,
        }
    };
    let size = view_desc_size(kind);
    let mut desc = bytes_at(memory, desc_at, size);
    let mut view = View { resource: id, ..View::default() };
    if desc_at == 0 {
        // The whole resource, in its own format.
        let dimension = match (kind, resource_kind) {
            (_, Kind::Buffer) => 1,
            (Kind::ShaderResourceView, Kind::Texture1D) => if array > 1 { 3 } else { 2 },
            (Kind::ShaderResourceView, Kind::Texture2D) => if array > 1 { 5 } else { 4 },
            (Kind::ShaderResourceView, _) => 8,
            // DSV's numbering has no buffer (1D is 1); RTV's and UAV's
            // follow SRV's.
            (Kind::DepthStencilView, Kind::Texture1D) => if array > 1 { 2 } else { 1 },
            (Kind::DepthStencilView, _) => if array > 1 { 4 } else { 3 },
            (_, Kind::Texture1D) => if array > 1 { 3 } else { 2 },
            (_, Kind::Texture2D) => if array > 1 { 5 } else { 4 },
            _ => 8,
        };
        view = View { resource: id, format: texture_format, dimension, first_mip: 0, mips: if kind == Kind::ShaderResourceView { mips } else { 1 }, first_slice: 0, slices: array, ..view };
        desc[0..4].copy_from_slice(&texture_format.to_le_bytes());
        desc[4..8].copy_from_slice(&dimension.to_le_bytes());
    } else {
        view.format = le32(&desc, 0);
        view.dimension = le32(&desc, 4);
        // The union after Format, ViewDimension (and a DSV's Flags).
        let u = if kind == Kind::DepthStencilView {
            view.flags = le32(&desc, 8);
            12
        } else {
            8
        };
        let field = |i: usize| le32(&desc, u + i * 4);
        match (kind, view.dimension) {
            (Kind::ShaderResourceView, 1) => {
                view.first_element = field(0);
                view.elements = field(1);
            }
            (Kind::ShaderResourceView, 11) => {
                // BUFFEREX: first element, count, flags (1 raw).
                view.first_element = field(0);
                view.elements = field(1);
                view.flags = field(2);
                view.dimension = 1;
            }
            (Kind::ShaderResourceView, 2 | 4 | 8 | 9) => {
                view.first_mip = field(0);
                view.mips = field(1);
                view.slices = 1;
            }
            (Kind::ShaderResourceView, 3 | 5 | 10) => {
                view.first_mip = field(0);
                view.mips = field(1);
                view.first_slice = field(2);
                view.slices = field(3);
                if view.dimension == 10 {
                    view.first_slice = field(2) * 6;
                    view.slices = field(3) * 6;
                }
            }
            (Kind::ShaderResourceView, 6) => view.slices = 1,
            (Kind::ShaderResourceView, 7) => {
                view.first_slice = field(0);
                view.slices = field(1);
            }
            // RTV/DSV/UAV: 1 buffer (RTV), Texture1D, 1D array, 2D, 2D
            // array, 2DMS, 2DMS array, 3D.
            (_, d) => {
                let (texture1d, texture1d_array, texture2d, texture2d_array, ms, ms_array, texture3d) = match kind {
                    Kind::DepthStencilView => (1, 2, 3, 4, 5, 6, 99),
                    Kind::UnorderedAccessView => (2, 3, 4, 5, 98, 97, 8),
                    _ => (2, 3, 4, 5, 6, 7, 8),
                };
                if d == texture1d || d == texture2d {
                    view.first_mip = field(0);
                    view.slices = 1;
                } else if d == texture1d_array || d == texture2d_array {
                    view.first_mip = field(0);
                    view.first_slice = field(1);
                    view.slices = field(2);
                } else if d == ms {
                    view.slices = 1;
                } else if d == ms_array {
                    view.first_slice = field(0);
                    view.slices = field(1);
                } else if d == texture3d {
                    view.first_mip = field(0);
                    // A UAV's first W slice and count.
                    view.first_slice = if kind == Kind::UnorderedAccessView { field(1) } else { 0 };
                    view.slices = 1;
                } else {
                    view.first_element = field(0);
                    view.elements = field(1);
                    // A buffer UAV's flags: 1 raw, 2 append, 4 counter.
                    if kind == Kind::UnorderedAccessView {
                        view.flags = field(2);
                    }
                }
                view.mips = 1;
            }
        }
        if view.format == 0 {
            view.format = texture_format;
        }
    }
    // Dimensions in the pipeline's numbering (SRV's): RTV/DSV texture 2D
    // views sample like SRV TEXTURE2D; a UAV keeps its kind (buffer, 1D,
    // 1D array, 2D, 2D array, 3D).
    if kind == Kind::UnorderedAccessView {
        view.dimension = match (desc_at, view.dimension, resource_kind) {
            (0, _, Kind::Buffer) => 1,
            (0, _, Kind::Texture1D) => if array > 1 { 3 } else { 2 },
            (0, _, Kind::Texture2D) => if array > 1 { 5 } else { 4 },
            (0, _, _) => 8,
            (_, 1, _) => 1,
            (_, 2, _) => 2,
            (_, 3, _) => 3,
            (_, 5, _) => 5,
            (_, 8, _) => 8,
            _ => 4,
        };
        if view.dimension == 1 && view.elements == 0 {
            // The whole buffer, in elements of its stride or format.
            let stride = {
                let shared = ctx.shared.borrow();
                shared.ext.get::<State>().resources.get(&id).map_or(0, |r| r.stride)
            };
            let size = if stride != 0 { stride } else { format::size(view.format).unwrap_or(4) };
            view.elements = buffer_len / size.max(1);
        }
    } else if kind != Kind::ShaderResourceView {
        view.dimension = 4;
    }
    if out == 0 {
        return S_FALSE;
    }
    add_ref(ctx, resource_va);
    let va = new_object(ctx, memory, Object::View { kind, view, resource: resource_va, desc });
    put_ptr_at(memory, out, va);
    S_OK
}

fn create_shader(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, code: u64, length: u32, linkage: u32, out: u64) -> u64 {
    create_shader_with(ctx, memory, kind, code, length, linkage, out, None)
}

/// A shader object; a shader created with a class linkage is added to it
/// (for GetClassInstance).
#[allow(clippy::too_many_arguments)]
fn create_shader_with(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    kind: Kind,
    code: u64,
    length: u32,
    linkage: u32,
    out: u64,
    stream_output: Option<Arc<StreamOutput>>,
) -> u64 {
    // Stream output without a geometry shader: the vertex shader's
    // outputs are written as they are.
    let shader = if code == 0 && stream_output.is_some() {
        None
    } else {
        let bytecode = bytes_at(memory, code, length.min(16 << 20) as usize);
        match Shader::parse(&bytecode) {
            Ok(shader) => Some(Arc::new(shader)),
            Err(error) => {
                eprintln!("[d3d] Create{kind:?}: {error}");
                put_ptr_at(memory, out, 0);
                return E_INVALIDARG;
            }
        }
    };
    if out == 0 {
        return S_FALSE;
    }
    if let (Some(s), Some((Object::ClassLinkage(shaders), _))) = (&shader, ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&linkage)) {
        shaders.push(s.clone());
    }
    let va = new_object(ctx, memory, Object::Shader(kind, shader, stream_output));
    put_ptr_at(memory, out, va);
    S_OK
}

/// A stream output declaration (D3D11_SO_DECLARATION_ENTRY: the stream,
/// the semantic's name (a pointer), its index, then the first component,
/// the count and the buffer as bytes), the buffers' strides and the
/// rasterized stream.
fn read_stream_output(memory: &mut dyn GuestMemory, entries: u64, count: u32, strides: u64, stride_count: u32, rasterized: u32) -> StreamOutput {
    let size = u64::from(ptr(memory));
    let entry_size = 8 + 2 * size;
    let word = |memory: &mut dyn GuestMemory, at: u64| memory.read_u32_at(at).unwrap_or(0);
    let mut so = StreamOutput { rasterized, ..StreamOutput::default() };
    for i in 0..u64::from(count.min(64)) {
        let at = entries + i * entry_size;
        let name_at = memory.read_ptr_at(at + size).unwrap_or(0);
        let name = (name_at != 0).then(|| cstr_at(memory, name_at)).filter(|n| !n.eq_ignore_ascii_case("$SKIP") && !n.starts_with('$'));
        let packed = bytes_at(memory, at + 2 * size + 4, 3);
        so.entries.push(SoEntry {
            stream: word(memory, at),
            name,
            index: word(memory, at + 2 * size),
            start: u32::from(packed[0]),
            count: u32::from(packed[1]),
            slot: u32::from(packed[2]),
        });
    }
    for i in 0..u64::from(stride_count.min(4)) {
        so.strides[i as usize] = word(memory, strides + 4 * i);
    }
    so
}

pub(super) fn device(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // A pointer whole: a 64-bit program's may be above 4 GiB (#2028).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    match method {
        "CreateBuffer" => {
            // D3D11_BUFFER_DESC: size, usage, bind, CPU access, misc, stride.
            let desc = bytes_at(memory, w(1), 24);
            let size = le32(&desc, 0);
            if size == 0 || size > 1 << 30 {
                put_ptr_at(memory, w(3), 0);
                return E_INVALIDARG;
            }
            // (As a texture: no more than OTW's heap can give, #351.)
            if u64::from(size) > pipeline::TEXTURE_LARGEST {
                put_ptr_at(memory, w(3), 0);
                return E_OUTOFMEMORY;
            }
            if w(3) == 0 {
                return S_FALSE;
            }
            let mut data = vec![0u8; size as usize];
            if let Some((from, _, _)) = initial_data(memory, w(2), 0) {
                if let Some(initial) = memory.read_bytes_at(from, size as usize) {
                    data.copy_from_slice(&initial);
                }
            }
            let resource = Resource {
                data: Data::Buffer(data),
                dimension: 1,
                usage: le32(&desc, 4),
                bind: le32(&desc, 8),
                cpu_access: le32(&desc, 12),
                misc: le32(&desc, 16),
                stride: le32(&desc, 20),
                samples: 1,
                filled: 0,
                counter: 0,
            };
            let id = new_resource(ctx, resource);
            let va = new_object(ctx, memory, Object::Resource { kind: Kind::Buffer, id, desc });
            put_ptr_at(memory, w(3), va);
            S_OK
        }
        "CreateTexture1D" => create_texture(ctx, memory, Kind::Texture1D, w(1), w(2), w(3)),
        "CreateTexture2D" => create_texture(ctx, memory, Kind::Texture2D, w(1), w(2), w(3)),
        "CreateTexture3D" => create_texture(ctx, memory, Kind::Texture3D, w(1), w(2), w(3)),
        "CreateShaderResourceView" => create_view(ctx, memory, Kind::ShaderResourceView, p(1), w(2), w(3)),
        "CreateRenderTargetView" => create_view(ctx, memory, Kind::RenderTargetView, p(1), w(2), w(3)),
        "CreateDepthStencilView" => create_view(ctx, memory, Kind::DepthStencilView, p(1), w(2), w(3)),
        "CreateUnorderedAccessView" => create_view(ctx, memory, Kind::UnorderedAccessView, p(1), w(2), w(3)),
        "CreateInputLayout" => {
            // (descs, count, VS bytecode, length, &layout);
            // D3D11_INPUT_ELEMENT_DESC is the semantic's name (a pointer)
            // and six UINTs: 32 bytes for a 64-bit program, 28 for a
            // 32-bit one.
            let (descs, count, out) = (w(1), p(2), w(5));
            let mut elements: Vec<InputElement> = Vec::new();
            let mut next_offset: HashMap<u32, u32> = HashMap::new();
            let size = u64::from(ptr(memory));
            for i in 0..u64::from(count.min(32)) {
                let at = descs + i * (size + 24);
                let name_at = memory.read_ptr_at(at).unwrap_or(0);
                let name = cstr_at(memory, name_at);
                let field = |memory: &mut dyn GuestMemory, n: u64| memory.read_u32_at(at + size + 4 * n).unwrap_or(0);
                let (index, format, slot, offset, class, step) =
                    (field(memory, 0), field(memory, 1), field(memory, 2), field(memory, 3), field(memory, 4), field(memory, 5));
                let offset = if offset == u32::MAX { next_offset.get(&slot).copied().unwrap_or(0) } else { offset };
                next_offset.insert(slot, offset + format::size(format).unwrap_or(4));
                elements.push(InputElement { name, index, format, slot, offset, per_instance: class == 1, step_rate: step });
            }
            if out == 0 {
                return S_FALSE;
            }
            let va = new_object(ctx, memory, Object::InputLayout(Arc::new(elements)));
            put_ptr_at(memory, out, va);
            S_OK
        }
        "CreateVertexShader" => create_shader(ctx, memory, Kind::VertexShader, w(1), p(2), p(3), w(4)),
        "CreatePixelShader" => create_shader(ctx, memory, Kind::PixelShader, w(1), p(2), p(3), w(4)),
        "CreateGeometryShader" => create_shader(ctx, memory, Kind::GeometryShader, w(1), p(2), p(3), w(4)),
        "CreateGeometryShaderWithStreamOutput" => {
            // (bytecode, length, declaration, entries, strides, count,
            // rasterized stream, class linkage, &shader)
            let so = read_stream_output(memory, w(3), p(4), w(5), p(6), p(7));
            create_shader_with(ctx, memory, Kind::GeometryShader, w(1), p(2), p(8), w(9), Some(Arc::new(so)))
        }
        "CreateHullShader" => create_shader(ctx, memory, Kind::HullShader, w(1), p(2), p(3), w(4)),
        "CreateDomainShader" => create_shader(ctx, memory, Kind::DomainShader, w(1), p(2), p(3), w(4)),
        "CreateComputeShader" => create_shader(ctx, memory, Kind::ComputeShader, w(1), p(2), p(3), w(4)),
        "CreateClassLinkage" => {
            let va = new_object(ctx, memory, Object::ClassLinkage(Vec::new()));
            put_ptr_at(memory, w(1), va);
            S_OK
        }
        "CreateBlendState" | "CreateDepthStencilState" | "CreateRasterizerState" | "CreateSamplerState" => {
            if w(1) == 0 {
                return E_INVALIDARG;
            }
            let object = match method {
                "CreateBlendState" => {
                    let (s, d) = read_blend(memory, w(1));
                    Object::Blend(s, d)
                }
                "CreateDepthStencilState" => {
                    let (s, d) = read_depth_stencil(memory, w(1));
                    Object::DepthStencil(s, d)
                }
                "CreateRasterizerState" => {
                    let (s, d) = read_rasterizer(memory, w(1));
                    Object::Rasterizer(s, d)
                }
                _ => {
                    let (s, d) = read_sampler(memory, w(1));
                    Object::Sampler(s, d)
                }
            };
            if w(2) == 0 {
                return S_FALSE;
            }
            let va = new_object(ctx, memory, object);
            put_ptr_at(memory, w(2), va);
            S_OK
        }
        "CreateQuery" | "CreatePredicate" => {
            let desc = bytes_at(memory, w(1), 8);
            if w(2) == 0 {
                return S_FALSE;
            }
            let va = new_object(ctx, memory, Object::Query(desc));
            put_ptr_at(memory, w(2), va);
            S_OK
        }
        // (handle, iid, &resource): a handle from GetSharedHandle is the
        // resource's object.
        "OpenSharedResource" if matches!(object(ctx, p(1)), Some(Object::Resource { .. })) => open_shared(ctx, memory, this, p(1), w(2), w(3)), // guard: values (the resource's object)
        // (NT handle, iid, &resource): a handle from CreateSharedHandle
        // names the resource's object (Firefox's texture sharing check
        // opens its test texture so, #192).
        "OpenSharedResource1" => {
            let resource = ctx.shared.borrow().ext.get::<State>().nt_shared.get(&p(1)).copied();
            match resource {
                Some(resource) if object(ctx, resource).is_some() => open_shared(ctx, memory, this, resource, w(2), w(3)),
                _ => {
                    put_ptr_at(memory, w(3), 0);
                    E_INVALIDARG
                }
            }
        }
        // The immediate context is an ID3D11DeviceContext1 too (#1873);
        // the newer states are not there.
        "GetImmediateContext1" => {
            let context = context_of(ctx, this);
            give_at(ctx, memory, w(1), context);
            0
        }
        "CreateDeferredContext1" | "CreateBlendState1" | "CreateRasterizerState1" => {
            put_ptr_at(memory, w(2), 0);
            E_NOTIMPL
        }
        "CreateDeviceContextState" | "OpenSharedResourceByName" => {
            put_ptr_at(memory, w(if method == "OpenSharedResourceByName" { 4 } else { 6 }), 0);
            E_NOTIMPL
        }
        "CreateCounter" | "CreateDeferredContext" | "OpenSharedResource" => {
            let out = match method {
                "CreateCounter" | "CreateDeferredContext" => w(2),
                _ => w(3),
            };
            put_ptr_at(memory, out, 0);
            if method == "CreateDeferredContext" { DXGI_ERROR_INVALID_CALL } else { E_INVALIDARG }
        }
        "CheckFormatSupport" => {
            let support = format_support(p(1));
            let _ = memory.write_u32_at(w(2), support);
            if support == 0 { E_FAIL } else { S_OK }
        }
        "CheckMultisampleQualityLevels" => {
            let levels = u32::from(p(2) == 1 && format::is_known(p(1)));
            let _ = memory.write_u32_at(w(3), levels);
            S_OK
        }
        "CheckCounterInfo" => {
            let _ = memory.write_bytes_at(w(1), &[0; 12]);
            S_OK
        }
        "CheckCounter" => E_INVALIDARG,
        "CheckFeatureSupport" => {
            // (feature, data, size): every optional feature off.
            let (feature, data, size) = (p(1), w(2), p(3));
            if data == 0 || size > 4096 {
                return E_INVALIDARG;
            }
            let mut out = vec![0u8; size as usize];
            if feature == 1 && size >= 8 {
                // D3D11_FEATURE_THREADING: DriverConcurrentCreates 1,
                // DriverCommandLists 0 (Windows without a GPU, #1821).
                out[0..4].copy_from_slice(&1u32.to_le_bytes());
            }
            if feature == 5 && size >= 32 {
                // D3D11_FEATURE_D3D11_OPTIONS: ConstantBufferOffsetting
                // (the eighth BOOL), which *SetConstantBuffers1 serves:
                // Qt 6's Direct3D 11 RHI needs it (#1873). ClearView, the
                // discards and partial updates stay off.
                out[28..32].copy_from_slice(&1u32.to_le_bytes());
            }
            if feature == 2 {
                // D3D11_FEATURE_FORMAT_SUPPORT: { format, support }
                let format = memory.read_u32_at(data).unwrap_or(0);
                out[0..4].copy_from_slice(&format.to_le_bytes());
                if size >= 8 {
                    out[4..8].copy_from_slice(&format_support(format).to_le_bytes());
                }
            }
            let _ = memory.write_bytes_at(data, &out);
            S_OK
        }
        "GetFeatureLevel" => u64::from(FEATURE_LEVEL),
        "GetCreationFlags" => match object(ctx, this) {
            Some(Object::Device { flags, .. }) => u64::from(flags),
            _ => 0,
        },
        "GetDeviceRemovedReason" | "SetExceptionMode" => S_OK,
        "GetExceptionMode" => 0,
        "GetImmediateContext" => {
            let context = context_of(ctx, this);
            give_at(ctx, memory, w(1), context);
            0
        }
        _ => {
            if trace() {
                eprintln!("[d3d] Device.{method}: not implemented");
            }
            E_NOTIMPL
        }
    }
}

#[cfg(test)]
#[path = "device/high_tests.rs"]
mod high_tests;
