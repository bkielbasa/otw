//! ID3D11DeviceContext: what is bound to each stage, draws, maps, copies and the other methods.

use super::*;

// ── The context ─────────────────────────────────────────────────────────

pub(super) fn with_pipeline<R>(ctx: &ApiContext, context: u32, f: impl FnOnce(&mut Pipeline) -> R) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().pipelines.get_mut(&context).map(f)
}

/// Bind `va` in a slot of the context. As in Direct3D 11, the context
/// holds a reference on what is bound (a program may Release its own
/// pointer right after binding and Get the object back later) and lets
/// go of what the slot held before.
fn remember(ctx: &ApiContext, context: u32, slot: &'static str, index: u32, va: u32) {
    let old = {
        let mut shared = ctx.shared.borrow_mut();
        let bound = shared.ext.get_mut::<State>().bound.entry(context).or_default();
        if va == 0 {
            bound.objects.remove(&(slot, index))
        } else {
            bound.objects.insert((slot, index), va)
        }
    };
    rebind(ctx, old.into_iter(), (va != 0).then_some(va).into_iter());
}

/// The references of a binding change: the new objects gain one before
/// the old ones lose theirs (an object bound again in its own slot stays).
fn rebind(ctx: &ApiContext, old: impl Iterator<Item = u32>, new: impl Iterator<Item = u32>) {
    for va in new.filter(|&va| va != 0) {
        add_ref(ctx, va);
    }
    for va in old.filter(|&va| va != 0) {
        release(ctx, va);
    }
}

/// Everything the context has bound is unbound (ClearState, the device
/// going away): its references released.
pub(super) fn unbind_all(ctx: &ApiContext, context: u32) {
    let objects = ctx.shared.borrow_mut().ext.get_mut::<State>().bound.remove(&context).map(|b| b.objects).unwrap_or_default();
    let instances: Vec<u32> = with_pipeline(ctx, context, |pl| {
        [&mut pl.vs, &mut pl.hs, &mut pl.ds, &mut pl.gs, &mut pl.ps, &mut pl.cs].into_iter().flat_map(|s| std::mem::take(&mut s.instances)).collect()
    })
    .unwrap_or_default();
    rebind(ctx, objects.into_values().chain(instances), std::iter::empty());
}

fn recalled(ctx: &ApiContext, context: u32, slot: &'static str, index: u32) -> u32 {
    ctx.shared.borrow().ext.get::<State>().bound.get(&context).and_then(|b| b.objects.get(&(slot, index)).copied()).unwrap_or(0)
}

// The arrays, structures and outs of the context's methods are at whole
// addresses: a 64-bit program's may be above 4 GiB, their low halves 0
// (#2109). The objects in them are OTW's own, below 4 GiB.

/// Pointers in an array (ppViews...), each pointer-sized (8 bytes for a
/// 64-bit program).
pub(super) fn pointers(memory: &mut dyn GuestMemory, at: u64, count: u32) -> Vec<u32> {
    let size = u64::from(ptr(memory));
    (0..u64::from(count.min(128))).map(|i| if at == 0 { 0 } else { memory.read_ptr_at(at + i * size).unwrap_or(0) as u32 }).collect()
}

/// A UINT at a whole address.
fn word(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    memory.read_u32_at(at).unwrap_or(0)
}

/// `N` UINTs, 4 bytes apart, from a whole address.
fn words<const N: usize>(memory: &mut dyn GuestMemory, at: u64) -> [u32; N] {
    std::array::from_fn(|i| word(memory, at + 4 * i as u64))
}

/// `N` FLOATs (a colour, a viewport) from a whole address.
fn floats<const N: usize>(memory: &mut dyn GuestMemory, at: u64) -> [f32; N] {
    words::<N>(memory, at).map(f32::from_bits)
}

/// A UINT written at a whole address.
fn put_word(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    let _ = memory.write_u32_at(at, value);
}

fn view_of(ctx: &ApiContext, va: u32) -> Option<View> {
    match object(ctx, va)? {
        Object::View { view, .. } => Some(view),
        _ => None,
    }
}

/// The Get* methods: what was set, with references, into an array of
/// pointer-sized outs. No array (OMGetRenderTargets(n, NULL, &dsv)):
/// nothing written, not the outs after the first at 8, 16, ...
fn get_bound(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u32, slot: &'static str, start: u32, count: u32, out: u64) {
    if out == 0 {
        return;
    }
    let size = u64::from(ptr(memory));
    for i in 0..count.min(128) {
        let va = recalled(ctx, context, slot, start + i);
        give_at(ctx, memory, out + u64::from(i) * size, va);
    }
}

fn set_stage(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u32, method: &str, a: &[u64]) {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let stage_name = &method[..2];
    let what = &method[5..];
    // The vertex, geometry and pixel stages draw; the others are
    // remembered.
    let (start, count, at) = (p(1), p(2), a.get(3).copied().unwrap_or(0));
    // Past a stage's 128 slots the call is ignored, as D3D11 does: the
    // slots were made up to the program's StartSlot (#351).
    if start.checked_add(count).is_none_or(|end| end > SLOTS) {
        return;
    }
    let slot = bound_slot(method);
    let items = pointers(memory, at, count);
    for (i, &va) in items.iter().enumerate() {
        remember(ctx, context, slot, start + i as u32, va);
    }
    let resolved: Vec<Option<(Option<ConstantBuffer>, Option<View>, Option<Sampler>)>> = items
        .iter()
        .map(|&va| {
            let object = object(ctx, va)?;
            Some(match object {
                Object::Resource { id, .. } => (Some(ConstantBuffer { resource: id, first: 0 }), None, None),
                Object::View { view, .. } => (None, Some(view), None),
                Object::Sampler(s, _) => (None, None, Some(s)),
                _ => (None, None, None),
            })
        })
        .collect();
    with_pipeline(ctx, context, |pl| {
        let stage = stage_mut(pl, stage_name);
        for (i, item) in resolved.into_iter().enumerate() {
            let index = start as usize + i;
            let (cb, view, sampler) = item.unwrap_or((None, None, None));
            match what {
                "ConstantBuffers" => {
                    if let Some(slot) = stage.constants.get_mut(index) {
                        *slot = cb;
                    }
                }
                "ShaderResources" => {
                    if stage.resources.len() <= index {
                        stage.resources.resize(index + 1, None);
                    }
                    stage.resources[index] = view;
                }
                "Samplers" => {
                    if let Some(slot) = stage.samplers.get_mut(index) {
                        *slot = sampler;
                    }
                }
                _ => {}
            }
        }
    });
}

