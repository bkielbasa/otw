//! ID3D11DeviceContext's methods take a 64-bit program's pointers whole
//! (#2109): they cut their whole arguments (`p(N)`), so the arrays of
//! views, buffers, samplers and class instances a program binds, the
//! strides and offsets, viewports, rectangles, colours, boxes, the data
//! UpdateSubresource copies, Map's D3D11_MAPPED_SUBRESOURCE and every out
//! of the Get methods above 4 GiB were read and written at their low
//! halves (one at 0x8_0000_0000 at 0, taken for NULL). Each method is
//! called as the program calls it, every pointer at 0x8_0000_0000 and up;
//! an object in an array or an out is 8 bytes; nothing is written in the
//! low 64 KiB.
//!
//! The SDK's x64 layouts relied on: D3D11_MAPPED_SUBRESOURCE { pData 0,
//! RowPitch 8, DepthPitch 12 }, 16 bytes; D3D11_VIEWPORT six FLOATs;
//! D3D11_RECT and D3D11_BOX: LONGs and UINTs only; the arrays of interface
//! pointers (ppShaderResourceViews, ppVertexBuffers, ...) 8 bytes an
//! element, the UINT arrays (pStrides, pOffsets, pUAVInitialCounts) 4.

use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn invoke(ctx: &ApiContext, m: &mut High, kind: Kind, method: &str, args: &[u64]) -> u64 {
    let outcome = super::super::call(ctx, m, &format!("{}{method}", com::prefix(kind)), args).unwrap();
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn data_of(ctx: &ApiContext, va: u32) -> Vec<u8> {
    let id = resource_id(ctx, va).unwrap();
    let shared = ctx.shared.borrow();
    match &shared.ext.get::<State>().resources.get(&id).unwrap().data {
        Data::Buffer(data) => data.clone(),
        Data::Texture(texture) => texture.data[0].clone(),
    }
}

fn pipeline_of(ctx: &ApiContext, context: u32) -> Pipeline {
    ctx.shared.borrow().ext.get::<State>().pipelines[&context].clone()
}

/// A device, its immediate context and what is bound in the tests: two
/// 16-byte buffers (the first holding 1..=16), a 2x2 BGRA texture and a
/// render target and a shader resource view of it; their descriptions
/// below 4 GiB (they are the device's, not this file's).
struct Scene {
    ctx: ApiContext,
    m: High,
    context: u32,
    buffers: [u32; 2],
    texture: u32,
    rtv: u32,
    srv: u32,
}

fn scene() -> Scene {
    let (ctx, mut m) = x64();
    let (device, context) = super::super::create_device(&ctx, &mut m, 0);
    let make = |m: &mut High, method: &str, args: &[u64], out: u64| {
        let mut all = vec![u64::from(device)];
        all.extend(args);
        all.push(out);
        assert_eq!(invoke(&ctx, m, Kind::Device, method, &all), S_OK, "{method}");
        m.read_u64_at(out).unwrap() as u32
    };
    const LOW: u64 = 0x5000_0000;
    m.write_bytes_at(LOW, &words(&[16, 0, 0x81, 0, 0, 0])).unwrap();
    m.write_bytes_at(LOW + 0x100, &(1..=16).collect::<Vec<u8>>()).unwrap();
    m.write_u64_at(LOW + 0x200, LOW + 0x100).unwrap();
    let first = make(&mut m, "CreateBuffer", &[LOW, LOW + 0x200], LOW + 0x300);
    let second = make(&mut m, "CreateBuffer", &[LOW, 0], LOW + 0x308);
    m.write_bytes_at(LOW + 0x400, &words(&[2, 2, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, 0x28, 0, 0])).unwrap();
    let texture = make(&mut m, "CreateTexture2D", &[LOW + 0x400, 0], LOW + 0x500);
    let rtv = make(&mut m, "CreateRenderTargetView", &[u64::from(texture), 0], LOW + 0x508);
    let srv = make(&mut m, "CreateShaderResourceView", &[u64::from(texture), 0], LOW + 0x510);
    Scene { ctx, m, context, buffers: [first, second], texture, rtv, srv }
}

impl Scene {
    fn call(&mut self, method: &str, args: &[u64]) -> u64 {
        let mut all = vec![u64::from(self.context)];
        all.extend(args);
        invoke(&self.ctx, &mut self.m, Kind::Context, method, &all)
    }
}

#[test]
fn views_buffers_and_samplers_are_bound_from_arrays_of_8_byte_pointers_and_come_back_so() {
    let mut s = scene();
    let (srv, rtv, [buffer, _]) = (s.srv, s.rtv, s.buffers);
    // Two shader resource views, the array at the heap's start (low half
    // 0), the second slot empty: its out is 0 in all 8 bytes.
    s.m.write_u64_at(HEAP, u64::from(srv)).unwrap();
    s.m.write_u64_at(HEAP + 8, 0).unwrap();
    s.call("PSSetShaderResources", &[0, 2, HEAP]);
    assert!(pipeline_of(&s.ctx, s.context).ps.resources[0].is_some());
    s.m.write_bytes_at(HEAP + 0x100, &[0xEE; 16]).unwrap();
    s.call("PSGetShaderResources", &[0, 2, HEAP + 0x100]);
    assert_eq!((s.m.read_u64_at(HEAP + 0x100), s.m.read_u64_at(HEAP + 0x108)), (Some(u64::from(srv)), Some(0)));
    // A constant buffer bound with its first constant, read back whole.
    s.m.write_u64_at(HEAP + 0x200, u64::from(buffer)).unwrap();
    s.m.write_bytes_at(HEAP + 0x210, &words(&[16])).unwrap();
    s.m.write_bytes_at(HEAP + 0x220, &words(&[16])).unwrap();
    s.call("VSSetConstantBuffers1", &[0, 1, HEAP + 0x200, HEAP + 0x210, HEAP + 0x220]);
    assert_eq!(pipeline_of(&s.ctx, s.context).vs.constants[0].map(|cb| cb.first), Some(16));
    s.m.write_bytes_at(HEAP + 0x300, &[0xEE; 16]).unwrap();
    s.call("VSGetConstantBuffers1", &[0, 1, HEAP + 0x300, HEAP + 0x308, HEAP + 0x30C]);
    assert_eq!(s.m.read_u64_at(HEAP + 0x300), Some(u64::from(buffer)));
    assert_eq!((s.m.read_u32_at(HEAP + 0x308), s.m.read_u32_at(HEAP + 0x30C)), (Some(16), Some(4096)));
    // The render target, from an array up there; read back with the
    // depth-stencil's out, none bound: 0 in all 8 bytes.
    s.m.write_u64_at(HEAP + 0x400, u64::from(rtv)).unwrap();
    s.call("OMSetRenderTargets", &[1, HEAP + 0x400, 0]);
    assert!(pipeline_of(&s.ctx, s.context).render_targets[0].is_some());
    s.m.write_bytes_at(HEAP + 0x500, &[0xEE; 24]).unwrap();
    s.call("OMGetRenderTargets", &[1, HEAP + 0x500, HEAP + 0x510]);
    assert_eq!((s.m.read_u64_at(HEAP + 0x500), s.m.read_u64_at(HEAP + 0x510)), (Some(u64::from(rtv)), Some(0)));
    // No array for the render targets (only the depth-stencil asked for):
    // nothing written for them, not at 8, 16, ...
    s.call("OMGetRenderTargets", &[4, 0, HEAP + 0x510]);
    low_half_untouched(&s.m);
}

#[test]
fn vertex_buffers_their_strides_and_offsets_and_stream_output_targets_are_read_and_written_whole() {
    let mut s = scene();
    let [buffer, other] = s.buffers;
    s.m.write_u64_at(HEAP, u64::from(buffer)).unwrap();
    s.m.write_u64_at(HEAP + 8, u64::from(other)).unwrap();
    s.m.write_bytes_at(HEAP + 0x100, &words(&[12, 8])).unwrap();
    s.m.write_bytes_at(HEAP + 0x200, &words(&[4, 0])).unwrap();
    s.call("IASetVertexBuffers", &[0, 2, HEAP, HEAP + 0x100, HEAP + 0x200]);
    let bound: Vec<(u32, u32)> = pipeline_of(&s.ctx, s.context).vertex_buffers[..2].iter().map(|vb| vb.map_or((0, 0), |vb| (vb.stride, vb.offset))).collect();
    assert_eq!(bound, [(12, 4), (8, 0)]);
    s.m.write_bytes_at(HEAP + 0x300, &[0xEE; 16]).unwrap();
    s.call("IAGetVertexBuffers", &[0, 2, HEAP + 0x300, HEAP + 0x400, HEAP + 0x500]);
    assert_eq!((s.m.read_u64_at(HEAP + 0x300), s.m.read_u64_at(HEAP + 0x308)), (Some(u64::from(buffer)), Some(u64::from(other))));
    assert_eq!(s.m.read_bytes_at(HEAP + 0x400, 8).unwrap(), words(&[12, 8]));
    assert_eq!(s.m.read_bytes_at(HEAP + 0x500, 8).unwrap(), words(&[4, 0]));
    // The index buffer's format and offset, the topology.
    s.call("IASetIndexBuffer", &[u64::from(buffer), 57, 2]);
    s.call("IASetPrimitiveTopology", &[4]);
    s.call("IAGetIndexBuffer", &[HEAP + 0x600, HEAP + 0x608, HEAP + 0x60C]);
    assert_eq!(s.m.read_u64_at(HEAP + 0x600), Some(u64::from(buffer)));
    assert_eq!((s.m.read_u32_at(HEAP + 0x608), s.m.read_u32_at(HEAP + 0x60C)), (Some(57), Some(2)));
    s.call("IAGetPrimitiveTopology", &[HEAP + 0x700]);
    assert_eq!(s.m.read_u32_at(HEAP + 0x700), Some(4));
    // Stream output into the second buffer from offset 8.
    s.m.write_u64_at(HEAP + 0x800, u64::from(other)).unwrap();
    s.m.write_bytes_at(HEAP + 0x810, &words(&[8])).unwrap();
    s.call("SOSetTargets", &[1, HEAP + 0x800, HEAP + 0x810]);
    let id = resource_id(&s.ctx, other).unwrap();
    assert_eq!(s.ctx.shared.borrow().ext.get::<State>().resources[&id].filled, 8);
    s.m.write_bytes_at(HEAP + 0x900, &[0xEE; 8]).unwrap();
    s.call("SOGetTargets", &[1, HEAP + 0x900]);
    assert_eq!(s.m.read_u64_at(HEAP + 0x900), Some(u64::from(other)));
    low_half_untouched(&s.m);
}

#[test]
fn unordered_access_views_take_their_initial_counts_and_clear_values_from_above_4_gib() {
    let mut s = scene();
    let buffer = s.buffers[1];
    let id = resource_id(&s.ctx, buffer).unwrap();
    let view = View { resource: id, format: 42, dimension: 1, elements: 4, flags: 4, ..Default::default() };
    let uav = new_object(&s.ctx, &mut s.m, Object::View { kind: Kind::UnorderedAccessView, view, resource: buffer, desc: Vec::new() });
    s.m.write_u64_at(HEAP, u64::from(uav)).unwrap();
    s.m.write_bytes_at(HEAP + 0x10, &words(&[7])).unwrap();
    s.call("CSSetUnorderedAccessViews", &[0, 1, HEAP, HEAP + 0x10]);
    assert_eq!(s.ctx.shared.borrow().ext.get::<State>().resources[&id].counter, 7);
    assert!(pipeline_of(&s.ctx, s.context).cs_uavs[0].is_some());
    s.m.write_bytes_at(HEAP + 0x100, &[0xEE; 8]).unwrap();
    s.call("CSGetUnorderedAccessViews", &[0, 1, HEAP + 0x100]);
    assert_eq!(s.m.read_u64_at(HEAP + 0x100), Some(u64::from(uav)));
    // The pixel stage's through OMSetRenderTargetsAndUnorderedAccessViews.
    s.m.write_bytes_at(HEAP + 0x20, &words(&[3])).unwrap();
    s.call("OMSetRenderTargetsAndUnorderedAccessViews", &[u64::from(u32::MAX), 0, 0, 1, 1, HEAP, HEAP + 0x20]);
    assert_eq!(s.ctx.shared.borrow().ext.get::<State>().resources[&id].counter, 3);
    assert!(pipeline_of(&s.ctx, s.context).ps_uavs.get(1).copied().flatten().is_some());
    // Cleared with four UINTs at the heap's start.
    s.m.write_bytes_at(HEAP + 0x200, &words(&[0x0101_0101, 0, 0, 0])).unwrap();
    s.call("ClearUnorderedAccessViewUint", &[u64::from(uav), HEAP + 0x200]);
    assert_eq!(data_of(&s.ctx, buffer), words(&[0x0101_0101; 4]));
    low_half_untouched(&s.m);
}

#[test]
fn map_writes_its_mapped_subresource_whole_and_the_copies_read_their_data_and_boxes_from_above_4_gib() {
    let mut s = scene();
    let [buffer, other] = s.buffers;
    // D3D11_MAPPED_SUBRESOURCE at the heap's start: pData 8 bytes, the
    // pitches at 8 and 12.
    s.m.write_bytes_at(HEAP, &[0xEE; 16]).unwrap();
    assert_eq!(s.call("Map", &[u64::from(buffer), 0, 4, 0, HEAP]), S_OK);
    let data = s.m.read_u64_at(HEAP).unwrap();
    assert!(data != 0 && data < 1 << 32, "pData whole: {data:#x}");
    assert_eq!((s.m.read_u32_at(HEAP + 8), s.m.read_u32_at(HEAP + 12)), (Some(16), Some(16)));
    assert_eq!(s.m.read_bytes_at(data, 16).unwrap(), (1..=16).collect::<Vec<u8>>());
    s.m.write_bytes_at(data, &[0x55; 4]).unwrap();
    s.call("Unmap", &[u64::from(buffer), 0]);
    assert_eq!(data_of(&s.ctx, buffer)[..5], [0x55, 0x55, 0x55, 0x55, 5]);
    // UpdateSubresource: bytes 4..12 from up there, through a box up there.
    s.m.write_bytes_at(HEAP + 0x100, &words(&[4, 0, 0, 12, 1, 1])).unwrap();
    s.m.write_bytes_at(HEAP + 0x200, &[0xA0; 8]).unwrap();
    s.call("UpdateSubresource", &[u64::from(other), 0, HEAP + 0x100, HEAP + 0x200, 0, 0]);
    assert_eq!(data_of(&s.ctx, other), [vec![0; 4], vec![0xA0; 8], vec![0; 4]].concat());
    // CopySubresourceRegion: the first buffer's bytes 8..12 to the
    // second's 0, the box up there.
    s.m.write_bytes_at(HEAP + 0x300, &words(&[8, 0, 0, 12, 1, 1])).unwrap();
    s.call("CopySubresourceRegion", &[u64::from(other), 0, 0, 0, 0, u64::from(buffer), 0, HEAP + 0x300]);
    assert_eq!(data_of(&s.ctx, other)[..4], [9, 10, 11, 12]);
    s.m.write_bytes_at(HEAP + 0x400, &words(&[12, 0, 0, 16, 1, 1])).unwrap();
    s.call("CopySubresourceRegion1", &[u64::from(other), 0, 12, 0, 0, u64::from(buffer), 0, HEAP + 0x400, 0]);
    assert_eq!(data_of(&s.ctx, other)[12..], [13, 14, 15, 16]);
    // A texture's rows from up there, 16 bytes apart.
    s.m.write_bytes_at(HEAP + 0x1000, &[0xAA; 8]).unwrap();
    s.m.write_bytes_at(HEAP + 0x1010, &[0xBB; 8]).unwrap();
    s.call("UpdateSubresource1", &[u64::from(s.texture), 0, 0, HEAP + 0x1000, 16, 0, 0]);
    assert_eq!(data_of(&s.ctx, s.texture), [[0xAA; 8], [0xBB; 8]].concat());
    low_half_untouched(&s.m);
}

#[test]
fn viewports_rectangles_colours_and_the_states_outs_are_read_and_written_whole() {
    let mut s = scene();
    let viewport = [1.0, 2.0, 30.0, 40.0, 0.0, 1.0];
    s.m.write_bytes_at(HEAP, &floats(&viewport)).unwrap();
    s.call("RSSetViewports", &[1, HEAP]);
    assert_eq!(pipeline_of(&s.ctx, s.context).viewports, [viewport]);
    s.m.write_bytes_at(HEAP + 0x40, &words(&[1, 2, 3, 4])).unwrap();
    s.call("RSSetScissorRects", &[1, HEAP + 0x40]);
    assert_eq!(pipeline_of(&s.ctx, s.context).scissors, [[1, 2, 3, 4]]);
    // How many, then the viewport itself.
    s.m.write_bytes_at(HEAP + 0x100, &words(&[0])).unwrap();
    s.call("RSGetViewports", &[HEAP + 0x100, 0]);
    assert_eq!(s.m.read_u32_at(HEAP + 0x100), Some(1));
    s.call("RSGetViewports", &[HEAP + 0x100, HEAP + 0x200]);
    assert_eq!(s.m.read_bytes_at(HEAP + 0x200, 24).unwrap(), floats(&viewport));
    s.call("RSGetScissorRects", &[HEAP + 0x100, HEAP + 0x300]);
    assert_eq!(s.m.read_bytes_at(HEAP + 0x300, 16).unwrap(), words(&[1, 2, 3, 4]));
    // The blend factor in and out, the sample mask out, the stencil
    // reference out; no states bound: the objects' outs 0 in 8 bytes.
    s.m.write_bytes_at(HEAP + 0x400, &floats(&[0.25, 0.5, 0.75, 1.0])).unwrap();
    s.call("OMSetBlendState", &[0, HEAP + 0x400, u64::from(u32::MAX)]);
    assert_eq!(pipeline_of(&s.ctx, s.context).blend_factor, [0.25, 0.5, 0.75, 1.0]);
    s.m.write_bytes_at(HEAP + 0x500, &[0xEE; 0x30]).unwrap();
    s.call("OMGetBlendState", &[HEAP + 0x500, HEAP + 0x510, HEAP + 0x520]);
    assert_eq!(s.m.read_u64_at(HEAP + 0x500), Some(0));
    assert_eq!(s.m.read_bytes_at(HEAP + 0x510, 16).unwrap(), floats(&[0.25, 0.5, 0.75, 1.0]));
    assert_eq!(s.m.read_u32_at(HEAP + 0x520), Some(u32::MAX));
    s.call("OMSetDepthStencilState", &[0, 5]);
    s.call("OMGetDepthStencilState", &[HEAP + 0x600, HEAP + 0x608]);
    assert_eq!((s.m.read_u64_at(HEAP + 0x600), s.m.read_u32_at(HEAP + 0x608)), (Some(0), Some(5)));
    s.m.write_bytes_at(HEAP + 0x700, &[0xEE; 8]).unwrap();
    s.call("RSGetState", &[HEAP + 0x700]);
    s.call("GetPredication", &[HEAP + 0x708, 0]);
    assert_eq!((s.m.read_u64_at(HEAP + 0x700), s.m.read_u64_at(HEAP + 0x708)), (Some(0), Some(0)));
    // The render target cleared with a colour at the heap's start of a
    // page: blue in BGRA.
    s.m.write_bytes_at(HEAP + 0x1000, &floats(&[0.0, 0.0, 1.0, 1.0])).unwrap();
    s.call("ClearRenderTargetView", &[u64::from(s.rtv), HEAP + 0x1000]);
    assert_eq!(data_of(&s.ctx, s.texture)[..4], [0xFF, 0, 0, 0xFF]);
    s.m.write_bytes_at(HEAP + 0x1010, &floats(&[1.0, 0.0, 0.0, 1.0])).unwrap();
    s.call("ClearView", &[u64::from(s.rtv), HEAP + 0x1010, 0, 0]);
    assert_eq!(data_of(&s.ctx, s.texture)[..4], [0, 0, 0xFF, 0xFF]);
    low_half_untouched(&s.m);
}

#[test]
fn the_device_shaders_queries_and_the_other_outs_are_written_whole() {
    let mut s = scene();
    s.m.write_bytes_at(HEAP, &[0xEE; 8]).unwrap();
    s.call("GetDevice", &[HEAP]);
    let device = s.m.read_u64_at(HEAP).unwrap();
    assert!(device != 0 && device < 1 << 32, "the device, whole: {device:#x}");
    // No shader set: its out and the count of its class instances.
    s.m.write_bytes_at(HEAP + 0x100, &[0xEE; 8]).unwrap();
    s.m.write_bytes_at(HEAP + 0x110, &words(&[4])).unwrap();
    s.call("PSGetShader", &[HEAP + 0x100, HEAP + 0x108, HEAP + 0x110]);
    assert_eq!((s.m.read_u64_at(HEAP + 0x100), s.m.read_u32_at(HEAP + 0x110)), (Some(0), Some(0)));
    // A shader set with an array of class instances up there (none of
    // them OTW's: no interfaces), its count back.
    s.m.write_bytes_at(HEAP + 0x200, &[0; 16]).unwrap();
    s.call("VSSetShader", &[0, HEAP + 0x200, 2]);
    s.m.write_bytes_at(HEAP + 0x300, &words(&[0])).unwrap();
    s.call("VSGetShader", &[HEAP + 0x308, 0, HEAP + 0x300]);
    assert_eq!(s.m.read_u32_at(HEAP + 0x300), Some(2));
    // An event query's data: done.
    s.m.write_bytes_at(HEAP + 0x400, &words(&[0, 0])).unwrap();
    assert_eq!(invoke(&s.ctx, &mut s.m, Kind::Device, "CreateQuery", &[device, HEAP + 0x400, HEAP + 0x410]), S_OK);
    let query = s.m.read_u64_at(HEAP + 0x410).unwrap();
    s.m.write_bytes_at(HEAP + 0x500, &[0xEE; 4]).unwrap();
    assert_eq!(s.call("GetData", &[query, HEAP + 0x500, 4, 0]), S_OK);
    assert_eq!(s.m.read_bytes_at(HEAP + 0x500, 4).unwrap(), [1, 0, 0, 0]);
    // The outs that are always NULL.
    s.m.write_bytes_at(HEAP + 0x600, &[0xEE; 16]).unwrap();
    s.call("SwapDeviceContextState", &[0, HEAP + 0x600]);
    assert_eq!(s.call("FinishCommandList", &[0, HEAP + 0x608]), DXGI_ERROR_INVALID_CALL);
    assert_eq!((s.m.read_u64_at(HEAP + 0x600), s.m.read_u64_at(HEAP + 0x608)), (Some(0), Some(0)));
    low_half_untouched(&s.m);
}
