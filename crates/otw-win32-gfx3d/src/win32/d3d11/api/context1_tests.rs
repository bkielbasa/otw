//! ID3D11DeviceContext1 (#1873): what Qt 6's Direct3D 11 RHI asks of the
//! context and the device before it draws, and its uniform buffers bound
//! at offsets.

use super::*;
use crate::win32::nt6::testing::{x64, x86, Sparse};

const IID_CONTEXT1: &str = "bb2c6faa-b5fb-4082-8e6b-388b8cfa90e1";

fn hr(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    let outcome = call(ctx, m, name, args).unwrap();
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn bound(ctx: &ApiContext, context: u32, stage: &str, slot: usize) -> Option<pipeline::ConstantBuffer> {
    let shared = ctx.shared.borrow();
    let pl = &shared.ext.get::<State>().pipelines[&context];
    let stage = match stage {
        "VS" => &pl.vs,
        "PS" => &pl.ps,
        _ => &pl.cs,
    };
    stage.constants[slot]
}

#[test]
fn the_immediate_context_is_an_id3d11devicecontext1() {
    let (ctx, mut m) = x64();
    let (device, context) = create_device(&ctx, &mut m, 0);
    let _ = m.write_bytes(0x9000, &com::guid_bytes(IID_CONTEXT1));
    assert_eq!(hr(&ctx, &mut m, "D3D_Context_QueryInterface", &[u64::from(context), 0x9000, 0x9100]), S_OK);
    assert_eq!(get_ptr(&mut m, 0x9100), context);
    let _ = m.write_u64(0x9200, 0xEE);
    assert_eq!(hr(&ctx, &mut m, "D3D_Device_GetImmediateContext1", &[u64::from(device), 0x9200]), 0);
    assert_eq!(get_ptr(&mut m, 0x9200), context);
}

#[test]
fn the_device_offsets_constant_buffers_and_nothing_else_of_the_11_1_options() {
    // D3D11_FEATURE_D3D11_OPTIONS (5): fourteen BOOLs. Qt's RHI gives
    // up on a device without ConstantBufferOffsetting, the eighth.
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    let _ = m.write_bytes(0x8000, &[0xCC; 56]);
    assert_eq!(hr(&ctx, &mut m, "D3D_Device_CheckFeatureSupport", &[u64::from(device), 5, 0x8000, 56]), S_OK);
    let options: Vec<u32> = (0..14).map(|i| m.read_u32(0x8000 + i * 4).unwrap()).collect();
    assert_eq!(options, [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn set_constant_buffers1_binds_each_buffer_from_its_first_constant() {
    let (ctx, mut m) = x64();
    let (_, context) = create_device(&ctx, &mut m, 0);
    let buffer = |m: &mut Sparse, id: u32| new_object(&ctx, m, Object::Resource { kind: Kind::Buffer, id, desc: vec![0; 24] });
    let (a, b) = (buffer(&mut m, 41), buffer(&mut m, 42));
    let _ = m.write_u64(0x7000, u64::from(a));
    let _ = m.write_u64(0x7008, u64::from(b));
    // First constants 16 and 32 (256 and 512 bytes in), 16 constants each.
    for (i, v) in [16u32, 32, 16, 16].into_iter().enumerate() {
        let _ = m.write_u32(0x7100 + i as u32 * 4, v);
    }
    // (start, count, buffers, firsts, counts)
    assert_eq!(hr(&ctx, &mut m, "D3D_Context_VSSetConstantBuffers1", &[u64::from(context), 1, 2, 0x7000, 0x7100, 0x7108]), 0);
    assert_eq!(bound(&ctx, context, "VS", 1), Some(pipeline::ConstantBuffer { resource: 41, first: 16 }));
    assert_eq!(bound(&ctx, context, "VS", 2), Some(pipeline::ConstantBuffer { resource: 42, first: 32 }));
    // Got back with their offsets.
    assert_eq!(hr(&ctx, &mut m, "D3D_Context_VSGetConstantBuffers1", &[u64::from(context), 1, 2, 0x7200, 0x7300, 0x7400]), 0);
    assert_eq!((get_ptr(&mut m, 0x7200), get_ptr(&mut m, 0x7208)), (a, b));
    assert_eq!((m.read_u32(0x7300), m.read_u32(0x7304)), (Some(16), Some(32)));
    assert_eq!((m.read_u32(0x7400), m.read_u32(0x7404)), (Some(4096), Some(4096)));
    // Without offsets, and through ID3D11DeviceContext's own call: from 0.
    assert_eq!(hr(&ctx, &mut m, "D3D_Context_PSSetConstantBuffers1", &[u64::from(context), 0, 1, 0x7000, 0, 0]), 0);
    assert_eq!(bound(&ctx, context, "PS", 0), Some(pipeline::ConstantBuffer { resource: 41, first: 0 }));
    assert_eq!(hr(&ctx, &mut m, "D3D_Context_VSSetConstantBuffers", &[u64::from(context), 1, 1, 0x7000]), 0);
    assert_eq!(bound(&ctx, context, "VS", 1), Some(pipeline::ConstantBuffer { resource: 41, first: 0 }));
    // Past the stage's slots: ignored, as the base call ignores it.
    assert_eq!(hr(&ctx, &mut m, "D3D_Context_CSSetConstantBuffers1", &[u64::from(context), 20, 1, 0x7000, 0x7100, 0x7108]), 0);
    assert_eq!(bound(&ctx, context, "CS", 0), None);
}

#[test]
fn a_32_bit_program_pops_the_11_1_calls_arguments() {
    for (name, slots) in [
        ("D3D_Context_VSSetConstantBuffers1", 6),
        ("D3D_Context_PSGetConstantBuffers1", 6),
        ("D3D_Context_CopySubresourceRegion1", 10),
        ("D3D_Context_UpdateSubresource1", 8),
        ("D3D_Context_DiscardView", 2),
        ("D3D_Context_ClearView", 5),
        ("D3D_Context_DiscardView1", 4),
        ("D3D_Context_SwapDeviceContextState", 3),
    ] {
        assert_eq!(arg_count32(name), Some(slots), "{name}");
    }
    // And binds at offsets with 4-byte pointers.
    let (ctx, mut m) = x86();
    let (_, context) = create_device(&ctx, &mut m, 0);
    let a = new_object(&ctx, &mut m, Object::Resource { kind: Kind::Buffer, id: 43, desc: vec![0; 24] });
    let _ = m.write_u32(0x7000, a);
    let _ = m.write_u32(0x7004, 0xEEEE_EEEE);
    let _ = m.write_u32(0x7100, 8);
    assert_eq!(hr(&ctx, &mut m, "D3D_Context_PSSetConstantBuffers1", &[u64::from(context), 0, 1, 0x7000, 0x7100, 0]), 0);
    assert_eq!(bound(&ctx, context, "PS", 0), Some(pipeline::ConstantBuffer { resource: 43, first: 8 }));
}

#[test]
fn clear_view_with_no_rectangles_clears_the_whole_render_target() {
    // A 2x2 render target, cleared through ClearView as
    // ClearRenderTargetView clears it.
    let (ctx, mut m) = x64();
    let (device, context) = create_device(&ctx, &mut m, 0);
    let rgba = format::R8G8B8A8_UNORM;
    let desc: Vec<u8> = [2u32, 2, 1, 1, rgba, 1, 0, 0, 0x20, 0, 0].iter().flat_map(|f| f.to_le_bytes()).collect();
    let _ = m.write_bytes(0x8000, &desc);
    assert_eq!(hr(&ctx, &mut m, "D3D_Device_CreateTexture2D", &[u64::from(device), 0x8000, 0, 0x8100]), S_OK);
    let texture = get_ptr(&mut m, 0x8100);
    assert_eq!(hr(&ctx, &mut m, "D3D_Device_CreateRenderTargetView", &[u64::from(device), u64::from(texture), 0, 0x8200]), S_OK);
    let view = get_ptr(&mut m, 0x8200);
    for (i, c) in [1.0f32, 0.0, 0.0, 1.0].into_iter().enumerate() {
        let _ = m.write_u32(0x8300 + i as u32 * 4, c.to_bits());
    }
    assert_eq!(hr(&ctx, &mut m, "D3D_Context_ClearView", &[u64::from(context), u64::from(view), 0x8300, 0, 0]), 0);
    let id = resource_id(&ctx, texture).unwrap();
    let shared = ctx.shared.borrow();
    let Data::Texture(t) = &shared.ext.get::<State>().resources[&id].data else { panic!("a texture") };
    assert_eq!(&t.data[0][..8], &[255, 0, 0, 255, 255, 0, 0, 255]);
}