/// Where the Get* methods find what a Set* method bound: the method's
/// stage and what it binds ("VSSetSamplers" and "VSGetSamplers":
/// "VSSamplers").
fn bound_slot(method: &str) -> &'static str {
    const SLOTS: [&str; 18] = [
        "VSConstantBuffers", "VSShaderResources", "VSSamplers", "HSConstantBuffers", "HSShaderResources", "HSSamplers",
        "DSConstantBuffers", "DSShaderResources", "DSSamplers", "GSConstantBuffers", "GSShaderResources", "GSSamplers",
        "PSConstantBuffers", "PSShaderResources", "PSSamplers", "CSConstantBuffers", "CSShaderResources", "CSSamplers",
    ];
    let (stage, what) = (method.get(..2).unwrap_or(""), method.get(5..).unwrap_or(""));
    SLOTS.iter().copied().find(|s| s.starts_with(stage) && &s[2..] == what).unwrap_or("CSSamplers")
}

/// A pipeline stage by its two letters.
fn stage_mut<'a>(pipeline: &'a mut Pipeline, stage: &str) -> &'a mut pipeline::Stage {
    match stage {
        "VS" => &mut pipeline.vs,
        "HS" => &mut pipeline.hs,
        "DS" => &mut pipeline.ds,
        "GS" => &mut pipeline.gs,
        "PS" => &mut pipeline.ps,
        _ => &mut pipeline.cs,
    }
}

/// UAVs bound from `start` (CSSetUnorderedAccessViews, the pixel stage's
/// of OMSetRenderTargetsAndUnorderedAccessViews), their counters set
/// from `counts` (-1: kept) for append and counter UAVs.
#[allow(clippy::too_many_arguments)]
pub(super) fn set_uavs(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u32, slot: &'static str, start: u32, count: u32, at: u64, counts: u64) -> Vec<(usize, Option<View>)> {
    if start.checked_add(count.min(UAV_SLOTS)).is_none_or(|end| end > UAV_SLOTS) {
        return Vec::new();
    }
    let items = pointers(memory, at, count.min(UAV_SLOTS));
    let mut views = Vec::new();
    for (i, &va) in items.iter().enumerate() {
        let index = start + i as u32;
        remember(ctx, context, slot, index, va);
        let view = view_of(ctx, va);
        if let Some(view) = view {
            let initial = if counts != 0 { word(memory, counts + 4 * i as u64) } else { u32::MAX };
            if initial != u32::MAX && view.flags & 6 != 0 {
                if let Some(resource) = ctx.shared.borrow_mut().ext.get_mut::<State>().resources.get_mut(&view.resource) {
                    resource.counter = initial;
                }
            }
        }
        views.push((index as usize, view));
    }
    views
}

pub(super) fn bind_uavs(list: &mut Vec<Option<View>>, views: Vec<(usize, Option<View>)>) {
    for (index, view) in views {
        if list.len() <= index {
            list.resize(index + 1, None);
        }
        list[index] = view;
    }
}

/// Draw and report a failure (a shader the interpreter can't run).
pub(super) fn run_draw(ctx: &ApiContext, context: u32, call: DrawCall) {
    let trace = std::env::var_os("OTW_TRACE_D3D_DRAWS").is_some();
    let started = std::time::Instant::now();
    let done = off_lock(ctx, context, |resources, pipeline| {
        let before = if trace { target_pixels(resources, pipeline) } else { None };
        let result = pipeline::draw(resources, pipeline, call);
        if trace {
            trace_draw(resources, pipeline, call, before, started);
        }
        result
    });
    if let Some(Err(error)) = done {
        eprintln!("[d3d] draw: {error}");
    }
}

/// Run `work`, a draw or a dispatch on `context`'s pipeline, over the
/// device's resources taken out of the process's state, without the
/// process's lock (#233). A frame of Firefox's WebRender on the VM had a
/// single DrawIndexedInstanced of ten seconds, and with the lock held all
/// that time the GPU process's other threads waited for it: its main
/// thread could not answer the browser's synchronous message within the
/// 10 s the browser gives it, and the browser killed the GPU process.
/// Meanwhile the process's other Direct3D calls wait for the resources to
/// come back (`wait_for_draw`); its other calls go on.
pub(super) fn off_lock<R>(ctx: &ApiContext, context: u32, work: impl FnOnce(&mut HashMap<u32, Resource>, &Pipeline) -> R) -> Option<R> {
    let (pipeline, resources) = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        let pipeline = state.pipelines.get(&context).cloned()?;
        state.drawing = true;
        (pipeline, std::mem::take(&mut state.resources))
    };
    /// Puts the resources back however the work ends.
    struct Back<'a> {
        ctx: &'a ApiContext,
        resources: HashMap<u32, Resource>,
    }
    impl Drop for Back<'_> {
        fn drop(&mut self) {
            let mut shared = self.ctx.shared.borrow_mut();
            let state = shared.ext.get_mut::<State>();
            // What the exports made meanwhile (a swap chain's buffers):
            // methods waited, so nothing else changed.
            let made = std::mem::take(&mut state.resources);
            state.resources = std::mem::take(&mut self.resources);
            state.resources.extend(made);
            state.drawing = false;
        }
    }
    let mut back = Back { ctx, resources };
    let since = std::time::Instant::now();
    let result = crate::win32::slow::rendering(ctx, || work(&mut back.resources, &pipeline));
    drop(back);
    let ms = since.elapsed().as_millis() as u64;
    if crate::kernel::lock::long_wait_threshold().is_some_and(|t| ms >= t) {
        let target = pipeline.render_targets[0].and_then(|v| ctx.shared.borrow().ext.get::<State>().resources.get(&v.resource).and_then(|r| r.texture()).map(|t| (t.width, t.height)));
        let pid = ctx.shared.borrow().pid;
        eprintln!("[d3d] process {pid:#x}: a draw took {ms} ms, into {target:?}, viewport {:?}, scissor {:?}", pipeline.viewports.first(), pipeline.rasterizer.scissor.then(|| pipeline.scissors.first()).flatten());
    }
    Some(result)
}

/// Before a Direct3D method call: while another thread of the process draws
/// without the lock (`off_lock`), the device's resources are out of the
/// process's state, so the call waits for them, without the lock.
/// With OTW_TRACE_LONG_WAITS=ms, a wait at least that long is logged.
pub(super) fn wait_for_draw(ctx: &ApiContext, thread: u32, name: &str) {
    if !ctx.shared.borrow().ext.get::<State>().drawing {
        return;
    }
    let since = std::time::Instant::now();
    let threshold = crate::kernel::lock::long_wait_threshold();
    let mut told = false;
    while ctx.shared.borrow().ext.get::<State>().drawing {
        crate::kernel::lock::unlocked(|| std::thread::sleep(std::time::Duration::from_millis(1)));
        if !told && threshold.is_some_and(|t| since.elapsed().as_millis() as u64 >= t) {
            told = true;
            let pid = ctx.shared.borrow().pid;
            eprintln!("[d3d] process {pid:#x} thread {thread} still waits for another thread's draw before {name}");
        }
    }
    let ms = since.elapsed().as_millis() as u64;
    if crate::kernel::lock::long_wait_threshold().is_some_and(|t| ms >= t) {
        let pid = ctx.shared.borrow().pid;
        eprintln!("[d3d] process {pid:#x} thread {thread} waited {ms} ms for another thread's draw before {name}");
    }
}

/// OTW_TRACE_D3D_DRAWS: render target 0's pixels before a draw.
fn target_pixels(resources: &HashMap<u32, Resource>, pipeline: &Pipeline) -> Option<Vec<u8>> {
    let v = pipeline.render_targets[0]?;
    resources.get(&v.resource)?.texture().map(|t| t.data[0].clone())
}

/// OTW_TRACE_D3D_DRAWS: what a draw read and how many pixels it changed.
fn trace_draw(resources: &HashMap<u32, Resource>, pipeline: &Pipeline, call: DrawCall, before: Option<Vec<u8>>, started: std::time::Instant) {
    let after = target_pixels(resources, pipeline);
    let changed = match (&before, &after) {
        (Some(b), Some(a)) => b.chunks(4).zip(a.chunks(4)).filter(|(x, y)| x != y).count(),
        _ => usize::MAX,
    };
    let srvs: Vec<String> = pipeline
        .ps
        .resources
        .iter()
        .map(|v| match v.and_then(|v| resources.get(&v.resource).map(|r| (v, r))) {
            Some((v, r)) => match r.texture() {
                Some(t) => format!(
                    "r{}:f{}/{} {}x{}x{} nz{}",
                    v.resource,
                    v.format_of(t),
                    t.format,
                    t.width,
                    t.height,
                    t.array,
                    if matches!(t.format, 60 | 61 | 62 | 65) { t.data.iter().map(|d| d.iter().filter(|&&b| b != 0).count()).sum::<usize>() } else { 0 }
                ),
                None => format!("r{}:buf", v.resource),
            },
            None => "-".into(),
        })
        .collect();
    let rt = pipeline.render_targets[0].and_then(|v| resources.get(&v.resource).and_then(|r| r.texture()).map(|t| format!("r{} f{} {}x{}", v.resource, t.format, t.width, t.height)));
    let b = pipeline.blend.targets[0];
    eprintln!(
        "[d3d-draw] {call:?} rt {rt:?} changed {changed} ms {} srvs {srvs:?} blend {} {:?}/{:?} {:?}/{:?} mask {:x} vp {:?} sc {:?} {} ps {:?}",
        started.elapsed().as_millis(),
        b.enabled,
        b.src_rgb,
        b.dst_rgb,
        b.src_alpha,
        b.dst_alpha,
        b.write_mask,
        pipeline.viewports.first(),
        pipeline.scissors.first(),
        pipeline.rasterizer.scissor,
        pipeline.ps.shader.as_ref().map(|s| s.inputs.len())
    );
}

/// Map: the subresource's contents in the program's memory.
pub(super) fn map(ctx: &ApiContext, memory: &mut dyn GuestMemory, resource_va: u32, subresource: u32, out: u64) -> u64 {
    let Some(id) = resource_id(ctx, resource_va) else { return E_INVALIDARG };
    let (contents, row, depth) = {
        let shared = ctx.shared.borrow();
        match shared.ext.get::<State>().resources.get(&id).map(|r| &r.data) {
            Some(Data::Buffer(b)) => (b.clone(), b.len() as u32, b.len() as u32),
            Some(Data::Texture(t)) => {
                let (mip, _) = t.split(subresource);
                let row = t.row_pitch(mip) as u32;
                let (_, h, _) = t.mip_elements(mip);
                (t.data.get(subresource as usize).cloned().unwrap_or_default(), row, row * h)
            }
            None => return E_INVALIDARG,
        }
    };
    let size = contents.len().max(1) as u32;
    let existing = ctx.shared.borrow().ext.get::<State>().mapped.get(&(id, subresource)).copied();
    let va = match existing {
        Some((va, capacity)) if capacity >= size => va,
        _ => {
            let va = memory.map_region(crate::kernel::memory::POOL_BASE, size).unwrap_or(0);
            if va == 0 {
                return 0x8007_000E; // E_OUTOFMEMORY
            }
            ctx.shared.borrow_mut().ext.get_mut::<State>().mapped.insert((id, subresource), (va, size));
            va
        }
    };
    let _ = memory.write_bytes(va, &contents);
    if out != 0 {
        // D3D11_MAPPED_SUBRESOURCE: pData, RowPitch, DepthPitch (on x64
        // pData is 8 bytes, the pitches at 8 and 12).
        let p = u64::from(ptr(memory));
        let _ = memory.write_ptr_at(out, u64::from(va));
        put_word(memory, out + p, row);
        put_word(memory, out + p + 4, depth);
    }
    S_OK
}

fn unmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, resource_va: u32, subresource: u32) {
    let Some(id) = resource_id(ctx, resource_va) else { return };
    let Some((va, _)) = ctx.shared.borrow().ext.get::<State>().mapped.get(&(id, subresource)).copied() else { return };
    let len = {
        let shared = ctx.shared.borrow();
        match shared.ext.get::<State>().resources.get(&id).map(|r| &r.data) {
            Some(Data::Buffer(b)) => b.len(),
            Some(Data::Texture(t)) => t.data.get(subresource as usize).map_or(0, Vec::len),
            None => 0,
        }
    };
    let Some(contents) = memory.read_bytes(va, len) else { return };
    let mut shared = ctx.shared.borrow_mut();
    match shared.ext.get_mut::<State>().resources.get_mut(&id).map(|r| &mut r.data) {
        Some(Data::Buffer(b)) => b.copy_from_slice(&contents),
        Some(Data::Texture(t)) => {
            if let Some(data) = t.data.get_mut(subresource as usize) {
                data.copy_from_slice(&contents);
            }
        }
        None => {}
    }
}

/// UpdateSubresource: (dst, subresource, box, data, row pitch, depth pitch).
fn update_subresource(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some(id) = resource_id(ctx, p(1)) else { return };
    let (subresource, region, from, pitch, depth_pitch) = (p(2), w(3), w(4), p(5), p(6));
    let region = (region != 0).then(|| words::<6>(memory, region));
    let mut shared = ctx.shared.borrow_mut();
    let Some(resource) = shared.ext.get_mut::<State>().resources.get_mut(&id) else { return };
    match &mut resource.data {
        Data::Buffer(buffer) => {
            let (left, right) = region.map_or((0, buffer.len() as u32), |b| (b[0], b[3]));
            let len = right.saturating_sub(left) as usize;
            if let Some(src) = memory.read_bytes_at(from, len) {
                if let Some(dst) = buffer.get_mut(left as usize..left as usize + len) {
                    dst.copy_from_slice(&src);
                }
            }
        }
        Data::Texture(texture) => {
            let (mip, _) = texture.split(subresource);
            // In elements: a block-compressed texture's box is in texels,
            // its rows are rows of blocks.
            let (w, h, d) = texture.mip_elements(mip);
            let b = texture.block();
            let [left, top, front, right, bottom, back] =
                region.map_or([0, 0, 0, w, h, d], |r| [r[0] / b, r[1] / b, r[2], r[3].div_ceil(b), r[4].div_ceil(b), r[5]]);
            let size = texture.element_size();
            let row = (right.saturating_sub(left)) as usize * size;
            let pitch = if pitch == 0 { row as u32 } else { pitch };
            for z in front..back.min(d) {
                for y in top..bottom.min(h) {
                    let src_at = from + u64::from(z - front) * u64::from(depth_pitch) + u64::from(y - top) * u64::from(pitch);
                    let Some(src) = memory.read_bytes_at(src_at, row) else { continue };
                    let at = texture.offset(mip, left, y, z);
                    if let Some(dst) = texture.data.get_mut(subresource as usize).and_then(|data| data.get_mut(at..at + row)) {
                        dst.copy_from_slice(&src);
                    }
                }
            }
        }
    }
}

/// CopySubresourceRegion / CopyResource / ResolveSubresource.
fn copy_region(ctx: &ApiContext, dst: u32, dst_sub: u32, at: [u32; 3], src: u32, src_sub: u32, region: Option<[u32; 6]>) {
    let (Some(dst), Some(src)) = (resource_id(ctx, dst), resource_id(ctx, src)) else { return };
    let mut shared = ctx.shared.borrow_mut();
    pipeline::copy_region(&mut shared.ext.get_mut::<State>().resources, dst, dst_sub, at, src, src_sub, region);
}

/// GenerateMips: each level the average of the one above (2D).
fn generate_mips(ctx: &ApiContext, view: &View) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(texture) = shared.ext.get_mut::<State>().resources.get_mut(&view.resource).and_then(Resource::texture_mut).filter(|t| !t.is_compressed()) else {
        return;
    };
    let format = view.format_of(texture);
    let size = texture.element_size();
    for slice in 0..texture.array {
        for mip in 1..texture.mips {
            let (w, h, _) = texture.mip_size(mip);
            let (pw, ph, _) = texture.mip_size(mip - 1);
            let parent = texture.data[texture.subresource(mip - 1, slice)].clone();
            let index = texture.subresource(mip, slice);
            for y in 0..h {
                for x in 0..w {
                    let mut sum = [0.0f32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (sx, sy) = ((2 * x + dx).min(pw - 1), (2 * y + dy).min(ph - 1));
                        let at = (sy * pw + sx) as usize * size;
                        let c = format::read_f32(format, &parent[at..at + size]);
                        for i in 0..4 {
                            sum[i] += c[i] / 4.0;
                        }
                    }
                    let at = (y * w + x) as usize * size;
                    format::write_f32(format, sum, &mut texture.data[index][at..at + size]);
                }
            }
        }
    }
}

pub(super) fn context(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // A pointer whole (#2109).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let c = this;
    match method {
        "GetDevice" => {
            let device = device_of(ctx, this).unwrap_or(0);
            give_at(ctx, memory, w(1), device);
            0
        }
        "VSSetConstantBuffers" | "PSSetConstantBuffers" | "GSSetConstantBuffers" | "HSSetConstantBuffers" | "DSSetConstantBuffers"
        | "CSSetConstantBuffers" | "VSSetShaderResources" | "PSSetShaderResources" | "GSSetShaderResources"
        | "HSSetShaderResources" | "DSSetShaderResources" | "CSSetShaderResources" | "VSSetSamplers" | "PSSetSamplers"
        | "GSSetSamplers" | "HSSetSamplers" | "DSSetSamplers" | "CSSetSamplers" => {
            set_stage(ctx, memory, c, method, a);
            0
        }
        "VSSetShader" | "PSSetShader" | "GSSetShader" | "HSSetShader" | "DSSetShader" | "CSSetShader" => {
            let va = p(1);
            let slot: &'static str = match &method[..2] {
                "VS" => "VSShader",
                "PS" => "PSShader",
                "GS" => "GSShader",
                "HS" => "HSShader",
                "DS" => "DSShader",
                _ => "CSShader",
            };
            remember(ctx, c, slot, 0, va);
            let (shader, stream_output) = match object(ctx, va) {
                Some(Object::Shader(_, shader, so)) => (shader, so),
                _ => (None, None),
            };
            // The class instances, one per interface slot: the function
            // table each one's class has there (u32::MAX: none, so its
            // calls do nothing) and its data.
            let size = u64::from(ptr(memory));
            let instances: Vec<u32> = (0..u64::from(p(3).min(256))).map(|slot| if w(2) == 0 { 0 } else { memory.read_ptr_at(w(2) + slot * size).unwrap_or(0) as u32 }).collect();
            let interfaces: Vec<(u32, [u32; 4])> = instances
                .iter()
                .enumerate()
                .map(|(slot, &va)| match object(ctx, va) {
                    Some(Object::ClassInstance(i)) => {
                        let table = shader.as_ref().and_then(|s| s.classes.table(slot as u32, &i.type_name)).unwrap_or(u32::MAX);
                        (table, i.data)
                    }
                    _ => (u32::MAX, [0; 4]),
                })
                .collect();
            let held = instances.clone();
            let old = with_pipeline(ctx, c, |pl| {
                if &method[..2] == "GS" {
                    pl.stream_output = stream_output;
                }
                let stage = stage_mut(pl, &method[..2]);
                stage.shader = shader;
                stage.interfaces = interfaces;
                std::mem::replace(&mut stage.instances, instances)
            })
            .unwrap_or_default();
            rebind(ctx, old.into_iter(), held.into_iter());
            0
        }
        "Draw" => {
            run_draw(ctx, c, DrawCall::Vertices(p(1), p(2), 1, 0));
            0
        }
        "DrawIndexed" => {
            run_draw(ctx, c, DrawCall::Indexed(p(1), p(2), p(3) as i32, 1, 0));
            0
        }
        "DrawInstanced" => {
            run_draw(ctx, c, DrawCall::Vertices(p(1), p(3), p(2), p(4)));
            0
        }
        "DrawIndexedInstanced" => {
            run_draw(ctx, c, DrawCall::Indexed(p(1), p(3), p(4) as i32, p(2), p(5)));
            0
        }
        "DrawInstancedIndirect" | "DrawIndexedInstancedIndirect" => {
            // Arguments from a buffer.
            let Some(id) = resource_id(ctx, p(1)) else { return 0 };
            let args: Vec<u32> = {
                let shared = ctx.shared.borrow();
                let Some(buffer) = shared.ext.get::<State>().resources.get(&id).and_then(Resource::buffer) else { return 0 };
                (0..5).map(|i| le32(buffer, p(2) as usize + i * 4)).collect()
            };
            let call = if method == "DrawInstancedIndirect" {
                DrawCall::Vertices(args[0], args[2], args[1], args[3])
            } else {
                DrawCall::Indexed(args[0], args[2], args[3] as i32, args[1], args[4])
            };
            run_draw(ctx, c, call);
            0
        }
        "DrawAuto" => {
            // As many vertices as stream output wrote into the buffer
            // bound as vertex buffer 0.
            let count = with_pipeline(ctx, c, |pl| pl.vertex_buffers[0]).flatten().map(|vb| {
                let filled = ctx.shared.borrow().ext.get::<State>().resources.get(&vb.resource).map_or(0, |r| r.filled);
                filled.saturating_sub(vb.offset) / vb.stride.max(1)
            });
            if let Some(count) = count {
                run_draw(ctx, c, DrawCall::Vertices(count, 0, 1, 0));
            }
            0
        }
        "Dispatch" | "DispatchIndirect" => {
            let groups = if method == "Dispatch" {
                [p(1), p(2), p(3)]
            } else {
                let shared = ctx.shared.borrow();
                let Some(buffer) = resource_id(ctx, p(1)).and_then(|id| shared.ext.get::<State>().resources.get(&id)).and_then(Resource::buffer) else { return 0 };
                [0, 4, 8].map(|o| le32(buffer, p(2) as usize + o))
            };
            if let Some(Err(error)) = off_lock(ctx, c, |resources, pipeline| pipeline::dispatch(resources, pipeline, groups)) {
                eprintln!("[d3d] {method}: {error}");
            }
            0
        }
        "CSSetUnorderedAccessViews" => {
            // (start, count, views, initial counts)
            let views = set_uavs(ctx, memory, c, "CSUnorderedAccessViews", p(1), p(2), w(3), w(4));
            with_pipeline(ctx, c, |pl| bind_uavs(&mut pl.cs_uavs, views));
            0
        }
        "SOSetTargets" => {
            // (count, buffers, offsets): an offset of -1 appends after
            // what the buffer holds.
            let (count, at, offsets) = (p(1).min(4), w(2), w(3));
            let buffers = pointers(memory, at, count);
            let mut targets = [None; 4];
            for i in 0..4u32 {
                let va = buffers.get(i as usize).copied().unwrap_or(0);
                remember(ctx, c, "SOTargets", i, va);
                let id = resource_id(ctx, va);
                if let Some(id) = id {
                    let offset = if offsets != 0 { word(memory, offsets + 4 * u64::from(i)) } else { 0 };
                    if offset != u32::MAX {
                        if let Some(resource) = ctx.shared.borrow_mut().ext.get_mut::<State>().resources.get_mut(&id) {
                            resource.filled = offset;
                        }
                    }
                }
                targets[i as usize] = id;
            }
            with_pipeline(ctx, c, |pl| pl.so_targets = targets);
            0
        }
        "SOGetTargets" => {
            get_bound(ctx, memory, c, "SOTargets", 0, p(1).min(4), w(2));
            0
        }
        "ClearUnorderedAccessViewUint" | "ClearUnorderedAccessViewFloat" => {
            let Some(view) = view_of(ctx, p(1)) else { return 0 };
            let values = words::<4>(memory, w(2));
            let mut shared = ctx.shared.borrow_mut();
            pipeline::clear_uav(&mut shared.ext.get_mut::<State>().resources, &view, values, method.ends_with("Float"));
            0
        }
        "CopyStructureCount" => {
            // (buffer, offset, UAV): the UAV's hidden counter.
            let (Some(dst), Some(view)) = (resource_id(ctx, p(1)), view_of(ctx, p(3))) else { return 0 };
            let mut shared = ctx.shared.borrow_mut();
            let counter = shared.ext.get_mut::<State>().resources.get(&view.resource).map_or(0, |r| r.counter);
            if let Some(Data::Buffer(bytes)) = shared.ext.get_mut::<State>().resources.get_mut(&dst).map(|r| &mut r.data) {
                if let Some(b) = bytes.get_mut(p(2) as usize..p(2) as usize + 4) {
                    b.copy_from_slice(&counter.to_le_bytes());
                }
            }
            0
        }
        "Map" => map(ctx, memory, p(1), p(2), w(5)),
        "Unmap" => {
            unmap(ctx, memory, p(1), p(2));
            0
        }
        "IASetInputLayout" => {
            remember(ctx, c, "InputLayout", 0, p(1));
            let layout = match object(ctx, p(1)) {
                Some(Object::InputLayout(layout)) => Some(layout),
                _ => None,
            };
            with_pipeline(ctx, c, |pl| pl.layout = layout);
            0
        }
        "IASetVertexBuffers" => {
            let (start, count) = (p(1), p(2).min(16));
            let buffers = pointers(memory, w(3), count);
            let strides: Vec<u32> = (0..count).map(|i| word(memory, w(4) + u64::from(i) * 4)).collect();
            let offsets: Vec<u32> = (0..count).map(|i| word(memory, w(5) + u64::from(i) * 4)).collect();
            let mut bound = Vec::new();
            for (i, &va) in buffers.iter().enumerate() {
                remember(ctx, c, "VertexBuffers", start + i as u32, va);
                bound.push(resource_id(ctx, va).map(|resource| VertexBuffer { resource, stride: strides[i], offset: offsets[i] }));
            }
            with_pipeline(ctx, c, |pl| {
                for (i, vb) in bound.into_iter().enumerate() {
                    if let Some(slot) = pl.vertex_buffers.get_mut(start as usize + i) {
                        *slot = vb;
                    }
                }
            });
            0
        }
        "IASetIndexBuffer" => {
            remember(ctx, c, "IndexBuffer", 0, p(1));
            let buffer = resource_id(ctx, p(1)).map(|id| (id, p(2), p(3)));
            with_pipeline(ctx, c, |pl| pl.index_buffer = buffer);
            0
        }
        "IASetPrimitiveTopology" => {
            with_pipeline(ctx, c, |pl| pl.topology = p(1));
            0
        }
        "Begin" | "End" | "SetPredication" | "ExecuteCommandList" | "Flush" | "SetResourceMinLOD" => 0,
        "GetData" => {
            // Every query is done at once: events signalled, nothing
            // counted (an occlusion query: all samples passed).
            let (data, size) = (w(2), p(3));
            if data != 0 && size > 0 {
                let mut out = vec![0u8; size.min(256) as usize];
                if let Some(Object::Query(desc)) = object(ctx, p(1)) {
                    match le32(&desc, 0) {
                        0 | 7 => out[0] = 1,
                        1 => {
                            let n = out.len().min(8);
                            out[..n].copy_from_slice(&u64::MAX.to_le_bytes()[..n]);
                        }
                        _ => {}
                    }
                }
                let _ = memory.write_bytes_at(data, &out);
            }
            S_OK
        }
        "OMSetRenderTargets" | "OMSetRenderTargetsAndUnorderedAccessViews" => {
            let count = p(1);
            // (count, views, depth, UAV start, UAV count, UAVs, initial
            // counts): the pixel shader's u# are the slots from start.
            if method == "OMSetRenderTargetsAndUnorderedAccessViews" && p(5) != u32::MAX {
                let views = set_uavs(ctx, memory, c, "PSUnorderedAccessViews", p(4), p(5), w(6), w(7));
                with_pipeline(ctx, c, |pl| {
                    pl.ps_uavs.clear();
                    bind_uavs(&mut pl.ps_uavs, views);
                });
            }
            if count != u32::MAX {
                let views = pointers(memory, w(2), count.min(8));
                let dsv = p(3);
                let mut targets: [Option<View>; 8] = [None; 8];
                for i in 0..8u32 {
                    let va = views.get(i as usize).copied().unwrap_or(0);
                    remember(ctx, c, "RenderTargets", i, va);
                    targets[i as usize] = view_of(ctx, va);
                }
                remember(ctx, c, "DepthStencil", 0, dsv);
                let depth = view_of(ctx, dsv);
                with_pipeline(ctx, c, |pl| {
                    pl.render_targets = targets;
                    pl.depth_stencil = depth;
                });
            }
            0
        }
        "OMSetBlendState" => {
            remember(ctx, c, "Blend", 0, p(1));
            let state = match object(ctx, p(1)) {
                Some(Object::Blend(s, _)) => s,
                _ => BlendState::default(),
            };
            let factor = if w(2) != 0 { floats::<4>(memory, w(2)) } else { [1.0; 4] };
            with_pipeline(ctx, c, |pl| {
                pl.blend = state;
                pl.blend_factor = factor;
            });
            0
        }
        "OMSetDepthStencilState" => {
            remember(ctx, c, "DepthStencilState", 0, p(1));
            let state = match object(ctx, p(1)) {
                Some(Object::DepthStencil(s, _)) => s,
                _ => DepthStencilState::default(),
            };
            let reference = p(2);
            with_pipeline(ctx, c, |pl| {
                pl.depth_state = state;
                pl.stencil_ref = reference;
            });
            0
        }
        "RSSetState" => {
            remember(ctx, c, "Rasterizer", 0, p(1));
            let state = match object(ctx, p(1)) {
                Some(Object::Rasterizer(s, _)) => s,
                _ => RasterizerState::default(),
            };
            with_pipeline(ctx, c, |pl| pl.rasterizer = state);
            0
        }
        "RSSetViewports" => {
            let viewports: Vec<[f32; 6]> = (0..u64::from(p(1).min(16))).map(|i| floats::<6>(memory, w(2) + i * 24)).collect();
            with_pipeline(ctx, c, |pl| pl.viewports = viewports);
            0
        }
        "RSSetScissorRects" => {
            let rects: Vec<[i32; 4]> = (0..u64::from(p(1).min(16))).map(|i| words::<4>(memory, w(2) + i * 16).map(|v| v as i32)).collect();
            with_pipeline(ctx, c, |pl| pl.scissors = rects);
            0
        }
        "CopySubresourceRegion" => {
            // (dst, dst sub, x, y, z, src, src sub, box)
            let region = (w(8) != 0).then(|| words::<6>(memory, w(8)));
            copy_region(ctx, p(1), p(2), [p(3), p(4), p(5)], p(6), p(7), region);
            0
        }
        "CopyResource" => {
            let subresources = {
                let shared = ctx.shared.borrow();
                resource_id(ctx, p(2))
                    .and_then(|id| shared.ext.get::<State>().resources.get(&id).map(|r| match &r.data {
                        Data::Texture(t) => t.data.len() as u32,
                        Data::Buffer(_) => 1,
                    }))
                    .unwrap_or(0)
            };
            for sub in 0..subresources {
                copy_region(ctx, p(1), sub, [0; 3], p(2), sub, None);
            }
            0
        }
        "ResolveSubresource" => {
            copy_region(ctx, p(1), p(2), [0; 3], p(3), p(4), None);
            0
        }
        // ID3D11DeviceContext1's copies take D3D11_COPY_FLAGS after the
        // same arguments: no overwrite and discard promise only that the
        // program does not mind, which a copy made at once keeps (#1873).
        "UpdateSubresource" | "UpdateSubresource1" => {
            update_subresource(ctx, memory, a);
            0
        }
        "CopySubresourceRegion1" => {
            let region = (w(8) != 0).then(|| words::<6>(memory, w(8)));
            copy_region(ctx, p(1), p(2), [p(3), p(4), p(5)], p(6), p(7), region);
            0
        }
        // What a discarded resource or view holds is undefined after it:
        // keeping it is one of the answers.
        "DiscardResource" | "DiscardView" | "DiscardView1" => 0,
        "VSSetConstantBuffers1" | "PSSetConstantBuffers1" | "GSSetConstantBuffers1" | "HSSetConstantBuffers1"
        | "DSSetConstantBuffers1" | "CSSetConstantBuffers1" => {
            // (start, count, buffers, &first constants, &constant counts):
            // bound as *SetConstantBuffers binds them, each read from its
            // first constant (16 bytes each) on. The counts only bound
            // what the shader may read, which its own declarations do.
            set_stage(ctx, memory, c, &method[..method.len() - 1], a);
            let (start, count, firsts) = (p(1), p(2), w(4));
            if firsts != 0 && start.checked_add(count).is_some_and(|end| end <= SLOTS) {
                let values: Vec<u32> = (0..u64::from(count.min(128))).map(|i| word(memory, firsts + i * 4)).collect();
                with_pipeline(ctx, c, |pl| {
                    let stage = stage_mut(pl, &method[..2]);
                    for (i, first) in values.into_iter().enumerate() {
                        if let Some(Some(cb)) = stage.constants.get_mut(start as usize + i) {
                            cb.first = first;
                        }
                    }
                });
            }
            0
        }
        "VSGetConstantBuffers1" | "PSGetConstantBuffers1" | "GSGetConstantBuffers1" | "HSGetConstantBuffers1"
        | "DSGetConstantBuffers1" | "CSGetConstantBuffers1" => {
            // (start, count, &buffers, &first constants, &constant counts),
            // each array optional: a buffer bound by *SetConstantBuffers
            // starts at 0 and has 4096 constants.
            let (start, count) = (p(1), p(2).min(128));
            get_bound(ctx, memory, c, bound_slot(&method[..method.len() - 1]), start, count, w(3));
            let firsts: Vec<Option<u32>> = with_pipeline(ctx, c, |pl| {
                let stage = stage_mut(pl, &method[..2]);
                (start..start.saturating_add(count)).map(|i| stage.constants.get(i as usize).copied().flatten().map(|cb| cb.first)).collect()
            })
            .unwrap_or_default();
            for (i, first) in firsts.into_iter().enumerate() {
                if w(4) != 0 {
                    put_word(memory, w(4) + i as u64 * 4, first.unwrap_or(0));
                }
                if w(5) != 0 {
                    put_word(memory, w(5) + i as u64 * 4, if first.is_some() { 4096 } else { 0 });
                }
            }
            0
        }
        "ClearView" => {
            // (view, colour, rects, count): a render target view with no
            // rectangles is cleared whole, as ClearRenderTargetView does.
            // The device says it has no ClearView (D3D11_FEATURE_D3D11_
            // OPTIONS), so a program asks for rectangles only after
            // ignoring that; those are not cleared.
            if p(4) == 0 {
                if let Some(view) = view_of(ctx, p(1)) {
                    let color = floats::<4>(memory, w(2));
                    let mut shared = ctx.shared.borrow_mut();
                    pipeline::clear_render_target(&mut shared.ext.get_mut::<State>().resources, &view, color);
                }
            } else if trace() {
                eprintln!("[d3d] Context.ClearView of {} rectangles: not done", p(4));
            }
            0
        }
        "SwapDeviceContextState" => {
            // (state, &previous): no device context states are made
            // (CreateDeviceContextState fails).
            put_ptr_at(memory, w(2), 0);
            0
        }
        "ClearRenderTargetView" => {
            let Some(view) = view_of(ctx, p(1)) else { return 0 };
            let color = floats::<4>(memory, w(2));
            let mut shared = ctx.shared.borrow_mut();
            pipeline::clear_render_target(&mut shared.ext.get_mut::<State>().resources, &view, color);
            0
        }
        "ClearDepthStencilView" => {
            // (this, view, flags, depth (XMM3 on x64, S0 on ARM64, a
            // stack slot for a 32-bit program), stencil)
            let Some(view) = view_of(ctx, p(1)) else { return 0 };
            let arm64 = memory.is_arm64();
            let (depth, stencil) = if ptr(memory) == 4 {
                (f32::from_bits(p(3)), p(4) as u8)
            } else {
                (f32::from_bits(memory.xmm(if arm64 { 0 } else { 3 }) as u32), p(if arm64 { 3 } else { 4 }) as u8)
            };
            let mut shared = ctx.shared.borrow_mut();
            pipeline::clear_depth_stencil(&mut shared.ext.get_mut::<State>().resources, &view, p(2), depth, stencil);
            0
        }
        "GenerateMips" => {
            if let Some(view) = view_of(ctx, p(1)) {
                generate_mips(ctx, &view);
            }
            0
        }
        "GetResourceMinLOD" => 0,
        // What was set.
        "VSGetShader" | "PSGetShader" | "GSGetShader" | "HSGetShader" | "DSGetShader" | "CSGetShader" => {
            let slot: &'static str = match &method[..2] {
                "VS" => "VSShader",
                "PS" => "PSShader",
                "GS" => "GSShader",
                "HS" => "HSShader",
                "DS" => "DSShader",
                _ => "CSShader",
            };
            let va = recalled(ctx, c, slot, 0);
            give_at(ctx, memory, w(1), va);
            // The class instances: *pNumClassInstances in is how many
            // ppClassInstances has room for, out how many were set (all
            // of them when there is no array to fill).
            let instances = with_pipeline(ctx, c, |pl| stage_mut(pl, &method[..2]).instances.clone()).unwrap_or_default();
            if w(3) != 0 {
                if w(2) != 0 {
                    let room = word(memory, w(3));
                    let size = u64::from(ptr(memory));
                    for (i, &va) in instances.iter().take(room as usize).enumerate() {
                        give_at(ctx, memory, w(2) + i as u64 * size, va);
                    }
                }
                put_word(memory, w(3), instances.len() as u32);
            }
            0
        }
        "VSGetConstantBuffers" | "PSGetConstantBuffers" | "GSGetConstantBuffers" | "VSGetShaderResources" | "PSGetShaderResources"
        | "GSGetShaderResources" | "VSGetSamplers" | "PSGetSamplers" | "GSGetSamplers" | "HSGetConstantBuffers"
        | "DSGetConstantBuffers" | "CSGetConstantBuffers" | "HSGetShaderResources" | "DSGetShaderResources"
        | "CSGetShaderResources" | "HSGetSamplers" | "DSGetSamplers" | "CSGetSamplers" => {
            get_bound(ctx, memory, c, bound_slot(method), p(1), p(2), w(3));
            0
        }
        "CSGetUnorderedAccessViews" => {
            get_bound(ctx, memory, c, "CSUnorderedAccessViews", p(1), p(2), w(3));
            0
        }
        "IAGetInputLayout" => {
            let va = recalled(ctx, c, "InputLayout", 0);
            give_at(ctx, memory, w(1), va);
            0
        }
        "IAGetVertexBuffers" => {
            let (start, count) = (p(1), p(2).min(16));
            let bound = with_pipeline(ctx, c, |pl| pl.vertex_buffers).unwrap_or_default();
            get_bound(ctx, memory, c, "VertexBuffers", start, count, w(3));
            for i in 0..count {
                let vb = bound.get((start + i) as usize).copied().flatten().unwrap_or_default();
                if w(4) != 0 {
                    put_word(memory, w(4) + u64::from(i) * 4, vb.stride);
                }
                if w(5) != 0 {
                    put_word(memory, w(5) + u64::from(i) * 4, vb.offset);
                }
            }
            0
        }
        "IAGetIndexBuffer" => {
            let va = recalled(ctx, c, "IndexBuffer", 0);
            give_at(ctx, memory, w(1), va);
            let (format, offset) = with_pipeline(ctx, c, |pl| pl.index_buffer.map_or((0, 0), |b| (b.1, b.2))).unwrap_or((0, 0));
            if w(2) != 0 {
                put_word(memory, w(2), format);
            }
            if w(3) != 0 {
                put_word(memory, w(3), offset);
            }
            0
        }
        "IAGetPrimitiveTopology" => {
            let topology = with_pipeline(ctx, c, |pl| pl.topology).unwrap_or(0);
            if w(1) != 0 {
                put_word(memory, w(1), topology);
            }
            0
        }
        "OMGetRenderTargets" | "OMGetRenderTargetsAndUnorderedAccessViews" => {
            get_bound(ctx, memory, c, "RenderTargets", 0, p(1).min(8), w(2));
            let dsv = recalled(ctx, c, "DepthStencil", 0);
            give_at(ctx, memory, w(3), dsv);
            0
        }
        "OMGetBlendState" => {
            give_at(ctx, memory, w(1), recalled(ctx, c, "Blend", 0));
            let (factor, _) = with_pipeline(ctx, c, |pl| (pl.blend_factor, 0)).unwrap_or(([1.0; 4], 0));
            if w(2) != 0 {
                for (i, v) in factor.iter().enumerate() {
                    put_word(memory, w(2) + i as u64 * 4, v.to_bits());
                }
            }
            if w(3) != 0 {
                put_word(memory, w(3), u32::MAX);
            }
            0
        }
        "OMGetDepthStencilState" => {
            give_at(ctx, memory, w(1), recalled(ctx, c, "DepthStencilState", 0));
            let reference = with_pipeline(ctx, c, |pl| pl.stencil_ref).unwrap_or(0);
            if w(2) != 0 {
                put_word(memory, w(2), reference);
            }
            0
        }
        "RSGetState" => {
            give_at(ctx, memory, w(1), recalled(ctx, c, "Rasterizer", 0));
            0
        }
        "RSGetViewports" | "RSGetScissorRects" => {
            let (count_at, out) = (w(1), w(2));
            let items: Vec<Vec<u8>> = with_pipeline(ctx, c, |pl| {
                if method == "RSGetViewports" {
                    pl.viewports.iter().map(|v| v.iter().flat_map(|f| f.to_le_bytes()).collect()).collect()
                } else {
                    pl.scissors.iter().map(|r| r.iter().flat_map(|v| v.to_le_bytes()).collect()).collect()
                }
            })
            .unwrap_or_default();
            if count_at == 0 {
                return 0;
            }
            let capacity = word(memory, count_at);
            if out != 0 {
                let size = if method == "RSGetViewports" { 24 } else { 16 };
                for (i, item) in items.iter().take(capacity as usize).enumerate() {
                    let _ = memory.write_bytes_at(out + i as u64 * size, item);
                }
            } else {
                put_word(memory, count_at, items.len() as u32);
            }
            0
        }
        "GetPredication" => {
            // (&predicate, &value): none set.
            put_ptr_at(memory, w(1), 0);
            0
        }
        "ClearState" => {
            unbind_all(ctx, c);
            with_pipeline(ctx, c, |pl| *pl = Pipeline::default());
            0
        }
        "GetType" | "GetContextFlags" => 0,
        "FinishCommandList" => {
            put_ptr_at(memory, w(2), 0);
            DXGI_ERROR_INVALID_CALL
        }
        _ => {
            if trace() {
                eprintln!("[d3d] Context.{method}: not implemented");
            }
            0
        }
    }
}

#[cfg(test)]
#[path = "context/high_tests.rs"]
mod high_tests;
